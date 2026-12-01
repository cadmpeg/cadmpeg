# SPDX-License-Identifier: CC0-1.0
"""Author the CC0 CAM job fixtures from blank native documents.

Run it in the console program of each producer, with the CAM workbench's
module directory on the Python path and an output directory that the program
may write:

    CADMPEG_FCSTD_OUTPUT=DIR freecadcmd author_cam_fixture.py

It saves ``cam-VERSION.FCStd``, one milling job over two placed models;
``cam-stock-VERSION.FCStd``, one job of each other stock and job type; and
``cam-loose-VERSION.FCStd``, a tool controller whose tool is deleted and work
offsets whose activity a spreadsheet cell drives. A 1.0 producer stores the
path of a tool's shape file, so run it from a directory that names nobody.
"""

import importlib
import os
from pathlib import Path

import Draft
import FreeCAD as App
import matplotlib

OUTPUT = Path(os.environ["CADMPEG_FCSTD_OUTPUT"]).resolve()
VERSION = ".".join(App.Version()[:3])
NEW_TOOLS = int(App.Version()[0]) > 1 or int(App.Version()[1]) >= 1
V = App.Vector

import Path.Main.Job as PathJob
import Path.Main.Stock as PathStock
import Path.Tool.Controller as PathController
import PathScripts.PathUtils as PathUtils


def preferences():
    group = App.ParamGet("User parameter:BaseApp/Preferences/Document")
    group.SetString("prefAuthor", "")
    group.SetString("prefCompany", "")
    group.SetBool("prefSetAuthorOnSave", False)
    group.SetBool("SaveThumbnail", False)


    # The console program opens no dialog to choose among controllers.
    PathUtils.findToolController = lambda obj, proxy, name=None: (
        PathUtils.findParentJob(obj).Tools.Group[0]
    )
    # Each drilling names its own holes.
    importlib.import_module("Path.Op.CircularHoleBase").ObjectOp.findAllHoles = lambda *_: None
    if NEW_TOOLS:
        import Path.Tool.camassets as assets

        assets.user_asset_store.set_dir(OUTPUT / "assets")
        assets.ensure_toolbitshape_assets_present(assets.cam_assets)


def placed(x, y, z, degrees=0):
    return App.Placement(V(x, y, z), App.Rotation(V(0, 0, 1), degrees))


def tool(shape):
    if NEW_TOOLS:
        from Path.Tool.toolbit import ToolBit

        made = ToolBit.from_dict({"shape": shape + ".fcstd", "parameter": {"Flutes": 2}})
        return made.attach_to_doc(App.ActiveDocument)
    import Path.Tool.Bit as PathBit

    return PathBit.Factory.Create("ToolBit", shape + ".fcstd")


def controller(job, number, shape):
    bit = tool(shape)
    made = PathController.Create("TC " + shape, bit, number)
    job.Proxy.addToolController(made)
    made.HorizFeed = "900 mm/min"
    made.VertFeed = "300 mm/min"
    made.SpindleSpeed = 5000 + number
    return made


def operation(job, module, name, control, **values):
    made = importlib.import_module("Path.Op." + module).Create(name, parentJob=job)
    if control is not None and hasattr(made, "ToolController"):
        made.ToolController = control
    for key, value in values.items():
        setattr(made, key, value)
    return made


def typed(made, **values):
    for key, value in values.items():
        made.setExpression(key, None)
        setattr(made, key, value)


def dressup(job, module, class_name, name, base, setup=True):
    proxy = getattr(importlib.import_module(module), class_name)
    made = App.ActiveDocument.addObject("Path::FeaturePython", name)
    count = proxy.__init__.__code__.co_argcount
    stated = proxy(made, *(base, job)[: count - 2])
    if made.Proxy is None:
        made.Proxy = stated
    if made.Base is None:
        made.Base = base
    job.Proxy.addOperation(made, base)
    if setup:
        made.Proxy.setup(made)
    return made


def plain(job, module, class_name, name):
    made = App.ActiveDocument.addObject("Path::FeaturePython", name)
    getattr(importlib.import_module(module), class_name)(made)
    job.Proxy.addOperation(made)
    return made


def face(clone, kind, accept):
    for index, item in enumerate(clone.Shape.Faces):
        if type(item.Surface).__name__ == kind and accept(item):
            return "Face%d" % (index + 1)
    raise RuntimeError("no such face on " + clone.Name)


