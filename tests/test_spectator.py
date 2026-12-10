import gzip
import json

import pytest

from game_bot.spectator import Spectator, html


def test_spectator_reads_new_ticks_from_flushed_gzip_without_duplicates(tmp_path):
    log = tmp_path / "match.jsonl.gz"
    spectator = Spectator(log)
    profile = {"test": {"backend": "rust"}}
    start = {
        "event": "match_started", "id": "test", "seed": 1, "map": [4, 4, 4],
        "turns": 2, "tick_ms": 300, "lives": 8, "profiles": profile,
    }

    def frame(tick):
        return {
            "event": "tick", "tick": tick,
            "world": {
                "tick": tick, "obstacles": [[2, 2, 2]],
                "food": [{"position": [1, 1, 1], "kind": 5}],
                "snakes": {"test": {"body": [[3, 0, 0]], "points": tick, "collisions": 0}},
                "rules": {"horizontal_wrap": bool(tick)},
                "rule_change": {"effective_tick": 1, "changes": {"horizontal_wrap": True}} if tick else None,
            },
            "targets": {"test": [0, 0, 0]} if tick else {},
            "applied": {"test": "x+"}, "outcomes": {"test": {"collision": False}},
            "missed": [],
        }

    with gzip.open(log, "wt", encoding="utf-8") as file:
        for row in (start, frame(0)):
            file.write(json.dumps(row) + "\n")
        file.flush()
        spectator.read_new()
        assert [row["tick"] for row in spectator.payload()["frames"]] == [0]
        assert not spectator.finished
        file.write(json.dumps(frame(1)) + "\n")
        file.flush()
        spectator.read_new()
        assert [row["tick"] for row in spectator.payload(0)["frames"]] == [1]
        assert spectator.payload(0)["frames"][0]["food"] == [[1, 1, 1, 5]]
        file.write(json.dumps({"event": "match_finished", "world": frame(2)["world"]}) + "\n")
    spectator.read_new()
    spectator.read_new()
    assert [row["tick"] for row in spectator.frames] == [0, 1, 2]
    assert spectator.finished
    assert len([event for event in spectator.events if "пересёк" in event["message"]]) == 1


def test_embedded_replay_escapes_script_end_tag():
    template = '<script type="application/json">__MATCH_DATA__</script>'
    assert html(template, {"text": "</script>"}) == '<script type="application/json">{"text":"\\u003c/script>"}</script>'
    assert html(template) == '<script type="application/json">null</script>'
    with pytest.raises(ValueError):
        html("<html></html>")
