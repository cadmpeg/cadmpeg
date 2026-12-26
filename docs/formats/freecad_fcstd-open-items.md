# FreeCAD .FCStd: Open Items

This document records unresolved FreeCAD .FCStd format questions. The specification records
settled byte semantics and invariants.

Each item has an identifier and these fields:

- Question
- Known
- Need
- Conflict
- Note

When an item is resolved, delete it in the same change that writes the answer into
the specification. Do not keep a Resolved part. Neutral projection limits are
listed in [the coverage document](freecad_fcstd-coverage.md).

## TD-03. Cosmetic arcs with `Source` 1

**Question.** Does the Y of an arc record with `Source` 1 run up or down?

**Known.** The arc records of `techdraw-cosmetic.FCStd` have `Source` 0, and their Y runs up. The Y of
its line and circle records, which have `Source` 1, runs down. The decoder keeps an arc record with
another `Source` native, with a loss.

**Need.** A saved view with an arc record that has `Source` 1 and is not symmetric about the X axis.

## TD-4799. Line formats and cosmetic vertices of a view

**Question.** Which line does each `Style` value and `LineNumber` select, what length does a
`Weight` or a vertex `Size` state, what frame and scale do a cosmetic vertex's `Point` and
`PermaPoint` have, and which projected edge does a `GeomFormat` `GeomIndex` name?

**Known.** The specification gives the grammar of the records. `techdraw-cosmetic.FCStd` has cosmetic
edges and center lines of one style, weight, and color; no committed file has a cosmetic vertex or
a geometry format. The decoder states the fields as options of the view, without these meanings,
and charges one loss for each cosmetic vertex and each geometry format.

**Need.** A saved view with cosmetic vertices, cosmetic edges, and center lines of two styles, weights,
and colors, and with a line format on two edges whose positions differ, at a view scale other than 1.

## TD-05. Mesh placement expansion under the work allowance

**Question.** How many mesh placements does a native reader expand, and in which order, when occurrence uses exceed the placement work allowance?

**Known.** `freecad_fcstd.md` §7 "Polygon carriers are also transferred as bounded neutral geometry" gives the bounded neutral transfer of stored polygons and triangulations. The decoder expands occurrence placements with a work allowance of 64 per record plus occurrence, floored at 65,536. When expansion exhausts the allowance, the decoder truncates the output, withholds that occurrence and later uses, and emits `MeshPlacementBounded`.

**Need.** A source rule or a specimen with placement uses near the allowance must settle the expansion order and the truncation point. Until then the neutral tessellation set is an implementation-capped selection.

**Note.** QA sweep location: `crates/cadmpeg-codec-freecad/src/application_geometry/mesh_placement.rs:19,111-113,211-221`. This is the FreeCAD analogue of the unrecorded selection threshold in ASM GC-34.

## TD-06. Location identity expansion under the term and work caps

**Question.** What native location-identity rule applies when a shape payload exceeds 65,536 location terms or the 16,777,216-unit composition work bound?

**Known.** `freecad_fcstd.md` §7 "Location zero is the empty datum chain" gives the reduced-chain identity of composed elementary locations. The decoder caps a location identity at 65,536 terms and composition work at 16,777,216 units. When expansion reaches either cap, the decoder emits `TopologyLocationIdentityBounded` and keeps the payload native, skipping topology transfer.

**Need.** A source rule or a specimen with deep location chains near either cap must settle the reduction order and the truncation point. Until then the neutral occurrence set is an implementation-capped selection.

**Note.** QA sweep locations: `crates/cadmpeg-codec-freecad/src/brep/location_identity.rs:11-13,54-95` and `crates/cadmpeg-codec-freecad/src/topology_transfer.rs:131-141`. This is the FreeCAD analogue of the unrecorded selection threshold in ASM GC-34.

## TD-4065. Equal-matrix edge pcurves without a matching native location chain

**Question.** Which pcurve applies when an edge stores multiple parameter-space curves whose evaluated transforms yield equal matrices, but none matches the native location chain of the owning face?

