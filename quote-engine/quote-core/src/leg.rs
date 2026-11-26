//! Spec 2.2 step 1 and 2.5: one order's two addresses reduced to what pricing needs: how their boundaries relate (the lane), and the road distance between their places. The addresses themselves are `boundary`'s, the roads `geo`'s.

use super::Km;
use super::boundary::{Boundaries, Scheme};
use super::geo::{Geo, ProvinceId};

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

/// Written once for both schemes: `L::Locality` is a district or a ward.
fn lane<L: Scheme>(bounds: &Boundaries, a: &L, b: &L) -> Lane {
    let (pa, pb) = (a.lane_province(bounds), b.lane_province(bounds));
    if pa != pb {
        return if bounds.region(pa) == bounds.region(pb) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}

// ---- The leg: what pricing needs from the two addresses, whatever form they came in

/// The lane, the old province the parcel leaves from, and the road distance between the two old provinces.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    lane: Lane,
    from: ProvinceId,
    km: Option<Km>,
}

impl Leg {
    /// Both ends in one address form: any `Scheme`, so a new form is a new `impl Scheme`, not a new constructor. The lane reads the boundaries, the distance the roads.
    pub fn new<L: Scheme>(geo: &Geo, bounds: &Boundaries, from: L, to: L) -> Leg {
        Leg { lane: lane(bounds, &from, &to), from: from.province(), km: geo.km(from.province(), to.province()) }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }

    /// The old province the parcel leaves from; dispatch turns it into a hub.
    pub fn origin(&self) -> ProvinceId {
        self.from
    }

    /// Road distance between the two ends; `None` when no road joins them. Used only from the roads date (`route`).
    pub fn km(&self) -> Option<Km> {
        self.km
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;
    use crate::boundary::{Current, DistrictId, Legacy, Province, RegionId, WardId};

    fn world() -> (Geo, Boundaries, [ProvinceId; 3]) {
        let [bd, hcm, hn] = [0, 1, 2].map(ProvinceId::new);
        let (south, north) = (RegionId::new(0), RegionId::new(1));
        let provinces = vec![
            Province { region: south, merge_into: hcm },
            Province { region: south, merge_into: hcm },
            Province { region: north, merge_into: hn },
        ];
        (Geo::new(3, &[(bd, hcm, Km(30))]), Boundaries::new(date!(2025 - 07 - 01), provinces), [bd, hcm, hn])
    }

    #[test]
    fn the_lane_compares_new_provinces_and_distance_runs_from_the_old() {
        let (geo, b, [bd, hcm, hn]) = world();
        let thu_dau_mot = Current::new(bd, WardId::new(0)); // a ward of Hồ Chí Minh, from Bình Dương
        let sai_gon = Current::new(hcm, WardId::new(1));
        let leg = Leg::new(&geo, &b, thu_dau_mot, sai_gon);
        assert_eq!(leg.lane(), Lane::SameProvince); // both in Hồ Chí Minh now
        assert_eq!((leg.origin(), leg.km()), (bd, Some(Km(30)))); // but the road starts in Bình Dương
        assert_eq!(Leg::new(&geo, &b, thu_dau_mot, thu_dau_mot).lane(), Lane::Local);
        assert_eq!(Leg::new(&geo, &b, thu_dau_mot, Current::new(hn, WardId::new(2))).lane(), Lane::CrossRegion);
    }

    #[test]
    fn before_the_merger_the_lane_compares_old_provinces() {
        let (geo, b, [bd, hcm, _]) = world();
        let from = Legacy::new(bd, DistrictId::new(0));
        let to = Legacy::new(hcm, DistrictId::new(1));
        assert_eq!(Leg::new(&geo, &b, from, to).lane(), Lane::SameRegion);
    }
}
