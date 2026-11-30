/*! Merger Day quote engine: everything around `quote-core`. See DESIGN.md.

- `edge`: input JSON and names → requests of ids; the output line.
- `load`: the shell that reads the data folder once.
- `Engine` (this file) and `store`: the application layer (spec 2.8, "Running as a Service"), between the edge and the core. It owns the run's state, the capacity and the store, and keeps their invariant:

Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a booking.
*/
#![forbid(unsafe_code)]

pub mod edge;
pub mod load;
pub mod store;

use std::io;
use std::path::Path;

use crate::edge::text::Ymd;
use crate::edge::{build, name::Scratch, output, raw::RawOrder};
use crate::load::{DataFolder, LoadError};
use quote_core::capacity::Capacity;
use quote_core::dispatch::Booking;
use quote_core::{NotBooked, Rejection};
use store::Store;

pub struct Engine {
    data: DataFolder,
    capacity: Capacity,
    store: Store,
    names: Scratch,
}

impl Engine {
    /// Loads the data folder once. `store` must be empty: a run starts from nothing.
    pub fn load(dir: &Path, store: Store) -> Result<Self, LoadError> {
        let (data, capacity) = load::load(dir)?;
        Ok(Engine { data, capacity, store, names: Scratch::default() })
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
        let outcome = evaluate(&self.data, &mut self.capacity, &mut self.names, &raw)?;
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

/// The edge parses and looks up, then the core checks, prices and books. A rejection is an output line. A number past `u64`, a volume weight past `u64` grams, running out of calendar, an order whose province or region has no capacity in capacity.json, or a price past `u64::MAX` dong is an `io::Error`, which stops the run: no output line would be right.
fn evaluate(
    data: &DataFolder,
    capacity: &mut Capacity,
    names: &mut Scratch,
    raw: &RawOrder,
) -> io::Result<Result<Booking, Rejection>> {
    let DataFolder { fees, fuel, addressing, routing, geo, places } = data;
    let request = build::request(places, names, raw).map_err(|e| io::Error::other(format!("{}: {e}", raw.order_id)))?;
    match quote_core::process(fees, fuel, addressing, routing, geo, capacity, request) {
        Ok(booking) => Ok(Ok(booking)),
        Err(NotBooked::Rejected(r)) => Ok(Err(r)), // NO_PRICE_BOARD … TOO_HEAVY
        Err(NotBooked::OutOfCalendar(e)) => Err(io::Error::other(e)),
        Err(NotBooked::WeightOverflow(e)) => Err(io::Error::other(format!("{}: {e}", raw.order_id))),
        Err(NotBooked::MoneyOverflow(e)) => Err(io::Error::other(format!("{}: {e}", raw.order_id))),
        Err(NotBooked::NoCapacity(e)) => Err(io::Error::other(format!(
            "{}: {} has no capacity in capacity.json on {} (spec 2.1: orders only use provinces and regions that are in the file)",
            raw.order_id,
            places.room_name(&e),
            Ymd(e.day)
        ))),
    }
}
