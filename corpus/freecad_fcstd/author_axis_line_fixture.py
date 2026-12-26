# SPDX-License-Identifier: CC0-1.0
"""Author the CC0 fixtures that show which line an axis selection names.

The files `sketch_axis_*` select a line of a sketch, `edge_axis_*` a straight
edge of a solid, and `circle_axis_*` a circle edge of a solid. Each pattern is in
a file of its own, because the cost of some decoder tests grows with the square
of the size of a file.

Each axis sketch stores, in this order: a drawn line, construction line A, a
construction circle, a construction arc, a construction point, a second drawn
line, construction line B, and construction line C. No two lines are parallel.

Each pattern, revolution, groove and helix is checked against what FreeCAD
builds: the corners of the solid, or the stored `Base` and `Axis`. `AxisN` must
be construction line N from zero in stored order, pointing from its start to its
end, `EdgeN` must point along its stored line, and a circle edge must be the
axis of its circle. The script computes by arithmetic what each candidate would
give, and stops where the result does not single out the expected one.
"""

import math
import os
from pathlib import Path

import FreeCAD as App
import Part
import Sketcher

from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)


def begin(name, purpose):
    created = App.newDocument(name)
    metadata(created, purpose)
    return created


def finish(document, name):
    target = output / name
    target.unlink(missing_ok=True)
    document.saveAs(str(target))
    normalize_fcstd(target)
    App.closeDocument(document.Name)
    print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)


LINES = [
    ((12, 9), (17, 11), False),
    ((-9, -3), (6, 5), True),
    "circle",
    "arc",
    "point",
    ((14, -8), (13, -3), False),
    ((-2, -6), (3, 7), True),
    ((-8, 4), (9, -2), True),
]
PROFILE = [(30, 40), (35, 40), (35, 48), (30, 48)]
DRAWN = [line for line in LINES if isinstance(line, tuple) and not line[2]]
CONSTRUCTION = [line for line in LINES if isinstance(line, tuple) and line[2]]
BLOCK_LOW = (-10, -7, -12)
BLOCK_SIZE = (20, 15, 30)
TOLERANCE = 1.0e-6


def segment(start, end):
    return Part.LineSegment(App.Vector(*start, 0), App.Vector(*end, 0))


def axis_sketch(body, name, profile=False):
    sketch = body.newObject("Sketcher::SketchObject", name)
    for line in LINES:
        if line == "circle":
            circle = Part.Circle(App.Vector(2, 1, 0), App.Vector(0, 0, 1), 3)
            sketch.addGeometry(circle, True)
        elif line == "arc":
            circle = Part.Circle(App.Vector(-3, 2, 0), App.Vector(0, 0, 1), 2)
            sketch.addGeometry(Part.ArcOfCircle(circle, 0, 2), True)
        elif line == "point":
            sketch.addGeometry(Part.Point(App.Vector(4, -5, 0)), True)
        elif line[2] or not profile:
            sketch.addGeometry(segment(line[0], line[1]), line[2])
    if profile:
        for start, end in zip(PROFILE, PROFILE[1:] + PROFILE[:1]):
            sketch.addGeometry(segment(start, end), False)
    return sketch


def block(body, name):
    result = body.newObject("PartDesign::AdditiveBox", name)
    result.Length, result.Width, result.Height = BLOCK_SIZE
    result.Placement.Base = App.Vector(*BLOCK_LOW)
    return result


def pattern(body, kind, name, seed, reference):
    result = body.newObject(f"PartDesign::{kind}", name)
    result.Originals = [seed]
    if kind == "Mirrored":
        result.MirrorPlane = reference
        return result
    result.Occurrences = 2
    if kind == "PolarPattern":
        result.Axis = reference
        result.Angle = 20
    else:
        result.Direction = reference
        result.Length = 6
    return result


def require_valid(feature):
    if not feature.isValid() or feature.Shape.isNull():
        raise RuntimeError(f"{feature.Name}: {feature.getStatusString()}")


def add(a, b):
    return tuple(x + y for x, y in zip(a, b))


def sub(a, b):
    return tuple(x - y for x, y in zip(a, b))


def scale(a, factor):
    return tuple(x * factor for x in a)


def dot(a, b):
    return sum(x * y for x, y in zip(a, b))


def cross(a, b):
    return (
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    )


