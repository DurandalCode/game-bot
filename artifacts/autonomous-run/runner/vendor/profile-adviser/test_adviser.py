from dataclasses import replace
from io import StringIO
import json
from pathlib import Path
import unittest

from adviser import Policy, Profile, Signal, Snapshot, recommend, replay


HERE = Path(__file__).parent
LOW = Profile("low", "snake-v1")
HIGH = Profile("high", "snake-v1")


def stream(*rows):
    return StringIO("\n".join(map(json.dumps, rows)))


class AdviceTests(unittest.TestCase):
    def setUp(self):
        self.data = json.loads((HERE / "snake-policy.json").read_text(encoding="utf-8"))
        self.policy = Policy.read(self.data)
        self.signal = Signal("premium_reward", 12, "confirmed_hypothesis", 120, 240, ("pickup",))
        self.snapshot = Snapshot("round", "player", 120, 120, LOW, self.signal)

    def test_selects_both_fixed_profiles(self):
        fact = replace(self.signal, value=2, status="fact")
        for current, signal, expected in ((LOW, self.signal, HIGH), (HIGH, fact, LOW)):
            with self.subTest(current=current):
                result = recommend(self.policy, replace(self.snapshot, profile=current, signal=signal))
                self.assertEqual(result["action"], "switch")
                self.assertEqual(result["recommended_profile"], vars(expected))
                self.assertEqual(result["current_profile"], vars(current))
                self.assertEqual(result["expires_at_tick"], 132)
                self.assertEqual(result["basis"]["signal"]["evidence_ids"], ("pickup",))

    def test_maintains_current_profile_without_applicable_current_evidence(self):
        cases = [
            (replace(self.snapshot, signal=None), "no_signal"),
            (replace(self.snapshot, signal=replace(self.signal, status="unconfirmed")), "signal_not_confirmed"),
            (replace(self.snapshot, signal=replace(self.signal, status="retracted")), "signal_not_confirmed"),
            (replace(self.snapshot, signal=replace(self.signal, expires_at_tick=120)), "signal_expired"),
            (replace(self.snapshot, signal=replace(self.signal, value=6)), "no_applicable_row"),
            (replace(self.snapshot, signal=replace(self.signal, value="12")), "no_applicable_row"),
            (replace(self.snapshot, at_tick=132, remaining_ticks=108), "applicability_ttl_expired"),
            (replace(self.snapshot, profile=Profile("low", "unknown")), "profile_revision_not_in_policy"),
            (replace(self.snapshot, profile=HIGH), "already_preferred"),
            (replace(self.snapshot, remaining_ticks=0), "round_over"),
        ]
        for snapshot, code in cases:
            with self.subTest(code=code):
                result = recommend(self.policy, snapshot)
                self.assertEqual(result["action"], "keep")
                self.assertEqual(result["recommended_profile"], vars(snapshot.profile))
                self.assertEqual(result["basis"]["code"], code)

    def test_expiry_respects_evidence_and_round_time(self):
        short_signal = replace(self.signal, expires_at_tick=123)
        rounds = ((self.signal, 2, 122), (short_signal, 120, 123))
        for signal, remaining, deadline in rounds:
            result = recommend(self.policy, replace(self.snapshot, signal=signal, remaining_ticks=remaining))
            self.assertEqual(result["expires_at_tick"], deadline)

        self.data["applicability"][1]["min_remaining_ticks"] = 4
        policy = Policy.read(self.data)
        equal = recommend(policy, replace(self.snapshot, remaining_ticks=4))
        below = recommend(policy, replace(self.snapshot, remaining_ticks=3))
        self.assertEqual((equal["action"], equal["expires_at_tick"]), ("switch", 121))
        self.assertEqual((below["action"], below["basis"]["code"]), ("keep", "insufficient_round_time"))

    def test_duplicate_policy_rows_are_rejected(self):
        self.data["applicability"].append(self.data["applicability"][0])
        with self.assertRaisesRegex(ValueError, "duplicate applicability row"):
            Policy.read(self.data)

    def test_future_observation_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "observed_tick is later"):
            Snapshot.read({
                "schema_version": 1, "round_id": "round", "subject": "player", "at_tick": 120,
                "remaining_ticks": 120, "profile": vars(LOW),
                "signal": {**vars(self.signal), "evidence_ids": ["pickup"], "observed_tick": 121},
            })


class ReplayTests(unittest.TestCase):
    def arena(self):
        return stream(
            {"event": "match_started", "id": "round", "turns": 9, "profiles": {"player": {}}},
            *(
                {"event": "tick", "tick": turn,
                 "world": {"rules": {"premium_reward": 12}},
                 "observations": {"player": {"turns_remaining": 9 - turn}}}
                for turn in range(9)
            ),
        )

    def test_hidden_world_is_ignored(self):
        snapshots = replay(self.arena(), "player", LOW, public_rule="premium_reward")
        self.assertTrue(all(snapshot.signal is None for snapshot in snapshots))

    def test_applies_only_released_detector_events_for_the_selected_round_and_player(self):
        candidate = {
            "event": "rule_change", "match_id": "round", "player": "player", "food_kind": 5,
            "hypothesis": "food_reward_changed", "new_value": 12, "status": "suspected", "tick": 2,
            "evidence_ticks": {"old": [0, 1], "new": [2]},
        }
        confirmed = {
            **candidate, "status": "confirmed", "tick": 3, "available_at_tick": 6,
            "evidence_ticks": {"old": [0, 1], "new": [2, 3]},
        }
        detector = stream(
            {**confirmed, "match_id": "other"},
            {**confirmed, "player": "other"},
            {**confirmed, "food_kind": 1},
            candidate, confirmed,
            {"schema_version": 1, "round_id": "round", "subject": "player", "available_tick": 7, "signal": None},
        )
        snapshots = {snapshot.at_tick: snapshot for snapshot in replay(self.arena(), "player", LOW, detector)}
        self.assertIsNone(snapshots[2].signal)
        self.assertEqual(snapshots[3].signal.status, "unconfirmed")
        self.assertEqual(snapshots[5].signal.status, "unconfirmed")
        self.assertEqual(snapshots[6].signal.status, "confirmed_hypothesis")
        self.assertEqual(snapshots[6].signal.observed_tick, 4)
        self.assertIsNone(snapshots[7].signal)
        self.assertTrue(all(snapshot.profile == LOW for snapshot in snapshots.values()))

    def test_public_fact_uses_announcement_and_tick_after_resolution(self):
        log = stream(
            {"event": "match_started", "id": "round", "turns": 2, "profiles": {"player": {}}},
            {"event": "tick", "tick": 0, "observations": {"player": {
                "turns_remaining": 2, "public_rule_change": {
                    "revision": 1, "effective_tick": 0, "visibility": "announced", "changes": {"premium_reward": 12}
                },
            }}},
        )
        snapshot = next(replay(log, "player", LOW, public_rule="premium_reward"))
        self.assertEqual((snapshot.at_tick, snapshot.remaining_ticks), (1, 1))
        self.assertEqual((snapshot.signal.status, snapshot.signal.value), ("fact", 12))


if __name__ == "__main__":
    unittest.main()
