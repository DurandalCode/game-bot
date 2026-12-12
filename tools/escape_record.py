#!/usr/bin/env python3
"""Read-only recorder: polls GET /api/arena and appends every reply, unmodified, to a JSONL file.

Never sends commands. It shares the team's rate limit with the bot, so while the bot is playing
use a long --interval or do not run it: the bot records its own traffic in <match>.raw.jsonl.
"""
import argparse, json, os, subprocess, sys, time
from pathlib import Path


def token(env_file: str) -> str:
    if os.environ.get("DATS_TEAM_TOKEN"):
        return os.environ["DATS_TEAM_TOKEN"]
    for line in Path(env_file).read_text(encoding="utf-8").splitlines():
        name, _, value = line.strip().removeprefix("export ").partition("=")
        if name.strip() == "DATS_TEAM_TOKEN":
            return value.strip().strip("\"'")
    sys.exit("DATS_TEAM_TOKEN not found")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--arena", required=True, help="for example https://games-test.datsteam.dev")
    parser.add_argument("--out", default=f".game-bot/record/escape-{int(time.time())}.jsonl")
    parser.add_argument("--env-file", default=".env")
    parser.add_argument("--interval", type=float, default=0.5, help="seconds between request starts")
    args = parser.parse_args()
    config = f'header = "X-Auth-Token: {token(args.env_file)}"\n'
    url = args.arena.rstrip("/") + "/api/arena"
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    count, last_status = 0, None
    print(f"recording {url} -> {out} (Ctrl+C to stop)")
    with out.open("a", encoding="utf-8") as file:
        while True:
            started = time.time()
            run = subprocess.run(
                ["curl", "-q", "-sS", "--max-time", "10", "-D", "-", "--config", "-", url],
                input=config.encode(), capture_output=True,
            )
            head, _, body = run.stdout.partition(b"\r\n\r\n")
            row = {"ts": started, "elapsed_ms": (time.time() - started) * 1000,
                   "headers": head.decode(errors="replace"), "response": body.decode(errors="replace"),
                   "error": run.stderr.decode(errors="replace").strip() or None}
            try:
                arena = json.loads(body)
                if "turnNo" in arena:
                    row["arena"] = arena  # the form `escape shadow` reads
            except (ValueError, TypeError):
                pass
            file.write(json.dumps(row, ensure_ascii=False) + "\n")
            file.flush()
            os.fsync(file.fileno())
            count += 1
            status = head.decode(errors="replace").partition(chr(10))[0].strip() or row["error"]
            if status != last_status or count % 20 == 0:
                print(f"{count} replies, last: {status}, with turn data: {'arena' in row}", flush=True)
                last_status = status
            wait = args.interval if " 429" not in str(status) else max(args.interval, 2.0)
            time.sleep(max(0.0, wait - (time.time() - started)))


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
