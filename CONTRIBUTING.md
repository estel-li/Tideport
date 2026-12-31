# 参与开发

汐港使用 Rust 2024、GPUI 和 GPUI Component，面向 Apple Silicon Mac 和 Windows x64。当前源码版本为 **1.0.0**，尚未发布。已发布的 **0.4.1** 与开发版共用本机数据目录和系统凭据。

验证新功能时，建议使用独立的系统测试账号、虚构订阅和本机模拟服务。直接执行 `cargo run` 或打开调试应用会加载当前账号的汐港配置，按已有设置联系订阅站点、下载器和媒体库。请勿用个人资料测试备份恢复或同时打开两个版本。

## macOS 本地开发

安装 Rust stable、完整的 Xcode 和 Metal Toolchain。以下命令假定 Xcode 位于默认目录。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
cargo run --locked
```

运行 `./scripts/package.sh debug` 生成 `target/TideportDev.app`。macOS 原生通知需要应用包，直接运行命令行二进制会跳过系统通知。调试包的 Bundle ID 带 `.dev` 后缀，资料目录和钥匙串项仍与正式包共用。

## 构建排错

如果出现 `cannot execute tool 'metal'`，请确认已经打开过完整的 Xcode，并在设置好 `DEVELOPER_DIR` 的终端中运行以下命令。

```sh
xcodebuild -downloadComponent MetalToolchain
xcrun metal -v
./scripts/package.sh
```

打包脚本默认输出 `dist/Tideport.app`，会检查 Info.plist 并进行本机临时签名和验证。脚本不执行 Apple 公证或上传发布。

## Windows x64

[Windows 工作流](.github/workflows/windows.yml) 在推送至 `main`、推送 `v*` 标签或手动触发时使用 Windows runner 编译。工作流包含离线测试，成功后上传可解压运行的程序包。macOS 应用在本机编译。

测试开发版本时，登录 GitHub，在 [Windows x64 构建记录](https://github.com/estel-li/Tideport/actions/workflows/windows.yml) 中打开对应的成功运行，从 **Artifacts** 下载 `Tideport-windows-x64`，解压后运行 `Tideport.exe`。构建产物保留 30 天。正式版请从 [GitHub Releases](https://github.com/estel-li/Tideport/releases/latest) 下载。

本地 Windows 构建需要 Visual Studio 的「使用 C++ 的桌面开发」、Windows SDK 和 Rust MSVC 工具链。在仓库根目录使用 PowerShell 执行以下命令。

```powershell
$fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\fxc.exe" |
  Sort-Object FullName -Descending | Select-Object -First 1
if (!$fxc) { throw 'Windows SDK fxc.exe is missing' }
$env:GPUI_FXC_PATH = $fxc.FullName
$env:Path = "$($fxc.DirectoryName);$env:Path"
cargo build --locked --release
cargo test --locked --release
```

Windows 端可执行文件位于 `target\release\tideport.exe`。GPUI 在发布构建期间调用 Windows SDK 的 HLSL 编译器，应用图标通过 `build.rs` 嵌入程序。

## 提交前检查

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

归档测试使用临时 SQLite 文件和测试密钥。默认测试在本机回环地址模拟 RSS、qBittorrent 和 Jellyfin。版本检查测试读取虚构的发布信息，验证稳定版筛选、平台压缩包和链接限制。需要真实订阅的在线测试默认跳过。

新增解析规则时，请用虚构标题、保留域名和无效凭据编写回归测试。可用 `cargo test --locked rules::`、`cargo test --locked media::` 或 `cargo test --locked desktop::` 单独验证对应模块。

### 桌面功能手动检查

- **窗口与隐私**　在两个平台分别检查关闭窗口、开启驻留、从状态图标唤回和显式退出。用测试数据验证 ⌘ ⇧ L 或 Ctrl Shift L 后，原有预览被遮住，「18+」需要重新验证。
- **通知与更新**　模拟新增心愿匹配、当前设备下载完成和通知权限被拒绝。检查系统通知只显示数量。首次启动保持自动检查更新关闭，用户启用后才查询 GitHub。
- **数据迁移**　仅在临时测试环境验证导出和恢复，检查密码错误、文件损坏、目标重名、取消替换以及成功恢复后的回退备份。恢复前后核对归档、规则、收藏和连接配置。

## 代码导航

| 模块 | 职责 |
| --- | --- |
| `src/main.rs`、`src/views.rs`、`src/views/` | 窗口、快捷键、发现页、搜索、速览、资源视图和表单 |
| `src/app.rs`、`src/schedule.rs` | 界面状态、后台请求、刷新和重试 |
| `src/discovery.rs`、`src/rules.rs` | 作品识别、版本排序、本地推荐、浏览历史、心愿匹配与追剧进度 |
| `src/feed.rs`、`src/metadata.rs` | 订阅解析、分类、站点优惠与元数据提取 |
| `src/media.rs` | 只读扫描媒体目录、分页获取 Jellyfin 资料和本机匹配 |
| `src/covers.rs` | 图片来源校验、后台补齐、解码和显示缓存 |
| `src/archive.rs`、`src/backup.rs` | SQLite 归档、条目加密、密码验证、备份导出与恢复 |
| `src/nas.rs` | 多下载器分流、下载篮、容量检查、批量发送和任务历史 |
| `src/qb.rs`、`src/torrent.rs` | [qBittorrent WebUI API](https://github.com/qbittorrent/qBittorrent/wiki/WebUI-API-%28qBittorrent-5.0%29) 与种子标识 |
| `src/store.rs`、`src/secrets.rs` | 连接配置、资料库、分类路径、macOS 钥匙串和 Windows DPAPI |
| `src/preferences.rs`、`src/desktop.rs`、`src/desktop/` | 偏好设置、隐私模式、原生状态图标、系统通知与版本检查 |
| `src/integration.rs` | 本机模拟服务与集成测试 |

### 版本与打包约定

版本号以 `Cargo.toml` 为准。修改版本时同步 `Cargo.lock` 和 `assets/Info.plist` 的显示版本，并递增 macOS 构建号。Windows 资源由 `build.rs` 从 Cargo 版本生成。Windows 工作流会核对可执行文件版本，并在标签构建中核对 `v` 前缀和版本号。

更新检查请求本仓库的 GitHub Releases 最新稳定版。发布页使用 `v<版本号>` 标签，附件应命名为 `Tideport-<版本号>-macos-arm64.zip`、`Tideport-<版本号>-windows-x64.zip` 和 `SHA256SUMS.txt`。应用仅显示与平台和仓库路径一致的下载地址，SHA-256 摘要可由 GitHub 的附件信息提供。工作流上传的开发构建与正式发布分开管理。

## 反馈问题

请说明操作系统、汐港版本、构建来源、复现步骤、预期表现与实际结果。涉及下载器或媒体库时请附相应服务版本。订阅解析问题可提供最小化的虚构 XML 片段。公开截图、日志和附件前，请移除个人订阅地址、Cookie、passkey、API 密钥、用户编号、内网地址和真实文件名。请勿上传种子、数据库、`library.json`、`rules.json`、`.dpapi` 或 `.tideport` 文件。
