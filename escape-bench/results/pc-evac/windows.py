"""Aggregate timing outcomes without printing actions, identities, or server error messages."""

import csv
from pathlib import Path
import sys
from statistics import median
from survival import read_round


def windows(rows, path, first=1):
    samples = []
    for t, r in rows.items():
        budget = r.get("remaining_ms_at_send")
        if t < first or budget is None:
            continue
        error = (r.get("submission_detail") or {}).get("error", "").lower()
        next_frame = rows.get(t + 1, {}).get("observation")
        samples.append(
            dict(
                t=t,
                ms=budget,
                planning=r.get("planning_ms"),
                send=r.get("send_ms"),
                accepted=int(r["submission"] == "accepted"),
                late=int("command is for turn" in error),
                timeout=int("curl: (28)" in error),
                closed=int(r["submission"] == "not_sent"),
                pair=int(next_frame is not None),
                has_report=int(bool((next_frame or {}).get("moves"))),
            )
        )
    windows = [("all", samples)]
    for lo, hi in [(0, 700), (700, 800), (800, 900), (900, 2000)]:
        windows.append((f"{lo}-{hi}ms", [r for r in samples if lo <= r["ms"] < hi]))
    for lo in range(1, 901, 50):
        windows.append(
            (f"t{lo}-{lo+49}", [r for r in samples if lo <= r["t"] < lo + 50])
        )
    windows.append(("t250-289", [r for r in samples if 250 <= r["t"] < 290]))
    with path.open("w", encoding="utf-8", newline="") as f:
        writer = None
        for label, group in windows:
            if not group:
                continue
            rec = dict(
                group=label,
                n=len(group),
                **{
                    k: sum(r[k] for r in group)
                    for k in [
                        "accepted",
                        "timeout",
                        "late",
                        "closed",
                        "pair",
                        "has_report",
                    ]
                },
                **{
                    k: round(median(r[k] for r in group if r[k] is not None), 3)
                    for k in ["ms", "planning", "send"]
                },
            )
            if writer is None:
                writer = csv.DictWriter(f, fieldnames=rec)
                writer.writeheader()
            writer.writerow(rec)


if __name__ == "__main__":
    windows(
        read_round(Path(sys.argv[1]), sys.argv[2]),
        Path(sys.argv[3]),
        int(sys.argv[4]) if len(sys.argv) > 4 else 1,
    )
