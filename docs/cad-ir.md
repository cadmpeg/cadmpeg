<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg IR (`.cadir.json`) specification

`CadIr` is the versioned JSON product representation shared by codecs, validation, diffing, and encoders. This specification defines the current required IR version `"11"`, whose wire form [`cadir-v11.md`](cadir-v11.md) states. The `cadmpeg-ir` Rust types define field-level JSON types, and `cadir_json_schema()` derives the matching JSON Schema.

Reproduction bundles are described in [repro-bundles.md](repro-bundles.md).

## Document layering

A product document has three semantic layers:

```text
CadIr
├── ir_version, scope, source?, units, tolerances
├── geometry
│   ├── topology and geometry carriers
│   └── subdivision surfaces and procedural constructions
├── model
│   ├── neutral features
│   └── tessellation, appearance, and attributes
├── design
├── process
└── native
```

`geometry`, `model`, `design`, and `process` are format-neutral. `native` is a map keyed by format ID. Each value is a map of arena name to arena. Each arena is an ID-sorted array of records with a required string `id` and codec-owned fields. The reserved `unknowns` arena stores format-specific product records. Decode-time source locations, exactness, and retained source records belong to the `SourceFidelity` sidecar. Removing a native arena requires an `IR_VERSION` bump.

`scope` is required. It records the content classes the document holds, as the object `{ "model": bool, "design": bool, "process": bool }`. A decode at depth `container`, `geometry`, `design`, or `full` records `{}`, `{model}`, `{model, design}`, or all three classes; a class the request names and the decode does not deliver is absent from the scope and charges `decode/depth.not-delivered`. A scope with `design` holds `model`, and a scope with `process` holds `design`. Each neutral arena is classed as model, design, or process. The design arenas are every arena of `design` and, in this version, `features`, `feature_input_topologies`, `feature_result_topologies`, `configurations`, `parameters`, the six sketch arenas, `spreadsheets`, and `history_bodies` in `model`. The process arenas are every arena of `process`. A document holds no record in an arena whose class its scope excludes. Readers and writers keep the scope as stated, and validation reports each breach of these rules as an Error finding. Configurations are design because they key parameter overrides and feature states by design IDs. `assets` is model because tessellation texture assignments reference assets.

`source` is absent when the document has no source-container metadata. A present source block contains `format`, `attributes`, and `dialects`. `dialects` is always serialized. It is `null` for an unclassified source and otherwise contains the complete source `DialectLayers`, including the primary and every nested or carried layer. The primary dialect namespace equals `source.format`.

The `geometry` arenas, in serialization order, are `bodies`, `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `points`, `surfaces`, `curves`, `subds`, `pcurves`, `procedural_surfaces`, and `procedural_curves`. The `model` arenas, in serialization order, are `assets`, `product_definitions`, `occurrences`, `drawings`, `semantic_annotations`, `presentation_documents`, `view_presentations`, `tessellations`, `appearances`, `appearance_bindings`, `attributes`, `pmi`, `presentation_layers`, `physical_materials`, `mass_properties`, `rigid_bodies`, `colliders`, `articulations`, `physics_scenes`, `solver_settings`, `declared_measures`, and `point_clouds`. References are string IDs. A decoded document also holds the earlier design arenas `features`, `feature_input_topologies`, `feature_result_topologies`, `configurations`, `parameters`, `sketches`, `sketch_entities`, `sketch_constraints`, `spatial_sketches`, `spatial_sketch_entities`, `spatial_sketch_constraints`, `spreadsheets`, `assembly_joints`, and `history_bodies` in memory, with `ProductDefinition.sketches`. CADIR JSON does not carry them: a CADIR write charges one `arena.omitted` loss per arena that holds a record no `design` record restates in full, and a document read from CADIR JSON holds none of their records. The loss names each record that no written `design` record restates, then each record that one restates without some of its fields, with those fields. A `design` record restates the record of its ID, or the record the decoder states it restates under another ID: a Body or timeline container the tree node of the Body or folder, an arrangement its configuration, and the name table the result topologies whose faces and edges it names. The decoder finds the fields a restater leaves out by comparing the two records, and a write charges the fields that each restater it writes leaves out ([cadir-v11.md](cadir-v11.md) §3.2). A conversion from the source file reads them as before. A conversion from a saved `.cadir.json` replays the retained source of an unedited document. Given the decode sidecar of an edited document, the SolidWorks and Fusion writers take the earlier arenas from the decode of its retained source and write into them each edit that the `design` records state of a parameter definition, a parameter value, a feature suppression, or a feature name. The SolidWorks writer leaves out a `design` edit that the earlier arenas cannot state, such as a parameter comment or a configuration, writes the other edits, and names each edit it leaves out by its path with `export:edit.dropped`. Where the retained source does not decode, no earlier arena is restored: the SolidWorks writer writes the stored part and charges `export:edit.dropped`, the Fusion writer writes the document from its `design` arenas, and the export report notes why. `cadmpeg convert --reject-lossy=export` refuses either write. For a `design` edit that the earlier arenas cannot state, the Fusion writer also writes the document from its `design` arenas, and the export report notes the path of the edit. In both cases the Fusion writer charges `f3d:writer.history-unrestored`, and where the target patches the retained source, the export report's synthesis cause states why the patch declined. Without the sidecar, the SolidWorks writer has no stored part: it synthesizes an edited document without its SolidWorks history where the target row accepts the synthesis, and refuses it otherwise, and the Fusion writer regenerates it from its `design` arenas, with the synthesis cause that the encode holds no source fidelity. The CLI ignores a sidecar that does not describe the bytes of its `.cadir.json` and charges `decode/sidecar.stale`, so a CLI conversion of an edited `.cadir.json` has no sidecar. Physics joints that only `assembly_joints` holds are not written to USD from a saved file. `subds` contains subdivision-surface control cages. Each cage outside a form's `cage` belongs to exactly one shell: a cage the source holds as an object of its own is a body of its own, with one region and one shell whose `members` list the cage and nothing else. The body is a solid where every edge of the cage borders two of its faces, and a sheet otherwise. Writers that write no cages leave the cage's body, region, and shell out with it and charge the cage's loss.

The `design` arenas, in serialization order, are `scopes`, `containers`, `features`, `sketches`, `sketch_entities`, `sketch_constraints`, `spatial_sketches`, `spatial_sketch_entities`, `spatial_sketch_constraints`, `parameters`, `spreadsheets`, `sheet_metal_rules`, `programs`, `configurations`, `arrangements`, `publications`, and `evaluations`, followed by `names`, the name table of the current geometry as `[entity, entry]` pairs sorted by entity. Their records are those of [cadir-v11.md](cadir-v11.md) §5. A design record keeps the ID of the `model` record it restates, so the `design` arenas are an identity namespace of their own, and the census, `cadmpeg diff`, and `cadmpeg query` name them `design.<arena>`. While a document holds a record in a design arena of `model`, a writer that omits `features`, a sketch arena, `parameters`, `spreadsheets`, or `configurations` of `design` charges no loss for it because those arenas restate the `model` design records. In this version, `scopes` and `containers` are also exempt while a `model` design arena holds records, although `scopes` can carry scope-only fields (`active_arrangements`, `occurrences`, and `current`) that have no `model` counterpart. A writer that omits `sheet_metal_rules`, `programs`, `arrangements`, `publications`, or `evaluations` charges `export/arena.omitted` for each one that holds records.

The `process` arenas, in serialization order, are `setups`, `operations`, `features`, `groups`, `tools`, `presets`, `machines`, `programs`, `parameters`, `toolpaths`, and `states`. Their records are those of [cadir-v11.md](cadir-v11.md) §7; no decoder fills them in this version. The census, `cadmpeg diff`, and `cadmpeg query` name them `process.<arena>`. A writer that omits a `process` arena that holds records charges `export/arena.omitted` with the taxonomy `process_record_omitted`. Reading a document walks each chain of process state bases, through the evaluations a `design` base names, under `max_state_chain_depth`.

Pcurve geometry is a parameter-space line, angular circle, angular ellipse, parabola, hyperbola, first-order harmonic, first-order hyperbolic, polar harmonic, polar NURBS, NURBS, trimmed, or signed-offset curve. Circle and ellipse carriers store independent `x_axis` and `y_axis` parameter directions; a clockwise parameterization has a negated `y_axis`. General harmonic carriers evaluate `center + cosine*cos(t) + sine*sin(t)`; general hyperbolic carriers evaluate `center + cosine*cosh(t) + sine*sinh(t)`. A polar harmonic maps first-order radial-plane and axial harmonic coefficients to `(atan2(y, x), v)` without changing the spatial curve parameter. A polar NURBS evaluates radial-plane and axial control channels with one degree, knot vector, weight vector, and parameter, then maps the radial result through `atan2`. A signed offset adds its distance along the regular basis curve's left unit normal. Point evaluation requires a finite nonzero exact basis tangent; a nested signed offset has no point evaluation.

Maps serialize with lexicographically sorted keys. Arena entries are strictly sorted by ID. Canonical serialization uses that sorted order.

## Identity and order

Entity IDs have the grammar:

```text
<format>:<scope>:<kind>#<key>
```

`format` identifies the producing codec or `synthetic`. `scope` identifies the containing source object or stream. `kind` names the entity class. `key` is the source persistent key when one exists and otherwise a positional ordinal.

Each namespace component and the key are nonempty. An ID has exactly three colon-separated namespace components before one `#`, and contains no whitespace. These syntax rules also apply to native record IDs.

