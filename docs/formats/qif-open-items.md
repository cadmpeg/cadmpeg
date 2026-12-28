<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# QIF open items

### QIF-01. Binary mesh arrays (`VerticesBinary`, `TrianglesBinary`, `NormalsBinary`)

**Question.** What byte order, element width (`f32` versus `f64`, `u32` versus `u64`), and base64 or hex framing govern `<VerticesBinary>`, `<TrianglesBinary>`, and `<NormalsBinary>` inside `<SurfaceMesh>` and `<FaceMesh>`?

**Known.** QIF 3.0 mesh elements accept binary array encodings alongside whitespace-delimited ASCII `<Vertices>` and `<Triangles>` lists, using `count` attributes and encoded binary payloads.

**Need.** Export a triangulated unit box with binary mesh encoding enabled in a QIF 3.0 authoring tool and compare the binary vertex, normal, and triangle payloads against the ASCII `<Vertices>` and `<Triangles>` export of the same box.

### QIF-02. Exact B-rep curve and surface parameterization (`Curve12Set`, `Curve13Set`, `SurfaceSet`)

**Question.** How do QIF 3.0 analytic surfaces (`<Plane>`, `<Cylinder>`, `<Cone>`, `<Sphere>`, `<Torus>`), `<Nurbs23>` knot multiplicities and weights, `<Curve12>` parameter-space curves, and `<Loop>`/`<CoEdge>` orientation flags map to canonical B-rep trim domains?

**Known.** `<TopologySet>` stores `<Body>`, `<Shell>`, `<Face>`, `<Loop>`, `<Edge>`, and `<Vertex>` nodes referencing `<GeometrySet>` `<SurfaceSet>`, `<Curve13Set>`, `<Curve12Set>`, and `<PointSet>` records by positive integer `<Id>`.

**Need.** Export a single cylinder with a through-hole and a NURBS blend face as QIF 3.0 B-rep and compare the exact `<SurfaceSet>`, `<Curve13Set>`, `<Curve12Set>`, and `<Face>`/`<Loop>`/`<CoEdge>` records against an independently validated STEP AP242 export of the same solid.

### QIF-03. Semantic PMI and GD&T linkage across `Features`, `Characteristics`, and `TopologySet`

**Question.** How do `<FeatureNominal>` `<EntityInternalIds>`, `<DatumDefinition>`, `<DatumReferenceFrame>`, and `<CharacteristicItem>` modifier records bind GD&T callouts to B-rep faces, edges, and annotation presentation planes?

**Known.** QIF splits PMI across `<DatumDefinitions>`, `<DatumReferenceFrames>`, `<Features>` (`FeatureDefinitions`, `FeatureNominals`, `FeatureItems`), and `<Characteristics>` (`CharacteristicDefinitions`, `CharacteristicNominals`, `CharacteristicItems`), linked by integer `<Id>` references.

**Need.** Export a bracket with datum A on a planar face, datum B on a cylindrical bore, and a true-position characteristic referencing datum frame `[A|B]` at MMC, then map the complete reference chain from `<CharacteristicItem>` through `<FeatureNominal>` to `<Face>` and `<ViewSet>`.

### QIF-04. `OtherUnits` scoped overrides on characteristics and measurement results

**Question.** Which elements may reference `<FileUnits>/<OtherUnits>` unit overrides, and how do per-characteristic unit attributes take precedence over `<PrimaryUnits>`?

**Known.** `<FileUnits>` provides `<PrimaryUnits>` for document-wide linear and angular scaling and optional `<OtherUnits>` entries for alternate units.

**Need.** Export a metric part carrying one inch-specified tolerance characteristic under `<OtherUnits>` and inspect the `<CharacteristicDefinition>` unit attribute and `<OtherUnits>` reference structure.
