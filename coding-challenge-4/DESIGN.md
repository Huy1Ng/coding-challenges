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

**[decided]** Single process. All mutable state lives in one in-process component, `Dispatch` (section 10), created at the start of the run and dropped at the end.

### Beyond the spec

The spec asks for correct quotes, the listed tests, under 60 s for 1M orders, and a README. On top of that, this design sets out to show:

| Claim | How it is shown |
| --- | --- |
| Parse, don't validate | every check is a constructor that returns a more precise type (section 8) |
| Invalid states are unrepresentable | the type table in section 8; a wrong combination does not compile |
| Functional core | the core does no IO, reads no clock and holds no mutable state; CI greps for `std::fs` and `std::time` |
| One owner of state | `Dispatch` is the only mutable state; recording and booking happen in one method |
| Deterministic speed | shown and explained, not tested: bounded work per order (O(log D) booking, O(1) distance), timed on the 1M file |
| Deterministic memory | shown and explained, not tested: preallocated budget, no allocation per order in steady state, peak RSS on the 1M file |
| Types without the usual trade-off | readable, fast and not verbose at the same time; see section 2.1 |
| Zero-copy input | borrowed JSON fields and iterator normalisation (section 12) |
| Auditability | optional event log, write-only per run; an independent replay checks the ledger (section 11) |

## 2. Principles

1. **Parse, don't validate.** Every check is a constructor that returns a more precise type or a `Reason`. Nothing downstream checks again.
2. **Make invalid states unrepresentable.** Enums instead of flag and `Option` combinations. Private fields with smart constructors.
3. **Functional core, edge at the boundary.** The core works only on resolved domain values: ids, grams, days. Names, JSON and numbers from input are handled at the edge.
4. **Everything dated comes from data.** Fuel boards, capacity boards, the merger date and the roads date all come from files.
5. **Integers only.** Grams and dong are `u64`. Rounding happens only in the three places the spec names.
6. **One owner of state.** Dedupe and the ledger are the only mutable state, and both live in `Dispatch`.
7. **Data that varies is a struct. Behaviour that varies is a trait.** Traits only where two real implementations exist (`Scheme`, storage).

8. **A type earns its place.** Add a type only when it removes a bug we can name or a check that would otherwise repeat. Otherwise a plain function or field is enough.

Section 8 maps each principle to the types that uphold it, and lists the gaps.

### 2.1 Readable, fast and not verbose

A common belief is that strong typing costs verbosity, and that fast code costs readability. This design claims that in Rust, with a careful domain model, neither trade-off is large:

- **No runtime cost.** Newtypes (`Grams`, `ProvinceId`), enums (`Lane`, `Routing`), `PhantomData` labels and generics compile away. Types often make the code faster: dense integer ids instead of strings, small `Copy` values, and no repeated validation downstream.
- **Readable.** Types are spec words (`Lane`, `Era`, `Routing`, `Shipment`, `Dispatch`), and the composer reads like spec section 2.2, one line per step.
- **Not verbose.** Verbosity is the real cost of this style: newtype constructors and accessors, trait bounds, wrapper structs. Principle 8 keeps it in check. For example, the edge has no typestate struct per check; it is one function whose steps are ordered by data dependency, and the order inside a step is covered by tests.

How it is shown: side-by-side snippets in the README (one function with raw strings and `Option`s next to the typed version), the size of the core in lines, and the 1M timing.

## 3. Architecture

```
 line ─▶ Dispatch::submit(order_id, work)
           │
           ├─ id seen ──────────────────────────────────────────────▶ Replay(first outcome)  duplicate: true
           │
           └─ new id: run `work` (pure, no state)
                ┌──────────── EDGE (built second) ───────────────┐   ┌──────── CORE (built first) ────────┐
                │ RawOrder<'a>  serde, borrowed                  │   │                                    │
                │ InEffect      core call: NO_PRICE_BOARD        │   │ price: lane, route, vehicle,       │
                │ locate        UNKNOWN_PROVINCE, MISSING_DISTRICT│─▶│        base, surcharge, total      │
                │ measure       BAD_WEIGHT, BAD_DIMENSIONS       │   │        NO_ROUTE, TOO_HEAVY         │
                │ resolve       UNKNOWN_WARD, UNKNOWN_NEW_ADDRESS│   │ = Priced     (RefData, read-only)  │
                └────────────────────────────────────────────────┘   └─────────────────┬──────────────────┘
                                                                                       │
           ┌───────────────────────────────────────────────────────────────────────────┘
           ▼
         Dispatch: Ok(Priced) → Ledger::book (cannot fail) → Quoted;  Err(Reason) → Rejected
                   record outcome by id ─▶ Fresh(outcome)  duplicate: false
                                                   │
                                                   ▼
                                       stdout, events.jsonl (optional)
```

