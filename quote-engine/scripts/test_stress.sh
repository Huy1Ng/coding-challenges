#!/bin/sh
# Usage: scripts/test_stress.sh [work-dir] [case...]
# Times the release engine on each case at each size: median wall time and peak RSS of RUNS runs, input from a file, output to a file (DESIGN §13). Checks that every run's output is byte-identical to the first.
# A case is `load` (coding-challenge-4/load/orders-1m.jsonl.gz) or a `quote-stress` case (crate `tests`), optionally with a duplicate percent: `random-ids:50`.
# Env: SIZES (default "200000 500000 1000000"), RUNS (default 3), DATA (default the load data folder), ENGINE (default this workspace's release build: point it at another build to compare).
set -e
here="$(cd "$(dirname "$0")/.." && pwd)" # the workspace root
work="${1:-${TMPDIR:-/tmp}/quote-stress}"
[ $# -gt 0 ] && shift
cases="${*:-load sale drift fragment far-dates random-ids:0 random-ids:50}"
sizes="${SIZES:-200000 500000 1000000}"
runs="${RUNS:-3}"
data="${DATA:-$here/../coding-challenge-4/load/data}"
engine="${ENGINE:-$here/target/release/quote-engine}"
gen="$here/target/debug/quote-stress"
mkdir -p "$work"
cargo build --release --quiet --manifest-path "$here/Cargo.toml" -p quote-cli >&2
cargo build --quiet --manifest-path "$here/Cargo.toml" -p tests >&2 # dev profile: the generator is not part of the product
largest=$(printf '%s\n' $sizes | sort -n | tail -1)

# One timed run: prints "wall_seconds rss_bytes". BSD time (-l) prints RSS in bytes, GNU time (-v) in kilobytes.
timed() {
  if [ "$(uname)" = Darwin ]; then
    /usr/bin/time -l "$engine" "$data" < "$1" > "$2" 2> "$work/time.err" || { cat "$work/time.err" >&2; return 1; }
    awk '/ real /{w=$1} /maximum resident set size/{r=$1} END{print w, r}' "$work/time.err"
  else
    /usr/bin/time -v "$engine" "$data" < "$1" > "$2" 2> "$work/time.err" || { cat "$work/time.err" >&2; return 1; }
    awk -F': ' '/Elapsed/{n=split($2,t,":"); w=(n==3)?t[1]*3600+t[2]*60+t[3]:t[1]*60+t[2]} /Maximum resident/{r=$2*1024} END{print w, r}' "$work/time.err"
  fi
}

median() { sort -n | awk '{a[NR]=$1} END{print a[int((NR+1)/2)]}'; }

printf '%-14s %9s %9s %10s %9s %s\n' case orders wall_s rss_MB ns/order output
for spec in $cases; do
  name="${spec%%:*}"
  full="$work/$(echo "$spec" | tr ':' '-').jsonl"
  if [ ! -s "$full" ] || [ "$(wc -l < "$full")" -lt "$largest" ]; then
    case "$name" in
      load) gzip -dc "$here/../coding-challenge-4/load/orders-1m.jsonl.gz" > "$full" ;;
      *) if [ "$name" = "$spec" ]; then "$gen" "$name" "$largest" > "$full"; else "$gen" "$name" "$largest" --dup-percent "${spec#*:}" > "$full"; fi ;;
    esac
  fi
  for n in $sizes; do
    input="$work/in.jsonl"
    head -n "$n" "$full" > "$input"
    orders=$(wc -l < "$input" | tr -d ' ')
    : > "$work/walls"; : > "$work/rss"; same=identical
    [ "$runs" -eq 1 ] && same=unchecked
    i=1
    while [ "$i" -le "$runs" ]; do
      out="$work/out-$i.jsonl"
      if ! r=$(timed "$input" "$out"); then
        printf '%-14s %9s %s\n' "$spec" "$orders" "FAILED (engine error above)"
        same=failed; break
      fi
      echo "$r" | awk '{print $1}' >> "$work/walls"
      echo "$r" | awk '{print $2}' >> "$work/rss"
      [ "$i" -gt 1 ] && ! cmp -s "$work/out-1.jsonl" "$out" && same=DIFFERS
      i=$((i + 1))
    done
    [ "$same" = failed ] && continue
    wall=$(median < "$work/walls"); rss=$(median < "$work/rss")
    awk -v c="$spec" -v n="$orders" -v w="$wall" -v r="$rss" -v s="$same" \
      'BEGIN{printf "%-14s %9d %9.2f %10.1f %9.0f %s\n", c, n, w, r/1048576, w*1e9/n, s}'
  done
done
rm -f "$work"/in.jsonl "$work"/out-*.jsonl "$work/walls" "$work/rss" "$work/time.err"
