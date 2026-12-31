//! Local work identities, release ranking and browsing history.
use crate::{
    app::{Desk, Page},
    feed::{ADULT, Item},
    preferences::Preferences,
    store::Library,
};
use chrono::{Datelike, Local};
use gpui::{App, Context, ScrollStrategy, Window};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub fn today(time: i64) -> bool {
    chrono::DateTime::from_timestamp(time, 0).is_some_and(|t| {
        let local = t.with_timezone(&Local);
        local.num_days_from_ce() == Local::now().num_days_from_ce()
    })
}
pub fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn episode_number(code: &str) -> String {
    let value = code.to_ascii_uppercase();
    if let Some((season, episode)) = value.strip_prefix('S').and_then(|s| s.split_once('E'))
        && let (Ok(s), Ok(e)) = (season.parse::<u16>(), episode.parse::<u16>())
    {
        return format!("S{s:02}E{e:02}");
    }
    value
}

fn comparable(item: &Item) -> bool {
    match item.kind.as_str() {
        "电影" | "纪录片" => true,
        "动漫" | "剧集" | "综艺" => !item.meta.season.is_empty(),
        _ => false,
    }
}

fn identifiers(item: &Item) -> Vec<String> {
    if !comparable(item) {
        return vec![];
    }
    let m = &item.meta;
    let prefix = format!("{}:{}:", item.kind, episode_number(&m.season));
    let mut keys = Vec::with_capacity(3);
    if !m.imdb_id.is_empty() {
        keys.push(format!("{prefix}imdb:{}", m.imdb_id));
    }
    if !m.douban_id.is_empty() {
        keys.push(format!("{prefix}db:{}", m.douban_id));
    }
    // Releases for individual episodes often omit the series year. A matching
    // episode code can substitute for it only when both years are absent.
    if (!m.year.is_empty() || m.season.contains('E')) && !m.name.is_empty() {
        let name = normalize(&m.name);
        if !name.is_empty() {
            keys.push(format!("{prefix}name:{name}:{}", m.year));
        }
    }
    keys
}

pub fn same_release(a: &Item, b: &Item) -> bool {
    if a.kind != b.kind
        || episode_number(&a.meta.season) != episode_number(&b.meta.season)
        || !comparable(a)
    {
        return false;
    }
    let (x, y) = (&a.meta, &b.meta);
    for (left, right) in [(&x.imdb_id, &y.imdb_id), (&x.douban_id, &y.douban_id)] {
        if !left.is_empty() && !right.is_empty() && left != right {
            return false;
        }
    }
    let keys = identifiers(a);
    identifiers(b).iter().any(|k| keys.contains(k))
}

pub fn score(item: &Item) -> u64 {
    item.meta
        .score()
        .and_then(|(_, v)| v.parse::<f32>().ok())
        .map_or(0, |v| (v * 100.) as u64)
}

fn rank(item: &Item, prefs: &Preferences) -> (bool, bool, u64, u64, i64) {
    let fit = prefs.limit_gb == 0
        || (item.size > 0 && item.size <= prefs.limit_gb.saturating_mul(1 << 30));
    let quality = match item.quality() {
        "8K" => 4,
        "4K" => 3,
        "1080p" => 2,
        "720p" => 1,
        _ => 0,
    };
    let priority = match prefs.quality {
        1 => (quality == 3) as u64 * 10 + quality,
        2 => (quality == 2) as u64 * 10 + quality,
        _ => quality,
    };
    (
        fit,
        item.seeds != Some(0),
        priority * 20 + item.seeds.unwrap_or(0).min(100) / 4,
        item.seeds.unwrap_or(0),
        item.time,
    )
}

