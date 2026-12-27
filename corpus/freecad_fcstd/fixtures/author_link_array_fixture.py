# SPDX-License-Identifier: CC0-1.0
"""Author nested App::Link arrays and numbered subelement links.

Run with CADMPEG_FCSTD_OUTPUT set to an output folder. Register the saved
document in corpus/manifest.toml after review.
"""

import os
from pathlib import Path
import sys

import FreeCAD as App
import Part

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from author_fixtures import metadata, normalize_fcstd

output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "link_arrays.FCStd"
document = App.newDocument("LinkArrays")
metadata(document, "Nested link arrays and links to one face and one solid")
document.License = "CC0-1.0"
document.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"


def placement(x=0, y=0, z=0):
    return App.Placement(App.Vector(x, y, z), App.Rotation())


def link(name, source, frame, follows=True):
    item = document.addObject("App::Link", name)
    item.LinkedObject = source
    item.LinkTransform = follows
    item.LinkPlacement = frame
    return item


source = document.addObject("Part::Feature", "Prototype")
source.Shape = Part.makeBox(1, 1, 1)
source.Placement = placement(5)
frames = [placement(1, 2), placement(3, 4), placement(7, 6)]
for expanded, suffix in [(False, "Lists"), (True, "Objects")]:
    array = link("Array" + suffix, source, placement(10))
    array.ShowElement = expanded
    array.ElementCount = 3
    document.recompute()
    array.Scale = 2
    if expanded:
        if len(array.ElementList) != 3:
            raise RuntimeError("expanded array did not create three elements")
        for index, element in enumerate(array.ElementList):
            element.Placement = frames[index]
            element.Scale = index + 1
    else:
        array.PlacementList = frames
        array.ScaleList = [(1, 1, 1), (2, 2, 2), (3, 3, 3)]
    if array.setElementVisible("1", False) != 1:
        raise RuntimeError("the second element was not hidden")
    follows = link("Follows" + suffix, array, placement(y=20))
    link("Overrides" + suffix, array, placement(y=20), False)
    link("Third" + suffix, follows, placement(z=30))

compound = document.addObject("Part::Feature", "TwoSolids")
compound.Shape = Part.makeCompound([
    Part.makeBox(2, 3, 4),
    Part.makeBox(2, 3, 4, App.Vector(10, 0, 0)),
])
compound.Placement = placement(5)
for selector in ["Face1", "Solid2"]:
    selected = link("Select" + selector, (compound, [selector]), placement(10))
    middle = link("Middle" + selector, selected, placement(y=20))
    link("Third" + selector, middle, placement(z=30))

for prototype in [source, compound]:
    if prototype.ViewObject is not None:
        prototype.ViewObject.Visibility = False
document.recompute()
document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
