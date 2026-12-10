"""Log profile recommendations from snapshots or a local arena replay."""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass
import gzip
import json
from pathlib import Path
import sys
from typing import Union


SCHEMA_VERSION = 1
ACCEPTED = ("fact", "confirmed_hypothesis")
STATUSES = (*ACCEPTED, "unconfirmed", "retracted")
Scalar = Union[str, int, bool]


def obj(value, field):
    if not isinstance(value, dict):
        raise ValueError(f"{field}: expected an object")
    return value


def label(value, field):
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{field}: expected a nonempty string")
    return value


def tick(value, field, minimum=0):
    if type(value) is not int or value < minimum:
        raise ValueError(f"{field}: expected an integer >= {minimum}")
    return value


def scalar(value):
    if type(value) not in (str, int, bool):
        raise ValueError("value: expected a string, integer or boolean")
    return value


def versioned(data):
    data = obj(data, "document")
    if type(data.get("schema_version")) is not int or data["schema_version"] != SCHEMA_VERSION:
        raise ValueError(f"schema_version: expected {SCHEMA_VERSION}")
    return data


@dataclass(frozen=True)
class Profile:
    name: str
    revision: str | int

    @classmethod
    def read(cls, data):
        data = obj(data, "profile")
        revision = data["revision"]
        if type(revision) is int:
            tick(revision, "profile.revision")
        else:
            label(revision, "profile.revision")
        return cls(label(data["name"], "profile.name"), revision)


@dataclass(frozen=True)
class Signal:
    key: str
    value: Scalar
    status: str
    observed_tick: int
    expires_at_tick: int
    evidence_ids: tuple[str, ...]

    @classmethod
    def read(cls, data):
        data = obj(data, "signal")
        status = data["status"]
        if status not in STATUSES:
            raise ValueError(f"signal.status: expected one of {', '.join(STATUSES)}")
        observed = tick(data["observed_tick"], "signal.observed_tick")
        expires = tick(data["expires_at_tick"], "signal.expires_at_tick", observed + 1)
        evidence_ids = data["evidence_ids"]
        if not isinstance(evidence_ids, list) or not evidence_ids:
            raise ValueError("signal.evidence_ids: expected at least one source reference")
        return cls(label(data["key"], "signal.key"), scalar(data["value"]), status,
                   observed, expires, tuple(label(ref, "evidence_id") for ref in evidence_ids))


@dataclass(frozen=True)
class Snapshot:
    round_id: str
    subject: str
    at_tick: int
    remaining_ticks: int
    profile: Profile
    signal: Signal | None

    @classmethod
    def read(cls, data):
        data = versioned(data)
        at_tick = tick(data["at_tick"], "at_tick")
        raw_signal = data["signal"]
        signal = Signal.read(raw_signal) if raw_signal is not None else None
        if signal is not None and signal.observed_tick > at_tick:
            raise ValueError("signal.observed_tick is later than at_tick")
        return cls(
            label(data["round_id"], "round_id"), label(data["subject"], "subject"),
            at_tick, tick(data["remaining_ticks"], "remaining_ticks"),
            Profile.read(data["profile"]), signal,
        )


@dataclass(frozen=True)
class Applicability:
    key: str
    value: Scalar
    preferred: Profile
    min_remaining_ticks: int
    ttl_ticks: int
    reason: str


@dataclass(frozen=True)
class Policy:
    revision: str
    profiles: frozenset[Profile]
    applicability: dict[tuple[str, type, Scalar], Applicability]

    @classmethod
    def read(cls, data):
        data = versioned(data)
        raw_profiles = data["profiles"]
        if not isinstance(raw_profiles, list) or len(raw_profiles) < 2:
            raise ValueError("profiles: expected at least two fixed profiles")
        profiles = [Profile.read(entry) for entry in raw_profiles]
        by_name = {profile.name: profile for profile in profiles}
        if len(by_name) != len(profiles):
            raise ValueError("profiles: duplicate profile name")
        raw_cases = data["applicability"]
        if not isinstance(raw_cases, list) or not raw_cases:
            raise ValueError("applicability: expected at least one row")
        cases = {}
        for case in raw_cases:
            case = obj(case, "applicability entry")
            key = label(case["signal_key"], "signal_key")
            value = scalar(case["value"])
            selector = key, type(value), value
            if selector in cases:
                raise ValueError(f"duplicate applicability row: {key}={value!r}")
            target = label(case["preferred_profile"], "preferred_profile")
            if target not in by_name:
                raise ValueError(f"unknown preferred profile {target!r}")
            cases[selector] = Applicability(
                key, value, by_name[target],
                tick(case["min_remaining_ticks"], "min_remaining_ticks", 1),
                tick(case["ttl_ticks"], "ttl_ticks", 1),
                label(case["reason"], "reason"),
            )
        return cls(label(data["policy_revision"], "policy_revision"), frozenset(profiles), cases)