All nine rejections come from pure code. The core keeps the reasons that are **business rules** (NO_PRICE_BOARD, NO_ROUTE, TOO_HEAVY). The edge owns the reasons about **bad input**. The order of checks is orchestration: the edge calls `RefData::in_effect` first, then runs its own checks, then hands a `Shipment` to the core. `Dispatch` is the only stateful step, and it cannot reject anything.

Module layout (one binary crate):

```
quote-engine/src/          (repo root: ../quote-engine)
  main.rs          shell: args, file reading, stdin/stdout loop, flush policy
  core/
    day.rs         Day, civil date parse/format, Timeline<T>
    ref_data.rs    RefData, Fees, Geo, FuelBoards, Capacity, Roads; load-time checks
    era.rs         InEffect, Era<L>, Shipment<L>, AnyShipment
    scheme.rs      Scheme trait, Legacy, Merged
    lane.rs        lane()
    route.rs       shortest_km (Dijkstra), DistanceMatrix, Routing
    price.rs       chargeable, base_fee, surcharge, Total::round; price() composer, Priced
    ledger.rs      Ledger: per-hub segment tree, hub_on, book (infallible), Booking
    quote.rs       Quote = Priced + Booking
  edge/
    raw.rs         RawOrder<'a> (serde), number parsing
    name.rs        the one normalise function (identity stub first)
    gazetteer.rs   name → id tables, mapping indexes A and B
    build.rs       RawOrder → AnyShipment (locate, measure, resolve)
  run/
    outcome.rs     Outcome, Reason, output writer
    dispatch.rs    Dispatch { seen, ledger }, submit, Reply
    seen.rs        SeenIndex: order_id arena, HashTable, packed outcomes
    event.rs       EventSink, JsonlSink, NullSink
```

## 4. Reference data

`RefData` is the core's compiled, read-only view of the data folder. It holds ids, grams, dong and days, never names. It is built once at startup and passed as `&RefData`.

```rust
pub struct RefData {
    pub fees:     Fees,          // fees.json
    pub geo:      Geo,           // regions.json, provinces.json, mapping.csv (ids only)
    pub fuel:     FuelBoards,    // fuel-prices.json, Timeline<FuelBoard>
    pub capacity: Capacity,      // capacity.json, Timeline per hub
    pub merger:   Day,           // mapping.csv effective_from
    pub roads:    Roads,         // roads.json
}

pub struct Fees {
    pub blocks:    Blocks,                     // first_block_g, extra_block_g
    pub lanes:     EnumMap<Lane, LaneFee>,     // first_block, per_extra_block, vehicle, transit_days
    pub fuel:      EnumMap<Vehicle, FuelRule>, // fuel type, reference_price
    pub surcharge: SurchargeRule,              // percent_per_step, cap_percent
}

pub struct Geo {
    region_of: Box<[RegionId]>,    // by ProvinceId
    successor: Box<[ProvinceId]>,  // old → new province, identity for survivors
}

pub struct Roads {
    pub from:   Day,               // effective_from
    pub rules:  RoadRules,         // motorbike_max_km, extra_day_km (Copy)
    pub matrix: DistanceMatrix,    // depot × depot → Option<Km>, Dijkstra once per depot
}

#[derive(Clone, Copy)] pub struct FuelBoard { pub petrol: u32, pub diesel: u32 }
```

The edge keeps its own tables (`Gazetteer`: name → id, mapping indexes). They are not in `RefData`, because the core never needs names.

Each core function takes the smallest part it needs (`&Fees`, `&Geo`, `&Roads`). Only the composer `price` (and `Ledger::book`) sees the whole `&RefData`. Tests build the small parts by hand.

### Load-time checks

The spec's data promises are parsed once, so a bad data folder stops the engine at startup instead of producing wrong quotes:

- boards sorted and non-empty, one merger date on every mapping row
- capacity never decreases per hub; a merged hub is at least as large as each hub it absorbs
- after the merger, every successor hub is on the capacity board
- one depot per new ward (no split ward); no two roads join the same pair
- first capacity board is no later than the first fuel board

## 5. Eras, schemes and shipments

### 5.1 Two address schemes

```rust
pub trait Scheme: Copy {
    type Locality: Eq + Copy;          // what LOCAL compares
    fn province(&self) -> ProvinceId;
    fn locality(&self) -> Self::Locality;
    fn depot(&self) -> ProvinceId;     // always an old province, for routing
}

#[derive(Clone, Copy)]
pub struct Legacy { province: ProvinceId, district: DistrictId }               // depot = province
#[derive(Clone, Copy)]
pub struct Merged { province: ProvinceId, ward: WardId, depot: ProvinceId }
```

