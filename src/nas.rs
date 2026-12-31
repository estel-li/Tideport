//! Download sessions, staged deliveries and the local confirmation ledger.
//! Torrent bytes, file names, device credentials and tracker URLs stay out of the ledger.
use crate::{
    app::{AdultAccess, Desk, Form, Page, background},
    display::bytes,
    feed::{self, ADULT, Item},
    qb::{Qb, ServerState, Snapshot, Task},
    store::Endpoint,
    torrent,
};
use anyhow::{Result, anyhow, bail, ensure};
use gpui::{Context, SharedString, Window};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Serialize, Deserialize)]
pub struct History {
    pub device: String,
    pub item: Option<String>,
    pub hash: String,
    pub adult: bool,
    pub size: u64,
    pub sent: i64,
    pub complete: Option<i64>,
    pub duplicate: bool,
}

#[derive(Clone)]
pub enum Source {
    Feed(Arc<Item>),
    File(PathBuf),
}

impl Source {
    pub fn item(&self) -> Option<&Item> {
        match self {
            Self::Feed(i) => Some(i),
            Self::File(_) => None,
        }
    }
    pub fn kind(&self) -> &str {
        self.item().map_or("", |i| &i.kind)
    }
    pub fn size(&self) -> u64 {
        self.item().map_or(0, |i| i.size)
    }
    pub fn title(&self) -> String {
        match self {
            Self::Feed(i) => i.title.clone(),
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Feed(a), Self::Feed(b)) => a.id == b.id,
            (Self::File(a), Self::File(b)) => a == b,
            _ => false,
        }
    }
    fn read(&self) -> Result<Vec<u8>> {
        const LIMIT: u64 = 16 * 1024 * 1024;
        match self {
            Self::Feed(i) => feed::fetch(
                i.url
                    .as_deref()
                    .ok_or_else(|| anyhow!("缺少有效的种子链接，请刷新订阅"))?,
                LIMIT,
            ),
            Self::File(path) => {
                ensure!(is_torrent(path), "请选择 .torrent 文件");
                let file = std::fs::File::open(path).map_err(|_| anyhow!("无法打开本地种子"))?;
                ensure!(
                    file.metadata()
                        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT),
                    "种子文件过大或不可读"
                );
                let mut buf = vec![];
                file.take(LIMIT + 1)
                    .read_to_end(&mut buf)
                    .map_err(|_| anyhow!("无法读取本地种子"))?;
                ensure!(buf.len() as u64 <= LIMIT, "种子文件过大");
                Ok(buf)
            }
        }
    }
}

fn is_torrent(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
}

