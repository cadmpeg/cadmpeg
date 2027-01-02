#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Compare the instructions that two release builds of cadmpeg execute.

    python3 scripts/perf_gate.py --base BASE_BIN --head HEAD_BIN

Both builds read the same inputs: committed fixtures, files that
`perf_inputs.py` generates, and conversions of those files that the base build
writes. There is no stored baseline.

The gate fails when a command of the head build executes more than `--limit`
times the instructions of the base build, or when doubling a generated input
multiplies the cost of a command by more than `--growth-limit` and by more than
it does on the base build. `.github/workflows/perf.yml` runs it on `main`.

The exit status says whether the head build can be the base of a later run:

* 0: all comparisons passed.
* 3: a command of the head build costs too much, or the base build cannot do
  what the head build does. The head build ran everything.
* 2: something was not compared: a missing fixture, a command that the head
  build cannot run, or a command that the base build did not finish. The later
  run must keep the base of this one.

`dump` and `convert` must exit 0. `check` may also exit 1 for findings.

Instructions are counted with `perf stat` where the machine has a hardware
counter, and with `valgrind --tool=cachegrind` where it does not, which is the
case on hosted runners. Both run with one thread.
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import perf_inputs  # noqa: E402

LIMIT = 1.25
# A linear command about doubles its cost when its input doubles. The margin
# covers sorting and hashing.
GROWTH_LIMIT = 2.3
# The exit statuses. The worst one of a run is the status of the run.
OVER_LIMIT = 3
NOT_COMPARED = 2


@dataclass(frozen=True)
class Fixture:
    path: str


@dataclass(frozen=True)
class Generated:
    """`perf_inputs.<maker>(size)`, converted to `suffix` by the base build."""

    maker: str
    size: int
    suffix: str


@dataclass(frozen=True)
class Job:
    name: str
    input: Fixture | Generated
    op: str


@dataclass(frozen=True)
class Growth:
    """A command on a generated input at `size` and at twice `size`."""

    name: str
    maker: str
    size: int
    suffix: str
    op: str

    def at(self, factor: int) -> Job:
        size = self.size * factor
        return Job(f"{self.name}@{size}", Generated(self.maker, size, self.suffix), self.op)


def fixture_jobs(name: str, path: str, convert: str) -> list[Job]:
    return [Job(f"{name}/{op}", Fixture(path), op) for op in ("dump", "check", convert)]


# One fixture for each main codec, each with `dump`, `check`, and one conversion.
JOBS = [
    *fixture_jobs("sldprt", "corpus/nist-pmi/sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT", "step"),
    *fixture_jobs("f3d", "corpus/f3d/1WireRGBWController.f3d", "step"),
    *fixture_jobs("step", "corpus/nist-pmi/step/nist_ftc_09_asme1_rd.stp", "usda"),
    *fixture_jobs("catia", "corpus/nist-pmi/catia/nist_ftc_07_asme1_rd_ct5290_ra.CATPart", "step"),
    *fixture_jobs("nx", "corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt", "step"),
    *fixture_jobs("creo", "corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5", "step"),
    *fixture_jobs("inventor", "corpus/nist-pmi/inventor/INV_nist_ctc_01_asme1_2021.ipt", "step"),
    *fixture_jobs("fcstd", "corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd", "step"),
    *fixture_jobs("iges", "crates/cadmpeg-codec-iges/tests/golden/fixtures/explicit_void_solid.igs", "step"),
    *fixture_jobs("sat", "corpus/ironcad/Ironcad_2025_simple_test_parts.sat", "step"),
]

GROWTH = [
    Growth("catia-bodies", "catia_bodies", 400, "catpart", "dump"),
    Growth("step-bodies", "catia_bodies", 100, "step", "dump"),
    Growth("step-bodies-check", "catia_bodies", 100, "step", "check"),
    Growth("sldprt-bodies", "catia_bodies", 100, "sldprt", "dump"),
    Growth("iges-bodies", "catia_bodies", 100, "igs", "dump"),
]


def hardware_counter_works() -> bool:
    if not shutil.which("perf"):
        return False
    with tempfile.NamedTemporaryFile("r") as out:
        run = subprocess.run(
            ["perf", "stat", "-x,", "-e", "instructions:u", "-o", out.name, "--", "true"],
            capture_output=True,
        )
        return run.returncode == 0 and re.search(r"^\d+,", out.read(), re.M) is not None


def count_command(counter: str, out: Path, command: list[str]) -> list[str]:
    if counter == "perf":
        return ["perf", "stat", "-x,", "-e", "instructions:u", "-o", str(out), "--", *command]
    return [
        os.environ.get("VALGRIND", "valgrind"), "--tool=cachegrind", "--cache-sim=no",
        "--cachegrind-out-file=/dev/null", f"--log-file={out}", *command,
    ]


def read_count(counter: str, out: Path) -> int | None:
    pattern = r"^(\d+),[^,]*,instructions" if counter == "perf" else r"I\s+refs:\s+([\d,]+)"
    found = re.search(pattern, out.read_text() if out.exists() else "", re.M)
    return int(found[1].replace(",", "")) if found else None