| Era | `province` | `locality` | `depot` |
| --- | --- | --- | --- |
| before merger | old province | `DistrictId` | old province |
| after, old-format input | new province (mapping) | `WardId` (new ward) | old province |
| after, new-format input | new province | `WardId` | old province of that ward (mapping) |

### 5.2 Why one order never mixes schemes

The *input format* can be mixed (spec 2.4: "One order may mix the two formats"). The *scheme* cannot. The order date picks it for both ends.

| Order date | `from` input | `to` input | Result |
| --- | --- | --- | --- |
| before merger | old | old | `Shipment<Legacy>` |
| before merger | old or new | new | MISSING_DISTRICT (AC-06.3) |
| on/after merger | old | old | both converted → `Shipment<Merged>` |
| on/after merger | old | new | `from` converted → `Shipment<Merged>` |
| on/after merger | new | new | `Shipment<Merged>` |

Mixing schemes would also be broken functionally:

- Province: Bình Dương (old) compared with Hồ Chí Minh (new) on 07-07 gives SAME_REGION and a truck, instead of SAME_PROVINCE and a motorbike (36,000 instead of 26,000). This breaks AC-07 rule 2.
- Locality: `District("1")` compared with `Ward("sài gòn")` has no answer.
- Conversion only works one way. Old → new is total for mapped addresses. New → old is lossy (Tân Hưng ← Tân Phong + Tân Quy), and the spec promises only one old *province* per new ward, not one district.

### 5.3 Era: the date and the scheme travel together

`InEffect` is what applies on one order date. Which variant you get depends on the date, and it is the only way to obtain an `Era<L>`:

```rust
pub enum InEffect {
    Legacy(Era<Legacy>),   // day < merger
    Merged(Era<Merged>),   // day >= merger
}

pub struct Era<L: Scheme> {
    day:     Day,
    fuel:    FuelBoard,          // board for `day`, copied (two u32)
    by_road: Option<RoadRules>,  // Some if day >= roads.from, copied
    scheme:  PhantomData<L>,     // a type label only, no data
}

impl RefData {
    pub fn in_effect(&self, day: Day) -> Result<InEffect, Rejection>;   // NO_PRICE_BOARD
}

impl<L: Scheme> Era<L> {
    pub fn shipment(self, from: L, to: L, parcel: Parcel) -> Shipment<L>;
}

pub struct Shipment<L: Scheme> { era: Era<L>, from: L, to: L, parcel: Parcel }

pub enum AnyShipment { Legacy(Shipment<Legacy>), Merged(Shipment<Merged>) }
```

`Era<Legacy>` and `Era<Merged>` share one definition but are two different types. `L` is only a label. That gives these guarantees:

- `Era` has private fields, so only `in_effect` creates one, and it picks the label from the date. **An `Era<Legacy>` dated 07-07 cannot exist.**
- `Era<Legacy>::shipment` accepts only `Legacy` addresses. A shipment's scheme therefore always matches its date.
- The day is stored once, in the era. `Shipment` has no second `day` field to disagree with.

Without this, the bug compiles:

```rust
let rules = ref_data.rules_for(day_07_07);              // says "merged"
let s = Shipment::<Legacy> { from: bd, to: hcm, .. };   // built separately, old scheme
price(&rules, &s);   // prices Bình Dương → Hồ Chí Minh as SAME_REGION on 07-07: wrong
```

With it, the edge can only write:

```rust
match ref_data.in_effect(day)? {
    InEffect::Legacy(era) => AnyShipment::Legacy(era.shipment(legacy(from)?, legacy(to)?, parcel)),
    InEffect::Merged(era) => AnyShipment::Merged(era.shipment(merged(from)?, merged(to)?, parcel)),
}
```

`AnyShipment` is the only place the era is matched. Every core function is generic over `L` and written once.

### 5.4 Routing: only the era decides

```rust
pub struct Routing(Mode);                // private field: cannot be built outside route.rs
enum Mode { ByLane, ByRoad(Km) }

impl Routing {
    pub fn km(&self) -> Option<Km>;                        // distance_km in the output
    pub fn vehicle(&self, lane: Lane, fees: &Fees, rules: Option<RoadRules>) -> Vehicle;
    pub fn extra_days(&self, rules: Option<RoadRules>) -> u32;
}

impl<L: Scheme> Era<L> {
    pub fn route(&self, roads: &Roads, from: &L, to: &L) -> Result<Routing, Rejection>;  // NO_ROUTE
}
```

