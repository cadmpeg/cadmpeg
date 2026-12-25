<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Shapr3D `.shapr` format specification

## 1. Container

A Shapr3D `.shapr` file is either a ZIP archive or a raw SQLite 3 database.

- **ZIP archive:**
  - `workspace` (required): a SQLite 3 database compressed with Deflate (or stored verbatim). Its first 16 bytes carry the SQLite 3 signature `SQLite format 3\0`, followed by the 100-byte SQLite 3 database header.
  - `.metadata` (optional): a UTF-8 JSON object compressed with Deflate (or stored verbatim) carrying project synchronization fields:
    - `remoteID` (string): UUID of the remote project record.
    - `revisionID` (integer): monotonic project revision number.
    - `changeSeqNo` or `localChangeCount` (integer): change sequence counter.
- **Raw SQLite 3 database (earliest schemas):** the file itself begins with `SQLite format 3\0` and holds `Settings` alongside at least one Shapr3D workspace table.

SQLite write/read version bytes may indicate rollback journal (`1`/`1`) or WAL (`2`/`2`).

## 2. Workspace SQLite schema

The `workspace` SQLite 3 database stores its catalog in `sqlite_master` rooted at page 1.

### 2.1 `Settings`

The `Settings` table stores key-value rows in one of two column layouts:

- Two-column layout: `(SettingName, SettingValue)`.
- Three-column layout: `(RowID, SettingName, SettingValue)`.

Keys stored in `Settings` include:

- `SchemaVersion` (integer): workspace schema version number (for example `3`, `10`, `34000`, `156000`, `220000`, `294000`, `308000`).
- `WorkspaceSchemaVersion` (integer, newer schemas): incremental workspace schema counter (for example `259`, `270`).
- `HistoryVersion` (integer, newer schemas): parametric history schema counter (for example `93`, `100`).
- `Create_ParasolidVersion` and `Latest_ParasolidVersion` (text or UTF-8 blob): Parasolid kernel version strings.
- `Create_DCMVersion` and `Latest_DCMVersion` (text or UTF-8 blob): 2D/3D constraint solver version strings.
- `Persistence_ProjectVersion` (integer): persisted project schema version.

### 2.2 Body geometry storage

Body B-rep payloads are Parasolid neutral-binary transmit streams (`PS\x00\x00...`) stored in meters (converted to millimeters on transfer). Readers select the first populated layout in priority order:

1. **Chunked revision tables (`BodyRevisionBlocks`, `BodyRevisionDeltas`).**
   - `BodyRevisionBlocks(PartitionID, ChunkIndex, Block, Phase, IsDeleted)` stores partition transmit chunks (`TRANSMIT FILE (partition)`). `Phase` encodes `0` (new), `1` (in-progress), and `2` (stable); `IsDeleted` is a logical deletion flag. Chunks are assembled in ascending contiguous `ChunkIndex` order starting at `0`.
   - `BodyRevisionDeltas(PartitionID, ChunkIndex, Delta, Phase, IsDeleted)` stores matching delta transmit chunks (`TRANSMIT FILE (deltas)`). A paired delta stream is checked for a complete backward-only main line whose current mark has no sibling or following branch mark; non-tip or malformed delta streams report `shapr3d:body.delta-unverified`.
2. **Single-blob partition table (`BodyRevisionPartitions`).**
   - Newer layout: `(PartitionID, Block, Deltas, Phase, IsDeleted)`. Deleted rows set `IsDeleted = 1` with null `Block` and `Deltas`. Live rows may carry `Phase = 0` or `Phase = 2` depending on schema revision. A partition whose framed primary records hold only metadata nodes (`WORLD`, `ATTRIB_DEF`, `ATT_DEF_ID`, `LIST`, `POINTER_LIS_BLOCK`, `FIELD_NAMES`, `KEY`) represents an emptied (deleted-in-history) partition and produces no body.
   - Earlier layout: `(PartitionID, Block, Deltas)` without `Phase` or `IsDeleted`. Consumed or deleted partitions are identified from the type-0 root order in `HistoryTreeNodes` joined to `PersistedCalls` (three-slot `[0, [0], [true, [[[pid, mark], ...], ...]]]`) or `ModelerEffects` (`[[[pid, mark], ...], ...]`), where `mark == -1` marks removal and any other mark restores the partition. `HistoryTreeNodes` type-0 root `Properties` stores either JSON `{"children":[...]}` or MessagePack `[[...]]` / `["<root>", [...]]`.
3. **Legacy shape table (`Shapes`).**
   - Schemas are `(ShapeID, ShapeData, Hidden, ShapeName)`, `(RowID, ShapeID, ShapeData, Hidden, ShapeName)`, and earliest `(ShapeID, ShapeData, ShapeGroupID)`.
   - `Hidden` maps directly to body visibility. Earlier `Shapes` transmit streams declare a nonzero `user_fields` trailer word count (16 words, 64 bytes per node); zero trailers are stripped before framing, while nonzero trailers report `shapr3d:body.partial`.
4. **Imported body fallback (`HistoryImportedBodies`, `HistoryImportedPrototypes`).**
   - Used only when the three tables above are all absent or empty.
   - Older layout: `HistoryImportedBodies(ImportedBodyID, BodyData)`.
   - Newer layout: `HistoryImportedBodies(ImportedBodyID, ImportedPrototypeID, Transform)` joined to `HistoryImportedPrototypes(ImportedPrototypeID, BodyData)`, where `Transform` is a MessagePack 16-element column-major 4x4 affine matrix with translations in meters.

### 2.3 Construction geometry

`ConstructionGeometryPlanes` and `ConstructionGeometryLines` store construction geometry outside the solid body tables and are not emitted as solid bodies.

### 2.4 History, sketches, and metadata

- Parametric history tables: `HistoryTreeNodes`, `PersistedCalls`, `ModelerEffects`, `HistoryFolders`, `HistoryNames`, `HistoryNameAnchoringPoints`, `HistoryImportedBodies`, `HistoryImportedPrototypes`, `HistorySketchConstraints`, `HistorySketchDescriptorOrder`, `HistorySketchPointCoincidences`, `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`. Binary payloads in `HistoryTreeNodes`, `PersistedCalls`, and `ModelerEffects` use MessagePack framing (with JSON in earlier `HistoryTreeNodes` roots).
- Sketch and constraint tables: `SketchControllers`, `SketchCurves`, `Constraints`, `ConstraintPointProperties`, `ConstraintVisualMementos`, `ConstructionSketches`, `StandaloneConstraintPoints`, `Symbols`.
- Item metadata and appearance tables: `Metadata`, `MetadataAssignments`, `MaterialInstances`, `MaterialDefinitions`, `MaterialTextures`, `VisualEnvironmentInstances`.
- Drawing tables: `Drawings`, `DrawingViewToBodyAssociations`, and `Paperspace*` tables.
