# Design: Merger Day quote engine

Status: implemented (build steps 1–8: the real normaliser, the segment tree, the service and store; all 22 worked examples pass). Sections 3 to 9 describe the code as it is; section 19 lists where it differs from earlier drafts. Decisions are marked **[decided]**, open points **[open]**.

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

**[decided]** Native first. WASM is a stretch goal. It stays possible because the core does no IO. Built 2026-12-01 as `quote-wasm`: the engine in a browser page with an order form, the data folder baked in, the record of orders in memory (section 12, "WASM").

**[decided]** A *run* is one invocation of `run.sh`: it starts from empty state and ends at EOF. State never carries over between runs. A restart is a new run, and recovery means replaying the input from line 1, which gives identical output.

**[decided]** Single process. All mutable state lives in one in-process component, the service `Engine` (section 10), created at the start of the run and dropped at the end.

### Beyond the spec

The spec asks for correct quotes, the listed tests, under 60 s for 1M orders, and a README. On top of that, this design sets out to show:

| Claim | How it is shown |
| --- | --- |
| Parse, don't validate | every check is a constructor that returns a more precise type (section 8) |
| Invalid states are unrepresentable | the type table in section 8; a wrong combination does not compile |
| Functional core | the core does no IO: every function completes from its arguments, without files, stdin, network or clock. Mutation inside the core is fine (`book(&mut impl TakeCapacity, ..)`). CI greps for `std::fs`, `std::io` and `std::time` |
| One owner of state | the service `Engine` owns the capacity and the store; booking and recording happen in one method |
| Deterministic speed | shown and explained, not tested: bounded work per order (O(log D) booking, O(1) distance), timed on the 1M file |
| Deterministic memory | shown and explained, not tested: preallocated budget, no allocation per order in steady state, peak RSS on the 1M file |
| Types without the usual trade-off | readable, fast and not verbose at the same time; see section 2.1 |
| Zero-copy input | borrowed JSON fields; names are copied once, into the owned names a `Request` holds (section 12) |
| Auditability | the `orders` table, write-only per run: replaying it in `rowid` order rebuilds and checks capacity use (section 11) |

## 2. Principles

1. **Parse, don't validate.** Every check is a constructor that returns a more precise type or a rejection (its stage's own: `InputRejection`, `NotPriced::NoRoute`, `NotBooked::TooHeavy`, folded into `Rejection` by `process`). Nothing downstream checks again.
2. **Make invalid states unrepresentable.** Enums instead of flag and `Option` combinations. Private fields with smart constructors.
3. **Functional core, edge at the boundary.** "Functional" means no IO, not no `mut`: a core function depends only on its arguments, so it needs no external component to complete. The core works on domain values (ids, grams, days) and owns the data's tables, kept as the files spell them; it looks names up itself, by `NormalizedName`, borrowing, never copying. JSON and numbers from input are handled at the edge, which also normalises input names. The rule for "same name" (spec 2.2) is shared, in `quote-utils`. **Shape at the edge, meaning in the core:** libraries parse everything that needs no judgement into typed values (serde for the input line and the JSON data files, `csv` for mapping.csv; clap for arguments is next): a date, an address's `Format`, a `NonZero` divisor, the core's `Vehicle`. Checks that depend on the spec's order, on the data or on the order's date stay in the core, so the edge still judges nothing.
4. **Everything dated comes from data.** Fuel boards, capacity boards, the merger date and the distance rule's start all come from files.
5. **One owner of state.** Dedupe (the store) and what capacity is left are the only mutable state, and both are owned by the service `Engine`.
6. **A type earns its place.** Add a type only when it removes a bug we can name or a check that would otherwise repeat. A unit (`Grams`, `Dong`, `Km`) is a plain newtype with a public field: it stops a `Dong` being passed as `Grams`, nothing more. A type that proves a step ran (`ChargeableGrams`, `RoundedTotal`, `Fitted`) keeps its field private. A value read inside a newtype is unpacked with `let` (`let Dong(reference) = rule.reference;`), never `.0`, and never in a parameter pattern. Otherwise a plain function or field is enough.
7. **No relying on panics.** A failure in the data or the input is a value (`Result`), never a crash. A panic means a bug: lookups by id index their table directly (`places[depot]`), because the loader builds every table over every id, so no input makes a miss, and an `Option` there would only stand for a `None` that cannot happen. Enforced crate-wide by `[lints.clippy]` in `Cargo.toml`: `unwrap_used`, `expect_used`, `panic`, `unreachable`, `todo`, `unimplemented` are `deny` (tests exempt via `clippy.toml`). Divisors are `NonZero` types, so division cannot fail. Nothing saturates or wraps into a valid-looking value: a wrong number is worse than a stopped run. Where input or data can push a value past its type, the step checks it and names the outcome; elsewhere plain operators panic on overflow (`overflow-checks = true`), so only a bug reaches one. The three clamps that remain (`saturating_sub` to 0 below the first block or the fuel reference, `min(cap)` on the percentage) are the spec's own floor and cap, exact by definition.
8. **Trust the spec's promises.** A promise the spec makes about the data (README 2.1: the mapping is a function both ways, boards are complete, room never shrinks, the first capacity board comes by the first fuel board) gets no check, no error variant and no test. Where breaking one would still need an answer, the code takes a defined one and its comment cites the promise: mapping rows are read first-row-wins, and the first capacity board is in force from the beginning of time. The project exists to show types removing errors, handlers and tests; checking what the spec already guarantees would add all three back. What the loader still refuses is data it cannot build, or data that states a rule the spec fixes differently (a truck burning petrol).
9. **Fix by refining the type, not by validating or handling.** When a bug, a repeated check or an error path shows up, the first question is which type would make it impossible, then change that type or the API until the code has nothing to check. Examples from the code: a stage's error holds only that stage's reasons (`InputRejection`, `NotPriced::NoRoute`, `NotBooked::TooHeavy`), so no match can meet another stage's reason; the order's day is admitted once and travels inside the order (`Request { day, order }`), and each stage looks up its own facts on it from borrowed schedules, so no caller can hand it another day's value; the output line is built as a `String`, so writing it has no `io::Result` and needs no UTF-8 check; divisors are parsed as `NonZero`, so a zero is refused at load and division cannot fail; `CalendarStartDate::new` cannot fail. A check or a handler is the fallback when no type can carry the fact.
10. **Keep the hot path silent; explain by replay.** Per order, telemetry does no formatting, no allocation and no IO: totals are aggregated cheaply at the edge, detail is sampled, and the core's internals are explained after the fact by replaying the input into a debug build, which the engine allows because it is deterministic. The core gets no telemetry of its own. Section 15 has the layers and their costs.

Section 8 maps each principle to the types that uphold it, and lists the gaps.

### 2.1 Readable, fast and not verbose

A common belief is that strong typing costs verbosity, and that fast code costs readability. This design claims that in Rust, with a careful domain model, neither trade-off is large:

- **No runtime cost.** Newtypes (`Province`, `Region`, `Ward`, `Grams`, `ChargeableGrams`, `RoundedTotal`), enums (`Lane`, `Address`, `Parcel`, `Distance`) and generics compile away. Types often make the code faster: dense integer ids instead of strings, small `Copy` values, and no repeated validation downstream.
- **Readable.** Types are spec words (`Lane`, `Address`, `Leg`, `Parcel`, `Shipment`, `Booking`), and `price` reads like spec section 2.2, one line per step.
- **Not verbose.** Verbosity is the real cost of this style: newtype constructors and accessors, trait bounds, wrapper structs. Principle 6 keeps it in check. For example, the input checks have no typestate struct per check; they are one function, `Shipment::new`, whose order is covered by tests.

How it is shown: side-by-side snippets in the README (one function with raw strings and `Option`s next to the typed version), the size of the core in lines, and the 1M timing.

## 3. Architecture

```
 line ─▶ Engine::handle: store.result(order_id)
           │
           ├─ id seen ───────────────────────────────────────────────▶ replay(first line)   duplicate: true
           │
           └─ new id: evaluate
                ┌────────── EDGE (quote-service/edge) ───────────┐   ┌────────────── CORE (quote-core) ───────────────┐
                │ RawOrder<'a>   serde, borrowed                  │   │ process(fees, fuel, addressing, routing,        │
                │ build::request every name normalised, every     │──▶│         geo, capacity, request)                 │
                │                number parsed; judges nothing    │   │   fuel_board     NO_PRICE_BOARD                 │
                │                NumberTooLargeError: the run stops│   │   Shipment::new  UNKNOWN_PROVINCE … UNKNOWN_NEW_ADDRESS │
                └─────────────────────────────────────────────────┘   │   price          NO_ROUTE                       │
                                                                      │   fit            TOO_HEAVY                      │
                                                                      │   book           takes room: the only write     │
                                                                      └────────────────────────┬───────────────────────┘
           ┌───────────────────────────────────────────────────────────────────────────────────┘
           ▼
         Ok(Booking) or Err(NotBooked::Rejected(r)): write the line ─▶ store.record      duplicate: false
         any other NotBooked: io::Error, the run stops
```

All nine rejections come from the core, in spec order. The edge parses the line and turns every name into a `NormalizedName`, but looks nothing up and judges nothing: an invalid number is kept as a value (`Field::Invalid`), and each name is looked up by the core when its check comes (`Shipment::new`, through `Geo`). The edge only spells the reasons (`output.rs`). `book` is the only stateful step, and it rejects nothing.

Crate layout: a Cargo workspace of five crates, dependencies in one direction, `quote-cli` → `quote-service` → `quote-core` → `segtree`, and `quote-utils` (pure helpers: the name rule) under both the service and the core. The core is its own crate so that "no IO" is enforced by its `Cargo.toml` (its only dependencies are `time`, which is pure, `segtree` and `quote-utils`) and `pub` means public: the service sees only the steps (`fuel_board`, `Shipment::new`, `price`, `fit`, `book`, `process`) and the types and constructors it needs. Lints, the release profile and dependency versions live once in the workspace `Cargo.toml`; `clippy.toml` and `rustfmt.toml` at the workspace root apply to all of them.

```
quote-engine/              (repo root: ../quote-engine)
  Cargo.toml       workspace: members, shared dependencies, lints, release profile
  run.sh           builds and runs the `quote-engine` binary
  scripts/         test_stress.sh (times the engine on stress inputs), build_pgo.sh (a profile-guided build)
  tests/           the `quote-stress` generator of stress inputs; not a default member, so `run.sh` skips it
  quote-core/      the domain. Ids, units, days and the data's tables, as the files spell them; no IO
    src/lib.rs     the entry point: re-exports the stages, chains them in process, NotBooked;
                   shared vocabulary: Grams, Dong, Km, Days (units), Percent, Vehicle, Rejection (all nine)
    calendar.rs    substrate, time: Days::after, next, OutOfCalendarError, OrderDate,
                   Schedule<T> (the effective periods of a dated fact), built by ScheduleBuilder (DayTwice)
    geo.rs         substrate, space, what a run reads: the values Province (with its Region), Region, Ward, Depot { legacy,
                   current }, each Copy with a private NonZero id; Addressing { Legacy, Current } (a side of the merger);
                   Address (one end of a request, its names normalised); UnknownProvince, UnknownWard,
                   UnknownNewAddress, UnknownRegion; Geo { provinces, regions, depots, wards, roads }: one part per kind of thing,
                   each answering by name (query) or by a value it gave out
      table.rs     TableBuilder (insert, finish only; OnTwice: Refuse or KeepFirst) → Table (get by key, Index by id);
                   the Id trait; private to geo
      build.rs     what the load does, once: ProvinceRow, MappingRow, Road (what Geo::build takes, as spelled),
                   GeoError, Geo::build (mints ids, applies the mapping), road_km + shortest_km (Dijkstra)
    leg.rs         one order's two ends reduced: Lane, Leg (lane, origin, road km); Leg::legacy, Leg::current
    rules.rs       facts (spec 2.2, 2.5): Fees { Blocks, Lanes (a Service per lane), FuelRules, SurchargeRule },
                   Fuel, Posted, FuelBoard, fuel_board (NO_PRICE_BOARD), DistanceRule, Routing
    pricing.rs     spec 2.2: Field, Parcel + Dims + ChargeableGrams, Request, Shipment (+ Shipment::new, the input checks),
                   Distance, Route + route (private), base_fee, surcharge, Price + RoundedTotal, Priced; stage price()
    capacity.rs    spec 2.1, 2.3: CapacityBoard (room per province and per region, as capacity.json; built by
                   CapacityBoardBuilder, TwiceOnBoard), CapacityOf,
                   Capacity { boards, left }: the boards and the merger merged into periods, and what this run has used
    dispatch.rs    spec 2.3: CheckCapacity, TakeCapacity, Fitted, Booking, PickupDate (new: crate-visible, for take),
                   PromisedDeliveryDate (made by PickupDate::promise);
                   stages fit() (TOO_HEAVY) and book()
  segtree/         MaxTree: "the first index from i with a value at least x" in O(log n)
  quote-utils/     pure helpers both layers use; no dependencies
    src/name.rs    spec 2.2, "same name": NormalizedName (owned; From<&str>, the only maker, normalises)
  quote-service/   everything around the core (rusqlite, serde, serde_json, csv, anyhow)
    src/lib.rs     Engine { data, capacity, store }: dedupe → evaluate → write → record (spec 2.8)
    store.rs       SQLite: orders (order_id UNIQUE, ask, result as JSON text; rowid = arrival order)
    load.rs        reads the data folder once into DataFolder; serde (JSON) and csv parse each file straight into typed shapes
    raw.rs         the edge: RawOrder<'a> (serde): the date, both Addresses in their Format, each number as a Field
    text.rs        the date wire format: parse (also as a serde `deserialize_with`) and print YYYY-MM-DD
    build.rs       RawOrder → Request
    output.rs      the output line, built as a String (cannot fail): line, replay (duplicate: true); the spelling of lanes and reasons
    tests/         worked examples, duplicates, check order, mixed formats
  quote-cli/       the binary `quote-engine`: args (clap derive), stdin/stdout loop, flush policy
    src/main.rs
  quote-wasm/      the engine in the browser; not a default member. build.sh → dist/quote-engine.html (cargo for wasm32,
                   wasm-bindgen, then bundle.py): one file, the wasm inlined as base64, opened from disk with no server
    src/lib.rs     QuoteEngine { engine: Engine<MemoryRecord> }: new(), handle(line); names() for suggestions;
                   the challenge's data/ baked in with include_str!
    page/          index.html + main.js: the order form, no framework; bundle.py splices them, the glue (a data: URL
                   behind an import map) and the wasm into the one file
    e2e/           Playwright (Python, uv), on the file at file://: the worked examples and the form, in Chromium, Firefox and WebKit
```

