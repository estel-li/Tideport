use super::*;

fn idle_duration(seconds: i64) -> String {
    match seconds {
        ..60 => format!("{seconds} 秒"),
        60..3600 => format!("{} 分钟", seconds / 60),
        3600..86400 => format!("{}时{}分", seconds / 3600, seconds % 3600 / 60),
        _ => format!("{}天{}时", seconds / 86400, seconds % 86400 / 3600),
    }
}

fn speed_chart(label_text: &'static str, color: u32, samples: Vec<u64>) -> Div {
    let peak = samples.iter().copied().max().unwrap_or(0).max(1);
    let current = samples.last().copied().unwrap_or(0);
    let mut chart = row().items_end().gap(px(1.)).h(px(25.)).min_w_0();
    for idx in 0..50 {
        let v = (idx + samples.len())
            .checked_sub(50)
            .and_then(|i| samples.get(i))
            .copied();
        let height = v.map_or(1., |n| (24. * n as f32 / peak as f32).max(1.));
        chart = chart.child(
            div()
                .flex_1()
                .h(px(height))
                .rounded(px(1.))
                .bg(rgb(if v.is_some() { color } else { LINE })),
        );
    }
    col()
        .gap(px(6.))
        .flex_1()
        .min_w_0()
        .child(
            row()
                .gap(px(6.))
                .child(label(label_text, 12., SUB))
                .child(gap())
                .child(bold(format!("{}/s", bytes(current)), 13., color)),
        )
        .child(chart)
}

fn categories(tasks: &[Download]) -> Vec<(&str, usize, u64)> {
    let mut groups = std::collections::BTreeMap::new();
    for t in tasks {
        let (count, size) = groups.entry(t.category.as_str()).or_insert((0usize, 0u64));
        *count += 1;
        *size = size.saturating_add(t.size);
    }
    let mut all: Vec<_> = groups.into_iter().map(|(k, (n, s))| (k, n, s)).collect();
    all.sort_by_key(|&(_, _, s)| std::cmp::Reverse(s));
    all
}

