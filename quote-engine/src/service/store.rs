//! The run's record of every order, in SQLite: the dedupe key, and the ask and
//! the quote as JSON text, for replays and short-term audit.
//!
//! One row per order. A repeat is not a new order: the service replays the
//! first quote and stores nothing. The table is shaped by what the service must
//! look back up (the key, the first quote), not by the domain: the rest stays
//! JSON, queried with SQLite's JSON functions (`quote ->> '$.pickup_date'`). It
//! holds structural integrity only (keys, NOT NULL, UNIQUE); what a valid line
//! looks like is the application's promise, not re-checked here.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Result, params};

const SCHEMA: &str = "
CREATE TABLE orders (           -- rowid: arrival order (rows are never deleted)
    order_id TEXT NOT NULL UNIQUE,  -- the dedupe key
    ask      TEXT NOT NULL,         -- the order line, as received
    quote    TEXT NOT NULL          -- the line printed first (quoted or rejected)
);";

/// Rows per transaction.
const BATCH: u32 = 10_000;

pub struct Store {
    conn: Connection, // dropped first: closed before its file is deleted
    pending: u32,
    _temp: Option<tempfile::NamedTempFile>, // deleted on drop
}

impl Store {
    pub fn in_memory() -> Result<Store> {
        Store::init(Connection::open_in_memory()?, None)
    }

    /// A file in the system temp folder, deleted when the store is dropped. The
    /// default: as private to the run as `in_memory`, but the data sits in the
    /// page cache instead of the heap.
    pub fn temp() -> std::io::Result<Store> {
        let file = tempfile::Builder::new().prefix("quote-engine-").suffix(".db").tempfile()?;
        let conn = Connection::open(file.path()).map_err(std::io::Error::other)?;
        Store::init(conn, Some(file)).map_err(std::io::Error::other)
    }

    /// A new database file. An existing file is refused: a run starts from
    /// empty state and never reads an earlier run.
    pub fn create(path: &Path) -> Result<Store> {
        let conn = Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        let tables: u32 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
        if tables > 0 {
            return Err(rusqlite::Error::InvalidPath(path.to_owned()));
        }
        Store::init(conn, None)
    }

    /// The store lives for one run, and a crashed run is rerun from line 1, so
    /// it needs no journal and no fsync.
    fn init(conn: Connection, temp: Option<tempfile::NamedTempFile>) -> Result<Store> {
        conn.execute_batch("PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;")?;
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch("BEGIN")?;
        Ok(Store { conn, pending: 0, _temp: temp })
    }

    /// The quote printed the first time `order_id` was seen.
    pub fn quote(&self, order_id: &str) -> Result<Option<String>> {
        self.conn
            .prepare_cached("SELECT quote FROM orders WHERE order_id = ?1")?
            .query_row([order_id], |r| r.get(0))
            .optional()
    }

    pub fn record(&mut self, order_id: &str, ask: &str, quote: &str) -> Result<()> {
        self.conn
            .prepare_cached("INSERT INTO orders (order_id, ask, quote) VALUES (?1, ?2, ?3)")?
            .execute(params![order_id, ask, quote])?;
        self.tick()
    }

    pub fn finish(self) -> Result<()> {
        self.conn.execute_batch("COMMIT")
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
