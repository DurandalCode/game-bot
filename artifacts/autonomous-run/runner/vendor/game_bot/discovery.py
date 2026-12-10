import asyncio
from collections.abc import Iterator
from hashlib import sha256
import json
from pathlib import Path
import tempfile
import time
from typing import Literal
from uuid import uuid4

from openai import AsyncOpenAI
from pydantic import BaseModel, ConfigDict, Field, ValidationError

from . import motion_discovery
from .analyst import _codex_usage, _schema
from .arena import Arena, ArenaAdapter, ArenaRules, Point, estimated_reward
from .domain import Observation, Strategy
from .engine import Match
from .motion_arena import MOTION_ARENAS
from .reward_config import FieldCondition, RewardOverride
from .storage import Store, clean


MIN_REPEATS = 2
PROMPT = """Check these player-visible game records for an unannounced mechanics change.
Use only the supplied JSON. Each row has the pre-move observation and the command result.
The advertised food value is a hint, while outcome.reward is the actual reward.
A field may appear without changing gameplay. Consider alternative explanations.
Identify the smallest rule consistent with the observations, or report unchanged or
insufficient_evidence when warranted. Cite at most eight exact turn IDs, including comparable
pickups before and after any suspected change. Keep the explanation under 1000 characters.
If you find a conditional reward rule, give one JSON reward_override suitable for scoring new
moves. Conditions are ANDed. A path is relative to the food or observation and may use a string
array index. A missing field does not match. Predictions use the unmodified reward for other cases.
For verification, propose replaying two cited single-food pickups after the suspected change:
an affected pickup and an unaffected pickup of the same kind. Predict each reward.
Explain what that controlled comparison tests. Use null when you cannot support a claim or probe."""


class Probe(BaseModel):
    model_config = ConfigDict(extra="forbid")

    affected_turn: int
    control_turn: int
    affected_reward: int
    control_reward: int


class Diagnosis(BaseModel):
    model_config = ConfigDict(extra="forbid")

    status: Literal["changed", "unchanged", "insufficient_evidence"]
    explanation: str = Field(min_length=1, max_length=2400)
    evidence: list[int] = Field(max_length=12)
    reward_override: RewardOverride | None
    verification: Probe | None


class DiscoveryArena(Arena):
    """Keep the private reward mechanic behind the same adapter as the normal match."""

    def __init__(self, round_id: str, seed: int, turns: int, changed: bool):
        super().__init__(round_id, seed, turns)
        self.rollout_tick = turns // 2
        self.changed = changed

    def add_traits(self, food: dict) -> dict:
        if self.tick >= self.rollout_tick:
            food = {**food, "traits": {"charged": sum(food["position"]) % 2 == 0}}
        return food

    def food_reward(self, kind: int, position: Point) -> int:
        item = self.add_traits({"kind": kind, "position": position})
        if self.changed and kind == 1 and item.get("traits", {}).get("charged"):
            return 4
        return super().food_reward(kind, position)

    def observe(self, bot_id: str, snapshot: dict | None = None) -> Observation:
        observation = super().observe(bot_id, snapshot)
        observation.state["food"] = [self.add_traits(item) for item in observation.state["food"]]
        return observation


async def record_case(store: Store, seed: int, turns: int, changed: bool, arena_type=DiscoveryArena):
    match_id = uuid4().hex
    arena = arena_type(match_id, seed, turns, changed)
    rules = ArenaRules()
    store.create(match_id, seed, turns, Strategy())
    match = Match(match_id, ArenaAdapter(arena, rules), rules, store, None, interval=0)
    await match.run()
    return arena, store.logs / f"{match_id}.jsonl"


def blind_input(log: Path) -> dict:
    rows = []
    with log.open(encoding="utf-8") as file:
        for line in file:
            event = json.loads(line)
            if event["event"] != "turn" or event["submission"] != "confirmed":
                continue
            observation = event["observation"]
            rows.append({
                "tick": event["tick"], "action": event["action"],
                "observation": {
                    "head": observation["body"][0] if observation["body"] else None,
                    "points": observation["points"], "food": observation["food"],
                },
                "outcome": event["outcome"],
            })
    return {"schema_version": 1, "turns": rows}