pub struct Row {
    pub source: Source,
    pub selected: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Nas {
    pub rows: Vec<Row>,
    pub history_open: bool,
    pub categories_open: bool,
    pub stats: ServerState,
    pub speeds: VecDeque<(u64, u64)>,
    pub kinds: Vec<String>,
    pub target: Option<String>,
    pub allow_unknown: bool,
    pub cancel: Option<Arc<AtomicBool>>,
    private_delivery: bool,
    pub similar: Option<String>,
}

impl Nas {
    pub fn refresh_basket(&mut self, items: &[Arc<Item>], access: AdultAccess) {
        if self.rows.is_empty() {
            return;
        }
        let live: HashMap<_, _> = items.iter().map(|i| (i.id.as_str(), i)).collect();
        for row in &mut self.rows {
            if let Source::Feed(i) = &mut row.source
                && let Some(current) = live.get(i.id.as_str())
            {
                let mut copy = (***current).clone();
                if i.kind == ADULT {
                    copy.kind = ADULT.into();
                }
                copy.url = None;
                *i = Arc::new(copy);
            }
        }
        if access != AdultAccess::Unlocked {
            self.rows.retain(|row| row.source.kind() != ADULT);
        }
    }
    pub fn lock_private(&mut self) {
        self.similar = None;
        if self.private_delivery
            && let Some(cancel) = &self.cancel
        {
            cancel.store(true, Ordering::Relaxed);
        }
        self.rows.retain(|row| row.source.kind() != ADULT);
    }
    pub fn reset_device(&mut self) {
        self.stats = ServerState::default();
        self.speeds.clear();
        self.categories_open = false;
    }
    fn push(&mut self, source: Source) {
        self.rows.push(Row {
            source,
            selected: true,
            error: None,
        });
        self.history_open = false;
    }
}

impl Form {
    pub fn sources(&self) -> Vec<Source> {
        match self {
            Form::Send(i) => vec![Source::Feed(Arc::new((**i).clone()))],
            Form::Local(path) => vec![Source::File(path.clone())],
            Form::Batch(sources) => sources.clone(),
            _ => vec![],
        }
    }
    pub fn common_kind(&self) -> String {
        let sources = self.sources();
        let first = sources.first().map_or("", Source::kind);
        if sources.iter().all(|i| i.kind() == first) {
            first.into()
        } else {
            String::new()
        }
    }
    pub fn mixed(&self) -> bool {
        matches!(self, Form::Batch(sources) if sources.windows(2).any(|p| p[0].kind() != p[1].kind()))
    }
    pub fn delivery(&self) -> bool {
        matches!(self, Form::Send(_) | Form::Local(_) | Form::Batch(_))
    }
}

impl Desk {
    pub fn in_basket(&self, item: &Item) -> bool {
        self.nas
            .rows
            .iter()
            .any(|r| r.source.item().is_some_and(|i| i.id == item.id))
    }
    pub fn basket_count(&self) -> usize {
        self.nas
            .rows
            .iter()
            .filter(|r| r.source.kind() != ADULT || self.adult == AdultAccess::Unlocked)
            .count()
    }
    pub fn toggle_basket(&mut self, item: &Item, cx: &mut Context<Self>) {
        if self.busy
            || self.desktop.shield
            || self.modal.is_some()
            || item.kind == ADULT && self.adult != AdultAccess::Unlocked
        {
            return;
        }
        let mut copy = item.clone();
        // Resolve the latest live URL again on confirmation, never keep stale credentials.
        copy.url = None;
        let source = Source::Feed(Arc::new(copy));
        if let Some(idx) = self.nas.rows.iter().position(|r| r.source.same(&source)) {
            self.nas.rows.remove(idx);
            self.flash("已从下载篮移除", false);
        } else {
            let duplicate = self
                .nas
                .rows
                .iter()
                .filter_map(|r| r.source.item())
                .any(|i| crate::discovery::same_release(item, i));
            self.nas.push(source);
            if duplicate {
                self.flash(
                    "下载篮有相似版本，发送前请核对。相同种子会自动跳过。",
                    false,
                );
            } else {
                self.flash("已加入下载篮", false);
            }
        }
        cx.notify()
    }
    pub fn dropped_torrents(
        &mut self,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.modal.is_some() || self.enlarged.is_some() || self.desktop.shield {
            return;
        }
        let total = paths.len();
        let mut torrents: Vec<_> = paths.into_iter().filter(|p| is_torrent(p)).collect();
        if torrents.is_empty() {
            self.flash("请选择或拖入 .torrent 种子文件", true);
        } else if total == 1 && self.settings.qb.is_some() {
            self.open(Form::Local(torrents.remove(0)), w, cx);
        } else {
            let mut added = 0;
            for path in torrents {
                let source = Source::File(path);
                if !self.nas.rows.iter().any(|r| r.source.same(&source)) {
                    self.nas.push(source);
                    added += 1;
                }
            }
            self.nas.history_open = false;
            self.navigate(Page::Basket, w, cx);
            self.flash(
                format!(
                    "已加入 {added} 个种子，跳过 {} 个重复或非种子文件",
                    total - added
                ),
                false,
            );
        }
        cx.notify()
    }
    pub fn switch_device(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.desktop.shield
            || self.locked
            || !self.settings.other_qb.iter().any(|e| e.name == name)
        {
            return;
        }
        let mut settings = self.settings.clone();
        settings.activate(name);
        if !self.save_settings(settings) {
            if self.modal.is_none() {
                self.flash("无法保存下载器切换", true);
            }
            return;
        }
        self.reset_downloader(cx);
        if self.modal.is_some() {
            self.open(Form::Qb, w, cx);
        }
        cx.notify()
    }
    pub fn configure_device(&mut self, values: &[SharedString], new: bool, cx: &mut Context<Self>) {
        if self.desktop.shield || self.locked {
            return;
        }
        let mut target = Endpoint {
            name: values[0].trim().to_owned(),
            base: values[1].trim().trim_end_matches('/').to_owned(),
            user: values[2].trim().to_owned(),
            pass: values[3].to_string(),
        };
        if !new
            && target.pass.is_empty()
            && let Some(old) = &self.settings.qb
            && old.key() == target.key()
        {
            target.pass.clone_from(&old.pass);
        }
        let mut settings = self.settings.clone();
        if let Err(e) = settings.configure(target.clone(), new, &self.nas.kinds) {
            self.error = Some(e.to_string());
            return;
        }
        self.start();
        background(
            cx,
            move || Qb::connect(&target),
            move |app, res, cx| {
                app.busy = false;
                match res {
                    Ok((qb, snapshot)) => {
                        if !app.save_settings(settings) {
                            return;
                        }
                        app.tasks.clear();
                        app.nas.reset_device();
                        app.active_task.clear();
                        app.flash(format!("已连接 qBittorrent {}", qb.version), false);
                        app.accept_snapshot(qb, snapshot, cx);
                        app.hide();
                    }
                    Err(e) => app.error = Some(e.to_string()),
                }
            },
        );
    }
    pub fn accept_snapshot(&mut self, qb: Qb, snapshot: Snapshot, cx: &mut Context<Self>) {
        let Snapshot { tasks, stats } = snapshot;
        let speed =
            |field: fn(&Task) -> u64| tasks.iter().map(field).fold(0u64, u64::saturating_add);
        self.nas.speeds.push_back((
            stats.dl_info_speed.unwrap_or_else(|| speed(|t| t.dlspeed)),
            stats.up_info_speed.unwrap_or_else(|| speed(|t| t.upspeed)),
        ));
        if self.nas.speeds.len() > 50 {
            self.nas.speeds.pop_front();
        }
        if self.qb.is_none()
            && self.page == Page::Tasks
            && !self.active_task.is_empty()
            && let Some(index) = tasks.iter().position(|t| t.matches(&self.active_task))
        {
            self.scroll
                .scroll_to_item(index, gpui::ScrollStrategy::Center);
        }
        self.nas.stats = stats;
        self.qb = Some(qb);
        self.status = None;
        self.update_tasks(tasks, cx);
    }
    pub fn update_tasks(&mut self, tasks: Vec<Task>, cx: &mut Context<Self>) {
        let completed = completed_since(&self.tasks, &tasks);
        let mut changed = false;
        if let Some(device) = self.settings.qb.as_ref().map(Endpoint::key) {
            let done: HashSet<_> = tasks
                .iter()
                .filter(|t| t.progress >= 1.)
                .map(|t| &t.hash)
                .collect();
            for entry in &mut self.library.history {
                if entry.device == device && entry.complete.is_none() && done.contains(&entry.hash)
                {
                    entry.complete = Some(chrono::Utc::now().timestamp());
                    changed = true;
                }
            }
        }
        self.tasks = tasks;
        if changed && !self.locked && self.library.save().is_err() {
            self.flash("无法更新本地下载记录", true);
        }
        if completed > 0 {
            self.announce(&format!("有 {completed} 个下载任务已完成"), cx);
        }
    }
    fn related_download(&self, item: &Item) -> Option<String> {
        if item.kind == ADULT && self.adult != AdultAccess::Unlocked {
            return None;
        }
        let mut matching = HashSet::new();
        let mut hidden = HashSet::new();
        for other in self
            .items
            .iter()
            .chain(self.library.stars.values().map(|f| &f.item))
        {
            if other.kind == ADULT && self.adult != AdultAccess::Unlocked {
                hidden.insert(other.id.as_str());
            } else if other.id != item.id
                && self.library.sent.contains_key(&other.id)
                && crate::discovery::same_release(item, other)
            {
                matching.insert(other.id.as_str());
            }
        }
        let mut restricted = HashSet::new();
        let mut prior = None;
        for entry in self.library.history.iter().rev() {
            if self.adult != AdultAccess::Unlocked
                && (entry.adult || entry.item.as_deref().is_some_and(|id| hidden.contains(id)))
            {
                restricted.insert(entry.hash.as_str());
                continue;
            }
            if prior.is_none()
                && entry
                    .item
                    .as_deref()
                    .is_some_and(|id| matching.contains(id))
            {
                let label = self
                    .settings
                    .devices()
                    .find(|e| e.key() == entry.device)
                    .map_or("已移除设备", |e| e.name.as_str());
                prior = Some(format!("「{label}」有同一作品的发送记录"));
            }
        }
        if let Some(active) = &self.settings.qb
            && self.tasks.iter().any(|task| {
                !restricted.contains(task.hash.as_str()) && task_matches_work(item, &task.name)
            })
        {
            return Some(format!("「{}」当前已有相似任务", active.name));
        }
        prior.or_else(|| (!matching.is_empty()).then(|| "本机曾发送过同一作品".to_owned()))
    }

