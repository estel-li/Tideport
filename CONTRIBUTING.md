# 参与开发

欢迎提交问题和改进建议。汐港使用 Rust 2024、GPUI 和 GPUI Component，支持 macOS 与 Windows x64。

## macOS 本地开发

安装 Rust stable、完整的 Xcode 和 Metal Toolchain。以下命令假定 Xcode 位于默认目录。

```sh
export PATH="$HOME/.cargo/bin:$PATH"
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
cargo run --locked
```

应用会读取本机的汐港配置。调试订阅或下载器时，请优先使用测试数据，避免向真实下载器发送测试任务。

## 构建排错

如果出现 `cannot execute tool 'metal'`，请确认已经打开过完整的 Xcode，并在设置好 `DEVELOPER_DIR` 的终端中运行以下命令。

```sh
xcodebuild -downloadComponent MetalToolchain
xcrun metal -v
./scripts/package.sh
```

打包脚本默认输出 `dist/Tideport.app`。运行 `./scripts/package.sh debug` 会生成 `target/TideportDev.app`。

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

归档测试使用临时 SQLite 文件和测试密钥，不读取个人钥匙串。默认集成测试在本机回环地址模拟 RSS 和 qBittorrent，不依赖个人订阅或 NAS。需要真实订阅的在线测试默认跳过。新增解析规则时，请用虚构标题、保留域名和无效凭据编写回归测试。

## 代码导航

| 模块 | 职责 |
| --- | --- |
| `src/main.rs`、`src/views.rs`、`src/views/` | 窗口、快捷键、资源视图和表单 |
| `src/app.rs`、`src/schedule.rs` | 界面状态、后台请求、刷新和重试 |
| `src/feed.rs`、`src/metadata.rs` | 订阅解析、分类、元数据提取 |
| `src/covers.rs` | 图片来源校验、后台补齐、解码和显示缓存 |
| `src/archive.rs` | SQLite schema、条目加密、增量写入、历史恢复和海报存储 |
| `src/qb.rs`、`src/torrent.rs` | [qBittorrent WebUI API](https://github.com/qbittorrent/qBittorrent/wiki/WebUI-API-%28qBittorrent-5.0%29) 与种子标识 |
| `src/store.rs` 和 `src/secrets.rs` | 分类路径、本地偏好、macOS 钥匙串和 Windows DPAPI |
| `src/integration.rs` | 本机模拟服务与集成测试 |

## 反馈问题

请说明操作系统、汐港和 qBittorrent 版本，以及复现步骤、预期表现与实际结果。涉及订阅格式时，提供最小化的虚构 XML 片段即可。公开之前请检查截图、日志和附件，去除个人订阅地址、Cookie、passkey、用户编号、内网地址和真实种子文件。
