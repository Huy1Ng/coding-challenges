# Design: Merger Day quote engine

Status: implemented; all 22 worked examples pass, and 1M orders run in about 3.4 s. Sections 3 to 9 describe the code as it is (synced 2026-12-03, after the names were aligned with the spec); section 19 lists the shapes tried and dropped on the way. Decisions are marked **[decided]**, open points **[open]**.

## 1. Goals and constraints

| Goal | Source |
| --- | --- |
| Correct quotes for every judge scenario | spec, 18 pts |
| Clean Rust, single binary | team |
| Deterministic speed: bounded worst case, not just a good average | team |
| Deterministic memory: predictable footprint, no hidden growth | team |
| 1,000,000 orders in under 60 s | spec AC-09 |
| Output is a pure function of `(data folder, input stream)` | spec 1.2 |
| Nothing reads the system clock | spec 1.2 |

**[decided]** Native first. WASM was a stretch goal, possible because the core does no IO. Built 2026-12-01 as `quote-wasm`: the engine in a browser page with an order form, the data folder baked in, the record of orders in memory (section 12, "WASM").

**[decided]** A *run* is one invocation of `run.sh`: it starts from empty state and ends at EOF. State never carries over between runs. A restart is a new run, and recovery means replaying the input from line 1, which gives identical output.

**[decided]** Single process. All mutable state lives in one in-process component, the service `Engine` (section 10), created at the start of the run and dropped at the end.

### Beyond the spec

| Claim | How it is shown |
| --- | --- |
| Parse, don't validate | every check is a constructor or a stage that returns a more precise type (section 8) |
| Invalid states are unrepresentable | the type table in section 8; a wrong combination does not compile |
| Functional core | the core does no IO: every function completes from its arguments, without files, stdin, network or clock. Mutation inside the core is fine (`dispatch(&mut Hubs, ..)`) |
| One owner of state | the service `Engine` owns the hubs and the record; dispatching and recording happen in one method |
| Deterministic speed | bounded work per order (O(log D) search for room, O(1) distance), timed on the 1M file |
| Deterministic memory | no allocation per order beyond the owned names, peak RSS on the 1M file |
| Types without the usual trade-off | readable, fast and not verbose at the same time; see section 2.1 |
| Zero-copy input | borrowed JSON strings; names are copied once, into the owned names an `Order` holds (section 12) |
| Auditability | the `orders` table, write-only per run: replaying it in `rowid` order rebuilds and checks capacity use (section 11) |

## 2. Principles

