<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Industry Foundation Classes (`.ifc`, `.ifczip`) specification

An Industry Foundation Classes (IFC, ISO 16739) exchange file encodes building
and infrastructure model data in one of two primary physical containers
handled at detection:

1. **Clear-text Part 21 (`.ifc`):** An ISO 10303-21 clear-text stream starting
   with `ISO-10303-21;` and declaring an `IFC*` schema identifier in
   `HEADER; ... FILE_SCHEMA((...));`.
2. **ZIP package (`.ifczip`):** A standard ZIP archive wrapping a single `.ifc`
   Part 21 clear-text member (or an `.ifcxml` alternate-encoding member).

XML-encoded documents (`ifcXML` root element or `uos` root carrying an IFC XML
namespace) are recognized as the alternate encoding `ifc:ifcxml` and refused
before decoding.

## 1. Schema identifiers and dialects

| `FILE_SCHEMA` stem (case-insensitive) | Dialect | Release family |
| --- | --- | --- |
| `IFC2X3`, `IFC2X3_TC1` | `ifc:ifc2x3` | IFC 2x3 |
| `IFC4`, `IFC4_ADD1`, `IFC4_ADD2`, `IFC4_ADD2_TC1` | `ifc:ifc4` | IFC 4 |
| `IFC4X1` | `ifc:ifc4x1` | IFC 4.1 |
| `IFC4X2` | `ifc:ifc4x2` | IFC 4.2 |
| `IFC4X3`, `IFC4X3_ADD1`, `IFC4X3_ADD2`, `IFC4X3_TC1` | `ifc:ifc4x3` | IFC 4.3 |
| Other `IFC*` or missing/ambiguous | `ifc:unknown` | Unrecognized |

Optional Part 21 object-identifier suffixes (`{ ... }`) after the schema stem
are stripped for classification while the verbatim declared string is retained
in dialect evidence and `ifc.file_schema`.

### Separation from STEP Part 21

