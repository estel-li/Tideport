#![cfg_attr(
    all(windows, not(test), not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod archive;
mod covers;
mod display;
mod feed;
mod icons;
#[cfg(test)]
mod integration;
mod metadata;
mod qb;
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
            KeyBinding::new("secondary-d", ToggleFavorite, Some("Workspace")),
            KeyBinding::new("secondary-n", Subscribe, None),
            KeyBinding::new("secondary-,", Settings, None),
            KeyBinding::new("escape", Cancel, None),
            KeyBinding::new("down", Next, Some("Workspace")),
            KeyBinding::new("up", Previous, Some("Workspace")),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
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
                    MenuItem::action("下载器设置…", Settings),
                    MenuItem::separator(),
                    MenuItem::action("退出汐港", Quit),
                ],
            },
            Menu {
                name: "资源".into(),
                items: vec![
                    MenuItem::action("添加订阅…", Subscribe),
                    MenuItem::action("搜索", Find),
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
                let root = cx.new(|cx| Root::new(view.clone(), w, cx));
                view.read(cx).focus.focus(w);
                root
            },
        )
        .expect("无法创建主窗口");
        cx.activate(true);
    })
}
