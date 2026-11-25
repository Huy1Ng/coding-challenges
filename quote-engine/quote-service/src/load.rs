/*! The shell that reads the data folder once and compiles it into one part per core concern (ids only) and a `Gazetteer` (names, for the edge).

A data folder that breaks the spec's promises stops the engine here, before the first order.
*/

use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::fs;
use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::edge::gazetteer::Gazetteer;
use crate::edge::name::normalise;
use quote_core::calendar::{Calendar, Fuel, FuelBoard, RoadRules, Timeline};
use quote_core::dispatch::{HubRoom, Hubs};
use quote_core::geo::{
    Deliveries, Delivery, Geo, Id, Lane, Merged, PerId, PerLane, PerProvince, ProvinceId, RegionId, WardId,
};
use quote_core::pricing::{Blocks, Fees, FuelRule, Rate, SurchargeRule};
use quote_core::{Days, Dong, Grams, Km, PerVehicle, Vehicle};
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
    pub calendar: Calendar,
    pub geo: Geo,
    pub fees: Fees,
    pub deliveries: Deliveries,
    pub hubs: Hubs,
    pub gazetteer: Gazetteer,
}

pub fn load(dir: &Path) -> Result<DataFolder> {
    let names: Vec<String> = json(dir, "provinces.json")?;
    let mut gaz = Gazetteer::default();
    for (i, name) in names.iter().enumerate() {
        if gaz.provinces.insert(normalise(name).to_owned(), ProvinceId::new(i)).is_some() {
            return fail(format!("provinces.json: {name} twice"));
        }
    }
    let province = |name: &str| gaz.province(name).ok_or_else(|| LoadError(format!("unknown province {name}")));

    let (region_of, regions) = regions(&names, json(dir, "regions.json")?)?;
    let region = |name: &str| regions.get(name).copied().ok_or_else(|| LoadError(format!("unknown region {name}")));

    let (fees, deliveries) = fees(json(dir, "fees.json")?)?;
    let fuel = fuel_boards(json(dir, "fuel-prices.json")?)?;
    let mapping = mapping(&read(dir, "mapping.csv")?, names.len(), &province)?;
    let capacity = capacity(json(dir, "capacity.json")?, names.len(), regions.len(), &province, &region)?;
    let roads = roads(json(dir, "roads.json")?, &province)?;

    let Mapping { merger, successor, old_wards, new_wards } = mapping;
    gaz.old_wards = old_wards;
    gaz.new_wards = new_wards;
    Ok(DataFolder {
        calendar: Calendar::new(fuel, merger, roads.from, roads.rules),
        hubs: Hubs::new(capacity, merger, &successor, &region_of),
        geo: Geo::new(region_of, &roads.edges),
        fees,
        deliveries,
        gazetteer: gaz,
    })
}