A plain `pub enum Routing { ByLane, ByRoad { km } }` would let any code write `Routing::ByLane` for an order dated after the roads date. That would pick the vehicle from the lane and drop the extra days. Rust cannot make single enum variants private, so the enum is wrapped in a struct with a private field. Code can still read `km()`, but only `Era::route` can create a `Routing`, and it chooses `ByLane` or `ByRoad` from `by_road`.

### 5.5 Lifetimes

Core types have **no lifetime parameters**. Everything they hold is owned and small (`Copy` ids, numbers, `FuelBoard`, `RoadRules`). The distance matrix and fee tables are passed as `&RefData` / `&Roads` arguments, not stored in values.

Only the edge borrows: `RawOrder<'a>` points into the current input line, so strings are not copied. It lives for one loop iteration and is gone before the core runs, because the core receives ids, not strings.

## 6. Core

```rust
fn lane<L: Scheme>(geo: &Geo, a: &L, b: &L) -> Lane {
    if a.province() != b.province() {
        return if geo.region(a.province()) == geo.region(b.province()) { Lane::SameRegion } else { Lane::CrossRegion };
    }
    if a.locality() == b.locality() { Lane::Local } else { Lane::SameProvince }
}

fn chargeable(p: &Parcel) -> Grams;                                     // max(weight, ceil(l*w*h / 5))
fn base_fee(fee: &LaneFee, blocks: &Blocks, g: Grams) -> Base;          // first + started extra blocks
fn surcharge(base: Base, price: u32, rule: &FuelRule, s: &SurchargeRule) -> Surcharge;  // floor
impl Total { fn round(base: Base, s: Surcharge) -> Total; }             // half up to 1,000

/// Pure: no state. Everything an order needs before it takes capacity.
pub struct Priced {                     // private fields; only price() builds one
    lane: Lane, routing: Routing, vehicle: Vehicle, origin_hub: HubOrigin, day: Day,
    chargeable: Grams, base: Base, surcharge: Surcharge, total: Total, transit_days: u32,
}

pub fn price<L: Scheme>(rd: &RefData, s: &Shipment<L>) -> Result<Priced, Rejection> {
    let lane      = lane(&rd.geo, &s.from, &s.to);
    let routing   = s.era.route(&rd.roads, &s.from, &s.to)?;            // NO_ROUTE
    let vehicle   = routing.vehicle(lane, &rd.fees, s.era.by_road);
    let g         = chargeable(&s.parcel);
    let base      = base_fee(rd.fees.lane(lane), &rd.fees.blocks, g);
    let surcharge = surcharge(base, s.era.fuel.price(vehicle.fuel()), rd.fees.fuel(vehicle), &rd.fees.surcharge);
    let total     = Total::round(base, surcharge);
    let hub       = hub_on(rd, vehicle, &s.from, s.era.day);
    if g > rd.capacity.at(hub, s.era.day) { return Err(Rejection::TooHeavy); }   // last check
    Ok(Priced { lane, routing, vehicle, origin_hub: HubOrigin::of(&s.from), day: s.era.day,
                chargeable: g, base, surcharge, total, transit_days: rd.fees.lane(lane).transit_days })
}

impl Ledger {
    /// Cannot fail: `Priced` proves g <= capacity on the order date, and capacity never decreases.
    pub fn book(&mut self, rd: &RefData, p: &Priced) -> Booking;
}

impl Quote {
    pub fn new(p: Priced, b: Booking, rd: &RefData) -> Quote;   // promised = pickup + transit + extra days
}
```

Fuel is looked up with the order date (it lives in the era). TOO_HEAVY uses capacity on the order date and needs only `RefData`, so it is pure and sits in `price`, still the last check. The pickup search uses capacity on later days and runs in `book`.

Because `price` is pure, the whole pipeline up to `Priced` holds no state. `Ledger::book` has no failure mode, so the stateful part of the program cannot reject anything.

### Rejections are values, not errors

```rust
pub enum Rejection { NoPriceBoard, NoRoute, TooHeavy }     // what the core can produce

pub enum Reason {                                           // all nine, in spec check order
    NoPriceBoard, UnknownProvince, MissingDistrict, BadWeight, BadDimensions,
    UnknownWard, UnknownNewAddress, NoRoute, TooHeavy,
}
impl From<Rejection> for Reason { /* one arm per variant */ }
```

`Rejection` sits in the `Err` slot of `Result` so that `?` short-circuits the chain, the same pattern as `std::sync::mpsc::TryRecvError::Empty`. It is a business answer, not a failure: it becomes a normal output line and the run continues. Because the core returns `Rejection` and not `Reason`, it cannot produce an edge reason such as UNKNOWN_WARD.