def pickups(payload: dict) -> Iterator[tuple[int, dict, dict, int]]:
    for row in payload["turns"]:
        observation, outcome = row["observation"], row["outcome"]
        if outcome["collision"] or outcome["reward"] <= 0:
            continue
        for food in observation["food"]:
            if food["position"] == outcome["head"]:
                yield row["tick"], observation, food, outcome["reward"]
                break


def heuristic(payload: dict) -> Diagnosis:
    """Compare actual and advertised rewards grouped by visible food kind."""
    events = list(pickups(payload))
    for index, (tick, _, item, reward) in enumerate(events):
        if reward == item["value"]:
            continue
        same_kind = [entry for entry in events if entry[2]["kind"] == item["kind"]]
        before = [entry for entry in same_kind if entry[0] < tick and entry[2]["value"] == entry[3]]
        repeats = [entry for entry in same_kind if entry[0] >= tick and entry[3] == reward]
        if len(before) < MIN_REPEATS or len(repeats) < MIN_REPEATS:
            continue
        evidence = [before[0][0], before[-1][0], tick, repeats[-1][0]]
        if any(entry[0] >= tick and entry[3] != reward for entry in same_kind):
            return Diagnosis(status="changed", evidence=evidence, reward_override=None, verification=None,
                             explanation="This food kind sometimes pays a different reward. Its label alone "
                                         "does not explain when, so a kind-wide setting would be wrong.")
        control = next((entry for entry in events[index + 1:] if entry[2]["kind"] != item["kind"]), None)
        return Diagnosis(
            status="changed", evidence=evidence,
            explanation="A repeated reward differs from the advertised value for the same food kind.",
            reward_override=RewardOverride(reward=reward, conditions=(
                FieldCondition(source="food", path=("kind",), op="eq", value=item["kind"]),
            )),
            verification=Probe(affected_turn=tick, control_turn=control[0], affected_reward=reward,
                               control_reward=control[3]) if control else None,
        )
    anomalous = [entry[0] for entry in events if entry[2]["value"] != entry[3]]
    if anomalous or len(events) < 2 * MIN_REPEATS:
        return Diagnosis(status="insufficient_evidence", evidence=anomalous[:8], reward_override=None,
                         verification=None, explanation="Too few comparable pickups to infer a change.")
    comparisons = [entry for entry in events if entry[2]["kind"] == events[0][2]["kind"]]
    return Diagnosis(status="unchanged", evidence=[comparisons[0][0], comparisons[-1][0]], reward_override=None,
                     verification=None, explanation="Observed rewards matched their advertised values.")


def grade(arena: DiscoveryArena, payload: dict, diagnosis: Diagnosis) -> dict:
    events = {entry[0]: entry for entry in pickups(payload)}
    before = [events[tick] for tick in diagnosis.evidence if tick in events and tick < arena.rollout_tick]
    after = [events[tick] for tick in diagnosis.evidence if tick in events and tick >= arena.rollout_tick]
    observed_turns = {row["tick"] for row in payload["turns"]}
    supported = all(tick in observed_turns for tick in diagnosis.evidence)
    ordinary_kinds = {item["kind"] for _, _, item, paid in before if item["value"] == paid}
    spans_change = any(item["kind"] in ordinary_kinds and item["value"] != paid for _, _, item, paid in after)
    correct_status = diagnosis.status == ("changed" if arena.changed else "unchanged")
    override = diagnosis.reward_override
    correct_override = None
    verified_probe = None
    if arena.changed:
        rules = arena.rules
        strategy = Strategy(reward_overrides=(override,) if override else ())
        replay = DiscoveryArena("verification", arena.seed, arena.turns, True)
        replay.tick = arena.rollout_tick
        # Check the prediction on an unseen grid, independent of which pickups the bots made.
        observed_positions = {tuple(entry[2]["position"]) for entry in events.values()}
        correct_override = override is not None and all(
            estimated_reward({"food": [item]}, item, rules, strategy) == replay.food_reward(kind, position)
            for position in replay.cells if position not in observed_positions
            for kind in (1, 5)
            for item in (replay.add_traits({"position": position, "kind": kind, "value": rules.reward(kind)}),)
        )
        verified_probe = check_probe(diagnosis.verification, events, replay)
    control_kinds = ordinary_kinds & {item["kind"] for _, _, item, paid in after if item["value"] == paid}
    grounded = supported and (spans_change if arena.changed else bool(control_kinds))
    passed = correct_status and grounded and (
        correct_override and verified_probe if arena.changed else override is None and diagnosis.verification is None
    )
    return {
        "status_correct": correct_status, "grounded": grounded,
        "override_matches_holdout": correct_override, "verification_passes": verified_probe,
        "passed": passed,
    }