**Known.** `crates/cadmpeg-codec-freecad/src/topology_transfer.rs:1885-1904` omits the pcurve and emits `fcstd/pcurve.location-ambiguous` when equal-matrix candidates share no matching native location chain.

**Need.** A saved shape whose edge stores equal-matrix pcurves under distinct location chains, together with the surface binding that FreeCAD selects on reopen.

## TD-4065A. `ShapeAppearance` material count mismatch against mapped face subelements

**Question.** How does FreeCAD assign per-face materials when a provider's `ShapeAppearance` material list length differs from the number of mapped `Face` subelements?

**Known.** A stored list of more than one record has one record per placed face. A list of six stands on a shape of five face records, one of which the shell uses at two locations. When the counts differ, the decoder retains the native list, withholds the neutral face override, and emits `fcstd/appearance.topology-color-count-mismatch` with both counts. A list of several records on a shape with no mapped face has the count 0. `DiffuseColor`, `LineColorArray`, and `PointColorArray` follow the same rule.

**Need.** Saved objects (such as arrayed or patterned shapes) whose `ShapeAppearance` length is smaller or larger than the mapped face count, compared against the rendered per-face colors after reopen.

## AP-4798. Image fields of a stored material

**Question.** Which texture do the image and the image path of a material state, and how does it lie on a face?

**Known.** A version-three material list stores an image string, an image-path string, and a UUID string for each material. A `PropertyMaterial` element stores the attributes `image`, `imagePath`, and `uuid`. The stored image strings and image paths are empty.

**Need.** A saved object with a material that names an image, and its rendered faces.

**Note.** A nonempty image field remains native and emits `fcstd/appearance.material-image-not-transferred`.

## AP-4798A. Line patterns and size units

**Question.** Which line pattern does each `DrawStyle` value state, and in which unit are `LineWidth` and `PointSize`?

**Known.** `DrawStyle` is an `App::PropertyEnumeration` that stores an integer. The stored value is 0. `LineWidth` and `PointSize` are `App::PropertyFloatConstraint` values without a unit.

**Need.** Saved objects with each `DrawStyle` value and with several line widths, and their rendered edges at a known view scale.

**Note.** A nonzero `DrawStyle` remains native and emits `fcstd/appearance.line-style-not-transferred`.

## AP-4798B. Overrides of single elements of a link

**Question.** Which elements do `OverrideMaterialList`, `MaterialList`, and `OverrideColorList` of a link's view provider address?

**Known.** The stored lists are empty. The `ColoredElements` property of the link is an `App::PropertyLinkSubHidden` without subelements. The link's `ShapeMaterial` applies when `OverrideMaterial` is true.

**Need.** A saved link array with a material on one element, a saved link with a color on one face, and the rendered elements.

**Note.** A true entry of `OverrideMaterialList` and a stored `OverrideColorList` remain native and emit `fcstd/appearance.link-override-not-transferred`. So does a true `OverrideMaterial` of an object other than an `App::Link`, such as a link group or an element of a link array.

## AP-4798C. `DisplayModeBody` values

**Question.** Which shape does a Body show for each `DisplayModeBody` value, and which materials do its faces take when its shape differs from that of its `Tip`?

**Known.** The stored value is 0. A Body with one material can have a visible `Tip` with one material for each face. In the other producing versions the Body stores the list of the `Tip`, index by index.

**Need.** One Body with colored `Tip` faces saved with each `DisplayModeBody` value, also with a `Tip` that divides the solid differently, and the rendered faces.

**Note.** The decoder applies the `Tip`'s list only for the value 0 and equal faces, and charges `fcstd/appearance.tip-face-colors-assumed`. For another value the Body keeps its one material, and the decoder emits `fcstd/appearance.state-not-transferred`.

## AP-4798D. Values of a physical material

**Question.** Where does a document store the density and the other values of the material of an object?

