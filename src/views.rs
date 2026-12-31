mod dialog;
mod downloads;
mod home;
mod nas;
mod navigation;
mod palette;
mod preferences;
mod resources;
mod rules;

use crate::{
    app::*,
    display::{age, bytes},
    feed::{ADULT, Item, KINDS},
    qb::{Task as Download, TaskFilter},
};
use chrono::Utc;
use gpui::{prelude::*, *};
use gpui_component::{ActiveTheme, input::Input};

const TEXT: u32 = 0x182336;
const SUB: u32 = 0x596a80;
const MUTED: u32 = 0x78879b;
const LINE: u32 = 0xe5eaf0;
const BLUE: u32 = 0x1967e9;
const HOVER: u32 = 0xf1f5fa;
const SEL: u32 = 0xeaf3ff;
const WHITE: u32 = 0xffffff;
const GREEN: u32 = 0x0b946b;
const RED: u32 = 0xc84147;
const SIDE: u32 = 0xf5f7fb;

// GPUI renders every component of this single-window workspace on its UI thread.
// Resolve design colors consistently for captured hover and virtual-list callbacks.
thread_local! {static DARK:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}
fn rgb(value: u32) -> Rgba {
    if !DARK.get() {
        return gpui::rgb(value);
    }
    gpui::rgb(match value {
        WHITE => 0x161c28,
        SIDE => 0x111723,
        HOVER => 0x242e40,
        TEXT => 0xeaf1fc,
        SUB | 0x435269 => 0xb5c3d7,
        MUTED | 0x9daabc => 0x91a4c1,
        LINE | 0xdfe5ed | 0xdbe2ec | 0xdfe5ee => 0x303b50,
        SEL | 0xe6f0ff | 0xdfeeff | 0xd8e9ff | 0xe0edff | 0xe7edf5 => 0x21395c,
        BLUE => 0x3880f5,
        GREEN | 0x15865d => 0x44ce9e,
        RED => 0xff867b,
        0x936514 | 0xb07613 | 0x9e6713 => 0xf9c058,
        0xe0f5ed | 0xecfaf5 | 0xe3f6ec => 0x173a35,
        0xfff3d9 | 0xfff2ce => 0x473520,
        0xffefeb => 0x462a34,
        0xeaf0f7 | 0xf6f9fd | 0xf8fafc | 0xf0f3f8 => 0x202939,
        0xa8ceff | 0xb2cbee => 0x406899,
        c if (c >> 16) > 209 && (c >> 8 & 255) > 209 && (c & 255) > 209 => 0x2b374b,
        c => c,
    })
}
fn foreground(c: u32) -> Rgba {
    if c == WHITE {
        gpui::rgb(c)
    } else if c == BLUE && DARK.get() {
        gpui::rgb(0x77b1ff)
    } else {
        rgb(c)
    }
}
fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn gap() -> Div {
    div().flex_1()
}
fn line() -> Div {
    div().w_full().h(px(1.)).flex_none().bg(rgb(LINE))
}
fn label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(foreground(color))
        .child(text.into())
}
fn bold(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    label(text, size, color).font_weight(FontWeight::SEMIBOLD)
}
fn ic(path: &'static str, size: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_none()
        .text_color(foreground(color))
}
fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().bg(rgb(color)).flex_none()
}
fn pill(s: impl Into<SharedString>, bg: u32, fg: u32) -> Div {
    bold(s, 11., fg)
        .px(px(7.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(rgb(bg))
        .whitespace_nowrap()
        .flex_none()
}
fn action(
    id: impl Into<ElementId>,
    icon: &'static str,
    title: &'static str,
    blue: bool,
) -> Stateful<Div> {
    let color = if blue { WHITE } else { SUB };
    row()
        .id(id)
        .justify_center()
        .flex_none()
        .cursor_pointer()
        .gap(px(7.))
        .px(px(13.))
        .h(px(34.))
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(if blue { BLUE } else { 0xdbe2ec }))
        .bg(rgb(if blue { BLUE } else { WHITE }))
        .hover(move |s| s.bg(rgb(if blue { 0x115bcf } else { HOVER })))
        .when(!icon.is_empty(), |v| v.child(ic(icon, 16., color)))
        .child(bold(title, 13., color))
}
fn small(id: impl Into<ElementId>, icon: &'static str, color: u32) -> Stateful<Div> {
    row()
        .id(id)
        .size(px(30.))
        .justify_center()
        .rounded(px(7.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(0xe6ecf4)))
        .child(ic(icon, 17., color))
}
fn art(i: usize, width: f32, height: f32) -> Div {
    use std::sync::{Arc, LazyLock};
    // Decode the single embedded atlas once and keep just the nine GPUI textures.
    static COVERS: LazyLock<Vec<Arc<RenderImage>>> = LazyLock::new(|| {
        let mut atlas = image::load_from_memory(include_bytes!("../assets/atlas.png"))
            .expect("built-in cover atlas")
            .into_rgba8();
        for px in atlas.pixels_mut() {
            px.0.swap(0, 2)
        }
        (0..9)
            .map(|k| {
                let tile =
                    image::imageops::crop_imm(&atlas, k % 3 * 512 + 2, k / 3 * 341 + 2, 508, 337)
                        .to_image();
                Arc::new(RenderImage::new([image::Frame::new(tile)]))
            })
            .collect()
    });
    div().w(px(width)).h(px(height)).flex_none().child(
        img(COVERS[i % 9].clone())
            .size_full()
            .rounded(px(if width > 100. { 11. } else { 7. })),
    )
}
fn size_text(v: u64) -> String {
    if v == 0 { "—".into() } else { bytes(v) }
}
fn time_text(v: i64) -> String {
    if v == 0 {
        "—".into()
    } else {
        age(Utc::now().timestamp() - v)
    }
}
fn key_value(name: &'static str, value: impl Into<SharedString>) -> Div {
    row()
        .gap(px(14.))
        .w_full()
        .justify_between()
        .child(label(name, 13., MUTED).flex_none())
        .child(
            label(value, 13., TEXT)
                .truncate()
                .font_weight(FontWeight::MEDIUM),
        )
}
impl Desk {
    fn filters(&self, cx: &mut Context<Self>) -> Div {
        let tasks = self.page == Page::Tasks;
        let task_labels = TaskFilter::TABS.map(|(_, label)| label);
        let kinds: &[&str] = if tasks { &task_labels } else { &KINDS };
        let mut bar = row().flex_wrap().gap(px(3.)).flex_1().min_w_0();
        for (idx, &title) in kinds.iter().enumerate() {
            let kind = (idx != 0).then_some(title);
            let active = if tasks {
                TaskFilter::TABS[idx].0 == self.task_filter
            } else {
                kind == self.filter
            };
            if !tasks && idx > 0 && !active && !self.has_kind(title) {
                continue;
            }
            bar = bar.child(
                row()
                    .id(("kind", idx))
                    .flex_none()
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .when(active, |v| v.bg(rgb(0xe6f0ff)))
                    .when(!active, |v| v.hover(|s| s.bg(rgb(HOVER))))
                    .when(title == ADULT && self.adult != AdultAccess::Unlocked, |v| {
                        v.gap(px(4.)).child(ic("lock", 13., SUB))
                    })
                    .child(
                        label(title, 13., if active { BLUE } else { SUB }).font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                    )
                    .on_click(cx.listener(move |app, _, w, cx| {
                        if tasks {
                            app.task_filter = TaskFilter::TABS[idx].0;
                            app.focus.focus(w);
                            app.reset_view(cx);
                            cx.notify()
                        } else {
                            app.select_kind(kind, w, cx)
                        }
                    })),
            );
        }
        row()
            .min_h(px(52.))
            .py(px(9.))
            .px(px(14.))
            .gap(px(6.))
            .flex_none()
            .child(bar)
            .when(!tasks, |s| {
                s.child(
                    row()
                        .id("uhd")
                        .px(px(8.))
                        .h(px(25.))
                        .border_1()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(rgb(if self.only_4k { BLUE } else { WHITE }))
                        .border_color(rgb(if self.only_4k { BLUE } else { LINE }))
                        .hover(|v| v.border_color(rgb(BLUE)))
                        .child(bold("4K", 12., if self.only_4k { WHITE } else { SUB }))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.only_4k = !app.only_4k;
                            app.reset_view(cx);
                            cx.notify()
                        })),
                )
                .when(self.page == Page::History, |s| {
                    s.child(
                        small("clear-view-history", "icons/delete.svg", SUB)
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("清空浏览记录").build(w, cx)
                            })
                            .on_click(cx.listener(|app, _, _, cx| app.clear_history(cx))),
                    )
                })
                .when(
                    matches!(
                        self.page,
                        Page::All | Page::Site(_) | Page::Free | Page::Today | Page::Library
                    ),
                    |s| {
                        s.child(
                            small(
                                "group-versions",
                                "layers",
                                if self.library.prefs.group { BLUE } else { SUB },
                            )
                            .tooltip(|w, cx| {
                                gpui_component::tooltip::Tooltip::new("聚合同片版本").build(w, cx)
                            })
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.preference(|p| p.group = !p.group, w, cx)
                            })),
                        )
                    },
                )
                .when(self.page != Page::History, |s| {
                    s.child(
                        row()
                            .id("order")
                            .gap(px(6.))
                            .px(px(7.))
                            .h(px(28.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(HOVER)))
                            .child(ic("sort", 15., SUB))
                            .child(label(self.resource_order().label(), 12., SUB))
                            .on_click(cx.listener(|app, _, _, cx| app.cycle_order(cx))),
                    )
                })
                .child(
                    small(
                        "layout",
                        if self.library.grid {
                            "list"
                        } else {
                            "collection"
                        },
                        if self.library.grid { BLUE } else { SUB },
                    )
                    .on_click(cx.listener(|app, _, _, cx| app.switch_layout(cx))),
                )
            })
    }
    fn step(&mut self, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(Form::Palette)) {
            self.move_result(delta, cx);
            return;
        }
        if self.enlarged.is_some()
            || self.desktop.shield
            || self.modal.is_some()
            || self.search.read(cx).focus_handle(cx).is_focused(w)
        {
            return;
        }
        let keys: Vec<_> = if self.page == Page::Tasks {
            self.matching_tasks(cx)
                .iter()
                .map(|n| self.tasks[*n].hash.as_str())
                .collect()
        } else {
            self.visible.iter().map(|i| i.id.as_str()).collect()
        };
        if keys.is_empty() {
            return;
        }
        let selected = if self.page == Page::Tasks {
            &mut self.active_task
        } else {
            &mut self.selected
        };
        let idx = keys
            .iter()
            .position(|k| k == selected)
            .map(|i| i.saturating_add_signed(delta).min(keys.len() - 1))
            .unwrap_or(0);
        *selected = keys[idx].to_string();
        if self.page != Page::Tasks {
            self.fresh.remove(selected);
            self.covers.select_gallery(selected);
            let id = selected.clone();
            self.record_view(&id);
            if self.desktop.preview.is_some() {
                self.desktop.preview = Some(0);
            }
        }
        let row = if self.library.grid && !matches!(self.page, Page::Tasks | Page::Versions(_)) {
            idx / self.grid_cols.max(1)
        } else {
            idx
        };
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify()
    }
}