    pub fn begin_delivery(&mut self, form: &Form) {
        self.nas.similar = match form {
            Form::Send(i) => self.related_download(i),
            _ => None,
        };
        self.nas.allow_unknown = false;
        let sources = form.sources();
        let targets: HashSet<_> = sources
            .iter()
            .filter_map(|s| self.settings.target(s.kind()))
            .map(|e| &e.name)
            .collect();
        self.nas.target = if targets.len() == 1 {
            targets.into_iter().next().cloned()
        } else {
            None
        };
    }
    pub fn delivery_target(&self, kind: &str) -> Option<&Endpoint> {
        match self.nas.target.as_deref() {
            None => self.settings.target(kind),
            Some(name) => self.settings.devices().find(|e| e.name == name),
        }
    }
    pub fn choose_target(&mut self, name: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.nas.target == name {
            return;
        }
        let Some(form) = &self.modal else { return };
        self.nas.target = name;
        self.nas.allow_unknown = false;
        self.error = None;
        let category = self.fields[1].read(cx).value();
        self.suggested_path = self.path_for(&form.common_kind(), category.as_ref(), form.mixed());
        let path = self.suggested_path.clone();
        self.fields[0].update(cx, |input, cx| input.set_value(path, w, cx));
        cx.notify();
    }
    pub fn path_for(&self, kind: &str, category: &str, mixed: bool) -> String {
        if self.nas.target.is_none() || mixed {
            return String::new();
        }
        let Some(target) = self.delivery_target(kind) else {
            return String::new();
        };
        self.library
            .paths
            .lookup(target, kind, category)
            .or_else(|| {
                self.settings
                    .qb
                    .as_ref()
                    .filter(|e| e.name == target.name)
                    .and(self.qb.as_ref())
                    .map(|q| q.path.as_str())
            })
            .unwrap_or_default()
            .to_owned()
    }
    // Use the same path both for the confirmation preview and the actual request.
    pub fn delivery_path(
        &self,
        form: &Form,
        endpoint: &Endpoint,
        kind: &str,
        path: &str,
        category: &str,
    ) -> String {
        if path.is_empty() && (form.mixed() || self.nas.target.is_none()) {
            self.library
                .paths
                .lookup(endpoint, kind, category)
                .unwrap_or_default()
                .to_owned()
        } else {
            path.to_owned()
        }
    }
    pub fn matching_history(&self, query: &str) -> Vec<usize> {
        let items: HashMap<_, _> = self
            .library
            .stars
            .values()
            .map(|f| &f.item)
            .chain(&self.items)
            .map(|i| (i.id.as_str(), i))
            .collect();
        let active = self.settings.qb.as_ref().map(Endpoint::key);
        let tasks: HashMap<_, _> = self.tasks.iter().map(|t| (t.hash.as_str(), t)).collect();
        self.library
            .history
            .iter()
            .enumerate()
            .rev()
            .filter_map(|(idx, h)| {
                let item = h.item.as_ref().and_then(|i| items.get(i.as_str()));
                if self.adult != AdultAccess::Unlocked
                    && (h.adult || item.is_some_and(|i| i.kind == ADULT))
                {
                    return None;
                }
                let matches = query.is_empty()
                    || h.hash.contains(query)
                    || item.is_some_and(|i| i.title.to_lowercase().contains(query))
                    || active.as_ref() == Some(&h.device)
                        && tasks
                            .get(h.hash.as_str())
                            .is_some_and(|t| t.name.to_lowercase().contains(query));
                matches.then_some(idx)
            })
            .collect()
    }
    pub fn history_task(&self, h: &History) -> Option<&Task> {
        if self.settings.qb.as_ref()?.key() != h.device {
            return None;
        }
        self.tasks.iter().find(|t| t.matches(&h.hash))
    }
}

// Parse only release-name markers, avoiding the HTML metadata extractor on
// potentially thousands of qB task names. A warning never suppresses a submit.
fn task_matches_work(item: &Item, name: &str) -> bool {
    use crate::discovery::{episode_number, normalize};
    use regex::Regex;
    use std::sync::LazyLock;
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:(?P<year>(?:19|20)\d{2})|(?P<season>S\d{1,3}(?:E\d{1,4}(?:-E?\d{1,4})?)?)|(?P<imdb>tt\d{4,12})|(?:douban|豆瓣)[ .:#-]*(?P<db>\d{3,12}))\b"
    ).unwrap()
    });
    let m = &item.meta;
    if !matches!(
        item.kind.as_str(),
        "电影" | "纪录片" | "剧集" | "动漫" | "综艺"
    ) || (m.season.is_empty() && !matches!(item.kind.as_str(), "电影" | "纪录片"))
    {
        return false;
    }
    let raw = name.replace('_', " ");
    let mut end = raw.len();
    let mut year = "";
    let mut season = "";
    let mut same_id = false;
    for cap in MARK.captures_iter(&raw) {
        let pos = cap.get(0).unwrap().start();
        if pos > 0 {
            end = end.min(pos);
        }
        if let Some(v) = cap.name("year")
            && pos > 0
            && year.is_empty()
        {
            year = v.as_str();
        }
        if let Some(v) = cap.name("season") {
            if !season.is_empty() {
                return false;
            }
            season = v.as_str();
        }
        for (key, expected) in [("imdb", &m.imdb_id), ("db", &m.douban_id)] {
            if let Some(v) = cap.name(key)
                && !expected.is_empty()
            {
                if !v.as_str().eq_ignore_ascii_case(expected) {
                    return false;
                }
                same_id = true;
            }
        }
    }
    if episode_number(season) != episode_number(&m.season) {
        return false;
    }
    if same_id {
        return true;
    }
    if year.is_empty() || year != m.year {
        return false;
    }
    let title = normalize(&raw[..end]);
    !title.is_empty() && (title == normalize(&m.name) || title == normalize(&item.title))
}

