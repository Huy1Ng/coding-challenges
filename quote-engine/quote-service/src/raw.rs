//! One input line as serde sees it, parsed as far as it can be without judging the order: the date, the two addresses in their format with their names normalised, and each number as a `Field`. Strings borrow from the line where they can. Nothing here can reject an order; a number past `u64` is kept as an error, so it stops the run only if the order is evaluated (a duplicate replays without it).

use std::borrow::Cow;
use std::fmt;
use std::num::NonZeroU64;

use quote_core::geo::Address;
use quote_core::pricing::Field;
use quote_utils::name::NormalizedName;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use time::Date;

#[derive(Deserialize)]
pub struct RawOrder<'a> {
    #[serde(borrow)]
    pub order_id: Cow<'a, str>,
    #[serde(deserialize_with = "crate::text::date")]
    pub created_at: Date, // spec 2.7: always a real date
    #[serde(deserialize_with = "address")]
    pub from: Address,
    #[serde(deserialize_with = "address")]
    pub to: Address,
    // Nothing is promised about these: the core's checks decide. A missing key and `null` are both absent.
    #[serde(default = "absent", deserialize_with = "number")]
    pub weight_g: Number,
    #[serde(default = "absent", deserialize_with = "number")]
    pub length_cm: Number,
    #[serde(default = "absent", deserialize_with = "number")]
    pub width_cm: Number,
    #[serde(default = "absent", deserialize_with = "number")]
    pub height_cm: Number,
}

/// A number field, parsed; past `u64` it is an error, kept for when the order is evaluated.
pub type Number = Result<Field, NumberTooLargeError>;

fn absent() -> Number {
    Ok(Field::Absent)
}

fn number<'de, D: Deserializer<'de>>(d: D) -> Result<Number, D::Error> {
    Ok(field(Option::<Value>::deserialize(d)?.as_ref()))
}

/// An address as the line spells it; `address` turns it into the core's.
#[derive(Deserialize)]
struct RawAddress<'a> {
    #[serde(borrow)]
    province: Cow<'a, str>,
    #[serde(borrow, default)]
    district: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    ward: Option<Cow<'a, str>>,
}

/// Names normalised (spec 2.2), and the format decided (spec 2.4): a district, not absent and not empty once normalised, makes it old. A ward empty once normalised (`""`, `"  "`) is no ward.
fn address<'de, D: Deserializer<'de>>(d: D) -> Result<Address, D::Error> {
    let RawAddress { province, district, ward } = RawAddress::deserialize(d)?;
    let province = NormalizedName::from(&*province);
    let district = district.map(|s| NormalizedName::from(&*s)).filter(|n| !n.as_str().is_empty());
    let ward = ward.map(|s| NormalizedName::from(&*s)).filter(|n| !n.as_str().is_empty());
    Ok(match district {
        Some(district) => Address::Old { province, district, ward },
        None => Address::New { province, ward },
    })
}

/// A whole number past `u64::MAX` in a weight or a dimension. Not a rejection: no real parcel gets there, so the run stops.
#[derive(PartialEq, Eq, Debug)]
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

/** serde_json keeps a number as a `u64` when it fits, else as an `f64` (`1500.0`, `1e3`, a whole number past `u64`). Of a float only a whole one counts, and below 1 it is not positive.
 */
fn positive_whole(v: &Value) -> Result<Option<NonZeroU64>, NumberTooLargeError> {
    const TWO_TO_64: f64 = 18_446_744_073_709_551_616.0;
    let Value::Number(n) = v else { return Ok(None) };
    match (n.as_u64(), n.as_f64()) {
        (Some(u), _) => Ok(NonZeroU64::new(u)),
        (None, Some(f)) if f.fract() != 0.0 || f < 1.0 => Ok(None),
        (None, Some(f)) if f >= TWO_TO_64 => Err(NumberTooLargeError),
        (None, Some(f)) => Ok(NonZeroU64::new(f as u64)), // whole, from 1 to below 2⁶⁴: exact
        (None, None) => Ok(None),
    }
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
        assert_eq!(parse("1e19"), Ok(Some(10_000_000_000_000_000_000)), "as an `f64`, below 2⁶⁴");
        assert_eq!(parse("18446744073709551616"), Err(NumberTooLargeError), "2⁶⁴");
        assert_eq!(parse("1e30"), Err(NumberTooLargeError));
        for bad in ["1.5", "\"1500\"", "true", "null", "0", "-5", "0.0"] {
            assert_eq!(parse(bad), Ok(None), "{bad}");
        }
        assert_eq!(field(serde_json::from_str::<Option<Value>>("null").unwrap().as_ref()), Ok(Field::Absent));
        assert_eq!(field(serde_json::from_str::<Option<Value>>("0").unwrap().as_ref()), Ok(Field::Invalid));
    }
}
