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

### SH-02. MessagePack schemas for `HistoryTreeNodes` and `PersistedCalls`

**Question.** What MessagePack record types and field positions encode feature operations, operands, parameters, suppression state, and persistent topology names in `HistoryTreeNodes`, `PersistedCalls`, and `HistoryNames`?

**Known.** `HistoryTreeNodes` rows carry `(NodeID, Type, Data)` where `Data` is a MessagePack array. The root node carries `<root>` followed by child node identifiers, and operation nodes carry display labels and operation names such as `MaterializeSketchPlane`. `Settings` stores `HistorySuppressedNodes` as JSON (`{"nodes":[...]}`).

**Need.** Build a part with one sketch and one extrude, save, then vary one dimension and add a fillet, saving after each edit. Compare the MessagePack arrays in `HistoryTreeNodes` and `PersistedCalls` across edits to establish node type tags and operand layouts.

### SH-03. Unsettled sketch constraint types and auxiliary sketch tables

**Question.** What exact operand rules, sign conventions, and semantics govern JSON constraint types `10`, `13`, `15`, `18`, `19`, `22`, `30`, and any other type numbers, non-aligned `distanceType` values (`0`, `1`) on type `3`, legacy `ConstraintConcentricCirclesOrArcs` / `ConstraintEqualRadiusCirclesOrArcs` / `ConstraintSymmetry*` tables, periodic type-`3` NURBS unrolling, parametric `expressionNodeID` bindings inside `HistorySketchConstraints`, and `HistorySketch*` / `HistoryManagedSketch*` / `SketchCurveSuccessors` / `SketchCurveProperties` payloads?

**Known.** `SketchControllers` plane frames, JSON curve types `0`–`5`, legacy typed curve tables, `ConstraintPointProperties` coincidence groups and `locked` point IDs, `StandaloneConstraintPoints` origin entries, `Symbols.Data.center` points, JSON constraint types `0`, `1`, `2`, `3` (`distanceType = 2`), `4`, `5`, `6`, `7`, `8`, `9`, `11`, `12`, `16`, `17`, and `21`, and the corresponding legacy typed constraint tables are recorded in `shapr3d.md` §3. Type `10` holds `(arc1, arc2, circle1, circle2)` matching equal radius rather than concentricity. Type `13` holds `(line1, line2, axis)` matching line-line symmetry. Type `15` holds `(point1, point2, axis)` matching point-point symmetry across `axis`. Type `18` and `19` hold `(ellipse, radius)` matching ellipse `majorRadius` and `minorRadius`. Type `22` uses two schemas: `(seedCurves, seedCurvelessPoints, seedToCopyPairs, xAmount, xMeasureType, xNeighborDistance, xAxisDirection, yAmount, yMeasureType, yNeighborDistance, yAxisDirection)` and `(elements, xAmount, xMeasureType, yAmount, yMeasureType)` where `elements[]` optionally carries `transform.translation`. Type `30` holds `(offsetPairing, offsetDistance, signFlipFlags, helpPoints)`. `ConstraintVisualMementos` and legacy `ConstraintVisuals` hold dimension label offsets; `ConstraintParameters` holds cached solver parameters. `HistorySketchConstraints` carries `expressionNodeID` references linking parametric constraints to history expression nodes.

**Need.** Build sketches exercising each remaining constraint type (horizontal/vertical point-to-point distances, concentricity, equal radii, point/line/circle symmetry, ellipse radii, rectangular/circular patterns covering both `MeasureType` modes, offsets with sign flips, periodic splines, and expression-bound dimensions), save after each edit, and compare `Constraints`, `ConstraintPointProperties`, and `HistorySketch*` tables.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.

## Temporary slice items

### SH-sketches-1. History-step construction planes and axes

**Question.** What exact parameter layouts encode `CreateCGPlaneWithFaceOffset`, `CreateCGPlaneWithMidPlane`, and other `CreateCG*` construction plane and axis steps in `HistoryTreeNodes`, and how do they connect to `HistoryNames` and `Metadata`?

**Known.** `CreateCGPlaneWithFaceOffset` stores three parameters: a face name identifier, an offset real literal in meters (`[12, [[1, 1], offset_m]]`), and a display size real literal in meters. `CreateCGPlaneWithMidPlane` stores two face name identifiers and a display size real literal in meters.

**Need.** Build offset, mid-plane, angled, and three-point construction planes and axes, save after each addition, and compare `HistoryTreeNodes`, `HistoryNames`, `HistoryNameAnchoringPoints`, and `Metadata` records.

### SH-old-1. Legacy `PlaceholderSketchCurves` and `ConstraintPoints.Type`

**Question.** What semantics do `PlaceholderSketchCurves(CurveID, SketchID)` and non-zero `ConstraintPoints.Type` values (`1`, `2`) encode in legacy typed-table workspaces?

**Known.** Rows in `PlaceholderSketchCurves` reference valid curve rows already stored in `SketchCurves`. `ConstraintPoints.Type` takes values `0`, `1`, and `2`, where `Type = 2` occurs on arc points, circle centers, and spline points and `Type = 1` occurs on a subset of line and circle endpoints.

**Need.** Build a sketch in a legacy typed-table workspace with fixed points, projected references, arcs, and splines, and inspect `PlaceholderSketchCurves` and `ConstraintPoints.Type` across edits.