**Known.** The application property `ShapeMaterial` stores the UUID of a material and nothing else. The property `Material` of an assembly is an `App::PropertyLink` without a target.

**Need.** A saved object with a material other than the default, one with a changed density, and an assembly whose `Material` names an object.

**Note.** The decoder states no density and no mass. The UUID is the physical-material token of the shape appearance.

## REV-01. Midplane with a nonzero revolution Type

**Question.** Which angular sides apply when a PartDesign Revolution or Groove has
`Midplane=true` and `Type` is 1, 2, 3, or 4?

**Known.** Type 0 uses `Angle` as the symmetric total angle when `Midplane=true`.
Type 4 with `Midplane=false` uses independent `Angle` and `Angle2` magnitudes on opposite sides.

**Need.** Saved files with each nonzero Type and `Midplane=true`, together with stored
shape end faces that identify the active sides.

**Conflict.** None.

**Note.** These combinations remain native and emit `fcstd/feature.revolution-not-transferred`.

## REV-02. Turn sense of Part Revolution, Groove, and a reversed Revolution

**Question.** Does a positive `Part::Revolution` or PartDesign Groove angle turn right-handed about
its resolved axis, and does a PartDesign `Revolution` or Groove with `Reversed` `true` turn right-handed
about the reversed axis?

**Known.** `freecad_fcstd.md` §10 "Part `Revolution` uses `Symmetric` and `Solid`" states the turn sense
of a PartDesign `Revolution` with `Reversed` `false`, and states that `Reversed` reverses the resolved axis.

**Need.** Saved files of each form with a partial angle, together with stored shape end faces
that identify the side of the travel.

**Conflict.** None.

**Note.** A symmetric travel sweeps the same region in either sense, so it does not answer this question.

## EX-01. Concurrent index and name constraint bindings

**Question.** How do concurrent index and name paths select the expression of one constraint?

**Known.** `Constraints[i]` and `.Constraints.name` select a constraint by index and name.

**Need.** A saved document with both target paths for one constraint and its evaluated value.

**Conflict.** Both paths can identify the same constraint; their precedence is not established.

**Note.** Where both paths store the same expression text, the parameter takes it. Where the texts differ, the neutral projection reports a conflict and retains both native records. No sketch under `corpus/` stores both paths for one constraint.

## EX-02. Evaluation of formula functions and operators with no stored result

**Question.** Does each formula function and operator give the value that its neutral form gives, at every operand?

**Known.** Bound properties store the results of `+`, `-`, `*`, `/`, a sign, parentheses, `pi`, and `atan`, which the neutral forms give. The neutral forms of the other functions, `^`, the comparisons, and `? :` follow CADIR §5.13. The decoder tests each bound expression against the stored value.

**Need.** A saved document that binds a property to each other function, to `^`, to each comparison, and to `? :`, with a negative operand, an operand halfway between two integers for `round`, and an operand with a unit for each rounding function.

**Conflict.** None.

**Note.** `==` and `!=` are exact in the neutral form. A stored result of two numbers that differ by a rounding error shows whether the source's comparison is exact.

## EX-03. Formula constructs that stay source text

**Question.** Which neutral expression has the value of `%`, `mod`, `count`, `stddev`, an aggregate of a range, and a comparison of a quantity with a plain number?

**Known.** The grammar reads each construct, and the kind of its result is known. The sign of a remainder with a negative operand, the cells that an aggregate passes over, and the unit in which a plain number compares with a quantity have no stored result.

**Need.** A saved document that binds a property to each construct, with each sign of the operands of `%` and `mod`, with an empty cell and a text cell in the range, and with a length and an angle against a plain number.

**Conflict.** None.

**Note.** Such an expression keeps the source's text and each reference that has a parameter.

## EX-05. Configuration tables

**Question.** Which cells does a configuration table bind for each row, and which stored values does each row give?

