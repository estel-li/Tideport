//! Local wall-clock deadlines also cover Mac sleep. One in-flight request per
//! feed, no catch-up bursts. Replacing a feed invalidates outstanding responses.
use chrono::{Local, TimeZone};
use std::collections::HashMap;

pub const CHOICES: [u16; 6] = [5, 15, 30, 60, 120, 0];
pub fn interval(minutes: u16) -> String {
    match minutes {
        0 => "手动".into(),
        60 | 120 => format!("{} 小时", minutes / 60),
        n => format!("{n} 分钟"),
    }
}
pub fn clock(t: i64) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_else(|| "—".into())
}
#[derive(Default, Clone)]
pub struct State {
    pub next: Option<i64>,
    pub last: Option<i64>,
    pub error: Option<String>,
    pending: Option<u64>,
    failures: u32,
}
impl State {
    pub fn loading(&self) -> bool {
        self.pending.is_some()
    }
    fn reset_deadline(&mut self, now: i64, minutes: u16) {
        let delay = (minutes.max(5) as i64 * 60 * (1 << self.failures.saturating_sub(1).min(3)))
            .min(6 * 3600);
        self.next = (minutes != 0).then_some(now + delay);
    }
}

#[derive(Default)]
pub struct Schedule {
    states: HashMap<String, State>,
    serial: u64,
}
impl Schedule {
    pub fn state(&self, label: &str) -> Option<&State> {
        self.states.get(label)
    }
    pub fn restore(&mut self, label: &str, last: i64) {
        self.states.entry(label.to_owned()).or_default().last = Some(last);
    }
    pub fn current(&self, label: &str, token: u64) -> bool {
        self.states
            .get(label)
            .is_some_and(|s| s.pending == Some(token))
    }
    pub fn active(&self) -> bool {
        self.states.values().any(State::loading)
    }
    pub fn forget(&mut self, label: &str) {
        self.states.remove(label);
    }
    pub fn begin(&mut self, label: &str, now: i64, manual: bool) -> Option<u64> {
        let s = self.states.entry(label.to_owned()).or_default();
        if s.pending.is_some() || (!manual && s.next.is_none_or(|t| t > now)) {
            return None;
        }
        self.serial += 1;
        s.pending = Some(self.serial);
        Some(self.serial)
    }
    pub fn reschedule(&mut self, label: &str, minutes: u16, now: i64) {
        self.states
            .entry(label.into())
            .or_default()
            .reset_deadline(now, minutes)
    }
    pub fn complete(
        &mut self,
        label: &str,
        token: u64,
        minutes: u16,
        now: i64,
        error: Option<String>,
    ) -> bool {
        let Some(s) = self.states.get_mut(label) else {
            return false;
        };
        if s.pending != Some(token) {
            return false;
        }
        s.pending = None;
        s.error = error;
        if s.error.is_some() {
            s.failures = s.failures.saturating_add(1)
        } else {
            s.last = Some(now);
            s.failures = 0
        }
        s.reset_deadline(now, minutes);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_intervals_and_sleep() {
        let mut p = Schedule::default();
        let a = p.begin("a", 10, true).unwrap();
        let b = p.begin("b", 10, true).unwrap();
        assert!(p.begin("b", 20, true).is_none());
        assert!(p.complete("a", a, 5, 10, None));
        assert!(p.begin("a", 309, false).is_none());
        let another = p.begin("a", 310, false).unwrap();
        p.complete("a", another, 5, 312, None);
        p.complete("b", b, 0, 315, None);
        assert!(p.begin("b", 60000, false).is_none());
        let fresh = p.begin("a", 60000, false).unwrap();
        assert!(p.begin("a", 60000, false).is_none());
        p.complete("a", fresh, 5, 60001, None);
        assert_eq!(p.state("a").unwrap().next, Some(60301));
    }
    #[test]
    fn stale_responses_and_backoff() {
        let mut p = Schedule::default();
        let token = p.begin("a", 0, true).unwrap();
        p.forget("a");
        let new = p.begin("a", 10, true).unwrap();
        assert!(!p.complete("a", token, 5, 0, None));
        assert!(p.complete("a", new, 5, 15, Some("offline".into())));
        let retry = p.begin("a", 315, false).unwrap();
        p.complete("a", retry, 5, 320, Some("offline".into()));
        assert_eq!(p.state("a").unwrap().next, Some(920));
        p.reschedule("a", 0, 400);
        assert!(p.state("a").unwrap().next.is_none());
    }
    #[test]
    fn old_profiles_still_load() {
        let s: crate::store::Settings = serde_json::from_str(
            r#"{"feeds":[{"label":"test","url":"https://example.org"}],"qb":null}"#,
        )
        .unwrap();
        assert_eq!(s.feeds[0].minutes, 15);
        assert!(!s.feeds[0].no_art);
    }
}
