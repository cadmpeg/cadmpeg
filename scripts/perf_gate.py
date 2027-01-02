#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Compare the instructions that two release builds of cadmpeg execute.

    python3 scripts/perf_gate.py --base BASE_BIN --head HEAD_BIN

Both builds read the same inputs: committed fixtures, files that
`perf_inputs.py` generates, and conversions of those files that the base build
writes. There is no stored baseline.

The gate fails when a command of the head build executes more than `--limit`
times the instructions of the base build, or when doubling a generated input
multiplies the cost of a command by more than `--growth-limit`. A pull request
accepts a cost by adding a line to `scripts/perf-accept.txt`:

    <job> <largest ratio> <reason>

Only a line that the pull request adds counts, so an old line accepts nothing.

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
ACCEPT_FILE = "scripts/perf-accept.txt"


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
    *fixture_jobs("sldprt", "corpus/nist-pmi/sldprt/nist_ftc_08_asme1_rc_sw1802.SLDPRT", "step"),
    *fixture_jobs("f3d", "corpus/f3d/1WireRGBWController.f3d", "step"),
    *fixture_jobs("step", "corpus/nist-pmi/step/nist_ctc_02_asme1_ap242-e2.stp", "usda"),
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
    Growth("step-bodies", "catia_bodies", 200, "step", "dump"),
    Growth("step-bodies-check", "catia_bodies", 200, "step", "check"),
    Growth("step-bodies-usda", "catia_bodies", 200, "step", "usda"),
    Growth("sldprt-bodies", "catia_bodies", 200, "sldprt", "dump"),
    Growth("iges-bodies", "catia_bodies", 200, "igs", "dump"),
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
    stderr: str

    @property
    def ok(self) -> bool:
        # `check` exits 1 when it reports findings.
        return self.status in (0, 1) and self.instructions is not None


def arguments(binary: Path, source: Path, op: str, work: Path) -> list[str]:
    if op == "check":
        return [str(binary), "check", str(source), "--json"]
    output = work / ("out.cadir.json" if op == "dump" else f"out.{op}")
    verb = "dump" if op == "dump" else "convert"
    return [str(binary), verb, str(source), "-o", str(output)]


