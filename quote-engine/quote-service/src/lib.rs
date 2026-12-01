/*! Merger Day quote engine: everything around `quote-core`. See DESIGN.md.

- `edge`: input JSON → requests of normalised names; the output line.
- `load`: the shell that reads the data folder once.
- `orders`: the SQLite record of every order's first outcome: the dedupe key.
- `Engine` (this file): the application layer (spec 2.8, "Running as a Service"), between the edge, the core and the record. It owns the state a run changes, the hubs and the record, and keeps one invariant across them:

Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a booking. It looks the id up before it evaluates and records after, and lends the hubs to the core only for a new id.
*/
#![forbid(unsafe_code)]

pub mod edge;
pub mod load;
pub mod orders;

use std::io;
use std::path::Path;

use crate::edge::{build, output, raw::RawOrder};
use crate::load::{DataFolder, LoadError};
use orders::Orders;
use quote_core::booking::Booking;
use quote_core::hub::Hubs;
use quote_core::{NotProcessed, Rejection};

pub struct Engine {
    data: DataFolder, // read only
    hubs: Hubs,       // what the run has used of capacity
    orders: Orders,   // the first outcome of each order_id
}

impl Engine {
    /// Loads the data folder once, with nothing used of any hub. `orders` must be empty: a run starts from nothing.
    pub fn load(dir: &Path, orders: Orders) -> Result<Self, LoadError> {
        Ok(Engine { data: load::load(dir)?, hubs: Hubs::default(), orders })
    }

    /** One input line in, one output line appended to `out`.

    A seen `order_id` replays its first line and is not stored again: the body is not even checked, so a duplicate takes no capacity. A new id runs the checks, books its quote, and is recorded.

    Errs when the line breaks a spec promise (valid JSON, right keys, a real `created_at`), when booking runs out of calendar, or when the record fails. A bad weight or an unknown ward is a rejected line, not an error.
    */
    pub fn handle(&mut self, line: &str, out: &mut Vec<u8>) -> io::Result<()> {
        let raw: RawOrder = serde_json::from_str(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if let Some(first) = self.orders.result(&raw.order_id).map_err(io::Error::other)? {
            return output::replay(out, &first);
        }
        let outcome = evaluate(&self.data, &mut self.hubs, &raw)?;
        let start = out.len();
        output::write(out, &raw.order_id, outcome, false)?;
        let written = out
            .get(start..)
            .and_then(|b| std::str::from_utf8(b).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the output line is not UTF-8"))?;
        self.orders.record(&raw.order_id, line, written.trim_end()).map_err(io::Error::other)
    }

    /// Commits the record. Call once after the last line.
    pub fn finish(self) -> io::Result<()> {
        self.orders.finish().map_err(io::Error::other)
    }
}

/// The edge parses and normalises, then the core looks up, checks, prices and books, taking room in `hubs`. A rejection is an output line. A number past `u64`, a volume weight past `u64` grams, running out of calendar, an order whose hub has no capacity in capacity.json (`NoHubError`), or a price past `u64::MAX` dong is an `io::Error`, which stops the run: no output line would be right.
fn evaluate(data: &DataFolder, hubs: &mut Hubs, raw: &RawOrder) -> io::Result<Result<Booking, Rejection>> {
    let DataFolder { fees, start, fuel, addressing, routing, capacity, geo } = data;
    let fatal = |e: &dyn std::fmt::Display| io::Error::other(format!("{}: {e}", raw.order_id));
    let request = build::request(raw).map_err(|e| fatal(&e))?;
    match quote_core::process(fees, start, fuel, addressing, routing, capacity, geo, hubs, request) {
        Ok(booking) => Ok(Ok(booking)),
        Err(NotProcessed::Rejected(r)) => Ok(Err(r)), // NO_PRICE_BOARD … TOO_HEAVY
        Err(NotProcessed::OutOfCalendar(e)) => Err(fatal(&e)),
        Err(NotProcessed::WeightOverflow(e)) => Err(fatal(&e)),
        Err(NotProcessed::MoneyOverflow(e)) => Err(fatal(&e)),
        Err(NotProcessed::NoHub(e)) => Err(fatal(&e)),
    }
}
