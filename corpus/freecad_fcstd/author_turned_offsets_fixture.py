# SPDX-License-Identifier: CC0-1.0
"""Author datum planes whose offset angle an expression binds, and a bound helix setting."""

import math
import os
from pathlib import Path
import sys
import zipfile

import FreeCAD as App

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "turned_offsets.FCStd"
target.unlink(missing_ok=True)

V = App.Vector
document = App.newDocument("TurnedOffsets")
metadata(document, "Offset angles that expressions bind")
document.License = "CC0-1.0"
document.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"

box = document.addObject("Part::Box", "Box")
document.recompute()
for axis_name, axis in (
    ("AlongZ", V(0, 0, 1)),
    ("AgainstZ", V(0, 0, -1)),
    ("AgainstX", V(-1, 0, 0)),
    ("Tilted", V(1, 2, 3)),
):
    for angle_name, angle in (("30", 30), ("Minus30", -30), ("200", 200)):
        name = axis_name + angle_name
        plane = document.addObject("PartDesign::Plane", name)
        plane.AttachmentSupport = [(box, "Face6")]
        plane.MapMode = "FlatFace"
        plane.AttachmentOffset = App.Placement(V(1, 2, 3), App.Rotation(axis, 10))
        plane.setExpression("AttachmentOffset.Rotation.Angle", f"{angle} deg")
        document.recompute()
        offset = plane.AttachmentOffset.Rotation
        if not offset.isSame(App.Rotation(axis, angle), 1e-12):
            raise RuntimeError(f"{name} has the offset {offset}")
        if (offset.RawAxis - axis).Length > 0 or abs(offset.Angle - math.radians(angle)) > 1e-12:
            raise RuntimeError(f"{name} keeps the axis {offset.RawAxis} and the angle {offset.Angle}")

helix = document.addObject("Part::Helix", "Helix")
helix.setExpression("SegmentLength", "1 / 2")
document.recompute()
if helix.SegmentLength != 0.5 or not helix.isValid():
    raise RuntimeError(f"the helix has the segment length {helix.SegmentLength}")

document.saveAs(str(target))
normalize_fcstd(target)
with zipfile.ZipFile(target) as archive:
    if b'type="Part::Helix"' not in archive.read("Document.xml"):
        raise RuntimeError("the file does not name the type of the helix")
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