def unit(a):
    return scale(a, 1 / math.sqrt(dot(a, a)))


def rotated(point, origin, axis, degrees):
    arm = sub(point, origin)
    angle = math.radians(degrees)
    turned = add(
        add(scale(arm, math.cos(angle)), scale(cross(axis, arm), math.sin(angle))),
        scale(axis, dot(axis, arm) * (1 - math.cos(angle))),
    )
    return add(origin, turned)


def copied(kind, point, origin, axis):
    """The image of a block corner in the copy that `kind` adds."""
    if kind == "PolarPattern":
        return rotated(point, origin, axis, 20)
    if kind == "LinearPattern":
        return add(point, scale(axis, 6))
    normal = unit(cross(axis, (0, 0, 1)))
    return sub(point, scale(normal, 2 * dot(sub(point, origin), normal)))


def block_corners():
    return [
        tuple(low + size * side for low, size, side in zip(BLOCK_LOW, BLOCK_SIZE, sides))
        for sides in ((i & 1, i >> 1 & 1, i >> 2 & 1) for i in range(8))
    ]


def outside_block(point, offset=(0, 0, 0)):
    return any(
        value < low - TOLERANCE or value > low + size + TOLERANCE
        for value, low, size in zip(sub(point, offset), BLOCK_LOW, BLOCK_SIZE)
    )


def holds(feature, points):
    """Whether every point is a vertex of the solid of `feature`."""
    vertices = [tuple(vertex.Point) for vertex in feature.Shape.Vertexes]
    return bool(points) and all(
        any(math.dist(point, vertex) <= TOLERANCE for vertex in vertices)
        for point in points
    )


def pattern_holds(feature, kind, origin, axis):
    added = [copied(kind, corner, origin, axis) for corner in block_corners()]
    return holds(feature, [point for point in added if outside_block(point)])


def grid_holds(feature, first, second):
    """Whether the solid holds two copies of the block along each direction."""
    offsets = [
        add(scale(first, 6 * i), scale(second, 6 * j)) for i in (0, 1) for j in (0, 1)
    ]
    return holds(
        feature,
        [
            add(corner, offset)
            for offset in offsets
            for corner in block_corners()
            if all(
                outside_block(add(corner, offset), other)
                for other in offsets
                if other != offset
            )
        ],
    )


def revolution_holds(feature, origin, axis):
    corners = [(u, v, 0) for u, v in PROFILE]
    return holds(feature, [rotated(point, origin, axis, 45) for point in corners])


def require_reading(name, readings, expected):
    """Stop unless the solid agrees with the reading `expected` alone."""
    agreeing = [label for label, agrees in readings if agrees]
    if agreeing != [expected]:
        raise RuntimeError(
            f"{name}: the solid agrees with {agreeing}, expected {expected}"
        )
    print(f"{name}: {expected}", flush=True)


def sketch_line(line):
    origin = (*line[0], 0)
    return origin, unit(sub((*line[1], 0), origin))


def line_readings(candidates, sensed, agrees):
    """Each candidate line and sense, with whether the solid agrees with it."""
    for label, line in candidates:
        origin, axis = sketch_line(line)
        yield f"{label} forward", agrees(origin, axis)
        if sensed:
            yield f"{label} backward", agrees(origin, scale(axis, -1))


NAMED_LINES = [
    *((f"construction {n}", line) for n, line in enumerate(CONSTRUCTION)),
    *((f"drawn {n}", line) for n, line in enumerate(DRAWN)),
]


# Each kind of feature selects one of the three construction lines, so that the
# numbers 0, 1, and 2 all occur.
for kind, number, file in (
    ("PolarPattern", 1, "sketch_axis_polar"),
    ("LinearPattern", 2, "sketch_axis_linear"),
    ("Mirrored", 0, "sketch_axis_mirrored"),
):
    name = f"{kind}{number}"
    document = begin(name, "Pattern axis on a construction line of a sketch")
    body = document.addObject("PartDesign::Body", f"{name}Body")
    sketch = axis_sketch(body, f"{name}Sketch")
    seed = block(body, f"{name}Seed")
    result = pattern(body, kind, name, seed, (sketch, [f"Axis{number}"]))
    document.recompute()
    require_valid(result)
    readings = line_readings(
        NAMED_LINES,
        kind != "Mirrored",
        lambda origin, axis: pattern_holds(result, kind, origin, axis),
    )
    require_reading(name, list(readings), f"construction {number} forward")
    finish(document, f"{file}.FCStd")

