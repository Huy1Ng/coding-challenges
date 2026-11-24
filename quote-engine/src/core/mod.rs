//! The functional core: no IO and no names. Every function completes from its
//! arguments alone: no files, stdin, network or clock. Mutation is fine
//! (`Ledger::book(&mut self)`); reaching outside the arguments is not.

pub mod calendar;
pub mod dispatch;
pub mod geo;
pub mod outcome;
pub mod pricing;

/// What the core can reject. A business answer, not a failure: it becomes an output line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    NoRoute,
    TooHeavy,
}
