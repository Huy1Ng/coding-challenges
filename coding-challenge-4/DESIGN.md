# Design: Merger Day quote engine

Status: core implemented (build steps 1–6, naive ledger, exact-match names). See section 18 for where the code differs from this draft. Decisions are marked **[decided]**, open points **[open]**.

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

**[decided]** Native first. WASM is a stretch goal. It stays possible because the core does no IO.

**[decided]** A *run* is one invocation of `run.sh`: it starts from empty state and ends at EOF. State never carries over between runs. A restart is a new run, and recovery means replaying the input from line 1, which gives identical output.

**[decided]** Single process. All mutable state lives in one in-process component, the service `Engine` (section 10), created at the start of the run and dropped at the end.

### Beyond the spec

The spec asks for correct quotes, the listed tests, under 60 s for 1M orders, and a README. On top of that, this design sets out to show:

| Claim | How it is shown |
| --- | --- |
| Parse, don't validate | every check is a constructor that returns a more precise type (section 8) |
| Invalid states are unrepresentable | the type table in section 8; a wrong combination does not compile |
| Functional core | the core does no IO: every function completes from its arguments, without files, stdin, network or clock. Mutation inside the core is fine (`book(&mut Ledger, ..)`). CI greps for `std::fs`, `std::io` and `std::time` |
| One owner of state | the service `Engine` owns the ledger and the store; booking and recording happen in one method |
| Deterministic speed | shown and explained, not tested: bounded work per order (O(log D) booking, O(1) distance), timed on the 1M file |
| Deterministic memory | shown and explained, not tested: preallocated budget, no allocation per order in steady state, peak RSS on the 1M file |
| Types without the usual trade-off | readable, fast and not verbose at the same time; see section 2.1 |
| Zero-copy input | borrowed JSON fields and iterator normalisation (section 12) |
| Auditability | the `orders` table, write-only per run: replaying it in `rowid` order rebuilds and checks the ledger (section 11) |

## 2. Principles

1. **Parse, don't validate.** Every check is a constructor that returns a more precise type or a `Reason`. Nothing downstream checks again.
2. **Make invalid states unrepresentable.** Enums instead of flag and `Option` combinations. Private fields with smart constructors.
3. **Functional core, edge at the boundary.** "Functional" means no IO, not no `mut`: a core function depends only on its arguments, so it needs no external component to complete. The core works only on resolved domain values: ids, grams, days. Names, JSON and numbers from input are handled at the edge.
4. **Everything dated comes from data.** Fuel boards, capacity boards, the merger date and the distance rule's start all come from files.
5. **Integers only.** Grams, dong and km are whole numbers, each in its own unit type (section 18). Rounding happens only in the three places the spec names.
6. **One owner of state.** Dedupe (the store) and the ledger are the only mutable state, and both are owned by the service `Engine`.
7. **Data that varies is a struct. Behaviour that varies is a trait.** Traits only where two real implementations exist (`Scheme`, storage).

8. **A type earns its place.** Add a type only when it removes a bug we can name or a check that would otherwise repeat. A unit (`Grams`, `Dong`, `Km`) is a plain newtype with a public field: it stops a `Dong` being passed as `Grams`, nothing more. A type that proves a step ran (`ChargeableGrams`, `RoundedTotal`, `Fitted`) keeps its field private. Otherwise a plain function or field is enough.

9. **No relying on panics.** A failure in the data or the input is a value (`Result`), never a crash. A panic means a bug: lookups by id index their table directly (`places[depot]`), because the loader builds every table over every id, so no input makes a miss, and an `Option` there would only stand for a `None` that cannot happen. Enforced crate-wide by `[lints.clippy]` in `Cargo.toml`: `unwrap_used`, `expect_used`, `panic`, `unreachable`, `todo`, `unimplemented` are `deny` (tests exempt via `clippy.toml`). Divisors are `NonZero` types, so division cannot fail. Nothing saturates or wraps into a valid-looking value: a wrong number is worse than a stopped run. Where input or data can push a value past its type, the step checks it and names the outcome; elsewhere plain operators panic on overflow (`overflow-checks = true`), so only a bug reaches one. The three clamps that remain (`saturating_sub` to 0 below the first block or the fuel reference, `min(cap)` on the percentage) are the spec's own floor and cap, exact by definition.

Section 8 maps each principle to the types that uphold it, and lists the gaps.

### 2.1 Readable, fast and not verbose

A common belief is that strong typing costs verbosity, and that fast code costs readability. This design claims that in Rust, with a careful domain model, neither trade-off is large:

- **No runtime cost.** Newtypes (`Depot`, `ProvinceId`, `Grams`, `ChargeableGrams`, `RoundedTotal`), enums (`Lane`, `Parcel`, `Distance`) and generics compile away. Types often make the code faster: dense integer ids instead of strings, small `Copy` values, and no repeated validation downstream.
- **Readable.** Types are spec words (`Lane`, `Terms`, `Leg`, `Parcel`, `Shipment`, `Booking`), and the composer reads like spec section 2.2, one line per step.
- **Not verbose.** Verbosity is the real cost of this style: newtype constructors and accessors, trait bounds, wrapper structs. Principle 8 keeps it in check. For example, the edge has no typestate struct per check; it is one function whose steps are ordered by data dependency, and the order inside a step is covered by tests.

How it is shown: side-by-side snippets in the README (one function with raw strings and `Option`s next to the typed version), the size of the core in lines, and the 1M timing.

## 3. Architecture

```
 line ─▶ Engine::handle: store.first_line(order_id)
           │
           ├─ id seen ──────────────────────────────────────────────▶ Replay(first outcome)  duplicate: true
           │
           └─ new id: run `work` (pure, no state)
                ┌──────────── EDGE (built second) ───────────────┐   ┌──────── CORE (built first) ────────┐
                │ RawOrder<'a>  serde, borrowed                  │   │                                    │
                │ Terms         core call: NO_PRICE_BOARD        │   │ plan: lane fee, route, vehicle,    │
                │ locate        UNKNOWN_PROVINCE, MISSING_DISTRICT│─▶│        base, surcharge, total      │
                │ measure       BAD_WEIGHT, BAD_DIMENSIONS       │   │        NO_ROUTE, TOO_HEAVY         │
                │ resolve → Leg UNKNOWN_WARD, UNKNOWN_NEW_ADDRESS│   │ = Fitted (read-only parts)         │
                └────────────────────────────────────────────────┘   └─────────────────┬──────────────────┘
                                                                                       │
           ┌───────────────────────────────────────────────────────────────────────────┘
           ▼
         Engine: Ok(Fitted) → core::book (rejects nothing) → Ok(Booking);  Err(Reason) stays Err
                   record outcome by id ─▶ Fresh(outcome)  duplicate: false
                                                   │
                                                   ▼
                                       stdout, orders table
```

All nine rejections come from pure code. The core keeps the reasons that are **business rules** (NO_PRICE_BOARD, NO_ROUTE, TOO_HEAVY). The edge owns the reasons about **bad input**. The order of checks is orchestration: the edge calls `Rulebook::terms` first, then runs its own checks, then hands `Terms` and a `Shipment` to `core::process`, which prices, fits and books. `book` is the only stateful step, and it rejects nothing.

Crate layout: a Cargo workspace of three crates, dependencies in one direction, `quote-cli` → `quote-service` → `quote-core`. The core is its own crate so that "no IO" is enforced by its `Cargo.toml` (its only dependency is `time`, which is pure) and `pub` means public: the service sees only the steps (`price`, `fit`, `book`, `process`) and the types and constructors it needs. Lints, the release profile and dependency versions live once in the workspace `Cargo.toml`; `clippy.toml` and `rustfmt.toml` at the workspace root apply to all three.