# An edge of a sketch is the drawn line that it lies on. The first drawn line is
# the first edge of the sketch shape. A mirrored feature is not authored:
# FreeCAD 1.1 fails to recompute one whose plane is a sketch edge.
kind = "LinearPattern"
name = f"{kind}SketchEdge"
document = begin(name, "Pattern axis on a drawn line of a sketch")
body = document.addObject("PartDesign::Body", f"{name}Body")
sketch = axis_sketch(body, f"{name}Sketch")
seed = block(body, f"{name}Seed")
result = pattern(body, kind, name, seed, (sketch, ["Edge1"]))
document.recompute()
require_valid(result)
readings = line_readings(
    NAMED_LINES,
    True,
    lambda origin, axis: pattern_holds(result, kind, origin, axis),
)
require_reading(name, list(readings), "drawn 0 forward")

finish(document, "sketch_axis_edge.FCStd")

# The second direction of a linear pattern.
document = begin("LinearGrid", "Second pattern direction on a sketch line")
body = document.addObject("PartDesign::Body", "LinearGridBody")
sketch = axis_sketch(body, "LinearGridSketch")
seed = block(body, "LinearGridSeed")
result = pattern(body, "LinearPattern", "LinearGrid", seed, (sketch, ["Axis0"]))
result.Direction2 = (sketch, ["Axis2"])
result.Occurrences2 = 2
result.Length2 = 6
document.recompute()
require_valid(result)
first = sketch_line(CONSTRUCTION[0])[1]
readings = line_readings(
    NAMED_LINES, True, lambda _, second: grid_holds(result, first, second)
)
require_reading("LinearGrid", list(readings), "construction 2 forward")

finish(document, "sketch_axis_grid.FCStd")

# A stage of a MultiTransform.
document = begin("Multi", "Pattern stage on a sketch line")
body = document.addObject("PartDesign::Body", "MultiBody")
sketch = axis_sketch(body, "MultiSketch")
seed = block(body, "MultiSeed")
stage = body.newObject("PartDesign::LinearPattern", "MultiStage")
stage.Direction = (sketch, ["Axis1"])
stage.Occurrences = 2
stage.Length = 6
result = body.newObject("PartDesign::MultiTransform", "Multi")
result.Originals = [seed]
result.Transformations = [stage]
body.Tip = result
document.recompute()
require_valid(result)
readings = line_readings(
    NAMED_LINES,
    True,
    lambda origin, axis: pattern_holds(result, "LinearPattern", origin, axis),
)
require_reading("Multi", list(readings), "construction 1 forward")

finish(document, "sketch_axis_stage.FCStd")

document = begin("SketchAxisTurns", "Revolution, groove, and helix about sketch lines")

for kind, number in (("Revolution", 1), ("Groove", 2)):
    name = f"{kind}{number}"
    body = document.addObject("PartDesign::Body", f"{name}Body")
    if kind == "Groove":
        stock = body.newObject("PartDesign::AdditiveBox", f"{name}Stock")
        stock.Length = stock.Width = stock.Height = 240
        stock.Placement.Base = App.Vector(-120, -120, -120)
    sketch = axis_sketch(body, f"{name}Sketch", profile=True)
    result = body.newObject(f"PartDesign::{kind}", name)
    result.Profile = sketch
    result.ReferenceAxis = (sketch, [f"Axis{number}"])
    result.Angle = 45
    document.recompute()
    require_valid(result)
    readings = line_readings(
        NAMED_LINES,
        True,
        lambda origin, axis: revolution_holds(result, origin, axis),
    )
    require_reading(name, list(readings), f"construction {number} forward")

# A helix stores the axis that it resolves.
body = document.addObject("PartDesign::Body", "HelixBody")
sketch = axis_sketch(body, "HelixSketch", profile=True)
result = body.newObject("PartDesign::AdditiveHelix", "Helix")
result.Profile = sketch
result.ReferenceAxis = (sketch, ["Axis1"])
result.Pitch = 30
result.Height = 30
document.recompute()
require_valid(result)
stored_base, stored_axis = tuple(result.Base), unit(tuple(result.Axis))


