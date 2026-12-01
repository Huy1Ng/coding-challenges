/*! The run's record of every order, in SQLite: the dedupe key, and the ask and its result as JSON text, for replays and short-term audit.

One row per order. A repeat is not a new order: the service replays the first result and records nothing. The table is shaped by what the service must look back up (the key, the first result), not by the domain: the rest stays JSON, queried with SQLite's JSON functions (`result ->> '$.pickup_date'`). It holds structural integrity only (keys, NOT NULL, UNIQUE); what a valid line looks like is the application's promise, not re-checked here.
*/

use std::path::Path;

use anyhow::bail;
use rusqlite::{Connection, OptionalExtension, Result, params};

use crate::record::Record;

const SCHEMA: &str = "
CREATE TABLE orders (           -- rowid: arrival order (rows are never deleted)
    order_id TEXT NOT NULL UNIQUE,  -- the dedupe key
    ask      TEXT NOT NULL,         -- the order line, as received
    result   TEXT NOT NULL          -- the line printed first (quoted or rejected)
);";

/// Rows per transaction.
const BATCH: u32 = 10_000;

pub struct Orders {
    conn: Connection, // dropped first: closed before its file is deleted
    pending: u32,
    _temp: Option<tempfile::NamedTempFile>, // deleted on drop
}

impl Orders {
    pub fn in_memory() -> Result<Orders> {
        Orders::init(Connection::open_in_memory()?, None)
    }

    /// A file in the system temp folder, deleted when the record is dropped. The default: as private to the run as `in_memory`, but the data sits in the page cache instead of the heap.
    pub fn temp() -> anyhow::Result<Orders> {
        let file = tempfile::Builder::new().prefix("quote-engine-").suffix(".db").tempfile()?;
        let conn = Connection::open(file.path())?;
        Ok(Orders::init(conn, Some(file))?)
    }

    /// A new database file. An existing file is refused: a run starts from empty state and never reads an earlier run.
    pub fn create(path: &Path) -> anyhow::Result<Orders> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        let tables: u32 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
        if tables > 0 {
            bail!("{}: not empty; a run starts from an empty store", path.display());
        }
        Ok(Orders::init(conn, None)?)
    }

    /// The store lives for one run, and a crashed run is rerun from line 1, so it needs no journal and no fsync.
    fn init(conn: Connection, temp: Option<tempfile::NamedTempFile>) -> Result<Orders> {
        conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch("BEGIN")?;
        Ok(Orders { conn, pending: 0, _temp: temp })
    }

    fn tick(&mut self) -> Result<()> {
        self.pending += 1;
        if self.pending >= BATCH {
            self.conn.execute_batch("COMMIT; BEGIN")?;
            self.pending = 0;
        }
        Ok(())
    }
}

impl Record for Orders {
    fn result(&self, order_id: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .conn
            .prepare_cached("SELECT result FROM orders WHERE order_id = ?1")?
            .query_row([order_id], |r| r.get(0))
            .optional()?)
    }

    fn record(&mut self, order_id: &str, ask: &str, result: &str) -> anyhow::Result<()> {
        self.conn
            .prepare_cached("INSERT INTO orders (order_id, ask, result) VALUES (?1, ?2, ?3)")?
            .execute(params![order_id, ask, result])?;
        Ok(self.tick()?)
    }

    fn finish(self) -> anyhow::Result<()> {
        Ok(self.conn.execute_batch("COMMIT")?)
    }
}