def measure(counter: str, binary: Path, command: list[str], work: Path, timeout: int) -> Sample:
    counted = work / "count"
    try:
        run = subprocess.run(
            count_command(counter, counted, command),
            cwd=work,
            env={**os.environ, "CADMPEG_THREADS": "1"},
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return Sample(-1, None, f"no result in {timeout} s")
    return Sample(run.returncode, read_count(counter, counted), run.stderr.decode(errors="replace")[-400:])


def build_inputs(base: Path, jobs: list[Job], directory: Path) -> dict[Fixture | Generated, Path | str]:
    """The file of each job, or why the base build cannot make it."""
    inputs: dict[Fixture | Generated, Path | str] = {}
    for job in jobs:
        spec = job.input
        if spec in inputs:
            continue
        if isinstance(spec, Fixture):
            path = ROOT / spec.path
            inputs[spec] = path if path.is_file() else f"{spec.path} is missing"
            continue
        source = directory / f"{spec.maker}-{spec.size}.catpart"
        if not source.exists():
            source.write_bytes(getattr(perf_inputs, spec.maker)(spec.size))
        if spec.suffix == "catpart":
            inputs[spec] = source
            continue
        target = directory / f"{spec.maker}-{spec.size}.{spec.suffix}"
        run = subprocess.run(
            [str(base), "convert", str(source), "-o", str(target), "--force"], capture_output=True)
        inputs[spec] = target if run.returncode == 0 else (
            f"the base build cannot write {spec.suffix}: {run.stderr.decode(errors='replace')[-300:]}")
    return inputs


def decoded_bodies(binary: Path, source: Path) -> int | None:
    run = subprocess.run(
        [str(binary), "query", "counts", str(source), "--json"], capture_output=True, text=True)
    if run.returncode != 0:
        return None
    return find_count(json.loads(run.stdout), "bodies")


def find_count(value: object, arena: str) -> int | None:
    if isinstance(value, dict):
        if isinstance(value.get(arena), int):
            return value[arena]
        for child in value.values():
            if (found := find_count(child, arena)) is not None:
                return found
    return None


def accepted(base_text: str, head_text: str) -> dict[str, float]:
    """The largest ratio that each line new in `head_text` accepts."""
    old = set(base_text.splitlines())
    allowed: dict[str, float] = {}
    for line in head_text.splitlines():
        if line in old or not line.strip() or line.startswith("#"):
            continue
        words = line.split(maxsplit=2)
        if len(words) < 3:
            raise ValueError(f"{ACCEPT_FILE}: `{line}` needs a job, a ratio, and a reason")
        allowed[words[0]] = float(words[1])
    return allowed


def ratio_failure(name: str, base: float, head: float, limit: float, allowed: dict[str, float]) -> str | None:
    ratio = head / base
    if ratio <= max(limit, allowed.get(name, 0.0)):
        return None
    return f"{name}: {ratio:.2f} times the base instructions (limit {limit})"


def growth_failure(
    name: str, base: float | None, head: float, limit: float, allowed: dict[str, float],
) -> str | None:
    """Fail superlinear growth that the base build does not already have."""
    key = f"growth:{name}"
    if head <= max(limit, allowed.get(key, 0.0)) or (base is not None and head <= base * 1.1):
        return None
    before = "" if base is None else f", base {base:.2f}"
    return f"{key}: twice the input costs {head:.2f} times the instructions (limit {limit}{before})"


def growth_factor(small: Sample, large: Sample, startup: Sample) -> float:
    """Cost of the larger input over cost of the smaller, without process start."""
    floor = startup.instructions or 0
    return (large.instructions - floor) / max(small.instructions - floor, 1)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--base", required=True, type=Path)
    parser.add_argument("--head", required=True, type=Path)
    parser.add_argument("--base-accept", type=Path, help="the base revision of " + ACCEPT_FILE)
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

    base_accept = args.base_accept.read_text() if args.base_accept and args.base_accept.exists() else ""
    accept_file = ROOT / ACCEPT_FILE
    allowed = accepted(base_accept, accept_file.read_text() if accept_file.exists() else "")

    with tempfile.TemporaryDirectory(prefix="perf-gate-") as scratch:
        directory = Path(scratch)
        inputs = build_inputs(sides["base"], jobs, directory)

        def run(task: tuple[str, Job | None]) -> Sample:
            side, job = task
            work = Path(tempfile.mkdtemp(dir=directory))
            if job is None:
                command = [str(sides[side]), "--version"]
            else:
                command = arguments(sides[side], inputs[job.input], job.op, work)
            sample = measure(counter, sides[side], command, work, args.timeout)
            shutil.rmtree(work)
            return sample

        tasks = [(side, None) for side in sides]
        tasks += [(side, job) for job in jobs if isinstance(inputs[job.input], Path) for side in sides]
        with ThreadPoolExecutor(args.workers) as pool:
            samples = dict(zip(tasks, pool.map(run, tasks)))

        failures: list[str] = []
        rows = [f"Instructions counted with `{counter}`.", "",
                "| job | base | head | head / base |", "|---|---:|---:|---:|"]
        for job in jobs:
            if not isinstance(inputs[job.input], Path):
                rows.append(f"| {job.name} | skipped: {inputs[job.input]} | | |")
                continue
            base, head = samples["base", job], samples["head", job]
            if not base.ok:
                rows.append(f"| {job.name} | skipped: the base build exits {base.status} | | |")
                continue
            if not head.ok:
                failures.append(f"{job.name}: the head build exits {head.status}: {head.stderr}")
                rows.append(f"| {job.name} | {base.instructions / 1e6:.1f} M | failed | |")
                continue
            rows.append(f"| {job.name} | {base.instructions / 1e6:.1f} M | {head.instructions / 1e6:.1f} M "
                        f"| {head.instructions / base.instructions:.3f} |")
            name = job.name.split("@")[0] if "@" in job.name else job.name
            if failure := ratio_failure(name, base.instructions, head.instructions, args.limit, allowed):
                failures.append(failure)

        rows += ["", "| growth | base | head |", "|---|---:|---:|"]
        for entry in growth:
            small, large = entry.at(1), entry.at(2)
            if any(("head", job) not in samples or not samples["head", job].ok for job in (small, large)):
                continue
            # A generated input that stops decoding would make every cost look good.
            bodies = decoded_bodies(sides["head"], inputs[large.input])
            if bodies != large.input.size:
                failures.append(f"{entry.name}: the head build decodes {bodies} of {large.input.size} bodies")
                continue
            factors = {
                side: growth_factor(samples[side, small], samples[side, large], samples[side, None])
                for side in sides if samples[side, small].ok and samples[side, large].ok
            }
            before = f"{factors['base']:.2f}" if "base" in factors else "-"
            rows.append(f"| {entry.name} ({entry.size} to {2 * entry.size}) | {before} | {factors['head']:.2f} |")
            if failure := growth_failure(
                    entry.name, factors.get("base"), factors["head"], args.growth_limit, allowed):
                failures.append(failure)

    failures = sorted(set(failures))
    rows += ["", *([f"- {failure}" for failure in failures] or ["No command costs more than the limits."])]
    report = "\n".join(rows)
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as out:
            out.write(report + "\n")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