Three kinds of "not ok" are kept apart:

| Kind | Type | Effect |
| --- | --- | --- |
| rejection (business answer) | `Rejection`, `Reason` | rejected output line, run continues |
| bad reference data | `LoadError` | engine refuses to start, exit 1 |
| IO fault | `io::Error` | run stops, exit 1 |

`Dispatch` converts the result once into `Outcome::{Quoted, Rejected}`, which it stores by `order_id` and the writer prints.

## 7. Edge

| Step | Builds | Fails with |
| --- | --- | --- |
| serde | `RawOrder<'a>`; weight and dims kept as `&RawValue` | never (input JSON is valid by spec) |
| `RefData::in_effect` (core) | `InEffect` | NO_PRICE_BOARD |
| locate (both addresses per check) | `ProvinceId`s; before the merger also `DistrictId`s | UNKNOWN_PROVINCE, then MISSING_DISTRICT |
| measure | `Parcel` | BAD_WEIGHT, then BAD_DIMENSIONS |
| resolve (`from`, then `to`) | `Legacy` / `Merged` | UNKNOWN_WARD / UNKNOWN_NEW_ADDRESS |
| `Era::shipment` | `AnyShipment` | cannot fail |

```rust
fn parcel(raw: &RawOrder) -> Result<Parcel, Reason>;   // Grams::parse, Dims::parse
```

`Grams::parse(&RawValue)` is the only code that knows `1500` and `1500.0` are fine and `1.5`, `"1500"`, `true`, `null`, `1e400`, negatives and missing values are not.

`Dispatch::submit` checks the `order_id` before any of this runs. A duplicate never reaches the edge, so `RawOrder` must never fail on the body: only `order_id` is needed to decide.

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
| startup | `RefData::load` | data promises (section 4) |
| edge | serde → `RawOrder` | JSON shape |
| core | `RefData::in_effect` → `InEffect` | a fuel board exists, and so a capacity board |
| edge | province lookup → `ProvinceId` | province exists |
| edge | locate → `Legacy` address | district present before the merger |
| edge | `Grams::parse`, `Dims::parse` → `Parcel` | positive whole numbers, three dims or none |
| edge | resolve → `Merged` | address is a mapping row |
| core | `Era::route` → `Routing` | a route exists |
| core | `price` → `Priced` | parcel fits the hub on the order date, so booking cannot fail |
| state | `Ledger::book` → `Booking` | capacity was found and taken |

### Invalid states unrepresentable

| Invalid state | Ruled out by |
| --- | --- |
| one or two dimensions | `Parcel { weight: Grams, dims: Option<Dims> }`, `Dims` needs all three |
| zero, negative or fractional weight | `Grams(NonZeroU64)`, private |
| `from` and `to` in different schemes | `Shipment<L>`: one `L` for both |
| a scheme that does not match the date | `Era<L>` only from `in_effect`; `Shipment<L>` only from `Era<L>` |
| comparing a district with a ward | `L::Locality` is one type per scheme |
| pre-merger code reading a ward | `Legacy` has no ward field |
| `distance_km` set but vehicle from lane | `Routing` built only by `Era::route` |
| motorbike on diesel | no fuel field; `Vehicle::fuel()` |
| unrounded total printed | `Total` only from `Total::round` |
| quote without capacity taken | `Quote` only from `Priced` + `Booking`; `Booking` only from `Ledger::book` |
| booking a parcel that never fits | `Priced` only from `price`, which rejects TOO_HEAVY |
| booked but not recorded, or recorded but not booked | both happen inside `Dispatch::submit`, the only path |
| duplicate taking capacity | `submit` returns the stored outcome without running the work |
| half-filled quote | `Outcome::{Quoted, Rejected}` |
| stored outcome marked duplicate | `duplicate` is a write-time flag |

### Gaps

1. Some guarantees are runtime invariants: infallible booking (capacity never decreases, plus the TOO_HEAVY check in `price`) and successor hubs being on the board. They are parsed once in `RefData::load`, and the code relies on them with `expect("guaranteed by RefData::load")`.
2. Order *within* a step is discipline: both addresses per input check, `from` before `to` in the mapping group. Covered by one test per adjacent reason pair.
3. Ids from two `RefData` instances could be mixed. There is one per process, so ids are not branded.
4. Names are an identity stub until normalisation is designed.

## 9. Ledger

```
hub_on(day) = motorbike ? (day >= merger ? successor(origin.province) : origin.province)
            : region(origin.province)
TOO_HEAVY   if g > capacity(hub_on(order day), order day)      checked in price(), pure
pickup      = first day d >= order day with remaining(hub_on(d), d) >= g      in book()
```

