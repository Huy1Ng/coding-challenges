/*! The functional core: no IO and no names. Every function completes from its arguments alone: no files, stdin, network or clock. Mutation is fine (`book(&mut Ledger, ..)`); reaching outside the arguments is not.

The data comes in three layers, each built on the ones before. Substrate never changes: places and roads (`geo`), days (`calendar`). Containers group it: editions in space (`edition`, one per drawing of the map) and effective periods in time (`calendar::Schedule`). Facts live inside the containers: fees per lane and dated rules (`rules::Rulebook`), hub capacity per province or region and period (`dispatch`).

Each module owns a stage: its vocabulary and the one function from the previous stage's type to its own (`pricing::price`: `Shipment → Priced`; `dispatch::quote`: `Priced → Quote`; `dispatch::book`: `Quote → Booking`). This file is the entry point: it re-exports the stages and chains them in `process`, so the story reads in one place.
*/
#![forbid(unsafe_code)]

pub mod calendar;
pub mod dispatch;
pub mod edition;
pub mod geo;
pub mod leg;
pub mod pricing;
pub mod rules;

pub use dispatch::{book, quote};
pub use pricing::price;

use calendar::{OutOfCalendarError, Schedule};
use dispatch::{Booking, HubNotOnBoardError, Hubs, Ledger, NotQuoted};
use edition::Edition;
use pricing::{MoneyOverflowError, Shipment};
use rules::{Fees, Terms};