1. **Parse, don't validate.** Every check is a constructor or a stage that returns a more precise type or a rejection (`Order → Checked → Routed → Fitted → Priced → Quote`). Nothing downstream checks again.
2. **Make invalid states unrepresentable.** Enums instead of flag and `Option` combinations. Private fields with smart constructors.
3. **Functional core, edge at the boundary.** "Functional" means no IO, not no `mut`: a core function depends only on its arguments. The core owns the data's tables, kept as the files spell them, and looks names up itself by `NormalizedName`. JSON and numbers from input are handled at the edge, which also normalises input names. The rule for "same name" (spec 2.2) is shared, in `quote-utils`. **Shape at the edge, meaning in the core:** libraries parse everything that needs no judgement into typed values (serde for the input line and the JSON data files, `csv` for mapping.csv, clap for arguments): a date, an `Address` in its format, a `NonZero` divisor, the core's `Vehicle`. Checks that depend on the spec's order, on the data or on the order's date stay in the core, so the edge judges nothing.
4. **Everything dated comes from data.** Fuel boards, capacity boards, the merger date and the distance rule's start all come from files.
5. **One owner of state.** The record (dedupe) and the room used in each hub are the only mutable state, and both are owned by the service `Engine`.
6. **A type earns its place.** Add a type only when it removes a bug we can name or a check that would otherwise repeat; no new domain concept without need. A unit (`Grams`, `Dong`, `Km`, `Days`) is a plain newtype with a public field. A type that proves a step ran (`ChargeableGrams`, `RoundedTotal`, `Fitted`, `EffectiveOrderDate`) keeps its field private. A newtype is unpacked with `let` (`let Dong(reference) = ..;`), never `.0`, never in a parameter pattern, and a reference is unpacked through the reference (`let &Grams(g) = daily.at(day);`), never with `*x`.
7. **No relying on panics.** A failure in the data or the input is a value (`Result`), never a crash. A panic means a bug: lookups by id index their table directly, because an id exists only with its row. Enforced by `[workspace.lints.clippy]`: `unwrap_used`, `expect_used`, `panic`, `unreachable`, `todo`, `unimplemented` are `deny` (tests exempt via `clippy.toml`); `unsafe_code` is `forbid` in `[workspace.lints.rust]`. Divisors are `NonZero` types, so division cannot fail. Nothing saturates or wraps into a valid-looking value: a wrong number is worse than a stopped run. Where input or data can push a value past its type, the step checks it and names the outcome; elsewhere plain operators panic on overflow (`overflow-checks = true`). The clamps that remain (`saturating_sub` to 0 below the first block or the reference price, `min(cap_percent)`) are the spec's own floor and cap.
8. **Trust the spec's promises.** A promise the spec makes about the data (README 2.1) gets no check, no error variant and no test. The one exception: where the input itself names the thing, a miss gets a named error (`UnlistedHubError` for an origin capacity.json does not list). Where breaking a promise would still need an answer, the code takes a defined one and cites the promise: mapping rows are read first-row-wins, and the first capacity board is in force from the beginning of time. The loader still refuses data it cannot build, or data that states a rule the spec fixes differently (a truck burning petrol).
9. **Fix by refining the type, not by validating or handling.** When a bug, a repeated check or an error path shows up, the first question is which type would make it impossible. A repeated call around a refined type is a sign the steps are composed badly, not that the type is wrong (`check` works the parcel out once and raises it where each scheme's order puts it, section 5.3). A check or a handler is the fallback when no type can carry the fact.
10. **No duplicated proofs.** A check lives with the operation it protects. A load-time bound on prices (`Fees::bound`) was tried and dropped: it copied the price formula. Money arithmetic is `checked_*` where it runs.
11. **Readable over clever.** A repeated from/to step is written out, not hidden in a local closure or a small helper; a step over a list of names goes in `[..].map(..)`, destructured into names. A list of assertions is a table of cases with a label column printed in the assert message: relying on comments is a smell.
12. **Keep the hot path silent; explain by replay.** Per order, telemetry does no formatting, no allocation and no IO; the core's internals are explained after the fact by replaying the input into a debug build. Section 15.

Section 8 maps each principle to the types that uphold it, and lists the gaps.

### 2.1 Readable, fast and not verbose

- **No runtime cost.** Newtypes (`Province`, `Region`, `Ward`, `Grams`, `ChargeableGrams`, `RoundedTotal`), enums (`Lane`, `Address`, `Parcel`, `Hub`) and generics compile away. Types often make the code faster: dense integer ids instead of strings, small `Copy` values, and no repeated validation downstream.
- **Readable.** Types and functions are the spec's words: the stages are the spec's verbs (`check`, `route`, `fit`, `price`, `dispatch`), the data keeps the files' keys (`first_block_g`, `reference_price`, `effective_from`), and `price` reads like spec section 2.2, one line per step.
- **Not verbose.** Principle 6 keeps newtypes, accessors and wrappers in check. The input checks have no typestate struct per check: they are one function, `check`, whose order is pinned by a test.

## 3. Architecture

```
 line ─▶ Engine::handle: record.result(order_id)
           │
           ├─ id seen ─────────────────────────────────────────────▶ output::replay(first line)   duplicate: true
           │
           └─ new id: build::order, then evaluate
                ┌─────────── EDGE (quote-service) ────────────┐   ┌──────────── CORE (quote-core) ─────────────┐
                │ RawOrder<'a>  serde, borrowed               │   │ quote(fees, fuel, merger, distance_rule,    │
                │ build::order  names normalised, numbers as  │──▶│       capacity, geo, hubs, order)           │
                │               Fields; judges nothing        │   │   check     NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS │
                │ NumberTooLargeError: the line is refused    │   │   route     NO_ROUTE                         │
                └─────────────────────────────────────────────┘   │   fit       TOO_HEAVY                        │
                                                                  │   price     no reason                        │
                                                                  │   dispatch  takes room: the only write       │
                                                                  └──────────────────────┬──────────────────────┘
           ┌─────────────────────────────────────────────────────────────────────────────┘
           ▼
         Ok(Quote) or Err(QuoteError::Rejected(r)): output::line ─▶ record.record ─▶ print     duplicate: false
         Err(QuoteError::Unanswerable(e)): HandleError::Refused, nothing changed
```

All nine rejections come from the core, in spec order. The edge parses the line and turns every name into a `NormalizedName`, but looks nothing up and judges nothing: an invalid number is kept as a value (`Field::Invalid`), and each name is looked up by the core when its check comes. The edge only spells the reasons (`output.rs`). `dispatch` is the only stateful step, and it rejects nothing.

Crate layout: a Cargo workspace, dependencies in one direction, `quote-cli` → `quote-service` → `quote-core` → `quote-utils`, and `quote-utils` (pure helpers: the name rule) under both the service and the core. The core is its own crate so that "no IO" is enforced by its `Cargo.toml` (its only dependencies are `time`, which is pure, and `quote-utils`) and `pub` means public. `tests` (the stress generator) and `quote-wasm` stand apart. Lints, the release profile and dependency versions live once in the workspace `Cargo.toml`; `clippy.toml` and `rustfmt.toml` at the workspace root apply to all of them.

```
quote-engine/              (repo root: ../quote-engine)
  Cargo.toml       workspace: members, shared dependencies, lints, release profile
  run.sh           builds and runs the `quote-engine` binary: run.sh [data-dir] [--db file]
  scripts/         test_stress.sh (times the engine on stress inputs), build_pgo.sh (a profile-guided build)
  tests/           the `quote-stress` generator of stress inputs; not a default member
  quote-core/      the domain: no IO
    src/lib.rs       the story: re-exports the stages and chains them in `quote`; QuoteError, UnanswerableError;
                     shared vocabulary: Grams, Dong, Km, Days (units), Percent, Lane, Rejection, InputRejection
    calendar.rs      substrate, time: Days::after, OutOfCalendarError
    geo.rs           substrate, space: Province (with its Region), Region, Ward, Depot { old, new }, each Copy with a
                     private id; Address { Old, New }; Geo { provinces, regions, wards, roads }, each part answering by
                     name (query, an Option) or by a value it gave out
      table.rs       TableBuilder (insert, insert_or_first, finish) → Table (get by key, Index by id); the Id trait; private to geo
      build.rs       what the load does once: ProvinceRow, MappingRow, Road (as spelled), BuildGeoError, Geo::build, Dijkstra
    collections/     the core's own data structures; know nothing of the spec
      nonempty.rs    NonEmpty { first, rest }
      step_function.rs  StepFunction<K, V>: a value at every key, in force until the next; DuplicatedKeyError<K>
      segtree.rs     MaxTree: the first index from i with a value at least x, in O(log n)
    merger.rs        spec 2.4: MergerDate (a marker: scheme, pickup_period), AddressScheme { Old, New }
    fuel.rs          Vehicle, FuelPrices, FuelBoard, FuelSchedule (on, check: NO_PRICE_BOARD), EffectiveOrderDate (only check makes one), NoPriceBoardError
    fees.rs          fees.json, key for key: Fees, Lanes, LaneFees
    pricing.rs       spec 2.2: Field, Parcel + Dims + ChargeableGrams, Order, Checked, CheckError, stage check;
                     base_fee, surcharge, Price + RoundedTotal, Priced, MoneyOverflowError, stage price
    routing.rs       spec 2.5: DistanceRule, Routed, NoRouteError, stage route
    fit.rs           spec 2.3: Fitted, FitError, stage fit (TOO_HEAVY)
    hub.rs           spec 2.1, 2.3: Hub { Motorbike(Province), Truck(Region) }, CapacityBoard (+ builder), CapacitySchedule,
                     Hubs (room used), PickupSlot, PickupDate (only a hub makes one), UnlistedHubError, DuplicatedHubError
    dispatch.rs      spec 2.3: Quote, PromisedDate (only promise makes one), DispatchError, stage dispatch
  quote-utils/     pure helpers both layers use; no dependencies
    src/name.rs      spec 2.2, "same name": NormalizedName (owned; From<&str>, the only maker, normalises)
  quote-service/   everything around the core (serde, serde_json, csv, anyhow; rusqlite and tempfile behind `sqlite`)
    src/lib.rs       Engine<R: Record> { data, run }: dedupe → evaluate → record → print (spec 2.8); HandleError
    raw.rs           the edge: RawOrder<'a> (serde): the date, both Addresses in their format, each number as a Field
    build.rs         RawOrder → Order
    output.rs        the output line, built as a String (cannot fail): line, replay; the spelling of lanes and reasons
    text.rs          the date wire format: YYYY-MM-DD, parsed (also as serde `deserialize_with`) and printed
    load.rs          DataFiles (seven texts) → compile → DataFolder; load(dir) reads the folder and compiles it
    record.rs        the Record trait; MemoryRecord (a map, for wasm)
    orders.rs        Orders: SQLite (order_id UNIQUE, ask, result; rowid = arrival order), behind `sqlite`
    tests/           worked examples, duplicates, check order, mixed formats, stops
  quote-cli/       the binary `quote-engine`: args (clap derive), stdin/stdout loop
  quote-wasm/      the engine in the browser; build.sh → dist/quote-engine.html (cargo for wasm32, wasm-bindgen, bundle.py)
    src/lib.rs       QuoteEngine { engine: Engine<MemoryRecord> }: new(), handle(line); the challenge's data/ baked in
    page/            index.html + main.js: the order form, no framework
    e2e/             Playwright (Python, uv), on the file at file://: the worked examples and the form, in three browsers
```

## 4. Reference data, one part per concern

The data comes in three layers, each built on the ones before:

| Layer | What | Where |
| --- | --- | --- |
| substrate: never changes | depots, their names, the provinces they sit in before and after the merger, the wards of the mapping, roads; days | `geo`, `calendar` |
| data structures: know nothing of the spec | `NonEmpty`, `StepFunction`, `MaxTree` | `collections` |
| facts: what is true on a day | fees (the same every day), fuel prices by date, each hub's daily capacity by date | `fees`, `fuel::FuelSchedule`, `hub::CapacitySchedule` |

Two dated facts have no schedule: each changes once. The address scheme changes on the merger date (`merger::MergerDate`, a marker the stages split on), and the distance rule starts once (`routing::DistanceRule`, a layer over the lane that replaces its vehicle for orders dated from then on).

There is no bundle in the core: each stage takes the concrete values it reads. The shell keeps them together in `load::DataFolder`, and the `Engine` keeps the run's `Hubs` beside it.

```rust
pub struct DataFolder {                 // load.rs: what a run only reads
    pub fees: Fees,                     //   fees.json, key for key
    pub fuel: FuelSchedule,             //   fuel-prices.json: a StepFunction<Date, FuelPrices>
    pub merger: MergerDate,             //   mapping.csv's one effective_from
    pub distance_rule: DistanceRule,    //   roads.json's header: effective_from, motorbike_max_km, extra_day_km
    pub capacity: CapacitySchedule,     //   capacity.json: each hub a StepFunction<Date, Grams>
    pub geo: Geo,                       //   provinces.json, regions.json, mapping.csv's rows, roads.json's roads
}

pub struct Fees {                       // fees.rs: one field per key of fees.json
    pub first_block_g: Grams,
    pub extra_block_g: NonZeroU64,      //   it divides
    pub lanes: Lanes,                   //   one LaneFees per lane; get(Lane)
    pub reference_price: FuelPrices,    //   fuel.*.reference_price: the price above which the surcharge starts
    pub surcharge_percent_per_step: Percent,
    pub cap_percent: Percent,
}
pub struct LaneFees { pub first_block: Dong, pub per_extra_block: Dong, pub vehicle: Vehicle, pub transit_days: Days }

pub struct Depot { pub old: Province, pub new: Province }   // geo.rs: where a depot sits on each side of the merger
pub enum Hub { Motorbike(Province), Truck(Region) }         // hub.rs: capacity is a hub's daily kg; room is what is left
```

| Stage | Reads |
| --- | --- |
| `check(fuel, merger, geo, order)` | `FuelSchedule::check` (NO_PRICE_BOARD), the scheme on the order date, `Geo` |
| `route(fees, distance_rule, geo, checked)` | the lane's vehicle before the rule starts; the road distance from then |
| `fit(capacity, merger, routed)` | the capacity of the order day's hub |
| `price(fees, fuel, fitted)` | `Fees`; the fuel prices on the order date |
| `dispatch(hubs, capacity, merger, priced)` | the room left, period by period |

`check` makes the order's day an `EffectiveOrderDate` once, and it travels inside the order from stage to stage; each stage borrows the facts it reads and looks them up on that day, so no stage can be handed another day's value.

**Boards carry their date [decided].** A fuel board is `FuelBoard { effective_from, prices }` and a capacity board `CapacityBoard`, built by `CapacityBoard::builder(effective_from)`, as the spec's boards do. Each schedule `collect`s a `NonEmpty` of boards, in any order, into a `StepFunction`, and refuses two boards on one day (`DuplicatedKeyError<Date>`): neither may replace the other. A capacity board refuses a hub twice (`DuplicatedHubError`), so two spellings of one province on a board, which normalise to one, stop the load. The schedules share only the data structure: their rules are not generalised (no `Schedule<T>`).

**The first fuel board starts the calendar [decided].** An order dated before it is NO_PRICE_BOARD: `FuelSchedule::check(created_at) -> Result<EffectiveOrderDate, NoPriceBoardError>`, the only maker of an `EffectiveOrderDate`. Spec 2.1 promises the first capacity board is no later, so every schedule has a value on every order date, and `StepFunction::at` never misses.

**The merger is two provinces per depot [decided].** All the redrawn map says about a depot is the province it sits in on each side, so a `Depot` holds both (`old`, `new`, each a `Province` that carries its region). The merger is handled at stage level only: `check`, `fit` and `dispatch` match the `AddressScheme` and read `depot.old` or `depot.new` in the arm. Nothing below the stages knows the merger date. `Address { Old, New }`, the input format of one address, is a different fact: one order may mix formats from the merger on.

**The core owns the geography, names included [decided].** provinces.json, regions.json, the mapping's rows and the roads are facts, so `Geo::build` makes them one value that lives for the run, in four parts: `provinces`, `regions`, `wards`, `roads`. One row of provinces.json is both a province and the depot named after it. `geo.rs` holds what a run reads; `geo/build.rs` what the load does once.

**Data as spelled, normalised names only index it [decided].** `Geo::build` takes rows as the files spell them and keeps them that way; normalised names (spec 2.2) are only the keys of its indexes. A lookup takes a `NormalizedName`, which only `From<&str>` makes, by normalising, so a raw name cannot reach an index. Regions are keyed by their spelling: no input names one.

**Every value owns what it holds [decided].** `NormalizedName` owns its `String`, so `Address` and `Order` have no lifetime and borrow nothing from the edge. Measured on the 1M file, owning costs six small allocations per order, within run-to-run noise.

**Ids are minted only by the table they index [decided].** Each table is built by a `TableBuilder` and read as a `Table` (`geo/table.rs`): `insert` mints the id of the row it adds and refuses a key twice (provinces) or keeps the first row (`insert_or_first`: wards, regions). A finished table only answers, by key (`get`, can miss) or by id (`Index`, cannot miss). So an id cannot exist without its row. The `Id` trait and `Table` are private to `geo`, and ids never leave it: they are private fields of the values `Geo` hands out. Callers hold values and pass them back (`geo.roads.km(from, to)`, `geo.provinces.name(province)`). A lookup by name returns an `Option`, and the caller says what a miss means (UNKNOWN_PROVINCE, UNKNOWN_WARD, UNKNOWN_NEW_ADDRESS). Districts are not things here: before the merger only their presence is checked and LOCAL compares two names.

### Data promises: built in, or named where the input names the thing **[decided]**

| Promise (README 2.1) | How it is built in | If the data broke it |
| --- | --- | --- |
| a hub never gets smaller on a later day | `fit` bounds TOO_HEAVY by the capacity on the order day; the walk for room then always ends | a parcel could slip past the calendar's end: `OutOfCalendarError`, the line is refused |
| each capacity board is complete | taken at its word | an order meeting an unlisted hub: `UnlistedHubError` |
| orders only use hubs that are in the file | `fit` and the walk unpack `capacity.query(hub)` and turn a miss into `UnlistedHubError`, naming the hub | the line is refused, the hub named; never TOO_HEAVY |
| first capacity board no later than the first fuel board | the first capacity board is in force from the beginning of time | orders before it use its capacity |
| one new province per old province; one old province per new ward | mapping.csv is read first-row-wins | the first row's answer |
| one merger date | a second `effective_from` needs a third province per depot, which is code | load stops |
| no two roads join the same pair | the shortest path takes the shorter road | none |
| merges stay within a region | not relied on: a truck hub follows the depot's province on each side (`origin.old.region()`, then `origin.new.region()`). Spec 2.4's "Truck hubs do not change" is not specific enough to say which it means; no merge in the data crosses a region, so both readings agree | the truck hub moves with the province |

What load still refuses is what it cannot build: files that do not parse, unknown names, missing lanes, a fuel other than the spec's for a vehicle, a zero `extra_block_g` or `extra_day_km`, no boards, two boards on one day, a hub twice on one board, or roads that add up past `u32::MAX` km.

## 5. Addresses and the input checks

### 5.1 An address: names in, looked up when their check comes

```rust
pub enum Address {                                      // geo.rs; the format is decided by the edge (spec 2.4)
    Old { province: NormalizedName, district: NormalizedName, ward: Option<NormalizedName> },
    New { province: NormalizedName, ward: Option<NormalizedName> },
}
pub struct Order { pub created_at: Date, pub from: Address, pub to: Address, pub weight: Field, pub dims: [Field; 3] }

geo.provinces.query_depot(&name) -> Option<Depot>                       // UNKNOWN_PROVINCE on a miss
geo.wards.convert(depot, district, ward) -> Option<Ward>                // an old-format address's new ward; UNKNOWN_WARD
geo.wards.query(depot, ward) -> Option<(Depot, Ward)>                   // a new-format address; UNKNOWN_NEW_ADDRESS
```

An address is the input's names, normalised, and nothing else. A district that is absent, or empty once normalised, makes the address new-format; a ward empty once normalised is no ward. Each lookup returns an `Option`: what a miss means depends on the order date, so `check` decides.

| address | before the merger (`AddressScheme::Old`) | from the merger on (`AddressScheme::New`) |
| --- | --- | --- |
| any | province unknown: UNKNOWN_PROVINCE | province unknown: UNKNOWN_PROVINCE |
| old-format | its depot; LOCAL compares districts, the ward is not read | `wards.convert`, or UNKNOWN_WARD |
| new-format | MISSING_DISTRICT | `wards.query`: the depot its wards came from and the ward, or UNKNOWN_NEW_ADDRESS |

The depot (spec 2.5 rule 1): for an old-format address it is the province's; for a new-format one, the old province of the wards that became its ward. `wards.query` is asked with the depot named after the address's new province (every new province is among the old names), and answers with the real one.

### 5.2 Why one order never mixes schemes

The *input format* can be mixed from the merger on (spec 2.4). The *scheme* cannot: the order date picks it for both ends. Mixing would be wrong: Bình Dương (old) against Hồ Chí Minh (new) on 07-07 gives SAME_REGION and a truck instead of SAME_PROVINCE and a motorbike; a district against a ward has no answer; and conversion only goes old → new (Tân Phong and Tân Quy both become Tân Hưng).

### 5.3 The parcel, and the order of the checks

```rust
pub enum Field { Absent, Invalid, Positive(NonZeroU64) }   // a number of the input, as parsed (spec 2.7)
pub enum Parcel { WeightOnly(NonZeroU64), Measured { weight: NonZeroU64, dims: Dims } }   // a refined type
impl Parcel {
    pub fn new(weight: Field, dims: [Field; 3]) -> Result<Parcel, InputRejection>;          // BAD_WEIGHT, then BAD_DIMENSIONS
    pub fn chargeable(&self) -> Result<ChargeableGrams, WeightOverflowError>;               // max(weight, ceil(l*w*h / 5))
}
```

`check` runs the input checks in spec order (2.2 step 5, 2.4 rule 5), each looking at both ends before the next:

```rust
let day = fuel.check(created_at)?;                                      // NO_PRICE_BOARD
let from_depot = geo.provinces.query_depot(from.province()).ok_or(UnknownProvince)?;
let to_depot = geo.provinces.query_depot(to.province()).ok_or(UnknownProvince)?;
let chargeable = Parcel::new(weight, dims)                              // worked out here, raised where each scheme checks it
    .map_err(CheckError::Rejected)
    .and_then(|parcel| parcel.chargeable().map_err(CheckError::WeightOverflow));
match merger.scheme(&day) {
    AddressScheme::Old => match (&from, &to) {
        (Address::Old { .. }, Address::Old { .. }) => { /* .., chargeable? */ }   // after MISSING_DISTRICT
        _ => return Err(MissingDistrict.into()),
    },
    AddressScheme::New => { let chargeable = chargeable?; /* the wards, from first */ }   // before UNKNOWN_WARD / NEW_ADDRESS
}
// the lane, one tree for both schemes, on the provinces each arm gave
```

The spec puts the parcel between two checks that depend on the scheme: after the district before the merger, before the ward from it on. The parcel is pure, so it is worked out once and only the place of its `?` is part of the order. A volume weight past `u64::MAX` grams stops the line right where BAD_DIMENSIONS would be raised, so it never hides behind a reason.

### 5.4 Lifetimes

Core types have no lifetime parameters, except `PickupSlot<'a>`, which borrows a hub while room is found and not yet taken. Everything else they hold is owned: small `Copy` values and, in an `Order`, its normalised names. Tables and schedules are passed as `&Geo`, `&Fees`, `&FuelSchedule`, `&CapacitySchedule` arguments, not stored in values. Only the edge borrows: `RawOrder<'a>` points into the current input line and is gone before the core runs.

## 6. Core

**Each stage is a spec verb, and each output gets its own noun [decided 2026-12-02]:** `Order ─check→ Checked ─route→ Routed ─fit→ Fitted ─price→ Priced ─dispatch→ Quote`. Each module holds its stage's vocabulary and function; `lib.rs` chains them in `quote`. Each step consumes the previous step's output, so the types fix the order and nothing can be skipped or run twice.

| Stage | Module | From → to | Reads | Fails with |
| --- | --- | --- | --- | --- |
| `check` | `pricing` | `Order → Checked`: the order date, the lane, both depots, the chargeable weight | `FuelSchedule`, `MergerDate`, `Geo` | `CheckError`: `Rejected(InputRejection)`, or `WeightOverflow` |
| `route` | `routing` | `Checked → Routed`: the vehicle, extra days, the distance | `Fees`, `DistanceRule`, `Geo` | `NoRouteError` |
| `fit` | `fit` | `Routed → Fitted`: fits its hub on the order day | `CapacitySchedule`, `MergerDate` | `FitError`: `TooHeavy`, or `UnlistedHub` |
| `price` | `pricing` | `Fitted → Priced`: base fee, surcharge, total | `Fees`, `FuelSchedule` | `MoneyOverflowError` |
| `dispatch` | `dispatch` | `Priced → Quote`: pickup and promised days, room taken | `&mut Hubs`, `CapacitySchedule`, `MergerDate` | `DispatchError`: `UnlistedHub`, `OutOfCalendar` |

```rust
pub fn quote(fees, fuel, merger, distance_rule, capacity, geo, hubs: &mut Hubs, order: Order) -> Result<Quote, QuoteError> {
    let checked = check(fuel, merger, geo, order)?;              // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
    let routed = route(fees, distance_rule, geo, checked)?;      // NO_ROUTE
    let fitted = fit(capacity, merger, routed)?;                 // TOO_HEAVY
    let priced = price(fees, fuel, fitted)?;
    Ok(dispatch(hubs, capacity, merger, priced)?)
}

pub enum QuoteError { Rejected(Rejection), Unanswerable(UnanswerableError) }
pub enum UnanswerableError { OutOfCalendar(..), UnlistedHub(..), WeightOverflow(..), MoneyOverflow(..) }
```

**Errors [decided].** Every `Err` type ends in `…Error`; the suffix does not promise `Display`, which is added only where something shows the error. An error with several causes is named after the operation (`CheckError`, `FitError`, `DispatchError`, `QuoteError`, `BuildGeoError`); one with a single cause after the cause (`NoRouteError`, `UnlistedHubError`, `MoneyOverflowError`, `NoPriceBoardError`, `DuplicatedKeyError`). The variants keep rejections and unanswerable errors apart, so neither is taken for the other.

**The distance rule is a layer, not a mode [decided].** The lane always gives the base fee, transit and `lane`. Until the rule starts, the lane's vehicle stands; from `effective_from` on, the road distance between the two depots replaces only the vehicle, adds extra days and is printed (`distance: Option<Km>`, the spec's `distance_km` null). No stage branches on it after `route`.