For a `Merged` origin, `successor` is identity, so the same rule covers both schemes.

- **Per-hub max segment tree** of remaining grams by day. "First day ≥ d with remaining ≥ g" is O(log D). A linear scan is O(n²) on adversarial input (capacity close to parcel weight). **[decided]** Hand-rolled (about 50 lines, iterative), tested against a naive scan with proptest. Build order: naive scan first, then the tree.
- The tree grows by doubling and fills new days lazily from `Capacity`.
- The hub can change during a search at the merger date (Bình Dương → Hồ Chí Minh). `hub_on` is constant within each era, so a search covers at most two trees.
- Termination: capacity never decreases and TOO_HEAVY rules out `g > cap(order day)`, so a day with room always exists. The horizon is at most `order day + n` days.

## 10. Dispatch: dedupe and ledger together

Dedupe and the ledger share one invariant, so they have one owner:

> Each `order_id` maps to exactly one outcome, and capacity is taken if and only if that first outcome is a quote.

Split across two components, this could break (booked but not recorded, so a later duplicate books again). In one method it holds by construction. The stored answer is also what booking produced, so the two are views of one history, which matches the event log in section 11.

```rust
pub struct Dispatch {            // the only mutable state in the program
    seen:   SeenIndex,           // order_id → first Outcome
    ledger: Ledger,              // per-hub segment trees
}

pub enum Reply<'a> { Fresh(&'a Outcome), Replay(&'a Outcome) }   // Replay prints duplicate: true

impl Dispatch {
    pub fn submit(&mut self, rd: &RefData, id: &str,
                  work: impl FnOnce() -> Result<Priced, Reason>) -> Reply<'_> {
        // id seen → Replay(stored); `work` never runs: no parsing, no pricing, no capacity
        // new id  → Ok(priced) → ledger.book → Outcome::Quoted
        //           Err(reason)              → Outcome::Rejected
        //           store under id → Fresh
    }
}
```

The closure serves both execution modes. Single-threaded, `work` does the parsing and pricing lazily, so duplicates skip it. In the parallel pipeline (section 13), `work` returns a result a worker already computed.

- Spec: a repeated `order_id` in the same run replays its first line with `duplicate: true`. Rejected orders count. Duplicates take no capacity, even if the rest of the order differs.
- Replay cannot be recomputed, because the ledger has moved since. The first outcome must be stored.
- Exact dedupe needs Ω(n) memory (membership lower bound). Constant memory with exact answers is impossible in RAM.

This only works in one process. At scale, dedupe partitions by `order_id` and the ledger by hub component, and a duplicate with a different body can belong to a different hub. The two must then split into stages (section 14).

`SeenIndex` **[decided]**:

| Part | Layout | Size |
| --- | --- | --- |
| ids | one `String` arena | about 12 B per id |
| index | `hashbrown::HashTable<u32>`, fixed-seed hasher | about 5 B per id |
| outcomes | packed `Outcome` | about 28 B per id |

That is about 45 MB per 1M orders. It is preallocated from a budget (`--max-orders`). **[open]** Past the budget: grow with a warning on stderr (preferred), or fail.

## 11. Persistence (beyond spec)

Persisted state is a **write-only artifact**. Each run writes to a fresh `runs/<run_id>/`, and the engine never loads earlier runs, so output stays a pure function of the input.

The engine owns the ledger (single writer; the in-memory segment tree is the authority). Audit, analytics and ops read the **event log**, which is the integration contract. A network ledger service on the hot path was rejected: one round trip per sequential booking (1M × about 100 µs = 100 s) breaks the 60 s budget.

| Tier | Dedupe | Ledger | Persistence | Memory | Status |
| --- | --- | --- | --- | --- | --- |
| A | `SeenIndex` | in memory | append-only `events.jsonl`, one event per `submit` (seq, raw line, outcome, hub, pickup) | O(n) dedupe | **[decided]** build first |
| B | fjall (LSM: memtable, Bloom filters, block cache) | in memory, mirrored to fjall | keyspaces `events`, `dedupe`, `ledger`, `meta`; one atomic batch per order; group commit about every 10K | bounded | **[open]** spike: 1M ids, time and peak RSS |

`meta` holds the data folder hash, input hash and engine version. It holds no timestamp, because the engine does not read the clock.

