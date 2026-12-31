#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$ProcessName = 'DesktopPokemonPet',
    [ValidateSet('idle-spike','idle-30m','vfx-burst-10x','hidden-tray-15m','fullscreen-dnd-15m','soak-72h')]
    [string]$Scenario = 'idle-spike',
    [ValidateRange(1,10080)][int]$DurationMinutes = 10,
    [ValidateRange(1,3600)][int]$SampleIntervalSeconds = 1,
    [string]$BaselinePath = 'bench/baseline-windows.json',
    [string]$OutputDir = 'bench/results',
    [switch]$CheckBudget = $true,
    [ValidateRange(0,100)][double]$RegressionPct = 15
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

function Get-ProcessTree([int]$RootId, $Snapshot) {
    $parents = @{}
    $root = $null
    foreach ($item in $Snapshot) {
        if ($item.ProcessId -eq $RootId) { $root = $item }
        $parent = [int]$item.ParentProcessId
        if (!$parents.ContainsKey($parent)) { $parents[$parent] = [Collections.ArrayList]::new() }
        [void]$parents[$parent].Add($item)
    }
    if ($null -eq $root) { throw "Root process $RootId disappeared." }
    $queue = [Collections.Queue]::new()
    $queue.Enqueue($root)
    $seen = @{}
    while ($queue.Count) {
        $item = $queue.Dequeue()
        $id = [int]$item.ProcessId
        if ($seen.ContainsKey($id)) { continue }
        $seen[$id] = $true
        $item
        foreach ($child in $parents[$id]) {
            # An older process with the same parent PID is from an earlier PID lifetime.
            if ($child.CreationDate -ge $item.CreationDate) { $queue.Enqueue($child) }
        }
    }
}

function Get-GpuUsage($Ids) {
    try {
        $counter = Get-Counter -Counter '\GPU Engine(*pid_*)\Utilization Percentage' -MaxSamples 1 -ErrorAction Stop
        $sum = 0.0
        $available = $false
        foreach ($sample in $counter.CounterSamples) {
            if ($sample.InstanceName -match '^pid_(\d+)_.*engtype_3D($|_)' -and $sample.Status -in 0,1) {
                $available = $true
                if ($Ids.ContainsKey([int]$Matches[1])) { $sum += $sample.CookedValue }
            }
        }
        if ($available) { return [Math]::Round($sum,3) }
    } catch {
        # Localized counter names, permissions and headless hosts may lack GPU counters.
    }
    return $null
}

function Get-TreeSample($Root, $Previous, $Clock, [double]$PriorTime, [int]$Cores) {
    $snapshot = Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,CreationDate,Name,KernelModeTime,UserModeTime,HandleCount
    $now = $Clock.Elapsed.TotalSeconds
    $tree = @(Get-ProcessTree $Root.Id $snapshot)
    if ($Root.HasExited) { throw 'The original process exited. Refusing PID reuse.' }
    $ws = @{}
    foreach ($perf in (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess,WorkingSetPrivate)) {
        if ($null -ne $perf.WorkingSetPrivate) { $ws[[int]$perf.IDProcess] = [double]$perf.WorkingSetPrivate }
    }
    $ticks = 0.0
    $cpu = @{}
    $total = $web = $rust = 0.0
    $handles = $user = $gdi = 0
    $guiAvailable = $true
    $complete = $true
    foreach ($item in $tree) {
        $id = [int]$item.ProcessId
        $age = $item.CreationDate.Ticks
        $time = [double]$item.KernelModeTime + [double]$item.UserModeTime
        $cpu[$id] = @{ age = $age; time = $time }
        if ($Previous.ContainsKey($id) -and $Previous[$id].age -eq $age) {
            $ticks += [Math]::Max(0.0, ($time - $Previous[$id].time))
        } elseif ($Previous.Count) { $ticks += $time }
        if (!$ws.ContainsKey($id)) { $complete = $false; continue }
        $total += $ws[$id]
        if ($id -eq $Root.Id) { $rust = $ws[$id] }
        elseif ($item.Name -eq 'msedgewebview2.exe') { $web += $ws[$id] }
        $handles += $item.HandleCount
        $processHandle = [M1Gui]::OpenProcess(0x1000, $false, $id)
        if ($processHandle -eq [IntPtr]::Zero) { $guiAvailable = $false; continue }
        try {
            $gdi += [M1Gui]::GetGuiResources($processHandle, 0)
            $user += [M1Gui]::GetGuiResources($processHandle, 1)
        } finally { [void][M1Gui]::CloseHandle($processHandle) }
    }
    $pct = $null
    if ($Previous.Count -and $now -gt $PriorTime) {
        $pct = [Math]::Round($ticks / 1e7 / ($now - $PriorTime) / $Cores * 100, 4)
    }
    $row = [pscustomobject][ordered]@{
        timestamp_utc = [datetime]::UtcNow.ToString('o')
        elapsed_s = [Math]::Round($now,3)
        root_pid = $Root.Id
        child_count = $tree.Count - 1
        total_private_ws_mb = if ($complete) { [Math]::Round($total / 1MB,3) }
        rust_ws_mb = if ($complete) { [Math]::Round($rust / 1MB,3) }
        webview_ws_mb = if ($complete) { [Math]::Round($web / 1MB,3) }
        cpu_pct = $pct
        cpu_pct_normalized = $pct
        gpu_3d_pct = Get-GpuUsage $cpu
        handle_count = if ($complete) { $handles }
        gdi_objects = if ($complete -and $guiAvailable) { $gdi }
        user_objects = if ($complete -and $guiAvailable) { $user }
    }
    return @{ row = $row; cpu = $cpu; at = $now }
}

