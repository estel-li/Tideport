//! Native status items live on GPUI's UI thread. Drain their events from the
//! app's timer, including while the window is hidden.
use anyhow::{Context, Result, ensure};
use reqwest::{blocking::Client, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use std::{
    io::Read,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

#[cfg(target_os = "macos")]
#[path = "desktop/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "desktop/windows.rs"]
mod platform;

pub use platform::{hide, notify, show};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Show,
    Tasks,
    Quit,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Transfers {
    down: u64,
    up: u64,
    running: usize,
}

impl Transfers {
    fn summary(self) -> String {
        format!(
            "↓ {}/s   ↑ {}/s   ·   {} 个任务运行中",
            crate::display::bytes(self.down),
            crate::display::bytes(self.up),
            self.running
        )
    }
}

pub struct Tray {
    item: platform::Item,
    events: Receiver<TrayEvent>,
    last: Option<Transfers>,
}

pub fn install() -> Result<Tray> {
    let (tx, events) = mpsc::channel();
    let mut tray = Tray {
        item: platform::Item::new(tx)?,
        events,
        last: None,
    };
    tray.update(0, 0, 0);
    Ok(tray)
}

impl Tray {
    pub fn update(&mut self, down: u64, up: u64, running: usize) {
        let transfers = Transfers { down, up, running };
        if self.last != Some(transfers) {
            self.item.update(transfers);
            self.last = Some(transfers);
        }
    }

    pub fn event(&self) -> Option<TrayEvent> {
        self.events.try_recv().ok()
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;
    pub(super) struct Item;
    impl Item {
        pub(super) fn new(_: mpsc::Sender<TrayEvent>) -> Result<Self> {
            anyhow::bail!("此平台暂不支持系统托盘")
        }
        pub(super) fn update(&self, _: Transfers) {}
    }
    pub fn notify(_: &str) {}
    pub fn hide(_: &gpui::Window, cx: &gpui::App) {
        cx.hide();
    }
    pub fn show(window: &gpui::Window, cx: &gpui::App) {
        cx.activate(true);
        window.activate_window();
    }
}

const API: &str = "https://api.github.com/repos/estel-li/Tideport/releases/latest";
const RELEASES: &str = "https://github.com/estel-li/Tideport/releases";
const MAX_RESPONSE: u64 = 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    pub url: String,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub checksums_url: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

impl Release {
    // Never hand arbitrary response URLs to the browser. Match the repository,
    // tag, file name, and entire URL, including any query or fragment.
    fn asset(&self, name: &str) -> Option<&Asset> {
        let url = format!("{RELEASES}/download/{}/{name}", self.tag_name);
        self.assets
            .iter()
            .find(|asset| asset.name == name && asset.browser_download_url == url)
    }
}

fn parse_update(bytes: &[u8], current: &str, platform: &str) -> Result<Option<Update>> {
    let release: Release = serde_json::from_slice(bytes).context("无法识别 GitHub 发布信息")?;
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let tag = &release.tag_name;
    let version =
        Version::parse(tag.strip_prefix('v').unwrap_or(tag)).context("无法识别 GitHub 版本号")?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || !version.cmp_precedence(&Version::parse(current)?).is_gt()
    {
        return Ok(None);
    }
    let asset = release.asset(&format!("Tideport-{version}-{platform}.zip"));
    let sha256 = asset
        .and_then(|asset| asset.digest.as_deref())
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase);
    Ok(Some(Update {
        version: version.to_string(),
        url: format!("{RELEASES}/tag/{tag}"),
        download_url: asset.map(|asset| asset.browser_download_url.clone()),
        sha256,
        checksums_url: release
            .asset("SHA256SUMS.txt")
            .map(|asset| asset.browser_download_url.clone()),
    }))
}

/// Blocking. Use a background worker only after an explicit check or opt-in.
pub fn check_update() -> Result<Option<Update>> {
    let response = Client::builder()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("Tideport/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .context("无法连接 GitHub，请检查网络后重试")?;
    ensure!(
        response.status().is_success(),
        "GitHub 返回 HTTP {}，请稍后重试",
        response.status().as_u16()
    );
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .context("无法读取 GitHub 发布信息")?;
    ensure!(bytes.len() as u64 <= MAX_RESPONSE, "GitHub 发布信息过大");
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("windows", "x86_64") => "windows-x64",
        _ => "unsupported",
    };
    parse_update(&bytes, env!("CARGO_PKG_VERSION"), platform)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn release() -> Value {
        let assets = [
            "Tideport-1.10.0-macos-arm64.zip",
            "Tideport-1.10.0-windows-x64.zip",
            "SHA256SUMS.txt",
        ]
        .map(|name| {
            json!({
                "name": name,
                "browser_download_url": format!("{RELEASES}/download/v1.10.0/{name}"),
                "digest": format!("sha256:{}", "AB".repeat(32)),
            })
        });
        json!({
            "tag_name": "v1.10.0",
            "draft": false,
            "prerelease": false,
            "assets": assets,
        })
    }

    #[test]
    fn ignores_unpublished_preview_and_non_newer_versions() {
        let mut data = release();
        for key in ["draft", "prerelease"] {
            data[key] = json!(true);
            assert!(
                parse_update(data.to_string().as_bytes(), "1.9.0", "macos-arm64")
                    .unwrap()
                    .is_none()
            );
            data[key] = json!(false);
        }
        for tag in ["v1.11.0-beta.1", "v1.9.0", "v1.8.0"] {
            data["tag_name"] = json!(tag);
            assert!(
                parse_update(data.to_string().as_bytes(), "1.9.0", "macos-arm64")
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn selects_only_the_matching_archive_and_digest() {
        for platform in ["macos-arm64", "windows-x64"] {
            let update = parse_update(release().to_string().as_bytes(), "1.9.0", platform)
                .unwrap()
                .unwrap();
            assert_eq!(update.version, "1.10.0");
            assert_eq!(update.url, format!("{RELEASES}/tag/v1.10.0"));
            assert_eq!(
                update.download_url.unwrap(),
                format!("{RELEASES}/download/v1.10.0/Tideport-1.10.0-{platform}.zip")
            );
            assert_eq!(update.sha256.unwrap(), "ab".repeat(32));
            assert_eq!(
                update.checksums_url.unwrap(),
                format!("{RELEASES}/download/v1.10.0/SHA256SUMS.txt")
            );
        }
    }

    #[test]
    fn rejects_untrusted_urls_and_malformed_checksums() {
        let mut data = release();
        data["assets"][0]["browser_download_url"] = json!("https://example.invalid/file.zip");
        data["assets"][1]["digest"] = json!("sha256:invalid");
        data["assets"][2]["browser_download_url"] = json!("file:///tmp/other");
        for platform in ["macos-arm64", "windows-x64"] {
            let update = parse_update(data.to_string().as_bytes(), "1.9.0", platform)
                .unwrap()
                .unwrap();
            assert_eq!(update.download_url.is_some(), platform == "windows-x64");
            assert!(update.sha256.is_none());
            assert!(update.checksums_url.is_none());
        }
        data["tag_name"] = json!("v1.10.0/../../elsewhere");
        assert!(parse_update(data.to_string().as_bytes(), "1.9.0", "windows-x64").is_err());
    }
}