Audit by replay: an independent reader rebuilds the ledger from events and checks Σ booked(hub, day) ≤ capacity, identical duplicate replays, and totals equal to pricing(input).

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
| Dispatch | O(log D) per order |
| Overflow | `checked_*` / `u128` on untrusted arithmetic, so huge input becomes TOO_HEAVY. `overflow-checks = true` in release |
| Panics | `panic = "abort"`. No `unwrap` on input-derived values |
| Measurement | shown, not tested: wall-clock time and peak RSS (`/usr/bin/time -l`) for the 1M file, written up in the README |
| Unsafe | `#![forbid(unsafe_code)]` |

Estimate: 1M lines (about 250 MB of JSON) in 1 to 2 s single-threaded.

### Parallelism in one process **[open: after measuring]**

Both pieces of state are **write-heavy and order-dependent**:

- Dedupe: every order does a lookup, and every new id (95% of the load file) does an insert.
- Ledger: every quoted order writes.
- Both must follow arrival order. The first copy of an id wins, and first-fit capacity goes to the earlier order. A lock gives mutual exclusion, not ordering: two workers racing on a lock can let the later order win, which changes the output.

So locks on shared state are the wrong tool. Instead, the state gets a single owner and only the pure work runs in parallel:

```
reader ──(seq, batch of ~4K lines)──▶ worker pool ──(seq, Priced | Reason)──▶ reorder buffer ──▶ Dispatch ──▶ writer
         assigns seq                   parse, edge, in_effect,                releases batches    submit(id, || result)
                                       route, price (pure, &RefData)          in seq order        (one owner, no locks)
```

- `RefData` is shared read-only (`Arc` or a scoped borrow). Workers take no locks at all; channels are the only synchronisation.
- Workers price duplicates speculatively, and `Dispatch` ignores those results. That wastes about 5% of the work.
- The reorder buffer makes output byte-identical for any thread count. Channel capacity bounds the number of batches in flight, so memory stays bounded.
- Expected gain (Amdahl): the stateful part is about 100 ns per order (about 0.1 s per 1M) and the pure part dominates, so 8 cores give roughly 3 to 5 times, taking an estimated 1 to 2 s down to about 0.3 to 0.5 s.
- Cost: thread scheduling adds timing jitter, which works against deterministic speed. Threads, not processes: processes would need IPC and serialisation of every `Priced`.

Decision: build single-threaded first and profile. Add `--threads N` only if the pure stage dominates. It lives entirely in `run/`; the core does not change.

## 14. Scale answer (20M orders, several machines)

- **Parallel:** everything up to pricing. Pure, stateless workers.
- **Ordered:** dedupe (per `order_id`) and dispatch (per **hub component**, in global arrival order). A hub component is an old hub joined with the hub it merges into, for example {Bình Dương, Hồ Chí Minh}, plus one per truck region.
- **`Dispatch` splits in two.** In one process it owns both, but across machines the partition keys differ: a duplicate may carry a different body and so a different hub. Stage 1 partitions by `order_id` and decides first-seen. Stage 2 partitions by hub component and books. Replays join back to stage 2's outcome.
- **State:** a partitioned log with a materialised view per partition. Ingestion assigns `seq`, which is itself state.
- **Why coordination remains:** capacity is non-monotonic (CALM theorem), so it cannot be coordination-free and exact.
- **Bottleneck:** the Hồ Chí Minh component. Stay exact with speculative prefix sums per hub-day (commit everything before the first overflow in parallel), or relax to capacity quotas per worker if the business accepts approximate first-fit.

## 15. Build order

Each step ends with green tests.

| Step | Build | Verified by |
| --- | --- | --- |
| 1 | `Day`, `Timeline`, `RefData` from data files (exact-string interning) | unit tests, load-time checks |
| 2 | pricing functions | spec 2.2 tables, worked-example numbers |
| 3 | `lane`, Dijkstra, `DistanceMatrix`, `Routing` | 110 km route, NO_ROUTE |
| 4 | `Ledger` (naive scan, infallible `book`) and `hub_on` | 60 kg hub; Bình Dương → Hồ Chí Minh slip (0016/0017) |
| 5 | `InEffect`, `Era`, `Shipment`, `price`, `Quote` | worked examples as hand-built typed shipments, no JSON |
| 6 | thin edge: JSON with strict integers, identity names, mapping lookup | worked examples end to end: 21/22 |
| 7 | real normaliser, `RawValue` number parser, all reasons in order | 22/22, edge-case tables |
| 8 | `Dispatch` + `SeenIndex`, IO loop, segment tree, events.jsonl | 1M load under 60 s, determinism |

## 16. Testing

