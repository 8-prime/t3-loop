//! Time gating: only start new iterations inside configured local-time windows,
//! e.g. 01:00–08:00 every night, to use a subscription while it would sit idle.
//!
//! The schedule gates *starts* only. An iteration that is running when a window
//! closes is never interrupted; use `min_remaining_mins` to avoid starting work
//! shortly before a window closes.

use anyhow::{Result, anyhow, bail};
use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    /// IANA time zone the windows are expressed in, e.g. `Europe/Berlin`.
    #[serde(default = "utc")]
    pub timezone: String,
    /// Iterations may start while *any* window is open.
    pub windows: Vec<Window>,
    /// Don't start an iteration if the current window closes within this many
    /// minutes.
    #[serde(default)]
    pub min_remaining_mins: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    /// Local start time, `HH:MM`.
    pub start: String,
    /// Local end time, `HH:MM`. Earlier than `start` means the window crosses
    /// midnight (`22:00`–`06:00`).
    pub end: String,
    /// Days on which the window *starts* (`mon`…`sun`). Empty or omitted = every day.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<Day>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Day {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Day {
    fn weekday(self) -> Weekday {
        match self {
            Self::Mon => Weekday::Mon,
            Self::Tue => Weekday::Tue,
            Self::Wed => Weekday::Wed,
            Self::Thu => Weekday::Thu,
            Self::Fri => Weekday::Fri,
            Self::Sat => Weekday::Sat,
            Self::Sun => Weekday::Sun,
        }
    }
}

fn utc() -> String {
    "UTC".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Inside a window that closes at `closes_at`.
    Open { closes_at: DateTime<Utc> },
    /// Outside every window; the next one opens at `opens_at`.
    Closed { opens_at: Option<DateTime<Utc>> },
}

struct ParsedWindow {
    start: NaiveTime,
    end: NaiveTime,
    days: Vec<Weekday>,
}

impl Schedule {
    /// Reject malformed schedules up front so a typo can't silently stop a loop.
    pub fn validate(&self) -> Result<()> {
        self.parse().map(|_| ())
    }

    fn parse(&self) -> Result<(Tz, Vec<ParsedWindow>)> {
        let tz: Tz = self
            .timezone
            .parse()
            .map_err(|_| anyhow!("unknown time zone `{}`", self.timezone))?;
        if self.windows.is_empty() {
            bail!("schedule needs at least one window");
        }
        let windows = self
            .windows
            .iter()
            .map(|w| {
                let start = parse_time(&w.start)?;
                let end = parse_time(&w.end)?;
                if start == end {
                    bail!("window {}–{} is empty", w.start, w.end);
                }
                Ok(ParsedWindow {
                    start,
                    end,
                    days: w.days.iter().map(|d| d.weekday()).collect(),
                })
            })
            .collect::<Result<_>>()?;
        Ok((tz, windows))
    }

    pub fn gate(&self, now: DateTime<Utc>) -> Result<Gate> {
        let (tz, windows) = self.parse()?;
        let today = now.with_timezone(&tz).date_naive();
        let mut closes_at: Option<DateTime<Utc>> = None;
        let mut opens_at: Option<DateTime<Utc>> = None;

        // Yesterday covers windows crossing midnight; a week ahead covers any
        // day-of-week filter.
        for offset in -1..=7 {
            let day = today + Duration::days(offset);
            for w in &windows {
                if !w.days.is_empty() && !w.days.contains(&day.weekday()) {
                    continue;
                }
                let end_day = if w.end > w.start {
                    day
                } else {
                    day + Duration::days(1)
                };
                let start = resolve(&tz, day, w.start);
                let end = resolve(&tz, end_day, w.end);
                if start <= now && now < end {
                    closes_at = Some(closes_at.map_or(end, |c| c.max(end)));
                } else if start > now {
                    opens_at = Some(opens_at.map_or(start, |o| o.min(start)));
                }
            }
        }
        Ok(match closes_at {
            Some(closes_at) => Gate::Open { closes_at },
            None => Gate::Closed { opens_at },
        })
    }

    /// `None` when an iteration may start now, otherwise why not (for display).
    pub fn blocked_reason(&self, now: DateTime<Utc>) -> Result<Option<String>> {
        let tz: Tz = self.timezone.parse().map_err(|_| anyhow!("bad tz"))?;
        let local = |t: DateTime<Utc>| t.with_timezone(&tz).format("%a %H:%M %Z").to_string();
        Ok(match self.gate(now)? {
            Gate::Open { closes_at } => {
                let margin = Duration::minutes(self.min_remaining_mins as i64);
                (closes_at - now < margin).then(|| {
                    format!(
                        "schedule: window closes at {}, less than {} min left",
                        local(closes_at),
                        self.min_remaining_mins
                    )
                })
            }
            Gate::Closed { opens_at: Some(t) } => {
                Some(format!("schedule: waiting for next window at {}", local(t)))
            }
            Gate::Closed { opens_at: None } => Some("schedule: no upcoming window".into()),
        })
    }
}

