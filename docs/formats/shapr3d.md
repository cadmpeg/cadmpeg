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

`ConstructionGeometryPlanes` and `ConstructionGeometryLines` store construction geometry outside the solid body tables and are not emitted as solid bodies; see §3.4 for their datum layout.

### 2.4 History, sketches, and metadata

- Parametric history tables: `HistoryTreeNodes`, `PersistedCalls`, `ModelerEffects`, `HistoryFolders`, `HistoryNames`, `HistoryNameAnchoringPoints`, `HistoryImportedBodies`, `HistoryImportedPrototypes`, `HistorySketchConstraints`, `HistorySketchDescriptorOrder`, `HistorySketchPointCoincidences`, `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`. Binary payloads in `HistoryTreeNodes`, `PersistedCalls`, and `ModelerEffects` use MessagePack framing in newer schemas and UTF-8 JSON with base64 little-endian typed literals in intermediate schemas.
- Sketch and constraint tables: `SketchControllers`, `SketchCurves`, `Constraints`, `ConstraintPointProperties`, `ConstraintVisualMementos`, `ConstructionSketches`, `StandaloneConstraintPoints`, `Symbols`.
- Item metadata and appearance tables: `Metadata`, `MetadataAssignments`, `MaterialInstances`, `MaterialDefinitions`, `MaterialTextures`, `VisualEnvironmentInstances`.
- Drawing tables: `Drawings`, `DrawingViewToBodyAssociations`, and `Paperspace*` tables.

## 3. Sketches, constraints, and construction geometry

All sketch coordinates, radii, distances, plane origins, and display sizes are stored in **meters** (independent of `Settings.UISerialization.WorkspaceKey.UnitKey`). All angles are stored in **radians**.

### 3.1 `SketchControllers`

`SketchControllers` stores one row per sketch with columns `(SketchID, Name, IsHidden, OrderInList, PlaneCenterX..Z, PlaneNormX..Z, PlaneUDirX..Z)`.

- `SketchID` is an integer in history-enabled workspaces and a 32-byte ASCII hex UUID blob in earlier workspaces.
- The sketch plane frame has origin `(PlaneCenterX, PlaneCenterY, PlaneCenterZ)`, z axis `normalize(PlaneNormX, PlaneNormY, PlaneNormZ)`, x axis orthonormalized from `(PlaneUDirX, PlaneUDirY, PlaneUDirZ)` perpendicular to z, and right-handed y axis `z × x`.
- `IsHidden` stores `0` (visible) or `1` (hidden). `OrderInList` is not reliable as creation order; creation order lives in the history tree.
- In history-enabled workspaces, each `MaterializeSketchPlane` step links 1:1 to a `SketchControllers` row through parameter 0 tagged integer `[10, SketchID]`.

### 3.2 `SketchCurves` and `ConstructionSketches`

Two layouts exist:

1. **JSON layout (`SketchCurves.Data`):** columns `(CurveID, SketchID, Data, IsMissingReference)` (plus optional `ManagedCurveType` in newer schemas). `CurveID` is a 32-byte hex UUID string in pre-history workspaces and an integer in history workspaces. Point objects carry `{"id", "x", "y"}` in meters.
   - Type `0` — Line: `start`, `end`.
   - Type `1` — Circular arc: `center`, `start`, `end`, swept counterclockwise from `start` to `end` in the right-handed sketch frame.
   - Type `2` — Circle: `center`, `radius`.
   - Type `3` — Control-point NURBS: `controlPoints`, `degree`, `knots` (distinct strictly increasing values), `multiplicities` (each in `1..=degree+1`), `weights` (positive values matching `controlPoints`, or `[]` for polynomial), `periodic`. Every control point `id` (including interior control points) is a valid target for point constraints and coincidences. Periodic curves unroll to open knot vectors by wrapping the first `degree` poles and extending knots by `last - first`.
   - Type `4` — Fit spline: `interpolatingPoints`, `controlPointPositions`, `derivativeVectors` (each `{"x", "y", "forced"}`), `parametrization`, `knots`, `multiplicities`, `weights`, `degree`, `periodic`.
   - Type `5` — Full ellipse: `center`, `direction`, `majorRadius`, `minorRadius`. When `majorRadius < minorRadius`, swapping radii and rotating `direction` by a quarter turn counterclockwise yields the major-first ellipse form.
2. **Legacy typed-table layout (`SketchCurves.CurveType`, without `Data`):** joins `SketchCurves(CurveID, SketchID, CurveType)` to `SketchLines(LineID, StartPointID, EndPointID)`, `SketchArcs(ArcID, StartPointID, MidPointID, EndPointID, CenterPointID)`, `SketchCircles(CircleID, CenterPointID, StartPointID)`, and `SketchSplines(SplineID, SplineData)` (with `SketchSplinePoints(SplineID, PointID, PointIndexInSpline)`), referencing `ConstraintPoints(PointID, SketchID, XPosition, YPosition)`. Legacy arcs are oriented counterclockwise from `start` to `end` through `mid` (swapping `start` and `end` when `ccw(start, mid) > ccw(start, end)`).

