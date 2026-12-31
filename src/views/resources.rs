use super::*;
use crate::covers::Picture;
use crate::schedule::{clock, interval};
use gpui_component::tooltip::Tooltip;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Bookmark {
    Row,
    Poster,
    Detail,
}

pub(super) fn cover(
    i: &Item,
    image: Option<Arc<RenderImage>>,
    width: f32,
    height: f32,
    full: bool,
) -> Div {
    if i.id.starts_with("demo-") {
        return art(i.art, width, height);
    }
    let radius = px(if width > 80. { 9. } else { 5. });
    let base = col()
        .w(px(width))
        .h(px(height))
        .overflow_hidden()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(radius);
    if let Some(image) = image {
        // Landscape stills are kept at their original aspect ratio instead of
        // cutting a narrow slice out of the middle of a wide scene.
        let size = image.size(0);
        if size.width.0 as f32 > size.height.0 as f32 * 1.16 && height > width && !full {
            let name = if i.meta.name.is_empty() {
                i.title.clone()
            } else {
                i.meta.name.clone()
            };
            return base
                .bg(rgb(0x1e2d40))
                .gap(px(8.))
                .when(width > 100., |c| {
                    c.child(label(i.kind.clone(), 11., 0xb3c6df))
                })
                .child(
                    img(image)
                        .w_full()
                        .h(px(width * 0.57))
                        .object_fit(ObjectFit::Contain),
                )
                .when(width > 100., |c| {
                    c.child(
                        bold(name, 12., WHITE)
                            .text_center()
                            .px(px(9.))
                            .line_clamp(2),
                    )
                });
        }
        return base.child(
            img(image)
                .size_full()
                .object_fit(if full {
                    ObjectFit::Contain
                } else {
                    ObjectFit::Cover
                })
                .rounded(radius),
        );
    }
    // A typographic placeholder never substitutes artwork from another title.
    let palette = [
        (0x477fba, 0x182f58),
        (0x4e8f9a, 0x113c4e),
        (0x967daa, 0x453d74),
        (0x6f8599, 0x233651),
        (0xcd8751, 0x79394a),
        (0x70836e, 0x284344),
        (0xb57582, 0x59364e),
    ];
    let (a, b) = palette[i.id.as_bytes().first().copied().unwrap_or(0) as usize % palette.len()];
    let mut base = base
        .bg(linear_gradient(
            155.,
            linear_color_stop(rgb(a), 0.),
            linear_color_stop(rgb(b), 1.),
        ))
        .relative()
        .gap(px(6.));
    let vinyl = i.kind == "音乐";
    let diameter = if vinyl { width * 0.79 } else { width * 0.65 };
    if vinyl {
        base = base.child(
            row()
                .size(px(diameter))
                .rounded_full()
                .bg(rgba(0x10172ac5))
                .border_1()
                .border_color(rgba(0xffffff55))
                .justify_center()
                .child(
                    row()
                        .size(px(diameter * 0.77))
                        .rounded_full()
                        .border_1()
                        .border_color(rgba(0xffffff22))
                        .justify_center()
                        .child(
                            row()
                                .size(px(diameter * 0.4))
                                .rounded_full()
                                .bg(rgb(a))
                                .justify_center()
                                .child(div().size(px(4.)).rounded_full().bg(rgb(WHITE))),
                        ),
                ),
        );
    } else {
        base = base
            .child(
                div()
                    .absolute()
                    .top(px(height * 0.1))
                    .left(px(width * 0.1))
                    .size(px(diameter))
                    .rounded_full()
                    .bg(rgba(0xffffff12)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(height * 0.13))
                    .right(px(width * 0.12))
                    .size(px(diameter * 0.79))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(0xffffff26)),
            )
            .child(bold(
                i.title
                    .chars()
                    .next()
                    .unwrap_or('·')
                    .to_uppercase()
                    .to_string(),
                width * 0.35,
                WHITE,
            ));
        if width > 80. {
            base = base.child(label(i.kind.clone(), 12., 0xdce6f5))
        }
    }
    base
}
fn info_link(id: &'static str, name: &'static str, url: String) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .gap(px(3.))
        .py(px(4.))
        .child(label(name, 12., BLUE))
        .child(ic("icons/external-link.svg", 11., BLUE))
        .on_click(move |_, _, cx| cx.open_url(&url))
}

fn zoomable(
    id: impl Into<ElementId>,
    item: &Item,
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
    cx: &mut Context<Desk>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .cursor_pointer()
        .child(cover(item, Some(image.clone()), width, height, true))
        .on_click(cx.listener(move |app, _, _, cx| {
            app.enlarged = Some(image.clone());
            cx.notify()
        }))
}

