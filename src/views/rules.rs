use super::*;
use crate::rules::{Codec, Hit, Offer, Panel, Prefer, Progress, Quality, Rule};
use gpui_component::input::{InputEvent, InputState};
use std::{collections::HashMap, sync::Arc};

const QUALITIES: &[(Quality, &str)] = &[
    (Quality::Any, "不限"),
    (Quality::Hd, "720p"),
    (Quality::FullHd, "1080p"),
    (Quality::Uhd, "4K"),
    (Quality::EightK, "8K"),
];
const CODECS: &[(Codec, &str)] = &[
    (Codec::Any, "不限"),
    (Codec::Avc, "H.264"),
    (Codec::Hevc, "H.265"),
    (Codec::Av1, "AV1"),
];
const OFFERS: &[(Offer, &str)] = &[
    (Offer::Any, "不限"),
    (Offer::Free, "Free"),
    (Offer::Double, "2X 上传"),
    (Offer::Limited, "限时 Free"),
];
const PREFERENCES: &[(Prefer, &str)] = &[
    (Prefer::Any, "最新发布"),
    (Prefer::Hdr, "HDR 优先"),
    (Prefer::Dv, "DV 优先"),
    (Prefer::Both, "HDR / DV 优先"),
];
const SUBS: &[(bool, &str)] = &[(false, "不限"), (true, "中文字幕")];

fn rule_summary(rule: &Rule) -> String {
    let mut tags = Vec::new();
    fn selected<T: PartialEq + Copy>(set: &[(T, &'static str)], key: T) -> Option<&'static str> {
        set.iter()
            .skip(1)
            .find(|(k, _)| *k == key)
            .map(|(_, label)| *label)
    }
    if let Some(n) = rule.season {
        tags.push(format!("S{n:02}"));
    }
    for tag in [
        selected(QUALITIES, rule.quality),
        selected(CODECS, rule.codec),
        selected(SUBS, rule.chinese),
        selected(OFFERS, rule.offer),
        selected(PREFERENCES, rule.prefer),
    ]
    .into_iter()
    .flatten()
    {
        tags.push(tag.to_owned());
    }
    match (rule.min_gb, rule.max_gb) {
        (Some(a), Some(b)) => tags.push(format!("{a}–{b} GB")),
        (Some(n), None) => tags.push(format!("≥ {n} GB")),
        (None, Some(n)) => tags.push(format!("≤ {n} GB")),
        _ => {}
    }
    if !rule.exclude.is_empty() {
        tags.push(format!("排除 {}", rule.exclude));
    }
    if tags.is_empty() {
        "全部版本".to_owned()
    } else {
        tags.join(" · ")
    }
}

fn choices<T: Copy + PartialEq + 'static>(
    name: &'static str,
    values: &'static [(T, &'static str)],
    current: T,
    set: fn(&mut Rule, T),
    cx: &mut Context<Desk>,
) -> Div {
    let mut group = row()
        .gap(px(5.))
        .child(bold(name, 13., SUB).w(px(72.)).flex_none());
    for (n, &(value, text)) in values.iter().enumerate() {
        let active = current == value;
        group = group.child(
            row()
                .id((name, n))
                .flex_1()
                .h(px(28.))
                .rounded(px(7.))
                .justify_center()
                .cursor_pointer()
                .bg(rgb(if active { SEL } else { SIDE }))
                .hover(|s| s.bg(rgb(0xdfeeff)))
                .child(label(text, 12., if active { BLUE } else { SUB }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    set(&mut app.rules.draft, value);
                    app.preview_rule(cx)
                })),
        );
    }
    group
}