```
quote-engine/              (repo root: ../quote-engine)
  Cargo.toml       workspace: members, shared dependencies, lints, release profile
  run.sh           builds and runs the `quote-engine` binary
  quote-core/      the domain. Ids, units and days only; no names, no IO
    src/lib.rs     the entry point: re-exports the stages, chains them in process, NotBooked;
                   shared vocabulary: Grams, Dong, Km, Days (units), Percent, Vehicle, Rejection
    calendar.rs    substrate, time: Days::after, next, OutOfCalendarError, Schedule<T> (the effective period of a board)
    geo.rs         substrate, space: Depot (the invariant place: a stable name, a road node), Geo (road km), shortest_km (Dijkstra)
    edition.rs     containers, space (spec 2.4): ProvinceId, RegionId; Edition { Legacy(..), Wards2025(..) }, each owning its data;
                   Place { province, region }; Grouping (crate-private: place(depot)); Scheme/LegacyAddress/Wards2025Address, DistrictId, WardId
    leg.rs         + Legacy::leg(LegacyAddress, LegacyAddress), Wards2025::leg(Wards2025Address, Wards2025Address): one scheme per edition
    leg.rs         one order's two addresses reduced: Lane, Leg (lane, origin, road km)
    rules.rs       facts (spec 2.2, 2.5): Fees { Blocks, Lanes (a Service per lane), FuelRules, SurchargeRule }, Fuel, FuelBoard, DistanceRule,
                   Rulebook { fees, fuel, distance: Schedules } → fees(), terms (Terms)
    pricing.rs     spec 2.2: Parcel + ChargeableGrams, Shipment, Route + route (private),
                   Distance, base_fee, surcharge, Price + RoundedTotal, Priced; stage price()
    dispatch.rs    spec 2.3: CapacityBoard (room per province and per region, as capacity.json), Capacity (editions and boards merged into periods),
                   Ledger, Fitted, Booking; stages fit() (TOO_HEAVY) and book()
  quote-service/   everything around the core (rusqlite, serde, tempfile)
    src/lib.rs     Engine { data, ledger, store }: dedupe → evaluate → plan → book → record (spec 2.8)
    store.rs       SQLite: orders (order_id UNIQUE, ask, result as JSON text; rowid = arrival order)
    load.rs        the shell that reads the data folder once
    edge/
      raw.rs       RawOrder<'a> (serde), number parsing
      name.rs      the one normalise function
      text.rs      the date wire format: parse and print YYYY-MM-DD
      places.rs    name → id tables, mapping indexes A and B
      reason.rs    Reason (all nine), From<Rejection>; an order gets Result<Booking, Reason>
      build.rs     RawOrder → (Terms, Shipment): chains the checks, dated → located → measured → resolved
      checks.rs    the input checks as a typestate; private states, so their order cannot change
      output.rs    the output line: write, replay (duplicate: true)
    tests/         worked examples, duplicates, check order
      spec/        vendored from the challenge: data/ and worked-examples.json
  quote-cli/       the binary `quote-engine`: args, stdin/stdout loop, flush policy
    src/main.rs
```

## 4. Reference data, one part per concern

The data comes in three layers, each built on the ones before:

| Layer | Space | Time |
| --- | --- | --- |
| substrate: never changes | places and roads (`Geo`) | days (`calendar`: `Date`, `Days`) |
| containers: group the substrate | editions: province and region of every depot, district or ward (`Edition`, `Scheme`) | effective periods: `Schedule<T>`, a board from its day until the next |
| facts: live inside the containers | a service per lane (fees, vehicle, transit), room per province (motorbike) or region (truck) | fuel boards, the distance rule, capacity boards, each for a period |

`Terms` is the facts resolved on one order date. A lane is a relation between two addresses in one edition, which is why fees per lane sit on top of the editions.

The data folder compiles into parts, each owned by the core module that uses it. There is no bundle in the core: each composer takes the parts it needs. The shell keeps them together in `load::DataFolder`, with the edge's `Places`.

```rust
pub struct Geo {                  // geo.rs, substrate: nothing here changes with the date
    depots: usize,                //   provinces.json: Depot(i) is the i-th name
    km: Vec<Option<Km>>,          //   roads.json: depot × depot, Dijkstra once per depot
}
pub enum Edition {                // edition.rs, containers: one drawing of the map, owning its data
    Legacy(Legacy),               //   63 provinces + district, from the beginning of time (the schedule's `first`)
    Wards2025(Wards2025),         //   34 provinces + ward, from mapping.csv effective_from
}
pub struct Place { pub province: ProvinceId, pub region: RegionId }   // where a depot sits in one edition: never a province without a region
pub struct Legacy { places: Vec<Place> }     // regions.json; the loader makes every depot its own province
pub struct Wards2025 { places: Vec<Place> }  // mapping.csv: depot → new province, and its region
editions: Schedule<Edition>       // load::DataFolder: the editions in force over time, like fuel and capacity
pub struct Schedule<T> { first: T, later: BTreeMap<Date, T> }   // calendar.rs: a value from the beginning of time, then one per change; new(first, later) cannot fail; on(day) → &T, last_start()
pub struct Rulebook {             // rules.rs, every pricing fact; the dated ones share one lookup, the latest in force on the order date
    fees: Fees,                     //   fees.json, not dated: a fee change is a relaunch with another file
    fuel: Schedule<FuelBoard>,      //   fuel-prices.json
    fuel: Schedule<Posted>,         //   NotYet first, then the boards; NotYet gives NO_PRICE_BOARD
    routing: Schedule<Routing>,     //   roads.json: ByLane first, ByRoad(DistanceRule) from effective_from (motorbike_max_km, extra_day_km)
}
pub struct Fees { pub blocks: Blocks, pub lanes: Lanes, pub fuel: FuelRules, pub surcharge: SurchargeRule }
pub struct Lanes { pub local: Service, pub same_province: Service, pub same_region: Service, pub cross_region: Service }   // get(Lane), exhaustive
pub struct Service {              // one row of fees.json `lanes`, as the file has it
    pub first_block_fee: Dong, pub per_extra_block_fee: Dong,
    pub vehicle: Vehicle,         //   before the distance rule starts
    pub transit_days: Days,       //   the lane's own; the distance rule adds extra days on top
}
pub struct FuelRules { pub motorbike: FuelRule, pub truck: FuelRule }   // get(Vehicle), exhaustive
pub struct FuelRule { pub fuel: Fuel, pub reference: Dong }   // what it burns; the price the surcharge starts above
pub struct CapacityBoard {        // dispatch.rs: one capacity board, as capacity.json has it
    motorbike: HashMap<ProvinceId, Grams>,   //   a province not on it is not in the file that day
    truck: HashMap<RegionId, Grams>,
}
pub struct Capacity { periods: Schedule<Period> }          // the boards and the editions, merged once at load
struct Period { edition: Edition, board: CapacityBoard }   // a span in which neither changes
```

| Composer | Takes |
| --- | --- |
| `rulebook.terms(day)` | `Rulebook` |
| `editions.on(day)` → `&Edition` | `Schedule<Edition>` |
| `districts.leg(&geo, from, to)`, `wards_2025.leg(&geo, from, to)` | `Geo` (km), the order's edition (lane) |
| `core::price(&terms, rulebook.fees(), shipment)` | `Fees` |
| `core::fit(&capacity, priced)` | `Capacity` |
| `core::book(&mut ledger, &capacity, fitted)` | `Capacity`, the ledger |

Two data files split by use:
- `mapping.csv`: the date and each depot's province become `Wards2025`; ward names go to the `Places`. A second `effective_from` stops the load: it would be a new edition, and editions are named in code.
- `roads.json`: the date and the distance rule go to `Rulebook` as a `Schedule<Routing>` (by lane first, by road from the date), the roads to `Geo`.

The distance rule, the fuel boards, the capacity boards and the editions are all a `Schedule`, so the merger date and the distance rule's start (spec 3.2's "merger and roads dates") are looked up the same way, as spec 3.2 asks. Every schedule is a value in force from the beginning of time (`first`) and its dated changes (`later`, a `BTreeMap<Date, T>`): the first edition and by-lane routing have no date in the data, fuel starts as `Posted::NotYet` (NO_PRICE_BOARD), and the first capacity board also covers the days before it. So a schedule is never empty, sorted, and holds one change per day, all by its type: `new` cannot fail and `on(day)` returns `&T`. Two boards on one day are a data error, caught by the loader as it inserts (`boards` in `load.rs`). The rejected alternatives each kept a check in the core: a sorted `NonEmpty` (a `Result` for a same-day clash), a sorted `Vec` (a `None` for empty), an insertion-ordered map (`indexmap`: not sorted by date, so a sort and a hand-written search). The crate is pure (no IO), so the core's no-IO rule still holds by its `Cargo.toml`.

**An edition is read against two days.** The order date picks the edition, and with it the address scheme, the lane and the price. The pickup day picks the `Capacity` period, and with it the edition the origin's province or region is read in. So an order dated before a redraw that slips past it is priced by the old edition and picked up by the new (spec 2.4 rule 6). Both come from the one `Schedule<Edition>`: `Capacity::new` copies each edition into the periods from the day it starts, so the two cannot disagree about which day an edition starts.