/* The shared vocabulary. Each unit is its own type, so a signature that takes `Grams` rejects `Dong`. The field is public: any number is a valid amount, and a body that mixes units unpacks them on purpose (`let Grams(g) = ..`).
Arithmetic stays on the unpacked numbers, and the types add no operators. Where input or data can push a value past its type, the step checks it and says what that means (a rejection or an error), or saturates where the bound is the spec's own answer (a floor of zero, a cap); elsewhere plain operators, which panic on overflow in every build (`overflow-checks`), so only a bug reaches one.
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

// ---- The flow: Shipment → Priced → Quote → Booking, one stage per module

/// Why `process` made no booking: a business answer (an output line; the run goes on) or a fatal error (the run stops). Match it with no wildcard, so neither is taken for the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotBooked {
    Rejected(Rejection),
    OutOfCalendar(OutOfCalendarError),
    HubNotOnBoard(HubNotOnBoardError),
    MoneyOverflow(MoneyOverflowError),
}

impl From<NotQuoted> for NotBooked {
    fn from(n: NotQuoted) -> NotBooked {
        match n {
            NotQuoted::Rejected(r) => NotBooked::Rejected(r),
            NotQuoted::HubNotOnBoard(n) => NotBooked::HubNotOnBoard(n),
            NotQuoted::MoneyOverflow(m) => NotBooked::MoneyOverflow(m),
        }
    }
}

impl From<Rejection> for NotBooked {
    fn from(r: Rejection) -> NotBooked {
        NotBooked::Rejected(r)
    }
}

impl From<OutOfCalendarError> for NotBooked {
    fn from(e: OutOfCalendarError) -> NotBooked {
        NotBooked::OutOfCalendar(e)
    }
}

/// The whole flow for one order, in one process. Across machines, call the steps instead: `price` and `quote` anywhere, `book` where the hub's ledger lives.
pub fn process(
    ledger: &mut Ledger,
    terms: &Terms,
    fees: &Fees,
    editions: &Schedule<Edition>,
    hubs: &Hubs,
    s: Shipment,
) -> Result<Booking, NotBooked> {
    let priced = price(terms, fees, s)?;
    let quote = quote(hubs, editions, priced)?;
    Ok(book(ledger, hubs, editions, quote)?)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::num::{NonZeroU32, NonZeroU64};

    use time::macros::date;

    use super::*;
    use dispatch::{CapacityBoard, Hub};
    use edition::{DistrictId, Legacy, LegacyAddress, Place, ProvinceId, RegionId, Wards2025};
    use geo::{Depot, Geo};
    use pricing::Parcel;
    use rules::{
        Blocks, DistanceRule, Fuel, FuelBoard, FuelRule, FuelRules, Lanes, Posted, Routing, Rulebook, Service,
        SurchargeRule,
    };

    /** The whole flow on order-0001 of the worked examples: 1,500 g from Bình Dương to Hồ Chí Minh on 2025-06-30. A tutorial: it builds every input from public constructors, the way `load` and the edge do.

    The world: two depots, each its own province until the merger, in one region, the real `fees.json` and first fuel board, merger on 07-01 and roads from 09-01, so this order reads old addresses and picks its vehicle by lane. The spec's answer: SAME_REGION, base 35,000, surcharge 1,050, total 36,000, pickup 06-30, promised 07-02.
    */
    #[test]
    fn process_prices_quotes_and_books_order_0001() {
        // The tables, built once per run.
        let (binh_duong, ho_chi_minh) = (ProvinceId::new(0).unwrap(), ProvinceId::new(1).unwrap());
        let south = RegionId::new(0).unwrap();
        let posted = Posted::Board(FuelBoard { petrol: Dong(21_507), diesel: Dong(19_707) });
        let fuel = Schedule::new(Posted::NotYet, BTreeMap::from([(date!(2025 - 06 - 26), posted)]));
        let rule = DistanceRule::new(Km(100), NonZeroU32::new(200).unwrap());
        let routing = Schedule::new(Routing::ByLane, BTreeMap::from([(date!(2025 - 09 - 01), Routing::ByRoad(rule))]));
        let place = |province| Place { province, region: south };
        let legacy = Legacy::new(vec![place(binh_duong), place(ho_chi_minh)]);
        let wards = Wards2025::new(vec![place(ho_chi_minh); 2]); // Bình Dương joins Hồ Chí Minh
        let editions = Schedule::new(
            Edition::Legacy(legacy),
            BTreeMap::from([(date!(2025 - 07 - 01), Edition::Wards2025(wards))]),
        );
        let geo = Geo::new(2, &[]).unwrap();
        let service = |first, extra, vehicle, transit| Service {
            first_block_fee: Dong(first),
            per_extra_block_fee: Dong(extra),
            vehicle,
            transit_days: Days(transit),
        };
        let fees = Fees {
            blocks: Blocks::new(Grams(1000), NonZeroU64::new(500).unwrap()),
            lanes: Lanes {
                local: service(15_000, 3_000, Vehicle::Motorbike, 0),
                same_province: service(22_000, 4_000, Vehicle::Motorbike, 1),
                same_region: service(30_000, 5_000, Vehicle::Truck, 2),
                cross_region: service(38_000, 6_000, Vehicle::Truck, 3),
            },
            fuel: FuelRules {
                motorbike: FuelRule { fuel: Fuel::Petrol, reference: Dong(20_000) },
                truck: FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) },
            },
            surcharge: SurchargeRule { per_step: 3, cap: 15 },
        };
        let rulebook = Rulebook::new(fees, fuel, routing);
        let mut board = CapacityBoard::default();
        board.set(Hub::Province(binh_duong), Grams(60_000));
        board.set(Hub::Province(ho_chi_minh), Grams(60_000));
        board.set(Hub::Region(south), Grams(500_000));
        let boards = Schedule::new(board, BTreeMap::new()); // one board, so it covers every day
        let hubs = Hubs::new(boards, &editions, [0, 1].into_iter().map(|i| Depot::new(i).unwrap())).unwrap();

        // The order, as the edge builds it from JSON.
        let terms = rulebook.terms(date!(2025 - 06 - 30)).unwrap();
        let Edition::Legacy(legacy) = editions.on(terms.day()) else { panic!("before the merger") };
        let from = LegacyAddress::new(Depot::new(0).unwrap(), DistrictId::new(0)); // Thủ Dầu Một, Bình Dương
        let to = LegacyAddress::new(Depot::new(1).unwrap(), DistrictId::new(1)); // Quận 1, Hồ Chí Minh
        let chargeable = Parcel::WeightOnly(NonZeroU64::new(1500).unwrap()).chargeable().unwrap();
        let shipment = Shipment::new(legacy.leg(&geo, from, to), chargeable);

        let booking = process(&mut Ledger::default(), &terms, rulebook.fees(), &editions, &hubs, shipment).unwrap();
        assert_eq!(booking.lane, leg::Lane::SameRegion); // two provinces, one region
        assert_eq!(booking.price, pricing::Price::new(Dong(35_000), Dong(1_050)).unwrap()); // 30,000 + one extra block; diesel 19,707: one step of 3%
        assert_eq!(Dong::from(booking.price.total()), Dong(36_000));
        assert_eq!((booking.pickup, booking.promised), (date!(2025 - 06 - 30), date!(2025 - 07 - 02))); // SAME_REGION: 2 days
    }
}
