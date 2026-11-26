/*! The shell that reads the data folder once and compiles it into one part per core concern (ids only) and a `Places` (names, for the edge).

A data folder that breaks the spec's promises stops the engine here, before the first order.
*/

use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::fs;
use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::edge::name::normalise;
use crate::edge::places::{Named, Places};
use quote_core::calendar::{Effective, Schedule};
use quote_core::dispatch::{CapacityBoard, Hub, Hubs};
use quote_core::edition::{Edition, Legacy, ProvinceId, RegionId, WardId, Wards2025, Wards2025Address};
use quote_core::geo::{Depot, Geo};
use quote_core::leg::Lane;
use quote_core::rules::{
    Blocks, DistanceRule, Fees, Fuel, FuelBoard, FuelRule, FuelRules, Lanes, Rulebook, Service, SurchargeRule,
};
use quote_core::{Days, Dong, Grams, Km, Vehicle};
use time::Date;

#[derive(Debug)]
pub struct LoadError(String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "data folder: {}", self.0)
    }
}

impl std::error::Error for LoadError {}

type Result<T> = std::result::Result<T, LoadError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(LoadError(msg.into()))
}

/// Everything in the data folder, compiled: one part per core concern, plus the edge's names. The core never sees this bundle, only its parts.
pub struct DataFolder {
    pub rulebook: Rulebook,
    pub editions: Schedule<Edition>,
    pub geo: Geo,
    pub hubs: Hubs,
    pub places: Places,
}

pub fn load(dir: &Path) -> Result<DataFolder> {
    let names: Vec<String> = json(dir, "provinces.json")?;
    let mut places = Places::default();
    for (i, name) in names.iter().enumerate() {
        if places.provinces.insert(normalise(name), Named::new(i)).is_some() {
            return fail(format!("provinces.json: {name} twice"));
        }
    }
    let province = |name: &str| {
        places.provinces.get(&normalise(name)).copied().ok_or_else(|| LoadError(format!("unknown province {name}")))
    };

    let (region_of, regions) = regions(&names, json(dir, "regions.json")?)?;
    let region = |name: &str| regions.get(name).copied().ok_or_else(|| LoadError(format!("unknown region {name}")));

    let fees = fees(json(dir, "fees.json")?)?;
    let fuel = fuel_boards(json(dir, "fuel-prices.json")?)?;
    let mapping = mapping(&read(dir, "mapping.csv")?, &province)?;
    let capacity = capacity(json(dir, "capacity.json")?, names.len(), regions.len(), &province, &region)?;
    let roads = roads(json(dir, "roads.json")?, &province)?;

    let Mapping { merger, merge_into, old_wards, new_wards } = mapping;
    places.old_wards = old_wards;
    places.new_wards = new_wards;
    let province_of = (0..names.len())
        .map(|i| merge_into.get(&Depot::new(i)).copied().unwrap_or(ProvinceId::new(i))) // kept by the merger: itself
        .collect();
    let editions = vec![
        Effective { from: Date::MIN, value: Edition::Legacy(Legacy::new(region_of.clone())) }, // from the beginning of time
        Effective { from: merger, value: Edition::Wards2025(Wards2025::new(province_of, region_of)) },
    ];
    let Some(editions) = Schedule::new(editions) else {
        return fail("mapping.csv: the merger cannot be the first day of the calendar");
    };
    let Some(distance_rule) = Schedule::new(vec![Effective { from: roads.from, value: roads.rule }]) else {
        return fail("roads.json: no distance rule"); // one entry: cannot fail
    };
    Ok(DataFolder {
        rulebook: Rulebook::new(fees, fuel, distance_rule),
        hubs: Hubs::new(capacity, &editions),
        editions,
        geo: Geo::new(names.len(), &roads.edges),
        places,
    })
}

fn read(dir: &Path, file: &str) -> Result<String> {
    fs::read_to_string(dir.join(file)).map_err(|e| LoadError(format!("{file}: {e}")))
}

fn json<T: DeserializeOwned>(dir: &Path, file: &str) -> Result<T> {
    serde_json::from_str(&read(dir, file)?).map_err(|e| LoadError(format!("{file}: {e}")))
}

fn day(s: &str) -> Result<Date> {
    crate::edge::text::day(s).ok_or_else(|| LoadError(format!("not a date: {s}")))
}

fn kg(kg: u64) -> Result<Grams> {
    kg.checked_mul(1000).map(Grams).ok_or_else(|| LoadError(format!("{kg} kg is too large")))
}

