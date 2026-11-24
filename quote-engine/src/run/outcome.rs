//! What a line answers, and how it is printed.

use std::fmt::Display;
use std::io::{self, Write};

use crate::core::Rejection;
use crate::core::dispatch::Quote;
use crate::edge::text::Ymd;

/// All nine reasons, in spec check order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    NoPriceBoard,
    UnknownProvince,
    MissingDistrict,
    BadWeight,
    BadDimensions,
    UnknownWard,
    UnknownNewAddress,
    NoRoute,
    TooHeavy,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::NoPriceBoard => "NO_PRICE_BOARD",
            Reason::UnknownProvince => "UNKNOWN_PROVINCE",
            Reason::MissingDistrict => "MISSING_DISTRICT",
            Reason::BadWeight => "BAD_WEIGHT",
            Reason::BadDimensions => "BAD_DIMENSIONS",
            Reason::UnknownWard => "UNKNOWN_WARD",
            Reason::UnknownNewAddress => "UNKNOWN_NEW_ADDRESS",
            Reason::NoRoute => "NO_ROUTE",
            Reason::TooHeavy => "TOO_HEAVY",
        }
    }
}

impl From<Rejection> for Reason {
    fn from(r: Rejection) -> Reason {
        match r {
            Rejection::NoPriceBoard => Reason::NoPriceBoard,
            Rejection::NoRoute => Reason::NoRoute,
            Rejection::TooHeavy => Reason::TooHeavy,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Quoted(Quote),
    Rejected(Reason),
}

/// One JSON line, keys in the spec's order.
pub fn write(out: &mut Vec<u8>, id: &str, outcome: &Outcome, duplicate: bool) -> io::Result<()> {
    out.extend_from_slice(b"{\"order_id\": ");
    serde_json::to_writer(&mut *out, id)?;
    match outcome {
        Outcome::Quoted(q) => writeln!(
            out,
            ", \"status\": \"quoted\", \"lane\": \"{}\", \"chargeable_g\": {}, \"base\": {}, \"surcharge\": {}, \
             \"total\": {}, \"distance_km\": {}, \"pickup_date\": \"{}\", \"promised_date\": \"{}\", \
             \"duplicate\": {duplicate}, \"reason\": null}}",
            q.lane().as_str(),
            q.chargeable(),
            q.base(),
            q.surcharge(),
            q.total(),
            OrNull(q.distance()),
            Ymd(q.pickup()),
            Ymd(q.promised()),
        ),
        Outcome::Rejected(r) => writeln!(
            out,
            ", \"status\": \"rejected\", \"lane\": null, \"chargeable_g\": null, \"base\": null, \"surcharge\": null, \
             \"total\": null, \"distance_km\": null, \"pickup_date\": null, \"promised_date\": null, \
             \"duplicate\": {duplicate}, \"reason\": \"{}\"}}",
            r.as_str(),
        ),
    }
}

struct OrNull<T>(Option<T>);

impl<T: Display> Display for OrNull<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.0 {
            Some(x) => x.fmt(f),
            None => f.write_str("null"),
        }
    }
}
