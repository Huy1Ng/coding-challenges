//! `cargo test -p quote-service --test worked_examples`: every block of `tests/spec/worked-examples.json`, each from capacity with nothing used, compared line by line.
//!
//! The examples and the data folder they are worked against are vendored in `tests/spec/`, copied from the challenge (`coding-challenge-4/examples`, `coding-challenge-4/data`), so the crate's tests read nothing outside it. Refresh both together if the spec changes.

use std::fs;
use std::path::Path;

use quote_service::Engine;
use quote_service::orders::Orders;
use serde::Deserialize;
use serde_json::Value;

/// Blocks that need the real name normaliser (DESIGN §7). This test fails if one of them starts passing, so the list cannot go stale.
const PENDING: &[&str] = &[];

#[derive(Deserialize)]
struct Block {
    name: String,
    orders: Vec<Value>,
    expected: Vec<Value>,
}

#[test]
fn worked_examples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let blocks: Vec<Block> =
        serde_json::from_str(&fs::read_to_string(root.join("tests/spec/worked-examples.json")).unwrap()).unwrap();

    let mut wrong = Vec::new();
    let mut fixed = Vec::new();
    for block in &blocks {
        let mut engine = Engine::load(&root.join("tests/spec/data"), Orders::in_memory().unwrap()).unwrap();
        let mut diffs = Vec::new();
        for (order, expected) in block.orders.iter().zip(&block.expected) {
            let mut out = Vec::new();
            engine.handle(&order.to_string(), &mut out).unwrap();
            let got: Value = serde_json::from_slice(&out).unwrap();
            if &got != expected {
                diffs.push(format!("  expected {expected}\n  got      {got}"));
            }
        }
        match (diffs.is_empty(), PENDING.contains(&block.name.as_str())) {
            (false, false) => wrong.push(format!("{}\n{}", block.name, diffs.join("\n"))),
            (true, true) => fixed.push(block.name.clone()),
            _ => {}
        }
    }
    assert!(wrong.is_empty(), "wrong blocks:\n{}", wrong.join("\n"));
    assert!(fixed.is_empty(), "now passing, remove from PENDING: {fixed:?}");
}