IDs are globally unique across neutral and native arenas. A codec produces identical IDs for identical input bytes when run at the same codec version. When the source supplies persistent identity, IDs stay stable across unrelated arena insertion. Each ID-bearing arena is sorted lexicographically by ID. Features also carry an `ordinal` for construction order. Array order remains ID order.

## Units, tolerances, and terms

All stored lengths, coordinates, distances, radii, linear tolerances, and length-bearing parameters are millimeters. `units.length` is `"millimeter"`. All angles and angular tolerances are radians. Dimensionless quantities remain unscaled.

`tolerances.linear` is the document-wide maximum linear deviation in millimeters. Consecutive planar or spatial sketch-profile entities are connected when their oriented endpoints differ by no more than this tolerance. `tolerances.angular` is the document-wide maximum angular deviation in radians. A face, edge, or vertex `tolerance` overrides `tolerances.linear` for that entity. The override has the same maximum-deviation meaning and must be finite and positive.

| IR term          | Meaning                                                        |
| ---------------- | -------------------------------------------------------------- |
| entity           | One ID-bearing neutral, native, or opaque record               |
| arena            | A flat, ID-sorted collection of one entity class               |
| topology         | Incidence and orientation independent of geometric coordinates |
| carrier          | Geometric support referenced by topology                       |
| sense            | Orientation relative to the referenced carrier                 |
| exactness        | Fidelity class of an entity or serialized field                |
| native namespace | Source-specific data outside the neutral model                 |
| unknown record   | Format-specific product identity and related entity links      |

## Topology

The B-rep hierarchy and carrier links are:

```text
body → region → shell → face → loop → coedge → edge → vertex → point
                           │        │         │
                           │        │         └── curve?
                           │        └── pcurve?
                           └── surface
```

`Body.kind` is `solid`, `sheet`, `wire`, or `general`. A body optionally records a display name, color, and `visible`. `visible` states whether the source document displays the body. Exporters omit bodies with `visible: false` from display-oriented formats. Each record names its parent: `Region.body`, `Shell.region`, `Face.shell`, `Loop.face`, and `Coedge.owner_loop`. A body's regions and a shell's faces are the records whose parent pointer names them, and no list of them is stored. A region is a connected component of a body and lists its shells, the exterior first. A shell's `members` list its wire edges and free vertices, which name no parent. A face is an oriented bounded portion of one surface and owns loops. A loop's boundary role is `outer`, `inner`, or `unspecified`; a face has at most one explicit outer loop and may have only inner loops when the surface parameter domain supplies the exterior. An edge loop lists coedges in traversal order and may contain ordered pole-vertex uses anchored after a coedge. A vertex loop contains one unanchored vertex use and no coedges. A coedge and a pole-vertex use each own an ordered list of parameter-space curve uses. The uses of a coedge are in its traversal order, with its sense applied, and form one chain from its start to its end; the uses of a pole-vertex use follow the loop traversal. A use's optional parameter range states its interval in the traversal direction, so a decreasing range traverses the pcurve backward. Each pcurve use may record whether the source declared it isoparametric. An edge's `ends` names its start and end vertices; an edge with no `ends` is a closed edge with no vertex on a closed carrier curve. An edge optionally references a curve and canonical parameter range. A vertex references a point carrier. Point remains a separate carrier because it has independent identity and provenance.

| cadmpeg IR | ACIS/ASM | Parasolid        | STEP AP242                                                            |
| ---------- | -------- | ---------------- | --------------------------------------------------------------------- |
| body       | body     | body             | manifold_solid_brep / shell_based_surface_model / geometric_curve_set |
| region     | lump     | region           | no direct entity                                                      |
| shell      | shell    | shell            | closed_shell / open_shell                                             |
| face       | face     | face             | advanced_face                                                         |
| loop       | loop     | loop             | edge_loop / vertex_loop                                               |
| coedge     | coedge   | fin              | oriented_edge                                                         |
| edge       | edge     | edge             | edge_curve                                                            |
| vertex     | vertex   | vertex           | vertex_point                                                          |
| point      | apoint   | point            | cartesian_point                                                       |
| surface    | surface  | surface          | surface                                                               |
| curve      | curve    | curve            | curve                                                                 |
| pcurve     | pcurve   | curve-on-surface | pcurve                                                                |

### Loop and radial rings

A loop is either a nonempty `coedges` ring of distinct coedge identities or one unanchored vertex use. For every edge loop, `coedges` contains exactly one simple cycle. Each coedge's `next` and `previous` links are reciprocal and remain within that loop. Pole-vertex uses in an edge loop identify their preceding member with `after`; multiple uses after one coedge retain vector order. A vertex loop contains no coedges and exactly one vertex use whose `after` is absent.

An edge loop's traversal, with each coedge's sense applied, keeps the face on its left when viewed from the side its oriented normal points to. The oriented normal is the surface normal, reversed when the face's `sense` is `reversed`. An outer loop therefore runs counterclockwise about the oriented normal and an inner loop clockwise; on a closed solid the oriented normals point out of the material. This is the STEP `face_bound` convention after `orientation` and `same_sense` are applied, so the STEP reader and writer carry loops unchanged.

All coedges that use an edge form one closed radial ring through `radial_next`. Every member references the same edge:

- one member is a laminar boundary and points to itself;
- two members are manifold adjacency;
- three or more members are legal non-manifold adjacency.

A two-member ring may use opposite or equal senses. Equal senses produce a validation warning.

### Wires and free vertices

A wire edge appears in exactly one shell's `wire_edges` and in no coedge. A free vertex appears in exactly one shell's `free_vertices` and bounds no edge. A `wire` body contains no faces. `solid` and `sheet` bodies use face topology; `general` bodies may mix dimensionalities.

## Geometry and canonical parameterization

Surface carriers are plane, cylinder, cone, sphere, torus, NURBS, procedural, or unknown. Curve carriers are line, circle, ellipse, parabola, hyperbola, degenerate, NURBS, procedural, or unknown. Pcurves are analytic, first-order harmonic, first-order hyperbolic, polar, NURBS, trimmed, or signed-offset curves in a surface's `(u, v)` space. A subdivision surface is a Catmull–Clark control cage with vertices, edges, directed face edge uses, endpoint sharpness, edge tags, vertex tags, and sector coefficients.

