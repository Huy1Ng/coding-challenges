/*! Substrate, space: depots, the provinces and regions they sit in, their addresses, and the roads between them. All fixed at load.

Every depot sits in two places: its `legacy` one before the merger and its `current` one from it on (spec 2.4). Code that knows which applies reads that one; nothing here knows the merger date. The order date picks the addresses and the lane (`Shipment::legacy` or `Shipment::current`), the pickup day the room (`dispatch`). So an order dated before the merger that slips past it is priced by its legacy places and picked up by its current ones (spec 2.4 rule 6).
*/

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::{self, Debug};
use std::num::TryFromIntError;

use super::{Km, Rejection};

// ---- Depots: the invariant place across the merger, and where each sits

/// `DepotId(i)` is the `i`-th name of provinces.json, an old province: a stable name and a node of the road graph.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DepotId(u16);

impl DepotId {
    /// Fails past the last id a `u16` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u16::try_from(i).map(DepotId)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// A province, as provinces.json names it: `ProvinceId(i)` is the `i`-th name. Legacy and current places use different subsets of the names.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

/// A region, numbered in order of first appearance as regions.json is read in provinces.json order. It keys truck capacity.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl ProvinceId {
    /// Fails past the last id a `u16` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u16::try_from(i).map(ProvinceId)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl RegionId {
    /// Fails past the last id a `u8` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u8::try_from(i).map(RegionId)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Where a depot sits: its province, and that province's region. Both always: a province without a region is not data a depot can hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub province: ProvinceId,
    pub region: RegionId,
}

/** A depot (spec 2.5): its id, and where it sits before and after the merger. Before, every depot is its own province (63); from the merger, the 34 provinces of mapping.csv.

The lane, the road distance and the room all start from a depot. Lanes and room read one of its places; which one is the caller's to say.
*/
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Depot {
    pub id: DepotId,
    /// Where it sits before the merger.
    pub legacy: Place,
    /// Where it sits from the merger on.
    pub current: Place,
}

/// A side of the merger (spec 2.4): which of a depot's two places applies. As a value it is dated (`Rulebook` keeps it by day, for the order day and every pickup day); as a constant it is the side an address type belongs to (`Scheme::ADDRESSING`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Addressing {
    Legacy,
    Current,
}

impl Addressing {
    /// Where `d` sits on this side of the merger.
    pub fn place(self, d: Depot) -> Place {
        match self {
            Addressing::Legacy => d.legacy,
            Addressing::Current => d.current,
        }
    }
}

// ---- Addresses: legacy ones before the merger, current ones from it on. One order uses one kind for both ends; its date picks it.

/// Both kinds store the depot an address is in: where road distance starts and ends, and the origin whose province or region gives the room.
pub trait Scheme: Copy + Debug {
    /// The side of the merger this kind of address belongs to: whose places its lane compares.
    const ADDRESSING: Addressing;
    /// What LOCAL compares: a district in a legacy address, a ward in a current one.
    type Locality: Eq + Copy;
    fn depot(&self) -> Depot;
    fn locality(&self) -> Self::Locality;
}

/// A district, meaningful only inside one order: the edge numbers the two districts of `from` and `to` so that equal names get equal ids. Districts are not in the data (only presence is checked before the merger), so there is no global table to intern them in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DistrictId(u8);

/// A ward of mapping.csv.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WardId(u32);

impl DistrictId {
    pub fn new(i: u8) -> Self {
        DistrictId(i)
    }
}

impl WardId {
    /// Fails past the last id a `u32` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u32::try_from(i).map(WardId)
    }
}

/// An address before the merger: depot and district. No ward field, so legacy code cannot read one.
#[derive(Clone, Copy, Debug)]
pub struct LegacyAddress {
    depot: Depot,
    district: DistrictId,
}

/// An address from the merger on: a ward, and the depot its wards came from (spec 2.5). Both input formats resolve to it, so a mixed order prices like an unmixed one.
#[derive(Clone, Copy, Debug)]
pub struct CurrentAddress {
    depot: Depot,
    ward: WardId,
}

impl LegacyAddress {
    pub fn new(depot: Depot, district: DistrictId) -> Self {
        LegacyAddress { depot, district }
    }
}

impl CurrentAddress {
    pub fn new(depot: Depot, ward: WardId) -> Self {
        CurrentAddress { depot, ward }
    }
}

impl Scheme for LegacyAddress {
    const ADDRESSING: Addressing = Addressing::Legacy;
    type Locality = DistrictId;
    fn depot(&self) -> Depot {
        self.depot
    }
    fn locality(&self) -> DistrictId {
        self.district
    }
}

