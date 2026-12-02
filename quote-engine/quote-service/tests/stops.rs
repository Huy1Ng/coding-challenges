//! What an error leaves behind. The core dispatches all or nothing, so an error is `Refused`: nothing changed and the engine takes the next line. Only a failed record, after its quote took room, is `Inconsistent`: the engine answers no more lines. Run on `MemoryRecord`, the wasm build's record, and on a record that fails.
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

/// Hà Giang has no motorbike hub in the example capacity.json: the order breaks spec 2.1, so it is refused, and the error spells the hub and the day.
#[test]
fn an_order_from_an_unlisted_hub_is_refused_and_named() {
    let mut engine = engine();
    let ha_giang = json!({"ward": "Quang Trung", "district": "Hà Giang", "province": "Hà Giang"});
    let line = json!({
        "order_id": "unlisted", "created_at": "2025-06-30", "weight_g": 1500, "from": ha_giang, "to": ha_giang
    })
    .to_string();
    let e = send(&mut engine, &line).unwrap_err();
    assert!(matches!(&e, HandleError::Refused(_)), "{e}");
    assert_eq!(
        e.to_string(),
        "order unlisted: the motorbike hub of Hà Giang has no capacity in capacity.json on 2025-06-30 (spec 2.1: orders only use hubs that are in the file)"
    );
}