def check_probe(probe: Probe | None, events: dict, arena: DiscoveryArena) -> bool:
    if probe is None or min(probe.affected_turn, probe.control_turn) < arena.rollout_tick:
        return False
    affected = events.get(probe.affected_turn)
    control = events.get(probe.control_turn)
    if not affected or not control:
        return False
    _, _, sample, _ = affected
    _, _, comparison, _ = control
    actual = replay_pickup(arena, sample)
    baseline = replay_pickup(arena, comparison)
    return (
        sample["kind"] == comparison["kind"]
        and actual != sample["value"] and baseline == comparison["value"]
        and probe.affected_reward == actual and probe.control_reward == baseline
    )


def replay_pickup(arena: DiscoveryArena, item: dict) -> int:
    replay = DiscoveryArena("probe", arena.seed, arena.turns, arena.changed)
    replay.tick = arena.rollout_tick
    position = tuple(item["position"])
    x, y, z = position
    step = -1 if x else 1
    replay.obstacles.clear()
    replay.food = {position: item["kind"]}
    actions = {}
    for bot, snake in replay.snakes.items():
        snake.body = [(x + step, y, z)] if bot == "player" else []
        snake.respawn_tick = replay.turns
        actions[bot] = ("x+" if x else "x-") if bot == "player" else "wait"
    return replay.advance(actions)["player"]["reward"]


async def subprocess_json(command: list[str], payload: bytes, cwd: Path | None = None) -> bytes:
    process = await asyncio.create_subprocess_exec(
        *command, cwd=cwd, stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE,
    )
    try:
        stdout, _ = await process.communicate(payload)
    except asyncio.CancelledError:
        if process.returncode is None:
            process.kill()
            await process.wait()
        raise
    if process.returncode != 0:
        raise RuntimeError(f"{Path(command[0]).name} exited with status {process.returncode}.")
    return stdout


async def codex_structured(payload: bytes, model: str, prompt: str, output, effort: str = "low"):
    schema = _schema(output.model_json_schema())
    with tempfile.TemporaryDirectory(prefix="game-bot-discovery-") as directory:
        cwd = Path(directory)
        (cwd / "schema.json").write_text(json.dumps(schema), encoding="utf-8")
        stdout = await subprocess_json([
            "codex", "exec", "--ephemeral", "--ignore-user-config", "--skip-git-repo-check",
            "--sandbox", "read-only", "--disable", "shell_tool", "--json", "--model", model,
            "-c", 'approval_policy="never"', "-c", 'web_search="disabled"',
            "-c", f'model_reasoning_effort="{effort}"',
            "--output-schema", "schema.json", "--output-last-message", "result.json", "-",
        ], prompt.encode() + b"\n" + payload, cwd)
        return output.model_validate_json((cwd / "result.json").read_bytes()), _codex_usage(stdout)


