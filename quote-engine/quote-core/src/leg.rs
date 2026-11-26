//! Spec 2.2 step 1 and 2.5: one order's two addresses reduced to what pricing needs: how they relate in the order's edition (the lane), and the road distance between their depots. The addresses and editions are `edition`'s, the roads `geo`'s.

use super::Km;
use super::edition::{Grouping, Legacy, LegacyAddress, Scheme, Wards2025, Wards2025Address};
use super::geo::{Depot, Geo};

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

/// Written once for every edition: the provinces and regions come from `e`, the locality from the scheme (a district or a ward).
fn lane<L: Scheme>(e: &impl Grouping, a: &L, b: &L) -> Lane {
    let (pa, pb) = (e.province(a.depot()), e.province(b.depot()));
    if pa != pb {
        return if e.region(pa) == e.region(pb) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}

// ---- The leg: what pricing needs from the two addresses, whatever edition they came in

/// The lane, the depot the parcel leaves from, and the road distance between the two depots.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    lane: Lane,
    from: Depot,
    km: Option<Km>,
}

impl Leg {
    /// Private: each edition has its own constructor below, taking only its own scheme, so an order cannot read one edition's addresses with another's provinces.
    fn new<L: Scheme>(geo: &Geo, e: &impl Grouping, from: L, to: L) -> Leg {
        Leg { lane: lane(e, &from, &to), from: from.depot(), km: geo.km(from.depot(), to.depot()) }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }

    /// The depot the parcel leaves from; dispatch turns it into a hub.
    pub fn origin(&self) -> Depot {
        self.from
    }

    /// Road distance between the two ends; `None` when no road joins them. Used only once the distance rule starts (`route`).
    pub fn km(&self) -> Option<Km> {
        self.km
    }
}

impl Legacy {
    pub fn leg(&self, geo: &Geo, from: LegacyAddress, to: LegacyAddress) -> Leg {
        Leg::new(geo, self, from, to)
    }
}

impl Wards2025 {
    pub fn leg(&self, geo: &Geo, from: Wards2025Address, to: Wards2025Address) -> Leg {
        Leg::new(geo, self, from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edition::{DistrictId, ProvinceId, RegionId, WardId};

    /// Bình Dương (0) and Hồ Chí Minh (1) in the south, Hà Nội (2) in the north. Bình Dương joins Hồ Chí Minh in `Wards2025`.
    fn world() -> (Geo, Legacy, Wards2025, [Depot; 3]) {
        let [bd, hcm, hn] = [0, 1, 2].map(Depot::new);
        let regions = vec![RegionId::new(0), RegionId::new(0), RegionId::new(1)];
        let province_of = [1, 1, 2].map(ProvinceId::new).to_vec();
        let wards = Wards2025::new(province_of, regions.clone());
        (Geo::new(3, &[(bd, hcm, Km(30))]), Legacy::new(regions), wards, [bd, hcm, hn])
    }

    #[test]
    fn the_lane_compares_new_provinces_and_distance_runs_from_the_depots() {
        let (geo, _, wards, [bd, hcm, hn]) = world();
        let thu_dau_mot = Wards2025Address::new(bd, WardId::new(0)); // a ward of Hồ Chí Minh, from Bình Dương
        let sai_gon = Wards2025Address::new(hcm, WardId::new(1));
        let leg = wards.leg(&geo, thu_dau_mot, sai_gon);
        assert_eq!(leg.lane(), Lane::SameProvince); // both in Hồ Chí Minh now
        assert_eq!((leg.origin(), leg.km()), (bd, Some(Km(30)))); // but the road starts in Bình Dương
        assert_eq!(wards.leg(&geo, thu_dau_mot, thu_dau_mot).lane(), Lane::Local);
        assert_eq!(wards.leg(&geo, thu_dau_mot, Wards2025Address::new(hn, WardId::new(2))).lane(), Lane::CrossRegion);
    }

    #[test]
    fn before_the_merger_the_lane_compares_old_provinces() {
        let (geo, legacy, _, [bd, hcm, _]) = world();
        let from = LegacyAddress::new(bd, DistrictId::new(0));
        let to = LegacyAddress::new(hcm, DistrictId::new(1));
        assert_eq!(legacy.leg(&geo, from, to).lane(), Lane::SameRegion);
    }
}