| Test | Covers |
| --- | --- |
| worked examples runner | all 22 examples, diffed line by line |
| AC-07 rule 1 | same pre-merger orders with the merger date moved far into the future: price fields identical |
| AC-07 rule 2 | old vs new address in two fresh runs: identical apart from `order_id` |
| hub fills up | 60 kg hub, three 25 kg orders |
| duplicate | repeated id with quoted and with rejected first outcomes; no capacity taken |
| non-direct route | Bình Phước ↔ Đồng Nai = 110 km, not 120 |
| number parsing | `1500`, `1500.0`, `1.5`, `"1500"`, `true`, `null`, `1e400`, negative, missing |
| check order | one test per adjacent reason pair, including the `from`/`to` mapping cases |
| ledger | proptest: segment tree equals naive scan |
| determinism | run 1M twice: byte-identical output |
| load | 1M file under 60 s |
| thread count (if built) | 1 vs N threads: byte-identical output |


## 17. Open questions

1. Provinces with no mapping rows after the merger: identity old → new, checked against the post-merger capacity hubs?
2. Dedupe budget overflow: grow with a warning, or fail?
3. Tier B persistence: depends on the fjall spike.
4. Name normalisation: deferred (section 7).
5. WASM shell: stretch goal only.
6. `explain` mode (all problems to stderr): out of scope unless wanted.
7. `--threads N` pipeline: only if profiling shows the pure stage dominates.

## 18. Implementation notes (first cut)

What exists, all in `quote-engine/` at the repo root: `src/core` (all of section 6), a thin `src/edge` (exact-match names, strict numbers), `src/run` (`Dispatch` with a plain `HashMap`, writer), `src/load.rs` (the shell that reads the data folder; the core stays free of `std::fs`). `../quote-engine/run.sh`, unit tests, and `cargo test --test worked_examples` (run in `quote-engine/`) (21/22; order-0002 waits for the normaliser and is listed as pending, so the test fails once it starts passing).

First measurement, 1M load file: 1.6 s wall, 358 MB peak RSS (`/usr/bin/time -l`). Memory is the plain `HashMap<String, Outcome>` and the per-(hub, day) `HashMap` ledger; step 8 replaces both.

### Units and money **[decided]**

- Own newtypes: `Grams(u64)`, `Km(u32)`, `Dong(u64)`, `Percent(u32)`, `Day(i32)`, `Days(u32)`. `uom` was rejected because its integer storage truncates (1,500 g stored as 1 kg).
- A unit says what a number counts, not that it is valid, so unit fields are public. Proofs live in the types that need them: `Parcel` holds a `NonZeroU64` weight and `Dims` holds three.
- `Base` and `Surcharge` merged into `Dong`. Operators only where the spec does arithmetic: `Dong * u64` (blocks), `Dong * Percent` (rounds down), `Day + Days`.
- `Rounded<M>` with a private field, built only by `Dong::round_half_up(step)`; `type Total = Rounded<Dong>`. It is a wrapper, not a trait, because "rounded" is a fact about a value, and any type could implement a trait.
- The volumetric divisor `5`, the fuel step `1,000` and the total step `1,000` are named constants: the spec fixes them and the data files do not hold them.
- `Day` is hand-rolled (Hinnant's civil algorithms, about 40 lines) rather than `jiff`: the engine only needs parse, format, next and add.

### Where the code differs from the draft

| Draft | Code | Why |
| --- | --- | --- |
| `Vehicle::fuel()` | `FuelRule.fuel`, from `fees.json` | the data file holds the fuel type per vehicle (principle 4) |
| `Routing::vehicle(lane, fees, rules)` | `Mode::ByRoad { km, rules }`; `vehicle(by_lane)`, `extra_days()` | the rules travel with the mode, so callers cannot pass the wrong ones |
| `DistrictId` from a table | numbered per order by the edge (equal names → equal ids) | districts are not in the data; a global table would be mutable state |
| TOO_HEAVY after the fees | checked before the fee arithmetic, still returned last | only NO_ROUTE comes before it in the core, and the fees then work on a weight bounded by capacity, so they cannot overflow |
| `Priced`, `Booking` private | `pub(super)` fields | the boundary that matters is "only `core` builds them"; `Era`, `Shipment`, `Routing`, `Quote`, `Rounded` stay fully private |
| `RefData::load` in core | `load.rs` shell | keeps file IO out of the core |

### Known gaps in this cut

- Names: identity stub (section 7).
- serde rejects numbers beyond `f64` (`1e400`) as a malformed line, which ends the run. Planned fix: `&RawValue` (step 7).
- Load-time checks still missing: capacity monotonic per hub, merged hub ≥ absorbed hubs, successor hubs on the post-merger board. Today a hub missing from a board panics with a "data promise" message.
- `mapping.csv` is split on commas, without CSV quoting.
