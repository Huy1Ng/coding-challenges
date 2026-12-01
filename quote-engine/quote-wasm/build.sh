#!/bin/sh
# Usage: ./build.sh — builds the engine for wasm32 and writes the whole page, wasm included, to dist/quote-engine.html. Open it from disk; no server needed.
# Needs: `rustup target add wasm32-unknown-unknown`, `cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock>`, and python3.
set -e
here="$(cd "$(dirname "$0")" && pwd)"
target="$here/../target"
cargo build --release --quiet --target wasm32-unknown-unknown --manifest-path "$here/../Cargo.toml" -p quote-wasm
wasm-bindgen --target web --no-typescript --out-dir "$target/quote-wasm-pkg" "$target/wasm32-unknown-unknown/release/quote_wasm.wasm"
python3 "$here/bundle.py" "$target/quote-wasm-pkg" "$here/dist/quote-engine.html"