**TOO_HEAVY before the price.** `fit` compares the parcel with the whole daily capacity of the order day's hub, not with what is left, so no dispatch can invalidate a fit: when days fill up the pickup slips, and nothing is re-fitted. Running it before `price` means a price is only worked out for a parcel that fits a hub, so a price past `u64` can only come from broken fees, and stops the line. TOO_HEAVY is still the last reason: `price` raises none.

**Money and weights are exact or say why not**, each raised where it arises:
1. An input number past `u64` (`NumberTooLargeError`, at the edge) or a volume weight past `u64` grams (`WeightOverflowError`, in `check`) refuses the line: no real parcel gets there.
2. `base_fee` and `surcharge` use `checked_*`; the percentage is split as `base / 100 × p + base % 100 × p / 100`, so it needs no wider type. `Price::new(base, surcharge)` checks the rounded total fits, so `total()` is plain arithmetic.
3. Transit and extra days are added to the pickup one after the other, each checked (`OutOfCalendarError`); `Geo::build` rejects roads that add up past `u32::MAX` km.

### Dispatch: find, promise, confirm **[decided 2026-12-01]**

`dispatch` is all or nothing: `Hubs::find` → `promise(pickup_slot.pickup(), ..)` → `pickup_slot.confirm()`.

```rust
pub struct PickupSlot<'a> { used: &'a mut Used, i: usize, g: u64, pickup: PickupDate }   // room found, not taken
impl PickupSlot<'_> {
    pub fn pickup(&self) -> &PickupDate;   // lent: an owned PickupDate comes only from confirm
    pub fn confirm(self) -> PickupDate;    // one tree update; cannot fail
}
```

