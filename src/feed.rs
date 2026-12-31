use crate::store::Feed;
use anyhow::{Result, anyhow, bail, ensure};
use chrono::{DateTime, Utc};
use regex::Regex;
use reqwest::{blocking::Client, redirect::Policy};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, sync::LazyLock, time::Duration};
use url::Url;

pub const ADULT: &str = "18+";
pub const KINDS: [&str; 13] = [
    "全部",
    "电影",
    "剧集",
    "纪录片",
    "动漫",
    "音乐",
    "综艺",
    "体育",
    "图书",
    "游戏",
    "软件",
    "其他",
    ADULT,
];
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub source: String,
    pub title: String,
    pub release: String,
    pub kind: String,
    pub size: u64,
    pub time: i64,
    pub art: usize,
    #[serde(default)]
    pub meta: std::sync::Arc<crate::metadata::Meta>,
    pub seeds: Option<u64>,
    pub hash: Option<String>,
    // Keep the serialization (and archive fingerprint) of older entries unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promotion: Option<Promotion>,
    // A download link may embed a personal passkey.
    #[serde(skip)]
    pub url: Option<String>,
}

impl Item {
    pub fn is_free(&self) -> bool {
        self.promotion.is_some_and(|p| p.free && p.active())
    }

    pub fn free_label(&self) -> Option<String> {
        let p = self.promotion.filter(|p| p.active())?;
        let text = match (p.double, p.free, p.limited || p.until.is_some()) {
            (true, true, true) => "限时 2X Free",
            (true, true, false) => "2X Free",
            (true, false, _) => "2X 上传",
            (false, true, true) => "限时 Free",
            (false, true, false) => "Free",
            _ => return None,
        };
        Some(text.into())
    }

    // Older archives and offline favorites retain the publisher's category
    // in release, or the source label when there was no category.
    pub fn normalize_kind(&mut self) {
        let original = if self.meta.original.is_empty() {
            &self.title
        } else {
            &self.meta.original
        };
        if self.kind != ADULT
            && ((self.release != self.source && adult_category(&self.release))
                || adult_category(title_category(original)))
        {
            self.kind = ADULT.into();
        }
    }

    pub fn quality(&self) -> &'static str {
        if self.meta.original.is_empty() && !self.id.starts_with("demo-") {
            return crate::display::quality(&self.title);
        }
        crate::display::quality(if !self.meta.original.is_empty() {
            &self.meta.original
        } else {
            &self.release
        })
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Promotion {
    pub free: bool,
    pub double: bool,
    pub limited: bool,
    pub until: Option<i64>,
}

impl Promotion {
    pub fn active(self) -> bool {
        self.until.is_none_or(|t| t > Utc::now().timestamp())
    }

