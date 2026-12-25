<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Shapr3D open items

### SH-01. Active body partition selection and delta replay

**Question.** How does a workspace select the active `PartitionID` set, concatenate multi-chunk rows in `BodyRevisionBlocks` and `BodyRevisionDeltas`, and resolve `Phase` and `IsDeleted` flags into the current B-rep state?

**Known.** `BodyRevisionBlocks` stores `(PartitionID, ChunkIndex, Block, Phase, IsDeleted)` with `Block` beginning with a Parasolid `TRANSMIT FILE (partition)` stream, and `BodyRevisionDeltas` stores matching `TRANSMIT FILE (deltas)` streams. Earlier schemas store `(PartitionID, Block, Deltas)` in `BodyRevisionPartitions` or bare Parasolid transmit streams in `Shapes(ShapeID, ShapeData, Hidden, ShapeName)`. `Metadata` and `MetadataAssignments` assign display names and properties to entities.

**Need.** Build a single-body block, save a `.shapr` archive and a STEP export, then modify the block with a second operation and save again. Compare `BodyRevisionBlocks`, `BodyRevisionDeltas`, `Metadata`, and `MetadataAssignments` against the STEP exports to establish active partition selection and chunk assembly.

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

### SH-03. Sketch curve and constraint binary payloads

**Question.** What binary layout encodes 2D curves, points, dimensions, and geometric constraints in `SketchCurves`, `Constraints`, `ConstraintPointProperties`, and `SketchControllers`?

**Known.** `SketchControllers` stores sketch plane frames `(PlaneCenterX..Z, PlaneNormX..Z, PlaneUDirX..Z)` alongside sketch identifiers and visibility flags. `SketchCurves` and `Constraints` store binary `Data` blobs keyed by `SketchID`.

**Need.** Build a sketch containing one line, one circle, one dimension, and one perpendicular constraint, changing one value per save, and compare the `Data` blobs in `SketchCurves` and `Constraints`.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.
