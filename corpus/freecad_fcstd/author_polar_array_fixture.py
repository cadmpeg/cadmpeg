# SPDX-License-Identifier: CC0-1.0
"""Author polar Draft arrays of a full turn and of part of a turn."""

import math
import os
from pathlib import Path
import sys

import Draft
import FreeCAD as App

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "polar_arrays.FCStd"
target.unlink(missing_ok=True)

document = App.newDocument("PolarArrays")
metadata(document, "Polar Draft arrays of a full turn and of part of a turn")


def case(slot, name, count, angle, turns, linked):
    """An array of `count` boxes about the Z axis at height 10 * `slot`.

    `turns` is the angle of each copy from the first, in degrees.
    """
    box = document.addObject("Part::Box", name + "Box")
    box.Length = box.Width = box.Height = 2
    box.Placement.Base = App.Vector(20, -1, 10 * slot)
    document.recompute()
    array = Draft.make_polar_array(
        box, number=count, angle=angle, center=App.Vector(0, 0, 0), use_link=linked
    )
    array.Label = name
    document.recompute()
    if not array.isValid():
        raise RuntimeError(f"{name} is invalid")
    centers = [solid.CenterOfMass for solid in array.Shape.Solids]
    built = [math.degrees(math.atan2(center.y, center.x)) for center in centers]
    if len(built) != count or any(
        abs((one - other + 180) % 360 - 180) > 1e-6 for one, other in zip(built, turns)
    ):
        raise RuntimeError(f"{name} has its copies at {built}")


case(0, "FullTurn", 4, 360, (0, 90, 180, 270), False)
case(1, "FullTurnLinks", 3, 360, (0, 120, 240), True)
case(2, "FullTurnBack", 4, -360, (0, -120, -240, -360), False)
case(3, "HalfTurn", 4, 180, (0, 60, 120, 180), False)

document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