    fn marker(&mut self, value: &str) {
        if value.len() > 64 {
            return;
        }
        match value
            .to_ascii_lowercase()
            .replace([' ', '-', '_'], "")
            .as_str()
        {
            "free" | "freeleech" | "免费" | "免費" => self.free = true,
            "2x" | "2×" | "双倍上传" | "雙倍上傳" => self.double = true,
            "2xfree" | "2xfreeleech" | "free2x" | "2x免费" | "2x免費" => {
                self.double = true;
                self.free = true;
            }
            "limitedfree" | "限时free" | "限時free" | "限时免费" | "限時免費" => {
                self.limited = true;
                self.free = true;
            }
            _ => {}
        }
    }
}

// Only interpret explicit publisher fields or stand-alone tags. A movie
// called "Free Guy" and a 2X upload multiplier do not indicate free downloads.
fn promotion(node: Node<'_, '_>, title: &str) -> Option<Promotion> {
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\[【]([^\]】]{1,32})[\]】]").unwrap());
    let mut p = Promotion::default();
    for tag in TAG.captures_iter(title) {
        p.marker(&tag[1]);
    }
    let mut download = None;
    let mut upload = None;
    for n in node.children().filter(Node::is_element) {
        let tag = n.tag_name().name();
        let (key, value) = if tag.eq_ignore_ascii_case("attr") {
            (
                n.attribute("name").unwrap_or_default(),
                n.attribute("value"),
            )
        } else {
            (tag, n.text().or_else(|| n.attribute("term")))
        };
        let Some(value) = value.map(str::trim) else {
            continue;
        };
        match key.to_ascii_lowercase().replace(['_', '-'], "").as_str() {
            "category" | "promotion" | "discount" | "salestatus" => p.marker(value),
            "downloadvolumefactor" => download = value.parse::<f64>().ok().map(|v| v == 0.),
            "uploadvolumefactor" => upload = value.parse::<f64>().ok().map(|v| v == 2.),
            "free" | "freeleech" => match value.to_ascii_lowercase().as_str() {
                "1" | "yes" | "true" => p.free = true,
                "0" | "no" | "false" => download = Some(false),
                _ => p.marker(value),
            },
            "freeuntil" | "freeleechuntil" | "promotionend" | "discountendtime" => {
                p.until = DateTime::parse_from_rfc3339(value)
                    .or_else(|_| DateTime::parse_from_rfc2822(value))
                    .ok()
                    .map(|v| v.timestamp())
                    .or_else(|| {
                        value
                            .parse::<i64>()
                            .ok()
                            .filter(|t| *t > 0)
                            .map(|t| if t > 10_000_000_000 { t / 1000 } else { t })
                    });
            }
            _ => {}
        }
    }
    p.free = download.unwrap_or(p.free);
    p.double = upload.unwrap_or(p.double);
    (p.free || p.double).then_some(p)
}
pub fn samples() -> Vec<Item> {
    let mut items: Vec<Item> = [
        (
            "深蓝之境",
            "Into the Blue · 2025 · 2160p UHD BluRay · HDR10 · HEVC",
            3,
            384,
            248,
            3,
        ),
        (
            "星际边界",
            "The Last Orbit · 2026 · 2160p WEB-DL · Dolby Vision",
            1,
            226,
            181,
            12,
        ),
        (
            "东京夜行  第一季",
            "Tokyo After Hours · S01 · 1080p WEB-DL · H.264",
            2,
            168,
            96,
            28,
        ),
        (
            "风吹过的夏天",
            "A Summer Breeze · 2025 · 1080p BluRay · x264",
            4,
            89,
            122,
            42,
        ),
        (
            "午夜蓝调 · 现场录音",
            "Midnight Sessions · Live in Paris · 24bit FLAC",
            5,
            12,
            64,
            66,
        ),
        (
            "北极光之下",
            "Under the Aurora · 2024 · 2160p UHD · HDR10",
            3,
            493,
            315,
            84,
        ),
        (
            "雾都来信",
            "Letters in the Fog · 1962 · 1080p BluRay · Remux",
            1,
            248,
            51,
            145,
        ),
        (
            "海岸线的樱花",
            "Sakura by the Sea · S01 · 1080p WEB-DL · HEVC",
            4,
            131,
            165,
            210,
        ),
        (
            "山河纪事",
            "Echoes of the Mountain · S02 · 2160p WEB-DL",
            2,
            615,
            82,
            240,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (title, release, k, gb, seeds, mins))| Item {
        id: format!("demo-{i}"),
        source: "馒头".into(),
        title: title.into(),
        release: release.into(),
        kind: KINDS[k].into(),
        art: i,
        time: Utc::now().timestamp() - mins * 60,
        size: gb * 1073741824 / 10,
        seeds: Some(seeds),
        ..Default::default()
    })
    .collect();
    for (idx, item) in items.iter_mut().enumerate() {
        if idx == 2 {
            item.release = "Tokyo After Hours · S01E03 · 1080p WEB-DL · H.264".into();
        }
        let m = std::sync::Arc::make_mut(&mut item.meta);
        m.original.clone_from(&item.release);
        m.name = item.release.split(" · ").next().unwrap_or_default().into();
        if let Some(mark) = item.release.split(" · ").nth(1) {
            if mark.starts_with('S') {
                m.season = mark.into();
            } else if mark.parse::<u16>().is_ok() {
                m.year = mark.into();
            }
        }
        if idx == 1 || idx == 6 {
            m.douban = if idx == 1 { "8.6" } else { "8.1" }.into();
        }
        if idx == 3 || idx == 6 {
            item.promotion = Some(Promotion {
                free: true,
                double: idx == 6,
                ..Default::default()
            });
        }
    }
    // Preserve the original nine demo IDs and covers when adding sample editions.
    for (n, (idx, spec, gb)) in [
        (1, "The Last Orbit · 2026 · 1080p BluRay · H.264", 98),
        (1, "The Last Orbit · 2026 · 2160p REMUX · HDR10", 652),
        (2, "Tokyo After Hours · S01E01 · 1080p WEB-DL · H.264", 163),
    ]
    .into_iter()
    .enumerate()
    {
        let mut edition = items[idx].clone();
        edition.id = format!("demo-alt-{n}");
        edition.release = spec.into();
        edition.time -= 86400;
        edition.size = gb * 1073741824 / 10;
        edition.seeds = Some(35 + n as u64);
        let meta = std::sync::Arc::make_mut(&mut edition.meta);
        meta.original = spec.into();
        if idx == 2 {
            meta.season = "S01E01".into();
        }
        items.push(edition);
    }
    items
}

