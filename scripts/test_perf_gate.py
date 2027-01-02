# SPDX-License-Identifier: Apache-2.0
from __future__ import annotations

import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

try:
    from . import perf_gate, perf_inputs
except ImportError:
    sys.path.insert(0, str(Path(__file__).parent))
    import perf_gate
    import perf_inputs

# Stands in for valgrind: it runs the command, which states its own cost in the
# log that the gate reads.
COUNTER = """#!/bin/sh
for word in "$@"; do
  case "$word" in --log-file=*) export FAKE_LOG=${word#--log-file=} ;; esac
done
while [ "${1#--}" != "$1" ]; do shift; done
exec "$@"
"""

# Stands in for a build. `BEHAVIOR` may end it early. A command on a generated
# input costs in proportion to its size, and that input holds `size` bodies.
BUILD = """#!/bin/sh
case "$1" in query) source=$3 ;; *) source=$2 ;; esac
size=$(basename "$source" | sed -n 's/.*-\\([0-9]*\\)\\.[a-z]*$/\\1/p')
[ -z "$FAKE_LOG" ] || echo "==1== I   refs:      $((COST * ${size:-1}))" > "$FAKE_LOG"
BEHAVIOR
case "$1" in
  convert) : > "$4" ;;
  query) echo "{\\"payload\\": {\\"geometry.bodies\\": $size}}" ;;
esac
"""


def refuse(command: str, code: str = "unsupported_dialect") -> str:
    return f"""[ "$1" != {command} ] || {{ echo '{{"refusal": {{"code": "{code}"}}}}'; exit 1; }}"""


class VerdictTests(unittest.TestCase):
    def run_gate(
        self, base: str = "", head: str = "", *, head_cost: int = 1000, only: str = "^step/",
        arguments: tuple[str, ...] = (),
    ) -> int:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, cost, behavior in (("base", 1000, base), ("head", head_cost, head)):
                (root / name).write_text(BUILD.replace("COST", str(cost)).replace("BEHAVIOR", behavior))
                (root / name).chmod(0o755)
            counter = root / "counter"
            counter.write_text(COUNTER)
            counter.chmod(0o755)
            return subprocess.run(
                [sys.executable, perf_gate.__file__, "--base", root / "base", "--head", root / "head",
                 "--counter", "cachegrind", "--only", only, *arguments],
                env={**os.environ, "VALGRIND": str(counter), "GITHUB_STEP_SUMMARY": ""},
                capture_output=True,
            ).returncode

    def test_a_command_that_costs_more_than_the_limit_fails_the_gate(self) -> None:
        self.assertEqual(self.run_gate(head_cost=1200), 0)
        self.assertEqual(self.run_gate(head_cost=1300), 3)

    def test_only_check_may_exit_1_and_only_for_findings(self) -> None:
        self.assertEqual(self.run_gate(head=refuse("dump")), 2)
        self.assertEqual(self.run_gate(head=refuse("convert")), 2)
        self.assertEqual(self.run_gate(head=refuse("check")), 2)
        self.assertEqual(self.run_gate(head=refuse("check", "check_failed")), 0)

    def test_a_command_that_only_the_head_build_runs_is_not_a_failure(self) -> None:
        self.assertEqual(self.run_gate(base=refuse("convert")), 0)

    def test_a_command_that_the_base_build_does_not_finish_is_not_compared(self) -> None:
        hang = '[ "$1" = --version ] || exec sleep 60'
        self.assertEqual(self.run_gate(base=hang, head_cost=10000, arguments=("--timeout", "1")), 2)
        uncounted = '[ "$1" = --version ] || [ -z "$FAKE_LOG" ] || : > "$FAKE_LOG"'
        self.assertEqual(self.run_gate(base=uncounted), 2)

    def test_a_run_that_compares_nothing_of_a_codec_is_not_green(self) -> None:
        self.assertEqual(self.run_gate(base="exit 2"), 3)
        self.assertEqual(self.run_gate(base="exit 2", head="exit 2"), 2)

    def test_a_missing_fixture_fails_the_gate(self) -> None:
        jobs = perf_gate.fixture_jobs("step", "corpus/absent.stp", "usda")
        with mock.patch.object(perf_gate, "JOBS", jobs), mock.patch.object(
                sys, "argv", ["perf_gate", "--base", "b", "--head", "h", "--counter", "cachegrind",
                              "--only", "^step/"]), mock.patch.object(
                perf_gate, "measure", return_value=perf_gate.Sample(0, 1, True, "")), \
                contextlib.redirect_stdout(io.StringIO()), mock.patch.dict(
                    os.environ, {"GITHUB_STEP_SUMMARY": ""}):
            self.assertEqual(perf_gate.main(), 2)

    def test_every_fixture_of_the_jobs_is_in_the_repository(self) -> None:
        for job in perf_gate.JOBS:
            self.assertTrue((perf_gate.ROOT / job.input.path).is_file(), job.input.path)

    def test_a_growth_input_that_the_base_build_cannot_write_is_not_green(self) -> None:
        self.assertEqual(self.run_gate(only="^step-bodies$"), 0)
        self.assertEqual(self.run_gate(base=refuse("convert"), only="^step-bodies$"), 3)
        self.assertEqual(
            self.run_gate(base=refuse("convert"), head=refuse("convert"), only="^step-bodies$"), 2)

    def test_a_hung_conversion_or_body_count_ends_at_the_timeout(self) -> None:
        for command in ("convert", "query"):
            hang = f'[ "$1" != {command} ] || exec sleep 60'
            with self.subTest(command):
                self.assertEqual(
                    self.run_gate(base=hang, only="^step-bodies$", arguments=("--timeout", "1")), 3)

    def test_growth_fails_only_when_the_change_makes_it_superlinear(self) -> None:
        self.assertIsNone(perf_gate.growth_failure("bodies", 2.0, 2.2, 2.3))
        self.assertIsNone(perf_gate.growth_failure("bodies", 3.4, 3.5, 2.3))
        self.assertIsNotNone(perf_gate.growth_failure("bodies", 2.0, 3.5, 2.3))
        self.assertIsNotNone(perf_gate.growth_failure("bodies", None, 3.5, 2.3))


class InputTests(unittest.TestCase):
    def test_a_generated_input_depends_only_on_its_size(self) -> None:
        self.assertEqual(perf_inputs.catia_bodies(3), perf_inputs.catia_bodies(3))
        self.assertLess(len(perf_inputs.catia_bodies(3)), len(perf_inputs.catia_bodies(6)))

    def test_a_catpart_refuses_more_bodies_than_its_references_can_name(self) -> None:
        with self.assertRaises(ValueError):
            perf_inputs.catia_bodies(0x10000)


if __name__ == "__main__":
    unittest.main()
