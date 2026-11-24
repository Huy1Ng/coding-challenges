//! One input line as serde sees it. Strings borrow from the line where they can.

use std::borrow::Cow;
use std::num::NonZeroU64;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::core::calendar::Day;

#[derive(Deserialize)]
pub struct RawOrder<'a> {
    #[serde(borrow)]
    pub order_id: Cow<'a, str>,
    #[serde(deserialize_with = "day")]
    pub created_at: Day, // spec 2.7: always a real date
    #[serde(borrow)]
    pub from: RawAddress<'a>,
    #[serde(borrow)]
    pub to: RawAddress<'a>,
    // Nothing is promised about these: the input checks decide. JSON null → None.
    #[serde(default)]
    pub weight_g: Option<Value>,
    #[serde(default)]
    pub length_cm: Option<Value>,
    #[serde(default)]
    pub width_cm: Option<Value>,
    #[serde(default)]
    pub height_cm: Option<Value>,
}

#[derive(Deserialize)]
pub struct RawAddress<'a> {
    #[serde(borrow)]
    pub province: Cow<'a, str>,
    #[serde(borrow, default)]
    district: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    ward: Option<Cow<'a, str>>,
}

impl RawAddress<'_> {
    /// Absent and empty both mean "no district" (spec 2.4).
    pub fn district(&self) -> Option<&str> {
        self.district.as_deref().filter(|d| !d.is_empty())
    }

    pub fn ward(&self) -> Option<&str> {
        self.ward.as_deref().filter(|w| !w.is_empty())
    }
}

/// A positive whole number (spec 2.7). `1500` and `1500.0` pass. `1.5`,
/// `"1500"`, `true`, `null`, `0`, negatives and a missing key do not. A whole
/// number too big for `u64` saturates, so it becomes TOO_HEAVY later.
pub fn positive_whole(v: Option<&Value>) -> Option<NonZeroU64> {
    let Value::Number(n) = v? else { return None };
    let whole = n.as_u64().or_else(|| {
        let f = n.as_f64()?;
        (f.fract() == 0.0 && f >= 1.0).then_some(f as u64)
    })?;
    NonZeroU64::new(whole)
}

fn day<'de, D: Deserializer<'de>>(d: D) -> Result<Day, D::Error> {
    let s = <Cow<'de, str>>::deserialize(d)?;
    super::text::day(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Option<u64> {
        positive_whole(serde_json::from_str::<Option<Value>>(json).unwrap().as_ref()).map(NonZeroU64::get)
    }

    #[test]
    fn whole_numbers_only() {
        assert_eq!(parse("1500"), Some(1500));
        assert_eq!(parse("1500.0"), Some(1500));
        assert_eq!(parse("1e3"), Some(1000));
        assert_eq!(parse("1e30"), Some(u64::MAX));
        for bad in ["1.5", "\"1500\"", "true", "null", "0", "-5", "0.0"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
