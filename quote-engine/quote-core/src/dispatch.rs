/*! Spec 2.3, dispatch: the last stage, `Priced → Quote`: the first day the parcel fits in its hubs (`hub`), the promise, and only then is the room taken. TOO_HEAVY, the check before it, is `fit`'s.

The hubs are the one piece of state a run changes. The core keeps none of its own: the caller owns the `Hubs` and lends them, `&mut`, to `dispatch` alone, so the signature says which step changes state and every other stage is plainly pure.
*/

use time::Date;

use super::calendar::OutOfCalendarError;
use super::geo::AddressSchemeSchedule;
use super::hub::{CapacitySchedule, Hubs, UnlistedHubError};
use super::pricing::{ChargeableGrams, Price, Priced};
use super::routing::Distance;
use super::{Days, Lane};

/// Why `dispatch` made no `Quote`; either way the run stops. A hub the walk reaches that capacity.json does not list (spec 2.1 broken), or a pickup or promised day past the calendar.
#[derive(PartialEq, Eq, Debug)]
pub enum DispatchError {
    UnlistedHub(UnlistedHubError),
    OutOfCalendar(OutOfCalendarError),
}

impl From<UnlistedHubError> for DispatchError {
    fn from(e: UnlistedHubError) -> Self {
        DispatchError::UnlistedHub(e)
    }
}

impl From<OutOfCalendarError> for DispatchError {
    fn from(e: OutOfCalendarError) -> Self {
        DispatchError::OutOfCalendar(e)
    }
}

/** Stage `Priced → Quote`: finds room in the order's hubs, in arrival order (`hub::Hubs::find`; `capacity` gives each hub's daily capacity and `schemes` the hub of each day), adds the promise (the pickup plus transit, plus any extra days for distance), then takes the room.

All or nothing: every way it fails comes before the take, so an error leaves the hubs as they were. Neither error is a rejection: an unlisted hub breaks spec 2.1, and a pickup or promised day past year 9999 is a machine limit.
*/
pub fn dispatch(
    hubs: &mut Hubs,
    capacity: &CapacitySchedule,
    schemes: &AddressSchemeSchedule,
    priced: Priced,
) -> Result<Quote, DispatchError> {
    let Priced { day, lane, chargeable, distance, price, transit, extra_days, vehicle, origin } = priced;
    let slot = hubs.find(capacity, schemes, vehicle, origin, &chargeable, day)?; // takes nothing
    let promised = slot.pickup().promise(transit, extra_days)?; // a failure drops the slot: still nothing taken
    let pickup = slot.take();
    Ok(Quote { lane, chargeable, price, distance, pickup, promised })
}

/// The spec's quote: the price and its days, printed as `"status": "quoted"`. Plain data to read: only `dispatch` makes one, since only the core makes its two dates.
#[derive(Debug)]
pub struct Quote {
    pub lane: Lane,
    pub chargeable: ChargeableGrams,
    pub price: Price,
    pub distance: Distance,
    pub pickup: PickupDate,
    pub promised: PromisedDeliveryDate,
}

/// The day an order is picked up: the first day from its order date on with room in its hub. A hub makes one (`new`) on the day it took that room; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PickupDate(Date);

/// The day a parcel is promised to arrive: its pickup, plus transit, plus any extra days for distance. Only `PickupDate::promise` makes one; it reads as a `Date` (`From`), never the other way.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct PromisedDeliveryDate(Date);

impl PickupDate {
    /// For a hub only: `day` is the day its room was taken.
    pub(crate) fn new(day: Date) -> PickupDate {
        PickupDate(day)
    }

    /// The pickup plus transit, then plus the extra days for distance.
    fn promise(&self, transit: Days, extra_days: Days) -> Result<PromisedDeliveryDate, OutOfCalendarError> {
        let PickupDate(day) = self;
        Ok(PromisedDeliveryDate(extra_days.after(transit.after(*day)?)?))
    }
}

impl From<PickupDate> for Date {
    fn from(pickup: PickupDate) -> Date {
        let PickupDate(day) = pickup;
        day
    }
}

impl From<PromisedDeliveryDate> for Date {
    fn from(promised: PromisedDeliveryDate) -> Date {
        let PromisedDeliveryDate(day) = promised;
        day
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    #[test]
    fn the_promise_adds_transit_then_extra_days() {
        let promised = PickupDate::new(date!(2025 - 06 - 30)).promise(Days(2), Days(1)).unwrap();
        assert_eq!(Date::from(promised), date!(2025 - 07 - 03));
    }

    #[test]
    fn a_promise_past_the_calendar_is_out_of_calendar() {
        let last = PickupDate::new(date!(9999 - 12 - 31));
        assert_eq!(last.promise(Days(1), Days(0)), Err(OutOfCalendarError));
    }
}