def recommend(policy: Policy, snapshot: Snapshot) -> dict:
    signal = snapshot.signal
    current = snapshot.profile
    now = snapshot.at_tick
    end = now + snapshot.remaining_ticks
    expires = min(end, now + 1)
    target = current
    case = None
    if not snapshot.remaining_ticks:
        reason = "round_over"
    elif current not in policy.profiles:
        reason = "profile_revision_not_in_policy"
    elif signal is None:
        reason = "no_signal"
    elif signal.status not in ACCEPTED:
        reason = "signal_not_confirmed"
    elif signal.expires_at_tick <= now:
        reason = "signal_expired"
    elif (case := policy.applicability.get((signal.key, type(signal.value), signal.value))) is None:
        reason = "no_applicable_row"
    else:
        deadline = min(end, signal.expires_at_tick, signal.observed_tick + case.ttl_ticks)
        if deadline <= now:
            reason = "applicability_ttl_expired"
        elif current == case.preferred:
            reason = "already_preferred"
            expires = deadline
        elif snapshot.remaining_ticks < case.min_remaining_ticks:
            reason = "insufficient_round_time"
        else:
            reason = "switch_supported"
            target = case.preferred
            expires = min(deadline, end - case.min_remaining_ticks + 1)
    return {
        "schema_version": SCHEMA_VERSION,
        "round_id": snapshot.round_id,
        "subject": snapshot.subject,
        "at_tick": now,
        "remaining_ticks": snapshot.remaining_ticks,
        "expires_at_tick": expires,
        "mode": "log_only",
        "policy_revision": policy.revision,
        "action": "keep" if current == target else "switch",
        "current_profile": asdict(current),
        "recommended_profile": asdict(target),
        "basis": {
            "code": reason,
            "signal": asdict(signal) if signal is not None else None,
            "applicability": asdict(case) if case is not None else None,
        },
    }


def open_log(path):
    if str(path).endswith(".gz"):
        return gzip.open(path, "rt", encoding="utf-8")
    return path.open(encoding="utf-8")


def json_lines(stream):
    for line_no, line in enumerate(stream, 1):
        if line.strip():
            try:
                yield line_no, obj(json.loads(line), "JSONL line")
            except ValueError as error:
                raise ValueError(f"line {line_no}: {error}") from error


def snake_update(row, round_id, subject, end):
    """Translate the local food detector's premium-reward hypothesis."""
    if row["event"] != "rule_change" or (row["match_id"], row["player"]) != (round_id, subject):
        return None
    if row["hypothesis"] != "food_reward_changed" or row["food_kind"] != 5:
        return None
    statuses = {"confirmed": "confirmed_hypothesis", "suspected": "unconfirmed", "retracted": "retracted"}
    turn = tick(row["tick"], "detector.tick")
    if turn >= end:
        raise ValueError("detector.tick is outside the round")
    observed_tick = turn + 1
    available = tick(row.get("available_at_tick", observed_tick), "available_at_tick", observed_tick)
    source = f"arena:{round_id}:{subject}:tick"
    evidence = obj(row["evidence_ticks"], "evidence_ticks")
    references = [f"{source}:{turn}:detector"]
    for group in ("old", "new"):
        turns = evidence[group]
        if not isinstance(turns, list) or not turns:
            raise ValueError(f"evidence_ticks.{group}: expected a nonempty array")
        for observed in turns:
            observed = tick(observed, f"evidence_ticks.{group}")
            if observed > turn:
                raise ValueError("evidence tick is later than the detector event")
            references.append(f"{source}:{observed}:{group}")
    return available, Signal(
        "premium_reward", scalar(row["new_value"]), statuses[row["status"]],
        observed_tick, max(end, observed_tick + 1), tuple(references),
    )


def detector_updates(stream, round_id, subject, end):
    previous = -1
    for line_no, raw in json_lines(stream):
        try:
            if "schema_version" not in raw and "event" in raw:
                update = snake_update(raw, round_id, subject, end)
                if update is None:
                    continue
                available, signal = update
            else:
                row = versioned(raw)
                if (row["round_id"], row["subject"]) != (round_id, subject):
                    continue
                available = tick(row["available_tick"], "available_tick")
                signal = Signal.read(row["signal"]) if row["signal"] is not None else None
            if available < previous:
                raise ValueError("available_tick must not decrease within a round and subject")
            previous = available
            if signal is not None and signal.observed_tick > available:
                raise ValueError("signal.observed_tick is later than available_tick")
        except (KeyError, ValueError) as error:
            raise ValueError(f"detector line {line_no}: {error}") from error
        yield available, signal


