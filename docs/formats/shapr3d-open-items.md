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

### SH-03. Sketch curve and constraint binary payloads

**Question.** What binary layout encodes 2D curves, points, dimensions, and geometric constraints in `SketchCurves`, `Constraints`, `ConstraintPointProperties`, and `SketchControllers`?

**Known.** `SketchControllers` stores sketch plane frames `(PlaneCenterX..Z, PlaneNormX..Z, PlaneUDirX..Z)` alongside sketch identifiers and visibility flags. `SketchCurves` and `Constraints` store binary `Data` blobs keyed by `SketchID`.

**Need.** Build a sketch containing one line, one circle, one dimension, and one perpendicular constraint, changing one value per save, and compare the `Data` blobs in `SketchCurves` and `Constraints`.

### SH-04. Units, materials, and drawings

**Question.** Which `Settings`, `UISerialization`, `MaterialInstances`, and `Paperspace*` fields define document units, per-body materials, and drawing views?

**Known.** `Settings.UISerialization` stores a JSON object containing `WorkspaceKey.UnitKey` in earlier schemas and is empty in newer schemas. `MaterialInstances` stores `(InstanceID, DefinitionID, Properties)`.

**Need.** Save identical unit-cube models under millimeter and inch unit settings and with distinct body materials, then compare `Settings`, `Metadata`, `MetadataAssignments`, and `MaterialInstances`.
