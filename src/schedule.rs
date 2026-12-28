//! When the backup runs by itself. macOS starts us every few minutes; this
//! says whether a moment has passed since the last good run. A Mac that slept
//! at that moment catches up when it wakes.

use rustic_core::jiff::civil::{Date, DateTime, Time, Weekday};
use rustic_core::jiff::{tz::TimeZone, Timestamp, ToSpan};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Every {
    Hour,
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    pub every: Every,
    pub hour: i8,
    pub minute: i8,
    /// 1 is Monday, 7 is Sunday.
    pub weekday: i8,
    /// 1 to 31. In a shorter month its last day.
    pub day: i8,
}

impl Default for Schedule {
    fn default() -> Self {
        Schedule {
            every: Every::Day,
            hour: 10,
            minute: 0,
            weekday: 1,
            day: 1,
        }
    }
}

impl Schedule {
    /// Nothing outside of a clock and a calendar.
    pub fn tidy(mut self) -> Self {
        self.hour = self.hour.clamp(0, 23);
        self.minute = self.minute.clamp(0, 59);
        self.weekday = self.weekday.clamp(1, 7);
        self.day = self.day.clamp(1, 31);
        self
    }

    fn on(&self, d: Date) -> DateTime {
        d.to_datetime(Time::constant(self.hour, self.minute, 0, 0))
    }
    fn month(&self, d: Date) -> DateTime {
        let first = d.first_of_month();
        self.on(first.saturating_add(i64::from(self.day.min(d.days_in_month()) - 1).days()))
    }

    /// The moments around `now`: the last one that has come, and the next.
    fn around(&self, now: DateTime) -> (DateTime, DateTime) {
        let d = now.date();
        let all: Vec<DateTime> = match self.every {
            Every::Hour => {
                let h = d.to_datetime(Time::constant(now.hour(), self.minute, 0, 0));
                (-1..=1).map(|n: i64| h.saturating_add(n.hours())).collect()
            }
            Every::Day => (-1..=1)
                .map(|n: i64| self.on(d.saturating_add(n.days())))
                .collect(),
            Every::Week => {
                let want = Weekday::from_monday_one_offset(self.weekday).unwrap_or(Weekday::Monday);
                let this = d.saturating_sub(i64::from(d.weekday().since(want)).days());
                (-1..=1)
                    .map(|n: i64| self.on(this.saturating_add((7 * n).days())))
                    .collect()
            }
            Every::Month => {
                let first = d.first_of_month();
                (-1..=1)
                    .map(|n: i64| self.month(first.saturating_add(n.months())))
                    .collect()
            }
        };
        let last = all.iter().rfind(|t| **t <= now).copied().unwrap_or(all[0]);
        let next = all.iter().find(|t| **t > now).copied().unwrap_or(all[2]);
        (last, next)
    }

    /// Whether a run is wanted, when the last good one was at `last`.
    pub fn due(&self, last: i64, now: i64, zone: &TimeZone) -> bool {
        last == 0 || last < self.moments(now, zone).0
    }

    /// The last and the next moment, seconds since 1970.
    pub fn moments(&self, now: i64, zone: &TimeZone) -> (i64, i64) {
        let here = zone.to_datetime(Timestamp::from_second(now).unwrap_or_default());
        let (a, b) = self.around(here);
        let back = |t: DateTime| zone.to_timestamp(t).map_or(now, |t| t.as_second());
        (back(a), back(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(zone: &TimeZone, t: &str) -> i64 {
        zone.to_timestamp(t.parse::<DateTime>().unwrap())
            .unwrap()
            .as_second()
    }
    fn check(s: &Schedule, now: &str, last: &str, next: &str) {
        let z = TimeZone::fixed(rustic_core::jiff::tz::Offset::from_seconds(19800).unwrap());
        assert_eq!(
            s.moments(at(&z, now), &z),
            (at(&z, last), at(&z, next)),
            "{s:?} at {now}"
        );
    }

    #[test]
    fn hours_days_weeks_and_months() {
        let s = |every, hour, minute, weekday, day| Schedule {
            every,
            hour,
            minute,
            weekday,
            day,
        };
        let h = s(Every::Hour, 0, 30, 1, 1);
        check(
            &h,
            "2026-12-28T17:29",
            "2026-12-28T16:30",
            "2026-12-28T17:30",
        );
        check(
            &h,
            "2026-12-31T23:45",
            "2026-12-31T23:30",
            "2027-01-01T00:30",
        );
        let d = s(Every::Day, 9, 15, 1, 1);
        check(
            &d,
            "2026-12-28T09:14",
            "2026-12-27T09:15",
            "2026-12-28T09:15",
        );
        check(
            &d,
            "2026-12-28T09:15",
            "2026-12-28T09:15",
            "2026-12-29T09:15",
        );
        // The 28th is a Monday.
        let w = s(Every::Week, 9, 0, 1, 1);
        check(
            &w,
            "2026-12-28T08:00",
            "2026-12-21T09:00",
            "2026-12-28T09:00",
        );
        check(
            &w,
            "2026-12-28T10:00",
            "2026-12-28T09:00",
            "2027-01-04T09:00",
        );
        let w = s(Every::Week, 9, 0, 7, 1);
        check(
            &w,
            "2026-12-28T10:00",
            "2026-12-27T09:00",
            "2027-01-03T09:00",
        );
        // The 31st in months that have none.
        let m = s(Every::Month, 9, 0, 1, 31);
        check(
            &m,
            "2027-02-10T10:00",
            "2027-01-31T09:00",
            "2027-02-28T09:00",
        );
        check(
            &m,
            "2027-02-28T10:00",
            "2027-02-28T09:00",
            "2027-03-31T09:00",
        );
        check(
            &m,
            "2027-03-31T08:00",
            "2027-02-28T09:00",
            "2027-03-31T09:00",
        );
    }

    #[test]
    fn a_mac_that_slept_catches_up_once() {
        let z = TimeZone::UTC;
        let s = Schedule::default();
        let t = |x| at(&z, x);
        assert!(s.due(0, t("2026-12-28T05:00"), &z), "never yet: at once");
        assert!(!s.due(t("2026-12-27T10:05"), t("2026-12-28T09:59"), &z));
        assert!(s.due(t("2026-12-27T10:05"), t("2026-12-28T14:00"), &z));
        assert!(!s.due(t("2026-12-28T14:00"), t("2026-12-28T14:05"), &z));
        // Done by hand early in the day: the set time still comes.
        assert!(s.due(t("2026-12-28T08:00"), t("2026-12-28T10:00"), &z));
    }

    #[test]
    fn odd_numbers_do_no_harm() {
        let s = Schedule {
            every: Every::Month,
            hour: 99,
            minute: -4,
            weekday: 0,
            day: 77,
        }
        .tidy();
        assert_eq!((s.hour, s.minute, s.weekday, s.day), (23, 0, 1, 31));
        s.moments(0, &TimeZone::UTC);
    }
}
