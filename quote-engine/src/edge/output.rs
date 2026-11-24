//! The output line (spec 2.7): fixed key order, one line per order.

use std::fmt::Display;
use std::io::{self, Write};

use super::text::Ymd;
use crate::core::outcome::Outcome;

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
            q.total().get(),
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

/// `first` is a line from `write` without its newline. A replay prints it again with `duplicate: true`. The key comes
/// after `order_id`, whose quotes are escaped, so the last match is the key.
pub fn replay(out: &mut Vec<u8>, first: &str) {
    const FRESH: &str = "\"duplicate\": false";
    let at = first.rfind(FRESH).expect("a stored line has a duplicate key");
    out.extend_from_slice(&first.as_bytes()[..at]);
    out.extend_from_slice(b"\"duplicate\": true");
    out.extend_from_slice(&first.as_bytes()[at + FRESH.len()..]);
    out.push(b'\n');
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
