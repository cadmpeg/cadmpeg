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

- Parametric history tables: `HistoryTreeNodes`, `PersistedCalls`, `ModelerEffects`, `HistoryFolders`, `HistoryNames`, `HistoryNameAnchoringPoints`, `HistoryImportedBodies`, `HistoryImportedPrototypes`, `HistorySketchConstraints`, `HistorySketchDescriptorOrder`, `HistorySketchPointCoincidences`, `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`.
- Sketch and constraint tables: `SketchControllers`, `SketchCurves`, `Constraints`, `ConstraintPointProperties`, `ConstraintVisualMementos`, `ConstructionSketches`, `StandaloneConstraintPoints`, `Symbols`.
- Item metadata and appearance tables: `Metadata`, `MetadataAssignments`, `MaterialInstances`, `MaterialDefinitions`, `MaterialTextures`, `VisualEnvironmentInstances`.
- Drawing tables: `Drawings`, `DrawingViewToBodyAssociations`, and `Paperspace*` tables.

## 3. Modeling history (`HistoryTreeNodes`)

`HistoryTreeNodes` stores `(HistoryTreeNodeID, HistoryTreeNodeType, Properties)`. Each workspace uses one encoding for `Properties`: UTF-8 JSON when the payload starts with `{`, or MessagePack otherwise.

Step order follows depth-first pre-order traversal from the type-`0` root node, because `HistoryTreeNodeID` order does not match display order. `Settings.HistorySuppressedNodes` stores a JSON object `{"nodes":[...]}` listing suppressed step node identifiers.

### 3.1 Node types

| Type | Role | JSON `Properties` | MessagePack `Properties` |
| ---: | --- | --- | --- |
| `0` | Root list | `{"children":[ids]}` | `[[ids]]` or `["<root>",[ids]]` |
| `1` | Nested node list | `{"children":[ids]}` | `[[ids]]` |
| `2` | Step or expression op | `{"version":i,"stepName":s,"functionName":s,"parameters":[ids]}` | `[ver, stepName, opName, [ids]]` or `[ver1, ver2, stepName, opName, [ids]]` |
| `3` | Literal value | `{"literalValue":"<base64>"}` | `[[[tag, payload]]]` or `[[[0]]]` |
| `4` | Variable definition | — | `[name, kind, valueNodeId]` |
| `5` | Variable reference | — | `[name]` |
| `6` | Expression wrapper | — | `[kind, targetNodeId]` |

Type-`0` children contain both modeling steps (`type 2`) and variable definitions (`type 4`). Type-`1` children hold type-`6` wrappers inside `MaterializeSketchPlane`.

### 3.2 Literal value tags

JSON literals decode from RFC 4648 base64 into a little-endian `u32` tag followed by its payload. Floating-point lengths are in metres and angles are in radians.

| Tag | Meaning | Payload |
| ---: | --- | --- |
| `0` | List | `u64` count, then `count` nested literals |
| `1` | Boolean | `u8` (`0` or `1`) |
| `3` | Floating-point value | `f64` (metres, radians, or dimensionless by slot) |
| `4` | Integer | `i32` |
| `5` | Topology name reference | `u64` (`HistoryNames.NameID`) |
| `6` | Unset | empty |
| `7` | Sketch reference | `u64` (`SketchControllers.SketchID`) |
| `8` | 3D vector or position | three `f64` values (metres) |
| `9` | Imported body reference | `u64` (`HistoryImportedBodies.ImportedBodyID`) |
| `10` | Map | `u64` count, then `count` pairs of (`u64` byte length, UTF-8 key, nested literal) |

MessagePack literals wrap each value as `[[[tag, payload]]]` at node root and `[[tag, payload]]` inside list and map containers.

| Tag | Meaning | Payload |
| ---: | --- | --- |
| `0` | Unset | none |
| `1` | Boolean | `bool` |
| `2` | Integer | signed integer |
| `3` | Floating-point value | untyped `f64` (earlier schema revisions) |
| `4` | Map | flat array `[key, [[val]], ...]` |
| `5` | 3D vector or position | `[x, y, z]` (metres) |
| `6` | Plane frame | `[origin, normal, u]` (metres) |
| `7` | Topology name reference | `u64` (`HistoryNames.NameID`) |
| `9` | List | array of wrapped literals `[[tag, ...]]` |
| `10` | Sketch reference | `u64` (`SketchControllers.SketchID`) |
| `11` | Imported body reference | `u64` (`HistoryImportedBodies.ImportedBodyID`) |
| `12` | Quantity | `[[kind, power], f64]` where `(0, 0)` is dimensionless, `(1, 1)` is metres, and `(2, 1)` is radians |

### 3.3 Core modeling operation layouts

- **`MaterializeSketchPlane` (`3` or `4` parameters):** `p[0]` is `SketchID`; `p[1]` is the support plane (`Unset` or `NameID`); `p[2]` is a type-`1` node carrying constraint expression wrappers; optional `p[3]` lists projected or referenced topology names.
- **`Extrude` (`8`, `10`, `14`, or `15` parameters):** `p[0]` is the profile name list (type-`3` profiles carry `fins` and optional `finsOfInnerLoops`); `p[1]` is signed distance (metres, variable reference, or expression node); `p[2]` is draft angle (radians); `p[3]` is an optional context body list; `p[4]` is an integer flag; `p[5]` is the operation mode (`0` new body, `1` union, `3` subtract); `p[6]` is the target body name list. The `10`-parameter and larger layouts add `p[8]` (`bool`) and `p[9]` (`i32` symmetric flag, where `1` applies `p[1]` on each side). The `14`- and `15`-parameter layouts add `p[10]` (origin/limit mode: `0` from profile plane, `1` start offset in `p[11]`, `2` to-face target in `p[12]`), `p[13]` (length), and optional `p[14]` (`Unset`).
- **`MaterializeImportedBodies` (`1` parameter):** `p[0]` lists `ImportedBodyID` values.
- **`Delete` (`1` parameter):** `p[0]` lists target `NameID` values (bodies, faces, or edges).
- **`Transform` (`6` parameters):** `p[0]` lists bodies, `p[1]` lists faces, `p[2]` lists edges, `p[3]` is the start frame map, `p[4]` is the end frame map, and `p[5]` is the `copy` boolean.

### 3.4 Expression operations

Type-`2` expression nodes appear in parameter slots and inside type-`6` wrappers:

- `ArithmeticBinaryOperation`: `p[0]` operator code (`0` add, `1` subtract, `2` multiply, `3` divide), `p[1]` left operand, `p[2]` right operand.
- `ArithmeticNegate`: `p[0]` operand.
- `ApplyUnit`: `p[0]` dimensionless operand, `p[1]` unit code (`0` millimetres).
