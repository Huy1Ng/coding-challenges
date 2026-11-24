//! What applies on one order date, and shipments that cannot disagree with it.

use std::marker::PhantomData;

use super::Rejection;
use super::day::Day;
use super::parcel::Parcel;
use super::price::{Priced, price};
use super::ref_data::{FuelBoard, RefData};
use super::route::RoadRules;
use super::scheme::{Legacy, Merged, Scheme};

/// The rules in effect on one day. The variant is the scheme.
pub enum InEffect {
    Legacy(Era<Legacy>), // day < merger
    Merged(Era<Merged>), // day >= merger
}

/// One day and what applies on it. `L` is a label only.
///
/// The fields are private and only `RefData::in_effect` builds an era, choosing
/// `L` from the date. So an `Era<Legacy>` dated after the merger cannot exist.
#[derive(Clone, Copy)]
pub struct Era<L: Scheme> {
    day: Day,
    fuel: FuelBoard,
    by_road: Option<RoadRules>, // Some from the roads date
    scheme: PhantomData<L>,
}

impl RefData {
    pub fn in_effect(&self, day: Day) -> Result<InEffect, Rejection> {
        let fuel = *self.fuel.at(day).ok_or(Rejection::NoPriceBoard)?;
        let by_road = (day >= self.roads.from).then_some(self.roads.rules);
        Ok(if day < self.merger {
            InEffect::Legacy(Era::new(day, fuel, by_road))
        } else {
            InEffect::Merged(Era::new(day, fuel, by_road))
        })
    }
}

impl<L: Scheme> Era<L> {
    fn new(day: Day, fuel: FuelBoard, by_road: Option<RoadRules>) -> Self {
        Era { day, fuel, by_road, scheme: PhantomData }
    }

    pub fn day(&self) -> Day {
        self.day
    }

    pub fn fuel(&self) -> FuelBoard {
        self.fuel
    }

    pub fn by_road(&self) -> Option<RoadRules> {
        self.by_road
    }

    /// Both addresses must be in the era's scheme.
    pub fn shipment(self, from: L, to: L, parcel: Parcel) -> Shipment<L> {
        Shipment { era: self, from, to, parcel }
    }
}

/// An order the core can price. Only `Era::shipment` builds one.
pub struct Shipment<L: Scheme> {
    era: Era<L>,
    from: L,
    to: L,
    parcel: Parcel,
}

impl<L: Scheme> Shipment<L> {
    pub fn era(&self) -> &Era<L> {
        &self.era
    }
    pub fn from(&self) -> &L {
        &self.from
    }
    pub fn to(&self) -> &L {
        &self.to
    }
    pub fn parcel(&self) -> &Parcel {
        &self.parcel
    }
}

pub enum AnyShipment {
    Legacy(Shipment<Legacy>),
    Merged(Shipment<Merged>),
}

impl AnyShipment {
    /// The only place the era is matched. Everything below is generic over `L`.
    pub fn price(&self, rd: &RefData) -> Result<Priced, Rejection> {
        match self {
            AnyShipment::Legacy(s) => price(rd, s),
            AnyShipment::Merged(s) => price(rd, s),
        }
    }
}
