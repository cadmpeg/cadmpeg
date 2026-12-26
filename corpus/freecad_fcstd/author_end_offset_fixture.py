# SPDX-License-Identifier: CC0-1.0
"""Author pads and pockets that end at an offset from a plane."""

import os
from pathlib import Path
import sys

import FreeCAD as App
import Part

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "end_offset.FCStd"
target.unlink(missing_ok=True)

document = App.newDocument("EndOffset")
metadata(document, "Pads and pockets that end at an offset from a plane")
X_AXIS = App.Vector(1, 0, 0)


def square(body, name, left, height):
    """A sketch of a 10 mm square whose left side is at `left`."""
    sketch = body.newObject("Sketcher::SketchObject", name)
    sketch.Placement = App.Placement(App.Vector(left, 0, height), App.Rotation())
    corners = [App.Vector(x, y, 0) for x, y in ((0, 0), (10, 0), (10, 10), (0, 10))]
    for index, corner in enumerate(corners):
        sketch.addGeometry(Part.LineSegment(corner, corners[(index + 1) % 4]), False)
    return sketch


def case(slot, name, kind, plane, offset, ends, start=0, block=0, reverse=False, first=0):
    """One Body in the 20 mm wide column `slot`, whose last feature ends at `plane`.

    `plane` is the height and the turn about X of a datum plane, or `None` for the
    XY plane of the origin. `ends` is the lowest and highest Z of the feature. With a
    length `first`, the first side has that length and the second side ends at `plane`.
    """
    body = document.addObject("PartDesign::Body", name + "Body")
    left = 20 * slot
    if block:
        solid = body.newObject("PartDesign::Pad", name + "Block")
        solid.Profile = square(body, name + "BlockSketch", left, 0)
        solid.Length = block
        document.recompute()
    if plane is None:
        end = next(item for item in body.Origin.OriginFeatures if item.Role == "XY_Plane")
    else:
        height, turn = plane
        end = body.newObject("PartDesign::Plane", name + "Plane")
        end.Placement = App.Placement(App.Vector(left, 0, height), App.Rotation(X_AXIS, turn))
    feature = body.newObject("PartDesign::" + kind, name)
    feature.Profile = square(body, name + "Sketch", left, start)
    if first:
        feature.SideType = "Two sides"
        feature.Length = first
        feature.Type2 = "UpToFace"
        feature.UpToFace2 = (end, [""])
        feature.Offset2 = offset
    else:
        feature.Type = "UpToFace"
        feature.UpToFace = (end, [""])
        feature.Offset = offset
    feature.Reversed = reverse
    document.recompute()
    bounds = feature.Shape.BoundBox
    if not feature.isValid() or not feature.Shape.isValid():
        raise RuntimeError(f"{name} is invalid")
    if max(abs(bounds.ZMin - ends[0]), abs(bounds.ZMax - ends[1])) > 1e-6:
        raise RuntimeError(f"{name} ends at {bounds.ZMin} and {bounds.ZMax}")


case(0, "Along", "Pad", (20, 0), 3, (0, 23))
case(1, "Against", "Pad", (20, 180), 3, (0, 23))
case(2, "Shortened", "Pad", (20, 0), -3, (0, 17))
case(3, "Downward", "Pad", (-20, 0), 3, (-23, 0), reverse=True)
case(4, "Pocket", "Pocket", (10, 0), 3, (0, 7), start=30, block=30)
case(5, "ToOrigin", "Pad", None, 3, (-3, 15), start=15, reverse=True)
case(6, "Tilted", "Pad", (20, 45), 3, (0, 33))
case(7, "Second", "Pad", (-20, 0), 3, (-23, 5), first=5)

document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