fn adult_category(category: &str) -> bool {
    // Match AV as a category token, never inside codec names like AV1 or AVC.
    static MARKER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)adult|成人|xxx|18[+＋]|色情|[有無无][碼码]|(?:^|[^a-z0-9])(?:av|jav|nsfw|r-?18|porn|pornography)(?:$|[^a-z0-9])",
        ).unwrap()
    });
    MARKER.is_match(category)
}

fn title_category(title: &str) -> &str {
    title
        .strip_prefix('[')
        .and_then(|s| s.split_once(']'))
        .map(|(category, _)| category.trim())
        .filter(|category| category.len() < 50)
        .unwrap_or_default()
}

fn publisher_category<'a>(node: Node<'a, '_>, title: &'a str) -> &'a str {
    // Keep the first ordinary category, but check every explicit marker.
    let mut first = None;
    for n in node.children().filter(Node::is_element) {
        if n.tag_name().name().eq_ignore_ascii_case("category") {
            for value in [n.text(), n.attribute("term"), n.attribute("label")]
                .into_iter()
                .flatten()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                if adult_category(value) {
                    return value;
                }
                first.get_or_insert(value);
            }
        } else if n.tag_name().name() == "attr"
            && n.attribute("name") == Some("category")
            && let Some(value) = n.attribute("value").map(str::trim)
            && adult_category(value)
        {
            return value;
        }
    }
    let prefix = title_category(title);
    if adult_category(prefix) {
        prefix
    } else {
        first.unwrap_or(prefix)
    }
}

fn classify(category: &str, title: &str) -> usize {
    if adult_category(category) {
        return 12;
    }
    let cat = category.to_lowercase();
    let title = title.to_lowercase();
    let patterns: [(usize, &[&str]); 10] = [
        (7, &["sports", "体育", "體育", "运动赛事"]),
        (6, &["综艺", "綜藝", "variety", "tv shows"]),
        (
            8,
            &[
                "ebook",
                "e-book",
                "book",
                "电子书",
                "書籍",
                "图书",
                "有声书",
            ],
        ),
        (9, &["games", "game/", "游戏", "遊戲"]),
        (10, &["software", "应用", "軟件", "软件", "apps/"]),
        (3, &["纪录", "記錄", "紀錄", "documentary", "documentaries"]),
        (4, &["动漫", "动画", "動畫", "動漫", "anime", "animation"]),
        (5, &["音乐", "音樂", "music", "flac"]),
        (
            2,
            &[
                "剧集",
                "电视剧",
                "影集",
                "電視",
                "劇集",
                "series",
                "episodes",
                "tvshow",
            ],
        ),
        (1, &["电影", "電影", "movie", "film"]),
    ];
    if cat == "record" || cat.starts_with("record/") {
        return 3;
    }
    for field in [&cat, &title] {
        for (kind, words) in patterns {
            if words.iter().any(|s| field.contains(s)) {
                return kind;
            }
        }
        if field == "tv" || field.contains("tv/") || field.contains("tv ") {
            return 2;
        }
    }
    if title
        .as_bytes()
        .windows(3)
        .any(|w| w[0] == b's' && w[1..].iter().all(u8::is_ascii_digit))
    {
        2
    } else if title.contains("bluray") || title.contains("blu-ray") {
        1
    } else {
        11
    }
}
fn size_hint(s: &str) -> u64 {
    let s = s.to_ascii_uppercase();
    for (unit, mul) in [
        ("TIB", 4),
        ("TB", 4),
        ("GIB", 3),
        ("GB", 3),
        ("MIB", 2),
        ("MB", 2),
    ] {
        for (idx, _) in s.match_indices(unit) {
            let prefix = s[..idx].trim_end();
            let n = prefix
                .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
                .next()
                .unwrap_or("");
            if let Ok(value) = n.parse::<f64>() {
                return (value * 1024f64.powi(mul)) as u64;
            }
        }
    }
    0
}

