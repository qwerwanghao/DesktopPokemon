# M9-B Windows 11 发布门禁真机验收清单

> **前置**：已完成 `M9-A` 代码交付、Linux 全量校验及 Windows 11 NSIS/MSI/独立 `.exe` 构建（产物目录 `C:\Users\qwerw\builds\DesktopPokemonPet\<timestamp>-<sha>\`）。  
> **规则**：未实测项目不得记为通过；以下全部项目签核通过后，方可合入远程 `master` 并发布 V1 Release。

## 一、安装、自启、更新与卸载（Per-User，无 UAC）

- [ ] **NSIS 安装**：双击 `*_x64-setup.exe`，确认不弹 UAC，默认安装到当前用户目录，桌面/开始菜单快捷方式可正常启动。
- [ ] **MSI 安装**：卸载后安装 `*_x64_en-US.msi`，确认不弹 UAC，安装目录位于 `%LOCALAPPDATA%\Programs\DesktopPokemonPet\`，程序可正常启动。
- [ ] **开机自启开关**：在「设置 → 启动与更新」打开「开机自启」，检查 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\DesktopPokemonPet` 存在；关闭后确认键被删除。
- [ ] **Ed25519 自动更新与拒签演练**：
  - [ ] 点击「检查更新」，确认 HTTPS 更新源正常响应（无更新时显示「已是最新版本」）。
  - [ ] 演练：篡改签名或提供未签名更新包时必须拒绝安装并报错。
  - [ ] 演练：更新前自动生成 `backups/pre-update-*.db` 与 `config/app.json` 快照及 `pending-update.json`；模拟连续 2 次启动异常后出现「一键回滚并退出」横幅，回滚后数据库与配置均恢复。
- [ ] **脱敏诊断包 (.zip)**：在「设置 → 备份与数据迁移」点击「导出诊断包 (.zip)」，解压检查 `summary.json`、`logs/`、`crashes/`：确认含版本/WebView2/OS/用量/性能摘要，**不含** API Key、对话正文、记忆正文、邮箱、手机号与用户名路径。
- [ ] **干净卸载双路径**：
  - [ ] 路径 A（不勾选清除数据）：卸载后程序目录与 `HKCU\...\Run` 已清除，`%LOCALAPPDATA%\DesktopPokemonPet` 保留。
  - [ ] 路径 B（勾选清除数据）：卸载后程序目录、`HKCU\...\Run`、`%LOCALAPPDATA%\DesktopPokemonPet` 与 Windows Credential Manager 下 `DesktopPokemonPet/*` 凭据全部清除。

## 二、`bench/measure-windows.ps1` 五大基准场景（对照 `bench/baseline-windows.json`）

- [ ] `pwsh -File bench/measure-windows.ps1 -Scenario idle-30m -DurationMinutes 30`
- [ ] `pwsh -File bench/measure-windows.ps1 -Scenario vfx-burst-10x -DurationMinutes 5`（连续 10 次十万伏特/暗影球并确认 60s 内内存回落）
- [ ] `pwsh -File bench/measure-windows.ps1 -Scenario hidden-tray-15m -DurationMinutes 15`（若诊断台隐藏后无每秒刷新，确认 GPU 3D 能否收紧回 `0%`）
- [ ] `pwsh -File bench/measure-windows.ps1 -Scenario fullscreen-dnd-15m -DurationMinutes 15`（同样确认 GPU 3D 占用）
- [ ] `pwsh -File bench/measure-windows.ps1 -Scenario soak-72h -DurationMinutes 4320 -SampleIntervalSeconds 60`（含 24h 零 Token 待机、`>= 5` 次休眠唤醒/锁屏解锁、句柄漂移 `< 5%`、RAM 斜率 `< 0.5 MB/h`、零崩溃/零孤儿进程）

## 三、`M0`/`M1` 延期项（`Deferred → M9`）

- [ ] **普通用户账户兼容性**：在非管理员标准账户下完成安装、启动、对话、提醒、卸载。
- [ ] **UIPI 跨权限验证**：普通权限下尝试最小化提权 PowerShell 窗口，确认捕获 `PrivilegeInsufficientUipi` 并安全降级，无崩溃。
- [ ] **多显示器混合 DPI**：主屏 150% + 副屏 100% 拖动宠物窗无畸变、不越界、任务栏贴合正常。
- [ ] **双屏热插拔**：拔出副屏时宠物窗自动收回主屏可见工作区。
- [ ] **锁屏与休眠恢复**：`Win+L` 锁屏/解锁与合盖休眠/唤醒后，窗口位置正常、WebGL 无黑屏、在席状态经 `Unknown` 恢复。
- [ ] **72 小时连续长稳**：由上方 `soak-72h` 报告与人工检查共同签核。

## 签核记录

| 项目 | 结论 | 审核人 | 日期 | 备注 |
| --- | --- | --- | --- | --- |
| 安装/更新/卸载/诊断包 | 待测 | | | |
| 5 大性能基准场景 | 待测 | | | |
| 6 项 `Deferred → M9` 门禁 | 待测 | | | |
