//! Spec 2.2 step 1 and 2.5: one order's two addresses reduced to what pricing needs: how they relate (the lane), in legacy or current places, and the road distance between their depots. Addresses, places and roads are `geo`'s.

use super::Km;
use super::geo::{Address, Depot, Geo, Locality};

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

/// Written once for both kinds of address: the provinces and regions are the places the locality picks (`Locality::place`), the locality a district or a ward.
fn lane<L: Locality>(a: &Address<L>, b: &Address<L>) -> Lane {
    let (pa, pb) = (L::place(a.depot), L::place(b.depot));
    if pa.province != pb.province {
        return if pa.region == pb.region { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality == b.locality { Lane::Local } else { Lane::SameProvince }
}

// ---- The leg: what pricing needs from the two addresses, whichever kind they are

/// The lane, the depot the parcel leaves from, and the road distance between the two depots.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    lane: Lane,
    from: Depot,
    km: Option<Km>,
}

impl Leg {
    /// Both ends of one kind, so the lane compares that kind's places: legacy addresses with legacy provinces, current with current.
    pub(crate) fn new<L: Locality>(geo: &Geo, from: Address<L>, to: Address<L>) -> Leg {
        Leg { lane: lane(&from, &to), from: from.depot, km: geo.km(from.depot.id, to.depot.id) }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }

    /// The depot the parcel leaves from; dispatch takes room from its province or region.
    pub fn origin(&self) -> Depot {
        self.from
    }

    /// Road distance between the two ends; `None` when no road joins them. Used only once the distance rule starts (`route`).
    pub fn km(&self) -> Option<Km> {
        self.km
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geo::{DepotId, DistrictId, Place, ProvinceId, RegionId, WardId};

    /// Bình Dương (0) and Hồ Chí Minh (1) in the south, Hà Nội (2) in the north. Bình Dương joins Hồ Chí Minh at the merger.
    fn world() -> (Geo, [Depot; 3]) {
        let place = |p, r| Place { province: ProvinceId::new(p).unwrap(), region: RegionId::new(r).unwrap() };
        let depot = |i, legacy, current| Depot { id: DepotId::new(i).unwrap(), legacy, current };
        let [bd, hcm, hn] = [
            depot(0, place(0, 0), place(1, 0)),
            depot(1, place(1, 0), place(1, 0)),
            depot(2, place(2, 1), place(2, 1)),
        ];
        (Geo::new(3, &[(bd.id, hcm.id, Km(30))]).unwrap(), [bd, hcm, hn])
    }

    #[test]
    fn the_lane_compares_new_provinces_and_distance_runs_from_the_depots() {
        let (geo, [bd, hcm, hn]) = world();
        let ward = |i| WardId::new(i).unwrap();
        let thu_dau_mot = Address { depot: bd, locality: ward(0) }; // a ward of Hồ Chí Minh, from Bình Dương
        let sai_gon = Address { depot: hcm, locality: ward(1) };
        let leg = Leg::new(&geo, thu_dau_mot, sai_gon);
        assert_eq!(leg.lane(), Lane::SameProvince); // both in Hồ Chí Minh now
        assert_eq!((leg.origin(), leg.km()), (bd, Some(Km(30)))); // but the road starts in Bình Dương
        assert_eq!(Leg::new(&geo, thu_dau_mot, thu_dau_mot).lane(), Lane::Local);
        let ha_noi = Address { depot: hn, locality: ward(2) };
        assert_eq!(Leg::new(&geo, thu_dau_mot, ha_noi).lane(), Lane::CrossRegion);
    }

    #[test]
    fn before_the_merger_the_lane_compares_old_provinces() {
        let (geo, [bd, hcm, _]) = world();
        let from = Address { depot: bd, locality: DistrictId::new(0) };
        let to = Address { depot: hcm, locality: DistrictId::new(1) };
        assert_eq!(Leg::new(&geo, from, to).lane(), Lane::SameRegion);
    }
}
