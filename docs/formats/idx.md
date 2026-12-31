<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ProSTEP iViP EDMD / IDX `.idx` format specification

## 1. Container and XML envelope

An IDX (`.idx`) file is a flat UTF-8 XML document (optionally preceded by a UTF-8 byte-order mark, XML declaration, comments, or DOCTYPE) whose root element has local name `EDMDDataSet`.

Exporters bind the root and child elements either to a default ProSTEP EDMD namespace (`http://www.prostep.org/EDMD` or `http://www.prostep.org/EDMD/Foundation`) or to prefixed domain namespaces:

- `foundation`: `http://www.prostep.org/EDMD/Foundation`
- `pdm`: `http://www.prostep.org/EDMD/PDM`
- `d2`: `http://www.prostep.org/EDMD/D2`
- `property`: `http://www.prostep.org/EDMD/Property`
- `administration`: `http://www.prostep.org/EDMD/Administration`
- `computational`: `http://www.prostep.org/EDMD/Computational`

Top-level child sections of `<EDMDDataSet>` are `<Header>`, `<Body>`, and `<ProcessInstruction>`.

## 2. `<Header>`

`<Header>` carries exchange metadata and global unit declarations:

- `<Description>`: free-text exchange description.
- `<CreatorName>`, `<CreatorCompany>`, `<CreatorSystem>`: authoring user, organization, and ECAD/MCAD application.
- `<PostProcessor>`, `<PostProcessorVersion>`: IDX translator name and release.
- `<GlobalUnitLength>`: document length unit token. Standard values are `UNIT_MM` (1.0 mm), `UNIT_CM` (10.0 mm), `UNIT_M` (1000.0 mm), `UNIT_UM` / `UNIT_MICRON` (0.001 mm), `UNIT_INCH` / `UNIT_IN` (25.4 mm), `UNIT_MIL` / `UNIT_THOU` (0.0254 mm), and `UNIT_FOOT` / `UNIT_FT` (304.8 mm).
- `<CreationDateTime>`, `<ModifiedDateTime>`: ISO-8601 timestamps.
- `<Version>`: IDX schema revision (`2.x`, `3.x`, `4.0`, `4.5`), selecting the `idx:v2`, `idx:v3`, `idx:v4`, or `idx:v4.5` dialect.

## 3. `<ProcessInstruction>`

`<ProcessInstruction>` identifies the collaboration transaction kind via its `xsi:type` or child element:

- `SendInformation`: full baseline model transfer.
- `SendChanges`: incremental change proposal or review response carrying `<Transaction>`, `<Actor>`, `<Changes>`, `<NewItem>`, `<DeletedItem>`, `<ModifiedItem>`, `<Accept>`, and `<Reject>` elements. Referenced XML IDs, `EDMDIdentifier` sequences, counts, and derived transaction state (`proposed`, `accepted`, `rejected`, `partial`) are captured in `SourceMeta` attributes while standalone delta files continue to record `idx/transaction.incremental-not-modeled`.
- `RequestForInformation`: collaboration query without a full baseline geometry update.

## 4. `<Body>` entities

`<Body>` contains product, placement, shape, and 2D curve records addressed by XML `id` attributes (referenced by element text, `#id`, `href="#id"`, or inline child elements):