fn valid(url: &Url) -> bool {
    (url.scheme() == "https"
        || (url.scheme() == "http"
            && matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
        && url.username().is_empty()
        && url.password().is_none()
        && url.host().is_some()
}

pub fn fetch(address: &str, limit: u64) -> Result<Vec<u8>> {
    let url = Url::parse(address).map_err(|_| anyhow!("地址格式无效"))?;
    ensure!(valid(&url), "订阅和种子链接请使用 HTTPS");
    let http = Client::builder()
        .user_agent("Tideport/0.2")
        .redirect(Policy::custom(|p| {
            let downgrade = p
                .previous()
                .last()
                .is_some_and(|u| u.scheme() == "https" && p.url().scheme() != "https");
            if !downgrade && valid(p.url()) && p.previous().len() < 5 {
                p.follow()
            } else {
                p.stop()
            }
        }))
        .referer(false)
        .timeout(Duration::from_secs(25))
        .build()?;
    let response = http
        .get(url)
        .send()
        .map_err(|_| anyhow!("请求失败，请检查地址、网络与证书"))?;
    ensure!(
        response.status().is_success(),
        "站点返回 HTTP {}，请检查订阅权限",
        response.status().as_u16()
    );
    let mut data = vec![];
    response
        .take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|_| anyhow!("读取响应失败"))?;
    ensure!(data.len() as u64 <= limit, "站点响应超过大小限制");
    Ok(data)
}

pub fn load(feed: &Feed) -> Result<Vec<Item>> {
    let xml = fetch(&feed.url, 8 * 1024 * 1024)?;
    let text = std::str::from_utf8(&xml).map_err(|_| anyhow!("订阅内容需要 UTF-8 编码"))?;
    parse(text, feed)
}

fn image_type(node: Node<'_, '_>) -> bool {
    node.attribute("medium") == Some("image")
        || node
            .attribute("type")
            .is_some_and(|s| s.starts_with("image/"))
}

fn image_url<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    match node.tag_name().name() {
        "thumbnail" | "image" => {}
        "content" | "enclosure" if image_type(node) => {}
        "link" if node.attribute("rel") == Some("enclosure") && image_type(node) => {}
        _ => return None,
    }
    node.attribute("url")
        .or_else(|| node.attribute("href"))
        .or_else(|| node.children().find(|n| n.has_tag_name("url"))?.text())
        .or_else(|| node.text())
}

