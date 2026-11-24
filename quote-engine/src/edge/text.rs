//! The wire format for dates: `YYYY-MM-DD`, in the input, the data files and the output.

use std::fmt;

use time::Date;
use time::macros::format_description;

use crate::core::calendar::Day;

/// Parses `YYYY-MM-DD`, and only real dates.
pub fn day(s: &str) -> Option<Day> {
    Date::parse(s, format_description!("[year]-[month]-[day]")).ok().map(Day::from)
}

/// Prints a `Day` as `YYYY-MM-DD`. Fails past year 9999, which the format cannot hold.
pub struct Ymd(pub Day);

impl fmt::Display for Ymd {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let d = self.0.date().ok_or(fmt::Error)?;
        write!(f, "{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_dates_round_trip() {
        for s in ["1970-01-01", "2024-02-29", "2025-06-30", "2025-07-01", "2025-12-31"] {
            assert_eq!(Ymd(day(s).unwrap()).to_string(), s);
        }
    }

    #[test]
    fn rejects_what_is_not_a_real_date() {
        for s in ["2025-02-29", "2025-13-01", "2025-00-10", "2025-6-30", "2025/06/30", " 2025-06-30", "2025-06-30x"] {
            assert_eq!(day(s), None, "{s}");
        }
    }
}
