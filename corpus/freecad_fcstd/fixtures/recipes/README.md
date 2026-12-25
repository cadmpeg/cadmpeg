# Recipe fixtures

These files are CC0 CAD Fixture Recipes files from the local public recipe set.
The names contain the producer version and recipe id.

Revolutions:

F06b: rectangle x=20..30, z=0..40, revolved 270 degrees about Z.
F15b: the same rectangle, 90 degrees on the first side and 45 on the second.
F15c: the same rectangle, a symmetric total sweep of 180 degrees.

Patterns of a hole, each a MultiTransform of two linear patterns with pitch 10:

F05a: 3 by 2 holes.
F05b: 4 by 2 holes.

Datum planes attached to a solid:

F16f: cylinder of radius 10 and height 10, and a plane tangent to its side face at a vertex.
F16h: block x=-10..10, y=-15..15, z=0..10, and a plane normal to a vertical edge at half its length.

Expressions:

F13a: body with a right-handed additive helix of pitch 5 mm, mean radius 10 mm and 4 turns, whose sketch angle, height, pitch and hand are bound to a sheet.
F13b: F13a with the left-handed cell set to 1.
F16d: 20 mm by 30 mm block, 10 mm high, with a datum plane turned 30 degrees on its top face, whose offset along y is bound to half the sketch height.
F16e: 20 mm by 30 mm block, 10 mm high, with a datum plane on its top face, whose offset along z is bound to minus half the pad length.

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
S03a: S02a on two adjacent edges, with an automatic miter, and a round corner relief of size 4.
S03b: S03a with a square corner relief of size 4.
S03e: S03a with a miter gap of 0.8 instead of 0.5.
S05a: S03a with a flat pattern about the top face of the plate.
S06a: S02a with a round relief that no gap cuts.
S09a: S02a with a contour sketch.
S11a: S02a in its unfolded state.
S13d: the plate with a pattern of holes and no wall, with a flat pattern about its top face.

Appearance:

F11b: box pad 20 x 30 x 10 in red with one blue face.
A10a: assembly of two links to an external box part; the first link has its own blue material. The part file is not included.

Assemblies of two linked files, which are not in the corpus: the grounded pad
P01a, and the revolution P02a at x=70 or the pad P16a, a cylinder of radius 2.5.
Each has a Distance joint between an end face of P01a and a face of the other
part:

A02a: the last face of P01a and P02a, distance 0.
A02b: A02a with distance 5, and P02a 5 mm higher.
A03b: the first face of P01a and P02a, distance 5.
A06a: the last face of P01a and the side face of P16a, distance 0.
A06b: A06a with the frame on P01a reversed, and P16a below the face.

Source: cad-fixture-recipes-creo/generated/freecad-<version>/<recipe>.FCStd.
