/*! The engine in the browser: `QuoteEngine` takes one order line and returns one output line, as the CLI does per line of stdin. The challenge's data folder (`coding-challenge-4/data`) is baked in, and the record of orders is in memory, so a page's engine starts empty and lives as long as the object.

The same `Engine` as the CLI, so the same `HandleError`s, matched another way: the CLI stops at its first error, the page shows it and goes on. A `Refused` line changed nothing (the core dispatches all or nothing); `Inconsistent` needs a failed record, which cannot happen to `MemoryRecord`.
*/
#![forbid(unsafe_code)]

use anyhow::Result;
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use quote_service::load::{self, DataFiles};
use quote_service::record::MemoryRecord;
use quote_service::{Engine, HandleError};

const DATA: DataFiles = DataFiles {
    provinces: include_str!("../../../coding-challenge-4/data/provinces.json"),
    regions: include_str!("../../../coding-challenge-4/data/regions.json"),
    mapping: include_str!("../../../coding-challenge-4/data/mapping.csv"),
    roads: include_str!("../../../coding-challenge-4/data/roads.json"),
    fees: include_str!("../../../coding-challenge-4/data/fees.json"),
    fuel_prices: include_str!("../../../coding-challenge-4/data/fuel-prices.json"),
    capacity: include_str!("../../../coding-challenge-4/data/capacity.json"),
};

#[wasm_bindgen]
pub struct QuoteEngine {
    engine: Engine<MemoryRecord>,
}

#[wasm_bindgen]
impl QuoteEngine {
    /// The baked-in data folder, compiled, with nothing used of any hub and no order seen.
    #[wasm_bindgen(constructor)]
    pub fn new() -> Result<QuoteEngine, JsError> {
        let data = load::compile(&DATA).map_err(js)?;
        Ok(QuoteEngine { engine: Engine::new(data, MemoryRecord::default()) })
    }

    /// One order line in, one output line out, without its newline. Errs as `Engine::handle` does.
    pub fn handle(&mut self, line: &str) -> Result<String, JsError> {
        let mut out = Vec::new();
        match self.engine.handle(line, &mut out) {
            Ok(()) => {}
            // The page shows a refused line and takes the next: nothing changed. An inconsistent engine needs a record that fails, which `MemoryRecord` is not; were one to come, every later line errs the same way and Reset makes a new engine.
            Err(e @ (HandleError::Refused(_) | HandleError::Inconsistent(_))) => {
                return Err(JsError::new(&e.to_string()));
            }
        }
        let answer = String::from_utf8(out).map_err(|e| JsError::new(&e.to_string()))?; // built from `String`s
        Ok(answer.trim_end().to_owned())
    }
}

/// The names in the baked-in data, for the form's suggestions: `{"provinces": [..], "districts": [..], "wards": [..]}`, in file order, each once. Wards are old and new together.
#[wasm_bindgen]
pub fn names() -> Result<String, JsError> {
    names_json().map_err(js)
}

/// The mapping.csv columns the suggestions use.
#[derive(Deserialize)]
struct MappingNames {
    old_district: String,
    old_ward: String,
    new_ward: String,
}

fn names_json() -> Result<String> {
    let provinces: Vec<String> = serde_json::from_str(DATA.provinces)?;
    let mut reader = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(DATA.mapping.as_bytes());
    let (mut districts, mut wards) = (Vec::new(), Vec::new());
    for row in reader.deserialize() {
        let MappingNames { old_district, old_ward, new_ward } = row?;
        once(&mut districts, old_district);
        once(&mut wards, old_ward);
        once(&mut wards, new_ward);
    }
    Ok(serde_json::json!({ "provinces": provinces, "districts": districts, "wards": wards }).to_string())
}

fn once(names: &mut Vec<String>, name: String) {
    if !names.contains(&name) {
        names.push(name);
    }
}

fn js(e: anyhow::Error) -> JsError {
    JsError::new(&format!("{e:#}"))
}