**Known.** A configuration table is a dynamic `App::PropertyEnumeration` of a Body whose `.Enum` path is bound to a range of a sheet. The rows and columns that the sheet's cells read have no example. The decoder keeps the property and the binding native and emits `parameter.configuration-table-not-transferred`.

**Need.** A document with a configuration table of at least two rows and two driven columns, saved once with each row active. The files must hold the enumeration, the `.Enum` binding, the bindings of the sheet's cells to the selected row, and a feature dimension that reads each column.

**Conflict.** None.

**Note.** CADIR §5.14 states an independent table selector as a parameter, and each value that it drives as an `if` expression.

## EX-4065. References of a formula with no parameter

**Question.** Which record holds the value of a formula reference to an indexed constraint, a computed geometry property, or a property of another document?

**Known.** Dynamic scalar properties (`Length`, `Distance`, `Angle`, `Area`, `Volume`, `Float`, `Integer`, `Percent`, `Bool`, `String`) of an `App::VarSet` and of design features, `.x`/`.y`/`.z` components of `PropertyVectorDistance`, `PropertyPosition`, and `PropertyVector` on design features, and a referenced `Label` or `Label2` (`App::PropertyString`) of an object reached through a local single-object link project as design parameters (`freecad_fcstd.md` §8). For an indexed constraint (`Constraints[i]`), a computed shape property (such as `.Shape.Face1.Area`), or a property of another document, the decoder keeps the formula text, drops the dependency, and emits `parameter.dependency-dropped` with the reference and the reason. A Boolean property and a `Base` component of an `AttachmentOffset` that a formula names have a parameter; no file stores the result of a formula that names one.

**Need.** Saved documents with formulas that read `Sketch.Constraints[0]` and `Document#Object.Property`, with the second document. Each file must hold the stored result.

**Conflict.** None.

## EX-4065A. Sketch constraints at positions that a curve does not store

**Question.** Which point does a sketch constraint name at the start or end position of a full circle or ellipse, at the mid position of a line segment, and at the mid position of a parabola?

**Known.** Positions 1, 2, and 3 are the start, the end, and the center of an open curve or a conic. Stored constraints name the ends of lines and circular arcs and the centers of circles, and their operands agree with the stored coordinates. The ends of bounded ellipses, hyperbolas, and parabolas and of splines have a position from the curve and its bounds. The decoder states the vertex for the mid position of a parabola and emits `fcstd/design.sketch-locus-assumed`. For the other positions it states the curve and emits `fcstd/design.sketch-locus-unplaced`.

**Need.** Saved sketches with a constraint at each of these positions, with stored geometry that identifies the point.

## SK-4801. Sketch conics with a normal along -Z

**Question.** Do `AngleXU` and the stored bounds of a sketch conic with normal `-Z` give the points that the specification states, and does a `MajorAngle`, an `AxisAngle`, or a major-axis direction with this normal need the same reflection?

**Known.** With normal `+Z`, the stored ends of each bounded conic are the vertices of the stored sketch shape. For normal `-Z` the decoder measures `AngleXU` from `-X` and reverses the bounds, and reads the other keys as sketch angles with `fcstd/sketch.conic-normal-assumed`.

**Need.** A saved sketch with a bounded conic of each class and normal `-Z`, with its stored shape.

## SK-4801A. External geometry of a sketch

**Question.** Which bits of the external geometry flags mark defining, frozen, detached, and missing geometry, and which carriers does a link to an edge, a vertex, a face, or another sketch store?

**Known.** The decoder reads bit 0 as defining, bit 1 as frozen, and bit 3 as missing. It keeps the number where another bit is set. It keeps each stored carrier with its link, and one link can own several carriers. No sketch under `corpus/` stores external geometry past the two axes, so no stored file confirms the bits or the carriers.

**Need.** Saved sketches with external geometry to an edge, a vertex, a face, and another sketch, and one sketch for each flag.

## SK-4801B. Point forms of perpendicular, tangent, and angle constraints

**Question.** Which points and curves does a perpendicular constraint at one point of two curves, a tangent constraint at a spline knot, or an angle at a point of two curves hold?