## 4. Reference data, one part per concern

The data comes in three layers, each built on the ones before:

| Layer | Space | Time |
| --- | --- | --- |
| substrate: never changes | depots, the place each sits in before and after the merger, and roads (`geo`) | days (`calendar`: `Date`, `Days`) |
| containers: group the substrate in time | | effective periods: `Schedule<T>`, a value from its day until the next |
| facts: live inside the containers | a service per lane (fees, vehicle, transit), room per province (motorbike) or region (truck) | fuel boards, the side of the merger, the routing rule, capacity boards, each for a period |

The data folder compiles into parts, each owned by the core module that uses it. There is no bundle in the core: each step takes the concrete values it reads. The shell keeps them together in `load::DataFolder` and builds the run's `Capacity` beside it.

```rust
pub struct Geo {                                  // geo.rs: built once by Geo::build from provinces.json, regions.json, mapping.csv, roads.json
    pub provinces: Provinces,                     //   Table<NormalizedName, ProvinceId, Named<Province>>: query(name), name(province)
    pub regions: Regions,                         //   Table<String, RegionId, Named<Region>>: by its spelling, no normalising
    pub depots: Depots,                           //   Vec<Depot> in the provinces' order: get(province), all()
    pub wards: Wards,                             //   new wards by (province, name), with their depot: query; old wards: convert
    pub roads: Roads,                             //   km(from, to): Dijkstra once per depot
}                                                 //   no dates: the merger's is Schedule<Addressing>'s
pub struct Province { id: ProvinceId, region: Region }   // Copy, 4 bytes; region(): never a province without one
pub struct Depot {                                // geo.rs: Copy; an old province, a road node, the invariant place across the merger
    pub legacy: Province,                         //   before the merger: its own row, so also its identity (63)
    pub current: Province,                        //   from it on: the 34 provinces of mapping.csv
}
pub enum Addressing { Legacy, Current }           // geo.rs: a side of the merger; province(depot) → where it sits on that side
pub struct Schedule<T> { first: T, later: BTreeMap<Date, T> }   // calendar.rs: a value from the beginning of time, then one per change;
                                                  //   new(first, later) cannot fail; on(day) → &T, starts, change_after, last_start
pub struct Fees { pub blocks: Blocks, pub lanes: Lanes, pub fuel: FuelRules, pub surcharge: SurchargeRule }   // fees.json, not dated
pub struct Lanes { pub local: Service, pub same_province: Service, pub same_region: Service, pub cross_region: Service }   // get(Lane)
pub struct Service {                              // one row of fees.json `lanes`, as the file has it
    pub first_block_fee: Dong, pub per_extra_block_fee: Dong,
    pub vehicle: Vehicle,                         //   before the distance rule starts
    pub transit_days: Days,                       //   the lane's own; the distance rule adds extra days on top
}
pub struct FuelRules { pub motorbike: FuelRule, pub truck: FuelRule }   // get(Vehicle)
pub struct FuelRule { pub fuel: Fuel, pub reference: Dong }            // what it burns; the price the surcharge starts above
pub enum Posted { NotYet, Board(FuelBoard) }      // rules.rs: NotYet before the first board: NO_PRICE_BOARD
pub enum Routing { ByLane, ByRoad(DistanceRule) } // rules.rs: by lane until roads.json effective_from
pub struct CapacityBoard {                        // capacity.rs: one capacity board, as capacity.json has it
    motorbike: HashMap<Province, Grams>,        //   one not on it is not in the file that day
    truck: HashMap<Region, Grams>,
}
pub struct Capacity {                             // capacity.rs: built at load with nothing used
    boards: Boards,                               //   Schedule<Period { addressing, board }>: one period per day either changes
    left: HashMap<CapacityOf, CapacityLeft>,      //   what is left per province or region, by day; only `take` writes it
}

pub struct DataFolder {                           // load.rs: what a run only reads
    pub fees: Fees,
    pub fuel: Schedule<Posted>,                   //   fuel-prices.json
    pub addressing: Schedule<Addressing>,         //   mapping.csv effective_from: Legacy first, Current from it
    pub routing: Schedule<Routing>,               //   roads.json effective_from: ByLane first, ByRoad(rule) from it
    pub geo: Geo,
}
```

| Step | Takes |
| --- | --- |
| `fuel_board(&fuel, day)` | `Schedule<Posted>` |
| `Shipment::new(day, &addressing, &geo, order)` | `AddressingSchedule`, read on the order day; `Geo` |
| `price(&fees, &fuel, &routing, shipment)` | `Fees`; `FuelSchedule` and `RoutingSchedule`, read on the shipment's day |
| `fit(&capacity, priced)` | `impl CheckCapacity`: the boards only |
| `book(&mut capacity, fitted)` | `impl TakeCapacity`: what is left |

`process` admits the day once; each stage borrows the schedules it reads and looks them up on the order's own day, so no stage can be handed another day's value.

Two data files split by use:
- `mapping.csv`: the date becomes `Schedule<Addressing>`; the rows, as the file spells them, go to `Geo::build`, which moves each depot to its new province (its `current` place) and numbers the new wards. A second `effective_from` stops the load: a second redraw needs a third place on `Depot`, which is code.
- `roads.json`: the date and the distance rule become `Schedule<Routing>` (by lane first, by road from the date), the roads, as the file spells them, `Geo::build`.

The routing rule, the fuel boards, the capacity boards and the side of the merger are all a `Schedule`, so the merger date and the distance rule's start (spec 3.2's "merger and roads dates") are looked up the same way, as spec 3.2 asks. Every schedule is a value in force from the beginning of time (`first`) and its dated changes (`later`, a `BTreeMap<Date, T>`): legacy addressing and by-lane routing have no date in the data, fuel starts as `Posted::NotYet` (NO_PRICE_BOARD), and capacity as an empty board (`CapacityBoard::empty()`: no room anywhere before the first board). So a schedule is never empty, sorted, and holds one change per day, all by its type: `on(day)` returns `&T`. A schedule is built like `Geo`'s tables, by an insert-only `ScheduleBuilder`: `insert(day, value)` refuses a second change on a day (`DayTwice`, so two boards on one day stop the load rather than one replacing the other), and `finish(first)` names what is in force before the earliest change, a state of its own that the data does not give: legacy addressing, by-lane routing, `Posted::NotYet`, an empty capacity board. An earlier cut had a second finish for capacity, `finish_from_earliest()`, which let the first board also cover the days before its date: a value the data never gave, for days it does not cover, and a coercion where the state has a model of its own. The check lives with the type it protects, not in the loader. Capacity boards are built the same way: `CapacityBoard::builder()` takes each province's and region's room once and refuses a second (`TwiceOnBoard`), so two spellings of one province on a board, which normalise to one, stop the load instead of one silently replacing the other. JSON object keys spelled exactly the same are merged by the parser before the core sees them. The rejected alternatives each kept a check in the core: a sorted `NonEmpty` (a `Result` for a same-day clash), a sorted `Vec` (a `None` for empty), an insertion-ordered map (`indexmap`: not sorted by date, so a sort and a hand-written search).

**A side of the merger is read against two days.** The order date picks the side, and with it the input checks, the places the lane compares, and so the price. Each pickup day picks the `Capacity` period, and with it the place, and so the province or region, the origin takes room from. So an order dated before the merger that slips past it is priced by its legacy places and picked up by its current ones (spec 2.4 rule 6). Both come from the one `Schedule<Addressing>`: `load.rs` builds it once, hands it to `DataFolder` and to `Capacity::new`, which copies each side into the periods from the day it starts. That the two agree is the loader's to keep: values the edge builds once and hands to the core are trusted as given; types guard only what the core derives.

**The merger is two places per depot [decided].** All a drawing of the map says about a depot is the province and region it sits in, so a depot holds both (`legacy`, `current`, each a `Province`, which carries its region), and `Addressing::province` reads one. Nothing in the core knows the merger date. An earlier cut named each drawing in code (`Edition { Legacy, Wards2025 }`, each owning a `Vec<Place>`, a `Scheme` trait per address form): a redraw broke every `match` on `Edition`, but the core carried a concept for one fact per depot, and the two address forms needed a trait and a generic `Leg::new<L>`.

**No hub type [decided].** The spec defines a motorbike hub as a province and a truck hub as a region (2.1), and capacity.json keys its two columns that way. `CapacityOf { Province(Province), Region(Region) }` names whose room an order takes: its origin's province (motorbike) or region (truck) in the period in force. The value is the same on both sides of the merger when the province is, so its capacity left runs straight across it.

**The core owns the geography, names included [decided].** provinces.json, regions.json, the mapping's rows and the roads are facts, so `Geo::build` makes them one value that lives for the run: one table per kind of thing (province, region, depot, new ward), each answering by key and by id, plus the mapping's conversions, and the names that lead to them. The edge only reads files and normalises input names (`edge/name.rs`); the core looks a name up when its check comes, borrowing the table and the input's `NormalizedName`, never copying. `geo.rs` holds what a run reads (ids, places, `Geo` and its lookups); `geo/build.rs` what the load does once (the rows, `GeoError`, `Geo::build`, Dijkstra), so the rows read as construction input at every use (`geo::build::ProvinceRow`).

**Data as spelled, normalised names only index it [decided].** `Geo::build` takes rows as the files spell them and keeps provinces, regions and new wards that way; normalised names (spec 2.2) are only the keys of its indexes. A lookup takes a `NormalizedName`, which only `From<&str>` makes, by normalising (`NormalizedName::from("Q.1")`), so a raw name cannot reach an index and input is always compared against the normalised form of a row, then resolves to the row itself. The indexes are keyed by `NormalizedName` too. It is a newtype with a private field: a trait the lookups took instead (`impl NormalizedName for String`) would let every raw `String` pass.

**Every value owns what it holds [decided].** `NormalizedName` owns its `String`, so `Address` and `Request` have no lifetime and borrow nothing from the edge. An earlier cut normalised input into six buffers the `Engine` owned (`Scratch`) and had `Request<'a>` borrow them: no allocation per order, but a core value then lived on edge memory. Measured on the 1M-order load file, owning costs six small allocations per order, within the run-to-run noise (2.94–3.24 s against 2.86–3.27 s; peak memory 6.3 MiB either way). Regions are keyed by their spelling: no input names one, and data to data is an exact match. An earlier cut had the loader normalise the data and hand over both forms (`Name { spelled, key }`).

