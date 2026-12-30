use crate::feed::Item;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf};

const SERVICE: &str = "app.tideport.desktop";
const ACCOUNT: &str = "connections";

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
        match get_generic_password(SERVICE, ACCOUNT) {
            Ok(s) => Ok(serde_json::from_slice(&s).context("钥匙串中的设置无法解析")?),
            Err(e) if e.code() == -25300 => Ok(Self::default()),
            Err(_) => anyhow::bail!("无法读取 macOS 钥匙串，请允许访问后重新打开应用"),
        }
    }
    pub fn save(&self) -> Result<()> {
        if self.feeds.is_empty() && self.qb.is_none() {
            match delete_generic_password(SERVICE, ACCOUNT) {
                Err(e) if e.code() != -25300 => anyhow::bail!("无法移除钥匙串记录"),
                _ => return Ok(()),
            }
        }
        set_generic_password(SERVICE, ACCOUNT, &serde_json::to_vec(self)?)
            .context("无法写入 macOS 钥匙串")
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
        let dir = ProjectDirs::from("app", "Tideport", "Tideport").context("找不到配置目录")?;
        Ok(dir.data_local_dir().join("library.json"))
    }
    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }
    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension("tmp");
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        out.write_all(&serde_json::to_vec(self)?)?;
        out.sync_all()?;
        fs::rename(tmp, path)?;
        Ok(())
    }
}
