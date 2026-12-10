import unittest

from arena_input import arena_turns
from detect import ConfirmedTurn, Detector, detect


TARGET = [2, 1, 1]


def pickup(tick, reward, *, kind=5, player="player", match_id="round", **effects):
    return ConfirmedTurn(
        match_id, player, tick, "x+",
        {"body": [[1, 1, 1]], "food": [{"position": TARGET, "kind": kind, "value": 99}]},
        {"head": TARGET, "collision": False, "respawned": False,
         "points_delta": reward, "reward": reward, **effects},
    )


class EvidenceTests(unittest.TestCase):
    def test_clean_pickup_uses_confirmed_score_increase(self):
        turn = pickup(8, 11)
        del turn.outcome["reward"]
        self.assertEqual(Detector().consume(turn), [{
            "event": "food_reward_witness", "match_id": "round", "player": "player", "tick": 8,
            "available_at_tick": 9, "food_kind": 5, "reward": 11,
        }])

    def test_simultaneous_penalty_never_creates_evidence(self):
        for effects in ({"points_delta": 7}, {"penalty": 4}, {"collision": True}, {"respawned": True}):
            with self.subTest(effects=effects):
                detector = Detector()
                detector.consume(pickup(1, 2))
                detector.consume(pickup(5, 2))
                self.assertEqual(detector.consume(pickup(9, 11, **effects)), [])
                signal = detector.consume(pickup(14, 11))[-1]
                self.assertEqual(signal["status"], "suspected")
                self.assertEqual(signal["evidence_ticks"]["new"], [14])

    def test_without_unique_visible_food_no_witness(self):
        for food in ([], [{"position": [3, 1, 1], "kind": 5}], [{"position": TARGET, "kind": 5}] * 2):
            with self.subTest(food=food):
                turn = pickup(1, 11)
                turn.observation["food"] = food
                self.assertEqual(Detector().consume(turn), [])

    def test_duplicate_never_advances_evidence(self):
        detector = Detector()
        detector.consume(pickup(1, 2))
        self.assertEqual(detector.consume(pickup(1, 2)), [])
        self.assertEqual(len(detector.consume(pickup(2, 11))), 1)
        detector.consume(pickup(3, 11))
        self.assertEqual(detector.consume(pickup(7, 2))[-1]["status"], "suspected")
        self.assertEqual(detector.consume(pickup(7, 2)), [])
        self.assertEqual(detector.consume(pickup(3, 11)), [])
        self.assertEqual(detector.consume(pickup(8, 2))[-1]["evidence_ticks"], {"old": [2, 3], "new": [7, 8]})

    def test_change_needs_two_observations_per_regime_and_is_local(self):
        detector = Detector()
        detector.consume(pickup(1, 2))
        detector.consume(pickup(2, 2))
        detector.consume(pickup(19, 11, kind=1))
        suspected = detector.consume(pickup(21, 11))[-1]
        self.assertEqual(suspected["status"], "suspected")
        for unrelated in (pickup(22, 11, player="rival"), pickup(22, 11, match_id="another")):
            self.assertEqual(len(detector.consume(unrelated)), 1)
        self.assertEqual(detector.consume(pickup(24, 11))[-1], {
            "event": "rule_change", "hypothesis": "food_reward_changed", "status": "confirmed",
            "match_id": "round", "player": "player", "food_kind": 5, "tick": 24, "available_at_tick": 25,
            "old_value": 2, "new_value": 11, "evidence_ticks": {"old": [1, 2], "new": [21, 24]},
        })
        self.assertEqual(len(detector.consume(pickup(25, 11))), 1)

    def test_candidate_retracted_on_contradictory_pickup(self):
        detector = Detector()
        for tick, reward in enumerate((2, 2, 11)):
            detector.consume(pickup(tick, reward))
        self.assertEqual(detector.consume(pickup(3, 2))[-1]["status"], "retracted")
        self.assertEqual(detector.consume(pickup(4, 11))[-1]["evidence_ticks"]["old"], [1, 3])

    def test_three_values_restart_baseline_learning(self):
        detector = Detector()
        for tick, reward in enumerate((2, 2, 11)):
            detector.consume(pickup(tick, reward))
        self.assertEqual(detector.consume(pickup(3, 7))[-1]["status"], "retracted")
        self.assertEqual(len(detector.consume(pickup(4, 7))), 1)
        signal = detector.consume(pickup(5, 11))[-1]
        self.assertEqual(signal["evidence_ticks"], {"old": [3, 4], "new": [5]})


class AdapterTests(unittest.TestCase):
    def test_live_projection_strips_oracle_and_excludes_fallback(self):
        turn = pickup(8, 11)
        turn.observation["public_rules"] = {"premium_reward": 99}
        row = {"event": "tick", "tick": 8, "world": {"rule_change": {"effective_tick": 8}},
               "commands": {"player": {"action": "x+"}}, "applied": {"player": "x+"},
               "observations": {"player": turn.observation}, "outcomes": {"player": turn.outcome}}
        fallback = {**row, "tick": 7, "commands": {}}
        start = {"event": "match_started", "id": "round", "schedule": {8: 11}}
        projected = list(arena_turns([start, fallback, row], "player"))
        self.assertEqual(len(projected), 1)
        self.assertEqual(set(projected[0]), {"event", "match_id", "player", "tick", "action", "observation", "outcome"})
        self.assertEqual(projected[0]["observation"], {"body": [[1, 1, 1]], "food": [{"kind": 5, "position": TARGET}]})
        self.assertEqual(next(detect(projected))["reward"], 11)

    def test_split_outcome_is_joined_only_if_it_matches(self):
        turn = pickup(8, 11)
        submitted = {"event": "turn", "match_id": "log", "round_id": "round", "tick": 8,
                     "bot_id": "player", "action": "x+", "submission": "accepted",
                     "observation": turn.observation}
        result = {"event": "turn_outcome", "match_id": "log", "round_id": "round", "tick": 8,
                  "action": "x+", "outcome": turn.outcome}
        rejected = {**submitted, "tick": 7, "submission": "rejected", "outcome": turn.outcome}
        rows = [rejected, submitted, {**result, "action": "x-"}, {**result, "tick": 7}, result, result]
        self.assertEqual([event["tick"] for event in detect(arena_turns(rows, "player"))], [8])


if __name__ == "__main__":
    unittest.main()
