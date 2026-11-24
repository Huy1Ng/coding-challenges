//! One run: read-only data plus the only mutable state, `Dispatch`.

pub mod dispatch;
pub mod outcome;

use std::io;
use std::path::Path;

use crate::edge::{build, raw::RawOrder};
use crate::load::{self, DataFolder, LoadError};
use dispatch::{Dispatch, Reply};

pub struct Engine {
    data: DataFolder,
    dispatch: Dispatch,
}

impl Engine {
    /// Loads the data folder once. State starts empty.
    pub fn load(dir: &Path) -> Result<Self, LoadError> {
        Ok(Engine { data: load::load(dir)?, dispatch: Dispatch::default() })
    }

    /// One input line in, one output line appended to `out`.
    ///
    /// Errs only when the line breaks a spec promise (valid JSON, right keys,
    /// a real `created_at`). A bad weight or an unknown ward is a rejected
    /// quote, not an error.
    pub fn handle(&mut self, line: &str, out: &mut Vec<u8>) -> io::Result<()> {
        let raw: RawOrder = serde_json::from_str(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let DataFolder { calendar, geo, fees, hubs, gazetteer } = &self.data;
        let reply = self.dispatch.submit(hubs, &raw.order_id, || {
            let shipment = build::shipment(calendar, gazetteer, &raw)?; // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
            let priced = shipment.price(fees, geo)?; // NO_ROUTE
            Ok(hubs.fits(priced)?) // TOO_HEAVY
        });
        let (outcome, duplicate) = match reply {
            Reply::Fresh(o) => (o, false),
            Reply::Replay(o) => (o, true),
        };
        outcome::write(out, &raw.order_id, outcome, duplicate)
    }
}
