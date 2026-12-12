"""Local bridge: replay a recorded decision or explicitly invoke a Codex model."""
import argparse
import json
import os
import shutil
import sys
import subprocess
import tempfile
import threading
import time
from pathlib import Path

IDS = ["cad3a028-2212-5849-9ef4-739907af3556", "d2a2e7a2-91ff-22ce-66ba-324225ad3662", "e9a70a4e-7712-a6b3-962f-88e1672bd558", "e4b86b06-cc48-ab00-41b5-08ef92c4d736", "79f65d20-9123-5ccd-4c63-7a0355c22ae5", "2efccf2a-123a-1d07-c1f2-439a4ead1d7d", "be1bcc6c-3be6-4056-cc98-28d096190c77", "92f252f9-d0d4-0a1d-b378-2caa1a5a491d", "dc6fb669-a013-a89c-f1f1-786c29633bc0", "57501e1c-8059-578c-445f-322b2cba7e83"]
DECISION = {"roundId": "terra-local-41", "turnNo": 0, "mice": [{"id": i, "path": [[6, 46]] if i == IDS[-1] else []} for i in IDS]}
SCHEMA = {"type": "object", "properties": {"roundId": {"type": "string"}, "turnNo": {"type": "integer"}, "mice": {"type": "array", "items": {"type": "object", "properties": {"id": {"type": "string"}, "path": {"type": "array", "items": {"type": "array", "items": {"type": "integer"}}}}, "required": ["id", "path"], "additionalProperties": False}}}, "required": ["roundId", "turnNo", "mice"], "additionalProperties": False}


def find_codex():
    """Prefer the PATH installation, then the desktop runtime binary."""
    path = shutil.which("codex")
    if path:
        return path
    fallback = os.environ.get("CODEX_APP_RUNTIME_CLI_PATH")
    return fallback if fallback and Path(fallback).is_file() and os.access(fallback, os.X_OK) else "codex"


def codex_decide(request, model, timeout, runner=subprocess.run):
    """Use explicit model configuration; failures result in a bridge fallback."""
    if timeout <= 0:
        return None
    observation = request["observation"]
    prompt = ("Choose one legal move for each own mouse in this local game. "
              "Only use the supplied partial observation; never infer hidden cells. "
              "Return roundId and turnNo from the observation and exactly one entry per mouse. "
              "Each path must use adjacent visible cells, avoid walls, and have at most speed steps. "
              "An empty path means wait. Return only the specified JSON.\n" + json.dumps(observation))
    with tempfile.TemporaryDirectory(prefix="terra-local-") as temp:
        root = Path(temp)
        schema = root / "schema.json"
        output = root / "decision.json"
        schema.write_text(json.dumps(SCHEMA))
        cmd = [find_codex(), "exec", "--ephemeral", "--ignore-user-config", "--skip-git-repo-check", "--sandbox", "read-only", "--model", model, "-c", 'approval_policy="never"', "--output-schema", str(schema), "--output-last-message", str(output), "-"]
        try:
            result = runner(cmd, input=prompt, text=True, stdout=subprocess.DEVNULL,
                            stderr=subprocess.PIPE, timeout=timeout, cwd=root, check=False)
            if result.returncode != 0:
                diagnostic = (result.stderr or "").lower()
                if "operation not permitted" in diagnostic or "permission denied" in diagnostic or "readonly database" in diagnostic:
                    reason = "local CLI initialization blocked by filesystem permissions"
                elif any(term in diagnostic for term in ("connection refused", "network is unreachable", "error sending request", "connection failed", "dns", "failed to connect", "connection reset")):
                    reason = "network connection failed"
                elif any(term in diagnostic for term in ("unauthorized", "authentication", "not logged in", "not authenticated", "401", "403")):
                    reason = "authentication or authorization failed"
                elif any(term in diagnostic for term in ("model not found", "model is not supported", "does not have access", "unknown model")):
                    reason = "model unavailable or unsupported"
                else:
                    reason = "CLI failed (details suppressed)"
                print(f"codex provider: {reason}, exit {result.returncode}", file=sys.stderr, flush=True)
                return None
            decision = json.loads(output.read_text())
            if not isinstance(decision, dict):
                return None
            return decision
        except subprocess.TimeoutExpired:
            print("codex provider: deadline expired", file=sys.stderr, flush=True)
            return None
        except (OSError, ValueError):
            print("codex provider: CLI unavailable or invalid response", file=sys.stderr, flush=True)
            return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--mode", choices=("replay", "codex"), default="replay")
    parser.add_argument("--model", help="Explicitly authorized Terra model identifier for Codex; no default")
    parser.add_argument("--deadline-ms", type=int, default=1000)
    parser.add_argument("--delay-ms", type=int, default=0, help="Delay replay, for deadline testing")
    args = parser.parse_args()
    if args.mode == "codex" and not args.model:
        parser.error("--mode codex requires an explicitly authorized --model")
    if args.deadline_ms <= 0 or args.delay_ms < 0:
        parser.error("deadline must be positive and delay nonnegative")
    root = Path(__file__).resolve().parent
    proc = subprocess.Popen([str(root / "target/debug/terra_player"), str(args.deadline_ms), "1"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
    request = json.loads(proc.stdout.readline())
    print(json.dumps(request), flush=True)
    started = time.monotonic()

    def reply():
        if args.mode == "replay":
            time.sleep(args.delay_ms / 1000)
            decision = DECISION
        else:
            # Leave a small transport margin; Rust's own deadline is authoritative.
            timeout = max(0, args.deadline_ms / 1000 - (time.monotonic() - started) - 0.05)
            decision = codex_decide(request, args.model, timeout)
        if decision is not None:
            try:
                proc.stdin.write(json.dumps(decision) + "\n")
                proc.stdin.flush()
            except (BrokenPipeError, OSError):
                pass
        try:
            proc.stdin.close()
        except (BrokenPipeError, OSError):
            pass

    worker = threading.Thread(target=reply, daemon=True)
    worker.start()
    for line in proc.stdout:
        print(line, end="", flush=True)
    proc.wait()
    # Codex runner is bounded by the same deadline. A delayed replay is disposable.
    if args.mode == "codex":
        worker.join(timeout=1)

if __name__ == "__main__":
    main()