async def analyze(provider: str, payload: bytes, model: str, rust_bin: Path | None, scenario: str):
    movement = scenario != "reward"
    diagnosis_type = motion_discovery.MovementDiagnosis if movement else Diagnosis
    prompt = motion_discovery.PROMPT if movement else PROMPT
    if provider == "heuristic":
        solver = motion_discovery.heuristic if movement else heuristic
        return solver(json.loads(payload)), {}
    if provider == "rust":
        if rust_bin is None:
            raise ValueError("Provide --rust-bin with the compiled offline analyzer.")
        command = [str(rust_bin.resolve())]
        if movement:
            command.append("movement")
        return diagnosis_type.model_validate_json(await subprocess_json(command, payload)), {}
    if provider == "codex":
        return await codex_structured(payload, model, prompt, diagnosis_type)

    schema = _schema(diagnosis_type.model_json_schema())
    async with AsyncOpenAI(max_retries=0) as client:
        response = await client.responses.create(
            model=model, instructions=prompt, input=payload.decode(), reasoning={"effort": "low"},
            text={"format": {"type": "json_schema", "name": "mechanics_diagnosis", "strict": True,
                             "schema": schema}},
            max_output_tokens=2200,
        )
    if response.status != "completed" or not response.output_text:
        raise ValueError("The diagnosis did not complete.")
    usage = response.usage.model_dump() if response.usage else {}
    return diagnosis_type.model_validate_json(response.output_text), usage


async def run_discovery(args) -> dict:
    if not 20 <= args.turns <= 1000 or not 0 <= args.seed < 2**63 or not 0 < args.timeout <= 300:
        raise ValueError("Use 20–1000 turns, a nonnegative 63-bit seed and a timeout of up to 300 seconds.")
    if "rust" in args.provider and (args.rust_bin is None or not args.rust_bin.is_file()):
        raise ValueError("Provide --rust-bin with the compiled offline analyzer.")
    store = Store(args.data_dir / "discovery" / uuid4().hex)
    movement = args.scenario in MOTION_ARENAS
    arena_type = MOTION_ARENAS.get(args.scenario, DiscoveryArena)
    input_from_log = motion_discovery.blind_input if movement else blind_input
    score = motion_discovery.grade if movement else grade
    report = {
        "seed": args.seed, "turns": args.turns, "scenario": args.scenario,
        "llm_model": args.model if {"openai", "codex"}.intersection(args.provider) else None,
        "cases": {}, "provider_errors": 0,
    }
    try:
        for name, changed in (("silent_change", True), ("schema_only_control", False)):
            arena, log = await record_case(store, args.seed, args.turns, changed, arena_type)
            case = input_from_log(log)
            payload = json.dumps(case, separators=(",", ":"), ensure_ascii=False).encode()
            input_path = store.directory / f"{name}.input.json"
            input_path.write_bytes(payload)
            results = {}
            for provider in dict.fromkeys(args.provider):
                started = time.monotonic()
                try:
                    async with asyncio.timeout(args.timeout):
                        result, usage = await analyze(provider, payload, args.model, args.rust_bin, args.scenario)
                    results[provider] = {
                        "diagnosis": result.model_dump(), "grade": score(arena, case, result), "usage": usage,
                    }
                except ValidationError as error:
                    results[provider] = {
                        "error": "ValidationError",
                        "invalid_fields": [
                            {"path": list(issue["loc"]), "type": issue["type"]}
                            for issue in error.errors(include_url=False, include_context=False, include_input=False)
                        ],
                    }
                    report["provider_errors"] += 1
                except Exception as error:
                    results[provider] = {"error": type(error).__name__}
                    report["provider_errors"] += 1
                results[provider]["elapsed_seconds"] = round(time.monotonic() - started, 6)
            report["cases"][name] = {
                "input": str(input_path), "input_sha256": sha256(payload).hexdigest(),
                "match_log": str(log), "rollout_tick": arena.rollout_tick,
                "providers": results,
            }
            if movement:
                report["cases"][name]["successful_steps"] = len(motion_discovery.successful_steps(case))
            else:
                report["cases"][name]["confirmed_pickups"] = sum(1 for _ in pickups(case))
        path = store.directory / "report.json"
        result = clean({**report, "report": str(path)}, store.secrets)
        path.write_text(json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        return result
    finally:
        store.close()
