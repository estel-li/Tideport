use super::*;

impl Desk {
    pub(super) fn matching_tasks(&self, cx: &App) -> Vec<usize> {
        let q = self.search.read(cx).value().to_lowercase();
        self.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                self.task_filter.includes(t)
                    && (q.is_empty()
                        || format!("{} {} {}", t.name, t.category, t.save_path)
                            .to_lowercase()
                            .contains(q.trim()))
            })
            .map(|(n, _)| n)
            .collect()
    }
    fn task_row(&self, n: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.tasks[n];
        let color = if t.stopped() {
            MUTED
        } else if t.status() == "异常" {
            RED
        } else if t.progress >= 1. {
            GREEN
        } else {
            BLUE
        };
        let hash = t.hash.clone();
        let t2 = t.clone();
        let path = if t.category.is_empty() {
            t.save_path.clone()
        } else {
            format!("{}  ·  {}", t.category, t.save_path)
        };
        row()
            .id(("task", n))
            .w_full()
            .h(px(94.))
            .gap(px(20.))
            .px(px(23.))
            .border_b_1()
            .border_color(rgb(LINE))
            .when(t.hash == self.active_task, |s| s.bg(rgb(SEL)))
            .hover(|s| s.bg(rgb(HOVER)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(bold(t.name.clone(), 14., TEXT).truncate())
                            .child(gap())
                            .child(label(size_text(t.size), 12., SUB).flex_none()),
                    )
                    .child(
                        div().w_full().h(px(4.)).rounded_full().bg(rgb(LINE)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .bg(rgb(color))
                                .w(relative(t.progress.clamp(0., 1.) as f32)),
                        ),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .child(bold(format!("{:.1}%", t.progress * 100.), 12., color))
                            .child(label(path, 12., SUB).truncate()),
                    ),
            )
            .child(
                col()
                    .w(px(117.))
                    .gap(px(6.))
                    .child(label(format!("↓  {}/s", bytes(t.dlspeed)), 13., BLUE))
                    .child(label(format!("↑  {}/s", bytes(t.upspeed)), 13., GREEN)),
            )
            .child(bold(t.status(), 13., color).w(px(76.)))
            .child(
                action(
                    ("switch", n),
                    if t.stopped() { "play" } else { "pause" },
                    if t.stopped() { "继续" } else { "暂停" },
                    false,
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    app.change(t2.clone(), cx)
                })),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.active_task = hash.clone();
                cx.notify()
            }))
    }
    pub(super) fn downloads(&self, cx: &mut Context<Self>) -> Div {
        let Some(qb) = &self.qb else {
            return empty(
                "server",
                if self.polling {
                    "正在连接 NAS…"
                } else {
                    "连接 NAS 上的 qBittorrent"
                },
                self.status
                    .as_deref()
                    .unwrap_or("启用 qBittorrent 的 WebUI 后，使用局域网地址登录。"),
            )
            .child(
                action("connect", "server", "配置下载器", true)
                    .mt(px(8.))
                    .on_click(cx.listener(|app, _, w, cx| app.open(Form::Qb, w, cx))),
            );
        };
        let tasks = self.matching_tasks(cx);
        let count = tasks.len();
        let mut ui = col()
            .flex_1()
            .min_h_0()
            .child(self.filters(cx))
            .child(line());
        if tasks.is_empty() {
            ui = ui.child(empty(
                "download",
                if self.task_filter == TaskFilter::Running
                    && self.search.read(cx).value().is_empty()
                {
                    "当前没有运行中的任务"
                } else {
                    "没有符合条件的任务"
                },
                if self.task_filter == TaskFilter::Running {
                    "切换到「全部」可查看排队、暂停和等待传输的任务。"
                } else {
                    "可以从资源详情发送下载，或从本机添加 .torrent 种子文件。"
                },
            ));
        } else {
            ui = ui.child(
                uniform_list(
                    "torrents",
                    count,
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| app.task_row(tasks[i], cx)).collect()
                    }),
                )
                .track_scroll(self.scroll.clone())
                .w_full()
                .min_h_0()
                .flex_1(),
            )
        }
        ui.child(
            row()
                .h(px(36.))
                .px(px(22.))
                .border_t_1()
                .border_color(rgb(LINE))
                .gap(px(8.))
                .child(dot(GREEN))
                .child(label(
                    format!("qBittorrent {}   ·   {} 个任务", qb.version, count),
                    12.,
                    SUB,
                ))
                .child(gap())
                .child(label(
                    if self.busy {
                        "处理中…"
                    } else {
                        "每 6 秒同步"
                    },
                    12.,
                    MUTED,
                )),
        )
    }
}
