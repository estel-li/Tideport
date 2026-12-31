use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

pub struct Assets;
impl AssetSource for Assets {
    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == "mark.svg" {
            return Ok(Some(Cow::Borrowed(include_bytes!("../assets/mark.svg"))));
        }
        let shape = match path {
            "compass" => {
                r#"<circle cx="12" cy="12" r="9.3"/><path d="m16 8-2.2 5.8L8 16l2.2-5.8z"/>"#
            }
            "basket" => r#"<path d="M2 9h20l-2.5 10H4.5L2 9zm4 0 4-6m8 6-4-6m-4 10v3m4-3v3"/>"#,
            "layers" => r#"<path d="m2 7 10-5 10 5-10 5zm0 5 10 5 10-5M2 17l10 5 10-5"/>"#,
            "gift" => {
                r#"<rect x="3" y="8" width="18" height="4" rx="1.3"/><path d="M5 12v8h14v-8M12 8v12m0-12Q3 8 6 3q3-3 6 5 3-8 6-5 3 5-6 5"/>"#
            }
            "list" => r#"<path d="M9 5h12M9 12h12M9 19h12M3 5h1M3 12h1M3 19h1"/>"#,
            "collection" => {
                r#"<rect x="3" y="3" width="7" height="7" rx="2"/><rect x="14" y="3" width="7" height="7" rx="2"/><rect x="3" y="14" width="7" height="7" rx="2"/><rect x="14" y="14" width="7" height="7" rx="2"/>"#
            }
            "download" => r#"<path d="M4 16v3q0 2 2 2h12q2 0 2-2v-3M12 3v12m-5-5 5 5 5-5"/>"#,
            "server" => {
                r#"<rect x="3" y="4" width="18" height="6" rx="2"/><rect x="3" y="14" width="18" height="6" rx="2"/><path d="M7 7h.5M7 17h.5"/>"#
            }
            "bookmark" | "marked" => r#"<path d="M5 5q0-2 2-2h10q2 0 2 2v16l-7-4-7 4z"/>"#,
            "refresh" => {
                r#"<path d="M3 11a9 9 0 0 1 16-5l2 3m0-6v6h-6M21 13A9 9 0 0 1 5 18l-2-3m0 6v-6h6"/>"#
            }
            "rss" => {
                r#"<circle cx="5" cy="19" r="1.5"/><path d="M4 11a9 9 0 0 1 9 9M4 4a16 16 0 0 1 16 16"/>"#
            }
            "sort" => r#"<path d="M4 5h16M4 12h11M4 19h6"/>"#,
            "clock" => r#"<circle cx="12" cy="12" r="9"/><path d="M12 7v5l4 2"/>"#,
            "seed" => {
                r#"<path d="M12 20v-9m-4 4 4-4 4 4M5 16a5 5 0 0 1 1-9 6.5 6.5 0 0 1 12 2 4 4 0 0 1 1 7"/>"#
            }
            "film" => {
                r#"<rect x="3" y="3.5" width="18" height="17" rx="2"/><path d="M7 4v16M17 4v16M3 9h4M3 15h4M17 9h4M17 15h4M7 12h10"/>"#
            }
            "pause" => r#"<path d="M8 5v14M16 5v14" stroke-width="3.5"/>"#,
            "play" => r#"<path d="M6 4l14 8-14 8z"/>"#,
            "send" => r#"<path d="M3 10 21 3l-6 18-4-8-8-3ZM11 13 21 3"/>"#,
            "lock" => {
                r#"<rect x="4.5" y="10" width="15" height="11" rx="2"/><path d="M8 10V7a4 4 0 1 1 8 0v3m-4 5v2"/>"#
            }
            _ => return gpui_component_assets::Assets.load(path),
        };
        let fill = if path == "marked" { "black" } else { "none" };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="{fill}" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"#
        );
        Ok(Some(Cow::Owned(svg.into_bytes())))
    }
}
