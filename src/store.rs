use crate::{
    feed::{ADULT, Item},
    secrets::Secret,
};
use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub fn data_dir() -> Result<PathBuf> {
    Ok(ProjectDirs::from("app", "Tideport", "Tideport")
        .context("找不到应用数据目录")?
        .data_local_dir()
        .to_owned())
}

pub fn private_file(path: &Path, truncate: bool) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(truncate);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("应用数据路径无效")?)?;
    let tmp = path.with_extension("tmp");
    let mut out = private_file(&tmp, true)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    drop(out);
    fs::rename(tmp, path)?;
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Feed {
    pub label: String,
    pub url: String,
    #[serde(default = "default_minutes")]
    pub minutes: u16,
    #[serde(default)]
    pub no_art: bool,
    #[serde(skip)]
    pub namespace: String,
}

impl Feed {
    pub fn archive_id(&self) -> String {
        // M-Team rotates the signature and timestamp independently of the
        // account and filter settings. Never drop identity fields for other sites.
        let raw = self.url.trim();
        if let Ok(mut url) = url::Url::parse(raw)
            && url.origin().ascii_serialization() == "https://rss.m-team.cc"
            && url.path() == "/api/rss/fetch"
            && url.query_pairs().any(|(k, v)| k == "uid" && !v.is_empty())
        {
            let mut params: Vec<_> = url
                .query_pairs()
                .into_owned()
                .filter(|(k, _)| !matches!(k.as_str(), "t" | "sign"))
                .collect();
            params.sort();
            url.query_pairs_mut().clear().extend_pairs(params);
            return format!("{:x}", Sha256::digest(url.as_str().as_bytes()));
        }
        format!("{:x}", Sha256::digest(raw.as_bytes()))
    }
    pub fn scope(&self) -> &str {
        if self.namespace.is_empty() {
            &self.label
        } else {
            &self.namespace
        }
    }
}

fn default_minutes() -> u16 {
    15
}

