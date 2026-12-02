//! `cargo test -p quote-service --test worked_examples`: every block of the challenge's `examples/worked-examples.json`, each from capacity with nothing used, compared line by line.
//!
//! The examples and the data folder they are worked against are the challenge's own (`coding-challenge-4/examples`, `coding-challenge-4/data`), read in place: one copy, so they cannot drift apart.

use std::fs;
use std::path::Path;

use quote_service::Engine;
use quote_service::orders::Orders;
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
struct Block {
    name: String,
    orders: Vec<Value>,
    expected: Vec<Value>,
}

#[test]
fn worked_examples() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let blocks: Vec<Block> = serde_json::from_str(
        &fs::read_to_string(root.join("../../coding-challenge-4/examples/worked-examples.json")).unwrap(),
    )
    .unwrap();

    let mut wrong = Vec::new();
    for block in &blocks {
        let mut engine =
            Engine::load(&root.join("../../coding-challenge-4/data"), Orders::in_memory().unwrap()).unwrap();
        let mut diffs = Vec::new();
        for (order, expected) in block.orders.iter().zip(&block.expected) {
            let mut out = Vec::new();
            engine.handle(&order.to_string(), &mut out).unwrap();
            let got: Value = serde_json::from_slice(&out).unwrap();
            if &got != expected {
                diffs.push(format!("  expected {expected}\n  got      {got}"));
            }
        }
        if !diffs.is_empty() {
            wrong.push(format!("{}\n{}", block.name, diffs.join("\n")));
        }
    }
    assert!(wrong.is_empty(), "wrong blocks:\n{}", wrong.join("\n"));
}
