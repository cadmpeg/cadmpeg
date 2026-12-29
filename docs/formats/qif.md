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
- `<OtherUnits>`: optional secondary unit overrides.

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

- `<TopologySet>`: `<VertexSet>`, `<EdgeSet>`, `<LoopSet>`, `<FaceSet>` (exact `<Face>` and tessellated `<FaceMesh>` referencing `<Surface><Id>` and `<Triangles>` or `<TrianglesBinary>`), `<ShellSet>` (`<FaceIds>`), and `<BodySet>` (`<ShellIds>`, `<FaceIds>`).
- `<GeometrySet>`: `<PointSet>` (`<Point>/<XYZ>`), `<Curve12Set>`, `<Curve13Set>`, `<CurveMeshSet>`, `<SurfaceSet>` (exact analytic/NURBS surfaces such as `<Plane>`, `<Cylinder>`, `<Cone>`, `<Sphere>`, `<Torus>`, `<Nurbs23>`, and tessellated `<SurfaceMesh>` with `<Vertices>`, optional `<Normals>`, `<Triangles>`, or binary `<VerticesBinary>` / `<TrianglesBinary>`), and optional `<PointCloudSet>`.

## 5. PMI, GD&T, and metrology sections

- `<DatumDefinitions>` and `<DatumReferenceFrames>`: datum labels (`<DatumLabel>`) and datum reference frames.
- `<Features>`: three-tier feature model (`<FeatureDefinitions>`, `<FeatureNominals>`, `<FeatureItems>`).
- `<Characteristics>`: formal standard reference (`<FormalStandard>`) and three-tier GD&T / dimensional characteristic model (`<CharacteristicDefinitions>`, `<CharacteristicNominals>`, `<CharacteristicItems>`).
- `<Plan>`, `<Results>`, `<MeasurementResources>`, and `<Rules>`: inspection planning, measured features and characteristics (`<MeasurementResultsSet>`), measurement resources, and inspection rules.
