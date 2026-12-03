//! Spec 2.4: from the merger one order may mix the two address formats, and the old and the new address of a place give the same quote. Each order runs from capacity with nothing used (the spec's "two runs from the same state"), so no order takes room from another.
// The helpers below are test code too; in a workspace clippy's `allow-unwrap-in-tests` covers only `#[test]` fns here.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::path::Path;

use quote_service::Engine;
use quote_service::orders::Orders;
use serde_json::{Value, json};

/// The output line of one order, run alone, without its `order_id`.
fn quote(created_at: &str, from: &Value, to: &Value) -> Value {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut engine = Engine::load(&root.join("../../coding-challenge-4/data"), Orders::in_memory().unwrap()).unwrap();
    let order = json!({"order_id": "x", "created_at": created_at, "weight_g": 1500, "from": from, "to": to});
    let mut out = Vec::new();
    engine.handle(&order.to_string(), &mut out).unwrap();
    let mut line: Value = serde_json::from_slice(&out).unwrap();
    line.as_object_mut().unwrap().remove("order_id");
    line
}

/// Order-0007's two places, each written in both formats.
fn places() -> [[Value; 2]; 2] {
    [
        [
            json!({"ward": "Phú Cường", "district": "Thủ Dầu Một", "province": "Bình Dương"}),
            json!({"ward": "Thủ Dầu Một", "province": "Hồ Chí Minh"}),
        ],
        [
            json!({"ward": "Bến Nghé", "district": "Quận 1", "province": "Hồ Chí Minh"}),
            json!({"ward": "Sài Gòn", "province": "Hồ Chí Minh"}),
        ],
    ]
}

/// All four pairings (old → old, old → new, new → old, new → new) on one day: one quote.
fn every_pairing_quotes_alike(created_at: &str) -> Value {
    let [from, to] = places();
    let lines: Vec<Value> = from.iter().flat_map(|f| to.iter().map(|t| quote(created_at, f, t))).collect();
    for line in &lines {
        assert_eq!(line, &lines[0], "{created_at}: a pairing of formats changed the quote");
    }
    lines[0].clone()
}

#[test]
fn mixed_formats_after_the_merger_give_order_0007s_quote() {
    let line = every_pairing_quotes_alike("2025-07-07");
    assert_eq!(line["status"], "quoted");
    assert_eq!(line["lane"], "SAME_PROVINCE", "both in Hồ Chí Minh now");
    assert_eq!(line["total"], 26000);
}

/// From the roads date the distance runs from the old province of each end: Thủ Dầu Một leaves from Bình Dương in both formats.
#[test]
fn mixed_formats_route_from_the_same_old_province() {
    let line = every_pairing_quotes_alike("2025-09-08");
    assert_eq!(line["status"], "quoted");
    assert!(
        line["distance_km"].as_u64().is_some_and(|km| km > 0),
        "Bình Dương to Hồ Chí Minh is a road, not 0 km: {line}"
    );
}

#[test]
fn before_the_merger_a_new_format_end_is_missing_its_district() {
    let [from, to] = places();
    let [old_from, new_from] = &from;
    let [old_to, new_to] = &to;
    for (f, t) in [(old_from, new_to), (new_from, old_to)] {
        assert_eq!(quote("2025-06-30", f, t)["reason"], "MISSING_DISTRICT");
    }
}

#[test]
fn a_blank_district_is_no_district() {
    let blank = json!({"ward": "Bến Nghé", "district": "  ", "province": "Hồ Chí Minh"});
    assert_eq!(quote("2025-06-30", &blank, &blank)["reason"], "MISSING_DISTRICT");
}