function Get-RamSlope($Rows) {
    # Least squares over actual elapsed hours, excluding the first 30 minutes.
    $n = 0
    $x = $y = $xy = $xx = 0.0
    foreach ($row in $Rows) {
        if ($row.elapsed_s -lt 1800 -or $null -eq $row.total_private_ws_mb) { continue }
        $hours = $row.elapsed_s / 3600.0
        $n++
        $x += $hours
        $y += $row.total_private_ws_mb
        $xx += $hours * $hours
        $xy += $hours * $row.total_private_ws_mb
    }
    if ($n -ge 2 -and ($n*$xx - $x*$x) -gt 0) { return ($n*$xy - $x*$y) / ($n*$xx - $x*$x) }
    return $null
}

function Get-Summary($Rows) {
    $stats = [ordered]@{}
    foreach ($name in 'total_private_ws_mb','rust_ws_mb','webview_ws_mb','child_count','cpu_pct','gpu_3d_pct','handle_count','gdi_objects','user_objects') {
        $values = @($Rows | ForEach-Object { if ($null -ne $_.$name) { $_.$name } })
        if (!$values.Count) { $stats[$name] = $null; continue }
        $metric = $values | Measure-Object -Average -Maximum -Minimum
        $stats[$name] = [ordered]@{
            samples = $values.Count
            mean = $metric.Average
            peak = $metric.Maximum
            min = $metric.Minimum
            last = $values[-1]
        }
    }
    $stats.ram_slope_mb_per_hr = Get-RamSlope $Rows
    return $stats
}

function Test-Regression($Stats, $Baseline, $Name, $Tolerance) {
    $budgetKey = if ($Name -eq 'idle-30m') { 'idle-spike' } else { $Name }
    $limits = $Baseline.scenarios.$budgetKey
    $factor = 1 + $Tolerance / 100.0
    $burst = $Name -eq 'vfx-burst-10x'
    $metric = if ($burst) { 'peak' } else { 'mean' }
    if ($null -eq $Stats.total_private_ws_mb -or $null -eq $Stats.cpu_pct) {
        'insufficient RAM or CPU samples'
        return
    }
    if ($Stats.total_private_ws_mb[$metric] -gt $limits.private_ws_mb*$factor) { "private WS $metric" }
    if ($Stats.cpu_pct[$metric] -gt $limits.cpu_pct*$factor) { "CPU $metric" }
    if ($null -ne $Stats.gpu_3d_pct -and $Stats.gpu_3d_pct[$metric] -gt $limits.gpu_3d_pct*$factor) { "GPU $metric" }
    if (($Name -eq 'idle-spike' -or $Name -eq 'idle-30m') -and $Stats.total_private_ws_mb.peak -gt $Baseline.idle_hard_mb) { 'idle hard limit' }
    if ($burst -and $Stats.total_private_ws_mb.last -gt $Baseline.scenarios.'idle-spike'.private_ws_mb*1.15) { 'VFX recovery' }
    if ($Name -eq 'soak-72h') {
        if ($null -eq $Stats.ram_slope_mb_per_hr) { 'insufficient post-warmup samples' }
        elseif ($Stats.ram_slope_mb_per_hr -ge $Baseline.soak_ram_slope_mb_per_hr) { 'RAM slope' }
        foreach ($key in 'handle_count','gdi_objects','user_objects') {
            $s = $Stats[$key]
            if ($null -eq $s) { "unavailable $key"; continue }
            if ($s.peak - $s.min -ge [Math]::Max(1.0, $s.mean*$Baseline.handle_drift_pct/100)) { "$key drift" }
        }
    }
}

