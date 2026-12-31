use super::*;
use crate::nas::{History, Source};

fn tab(id: impl Into<ElementId>, title: impl Into<SharedString>, active: bool) -> Stateful<Div> {
    row()
        .id(id)
        .gap(px(6.))
        .h(px(28.))
        .flex_none()
        .px(px(10.))
        .rounded(px(7.))
        .cursor_pointer()
        .bg(rgb(if active { SEL } else { SIDE }))
        .hover(|s| s.border_color(rgb(BLUE)))
        .border_1()
        .border_color(rgb(if active { 0xb5d6ff } else { SIDE }))
        .child(
            bold(title, 12., if active { BLUE } else { SUB })
                .max_w(px(200.))
                .truncate(),
        )
}

fn check(selected: bool) -> Div {
    row()
        .size(px(16.))
        .flex_none()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if selected { BLUE } else { MUTED }))
        .when(selected, |s| {
            s.bg(rgb(BLUE)).child(ic("icons/check.svg", 12., WHITE))
        })
}

fn size_hint(sources: &[Source]) -> String {
    let known = sources
        .iter()
        .map(Source::size)
        .fold(0u64, u64::saturating_add);
    let unknown = sources.iter().filter(|s| s.size() == 0).count();
    if unknown == 0 {
        bytes(known)
    } else if known == 0 {
        "发送前解析大小".into()
    } else {
        format!("{} + {unknown} 项待解析", bytes(known))
    }
}

