use crate::{
    archive::{Archive, Delta, Snapshot},
    feed::{self, ADULT, Item},
    qb::{Qb, Task as Download, TaskFilter},
    store::{Endpoint, Favorite, Feed, Library, Settings},
};
use anyhow::{Result, anyhow, ensure};
use gpui::*;
use gpui_component::input::{InputEvent, InputState};
use std::{
    collections::HashSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq)]
pub enum Page {
    All,
    Stars,
    Site(String),
    Tasks,
}
impl Page {
    pub fn search_hint(&self) -> &'static str {
        if *self == Self::Tasks {
            "搜索任务、分类或目录"
        } else if *self == Self::Stars {
            "搜索收藏、站点或格式"
        } else {
            "搜索资源、站点或格式"
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
pub enum ResourceOrder {
    Saved,
    Published,
    Size,
    Rating,
    Seeds,
}

impl ResourceOrder {
    pub fn label(self) -> &'static str {
        match self {
            Self::Saved => "最近收藏",
            Self::Published => "最新发布",
            Self::Size => "体积最大",
            Self::Rating => "评分优先",
            Self::Seeds => "做种最多",
        }
    }

    fn key(self, item: &Item, library: &Library) -> (u64, i64) {
        let primary = match self {
            Self::Saved => library.saved_at(&item.id).unwrap_or_default().max(0) as u64,
            Self::Published => item.time.max(0) as u64,
            Self::Size => item.size,
            Self::Rating => item
                .meta
                .score()
                .and_then(|(_, v)| v.parse::<f64>().ok())
                .map(|n| (n * 100.) as u64)
                .unwrap_or(0),
            Self::Seeds => item.seeds.unwrap_or_default(),
        };
        (primary, item.time)
    }
}
#[derive(Clone)]
pub enum Form {
    Adult,
    Feed(Option<usize>),
    Qb,
    Send(Box<Item>),
    Local(PathBuf),
    Forget(Option<usize>),
}

#[derive(Clone, Copy, PartialEq)]
pub enum AdultAccess {
    Setup,
    Locked,
    Unlocked,
}

impl AdultAccess {
    fn allows(self, filter: Option<&str>, kind: &str) -> bool {
        match filter {
            None => kind != ADULT,
            Some(ADULT) => self == Self::Unlocked && kind == ADULT,
            Some(selected) => selected == kind,
        }
    }
}

pub struct Desk {
    pub focus: FocusHandle,
    pub covers: crate::covers::Covers,
    pub archive: Option<Archive>,
    pub restoring: bool,
    pub enlarged: Option<std::sync::Arc<RenderImage>>,
    pub search: Entity<InputState>,
    pub page: Page,
    pub settings: Settings,
    pub library: Library,
    pub items: Vec<Arc<Item>>,
    pub visible: Vec<Arc<Item>>,
    pub selected: String,
    pub filter: Option<&'static str>,
    pub adult: AdultAccess,
    order: ResourceOrder,
    favorites_order: ResourceOrder,
    pub removed_favorite: Option<(Favorite, Task<()>)>,
    pub scroll: UniformListScrollHandle,
    pub modal: Option<Form>,
    pub fields: Vec<Entity<InputState>>,
    suggested_path: String,
    form_listeners: Vec<Subscription>,
    pub busy: bool,
    pub restore_focus: bool,
    pub notice: Option<(String, bool)>,
    pub error: Option<String>,
    pub qb: Option<Qb>,
    pub tasks: Vec<Download>,
    pub polling: bool,
    pub schedule: crate::schedule::Schedule,
    pub draft_minutes: u16,
    pub draft_no_art: bool,
    pub grid_cols: usize,
    pub fresh: HashSet<String>,
    pub only_4k: bool,
    pub task_filter: TaskFilter,
    pub active_task: String,
    pub status: Option<String>,
    locked: bool,
    sent_notice: Instant,
    generation: u64,
}

pub(crate) fn background<T: Send + 'static>(
    cx: &mut Context<Desk>,
    job: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut Desk, T, &mut Context<Desk>) + 'static,
) {
    let worker = cx.background_executor().spawn(async move { job() });
    cx.spawn(async move |this, cx| {
        let result = worker.await;
        let _ = this.update(cx, |app, cx| {
            done(app, result, cx);
            cx.notify()
        });
    })
    .detach();
}

