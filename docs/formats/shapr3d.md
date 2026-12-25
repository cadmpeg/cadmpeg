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

### 3.5 Topology name resolution (`HistoryNames` and cached calls)

`HistoryNames` stores `(NameID, Type, Data)` (with optional `Version`). Duplicate `(Type, Data)` rows canonicalize to the lowest `NameID`. Call records in `PersistedCalls` (three-, five-, and six-slot layouts) and `ModelerEffects` pair parallel `tags` and `name_ids` arrays with `PartitionID` entries and record partition lineage (`UsedUp` or `mark == -1` to `Changed` or `mark >= 0`).

- Type `19` (`wrappedName`) and type `18` (`nameToAnchor`) unwrap in a loop before lookup.
- Parasolid `FACE`, `EDGE`, `LOOP`, `VERTEX`, and `POINT` records carry a 32-bit big-endian `node_id` at byte offset `4`. That `node_id` matches `HistoryNames` type `11` (`{bodyID, identifier}`) and cached call tags directly. Self-tags `0` (five- and six-slot `PersistedCalls`) and `2147483647` (`ModelerEffects` and three-slot `PersistedCalls`) refer to the partition body itself.
- Type `0` (`qualifier == 4`) and type `1` (`callKeyPrefix`, `qualifier == 4`) identify step-created bodies. Type `5`, `6`, and `13` group `originals` for bodies, faces, and vertices.
- Type `7` (`neighborFaceOriginals0`, `neighborFaceOriginals1`, `originals`) identifies an edge by the unique edge shared across the two adjacent faces through `Loop` and `Fin` incidence on common active partitions.
- Type `16` encodes built-in principal planes (`3` XY with normal `(0, 0, 1)`, `4` XZ with normal `(0, 1, 0)`, `5` YZ with normal `(1, 0, 0)`) and principal axes (`0`, `1`, `2`).
- Weak names (types `8`, `9`, `10`, and `20`) carry centroid fallback data and are never matched by position or size; unresolved or ambiguous targets stay native picks with `Unresolved` resolution and `shapr3d:history.reference-unresolved`.

### 3.6 Face, edge, body, boolean, pattern, and datum operation layouts

Lengths are in metres and angles are in radians; MessagePack tag `3` encodes untyped floats in earlier revisions and tag `12` encodes unit-tagged quantities in newer revisions.

- **`OffsetFace` (`2` or `5` parameters):** `p[0]` face name list; `p[1]` signed distance (metres). Five-parameter MessagePack steps add `p[2]` mode (`0` direct offset, non-zero modes retained in `native_options`), `p[3]` integer flag, and `p[4]` reference face name list.
- **`Fillet` (`8` or `9` parameters):** `p[0]` edge or face/body boundary name list; `p[1]` and `p[2]` integer flags; `p[3]` radius (metres); `p[4]` unset or option; `p[5]` integer flag; `p[6]` and `p[7]` booleans; optional `p[8]` integer flag. Non-edge targets stay in the edge fillet set with `shapr3d:history.option-partial`.
- **`Chamfer` (`6` or `7` parameters):** `p[0]` edge name list; `p[1]` and `p[2]` reference face names; `p[3]` first distance (metres); `p[4]` unset or second distance (metres); `p[5]` equal-distance boolean; optional `p[6]` integer flag.
- **`Shell` (`2` parameters):** `p[0]` open face name list; `p[1]` signed wall thickness (metres). Positive thickness maps to `Outside` and negative to `Inside` with `shapr3d:history.option-partial`.
- **`CreateCGPlaneWithFaceOffset` (`3` parameters):** `p[0]` reference face or principal plane; `p[1]` offset (metres); `p[2]` display size (metres).
- **`CreateCGPlaneWithMidPlane` (`3` parameters):** `p[0]` and `p[1]` reference faces or planes; `p[2]` display size (metres).
- **`Align` (`5` parameters):** `p[0]` body name list; `p[1]` source frame map; `p[2]` target frame map; `p[3]` and `p[4]` optional options or fallback frame maps.
- **`Rotate` (`6` or `7` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` edges; `p[3]` axis name; `p[4]` angle (radians); `p[5]` copy flag; optional `p[6]` extra name list.
- **`Loft` (`8` parameters):** `p[0]` profile name list; `p[1]` closed flag; `p[2]` guide list; `p[3]` seam/vertex alignment map; `p[4..7]` start and end mode integers and weights.
- **`Boolean` (`7` parameters):** `p[0]` target bodies; `p[1]` tool bodies; `p[2]` operation code (`0` join/union with `p[3..6] = [false, false, false, true]`; other codes retained as `BooleanOp::Native` with `shapr3d:history.option-partial`); `p[3..6]` boolean flags.
- **`Union` (`8` parameters):** `p[0]` targets; `p[1]` tools; `p[2..5]` boolean flags; `p[6]` combined operand list used when `p[0]` and `p[1]` are empty; `p[7]` boolean flag.
- **`Subtract` (`6` parameters):** `p[0]` targets; `p[1]` tools; `p[2..5]` boolean flags.
- **`Split` (`3` parameters):** `p[0]` target bodies; `p[1]` tool bodies, planes, or faces; `p[2]` keep-tools flag.
- **`Revolve` (`4` parameters):** `p[0]` profile list; `p[1]` axis name; `p[2]` angle (radians); `p[3]` offset (metres).
- **`Scale` (`9` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` edges; `p[3]` center frame map; `p[4..6]` axis scale factors; `p[7]` uniform flag; `p[8]` copy flag.
- **`LinearPattern` (`15` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` center map; three axis runs of four slots starting at `p[3]` (`direction`, `mode`, `count`, `spacing` in metres).
- **`Sweep` (`2` parameters):** `p[0]` profile list; `p[1]` path list.
- **`Mirror` (`5` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` mirror plane name; `p[3]` keep-original flag; `p[4]` extra name list.
- **`ProjectEdge` (`2` parameters):** `p[0]` source edge list; `p[1]` target sketch or plane list.