fn empty(icon: &'static str, title: &str, hint: &str) -> Div {
    col()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .gap(px(12.))
        .child(
            row()
                .size(px(58.))
                .rounded(px(17.))
                .bg(rgb(SEL))
                .justify_center()
                .child(ic(icon, 26., BLUE)),
        )
        .child(bold(title.to_string(), 17., TEXT))
        .child(label(hint.to_string(), 13., SUB))
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        DARK.set(cx.theme().is_dark());
        if self.restore_focus {
            self.restore_focus = false;
            self.focus.focus(w);
        }
        let width = f32::from(w.viewport_size().width);
        let mut body = col().flex_1().min_w_0().h_full().child(self.toolbar(cx));
        if let Some((msg, bad)) = &self.notice {
            let color = if *bad { RED } else { GREEN };
            body = body.child(
                row()
                    .px(px(20.))
                    .h(px(36.))
                    .gap(px(9.))
                    .flex_none()
                    .bg(rgb(if *bad { 0xffefeb } else { 0xecfaf5 }))
                    .child(dot(color))
                    .child(label(msg.clone(), 13., color).truncate())
                    .child(gap())
                    .child(
                        small("close", "icons/close.svg", color).on_click(cx.listener(
                            |app, _, _, cx| {
                                app.notice = None;
                                cx.notify()
                            },
                        )),
                    ),
            )
        }
        if !self.desktop.shield {
            body = body.child(match self.page {
                Page::Home => self.home(width, cx),
                Page::Preferences => self.preferences(cx),
                Page::Tasks => self.downloads(cx),
                Page::Rules => self.rules_page(width, cx),
                Page::Basket => self.basket(width, cx),
                _ => self.resources(width, cx),
            });
        }
        let content = row()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(WHITE))
            .text_color(rgb(TEXT))
            .text_size(px(14.))
            .track_focus(&self.focus)
            .key_context("Workspace")
            .on_action(cx.listener(|app, _: &crate::Close, w, cx| {
                if app.should_close(w, cx) {
                    w.remove_window()
                }
            }))
            .on_action(cx.listener(|app, _: &crate::LockPrivate, w, cx| app.privacy(w, cx)))
            .on_action(cx.listener(|app, _: &crate::GlobalSearch, w, cx| app.open_palette(w, cx)))
            .on_action(cx.listener(|app, _: &crate::Preferences, w, cx| {
                if app.modal.is_none() && !app.desktop.shield {
                    app.navigate(Page::Preferences, w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &crate::Preview, w, cx| app.quicklook(w, cx)))
            .on_action(cx.listener(|app, _: &crate::LeftImage, _, cx| app.turn_image(-1, cx)))
            .on_action(cx.listener(|app, _: &crate::RightImage, _, cx| app.turn_image(1, cx)))
            .on_drop(cx.listener(|app, files: &ExternalPaths, w, cx| {
                if !app.desktop.shield
                    && app.modal.is_none()
                    && app.desktop.preview.is_none()
                    && app.enlarged.is_none()
                {
                    app.dropped_torrents(files.paths().to_vec(), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &crate::Find, w, cx| {
                if app.modal.is_none() && app.enlarged.is_none() && !app.desktop.shield {
                    if matches!(app.page, Page::Home | Page::Preferences) {
                        app.open_palette(w, cx);
                        return;
                    }
                    app.search.update(cx, |v, cx| v.focus(w, cx))
                }
            }))
            .on_action(cx.listener(|app, _: &crate::Refresh, _, cx| app.refresh(cx)))
            .on_action(cx.listener(|app, _: &crate::ToggleFavorite, w, cx| {
                if !app.search.read(cx).focus_handle(cx).is_focused(w) {
                    app.toggle_favorite(&app.selected.clone(), cx);
                }
            }))
            .on_action(cx.listener(|app, _: &crate::Subscribe, w, cx| {
                if app.modal.is_none() && app.enlarged.is_none() {
                    app.open(Form::Feed(None), w, cx)
                }
            }))
            .on_action(cx.listener(|app, _: &crate::Settings, w, cx| {
                if app.modal.is_none() && app.enlarged.is_none() {
                    app.open(Form::Qb, w, cx)
                }
            }))
            .on_action(
                cx.listener(|app, _: &gpui_component::input::Escape, w, cx| app.dismiss(w, cx)),
            )
            .on_action(cx.listener(|app, _: &crate::Cancel, w, cx| app.dismiss(w, cx)))
            .on_action(cx.listener(|app, _: &crate::Next, w, cx| app.step(1, w, cx)))
            .on_action(cx.listener(|app, _: &crate::Previous, w, cx| app.step(-1, w, cx)))
            .when(!self.desktop.shield, |v| {
                v.child(self.sidebar(f32::from(w.viewport_size().height) < 760., cx))
                    .child(body)
            })
            .when(self.desktop.shield, |v| v.child(self.privacy_view(cx)))
            .when(
                self.desktop.preview.is_some() && !self.desktop.shield,
                |v| v.child(self.preview_view(cx)),
            )
            .when_some(
                self.modal.as_ref().filter(|_| !self.desktop.shield),
                |v, f| v.child(self.modal_view(f, cx)),
            )
            .when_some(self.enlarged.clone(), |s, poster| {
                s.child(
                    col()
                        .id("full-poster")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(rgba(0x07162bdc))
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .gap(px(12.))
                        .child(
                            img(poster)
                                .w(relative(0.85))
                                .h(relative(0.83))
                                .object_fit(ObjectFit::Contain)
                                .rounded(px(12.)),
                        )
                        .child(label("点击图片或按 Esc 关闭", 13., WHITE))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.enlarged = None;
                            cx.notify()
                        })),
                )
            });
        #[cfg(windows)]
        let content = col()
            .size_full()
            .child(gpui_component::TitleBar::new().child("汐港 Tideport"))
            .child(div().flex_1().min_h_0().child(content));
        content
    }
}
