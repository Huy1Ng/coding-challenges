//! Vehicles (spec 2.2 step 3, 2.5): a motorbike or a truck, and the fuel each burns. A motorbike burns petrol and a truck diesel, always, so a fuel price is read by vehicle. `FuelSchedule` is fuel prices by date (spec 2.4), read on the order date with `FuelSchedule::on`. Its first prices' date is the calendar start date: an order before it is NO_PRICE_BOARD.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::mem;

use time::Date;

use super::Dong;
use super::calendar::OrderDate;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vehicle {
    Motorbike,
    Truck,
}

/// A price for each fuel: petrol, which motorbikes burn, and diesel, which trucks burn. The prices on a day (`FuelSchedule`), or the price above which the surcharge starts (`Fees::surcharge_from`).
#[derive(Clone, Debug)]
pub struct FuelPrices {
    pub petrol: Dong,
    pub diesel: Dong,
}

impl FuelPrices {
    /// The price of what `v` burns.
    pub fn of(&self, v: Vehicle) -> Dong {
        match v {
            Vehicle::Motorbike => self.petrol,
            Vehicle::Truck => self.diesel,
        }
    }
}

/// Fuel prices by date: each set of prices from the date it takes effect until the next. The first set's date is the calendar start date (`calendar::CalendarStartDate`): no order is admitted before it, so on an order date there are always prices.
#[derive(Debug)]
pub struct FuelSchedule {
    start: Date,
    first: FuelPrices,
    later: BTreeMap<Date, FuelPrices>,
}

/// Two sets of fuel prices take effect on one day: neither may replace the other, so the load stops.
#[derive(PartialEq, Eq, Debug)]
pub struct DuplicatedFuelPricesError(pub Date);

impl FuelSchedule {
    /// Each row is a set of prices and the day it takes effect, in any order. `first` is any one of them: a schedule has at least one.
    pub fn collect(
        first: (Date, FuelPrices),
        rest: impl IntoIterator<Item = (Date, FuelPrices)>,
    ) -> Result<FuelSchedule, DuplicatedFuelPricesError> {
        let (mut start, mut first) = first;
        let mut later = BTreeMap::new();
        for (day, prices) in rest {
            let (day, prices) = match day.cmp(&start) {
                Ordering::Equal => return Err(DuplicatedFuelPricesError(day)),
                Ordering::Less => (mem::replace(&mut start, day), mem::replace(&mut first, prices)), // the earlier one starts; the other is a change
                Ordering::Greater => (day, prices),
            };
            match later.entry(day) {
                Entry::Occupied(_) => return Err(DuplicatedFuelPricesError(day)),
                Entry::Vacant(e) => {
                    e.insert(prices);
                }
            }
        }
        Ok(FuelSchedule { start, first, later })
    }

    /// The date of the first prices: the calendar start date.
    pub(crate) fn start(&self) -> Date {
        self.start
    }

    /// The prices in force on `day`: the latest on or before it. A new value, cloned from the schedule.
    pub fn on(&self, day: &OrderDate) -> FuelPrices {
        let FuelSchedule { first, later, .. } = self;
        later.range(..=Date::from(day)).next_back().map_or(first, |(_, prices)| prices).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Dong;
    use time::macros::date;

    fn prices(petrol: u64) -> FuelPrices {
        FuelPrices { petrol: Dong(petrol), diesel: Dong(0) }
    }

    #[test]
    fn the_prices_in_force_are_the_latest_on_or_before_the_day() {
        let schedule =
            FuelSchedule::collect((date!(2025 - 07 - 03), prices(2)), [(date!(2025 - 06 - 26), prices(1))]).unwrap();
        let petrol = |day| schedule.on(&OrderDate::any(day)).petrol;
        assert_eq!(schedule.start(), date!(2025 - 06 - 26)); // the earlier row starts, whichever came first
        assert_eq!(petrol(date!(2025 - 06 - 26)), Dong(1));
        assert_eq!(petrol(date!(2025 - 07 - 02)), Dong(1));
        assert_eq!(petrol(date!(2025 - 07 - 03)), Dong(2));
    }

    #[test]
    fn two_prices_on_one_day_are_refused() {
        let day = date!(2025 - 06 - 26);
        let twice = |first, rest: Vec<(Date, FuelPrices)>| FuelSchedule::collect(first, rest).map(|_| ());
        assert_eq!(twice((day, prices(1)), vec![(day, prices(2))]), Err(DuplicatedFuelPricesError(day)));
        assert_eq!(
            twice((date!(2025 - 07 - 03), prices(1)), vec![(day, prices(2)), (day, prices(3))]),
            Err(DuplicatedFuelPricesError(day))
        );
    }
}