**Ids are minted only by the table they index [decided].** Each of `Geo`'s tables is built by a `TableBuilder` and read as a `Table` (`geo/table.rs`). The builder only takes rows (`insert`, then `finish`): `insert` mints the id of the row it adds, under a key, and refuses a key twice (provinces) or keeps the first row (wards, regions: several old wards become one new ward); the finished table only answers, by key (`get`, the lookups that can miss) or by id (`Index`, cannot miss). Builders build, consumers consume: `Geo::build` runs in stages, each reading only tables an earlier stage finished (provinces and regions; the mapping; the depots; the roads), and nothing changes a finished table. So an id cannot exist without its row, a lookup by id cannot miss, and reading a table by another table's id does not compile. Rows carry their own id, so a lookup by name hands back a value, not an id to resolve: `wards.query` gives the end's `(Depot, Ward)` in one call. Composite keys take the input's names by value: `current()`, the last check, moves them into the key. The `Id` trait and `Table` are private to `geo`: nothing else, not even core tests, can mint an id; tests get ids from a small `Geo` they build. A table knows its name, so an insert past the id's width is `GeoError::TooMany("provinces")` by `?`. Ids never leave `geo`: they are private fields of the values `Geo` hands out (`Province`, `Region`, `Ward`; a `Depot` is identified by its legacy province). Callers hold values and pass them back: `geo.depots.get(province)`, `geo.roads.km(from, to)`, `geo.provinces.name(province)`; `Geo` reads the id inside. The values stay small and `Copy`, compare and hash cheaply for LOCAL and capacity, and mean the same in any copy of the data; a `&Province` instead would put a lifetime on every core value and make `Engine` (which owns both `Geo` and `Capacity`) self-referential. Ids are 1-based `NonZero`, so an `Option` of a value costs nothing. `Geo` is five parts, one per kind of thing (`provinces`, `regions`, `depots`, `wards`, `roads`), so a call says what it asks: `geo.provinces.query(name)`, `geo.wards.convert(depot, district, ward)`. An earlier cut handed out `ProvinceId`, `DepotId`, `RegionId` and `WardId` and a `Place { province, region }`: a caller looked a province up by name, converted its id to a `DepotId`, and came back for the `Depot`. `index_vec` and `typed-index-collections` were set aside: both make the id mintable from outside (a public `From<usize>` or constructor) and the `usize` → id conversion infallible, so a `u16` id would truncate or panic where `TooMany` names the overflow. Only lookups by name can miss, and those misses are the input's: UNKNOWN_PROVINCE, UNKNOWN_WARD, UNKNOWN_NEW_ADDRESS. One row of provinces.json is both a province and a depot (`geo.depots.get(province)`), so an old-format address's province is its depot. Districts are not things here: before the merger only their presence is checked and LOCAL compares two names, listed or not, so the old (district, ward) pairs are only the mapping's keys.

An earlier cut kept the tables in the edge (`Places`) and had the core see only ids: every lookup ran up front, even ones no check reads (the ward of a pre-merger order), `Request` had to carry every miss as a type, a provinces.json row travelled as `Named { depot, province }`, a new ward as `Ward { depot, id }` and again as `NewAddress { depot, ward }`, and `Capacity::new` checked a depot list the loader passed beside the one `Geo` held.

### Data promises: built in, or checked where no answer would be right **[decided]**

The spec lists promises the data keeps (README 2.1). Most are taken at their word: the engine is built so that each one either cannot be broken by construction or, if broken, still gives a defined answer. The exceptions are the two capacity promises: breaking either has no right answer (any reason would be a wrong one), so the load or the run stops instead. None can hang the run.

| Promise | How it is built in | If the data broke it |
| --- | --- | --- |
| room never gets smaller on a later day | `fit` bounds TOO_HEAVY by the room on the order day **and** the room in the last period (`ceiling`). From the last period on, room is constant, so `book` always finds an empty day | a parcel that fits only before a drop is TOO_HEAVY; never a hang |
| each capacity board is complete: every province and region, but the ones the merger retires from its date | `Capacity::new` checks it at every period boundary: a depot with room keeps it, by both vehicles, whatever province or region the merger moves it to. So `take` indexes the board | load stops (`NoCapacityError`), naming the day, the depot and the missing province or region |
| orders only use provinces and regions that are in the file | `fit` looks up the origin's room on the order day, the only lookup that can miss given the check above | the run stops (`NotBooked::NoCapacity`), naming the order, the province or region and the day; never TOO_HEAVY |
| first capacity board no later than the first fuel board | taken at its word: the first capacity board is in force from the beginning of time, so `CalendarStartDate` (the first fuel board's date, the start of the calendar for the whole run) needs nothing from capacity and cannot fail | orders before the first capacity board use its room |
| one new province per old province; one old province per new ward | `mapping.csv` is read as a function: the first row for each key wins | the first row's answer |
| one merger date | not a promise taken on trust: a second `effective_from` needs a third place per depot, which is code | load stops (`LoadError`) |
| no two roads join the same pair | nothing depends on it: the shortest path takes the shorter road | none |

What load still refuses is what it cannot build: files that do not parse, unknown names, missing lanes or fuels, a zero `extra_block_g` or `extra_day_km` (they become `NonZero` divisors), no boards, two boards on one day, a province or region twice on one board, or roads that add up past `u32::MAX` km.

## 5. Addresses, legs and shipments

The merger is data: a date and the second place of every depot. The core prices by it in exactly two places: `Shipment::new` picks the checks and the leg by the side of the merger on the order day, and `Capacity` picks the place by the side on each pickup day. Downstream of `Leg` nothing knows about it.

### 5.1 What applies on a day: each value on its own

```rust
pub fn fuel_board(fuel: &Schedule<Posted>, day: OrderDate) -> Result<FuelBoard, Rejection>;   // NO_PRICE_BOARD, the first check
impl<T> Schedule<T> { pub fn on(&self, day: Date) -> &T; }   // the latest change on or before `day`, else `first`
```

Reference data is borrowed so that each stage can look up what it needs itself: `Shipment::new` reads `AddressingSchedule` and `price` reads `FuelSchedule` and `RoutingSchedule`, each on the day the order carries. The edge hands over `Request { day, order }`; `process` admits the day (`OrderDate`) and passes the `Order` on without one, so the date has one source: `OrderDate → Shipment.day → Priced.day`. An earlier cut looked the three values up in `process` and passed them beside the shipment, which a caller running the stages one by one could take from the wrong day, and `Shipment::new` dropped a second copy of the day kept in `Request`.

An earlier cut bundled them: `Rulebook { fees, fuel, addressing, routing }` and `Terms { day, fuel, addressing, routing }`, the rules in force on one day. Each step read one or two of its four fields, and `Terms.day` was a second copy of `Request.day`, which a caller running the steps one by one could make disagree.

### 5.2 An address: names in, looked up when their check comes

```rust
pub struct Address { pub province: NormalizedName, pub format: Format }   // normalised by the edge, owned
pub enum Format {                                                          // spec 2.4, decided by serde at the edge
    Old { district: NormalizedName, ward: Option<NormalizedName> },        // a district, not absent and not empty
    New { ward: Option<NormalizedName> },
}
pub struct Request { pub day: Date, pub order: Order }                     // admitted by `process` into an `OrderDate`
pub struct Order { pub from: Address, pub to: Address, pub weight: Field, pub dims: [Field; 3] }

impl Geo {   // shown flat; each lives on its part
    // geo.provinces / geo.wards / geo.depots
    pub fn query(&self, name: &NormalizedName) -> Result<Province, UnknownProvince>;                                       // Provinces
    pub fn convert(&self, depot: Depot, district: NormalizedName, ward: Option<NormalizedName>) -> Result<Ward, UnknownWard>;   // Wards
    pub fn query(&self, province: Province, ward: Option<NormalizedName>) -> Result<(Depot, Ward), UnknownNewAddress>;     // Wards
    pub fn get(&self, province: Province) -> Depot;                                                                     // Depots
}
```

An address is the input's three names, normalised, and nothing else: each lookup takes only the names at its own level (a province name; a depot, district and ward; a province and ward). The district's presence is the input format (spec 2.4 rule 1), and absent and empty are both `None`. Nothing is looked up yet. Each lookup returns its own named miss, and each miss is a fact, not a rejection: what it means depends on the order date, so `Shipment::new` decides.

| lookup | before the merger (`Legacy`) | from the merger on (`Current`) |
| --- | --- | --- |
| `province`: `UnknownProvince` | UNKNOWN_PROVINCE | UNKNOWN_PROVINCE |
| with a district | `(depot, district)`: the ward is not read | `wards.convert`: `(depot, ward)`, or UNKNOWN_WARD |
| without a district | MISSING_DISTRICT | `wards.query`: the depot and the ward, or UNKNOWN_NEW_ADDRESS |

The depot (spec 2.5 rule 1): for an old-format address it is simply the province; for a new-format one it is the old province of the wards that became its ward, from the mapping row. Before the merger LOCAL compares the two districts' normalised names, so a district needs no id.

### 5.3 One leg, two constructors

```rust
pub struct Leg { lane: Lane, from: Depot, km: Option<Km> }   // room is taken by `from`'s province or region; km between the two depots

impl Leg {
    pub(crate) fn legacy(geo: &Geo, from: (Depot, &str), to: (Depot, &str)) -> Leg;               // compares depot.legacy, district names
    pub(crate) fn current(geo: &Geo, from: (Depot, Ward), to: (Depot, Ward)) -> Leg;           // compares depot.current, wards
    pub fn km(&self) -> Option<Km>;                                                                // used only once the distance rule starts
}
fn lane(from: Province, to: Province, same_locality: bool) -> Lane;   // private
```

The side of the merger is in the constructor's name, and each takes the one locality type it compares (a district name or a `Ward`), so `Leg::current(geo, (depot, district), ..)` does not compile, and neither does reading districts against current places. `lane` needs only "same locality or not", worked out from two values of one type. Distance is looked up when the leg is built (one table read), so `price` needs no `Geo`. `None` is not an error until the routing says roads apply (section 5.6).

An earlier cut made the address generic, `Address<L> { depot, locality: L }` with a `Locality` trait implemented by `DistrictId` (legacy place) and `WardId` (current place), and one `Leg::new<L>`. The generic tied the place to the locality kind, but the only caller already held both in one `match` arm, and it took a type, a trait and two aliases to say what two constructors say.

### 5.4 Why one order never mixes sides

The *input format* can be mixed (spec 2.4: "One order may mix the two formats"). The *side of the merger* cannot: the order date picks it for both ends (rules 1 and 3).

| Order date | `from` input | `to` input | Result |
| --- | --- | --- | --- |
| before merger | old | old | `Leg::legacy((depot, district), (depot, district))` |
| before merger | old or new | new | MISSING_DISTRICT (AC-06.3) |
| on/after merger | old | old | both converted → `Leg::current((depot, ward), (depot, ward))` |
| on/after merger | old | new | `from` converted → `Leg::current(..)` |
| on/after merger | new | new | `Leg::current(..)` |

Mixing sides would also be broken functionally:

- Province: Bình Dương (old) compared with Hồ Chí Minh (new) on 07-07 gives SAME_REGION and a truck, instead of SAME_PROVINCE and a motorbike (36,000 instead of 26,000). This breaks AC-07 rule 2.
- Locality: `District("1")` compared with `Ward("sài gòn")` has no answer.
- Conversion only works one way. Old → new is total for mapped addresses. New → old is lossy (Tân Hưng ← Tân Phong + Tân Quy), and the spec promises only one old *province* per new ward, not one district.

**Trade-off, accepted.** An earlier design tied the date to the side in the type (`Era<L>`, `Shipment<L>`, `AnyShipment`), so a side that did not match the date could not compile. That made the merger a permanent concept of every core type. Now `process` reads `addressing.on(day)` once and `Shipment::new` builds the leg through the matching constructor; downstream of `Leg` nothing knows about the merger. Picking the side from the date is still code, covered by the worked examples and AC-07.

### 5.5 Parcel and shipment

```rust
pub enum Field { Absent, Invalid, Positive(NonZeroU64) }   // a number of the input, as parsed (spec 2.7)
pub enum Parcel {
    WeightOnly(NonZeroU64),                            // grams, no dimensions sent
    Measured { weight: NonZeroU64, dims: Dims },       // Dims: all three, positive
}
impl Parcel {
    pub fn new(weight: Field, dims: [Field; 3]) -> Result<Parcel, Rejection>;          // BAD_WEIGHT, then BAD_DIMENSIONS
    pub fn chargeable(&self) -> Result<ChargeableGrams, WeightOverflowError>;        // max(weight, ceil(l*w*h / 5)); past u64 grams fails
}
pub struct ChargeableGrams(NonZeroU64);                // private: only `chargeable` makes one
impl From<ChargeableGrams> for Grams { .. }            // one way only

pub struct Shipment { day: OrderDate, leg: Leg, chargeable: ChargeableGrams }   // not Clone: `price` consumes it

impl Shipment {
    pub fn new(addressing: Addressing, geo: &Geo, request: Request) -> Result<Shipment, NotShippable>;
}
pub enum NotShippable { Rejected(Rejection), WeightOverflow(WeightOverflowError) }
```

`Shipment::new` is the input checks, in spec order (2.2 step 5, 2.4 rule 5), each looking at both ends before the next starts:

```rust
let Request { day, from, to, weight, dims } = request;
let (from, to) = ((geo.provinces.query(&from.province)?, from), (geo.provinces.query(&to.province)?, to));   // UNKNOWN_PROVINCE
let pending = match addressing {
    Addressing::Legacy => Pending::Legacy(Leg::legacy(geo, legacy(geo, from)?, legacy(geo, to)?)),   // MISSING_DISTRICT
    Addressing::Current => Pending::Current,
};
let chargeable = Parcel::new(weight, dims)?.chargeable().map_err(NotShippable::WeightOverflow)?;   // BAD_WEIGHT, BAD_DIMENSIONS
let leg = match pending {
    Pending::Legacy(leg) => leg,
    Pending::Current => Leg::current(geo, current(geo, from)?, current(geo, to)?),  // UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS, from first
};
```

`legacy` and `current` are the two columns of the table in 5.2; each takes the `Province` beside the address, so neither can run for an unknown province. `Pending` (private) records the side across the parcel check, since the spec puts the mapping checks after the input checks: the mapping is looked up only then, and never for a pre-merger order. A volume weight past `u64::MAX` grams stops the run right after BAD_DIMENSIONS, so it never hides behind a reason. Every field of `Parcel` is a checked type, so any `Parcel` that compiles is valid; the two cases are named variants, not `Option<Dims>`.

### 5.6 Routing: only the routing decides

```rust
// pricing.rs
pub enum Distance { ByLane, ByRoad(Km) } // what the price went by; `distance_km` in the output

struct Route { distance: Distance, vehicle: Vehicle, extra_days: Days }   // private, fields too

fn route(routing: Routing, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection>;  // NO_ROUTE
```

A public route type would let any code pick the vehicle by lane for an order dated after the distance rule starts, dropping the extra days. `Route` and `route` are private to `pricing.rs`: only `route` builds one, choosing by lane or by road from the `Routing` in force, and only `price` reads it, right away. The three values come from one branch, so they cannot disagree. `Distance` is the public, rule-free view: `ByLane` prints as `null`, so the `Option` exists only at the JSON boundary.

### 5.7 Lifetimes

Core types have **no lifetime parameters**. Everything they hold is owned: small `Copy` values (ids, numbers, `Depot`, `FuelBoard`, `DistanceRule`) and, in a `Request`, its normalised names. The distance matrix, schedules and fee tables are passed as `&Geo` / `&Schedule<_>` / `&Fees` / `&Capacity` arguments, not stored in values. `Capacity` is the one that owns copies of the side of the merger, one per period, made once at load.

Only the edge borrows: `RawOrder<'a>` points into the current input line, so strings are not copied. It lives for one loop iteration and is gone before the core runs: the `Request` the core receives owns its names.

## 6. Core

**Each module owns a stage**: its vocabulary (types, constructors, sub-step functions) and the one function from the previous stage's type to its own. **`lib.rs` is the entry point**: it re-exports the stages and chains them in `process`, so the story `Request → Shipment → Priced → Fitted → Booking` reads in one place. A stage that lives with its types can be tested alone, with inputs built by hand from private fields (`book`'s shrinking-room test builds its `Fitted` that way). Each step takes only the previous step's output, so the types fix the order; nothing can be skipped.

