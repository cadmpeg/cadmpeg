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

### SH-04. Units, materials, colour space, and drawings

**Question.** Which `Settings` key maps `UnitKey` values and stores display units when `UISerialization` is empty, what colour space encodes `baseColor` RGB bytes, what schemas populate `MaterialDefinitions` and `MaterialTextures`, what built-in colours correspond to `0xCAFEBABE`, and what binary payloads encode populated `Paperspace*` drawing rows?

**Known.** Earlier schemas store `Settings.UISerialization` as UTF-8 JSON containing `WorkspaceKey.UnitKey` (`0`, `1`, `3`, and `4` appear alongside metric and inch-multiple `Grid.LockedDensity` values in metres; `2` is absent) and leave `UISerialization` empty or absent in newer schemas (`WorkspaceSchemaVersion >= 239`). `MaterialInstances.Properties` stores `baseColor` as `0xRRGGBBAA` with real opacity bytes below `255`, sentinel `0xCAFEBABE` for definition-backed materials, default grey `0xA0A0A4`, and float sentinel `1337.0`. `MaterialDefinitions` and `MaterialTextures` are empty where inspected. Populated drawing tables appear in `Drawings`, `DrawingViewToBodyAssociations`, `DrawingViewToNamedBodyAssociations`, `PaperspaceViews`, `PaperspaceBaseViews`, `PaperspaceProjectedViews`, and `PaperspaceTexts`.

**Need.** Save identical unit-cube parts under mm, cm, m, in, and ft in both legacy and modern releases; save a part with a mid-grey non-default colour, a translucent material, a built-in textured material, and a user-created textured material; and save a minimal drawing with one base, projected, section, and detail view.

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