fn parse_time(s: &str) -> Result<NaiveTime> {
    if s == "24:00" {
        return Ok(NaiveTime::from_hms_opt(23, 59, 59).expect("valid time"));
    }
    NaiveTime::parse_from_str(s, "%H:%M").map_err(|_| anyhow!("invalid time `{s}`, expected HH:MM"))
}

/// Local date + time → UTC, tolerating DST transitions: ambiguous times take the
/// earlier instant, times inside a spring-forward gap move to the first valid one.
fn resolve(tz: &Tz, date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    let mut naive = date.and_time(time);
    for _ in 0..4 {
        if let Some(t) = tz.from_local_datetime(&naive).earliest() {
            return t.with_timezone(&Utc);
        }
        naive += Duration::minutes(30);
    }
    Utc.from_utc_datetime(&date.and_time(time))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nightly(tz: &str) -> Schedule {
        Schedule {
            timezone: tz.into(),
            windows: vec![Window {
                start: "01:00".into(),
                end: "08:00".into(),
                days: vec![],
            }],
            min_remaining_mins: 0,
        }
    }

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn nightly_window_in_local_time() {
        let s = nightly("Europe/Berlin"); // UTC+1 in December
        assert_eq!(
            s.gate(at("2026-12-21T01:30:00Z")).unwrap(), // 02:30 Berlin
            Gate::Open {
                closes_at: at("2026-12-21T07:00:00Z")
            }
        );
        assert_eq!(
            s.gate(at("2026-12-21T12:00:00Z")).unwrap(), // 13:00 Berlin
            Gate::Closed {
                opens_at: Some(at("2026-12-22T00:00:00Z"))
            }
        );
        assert_eq!(
            s.gate(at("2026-12-21T07:00:00Z")).unwrap(), // 08:00 Berlin: end is exclusive
            Gate::Closed {
                opens_at: Some(at("2026-12-22T00:00:00Z"))
            }
        );
    }

    #[test]
    fn window_crossing_midnight() {
        let mut s = nightly("UTC");
        s.windows[0].start = "22:00".into();
        s.windows[0].end = "06:00".into();
        assert!(
            matches!(s.gate(at("2026-12-21T23:00:00Z")).unwrap(), Gate::Open { closes_at } if closes_at == at("2026-12-22T06:00:00Z"))
        );
        assert!(
            matches!(s.gate(at("2026-12-22T03:00:00Z")).unwrap(), Gate::Open { closes_at } if closes_at == at("2026-12-22T06:00:00Z"))
        );
        assert!(matches!(
            s.gate(at("2026-12-22T12:00:00Z")).unwrap(),
            Gate::Closed { .. }
        ));
    }

    #[test]
    fn day_filter_applies_to_window_start() {
        let mut s = nightly("UTC");
        s.windows[0].start = "22:00".into();
        s.windows[0].end = "06:00".into();
        s.windows[0].days = vec![Day::Fri, Day::Sat];
        // 2026-12-25 is a Friday. Friday night open, continuing into Saturday morning.
        assert!(matches!(
            s.gate(at("2026-12-25T23:00:00Z")).unwrap(),
            Gate::Open { .. }
        ));
        assert!(matches!(
            s.gate(at("2026-12-26T05:00:00Z")).unwrap(),
            Gate::Open { .. }
        ));
        // Sunday night is closed; the next window is Friday 2027-01-01 22:00.
        assert_eq!(
            s.gate(at("2026-12-27T23:00:00Z")).unwrap(),
            Gate::Closed {
                opens_at: Some(at("2027-01-01T22:00:00Z"))
            }
        );
    }

    #[test]
    fn margin_blocks_late_starts() {
        let mut s = nightly("UTC");
        s.min_remaining_mins = 60;
        assert!(
            s.blocked_reason(at("2026-12-21T06:00:00Z"))
                .unwrap()
                .is_none()
        );
        let r = s
            .blocked_reason(at("2026-12-21T07:30:00Z"))
            .unwrap()
            .unwrap();
        assert!(r.contains("less than 60 min"), "{r}");
    }

    #[test]
    fn dst_gap_is_tolerated() {
        // 2027-03-28 02:00–03:00 does not exist in Berlin.
        let mut s = nightly("Europe/Berlin");
        s.windows[0].start = "02:30".into();
        assert!(matches!(
            s.gate(at("2027-03-28T01:10:00Z")).unwrap(),
            Gate::Open { .. }
        ));
    }

    #[test]
    fn rejects_bad_input() {
        let mut s = nightly("Mars/Olympus");
        assert!(s.validate().is_err());
        s.timezone = "UTC".into();
        s.windows[0].end = "8am".into();
        assert!(s.validate().is_err());
        s.windows[0].end = "01:00".into();
        assert!(s.validate().is_err());
        s.windows.clear();
        assert!(s.validate().is_err());
    }
}