pub(crate) fn parse(text: &str, feed: &Feed) -> Result<Vec<Item>> {
    let doc = Document::parse(text.trim_start_matches('\u{feff}').trim())
        .map_err(|_| anyhow!("无法解析订阅，请确认使用 RSS 地址而非网页地址"))?;
    let root = doc.root_element().tag_name().name();
    ensure!(
        matches!(root, "rss" | "RDF" | "feed"),
        "没有识别到 RSS 或 Atom 订阅"
    );
    let base = Url::parse(&feed.url).map_err(|_| anyhow!("订阅地址无效"))?;
    let mut items: Vec<Item> = Vec::new();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut count = 0;
    for node in doc
        .descendants()
        .filter(|n| matches!(n.tag_name().name(), "item" | "entry"))
        .take(2000)
    {
        count += 1;
        let field = |name: &str| {
            node.children()
                .find(|n| n.tag_name().name().eq_ignore_ascii_case(name))
                .and_then(|n| n.text())
                .unwrap_or("")
                .trim()
        };
        let attr = |key: &str| {
            node.children()
                .find(|n| n.attribute("name") == Some(key))
                .and_then(|n| n.attribute("value"))
                .unwrap_or("")
        };
        let title = field("title");
        if title.is_empty() {
            continue;
        }
        let enc = node
            .children()
            .filter(|n| {
                n.tag_name().name() == "enclosure" || n.attribute("rel") == Some("enclosure")
            })
            .filter(|n| !image_type(*n))
            .max_by_key(|n| n.attribute("type") == Some("application/x-bittorrent"));
        let enc_url = enc
            .and_then(|n| n.attribute("url").or_else(|| n.attribute("href")))
            .unwrap_or("");
        let url = [enc_url, field("downloadUrl"), field("link"), field("guid")]
            .into_iter()
            .enumerate()
            .filter(|(i, s)| {
                if s.is_empty() {
                    return false;
                }
                let lower = s.to_ascii_lowercase();
                *i < 2
                    || [
                        "download",
                        "dl.php",
                        ".torrent",
                        "/dl/",
                        "/dl?",
                        "torrentrss",
                    ]
                    .iter()
                    .any(|v| lower.contains(v))
            })
            .filter_map(|(_, s)| base.join(s.trim()).ok())
            .find(|u| valid(u) && (base.scheme() == "http" || u.scheme() == "https"))
            .map(|u| u.to_string());
        let size = [
            enc.and_then(|n| n.attribute("length")).unwrap_or(""),
            field("size"),
            attr("size"),
            field("contentLength"),
        ]
        .iter()
        .filter_map(|s| s.parse::<u64>().ok())
        .find(|n| *n > 0)
        .unwrap_or_else(|| size_hint(&format!("{title} {}", field("description"))));
        let time = ["pubDate", "published", "updated", "date"]
            .iter()
            .find_map(|name| {
                let s = field(name);
                DateTime::parse_from_rfc2822(s)
                    .or_else(|_| DateTime::parse_from_rfc3339(s))
                    .ok()
                    .map(|v| v.timestamp())
            })
            .unwrap_or(0);
        let raw_kind = publisher_category(node, title);
        let k = classify(raw_kind, title);
        let seeds = [field("seeders"), attr("seeders"), field("seeds")]
            .iter()
            .find_map(|s| s.parse().ok());
        let hash = [field("infoHash"), attr("infohash")]
            .iter()
            .find(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .map(|s| s.to_ascii_lowercase());
        let uid = if !field("guid").is_empty() {
            field("guid")
        } else if !field("id").is_empty() {
            field("id")
        } else {
            title
        };
        let id = format!(
            "{:x}",
            Sha256::digest(format!(
                "{}\0{}\0{uid}",
                base.host_str().unwrap_or(""),
                feed.scope()
            ))
        );
        if let Some(&index) = seen.get(&id) {
            // Every copy of the same GUID must honor the most restrictive label.
            if KINDS[k] == ADULT {
                items[index].kind = ADULT.into();
            }
            continue;
        }
        seen.insert(id.clone(), items.len());
        let release = if raw_kind.is_empty() {
            feed.label.clone()
        } else {
            raw_kind.chars().take(80).collect()
        };
        let description = ["description", "encoded", "content", "summary"]
            .into_iter()
            .map(field)
            .max_by_key(|v| v.len())
            .unwrap_or("");
        let pictures = node.descendants().filter_map(image_url);
        let (display, mut meta) = crate::metadata::extract(
            title,
            raw_kind,
            description,
            pictures,
            field("link"),
            KINDS[k],
        );
        meta.station_image = base.origin().ascii_serialization() == "https://rss.m-team.cc"
            && std::iter::once(&meta.poster)
                .chain(&meta.gallery)
                .any(|url| url.starts_with("https://img.m-team.cc/"));
        items.push(Item {
            id,
            source: feed.label.clone(),
            title: display,
            meta: std::sync::Arc::new(meta),
            release,
            kind: KINDS[k].to_string(),
            size,
            time,
            art: 0,
            seeds,
            hash,
            promotion: promotion(node, title),
            url,
        });
    }
    if count > 0 && items.is_empty() {
        bail!("订阅没有可识别的资源标题")
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn source() -> Feed {
        Feed {
            label: "馒头".into(),
            url: "https://example.org/rss?key=PRIVATE".into(),
            ..Default::default()
        }
    }
    #[test]
    fn promotions_require_explicit_evidence_and_respect_expiration() {
        let xml = r#"<rss xmlns:t="urn:torznab"><channel>
            <item><title>Free Guy</title><description>Free 2X!</description></item>
            <item><title>Free Solo</title><t:attr name="uploadvolumefactor" value="2"/></item>
            <item><title>Sea</title><t:attr name="downloadvolumefactor" value="0.0"/>
                <t:attr name="uploadvolumefactor" value="2.0"/></item>
            <item><title>【限时免费】Lake</title></item>
            <item><title>[Free] Sky</title><free_until>2000-01-01T00:00:00Z</free_until></item>
            <item><title>[2X Free] Hill</title><t:attr name="downloadvolumefactor" value="0.5"/></item>
            <item><title>River</title><discount>FREE</discount><promotionEnd>2999-01-01T00:00:00Z</promotionEnd></item>
            <item><title>Cloud</title><freeleech>true</freeleech></item>
        </channel></rss>"#;
        let items = parse(xml, &source()).unwrap();
        assert!(
            !serde_json::to_string(&items[0])
                .unwrap()
                .contains("promotion")
        );
        for (item, expected) in items.iter().zip([
            None,
            Some("2X 上传"),
            Some("2X Free"),
            Some("限时 Free"),
            None,
            Some("2X 上传"),
            Some("限时 Free"),
            Some("Free"),
        ]) {
            assert_eq!(item.free_label().as_deref(), expected);
            assert_eq!(item.is_free(), expected.is_some_and(|s| s.contains("Free")));
        }
    }
    #[test]
    fn reads_torrent_enclosures_and_never_serializes_secrets() {
        let items = parse(
            r#"<rss xmlns:t="urn:t"><channel><item><title><![CDATA[海洋 (2026) 4K]]></title>
          <guid>https://example.org/?token=PRIVATE</guid><link>https://example.org/detail/4</link>
          <enclosure length="1099511627776" url="/dl/2?a=PRIVATE&amp;b=1"/>
          <category>紀錄片</category><t:attr name="seeders" value="31"/>
          <pubDate>Fri, 18 Jul 2025 06:05:11 +0000</pubDate></item></channel></rss>"#,
            &source(),
        )
        .unwrap();
        let i = &items[0];
        assert_eq!(
            i.url.as_deref(),
            Some("https://example.org/dl/2?a=PRIVATE&b=1")
        );
        assert!(!serde_json::to_string(i).unwrap().contains("PRIVATE"));
        assert_eq!(
            (i.size, i.seeds, i.kind.as_str()),
            (1 << 40, Some(31), "纪录片")
        );
        assert!(i.time > 0);
    }
    #[test]
    fn atom_and_category_priority() {
        let item = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry>
            <title>Example movie with Dual Audio FLAC</title><category term="電影/HD"/>
            <link rel="enclosure" href="/download/23" type="application/x-bittorrent"/>
            <updated>2026-01-01T00:00:00Z</updated></entry></feed>"#;
        let items = parse(item, &source()).unwrap();
        assert_eq!(items[0].kind, "电影");
        assert!(items[0].time > 0);
        assert_eq!(
            items[0].url.as_deref(),
            Some("https://example.org/download/23")
        );
    }
    #[test]
    fn skips_covers_and_insecure_links() {
        let item = r#"<rss><channel><item><title>test</title><enclosure type="image/jpeg" url="/cover.jpg"/><link>https://example.org/dl?a=1</link></item>
            <item><title>other</title><enclosure url="http://127.0.0.1/download"/></item></channel></rss>"#;
        let items = parse(item, &source()).unwrap();
        assert_eq!(items[0].url.as_deref(), Some("https://example.org/dl?a=1"));
        assert!(items[1].url.is_none());
    }

    #[test]
    fn collects_approved_images_in_order_and_keeps_them_out_of_favorites() {
        let xml = format!(
            r#"<rss xmlns:media="http://search.yahoo.com/mrss/"><channel><item>
                <title>Coastal views</title>
                <media:thumbnail url="https://example.org/untrusted.jpg"/>
                <media:group>
                    <media:thumbnail url="https://img3.pixhost.to/front.jpg"/>
                    <media:content medium="image" url="https://img.m-team.cc/coast.png"/>
                </media:group>
                <link rel="enclosure" type="image/webp" href="https://img.m-team.cc/cliffs.webp"/>
                <enclosure type="image/png" url="https://img.m-team.cc/coast.png#again"/>
                <description><![CDATA[
                    <img src="https://img3.pixhost.to/front.jpg">
                    <img src="https://img.m-team.cc/private.jpg?passkey=SECRET">
                    <img src="http://img.m-team.cc/insecure.jpg">
                    <script><img src="https://img.m-team.cc/script.jpg"></script>
                    {}
                    <img src="https://img.m-team.cc/placeholder.jpg" data-src="https://img.m-team.cc/view.jpg">
                    <img data-original="https://img.m-team.cc/island.jpg">
                ]]></description>
            </item></channel></rss>"#,
            "A long description. ".repeat(70)
        );
        let feed = Feed {
            url: "https://rss.m-team.cc/fixture".into(),
            ..source()
        };
        let item = parse(&xml, &feed).unwrap().remove(0);
        assert!(item.url.is_none());
        assert_eq!(item.meta.poster, "https://img3.pixhost.to/front.jpg");
        assert_eq!(item.meta.poster_key, crate::covers::key(&item.meta.poster));
        assert_eq!(
            item.meta.gallery,
            [
                "https://img.m-team.cc/coast.png",
                "https://img.m-team.cc/cliffs.webp",
                "https://img.m-team.cc/view.jpg",
                "https://img.m-team.cc/island.jpg",
            ]
        );
        assert!(item.meta.station_image);
        assert!(!parse(&xml, &source()).unwrap()[0].meta.station_image);
        let json = serde_json::to_string(&item).unwrap();
        assert!(!json.contains("https://"));
        assert!(!json.contains("SECRET"));
        assert!(
            serde_json::from_str::<Item>(&json)
                .unwrap()
                .meta
                .gallery
                .is_empty()
        );
    }

    #[test]
    fn first_approved_description_image_stays_the_poster() {
        let xml = r#"<rss><channel><item><title>Forest</title><description><![CDATA[
            <img src="data:image/png;base64,abc">
            <img src="https://img.m-team.cc/front.jpg">
            <img src="https://img.m-team.cc/front.jpg#duplicate">
            <img data-src="https://img.m-team.cc/trees.jpg">
        ]]></description></item></channel></rss>"#;
        let item = parse(xml, &source()).unwrap().remove(0);
        assert_eq!(item.meta.poster, "https://img.m-team.cc/front.jpg");
        assert_eq!(item.meta.gallery, ["https://img.m-team.cc/trees.jpg"]);
    }

    #[test]
    fn duplicate_guid_keeps_adult_marker_in_either_order() {
        let a = "<item><guid>1</guid><title>A</title><category>Movie</category></item>";
        let b = "<item><guid>1</guid><title>B</title><category>18+</category></item>";
        for pair in [format!("{a}{b}"), format!("{b}{a}")] {
            let items = parse(&format!("<rss><channel>{pair}</channel></rss>"), &source()).unwrap();
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].kind, ADULT);
        }
    }

    #[test]
    fn fallback_and_duplication() {
        let item = "<item><title>ABC.S02 [2.5 GiB]</title><link>https://example.org/download.php?id=2</link></item>";
        let items = parse(
            &format!("<rss><channel>{item}{item}</channel></rss>"),
            &source(),
        )
        .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].size, 2684354560);
        assert_eq!(items[0].kind, "剧集");
        assert!(items[0].url.is_some());
        assert!(parse("<html/>", &source()).is_err());
    }
}

