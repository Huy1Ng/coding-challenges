/*! The functional core: no IO and no names. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`book(&mut Ledger, ..)`); reaching outside the arguments is not.

The data comes in three layers, each built on the ones before. Substrate never changes: places and roads (`geo`), days (`calendar`). Containers group it: boundaries in space (`boundary`, redrawn once by the merger) and effective periods in time (`calendar::Timeline`). Facts live inside the containers: fees and deliveries per lane (`pricing`, `leg`), dated rules (`rules`), hub capacity per boundary and period (`dispatch`).

Each module owns a stage: its vocabulary and the one function from the previous stage's type to its own (`pricing::price`: `Shipment → Priced`; `dispatch::quote`: `Priced → Quote`; `dispatch::book`: `Quote → Booking`). This file is the entry point: it re-exports the stages and chains them in `process`, so the story reads in one place.
*/
#![forbid(unsafe_code)]

pub mod boundary;
pub mod calendar;
pub mod dispatch;
pub mod geo;
pub mod leg;
pub mod pricing;
pub mod rules;

pub use dispatch::{book, quote};
pub use pricing::price;

use boundary::Boundaries;
use calendar::OutOfCalendar;
use dispatch::{Booking, Hubs, Ledger};
use leg::Deliveries;
use pricing::{Fees, Shipment};
use rules::Terms;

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

/// One `T` per vehicle, by name: built field by field, so no vehicle can take another's value. `get` is exhaustive.
#[derive(Debug)]
pub struct PerVehicle<T> {
    pub motorbike: T,
    pub truck: T,
}

impl<T> PerVehicle<T> {
    pub fn get(&self, v: Vehicle) -> &T {
        match v {
            Vehicle::Motorbike => &self.motorbike,
            Vehicle::Truck => &self.truck,
        }
    }
}

/// What the core can reject. A business answer, not a failure: it becomes an output line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rejection {
    NoPriceBoard,
    NoRoute,
    TooHeavy,
}

// ---- The flow: Shipment → Priced → Quote → Booking, one stage per module

/// Why `process` made no booking: a business answer (an output line; the run goes on) or a machine failure (the run stops). Match it with no wildcard, so neither is taken for the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotBooked {
    Rejected(Rejection),
    OutOfCalendar,
}

impl From<Rejection> for NotBooked {
    fn from(r: Rejection) -> NotBooked {
        NotBooked::Rejected(r)
    }
}

impl From<OutOfCalendar> for NotBooked {
    fn from(_: OutOfCalendar) -> NotBooked {
        NotBooked::OutOfCalendar
    }
}

