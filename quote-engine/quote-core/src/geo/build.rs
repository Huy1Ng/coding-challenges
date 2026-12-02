/*! `Geo::build`: the data folder's rows in, the map out, once at load, in stages: each stage fills insert-only builders and reads only tables an earlier stage finished. Mints every id with the row it indexes, applies the mapping (each depot's move, the new wards and the old wards they convert from), and works out the road distances. The rows are the core's declared input: the loader fills them from the files, as spelled; nothing here reads a file.
 */

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fmt;

use quote_utils::name::NormalizedName;

use super::table::{Id, InsertError, OnDuplicate, TableBuilder};
use super::{Depot, Depots, Geo, Named, Province, Provinces, Region, Regions, Roads, Ward, Wards};
use crate::Km;

/// A row of provinces.json, with its region from regions.json. The region is spelled as the file spells it: no input names a region, so only data looks one up, and data to data is an exact match.
#[derive(Clone, Copy, Debug)]
pub struct ProvinceRow<'a> {
    pub name: &'a str,
    pub region: &'a str,
}

/// A row of mapping.csv, as the file spells it. Its date is the loader's: it becomes `AddressingSchedule`.
#[derive(Clone, Copy, Debug)]
pub struct MappingRow<'a> {
    pub old_province: &'a str,
    pub old_district: &'a str,
    pub old_ward: &'a str,
    pub new_province: &'a str,
    pub new_ward: &'a str,
}

/// A road of roads.json between two depots, by their names as the file spells them.
#[derive(Clone, Copy, Debug)]
pub struct Road<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub km: Km,
}

/// Why `Geo::build` made no `Geo`: data it cannot build a map from. The load stops.
#[derive(PartialEq, Eq, Debug)]
pub enum BuildGeoError {
    /// Two rows of provinces.json have one name.
    DuplicatedProvince(String),
    /// Two rows of a table that takes each key once share one.
    DuplicatedKey(&'static str),
    /// More rows than an id can number.
    TooManyRows(&'static str),
    /// A row of mapping.csv names no province.
    UnknownMappingProvince(String),
    /// A road names no depot.
    UnknownRoadDepot(String),
    /// The roads add up to more than `u32::MAX` km, so a route could pass `Km`.
    RoadsTooLong,
}

impl fmt::Display for BuildGeoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BuildGeoError::DuplicatedProvince(name) => write!(f, "provinces.json: {name} twice"),
            BuildGeoError::DuplicatedKey(table) => write!(f, "two rows of {table} share a key"),
            BuildGeoError::TooManyRows(what) => write!(f, "more {what} than an id can number"),
            BuildGeoError::UnknownMappingProvince(name) => write!(f, "mapping.csv: unknown province {name}"),
            BuildGeoError::UnknownRoadDepot(name) => write!(f, "roads.json: unknown province {name}"),
            BuildGeoError::RoadsTooLong => f.write_str("roads.json: the roads add up to more than 4,294,967,295 km"),
        }
    }
}

impl std::error::Error for BuildGeoError {}

impl From<InsertError> for BuildGeoError {
    fn from(e: InsertError) -> BuildGeoError {
        match e {
            InsertError::DuplicatedRow(table) => BuildGeoError::DuplicatedKey(table),
            InsertError::TooManyRows(table) => BuildGeoError::TooManyRows(table),
        }
    }
}

// ---- The build