// Optional smoke test for maintainers. Read a private URL from stdin, never env,
// argv or a fixture. Report aggregate coverage only. Never downloads a torrent.
#[test]
#[ignore = "requires a private HTTPS subscription on stdin"]
fn live_subscription() {
    let mut address = String::new();
    std::io::stdin().read_line(&mut address).unwrap();
    let items = load(&Feed {
        label: "馒头".into(),
        url: address.trim().into(),
        ..Default::default()
    })
    .unwrap();
    let mut counts = std::collections::BTreeMap::new();
    for item in &items {
        *counts.entry(item.kind.as_str()).or_insert(0) += 1;
    }
    let covers: Vec<_> = items.iter().filter(|i| !i.meta.poster.is_empty()).collect();
    let tmp = tempfile::tempdir().unwrap();
    let db = crate::archive::Archive::at(&tmp.path().join("test.sqlite3")).unwrap();
    let mut images = 0;
    for i in covers.iter().take(6) {
        if crate::covers::read(
            &db,
            &i.meta.poster_key,
            &i.meta.poster,
            i.meta.station_image,
        )
        .unwrap()
        .is_some()
        {
            images += 1
        }
    }
    println!(
        "total {} by kind {:?}, download links {}, covers {}, sample images decoded {}, synopsis {}, score {}, years {}",
        items.len(),
        counts,
        items.iter().filter(|i| i.url.is_some()).count(),
        covers.len(),
        images,
        items.iter().filter(|i| !i.meta.summary.is_empty()).count(),
        items.iter().filter(|i| i.meta.score().is_some()).count(),
        items.iter().filter(|i| !i.meta.year.is_empty()).count()
    );
    assert!(!items.is_empty());
    assert!(items.iter().all(|i| !i.title.is_empty()));
}

