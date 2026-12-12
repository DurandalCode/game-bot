#!/bin/bash
set -euo pipefail

output=$(cd "$(dirname "$0")" && pwd)
bench=$(cd "$output/../.." && pwd)
scratch=$(mktemp -d "${TMPDIR:-/tmp}/datsescape-customs.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

# This snapshot pins the judge and API used together for these measurements.
cp -R "$bench/results/sol-selection-100/source/." "$scratch/"
cp "$bench/src/bin/customs_pair.rs" "$scratch/escape-bench/src/bin/"
# Allow resolution against the locally cached dependencies in this snapshot.
rm "$scratch/escape-bench/Cargo.lock"
cd "$scratch/escape-bench"

cargo test --offline --lib navigator::tactics::tests > "$output/tests.log" 2>&1
# Record only the watch branch, including movement planned by Navigator
# immediately before the watch override. This modifies the scratch copy only.
python3 - <<'PYWATCH'
from pathlib import Path
p = Path("src/navigator/tactics/customs.rs")
source = p.read_text()
anchor = "        self.watched.get_or_insert((m.id.clone(), turn));"
assert source.count(anchor) == 1
p.write_text(source.replace(anchor, anchor + """
        let steps = cmd.mice.iter()
            .find(|order| order.id == m.id)
            .and_then(|order| order.path.as_ref())
            .map_or(0, Vec::len);
        eprintln!("customs watch {steps}");"""))
PYWATCH
cargo build --offline --locked --release --no-default-features --bin customs_pair

run_pairs() {
    local cooldown=$1
    local seed seat
    for seed in 4703051 4703052 4703053; do
        for seat in 1 4; do
            python3 "$output/measure.py" target/release/customs_pair "$seed" "$seat" "$cooldown"
        done
    done
}

run_pairs 4 > "$output/published.jsonl"
run_pairs 2 > "$output/cooldown-2.jsonl"

# The published kill reward is hard-coded. Change only this scratch judge,
# so the experimental reward is booked before the usual penalty processing.
python3 - <<'PY'
from pathlib import Path
p = Path("../escape-engine/src/engine.rs")
source = p.read_text()
old = "self.teams[k].score += 1;"
assert source.count(old) == 1
p.write_text(source.replace(old, "self.teams[k].score += 5;"))
PY
cargo build --offline --locked --release --no-default-features --bin customs_pair
run_pairs 4 > "$output/kill-reward-5.jsonl"