def top_face(clone):
    top = clone.Shape.BoundBox.ZMax
    return face(clone, "Plane", lambda item: abs(item.BoundBox.ZMin - top) < 1e-6)


def floor_face(clone, z):
    return face(
        clone,
        "Plane",
        lambda item: abs(item.BoundBox.ZMin - z) < 1e-6 and item.BoundBox.ZLength < 1e-6,
    )


def top_edges(clone):
    top = clone.Shape.BoundBox.ZMax
    return [
        "Edge%d" % (index + 1)
        for index, item in enumerate(clone.Shape.Edges)
        if type(item.Curve).__name__ == "Line" and abs(item.BoundBox.ZMin - top) < 1e-6
    ]


def holes(clone):
    return [
        "Face%d" % (index + 1)
        for index, item in enumerate(clone.Shape.Faces)
        if type(item.Surface).__name__ == "Cylinder"
    ]


def save(document, name, touched=()):
    document.recompute()
    for item in touched:
        item.touch()
    document.CreatedBy = ""
    document.LastModifiedBy = ""
    document.Company = ""
    target = OUTPUT / (name + "-" + VERSION + ".FCStd")
    target.unlink(missing_ok=True)
    document.saveAs(str(target))
    App.closeDocument(document.Name)
    print("Authored", target.name, flush=True)


