//! The output line (spec 2.7): fixed key order, one line per order, and the spelling of every value the core names (lanes, reasons). Built as a `String`, so writing it cannot fail.

use std::fmt::Display;

use anyhow::{Context, Result};
use serde_json::Value;

use crate::text::Ymd;
use quote_core::booking::Booking;
use quote_core::leg::Lane;
use quote_core::pricing::Distance;
use quote_core::{Dong, Grams, InputRejection, Km, Rejection};

/// One JSON line, keys in the spec's order, without its newline. A booking is what the spec calls a quote: `Ok` prints `"status": "quoted"`. The last stop for the outcome, so it is consumed.
pub fn line(id: &str, outcome: Result<Booking, Rejection>, duplicate: bool) -> String {
    let id = Value::String(id.to_owned()); // `Display` prints it as a JSON string, escaped
    match outcome {
        Ok(Booking { lane, chargeable, price, distance, pickup, promised }) => {
            let (Dong(base), Dong(surcharge)) = (price.base(), price.surcharge());
            let (Grams(g), Dong(total)) = (chargeable.into(), price.total().into());
            let km = match distance {
                Distance::ByLane => None, // spec 2.7: null before the distance rule starts
                Distance::ByRoad(Km(km)) => Some(km),
            };
            format!(
                "{{\"order_id\": {id}, \"status\": \"quoted\", \"lane\": \"{}\", \"chargeable_g\": {g}, \"base\": {base}, \
                 \"surcharge\": {surcharge}, \"total\": {total}, \"distance_km\": {}, \"pickup_date\": \"{}\", \
                 \"promised_date\": \"{}\", \"duplicate\": {duplicate}, \"reason\": null}}",
                lane_name(lane),
                OrNull(km),
                Ymd(pickup.into()),
                Ymd(promised.into()),
            )
        }
        Err(r) => format!(
            "{{\"order_id\": {id}, \"status\": \"rejected\", \"lane\": null, \"chargeable_g\": null, \"base\": null, \
             \"surcharge\": null, \"total\": null, \"distance_km\": null, \"pickup_date\": null, \"promised_date\": null, \
             \"duplicate\": {duplicate}, \"reason\": \"{}\"}}",
            reason(r),
        ),
    }
}

/// `first` is a line from `line`. A replay prints it again with `duplicate: true`. The key comes after `order_id`, whose quotes are escaped, so the last match is the key.
pub fn replay(first: &str) -> Result<String> {
    let (before, after) = first.rsplit_once("\"duplicate\": false").context("a stored quote has no duplicate key")?;
    Ok(format!("{before}\"duplicate\": true{after}"))
}

/// The spelling of each lane (spec 2.2).
fn lane_name(lane: Lane) -> &'static str {
    match lane {
        Lane::Local => "LOCAL",
        Lane::SameProvince => "SAME_PROVINCE",
        Lane::SameRegion => "SAME_REGION",
        Lane::CrossRegion => "CROSS_REGION",
    }
}

/// The spelling of each reason (spec 2.7). Which reason an order gets is the core's.
fn reason(r: Rejection) -> &'static str {
    match r {
        Rejection::NoPriceBoard => "NO_PRICE_BOARD",
        Rejection::Input(InputRejection::UnknownProvince) => "UNKNOWN_PROVINCE",
        Rejection::Input(InputRejection::MissingDistrict) => "MISSING_DISTRICT",
        Rejection::Input(InputRejection::BadWeight) => "BAD_WEIGHT",
        Rejection::Input(InputRejection::BadDimensions) => "BAD_DIMENSIONS",
        Rejection::Input(InputRejection::UnknownWard) => "UNKNOWN_WARD",
        Rejection::Input(InputRejection::UnknownNewAddress) => "UNKNOWN_NEW_ADDRESS",
        Rejection::NoRoute => "NO_ROUTE",
        Rejection::TooHeavy => "TOO_HEAVY",
    }
}

struct OrNull<T>(Option<T>);

impl<T: Display> Display for OrNull<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let OrNull(value) = self;
        match value {
            Some(x) => x.fmt(f),
            None => f.write_str("null"),
        }
    }
}
