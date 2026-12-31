#![cfg_attr(
    all(windows, not(test), not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod archive;
mod backup;
mod covers;
mod desktop;
mod discovery;
mod display;
mod feed;
mod icons;
#[cfg(test)]
mod integration;
mod media;
mod metadata;
mod nas;
mod preferences;
mod qb;
mod rules;
mod schedule;
mod secrets;
mod store;
mod torrent;
mod views;

use gpui::*;
use gpui_component::{Root, Theme, ThemeMode};

actions!(
    tideport,
    [
        Quit,
        Find,
        Refresh,
        Subscribe,
        Settings,
        ToggleFavorite,
        GlobalSearch,
        Preview,
        LeftImage,
        RightImage,
        LockPrivate,
        Preferences,
        Close,
        Cancel,
        Next,
        Previous
    ]
);

fn main() {
    Application::new().with_assets(icons::Assets).run(|cx| {
        gpui_component::init(cx);
        Theme::change(ThemeMode::Light, None, cx);
        gpui_component::set_locale("zh-CN");
        cx.bind_keys([
            KeyBinding::new("secondary-q", Quit, None),
            KeyBinding::new("secondary-w", Close, None),
            KeyBinding::new("secondary-k", Find, None),
            KeyBinding::new("secondary-f", Find, None),
            KeyBinding::new("secondary-r", Refresh, None),
            KeyBinding::new("secondary-p", GlobalSearch, None),
            KeyBinding::new("secondary-shift-l", LockPrivate, None),
            KeyBinding::new("secondary-shift-,", Preferences, None),
            KeyBinding::new("space", Preview, Some("Workspace && !Input")),
            KeyBinding::new("left", LeftImage, Some("Workspace && !Input")),
            KeyBinding::new("right", RightImage, Some("Workspace && !Input")),
            KeyBinding::new("secondary-d", ToggleFavorite, Some("Workspace")),
            KeyBinding::new("secondary-n", Subscribe, None),
            KeyBinding::new("secondary-,", Settings, None),
            KeyBinding::new("escape", Cancel, None),
            KeyBinding::new("down", Next, Some("Workspace")),
            KeyBinding::new("up", Previous, Some("Workspace")),
        ]);

        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        #[cfg(target_os = "macos")]
        cx.set_menus(vec![
            Menu {
                name: "汐港".into(),
                items: vec![
                    MenuItem::action("偏好设置…", Preferences),
                    MenuItem::action("下载器设置…", Settings),
                    MenuItem::action("隐私模式", LockPrivate),
                    MenuItem::separator(),
                    MenuItem::action("退出汐港", Quit),
                ],
            },
            Menu {
                name: "资源".into(),
                items: vec![
                    MenuItem::action("添加订阅…", Subscribe),
                    MenuItem::action("全局搜索", GlobalSearch),
                    MenuItem::action("当前页搜索", Find),
                    MenuItem::action("速览", Preview),
                    MenuItem::action("收藏或取消收藏", ToggleFavorite),
                    MenuItem::action("刷新", Refresh),
                    MenuItem::separator(),
                    MenuItem::action("关闭窗口", Close),
                ],
            },
        ]);
        let mut dimensions = size(px(1260.), px(806.));
        if let Some(screen) = cx.primary_display() {
            let size = screen.bounds().size;
            dimensions.width = dimensions.width.min(size.width - px(32.));
            dimensions.height = dimensions.height.min(size.height - px(100.));
        }
        let bounds = Bounds::centered(None, dimensions, cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(986.), px(620.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("汐港 Tideport".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(20.), px(20.))),
                }),
                ..Default::default()
            },
            |w, cx| {
                let view = cx.new(|cx| app::Desk::new(w, cx));
                let quitting = view.downgrade();
                cx.on_action(move |_: &Quit, cx| {
                    if !quitting
                        .upgrade()
                        .is_some_and(|v| v.read(cx).desktop.restoring_backup)
                    {
                        cx.quit();
                    }
                });
                let weak = view.downgrade();
                w.on_window_should_close(cx, move |w, cx| {
                    weak.update(cx, |app, cx| app.should_close(w, cx))
                        .unwrap_or(true)
                });
                let root = cx.new(|cx| Root::new(view.clone(), w, cx));
                view.read(cx).focus.focus(w);
                root
            },
        )
        .expect("无法创建主窗口");
        cx.activate(true);
    })
}
