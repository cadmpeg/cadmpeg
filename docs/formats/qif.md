<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ISO 23952 Quality Information Framework `.qif` format specification

## 1. Container and XML envelope

A `.qif` file is a standalone UTF-8 XML document (with an optional UTF-8 BOM, XML declaration, and leading comments or processing instructions) whose root element has local name `QIFDocument`.

Root element namespaces and attributes:

- **QIF 3.0 (ISO 23952:2020):** default or prefixed namespace `http://qifstandards.org/xsd/qif3`, attribute `versionQIF="3.0.0"` (or `3.0`).
- **QIF 2.0 / 2.1:** default or prefixed namespace `http://qifstandards.org/xsd/qif2`, attribute `versionQIF="2.0.0"` or `versionQIF="2.1.0"`.
- `idMax`: positive integer giving the maximum `id` attribute assigned within the document.
- Direct child `<QPId>`: QIF Persistent Identifier formatted as a UUID string.
- Direct child `<Version>`: document version metadata including optional `<TimeCreated>`.

## 2. `<Header>` and `<StandardsDefinitions>`

`<Header>` stores document provenance:

- `<Application>`: `<Name>`, `<Organization>`, `<AddonName>`.
- `<Author>`: `<Name>`, `<Organization>`.
- `<ApplicationSource>`: `<Name>` of the upstream CAD generator.
- `<Description>`, `<Scope>`, `<TimeStamp>` (or `<TimeCreated>`), `<ModelNumber>`, `<Name>`.

`<StandardsDefinitions>` lists `<Standard>` elements identifying governing GD&T and drafting standards (for example `<Organization>` and `<Designator>` such as `ASME Y14.5-2018` or `ISO 1101`).

## 3. `<FileUnits>`

`<FileUnits>/<PrimaryUnits>` defines the unit basis for geometric coordinates, transforms, and dimensional values:

- `<LinearUnit>`: `<SIUnitName>` (normally `meter`), `<UnitName>` (for example `mm`, `inch`, `meter`), and `<UnitConversion>/<Factor>` giving the scalar factor from one document linear unit to the named SI unit (`0.001` for millimeters, `0.0254` for inches). Multiplying by `1000.0` when `SIUnitName` is `meter` yields millimeters per document unit.
- `<AngularUnit>`: `<SIUnitName>` (`radian`), `<UnitName>` (`degree`, `radian`), and `<UnitConversion>/<Factor>` giving radians per document angular unit.
- `<MassUnit>` and `<TimeUnit>`: optional mass and time units.
- `<OtherUnits>`: optional secondary unit overrides (referenced by `unitId` or `linearUnit`/`angularUnit` attributes on characteristics and nominals; linear overrides convert to millimeters and angular overrides convert to radians when lowering neutral PMI while raw values and unit references remain untouched in the `qif` native arenas).

## 4. `<Product>`

`<Product>` encodes assembly structure, coordinate transforms, topology, and geometry using positive integer `id` attributes scoped to the document:

### 4.1 Product hierarchy

- `<PartSet>/<Part id="...">`: part definition carrying `<Name>`, `<QPId>`, `<ModelNumber>`, `<Description>`, and either `<DefinitionInternal>` (`<BodyIds>`, `<PointCloudIds>`) or `<DefinitionExternal>` (`<ExternalFileReference>`).
- `<AssemblySet>/<Assembly id="...">`: assembly definition carrying `<Name>`, `<QPId>`, `<ModelNumber>`, `<Description>`, and `<DefinitionInternal>` (`<ComponentIds>`, `<BodyIds>`) or `<DefinitionExternal>`.
- `<ComponentSet>/<Component id="...">`: placement instance referencing a target `<Part><Id>` or `<Assembly><Id>`, optional `<Transform><Id>` (or inline `<Transform>`), `<Name>`, `<QPId>`, and `<Hidden>` boolean.
- `<RootPart>`, `<RootAssembly>`, or `<RootComponent>`: identifies the root node of the product tree.

### 4.2 Transforms

`<TransformSet>` (or `<CoordinateSystemList>`) stores `<Transform id="...">` elements. A transform carries either a row-major 3x3 linear matrix `<Matrix33>` (nine whitespace-separated floating-point scalars) or orthogonal axis triples (`<XDirection>`, `<YDirection>`, `<ZDirection>`) alongside a 3-component `<Origin>` (or `<Translation>`) in document linear units.

