use super::*;
use crate::covers::Picture;
use std::collections::HashSet;

enum Jump {
    Resource(String),
    Download(String),
    Section(Page),
}
struct ResultRow {
    name: String,
    detail: String,
    icon: &'static str,
    target: Jump,
}

impl Desk {
    fn results(&self, cx: &App) -> Vec<ResultRow> {
        let query = self.fields[0].read(cx).value().to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let matches = |text: &str| {
            let text = text.to_lowercase();
            words.iter().all(|w| text.contains(w))
        };
        let mut rows = Vec::new();
        if words.is_empty() {
            for (name, icon, page) in [
                ("发现", "compass", Page::Home),
                ("全部资源", "collection", Page::All),
                ("我的收藏", "bookmark", Page::Stars),
                ("心愿与追更", "icons/bell.svg", Page::Rules),
                ("下载篮", "basket", Page::Basket),
                ("下载任务", "download", Page::Tasks),
                ("偏好设置", "icons/settings.svg", Page::Preferences),
            ] {
                rows.push(ResultRow {
                    name: name.into(),
                    detail: "前往".into(),
                    icon,
                    target: Jump::Section(page),
                });
            }
            return rows;
        }
        let mut seen = HashSet::new();
        for item in self.items.iter().chain(self.library.favorites(self.demo())) {
            if !seen.insert(&item.id) || item.kind == ADULT {
                continue;
            }
            let saved = self.library.stars.contains_key(&item.id);
            if matches(&format!(
                "{} {} {} {} {} {}",
                item.title,
                item.source,
                item.kind,
                item.release,
                item.meta.text(),
                if saved { "收藏" } else { "" }
            )) {
                rows.push(ResultRow {
                    name: item.title.clone(),
                    detail: format!("{} · {}", item.source, item.quality()),
                    icon: if saved { "marked" } else { "film" },
                    target: Jump::Resource(item.id.clone()),
                });
                if rows.len() == 30 {
                    break;
                }
            }
        }
        // Do not surface known restricted torrents outside the separate category.
        let private: Vec<_> = self
            .items
            .iter()
            .chain(self.library.favorites(false))
            .filter(|i| i.kind == ADULT)
            .flat_map(|i| {
                self.library
                    .sent
                    .get(&i.id)
                    .into_iter()
                    .chain(i.hash.as_ref())
            })
            .chain(
                self.library
                    .history
                    .iter()
                    .filter(|h| h.adult)
                    .map(|h| &h.hash),
            )
            .collect();
        let jobs = self
            .tasks
            .iter()
            .filter(|t| {
                matches(&format!("{} {} {}", t.name, t.category, t.save_path))
                    && !private.iter().any(|h| t.matches(h))
            })
            .take(15)
            .map(|t| ResultRow {
                name: t.name.clone(),
                detail: format!("qB · {}", t.status()),
                icon: "download",
                target: Jump::Download(t.hash.clone()),
            });
        let pos = rows.len().min(4);
        rows.splice(pos..pos, jobs);
        rows
    }
    pub(super) fn move_result(&mut self, delta: isize, cx: &mut Context<Self>) {
        let n = self.results(cx).len();
        self.desktop.result = self
            .desktop
            .result
            .saturating_add_signed(delta)
            .min(n.saturating_sub(1));
        cx.notify();
    }
    pub(crate) fn open_result(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.desktop.shield || !matches!(self.modal, Some(Form::Palette)) {
            return;
        }
        let Some(result) = self.results(cx).into_iter().nth(self.desktop.result) else {
            return;
        };
        match result.target {
            Jump::Resource(id) => self.reveal_item(&id, w, cx),
            Jump::Section(page) => {
                self.hide();
                self.navigate(page, w, cx);
            }
            Jump::Download(hash) => {
                self.hide();
                self.navigate(Page::Tasks, w, cx);
                self.active_task = hash;
                if let Some(ix) = self.tasks.iter().position(|t| t.hash == self.active_task) {
                    self.scroll
                        .scroll_to_item_strict(ix, ScrollStrategy::Center)
                }
            }
        }
    }
    pub(super) fn palette(&self, cx: &mut Context<Self>) -> Div {
        let results = self.results(cx);
        let total = results.len();
        let offset = self.desktop.result.saturating_sub(6);
        let mut card = col()
            .w(px(580.))
            .gap(px(5.))
            .rounded(px(18.))
            .shadow_xl()
            .p(px(14.))
            .bg(rgb(WHITE))
            .child(
                row()
                    .gap(px(10.))
                    .px(px(8.))
                    .h(px(46.))
                    .child(ic("icons/search.svg", 20., BLUE))
                    .child(
                        div().min_w_0().flex_1().child(
                            Input::new(&self.fields[0])
                                .appearance(false)
                                .focus_bordered(false),
                        ),
                    )
                    .child(
                        small("dismiss", "icons/close.svg", MUTED)
                            .on_click(cx.listener(|a, _, w, cx| a.dismiss(w, cx))),
                    ),
            )
            .child(line());
        if total == 0 {
            card = card
                .child(label("没有匹配项，试试站点名、片名或下载目录。", 13., MUTED).p(px(18.)));
        }
        for (n, r) in results.into_iter().enumerate().skip(offset).take(7) {
            let selected = self.desktop.result == n;
            card = card.child(
                row()
                    .id(("jump", n))
                    .gap(px(10.))
                    .px(px(12.))
                    .h(px(42.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(selected, |v| v.bg(rgb(SEL)))
                    .hover(|v| v.bg(rgb(HOVER)))
                    .child(ic(r.icon, 17., if selected { BLUE } else { SUB }))
                    .child(bold(r.name, 14., TEXT).flex_1().truncate())
                    .child(label(r.detail, 12., MUTED).max_w(px(155.)).truncate())
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.desktop.result = n;
                        app.open_result(w, cx)
                    })),
            );
        }
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x09152c73))
            .items_center()
            .justify_center()
            .child(
                card.child(line()).child(
                    row()
                        .px(px(10.))
                        .pt(px(5.))
                        .child(label("↑ ↓ 选择     回车打开     Esc 退出", 12., SUB))
                        .child(gap())
                        .child(label(
                            format!("{} / {total}", (self.desktop.result + 1).min(total)),
                            12.,
                            MUTED,
                        )),
                ),
            )
    }
    pub(super) fn quicklook(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.desktop.shield
            || self.modal.is_some()
            || self.enlarged.is_some()
            || self.search.read(cx).focus_handle(cx).is_focused(w)
            || self.visible.is_empty()
        {
            return;
        }
        if self.desktop.preview.take().is_none() {
            self.desktop.preview = Some(0);
            self.record_view(&self.selected.clone());
        }
        cx.notify()
    }
    pub(super) fn turn_image(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(index) = self.desktop.preview.as_mut()
            && let Some(i) = self.visible.iter().find(|item| item.id == self.selected)
        {
            *index =
                (*index as isize + delta).rem_euclid((i.meta.gallery.len() + 1) as isize) as usize;
            cx.notify();
        }
    }
    pub(super) fn preview_view(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(i) = self.visible.iter().find(|i| i.id == self.selected).cloned() else {
            return div();
        };
        let n = i.meta.gallery.len() + 1;
        let idx = self.desktop.preview.unwrap_or(0) % n;
        let pic = if self.art_enabled(&i)
            && let Some(db) = &self.archive
        {
            self.covers.preview(db, &i, idx, cx)
        } else {
            Picture::Unavailable
        };
        let mut stage = row().size_full().flex_1().min_h_0().justify_center();
        if i.id.starts_with("demo-") {
            stage = stage.child(art(i.art, 610., 405.));
        } else {
            stage = match pic {
                Picture::Ready(image) => {
                    stage.child(img(image).size_full().object_fit(ObjectFit::Contain))
                }
                Picture::Loading => stage.child(label("正在读取图片…", 14., WHITE)),
                Picture::Unavailable => stage.child(bold("暂无可用图片", 16., WHITE)),
            };
        }
        let turn = |id, icon, direction| {
            small(id, icon, WHITE)
                .size(px(42.))
                .bg(rgba(0xffffff1f))
                .hover(|s| s.bg(rgba(0xffffff47)))
                .on_click(cx.listener(move |app, _, _, cx| app.turn_image(direction, cx)))
        };
        let line = [
            i.source.clone(),
            i.quality().into(),
            i.meta.technical(),
            size_text(i.size),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("   ·   ");
        col()
            .absolute()
            .inset_0()
            .occlude()
            .p(px(28.))
            .gap(px(14.))
            .bg(rgba(0x071323f7))
            .child(
                row()
                    .gap(px(14.))
                    .child(bold(i.title.clone(), 18., WHITE).truncate().flex_1())
                    .child(label(format!("{} / {n}", idx + 1), 13., WHITE))
                    .child(
                        small("close-preview", "icons/close.svg", WHITE)
                            .hover(|s| s.bg(rgba(0xffffff28)))
                            .on_click(cx.listener(|app, _, w, cx| app.dismiss(w, cx))),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .when(n > 1, |s| {
                        s.child(turn("prev-img", "icons/chevron-left.svg", -1))
                    })
                    .child(stage)
                    .when(n > 1, |s| {
                        s.child(turn("next-img", "icons/chevron-right.svg", 1))
                    }),
            )
            .child(bold(line, 15., WHITE).text_center().truncate())
            .child(label("← → 翻图      ↑ ↓ 切换资源      空格关闭", 13., 0x9aaec6).text_center())
    }
    pub(super) fn privacy_view(&self, cx: &mut Context<Self>) -> Div {
        col()
            .size_full()
            .bg(rgb(SIDE))
            .items_center()
            .justify_center()
            .gap(px(16.))
            .child(ic("lock", 30., BLUE))
            .child(bold("已隐藏窗口内容", 21., TEXT))
            .child(label("后台同步继续运行，18+ 分类已锁定。", 13., SUB))
            .child(
                action(
                    "resume",
                    "icons/arrow-right.svg",
                    if self.busy {
                        "操作进行中…"
                    } else {
                        "返回发现"
                    },
                    true,
                )
                .on_click(cx.listener(|app, _, w, cx| {
                    if !app.busy {
                        app.desktop.shield = false;
                        app.hide();
                        app.navigate(Page::Home, w, cx);
                    }
                })),
            )
    }
}
