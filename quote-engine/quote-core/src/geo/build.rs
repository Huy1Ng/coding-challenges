/*! `Geo::build`: the data folder's rows in, the map out, once at load, in stages: each stage fills insert-only builders and reads only tables an earlier stage finished. Mints every id with the row it indexes, applies the mapping (each depot's move, the new wards and the old wards they convert from), and works out the road distances. The rows are the core's declared input: the loader fills them from the files, as spelled; nothing here reads a file.
 */

use std::collections::HashMap;
use std::fmt;

use quote_utils::name::NormalizedName;

use super::table::{Id, TableBuilder};
use super::{Depot, Geo, Named, Province, Region, Ward, row};
use crate::Km;

/// A row of provinces.json, with its region from regions.json. The region is spelled as the file spells it: no input names a region, so only data looks one up, and data to data is an exact match.
#[derive(Clone, Copy, Debug)]
pub struct ProvinceRow<'a> {
    pub name: &'a str,
    pub region: &'a str,
}

/// A row of mapping.csv, as the file spells it. Its date is the loader's: it becomes `MergerDate`.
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
            BuildGeoError::UnknownMappingProvince(name) => write!(f, "mapping.csv: unknown province {name}"),
            BuildGeoError::UnknownRoadDepot(name) => write!(f, "roads.json: unknown province {name}"),
            BuildGeoError::RoadsTooLong => f.write_str("roads.json: the roads add up to more than 4,294,967,295 km"),
        }
    }
}

impl std::error::Error for BuildGeoError {}

// ---- The build