- The walk goes period by period: `MergerDate::pickup_period(from)` gives the scheme and the day it ends; the hub is `Hub::of(vehicle, origin.old)` or `origin.new` in that arm; `Hubs::find(capacity, hub, chargeable, from, end)` searches that hub's days before `end`. A hub knows one hub and a day range, nothing of the merger. An order that slips past the merger takes room in its new hub (spec 2.4 rule 6).
- `find` takes nothing. It needs `&mut Hubs` because days enter a hub lazily, at full capacity.
- The `PickupSlot` borrows the hub mutably, so nothing changes it while the slot lives, and `confirm(self)` consumes it: one find confirms once. Every error path drops the slot: no undo code.
- Why: an earlier version used room as the search found it and the promise came after, so an `OutOfCalendarError` in the promise left room used with no quote. Fine for a CLI that exits; not for a caller that goes on (section 12, "WASM").

### Rejections are values, not errors

```rust
pub enum Rejection { Input(InputRejection), NoRoute, TooHeavy }   // lib.rs: all nine, in spec check order
pub enum InputRejection {                                          // the seven `check` raises
    NoPriceBoard, UnknownProvince, MissingDistrict, BadWeight, BadDimensions, UnknownWard, UnknownNewAddress,
}
```

Each stage's error holds only the reasons that stage can raise, and `quote` lifts each into `Rejection` by `From`, so no stage's type admits another's reason. A rejection is a business answer: it becomes an output line and the run goes on.