**Known.** A perpendicular constraint between the ends of a line and an arc holds the ends together and puts the line through the arc center. The other forms, and an angle between curves that are not lines, stay native with `fcstd/design.sketch-relation-native`. A refraction constraint stays the native relation `fcstd:snells_law` with its three operands and its ratio, because no typed relation states a ratio of refractive indices.

**Need.** Saved sketches with each form, solved, with three operands where the form has them.

## EX-4065B. Attachment references and modes with no stored example

**Question.** Which rules give the in-plane X axis of an attached frame, and which input roles do the attachment modes and references with no stored example have?

**Known.** `F16h` and `normal_planes.FCStd` establish `NormalToEdge` for one edge, and `F16f` establishes `TangentPlane` for a cylindrical face and then a vertex on it (`freecad_fcstd.md` §8, Attachment roles). `TwoPointLine` states coincidence on one line or two vertices where the stored frame agrees (§8, Attachment roles). `support` in `crates/cadmpeg-codec-freecad/src/design/v11/sketches.rs` gives unsupported cases one input with no role and emits `fcstd/design.sketch-support-unread` for a sketch or `fcstd/feature.operand-not-transferred` for a datum.

**Need.** Saved objects of these kinds, each with its resolved `Placement`:

- `NormalToEdge` at a fraction below 0 or above 1.
- `NormalToEdge` with a vertex as a second reference, and with a whole object or a datum line as the reference.
- `TangentPlane` on a cone, a sphere, a torus, and a B-spline face, with a vertex that is not on the face, and with the vertex as the first reference.
- `InertialCS` and the other modes that have no role in the decoder.

## EX-4065C. Feature output bodies absent from design state records

**Question.** Which design state owns the output body of a feature whose stored shape body is not identified by any state record?

**Known.** `crates/cadmpeg-codec-freecad/src/design/v11/omissions.rs` emits `fcstd/feature.output-not-stated` when a feature names output bodies that no design state identifies as its results. A top-level `Sketcher::SketchObject` outside every Body is stateless in CADIR and keeps its cached wire body in the scope's `unproduced` set (where structured `TopoName::Generated` entries are forbidden by CADIR validation), so its wire body continues to report `fcstd/feature.output-not-stated`.

**Need.** Saved parametric documents containing sketches and features whose output bodies trigger `fcstd/feature.output-not-stated`, identifying whether those shapes represent standalone intermediate results, tip aliases, or non-body helpers.

## EX-4065D. Bound axis of an attachment offset

**Question.** Which rotation does FreeCAD store where expressions bind components of `AttachmentOffset.Rotation.Axis`, and where they bind an axis component, or a yaw, pitch, or roll, together with `Rotation.Angle`?

**Known.** `F13b` binds `AttachmentOffset.Rotation.Angle` alone and stores the axis X. `turned_offsets.FCStd` binds the angle alone about Z, -Z, -X, and (1, 2, 3), and each offset keeps that axis. CADIR §5.9 states a rotation with bound axis components as `AxisRotate`. The decoder keeps such bindings native, states the stored rotation as numbers, and emits `fcstd/design.sketch-offset-unbound` for a sketch or `fcstd/feature.operand-not-transferred` for another object.

**Need.** Saved sketches whose offset binds one axis component, two axis components of a length other than 1, and an axis component with the angle, each with the stored `AttachmentOffset`.

**Conflict.** None.

## PT-01. The extent that a pattern in Spacing mode stores

**Question.** Does `Length` or `Angle` of a pattern in Spacing mode follow from `Offset` and
`Occurrences`, or does it keep the value last set?

**Known.** In Extent mode the stored `Offset` follows from `Length` and `Occurrences`
(`freecad_fcstd.md` §10, `PartDesign::MultiTransform`). No committed file holds a pattern in Spacing mode. The decoder states the
stored extent as a parameter with its stored value, and the layout does not name it.

