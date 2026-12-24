# Recipe fixtures

These files are CC0 CAD Fixture Recipes files from the local public recipe set.
The names contain the producer version and recipe id.

Revolutions:

F06b: rectangle x=20..30, z=0..40, revolved 270 degrees about Z.
F15b: the same rectangle, 90 degrees on the first side and 45 on the second.
F15c: the same rectangle, a symmetric total sweep of 180 degrees.

Expression bindings:

F13b: left-handed coil of radius 10, pitch 5, and height 20, bound to the cells of a spreadsheet.
F16d: datum plane on the top face of a pad, turned 30 degrees about X and offset along Y by half the sketch's height.

Sheet metal base wall and fold, made with the SheetMetal add-on:

S08a: sheet metal base wall, 2 mm thick and 40 mm long, from an open profile of 50 mm and 30 mm, bend radius 1 mm.
S12a: flattened 2 mm sheet with a cutout, folded 90 degrees along a sketched line, bend radius 1 mm.

Sheet metal walls, made with the SheetMetal add-on. Each plate is x=0..100,
y=0..60, z=0..2, and each wall has inside radius 1 on the edge at y=60, z=2:

S02a: length 20 from the outer sharp, 90 degrees, Material Inside.
S02b: S02a with length 25.
S02c: S02a with 60 degrees.
S02d: S02a with the length from the inner sharp.
S02e: S02a with Material Outside.
S02f: S02a with gaps 30 and 20, which cut rectangular reliefs.
S02g: S02a with gaps 30 and 10.
S03a: S02a on two adjacent edges, with an automatic miter.
S06a: S02a with a round relief that no gap cuts.
S09a: S02a with a contour sketch.
S11a: S02a in its unfolded state.

Source: cad-fixture-recipes-creo/generated/freecad-<version>/<recipe>.FCStd.
