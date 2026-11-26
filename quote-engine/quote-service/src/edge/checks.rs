/*! The input checks as a typestate. The spec fixes their order (2.2 step 5, 2.3 step 5) and only the first failure is printed, so the order is part of the answer.

Each check takes the previous check's result: `dated → located → measured → resolved`. The states have private fields, so only the check before can make one, and the code that chains them (`build::shipment`) cannot skip or reorder a check. Inside a check, "both addresses before the next check" and "`from` before `to`" are still code.
*/

use quote_core::boundary::{AddressForm, Boundaries, Current, DistrictId, Legacy};
use quote_core::geo::{Geo, ProvinceId};
use quote_core::leg::Leg;
use quote_core::pricing::{Dims, Parcel, Shipment};
use quote_core::rules::{Rules, Terms};

use super::name::Scratch;
use super::places::Places;
use super::raw::{RawAddress, RawOrder, positive_whole};
use super::reason::Reason;

/// NO_PRICE_BOARD passed: a fuel board is in force on the order day.
pub struct Dated<'r> {
    raw: &'r RawOrder<'r>,
    terms: Terms,
    form: AddressForm,
}

/// UNKNOWN_PROVINCE and MISSING_DISTRICT passed, for both addresses.
pub struct Located<'r> {
    raw: &'r RawOrder<'r>,
    terms: Terms,
    ends: Ends,
}

/// Before the merger the addresses are complete here. From it, the provinces are known and the wards are still to be looked up.
enum Ends {
    Old { from: Legacy, to: Legacy },
    New { from: ProvinceId, to: ProvinceId },
}

/// BAD_WEIGHT and BAD_DIMENSIONS passed.
pub struct Measured<'r> {
    located: Located<'r>,
    parcel: Parcel,
}

/// NO_PRICE_BOARD.
pub fn dated<'r>(rules: &Rules, bounds: &Boundaries, raw: &'r RawOrder<'r>) -> Result<Dated<'r>, Reason> {
    let terms = rules.terms(raw.created_at)?;
    Ok(Dated { raw, terms, form: bounds.form(raw.created_at) })
}

/// UNKNOWN_PROVINCE, then MISSING_DISTRICT (only before the merger, where the ward is not used).
pub fn located<'r>(places: &Places, names: &mut Scratch, d: Dated<'r>) -> Result<Located<'r>, Reason> {
    let Dated { raw, terms, form } = d;
    let (Some(from), Some(to)) = (places.province(&raw.from.province, names), places.province(&raw.to.province, names))
    else {
        return Err(Reason::UnknownProvince);
    };
    let ends = match form {
        AddressForm::Old => {
            let (Some(from_d), Some(to_d)) = (raw.from.district(), raw.to.district()) else {
                return Err(Reason::MissingDistrict);
            };
            let (from_d, to_d) = districts(names, from_d, to_d);
            Ends::Old { from: Legacy::new(from, from_d), to: Legacy::new(to, to_d) }
        }
        AddressForm::New => Ends::New { from, to },
    };
    Ok(Located { raw, terms, ends })
}

/// BAD_WEIGHT, then BAD_DIMENSIONS.
pub fn measured(located: Located<'_>) -> Result<Measured<'_>, Reason> {
    let raw = located.raw;
    let weight = positive_whole(raw.weight_g.as_ref()).ok_or(Reason::BadWeight)?;
    let parcel = match [&raw.length_cm, &raw.width_cm, &raw.height_cm] {
        [None, None, None] => Parcel::WeightOnly(weight),
        [l, w, h] => match [l, w, h].map(|d| positive_whole(d.as_ref())) {
            [Some(l), Some(w), Some(h)] => Parcel::Measured { weight, dims: Dims::new(l, w, h) },
            _ => return Err(Reason::BadDimensions),
        },
    };
    Ok(Measured { located, parcel })
}

/// From the merger: UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS, `from` first, then `to`. Then the shipment.
pub fn resolved(
    places: &Places,
    names: &mut Scratch,
    geo: &Geo,
    bounds: &Boundaries,
    m: Measured<'_>,
) -> Result<(Terms, Shipment), Reason> {
    let Measured { located: Located { raw, terms, ends }, parcel } = m;
    let leg = match ends {
        Ends::Old { from, to } => Leg::new(geo, bounds, from, to),
        Ends::New { from, to } => {
            let from = current(places, names, from, &raw.from)?;
            let to = current(places, names, to, &raw.to)?;
            Leg::new(geo, bounds, from, to)
        }
    };
    Ok((terms, Shipment::new(leg, parcel)))
}

/// Equal names get equal ids; ids mean nothing outside this order.
fn districts(names: &mut Scratch, from: &str, to: &str) -> (DistrictId, DistrictId) {
    let same = names.same(from, to);
    (DistrictId::new(0), DistrictId::new(if same { 0 } else { 1 }))
}

/// With a district: old format, must be a mapping row. Without: new format, must be a new address of the mapping.
fn current(places: &Places, names: &mut Scratch, province: ProvinceId, a: &RawAddress) -> Result<Current, Reason> {
    match a.district() {
        Some(d) => a.ward().and_then(|w| places.old_address(province, d, w, names)).ok_or(Reason::UnknownWard),
        None => a.ward().and_then(|w| places.new_address(province, w, names)).ok_or(Reason::UnknownNewAddress),
    }
}
