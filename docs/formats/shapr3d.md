<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Shapr3D `.shapr` format specification

## 1. Container

A Shapr3D `.shapr` file is a ZIP archive.

- `workspace` (required): a SQLite 3 database compressed with Deflate (or stored verbatim). Its first 16 bytes carry the SQLite 3 signature `SQLite format 3\0`, followed by the 100-byte SQLite 3 database header.
- `.metadata` (optional): a UTF-8 JSON object compressed with Deflate (or stored verbatim) carrying project synchronization fields:
  - `remoteID` (string): UUID of the remote project record.
  - `revisionID` (integer): monotonic project revision number.
  - `changeSeqNo` or `localChangeCount` (integer): change sequence counter.

## 2. Workspace SQLite schema

The `workspace` SQLite 3 database stores its catalog in `sqlite_master` rooted at page 1.

### 2.1 `Settings`

The `Settings` table stores key-value rows in one of two column layouts:

- Two-column layout: `(SettingName, SettingValue)`.
- Three-column layout: `(RowID, SettingName, SettingValue)`.

Keys stored in `Settings` include:

- `SchemaVersion` (integer): workspace schema version number (for example `34000`, `156000`, `220000`, `294000`, `308000`).
- `WorkspaceSchemaVersion` (integer, newer schemas): incremental workspace schema counter (for example `259`, `270`).
- `HistoryVersion` (integer, newer schemas): parametric history schema counter (for example `93`, `100`).
- `Create_ParasolidVersion` and `Latest_ParasolidVersion` (text or UTF-8 blob): Parasolid kernel version strings.
- `Create_DCMVersion` and `Latest_DCMVersion` (text or UTF-8 blob): 2D/3D constraint solver version strings.
- `Persistence_ProjectVersion` (integer): persisted project schema version.

### 2.2 Body geometry storage

Body B-rep payloads are Parasolid neutral-binary transmit streams (`PS\x00\x00...`) stored in one of three schema layouts:

1. **Chunked revision tables (`BodyRevisionBlocks`, `BodyRevisionDeltas`).**
   - `BodyRevisionBlocks(PartitionID, ChunkIndex, Block, Phase, IsDeleted)` stores partition transmit chunks (`TRANSMIT FILE (partition)`). `Phase` encodes `0` (new), `1` (in-progress), and `2` (stable); `IsDeleted` is a logical deletion flag.
   - `BodyRevisionDeltas(PartitionID, ChunkIndex, Delta, Phase, IsDeleted)` stores delta transmit chunks (`TRANSMIT FILE (deltas)`).
2. **Single-blob partition table (`BodyRevisionPartitions`).**
   - `BodyRevisionPartitions(PartitionID, Block, Deltas)` stores one partition transmit blob and one delta transmit blob per partition.
3. **Legacy shape table (`Shapes`).**
   - `Shapes(ShapeID, ShapeData, Hidden, ShapeName)` stores one bare Parasolid transmit stream (`TRANSMIT FILE`) per shape.

### 2.3 History, sketches, and metadata

- Parametric history tables: `HistoryTreeNodes`, `PersistedCalls`, `ModelerEffects`, `HistoryFolders`, `HistoryNames`, `HistoryNameAnchoringPoints`, `HistoryImportedBodies`, `HistoryImportedPrototypes`, `HistorySketchConstraints`, `HistorySketchDescriptorOrder`, `HistorySketchPointCoincidences`, `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`. Binary payloads in `HistoryTreeNodes`, `ModelerEffects`, and `PersistedCalls` use MessagePack framing in newer schemas; earlier history schemas store JSON objects in `HistoryTreeNodes` and MessagePack payloads in `ModelerEffects`.
- Sketch and constraint tables: `SketchControllers`, `SketchCurves`, `Constraints`, `ConstraintPointProperties`, `ConstraintVisualMementos`, `ConstructionSketches`, `StandaloneConstraintPoints`, `Symbols`.
- Item metadata and appearance tables: `Metadata`, `MetadataAssignments`, `MaterialInstances`, `MaterialDefinitions`, `MaterialTextures`, `VisualEnvironmentInstances`.
- Drawing tables: `Drawings`, `DrawingNameRemapping`, `DrawingViewToBodyAssociations` (or `DrawingViewToNamedBodyAssociations`), and `Paperspace*` tables store drawing definitions, view-to-body links, sheet views, and annotations when a workspace contains drawings.