/// The whole flow for one order, in one process. Across machines, call the steps instead: `price` and `quote` anywhere, `book` where the hub's ledger lives.
pub fn process(
    ledger: &mut Ledger,
    terms: &Terms,
    fees: &Fees,
    deliveries: &Deliveries,
    bounds: &Boundaries,
    hubs: &Hubs,
    s: Shipment,
) -> Result<Booking, NotBooked> {
    let priced = price(terms, fees, deliveries, s)?;
    let quote = quote(hubs, bounds, priced)?;
    Ok(book(ledger, hubs, bounds, quote)?)
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU64;

    use time::macros::date;

    use super::*;
    use boundary::{DistrictId, Legacy, Province, RegionId};
    use calendar::Timeline;
    use dispatch::{Hub, HubRoom};
    use geo::{Geo, ProvinceId};
    use leg::{Delivery, Leg, PerLane};
    use pricing::{Blocks, FuelRule, Parcel, Rate, SurchargeRule};
    use rules::{Fuel, FuelBoard, RoadRules, Rules};

    /** The whole flow on order-0001 of the worked examples: 1,500 g from Bình Dương to Hồ Chí Minh on 2025-06-30. A tutorial: it builds every input from public constructors, the way `load` and the edge do.

    The world: two provinces of one region, the real `fees.json` and first fuel board, merger on 07-01 and roads from 09-01, so this order reads old addresses and picks its vehicle by lane. The spec's answer: SAME_REGION, base 35,000, surcharge 1,050, total 36,000, pickup 06-30, promised 07-02.
    */
    #[test]
    fn process_prices_quotes_and_books_order_0001() {
        // The tables, built once per run.
        let (binh_duong, ho_chi_minh, south) = (ProvinceId::new(0), ProvinceId::new(1), RegionId::new(0));
        let fuel =
            Timeline::new(vec![(date!(2025 - 06 - 26), FuelBoard { petrol: Dong(21_507), diesel: Dong(19_707) })]);
        let roads = Timeline::new(vec![(date!(2025 - 09 - 01), RoadRules::new(Km(100), Km(200)).unwrap())]);
        let rules = Rules::new(fuel.unwrap(), roads.unwrap());
        let bounds = Boundaries::new(
            date!(2025 - 07 - 01),
            vec![
                Province { region: south, merge_into: ho_chi_minh }, // Bình Dương joins Hồ Chí Minh at the merger
                Province { region: south, merge_into: ho_chi_minh },
            ],
        );
        let geo = Geo::new(2, &[]);
        let rate = |first, extra| Rate { first_block: Dong(first), per_extra_block: Dong(extra) };
        let fees = Fees {
            blocks: Blocks::new(Grams(1000), Grams(500)).unwrap(),
            rates: PerLane {
                local: rate(15_000, 3_000),
                same_province: rate(22_000, 4_000),
                same_region: rate(30_000, 5_000),
                cross_region: rate(38_000, 6_000),
            },
            fuel: PerVehicle {
                motorbike: FuelRule { fuel: Fuel::Petrol, reference: Dong(20_000) },
                truck: FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) },
            },
            surcharge: SurchargeRule { per_step: 3, cap: 15 },
        };
        let delivery = |vehicle, transit| Delivery { vehicle, transit: Days(transit) };
        let deliveries = PerLane {
            local: delivery(Vehicle::Motorbike, 0),
            same_province: delivery(Vehicle::Motorbike, 1),
            same_region: delivery(Vehicle::Truck, 2),
            cross_region: delivery(Vehicle::Truck, 3),
        };
        let mut board = HubRoom::new(2, 1);
        board.set(Hub::Province(binh_duong), Grams(60_000)).unwrap();
        board.set(Hub::Province(ho_chi_minh), Grams(60_000)).unwrap();
        board.set(Hub::Region(south), Grams(500_000)).unwrap();
        let boards = Timeline::new(vec![(date!(2025 - 06 - 26), board)]).unwrap();
        let hubs = Hubs::new(boards, &bounds);

        // The order, as the edge builds it from JSON.
        let terms = rules.terms(date!(2025 - 06 - 30)).unwrap();
        let from = Legacy::new(binh_duong, DistrictId::new(0)); // Thủ Dầu Một
        let to = Legacy::new(ho_chi_minh, DistrictId::new(1)); // Quận 1
        let parcel = Parcel::WeightOnly(NonZeroU64::new(1500).unwrap());
        let shipment = Shipment::new(Leg::new(&geo, &bounds, from, to), parcel);

        let booking = process(&mut Ledger::default(), &terms, &fees, &deliveries, &bounds, &hubs, shipment).unwrap();
        assert_eq!(booking.lane, leg::Lane::SameRegion); // two provinces, one region
        assert_eq!(booking.price, pricing::Price { base: Dong(35_000), surcharge: Dong(1_050) }); // 30,000 + one extra block; diesel 19,707: one step of 3%
        assert_eq!(Dong::from(booking.price.total()), Dong(36_000));
        assert_eq!((booking.pickup, booking.promised), (date!(2025 - 06 - 30), date!(2025 - 07 - 02))); // SAME_REGION: 2 days
    }
}
