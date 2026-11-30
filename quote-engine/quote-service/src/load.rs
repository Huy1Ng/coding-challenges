/*! The shell that reads the data folder once and compiles it into one part per core concern (ids only) and a `Places` (names, for the edge).

A data folder that breaks the spec's promises stops the engine here, before the first order.
*/

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Debug};
use std::fs;
use std::num::{NonZeroU32, NonZeroU64};
use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::edge::name::normalise;
use crate::edge::places::{Named, Places, Ward};
use crate::edge::text::Ymd;
use quote_core::calendar::Schedule;
use quote_core::capacity::{Capacity, CapacityBoard, NoCapacityError};
use quote_core::geo::{Addressing, Depot, DepotId, Geo, Place, ProvinceId, RegionId, WardId};
use quote_core::leg::Lane;
use quote_core::rules::{
    Blocks, DistanceRule, Fees, Fuel, FuelBoard, FuelRule, FuelRules, Lanes, Posted, Routing, Service, SurchargeRule,
};
use quote_core::{Days, Dong, Grams, Km, Vehicle};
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

/// Everything in the data folder that a run only reads, compiled: one part per core concern, plus the edge's names. The core never sees this bundle, only its parts.
pub struct DataFolder {
    pub fees: Fees,
    pub fuel: Schedule<Posted>,
    pub addressing: Schedule<Addressing>,
    pub routing: Schedule<Routing>,
    pub geo: Geo,
    pub places: Places,
}

/// The data folder, and the capacity it gives a run, with nothing used yet. Apart, since a run changes the capacity and only reads the rest.
pub fn load(dir: &Path) -> Result<(DataFolder, Capacity)> {
    let names: Vec<String> = json(dir, "provinces.json")?;
    let mut provinces = HashMap::new();
    let mut rows = Vec::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        let row = Named::new(i).map_err(|e| LoadError(format!("provinces.json: more than {i} provinces: {e}")))?;
        if provinces.insert(normalise(name), row).is_some() {
            return fail(format!("provinces.json: {name} twice"));
        }
        rows.push(row);
    }
    let province = |name: &str| {
        provinces.get(&normalise(name)).copied().ok_or_else(|| LoadError(format!("unknown province {name}")))
    };

    let Regions { region_of, ids: regions, names: region_names } = regions(&names, json(dir, "regions.json")?)?;
    let region = |name: &str| regions.get(name).copied().ok_or_else(|| LoadError(format!("unknown region {name}")));

    let fees = fees(json(dir, "fees.json")?)?;
    let fuel = fuel_boards(json(dir, "fuel-prices.json")?)?;
    let mapping = mapping(&read(dir, "mapping.csv")?, &province)?;
    let capacity = capacity(json(dir, "capacity.json")?, &province, &region)?;
    let roads = roads(json(dir, "roads.json")?, &province)?;

    let Mapping { merger, merge_into, old_wards, new_wards } = mapping;
    // Every depot has a place on both sides of the merger, so the core never meets a province without a region.
    let place = |province: ProvinceId| -> Result<Place> {
        let Some(&region) = region_of.get(province.index()) else {
            return fail(format!("regions.json: no region for province {}", province.index()));
        };
        Ok(Place { province, region })
    };
    let depots: Vec<Depot> = rows
        .iter()
        .map(|n| {
            let legacy = place(n.province())?; // every depot is its own province
            let current = place(merge_into.get(&n.depot()).copied().unwrap_or(n.province()))?; // kept by the merger: itself
            Ok(Depot { id: n.depot(), legacy, current })
        })
        .collect::<Result<_>>()?;
    let addressing = Schedule::new(Addressing::Legacy, BTreeMap::from([(merger, Addressing::Current)]));
    let routing = Schedule::new(Routing::ByLane, BTreeMap::from([(roads.from, Routing::ByRoad(roads.rule))]));
    let geo = Geo::new(names.len(), &roads.edges).map_err(|e| LoadError(format!("roads.json: {e}")))?;
    let capacity = Capacity::new(capacity, &addressing, &depots);
    let places = Places { provinces, depots, old_wards, new_wards, province_names: names, region_names };
    let capacity = capacity.map_err(|e @ NoCapacityError { depot, day, .. }| {
        LoadError(format!(
            "capacity.json: from {}, {} has no capacity: {} is not on the board (spec 2.1: each board is complete)",
            Ymd(day),
            places.depot_name(depot.id),
            places.room_name(&e)
        ))
    })?;
    Ok((DataFolder { fees, fuel, addressing, routing, geo, places }, capacity))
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

/// A file's boards by the day each takes effect, in any order in the file. Two on one day stop the load rather than one replacing the other.
fn boards<T>(file: &str, boards: impl IntoIterator<Item = Result<(Date, T)>>) -> Result<BTreeMap<Date, T>> {
    let mut by_day = BTreeMap::new();
    for board in boards {
        let (day, value) = board?;
        if by_day.insert(day, value).is_some() {
            return fail(format!("{file}: two boards on {}", Ymd(day)));
        }
    }
    Ok(by_day)
}

fn kg(kg: u64) -> Result<Grams> {
    kg.checked_mul(1000).map(Grams).ok_or_else(|| LoadError(format!("{kg} kg is too large")))
}

