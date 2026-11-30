//! The output line (spec 2.7): fixed key order, one line per order.

use std::fmt::Display;
use std::io::{self, Write};

use super::reason;
use super::text::Ymd;
use quote_core::dispatch::Booking;
use quote_core::pricing::Distance;
use quote_core::{Dong, Grams, Km, Rejection};

/// One JSON line, keys in the spec's order. A booking is what the spec calls a quote: `Ok` prints `"status": "quoted"`. The last stop for the outcome, so it is consumed.
pub fn write(out: &mut Vec<u8>, id: &str, outcome: Result<Booking, Rejection>, duplicate: bool) -> io::Result<()> {
    out.extend_from_slice(b"{\"order_id\": ");
    serde_json::to_writer(&mut *out, id)?;
    match outcome {
        Ok(Booking { lane, chargeable, price, distance, pickup, promised }) => {
            let (Dong(base), Dong(surcharge)) = (price.base(), price.surcharge());
            let (Grams(g), Dong(total)) = (chargeable.into(), price.total().into());
            let km = match distance {
                Distance::ByLane => None, // spec 2.7: null before the distance rule starts
                Distance::ByRoad(Km(km)) => Some(km),
            };
            writeln!(
                out,
                ", \"status\": \"quoted\", \"lane\": \"{}\", \"chargeable_g\": {}, \"base\": {}, \"surcharge\": {}, \
             \"total\": {}, \"distance_km\": {}, \"pickup_date\": \"{}\", \"promised_date\": \"{}\", \
             \"duplicate\": {duplicate}, \"reason\": null}}",
                lane.as_str(),
                g,
                base,
                surcharge,
                total,
                OrNull(km),
                Ymd(pickup.into()),
                Ymd(promised.into()),
            )
        }
        Err(r) => writeln!(
            out,
            ", \"status\": \"rejected\", \"lane\": null, \"chargeable_g\": null, \"base\": null, \"surcharge\": null, \
             \"total\": null, \"distance_km\": null, \"pickup_date\": null, \"promised_date\": null, \
             \"duplicate\": {duplicate}, \"reason\": \"{}\"}}",
            reason::as_str(r),
        ),
    }
}

/// `first` is a line from `write` without its newline. A replay prints it again with `duplicate: true`. The key comes after `order_id`, whose quotes are escaped, so the last match is the key.
pub fn replay(out: &mut Vec<u8>, first: &str) -> io::Result<()> {
    let (before, after) = first
        .rsplit_once("\"duplicate\": false")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a stored quote has no duplicate key"))?;
    writeln!(out, "{before}\"duplicate\": true{after}")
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