| Kind | Raised as | Leaves behind | CLI | page |
| --- | --- | --- | --- | --- |
| rejection (business answer) | `QuoteError::Rejected` | a rejected output line | prints it | shows it |
| bad reference data | `anyhow::Error`, with the file as context | no engine | exit 1 | build fails (data baked in) |
| unanswerable order, a line that breaks a spec 2.7 promise, a failed id lookup | `HandleError::Refused` | nothing changed | stops, exit 1 | shows it, takes the next line |
| failed record | `HandleError::Inconsistent` | the engine answers no more lines | stops, exit 1 | cannot happen (`MemoryRecord`) |

`HandleError` is the service's one typed error, because the front ends match it: they, not the service, decide what an error means. Every other error from the service out is only shown, never matched, so it is `anyhow::Error`, printed once with `{:#}` as a chain (`line 812: order-0042: …`). Errors are named by what happened, not by what to do about it.

## 7. Edge

The edge turns a line into an `Order`, looks nothing up and judges nothing.

| Step | Takes | Builds | Fails with |
| --- | --- | --- | --- |
| serde | the line | `RawOrder<'a>` | a malformed line is refused (input JSON is valid by spec) |
| `field` | a number field | `Field::{Absent, Invalid, Positive}` | `NumberTooLargeError`: a whole number past `u64`, kept until the order is evaluated |
| `address` | one `RawAddress` | an `Address`: names normalised, the format decided | never |
| `build::order` | `RawOrder` | `Order` | the kept `NumberTooLargeError` |

`field` is the only code that knows `1500` and `1500.0` are fine and `1.5`, `"1500"`, `true`, `0`, negatives and missing values are not. A bad number is an answer (BAD_WEIGHT, BAD_DIMENSIONS), not a broken line, so serde cannot parse straight into `NonZeroU64`. Accepted limitation: a fraction below `f64` precision (`1500.00000000000001`) reads as whole.

The service checks the `order_id` before any of this runs: a duplicate replays without its body being judged, so a number past `u64` stops nothing on a duplicate.

The pipeline short-circuits on the first failure: the spec prints only the first, later checks depend on earlier results, and dispatch is a side effect.

### Name normalisation **[decided]**

Every name lookup goes through one function (`quote_utils::name`), the spec's steps: trim and collapse spaces, ignore case, drop one leading prefix.

- NFC is not computed: the spec promises data names are NFC and input names differ from them only by prefix, case and spacing, and lowercasing a precomposed Vietnamese letter gives a precomposed letter
- a prefix counts only when `.`, a space, or `. ` follows it, which makes the list unambiguous (`Q` vs `Quận`, `X` vs `Xã`), so the first match wins; a prefix with nothing after it is the whole name
- every name becomes an owned `NormalizedName`: the edge's input names per order, `Geo::build`'s index keys once at load

## 8. How the two principles hold

### Parse, don't validate

| Where | Parser | Proves afterwards |
| --- | --- | --- |
| startup | `load::compile` | every file parses into typed parts; the spec's data promises are built in (section 4) |
| edge | serde → `RawOrder` | JSON shape |
| edge | `field` → `Field` | each number absent, invalid or a positive whole number within `u64` |
| edge | `address` → `Address` | each name a `NormalizedName`; the format decided |
| core | `FuelSchedule::check` → `EffectiveOrderDate` | a fuel board is in force, and so a capacity board |
| core | `Parcel::new` → `Parcel` | a positive weight, and all three dimensions or none |
| core | `check` → `Checked` | every input check passed for the order date: the lane and both depots worked out, the chargeable weight within `u64` grams |
| core | `route` → `Routed` | a route exists once the distance rule applies; the vehicle is chosen |
| core | `fit` → `Fitted` | the parcel fits its hub's capacity on the order date, so dispatch always finds room |
| core | `price` → `Priced` | the money is worked out and fits |
| state | `dispatch` → `Quote` | room was found, promised and taken |

### Invalid states unrepresentable