### 4.3 `<TopologySet>` and `<GeometrySet>`

- `<TopologySet>`: `<VertexSet>` (`<Vertex>/<Point>/<Id>`, optional `<Tolerance>`), `<EdgeSet>` (`<Edge>` with `<Curve>/<Id>`, `<VertexBeg>`/`<VertexEnd>`, optional `<ParamRange>` and `<Tolerance>`), `<LoopSet>` (`<Loop>` with `<CoEdges>/<CoEdge>` carrying `<EdgeOriented turned="...">` and optional `<Curve12>/<Id>`), `<FaceSet>` (exact `<Face id="..." turned="...">` referencing `<Surface>/<Id>` and `<LoopIds>`, and tessellated `<FaceMesh>` referencing `<Surface>/<Id>` and `<Triangles>` or `<TrianglesBinary>`), `<ShellSet>` (`<Shell id="..." closed="...">` with `<FaceIds>`), and `<BodySet>` (`<Body id="...">` with `<ShellIds>` and/or `<FaceIds>`).
- `<GeometrySet>`: `<PointSet>` (`<Point>/<XYZ>`), `<Curve12Set>` (`<Line12>`, `<Circle12>`/`<ArcCircular12>`, `<Nurbs12>` parameter-space curves), `<Curve13Set>` (`<Line>`/`<Line13>`, `<Circle>`/`<Circle13>`/`<ArcCircular13>`, `<Ellipse>`/`<Ellipse13>`, `<Nurbs13>`), `<CurveMeshSet>`, `<SurfaceSet>` (exact analytic/NURBS surfaces `<Plane>`/`<Plane23>`, `<Cylinder>`/`<Cylinder23>`, `<Cone>`/`<Cone23>`, `<Sphere>`/`<Sphere23>`, `<Torus>`/`<Torus23>`, `<Nurbs23>`, and tessellated `<SurfaceMesh>` with `<Vertices>`, optional `<Normals>`, `<Triangles>`, or base64-encoded little-endian `<VerticesBinary>` / `<NormalsBinary>` / `<TrianglesBinary>`), and optional `<PointCloudSet>`.
- Binary mesh arrays (`<VerticesBinary>`, `<NormalsBinary>`, `<TrianglesBinary>`): bounded pure-Rust RFC 4648 base64 payloads decoded as little-endian `f32`/`f64` coordinate or normal triples and `u16`/`u32`/`u64` triangle index triples using `sizeBit`/`elementType` attributes or exact byte-length matching against `count`. Decoded coordinates are checked finite and scaled by `mm_per_unit`, non-zero normals are normalized, and indices are bounds-checked before emitting `Tessellation` (`List`/`ShadedList`). Ambiguous or missing-count payloads without width attributes emit `qif/mesh.binary-decode-pending`; invalid base64, mismatched `count`, non-finite coordinates, zero-length normals, or out-of-range indices emit `qif/mesh.invalid`.
- Appearances: `<Color>` (three `0..=255` integer or `0.0..=1.0` float channels) and optional `<Transparency>` (`0.0` opaque to `1.0` transparent) on `<Part>`, `<Assembly>`, `<Component>`, `<Body>`, `<Face>`, `<SurfaceMesh>`, and `<FaceMesh>` lower into deduplicated CADIR `Appearance` and `AppearanceBinding` records (using `AppearancePrecedence::Outer` on occurrence and assembly-definition targets). A `<Color>` or `<Transparency>` value of another form is left out and counted by `qif/appearance.unreadable`.
- `<ViewSet>`: `<Product>/<ViewSet>` `<SavedView>` and `<View>` entries (`<Name>`, `<Home>`, `<Camera>` / `<Location>` / `<Eye>`, `<Direction>` / `<Target>`, `<Up>`, `<Scale>` / `<Height>`, `<Fov>` / `<FieldOfView>`) lower into neutral CADIR `SavedView` records with orthonormalized camera up vectors, canonical millimeter heights, radian fields of view, and at most one home view.