impl Default for Feed {
    fn default() -> Self {
        Self {
            label: String::new(),
            url: String::new(),
            minutes: default_minutes(),
            no_art: false,
            namespace: String::new(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Endpoint {
    #[serde(default = "default_name")]
    pub name: String,
    pub base: String,
    pub user: String,
    pub pass: String,
}

fn default_name() -> String {
    "NAS".into()
}

impl Endpoint {
    pub fn key(&self) -> String {
        DownloadPaths::key(self, "device", "")
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub feeds: Vec<Feed>,
    // Preserve the 0.4 connection as the active downloader on upgrade.
    pub qb: Option<Endpoint>,
    #[serde(default)]
    pub other_qb: Vec<Endpoint>,
    #[serde(default)]
    pub routes: BTreeMap<String, String>,
    #[serde(default)]
    pub media: crate::media::MediaConfig,
}

impl Settings {
    pub fn devices(&self) -> impl Iterator<Item = &Endpoint> {
        self.qb.iter().chain(self.other_qb.iter())
    }
    pub fn target(&self, kind: &str) -> Option<&Endpoint> {
        self.routes
            .get(kind)
            .and_then(|name| self.devices().find(|e| &e.name == name))
            .or(self.qb.as_ref())
    }
    pub fn activate(&mut self, name: &str) {
        if let Some(index) = self.other_qb.iter().position(|e| e.name == name)
            && let Some(active) = self.qb.as_mut()
        {
            std::mem::swap(active, &mut self.other_qb[index]);
        }
    }
    pub fn forget_active(&mut self) {
        if let Some(old) = self.qb.take() {
            self.routes.retain(|_, name| name != &old.name);
        }
        self.qb = self.other_qb.pop();
    }
    pub fn configure(&mut self, endpoint: Endpoint, new: bool, kinds: &[String]) -> Result<()> {
        anyhow::ensure!(
            !endpoint.name.is_empty()
                && endpoint.name.chars().count() <= 20
                && !endpoint.name.contains("://"),
            "请填写 1 到 20 字的下载器名称"
        );
        anyhow::ensure!(
            !self
                .devices()
                .skip(usize::from(!new))
                .any(|e| e.name == endpoint.name || e.key() == endpoint.key()),
            "下载器名称或地址与账号组合已存在"
        );
        if let Some(old) = self.qb.take() {
            if new {
                self.other_qb.push(old)
            } else {
                self.routes.retain(|_, name| name != &old.name);
            }
        }
        for kind in kinds {
            self.routes.insert(kind.clone(), endpoint.name.clone());
        }
        self.qb = Some(endpoint);
        Ok(())
    }
    pub fn load() -> Result<Self> {
        match Secret::Connections.read()? {
            Some(s) => Ok(serde_json::from_slice(&s).context("本机连接设置无法解析")?),
            None => Ok(Self::default()),
        }
    }
    pub fn save(&self) -> Result<()> {
        if self.feeds.is_empty() && self.media.is_empty() && self.qb.is_none() {
            return Secret::Connections.remove();
        }
        Secret::Connections.write(&serde_json::to_vec(self)?)
    }
}

// Flatten the snapshot so library.json from earlier releases still loads.
#[derive(Serialize, Deserialize, Clone)]
pub struct Favorite {
    #[serde(flatten)]
    pub item: Arc<Item>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_at_ms: Option<i64>,
}

impl Favorite {
    pub fn new(item: &Item, saved_at_ms: i64) -> Self {
        Self {
            item: Arc::new(Self::snapshot(item)),
            saved_at_ms: Some(saved_at_ms),
        }
    }

    // A detached favorite should behave the same before and after a restart.
    // Keep the local poster key, but only use live entries for remote requests.
    fn snapshot(item: &Item) -> Item {
        let mut copy = item.clone();
        copy.url = None;
        let meta = Arc::make_mut(&mut copy.meta);
        meta.poster.clear();
        meta.gallery.clear();
        meta.detail.clear();
        meta.station_image = false;
        copy
    }

    pub fn refresh(&mut self, live: &mut Item) -> bool {
        if self.item.kind == ADULT && live.kind != ADULT {
            live.kind = ADULT.into();
        }
        let updated = Self::snapshot(live);
        if *self.item == updated {
            return false;
        }
        self.item = Arc::new(updated);
        true
    }
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Library {
    pub grid: bool,
    pub prefs: crate::preferences::Preferences,
    pub browsed: Vec<String>,
    pub stars: BTreeMap<String, Favorite>,
    pub sent: BTreeMap<String, String>,
    pub paths: DownloadPaths,
    pub history: Vec<crate::nas::History>,
}

impl Library {
    fn path() -> Result<PathBuf> {
        Ok(data_dir()?.join("library.json"))
    }
    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        let mut library: Self = serde_json::from_slice(&fs::read(path)?)?;
        for favorite in library.stars.values_mut() {
            Arc::make_mut(&mut favorite.item).normalize_kind();
        }
        Ok(library)
    }
    pub fn save(&self) -> Result<()> {
        write_private(&Self::path()?, &serde_json::to_vec(self)?)
    }
    pub fn favorites(&self, demo: bool) -> impl Iterator<Item = &Arc<Item>> {
        self.stars
            .values()
            .map(|f| &f.item)
            .filter(move |item| demo || !item.id.starts_with("demo-"))
    }
    pub fn saved_at(&self, id: &str) -> Option<i64> {
        self.stars.get(id)?.saved_at_ms
    }
}

// Path defaults are local UI preferences. An endpoint or account change must
// never send a job to a directory learned from a different downloader.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct DownloadPaths(BTreeMap<String, String>);

impl DownloadPaths {
    fn key(qb: &Endpoint, group: &str, name: &str) -> String {
        let base = qb.base.trim().trim_end_matches('/');
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{base}\0{}\0{group}\0{}",
                qb.user.trim(),
                name.trim()
            ))
        )
    }

    pub fn lookup(&self, qb: &Endpoint, kind: &str, category: &str) -> Option<&str> {
        self.0
            .get(&Self::key(qb, "category", category))
            .or_else(|| self.0.get(&Self::key(qb, "kind", kind)))
            .map(String::as_str)
    }

    // Only call after qB confirms creation. Clearing the path opts back into
    // the server default. A manually overridden path applies to both scopes.
    pub fn remember(&mut self, qb: &Endpoint, kind: &str, category: &str, path: &str) {
        for (scope, name) in [("kind", kind), ("category", category)] {
            if name.trim().is_empty() {
                continue;
            }
            let key = Self::key(qb, scope, name);
            if path.trim().is_empty() {
                self.0.remove(&key);
            } else {
                self.0.insert(key, path.trim().into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_and_new_favorites_share_the_same_file() {
        let demo = &crate::feed::samples()[0];
        let old = serde_json::json!({"stars": {&demo.id: demo}, "grid":true});
        let mut library: Library = serde_json::from_value(old).unwrap();
        assert_eq!(library.saved_at(&demo.id), None);
        let mut live = Item {
            id: "live".into(),
            kind: "电影".into(),
            url: Some("https://example.org/download?secret=TEST".into()),
            ..Default::default()
        };
        let meta = Arc::make_mut(&mut live.meta);
        meta.poster_key = "offline-key".into();
        meta.poster = "https://example.org/poster.jpg".into();
        meta.gallery.push("https://example.org/gallery.jpg".into());
        meta.detail = "https://example.org/detail".into();
        let favorite = Favorite::new(&live, 1234);
        assert!(favorite.item.url.is_none() && favorite.item.meta.gallery.is_empty());
        assert!(live.url.is_some() && !live.meta.gallery.is_empty());
        library.stars.insert(live.id.clone(), favorite);
        let json = serde_json::to_string(&library).unwrap();
        assert!(!json.contains("example.org"));
        let mut restored: Library = serde_json::from_str(&json).unwrap();
        assert!(restored.grid);
        assert_eq!(restored.favorites(true).count(), 2);
        assert_eq!(restored.favorites(false).count(), 1);
        assert_eq!(restored.stars["live"].item.meta.poster_key, "offline-key");
        assert_eq!(restored.saved_at("live"), Some(1234));
        restored.stars.remove("live");
        assert!(restored.favorites(false).next().is_none());
        assert_eq!(restored.saved_at("live"), None);
    }

    #[test]
    fn refresh_keeps_save_time_and_stricter_classification() {
        let mut item = Item {
            kind: "电影".into(),
            ..Default::default()
        };
        let mut saved = Favorite::new(&item, 123);
        assert!(!saved.refresh(&mut item));
        item.kind = ADULT.into();
        item.source = "改名后".into();
        assert!(saved.refresh(&mut item));
        assert_eq!(saved.item.source, "改名后");
        assert_eq!(saved.item.kind, ADULT);
        item.kind = "其他".into();
        item.title = "更新".into();
        assert!(saved.refresh(&mut item));
        assert_eq!(item.kind, ADULT);
        assert_eq!(saved.item.kind, ADULT);
        assert_eq!(saved.item.title, "更新");
        assert_eq!(saved.saved_at_ms, Some(123));
    }

    #[test]
    fn download_paths_follow_resource_kind_and_explicit_category() {
        let qb = Endpoint {
            base: "http://nas.example:8080/".into(),
            user: "sample".into(),
            ..Default::default()
        };
        let mut lib: Library =
            serde_json::from_str(r#"{"grid":true,"stars":{},"sent":{}}"#).unwrap();
        lib.paths.remember(&qb, "电影", "", " /电影 ");
        lib.paths.remember(&qb, "剧集", "", "/shows");
        lib.paths.remember(&qb, "", "UHD", "/media/uhd");
        let bytes = serde_json::to_vec(&lib).unwrap();
        let mut paths = serde_json::from_slice::<Library>(&bytes).unwrap().paths;
        assert_eq!(paths.lookup(&qb, "电影", ""), Some("/电影"));
        assert_eq!(paths.lookup(&qb, "剧集", ""), Some("/shows"));
        assert_eq!(paths.lookup(&qb, "电影", " UHD "), Some("/media/uhd"));
        assert_eq!(paths.lookup(&qb, "", "UHD"), Some("/media/uhd"));
        assert_eq!(paths.lookup(&qb, "动漫", ""), None);
        let mut other = qb.clone();
        other.user = "another".into();
        assert_eq!(paths.lookup(&other, "电影", ""), None);
        other.base = "http://other.example".into();
        other.user = qb.user.clone();
        assert_eq!(paths.lookup(&other, "电影", ""), None);
        paths.remember(&qb, "电影", "", "/films");
        assert_eq!(paths.lookup(&qb, "电影", ""), Some("/films"));
        paths.remember(&qb, "电影", "", "");
        assert_eq!(paths.lookup(&qb, "电影", ""), None);
        assert_eq!(paths.lookup(&qb, "剧集", ""), Some("/shows"));
    }
}
