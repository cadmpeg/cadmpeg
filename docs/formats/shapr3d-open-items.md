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

### SH-03. Unsettled sketch constraint types, auxiliary sketch tables, and legacy constraint tables

**Question.** What exact operand rules, sign conventions, and semantics govern JSON constraint types `0`, `1`, `4`, `9`, `10`, `11`, `13`, `18`, `19`, `22`, `30`, and any other type numbers, non-aligned `distanceType` values (`0`, `1`) on type `3`, periodic type-`3` NURBS unrolling, driven-dimension or expression fields, `HistorySketch*` / `HistoryManagedSketch*` / `ConstraintVisualMementos` / `SketchCurveSuccessors` / `SketchCurveProperties` payloads, and legacy schema typed `Constraint*` tables?

**Known.** `SketchControllers` plane frames, JSON curve types `0`–`5`, legacy typed curve tables, `ConstraintPointProperties` coincidence groups and `locked` point IDs, `StandaloneConstraintPoints` origin entries, `Symbols.Data.center` points, and JSON constraint types `2`, `3` (`distanceType = 2`), `5`, `6`, `7`, `8`, `12`, `16`, `17`, and `21` are recorded in `shapr3d.md` §3. Type `10` holds `(arc1, arc2, circle1, circle2)` matching equal radius rather than concentricity. Type `13` holds `(line1, line2, axis)` matching line-line symmetry. Type `18` and `19` hold `(ellipse, radius)` matching ellipse `majorRadius` and `minorRadius`. Type `22` holds `(elements, xAmount, xMeasureType, yAmount, yMeasureType)`. Type `30` holds `(offsetPairing, offsetDistance, signFlipFlags, helpPoints)`.

**Need.** Build sketches exercising each remaining constraint type (angle with reversed endpoints, point-to-line distance, equal lines/radii, tangent with shared points, symmetric points/lines, ellipse radii, rectangular/circular patterns, offsets, horizontal/vertical point-to-point distances, periodic splines, and driven or expression-bound dimensions), save after each edit, and compare `Constraints`, `ConstraintPointProperties`, and `HistorySketch*` tables.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.

## Temporary slice items

### SH-sketches-1. History-step construction planes and axes

**Question.** What exact parameter layouts encode `CreateCGPlaneWithFaceOffset`, `CreateCGPlaneWithMidPlane`, and other `CreateCG*` construction plane and axis steps in `HistoryTreeNodes`, and how do they connect to `HistoryNames` and `Metadata`?

**Known.** `CreateCGPlaneWithFaceOffset` stores three parameters: a face name identifier, an offset real literal in meters (`[12, [[1, 1], offset_m]]`), and a display size real literal in meters. `CreateCGPlaneWithMidPlane` stores two face name identifiers and a display size real literal in meters.

**Need.** Build offset, mid-plane, angled, and three-point construction planes and axes, save after each addition, and compare `HistoryTreeNodes`, `HistoryNames`, `HistoryNameAnchoringPoints`, and `Metadata` records.
