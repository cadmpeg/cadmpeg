#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Verify SolidCraft evaluation, saved caches, and cache-free reopens.

The default smoke check evaluates generated designs and their edits, then
proves the split-face model through neutral CADIR, a saved SolidCraft
container, and Fusion-shaped CADIR. Use --convert INPUT to convert a design,
compare its saved geometry, and check optional parameter edits. Use
--edit-reopen to edit a parametric rectangle, including a SolidCraft
container, strip any cached B-rep, and rebuild the solid in solidcraft-cli.
Select binaries with --cli and --cadmpeg.
"""

import argparse
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_CLIS = [
    Path.home() / ".local" / "bin" / "solidcraft-cli",
    Path.home() / "Dev" / "solidcraft" / "target" / "ci" / "solidcraft-cli.exe",
    Path("C:/Program Files/SolidCraft/solidcraft-cli.exe"),
]
def default_cli() -> Path:
    installed = next((path for path in DEFAULT_CLIS if path.exists()), None)
    if installed is not None:
        return installed
    found = shutil.which("solidcraft-cli")
    if found:
        return Path(found)
    return DEFAULT_CLIS[0]
# The container's block has holes whose volume does not scale with the
# extent, so its ratio sits a little over 35/20.
VOLUME_TOLERANCE = 0.1


def evaluate(
    cli: Path,
    design: Path,
    out: Path,
    *,
    save: Path | None = None,
    edit: str | None = None,
    allow_errors: bool = False,
) -> dict:
    command = [str(cli), "run" if save else "eval", str(design)]
    if edit is not None:
        command += ["--param", edit]
    if save is not None:
        command += ["--save", str(save)]
    if allow_errors:
        command.append("--allow-errors")
    subprocess.run(
        command + ["--json-out", str(out)],
        check=True,
        capture_output=True,
    )
    return json.loads(out.read_text(encoding="utf-8"))


def errors(result: dict) -> list:
    found = [p for p in result.get("params", []) if p.get("error")]
    found += [t for t in result.get("timeline", []) if t.get("error") or t.get("rolled_back")]
    return found


def warnings(result: dict) -> list:
    found = []
    for section in ("params", "timeline", "sketches"):
        for item in result.get(section, []):
            if item.get("warning") or item.get("warnings") or item.get("skipped") or item.get("stale"):
                found.append(item)
    return found


def check_report(result: dict, label: str) -> list[str]:
    failures = []
    if errors(result):
        failures.append(f"{label}: errors {errors(result)}")
    if warnings(result):
        failures.append(f"{label}: warnings {warnings(result)}")
    return failures


def cold_reopen(cli: Path, saved: Path, folder: Path, label: str, original: dict, *, exact: bool = False) -> list[str]:
    cold = folder / f"{label}-cold.sc"
    with zipfile.ZipFile(saved) as source, zipfile.ZipFile(cold, "w") as target:
        for entry in source.infolist():
            if not entry.filename.startswith("cache/"):
                target.writestr(entry, source.read(entry))
    reopened = evaluate(cli, cold, folder / f"{label}-cold.json")
    failures = check_report(reopened, f"{label} cold reopen")
    before = original.get("bodies", [])
    after = reopened.get("bodies", [])
    if len(before) != len(after):
        failures.append(f"{label} cold reopen: body count changed")
        return failures
    for index, (left, right) in enumerate(zip(before, after)):
        for key in ("min", "max"):
            a = left.get("bbox", {}).get(key, [])
            b = right.get("bbox", {}).get(key, [])
            if len(a) != 3 or len(b) != 3 or any(
                (x != y if exact else not math.isclose(x, y, rel_tol=1e-9, abs_tol=1e-6)) for x, y in zip(a, b)
            ):
                failures.append(f"{label} cold reopen: body {index} bbox {key} changed")
        a = left.get("volume_mm3")
        b = right.get("volume_mm3")
        if not isinstance(a, (int, float)) or not isinstance(b, (int, float)) or not math.isclose(
            a, b, rel_tol=1e-9, abs_tol=1e-6
        ) or (exact and a != b):
            failures.append(f"{label} cold reopen: body {index} volume changed")
    return failures


def verify_assembly(cli: Path, folder: Path) -> list[str]:
    failures = []
    for width in (10, 20):
        label = f"assembly-w{width}"
        saved = folder / f"{label}.sc"
        result = evaluate(cli, folder / "assembly.sc", folder / f"{label}.json", save=saved,
                          edit=None if width == 10 else "w=20 mm")
        failures += check_report(result, label)
        bodies = result.get("bodies", [])
        if len(bodies) != 2:
            failures.append(f"{label}: expected two bodies, got {len(bodies)}")
        else:
            total = sum(body.get("volume_mm3", 0) for body in bodies)
            bounds = [min(body["bbox"]["min"][0] for body in bodies),
                      max(body["bbox"]["max"][0] for body in bodies)]
            if not math.isclose(total, width * 100, rel_tol=1e-9, abs_tol=1e-6):
                failures.append(f"{label}: volume {total}")
            if any(not math.isclose(a, b, abs_tol=1e-6) for a, b in zip(bounds, [0, 30 + width])):
                failures.append(f"{label}: x bounds {bounds}")
        failures += cold_reopen(cli, saved, folder, label, result, exact=True)
    return failures


def verify_suppressed_body(cli: Path, folder: Path) -> list[str]:
    source = folder / "suppressed-body.sc"
    failures = []
    try:
        with zipfile.ZipFile(source) as archive:
            document = json.loads(archive.read("document.json"))
        features = document["features"]
        if len(features) != 3:
            failures.append(f"suppressed body: expected three features, got {len(features)}")
        else:
            if features[0].get("type") != "box" or features[0].get("suppressed") is not True:
                failures.append(f"suppressed body: unexpected first feature {features[0]}")
            if features[1].get("type") != "box" or features[1].get("suppressed") is not False:
                failures.append(f"suppressed body: unexpected second feature {features[1]}")
            if features[2].get("type") != "remove" or features[2].get("bodies") != ["Body1"]:
                failures.append(f"suppressed body: expected remove bodies [Body1], got {features[2]}")
    except (OSError, KeyError, ValueError, zipfile.BadZipFile) as error:
        return [f"suppressed body: could not read emitted design: {error}"]

    result = evaluate(cli, source, folder / "suppressed-body.json")
    found_errors = errors(result)
    found_warnings = warnings(result)
    bodies = result.get("bodies", [])
    if bodies:
        failures.append(f"suppressed body: expected zero bodies, got {bodies}")
    if found_errors:
        failures.append(f"suppressed body: errors {found_errors}")
    if found_warnings:
        failures.append(f"suppressed body: warnings {found_warnings}")
    print(
        f"suppressed body: {len(bodies)} bodies, "
        f"{len(found_errors)} errors, {len(found_warnings)} warnings"
    )
    return failures


def verify_dependency_cut_live_downstream(cli: Path, folder: Path) -> list[str]:
    failures = []
    source = folder / "dependency-cut.sc"
    for radius in (2, 3):
        label = f"dependency-cut-r{radius}"
        saved = folder / f"{label}.sc"
        result = evaluate(cli, source, folder / f"{label}.json", save=saved, edit=None if radius == 2 else f"r={radius} mm")
        failures += check_report(result, label)
        bodies = result.get("bodies", [])
        expected = 1000.0 - math.pi * radius * radius * 5.0
        if len(bodies) != 1 or not math.isclose(bodies[0].get("volume_mm3", 0), expected, rel_tol=1e-6, abs_tol=1e-4):
            failures.append(f"{label}: expected volume {expected}, got {bodies}")
        failures += cold_reopen(cli, saved, folder, label, result, exact=True)
    return failures


def convert_check(cli: Path, cadmpeg: Path, source: Path, edits: list[str], folder: Path) -> list[str]:
    out = folder / "converted.sc"
    saved = folder / "saved.sc"
    subprocess.run([str(cadmpeg), "convert", str(source), "-o", str(out)], check=True)
    report = evaluate(cli, out, folder / "eval.json")
    failures = check_report(report, "converted eval")
    baseline = evaluate(cli, out, folder / "run.json", save=saved)
    failures += check_report(baseline, "converted run")
    diff = subprocess.run(
        [str(cadmpeg), "diff", str(source), str(saved), "--geometry", "--json"],
        capture_output=True, text=True,
    )
    try:
        comparison = json.loads(diff.stdout)
        if diff.returncode != 0 or comparison["geometry"]["comparison"]["verdict"] != "agree":
            failures.append(f"geometry diff: {diff.stdout}\n{diff.stderr}")
    except (ValueError, KeyError, TypeError):
        failures.append(f"geometry diff returned {diff.returncode}: {diff.stdout}\n{diff.stderr}")
    failures += cold_reopen(cli, saved, folder, "saved", baseline)
    for index, edit in enumerate(edits):
        label = f"edit-{index}"
        edited_file = folder / f"{label}.sc"
        edited = evaluate(cli, out, folder / f"{label}.json", save=edited_file, edit=edit)
        failures += check_report(edited, f"edit {edit}")
        before = [(body.get("bbox"), body.get("volume_mm3")) for body in baseline.get("bodies", [])]
        after = [(body.get("bbox"), body.get("volume_mm3")) for body in edited.get("bodies", [])]
        if not before or before == after:
            failures.append(f"edit {edit}: body bounding boxes and volumes did not change")
        failures += cold_reopen(cli, edited_file, folder, label, edited)
    return failures


def extent_x(result: dict) -> float:
    box = result["bodies"][0]["bbox"]
    return box["max"][0] - box["min"][0]


def volume(result: dict) -> float:
    return result["bodies"][0]["volume_mm3"]


def check(cli: Path, folder: Path, stem: str) -> list[str]:
    failures = []
    source = evaluate(cli, folder / f"source{stem}.sc", folder / f"source{stem}.json")
    edited = evaluate(cli, folder / f"edited{stem}.sc", folder / f"edited{stem}.json")
    for label, result in (("source", source), ("edited", edited)):
        if errors(result):
            failures.append(f"{stem or 'container'} {label}: errors {errors(result)}")
        if warnings(result):
            failures.append(f"{stem or 'container'} {label}: warnings {warnings(result)}")
    if abs(extent_x(source) - 20.0) > 1e-6:
        failures.append(f"{stem or 'container'} source: x extent {extent_x(source)}")
    if abs(extent_x(edited) - 35.0) > 1e-6:
        failures.append(f"{stem or 'container'} edited: x extent {extent_x(edited)}")
    ratio = volume(edited) / volume(source)
    if abs(ratio - 1.75) > VOLUME_TOLERANCE:
        failures.append(f"{stem or 'container'}: volume ratio {ratio:.3f}")
    print(
        f"{stem or 'container'}: x {extent_x(source):g} -> {extent_x(edited):g} mm, "
        f"volume {volume(source):.1f} -> {volume(edited):.1f} mm3"
    )
    return failures


def check_generated(cli: Path, folder: Path, stem: str) -> list[str]:
    """A design generated without its source evaluates to the source box."""
    label = f"generated{stem or ' container'}"
    result = evaluate(cli, folder / f"generated{stem}.sc", folder / f"generated{stem}.json")
    failures = [f"{label}: errors {errors(result)}"] if errors(result) else []
    if warnings(result):
        failures.append(f"{label}: warnings {warnings(result)}")
    box = result["bodies"][0]["bbox"]
    size = [high - low for low, high in zip(box["min"], box["max"])]
    if any(abs(a - b) > 1e-6 for a, b in zip(size, [20.0, 10.0, 5.0])):
        failures.append(f"{label}: extent {size}")
    if abs(volume(result) - 1000.0) > 1e-6:
        failures.append(f"{label}: volume {volume(result)}")
    print(f"{label}: extent {size} mm, volume {volume(result):.1f} mm3")
    return failures


def check_formula(cli: Path, folder: Path) -> list[str]:
    source = folder / "formula.sc"
    edited = folder / "formula-edited.sc"
    cold = folder / "formula-cold.sc"
    original = evaluate(cli, source, folder / "formula.json")
    changed = evaluate(cli, source, folder / "formula-edited.json", save=edited, edit="w=30 mm")
    with zipfile.ZipFile(edited) as archive, zipfile.ZipFile(cold, "w") as target:
        for entry in archive.infolist():
            if not entry.filename.startswith("cache/"):
                target.writestr(entry, archive.read(entry))
    reopened = evaluate(cli, cold, folder / "formula-cold.json")
    failures = []
    for label, report, expected in (("formula", original, 45), ("formula edited", changed, 65),
                                    ("formula cold", reopened, 65)):
        failures += check_report(report, label)
        actual = extent_x(report)
        if abs(actual - expected) > 1e-6:
            failures.append(f"{label}: x extent {actual}, expected {expected}")
    print(f"formula: x {extent_x(original):g} -> {extent_x(changed):g} -> {extent_x(reopened):g} mm")
    return failures


def check_scenario_a(cli: Path, folder: Path) -> list[str]:
    source = folder / "scenario-a.sc"
    saved = folder / "scenario-a-edited.sc"
    cold = folder / "scenario-a-cold.sc"
    original = evaluate(cli, source, folder / "scenario-a.json")
    edited = evaluate(cli, source, folder / "scenario-a-edited.json", save=saved, edit="w=30 mm")
    with zipfile.ZipFile(saved) as archive, zipfile.ZipFile(cold, "w") as target:
        for entry in archive.infolist():
            if not entry.filename.startswith("cache/"):
                target.writestr(entry, archive.read(entry))
    reopened = evaluate(cli, cold, folder / "scenario-a-cold.json")
    failures = []
    for label, result, expected, expected_volume in (
        ("scenario A", original, [20, 10, 45], 9000),
        ("scenario A edited", edited, [30, 10, 65], 19500),
        ("scenario A cold", reopened, [30, 10, 65], 19500),
    ):
        failures += check_report(result, label)
        bodies = result.get("bodies", [])
        if len(bodies) != 1:
            failures.append(f"{label}: expected one body, got {len(bodies)}")
            continue
        box = bodies[0]["bbox"]
        if any(abs(x) > 1e-6 for x in box["min"]) or any(
            abs(actual - target) > 1e-6 for actual, target in zip(box["max"], expected)
        ):
            failures.append(f"{label}: bounding box {box}")
        if abs(volume(result) - expected_volume) > 1e-6:
            failures.append(f"{label}: volume {volume(result)}")
        print(f"{label}: bbox {box['min']} to {box['max']} mm, volume {volume(result):g} mm3")
    return failures


def check_scenario_b(cli: Path, folder: Path) -> list[str]:
    source = folder / "scenario-b.sc"
    saved = folder / "scenario-b-edited.sc"
    cold = folder / "scenario-b-cold.sc"
    original = evaluate(cli, source, folder / "scenario-b.json")
    edited = evaluate(cli, source, folder / "scenario-b-edited.json", save=saved, edit="r=15 mm")
    with zipfile.ZipFile(saved) as archive, zipfile.ZipFile(cold, "w") as target:
        for entry in archive.infolist():
            if not entry.filename.startswith("cache/"):
                target.writestr(entry, archive.read(entry))
    reopened = evaluate(cli, cold, folder / "scenario-b-cold.json")
    failures = []
    for label, result, radius in (("scenario B", original, 10),
                                  ("scenario B edited", edited, 15),
                                  ("scenario B cold", reopened, 15)):
        failures += check_report(result, label)
        bodies = result.get("bodies", [])
        if len(bodies) != 1:
            failures.append(f"{label}: expected one body, got {len(bodies)}")
            continue
        box = bodies[0]["bbox"]
        for actual, expected in zip(box["min"] + box["max"], [0, -radius, 0, radius, radius, 5]):
            if abs(actual - expected) > 1e-6:
                failures.append(f"{label}: bounding box {box}")
                break
        expected_volume = math.pi * radius * radius * 2.5
        if abs(volume(result) - expected_volume) > 1e-4:
            failures.append(f"{label}: volume {volume(result)} expected {expected_volume}")
        print(f"{label}: bbox {box['min']} to {box['max']} mm, volume {volume(result):g} mm3")
    return failures


def verify_scenario_c1(cli: Path, folder: Path) -> list[str]:
    source = folder / "scenario-c1.sc"
    failures = []
    for label, width, depth, edit in (("cold", 20, 45, None), ("up", 30, 65, "w=30 mm"), ("down", 15, 35, "w=15 mm")):
        saved = folder / f"scenario-c1-{label}.sc"
        result = evaluate(cli, source, folder / f"scenario-c1-{label}.json", save=saved, edit=edit)
        failures += check_report(result, f"scenario C1 {label}")
        bodies = result.get("bodies", [])
        if len(bodies) != 1:
            failures.append(f"scenario C1 {label}: expected one body, got {len(bodies)}")
            continue
        box = bodies[0]["bbox"]
        for actual, expected in zip(box["min"] + box["max"], [0, 0, 0, width, 10, depth]):
            if abs(actual - expected) > 1e-6:
                failures.append(f"scenario C1 {label}: bounding box {box}")
                break
        expected_volume = width * 10 * depth - math.pi * 9 * 10
        if abs(volume(result) - expected_volume) > 1e-4:
            failures.append(f"scenario C1 {label}: volume {volume(result)}, expected {expected_volume}")
        failures += cold_reopen(cli, saved, folder, f"scenario-c1-{label}", result, exact=True)
        print(f"scenario C1 {label}: bbox {box['min']} to {box['max']} mm, volume {volume(result):.6f} mm3")
    return failures


def verify_scenario_c(cli: Path, folder: Path) -> list[str]:
    source = folder / "scenario-c.sc"
    failures = []
    results = {}
    for label, width, depth, radius, edit in (("cold", 20, 45, 1, None), ("up", 30, 65, 1, "w=30 mm"), ("down", 15, 35, 1, "w=15 mm"), ("radius", 20, 45, 2, "fillet_r=2 mm")):
        saved = folder / f"scenario-c-{label}.sc"
        result = evaluate(cli, source, folder / f"scenario-c-{label}.json", save=saved, edit=edit)
        failures += check_report(result, f"scenario C {label}")
        if len(result.get("bodies", [])) != 1:
            failures.append(f"scenario C {label}: expected one body")
            continue
        box = result["bodies"][0]["bbox"]
        if any(abs(actual - expected) > 1e-6 for actual, expected in zip(box["min"] + box["max"], [0, 0, 0, width, 10, depth])):
            failures.append(f"scenario C {label}: bounding box {box}")
        delta = math.pi * (6 * radius**2 + 5 * radius**3 / 3 - math.pi * (3 + radius) * radius**2 / 2)
        expected = width * 10 * depth - math.pi * 90 - delta - 10 * radius**2 * (1 - math.pi / 4)
        if abs(volume(result) - expected) > 1e-4:
            failures.append(f"scenario C {label}: volume {volume(result)}, expected {expected}")
        results[label] = volume(result)
        failures += cold_reopen(cli, saved, folder, f"scenario-c-{label}", result, exact=True)
        print(f"scenario C {label}: bbox {box['min']} to {box['max']} mm, volume {volume(result):.6f} mm3")
    if "cold" in results and "radius" in results and abs(results["cold"] - results["radius"]) < 1e-4:
        failures.append("scenario C radius edit did not change volume")
    return failures


def verify_pattern_and_mirror(cli: Path, folder: Path) -> list[str]:
    failures = []
    for label, count, edit in (("cold", 2, None), ("edited", 3, "n=3")):
        saved = folder / f"pattern-{label}-saved.sc"
        result = evaluate(cli, folder / "pattern.sc", folder / f"pattern-{label}.json", save=saved, edit=edit)
        failures += check_report(result, f"pattern {label}")
        bodies = result.get("bodies", [])
        total = sum(body.get("volume_mm3", 0) for body in bodies)
        if len(bodies) != count or not math.isclose(total, count * 500, rel_tol=1e-9, abs_tol=1e-6):
            failures.append(f"pattern {label}: expected {count} bodies and volume {count * 500}, got {bodies}")
        failures += cold_reopen(cli, saved, folder, f"pattern-{label}", result, exact=True)
        print(f"pattern {label}: {len(bodies)} bodies, volume {total:g} mm3")
    return failures


def verify_conventions(cli: Path, folder: Path) -> list[str]:
    failures = []
    for label, bounds in (("partial-revolve", (-10, 0)), ("reversed-plane", (-5, 5)), ("chord-fillet", None)):
        result = evaluate(cli, folder / f"{label}.sc", folder / f"{label}.json")
        failures += check_report(result, label)
        bodies = result.get("bodies", [])
        if len(bodies) != 1:
            failures.append(f"{label}: expected one body, got {bodies}")
        elif bounds is not None:
            actual = (bodies[0]["bbox"]["min"][2], bodies[0]["bbox"]["max"][2])
            if any(not math.isclose(a, b, abs_tol=1e-6) for a, b in zip(actual, bounds)):
                failures.append(f"{label}: expected z bounds {bounds}, got {actual}")
            print(f"{label}: z bounds {actual}")
        else:
            print(f"{label}: no errors or warnings")
    result = evaluate(cli, folder / "isolated-fillet.sc", folder / "isolated-fillet.json")
    if errors(result):
        failures.append(f"isolated-fillet: errors {errors(result)}")
    unexpected = [item for item in warnings(result) if not (
        item.get("id") == 3 and "tangent_chain: false rounds only the picked edges" in (item.get("warning") or "")
    )]
    if unexpected:
        failures.append(f"isolated-fillet: unexpected warnings {unexpected}")
    bodies = result.get("bodies", [])
    if len(bodies) != 1 or not math.isclose(bodies[0].get("volume_mm3", 0), 7957.505, abs_tol=0.01):
        failures.append(f"isolated-fillet: expected volume 7957.505 mm3, got {bodies}")
    else:
        print(f"isolated-fillet: volume {bodies[0]['volume_mm3']:.6f} mm3")
    return failures


def verify_revolve(cli: Path, folder: Path) -> list[str]:
    failures = []
    for label, factor, edit in (("cold", 0.5, None), ("edited", 1.0, "a=360 deg")):
        saved = folder / f"revolve-{label}-saved.sc"
        result = evaluate(cli, folder / "revolve.sc", folder / f"revolve-{label}.json", save=saved, edit=edit)
        failures += check_report(result, f"revolve {label}")
        bodies = result.get("bodies", [])
        expected = math.pi * (100 - 25) * 10 * factor
        if len(bodies) != 1 or not math.isclose(bodies[0].get("volume_mm3", 0), expected, rel_tol=1e-6, abs_tol=1e-4):
            failures.append(f"revolve {label}: expected volume {expected}, got {bodies}")
        else:
            print(f"revolve {label}: volume {bodies[0]['volume_mm3']:.6f} mm3, bbox {bodies[0]['bbox']}")
        failures += cold_reopen(cli, saved, folder, f"revolve-{label}", result, exact=True)
    return failures


def verify_shell_and_hole(cli: Path, folder: Path) -> list[str]:
    failures = []
    for label, edit, expected in (("cold", None, 3392), ("edited", "t=3 mm", 4668)):
        saved = folder / f"shell-{label}-saved.sc"
        result = evaluate(cli, folder / "shell.sc", folder / f"shell-{label}.json", save=saved, edit=edit)
        failures += check_report(result, f"shell {label}")
        bodies = result.get("bodies", [])
        if len(bodies) != 1 or not math.isclose(bodies[0].get("volume_mm3", 0), expected, rel_tol=1e-9, abs_tol=1e-6):
            failures.append(f"shell {label}: expected volume {expected}, got {bodies}")
        failures += cold_reopen(cli, saved, folder, f"shell-{label}", result, exact=True)
    return failures


def verify_chamfer(cli: Path, folder: Path) -> list[str]:
    saved = folder / "chamfer-saved.sc"
    result = evaluate(cli, folder / "scenario-chamfer.sc", folder / "chamfer.json", save=saved)
    failures = check_report(result, "chamfer")
    if len(result.get("bodies", [])) != 1 or not volume(result) < 9000 - math.pi * 90:
        failures.append("chamfer: expected a reduced pocket volume")
    failures += cold_reopen(cli, saved, folder, "chamfer", result, exact=True)
    return failures


def verify_step_blob_import(cli: Path, cadmpeg: Path, folder: Path) -> list[str]:
    source = ROOT / "crates/cadmpeg-codec-f3d/tests/golden/fixtures/generated_unit_cube.f3d"
    design = folder / "step-blob.sc"
    saved = folder / "step-blob-saved.sc"
    subprocess.run([str(cadmpeg), "convert", str(source), "-o", str(design)], check=True)
    with zipfile.ZipFile(design) as archive:
        document = json.loads(archive.read("document.json"))
        features = document["features"]
        if len(features) != 1 or not features[0].get("step_blob"):
            return ["STEP blob: expected a single import with a blob"]
    result = evaluate(cli, design, folder / "step-blob.json", save=saved)
    failures = check_report(result, "STEP blob")
    comparison = subprocess.run(
        [str(cadmpeg), "diff", str(source), str(saved), "--geometry", "--json"],
        capture_output=True, text=True,
    )
    try:
        verdict = json.loads(comparison.stdout)["geometry"]["comparison"]["verdict"]
        if comparison.returncode != 0 or verdict != "agree":
            failures.append(f"STEP blob geometry diff: {comparison.stdout}\n{comparison.stderr}")
    except (ValueError, KeyError, TypeError):
        failures.append(f"STEP blob geometry diff returned {comparison.returncode}: {comparison.stdout}\n{comparison.stderr}")
    return failures + cold_reopen(cli, saved, folder, "step-blob", result, exact=True)


def verify_public_f3d_vertical_slice(cli: Path, cadmpeg: Path, folder: Path) -> list[str]:
    source = folder / "slice.f3d"
    design = folder / "slice.sc"
    saved = folder / "slice_saved.sc"
    subprocess.run(
        ["cargo", "test", "-q", "-p", "cadmpeg", "--test", "integration",
         "f3d_solidcraft::emit_public_f3d_vertical_slice", "--", "--ignored", "--nocapture"],
        cwd=ROOT, env=dict(os.environ, CADMPEG_F3D_SLICE_OUT=str(source)), check=True,
    )
    subprocess.run(["cargo", "build", "-q", "--bin", "cadmpeg"], cwd=ROOT, check=True)
    subprocess.run([str(cadmpeg), "convert", str(source), "-o", str(design), "--force"], check=True)
    failures = []
    baseline = None
    for label, width, depth, edit in (
        ("cold", 20, 45, None), ("up", 30, 65, "w=30 mm"), ("down", 15, 35, "w=15 mm"),
    ):
        result = evaluate(cli, design, folder / f"slice_{label}.json", save=saved if edit is None else None, edit=edit)
        failures += check_report(result, f"F3D slice {label}")
        bodies = result.get("bodies", [])
        if len(bodies) != 1:
            failures.append(f"F3D slice {label}: expected one body, got {len(bodies)}")
            continue
        box = bodies[0].get("bbox", {})
        coordinates = box.get("min", []) + box.get("max", [])
        expected = [0, 0, 0, width, 10, depth]
        if len(coordinates) != 6 or any(abs(a - b) > 1e-6 for a, b in zip(coordinates, expected)):
            failures.append(f"F3D slice {label}: bounding box {box}")
        actual_volume = bodies[0].get("volume_mm3")
        if not isinstance(actual_volume, (int, float)) or abs(actual_volume - width * 10 * depth) > 1e-6:
            failures.append(f"F3D slice {label}: volume {actual_volume}")
        if edit is None:
            baseline = result
    if baseline is not None:
        failures += cold_reopen(cli, saved, folder, "slice_saved", baseline, exact=True)
    diff = subprocess.run(
        [str(cadmpeg), "diff", str(source), str(saved), "--geometry", "--json"],
        capture_output=True, text=True,
    )
    try:
        comparison = json.loads(diff.stdout)
        if diff.returncode != 0 or comparison["geometry"]["comparison"]["verdict"] != "agree":
            failures.append(f"F3D slice geometry diff: {diff.stdout}\n{diff.stderr}")
    except (ValueError, KeyError, TypeError):
        failures.append(f"F3D slice geometry diff returned {diff.returncode}: {diff.stdout}\n{diff.stderr}")
    return failures


SPLIT_FEATURES = [
    "Sketch1",
    "Extrude1",
    "SplitPlane",
    "SplitFace1",
    "Sketch2",
    "Cut1",
    "Pattern1",
    "Sketch3",
    "Extrude2",
]
NEGATIVE_PIECE = "F2:top#[F4:split:-]"
POSITIVE_PIECE = "F2:top#[F4:split:+]"


def strip_replay(value):
    """Drop source and native records so a later encode cannot replay them."""
    if isinstance(value, dict):
        return {
            key: strip_replay(item)
            for key, item in value.items()
            if key not in {"source", "native"}
        }
    if isinstance(value, list):
        return [strip_replay(item) for item in value]
    return value


def convert_container(cadmpeg: Path, cadir: Path, output: Path) -> None:
    subprocess.run(
        [
            str(cadmpeg),
            "convert",
            "--from",
            "cadir",
            str(cadir),
            "-o",
            str(output),
            "--to",
            "solidcraft:container-1-v87",
            "--force",
        ],
        check=True,
    )


def document_json(path: Path) -> tuple[dict, list[str]]:
    with zipfile.ZipFile(path) as archive:
        return json.loads(archive.read("document.json")), archive.namelist()


def native_chain(path: Path, label: str) -> list[str]:
    try:
        document, names = document_json(path)
    except (OSError, KeyError, ValueError, zipfile.BadZipFile) as error:
        return [f"{label}: could not read the container: {error}"]
    failures = []
    if any(name.startswith("blobs/") for name in names):
        failures.append(f"{label}: container has blobs")
    features = document.get("features", [])
    got = [feature.get("name") for feature in features]
    if got != SPLIT_FEATURES:
        failures.append(f"{label}: feature order {got}")
    if any(feature.get("type") == "import" or feature.get("step_blob") for feature in features):
        failures.append(f"{label}: a feature is an import")
    sketch = next((feature for feature in features if feature.get("name") == "Sketch2"), {})
    plane = str(sketch.get("plane", {}).get("name", ""))
    if POSITIVE_PIECE not in plane:
        failures.append(f"{label}: Sketch2 plane {plane}")
    pattern = next((feature for feature in features if feature.get("name") == "Pattern1"), {})
    pattern = pattern.get("pattern", {})
    if pattern.get("count1") != "pat_count" or pattern.get("spacing1") != "pat_spacing":
        failures.append(f"{label}: pattern {pattern}")
    return failures


def body_volumes(result: dict, label: str, expected: dict[str, float]) -> list[str]:
    found = {body.get("name"): body.get("volume_mm3") for body in result.get("bodies", [])}
    failures = []
    for name, volume in expected.items():
        actual = found.get(name)
        if not isinstance(actual, (int, float)) or not math.isclose(actual, volume, abs_tol=1e-3):
            failures.append(f"{label}: {name} volume {actual}, expected {volume}")
    return failures


def feature_error(result: dict, name: str) -> str:
    for item in result.get("timeline", []):
        if item.get("name") == name:
            return str(item.get("error") or "")
    return ""


def query_faces(cli: Path, design: Path, folder: Path, label: str, edit: str | None = None) -> list:
    script = folder / "faces-script.json"
    script.write_text(
        json.dumps([{"command": "model.faces", "params": {"body": "Body1"}}]),
        encoding="utf-8",
    )
    out = folder / f"{label}-faces.json"
    command = [str(cli), "run", str(script), "--in", str(design), "--results", "--json-out", str(out)]
    if edit is not None:
        command += ["--param", edit]
    subprocess.run(command, check=True, capture_output=True)
    raw = json.loads(out.read_text(encoding="utf-8"))
    payload = raw.get("results", raw) if isinstance(raw, dict) else raw
    if isinstance(payload, list):
        payload = payload[0] if payload else {}
    faces = payload.get("faces", []) if isinstance(payload, dict) else []
    return faces if isinstance(faces, list) else []


def pocket_bottom_xs(faces: list) -> list[float]:
    found = []
    for face in faces:
        centroid = face.get("centroid") or []
        area = face.get("area")
        if (
            isinstance(centroid, list)
            and len(centroid) == 3
            and isinstance(area, (int, float))
            and math.isclose(area, 64, abs_tol=1.0)
            and math.isclose(centroid[1], 20, abs_tol=1e-3)
            and math.isclose(centroid[2], 15, abs_tol=1e-3)
        ):
            found.append(centroid[0])
    return sorted(found)


def expect_pocket_centers(faces: list, label: str, expected: list[float]) -> list[str]:
    actual = pocket_bottom_xs(faces)
    if len(actual) != len(expected) or any(
        not math.isclose(got, want, abs_tol=1e-3) for got, want in zip(actual, expected)
    ):
        return [f"{label}: pocket centers {actual}, expected {expected}"]
    return []


def expect_negative_piece(faces: list, label: str, area: float, centroid_x: float) -> list[str]:
    face = next((item for item in faces if item.get("name") == NEGATIVE_PIECE), None)
    if face is None:
        return [f"{label}: missing {NEGATIVE_PIECE}"]
    failures = []
    actual_area = face.get("area")
    centroid = face.get("centroid") or []
    actual_x = centroid[0] if centroid else None
    if not isinstance(actual_area, (int, float)) or not math.isclose(actual_area, area, abs_tol=1e-3):
        failures.append(f"{label}: area {actual_area}, expected {area}")
    if not isinstance(actual_x, (int, float)) or not math.isclose(actual_x, centroid_x, abs_tol=1e-3):
        failures.append(f"{label}: centroid X {actual_x}, expected {centroid_x}")
    return failures


def prove_split_face(cli: Path, design: Path, folder: Path, label: str) -> list[str]:
    slug = label.replace(" ", "-")
    failures = native_chain(design, label)
    saved = folder / f"{slug}-saved.sc"
    baseline = evaluate(cli, design, folder / f"{slug}-baseline.json", save=saved)
    failures += check_report(baseline, f"{label} baseline")
    failures += body_volumes(baseline, f"{label} baseline", {"Body1": 79040, "Body2": 8000})
    failures += cold_reopen(cli, saved, folder, slug, baseline, exact=True)
    failures += expect_negative_piece(
        query_faces(cli, design, folder, f"{slug}-base"),
        f"{label} baseline face",
        1200,
        15,
    )
    failures += expect_pocket_centers(
        query_faces(cli, design, folder, f"{slug}-base-pockets"),
        f"{label} baseline pockets",
        [44, 59, 74],
    )
    failures += expect_negative_piece(
        query_faces(cli, design, folder, f"{slug}-split", "split_x=20 mm"),
        f"{label} split_x=20",
        800,
        10,
    )
    for name, edit, expected in (
        ("height", "plate_h=35 mm", {"Body1": 139040, "Body2": 8000}),
        ("count", "pat_count=4", {"Body1": 78720, "Body2": 8000}),
        ("spacing", "pat_spacing=12 mm", {"Body1": 79040, "Body2": 8000}),
        ("body2", "b2_h=30 mm", {"Body1": 79040, "Body2": 12000}),
    ):
        result = evaluate(cli, design, folder / f"{slug}-{name}.json", edit=edit)
        failures += check_report(result, f"{label} {name}")
        failures += body_volumes(result, f"{label} {name}", expected)
        if name == "spacing":
            failures += expect_pocket_centers(
                query_faces(cli, design, folder, f"{slug}-spacing-faces", edit),
                f"{label} spacing",
                [44, 56, 68],
            )
    for value in ("120 mm", "-20 mm"):
        result = evaluate(
            cli,
            design,
            folder / f"{slug}-miss-{value.split()[0]}.json",
            edit=f"split_x={value}",
            allow_errors=True,
        )
        split_error = feature_error(result, "SplitFace1")
        sketch_error = feature_error(result, "Sketch2")
        where = f"{label} split_x={value}"
        if "does not cross" not in split_error:
            failures.append(f"{where}: SplitFace1 error {split_error!r}")
        if POSITIVE_PIECE not in sketch_error or "no longer exists" not in sketch_error:
            failures.append(f"{where}: Sketch2 error {sketch_error!r}")
        failures += body_volumes(result, where, {"Body2": 8000})
    return failures


def emit_split_face_cadir(folder: Path) -> dict[str, Path]:
    outputs = {
        "CADMPEG_SPLIT_FACE_CADIR_OUT": folder / "route_a.cadir.json",
        "CADMPEG_SPLIT_FACE_F3D_CADIR_OUT": folder / "route_c.cadir.json",
        "CADMPEG_PATTERN_IDENTICAL_CADIR_OUT": folder / "pattern_identical.cadir.json",
        "CADMPEG_PATTERN_HOLE_CADIR_OUT": folder / "pattern_hole.cadir.json",
    }
    env = dict(os.environ)
    for key, path in outputs.items():
        env[key] = str(path)
    subprocess.run(
        [
            "cargo",
            "test",
            "-q",
            "-p",
            "cadmpeg",
            "--test",
            "integration",
            "split_face_pattern::emit_split_face_cadir",
            "--",
            "--ignored",
            "--nocapture",
        ],
        cwd=ROOT,
        env=env,
        check=True,
    )
    missing = [str(path) for path in outputs.values() if not path.is_file()]
    if missing:
        raise RuntimeError(f"split-face CADIR was not written: {missing}")
    return outputs


def verify_pattern_methods(cli: Path, cadmpeg: Path, folder: Path, identical: Path, hole: Path) -> list[str]:
    failures = []
    hole_volume = 48000.0 - 400.0 * math.pi
    rigid_hole = 48000.0 - 320.0 * math.pi
    for label, cadir, expected in (
        ("identical", identical, 46720.0),
        ("hole", hole, hole_volume),
    ):
        design = folder / f"pattern-{label}.sc"
        convert_container(cadmpeg, cadir, design)
        result = evaluate(cli, design, folder / f"pattern-{label}.json")
        failures += check_report(result, f"pattern {label}")
        bodies = result.get("bodies", [])
        actual = bodies[0].get("volume_mm3") if len(bodies) == 1 else None
        if not isinstance(actual, (int, float)) or not math.isclose(actual, expected, abs_tol=0.05):
            failures.append(f"pattern {label}: volume {actual}, expected {expected}")
        if label == "hole" and isinstance(actual, (int, float)) and math.isclose(actual, rigid_hole, abs_tol=0.05):
            failures.append(f"pattern hole: volume {actual} matches a rigid copy")
    return failures


def verify_split_face_routes(cli: Path, cadmpeg: Path, folder: Path) -> list[str]:
    subprocess.run(["cargo", "build", "-q", "--bin", "cadmpeg"], cwd=ROOT, check=True)
    emitted = emit_split_face_cadir(folder)
    route_a = folder / "route_a.sc"
    route_c = folder / "route_c.sc"
    convert_container(cadmpeg, emitted["CADMPEG_SPLIT_FACE_CADIR_OUT"], route_a)
    convert_container(cadmpeg, emitted["CADMPEG_SPLIT_FACE_F3D_CADIR_OUT"], route_c)
    failures = []
    try:
        if document_json(route_a)[0] != document_json(route_c)[0]:
            failures.append("route A and route C wrote different SolidCraft documents")
    except (OSError, KeyError, ValueError, zipfile.BadZipFile) as error:
        failures.append(f"route A/C document compare: {error}")
    failures += prove_split_face(cli, route_a, folder, "route A")
    failures += prove_split_face(cli, route_c, folder, "route C")

    saved = folder / "route_a_saved.sc"
    subprocess.run(
        [
            str(cli),
            "run",
            "--in",
            str(route_a),
            "--save",
            str(saved),
            "--json-out",
            str(folder / "route_a_saved.json"),
        ],
        check=True,
        capture_output=True,
    )
    route_b_cadir = folder / "route_b.cadir.json"
    subprocess.run(
        [
            str(cadmpeg),
            "convert",
            str(saved),
            "-o",
            str(route_b_cadir),
            "--to",
            "cadir",
            "--full-decode",
            "--force",
        ],
        check=True,
    )
    sidecar = route_b_cadir.with_suffix(".fidelity.json")
    if not sidecar.is_file():
        return failures + [f"route B: missing fidelity sidecar {sidecar.name}"]
    sidecar.unlink()
    for extra in folder.glob("*.fidelity.json"):
        extra.unlink()
    route_b_cadir.write_text(
        json.dumps(strip_replay(json.loads(route_b_cadir.read_text(encoding="utf-8")))),
        encoding="utf-8",
    )
    route_b = folder / "route_b.sc"
    convert_container(cadmpeg, route_b_cadir, route_b)
    failures += prove_split_face(cli, route_b, folder, "route B")
    failures += verify_pattern_methods(
        cli,
        cadmpeg,
        folder,
        emitted["CADMPEG_PATTERN_IDENTICAL_CADIR_OUT"],
        emitted["CADMPEG_PATTERN_HOLE_CADIR_OUT"],
    )
    return failures


def cargo_env(**extra: str) -> dict[str, str]:
    env = dict(os.environ)
    env["CARGO_INCREMENTAL"] = "0"
    env.update(extra)
    return env


def cache_members(path: Path) -> list[str]:
    with zipfile.ZipFile(path) as archive:
        return [name for name in archive.namelist() if name.startswith("cache/")]


def strip_cache(source: Path, dest: Path) -> None:
    with zipfile.ZipFile(source) as archive, zipfile.ZipFile(dest, "w") as stripped:
        for entry in archive.infolist():
            if not entry.filename.startswith("cache/"):
                stripped.writestr(entry, archive.read(entry))


def one_volume(result: dict, label: str, expected: float) -> list[str]:
    bodies = result.get("bodies", [])
    if len(bodies) != 1:
        return [f"{label}: expected one body, got {len(bodies)}"]
    actual = bodies[0].get("volume_mm3")
    if not isinstance(actual, (int, float)) or abs(actual - expected) > 1e-3:
        return [f"{label}: volume {actual}, expected {expected}"]
    return []


def verify_edit_reopen(cli: Path, cadmpeg: Path, folder: Path) -> list[str]:
    """Cache-free reopen after `cadmpeg edit --set` and `cadmpeg edit --config`."""
    source = folder / "slice.f3d"
    cadir = folder / "multi_config.cadir.json"
    source_sc = folder / "part.sc"
    subprocess.run(
        [
            "cargo", "test", "-q", "-p", "cadmpeg", "--test", "integration",
            "f3d_solidcraft::emit_edit_reopen_fixtures", "--", "--ignored", "--nocapture",
        ],
        cwd=ROOT,
        env=cargo_env(
            CADMPEG_F3D_SLICE_OUT=str(source),
            CADMPEG_EDIT_REOPEN_CADIR_OUT=str(cadir),
            CADMPEG_EDIT_REOPEN_SC_OUT=str(source_sc),
        ),
        check=True,
    )
    subprocess.run(
        ["cargo", "build", "-q", "--bin", "cadmpeg"],
        cwd=ROOT,
        env=cargo_env(),
        check=True,
    )
    failures: list[str] = []
    edited = folder / "edited.sc"
    baseline = folder / "baseline.sc"
    switched = folder / "switched.sc"
    base = folder / "base.sc"
    sc_edited = folder / "sc-edited.sc"
    for label, args, output in (
        ("set", ["edit", str(source), "--set", "w=30mm", "-o", str(edited)], edited),
        ("baseline", ["convert", str(source), "-o", str(baseline), "--force"], baseline),
        ("wide", ["edit", str(cadir), "--config", "Wide", "-o", str(switched)], switched),
        ("base", ["edit", str(cadir), "--config", "Base", "-o", str(base)], base),
        ("sc-set", ["edit", str(source_sc), "--set", "w=30mm", "-o", str(sc_edited)], sc_edited),
    ):
        result = subprocess.run([str(cadmpeg), *args], capture_output=True, text=True)
        if result.returncode != 0:
            failures.append(f"{label}: cadmpeg exited {result.returncode}")
            continue
        try:
            cached = cache_members(output)
        except (OSError, zipfile.BadZipFile):
            failures.append(f"{label}: output is not a SolidCraft container")
            continue
        if cached:
            failures.append(f"{label}: container stores cached B-rep")
        cold = folder / f"{label}-cold.sc"
        strip_cache(output, cold)
        try:
            report = evaluate(cli, cold, folder / f"{label}-cold.json")
        except subprocess.CalledProcessError:
            failures.append(f"{label}: solidcraft-cli rebuild failed")
            continue
        failures += check_report(report, label)
        expected = {
            "set": 19500.0,
            "baseline": 9000.0,
            "wide": 26250.0,
            "base": 9000.0,
            "sc-set": 19500.0,
        }[label]
        failures += one_volume(report, label, expected)
    return failures


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--convert", type=Path, metavar="INPUT_FILE")
    parser.add_argument("--cadmpeg", type=Path, default=ROOT / "target/debug/cadmpeg")
    parser.add_argument("--edit", action="append", default=[], metavar="NAME=EXPR")
    parser.add_argument(
        "--edit-reopen",
        action="store_true",
        help="rebuild a parameter edit of a Fusion-shaped file and of a SolidCraft container, and a configuration edit, without a cached B-rep",
    )
    args = parser.parse_args()
    if args.edit and not args.convert:
        parser.error("--edit requires --convert")
    if args.edit_reopen and (args.convert or args.edit):
        parser.error("--edit-reopen does not combine with --convert")
    if any("=" not in edit or not all(edit.split("=", 1)) for edit in args.edit):
        parser.error("--edit requires NAME=EXPR")
    cli = args.cli or Path(os.environ.get("SOLIDCRAFT_CLI", default_cli()))
    if not cli.exists():
        print(f"solidcraft-cli not found at {cli}", file=sys.stderr)
        return 2
    version = subprocess.run([str(cli), "--version"], check=True, capture_output=True, text=True)
    if args.edit_reopen:
        with tempfile.TemporaryDirectory() as folder:
            failures = verify_edit_reopen(cli, args.cadmpeg, Path(folder))
        for failure in failures:
            print(f"FAIL {failure}", file=sys.stderr)
        print("solidcraft edit reopen:", "failed" if failures else "ok")
        return 1 if failures else 0
    if version.stdout.strip() != "solidcraft-cli 0.60.2":
        print(f"unexpected solidcraft-cli version: {version.stdout.strip()}", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory() as folder:
        folder = Path(folder)
        if args.convert:
            failures = convert_check(cli, args.cadmpeg, args.convert, args.edit, folder)
        else:
            env = dict(os.environ, SOLIDCRAFT_WRITE_DIR=str(folder))
            subprocess.run(
                [
                    "cargo", "test", "-q", "-p", "cadmpeg-codec-solidcraft",
                    "write_files_for_the_native_check", "--", "--ignored",
                ],
                cwd=ROOT,
                env=env,
                check=True,
            )
            failures = (
                check(cli, folder, "")
                + check(cli, folder, ".json")
                + check_generated(cli, folder, "")
                + check_generated(cli, folder, ".json")
                + check_formula(cli, folder)
                + check_scenario_a(cli, folder)
                + check_scenario_b(cli, folder)
                + verify_scenario_c1(cli, folder)
                + verify_scenario_c(cli, folder)
                + verify_shell_and_hole(cli, folder)
                + verify_chamfer(cli, folder)
                + verify_revolve(cli, folder)
                + verify_conventions(cli, folder)
                + verify_pattern_and_mirror(cli, folder)
                + verify_public_f3d_vertical_slice(cli, args.cadmpeg, folder)
                + verify_step_blob_import(cli, args.cadmpeg, folder)
                + verify_dependency_cut_live_downstream(cli, folder)
                + verify_assembly(cli, folder)
                + verify_suppressed_body(cli, folder)
                + verify_split_face_routes(cli, args.cadmpeg, folder)
            )
            for stem in ("source", "edited", "generated", "source.json", "edited.json", "generated.json"):
                saved = folder / f"{stem}-saved.sc"
                result = evaluate(cli, folder / f"{stem}.sc", folder / f"{stem}-run.json", save=saved)
                failures += check_report(result, f"{stem} run")
                failures += cold_reopen(cli, saved, folder, stem, result)
    for failure in failures:
        print(f"FAIL {failure}", file=sys.stderr)
    print("solidcraft native check:", "failed" if failures else "ok")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
