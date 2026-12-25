<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Shapr3D open items

### SH-01. Active body partition selection and delta replay

**Question.** How does a workspace select the active `PartitionID` set, concatenate multi-chunk rows in `BodyRevisionBlocks` and `BodyRevisionDeltas`, and resolve `Phase` and `IsDeleted` flags into the current B-rep state?

**Known.** `BodyRevisionBlocks` stores `(PartitionID, ChunkIndex, Block, Phase, IsDeleted)` with `Block` beginning with a Parasolid `TRANSMIT FILE (partition)` stream, and `BodyRevisionDeltas` stores matching `TRANSMIT FILE (deltas)` streams. Earlier schemas store `(PartitionID, Block, Deltas)` in `BodyRevisionPartitions` or bare Parasolid transmit streams in `Shapes(ShapeID, ShapeData, Hidden, ShapeName)`. `Metadata` and `MetadataAssignments` assign display names and properties to entities.

**Need.** Build a single-body block, save a `.shapr` archive and a STEP export, then modify the block with a second operation and save again. Compare `BodyRevisionBlocks`, `BodyRevisionDeltas`, `Metadata`, and `MetadataAssignments` against the STEP exports to establish active partition selection and chunk assembly.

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
