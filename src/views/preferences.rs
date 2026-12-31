use super::*;
use crate::preferences::{Appearance, Preferences};

fn group(name: &'static str, icon: &'static str) -> Div {
    col()
        .flex_none()
        .w_full()
        .gap(px(14.))
        .p(px(20.))
        .rounded(px(14.))
        .border_1()
        .border_color(rgb(LINE))
        .bg(rgb(WHITE))
        .child(
            row()
                .gap(px(8.))
                .child(ic(icon, 18., BLUE))
                .child(bold(name, 16., TEXT)),
        )
}
fn setting(title: &'static str, caption: impl Into<SharedString>) -> Div {
    row().gap(px(16.)).flex_none().child(
        col()
            .min_w_0()
            .flex_1()
            .gap(px(4.))
            .child(bold(title, 14., TEXT))
            .child(label(caption, 12., SUB).line_height(px(18.)).line_clamp(2)),
    )
}
fn choice<T: Copy + PartialEq + 'static>(
    name: &'static str,
    options: &[(T, &'static str)],
    value: T,
    apply: fn(&mut Preferences, T),
    cx: &mut Context<Desk>,
) -> Div {
    let mut buttons = row()
        .flex_none()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(9.))
        .bg(rgb(SIDE));
    for (n, &(v, label_text)) in options.iter().enumerate() {
        buttons =
            buttons.child(
                row()
                    .id((name, n))
                    .h(px(28.))
                    .cursor_pointer()
                    .px(px(11.))
                    .rounded(px(7.))
                    .when(v == value, |s| s.bg(rgb(WHITE)).shadow_sm())
                    .when(v != value, |s| s.hover(|s| s.bg(rgb(SEL))))
                    .child(bold(label_text, 12., if v == value { BLUE } else { SUB }))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.preference(|prefs| apply(prefs, v), w, cx)
                    })),
            );
    }
    buttons
}
fn switch(
    name: &'static str,
    caption: &'static str,
    value: bool,
    toggle: fn(&mut Preferences),
    cx: &mut Context<Desk>,
) -> Div {
    setting(name, caption).child(
        row()
            .id(name)
            .w(px(38.))
            .h(px(22.))
            .p(px(3.))
            .flex_none()
            .rounded_full()
            .cursor_pointer()
            .bg(rgb(if value { BLUE } else { 0xa7b4c8 }))
            .when(value, |s| s.justify_end())
            .child(div().size(px(16.)).rounded_full().bg(gpui::rgb(WHITE)))
            .on_click(cx.listener(move |app, _, w, cx| app.preference(toggle, w, cx))),
    )
}
impl Desk {
    pub(super) fn media_controls(&self, cx: &mut Context<Self>) -> Div {
        let config = &self.settings.media;
        let location = config
            .folder
            .as_ref()
            .map(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| {
                if config.is_empty() {
                    "未连接".into()
                } else {
                    "Jellyfin".into()
                }
            });
        let caption = if self.media.busy {
            "正在同步媒体库…".into()
        } else if let Some(e) = &self.media.error {
            e.clone()
        } else if config.is_empty() {
            "选择本机可访问的影视目录或 Jellyfin 服务器。仅在本机比对订阅和片库。".into()
        } else {
            format!(
                "{location}  ·  已索引 {} 项，切换来源将替换现有索引。",
                self.media.count
            )
        };
        group("媒体库", "film")
            .child(label(caption, 13., SUB).line_height(px(19.)))
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(
                        action("jellyfin", "server", "连接 Jellyfin", true)
                            .on_click(cx.listener(|app, _, w, cx| app.open(Form::Media, w, cx))),
                    )
                    .child(
                        action("media-path", "icons/folder.svg", "选择媒体目录", false)
                            .on_click(cx.listener(|app, _, w, cx| app.pick_folder(w, cx))),
                    )
                    .when(!config.is_empty(), |s| {
                        s.child(
                            action("rescan", "refresh", "同步", false)
                                .on_click(cx.listener(|app, _, _, cx| app.refresh_media(cx))),
                        )
                        .child(
                            action("media-off", "", "断开", false)
                                .on_click(cx.listener(|app, _, _, cx| app.disconnect_media(cx))),
                        )
                    }),
            )
    }
    pub(super) fn preferences(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.library.prefs;
        let general = group("外观与浏览", "icons/palette.svg")
            .child(setting("主题", "可随系统切换浅色与深色。").child(choice(
                "theme",
                &[
                    (Appearance::System, "跟随系统"),
                    (Appearance::Light, "浅色"),
                    (Appearance::Dark, "深色"),
                ],
                p.appearance,
                |p, v| p.appearance = v,
                cx,
            )))
            .child(switch(
                "紧凑海报墙",
                "缩小卡片，单行展示更多资源。",
                p.compact,
                |p| p.compact = !p.compact,
                cx,
            ))
            .child(switch(
                "聚合同片版本",
                "按影片标识、年份和季集归组。可在详情里展开比较。",
                p.group,
                |p| p.group = !p.group,
                cx,
            ))
            .child(
                setting("偏好画质", "用于首页推荐与同片版本排序。").child(choice(
                    "quality",
                    &[(0, "最高画质"), (1, "4K"), (2, "1080p")],
                    p.quality,
                    |p, v| p.quality = v,
                    cx,
                )),
            )
            .child(
                setting("优先体积", "在预算内且有做种的版本优先显示。").child(choice(
                    "budget",
                    &[
                        (0, "不限"),
                        (10, "10 GB"),
                        (30, "30 GB"),
                        (60, "60 GB"),
                        (100, "100 GB"),
                    ],
                    p.limit_gb,
                    |p, v| p.limit_gb = v,
                    cx,
                )),
            );
        let desktop = group("桌面与通知", "icons/bell.svg")
            .child(switch(
                "关闭窗口后继续运行",
                if self.desktop.tray.is_none() {
                    "系统托盘不可用，关闭窗口仍会退出。"
                } else {
                    "从菜单栏或系统托盘重新打开窗口。退出程序后停止同步。"
                },
                p.resident,
                |p| p.resident = !p.resident,
                cx,
            ))
            .child(switch(
                "隐藏窗口时重新锁定",
                "关闭到托盘时隐藏界面，并重新锁定 18+ 分类。",
                p.lock_on_hide,
                |p| p.lock_on_hide = !p.lock_on_hide,
                cx,
            ))
            .child(switch(
                "桌面通知",
                "心愿命中、下载完成时提醒，消息不含资源名称。",
                p.notifications,
                |p| p.notifications = !p.notifications,
                cx,
            ));
        let devices = group("订阅与下载器", "server")
            .child(
                setting(
                    "管理订阅",
                    format!(
                        "已配置 {} 个订阅，点侧栏订阅旁的「…」修改周期和图片加载。",
                        self.settings.feeds.len()
                    ),
                )
                .child(
                    action("feed-new", "rss", "添加订阅", false)
                        .on_click(cx.listener(|app, _, w, cx| app.open(Form::Feed(None), w, cx))),
                ),
            )
            .child(
                setting(
                    "qBittorrent",
                    format!(
                        "已配置 {} 台设备，可按资源分类指定下载器。",
                        self.settings.devices().count()
                    ),
                )
                .child(
                    action("open-qb", "server", "下载器设置", false)
                        .on_click(cx.listener(|app, _, w, cx| app.open(Form::Qb, w, cx))),
                ),
            );
        let privacy = group("隐私与数据", "lock")
            .child(switch(
                "记录浏览历史",
                "只保存最近 200 条普通资源的标识，用于继续浏览和本机推荐。",
                p.history,
                |p| p.history = !p.history,
                cx,
            ))
            .child(
                setting(
                    "本机浏览记录",
                    format!(
                        "已记录 {} 条。清空后保留所有收藏。",
                        self.library.browsed.len()
                    ),
                )
                .child(
                    action("clear-history", "", "清空记录", false)
                        .on_click(cx.listener(|app, _, _, cx| app.clear_history(cx))),
                ),
            )
            .child(
                setting(
                    "访问密码",
                    "进入 18+ 分类时验证。使用隐私快捷键可立即锁定。",
                )
                .child(
                    action(
                        "change-lock",
                        "lock",
                        if self.adult == AdultAccess::Setup {
                            "设置密码"
                        } else {
                            "修改密码"
                        },
                        false,
                    )
                    .on_click(cx.listener(|app, _, w, cx| app.open(Form::Password, w, cx))),
                ),
            )
            .child(line())
            .child(
                setting(
                    "加密备份",
                    "包含本地归档、图片、订阅、规则、偏好和系统凭据中的连接信息。",
                )
                .child(
                    action("export", "download", "导出", true).on_click(
                        cx.listener(|app, _, w, cx| app.open(Form::Backup(false), w, cx)),
                    ),
                )
                .child(
                    action("restore", "", "恢复", false)
                        .on_click(cx.listener(|app, _, w, cx| app.open(Form::Backup(true), w, cx))),
                ),
            )
            .when_some(self.desktop.backup_message.clone(), |s, t| {
                s.child(label(t, 13., GREEN).line_height(px(19.)))
            });
        let about = group("关于汐港", "icons/info.svg")
            .child(switch(
                "启动时检查更新",
                "连接 GitHub 检查正式版。下载与安装由你确认。",
                p.updates,
                |p| p.updates = !p.updates,
                cx,
            ))
            .child(
                setting(
                    "Tideport",
                    format!(
                        "v{}   ·   {}",
                        env!("CARGO_PKG_VERSION"),
                        self.desktop
                            .update_status
                            .as_deref()
                            .unwrap_or("MIT License")
                    ),
                )
                .child(
                    action(
                        "check-update",
                        "refresh",
                        if self.desktop.checking {
                            "正在检查…"
                        } else {
                            "检查更新"
                        },
                        false,
                    )
                    .on_click(cx.listener(|app, _, _, cx| app.check_updates(cx))),
                ),
            )
            .when_some(self.desktop.update.as_ref(), |s, update| {
                let url = update.url.clone();
                s.child(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(
                            action("release", "icons/github.svg", "查看发行说明", false)
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        )
                        .when_some(update.download_url.clone(), |s, url| {
                            s.child(
                                action("zip", "download", "下载新版", true)
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                        })
                        .when_some(update.checksums_url.clone(), |s, url| {
                            s.child(
                                action("sha", "", "校验文件", false)
                                    .on_click(move |_, _, cx| cx.open_url(&url)),
                            )
                        }),
                )
                .when_some(update.sha256.clone(), |s, digest| {
                    s.child(label(format!("SHA-256  {digest}"), 12., SUB))
                })
            });
        col().flex_1().min_h_0().child(
            col()
                .id("preferences-page")
                .overflow_y_scroll()
                .size_full()
                .items_center()
                .p(px(24.))
                .bg(rgb(SIDE))
                .child(
                    col()
                        .flex_none()
                        .w_full()
                        .max_w(px(880.))
                        .gap(px(16.))
                        .child(general)
                        .child(desktop)
                        .child(devices)
                        .child(self.media_controls(cx))
                        .child(privacy)
                        .child(about),
                ),
        )
    }
    pub(super) fn clear_history(&mut self, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let old = std::mem::take(&mut self.library.browsed);
        if self.library.save().is_err() {
            self.library.browsed = old;
            self.flash("无法清空浏览历史", true);
        } else {
            self.recommend();
            self.rebuild(cx);
        }
        cx.notify()
    }
}