#[derive(Default)]
pub struct Timeline {
    pub dates: HashMap<String, (i64, i64)>,
    pub tab: usize,
}
impl Desk {
    pub fn today_matches(&self, tab: usize, i: &Item) -> bool {
        if i.kind == ADULT {
            return false;
        }
        let (first, updated) = self
            .timeline
            .dates
            .get(&i.id)
            .copied()
            .unwrap_or((i.time, i.time));
        match tab {
            1 => today(first),
            2 => today(updated) && updated > first && self.library.stars.contains_key(&i.id),
            3 => today(first) && self.rules.matching(i),
            _ => today(i.time),
        }
    }
}
#[derive(Default)]
pub struct Catalog {
    day: chrono::NaiveDate,
    expires: Option<i64>,
    by_id: HashMap<String, usize>,
    groups: Vec<Vec<Arc<Item>>>,
    pub today: usize,
    pub free: usize,
    pub picks: Vec<Arc<Item>>,
}
impl Catalog {
    pub fn build(items: &[Arc<Item>], library: &Library) -> Self {
        let mut index = Self {
            day: Local::now().date_naive(),
            ..Default::default()
        };
        let now = chrono::Utc::now().timestamp();
        let mut seen = HashMap::<String, Vec<usize>>::new();
        for item in items.iter().filter(|i| i.kind != ADULT) {
            if today(item.time) {
                index.today += 1;
            }
            if let Some(until) = item.promotion.and_then(|p| p.until).filter(|&t| t > now) {
                index.expires = Some(index.expires.map_or(until, |v| v.min(until)));
            }
            if item.is_free() {
                index.free += 1;
            }
            let keys = identifiers(item);
            if keys.is_empty() {
                continue;
            }
            // Do not bridge conflicting provider IDs through a title-only hit.
            let group = keys
                .iter()
                .filter_map(|k| seen.get(k))
                .flatten()
                .copied()
                .find(|&n| {
                    index.groups[n]
                        .iter()
                        .all(|existing| same_release(item, existing))
                })
                .unwrap_or_else(|| {
                    index.groups.push(vec![]);
                    index.groups.len() - 1
                });
            for k in keys {
                let candidates = seen.entry(k).or_default();
                if !candidates.contains(&group) {
                    candidates.push(group);
                }
            }
            index.by_id.insert(item.id.clone(), group);
            index.groups[group].push(item.clone());
        }
        for group in &mut index.groups {
            group.sort_by_cached_key(|i| std::cmp::Reverse(rank(i, &library.prefs)));
        }
        index.recommend(items, library);
        index
    }
    pub fn stale(&self) -> bool {
        self.day != Local::now().date_naive()
            || self
                .expires
                .is_some_and(|t| t <= chrono::Utc::now().timestamp())
    }
    pub fn versions(&self, id: &str) -> &[Arc<Item>] {
        self.by_id
            .get(id)
            .map(|&idx| self.groups[idx].as_slice())
            .unwrap_or_default()
    }
    pub fn distinct(&self, items: &mut Vec<Arc<Item>>) {
        let mut groups = HashSet::new();
        items.retain(|i| self.by_id.get(&i.id).is_none_or(|g| groups.insert(*g)));
    }
    fn recommend(&mut self, items: &[Arc<Item>], library: &Library) {
        let mut interests = HashMap::<String, u64>::new();
        let mut watched = HashSet::new();
        for (item, weight) in library.favorites(false).map(|i| (i, 4)).chain(
            items
                .iter()
                .filter(|i| library.browsed.iter().take(25).any(|id| *id == i.id))
                .map(|i| (i, 1)),
        ) {
            if item.kind == ADULT || item.id.starts_with("demo-") {
                continue;
            }
            for key in traits(item) {
                *interests.entry(key).or_default() += weight;
            }
            if let Some(group) = self.by_id.get(&item.id) {
                watched.insert(*group);
            }
        }
        let mut picks: Vec<_> = items
            .iter()
            .filter(|i| {
                i.kind != ADULT
                    && !library.stars.contains_key(&i.id)
                    && !library.sent.contains_key(&i.id)
                    && !self.by_id.get(&i.id).is_some_and(|g| watched.contains(g))
            })
            .cloned()
            .collect();
        picks.sort_by_cached_key(|i| {
            let affinity = traits(i)
                .iter()
                .map(|k| interests.get(k).copied().unwrap_or(0))
                .sum::<u64>();
            std::cmp::Reverse((affinity, score(i), rank(i, &library.prefs)))
        });
        self.distinct(&mut picks);
        picks.truncate(36);
        self.picks = picks;
    }
}

