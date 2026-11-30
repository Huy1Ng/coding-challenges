/*!
`quote-stress <case> <count> [--seed N] [--dup-percent P]`: writes `count` JSONL orders to stdout, the same bytes for the same arguments.

Each case aims at one cost the design claims is bounded (DESIGN §13). `sale` is the shape of `load/orders-1m.jsonl` at any size: the baseline. The others keep that shape and change one thing.

The addresses and the Hà Nội room are those of `coding-challenge-4/load/data`. Run the cases against that folder; another data folder needs its own addresses here.
*/
#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, BufWriter, Write};
use std::process::ExitCode;
use std::str::FromStr;

use time::Date;
use time::macros::date;

/// The weak spot a file aims at.
#[derive(Clone, Copy, Debug)]
enum Case {
    /// Like the load file: one sale day, every resolvable address, sequential ids.
    Sale,
    /// Every order Hà Nội → Hà Nội weighing a whole day of its motorbike room, so each takes a fresh day: one segment tree grows to `count` days.
    Drift,
    /// Same lane as `Drift`, weights uniform up to the whole room: days left part full, so searches pass over many.
    Fragment,
    /// The `Sale` mix on random days up to year 9990, in no order: each province's or region's days span millennia.
    FarDates,
    /// The `Sale` mix with random 32-hex ids: inserts land all over the dedupe index instead of at its end.
    RandomIds,
}

const CASES: &str = "sale, drift, fragment, far-dates, random-ids";

#[derive(Debug)]
struct UnknownCaseError(String);

impl fmt::Display for UnknownCaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let UnknownCaseError(name) = self;
        write!(f, "unknown case {name:?}; one of: {CASES}")
    }
}

impl std::error::Error for UnknownCaseError {}

impl FromStr for Case {
    type Err = UnknownCaseError;

    fn from_str(s: &str) -> Result<Case, UnknownCaseError> {
        match s {
            "sale" => Ok(Case::Sale),
            "drift" => Ok(Case::Drift),
            "fragment" => Ok(Case::Fragment),
            "far-dates" => Ok(Case::FarDates),
            "random-ids" => Ok(Case::RandomIds),
            _ => Err(UnknownCaseError(s.to_owned())),
        }
    }
}

/// The sale day of the load file: after the merger, the distance rule and the last fuel board, so every rule in force is the last one.
const SALE_DAY: Date = date!(2025 - 11 - 11);
/// The last day `FarDates` uses: late enough to span millennia, early enough that pickup plus transit stays before year 9999 (`OutOfCalendarError`).
const LAST_DAY: Date = date!(9990 - 12 - 31);
/// Hà Nội's motorbike room in `load/data/capacity.json`: 8,000 kg a day.
const HA_NOI_ROOM_G: u64 = 8_000_000;
const HA_NOI: &str = r#"{"ward": "Hoàn Kiếm", "province": "Hà Nội"}"#;

/// Every address of the load file that resolves, old and new format, as JSON. Left out: Đa Kao (an unknown ward) and Phú Quốc (its province, An Giang, has no motorbike room).
const ADDRESSES: [&str; 20] = [
    r#"{"ward": "Thủ Dầu Một", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Hoàn Kiếm", "province": "Hà Nội"}"#,
    r#"{"ward": "Trấn Biên", "province": "Đồng Nai"}"#,
    r#"{"ward": "Bến Thành", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Bình Phước", "province": "Đồng Nai"}"#,
    r#"{"ward": "Tân Hưng", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Sài Gòn", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Hải Châu", "province": "Đà Nẵng"}"#,
    r#"{"ward": "Hội An", "province": "Đà Nẵng"}"#,
    r#"{"ward": "Hàng Bạc", "district": "Hoàn Kiếm", "province": "Hà Nội"}"#,
    r#"{"ward": "Phú Cường", "district": "Thủ Dầu Một", "province": "Bình Dương"}"#,
    r#"{"ward": "Hàng Đào", "district": "Hoàn Kiếm", "province": "Hà Nội"}"#,
    r#"{"ward": "Minh An", "district": "Hội An", "province": "Quảng Nam"}"#,
    r#"{"ward": "Thạch Thang", "district": "Hải Châu", "province": "Đà Nẵng"}"#,
    r#"{"ward": "Tân Phong", "district": "Quận 7", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Quang Vinh", "district": "Biên Hòa", "province": "Đồng Nai"}"#,
    r#"{"ward": "Bến Nghé", "district": "Quận 1", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Bến Thành", "district": "Quận 1", "province": "Hồ Chí Minh"}"#,
    r#"{"ward": "Tân Phú", "district": "Đồng Xoài", "province": "Bình Phước"}"#,
    r#"{"ward": "Tân Quy", "district": "Quận 7", "province": "Hồ Chí Minh"}"#,
];