impl Desk {
    pub fn open_rule(
        &mut self,
        idx: Option<usize>,
        seed: Option<&Item>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.enlarged.is_some() || seed.is_some_and(|i| i.kind == ADULT) {
            return;
        }
        if self.rules.locked {
            self.flash("无法读取 rules.json，请检查文件后重启", true);
            cx.notify();
            return;
        }
        let rule = idx
            .and_then(|n| self.rules.book.rules.get(n).cloned())
            .or_else(|| seed.map(Rule::from_item))
            .unwrap_or_default();
        self.restore_focus = false;
        self.form_listeners.clear();
        self.fields.clear();
        let inputs = [
            ("多个词用空格分隔，全部匹配", rule.query.clone()),
            ("任意命中即跳过", rule.exclude.clone()),
            (
                "不限",
                rule.min_gb.map(|n| n.to_string()).unwrap_or_default(),
            ),
            (
                "不限",
                rule.max_gb.map(|n| n.to_string()).unwrap_or_default(),
            ),
            (
                "留空不追剧",
                rule.season.map(|n| n.to_string()).unwrap_or_default(),
            ),
            (
                "0",
                if rule.watched == 0 {
                    String::new()
                } else {
                    rule.watched.to_string()
                },
            ),
        ];
        for (placeholder, text) in inputs {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(placeholder)
                    .default_value(text)
            });
            self.form_listeners.push(cx.subscribe_in(
                &input,
                w,
                |app, _, event: &InputEvent, w, cx| match event {
                    InputEvent::Change => app.preview_rule(cx),
                    InputEvent::PressEnter { .. } if !app.rules.deleting => app.submit(w, cx),
                    _ => {}
                },
            ));
            self.fields.push(input);
        }
        self.fields[0].update(cx, |i, cx| i.focus(w, cx));
        self.modal = Some(Form::Rule(idx));
        self.rules.draft = rule;
        self.preview_rule(cx);
    }

    fn read_rule(&self, cx: &App) -> anyhow::Result<Rule> {
        let mut rule = self.rules.draft.clone();
        let value = |index: usize| self.fields[index].read(cx).value().trim().to_owned();
        fn number<T: std::str::FromStr>(s: String, message: &str) -> anyhow::Result<Option<T>> {
            if s.is_empty() {
                return Ok(None);
            }
            s.parse()
                .map(Some)
                .map_err(|_| anyhow::anyhow!("{message}"))
        }
        rule.query = value(0);
        rule.exclude = value(1);
        rule.min_gb = number(value(2), "最小体积请填写数字")?;
        rule.max_gb = number(value(3), "最大体积请填写数字")?;
        rule.season = number(value(4), "季数请填写整数")?;
        rule.watched = number(value(5), "已看集数请填写整数")?.unwrap_or_default();
        rule.validate()?;
        Ok(rule)
    }

    pub(crate) fn preview_rule(&mut self, cx: &mut Context<Self>) {
        self.rules.deleting = false;
        self.error = None;
        // Drop the previous task before scheduling a new preview. Long
        // archives should not block typing or surface stale matches.
        self.rules.preview_job = None;
        let rule = match self.read_rule(cx) {
            Ok(rule) => rule,
            Err(e) => {
                self.rules.preview = e.to_string();
                cx.notify();
                return;
            }
        };
        self.rules.preview = "正在匹配本机资源…".to_owned();
        let executor = cx.background_executor().clone();
        let source = if self.demo() {
            "示例"
        } else {
            "本地历史"
        };
        self.rules.preview_job = Some(cx.spawn(async move |this, cx| {
            Timer::after(std::time::Duration::from_millis(130)).await;
            let Ok(Some(items)) = this.read_with(cx, |app, _| {
                matches!(app.modal, Some(Form::Rule(_))).then(|| app.items.clone())
            }) else {
                return;
            };
            let hits = executor.spawn(async move { rule.results(&items) }).await;
            let _ = this.update(cx, |app, cx| {
                if !matches!(app.modal, Some(Form::Rule(_))) {
                    return;
                }
                app.rules.preview = if let Some(hit) = hits.first() {
                    let sample = if hit.item.meta.original.is_empty() {
                        &hit.item.title
                    } else {
                        &hit.item.meta.original
                    };
                    format!("{source}匹配 {} 条  ·  {sample}", hits.len())
                } else {
                    format!("{source}暂无匹配，保存后会继续留意新增资源")
                };
                cx.notify();
            });
        }));
        cx.notify()
    }

    pub fn save_rule(&mut self, idx: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let mut book = self.rules.book.clone();
        let deleting = self.rules.deleting && idx.is_some();
        let selected = idx.unwrap_or(book.rules.len());
        if deleting {
            book.rules.remove(selected);
        } else {
            let rule = match self.read_rule(cx) {
                Ok(rule) => rule,
                Err(e) => {
                    self.error = Some(e.to_string());
                    cx.notify();
                    return;
                }
            };
            if idx.is_some() {
                book.rules[selected] = rule;
            } else {
                book.rules.push(rule);
            }
        }
        if self.rules.commit(book).is_err() {
            self.error = Some("保存失败，请检查本机数据目录的写入权限".to_owned());
            cx.notify();
            return;
        }
        self.rules.selected = selected.min(self.rules.book.rules.len().saturating_sub(1));
        self.rules.panel = Panel::Matches;
        self.hide();
        self.check_rules(cx);
        self.navigate(Page::Rules, w, cx);
        self.flash(
            if deleting {
                "已删除心愿"
            } else {
                "已保存心愿，仅提醒新匹配"
            },
            false,
        );
    }

    pub fn rule_dialog(&self, idx: Option<usize>, cx: &mut Context<Self>) -> Div {
        let rule = &self.rules.draft;
        let field = |n: usize, name: &'static str| {
            col()
                .flex_1()
                .min_w_0()
                .gap(px(6.))
                .child(bold(name, 12., SUB))
                .child(
                    Input::new(&self.fields[n])
                        .tab_index(n as isize + 1)
                        .h(px(33.)),
                )
        };
        let deleting = self.rules.deleting;
        let title = if idx.is_some() {
            "编辑心愿"
        } else {
            "新建心愿"
        };
        let card = col()
            .w(px(594.))
            .bg(rgb(WHITE))
            .rounded(px(16.))
            .shadow_xl()
            .p(px(23.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(9.))
                    .child(ic("icons/heart.svg", 19., BLUE))
                    .child(bold(title, 19., TEXT))
                    .child(gap())
                    .child(label("只提醒，不自动发送到 NAS", 12., SUB)),
            )
            .child(
                row()
                    .gap(px(12.))
                    .child(field(0, "片名或关键词"))
                    .child(field(1, "排除词")),
            )
            .child(
                row()
                    .gap(px(12.))
                    .child(field(2, "最小体积 · GB"))
                    .child(field(3, "最大体积 · GB"))
                    .child(field(4, "追剧 · 第几季"))
                    .child(field(5, "已看至第几集")),
            )
            .child(choices(
                "分辨率",
                QUALITIES,
                rule.quality,
                |r, v| r.quality = v,
                cx,
            ))
            .child(choices(
                "视频编码",
                CODECS,
                rule.codec,
                |r, v| r.codec = v,
                cx,
            ))
            .child(choices(
                "字幕",
                SUBS,
                rule.chinese,
                |r, v| r.chinese = v,
                cx,
            ))
            .child(choices(
                "站点优惠",
                OFFERS,
                rule.offer,
                |r, v| r.offer = v,
                cx,
            ))
            .child(choices(
                "版本排序",
                PREFERENCES,
                rule.prefer,
                |r, v| r.prefer = v,
                cx,
            ))
            .child(
                row()
                    .gap(px(8.))
                    .bg(rgb(SIDE))
                    .rounded(px(8.))
                    .px(px(10.))
                    .h(px(38.))
                    .child(ic("icons/search.svg", 15., MUTED))
                    .child(
                        label(
                            self.error.clone().unwrap_or_else(|| {
                                if deleting {
                                    "删除后停止追踪。已有资源、提醒和 NAS 任务会保留。".to_owned()
                                } else {
                                    self.rules.preview.clone()
                                }
                            }),
                            12.,
                            if deleting || self.error.is_some() {
                                RED
                            } else {
                                SUB
                            },
                        )
                        .truncate(),
                    ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .when(idx.is_some(), |s| {
                        s.child(
                            label(
                                if deleting {
                                    "保留心愿"
                                } else {
                                    "删除心愿"
                                },
                                13.,
                                if deleting { SUB } else { RED },
                            )
                            .id("delete-rule")
                            .cursor_pointer()
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.error = None;
                                app.rules.deleting = !app.rules.deleting;
                                cx.notify()
                            })),
                        )
                    })
                    .child(gap())
                    .child(
                        action("cancel-rule", "", "取消", false)
                            .on_click(cx.listener(|app, _, w, cx| app.dismiss(w, cx))),
                    )
                    .child(
                        action(
                            "save-rule",
                            "",
                            if deleting {
                                "确认删除"
                            } else {
                                "保存心愿"
                            },
                            true,
                        )
                        .when(deleting, |a| {
                            a.bg(rgb(RED))
                                .border_color(rgb(RED))
                                .hover(|s| s.bg(rgb(0xb6353d)))
                        })
                        .on_click(cx.listener(|app, _, w, cx| app.submit(w, cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x182b4759))
            .child(card)
    }
}

