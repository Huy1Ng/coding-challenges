//! Civil dates and dated boards.

use std::fmt;
use std::ops::Add;

/// A civil date, stored as days since 1970-01-01. No time zone, no clock.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Day(i32);

/// A count of days, added to a `Day`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub struct Days(pub u32);

impl Day {
    /// Parses `YYYY-MM-DD`, and only real dates.
    pub fn parse(s: &str) -> Option<Day> {
        let b = s.as_bytes();
        let shape = b.len() == 10
            && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() });
        if !shape {
            return None;
        }
        let num = |from: usize, to: usize| s[from..to].parse::<u32>().ok();
        let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
        if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
            return None;
        }
        Some(Day(days_from_civil(y as i32, m, d)))
    }

    pub fn next(self) -> Day {
        Day(self.0 + 1)
    }
}

impl Add<Days> for Day {
    type Output = Day;
    fn add(self, d: Days) -> Day {
        Day(self.0 + d.0 as i32)
    }
}

impl Add for Days {
    type Output = Days;
    fn add(self, d: Days) -> Days {
        Days(self.0 + d.0)
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (y, m, d) = civil_from_days(self.0);
        write!(f, "{y:04}-{m:02}-{d:02}")
    }
}

/// Boards keyed by start day. A board applies from its day until the next board.
#[derive(Debug)]
pub struct Timeline<T> {
    boards: Vec<(Day, T)>, // non-empty, days strictly increasing
}

impl<T> Timeline<T> {
    /// Sorts the boards; fails if there are none or two share a day.
    pub fn new(mut boards: Vec<(Day, T)>) -> Option<Self> {
        boards.sort_by_key(|(d, _)| *d);
        let ok = !boards.is_empty() && boards.windows(2).all(|w| w[0].0 < w[1].0);
        ok.then_some(Timeline { boards })
    }

    pub fn first_day(&self) -> Day {
        self.boards[0].0
    }

    /// The latest board on or before `day`. The one lookup behind fuel and capacity.
    pub fn at(&self, day: Day) -> Option<&T> {
        let after = self.boards.partition_point(|(d, _)| *d <= day);
        after.checked_sub(1).map(|i| &self.boards[i].1)
    }
}

// Howard Hinnant's civil calendar algorithms (proleptic Gregorian).

fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u32;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i32 - 719_468
}

fn civil_from_days(z: i32) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe as i32 + era * 400 + i32::from(m <= 2), m, d)
}

fn days_in_month(y: u32, m: u32) -> u32 {
    match m {
        2 if y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Day {
        Day::parse(s).unwrap()
    }

    #[test]
    fn parses_and_prints_real_dates_only() {
        for s in ["1970-01-01", "2024-02-29", "2025-06-30", "2025-07-01", "2025-12-31"] {
            assert_eq!(day(s).to_string(), s);
        }
        for s in ["2025-02-29", "2025-13-01", "2025-00-10", "2025-6-30", "+025-06-30", "2025/06/30"] {
            assert_eq!(Day::parse(s), None, "{s}");
        }
        assert_eq!(day("2025-06-30").next(), day("2025-07-01"));
        assert_eq!(day("2025-09-08") + Days(6), day("2025-09-14"));
    }

    #[test]
    fn timeline_takes_latest_board_on_or_before() {
        let t = Timeline::new(vec![(day("2025-07-03"), 'b'), (day("2025-06-26"), 'a')]).unwrap();
        assert_eq!(t.at(day("2025-06-25")), None);
        assert_eq!(t.at(day("2025-06-26")), Some(&'a'));
        assert_eq!(t.at(day("2025-07-02")), Some(&'a'));
        assert_eq!(t.at(day("2025-07-03")), Some(&'b'));
        assert!(Timeline::<()>::new(vec![]).is_none());
        assert!(Timeline::new(vec![(day("2025-07-03"), 1), (day("2025-07-03"), 2)]).is_none());
    }
}