def author_mill():
    document = App.newDocument("CamMill")
    sheet = document.addObject("Spreadsheet::Sheet", "Sheet")
    for row, (alias, value) in enumerate(
        [
            ("depth", "=1.5 mm"),
            ("feed", "=20 mm/s"),
            ("rate", "=4200"),
            ("slot", "=7"),
            ("run", "=1"),
            ("margin", "=2.5 mm"),
            ("bit", "=4 mm"),
            ("shift", "=100 mm"),
            ("mode", "Conventional"),
        ],
        1,
    ):
        sheet.set("A%d" % row, value)
        sheet.setAlias("A%d" % row, alias)

    body = document.addObject("PartDesign::Body", "Body")
    block = document.addObject("PartDesign::AdditiveBox", "Block")
    body.addObject(block)
    block.Length, block.Width, block.Height = 40, 30, 20
    recess = document.addObject("PartDesign::SubtractiveBox", "Recess")
    body.addObject(recess)
    recess.Length, recess.Width, recess.Height = 20, 16, 8
    recess.Placement = placed(10, 7, 12)
    body.Placement = placed(10, 0, 0, 90)

    plate = document.addObject("Part::Box", "Plate")
    plate.Length, plate.Width, plate.Height = 60, 30, 10
    drill_one = document.addObject("Part::Cylinder", "BoreA")
    drill_one.Radius, drill_one.Height, drill_one.Placement = 3, 20, placed(15, 15, -5)
    drill_two = document.addObject("Part::Cylinder", "BoreB")
    drill_two.Radius, drill_two.Height, drill_two.Placement = 3, 20, placed(45, 15, -5)
    bores = document.addObject("Part::MultiFuse", "Bores")
    bores.Shapes = [drill_one, drill_two]
    cut = document.addObject("Part::Cut", "Cut")
    cut.Base, cut.Tool = plate, bores
    document.recompute()

    job = PathJob.Create("Job", [body, cut], None)
    document.recompute()
    job.Fixtures = ["G54", "G55"]
    job.JobType = "2.5D"
    job.OrderOutputBy = "Tool"
    job.PostProcessor = "linuxcnc"
    job.PostProcessorOutputFile = "%D/%d.ngc"
    body_clone, cut_clone = job.Model.Group
    cut_clone.Placement = placed(100, 5, 0)
    cut_clone.setExpression("Placement.Base.x", "Sheet.shift")
    document.recompute()

    stock = job.Stock
    stock.ExtXneg, stock.ExtXpos = -0.5, 2
    stock.ExtYneg, stock.ExtYpos = 1, 1
    stock.ExtZneg, stock.ExtZpos = 0, 1
    stock.setExpression("ExtXpos", "Sheet.margin")

    mill = job.Tools.Group[0]
    mill.Label = "TC flat"
    mill.HorizFeed = "1200 mm/min"
    mill.VertFeed = "240 mm/min"
    mill.SpindleSpeed = 8000
    mill.SpindleDir = "Forward"
    bound = controller(job, 2, "endmill")
    bound.setExpression("HorizFeed", "Sheet.feed")
    bound.setExpression("SpindleSpeed", "Sheet.rate")
    bound.setExpression("ToolNumber", "Sheet.slot")
    bound.Tool.setExpression("Diameter", "Sheet.bit")
    twist = controller(job, 3, "drill")
    twist.SpindleDir = "Reverse"
    ball = controller(job, 4, "ballend")
    angled = controller(job, 5, "v-bit")
    if NEW_TOOLS:
        angled.Tool.SpindleDirection = "Reverse"
    document.recompute()

    sheet_of_job = job.SetupSheet
    sheet_of_job.ClearanceHeightOffset = 6
    top = top_face(body_clone)
    floor = floor_face(body_clone, 12)
    bored = holes(cut_clone)

    profile = operation(job, "Profile", "Profile", mill, Base=[(body_clone, [top])])
    typed(profile, StartDepth=20, FinalDepth=14)
    profile.setExpression("StepDown", "Sheet.depth")
    profile.UseComp, profile.Side, profile.Direction = True, "Outside", "CCW"
    profile.OffsetExtra = 0.25
    profile.CoolantMode = "Mist"
    profile.Comment = "outer wall"
    if hasattr(profile, "NumPasses"):
        profile.NumPasses, profile.Stepover = 2, 1.25

    pocket = operation(job, "PocketShape", "Pocket", mill, Base=[(body_clone, [floor])])
    pocket.FinishDepth = 0.5
    pocket.CutMode = "Conventional"
    pocket.KeepToolDown = True
    pocket.StepOver = 40
    pocket.ExtraOffset = 0.125

    mirror = operation(job, "PocketShape", "PocketBound", bound, Base=[(body_clone, [floor])])
    mirror.setExpression("CutMode", "Sheet.mode")
    mirror.setExpression("Active", "Sheet.run")

    surface = operation(
        job, "MillFace", "Face", mill, Base=[(body_clone, [top]), (cut_clone, [top_face(cut_clone)])]
    )
    surface.CutMode = "Climb"

    # A 1.1 clone is named by its model, and `Disabled` holds "object.sub".
    drilling = operation(job, "Drilling", "Drilling", twist, Base=[(cut_clone, bored)])
    drilling.PeckEnabled, drilling.chipBreakEnabled = True, True
    drilling.Disabled = ["%s.%s" % (cut_clone.Name, bored[1])]
    typed(drilling, PeckDepth=2, RetractHeight=12)

    dwelling = operation(job, "Drilling", "DrillDwell", twist, Base=[(cut_clone, bored)])
    dwelling.DwellEnabled, dwelling.DwellTime = True, 0.5
    dwelling.KeepToolDown = True
    dwelling.ExtraOffset = "Drill Tip"
    dwelling.Locations = [V(105, 9, 0), V(106.5, 9, 0)]

    both = operation(job, "Drilling", "DrillBoth", twist, Base=[(cut_clone, bored[:1])])
    both.PeckEnabled = True
    both.DwellEnabled, both.DwellTime = True, 0.25
    both.ExtraOffset = "2x Drill Tip"

    boring = operation(job, "Drilling", "DrillBore", twist, Base=[(cut_clone, bored[:1])])
    boring.feedRetractEnabled = True

    helix = operation(job, "Helix", "Helix", bound, Base=[(cut_clone, bored[:1])])
    if hasattr(helix, "CutMode"):
        helix.CutMode = "Conventional"

    allowance = operation(job, "Helix", "HelixAllowance", bound, Base=[(cut_clone, bored[:1])])
    allowance.OffsetExtra = 0.375

    edges = operation(job, "Profile", "Edges", mill, Base=[(cut_clone, top_edges(cut_clone))])
    edges.Side, edges.Direction = "Outside", "CW"

    if NEW_TOOLS:
        single = operation(job, "Profile", "Passes", mill, Base=[(body_clone, [top])])
        single.NumPasses = 3

    adaptive = operation(job, "Adaptive", "Adaptive", mill, Base=[(body_clone, [floor])])
    adaptive.HelixAngle = 4
    adaptive.StockToLeave = 0.3
    adaptive.LiftDistance = 0.2

    deburr = operation(job, "Deburr", "Deburr", angled, Base=[(cut_clone, [top_face(cut_clone)])])
    deburr.Width, deburr.ExtraDepth = 1, 0.5

    tapping = operation(job, "Tapping", "Tapping", twist) if NEW_TOOLS else None

    engrave = operation(job, "Engrave", "Engrave", ball)
    engrave.Base = [(cut_clone, [top_face(cut_clone)])]

    font = Path(matplotlib.get_data_path()) / "fonts" / "ttf" / "DejaVuSans.ttf"
    word = Draft.make_shapestring("L", str(font), 8)
    word.Label = "Word"
    word.Placement = placed(110, 8, 10)
    document.recompute()
    for module, name, control in (("Engrave", "EngraveText", ball), ("Vcarve", "Vcarve", angled)):
        lettered = operation(job, module, name, control)
        lettered.BaseShapes = [word]

    scan = operation(job, "Surface", "Surface", ball)
    scan.DepthOffset = 0.25
    contour = operation(job, "Waterline", "Waterline", ball)
    contour.LayerMode = "Multi-pass"

    thread = operation(job, "ThreadMilling", "Thread", bound, Base=[(cut_clone, bored[:1])])
    thread.MajorDiameter, thread.MinorDiameter, thread.Pitch = 7, 6, 1

    slot = operation(job, "Slot", "Slot", bound)
    slot.CustomPoint1, slot.CustomPoint2 = V(102, 8, 10), V(150, 8, 10)
    slot.UseStartPoint, slot.StartPoint = True, V(101, 7, 12)

    groove = operation(job, "Slot", "Groove", bound)
    groove.CustomPoint1, groove.CustomPoint2 = V(102, 20, 10), V(150, 20, 10)
    groove.LayerMode = "Single-pass"

    inactive = operation(job, "MillFace", "Inactive", mill, Base=[(body_clone, [top])])
    inactive.Active = False

    moved = operation(job, "Profile", "Moved", mill, Base=[(body_clone, [top])])
    moved.Placement = placed(0, 0, 3)

    custom = operation(job, "Custom", "Custom", mill)
    custom.Gcode = ["G0 X0 Y0", "G1 Z-1 F100"]
    custom.CoolantMode = "Flood"
    from_file = operation(job, "Custom", "CustomFile", mill)
    from_file.Source = "File"
    from_file.Gcode = ["G1 X9"]

    ramped = operation(job, "Profile", "Ramped", mill, Base=[(body_clone, [top])])
    ramp = dressup(job, "Path.Dressup.Gui.RampEntry", "ObjectDressup", "RampEntryDressup", ramped)
    ramp.Angle = 80
    lead = dressup(job, "Path.Dressup.Gui.LeadInOut", "ObjectDressup", "LeadInOutDressup", ramp)
    if hasattr(lead, "StyleIn"):
        lead.setExpression("RadiusOut", None)
        lead.StyleIn, lead.StyleOut = "Arc", "Tangent"
        lead.AngleIn, lead.RadiusOut = 75, 3
        lead.ExtendLeadIn = 0.5
        lead.RetractThreshold = 7
    else:
        lead.StyleOn, lead.StyleOff = "Arc", "Tangent"
        lead.Length, lead.LengthOut = 4, 3
        lead.ExtendLeadIn = 0.5
        lead.KeepToolDown = True

    tagged = operation(job, "Profile", "Tagged", mill, Base=[(body_clone, [top])])
    document.recompute()
    tags = importlib.import_module("Path.Dressup.Tags").Create(tagged)
    tags.Disabled = [1]
    tags.Width, tags.Height, tags.Angle, tags.Radius = 5, 2, 90, 0
    sloped = operation(job, "Profile", "Sloped", mill, Base=[(body_clone, [top])])
    document.recompute()
    importlib.import_module("Path.Dressup.Tags").Create(sloped).Label = "Default tags"
    boned = operation(job, "PocketShape", "Boned", mill, Base=[(body_clone, [floor])])
    document.recompute()
    dressup(job, "Path.Dressup.DogboneII", "Proxy", "DressupDogbone", boned, setup=False)
    bounded = operation(job, "Profile", "Bounded", mill, Base=[(body_clone, [top])])
    document.recompute()
    importlib.import_module("Path.Dressup.Boundary").Create(bounded)

    if importlib.util.find_spec("Path.Dressup.Array"):
        arrayed = operation(job, "Profile", "Arrayed", mill, Base=[(body_clone, [top])])
        repeated = dressup(
            job, "Path.Dressup.Array", "DressupArray", "DressupArray", arrayed, setup=False
        )
        repeated.Copies, repeated.Offset = 2, V(0, 60, 0)

    copy = plain(job, "Path.Op.Gui.Copy", "ObjectPathCopy", "Copy")
    copy.Base = pocket
    array = plain(job, "Path.Op.Gui.Array", "ObjectArray", "Array")
    array.Base = [surface, custom]
    array.Type, array.Copies, array.Offset = "Linear1D", 2, V(0, 80, 0)

    optional = plain(job, "Path.Op.Gui.Stop", "Stop", "Stop")
    optional.Stop = "Optional"
    mandatory = plain(job, "Path.Op.Gui.Stop", "Stop", "Halt")
    mandatory.Stop = "Mandatory"
    note = plain(job, "Path.Op.Gui.Comment", "Comment", "Comment")
    note.Comment = "check the clamps"
    offset = plain(job, "Path.Main.Gui.Fixture", "Fixture", "Fixture")
    offset.Fixture, offset.Active = "G55", True
    idle = plain(job, "Path.Main.Gui.Fixture", "Fixture", "FixtureIdle")
    idle.Fixture, idle.Active = "G59.3", False
    save(document, "cam", (moved,))