struct ResultRow {
    item: Arc<Item>,
    episodes: Option<crate::rules::Episodes>,
    preferred: bool,
    unread: bool,
    time: i64,
}

impl ResultRow {
    fn matches(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let i = &self.item;
        let text = format!(
            "{} {} {} {} {} {}",
            i.title,
            i.source,
            i.release,
            i.quality(),
            i.meta.name,
            i.meta.original
        )
        .to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }
}

fn episode_list(episodes: &[u16]) -> String {
    let mut text = episodes
        .iter()
        .take(5)
        .map(|n| format!("E{n:02}"))
        .collect::<Vec<_>>()
        .join("、");
    if episodes.len() > 5 {
        text.push_str(&format!(" 等 {} 集", episodes.len()));
    }
    text
}

impl Desk {
    fn select_rule(&mut self, idx: usize, panel: Panel, cx: &mut Context<Self>) {
        self.rules.selected = idx;
        self.rules.panel = panel;
        self.scroll = UniformListScrollHandle::new();
        cx.notify()
    }

    fn mark_rule_read(&mut self, id: Option<&str>, cx: &mut Context<Self>) {
        let mut book = self.rules.book.clone();
        let mut dirty = false;
        for record in &mut book.inbox {
            if !record.read && id.is_none_or(|id| id == record.id) {
                record.read = true;
                dirty = true;
            }
        }
        if dirty && self.rules.commit(book).is_err() {
            self.flash("未能保存提醒状态，请检查本机写入权限", true);
        }
        cx.notify()
    }