**Editions are named in code [decided].** A redraw is a code change, and the compiler walks it: a new struct and a new `Edition` variant break every `match` on `Edition` (the `Grouping` impl, the edge's `located` and `resolved`). Code that only reads facts (the lane, the room an order takes) asks the edition and needs no edit. The one step it cannot check is the loader putting the new edition on the schedule. The rejected alternative, editions as open data (one generic `Edition` struct), would let a same-shape redraw need no code, but a new shape would get no help from the compiler, and each address grammar is spec text, so code anyway.

**Two concepts, not three.** An earlier cut held the editions in a `Boundaries` struct (one field per edition, so the loader had to build each) and handed out an `Edition<'b>` enum of references, with a hand-written `on(day)`. That declared every edition twice and left `on` and the redraw days unchecked. The owned enum on a `Schedule` declares each once and derives both from the data.

**No hub type [decided].** The spec defines a motorbike hub as a province and a truck hub as a region (2.1), and capacity.json keys its two columns that way, so the code uses `ProvinceId` and `RegionId` directly. A board is two maps, one per column. `Capacity` holds one `Period { edition, board }` per day either changes; an order takes the room of its origin's province (motorbike) or region (truck) in the period in force. A small private trait, `RoomKey`, implemented on the two ids, says which id a place takes room from and which column holds it, so a `RegionId` cannot reach the motorbike column. An earlier cut had `Hub { Province, Region }` as the key and `Hubs { boards, settled }`, checked at load against one `Schedule<Edition>` and a depot list, while `quote` (now `fit`) and `book` took the editions again as arguments: the editions the boards were checked against and the ones a lookup used could differ, and a depot left out of the list skipped the check, so `book` panicked on a later day. Now `Capacity` owns its editions, and nothing passed in can disagree with it.

The edge keeps its own tables (`Places`: name → id, mapping indexes). The core never needs names.

### Data promises: built in, or checked where no answer would be right **[decided]**

The spec lists promises the data keeps (README 2.1). Most are taken at their word: the engine is built so that each one either cannot be broken by construction or, if broken, still gives a defined answer. The exceptions are the two capacity promises: breaking either has no right answer (any reason would be a wrong one), so the load or the run stops instead. None can hang the run.

| Promise | How it is built in | If the data broke it |
| --- | --- | --- |
| a hub never gets smaller on a later day | `dispatch::fit` bounds TOO_HEAVY by the room on the order day **and** the room in the last period (`ceiling`). From the last period on, room is constant, so `book` always finds an empty day | a parcel that fits only before a drop is TOO_HEAVY; never a hang |
| each capacity board is complete: every hub, but the ones the merger retires from its date | `Capacity::new` checks it at every period boundary: a depot with room keeps it, by both vehicles, whatever province or region a redraw moves it to. So `book` indexes the board | load stops (`NoCapacityError`), naming the day, the depot and the missing province or region |
| orders only use hubs that are in the file | `fit` looks up the origin's room on the order day, the only lookup that can miss given the check above | the run stops (`NotBooked::NoCapacity`), naming the order, the province or region and the day; never TOO_HEAVY |
| first capacity board no later than the first fuel board | the loader makes the first capacity board the schedule's `first`, so it also covers earlier days | days before the first board use the first board |
| one new province per old province; one old province per new ward | `mapping.csv` is read as a function: the first row for each key wins | the first row's answer |
| one merger date | not a promise taken on trust: a second `effective_from` is a second edition, which needs code | load stops (`LoadError`) |
| no two roads join the same pair | nothing depends on it: the shortest path takes the shorter road | none |

What load still refuses is what it cannot build: files that do not parse, unknown names, missing lanes or fuels, a zero `extra_block_g` or `extra_day_km` (they become `NonZero` divisors), no boards, or two boards on one day.

## 5. Terms, legs and shipments

The merger is one event in the data: a date and a mapping file, the start of the `Wards2025` edition. It is not a concept the core prices by. So the core has no era or scheme type downstream of the addresses: two address forms meet in one `Leg`, and everything after it is the same for both.

### 5.1 What applies on a day: `Terms`

```rust
impl Rulebook {
    pub fn terms(&self, day: OrderDate) -> Result<Terms, Rejection>;   // NO_PRICE_BOARD
}
impl<T> Schedule<T> {
    pub fn on(&self, day: Date) -> &T;                                   // the latest change on or before `day`, else `first`
}

pub struct Terms {               // private fields: only `terms` builds one
    day:     OrderDate,
    fuel:    FuelBoard,          // board for `day`, copied (two u64)
    routing: Routing,            // routing.on(day): ByLane, or ByRoad(rule) once the distance rule starts, copied
}
```

`Terms` are the pricing rules in force on the order day. They carry no address scheme. Which edition a date reads is a separate question; the edge asks it for the addresses, dispatch for the province or region whose room the order takes.

### 5.2 One scheme per edition, one `Leg`

```rust
pub trait Scheme: Copy {
    type Locality: Eq + Copy;                        // what LOCAL compares
    fn depot(&self) -> Depot;                        // road node, the origin room is taken from; its province is the edition's to say
    fn locality(&self) -> Self::Locality;
}

pub struct LegacyAddress { depot: Depot, district: DistrictId }     // an address of `Legacy`
pub struct Wards2025Address { depot: Depot, ward: WardId }            // an address of `Wards2025`; depot: where its ward came from

/// What pricing needs from the two addresses, whatever edition they came in.
pub struct Leg { lane: Lane, from: Depot, km: Option<Km> }   // room is taken by `from`'s province or region; km between the two depots

impl Legacy { pub fn leg(&self, geo: &Geo, from: LegacyAddress, to: LegacyAddress) -> Leg; }
impl Wards2025 { pub fn leg(&self, geo: &Geo, from: Wards2025Address, to: Wards2025Address) -> Leg; }
impl Leg {
    fn new<L: Scheme>(geo: &Geo, e: Edition, from: L, to: L) -> Leg;      // private: only the editions call it
    pub fn km(&self) -> Option<Km>;                                         // used only once the distance rule starts
}
```

| Order date | edition | `depot` (stored) | province the lane compares | `locality` |
| --- | --- | --- | --- | --- |
| before merger | `Legacy` | the input province | the depot itself | `DistrictId` |
| after, old-format input | `Wards2025` | the input province | `Wards2025` province of the depot | `WardId` (mapping) |
| after, new-format input | `Wards2025` | depot of that ward (mapping) | `Wards2025` province of the depot | `WardId` |

An address stores only its depot and locality. The province is the edition's fact about the depot: all wards of an old province go to one new province, so the depot decides it. Dispatch asks the same fact on the pickup day, so a slipping pre-merger order and a post-merger order go through one rule.

- An edition is the extension point: a new drawing is a new struct with its own `leg`, taking its own scheme.
- Each edition's `leg` takes only its scheme, so `wards_2025.leg(geo, legacy_address, ward_address)` does not compile, and neither does reading `Legacy` addresses with `Wards2025` provinces. `Leg::new` is private, so there is no way around them.
- Distance is looked up when the leg is built (one table read), so `price` needs no `Geo`. `None` is not an error until the terms say roads apply (section 5.5).

### 5.3 Why one order never mixes schemes

The *input format* can be mixed (spec 2.4: "One order may mix the two formats"). The *scheme* cannot. The order date picks it for both ends.

| Order date | `from` input | `to` input | Result |
| --- | --- | --- | --- |
| before merger | old | old | `legacy.leg(LegacyAddress, LegacyAddress)` |
| before merger | old or new | new | MISSING_DISTRICT (AC-06.3) |
| on/after merger | old | old | both converted → `wards_2025.leg(Wards2025Address, Wards2025Address)` |
| on/after merger | old | new | `from` converted → `wards_2025.leg(Wards2025Address, Wards2025Address)` |
| on/after merger | new | new | `wards_2025.leg(Wards2025Address, Wards2025Address)` |

Mixing schemes would also be broken functionally:

- Province: Bình Dương (old) compared with Hồ Chí Minh (new) on 07-07 gives SAME_REGION and a truck, instead of SAME_PROVINCE and a motorbike (36,000 instead of 26,000). This breaks AC-07 rule 2.
- Locality: `District("1")` compared with `Ward("sài gòn")` has no answer.
- Conversion only works one way. Old → new is total for mapped addresses. New → old is lossy (Tân Hưng ← Tân Phong + Tân Quy), and the spec promises only one old *province* per new ward, not one district.

**Trade-off, accepted.** An earlier design tied the date to the scheme in the type (`Era<L>`, `Shipment<L>`, `AnyShipment`), so a scheme that did not match the date could not compile. That made the merger a permanent concept of every core type. Now the edge reads `editions.on(day)` once, in `dated`, and carries that edition to `resolved`, which builds the leg through it; downstream of `Leg` nothing knows about editions. Picking the edition from the date is still code, covered by the worked examples and AC-07.

### 5.4 Parcel and shipment

```rust
pub enum Parcel {
    WeightOnly(NonZeroU64),                            // grams, no dimensions sent
    Measured { weight: NonZeroU64, dims: Dims },       // Dims: all three, positive
}
impl Parcel {
    pub fn chargeable(&self) -> Result<ChargeableGrams, WeightOverflowError>;   // max(weight, ceil(l*w*h / 5)); past u64 grams fails
}
pub struct ChargeableGrams(Grams);                     // private: only `chargeable` makes one
impl From<ChargeableGrams> for Grams { .. }            // one way only

pub struct Shipment { leg: Leg, chargeable: ChargeableGrams }   // not Clone: `price` consumes it
```

Every field of `Parcel` is a checked type, so any `Parcel` that compiles is valid and the edge builds the variants directly. The two cases are named variants, not `Option<Dims>`. The edge's `measured` step works out the chargeable weight, so a volume weight past `u64::MAX` grams stops the run at the BAD_WEIGHT / BAD_DIMENSIONS check, in spec order, and the `Shipment` carries only the weight.

### 5.5 Routing: only the terms decide

```rust
// pricing.rs
pub enum Distance { ByLane, ByRoad(Km) } // what the price went by; `distance_km` in the output

struct Route { distance: Distance, vehicle: Vehicle, extra_days: Days }   // private, fields too

fn route(terms: &Terms, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection>;  // NO_ROUTE
```

A public route type would let any code pick the vehicle by lane for an order dated after the distance rule starts, dropping the extra days. `Route` and `route` are private to `pricing.rs`: only `route` builds one, choosing by lane or by road from `terms.routing()`, and only `price` reads it, right away. The three values come from one branch, so they cannot disagree. `Distance` is the public, rule-free view: `ByLane` prints as `null`, so the `Option` exists only at the JSON boundary.

An earlier cut kept `Routing(Mode)` with `vehicle()`, `extra_days()` and `distance()` methods and stored it in `Priced`. It held the same guarantee with two types and three matches; the named struct says the same in one place.

### 5.6 Lifetimes

Core types have **no lifetime parameters**. Everything they hold is owned and small (`Copy` ids, numbers, `FuelBoard`, `DistanceRule`). The distance matrix, editions and fee tables are passed as `&Geo` / `&Schedule<Edition>` / `&Fees` / `&Capacity` arguments, not stored in values. `Capacity` is the one that owns copies of the editions, one per period, made once at load.

Only the edge borrows: `RawOrder<'a>` points into the current input line, so strings are not copied. It lives for one loop iteration and is gone before the core runs, because the core receives ids, not strings.

## 6. Core

**Each module owns a stage**: its vocabulary (types, constructors, sub-step functions) and the one function from the previous stage's type to its own. **`lib.rs` is the entry point**: it re-exports the three stages and chains them in `process`, so the story `Shipment → Priced → Fitted → Booking` reads in one place. A stage that lives with its types can be tested alone, with inputs built by hand from private fields (`book`'s shrinking-room test builds its `Fitted` that way). Each step takes only the previous step's output, so the types fix the order; nothing can be skipped.