impl Desk {
    pub(super) fn devices_bar(&self, delivery: bool, cx: &mut Context<Self>) -> Div {
        let mut all = row().flex_wrap().gap(px(6.)).min_w_0();
        if delivery
            && matches!(self.modal, Some(Form::Batch(_)))
            && !self.settings.other_qb.is_empty()
        {
            all = all.child(
                tab("route", "按分类分流", self.nas.target.is_none())
                    .on_click(cx.listener(|app, _, w, cx| app.choose_target(None, w, cx))),
            );
        }
        for (idx, e) in self.settings.devices().enumerate() {
            let name = e.name.clone();
            let active = if delivery {
                self.nas.target.as_ref() == Some(&name)
            } else {
                idx == 0 && !matches!(self.modal, Some(Form::NewQb))
            };
            let id = if delivery {
                "target"
            } else if self.modal.is_some() {
                "edit-device"
            } else {
                "device"
            };
            all = all.child(tab((id, idx), name.clone(), active).on_click(cx.listener(
                move |app, _, w, cx| {
                    if delivery {
                        app.choose_target(Some(name.clone()), w, cx)
                    } else if idx == 0 && matches!(app.modal, Some(Form::NewQb)) {
                        app.open(Form::Qb, w, cx)
                    } else {
                        app.switch_device(&name, w, cx)
                    }
                },
            )));
        }
        all
    }
    pub(super) fn nas_dialog(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let delivery = form.delivery();
        let edit = matches!(form, Form::Qb) && self.settings.qb.is_some();
        let sources = form.sources();
        if self.adult != AdultAccess::Unlocked && sources.iter().any(|s| s.kind() == ADULT) {
            return div()
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(WHITE))
                .child(label("已锁定，正在停止发送…", 14., SUB));
        }
        let title = match form {
            Form::Batch(_) => "批量发送",
            Form::Send(_) => "发送到 NAS",
            Form::Local(_) => "添加本地种子",
            _ if edit => "下载器设置",
            _ => "连接 qBittorrent",
        };
        let mut body = col().gap(px(13.)).flex_none();
        if delivery {
            let summary = if sources.len() == 1 {
                sources[0].title()
            } else {
                format!("已选择 {} 项", sources.len())
            };
            body = body
                .child(
                    row()
                        .gap(px(10.))
                        .child(label(summary, 13., TEXT).truncate())
                        .child(gap())
                        .child(pill(size_hint(&sources), SIDE, SUB)),
                )
                .child(self.devices_bar(true, cx));
            let path = self.fields[0].read(cx).value();
            let category = self.fields[1].read(cx).value();
            let mut targets = std::collections::BTreeMap::new();
            let mut duplicates = 0;
            for source in &sources {
                if let Some(e) = self.delivery_target(source.kind()) {
                    let directory =
                        self.delivery_path(form, e, source.kind(), path.trim(), category.trim());
                    let folders = targets
                        .entry(&e.name)
                        .or_insert_with(std::collections::BTreeMap::new);
                    let (count, size) = folders.entry(directory).or_insert((0usize, 0u64));
                    *count += 1;
                    *size = size.saturating_add(source.size());
                    if let Some(i) = source.item()
                        && self.library.history.iter().any(|h| {
                            (h.item.as_ref() == Some(&i.id) || i.hash.as_ref() == Some(&h.hash))
                                && h.device == e.key()
                        })
                    {
                        duplicates += 1;
                    }
                }
            }
            let mut hint = col().gap(px(5.)).bg(rgb(SIDE)).rounded(px(9.)).p(px(11.));
            for (name, folders) in targets {
                let free = self
                    .settings
                    .qb
                    .as_ref()
                    .filter(|e| &e.name == name)
                    .and_then(|_| self.nas.stats.free())
                    .map(bytes);
                let count = folders.values().map(|(n, _)| *n).sum::<usize>();
                let total = folders
                    .values()
                    .map(|(_, size)| *size)
                    .fold(0u64, u64::saturating_add);
                let estimate = if total > 0 {
                    format!("  ·  约 {}", bytes(total))
                } else {
                    String::new()
                };
                hint = hint.child(
                    row()
                        .gap(px(8.))
                        .child(ic("server", 14., SUB))
                        .child(bold(format!("{name} · {count} 项{estimate}"), 12., TEXT).truncate())
                        .child(gap())
                        .child(
                            label(
                                free.map_or_else(
                                    || "发送前检查容量".into(),
                                    |f| format!("默认盘可用 {f}"),
                                ),
                                12.,
                                SUB,
                            )
                            .flex_none(),
                        ),
                );
                if form.mixed() || self.nas.target.is_none() {
                    for (folder, (n, _)) in folders {
                        let destination = if folder.is_empty() {
                            "qB 默认目录".to_owned()
                        } else {
                            folder
                        };
                        hint = hint.child(
                            label(format!("  {n} 项   ·   {destination}"), 12., SUB).truncate(),
                        );
                    }
                }
            }
            if duplicates > 0 {
                hint = hint.child(label(
                    format!("{duplicates} 项有发送记录，若仍在目标设备将自动跳过。"),
                    12.,
                    0x9e6713,
                ));
            }
            if let Some(alert) = &self.nas.similar {
                hint = hint.child(
                    label(
                        format!("{alert}，请核对版本。仅相同哈希会被跳过。"),
                        12.,
                        0x9e6713,
                    )
                    .line_height(px(18.)),
                );
            }
            body = body.child(hint);
        } else {
            if self.settings.qb.is_some() {
                body = body.child(
                    self.devices_bar(false, cx).child(
                        tab("new-device", "＋ 添加", !edit)
                            .on_click(cx.listener(|app, _, w, cx| app.open(Form::NewQb, w, cx))),
                    ),
                );
            }
            body = body.child(label(
                if edit {
                    "选择设备会切换当前连接。修改设置后请重新测试并保存。"
                } else {
                    "填写 WebUI 根地址。优先使用 HTTPS，HTTP 仅用于可信局域网。"
                },
                12.,
                SUB,
            ));
        }
        let field = |idx: usize, name: &'static str| {
            let input = Input::new(&self.fields[idx])
                .tab_index(idx as isize + 1)
                .disabled(self.busy)
                .h(px(35.));
            col()
                .gap(px(5.))
                .flex_1()
                .min_w_0()
                .child(bold(name, 12., SUB))
                .child(if idx == 3 { input.mask_toggle() } else { input })
        };
        if delivery {
            let path_label = if form.mixed() || self.nas.target.is_none() {
                "保存路径 · 留空沿用各分类目录，填写后统一覆盖"
            } else {
                "保存路径 · 请填写 qB 可见的目录"
            };
            body = body.child(field(0, path_label).flex_none())
                .child(row().gap(px(14.)).child(field(1, "qB 分类")).child(field(2, "标签")))
                .child(label("只核对 qB 默认盘。自定义目录可能位于其他磁盘，请另行确认可用空间。成功新增任务后才会记住手动指定的目录。",12.,SUB).line_height(px(18.)))
                .child(row().id("allow-unknown").gap(px(8.)).cursor_pointer()
                    .child(check(self.nas.allow_unknown))
                    .child(label("已核对空间，允许发送容量未知的任务", 12., SUB))
                    .on_click(cx.listener(|app, _, _, cx| {
                        if !app.busy { app.nas.allow_unknown = !app.nas.allow_unknown; app.error = None; cx.notify(); }
                    })));
        } else {
            body = body
                .child(
                    row()
                        .gap(px(12.))
                        .child(field(0, "下载器名称"))
                        .child(field(1, "WebUI 地址")),
                )
                .child(row().gap(px(12.)).child(field(2, "用户名")).child(field(
                    3,
                    if edit {
                        "密码 · 账号、地址不变可留空"
                    } else {
                        "密码"
                    },
                )));
            let mut kinds = row().flex_wrap().gap(px(6.));
            for (n, &kind) in KINDS.iter().enumerate().skip(1) {
                let active = self.nas.kinds.iter().any(|k| k == kind);
                kinds = kinds.child(tab(("assign", n), kind, active).on_click(cx.listener(
                    move |app, _, _, cx| {
                        if app.busy {
                            return;
                        }
                        if active {
                            app.nas.kinds.retain(|k| k != kind);
                        } else {
                            app.nas.kinds.push(kind.into());
                        }
                        cx.notify();
                    },
                )));
            }
            body = body
                .child(
                    col()
                        .gap(px(8.))
                        .child(bold("默认发送到此设备的资源分类", 13., TEXT))
                        .child(kinds)
                        .child(label(
                            "选中的分类会改用此设备。未指定设备的分类跟随当前连接。",
                            12.,
                            SUB,
                        )),
                )
                .child(row().gap(px(6.)).child(ic("lock", 14., MUTED)).child(label(
                    if cfg!(windows) {
                        "连接信息由 Windows 当前用户加密保护"
                    } else {
                        "连接信息保存在本机 macOS 钥匙串"
                    },
                    12.,
                    MUTED,
                )));
        }
        let mut footer = row().gap(px(10.)).flex_none();
        if edit && !self.busy {
            footer = footer.child(
                label("移除下载器", 13., RED)
                    .id("forget-qb")
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, w, cx| app.open(Form::Forget(None), w, cx))),
            );
        }
        if let Some(cancelled) = &self.nas.cancel
            && !cancelled.load(std::sync::atomic::Ordering::Relaxed)
        {
            footer = footer.child(
                action("cancel-dispatch", "", "停止后续发送", false).on_click(cx.listener(
                    |app, _, _, cx| {
                        if let Some(cancel) = &app.nas.cancel {
                            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            cx.notify();
                        }
                    },
                )),
            );
        }
        let ok = if self.busy {
            "处理中…"
        } else if delivery {
            "确认发送"
        } else {
            "测试并保存"
        };
        footer = footer
            .child(gap())
            .when(!self.busy, |s| {
                s.child(
                    action("cancel-nas", "", "取消", false)
                        .on_click(cx.listener(|app, _, w, cx| app.dismiss(w, cx))),
                )
            })
            .child(
                action("submit-nas", "", ok, true)
                    .on_click(cx.listener(|app, _, w, cx| app.submit(w, cx))),
            );
        let card = col()
            .id("nas-modal")
            .w(px(532.))
            .max_w(relative(0.94))
            .max_h(relative(0.94))
            .p(px(24.))
            .gap(px(16.))
            .bg(rgb(WHITE))
            .rounded(px(17.))
            .shadow_xl()
            .child(
                row()
                    .gap(px(9.))
                    .child(ic(if delivery { "send" } else { "server" }, 19., BLUE))
                    .child(bold(title, 19., TEXT)),
            )
            .child(
                col()
                    .id("nas-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .when_some(self.error.as_ref(), |s, err| {
                s.child(label(err.clone(), 13., RED).line_clamp(3))
            })
            .child(footer);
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

    fn history_row(&self, h: &History, idx: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let device = self
            .settings
            .devices()
            .find(|e| e.key() == h.device)
            .map(|e| e.name.clone());
        let task = self.history_task(h);
        let title = h
            .item
            .as_ref()
            .and_then(|id| {
                self.items
                    .iter()
                    .find(|i| i.id == *id)
                    .or_else(|| self.library.stars.get(id).map(|f| &f.item))
            })
            .map(|i| i.title.clone())
            .or_else(|| task.map(|t| t.name.clone()))
            .unwrap_or_else(|| {
                format!(
                    "{} · {}",
                    if h.item.is_some() {
                        "历史订阅"
                    } else {
                        "本地种子"
                    },
                    h.hash.chars().take(12).collect::<String>()
                )
            });
        let status = if h.complete.is_some() {
            "已完成"
        } else if let Some(t) = task {
            t.status()
        } else {
            "已确认"
        };
        let hash = h.hash.clone();
        row()
            .id(("history-task", idx))
            .h(px(76.))
            .w_full()
            .gap(px(14.))
            .px(px(23.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .size(px(34.))
                    .justify_center()
                    .rounded(px(9.))
                    .bg(rgb(SIDE))
                    .child(ic("clock", 16., SUB)),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(bold(title, 14., TEXT).truncate())
                    .child(
                        label(
                            format!(
                                "{}   ·   {}   ·   {}",
                                device.as_deref().unwrap_or("已移除设备"),
                                time_text(h.sent),
                                if h.duplicate {
                                    "跳过重复"
                                } else {
                                    "新增任务"
                                }
                            ),
                            12.,
                            SUB,
                        )
                        .truncate(),
                    ),
            )
            .child(label(size_text(h.size), 12., SUB))
            .child(pill(
                status,
                SIDE,
                if h.complete.is_some() { GREEN } else { BLUE },
            ))
            .when_some(device, |s, name| {
                s.cursor_pointer()
                    .hover(|s| s.bg(rgb(HOVER)))
                    .child(ic("icons/chevron-right.svg", 14., MUTED))
                    .on_click(cx.listener(move |app, _, w, cx| {
                        app.switch_device(&name, w, cx);
                        app.navigate(Page::Tasks, w, cx);
                        app.active_task.clone_from(&hash);
                        if let Some(index) = app.tasks.iter().position(|t| t.matches(&hash)) {
                            app.scroll.scroll_to_item(index, ScrollStrategy::Center);
                        }
                    }))
            })
    }
    fn basket_row(&self, idx: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let r = &self.nas.rows[idx];
        let src = &r.source;
        let endpoint = self.settings.target(src.kind());
        let live_task = endpoint.map(|e| &e.name) == self.settings.qb.as_ref().map(|e| &e.name)
            && src
                .item()
                .and_then(|i| self.library.sent.get(&i.id).or(i.hash.as_ref()))
                .is_some_and(|h| self.tasks.iter().any(|t| t.matches(h)));
        let similar = src.item().is_some_and(|item| {
            self.nas
                .rows
                .iter()
                .filter_map(|r| r.source.item())
                .any(|other| other.id != item.id && crate::discovery::same_release(other, item))
        });
        let description = src.item().map_or_else(
            || "本地种子".into(),
            |i| format!("{}   ·   {}   ·   {}", i.source, i.kind, i.release),
        );
        row()
            .id(("staged", idx))
            .w_full()
            .h(px(82.))
            .px(px(23.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(LINE))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(HOVER)))
            .child(check(r.selected))
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(7.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(bold(src.title(), 14., TEXT).truncate())
                            .when(live_task, |s| s.child(pill("已在下载器", SEL, BLUE)))
                            .when(!live_task && similar, |s| {
                                s.child(pill("相似版本", 0xfff3d9, 0x9e6713))
                            }),
                    )
                    .child(
                        label(
                            r.error.clone().unwrap_or(description),
                            12.,
                            if r.error.is_some() { RED } else { SUB },
                        )
                        .truncate(),
                    ),
            )
            .child(
                label(
                    endpoint.map_or("未连接", |e| e.name.as_str()).to_owned(),
                    12.,
                    SUB,
                )
                .max_w(px(120.))
                .truncate(),
            )
            .child(
                label(size_text(src.size()), 13., TEXT)
                    .w(px(76.))
                    .text_right(),
            )
            .child(
                small(("drop-source", idx), "icons/close.svg", MUTED).on_click(cx.listener(
                    move |app, _, _, cx| {
                        cx.stop_propagation();
                        app.nas.rows.remove(idx);
                        cx.notify();
                    },
                )),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                let row = &mut app.nas.rows[idx];
                row.selected = !row.selected;
                cx.notify();
            }))
    }
    pub(super) fn basket(&self, _wide: f32, cx: &mut Context<Self>) -> Div {
        let history = self.nas.history_open;
        let q = self.search.read(cx).value().trim().to_lowercase();
        let header = row()
            .h(px(58.))
            .flex_none()
            .px(px(22.))
            .gap(px(8.))
            .child(
                tab(
                    "staging",
                    format!("待发送  {}", self.basket_count()),
                    !history,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    app.nas.history_open = false;
                    cx.notify();
                })),
            )
            .child(
                tab("ledger", "下载历史", history).on_click(cx.listener(|app, _, _, cx| {
                    app.nas.history_open = true;
                    cx.notify();
                })),
            )
            .child(gap())
            .child(label(
                if history {
                    "仅记录本机已确认的任务"
                } else {
                    "可拖入多个 .torrent 文件 · 退出时清空"
                },
                12.,
                MUTED,
            ));
        let base = col().flex_1().min_h_0().child(header).child(line());
        if history {
            let indexes = self.matching_history(&q);
            if indexes.is_empty() {
                return base.child(empty(
                    "clock",
                    "没有下载记录",
                    "通过汐港成功发送或跳过重复的任务会显示在这里。",
                ));
            }
            return base.child(
                uniform_list(
                    "ledger-rows",
                    indexes.len(),
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|n| {
                                app.history_row(&app.library.history[indexes[n]], indexes[n], cx)
                            })
                            .collect()
                    }),
                )
                .w_full()
                .min_h_0()
                .flex_1(),
            );
        }
        let indexes: Vec<_> = self
            .nas
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.source.kind() != ADULT || self.adult == AdultAccess::Unlocked)
            .filter(|(_, r)| {
                q.is_empty()
                    || r.source.title().to_lowercase().contains(&q)
                    || r.source.item().is_some_and(|i| {
                        format!("{} {} {}", i.source, i.kind, i.release)
                            .to_lowercase()
                            .contains(&q)
                    })
            })
            .map(|(idx, _)| idx)
            .collect();
        if indexes.is_empty() {
            return base.child(if self.basket_count() == 0 {
                empty(
                    "download",
                    "下载篮还是空的",
                    "在资源详情中加入下载篮，或拖入本地种子文件。",
                )
                .child(
                    action("pick-seeds", "icons/plus.svg", "添加种子", true)
                        .on_click(cx.listener(|app, _, w, cx| app.pick(w, cx))),
                )
            } else {
                empty(
                    "download",
                    "没有匹配的资源",
                    "清空搜索框可查看全部待发送项目。",
                )
            });
        }
        let visible = indexes.clone();
        let selected: Vec<_> = indexes
            .iter()
            .map(|&n| &self.nas.rows[n])
            .filter(|r| r.selected)
            .map(|r| r.source.clone())
            .collect();
        let all = selected.len() == indexes.len();
        let setup = self.settings.qb.is_none();
        let footer = row()
            .gap(px(12.))
            .h(px(68.))
            .flex_none()
            .px(px(22.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                row()
                    .id("all-staged")
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(check(all))
                    .child(label(
                        if q.is_empty() {
                            "全选"
                        } else {
                            "全选结果"
                        },
                        13.,
                        TEXT,
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        for n in &visible {
                            app.nas.rows[*n].selected = !all;
                        }
                        cx.notify();
                    })),
            )
            .child(label(
                format!("已选 {} 项  ·  {}", selected.len(), size_hint(&selected)),
                13.,
                SUB,
            ))
            .child(gap())
            .child(
                action(
                    "send-basket",
                    "send",
                    if setup {
                        "配置下载器"
                    } else {
                        "确认并发送"
                    },
                    true,
                )
                .on_click(cx.listener(move |app, _, w, cx| {
                    if setup {
                        app.open(Form::Qb, w, cx)
                    } else if selected.is_empty() {
                        app.flash("请先勾选要发送的项目", true);
                        cx.notify();
                    } else {
                        app.open(Form::Batch(selected.clone()), w, cx);
                    }
                })),
            );
        base.child(
            uniform_list(
                "basket-rows",
                indexes.len(),
                cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                    range.map(|n| app.basket_row(indexes[n], cx)).collect()
                }),
            )
            .w_full()
            .min_h_0()
            .flex_1(),
        )
        .child(footer)
    }
}