def on_stored_axis(origin, axis):
    offset = cross(stored_axis, sub(origin, stored_base))
    return (
        math.dist(axis, stored_axis) <= TOLERANCE
        and math.hypot(*offset) <= TOLERANCE
    )


readings = line_readings(NAMED_LINES, True, on_stored_axis)
require_reading("Helix", list(readings), "construction 1 forward")

finish(document, "sketch_axis_turns.FCStd")

# One edge of each orientation that the block has, so that the sense of the
# stored line shows apart from the sense of the edge.
for kind, orientation, file in (
    ("LinearPattern", "Forward", "edge_axis_linear"),
    ("PolarPattern", "Reversed", "edge_axis_polar"),
):
    name = f"{kind}{orientation}Edge"
    document = begin(name, "Pattern axis on a straight edge")
    body = document.addObject("PartDesign::Body", f"{name}Body")
    seed = block(body, f"{name}Seed")
    document.recompute()
    number, edge = next(
        (number, edge)
        for number, edge in enumerate(seed.Shape.Edges, 1)
        if seed.Shape.getElement(f"Edge{number}").Orientation == orientation
    )
    result = pattern(body, kind, name, seed, (seed, [f"Edge{number}"]))
    document.recompute()
    require_valid(result)
    origin = tuple(edge.Curve.Location)
    along = tuple(edge.Curve.Direction)
    require_reading(
        name,
        [
            ("stored line forward", pattern_holds(result, kind, origin, along)),
            (
                "stored line backward",
                pattern_holds(result, kind, origin, scale(along, -1)),
            ),
        ],
        "stored line forward",
    )
    finish(document, f"{file}.FCStd")

# A circle edge of an earlier feature. The disk is tilted and off the origin, so
# that no frame axis lies on the axis of its circles. The seed stands on the disk
# in the same frame, so that all their edges are lines and circles.
for orientation in ("Forward", "Reversed"):
    name = f"Polar{orientation}Circle"
    document = begin(name, "Pattern axis on a circle edge")
    body = document.addObject("PartDesign::Body", f"{name}Body")
    disk = body.newObject("PartDesign::AdditiveCylinder", f"{name}Disk")
    disk.Radius, disk.Height = 12, 6
    disk.Placement = App.Placement(
        App.Vector(3, 2, 0), App.Rotation(App.Vector(1, 0, 0), 10)
    )
    seed = body.newObject("PartDesign::AdditiveBox", f"{name}Seed")
    seed.Length, seed.Width, seed.Height = 4, 4, 8
    seed.Placement = disk.Placement.multiply(
        App.Placement(App.Vector(5, -2, 3), App.Rotation())
    )
    document.recompute()
    number, edge = next(
        (number, edge)
        for number, edge in enumerate(disk.Shape.Edges, 1)
        if isinstance(edge.Curve, Part.Circle)
        and disk.Shape.getElement(f"Edge{number}").Orientation == orientation
    )
    result = pattern(body, "PolarPattern", name, seed, (disk, [f"Edge{number}"]))
    result.Angle = 90
    document.recompute()
    require_valid(result)
    center = tuple(edge.Curve.Center)
    normal = tuple(edge.Curve.Axis)
    disk_base = tuple(disk.Placement.Base)
    disk_axis = tuple(disk.Placement.Rotation.multVec(App.Vector(0, 0, 1)))

    def outside_disk(point):
        arm = sub(point, disk_base)
        height = dot(arm, disk_axis)
        radius = math.hypot(*sub(arm, scale(disk_axis, height)))
        return height < -TOLERANCE or height > 6 + TOLERANCE or radius > 12 + TOLERANCE

    corners = [
        tuple(seed.Placement.multVec(App.Vector(x, y, z)))
        for x in (0, 4)
        for y in (0, 4)
        for z in (0, 8)
    ]
    readings = []
    for label, sense in (("circle axis forward", 1), ("circle axis backward", -1)):
        added = [
            rotated(corner, center, scale(normal, sense), 90) for corner in corners
        ]
        shown = [p for p in added if outside_disk(p)]
        readings.append((label, holds(result, shown)))
    require_reading(name, readings, "circle axis forward")
    finish(document, f"circle_axis_{orientation.lower()}.FCStd")
