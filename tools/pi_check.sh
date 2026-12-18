#!/usr/bin/env bash
# Quick performance check: run from the project folder with   bash tools/pi_check.sh
# Opens each example for about 20 seconds, prints its average CPU, closes it.
# CPU % counts one core as 100% (a Pi 5 has four). Leave each window on screen while it runs.
set -u
cd "$(dirname "$0")/.."
cargo build --release --examples || exit 1

measure() {            # usage: measure "label" command...
  label=$1; shift
  "$@" >/dev/null 2>&1 & pid=$!
  sleep 8              # let it start and settle
  cpu=$(top -b -d 2 -n 7 -p "$pid" | awk -v p="$pid" '$1==p {c++; if (c>1) {s+=$9; n++}} END {if (n) printf "%.1f", s/n; else print "?"}')
  kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
  echo "$label: ${cpu}% CPU"
}

echo
echo "Resolution: $( (wlr-randr 2>/dev/null || xrandr 2>/dev/null) | grep -m1 -oE '[0-9]{3,4}x[0-9]{3,4}' || echo unknown )"
measure "instrument_bench, MSAA 4" ./target/release/examples/instrument_bench
measure "instrument_bench, MSAA 1" env PAPERPULP_MSAA=1 ./target/release/examples/instrument_bench
measure "instrument_bench, 30 fps cap" env PAPERPULP_MAX_FPS=30 ./target/release/examples/instrument_bench
measure "bookshelf, sitting still" ./target/release/examples/bookshelf
measure "plant_log, printing"      ./target/release/examples/plant_log
echo
echo "bookshelf should be near 0%. For the instrument_bench runs, smoothness by eye matters as much as the number."
echo "For GPU load, watch the panel's GPU widget during each run (CPU % here can't see the GPU)."