impl Desk {
    pub fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder(Page::All.search_hint()));
        cx.subscribe(&search, |app: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                app.reset_view(cx);
                cx.notify();
            }
        })
        .detach();
        let settings = Settings::load();
        let library = Library::load();
        let error = settings
            .as_ref()
            .err()
            .map(ToString::to_string)
            .or_else(|| {
                library
                    .as_ref()
                    .err()
                    .map(|_| "无法读取收藏文件，已暂停写入，请检查文件后重启".into())
            });
        let mut app = Self {
            focus: cx.focus_handle(),
            covers: Default::default(),
            archive: None,
            restoring: true,
            enlarged: None,
            search,
            page: Page::All,
            settings: settings.unwrap_or_default(),
            library: library.unwrap_or_default(),
            items: vec![],
            visible: vec![],
            selected: String::new(),
            filter: None,
            adult: AdultAccess::Locked,
            order: ResourceOrder::Published,
            favorites_order: ResourceOrder::Saved,
            removed_favorite: None,
            scroll: UniformListScrollHandle::new(),
            modal: None,
            fields: vec![],
            suggested_path: String::new(),
            form_listeners: vec![],
            busy: false,
            restore_focus: false,
            locked: error.is_some(),
            notice: error.map(|e| (e, true)),
            error: None,
            qb: None,
            tasks: vec![],
            polling: false,
            schedule: Default::default(),
            draft_minutes: 15,
            draft_no_art: false,
            grid_cols: 1,
            fresh: HashSet::new(),
            only_4k: false,
            task_filter: TaskFilter::All,
            active_task: String::new(),
            status: None,
            sent_notice: Instant::now(),
            generation: 0,
        };
        if app.demo() {
            app.items = feed::samples().into_iter().map(Arc::new).collect();
            app.rebuild(cx)
        }
        app.restore_archive(cx);
        app.poll(true, cx);
        cx.spawn(async move |this, cx| {
            loop {
                Timer::after(Duration::from_secs(6)).await;
                if this
                    .update(cx, |app, cx| {
                        if app.sent_notice.elapsed().as_secs() > 7
                            && matches!(app.notice, Some((_, false)))
                        {
                            app.notice = None;
                            cx.notify()
                        }
                        if !app.demo() && !app.busy {
                            app.sync(true, cx)
                        }
                        if app.qb.is_some() {
                            app.poll(false, cx)
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        app
    }
    fn restore_archive(&self, cx: &mut Context<Self>) {
        let mut feeds = self.settings.feeds.clone();
        background(
            cx,
            move || -> Result<_> {
                let db = Archive::open()?;
                let adult = if db.adult_password_set()? {
                    AdultAccess::Locked
                } else {
                    AdultAccess::Setup
                };
                let mut history = Vec::new();
                for f in &mut feeds {
                    db.identify(f, false)?;
                    history.push(db.restore(f)?);
                }
                let keys = db.poster_keys()?;
                Ok((db, feeds, history, keys, adult))
            },
            |app, res, cx| {
                app.restoring = false;
                match res {
                    Ok((db, feeds, history, keys, adult)) => {
                        app.archive = Some(db);
                        app.adult = adult;
                        app.covers.stored = keys;
                        for (f, snapshot) in feeds.iter().zip(history) {
                            app.restore_feed(&f.label, snapshot);
                        }
                        app.settings.feeds = feeds;
                        if !app.demo() {
                            app.rebuild(cx);
                            app.sync(false, cx);
                        }
                        app.queue_posters(cx);
                    }
                    Err(e) => app.flash(format!("无法打开订阅归档，已暂停同步。{e}"), true),
                }
            },
        );
    }
    fn restore_feed(&mut self, source: &str, snapshot: Snapshot) {
        if let Some(last) = snapshot.last {
            self.schedule.restore(source, last);
        }
        self.append_items(snapshot.items);
    }
    fn append_items(&mut self, items: Vec<Item>) {
        let mut changed = false;
        for mut item in items {
            if let Some(favorite) = self.library.stars.get_mut(&item.id) {
                changed |= favorite.refresh(&mut item);
            }
            self.items.push(Arc::new(item));
        }
        if changed && !self.locked && self.library.save().is_err() {
            self.flash("资源已存入本机，更新收藏快照失败", true);
        }
    }
    fn queue_posters(&mut self, cx: &mut Context<Self>) {
        let Some(db) = &self.archive else { return };
        let disabled: HashSet<_> = self
            .settings
            .feeds
            .iter()
            .filter(|f| f.no_art)
            .map(|f| f.label.as_str())
            .collect();
        let posters = self
            .items
            .iter()
            .map(AsRef::as_ref)
            .filter(|i| !disabled.contains(i.source.as_str()))
            .map(|i| i.meta.as_ref());
        self.covers.prefetch(db, posters, cx);
    }
    pub fn demo(&self) -> bool {
        self.settings.feeds.is_empty()
    }
    pub fn flash(&mut self, msg: impl Into<String>, bad: bool) {
        self.sent_notice = Instant::now();
        self.notice = Some((msg.into(), bad))
    }
    pub fn resource_order(&self) -> ResourceOrder {
        if self.page == Page::Stars {
            self.favorites_order
        } else {
            self.order
        }
    }
    pub fn cycle_order(&mut self, cx: &mut Context<Self>) {
        let favorites = self.page == Page::Stars;
        let order = if favorites {
            &mut self.favorites_order
        } else {
            &mut self.order
        };
        *order = match *order {
            ResourceOrder::Saved => ResourceOrder::Published,
            ResourceOrder::Published => ResourceOrder::Size,
            ResourceOrder::Size => ResourceOrder::Rating,
            ResourceOrder::Rating if self.visible.iter().any(|i| i.seeds.is_some()) => {
                ResourceOrder::Seeds
            }
            _ if favorites => ResourceOrder::Saved,
            _ => ResourceOrder::Published,
        };
        self.reset_view(cx);
        cx.notify()
    }
    pub fn rebuild(&mut self, cx: &App) {
        let query = self.search.read(cx).value().to_lowercase();
        let matches = |i: &Item| {
            if let Page::Site(label) = &self.page
                && &i.source != label
            {
                return false;
            }
            if self.page == Page::Stars && !self.library.stars.contains_key(&i.id) {
                return false;
            }
            if !self.adult.allows(self.filter, &i.kind) {
                return false;
            }
            if self.only_4k && i.quality() != "4K" {
                return false;
            }
            if query.trim().is_empty() {
                return true;
            }
            let haystack = format!(
                "{} {} {} {} {} {}",
                i.title,
                i.release,
                i.source,
                i.kind,
                i.quality(),
                i.meta.text()
            )
            .to_lowercase();
            query.split_whitespace().all(|term| haystack.contains(term))
        };
        self.visible = self.items.iter().filter(|i| matches(i)).cloned().collect();
        if self.page == Page::Stars {
            let live: HashSet<&str> = self.items.iter().map(|i| i.id.as_str()).collect();
            self.visible.extend(
                self.library
                    .favorites(self.demo())
                    .filter(|i| !live.contains(i.id.as_str()))
                    .filter(|i| matches(i))
                    .cloned(),
            );
        }
        let order = self.resource_order();
        self.visible
            .sort_by_key(|i| std::cmp::Reverse(order.key(i, &self.library)));
        if !self.visible.iter().any(|i| i.id == self.selected) {
            self.covers.clear_gallery();
            self.selected = self
                .visible
                .first()
                .map(|i| i.id.clone())
                .unwrap_or_default()
        }
    }
    pub fn reset_view(&mut self, cx: &App) {
        self.covers.reset_queue();
        self.scroll = UniformListScrollHandle::new();
        self.selected.clear();
        self.active_task.clear();
        self.rebuild(cx);
    }
    pub fn select_kind(
        &mut self,
        kind: Option<&'static str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if kind == Some(ADULT) && self.adult != AdultAccess::Unlocked {
            self.open(Form::Adult, w, cx);
            return;
        }
        self.filter = kind;
        self.focus.focus(w);
        self.reset_view(cx);
        cx.notify();
    }
    pub fn navigate(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.filter = None;
        self.only_4k = false;
        self.task_filter = TaskFilter::All;
        let hint = self.page.search_hint();
        self.search.update(cx, |input, cx| {
            input.set_placeholder(hint, w, cx);
            input.set_value("", w, cx)
        });
        self.focus.focus(w);
        self.reset_view(cx);
        cx.notify();
    }
    pub fn show_running(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Page::Tasks, w, cx);
        self.task_filter = TaskFilter::Running;
        self.poll(true, cx);
        cx.notify()
    }
    pub fn toggle_favorite(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.page == Page::Tasks || self.modal.is_some() || self.enlarged.is_some() {
            return;
        }
        let Some(index) = self.visible.iter().position(|item| item.id == id) else {
            return;
        };
        if self.locked {
            self.flash("无法写入，请先恢复配置读取权限", true);
            cx.notify();
            return;
        }
        let mut lib = self.library.clone();
        let removed = lib.stars.remove(id);
        if removed.is_none() {
            let favorite =
                Favorite::new(&self.visible[index], chrono::Utc::now().timestamp_millis());
            lib.stars.insert(id.into(), favorite);
        }
        if lib.save().is_err() {
            self.flash("无法保存收藏", true);
            cx.notify();
            return;
        }
        self.library = lib;
        // Dropping the previous timer cancels it, so it cannot dismiss a later undo.
        self.removed_favorite = removed.map(|favorite| {
            let timer = cx.spawn(async move |this, cx| {
                Timer::after(Duration::from_secs(6)).await;
                let _ = this.update(cx, |app, cx| {
                    app.removed_favorite = None;
                    cx.notify();
                });
            });
            (favorite, timer)
        });
        if self.page == Page::Stars {
            let removed_selection = self.selected == id;
            self.rebuild(cx);
            if removed_selection && !self.visible.is_empty() {
                self.selected
                    .clone_from(&self.visible[index.min(self.visible.len() - 1)].id);
            }
        }
        cx.notify();
    }
    pub fn undo_favorite(&mut self, cx: &mut Context<Self>) {
        let Some((removed, _)) = &self.removed_favorite else {
            return;
        };
        let mut favorite = removed.clone();
        let id = favorite.item.id.clone();
        if let Some(live) = self.items.iter_mut().find(|item| item.id == id) {
            favorite.refresh(Arc::make_mut(live));
        }
        let mut lib = self.library.clone();
        lib.stars.insert(id, favorite);
        if lib.save().is_ok() {
            self.library = lib;
            self.removed_favorite = None;
            self.rebuild(cx);
        } else {
            self.flash("无法恢复收藏", true)
        }
        cx.notify();
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.enlarged.is_some() || self.modal.is_some() || self.busy {
            return;
        }
        if self.page == Page::Tasks {
            self.poll(true, cx)
        } else if self.archive.is_none() {
            self.flash("正在重新读取本地归档", false);
            if !self.restoring {
                self.restoring = true;
                self.restore_archive(cx)
            }
        } else if self.demo() {
            self.flash("当前为示例资源，添加订阅后即可同步", false)
        } else {
            self.sync(false, cx)
        }
        cx.notify()
    }
    fn sync(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if self.archive.is_none() {
            return;
        }
        let now = chrono::Utc::now().timestamp();
        for feed in &self.settings.feeds {
            if !automatic
                && let Page::Site(site) = &self.page
                && &feed.label != site
            {
                continue;
            }
            let Some(token) = self.schedule.begin(&feed.label, now, !automatic) else {
                continue;
            };
            let f = feed.clone();
            let source = f.label.clone();
            cx.notify();
            background(
                cx,
                move || feed::load(&f),
                move |app, response, cx| {
                    if !app.schedule.current(&source, token) {
                        return;
                    }
                    match response {
                        Ok(items) => app.persist(source, token, items, cx),
                        Err(e) => app.finish_sync(&source, token, Err(e), cx),
                    }
                },
            );
        }
    }
    fn persist(&mut self, source: String, token: u64, items: Vec<Item>, cx: &mut Context<Self>) {
        let Some(db) = self.archive.clone() else {
            return;
        };
        let Some(f) = self
            .settings
            .feeds
            .iter()
            .find(|f| f.label == source)
            .cloned()
        else {
            return;
        };
        background(
            cx,
            move || db.merge(&f, items, chrono::Utc::now().timestamp()),
            move |app, result, cx| {
                app.finish_sync(&source, token, result, cx);
            },
        );
    }
    fn finish_sync(
        &mut self,
        source: &str,
        token: u64,
        result: Result<Delta>,
        cx: &mut Context<Self>,
    ) {
        let Some(current) = self.settings.feeds.iter().find(|f| f.label == source) else {
            return;
        };
        let previous = self
            .schedule
            .state(source)
            .is_some_and(|s| s.last.is_some());
        let now = result
            .as_ref()
            .map_or_else(|_| chrono::Utc::now().timestamp(), |d| d.synced_at);
        if !self.schedule.complete(
            source,
            token,
            current.minutes,
            now,
            result.as_ref().err().map(ToString::to_string),
        ) {
            return;
        }
        match result {
            Ok(delta) => {
                let replaced: HashSet<_> = delta.changed.iter().map(|i| i.id.as_str()).collect();
                self.items.retain(|i| {
                    if i.source != source {
                        return true;
                    }
                    self.fresh.remove(&i.id);
                    !replaced.contains(i.id.as_str())
                });
                if previous {
                    self.fresh.extend(delta.inserted);
                }
                self.append_items(delta.changed);
                if self
                    .notice
                    .as_ref()
                    .is_some_and(|(msg, bad)| *bad && msg.starts_with(&format!("{source} · ")))
                {
                    self.notice = None;
                }
                self.rebuild(cx);
                self.queue_posters(cx);
            }
            Err(e) => self.flash(format!("{source} · {e}，已保留本地记录"), true),
        }
    }
    pub fn art_enabled(&self, i: &Item) -> bool {
        !self
            .settings
            .feeds
            .iter()
            .any(|f| f.label == i.source && f.no_art)
    }
    pub fn artwork(
        &mut self,
        i: &Item,
        cx: &mut Context<Self>,
    ) -> Option<std::sync::Arc<RenderImage>> {
        if !self.art_enabled(i) {
            return None;
        }
        self.covers.get(self.archive.as_ref()?, &i.meta, cx)
    }
    pub fn switch_layout(&mut self, cx: &mut Context<Self>) {
        self.library.grid = !self.library.grid;
        self.scroll = UniformListScrollHandle::new();
        if let Some(idx) = self.visible.iter().position(|i| i.id == self.selected) {
            let row = if self.library.grid {
                idx / self.grid_cols.max(1)
            } else {
                idx
            };
            self.scroll
                .scroll_to_item_strict(row, ScrollStrategy::Center);
        }
        self.covers.reset_queue();
        if !self.locked && self.library.save().is_err() {
            self.flash("未能保存视图偏好", true)
        }
        cx.notify()
    }
    fn poll(&mut self, login: bool, cx: &mut Context<Self>) {
        if self.polling || self.busy {
            return;
        }
        let Some(config) = self.settings.qb.clone() else {
            return;
        };
        let qb = self.qb.clone();
        if qb.is_none() && !login {
            return;
        }
        self.polling = true;
        let generation = self.generation;
        background(
            cx,
            move || match qb {
                Some(q) => q.tasks().map(|t| (q, t)),
                None => Qb::connect(&config),
            },
            move |app, res, _| {
                if generation != app.generation {
                    return;
                }
                app.polling = false;
                match res {
                    Ok((q, t)) => {
                        app.qb = Some(q);
                        app.tasks = t;
                        app.status = None
                    }
                    Err(err) => {
                        app.qb = None;
                        app.status = Some(err.to_string());
                        app.tasks.clear();
                    }
                }
            },
        );
    }
    pub fn change(&mut self, t: Download, cx: &mut Context<Self>) {
        let Some(q) = self.qb.clone() else { return };
        if self.busy {
            return;
        }
        self.start();
        background(
            cx,
            move || q.change(&t),
            |app, res, _| {
                app.busy = false;
                match res {
                    Ok(t) => app.tasks = t,
                    Err(e) => app.flash(e.to_string(), true),
                }
            },
        );
        cx.notify()
    }
    fn start(&mut self) {
        self.generation += 1;
        self.polling = false;
        self.busy = true;
        self.error = None;
    }
    pub fn pick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.qb.is_none() {
            self.open(Form::Qb, w, cx);
            return;
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择种子".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let _ = this.update_in(cx, |app, w, cx| app.open(Form::Local(path.clone()), w, cx));
            }
        })
        .detach();
    }
    fn path_for(&self, kind: &str, category: &str) -> String {
        self.settings
            .qb
            .as_ref()
            .and_then(|e| self.library.paths.lookup(e, kind, category))
            .or_else(|| self.qb.as_ref().map(|q| q.path.as_str()))
            .unwrap_or_default()
            .to_owned()
    }

    pub fn open(&mut self, form: Form, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.enlarged.is_some() {
            return;
        }
        if matches!(form, Form::Feed(_) | Form::Adult) && self.archive.is_none() {
            self.flash(
                if self.restoring {
                    "正在读取本机归档，请稍后重试"
                } else {
                    "归档不可用，请尝试刷新"
                },
                true,
            );
            cx.notify();
            return;
        }
        if self.locked {
            self.flash("读取本机配置失败，恢复权限后请重启", true);
            cx.notify();
            return;
        }
        self.error = None;
        self.restore_focus = false;
        self.form_listeners.clear();
        let kind = match &form {
            Form::Send(i) => i.kind.clone(),
            _ => String::new(),
        };
        let mut inputs = vec![];
        let mut field = |placeholder: &'static str, initial: &str, mask: bool| {
            inputs.push(cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(placeholder)
                    .default_value(initial.to_owned())
                    .masked(mask)
            }));
        };
        match &form {
            Form::Adult => {
                if self.adult == AdultAccess::Setup {
                    field("设置本机访问密码", "", true);
                    field("再次输入密码", "", true);
                } else {
                    field("输入本机访问密码", "", true);
                }
            }
            Form::Feed(n) => {
                let old = n.and_then(|i| self.settings.feeds.get(i));
                self.draft_minutes = old.map_or(15, |f| f.minutes);
                self.draft_no_art = old.is_some_and(|f| f.no_art);
                field(
                    "如 馒头",
                    old.map(|v| v.label.as_str()).unwrap_or(if self.demo() {
                        "馒头"
                    } else {
                        ""
                    }),
                    false,
                );
                field(
                    "粘贴完整的 HTTPS 订阅地址",
                    old.map(|v| v.url.as_str()).unwrap_or(""),
                    true,
                );
            }
            Form::Qb => {
                let old = self.settings.qb.clone().unwrap_or_default();
                field("http://192.168.1.100:8080", &old.base, false);
                field("WebUI 用户名", &old.user, false);
                field("WebUI 密码", "", true);
            }
            Form::Send(_) | Form::Local(_) => {
                self.suggested_path = self.path_for(&kind, "");
                field("留空使用默认目录", &self.suggested_path, false);
                field("可选，例如 Movies", "", false);
                field("多个标签用英文逗号分隔", "", false);
            }
            Form::Forget(_) => {}
        }
        if matches!(&form, Form::Adult) {
            for (idx, input) in inputs.iter().enumerate() {
                self.form_listeners.push(cx.subscribe_in(
                    input,
                    w,
                    move |app, _, ev: &InputEvent, w, cx| {
                        if matches!(ev, InputEvent::PressEnter { .. }) && !app.busy {
                            if let Some(next) = app.fields.get(idx + 1) {
                                next.update(cx, |input, cx| input.focus(w, cx));
                            } else {
                                app.submit(w, cx);
                            }
                        }
                    },
                ));
            }
        } else if matches!(&form, Form::Send(_) | Form::Local(_)) {
            let path = inputs[0].clone();
            self.form_listeners.push(cx.subscribe_in(
                &inputs[1],
                w,
                move |app, category, ev: &InputEvent, w, cx| {
                    if !matches!(ev, InputEvent::Change) || app.busy {
                        return;
                    }
                    // Changing the category should not overwrite an edit to the path.
                    if path.read(cx).value().as_ref() != app.suggested_path {
                        return;
                    }
                    let next = app.path_for(&kind, category.read(cx).value().as_ref());
                    if next != app.suggested_path {
                        app.suggested_path.clone_from(&next);
                        path.update(cx, |input, cx| input.set_value(next, w, cx));
                    }
                },
            ));
        }
        if !inputs.is_empty() {
            let index = if matches!(form, Form::Feed(_)) && !inputs[0].read(cx).value().is_empty() {
                1
            } else {
                0
            };
            inputs[index].update(cx, |i, cx| i.focus(w, cx));
        } else {
            self.focus.focus(w)
        }
        self.fields = inputs;
        self.modal = Some(form);
        cx.notify()
    }
    pub fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.enlarged.take().is_some() {
            cx.notify();
            return;
        }
        if self.busy {
            return;
        }
        if self.modal.is_some() {
            self.hide()
        } else {
            self.search.update(cx, |v, cx| v.set_value("", w, cx));
            self.notice = None
        }
        self.focus.focus(w);
        cx.notify()
    }
    pub fn hide(&mut self) {
        self.form_listeners.clear();
        self.suggested_path.clear();
        self.fields.clear();
        self.modal = None;
        self.error = None;
        self.restore_focus = true;
    }
    fn submit_adult(&mut self, values: &[SharedString], w: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self.archive.clone() else {
            self.error = Some("无法读取本机归档".into());
            return;
        };
        let password = values[0].clone();
        let setup = self.adult == AdultAccess::Setup;
        if password.is_empty() {
            self.error = Some("请输入密码".into());
            return;
        }
        if setup && values.get(1) != Some(&password) {
            self.error = Some("两次输入的密码不一致".into());
            return;
        }
        self.busy = true;
        let worker = cx.background_executor().spawn(async move {
            if setup {
                db.set_adult_password(&password).map(|_| true)
            } else {
                db.verify_adult_password(&password)
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = worker.await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.busy = false;
                match result {
                    Ok(true) => {
                        app.adult = AdultAccess::Unlocked;
                        app.hide();
                        app.select_kind(Some(ADULT), w, cx);
                    }
                    Ok(false) => {
                        app.error = Some("密码不正确，请重新输入".into());
                        app.fields[0].update(cx, |input, cx| {
                            input.set_value("", w, cx);
                            input.focus(w, cx);
                        });
                    }
                    Err(_) => app.error = Some("无法读写本机密码，请重启后重试".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn save_settings(&mut self, candidate: Settings) -> bool {
        if let Err(e) = candidate.save() {
            self.error = Some(e.to_string());
            return false;
        }
        self.settings = candidate;
        true
    }
    pub fn submit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(form) = self.modal.clone() else {
            return;
        };
        self.error = None;
        self.notice = None;
        cx.notify();
        let values: Vec<_> = self.fields.iter().map(|i| i.read(cx).value()).collect();
        let val = |i: usize| values[i].trim().to_owned();
        let mut settings = self.settings.clone();
        match form {
            Form::Adult => self.submit_adult(&values, w, cx),
            Form::Forget(n) => {
                if let Some(idx) = n {
                    let old = settings.feeds.remove(idx);
                    if !self.save_settings(settings) {
                        return;
                    }
                    self.items.retain(|i| i.source != old.label);
                    self.covers.reset_queue();
                    self.queue_posters(cx);
                    self.schedule.forget(&old.label);
                    if self.demo() {
                        self.items = feed::samples().into_iter().map(Arc::new).collect()
                    }
                    self.navigate(Page::All, w, cx);
                } else {
                    settings.qb = None;
                    if !self.save_settings(settings) {
                        return;
                    }
                    self.generation += 1;
                    self.polling = false;
                    self.qb = None;
                    self.tasks.clear();
                    self.status = None;
                }
                self.hide();
            }
            Form::Feed(idx) => {
                let mut f = Feed {
                    label: val(0),
                    url: val(1),
                    minutes: self.draft_minutes,
                    no_art: self.draft_no_art,
                    ..Feed::default()
                };
                if f.label.is_empty()
                    || f.label.chars().count() > 24
                    || f.label.contains("://")
                    || f.url.is_empty()
                {
                    self.error = Some("请填写简短的订阅名称和完整订阅地址".into());
                    return;
                }
                if settings.feeds.iter().enumerate().any(|(i, x)| {
                    Some(i) != idx && (x.label == f.label || x.archive_id() == f.archive_id())
                }) {
                    self.error = Some("订阅地址或名称已存在".into());
                    return;
                }
                let Some(db) = self.archive.clone() else {
                    return;
                };
                let site = f.label.clone();
                let old = idx.map(|i| settings.feeds[i].clone());
                if let (Some(prev), Some(index)) = (&old, idx)
                    && prev.url == f.url
                    && prev.label == f.label
                {
                    f.namespace.clone_from(&prev.namespace);
                    settings.feeds[index] = f.clone();
                    if !self.save_settings(settings) {
                        return;
                    }
                    if prev.minutes != f.minutes {
                        self.schedule
                            .reschedule(&site, f.minutes, chrono::Utc::now().timestamp());
                    }
                    self.covers.reset_queue();
                    self.queue_posters(cx);
                    self.hide();
                    self.flash("已更新订阅设置", false);
                    return;
                }
                if old
                    .as_ref()
                    .is_some_and(|p| self.schedule.state(&p.label).is_some_and(|s| s.loading()))
                {
                    self.error = Some("此订阅正在刷新，请在同步结束后保存".into());
                    return;
                }
                let demo = self.demo();
                self.busy = true;
                self.search.update(cx, |v, cx| {
                    v.set_value("", w, cx);
                    v.set_placeholder(Page::All.search_hint(), w, cx)
                });
                let rename = old.as_ref().is_some_and(|o| o.url == f.url);
                background(
                    cx,
                    move || -> Result<_> {
                        db.identify(&mut f, true)?;
                        let snapshot = db.restore(&f)?;
                        let items = if rename { None } else { Some(feed::load(&f)?) };
                        Ok((f, snapshot, items))
                    },
                    move |app, result, cx| {
                        app.busy = false;
                        match result {
                            Ok((f, snapshot, items)) => {
                                if let Some(i) = idx {
                                    settings.feeds[i] = f
                                } else {
                                    settings.feeds.push(f)
                                }
                                if !app.save_settings(settings) {
                                    return;
                                }
                                if demo {
                                    app.items.clear()
                                }
                                if let Some(old) = old {
                                    app.items.retain(|i| i.source != old.label);
                                    app.schedule.forget(&old.label);
                                }
                                app.restore_feed(&site, snapshot);
                                app.page = Page::Site(site.clone());
                                app.filter = None;
                                app.only_4k = false;
                                app.hide();
                                app.reset_view(cx);
                                app.queue_posters(cx);
                                let now = chrono::Utc::now().timestamp();
                                if let Some(items) = items {
                                    if let Some(t) = app.schedule.begin(&site, now, true) {
                                        app.persist(site, t, items, cx)
                                    }
                                } else {
                                    app.schedule.reschedule(&site, app.draft_minutes, now);
                                }
                            }
                            Err(e) => app.error = Some(e.to_string()),
                        }
                    },
                );
            }
            Form::Qb => {
                let mut target = Endpoint {
                    base: val(0),
                    user: val(1),
                    pass: values[2].to_string(),
                };
                if target.pass.is_empty()
                    && let Some(old) = &self.settings.qb
                    && old.base == target.base
                    && old.user == target.user
                {
                    target.pass.clone_from(&old.pass);
                }
                settings.qb = Some(target.clone());
                self.start();
                background(
                    cx,
                    move || Qb::connect(&target),
                    move |app, res, _| {
                        app.busy = false;
                        match res {
                            Ok((q, t)) => {
                                if !app.save_settings(settings) {
                                    return;
                                }
                                app.flash(format!("已连接 qBittorrent {}", q.version), false);
                                app.qb = Some(q);
                                app.tasks = t;
                                app.status = None;
                                app.hide();
                            }
                            Err(e) => app.error = Some(e.to_string()),
                        }
                    },
                )
            }
            send @ (Form::Send(_) | Form::Local(_)) => {
                let Some(q) = self.qb.clone() else {
                    self.error = Some("下载器已断开，请重新连接".into());
                    return;
                };
                let (path, category, tags) = (val(0), val(1), val(2));
                let (id, kind) = match &send {
                    Form::Send(i) => (Some(i.id.clone()), i.kind.clone()),
                    _ => (None, String::new()),
                };
                let preference = if path != self.suggested_path.trim() {
                    self.settings
                        .qb
                        .clone()
                        .map(|endpoint| (endpoint, path.clone(), category.clone()))
                } else {
                    None
                };
                self.start();
                background(
                    cx,
                    move || {
                        let expected = if let Form::Send(item) = &send {
                            item.hash.clone()
                        } else {
                            None
                        };
                        let data = payload(send)?;
                        if let Some(expected) = expected {
                            ensure!(
                                crate::torrent::hashes(&data)?.contains(&expected),
                                "下载的种子与订阅中标注的哈希不同，已取消发送"
                            );
                        }
                        q.add(data, path, category, tags)
                    },
                    move |app, res, _| {
                        app.busy = false;
                        match res {
                            Ok((tasks, hash, added)) => {
                                app.tasks = tasks;
                                app.active_task = hash.clone();
                                app.hide();
                                app.flash(
                                    if added {
                                        "已在 NAS 确认下载任务"
                                    } else {
                                        "任务已存在，已跳过重复提交"
                                    },
                                    false,
                                );
                                let mut changed = false;
                                if added && let Some((endpoint, path, category)) = preference {
                                    app.library
                                        .paths
                                        .remember(&endpoint, &kind, &category, &path);
                                    changed = true;
                                }
                                if let Some(key) = id {
                                    app.library.sent.insert(key, hash);
                                    changed = true;
                                }
                                if changed && app.library.save().is_err() {
                                    app.flash("任务已确认，但本地记录写入失败", true)
                                }
                            }
                            Err(e) => app.error = Some(e.to_string()),
                        }
                    },
                );
            }
        }
    }
}

fn payload(send: Form) -> Result<Vec<u8>> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    match send {
        Form::Send(i) => feed::fetch(&i.url.ok_or_else(|| anyhow!("缺少种子链接"))?, LIMIT),
        Form::Local(path) => {
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("torrent")),
                "请选择 .torrent 文件"
            );
            ensure!(
                path.is_file() && path.metadata()?.len() <= LIMIT,
                "种子文件过大或不可读"
            );
            Ok(std::fs::read(path)?)
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::{ADULT, AdultAccess, Favorite, Library, ResourceOrder};

    #[test]
    fn recently_saved_precedes_older_and_undated_favorites() {
        let items = crate::feed::samples();
        let mut library = Library::default();
        for (idx, item) in items.iter().take(4).enumerate() {
            let mut saved = Favorite::new(item, idx as i64);
            if idx < 2 {
                saved.saved_at_ms = None;
            }
            library.stars.insert(item.id.clone(), saved);
        }
        let mut list = library.favorites(true).collect::<Vec<_>>();
        list.sort_by_key(|i| std::cmp::Reverse(ResourceOrder::Saved.key(i, &library)));
        let ids = list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids, ["demo-3", "demo-2", "demo-0", "demo-1"]);
        list.sort_by_key(|i| std::cmp::Reverse(ResourceOrder::Published.key(i, &library)));
        assert_eq!(list[0].id, "demo-0");
    }

    #[test]
    fn adult_items_need_both_an_unlocked_session_and_their_own_tab() {
        for access in [
            AdultAccess::Setup,
            AdultAccess::Locked,
            AdultAccess::Unlocked,
        ] {
            assert!(access.allows(None, "电影"));
            assert!(!access.allows(None, ADULT));
            assert!(access.allows(Some("电影"), "电影"));
            assert!(!access.allows(Some("电影"), ADULT));
            assert!(!access.allows(Some(ADULT), "电影"));
            assert_eq!(
                access.allows(Some(ADULT), ADULT),
                access == AdultAccess::Unlocked
            );
        }
    }
}
