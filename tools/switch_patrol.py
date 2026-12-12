"""Switch the test arena's single sender between Pack, Ring, Customs 2 and Customs 2.1 on this Mac."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import time

ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / ".game-bot/surveyor-test"
JOURNAL = DATA / "matches/datsescape-surveyor-test.jsonl"
LOCK = JOURNAL.with_suffix(".lock")
BIN = {name: ROOT / f".local-runs/{name}-test-launch/game-bot-harness" for name in ("ring", "pack", "customs2", "customs21")}


def owner():
    out = subprocess.run(["/usr/sbin/lsof", "-nP", "-t", str(LOCK)], capture_output=True, text=True)
    if out.returncode == 1 and not out.stdout and not out.stderr:
        return None, None
    if out.returncode or len(out.stdout.splitlines()) != 1:
        raise SystemExit("Не удалось однозначно определить владельца матча.")
    pid = int(out.stdout.strip())
    files = subprocess.check_output(["/usr/sbin/lsof", "-nP", "-a", "-p", str(pid), "-d", "txt", "-Fn"], text=True).splitlines()
    for name, binary in BIN.items():
        if "n" + str(binary) in files:
            return pid, name
    raise SystemExit("Матч занят другой программой. Оставляю её работать.")


def start(name):
    offset = JOURNAL.stat().st_size
    log = DATA / f"launcher-{time.time_ns()}-{name}.log"
    with log.open("xb") as output:
        child = subprocess.Popen([ROOT / f"tools/run_{name}_test.sh"], cwd=ROOT, start_new_session=True,
                                 stdin=subprocess.DEVNULL, stdout=output, stderr=output)
    record = dict(pid=child.pid, offset=offset, log=str(log.relative_to(ROOT)),
                  binary_sha256=hashlib.sha256(BIN[name].read_bytes()).hexdigest())
    (BIN[name].parent / "launch.json").write_text(json.dumps(record) + "\n")
    with JOURNAL.open("rb") as stream:
        stream.seek(offset)
        deadline = time.monotonic() + 30
        resumed = False
        while time.monotonic() < deadline:
            if child.poll() is not None:
                print(f"{name} завершился. Журнал {log}")
                return False
            pos = stream.tell()
            line = stream.readline()
            if not line.endswith(b"\n"):
                stream.seek(pos)
                time.sleep(0.15)
                continue
            row = json.loads(line)
            if row["event"] in ("resumed", "match_started"):
                resumed = row.get("policy") == name and row.get("pid") == child.pid
            if resumed and row["event"] == "turn" and row.get("submission") == "accepted":
                print(f"{name} работает. Сервер принял ход {row['tick']} в раунде {row['round_id']}.")
                return True
    print(f"{name} запущен, подтверждения хода пока нет. PID {child.pid}. Журнал {log}")
    return True


def switch(name):
    pid, current = owner()
    if name == current:
        print(f"{name} уже запущен. PID {pid}.")
        return
    if not os.access(BIN[name], os.X_OK) or not os.access(ROOT / f"tools/run_{name}_test.sh", os.X_OK):
        raise SystemExit(f"Нет сборки {name}.")
    if not os.environ.get("DATS_TEAM_TOKEN") and not any(
        line.strip().removeprefix("export ").startswith("DATS_TEAM_TOKEN=") and line.split("=", 1)[1].strip()
        for line in (ROOT / ".env").read_text().splitlines()
    ):
        raise SystemExit("Не найден DATS_TEAM_TOKEN.")
    with socket.create_connection(("games-test.datsteam.dev", 443), timeout=5):
        pass
    if pid:
        if owner() != (pid, current):
            raise SystemExit("Владелец матча сменился.")
        os.kill(pid, signal.SIGTERM)
        for _ in range(25):
            time.sleep(0.1)
            if owner() == (None, None):
                break
        else:
            raise SystemExit("Матч по-прежнему занят.")
    if not start(name) and current and owner() == (None, None):
        print(f"Возвращаю {current}.")
        start(current)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("name", choices=BIN)
    try:
        switch(parser.parse_args().name)
    except OSError as exc:
        raise SystemExit(f"Переключение не выполнено. {exc}")
