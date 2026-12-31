//! Read-only library links. Only display matches against visible RSS items.
//! Do not publish the directory listing or send RSS titles to a server.
use crate::{
    app::{Desk, background},
    discovery::{episode_number, normalize},
    feed::{ADULT, Item},
};
use anyhow::{Result, anyhow, ensure};
use gpui::{Context, PathPromptOptions, SharedString, Window};
use regex::Regex;
use reqwest::{blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};
use url::Url;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    pub base: String,
    token: String,
    pub folder: Option<PathBuf>,
}
impl MediaConfig {
    pub fn is_empty(&self) -> bool {
        self.base.is_empty() && self.folder.is_none()
    }
}

#[derive(Clone)]
pub enum Location {
    Local(PathBuf),
    Remote(String),
}

#[derive(Default)]
pub struct Media {
    entries: HashMap<String, Location>,
    pub count: usize,
    pub busy: bool,
    pub error: Option<String>,
}
fn key(name: &str, year: &str, season: &str) -> Option<String> {
    if year.is_empty() && season.is_empty() {
        return None;
    }
    let n = normalize(name);
    if n.is_empty() {
        return None;
    }
    Some(if season.is_empty() {
        format!("film:{year}:{n}")
    } else {
        format!("episode:{}:{n}", episode_number(season))
    })
}

