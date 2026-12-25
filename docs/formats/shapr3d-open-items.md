<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Shapr3D open items

### SH-01. Multi-chunk revision assembly and delta branch replay

**Question.** How do multi-chunk `BodyRevisionBlocks` / `BodyRevisionDeltas` rows split a partition across `ChunkIndex > 0`, and how should a partition whose paired `Deltas` stream has a sibling branch mark, a following mark, or an absent mark be resolved to the current B-rep state?

**Known.** Single-chunk `BodyRevisionBlocks` rows use `Phase = 2, IsDeleted = 0, ChunkIndex = 0` with one-to-one key parity against `BodyRevisionDeltas`. `BodyRevisionPartitions` carries either `(Phase, IsDeleted)` (where `IsDeleted = 1` clears `Block` and `Deltas`, and emptied-in-history partitions keep metadata-only nodes with `IsDeleted = 0`), or no `IsDeleted` column (where `HistoryTreeNodes` type-0 order joined to three-slot `PersistedCalls` or `ModelerEffects` removes partitions whose latest mark is `-1`). `Shapes` streams with a nonzero `user_fields` trailer store 64 zero bytes per node and decode cleanly once stripped. Some `Deltas` streams reference sibling, following, or absent marks outside the backward-only main line; those partitions emit `shapr3d:body.delta-unverified`.

**Need.** Produce a large partition that spans multiple `ChunkIndex` rows in `BodyRevisionBlocks` and `BodyRevisionDeltas`, and an undo/branching edit whose paired `Deltas` stream carries a following or sibling mark. Verify chunk concatenation order and whether the `Block` bytes always hold the current saved state.

### SH-bodies-1. Wireframe-only imported partitions

Question: When an imported partition frames cleanly as a Parasolid transmit stream containing an isolated wireframe edge with no resolvable endpoint, position, or shell, is it a construction edge or an incomplete imported body?

Known: Such partitions transfer zero bodies or geometry through the shared Parasolid driver and emit both `shapr3d:body.partial` and `shapr3d:body.unreadable`.

Need: Compare the partition's `HistoryNames` and `Metadata` records against the original imported source to classify whether wireframe-only partitions should be emitted as wireframe geometry or excluded from solid body losses.

### SH-02. Cached call records and remaining history operations

**Question.** What are the complete operand layouts of remaining modeling operations, `HistoryTreeNodeType` `7`, and cached call record slots in `PersistedCalls` and `ModelerEffects`?

**Known.** `HistoryTreeNodes(HistoryTreeNodeID, HistoryTreeNodeType, Properties)` uses JSON or MessagePack payloads, DFS pre-order traversal from the type-`0` root, typed literal tags, `Settings.HistorySuppressedNodes`, and core operation layouts documented in `docs/formats/shapr3d.md` §5.

**Need.** Build a part using history groups, construction planes and axes, circular patterns, holes, ribs, and threads, saving after each step, and inspect `HistoryTreeNodes`, `HistoryNames`, and `PersistedCalls`.

## Temporary slice open items

### SH-history-1. Extrude mode `3`, start-offset sign, and `p[3]`/`p[4]`

**Question.** Is `Extrude` mode `p[5] == 3` always subtract or an automatic union/subtract mode, and what exact meanings do `p[3]`/`p[4]`/`p[13]`/`p[14]` carry?

**Known.** Mode `0` creates a new body even when `p[6]` is non-empty, mode `1` joins onto `p[6]`, and mode `3` subtracts in inspected geometry. In `14`-parameter extrudes, `p[9] == 1` applies `p[1]` symmetrically on each side, `p[10] == 1` carries a signed start offset in `p[11]` from the sketch plane, and `p[10] == 2` carries a target face name in `p[12]`.

**Need.** Save a part containing one explicit union extrude, one explicit subtract extrude, one automatic extrude pushed both outward and inward, one intersect extrude, one symmetric extrude, one offset-start extrude, and one to-face extrude, then compare `HistoryTreeNodes` parameter slots and resulting body volumes.

### SH-history-2. Expression AST operators and variable kinds

