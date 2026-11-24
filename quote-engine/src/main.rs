//! `run.sh [data-dir]`: JSONL orders on stdin, JSONL quotes on stdout.

use std::error::Error;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use quote_engine::run::Engine;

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
    let dir = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "./data".into()));
    let mut engine = Engine::load(&dir)?;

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
    Ok(())
}