When exact B-rep records are complete and supported, `cadmpeg-codec-qif` lowers them into neutral CADIR topology and carriers (`Body`, `Region`, `Shell`, `Face`, `Loop`, `Coedge`, `Edge`, `Vertex`, `Point`, `Surface`, `Curve`, `Pcurve`) scaled by `mm_per_unit`, honoring `turned` orientation flags and `closed` solid/sheet classification, wiring shared-edge `radial_next` rings, and emitting only carriers referenced by lowered topology. Supported analytic/NURBS faces and curves lower without emitting `qif/brep.decode-pending`; genuinely unsupported or incomplete exact B-rep entities emit `qif/brep.decode-pending` identifying the unlowered items.

## 5. PMI, GD&T, and metrology sections

- `<DatumDefinitions>` and `<DatumReferenceFrames>`: datum labels (`<DatumLabel>`) and ordered datum reference frames with precedence and material modifiers. Lowered into neutral CADIR `Datum` and `DatumSystem` annotations bound via `<FeatureNominalIds>` and `<EntityInternalIds>` to lowered B-rep topology IDs.
- `<Features>`: three-tier feature model (`<FeatureDefinitions>`, `<FeatureNominals>`, `<FeatureItems>`).
- `<Characteristics>`: formal standard reference (`<FormalStandard>`) and three-tier GD&T / dimensional characteristic model (`<CharacteristicDefinitions>`, `<CharacteristicNominals>`, `<CharacteristicItems>`). Supported geometric tolerances (`Straightness`, `Flatness`, `Roundness`/`Circularity`, `Cylindricity`, `Coaxiality`, `LineProfile`/`ProfileLine`, `SurfaceProfile`/`ProfileSurface`, `Angularity`, `Perpendicularity`, `Parallelism`, `Position`/`TruePosition`/`Positional`, `Concentricity`, `Symmetry`, `CircularRunout`/`Runout`, `TotalRunout`, including `*Tolerance` aliases), composite lower segments (inline `<CompositeSegment>`/`<LowerSegment>` and `<CompositeOf>`/`<CompositeParentId>`/`<UpperSegmentId>` cross-references), projected tolerance zones (`<ProjectedToleranceZone>`/`<ProjectedZone>`), standard modifiers (`MMC`, `LMC`, `FREE_STATE`, `TANGENT_PLANE`, `COMMON_ZONE`, `STATISTICAL`, `ALL_AROUND`, `CF`, `UF`, `SEP_REQT`, `ACS`), and dimensional tolerances (`Diameter`, `Radius`, `SphericalDiameter`, `SphericalRadius`, `Linear`/`DistanceBetween`, `Angular`/`AngleBetween`, `Size`) lower into neutral CADIR `GeometricTolerance` and `Dimension` annotations in canonical millimeters/radians, honoring `<OtherUnits>` scoped unit overrides while preserving raw values in the `qif` native arenas. Unsupported or incomplete PMI records emit `qif/pmi.decode-pending`.
- `<Plan>`, `<Results>`, `<MeasurementResources>`, `<Statistics>`, and `<Rules>`: inspection planning, measured features and characteristics (`<MeasurementResultsSet>`), measurement resources, statistical studies, and inspection rules.

## 6. Inspection exchange contract and typed `qif` native arenas

When reading QIF 3.0 XML, `cadmpeg-codec-qif` retains typed inspection records inside the `qif` native namespace alongside neutral CADIR product definitions, occurrences, transforms, exact B-rep bodies, semantic PMI annotations, tessellations, and point clouds:

