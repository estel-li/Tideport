use super::*;

impl Desk {
    pub(super) fn modal_view(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let (title, hint, labels, ok): (&str, String, &[&str], &str) = match form {
            Form::Adult if self.adult == AdultAccess::Setup => (
                "设置 18+ 访问密码",
                "密码仅在本机生效，长度和字符类型不限。以后每次启动汐港，首次进入此分类时需要验证。".into(),
                &["新密码", "确认密码"],
                "保存并进入",
            ),
            Form::Adult => (
                "解锁 18+",
                "输入访问密码。本次运行期间无需再次验证。".into(),
                &["密码"],
                "解锁",
            ),
            Form::Qb => (
                "连接 qBittorrent",
                "填写 NAS 的 WebUI 地址。HTTP 仅用于可信局域网，建议优先使用 HTTPS。".into(),
                &[
                    "WebUI 地址",
                    "用户名",
                    if self.settings.qb.is_some() {
                        "密码 · 同一地址和用户留空沿用原密码"
                    } else {
                        "密码"
                    },
                ],
                "测试并保存",
            ),
            Form::Feed(idx) => (
                if idx.is_some() {
                    "编辑订阅"
                } else {
                    "添加 RSS 订阅"
                },
                "应用启动时同步一次，定时刷新在应用运行期间生效。".into(),
                &["订阅名称", "RSS 地址"],
                "验证并保存",
            ),
            Form::Send(item) => (
                "发送到 NAS",
                item.title.clone(),
                &["保存路径 · 使用 qB 可见的目录", "qB 分类（可选）", "标签"],
                "确认发送",
            ),
            Form::Local(path) => (
                "添加本地种子",
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                &["保存路径 · 使用 qB 可见的目录", "qB 分类（可选）", "标签"],
                "确认发送",
            ),
            Form::Forget(Some(i)) => (
                "移除订阅",
                format!(
                    "移除「{}」后停止同步，保留本地归档、收藏和 NAS 任务。重新添加相同地址可恢复历史。",
                    self.settings.feeds[*i].label
                ),
                &[],
                "确认移除",
            ),
            Form::Forget(None) => (
                "断开下载器",
                "将从本机移除 qB 登录信息。NAS 上的下载和做种将继续运行。".into(),
                &[],
                "确认断开",
            ),
        };
        let mut card = col()
            .w(px(452.))
            .bg(rgb(WHITE))
            .rounded(px(17.))
            .shadow_xl()
            .p(px(26.))
            .gap(px(17.))
            .child(
                col()
                    .gap(px(8.))
                    .child(
                        row()
                            .gap(px(8.))
                            .when(matches!(form, Form::Adult), |v| {
                                v.child(ic("lock", 20., BLUE))
                            })
                            .child(bold(title.to_owned(), 20., TEXT)),
                    )
                    .child(label(hint, 13., SUB).line_height(px(20.)).line_clamp(3)),
            );
        for (idx, &name) in labels.iter().enumerate() {
            let input = Input::new(&self.fields[idx])
                .tab_index(idx as isize + 1)
                .disabled(self.busy)
                .h(px(36.));
            let reveal =
                matches!(form, Form::Qb) && idx == 2 || matches!(form, Form::Feed(_)) && idx == 1;
            card = card.child(
                col()
                    .gap(px(7.))
                    .child(bold(name.to_string(), 13., SUB))
                    .child(if reveal { input.mask_toggle() } else { input }),
            )
        }
        if let Form::Send(item) = form {
            card = card.child(
                label(
                    format!(
                        "成功新增任务后，记住「{}」的保存路径。清空路径可恢复 qB 默认目录。",
                        item.kind
                    ),
                    12.,
                    SUB,
                )
                .line_height(px(18.)),
            );
        } else if matches!(form, Form::Local(_)) {
            card = card.child(
                label(
                    "填写 qB 分类后可按分类记住路径，清空路径可恢复默认目录。",
                    12.,
                    SUB,
                )
                .line_height(px(18.)),
            );
        }
        if let Form::Feed(idx) = form {
            let mut intervals = row().gap(px(5.));
            for minutes in crate::schedule::CHOICES {
                let selected = self.draft_minutes == minutes;
                intervals = intervals.child(
                    row()
                        .id(("interval", minutes as usize))
                        .h(px(31.))
                        .flex_1()
                        .justify_center()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .bg(rgb(if selected { SEL } else { SIDE }))
                        .hover(|v| v.bg(rgb(0xdfeeff)))
                        .child(label(
                            crate::schedule::interval(minutes),
                            12.,
                            if selected { BLUE } else { SUB },
                        ))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.draft_minutes = minutes;
                            cx.notify()
                        })),
                );
            }
            let header = row()
                .child(bold("定时刷新", 13., SUB))
                .child(gap())
                .when_some(
                    idx.and_then(|n| self.settings.feeds.get(n))
                        .and_then(|f| self.schedule.state(&f.label))
                        .and_then(|s| s.last),
                    |v, last| {
                        v.child(label(
                            format!("上次同步  {}", crate::schedule::clock(last)),
                            12.,
                            MUTED,
                        ))
                    },
                );
            card = card
                .child(col().gap(px(8.)).child(header).child(intervals))
                .child(
                    row()
                        .id("toggle-art")
                        .cursor_pointer()
                        .gap(px(9.))
                        .child(
                            row()
                                .size(px(16.))
                                .rounded(px(4.))
                                .border_1()
                                .justify_center()
                                .border_color(rgb(if self.draft_no_art { MUTED } else { BLUE }))
                                .when(!self.draft_no_art, |v| {
                                    v.bg(rgb(BLUE)).child(ic("icons/check.svg", 13., WHITE))
                                }),
                        )
                        .child(label("下载并保存订阅海报", 13., TEXT))
                        .child(label("仅请求可信图床", 12., MUTED))
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.draft_no_art = !app.draft_no_art;
                            cx.notify()
                        })),
                );
        }
        if matches!(form, Form::Qb | Form::Feed(_)) {
            card = card.child(row().gap(px(6.)).child(ic("lock", 14., MUTED)).child(label(
                if cfg!(windows) {
                    "连接信息由 Windows 当前用户加密保护"
                } else {
                    "连接信息保存在本机 macOS 钥匙串"
                },
                12.,
                MUTED,
            )))
        }
        if let Some(e) = &self.error {
            card = card.child(label(e.clone(), 13., RED).line_clamp(2))
        }
        let mut footer = row().w_full().gap(px(10.));
        if !self.busy
            && (matches!(form, Form::Feed(Some(_)))
                || matches!(form, Form::Qb) && self.settings.qb.is_some())
        {
            let n = if let Form::Feed(n) = form { *n } else { None };
            footer = footer.child(
                label(
                    if n.is_some() {
                        "移除订阅"
                    } else {
                        "断开连接"
                    },
                    13.,
                    RED,
                )
                .id("forget")
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, w, cx| app.open(Form::Forget(n), w, cx))),
            )
        }
        card = card.child(
            footer
                .child(gap())
                .when(!self.busy, |v| {
                    v.child(action("cancel", "", "取消", false).on_click(cx.listener(
                        |app, _, w, cx| {
                            app.hide();
                            app.focus.focus(w);
                            cx.notify()
                        },
                    )))
                })
                .child(
                    action("submit", "", if self.busy { "处理中…" } else { ok }, true)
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
