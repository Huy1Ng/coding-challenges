//! Spec 2.2: lane, chargeable weight, base fee, surcharge and total, each its own step.

use super::Rejection;
use super::day::{Day, Days};
use super::era::Shipment;
use super::lane::{Lane, lane};
use super::ledger::hub_on;
use super::ref_data::{Blocks, FuelRule, LaneFee, ProvinceId, RefData, SurchargeRule, Vehicle};
use super::route::Routing;
use super::scheme::Scheme;
use super::units::{Dong, Grams, Percent, Rounded};

/// Spec 2.2 step 3: a step is each full 1,000 VND above the reference price.
const FUEL_STEP: Dong = Dong(1_000);
/// Spec 2.2 step 4: the total is rounded to the nearest 1,000 VND, half up.
const TOTAL_STEP: Dong = Dong(1_000);

pub type Total = Rounded<Dong>;

/// First block, plus one `per_extra_block` for every started extra block.
pub fn base_fee(fee: &LaneFee, blocks: &Blocks, g: Grams) -> Dong {
    let extra_blocks = g.0.saturating_sub(blocks.first().0).div_ceil(blocks.extra().0);
    fee.first_block + fee.per_extra_block * extra_blocks
}

/// `per_step` percent of the base per full step above the reference, capped, rounded down.
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Dong {
    let steps = price.0.saturating_sub(rule.reference.0) / FUEL_STEP.0;
    let percent = (steps * u64::from(s.per_step.0)).min(u64::from(s.cap.0));
    base * Percent(percent as u32)
}

pub fn total(base: Dong, surcharge: Dong) -> Total {
    (base + surcharge).round_half_up(TOTAL_STEP)
}

/// Everything an order needs before it takes capacity. Only `price` builds one.
#[derive(Clone, Copy, Debug)]
pub struct Priced {
    pub(super) lane: Lane,
    pub(super) routing: Routing,
    pub(super) vehicle: Vehicle,
    pub(super) origin: ProvinceId, // the hub follows it (ledger::hub_on)
    pub(super) day: Day,
    pub(super) chargeable: Grams, // fits the hub on `day`
    pub(super) base: Dong,
    pub(super) surcharge: Dong,
    pub(super) total: Total,
    pub(super) transit: Days, // lane transit plus extra days for distance
}

/// Pure: reads only `RefData`. Rejects in spec order: NO_ROUTE, then TOO_HEAVY.
pub fn price<L: Scheme>(rd: &RefData, s: &Shipment<L>) -> Result<Priced, Rejection> {
    let (era, from, to) = (s.era(), s.from(), s.to());
    let lane = lane(&rd.geo, from, to);
    let fee = rd.fees.lane(lane);
    let routing = era.route(&rd.roads, from, to)?;
    let vehicle = routing.vehicle(fee.vehicle);
    let g = s.parcel().chargeable();

    // The last check. Done before the fee arithmetic, which then works on a
    // weight bounded by a hub's capacity and so cannot overflow.
    let hub = hub_on(rd, vehicle, from.province(), era.day());
    if g > rd.capacity.at(hub, era.day()) {
        return Err(Rejection::TooHeavy);
    }

    let base = base_fee(fee, &rd.fees.blocks, g);
    let fuel = rd.fees.fuel(vehicle);
    let surcharge = surcharge(base, era.fuel().price(fuel.fuel), fuel, &rd.fees.surcharge);
    Ok(Priced {
        lane,
        routing,
        vehicle,
        origin: from.province(),
        day: era.day(),
        chargeable: g,
        base,
        surcharge,
        total: total(base, surcharge),
        transit: fee.transit + routing.extra_days(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::ref_data::Fuel;

    fn fee(first: u64, extra: u64) -> LaneFee {
        LaneFee { first_block: Dong(first), per_extra_block: Dong(extra), vehicle: Vehicle::Truck, transit: Days(2) }
    }

    #[test]
    fn base_fee_counts_started_blocks() {
        let blocks = Blocks::new(Grams(1000), Grams(500)).unwrap();
        let f = fee(30_000, 5_000);
        assert_eq!(base_fee(&f, &blocks, Grams(800)), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1000)), Dong(30_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1001)), Dong(35_000));
        assert_eq!(base_fee(&f, &blocks, Grams(1500)), Dong(35_000));
        assert_eq!(base_fee(&fee(22_000, 4_000), &blocks, Grams(2200)), Dong(34_000)); // spec 2.2: three started blocks
    }

    #[test]
    fn surcharge_counts_full_steps_rounds_down_and_caps() {
        let diesel = FuelRule { fuel: Fuel::Diesel, reference: Dong(18_000) };
        let s = SurchargeRule { per_step: Percent(3), cap: Percent(15) };
        assert_eq!(surcharge(Dong(35_000), Dong(19_707), &diesel, &s), Dong(1_050)); // order-0001
        assert_eq!(surcharge(Dong(35_000), Dong(17_000), &diesel, &s), Dong(0)); // below the reference
        assert_eq!(surcharge(Dong(35_000), Dong(18_999), &diesel, &s), Dong(0)); // no full step
        assert_eq!(surcharge(Dong(35_000), Dong(99_000), &diesel, &s), Dong(5_250)); // capped at 15%
        assert_eq!(surcharge(Dong(33_333), Dong(19_000), &diesel, &s), Dong(999)); // 999.99 rounds down
    }

    #[test]
    fn total_rounds_half_up_to_1000() {
        assert_eq!(total(Dong(35_000), Dong(1_050)).get(), Dong(36_000));
        assert_eq!(total(Dong(15_000), Dong(450)).get(), Dong(15_000));
        assert_eq!(total(Dong(15_000), Dong(500)).get(), Dong(16_000));
        assert_eq!(total(Dong(15_000), Dong(499)).get(), Dong(15_000));
    }
}