Point, surface, curve, subdivision-surface, and tessellation carriers may carry a `SourceObjectAssociation`. The association records the source format, the native object identifier, and the outermost-to-innermost instance path, and nothing else: an object's name, colour, visibility, and layer have their own homes (a body's or a mesh's own fields, an appearance binding, a presentation layer, a source attribute, or the native record). The optional `geometry_role` states `independent` or `support` from source ownership. A support retains its mathematics if its owner cannot be projected; it must not become standalone geometry simply because no projected topology uses it. Absence leaves ownership unknown, and references from existing topology still establish support ownership.

Analytic surfaces carry the frame needed to interpret parameters: plane `u_axis`; cylinder, cone, sphere, and torus axis and `ref_direction`. For optional frame fields, absence means that the source supplied no stable frame. When a decoder constructs a frame, it chooses the normalized projection of the global axis with the smallest absolute dot product with the carrier axis and marks the field `derived`.

| Carrier                | Canonical parameters                                                                                 |
| ---------------------- | ---------------------------------------------------------------------------------------------------- |
| line                   | `t` is signed arc length in millimeters; `P(t) = origin + t direction`                               |
| circle                 | `t` is radians from a deterministic in-plane reference; one revolution is `[0, 2π]`                  |
| ellipse                | `t` is radians from `major_direction`; `0` is the positive major axis                                |
| parabola               | STEP conic parameter about `major_direction`; geometry uses vertex and focal distance                |
| hyperbola              | STEP conic parameter about `major_direction`; geometry uses semi-transverse and semi-conjugate radii |
| plane                  | `u` and `v` are millimeters along `u_axis` and `normal × u_axis`                                     |
| cylinder               | `u` is azimuth in radians from `ref_direction`; `v` is axial distance in millimeters                 |
| cone                   | `u` is azimuth in radians; `v` is signed axial distance in millimeters from `origin`                 |
| sphere                 | `u` is azimuth in radians; `v` is latitude in `[-π/2, π/2]`                                          |
| torus                  | `u` is major azimuth and `v` is minor azimuth, both in `[0, 2π]`                                     |
| NURBS curve or surface | parameters are the stored knot-domain coordinates                                                    |

A sketch profile boundary use (`SketchProfileBoundaryUse.parameter_range`) parameterizes its sketch entity in the sketch frame. A sketch line is parameterized from `0` at its start point to `1` at its end point, so `P(t) = start + t (end − start)`, a fraction of the line. A sketch arc or circle is parameterized by its angle in radians about its centre, measured in the sketch's `(u, v)` frame; a sketch ellipse by its eccentric angle in radians from its major axis; a sketch NURBS curve by its knot-domain coordinate.

`Curve.parameter_range` optionally retains a finite source interval independently of topology edges. Its first endpoint is strictly below its second. The interval records the bounded carrier extent; it does not restrict use of the underlying mathematical curve outside that interval.

`Edge.param_range` uses the canonical parameterization of its curve when a 3D carrier exists. An edge runs from its start vertex to its end vertex in the direction of increasing curve parameter: the first endpoint of its range evaluates to its start vertex and the second to its end vertex. An edge with no range on an open bounded curve, which has a `Curve.parameter_range` or is a clamped NURBS curve, runs in the same direction over that domain or a part of it, so its start vertex is not at the end of the domain while its end vertex is at the start. A carrier-less degenerate or tolerant edge has no canonical 3D domain; its optional range retains finite native endpoint doubles without imposing carrier-domain ordering. Full circles are anchored to `[0, 2π]`. A closed edge, whose start and end are one vertex, with no range traverses its carrier once: one revolution `[0, 2π]` of a circle or an ellipse, or the effective knot domain of a clamped or periodic NURBS curve; a placed curve takes the interval of its basis. The edge is closed over that interval only when both ends of the interval evaluate to its vertex. Periodic ranges may cross a seam by using an end value greater than the start value in the unwrapped domain. Pcurve coordinates use the corresponding surface conventions. ASM inline metadata stores `uv_offset`, a finite two-component translation in the support native chart. General metadata can also store this optional translation. Pcurve geometry includes the translation. `parameter_range` in General metadata retains its directed trim-interval meaning.

Decoders convert kernel conventions at decode:

- NX/Parasolid linear parameters expressed in meters are multiplied by 1000. Unit conversion preserves `byte_exact` status.
- CATIA cylindrical arc-length coordinates use `u = rθ` and are divided by radius. The converted field is `derived`.
- CATIA conical angular coordinates already use the canonical azimuth and are unchanged.
- Fusion ellipse phases are normalized to the major-direction origin and marked `derived`.
- Kernel full-circle intervals are re-anchored to `[0, 2π]` and marked `derived`.

NURBS surfaces store degrees, full knot vectors, pole counts, u-major control points, optional per-pole weights, periodicity flags, and whether the carrier's oriented normal is opposite `Pu × Pv`. NURBS curves store degree, full knot vector, ordered control points, optional weights, and periodicity. Knot values are finite and nondecreasing. Control-point coordinates are finite. Each knot vector has its pole count plus its degree plus one values. A present weight vector has one weight per pole. NURBS weights are finite and nonzero; negative weights are permitted. This holds for model-space, pcurve and polar NURBS carriers alike.

A periodic NURBS pcurve and a periodic polar NURBS pcurve evaluate points and derivatives modulo
the positive width of their effective knot domain. Placement and offset carriers retain that
period. A coedge pcurve use preserves its unwrapped endpoint values, including a seam crossing,
and spans at most one period in either direction with a relative span allowance of `1e-12`.
An explicit nondegenerate trim restricts the use to its stated interval. A zero-width knot domain
supplies no period and does not admit a periodic use.

An intersection-curve support side has an optional pcurve binding. A binding contains its pcurve geometry and an optional explicit mapping range. The range endpoints are finite and distinct. Endpoint order defines mapping direction and may decrease. Supporting-surface presence is independent of pcurve presence.

## Procedural carriers

Procedural entities retain construction semantics either as a surface or curve carrier or beside a solved carrier. `SurfaceGeometry::Procedural.construction` and `CurveGeometry::Procedural.construction` identify the construction that exactly defines the carrier; the referenced construction identifies that carrier in return. This bidirectional relation is required. A procedural construction with an analytic or NURBS carrier retains both the construction and its solved representation. Model-aware evaluation resolves nested offset carriers recursively and rejects reference cycles; the support normal is the normalized cross product of exact analytic, rational NURBS, or affine-transformed parameter tangents. A regular parallel offset retains that oriented unit normal for a dependent offset. Other procedural families require a solved carrier or a family evaluator. `cache_fit_tolerance`, when present, is the maximum millimeter deviation between the procedural definition and solved carrier. A NURBS surface cache can retain this fit in its optional `cache_fit_tolerance` field. A pcurve's `fit_tolerance` likewise bounds the model-space deviation after mapping the pcurve through its coedge's face surface.

Procedural surface definitions are:

- `extrusion`: directrix and sweep direction;
- `revolution`: directrix, axis, radian `angular_interval`, optional source-carried
  `angular_parameter_interval` mapped affinely to that angular interval, optional
  source-carried directrix `parameter_interval`, and `transposed`;
- `sum`: ordered curves `first` and `second` with `basepoint`; the surface is `basepoint + first(u) + second(v)`;
- `sweep`: profile and spine;
- `offset`: support surface, signed distance, and optional source-carried U/V sense enums;
- `subset`: support surface and ordered U/V parameter intervals;
- `ruled`: two directrices;
- `blend`: two optional oriented supports, optional spine, radius law, and circular, conic, or polynomial cross-section;
- `unknown`: optional opaque-record reference.

A blend radius law is constant, linear between endpoint radii, or an explicit NURBS law. An unresolved support occupies its fixed side as `null`; omission of the semantic source is reported as decode loss.