## 3. Items, names, folders, materials, and placement

### 3.1 `HistoryNames`

`HistoryNames(NameID, Type, Data[, Version])` stores persistent topology name records whose `Data` column is a UTF-8 JSON object:

- `Type = 0`: topology created by a step call (`callKey: {nodeID, entropy}`, `qualifier`, optional `sourceTopologyNames`). `qualifier = 4` denotes a whole body; other qualifiers denote faces or lower topology.
- `Type = 1`: step-output wildcard (`callKeyPrefix: {nodeID, entropyPrefix}`, `qualifier`).
- `Type = 5`: body union wrapper (`originals: [NameID, ...]`).
- `Type = 6`: face originals wrapper (`originals: [NameID, ...]`).
- `Type = 8`: weak name wrapper (`weakName: NameID`).
- `Type = 9`: weak face reference with optional `originalCenterOfGravity: {x, y, z}` (metres).
- `Type = 11`: imported topology reference (`bodyID`, `identifier`). A null or absent `identifier` denotes a whole imported body (`HistoryImportedBodies.ImportedBodyID`); an integer `identifier` denotes an imported face.
- `Type = 18`: anchored metadata target (`callKey`, `nameToAnchor: NameID`).
- `Type = 19`: wrapper around another name (`wrappedName: NameID`, `kind`). Both `kind = 0` (body name anchors) and `kind = 1` (material anchors) occur and are unwrapped iteratively.
- `Type = 20`: split-face reference (`weakName`, `localCenters: [{weakFaceName, centerOfBBox: {x, y, z}}]`, metres).

Older workspaces repeat identical `(Type, Data)` rows under distinct `NameID` values. Canonicalizing each duplicate group iteratively to the lowest `NameID` reconciles references stored under different IDs.

An imported body's canonical name normalizes `Type = 0` (`qualifier = 4`, single `sourceTopologyNames` entry referencing a whole-body `Type = 11` row) to that `Type = 11` `NameID`.

### 3.2 `Metadata` and `MetadataAssignments`

`Metadata(MetadataID, MetadataTypeID, Data)` stores item property rows:

- `MetadataTypeID = 0`: UTF-8 display name.
- `MetadataTypeID = 1`: visibility flag encoded as ASCII `"0"` (visible) or `"1"` (hidden).
- `MetadataTypeID = 2`: ASCII integer text referencing `MaterialInstances.InstanceID`.
- `MetadataTypeID = 3`: empty payload serving as the item handle referenced by `HistoryFolders` entries with `"type": 6`.

`MetadataAssignments(NameID, MetadataID)` binds `Metadata` rows to `HistoryNames` rows of `Type = 18`. When multiple rows of the same `MetadataTypeID` target the same canonical body name set, the highest `MetadataID` is the latest assignment.

### 3.3 Cached call records (`ModelerEffects` and `PersistedCalls`)

Both tables store MessagePack keys `[nodeID, [callIndex]]` and MessagePack payloads:

