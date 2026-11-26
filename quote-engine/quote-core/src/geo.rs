//! Substrate, space: the places and the roads between them, fixed at load. How places are grouped (regions, the merger) is `boundary`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::Km;

/** `ProvinceId(i)` is the `i`-th name of provinces.json. Always an old province: a place, a node of the road graph.

The 34 new provinces are among the 63 old ones, so a `ProvinceId` also names a new province, a container of places (`Boundaries::new_province`). One type serves both roles: what a value means depends on where it came from, not on its type.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ProvinceId(u16);

impl ProvinceId {
    pub fn new(i: usize) -> Self {
        ProvinceId(i as u16)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Road distances between the provinces. Nothing here changes with the date.
pub struct Geo {
    provinces: usize,
    km: Vec<Option<Km>>, // province × province, `None` when no route joins them
}

impl Geo {
    /// One shortest-path search per province, at load time. Roads go both ways.
    pub fn new(provinces: usize, roads: &[(ProvinceId, ProvinceId, Km)]) -> Self {
        let adj: Vec<Vec<(usize, Km)>> = (0..provinces)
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
        let km = (0..provinces).flat_map(|src| shortest_km(&adj, src)).collect();
        Geo { provinces, km }
    }

    pub fn km(&self, a: ProvinceId, b: ProvinceId) -> Option<Km> {
        if a.index() >= self.provinces || b.index() >= self.provinces {
            return None;
        }
        let at = a.index().checked_mul(self.provinces)?.checked_add(b.index())?;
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
        let m = Geo::new(4, &roads);
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
