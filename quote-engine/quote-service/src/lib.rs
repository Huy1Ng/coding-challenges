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

use crate::edge::{build, output, raw::RawOrder};
use crate::load::{DataFolder, LoadError};
use quote_core::dispatch::{Booking, Ledger, Quote};
use quote_core::outcome::Reason;
use store::Store;

pub struct Engine {
    data: DataFolder,
    ledger: Ledger,
    store: Store,
}

impl Engine {
    /// Loads the data folder once. `store` must be empty: a run starts from nothing.
    pub fn load(dir: &Path, store: Store) -> Result<Self, LoadError> {
        Ok(Engine { data: load::load(dir)?, ledger: Ledger::default(), store })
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
        let outcome: Result<Booking, Reason> = match evaluate(&self.data, &raw) {
            Ok(quote) => Ok(quote_core::book(&mut self.ledger, &self.data.hubs, quote).map_err(io::Error::other)?),
            Err(reason) => Err(reason),
        };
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

/// Every check, in spec order. Pure: reads only the data folder.
fn evaluate(data: &DataFolder, raw: &RawOrder) -> Result<Quote, Reason> {
    let DataFolder { calendar, geo, fees, hubs, gazetteer } = data;
    let (terms, shipment) = build::shipment(calendar, gazetteer, geo, raw)?; // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
    Ok(quote_core::quote(&terms, fees, geo, hubs, shipment)?) // NO_ROUTE, TOO_HEAVY
}
