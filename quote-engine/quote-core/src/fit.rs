/*! Spec 2.3, the last check: the stage `Routed → Fitted`. The order's hubs, and TOO_HEAVY: heavier than the daily capacity of its hub on the order date, even if a later hub, after the merger, is larger. It reads the capacity alone, never what is used, so a rejected parcel takes no room.

It runs before `price`, so a price is only worked out for a parcel that fits a hub: a parcel too heavy for any hub is TOO_HEAVY, never a price past `u64`. TOO_HEAVY is still the last reason an order can get: pricing raises none.
*/

use time::Date;

use super::fuel::EffectiveOrderDate;
use super::geo::Depot;
use super::hub::{CapacitySchedule, Hub, UnlistedHubError};
use super::merger::{AddressScheme, MergerDate};
use super::pricing::ChargeableGrams;
use super::routing::Routed;
use super::{Days, Grams, Km, Lane, Vehicle};

/// Why `fit` made no `Fitted`: TOO_HEAVY (an output line), or the run stops: the order's origin has no hub in capacity.json.
#[derive(PartialEq, Eq, Debug)]
pub enum FitError {
    TooHeavy,
    UnlistedHub(UnlistedHubError),
}

impl From<UnlistedHubError> for FitError {
    fn from(e: UnlistedHubError) -> Self {
        FitError::UnlistedHub(e)
    }
}

/// A routed order known to fit the daily capacity of its hub on its order day. Only `fit` makes one. Not `Clone`: `price` consumes it.
#[derive(Debug)]
pub struct Fitted {
    pub(super) day: EffectiveOrderDate,
    pub(super) lane: Lane,
    pub(super) chargeable: ChargeableGrams,
    pub(super) distance: Option<Km>,
    pub(super) vehicle: Vehicle,
    pub(super) extra_days: Days,
    pub(super) origin: Depot, // its province or region gives the hub
}

/// Stage `Routed → Fitted`: the hub of the order's origin for its vehicle on the order day, looked up first so an unlisted hub is never hidden behind TOO_HEAVY, then TOO_HEAVY against its capacity that day. Pure: reads the capacity, takes no room.
pub fn fit(capacity: &CapacitySchedule, merger: &MergerDate, routed: Routed) -> Result<Fitted, FitError> {
    let Routed { day, lane, origin, chargeable, distance, vehicle, extra_days } = routed;
    let today = Date::from(&day);
    let hub = match merger.scheme(&day) {
        AddressScheme::Old => Hub::of(vehicle, origin.old),
        AddressScheme::New => Hub::of(vehicle, origin.new),
    };
    let daily = capacity.query(hub).ok_or(UnlistedHubError { hub })?;
    let &Grams(today_g) = daily.at(today);
    let Grams(g) = Grams::from(&chargeable);
    if g > today_g {
        return Err(FitError::TooHeavy);
    }
    Ok(Fitted { day, lane, chargeable, distance, vehicle, extra_days, origin })
}