/// SplitMix64: small, seeded, and the same on every machine, so a file can be made again from its arguments.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let Rng(state) = self;
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(*state)
    }

    /// Uniform in `lo..=hi`, up to a bias of `(hi - lo) / 2^64`: none worth counting at these spans.
    fn between(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }

    /// True `percent` times in a hundred.
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[(self.next() % items.len() as u64) as usize]
    }
}

/// The SplitMix64 finaliser: also names the `i`-th random id without storing it.
fn mix(x: u64) -> u64 {
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[derive(Debug)]
struct UsageError(String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let UsageError(why) = self;
        write!(f, "{why}\nusage: quote-stress <{CASES}> <count> [--seed N] [--dup-percent P]")
    }
}

impl std::error::Error for UsageError {}

struct Args {
    case: Case,
    count: u64,
    seed: u64,
    /// Of every hundred orders, how many repeat an earlier `order_id` (with a fresh body). The load file has about 5.
    dup_percent: u64,
}

fn number(name: &str, value: Option<String>) -> Result<u64, UsageError> {
    let value = value.ok_or_else(|| UsageError(format!("{name} needs a value")))?;
    value.parse().map_err(|_| UsageError(format!("{name}: {value:?} is not a whole number")))
}

fn args() -> Result<Args, Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let case: Case = args.next().ok_or_else(|| UsageError("no case".to_owned()))?.parse()?;
    let count = number("count", args.next())?;
    let (mut seed, mut dup_percent) = (1, 5);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--seed" => seed = number("--seed", args.next())?,
            "--dup-percent" => dup_percent = number("--dup-percent", args.next())?,
            _ => return Err(UsageError(format!("unknown argument {flag:?}")).into()),
        }
    }
    if dup_percent > 100 {
        return Err(UsageError(format!("--dup-percent {dup_percent} is past 100")).into());
    }
    Ok(Args { case, count, seed, dup_percent })
}

/// The `i`-th id of the file (from 1): sequential like the load file, or 32 random hex digits for `RandomIds`.
fn id(case: Case, seed: u64, i: u64) -> String {
    match case {
        Case::RandomIds => format!("{:016x}{:016x}", mix(seed ^ mix(2 * i)), mix(seed ^ mix(2 * i + 1))),
        Case::Sale | Case::Drift | Case::Fragment | Case::FarDates => format!("stress-{i:07}"),
    }
}

fn day_text(day: Date) -> String {
    format!("{:04}-{:02}-{:02}", day.year(), u8::from(day.month()), day.day())
}

/// One order line. `rng` decides everything but the id, so a duplicate gets a fresh body, as the spec allows.
fn order(case: Case, rng: &mut Rng, id: &str) -> Result<String, time::error::ComponentRange> {
    let (day, from, to, weight) = match case {
        Case::Drift => (SALE_DAY, HA_NOI, HA_NOI, HA_NOI_ROOM_G),
        Case::Fragment => (SALE_DAY, HA_NOI, HA_NOI, rng.between(1, HA_NOI_ROOM_G)),
        Case::Sale | Case::RandomIds | Case::FarDates => {
            let day = match case {
                Case::FarDates => {
                    let (first, last) = (SALE_DAY.to_julian_day(), LAST_DAY.to_julian_day());
                    let offset = rng.between(0, u64::from(last.abs_diff(first)));
                    Date::from_julian_day(first + offset as i32)? // within `first..=last`
                }
                Case::Sale | Case::RandomIds | Case::Drift | Case::Fragment => SALE_DAY,
            };
            (day, rng.pick(&ADDRESSES), rng.pick(&ADDRESSES), rng.between(1, 5_000))
        }
    };
    let day = day_text(day);
    let mut line =
        format!(r#"{{"order_id": "{id}", "created_at": "{day}", "weight_g": {weight}, "from": {from}, "to": {to}"#);
    if matches!(case, Case::Sale | Case::RandomIds | Case::FarDates) && rng.chance(20) {
        let [l, w, h] = [rng.between(5, 40), rng.between(5, 40), rng.between(5, 40)];
        line.push_str(&format!(r#", "length_cm": {l}, "width_cm": {w}, "height_cm": {h}"#));
    }
    line.push('}');
    Ok(line)
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let Args { case, count, seed, dup_percent } = args()?;
    let mut rng = Rng(seed);
    let mut out = BufWriter::new(io::stdout().lock());
    let mut fresh = 0; // ids issued so far
    for _ in 0..count {
        let i = if fresh > 0 && rng.chance(dup_percent) {
            rng.between(1, fresh)
        } else {
            fresh += 1;
            fresh
        };
        writeln!(out, "{}", order(case, &mut rng, &id(case, seed, i))?)?;
    }
    out.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