impl Scheme for CurrentAddress {
    const ADDRESSING: Addressing = Addressing::Current;
    type Locality = WardId;
    fn depot(&self) -> Depot {
        self.depot
    }
    fn locality(&self) -> WardId {
        self.ward
    }
}

// ---- Addresses as the edge looked them up: every lookup made, a miss kept as `None`. Which miss is a rejection is `Shipment::new`'s.

/// One end of a request.
#[derive(Clone, Copy, Debug)]
pub struct End {
    /// The depot of the province name; `None` when provinces.json has no such name.
    pub province: Option<Depot>,
    /// The mapping row of the ward, in the format the address came in.
    pub ward: Ward,
}

/// An address's ward in mapping.csv. With a district the address is in the old format and names a mapping row; without, in the new format and names a new address. The address found, or `None`.
#[derive(Clone, Copy, Debug)]
pub enum Ward {
    OldFormat(Option<CurrentAddress>),
    NewFormat(Option<CurrentAddress>),
}

impl Ward {
    /// UNKNOWN_WARD for an old-format address that is no mapping row, UNKNOWN_NEW_ADDRESS for a new-format one that is no new address.
    pub(crate) fn address(self) -> Result<CurrentAddress, Rejection> {
        match self {
            Ward::OldFormat(a) => a.ok_or(Rejection::UnknownWard),
            Ward::NewFormat(a) => a.ok_or(Rejection::UnknownNewAddress),
        }
    }
}

// ---- Roads

/// Road distances between the depots. Nothing here changes with the date.
pub struct Geo {
    km: Vec<Vec<Option<Km>>>, // `km[a][b]`; `None` when no route joins them
}

/// The roads add up to more than `u32::MAX` km, so a route could pass `Km`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RoadsTooLongError;

impl fmt::Display for RoadsTooLongError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the roads add up to more than 4,294,967,295 km")
    }
}

impl std::error::Error for RoadsTooLongError {}

impl Geo {
    /// One shortest-path search per depot, at load time. Roads go both ways. Fails when the roads add up to more than `u32::MAX` km: a shortest route uses each road at most once, so then no route, and no step of the search, can pass `Km`.
    pub fn new(depots: usize, roads: &[(DepotId, DepotId, Km)]) -> Result<Self, RoadsTooLongError> {
        roads.iter().try_fold(0u32, |sum, &(_, _, Km(km))| sum.checked_add(km)).ok_or(RoadsTooLongError)?;
        let adj: Vec<Vec<(usize, Km)>> = (0..depots)
            .map(|p| {
                roads
                    .iter()
                    .filter_map(|&(a, b, km)| match (a.index() == p, b.index() == p) {
                        (true, _) => Some((b.index(), km)),
                        (_, true) => Some((a.index(), km)),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        Ok(Geo { km: (0..depots).map(|src| shortest_km(&adj, src)).collect() })
    }

    /// `None` when no route joins them: NO_ROUTE once routing is by road.
    pub fn km(&self, a: DepotId, b: DepotId) -> Option<Km> {
        self.km[a.index()][b.index()]
    }
}

/// Dijkstra from `src` over an adjacency list. The same depot is 0 km. Private: its sums fit `u32` only because `Geo::new` checked the total.
fn shortest_km(adj: &[Vec<(usize, Km)>], src: usize) -> Vec<Option<Km>> {
    let mut dist: Vec<Option<Km>> = vec![None; adj.len()];
    let mut heap = BinaryHeap::from([Reverse((0u32, src))]);
    while let Some(Reverse((d, u))) = heap.pop() {
        if dist[u].is_some() {
            continue; // settled already
        }
        dist[u] = Some(Km(d));
        for &(v, Km(w)) in &adj[u] {
            if dist[v].is_none() {
                heap.push(Reverse((d + w, v))); // within the total `new` checked
            }
        }
    }
    dist
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_past_its_width_is_an_error() {
        assert_eq!(RegionId::new(255), Ok(RegionId(255)));
        assert!(RegionId::new(256).is_err());
        assert!(ProvinceId::new(65_536).is_err());
        assert!(DepotId::new(65_536).is_err());
    }

    #[test]
    fn roads_past_u32_km_stop_the_load() {
        let p = |i| DepotId::new(i).unwrap();
        let roads = [(p(0), p(1), Km(u32::MAX)), (p(1), p(2), Km(1))];
        assert_eq!(Geo::new(3, &roads).err(), Some(RoadsTooLongError));
    }

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = |i| DepotId::new(i).unwrap();
        let roads = [(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))];
        let m = Geo::new(4, &roads).unwrap();
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
