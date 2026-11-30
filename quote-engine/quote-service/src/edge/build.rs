//! `RawOrder` → `Request`: the line parsed and its names looked up. Judges nothing: which miss is a rejection, and in which order, is `quote_core::pricing::Shipment::new`'s; `tests/check_order.rs` shows which reason each gives.

use super::name::Scratch;
use super::places::Places;
use super::raw::{NumberTooLargeError, RawAddress, RawOrder, field};
use quote_core::calendar::OrderDate;
use quote_core::geo::{Address, DistrictId};
use quote_core::pricing::Request;

/// Every number parsed and every name looked up, whatever the order's date. A number past `u64` stops the run here, so it is never hidden behind a reason.
pub fn request(places: &Places, names: &mut Scratch, raw: &RawOrder) -> Result<Request, NumberTooLargeError> {
    let [weight, l, w, h] = [&raw.weight_g, &raw.length_cm, &raw.width_cm, &raw.height_cm].map(|v| field(v.as_ref()));
    let (from_district, to_district) = districts(names, raw.from.district(), raw.to.district());
    Ok(Request {
        day: OrderDate(raw.created_at),
        from: address(places, names, &raw.from, from_district),
        to: address(places, names, &raw.to, to_district),
        weight: weight?,
        dims: [l?, w?, h?],
    })
}

/// With a district: old format, the province name is a depot and the address names a mapping row. Without: new format, the name is a province and the address names a new address of the mapping, whose row gives the depot. `district` is the id this end's district gets, if it has one.
fn address(places: &Places, names: &mut Scratch, a: &RawAddress, district: DistrictId) -> Address {
    let Some(named) = places.province(&a.province, names) else {
        return Address::UnknownProvince;
    };
    match a.district() {
        Some(name) => {
            let depot = places.depot(named.depot());
            match a.ward().and_then(|w| places.old_ward(named.depot(), name, w, names)) {
                Some(ward) => Address::OldFormat { depot, district, ward },
                None => Address::UnknownWard { depot, district },
            }
        }
        None => match a.ward().and_then(|w| places.new_address(named.province(), w, names)) {
            Some(row) => Address::NewFormat { depot: places.depot(row.depot), ward: row.id },
            None => Address::UnknownNewAddress,
        },
    }
}

/// The ids the two ends' districts get: equal names, equal ids. Ids mean nothing outside this order, and only where both ends have a district.
fn districts(names: &mut Scratch, from: Option<&str>, to: Option<&str>) -> (DistrictId, DistrictId) {
    let same = from.zip(to).is_some_and(|(f, t)| names.same(f, t));
    (DistrictId::new(0), DistrictId::new(if same { 0 } else { 1 }))
}
