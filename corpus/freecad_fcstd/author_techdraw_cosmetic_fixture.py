# SPDX-License-Identifier: CC0-1.0
# Original blank-document fixture dedicated to CC0-1.0.
# Cosmetic curves and adjusted center lines of one view, authored using FreeCAD's public scripting API.
# Run: CADMPEG_FCSTD_OUTPUT=<folder> freecadcmd author_techdraw_cosmetic_fixture.py
# No installed template is copied.
import math
import os
import time

import FreeCAD as App
import Part

V = App.Vector
SCALE = 2.0
out = os.environ["CADMPEG_FCSTD_OUTPUT"]
os.makedirs(out, exist_ok=True)
svg = os.path.join(out, "techdraw-cosmetic-template.svg")
with open(svg, "w") as f:
    f.write('''<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210">
<rect x="10" y="10" width="277" height="190" fill="none" stroke="black" stroke-width="0.5"/></svg>''')

doc = App.newDocument("TechDrawCosmetic")
doc.License = "CC0-1.0"
doc.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"
# An L, so that a mirrored or turned view is not equal to itself.
outline = [V(0, 0, 0), V(60, 0, 0), V(60, 10, 0), V(20, 10, 0), V(20, 40, 0), V(0, 40, 0), V(0, 0, 0)]
plate = doc.addObject("Part::Feature", "Plate")
plate.Shape = Part.Face(Part.makePolygon(outline)).extrude(V(0, 0, 5))
page = doc.addObject("TechDraw::DrawPage", "Page")
template = doc.addObject("TechDraw::DrawSVGTemplate", "Template")
template.Template = svg
page.Template = template
view = doc.addObject("TechDraw::DrawViewPart", "View")
page.addView(view)
view.Source = [plate]
view.Direction = V(0, 0, 1)
view.XDirection = V(1, 0, 0)
view.ScaleType = "Custom"
view.Scale = SCALE
view.X, view.Y = 150, 100


def drawn():
    view.touch()
    doc.recompute(None, True)
    for _ in range(50):
        if view.getVisibleEdges():
            return view.getVisibleEdges()
        time.sleep(0.2)
    raise RuntimeError("The view has no projected edges")


def ends(edge):
    return [(vertex.Point.x, vertex.Point.y) for vertex in edge.Vertexes]


projected = drawn()
upright = [
    f"Edge{index}"
    for index, edge in enumerate(projected)
    if abs(ends(edge)[0][0] - ends(edge)[1][0]) < 1e-6 and ends(edge)[0][0] < 0
]
if len(upright) != 2:
    raise RuntimeError(f"Expected the two upright edges of the leg, got {upright}")

# References, mode, adjustment, and the unadjusted line in the view frame, Y up. The program changes
# Flip each time it opens a file, so the drawing agrees with the file as it is saved here.
LEG = ((-20, 20), (-20, -15))
CORNERS = ((5, -45), (-5, 15))
cases = [
    (upright, 0, {}, LEG),
    (upright, 0, {"Flip": True}, LEG),
    (upright, 0, {"HorizShift": 3.0}, LEG),
    (upright, 0, {"VertShift": 2.0}, LEG),
    (upright, 0, {"Rotation": 30.0}, LEG),
    (upright, 0, {"Extension": 4.0}, LEG),
    (upright, 0, {"HorizShift": 3.0, "VertShift": 2.0, "Rotation": 30.0, "Extension": 4.0}, LEG),
    (upright, 0, {"Flip": True, "Rotation": 30.0}, LEG),
    (["Vertex0", "Vertex2"], 2, {}, CORNERS),
    (["Vertex0", "Vertex2"], 2, {"Flip": True, "Rotation": 30.0, "HorizShift": 3.0, "Extension": 4.0}, CORNERS),
    (["Face0"], 1, {"Rotation": -20.0, "VertShift": -1.5}, ((-30, 0), (30, 0))),
]
for references, mode, adjustment, _ in cases:
    line = view.getCenterLine(view.makeCenterLine(references, mode))
    for name, value in adjustment.items():
        setattr(line, name, value)
view.makeCosmeticLine(V(-10, -12, 0), V(4, 8, 0))
view.makeCosmeticCircle(V(5, -6, 0), 3.0)
view.makeCosmeticCircleArc(V(5, -6, 0), 4.0, 10.0, 80.0)
view.makeCosmeticCircleArc(V(-5, -6, 0), 4.0, 10.0, 280.0)


def expected(references, line, adjustment):
    """The drawn line in sheet millimetres, Y down."""
    (ax, ay), (bx, by) = line
    mx, my = (ax + bx) / 2, (ay + by) / 2
    ux, uy = bx - mx, by - my
    half = math.hypot(ux, uy)
    turn = math.radians(adjustment.get("Rotation", 0.0))
    ux, uy = (ux * math.cos(turn) - uy * math.sin(turn)) / half, (ux * math.sin(turn) + uy * math.cos(turn)) / half
    extension = adjustment.get("Extension", 0.0)
    if adjustment.get("Flip") and references[0].startswith("Vertex"):
        extension = -extension
    reach = half * SCALE + extension
    cx = (mx + adjustment.get("HorizShift", 0.0)) * SCALE
    cy = (my + adjustment.get("VertShift", 0.0)) * SCALE
    return sorted([(cx - ux * reach, -(cy - uy * reach)), (cx + ux * reach, -(cy + uy * reach))])


added = drawn()[len(projected):]
curves, lines = added[: len(added) - len(cases)], added[len(added) - len(cases):]
for edge in curves:
    middle = edge.valueAt((edge.FirstParameter + edge.LastParameter) / 2)
    print("cosmetic", edge.Curve.TypeId, [tuple(round(c, 4) for c in p) for p in ends(edge)], (round(middle.x, 4), round(middle.y, 4)))
wrong = 0
for edge, (references, mode, adjustment, line) in zip(lines, cases):
    want, got = expected(references, line, adjustment), sorted(ends(edge))
    if max(abs(a - b) for p, q in zip(want, got) for a, b in zip(p, q)) > 1e-3:
        wrong += 1
        print("MISMATCH", mode, adjustment, want, got)
if wrong or len(lines) != len(cases):
    raise RuntimeError(f"{wrong} center lines are not drawn as stated")
print("center lines as stated:", len(lines))
doc.saveAs(os.path.join(out, "techdraw-cosmetic.FCStd"))