/// The region of each province, in provinces.json order. Region ids follow that order too, so they do not depend on hashing.
fn regions(provinces: &[String], of: HashMap<String, String>) -> Result<(Vec<RegionId>, HashMap<String, RegionId>)> {
    let mut ids = HashMap::new();
    let mut region_of = Vec::with_capacity(provinces.len());
    for p in provinces {
        let Some(r) = of.get(p) else {
            return fail(format!("regions.json: no region for {p}"));
        };
        let next = RegionId::new(ids.len());
        region_of.push(*ids.entry(r.clone()).or_insert(next));
    }
    Ok((region_of, ids))
}

#[derive(Deserialize)]
struct FeesFile {
    first_block_g: u64,
    extra_block_g: u64,
    lanes: HashMap<String, LaneFile>,
    fuel: HashMap<String, FuelFile>,
    surcharge_percent_per_step: u32,
    cap_percent: u32,
}

#[derive(Deserialize)]
struct LaneFile {
    first_block: u64,
    per_extra_block: u64,
    vehicle: String,
    transit_days: u32,
}

#[derive(Deserialize)]
struct FuelFile {
    #[serde(rename = "type")]
    fuel: String,
    reference_price: u64,
}

/// `fees.json`: one `Service` per lane, one `FuelRule` per vehicle.
fn fees(f: FeesFile) -> Result<Fees> {
    let service = |l: Lane| -> Result<Service> {
        let Some(x) = f.lanes.get(l.as_str()) else {
            return fail(format!("fees.json: no lane {}", l.as_str()));
        };
        Ok(Service {
            first_block_fee: Dong(x.first_block),
            per_extra_block_fee: Dong(x.per_extra_block),
            vehicle: vehicle(&x.vehicle)?,
            transit_days: Days(x.transit_days),
        })
    };
    let fuel = |v: &str| -> Result<FuelRule> {
        let Some(x) = f.fuel.get(v) else {
            return fail(format!("fees.json: no fuel for {v}"));
        };
        let fuel = match x.fuel.as_str() {
            "petrol" => Fuel::Petrol,
            "diesel" => Fuel::Diesel,
            other => return fail(format!("fees.json: unknown fuel {other}")),
        };
        Ok(FuelRule { fuel, reference: Dong(x.reference_price) })
    };
    let Some(blocks) = Blocks::new(Grams(f.first_block_g), Grams(f.extra_block_g)) else {
        return fail("fees.json: extra_block_g must be positive");
    };
    Ok(Fees {
        blocks,
        lanes: Lanes {
            local: service(Lane::Local)?,
            same_province: service(Lane::SameProvince)?,
            same_region: service(Lane::SameRegion)?,
            cross_region: service(Lane::CrossRegion)?,
        },
        fuel: FuelRules { motorbike: fuel("motorbike")?, truck: fuel("truck")? },
        surcharge: SurchargeRule { per_step: f.surcharge_percent_per_step, cap: f.cap_percent },
    })
}

fn vehicle(s: &str) -> Result<Vehicle> {
    match s {
        "motorbike" => Ok(Vehicle::Motorbike),
        "truck" => Ok(Vehicle::Truck),
        other => fail(format!("fees.json: unknown vehicle {other}")),
    }
}

#[derive(Deserialize)]
struct FuelBoardFile {
    effective_from: String,
    petrol: u64,
    diesel: u64,
}

fn fuel_boards(boards: Vec<FuelBoardFile>) -> Result<Schedule<FuelBoard>> {
    let boards = boards
        .into_iter()
        .map(|b| {
            Ok(Effective {
                from: day(&b.effective_from)?,
                value: FuelBoard { petrol: Dong(b.petrol), diesel: Dong(b.diesel) },
            })
        })
        .collect::<Result<_>>()?;
    Schedule::new(boards).ok_or_else(|| LoadError("fuel-prices.json: no boards, or two on one day".into()))
}

#[derive(Deserialize)]
struct CapacityFile {
    effective_from: String,
    motorbike_kg_per_day: HashMap<String, u64>,
    truck_kg_per_day: HashMap<String, u64>,
}

fn capacity(
    boards: Vec<CapacityFile>,
    provinces: usize,
    regions: usize,
    province: &impl Fn(&str) -> Result<Named>,
    region: &impl Fn(&str) -> Result<RegionId>,
) -> Result<Schedule<CapacityBoard>> {
    let board = |b: CapacityFile| -> Result<Effective<CapacityBoard>> {
        let mut room = CapacityBoard::new(provinces, regions);
        let mut put = |hub: Hub, n: u64| {
            // out of range only through a loader bug: every id here comes from the same names
            room.set(hub, kg(n)?).ok_or_else(|| LoadError(format!("hub {hub:?} out of range")))
        };
        for (name, n) in b.motorbike_kg_per_day {
            put(Hub::Province(province(&name)?.province()), n)?;
        }
        for (name, n) in b.truck_kg_per_day {
            put(Hub::Region(region(&name)?), n)?;
        }
        Ok(Effective { from: day(&b.effective_from)?, value: room })
    };
    let boards = boards.into_iter().map(board).collect::<Result<_>>()?;
    Schedule::new(boards).ok_or_else(|| LoadError("capacity.json: no boards, or two on one day".into()))
}