impl Geo {
    /** Builds every part and mints every id from the data folder's rows, in stages, each reading only what an earlier stage finished:

    1. regions and provinces: a province name twice stops the load;
    2. the mapping's moves: each old province's new one;
    3. the depots: each province's row, old where it is, new where the mapping moves it;
    4. the mapping's wards: each new ward with its depot, and the old wards that convert to it;
    5. the roads.

    The mapping is a function, as the spec promises (2.1: one new province per old province, one old province per new ward, no ward split): taken at its word, the first row for each key wins. Roads go both ways; the shortest routes between every two depots in one search over all of them (Floyd–Warshall: the depots are a bounded set, 63, so its cubic cost is known and small). Fails on a province name twice, a name unknown, or when the roads add up to more than `u32::MAX` km: a shortest route uses each road at most once, so then no route can pass `Km`.
    */
    pub fn build(
        rows: &[ProvinceRow<'_>],
        mapping: &[MappingRow<'_>],
        roads: &[Road<'_>],
    ) -> Result<Geo, BuildGeoError> {
        // 1. Regions and provinces
        let mut regions = TableBuilder::new();
        let mut provinces = TableBuilder::new();
        for row in rows {
            let ProvinceRow { name, region } = *row;
            let region = Region {
                id: regions
                    .insert_or_first(region.to_owned(), |id| Named { value: Region { id }, name: region.to_owned() }),
            };
            provinces
                .insert(NormalizedName::from(name), |id| Named {
                    value: Province { id, region },
                    name: name.to_owned(),
                })
                .map_err(|_duplicated| BuildGeoError::DuplicatedProvince(name.to_owned()))?;
        }
        let provinces = provinces.finish();
        let regions = regions.finish();
        let named = |name: &str| provinces.get(&NormalizedName::from(name)).map(|row| row.value);

        // 2. The mapping's moves; each row's two provinces, looked up once and kept for step 4
        let mut ends = Vec::with_capacity(mapping.len());
        let mut moved_to = HashMap::new();
        for row in mapping {
            let old = named(row.old_province)
                .ok_or_else(|| BuildGeoError::UnknownMappingProvince(row.old_province.to_owned()))?;
            let new = named(row.new_province)
                .ok_or_else(|| BuildGeoError::UnknownMappingProvince(row.new_province.to_owned()))?;
            moved_to.entry(old).or_insert(new);
            ends.push((old, new));
        }

        // 3. The depots, in the provinces' order
        let rows = provinces.rows().iter().map(|named| {
            let own = named.value;
            Depot { old: own, new: moved_to.get(&own).copied().unwrap_or(own) } // no row moves it: it stays itself
        });
        let depots: Vec<Depot> = rows.collect();

        // 4. The mapping's wards
        let mut wards = TableBuilder::new();
        let mut conversions = HashMap::new();
        for (row, &(old, new)) in mapping.iter().zip(&ends) {
            let depot = depots[old.id.index()];
            let ward = Ward {
                id: wards.insert_or_first((new, NormalizedName::from(row.new_ward)), |id| (Ward { id }, depot)),
            };
            let old_ward = (depot, NormalizedName::from(row.old_district), NormalizedName::from(row.old_ward));
            conversions.entry(old_ward).or_insert(ward);
        }
        let wards = wards.finish();

        // 5. The roads
        let edges = roads
            .iter()
            .map(|r| {
                let from = named(r.from).ok_or_else(|| BuildGeoError::UnknownRoadDepot(r.from.to_owned()))?;
                let to = named(r.to).ok_or_else(|| BuildGeoError::UnknownRoadDepot(r.to.to_owned()))?;
                Ok((depots[from.id.index()], depots[to.id.index()], r.km))
            })
            .collect::<Result<Vec<_>, BuildGeoError>>()?;
        let roads = road_km(&depots, &edges)?;

        Ok(Geo { provinces, depots, regions, wards, conversions, roads })
    }
}

/** The road distance between every two depots, by their own rows (`row`); `None` where no route joins them. Fails when the roads add up to more than `u32::MAX` km.

Floyd–Warshall: each depot in turn may be a stop between every two, and a route through it replaces a longer one. After each turn every distance is a shortest route over the stops so far, so a route of distinct roads, within the total checked here.
*/
fn road_km(depots: &[Depot], roads: &[(Depot, Depot, Km)]) -> Result<Vec<Vec<Option<Km>>>, BuildGeoError> {
    roads.iter().try_fold(0u32, |sum, &(_, _, Km(km))| sum.checked_add(km)).ok_or(BuildGeoError::RoadsTooLong)?;
    let mut km = vec![vec![None; depots.len()]; depots.len()];
    for &depot in depots {
        km[row(depot)][row(depot)] = Some(Km(0));
    }
    for &(a, b, road) in roads {
        shorter(&mut km, a, b, road);
        shorter(&mut km, b, a, road);
    }
    for &stop in depots {
        for &from in depots {
            for &to in depots {
                let (to_stop, from_stop) = (km[row(from)][row(stop)], km[row(stop)][row(to)]);
                if let (Some(Km(a)), Some(Km(b))) = (to_stop, from_stop) {
                    // Past `u32`: longer than all the roads together, so a shorter route already holds the cell.
                    if let Some(through) = a.checked_add(b) {
                        shorter(&mut km, from, to, Km(through));
                    }
                }
            }
        }
    }
    Ok(km)
}

/// Keeps `route` from `from` to `to` if no shorter one is known.
fn shorter(km: &mut [Vec<Option<Km>>], from: Depot, to: Depot, route: Km) {
    let Km(new) = route;
    let known = km[row(from)][row(to)];
    match known {
        Some(Km(known)) if known <= new => {}
        _ => km[row(from)][row(to)] = Some(route),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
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
        let roads = [("bình phước", "đồng nai", 120), ("bình phước", "bình dương", 85), ("bình dương", "đồng nai", 25)]
            .map(|(from, to, km)| Road { from, to, km: Km(km) });
        let geo = Geo::build(&rows(&["bình phước", "đồng nai", "bình dương", "côn đảo"], "nam"), &[], &roads).unwrap();
        let d = |name| geo.query_depot(&normalized(name)).unwrap();
        assert_eq!(geo.query_road_distance(d("bình phước"), d("đồng nai")), Some(Km(110)));
        assert_eq!(geo.query_road_distance(d("đồng nai"), d("bình phước")), Some(Km(110)));
        assert_eq!(geo.query_road_distance(d("côn đảo"), d("côn đảo")), Some(Km(0)));
        assert_eq!(geo.query_road_distance(d("côn đảo"), d("bình phước")), None);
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
        let [from_bd, from_hcm, from_hn] =
            ["Bình Dương", "TP. Hồ Chí Minh", "Hà Nội"].map(|name| geo.query_depot(&normalized(name)).unwrap());
        let (bd, hcm, hn) = (from_bd.old, from_hcm.old, from_hn.old);
        assert_eq!((from_bd.old, from_bd.new), (bd, hcm));
        assert_eq!(from_hn.new, hn, "no row moves it");
        let old = geo.convert_ward(from_bd, normalized("thủ dầu một"), normalized("P. Phú Cường")).unwrap();
        assert_eq!(
            geo.query_ward(from_hcm, normalized("Thủ Dầu Một")),
            Some((from_bd, old)),
            "old and new address: one ward, from Bình Dương"
        );
        assert_eq!(geo.query_ward(from_bd, normalized("Thủ Dầu Một")), None, "retired: no new wards");
        assert!(
            geo.convert_ward(from_hcm, normalized("Q.1"), normalized("Bến Nghé")).is_some(),
            "\"Quận 1\" in the file"
        );
        let [tan_phong, tan_quy] = ["Tân Phong", "Tân Quy"]
            .map(|old| geo.convert_ward(from_hcm, normalized("Quận 7"), normalized(old)).unwrap());
        assert_eq!(tan_phong, tan_quy, "two old wards, one new ward");
        assert_eq!(geo.query_ward(from_hcm, normalized("Tân Hưng")), Some((from_hcm, tan_phong)));
        assert_eq!(geo.province_name(hcm), "Hồ Chí Minh");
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