Procedural curve definitions are intersection, projection, offset, blend spine, or unknown. Intersection keeps two fixed optional support slots. Projection identifies source curve, support surface, and optional projection direction. Offset identifies its source curve, signed distance, optional support surface, and an optional fixed plane-normal direction when the source defines a free-space planar offset. Subset identifies its source curve, an ordered interval `[first, last]` on the source parameter `t`, and a sense. A subset curve runs on its local parameter `s`, which is `0` at the first trim: `s = t - first` for a true sense and `s = last - t` for a false sense, over `[0, last - first]`. The subset's solved cache, `Curve.parameter_range`, the `Edge.param_range` of each edge on the subset, and each coedge use-curve interval on it are on `s`. A codec whose trimmed-curve record keeps the source parameter maps between `t` and `s` at decode and encode.

## Source-fidelity annotations

`SourceFidelity.annotations.streams` interns source stream names. `SourceFidelity.annotations.provenance` maps a product or retained-record ID to a stream index, byte offset, and optional source tag. Stream indices must resolve.

`SourceFidelity.annotations.exactness` maps an entity ID to entity exactness plus field overrides keyed by serialized field path. Exactness values are:

- `byte_exact`: directly represented source data, including declared unit conversion;
- `derived`: deterministic computation from byte-exact inputs;
- `inferred`: selected from context or convention;
- `unknown`: source fidelity remains unresolved.

Absence from sidecar exactness means `byte_exact` for a decoded source-backed value. A field override takes precedence over entity exactness. Codecs record every decoded entity and field whose exactness is `derived`, `inferred`, or `unknown`. Source-less product documents omit the source-fidelity sidecar. Annotation keys resolve to globally identified product entities, retained source records, or records inside the delta of an evaluation or a process state, keyed `<qualifier id> <record id>` (`docs/cadir-v11.md` §3.2). Unknown field paths are warnings so additive product fields remain readable.

## Neutral feature model

Each feature and design parameter has an optional `product_definition` reference to its owning product definition. The reference must name an existing definition. The owning frame is that product definition's frame. An absent reference leaves product ownership unresolved. The parameter `owner` reference names its consuming feature and is independent of product ownership. Every output body of a feature with a product owner must occur in that definition's `bodies` list. Features without outputs can have product owners. Product ownership does not imply a body output or a dependency edge.

Each feature has an ID, source-history `ordinal`, optional name, suppression state, optional parent, output bodies, a neutral definition, and optional `native_ref`.

`insert_component` introduces one resolved occurrence. `insert_components` retains a component insertion selection. Its `native` state carries a nonblank format-native expression with unresolved membership. Its `resolved` state carries every inserted occurrence, and its `partial` state carries the known occurrences with unresolved membership retained by the complete native expression. Known occurrence lists are nonempty and distinct, preserve source order, and reference the model's occurrence arena.

Neutral definitions include directly stored geometry, solid and surface construction, direct editing, body composition, sketches, datums, holes, and patterns. A stored-geometry feature identifies retained exact bodies as outputs. A body extraction identifies the source body selection independently of its copied outputs. One `unresolved` definition covers every operation kind that is established without its construction operands; its `family` field names the kind, such as `datum_plane`, `datum_coordinate_system`, `loft`, or `freeform_surface`. A Boolean combination whose operation or operand construction cannot be completed retains the `combine` family as an unresolved operation. An edge fillet consumes an edge selection; a face blend keeps its two support-face selections distinct. Both carry a constant, variable, or unresolved radius law. `sew_bodies` joins an ordered body selection and carries an optional nonnegative gap tolerance. It remains distinct from `knit_surface`, whose operands are selected faces. `unstitch_faces` separates each selected face from its body into an individual surface body. A historical body set is ordered when each resolved body corresponds to the native member at the same position. A historical unordered body set records the resolved body membership and the ordered native members separately when only collective membership is established. A generated body set pairs each body of an intermediate regenerated feature result with the native member at the same position. An occurrence body selection names bodies of the prototype of a placed occurrence, in the frame of that occurrence. Its `occurrence_path` holds the native keys of nested occurrences, outermost first, as in an occurrence operand container; the path is empty when the prototype of the occurrence owns the bodies. The occurrence and each body reference the model. A surface trim retains independently resolved face, path, and inside-or-outside region semantics. A surface extension independently retains its face selection, positive distance, and natural, linear, or perpendicular continuation law. A surface untrim retains its face selection, all, interior, exterior or selected trim loops, and signed exterior-boundary extension. `trim_bodies` keeps target and tool body selections distinct and records a forward, reverse, or unresolved retained side. `native` holds a feature with no neutral definition and carries its source kind, parameter map, and non-parameter property map. Length wrappers are millimeters and angle wrappers are radians.

A `form` operation owns one checked construction. Complete membership stores its ordered cage IDs in the `value` array of the `cages` `complete` arm; a known empty session stores `[]`. Partial membership stores canonical `observations` and a `membership` object in the `value` of the `cages` `retained` arm. The membership states its known cardinality when available, its source, assumed, or unknown order, and its confirmed member positions. Decoded observations outside membership are candidates. Every decoded member and candidate references an existing subdivision cage.

`inputs` retains exact native parameter expressions, ordered qualified references, and native counted lists with their original member positions. Reference evidence records its source, role, slot, optional run position, inline type, and local, segment, or document target. Document targets retain their asset, type, link and version text. Position and cardinality evidence retain conflicting claims without selecting a second cage list. A position source identifies the native list when its path establishes that association. Resource evidence retains independently named resources. Each observation retains qualified native paths and its decoded cage or resource availability. Resource entries keep their literal archive spelling and a typed native anchor. Identity rewriting visits all typed cage and native references, including absent native endpoints. Parameter expressions, foreign link text and archive entry text retain their literal values.

Complete constructions with additional evidence carry `cage_inputs`. Its selected observation IDs agree with the `value` array in the `cages` complete arm. Complete cage arrays contain distinct IDs, and every supplemental position and cardinality claim agrees with complete membership. The adapter checks agreement, distinct observation IDs, resource availability and membership positions at admission. JSON Schema enforces array uniqueness and structural variants; cross-field agreement and indexed membership constraints remain admission checks. `FormConstruction::default()` represents unknown membership. `complete` admits an ordered cage array, and `try_new` checks explicit inputs, observations and membership. `committed_cages` returns selected decoded cages; `referenced_cages` also returns decoded candidates. The Rust owner is `cadmpeg_ir::features::form::FormConstruction`.

Datum planes retain their operation family when placement is unresolved and carry a model-space frame when resolved. A solid primitive is defined in its feature frame: a cylinder or cone has its base centre at the frame origin and its axis along the frame z axis. Its optional `placement` is the rigid local-to-model transform of that frame; an absent placement leaves the frame unresolved. Extents are one-sided, two-sided, or symmetric around the profile plane. Planar extrusion starts and terminations carry an optional `source`: `work_plane`, `work_point`, or `face_surface`. A `face_surface` supplies the stored planar carrier with its native target reference; the selected body's face identity stays native. Each side carries a one-sided termination law: unresolved, blind, through-all, through-next, to-first, to-last, to-face, to-vertex, to-plane, offset-from-face, to-shape, or angular. A symmetric side is mirrored across the profile plane; its blind length or angular travel states the total travel split evenly around the plane. An extrusion side additionally carries an optional draft angle, measured from the profile plane outward along that side's travel, and an optional signed offset from its terminating geometry; an absent draft leaves that side's walls parallel. Revolution sides carry termination laws only. The fixed angles of a revolution total at most one turn. A total up to 1e-12 rad above 2π counts as one turn. Holes travel on one side only and state a bare termination law. Boolean operations are join, cut, intersect, or new-body. Profiles reference unresolved, native, sketch, or solved-face identity. Paths reference unresolved, native, sketch, edge, or curve identity. Projected curves retain unresolved directionality independently of an absent explicit direction vector. Draft faces, neutral plane, pull direction, angle, and side state resolve independently. Filled-surface boundaries, supports, continuity, and merge state also resolve independently. Continuity is a nonempty ordered list of boundary conditions. Each condition is `contact`, `tangent`, or `curvature`; tangent and curvature carry an optional positive dimensionless weight. Contact carries no weight. An absent weight means the source weight is unresolved. Conditions serialize as objects with `kind` and, when resolved, `weight`. Uniformity of the complete condition includes its weight. Boundary surfaces retain their operation family when their directional curve networks are unresolved. Surface-knit operands, entity merging, solid conversion, and tolerance resolve independently. Edge fillets use constant or sampled variable radii. Full-round fillets keep a center-face selection and two side-face selections; each side is explicit, automatic, or unresolved. Chamfers use distance, two distances, or distance-angle and retain reference-side reversal only when resolved. Hole entry and optional exit shapes are simple, chamfered, counterbored, or countersunk. Patterns are linear, circular, or mirrored.