`ConstructionSketches(SketchID, ConstructionCurves)` stores JSON `{"elements": [{"id": <CurveID>}, ...]}` listing curves marked as construction geometry.

### 3.3 `ConstraintPointProperties`, `StandaloneConstraintPoints`, `Symbols`, and `Constraints`

- `ConstraintPointProperties(SketchID, Data)` stores JSON `{"locked": [<PointID>...], "groups": [{"id", "points": [<PointID>...], "isBroken": bool}]}`. Non-broken groups encode transitive point coincidence. `locked` lists fixed point IDs.
- `StandaloneConstraintPoints(PointID, SketchID, Data, Type)` stores standalone point records (`Data = {"x", "y"}` in meters); entries at `(0, 0)` reference the sketch plane origin.
- `Symbols(SymbolID, SketchID, Data)` stores compound sketch symbols (for example rectangle symbols with `type: 0`, `lines`, `center: {"id", "x", "y"}`, `subtype`). The `center.id` point is a valid reference target for coincidences and constraints.
- `Constraints(ConstraintID, SketchID, Data, IsBroken)` stores JSON objects discriminated by integer `type`. Settled type numbers:
  - Type `2`: Circle radius (`circle`, `radius` in meters).
  - Type `3`: Point-to-point distance (`point1`, `point2`, `distance` in meters, `distanceType = 2` for Euclidean aligned distance).
  - Type `5`: Point on curve (`point`, `curve`, optional `curveParam`).
  - Type `6`: Parallel lines (`line1`, `line2`).
  - Type `7`: Perpendicular lines (`line1`, `line2`).
  - Type `8`: Horizontal/vertical line (`line`, `axis`: `0` horizontal, `1` vertical).
  - Type `12`: Midpoint (`line`, `point`).
  - Type `16`: Line-to-line distance (`line1`, `line2`, `distance` in meters).
  - Type `17`: Arc sweep angle (`arc`, `angle` in radians, counterclockwise).
  - Type `21`: Unified radius (`curve`, `radius` in meters).

### 3.4 Legacy construction geometry

Pre-history workspaces store standalone datums in:

- `ConstructionGeometryPlanes(GeometryID, Name, IsHidden, CenterX/Y/ZPosition, NormalX/Y/ZValue, Size, OrderInList[, ReferenceX/Y/ZValue])`. Positions and `Size` are in meters.
- `ConstructionGeometryLines(GeometryID, Name, IsHidden, StartX/Y/ZPosition, VectorX/Y/Z, OrderInList)`. Start position and direction vector are in meters.

## 4. Modeling history (`HistoryTreeNodes`)

`HistoryTreeNodes` stores `(HistoryTreeNodeID, HistoryTreeNodeType, Properties)`. Each workspace uses one encoding for `Properties`: UTF-8 JSON when the payload starts with `{`, or MessagePack otherwise.

Step order follows depth-first pre-order traversal from the type-`0` root node, because `HistoryTreeNodeID` order does not match display order. `Settings.HistorySuppressedNodes` stores a JSON object `{"nodes":[...]}` listing suppressed step node identifiers.

### 4.1 Node types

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

### 4.2 Literal value tags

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

### 4.3 Core modeling operation layouts

- **`MaterializeSketchPlane` (`3` or `4` parameters):** `p[0]` is `SketchID`; `p[1]` is the support plane (`Unset` or `NameID`); `p[2]` is a type-`1` node carrying constraint expression wrappers; optional `p[3]` lists projected or referenced topology names.
- **`Extrude` (`8`, `10`, `14`, or `15` parameters):** `p[0]` is the profile name list (type-`3` profiles carry `fins` and optional `finsOfInnerLoops`); `p[1]` is signed distance (metres, variable reference, or expression node); `p[2]` is draft angle (radians); `p[3]` is an optional context body list; `p[4]` is an integer flag; `p[5]` is the operation mode (`0` new body, `1` union, `3` subtract); `p[6]` is the target body name list. The `10`-parameter and larger layouts add `p[8]` (`bool`) and `p[9]` (`i32` symmetric flag, where `1` applies `p[1]` on each side). The `14`- and `15`-parameter layouts add `p[10]` (origin/limit mode: `0` from profile plane, `1` start offset in `p[11]`, `2` to-face target in `p[12]`), `p[13]` (length), and optional `p[14]` (`Unset`).
- **`MaterializeImportedBodies` (`1` parameter):** `p[0]` lists `ImportedBodyID` values.
- **`Delete` (`1` parameter):** `p[0]` lists target `NameID` values (bodies, faces, or edges).
- **`Transform` (`6` parameters):** `p[0]` lists bodies, `p[1]` lists faces, `p[2]` lists edges, `p[3]` is the start frame map, `p[4]` is the end frame map, and `p[5]` is the `copy` boolean.

### 4.4 Expression operations

Type-`2` expression nodes appear in parameter slots and inside type-`6` wrappers:

- `ArithmeticBinaryOperation`: `p[0]` operator code (`0` add, `1` subtract, `2` multiply, `3` divide), `p[1]` left operand, `p[2]` right operand.
- `ArithmeticNegate`: `p[0]` operand.
- `ApplyUnit`: `p[0]` dimensionless operand, `p[1]` unit code (`0` millimetres).