| Step | From | Produces | Depends on | Fails with |
| --- | --- | --- | --- | --- |
| `fuel_board` | `OrderDate` | `FuelBoard` | `Schedule<Posted>` | `Rejection` (NO_PRICE_BOARD) |
| `Shipment::new` | `Request` | `Shipment`: the order day, the leg, the chargeable weight | the side of the merger, `Geo` | `NotShippable`: `Rejected` (UNKNOWN_PROVINCE … UNKNOWN_NEW_ADDRESS), or the run stops: `WeightOverflowError` |
| `price` | `Shipment` | `Priced`: lane, route, vehicle, money, transit | `Fees`, the fuel board, the routing | `NotPriced`: `Rejected` (NO_ROUTE), or the run stops: `MoneyOverflowError` (a price past `u64::MAX`, whatever the parcel weighs) |
| `fit` | `Priced` | `Fitted`: fits its room, ready to send on the earliest day with room | `impl CheckCapacity` | `NotFitted`: `Rejected` (TOO_HEAVY), or the run stops: `NoCapacityError` (no capacity in the file) |
| `book` | `Fitted` | `Booking`: with its pickup and promised days | `impl TakeCapacity`, in arrival order | `OutOfCalendarError`: a machine error, the run stops |

```rust
pub fn price(fees: &Fees, fuel: FuelBoard, routing: Routing, s: Shipment) -> Result<Priced, NotPriced>;
pub fn fit(capacity: &impl CheckCapacity, priced: Priced) -> Result<Fitted, NotFitted>;
pub fn book(capacity: &mut impl TakeCapacity, fitted: Fitted) -> Result<Booking, OutOfCalendarError>;

/// The whole flow for one order, in one process.
pub fn process(
    fees: &Fees,
    fuel: &Schedule<Posted>,
    addressing: &Schedule<Addressing>,
    routing: &Schedule<Routing>,
    geo: &Geo,
    capacity: &mut (impl CheckCapacity + TakeCapacity),
    request: Request,
) -> Result<Booking, NotBooked> {
    let day = request.day;
    let board = fuel_board(fuel, day).map_err(NotBooked::Rejected)?;          // NO_PRICE_BOARD
    let shipment = Shipment::new(*addressing.on(day.into()), geo, request)?;  // UNKNOWN_PROVINCE … UNKNOWN_NEW_ADDRESS
    let priced = price(fees, board, *routing.on(day.into()), shipment)?;      // NO_ROUTE
    let fitted = fit(capacity, priced)?;                                       // TOO_HEAVY
    Ok(book(capacity, fitted)?)
}

/// Why no booking: a business answer (an output line) or a fatal error (the run stops).
pub enum NotBooked {
    Rejected(Rejection),
    OutOfCalendar(OutOfCalendarError),
    NoCapacity(NoCapacityError),
    WeightOverflow(WeightOverflowError),
    MoneyOverflow(MoneyOverflowError),
}   // From<NotShippable>, From<NotPriced>, From<NotFitted>, From<OutOfCalendarError>, so `?` lifts each
```

`process` returns one `Result` with one error enum rather than nested results. The cost: the type no longer keeps the two kinds apart, so the caller matches `NotBooked` with no wildcard arm. The service turns `Rejected` into an output line, and the other four into an `io::Error` (the run stops). `process` is for one process; across machines, call the steps: `fuel_board`, `Shipment::new`, `price` and `fit` anywhere (`fit` needs only `CheckCapacity`, so a copy of the boards answers it), `book` where what is left lives (`TakeCapacity`).

A `Fitted` never goes stale. TOO_HEAVY compares the parcel with the whole daily room of its province or region on the order day, not with what is left, so no booking can invalidate a fit. When days fill up, the pickup slips; nothing is re-fitted. That is what lets many machines price and fit in parallel and the bookings be partitioned by province or region (sections 13, 14): only `book` must follow arrival order.

Inside:

```rust
// pricing.rs: vocabulary and the stage `Shipment → Priced`
fn route(routing: Routing, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection>;   // NO_ROUTE; private
pub fn base_fee(service: &Service, blocks: &Blocks, g: ChargeableGrams) -> Result<Dong, MoneyOverflowError>;     // first + started extra blocks
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Result<Dong, MoneyOverflowError>; // floor
pub struct Priced { .. }               // opaque outside the core (fields pub(super)): only `price` builds it

pub fn price(fees: &Fees, fuel: FuelBoard, routing: Routing, s: Shipment) -> Result<Priced, NotPriced> {
    let Shipment { day, leg, chargeable } = s;
    let lane = leg.lane();
    let service = fees.lanes.get(lane);
    let Route { distance, vehicle, extra_days } = route(routing, &leg, service.vehicle).map_err(NotPriced::Rejected)?;
    let price = cost(fees, fuel, service, vehicle, chargeable).map_err(NotPriced::MoneyOverflow)?;
    Ok(Priced { lane, distance, vehicle, origin: leg.origin(), day, chargeable, price,
                transit: service.transit_days, extra_days })
}

// dispatch.rs: vocabulary and the stages `Priced → Fitted` and `Fitted → Booking`
pub trait CheckCapacity { fn ceiling(&self, vehicle: Vehicle, origin: Depot, day: OrderDate) -> Result<Grams, NoCapacityError>; }
pub trait TakeCapacity { fn take(&mut self, vehicle: Vehicle, origin: Depot, g: NonZeroU64, from: OrderDate) -> Result<PickupDate, OutOfCalendarError>; }
pub struct Fitted(Priced);             // opaque: the Priced it was made from, private; no methods, not Clone; only fit() makes one
/// `take` returns the pickup itself; `PickupDate::promise` (private to the core) makes the promised day.
pub fn book(capacity: &mut impl TakeCapacity, fitted: Fitted) -> Result<Booking, OutOfCalendarError>;
pub struct Booking {                   // plain data, Copy: what the output prints
    pub lane: Lane, pub chargeable: ChargeableGrams, pub price: Price, pub distance: Distance,
    pub pickup: PickupDate, pub promised: PromisedDeliveryDate,
}
```

The two traits split reading the boards from taking room: `fit` can run wherever a copy of the boards is, and `book` only where what is left lives. `Capacity` implements both.

Each step consumes its input whole, so one shipment books at most once: `Request → Shipment → Priced → Fitted → Booking` (`price` destructures the shipment, `fit` wraps the priced, `book` unwraps and destructures it), every field moved on or dropped on purpose. `Fitted` wraps `Priced` instead of copying its nine fields: the same value, now known to fit, with its field private so nothing can change the weight `book` takes room by. No getters on a type that guards a step: it is opaque (`Fitted`); a type that is only data has public fields (`Booking`). `Price` keeps private fields with read-only getters, because `Price::new` checks the rounded total fits. A second booking for the same order can only come from building a second shipment, which the service's `order_id` dedupe prevents.

Derived values are methods, so they cannot disagree with their parts: `Price::new(base, surcharge)` gives `total()` (half up to 1,000, a `RoundedTotal` only `Price::total` makes). `promised` is worked out once, in `book`, by `PickupDate::promise` from the fitted order's transit and extra days.

`Booking` has public fields on purpose. A hand-built `Booking` takes no capacity, so it cannot corrupt what is used; the guarantees sit on the inputs to booking (`Fitted`, `TakeCapacity`). `#[non_exhaustive]` was rejected: it says "more fields may come", not "only `book` makes this", and it does nothing inside the crate.

**Naming against the spec [decided 2026-12-02].** Each stage is a verb that names its module's function: `pricing::check` (input checks, 2.2 step 5, NO_PRICE_BOARD first), `routing::route` (2.5: vehicle, distance, NO_ROUTE), `fit::fit` (2.3: the order's hubs, TOO_HEAVY), `pricing::price` (2.2 steps 2 to 4), `dispatch::dispatch` (2.3: pickup, promise, room taken), and `quote` for the whole flow (1.2). Each stage's output gets its own noun: `Order → Checked → Routed → Fitted → Priced → Quote`. A stage error with several causes is named after the stage (`CheckError`, `FitError`, `QuoteError`); one with a single cause is named after the cause (`NoRouteError`, `MoneyOverflowError`, `OutOfCalendarError`). TOO_HEAVY is checked before the price, so a price is only worked out for a parcel that fits a hub: a parcel too heavy for any hub is TOO_HEAVY, never a price past `u64`. Each price step checks its own arithmetic, so a price past `u64` can only come from the data and stops the run; a load-time bound was tried and dropped, because it copied the formula and assumed it only grows, which a rule change would silently break. TOO_HEAVY is still the last reason an order can get. The core's `Quote` is the spec's quote, printed as `"status": "quoted"`. An earlier cut called it `Booking` so that no core type shared the spec's word; that made every reader translate, so it was dropped.

The service chains the edge and the core:

```rust
let DataFolder { fees, fuel, addressing, routing, geo, places } = data;
let request = build::request(places, names, raw).map_err(..)?;              // the run stops: a number past u64
match quote_core::process(fees, fuel, addressing, routing, geo, capacity, request) {
    Ok(booking) => Ok(Ok(booking)),
    Err(NotBooked::Rejected(r)) => Ok(Err(r)),                               // NO_PRICE_BOARD … TOO_HEAVY: an output line
    Err(NotBooked::OutOfCalendar(e)) => Err(io::Error::other(e)),            // the run stops
    Err(NotBooked::WeightOverflow(e)) => Err(io::Error::other(..)),          // the run stops
    Err(NotBooked::MoneyOverflow(e)) => Err(io::Error::other(..)),           // the run stops
    Err(NotBooked::NoCapacity(e)) => Err(io::Error::other(..)),              // the run stops: no answer would be right
}
```

Fuel and routing are looked up with the order date. TOO_HEAVY uses room on the order date and needs only `CheckCapacity`, so it is pure and has its own step, the last check. The pickup search uses room on later days and runs in `book`.

Weights and money are exact or say why not, and each is raised where it arises, so no machine error hides behind a business answer:

1. Input numbers and the chargeable weight are `u64`. A whole number past `u64::MAX` in the input (`NumberTooLargeError`, at the edge, before any check) or a volume weight past `u64::MAX` grams (`WeightOverflowError`, in `Shipment::new`, right after BAD_DIMENSIONS) stops the run: no real parcel gets there. An earlier cut kept every input exact (`Whole`: a `u128`, or `AboveU128`) and made a weight past `u64` grams `Chargeable::BeyondAnyHub`, TOO_HEAVY: correct, but a type and a variant for sizes no order has.
2. The money arithmetic runs before TOO_HEAVY, on a weight up to `u64::MAX` grams, so it is checked: a price past `u64::MAX` dong stops the run in `price` (`NotPriced::MoneyOverflow`), whatever the parcel weighs. Only broken fees get there, a bug for a developer to fix, so it is not hidden behind TOO_HEAVY.
3. `fit` checks the origin has capacity on the board (else fatal), then TOO_HEAVY (past the ceiling).

The rest cannot overflow by construction: `Price::new` checks the rounded total fits, so `total` is plain arithmetic; transit and the extra days for distance are added to the date one after the other, each checked (`OutOfCalendarError`); `Geo::build` rejects roads that add up past `u32::MAX` km (`GeoError::RoadsTooLong`), so no shortest route passes `Km`; `fit` makes sure a parcel is no heavier than a day's room, so `take` finds a day with at least `g` left and subtracts it.

