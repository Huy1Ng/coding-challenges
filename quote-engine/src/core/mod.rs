//! The functional core: no IO and no names. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`Ledger::book(&mut self)`); reaching outside the arguments is not.

pub mod calendar;
pub mod dispatch;
pub mod geo;
pub mod outcome;
pub mod pricing;

// The shared vocabulary. Quantities are named, not wrapped: the spec has one currency and one unit per quantity.
pub type Grams = u64;
pub type Dong = u64;
pub type Percent = u32;
/// Road distance; whole kilometres, as in roads.json.
pub type Km = u32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

/// What the core can reject. A business answer, not a failure: it becomes an output line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    NoRoute,
    TooHeavy,
}
