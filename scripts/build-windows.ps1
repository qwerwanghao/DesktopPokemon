param(
  [switch]$SkipNpmCi,
  [switch]$SkipTests,
  [switch]$SkipBundle,
  [string]$ArtifactRoot = (Join-Path $env:USERPROFILE "builds\DesktopPokemon")
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$OutputEncoding = [System.Text.Encoding]::UTF8

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Set-Location $RepoRoot

# Ensure user Cargo, Node, and WinGet sccache paths are visible in non-interactive shells.
$ExtraPaths = @(
  (Join-Path $env:USERPROFILE ".cargo\bin"),
  "C:\Program Files\nodejs",
  [Environment]::GetEnvironmentVariable("Path", "Machine"),
  [Environment]::GetEnvironmentVariable("Path", "User")
) | Where-Object { $_ }
$env:PATH = ($ExtraPaths -join ";")

if (-not (Get-Command sccache -ErrorAction SilentlyContinue)) {
  $sccCandidate = Get-ChildItem "$env:LOCALAPPDATA\Microsoft\WinGet\Packages", "$env:ProgramFiles" `
    -Recurse -Filter "sccache.exe" -ErrorAction SilentlyContinue |
    Select-Object -First 1 -ExpandProperty FullName
  if ($sccCandidate) {
    $env:PATH = "$(Split-Path $sccCandidate);$env:PATH"
  }
}

# Preflight: require VS C++ Build Tools (MSVC).
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) {
  throw "vswhere.exe not found. Install Visual Studio C++ workload (NativeDesktop for VS Community / VCTools for Build Tools)."
}
$vcInstall = (& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath) -join ""
if (-not $vcInstall) {
  throw "MSVC C++ tools missing. Install Microsoft.VisualStudio.Workload.NativeDesktop (VS Community) or Microsoft.VisualStudio.Workload.VCTools (Build Tools)."
}

foreach ($tool in @("rustc", "cargo", "node", "npm.cmd", "npx.cmd")) {
  if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
    throw "Missing required tool: $tool"
  }
}

$UseSccache = $false
if (Get-Command sccache -ErrorAction SilentlyContinue) {
  $env:RUSTC_WRAPPER = "sccache"
  $env:SCCACHE_CACHE_SIZE = if ($env:SCCACHE_CACHE_SIZE) { $env:SCCACHE_CACHE_SIZE } else { "20G" }
  $env:CARGO_INCREMENTAL = "0"
  $UseSccache = $true
}

function Invoke-Step {
  param(
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][scriptblock]$Action
  )
  $sw = [System.Diagnostics.Stopwatch]::StartNew()
  Write-Output ""
  Write-Output "==> $Label"
  $global:LASTEXITCODE = 0
  & $Action
  $code = $LASTEXITCODE
  $sw.Stop()
  if ($code -ne 0) {
    throw "Step '$Label' failed with exit code $code"
  }
  Write-Output ("    [ok] {0} ({1:N1}s)" -f $Label, $sw.Elapsed.TotalSeconds)
}

$TotalWatch = [System.Diagnostics.Stopwatch]::StartNew()
$GitSha = ((& git rev-parse HEAD) -join "").Trim()
$ShortSha = ((& git rev-parse --short HEAD) -join "").Trim()
$GitBranch = ((& git branch --show-current) -join "").Trim()
if (-not $GitBranch) { $GitBranch = "detached" }
$GitDirty = [bool](& git status --porcelain)
$RustcVersion = ((& rustc --version) -join "").Trim()
$NodeVersion = ((& node --version) -join "").Trim()
$NpmVersion = ((& npm.cmd --version) -join "").Trim()

Write-Output "Windows build node: $([Environment]::MachineName)"
Write-Output "VS C++ path: $vcInstall"
Write-Output "Commit: $ShortSha ($GitBranch, dirty=$GitDirty)"
Write-Output "Tools: $RustcVersion | node $NodeVersion | npm $NpmVersion"
if ($UseSccache) {
  Write-Output "Using sccache: $(& sccache --version) (cache size: $env:SCCACHE_CACHE_SIZE)"
}

if (-not $SkipNpmCi) {
  Invoke-Step "npm ci" {
    & npm.cmd ci
  }
} elseif (-not (Test-Path "node_modules\.bin\tauri.cmd" -PathType Leaf)) {
  throw "Missing local Tauri CLI. Run npm ci or omit -SkipNpmCi."
}
Invoke-Step "cargo clippy --workspace --all-targets -- -D warnings" {
  & cargo clippy --workspace --all-targets -- -D warnings
}
if (-not $SkipTests) {
  Invoke-Step "cargo test --workspace" {
    & cargo test --workspace
  }
}
Invoke-Step "node scripts/check-crate-dag.mjs" {
  & node scripts/check-crate-dag.mjs
}
Invoke-Step "npm run typecheck" {
  & npm.cmd run typecheck
}
if (-not $SkipTests) {
  Invoke-Step "npm test" {
    & npm.cmd test
  }
}
Invoke-Step "npm run build" {
  & npm.cmd run build
}
if (-not $SkipBundle) {
  $hasSigningKey = (-not [string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY)) -or (-not [string]::IsNullOrWhiteSpace($env:TAURI_SIGNING_PRIVATE_KEY_PATH))
  $tempConfig = $null
  try {
    if (-not $hasSigningKey) {
      Write-Output "TAURI_SIGNING_PRIVATE_KEY not set; building unsigned local NSIS/MSI installers (createUpdaterArtifacts=false)."
      $tempConfig = Join-Path ([System.IO.Path]::GetTempPath()) ("dpp-tauri-nosign-{0}.json" -f [Guid]::NewGuid().ToString("N"))
      Set-Content -Path $tempConfig -Value '{"bundle":{"createUpdaterArtifacts":false}}' -Encoding UTF8
      Invoke-Step "npx tauri build --bundles nsis,msi (local unsigned)" {
        & npx.cmd tauri build --bundles nsis,msi --config $tempConfig
      }
    } else {
      Invoke-Step "npx tauri build --bundles nsis,msi (signed)" {
        & npx.cmd tauri build --bundles nsis,msi
      }
    }
  } finally {
    if ($tempConfig -and (Test-Path $tempConfig)) {
      Remove-Item -Path $tempConfig -Force -ErrorAction SilentlyContinue
    }
  }

  $ArtifactFiles = @()
  $ArtifactFiles += @(Get-ChildItem (Join-Path $RepoRoot "target\release\*.exe") -File -ErrorAction SilentlyContinue)
  $ArtifactFiles += @(Get-ChildItem (Join-Path $RepoRoot "target\release\bundle\nsis\*") -File -Include *.exe,*.sig -ErrorAction SilentlyContinue)
  $ArtifactFiles += @(Get-ChildItem (Join-Path $RepoRoot "target\release\bundle\msi\*") -File -Include *.msi,*.sig -ErrorAction SilentlyContinue)
  if ($ArtifactFiles.Count -eq 0) {
    throw "No release artifacts found under target\release\*.exe or target\release\bundle\*"
  }

  $Stamp = [DateTime]::UtcNow.ToString("yyyyMMdd-HHmmss")
  $OutDir = Join-Path $ArtifactRoot "$Stamp-$ShortSha"
  New-Item -ItemType Directory -Force -Path $OutDir | Out-Null

  $Checksums = @()
  $FileEntries = @()
  foreach ($item in $ArtifactFiles) {
    $dest = Join-Path $OutDir $item.Name
    Copy-Item -Path $item.FullName -Destination $dest -Force
    $hash = (Get-FileHash -Path $dest -Algorithm SHA256).Hash.ToLowerInvariant()
    $Checksums += "$hash  $($item.Name)"
    $FileEntries += [ordered]@{
      name = $item.Name
      size_bytes = (Get-Item $dest).Length
      sha256 = $hash
    }
  }

  Set-Content -Path (Join-Path $OutDir "SHA256SUMS.txt") -Value ($Checksums -join "`n") -Encoding Ascii
  $Manifest = [ordered]@{
    git_sha = $GitSha
    git_short_sha = $ShortSha
    git_branch = $GitBranch
    git_dirty = $GitDirty
    built_at_utc = [DateTime]::UtcNow.ToString("o")
    host = [Environment]::MachineName
    rustc_version = $RustcVersion
    node_version = $NodeVersion
    npm_version = $NpmVersion
    skip_tests = [bool]$SkipTests
    signed_updater_artifacts = [bool]$hasSigningKey
    files = $FileEntries
  }
  $Manifest | ConvertTo-Json -Depth 5 | Set-Content -Path (Join-Path $OutDir "build-manifest.json") -Encoding UTF8

  Write-Output ""
  Write-Output "ARTIFACT_DIR=$OutDir"
  foreach ($entry in $FileEntries) {
    Write-Output ("ARTIFACT_FILE={0} ({1} bytes, sha256={2})" -f (Join-Path $OutDir $entry.name), $entry.size_bytes, $entry.sha256)
  }
}

$TotalWatch.Stop()
Write-Output ("Windows build completed in {0:N1}s." -f $TotalWatch.Elapsed.TotalSeconds)
if ($UseSccache) {
  & sccache --show-stats | Select-Object -First 16
}
