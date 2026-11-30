#!/bin/sh
# Usage: scripts/build_pgo.sh [orders]
# Builds a profile-guided release engine at target/pgo/release/quote-engine: an instrumented build runs `orders` (default 1000000) generated `sale` orders, and the release build is optimised by that profile. Trains on generated orders, never on load/orders-1m.jsonl, so timing on the load file is not timing on the training input.
# Needs llvm-profdata from the compiler's own LLVM: `rustup component add llvm-tools`. Xcode's is older and cannot read the profiles.
set -e
here="$(cd "$(dirname "$0")/.." && pwd)" # the workspace root
orders="${1:-1000000}"
work="${TMPDIR:-/tmp}/quote-pgo"
data="$here/../coding-challenge-4/load/data"
profdata="$(find "$(rustc --print sysroot)" -name llvm-profdata -type f | head -1)"
[ -x "$profdata" ] || { echo "llvm-profdata not found: rustup component add llvm-tools" >&2; exit 1; }
rm -rf "$work"
mkdir -p "$work"

cargo build --quiet --manifest-path "$here/Cargo.toml" -p tests >&2
"$here/target/debug/quote-stress" sale "$orders" --seed 99 > "$work/train.jsonl"

# Instrumented build in its own target folder. Build scripts are instrumented too; LLVM_PROFILE_FILE keeps the engine's profile apart from theirs.
RUSTFLAGS="-Cprofile-generate=$work/unused" cargo build --release --quiet --manifest-path "$here/Cargo.toml" \
  --target-dir "$work/target" -p quote-cli >&2
LLVM_PROFILE_FILE="$work/engine-%p.profraw" "$work/target/release/quote-engine" "$data" < "$work/train.jsonl" > /dev/null
"$profdata" merge -o "$work/engine.profdata" "$work"/engine-*.profraw

RUSTFLAGS="-Cprofile-use=$work/engine.profdata" cargo build --release --quiet --manifest-path "$here/Cargo.toml" \
  --target-dir "$here/target/pgo" -p quote-cli >&2
echo "$here/target/pgo/release/quote-engine"
