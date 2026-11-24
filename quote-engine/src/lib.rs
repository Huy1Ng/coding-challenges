//! Merger Day quote engine. See DESIGN.md.
//!
//! - `core`: the domain. Ids, grams, dong and days only; no names, no IO.
//! - `edge`: input JSON and names → typed shipments; the output line.
//! - `service`: the application layer: dedupe, booking, the SQLite store.
//! - `load`: the shell that reads the data folder once.
#![forbid(unsafe_code)]

pub mod core;
pub mod edge;
pub mod load;
pub mod service;