**Question.** Which additional expression operators, unit codes in `ApplyUnit`, and `kind` values on type-`4` variable definitions exist beyond `ArithmeticBinaryOperation` (`0..3`), `ArithmeticNegate`, `ApplyUnit` (`0` = mm), and variable kinds `1` and `2`?

**Known.** Root type-`4` nodes hold `[name, kind, valueNodeId]`. Type-`5` nodes hold `[name]`. Type-`6` nodes hold `[kind, targetNodeId]`.

**Need.** Save a part with variables in length, angle, and dimensionless units using trigonometric, power, and unit-conversion expressions, then inspect the resulting type-`2` and type-`4` nodes.

### SH-history-3. Transform frame centers derived from topology

**Question.** How does `Transform` encode `center.type == 12` (`topologiesArray`) and non-axis `referenceDirection` entries into a concrete transformation matrix?

**Known.** `Transform` stores start and end frame maps in `p[3]` and `p[4]` and a `copy` boolean in `p[5]`. Literal frames carry `center.position`, `axis.coordinates`, and `referenceDirection.coordinates` in metres.

**Need.** Save a part that translates and rotates a body using the default pivot centroid and an explicit edge pivot, then compare `p[3]`, `p[4]`, and the body placement before and after the step.

### SH-refs-1. `Boolean` modes `1` and `2`

**Question.** What exact boolean operations correspond to `Boolean` `p[2] == 1` and `p[2] == 2` and the trailing flag tuple `p[3..6]`?

**Known.** `Boolean` `p[2] == 0` with `p[3..6] = [false, false, false, true]` merges target and tool bodies with summed volume (`BooleanOp::Join`, `ToolDisposition::Consumed`). Mode `1` with `[false, true, true, true]` was observed producing three disjoint output regions approximating `A \ B`, `A ∩ B`, and `B \ A`. Mode `2` lacks full input-volume verification.

**Need.** Save a part containing explicit subtract, intersect, keep-tools, and partition-style boolean steps, then compare `p[2..6]` against input and output body volumes.

### SH-refs-2. `OffsetFace` modes and `Shell` wall-side sign

**Question.** What exact behaviors do non-zero `(p[2], p[3])` combinations in five-parameter `OffsetFace` steps select, and which sign of `Shell` thickness adds material outside versus inside the selected body?

**Known.** Five-parameter `OffsetFace` steps carry integer mode and flag values in `p[2]` and `p[3]` and an optional reference face list in `p[4]`; non-zero combinations occur beyond direct offset (`0, 0`) and reference-face distance (`1, 3`). `Shell` stores a signed thickness in metres in `p[1]`; positive values currently map to `Outside` and negative values to `Inside` with `shapr3d:history.option-partial`.

**Need.** Save one cube with outward and inward face offsets, reference-distance offsets, and inward and outward shells, then compare `HistoryTreeNodes` parameters and resulting face positions and wall volumes.

### SH-refs-3. Low-sample history operations and principal axis codes

**Question.** Do `Union`, `Subtract`, `Split`, `Revolve`, `Scale`, `LinearPattern`, `Sweep`, `Mirror`, `CreateCGPlaneWithMidPlane`, `ProjectEdge`, and `HistoryNames` type-`16` axis codes `0`, `1`, and `2` keep stable layouts across schema versions?

**Known.** Each operation has a consistent decoded layout in observed workspaces and maps to a typed CADIR feature carrying `shapr3d:history.option-partial` until observed across at least three design groups.

**Need.** Save parts using each operation across multiple schema revisions and verify every parameter slot, option flag, and principal axis orientation against resulting geometry.

### SH-03. Unsettled sketch constraint types and auxiliary sketch tables

**Question.** What exact operand rules, sign conventions, and semantics govern JSON constraint types `10`, `13`, `15`, `18`, `19`, `22`, `30`, and any other type numbers, non-aligned `distanceType` values (`0`, `1`) on type `3`, legacy `ConstraintConcentricCirclesOrArcs` / `ConstraintEqualRadiusCirclesOrArcs` / `ConstraintSymmetry*` tables, periodic type-`3` NURBS unrolling, parametric `expressionNodeID` bindings inside `HistorySketchConstraints`, and `HistorySketch*` / `HistoryManagedSketch*` / `SketchCurveSuccessors` / `SketchCurveProperties` payloads?