    fn rule_list(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let inbox = self.rules.panel == Panel::Inbox;
        let unread = self.rules.unread();
        let mut list = col()
            .id("rule-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(4.));
        for (n, rule) in self.rules.book.rules.iter().enumerate() {
            let current = !inbox && self.rules.selected == n;
            let count = self.rules.hits.get(n).map_or(0, Vec::len);
            list = list.child(
                col()
                    .id(("wish", n))
                    .flex_none()
                    .cursor_pointer()
                    .px(px(12.))
                    .py(px(11.))
                    .gap(px(5.))
                    .rounded(px(9.))
                    .bg(rgb(if current { SEL } else { WHITE }))
                    .when(!current, |s| s.hover(|v| v.bg(rgb(HOVER))))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(
                                bold(rule.query.clone(), 14., if current { BLUE } else { TEXT })
                                    .truncate()
                                    .flex_1(),
                            )
                            .when(rule.paused, |s| s.child(ic("pause", 13., MUTED)))
                            .child(
                                label(count.to_string(), 12., if current { BLUE } else { MUTED })
                                    .flex_none(),
                            ),
                    )
                    .child(label(rule_summary(rule), 12., SUB).truncate())
                    .on_click(
                        cx.listener(move |app, _, _, cx| app.select_rule(n, Panel::Matches, cx)),
                    ),
            );
        }
        col()
            .w(px(if wide { 268. } else { 222. }))
            .h_full()
            .flex_none()
            .border_r_1()
            .border_color(rgb(LINE))
            .gap(px(10.))
            .p(px(14.))
            .child(
                row()
                    .id("rule-inbox")
                    .h(px(38.))
                    .rounded(px(8.))
                    .px(px(11.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .flex_none()
                    .when(inbox, |s| s.bg(rgb(SEL)))
                    .when(!inbox, |s| s.hover(|s| s.bg(rgb(HOVER))))
                    .child(ic("icons/inbox.svg", 17., if inbox { BLUE } else { SUB }))
                    .child(bold("匹配提醒", 13., if inbox { BLUE } else { TEXT }))
                    .child(gap())
                    .when(unread > 0, |s| {
                        s.child(pill(unread.to_string(), BLUE, WHITE))
                    })
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.select_rule(app.rules.selected, Panel::Inbox, cx)
                    })),
            )
            .child(line())
            .child(
                row()
                    .px(px(10.))
                    .pt(px(4.))
                    .child(bold("我的心愿", 12., MUTED))
                    .child(gap())
                    .child(label(self.rules.book.rules.len().to_string(), 12., MUTED)),
            )
            .child(list)
            .child(
                label("仅在同步发现新资源时提醒", 12., MUTED)
                    .px(px(9.))
                    .flex_none(),
            )
    }

    fn rule_progress(&self, progress: &Progress, cx: &mut Context<Self>) -> Div {
        let idx = self.rules.selected;
        let mut tabs = row().gap(px(4.));
        for (n, (panel, text)) in [
            (Panel::Matches, "全部匹配".to_owned()),
            (Panel::Next, format!("下一集 E{:02}", progress.next)),
            (Panel::Missing, format!("待补齐 {}", progress.missing.len())),
        ]
        .into_iter()
        .enumerate()
        {
            let on = self.rules.panel == panel;
            tabs = tabs.child(
                row()
                    .id(("episode", n))
                    .h(px(27.))
                    .rounded(px(6.))
                    .px(px(9.))
                    .cursor_pointer()
                    .bg(rgb(if on { SEL } else { SIDE }))
                    .hover(|s| s.bg(rgb(0xdfeeff)))
                    .child(label(text, 12., if on { BLUE } else { SUB }))
                    .on_click(cx.listener(move |app, _, _, cx| app.select_rule(idx, panel, cx))),
            );
        }
        let status = if !progress.absent.is_empty() {
            format!("暂无匹配 {}", episode_list(&progress.absent))
        } else if !progress.missing.is_empty() {
            format!("尚未发送 {}", episode_list(&progress.missing))
        } else {
            "暂无待补齐的集数".to_string()
        };
        col().gap(px(8.)).child(tabs).child(
            row()
                .gap(px(6.))
                .child(ic("film", 14., MUTED))
                .child(
                    label(
                        format!("已看 {} 集  ·  {status}", progress.next - 1),
                        12.,
                        SUB,
                    )
                    .truncate(),
                )
                .child(gap())
                .when(progress.next <= 9999, |s| {
                    s.child(
                        label(format!("标记已看至 E{:02}", progress.next), 12., BLUE)
                            .id("episode-advance")
                            .cursor_pointer()
                            .flex_none()
                            .on_click(cx.listener(move |app, _, _, cx| {
                                let mut book = app.rules.book.clone();
                                book.rules[idx].watched += 1;
                                if app.rules.commit(book).is_err() {
                                    app.flash("未能保存观看进度", true)
                                } else {
                                    app.check_rules(cx);
                                }
                                cx.notify()
                            })),
                    )
                }),
        )
    }

    fn rule_result(&self, entry: &ResultRow, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let i = &entry.item;
        let id = i.id.clone();
        let name = if i.meta.original.is_empty() {
            &i.release
        } else {
            &i.meta.original
        };
        let detail = format!("{}  ·  {}  ·  {}", i.source, size_text(i.size), name);
        let sent = self.library.sent.contains_key(&id);
        row()
            .id(("rule-result", n))
            .w_full()
            .h(px(72.))
            .px(px(20.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(LINE))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .when(entry.unread, |s| s.child(dot(BLUE)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(6.))
                            .when_some(entry.episodes, |s, e| s.child(pill(e.label(), SEL, BLUE)))
                            .child(bold(i.title.clone(), 14., TEXT).truncate())
                            .when(!i.quality().is_empty(), |s| {
                                s.child(pill(i.quality(), SIDE, SUB))
                            })
                            .when_some(i.free_label(), |s, l| s.child(pill(l, 0xe6f8f0, GREEN)))
                            .when(entry.preferred, |s| s.child(pill("优先", SEL, BLUE)))
                            .when(sent, |s| s.child(ic("icons/circle-check.svg", 15., GREEN))),
                    )
                    .child(label(detail, 12., SUB).truncate()),
            )
            .child(label(time_text(entry.time), 12., MUTED).flex_none())
            .child(ic("icons/chevron-right.svg", 15., MUTED))
            .on_click(cx.listener(move |app, _, w, cx| {
                app.mark_rule_read(Some(&id), cx);
                app.reveal_item(&id, w, cx)
            }))
    }

    fn inbox_rows(&self) -> Vec<ResultRow> {
        let items: HashMap<_, _> = self
            .items
            .iter()
            .filter(|i| i.kind != ADULT)
            .map(|i| (i.id.as_str(), i))
            .collect();
        self.rules
            .book
            .inbox
            .iter()
            .filter_map(|m| {
                let item = items.get(m.id.as_str())?;
                Some(ResultRow {
                    item: Arc::clone(item),
                    preferred: false,
                    episodes: None,
                    time: m.time,
                    unread: !m.read,
                })
            })
            .collect()
    }

    pub fn rules_page(&mut self, width: f32, cx: &mut Context<Self>) -> Div {
        if self.rules.locked {
            return empty(
                "icons/triangle-alert.svg",
                "无法读取心愿单",
                "请检查 rules.json 后重启。为了保留原文件，已暂停写入。",
            );
        }
        let page = row()
            .flex_1()
            .min_h_0()
            .child(self.rule_list(width >= 1150., cx));
        let mut main = col().flex_1().h_full().min_w_0();
        let mut header = col().gap(px(12.)).px(px(20.)).py(px(16.)).flex_none();
        let idx = self.rules.selected;
        let panel = self.rules.panel;
        let mut rows: Vec<ResultRow>;
        if panel == Panel::Inbox {
            let count = self.rules.unread();
            header = header.child(
                row()
                    .gap(px(9.))
                    .child(bold("匹配提醒", 18., TEXT))
                    .child(pill(format!("{count} 未读"), SEL, BLUE))
                    .child(gap())
                    .when(count > 0, |s| {
                        s.child(
                            action("inbox-read", "icons/check.svg", "全部已读", false).on_click(
                                cx.listener(|app, _, _, cx| app.mark_rule_read(None, cx)),
                            ),
                        )
                    }),
            );
            rows = self.inbox_rows();
        } else if let Some(rule) = self.rules.book.rules.get(idx) {
            let hits = self.rules.hits.get(idx).map_or(&[][..], Vec::as_slice);
            header = header
                .child(
                    row()
                        .gap(px(8.))
                        .child(bold(rule.query.clone(), 18., TEXT).truncate().flex_1())
                        .child(
                            action(
                                "rule-pause",
                                if rule.paused { "play" } else { "pause" },
                                if rule.paused {
                                    "恢复提醒"
                                } else {
                                    "暂停提醒"
                                },
                                false,
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    let mut book = app.rules.book.clone();
                                    book.rules[idx].paused = !book.rules[idx].paused;
                                    if app.rules.commit(book).is_err() {
                                        app.flash("未能保存提醒设置", true)
                                    } else {
                                        app.check_rules(cx);
                                    }
                                    cx.notify()
                                },
                            )),
                        )
                        .child(
                            action("rule-edit", "icons/settings-2.svg", "编辑", false).on_click(
                                cx.listener(move |app, _, w, cx| {
                                    app.open_rule(Some(idx), None, w, cx)
                                }),
                            ),
                        ),
                )
                .child(label(rule_summary(rule), 13., SUB).truncate());
            let progress = rule
                .season
                .map(|_| Progress::new(rule.watched, hits, &self.library.sent));
            if let Some(p) = &progress {
                header = header.child(self.rule_progress(p, cx));
            }
            let visible = |hit: &&Hit| match (panel, &progress, hit.episodes) {
                (Panel::Next, Some(p), Some(e)) => e.contains(p.next),
                (Panel::Missing, Some(p), Some(e)) => p.missing.iter().any(|&n| e.contains(n)),
                _ => true,
            };
            rows = hits
                .iter()
                .filter(visible)
                .map(|h| ResultRow {
                    item: h.item.clone(),
                    episodes: h.episodes,
                    preferred: h.preferred,
                    time: h.item.time,
                    unread: false,
                })
                .collect();
        } else {
            let mut intro = col()
                .size_full()
                .justify_center()
                .items_center()
                .gap(px(13.))
                .child(
                    row()
                        .size(px(58.))
                        .rounded(px(17.))
                        .bg(rgb(SEL))
                        .justify_center()
                        .child(ic("icons/heart.svg", 25., BLUE)),
                )
                .child(bold("想看什么？先记在心愿单里", 18., TEXT))
                .child(label(
                    "保存片名或关键词，预览本地匹配，追踪下一集。",
                    13.,
                    SUB,
                ))
                .child(
                    action("create-wish", "icons/plus.svg", "新建心愿", true)
                        .on_click(cx.listener(|app, _, w, cx| app.open_rule(None, None, w, cx))),
                );
            if let Some(seed) = self.items.iter().find(|i| i.kind != ADULT) {
                let seed = seed.clone();
                intro = intro.child(
                    label(format!("试试「{}」", seed.title), 13., BLUE)
                        .truncate()
                        .max_w(px(335.))
                        .id("rule-example")
                        .cursor_pointer()
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.open_rule(None, Some(&seed), w, cx)
                        })),
                );
            }
            return page.child(intro);
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        rows.retain(|r| r.matches(&query));
        let total = rows.len();
        let ordering = if panel == Panel::Inbox {
            "提醒时间"
        } else {
            "发布时间"
        };
        main = main.child(header).child(
            row()
                .flex_none()
                .h(px(32.))
                .px(px(20.))
                .bg(rgb(SIDE))
                .child(label(format!("共 {total} 条"), 12., SUB))
                .child(gap())
                .child(label(ordering, 12., SUB)),
        );
        if rows.is_empty() {
            let (title, hint) = if !query.is_empty() {
                ("没有搜索结果", "试试其他关键词或清空搜索。")
            } else {
                match panel {
                    Panel::Inbox => (
                        "暂无提醒",
                        "首次同步只建立本地历史。后续匹配的新资源会出现在这里。",
                    ),
                    Panel::Next => (
                        "暂未找到下一集",
                        "新资源入库时会再次匹配，也可以编辑心愿放宽条件。",
                    ),
                    Panel::Missing => (
                        "暂无可补齐的资源",
                        "按已看进度与发送记录，列出本季尚未发送的集数。",
                    ),
                    _ => ("暂无匹配", "可以放宽筛选条件，或等待下次订阅同步。"),
                }
            };
            main = main.child(empty("icons/inbox.svg", title, hint));
        } else {
            main = main.child(
                uniform_list(
                    "rule-matches",
                    total,
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range.map(|n| app.rule_result(&rows[n], n, cx)).collect()
                    }),
                )
                .track_scroll(self.scroll.clone())
                .flex_1()
                .w_full(),
            );
        }
        page.child(main)
    }
}
