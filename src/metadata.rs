//! Parse what the publisher put in the feed. No site login, scripts, or title searches.
use html5ever::{parse_document, tendril::TendrilSink};
use markup5ever_rcdom::{NodeData, RcDom};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::LazyLock};
use url::Url;

macro_rules! re {
    ($s:literal) => {{
        static R: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*R
    }};
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub original: String,
    pub name: String,
    pub year: String,
    pub season: String,
    pub tags: Vec<String>,
    pub genre: String,
    pub country: String,
    pub language: String,
    pub director: String,
    pub cast: String,
    pub duration: String,
    pub summary: String,
    pub extra: String,
    pub douban: String,
    pub imdb: String,
    pub douban_id: String,
    pub imdb_id: String,
    pub poster_key: String,
    #[serde(skip)]
    pub poster: String,
    // Extra URLs belong only in the encrypted archive, like the primary URL.
    #[serde(skip)]
    pub gallery: Vec<String>,
    #[serde(skip)]
    pub station_image: bool,
    #[serde(skip)]
    pub detail: String,
}
impl Meta {
    pub fn score(&self) -> Option<(&'static str, &str)> {
        if !self.douban.is_empty() {
            Some(("豆瓣", &self.douban))
        } else if !self.imdb.is_empty() {
            Some(("IMDb", &self.imdb))
        } else {
            None
        }
    }
    pub fn technical(&self) -> String {
        [&self.year, &self.season]
            .into_iter()
            .chain(self.tags.iter())
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
    pub fn text(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {} {} {} {}",
            self.name,
            self.original,
            self.year,
            self.season,
            self.tags.join(" "),
            self.director,
            self.cast,
            self.country,
            self.genre,
            self.language,
            self.extra,
            self.summary
        )
    }
}

