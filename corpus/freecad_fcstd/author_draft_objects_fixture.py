# SPDX-License-Identifier: CC0-1.0
"""Author Draft curves and points, each compared with the shape its properties state."""

import math
import os
from pathlib import Path
import sys

import Draft
import FreeCAD as App
import Part

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "draft_objects.FCStd"
target.unlink(missing_ok=True)

V = App.Vector
document = App.newDocument("DraftObjects")
metadata(document, "Draft curves and points outside a Body")
document.License = "CC0-1.0"
document.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"


def placed(slot):
    """A placement of its own for each object, turned about a slanted axis."""
    return App.Placement(V(40 * slot, 5, 3), App.Rotation(V(1, 2, 3), 35))


def finish(item, name, slot):
    item.Label = name
    if slot is not None:
        item.Placement = placed(slot)
    document.recompute()
    if not item.isValid():
        raise RuntimeError(f"{name} is invalid")
    return item


def stands(item, faces, points, length=None):
    """Compare the shape with `points` in the frame of the object."""
    shape = item.Shape
    if len(shape.Faces) != faces:
        raise RuntimeError(f"{item.Label} has {len(shape.Faces)} faces")
    want = [item.Placement.multVec(point) for point in points]
    got = [vertex.Point for vertex in shape.Vertexes]
    if len(want) != len(got) or any(
        min(point.distanceToPoint(other) for other in got) > 1e-6 for point in want
    ):
        raise RuntimeError(f"{item.Label} has its vertices at {got}, not {want}")
    if length is not None and abs(shape.Length - length) > 1e-6:
        raise RuntimeError(f"{item.Label} has the length {shape.Length}, not {length}")


corners = [V(0, 0, 0), V(12, 0, 0), V(12, 7, 0), V(4, 9, 0)]
sides = [(b - a).Length for a, b in zip(corners, corners[1:] + corners[:1])]

wire = finish(Draft.make_wire(corners, closed=False, face=False), "OpenWire", 0)
stands(wire, 0, wire.Points, sum(sides[:3]))
outline = finish(Draft.make_wire(corners, closed=True, face=False), "ClosedWire", 1)
stands(outline, 0, outline.Points, sum(sides))
wire = finish(Draft.make_wire(corners, closed=True, face=True), "FilledWire", 2)
stands(wire, 1, wire.Points, sum(sides))

plate = finish(Draft.make_rectangle(14, 6, face=True), "FilledRectangle", 3)
length, height = plate.Length.Value, plate.Height.Value
stands(plate, 1, [V(0, 0, 0), V(length, 0, 0), V(length, height, 0), V(0, height, 0)], 40)

circle = finish(Draft.make_circle(5, face=True), "FilledCircle", 4)
stands(circle, 1, [V(circle.Radius.Value, 0, 0)], 10 * math.pi)
arc = finish(Draft.make_circle(5, face=False, startangle=20, endangle=110), "Arc", 5)
ends = [math.radians(angle.Value) for angle in (arc.FirstAngle, arc.LastAngle)]
stands(arc, 0, [V(5 * math.cos(end), 5 * math.sin(end), 0) for end in ends], 2.5 * math.pi)


def regular(count, radius, turn=0.0):
    angles = [math.tau * at / count + turn for at in range(count)]
    return [V(radius * math.cos(angle), radius * math.sin(angle), 0) for angle in angles]


for slot, inscribed, name in ((6, True, "InscribedPolygon"), (7, False, "CircumscribedPolygon")):
    polygon = finish(Draft.make_polygon(6, radius=5, inscribed=inscribed, face=True), name, slot)
    reach = 5 if inscribed else 5 / math.cos(math.pi / 6)
    stands(polygon, 1, regular(6, reach), 6 * 2 * reach * math.sin(math.pi / 6))

through = [V(0, 0, 0), V(5, 4, 0), V(10, 0, 0), V(15, 4, 0)]
spline = finish(Draft.make_bspline(through, closed=False, face=False), "OpenSpline", 8)
stands(spline, 0, [spline.Points[0], spline.Points[-1]])
off = max(spline.Shape.distToShape(Part.Vertex(spline.Placement.multVec(p)))[0] for p in through)
if off > 1e-6:
    raise RuntimeError(f"the spline misses a point by {off}")

point = finish(Draft.make_point(7, 8, 9), "Point", None)
stands(point, 0, [V(0, 0, 0)])
if (point.Shape.Vertexes[0].Point - V(7, 8, 9)).Length > 1e-9:
    raise RuntimeError("the point is at another place")



def raised(name, base, volume):
    """A solid extrusion of `base` by 4 along its normal."""
    solid = document.addObject("Part::Extrusion", name)
    solid.Base = base
    solid.DirMode = "Normal"
    solid.LengthFwd = 4
    solid.Solid = True
    document.recompute()
    if not solid.isValid() or abs(solid.Shape.Volume - volume) > 1e-6:
        raise RuntimeError(f"{name} is not its profile raised by 4")


raised("Block", plate, 14 * 6 * 4)
# The area of the four corners is 82.
raised("Prism", outline, 82 * 4)

document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
