# SPDX-License-Identifier: CC0-1.0
# Original blank-document fixture dedicated to CC0-1.0.
# Two sheet-metal strips, each with two bends in a row and a flat pattern. The second bend of one turns back, and that of the
# other turns on. Authored using FreeCAD's public scripting API and the installed SheetMetal add-on.
# Run: CADMPEG_FCSTD_OUTPUT=<folder> freecadcmd author_sheet_chains_fixture.py
import importlib
import math
import os

import FreeCAD as App
import Part

V = App.Vector
out = os.environ["CADMPEG_FCSTD_OUTPUT"]
os.makedirs(out, exist_ok=True)
THICKNESS, RADIUS, K_FACTOR, WIDTH = 2, 1, 0.44, 12
# A wall starts inside the part before it, so each bend takes this from the length on both of its sides.
BEND = RADIUS + THICKNESS

doc = App.newDocument("SheetChains")
doc.License = "CC0-1.0"
doc.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"


def feature(body, name, module, proxy, *args):
    item = body.newObject("PartDesign::FeaturePython", name)
    getattr(importlib.import_module(module), proxy)(item, *args)
    return item


def put(item, **values):
    known = {p.replace("_", "").lower(): p for p in item.PropertiesList}
    for name, value in values.items():
        setattr(item, known[name.lower()], value)


def across(shape, x, z):
    """The edge over the whole width at `x` and `z`."""
    found = [
        f"Edge{i}"
        for i, edge in enumerate(shape.Edges, 1)
        if abs(edge.Length - WIDTH) < 1e-6 and all(abs(v.X - x) < 1e-6 and abs(v.Z - z) < 1e-6 for v in edge.Vertexes)
    ]
    assert len(found) == 1, (x, z, found)
    return found[0]


def wall(body, name, base, edge, length):
    item = feature(body, name, "SheetMetalCmd", "SMBendWall", base, [edge])
    put(item, radius=RADIUS, length=length, angle=90, BendType="Material Inside", LengthSpec="Outer Sharp", kfactor=K_FACTOR)
    doc.recompute()
    return item


def strip(name, plate, second, offset):
    """A plate, a wall up from its end, and a wall from the edge of that wall `second` across its thickness."""
    body = doc.addObject("PartDesign::Body", name)
    body.Placement.Base = V(0, offset, 0)
    sketch = body.newObject("Sketcher::SketchObject", name + "Outline")
    corners = [V(0, 0, 0), V(plate, 0, 0), V(plate, WIDTH, 0), V(0, WIDTH, 0)]
    sketch.addGeometry([Part.LineSegment(a, b) for a, b in zip(corners, corners[1:] + corners[:1])], False)
    pad = body.newObject("PartDesign::Pad", name + "Plate")
    pad.Profile, pad.Length = sketch, THICKNESS
    doc.recompute()
    leg = wall(body, name + "Leg", pad, across(pad.Shape, plate, THICKNESS), 10 + 2 * BEND)
    top = leg.Shape.BoundBox.ZMax
    xs = sorted({round(v.X, 6) for v in leg.Shape.Vertexes if abs(v.Z - top) < 1e-6})
    print(name, "leg ends at z", top, "x", xs)
    end = wall(body, name + "End", leg, across(leg.Shape, xs[second], top), 20 + BEND)
    fixed = [f"Face{i}" for i, face in enumerate(end.Shape.Faces, 1) if abs(face.BoundBox.ZMax) < 1e-6 and face.BoundBox.XMin < 1e-6 and face.BoundBox.XLength > 1]
    assert len(fixed) == 1, fixed
    flat = feature(body, name + "Flat", "SheetMetalUnfoldCmd", "SMUnfold", end, fixed)
    put(flat, KFactor=K_FACTOR, KFactorStandard="ansi", GenerateSketch=False)
    doc.recompute()
    body.Tip = end
    doc.recompute()
    for item in (pad, leg, end):
        assert item.isValid() and item.Shape.isValid() and len(item.Shape.Solids) == 1, item.Name
    box = flat.Shape.BoundBox
    flats = plate - BEND + 10 + 20
    length = flats + 2 * math.pi / 2 * (RADIUS + K_FACTOR * THICKNESS)
    folded = WIDTH * (THICKNESS * flats + 2 * math.pi / 4 * (9 - 1))
    print(name, "flat", [round(v, 6) for v in (box.XLength, box.YLength, box.ZLength)], "expected length", round(length, 6))
    print(name, "folded volume", round(end.Shape.Volume, 6), "expected", round(folded, 6), "flat volume", round(flat.Shape.Volume, 6), "expected", round(length * WIDTH * THICKNESS, 6))
    print(name, "vertices", sorted({(round(v.X, 4), round(v.Z, 4)) for v in end.Shape.Vertexes}))
    return body


strip("Back", 53, 1, 0)
strip("On", 48, 0, 30)
for item in doc.Objects:
    if item.State and "Invalid" in item.State:
        raise SystemExit(f"{item.Name} {item.State}")
doc.saveAs(os.path.join(out, "sheet-chains.FCStd"))
print("SAVED")
