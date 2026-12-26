# SPDX-License-Identifier: CC0-1.0
# Original blank-document fixture dedicated to CC0-1.0.
# Distances between two vertices, two edges, and a vertex and an edge, in an upright and in a turned view, and a note and
# a symbol on a page and on each view. Authored using FreeCAD's public scripting API.
# Run: CADMPEG_FCSTD_OUTPUT=<folder> freecadcmd author_techdraw_distances_fixture.py
# No installed template is copied.
import math
import os
import time

import FreeCAD as App
import Part

V = App.Vector
out = os.environ["CADMPEG_FCSTD_OUTPUT"]
os.makedirs(out, exist_ok=True)
svg = os.path.join(out, "techdraw-distances-template.svg")
with open(svg, "w") as f:
    f.write('''<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210">
<rect x="10" y="10" width="277" height="190" fill="none" stroke="black" stroke-width="0.5"/></svg>''')
MARK = '<svg xmlns="http://www.w3.org/2000/svg" width="8mm" height="4mm" viewBox="0 0 8 4"><rect width="8" height="4" fill="none" stroke="black"/></svg>'

doc = App.newDocument("TechDrawDistances")
doc.License = "CC0-1.0"
doc.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"
# An L with a slanted corner, so that no view of it is equal to its mirror image.
outline = [(0, 0), (60, 0), (60, 10), (20, 10), (20, 40), (0, 40), (0, 30), (-15, 22), (0, 0)]
plate = doc.addObject("Part::Feature", "Plate")
plate.Shape = Part.Face(Part.makePolygon([V(x, y, 0) for x, y in outline])).extrude(V(0, 0, 5))
page = doc.addObject("TechDraw::DrawPage", "Page")
template = doc.addObject("TechDraw::DrawSVGTemplate", "Template")
template.Template = svg
page.Template = template


def add(kind, name, x, y, owner=None):
    item = doc.addObject(kind, name)
    page.addView(item)
    if owner is not None:
        item.Owner = owner
    item.X, item.Y = x, y
    return item


def note(suffix, x, y, owner=None):
    add("TechDraw::DrawViewAnnotation", "Note" + suffix, x, y, owner).Text = ["Note " + suffix]
    add("TechDraw::DrawViewSymbol", "Mark" + suffix, x, y, owner).Symbol = MARK


cases = [
    ("OneEdge", ("Edge6",)),
    ("Vertices", ("Vertex0", "Vertex3")),
    ("VerticesReversed", ("Vertex3", "Vertex0")),
    ("ParallelEdges", ("Edge0", "Edge2")),
    ("EdgesApart", ("Edge1", "Edge4")),
    ("SlantedEdge", ("Edge0", "Edge6")),
    ("VertexEdge", ("Vertex3", "Edge5")),
    ("EdgeVertex", ("Edge6", "Vertex3")),
]


def nearest(first, second, extended):
    """The nearest points of two segments; a segment with one point is a vertex, whose partner is an unbounded line."""

    def foot(point, segment):
        (ax, ay), (bx, by) = segment
        dx, dy = bx - ax, by - ay
        square = dx * dx + dy * dy
        at = ((point[0] - ax) * dx + (point[1] - ay) * dy) / square if square else 0.0
        at = at if extended else max(0.0, min(1.0, at))
        return ax + at * dx, ay + at * dy

    candidates = []
    if not extended or first[0] == first[1]:
        candidates += [(p, foot(p, second)) for p in first]
    if not extended or second[0] == second[1]:
        candidates += [(foot(p, first), p) for p in second]
    return min(candidates, key=lambda pair: math.dist(*pair))


wrong = 0
for prefix, scale, turn, x in (("Upright", 2.0, 0.0, 90), ("Turned", 0.5, 30.0, 230)):
    view = add("TechDraw::DrawViewPart", prefix, x, 105)
    view.Source = [plate]
    view.Direction = V(0, 0, 1)
    view.XDirection = V(1, 0, 0)
    view.ScaleType = "Custom"
    view.Scale = scale
    view.Rotation = turn
    view.touch()
    doc.recompute(None, True)
    for _ in range(50):
        if view.getVisibleEdges():
            break
        time.sleep(0.2)
    flat = lambda point: (point[0] / scale, point[1] / scale)
    edges = [[flat(v.Point) for v in edge.Vertexes] for edge in view.getVisibleEdges()]
    vertices = [flat(point) for point in view.getVisibleVertexes()]
    shape = lambda name: [vertices[int(name[6:])]] * 2 if name[0] == "V" else edges[int(name[4:])]
    stated = []
    for name, references in cases:
        for kind in ("Distance", "DistanceX", "DistanceY"):
            dimension = doc.addObject("TechDraw::DrawViewDimension", prefix + name + kind[8:])
            page.addView(dimension)
            dimension.Type = kind
            dimension.References2D = [(view, reference) for reference in references]
            dimension.X, dimension.Y = 5, 5
            stated.append((dimension, kind, references))
    doc.recompute(None, True)
    for dimension, kind, references in stated:
        (ax, ay), (bx, by) = shape(references[0]) if len(references) == 1 else nearest(*map(shape, references), any(r[0] == "V" for r in references) and any(r[0] == "E" for r in references))
        want = {"Distance": math.hypot(ax - bx, ay - by), "DistanceX": abs(ax - bx), "DistanceY": abs(ay - by)}[kind]
        print(dimension.Name, round(dimension.getRawValue(), 6), round(want, 6))
        wrong += abs(dimension.getRawValue() - want) > 1e-5
    note(prefix, 10, 7, view)
note("Page", 40, 30)
doc.recompute(None, True)
if wrong:
    raise RuntimeError(f"{wrong} dimensions have another value than stated")
doc.saveAs(os.path.join(out, "techdraw-distances.FCStd"))
print("DISTANCES-DONE")