fn completed_since(before: &[Task], after: &[Task]) -> usize {
    let unfinished: HashSet<_> = before
        .iter()
        .filter(|t| t.progress < 1.)
        .map(|t| (&t.hash, t.added_on))
        .collect();
    after
        .iter()
        .filter(|t| t.progress >= 1. && unfinished.contains(&(&t.hash, t.added_on)))
        .count()
}

struct Job {
    source: Source,
    path: String,
    remember: bool,
}

struct Dispatch {
    endpoint: Endpoint,
    client: Option<Qb>,
    jobs: Vec<Job>,
}

struct Options {
    category: String,
    tags: String,
    allow_unknown: bool,
    cancelled: Arc<AtomicBool>,
}

struct Receipt {
    job: Job,
    outcome: Result<History>,
}

struct Report {
    endpoint: Endpoint,
    snapshot: Option<(Qb, Snapshot)>,
    receipts: Vec<Receipt>,
}

fn space_check(total: u64, free: Option<u64>, unknown: bool, allow_unknown: bool) -> Result<()> {
    if let Some(free) = free
        && total > free
    {
        bail!(
            "默认盘空间不足，需 {}，仅剩 {}。请释放空间或更换下载器",
            bytes(total),
            bytes(free)
        );
    }
    ensure!(
        allow_unknown || (free.is_some() && !unknown),
        "无法确定默认盘可用空间或种子大小，核对后可勾选允许未知容量"
    );
    Ok(())
}