@dataclass(frozen=True)
class Sample:
    status: int
    instructions: int | None
    ok: bool
    detail: str

    @property
    def refused(self) -> bool:
        """The command ran to its end and said no, with an exit status of the CLI."""
        return not self.ok and self.instructions is not None and self.status in (1, 2)


def arguments(binary: Path, source: Path, op: str, work: Path) -> list[str]:
    if op == "check":
        return [str(binary), "check", str(source), "--json"]
    output = work / ("out.cadir.json" if op == "dump" else f"out.{op}")
    verb = "dump" if op == "dump" else "convert"
    return [str(binary), verb, str(source), "-o", str(output)]


def json_field(text: bytes, *path: str) -> object:
    try:
        value = json.loads(text)
        for key in path:
            value = value[key]
    except (ValueError, KeyError, TypeError):
        return None
    return value


def measure(counter: str, command: list[str], op: str | None, work: Path, timeout: int) -> Sample:
    counted = work / "count"
    try:
        run = subprocess.run(
            count_command(counter, counted, command),
            cwd=work,
            env={**os.environ, "CADMPEG_THREADS": "1"},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE if op == "check" else subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return Sample(-1, None, False, f"no result in {timeout} s")
    instructions = read_count(counter, counted)
    # A refusal also exits 1, and costs less than the work that it refuses.
    findings = (op == "check" and run.returncode == 1
                and json_field(run.stdout, "refusal", "code") == "check_failed")
    ok = instructions is not None and (run.returncode == 0 or findings)
    return Sample(run.returncode, instructions, ok,
                  f"exit {run.returncode} {run.stderr.decode(errors='replace')[-300:]}".strip())


def decoded_bodies(binary: Path, source: Path, timeout: int) -> int | str:
    """The number of bodies in `source`, or why there is none."""
    try:
        run = subprocess.run(
            [str(binary), "query", "counts", str(source), "--json"],
            capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        return f"`query counts` gave no result in {timeout} s"
    bodies = json_field(run.stdout, "payload", "geometry.bodies")
    if run.returncode != 0 or not isinstance(bodies, int):
        return f"`query counts` exits {run.returncode} with no body count"
    return bodies


def generate(binary: Path, spec: Generated, directory: Path, timeout: int) -> Path | str:
    """The file that `binary` makes for `spec`, or why it cannot."""
    source = directory / f"{spec.maker}-{spec.size}.catpart"
    source.write_bytes(getattr(perf_inputs, spec.maker)(spec.size))
    target = source.with_suffix(f".{spec.suffix}")
    if target != source:
        try:
            run = subprocess.run(
                [str(binary), "convert", str(source), "-o", str(target), "--force"],
                capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            return f"the conversion to {spec.suffix} gave no result in {timeout} s"
        if run.returncode != 0:
            return (f"the conversion to {spec.suffix} exits {run.returncode}: "
                    f"{run.stderr.decode(errors='replace')[-300:]}")
    # An input that lost bodies would make every cost look good.
    bodies = decoded_bodies(binary, target, timeout)
    if bodies == spec.size:
        return target
    return bodies if isinstance(bodies, str) else f"it decodes {bodies} of {spec.size} bodies"


def build_inputs(
    sides: dict[str, Path], jobs: list[Job], directory: Path, timeout: int,
) -> tuple[dict[Fixture | Generated, Path], list[tuple[int, str]]]:
    """The file of each job that has one, and why the others have none.

    The base build writes the generated inputs, so that both sides read the
    same bytes.
    """
    inputs: dict[Fixture | Generated, Path] = {}
    failures: list[tuple[int, str]] = []
    for side in sides:
        (directory / side).mkdir()
    for spec in dict.fromkeys(job.input for job in jobs):
        if isinstance(spec, Fixture):
            if (ROOT / spec.path).is_file():
                inputs[spec] = ROOT / spec.path
            else:
                failures.append((NOT_COMPARED, f"the fixture {spec.path} is missing"))
            continue
        made = generate(sides["base"], spec, directory / "base", timeout)
        if isinstance(made, Path):
            inputs[spec] = made
            continue
        name = f"{spec.maker}({spec.size}) as {spec.suffix}"
        by_head = generate(sides["head"], spec, directory / "head", timeout)
        if isinstance(by_head, Path):
            failures.append((OVER_LIMIT, f"{name}: the base build cannot make this input: {made}"))
        else:
            failures.append((NOT_COMPARED, f"{name}: no build can make this input: {by_head}"))
    return inputs, failures


def ratio_failure(name: str, base: float, head: float, limit: float) -> str | None:
    ratio = head / base
    if ratio <= limit:
        return None
    return f"{name}: {ratio:.2f} times the base instructions (limit {limit})"


def growth_failure(name: str, base: float | None, head: float, limit: float) -> str | None:
    """Fail superlinear growth that the base build does not already have."""
    if head <= limit or (base is not None and head <= base * 1.1):
        return None
    before = "" if base is None else f", base {base:.2f}"
    return f"growth:{name}: twice the input costs {head:.2f} times the instructions (limit {limit}{before})"


def growth_factor(small: Sample, large: Sample, startup: Sample) -> float:
    """Cost of the larger input over cost of the smaller, without process start."""
    floor = startup.instructions or 0
    return (large.instructions - floor) / max(small.instructions - floor, 1)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True, type=Path)
    parser.add_argument("--head", required=True, type=Path)
    parser.add_argument("--limit", type=float, default=LIMIT)
    parser.add_argument("--growth-limit", type=float, default=GROWTH_LIMIT)
    parser.add_argument("--counter", choices=("auto", "perf", "cachegrind"), default="auto")
    parser.add_argument("--only", help="a regular expression on job names")
    parser.add_argument("--timeout", type=int, default=600, help="seconds for one command")
    parser.add_argument("--workers", type=int, default=os.cpu_count() or 1)
    args = parser.parse_args()

    counter = args.counter
    if counter == "auto":
        counter = "perf" if hardware_counter_works() else "cachegrind"
    sides = {"base": args.base.resolve(), "head": args.head.resolve()}

    growth = [g for g in GROWTH if not args.only or re.search(args.only, g.name)]
    jobs = [j for j in JOBS if not args.only or re.search(args.only, j.name)]
    jobs += [g.at(factor) for g in growth for factor in (1, 2)]

    with tempfile.TemporaryDirectory(prefix="perf-gate-") as scratch:
        directory = Path(scratch)
        inputs, failures = build_inputs(sides, jobs, directory, args.timeout)

        def run(task: tuple[str, Job | None]) -> Sample:
            side, job = task
            work = Path(tempfile.mkdtemp(dir=directory))
            if job is None:
                command, op = [str(sides[side]), "--version"], None
            else:
                command, op = arguments(sides[side], inputs[job.input], job.op, work), job.op
            sample = measure(counter, command, op, work, args.timeout)
            shutil.rmtree(work)
            return sample

        tasks = [(side, None) for side in sides]
        tasks += [(side, job) for job in jobs if job.input in inputs for side in sides]
        with ThreadPoolExecutor(args.workers) as pool:
            samples = dict(zip(tasks, pool.map(run, tasks)))

        rows = [f"Instructions counted with `{counter}`.", "",
                "| job | base | head | head / base |", "|---|---:|---:|---:|"]
        compared: set[str] = set()
        for job in jobs:
            if job.input not in inputs:
                rows.append(f"| {job.name} | no input | | |")
                continue
            base, head = samples["base", job], samples["head", job]
            if not head.ok:
                who = "the head build" if base.ok else "neither build"
                failures.append((NOT_COMPARED, f"{job.name}: {who} cannot run it: {head.detail}"))
                rows.append(f"| {job.name} | | failed | |")
                continue
            if not base.ok:
                if not base.refused:
                    failures.append((NOT_COMPARED,
                                     f"{job.name}: the base build did not finish it: {base.detail}"))
                rows.append(f"| {job.name} | cannot run it: exit {base.status} "
                            f"| {head.instructions / 1e6:.1f} M | |")
                continue
            compared.add(job.name.split("/")[0])
            rows.append(f"| {job.name} | {base.instructions / 1e6:.1f} M | {head.instructions / 1e6:.1f} M "
                        f"| {head.instructions / base.instructions:.3f} |")
            name = job.name.split("@")[0]
            if failure := ratio_failure(name, base.instructions, head.instructions, args.limit):
                failures.append((OVER_LIMIT, failure))
        for codec in dict.fromkeys(j.name.split("/")[0] for j in jobs if isinstance(j.input, Fixture)):
            if codec not in compared:
                # `NOT_COMPARED` is already here if the head build is the cause.
                failures.append((OVER_LIMIT, f"{codec}: no command of this codec was compared"))

        rows += ["", "| growth | base | head |", "|---|---:|---:|"]
        for entry in growth:
            small, large = entry.at(1), entry.at(2)
            if any(("head", job) not in samples or not samples["head", job].ok for job in (small, large)):
                continue
            # Without a base measurement, superlinear growth could be old.
            if any(not (samples["base", job].ok or samples["base", job].refused) for job in (small, large)):
                continue
            bodies = decoded_bodies(sides["head"], inputs[large.input], args.timeout)
            if bodies != large.input.size:
                failures.append((NOT_COMPARED,
                                 f"{entry.name}: the head build reads {large.input.size} bodies as: {bodies}"))
                continue
            factors = {
                side: growth_factor(samples[side, small], samples[side, large], samples[side, None])
                for side in sides if samples[side, small].ok and samples[side, large].ok
            }
            before = f"{factors['base']:.2f}" if "base" in factors else "-"
            rows.append(f"| {entry.name} ({entry.size} to {2 * entry.size}) | {before} | {factors['head']:.2f} |")
            if failure := growth_failure(
                    entry.name, factors.get("base"), factors["head"], args.growth_limit):
                failures.append((OVER_LIMIT, failure))

    messages = [f"- {message}" for message in sorted({message for _, message in failures})]
    rows += ["", *(messages or ["No command costs more than the limits."])]
    report = "\n".join(rows)
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            out.write(report + "\n")
    return min((status for status, _ in failures), default=0)


if __name__ == "__main__":
    sys.exit(main())
