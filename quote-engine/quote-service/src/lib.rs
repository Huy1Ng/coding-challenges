/*! Merger Day quote engine: everything around `quote-core`. See DESIGN.md.

- `edge`: input JSON and names → typed shipments; the output line.
- `load`: the shell that reads the data folder once.
- `Engine` (this file) and `store`: the application layer (spec 2.8, "Running as a Service"), between the edge and the core. It owns the run's state, the ledger and the store, and keeps their invariant:

Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a booking.
*/
#![forbid(unsafe_code)]

pub mod edge;
pub mod load;
pub mod store;

use std::io;
use std::path::Path;

use crate::edge::build::NotBuilt;
use crate::edge::text::Ymd;
use crate::edge::{build, name::Scratch, output, raw::RawOrder, reason::Reason};
use crate::load::{DataFolder, LoadError};
use quote_core::NotBooked;
use quote_core::dispatch::{Booking, Ledger};
use store::Store;

pub struct Engine {
    data: DataFolder,
    ledger: Ledger,
    store: Store,
    names: Scratch,
}

impl Engine {
    /// Loads the data folder once. `store` must be empty: a run starts from nothing.
    pub fn load(dir: &Path, store: Store) -> Result<Self, LoadError> {
        Ok(Engine { data: load::load(dir)?, ledger: Ledger::default(), store, names: Scratch::default() })
    }

    /** One input line in, one output line appended to `out`.

    A seen `order_id` replays its first line and is not stored again: the body is not even checked, so a duplicate takes no capacity. A new id runs the checks, books its quote, and is recorded.

    Errs when the line breaks a spec promise (valid JSON, right keys, a real `created_at`), when booking runs out of calendar, or when the store fails. A bad weight or an unknown ward is a rejected line, not an error.
    */
    pub fn handle(&mut self, line: &str, out: &mut Vec<u8>) -> io::Result<()> {
        let raw: RawOrder = serde_json::from_str(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        if let Some(first) = self.store.result(&raw.order_id).map_err(io::Error::other)? {
            return output::replay(out, &first);
        }
        let outcome = evaluate(&self.data, &mut self.ledger, &mut self.names, &raw)?;
        let start = out.len();
        output::write(out, &raw.order_id, outcome, false)?;
        let written = out
            .get(start..)
            .and_then(|b| std::str::from_utf8(b).ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "the output line is not UTF-8"))?;
        self.store.record(&raw.order_id, line, written.trim_end()).map_err(io::Error::other)
    }

    /// Commits the store. Call once after the last line.
    pub fn finish(self) -> io::Result<()> {
        self.store.finish().map_err(io::Error::other)
    }
}

/// Every check in spec order, then the booking. The edge's reasons and the core's come back as one `Reason`, an output line. Running out of calendar, an order whose province or region has no capacity in capacity.json, or a price past `u64::MAX` dong is an `io::Error`, which stops the run: no output line would be right.
fn evaluate(
    data: &DataFolder,
    ledger: &mut Ledger,
    names: &mut Scratch,
    raw: &RawOrder,
) -> io::Result<Result<Booking, Reason>> {
    let DataFolder { rulebook, editions, geo, capacity, places } = data;
    let (terms, shipment) = match build::shipment(rulebook, editions, places, names, geo, raw) {
        Ok(built) => built,
        Err(NotBuilt::Rejected(reason)) => return Ok(Err(reason)), // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
        Err(NotBuilt::NumberTooLarge(e)) => return Err(io::Error::other(format!("{}: {e}", raw.order_id))),
        Err(NotBuilt::WeightOverflow(e)) => return Err(io::Error::other(format!("{}: {e}", raw.order_id))),
    };
    match quote_core::process(ledger, &terms, rulebook.fees(), capacity, shipment) {
        Ok(booking) => Ok(Ok(booking)),
        Err(NotBooked::Rejected(r)) => Ok(Err(Reason::from(r))), // NO_ROUTE, TOO_HEAVY
        Err(NotBooked::OutOfCalendar(e)) => Err(io::Error::other(e)),
        Err(NotBooked::MoneyOverflow(e)) => Err(io::Error::other(format!("{}: {e}", raw.order_id))),
        Err(NotBooked::NoCapacity(e)) => Err(io::Error::other(format!(
            "{}: {} has no capacity in capacity.json on {} (spec 2.1: orders only use hubs that are in the file)",
            raw.order_id,
            places.room_name(&e),
            Ymd(e.day)
        ))),
    }
}
