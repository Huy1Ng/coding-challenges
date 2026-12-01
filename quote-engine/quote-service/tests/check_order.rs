//! The input checks, in the spec's order (2.2 step 5, 2.3 step 5): each order below breaks two rules, and only the first is printed. The order lives in one function (`quote_core::pricing::Shipment::new`); these cases pin it, including both addresses before the next check, and `from` before `to`.

use std::path::Path;

use quote_service::Engine;
use quote_service::orders::Orders;
use serde_json::{Value, json};

#[test]
fn the_first_failing_check_is_the_reason() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let data = root.join("../../coding-challenge-4/data");
    let good = json!({"ward": "Bến Nghé", "district": "Quận 1", "province": "Hồ Chí Minh"});
    let order = |created_at: &str, from: Value, to: Value, parcel: Value| {
        let mut o = json!({"order_id": "x", "created_at": created_at, "from": from, "to": to});
        if let (Some(o), Some(p)) = (o.as_object_mut(), parcel.as_object()) {
            o.extend(p.clone());
        }
        o.to_string()
    };
    let (before, after) = ("2025-06-28", "2025-07-07"); // the merger is 2025-07-01

    let cases = [
        (
            "NO_PRICE_BOARD before UNKNOWN_PROVINCE",
            order(
                "2025-06-01",
                json!({"province": "Atlantis", "district": "1"}),
                good.clone(),
                json!({"weight_g": 1000}),
            ),
            "NO_PRICE_BOARD",
        ),
        (
            "UNKNOWN_PROVINCE (to) before MISSING_DISTRICT (from): both addresses per check",
            order(
                before,
                json!({"province": "Hồ Chí Minh"}),
                json!({"province": "Atlantis", "district": "1"}),
                json!({"weight_g": 1000}),
            ),
            "UNKNOWN_PROVINCE",
        ),
        (
            "MISSING_DISTRICT before BAD_WEIGHT",
            order(before, good.clone(), json!({"province": "Hồ Chí Minh"}), json!({"weight_g": 0})),
            "MISSING_DISTRICT",
        ),
        (
            "BAD_WEIGHT before BAD_DIMENSIONS",
            order(before, good.clone(), good.clone(), json!({"weight_g": 0, "length_cm": 10})),
            "BAD_WEIGHT",
        ),
        (
            "BAD_DIMENSIONS before UNKNOWN_WARD",
            order(
                after,
                json!({"ward": "Nowhere", "district": "Quận 1", "province": "Hồ Chí Minh"}),
                good.clone(),
                json!({"weight_g": 1000, "length_cm": 10}),
            ),
            "BAD_DIMENSIONS",
        ),
        (
            "UNKNOWN_WARD (from) before UNKNOWN_NEW_ADDRESS (to): from first",
            order(
                after,
                json!({"ward": "Nowhere", "district": "Quận 1", "province": "Hồ Chí Minh"}),
                json!({"ward": "Nowhere", "province": "Hồ Chí Minh"}),
                json!({"weight_g": 1000}),
            ),
            "UNKNOWN_WARD",
        ),
        (
            "UNKNOWN_NEW_ADDRESS (to) once from resolves",
            order(
                after,
                good.clone(),
                json!({"ward": "Nowhere", "province": "Hồ Chí Minh"}),
                json!({"weight_g": 1000}),
            ),
            "UNKNOWN_NEW_ADDRESS",
        ),
    ];

    for (name, line, reason) in cases {
        let mut engine = Engine::load(&data, Orders::in_memory().unwrap()).unwrap();
        let mut out = Vec::new();
        engine.handle(&line, &mut out).unwrap();
        let answer: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(answer["reason"], reason, "{name}");
    }
}