struct Mapping {
    merger: Date,
    merge_into: HashMap<Depot, ProvinceId>, // depot → its `Wards2025` province; only depots with rows
    old_wards: HashMap<Depot, HashMap<String, HashMap<String, Wards2025Address>>>,
    new_wards: HashMap<ProvinceId, HashMap<String, Wards2025Address>>,
}

/** mapping.csv: the `Wards2025` edition. The spec promises one new province per old province and one old province per new ward: the mapping is a function. Taken at its word: the first row for each key wins, nothing is checked.

A second `effective_from` would be a second redraw, and every edition is named in code (`edition::Edition`), so it stops the load rather than being dropped.
*/
fn mapping(csv: &str, province: &impl Fn(&str) -> Result<Named>) -> Result<Mapping> {
    let mut lines = csv.lines().filter(|l| !l.trim().is_empty());
    let header: Vec<&str> = lines.next().unwrap_or_default().split(',').map(str::trim).collect();
    let col = |name: &str| {
        header.iter().position(|h| *h == name).ok_or_else(|| LoadError(format!("mapping.csv: no column {name}")))
    };
    let [op, od, ow, np, nw, eff] = [
        col("old_province")?,
        col("old_district")?,
        col("old_ward")?,
        col("new_province")?,
        col("new_ward")?,
        col("effective_from")?,
    ];

    let mut merger = None;
    let mut merge_into: HashMap<Depot, ProvinceId> = HashMap::new();
    let mut new_wards: HashMap<ProvinceId, HashMap<String, Wards2025Address>> = HashMap::new();
    let mut old_wards: HashMap<Depot, HashMap<String, HashMap<String, Wards2025Address>>> = HashMap::new();
    let mut ward_count = 0;

    for line in lines {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != header.len() {
            return fail(format!("mapping.csv: bad row {line}"));
        }
        let field = |i: usize| f.get(i).copied().ok_or_else(|| LoadError(format!("mapping.csv: bad row {line}")));
        let [op, od, ow, np, nw, eff] = [field(op)?, field(od)?, field(ow)?, field(np)?, field(nw)?, field(eff)?];
        let (old_p, new_p, date) = (province(op)?.depot(), province(np)?.province(), day(eff)?);
        if *merger.get_or_insert(date) != date {
            return fail(format!(
                "mapping.csv: a second effective_from {eff}: a new edition needs code (edition::Edition)"
            ));
        }
        merge_into.entry(old_p).or_insert(new_p);
        let ward = *new_wards.entry(new_p).or_default().entry(normalise(nw)).or_insert_with(|| {
            ward_count += 1;
            Wards2025Address::new(old_p, WardId::new(ward_count - 1))
        });
        old_wards.entry(old_p).or_default().entry(normalise(od)).or_default().insert(normalise(ow), ward);
    }

    let Some(merger) = merger else {
        return fail("mapping.csv: no rows, so no merger date");
    };
    Ok(Mapping { merger, merge_into, old_wards, new_wards })
}

#[derive(Deserialize)]
struct RoadsFile {
    effective_from: String,
    motorbike_max_km: u32,
    extra_day_km: u32,
    roads: Vec<RoadFile>,
}

#[derive(Deserialize)]
struct RoadFile {
    from: String,
    to: String,
    km: u32,
}

/// roads.json splits in two: the date and the distance rule go to `Rulebook`, the roads between depots to `Geo`.
struct Roads {
    from: Date,
    rule: DistanceRule,
    edges: Vec<(Depot, Depot, Km)>,
}

/// The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
fn roads(f: RoadsFile, province: &impl Fn(&str) -> Result<Named>) -> Result<Roads> {
    let edges = f
        .roads
        .iter()
        .map(|r| Ok((province(&r.from)?.depot(), province(&r.to)?.depot(), Km(r.km))))
        .collect::<Result<_>>()?;
    let Some(rule) = DistanceRule::new(Km(f.motorbike_max_km), Km(f.extra_day_km)) else {
        return fail("roads.json: extra_day_km must be positive");
    };
    Ok(Roads { from: day(&f.effective_from)?, rule, edges })
}
