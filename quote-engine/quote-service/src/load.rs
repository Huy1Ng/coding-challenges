/*! The shell that reads the data folder once and compiles it into one part per core concern. Files are read and their rows handed over as the files spell them; the core builds its tables from the rows (`Geo::build`) and every name in capacity.json is looked up there.

A data folder that breaks the spec's promises stops the engine here, before the first order.
*/

use std::collections::HashMap;
use std::fmt::{self, Debug};
use std::fs;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::edge::text::Ymd;
use quote_core::calendar::{DayTwice, Schedule};
use quote_core::capacity::{Capacity, CapacityBoard, NoCapacityError};
use quote_core::geo::build::{MappingRow, ProvinceRow, Road};
use quote_core::geo::{Addressing, Geo, Province, Region};
use quote_core::leg::Lane;
use quote_core::rules::{
    Blocks, DistanceRule, Fees, Fuel, FuelBoard, FuelRule, FuelRules, Lanes, Posted, Routing, Service, SurchargeRule,
};
use quote_core::{Days, Dong, Grams, Km, Vehicle};
use quote_utils::name::NormalizedName;
use time::Date;

#[derive(Debug)]
pub struct LoadError(String);

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let LoadError(msg) = self;
        write!(f, "data folder: {msg}")
    }
}

impl std::error::Error for LoadError {}

type Result<T> = std::result::Result<T, LoadError>;

fn fail<T>(msg: impl Into<String>) -> Result<T> {
    Err(LoadError(msg.into()))
}

/// Everything in the data folder that a run only reads, compiled: one part per core concern. The core never sees this bundle, only its parts.
pub struct DataFolder {
    pub fees: Fees,
    pub fuel: Schedule<Posted>,
    pub addressing: Schedule<Addressing>,
    pub routing: Schedule<Routing>,
    pub geo: Geo,
}

/// The data folder, and the capacity it gives a run, with nothing used yet. Apart, since a run changes the capacity and only reads the rest.
pub fn load(dir: &Path) -> Result<(DataFolder, Capacity)> {
    let names: Vec<String> = json(dir, "provinces.json")?;
    let region_of: HashMap<String, String> = json(dir, "regions.json")?;
    let regions = names
        .iter()
        .map(|p| region_of.get(p).ok_or_else(|| LoadError(format!("regions.json: no region for {p}"))))
        .collect::<Result<Vec<&String>>>()?;
    let provinces: Vec<ProvinceRow> =
        names.iter().zip(&regions).map(|(name, region)| ProvinceRow { name, region }).collect();
    let Mapping { merger, rows } = mapping(&read(dir, "mapping.csv")?)?;
    let mapping: Vec<MappingRow> = rows
        .iter()
        .map(|[op, od, ow, np, nw]| MappingRow {
            old_province: op,
            old_district: od,
            old_ward: ow,
            new_province: np,
            new_ward: nw,
        })
        .collect();
    let roads = roads(json(dir, "roads.json")?)?;
    let edges: Vec<Road> = roads.edges.iter().map(|(from, to, km)| Road { from, to, km: *km }).collect();
    let geo = Geo::build(&provinces, &mapping, &edges).map_err(|e| LoadError(e.to_string()))?;

    let province = |name: &str| {
        geo.provinces.query(&NormalizedName::from(name)).map_err(|_| LoadError(format!("unknown province {name}")))
    };
    let region = |name: &str| geo.regions.query(name).map_err(|_| LoadError(format!("unknown region {name}")));
    let fees = fees(json(dir, "fees.json")?)?;
    let fuel = fuel_boards(json(dir, "fuel-prices.json")?)?;
    let boards = capacity(json(dir, "capacity.json")?, &province, &region)?;

    let mut addressing = Schedule::builder();
    addressing.insert(merger, Addressing::Current).map_err(|e| twice("mapping.csv", e))?;
    let addressing = addressing.finish(Addressing::Legacy);
    let mut routing = Schedule::builder();
    routing.insert(roads.from, Routing::ByRoad(roads.rule)).map_err(|e| twice("roads.json", e))?;
    let routing = routing.finish(Routing::ByLane);
    let capacity =
        Capacity::new(boards, &addressing, geo.depots.all()).map_err(|e @ NoCapacityError { depot, day, .. }| {
            LoadError(format!(
                "capacity.json: from {}, {} has no capacity: {} is not on the board (spec 2.1: each board is complete)",
                Ymd(day),
                geo.provinces.name(depot.legacy),
                room_name(&geo, &e)
            ))
        })?;
    Ok((DataFolder { fees, fuel, addressing, routing, geo }, capacity))
}

