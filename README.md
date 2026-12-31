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

Tideport is a native desktop app for macOS and Windows. Browse private tracker RSS feeds and manage qBittorrent on your NAS. Built with Rust and GPUI, with a Simplified Chinese interface.

![汐港的离线示例界面，左侧选择订阅源，中间浏览资源，右侧查看详情](docs/preview.png)

## 能做什么

- **跨站浏览**　把多个 RSS 或 Atom 订阅放进同一个资源库，按分类、清晰度、大小和评分筛选或排序。列表和海报墙只加载首图，选中条目后可在详情栏翻看附图。
- **本地收藏**　在列表、海报墙或详情栏收藏资源，打开「我的收藏」即可按收藏时间查看。移除订阅后仍保留收藏，收藏状态不会同步到站点。
- **本地刮削**　从标题和简介提取译名、年份、季集、演职员、豆瓣与 IMDb 评分。搜索时可以把片名、年份和编码组合起来。
- **定时刷新**　每个订阅独立设置周期，新增条目用蓝点标记。遇到网络故障会延迟重试。
- **本地归档**　SQLite 增量保存订阅条目和海报。打开应用时先显示历史，再从站点刷新。即使站点只返回最新 100 条，旧资源也能继续搜索和浏览。
- **远程下载**　从订阅或本机选择种子，指定 qBittorrent 的目录、分类和标签。成功添加后记住分类路径。点左下角 qB 卡片即可查看运行中的任务。

应用直接连接 qBittorrent WebUI。NAS 无需安装额外服务，电脑也无需挂载 NAS 共享目录。

## 下载与安装

从 [GitHub Releases](https://github.com/estel-li/Tideport/releases/latest) 下载适合你电脑的 v0.4.1 压缩包和校验文件 `SHA256SUMS.txt`。

| 平台 | 压缩包 | 安装方式 |
| --- | --- | --- |
| macOS · Apple Silicon | `Tideport-0.4.1-macos-arm64.zip` | 解压后将 `Tideport.app` 拖入「应用程序」。采用本机临时签名（ad hoc），未经 Apple 公证。 |
| Windows x64 | `Tideport-0.4.1-windows-x64.zip` | 免安装，解压后运行 `Tideport.exe`。程序未签名。 |

解压前可在下载目录运行以下命令，核对压缩包的 SHA-256 值。如果与 `SHA256SUMS.txt` 中对应的值不一致，请勿运行程序。

| 平台 | 校验命令 |
| --- | --- |
| macOS 终端 | `shasum -a 256 Tideport-0.4.1-macos-arm64.zip` |
| Windows PowerShell | `(Get-FileHash .\Tideport-0.4.1-windows-x64.zip -Algorithm SHA256).Hash` |

### 从源码构建

Windows 本机构建和 GitHub Actions 下载步骤见[参与开发](CONTRIBUTING.md#windows-x64)。

在 Apple Silicon Mac 上编译需要 [Rust stable](https://www.rust-lang.org/tools/install)、完整的 [Xcode](https://developer.apple.com/xcode/) 和 Metal Toolchain。首次使用 Xcode 时，请先打开它并完成组件安装。

```sh
git clone https://github.com/estel-li/Tideport.git
cd Tideport
./scripts/package.sh
```

完成后，在 Finder 中打开 `dist/Tideport.app`。这是本机签名的构建，未经 Apple 公证。若构建提示缺少 Metal 编译器，见[构建排错](CONTRIBUTING.md#构建排错)。

## 第一次使用

1. **先试用**　未添加订阅时会显示离线示例，可以直接试用搜索、分类和收藏。示例不会发起下载。
2. **添加订阅**　点「添加订阅」，填入站点生成的个人 HTTPS RSS 地址。验证成功后，示例将自动隐藏。
3. **连接 NAS**　点「下载器设置」，填写 qBittorrent WebUI 根地址和登录信息，点「测试并保存」。
4. **发送下载**　选中资源并点「发送到 NAS」。如果 qBittorrent 运行在 Docker 中，填写容器内可见的保存目录。

「全部」分类始终排除「18+」条目，搜索、单个站点和「我的收藏」也遵循此规则。首次进入「18+」时需设置并确认密码。以后每次启动只需验证一次，解锁后仍需切换到「18+」才能查看。详见[分类与密码](docs/guide.md#分类与密码)。

> [!IMPORTANT]
> 个人 RSS 地址和种子文件可能包含账户密钥。提交 Issue 时，请移除真实链接、Cookie、账号信息和 NAS 地址。

## 使用范围

当前支持一个 qBittorrent 实例。搜索范围包括当前订阅的本地历史，元数据和封面取决于发布者提供的内容。应用运行时刷新订阅，下载需手动确认。退出应用后，已提交的任务继续在 NAS 上运行。

详见[订阅、快捷键和本地数据](docs/guide.md)。本项目采用 [MIT 许可证](LICENSE)。
