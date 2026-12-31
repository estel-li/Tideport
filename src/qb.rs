use crate::{store::Endpoint, torrent};
use anyhow::{Result, anyhow, bail, ensure};
use reqwest::{
    blocking::{Client, RequestBuilder, Response, multipart},
    redirect::Policy,
};
use serde::Deserialize;
use std::{collections::BTreeMap, thread, time::Duration};
use url::Url;

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Task {
    pub hash: String,
    pub infohash_v1: String,
    pub infohash_v2: String,
    pub name: String,
    pub progress: f64,
    pub size: u64,
    pub dlspeed: u64,
    pub upspeed: u64,
    pub state: String,
    pub save_path: String,
    pub category: String,
    pub tags: String,
    pub ratio: f64,
    pub num_seeds: i64,
    pub num_complete: i64,
    pub num_leechs: i64,
    pub last_activity: i64,
    pub added_on: i64,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub enum TaskFilter {
    #[default]
    All,
    Running,
    Downloading,
    Seeding,
    Paused,
    Stalled,
    Error,
}

impl TaskFilter {
    pub const TABS: [(Self, &'static str); 7] = [
        (Self::All, "全部"),
        (Self::Running, "运行中"),
        (Self::Downloading, "下载中"),
        (Self::Seeding, "做种中"),
        (Self::Paused, "已暂停"),
        (Self::Stalled, "停滞"),
        (Self::Error, "异常"),
    ];
    pub fn includes(self, t: &Task) -> bool {
        match self {
            Self::All => true,
            Self::Running => t.running(),
            Self::Downloading => !t.stopped() && t.progress < 1. && t.status() != "异常",
            Self::Seeding => t.status() == "做种中",
            Self::Paused => t.stopped(),
            Self::Stalled => t.stalled(),
            Self::Error => t.status() == "异常",
        }
    }
}
impl Task {
    pub const LONG_IDLE: i64 = 30 * 60;
    pub fn idle_seconds(&self, now: i64) -> Option<i64> {
        if !matches!(
            self.state.as_str(),
            "stalledDL" | "downloading" | "forcedDL"
        ) || self.progress >= 1.0
            || self.dlspeed > 0
        {
            return None;
        }
        let since = self.last_activity.max(self.added_on);
        (since > 0 && since <= now).then(|| now - since)
    }
    pub fn stalled(&self) -> bool {
        (self.state == "stalledDL" && self.progress < 1.0 && self.dlspeed == 0)
            || self
                .idle_seconds(chrono::Utc::now().timestamp())
                .is_some_and(|t| t >= Self::LONG_IDLE)
    }
    pub fn running(&self) -> bool {
        match self.state.as_str() {
            "error" | "missingFiles" | "queuedDL" | "queuedUP" | "unknown" => false,
            _ if self.stopped() => false,
            "downloading" | "uploading" | "metaDL" | "forcedMetaDL" | "checkingDL"
            | "checkingUP" | "checkingResumeData" | "moving" | "allocating" => true,
            // Forced or stalled torrents can remain idle for days.
            _ => self.dlspeed > 0 || self.upspeed > 0,
        }
    }
    pub fn stopped(&self) -> bool {
        self.state.starts_with("paused") || self.state.starts_with("stopped")
    }
    pub fn status(&self) -> &'static str {
        if self.stopped() {
            "已暂停"
        } else {
            match self.state.as_str() {
                "error" | "missingFiles" => "异常",
                "queuedDL" | "queuedUP" => "排队中",
                "checkingDL" | "checkingUP" | "checkingResumeData" => "校验中",
                "moving" => "移动中",
                "allocating" => "分配空间",
                "stalledDL" => "等待下载",
                "metaDL" | "forcedMetaDL" => "获取元数据",
                _ if self.progress >= 1.0 => "做种中",
                _ => "下载中",
            }
        }
    }
    pub fn matches(&self, h: &str) -> bool {
        !h.is_empty()
            && [&self.hash, &self.infohash_v1, &self.infohash_v2]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(h))
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ServerState {
    free_space_on_disk: Option<i64>,
    pub dl_info_speed: Option<u64>,
    pub up_info_speed: Option<u64>,
    #[serde(deserialize_with = "ratio_label")]
    pub global_ratio: Option<String>,
}

fn ratio_label<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) if !s.is_empty() => Some(s),
        serde_json::Value::Number(n) => n.as_f64().map(|v| format!("{v:.2}")),
        _ => None,
    })
}

