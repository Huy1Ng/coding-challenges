//! The answer for a quoted order.

use super::day::Day;
use super::lane::Lane;
use super::ledger::Booking;
use super::price::{Priced, Total};
use super::units::{Dong, Grams, Km};

/// Only from `Priced` + `Booking`, so every quote has taken capacity.
#[derive(Clone, Copy, Debug)]
pub struct Quote {
    lane: Lane,
    chargeable: Grams,
    base: Dong,
    surcharge: Dong,
    total: Total,
    distance: Option<Km>,
    pickup: Day,
    promised: Day,
}

impl Quote {
    pub fn new(p: &Priced, b: Booking) -> Quote {
        Quote {
            lane: p.lane,
            chargeable: p.chargeable,
            base: p.base,
            surcharge: p.surcharge,
            total: p.total,
            distance: p.routing.km(),
            pickup: b.pickup,
            promised: b.pickup + p.transit,
        }
    }

    pub fn lane(&self) -> Lane { self.lane }
    pub fn chargeable(&self) -> Grams { self.chargeable }
    pub fn base(&self) -> Dong { self.base }
    pub fn surcharge(&self) -> Dong { self.surcharge }
    pub fn total(&self) -> Total { self.total }
    pub fn distance(&self) -> Option<Km> { self.distance }
    pub fn pickup(&self) -> Day { self.pickup }
    pub fn promised(&self) -> Day { self.promised }
}
