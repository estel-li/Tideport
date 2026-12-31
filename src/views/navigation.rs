use super::*;

fn nav(
    label_text: String,
    name: &'static str,
    num: usize,
    selected: bool,
    key: usize,
) -> Stateful<Div> {
    let fg = if selected { BLUE } else { 0x435269 };
    row()
        .id(("nav", key))
        .w_full()
        .h(px(38.))
        .gap(px(11.))
        .px(px(12.))
        .rounded(px(8.))
        .cursor_pointer()
        .bg(rgb(if selected { 0xdfeeff } else { SIDE }))
        .hover(move |s| s.bg(rgb(if selected { 0xd8e9ff } else { 0xeaf0f7 })))
        .child(ic(name, 17., fg))
        .child(
            label(label_text, 14., fg)
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .truncate(),
        )
        .child(gap())
        .when(num > 0, |el| {
            el.child(label(
                num.to_string(),
                12.,
                if selected { BLUE } else { MUTED },
            ))
        })
}

impl Desk {
    pub(super) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let mut base = col()
            .w(px(204.))
            .h_full()
            .flex_none()
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .h(px(if cfg!(windows) { 18. } else { 50. }))
                    .flex_none()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                row()
                    .px(px(22.))
                    .pb(px(27.))
                    .gap(px(10.))
                    .child(
                        img(ImageSource::Resource(Resource::Embedded("mark.svg".into())))
                            .size(px(37.)),
                    )
                    .child(
                        col()
                            .child(bold("汐港", 19., TEXT))
                            .child(label("Tideport", 12., SUB).font_weight(FontWeight::MEDIUM)),
                    ),
            )
            .child(bold("资料库", 12., MUTED).px(px(24.)).pb(px(8.)));
        let mut group = col().gap(px(3.)).px(px(12.));
        for (idx, (title, icon, num, page)) in [
            (
                "全部资源",
                "collection",
                self.items.iter().filter(|i| i.kind != ADULT).count(),
                Page::All,
            ),
            (
                "我的收藏",
                "bookmark",
                self.library
                    .stars
                    .values()
                    .filter(|i| i.kind != ADULT && (self.demo() || !i.id.starts_with("demo-")))
                    .count(),
                Page::Stars,
            ),
            ("下载任务", "download", self.tasks.len(), Page::Tasks),
        ]
        .into_iter()
        .enumerate()
        {
            group = group.child(
                nav(title.into(), icon, num, page == self.page, idx)
                    .on_click(cx.listener(move |app, _, w, cx| app.navigate(page.clone(), w, cx))),
            );
        }
        base = base.child(group).child(
            row()
                .pl(px(24.))
                .pr(px(14.))
                .pt(px(23.))
                .pb(px(5.))
                .child(bold("订阅源", 12., MUTED))
                .child(gap())
                .child(
                    small("new-site", "icons/plus.svg", SUB)
                        .on_click(cx.listener(|app, _, w, cx| app.open(Form::Feed(None), w, cx))),
                ),
        );
        let mut feeds = col()
            .id("feeds")
            .px(px(12.))
            .gap(px(3.))
            .flex_1()
            .overflow_y_scroll();
        let sites: Vec<String> = if self.demo() {
            vec!["馒头".into()]
        } else {
            self.settings
                .feeds
                .iter()
                .map(|f| f.label.clone())
                .collect()
        };
        for (n, site) in sites.into_iter().enumerate() {
            let page = Page::Site(site.clone());
            let selected = self.page == page;
            let state = self.schedule.state(&site);
            let failed = state.is_some_and(|s| s.error.is_some());
            let info = match state {
                Some(s) if s.loading() => "正在同步…".into(),
                Some(s) if failed => s.next.map_or_else(
                    || "同步失败".into(),
                    |t| format!("{} 重试", crate::schedule::clock(t)),
                ),
                Some(s) => s.next.map_or_else(
                    || "手动刷新".into(),
                    |t| format!("{} 刷新", crate::schedule::clock(t)),
                ),
                None => String::new(),
            };
            let initial = if site.contains("馒头") {
                "M".to_string()
            } else {
                site.chars().take(1).collect::<String>().to_uppercase()
            };
            let badge = [0xe95756, 0x6676df, 0x1c9f81, 0xcf7d13][n % 4];
            feeds = feeds.child(
                row()
                    .id(("site", n))
                    .h(px(if self.demo() { 38. } else { 54. }))
                    .px(px(10.))
                    .gap(px(10.))
                    .flex_none()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(selected, |v| v.bg(rgb(0xdfeeff)))
                    .hover(|s| s.bg(rgb(0xe7edf5)))
                    .child(
                        row()
                            .justify_center()
                            .size(px(18.))
                            .flex_none()
                            .rounded(px(5.))
                            .bg(rgb(badge))
                            .child(bold(initial, 11., WHITE)),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                label(site, 14., if selected { BLUE } else { 0x435269 }).truncate(),
                            )
                            .when(!self.demo(), |c| {
                                c.child(label(info, 11., if failed { RED } else { MUTED }))
                            }),
                    )
                    .child(gap())
                    .when(failed, |s| s.child(dot(RED)))
                    .when(self.demo(), |s| s.child(label("示例", 11., MUTED)))
                    .when(!self.demo(), |s| {
                        s.child(small(("edit", n), "icons/ellipsis.svg", MUTED).on_click(
                            cx.listener(move |app, _, w, cx| {
                                cx.stop_propagation();
                                app.open(Form::Feed(Some(n)), w, cx)
                            }),
                        ))
                    })
                    .on_click(cx.listener(move |app, _, w, cx| app.navigate(page.clone(), w, cx))),
            );
        }
        let connected = self.qb.is_some();
        let qb_status = if connected {
            "已连接"
        } else if self.polling {
            "连接中"
        } else if self.status.is_some() {
            "连接失败"
        } else {
            "未连接"
        };
        let state = if connected {
            GREEN
        } else if self.status.is_some() {
            RED
        } else {
            0x9daabc
        };
        let running = self.tasks.iter().filter(|t| t.running()).count();
        let dl = self.tasks.iter().map(|t| t.dlspeed).sum();
        let ul = self.tasks.iter().map(|t| t.upspeed).sum();
        base.child(feeds).child(
            col()
                .px(px(14.))
                .pb(px(16.))
                .gap(px(11.))
                .when(!self.demo() && self.covers.total() > 0, |v| {
                    let covers = &self.covers;
                    let color = if covers.saved == covers.total() {
                        GREEN
                    } else if covers.archiving() {
                        BLUE
                    } else {
                        MUTED
                    };
                    v.child(
                        col()
                            .px(px(8.))
                            .py(px(4.))
                            .gap(px(7.))
                            .flex_none()
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(ic("icons/gallery-vertical-end.svg", 14., SUB))
                                    .child(label(
                                        if covers.archiving() {
                                            "保存海报"
                                        } else {
                                            "本地海报"
                                        },
                                        12.,
                                        SUB,
                                    ))
                                    .child(gap())
                                    .child(label(
                                        format!("{}/{}", covers.saved, covers.total()),
                                        11.,
                                        SUB,
                                    )),
                            )
                            .child(
                                div()
                                    .h(px(3.))
                                    .w_full()
                                    .rounded_full()
                                    .bg(rgb(0xdfe5ee))
                                    .child(
                                        div().h_full().rounded_full().bg(rgb(color)).w(relative(
                                            covers.saved as f32 / covers.total() as f32,
                                        )),
                                    ),
                            ),
                    )
                })
                .child(
                    col()
                        .id("qb-panel")
                        .gap(px(9.))
                        .rounded(px(11.))
                        .border_1()
                        .border_color(rgb(0xdfe5ed))
                        .bg(rgb(WHITE))
                        .p(px(13.))
                        .cursor_pointer()
                        .hover(|s| s.border_color(rgb(0xb2cbee)))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(ic("server", 17., SUB))
                                .child(bold("qBittorrent", 13., TEXT))
                                .child(gap())
                                .child(ic("icons/chevron-right.svg", 14., MUTED)),
                        )
                        .child(row().gap(px(7.)).child(dot(state)).child(label(
                            if connected {
                                format!("已连接 · {running} 项运行中")
                            } else {
                                qb_status.to_owned()
                            },
                            12.,
                            if connected { GREEN } else { SUB },
                        )))
                        .when(connected, |v| {
                            v.child(
                                col()
                                    .gap(px(4.))
                                    .child(label(format!("↓  {}/s", bytes(dl)), 12., BLUE))
                                    .child(label(format!("↑  {}/s", bytes(ul)), 12., GREEN)),
                            )
                        })
                        .on_click(cx.listener(|app, _, w, cx| app.show_running(w, cx))),
                )
                .child(
                    row()
                        .id("settings")
                        .px(px(9.))
                        .h(px(34.))
                        .gap(px(10.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xe7edf5)))
                        .child(ic("icons/settings.svg", 17., SUB))
                        .child(label("下载器设置", 13., SUB))
                        .child(gap())
                        .child(label(
                            if cfg!(windows) { "Ctrl ," } else { "⌘ ," },
                            12.,
                            MUTED,
                        ))
                        .on_click(cx.listener(|app, _, w, cx| app.open(Form::Qb, w, cx))),
                ),
        )
    }

    pub(super) fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let title = match &self.page {
            Page::All => "全部资源",
            Page::Stars => "我的收藏",
            Page::Tasks => "下载任务",
            Page::Site(n) => n,
        };
        let tasks = self.page == Page::Tasks;
        let busy = if tasks {
            self.polling
        } else {
            self.restoring || self.schedule.active()
        };
        row()
            .h(px(70.))
            .w_full()
            .px(px(24.))
            .gap(px(12.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(bold(title.to_owned(), 21., TEXT).truncate().max_w(px(200.)))
            .when(self.demo() && !tasks, |s| {
                s.child(pill("示例数据", 0xfff3d9, 0x9e6713))
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            .child(
                row()
                    .w(px(267.))
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(0xf8fafc))
                    .child(ic("icons/search.svg", 16., MUTED))
                    // Keep Tab and Shift+Tab inside the modal. A disabled Input is
                    // still a tab stop, so render the search field as text here.
                    .child(div().flex_1().min_w_0().child(if self.modal.is_some() {
                        let query = self.search.read(cx).value();
                        if query.is_empty() {
                            label(self.page.search_hint(), 14., MUTED)
                        } else {
                            label(query, 14., TEXT)
                        }
                        .truncate()
                        .into_any_element()
                    } else {
                        Input::new(&self.search)
                            .appearance(false)
                            .focus_bordered(false)
                            .cleanable(true)
                            .into_any_element()
                    }))
                    .when(self.search.read(cx).value().is_empty(), |s| {
                        s.child(
                            label(if cfg!(windows) { "Ctrl K" } else { "⌘ K" }, 11., MUTED)
                                .flex_none(),
                        )
                    }),
            )
            .child(
                small("refresh", "refresh", if busy { BLUE } else { SUB })
                    .on_click(cx.listener(|app, _, _, cx| app.refresh(cx))),
            )
            .child(
                action(
                    "add",
                    "icons/plus.svg",
                    if tasks {
                        "添加种子"
                    } else {
                        "添加订阅"
                    },
                    true,
                )
                .on_click(cx.listener(move |app, _, w, cx| {
                    if tasks {
                        app.pick(w, cx)
                    } else {
                        app.open(Form::Feed(None), w, cx)
                    }
                })),
            )
    }
}