fn confirmed(endpoint: &Endpoint, job: &Job, task: &Task, added: bool) -> History {
    let now = chrono::Utc::now().timestamp();
    History {
        device: endpoint.key(),
        item: job.source.item().map(|i| i.id.clone()),
        adult: job.source.kind() == ADULT,
        hash: task.hash.clone(),
        size: task.size,
        sent: now,
        complete: (task.progress >= 1.).then_some(now),
        duplicate: !added,
    }
}

fn prepare(job: &Job) -> Result<(Vec<u8>, Vec<String>, u64)> {
    let data = job.source.read()?;
    let (hashes, size) = torrent::inspect(&data)?;
    if let Some(expected) = job.source.item().and_then(|i| i.hash.as_ref()) {
        ensure!(
            hashes.iter().any(|h| h.eq_ignore_ascii_case(expected)),
            "种子与订阅标注的哈希不同，已取消发送"
        );
    }
    Ok((data, hashes, size))
}

impl Dispatch {
    fn run(self, options: &Options) -> Report {
        let Self {
            endpoint,
            client,
            jobs,
        } = self;
        let mut receipts = vec![];
        let cancelled = || options.cancelled.load(Ordering::Relaxed);
        let connection = if cancelled() {
            Err(anyhow!("已停止发送"))
        } else if let Some(q) = client {
            q.snapshot().map(|s| (q, s))
        } else {
            Qb::connect(&endpoint)
        };
        let (client, mut snapshot) = match connection {
            Ok(pair) => pair,
            Err(e) => {
                return Report {
                    endpoint,
                    snapshot: None,
                    receipts: jobs
                        .into_iter()
                        .map(|job| Receipt {
                            job,
                            outcome: Err(anyhow!(e.to_string())),
                        })
                        .collect(),
                };
            }
        };
        // Stage each distinct payload once. If the first submit cannot be confirmed,
        // never retry it implicitly through a second source for the same hash.
        let sampled = std::time::Instant::now();
        let mut pending: Vec<(Job, Vec<u8>, Vec<Job>)> = vec![];
        let mut seen = HashMap::<String, usize>::new();
        let mut total = 0u64;
        let mut unknown = false;
        let mut buffered = 0;
        for job in jobs {
            if let Some(hash) = job.source.item().and_then(|i| i.hash.as_deref())
                && let Some(task) = snapshot.tasks.iter().find(|t| t.matches(hash))
            {
                let entry = confirmed(&endpoint, &job, task, false);
                receipts.push(Receipt {
                    job,
                    outcome: Ok(entry),
                });
                continue;
            }
            let payload = if cancelled() {
                Err(anyhow!("已停止发送"))
            } else {
                prepare(&job)
            };
            let (data, hashes, size) = match payload {
                Ok(value) => value,
                Err(e) => {
                    receipts.push(Receipt {
                        job,
                        outcome: Err(e),
                    });
                    continue;
                }
            };
            if let Some(task) = snapshot
                .tasks
                .iter()
                .find(|t| hashes.iter().any(|h| t.matches(h)))
            {
                let h = confirmed(&endpoint, &job, task, false);
                receipts.push(Receipt {
                    job,
                    outcome: Ok(h),
                });
                continue;
            }
            if let Some(&index) = hashes.iter().find_map(|h| seen.get(h)) {
                pending[index].2.push(job);
                continue;
            }
            // Bound in-memory staging without copying tracker-bearing files to disk.
            if buffered + data.len() > 96 * 1024 * 1024 {
                receipts.push(Receipt {
                    job,
                    outcome: Err(anyhow!("本批种子元数据超过 96 MB，请分批发送")),
                });
                continue;
            }
            buffered += data.len();
            total = total.saturating_add(size);
            unknown |= size == 0;
            seen.extend(hashes.into_iter().map(|h| (h, pending.len())));
            pending.push((job, data, vec![]));
        }
        // Resolving tracker links can take longer than a normal polling cycle.
        let check = if !pending.is_empty() && !cancelled() && sampled.elapsed().as_secs() >= 6 {
            client.snapshot().map(|fresh| snapshot = fresh)
        } else {
            Ok(())
        }
        .and_then(|()| space_check(total, snapshot.stats.free(), unknown, options.allow_unknown));
        for (job, data, duplicates) in pending {
            let outcome = if cancelled() {
                Err(anyhow!("已停止发送"))
            } else if let Err(e) = &check {
                Err(anyhow!(e.to_string()))
            } else {
                client
                    .add(
                        data,
                        job.path.clone(),
                        options.category.clone(),
                        options.tags.clone(),
                    )
                    .and_then(|(tasks, hash, added)| {
                        snapshot.tasks = tasks;
                        let t = snapshot
                            .tasks
                            .iter()
                            .find(|t| t.matches(&hash))
                            .ok_or_else(|| anyhow!("任务尚未得到确认"))?;
                        Ok(confirmed(&endpoint, &job, t, added))
                    })
            };
            for duplicate in duplicates {
                let copy = outcome
                    .as_ref()
                    .map(|entry| History {
                        item: duplicate.source.item().map(|i| i.id.clone()),
                        adult: entry.adult || duplicate.source.kind() == ADULT,
                        duplicate: true,
                        ..entry.clone()
                    })
                    .map_err(|e| anyhow!(e.to_string()));
                receipts.push(Receipt {
                    job: duplicate,
                    outcome: copy,
                });
            }
            receipts.push(Receipt { job, outcome });
        }
        Report {
            endpoint,
            snapshot: Some((client, snapshot)),
            receipts,
        }
    }
}