| Invalid state | Ruled out by |
| --- | --- |
| one or two dimensions | `Parcel::{WeightOnly, Measured}`, `Dims` needs all three |
| zero, negative or fractional weight | `Parcel` holds a `NonZeroU64` |
| an id without its row | ids are minted only by a `TableBuilder`, with the row they index |
| an order dated before the first fuel board | `EffectiveOrderDate` is made only by `FuelSchedule::check` |
| a depot passed where a province is meant | `Depot` and `Province` are distinct types; `depot.old` / `depot.new` the way across |
| a `Dong` passed as `Grams` | unit newtypes `Grams`, `Dong`, `Km`, `Days` |
| a raw weight priced as chargeable | `base_fee` takes `ChargeableGrams`, only from `Parcel::chargeable` |
| total disagreeing with its parts | derived: `Price::total()`; `promised` worked out once, by `dispatch::promise` |
| unrounded total printed | `RoundedTotal` only from `Price::total` |
| a price for a parcel no hub takes | `price` takes `Fitted`, only from `fit` |
| one order dispatched twice | no stage output is `Clone`; each stage consumes its input |
| room taken and the promise failing after | `PickupSlot`: find, promise, then confirm |
| an order day that disagrees with the day its facts were read for | one source: `EffectiveOrderDate` inside `Checked → Routed → Fitted → Priced` |
| a duplicate taking capacity | `handle` replays the recorded line without running the core |
| a half-filled answer | `Result<Quote, Rejection>` |

### Gaps

1. The order of the checks is code, in one function (`check`), not a type: both ends per check, `from` before `to` in the mapping group. Pinned by `tests/check_order.rs`.
2. Dispatch ends because `fit` bounds the parcel by the order day's capacity and capacity never shrinks (a spec promise, section 4).
3. Ids from two loaded data folders could be mixed. There is one per process, so ids are not branded.

## 9. Room left

```
hub(day)    = Hub::of(vehicle, origin.old) before the merger, Hub::of(vehicle, origin.new) from it on
TOO_HEAVY   if g > capacity(hub(order day), order day)                      fit(), pure
pickup      = first day d >= order day with room(hub(d), d) >= g             dispatch(), through Hubs::find
```

- **A max segment tree per hub** (`collections::MaxTree`) of grams left by day: "the first day ≥ d with g left" is O(log D). A linear scan is O(n²) on adversarial input (capacity close to parcel weight). **[decided]** Hand-rolled; tested against a naive scan, and `dispatch` against a day-by-day scan, with proptest.
- `Used { first, left }` starts on the first day a search reaches and fills days lazily with their full capacity: days nobody asked for cost nothing. An order dated before `first` grows it back, doubling, never before the hub's first board.
- The walk searches one merger period at a time; within a period the hub is fixed, so one tree search answers it. Across the merger the hub can change (Bình Dương → Hồ Chí Minh), and the search moves to the other tree.
- Termination: TOO_HEAVY rules out a parcel heavier than the order day's capacity, and capacity never shrinks, so the last period's search finds a day; the horizon is at most `order day + n` days. A day past year 9999 is `OutOfCalendarError`.

## 10. Service: dedupe, room and record together

Dedupe is a business rule (AC-08), but its record is IO, so it lives in the application layer, `quote-service`. `Engine` owns the run's state, the in-memory `Hubs` and the record, and keeps one invariant across them:

> Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a quote.

```
line → serde (order_id) → record.result(id)? ──hit──▶ replay(first line)  duplicate: true, nothing recorded
                                             └─miss─▶ build::order, then quote (check … price: pure; dispatch: takes room)
                                                      → output::line → record.record → print
```

- Dedupe runs after the JSON parse (it needs `order_id`) and before the body is judged: a duplicate replays its first line even if its body is now invalid or different, and takes no capacity.
- A replay cannot be recomputed (capacity has been used since), so the first line is recorded verbatim; `output::replay` flips `duplicate` to `true`.
- The core dispatches all or nothing, so an error leaves the hubs as they were. A failed record write leaves the run `Inconsistent` (`Run { Going { hubs, orders } | Inconsistent(first error) }`): the engine answers no more lines. That is exact for a quote (room taken, no record); for a rejection nothing was taken, but the engine stops all the same.

### Record **[decided]: SQLite** (`rusqlite`, bundled), in memory for wasm

| Option | Dedupe (point lookup + insert per order) | Analytics | Verdict |
| --- | --- | --- | --- |
| SQLite | B-tree on the key | SQL, any tool | **chosen** |
| DuckDB | columnar, slow single-row lookups | best OLAP | can query the SQLite file later |
| redb / fjall | fastest | no SQL | rejected |

```sql
CREATE TABLE orders (           -- rowid: arrival order (rows are never deleted)
    order_id TEXT NOT NULL UNIQUE,  -- the dedupe key
    ask      TEXT NOT NULL,         -- the order line, as received
    result   TEXT NOT NULL          -- the line printed first (quoted or rejected)
);
```

- **One row per order.** A repeat is not a new order: the service replays the recorded result and writes nothing. Nothing is ever updated.
- **No `seq` column.** Arrival order, which dispatch depends on, is the implicit `rowid`. `ORDER BY rowid` replays the run.
- **`ask` is kept [decided]**, for audit: it is always the first ask, the one the recorded result answers, so the pair never contradicts itself. A repeat with a different body still gets the first result (AC-08: the `order_id` is an idempotency key).
- **Options not taken [open]:** dropping `ask` (about 300 MB smaller); an `events` log of every message, repeats included. A `received_at` would come from an upstream envelope, never from SQLite's clock.
- **Shaped by lookups, not by the domain.** Columns exist only for what the service must look back up. Everything else stays JSON text, queried with SQLite's JSON functions (`SELECT result ->> '$.pickup_date', count(*) FROM orders GROUP BY 1`).
- One run, one record: a temp file by default (deleted at exit), `--db <file>` to keep it (must not exist), `Orders::in_memory()` for tests. `journal_mode=OFF`, `synchronous=OFF`, a transaction per 10,000 rows: a crashed run is rerun from line 1. Persistence is a bonus, so a run that stops on an error does not commit its last batch.

## 11. Persistence (beyond spec)

Persisted state is a **write-only artifact**. The engine never loads earlier runs, so output stays a pure function of the input.

The engine owns the room left (single writer; the in-memory segment trees are the authority). Audit, analytics and ops read the `orders` table (`--db` keeps it). A network ledger service on the hot path was rejected: one round trip per sequential dispatch (1M × about 100 µs = 100 s) breaks the 60 s budget.

| Tier | Dedupe | Room left | Persistence | Status |
| --- | --- | --- | --- | --- |
| A | SQLite `orders` | in memory | each order's first ask and result, in arrival order | built |
| B | fjall (LSM) | in memory, mirrored to fjall | keyspaces `events`, `dedupe`, `ledger`, `meta`; one batch per order | **[open]** spike |

Audit by replay: an independent reader rebuilds capacity use from `orders` in `rowid` order and checks Σ taken(hub, day) ≤ capacity, identical duplicate replays, and totals equal to pricing(input).

## 12. IO

- Read with `BufRead::read_line` into a reused `String`; write each answer into a reused `Vec<u8>`, then into a `BufWriter` on stdout, flushed at the end of the run. The output line is built with `format!`, keys in the spec's fixed order.
- Input is not memory-mapped: the spec asks for line-at-a-time processing, and the input may be a pipe.
- `run.sh [data-dir] [--db file]` builds the release binary and passes its arguments on.

