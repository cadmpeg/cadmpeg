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

`shapr3d/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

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
   - `BodyRevisionBlocks(PartitionID, ChunkIndex, Block, Phase, IsDeleted)` stores partition transmit chunks (`TRANSMIT FILE (partition)`). `Phase` encodes `0` (new), `1` (in-progress), and `2` (stable); `IsDeleted` is a logical deletion flag. Chunks are assembled in ascending contiguous `ChunkIndex` order starting at `0`. Partitions whose final `PersistedCalls` or `ModelerEffects` state leaves no live instance referencing them (after `after = [false]`, slot-3 tag removal, `mark == -1`, creation, and fork events) are omitted from the model even when `IsDeleted = 0`; their source rows remain intact in the archive tables.
   - `BodyRevisionDeltas(PartitionID, ChunkIndex, Delta, Phase, IsDeleted)` stores matching delta transmit chunks (`TRANSMIT FILE (deltas)`). Paired delta streams are backward-only main lines whose `current_pmark` links (`first_following`, `next_sibling`, `prev_sibling`) or ancestor off-line links may name marks omitted from the stream. A paired delta stream whose framing is incomplete or whose backward main line is invalid (for example, carrying a forward delta, a cycle, or an absent preceding mark) reports `shapr3d:body.delta-unverified`.
2. **Single-blob partition table (`BodyRevisionPartitions`).**
   - Newer layout: `(PartitionID, Block, Deltas, Phase, IsDeleted)`. Deleted rows set `IsDeleted = 1` with null `Block` and `Deltas` and supersede lower-phase rows for the same `PartitionID`. Live rows may carry `Phase = 0` or `Phase = 2` depending on schema revision. A partition whose framed primary records hold only metadata nodes (`WORLD`, `ATTRIB_DEF`, `ATT_DEF_ID`, `LIST`, `POINTER_LIS_BLOCK`, `FIELD_NAMES`, `KEY`) represents an emptied (deleted-in-history) partition and produces no body. Consumed or removed partitions with no remaining live instance in `PersistedCalls` (three-, five-, or six-slot) or `ModelerEffects` are likewise omitted from the model even when `IsDeleted = 0`.
   - Earlier layout: `(PartitionID, Block, Deltas)` without `Phase` or `IsDeleted`. Consumed or deleted partitions are identified from the type-0 root order in `HistoryTreeNodes` joined to `PersistedCalls` (three-, five-, or six-slot; see §4.3) or `ModelerEffects` (§4.3), where `mark == -1` or `after = [false]` marks removal and any other mark or `after = [true, ...]` restores the partition. `HistoryTreeNodes` type-0 root `Properties` stores either JSON `{"children":[...]}` or MessagePack `[[...]]` / `["<root>", [...]]`.
   - Wireframe-only partitions (such as a standalone closed periodic `B_CURVE` edge with two null-loop opposite-sense partner `FIN`s) transfer as wire bodies through the shared Parasolid reader.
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

- Parametric history tables: `HistoryTreeNodes` (UTF-8 JSON with base64 little-endian typed literals or MessagePack; see §5), `PersistedCalls` and `ModelerEffects` (MessagePack; see §4.3), `HistoryFolders` (§4.4), `HistoryNames` and `HistoryNameAnchoringPoints` (§4.1), `HistoryImportedBodies` and `HistoryImportedPrototypes` (§2.2), and history-managed sketch tables (§3.3).
- Sketch and constraint tables: `SketchControllers`, `SketchCurves`, `Constraints`, `ConstraintPointProperties`, `ConstraintVisualMementos`, `ConstructionSketches`, `StandaloneConstraintPoints`, `Symbols`, and legacy typed curve, point, constraint, parameter, and visual tables (§3).
- Item metadata and appearance tables: `Metadata`, `MetadataAssignments`, `Folders`, `ShapeGroups`, `MaterialInstances`, `MaterialDefinitions`, `MaterialTextures`, and `VisualEnvironmentInstances` (§4).
- Drawing tables: `Drawings`, `DrawingNameRemapping`, `DrawingViewToBodyAssociations` (or `DrawingViewToNamedBodyAssociations`), and `Paperspace*` tables store drawing definitions, view-to-body links, sheet views, and annotations when a workspace contains drawings.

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
   - Type `4` — Fit spline: `interpolatingPoints`, `controlPointPositions`, `derivativeVectors` (each `{"x", "y", "forced"}`, holding knot-parameter derivatives in meters per unit parameter; the decoder keeps the unit tangent direction and omits the magnitude with `shapr3d:sketch.spline-magnitude-omitted`), `parametrization`, `knots`, `multiplicities`, `weights`, `degree`, `periodic`.
   - Type `5` — Full ellipse: `center`, `direction`, `majorRadius`, `minorRadius`. When `majorRadius < minorRadius`, swapping radii and rotating `direction` by a quarter turn counterclockwise yields the major-first ellipse form.
2. **Legacy typed-table layout (`SketchCurves.CurveType`, without `Data`):** joins `SketchCurves(CurveID, SketchID, CurveType)` to `SketchLines(LineID, StartPointID, EndPointID)`, `SketchArcs(ArcID, StartPointID, MidPointID, EndPointID, CenterPointID)`, `SketchCircles(CircleID, CenterPointID, StartPointID)`, and `SketchSplines(SplineID, SplineData)` (with `SketchSplinePoints(SplineID, PointID, PointIndexInSpline)`), referencing `ConstraintPoints(PointID, SketchID, XPosition, YPosition)`. Legacy arcs are oriented counterclockwise from `start` to `end` through `mid` (swapping `start` and `end` when `ccw(start, mid) > ccw(start, end)`).

`ConstructionSketches(SketchID, ConstructionCurves)` stores JSON `{"elements": [{"id": <CurveID>}, ...]}` listing curves marked as construction geometry.

### 3.3 `ConstraintPointProperties`, `StandaloneConstraintPoints`, `Symbols`, and `Constraints`

- `ConstraintPointProperties(SketchID, Data)` stores JSON `{"locked": [<PointID>...], "groups": [{"id", "points": [<PointID>...], "isBroken": bool}]}`. Non-broken groups encode transitive point coincidence. `locked` lists fixed point IDs.
- `StandaloneConstraintPoints(PointID, SketchID, Data, Type)` stores standalone point records (`Data = {"x", "y"}` in meters); entries at `(0, 0)` reference the sketch plane origin.
- `Symbols(SymbolID, SketchID, Data)` stores compound sketch symbols (for example rectangle symbols with `type: 0`, `lines`, `center: {"id", "x", "y"}`, `subtype`). The `center.id` point is a valid reference target for coincidences and constraints.
- `Constraints(ConstraintID, SketchID, Data, IsBroken)` stores JSON objects discriminated by integer `type`. Settled type numbers:
  - Type `0`: Angle between lines (`curve1`, `curve2`, `p1End`, `p2End`, optional `hasShared`, `angle` in radians). `p1End`/`p2End` select the direction pointing inward from the start (`false`) or end (`true`); the angle is measured counterclockwise from the first selected direction to the second.
  - Type `1`: Arc radius (`arc`, `radius` in meters; shares radius semantics with types `2` and `21`).
  - Type `2`: Circle radius (`circle`, `radius` in meters).
  - Type `3`: Point-to-point distance (`point1`, `point2`, `distance` in meters, `distanceType = 2` for Euclidean aligned distance).
  - Type `4`: Point-to-line distance (`point`, `line`, `distance` in meters).
  - Type `5`: Point on curve (`point`, `curve`, optional `curveParam`).
  - Type `6`: Parallel lines (`line1`, `line2`).
  - Type `7`: Perpendicular lines (`line1`, `line2`).
  - Type `8`: Horizontal/vertical line (`line`, `axis`: `0` horizontal, `1` vertical).
  - Type `9`: Equal length lines (`line1`, `line2`).
  - Type `11`: Tangent (`curve1`, `curve2`, optional `curveParam1`/`curveParam2` endpoint parameters `0.0`/`1.0`, or optional `sharedPoint1`/`sharedPoint2` endpoint identifiers).
  - Type `12`: Midpoint (`line`, `point`).
  - Type `16`: Line-to-line distance (`line1`, `line2`, `distance` in meters).
  - Type `17`: Arc sweep angle (`arc`, `angle` in radians, counterclockwise).
  - Type `21`: Unified radius for circles and arcs (`curve`, `radius` in meters).
- Legacy typed constraint tables (present alongside `SketchCurves.CurveType`, sharing `ConstraintPoints`):
  - `ConstraintAngleBetweenCurves(ConstraintID, SketchID, CurveID1, CurveID2, PointOfCurve1IsEndPoint, PointOfCurve2IsEndPoint, Angle)` (angle in radians; matches JSON type `0`).
  - `ConstraintArcRadius(ConstraintID, SketchID, ArcID, Radius)` and `ConstraintCircleRadius(ConstraintID, SketchID, CircleID, Radius)` (radius in meters; match JSON types `1`, `2`, `21`).
  - `ConstraintDistanceBetweenPointAndLine(ConstraintID, SketchID, LineID, PointID, Distance)` (matches JSON type `4`).
  - `ConstraintDistanceBetweenPoints(ConstraintID, SketchID, PointID1, PointID2, Distance, TypeOfConstraint)` (`TypeOfConstraint = 2` matches JSON type `3` aligned Euclidean distance). A row whose `TypeOfConstraint` does not read is read as `2`, with `shapr3d:sketch.row-unreadable`.
  - `ConstraintEqualLengthLines(ConstraintID, SketchID, Line1ID, Line2ID)` (matches JSON type `9`).
  - `ConstraintHorizontalOrVerticalLine(ConstraintID, SketchID, LineID, Type)` (`0` horizontal, `1` vertical; matches JSON type `8`).
  - `ConstraintMidpointOnLine(ConstraintID, SketchID, LineID, PointID)` (matches JSON type `12`).
  - `ConstraintParallelLine(ConstraintID, SketchID, Line1ID, Line2ID)` and `ConstraintPerpendicularLine(ConstraintID, SketchID, Line1ID, Line2ID)` (match JSON types `6`, `7`).
  - `ConstraintPointOnArc(ConstraintID, SketchID, CircleID, PointID)` (the arc foreign-key column is named `CircleID`), `ConstraintPointOnCircle`, `ConstraintPointOnLine`, and `ConstraintPointOnSpline` (match JSON type `5`).
  - `ConstraintTangentArcOrCircle`, `ConstraintTangentLineAndArcOrCircle`, `ConstraintTangentLineAndLine`, and `ConstraintTangentSplineOnCurve(ConstraintID, SketchID, Curve1ID, Curve2ID, PointID)` (match JSON type `11`).
  - `ConstraintConcentricCirclesOrArcs`, `ConstraintEqualRadiusCirclesOrArcs`, `ConstraintSymmetryArcOrCircle`, `ConstraintSymmetryLineLine`, and `ConstraintSymmetryPointPoint` are retained as native sketch relations.
  - `ConstraintParameters` stores cached solver parameter values (referenced by `SketchArcs.{RadiusID,StartAngleID,EndAngleID}`), and `ConstraintVisuals` stores display label offsets `(LabelOffsetX, LabelOffsetY)`.
  - Legacy tables whose semantics are unsettled (`ConstraintAngleBetweenCurves`, `ConstraintDistanceBetweenPointAndLine`, `ConstraintEqualLengthLines`, `ConstraintMidpointOnLine`, `ConstraintParallelLine`, `ConstraintPointOnArc`, `ConstraintTangentLineAndLine`, `ConstraintTangentSplineOnCurve`) emit `shapr3d:sketch.constraint-unverified` when a row decodes to a neutral relation.
- An end flag or a `distanceType` that does not read takes `false` or `2`, and a tangent contact that names no sketch point is not stated. Each of these cases gets `shapr3d:sketch.row-unreadable`.
- Auxiliary sketch tables:
  - `ConstraintVisualMementos(ConstraintID, SketchID, Data)` stores display label offsets (`offsetX`, `offsetY`, optional `offsetRelativeTo`).
  - `HistorySketchConstraints` carries constraint descriptors (including parametric `expressionNodeID` links); `HistorySketchDescriptorOrder` stores descriptor order; `HistorySketchPointCoincidences` stores coincidence descriptors; `SketchPatternCurveTracking` tracks patterned curves against their constraint descriptor.
  - `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`, `MaterializedCurveNameToCurveID`, `MaterializedPointNameToPointID`, `MissingReferenceNamesToCurves`, `BrokenCurveIDToSourceName`, and `SketchCurveSuccessors` store persistent-name, external-anchor, and curve-lineage references for parametric history.
  - `SketchCurveProperties` and `ConstraintsToMissingReferencePoints` define optional extension tables.

### 3.4 Legacy construction geometry

Pre-history workspaces store standalone datums in:

- `ConstructionGeometryPlanes(GeometryID, Name, IsHidden, CenterX/Y/ZPosition, NormalX/Y/ZValue, Size, OrderInList[, ReferenceX/Y/ZValue])`. Positions and `Size` are in meters.
- `ConstructionGeometryLines(GeometryID, Name, IsHidden, StartX/Y/ZPosition, VectorX/Y/Z, OrderInList)`. Start position and direction vector are in meters.

## 4. Items, names, folders, materials, and placement

### 4.1 `HistoryNames`

`HistoryNames(NameID, Type, Data[, Version])` stores persistent topology name records whose `Data` column is a UTF-8 JSON object:

- `Type = 0`: topology created by a step call (`callKey: {nodeID, entropy}`, `qualifier`, optional `sourceTopologyNames`). `qualifier = 4` denotes a whole body; other qualifiers denote faces or lower topology.
- `Type = 1`: step-output wildcard (`callKeyPrefix: {nodeID, entropyPrefix}`, `qualifier`).
- `Type = 5`: body union wrapper (`originals: [NameID, ...]`).
- `Type = 6`: face originals wrapper (`originals: [NameID, ...]`).
- `Type = 7`: edge reference identified by adjacent face sets (`neighborFaceOriginals0`, `neighborFaceOriginals1`, `originals`).
- `Type = 8`: weak name wrapper (`weakName: NameID`).
- `Type = 9`: weak face reference with optional `originalCenterOfGravity: {x, y, z}` (meters).
- `Type = 10`: weak topology reference without exact Parasolid `node_id` binding.
- `Type = 11`: imported topology reference (`bodyID`, `identifier`). A null or absent `identifier` denotes a whole imported body (`HistoryImportedBodies.ImportedBodyID`); an integer `identifier` denotes an imported face, edge, or vertex matching the 32-bit `node_id` field stored in the Parasolid record.
- `Type = 13`: vertex originals wrapper (`originals: [NameID, ...]`).
- `Type = 16`: built-in principal plane (`3` XY with normal `(0, 0, 1)`, `4` XZ with normal `(0, 1, 0)`, `5` YZ with normal `(1, 0, 0)`) or principal axis (`0`, `1`, `2`).
- `Type = 18`: anchored metadata target (`callKey`, `nameToAnchor: NameID`).
- `Type = 19`: wrapper around another name (`wrappedName: NameID`, `kind`). Both `kind = 0` (body name anchors) and `kind = 1` (material anchors) occur alongside history-step wrappers and are unwrapped iteratively.
- `Type = 20`: split-face reference (`weakName`, `localCenters: [{weakFaceName, centerOfBBox: {x, y, z}}]`, meters).

Older workspaces repeat identical `(Type, Data)` rows under distinct `NameID` values. Canonicalizing each duplicate group iteratively to the lowest `NameID` reconciles references stored under different IDs.

An imported body's canonical name normalizes `Type = 0` (`qualifier = 4`, single `sourceTopologyNames` entry referencing a whole-body `Type = 11` row) to that `Type = 11` `NameID`.

### 4.2 `Metadata` and `MetadataAssignments`

`Metadata(MetadataID, MetadataTypeID, Data)` stores item property rows:

- `MetadataTypeID = 0`: UTF-8 display name.
- `MetadataTypeID = 1`: visibility flag encoded as ASCII `"0"` (visible) or `"1"` (hidden).
- `MetadataTypeID = 2`: ASCII integer text referencing `MaterialInstances.InstanceID`.
- `MetadataTypeID = 3`: empty payload serving as the item handle referenced by `HistoryFolders` entries with `"type": 6`.

`MetadataAssignments(NameID, MetadataID)` binds `Metadata` rows to `HistoryNames` rows of `Type = 18`. When multiple rows of the same `MetadataTypeID` target the same canonical body name set, the highest `MetadataID` is the latest assignment.

### 4.3 Cached call records (`ModelerEffects` and `PersistedCalls`)

Both tables store MessagePack keys `[nodeID, [callIndex]]` and MessagePack payloads. The body self-tag is `2147483647` in `ModelerEffects` and three-slot `PersistedCalls`, and `0` in five- and six-slot `PersistedCalls`.

- **`ModelerEffects` (4-slot array):** `[partitions, frames, records, tail]`. `partitions` lists `[PartitionID, mark]` pairs; `mark = -1` marks a deleted partition. `records` lists `[index, before, after, tags, nameIDs, ...]` where `nameIDs[0]` names the body for `partitions[index]`. Step transforms in `ModelerEffects` are applied directly in `BodyRevisionPartitions.Block`.
- **`PersistedCalls` (3-slot array):** `[0, [0], [true, [partitions, frames, records, ...]]]`, using the same inner partition and record arrays without a tag-to-entry table.
- **`PersistedCalls` (5-slot array):** `[0, slot1, [true, [frames, entries, tags]], slot3, slot4]`.
- **`PersistedCalls` (6-slot array):** `[0, slot1, modified, placements, forked, created]`.
  - Slot 1 holds `[0]` or a plane frame `[5, [origin, normal, u]]`.
  - Slot 2 (`modified`): `[true, [frames, entries, tags]]`, where `entries` lists `[PartitionID, [true, [before, after, dTags, dNames, ..., lineage]]]` and `tags` lists `[tag, entryIndex, ...]`. `after = [false]` marks a consumed body; `dTags`/`dNames` maps self-tag `0` to the body's own `NameID`; `lineage` records `[0, localTags, [[otherEntryIndex, otherTags], ...]]`.
  - Slot 3 (`placements`): `[true, [matrices, [[tag, copyOpt, moveOpt], ...]]]`. Each matrix is a 16-element column-major 4×4 rigid transform in meters. A `moveOpt` entry `[true, matrixIndex]` records a transform applied after the body's last slot-2 rebuild; a rebuild in slot 2 resets the pending transform to identity. A `copyOpt` entry `[true, sourceTag]` creates a copied instance sharing the source partition (with its own `Type = 0`, `qualifier = 4` row in `HistoryNames` when present); an entry with both options `[false]` removes `tag`, and the partition stays live while at least one other live tag references it.
  - Slot 4 (`forked`): `[true, [[[tag, oldPartitionID, newPartitionID, ...], ...]]]` assigns a copy-on-write partition to an existing tag.
  - Slot 5 (`created`): `[true, [[[firstID, PartitionID, field2, tag], ...]]]`. For `MaterializeImportedBodies`, `firstID` is `HistoryImportedBodies.ImportedBodyID`. `field2` varies across releases and is not a constant tag. Multiple live tags may share one stored `PartitionID` with distinct placements, names, folders, colors, and visibility rows.

### 4.4 Folder trees

Item browser folders live in one of three layouts:

- `HistoryFolders(FolderID, FolderName, Hidden, NamedChildren)`: `NamedChildren` is UTF-8 JSON `{"elements": [{"id": ..., "type": <int>}]}` with `type = 0` (subfolder `FolderID`), `type = 2` (sketch ID), and `type = 6` (`MetadataID` of a `MetadataTypeID = 3` row).
- `Folders(FolderID, FolderName, Hidden, FolderElements)`: same JSON envelope with `type = 0` (subfolder), `type = 1` (legacy `Shapes.ShapeID`), `type = 2` (sketch), `type = 4` (construction element), and `type = 5` (image). Workspaces in the transition range populate both `Folders` and `HistoryFolders`.
- `ShapeGroups(ShapeGroupID, ShapeGroupName, Hidden, OrderInList)`: flat ordered groups linked by `Shapes.ShapeGroupID`.

In `HistoryFolders` and `Folders`, the single row with `FolderName = "root"` roots the tree. Effective folder visibility multiplies `!Hidden` along the ancestor chain.

### 4.5 Materials and colors

`MaterialInstances(InstanceID, [DefinitionID,] Properties)` stores material properties in either form:

- UTF-8 JSON object containing `baseColor`, optional `transmission`, `ior`, `roughnessScale`, `scale`, `autoRotation`, and `manualRotation`.
- Seven-element MessagePack array `[baseColor, transmission, ior, roughnessScale, scale, autoRotation, manualRotation]`.

`baseColor` is a 32-bit unsigned integer packed as big-endian `0xRRGGBBAA`, with opacity in the low byte. Two sentinel values occur:

- `0xCAFEBABE`: placeholder indicating the appearance takes its base color from `MaterialDefinitions` or a built-in material definition.
- `0xA0A0A4` (RGB bits): default neutral grey.

The float value `1337.0` in `transmission`, `ior`, `roughnessScale`, or `scale` marks an unset property.

Parasolid transmit streams in `Shapes`, `BodyRevisionPartitions`, `BodyRevisionBlocks`, and `HistoryImportedBodies` / `HistoryImportedPrototypes` may also carry `SDL/TYSA_COLOUR` and `SDL/TYSA_NAME` attributes on bodies and faces, as well as `SDL/TYSA_TRANSLUCENCY` and application attributes. The decoder attaches these through the shared Parasolid attribute transfer into `ir.model.attributes`, body/face names, and body/face colors, while omitting literal `"NONE"` placeholder values from `face.name` (keeping the raw `SDL/TYSA_NAME` record in `ir.model.attributes`). Explicit Shapr3D `Metadata`, `Shapes.ShapeName`, and `MaterialInstances` values take precedence; `0xA0A0A4`, `0xCAFEBABE`, and rows without a readable `baseColor` leave `SDL/TYSA_COLOUR` intact, and empty or absent names leave `SDL/TYSA_NAME` intact.

### 4.6 Legacy `Shapes`

In `Shapes`, `ShapeName`, `Hidden`, and `ShapeGroupID` are optional schema columns. Workspaces using `ShapeGroups` omit `ShapeName` and `Hidden` and link each shape to a group via `ShapeGroupID`.

### 4.7 Display units

In earlier workspaces, `Settings.UISerialization` holds a UTF-8 JSON object whose `WorkspaceKey.UnitKey` integer identifies the display length unit (`Grid.LockedDensity` is stored in meters). Newer workspaces leave `Settings.UISerialization` empty or absent. A value that is not JSON, or whose `WorkspaceKey.UnitKey` is not a known integer unit code, states no display unit, and `shapr3d:document.units-unreadable` reports it.

## 5. Modeling history (`HistoryTreeNodes`)

`HistoryTreeNodes` stores `(HistoryTreeNodeID, HistoryTreeNodeType, Properties)`. Each workspace uses one encoding for `Properties`: UTF-8 JSON when the payload starts with `{`, or MessagePack otherwise.

Step order follows depth-first pre-order traversal from the type-`0` root node, because `HistoryTreeNodeID` order does not match display order. `Settings.HistorySuppressedNodes` stores a JSON object `{"nodes":[...]}` listing suppressed step node identifiers. A value that does not read in full gives `shapr3d:history.tree-incomplete`.

### 5.1 Node types

| Type | Role | JSON `Properties` | MessagePack `Properties` |
| ---: | --- | --- | --- |
| `0` | Root list | `{"children":[ids]}` | `[[ids]]` or `["<root>",[ids]]` |
| `1` | Nested node list | `{"children":[ids]}` | `[[ids]]` |
| `2` | Step or expression op | `{"version":i,"stepName":s,"functionName":s,"parameters":[ids]}` | `[ver, stepName, opName, [ids]]` or `[ver1, ver2, stepName, opName, [ids]]` |
| `3` | Literal value | `{"literalValue":"<base64>"}` | `[[[tag, payload]]]` or `[[[0]]]` |
| `4` | Variable definition | — | `[name, kind, valueNodeId]` |
| `5` | Variable reference | — | `[name]` |
| `6` | Expression wrapper | — | `[kind, targetNodeId]` |
| `7` | Group node | — | optional name string and `[childIds]` |

Type-`0` children contain both modeling steps (`type 2`) and variable definitions (`type 4`). Type-`1` children hold type-`6` wrappers inside `MaterializeSketchPlane`.

### 5.2 Literal value tags

JSON literals decode from RFC 4648 base64 into a little-endian `u32` tag followed by its payload. Floating-point lengths are in meters and angles are in radians.

| Tag | Meaning | Payload |
| ---: | --- | --- |
| `0` | List | `u64` count, then `count` nested literals |
| `1` | Boolean | `u8` (`0` or `1`) |
| `3` | Floating-point value | `f64` (meters, radians, or dimensionless by slot) |
| `4` | Integer | `i32` |
| `5` | Topology name reference | `u64` (`HistoryNames.NameID`) |
| `6` | Unset | empty |
| `7` | Sketch reference | `u64` (`SketchControllers.SketchID`) |
| `8` | 3D vector or position | three `f64` values (meters) |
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
| `5` | 3D vector or position | `[x, y, z]` (meters) |
| `6` | Plane frame | `[origin, normal, u]` (meters) |
| `7` | Topology name reference | `u64` (`HistoryNames.NameID`) |
| `9` | List | array of wrapped literals `[[tag, ...]]` |
| `10` | Sketch reference | `u64` (`SketchControllers.SketchID`) |
| `11` | Imported body reference | `u64` (`HistoryImportedBodies.ImportedBodyID`) |
| `12` | Quantity | `[[kind, power], f64]` where `(0, 0)` is dimensionless, `(1, 1)` is meters, and `(2, 1)` is radians |

### 5.3 Core modeling operation layouts

- **`MaterializeSketchPlane` (`3` or `4` parameters):** `p[0]` is `SketchID`; `p[1]` is the support plane (`Unset` or `NameID`); `p[2]` is a type-`1` node carrying constraint expression wrappers; optional `p[3]` lists projected or referenced topology names.
- **`Extrude` (`8`, `10`, `14`, or `15` parameters):** `p[0]` is the profile name list (type-`3` profiles carry `fins` and optional `finsOfInnerLoops`); `p[1]` is signed distance (meters, variable reference, or expression node; negative values extrude along the reversed sketch plane normal); `p[2]` is draft angle (radians); `p[3]` is an optional context body list; `p[4]` is an integer flag; `p[5]` is the operation mode (`0` new body, `1` union, `3` subtract); `p[6]` is the target body name list. The `10`-parameter and larger layouts add `p[8]` (`bool`) and `p[9]` (`i32` symmetric flag, where `1` maps to a symmetric span and emits `shapr3d:history.extrude-option-partial` because per-side versus total measure is unsettled). The `14`- and `15`-parameter layouts add `p[10]` (origin/limit mode: `0` from profile plane, `1` start offset in `p[11]`, `2` to-face target in `p[12]`), `p[13]` (length), and optional `p[14]` (`Unset`).
- **`MaterializeImportedBodies` (`1` parameter):** `p[0]` lists `ImportedBodyID` values.
- **`Delete` (`1` parameter):** `p[0]` lists target `NameID` values (bodies, faces, or edges). `DeleteFaces` emits `shapr3d:history.option-partial` for face-delete mapping and healing.
- **`Transform` (`6` parameters):** `p[0]` lists bodies, `p[1]` lists faces, `p[2]` lists edges, `p[3]` is the start frame map, `p[4]` is the end frame map, and `p[5]` is the `copy` boolean.

### 5.4 Expression operations

Type-`2` expression nodes appear in parameter slots and inside type-`6` wrappers:

- `ArithmeticBinaryOperation`: `p[0]` operator code (`0` add, `1` subtract, `2` multiply, `3` divide), `p[1]` left operand, `p[2]` right operand.
- `ArithmeticNegate`: `p[0]` operand.
- `ApplyUnit`: `p[0]` dimensionless operand, `p[1]` unit code (`0` millimeters).

### 5.5 Topology name resolution

Modeling history resolves `HistoryNames` identifiers (§4.1) through cached call records (§4.3) and current active Parasolid partitions:

- `Type = 19` wrappers unwrap iteratively, and `Type = 18` anchors follow `nameToAnchor`, before dispatch on the canonicalized `NameID`.
- Parasolid `FACE`, `EDGE`, `LOOP`, `VERTEX`, and `POINT` records carry a 32-bit big-endian `node_id` at byte offset `4`, matching `Type = 11` `identifier` values and cached call tags directly (with body self-tags as defined in §4.3).
- `Type = 0` (`qualifier == 4`) and `Type = 1` (`callKeyPrefix`, `qualifier == 4`) identify step-created bodies. For `Extrude` steps, qualifiers `0`, `1`, and `2` identify side faces, the end cap face displaced by the extrusion distance, and the start cap face on the profile plane, respectively; `Type = 1` wildcards with qualifiers `0`, `1`, and `2` resolve when exactly one live face matches.
- `Type = 7` edge names resolve to the unique edge shared by the two adjacent face sets through `Loop` and `Fin` incidence on common active partitions.
- Weak names (`Type = 8`, `9`, and `10`) resolve only through exact topological agreement between `weakName` and their recorded `faceNames`/`edgeNames` (`Type = 8`), `corners`/`unsortedEdges` and `parentBodyName` (`Type = 9`), or `fins` face-pair intersection and `nextFinEdge`/`prevFinEdge` vertex adjacency (`Type = 10`). `Type = 20` and any weak name carrying only centroid or bounding-box center fallback data are never matched by position or size; unresolved or ambiguous targets stay native picks with `Unresolved` resolution and `shapr3d:history.reference-unresolved`.

### 5.6 Face, edge, body, boolean, pattern, and datum operation layouts

Lengths are in meters and angles are in radians; MessagePack tag `3` encodes untyped floats in earlier revisions and tag `12` encodes unit-tagged quantities in newer revisions.

- **`OffsetFace` (`2` or `5` parameters):** `p[0]` face name list; `p[1]` signed distance (meters). Five-parameter MessagePack steps add `p[2]` mode (`0` direct offset, non-zero modes retained in `native_options`), `p[3]` integer flag, and `p[4]` reference face name list.
- **`Fillet` (`8` or `9` parameters):** `p[0]` edge or face/body boundary name list; `p[1]` and `p[2]` integer flags; `p[3]` radius (meters, variable reference, or expression node); `p[4]` unset or option; `p[5]` integer flag; `p[6]` and `p[7]` booleans; optional `p[8]` integer flag. Non-edge targets stay in the edge fillet set with `shapr3d:history.option-partial`.
- **`Chamfer` (`6` or `7` parameters):** `p[0]` edge name list; `p[1]` and `p[2]` reference face names (`p[2]` is resolved and retained in `native_options`); `p[3]` first distance (meters); `p[4]` unset or second distance (meters; non-positive or unparsed values remain raw in `native_options` with `shapr3d:history.option-partial`); `p[5]` equal-distance boolean (`false` or non-unset `p[4]` emits `shapr3d:history.option-partial`); optional `p[6]` integer flag.
- **`Shell` (`2` parameters):** `p[0]` open face name list; `p[1]` signed wall thickness (meters). Positive thickness maps to `Outside` and negative to `Inside` with `shapr3d:history.option-partial`.
- **`CreateCGPlaneWithFaceOffset` (`3` parameters):** `p[0]` reference face or principal plane; `p[1]` offset (meters); `p[2]` display size (meters). Non-zero or non-literal offsets emit `shapr3d:history.option-partial` and omit the resolved position for principal planes because the offset sign relative to the normal is not established.
- **`CreateCGPlaneWithMidPlane` (`3` parameters):** `p[0]` and `p[1]` reference faces or planes; `p[2]` display size (meters).
- **`Align` (`5` parameters):** `p[0]` body name list; `p[1]` source frame map; `p[2]` target frame map; `p[3]` and `p[4]` optional options or fallback frame maps.
- **`Rotate` (`6` or `7` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` edges; `p[3]` axis name; `p[4]` angle (radians); `p[5]` copy flag; optional `p[6]` extra name list.
- **`Loft` (`8` parameters):** `p[0]` profile name list; `p[1]` closed flag; `p[2]` guide list; `p[3]` seam/vertex alignment map; `p[4..7]` start and end mode integers and weights.
- **`Boolean` (`7` parameters):** `p[0]` target bodies; `p[1]` tool bodies; `p[2]` operation code (`0` join/union with `p[3..6] = [false, false, false, true]`; other codes retained as `BooleanOp::Native` with `shapr3d:history.option-partial`); `p[3..6]` boolean flags.
- **`Union` (`8` parameters):** `p[0]` targets; `p[1]` tools; `p[2..5]` boolean flags; `p[6]` combined operand list used when `p[0]` and `p[1]` are empty; `p[7]` boolean flag.
- **`Subtract` (`6` parameters):** `p[0]` targets; `p[1]` tools; `p[2..5]` boolean flags.
- **`Split` (`3` parameters):** `p[0]` target bodies; `p[1]` tool bodies, planes, or faces; `p[2]` keep-tools flag.
- **`Revolve` (`4` parameters):** `p[0]` profile list; `p[1]` axis name; `p[2]` angle (radians); `p[3]` offset (meters).
- **`Scale` (`9` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` edges; `p[3]` center frame map; `p[4..6]` axis scale factors; `p[7]` uniform flag; `p[8]` copy flag.
- **`LinearPattern` (`15` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` center map; three axis runs of four slots starting at `p[3]` (`direction`, `mode`, `count`, `spacing` in meters).
- **`Sweep` (`2` parameters):** `p[0]` profile list; `p[1]` path list.
- **`Mirror` (`5` parameters):** `p[0]` bodies; `p[1]` faces; `p[2]` mirror plane name; `p[3]` keep-original flag; `p[4]` extra name list.
- **`ProjectEdge` (`2` parameters):** `p[0]` source edge list; `p[1]` target sketch or plane list.