/// The entry for an id this loader made; out of range only through a loader bug.
fn slot<K: Id + Debug, T>(table: &mut PerId<K, T>, k: K) -> Result<&mut T> {
    table.get_mut(k).ok_or_else(|| LoadError(format!("id {k:?} out of range")))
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

/// Region ids in the order of provinces.json, so ids do not depend on hashing.
fn regions(
    provinces: &[String],
    of: HashMap<String, String>,
) -> Result<(PerProvince<RegionId>, HashMap<String, RegionId>)> {
    let mut ids = HashMap::new();
    let mut region_of = Vec::with_capacity(provinces.len());
    for p in provinces {
        let Some(r) = of.get(p) else {
            return fail(format!("regions.json: no region for {p}"));
        };
        let next = RegionId::new(ids.len());
        region_of.push(*ids.entry(r.clone()).or_insert(next));
    }
    Ok((PerProvince::from_vec(region_of), ids))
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

/// `fees.json` holds two concerns per lane: its rate (money) and how it delivers (vehicle, transit). The file's shape stays here; the core gets them apart.
fn fees(f: FeesFile) -> Result<(Fees, Deliveries)> {
    let lane = |l: Lane| f.lanes.get(l.as_str()).ok_or_else(|| LoadError(format!("fees.json: no lane {}", l.as_str())));
    let rates = per_lane(|l| {
        let x = lane(l)?;
        Ok(Rate { first_block: Dong(x.first_block), per_extra_block: Dong(x.per_extra_block) })
    })?;
    let deliveries = per_lane(|l| {
        let x = lane(l)?;
        Ok(Delivery { vehicle: vehicle(&x.vehicle)?, transit: Days(x.transit_days) })
    })?;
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
    let fees = Fees {
        blocks,
        rates,
        fuel: PerVehicle { motorbike: fuel("motorbike")?, truck: fuel("truck")? },
        surcharge: SurchargeRule { per_step: f.surcharge_percent_per_step, cap: f.cap_percent },
    };
    Ok((fees, deliveries))
}

/// One value per lane, each from `f`, by name.
fn per_lane<T>(mut f: impl FnMut(Lane) -> Result<T>) -> Result<PerLane<T>> {
    Ok(PerLane {
        local: f(Lane::Local)?,
        same_province: f(Lane::SameProvince)?,
        same_region: f(Lane::SameRegion)?,
        cross_region: f(Lane::CrossRegion)?,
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

fn fuel_boards(boards: Vec<FuelBoardFile>) -> Result<Timeline<FuelBoard>> {
    let boards = boards
        .into_iter()
        .map(|b| Ok((day(&b.effective_from)?, FuelBoard { petrol: Dong(b.petrol), diesel: Dong(b.diesel) })))
        .collect::<Result<_>>()?;
    Timeline::new(boards).ok_or_else(|| LoadError("fuel-prices.json: no boards, or two on one day".into()))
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
    province: &impl Fn(&str) -> Result<ProvinceId>,
    region: &impl Fn(&str) -> Result<RegionId>,
) -> Result<Timeline<HubRoom>> {
    let board = |b: CapacityFile| -> Result<(Date, HubRoom)> {
        let mut room = HubRoom { motorbike: PerId::filled(provinces, None), truck: PerId::filled(regions, None) };
        for (name, n) in b.motorbike_kg_per_day {
            *slot(&mut room.motorbike, province(&name)?)? = Some(kg(n)?);
        }
        for (name, n) in b.truck_kg_per_day {
            *slot(&mut room.truck, region(&name)?)? = Some(kg(n)?);
        }
        Ok((day(&b.effective_from)?, room))
    };
    let boards = boards.into_iter().map(board).collect::<Result<_>>()?;
    Timeline::new(boards).ok_or_else(|| LoadError("capacity.json: no boards, or two on one day".into()))
}

struct Mapping {
    merger: Date,
    successor: PerProvince<ProvinceId>, // old → new province; identity for provinces with no rows
    old_wards: HashMap<ProvinceId, HashMap<String, HashMap<String, Merged>>>,
    new_wards: HashMap<ProvinceId, HashMap<String, Merged>>,
}

/// mapping.csv. The spec promises one merger date, one new province per old province, and one old province per new ward: the mapping is a function. Taken at its word: the first row for each key wins, nothing is checked.
fn mapping(csv: &str, provinces: usize, province: &impl Fn(&str) -> Result<ProvinceId>) -> Result<Mapping> {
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
    let mut successor: HashMap<ProvinceId, ProvinceId> = HashMap::new();
    let mut new_wards: HashMap<ProvinceId, HashMap<String, Merged>> = HashMap::new();
    let mut old_wards: HashMap<ProvinceId, HashMap<String, HashMap<String, Merged>>> = HashMap::new();
    let mut ward_count = 0;

    for line in lines {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != header.len() {
            return fail(format!("mapping.csv: bad row {line}"));
        }
        let field = |i: usize| f.get(i).copied().ok_or_else(|| LoadError(format!("mapping.csv: bad row {line}")));
        let [op, od, ow, np, nw, eff] = [field(op)?, field(od)?, field(ow)?, field(np)?, field(nw)?, field(eff)?];
        let (old_p, new_p, date) = (province(op)?, province(np)?, day(eff)?);
        merger.get_or_insert(date);
        successor.entry(old_p).or_insert(new_p);
        let ward = *new_wards.entry(new_p).or_default().entry(normalise(nw).to_owned()).or_insert_with(|| {
            ward_count += 1;
            Merged::new(new_p, WardId::new(ward_count - 1), old_p)
        });
        old_wards
            .entry(old_p)
            .or_default()
            .entry(normalise(od).to_owned())
            .or_default()
            .insert(normalise(ow).to_owned(), ward);
    }

    let Some(merger) = merger else {
        return fail("mapping.csv: no rows, so no merger date");
    };
    let mut succ = PerProvince::from_vec((0..provinces).map(ProvinceId::new).collect());
    for (old, new) in successor {
        *slot(&mut succ, old)? = new;
    }
    Ok(Mapping { merger, successor: succ, old_wards, new_wards })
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

/// roads.json splits in two: the date and rules go to `Calendar`, the roads to `Geo`.
struct Roads {
    from: Date,
    rules: RoadRules,
    edges: Vec<(ProvinceId, ProvinceId, Km)>,
}

/// The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
fn roads(f: RoadsFile, province: &impl Fn(&str) -> Result<ProvinceId>) -> Result<Roads> {
    let edges = f.roads.iter().map(|r| Ok((province(&r.from)?, province(&r.to)?, Km(r.km)))).collect::<Result<_>>()?;
    let Some(rules) = RoadRules::new(Km(f.motorbike_max_km), Km(f.extra_day_km)) else {
        return fail("roads.json: extra_day_km must be positive");
    };
    Ok(Roads { from: day(&f.effective_from)?, rules, edges })
}
