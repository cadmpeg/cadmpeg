# SPDX-License-Identifier: CC0-1.0
"""Author the CC0 assembly fixture with a gear, a belt, a rack, and a screw joint.

One leader on a hinge drives a gear and a pulley on hinges and a rack and a nut
on slides. The hinge of the gear points down, and the rack and the nut are the
first parts of their couplings.
"""

import os
import sys
from pathlib import Path

import FreeCAD as App
import Part

sys.path.append(App.getHomePath() + "Mod/Assembly")
import Assembly  # noqa: E402, F401 - registers Assembly document object types
import JointObject  # noqa: E402

from author_fixtures import metadata, save  # noqa: E402


UP = App.Rotation()
DOWN = App.Rotation(App.Vector(1, 0, 0), 180)
ALONG = App.Rotation(App.Vector(0, 1, 0), 90)

document = App.newDocument("Couplings")
metadata(document, "Joints that couple the motion of two other joints")
assembly = document.addObject("Assembly::AssemblyObject", "Assembly")
joints = assembly.newObject("Assembly::JointGroup", "Joints")


def part(name, shape, x, y, z):
    made = assembly.newObject("Part::Feature", name)
    made.Shape = shape
    made.Placement.Base = App.Vector(x, y, z)
    return made


def wheel():
    return Part.makeCylinder(10, 10)


def block():
    return Part.makeBox(20, 20, 20, App.Vector(-10, -10, 0))


def joint(kind, name, first, second, turned, *distances):
    """Joins two parts, each at its own place, with the axes ``turned``."""
    made = joints.newObject("App::FeaturePython", name)
    JointObject.Joint(made, JointObject.JointTypes.index(kind))
    made.Detach1 = made.Detach2 = True
    at = second.Placement.Base
    for number, member, rotation in zip((1, 2), (first, second), turned):
        origin = at if member is plate else member.Placement.Base
        setattr(made, f"Reference{number}", [member, ["Face1", "Face1"]])
        setattr(
            made,
            f"Placement{number}",
            member.Placement.inverse() * App.Placement(origin, rotation),
        )
    for name, value in zip(("Distance", "Distance2"), distances):
        setattr(made, name, value)


plate = part("Plate", Part.makeBox(200, 200, 10, App.Vector(-100, -100, 0)), 0, 0, -20)
leader = part("Leader", wheel(), 0, 0, 0)
gear = part("Gear", wheel(), 60, 0, 0)
pulley = part("Pulley", wheel(), -60, 0, 0)
rack = part("Rack", block(), 0, 60, 0)
nut = part("Nut", block(), 0, 160, 0)

JointObject.GroundedJoint(joints.newObject("App::FeaturePython", "Ground"), plate)
joint("Revolute", "LeaderHinge", plate, leader, (UP, UP))
joint("Revolute", "GearHinge", plate, gear, (DOWN, DOWN))
joint("Revolute", "PulleyHinge", plate, pulley, (UP, UP))
joint("Slider", "RackSlide", plate, rack, (ALONG, ALONG))
joint("Slider", "NutSlide", plate, nut, (UP, UP))
joint("Gears", "Gears", leader, gear, (UP, UP), 10, 20)
joint("Belt", "Belt", leader, pulley, (UP, UP), 10, 20)
joint("RackPinion", "RackPinion", rack, leader, (ALONG, UP), 10)
joint("Screw", "Screw", nut, leader, (UP, UP), 200)

document.recompute()
assert assembly.solve() == 0
save(document, "couplings.FCStd")
App.closeDocument(document.Name)
