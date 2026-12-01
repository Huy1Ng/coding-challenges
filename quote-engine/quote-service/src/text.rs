//! The wire format for dates: `YYYY-MM-DD`, in the input, the data files and the output.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Deserializer};
use time::Date;
use time::macros::format_description;

/// Parses `YYYY-MM-DD`, and only real dates.
pub fn day(s: &str) -> Option<Date> {
    Date::parse(s, format_description!("[year]-[month]-[day]")).ok()
}

/// For serde (`deserialize_with`): a `YYYY-MM-DD` string as a real `Date`, in the input and every data file.
pub fn date<'de, D: Deserializer<'de>>(d: D) -> Result<Date, D::Error> {
    let s = <Cow<'de, str>>::deserialize(d)?;
    day(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s}")))
}

/// Prints a `Date` as `YYYY-MM-DD`.
pub struct Ymd(pub Date);

impl fmt::Display for Ymd {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Ymd(d) = self;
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
