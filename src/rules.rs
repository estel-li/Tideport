//! Saved searches over the local archive. Only the user's criteria and opaque
//! archive IDs go to rules.json. All display data comes from current entries.
use crate::{
    app::Desk,
    feed::{ADULT, Item},
    store,
};
use anyhow::{Result, ensure};
use gpui::Context;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
    sync::{Arc, LazyLock},
};

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
pub enum Quality {
    #[default]
    Any,
    Hd,
    FullHd,
    Uhd,
    EightK,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
pub enum Codec {
    #[default]
    Any,
    Avc,
    Hevc,
    Av1,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
pub enum Prefer {
    #[default]
    Any,
    Hdr,
    Dv,
    Both,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq)]
pub enum Offer {
    #[default]
    Any,
    Free,
    Double,
    Limited,
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub query: String,
    pub exclude: String,
    pub quality: Quality,
    pub codec: Codec,
    pub chinese: bool,
    pub min_gb: Option<f64>,
    pub max_gb: Option<f64>,
    pub prefer: Prefer,
    pub offer: Offer,
    pub season: Option<u16>,
    pub watched: u16,
    pub paused: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Episodes {
    pub season: u16,
    pub first: u16,
    pub last: u16,
}

impl Episodes {
    fn parse(text: &str) -> Option<Self> {
        static EN: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]*ep?(\d{1,4})(?:\s*[-~–]\s*e?(\d{1,4}))?(?:$|[^a-z0-9])").unwrap()
        });
        static ZH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                r"第?\s*(\d{1,3})\s*季[ ._-]*第?\s*(\d{1,4})(?:\s*[-~至–]\s*(\d{1,4}))?\s*[集话話]",
            )
            .unwrap()
        });
        let cap = EN.captures(text).or_else(|| ZH.captures(text))?;
        let season = cap[1].parse().ok()?;
        let first = cap[2].parse().ok()?;
        let last = cap
            .get(3)
            .and_then(|v| v.as_str().parse().ok())
            .unwrap_or(first);
        (first > 0 && last >= first).then_some(Self {
            season,
            first,
            last,
        })
    }

    pub fn contains(self, episode: u16) -> bool {
        (self.first..=self.last).contains(&episode)
    }

    pub fn label(self) -> String {
        let mut text = format!("S{:02}E{:02}", self.season, self.first);
        if self.first != self.last {
            text.push_str(&format!("–{:02}", self.last));
        }
        text
    }
}

pub struct Hit {
    pub item: Arc<Item>,
    pub episodes: Option<Episodes>,
    pub preferred: bool,
}

fn normalized(text: &str) -> String {
    text.to_lowercase()
        .replace(['.', '_', '-', ',', '，', '、'], " ")
}

fn terms(words: &str) -> Vec<String> {
    words
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、'))
        .map(normalized)
        .filter(|s| !s.trim().is_empty())
        .collect()
}

fn title_text(i: &Item) -> String {
    let m = &i.meta;
    format!(
        "{} {} {} {} {} {} {} {}",
        i.title,
        m.name,
        m.original,
        m.extra,
        m.season,
        m.year,
        m.tags.join(" "),
        if i.release != i.source {
            &i.release
        } else {
            ""
        }
    )
}

impl Rule {
    pub fn from_item(i: &Item) -> Self {
        let season = Episodes::parse(&title_text(i)).map(|e| e.season);
        let title = if season.is_some() && !i.meta.name.is_empty() {
            &i.meta.name
        } else {
            &i.title
        };
        Self {
            query: title.chars().take(120).collect(),
            season,
            ..Default::default()
        }
    }