- **Length properties (`EDMDLengthProperty`):** numeric coordinates, bounds, radii, diameters, and translations are stored either inside `<PropertyValue>` children or as direct element text, scaled by `<GlobalUnitLength>` unless a local `unit` attribute or `<Unit>` child overrides it.
- **`EDMDIdentifier` (`<Identifier>`):** carries `<SystemScope>`, `<Number>`, `<Version>`, `<Revision>`, and `<Sequence>`.
- **`EDMDCartesianPoint` (`<CartesianPoint>`):** 2D point with `<X>` and `<Y>` length coordinates.
- **2D curves (`<Curve>` or typed elements):**
  - `EDMDPolyLine`: ordered `<Point>` list (closed when the last point coincides with the first or `Closed="true"`), with optional `<Thickness>`.
  - `EDMDCircleCenter`: `<CenterPoint>` and `<Diameter>` (or `<Radius>`).
  - `EDMDCircle3Point`: three non-collinear `<Point>` elements defining a circle.
  - `EDMDArc`: `<StartPoint>`, `<EndPoint>`, `<Radius>`, and `<IsCCW>` boolean (positive radius selects the minor arc; negative radius selects the major arc; an optional `<CenterPoint>` specifies the center directly).
  - `EDMDCompositeCurve`: ordered sequence of `<Curve>` references or inline curves forming a chained contour.
  - `EDMDLine`, `EDMDEllipse`, `EDMDBSplineCurve`: additional 2D curve types. Parameterized ellipses and B-spline curves lower as exact `Ellipse` and `Nurbs` wire curves (emitting `idx/geometry.unsupported-entity` if non-zero extrusion bounds are requested). Empty placeholder elements remain unsupported.
- **`EDMDCurveSet2d` (`<CurveSet2d>` / `<GeometricModel>`):** associates one or more 2D curves (`<DetailedGeometricModelElement>`) with `<LowerBound>` and `<UpperBound>` Z extrusion heights.
- **`EDMDShapeElement` (`<ShapeElement>`):** links a `<DefiningShape>` (`EDMDCurveSet2d` or external `EDMD3DModel`) with `<ShapeElementType>`, `<Inverted>` (`true` for subtractive cutouts and holes, `false` for additive material), and `<UserProperty>` entries. Inverted closed 2D contours that span the full thickness of an enclosing positive solid (`cutout_lower <= host_lower + tol` and `cutout_upper >= host_upper - tol`), lie strictly inside the outer boundary, and are pairwise strictly disjoint are subtracted directly into the host solid as inner CW loops on the top/bottom planar faces connected by exact planar/cylindrical inner side or bore faces with 2D pcurves and seam edges on full cylinders. Partial-depth blind cutouts, boundary-crossing cutouts, overlapping cutouts, and standalone inverted shapes remain distinct bodies and record `idx/geometry.cutout-boolean-pending`.
- **`EDMDItem` (`<Item>`):** defines either a `single` part/feature or an `assembly` (`ItemType="single"` or `ItemType="assembly"`), with optional `geometryType` (`BOARD_AREA_RIGID`, `BOARD_AREA_FLEXIBLE`, `BOARD_OUTLINE`, `COMPONENT`, `HOLE_PLATED`, `HOLE_NON_PLATED`, `KEEPOUT_AREA_*`, `KEEPIN_AREA_*`, `LAYER_STACKUP`, `BEND_AREA`, `VIA`, etc.), `<Name>`, `<Description>`, `<Identifier>`, `<ReferenceName>`, `<PackageName>`, `<AssembleToName>`, `<Shape>` references, `<ItemInstance>` children, and `<UserProperty>` records. `LAYER_STACKUP` and `BEND_AREA` items extract dielectric/copper thickness (with `EDMDLengthProperty` unit scaling), copper weight, layer type/order, bend radius, bend angle, bend side, and neutral factor into structured `idx.stackup.*` and `idx.bend.*` attributes alongside lowered profile/axis bodies.
- **`EDMDItemInstance` (`<ItemInstance>`):** places a target `<Item>` with `<InstanceName>`, optional `<ZOffset>`, `<UserProperty>` records, and an `EDMDTransformation` (`TransformationType="d2"` carrying `xx, xy, yx, yy, tx, ty`, or `TransformationType="d3"` carrying `xx..zz, tx, ty, tz`). Orthogonal `d2` reflection matrices (`R^T R = I`, `det = -1`) are promoted to right-handed 3D bottom-side mounting transforms with `z_axis = (0, 0, -1)` (`det(3x3) = +1`); sheared, scaled, non-orthogonal, and singular matrices are rejected with `idx/assembly.invalid-transform`.
