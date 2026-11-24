//! Dedupe and the ledger together: one owner, one invariant.
//!
//! Each `order_id` maps to exactly one outcome, and capacity is taken if and
//! only if that first outcome is a quote.

use std::collections::HashMap;

use super::outcome::{Outcome, Reason};
use crate::core::dispatch::{Fits, Hubs, Ledger};

#[derive(Default)]
pub struct Dispatch {
    seen: HashMap<String, Outcome>, // SeenIndex of DESIGN §10 replaces this
    ledger: Ledger,
}

pub enum Reply<'a> {
    Fresh(&'a Outcome),
    Replay(&'a Outcome), // printed with duplicate: true
}

impl Dispatch {
    /// A seen id replays its first outcome and `work` never runs: no parsing,
    /// no pricing, no capacity. A new id runs `work`, books a quote, and stores
    /// the outcome.
    pub fn submit(&mut self, hubs: &Hubs, id: &str, work: impl FnOnce() -> Result<Fits, Reason>) -> Reply<'_> {
        if self.seen.contains_key(id) {
            return Reply::Replay(&self.seen[id]);
        }
        let outcome = match work() {
            Ok(f) => Outcome::Quoted(self.ledger.book(hubs, &f)),
            Err(r) => Outcome::Rejected(r),
        };
        Reply::Fresh(self.seen.entry(id.to_owned()).or_insert(outcome))
    }
}