impl Desk {
    pub(super) fn bookmark(
        &self,
        item: &Item,
        style: Bookmark,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id.clone();
        let saved = self.library.stars.contains_key(&id);
        let color = if saved { BLUE } else { SUB };
        let icon = if saved { "marked" } else { "bookmark" };
        let button = row()
            .id((ElementId::from("favorite"), id.clone()))
            .flex_none()
            .justify_center()
            .cursor_pointer()
            .rounded(px(8.));
        let button = match style {
            Bookmark::Row => button
                .size(px(32.))
                .hover(|s| s.bg(rgb(0xdfeeff)))
                .child(ic(icon, 17., if saved { BLUE } else { MUTED })),
            Bookmark::Poster => button
                .absolute()
                .top(px(7.))
                .left(px(7.))
                .size(px(28.))
                .bg(if saved {
                    rgba(0x1967e9ff)
                } else {
                    rgba(0x101c31bd)
                })
                .hover(|s| s.bg(rgb(0x115bcf)))
                .child(ic(icon, 16., WHITE)),
            Bookmark::Detail => button
                .h(px(30.))
                .min_w(px(81.))
                .px(px(10.))
                .ml(px(6.))
                .gap(px(5.))
                .bg(rgb(if saved { SEL } else { SIDE }))
                .hover(|s| s.bg(rgb(0xdfeeff)))
                .child(ic(icon, 15., color))
                .child(bold(if saved { "已收藏" } else { "收藏" }, 13., color)),
        };
        button
            .tooltip(move |w, cx| {
                let hint = Tooltip::new(if saved {
                    "取消收藏"
                } else {
                    "加入收藏"
                });
                if style == Bookmark::Detail {
                    hint.action(&crate::ToggleFavorite, Some("Workspace"))
                        .build(w, cx)
                } else {
                    hint.build(w, cx)
                }
            })
            .on_click(cx.listener(move |app, event: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count() == 1 {
                    app.toggle_favorite(&id, cx);
                }
            }))
    }

    fn resource_row(&mut self, index: usize, wide: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let i = self.visible[index].clone();
        let selected = i.id == self.selected;
        let time = if self.resource_order() == ResourceOrder::Saved {
            self.library
                .saved_at(&i.id)
                .map_or_else(|| "—".into(), |ms| time_text(ms / 1000))
        } else {
            time_text(i.time)
        };
        let quality = i.quality();
        let demo = i.id.starts_with("demo-");
        let art = self.artwork(&i, cx);
        let info = if demo {
            i.release.clone()
        } else {
            [i.source.clone(), i.kind.clone(), i.meta.technical()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ")
        };
        let visual = if demo {
            cover(&i, art, 70., 48., false)
        } else {
            row()
                .w(px(57.))
                .flex_none()
                .justify_center()
                .child(if i.kind == "音乐" {
                    cover(&i, art, 54., 54., false)
                } else {
                    cover(&i, art, 44., 61., false)
                })
        };
        let found = self.linked(&i);
        let editions = self.catalog.versions(&i.id).len();
        row()
            .id(("entry", index))
            .h(px(if demo { 76. } else { 82. }))
            .w_full()
            .pr(px(18.))
            .gap(px(12.))
            .cursor_pointer()
            .bg(rgb(if selected { SEL } else { WHITE }))
            .when(!selected, |s| s.hover(|s| s.bg(rgb(0xf6f9fd))))
            .child(
                div()
                    .w(px(3.))
                    .h(px(47.))
                    .rounded(px(2.))
                    .when(selected, |v| v.bg(rgb(BLUE))),
            )
            .child(visual)
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(6.))
                            .when(self.fresh.contains(&i.id), |s| s.child(dot(BLUE)))
                            .child(bold(i.title.clone(), 14., TEXT).truncate())
                            .when(!demo && !quality.is_empty(), |v| {
                                v.child(pill(
                                    quality,
                                    if quality == "4K" { 0xe0edff } else { 0xf0f3f8 },
                                    if quality == "4K" { BLUE } else { SUB },
                                ))
                            })
                            .when(editions > 1, |v| {
                                v.child(pill(format!("{editions} 版"), SEL, BLUE))
                            })
                            .when_some(i.free_label(), |v, f| v.child(pill(f, 0xe0f5ed, GREEN)))
                            .when(self.media.find(&i).is_some(), |v| {
                                v.child(ic("icons/circle-check.svg", 14., GREEN))
                            })
                            .when_some(found, |v, t| v.child(pill(t.status(), 0xe0f5ed, GREEN))),
                    )
                    .child(label(info, 12., MUTED).truncate()),
            )
            .when(wide, |v| {
                v.child(
                    row()
                        .justify_end()
                        .w(px(58.))
                        .gap(px(4.))
                        .flex_none()
                        .when_some(i.meta.score(), |s, (site, score)| {
                            s.child(bold(
                                format!("★ {score}"),
                                12.,
                                if site == "豆瓣" { GREEN } else { 0xb07613 },
                            ))
                        })
                        .when(i.meta.score().is_none() && i.seeds.is_some(), |s| {
                            s.child(ic("seed", 14., GREEN)).child(label(
                                i.seeds.unwrap_or_default().to_string(),
                                12.,
                                SUB,
                            ))
                        }),
                )
            })
            .child(
                label(size_text(i.size), 13., SUB)
                    .w(px(73.))
                    .text_right()
                    .flex_none(),
            )
            .child(label(time, 12., MUTED).w(px(75.)).text_right().flex_none())
            .child(
                row()
                    .w(px(64.))
                    .flex_none()
                    .justify_end()
                    .when(i.url.is_some(), |r| r.child(self.add_to_basket(&i, cx)))
                    .child(self.bookmark(&i, Bookmark::Row, cx)),
            )
            .on_click(cx.listener(move |app, e: &ClickEvent, w, cx| app.choose(&i, e, w, cx)))
    }
    fn choose(&mut self, item: &Item, e: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.record_view(&item.id);
        self.selected = item.id.clone();
        self.covers.select_gallery(&item.id);
        self.fresh.remove(&item.id);
        self.focus.focus(w);
        cx.notify();
        if e.click_count() == 2 {
            self.download(item.clone(), w, cx)
        }
    }
    fn poster_row(&mut self, n: usize, count: usize, width: f32, cx: &mut Context<Self>) -> Div {
        let landscape = self.demo() && self.page != Page::Stars;
        let height = (width * if landscape { 0.68 } else { 1.32 }).round();
        let mut cells = row().w_full().h(px(height + 81.)).px(px(12.)).gap(px(7.));
        for idx in n * count..((n + 1) * count).min(self.visible.len()) {
            let item = self.visible[idx].clone();
            let selected = item.id == self.selected;
            let image = self.artwork(&item, cx);
            let layout = row()
                .h(px(height))
                .w(px(width))
                .relative()
                .justify_center()
                .child(if item.kind == "音乐" && !landscape {
                    cover(&item, image, width, width, false)
                } else {
                    cover(&item, image, width, height, false)
                })
                .child(self.bookmark(&item, Bookmark::Poster, cx))
                .when_some(
                    item.free_label().or_else(|| {
                        let n = self.catalog.versions(&item.id).len();
                        (n > 1).then(|| format!("{n} 个版本"))
                    }),
                    |s, t| {
                        s.child(
                            bold(t, 11., WHITE)
                                .absolute()
                                .left(px(6.))
                                .bottom(px(6.))
                                .rounded(px(6.))
                                .bg(rgba(0x101c31ce))
                                .py(px(3.))
                                .px(px(6.)),
                        )
                    },
                )
                .when(item.url.is_some(), |s| {
                    s.child(
                        self.add_to_basket(&item, cx)
                            .absolute()
                            .right(px(7.))
                            .bottom(px(6.))
                            .bg(rgb(WHITE)),
                    )
                })
                .when_some(item.meta.score(), |s, (_, score)| {
                    s.child(
                        bold(format!("★ {score}"), 11., WHITE)
                            .absolute()
                            .top(px(7.))
                            .right(px(7.))
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(6.))
                            .bg(rgba(0x101c31ce)),
                    )
                });
            let sub = [item.quality(), &size_text(item.size)]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  ");
            cells = cells.child(
                col()
                    .id(("tile", idx))
                    .flex_none()
                    .w(px(width + 14.))
                    .p(px(6.))
                    .gap(px(5.))
                    .border_1()
                    .border_color(rgb(if selected { 0xa8ceff } else { WHITE }))
                    .bg(rgb(if selected { SEL } else { WHITE }))
                    .rounded(px(12.))
                    .cursor_pointer()
                    .hover(|v| v.border_color(rgb(0xafceff)))
                    .child(layout)
                    .child(bold(item.title.clone(), 13., TEXT).truncate())
                    .child(label(sub, 12., SUB).truncate())
                    .on_click(
                        cx.listener(move |app, e: &ClickEvent, w, cx| app.choose(&item, e, w, cx)),
                    ),
            );
        }
        cells
    }
    pub(super) fn linked(&self, item: &Item) -> Option<&Download> {
        let h = self.library.sent.get(&item.id).or(item.hash.as_ref())?;
        self.tasks.iter().find(|t| t.matches(h))
    }
    fn detached_favorite(&self, item: &Item) -> bool {
        self.page == Page::Stars
            && self.archive.is_some()
            && item.url.is_none()
            && !item.id.starts_with("demo-")
            && !self.items.iter().any(|live| live.id == item.id)
    }
    pub(super) fn download(&mut self, i: Item, w: &mut Window, cx: &mut Context<Self>) {
        if i.id.starts_with("demo-") {
            self.open(Form::Feed(None), w, cx)
        } else if let Some(t) = self.linked(&i) {
            let key = t.hash.clone();
            self.navigate(Page::Tasks, w, cx);
            self.active_task = key;
            if let Some(ix) = self.tasks.iter().position(|t| t.hash == self.active_task) {
                self.scroll.scroll_to_item(ix, ScrollStrategy::Center)
            }
        } else if self.detached_favorite(&i) {
            self.open(Form::Feed(None), w, cx)
        } else if i.url.is_none() {
            self.flash("此条目没有可用的种子链接，请刷新或更换订阅源", true);
            cx.notify()
        } else if self.settings.qb.is_none() {
            self.open(Form::Qb, w, cx)
        } else {
            self.open(Form::Send(Box::new(i)), w, cx)
        }
    }

    fn gallery_panel(&mut self, item: &Item, cx: &mut Context<Self>) -> Option<Div> {
        if !self.art_enabled(item) {
            return None;
        }
        let page = self.covers.gallery(self.archive.as_ref()?, item, cx)?;
        let total = item.meta.gallery.len();
        let mut heading = row()
            .gap(px(6.))
            .child(bold("附图", 14., TEXT))
            .child(label(format!("{total} 张"), 12., MUTED))
            .child(gap());
        if page.pages > 1 {
            let previous = (page.index + page.pages - 1) % page.pages;
            let next = (page.index + 1) % page.pages;
            let turn = |id, icon, index| {
                small(id, icon, SUB).on_click(cx.listener(move |app, _, _, cx| {
                    app.covers.show_gallery_page(index);
                    cx.notify();
                }))
            };
            heading = heading
                .child(turn("gallery-prev", "icons/chevron-left.svg", previous))
                .child(label(
                    format!("{} / {}", page.index + 1, page.pages),
                    12.,
                    SUB,
                ))
                .child(turn("gallery-next", "icons/chevron-right.svg", next));
        }
        let (width, height) = match total {
            1 => (272., 153.),
            2 => (133., 80.),
            _ => (86., 60.),
        };
        let mut thumbnails = row().w_full().flex_wrap().gap(px(6.));
        for (index, picture) in page.pictures.into_iter().enumerate() {
            let tile = row()
                .w(px(width))
                .h(px(height))
                .flex_none()
                .justify_center()
                .bg(rgb(HOVER))
                .rounded(px(6.));
            thumbnails = thumbnails.child(match picture {
                Picture::Ready(image) => {
                    tile.child(zoomable(("gallery", index), item, image, width, height, cx))
                }
                Picture::Loading => tile.child(label("加载中…", 11., MUTED)),
                Picture::Unavailable => tile.child(label("暂不可用", 11., MUTED)),
            });
        }
        Some(
            col()
                .flex_none()
                .gap(px(6.))
                .child(heading)
                .child(thumbnails),
        )
    }

    fn inspector(&mut self, i: &Item, cx: &mut Context<Self>) -> Div {
        let demo = i.id.starts_with("demo-");
        let text = if i.meta.original.is_empty() {
            i.title.clone()
        } else {
            i.meta.original.clone()
        };
        let mut panel = col()
            .w(px(314.))
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(rgb(LINE))
            .px(px(20.))
            .child(
                row()
                    .h(px(52.))
                    .flex_none()
                    .child(bold(
                        if self.detached_favorite(i) {
                            "离线收藏"
                        } else {
                            "资源详情"
                        },
                        14.,
                        TEXT,
                    ))
                    .child(gap())
                    .child(small("copy", "icons/copy.svg", SUB).on_click(cx.listener(
                        move |app, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            app.flash("已复制完整标题", false);
                            cx.notify()
                        },
                    )))
                    .child(self.bookmark(i, Bookmark::Detail, cx)),
            );
        let mut info = col()
            .id(SharedString::from(format!("inspect-{}", i.id)))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(13.))
            .pb(px(12.));
        let m = &i.meta;
        let mut titles = col().min_w_0().gap(px(6.)).child(
            bold(i.title.clone(), 18., TEXT)
                .line_height(px(24.))
                .line_clamp(3),
        );
        if demo {
            info = info.child(art(i.art, 273., 173.));
            titles = titles.child(label(
                i.release.split(" · ").next().unwrap_or_default().to_owned(),
                13.,
                SUB,
            ));
            info = info.child(titles.flex_none());
        } else {
            let media = self.artwork(i, cx);
            let original = m.name.clone();
            let subtitle = [m.year.as_str(), m.country.as_str(), m.season.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            titles = titles
                .flex_1()
                .when(!original.is_empty() && original != i.title, |v| {
                    v.child(label(original, 12., SUB).line_height(px(17.)).line_clamp(2))
                })
                .when(!subtitle.is_empty(), |v| {
                    v.child(label(subtitle, 12., MUTED).line_clamp(2))
                })
                .child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .when(!m.douban.is_empty(), |s| {
                            s.child(pill(format!("豆瓣 {}", m.douban), 0xe3f6ec, 0x15865d))
                        })
                        .when(!m.imdb.is_empty(), |s| {
                            s.child(pill(format!("IMDb {}", m.imdb), 0xfff2ce, 0x936514))
                        }),
                );
            let h = if i.kind == "音乐" { 106. } else { 145. };
            info = info.child(
                row()
                    .gap(px(12.))
                    .flex_none()
                    .child(if let Some(texture) = media {
                        zoomable("expand-cover", i, texture, 106., h, cx).into_any_element()
                    } else {
                        cover(i, None, 106., h, true).into_any_element()
                    })
                    .child(titles),
            );
        }
        let mut tags =
            row()
                .gap(px(5.))
                .flex_wrap()
                .flex_none()
                .child(pill(i.kind.clone(), SEL, BLUE));
        if !i.quality().is_empty() {
            tags = tags.child(pill(i.quality(), HOVER, SUB))
        }
        for tag in &m.tags {
            tags = tags.child(pill(tag.clone(), HOVER, SUB))
        }
        if demo {
            for tag in ["BluRay", "HDR10", "WEB-DL", "FLAC"] {
                if i.release.contains(tag) {
                    tags = tags.child(pill(tag, HOVER, SUB))
                }
            }
        }
        if let Some(badge) = i.free_label() {
            tags = tags.child(pill(badge, 0xe0f5ed, GREEN));
        }
        info = info.child(tags);
        let editions = self.catalog.versions(&i.id).len();
        if editions > 1 && !matches!(self.page, Page::Versions(_)) {
            let id = i.id.clone();
            info = info.child(
                row()
                    .id("compare-versions")
                    .flex_none()
                    .w_full()
                    .h(px(38.))
                    .rounded(px(9.))
                    .px(px(11.))
                    .gap(px(7.))
                    .bg(rgb(SEL))
                    .cursor_pointer()
                    .hover(|v| v.bg(rgb(0xdfeeff)))
                    .child(ic("layers", 16., BLUE))
                    .child(bold(format!("对比 {editions} 个版本"), 13., BLUE))
                    .child(gap())
                    .child(ic("icons/chevron-right.svg", 14., BLUE))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.navigate(Page::Versions(id.clone()), w, cx);
                        app.selected = id.clone();
                    })),
            );
        }
        if let Some(location) = self.media.find(i).cloned() {
            info = info.child(
                row()
                    .id("in-library")
                    .gap(px(6.))
                    .cursor_pointer()
                    .child(ic("icons/circle-check.svg", 15., GREEN))
                    .child(bold("媒体库中已有 · 打开", 13., GREEN))
                    .on_click(move |_, _, cx| match &location {
                        crate::media::Location::Local(path) => cx.reveal_path(path),
                        crate::media::Location::Remote(url) => cx.open_url(url),
                    }),
            );
        }
        if i.kind != ADULT {
            let target = i.clone();
            let mut buttons = row().gap(px(8.)).flex_wrap().child(
                action(
                    "watch",
                    "icons/bell.svg",
                    if i.kind == "剧集" {
                        "追更"
                    } else {
                        "加入心愿"
                    },
                    false,
                )
                .on_click(
                    cx.listener(move |app, _, w, cx| app.open_rule(None, Some(&target), w, cx)),
                ),
            );
            if i.url.is_some() {
                let target = i.clone();
                buttons = buttons.child(
                    action(
                        "basket",
                        "basket",
                        if self.in_basket(i) {
                            "移出下载篮"
                        } else {
                            "加入下载篮"
                        },
                        false,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.toggle_basket(&target, cx))),
                );
            }
            info = info.child(buttons);
        } else if i.url.is_some() {
            let target = i.clone();
            info = info.child(
                action(
                    "basket",
                    "basket",
                    if self.in_basket(i) {
                        "移出下载篮"
                    } else {
                        "加入下载篮"
                    },
                    false,
                )
                .on_click(cx.listener(move |app, _, _, cx| app.toggle_basket(&target, cx))),
            );
        }
        if !m.detail.is_empty() || !m.douban_id.is_empty() || !m.imdb_id.is_empty() {
            info = info.child(
                row()
                    .flex_none()
                    .gap(px(15.))
                    .when(!m.detail.is_empty(), |v| {
                        v.child(info_link("source", "站点详情", m.detail.clone()))
                    })
                    .when(!m.douban_id.is_empty(), |v| {
                        v.child(info_link(
                            "douban",
                            "豆瓣",
                            format!("https://movie.douban.com/subject/{}/", m.douban_id),
                        ))
                    })
                    .when(!m.imdb_id.is_empty(), |v| {
                        v.child(info_link(
                            "imdb",
                            "IMDb",
                            format!("https://www.imdb.com/title/{}/", m.imdb_id),
                        ))
                    }),
            );
        }
        if let Some(gallery) = self.gallery_panel(i, cx) {
            info = info.child(gallery);
        }
        info = info.child(line());
        let music = i.kind == "音乐";
        for (k, v) in [
            ("类型", &m.genre),
            (if music { "艺人" } else { "导演" }, &m.director),
            (if music { "厂牌" } else { "主演" }, &m.cast),
            (if music { "规格" } else { "语言" }, &m.language),
            (
                if music {
                    "曲目"
                } else if m.duration.chars().all(|c| c.is_ascii_digit()) {
                    "集数"
                } else {
                    "片长"
                },
                &m.duration,
            ),
        ] {
            if !v.is_empty() {
                info = info.child(
                    row()
                        .gap(px(10.))
                        .items_start()
                        .flex_none()
                        .child(label(k, 13., MUTED).w(px(36.)).flex_none())
                        .child(label(v.clone(), 13., TEXT).line_height(px(19.)).flex_1()),
                );
            }
        }
        if !m.summary.is_empty() {
            info = info.child(
                col()
                    .flex_none()
                    .gap(px(7.))
                    .child(bold(if music { "曲目列表" } else { "简介" }, 14., TEXT))
                    .child(label(m.summary.clone(), 13., SUB).line_height(px(21.))),
            );
        }
        if !demo {
            info = info.child(
                col()
                    .flex_none()
                    .gap(px(7.))
                    .child(line())
                    .child(bold("发布信息", 14., TEXT))
                    .child(label(m.original.clone(), 12., SUB).line_height(px(19.))),
            );
        }
        info = info
            .child(key_value("订阅源", i.source.clone()).flex_none())
            .child(key_value("资源大小", size_text(i.size)).flex_none())
            .when_some(i.seeds, |s, n| {
                s.child(key_value("做种人数", n.to_string()).flex_none())
            })
            .child(key_value("发布时间", time_text(i.time)).flex_none())
            .when_some(self.library.saved_at(&i.id), |s, ms| {
                s.child(key_value("收藏时间", time_text(ms / 1000)).flex_none())
            })
            .when_some(self.linked(i), |s, t| {
                s.child(key_value("下载状态", t.status()).flex_none())
            });
        let (icon, title, hint) = if demo {
            (
                "rss",
                "添加馒头订阅",
                "示例资源仅供预览，添加订阅后自动隐藏。",
            )
        } else if self.linked(i).is_some() {
            ("download", "查看下载任务", "已在 NAS 找到对应任务。")
        } else if self.detached_favorite(i) {
            (
                "rss",
                "添加原订阅",
                "已保留本机收藏。重新添加原订阅后可获取下载链接。",
            )
        } else if i.url.is_none() {
            ("refresh", "刷新订阅", "当前条目没有可用的种子链接。")
        } else if self.settings.qb.is_none() {
            ("server", "连接下载器", "先连接局域网中的 qBittorrent。")
        } else {
            ("send", "发送到 NAS", "")
        };
        let item = i.clone();
        let size = size_text(i.size);
        panel = panel.child(info).child(
            col()
                .gap(px(12.))
                .pt(px(12.))
                .pb(px(18.))
                .flex_none()
                .border_t_1()
                .border_color(rgb(LINE))
                .child(if hint.is_empty() {
                    row()
                        .gap(px(6.))
                        .child(dot(GREEN))
                        .child(label("qBittorrent", 12., SUB))
                        .child(gap())
                        .child(bold(size, 13., TEXT))
                } else {
                    label(hint, 12., MUTED).line_height(px(18.))
                })
                .child(
                    action("send", icon, title, true)
                        .h(px(39.))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            if icon == "refresh" {
                                app.refresh(cx)
                            } else {
                                app.download(item.clone(), w, cx)
                            }
                        })),
                ),
        );
        panel
    }
    pub(super) fn has_kind(&self, kind: &str) -> bool {
        if kind == ADULT && !matches!(self.page, Page::Stars | Page::Site(_) | Page::All) {
            return false;
        }
        match &self.page {
            Page::Stars => self.library.favorites(self.demo()).any(|i| i.kind == kind),
            Page::Free | Page::Library | Page::Today | Page::History => self
                .items
                .iter()
                .any(|i| i.kind == kind && self.matches_section(i)),
            Page::Site(site) => self
                .items
                .iter()
                .any(|i| i.kind == kind && i.source == *site),
            _ => self.items.iter().any(|i| i.kind == kind),
        }
    }
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let fresh = if self.fresh.is_empty() {
            0
        } else {
            self.visible
                .iter()
                .filter(|i| self.fresh.contains(&i.id))
                .count()
        };
        let count = if self.page == Page::Stars {
            format!("{} 条收藏", self.visible.len())
        } else if self.demo() {
            format!("{} 条资源", self.visible.len())
        } else {
            format!("本地 {} 条", self.visible.len())
        };
        let mut footer = row()
            .px(px(17.))
            .h(px(38.))
            .flex_none()
            .border_t_1()
            .border_color(rgb(LINE))
            .gap(px(7.))
            .child(label(count, 12., SUB).flex_none())
            .when(fresh > 0, |s| {
                s.child(label(format!("新增 {fresh}"), 12., BLUE).flex_none())
            })
            .child(gap());
        if self.removed_favorite.is_some() {
            return footer.child(label("已取消收藏", 13., SUB)).child(
                bold("撤销", 13., BLUE)
                    .id("undo-favorite")
                    .cursor_pointer()
                    .py(px(5.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .hover(|s| s.bg(rgb(SEL)))
                    .on_click(cx.listener(|app, _, _, cx| app.undo_favorite(cx))),
            );
        }
        if self.demo() {
            return footer.child(label(
                if self.page == Page::Stars {
                    "本机收藏"
                } else {
                    "离线预览"
                },
                12.,
                MUTED,
            ));
        }
        let chosen = self
            .settings
            .feeds
            .iter()
            .enumerate()
            .filter(|(_, f)| !matches!(&self.page,Page::Site(label) if *label!=f.label))
            .min_by_key(|(_, f)| {
                self.schedule
                    .state(&f.label)
                    .and_then(|s| s.next)
                    .unwrap_or(i64::MAX)
            });
        if let Some((n, f)) = chosen {
            let state = self.schedule.state(&f.label);
            let status = if self.restoring {
                "读取本地归档…".into()
            } else if self.schedule.active() {
                "正在同步…".into()
            } else if let Some(s) = state {
                let last = s.last.map(clock).unwrap_or_default();
                let next = s.next.map(clock).unwrap_or_default();
                if s.error.is_some() {
                    format!("同步失败   {next}")
                } else if s.next.is_none() {
                    format!("上次同步  {last}")
                } else {
                    format!("上次 {last}   ·   下次 {next}")
                }
            } else {
                String::new()
            };
            let title = if f.minutes == 0 {
                "手动刷新".into()
            } else {
                format!("每 {}", interval(f.minutes))
            };
            footer = footer.child(label(status, 12., MUTED).truncate()).child(
                row()
                    .id("timing")
                    .flex_none()
                    .gap(px(5.))
                    .cursor_pointer()
                    .rounded(px(5.))
                    .px(px(6.))
                    .py(px(4.))
                    .hover(|v| v.bg(rgb(SEL)))
                    .child(ic("clock", 14., BLUE))
                    .child(label(title, 12., BLUE))
                    .child(ic("icons/chevron-right.svg", 12., BLUE))
                    .on_click(
                        cx.listener(move |app, _, w, cx| app.open(Form::Feed(Some(n)), w, cx)),
                    ),
            );
        }
        footer
    }
    fn comparison(&mut self, cx: &mut Context<Self>) -> Div {
        let Some(selected) = self
            .visible
            .iter()
            .find(|i| i.id == self.selected)
            .cloned()
            .or_else(|| self.visible.first().cloned())
        else {
            return empty("layers", "没有可比版本", "清空搜索或返回全部资源。");
        };
        let mut list = col()
            .id("comparison")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .gap(px(9.))
            .px(px(18.))
            .py(px(12.));
        for (n, item) in self.visible.iter().enumerate() {
            let i = item.clone();
            let chosen = self.selected == i.id;
            let done = self.linked(item).is_some() || self.library.sent.contains_key(&i.id);
            let specs = [i.quality().to_owned(), i.meta.technical()]
                .into_iter()
                .filter(|k| !k.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let seed = i.seeds.map_or_else(|| "—".into(), |v| v.to_string());
            list = list.child(
                col()
                    .id(("version", n))
                    .w_full()
                    .flex_none()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(if chosen { BLUE } else { LINE }))
                    .bg(rgb(if chosen { SEL } else { WHITE }))
                    .hover(|s| s.border_color(rgb(BLUE)))
                    .p(px(14.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(bold(i.source.clone(), 14., TEXT).truncate())
                            .when(n == 0, |r| r.child(pill("偏好优先", 0xe0f5ed, GREEN)))
                            .when(done, |r| r.child(pill("已发送", SEL, BLUE)))
                            .when_some(i.free_label(), |r, txt| r.child(pill(txt, 0xe0f5ed, GREEN)))
                            .child(gap())
                            .when(item.url.is_some(), |s| {
                                s.child(self.add_to_basket(item, cx))
                            })
                            .child(self.bookmark(item, Bookmark::Row, cx)),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .child(bold(specs, 13., BLUE).flex_1().truncate())
                            .child(bold(size_text(i.size), 13., TEXT).w(px(78.)).text_right())
                            .child(ic("seed", 14., GREEN))
                            .child(label(seed, 13., SUB).w(px(41.))),
                    )
                    .child(label(i.meta.original.clone(), 12., SUB).line_clamp(2))
                    .on_click(
                        cx.listener(move |app, e: &ClickEvent, w, cx| app.choose(&i, e, w, cx)),
                    ),
            );
        }
        row()
            .min_h_0()
            .flex_1()
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        bold(selected.title.clone(), 18., TEXT)
                            .px(px(20.))
                            .pt(px(18.))
                            .truncate(),
                    )
                    .child(
                        label(
                            format!(
                                "{} 个版本   ·   按体积预算、画质和做种情况排序",
                                self.visible.len()
                            ),
                            12.,
                            MUTED,
                        )
                        .px(px(20.))
                        .py(px(8.)),
                    )
                    .child(list),
            )
            .child(self.inspector(&selected, cx))
    }

    pub(super) fn resources(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        let wide = width >= 1120.;
        if matches!(self.page, Page::Versions(_)) {
            return self.comparison(cx);
        }
        let mut content = col().flex_1().min_w_0().h_full();
        if self.page == Page::Library
            && self.visible.is_empty()
            && self.search.read(cx).value().is_empty()
            && self.filter.is_none()
            && !self.only_4k
        {
            return content
                .p(px(24.))
                .gap(px(18.))
                .child(self.media_controls(cx))
                .child(empty(
                    "film",
                    "没有匹配的入库资源",
                    "需要有可供匹配的订阅，文件名请包含片名和年份或季集。",
                ));
        }
        if self.page == Page::Today {
            let mut tabs = row()
                .w_full()
                .px(px(14.))
                .pt(px(12.))
                .gap(px(4.))
                .flex_wrap()
                .flex_none();
            for (n, label) in ["今日发布", "新入库", "收藏更新", "心愿命中"]
                .iter()
                .enumerate()
            {
                let count = self
                    .items
                    .iter()
                    .filter(|i| self.today_matches(n, i))
                    .count();
                let active = self.timeline.tab == n;
                tabs = tabs.child(
                    bold(
                        format!("{label}  {count}"),
                        12.,
                        if active { BLUE } else { SUB },
                    )
                    .id(("day", n))
                    .cursor_pointer()
                    .px(px(9.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .when(active, |v| v.bg(rgb(SEL)))
                    .hover(|v| v.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.timeline.tab = n;
                        app.filter = None;
                        app.reset_view(cx);
                        cx.notify();
                    })),
                );
            }
            content = content.child(tabs);
        }
        content = content.child(self.filters(cx));
        let footer = self.footer(cx);
        if self.visible.is_empty() {
            let (a, b) = if !self.search.read(cx).value().is_empty()
                || self.filter.is_some()
                || self.only_4k
            {
                ("没有匹配的资源", "换个关键词或调整筛选条件。")
            } else if self.page == Page::Today {
                ("这里还没有更新", "刷新订阅或选择其他栏目。")
            } else if self.page == Page::Free {
                ("暂无免费资源", "只展示订阅明确标注免费且未过期的条目。")
            } else if self.page == Page::History {
                (
                    "还没有浏览记录",
                    "从资源库打开详情后，会在这里保留最近浏览的普通资源。",
                )
            } else if self.has_kind(ADULT) {
                ("当前分类暂无资源", "可切换到其他分类查看。")
            } else if self.page == Page::Stars {
                (
                    "还没有收藏",
                    "点击列表或海报上的书签，把想看的资源保存在这里。",
                )
            } else if self.restoring {
                ("正在读取本地归档…", "请稍候。")
            } else if self.schedule.active() {
                ("正在同步订阅…", "请稍候。")
            } else {
                ("暂无资源", "请检查订阅源或重新刷新。")
            };
            return content
                .child(empty(
                    if self.page == Page::Stars {
                        "bookmark"
                    } else {
                        "collection"
                    },
                    a,
                    b,
                ))
                .child(footer);
        }
        let area = width - 204. - 314.;
        let count = self.visible.len();
        let cols = self.grid_columns(width);
        self.grid_cols = cols;
        if self.library.grid {
            let w = ((area - 24. + 7.) / cols as f32 - 21.).floor().min(240.);
            content = content.child(
                uniform_list(
                    "posters",
                    count.div_ceil(cols),
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range.map(|r| app.poster_row(r, cols, w, cx)).collect()
                    }),
                )
                .track_scroll(self.scroll.clone())
                .flex_1()
                .min_h_0()
                .w_full(),
            )
        } else {
            let has_seed = self.visible.iter().any(|i| i.seeds.is_some());
            let heading = row()
                .bg(rgb(0xf8fafc))
                .h(px(32.))
                .flex_none()
                .px(px(18.))
                .gap(px(12.))
                .border_y_1()
                .border_color(rgb(0xedf0f4))
                .child(label("资源名称", 12., MUTED).flex_1())
                .when(wide, |v| {
                    v.child(
                        label(
                            if has_seed {
                                "评分 / 做种"
                            } else {
                                "评分"
                            },
                            12.,
                            MUTED,
                        )
                        .text_right()
                        .w(px(70.)),
                    )
                })
                .child(label("大小", 12., MUTED).text_right().w(px(73.)))
                .child(
                    label(
                        if self.resource_order() == ResourceOrder::Saved {
                            "收藏于"
                        } else {
                            "发布"
                        },
                        12.,
                        MUTED,
                    )
                    .text_right()
                    .w(px(75.)),
                )
                .child(label("操作", 12., MUTED).text_center().w(px(64.)));
            let list = uniform_list(
                "resources",
                count,
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range.map(|idx| app.resource_row(idx, wide, cx)).collect()
                }),
            )
            .track_scroll(self.scroll.clone())
            .flex_1()
            .min_h_0()
            .w_full();
            content = content.child(heading).child(list)
        }
        let selected = self
            .visible
            .iter()
            .find(|i| i.id == self.selected)
            .unwrap_or(&self.visible[0])
            .clone();
        row()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(content.child(footer))
            .child(self.inspector(&selected, cx))
    }
}