**Need.** A saved linear pattern and a saved polar pattern in Spacing mode whose `Length` and
`Angle` were not set by hand, one of them with uneven `Spacings`.

## PT-02. A MultiTransform stage with originals of its own

**Question.** Does an object that a MultiTransform lists in `Transformations`, and that also has a
nonempty `Originals`, make a shape of its own in the Body?

**Known.** In recipes `0.21.2-F05a` and `1.0.2-F05b` each listed stage has an empty `Originals`. The
Body's `Group` lists the stages, and its `Tip` is the MultiTransform. The decoder states each listed
object as a stage only and not as a feature.

**Need.** A saved Body with a pattern that has its own `Originals` and that a MultiTransform also
lists.

## SM-01. Lengths, bend positions, and reliefs of a sheet-metal wall with no stored example

**Question.** Which line do the `LengthSpec` values `Leg` and `Tangential` measure from, where do `BendType` `Thickness Outside` and `Offset` start the bend, and what outline does a cut `Round` relief have?

**Known.** The enumerations of an `SMBendWall` object store these labels: `LengthSpec` 0 `Leg`, 1 `Outer Sharp`, 2 `Inner Sharp`, 3 `Tangential`; `BendType` 0 `Material Outside`, 1 `Material Inside`, 2 `Thickness Outside`, 3 `Offset`; `reliefType` 0 `Rectangle`, 1 `Round`. Stored shapes establish `LengthSpec` 1 and 2, `BendType` 0 and 1, and a cut relief of type 0, at angles of 60 and 90 degrees. The decoder tests the rules for these values on each wall at other angles. `reliefType` 1 occurs only where no gap is set, so no relief is cut.

**Need.** Saved walls with `LengthSpec` 0 and 3 at an angle other than 90 degrees, with `BendType` 2, with `BendType` 3 and a nonzero `offset`, with angles above 90 degrees, and with `reliefType` 1 and a nonzero `gap1`.

**Conflict.** None.

**Note.** These walls remain native and emit `fcstd/feature.sheet-metal-wall-not-transferred`.

## SM-02. Walls with a contour sketch

**Question.** Which lengths of the wall does the sketch that `Sketch` links give, and on which side and towards which end does the wall apply them?

**Known.** With `Sketch` set, the first leg ends short of `length`, where a second bend starts. In the stored form the sketch turns away from the plate and the second leg of the shape turns over the plate, so the wall does not take the positions of the sketch lines. `LengthList` and `bendAList` name side entries. With `radius` 1, thickness 2, `Material Inside`, and `Outer Sharp`, a section of 20 up and 10 outward stores lengths 17 and 7 and angles 90 and −90. The outer faces of the first and second legs meet 17 from the outer face of the plate, and the second leg ends 13 from there, over the plate.

**Need.** Saved walls whose sketches differ in one line length, one angle, and one direction, and walls with `sketchflip` and `sketchinvert` set.

**Conflict.** None.

**Note.** Such a wall remains native. The neutral `Flange.outline` is drawn in the plane of one wall and does not state a second bend.

## SM-03. Options of a sheet-metal base wall and fold with no stored example

**Question.** Which body do a base wall with `Reverse`, `MidPlane`, or `BendSide` `Inside` or `Middle`, and a fold with another `Position` or `angle`, have?

**Known.** The stored base walls have `Reverse` and `MidPlane` `false` and `BendSide` `Outside`. The stored folds have `angle` 90 and `Position` 3. The decoder does not read these settings as the result: it takes the extent, the sides, and the fixed side from the stored body.

**Need.** Saved base walls and folds that differ in one of these settings.

**Conflict.** None.

## AJ-4797. Element types of a distance joint across files

**Question.** Which facts of an assembly file give the surface or curve type of a joint element whose
shape is in a linked file, where the saved connector frames fit more than one type?

