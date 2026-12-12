#!/bin/bash
set -eu
cd "$(dirname "$0")/../.."
out=${1:-results/customs-v2}
target=${CARGO_TARGET_DIR:-target}
cargo build --offline --locked --release --target-dir "$target" --bin hybrid_league
mkdir -p "$out"
run_map() {
    local f="$out/$1-$3.json"
    if test ! -s "$f"; then
        "$target/release/hybrid_league" "$1" "$2" "$3" >"$f.tmp" && mv "$f.tmp" "$f"
    fi
}
for pair in 9100 9102 9104; do
    aggression=0.3
    if [ "$pair" = 9104 ]; then aggression=0.6; fi
    jobs=()
    for seed in "$pair" "$((pair+1))"; do
        for series in pvp pvp-swap; do
            run_map "$seed" "$aggression" "$series" &
            jobs+=("$!")
        done
    done
    for pid in "${jobs[@]}"; do wait "$pid"; done
    echo "Finished maps $pair and $((pair+1))"
done
