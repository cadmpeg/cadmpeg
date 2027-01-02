# SPDX-License-Identifier: Apache-2.0
from __future__ import annotations

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

try:
    from . import perf_gate, perf_inputs
except ImportError:
    sys.path.insert(0, str(Path(__file__).parent))
    import perf_gate
    import perf_inputs

# Stands in for valgrind: it states the instructions that `COST` in the binary
# gives for the command.
COUNTER = """#!/bin/sh
for word in "$@"; do
  case "$word" in --log-file=*) log=${word#--log-file=} ;; */cadmpeg-*) . "$word" ;; esac
done
echo "==1== I   refs:      $COST" > "$log"
"""


class VerdictTests(unittest.TestCase):
    def run_gate(self, base_cost: str, head_cost: str) -> int:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, cost in (("cadmpeg-base", base_cost), ("cadmpeg-head", head_cost)):
                (root / name).write_text(f"COST={cost}\n")
            counter = root / "counter"
            counter.write_text(COUNTER)
            counter.chmod(0o755)
            return subprocess.run(
                [sys.executable, perf_gate.__file__, "--base", root / "cadmpeg-base",
                 "--head", root / "cadmpeg-head", "--counter", "cachegrind", "--only", "^step/"],
                env={**os.environ, "VALGRIND": str(counter), "GITHUB_STEP_SUMMARY": ""},
                capture_output=True,
            ).returncode

    def test_a_command_that_costs_more_than_the_limit_fails_the_gate(self) -> None:
        self.assertEqual(self.run_gate("1,000", "1,200"), 0)
        self.assertEqual(self.run_gate("1,000", "1,300"), 1)

    def test_only_a_line_that_the_change_adds_accepts_a_cost(self) -> None:
        old = "step/dump 3.0 an earlier change\n"
        self.assertEqual(perf_gate.accepted(old, old), {})
        added = perf_gate.accepted(old, old + "step/check 1.5 the check reads each face\n")
        self.assertEqual(added, {"step/check": 1.5})
        self.assertIsNone(perf_gate.ratio_failure("step/check", 100, 150, 1.25, added))
        self.assertIsNotNone(perf_gate.ratio_failure("step/check", 100, 151, 1.25, added))

    def test_an_accepted_cost_states_a_reason(self) -> None:
        with self.assertRaises(ValueError):
            perf_gate.accepted("", "step/dump 2.0\n")

    def test_growth_fails_only_when_the_change_makes_it_superlinear(self) -> None:
        self.assertIsNone(perf_gate.growth_failure("bodies", 2.0, 2.2, 2.3, {}))
        self.assertIsNone(perf_gate.growth_failure("bodies", 3.4, 3.5, 2.3, {}))
        self.assertIsNotNone(perf_gate.growth_failure("bodies", 2.0, 3.5, 2.3, {}))
        self.assertIsNotNone(perf_gate.growth_failure("bodies", None, 3.5, 2.3, {}))
        self.assertIsNone(perf_gate.growth_failure("bodies", 2.0, 3.5, 2.3, {"growth:bodies": 3.6}))


class InputTests(unittest.TestCase):
    def test_a_generated_input_depends_only_on_its_size(self) -> None:
        self.assertEqual(perf_inputs.catia_bodies(3), perf_inputs.catia_bodies(3))
        self.assertLess(len(perf_inputs.catia_bodies(3)), len(perf_inputs.catia_bodies(6)))

    def test_a_catpart_refuses_more_bodies_than_its_references_can_name(self) -> None:
        with self.assertRaises(ValueError):
            perf_inputs.catia_bodies(0x10000)


if __name__ == "__main__":
    unittest.main()
