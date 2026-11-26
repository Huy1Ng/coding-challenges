/*! The input checks as a typestate. The spec fixes their order (2.2 step 5, 2.3 step 5) and only the first failure is printed, so the order is part of the answer.

Each check takes the previous check's result: `dated → located → measured → resolved`. The states have private fields, so only the check before can make one, and the code that chains them (`build::shipment`) cannot skip or reorder a check. Inside a check, "both addresses before the next check" and "`from` before `to`" are still code.
*/

use quote_core::calendar::Schedule;
use quote_core::edition::{DistrictId, Edition, Legacy, LegacyAddress, Wards2025, Wards2025Address};
use quote_core::geo::Geo;
use quote_core::pricing::{Dims, Parcel, Shipment};
use quote_core::rules::{Rulebook, Terms};

use super::name::Scratch;
use super::places::{Named, Places};
use super::raw::{RawAddress, RawOrder, positive_whole};
use super::reason::Reason;

/// NO_PRICE_BOARD passed: a fuel board is in force on the order day, and the order's edition is known.
pub struct Dated<'r> {
    raw: &'r RawOrder<'r>,
    terms: Terms,
    edition: &'r Edition,
}

/// UNKNOWN_PROVINCE and MISSING_DISTRICT passed, for both addresses.
pub struct Located<'r> {
    raw: &'r RawOrder<'r>,
    terms: Terms,
    ends: Ends<'r>,
}

/// The two ends, per edition. In `Legacy` the addresses are complete here. In `Wards2025` the province names are known and the wards are still to be looked up.
enum Ends<'r> {
    Legacy { edition: &'r Legacy, from: LegacyAddress, to: LegacyAddress },
    Wards2025 { edition: &'r Wards2025, from: Named, to: Named },
}

/// BAD_WEIGHT and BAD_DIMENSIONS passed.
pub struct Measured<'r> {
    located: Located<'r>,
    parcel: Parcel,
}

/// NO_PRICE_BOARD.
pub fn dated<'r>(
    rulebook: &Rulebook,
    editions: &'r Schedule<Edition>,
    raw: &'r RawOrder<'r>,
) -> Result<Dated<'r>, Reason> {
    let terms = rulebook.terms(raw.created_at)?;
    Ok(Dated { raw, terms, edition: editions.in_force_or_first(raw.created_at) })
}

/// UNKNOWN_PROVINCE, then MISSING_DISTRICT (only in `Legacy`, where the ward is not used).
pub fn located<'r>(places: &Places, names: &mut Scratch, d: Dated<'r>) -> Result<Located<'r>, Reason> {
    let Dated { raw, terms, edition } = d;
    let (Some(from), Some(to)) = (places.province(&raw.from.province, names), places.province(&raw.to.province, names))
    else {
        return Err(Reason::UnknownProvince);
    };
    let ends = match edition {
        Edition::Legacy(edition) => {
            let (Some(from_d), Some(to_d)) = (raw.from.district(), raw.to.district()) else {
                return Err(Reason::MissingDistrict);
            };
            let (from_d, to_d) = districts(names, from_d, to_d);
            Ends::Legacy {
                edition,
                from: LegacyAddress::new(from.depot(), from_d),
                to: LegacyAddress::new(to.depot(), to_d),
            }
        }
        Edition::Wards2025(edition) => Ends::Wards2025 { edition, from, to },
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

/// In `Wards2025`: UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS, `from` first, then `to`. Then the shipment, its leg read in the order's edition.
pub fn resolved(places: &Places, names: &mut Scratch, geo: &Geo, m: Measured<'_>) -> Result<(Terms, Shipment), Reason> {
    let Measured { located: Located { raw, terms, ends }, parcel } = m;
    let leg = match ends {
        Ends::Legacy { edition, from, to } => edition.leg(geo, from, to),
        Ends::Wards2025 { edition, from, to } => {
            let from = wards_2025_address(places, names, from, &raw.from)?;
            let to = wards_2025_address(places, names, to, &raw.to)?;
            edition.leg(geo, from, to)
        }
    };
    Ok((terms, Shipment::new(leg, parcel)))
}

/// Equal names get equal ids; ids mean nothing outside this order.
fn districts(names: &mut Scratch, from: &str, to: &str) -> (DistrictId, DistrictId) {
    let same = names.same(from, to);
    (DistrictId::new(0), DistrictId::new(if same { 0 } else { 1 }))
}

/// With a district: old format, the name is a depot and the address must be a mapping row. Without: new format, the name is a province and the address must be a new address of the mapping.
fn wards_2025_address(
    places: &Places,
    names: &mut Scratch,
    name: Named,
    a: &RawAddress,
) -> Result<Wards2025Address, Reason> {
    match a.district() {
        Some(d) => a.ward().and_then(|w| places.old_address(name.depot(), d, w, names)).ok_or(Reason::UnknownWard),
        None => a.ward().and_then(|w| places.new_address(name.province(), w, names)).ok_or(Reason::UnknownNewAddress),
    }
}
