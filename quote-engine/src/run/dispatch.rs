//! Dedupe and the ledger together: one owner, one invariant.
//!
//! Each `order_id` maps to exactly one outcome, and capacity is taken if and
//! only if that first outcome is a quote.

use std::collections::HashMap;

use super::outcome::{Outcome, Reason};
use crate::core::ledger::Ledger;
use crate::core::price::Priced;
use crate::core::quote::Quote;
use crate::core::ref_data::RefData;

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
    pub fn submit(&mut self, rd: &RefData, id: &str, work: impl FnOnce() -> Result<Priced, Reason>) -> Reply<'_> {
        if self.seen.contains_key(id) {
            return Reply::Replay(&self.seen[id]);
        }
        let outcome = match work() {
            Ok(p) => Outcome::Quoted(Quote::new(&p, self.ledger.book(rd, &p))),
            Err(r) => Outcome::Rejected(r),
        };
        Reply::Fresh(self.seen.entry(id.to_owned()).or_insert(outcome))
    }
}
