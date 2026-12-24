# SPDX-License-Identifier: CC0-1.0
"""Author the CC0 fixture of Draft texts that PartDesign steps take as profiles.

Run it in a FreeCAD 1.1 console program with an output directory that the
program may write:

    CADMPEG_FCSTD_OUTPUT=DIR freecadcmd author_text_profile_fixture.py

It saves ``text_profile.FCStd``: three Bodies, each with one ShapeString of the
DejaVu Sans font and one step over it. The first pads a placed text of two
characters along the text's normal. The others revolve a text about its V axis
and about its H axis. The script stops when a step has no valid solid.
"""

import os
from pathlib import Path

import Draft
import FreeCAD as App

OUTPUT = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
FONT = os.environ.get("CADMPEG_FCSTD_FONT", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
V = App.Vector


def preferences():
    group = App.ParamGet("User parameter:BaseApp/Preferences/Document")
    group.SetString("prefAuthor", "")
    group.SetString("prefCompany", "")
    group.SetBool("prefSetAuthorOnSave", False)
    group.SetBool("SaveThumbnail", False)


def body_text(document, name, string, placement):
    body = document.addObject("PartDesign::Body", name)
    text = Draft.make_shapestring(string, FONT, 8)
    text.Placement = placement
    body.addObject(text)
    document.recompute()
    return body, text


def step(document, body, kind, name, text, axis):
    feature = document.addObject("PartDesign::" + kind, name)
    body.addObject(feature)
    feature.Profile = (text, [])
    feature.ReferenceAxis = (text, [axis])
    return feature


def main():
    preferences()
    OUTPUT.mkdir(parents=True, exist_ok=True)
    document = App.newDocument("TextProfile")
    tilted = App.Placement(V(10, 20, 5), App.Rotation(V(1, 0, 0), 90))
    body, text = body_text(document, "PadBody", "Oi", tilted)
    pad = step(document, body, "Pad", "Pad", text, "N_Axis")
    pad.Length = 2
    for name, x, axis in (("AboutV", 40, "V_Axis"), ("AboutH", 80, "H_Axis")):
        body, text = body_text(document, name + "Body", "I", App.Placement(V(x, 0, 0), App.Rotation()))
        turn = step(document, body, "Revolution", name, text, axis)
        turn.Angle = 180
    document.recompute()
    for name in ("Pad", "AboutV", "AboutH"):
        shape = document.getObject(name).Shape
        if shape.isNull() or not shape.isValid() or not shape.Solids or shape.Volume <= 0:
            raise RuntimeError(name + " has no valid solid")
        print(name, len(shape.Solids), shape.Volume, shape.BoundBox)
    document.CreatedBy = ""
    document.LastModifiedBy = ""
    document.Company = ""
    target = OUTPUT / "text_profile.FCStd"
    document.saveAs(str(target))
    print("saved", target)


main()
