//! Spec 2.8 (AC-08): a repeated `order_id` replays its first line with `duplicate: true`, even if the rest differs, and takes no capacity.
// The helpers below are test code too; in a workspace clippy's `allow-unwrap-in-tests` covers only `#[test]` fns here.
#![allow(clippy::unwrap_used)]

use std::path::Path;

use quote_service::Engine;
use quote_service::orders::Orders;
use serde_json::{Value, json};

fn engine() -> Engine<Orders> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    Engine::load(&root.join("../../coding-challenge-4/data"), Orders::in_memory().unwrap()).unwrap()
}

fn order(id: &str, weight_g: Value) -> String {
    json!({
        "order_id": id, "created_at": "2025-06-28", "weight_g": weight_g,
        "from": {"ward": "Bến Nghé", "district": "Quận 1", "province": "Hồ Chí Minh"},
        "to": {"ward": "Tân Phong", "district": "Quận 7", "province": "Hồ Chí Minh"}
    })
    .to_string()
}

fn send(engine: &mut Engine<Orders>, line: &str) -> Value {
    let mut out = Vec::new();
    engine.handle(line, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

#[test]
fn a_duplicate_replays_the_first_line_and_takes_no_capacity() {
    let mut e = engine();
    let first = send(&mut e, &order("a", json!(25000)));
    let again = send(&mut e, &order("a", json!(30000))); // different body: ignored
    let mut expected = first.clone();
    expected["duplicate"] = json!(true);
    assert_eq!(again, expected);

    // Hồ Chí Minh has 60 kg of motorbike capacity on 06-28: "a" took 25, the replay took nothing, so the next 25 kg order still fits the same day.
    let b = send(&mut e, &order("b", json!(25000)));
    assert_eq!(b["pickup_date"], first["pickup_date"]);
}

#[test]
fn a_rejected_first_outcome_is_replayed_too() {
    let mut e = engine();
    let first = send(&mut e, &order("a", json!(0)));
    assert_eq!(first["reason"], "BAD_WEIGHT");
    let again = send(&mut e, &order("a", json!(1000))); // now valid: still the first answer
    assert_eq!(again["reason"], "BAD_WEIGHT");
    assert_eq!(again["duplicate"], true);
}
