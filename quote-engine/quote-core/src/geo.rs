//! Substrate, space: the depots and the roads between them, fixed at load. How depots are grouped (provinces, regions, the merger) is `edition`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;
use std::num::TryFromIntError;

use super::Km;

/** A depot: the invariant place across every redraw (spec 2.5). `Depot(i)` is the `i`-th name of provinces.json, an old province: a stable name, a node of the road graph, and the origin whose province or region gives the room.

Editions group depots into provinces and regions, and a redraw regroups them; the depot itself never changes. Provinces are `edition::ProvinceId`, containers that exist only inside an edition.
*/
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Depot(u16);

impl Depot {
    /// Fails past the last id a `u16` holds: the loader stops there.
    pub fn new(i: usize) -> Result<Self, TryFromIntError> {
        u16::try_from(i).map(Depot)
    }
    pub fn index(self) -> usize {
        self.0 as usize
    }

    /// The first `n` depots, in id order. Every depot is numbered by `new`, so no table of depots is longer than a `u16` can number.
    pub(crate) fn first(n: usize) -> impl Iterator<Item = Depot> {
        (0..=u16::MAX).map(Depot).take(n)
    }
}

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
    pub fn new(depots: usize, roads: &[(Depot, Depot, Km)]) -> Result<Self, RoadsTooLongError> {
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
    pub fn km(&self, a: Depot, b: Depot) -> Option<Km> {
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
    fn roads_past_u32_km_stop_the_load() {
        let p = |i| Depot::new(i).unwrap();
        let roads = [(p(0), p(1), Km(u32::MAX)), (p(1), p(2), Km(1))];
        assert_eq!(Geo::new(3, &roads).err(), Some(RoadsTooLongError));
    }

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = |i| Depot::new(i).unwrap();
        let roads = [(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))];
        let m = Geo::new(4, &roads).unwrap();
        assert_eq!(m.km(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.km(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.km(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.km(p(3), p(0)), None);
    }
}
