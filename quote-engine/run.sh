#!/bin/sh
# Usage: ./run.sh [data-dir] < orders.jsonl > quotes.jsonl
set -e
here="$(cd "$(dirname "$0")" && pwd)"
cargo build --release --quiet --manifest-path "$here/Cargo.toml" >&2
exec "$here/target/release/quote-engine" "${1:-./data}"
