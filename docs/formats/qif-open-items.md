<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# QIF open items

### QIF-01. Binary mesh arrays (`VerticesBinary`, `TrianglesBinary`, `NormalsBinary`)

**Question.** What byte order, element width (`f32` versus `f64`, `u32` versus `u64`), and base64 or hex framing govern `<VerticesBinary>`, `<TrianglesBinary>`, and `<NormalsBinary>` inside `<SurfaceMesh>` and `<FaceMesh>`?

**Known.** QIF 3.0 mesh elements accept binary array encodings alongside whitespace-delimited ASCII `<Vertices>` and `<Triangles>` lists, using `count` attributes and encoded binary payloads. `cadmpeg-codec-qif` decodes bounded base64 little-endian `<VerticesBinary>`/`<NormalsBinary>` (`f32`/`f64`) and `<TrianglesBinary>` (`u16`/`u32`/`u64`) inside `<SurfaceMesh>` and `<FaceMesh>` when `sizeBit`/`elementType` or an unambiguous `count` byte-length match is present, scaling vertices by `mm_per_unit`, normalizing non-zero normals, and validating finite values and index bounds. Ambiguous or missing-count payloads without width attributes emit `qif/mesh.binary-decode-pending`; invalid base64, mismatched counts, non-finite values, zero normals, or out-of-range indices emit `qif/mesh.invalid`.

**Need.** Export a triangulated unit box with binary mesh encoding enabled in a QIF 3.0 authoring tool and compare the binary vertex, normal, and triangle payloads against the ASCII `<Vertices>` and `<Triangles>` export of the same box.

### QIF-02. Exact B-rep curve and surface parameterization (`Curve12Set`, `Curve13Set`, `SurfaceSet`)

**Question.** Across diverse QIF 3.0 authoring tools, do exporter-specific `<Nurbs23>` knot conventions, `<Curve12>` trim domains, and `<Face>`/`<CoEdge>` `turned` flags vary when paired with procedural or offset surfaces?

**Known.** `cadmpeg-codec-qif` lowers `<PointSet>`, `<Curve13Set>` (line, circle/arc, ellipse, NURBS), `<Curve12Set>` (line, circle/arc, NURBS), `<SurfaceSet>` (`<Plane>`, `<Cylinder>`, `<Cone>`, `<Sphere>`, `<Torus>`, `<Nurbs23>` and their `*23` variants), and `<TopologySet>` (`<VertexSet>`, `<EdgeSet>`, `<LoopSet>`, `<FaceSet>`, `<ShellSet>`, `<BodySet>`) into neutral CADIR B-rep with `mm_per_unit` scaling, `turned` orientation flags, `closed` solid/sheet classification, and shared-edge `radial_next` wiring. Unsupported or incomplete exact B-rep records emit `qif/brep.decode-pending`.

**Need.** Cross-check multi-exporter QIF 3.0 B-rep outputs (for example a cylinder with a through-hole and a NURBS blend face, plus offset/procedural surfaces) against independently validated STEP AP242 exports of the same solids.

### QIF-03. Semantic PMI and GD&T linkage across `Features`, `Characteristics`, and `TopologySet`

**Question.** Across QIF 3.0 exporters, how are annotation presentation planes (`<ViewSet>`), composite feature-control frames, and projected tolerance zones encoded alongside `<DatumDefinitions>`, `<DatumReferenceFrames>`, `<Features>`, and `<Characteristics>`?

**Known.** `cadmpeg-codec-qif` lowers `<DatumDefinitions>`, `<DatumReferenceFrames>` (with precedence and material modifiers), `<Product>/<ViewSet>` saved views (orthographic and perspective cameras), and supported geometric/dimensional `<Characteristics>` (including projected tolerance zones, inline and cross-referenced composite lower segments, and standard modifiers) into neutral CADIR `SavedView` and `PmiAnnotation` records bound via `<FeatureNominal>/<EntityInternalIds>` (and `<FeatureItem>`) to lowered B-rep `Face`, `Edge`, `Vertex`, and `Body` IDs while retaining all typed records in the `qif` native arenas. Unsupported or incomplete PMI records emit `qif/pmi.decode-pending`.

**Need.** Compare real multi-exporter bracket files carrying datums, DRFs, composite frames, projected zones, and `<ViewSet>` presentation planes to verify remaining exporter-specific linkage patterns.

### QIF-04. `OtherUnits` scoped overrides on characteristics and measurement results

**Question.** Which additional elements across `<Characteristics>`, `<Features>`, and `<Results>` may carry `<FileUnits>/<OtherUnits>` references in exporter output, and what precedence rules apply when both `unitId` and `linearUnit`/`angularUnit` attributes appear?

**Known.** `cadmpeg-codec-qif` resolves `<FileUnits>/<OtherUnits>` (both direct and nested `<Units>` children) by `unitId` as well as `linearUnit`/`angularUnit`/`unit` attributes on `<CharacteristicDefinition>`, `<CharacteristicNominal>`, and `<ToleranceValue>`/`<TargetValue>` elements, converting neutral PMI values to canonical millimeters/radians while preserving raw values and unit metadata in the `qif` native arenas.

**Need.** Inspect exporter-produced metric parts carrying inch-specified tolerances and measurement results to confirm cross-exporter attribute precedence across `<Characteristics>` and `<Results>`.