**Known.** `SketchControllers` plane frames, JSON curve types `0`–`5`, legacy typed curve tables, `ConstraintPointProperties` coincidence groups and `locked` point IDs, `StandaloneConstraintPoints` origin entries, `Symbols.Data.center` points, JSON constraint types `0`, `1`, `2`, `3` (`distanceType = 2`), `4`, `5`, `6`, `7`, `8`, `9`, `11`, `12`, `16`, `17`, and `21`, and the corresponding legacy typed constraint tables are recorded in `shapr3d.md` §3. Type `10` holds `(arc1, arc2, circle1, circle2)` matching equal radius rather than concentricity. Type `13` holds `(line1, line2, axis)` matching line-line symmetry. Type `15` holds `(point1, point2, axis)` matching point-point symmetry across `axis`. Type `18` and `19` hold `(ellipse, radius)` matching ellipse `majorRadius` and `minorRadius`. Type `22` uses two schemas: `(seedCurves, seedCurvelessPoints, seedToCopyPairs, xAmount, xMeasureType, xNeighborDistance, xAxisDirection, yAmount, yMeasureType, yNeighborDistance, yAxisDirection)` and `(elements, xAmount, xMeasureType, yAmount, yMeasureType)` where `elements[]` optionally carries `transform.translation`. Type `30` holds `(offsetPairing, offsetDistance, signFlipFlags, helpPoints)`. `ConstraintVisualMementos` and legacy `ConstraintVisuals` hold dimension label offsets; `ConstraintParameters` holds cached solver parameters. `HistorySketchConstraints` carries `expressionNodeID` references linking parametric constraints to history expression nodes.

**Need.** Build sketches exercising each remaining constraint type (horizontal/vertical point-to-point distances, concentricity, equal radii, point/line/circle symmetry, ellipse radii, rectangular/circular patterns covering both `MeasureType` modes, offsets with sign flips, periodic splines, and expression-bound dimensions), save after each edit, and compare `Constraints`, `ConstraintPointProperties`, and `HistorySketch*` tables.

### SH-04. Units, materials, colour space, and drawings

**Question.** Which `Settings` key maps `UnitKey` values and stores display units when `UISerialization` is empty, what colour space encodes `baseColor` RGB bytes, what schemas populate `MaterialDefinitions` and `MaterialTextures`, what built-in colours correspond to `0xCAFEBABE`, and what binary payloads encode populated `Paperspace*` drawing rows?

**Known.** Earlier schemas store `Settings.UISerialization` as UTF-8 JSON containing `WorkspaceKey.UnitKey` (`0`, `1`, `3`, and `4` appear alongside metric and inch-multiple `Grid.LockedDensity` values in metres; `2` is absent) and leave `UISerialization` empty or absent in newer schemas (`WorkspaceSchemaVersion >= 239`). `MaterialInstances.Properties` stores `baseColor` as `0xRRGGBBAA` with real opacity bytes below `255`, sentinel `0xCAFEBABE` for definition-backed materials, default grey `0xA0A0A4`, and float sentinel `1337.0`. `MaterialDefinitions` and `MaterialTextures` are empty where inspected. Populated drawing tables appear in `Drawings`, `DrawingViewToBodyAssociations`, `DrawingViewToNamedBodyAssociations`, `PaperspaceViews`, `PaperspaceBaseViews`, `PaperspaceProjectedViews`, and `PaperspaceTexts`.

**Need.** Save identical unit-cube parts under mm, cm, m, in, and ft in both legacy and modern releases; save a part with a mid-grey non-default colour, a translucent material, a built-in textured material, and a user-created textured material; and save a minimal drawing with one base, projected, section, and detail view.

## Temporary slice items

### SH-sketches-1. History-step construction planes and axes