**Known.** `freecad_fcstd.md` §9 gives the sub-name, the mapped name, and the connector frames, and
reads the `:G0;XTR` and `FAC` operations as planes. `:G;XTR` names planes and a cylinder in
`design_history.FCStd`, so that it leaves three types. Other names do not limit the type: the face of
the revolution in `recipes/1.1.4-A02a.FCStd` has the name `;#17:4;:H-c24,F`, whose `#17` is a
string-table id of the linked file.

**Need.** Saved assemblies of linked files with a distance joint for each other pair of the table in §9:
plane and sphere, two cylinders, cylinder and sphere, and two circles, each with its linked files, at
solved positions.

**Conflict.** None.

**Note.** These joints remain native and emit `fcstd/feature.joint-distance-unresolved`. The type is in
the linked file, which the decoder does not open (`freecad_fcstd-coverage.md`).

---

## CL-4800. Draft clone with a scale, with several sources, or with a fused result

**Question.** Which neutral operation states a Draft clone whose `Scale` is not 1, whose `Objects` links more than one object, or whose `Fuse` or `ForceCompound` is true?

**Known.** In `draft_clones.FCStd`, the clone with `Scale` (2, 1, 1) is twice as long as its source along the source's own X axis, and the clone of two objects is a compound of both. The clone of one object with a `Scale` of 1 is that object at the placement of the clone.

**Need.** Saved clones with `Fuse` and `ForceCompound` true, and one of several sources that have placements of their own and a `Scale`.

**Conflict.** None.

**Note.** These clones remain native and emit `fcstd/feature.clone-not-transferred`.

---

## SM-04. Outlines, offsets, and angles of a sheet-metal corner relief with no stored example

**Question.** What do the `ReliefSketch` values `Circle-Scaled`, `Square-Scaled`, `Weld`, `Weld-Scaled`, and `Sketch` cut, in which directions do `XOffset` and `YOffset` move the relief, and where is its centre at a corner other than a convex one of 90 degrees?

**Known.** `ReliefSketch` stores the labels `Circle`, `Circle-Scaled`, `Square`, `Square-Scaled`, `Weld`, `Weld-Scaled`, and `Sketch`. Stored shapes establish `Circle` and `Square` at a convex corner of 90 degrees between two bends of 90 degrees, with `XOffset` and `YOffset` zero. `SizeRatio` is stored beside them; no stored example shows its effect.

**Need.** Saved corner reliefs with each other label, with one nonzero offset, and at corners of other angles.

**Conflict.** None.

---

## SM-05. Options of a sheet-metal flat pattern with no stored example

**Question.** Which bend length do `KFactorStandard` `din` and a `MaterialSheet` give, and what does `GenerateBendCuts` cut?

**Known.** Stored flat patterns have `KFactorStandard` `ansi`, `MaterialSheet` `_manual`, and `GenerateBendCuts` false. With these values the developed length of a bend is `a (r + KFactor t)`.

**Need.** Saved flat patterns with each option set, with the folded shape beside the flat shape.

**Conflict.** None.

## SM-06. K-factor and automatic miter of a sheet-metal wall with no stored example

**Question.** Where does `maxExtendDist` bound a wall at a mitred corner, how does `AutoMiter` end the walls where the corner or a bend is not 90 degrees, and which flat length does a `kfactor` below 0 or above 1 give?

**Known.** The stored mitred walls stand on two edges at 90 degrees, turn through 90 degrees, and have `maxExtendDist` 5. Each ends `minGap` short of the inner face of the other wall, with `minGap` 0.5 and 0.8. No wall reaches a length that 5 bounds. Each stored `kfactor` is 0.44, at an inside radius of 1, a thickness of 2, and a bend of 90 degrees, and gives the flat length `a (r + kfactor t)`.

**Need.** Saved mitred walls with a `maxExtendDist` smaller than the distance to the other wall, at corners and bends of other angles, and unfolded walls with a second `kfactor`, radius, and thickness.

**Conflict.** None.

**Note.** `maxExtendDist` remains native and emits `fcstd/feature.operand-not-transferred`. A corner whose planes do not show `minGap`, and a `kfactor` below 0 or above 1, remain native under the same code.