    pub fn validate(&self) -> Result<()> {
        static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)://|www\.|magnet:|(?:passkey|authkey|token|sign|uid|api_?key)\s*=")
                .unwrap()
        });
        ensure!(!terms(&self.query).is_empty(), "请输入片名或关键词");
        for text in [&self.query, &self.exclude] {
            ensure!(text.chars().count() <= 120, "每个关键词栏最多 120 字");
            ensure!(!PRIVATE.is_match(text), "关键词中不能包含链接或密钥");
        }
        for n in [self.min_gb, self.max_gb].into_iter().flatten() {
            ensure!(
                n > 0. && n.is_finite() && n <= 1e9,
                "大小请填写正数，留空表示不限"
            );
        }
        ensure!(
            !matches!((self.min_gb,self.max_gb), (Some(lo),Some(hi)) if lo > hi),
            "最小体积不能大于最大体积"
        );
        ensure!(
            self.watched == 0 || self.season.is_some(),
            "请先填写要追踪的季数"
        );
        ensure!(
            self.season.is_none_or(|n| n <= 999) && self.watched <= 9999,
            "季数为 0–999，已看集数为 0–9999"
        );
        Ok(())
    }

    fn allows(&self, item: &Item) -> bool {
        if item.kind == ADULT {
            return false;
        }
        if self.min_gb.is_some() || self.max_gb.is_some() {
            let gb = item.size as f64 / (1u64 << 30) as f64;
            if item.size == 0
                || self.min_gb.is_some_and(|n| gb < n)
                || self.max_gb.is_some_and(|n| gb > n)
            {
                return false;
            }
        }
        let quality = match self.quality {
            Quality::Any => true,
            Quality::Hd => item.quality() == "720p",
            Quality::FullHd => item.quality() == "1080p",
            Quality::Uhd => item.quality() == "4K",
            Quality::EightK => item.quality() == "8K",
        };
        quality
            && match self.offer {
                Offer::Any => true,
                Offer::Free => item.is_free(),
                Offer::Double => item.promotion.is_some_and(|p| p.active() && p.double),
                Offer::Limited => {
                    item.is_free()
                        && item
                            .promotion
                            .is_some_and(|p| p.limited || p.until.is_some())
                }
            }
    }

    // Normalize separators for the search terms. Keep the raw title for
    // episode ranges, codec boundaries and subtitle flags.
    pub fn results(&self, items: &[Arc<Item>]) -> Vec<Hit> {
        static AVC: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?:^|[^a-z0-9])(?:[hx][. -]?264|avc)(?:$|[^a-z0-9])").unwrap()
        });
        static HEVC: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?:^|[^a-z0-9])(?:[hx][. -]?265|hevc)(?:$|[^a-z0-9])").unwrap()
        });
        static AV1: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)(?:^|[^a-z0-9])av1(?:$|[^a-z0-9])").unwrap());
        static SUBS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)中字|中[英日韓韩][双雙]?字|中文[软軟硬]?字幕|[简簡繁][体體]?[中英日雙双]?字|[简簡]繁|(?:^|[^a-z0-9])(?:chs|cht|chinese[ ._-]?subs?)(?:$|[^a-z0-9])").unwrap()
        });
        static HDR: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)(?:^|[^a-z0-9])hdr(?:10\+?)?(?:$|[^a-z0-9])").unwrap()
        });
        static DV: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)杜比视界|杜比視界|(?:^|[^a-z0-9])(?:dv|dovi|dolby[ ._-]?vision)(?:$|[^a-z0-9])").unwrap()
        });
        let include = terms(&self.query);
        let exclude = terms(&self.exclude);
        let mut hits: Vec<_> = items
            .iter()
            .filter(|i| self.allows(i))
            .filter_map(|i| {
                let raw = title_text(i);
                let text = normalized(&raw);
                if !include.iter().all(|s| text.contains(s))
                    || exclude.iter().any(|s| text.contains(s))
                {
                    return None;
                }
                let codec = match self.codec {
                    Codec::Any => true,
                    Codec::Avc => AVC.is_match(&raw),
                    Codec::Hevc => HEVC.is_match(&raw),
                    Codec::Av1 => AV1.is_match(&raw),
                };
                if !codec || self.chinese && !SUBS.is_match(&raw) {
                    return None;
                }
                let episodes = Episodes::parse(&raw);
                if let Some(season) = self.season
                    && !episodes.is_some_and(|e| e.season == season && e.last > self.watched)
                {
                    return None;
                }
                let preferred = match self.prefer {
                    Prefer::Any => false,
                    Prefer::Hdr => HDR.is_match(&raw),
                    Prefer::Dv => DV.is_match(&raw),
                    Prefer::Both => HDR.is_match(&raw) || DV.is_match(&raw),
                };
                Some(Hit {
                    item: i.clone(),
                    episodes,
                    preferred,
                })
            })
            .collect();
        hits.sort_by_key(|h| Reverse((h.preferred, h.item.time, h.item.seeds)));
        hits
    }
}

/// Episodes already sent count once even if several releases overlap. A
/// missing episode may have a candidate in the archive or still be absent.
pub struct Progress {
    pub next: u16,
    pub missing: Vec<u16>,
    pub absent: Vec<u16>,
}

