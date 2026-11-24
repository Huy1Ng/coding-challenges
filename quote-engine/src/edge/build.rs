//! `RawOrder` → `AnyShipment`, running the input checks in spec order (2.2 step 5, 2.4).

use super::gazetteer::Gazetteer;
use super::raw::{RawAddress, RawOrder, positive_whole};
use crate::core::era::{AnyShipment, InEffect};
use crate::core::parcel::{Dims, Parcel};
use crate::core::ref_data::{ProvinceId, RefData};
use crate::core::scheme::{DistrictId, Legacy, Merged};
use crate::run::outcome::Reason;

/// NO_PRICE_BOARD, UNKNOWN_PROVINCE, MISSING_DISTRICT, BAD_WEIGHT,
/// BAD_DIMENSIONS, then UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS for `from`, then `to`.
/// Each check looks at both addresses before the next one runs.
pub fn shipment(rd: &RefData, gaz: &Gazetteer, raw: &RawOrder) -> Result<AnyShipment, Reason> {
    let era = rd.in_effect(raw.created_at)?;
    let (Some(from_p), Some(to_p)) = (gaz.province(&raw.from.province), gaz.province(&raw.to.province)) else {
        return Err(Reason::UnknownProvince);
    };
    match era {
        InEffect::Legacy(era) => {
            let (Some(from_d), Some(to_d)) = (raw.from.district(), raw.to.district()) else {
                return Err(Reason::MissingDistrict);
            };
            let parcel = parcel(raw)?;
            let (from_d, to_d) = districts(from_d, to_d);
            Ok(AnyShipment::Legacy(era.shipment(Legacy::new(from_p, from_d), Legacy::new(to_p, to_d), parcel)))
        }
        InEffect::Merged(era) => {
            let parcel = parcel(raw)?;
            let from = merged(gaz, from_p, &raw.from)?;
            let to = merged(gaz, to_p, &raw.to)?;
            Ok(AnyShipment::Merged(era.shipment(from, to, parcel)))
        }
    }
}

fn parcel(raw: &RawOrder) -> Result<Parcel, Reason> {
    let weight = positive_whole(raw.weight_g.as_ref()).ok_or(Reason::BadWeight)?;
    let dims = match [&raw.length_cm, &raw.width_cm, &raw.height_cm] {
        [None, None, None] => None,
        [l, w, h] => match [l, w, h].map(|d| positive_whole(d.as_ref())) {
            [Some(l), Some(w), Some(h)] => Some(Dims::new(l, w, h)),
            _ => return Err(Reason::BadDimensions),
        },
    };
    Ok(Parcel::new(weight, dims))
}

/// Equal names get equal ids; ids mean nothing outside this order.
fn districts(from: &str, to: &str) -> (DistrictId, DistrictId) {
    use super::name::normalise;
    let same = normalise(from) == normalise(to);
    (DistrictId::new(0), DistrictId::new(if same { 0 } else { 1 }))
}

/// With a district: old format, must be a mapping row. Without: new format,
/// must be a new address of the mapping.
fn merged(gaz: &Gazetteer, province: ProvinceId, a: &RawAddress) -> Result<Merged, Reason> {
    match a.district() {
        Some(d) => a.ward().and_then(|w| gaz.old_address(province, d, w)).ok_or(Reason::UnknownWard),
        None => a.ward().and_then(|w| gaz.new_address(province, w)).ok_or(Reason::UnknownNewAddress),
    }
}
