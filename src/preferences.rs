use crate::{
    app::{AdultAccess, Desk, Form, Page, background},
    desktop::{self, Tray, TrayEvent, Update},
};
use gpui::{Context, SharedString, Timer, Window};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub appearance: Appearance,
    pub group: bool,
    pub quality: u8,
    pub limit_gb: u64,
    pub resident: bool,
    pub notifications: bool,
    pub updates: bool,
    pub history: bool,
    pub lock_on_hide: bool,
    pub compact: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            group: true,
            quality: 1,
            limit_gb: 0,
            resident: false,
            notifications: true,
            updates: false,
            history: true,
            lock_on_hide: true,
            compact: false,
        }
    }
}
#[derive(Default)]
pub struct Desktop {
    pub tray: Option<Tray>,
    pub preview: Option<usize>,
    pub result: usize,
    pub shield: bool,
    pub lock_epoch: u64,
    pub checking: bool,
    pub update: Option<Update>,
    pub update_status: Option<String>,
    pub backup_message: Option<String>,
    pub home_page: usize,
    pub shelves: std::collections::HashMap<&'static str, gpui::ScrollHandle>,
    pub restoring_backup: bool,
    pub last_search: String,
}

impl Desk {
    fn appearance(&self, w: &mut Window, cx: &mut Context<Self>) {
        let mode = match self.library.prefs.appearance {
            Appearance::System => ThemeMode::from(w.appearance()),
            Appearance::Dark => ThemeMode::Dark,
            Appearance::Light => ThemeMode::Light,
        };
        Theme::change(mode, Some(w), cx);
    }
    pub fn init_desktop(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.appearance(w, cx);
        cx.observe_window_appearance(w, |app, w, cx| app.appearance(w, cx))
            .detach();
        self.desktop.tray = desktop::install().ok();
        if self.library.prefs.updates {
            self.check_updates(cx);
        }
        if !self.settings.media.is_empty() {
            self.refresh_media(cx);
        }
        if self.desktop.tray.is_none() {
            return;
        }
        cx.spawn_in(w, async move |this, cx| {
            let mut tick = 0usize;
            loop {
                Timer::after(Duration::from_millis(350)).await;
                tick = tick.wrapping_add(1);
                if this
                    .update_in(cx, |app, w, cx| {
                        let Some(tray) = app.desktop.tray.as_mut() else {
                            return;
                        };
                        if tick.is_multiple_of(6) {
                            tray.update(
                                app.tasks
                                    .iter()
                                    .map(|t| t.dlspeed)
                                    .fold(0u64, u64::saturating_add),
                                app.tasks
                                    .iter()
                                    .map(|t| t.upspeed)
                                    .fold(0u64, u64::saturating_add),
                                app.tasks.iter().filter(|t| t.running()).count(),
                            );
                        }
                        let event = tray.event();
                        if let Some(event) = event {
                            match event {
                                TrayEvent::Quit => {
                                    if !app.desktop.restoring_backup {
                                        cx.quit();
                                    }
                                }
                                TrayEvent::Show | TrayEvent::Tasks => {
                                    desktop::show(w, cx);
                                    if event == TrayEvent::Tasks
                                        && !app.desktop.shield
                                        && !app.busy
                                        && app.modal.is_none()
                                    {
                                        app.show_running(w, cx);
                                    }
                                }
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub fn should_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.desktop.restoring_backup {
            return false;
        }
        if self.library.prefs.resident && self.desktop.tray.is_some() {
            if self.library.prefs.lock_on_hide {
                self.privacy(w, cx);
            }
            desktop::hide(w, cx);
            false
        } else {
            true
        }
    }
    pub fn announce(&mut self, message: &str, cx: &mut Context<Self>) {
        if self.library.prefs.notifications {
            desktop::notify(message);
            if !self.desktop.shield && !matches!(self.notice, Some((_, true))) {
                self.flash(message, false);
            }
            cx.notify();
        }
    }
    pub fn privacy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.desktop.shield = true;
        self.desktop.lock_epoch = self.desktop.lock_epoch.wrapping_add(1);
        if self.adult == AdultAccess::Unlocked {
            self.adult = AdultAccess::Locked;
        }
        self.nas.lock_private();
        self.enlarged = None;
        self.removed_favorite = None;
        self.notice = None;
        if !self.busy {
            self.hide();
        }
        self.navigate(Page::Home, w, cx);
    }
    pub fn preference(
        &mut self,
        change: impl FnOnce(&mut Preferences),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.locked {
            return;
        }
        let prev = self.library.prefs.clone();
        change(&mut self.library.prefs);
        if self.library.save().is_err() {
            self.library.prefs = prev;
            self.flash("无法保存偏好设置", true);
        } else {
            if prev.appearance != self.library.prefs.appearance {
                self.appearance(w, cx);
            }
            if prev.quality != self.library.prefs.quality
                || prev.limit_gb != self.library.prefs.limit_gb
                || prev.group != self.library.prefs.group
            {
                self.section_change(cx);
            }
        }
        cx.notify();
    }
    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        if self.desktop.checking {
            return;
        }
        self.desktop.checking = true;
        self.desktop.update_status = None;
        background(cx, desktop::check_update, |app, res, _| {
            app.desktop.checking = false;
            app.desktop.update = None;
            app.desktop.update_status = Some(match res {
                Ok(Some(update)) => {
                    let s = format!("发现新版本 v{}", update.version);
                    if app.page != Page::Preferences && !matches!(app.notice, Some((_, true))) {
                        app.flash(format!("{s}，可在偏好设置中查看"), false);
                    }
                    app.desktop.update = Some(update);
                    s
                }
                Ok(None) => "已是最新版本".into(),
                Err(_) => "无法检查更新，请稍后重试".into(),
            });
        });
        cx.notify();
    }
    pub fn change_password(&mut self, values: &[SharedString], cx: &mut Context<Self>) {
        let Some(db) = self.archive.clone() else {
            return;
        };
        let (old, password, confirm) = match values {
            [a, b, c] => (Some(a.clone()), b.clone(), c),
            [b, c] => (None, b.clone(), c),
            _ => return,
        };
        if password.is_empty() || password != *confirm {
            self.error = Some("请填写两次相同的非空密码".into());
            return;
        }
        self.busy = true;
        background(
            cx,
            move || db.change_password(old.as_ref().map(|s| s.as_ref()), &password),
            |app, res, _| {
                app.busy = false;
                match res {
                    Ok(true) => {
                        app.adult = AdultAccess::Locked;
                        app.nas.lock_private();
                        app.hide();
                        app.flash("访问密码已保存，18+ 已锁定", false);
                    }
                    Ok(false) => app.error = Some("当前密码不正确".into()),
                    Err(_) => app.error = Some("保存密码失败，请稍后重试".into()),
                }
            },
        );
    }
    pub fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_none() && self.enlarged.is_none() && !self.desktop.shield {
            self.desktop.preview = None;
            self.desktop.result = 0;
            self.open(Form::Palette, w, cx);
        }
    }
}
