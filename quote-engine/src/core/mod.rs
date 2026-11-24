//! The functional core: no IO, no clock, no mutable state, no names.

pub mod day;
pub mod era;
pub mod lane;
pub mod ledger;
pub mod parcel;
pub mod price;
pub mod quote;
pub mod ref_data;
pub mod route;
pub mod scheme;
pub mod units;

/// What the core can reject. A business answer, not a failure: it becomes an output line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    NoRoute,
    TooHeavy,
}