impl ServerState {
    pub fn free(&self) -> Option<u64> {
        self.free_space_on_disk?.try_into().ok()
    }
}

#[derive(Deserialize)]
struct SyncData {
    torrents: Option<BTreeMap<String, Task>>,
    #[serde(default)]
    server_state: ServerState,
}

pub struct Snapshot {
    pub tasks: Vec<Task>,
    pub stats: ServerState,
}

#[derive(Clone)]
pub struct Qb {
    http: Client,
    base: String,
    origin: String,
    pub version: String,
    pub path: String,
}

fn response(request: RequestBuilder) -> Result<Response> {
    let r = request
        .send()
        .map_err(|_| anyhow!("无法连接 qB，请检查 WebUI 地址、证书和局域网权限"))?;
    match r.status().as_u16() {
        200..=299 => Ok(r),
        401 | 403 => bail!("qB 拒绝访问，请检查凭据或重新连接"),
        404 => bail!("找不到 WebUI 接口，请检查地址和版本"),
        n => bail!("qB 返回 HTTP {n}"),
    }
}

impl Qb {
    pub fn connect(endpoint: &Endpoint) -> Result<(Self, Snapshot)> {
        let base = endpoint.base.trim().trim_end_matches('/');
        let url = Url::parse(base).map_err(|_| anyhow!("请输入完整的 WebUI 地址"))?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host().is_some()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.username().is_empty()
                && url.password().is_none(),
            "请输入 HTTP 或 HTTPS 地址，账号和密码需单独填写"
        );
        let mut qb = Self {
            base: base.to_string(),
            http: Client::builder()
                .no_proxy()
                .cookie_store(true)
                .redirect(Policy::none())
                .timeout(Duration::from_secs(15))
                .connect_timeout(Duration::from_secs(6))
                .build()?,
            origin: url.origin().ascii_serialization(),
            version: String::new(),
            path: String::new(),
        };
        if !endpoint.user.is_empty() || !endpoint.pass.is_empty() {
            let login = response(
                qb.post("auth/login")
                    .form(&[("username", &endpoint.user), ("password", &endpoint.pass)]),
            )?;
            if login.status().as_u16() != 204 && login.text()?.trim() != "Ok." {
                bail!("qB 登录失败，请检查账号和密码")
            }
        }
        qb.version = response(qb.get("app/version"))?.text()?.trim().to_owned();
        ensure!(
            qb.version.len() < 32
                && qb
                    .version
                    .trim_start_matches('v')
                    .starts_with(|c: char| c.is_ascii_digit()),
            "地址没有返回 qB 版本"
        );
        qb.path = response(qb.get("app/defaultSavePath"))?
            .text()?
            .trim()
            .to_owned();
        let snapshot = qb.snapshot()?;
        Ok((qb, snapshot))
    }
    fn get(&self, method: &str) -> RequestBuilder {
        self.http
            .get(format!("{}/api/v2/{method}", self.base))
            .header("Origin", &self.origin)
    }
    fn post(&self, method: &str) -> RequestBuilder {
        self.http
            .post(format!("{}/api/v2/{method}", self.base))
            .header("Origin", &self.origin)
    }
    pub fn tasks(&self) -> Result<Vec<Task>> {
        let mut tasks: Vec<Task> = response(
            self.get("torrents/info")
                .query(&[("sort", "added_on"), ("reverse", "true")]),
        )?
        .json()
        .map_err(|_| anyhow!("读取下载列表失败，请重新连接 qB"))?;
        tasks.retain(|t| !t.hash.is_empty());
        Ok(tasks)
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        // A full sync delivers both live counters and the hash-keyed torrent map.
        // Keep task control available on proxies exposing only torrents/info.
        let sync = response(self.get("sync/maindata").query(&[("rid", 0)]))
            .and_then(|r| Ok(r.json::<SyncData>()?));
        match sync {
            Ok(data) => {
                let Some(torrents) = data.torrents else {
                    // Some servers omit the map on an empty list. Keep their
                    // disk counters, but verify the list before adding anything.
                    return Ok(Snapshot {
                        tasks: self.tasks()?,
                        stats: data.server_state,
                    });
                };
                let mut tasks: Vec<_> = torrents
                    .into_iter()
                    .filter(|(key, _)| !key.is_empty())
                    .map(|(hash, mut t)| {
                        t.hash = hash;
                        t
                    })
                    .collect();
                tasks.sort_by_key(|t| std::cmp::Reverse(t.added_on));
                Ok(Snapshot {
                    tasks,
                    stats: data.server_state,
                })
            }
            Err(_) => Ok(Snapshot {
                tasks: self.tasks()?,
                stats: ServerState::default(),
            }),
        }
    }
    pub fn change(&self, task: &Task) -> Result<Vec<Task>> {
        let modern = !self.version.trim_start_matches('v').starts_with("4.");
        let action = match (modern, task.stopped()) {
            (true, true) => "start",
            (true, false) => "stop",
            (false, true) => "resume",
            (false, false) => "pause",
        };
        response(
            self.post(&format!("torrents/{action}"))
                .form(&[("hashes", &task.hash)]),
        )?;
        self.tasks()
    }
    pub fn add(
        &self,
        data: Vec<u8>,
        path: String,
        category: String,
        tags: String,
    ) -> Result<(Vec<Task>, String, bool)> {
        let hashes = torrent::hashes(&data)?;
        let lookup = |tasks: &[Task]| {
            tasks
                .iter()
                .find(|t| hashes.iter().any(|h| t.matches(h)))
                .map(|t| t.hash.clone())
        };
        let old = self.tasks()?;
        if let Some(hash) = lookup(&old) {
            return Ok((old, hash, false));
        }
        let part = multipart::Part::bytes(data)
            .file_name("tideport.torrent")
            .mime_str("application/x-bittorrent")?;
        let mut form = multipart::Form::new().part("torrents", part);
        for (key, value) in [("savepath", path), ("category", category), ("tags", tags)] {
            if !value.trim().is_empty() {
                form = form.text(key, value.trim().to_owned())
            }
        }
        let answer = response(self.post("torrents/add").multipart(form))?.text()?;
        ensure!(
            !answer.trim().eq_ignore_ascii_case("Fails."),
            "qB 未接受种子，请检查种子和保存路径"
        );
        for wait in [100, 350, 950, 1600] {
            thread::sleep(Duration::from_millis(wait));
            let items = self.tasks()?;
            if let Some(hash) = lookup(&items) {
                return Ok((items, hash, true));
            }
        }
        bail!("已提交但未在 qB 列表中确认，请先检查 NAS 任务")
    }
}