def public_signal(view, key, turn, end, round_id, subject):
    change = view.get("public_rule_change")
    if not change or key not in change["changes"]:
        return None
    if change["visibility"] != "announced":
        return None
    effective = tick(change["effective_tick"], "effective_tick")
    if effective > turn:
        raise ValueError("public rule change is later than the observation")
    reference = f"arena:{round_id}:{subject}:public_rule_revision:{change['revision']}:{key}"
    return Signal(key, scalar(change["changes"][key]), "fact", effective, end, (reference,))


def replay(arena, subject, profile, detector=None, public_rule=None):
    round_id = None
    last_turn = -1
    signal = None
    for line_no, row in json_lines(arena):
        try:
            if row["event"] == "match_started":
                if round_id is not None:
                    raise ValueError("expected one match per arena log")
                round_id = label(row["id"], "match id")
                end = tick(row["turns"], "turns", 1)
                if subject not in obj(row["profiles"], "match profiles"):
                    raise ValueError(f"subject {subject!r} absent from match profiles")
                updates = iter(()) if detector is None else detector_updates(detector, round_id, subject, end)
                update = next(updates, None)
                continue
            if row["event"] != "tick":
                continue
            if round_id is None:
                raise ValueError("tick precedes match_started")
            turn = tick(row["tick"], "tick")
            if not last_turn < turn < end:
                raise ValueError("arena ticks must increase within the match")
            last_turn = turn
            view = obj(row["observations"], "observations")[subject]
            remaining = tick(obj(view, "observation")["turns_remaining"], "turns_remaining", 1)
            if turn + remaining != end:
                raise ValueError("observation and match disagree on round end")
            now = turn + 1
            if public_rule is not None:
                announcement = public_signal(view, public_rule, turn, end, round_id, subject)
                if announcement is not None:
                    signal = announcement
            while update is not None and update[0] <= now:
                _, signal = update
                update = next(updates, None)
        except (KeyError, ValueError) as error:
            raise ValueError(f"arena line {line_no}: {error}") from error
        yield Snapshot(round_id, subject, now, remaining - 1, profile, signal)
    if round_id is None or last_turn == -1:
        raise ValueError("arena log contains no match ticks")


def write_recommendation(policy, snapshot):
    print(json.dumps(recommend(policy, snapshot), ensure_ascii=False), flush=True)


def advise(policy, stream):
    failed = False
    for line_no, line in enumerate(stream, 1):
        if not line.strip():
            continue
        try:
            snapshot = Snapshot.read(json.loads(line))
        except (KeyError, ValueError) as error:
            print(f"input line {line_no}: {error}", file=sys.stderr)
            failed = True
            continue
        write_recommendation(policy, snapshot)
    return int(failed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--policy", type=Path, required=True)
    commands = parser.add_subparsers(dest="command", required=True)
    direct = commands.add_parser("advise", help="read adviser input JSONL")
    direct.add_argument("input", nargs="?", type=Path, help="JSONL[.gz] file, or stdin when omitted")
    arena = commands.add_parser("replay", help="read a local arena log")
    arena.add_argument("input", type=Path, help="arena match.jsonl[.gz]")
    arena.add_argument("--subject", required=True, help="bot ID in the arena log")
    arena.add_argument("--profile", required=True, help="active fixed profile used as replay context")
    arena.add_argument("--revision", required=True, help="revision of the active fixed profile")
    evidence = arena.add_mutually_exclusive_group()
    evidence.add_argument("--detector", type=Path, help="local Snake detector or normalized JSONL[.gz]")
    evidence.add_argument("--public-rule", help="rule key to read from announced changes")
    args = parser.parse_args()
    try:
        with args.policy.open(encoding="utf-8") as file:
            policy = Policy.read(json.load(file))
        if args.command == "advise":
            if args.input is None:
                return advise(policy, sys.stdin)
            with open_log(args.input) as stream:
                return advise(policy, stream)
        profile = Profile.read({"name": args.profile, "revision": args.revision})
        profile = next(
            (entry for entry in policy.profiles if entry.name == profile.name and str(entry.revision) == profile.revision),
            profile,
        )
        with open_log(args.input) as stream:
            if args.detector is None:
                for snapshot in replay(stream, args.subject, profile, public_rule=args.public_rule):
                    write_recommendation(policy, snapshot)
            else:
                with open_log(args.detector) as detector:
                    for snapshot in replay(stream, args.subject, profile, detector=detector):
                        write_recommendation(policy, snapshot)
    except (OSError, EOFError, KeyError, ValueError) as error:
        print(f"adviser: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
