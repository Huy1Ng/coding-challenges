//! Where things are: provinces, regions, the two address schemes, how two addresses relate (the lane), and road distances between depots.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt::Debug;
use std::marker::PhantomData;

use super::{Days, Km, Vehicle};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct RegionId(u8);

impl ProvinceId {
    pub fn new(i: usize) -> Self {
        ProvinceId(i as u16)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl RegionId {
    pub fn new(i: usize) -> Self {
        RegionId(i as u8)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// An id that numbers a dense table: id `i` is entry `i`.
pub trait Id: Copy {
    fn at(i: usize) -> Self;
    fn slot(self) -> usize;
}

impl Id for ProvinceId {
    fn at(i: usize) -> Self {
        ProvinceId::new(i)
    }
    fn slot(self) -> usize {
        self.index()
    }
}

impl Id for RegionId {
    fn at(i: usize) -> Self {
        RegionId::new(i)
    }
    fn slot(self) -> usize {
        self.index()
    }
}

/// One `T` per id of one kind, looked up by that kind only: a `RegionId` cannot index a table of provinces. The tables come from data; only the kind of key is a type.
#[derive(Clone, Debug)]
pub struct PerId<K, T> {
    items: Vec<T>,
    key: PhantomData<K>,
}

pub type PerProvince<T> = PerId<ProvinceId, T>;
pub type PerRegion<T> = PerId<RegionId, T>;

impl<K: Id, T> PerId<K, T> {
    /// Entry `i` belongs to id `i`.
    pub fn from_vec(items: Vec<T>) -> Self {
        PerId { items, key: PhantomData }
    }

    /// `n` copies of `value`.
    pub fn filled(n: usize, value: T) -> Self
    where
        T: Clone,
    {
        PerId::from_vec(vec![value; n])
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `None` only for an id from another data folder.
    pub fn get(&self, k: K) -> Option<&T> {
        self.items.get(k.slot())
    }

    pub fn get_mut(&mut self, k: K) -> Option<&mut T> {
        self.items.get_mut(k.slot())
    }

    pub fn iter(&self) -> impl Iterator<Item = (K, &T)> {
        self.items.iter().enumerate().map(|(i, t)| (K::at(i), t))
    }
}

/// Regions and road distances. Neither changes with the date.
pub struct Geo {
    region_of: PerProvince<RegionId>,
    km: Vec<Option<Km>>, // depot × depot, `None` when no route joins them
}

impl Geo {
    /// One shortest-path search per depot, at load time. Roads go both ways.
    pub fn new(region_of: PerProvince<RegionId>, roads: &[(ProvinceId, ProvinceId, Km)]) -> Self {
        let n = region_of.len();
        let adj: Vec<Vec<(usize, Km)>> = (0..n)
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
        let km = (0..n).flat_map(|src| shortest_km(&adj, src)).collect();
        Geo { region_of, km }
    }

    /// `None` only for an id from another data folder.
    pub fn region(&self, p: ProvinceId) -> Option<RegionId> {
        self.region_of.get(p).copied()
    }

    pub fn km(&self, a: ProvinceId, b: ProvinceId) -> Option<Km> {
        let at = a.index().checked_mul(self.region_of.len())?.checked_add(b.index())?;
        self.km.get(at).copied().flatten()
    }
}

/// Dijkstra from `src` over an adjacency list. The same depot is 0 km.
pub fn shortest_km(adj: &[Vec<(usize, Km)>], src: usize) -> Vec<Option<Km>> {
    let mut dist: Vec<Option<Km>> = vec![None; adj.len()];
    let mut heap = BinaryHeap::from([Reverse((0u32, src))]);
    while let Some(Reverse((d, u))) = heap.pop() {
        match dist.get_mut(u) {
            Some(slot @ None) => *slot = Some(Km(d)),
            _ => continue, // settled already, or out of range
        }
        for &(v, Km(w)) in adj.get(u).into_iter().flatten() {
            if matches!(dist.get(v), Some(None)) {
                heap.push(Reverse((d.saturating_add(w), v)));
            }
        }
    }
    dist
}

// ---- Address schemes: one order uses one scheme for both ends; its date picks it.

pub trait Scheme: Copy + Debug {
    /// What LOCAL compares: a district before the merger, a ward after.
    type Locality: Eq + Copy;
    fn province(&self) -> ProvinceId;
    fn locality(&self) -> Self::Locality;
    /// Always an old province: where routing starts and ends.
    fn depot(&self) -> ProvinceId;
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

/// From the merger: new province and ward, plus the old province it came from.
#[derive(Clone, Copy, Debug)]
pub struct Merged {
    province: ProvinceId,
    ward: WardId,
    depot: ProvinceId,
}

impl Legacy {
    pub fn new(province: ProvinceId, district: DistrictId) -> Self {
        Legacy { province, district }
    }
}

impl Merged {
    pub fn new(province: ProvinceId, ward: WardId, depot: ProvinceId) -> Self {
        Merged { province, ward, depot }
    }
}

impl Scheme for Legacy {
    type Locality = DistrictId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn locality(&self) -> DistrictId {
        self.district
    }
    fn depot(&self) -> ProvinceId {
        self.province
    }
}

impl Scheme for Merged {
    type Locality = WardId;
    fn province(&self) -> ProvinceId {
        self.province
    }
    fn locality(&self) -> WardId {
        self.ward
    }
    fn depot(&self) -> ProvinceId {
        self.depot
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
    if a.province() != b.province() {
        return if geo.region(a.province()) == geo.region(b.province()) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}

// ---- The leg: what pricing needs from the two addresses, whatever form they came in

/// The lane, the origin province (its hub takes the capacity), and the two depots that road distance runs between.
#[derive(Clone, Copy, Debug)]
pub struct Leg {
    lane: Lane,
    origin: ProvinceId,
    depots: [ProvinceId; 2],
}

impl Leg {
    /// Both ends in one address form: any `Scheme`, so a new form is a new `impl Scheme`, not a new constructor.
    pub fn new<L: Scheme>(geo: &Geo, from: L, to: L) -> Leg {
        Leg { lane: lane(geo, &from, &to), origin: from.province(), depots: [from.depot(), to.depot()] }
    }

    pub fn lane(&self) -> Lane {
        self.lane
    }
    pub fn origin(&self) -> ProvinceId {
        self.origin
    }

    /// Road distance between the depots; `None` when no road joins them. Asked only from the roads date (`route`).
    pub fn km(&self, geo: &Geo) -> Option<Km> {
        let [from, to] = self.depots;
        geo.km(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = ProvinceId::new;
        let roads = [(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))];
        let m = Geo::new(PerProvince::filled(4, RegionId::new(0)), &roads);
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
