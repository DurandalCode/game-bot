import gzip
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from analyze import main
from historical import historical_report
from referee import analyze_referee
from snake_series import analyze_series


class AnalyzerTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.header = {
            "event": "experiment", "schema_version": 1, "series": "test", "turns": 8, "seeds": [13],
            "target": "player", "roster": {"opponent": "greedy-v1"},
            "profiles": {"low": "fixed", "high": "fixed", "detector": "adaptive", "instant": "oracle"},
            "scenarios": {"AB": {
                "phases": [
                    {"start_tick": 0, "mode": "A", "expected_profile": "low", "rules": {"premium_reward": 2}},
                    {"start_tick": 3, "mode": "B", "expected_profile": "high", "rules": {"premium_reward": 12},
                     "rule_change": {"visibility": "hidden", "changes": {"premium_reward": 12}}},
                ],
                "comparisons": [
                    {"kind": "adaptation_matched_start", "candidate": "detector", "control": "low"},
                    {"kind": "adaptation_other_fixed", "candidate": "detector", "control": "high"},
                    {"kind": "adaptation_vs_oracle", "candidate": "detector", "control": "instant"},
                ],
            }},
        }

    def write_rows(self, name, rows):
        path = self.root / name
        raw = "".join(json.dumps(row) + "\n" for row in rows)
        if name.endswith(".gz"):
            with gzip.open(path, "wt", encoding="utf-8") as file:
                file.write(raw)
        else:
            path.write_text(raw, encoding="utf-8")
        return path

    def compact_run(self, profile, **fields):
        return {
            "event": "run", "match_id": f"AB-13-{profile}", "scenario": "AB", "profile": profile,
            "initial_profile": profile if profile in ("low", "high") else "low",
            "seed": 13, "start_fingerprint": "same-state", "spawn": [1, 2, 3], "roster": self.header["roster"],
            "points": 19, "phase_points": [3, 16], "change_ticks": [3], "premium_events": [{"tick": 4, "reward": 12}],
            "operations": {"missed": 1, "rejected_late": 1, "planning_ms": {"n": 2, "p95": 7}},
            **fields,
        }

    def compact_analysis(self, *runs):
        return analyze_series(self.write_rows("series.jsonl", [self.header, *runs]))

    def test_matched_scores_telemetry_and_separate_oracle(self):
        adaptive = self.compact_run("detector", points=26, phase_points=[2, 24],
                                    detector_evidence=[{"observed_tick": 5, "reward": 12, "old_estimate": 2,
                                                        "detected_tick": 6}],
                                    profile_transitions=[{"tick": 7, "profile": "high"}],
                                    operations={"missed": 2, "rejected_late": 2})
        oracle = self.compact_run("instant", profile_transitions=[{"tick": 3, "profile": "high"}])
        report = self.compact_analysis(adaptive, self.compact_run("low"), self.compact_run("high"), oracle)
        self.assertEqual(report["n_usable_matches"], 4)
        match, other, diagnostic = report["comparisons"]
        self.assertEqual(match["match_points"]["delta_mean"], 7)
        self.assertEqual(other["control"], "high")
        self.assertEqual(match["operations_delta"]["missed"]["mean"], 1)
        self.assertEqual(match["operations_delta"]["planning_ms_p95"]["n"], 0)
        pair, = match["pairs"]
        self.assertEqual([phase["points"]["delta"] for phase in pair["phases"]], [-1, 8])
        response = pair["phases"][1]["candidate"]["response"]
        self.assertEqual(response["change_to_observation_ticks"], 2)
        self.assertEqual(response["change_to_detector_ticks"], 3)
        self.assertEqual(response["observation_to_correct_switch_ticks"], 2)
        self.assertEqual(response["detector_to_correct_switch_ticks"], 1)
        instant = diagnostic["pairs"][0]["phases"][1]["control"]["response"]
        self.assertEqual(instant["change_to_correct_switch_ticks"], 0)
        self.assertTrue(instant["switch_before_observation"])
        self.assertIsNone(instant["observation_to_correct_switch_ticks"])

    def test_false_switches_and_last_move_evidence(self):
        candidate = self.compact_run(
            "detector", premium_events=[{"tick": 7, "reward": 12}],
            detector_evidence=[{"observed_tick": 1, "reward": 2, "old_estimate": 12}],
            profile_transitions=[{"tick": 1, "profile": "high"}, {"tick": 2, "profile": "low"},
                                 {"tick": 4, "profile": "low"}],
        )
        report = self.compact_analysis(candidate, self.compact_run("low"))
        stable, changed = [phase["candidate"]["response"]
                           for phase in report["comparisons"][0]["pairs"][0]["phases"]]
        self.assertEqual(stable["false_switches"], 2)
        self.assertEqual(stable["unexpected_detector_signals"], 1)
        self.assertEqual(changed["false_switches"], 1)
        self.assertEqual(changed["status"], "no_evidence_available_during_phase")
        self.assertEqual(changed["available_evidence_ticks"], [])

    def test_missing_duplicate_unmatched_and_invalid_scores(self):
        self.header["seeds"].extend([14, 15, 16])
        adaptive = self.compact_run("detector")
        mismatched = self.compact_run("low", start_fingerprint="other-state")
        duplicate = self.compact_run("low", seed=14, match_id="repeat")
        invalid = self.compact_run("low", seed=15, match_id="invalid", points=20)
        report = self.compact_analysis(adaptive, mismatched, duplicate, duplicate, invalid)
        match = report["comparisons"][0]
        self.assertEqual(match["n_pairs"], 0)
        self.assertEqual(len(match["excluded"]), 4)
        self.assertIn("начальное состояние", match["excluded"][0]["reason"])
        self.assertEqual(len(report["rejected_runs"]), 2)
        self.assertEqual(main(["series", str(self.root / "series.jsonl"), "--strict",
                               "--output", str(self.root / "rejected.json")]), 2)

    def test_roster_and_starting_profile_are_checked(self):
        candidate = self.compact_run("detector", initial_profile="high")
        report = self.compact_analysis(candidate, self.compact_run("low"), self.compact_run("high", roster={}))
        self.assertIn("разных профилей", report["comparisons"][0]["excluded"][0]["reason"])
        self.assertIn("состав", report["rejected_runs"][0]["reason"])

    def referee_log(self, name, adaptive, score, *, seed=13, spawn=None, cut=False):
        spawn = [1, 2, 3] if spawn is None else spawn
        profiles = {"player": {"adaptive": adaptive, "strategy": {"mode": "balanced"}},
                    "opponent": {"adaptive": False}}
        rows = [{"event": "match_started", "id": name, "seed": seed, "map": [16, 16, 6], "turns": 2,
                 "tick_ms": 100, "lives": 8, "rule_scenario": "AA", "profiles": profiles}]
        points = 0

        def world(tick):
            return {"tick": tick, "size": [16, 16, 6], "turns": 2, "rule_revision": 0, "rule_change": None,
                    "rules": {"premium_reward": 2}, "food": [], "obstacles": [],
                    "snakes": {"player": {"body": [spawn], "points": points}, "opponent": {"points": 0}}}

        for tick in range(2):
            if tick:
                rows.append({"event": "move_rejected", "bot": "player", "reason": "late",
                             "requested_tick": 1, "observed_tick": 1})
            rows.append({"event": "tick", "tick": tick, "world": world(tick),
                         "commands": {"player": {"remaining_ms_at_receipt": 90, "decision": {"planning_ms": 3}}}
                         if not tick else {}, "missed": ["player"] if tick else [],
                         "outcomes": {"player": {"points_delta": score, "collision": False}}})
            points += score
        if not cut:
            rows.append({"event": "match_finished", "world": world(2)})
        self.write_rows(f"{name}.jsonl.gz", rows)

    def analyze_native(self, candidate, control, seed=13):
        plan = {"series": "referee", "target": "player", "scenario": "AA", "pair_id": "pair", "seed": seed,
                "kind": "adaptation_matched_start", "candidate": {"profile": "adaptive", "log": f"{candidate}.jsonl.gz"},
                "control": {"profile": "fixed", "log": f"{control}.jsonl.gz"}}
        return analyze_referee(self.write_rows("plan.jsonl", [plan]))

    def test_gzip_referee_counts_and_rejects_reuse(self):
        self.referee_log("A", True, 2)
        self.referee_log("B", False, 1)
        group, = self.analyze_native("A", "B")["comparisons"]
        pair, = group["pairs"]
        self.assertEqual(pair["match_points"]["delta"], 2)
        self.assertEqual(pair["candidate_operations"]["missed"], 1)
        self.assertEqual(pair["candidate_operations"]["rejected_late"], 1)
        self.assertEqual(pair["candidate_operations"]["accepted_after_open_ms"]["p95"], 10)
        group, = self.analyze_native("A", "A")["comparisons"]
        self.assertEqual(group["n_pairs"], 0)
        self.assertIn("один и тот же журнал", group["excluded"][0]["reason"])

    def test_referee_rejects_different_worlds_and_incomplete_match(self):
        self.referee_log("A", True, 2)
        self.referee_log("B", False, 1, spawn=[4, 5, 6])
        self.referee_log("C", False, 1, cut=True)
        for name, reason in (("B", "стартовое состояние"), ("C", "завершённый матч")):
            group, = self.analyze_native("A", name)["comparisons"]
            self.assertEqual(group["n_pairs"], 0)
            self.assertIn(reason, group["excluded"][0]["reason"])

    def test_shared_map_matches_never_generate_pairs(self):
        path = self.root / "history.json"
        path.write_text(json.dumps({"matches": [{"match_id": "one", "seed": 13,
                                                 "players": {"adaptive": {"points": 9}, "fixed": {"points": 6}}}]}))
        report = historical_report(path)
        self.assertEqual(report["n_shared_matches"], 1)
        self.assertEqual(report["comparisons"], [])
        self.assertEqual(report["n_usable_matches"], 0)


if __name__ == "__main__":
    unittest.main()
