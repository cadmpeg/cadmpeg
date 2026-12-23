#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check that testing one crate reuses the crates a workspace test compiled.

Cargo turns on the dependency features that the selected packages ask for.
When ``cargo test -p X`` turns on fewer features of a dependency than
``cargo test --workspace`` does, Cargo compiles that dependency again, and
every crate above it. This check compares the two compile plans for each
workspace crate and names the missing features. It compiles nothing.

Selecting more packages only adds features, so when each crate alone matches
the workspace, every set of crates does. The plans are for three targets, but
macros and build scripts are planned for the machine that runs the check.
"""

from __future__ import annotations

from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parent.parent
FEATURES_CRATE = "cadmpeg-test-features"
TARGETS = {
    "x86_64-unknown-linux-gnu": 'cfg(target_os = "linux")',
    "aarch64-apple-darwin": 'cfg(target_os = "macos")',
    "x86_64-pc-windows-msvc": "cfg(windows)",
}
PACKAGE_ID = re.compile(r".*?([^/#]+)#(?:([^@]+)@)?(.+)")


@dataclass(frozen=True, order=True)
class Build:
    """A package as Cargo builds it: for the target, or for the host that runs macros and build scripts."""

    package: str
    version: str
    member: bool
    host: bool


def features(units: list[dict]) -> dict[Build, frozenset[str]]:
    """Map each library or program in a compile plan to its features."""
    found = {}
    for unit in units:
        # Nothing links a test harness, so one that differs costs only itself.
        # A build script has the features of its library and runs on the host.
        if unit["mode"] == "test" or "custom-build" in unit["target"]["kind"]:
            continue
        match = PACKAGE_ID.fullmatch(unit["pkg_id"])
        if match is None:
            raise ValueError(f"unknown package id {unit['pkg_id']!r}")
        directory, name, version = match.groups()
        found[Build(name or directory, version, unit["pkg_id"].startswith("path+"),
                    unit["platform"] is None)] = frozenset(unit["features"])
    return found


def missing(workspace: list[dict], own: list[dict]) -> dict[Build, frozenset[str]]:
    """The features that a crate's own plan leaves out of each build."""
    wanted = features(workspace)
    return {build: wanted[build] - has for build, has in features(own).items() if wanted[build] != has}


def report(found: dict[tuple[Build, frozenset[str]], dict[str, set[str]]]) -> list[str]:
    """Describe each gap, given the crates that have it on each target."""
    lines = []
    for (build, lacks), targets in sorted(found.items(), key=lambda gap: (gap[0][0], sorted(gap[0][1]))):
        names = ", ".join(sorted(lacks))
        crates = ", ".join(sorted(set().union(*targets.values())))
        lines.append(f"{build.package} {build.version} lacks {names} under -p {crates}")
        if build.member:
            lines.append(f"  fix: turn on {names} for {build.package} in each crate named above, under "
                         "[dev-dependencies] if only tests need it and in its default features otherwise")
        elif build.host:
            lines.append(f"  fix: add it under [build-dependencies] in crates/{FEATURES_CRATE}/Cargo.toml")
        else:
            tables = ["[dependencies]"] if len(targets) == len(TARGETS) else [
                f"[target.'{TARGETS[target]}'.dependencies]" for target in sorted(targets)]
            lines.append(f"  fix: add it under {' and '.join(tables)} in crates/{FEATURES_CRATE}/Cargo.toml")
    return lines


def cargo(*arguments: str) -> dict:
    result = subprocess.run(["cargo", *arguments, "--locked"], cwd=ROOT, capture_output=True, text=True,
                            env={**os.environ, "RUSTC_BOOTSTRAP": "1"})
    if result.returncode:
        raise SystemExit(f"cargo {' '.join(arguments)} failed:\n{result.stderr}")
    return json.loads(result.stdout)


def plan(target: str, *selection: str) -> list[dict]:
    """The units Cargo would build to test `selection`."""
    return cargo("test", "--no-run", *selection, "--bins", "--tests", "--target", target,
                 "-Z", "unstable-options", "--unit-graph")["units"]


def main() -> int:
    packages = cargo("metadata", "--no-deps", "--format-version", "1")["packages"]
    unlisted = [package["name"] for package in packages
                if FEATURES_CRATE not in {dependency["name"] for dependency in package["dependencies"]}]
    if unlisted:
        print(f"build-reuse: no {FEATURES_CRATE} in {', '.join(unlisted)}\n"
              f"  fix: add {FEATURES_CRATE}.workspace = true under [dev-dependencies] of each", file=sys.stderr)
        return 1
    names = [package["name"] for package in packages]
    found: dict[tuple[Build, frozenset[str]], dict[str, set[str]]] = defaultdict(lambda: defaultdict(set))
    with ThreadPoolExecutor(max_workers=os.cpu_count()) as pool:
        workspaces = dict(zip(TARGETS, pool.map(lambda target: plan(target, "--workspace"), TARGETS)))
        runs = [(target, name) for target in TARGETS for name in names]
        for (target, name), own in zip(runs, pool.map(lambda run: plan(run[0], "-p", run[1]), runs)):
            for gap in missing(workspaces[target], own).items():
                found[gap][target].add(name)
    if found:
        print("build-reuse: these crates compile again after a workspace build", file=sys.stderr)
        print("\n".join(report(found)), file=sys.stderr)
        return 1
    print(f"build-reuse: ok ({len(names)} crates)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