fn traits(i: &Item) -> Vec<String> {
    let mut keys = vec![format!("kind:{}", i.kind)];
    for (field, value) in [
        ("genre", &i.meta.genre),
        ("director", &i.meta.director),
        ("country", &i.meta.country),
    ] {
        for term in value
            .split(['/', '、', ' ', ',', '，', '|'])
            .filter(|t| !t.is_empty())
            .take(4)
        {
            keys.push(format!("{field}:{}", term.to_lowercase()));
        }
    }
    keys
}

impl Desk {
    pub fn grid_columns(&self, width: f32) -> usize {
        let area = width - 204. - 314. - 12.;
        (area
            / if self.library.prefs.compact {
                122.
            } else {
                158.
            })
        .floor()
        .clamp(2., 12.) as usize
    }
    pub fn reindex(&mut self, cx: &mut Context<Self>) {
        self.catalog = Catalog::build(&self.items, &self.library);
        self.nas.refresh_basket(&self.items, self.adult);
        self.check_rules(cx);
        self.rebuild(cx);
    }
    pub fn recommend(&mut self) {
        self.catalog.recommend(&self.items, &self.library);
    }
    pub fn record_view(&mut self, id: &str) {
        if self.locked
            || !self.library.prefs.history
            || !self.items.iter().any(|i| i.id == id && i.kind != ADULT)
        {
            return;
        }
        if self
            .library
            .browsed
            .first()
            .is_some_and(|first| first == id)
        {
            return;
        }
        self.library.browsed.retain(|e| e != id);
        self.library.browsed.insert(0, id.into());
        self.library.browsed.truncate(200);
        if self.library.save().is_err() {
            self.flash("无法保存浏览记录", true);
        }
    }
    pub fn matches_section(&self, item: &Item) -> bool {
        match &self.page {
            Page::Free => item.kind != ADULT && item.is_free(),
            Page::Today => self.today_matches(self.timeline.tab, item),
            Page::History => item.kind != ADULT && self.library.browsed.contains(&item.id),
            Page::Library => item.kind != ADULT && self.media.find(item).is_some(),
            Page::Versions(id) => self
                .catalog
                .versions(id)
                .iter()
                .any(|entry| entry.id == item.id),
            _ => true,
        }
    }
    pub fn arrange_section(&mut self) {
        match &self.page {
            Page::History => self
                .visible
                .sort_by_cached_key(|i| self.library.browsed.iter().position(|id| id == &i.id)),
            Page::Versions(id) => {
                let versions = self.catalog.versions(id);
                self.visible
                    .sort_by_cached_key(|i| versions.iter().position(|v| v.id == i.id));
            }
            Page::All | Page::Today | Page::Site(_) | Page::Free | Page::Library
                if self.library.prefs.group =>
            {
                self.catalog.distinct(&mut self.visible)
            }
            _ => {}
        }
    }
    pub fn reveal_item(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.desktop.shield {
            return;
        }
        let live = self.items.iter().find(|i| i.id == id);
        let Some(item) = live.or_else(|| self.library.stars.get(id).map(|f| &f.item)) else {
            return;
        };
        if item.kind == ADULT {
            return;
        }
        let to = if live.is_none() {
            Page::Stars
        } else if self.library.prefs.group && self.catalog.versions(id).len() > 1 {
            Page::Versions(id.into())
        } else {
            Page::All
        };
        self.hide();
        self.navigate(to, w, cx);
        if let Some(n) = self.visible.iter().position(|i| i.id == id) {
            self.selected = id.into();
            self.fresh.remove(id);
            self.covers.select_gallery(id);
            self.record_view(id);
            self.scroll.scroll_to_item_strict(
                if self.library.grid && !matches!(self.page, Page::Versions(_)) {
                    n / self.grid_columns(f32::from(w.viewport_size().width))
                } else {
                    n
                },
                ScrollStrategy::Center,
            );
        }
        cx.notify();
    }
    pub fn section_change(&mut self, cx: &App) {
        self.catalog = Catalog::build(&self.items, &self.library);
        self.reset_view(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn video(id: &str, imdb: &str, episode: &str) -> Arc<Item> {
        let mut i = Item {
            id: id.into(),
            kind: "剧集".into(),
            ..Default::default()
        };
        let m = Arc::make_mut(&mut i.meta);
        m.name = "Orbits".into();
        m.year = "2025".into();
        m.imdb_id = imdb.into();
        m.season = episode.into();
        Arc::new(i)
    }
    #[test]
    fn demo_editions_can_be_compared_without_network_or_downloads() {
        let items = crate::feed::samples()
            .into_iter()
            .map(Arc::new)
            .collect::<Vec<_>>();
        let index = Catalog::build(&items, &Library::default());
        assert_eq!(index.versions("demo-1").len(), 3);
        assert_eq!(index.versions("demo-2").len(), 1);
        assert_eq!(index.free, 2);
        assert!(
            items
                .iter()
                .all(|i| i.url.is_none() && i.meta.poster.is_empty())
        );
        let mut lib = Library::default();
        lib.prefs.quality = 2;
        let index = Catalog::build(&items, &lib);
        assert_eq!(index.versions("demo-1")[0].quality(), "1080p");
    }

    #[test]
    fn previously_saved_genres_influence_local_picks_without_showing_the_favorite() {
        let mut items = vec![
            video("first", "tt1234", "S01E02"),
            video("second", "tt2345", "S01E03"),
            video("liked", "tt3234", "S02E01"),
        ];
        for item in &mut items[1..] {
            Arc::make_mut(&mut Arc::make_mut(item).meta).genre = "喜剧".into();
        }
        let mut lib = Library::default();
        lib.stars
            .insert("liked".into(), crate::store::Favorite::new(&items[2], 1));
        let index = Catalog::build(&items, &lib);
        assert_eq!(index.picks[0].id, "second");
        assert!(index.picks.iter().all(|i| i.id != "liked"));
    }
    #[test]
    fn editions_do_not_merge_other_episodes_or_conflicting_ids() {
        let mut items = vec![
            video("a", "tt1234", "S01E02"),
            video("b", "", "S01E02"),
            video("c", "tt0999", "S01E02"),
            video("d", "tt1234", "S01E03"),
        ];
        let index = Catalog::build(&items, &Library::default());
        assert_eq!(index.versions("a").len(), 2);
        index.distinct(&mut items);
        assert_eq!(items.len(), 3);
    }
    #[test]
    fn rollover_and_promotion_expiry_invalidate_local_sections() {
        let mut index = Catalog::build(&[], &Library::default());
        assert!(!index.stale());
        index.expires = Some(chrono::Utc::now().timestamp() - 1);
        assert!(index.stale());
        index.expires = None;
        index.day = Local::now().date_naive().pred_opt().unwrap();
        assert!(index.stale());
        assert_eq!(episode_number("s1e8"), "S01E08");
    }

    #[test]
    fn quality_budget_and_recommendations_exclude_private_content() {
        let mut items = vec![
            video("a", "tt1234", "S01E02"),
            video("b", "", "S01E02"),
            video("c", "tt3333", "S01E04"),
        ];
        let a = Arc::make_mut(&mut items[0]);
        a.size = 60 << 30;
        a.title = "2160P".into();
        let b = Arc::make_mut(&mut items[1]);
        b.size = 10 << 30;
        b.title = "1080p".into();
        Arc::make_mut(&mut items[2]).kind = ADULT.into();
        let mut lib = Library::default();
        lib.prefs.limit_gb = 30;
        let index = Catalog::build(&items, &lib);
        assert_eq!(index.versions("a")[0].id, "b");
        assert!(index.picks.iter().all(|i| i.kind != ADULT));
    }
}
