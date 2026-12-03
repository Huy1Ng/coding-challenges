/*! The shell that reads the data folder once (`load`) and compiles it (`compile`, no IO) into one part per core concern. Files are read and their rows handed over as the files spell them; the core builds its tables from the rows (`Geo::build`) and every name in capacity.json is looked up there.

A data folder that breaks the spec's promises stops the engine here, before the first order.
*/

use std::collections::HashMap;
use std::fs;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::text::{self, Ymd};
use quote_core::calendar::CalendarStartDate;
use quote_core::collections::{DuplicatedKeyError, NonEmpty};
use quote_core::fees::{Blocks, Fees, Lanes, Service, SurchargeRate};
use quote_core::geo::build::{MappingRow, ProvinceRow, Road};
use quote_core::geo::{AddressSchemeSchedule, Geo, Province, Region};
use quote_core::hub::{CapacityBoard, CapacitySchedule};
use quote_core::routing::{ByRoad, RoutingSchedule};
use quote_core::vehicle::{FuelBoard, FuelPrices, FuelSchedule};
use quote_core::{Days, Dong, Grams, Km, Vehicle};
use quote_utils::name::NormalizedName;
use time::Date;

/// Everything in the data folder that a run only reads, compiled: one part per core concern. The core never sees this bundle, only its parts.
pub struct DataFolder {
    pub fees: Fees,
    pub start: CalendarStartDate,
    pub fuel: FuelSchedule,
    pub schemes: AddressSchemeSchedule,
    pub routing: RoutingSchedule,
    pub capacity: CapacitySchedule,
    pub geo: Geo,
}

/// The seven files of a data folder, as text: what `compile` reads. The CLI reads them from a folder (`load`); the wasm build bakes them in.
pub struct DataFiles<'a> {
    pub provinces: &'a str,
    pub regions: &'a str,
    pub mapping: &'a str,
    pub roads: &'a str,
    pub fees: &'a str,
    pub fuel_prices: &'a str,
    pub capacity: &'a str,
}

/// The data folder, read and compiled.
pub fn load(dir: &Path) -> Result<DataFolder> {
    let read = |file: &str| fs::read_to_string(dir.join(file)).with_context(|| file.to_owned());
    compile(&DataFiles {
        provinces: &read("provinces.json")?,
        regions: &read("regions.json")?,
        mapping: &read("mapping.csv")?,
        roads: &read("roads.json")?,
        fees: &read("fees.json")?,
        fuel_prices: &read("fuel-prices.json")?,
        capacity: &read("capacity.json")?,
    })
}

/// The data folder's files, compiled. No IO.
pub fn compile(files: &DataFiles) -> Result<DataFolder> {
    let names: Vec<String> = json(files.provinces, "provinces.json")?;
    let region_of: HashMap<String, String> = json(files.regions, "regions.json")?;
    let regions = names
        .iter()
        .map(|p| region_of.get(p).with_context(|| format!("regions.json: no region for {p}")))
        .collect::<Result<Vec<&String>>>()?;
    let provinces: Vec<ProvinceRow> =
        names.iter().zip(&regions).map(|(name, region)| ProvinceRow { name, region }).collect();
    let Mapping { merge_date, rows } = mapping(files.mapping).context("mapping.csv")?;
    let mapping: Vec<MappingRow> = rows
        .iter()
        .map(|r| MappingRow {
            old_province: &r.old_province,
            old_district: &r.old_district,
            old_ward: &r.old_ward,
            new_province: &r.new_province,
            new_ward: &r.new_ward,
        })
        .collect();
    let roads: RoadsFile = json(files.roads, "roads.json")?;
    let edges: Vec<Road> = roads.roads.iter().map(|r| Road { from: &r.from, to: &r.to, km: Km(r.km) }).collect();
    let geo = Geo::build(&provinces, &mapping, &edges)?;

    let province = |name: &str| {
        let depot =
            geo.provinces.query(&NormalizedName::from(name)).with_context(|| format!("unknown province {name}"))?;
        Ok(depot.legacy) // the province of that name
    };
    let region = |name: &str| geo.regions.query(name).with_context(|| format!("unknown region {name}"));
    let fees = fees(json(files.fees, "fees.json")?);
    let fuel = fuel_boards(json(files.fuel_prices, "fuel-prices.json")?)?;
    let capacity = capacity_boards(json(files.capacity, "capacity.json")?, &province, &region)?;
    let start = CalendarStartDate::new(&fuel);

    let schemes = AddressSchemeSchedule::new(merge_date);
    let by_road = ByRoad::new(Km(roads.motorbike_max_km), roads.extra_day_km);
    let routing = RoutingSchedule::new(roads.effective_from, by_road);
    Ok(DataFolder { fees, start, fuel, schemes, routing, capacity, geo })
}

