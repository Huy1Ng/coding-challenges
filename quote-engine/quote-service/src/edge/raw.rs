//! One input line as serde sees it. Strings borrow from the line where they can.

use std::borrow::Cow;
use std::fmt;
use std::num::NonZeroU64;

use quote_core::pricing::Field;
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
    // Nothing is promised about these: the core's checks decide. JSON null → None.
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

/// A whole number past `u64::MAX` in a weight or a dimension. Not a rejection: no real parcel gets there, so the run stops.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NumberTooLargeError;

impl fmt::Display for NumberTooLargeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a weight or dimension is past 18,446,744,073,709,551,615")
    }
}

impl std::error::Error for NumberTooLargeError {}

/// A number field (spec 2.7): absent (a missing key or `null`), a positive whole number, or invalid. `1500` and `1500.0` are positive. `1.5`, `"1500"`, `true`, `0` and negatives are invalid. A whole number past `u64::MAX` fails.
pub fn field(v: Option<&Value>) -> Result<Field, NumberTooLargeError> {
    let Some(v) = v else { return Ok(Field::Absent) };
    Ok(positive_whole(v)?.map_or(Field::Invalid, Field::Positive))
}

fn positive_whole(v: &Value) -> Result<Option<NonZeroU64>, NumberTooLargeError> {
    let Value::Number(n) = v else { return Ok(None) };
    if let Some(u) = n.as_u64() {
        return Ok(NonZeroU64::new(u));
    }
    let Some(f) = n.as_f64().filter(|f| f.fract() == 0.0 && *f >= 1.0) else { return Ok(None) };
    const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;
    if f >= TWO_TO_64 {
        return Err(NumberTooLargeError);
    }
    Ok(NonZeroU64::new(f as u64)) // whole and below 2⁶⁴: exact
}

fn day<'de, D: Deserializer<'de>>(d: D) -> Result<Date, D::Error> {
    let s = <Cow<'de, str>>::deserialize(d)?;
    super::text::day(&s).ok_or_else(|| serde::de::Error::custom(format!("not a date: {s}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str) -> Result<Option<u64>, NumberTooLargeError> {
        match field(serde_json::from_str::<Option<Value>>(json).unwrap().as_ref())? {
            Field::Positive(n) => Ok(Some(n.get())),
            Field::Absent | Field::Invalid => Ok(None),
        }
    }

    #[test]
    fn whole_numbers_only() {
        assert_eq!(parse("1500"), Ok(Some(1500)));
        assert_eq!(parse("1500.0"), Ok(Some(1500)));
        assert_eq!(parse("1e3"), Ok(Some(1000)));
        assert_eq!(parse("18446744073709551615"), Ok(Some(u64::MAX)));
        assert_eq!(parse("1e19"), Ok(Some(10_000_000_000_000_000_000))); // as an `f64`, below 2⁶⁴
        assert_eq!(parse("18446744073709551616"), Err(NumberTooLargeError)); // 2⁶⁴
        assert_eq!(parse("1e30"), Err(NumberTooLargeError));
        for bad in ["1.5", "\"1500\"", "true", "null", "0", "-5", "0.0"] {
            assert_eq!(parse(bad), Ok(None), "{bad}");
        }
        assert_eq!(field(serde_json::from_str::<Option<Value>>("null").unwrap().as_ref()), Ok(Field::Absent));
        assert_eq!(field(serde_json::from_str::<Option<Value>>("0").unwrap().as_ref()), Ok(Field::Invalid));
    }
}
