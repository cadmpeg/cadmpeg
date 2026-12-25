# SPDX-License-Identifier: CC0-1.0
"""Author steps that take a filled Draft object or a text as their profile."""

import math
import os
from pathlib import Path
import sys

import Draft
import FreeCAD as App

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


FONT = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "draft_profiles.FCStd"
target.unlink(missing_ok=True)

V = App.Vector
document = App.newDocument("DraftProfiles")
metadata(document, "Steps on filled Draft objects")
document.License = "CC0-1.0"
document.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"


def solid(item, volume, name):
    """Compare the volume of the step with the one its profile gives."""
    item.Label = name
    document.recompute()
    shape = item.Shape
    if not item.isValid() or len(shape.Solids) != 1:
        raise RuntimeError(f"{name} is not one solid")
    if volume is not None and abs(shape.Volume - volume) > 1e-6 * volume:
        raise RuntimeError(f"{name} has the volume {shape.Volume}, not {volume}")


def extruded(item, name, slot, volume, depth=4):
    item.MakeFace = True
    item.Placement = App.Placement(V(40 * slot, 5, 3), App.Rotation(V(1, 2, 3), 35))
    document.recompute()
    step = document.addObject("Part::Extrusion", name)
    step.Base = item
    step.DirMode = "Normal"
    step.LengthFwd = depth
    step.Solid = True
    solid(step, volume, name)


extruded(Draft.make_rectangle(12, 7), "OnRectangle", 0, 4 * 12 * 7)
extruded(Draft.make_circle(5), "OnCircle", 1, 4 * math.pi * 25)
rounded = Draft.make_rectangle(12, 7)
rounded.FilletRadius = 2
extruded(rounded, "OnRounded", 2, 4 * (12 * 7 - (4 - math.pi) * 4))
clockwise = Draft.make_wire([V(0, 0, 0), V(0, 7, 0), V(12, 7, 0), V(12, 0, 0)], closed=True)
clockwise.FilletRadius = 2
extruded(clockwise, "OnClockwise", 3, 4 * (12 * 7 - (4 - math.pi) * 4))
extruded(Draft.make_shapestring("I", FONT, 8), "OnText", 4, None)
extruded(Draft.make_bspline([V(0, 0, 0), V(9, 0, 0), V(9, 6, 0), V(0, 6, 0)], closed=True), "OnSpline", 5, None)

turned = Draft.make_rectangle(3, 7)
turned.MakeFace = True
turned.Placement.Base = V(0, 80, 0)
document.recompute()
step = document.addObject("Part::Revolution", "Turned")
step.Source = turned
step.Base = V(-2, 80, 0)
step.Axis = V(0, 1, 0)
step.Angle = 180
step.Solid = True
solid(step, math.pi / 2 * (25 - 4) * 7, "Turned")

body = document.addObject("PartDesign::Body", "Body")
hexagon = Draft.make_polygon(6, 5)
hexagon.MakeFace = True
body.addObject(hexagon)
document.recompute()
pad = document.addObject("PartDesign::Pad", "Pad")
body.addObject(pad)
pad.Profile = (hexagon, [])
pad.Length = 3
solid(pad, 3 * 1.5 * math.sqrt(3) * 25, "Pad")

document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
