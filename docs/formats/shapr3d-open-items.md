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

### SH-03. Sketch curve and constraint binary payloads

**Question.** What binary layout encodes 2D curves, points, dimensions, and geometric constraints in `SketchCurves`, `Constraints`, `ConstraintPointProperties`, and `SketchControllers`?

**Known.** `SketchControllers` stores sketch plane frames `(PlaneCenterX..Z, PlaneNormX..Z, PlaneUDirX..Z)` alongside sketch identifiers and visibility flags. `SketchCurves` and `Constraints` store binary `Data` blobs keyed by `SketchID`.

**Need.** Build a sketch containing one line, one circle, one dimension, and one perpendicular constraint, changing one value per save, and compare the `Data` blobs in `SketchCurves` and `Constraints`.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.