A `replace_face` construction keeps target faces and replacement support faces in distinct operands. Its optional Boolean `tangent_chain` controls inclusion of faces tangent to the targets. Absence leaves that control unresolved; a present value is `true` or `false`.

A `split_body` operation carries an optional `extend_tool` Boolean. A present value selects whether to extend the splitting geometry through the target bodies. An absent value leaves extension unknown.

A `thicken` construction independently retains its selected faces, positive total thickness, travel side, tangent-chain setting and solid result. Missing result or tangent-chain fields leave those settings unresolved. `SolidFeatureResult` describes new-body construction or a Boolean operation with its target-body selection and is shared by coils and thickens. A symmetric Thicken splits its total thickness evenly across both sides.

Linear pattern counts define grid positions, including the seed at `(0, 0)`. An absent second direction has one position. `omitted_instances` is an optional array of zero-based `[first, second]` grid coordinates. Each coordinate is in bounds and distinct, and `(0, 0)` is excluded. An absent or empty array omits no position. The retained instance count is the product of the direction counts minus the number of omitted coordinates. Length conversion preserves these coordinates. A direction with `symmetric` set to `true` places its instances on both sides of the seed. Its coordinate `0` is the seed, an odd coordinate `k` is `(k + 1) / 2` spacings along the direction, and an even coordinate `k` above zero is `k / 2` spacings against it. An even count therefore places `count / 2` instances along the direction and `count / 2 - 1` against it. An absent `symmetric` is `false`: coordinate `k` is `k` spacings along the direction.

Curve-driven patterns can retain independently decoded controls in `curve_driven_partial.parameters`: optional path, count, adjacent spacing, source distance, extent mode, reversed direction, path orientation, and source start parameter. Missing controls stay absent. A `native` pattern seed retains a source selection whose entity kind remains unresolved.

A revolution turns about `axis`, the line through `axis.origin` along `axis.direction`. A positive angle turns right-handed about that direction: counter-clockwise when viewed from the tip of the direction back toward its origin. A profile point on the +x side of an axis along +z therefore moves toward +y. The profile is at angle zero. `one_sided` travel runs from zero to its positive angle. `two_sided` travel runs from zero to `first` in the positive sense and from zero to `second` in the opposite sense, so `first` is the side that a positive turn reaches. `symmetric` travel runs from minus half of its angle to plus half of its angle.

An extrusion starts on its profile plane, on a plane at a signed offset from the profile plane, on a selected face, or on a plane that has no face identity. A to-plane termination and a from-plane start each carry the model-space frame of that plane: an origin in millimeters, a normal, and a `u_axis` in the plane. The normal and `u_axis` are orthogonal and need not have unit length. Each also names the native record that stores the plane. This extrusion starts on the plane z = 40 mm and ends on the plane z = 100 mm:

```json
{
  "definition": "extrude",
  "profile": { "kind": "native", "value": "native:profile" },
  "direction": { "kind": "profile_normal" },
  "start": {
    "kind": "from_plane",
    "plane": {
      "origin": { "x": 0.0, "y": 0.0, "z": 40.0 },
      "normal": { "x": 0.0, "y": 0.0, "z": 1.0 },
      "u_axis": { "x": 1.0, "y": 0.0, "z": 0.0 }
    },
    "native": "native:start-plane"
  },
  "extent": {
    "kind": "one_sided",
    "side": {
      "termination": {
        "kind": "to_plane",
        "plane": {
          "origin": { "x": 0.0, "y": 0.0, "z": 100.0 },
          "normal": { "x": 0.0, "y": 0.0, "z": 1.0 },
          "u_axis": { "x": 1.0, "y": 0.0, "z": 0.0 }
        },
        "native": "native:end-plane"
      }
    }
  },
  "op": "join"
}
```

Ordered resolved and historical body sets store nonempty member rows. Each row pairs one body identity with one nonblank native member string. Body identities and native member strings are unique within the set. Historical unordered sets retain separate body and native-member collections with equal nonzero counts and unique members; no positional correspondence is implied.

A configuration feature evaluation is `suppressed` or `active`. A suppressed evaluation has no outputs. An active evaluation owns its output list, which may be empty. Dependencies and the feature definition remain present independently of the evaluation state.

A sheet-metal base flange places its thickness along the profile plane's positive normal (`forward`), along its negative normal (`reverse`), or split equally across both sides of the plane (`symmetric`). The operation omits unresolved `thickness` and `side` fields independently.

`SheetMetalAttachedPlate` builds a flat plate from its profile, thickness, and side. Its attachment selects the existing sheet edge. It has no Boolean operation or bend dimensions. `SheetMetalBend` names that plate and selects the attachment edge in its own input topology. It builds the joining bend region with its inside radius, relief, and transition. Replay the plate first, then its bend. The pair transfers together; an unresolved member keeps both members native. Each historical attachment selection identifies its own feature's input topology row.

`SheetMetalUnfold` flattens selected existing bends while its stationary face stays fixed. `all_bends: true` selects every bend; otherwise `bends` supplies the selected bend faces. `neutral_factor` is the neutral-axis offset divided by the sheet thickness. Each optional construction input can remain absent independently. `SheetMetalRefold` restores the bends of its `unfold` feature. A resolved source is a preceding `SheetMetalUnfold` in the Refold dependencies.

A `sheet_metal_corner` operation names one preceding `sheet_metal_bend` feature through `bend`. The bend occurs in the corner's dependencies. Its explicit `effect: "unchanged"` states that the corner preserves the input body geometry and topology. It creates no faces, edges, or vertices. Source controls and dimensions remain in source properties and native records when they have no neutral construction meaning. An unchanged corner requires no generated result topology.

Loft guidance is a guide-path list or one centerline path. An empty guide-path list means unguided. Guide paths and a centerline cannot coexist.

A sketch native operand has a nonempty native kind and an optional field. A present field has a nonempty name and an optional role. A role exists only within its field.

`native_ref` identifies the full-fidelity native record corresponding to a neutral projection. The neutral definition keeps its own meaning. A checked native link with a format prefix resolves to a record when the document holds that format's native namespace. A key with no format prefix is accepted. When the document holds no native namespace of that format, as after a conversion through a format that carries no native records, the link is provenance and needs no record.

`source_content` retains the ordered mixed content of a feature. Parameter items
reference entries in the document parameter arena. A referenced parameter may
be owned by another feature, including a global equations node, and may occur
more than once when the source serializes repeated consumption slots.

`MeshGenerateFaceGroups` records a mesh source selection and independently optional generation settings: Fast or Accurate method, angle threshold in radians, absolute boundary tolerance in millimetres, and minimum group area as a fraction. Absent settings remain unknown, and stored inactive settings survive. `MeshCombineFaceGroups` records the source selection of groups to combine. Both reuse `MeshSelection`: whole tessellations, a native expression with optional ordered group selectors, or an unavailable source identified by its feature. Feature-owned parameters retain the original expressions, quantities and identities. Saved triangle partitions remain on tessellations. Native selections retain their history state for later resolution.

## Assembly joints