### WASM

`quote-wasm` runs the same `Engine` in a page, one order per call: `QuoteEngine::handle(line) -> line`.

- **The loader splits** into `load::compile(&DataFiles)` (seven file texts → `DataFolder`, no IO) and `load(dir)`, which reads the folder. The CLI calls `load`; wasm compiles the files it bakes in.
- **The record is a trait**, `record::Record` (`result`, `record`, `finish`). Two impls: `orders::Orders` (SQLite) and `record::MemoryRecord` (a map from order_id to first result). `rusqlite` and `tempfile` sit behind the service's `sqlite` feature; `quote-cli` asks for it.
- **[decided] Memory, not SQLite, in wasm.** rusqlite builds for `wasm32-unknown-unknown` through `sqlite-wasm-rs`, but that compiles SQLite's C, and Apple clang has no wasm backend. Revisit if the page ever takes whole order files; then SQLite on OPFS in a Web Worker.
- **The engine says what happened, the front end decides what it means [decided].** The CLI stops at the first `HandleError`; the page shows a `Refused` line and takes the next. That is sound because a refused line leaves the engine as it was: `dispatch` is all or nothing (section 6).
- **Accepted limitation:** the page computes the next order id and shows totals through JS numbers, exact up to 2⁵³. It is a demo.

### Copies per line

| Step | Copy | Status |
| --- | --- | --- |
| kernel → read buffer | 1 | stays (only mmap avoids it, rejected above) |
| read buffer → `String` (`read_line`) | 1 | removable if profiling shows it matters (`fill_buf` + `memchr`) |
| JSON strings | none: `Cow<'a, str>` with `#[serde(borrow)]`, copies only if a string has escapes | zero-copy |
| numbers | a `serde_json::Value` per number field | small |
| name normalisation | one owned `String` per name: the `Order` owns its names | by choice |
| answer → output buffer, output → kernel | 1 each | required |

## 13. Performance and determinism

| Concern | Measure |
| --- | --- |
| Allocation in the hot path | the owned names per order, the record's rows, the output line |
| Hashing | `std` `HashMap`; no output depends on iteration order (every map is looked up by key; iteration only builds tables at load, where order changes at most which of two errors names a bad file) |
| Distances | precomputed matrix, O(1) per order |
| Dispatch | O(log D) per order (a segment tree per hub) |
| Overflow | never coerced: past `u64` is a named error where it arises; `overflow-checks = true` in release (section 6) |
| Panics | only on a bug: clippy lints deny `unwrap`, `expect`, `panic!`; `panic = "abort"` as a backstop |
| Unsafe | `unsafe_code = "forbid"` at the workspace root |
| Measurement | wall-clock time and peak RSS (`/usr/bin/time -l`) on the 1M file; `scripts/test_stress.sh` for the stress cases |

### Performance log

Changes that materially move time or memory. 1M load file, release build, input from a file, output to a file, median of 3 runs unless noted. Output byte-identical across all rows.

| Change | Wall | Peak RSS | Why |
| --- | --- | --- | --- |
| first cut: `HashMap<String, Outcome>` dedupe, `HashMap` ledger | 1.1 s | 358 MB | every id and full quote on the heap |
| SQLite record, in memory | 2.1 s | 473 MB | a lookup and an insert per order |
| SQLite record, temp file (**default**) | 2.6 s | 6.6 MB | pages live in the OS page cache, not the process |
| JSON-shaped schema, plus input lines | 2.6 s | 6.6 MB | less CPU, more bytes written; a wash |
| one `orders` table, repeats not stored | 2.5 s | 6.6 MB | 50K fewer inserts; within noise |
| no panics (lints, checked dates) | 2.5 s | 6.6 MB | within noise |
| dated facts in a `BTreeMap` (2026-11-26) | 2.9 s | 6.2 MB | +0.08 s against the build before; the core lost its last schedule `Result` |
| hub promises checked; no coerced values (2026-11-26) | 2.9–3.0 s | 6.3 MB | within noise |
| `Engine<R: Record>`, the loader split, clap (2026-12-01) | 3.0 s | 6.8 MB | within noise; +0.3 MB is clap's code |
| dispatch all or nothing: find → promise → take (2026-12-01) | 3.0 s | 6.7 MB | within noise; one more hash lookup per dispatch |
| names aligned with the spec: stages as verbs, `StepFunction` schedules, `MergerDate`, `DistanceRule`, `Fees` as fees.json, `FuelSchedule::check` (2026-12-03) | 3.3–3.5 s, single runs | — | each step byte-identical to the one before; no median taken |

Not material: `time::Date` instead of the hand-rolled calendar; the module regroup; owned names. Measurement trap: piping output into `cmp` added about 4 s; compare files afterwards.

### Parallelism in one process **[open: after measuring]**

Both pieces of state are write-heavy and order-dependent: every order does a dedupe lookup, every new id an insert, every quote takes room, and both must follow arrival order. A lock gives mutual exclusion, not ordering, so the state gets a single owner and only the pure work runs in parallel:

```
reader ──(seq, batch)──▶ worker pool ──(seq, Priced | Rejection)──▶ reorder buffer ──▶ service ──▶ writer
         assigns seq      check, route, fit, price (pure, & parts)    releases in seq order   dispatch (one owner)
```

`fit` reads only capacity, never what is used, so it can run in the pool. The reorder buffer keeps output byte-identical for any thread count. Expected gain: 3 to 5 times on 8 cores. Build only if profiling shows the pure stage dominates; it lives entirely in the service.

## 14. Scale answer (20M orders, several machines)

- **Parallel:** everything up to `price`. Pure, stateless workers.
- **Ordered:** dedupe (per `order_id`) and dispatch (per **capacity component**, in global arrival order). A capacity component is an old province joined with the province it merges into, for example {Bình Dương, Hồ Chí Minh}, plus one per truck region.
- **The service splits in two.** Stage 1 partitions by `order_id` and decides first-seen; stage 2 partitions by capacity component and dispatches. Replays join back to stage 2's outcome.
- **Why coordination remains:** capacity is non-monotonic (CALM theorem), so it cannot be coordination-free and exact.
- **Bottleneck:** the Hồ Chí Minh component. Stay exact with speculative prefix sums per hub-day, or relax to quotas per worker if the business accepts approximate first-fit.

## 15. Observability (beyond spec) **[decided: approach; open: not built]**

The hot path stays silent. About 3.4 µs per order means one formatted log line per order could add tens of percent.

**The core stays pure.** A quote depends only on the order, the data folder and the earlier orders of the run, and `Orders` keeps every first ask and result in arrival order: an input journal. To explain one order, feed the journal up to it into a debug build.

| Layer | What | Hot-path cost |
| --- | --- | --- |
| service, every order | counters by outcome, reason, lane and duplicate; histograms of latency and slip days | a few ns |
| service, sampled | one wide event per sampled order (about 1%, plus every refused line and every TOO_HEAVY), to stderr | about 0 when not sampled |
| end of a run | a metrics summary on stderr | off the hot path |
| one order's internals | replay into a debug build | zero in production |

Rules: stdout is the protocol; labels are bounded (`lane`, `reason`, never `order_id`); reading the clock at the edge is allowed, since no quote reads it; `tracing` in the core only if replay is not enough, and then only `trace!`/`debug!` compiled out of release.

