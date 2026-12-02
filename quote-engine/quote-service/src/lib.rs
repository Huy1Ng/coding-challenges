/*! Merger Day quote engine: everything around `quote-core`. See DESIGN.md.

- the edge, parsing and normalising only (every lookup and every reason is the core's): `raw`, an input line as serde parses it; `build`, `RawOrder` → `Order`; `output`, the output line and the spelling of what the core names; `text`, dates as the wire spells them.
- `load`: the shell that reads the data folder once.
- `record`: where each order's first outcome is kept, the dedupe key: `orders::Orders` (SQLite, behind the default `sqlite` feature) or `record::MemoryRecord` (a map, for wasm).
- `Engine` (this file): the application layer (spec 2.8, "Running as a Service"), between the edge, the core and the record. It owns the state a run changes, the hubs and the record, and keeps one invariant across them:

Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a quote. It looks the id up before it evaluates and records after, and lends the hubs to the core only for a new id. The core dispatches all or nothing, so only a failed record can break the invariant (room taken for a quote no record shows): the engine then answers no more lines. `HandleError` says which of the two an error is; the front ends (`quote-cli`, `quote-wasm`) match it and decide.
*/
#![forbid(unsafe_code)]

pub mod build;
pub mod load;
#[cfg(feature = "sqlite")]
pub mod orders;
pub mod output;
pub mod raw;
pub mod record;
pub mod text;

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};

use crate::load::DataFolder;
use crate::raw::RawOrder;
use crate::record::Record;
use crate::text::Ymd;
use quote_core::geo::Geo;
use quote_core::hub::{Hubs, UnlistedHubError};
use quote_core::pricing::Order;
use quote_core::{Quote, QuoteError, Rejection, UnanswerableError};

pub struct Engine<R> {
    data: DataFolder, // read only
    run: Run<R>,
}

/// The state a run changes, or why it can no longer change it.
enum Run<R> {
    Going {
        hubs: Hubs, // what the run has used of capacity
        orders: R,  // the first outcome of each order_id
    },
    /// The record failed after a quote took room: capacity and the record disagree. The first error, as shown.
    Inconsistent(String),
}

/// Why a line got no output line, told by what it left behind. The engine says what happened; the front end decides what it means (the CLI stops on either, the page shows a `Refused` and takes the next line).
#[derive(Debug)]
pub enum HandleError {
    /// Nothing changed: the line breaks a promise of spec 2.7 (not JSON, a missing key, a date that is not real, a number past `u64`), the core found it unanswerable (`quote_core::UnanswerableError`), or looking its id up failed. The engine takes the next line as if this one never came.
    Refused(anyhow::Error),
    /// The record failed after a quote took room: capacity and the record disagree, so the engine answers no more lines; each errs this way.
    Inconsistent(anyhow::Error),
}

impl fmt::Display for HandleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HandleError::Refused(e) | HandleError::Inconsistent(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for HandleError {}

fn refused(e: impl Into<anyhow::Error>) -> HandleError {
    HandleError::Refused(e.into())
}

impl<R: Record> Engine<R> {
    /// Loads the data folder once, with nothing used of any hub. `orders` must be empty: a run starts from nothing.
    pub fn load(dir: &Path, orders: R) -> Result<Self> {
        let data = load::load(dir).with_context(|| format!("data folder {}", dir.display()))?;
        Ok(Engine::new(data, orders))
    }

    /// A data folder already compiled (`load::compile`), with nothing used of any hub. `orders` must be empty.
    pub fn new(data: DataFolder, orders: R) -> Self {
        Engine { data, run: Run::Going { hubs: Hubs::default(), orders } }
    }

    /** One input line in, one output line appended to `out`.

    A seen `order_id` replays its first line and is not stored again: the body is not even checked, so a duplicate takes no capacity. A new id runs the checks, dispatches its quote, and is recorded. A bad weight or an unknown ward is a rejected line, not an error.
    */
    pub fn handle(&mut self, line: &str, out: &mut Vec<u8>) -> Result<(), HandleError> {
        let Engine { data, run } = self;
        let (hubs, orders) = match run {
            Run::Going { hubs, orders } => (hubs, orders),
            Run::Inconsistent(first) => {
                return Err(HandleError::Inconsistent(anyhow!("capacity and the record disagree since {first}")));
            }
        };
        let raw: RawOrder = serde_json::from_str(line).map_err(refused)?;
        if let Some(first) = orders.result(&raw.order_id).map_err(refused)? {
            out.extend_from_slice(output::replay(&first).map_err(refused)?.as_bytes());
            out.push(b'\n');
            return Ok(());
        }
        let order_id = raw.order_id.clone(); // borrowed from the line: a copy of the pointer
        let order = build::order(raw).with_context(|| format!("order {order_id}")).map_err(refused)?;
        let outcome = evaluate(data, hubs, order).with_context(|| format!("order {order_id}")).map_err(refused)?; // took nothing
        let answer = output::line(&order_id, outcome, false);
        if let Err(e) = orders.record(&order_id, line, &answer) {
            let e = e.context(format!("order {order_id}"));
            *run = Run::Inconsistent(format!("{e:#}"));
            return Err(HandleError::Inconsistent(e));
        }
        out.extend_from_slice(answer.as_bytes());
        out.push(b'\n');
        Ok(())
    }

    /// Commits the record. Call once after the last line.
    pub fn finish(self) -> Result<()> {
        match self.run {
            Run::Going { orders, .. } => orders.finish(),
            Run::Inconsistent(first) => bail!("capacity and the record disagree since {first}"),
        }
    }
}

/// The core checks, prices and dispatches, taking room in `hubs` only for a quote. A rejection is an output line; an unanswerable order (a volume weight past `u64` grams, a day past the calendar, a hub with no capacity in capacity.json, a price past `u64::MAX` dong) is an error. Either way an error took no room.
fn evaluate(data: &DataFolder, hubs: &mut Hubs, order: Order) -> Result<Result<Quote, Rejection>> {
    let DataFolder { fees, start, fuel, addressing, routing, capacity, geo } = data;
    match quote_core::quote(fees, start, fuel, addressing, routing, capacity, geo, hubs, order) {
        Ok(quote) => Ok(Ok(quote)),
        Err(QuoteError::Rejected(r)) => Ok(Err(r)), // NO_PRICE_BOARD … TOO_HEAVY
        Err(QuoteError::Unanswerable(e)) => Err(unanswerable(e, geo)),
    }
}

/// An unanswerable order, shown: the core holds the hub, `geo` spells it.
fn unanswerable(e: UnanswerableError, geo: &Geo) -> anyhow::Error {
    match e {
        UnanswerableError::OutOfCalendar(e) => e.into(),
        UnanswerableError::WeightOverflow(e) => e.into(),
        UnanswerableError::MoneyOverflow(e) => e.into(),
        UnanswerableError::UnlistedHub(UnlistedHubError { hub, day }) => anyhow!(
            "{} has no capacity in capacity.json on {} (spec 2.1: orders only use hubs that are in the file)",
            hub.name(geo),
            Ymd(day)
        ),
    }
}
