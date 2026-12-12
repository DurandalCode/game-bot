"""Add the exact local Customs watch counters to a paired match report."""
import json
import subprocess
import sys


def main():
    executable, seed, seat, cooldown = sys.argv[1:]
    run = subprocess.run(
        [executable, seed, seat, cooldown],
        check=True,
        text=True,
        capture_output=True,
    )
    pair = json.loads(run.stdout)
    watches = 0
    replaced_steps = 0
    for line in run.stderr.splitlines():
        prefix, tag, steps = line.split()
        assert (prefix, tag) == ("customs", "watch")
        watches += 1
        replaced_steps += int(steps)
    pair["customs"]["watch_turns"] = watches
    pair["customs"]["steps_removed_by_watch"] = replaced_steps
    pair["baseline"]["watch_turns"] = 0
    pair["baseline"]["steps_removed_by_watch"] = 0
    print(json.dumps(pair, separators=(",", ":"), sort_keys=True))


if __name__ == "__main__":
    main()