**Question.** What exact parameter layouts encode `CreateCGPlaneWithFaceOffset`, `CreateCGPlaneWithMidPlane`, and other `CreateCG*` construction plane and axis steps in `HistoryTreeNodes`, and how do they connect to `HistoryNames` and `Metadata`?

**Known.** `CreateCGPlaneWithFaceOffset` stores three parameters: a face name identifier, an offset real literal in meters (`[12, [[1, 1], offset_m]]`), and a display size real literal in meters. `CreateCGPlaneWithMidPlane` stores two face name identifiers and a display size real literal in meters.

**Need.** Build offset, mid-plane, angled, and three-point construction planes and axes, save after each addition, and compare `HistoryTreeNodes`, `HistoryNames`, `HistoryNameAnchoringPoints`, and `Metadata` records.

### SH-old-1. Legacy `PlaceholderSketchCurves` and `ConstraintPoints.Type`

**Question.** What semantics do `PlaceholderSketchCurves(CurveID, SketchID)` and non-zero `ConstraintPoints.Type` values (`1`, `2`) encode in legacy typed-table workspaces?

**Known.** Rows in `PlaceholderSketchCurves` reference valid curve rows already stored in `SketchCurves`. `ConstraintPoints.Type` takes values `0`, `1`, and `2`, where `Type = 2` occurs on arc points, circle centers, and spline points and `Type = 1` occurs on a subset of line and circle endpoints.

**Need.** Build a sketch in a legacy typed-table workspace with fixed points, projected references, arcs, and splines, and inspect `PlaceholderSketchCurves` and `ConstraintPoints.Type` across edits.

### SH-items-1. Split-body disambiguation and copy instantiation

**Question:** How do split pieces sharing the same `made_of` set and copied instances from `PersistedCalls` slot 3 resolve to distinct display names, folders, and visibility rows without geometric guessing?

**Known:** `PersistedCalls` 6-slot slot 3 records `[tag, [true, sourceTag], moveOpt]` for copied instances sharing a source partition, and split operations produce multiple live tags referencing the same canonical `HistoryNames` set.

**Need:** Save a part containing one split block (with renamed halves) and one moved copy of an extruded block, then compare `PersistedCalls` slots 2–5, `HistoryNames`, `Metadata`, and `MetadataAssignments` across both halves and the copy.

### SH-items-2. Native per-face material lineage and `Type = 20` references

**Question:** How do `MetadataTypeID = 2` assignments targeting `HistoryNames` types `1`, `6`, `9`, and `20` map back to current Parasolid faces?

**Known:** Imported face material rows link through `Type 0 -> Type 11 (bodyID, identifier)`. Native face material rows anchor on `Type 1` (`callKeyPrefix`), `Type 6` (`originals`), `Type 9` (`weakName` with optional `originalCenterOfGravity`), and `Type 20` (`weakName` with `localCenters[].centerOfBBox`).

**Need:** Save a native block with one painted side face, split that face, repaint one half, and compare `HistoryNames`, `MetadataAssignments`, and `PersistedCalls` slot-2 lineage records against the resulting Parasolid face identities.

### SH-items-3. Baked versus unbaked transform boundary

**Question:** Which schema boundary determines whether `Transform` entries in `ModelerEffects` or `PersistedCalls` slot 3 remain unapplied in the stored Parasolid stream?

**Known:** In `ModelerEffects` with `BodyRevisionPartitions`, a pure translation in `ModelerEffects` is already reflected in `Block` while `Deltas` holds pre-move coordinates. In `PersistedCalls` 6-slot with `BodyRevisionBlocks`, slot-3 moves recorded after a body's last slot-2 rebuild are absent from the stored `Block` coordinates, whereas a slot-2 rebuild incorporates earlier slot-3 moves and `HistoryImportedBodies.Transform`.

**Need:** Save an identical block translated by a fixed offset in `ModelerEffects`, 3-slot `PersistedCalls`, 5-slot `PersistedCalls`, and 6-slot `PersistedCalls` (both before and after a subsequent feature rebuild), then compare decoded Parasolid bounding boxes against the recorded transform matrices.