impl Geo {
    /** Builds every part and mints every id from the data folder's rows, in stages, each reading only what an earlier stage finished:

    1. regions and provinces: a province name twice stops the load;
    2. the mapping's moves: each old province's new one;
    3. the depots: each province's row, legacy where it is, current where the mapping moves it;
    4. the mapping's wards: each new ward with its depot, and the old wards that convert to it;
    5. the roads.

    The mapping is a function, as the spec promises (2.1: one new province per old province, one old province per new ward, no ward split): taken at its word, the first row for each key wins. Roads go both ways; one shortest-path search per depot. Fails on a name twice or unknown, past an id's width, or when the roads add up to more than `u32::MAX` km: a shortest route uses each road at most once, so then no route, and no step of the search, can pass `Km`.
    */
    pub fn build(
        rows: &[ProvinceRow<'_>],
        mapping: &[MappingRow<'_>],
        roads: &[Road<'_>],
    ) -> Result<Geo, BuildGeoError> {
        // 1. Regions and provinces
        let mut regions = TableBuilder::new("regions", OnDuplicate::KeepFirst);
        let mut provinces = TableBuilder::new("provinces", OnDuplicate::Refuse);
        for row in rows {
            let ProvinceRow { name, region } = *row;
            let region = Region {
                id: regions.insert(region.to_owned(), |id| Named { value: Region { id }, name: region.to_owned() })?,
            };
            let named = |id| Named { value: Province { id, region }, name: name.to_owned() };
            provinces.insert(NormalizedName::from(name), named).map_err(|e| match e {
                InsertError::DuplicatedRow(_) => BuildGeoError::DuplicatedProvince(name.to_owned()),
                InsertError::TooManyRows(table) => BuildGeoError::TooManyRows(table),
            })?;
        }
        let provinces = Provinces { table: provinces.finish() };
        let regions = Regions { table: regions.finish() };
        let named = |name: &str| provinces.query(&NormalizedName::from(name)).ok();
        let ends = |row: &MappingRow<'_>| {
            let unknown = |name: &str| BuildGeoError::UnknownMappingProvince(name.to_owned());
            let old = named(row.old_province).ok_or_else(|| unknown(row.old_province))?;
            let new = named(row.new_province).ok_or_else(|| unknown(row.new_province))?;
            Ok::<_, BuildGeoError>((old, new))
        };

        // 2. The mapping's moves
        let mut moved_to = HashMap::new();
        for row in mapping {
            let (old, new) = ends(row)?;
            moved_to.entry(old).or_insert(new);
        }

        // 3. The depots, in the provinces' order
        let rows = provinces.table.rows().iter().map(|named| {
            let own = named.value;
            Depot { legacy: own, current: moved_to.get(&own).copied().unwrap_or(own) } // no row moves it: it stays itself
        });
        let depots = Depots { rows: rows.collect() };

        // 4. The mapping's wards
        let mut wards = TableBuilder::new("wards", OnDuplicate::KeepFirst);
        let mut conversions = HashMap::new();
        for row in mapping {
            let (old, new) = ends(row)?;
            let depot = depots.get(old);
            let ward = Ward { id: wards.insert((new, NormalizedName::from(row.new_ward)), |id| (Ward { id }, depot))? };
            let old_ward = (depot, NormalizedName::from(row.old_district), NormalizedName::from(row.old_ward));
            conversions.entry(old_ward).or_insert(ward);
        }
        let wards = Wards { table: wards.finish(), conversions };

        // 5. The roads
        let depot = |name: &str| {
            let found = named(name).map(|p| p.id.index());
            found.ok_or_else(|| BuildGeoError::UnknownRoadDepot(name.to_owned()))
        };
        let edges = roads
            .iter()
            .map(|r| Ok((depot(r.from)?, depot(r.to)?, r.km)))
            .collect::<Result<Vec<_>, BuildGeoError>>()?;
        let roads = Roads { km: road_km(depots.rows.len(), &edges)? };

        Ok(Geo { provinces, regions, depots, wards, roads })
    }
}

/// The road distance between every two of `depots` depots. Fails when the roads add up to more than `u32::MAX` km.
fn road_km(depots: usize, roads: &[(usize, usize, Km)]) -> Result<Vec<Vec<Option<Km>>>, BuildGeoError> {
    roads.iter().try_fold(0u32, |sum, &(_, _, Km(km))| sum.checked_add(km)).ok_or(BuildGeoError::RoadsTooLong)?;
    let adj: Vec<Vec<(usize, Km)>> = (0..depots)
        .map(|p| {
            roads
                .iter()
                .filter_map(|&(a, b, km)| match (a == p, b == p) {
                    (true, _) => Some((b, km)),
                    (_, true) => Some((a, km)),
                    _ => None,
                })
                .collect()
        })
        .collect();
    Ok((0..depots).map(|src| shortest_km(&adj, src)).collect())
}

/// Dijkstra from `src` over an adjacency list. The same depot is 0 km. Private: its sums fit `u32` only because `Geo::build` checked the total.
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
                heap.push(Reverse((d + w, v))); // within the total `build` checked
            }
        }
    }
    dist
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::geo::{UnknownNewAddressError, UnknownWardError};
    use crate::normalized;

    /// Provinces of one name each, all in one region.
    pub(crate) fn rows<'a>(names: &[&'a str], region: &'a str) -> Vec<ProvinceRow<'a>> {
        names.iter().map(|&name| ProvinceRow { name, region }).collect()
    }

    pub(crate) fn row<'a>(old: [&'a str; 3], new: [&'a str; 2]) -> MappingRow<'a> {
        let [old_province, old_district, old_ward] = old;
        let [new_province, new_ward] = new;
        MappingRow { old_province, old_district, old_ward, new_province, new_ward }
    }

    #[test]
    fn roads_past_u32_km_stop_the_load() {
        let roads = [Road { from: "a", to: "b", km: Km(u32::MAX) }, Road { from: "b", to: "c", km: Km(1) }];
        assert_eq!(Geo::build(&rows(&["a", "b", "c"], "r"), &[], &roads).err(), Some(BuildGeoError::RoadsTooLong));
    }

    #[test]
    fn takes_the_shortest_route_not_the_direct_road() {
        let road = |from, to, km| Road { from, to, km: Km(km) };
        let roads = [
            road("bình phước", "đồng nai", 120),
            road("bình phước", "bình dương", 85),
            road("bình dương", "đồng nai", 25),
        ];
        let geo = Geo::build(&rows(&["bình phước", "đồng nai", "bình dương", "côn đảo"], "nam"), &[], &roads).unwrap();
        let d = |name| geo.depots.get(geo.provinces.query(&normalized(name)).unwrap());
        assert_eq!(geo.roads.km(d("bình phước"), d("đồng nai")), Some(Km(110)));
        assert_eq!(geo.roads.km(d("đồng nai"), d("bình phước")), Some(Km(110)));
        assert_eq!(geo.roads.km(d("côn đảo"), d("côn đảo")), Some(Km(0)));
        assert_eq!(geo.roads.km(d("côn đảo"), d("bình phước")), None);
    }

    /// Bình Dương joins Hồ Chí Minh: its depot moves, its old ward converts, and the new ward leads back to it. Tân Phong and Tân Quy both become Tân Hưng: one new ward, the first row's.
    #[test]
    fn the_mapping_moves_depots_and_converts_wards() {
        let mapping = [
            row(["Bình Dương", "Thủ Dầu Một", "Phú Cường"], ["Hồ Chí Minh", "Thủ Dầu Một"]),
            row(["Hồ Chí Minh", "Quận 1", "Bến Nghé"], ["Hồ Chí Minh", "Sài Gòn"]),
            row(["Hồ Chí Minh", "Quận 7", "Tân Phong"], ["Hồ Chí Minh", "Tân Hưng"]),
            row(["Hồ Chí Minh", "Quận 7", "Tân Quy"], ["Hồ Chí Minh", "Tân Hưng"]),
        ];
        let geo = Geo::build(&rows(&["Bình Dương", "Hồ Chí Minh", "Hà Nội"], "Nam"), &mapping, &[]).unwrap();
        let province = |name| geo.provinces.query(&normalized(name)).unwrap();
        let (bd, hcm, hn) = (province("Bình Dương"), province("TP. Hồ Chí Minh"), province("Hà Nội"));
        let from_bd = geo.depots.get(bd);
        assert_eq!((from_bd.legacy, from_bd.current), (bd, hcm));
        assert_eq!(geo.depots.get(hn).current, hn); // no row moves it
        let old = geo.wards.convert(from_bd, normalized("thủ dầu một"), Some(normalized("P. Phú Cường"))).unwrap();
        assert_eq!(geo.wards.query(hcm, Some(normalized("Thủ Dầu Một"))), Ok((from_bd, old))); // old and new address: one ward, from Bình Dương
        assert_eq!(geo.wards.query(bd, Some(normalized("Thủ Dầu Một"))), Err(UnknownNewAddressError)); // retired: no new wards
        let from_hcm = geo.depots.get(hcm);
        assert!(geo.wards.convert(from_hcm, normalized("Q.1"), Some(normalized("Bến Nghé"))).is_ok()); // "Quận 1" in the file
        assert_eq!(geo.wards.convert(from_hcm, normalized("Q.1"), None), Err(UnknownWardError));
        let quan_7 = |old| geo.wards.convert(from_hcm, normalized("Quận 7"), Some(normalized(old))).unwrap();
        let (tan_phong, tan_quy) = (quan_7("Tân Phong"), quan_7("Tân Quy"));
        assert_eq!(tan_phong, tan_quy); // two old wards, one new ward
        assert_eq!(geo.wards.query(hcm, Some(normalized("Tân Hưng"))), Ok((from_hcm, tan_phong)));
        assert_eq!(geo.provinces.name(hcm), "Hồ Chí Minh");
    }

    #[test]
    fn a_province_name_twice_stops_the_load() {
        let twice = rows(&["Hà Nội", "TP. HÀ NỘI"], "Bắc"); // one name, once normalised
        assert_eq!(
            Geo::build(&twice, &[], &[]).err(),
            Some(BuildGeoError::DuplicatedProvince("TP. HÀ NỘI".to_owned()))
        );
    }
}
