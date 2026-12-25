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

**Known.** `HistoryTreeNodes(HistoryTreeNodeID, HistoryTreeNodeType, Properties)` uses JSON or MessagePack payloads, DFS pre-order traversal from the type-`0` root, typed literal tags, `Settings.HistorySuppressedNodes`, and core operation layouts documented in `docs/formats/shapr3d.md` §3.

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

### SH-03. Sketch curve and constraint binary payloads

**Question.** What binary layout encodes 2D curves, points, dimensions, and geometric constraints in `SketchCurves`, `Constraints`, `ConstraintPointProperties`, and `SketchControllers`?

**Known.** `SketchControllers` stores sketch plane frames `(PlaneCenterX..Z, PlaneNormX..Z, PlaneUDirX..Z)` alongside sketch identifiers and visibility flags. `SketchCurves` and `Constraints` store binary `Data` blobs keyed by `SketchID`.

**Need.** Build a sketch containing one line, one circle, one dimension, and one perpendicular constraint, changing one value per save, and compare the `Data` blobs in `SketchCurves` and `Constraints`.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.
