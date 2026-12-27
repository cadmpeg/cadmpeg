#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run the writer tests or check in FreeCAD an FCStd file that caches no shape.

The objects that the expectations list under `stored` hold geometry of their
own. Every other shape must come from a recompute.
"""

import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import traceback
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REQUEST = "CADMPEG_FCSTD_PARAMETRIC_REQUEST"
SHAPE_EXTENSIONS = (".brp", ".brep", ".bin")
UNIFIED_TEST_BUILD_COMMAND = [
    "cargo", "test", "-q", "--no-run",
    "-p", "cadmpeg", "--test", "integration",
    "-p", "cadmpeg-codec-freecad", "--lib",
    "--no-default-features",
    "--features", "cadmpeg/fcstd,cadmpeg/step,cadmpeg/f3d,cadmpeg/solidcraft",
]
UNIFIED_EXAMPLE_BUILD_COMMAND = [
    "cargo", "build", "-q",
    "-p", "cadmpeg", "--bin", "cadmpeg",
    "-p", "cadmpeg-codec-freecad",
    "--example", "interop_outputs", "--example", "source_less",
    "--no-default-features",
    "--features",
    "cadmpeg/fcstd,cadmpeg/step,cadmpeg/f3d,cadmpeg/solidcraft,"
    "cadmpeg-core/test-support,cadmpeg-measure/test-support",
]
UNIFIED_BUILD_COMMANDS = (
    UNIFIED_TEST_BUILD_COMMAND,
    UNIFIED_EXAMPLE_BUILD_COMMAND,
)
MANIFEST_ARTIFACTS = (
    "cadmpeg",
    "interop_outputs",
    "source_less",
    "freecad_lib",
    "integration",
)
TEST_SELECTIONS = (
    ("freecad_lib", "crates/cadmpeg-codec-freecad", "parametric_live"),
    ("integration", "crates/cadmpeg", "f3d_freecad"),
    ("integration", "crates/cadmpeg", "f3d_parametric_extrude_converts_to_solidcraft_v87"),
    ("integration", "crates/cadmpeg", "portable_pad"),
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def check_carriers(document, path):
    with zipfile.ZipFile(path) as archive:
        xml = ET.fromstring(archive.read("Document.xml"))
    restored = {obj.Name: obj for obj in document.Objects}
    expected = []
    for obj in xml.findall("./Objects/Object"):
        name, kind = obj.attrib["name"], obj.attrib["type"]
        require(name in restored, f"{path}: FreeCAD did not restore {name} ({kind})")
        if kind == "Sketcher::SketchObject":
            expected.append(name)
    sketches = {name: obj for name, obj in restored.items() if obj.TypeId == "Sketcher::SketchObject"}
    require(sorted(expected) == sorted(sketches),
            f"{path}: expected sketches {sorted(expected)}, restored {sorted(sketches)}")
    checked = set()
    for obj in xml.findall("./ObjectData/Object"):
        name = obj.attrib["name"]
        require(name in restored, f"{path}: missing object {name} from ObjectData")
        if name not in sketches:
            continue
        require(name not in checked, f"{path}: duplicate ObjectData for sketch {name}")
        checked.add(name)
        sketch = sketches[name]
        geometry = obj.findall("./Properties/Property[@name='Geometry']/GeometryList/Geometry")
        require(len(geometry) == sketch.GeometryCount, f"{sketch.Name} lost geometry")
        for index, item in enumerate(geometry):
            flag = item.find("Construction").attrib["value"]
            extension = item.find("./GeoExtensions/GeoExtension[@type='Sketcher::SketchGeometryExtension']")
            flags = int(extension.attrib["geometryModeFlags"], 2)
            actual = sketch.getConstruction(index)
            require(flag in ("0", "1") and (flag == "1") == bool(flags & 2) == actual,
                    f"{sketch.Name} geometry {index} has inconsistent construction flags, "
                    f"getConstruction={actual}")
    require(checked == sketches.keys(), f"{path}: missing sketch ObjectData for {sketches.keys() - checked}")


def check_document(document, case, interop):
    for obj in document.Objects:
        states = list(obj.State)
        require(obj.isValid() and not any(s.lower() in ("invalid", "error") for s in states),
                f"{obj.Name} has invalid state {states!r}")
    for name, indices in case.get("construction", {}).items():
        sketch = document.getObject(name)
        require(sketch and sketch.TypeId == "Sketcher::SketchObject", f"missing sketch {name}")
        for index in indices:
            require(sketch.getConstruction(index),
                    f"{name} geometry {index} is not construction geometry")
    for name, dependencies in case.get("dependencies", {}).items():
        actual = {link.Name for link in document.getObject(name).OutList}
        require(set(dependencies) <= actual, f"{name} lacks dependencies {set(dependencies) - actual}")
    for name, expected in case["shapes"].items():
        shape = document.getObject(name).Shape
        actual = interop["shape_snapshot"](shape)
        require(actual.get("solids") == 1, f"{name} must have one solid")
        actual["center_of_mass"] = interop["native_value"](shape.Solids[0].CenterOfMass)
        interop["compare"](expected, {key: actual[key] for key in expected}, name)


def check_edit(document, edit, content):
    sheet = document.getObject(edit["sheet"])
    address = sheet.getCellFromAlias(edit["alias"])
    require(address and sheet.getContents(address) == content,
            f"expected {content!r} in {edit['alias']}")
    dependent = document.getObject(edit["dependent_object"])
    expressions = dict(dependent.ExpressionEngine)
    require(expressions.get(edit["dependent_property"]) == edit["dependent_expression"],
            f"unexpected expression on {dependent.Name}: {expressions!r}")
    return sheet, address


def stored_entries(xml, stored):
    """The archive entries that hold the shapes of the objects `stored`."""
    return {part.attrib["file"]
            for obj in xml.findall("./ObjectData/Object") if obj.attrib["name"] in stored
            for part in obj.findall("./Properties/Property[@name='Shape']/Part")}


def without_shapes(saved, stored):
    cold = saved.with_suffix(".cold.FCStd")
    with zipfile.ZipFile(saved) as source, zipfile.ZipFile(cold, "w") as target:
        xml = ET.fromstring(source.read("Document.xml"))
        kept = stored_entries(xml, stored)
        for obj in xml.findall("./ObjectData/Object"):
            props = obj.find("Properties")
            if props is None or obj.attrib["name"] in stored:
                continue
            for shape in props.findall("./Property[@name='Shape']"):
                props.remove(shape)
                props.set("Count", str(len(props.findall("Property"))))
        target.writestr("Document.xml", ET.tostring(xml, encoding="utf-8", xml_declaration=True))
        for entry in source.infolist():
            if entry.filename != "Document.xml" and (
                    entry.filename in kept
                    or not entry.filename.lower().endswith(SHAPE_EXTENSIONS)):
                target.writestr(entry, source.read(entry))
    return cold


def native_check(request):
    import FreeCAD as app

    interop = runpy.run_path(str(ROOT / "tools/validate_fcstd_interop.py"))
    case = json.loads(request.read_text(encoding="utf-8"))
    print("FreeCAD", ".".join(app.Version()[:3]), flush=True)
    if "reference" in case:
        reference = case["reference"]
        source = app.openDocument(reference["path"])
        try:
            require(source.getObject(reference["object"]).Shape.isNull(),
                    "reference already has a cached shape")
            require(source.recompute() >= 0, "reference recompute failed")
            check_document(source, {"shapes": {reference["object"]: case["shapes"]["Body"]}},
                           interop)
        finally:
            app.closeDocument(source.Name)
    document = app.openDocument(case["input"])
    edit = case.get("edit")
    stored = case.get("stored", [])
    edited = request.with_suffix(".FCStd")
    try:
        for name in case["shapes"].keys() - set(stored):
            require(document.getObject(name).Shape.isNull(), f"{name} already has a shape")
        for name in stored:
            require(not document.getObject(name).Shape.isNull(), f"{name} has no stored shape")
        require(document.recompute() >= 0, "initial recompute failed")
        check_carriers(document, case["input"])
        check_document(document, case, interop)
        if edit:
            sheet, address = check_edit(document, edit, edit["before"])
            sheet.set(address, edit["value"])
            require(document.recompute() >= 0, "edit recompute failed")
            check_edit(document, edit, edit["value"])
            check_document(document, edit["after"], interop)
            document.saveAs(str(edited))
    finally:
        app.closeDocument(document.Name)
    if edit:
        for path in (edited, without_shapes(edited, stored)):
            document = app.openDocument(str(path))
            try:
                if path != edited:
                    for name in edit["after"]["shapes"].keys() - set(stored):
                        require(document.getObject(name).Shape.isNull(), f"{name} already has a shape")
                interop["recompute"](document)
                check_edit(document, edit, edit["value"])
                check_document(document, edit["after"], interop)
                check_carriers(document, path)
            finally:
                app.closeDocument(document.Name)
    # FreeCAD can return exit code zero after an uncaught Python exception.
    request.with_suffix(".ok").touch()


def verify_input(cli, path, case, work):
    with zipfile.ZipFile(path) as archive:
        require("Document.xml" in archive.namelist(), "missing Document.xml")
        stored = stored_entries(ET.fromstring(archive.read("Document.xml")), case.get("stored", []))
        require(not any(name.lower().endswith(SHAPE_EXTENSIONS) and name not in stored
                        for name in archive.namelist()), "input has a shape cache")
    require(case.get("shapes"), "missing shape expectations")
    request = work / "case.json"
    request.write_text(json.dumps(dict(case, input=str(path.resolve()))), encoding="utf-8")
    env = {**os.environ, "QT_QPA_PLATFORM": "offscreen", REQUEST: str(request)}
    result = subprocess.run([str(cli), str(Path(__file__).resolve())], env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            check=False, timeout=180)
    print(result.stdout.decode(errors="replace"), end="")
    require(result.returncode == 0 and request.with_suffix(".ok").is_file(),
            "FreeCAD parametric verification failed")
    print("CADMPEG_FREECAD_PARAMETRIC_OK", flush=True)


def artifact_key(message, package_name):
    if message.get("reason") != "compiler-artifact" or not message.get("executable"):
        return None
    package = package_name(message["package_id"])
    target = message["target"]
    kind = target["kind"][0]
    name = target["name"]
    is_test = bool(message["profile"]["test"])
    if package == "cadmpeg" and kind == "bin" and name == "cadmpeg" and not is_test:
        return "cadmpeg"
    if package == "cadmpeg" and kind == "test" and name == "integration" and is_test:
        return "integration"
    if package == "cadmpeg-codec-freecad" and kind == "lib" and is_test:
        return "freecad_lib"
    if (package == "cadmpeg-codec-freecad" and kind == "example"
            and name in ("interop_outputs", "source_less") and not is_test):
        return name
    return None


def parse_build_manifest(messages, package_name):
    found = {}
    for line in messages.splitlines():
        if not line.startswith("{"):
            continue
        message = json.loads(line)
        key = artifact_key(message, package_name)
        if key is not None:
            found[key] = message["executable"]
    missing = [key for key in MANIFEST_ARTIFACTS if key not in found]
    require(not missing, f"missing expected build artifacts: {missing}")
    return {key: found[key] for key in MANIFEST_ARTIFACTS}


def build_manifest(manifest_path):
    scripts_dir = str(Path(__file__).resolve().parent)
    if scripts_dir not in sys.path:
        sys.path.insert(0, scripts_dir)
    import ci_cargo

    ram_text = os.environ.get("CI_RUNNER_RAM_GIB", "").strip()
    ram_gib = int(ram_text) if ram_text.isdigit() else None
    env = None
    lock_dir = None
    log_path = None
    log_offset = 0
    tailer = None
    if ram_gib is not None and sys.platform != "win32":
        lock_dir = tempfile.mkdtemp(prefix="cadmpeg-rustc-lock-")
        log_path = ci_cargo.telemetry_log_path("freecad-build")
        log_path.parent.mkdir(parents=True, exist_ok=True)
        log_offset = log_path.stat().st_size if log_path.exists() else 0
        env = os.environ.copy()
        env["RUSTC_WRAPPER"] = str(ci_cargo.low_ram_rustc_wrapper())
        env["CI_RUSTC_LOCK_FILE"] = str(Path(lock_dir) / "budget")
        env["CI_RUSTC_MEMORY_GIB"] = str(ram_gib - ci_cargo.RESERVED_RAM_GIB)
        env["CI_RUSTC_LOG"] = str(log_path)
        env["CI_TEST_SHARD"] = "freecad"
        tailer = ci_cargo.TelemetryTailer(log_path, start_offset=log_offset)
        tailer.start()
    messages = []
    try:
        for command in UNIFIED_BUILD_COMMANDS:
            built = subprocess.run(
                [*command, "--message-format=json-render-diagnostics"],
                cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True, check=False,
            )
            require(built.returncode == 0,
                    f"unified FreeCAD build failed with exit code {built.returncode}: {command}")
            messages.append(built.stdout)
    finally:
        if tailer is not None:
            tailer.stop()
        if lock_dir is not None:
            if log_path is not None:
                ci_cargo.report_memory_budget(log_path, start_offset=log_offset, ram_gib=ram_gib)
            shutil.rmtree(lock_dir, ignore_errors=True)
    manifest = parse_build_manifest("\n".join(messages), ci_cargo.package_name)
    for key, executable in manifest.items():
        require(Path(executable).is_file(), f"missing built artifact {key}: {executable}")
    manifest_path.parent.mkdir(parents=True, exist_ok=True)
    manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8")


def run_test_manifest(cli, manifest_path):
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    for key in ("cadmpeg", "freecad_lib", "integration"):
        require(key in manifest and Path(manifest[key]).is_file(),
                f"missing test manifest artifact {key}: {manifest.get(key)}")
    for key, rel_cwd, selection in TEST_SELECTIONS:
        env = {**os.environ, "FREECAD_CLI": str(cli)}
        if key == "integration":
            env["CARGO_BIN_EXE_cadmpeg"] = manifest["cadmpeg"]
        result = subprocess.run(
            [manifest[key], selection], cwd=ROOT / rel_cwd, env=env,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False,
        )
        print(result.stdout.decode(errors="replace"), end="", flush=True)
        require(result.returncode == 0 and b"test result: ok." in result.stdout
                and b"test result: ok. 0 passed" not in result.stdout,
                f"test selection failed: {key} {selection}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--input", type=Path)
    parser.add_argument("--expectations", type=Path)
    parser.add_argument("--build-manifest", type=Path)
    parser.add_argument("--test-manifest", type=Path)
    args = parser.parse_args()
    if args.build_manifest:
        if args.cli or args.input or args.expectations or args.test_manifest:
            parser.error("--build-manifest cannot be combined with other options")
        build_manifest(args.build_manifest.expanduser().resolve())
        return
    if not args.cli:
        parser.error("the following arguments are required: --cli")
    cli = args.cli.expanduser().resolve()
    if not cli.is_file():
        parser.error(f"FreeCAD CLI does not exist: {cli}")
    if args.input or args.expectations:
        if args.test_manifest:
            parser.error("--test-manifest cannot be combined with --input/--expectations")
        if not (args.input and args.expectations):
            parser.error("supply --input and --expectations together")
        case = json.loads(args.expectations.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory(prefix="fcstd-", dir=args.input.resolve().parent) as directory:
            verify_input(cli, args.input, case, Path(directory))
        return
    if args.test_manifest:
        run_test_manifest(cli, args.test_manifest.expanduser().resolve())
        return
    env = {**os.environ, "FREECAD_CLI": str(cli)}
    integration = ["-p", "cadmpeg", "--no-default-features", "--features", "fcstd,f3d,solidcraft",
                   "--test", "integration"]
    for selection in (["-p", "cadmpeg-codec-freecad", "--lib", "parametric_live"],
                      [*integration, "f3d_freecad"],
                      [*integration, "f3d_parametric_extrude_converts_to_solidcraft_v87"],
                      [*integration, "portable_pad"]):
        result = subprocess.run(["cargo", "test", "-q", *selection], cwd=ROOT, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=False)
        print(result.stdout.decode(errors="replace"), end="", flush=True)
        require(result.returncode == 0 and b"test result: ok." in result.stdout
                and b"test result: ok. 0 passed" not in result.stdout,
                f"test selection failed: {selection}")


if REQUEST in os.environ:
    try:
        native_check(Path(os.environ[REQUEST]))
    except Exception:
        traceback.print_exc()
        raise
elif __name__ == "__main__":
    main()
