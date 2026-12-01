//! Where the `Engine` keeps the first outcome of each `order_id`: the dedupe key. Two records: `orders::Orders` (SQLite, the CLI's, behind the `sqlite` feature) and `MemoryRecord` (a map, the wasm build's: no C to compile for wasm32).

use std::collections::HashMap;

use anyhow::Result;

pub trait Record {
    /// The line printed the first time `order_id` was seen.
    fn result(&self, order_id: &str) -> Result<Option<String>>;

    /// Stores the first outcome of a new `order_id`: `ask` is the line as received, `result` the line printed.
    fn record(&mut self, order_id: &str, ask: &str, result: &str) -> Result<()>;

    /// Called once after the last line.
    fn finish(self) -> Result<()>;
}

/// The first result of each `order_id`, in memory. Keeps no ask: a replay needs only the result, and nothing reads the record after the run.
#[derive(Default)]
pub struct MemoryRecord {
    results: HashMap<String, String>,
}

impl Record for MemoryRecord {
    fn result(&self, order_id: &str) -> Result<Option<String>> {
        Ok(self.results.get(order_id).cloned())
    }

    fn record(&mut self, order_id: &str, _ask: &str, result: &str) -> Result<()> {
        self.results.insert(order_id.to_owned(), result.to_owned());
        Ok(())
    }

    fn finish(self) -> Result<()> {
        Ok(())
    }
}
