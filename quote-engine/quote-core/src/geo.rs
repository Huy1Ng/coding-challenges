//! Substrate, space: the depots and the roads between them, fixed at load. How depots are grouped (provinces, regions, the merger) is `edition`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::Km;

/** A depot: the invariant place across every redraw (spec 2.5). `Depot(i)` is the `i`-th name of provinces.json, an old province: a stable name, a node of the road graph, and the origin a hub follows.

Editions group depots into provinces and regions, and a redraw regroups them; the depot itself never changes. Provinces are `edition::ProvinceId`, containers that exist only inside an edition.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Depot(u16);

impl Depot {
    pub fn new(i: usize) -> Self {
        Depot(i as u16)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Road distances between the depots. Nothing here changes with the date.
pub struct Geo {
    depots: usize,
    km: Vec<Option<Km>>, // depot × depot, `None` when no route joins them
}

impl Geo {
    /// One shortest-path search per depot, at load time. Roads go both ways.
    pub fn new(depots: usize, roads: &[(Depot, Depot, Km)]) -> Self {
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
        let km = (0..depots).flat_map(|src| shortest_km(&adj, src)).collect();
        Geo { depots, km }
    }

    pub fn km(&self, a: Depot, b: Depot) -> Option<Km> {
        if a.index() >= self.depots || b.index() >= self.depots {
            return None;
        }
        let at = a.index().checked_mul(self.depots)?.checked_add(b.index())?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = Depot::new;
        let roads = [(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))];
        let m = Geo::new(4, &roads);
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