An assembly joint grounds one connector, or connects two connectors through a paired family. Each connector holds an operand and a frame. The frame is in the operand container's own coordinate space: the document root, the prototype of a local occurrence, or the external document. It is not composed with the occurrence placement; the connector's model-space frame is the occurrence placement applied to the frame. An operand container is the document root, a local occurrence, or an external document. An occurrence container optionally holds `occurrence_path`: the native keys of the nested occurrences, outermost first, that lead from the prototype of the occurrence to the document that owns the object. An absent path means that the prototype of the occurrence owns the object. The path identifies the placement of a part that is placed more than once; placement transforms stay on the occurrences.

`plane_coincidence` makes the two connector planes coincident. The z axis of each connector frame is the outward normal of its plane, and the frame origin lies on the plane. `sense` is `opposed` (`z₁ = −z₀`) or `aligned` (`z₁ = z₀`). The optional `offset` is the signed separation `(origin₁ − origin₀) · z₀`. `axis_coincidence` makes the two connector axes coincident. The z axis of each connector frame is the axis direction, in either sense, and the frame origin lies on the axis. `insert` makes the two circle axes coincident. The z axis of each connector frame is the normal of its circle, and the frame origin is the circle centre; both origins lie on the line that the z axis of the first connector frame spans. `sense` is `opposed` or `aligned` as for a plane coincidence, and the optional `offset` is the signed separation `(origin₀ − origin₁) · z₀`. `tangent` makes a cylindrical face of the first connector touch the plane of the second connector. The z axis of the first connector frame is the cylinder axis and its origin lies on that axis; the z axis of the second connector frame is the outward plane normal and its origin lies on the plane. `contact` is `outside` (the cylinder lies on the side that the plane normal points to) or `inside` (the opposite side). The cylinder radius is the radius of the referenced face. `point_on_axis` puts the origin of the first connector frame at the optional `distance` from the axis that the z axis of the second connector frame spans.

The optional `drives` list the motors and springs of the joint. Each drive acts on one rotation about, or one translation along, the x, y, or z axis of the first connector frame. Its output is `stiffness · (target_position − position) + damping · (target_velocity − velocity)`, limited to `max_force`, and it is applied as a force or as an acceleration. Rotations are radians and translations millimetres; stiffness is newton millimetres per radian or newtons per millimetre, damping is newton millimetre seconds per radian or newton seconds per millimetre, and the force limit is newton millimetres or newtons. An absent limit is unlimited.

A gear joint's optional `ratio` is the rotation of the second gear per rotation of the first, each about its own revolute axis: negative when the gears turn opposite ways, `-N0 / N1` for external gears with `N0` and `N1` teeth. A rack-and-pinion joint's `ratio` is the pinion rotation in radians per millimetre of rack translation: positive when the rack moves along its slider axis as the pinion turns positively about its revolute axis. Each ratio is nonzero. The optional `coupled_joints` of a gear or rack-and-pinion joint are empty, when the coupling acts on the connectors directly, or name two other joints of the `assembly_joints` arena: for a gear joint the joints of the first and the second gear, and for a rack-and-pinion joint the joint of the pinion and the joint of the rack, in that order. Validation checks the count and the references, not the kinds of the coupled joints.

The optional `driving_parameter` names the design parameter whose value drives the offset, distance, or angle of the joint. It resolves in the `parameters` arena. The optional `frame_sense` of a paired joint's `operands` states how the z axes of the two connector frames mate when the joint is solved: `aligned` is `z₁ = z₀` and `opposed` is `z₁ = −z₀`. A grounded joint has one connector and no `frame_sense`. When the kind states its own `sense`, as a plane coincidence or an insert does, `frame_sense` equals it or is absent.

## Declared measures

A declared measure names a quantity and its target bodies or product definition. Volume is in cubic millimetres. Solid, wetted and sheet area are in square millimetres. Solid and sheet centroids are in millimetres. `label` retains the source description, and `native_ref` names the source record. `basis` states whether the value can predate the bodies: `validation`, a value written with the bodies for a reader to check a transfer against (a STEP validation property); `cache`, the source's own last computation, which an edit after it leaves stale (the volume and area a SolidWorks part stores with its mass properties). An absent `basis` states neither.

`precision` is an optional nonnegative bound within which the stored value holds the value the source computed, in the quantity's units and, for a centroid, for each coordinate. A declared comparison adds this bound to the measured numeric error and model uncertainty, and for a centroid adds the distance it bounds, `precision` times √3; an absent bound contributes zero.

## Point clouds

A point cloud holds measured or sampled points. `definition` names the product definition that holds it, in whose frame the points lie; that definition exists and its storage is not `external`. `positions` holds at least one point, in document length units. `normals` and `colors` are empty or hold one value for each point. Each channel has a name that is unique in its point cloud and one finite value for each point, in point order; channels hold per-point scalars such as intensity, confidence, or a classification code. `name` is the source's display name, `color` the point cloud's own display colour apart from the per-point `colors`, and `visible` whether the source displays it. A presentation layer item `point_cloud` names a point cloud of the model.

## History bodies

A history body is a body that only an earlier state of a source history holds, such as the result of a feature that a later feature consumes. The `history_bodies` arena lists them. A history body has an `id`, a `state` with the `ordinal` of the state, oldest state first, and its source `identifier`, an optional `produced_by` feature, an optional `consumed_by` feature, an optional `state_of` model body whose earlier state it is, and a `topology`.

