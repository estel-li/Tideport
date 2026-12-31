use crate::{feed::Item, secrets::Secret};
use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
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
    pub base: String,
    pub user: String,
    pub pass: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    pub feeds: Vec<Feed>,
    pub qb: Option<Endpoint>,
}

impl Settings {
    pub fn load() -> Result<Self> {
        match Secret::Connections.read()? {
            Some(s) => Ok(serde_json::from_slice(&s).context("本机连接设置无法解析")?),
            None => Ok(Self::default()),
        }
    }
    pub fn save(&self) -> Result<()> {
        if self.feeds.is_empty() && self.qb.is_none() {
            return Secret::Connections.remove();
        }
        Secret::Connections.write(&serde_json::to_vec(self)?)
    }
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Library {
    pub grid: bool,
    pub stars: BTreeMap<String, Item>,
    pub sent: BTreeMap<String, String>,
    pub paths: DownloadPaths,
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
        for item in library.stars.values_mut() {
            item.normalize_kind();
        }
        Ok(library)
    }
    pub fn save(&self) -> Result<()> {
        write_private(&Self::path()?, &serde_json::to_vec(self)?)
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