| Step | From | Produces | Depends on | Fails with |
| --- | --- | --- | --- | --- |
| `price` | the order: `Terms`, `Shipment` | `Priced`: lane, route, vehicle, money, transit | the tables only | `NotPriced`: `Rejected` (NO_ROUTE), an output line, or the run stops: `MoneyOverflowError` (a price past `u64::MAX`, whatever the parcel weighs) |
| `fit` | `Priced` | `Fitted`: fits its room, ready to send on the earliest day with room | `Capacity` | `NotFitted`: `Rejected` (TOO_HEAVY), or the run stops: `NoCapacityError` (no capacity in the file) |
| `book` | a `Fitted`, routed to its province or region | `Booking`: with its pickup and promised days | the ledger, in arrival order | `OutOfCalendarError`: a machine error, the run stops |

```rust
pub fn price(terms: &Terms, fees: &Fees, s: Shipment) -> Result<Priced, NotPriced>;
pub fn fit(capacity: &Capacity, priced: Priced) -> Result<Fitted, NotFitted>;
pub fn book(ledger: &mut Ledger, capacity: &Capacity, fitted: Fitted) -> Result<Booking, OutOfCalendarError>;

/// The whole flow for one order, in one process.
pub fn process(ledger: &mut Ledger, terms: &Terms, fees: &Fees, capacity: &Capacity, s: Shipment)
    -> Result<Booking, NotBooked> {
    let priced = price(terms, fees, s)?;
    let fitted = fit(capacity, priced)?;
    Ok(book(ledger, capacity, fitted)?)
}

/// Why no booking: a business answer (an output line) or a fatal error (the run stops).
pub enum NotBooked {
    Rejected(Rejection),
    OutOfCalendar(OutOfCalendarError),
    NoCapacity(NoCapacityError),
    MoneyOverflow(MoneyOverflowError),
}   // From<NotPriced>, From<NotFitted>, From<OutOfCalendarError>, so `?` lifts each
```

`process` returns one `Result` with one error enum rather than `Result<Result<Booking, Rejection>, OutOfCalendarError>`. The cost: the type no longer keeps the two kinds apart, so the caller matches `NotBooked` with no wildcard arm. The service turns `Rejected` into a `Reason` (an output line), and the other three into an `io::Error` (the run stops). `process` is for one process; across machines, call the steps: `price` and `fit` anywhere, `book` where the ledger lives.

A `Fitted` never goes stale. TOO_HEAVY compares the parcel with the whole daily room of its province or region on the order day, not with what is left, so no booking can invalidate a fit. When days fill up, the pickup slips; nothing is re-fitted. That is what lets many machines price and fit in parallel and the bookings be partitioned by province or region (sections 13, 14): only `book` must follow arrival order.

Inside:

```rust
// pricing.rs: vocabulary and the stage `Shipment → Priced`
fn route(terms: &Terms, leg: &Leg, by_lane: Vehicle) -> Result<Route, Rejection>;    // NO_ROUTE; private
pub fn base_fee(service: &Service, blocks: &Blocks, g: ChargeableGrams) -> Result<Dong, MoneyOverflowError>;     // first + started extra blocks
pub fn surcharge(base: Dong, price: Dong, rule: &FuelRule, s: &SurchargeRule) -> Result<Dong, MoneyOverflowError>; // floor
pub struct Priced { .. }               // opaque outside the core: only `price` builds it

pub struct Shipment { leg: Leg, chargeable: ChargeableGrams }   // private fields: only `price`, next to it, takes it apart

/// Stage: spec 2.2, one line per step
pub fn price(terms: &Terms, fees: &Fees, s: Shipment) -> Result<Priced, Rejection> {
    let Shipment { leg, chargeable } = s;
    let lane      = leg.lane();
    let service   = fees.lanes.get(lane);
    let Route { distance, vehicle, extra_days } = route(terms, &leg, service.vehicle)?;    // NO_ROUTE
    Ok(Priced { lane, distance, vehicle, origin: leg.origin(), day: terms.day(), chargeable,
                price: cost(terms, fees, service, vehicle, chargeable),   // base, then surcharge; an overflow is kept as the error
                transit: service.transit_days, extra_days })
}

// dispatch.rs: vocabulary and the stages `Priced → Fitted` and `Fitted → Booking`
pub fn fit(capacity: &Capacity, priced: Priced) -> Result<Fitted, NotFitted>;  // TOO_HEAVY: room on the order day, and in the last period; NoCapacityError: no capacity in the file
pub struct Fitted { .. }               // opaque: private fields, no methods, not Clone; only fit() makes one
/// Finds room for sure: the parcel fits the room in the last period, and from then on every day has that room.
/// `take` turns the order date into the pickup; `PickupDate::promise` the pickup into the promised day. `OutOfCalendarError` stops the run, so one after capacity is taken leaves nothing anyone reads.
/// Takes the fitted order apart, every field, and moves what the answer needs into the Booking.
pub fn book(ledger: &mut Ledger, capacity: &Capacity, fitted: Fitted) -> Result<Booking, OutOfCalendarError>;

// lib.rs: the entry point
pub use pricing::price;
pub use dispatch::{fit, book};
pub fn process(..) -> Result<Booking, NotBooked>;   // price → fit → book
pub struct Booking {                   // plain data, Copy: what the output prints
    pub lane: Lane, pub chargeable: ChargeableGrams, pub price: Price, pub distance: Distance,
    pub pickup: PickupDate, pub promised: PromisedDeliveryDate,
}
```

Each step consumes its input whole, so one shipment books at most once: `Shipment → Priced → Fitted → Booking` (`price` destructures the shipment, `fit` the priced, `book` the fitted), every field moved on or dropped on purpose. No getters on a type that guards a step: it is opaque (`Fitted`); a type that is only data has public fields (`Booking`). `Price` keeps private fields with read-only getters, because `Price::new` checks the rounded total fits. A second booking for the same order can only come from building a second shipment, which the service's `order_id` dedupe prevents.

Derived values are methods, so they cannot disagree with their parts: `Price::new(base, surcharge)` gives `total()` (half up to 1,000, a `RoundedTotal` only `Price::total` makes). `promised` is worked out once, in `book`, by `PickupDate::promise` from the fitted order's transit and extra days.

`Booking` has public fields on purpose. A hand-built `Booking` takes no capacity, so it cannot corrupt the ledger; the guarantees sit on the inputs to booking (`Fitted`, `Ledger`). `#[non_exhaustive]` was rejected: it says "more fields may come", not "only `book` makes this", and it does nothing inside the crate.

**Naming against the spec.** The spec's "quote" is the final answer with its dates: our `Booking`. Our `Fitted` is the step before it: priced, and known to fit its room. No core type is called `Quote`, so the spec's word means one thing. The spec's word lives only at the wire: `output.rs` prints `Ok(Booking)` as `"status": "quoted"`, and the store's `result` column holds the printed line, quoted or rejected.

