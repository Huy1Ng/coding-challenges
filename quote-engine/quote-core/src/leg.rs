//! Spec 2.2 step 1 and 2.5: one order's two ends reduced to what pricing needs: how they relate (the lane), in legacy or current provinces, and the road distance between their depots. Addresses, provinces and roads are `geo`'s.

use quote_utils::name::NormalizedName;

use super::Km;
use super::geo::{Depot, Geo, Province, Ward};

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

/// Different provinces: by region. The same province: LOCAL when the locality (a district name before the merger, a ward of the mapping from it on) is the same too.
fn lane(from: Province, to: Province, same_locality: bool) -> Lane {
    if from != to {
        return if from.region() == to.region() { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if same_locality { Lane::Local } else { Lane::SameProvince }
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
    /// Before the merger: legacy provinces, and LOCAL compares districts, by normalised name.
    pub(crate) fn legacy(geo: &Geo, from: (Depot, &NormalizedName), to: (Depot, &NormalizedName)) -> Leg {
        let ((from, from_district), (to, to_district)) = (from, to);
        Leg::between(geo, from, to, lane(from.legacy, to.legacy, from_district == to_district))
    }

    /// From the merger on: current provinces, and LOCAL compares wards.
    pub(crate) fn current(geo: &Geo, from: (Depot, Ward), to: (Depot, Ward)) -> Leg {
        let ((from, from_ward), (to, to_ward)) = (from, to);
        Leg::between(geo, from, to, lane(from.current, to.current, from_ward == to_ward))
    }

    fn between(geo: &Geo, from: Depot, to: Depot, lane: Lane) -> Leg {
        Leg { lane, from, km: geo.roads.km(from, to) }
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
    use crate::geo::build::{ProvinceRow, Road};
    use crate::normalized;

    /// Bình Dương and Hồ Chí Minh in the south, Hà Nội in the north. Bình Dương joins Hồ Chí Minh at the merger.
    fn world() -> (Geo, [Depot; 3]) {
        let province = |name, region| ProvinceRow { name, region };
        let provinces = [province("bình dương", "nam"), province("hồ chí minh", "nam"), province("hà nội", "bắc")];
        let row = crate::geo::build::tests::row;
        let mapping = [
            row(["bình dương", "thủ dầu một", "phú cường"], ["hồ chí minh", "thủ dầu một"]),
            row(["hồ chí minh", "quận 1", "bến nghé"], ["hồ chí minh", "sài gòn"]),
            row(["hà nội", "hoàn kiếm", "hàng bạc"], ["hà nội", "hoàn kiếm"]),
        ];
        let roads = [Road { from: "bình dương", to: "hồ chí minh", km: Km(30) }];
        let geo = Geo::build(&provinces, &mapping, &roads).unwrap();
        let depot = |p| geo.depots.get(geo.provinces.query(&normalized(p)).unwrap());
        let depots = [depot("bình dương"), depot("hồ chí minh"), depot("hà nội")];
        (geo, depots)
    }

    #[test]
    fn the_lane_compares_new_provinces_and_distance_runs_from_the_depots() {
        let (geo, [bd, hcm, hn]) = world();
        let ward = |depot: Depot, name| geo.wards.query(depot.current, Some(normalized(name))).unwrap().1;
        let thu_dau_mot = (bd, ward(bd, "Thủ Dầu Một")); // a ward of Hồ Chí Minh, from Bình Dương
        let sai_gon = (hcm, ward(hcm, "Sài Gòn"));
        let leg = Leg::current(&geo, thu_dau_mot, sai_gon);
        assert_eq!(leg.lane(), Lane::SameProvince); // both in Hồ Chí Minh now
        assert_eq!((leg.origin(), leg.km()), (bd, Some(Km(30)))); // but the road starts in Bình Dương
        assert_eq!(Leg::current(&geo, thu_dau_mot, thu_dau_mot).lane(), Lane::Local);
        let ha_noi = (hn, ward(hn, "Hoàn Kiếm"));
        assert_eq!(Leg::current(&geo, thu_dau_mot, ha_noi).lane(), Lane::CrossRegion);
    }

    #[test]
    fn before_the_merger_the_lane_compares_old_provinces() {
        let (geo, [bd, hcm, _]) = world();
        let (thu_dau_mot, quan_1) = (normalized("Thủ Dầu Một"), normalized("Quận 1"));
        let (from, to) = ((bd, &thu_dau_mot), (hcm, &quan_1));
        assert_eq!(Leg::legacy(&geo, from, to).lane(), Lane::SameRegion);
    }
}
