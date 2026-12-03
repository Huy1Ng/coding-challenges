#!/bin/sh
# Usage: ./run.sh [data-dir] [--db file] < orders.jsonl > quotes.jsonl
set -e
here="$(cd "$(dirname "$0")" && pwd)"
cargo build --release --quiet --manifest-path "$here/Cargo.toml" >&2
data="${1:-./data}"
[ $# -gt 0 ] && shift
exec "$here/target/release/quote-engine" "$data" "$@"