impl Media {
    pub fn find(&self, i: &Item) -> Option<&Location> {
        if i.kind == ADULT || self.entries.is_empty() {
            return None;
        }
        let m = &i.meta;
        if m.season.is_empty() && matches!(i.kind.as_str(), "剧集" | "综艺") {
            return None;
        }
        if !m.imdb_id.is_empty()
            && let Some(entry) =
                self.entries
                    .get(&format!("imdb:{}:{}", m.imdb_id, episode_number(&m.season)))
        {
            return Some(entry);
        }
        [&m.name, &i.title]
            .into_iter()
            .filter_map(|n| key(n, &m.year, &m.season))
            .find_map(|k| self.entries.get(&k))
    }
    fn read(config: &MediaConfig) -> Result<Self> {
        if let Some(root) = &config.folder {
            return Self::scan(root);
        }
        Self::jellyfin(config)
    }
    fn scan(root: &Path) -> Result<Self> {
        static MARK: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?:^|[^a-z\d])((?:19|20)\d{2}|S\d{1,3}E\d{1,4})\b").unwrap()
        });
        let mut pending = vec![root.to_owned()];
        let mut result = Self::default();
        let mut scanned = 0;
        while let Some(dir) = pending.pop() {
            let list = std::fs::read_dir(&dir)
                .map_err(|_| anyhow!("无法读取所选媒体目录，请检查挂载和读取权限"))?;
            for e in list.flatten() {
                scanned += 1;
                ensure!(scanned <= 250_000, "目录过大，请选择具体的影视目录");
                let Ok(ty) = e.file_type() else { continue };
                let path = e.path();
                if e.file_name().to_string_lossy().starts_with('.') || ty.is_symlink() {
                    continue;
                }
                if ty.is_dir() {
                    pending.push(path);
                    continue;
                }
                if !ty.is_file()
                    || !matches!(
                        path.extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default()
                            .to_ascii_lowercase()
                            .as_str(),
                        "mkv" | "mp4" | "avi" | "m4v" | "mov" | "ts" | "m2ts" | "webm"
                    )
                {
                    continue;
                }
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .replace('_', " ");
                let mut parts = MARK.captures_iter(&name);
                let Some(first) = parts.next() else { continue };
                let marker = first[1].to_uppercase();
                let title = &name[..first.get(1).unwrap().start()];
                let episode = if marker.starts_with('S') {
                    marker.clone()
                } else {
                    parts
                        .find(|m| m[1].to_uppercase().starts_with('S'))
                        .map_or(String::new(), |m| m[1].to_uppercase())
                };
                if let Some(k) = key(title, &marker, &episode) {
                    result.entries.insert(k, Location::Local(path));
                    result.count += 1;
                }
            }
        }
        Ok(result)
    }

    fn jellyfin(config: &MediaConfig) -> Result<Self> {
        let base = Url::parse(&config.base).map_err(|_| anyhow!("请填写完整 Jellyfin 地址"))?;
        ensure!(
            matches!(base.scheme(), "http" | "https")
                && base.host().is_some()
                && base.username().is_empty()
                && base.password().is_none()
                && base.fragment().is_none()
                && base.query().is_none(),
            "请填写不含用户信息和查询参数的服务器根地址"
        );
        ensure!(
            !config.token.is_empty()
                && config
                    .token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "请填写有效的 API 密钥"
        );
        let client = Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(Policy::none())
            .no_proxy()
            .build()?;
        let mut result = Self::default();
        let mut offset = 0;
        loop {
            let response=client.get(format!("{}/Items",config.base))
                .header("Authorization", format!(r#"MediaBrowser Client="Tideport", Device="Desktop", DeviceId="tideport-desktop", Version="{}", Token="{}""#,env!("CARGO_PKG_VERSION"),config.token))
                .query(&[("Recursive","true"),("IncludeItemTypes","Movie,Episode"),("Fields","ProviderIds"),("EnableImages","false"),("EnableUserData","false"),("Limit","250"),("StartIndex",&offset.to_string())])
                .send().map_err(|_|anyhow!("无法连接 Jellyfin，请检查网络和服务器地址"))?;
            ensure!(
                response.status().is_success(),
                "Jellyfin 拒绝请求，请检查地址和 API 密钥"
            );
            let page: Page = response
                .json()
                .map_err(|_| anyhow!("Jellyfin 未返回有效的媒体列表"))?;
            if page.items.is_empty() {
                break;
            }
            offset += page.items.len();
            ensure!(offset <= 250_000, "媒体库太大，请减少可访问的库");
            for entry in page.items {
                if entry.id.is_empty()
                    || !entry
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    continue;
                }
                let loc =
                    Location::Remote(format!("{}/web/#/details?id={}", config.base, entry.id));
                let (name, episode) = if entry.kind == "Episode" {
                    let (Some(s), Some(e), Some(series)) = (
                        entry.parent_index_number,
                        entry.index_number,
                        entry.series_name.as_deref(),
                    ) else {
                        continue;
                    };
                    (series, format!("S{s:02}E{e:02}"))
                } else {
                    (entry.name.as_str(), String::new())
                };
                let year = entry
                    .production_year
                    .map(|y| y.to_string())
                    .unwrap_or_default();
                for title in [Some(name), entry.original_title.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if let Some(k) = key(title, &year, &episode) {
                        result.entries.insert(k, loc.clone());
                    }
                }
                if let Some(ids) = entry.provider_ids
                    && let Some(imdb) = ids.get("Imdb")
                {
                    result.entries.insert(format!("imdb:{imdb}:{episode}"), loc);
                }
                result.count += 1;
            }
            if offset >= page.total_record_count {
                break;
            }
        }
        Ok(result)
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Page {
    items: Vec<MediaItem>,
    total_record_count: usize,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MediaItem {
    id: String,
    name: String,
    #[serde(rename = "Type")]
    kind: String,
    series_name: Option<String>,
    production_year: Option<u16>,
    original_title: Option<String>,
    parent_index_number: Option<u32>,
    index_number: Option<u32>,
    provider_ids: Option<HashMap<String, String>>,
}
impl Desk {
    fn scan_media(&mut self, config: MediaConfig, save: bool, cx: &mut Context<Self>) {
        if self.media.busy {
            return;
        }
        self.media.busy = true;
        self.media.error = None;
        if save {
            self.busy = true;
        }
        let source = config.clone();
        background(
            cx,
            move || Media::read(&source),
            move |app, res, cx| {
                app.media.busy = false;
                if save {
                    app.busy = false;
                }
                match res {
                    Ok(index) => {
                        if save {
                            let mut settings = app.settings.clone();
                            settings.media = config;
                            if !app.save_settings(settings) {
                                if app.modal.is_none() {
                                    app.flash("无法保存媒体库设置", true);
                                }
                                return;
                            }
                            app.hide();
                        }
                        app.media = index;
                        app.rebuild(cx);
                    }
                    Err(e) => {
                        let message = e.to_string();
                        app.media.error = Some(message.clone());
                        if save && app.modal.is_some() {
                            app.error = Some(message);
                        } else if save {
                            app.flash(message, true);
                        }
                    }
                }
            },
        );
        cx.notify();
    }
    pub fn refresh_media(&mut self, cx: &mut Context<Self>) {
        if !self.settings.media.is_empty() {
            self.scan_media(self.settings.media.clone(), false, cx);
        }
    }
    pub fn connect_media(&mut self, values: &[SharedString], cx: &mut Context<Self>) {
        let base = values[0].trim().trim_end_matches('/').to_string();
        let token = if values[1].is_empty() && self.settings.media.base == base {
            self.settings.media.token.clone()
        } else {
            values[1].trim().to_string()
        };
        if self.media.busy {
            self.error = Some("媒体库正在同步".into());
            return;
        }
        self.scan_media(
            MediaConfig {
                base,
                token,
                folder: None,
            },
            true,
            cx,
        );
    }
    pub fn pick_folder(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择媒体目录".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(folder) = paths.pop()
            {
                let _ = this.update(cx, |app, cx| {
                    if !app.busy && !app.locked && app.modal.is_none() {
                        app.scan_media(
                            MediaConfig {
                                folder: Some(folder),
                                ..Default::default()
                            },
                            true,
                            cx,
                        );
                    }
                });
            }
        })
        .detach();
    }
    pub fn disconnect_media(&mut self, cx: &mut Context<Self>) {
        if self.media.busy || self.locked {
            return;
        }
        let mut settings = self.settings.clone();
        settings.media = MediaConfig::default();
        if self.save_settings(settings) {
            self.media = Media::default();
            self.rebuild(cx);
        } else {
            self.flash("无法断开媒体库", true);
        }
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn directory_requires_year_or_episode_and_ignores_hidden_files() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "Sea.2021.2160p.mkv",
            "Storm.S2E3.mp4",
            "海洋2024.mp4",
            ".Hidden.2020.mkv",
            "Sea.2022.txt",
        ] {
            std::fs::write(dir.path().join(name), []).unwrap();
        }
        let m = Media::scan(dir.path()).unwrap();
        assert_eq!(m.count, 3);
        assert!(m.entries.contains_key("film:2024:海洋"));
        let mut i = Item {
            title: "Sea".into(),
            ..Default::default()
        };
        Arc::make_mut(&mut i.meta).year = "2021".into();
        assert!(m.find(&i).is_some());
        i.kind = ADULT.into();
        assert!(m.find(&i).is_none());
        i.kind = "剧集".into();
        i.title = "Storm".into();
        Arc::make_mut(&mut i.meta).season = "S02E03".into();
        assert!(m.find(&i).is_some());
        Arc::make_mut(&mut i.meta).season = "S02E04".into();
        assert!(m.find(&i).is_none());
    }
    #[test]
    fn jellyfin_paging_does_not_send_titles_or_key_in_url() {
        use tiny_http::{Response, Server};
        let s = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", s.server_addr());
        let t = std::thread::spawn(move || {
            for n in 0..2 {
                let r = s.recv_timeout(Duration::from_secs(4)).unwrap().unwrap();
                assert!(!r.url().contains("TESTTOKEN"));
                assert!(r.url().contains(&format!("StartIndex={n}")));
                assert!(
                    r.headers().iter().any(|h| h.field.equiv("Authorization")
                        && h.value.as_str().contains("TESTTOKEN"))
                );
                r.respond(Response::from_string(format!(r#"{{"TotalRecordCount":2,"Items":[{{"Id":"a{n}","Name":"Film","Type":"Movie","ProductionYear":2024,"ProviderIds":{{"Imdb":"tt0{n}"}}}}]}}"#))).unwrap();
            }
        });
        let media = Media::jellyfin(&MediaConfig {
            base,
            token: "TESTTOKEN".into(),
            folder: None,
        })
        .unwrap();
        t.join().unwrap();
        assert_eq!(media.count, 2);
        assert!(media.entries.contains_key("imdb:tt01:"));
    }
}