def author_stock():
    document = App.newDocument("CamStock")
    box = document.addObject("Part::Box", "Part")
    box.Length, box.Width, box.Height = 20, 20, 10
    solid = document.addObject("Part::Box", "Billet")
    solid.Length, solid.Width, solid.Height = 30, 30, 15
    solid.Placement = placed(-5, -5, -2)
    document.recompute()

    def replace(job, stock):
        old = job.Stock
        job.Stock = stock
        document.removeObject(old.Name)

    boxed = PathJob.Create("BoxJob", [box], None)
    boxed.JobType = "2D"
    replace(boxed, PathStock.CreateBox(boxed, V(24, 26, 12), placed(-2, -3, -1)))
    round_job = PathJob.Create("RoundJob", [box], None)
    round_job.JobType = "Lathe"
    replace(round_job, PathStock.CreateCylinder(round_job, 15, 14, placed(10, 10, -1)))
    solid_job = PathJob.Create("SolidJob", [box], None)
    solid_job.JobType = "Multiaxis"
    replace(solid_job, PathJob.createResourceClone(solid_job, solid, "Stock", "Stock"))
    placed_job = PathJob.Create("PlacedJob", [box], None)
    replace(placed_job, PathJob.createResourceClone(placed_job, solid, "Stock", "Stock"))
    # As the job dialog sets an origin: it moves the model and the stock alike.
    for item in placed_job.Model.Group + [placed_job.Stock]:
        Draft.move(item, V(0, 0, -10))
    grown = document.addObject("Part::Cylinder", "Grown")
    grown.Radius, grown.Height = 5, 10
    document.recompute()
    PathJob.Create("GrownJob", [grown], None)
    document.recompute()
    grown.Radius = 9
    moved = PathJob.Create("MovedJob", [box], None)
    moved.Stock.Placement = placed(3, 0, 0, 30)
    shared = PathJob.Create("SharedJob", [box], None)
    for made in shared.Tools.Group:
        for rapid in ("HorizRapid", "VertRapid"):
            made.setExpression(rapid, boxed.SetupSheet.Name + "." + rapid)
    document.removeObject(shared.SetupSheet.Name)
    shared.SetupSheet = boxed.SetupSheet
    shared.Stock = boxed.Stock
    save(document, "cam-stock")


def author_loose():
    document = App.newDocument("CamLoose")
    sheet = document.addObject("Spreadsheet::Sheet", "Sheet")
    for row, (alias, value) in enumerate([("run", "=1"), ("skip", "=0")], 1):
        sheet.set("A%d" % row, value)
        sheet.setAlias("A%d" % row, alias)
    box = document.addObject("Part::Box", "Part")
    box.Length, box.Width, box.Height = 20, 20, 10
    document.recompute()

    job = PathJob.Create("Job", [box], None)
    loose = controller(job, 6, "endmill")
    loose.Label = "TC loose"
    operation(job, "Custom", "Custom", loose).Gcode = ["G1 Z-1 F100"]
    document.removeObject(loose.Tool.Name)
    for name, code, cell in (("Fixture", "G55", "run"), ("FixtureIdle", "G56", "skip")):
        step = plain(job, "Path.Main.Gui.Fixture", "Fixture", name)
        step.Fixture = code
        step.setExpression("Active", "Sheet." + cell)
    save(document, "cam-loose")


OUTPUT.mkdir(parents=True, exist_ok=True)
preferences()
author_mill()
author_stock()
author_loose()