impl Desk {
    pub(super) fn matching_tasks(&self, cx: &App) -> Vec<usize> {
        let q = self.search.read(cx).value().to_lowercase();
        self.tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                self.task_filter.includes(t)
                    && (q.is_empty()
                        || format!("{} {} {} {}", t.name, t.category, t.save_path, t.tags)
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
        } else if t.stalled() {
            0xb1750c
        } else if t.progress >= 1. {
            GREEN
        } else {
            BLUE
        };
        let idle = t.idle_seconds(Utc::now().timestamp());
        let status = if idle.is_some_and(|s| s >= Download::LONG_IDLE) {
            "长时间停滞"
        } else {
            t.status()
        };
        let hash = t.hash.clone();
        let t2 = t.clone();
        let path = [&t.category, &t.tags, &t.save_path]
            .into_iter()
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("  ·  ");
        let ratio = if t.ratio < 0. {
            "∞".to_owned()
        } else {
            format!("{:.2}", t.ratio)
        };
        let seeds = if t.num_complete < 0 {
            t.num_seeds.to_string()
        } else {
            format!("{}/{}", t.num_seeds, t.num_complete)
        };
        row()
            .id(("task", n))
            .w_full()
            .h(px(if self.library.prefs.compact { 80. } else { 96. }))
            .gap(px(14.))
            .px(px(23.))
            .border_b_1()
            .border_color(rgb(LINE))
            .when(t.hash == self.active_task, |s| s.bg(rgb(SEL)))
            .hover(|s| s.bg(rgb(HOVER)))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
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
                            .child(label(path, 12., SUB).truncate())
                            .child(gap())
                            .child(
                                label(
                                    format!(
                                        "种子 {seeds}   连接 {}   分享率 {ratio}",
                                        t.num_leechs
                                    ),
                                    11.,
                                    MUTED,
                                )
                                .flex_none(),
                            ),
                    ),
            )
            .child(
                col()
                    .w(px(117.))
                    .gap(px(6.))
                    .child(label(format!("↓  {}/s", bytes(t.dlspeed)), 13., BLUE))
                    .child(label(format!("↑  {}/s", bytes(t.upspeed)), 13., GREEN)),
            )
            .child(
                col()
                    .gap(px(4.))
                    .w(px(90.))
                    .child(bold(status, 13., color))
                    .when_some(idle.filter(|_| t.stalled()), |s, seconds| {
                        s.child(
                            label(format!("空闲 {}", idle_duration(seconds)), 11., MUTED)
                                .truncate(),
                        )
                    }),
            )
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
    fn monitor(&self, cx: &mut Context<Self>) -> Div {
        let down = speed_chart(
            "↓ 下载",
            BLUE,
            self.nas.speeds.iter().map(|(dl, _)| *dl).collect(),
        );
        let up = speed_chart(
            "↑ 上传",
            GREEN,
            self.nas.speeds.iter().map(|(_, ul)| *ul).collect(),
        );
        let free = self.nas.stats.free();
        let total = self
            .tasks
            .iter()
            .map(|t| t.size)
            .fold(0u64, u64::saturating_add);
        let seeding = self
            .tasks
            .iter()
            .filter(|t| TaskFilter::Seeding.includes(t))
            .count();
        let ratio = self
            .nas
            .stats
            .global_ratio
            .clone()
            .unwrap_or_else(|| "—".into());
        let stalled = self.tasks.iter().filter(|t| t.stalled()).count();
        let storage = col()
            .gap(px(8.))
            .min_w_0()
            .flex_1()
            .child(
                row()
                    .child(label("默认盘可用", 12., SUB))
                    .child(gap())
                    .child(bold(free.map_or_else(|| "未知".into(), bytes), 13., TEXT)),
            )
            .child(
                row()
                    .id("sizes")
                    .cursor_pointer()
                    .gap(px(6.))
                    .child(label("分类总量", 12., BLUE))
                    .child(ic("icons/chevron-right.svg", 13., BLUE))
                    .child(gap())
                    .child(bold(bytes(total), 13., TEXT))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.nas.categories_open = !app.nas.categories_open;
                        cx.notify();
                    })),
            );
        let seeds = col()
            .gap(px(8.))
            .min_w_0()
            .flex_1()
            .child(
                row()
                    .child(label("做种任务", 12., SUB))
                    .child(gap())
                    .child(bold(format!("{seeding} 项"), 13., TEXT)),
            )
            .child(
                row()
                    .child(label("总分享率", 12., SUB))
                    .child(gap())
                    .child(bold(ratio, 13., TEXT)),
            );
        let metrics = row()
            .gap(px(26.))
            .p(px(14.))
            .rounded(px(10.))
            .bg(rgb(SIDE))
            .child(down)
            .child(up)
            .child(storage)
            .child(seeds);
        let mut panel = col().gap(px(9.)).flex_none().px(px(22.)).child(metrics);
        if self.nas.categories_open {
            let mut groups = row().flex_wrap().gap(px(7.)).flex_none();
            for (key, n, size) in categories(&self.tasks) {
                let name = if key.is_empty() { "未分类" } else { key };
                groups = groups.child(
                    pill(format!("{name}  ·  {n} 项  ·  {}", bytes(size)), SEL, BLUE)
                        .max_w(px(360.))
                        .truncate(),
                );
            }
            panel = panel.child(
                col()
                    .id("category-sizes")
                    .max_h(px(84.))
                    .overflow_y_scroll()
                    .child(groups),
            );
        }
        if stalled > 0 {
            let now = Utc::now().timestamp();
            let long: Vec<_> = self
                .tasks
                .iter()
                .filter_map(|t| t.idle_seconds(now))
                .filter(|s| *s >= Download::LONG_IDLE)
                .collect();
            let message = long.iter().max().map_or_else(
                || format!("{stalled} 项下载等待连接，检查种子和站点状态"),
                |&max| {
                    format!(
                        "{stalled} 项下载停滞，{} 项已空闲至少 30 分钟，最长 {}",
                        long.len(),
                        idle_duration(max)
                    )
                },
            );
            panel = panel.child(
                row()
                    .id("stalled")
                    .gap(px(7.))
                    .cursor_pointer()
                    .child(dot(0xb1750c))
                    .child(label(message, 12., SUB))
                    .child(bold("查看任务", 12., BLUE))
                    .on_click(cx.listener(|app, _, w, cx| {
                        app.navigate(Page::Tasks, w, cx);
                        app.task_filter = TaskFilter::Stalled;
                        cx.notify();
                    })),
            );
        }
        panel
    }
    pub(super) fn downloads(&self, cx: &mut Context<Self>) -> Div {
        let mut base = col().flex_1().min_h_0();
        if self.settings.qb.is_some() {
            base = base.child(
                row()
                    .gap(px(8.))
                    .px(px(22.))
                    .py(px(11.))
                    .flex_none()
                    .child(self.devices_bar(false, cx))
                    .child(gap())
                    .child(
                        label("下载历史", 12., BLUE)
                            .id("task-ledger")
                            .cursor_pointer()
                            .flex_none()
                            .on_click(cx.listener(|app, _, w, cx| {
                                app.nas.history_open = true;
                                app.navigate(Page::Basket, w, cx);
                            })),
                    )
                    .child(
                        small("devices-settings", "icons/settings.svg", SUB)
                            .on_click(cx.listener(|app, _, w, cx| app.open(Form::Qb, w, cx))),
                    ),
            );
        }
        let Some(qb) = &self.qb else {
            return base.child(
                empty(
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
                ),
            );
        };
        let tasks = self.matching_tasks(cx);
        let count = tasks.len();
        let mut ui = base
            .child(self.monitor(cx))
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
                        "每 6 秒同步  ·  最近 50 次采样"
                    },
                    12.,
                    MUTED,
                )),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Download, categories};
    #[test]
    fn category_sizes_count_tasks_and_sort_by_size() {
        let tasks =
            [("TV", 30), ("", 12), ("TV", 5), ("Movie", 22)].map(|(category, size)| Download {
                category: category.into(),
                size,
                ..Default::default()
            });
        assert_eq!(
            categories(&tasks),
            vec![("TV", 2, 35), ("Movie", 1, 22), ("", 1, 12)]
        );
    }
}
