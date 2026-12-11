# [Challenge 4] Huy Nguyen - All You Need Are Types

## Solution Overview

A quote engine written in Rust. Rust is too well known for its blazing performance: the engine quotes 1M orders in about 4s and 20M in about 80s. In this submission I want to show off the side of Rust that outsiders overlook and insiders love: a type system expressive enough to make whole classes of errors impossible at runtime.

Example:

```bash
$ echo '{"order_id": "sale-0000002", "created_at": "2025-11-11", "weight_g": 2870, "from": {"ward": "Sài Gòn", "province": "Hồ Chí Minh"}, "to": {"ward": "Tân Phú", "district": "Đồng Xoài", "province": "Bình Phước"}}' | ./run.sh ../coding-challenge-4/data
{"order_id": "sale-0000002", "status": "quoted", "lane": "SAME_REGION", "chargeable_g": 2870, "base": 50000, "surcharge": 3000, "total": 53000, "distance_km": 115, "pickup_date": "2025-11-11", "promised_date": "2025-11-13", "duplicate": false, "reason": null}
```

## Key Design Decisions

### Invalid states are unrepresentable

- **Domain rules are types.** Motorbikes leave from the province hub and trucks from the region hub. That rule is written as a type, so a truck leaving from a province hub cannot be built:

  ```rust
  pub enum Hub {
      Motorbike(Province),
      Truck(Region),
  }
  ```

- **Typestate: the only way through.** Each stage takes the previous stage's type, and only that stage makes the next one: `Order → Checked → Routed → Fitted → Priced → Quote`. Outside the core, a step cannot be skipped or reordered: `price` cannot receive an order that was never checked. Each stage consumes its input, so the compiler rejects using it again (no double quote). Reference data (fees, fuel prices, capacity) is only borrowed, never mutated, so no invalid state can leak in.

### Parse, don't validate

- **Smart constructors.** A type's only constructor does the check, and the type carries the proof, so downstream functions rely on it without checking again. The simplest example is `NonZeroU64`: a weight is one, so nothing divides by zero. `Price::new` checks that base plus surcharge fits, so `Price::total` cannot overflow:

  ```rust
  pub fn new(base: Dong, surcharge: Dong) -> Result<Self, MoneyOverflowError> {
      let (Dong(b), Dong(s)) = (base, surcharge);
      b.checked_add(s).and_then(|sum| sum.checked_add(TOTAL_STEP / 2)).ok_or(MoneyOverflowError)?;
      Ok(Price { base, surcharge })
  }
  ```

- **Parse at the edge, refine inward.** Input is parsed into domain types at the edge: `Address` (old or new format), `Field` (absent, invalid or positive), units such as `Grams`, `Dong`, `Km`, `Days`, so a weight cannot be passed where money is expected. Deeper in the core, types get stronger: `ChargeableGrams` can only come from `Parcel::chargeable`, so no raw weight is ever charged by mistake.
- **No null.** No billion-dollar mistake: a value that may be missing has its own type, `Option<T>`, and the compiler forces the miss to be handled (UNKNOWN_PROVINCE, UNKNOWN_WARD, …). The core mostly works with plain `T`, which keeps the mental model simple.

### Functional core, I/O at the edge

- The core (`quote-core`) is pure: no I/O, no clock. Only `dispatch` takes `&mut Hubs`, so the signature says which step changes state. The service (`quote-service`) owns parsing, the data folder, the duplicate record (SQLite) and output. The same engine also runs in the browser (`quote-wasm`).
- Errors are values, returned to the caller. The signature is the full list of what can go wrong:

  ```rust
  pub fn chargeable(self) -> Result<ChargeableGrams, WeightOverflowError>
  ```

  The core has two ways to say no: a `Rejection` (TOO_HEAVY, NO_ROUTE, …) is a normal answer and is printed; an `UnanswerableError` (a price past `u64`, a date past the calendar) means no answer would be right. `unwrap`, `expect` and `panic!` are denied by lint outside tests.

## Technologies & Tools

- Language: Rust
- Key libraries: `time` (dates), `serde` / `serde_json` / `csv` (input), `rusqlite` (duplicate record), `clap` (CLI), `anyhow` (edge errors), `wasm-bindgen`, `proptest` (tests)
- AI tools used: Claude Code

## How to Run

```sh
./run.sh ../coding-challenge-4/data < orders.jsonl > results.jsonl

# the 1M load file
gzip -dc ../coding-challenge-4/load/orders-1m.jsonl.gz | ./run.sh ../coding-challenge-4/load/data > results.jsonl
```

### In the browser (wasm)

The same engine compiled to WebAssembly, as one HTML file with `coding-challenge-4/data` baked in. Fill in the form or paste a JSON line, press Send, and read the output line. Orders are kept in memory for the page only; Reset starts from empty hubs.

```sh
# once: the wasm target and the wasm-bindgen CLI at the version in Cargo.lock
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130

quote-wasm/build.sh                  # writes quote-wasm/dist/quote-engine.html (needs python3)
open quote-wasm/dist/quote-engine.html   # opens from disk, no server needed
```

Unlike the CLI, the page does not stop at a bad line: it shows the error and takes the next one.

## How to Test

```sh
cargo test                                           # everything
cargo test -p quote-service --test worked_examples   # examples/worked-examples.json, line by line
scripts/test_stress.sh                               # timing on the load file and generated stress cases
cd quote-wasm/e2e && uv run playwright install && uv run pytest   # the wasm page in Chromium, Firefox, WebKit (after build.sh)
```

Types remove a class of tests (impossible combinations, null checks, unit mix-ups, skipped steps, double booking). The tests left cover what types cannot: values and arithmetic, which rejection wins, shortest route, first day with room, duplicates.

## Trade-offs & Limitations

- **Types prove the wiring, not the values.** Passing the wrong `Depot` (both ends are `Depot`) compiles; only a test catches it.
- **Modelling costs time up front.** Most of the time went into the types, not the tests.
- **The less pretty side of Rust is kept out on purpose:** no macros of my own, no `async`, no `dyn Trait`. Lifetimes are rare and appear where they mean something, like the slot's hold on the hubs. Truly high-performance Rust would use them everywhere.

## With More Time, We Would...

Move from type-driven to proof-driven development. A model checker such as [Kani](https://model-checking.github.io/kani/) proves a property for every input within bounds, instead of the handful of inputs a test picks. The first harness would prove that `Price::new`'s check covers the addition in `Price::total`. From there: no panic and no overflow in each pure stage, written once as a proposition and checked by machine. This needs the domain's bounds made explicit first, such as a maximum weight.
