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

- Parametric history tables: `HistoryTreeNodes`, `PersistedCalls`, `HistoryFolders`, `HistoryNames`, `HistoryNameAnchoringPoints`, `HistoryImportedBodies`, `HistoryImportedPrototypes`, `HistorySketchConstraints`, `HistorySketchDescriptorOrder`, `HistorySketchPointCoincidences`, `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`. Binary payloads in `HistoryTreeNodes` and `PersistedCalls` use MessagePack framing in newer schemas and UTF-8 JSON with base64 little-endian typed literals in intermediate schemas.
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
  - Type `0`: Angle between lines (`curve1`, `curve2`, `p1End`, `p2End`, optional `hasShared`, `angle` in radians). `p1End`/`p2End` select the direction pointing inward from the start (`false`) or end (`true`); the angle is measured counterclockwise from the first selected direction to the second.
  - Type `1`: Arc radius (`arc`, `radius` in meters).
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
  - `ConstraintDistanceBetweenPoints(ConstraintID, SketchID, PointID1, PointID2, Distance, TypeOfConstraint)` (`TypeOfConstraint = 2` matches JSON type `3` aligned Euclidean distance).
  - `ConstraintEqualLengthLines(ConstraintID, SketchID, Line1ID, Line2ID)` (matches JSON type `9`).
  - `ConstraintHorizontalOrVerticalLine(ConstraintID, SketchID, LineID, Type)` (`0` horizontal, `1` vertical; matches JSON type `8`).
  - `ConstraintMidpointOnLine(ConstraintID, SketchID, LineID, PointID)` (matches JSON type `12`).
  - `ConstraintParallelLine(ConstraintID, SketchID, Line1ID, Line2ID)` and `ConstraintPerpendicularLine(ConstraintID, SketchID, Line1ID, Line2ID)` (match JSON types `6`, `7`).
  - `ConstraintPointOnArc(ConstraintID, SketchID, CircleID, PointID)` (the arc foreign-key column is named `CircleID`), `ConstraintPointOnCircle`, `ConstraintPointOnLine`, and `ConstraintPointOnSpline` (match JSON type `5`).
  - `ConstraintTangentArcOrCircle`, `ConstraintTangentLineAndArcOrCircle`, `ConstraintTangentLineAndLine`, and `ConstraintTangentSplineOnCurve(ConstraintID, SketchID, Curve1ID, Curve2ID, PointID)` (match JSON type `11`).
  - `ConstraintConcentricCirclesOrArcs`, `ConstraintEqualRadiusCirclesOrArcs`, `ConstraintSymmetryArcOrCircle`, `ConstraintSymmetryLineLine`, and `ConstraintSymmetryPointPoint` are retained as native sketch relations.
  - `ConstraintParameters` stores cached solver parameter values (referenced by `SketchArcs.{RadiusID,StartAngleID,EndAngleID}`), and `ConstraintVisuals` stores display label offsets `(LabelOffsetX, LabelOffsetY)`.
- Auxiliary sketch tables:
  - `ConstraintVisualMementos(ConstraintID, SketchID, Data)` stores display label offsets (`offsetX`, `offsetY`, optional `offsetRelativeTo`).
  - `HistorySketchConstraints` carries constraint descriptors (including parametric `expressionNodeID` links); `HistorySketchDescriptorOrder` stores descriptor order; `HistorySketchPointCoincidences` stores coincidence descriptors; `SketchPatternCurveTracking` tracks patterned curves against their constraint descriptor.
  - `HistoryManagedSketchCurves`, `HistoryManagedSketchPoints`, `MaterializedCurveNameToCurveID`, `MaterializedPointNameToPointID`, `MissingReferenceNamesToCurves`, `BrokenCurveIDToSourceName`, and `SketchCurveSuccessors` store persistent-name, external-anchor, and curve-lineage references for parametric history.
  - `SketchCurveProperties` and `ConstraintsToMissingReferencePoints` define optional extension tables.

### 3.4 Legacy construction geometry

Pre-history workspaces store standalone datums in:

- `ConstructionGeometryPlanes(GeometryID, Name, IsHidden, CenterX/Y/ZPosition, NormalX/Y/ZValue, Size, OrderInList[, ReferenceX/Y/ZValue])`. Positions and `Size` are in meters.
- `ConstructionGeometryLines(GeometryID, Name, IsHidden, StartX/Y/ZPosition, VectorX/Y/Z, OrderInList)`. Start position and direction vector are in meters.
