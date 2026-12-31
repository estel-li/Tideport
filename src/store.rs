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
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save(&self) -> Result<()> {
        write_private(&Self::path()?, &serde_json::to_vec(self)?)
    }
}
