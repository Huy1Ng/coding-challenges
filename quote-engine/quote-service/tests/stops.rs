//! What an error leaves behind. The core books all or nothing, so an error is `Refused`: nothing changed and the engine takes the next line. Only a failed record, after its booking took room, is `Inconsistent`: the engine answers no more lines. Run on `MemoryRecord`, the wasm build's record, and on a record that fails.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use quote_service::record::{MemoryRecord, Record};
use quote_service::{Engine, HandleError};
use serde_json::{Value, json};

fn engine() -> Engine<MemoryRecord> {
    engine_with(MemoryRecord::default())
}

fn engine_with<R: Record>(record: R) -> Engine<R> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    Engine::load(&root.join("../../coding-challenge-4/data"), record).unwrap()
}

/// A record whose writes fail, as a full disk would.
struct FullDisk;

impl Record for FullDisk {
    fn result(&self, _order_id: &str) -> anyhow::Result<Option<String>> {
        Ok(None)
    }

    fn record(&mut self, _order_id: &str, _ask: &str, _result: &str) -> anyhow::Result<()> {
        anyhow::bail!("disk full")
    }

    fn finish(self) -> anyhow::Result<()> {
        Ok(())
    }
}

fn order(id: &str, created_at: &str, weight_g: Value) -> String {
    json!({
        "order_id": id, "created_at": created_at, "weight_g": weight_g,
        "from": {"ward": "Phú Cường", "district": "Thủ Dầu Một", "province": "Bình Dương"},
        "to": {"ward": "Bến Nghé", "district": "Quận 1", "province": "Hồ Chí Minh"}
    })
    .to_string()
}

fn send<R: Record>(engine: &mut Engine<R>, line: &str) -> Result<Value, HandleError> {
    let mut out = Vec::new();
    engine.handle(line, &mut out)?;
    Ok(serde_json::from_slice(&out).unwrap())
}

#[test]
fn a_refused_line_changes_nothing_and_the_engine_goes_on() {
    let mut engine = engine();
    let broken = [
        "not json".to_owned(),
        json!({"order_id": "no-date"}).to_string(),    // a missing key
        order("past-u64", "2025-06-30", json!(1e30)),  // a number past u64: refused before the core
        order("not-a-day", "2025-02-30", json!(1500)), // not a real date
        order("late", "9999-12-31", json!(1500)), // a fatal error from the core: room found on the last day, the promise past the calendar
    ];
    for line in &broken {
        assert!(matches!(send(&mut engine, line), Err(HandleError::Refused(_))), "{line}");
    }
    let quote = send(&mut engine, &order("order-0001", "2025-06-30", json!(1500))).unwrap();
    assert_eq!(quote["status"], "quoted");
    assert_eq!(quote["duplicate"], false);
    engine.finish().unwrap();
}

#[test]
fn a_failed_record_leaves_the_engine_inconsistent() {
    let mut engine = engine_with(FullDisk);
    let first = send(&mut engine, &order("order-0001", "2025-06-30", json!(1500))).unwrap_err();
    assert!(matches!(&first, HandleError::Inconsistent(_)), "{first}");
    assert!(first.to_string().contains("disk full"), "{first}");

    let next = send(&mut engine, &order("order-0002", "2025-06-30", json!(1500))).unwrap_err();
    assert!(matches!(&next, HandleError::Inconsistent(_)), "{next}");
    assert_eq!(next.to_string(), "capacity and the record disagree since order order-0001: disk full");
    assert!(engine.finish().is_err());
}
