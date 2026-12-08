use crate::models::{RotationMode, Settings};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_STARTS: [u16; 4] = [360, 720, 1020, 1200];
pub const TERMS: [[&str; 4]; 4] = [
    ["sunrise", "mountains", "forest", "nature"],
    ["landscape", "ocean", "nature", "clear sky"],
    ["sunset", "twilight", "landscape", "mountains"],
    ["night sky", "dark", "space", "night city"],
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Source {
    #[default]
    Automatic,
    Wallpaper(String),
    Collection(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cycle {
    pub starts: [u16; 4],
    pub sources: [Source; 4],
}

impl Default for Cycle {
    fn default() -> Self {
        Self {
            starts: DEFAULT_STARTS,
            sources: std::array::from_fn(|_| Source::Automatic),
        }
    }
}

impl Cycle {
    pub fn valid_starts(&self) -> bool {
        self.starts[3] < 1440 && self.starts.windows(2).all(|pair| pair[0] < pair[1])
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Window {
    pub active: usize,
    pub upcoming: usize,
    pub next_at: i64,
    #[serde(skip)]
    pub slot: i64,
}

pub fn local_window(cycle: &Cycle) -> Window {
    window(cycle, Local::now())
}

fn boundary<Tz: TimeZone>(tz: &Tz, day: NaiveDate, minute: u16) -> Option<i64> {
    let start = day.and_hms_opt(u32::from(minute / 60), u32::from(minute % 60), 0)?;
    // In a clock gap use the first real minute. In a fold use the earlier
    // occurrence so a boundary is crossed only once.
    (0..=180).find_map(|offset| {
        tz.from_local_datetime(&(start + Duration::minutes(offset)))
            .earliest()
            .map(|instant| instant.timestamp())
    })
}

fn window<Tz: TimeZone>(cycle: &Cycle, now: DateTime<Tz>) -> Window {
    let day = now.date_naive();
    let tz = now.timezone();
    let mut boundaries = BTreeMap::new();
    for offset in -1..=1 {
        let civil_day = day + Duration::days(offset);
        for (index, minute) in cycle.starts.iter().copied().enumerate() {
            if let Some(timestamp) = boundary(&tz, civil_day, minute) {
                // The civil period remains the same when a timezone change
                // moves its UTC boundary without changing the active period.
                let slot = i64::from(civil_day.num_days_from_ce()) * 1440 + i64::from(minute);
                boundaries.insert(timestamp, (index, slot));
            }
        }
    }
    let timestamp = now.timestamp();
    let (slot, active) = boundaries
        .range(..=timestamp)
        .next_back()
        .map(|(_, &(index, slot))| (slot, index))
        .unwrap_or((timestamp, 3));
    let (next_at, upcoming) = boundaries
        .range(timestamp + 1..)
        .next()
        .map(|(&when, &(index, _))| (when, index))
        .unwrap_or((timestamp + 3600, (active + 1) % 4));
    Window {
        active,
        upcoming,
        slot,
        next_at,
    }
}

pub fn status(settings: &Settings) -> Option<Window> {
    (settings.rotation_mode == RotationMode::Dynamic).then(|| local_window(&settings.cycle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, FixedOffset, LocalResult, NaiveDateTime, Timelike};

    #[test]
    fn crosses_midnight_and_jumps_directly_to_the_current_period() {
        let cycle = Cycle::default();
        let zone = FixedOffset::east_opt(19_800).unwrap();
        let at = |day, hour, minute| {
            zone.with_ymd_and_hms(2026, 12, day, hour, minute, 0)
                .unwrap()
        };
        let late = window(&cycle, at(7, 23, 59));
        let early = window(&cycle, at(8, 5, 59));
        assert_eq!((late.active, early.active, early.upcoming), (3, 3, 0));
        assert_eq!(late.slot, early.slot);
        assert_eq!(early.next_at, at(8, 6, 0).timestamp());
        assert_eq!(window(&cycle, at(8, 6, 0)).active, 0);
        assert_eq!(window(&cycle, at(8, 18, 42)).active, 2);
        assert_ne!(window(&cycle, at(9, 23, 59)).slot, late.slot);
    }

    #[test]
    fn timezone_change_in_same_civil_period_moves_the_deadline_without_repeating() {
        let cycle = Cycle::default();
        let west = FixedOffset::west_opt(3600).unwrap();
        let east = FixedOffset::east_opt(3600).unwrap();
        let observed = west
            .with_ymd_and_hms(2026, 12, 7, 8, 0, 0)
            .single()
            .unwrap();
        let first = window(&cycle, observed);
        let second = window(&cycle, observed.with_timezone(&east));
        assert_eq!(first.active, second.active);
        assert_eq!(first.slot, second.slot);
        assert_ne!(first.next_at, second.next_at);
    }

    #[derive(Clone)]
    struct ClockWithDst;

    impl TimeZone for ClockWithDst {
        type Offset = FixedOffset;

        fn from_offset(_: &Self::Offset) -> Self {
            Self
        }

        fn offset_from_local_date(&self, day: &NaiveDate) -> LocalResult<Self::Offset> {
            self.offset_from_local_datetime(&day.and_hms_opt(12, 0, 0).unwrap())
        }
        fn offset_from_local_datetime(&self, local: &NaiveDateTime) -> LocalResult<Self::Offset> {
            let standard = FixedOffset::west_opt(5 * 3600).unwrap();
            let summer = FixedOffset::west_opt(4 * 3600).unwrap();
            match (local.month(), local.hour()) {
                (3, 2) => LocalResult::None,
                (3, 3..) | (11, 0) => LocalResult::Single(summer),
                (11, 1) => LocalResult::Ambiguous(summer, standard),
                _ => LocalResult::Single(standard),
            }
        }
        fn offset_from_utc_date(&self, day: &NaiveDate) -> Self::Offset {
            self.offset_from_utc_datetime(&day.and_hms_opt(12, 0, 0).unwrap())
        }
        fn offset_from_utc_datetime(&self, utc: &NaiveDateTime) -> Self::Offset {
            let summer = matches!((utc.month(), utc.hour()), (3, 7..) | (11, ..=5));
            FixedOffset::west_opt(if summer { 4 * 3600 } else { 5 * 3600 }).unwrap()
        }
    }

    #[test]
    fn clock_gap_uses_first_valid_minute_and_fold_keeps_one_slot() {
        let tz = ClockWithDst;
        let mut cycle = Cycle {
            starts: [150, 720, 1020, 1200],
            ..Cycle::default()
        };
        let before = tz.with_ymd_and_hms(2026, 3, 8, 1, 59, 0).single().unwrap();
        let after = tz.with_ymd_and_hms(2026, 3, 8, 3, 0, 0).single().unwrap();
        assert_eq!(window(&cycle, before).next_at, after.timestamp());
        assert_eq!(window(&cycle, after).active, 0);
        cycle.starts[0] = 90;
        let first = tz
            .with_ymd_and_hms(2026, 11, 1, 1, 45, 0)
            .earliest()
            .unwrap();
        let second = tz.with_ymd_and_hms(2026, 11, 1, 1, 15, 0).latest().unwrap();
        assert_eq!(window(&cycle, first).slot, window(&cycle, second).slot);
        assert_eq!(window(&cycle, second).active, 0);
    }
}
