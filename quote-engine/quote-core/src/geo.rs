//! Where things are, fixed at load: provinces, their regions and successors, and road distances between them. Reference data only; how one order's two addresses relate is `leg`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::Km;

/// A row of `Provinces`: `ProvinceId(i)` is the `i`-th name of provinces.json. Always an old province: a node of the road graph.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

/// A region, numbered in order of first appearance as regions.json is read in provinces.json order. It keys a truck hub.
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

/// What the data says about one province. Nothing here changes with the date.
#[derive(Clone, Copy, Debug)]
pub struct Province {
    pub region: RegionId,
    pub successor: ProvinceId, // the province it belongs to from the merger; itself when the merger kept it
}

/// Every province, in provinces.json order: `ProvinceId(i)` is entry `i`.
#[derive(Clone, Debug)]
pub struct Provinces(Vec<Province>);

impl Provinces {
    /// Entry `i` is the province `ProvinceId(i)`.
    pub fn new(all: Vec<Province>) -> Self {
        Provinces(all)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `None` only for an id from another data folder.
    pub fn get(&self, p: ProvinceId) -> Option<&Province> {
        self.0.get(p.index())
    }
}

/// Provinces and road distances. Neither changes with the date.
pub struct Geo {
    provinces: Provinces,
    km: Vec<Option<Km>>, // province × province, `None` when no route joins them
}

impl Geo {
    /// One shortest-path search per province, at load time. Roads go both ways.
    pub fn new(provinces: Provinces, roads: &[(ProvinceId, ProvinceId, Km)]) -> Self {
        let n = provinces.len();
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
        Geo { provinces, km }
    }

    /// `None` only for an id from another data folder.
    pub fn province(&self, p: ProvinceId) -> Option<&Province> {
        self.provinces.get(p)
    }

    /// `None` only for an id from another data folder.
    pub fn region(&self, p: ProvinceId) -> Option<RegionId> {
        self.province(p).map(|p| p.region)
    }

    pub fn km(&self, a: ProvinceId, b: ProvinceId) -> Option<Km> {
        let at = a.index().checked_mul(self.provinces.len())?.checked_add(b.index())?;
        self.km.get(at).copied().flatten()
    }
}

/// Dijkstra from `src` over an adjacency list. The same province is 0 km.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = ProvinceId::new;
        let roads = [(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))];
        let provinces = (0..4).map(|i| Province { region: RegionId::new(0), successor: p(i) }).collect();
        let m = Geo::new(Provinces::new(provinces), &roads);
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
