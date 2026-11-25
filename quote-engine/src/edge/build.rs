//! `RawOrder` → the order's `Terms` and `Shipment`, running the input checks in spec order (2.2 step 5, 2.4).

use super::gazetteer::Gazetteer;
use super::raw::{RawAddress, RawOrder, positive_whole};
use crate::core::calendar::{AddressForm, Calendar, Terms};
use crate::core::geo::{DistrictId, Geo, Leg, Legacy, Merged, ProvinceId};
use crate::core::outcome::Reason;
use crate::core::pricing::{Dims, Parcel, Shipment};

/// NO_PRICE_BOARD, UNKNOWN_PROVINCE, MISSING_DISTRICT, BAD_WEIGHT, BAD_DIMENSIONS, then UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS for `from`, then `to`. Each check looks at both addresses before the next one runs.
pub fn shipment(calendar: &Calendar, gaz: &Gazetteer, geo: &Geo, raw: &RawOrder) -> Result<(Terms, Shipment), Reason> {
    let terms = calendar.terms(raw.created_at)?;
    let (Some(from_p), Some(to_p)) = (gaz.province(&raw.from.province), gaz.province(&raw.to.province)) else {
        return Err(Reason::UnknownProvince);
    };
    let shipment = match calendar.address_form(raw.created_at) {
        AddressForm::Old => {
            let (Some(from_d), Some(to_d)) = (raw.from.district(), raw.to.district()) else {
                return Err(Reason::MissingDistrict);
            };
            let parcel = parcel(raw)?;
            let (from_d, to_d) = districts(from_d, to_d);
            Shipment::new(Leg::new(geo, Legacy::new(from_p, from_d), Legacy::new(to_p, to_d)), parcel)
        }
        AddressForm::New => {
            let parcel = parcel(raw)?;
            let from = merged(gaz, from_p, &raw.from)?;
            let to = merged(gaz, to_p, &raw.to)?;
            Shipment::new(Leg::new(geo, from, to), parcel)
        }
    };
    Ok((terms, shipment))
}

fn parcel(raw: &RawOrder) -> Result<Parcel, Reason> {
    let weight = positive_whole(raw.weight_g.as_ref()).ok_or(Reason::BadWeight)?;
    match [&raw.length_cm, &raw.width_cm, &raw.height_cm] {
        [None, None, None] => Ok(Parcel::Weighed(weight)),
        [l, w, h] => match [l, w, h].map(|d| positive_whole(d.as_ref())) {
            [Some(l), Some(w), Some(h)] => Ok(Parcel::Measured { weight, dims: Dims::new(l, w, h) }),
            _ => Err(Reason::BadDimensions),
        },
    }
}

/// Equal names get equal ids; ids mean nothing outside this order.
fn districts(from: &str, to: &str) -> (DistrictId, DistrictId) {
    use super::name::normalise;
    let same = normalise(from) == normalise(to);
    (DistrictId::new(0), DistrictId::new(if same { 0 } else { 1 }))
}

/// With a district: old format, must be a mapping row. Without: new format, must be a new address of the mapping.
fn merged(gaz: &Gazetteer, province: ProvinceId, a: &RawAddress) -> Result<Merged, Reason> {
    match a.district() {
        Some(d) => a.ward().and_then(|w| gaz.old_address(province, d, w)).ok_or(Reason::UnknownWard),
        None => a.ward().and_then(|w| gaz.new_address(province, w)).ok_or(Reason::UnknownNewAddress),
    }
}