impl Progress {
    pub fn new(watched: u16, hits: &[Hit], sent: &BTreeMap<String, String>) -> Self {
        let mut available = HashSet::new();
        let mut acquired = HashSet::new();
        for hit in hits {
            if let Some(e) = hit.episodes {
                let range = e.first.max(watched + 1)..=e.last;
                available.extend(range.clone());
                if sent.contains_key(&hit.item.id) {
                    acquired.extend(range);
                }
            }
        }
        let next = watched + 1;
        let last = available.iter().max().copied().unwrap_or(watched);
        let missing: Vec<_> = (next..=last).filter(|n| !acquired.contains(n)).collect();
        let absent = missing
            .iter()
            .copied()
            .filter(|n| !available.contains(n))
            .collect();
        Self {
            next,
            missing,
            absent,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub id: String,
    pub read: bool,
    pub time: i64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Book {
    pub rules: Vec<Rule>,
    pub inbox: Vec<Notice>,
}

impl Book {
    fn decode(data: &[u8]) -> Result<Self> {
        let book: Self = serde_json::from_slice(data)?;
        for rule in &book.rules {
            rule.validate()?;
        }
        let mut ids = HashSet::new();
        ensure!(
            book.inbox.iter().all(|m| m.id.len() == 64
                && m.time >= 0
                && m.id.bytes().all(|v| v.is_ascii_hexdigit())
                && ids.insert(&m.id)),
            "提醒记录无效"
        );
        Ok(book)
    }

    fn read(path: &Path) -> Result<Self> {
        match fs::read(path) {
            Ok(bytes) => Self::decode(&bytes),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, path: &Path) -> Result<()> {
        store::write_private(path, &serde_json::to_vec(self)?)
    }
}

pub fn validate_rules(data: &[u8]) -> bool {
    Book::decode(data).is_ok()
}

#[derive(Default, Clone, Copy, PartialEq)]
pub enum Panel {
    #[default]
    Matches,
    Inbox,
    Next,
    Missing,
}

#[derive(Default)]
pub struct RuleState {
    pub book: Book,
    pub locked: bool,
    pub selected: usize,
    pub panel: Panel,
    pub draft: Rule,
    pub deleting: bool,
    pub preview: String,
    pub preview_job: Option<gpui::Task<()>>,
    pub hits: Vec<Vec<Hit>>,
    active: HashSet<String>,
    processed: HashSet<String>,
}

impl RuleState {
    pub fn load() -> Self {
        match store::data_dir().and_then(|dir| Book::read(&dir.join("rules.json"))) {
            Ok(book) => Self {
                book,
                ..Default::default()
            },
            Err(_) => Self {
                locked: true,
                ..Default::default()
            },
        }
    }

    pub fn commit(&mut self, book: Book) -> Result<()> {
        ensure!(!self.locked, "规则文件读取失败，已暂停写入");
        book.write(&store::data_dir()?.join("rules.json"))?;
        self.book = book;
        Ok(())
    }

    pub fn unread(&self) -> usize {
        self.book.inbox.iter().filter(|m| !m.read).count()
    }

    pub fn matching(&self, item: &Item) -> bool {
        item.kind != ADULT && self.active.contains(&item.id)
    }

    // Only fresh archive inserts from a successful, noninitial refresh may
    // create notices. Editing a rule cannot re-announce the preceding batch.
    fn refresh(&mut self, items: &[Arc<Item>], fresh: &HashSet<String>) -> usize {
        self.hits = self.book.rules.iter().map(|r| r.results(items)).collect();
        self.active = self
            .book
            .rules
            .iter()
            .zip(&self.hits)
            .filter(|(rule, _)| !rule.paused)
            .flat_map(|(_, hits)| hits.iter().map(|h| h.item.id.clone()))
            .collect();
        let allowed: HashSet<_> = items
            .iter()
            .filter(|i| i.kind != ADULT)
            .map(|i| i.id.as_str())
            .collect();
        self.book.inbox.retain(|m| allowed.contains(m.id.as_str()));
        let existing: HashSet<_> = self.book.inbox.iter().map(|m| m.id.as_str()).collect();
        let now = chrono::Utc::now().timestamp();
        let new: Vec<_> = fresh
            .difference(&self.processed)
            .filter(|id| self.active.contains(*id) && !existing.contains(id.as_str()))
            .map(|id| Notice {
                id: id.clone(),
                read: false,
                time: now,
            })
            .collect();
        self.processed.clone_from(fresh);
        let count = new.len();
        self.book.inbox.splice(..0, new);
        count
    }
}

impl Desk {
    pub fn check_rules(&mut self, cx: &mut Context<Self>) {
        if self.rules.locked || self.restoring {
            return;
        }
        let before = self.rules.book.inbox.len();
        let added = self.rules.refresh(&self.items, &self.fresh);
        if matches!(self.modal, Some(crate::app::Form::Rule(_))) && !self.rules.deleting {
            self.preview_rule(cx);
        }
        if (added > 0 || before != self.rules.book.inbox.len())
            && store::data_dir()
                .and_then(|dir| self.rules.book.write(&dir.join("rules.json")))
                .is_err()
        {
            self.flash("无法保存匹配提醒，重启后可能丢失", true);
        }
        if added > 0 {
            self.announce(&format!("心愿单有 {added} 条新匹配"), cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{self, Promotion};
    use crate::store::Feed;

    fn episode(number: u8, title: &str) -> Arc<Item> {
        Arc::new(Item {
            id: format!("{number:064x}"),
            title: title.into(),
            source: "Example".into(),
            size: 2 << 30,
            time: number.into(),
            kind: "剧集".into(),
            url: Some("https://example.org/?passkey=PRIVATE".into()),
            ..Default::default()
        })
    }

    fn rule() -> Rule {
        Rule {
            query: "Deep sea".into(),
            ..Default::default()
        }
    }

    #[test]
    fn filters_compose_and_preferences_only_reorder() {
        let items = [
            episode(1, "Deep.Sea.S02E01.2160p.WEB-DL.HEVC.DV.中字"),
            episode(2, "deep sea s02e02 4K x265 CHS"),
            episode(3, "Deep sea S02E03 2160p H.265 HDR10+ 繁中字幕"),
            episode(4, "Deep.Sea.4K.x264.中字"),
            episode(5, "Deep.Sea.1080p.HEVC.中字"),
            episode(6, "Deep.Sea.4K.HEVC.中字.REMUX"),
            episode(7, "Deep.Sea.4K.HEVC.国语"),
            Arc::new(Item {
                size: 0,
                ..(*episode(8, "Deep.Sea.4K.HEVC.中字")).clone()
            }),
            Arc::new(Item {
                kind: ADULT.into(),
                ..(*episode(9, "Deep.Sea.4K.HEVC.中字")).clone()
            }),
        ];
        let mut rule = Rule {
            exclude: "Sample，remux".into(),
            quality: Quality::Uhd,
            codec: Codec::Hevc,
            chinese: true,
            min_gb: Some(2.),
            max_gb: Some(2.),
            prefer: Prefer::Both,
            ..rule()
        };
        let order = |r: &Rule| {
            r.results(&items)
                .iter()
                .map(|hit| hit.item.time)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&rule), [3, 1, 2]);
        rule.prefer = Prefer::Dv;
        assert_eq!(order(&rule), [1, 3, 2]);
        rule.max_gb = Some(1.);
        assert!(rule.validate().is_err());
        rule.min_gb = None;
        assert!(order(&rule).is_empty());
    }

    #[test]
    fn series_progress_handles_ranges_and_sent_alternates() {
        let entries = [
            episode(1, "Deep.Sea.S01E06"),
            episode(2, "Deep.Sea.S02E02"),
            episode(3, "Deep.Sea.S02E02-E04"),
            episode(4, "Deep.Sea.S02E03"),
            episode(5, "Deep Sea 第2季 第6集"),
            episode(6, "Deep Sea S02 COMPLETE"),
        ];
        let rule = Rule {
            season: Some(2),
            watched: 2,
            ..rule()
        };
        let hits = rule.results(&entries);
        assert_eq!(hits.len(), 3);
        let sent = [(entries[2].id.clone(), String::new())].into();
        let progress = Progress::new(rule.watched, &hits, &sent);
        assert_eq!(progress.next, 3);
        assert_eq!(progress.missing, [5, 6]);
        assert_eq!(progress.absent, [5]);
        assert_eq!(
            hits.iter()
                .filter(|h| h.episodes.unwrap().contains(progress.next))
                .count(),
            2
        );
        assert!(Episodes::parse("Deep.Sea.S01E15-03").is_none());
        assert!(Episodes::parse("Deep.Sea.S02.2160p").is_none());
        assert_eq!(Episodes::parse("Deep.Sea.S02E01-1080p").unwrap().last, 1);
    }

    #[test]
    fn parsed_titles_supply_series_defaults_and_offer_flags() {
        let xml = r#"<rss><channel>
            <item><title>Deep.Sea.S03E05.1080p.AVC</title><discount>2X_FREE</discount></item>
            <item><title>Deep.Sea.S03E06.1080p.AVC</title><category>限时免费</category></item>
        </channel></rss>"#;
        let mut items: Vec<_> = feed::parse(
            xml,
            &Feed {
                url: "https://example.org/".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .into_iter()
        .map(Arc::new)
        .collect();
        let mut rule = Rule::from_item(&items[0]);
        assert_eq!(rule.season, Some(3));
        rule.codec = Codec::Avc;
        rule.quality = Quality::FullHd;
        rule.offer = Offer::Free;
        assert_eq!(rule.results(&items).len(), 2);
        rule.offer = Offer::Double;
        assert_eq!(rule.results(&items).len(), 1);
        rule.offer = Offer::Limited;
        assert_eq!(rule.results(&items).len(), 1);
        Arc::make_mut(&mut items[1]).promotion = Some(Promotion {
            free: true,
            until: Some(1),
            ..Default::default()
        });
        assert!(rule.results(&items).is_empty());
    }

    #[test]
    fn new_only_once_across_rules_sync_restart_and_adult_reclassification() {
        let mut state = RuleState::default();
        state.book.rules = vec![
            rule(),
            Rule {
                query: "sea".into(),
                ..Default::default()
            },
        ];
        let mut items = vec![episode(1, "Deep Sea S03E01")];
        assert_eq!(state.refresh(&items, &HashSet::new()), 0);
        assert!(state.matching(&items[0]));
        items.push(episode(2, "Deep Sea S03E02"));
        items.push(episode(3, "Deep Sea S03E03"));
        Arc::make_mut(&mut items[2]).kind = ADULT.into();
        let fresh = HashSet::from([items[1].id.clone(), items[2].id.clone()]);
        assert_eq!(state.refresh(&items, &fresh), 1);
        assert_eq!(state.unread(), 1);
        assert_eq!(state.refresh(&items, &fresh), 0);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.json");
        state.book.inbox[0].read = true;
        state.book.write(&path).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert!(
            !data.contains("PRIVATE") && !data.contains("https://") && !data.contains("S03E02")
        );
        assert!(validate_rules(data.as_bytes()));
        let mut restored = RuleState {
            book: Book::read(&path).unwrap(),
            ..Default::default()
        };
        assert_eq!(restored.refresh(&items, &fresh), 0);
        assert_eq!(restored.unread(), 0);
        Arc::make_mut(&mut items[1]).kind = ADULT.into();
        assert_eq!(restored.refresh(&items, &fresh), 0);
        assert!(restored.book.inbox.is_empty());
        assert!(!restored.matching(&items[1]));
    }

    #[test]
    fn pause_and_edits_never_turn_a_previous_batch_into_alerts() {
        let items = [episode(1, "Deep Sea")];
        let fresh = HashSet::from([items[0].id.clone()]);
        let mut state = RuleState::default();
        state.book.rules.push(Rule {
            paused: true,
            ..rule()
        });
        assert_eq!(state.refresh(&items, &fresh), 0);
        assert!(!state.matching(&items[0]));
        state.book.rules[0].paused = false;
        assert_eq!(state.refresh(&items, &fresh), 0);
        assert!(state.matching(&items[0]));
    }

    #[test]
    fn invalid_rules_and_sensitive_fields_cannot_be_imported() {
        for query in [
            "...",
            "  ",
            "https://example.org",
            "passkey=secret",
            "Token=secret",
        ] {
            let book = Book {
                rules: vec![Rule {
                    query: query.into(),
                    ..rule()
                }],
                inbox: vec![],
            };
            assert!(!validate_rules(&serde_json::to_vec(&book).unwrap()));
        }
        assert!(!validate_rules(
            br#"{"rules":[],"inbox":[{"id":"https://example.org","time":1,"read":false}]}"#
        ));
        assert!(!validate_rules(
            br#"{"rules":[],"inbox":[],"extra":"secret"}"#
        ));
        assert!(!validate_rules(
            br#"{"rules":[{"query":"abc","watched":8}],"inbox":[]}"#
        ));
        assert!(!validate_rules(b"bad json"));
    }
}
