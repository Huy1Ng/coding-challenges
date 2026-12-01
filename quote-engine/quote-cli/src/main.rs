//! `run.sh [data-dir] [--db file]`: JSONL orders on stdin, JSONL quotes on stdout. Without `--db` the record of orders is a temp file, deleted at exit.
#![forbid(unsafe_code)]

use std::io::{self, BufRead, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::Parser;
use quote_service::orders::Orders;
use quote_service::{Engine, HandleError};

/// Merger Day quote engine: JSONL orders on stdin, one JSONL line per order on stdout. Stops at the first error.
#[derive(Parser)]
#[command(name = "quote-engine", version)]
struct Args {
    /// The data folder: provinces.json, regions.json, mapping.csv, roads.json, fees.json, fuel-prices.json, capacity.json.
    #[arg(default_value = "./data")]
    data: PathBuf,

    /// Keep the record of orders in this SQLite file, which must not exist yet. Without it, the record is a temp file deleted at exit.
    #[arg(long, value_name = "FILE")]
    db: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<()> {
    let Args { data, db } = args;
    let orders = match db {
        Some(path) if path.exists() => {
            bail!("{}: exists; a run starts from an empty store", path.display());
        }
        Some(path) => Orders::create(&path)?,
        None => Orders::temp()?,
    };
    let mut engine = Engine::load(&data, orders)?;

    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let (mut line, mut buf) = (String::new(), Vec::new());
    let mut n = 0u64;
    while input.read_line(&mut line)? > 0 {
        n += 1;
        if !line.trim().is_empty() {
            buf.clear();
            match engine.handle(line.trim_end(), &mut buf) {
                Ok(()) => output.write_all(&buf)?,
                // The CLI stops on either. A refused line changed nothing, but the input is a file the spec promises well-formed, so a broken line means it is not the file promised: no later answer can be trusted to be what was asked. An inconsistent engine answers no more lines anyway.
                Err(e @ (HandleError::Refused(_) | HandleError::Inconsistent(_))) => {
                    return Err(anyhow::Error::new(e).context(format!("line {n}")));
                }
            }
        }
        line.clear();
    }
    output.flush()?;
    engine.finish()?;
    Ok(())
}
