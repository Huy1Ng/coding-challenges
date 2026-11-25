//! `run.sh [data-dir] [--db file]`: JSONL orders on stdin, JSONL quotes on stdout. Without `--db` the store is a temp file, deleted at exit.
#![forbid(unsafe_code)]

use std::error::Error;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use quote_service::{Engine, store::Store};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let (mut dir, mut db) = (PathBuf::from("./data"), None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--db" => db = Some(PathBuf::from(args.next().ok_or("--db needs a file")?)),
            _ => dir = PathBuf::from(arg),
        }
    }
    let store = match db {
        Some(path) if path.exists() => {
            return Err(format!("{}: exists; a run starts from an empty store", path.display()).into());
        }
        Some(path) => Store::create(&path)?,
        None => Store::temp()?,
    };
    let mut engine = Engine::load(&dir, store)?;

    let mut input = io::stdin().lock();
    let mut output = BufWriter::new(io::stdout().lock());
    let (mut line, mut buf) = (String::new(), Vec::new());
    let mut n = 0u64;
    while input.read_line(&mut line)? > 0 {
        n += 1;
        if !line.trim().is_empty() {
            buf.clear();
            engine.handle(line.trim_end(), &mut buf).map_err(|e| format!("line {n}: {e}"))?;
            output.write_all(&buf)?;
        }
        line.clear();
    }
    output.flush()?;
    engine.finish()?;
    Ok(())
}