if ($env:OS -ne 'Windows_NT') { throw 'Windows 11 is required for live measurements.' }
if ($SampleIntervalSeconds -ge $DurationMinutes*60) { throw 'Duration must exceed sample interval.' }
if ($CheckBudget) {
    $baseline = Get-Content -Raw -LiteralPath $BaselinePath -Encoding UTF8 | ConvertFrom-Json
    if (!$PSBoundParameters.ContainsKey('RegressionPct')) { $RegressionPct = $baseline.regression_pct }
}
if (!('M1Gui' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class M1Gui {
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("user32.dll")] public static extern uint GetGuiResources(IntPtr process, uint flag);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr handle);
}
'@
}

$roots = @(Get-Process -Name ($ProcessName -replace '\.exe$','') -ErrorAction SilentlyContinue)
if ($roots.Count -ne 1) { throw "Expected exactly one $ProcessName process, found $($roots.Count)." }
$root = $roots[0]
$cores = [Environment]::ProcessorCount
[void](New-Item -ItemType Directory -Force -Path $OutputDir)
$prefix = Join-Path $OutputDir ("{0}-{1}" -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'),$Scenario)
$rows = [Collections.Generic.List[object]]::new()
$previous = @{}
$priorTime = 0.0
$clock = [Diagnostics.Stopwatch]::StartNew()
$next = 0.0
while ($clock.Elapsed.TotalSeconds -lt $DurationMinutes*60) {
    $sample = Get-TreeSample $root $previous $clock $priorTime $cores
    $previous = $sample.cpu
    $priorTime = $sample.at
    $rows.Add($sample.row)
    $sample.row | Export-Csv -Path "$prefix.csv" -NoTypeInformation -Append -Encoding UTF8
    $next += $SampleIntervalSeconds
    $delay = [Math]::Min($next,$DurationMinutes*60) - $clock.Elapsed.TotalSeconds
    if ($delay -gt 0) { Start-Sleep -Milliseconds ([int]($delay*1000)) }
}
$stats = Get-Summary $rows
$failures = @()
if ($CheckBudget) {
    $failures = @(Test-Regression $stats $baseline $Scenario $RegressionPct)
}
$report = [ordered]@{
    scenario = $Scenario
    root_pid = $root.Id
    logical_processors = $cores
    duration_s = $clock.Elapsed.TotalSeconds
    sample_interval_s = $SampleIntervalSeconds
    samples = $rows.Count
    incomplete_ws_samples = @($rows | Where-Object { $null -eq $_.total_private_ws_mb }).Count
    gpu_unavailable_samples = @($rows | Where-Object { $null -eq $_.gpu_3d_pct }).Count
    metrics = $stats
    check_budget = [bool]$CheckBudget
    baseline_path = if ($CheckBudget) { $BaselinePath }
    calibrated = if ($CheckBudget) { $baseline.calibrated }
    regression_pct = $RegressionPct
    regressions = $failures
}
$report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath "$prefix.json" -Encoding UTF8
Write-Output "$prefix.json  $prefix.csv"
if ($report.gpu_unavailable_samples) { Write-Warning 'GPU 3D counter unavailable for some samples. Missing values are not zeros.' }
if ($report.incomplete_ws_samples) { Write-Warning 'Some process trees changed during collection or lack counters. Review missing samples.' }
if ($failures.Count) { Write-Warning ($failures -join ', '); exit 1 }
exit 0
