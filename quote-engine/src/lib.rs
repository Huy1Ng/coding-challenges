//! Merger Day quote engine. See DESIGN.md.
//!
//! - `core`: pure domain. Ids, grams, dong and days only; no names, IO or clock.
//! - `edge`: input JSON and names → typed shipments.
//! - `run`:  the only mutable state (`Dispatch`) and the output writer.
//! - `load`: the shell that reads the data folder once.
#![forbid(unsafe_code)]

pub mod core;
pub mod edge;
pub mod load;
pub mod run;
