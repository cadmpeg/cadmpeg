# SPDX-License-Identifier: CC0-1.0
"""Author partial revolutions and grooves of a rectangle in the XZ plane."""

import os
from pathlib import Path

import FreeCAD as App
import Part
import Sketcher


output = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
output.mkdir(parents=True, exist_ok=True)
V = App.Vector


def document(name):
    doc = App.newDocument(name)
    doc.CreatedBy = ""
    doc.LastModifiedBy = ""
    doc.License = "CC0-1.0"
    doc.LicenseURL = "https://creativecommons.org/publicdomain/zero/1.0/"
    return doc


def rectangle(sketch):
    corners = [V(10, 5, 0), V(20, 5, 0), V(20, 10, 0), V(10, 10, 0)]
    for index in range(4):
        sketch.addGeometry(Part.LineSegment(corners[index], corners[(index + 1) % 4]), False)
    for index in range(4):
        sketch.addConstraint(Sketcher.Constraint("Coincident", index, 2, (index + 1) % 4, 1))


def save(doc):
    doc.recompute()
    doc.saveAs(str(output / (doc.Name + ".FCStd")))
    App.closeDocument(doc.Name)


def part_design(name, kind, reversed_axis):
    doc = document(name)
    body = doc.addObject("PartDesign::Body", "Body")
    if kind == "Groove":
        disc = body.newObject("Sketcher::SketchObject", "Disc")
        disc.AttachmentSupport = [(doc.getObject("XY_Plane"), "")]
        disc.MapMode = "FlatFace"
        disc.addGeometry(Part.Circle(V(0, 0, 0), V(0, 0, 1), 30), False)
        pad = body.newObject("PartDesign::Pad", "Pad")
        pad.Profile = disc
        pad.Length = 15
        doc.recompute()
    profile = body.newObject("Sketcher::SketchObject", "Profile")
    profile.AttachmentSupport = [(doc.getObject("XZ_Plane"), "")]
    profile.MapMode = "FlatFace"
    rectangle(profile)
    doc.recompute()
    feature = body.newObject("PartDesign::" + kind, kind)
    feature.Profile = profile
    feature.ReferenceAxis = (profile, ["V_Axis"])
    feature.Reversed = reversed_axis
    feature.Angle = 90
    feature.Type = "TwoAngles"
    feature.Angle2 = 45
    save(doc)


part_design("GrooveFwdtwo", "Groove", False)
part_design("GrooveRevtwo", "Groove", True)
part_design("RevolutionRevtwo", "Revolution", True)

doc = document("PartRev")
profile = doc.addObject("Sketcher::SketchObject", "Profile")
profile.Placement = App.Placement(V(0, 0, 0), App.Rotation(V(1, 0, 0), 90))
rectangle(profile)
doc.recompute()
feature = doc.addObject("Part::Revolution", "Revolve")
feature.Source = profile
feature.Axis = V(0, 0, 1)
feature.Base = V(0, 0, 0)
feature.Angle = 90
feature.Solid = True
save(doc)
