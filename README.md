<p align="center">
  <img src="assets/mark.svg" alt="" width="82" />
</p>
<h1 align="center">汐港 · Tideport</h1>
<p align="center">在 macOS 和 Windows 上浏览 PT 订阅，把下载和做种交给 NAS。</p>
<p align="center">
  <a href="docs/guide.md">使用指南</a> ·
  <a href="CONTRIBUTING.md">参与开发</a> ·
  <a href="LICENSE">MIT License</a>
</p>

汐港是用 Rust 和 GPUI 开发的原生桌面应用。它把多个站点的 RSS 或 Atom 订阅整理成本机资料库，直接连接 qBittorrent WebUI。NAS 无需额外安装服务，发送下载也无需挂载共享目录。

> [!NOTE]
> 本页和使用指南介绍 **1.0.0 源码版**。1.0.0 尚未发布，当前 [GitHub Releases](https://github.com/estel-li/Tideport/releases/latest) 提供的是 **0.4.1**。要体验下列新功能，请[从源码构建](#从源码构建)。

![汐港 1.0 离线示例，深色发现首页、今日上新和同片版本](docs/preview.png)

## 1.0.0 可以做什么

- **发现资源**　首页汇集今日发布、热门剧集、高分作品、心愿匹配和最近收藏。根据本机收藏与浏览记录推荐内容，也能从上次浏览处继续。
- **比较版本**　把同一作品的不同发布放在一起，按清晰度、体积和做种情况挑选。按 ⌘ P 或 Ctrl P 全局搜索，用空格键速览。可单独查看 Free 资源。
- **追踪心愿**　按片名、排除词、字幕、编码、优惠或体积设置提醒。填写季数和已看进度，查找下一集和待补齐的集数。下载仍由你确认。
- **核对媒体库**　连接 Jellyfin 或选择本机可读的媒体目录，查看哪些订阅资源已有对应影片或剧集。匹配在本机完成。
- **管理多台下载器**　从订阅选取资源，或拖入多个 `.torrent` 文件。下载篮支持按分类分流，发送前核对重复任务和默认盘可用空间。可查看当前设备的速度、做种和停滞任务。
- **让应用在后台工作**　可选择关闭窗口后驻留菜单栏或系统托盘，接收心愿匹配和下载完成通知。按 ⌘ ⇧ L 或 Ctrl Shift L 隐藏内容并重新锁定「18+」。
- **保留本地资料**　定时增量归档订阅与海报，离线也能搜索。导出带密码的 `.tideport` 备份，可迁移订阅、下载器、收藏、心愿和本地归档。

## 下载与安装

从 [0.4.1 发布页](https://github.com/estel-li/Tideport/releases/tag/v0.4.1) 下载对应平台的压缩包和 `SHA256SUMS.txt`。该版本支持单台 qBittorrent，随包附带对应版本的使用指南。

| 平台 | 压缩包 | 安装方式 |
| --- | --- | --- |
| macOS · Apple Silicon | `Tideport-0.4.1-macos-arm64.zip` | 解压后将 `Tideport.app` 拖入「应用程序」。采用本机临时签名（ad hoc），未经 Apple 公证。 |
| Windows x64 | `Tideport-0.4.1-windows-x64.zip` | 解压后运行 `Tideport.exe`。程序未签名。 |

解压前，在下载目录运行对应命令。若结果与 `SHA256SUMS.txt` 所列值不符，请勿运行程序。

| 平台 | 校验命令 |
| --- | --- |
| macOS 终端 | `shasum -a 256 Tideport-0.4.1-macos-arm64.zip` |
| Windows PowerShell | `(Get-FileHash .\Tideport-0.4.1-windows-x64.zip -Algorithm SHA256).Hash` |

### 从源码构建

Windows x64 请参阅[本机构建和 GitHub Actions 说明](CONTRIBUTING.md#windows-x64)。

Apple Silicon Mac 需要 [Rust stable](https://www.rust-lang.org/tools/install)、完整的 [Xcode](https://developer.apple.com/xcode/) 和 Metal Toolchain。首次使用 Xcode 时，请先打开它并完成组件安装。在仓库根目录执行以下命令。

```sh
./scripts/package.sh
```

完成后在 Finder 中打开 `dist/Tideport.app`。若提示缺少 Metal 编译器，请参阅[构建排错](CONTRIBUTING.md#构建排错)。

开发版与已安装的汐港共用本机数据。首次使用新版前，建议退出旧版并[备份现有数据](docs/guide.md#数据和隐私)。请勿同时运行两个版本。

## 第一次使用

1. **先看示例**　未添加订阅时可用离线数据试用浏览、搜索和收藏。示例资源无法提交下载。
2. **添加订阅**　填写站点生成的个人 HTTPS RSS 地址。首次同步建立本地历史，后续新增内容可触发心愿提醒。
3. **连接 NAS**　在「下载器设置」填写 WebUI 根地址和登录信息，点「测试并保存」。如果 qBittorrent 运行在容器中，请使用容器内可见的目录。
4. **发送下载**　从资源详情发送单项，或加入下载篮后批量确认。退出汐港后，已提交的任务会继续在 NAS 上运行。

使用前请了解[分类与密码](docs/guide.md#分类与密码)和[加密备份与恢复](docs/guide.md#加密备份与恢复)。个人 RSS、种子和备份可能包含账户密钥，请勿将它们放入 Issue、截图或公开日志。