The run layer chains the steps in spec order:

```rust
let (terms, shipment) = match build::shipment(rulebook, editions, places, names, geo, raw) {
    Ok(built) => built,
    Err(NotBuilt::Rejected(reason)) => return Ok(Err(reason)),            // NO_PRICE_BOARD … UNKNOWN_NEW_ADDRESS
    Err(NotBuilt::NumberTooLarge(e)) => return Err(io::Error::other(..)), // the run stops: a number past u64
    Err(NotBuilt::WeightOverflow(e)) => return Err(io::Error::other(..)), // the run stops: a volume weight past u64 grams
};
match core::process(ledger, &terms, rulebook.fees(), capacity, shipment) {
    Ok(booking) => Ok(Ok(booking)),
    Err(NotBooked::Rejected(r)) => Ok(Err(Reason::from(r))),              // NO_ROUTE, TOO_HEAVY: an output line
    Err(NotBooked::OutOfCalendar(e)) => Err(io::Error::other(e)),         // the run stops
    Err(NotBooked::MoneyOverflow(e)) => Err(io::Error::other(..)),        // the run stops
    Err(NotBooked::NoCapacity(e)) => Err(io::Error::other(..)),           // the run stops: no answer would be right
}
```

Fuel is looked up with the order date (it lives in the terms). TOO_HEAVY uses room on the order date and needs only `Capacity`, so it is pure and has its own step, the last check. The pickup search uses room on later days and runs in `book`.

Weights and money are exact or say why not, and each is raised where it arises, so no machine error hides behind a business answer:

1. Input numbers and the chargeable weight are `u64`. A whole number past `u64::MAX` in the input (`NumberTooLargeError`) or a volume weight past `u64::MAX` grams (`WeightOverflowError`) stops the run: no real parcel gets there. The edge checks both in `measured`, ahead of BAD_WEIGHT and BAD_DIMENSIONS, so neither hides behind a reason. An earlier cut kept every input exact (`Whole`: a `u128`, or `AboveU128`) and made a weight past `u64` grams `Chargeable::BeyondAnyHub`, TOO_HEAVY: correct, but a type and a variant for sizes no order has.
2. The money arithmetic runs before TOO_HEAVY, on a weight up to `u64::MAX` grams, so it is checked: a price past `u64::MAX` dong stops the run in `price` (`NotPriced::MoneyOverflow`), whatever the parcel weighs. Only broken fees get there, a bug for a developer to fix, so it is not hidden behind TOO_HEAVY. An earlier cut kept the overflow in `Priced` and let `quote` raise it only for a parcel that fit: the same broken fees then gave TOO_HEAVY for one order and stopped the run for the next.
3. `fit` checks the origin has capacity on the board (else fatal), then TOO_HEAVY (past the ceiling).

The rest cannot overflow by construction: `Price::new` checks the rounded total fits, so `total` is plain arithmetic; transit and the extra days for distance are added to the date one after the other, each checked (`OutOfCalendarError`); `Geo::new` rejects roads that add up past `u32::MAX` km (`RoadsTooLongError`), so no shortest route passes `Km`; the ledger's `taken + g` is `checked_add`, and a sum past `u64::MAX` is past every room, so that day has no room.

Everything up to `Fitted` is pure. `book` rejects nothing: its only error is `OutOfCalendarError`, which stops the run rather than producing a rejected line.

### Rejections are values, not errors

```rust
pub enum Rejection { NoPriceBoard, NoRoute, TooHeavy }     // what the core can produce

pub enum Reason {                                           // all nine, in spec check order
    NoPriceBoard, UnknownProvince, MissingDistrict, BadWeight, BadDimensions,
    UnknownWard, UnknownNewAddress, NoRoute, TooHeavy,
}
impl From<Rejection> for Reason { /* one arm per variant */ }
```

`Rejection` sits in the `Err` slot of `Result` so that `?` short-circuits the chain, the same pattern as `std::sync::mpsc::TryRecvError::Empty`. It is a business answer, not a failure: it becomes a normal output line and the run continues. Because the core returns `Rejection` and not `Reason`, it cannot produce an edge reason such as UNKNOWN_WARD. `Reason` lives in the edge (`edge/reason.rs`): six of its nine variants are edge checks, and the core never names them.

Three kinds of "not ok" are kept apart:

| Kind | Type | Effect |
| --- | --- | --- |
| rejection (business answer) | `Rejection`, `Reason` | rejected output line, run continues |
| bad reference data | `LoadError` | engine refuses to start, exit 1 |
| IO fault | `io::Error` | run stops, exit 1 |

What an order gets is `Result<Booking, Reason>`, with no enum of our own: a rejection is the `Err` value, like everywhere else in the pipeline. The writer prints it and the store records the printed line by `order_id`.

## 7. Edge

The spec fixes the order of the input checks and prints only the first failure (README 2.2 step 5: "Run the checks in this order and return the first that fails"; 2.3 step 5: "The mapping checks come after the input checks. Check `from` first, then `to`"). So the order is part of the answer, and it is a typestate (`edge/checks.rs`): each check takes the previous check's result, and the states have private fields, so `build::shipment` can only chain them in order. Swapping two checks is a compile error (`expected Located, found Dated`).

