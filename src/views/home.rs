use super::resources::{Bookmark, cover};
use super::*;
use crate::discovery::{score, today};
use gpui_component::tooltip::Tooltip;
use std::{cmp::Reverse, sync::Arc};

impl Desk {
    pub(super) fn add_to_basket(&self, i: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let included = self.in_basket(i);
        let item = i.clone();
        small(
            "add-basket",
            if included {
                "icons/circle-check.svg"
            } else {
                "basket"
            },
            if included { BLUE } else { SUB },
        )
        .flex_none()
        .tooltip(move |w, cx| {
            Tooltip::new(if included {
                "移出下载篮"
            } else {
                "加入下载篮"
            })
            .build(w, cx)
        })
        .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
            cx.stop_propagation();
            if e.click_count() == 1 {
                app.toggle_basket(&item, cx);
            }
        }))
    }
    fn spotlight(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let catalog = &self.catalog.picks;
        let count = catalog.len().min(8);
        let Some(item) = catalog.get(self.desktop.home_page % count.max(1)).cloned() else {
            return col()
                .w_full()
                .p(px(24.))
                .gap(px(10.))
                .bg(rgb(SEL))
                .rounded(px(16.))
                .child(bold("从你的订阅出发", 22., TEXT))
                .child(label(
                    "添加订阅，或在全部资源中浏览已归档的内容。",
                    13.,
                    SUB,
                ))
                .child(
                    row().child(
                        action("first-feed", "rss", "添加订阅", true).on_click(
                            cx.listener(|app, _, w, cx| app.open(Form::Feed(None), w, cx)),
                        ),
                    ),
                );
        };
        let id = item.id.clone();
        let mut deck = row()
            .relative()
            .w_full()
            .h(px(210.))
            .flex_none()
            .overflow_hidden()
            .rounded(px(18.))
            .bg(linear_gradient(
                115.,
                linear_color_stop(gpui::rgb(0x0b224b), 0.),
                linear_color_stop(gpui::rgb(0x33b5bc), 1.),
            ));
        for (n, s) in [550., 465., 380., 295., 210.].into_iter().enumerate() {
            deck = deck.child(
                div()
                    .absolute()
                    .right(px(-72. + (n as f32) * 40.))
                    .top(px(-160. + (n as f32) * 40.))
                    .size(px(s))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(0xb0f3ff38)),
            );
        }
        let text = [
            item.kind.clone(),
            item.source.clone(),
            item.quality().into(),
            size_text(item.size),
            item.meta.year.clone(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty() && s != "—")
        .collect::<Vec<_>>()
        .join("   /   ");
        let mut buttons = row().gap(px(10.)).child(
            row()
                .id("hero-view")
                .cursor_pointer()
                .rounded(px(9.))
                .h(px(34.))
                .px(px(15.))
                .gap(px(8.))
                .bg(gpui::rgb(0xffffff))
                .hover(|s| s.bg(gpui::rgb(0xcbeaff)))
                .child(bold("查看详情", 13., 0x11376c))
                .child(ic("icons/arrow-right.svg", 14., 0x11376c))
                .on_click(cx.listener(move |app, _, w, cx| app.reveal_item(&id, w, cx))),
        );
        if count > 1 {
            buttons = buttons.child(
                row()
                    .id("hero-next")
                    .cursor_pointer()
                    .rounded(px(9.))
                    .h(px(34.))
                    .px(px(12.))
                    .gap(px(6.))
                    .bg(rgba(0xffffff1a))
                    .hover(|s| s.bg(rgba(0xffffff38)))
                    .child(ic("refresh", 14., WHITE))
                    .child(label("换一部", 13., WHITE))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.desktop.home_page = (app.desktop.home_page + 1) % count;
                        cx.notify();
                    })),
            );
        }
        let demo = item.id.starts_with("demo-");
        let title = if self.library.stars.is_empty() && self.library.browsed.is_empty() {
            "今日精选"
        } else {
            "为你推荐"
        };
        deck = deck.child(
            col()
                .flex_1()
                .min_w_0()
                .gap(px(10.))
                .pl(px(30.))
                .pr(px(16.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(ic("compass", 17., 0x88eeed))
                        .child(bold(title, 13., 0x88eeed)),
                )
                .child(
                    bold(item.title.clone(), 27., WHITE)
                        .line_height(px(36.))
                        .truncate(),
                )
                .child(label(text, 13., 0xc4e9ff).truncate())
                .child(buttons.mt(px(10.))),
        );
        let mut art_row = row().gap(px(12.)).pr(px(32.)).flex_none();
        let side = if width > 1170. && !demo {
            3
        } else if width > 1120. && demo {
            2
        } else {
            1
        };
        for idx in (0..side.min(count)).rev() {
            let other = self.catalog.picks[(self.desktop.home_page + idx) % count].clone();
            let thumb = self.artwork(&other, cx);
            let (w, h) = if demo {
                if idx == 0 { (223., 148.) } else { (154., 103.) }
            } else if idx == 0 {
                (119., 166.)
            } else {
                (99., 142.)
            };
            let k = other.id.clone();
            art_row = art_row.child(
                div()
                    .id(("hero-art", idx))
                    .rounded(px(11.))
                    .shadow_lg()
                    .bg(rgba(0xffffff33))
                    .p(px(2.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffffbb)))
                    .child(cover(&other, thumb, w, h, true))
                    .on_click(cx.listener(move |app, _, w, cx| app.reveal_item(&k, w, cx))),
            );
        }
        deck.child(art_row)
    }

    fn shelf(
        &mut self,
        title: &'static str,
        more: Option<Page>,
        entries: Vec<Arc<Item>>,
        width: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let handle = self.desktop.shelves.entry(title).or_default().clone();
        let landscape = entries.iter().all(|i| i.id.starts_with("demo-"));
        let usable = width - 260.;
        let cols = (usable / if landscape { 198. } else { 157. })
            .floor()
            .max(3.);
        let card_w = ((usable + 16.) / cols - 16.)
            .floor()
            .min(if landscape { 260. } else { 192. });
        let mut heading = row()
            .gap(px(10.))
            .child(bold(title, 17., TEXT))
            .child(gap());
        if let Some(page) = more {
            heading = heading.child(
                label("查看全部", 12., BLUE)
                    .id("more")
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, w, cx| app.navigate(page.clone(), w, cx))),
            );
        }
        if entries.len() > cols as usize {
            for (id, icon, direction) in [
                ("prev", "icons/chevron-left.svg", 1.),
                ("next", "icons/chevron-right.svg", -1.),
            ] {
                let h = handle.clone();
                heading = heading.child(
                    small(id, icon, SUB)
                        .size(px(25.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let offset = (h.offset().x
                                + px(direction * (card_w + 16.) * (cols - 1.)))
                            .clamp(-h.max_offset().width, px(0.));
                            h.set_offset(point(offset, px(0.)));
                            cx.notify();
                        })),
                );
            }
        }
        let mut cards = row()
            .id("strip")
            .w_full()
            .overflow_x_scroll()
            .track_scroll(&handle)
            .gap(px(16.));
        let h = (card_w * if landscape { 0.68 } else { 1.32 }).round();
        for (idx, i) in entries.into_iter().take(10).enumerate() {
            let key = i.id.clone();
            let count = self.catalog.versions(&i.id).len();
            let pic = self.artwork(&i, cx);
            let sub = [
                if !i.meta.season.is_empty() {
                    i.meta.season.clone()
                } else {
                    i.kind.clone()
                },
                i.quality().into(),
                size_text(i.size),
            ]
            .into_iter()
            .filter(|s| !s.is_empty() && s != "—")
            .collect::<Vec<_>>()
            .join(" · ");
            let mut art = row()
                .relative()
                .justify_center()
                .w_full()
                .h(px(h))
                .rounded(px(10.))
                .bg(rgb(SIDE))
                .child(if i.kind == "音乐" && !landscape {
                    cover(&i, pic, card_w, card_w, false)
                } else {
                    cover(&i, pic, card_w, h, false)
                })
                .child(self.bookmark(&i, Bookmark::Poster, cx));
            let badge = i.free_label().or_else(|| {
                if count > 1 {
                    Some(format!("{count} 版"))
                } else {
                    i.meta.score().map(|(_, v)| format!("★ {v}"))
                }
            });
            if let Some(text) = badge {
                art = art.child(
                    bold(text, 11., WHITE)
                        .absolute()
                        .right(px(7.))
                        .bottom(px(7.))
                        .bg(rgba(0x071c35d9))
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(px(5.)),
                );
            }
            let mut details = col()
                .min_w_0()
                .flex_1()
                .gap(px(3.))
                .child(bold(i.title.clone(), 14., TEXT).truncate())
                .child(label(sub, 12., MUTED).truncate());
            if i.url.is_some() {
                let send = i.clone();
                art = art.child(
                    row()
                        .id("send-now")
                        .absolute()
                        .right(px(7.))
                        .top(px(7.))
                        .size(px(28.))
                        .rounded(px(8.))
                        .justify_center()
                        .bg(rgba(0x101c31bd))
                        .hover(|s| s.bg(rgb(BLUE)))
                        .child(ic("send", 15., WHITE))
                        .tooltip(|w, cx| Tooltip::new("发送到 NAS").build(w, cx))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            cx.stop_propagation();
                            app.download((*send).clone(), w, cx)
                        })),
                );
            }
            let detail = if i.meta.original.is_empty() {
                i.release.clone()
            } else {
                i.meta.original.clone()
            };
            let hover_text = format!(
                "{}  ·  {}  ·  {}",
                i.source,
                size_text(i.size),
                detail.chars().take(72).collect::<String>()
            );
            details = details.px(px(1.));
            cards = cards.child(
                col()
                    .id(("suggestion", idx))
                    .tooltip(move |w, cx| Tooltip::new(hover_text.clone()).build(w, cx))
                    .flex_none()
                    .w(px(card_w))
                    .cursor_pointer()
                    .gap(px(9.))
                    .rounded(px(10.))
                    .hover(|s| s.bg(rgb(SEL)))
                    .child(art)
                    .child(
                        row()
                            .w_full()
                            .child(details)
                            .when(i.url.is_some(), |r| r.child(self.add_to_basket(&i, cx))),
                    )
                    .on_click(cx.listener(move |app, _, w, cx| app.reveal_item(&key, w, cx))),
            );
        }
        col()
            .w_full()
            .flex_none()
            .gap(px(12.))
            .child(heading)
            .child(cards)
    }

    pub(super) fn home(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let mut page = col()
            .id("discover-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(28.))
            .py(px(20.))
            .gap(px(24.));
        if self.restoring && self.items.is_empty() {
            return empty("compass", "正在打开本地资源库", "归档加载后即可浏览。");
        }
        if self.removed_favorite.is_some() {
            page = page.child(
                row()
                    .gap(px(8.))
                    .child(label("已取消收藏", 13., SUB))
                    .child(
                        bold("撤销", 13., BLUE)
                            .id("home-undo")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| app.undo_favorite(cx))),
                    ),
            );
        }
        page = page.child(self.spotlight(width, cx));
        let mut sorted: Vec<_> = self
            .items
            .iter()
            .filter(|i| i.kind != ADULT)
            .cloned()
            .collect();
        sorted.sort_by_key(|i| Reverse(i.time));
        let mut series: Vec<_> = sorted
            .iter()
            .filter(|i| i.kind == "剧集")
            .cloned()
            .collect();
        series.sort_by_key(|i| Reverse((i.seeds, score(i), i.time)));
        let mut rated: Vec<_> = sorted
            .iter()
            .filter(|i| i.kind == "电影" && score(i) >= 750)
            .cloned()
            .collect();
        rated.sort_by_cached_key(|i| Reverse(score(i)));
        let mut recent: Vec<_> = sorted
            .iter()
            .filter(|i| self.library.browsed.contains(&i.id))
            .cloned()
            .collect();
        recent.sort_by_cached_key(|i| self.library.browsed.iter().position(|k| k == &i.id));
        let mut saved: Vec<_> = self
            .library
            .favorites(self.demo())
            .filter(|i| i.kind != ADULT)
            .map(|i| {
                self.items
                    .iter()
                    .find(|live| live.id == i.id)
                    .unwrap_or(i)
                    .clone()
            })
            .collect();
        saved.sort_by_key(|i| Reverse((self.library.saved_at(&i.id), i.time)));
        let mut highlights = row().w_full().gap(px(12.)).flex_none();
        let wishes: Vec<_> = sorted
            .iter()
            .filter(|i| self.rules.matching(i))
            .cloned()
            .collect();
        for (idx, (page, title, icon, count)) in [
            (
                Page::Today,
                "今日更新",
                "icons/calendar.svg",
                self.catalog.today,
            ),
            (Page::Rules, "心愿命中", "icons/bell.svg", wishes.len()),
            (Page::Free, "免费资源", "gift", self.catalog.free),
            (
                Page::Tasks,
                "正在运行",
                "download",
                self.tasks.iter().filter(|t| t.running()).count(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            highlights = highlights.child(
                row()
                    .id(("highlight", idx))
                    .h(px(54.))
                    .flex_1()
                    .px(px(15.))
                    .gap(px(8.))
                    .bg(rgb(SIDE))
                    .rounded(px(11.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SEL)))
                    .child(ic(icon, 16., BLUE))
                    .child(label(title, 13., SUB))
                    .child(gap())
                    .child(bold(count.to_string(), 18., TEXT))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if page == Page::Tasks {
                            app.show_running(w, cx)
                        } else {
                            app.navigate(page.clone(), w, cx)
                        }
                    })),
            );
        }
        page = page.child(highlights);
        let daily = sorted
            .iter()
            .filter(|i| today(i.time))
            .cloned()
            .collect::<Vec<_>>();
        let (headline, news, destination) = if daily.is_empty() {
            ("最近入库", sorted, Page::All)
        } else {
            ("今日上新", daily, Page::Today)
        };
        for (name, link, mut items) in [
            ("正在追更", Some(Page::Rules), wishes),
            ("继续浏览", Some(Page::History), recent),
            (headline, Some(destination), news),
            ("高分电影", None, rated),
            ("热门剧集", None, series),
            ("最近收藏", Some(Page::Stars), saved),
            ("猜你喜欢", None, self.catalog.picks.clone()),
        ] {
            if items.is_empty() {
                continue;
            }
            if self.library.prefs.group && !matches!(name, "最近收藏" | "继续浏览") {
                self.catalog.distinct(&mut items);
            }
            page = page.child(
                div()
                    .id(name)
                    .flex_none()
                    .w_full()
                    .child(self.shelf(name, link, items, width, cx)),
            );
        }
        col().flex_1().min_h_0().child(page)
    }
}