/// A JSON file, parsed straight into its typed shape: a missing key, a zero where a divisor goes, an unknown vehicle or a bad date stops the load here, named by serde.
fn json<T: DeserializeOwned>(text: &str, file: &str) -> Result<T> {
    serde_json::from_str(text).with_context(|| file.to_owned())
}

fn kg(kg: u64) -> Result<Grams> {
    kg.checked_mul(1000).map(Grams).with_context(|| format!("{kg} kg is too large"))
}

#[derive(Deserialize)]
struct FeesFile {
    first_block_g: u64,
    extra_block_g: NonZeroU64, // it divides
    lanes: LanesFile,
    fuel: FuelFile,
    surcharge_percent_per_step: u32,
    cap_percent: u32,
}

/// fees.json `lanes`: one row per lane, keyed by the spec's lane names; a missing lane stops the load.
#[derive(Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
struct LanesFile {
    local: LaneFile,
    same_province: LaneFile,
    same_region: LaneFile,
    cross_region: LaneFile,
}

#[derive(Deserialize)]
struct LaneFile {
    first_block: u64,
    per_extra_block: u64,
    #[serde(with = "VehicleName")]
    vehicle: Vehicle,
    transit_days: u32,
}

/// The core's `Vehicle`, as fees.json spells it: serde builds the core value, and checks this lists the same vehicles.
#[derive(Deserialize)]
#[serde(remote = "Vehicle", rename_all = "lowercase")]
enum VehicleName {
    Motorbike,
    Truck,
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

/// `fees.json`: one `Service` per lane, the fuel price above which the surcharge starts, and the surcharge rate. Parsed already, so it cannot fail.
fn fees(f: FeesFile) -> Fees {
    let FeesFile { first_block_g, extra_block_g, lanes, fuel, surcharge_percent_per_step, cap_percent } = f;
    let service = |l: LaneFile| Service {
        first_block_fee: Dong(l.first_block),
        per_extra_block_fee: Dong(l.per_extra_block),
        vehicle: l.vehicle,
        transit_days: Days(l.transit_days),
    };
    let LanesFile { local, same_province, same_region, cross_region } = lanes;
    // The spec fixes what each vehicle burns: `FuelFile` parses only that, so a file that says otherwise stops the load.
    let MotorbikeFuel::Petrol { reference_price: petrol } = fuel.motorbike;
    let TruckFuel::Diesel { reference_price: diesel } = fuel.truck;
    Fees {
        blocks: Blocks::new(Grams(first_block_g), extra_block_g),
        lanes: Lanes {
            local: service(local),
            same_province: service(same_province),
            same_region: service(same_region),
            cross_region: service(cross_region),
        },
        surcharge_from: FuelPrices { petrol: Dong(petrol), diesel: Dong(diesel) },
        surcharge: SurchargeRate { per_step: surcharge_percent_per_step, cap: cap_percent },
    }
}

#[derive(Deserialize)]
struct FuelBoardFile {
    #[serde(deserialize_with = "text::date")]
    effective_from: Date,
    petrol: u64,
    diesel: u64,
}

/// The first board's date is the calendar start date: an order before it is NO_PRICE_BOARD. The boards in any order in the file.
fn fuel_boards(files: Vec<FuelBoardFile>) -> Result<FuelSchedule> {
    let boards = files
        .into_iter()
        .map(|b| FuelBoard {
            effective_from: b.effective_from,
            prices: FuelPrices { petrol: Dong(b.petrol), diesel: Dong(b.diesel) },
        })
        .collect();
    let Some(boards) = NonEmpty::from_vec(boards) else {
        bail!("fuel-prices.json: no boards");
    };
    FuelSchedule::collect(boards).map_err(|e| {
        let DuplicatedKeyError(day) = e;
        anyhow!("fuel-prices.json: two boards on {}", Ymd(day))
    })
}

#[derive(Deserialize)]
struct CapacityBoardFile {
    #[serde(deserialize_with = "text::date")]
    effective_from: Date,
    motorbike_kg_per_day: HashMap<String, u64>,
    truck_kg_per_day: HashMap<String, u64>,
}

fn capacity_boards(
    files: Vec<CapacityBoardFile>,
    province: &impl Fn(&str) -> Result<Province>,
    region: &impl Fn(&str) -> Result<Region>,
) -> Result<CapacitySchedule> {
    let mut boards = Vec::with_capacity(files.len());
    for b in files {
        let day = b.effective_from;
        let mut board = CapacityBoard::builder(day);
        let on = |name: &str| format!("capacity.json: {name} twice on the board of {}", Ymd(day));
        for (name, n) in b.motorbike_kg_per_day {
            board.motorbike(province(&name)?, kg(n)?).map_err(|_| anyhow!(on(&name)))?;
        }
        for (name, n) in b.truck_kg_per_day {
            board.truck(region(&name)?, kg(n)?).map_err(|_| anyhow!(on(&name)))?;
        }
        boards.push(board.finish());
    }
    let Some(boards) = NonEmpty::from_vec(boards) else {
        bail!("capacity.json: no boards");
    };
    CapacitySchedule::collect(boards).map_err(|e| {
        let DuplicatedKeyError(day) = e;
        anyhow!("capacity.json: two boards on {}", Ymd(day))
    })
}

/// A row of mapping.csv, by its header names, as the file spells them; fields are trimmed. What the rows mean is `Geo::build`'s.
#[derive(Deserialize)]
struct MappingFile {
    old_province: String,
    old_district: String,
    old_ward: String,
    new_province: String,
    new_ward: String,
    #[serde(deserialize_with = "text::date")]
    effective_from: Date,
}

/// mapping.csv: its one date, and its rows.
struct Mapping {
    merge_date: Date,
    rows: Vec<MappingFile>,
}

/// A second `effective_from` would be a second redraw, and a depot has only two places (`geo::Depot`), so it stops the load rather than being dropped.
fn mapping(csv: &str) -> Result<Mapping> {
    let mut reader = csv::ReaderBuilder::new().trim(csv::Trim::All).from_reader(csv.as_bytes());
    let rows = reader.deserialize().collect::<Result<Vec<MappingFile>, _>>()?;
    let Some(first) = rows.first() else {
        bail!("no rows, so no merger date");
    };
    let merge_date = first.effective_from;
    if let Some(second) = rows.iter().find(|r| r.effective_from != merge_date) {
        bail!("a second effective_from {}: a second redraw needs code (geo::Depot)", Ymd(second.effective_from));
    }
    Ok(Mapping { merge_date, rows })
}

/** roads.json splits in two: the date and the distance rule go to the `RoutingSchedule`, the roads, by depot names as the file spells them, to `Geo::build`.

The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
*/
#[derive(Deserialize)]
struct RoadsFile {
    #[serde(deserialize_with = "text::date")]
    effective_from: Date,
    motorbike_max_km: u32,
    extra_day_km: NonZeroU32, // it divides
    roads: Vec<RoadFile>,
}

#[derive(Deserialize)]
struct RoadFile {
    from: String,
    to: String,
    km: u32,
}
