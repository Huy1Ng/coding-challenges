//! The functional core: no IO and no names. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`Ledger::book(&mut self)`); reaching outside the arguments is not.
#![forbid(unsafe_code)]

pub mod calendar;
pub mod dispatch;
pub mod geo;
pub mod outcome;
pub mod pricing;

use calendar::{OutOfCalendar, Terms};
use dispatch::{Booking, Hubs, Ledger, Quote};
use geo::Geo;
use pricing::{Fees, Shipment};

/* The shared vocabulary. Each unit is its own type, so a signature that takes `Grams` rejects `Dong`. The field is public: any number is a valid amount, and a body that mixes units unpacks them on purpose (`let Grams(g) = ..`).
Arithmetic stays on the unpacked numbers, saturating, as before; the types add no operators.
*/
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Grams(pub u64);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Dong(pub u64);

/// Road distance; whole kilometres, as in roads.json.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Km(pub u32);

/// A span of whole days: transit, extra days for distance. `Days::after(date)` adds it to a date.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct Days(pub u32);

/// A ratio, not a unit.
pub type Percent = u32;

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

/// From the order: every core check, in spec order (NO_ROUTE, then TOO_HEAVY). Pure and independent of bookings, so it can run in parallel. Consumes the shipment, so one shipment makes at most one `Quote`.
pub fn quote(terms: &Terms, fees: &Fees, geo: &Geo, hubs: &Hubs, s: Shipment) -> Result<Quote, Rejection> {
    hubs.fits(pricing::price(terms, fees, geo, &s)?)
}

/// From the capacity: takes room on the first day the hub has it, in arrival order. Rejects nothing; fails only with `OutOfCalendar`, a machine error. Consumes the quote, so a quote books once.
pub fn book(ledger: &mut Ledger, hubs: &Hubs, quote: Quote) -> Result<Booking, OutOfCalendar> {
    ledger.book(hubs, quote)
}