impl Desk {
    pub fn deliver(
        &mut self,
        form: Form,
        path: String,
        category: String,
        tags: String,
        cx: &mut Context<Self>,
    ) {
        if self.desktop.shield || self.locked {
            return;
        }
        let mut devices = BTreeMap::new();
        let batch = matches!(form, Form::Batch(_));
        let remember = path != self.suggested_path.trim();
        let live: HashMap<_, _> = self.items.iter().map(|i| (i.id.as_str(), i)).collect();
        for mut source in form.sources() {
            if let Source::Feed(i) = &mut source
                && let Some(current) = live.get(i.id.as_str())
            {
                if current.kind != i.kind || (i.hash.is_some() && i.hash != current.hash) {
                    self.error = Some("资源分类或标识已变化，请重新选择资源".into());
                    return;
                }
                *i = Arc::clone(current);
            }
            if source.kind() == ADULT && self.adult != AdultAccess::Unlocked {
                self.error = Some("请先解锁 18+ 分类".into());
                return;
            }
            let Some(endpoint) = self.delivery_target(source.kind()) else {
                self.error = Some("请先连接下载器".into());
                return;
            };
            let target = devices
                .entry(endpoint.name.clone())
                .or_insert_with(|| Dispatch {
                    endpoint: endpoint.clone(),
                    client: self
                        .settings
                        .qb
                        .as_ref()
                        .filter(|e| e.name == endpoint.name)
                        .and(self.qb.clone()),
                    jobs: vec![],
                });
            let directory = self.delivery_path(&form, endpoint, source.kind(), &path, &category);
            target.jobs.push(Job {
                source,
                path: directory,
                remember,
            });
        }
        if devices.is_empty() {
            self.error = Some("请勾选需要发送的资源".into());
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.nas.private_delivery = devices
            .values()
            .flat_map(|d| &d.jobs)
            .any(|job| job.source.kind() == ADULT);
        self.nas.cancel = Some(cancelled.clone());
        let lock_epoch = self.desktop.lock_epoch;
        let options = Options {
            category: category.clone(),
            tags,
            allow_unknown: self.nas.allow_unknown,
            cancelled,
        };
        self.start();
        background(
            cx,
            move || {
                devices
                    .into_values()
                    .map(|d| d.run(&options))
                    .collect::<Vec<_>>()
            },
            move |app, reports, cx| {
                app.busy = false;
                app.nas.cancel = None;
                app.nas.private_delivery = false;
                let (mut created, mut skipped, mut errors) = (0, 0, vec![]);
                for Report {
                    endpoint,
                    snapshot,
                    receipts,
                } in reports
                {
                    let active = app
                        .settings
                        .qb
                        .as_ref()
                        .is_some_and(|e| e.name == endpoint.name);
                    if active && let Some((q, s)) = snapshot {
                        app.accept_snapshot(q, s, cx);
                    }
                    for Receipt { job, outcome } in receipts {
                        match outcome {
                            Ok(entry) => {
                                if entry.duplicate {
                                    skipped += 1;
                                } else {
                                    created += 1;
                                    if job.remember {
                                        app.library.paths.remember(
                                            &endpoint,
                                            job.source.kind(),
                                            &category,
                                            &job.path,
                                        );
                                    }
                                }
                                if active {
                                    app.active_task.clone_from(&entry.hash);
                                }
                                if let Some(id) = &entry.item {
                                    app.library.sent.insert(id.clone(), entry.hash.clone());
                                }
                                app.library.history.push(entry);
                                app.nas.rows.retain(|r| !r.source.same(&job.source));
                            }
                            Err(e) => {
                                let msg = format!("{} · {e}", endpoint.name);
                                if let Some(r) =
                                    app.nas.rows.iter_mut().find(|r| r.source.same(&job.source))
                                {
                                    r.error = Some(msg.clone());
                                }
                                errors.push(msg);
                            }
                        }
                    }
                }
                if created + skipped == 0 {
                    if app.desktop.lock_epoch != lock_epoch {
                        app.hide();
                        return;
                    }
                    app.error = errors.into_iter().next();
                    return;
                }
                app.hide();
                if batch {
                    app.flash(
                        format!(
                            "已新增 {created} 项，跳过重复 {skipped} 项，{} 项未发送",
                            errors.len()
                        ),
                        !errors.is_empty(),
                    );
                } else if created > 0 {
                    app.flash("已在 NAS 确认下载任务", false);
                } else {
                    app.flash("任务已存在，已跳过重复提交", false);
                }
                if app.locked || app.library.save().is_err() {
                    app.flash("任务已确认，但本地记录写入失败", true)
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Settings;
    use std::{thread, time::Duration};
    use tiny_http::{Response, Server};

    const TORRENT: &str =
        "d4:infod6:lengthi9e4:name3:foo12:piece lengthi16384e6:pieces20:00000000000000000000ee";

    fn test_device(name: &str) -> Endpoint {
        Endpoint {
            name: name.into(),
            base: format!("http://{name}.example.org"),
            user: "private_user".into(),
            pass: "private_password".into(),
        }
    }

    #[test]
    fn single_device_migrates_and_routes_survive_switch_rename_removal() {
        let mut settings: Settings = serde_json::from_str(
            r#"{"feeds":[],"qb":{"base":"https://server.local","user":"admin","pass":"secret"}}"#,
        )
        .unwrap();
        assert_eq!(settings.target("电影").unwrap().name, "NAS");
        settings
            .configure(test_device("B"), true, &["电影".into()])
            .unwrap();
        let mut settings: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        settings.activate("NAS");
        assert_eq!(settings.target("剧集").unwrap().name, "NAS");
        assert_eq!(settings.target("电影").unwrap().name, "B");
        assert!(settings.configure(test_device("B"), true, &[]).is_err());
        settings.activate("B");
        let mut renamed = settings.qb.clone().unwrap();
        renamed.name = "Video".into();
        settings
            .configure(renamed, false, &["电影".into()])
            .unwrap();
        assert_eq!(settings.target("电影").unwrap().name, "Video");
        settings.forget_active();
        assert!(settings.routes.is_empty());
        assert_eq!(settings.qb.unwrap().name, "NAS");
    }

    #[test]
    fn privacy_discard_and_reclassification() {
        let mut nas = Nas::default();
        let mut item = Item {
            id: "1".into(),
            kind: "电影".into(),
            ..Default::default()
        };
        nas.push(Source::Feed(Arc::new(item.clone())));
        nas.push(Source::File("file.torrent".into()));
        item.kind = ADULT.into();
        nas.refresh_basket(&[Arc::new(item)], AdultAccess::Locked);
        assert_eq!(nas.rows.len(), 1);
        assert!(nas.rows[0].source.item().is_none());
        let signal = Arc::new(AtomicBool::new(false));
        nas.cancel = Some(signal.clone());
        nas.lock_private();
        assert!(!signal.load(Ordering::Relaxed));
        nas.private_delivery = true;
        nas.lock_private();
        assert!(signal.load(Ordering::Relaxed));
    }

    #[test]
    fn warning_requires_matching_episode_and_identity() {
        let item = Item {
            kind: "剧集".into(),
            meta: Arc::new(crate::metadata::Meta {
                name: "The Lake".into(),
                year: "2021".into(),
                season: "S01E02".into(),
                imdb_id: "tt12345".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(task_matches_work(&item, "The.Lake.2021.S1E2.1080p"));
        assert!(task_matches_work(&item, "Lake S01E02 [tt12345]"));
        for name in [
            "The Lake 2021 S01E03",
            "The Lake 2021 S01",
            "The Lake 2022 S1E2",
            "The Lake 2021 S1E2 tt98765",
            "The Lake 2021 S01E02-E05",
            "Lake S02E02 tt12345",
        ] {
            assert!(!task_matches_work(&item, name), "{name}");
        }
    }

    #[test]
    fn stalled_filter_and_one_completion_per_transition() {
        let mut task = Task {
            hash: "aaa".into(),
            state: "stalledDL".into(),
            progress: 0.2,
            ..Default::default()
        };
        assert!(crate::qb::TaskFilter::Stalled.includes(&task));
        let before = [task.clone()];
        task.progress = 1.;
        task.state = "stalledUP".into();
        assert!(!crate::qb::TaskFilter::Stalled.includes(&task));
        let after = [task];
        assert_eq!(completed_since(&[], &after), 0);
        assert_eq!(completed_since(&before, &after), 1);
        assert_eq!(completed_since(&after, &after), 0);
    }

    #[test]
    fn unknown_capacity_requires_explicit_choice_and_low_capacity_always_blocks() {
        assert!(space_check(9, None, false, false).is_err());
        assert!(space_check(9, None, false, true).is_ok());
        assert!(space_check(9, Some(9), false, false).is_ok());
        assert!(space_check(9, Some(8), false, true).is_err());
        assert!(space_check(0, Some(99), true, false).is_err());
    }

    fn dispatch(torrents: &[&str], capacity: i64, expect_upload: bool) -> Report {
        let server = Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", server.server_addr());
        let hash = torrent::hashes(TORRENT.as_bytes()).unwrap().remove(0);
        let mock = thread::spawn(move || {
            let mut calls = vec!["app/version", "app/defaultSavePath", "sync/maindata"];
            if expect_upload {
                calls.extend(["torrents/info", "torrents/add", "torrents/info"]);
            }
            let mut added = false;
            for expected in calls {
                let mut req = server
                    .recv_timeout(Duration::from_secs(4))
                    .unwrap()
                    .expect("missing request");
                assert_eq!(
                    req.url().split('?').next().unwrap(),
                    format!("/api/v2/{expected}")
                );
                let reply = match expected {
                    "app/version" => "v5.0.4".to_owned(),
                    "app/defaultSavePath" => "/download".to_owned(),
                    "sync/maindata" => format!(
                        r#"{{"server_state":{{"free_space_on_disk":{capacity}}},"torrents":{{}}}}"#
                    ),
                    "torrents/info" if added => format!(r#"[{{"hash":"{hash}","size":9}}]"#),
                    "torrents/info" => "[]".to_owned(),
                    "torrents/add" => {
                        let mut body = String::new();
                        req.as_reader().read_to_string(&mut body).unwrap();
                        for part in [TORRENT, "/films", "Film", "UHD"] {
                            assert!(body.contains(part));
                        }
                        assert!(!added);
                        added = true;
                        "Ok.".to_owned()
                    }
                    _ => unreachable!(),
                };
                req.respond(Response::from_string(reply)).unwrap();
            }
            assert!(
                server
                    .recv_timeout(Duration::from_millis(80))
                    .unwrap()
                    .is_none()
            );
        });
        let folder = tempfile::tempdir().unwrap();
        let jobs = torrents
            .iter()
            .enumerate()
            .map(|(idx, data)| {
                let file = folder.path().join(format!("private_name_{idx}.TORRENT"));
                std::fs::write(&file, data).unwrap();
                Job {
                    source: Source::File(file),
                    path: "/films".to_owned(),
                    remember: true,
                }
            })
            .collect();
        let request = Dispatch {
            endpoint: Endpoint {
                base,
                name: "private_name".into(),
                ..Default::default()
            },
            client: None,
            jobs,
        };
        let report = request.run(&Options {
            category: "Film".into(),
            tags: "UHD".into(),
            allow_unknown: false,
            cancelled: Default::default(),
        });
        mock.join().unwrap();
        report
    }

    #[test]
    fn insufficient_disk_prevents_every_post_on_the_device() {
        let other = TORRENT.replace("foo", "bar");
        for report in [
            dispatch(&[TORRENT], 8, false),
            dispatch(&[TORRENT, &other], 17, false),
        ] {
            assert!(!report.receipts.is_empty());
            assert!(report.receipts.iter().all(|r| {
                r.outcome
                    .as_ref()
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("空间不足")
            }));
        }
    }

    #[test]
    fn invalid_files_do_not_block_valid_entries_and_duplicates_use_space_once() {
        let report = dispatch(&[TORRENT, "broken data", TORRENT], 9, true);
        let results: Vec<_> = report
            .receipts
            .iter()
            .filter_map(|r| r.outcome.as_ref().ok())
            .collect();
        assert_eq!(report.receipts.len(), 3);
        assert_eq!(results.len(), 2);
        assert_eq!(results.iter().filter(|h| h.duplicate).count(), 1);
        let serialized = serde_json::to_string(&results).unwrap();
        for marker in ["private_name", "/films", "127.0.0.1", ".TORRENT"] {
            assert!(!serialized.contains(marker));
        }
    }
}
