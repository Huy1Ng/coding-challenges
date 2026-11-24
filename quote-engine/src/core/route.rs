//! Spec 2.5: shortest road distance between depots, and how it picks the vehicle.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::Rejection;
use super::day::{Day, Days};
use super::era::Era;
use super::ref_data::{ProvinceId, Vehicle};
use super::scheme::Scheme;
use super::units::Km;

pub struct Roads {
    pub from: Day,
    pub rules: RoadRules,
    pub matrix: DistanceMatrix,
}

#[derive(Clone, Copy, Debug)]
pub struct RoadRules {
    motorbike_max: Km,
    extra_day: Km, // positive: it divides
}

impl RoadRules {
    pub fn new(motorbike_max: Km, extra_day: Km) -> Option<Self> {
        (extra_day.0 > 0).then_some(RoadRules { motorbike_max, extra_day })
    }
}

/// Depot × depot → shortest distance, `None` when no route joins them.
pub struct DistanceMatrix {
    n: usize,
    km: Vec<Option<Km>>,
}

impl DistanceMatrix {
    /// One shortest-path search per depot, at load time. Roads go both ways.
    pub fn build(n: usize, roads: &[(ProvinceId, ProvinceId, Km)]) -> Self {
        let mut adj = vec![Vec::new(); n];
        for &(a, b, km) in roads {
            adj[a.index()].push((b.index(), km));
            adj[b.index()].push((a.index(), km));
        }
        let km = (0..n).flat_map(|src| shortest_km(&adj, src)).collect();
        DistanceMatrix { n, km }
    }

    pub fn get(&self, a: ProvinceId, b: ProvinceId) -> Option<Km> {
        self.km[a.index() * self.n + b.index()]
    }
}

/// Dijkstra from `src` over an adjacency list. The same depot is 0 km.
pub fn shortest_km(adj: &[Vec<(usize, Km)>], src: usize) -> Vec<Option<Km>> {
    let mut dist = vec![None; adj.len()];
    let mut heap = BinaryHeap::from([Reverse((Km(0), src))]);
    while let Some(Reverse((d, u))) = heap.pop() {
        if dist[u].is_some() {
            continue;
        }
        dist[u] = Some(d);
        for &(v, w) in &adj[u] {
            if dist[v].is_none() {
                heap.push(Reverse((d + w, v)));
            }
        }
    }
    dist
}

/// How the vehicle is chosen. The field is private, so only `Era::route` can
/// make one, and it picks the mode from the era. Code outside this file cannot
/// write "by lane" for an order dated after the roads date.
#[derive(Clone, Copy, Debug)]
pub struct Routing(Mode);

#[derive(Clone, Copy, Debug)]
enum Mode {
    ByLane,
    ByRoad { km: Km, rules: RoadRules },
}

impl Routing {
    /// `distance_km` in the output.
    pub fn km(&self) -> Option<Km> {
        match self.0 {
            Mode::ByLane => None,
            Mode::ByRoad { km, .. } => Some(km),
        }
    }

    pub fn vehicle(&self, by_lane: Vehicle) -> Vehicle {
        match self.0 {
            Mode::ByLane => by_lane,
            Mode::ByRoad { km, rules } if km <= rules.motorbike_max => Vehicle::Motorbike,
            Mode::ByRoad { .. } => Vehicle::Truck,
        }
    }

    /// One day per full `extra_day_km`.
    pub fn extra_days(&self) -> Days {
        match self.0 {
            Mode::ByLane => Days(0),
            Mode::ByRoad { km, rules } => Days(km.0 / rules.extra_day.0),
        }
    }
}

impl<L: Scheme> Era<L> {
    pub fn route(&self, roads: &Roads, from: &L, to: &L) -> Result<Routing, Rejection> {
        let Some(rules) = self.by_road() else { return Ok(Routing(Mode::ByLane)) };
        let km = roads.matrix.get(from.depot(), to.depot()).ok_or(Rejection::NoRoute)?;
        Ok(Routing(Mode::ByRoad { km, rules }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        // Bình Phước = 0, Đồng Nai = 1, Bình Dương = 2, an island = 3
        let p = ProvinceId::new;
        let m = DistanceMatrix::build(4, &[(p(0), p(1), Km(120)), (p(0), p(2), Km(85)), (p(2), p(1), Km(25))]);
        assert_eq!(m.get(p(0), p(1)), Some(Km(110)));
        assert_eq!(m.get(p(1), p(0)), Some(Km(110)));
        assert_eq!(m.get(p(3), p(3)), Some(Km(0)));
        assert_eq!(m.get(p(3), p(0)), None);
    }
}
