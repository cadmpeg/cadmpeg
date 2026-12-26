# SPDX-License-Identifier: CC0-1.0
"""Author planes normal to edges of each curve class, away from the middle of the edge."""

import os
from pathlib import Path
import sys

import FreeCAD as App
import Part

sys.path.insert(0, str(Path(__file__).resolve().parent))
from author_fixtures import metadata, normalize_fcstd


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
target = output / "normal_planes.FCStd"
target.unlink(missing_ok=True)

V = App.Vector
FRACTION = 0.3
document = App.newDocument("NormalPlanes")
metadata(document, "Planes normal to an edge at 0.3 of its parameter range")
document.License = "CC0-1.0"
document.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"


def plane(name, owner, sub, fraction=FRACTION, turned=False):
    """A plane normal to the edge, compared with the curve at the fraction."""
    item = document.addObject("PartDesign::Plane", name)
    item.AttachmentSupport = [(owner, sub)]
    item.MapMode = "NormalToEdge"
    item.MapPathParameter = fraction
    item.MapReversed = turned
    document.recompute()
    edge = owner.getSubObject(sub)
    first, last = edge.ParameterRange
    parameter = first + (last - first) * fraction
    normal = item.Placement.Rotation.multVec(V(0, 0, 1))
    along = edge.tangentAt(parameter).dot(normal)
    if (edge.valueAt(parameter) - item.Placement.Base).Length > 1e-7:
        raise RuntimeError(f"{name} is not at its fraction of the parameter range")
    if abs(along - (1 if turned else -1)) > 1e-9:
        raise RuntimeError(f"{name} has the cosine {along} with its edge")
    return edge


ellipse = Part.Ellipse(V(0, 0, 0), 10, 4)
parabola = Part.Parabola()
parabola.Focal = 2
spline = Part.BSplineCurve()
spline.interpolate([V(0, 0, 0), V(1, 5, 0), V(12, 3, 4), V(30, 0, 0)])
curves = {
    "Arc": Part.Arc(Part.Circle(V(0, 0, 0), V(0, 0, 1), 5), 0.2, 1.7),
    "Ellipse": Part.ArcOfEllipse(ellipse, 0.3, 2.0),
    "Parabola": Part.ArcOfParabola(parabola, -1.0, 6.0),
    "Hyperbola": Part.ArcOfHyperbola(Part.Hyperbola(V(0, 0, 0), 5, 3), -0.5, 1.5),
    "Spline": spline,
}
for slot, (name, curve) in enumerate(curves.items()):
    item = document.addObject("Part::Feature", name)
    item.Shape = curve.toShape()
    item.Placement = App.Placement(V(0, 50 * slot, 5), App.Rotation(V(1, 2, 3), 35))
    document.recompute()
    plane(f"{name}Plane", item, "Edge1")
    plane(f"{name}PlaneTurned", item, "Edge1", 0.6, True)

box = document.addObject("Part::Box", "Box")
box.Placement.Base = V(0, -50, 0)
document.recompute()
directions = {
    name: plane(f"{name}Plane", box, sub).Orientation
    for name, sub in (("Along", "Edge1"), ("Against", "Edge3"))
}
if directions != {"Along": "Forward", "Against": "Reversed"}:
    raise RuntimeError(f"the edges of the box are {directions}")

document.saveAs(str(target))
normalize_fcstd(target)
App.closeDocument(document.Name)
print(f"Authored {target.name} with FreeCAD {App.Version()}", flush=True)
