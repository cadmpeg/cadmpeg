#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run the writer tests or check a cache-free FCStd file in FreeCAD."""

import argparse
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import traceback
import xml.etree.ElementTree as ET
import zipfile

ROOT = Path(__file__).resolve().parents[1]
REQUEST = "CADMPEG_FCSTD_PARAMETRIC_REQUEST"
SHAPE_EXTENSIONS = (".brp", ".brep", ".bin")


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


def without_shapes(saved):
    cold = saved.with_suffix(".cold.FCStd")
    with zipfile.ZipFile(saved) as source, zipfile.ZipFile(cold, "w") as target:
        xml = ET.fromstring(source.read("Document.xml"))
        for props in xml.findall("./ObjectData/Object/Properties"):
            for shape in props.findall("./Property[@name='Shape']"):
                props.remove(shape)
                props.set("Count", str(len(props.findall("Property"))))
        target.writestr("Document.xml", ET.tostring(xml, encoding="utf-8", xml_declaration=True))
        for entry in source.infolist():
            if entry.filename != "Document.xml" and not entry.filename.lower().endswith(SHAPE_EXTENSIONS):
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
    edited = request.with_suffix(".FCStd")
    try:
        for name in case["shapes"]:
            require(document.getObject(name).Shape.isNull(), f"{name} already has a shape")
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
        for path in (edited, without_shapes(edited)):
            document = app.openDocument(str(path))
            try:
                if path != edited:
                    for name in edit["after"]["shapes"]:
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
        require(not any(name.lower().endswith(SHAPE_EXTENSIONS)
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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--input", type=Path)
    parser.add_argument("--expectations", type=Path)
    args = parser.parse_args()
    cli = args.cli.expanduser().resolve()
    if not cli.is_file():
        parser.error(f"FreeCAD CLI does not exist: {cli}")
    if args.input or args.expectations:
        if not (args.input and args.expectations):
            parser.error("supply --input and --expectations together")
        case = json.loads(args.expectations.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory(prefix="fcstd-", dir=args.input.resolve().parent) as directory:
            verify_input(cli, args.input, case, Path(directory))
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