- **`ModelerEffects` (4-slot array):** `[partitions, frames, records, tail]`. `partitions` lists `[PartitionID, mark]` pairs; `mark = -1` marks a deleted partition. `records` lists `[index, before, after, tags, nameIDs, ...]` where `nameIDs[0]` names the body for `partitions[index]`. Step transforms in `ModelerEffects` are applied directly in `BodyRevisionPartitions.Block`.
- **`PersistedCalls` (3-slot array):** `[0, [0], [true, [partitions, frames, records, ...]]]`, using the same inner partition and record arrays without a tag-to-entry table.
- **`PersistedCalls` (5-slot array):** `[0, [0], [true, [frames, entries, tags]], slot3, slot4]`.
- **`PersistedCalls` (6-slot array):** `[0, [0], modified, placements, forked, created]`.
  - Slot 2 (`modified`): `[true, [frames, entries, tags]]`, where `entries` lists `[PartitionID, [true, [before, after, dTags, dNames, ..., lineage]]]` and `tags` lists `[tag, entryIndex, ...]`. `after = [false]` marks a consumed body; `dTags`/`dNames` maps tag `0` to the body's own `NameID`; `lineage` records `[0, localTags, [[otherEntryIndex, otherTags], ...]]`.
  - Slot 3 (`placements`): `[true, [matrices, [[tag, copyOpt, moveOpt], ...]]]`. Each matrix is a 16-element column-major 4×4 transform in metres. A `moveOpt` entry `[true, matrixIndex]` records a transform applied after the body's last slot-2 rebuild; a rebuild in slot 2 resets the pending transform to identity. A `copyOpt` entry `[true, sourceTag]` creates a copied instance sharing the source partition; an entry with both options `[false]` removes the tag.
  - Slot 4 (`forked`): `[true, [[[tag, oldPartitionID, newPartitionID, ...], ...]]]` assigns a copy-on-write partition to an existing tag.
  - Slot 5 (`created`): `[true, [[[firstID, PartitionID, field2, tag], ...]]]`. For `MaterializeImportedBodies`, `firstID` is `HistoryImportedBodies.ImportedBodyID`. `field2` varies across releases and is not a constant tag.

`HistoryImportedBodies` holds `(ImportedBodyID, BodyData)` in earlier schemas and `(ImportedBodyID, ImportedPrototypeID, Transform)` in newer schemas. `Transform` is a MessagePack array of 16 IEEE-754 doubles encoding a column-major rigid 4×4 matrix in metres.

### 3.4 Folder trees

Item browser folders live in one of three layouts:

- `HistoryFolders(FolderID, FolderName, Hidden, NamedChildren)`: `NamedChildren` is UTF-8 JSON `{"elements": [{"id": ..., "type": <int>}]}` with `type = 0` (subfolder `FolderID`), `type = 2` (sketch ID), and `type = 6` (`MetadataID` of a `MetadataTypeID = 3` row).
- `Folders(FolderID, FolderName, Hidden, FolderElements)`: same JSON envelope with `type = 0` (subfolder), `type = 1` (legacy `Shapes.ShapeID`), `type = 2` (sketch), `type = 4` (construction element), and `type = 5` (image). Workspaces in the transition range populate both `Folders` and `HistoryFolders`.
- `ShapeGroups(ShapeGroupID, ShapeGroupName, Hidden, OrderInList)`: flat ordered groups linked by `Shapes.ShapeGroupID`.

In `HistoryFolders` and `Folders`, the single row with `FolderName = "root"` roots the tree. Effective folder visibility multiplies `!Hidden` along the ancestor chain.

### 3.5 Materials and colours

`MaterialInstances(InstanceID, [DefinitionID,] Properties)` stores material properties in either form:

- UTF-8 JSON object containing `baseColor`, optional `transmission`, `ior`, `roughnessScale`, `scale`, `autoRotation`, and `manualRotation`.
- Seven-element MessagePack array `[baseColor, transmission, ior, roughnessScale, scale, autoRotation, manualRotation]`.

`baseColor` is a 32-bit unsigned integer packed as big-endian `0xRRGGBBAA`, with opacity in the low byte. Two sentinel values occur:

- `0xCAFEBABE`: placeholder indicating the appearance takes its base colour from `MaterialDefinitions` or a built-in material definition.
- `0xA0A0A4` (RGB bits): default neutral grey.

The float value `1337.0` in `transmission`, `ior`, `roughnessScale`, or `scale` marks an unset property.

Parasolid transmit streams in `Shapes` and `BodyRevisionPartitions` may also carry `SDL/TYSA_COLOUR` attributes on whole bodies and faces.

### 3.6 Legacy `Shapes`

In `Shapes`, `ShapeName`, `Hidden`, and `ShapeGroupID` are optional schema columns. Workspaces using `ShapeGroups` omit `ShapeName` and `Hidden` and link each shape to a group via `ShapeGroupID`.

### 3.7 Display units

In earlier workspaces, `Settings.UISerialization` holds a UTF-8 JSON object whose `WorkspaceKey.UnitKey` integer identifies the display length unit (`Grid.LockedDensity` is stored in metres). Newer workspaces leave `Settings.UISerialization` empty or absent.