/// regions.json, numbered in provinces.json order, so ids do not depend on hashing.
struct Regions {
    region_of: Vec<RegionId>,       // entry `i` is the region of province `i`
    ids: HashMap<String, RegionId>, // by name
    names: Vec<String>,             // by id
}

fn regions(provinces: &[String], of: HashMap<String, String>) -> Result<Regions> {
    let mut ids = HashMap::new();
    let mut names = Vec::new();
    let mut region_of = Vec::with_capacity(provinces.len());
    for p in provinces {
        let Some(r) = of.get(p) else {
            return fail(format!("regions.json: no region for {p}"));
        };
        let id = match ids.entry(r.clone()) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                let id = RegionId::new(names.len())
                    .map_err(|err| LoadError(format!("regions.json: more than {} regions: {err}", names.len())))?;
                names.push(r.clone());
                *e.insert(id)
            }
        };
        region_of.push(id);
    }
    Ok(Regions { region_of, ids, names })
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
fn fuel_boards(files: Vec<FuelBoardFile>) -> Result<Schedule<Posted>> {
    let posted = files.into_iter().map(|b| {
        Ok((day(&b.effective_from)?, Posted::Board(FuelBoard { petrol: Dong(b.petrol), diesel: Dong(b.diesel) })))
    });
    let later = boards("fuel-prices.json", posted)?;
    if later.is_empty() {
        return fail("fuel-prices.json: no boards");
    }
    Ok(Schedule::new(Posted::NotYet, later))
}

#[derive(Deserialize)]
struct CapacityFile {
    effective_from: String,
    motorbike_kg_per_day: HashMap<String, u64>,
    truck_kg_per_day: HashMap<String, u64>,
}

fn capacity(
    files: Vec<CapacityFile>,
    province: &impl Fn(&str) -> Result<Named>,
    region: &impl Fn(&str) -> Result<RegionId>,
) -> Result<Schedule<CapacityBoard>> {
    let board = |b: CapacityFile| -> Result<(Date, CapacityBoard)> {
        let motorbike = b.motorbike_kg_per_day.into_iter().map(|(name, n)| Ok((province(&name)?.province(), kg(n)?)));
        let truck = b.truck_kg_per_day.into_iter().map(|(name, n)| Ok((region(&name)?, kg(n)?)));
        let board = CapacityBoard::new(motorbike.collect::<Result<_>>()?, truck.collect::<Result<_>>()?);
        Ok((day(&b.effective_from)?, board))
    };
    let mut later = boards("capacity.json", files.into_iter().map(board))?;
    let Some((_, first)) = later.pop_first() else {
        return fail("capacity.json: no boards");
    };
    Ok(Schedule::new(first, later)) // the first board also covers the days before it
}

struct Mapping {
    merger: Date,
    merge_into: HashMap<DepotId, ProvinceId>, // depot → its current province; only depots with rows
    old_wards: HashMap<DepotId, HashMap<String, HashMap<String, Ward>>>,
    new_wards: HashMap<ProvinceId, HashMap<String, Ward>>,
}

/** mapping.csv: the current provinces and wards. The spec promises one new province per old province and one old province per new ward: the mapping is a function. Taken at its word: the first row for each key wins, nothing is checked.

A second `effective_from` would be a second redraw, and a depot has only two places (`geo::Depot`), so it stops the load rather than being dropped.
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
    let mut merge_into: HashMap<DepotId, ProvinceId> = HashMap::new();
    let mut new_wards: HashMap<ProvinceId, HashMap<String, Ward>> = HashMap::new();
    let mut old_wards: HashMap<DepotId, HashMap<String, HashMap<String, Ward>>> = HashMap::new();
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
                "mapping.csv: a second effective_from {eff}: a second redraw needs code (geo::Depot)"
            ));
        }
        merge_into.entry(old_p).or_insert(new_p);
        let ward = match new_wards.entry(new_p).or_default().entry(normalise(nw)) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                let id = WardId::new(ward_count)
                    .map_err(|e| LoadError(format!("mapping.csv: more than {ward_count} wards: {e}")))?;
                ward_count += 1;
                *e.insert(Ward { depot: old_p, id })
            }
        };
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

/// roads.json splits in two: the date and the distance rule go to the routing `Schedule`, the roads between depots to `Geo`.
struct Roads {
    from: Date,
    rule: DistanceRule,
    edges: Vec<(DepotId, DepotId, Km)>,
}

/// The spec promises no two roads join the same pair; nothing depends on it, since the shortest path takes the shorter of two.
fn roads(f: RoadsFile, province: &impl Fn(&str) -> Result<Named>) -> Result<Roads> {
    let edges = f
        .roads
        .iter()
        .map(|r| Ok((province(&r.from)?.depot(), province(&r.to)?.depot(), Km(r.km))))
        .collect::<Result<_>>()?;
    let Some(extra_day) = NonZeroU32::new(f.extra_day_km) else {
        return fail("roads.json: extra_day_km must be positive");
    };
    Ok(Roads { from: day(&f.effective_from)?, rule: DistanceRule::new(Km(f.motorbike_max_km), extra_day), edges })
}
