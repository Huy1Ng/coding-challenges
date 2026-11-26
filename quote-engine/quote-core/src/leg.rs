//! Spec 2.2 step 1 and 2.5: one order's two addresses, how they relate (the lane), and the provinces road distance runs between. Per order; the places themselves are `geo`'s.

use std::fmt::Debug;

use super::geo::{Geo, ProvinceId};
use super::{Days, Km, Vehicle};

// ---- Address schemes: one order uses one scheme for both ends; its date picks it.

/** Both schemes store the old province an address is in: a node of the road graph, and the origin its hub follows. The province the lane compares is a view of it.

Before the merger the two are the same. From it, the lane compares the new province, which is the old one's `successor`: the spec promises all wards of an old province go to one new province, so the old province decides the new one.
*/
pub trait Scheme: Copy + Debug {
    /// What LOCAL compares: a district before the merger, a ward after.
    type Locality: Eq + Copy;
    /// The old province: where road distance starts and ends.
    fn province(&self) -> ProvinceId;
    /// The province the lane compares: the address's own before the merger, its new province from it.
    fn lane_province(&self, geo: &Geo) -> ProvinceId;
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

/// The current address system, from the merger: a new ward, and the old province its wards came from (the spec's depot). Its new province is that province's `successor`. Both input formats resolve to it, so a mixed order prices like an unmixed one.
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
    fn lane_province(&self, _: &Geo) -> ProvinceId {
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
    fn lane_province(&self, geo: &Geo) -> ProvinceId {
        geo.province(self.province).map_or(self.province, |p| p.successor)
    }
    fn locality(&self) -> WardId {
        self.ward
    }
}

// ---- The lane (spec 2.2 step 1): how the two addresses relate.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lane {
    Local,
    SameProvince,
    SameRegion,
    CrossRegion,
}

impl Lane {
    pub fn as_str(self) -> &'static str {
        match self {
            Lane::Local => "LOCAL",
            Lane::SameProvince => "SAME_PROVINCE",
            Lane::SameRegion => "SAME_REGION",
            Lane::CrossRegion => "CROSS_REGION",
        }
    }
}

/// One `T` per lane, by name: built field by field, so no lane can take another's value. `get` is exhaustive: a new `Lane` must be given its value here.
#[derive(Debug)]
pub struct PerLane<T> {
    pub local: T,
    pub same_province: T,
    pub same_region: T,
    pub cross_region: T,
}

impl<T> PerLane<T> {
    pub fn get(&self, l: Lane) -> &T {
        match l {
            Lane::Local => &self.local,
            Lane::SameProvince => &self.same_province,
            Lane::SameRegion => &self.same_region,
            Lane::CrossRegion => &self.cross_region,
        }
    }
}

/// How a lane delivers: its vehicle before the roads date, and its transit time. Not a fee: it shapes the route and the promised day, not the price.
#[derive(Clone, Copy, Debug)]
pub struct Delivery {
    pub vehicle: Vehicle,
    pub transit: Days,
}

pub type Deliveries = PerLane<Delivery>;

/// Written once for both schemes: `L::Locality` is a district or a ward.
fn lane<L: Scheme>(geo: &Geo, a: &L, b: &L) -> Lane {
    let (pa, pb) = (a.lane_province(geo), b.lane_province(geo));
    if pa != pb {
        return if geo.region(pa) == geo.region(pb) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}

// ---- The leg: what pricing needs from the two addresses, whatever form they came in

/// The lane, and the old provinces of both ends: road distance runs between them, and the hub follows `from`.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    lane: Lane,
    from: ProvinceId,
    to: ProvinceId,
}

impl Leg {
    /// Both ends in one address form: any `Scheme`, so a new form is a new `impl Scheme`, not a new constructor.
    pub fn new<L: Scheme>(geo: &Geo, from: L, to: L) -> Leg {
        Leg { lane: lane(geo, &from, &to), from: from.province(), to: to.province() }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }

    /// The old province the parcel leaves from; dispatch turns it into a hub.
    pub fn origin(&self) -> ProvinceId {
        self.from
    }

    /// Road distance between the two ends; `None` when no road joins them. Asked only from the roads date (`route`).
    pub fn km(&self, geo: &Geo) -> Option<Km> {
        geo.km(self.from, self.to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{Province, Provinces, RegionId};

    /// Bình Dương merges into Hồ Chí Minh; Hà Nội stays, in another region.
    fn world() -> (Geo, [ProvinceId; 3]) {
        let [bd, hcm, hn] = [0, 1, 2].map(ProvinceId::new);
        let (south, north) = (RegionId::new(0), RegionId::new(1));
        let provinces = Provinces::new(vec![
            Province { region: south, successor: hcm },
            Province { region: south, successor: hcm },
            Province { region: north, successor: hn },
        ]);
        (Geo::new(provinces, &[(bd, hcm, Km(30))]), [bd, hcm, hn])
    }

    #[test]
    fn the_lane_compares_new_provinces_and_distance_runs_from_the_old() {
        let (geo, [bd, hcm, hn]) = world();
        let thu_dau_mot = Current::new(bd, WardId::new(0)); // a ward of Hồ Chí Minh, from Bình Dương
        let sai_gon = Current::new(hcm, WardId::new(1));
        let leg = Leg::new(&geo, thu_dau_mot, sai_gon);
        assert_eq!(leg.lane(), Lane::SameProvince); // both in Hồ Chí Minh now
        assert_eq!((leg.origin(), leg.km(&geo)), (bd, Some(Km(30)))); // but the road starts in Bình Dương
        assert_eq!(Leg::new(&geo, thu_dau_mot, thu_dau_mot).lane(), Lane::Local);
        assert_eq!(Leg::new(&geo, thu_dau_mot, Current::new(hn, WardId::new(2))).lane(), Lane::CrossRegion);
    }

    #[test]
    fn before_the_merger_the_lane_compares_old_provinces() {
        let (geo, [bd, hcm, _]) = world();
        let from = Legacy::new(bd, DistrictId::new(0));
        let to = Legacy::new(hcm, DistrictId::new(1));
        assert_eq!(Leg::new(&geo, from, to).lane(), Lane::SameRegion);
    }
}
