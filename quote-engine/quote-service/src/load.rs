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
use quote_core::calendar::{NoCapacityOn, StartingDate};
use quote_core::fees::{Blocks, Fees, Lanes, Service, SurchargeRate};
use quote_core::geo::build::{MappingRow, ProvinceRow, Road};
use quote_core::geo::{AddressingSchedule, Geo, Province, Region};
use quote_core::hub::{Capacity, CapacitySchedule, DuplicatedCapacity};
use quote_core::leg::Lane;
use quote_core::routing::{ByRoad, RoutingSchedule};
use quote_core::vehicle::{DuplicatedFuelPrices, FuelPrices, FuelSchedule};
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
    pub start: StartingDate,
    pub fuel: FuelSchedule,
    pub addressing: AddressingSchedule,
    pub routing: RoutingSchedule,
    pub capacity: CapacitySchedule,
    pub geo: Geo,
}

/// The data folder, compiled.
pub fn load(dir: &Path) -> Result<DataFolder> {
    let names: Vec<String> = json(dir, "provinces.json")?;
    let region_of: HashMap<String, String> = json(dir, "regions.json")?;
    let regions = names
        .iter()
        .map(|p| region_of.get(p).ok_or_else(|| LoadError(format!("regions.json: no region for {p}"))))
        .collect::<Result<Vec<&String>>>()?;
    let provinces: Vec<ProvinceRow> =
        names.iter().zip(&regions).map(|(name, region)| ProvinceRow { name, region }).collect();
    let Mapping { merge_date, rows } = mapping(&read(dir, "mapping.csv")?)?;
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
    let capacity = capacity(json(dir, "capacity.json")?, &province, &region)?;
    let start = StartingDate::new(&fuel, &capacity).map_err(|e| {
        let NoCapacityOn(day) = e;
        LoadError(format!("capacity.json: nothing in force on {}, when fuel prices start (spec 2.1)", Ymd(day)))
    })?;

    let addressing = AddressingSchedule::new(merge_date);
    let routing = RoutingSchedule::new(roads.from, roads.by_road);
    Ok(DataFolder { fees, start, fuel, addressing, routing, capacity, geo })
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

#[derive(Deserialize)]
struct FeesFile {
    first_block_g: u64,
    extra_block_g: u64,
    lanes: HashMap<String, LaneFile>,
    fuel: FuelFile,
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
    motorbike: MotorbikeFuel,
    truck: TruckFuel,
}

/// A motorbike burns petrol (spec 2.2 step 3): `type` must say so.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum MotorbikeFuel {
    Petrol { reference_price: u64 },
}

/// A truck burns diesel (spec 2.2 step 3): `type` must say so.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum TruckFuel {
    Diesel { reference_price: u64 },
}

/// `fees.json`: one `Service` per lane, the fuel price above which the surcharge starts, and the surcharge rate.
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
    // The spec fixes what each vehicle burns: `FuelFile` parses only that, so a file that says otherwise stops the load.
    let MotorbikeFuel::Petrol { reference_price: petrol } = f.fuel.motorbike;
    let TruckFuel::Diesel { reference_price: diesel } = f.fuel.truck;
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
        surcharge_from: FuelPrices { petrol: Dong(petrol), diesel: Dong(diesel) },
        surcharge: SurchargeRate { per_step: f.surcharge_percent_per_step, cap: f.cap_percent },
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

/// The first board's date is the starting date: an order before it is NO_PRICE_BOARD.
/// The boards in any order in the file; none posted before the first.
fn fuel_boards(files: Vec<FuelBoardFile>) -> Result<FuelSchedule> {
    let mut rows = Vec::with_capacity(files.len());
    for b in files {
        rows.push((day(&b.effective_from)?, FuelPrices { petrol: Dong(b.petrol), diesel: Dong(b.diesel) }));
    }
    let mut rows = rows.into_iter();
    let Some(first) = rows.next() else {
        return fail("fuel-prices.json: no boards");
    };
    FuelSchedule::collect(first, rows).map_err(|e| {
        let DuplicatedFuelPrices(day) = e;
        LoadError(format!("fuel-prices.json: two boards on {}", Ymd(day)))
    })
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
) -> Result<CapacitySchedule> {
    let mut rows = Vec::with_capacity(files.len());
    for b in files {
        let day = day(&b.effective_from)?;
        let mut capacity = Capacity::builder();
        let on = |name: &str| format!("capacity.json: {name} twice on the board of {}", Ymd(day));
        for (name, n) in b.motorbike_kg_per_day {
            capacity.motorbike(province(&name)?, kg(n)?).map_err(|_| LoadError(on(&name)))?;
        }
        for (name, n) in b.truck_kg_per_day {
            capacity.truck(region(&name)?, kg(n)?).map_err(|_| LoadError(on(&name)))?;
        }
        rows.push((day, capacity.finish()));
    }
    let mut rows = rows.into_iter();
    let Some(first) = rows.next() else {
        return fail("capacity.json: no boards");
    };
    CapacitySchedule::collect(first, rows).map_err(|e| {
        let DuplicatedCapacity(day) = e;
        LoadError(format!("capacity.json: two boards on {}", Ymd(day)))
    })
}

/// mapping.csv: its one date, and its rows as the file spells them: old province, district and ward, new province and ward. What the rows mean is `Geo::build`'s.
struct Mapping {
    merge_date: Date,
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

    let mut merge_date = None;
    let mut rows = Vec::new();
    for line in lines {
        let f: Vec<&str> = line.split(',').map(str::trim).collect();
        if f.len() != header.len() {
            return fail(format!("mapping.csv: bad row {line}"));
        }
        let field = |i: usize| f.get(i).copied().ok_or_else(|| LoadError(format!("mapping.csv: bad row {line}")));
        let date = day(field(eff)?)?;
        if *merge_date.get_or_insert(date) != date {
            return fail(format!(
                "mapping.csv: a second effective_from {}: a second redraw needs code (geo::Depot)",
                Ymd(date)
            ));
        }
        rows.push([field(op)?, field(od)?, field(ow)?, field(np)?, field(nw)?].map(str::to_owned));
    }

    let Some(merge_date) = merge_date else {
        return fail("mapping.csv: no rows, so no merger date");
    };
    Ok(Mapping { merge_date, rows })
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

/// roads.json splits in two: the date and the distance rule go to the `RoutingSchedule`, the roads, by depot names as the file spells them, to `Geo::build`.
struct Roads {
    from: Date,
    by_road: ByRoad,
    edges: Vec<(String, String, Km)>,
}

/// The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
fn roads(f: RoadsFile) -> Result<Roads> {
    let edges = f.roads.iter().map(|r| (r.from.clone(), r.to.clone(), Km(r.km))).collect();
    let Some(extra_day) = NonZeroU32::new(f.extra_day_km) else {
        return fail("roads.json: extra_day_km must be positive");
    };
    Ok(Roads { from: day(&f.effective_from)?, by_road: ByRoad::new(Km(f.motorbike_max_km), extra_day), edges })
}
