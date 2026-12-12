#!/bin/bash
# Keep the server client, launch binaries and the original source tree unchanged.
set -euo pipefail
base=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$base/../../.." && pwd)
tmp=$(mktemp -d)
echo "Offline working directory: $tmp"
cd "$tmp"
# Pin the pre-2.1 baseline that the experimental patch was built against.
git -C "$root" archive 5908d27762ba1731aeced8ce1ade7ebc4edc39e0 \
    escape-bench/src escape-bench/Cargo.toml escape-bench/Cargo.lock \
    escape-engine/src escape-engine/Cargo.toml \
    escape-strategy/src escape-strategy/Cargo.toml | tar -xf -
git apply "$base/variants.patch"
cd escape-bench
cargo build --offline --locked --release --bin hybrid_league --bin inspect_memory
journal="$root/.game-bot/surveyor-test/matches/datsescape-surveyor-test.jsonl"
if [ -f "$journal" ]; then
    target/release/inspect_memory "$journal"
fi
if [ "${1:-}" = "--replay-only" ]; then exit 0; fi
cp "$base/compare.py" "$tmp/"
for seed in 9231 9232 9233 9234 9235 9236; do
    aggression=0.3
    if (( seed % 2 == 0 )); then aggression=0.6; fi
    runs=2
    if (( seed <= 9232 )); then runs=4; fi
    for ((rotation=0; rotation<runs; rotation++)); do
        target/release/hybrid_league "$seed" "$aggression" "$rotation" > "$tmp/$seed-$rotation.json"
    done
done
python3 "$tmp/compare.py"