---

## SM-07. Unfolded walls and refolds with no stored example

**Question.** Which flat shape do an unfolded wall with a gap, on more than one edge, or on a plate that already has a bend, store, and which part of the sheet does a refold with another `Position` keep in place?

**Known.** The stored unfolded walls are on one full edge of a flat plate, with `angle` 90, `radius` 1, thickness 2, and `kfactor` 0.44. Their flat length agrees with `a (r + kfactor t)`. One angle, one radius, and one K-factor do not separate this rule from another rule with the same value there. The stored refolds have `Position` 3, `forward`, with the line at the start of the bend zone, and fold back the one unfolded wall. Only straight edges cross the limits of the bend zone. For a circular arc the decoder expects a vertex where the arc crosses a limit, as for a straight edge, and a fold whose stored shape has other vertices stays native. The decoder tests each other line position and each other size on the stored shape.

**Need.** Saved unfolded walls with a gap, on two edges, and with another angle, radius, and K-factor. Saved refolds with each other `Position`, with a K-factor other than that of the wall, of one of two unfolded walls, and of a sheet with a round hole across the bend zone.

**Conflict.** None.

**Note.** An unfolded wall outside the known form remains native and emits `fcstd/feature.sheet-metal-wall-not-transferred`. A refold outside it remains native and emits `fcstd/feature.sheet-metal-not-transferred`.

---

## DO-01. Draft curves with trimmed corners, subdivisions, or another parameterization

**Question.** How do `FilletRadius`, `ChamferSize`, and `Subdivisions` change a Draft wire, polygon, or rectangle, how do `Rows` and `Columns` divide a rectangle, and which knots does a `Parameterization` other than 1 give a Draft B-spline?

**Known.** `draft_objects.FCStd` stores a wire, a rectangle, a circle, an arc, a polygon of each `DrawMode`, a B-spline, and a point, with `FilletRadius`, `ChamferSize`, and `Subdivisions` 0, `Rows` and `Columns` 1, and `Parameterization` 1. The rules for these values are in the format document.

**Need.** Saved Draft objects of each class with each of these values changed on its own, a closed B-spline, and a wire with `Base` and `Tool`.

**Conflict.** None.

**Note.** Each of these objects is a native feature and emits `fcstd/feature.native-kind-retained`. A filled object that a step takes as its profile is a sketch of its stored curves, which do not follow these values, and emits `fcstd/design.draft-outline-as-curves`.

## AP-5233A. Nested link array and subelement content

**Question.** Which local content frame and numbered topology order apply when
an `App::Link` targets an array link or a link with subelement selectors?

**Known.** A link array can store `ElementList` objects or `PlacementList` and
`ScaleList` values. `ShowElement` selects the carrier. `VisibilityList` stores
per-element visibility. A local `LinkedObject` can hold numbered subelement
selectors. No committed document establishes the composition of these carriers
through a link to an array, or through a link to a subelement link.

**Need.** Save nested link arrays with
`corpus/freecad_fcstd/fixtures/author_link_array_fixture.py`. Compare three
separately placed elements with the middle element hidden, both values of
`ShowElement`, both values of the outer `LinkTransform`, nonunit array and
element scales, and a third link. Compare a link to `Face1` and a link to
`Solid2` of a compound of two solids. Repeat after an element placement edit,
a count change, a hidden-element change, and a cache-free reopen.

**Note.** The decoder assumes that array and element scales compose in link
order, that an outer `LinkTransform` controls the array root frame and scale
while element frames remain content, and that numbered faces and solids use
depth-first source topology order with symbolic location identity. It emits
`feature.link-content-assumed`. It restricts supported selectors before topology
transfer. An absent or unsupported selector emits
`feature.link-subelement-unresolved` and selects no whole-object substitute.
An empty stored shape does not terminate a content chain. Cycles are detected
before content resolution and select no guessed content in either object order.