Everything up to `Fitted` is pure. `book` rejects nothing: its only error is `OutOfCalendarError`, which stops the run rather than producing a rejected line.

### Booking: find, promise, take **[decided 2026-12-01]**

`book` is all or nothing: `Hubs::find` → `Slot::pickup().promise(..)` → `Slot::take()`.

```rust
pub struct Slot<'a> { used: &'a mut Used, i: usize, g: u64, pickup: PickupDate } // room found, not taken
impl Slot<'_> {
    pub fn pickup(&self) -> &PickupDate; // lent: an owned PickupDate comes only from take
    pub fn take(self) -> PickupDate;     // one tree update; cannot fail
}
```

- `find` does the whole search (TOO_HEAVY, `NoHub`, the walk, the pickup's date) and takes nothing. It still needs `&mut Hubs`: days enter a hub lazily, at full room, so no capacity is used.
- The `Slot` borrows the hub mutably, so nothing changes the hubs while it lives: day `i` still has `g` left and its index still names it (`reach` can move a hub's first day back, and it cannot run meanwhile). `take(self)` consumes it, so one find takes once. Every error path is a `?` that drops the slot: no undo code.
- Taking is not a second walk: the slot keeps the day's index, so `take` is the one `MaxTree::set` the old `take` made. The cost is one more hash lookup per booking: the search loop yields `(hub, i, pickup)` as plain data and the slot borrows the hub after it, because today's borrow checker refuses a borrow returned from inside a loop that borrows again on the next pass (Polonius accepts it).
- Why: the old `take` subtracted the room as the search found it, and `book` added the promise after, so an `OutOfCalendarError` in the promise left room used with no booking. That was fine for a CLI that exits, not for a caller that goes on (section 12, "WASM").

### Rejections are values, not errors

```rust
pub enum Rejection {                                       // lib.rs: all nine, in spec check order
    NoPriceBoard, Input(InputRejection), NoRoute, TooHeavy,
}
pub enum InputRejection {                                  // the six Shipment::new raises
    UnknownProvince, MissingDistrict, BadWeight, BadDimensions, UnknownWard, UnknownNewAddress,
}
```

Each stage's error holds only the reasons that stage can raise: `NotShippable::Rejected(InputRejection)`, `NotPriced::NoRoute`, `NotBooked::TooHeavy`. `process` wraps each into `Rejection`, one arm apiece, so no stage's type admits another stage's reason and no name is copied between enums.

`Rejection` sits in the `Err` slot of `Result` so that `?` short-circuits the chain, the same pattern as `std::sync::mpsc::TryRecvError::Empty`. It is a business answer, not a failure: it becomes a normal output line and the run continues. All nine live in the core, because every check runs there; the edge only spells them (`output.rs`).

Four kinds of "not ok" are kept apart, by what they leave behind; each front end decides what it means:

| Kind | Raised as | Leaves behind | CLI | page |
| --- | --- | --- | --- | --- |
| rejection (business answer) | `Rejection` | a rejected output line | prints it | shows it |
| bad reference data | `anyhow::Error`, with the file as context | no engine | exit 1 | build fails (data baked in) |
| unanswerable order (`NotProcessed::Unanswerable(UnanswerableError)`), a line that breaks a spec 2.7 promise, a failed id lookup | `HandleError::Refused` | nothing changed | stops, exit 1 | shows it, takes the next line |
| failed record after a booking | `HandleError::Inconsistent` | room taken that no record shows; the engine answers no more lines | stops, exit 1 | cannot happen (`MemoryRecord`) |

`NotProcessed` is `Rejected(Rejection) | Unanswerable(UnanswerableError)`: the type keeps the two kinds apart. A rejection is an answer; an unanswerable order has none that would be right, from a mechanical limit (out of calendar, weight or money past `u64`) or a broken assumption (no hub in capacity.json). `UnanswerableError` gathers the four, each keeping its own type and message, so the service passes it on with one arm. It was `FatalError` until 2026-12-01: the name said what the caller should do (stop), which stopped being true once `book` went all or nothing and the page went on after one. Errors are named by what happened, not by what to do about it.

`HandleError` is the service's one typed error, because the front ends match it: they, not the service, decide what an error means. The rest of the service's errors are `anyhow::Error`, shown and never matched.

The edge's serde types do the parsing that needs no judgement (`raw.rs`): the date, each address in its `Format` with its names normalised, each number as a `Field`. A number past `u64` is kept as an error until the order is evaluated, so a duplicate still replays.

The core's errors stay typed (`NotProcessed`, `GeoError`, the `…Error` structs), because the service matches them: a rejection is a line, an unanswerable order is `HandleError::Refused`. From the service out, one error is matched: `HandleError`, by the front ends (CLI, page), each deciding what `Refused` and `Inconsistent` mean. Every other error from there on (loading, the record, IO, the stress generator) is only shown, never matched, so it is `anyhow::Error`, and `HandleError` carries one: `?` plus `.context(..)`, printed once with `{:#}` as a chain (`line 812: order-0042: the price is past … dong`).

What an order gets is `Result<Booking, Rejection>`, with no enum of our own: a rejection is the `Err` value, like everywhere else in the pipeline. The writer prints it and the store records the printed line by `order_id`.

## 7. Edge

The edge turns a line into a `Request`, looks nothing up and judges nothing (`build.rs`): every number parsed into a `Field`, every name normalised into an owned `NormalizedName`. What a name means, which miss is a rejection, and in which order, is `Shipment::new`'s (section 5.5).

| Step | Takes | Builds | Fails with |
| --- | --- | --- | --- |
| serde | the line | `RawOrder<'a>` | a malformed line stops the run (input JSON is valid by spec) |
| `field` | a number field | `Field::{Absent, Invalid, Positive}` | `NumberTooLargeError`: a whole number past `u64`, the run stops |
| `address` | one `RawAddress` | an `Address`: three normalised names, absent and empty as `None` | never |

The spec fixes the order of the checks and prints only the first failure (README 2.2 step 5: "Run the checks in this order and return the first that fails"; 2.4 rule 5: "The mapping checks come after the input checks. Check `from` first, then `to`"). The order lives in one function, `Shipment::new`: each check looks at both ends before the next starts, and the mapping checks wait for the parcel in `Pending`. `tests/check_order.rs` pins it: one order per adjacent pair of reasons, each breaking two rules, expecting the first.

An earlier cut ran the checks at the edge as a typestate (`dated → located → measured → resolved`, private states, so a swap was a compile error). It moved into the core so that the reasons, all nine, are made where the rules are, and the edge keeps only parsing and names.

`field` is the only code that knows `1500` and `1500.0` are fine and `1.5`, `"1500"`, `true`, `null`, `0`, negatives and missing values are not.

The service checks the `order_id` before any of this runs. A duplicate never reaches the edge, so `RawOrder` must never fail on the body: only `order_id` is needed to decide.

The pipeline short-circuits on the first failure. Collecting every error was rejected: later steps depend on earlier results, booking is a side effect, and the mapping group's priority is by address, not by reason, so a `min(Rejection)` gets it wrong.

### Name normalisation **[decided]**

Every name lookup goes through one function (`quote_utils::name`), the spec's steps: trim and collapse spaces, ignore case, drop one leading prefix. The core uses it to key its indexes at load, the edge to normalise input names.

- NFC is not computed: the spec promises data names are NFC and input names differ from them only by prefix, case and spacing, and lowercasing a precomposed Vietnamese letter gives a precomposed letter
- a prefix counts only when `.`, a space, or `. ` follows it, which makes the list unambiguous (`Q` vs `Quận`, `X` vs `Xã`), so the first match wins
- every name becomes an owned `NormalizedName`: the edge's input names per order, `Geo::build`'s index keys once at load

## 8. How the two principles hold

### Parse, don't validate

| Where | Parser | Proves afterwards |
| --- | --- | --- |
| startup | `load::load` | every file parses into typed parts; the spec's data promises are built in, not checked (section 4) |
| edge | serde → `RawOrder` | JSON shape |
| edge | `field` → `Field` | each number absent, invalid or a positive whole number within `u64` |
| edge | `address` → `Address` | each name a `NormalizedName` (spec 2.2) |
| core | `geo.provinces.query` → `Province` | the province is a provinces.json row; `geo.depots.get` reads the same row as a depot |
| core | `fuel_board` → `FuelBoard` | a fuel board exists, and so a capacity board |
| core | `Shipment::new` → `Shipment` | every input check passed for the order date: both ends on one side of the merger, lane and road ends worked out, the chargeable weight within `u64` grams |
| core | `Parcel::new` → `Parcel` variant | positive weight, three dims or none |
| core | `Leg::legacy` / `Leg::current` → `Leg` | both ends compared on one side of the merger |
| core | `route` → `Route` | a route exists |
| core | `price` → `Priced` | route and money are worked out |
| core | `fit` → `Fitted` | parcel fits its room on the order date, so booking always finds room |
| state | `book` → `Booking` | capacity was found and taken |

### Invalid states unrepresentable

| Invalid state | Ruled out by |
| --- | --- |
| one or two dimensions | `Parcel::{WeightOnly, Measured}`, `Dims` needs all three |
| zero, negative or fractional weight | `Parcel` holds a `NonZeroU64` |
| a ward looked up for an unknown province | the ward lookups start from a `Province`, which only `geo.provinces.query` gives for a name |
| an id without its row | ids are minted only by `Geo::build`, with the row they index |
| `from` and `to` on different sides of the merger | `Leg::legacy` takes two district pairs, `Leg::current` two ward pairs |
| districts compared against current places, wards against legacy ones | each constructor reads one side's place and takes that side's locality type |
| comparing a district with a ward | `Leg::legacy` takes district names, `Leg::current` `Ward`s; `lane` gets only "same or not" |
| an order day that disagrees with the day its rules were looked up for | one source: `Request.day → Shipment.day → Priced.day` |
| a depot passed where a province is meant | `Depot` and `Province` are distinct types; `geo.depots.get(province)` is the one way across, and `depot.legacy` / `depot.current` the way back |
| a `Dong` passed as `Grams` | unit newtypes `Grams`, `Dong`, `Km`, `Days` |
| a raw weight priced as chargeable | `base_fee` takes `ChargeableGrams`, only from `Parcel::chargeable` |
| total disagreeing with its parts | derived: `Price::total()`; `promised` worked out once, in `book` |
| `distance_km` null but routed by road | `Distance::{ByLane, ByRoad(Km)}` |
| `distance_km` set but vehicle from lane | `Route` is private to `pricing.rs`, built only by `route` |
| capacity lookups against a merger the boards were not checked against | `Capacity` owns its periods; `fit` and `book` take no addressing |
| a fit that depends on bookings | `CheckCapacity` reads only the boards; only `TakeCapacity` writes |
| unrounded total printed | `RoundedTotal` only from `Price::total` |
| booking a parcel that never fits | `book` takes `Fitted`, only from `fit`, which rejects TOO_HEAVY |
| one order booked twice | `Fitted` is not `Clone`; `book` consumes it, and `price` consumes the `Shipment` |
| booked but not recorded, or recorded but not booked | both happen inside `Engine::handle`, the only path |
| duplicate taking capacity | `handle` replays the stored result without running the work |
| half-filled answer | `Result<Booking, Rejection>` |
| stored outcome marked duplicate | `duplicate` is a write-time flag |

### Gaps

1. Some guarantees rest on a bound, not a type: booking ends because `fit` bounds the parcel by the room in the last period, which holds for any data (section 4). A province or region with no capacity on a board stops the load or the run, never TOO_HEAVY (section 4, data promises). Ids too wide for their type, a province without a region and a zero divisor stop the loader. A depot id indexes the road table directly: one from another data folder is a bug, and panics (gap 4).
2. The order of the checks is code, in one function (`Shipment::new`), not a type: both ends per check, `from` before `to` in the mapping group. Covered by `tests/check_order.rs`.
3. Values the edge builds once are trusted to agree: the same `Schedule<Addressing>` goes to `process` and to `Capacity::new`, and nothing in the types ties the two (section 4).
4. Ids from two loaded data folders could be mixed. There is one per process, so ids are not branded.

## 9. Capacity left

```
p           = periods.on(day)                                   // the period: side of the merger and board in force
of(day)     = motorbike ? Province(p.addressing.place(origin).province)   // whose room the origin depot takes on that day
            : Region(p.addressing.place(origin).region)
TOO_HEAVY   if g > room(of(order day), order day)               checked in fit(), pure
            or g > room in the last period
pickup      = first day d >= order day with left(of(d), d) >= g          in book(), through TakeCapacity::take
```

The origin is always a depot, for both input formats, so the pickup day's side of the merger turns it into its current province from the merger on. Truck room is the region of that province; the spec promises regions do not change, so it is the depot's legacy region too.

- **Max segment tree per province and per region** (`segtree::MaxTree`) of grams left by day. "First day ≥ d with left ≥ g" is O(log D). A linear scan is O(n²) on adversarial input (capacity close to parcel weight). **[decided]** Hand-rolled, its own crate, tested against a naive scan with proptest; `take` is tested against a day-by-day scan with proptest too, across the merger and with order days out of order.
- `CapacityLeft { first, by_day }` starts on the first day a search reaches, and fills days lazily with their full room from the boards: days nobody asked for cost nothing. An order dated before `first` grows it back, doubling, so moves back are rare.
- `take` searches span by span, from one change of the boards or the merger to the next (`Boards::change_after`). Within a span the origin's province or region and its daily room are constant, so one tree search answers it; across the merger the province can change (Bình Dương → Hồ Chí Minh), and the search moves to the other tree.
- Termination, for any data: TOO_HEAVY rules out `g > min(room(order day), room(last period))`, and from the last period every day has that period's room, so the last span grows its tree until a day with room comes. The spec's promise that room never decreases makes the second bound a no-op on real data. The horizon is at most `order day + n` days past the last period's start.

## 10. Service: dedupe, capacity and store together

Dedupe is a business rule (AC-08), but its store is IO, so it lives in the application layer, `quote-service`, between the edge and the core. `Engine` owns the run's state: the in-memory `Capacity` (core) and the `Store` (SQLite). They share one invariant:

> Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a booking.

```
line → serde (order_id) → store.result(id)? ──hit──▶ replay(first line)  duplicate: true, nothing stored
                                           └─miss─▶ evaluate: edge (parse, look up), then core::process
                                                    (checks, price, fit: pure; book: takes room) → write line → store.record
```

- Dedupe runs after the JSON parse (it needs `order_id`) and before the edge checks: a duplicate replays its first line even if its body is now invalid or different, and takes no capacity.
- Replay cannot be recomputed (capacity has been used since), so the first output line is stored verbatim; `output::replay` flips `duplicate` to `true`.
- What is left stays in memory in the core: its first-fit search probes days per order and is worth testing purely. Each booking's result lands in `orders`, so analytics sees all capacity use.
- The core books all or nothing, so an error leaves the hubs as they were and the caller decides what it means. Only a failed record, after its booking took room, breaks the invariant: then the `Engine` is `Inconsistent`, answers no more lines, and says so (`HandleError::Inconsistent`; section 12, "WASM").

### Store **[decided]: SQLite** (`rusqlite`, bundled)

| Option | Dedupe (point lookup + insert per order) | Analytics | Verdict |
| --- | --- | --- | --- |
| SQLite | B-tree on the key | SQL, any tool | **chosen** |
| DuckDB | columnar, slow single-row lookups | best OLAP | can query the SQLite file later (`sqlite` extension) |
| redb / fjall | fastest | no SQL | rejected |

```sql
CREATE TABLE orders (           -- rowid: arrival order (rows are never deleted)
    order_id TEXT NOT NULL UNIQUE,  -- the dedupe key
    ask      TEXT NOT NULL,         -- the order line, as received
    result   TEXT NOT NULL          -- the line printed first (quoted or rejected)
);
```

- **One row per order.** A repeat is not a new order: the service replays the stored result with `duplicate: true` and writes nothing. Nothing is ever updated. Repeats are not kept, because the spec needs only the first outcome and a replay is derived from it; an audit log of repeats can be added if ever needed.
- **No `seq` column.** Nothing looks it up; arrival order, which booking depends on, is the implicit `rowid` (assigned in insert order, never reused since rows are never deleted). `ORDER BY rowid` replays the run.
- **`ask` and `result` [decided]**: the request and the line it got. `result`, not `quote`, because rejected lines are stored too.
- **`ask` is kept [decided]**, for audit only: it is always the *first* ask, the one the stored result answers, so the pair never contradicts itself and every result can be explained. A repeat with a different body still gets the first result (AC-08: the `order_id` is an idempotency key, the first answer is final, rejections included), and that repeat is not stored.
- **Options not taken [open]:** dropping `ask` (about 300 MB smaller, results no longer explainable); an `events` log of every message, repeats included (`events(order_id, received_at, ask, result)`, rowid = sequence, `orders` as a projection of the first row per id), which would show ids reused with a different body; a stderr warning on such a mismatch. A `received_at` would come from an upstream message envelope, never from SQLite's clock: a local stamp breaks "nothing reads the system clock" and makes the store differ between runs of the same input.
- **Shaped by lookups, not by the domain.** Columns exist only for what the service must look back up: the key and the first result. Everything else stays JSON text, so the store does not change when the output line does. Queries use SQLite's JSON functions, e.g. `SELECT result ->> '$.pickup_date', count(*) FROM orders GROUP BY 1` (1M rows in about 1.5 s); add an expression index if one becomes hot.
- **Structural integrity only** (keys, NOT NULL, UNIQUE). Rules such as "quoted ⇔ no reason" are the application's promise and are not re-checked by the database.
- One run, one store: a temp file by default (deleted at exit), `--db <file>` to keep it (must not exist), `Store::in_memory()` for tests. `journal_mode=OFF`, `synchronous=OFF`, a transaction per 10,000 rows: a crashed run is rerun from line 1.
- Measurements: section 13, performance log.

## 11. Persistence (beyond spec)

Persisted state is a **write-only artifact**. Each run writes to a fresh `runs/<run_id>/`, and the engine never loads earlier runs, so output stays a pure function of the input.

The engine owns what capacity is left (single writer; the in-memory segment trees are the authority). Audit, analytics and ops read the `orders` table (`--db` keeps it), which is the integration contract. A network ledger service on the hot path was rejected: one round trip per sequential booking (1M × about 100 µs = 100 s) breaks the 60 s budget.

| Tier | Dedupe | Capacity left | Persistence | Memory | Status |
| --- | --- | --- | --- | --- | --- |
| A | SQLite `orders` | in memory | the `orders` table: each order's first ask and result, in arrival order (`rowid`) | O(n) dedupe | built |
| B | fjall (LSM: memtable, Bloom filters, block cache) | in memory, mirrored to fjall | keyspaces `events`, `dedupe`, `ledger`, `meta`; one atomic batch per order; group commit about every 10K | bounded | **[open]** spike: 1M ids, time and peak RSS |

`meta` holds the data folder hash, input hash and engine version. It holds no timestamp, because the engine does not read the clock.

Audit by replay: an independent reader rebuilds capacity use from `orders` in `rowid` order and checks Σ booked(province or region, day) ≤ capacity, identical duplicate replays, and totals equal to pricing(input).

## 12. IO

- Read with `BufReader::read_line` into a reused `String`. Write with `BufWriter` into a reused `Vec<u8>`, using `itoa` and a hand-written writer with fixed key order.
- Flush when the input buffer is empty, before a read that may block. Bulk runs get full-buffer throughput, and interactive callers get each quote at once.
- Input is not memory-mapped: the spec asks for line-at-a-time processing, and the input may be a pipe.

### WASM

`quote-wasm` runs the same `Engine` in a page, one order per call: `QuoteEngine::handle(line) -> line`. What changed in the service to allow it:

- **The loader splits** into `load::compile(&DataFiles)` (seven file texts → `DataFolder`, no IO) and `load(dir)`, which reads the folder and compiles it. The CLI calls `load`; wasm compiles the files it bakes in.
- **The record is a trait**, `record::Record` (`result`, `record`, `finish`), and `Engine<R: Record>` keeps the one invariant. Two impls: `orders::Orders` (SQLite) and `record::MemoryRecord` (a `HashMap` from order_id to first result; no ask, since a replay needs only the result). `rusqlite` and `tempfile` sit behind the service's `sqlite` feature; the workspace turns default features off and `quote-cli` asks for `sqlite`.

**[decided]** Memory, not SQLite, in wasm. rusqlite 0.43 does build for `wasm32-unknown-unknown` through `sqlite-wasm-rs`, but that compiles SQLite's C with `cc`, and Apple clang has no wasm backend: it leaves an empty archive, and the link fails (`undefined symbol: sqlite3_finalize`). A Homebrew LLVM would fix it, at the cost of a C toolchain on every machine that builds the page, for a record a form never fills. Revisit if the page ever takes whole order files and the heap (about 150–200 B per order) becomes the limit; then SQLite on OPFS in a Web Worker.

**Errors are values; the engine says what happened, the front end decides what it means [decided].** The CLI and the page run the same `Engine` and get the same `HandleError`s, and match them differently: the CLI stops at the first, the page shows a `Refused` line and takes the next. That is only sound if a refused line leaves the engine as it was. The first cut did not: `book` took room, then added the promise, so an `OutOfCalendarError` there left capacity used that no record showed. The core's comment ("the run stops on it, so … nothing anyone reads") assumed a caller that exits. Now `book` is all or nothing (section 6, "Booking: find, promise, take"), so every core error is `Refused`. The one failure left that leaves room taken with nothing recorded is a failed `record`, after its booking: `HandleError::Inconsistent`, and the engine (`Run { Going { hubs, orders } | Inconsistent(first error) }`, section 10) answers every later line with it. `quote-service` is the middle layer: it says which of the two an error is and keeps an inconsistent engine from answering; it does not decide to stop. Each front end matches both variants by name, so a third kind would make each decide again.

### Copies per line

Goal: no user-space copies of input bytes beyond the ones listed, and allocation only where ownership needs it. The sample inputs contain no JSON escapes (Vietnamese is raw UTF-8), so borrowed strings work for every line.

| Step | Copy | Status |
| --- | --- | --- |
| kernel → read buffer (`read`) | 1 | stays (only mmap avoids it, rejected above) |
| read buffer → `String` (`read_line`) | 1 | removable, see below |
| JSON strings | none: `Cow<'a, str>` with `#[serde(borrow)]`, copies only if a string has escapes | zero-copy |
| numbers | none: `&'a RawValue` | zero-copy |
| name normalisation | one owned `String` per name, six per order: the `Request` owns its names (section 4, "Every value owns what it holds") | by choice |
| `order_id` → dedupe arena | about 12 B | required: the id must outlive the reused buffer |
| quote → output buffer, output → kernel | 1 each | required: output bytes are produced |

**[decided]** Start with `read_line` into a reused `String`. That copy moves 231 MB in total for the 1M file, about 25 ms at memcpy speed, against an estimated 1 to 2 s run. Switch to parsing in place (`fill_buf` + `memchr`, with a small carry buffer for a line split across two fills) only if profiling shows the copy matters. The in-place version adds a split-line edge case and a final-line-without-newline case that both need tests.

## 13. Performance and determinism

| Concern | Measure |
| --- | --- |
| Allocation in the hot path | none in steady state, apart from dedupe growth past budget |
| Copies in the hot path | borrowed JSON fields, one owned copy per name; see "Copies per line" in section 12 |
| Hashing | fixed-seed hasher, never `RandomState` |
| Distances | precomputed matrix, O(1) per order |
| Dispatch | O(log D) per order (segment tree per province and region) |
| Overflow | never coerced: an input number or volume weight past `u64` stops the run (`NumberTooLargeError`, `WeightOverflowError`), `MoneyOverflowError` (fatal in `price`), load-time bounds for roads; plain operators elsewhere, `overflow-checks = true` in release (section 6) |
| Panics | only on a bug: clippy lints deny `unwrap`, `expect`, `panic!`; indexing by id is allowed, as every table covers every id (principle 7). `panic = "abort"` stays as a backstop. Date arithmetic is `checked`: a date past year 9999 is `OutOfCalendarError`, a `Result` that stops the run with that message (section 19) |
| Measurement | shown, not tested: wall-clock time and peak RSS (`/usr/bin/time -l`) for the 1M file, written up in the README |
| Unsafe | `#![forbid(unsafe_code)]` |

Estimate: 1M lines (about 250 MB of JSON) in 1 to 2 s single-threaded.

### Performance log

Changes that materially move time or memory. 1M load file, release build, `/usr/bin/time -l`, input from a file, output to a file, median of 3 runs. Output byte-identical across all rows.

| Change | Wall | Peak RSS | Why |
| --- | --- | --- | --- |
| first cut: `HashMap<String, Outcome>` dedupe, `HashMap` ledger | 1.1 s | 358 MB | every id and full `Quote` on the heap |
| SQLite store, in memory | 2.1 s | 473 MB | a lookup and an insert per order; rows and B-tree pages on the heap |
| SQLite store, temp file (**default**) | 2.6 s | 6.6 MB | pages live in the OS page cache, not the process; +0.5 s of file writes |
| JSON-shaped schema (4 columns), plus input lines | 2.6 s | 6.6 MB | less CPU (no per-field binding), more bytes written (database 363 → 568 MB); a wash |
| one `orders` table, repeats not stored | 2.5 s | 6.6 MB | 50K fewer inserts; database 555 MB; within noise |
| no panics (lints, `.get()`, saturating, a Julian-day `Day` since replaced by checked `Date`) | 2.5 s | 6.6 MB | within noise. A first version allocated a `String` per quote to avoid a slice index: +0.2 s CPU; reading the written bytes back with `.get(start..)` removed it |
| `Schedule` as `first` + `BTreeMap<Date, T>`, was a sorted `NonEmpty` + binary search (2026-11-26) | 2.9 s | 6.2 MB | +0.08 s against 2.80 s measured just before on the same machine (both medians of 3, two rounds after). About five lookups per order (fuel, routing, edition, then hub and room per booking day); `BTreeMap::range` costs a little more than a binary search over two or three entries. In exchange the core lost its last schedule `Result` |
| hub promises checked: complete boards at load (`Hubs::new`), a hub not in the file is fatal in `quote`; `book` indexes the board (2026-11-26) | 3.0 s | 6.3 MB | within noise: interleaved with the commit before it, 2.93 and 2.95 s against 3.02 and 2.93 s. The hot path does the same lookups; the check runs once at load (63 depots × 3 change days × 2 vehicles). The machine read slower than the rows above that day |
| no coerced values: exact input numbers, `BeyondAnyHub`, checked money (`MoneyOverflowError`), checked ledger sum, roads bounded at load (2026-11-26) | 2.9 s | 6.3 MB | within noise: 2.94 and 2.97 s against 2.93 s for the commit before, interleaved; output identical |
| no hub type: `Capacity` owns one `Period { edition, board }` per change day, boards keyed by province and by region, `quote` and `book` take no editions (2026-11-27) | 2.9 s | 6.3 MB | within noise: interleaved with 830de16, 3.13, 2.93 and 2.82 s against 3.21, 2.84 and 2.85 s. The hot path does the same lookups through one schedule instead of two; an edition copy per period (3 periods) is made once at load. Output byte-identical |
| `Engine<R: Record>` with a `Run { Going, Stopped }` state, the loader split (`compile`), clap for the CLI (2026-12-01) | 3.0 s | 6.8 MB | within noise: two interleaved rounds against c87fa2a, medians of 5: load 3.03 and 3.06 s against 3.08 and 3.05 s; random-ids:50 5.46 and 5.46 s against 5.39 and 5.50 s. The +0.3 MB is clap's code: the binary grew 386 KB, and on empty input RSS is 4.24 against 3.98 MB. Output byte-identical on both files |
| `book` all or nothing: `Hubs::find` → promise → `Slot::take`; `Engine` stops only on a failed record (2026-12-01) | 3.0 s | 6.7 MB | within noise: two interleaved rounds against the build before, medians of 5 at 1M: load 2.97 and 2.99 s against 3.01 and 2.98 s; fragment (the search-heavy case) 2.83 and 2.84 s against 2.91 and 2.84 s; random-ids:50 5.23 and 5.24 s against 5.21 and 5.22 s. One more hash lookup per booking, no second walk. Output byte-identical on all three files |

Not material (same within noise): `time::Date` instead of the hand-rolled calendar; the module regroup; saturating money.
Measurement trap: piping output into `cmp` added about 4 s of wall time; compare files afterwards instead.

### Parallelism in one process **[open: after measuring]**

Both pieces of state are **write-heavy and order-dependent**:

- Dedupe: every order does a lookup, and every new id (95% of the load file) does an insert.
- Capacity: every quoted order writes.
- Both must follow arrival order. The first copy of an id wins, and first-fit capacity goes to the earlier order. A lock gives mutual exclusion, not ordering: two workers racing on a lock can let the later order win, which changes the output.

So locks on shared state are the wrong tool. Instead, the state gets a single owner and only the pure work runs in parallel:

```
reader ──(seq, batch of ~4K lines)──▶ worker pool ──(seq, Priced | Reason)──▶ reorder buffer ──▶ service ──▶ writer
         assigns seq                   parse, edge, terms,                    releases batches    submit(id, || result)
                                       route, price, fits (pure, & parts)     in seq order        (one owner, no locks)
```

- The data parts are shared read-only (`Arc` or a scoped borrow). Workers take no locks at all; channels are the only synchronisation.
- Workers price duplicates speculatively, and the service ignores those results. That wastes about 5% of the work.
- The reorder buffer makes output byte-identical for any thread count. Channel capacity bounds the number of batches in flight, so memory stays bounded.
- Expected gain (Amdahl): the stateful part is about 100 ns per order (about 0.1 s per 1M) and the pure part dominates, so 8 cores give roughly 3 to 5 times, taking an estimated 1 to 2 s down to about 0.3 to 0.5 s.
- Cost: thread scheduling adds timing jitter, which works against deterministic speed. Threads, not processes: processes would need IPC and serialisation of every `Priced`.

Decision: build single-threaded first and profile. Add `--threads N` only if the pure stage dominates. It lives entirely in `service/`; the core does not change.

## 14. Scale answer (20M orders, several machines)

- **Parallel:** everything up to pricing. Pure, stateless workers.
- **Ordered:** dedupe (per `order_id`) and dispatch (per **capacity component**, in global arrival order). A capacity component is an old province joined with the province it merges into, for example {Bình Dương, Hồ Chí Minh}, plus one per truck region.
- **The service splits in two.** In one process it owns both, but across machines the partition keys differ: a duplicate may carry a different body and so a different province or region. Stage 1 partitions by `order_id` and decides first-seen. Stage 2 partitions by capacity component and books. Replays join back to stage 2's outcome.
- **State:** a partitioned log with a materialised view per partition. Ingestion assigns `seq`, which is itself state.
- **Why coordination remains:** capacity is non-monotonic (CALM theorem), so it cannot be coordination-free and exact.
- **Bottleneck:** the Hồ Chí Minh component. Stay exact with speculative prefix sums per province- or region-day (commit everything before the first overflow in parallel), or relax to capacity quotas per worker if the business accepts approximate first-fit.

## 15. Observability (beyond spec) **[decided: approach; open: not built]**

The hot path stays silent: per order, no formatting, no allocation, no syscall for telemetry. Totals are aggregated cheaply at the edge, detail is sampled, and anything about the core's internals is rebuilt afterwards by replay. The budget is tight: 1M orders take about 3.3 s, about 3.3 µs per order, so one formatted log line per order could add tens of percent or double the run.

**The core stays pure.** quote-core does no IO and gets no telemetry of its own in production. Two facts make that possible. A quote depends only on the order, the data folder and the earlier orders of the run, so the engine is deterministic. And `Orders` already keeps every first `ask` and its `result` in arrival order. Together those are an input journal, as in the LMAX architecture: to explain order #812,345, feed the journal up to it into a debug build and look inside. Production pays nothing for it.

| Layer | What | Hot-path cost |
| --- | --- | --- |
| service, every order | counters by outcome, `Rejection` variant, lane and duplicate; histograms of latency per line and of slip days (`pickup − created_at`); the `metrics` crate, timestamps from `quanta` | a few ns |
| service, sampled | one wide event per sampled order (about 1%, plus every fatal error and every TOO_HEAVY): the output line, latency, line number; through `tracing-appender::non_blocking` to **stderr** | about 0 when not sampled |
| end of a run, or `serve` | a metrics summary on stderr; in `serve`, a Prometheus `/metrics` endpoint or OTLP export | off the hot path |
| one order's internals | replay into a debug build, with `trace!` at stage boundaries in the core or a returned `WalkStats { days_scanned, hubs_visited }` from `book` | zero in production |
| hotspots | `perf` or continuous profiling (eBPF) on the 1M file | none in the code |

Rules:

- **stdout is the protocol.** Logs, events and summaries go to stderr, never stdout.
- **Bounded labels.** `lane` (4 values) and `reason` (9) are labels; `order_id` never is.
- **Reading the clock at the edge is allowed.** "Nothing reads the system clock" is about quotes: latency is measured in the service, and no quote reads it.
- **`tracing` costs, measured before trusting them.** A disabled callsite is a relaxed atomic load and a compare, about a nanosecond, and its arguments are not evaluated. `release_max_level_info` compiles `debug!` and `trace!` out of release builds entirely. An enabled event costs what the subscriber does: with `fmt` to stderr, about a microsecond or more, on the hot thread unless the writer is `non_blocking`. A span costs about 100 ns to enter and exit with the standard `Registry`. `#[instrument]` formats every argument with `Debug` unless given `skip_all`, which on `process` would mean `&Geo` and every schedule each call. None of this goes inside the hub walk's loop. Measure the 1M file with logging off, at `info` and at `debug`, and log the results in section 13.
- **`tracing` in the core only if replay is not enough.** The Rust norm is that libraries emit and applications subscribe (tokio, hyper, sqlx), and with no subscriber every macro does nothing. But the macros reach a global dispatcher that is not in the arguments, against "every function completes from its arguments alone". Prefer a returned value (`WalkStats`); if macros are added, only `trace!` and `debug!` at stage boundaries, compiled out of release.

**Gap: the journal is incomplete [open].** `Orders` records only first answers, not duplicate lines, and a run without `--db` deletes its record at exit. A `--journal file` option on the CLI would append every raw line, buffered, so any run can be replayed exactly. Build it when an investigation needs one.

## 16. Build order

Each step ends with green tests.

| Step | Build | Verified by |
| --- | --- | --- |
| 1 | dates, `Schedule`, data parts from data files (exact-string interning) | unit tests |
| 2 | pricing functions | spec 2.2 tables, worked-example numbers |
| 3 | `lane`, Dijkstra, `DistanceMatrix`, `Route` | 110 km route, NO_ROUTE |
| 4 | `Ledger` (naive scan, infallible `book`) and `hub_on` | 60 kg province; Bình Dương → Hồ Chí Minh slip (0016/0017) |
| 5 | `Terms`, `Leg`, `Shipment`, `fit`, `book`, `Booking` | worked examples as hand-built typed shipments, no JSON |
| 6 | thin edge: JSON with strict integers, identity names, mapping lookup | worked examples end to end: 21/22 |
| 7 | real normaliser, `RawValue` number parser, all reasons in order | 22/22, edge-case tables |
| 8 | service + SQLite store, IO loop, segment tree | 1M load under 60 s, determinism |

## 17. Testing

**Policy [decided]: types first, tests for what types cannot rule out.** The design is type-driven to keep the suite small. A test earns its place only for what the types and the flow cannot prevent: arithmetic and spec numbers, algorithms (shortest path, board lookup), parsing untrusted input, data that can still break a promise (`ceiling`, booking ends when room shrinks), and the flow end to end. Thin wrappers over a library are not tested (`calendar::next`, `Days::after` only call `time`).

**Test data is the challenge's, read in place [decided 2026-12-01].** The integration tests, the Playwright tests and the wasm build all read `coding-challenge-4/data` and `coding-challenge-4/examples/worked-examples.json`: one copy. The worked examples' answers hold only for that data, so a copy of either could drift from the other. Until 2026-12-01 both were vendored into `quote-service/tests/spec/` so the crate read nothing outside it, and the wasm crate vendored a third copy of the data; that bought self-containment the repo does not need, at the price of copies to keep identical.

**Plus one happy path [decided]**, as a tutorial for the next developer or agent: `process_prices_quotes_and_books_order_0001` in `quote-core/src/lib.rs`. It builds a two-province world with the real fees and fuel board and order-0001 from public constructors, the way `load` and the edge do, then runs `process`. One test, not one per stage: the stages are covered by it, by the arithmetic tests, and by the worked examples.

| Test | Covers |
| --- | --- |
| worked examples runner | every block of the challenge's `examples/worked-examples.json`, diffed line by line |
| AC-07 rule 1 | same pre-merger orders with the merger date moved far into the future: price fields identical |
| AC-07 rule 2 | old vs new address in two fresh runs: identical apart from `order_id` |
| a province fills up | 60 kg a day, three 25 kg orders |
| duplicate | repeated id with quoted and with rejected first outcomes; no capacity taken |
| non-direct route | Bình Phước ↔ Đồng Nai = 110 km, not 120 |
| number parsing | `1500`, `1500.0`, `1.5`, `"1500"`, `true`, `null`, `1e400`, negative, missing |
| check order | `quote-service/tests/check_order.rs`: one order per adjacent pair of reasons, each breaking two rules, expecting the first. It pins the order `Shipment::new` keeps: both addresses per check, `from` before `to` |
| capacity left | proptest: `MaxTree` equals a naive scan; `take` books every order on the day a day-by-day scan would, across the merger |
| determinism | run 1M twice: byte-identical output |
| load | 1M file under 60 s |
| thread count (if built) | 1 vs N threads: byte-identical output |


## 18. Open questions

1. Provinces with no mapping rows after the merger: identity old → new, checked against the post-merger capacity board?
2. Dedupe budget overflow: grow with a warning, or fail?
3. Tier B persistence: depends on the fjall spike.
5. WASM shell: stretch goal only.
6. `explain` mode (all problems to stderr): out of scope unless wanted.
7. `--threads N` pipeline: only if profiling shows the pure stage dominates.

## 19. Implementation notes (first cut)

What exists, all in the `quote-engine/` workspace at the repo root (section 3): `quote-core` (all of section 6), `quote-service` with a thin edge (exact-match names, strict numbers), the service (dedupe, booking, SQLite store; section 10) and `load.rs` (the core crate cannot reach `std::fs` through any dependency), and `quote-cli`. `../quote-engine/run.sh`, unit tests, and `cargo test -p quote-service --test worked_examples` (run in `quote-engine/`): 22/22. A block that needs future work is listed as pending in the test, which fails once it starts passing.

Measurements: section 13, performance log. What is left is a `segtree::MaxTree` per province and per region (section 9).

### Units and money **[decided]**

- Units are **plain newtypes with a public field**, no operators: `Grams(pub u64)`, `Dong(pub u64)`, `Km(pub u32)`, `Days(pub u32)` (`quote-core/src/lib.rs`). `Percent` stays `u32` (a ratio, not a unit).
  - `Days` is a whole-day span, not `time::Duration` (seconds plus nanoseconds, can be negative). It meets a date in one place, `Days::after(date) -> Result<Date, OutOfCalendarError>`.
  - The signature checks the unit: passing a `Dong` where `Grams` is expected does not compile. This reverses an earlier choice of type aliases, which are names, not checks.
  - The body mixes on purpose: it names the parameter and unpacks it with `let` (`let Grams(g) = g.into();`, `let Dong(reference) = rule.reference;`; never `.0`, never a pattern in the parameter list), works on the numbers, checked where input or data can push them past their type, and repacks the result. Mixing units is visible where it happens.
  - No `Add`/`Mul` impls, so no saturation hidden in an operator, no `units.rs`, no macro. A generic `Quantity<U>` over `std::num::Saturating` and `derive_more` were considered; the first destructures badly, the second panics on overflow (`overflow-checks = true`) and adds a dependency to the core.
  - `Deref` to the inner number was rejected: it is for smart pointers, and it hides the unpacking.
- `uom` was rejected: integer storage keeps SI base units, so grams and cm truncate (1,500 g stored as 1 kg, 30 cm as 0 m); `f64` storage breaks "integers only"; it has no currency; and l × w × h / 5 → grams needs a density, which no longer reads like the spec.
- Money is checked, visibly at the call sites in `pricing.rs` (`checked_add`, `checked_mul`, the percentage split as `base / 100 × p + base % 100 × p / 100` so it needs no wider type); an overflow is `MoneyOverflowError`, never a saturated amount.
- Types that prove a step ran keep their field private and convert **one way** with `From`: `ChargeableGrams` → `Grams` (only `Parcel::chargeable` makes one), `RoundedTotal` → `Dong` (only `Price::total` makes one, so an unrounded total cannot be printed). Also private: ids, `Fitted`, `Route`.
- The volumetric divisor `5`, the fuel step `1,000` and the total step `1,000` are named constants: the spec fixes them and the data files do not hold them.
- Dates are `time::Date` directly (4 bytes, `Copy`), built with `default-features = false`: no `std`, so no `now()` to call, and the spec's "nothing reads the system clock" holds by construction. Hand-rolled calendar math was dropped: the engine needs only parse, format, next and add, and a well-used crate is cheaper to trust than our own algorithm. `jiff` was rejected because its day arithmetic goes through spans; `time` gives Julian day numbers (`to_julian_day`), which the segment tree can use as indexes. Known leniency: `time` accepts `+2025-06-30`; harmless, since the spec promises real `YYYY-MM-DD` dates.
- **Out of calendar [decided].** `Date` ends at year 9999, so stepping a day (`calendar::next`) and adding a span (`Days::after`) are checked and return `Result<Date, OutOfCalendarError>`. An earlier `Day(i64)` wrapper saturated instead, so the core could not fail and the error appeared only when printing; it was dropped as a hand-rolled type that hid where things actually go wrong. `OutOfCalendarError` is not a rejection (the spec has no such reason, and no real order gets there): `book` returns it (the run stops on it, so a promise that fails after capacity is taken leaves nothing anyone reads), the service turns it into an `io::Error`, and the run stops with "date past the end of the calendar". `Option` is right at the source (`checked_add`, one way to fail); `Result` is right where it becomes an error the caller must see.
- **Three dates, three types [decided].** The spec reads one order against three days (README 2.3): the order date (`created_at`) picks the fuel board, the routing, the side of the merger and the TOO_HEAVY room; the pickup day is the first day from it on with room; the promised date is the pickup plus transit and extra days. Each is its own type, so none passes for another: `OrderDate` (public field: any parsed date is one) from the edge through `Fitted`; `PickupDate`, the return type of `TakeCapacity::take`, the one place the meaning changes; `PromisedDeliveryDate`, made only by `PickupDate::promise`. Each is the concrete return type of the step that finds it, so a step's signature says which day it gives. Both live in `dispatch`, next to `Booking`, which holds them. `take` is implemented in `capacity`, so `PickupDate` has one crate-visible constructor, `new`, named for that one caller; `PromisedDeliveryDate`'s stays private. The service only reads them. An earlier cut kept them in `lib.rs`, where the crate root's private fields reached every core module just the same, only less visibly, and put a date type among the units. The last two read as a `Date` (`From`), never the other way.
- No reference-data bundle in the core (section 4). Files follow the data layers and the spec's sections: `calendar.rs` (time), `geo.rs` (space: depots and their two places, addresses, roads), `rules.rs` (facts), `leg.rs`, `pricing.rs`, `capacity.rs`, `dispatch.rs`.
- **Modules own stages, `lib.rs` chains them [decided].** Each module holds a stage's vocabulary and its stage function: `pricing::price` (`Shipment → Priced`), `dispatch::fit` (`Priced → Fitted`), `dispatch::book` (`Fitted → Booking`), all free functions of the same shape, `stage(inputs, previous) -> Result<Next, Err>`. `lib.rs` re-exports them and chains them in `process`. An earlier cut put `price` in `lib.rs`; it moved back so each stage sits with the private fields it builds and unpacks, and can be tested alone.
- Core modules form a chain, each layer on the ones before: `lib.rs` (the story and shared vocabulary) ← `calendar`, `geo` (substrate) ← `leg`, `rules` ← `pricing` ← `capacity`, `dispatch`. Dated facts (`Posted`, `FuelBoard`, `Routing`, `DistanceRule`) live in `rules`; what pricing works on (`Request`, `Parcel`, `Shipment`, `Route`) lives in `pricing`; `geo` holds depots, their places, their names and the mapping's wards, `Address` and roads; `Leg` lives in `leg`, with the lane it is made of. `capacity` and `dispatch` refer to each other (`Capacity` implements dispatch's traits), the one pair that does.
- TOO_HEAVY is its own stage, `fit` → `Fitted`; `book` takes the `Fitted` and returns a `Booking`.
- The core has no date text. `YYYY-MM-DD` is a wire format, so parsing and printing live in `text` (used by the edge, the loader and the writer). The core only compares, steps (`next`) and adds `Days`. Core tests use `time::macros::date!`, which checks dates at compile time.

### Where the code differs from the draft

| Draft | Code | Why |
| --- | --- | --- |
| `Vehicle::fuel()` | `FuelRule.fuel`, from `fees.json` | the data file holds the fuel type per vehicle (principle 4) |
| `Routing::vehicle(lane, fees, rules)` | private `Route { distance, vehicle, extra_days }`, from one branch of `route` | callers cannot pass the wrong rules, and the three values cannot disagree |
| `DistrictId` from a table | none: LOCAL before the merger compares the two districts' normalised names | districts are not in the data; a global table would grow with the input, and a per-order id was only a stand-in for the name once the core could read names |
| TOO_HEAVY inside `price` | its own stage, `fit`, after `price` | `price` needs no capacity (section 6) |
| overflowed price kept in `Priced`, raised by `quote` only for a parcel that fits | `price` fails with `NotPriced::MoneyOverflow` | the spec says nothing of overflow; a machine error must not hide behind TOO_HEAVY, and one broken fees file gave two answers (section 6) |
| `Priced` private | `pub`, opaque (fields `pub(super)`), consumed whole by `fit` | `fit` wraps it whole (`Fitted(Priced)`), and `book` destructures it, so a new field must be used or dropped on purpose. `Shipment`, `Route`, `RoundedTotal`, `ChargeableGrams` stay fully private |
| `Era<L>`, `Shipment<L>`, `AnyShipment` | `Schedule<Addressing>`, `Leg::legacy` / `Leg::current`, `Shipment { day, leg, chargeable }` | the merger is data, not a core concept (section 5.4) |
| `Plan` → `Quote` (output record) | `Quote` (priced, ready) → `Booking` (with days) | two concerns: the order makes a quote, the capacity makes a booking (section 6) |
| `quote()` → `Quote`; `NotQuoted`; `OffBoardError` | `fit()` → `Fitted`; `NotFitted`; `NoCapacityError` | the stage prices nothing, it checks the parcel fits its room; and the spec's quote is our `Booking`, so no core type shares its name. A missing province or region has no capacity, not "off a board" |
| `Outcome::{Quoted, Rejected}` | `Result<Booking, Reason>` | the rejection is already the `Err` value everywhere else |
| `Fees { lanes: [LaneFee; 4], fuel: [FuelRule; 2] }` (order in a comment) | `Fees { blocks, lanes: Lanes, fuel: FuelRules, surcharge }`, `Lanes` holding one `Service { first_block_fee, per_extra_block_fee, vehicle, transit_days }` per lane | shaped like `fees.json`: one row per lane, named fields instead of array positions, looked up with an exhaustive `match`. An earlier cut split each row into two generic tables (`PerLane<Rate>`, `PerLane<Delivery>`) to keep money apart from delivery; the reader had to rebuild the table from three generic pieces, and only one four-arm `match` was shared |
| `Parcel { weight, dims: Option<Dims> }` | `Parcel::{WeightOnly, Measured}` | named cases instead of an `Option` |
| `PerProvince<T>`, `PerRegion<T>` (`PerId<K, T>` + an `Id` trait): one parallel column per fact | `Depot { legacy, current }`, each a `Province` (which carries its `Region`); `CapacityBoard { motorbike, truck }` keyed by `Province` and `Region`, read through `CapacityOf` | each depot holds where it sits, keyed by nothing; the board's column is picked by the `CapacityOf` variant |
| `Hub { Province, Region }`; `Hubs { boards, settled }` checked against editions and a depot list passed in, the editions passed again to `quote` and `book` | `Capacity { boards: Boards { periods: Schedule<Period { addressing, board }> }, left }`, behind `CheckCapacity` and `TakeCapacity` | the spec's hub is a province or a region, so `CapacityOf` names which; the merger the boards are checked against is the one every lookup uses (section 4) |
| the edge's checks in one function, kept in order by care; later an `edge/checks.rs` typestate (`dated → located → measured → resolved`) | `Shipment::new` in the core, the order pinned by `tests/check_order.rs` | the reasons are made where the rules are; the edge only parses and looks up (section 7) |
| type aliases for units | `Grams`, `Dong`, `Km` newtypes | signatures check the unit (above) |
| `RefData::load` in core | `load.rs` shell | keeps file IO out of the core |
| `Calendar { fuel, merger, roads, road_rules }`; `Geo { provinces, km }` | `calendar` (time), `Geo` (roads between depots), `Schedule<Addressing>`, `Schedule<Posted>`, `Schedule<Routing>`, `Fees` | one layer per part: substrate, containers, facts (section 4). The merger was held twice (`Calendar`, `Hubs`) and compared twice; now one schedule, built once |
| `ProvinceId` for places and provinces; `Boundaries { merger, Vec<Province { region, merge_into }> }`, `AddressForm { Old, New }`; later `Edition { Legacy, Wards2025 }` with a `Scheme` trait | `Province` (with its `Region`) as a value; `Depot { legacy, current }`, identified by its legacy province; `Addressing { Legacy, Current }` | all a drawing of the map says about a depot is where it sits, so the depot holds both places; a second redraw is refused at load, since it needs a third place (section 4) |
| `Timeline<T>` of `(Date, T)` tuples, `at`, `at_or_first`, `days`; `Rules`; `HubRoom`; `RoadRules` | `Schedule<T> { first, later: BTreeMap<Date, T> }`, `on`, `starts`, `change_after`, `last_start`; `CapacityBoard`; `DistanceRule` | named fields instead of `.0`/`.1`; the spec's "board" is the value, so the entry is not a board; the distance rule is one rule |
| `Reason` in core (`outcome.rs`), then `Reason` (nine) at the edge with `Rejection` (three) in the core | `Rejection`, all nine, in the core; `output.rs` only spells them | every check runs in the core (section 7) |
| `Rulebook { fees, fuel, addressing, routing }` → `Terms { day, fuel, addressing, routing }` | each step takes the concrete value it reads: `fuel_board`, `Shipment::new(Addressing, ..)`, `price(&Fees, FuelBoard, Routing, ..)` | each step read one or two of the four fields, and `Terms.day` was a second copy of the order day (section 5.1) |
| `End { province: Option<Depot>, ward: Ward }` ×2 + `districts: Option<(DistrictId, DistrictId)>`; `Address<L> { depot, locality }` with `Locality`, `LegacyAddress`, `CurrentAddress`; `Leg::new<L>` | `Address<'a>` (three normalised names) per end, looked up by `Geo` when each check comes; `Leg::legacy`, `Leg::current` | the three fields could hold combinations that cannot happen, `End.province` held a depot, and the generic tied together what one `match` arm already held (sections 5.2, 5.3) |
| `Fitted` with its own copy of `Priced`'s nine fields | `Fitted(Priced)` | the same value, now known to fit; the field list is written once |
| `Ledger`, a per-(province or region, day) `HashMap`, passed to `book` beside `Capacity` | `Capacity { boards, left }`: `left` a `segtree::MaxTree` per province and region; `CheckCapacity` / `TakeCapacity` | one owner for the boards and what is used; O(log D) search; `fit` reads only the boards (section 9) |

### Known gaps in this cut

- serde rejects numbers beyond `f64` (`1e400`) as a malformed line, which ends the run. Planned fix: `&RawValue` (step 7).
- `mapping.csv` is split on commas, without CSV quoting.