// Keep site credentials, tracking parameters and arbitrary HTML out of saved favorites.
fn clean(text: &str, max: usize) -> String {
    let text =
        re!(r#"(?i)(?:https?://|www\.)[^\s<>"]+|(?:passkey|authkey|uid|sign|token)=[^\s&]+"#)
            .replace_all(text, "");
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

#[derive(Default)]
struct Description {
    text: String,
    pictures: Vec<String>,
    refs: String,
}

fn description(html: &str) -> Description {
    if html.is_empty() {
        return Description::default();
    }
    let mut out = Description::default();
    let doc = parse_document(RcDom::default(), Default::default())
        .one(html.chars().take(100_000).collect::<String>());
    let mut stack = vec![doc.document.clone()];
    while let Some(n) = stack.pop() {
        match &n.data {
            NodeData::Text { contents } => out.text.push_str(&contents.borrow()),
            NodeData::Element { name, attrs, .. } => {
                let tag = name.local.as_ref();
                if matches!(tag, "script" | "style" | "noscript" | "iframe" | "svg") {
                    continue;
                }
                if matches!(
                    tag,
                    "br" | "p" | "div" | "li" | "tr" | "hr" | "blockquote" | "pre" | "h2"
                ) {
                    out.text.push('\n')
                }
                let attrs = attrs.borrow();
                let attr = |key: &str| {
                    attrs
                        .iter()
                        .find(|a| a.name.local.as_ref() == key)
                        .map(|a| a.value.as_ref())
                };
                if tag == "img" {
                    // Lazy images can carry a placeholder in src. Pick one source per tag.
                    if let Some(link) = ["data-src", "data-original", "src"]
                        .into_iter()
                        .filter_map(attr)
                        .find_map(crate::covers::approved)
                    {
                        out.pictures.push(link)
                    }
                } else if tag == "a"
                    && let Some(link) = attr("href")
                {
                    out.refs.push('\n');
                    out.refs.push_str(link);
                }
            }
            _ => {}
        }
        stack.extend(n.children.borrow().iter().rev().cloned());
    }
    out
}

// A M-Team title can contain nested brackets in the subtitle. Peel the two
// trailing fields first, without splitting language and subtitle lists apart.
fn split_title<'a>(raw: &'a str, cat: &str) -> (&'a str, &'a str) {
    let raw = raw.trim();
    let title = raw
        .strip_prefix('[')
        .and_then(|s| s.split_once(']'))
        .filter(|(s, _)| s.eq_ignore_ascii_case(cat))
        .map_or(raw, |(_, t)| t.trim());
    let trimmed =
        re!(r"(?i)\[\s*\d+(?:\.\d+)?\s*[KMGT]i?B\s*\]\s*(?:\[[^\]]*\])?\s*$").replace(title, "");
    if trimmed.len() != title.len() {
        let s = title[..trimmed.len()].trim();
        if let Some(end) = s.strip_suffix(']') {
            let mut depth = 1;
            for (idx, ch) in end.char_indices().rev() {
                if ch == ']' {
                    depth += 1
                }
                if ch == '[' {
                    depth -= 1
                }
                if depth == 0 && idx > 0 {
                    let extra = &end[idx + 1..];
                    return (
                        end[..idx].trim(),
                        if matches!(extra.trim().to_lowercase().as_str(), "null" | "n/a" | "-") {
                            ""
                        } else {
                            extra.trim()
                        },
                    );
                }
            }
        }
        return (s, "");
    }
    (title, "")
}

fn score(s: &str) -> String {
    re!(r"\d+(?:\.\d+)?")
        .find(s)
        .and_then(|v| v.as_str().parse::<f32>().ok())
        .filter(|v| *v > 0.0 && *v <= 10.0)
        .map(|n| format!("{n:.1}"))
        .unwrap_or_default()
}
fn field(m: &mut Meta, key: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    let slot = match key {
        "年代" | "发行年份" | "年份" => &mut m.year,
        "产地" | "制片国家/地区" | "地区" => &mut m.country,
        "类别" | "类型" => &mut m.genre,
        "语言" | "音频" | "音频规格" => &mut m.language,
        "导演" | "艺人" | "艺术家" => &mut m.director,
        "主演" | "演员" | "厂牌版号" => &mut m.cast,
        "片长" | "集数" | "曲目数量" | "时长" => &mut m.duration,
        "豆瓣评分" => {
            m.douban = score(value);
            return;
        }
        "IMDb评分" | "IMDB评分" | "IMDb得分" => {
            m.imdb = score(value);
            return;
        }
        _ => return,
    };
    if slot.is_empty() {
        *slot = clean(value, 100)
    }
}

fn technical_tags(release: &str) -> Vec<String> {
    let mut tags = vec![];
    let tokens = release.to_uppercase().replace(['.', '-', '_'], " ");
    let padded = format!(" {tokens} ");
    let groups: &[&[(&str, &str)]] = &[
        &[
            ("WEB DL", "WEB-DL"),
            ("WEBRIP", "WEBRip"),
            ("BLURAY", "BluRay"),
            ("BLU RAY", "BluRay"),
            ("HDTV", "HDTV"),
            ("UHD", "UHD"),
        ],
        &[("REMUX", "Remux"), ("REPACK", "Repack")],
        &[
            ("H 265", "H.265"),
            ("H265", "H.265"),
            ("HEVC", "HEVC"),
            ("X265", "x265"),
            ("H 264", "H.264"),
            ("H264", "H.264"),
            ("X264", "x264"),
            ("AVC", "AVC"),
            ("AV1", "AV1"),
        ],
        &[
            ("DV", "DV"),
            ("DOLBY VISION", "DV"),
            ("HDR10+", "HDR10+"),
            ("HDR10", "HDR10"),
            ("HDR", "HDR"),
            ("SDR", "SDR"),
        ],
        &[
            ("ATMOS", "Atmos"),
            ("DTS HD", "DTS-HD"),
            ("TRUEHD", "TrueHD"),
            ("FLAC", "FLAC"),
            ("AAC", "AAC"),
            ("DDP", "DDP"),
            ("MP3", "MP3"),
            ("DTS", "DTS"),
            ("APE", "APE"),
        ],
    ];
    for group in groups {
        if let Some((_, label)) = group
            .iter()
            .find(|(tag, _)| padded.contains(&format!(" {tag} ")))
        {
            tags.push((*label).to_owned())
        }
    }
    tags
}

pub fn extract<'a>(
    title: &str,
    category: &str,
    html: &str,
    pictures: impl IntoIterator<Item = &'a str>,
    detail: &str,
    kind: &str,
) -> (String, Meta) {
    let (raw, sub) = split_title(title, category);
    let mut m = Meta {
        original: clean(title, 500),
        extra: clean(sub, 300),
        tags: technical_tags(raw),
        ..Default::default()
    };
    if let Ok(link) = Url::parse(detail)
        && link.scheme() == "https"
        && matches!(
            link.host_str(),
            Some("kp.m-team.cc" | "www.m-team.cc" | "m-team.cc")
        )
        && re!(r"^/detail/\d+/?$").is_match(link.path())
    {
        m.detail = format!("https://{}{}", link.host_str().unwrap(), link.path());
    }
    let desc = description(html);
    // Keep publisher-provided thumbnails ahead of pictures from the description.
    let mut seen = HashSet::new();
    for url in pictures
        .into_iter()
        .filter_map(crate::covers::approved)
        .chain(desc.pictures)
    {
        if !seen.insert(url.clone()) {
            continue;
        }
        if m.poster.is_empty() {
            m.poster_key = crate::covers::key(&url);
            m.poster = url;
        } else {
            m.gallery.push(url);
        }
    }
    let refs = format!("{}\n{}", desc.refs, desc.text);
    if let Some(cap) = re!(r"(?i)https?://movie\.douban\.com/subject/(\d{3,12})\b").captures(&refs)
    {
        m.douban_id = cap[1].to_string()
    }
    if let Some(cap) = re!(r"(?i)https?://(?:www\.)?imdb\.com/title/(tt\d{4,12})\b").captures(&refs)
    {
        m.imdb_id = cap[1].to_string()
    }
    let mut names = Vec::<String>::new();
    let mut summary = false;
    let mut tracklist = false;
    for line in desc.text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(head) = line.strip_prefix('◎') {
            summary = false;
            tracklist = false;
            let mut key = String::new();
            let mut rest = "";
            for (pos, ch) in head.char_indices().take(32) {
                if ch.is_whitespace() {
                    continue;
                }
                key.push(ch);
                if matches!(
                    key.as_str(),
                    "译名"
                        | "中文名"
                        | "片名"
                        | "年代"
                        | "发行年份"
                        | "年份"
                        | "产地"
                        | "制片国家/地区"
                        | "地区"
                        | "类别"
                        | "类型"
                        | "语言"
                        | "音频规格"
                        | "导演"
                        | "艺人"
                        | "艺术家"
                        | "演员"
                        | "主演"
                        | "厂牌版号"
                        | "片长"
                        | "集数"
                        | "曲目数量"
                        | "时长"
                        | "豆瓣评分"
                        | "IMDb评分"
                        | "IMDB评分"
                        | "IMDb得分"
                        | "简介"
                        | "剧情简介"
                ) {
                    rest = &head[pos + ch.len_utf8()..];
                    break;
                }
            }
            let v = rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：');
            if matches!(key.as_str(), "简介" | "剧情简介") {
                summary = true;
                if !v.is_empty() {
                    m.summary = clean(v, 550)
                }
            }
            if matches!(key.as_str(), "译名" | "片名" | "中文名") {
                names.push(clean(v, 150))
            }
            field(&mut m, &key, v);
        } else if summary && m.summary.len() < 1600 {
            if ["截图", "DISC INFO", "General", "Video", "原盘", "文件信息"]
                .iter()
                .any(|s| line.starts_with(s))
            {
                summary = false;
                continue;
            }
            if !m.summary.is_empty() {
                m.summary.push(' ')
            }
            m.summary.push_str(&clean(line, 550));
        } else if kind == "音乐" && m.summary.len() < 700 {
            if line.to_lowercase().contains("tracklist") || line.starts_with("曲目") {
                tracklist = true;
                continue;
            }
            if tracklist && line.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                if !m.summary.is_empty() {
                    m.summary.push('\n')
                }
                m.summary.push_str(&clean(line, 100));
            }
        }
    }
    m.summary = m.summary.chars().take(600).collect();
    if m.summary.is_empty()
        && !desc.text.contains('◎')
        && !desc.text.contains("截图")
        && kind != "音乐"
    {
        m.summary = clean(&desc.text, 400);
    }
    let mut subtitle = "";
    for chunk in sub.split(['|', '｜']).map(str::trim) {
        if let Some((k, v)) = chunk.split_once([':', '：'])
            && ["导演", "主演", "类别", "语言", "音频", "地区", "类型"].contains(&k.trim())
        {
            field(&mut m, k.trim(), v.trim());
            continue;
        }
        if subtitle.is_empty()
            && !chunk.is_empty()
            && !chunk.contains("新番")
            && !re!(r"^全\s*\d+\s*[集话話]").is_match(chunk)
            && re!(r"\p{Han}").is_match(chunk)
        {
            subtitle = chunk;
        }
    }
    let year = re!(r"\b(?:19|20)\d\d\b")
        .find_iter(raw)
        .find(|y| y.start() > 0 || raw.len() == 4);
    if m.year.is_empty() {
        m.year = year.map(|y| y.as_str().into()).unwrap_or_default()
    }
    let season = re!(r"(?i)\bS\d{1,3}(?:E\d{1,4}(?:-E?\d{1,4})?)?\b").find(raw);
    if let Some(season) = season {
        m.season = season.as_str().to_ascii_uppercase()
    }
    let spec =
        re!(r"(?i)\b(?:2160[pi]|1080[pi]|720[pi]|WEB[ .-]?DL|BluRay|FLAC|AAC|UHD|DVDRip|4K)\b")
            .find(raw);
    let stop = [year, season, spec]
        .into_iter()
        .flatten()
        .map(|m| m.start())
        .filter(|i| *i > 0)
        .min()
        .unwrap_or(raw.len());
    m.name = clean(raw[..stop].trim_matches([' ', '.', '-', '_']), 150);
    if m.name.is_empty() {
        m.name = clean(raw, 150)
    }
    let mut localized = String::new();
    if !matches!(kind, "音乐" | "18+") {
        for s in std::iter::once(subtitle).chain(names.iter().map(String::as_str)) {
            if let Some(name) = s
                .split(['/', '／'])
                .map(str::trim)
                .find(|x| re!(r"\p{Han}").is_match(x) && x.chars().count() <= 45)
            {
                let cleaned = re!(
                    r"(?i)\s+(?:蓝光原盘|藍光原盤|原盘DIY|全\d+集|全集\s|国语中字|简繁中字|DIY\s).*"
                )
                .replace(name, "");
                localized = clean(&cleaned, 60);
                break;
            }
        }
    }
    if localized.is_empty() {
        localized = m.name.clone()
    }
    if localized.is_empty() {
        localized = clean(title, 180)
    }
    (localized, m)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_title_and_labels() {
        let (title, meta) = extract(
            "[TV Series/HD]North 2026 S02 2160p WEB-DL H.265[向北 / 北方 | 全10集 [国语/简中]][7.44 GB][N/A]",
            "TV Series/HD",
            r#"<p><img src="https://img.m-team.cc/p.jpg"><br>◎导　　演　测试导演<br/>◎豆瓣评分　8.7/10 from 32 votes<br>◎IMDb评分　0.0 / 10<br/>◎片　　名　North<br/>◎语　　言　国语<br/>◎简　　介　<br>一段<b>剧情</b>。<script>alert()</script><br><br>截图</p>"#,
            [],
            "https://kp.m-team.cc/detail/123?token=private",
            "剧集",
        );
        assert_eq!(title, "向北");
        assert_eq!(
            (meta.name.as_str(), meta.year.as_str(), meta.season.as_str()),
            ("North", "2026", "S02")
        );
        assert_eq!(meta.director, "测试导演");
        assert_eq!(meta.summary, "一段剧情。");
        assert_eq!(meta.language, "国语");
        assert!(meta.imdb.is_empty());
        assert_eq!(meta.douban, "8.7");
        assert_eq!(meta.detail, "https://kp.m-team.cc/detail/123");
        assert_eq!(meta.tags, ["WEB-DL", "H.265"]);
        assert!(!meta.poster_key.is_empty());
        assert!(!serde_json::to_string(&meta).unwrap().contains("https://"));
    }
    #[test]
    fn null_subtitle_uses_description_and_valid_ids() {
        let (title, m) = extract(
            "[Movie/HD]A Film 2024 1080p WEB-DL[null][43 GB][N/A]",
            "Movie/HD",
            "◎片　　名　电影名<br>◎IMDb链接　https://www.imdb.com/title/tt123456/<br>◎豆瓣链接　https://movie.douban.com/subject/12345/",
            [],
            "",
            "电影",
        );
        assert_eq!(title, "电影名");
        assert_eq!(m.imdb_id, "tt123456");
        assert_eq!(m.douban_id, "12345");
    }
}
