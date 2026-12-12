import json
import subprocess
import unittest
from pathlib import Path
from terra_player_provider import codex_decide

REQUEST = {"observation": {"roundId": "r", "turnNo": 1, "mice": []}}

class TransportTest(unittest.TestCase):
    def test_codex_success_and_partial_observation(self):
        def runner(cmd, **kwargs):
            self.assertIn("test-terra", cmd)
            self.assertEqual(kwargs["timeout"], 0.5)
            self.assertIn(json.dumps(REQUEST["observation"]), kwargs["input"])
            Path(cmd[cmd.index("--output-last-message") + 1]).write_text('{"roundId":"r","turnNo":1,"mice":[]}')
            return subprocess.CompletedProcess(cmd, 0)
        self.assertEqual(codex_decide(REQUEST, "test-terra", .5, runner)["turnNo"], 1)

    def test_failed_malformed_and_timeout(self):
        def failed(cmd, **kw): return subprocess.CompletedProcess(cmd, 1)
        def malformed(cmd, **kw):
            Path(cmd[cmd.index("--output-last-message") + 1]).write_text('not json')
            return subprocess.CompletedProcess(cmd, 0)
        def timeout(cmd, **kw): raise subprocess.TimeoutExpired(cmd, 1)
        for runner in (failed, malformed, timeout):
            self.assertIsNone(codex_decide(REQUEST, "test-terra", 1, runner))
        self.assertIsNone(codex_decide(REQUEST, "test-terra", 0, failed))

if __name__ == "__main__": unittest.main()