**Gap: the journal is incomplete [open].** `Orders` records only first answers, and a run without `--db` deletes its record at exit. A `--journal file` option would append every raw line.

## 16. Build order (as it happened)

| Step | Build | Verified by |
| --- | --- | --- |
| 1 | dates, dated facts, data parts from data files | unit tests |
| 2 | pricing functions | spec 2.2 tables, worked-example numbers |
| 3 | lane, Dijkstra, the distance rule | 110 km route, NO_ROUTE |
| 4 | room per hub (naive scan) | 60 kg province; Bình Dương → Hồ Chí Minh slip |
| 5 | the stages end to end, from hand-built orders | worked examples, no JSON |
| 6 | thin edge: JSON, exact names, the mapping | worked examples end to end: 21/22 |
| 7 | real normaliser, number parsing, all reasons in order | 22/22, edge-case tables |
| 8 | service + SQLite record, IO loop, segment tree | 1M load under 60 s, determinism |
| 9 | names aligned with the spec (2026-12-03) | every step byte-identical on the 1M file |

## 17. Testing

**Policy [decided]: types first, tests for what types cannot rule out.** A test earns its place for arithmetic and spec numbers, algorithms (shortest path, the walk for room), parsing untrusted input, and the flow end to end. Not tested: spec 2.1 promises, what a type or a data dependency guarantees, one-line forwarding a lower test covers, and anything the worked examples already pin. A list of cases is a table with a label column, printed when an assertion fails; an assertion explains itself in its message, not in a comment.

**Test data is the challenge's, read in place [decided 2026-12-01].** The integration tests, the Playwright tests and the wasm build all read `coding-challenge-4/data` and `examples/worked-examples.json`: one copy.

**Plus one happy path [decided]**, as a tutorial: `quote_checks_prices_and_dispatches_order_0001` in `quote-core/src/lib.rs` builds a two-province world with the real fees and fuel board from public constructors, the way `load` and the edge do, then runs `quote`.

| Test | Covers |
| --- | --- |
| worked examples | every block of `examples/worked-examples.json`, diffed line by line |
| check order | `tests/check_order.rs`: one order per adjacent pair of reasons, each breaking two rules, expecting the first |
| mixed formats | AC-07: old and new addresses give the same quote; before the merger a new-format end is MISSING_DISTRICT; a blank district is no district |
| duplicates | a repeated id replays its first line, quoted or rejected, and takes no capacity |
| stops | a refused line changes nothing; a failed record leaves the engine inconsistent; an unlisted hub is refused and named |
| core units | chargeable weight, started blocks, surcharge steps and cap, half-up total, NO_PRICE_BOARD, shortest route, the mapping, a hub twice on a board, the calendar's end |
| room left | proptest: `MaxTree` equals a linear scan; `dispatch` picks up as a day-by-day scan would, across the merger |
| identity | the 1M load file before and after a change: byte-identical output |
| load | 1M file under 60 s |

## 18. Open questions

1. Tier B persistence: depends on the fjall spike.
2. `explain` mode (all problems to stderr): out of scope unless wanted.
3. `--threads N` pipeline: only if profiling shows the pure stage dominates.
4. Truck hubs across a merger that crosses regions: the spec is not specific enough (section 4). Revisit only if a data set does it.

## 19. Shapes tried and dropped

### Units and money **[decided]**

- Units are plain newtypes with a public field, no operators: `Grams(pub u64)`, `Dong(pub u64)`, `Km(pub u32)`, `Days(pub u32)`. `Percent` stays `u32` (a ratio). `Days` meets a date in one place, `Days::after(date) -> Result<Date, OutOfCalendarError>`. No `Add`/`Mul`, no `Deref`, no `uom` (integer storage truncates grams and centimetres; no currency).
- Types that prove a step ran convert one way with `From`: `ChargeableGrams` → `Grams`, `RoundedTotal` → `Dong`, `PickupDate`/`PromisedDate` → `Date`.
- The volumetric divisor 5, the fuel step 1,000 and the total step 1,000 are named constants: the spec fixes them and the files do not hold them.
- Dates are `time::Date` with `default-features = false`: no `std`, so no `now()` to call. `Date` ends at year 9999, so day arithmetic is checked (`OutOfCalendarError`). The core has no date text: `YYYY-MM-DD` lives in `quote_service::text`.
- **Three dates, three types.** `EffectiveOrderDate` (made by `FuelSchedule::check`), `PickupDate` (made by a hub when it finds room, handed over only by `PickupSlot::confirm`), `PromisedDate` (made only by `dispatch::promise`, from a pickup): none passes for another.

### Dropped

| Was | Now | Why |
| --- | --- | --- |
| `Request → Shipment → Priced → Fitted → Booking`, `process` | `Order → Checked → Routed → Fitted → Priced → Quote`, `quote` | the stages are the spec's verbs and the result is the spec's quote; readers stopped translating |
| `Leg { lane, from, km }`, `Leg::legacy` / `Leg::current` | the lane worked out in `check`, the distance in `route` | a type built and consumed in one place |
| `Depot { legacy, current }`, `Addressing { Legacy, Current }`, `AddressSchemeSchedule` | `Depot { old, new }`, `AddressScheme { Old, New }`, `MergerDate` | the spec's old/new; a one-time switch is a marker with a private date, not a schedule |
| `Schedule<T>` for fuel, capacity, addressing and routing; `Posted { NotYet, Board }` | `StepFunction` inside `FuelSchedule` and `CapacitySchedule`; boards carry `effective_from` | share the data structure, never the rules |
| `Routing { ByLane, ByRoad }`, `RoutingSchedule`, `Distance`, private `Route` | `DistanceRule` (has_started, vehicle, extra_days), `distance: Option<Km>` | the distance rule is a layer over the lane, not a mode |
| `Capacity { boards: periods, left }`, `CheckCapacity` / `TakeCapacity`, `CapacityOf` | `CapacitySchedule` (facts), `Hubs` (state), `Hub { Motorbike, Truck }` | capacity and room are separate concerns; a hub knows nothing of the merger |
| `Fees { blocks: Blocks, lanes, surcharge_from, surcharge: SurchargeRate }`, `Service` | `Fees` key for key with fees.json, `LaneFees` | the spec has no such groups; the file's words |
| `Fees::bound`, a load-time price bound | `checked_*` where the money is worked out | it copied the formula |
| `CalendarStartDate { admit }` | `FuelSchedule::check` | the spec says "dated before the first fuel board" |
| `chargeable(weight, dims)` replacing `Parcel`; a gate enum before the parcel | `Parcel` kept; the parcel worked out once, raised by `?` per scheme | `Parcel` is a refined type; the duplication was in the composition |
| `Depot` as its own row with a `geo` lookup for its new province | `Depot { old, new }` values | removes no bug, and `fit` and `dispatch` would need `&Geo` |
| `UniqueMap` for "a key twice is an error" | four hand-written inserts | skipped |
| local closures for from/to steps | written out, or `[..].map(..)` destructured | readable over clever |
| the `segtree` crate | `collections::segtree` | dependencies point inward; a module, not a crate |
| `Booking` as the core's name for the spec's quote | `Quote` | every reader had to translate |

### Known gaps

- serde rejects numbers beyond `f64` (`1e400`) as a malformed line, which refuses the line and stops the CLI.