| Step | Takes | Builds | Fails with |
| --- | --- | --- | --- |
| serde | the line | `RawOrder<'a>` | never (input JSON is valid by spec) |
| `dated` | `RawOrder` | `Dated`: `Terms` (core's `Rulebook`), the order's `Edition` (`editions.on`) | NO_PRICE_BOARD |
| `located` (both addresses per check) | `Dated` | `Located`: province ids; before the merger the full `LegacyAddress`es | UNKNOWN_PROVINCE, then MISSING_DISTRICT |
| `measured` | `Located` | `Measured`: `Parcel::WeightOnly` / `Parcel::Measured` | BAD_WEIGHT, then BAD_DIMENSIONS |
| `resolved` (`from`, then `to`) | `Measured` | `Wards2025Address`es, the edition's `leg`, `Shipment::new` | UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS |

Within a step, "both addresses before the next check" and "`from` before `to`" are still code, not types. `tests/check_order.rs` shows each step's reasons and covers both.

```rust
fn parcel(raw: &RawOrder) -> Result<Parcel, Reason>;   // Grams::parse, Dims::parse
```

`Grams::parse(&RawValue)` is the only code that knows `1500` and `1500.0` are fine and `1.5`, `"1500"`, `true`, `null`, `1e400`, negatives and missing values are not.

The service checks the `order_id` before any of this runs. A duplicate never reaches the edge, so `RawOrder` must never fail on the body: only `order_id` is needed to decide.

The pipeline short-circuits on the first failure. Collecting every error was rejected: later steps depend on earlier results, booking is a side effect, and the mapping group's priority is by address, not by reason, so a `min(Reason)` gets it wrong.

### Name normalisation **[open, deferred]**

Every name lookup goes through one function. It starts as an identity stub (exact match), which passes 21 of 22 worked examples (order-0002 uses `Q.1` and `TP Hồ Chí Minh`). The real version is designed later. Notes so far:

- spec order: NFC, trim and collapse spaces, lowercase, drop one prefix followed by `.`, space, or both
- the delimiter rule makes prefixes unambiguous (`Q` vs `Quận`, `X` vs `Xã`), so no longest-match is needed
- plan: normalise as a char iterator, with no allocation; hash and compare through it
- load-time guard: two data names in one scope must not normalise to the same string
- open: `Q.` with an empty remainder, and whether tabs and NBSP count as spaces

## 8. How the two principles hold

### Parse, don't validate

| Where | Parser | Proves afterwards |
| --- | --- | --- |
| startup | `load::load` | every file parses into typed parts; the spec's data promises are built in, not checked (section 4) |
| edge | serde → `RawOrder` | JSON shape |
| core | `Rulebook::terms` → `Terms` | a fuel board exists, and so a capacity board |
| edge | province lookup → `Named` (a provinces.json row: its depot or its province, as the caller says) | province exists |
| edge | locate → `LegacyAddress` | district present before the merger |
| edge | `positive_whole` → `Parcel` variant | positive whole numbers within `u64`, three dims or none |
| edge | resolve → `Wards2025Address` | address is a mapping row |
| core | `Legacy::leg` / `Wards2025::leg` → `Leg` | both ends in the order's edition; lane and road ends worked out |
| edge (`measured`) | `Parcel::chargeable` → `ChargeableGrams` | the weight the spec charges, within `u64` grams |
| core | `route` → `Route` | a route exists |
| core | `price` → `Priced` | route and money are worked out |
| core | `dispatch::fit` → `Fitted` | parcel fits its room on the order date, so booking always finds room |
| state | `core::book` → `Booking` | capacity was found and taken |

### Invalid states unrepresentable

| Invalid state | Ruled out by |
| --- | --- |
| one or two dimensions | `Parcel::{WeightOnly, Measured}`, `Dims` needs all three |
| zero, negative or fractional weight | `Parcel` holds a `NonZeroU64` |
| `from` and `to` in different schemes | each edition's `leg` takes one scheme for both |
| addresses read with another edition's provinces | each edition's `leg` takes only its own scheme; `Leg::new` is private |
| a scheme that does not match the date | the edge picks the edition from `editions.on(day)` (section 5.3) |
| a redraw half handled | editions named in code: every `match` on `Edition` breaks (section 4) |
| a depot passed where a province is meant | `Depot` and `ProvinceId` are distinct types; the edge's `Named` says which |
| a `Dong` passed as `Grams` | unit newtypes `Grams`, `Dong`, `Km` |
| a raw weight priced as chargeable | `base_fee` takes `ChargeableGrams`, only from `Parcel::chargeable` |
| total disagreeing with its parts | derived: `Price::total()`; `promised` worked out once, in `book` |
| `distance_km` null but routed by road | `Distance::{ByLane, ByRoad(Km)}` |
| comparing a district with a ward | `L::Locality` is one type per scheme |
| pre-merger code reading a ward | `LegacyAddress` has no ward field |
| `distance_km` set but vehicle from lane | `Route` is private to `pricing.rs`, built only by `route` |
| address scheme and capacity disagreeing about a redraw day | `Capacity::new` copies each edition into its periods from the one `Schedule<Edition>` |
| boards checked against one set of editions, looked up in another | `Capacity` owns its editions; `fit` and `book` take none |
| motorbike room read from a region | `RoomKey`: `ProvinceId` reads only the motorbike column, `RegionId` only the truck one |
| motorbike on diesel | no fuel field; `Vehicle::fuel()` |
| unrounded total printed | `RoundedTotal` only from `Price::total` |
| booking a parcel that never fits | `book` takes `Fitted`, only from `fit`, which rejects TOO_HEAVY |
| one order booked twice | `Fitted` is not `Clone`; `book` consumes it, and `price` consumes the `Shipment` |
| booked but not recorded, or recorded but not booked | both happen inside `Engine::handle`, the only path |
| duplicate taking capacity | `submit` returns the stored outcome without running the work |
| half-filled answer | `Result<Booking, Reason>` |
| stored outcome marked duplicate | `duplicate` is a write-time flag |

### Gaps

1. Some guarantees rest on a bound, not a type: booking ends because `fit` bounds the parcel by the room in the last period, which holds for any data (section 4). A province or region with no capacity on a board stops the load or the run, never TOO_HEAVY (section 4, data promises). Ids too wide for their type, a province without a region and a zero divisor stop the loader. A depot id indexes every edition and the road table directly: one from another data folder is a bug, and panics (gap 3).
2. The order *across* checks is a type (section 7). The order *within* a step is still code: both addresses per check, `from` before `to` in the mapping group. Covered by `tests/check_order.rs`.
3. Ids from two loaded data folders could be mixed. There is one per process, so ids are not branded.
4. Names are an identity stub until normalisation is designed.

## 9. Ledger

```
p           = capacity.on(day)                                  // the period: edition and board in force
key(day)    = motorbike ? p.edition.place(origin).province     // the province the origin depot is in on that day
            : p.edition.place(origin).region
TOO_HEAVY   if g > room(key(order day), order day)              checked in fit(), pure  
            or g > room in the last period
pickup      = first day d >= order day with remaining(key(d), d) >= g      in book()
```

The origin is always a depot, for both schemes, so the pickup day's edition turns it into its new province from the merger on. Truck room is the region of that province; the spec promises regions do not change, so it is the depot's old region too.

- **Max segment tree per province and per region** of remaining grams by day. "First day ≥ d with remaining ≥ g" is O(log D). A linear scan is O(n²) on adversarial input (capacity close to parcel weight). **[decided]** Hand-rolled (about 50 lines, iterative), tested against a naive scan with proptest. Build order: naive scan first, then the tree.
- The tree grows by doubling and fills new days lazily from `Capacity`.
- The province can change during a search at the merger date (Bình Dương → Hồ Chí Minh). The origin's province is constant within each period, so a search covers at most two trees.
- Termination, for any data: TOO_HEAVY rules out `g > min(room(order day), room(last period))`, and from the last period (the last board or the merger) every day has that period's room, so an empty day with room always comes. The spec's promise that capacity never decreases makes the second bound a no-op on real data. The horizon is at most `order day + n` days past the last period's start.

## 10. Service: dedupe, ledger and store together

Dedupe is a business rule (AC-08), but its store is IO, so it lives in the application layer, `quote-service`, between the edge and the core. `Engine` owns the run's state: the in-memory `Ledger` (core) and the `Store` (SQLite). They share one invariant:

> Each `order_id` has exactly one outcome, and capacity is taken if and only if that first outcome is a booking.

```
line → serde (order_id) → store.result(id)? ──hit──▶ replay(first line)  duplicate: true, nothing stored
                                           └─miss─▶ evaluate (edge checks, price, fit; pure)
                                                    → core::book (if Fitted) → write line → store.record
```

- Dedupe runs after the JSON parse (it needs `order_id`) and before the edge checks: a duplicate replays its first line even if its body is now invalid or different, and takes no capacity.
- Replay cannot be recomputed (the ledger has moved since), so the first output line is stored verbatim; `edge::output::replay` flips `duplicate` to `true`.
- The ledger stays in memory in the core: its first-fit search probes days per order and is worth testing purely. Each booking's result lands in `orders`, so analytics sees all capacity use.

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
- **No `seq` column.** Nothing looks it up; arrival order, which the ledger depends on, is the implicit `rowid` (assigned in insert order, never reused since rows are never deleted). `ORDER BY rowid` replays the run.
- **`ask` and `result` [decided]**: the request and the line it got. `result`, not `quote`, because rejected lines are stored too.
- **`ask` is kept [decided]**, for audit only: it is always the *first* ask, the one the stored result answers, so the pair never contradicts itself and every result can be explained. A repeat with a different body still gets the first result (AC-08: the `order_id` is an idempotency key, the first answer is final, rejections included), and that repeat is not stored.
- **Options not taken [open]:** dropping `ask` (about 300 MB smaller, results no longer explainable); an `events` log of every message, repeats included (`events(order_id, received_at, ask, result)`, rowid = sequence, `orders` as a projection of the first row per id), which would show ids reused with a different body; a stderr warning on such a mismatch. A `received_at` would come from an upstream message envelope, never from SQLite's clock: a local stamp breaks "nothing reads the system clock" and makes the store differ between runs of the same input.
- **Shaped by lookups, not by the domain.** Columns exist only for what the service must look back up: the key and the first result. Everything else stays JSON text, so the store does not change when the output line does. Queries use SQLite's JSON functions, e.g. `SELECT result ->> '$.pickup_date', count(*) FROM orders GROUP BY 1` (1M rows in about 1.5 s); add an expression index if one becomes hot.
- **Structural integrity only** (keys, NOT NULL, UNIQUE). Rules such as "quoted ⇔ no reason" are the application's promise and are not re-checked by the database.
- One run, one store: a temp file by default (deleted at exit), `--db <file>` to keep it (must not exist), `Store::in_memory()` for tests. `journal_mode=OFF`, `synchronous=OFF`, a transaction per 10,000 rows: a crashed run is rerun from line 1.
- Measurements: section 13, performance log.

## 11. Persistence (beyond spec)

Persisted state is a **write-only artifact**. Each run writes to a fresh `runs/<run_id>/`, and the engine never loads earlier runs, so output stays a pure function of the input.

The engine owns the ledger (single writer; the in-memory segment tree is the authority). Audit, analytics and ops read the `orders` table (`--db` keeps it), which is the integration contract. A network ledger service on the hot path was rejected: one round trip per sequential booking (1M × about 100 µs = 100 s) breaks the 60 s budget.

| Tier | Dedupe | Ledger | Persistence | Memory | Status |
| --- | --- | --- | --- | --- | --- |
| A | SQLite `orders` | in memory | the `orders` table: each order's first ask and result, in arrival order (`rowid`) | O(n) dedupe | built |
| B | fjall (LSM: memtable, Bloom filters, block cache) | in memory, mirrored to fjall | keyspaces `events`, `dedupe`, `ledger`, `meta`; one atomic batch per order; group commit about every 10K | bounded | **[open]** spike: 1M ids, time and peak RSS |

`meta` holds the data folder hash, input hash and engine version. It holds no timestamp, because the engine does not read the clock.

Audit by replay: an independent reader rebuilds the ledger from `orders` in `rowid` order and checks Σ booked(province or region, day) ≤ capacity, identical duplicate replays, and totals equal to pricing(input).

## 12. IO

- Read with `BufReader::read_line` into a reused `String`. Write with `BufWriter` into a reused `Vec<u8>`, using `itoa` and a hand-written writer with fixed key order.
- Flush when the input buffer is empty, before a read that may block. Bulk runs get full-buffer throughput, and interactive callers get each quote at once.
- Input is not memory-mapped: the spec asks for line-at-a-time processing, and the input may be a pipe.

### Copies per line

Goal: zero allocation in steady state, and no user-space copies of input bytes between the read buffer and the ids. The sample inputs contain no JSON escapes (Vietnamese is raw UTF-8), so borrowed strings work for every line.

| Step | Copy | Status |
| --- | --- | --- |
| kernel → read buffer (`read`) | 1 | stays (only mmap avoids it, rejected above) |
| read buffer → `String` (`read_line`) | 1 | removable, see below |
| JSON strings | none: `Cow<'a, str>` with `#[serde(borrow)]`, copies only if a string has escapes | zero-copy |
| numbers | none: `&'a RawValue` | zero-copy |
| name normalisation | none: char iterator; non-NFC input takes a rare copying fallback | zero-copy |
| `order_id` → dedupe arena | about 12 B | required: the id must outlive the reused buffer |
| quote → output buffer, output → kernel | 1 each | required: output bytes are produced |

**[decided]** Start with `read_line` into a reused `String`. That copy moves 231 MB in total for the 1M file, about 25 ms at memcpy speed, against an estimated 1 to 2 s run. Switch to parsing in place (`fill_buf` + `memchr`, with a small carry buffer for a line split across two fills) only if profiling shows the copy matters. The in-place version adds a split-line edge case and a final-line-without-newline case that both need tests.

## 13. Performance and determinism

| Concern | Measure |
| --- | --- |
| Allocation in the hot path | none in steady state, apart from dedupe growth past budget |
| Copies in the hot path | borrowed JSON fields and iterator normalisation; see "Copies per line" in section 12 |
| Hashing | fixed-seed hasher, never `RandomState` |
| Distances | precomputed matrix, O(1) per order |
| Dispatch | O(log D) per order (after the segment tree) |
| Overflow | never coerced: an input number or volume weight past `u64` stops the run (`NumberTooLargeError`, `WeightOverflowError`), `MoneyOverflowError` (fatal in `price`), load-time bounds for roads; plain operators elsewhere, `overflow-checks = true` in release (section 6) |
| Panics | only on a bug: clippy lints deny `unwrap`, `expect`, `panic!`; indexing by id is allowed, as every table covers every id (principle 9). `panic = "abort"` stays as a backstop. Date arithmetic is `checked`: a date past year 9999 is `OutOfCalendarError`, a `Result` that stops the run with that message (section 18) |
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

Not material (same within noise): `time::Date` instead of the hand-rolled calendar; the module regroup; saturating money.
Measurement trap: piping output into `cmp` added about 4 s of wall time; compare files afterwards instead.

### Parallelism in one process **[open: after measuring]**

Both pieces of state are **write-heavy and order-dependent**:

- Dedupe: every order does a lookup, and every new id (95% of the load file) does an insert.
- Ledger: every quoted order writes.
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

## 15. Build order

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

## 16. Testing

**Policy [decided]: types first, tests for what types cannot rule out.** The design is type-driven to keep the suite small. A test earns its place only for what the types and the flow cannot prevent: arithmetic and spec numbers, algorithms (shortest path, board lookup), parsing untrusted input, data that can still break a promise (`ceiling`, booking ends when room shrinks), and the flow end to end. Thin wrappers over a library are not tested (`calendar::next`, `Days::after` only call `time`).

**Test data is vendored [decided].** The integration tests read `quote-service/tests/spec/` (the challenge's `data/` and `worked-examples.json`, copied), never a folder outside the crate. The worked examples' answers hold only for that data, so the two are refreshed together.

**Plus one happy path [decided]**, as a tutorial for the next developer or agent: `process_prices_quotes_and_books_order_0001` in `quote-core/src/lib.rs`. It builds a two-province world with the real fees and fuel board and order-0001 from public constructors, the way `load` and the edge do, then runs `process`. One test, not one per stage: the stages are covered by it, by the arithmetic tests, and by the worked examples.

| Test | Covers |
| --- | --- |
| worked examples runner | every block of the vendored `tests/spec/worked-examples.json`, diffed line by line |
| AC-07 rule 1 | same pre-merger orders with the merger date moved far into the future: price fields identical |
| AC-07 rule 2 | old vs new address in two fresh runs: identical apart from `order_id` |
| a province fills up | 60 kg a day, three 25 kg orders |
| duplicate | repeated id with quoted and with rejected first outcomes; no capacity taken |
| non-direct route | Bình Phước ↔ Đồng Nai = 110 km, not 120 |
| number parsing | `1500`, `1500.0`, `1.5`, `"1500"`, `true`, `null`, `1e400`, negative, missing |
| check order | `quote-service/tests/check_order.rs`: one order per adjacent pair of reasons, each breaking two rules, expecting the first. It shows the order the typestate enforces, and covers what the types do not: both addresses per check, `from` before `to` |
| ledger | proptest: segment tree equals naive scan |
| determinism | run 1M twice: byte-identical output |
| load | 1M file under 60 s |
| thread count (if built) | 1 vs N threads: byte-identical output |


## 17. Open questions

1. Provinces with no mapping rows after the merger: identity old → new, checked against the post-merger capacity board?
2. Dedupe budget overflow: grow with a warning, or fail?
3. Tier B persistence: depends on the fjall spike.
4. Name normalisation: deferred (section 7).
5. WASM shell: stretch goal only.
6. `explain` mode (all problems to stderr): out of scope unless wanted.
7. `--threads N` pipeline: only if profiling shows the pure stage dominates.

## 18. Implementation notes (first cut)

What exists, all in the `quote-engine/` workspace at the repo root (section 3): `quote-core` (all of section 6), `quote-service` with a thin edge (exact-match names, strict numbers), the service (dedupe, booking, SQLite store; section 10) and `load.rs` (the core crate cannot reach `std::fs` through any dependency), and `quote-cli`. `../quote-engine/run.sh`, unit tests, and `cargo test -p quote-service --test worked_examples` (run in `quote-engine/`) (21/22; order-0002 waits for the normaliser and is listed as pending, so the test fails once it starts passing).

Measurements: section 13, performance log. Current default (SQLite temp file): 2.6 s, 6.6 MB peak RSS. The ledger is still a per-(province or region, day) `HashMap`; the segment tree comes in step 8.

### Units and money **[decided]**

- Units are **plain newtypes with a public field**, no operators: `Grams(pub u64)`, `Dong(pub u64)`, `Km(pub u32)`, `Days(pub u32)` (`quote-core/src/lib.rs`). `Percent` stays `u32` (a ratio, not a unit).
  - `Days` is a whole-day span, not `time::Duration` (seconds plus nanoseconds, can be negative). It meets a date in one place, `Days::after(date) -> Result<Date, OutOfCalendarError>`.
  - The signature checks the unit: passing a `Dong` where `Grams` is expected does not compile. This reverses an earlier choice of type aliases, which are names, not checks.
  - The body mixes on purpose: it unpacks (`let Grams(g) = ..`, or `Dong(base): Dong` in the parameter list), works on the numbers, checked where input or data can push them past their type, and repacks the result. Mixing units is visible where it happens.
  - No `Add`/`Mul` impls, so no saturation hidden in an operator, no `units.rs`, no macro. A generic `Quantity<U>` over `std::num::Saturating` and `derive_more` were considered; the first destructures badly, the second panics on overflow (`overflow-checks = true`) and adds a dependency to the core.
  - `Deref` to the inner number was rejected: it is for smart pointers, and it hides the unpacking.
- `uom` was rejected: integer storage keeps SI base units, so grams and cm truncate (1,500 g stored as 1 kg, 30 cm as 0 m); `f64` storage breaks "integers only"; it has no currency; and l × w × h / 5 → grams needs a density, which no longer reads like the spec.
- Money is checked, visibly at the call sites in `pricing.rs` (`checked_add`, `checked_mul`, the percentage split as `base / 100 × p + base % 100 × p / 100` so it needs no wider type); an overflow is `MoneyOverflowError`, never a saturated amount.
- Types that prove a step ran keep their field private and convert **one way** with `From`: `ChargeableGrams` → `Grams` (only `Parcel::chargeable` makes one), `RoundedTotal` → `Dong` (only `Price::total` makes one, so an unrounded total cannot be printed). Also private: ids, `Fitted`, `Terms`, `Route`.
- The volumetric divisor `5`, the fuel step `1,000` and the total step `1,000` are named constants: the spec fixes them and the data files do not hold them.
- Dates are `time::Date` directly (4 bytes, `Copy`), built with `default-features = false`: no `std`, so no `now()` to call, and the spec's "nothing reads the system clock" holds by construction. Hand-rolled calendar math was dropped: the engine needs only parse, format, next and add, and a well-used crate is cheaper to trust than our own algorithm. `jiff` was rejected because its day arithmetic goes through spans; `time` gives Julian day numbers (`to_julian_day`), which the segment tree can use as indexes. Known leniency: `time` accepts `+2025-06-30`; harmless, since the spec promises real `YYYY-MM-DD` dates.
- **Out of calendar [decided].** `Date` ends at year 9999, so stepping a day (`calendar::next`) and adding a span (`Days::after`) are checked and return `Result<Date, OutOfCalendarError>`. An earlier `Day(i64)` wrapper saturated instead, so the core could not fail and the error appeared only when printing; it was dropped as a hand-rolled type that hid where things actually go wrong. `OutOfCalendarError` is not a rejection (the spec has no such reason, and no real order gets there): `book` returns it (the run stops on it, so a promise that fails after capacity is taken leaves nothing anyone reads), the service turns it into an `io::Error`, and the run stops with "date past the end of the calendar". `Option` is right at the source (`checked_add`, one way to fail); `Result` is right where it becomes an error the caller must see.
- **Three dates, three types [decided].** The spec reads one order against three days (README 2.3): the order date (`created_at`) picks the terms, the price, the address edition and the TOO_HEAVY room; the pickup day is the first day from it on with room; the promised date is the pickup plus transit and extra days. Each is its own type, so none passes for another: `OrderDate` (public field: any parsed date is one) from the edge through `Fitted`; `PickupDate`, made only by `TakeCapacity::take`, the one place the meaning changes; `PromisedDeliveryDate`, made only by `PickupDate::promise`. The last two read as a `Date` (`From`), never the other way.
- No reference-data bundle in the core (section 4). Files follow the data layers and the spec's sections: `calendar.rs` (time), `geo.rs` (space), `edition.rs` (containers, one per drawing of the map), `rules.rs` (dated facts), `leg.rs`, `pricing.rs`, `dispatch.rs`.
- **Modules own stages, `lib.rs` chains them [decided].** Each module holds a stage's vocabulary and its stage function: `pricing::price` (`Shipment → Priced`), `dispatch::fit` (`Priced → Fitted`), `dispatch::book` (`Fitted → Booking`), all free functions of the same shape, `stage(inputs, previous) -> Result<Next, Err>`. `lib.rs` re-exports them and chains them in `process`. An earlier cut put `price` in `lib.rs`; it moved back so each stage sits with the private fields it builds and unpacks, and can be tested alone.
- Core modules form a chain, no cycles, each layer on the ones before: `lib.rs` (the story and shared vocabulary) ← `calendar`, `geo` (substrate) ← `edition` (containers) ← `leg`, `rules` ← `pricing` ← `dispatch`. Dated facts (`FuelBoard`, `DistanceRule`) live in `rules`; what pricing works on (`Parcel`, `Shipment`, `Route`) lives in `pricing`; `geo` is places and roads only; the address forms live in `edition`, and `Leg` in `leg`, with the lane it is made of.
- TOO_HEAVY is its own stage, `fit` → `Fitted`; `book` takes the `Fitted` and returns a `Booking`.
- The core has no date text. `YYYY-MM-DD` is a wire format, so parsing and printing live in `edge::text` (used by the edge, the loader and the writer). The core only compares, steps (`next`) and adds `Days`. Core tests use `time::macros::date!`, which checks dates at compile time.

### Where the code differs from the draft

| Draft | Code | Why |
| --- | --- | --- |
| `Vehicle::fuel()` | `FuelRule.fuel`, from `fees.json` | the data file holds the fuel type per vehicle (principle 4) |
| `Routing::vehicle(lane, fees, rules)` | private `Route { distance, vehicle, extra_days }`, from one branch of `route` | callers cannot pass the wrong rules, and the three values cannot disagree |
| `DistrictId` from a table | numbered per order by the edge (equal names → equal ids) | districts are not in the data; a global table would grow with the input |
| TOO_HEAVY inside `price` | its own stage, `fit`, after `price` | `price` needs no capacity (section 6) |
| overflowed price kept in `Priced`, raised by `quote` only for a parcel that fits | `price` fails with `NotPriced::MoneyOverflow` | the spec says nothing of overflow; a machine error must not hide behind TOO_HEAVY, and one broken fees file gave two answers (section 6) |
| `Priced` private | `pub`, opaque (fields `pub(super)`), consumed whole by `fit` | `fit` destructures the whole `Priced` and builds a `Fitted` with its own fields, so a new field must be used or dropped on purpose. `Terms`, `Shipment`, `Route`, `RoundedTotal`, `ChargeableGrams` stay fully private |
| `Era<L>`, `Shipment<L>`, `AnyShipment` | `Terms`, `Schedule<Edition>`, one `leg` per edition, `Shipment { leg, chargeable }` | the merger is data, not a core concept (section 5.3) |
| `Plan` → `Quote` (output record) | `Quote` (priced, ready) → `Booking` (with days) | two concerns: the order makes a quote, the capacity makes a booking (section 6) |
| `quote()` → `Quote`; `NotQuoted`; `OffBoardError` | `fit()` → `Fitted`; `NotFitted`; `NoCapacityError` | the stage prices nothing, it checks the parcel fits its room; and the spec's quote is our `Booking`, so no core type shares its name. A missing province or region has no capacity, not "off a board" |
| `Outcome::{Quoted, Rejected}` | `Result<Booking, Reason>` | the rejection is already the `Err` value everywhere else |
| `Fees { lanes: [LaneFee; 4], fuel: [FuelRule; 2] }` (order in a comment) | `Fees { blocks, lanes: Lanes, fuel: FuelRules, surcharge }`, `Lanes` holding one `Service { first_block_fee, per_extra_block_fee, vehicle, transit_days }` per lane | shaped like `fees.json`: one row per lane, named fields instead of array positions, looked up with an exhaustive `match`. An earlier cut split each row into two generic tables (`PerLane<Rate>`, `PerLane<Delivery>`) to keep money apart from delivery; the reader had to rebuild the table from three generic pieces, and only one four-arm `match` was shared |
| `Parcel { weight, dims: Option<Dims> }` | `Parcel::{WeightOnly, Measured}` | named cases instead of an `Option` |
| `PerProvince<T>`, `PerRegion<T>` (`PerId<K, T>` + an `Id` trait): one parallel column per fact | per edition: `province_of` by depot, `region_of` by province; `CapacityBoard { motorbike, truck }` keyed by `ProvinceId` and `RegionId` | each edition holds the facts it makes, keyed by the id they are about. `RoomKey` picks the board's column by id type, so a `RegionId` cannot reach the motorbike column |
| `Hub { Province, Region }`; `Hubs { boards, settled }` checked against editions and a depot list passed in, the editions passed again to `quote` and `book` | `Capacity { periods: Schedule<Period { edition, board }> }` | the spec's hub is a province or a region, so no third type; the editions the boards are checked against are the ones every lookup uses (section 4) |
| the edge's checks in one function, kept in order by care | `edge/checks.rs` typestate: `dated → located → measured → resolved` | the spec fixes the order and prints the first failure, so a reordering is a compile error |
| type aliases for units | `Grams`, `Dong`, `Km` newtypes | signatures check the unit (above) |
| `RefData::load` in core | `load.rs` shell | keeps file IO out of the core |
| `Calendar { fuel, merger, roads, road_rules }`; `Geo { provinces, km }` | `calendar` (time), `Geo` (roads between depots), `Schedule<Edition>` (one struct per edition), `Rulebook` (fees, fuel and roads `Schedule`s) | one layer per part: substrate, containers, facts (section 4). The merger was held twice (`Calendar`, `Hubs`) and compared twice; now once |
| `ProvinceId` for places and provinces; `Boundaries { merger, Vec<Province { region, merge_into }> }`, `AddressForm { Old, New }` | `Depot` (place) and `ProvinceId` (container); `Legacy`, `Wards2025`, `Edition` | the one-merger shape was spread over fields the compiler cannot see (a single date, a single hop, an `if`); a second redraw would compile half done. Now each edition is a type and a redraw breaks every site that must decide |
| `Timeline<T>` of `(Date, T)` tuples, `at`, `at_or_first`, `days`; `Rules`; `HubRoom`; `RoadRules` | `Schedule<T>` of `Effective<T> { from, value }`, `in_force`, `in_force_or_first`, `starts`; `Rulebook`; `CapacityBoard`; `DistanceRule` | named fields instead of `.0`/`.1`; the spec's "board" is the value, so the entry is not a board; "in force" is the spec's word; `Rulebook` → `Terms` reads as the terms a rulebook gives on a day, and frees "rules"; the distance rule is one rule |
| `Reason` in core (`outcome.rs`) | `edge/reason.rs` | the core makes three of the nine; the other six are edge checks |

### Known gaps in this cut

- Names: identity stub (section 7).
- serde rejects numbers beyond `f64` (`1e400`) as a malformed line, which ends the run. Planned fix: `&RawValue` (step 7).
- `mapping.csv` is split on commas, without CSV quoting.