/// The province (motorbike) or region (truck) with no capacity: the one the error's place names, as its file spells it.
pub fn room_name<'g>(geo: &'g Geo, e: &NoCapacityError) -> &'g str {
    match e.vehicle {
        Vehicle::Motorbike => geo.provinces.name(e.province),
        Vehicle::Truck => geo.regions.name(e.province.region()),
    }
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

/// Two boards of `file` on one day: the schedule refused the second.
fn twice(file: &str, e: DayTwice) -> LoadError {
    let DayTwice(day) = e;
    LoadError(format!("{file}: two boards on {}", Ymd(day)))
}

fn kg(kg: u64) -> Result<Grams> {
    kg.checked_mul(1000).map(Grams).ok_or_else(|| LoadError(format!("{kg} kg is too large")))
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
    let Some(extra) = NonZeroU64::new(f.extra_block_g) else {
        return fail("fees.json: extra_block_g must be positive");
    };
    Ok(Fees {
        blocks: Blocks::new(Grams(f.first_block_g), extra),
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

/// No price before the first board: `Posted::NotYet`, so NO_PRICE_BOARD.
/// The boards in any order in the file; none posted before the first.
fn fuel_boards(files: Vec<FuelBoardFile>) -> Result<Schedule<Posted>> {
    if files.is_empty() {
        return fail("fuel-prices.json: no boards");
    }
    let mut fuel = Schedule::builder();
    for b in files {
        let board = Posted::Board(FuelBoard { petrol: Dong(b.petrol), diesel: Dong(b.diesel) });
        fuel.insert(day(&b.effective_from)?, board).map_err(|e| twice("fuel-prices.json", e))?;
    }
    Ok(fuel.finish(Posted::NotYet))
}

#[derive(Deserialize)]
struct CapacityFile {
    effective_from: String,
    motorbike_kg_per_day: HashMap<String, u64>,
    truck_kg_per_day: HashMap<String, u64>,
}

fn capacity(
    files: Vec<CapacityFile>,
    province: &impl Fn(&str) -> Result<Province>,
    region: &impl Fn(&str) -> Result<Region>,
) -> Result<Schedule<CapacityBoard>> {
    if files.is_empty() {
        return fail("capacity.json: no boards");
    }
    let mut boards = Schedule::builder();
    for b in files {
        let day = day(&b.effective_from)?;
        let mut board = CapacityBoard::builder();
        let on = |name: &str| format!("capacity.json: {name} twice on the board of {}", Ymd(day));
        for (name, n) in b.motorbike_kg_per_day {
            board.motorbike(province(&name)?, kg(n)?).map_err(|_| LoadError(on(&name)))?;
        }
        for (name, n) in b.truck_kg_per_day {
            board.truck(region(&name)?, kg(n)?).map_err(|_| LoadError(on(&name)))?;
        }
        boards.insert(day, board.finish()).map_err(|e| twice("capacity.json", e))?;
    }
    Ok(boards.finish(CapacityBoard::empty())) // before the first board: no room anywhere
}

/// mapping.csv: its one date, and its rows as the file spells them: old province, district and ward, new province and ward. What the rows mean is `Geo::build`'s.
struct Mapping {
    merger: Date,
    rows: Vec<[String; 5]>,
}

/// A second `effective_from` would be a second redraw, and a depot has only two places (`geo::Depot`), so it stops the load rather than being dropped.
fn mapping(csv: &str) -> Result<Mapping> {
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
    let mut rows = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != header.len() {
            return fail(format!("mapping.csv: bad row {line}"));
        }
        let field = |i: usize| f.get(i).copied().ok_or_else(|| LoadError(format!("mapping.csv: bad row {line}")));
        let date = day(field(eff)?)?;
        if *merger.get_or_insert(date) != date {
            return fail(format!(
                "mapping.csv: a second effective_from {}: a second redraw needs code (geo::Depot)",
                Ymd(date)
            ));
        }
        rows.push([field(op)?, field(od)?, field(ow)?, field(np)?, field(nw)?].map(str::to_owned));
    }

    let Some(merger) = merger else {
        return fail("mapping.csv: no rows, so no merger date");
    };
    Ok(Mapping { merger, rows })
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

/// roads.json splits in two: the date and the distance rule go to the routing `Schedule`, the roads, by depot names as the file spells them, to `Geo::build`.
struct Roads {
    from: Date,
    rule: DistanceRule,
    edges: Vec<(String, String, Km)>,
}

/// The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
fn roads(f: RoadsFile) -> Result<Roads> {
    let edges = f.roads.iter().map(|r| (r.from.clone(), r.to.clone(), Km(r.km))).collect();
    let Some(extra_day) = NonZeroU32::new(f.extra_day_km) else {
        return fail("roads.json: extra_day_km must be positive");
    };
    Ok(Roads { from: day(&f.effective_from)?, rule: DistanceRule::new(Km(f.motorbike_max_km), extra_day), edges })
}