#[cfg(test)]
mod regressions {
    use super::*;

    #[test]
    fn separate_category_uses_the_same_cover_sources_and_cache_keys() {
        let feed = Feed {
            label: "test".into(),
            url: "https://rss.m-team.cc/fixture".into(),
            ..Default::default()
        };
        let xml = r#"<rss xmlns:media="http://search.yahoo.com/mrss/"><channel>
            <item><title>Landscape</title><category>AV(有碼)/HD Censored</category>
              <media:thumbnail url="https://img.m-team.cc/landscape.webp"/>
              <description><![CDATA[<img src="https://img.m-team.cc/other.jpg"/>]]></description>
            </item>
            <item><title>Forest</title><category>18+</category>
              <description><![CDATA[<img data-src="https://img3.pixhost.to/forest.jpg"/>]]></description>
            </item>
            <item><title>Sea</title><category>18+</category>
              <description><![CDATA[<img src="https://img.m-team.cc/sea.png?passkey=SECRET"/>]]></description>
            </item>
        </channel></rss>"#;
        let items = parse(xml, &feed).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items.iter().all(|item| item.kind == "18+"));
        for (item, url, first_party) in [
            (&items[0], "https://img.m-team.cc/landscape.webp", true),
            (&items[1], "https://img3.pixhost.to/forest.jpg", false),
        ] {
            assert_eq!(item.meta.poster, url);
            assert_eq!(item.meta.poster_key, crate::covers::key(url));
            assert_eq!(item.meta.station_image, first_party);
            assert!(!serde_json::to_string(item).unwrap().contains(url));
        }
        assert!(items[2].meta.poster_key.is_empty());
        assert!(!serde_json::to_string(&items).unwrap().contains("SECRET"));
    }

    #[test]
    fn publisher_category_overrides_strings_in_release() {
        for (raw, label) in [
            ("TV Series/HD", "剧集"),
            ("TV Series/SD", "剧集"),
            ("Record", "纪录片"),
            ("Sports", "体育"),
            ("Music(Lossless)", "音乐"),
            ("AV(有碼)/HD Censored", "18+"),
            ("Anime", "动漫"),
            ("Movie/BluRay", "电影"),
            ("Movie/HD", "电影"),
            ("TV Shows", "综艺"),
        ] {
            assert_eq!(KINDS[classify(raw, "Film 2022 S01 BluRay FLAC")], label);
        }
    }

    #[test]
    fn explicit_adult_categories_take_precedence_across_feed_formats() {
        let feed = Feed {
            label: "test".into(),
            url: "https://rss.m-team.cc/fixture".into(),
            ..Default::default()
        };
        let rss = r#"<rss xmlns:t="urn:torznab"><channel>
            <item><title>One</title><category>Movie/HD</category><category>AV（無碼）/HD</category></item>
            <item><title>Two</title><category>Anime</category><t:attr name="category" value="JAV"/></item>
            <item><title>[AV - HD] Three</title><category>Other</category></item>
        </channel></rss>"#;
        let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom">
            <entry><title>Four</title><category term="misc" label="R-18"/></entry>
            <entry><title>Five</title><category term="Movie"/><category term="NSFW"/></entry>
        </feed>"#;
        for (xml, count) in [(rss, 3), (atom, 2)] {
            let items = parse(xml, &feed).unwrap();
            assert_eq!(items.len(), count);
            assert!(items.iter().all(|i| i.kind == ADULT));
        }
    }

    #[test]
    fn ordinary_titles_and_codecs_are_not_adult_markers() {
        let feed = Feed {
            label: "test".into(),
            url: "https://example.org/rss".into(),
            ..Default::default()
        };
        let rss = r#"<rss><channel>
            <item><title>[AV1] xXx (2002) 18+ BluRay</title><category>Movie/AVC</category><category>Music</category></item>
            <item><title>[Movie/HD] Adult Education</title></item>
        </channel></rss>"#;
        let items = parse(rss, &feed).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.kind == "电影"));
        assert_eq!(items[0].release, "Movie/AVC");
    }

    #[test]
    fn legacy_kind_only_upgrades_on_preserved_category_evidence() {
        let mut item = Item {
            kind: "其他".into(),
            source: "18+".into(),
            release: "18+".into(),
            ..Default::default()
        };
        item.normalize_kind();
        assert_eq!(item.kind, "其他");
        item.release = "AV".into();
        item.normalize_kind();
        assert_eq!(item.kind, ADULT);
        item.release = "Movie".into();
        item.normalize_kind();
        assert_eq!(item.kind, ADULT);
        item.kind = "电影".into();
        std::sync::Arc::make_mut(&mut item.meta).original = "[无码/HD] Example".into();
        item.normalize_kind();
        assert_eq!(item.kind, ADULT);
    }

    #[test]
    fn same_identity_and_no_credential_in_favorites() {
        let feed = Feed {
            label: "test".to_owned(),
            url: "https://example.org/rss?sign=SECRET".to_owned(),
            ..Default::default()
        };
        let xml = |title: &str| {
            format!(
                r#"<rss><channel><item><guid>abc</guid><title>{title}</title><category>Movie/HD</category><description><![CDATA[<img src="https://img.m-team.cc/x.jpg?token=SECRET" /><br/>◎简　　介　链接 https://example.org/?key=SECRET]]></description><enclosure url="https://example.org/download/1?uid=SECRET" length="100"/></item></channel></rss>"#
            )
        };
        let a = parse(&xml("Example title 2023 2160p"), &feed)
            .unwrap()
            .remove(0);
        let b = parse(
            &xml("[Movie/HD]Example title 2023 2160p[示例][10 GB][N/A]"),
            &feed,
        )
        .unwrap()
        .remove(0);
        assert_eq!(a.id, b.id);
        assert_eq!(b.title, "示例");
        assert_eq!(b.quality(), "4K");
        assert!(b.meta.poster.is_empty());
        let saved = serde_json::to_string(&b).unwrap();
        assert!(!saved.contains("SECRET"));
        assert!(serde_json::from_str::<Item>(&saved).unwrap().url.is_none());
    }
    #[test]
    fn backwards_compatible_item() {
        let mut value = serde_json::to_value(&samples()[0]).unwrap();
        value.as_object_mut().unwrap().remove("meta");
        let old: Item = serde_json::from_value(value).unwrap();
        assert!(old.meta.original.is_empty());
        assert_eq!(old.quality(), "4K");
    }
}