| QIF area | Native arena | Read | Write | Notes |
| --- | --- | --- | --- | --- |
| Document context & units | `documents` | yes | yes | `versionQIF`, `idMax`, `QPId`, `Revision`, `ReportNumber`, `PrimaryUnits`, `OtherUnits`, `ExternalQIFDocumentReferences`, optional `Signature` metadata, SHA-256 original/current digests |
| Product & assembly paths | `product_meta` | yes | yes | Part/assembly revisions, `QPId`s, components, `AssemblyPathSet` / `ComponentPathSet` preserving occurrence identity independent of row order or file-local ID renumbering |
| Datums & DRFs | `datums` | yes | yes | `DatumDefinitions`, `DatumTargets`, and ordered `DatumReferenceFrames` with precedence and material modifiers |
| Features | `features` | yes | yes | `FeatureDefinitions`, `FeatureNominals` (multiple split-face `EntityInternalIds` and scoped AP242 `EntityExternalIds`), and `FeatureItems` |
| Characteristics | `characteristics` | yes | yes | `FormalStandard`, `CharacteristicDefinitions` (units, zone shape, modifiers), `CharacteristicNominals`, and `CharacteristicItems` (assembly path, revision, `ExternalItem`) |
| Measurement resources | `resources` | yes | yes | `MeasurementDevices` (manufacturer, model, serial, `QPId`, dated `Calibrations` history), `Fixtures`, `Sensors`, `MeasurementRooms` |
| Rules | `rules` | yes | yes | `PlanCreationRules` kept distinct from `RefinementRules` |
| Plans & methods | `plans` | yes | yes | `OrderedPlanElement` / `UnorderedPlanElement`, acquisition (`MeasureFeatureAction`) vs evaluation/re-evaluation (`ReEvaluateCharacteristicAction`), local `PlanId` vs `ExternalPlanRef`, preferred vs alternate `ActionMethod`s and fixtures |
| Results | `results` | yes | yes | Distinct `ReportNumber` per measurement set, `ActualComponentSet`, `MeasuredFeatures`, `CharacteristicMeasurements` retaining original value, units, reported decision (never recomputed), `ExternalItem`, and actual device IDs |
| Statistics & studies | `statistics` | yes | yes | Study plan version, separate actual vs planned device evidence, supplier `ReportedStatistics`, `MeasuredValues` (1-based index exclusions) vs `MeasuredIds` (ID-bound exclusions), and scoped `Subgroups` |
| Offline validation & signatures | (diagnostics) | yes | n/a | Offline schema catalog including pinned W3C `xmldsig-core-schema.xsd` with network fallback disabled; structural signature presence never implies cryptographic verification, and editing covered bytes invalidates prior caller verification |

### 6.1 Offline validation and diagnostics

The codec never fetches remote schemas or external documents. Missing schema dependencies (including the `http://www.w3.org/TR/2002/REC-xmldsig-core-20020212/xmldsig-core-schema.xsd` import even on unsigned inputs) report `qif/validation.schema-dependency-unresolved`. Internal and cross-file checks report:

- `qif/plan.reference-unresolved`: nonexistent item IDs in ordered or unordered plans, or unresolved local/external plan references.
- `qif/resource.fixture-unresolved`: missing fixture dependency on preferred, alternate, or selected `ActionMethod` records.
- `qif/resource.device-unresolved`: absent or unresolvable actual-device evidence (kept unknown rather than substituted from planned resources).
- `qif/statistics.exclusion-invalid`: `MeasuredValues` exclusion indices outside `1..=n` (such as `0` or `n+1`), or subgroup exclusions naming IDs present only in a sibling subgroup.
- `qif/results.actual-component-invalid`: measurements whose `ActualComponentId` points to a plan/item record instead of an actual component (nominal occurrence is never substituted and decisions are never recomputed).
- `qif/results.revision-mismatch`: changed revision across nominal/item/measurement records (prior decisions cannot be inherited silently).
- `qif/results.external-item-mismatch`: cross-file `ExternalItem` pointing to an incompatible characteristic kind (such as a diameter measurement bound to a position characteristic item).
- `qif/document.signature-not-verified`: structurally present `<Signature>` not cryptographically verified by the codec, or invalidated after editing covered bytes.
- `qif/document.shared-qpid-conflict`: multiple documents sharing a `QPId` with differing content (originals are retained without overwriting or duplicating observations).
- `qif/text.characters-omitted`: a written text holds characters that XML 1.0 has no form for; the document omits them.

### 6.2 Device substitution and statistical exclusions

- Device equivalence never relies on display name or repeated file-local IDs; semantic identity uses `(manufacturer, model_number, serial_number, QPId)`.
- Exporting a study with its dependencies retains its referenced device record, calibration history snapshot, plan version, rule sets, and supplier results so later changes to another study or current calibration do not rewrite it.
- Moving a reading under `MeasuredValues` updates its 1-based exclusion index to track the moved observation; under `MeasuredIds`, the exclusion stays attached to the measurement ID. In both modes, excluded observations, exclusion reasons, and supplier-reported statistics remain intact.
