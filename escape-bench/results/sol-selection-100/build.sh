#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
output=${1:-bin}
mkdir -p "$output"
strategy=source/escape-strategy/src
bench=source/escape-bench
engine=source/escape-engine/src
serde=(deps/libserde-*.rlib)
json=(deps/libserde_json-*.rlib)
shared=(--edition=2021 -C opt-level=3 -L dependency=deps -L "dependency=$output")
rustc "${shared[@]}" --crate-name escape_strategy --crate-type rlib --cfg 'feature="layer"'   "$strategy/lib.rs" -o "$output/libescape_strategy.rlib"
deps=(--extern "escape_strategy=$output/libescape_strategy.rlib" --extern "serde=${serde[0]}"   --extern "serde_json=${json[0]}")
provider=(--extern "escape_bench=$output/libescape_bench.rlib" "${deps[@]}")
bench_config=(--crate-name escape_bench --cfg 'feature="planning"')
rustc "${shared[@]}" "${deps[@]}" "${bench_config[@]}" --crate-type rlib   "$bench/src/lib.rs" -o "$output/libescape_bench.rlib"
rustc "${shared[@]}" "${provider[@]}" --crate-name population   "$bench/src/bin/population.rs" -o "$output/population"

if [[ ${2:-} == test ]]; then
  rustc "${shared[@]}" "${deps[@]}" "${bench_config[@]}" --test "$bench/src/lib.rs"     -o "$output/test-bench"
  "$output/test-bench"
  for suite in "$bench"/tests/*.rs "$bench/src/bin/population.rs" teleport_repro.rs; do
    rustc "${shared[@]}" "${provider[@]}" --test "$suite" -o "$output/test-integration"
    "$output/test-integration"
  done
  # The journal/runner integration needs uncached IO dependencies. All other engine tests
  # compile unchanged against the exact engine modules used in the match binary.
  {
    echo 'pub use escape_bench::*;'
    awk 'NR == 1 { next } /^fn shadow_matches_engine_on_local_match\(/ { print "#[cfg(any())]" } { print }' "$engine/tests.rs"
  } > "$output/engine_tests.rs"
  rustc "${shared[@]}" "${provider[@]}" --test "$output/engine_tests.rs" -o "$output/test-engine"
  "$output/test-engine"
fi
