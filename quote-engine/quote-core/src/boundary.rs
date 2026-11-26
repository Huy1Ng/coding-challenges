/*! Containers, space: how places group into regions and provinces, the merger that redraws them, and the address schemes on either side of it (spec 2.4).

Substrate (`geo`: places and roads; `calendar`: days) never changes. Boundaries sit on it and change once, on the merger date. Fees, rules and hubs are facts that live inside them.
*/

use std::fmt::Debug;

use time::Date;

use super::geo::ProvinceId;

/// A region, numbered in order of first appearance as regions.json is read in provinces.json order. It keys a truck hub.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl RegionId {
    pub fn new(i: usize) -> Self {
        RegionId(i as u8)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// The containers one old province sits in. Neither changes with the date: the merger decides which of the two provinces applies.
#[derive(Clone, Copy, Debug)]
pub struct Province {
    pub region: RegionId,
    pub merge_into: ProvinceId, // the new province it belongs to from the merger; itself when the merger kept it
}

/// Which address scheme an order date reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AddressForm {
    Old, // before the merger: province and district
    New, // from the merger: province and ward
}

/** Every province's containers, and the day the merger redraws them (mapping.csv `effective_from`).

The merger is read against two days. The order date picks the address scheme, and with it the lane and the price. The pickup day picks the motorbike hub. So an order dated before the merger that slips past it is priced by the old boundaries and picked up by the new (spec 2.4 rule 6). `form` holds the one comparison, so the two readings cannot disagree about which day is the first of the new boundaries.
*/
pub struct Boundaries {
    merger: Date,
    provinces: Vec<Province>, // entry `i` is `ProvinceId(i)`, in provinces.json order
}

impl Boundaries {
    pub fn new(merger: Date, provinces: Vec<Province>) -> Self {
        Boundaries { merger, provinces }
    }

    pub fn merger(&self) -> Date {
        self.merger
    }

    /// Which boundaries are in force on `day`.
    pub fn form(&self, day: Date) -> AddressForm {
        if day < self.merger { AddressForm::Old } else { AddressForm::New }
    }

    /// `None` only for an id from another data folder.
    pub fn region(&self, p: ProvinceId) -> Option<RegionId> {
        self.provinces.get(p.index()).map(|x| x.region)
    }

    /// The new province `p` merges into, whatever the day; itself for an id from another data folder.
    pub fn new_province(&self, p: ProvinceId) -> ProvinceId {
        self.provinces.get(p.index()).map_or(p, |x| x.merge_into)
    }

    /// The province `p` belongs to on `day`: itself before the merger, its new province from it. What a motorbike hub follows.
    pub fn province_on(&self, p: ProvinceId, day: Date) -> ProvinceId {
        match self.form(day) {
            AddressForm::Old => p,
            AddressForm::New => self.new_province(p),
        }
    }
}

// ---- Address schemes: one order uses one scheme for both ends; its date picks it.

/** Both schemes store the old province an address is in: a place, where road distance starts and ends, and the origin its hub follows. The province the lane compares is a view of it.

Before the merger the two are the same. From it, the lane compares the new province, which is the old one's `merge_into`: the spec promises all wards of an old province go to one new province, so the old province decides the new one.
*/
pub trait Scheme: Copy + Debug {
    /// What LOCAL compares: a district before the merger, a ward after.
    type Locality: Eq + Copy;
    /// The old province: where road distance starts and ends.
    fn province(&self) -> ProvinceId;
    /// The province the lane compares: the address's own before the merger, its new province from it.
    fn lane_province(&self, b: &Boundaries) -> ProvinceId;
    fn locality(&self) -> Self::Locality;
}

/// A district, meaningful only inside one order: the edge numbers the two districts of `from` and `to` so that equal names get equal ids. Districts are not in the data (only presence is checked before the merger), so there is no global table to intern them in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DistrictId(u8);

/// A new ward of the mapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WardId(u32);

impl DistrictId {
    pub fn new(i: u8) -> Self {
        DistrictId(i)
    }
}

impl WardId {
    pub fn new(i: usize) -> Self {
        WardId(i as u32)
    }
}

/// Before the merger: old province and district. No ward field, so pre-merger code cannot read one.
#[derive(Clone, Copy, Debug)]
pub struct Legacy {
    province: ProvinceId,
    district: DistrictId,
}

/// The current address system, from the merger: a new ward, and the old province its wards came from (the spec's depot). Its new province is that province's `merge_into`. Both input formats resolve to it, so a mixed order prices like an unmixed one.
#[derive(Clone, Copy, Debug)]
pub struct Current {
    province: ProvinceId,
    ward: WardId,
}

impl Legacy {
    pub fn new(province: ProvinceId, district: DistrictId) -> Self {
        Legacy { province, district }
    }
}

impl Current {
    pub fn new(province: ProvinceId, ward: WardId) -> Self {
        Current { province, ward }
    }
}

impl Scheme for Legacy {
    type Locality = DistrictId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn lane_province(&self, _: &Boundaries) -> ProvinceId {
        self.province
    }
    fn locality(&self) -> DistrictId {
        self.district
    }
}

impl Scheme for Current {
    type Locality = WardId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn lane_province(&self, b: &Boundaries) -> ProvinceId {
        b.new_province(self.province)
    }
    fn locality(&self) -> WardId {
        self.ward
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn the_merger_redraws_provinces_from_its_day() {
        let (bd, hcm) = (ProvinceId::new(0), ProvinceId::new(1));
        let south = RegionId::new(0);
        let b = Boundaries::new(
            date!(2025 - 07 - 01),
            vec![Province { region: south, merge_into: hcm }, Province { region: south, merge_into: hcm }],
        );
        assert_eq!(b.form(date!(2025 - 06 - 30)), AddressForm::Old);
        assert_eq!(b.form(date!(2025 - 07 - 01)), AddressForm::New);
        assert_eq!(b.province_on(bd, date!(2025 - 06 - 30)), bd);
        assert_eq!(b.province_on(bd, date!(2025 - 07 - 01)), hcm); // Bình Dương joins Hồ Chí Minh
        assert_eq!(b.province_on(hcm, date!(2025 - 07 - 01)), hcm);
    }
}
