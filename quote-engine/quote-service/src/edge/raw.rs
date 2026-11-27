//! One input line as serde sees it. Strings borrow from the line where they can.

use std::borrow::Cow;
use std::num::{NonZeroU64, NonZeroU128};

use quote_core::pricing::Whole;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use time::Date;

#[derive(Deserialize)]
pub struct RawOrder<'a> {
    #[serde(borrow)]
    pub order_id: Cow<'a, str>,
    #[serde(deserialize_with = "day")]
    pub created_at: Date, // spec 2.7: always a real date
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

/// A positive whole number (spec 2.7). `1500` and `1500.0` pass. `1.5`, `"1500"`, `true`, `null`, `0`, negatives and a missing key do not. Kept exact: a whole `f64` below 2¹²⁸ converts to `u128` without loss, and one at or above it is `AboveU128`, a real size no hub takes (TOO_HEAVY later), not a clamped number.
pub fn positive_whole(v: Option<&Value>) -> Option<Whole> {
    let Value::Number(n) = v? else { return None };
    if let Some(u) = n.as_u64() {
        return NonZeroU64::new(u).map(|u| Whole::Exact(u.into()));
    }
    let f = n.as_f64()?;
    if f.fract() != 0.0 || f < 1.0 {
        return None;
    }
    const TWO_TO_128: f64 = 340_282_366_920_938_463_463_374_607_431_768_211_456.0;
    if f >= TWO_TO_128 {
        return Some(Whole::AboveU128);
    }
    NonZeroU128::new(f as u128).map(Whole::Exact) // whole and in range: exact
}

fn day<'de, D: Deserializer<'de>>(d: D) -> Result<Date, D::Error> {
    let s = <Cow<'de, str>>::deserialize(d)?;
    super::text::day(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Option<Whole> {
        positive_whole(serde_json::from_str::<Option<Value>>(json).unwrap().as_ref())
    }

    fn exact(n: u128) -> Option<Whole> {
        Some(Whole::Exact(NonZeroU128::new(n).unwrap()))
    }

    #[test]
    fn whole_numbers_only() {
        assert_eq!(parse("1500"), exact(1500));
        assert_eq!(parse("1500.0"), exact(1500));
        assert_eq!(parse("1e3"), exact(1000));
        assert_eq!(parse("1e30"), exact(1_000_000_000_000_000_019_884_624_838_656)); // the `f64` nearest 10³⁰, exactly; not clamped
        assert_eq!(parse("1e40"), Some(Whole::AboveU128));
        for bad in ["1.5", "\"1500\"", "true", "null", "0", "-5", "0.0"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }
}