Both STEP AP exchanges and IFC SPF exchanges open with `ISO-10303-21;`.
Detection distinguishes them by scanning past Part 21 trivia (ASCII control
bytes, spaces, `/* ... */` block comments, and `\N\` / `\F\` print controls)
into the `HEADER;` section and inspecting the first string of `FILE_SCHEMA`.
Identifiers matching `IFC` followed by an ASCII digit or `_` belong to `ifc`;
all other identifiers (such as `AP203`, `AUTOMOTIVE_DESIGN`, and `AP242`) belong
to `step`.

## 2. `HEADER;` statements

IFC uses standard ISO 10303-21 header statements:

- `FILE_DESCRIPTION((descriptions...), implementation_level)` — carries
  model view definition hints (for example `ViewDefinition [ReferenceView]`) and
  the Part 21 implementation level (`2;1` selects Latin-1 direct text fallback;
  `3;...` selects UTF-8).
- `FILE_NAME(name, time_stamp, (authors...), (organizations...), preprocessor_version, originating_system, authorization)` —
  strings may contain Part 21 escapes such as `''`, `\S\`, `\P\`, `\X\`,
  `\X2\...\X0\`, and `\X4\...\X0\`.
- `FILE_SCHEMA((identifiers...))` — declares one or more schema identifiers.

Real-world exporters frequently place multi-kilobyte `/* ... */` comment blocks
between `HEADER;` and `FILE_DESCRIPTION` and may emit whitespace between the
keyword and opening parenthesis (for example `FILE_SCHEMA (('IFC4X3_ADD2'));`).

## 3. `DATA;` typed entity graph and inventory

Entity instances use `#id = ENTITY_NAME(args...);`. Inspection scans `DATA;`
in one bounded pass under `WorkBudget` to record entity counts, spatial nodes,
units, authoring applications, and duplicate `#id` occurrences. Full decode
retains a bounded typed Part 21 entity graph (entity references `#id`, integers,
finite reals, raw escaped strings, enumerations/booleans, `$`/`*`, typed values
such as `IFCLABEL(...)`, and nested lists up to a fixed nesting depth limit)
for semantic CADIR projection.

## 4. Unit normalization

`IFCUNITASSIGNMENT` referenced by `IFCPROJECT.UnitsInContext` (or the first
assignment in the exchange when no project references one) normalizes source
values into canonical CADIR units (millimetres, radians, kilograms, seconds):

- `IFCSIUNIT`: supports SI prefixes (`EXA` through `ATTO`) for `LENGTHUNIT`
  (`METRE`), `AREAUNIT` (`SQUARE_METRE`), `VOLUMEUNIT` (`CUBIC_METRE`),
  `PLANEANGLEUNIT` (`RADIAN`), `MASSUNIT` (`GRAM`), and `TIMEUNIT` (`SECOND`).
- `IFCCONVERSIONBASEDUNIT`: resolves explicit `IFCMEASUREWITHUNIT` conversion
  factors recursively (cycle- and depth-guarded), with standard fallbacks for
  `INCH`, `FOOT`/`FEET`, `YARD`, `MILE`, `DEGREE`, `GRADIAN`, square/cubic
  inch/foot, and `POUND`/`LB`.
- Missing or unrecognized `IFCUNITASSIGNMENT` / `LENGTHUNIT` defaults lengths
  to metres (`1000.0 mm/m`) and emits `ifc/units.unrecognized`. Unrecognized
  explicit `PLANEANGLEUNIT` defaults angles to radians and emits
  `ifc/units.unrecognized`.

## 5. Spatial hierarchy and relative placements

Spatial entities (`IFCPROJECT`, `IFCSITE`, `IFCBUILDING`, `IFCBUILDINGSTOREY`,
`IFCSPACE`, and IFC 4.3 facility entities `IFCFACILITY`, `IFCFACILITYPART`,
`IFCBRIDGE`, `IFCROAD`, `IFCRAILWAY`, `IFCMARINEFACILITY`) and product elements
(`IFCWALL*`, `IFCSLAB*`, `IFCBEAM*`, `IFCCOLUMN*`, `IFCDOOR*`, `IFCWINDOW*`,
`IFCPLATE*`, `IFCMEMBER*`, `IFCFOOTING`, `IFCROOF`, `IFCSTAIR*`, `IFCRAMP*`,
`IFCCOVERING`, `IFCBUILDINGELEMENTPROXY`, `IFCFURNISHINGELEMENT`, etc.) are
projected into CADIR `ProductDefinition` and `Occurrence` records with `UpAxis::Z`:

- `IFCRELAGGREGATES` and `IFCRELCONTAINEDINSPATIALSTRUCTURE` form parent-to-child
  edges. Cycle-closing edges are skipped deterministically and reported as
  `ifc/hierarchy.cycle`.
- The first `IFCPROJECT` becomes the single CADIR root definition (or a
  synthetic root is created if absent). Unparented non-root nodes attach to the
  root definition.
- `IFCLOCALPLACEMENT` chains referencing `IFCAXIS2PLACEMENT3D` /
  `IFCAXIS2PLACEMENT2D` compose into world transforms with cycle/depth guards
  (`ifc/placement.cycle`). Per ISO 16739-1, omitted `Axis` defaults to
  `(0, 0, 1)` and omitted `RefDirection` defaults to `(1, 0, 0)` with
  right-handed orthonormalization. Each CADIR `Occurrence::transform` stores
  the child's transform in its owning parent definition's local frame.
- `ifc.class`, `ifc.global_id`, `ifc.name`, `ifc.description`,
  `ifc.object_type`, and `ifc.tag` are attached as `SourceAttribute` records on
  the product definition.

## 6. Geometry representations

`IFCPRODUCTDEFINITIONSHAPE` -> `IFCSHAPEREPRESENTATION` 3D representations
(`Body`, `Tessellation`, `Facetation`, `Brep`, `SweptSolid`,
`MappedRepresentation`, `SurfaceModel`) decode to CADIR `Tessellation` meshes
and reusable `IFCREPRESENTATIONMAP` definitions:

- **`IFCTRIANGULATEDFACESET`:** decodes `IFCCARTESIANPOINTLIST3D`, 1-based
  `CoordIndex`, optional 1-based `PnIndex`, and optional per-vertex normals into `TessellationMesh::List`
  or `TessellationMesh::ShadedList`.
- **`IFCPOLYGONALFACESET`:** decodes `IFCCARTESIANPOINTLIST3D`, optional
  1-based `PnIndex`, `IFCINDEXEDPOLYGONALFACE`, and
  `IFCINDEXEDPOLYGONALFACEWITHVOIDS` using hole-bridging and ear-clipping
  triangulation.
- **`IFCFACETEDBREP` / `IFCFACETEDBREPWITHVOIDS`:** decodes outer
  `IFCCLOSEDSHELL`/`IFCOPENSHELL` and inner `Voids` shells -> `IFCFACE` ->
  `IFCFACEOUTERBOUND`/`IFCFACEBOUND` -> `IFCPOLYLOOP` loops with orientation
  reversal and triangulation. Void shells are oriented inward (negative signed
  volume) so closed cavities subtract from the outer solid.
- **`IFCADVANCEDBREP` / `IFCADVANCEDBREPWITHVOIDS`:** decodes outer and inner
  `IFCCLOSEDSHELL`/`IFCOPENSHELL` shells into exact neutral CADIR B-rep
  `Body` (`BodyKind::Solid`) topology without tessellating away exact surface
  or curve carriers. Supports `IFCADVANCEDFACE` / `IFCFACESURFACE` over
  `IFCPLANE`, `IFCCYLINDRICALSURFACE`, `IFCCONICALSURFACE` (`Radius` and
  `SemiAngle`), `IFCSPHERICALSURFACE`, `IFCTOROIDALSURFACE`,
  `IFCBSPLINESURFACEWITHKNOTS`, and `IFCRATIONALBSPLINESURFACEWITHKNOTS`
  (respecting `SameSense`); `IFCFACEOUTERBOUND`/`IFCFACEBOUND` with
  `IFCEDGELOOP` (`IFCORIENTEDEDGE` -> `IFCEDGECURVE`) and `IFCVERTEXLOOP`
  bounds; and edge geometry carriers `IFCLINE`, `IFCCIRCLE`, `IFCELLIPSE`,
  `IFCBSPLINECURVEWITHKNOTS`, and `IFCRATIONALBSPLINECURVEWITHKNOTS`. Shared
  vertices, points, edges, curves, and surfaces are deduplicated by Part 21
  entity `#id` with linked `radial_next` coedge cycles and parameter
  intervals aligned to curve direction. Trimmed face coedges also emit
  verified 2D `Pcurve` carriers from explicit `IFCPCURVE` (`IFCSURFACECURVE` /
  `IFCSEAMCURVE`) geometry when present, exact analytic fast paths on
  `IFCPLANE`, `IFCCYLINDRICALSURFACE`, `IFCCONICALSURFACE`,
  `IFCSPHERICALSURFACE`, and `IFCTOROIDALSURFACE`, and Gauss-Newton projected
  interpolating B-spline pcurves on free-form NURBS and general curved faces
  with periodic UV seam unwrapping. Unsupported surface or curve types emit
  `ifc/geometry.unsupported` and invalid shells emit `ifc/geometry.invalid`.
- **`IFCCSGSOLID` / `IFCCSGPRIMITIVE3D`:** lowers `IFCBLOCK` (6 planar faces),
  `IFCRECTANGULARPYRAMID` (5 planar faces), `IFCRIGHTCIRCULARCYLINDER`
  (cylindrical side + circular planar caps with unwrapped seam pcurves),
  `IFCRIGHTCIRCULARCONE` (conical face + base planar cap with apex seam), and
  `IFCSPHERE` (north/south hemispheres with equator edge and pole vertex
  loops) into exact analytic CADIR B-rep `Body` (`BodyKind::Solid`) solids
  with `Position` transforms, linear unit scaling, styles, and mapped items,
  and evaluates `IFCBOOLEANRESULT` / `IFCBOOLEANCLIPPINGRESULT` trees wrapped
  in `IFCCSGSOLID`.
- **`IFCSHELLBASEDSURFACEMODEL` / `IFCFACEBASEDSURFACEMODEL`:** decodes
  `IFCCLOSEDSHELL`, `IFCOPENSHELL`, and `IFCCONNECTEDFACESET` boundaries through
  the same hole-bridging ear-clipping face pipeline.
- **`IFCEXTRUDEDAREASOLID`:** emits exact analytic CADIR B-rep
  `BodyKind::Solid` solids for straight-edged planar polygonal profiles
  (`IFCRECTANGLEPROFILEDEF`, sharp-cornered `IFCRECTANGLEHOLLOWPROFILEDEF`,
  `IFCISHAPEPROFILEDEF`, `IFCLSHAPEPROFILEDEF`, `IFCTSHAPEPROFILEDEF`,
  `IFCUSHAPEPROFILEDEF`, `IFCCSHAPEPROFILEDEF`, and straight-segmented
  `IFCARBITRARYCLOSEDPROFILEDEF` / `IFCARBITRARYPROFILEDEFWITHVOIDS`) and
  perpendicular circular profiles (`IFCCIRCLEPROFILEDEF` and
  `IFCCIRCLEHOLLOWPROFILEDEF`, with `CylinderSurface` outer/inner walls and
  planar circular/annular `PlaneSurface` caps), including exact inner void
  `Loop`s on both caps. Curved, filleted, oblique-circular, self-intersecting,
  or overlapping-void extrusions fall back to closed triangle meshes with
  hole-bridged caps and inward-facing inner void walls (supporting
  `IFCELLIPSEPROFILEDEF`, filleted `IFCRECTANGLEHOLLOWPROFILEDEF`,
  `IFCINDEXEDPOLYCURVE` `IFCARCINDEX` segments, `IFCCOMPOSITECURVE`,
  `IFCTRIMMEDCURVE`, `IFCCIRCLE`, and `IFCELLIPSE`).
- **`IFCREVOLVEDAREASOLID`:** revolves any supported 2D profile (including
  hollow and voided profiles) around `Axis` (`IFCAXIS1PLACEMENT`) by `Angle`
  normalized via plane-angle units. Full 2π revolutions wrap seamlessly without
  duplicate seam caps; partial revolutions emit oriented start and end caps.
- **`IFCSWEPTDISKSOLID`:** sweeps a solid or hollow (`InnerRadius`) circular
  cross section along a 3D `Directrix` (`IFCPOLYLINE`, `IFCINDEXEDPOLYCURVE`,
  `IFCCOMPOSITECURVE`, `IFCTRIMMEDCURVE`, `IFCCIRCLE`, `IFCELLIPSE`,
  `IFCBSPLINECURVEWITHKNOTS`, `IFCRATIONALBSPLINECURVEWITHKNOTS`) with
  optional `StartParam`/`EndParam` trimming using rotation-minimizing (Bishop)
  frames and watertight disk or annulus caps.
- **`IFCFIXEDREFERENCESWEPTAREASOLID`:** sweeps any supported 2D profile (with
  optional voids) along a 3D `Directrix` with `StartParam`/`EndParam` trimming
  using `FixedReference` orthogonalized against the directrix tangent as the
  profile local X axis.
- **`IFCSURFACECURVESWEPTAREASOLID`:** sweeps any supported 2D profile (with
  optional voids) along a 3D `Directrix` with `StartParam`/`EndParam` trimming,
  orienting profile local Y along the `ReferenceSurface` normal (`IFCPLANE`,
  `IFCCYLINDRICALSURFACE`, `IFCCONICALSURFACE`, `IFCSPHERICALSURFACE`,
  `IFCTOROIDALSURFACE`, `IFCBSPLINESURFACEWITHKNOTS`,
  `IFCRATIONALBSPLINESURFACEWITHKNOTS`) and local Z along the tangent.
- **`IFCEXTRUDEDAREASOLIDTAPERED` / `IFCREVOLVEDAREASOLIDTAPERED` (IFC4):**
  lowers matching start and end parameterized or arbitrary profiles (including
  hollow and voided profiles with cyclic correspondence alignment) into
  watertight triangulated meshes with unit scaling. Incompatible start/end
  profile vertex or void topology emits `ifc/geometry.unsupported`.
- **`IFCBOOLEANRESULT` / `IFCBOOLEANCLIPPINGRESULT`:** supports `DIFFERENCE`
  and `INTERSECTION` (including nested boolean trees) against planar
  `IFCHALFSPACESOLID` and `IFCPOLYGONALBOUNDEDHALFSPACE` operands (partitioning
  meshes across simple convex or concave extruded polygonal prism boundaries
  and reconstructing watertight base-plane and prism side-wall caps)
  respecting ISO 16739-1 `AgreementFlag` polarity, exact `DIFFERENCE`,
  `INTERSECTION`, and `UNION` over convex planar-bounded solids (`IFCBLOCK`,
  `IFCRECTANGULARPYRAMID`, convex planar extrusions), and mesh-level `UNION`
  of disjoint operands. Non-planar half-space base surfaces and unsupported
  general non-convex curved boolean combinations emit
  `ifc/geometry.unsupported` without failing the rest of the exchange.
  Degenerate or self-intersecting polygonal boundaries emit
  `ifc/geometry.invalid`.
- **`IFCMAPPEDITEM`:** creates one reusable `ProductDefinition` per
  `IFCREPRESENTATIONMAP` and places it via an `Occurrence` carrying
  `MappingTarget * MappingOrigin^-1` (`IFCCARTESIANTRANSFORMATIONOPERATOR3D` /
  `3DNONUNIFORM`). Cyclic or overly deep mappings are refused with
  `ifc/geometry.invalid`.
- Unsupported 3D items (such as non-clipping boolean operations and
  unsupported B-rep carriers) are summarized per type with
  `ifc/geometry.unsupported` without failing the rest of the exchange.
- **Wireframe, grid, and text annotations:** `IFCGEOMETRICCURVESET` and
  `IFCGEOMETRICSET` elements (`IFCPOLYLINE`, `IFCLINE`, `IFCCIRCLE`,
  `IFCELLIPSE`, `IFCTRIMMEDCURVE`, `IFCCOMPOSITECURVE`, `IFCINDEXEDPOLYCURVE`,
  `IFCBSPLINECURVEWITHKNOTS`, `IFCRATIONALBSPLINECURVEWITHKNOTS`) lower into
  CADIR `BodyKind::Wire` bodies, and `IFCCARTESIANPOINT` items lower into
  `PointCloud` records. `IFCGRID` / `IFCGRIDAXIS` axes emit named
  `BodyKind::Wire` bodies placed on an `"IFCGRID"` `PresentationLayer` with
  `AxisTag` `PmiAnnotation` notes. `IFCANNOTATION` text literals
  (`IFCTEXTLITERAL` / `IFCTEXTLITERALWITHEXTENT`) lower into `PmiAnnotation`
  (`PmiDefinition::Note`) records.
- Non-3D helper representations (`Box`, `SurveyPoints`, `Clearance`,
  `BoundingBox`) are ignored without spurious geometry-loss diagnostics.

## 7. Property sets, quantities, materials, and surface styles

- **Property sets and quantities:** `IFCRELDEFINESBYPROPERTIES` and
  `IFCRELDEFINESBYTYPE` attach `IFCPROPERTYSET` (`IFCPROPERTYSINGLEVALUE`,
  `IFCPROPERTYENUMERATEDVALUE`, `IFCPROPERTYLISTVALUE`,
  `IFCPROPERTYBOUNDEDVALUE`, `IFCPROPERTYTABLEVALUE`, and recursively flattened
  `IFCCOMPLEXPROPERTY` with cycle/depth guards) and `IFCELEMENTQUANTITY`
  (`IFCQUANTITYLENGTH`, `IFCQUANTITYAREA`, `IFCQUANTITYVOLUME`,
  `IFCQUANTITYWEIGHT`, `IFCQUANTITYTIME`, `IFCQUANTITYCOUNT`) as
  `{set_name}.{item_name}` `SourceAttribute` records on each product
  definition. Explicit per-property and per-quantity `Unit` overrides resolve
  through `IFCSIUNIT` / `IFCCONVERSIONBASEDUNIT` ahead of the exchange default.
  Typed length, area, volume, mass, angle, and time measures are converted to
  canonical CADIR units. Instance values override type values on key collision.
- **Materials:** `IFCRELASSOCIATESMATERIAL` resolves `IFCMATERIAL`,
  `IFCMATERIALLAYERSETUSAGE`, `IFCMATERIALLAYERSET`, `IFCMATERIALCONSTITUENTSET`,
  `IFCMATERIALLIST`, `IFCMATERIALPROFILESETUSAGE`, `IFCMATERIALPROFILESET`, and
  `IFCMATERIALPROFILE` into `ifc.material`, `ifc.material.category`,
  `ifc.material.layers`, `ifc.material.constituents`, and
  `ifc.material.profiles` attributes, with instance associations overriding type
  associations. `IFCMATERIALPROPERTIES` (`MassDensity`/`Density`,
  `YoungModulus`, `PoissonRatio`, `ShearModulus`, `ThermalConductivity`, and
  `SpecificHeatCapacity`/`SpecificHeat`) project into deduplicated CADIR
  `PhysicalMaterial` records (converting density to canonical `kg/mm³` and
  elastic moduli to `Pa` via explicit `IFCDERIVEDUNIT` / `IFCSIUNIT` overrides
  or exchange assignment) bound to product definitions via `MassProperties`.
- **Void and fill relationships:** `IFCRELVOIDSELEMENT` and
  `IFCRELFILLSELEMENT` attach `ifc.voided_by`, `ifc.voids_element`,
  `ifc.filled_by`, and `ifc.fills_opening` `SourceAttribute` records without
  altering the spatial tree. For host elements referencing
  `IFCOPENINGELEMENT` voids via `IFCRELVOIDSELEMENT`, opening geometry is
  transformed into the host local frame: axis-aligned planar through-openings
  punch exact inner void `Loop`s into the host B-rep solid, while general
  convex planar openings (such as floor-touching doors and recesses) subtract
  via the exact planar convex CSG engine. Hosted `IFCOPENINGELEMENT` void
  volumes do not emit standalone opaque solids, and unsupported non-planar or
  non-convex openings report `ifc/geometry.unsupported`.
- **Presentation layers:** `IFCPRESENTATIONLAYERASSIGNMENT` and
  `IFCPRESENTATIONLAYERWITHSTYLE` lower into deduplicated CADIR
  `PresentationLayer` records (preserving visibility from `LayerOn` and
  `LayerFrozen` when styled) bound to the emitted bodies, tessellations,
  occurrences, point clouds, and PMI annotations of assigned representations
  or individual items.
- **Surface styles:** `IFCSTYLEDITEM` (supporting both IFC 2x3
  `IFCPRESENTATIONSTYLEASSIGNMENT` and direct IFC 4/4x3 `IFCSURFACESTYLE`)
  extracts `IFCSURFACESTYLERENDERING` / `IFCSURFACESTYLESHADING`
  `IFCCOLOURRGB` and `Transparency` (`alpha = 1 - transparency`) into
  deduplicated CADIR `Appearance` and `AppearanceBinding` records. Instance
  styles take precedence over type-level styles and
  `IFCMATERIALDEFINITIONREPRESENTATION` material styles.

  The decoder moves a colour channel or a transparency outside 0 to 1 to the
  range and reports `ifc/material.value-clamped`.

## 8. `.ifczip` archive handling

- Archive entries are validated against `MemberPath::Unsafe` before opening.
- A package with exactly one `.ifc` Part 21 member opens that member as the
  root exchange (`container_kind = "iso-10303-21-zip"`).
- A package with more than one `.ifc` root is refused as not implemented.
- A package containing `.ifcxml` without any `.ifc` Part 21 member is refused
  as `ifc:ifcxml`.
