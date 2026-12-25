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

**Known.** `HistoryTreeNodes(HistoryTreeNodeID, HistoryTreeNodeType, Properties)` uses JSON or MessagePack payloads, DFS pre-order traversal from the type-`0` root, typed literal tags, `Settings.HistorySuppressedNodes`, and core operation layouts documented in `docs/formats/shapr3d.md` §4.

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