The `topology` holds one `body` and the `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `surfaces`, `curves`, `pcurves`, and `points` of that body. Every reference in the `topology` names a record of the same `topology`. A carrier in the `topology` states solved geometry and has no procedural construction. The identity of each record of a `topology` differs from every identity in the arenas of `model` and from every identity in the `topology` of another history body. `produced_by` and `consumed_by` name members of `features` and state the origin of the body: `produced_by` makes it the body as it stands after that feature, and `consumed_by` makes it the body as it stands before that feature. A history body names at least one of them, and a body that one feature produces and a later feature consumes names both.

The arenas of `model` other than `history_bodies` never hold a record of a history body. A writer, a measurement, and a tessellation read those arenas only, and a history body adds no export loss. Validation checks each `topology` as a model of its own with the topology, reference, and identity checks, and reports a reference that leaves the `topology` as an unresolved reference. The census lists `history_bodies` when the arena holds a record.

## Physical properties

Physical records describe a target: a body in its own coordinates, an occurrence in the coordinates of its prototype, or a definition in its own coordinates for every placement of it. Masses are kilograms, densities kilograms per cubic metre, positions millimetres, and moments of inertia kilogram square millimetres.

A physical material states an optional density, static and kinetic friction coefficients, and a restitution coefficient. Mass properties state an optional mass, density, center of mass, principal moments of inertia with an optional rotation to the principal axes, and material. A stated mass takes precedence over a density, and a density over the density of the material. Mass properties, a rigid body, and a collider name a target: a body in its own coordinates, an occurrence in the coordinates of its prototype, or every placement of a definition in the definition's coordinates. A rigid body marks its target as one body that moves in a simulation; it states whether it is kinematic and whether it is enabled, an optional initial linear velocity in millimetres per second and angular velocity in radians per second in the coordinates that the target's placement maps into, and whether it starts at rest until a contact or a force wakes it. An articulation names the root of a tree of rigid bodies that the joints connect and that the simulation solves as one system: a body in the tree, or an occurrence or a definition that holds the tree. A collider marks the geometry of a target for contact, with a contact shape (the geometry itself, a convex hull, a convex decomposition, a bounding box, a bounding sphere, a simplified mesh, or an application-defined approximation), an enabled state, and an optional material.

A physics scene states the gravity that acts on its rigid bodies: an optional unit direction in model coordinates and an optional magnitude in millimetres per square second. An absent direction acts against the up axis, and an absent magnitude is standard gravity, 9806.65 millimetres per square second.

Solver settings hold the properties that one solver schema states for one record, for a solver such as `physx` and a schema with its instance name, such as `PhysxLimitAPI:angular`. The target is a physics scene, an occurrence, a definition, a body, a collider, a `Joint` feature of the design, a physical material, or an articulation. A property value is a bool, an integer, a real or a list of reals with a dimension, an unbounded real, a token or a list of tokens, or a list of targets. A dimension states the exponents of length, mass, and angle: a value with exponents `(l, m, a)` is in millimetres to the power `l`, kilograms to the power `m`, and radians to the power `a`. Each target, in the settings and in their values, names a record of the model, or, for a joint, a feature of the design whose operation is a joint.

## Native namespaces

A native namespace is a map of arena name to arena.

Fusion native data includes ACT, Design, persistent-reference, sketch-link, construction-recipe, and ASM-history records. SOLIDWORKS native data includes feature histories and feature-input lanes. Inventor native data includes RSe segment inventories, OLE property sets, Protein package assets, external-reference records, presentation joins, and design-parameter, sketch, and feature arenas. Bare SAT streams retain ASM-native topology and unknown SAB records under `native.sat`.

NX native data retains the ordered UG_PART segment index with validated compressed-stream, body-image alias, and role-classified OM-section links. Parasolid attribute-class declarations keep exact field descriptors, topology attribute-list ownership, and counted integer, binary64, and string value records. OM retention covers internally pointed record-area headers and byte identities; object-ID-bounded records; section-scoped class and member declarations with bounded registry suffixes and structured class-layout fingerprints; offset-only store control and column blocks with atomic store-local class-selection lanes; ordered references to uniquely resolved object records and parameter declarations; product-terminated control indices; and complete counted same-store block-index lanes.

Feature-operation records are exactly bounded and ordered. They retain separately identified post-label payloads, ordered self-framed payload strings, typed simple-hole templates, variable-cardinality duplicated scalar lanes, shared construction identities, redundantly witnessed simple-hole planar placements and same-store construction-block references, resolved datum-coordinate-system construction lanes, exact operation-input block reuse, ordered body-reference field occurrences, sketch payload-to-data-block references, extrusion profile-reference lists, shifted-IEEE extrusion scalar headers, typed post-body scalar triples, labels with four object-index slots, unambiguous primary-body writers, and ordered Boolean target/tool bindings. Indexed-store product and version headers remain with those records.

Sketch retention reconstructs exact payloads across ordered column boundaries, including framed sketch scalar and name fields, name-delimited scalar groups, and complete named two-dimensional sketch points. Expressions keep exact-name links to object-ID-bounded parameter declarations, parsed parameter indices, qualifiers, declaration-local constant literals, formulas, dependencies, and values. Ordered operation-input-to-parameter bindings, framed entity strings, ordered entity-reference occurrences with resolved same-section targets, grouped persistent handles, indexed external-reference handle sets, end-anchored external child-part strings, arrangements, and typed part attributes travel with the same namespace.

NX datum-coordinate-system payloads retain complete framed scalar fields with exact source offsets. NX assembly placement records retain complete frame bytes, row-major matrices in their serialized translation unit, labels, UUIDs, and container-image offsets. Native validation checks all derived fields against the frame bytes. NX JPEG previews with valid bounded marker structure and embedded TIFF material textures transfer to exact neutral document assets. NX native data retains TIFF metadata and exact QAF stored-path-to-logical-material-path catalog relations. Those relations identify texture assets and logical names and leave body and face appearance assignment to the neutral appearance model. Topology-owned Parasolid type-81 attribute instances retain exact class relations to same-stream type-79 definitions selected by their serialized discriminators. Class-specific field-value roles remain native-only. Byte layout for these records lives in [`formats/siemens_nx.md`](formats/siemens_nx.md).

Native records retain typed references into the neutral model. Format-neutral consumers treat foreign native records as opaque. An exporter preserves a supported namespace or reports its omission as loss. Native IDs participate in global uniqueness. A consumer that does not know a namespace still processes the neutral model and treats that namespace as opaque.

## Presentation, attributes, and source fidelity

A tessellation is a triangle mesh, and its `of` states what it is: `body`, the display of one body and the `faces` it covers; `display`, the display of a product definition's geometry, tied to no one body; `definition`, a mesh body that is itself geometry of its `definition`, with its own `name`, `color`, and `visible`; `pmi`, the drawing of a presentation PMI annotation; or `unresolved`, a mesh whose role the decoder did not read. A `display` or `definition` mesh names a definition whose storage is not `external`, a `pmi` mesh a presentation annotation, and an `unresolved` mesh states no `state`. A product definition owns the meshes whose `of` is `definition` naming it; it lists no tessellations. Appearances describe visual or physical assets. Appearance bindings assign appearances to topology entities, tessellations, triangle groups, or native source carriers. A triangle-group target names a tessellation and the `source_id` of one of its triangle groups, and takes precedence over a binding of the whole tessellation for the triangles of the group. A binding's optional `visible` field is `None` when the source provides no binding-level visibility value and is `false` when that binding is explicitly hidden; binding visibility does not change visibility on a shared geometry carrier. Drawings preserve page, view, and annotation entities. A drawing's optional `visible` field is `None` when the source provides no drawing-level visibility value and is `false` when that drawing entity is explicitly hidden; drawing visibility does not change visibility on its relationships or contents. PMI annotations preserve semantic and graphical annotation entities. A PMI annotation's optional `visible` field is `None` when the source provides no annotation-level visibility value and is `false` when that annotation occurrence is explicitly hidden; annotation visibility does not change visibility on a shared geometry or tessellation carrier. Presentation layers group model or presentation items. A layer's optional `visible` field is `None` when the source provides no layer-level visibility value and is `false` when the layer is explicitly hidden; layer visibility does not change visibility on its assigned items. Attributes attach source-native values to supported targets.

A `definition` target is a product definition as a whole, with no path. A binding's `precedence`, `outer` or `nearest`, states how it stands against what the definitions it places state under its target; it is stated on an `occurrence` target, a `definition` target that owns an occurrence, and a `body` or `tessellation` target with a path, and on no other. An arrangement's instance appearance states the same `precedence` beside its `appearance`.

A drawing's `sheet` holds positive width and height in millimetres and ordered,
uniquely named title-block fields. A page can obtain its sheet through its
`template` identity. `curves` is an ordered collection in the owning view frame:
X right, Y up, millimetres before view scale and rotation. Each curve has required
`visible` or `hidden` visibility and `projected_model_edge`, `cosmetic`, or
`center_line` source. Its optional `displayed` flag is independent presentation
visibility. Geometry is a finite line, a positive-radius circle, or an arc with
three distinct points on its circle within relative radial error 1e-9.

`template_geometry` belongs only to templates and holds ordered curves and
baseline-positioned texts in physical page millimetres, X right and Y up. It
reuses `DrawingCurveGeometry` in this page frame. Each text has a resolved string,
finite baseline position, and an optional positive em height in millimetres. `x_direction`
belongs only to view, projection, section, or detail drawings and gives their
finite nonzero horizontal model direction.

A semantic dimension has one `dimension_kind`, optional `value`, format,
`text_override`, signed nonzero `upper_tolerance` and `lower_tolerance`, and text
position. Linear values and tolerances are millimetres; angular values and
tolerances are degrees. Its `reference_anchors` is empty or contains two ordered
finite page-space reference points in millimetres. A nonempty pair requires a
typed dimension owner. Anchors do not define dimension lines, arrows, or text
orientation. Annotation `text_style` holds an optional positive physical em
height and optional stored font family without substitution. No second dimension
kind, unit selector, or sheet-size field exists.

`Tessellation.triangles` preserves source winding. Each triangle index addresses
`vertices`. `feature_edges` is the
source-classified undirected feature-edge set. The list is lexicographically
sorted. Each pair is strictly ascending, unique, and indexes `vertices`; an
ordinary triangulation edge is absent unless the source classifies it as a
feature. `normals` is empty or parallel to `vertices`. `corner_normals` is empty
or parallel to the flattened triangle corner sequence. Corner normals preserve
normal seams without duplicating vertices and take precedence when an exporter
supports only one normal domain.

`triangle_groups` is empty or is an ordered partition of all triangle ordinals.
Each group is nonempty, its ordinals are strictly increasing, and a nonempty
`source_id` is unique within the tessellation. A group's optional `face` names
the B-rep face whose triangles the group holds. The tessellation is then `of`
a `body`, the face is a face of that body, and it is a member of the arm's
`faces` when that list is not empty. Each face names at most one group of a tessellation.
`texture_assignments` associates
one source texture resource and asset with each nonempty, strictly increasing
triangle subset. Nonempty texture-resource identities are unique. Anonymous
assignments use an asset at most once. Distinct source resources can use the
same asset. Assignment subsets do not overlap, and an omitted triangle has no
direct texture assignment.

`texture_coordinates` holds named sets of `(u, v)` values. A `vertex` set has
one value for each vertex, and a `corner` set one value for each triangle
corner, in the flattened triangle corner sequence. Set names are unique within
the tessellation. `TextureMap2d.coordinates` names the set that a texture
mapping reads; when it is absent, the mapping reads the source's default set.

A tessellation channel stores `count` fixed-width values in `data`. A vertex
channel uses implicit vertex-order addressing and has no `indices`. A corner
channel has one selector for each triangle corner, and a triangle channel has
one selector for each triangle. Every selector is less than `count`; the
selected value is the channel element at `selector`.

An unknown product record has an ID and related entity IDs. Source offset, byte length, digest, and retained source bytes belong to the matching `SourceFidelity.retained_records` entry. Source-only records may omit a product record. Retained sidecar bytes use standard RFC 4648 base64 with padding and no line breaks. Native byte strings that are product values and tessellation byte channels remain product data.

## Validation

Validation uses reference lookup and in-IR arithmetic. It checks:

- non-empty globally unique IDs and strict arena ordering;
- document and per-entity tolerance bounds;
- all neutral and native references;
- loop closure, radial-ring closure, and same-edge radial membership;
- wire-edge and free-vertex ownership;
- reachability of surface, curve, pcurve, and point carriers;
- structural validity of subdivision surfaces and their source associations;
- directed, closed subdivision face rings with continuous endpoints;
- annotation entity, stream, and field-path integrity;
- canonical periodic parameter domains;
- edge curve endpoints at the edge's vertices, in the edge's direction;
- finite coordinates, unit directions, positive radii, and NURBS shape invariants;
- tessellation channel and index bounds, canonical feature-edge pairs, and
  vertex- and corner-normal cardinalities;
- native record counts, IDs, links, and payload spans;
- opaque payload length and SHA-256;
- retained-record byte length and SHA-256 digest.

Structural failures are errors. Same-sense two-member radial rings, unknown annotation field paths, and tolerances outside sane canonical ranges are warnings where the representation remains unambiguous. `ValidationReport::is_ok()` is true when no error or blocking finding exists. Decode and export loss notes are reported separately and leave this predicate unchanged.

## Version policy and JSON Schema

Readers accept exactly `ir_version: "11"` ([`cadir-v11.md`](cadir-v11.md) §3.6). The `geometry.subds` arena is required, including when empty. Source annotations and retained records are excluded from the neutral product model. Recursive affine-transformed curve and surface carriers preserve exact source parameterization under occurrence placement. Maintainers select the IR version for each release. After a release, removing or renaming a product field, or changing its type, units, parameterization, or invariant, requires a new IR version. New product fields carry identity, units, ordering, reference, and validation contracts.

`Sweep.section` is a required sum type and `Sweep.sections` is a same-typed list. A sweep section is unresolved, references a `ProfileRef`, or owns generated section geometry. A generated circular region stores its outer radius and optional inward wall thickness.

JSON Schema is generated per IR version by `cadmpeg_ir::cadir_json_schema()`, which requires the crate's `schema` feature. `crates/cadmpeg-ir/schema/cadir.schema.json` is its committed output, and `cadmpeg_ir::CADIR_JSON_SCHEMA` embeds that file.

## Worked cube

[`emit_cube.rs`](../crates/cadmpeg-ir/examples/emit_cube.rs) emits a 10 mm solid cube with one region, one shell, six planar faces, twelve line edges, eight vertices, and twenty-four coedges. Every edge has a two-member radial ring.

The generated document begins with this complete hierarchy and representative radial pair:

```json
{
  "fragment": false,
  "ir_version": "11",
  "scope": { "model": true, "design": true, "process": true },
  "units": { "length": "millimeter", "angle": "radian", "mass": "kilogram", "time": "second" },
  "tolerances": { "linear": 1e-6, "angular": 1e-10 },
  "geometry": {
    "bodies": [
      {
        "id": "body0",
        "kind": "solid",
        "name": "unit cube"
      }
    ],
    "regions": [{ "id": "region0", "body": "body0", "shells": ["shell0"] }],
    "shells": [
      {
        "id": "shell0",
        "region": "region0",
        "members": []
      }
    ],
    "faces": [
      {
        "id": "f_bottom",
        "shell": "shell0",
        "surface": "srf_bottom",
        "sense": "forward",
        "loops": ["lp_bottom"],
        "name": "bottom face"
      }
    ],
    "loops": [
      {
        "id": "lp_bottom",
        "face": "f_bottom",
        "coedges": ["ce_bottom_0", "ce_bottom_1", "ce_bottom_2", "ce_bottom_3"]
      }
    ],
    "coedges": [
      {
        "id": "ce_bottom_0",
        "owner_loop": "lp_bottom",
        "edge": "e0",
        "next": "ce_bottom_1",
        "previous": "ce_bottom_3",
        "radial_next": "ce_front_0",
        "sense": "reversed"
      },
      {
        "id": "ce_front_0",
        "owner_loop": "lp_front",
        "edge": "e0",
        "next": "ce_front_1",
        "previous": "ce_front_3",
        "radial_next": "ce_bottom_0",
        "sense": "forward"
      }
    ],
    "edges": [
      {
        "id": "e0",
        "carrier": { "curve": "crv_e0", "param_range": [0.0, 10.0] },
        "ends": { "start": "v0", "end": "v1" }
      }
    ],
    "vertices": [
      { "id": "v0", "point": "p0" },
      { "id": "v1", "point": "p1" }
    ],
    "points": [
      { "id": "p0", "position": { "x": 0.0, "y": 0.0, "z": 0.0 } },
      { "id": "p1", "position": { "x": 10.0, "y": 0.0, "z": 0.0 } }
    ],
    "surfaces": [
      {
        "id": "srf_bottom",
        "geometry": {
          "kind": "plane",
          "origin": { "x": 0.0, "y": 0.0, "z": 0.0 },
          "normal": { "x": 0.0, "y": 0.0, "z": -1.0 },
          "u_axis": { "x": 1.0, "y": 0.0, "z": 0.0 }
        }
      }
    ],
    "curves": [
      {
        "id": "crv_e0",
        "geometry": {
          "kind": "line",
          "origin": { "x": 0.0, "y": 0.0, "z": 0.0 },
          "direction": { "x": 1.0, "y": 0.0, "z": 0.0 }
        }
      }
    ]
  },
  "model": { "assets": [] },
  "design": {
    "scopes": [], "containers": [], "features": [], "sketches": [],
    "sketch_entities": [], "sketch_constraints": [], "spatial_sketches": [],
    "spatial_sketch_entities": [], "spatial_sketch_constraints": [], "parameters": [],
    "spreadsheets": [], "sheet_metal_rules": [], "programs": [], "configurations": [],
    "arrangements": [], "publications": [], "evaluations": [], "names": []
  },
  "process": {
    "setups": [], "operations": [], "features": [], "groups": [], "tools": [],
    "presets": [], "machines": [], "programs": [], "parameters": [], "toolpaths": [],
    "states": []
  },
  "native": {}
}
```

The extract omits repeated faces, loops, coedges, edges, vertices, points, surfaces, and curves, the empty topology arenas, and every model arena after `assets`. Regenerate the complete canonical artifact with:

```sh
cargo run -p cadmpeg-ir --example emit_cube > cube.cadir.json
```
