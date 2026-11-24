//! One run: read-only data plus the only mutable state, `Dispatch`.

pub mod dispatch;
pub mod outcome;

use std::io;
use std::path::Path;

use crate::core::ref_data::RefData;
use crate::edge::{build, gazetteer::Gazetteer, raw::RawOrder};
use crate::load::{self, LoadError};
use dispatch::{Dispatch, Reply};

pub struct Engine {
    rd: RefData,
    gaz: Gazetteer,
    dispatch: Dispatch,
}

impl Engine {
    /// Loads the data folder once. State starts empty.
    pub fn load(dir: &Path) -> Result<Self, LoadError> {
        let (rd, gaz) = load::load(dir)?;
        Ok(Engine { rd, gaz, dispatch: Dispatch::default() })
    }

    /// One input line in, one output line appended to `out`.
    ///
    /// Errs only when the line breaks a spec promise (valid JSON, right keys,
    /// a real `created_at`). A bad weight or an unknown ward is a rejected
    /// quote, not an error.
    pub fn handle(&mut self, line: &str, out: &mut Vec<u8>) -> io::Result<()> {
        let raw: RawOrder = serde_json::from_str(line).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let (rd, gaz) = (&self.rd, &self.gaz);
        let reply = self.dispatch.submit(rd, &raw.order_id, || Ok(build::shipment(rd, gaz, &raw)?.price(rd)?));
        let (outcome, duplicate) = match reply {
            Reply::Fresh(o) => (o, false),
            Reply::Replay(o) => (o, true),
        };
        outcome::write(out, &raw.order_id, outcome, duplicate)
    }
}