#[test]
fn running_filter_distinguishes_active_work_from_idle_torrents() {
    for (state, speed, running) in [
        ("downloading", 1, true),
        ("uploading", 5, true),
        ("checkingUP", 0, true),
        ("moving", 0, true),
        ("metaDL", 0, true),
        ("forcedUP", 0, false),
        ("forcedDL", 25, true),
        ("stalledDL", 0, false),
        ("stalledUP", 0, false),
        ("queuedDL", 5, false),
        ("queuedUP", 0, false),
        ("stoppedDL", 1, false),
        ("pausedUP", 0, false),
        ("missingFiles", 0, false),
        ("error", 0, false),
    ] {
        let task = Task {
            state: state.into(),
            upspeed: speed,
            ..Default::default()
        };
        assert_eq!(TaskFilter::Running.includes(&task), running, "{state}");
        assert!(TaskFilter::All.includes(&task));
    }
}

#[test]
fn long_idle_excludes_paused_and_active_tasks() {
    let mut t = Task {
        state: "downloading".into(),
        last_activity: 100,
        ..Default::default()
    };
    assert_eq!(t.idle_seconds(1900), Some(Task::LONG_IDLE));
    assert_eq!(t.idle_seconds(20), None);
    t.dlspeed = 1;
    assert_eq!(t.idle_seconds(1900), None);
    t.dlspeed = 0;
    t.state = "stoppedDL".into();
    assert_eq!(t.idle_seconds(1900), None);
}
