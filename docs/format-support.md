# Format support

## Support ladder

### Scoring rules

1. **A score attaches to declared coverage.** A score states the highest level whose requirements pass for the coverage its profile declares, and the profile names that coverage — concretely, the format's `scored` list in `crates/cadmpeg-registry/docs/dialect-support.toml`. Surplus capability in a subset of versions, layouts, or files shows as extras. Refusing a band the codec recognizes is a stated, visible fact in the profile, never an exclusion that raises a score.
2. **Mainstream pass.** A level passes when its capability works on mainstream files of the main dialects in the declared envelope, and its gaps produce machine-readable losses. A rare carrier family or a minority dialect that is missing is a named gap, not a failure. One fixture, an entity census, or an opaque record capture does not pass a level. A fixture-backed row read and a recorded evaluation are floors for their rows, not ceilings for the format.
3. **Inapplicable levels.** A format definition may mark a level inapplicable when its document kind cannot contain that category. Inapplicable levels pass. Missing fixtures do not establish inapplicability.
4. **Integer levels only.** Scores are whole levels such as L4. Do not use fractional levels, evidence-grade suffixes, or other score variants. A recorded level already means the proof criteria pass for the codec. The published headline for a format is the single integer level and nothing else.
5. **Refusal is a visible mark.** Refusing a recognized band is a visible mark and can never improve any published number.

### Proof criteria

The criteria below are the target for every scored level. A format profile names each criterion that does not yet hold:

- Real files exercise the scored level. An evaluation recorded in `docs/evaluations.toml` satisfies this criterion. The files need not be in the repository.
- Every source byte is typed, classified as structural, or preserved as a named opaque record.
- Every unsupported semantic construct produces a machine-readable loss.
- Decode, validation, write, and conversion results are deterministic.
- Generated files re-decode to the expected semantic IR.
- Geometry and topology satisfy declared tolerance and validity checks.
- Fuzzing covers every parser and writer touched by the scored level.

The score tables in this document are not a criterion, because they are not
written by hand. `scripts/render-format-support.py` renders every one of them
from `crates/cadmpeg-registry/docs/dialects.toml` and `crates/cadmpeg-registry/docs/dialect-support.toml`, and its `--check`
mode compares the committed file to a fresh render byte for byte. A registry
edit without a re-render fails the gate.

### Evaluations

An evaluation runs the codec on real files and records the result in
`docs/evaluations.toml`. The author or auditor who ran it records it. The
files stay with the evaluator. They are not committed, and the record names
no file and no path.

The project accepts a recorded evaluation as stated. Do not ask for the
files, digests, reproduction steps, or other proof that the files are real
or that the run took place. Do not qualify a level because its files are
not in the repository. To dispute an evaluation, run a new one and record
its result.

### Levels

- **L0: Parsed.** The codec detects the format and document kind, parses container framing, and extracts document metadata plus a preview image or tessellation.
- **L1: Opened.** The codec navigates sections, directories, streams, compression, and checksums; identifies governing versions and layout variants; enumerates embedded assets and external references; and names undecoded content.
- **L2: Geometry.** Typed IR contains placed points, analytic curves and surfaces, and NURBS with correct units, parameterization, and model-space placement. Prototypes, datums, and display meshes require placement or exact geometry to satisfy this level.
- **L3: Model.** Connected B-rep from bodies through vertices includes ownership, orientation, trimming, placement, and transforms. Structural validation passes across the band. Connected topology may contain unknown carriers.
- **L4: Design records.** Features carry operation semantics, such as an extrude's profile, direction, and extent. Sketch geometry, ordering, and dependencies expose the history. Replayability belongs to higher levels.
- **L5: Shape complete.** Every geometry carrier family and topology case in the band decodes. Mainstream band files contain typed carriers throughout, and body and face colors transfer.
- **L6: Design complete.** Complete sketch constraints, dimensions, parameters, and expressions; every feature family with full operation semantics; configurations; history coherent enough to re-derive the model.
- **L7: Product.** Components, occurrences, placements, external references, mates, and persistent identity across the structure. Part-only formats mark mates inapplicable.
- **L8: Full document.** Presentation, PMI, annotations, and drawings where carried; application data typed or deliberately preserved with identity.
- **L9: Writes back.** Semantic native writing supports edits, source-less generation, target-version selection, explicit rejection, and unsupported-record survival or refusal. Independent native applications accept verified round trips. Byte replay and bounded patching count as extras at lower levels.

### Current scores

<!-- generated: ladder-table -->

| Format                                            | Level |
| ------------------------------------------------- | ----- |
| Autodesk Inventor `.ipt` and `.iam`               | L3    |
| ASM/ACIS bare `.sat`/`.smt`/`.smb`/`.sab` streams | L3    |
| FreeCAD `.FCStd`                                  | L5    |
| IGES                                              | L9    |
| Rhino `.3dm`                                      | L2    |
| SolidWorks `.sldprt`                              | L3    |
| Fusion 360 `.f3d`                                 | L5    |
| Siemens NX `.prt`                                 | L1    |
| CATIA V5 `.CATPart`                               | L3    |
| Creo Parametric `.prt`                            | L1    |
| Creo View `.pvz`                                  | L3    |
| SolidWorks eDrawings `.eprt` and `.easm`          | L2    |
| Alibre Design `.AD_PRT` and `.AD_ASM`             | L3    |
| OpenUSD layers                                    | L2    |
| STEP Part 21                                      | L8    |
| Solid Edge `.par`, `.psm`, and `.asm`             | L2    |
| IronCAD `.ics`                                    | L0    |
| Onshape bundle                                    | L4    |

<!-- /generated: ladder-table -->

Each headline names the format's dialect rows, which the format's own section
lists. Every profile below describes the envelope its rows cover.

A program reads the same headline with `cadmpeg_registry::headline_level`, which takes a format
id or alias and returns the integer level declared in the format's `[format.<id>]` block of
`crates/cadmpeg-registry/docs/dialect-support.toml`.

## Autodesk Inventor `.ipt` and `.iam`

**Model:** CFB document with RSe segment databases, exact M/B record frames, OLE properties, Protein assets, external references, and an embedded part-kernel carrier

**Primary structural envelope:** CFB version 3, RSe database schema 31, Meta Stream version 8, exact zlib members, the defined forward/backward metadata sections, and versioned B-record trailers. CFB version 4, other RSe schemas, and other Meta Stream versions are separate envelopes.

<!-- generated: dialects inventor -->

**Ladder: L3.**

| Dialect                     | Read                   | Write |
| --------------------------- | ---------------------- | ----- |
| `inventor:cfb3-rse31-meta8` | detected               | none  |
| `inventor:unknown`          | unclassified-recovered | none  |

<!-- /generated: dialects inventor -->

Part carriers transfer into connected B-rep, which sets L3. Typed features and sketches on a minority of parts, assemblies, and appearance bindings are partial extras above L3.

Structural detection requires directory evidence. The codec enumerates the complete CFB hierarchy, versioned databases, registry and revision tables, exact segment pairs, metadata tables, typed bulk records, OLE property sets, previews when present, Protein package entries and decoded catalog assets, and `UFRxDoc` external references. Optional or unknown segments remain named native records.

- **Part geometry: L3.** One typed active carrier in one `PmBRep` segment transfers through `cadmpeg-asm`. The kernel header controls width, units, tolerances, and SAB framing. Kernel unknown records and source annotations are retained. An empty or invalid decoded carrier produces blocking `geometry_not_transferred`.
- **ACIS part carriers: L3.** The 32-bit ACIS header and solved SAB partition transfer through the same direct and embedded kernel decoder at every save format. Connected B-rep validation and direct-carrier parity pass for majors 217 and 218, the verified bands. A carrier outside them decodes with the nearer verified band's grammar, reports the `acis:` kernel layer as `Admission::Unverified`, and charges `source.kernel-dialect-unverified`; a carrier that reads no geometry is retained verbatim and produces blocking `geometry_not_transferred`.
- **Assemblies: partial extra.** A `UFRxDoc` occurrence transfers when its external file reference, `AmDc` occurrence identity, and active finite affine `AmGraphics` placement form one exact join. Placement translations convert from centimetres to millimetres. Suppressed occurrences transfer with hidden visibility and may use an identity placement when graphics are absent. External prototypes remain unresolved, no persisted path is opened, and local prototypes and nested parent links remain untransferred.
- **Materials: partial extra.** Shared Protein schema decoding produces typed native assets and neutral appearance definitions. One exact `PmApp` default-style-to-rendering-style-to-asset join binds the selected appearance to transferred part bodies. One exact `PmGraphics` face-to-style-collection-to-primary-color join creates a direct face appearance that overrides the body default. Other style and texture families remain native.
- **Design intent: partial extra.** Closed scalar parameter graphs and closed planar point, line, circle, ellipse, and constraint graphs transfer with native cross-links. Extrude, hole, constant-radius edge fillet, and equal-distance and joined unequal two-distance edge chamfer operations transfer only when every required typed property, dimension, native selection, placement, and result-body reference resolves. Each transferred result has a native intermediate-body identity. Browser work planes, including the origin planes, transfer as datum planes at their history positions. Solid splits by a work plane or a surface transfer as body splits that keep both sides. The version-19 selected-face form transfers as a face split by a work plane and retains its result-body identity. The bounded version-19 surface-tool form transfers as a body trim with its kept side retained natively. Suppression and dependency state remain unresolved, so this extra does not advance the score to L4.
- **Write:** None. The codec has no encoder, replay path, or patch path.

See [`formats/inventor.md`](formats/inventor.md), [`formats/inventor-open-items.md`](formats/inventor-open-items.md), and [`formats/protein.md`](formats/protein.md).

## ASM/ACIS bare `.sat`/`.smt`/`.smb`/`.sab` streams

**Model:** Standalone ShapeManager or Spatial ACIS B-rep stream outside any CAD container

**Primary structural envelope:** `ASM BinaryFile4`, `ASM BinaryFile8`, `ACIS BinaryFile`, and text SAT/SMT streams. A text stream of save format 106 or later ends with `End-of-ASM-data` or `End-of-ACIS-data`; a text stream of an earlier save format can end after its last record. Stream content selects the decoder; file extensions do not. Spatial ACIS save-format majors 217 and 218 are the verified bands. An ACIS-branch stream outside them is framed and decoded with the nearer verified band's record grammar, reported as `Admission::Unverified`, and charged `source.dialect-unverified`.

<!-- generated: dialects sat -->

**Ladder: L3.**

| Dialect           | Read     | Write |
| ----------------- | -------- | ----- |
| `sat:asm-binary`  | detected | none  |
| `sat:acis-binary` | detected | none  |
| `sat:text`        | detected | none  |
| `sat:unknown`     | refused  | none  |

<!-- /generated: dialects sat -->

Detection, inspection, and decode cover the admitted binary and text branches. The codec transfers solved-record analytic, NURBS, topology, placement, and procedural carriers through `cadmpeg-asm` into connected B-rep when the stream yields surfaces, points, or faces. Header scale and tolerances populate the neutral document. Unknown SAB records retain source range, digest, and kernel-qualified identity under the `sat` namespace. A stream that frames but decodes no carrier produces blocking `geometry_not_transferred`. Body and face colors transfer from color attributes. Connected B-rep sets L3. Feature history (L4), design completeness (L6), and assemblies (L7) are inapplicable to a bare kernel stream. Open procedural, blend, and law carrier families block L5. Native writing is absent.

- **Write:** None. The codec has no encoder, replay path, or patch path.

See [`formats/asm.md`](formats/asm.md) and [`formats/asm-open-items.md`](formats/asm-open-items.md).

## Status terms

- **None:** the repository lacks an implementation for the domain.
- **Inspect:** cadmpeg identifies and reports the structure without transferring it into typed IR.
- **Partial:** cadmpeg transfers a typed subset and reports or preserves the remainder.
- **Complete:** the domain satisfies the proof criteria for its scored level.

`byte_exact`, `derived`, `inferred`, and `unknown` describe how cadmpeg obtained one IR value.

## FreeCAD `.FCStd`

**Model:** ZIP-packaged application object/property graph with exact-shape and presentation side entries

**Primary envelope:** `SchemaVersion=4`, `FileVersion=1`, including core App, Part, PartDesign, Sketcher, Spreadsheet, Assembly, TechDraw, GUI records, text and binary B-rep entries, and identity-preserving extension objects. GUI state, thumbnails, persistent element maps, and string-hasher tables are independently optional.

<!-- generated: dialects fcstd -->

**Ladder: L5.**

| Dialect          | Read                   | Write     |
| ---------------- | ---------------------- | --------- |
| `fcstd:schema-2` | detected               | preserved |
| `fcstd:schema-3` | detected               | preserved |
| `fcstd:schema-4` | L5                     | verified  |
| `fcstd:unknown`  | unclassified-recovered | none      |

<!-- /generated: dialects fcstd -->

The cumulative gate stops at L5; L9 write assertions pass individually and show as extras. Schema 4 / file 1 is the one synthesis target. Schema 2 and schema 3 are preservation-only input dialects. Each schema's own read and write disposition is the row above.

- **Read profile:** Partial for the primary envelope relative to the cumulative L5 gate. Text and binary exact shapes, connected topology, sketches, constraints, core design operations, product links, TechDraw, semantic annotations, Mesh, Points, embedded assets, and inert extension data are implemented. See the generated coverage profile for the current cumulative result.
- **Native write:** Partial for the declared write envelope; individual write assertions pass as extras above L5. The synthesis catalog is `fcstd:schema-4`. An explicit write target may also name `fcstd:schema-2`, `fcstd:schema-3`, or `fcstd:unknown`, which the writer reaches by patching a retained `Document.xml` that declares them. A retained-document write repacks the ZIP container deterministically with `Document.xml` first and the retained side entries in their physical order, preserves every unedited XML record and named side entry, and writes checked leaf property edits and side-entry replacements into `Document.xml` with XML escaping. It writes the band and the document facts that the retained `Document.xml` declares, so a preserving write reproduces schemas 2 and 3 as well. `FcstdDocumentBuilder` builds a schema-4 document from typed objects, properties, and side entries: it assembles an archive and decodes it, so the document holds the retained entries the writer patches. Writing uses the FCStd native document graph on `CadIr` (`ir.native["fcstd"]`); `Encoder::plan` reads two things from `SourceFidelity` and returns `NotConsumed`: the uncarried codec digest, and the untyped retained records, which the patched file holds and `export:source.carried` and `export:source.unchecked` name. Where the sidecar records no digest, `export:edit.unverified` states that edits since decode are not known. Where the sidecar holds a digest that the document does not compute for a reason other than a resource limit, `export:edit.dropped` names the document. An edit the patch cannot hold stays as the source stores it, and `export:edit.dropped` names its record: an edit of a nested value without a typed serializer, of a property, object, or extension declaration, or of a value whose written form does not read back as its record states it. Where the patched `Document.xml` does not read back, the write holds the stored `Document.xml`, and `export:edit.dropped` names each record whose edit it does not hold. An archive entry record that does not read, a repeated entry name, and a ZIP member without an entry record are left out, and `export:native.records-omitted` names each left-out member on one line: by its entry record, else by the properties that name it, else by its ledger span; a physical ledger span that does not read orders no member, and the same code names it. A property whose side entry the archive does not hold is written with an empty `file` attribute in the patched and in the stored `Document.xml`, and `export:native.records-omitted` names the property. Its object is marked `Touched` in schemas 3 and 4. Where the patch cannot write such a property from its record, it writes the stored record with the empty `file` attribute. A property it cannot write either way is left out of `Document.xml`, its container's count is lowered, its object is marked `Touched` in schemas 3 and 4, and `export:native.records-omitted` names the property. Where the patch cannot remove that property's element, the property is written as stored, and `export:native.records-omitted` names the ledger span of the entry. A schema-2 declaration has no recompute mark: an object with an input edit, an emptied `file` attribute, or a left-out property is written beside its stored shape, and `export:evaluation.stale` names it. The writer regenerates no `Document.xml`: a request for another band writes the band the retained `Document.xml` declares, and `target.request-displaced` names both. On a document whose source is of another format, or that records no source, a request that names no target charges no loss and writes the band the retained `Document.xml` declares. `Inherit` resolves to `fcstd:schema-4` and charges `target.source-dialect-displaced`; where the retained `Document.xml` declares another band, the same code names both. A document that holds no retained `Document.xml` that reads as a FreeCAD document is refused with `UnsupportedTarget`, because the writer holds no source bytes of its format and has no synthesis path.
- **Round trip:** Every manifested public fixture writes deterministically, decodes to the same semantic fingerprint, accepts a typed property edit, and retains every named entry by identity and digest. Optional FreeCAD 1.1.1 acceptance is environment-driven interop via [`tools/validate_fcstd_interop.py`](../tools/validate_fcstd_interop.py) and is not recorded in the checked-in profile.

See [`formats/freecad_fcstd.md`](formats/freecad_fcstd.md), [`formats/freecad_fcstd-open-items.md`](formats/freecad_fcstd-open-items.md), and [`formats/freecad_fcstd-coverage.md`](formats/freecad_fcstd-coverage.md).

## IGES

**Model:** IGES ASCII entity graph

<!-- generated: dialects iges -->

**Ladder: L9.**

| Dialect                                   | Read                   | Write     |
| ----------------------------------------- | ---------------------- | --------- |
| `iges:1.0-fixed-ascii`                    | unclassified-recovered | preserved |
| `iges:ansi-y14.26m-1981-fixed-ascii`      | unclassified-recovered | preserved |
| `iges:2.0-fixed-ascii`                    | unclassified-recovered | preserved |
| `iges:3.0-fixed-ascii`                    | unclassified-recovered | preserved |
| `iges:asme-ansi-y14.26m-1987-fixed-ascii` | unclassified-recovered | preserved |
| `iges:4.0-fixed-ascii`                    | detected               | emitted   |
| `iges:asme-y14.26m-1989-fixed-ascii`      | unclassified-recovered | preserved |
| `iges:5.0-fixed-ascii`                    | detected               | emitted   |
| `iges:5.1-fixed-ascii`                    | detected               | emitted   |
| `iges:5.2-fixed-ascii`                    | detected               | emitted   |
| `iges:5.3-fixed-ascii`                    | L9                     | verified  |
| `iges:4.0-compressed-ascii`               | detected               | preserved |
| `iges:5.0-compressed-ascii`               | detected               | preserved |
| `iges:5.1-compressed-ascii`               | detected               | preserved |
| `iges:5.2-compressed-ascii`               | detected               | preserved |
| `iges:5.3-compressed-ascii`               | L1                     | preserved |
| `iges:4.0-binary`                         | detected               | preserved |
| `iges:5.0-binary`                         | detected               | preserved |
| `iges:5.1-binary`                         | detected               | preserved |
| `iges:5.2-binary`                         | detected               | preserved |
| `iges:5.3-binary`                         | detected               | preserved |
| `iges:unknown`                            | unclassified-recovered | preserved |

<!-- /generated: dialects iges -->

Semantic decode is resource-bounded, valid-IR output is admitted atomically, every non-null Directory Entry has retained identity and transfer accounting, and semantic output has target-version and independent-application gates. Binary, other ASCII versions, and extensions are separate envelopes. Binary is a read-only physical representation; its normalized entity semantics use the same version profile and do not change the writer ladder.

### Envelopes

- **IGES 4.0, 5.0, 5.1, 5.2, and 5.3 Fixed ASCII mechanical/document.** The 80-column representation containing Start, Global, Directory Entry, Parameter Data, and Terminate sections; the declared geometry, topology, product, presentation, annotation, drawing, associativity, property, and Macro entity matrix; and implementor-defined Type 406 property forms retained as opaque native records. Unchanged documents replay their retained source image. Semantic regeneration is bounded to the documented writer profile and refuses unsupported model or native content.
- **Other Fixed ASCII versions.** Version-specific legacy or later envelope. Detection and exact version reporting establish identity. Semantic decode retains the declared version, uses the nearest implemented recovery profile, and reports `iges/source.dialect-unverified`.
- **Compressed ASCII.** The supported read representation expands inherited Directory fields and variable-length Parameter Data into the fixed-card parser model. Unchanged documents replay the original Compressed ASCII source image; semantic regeneration writes Fixed ASCII.
- **Binary.** Deprecated Binary Flag, section, control-byte, and null-padding envelope. The reader validates the bounded Binary structure and normalizes its Start, Global, Directory, Parameter, and Terminate sections into the shared Fixed ASCII entity pipeline. The original Binary bytes remain the source image; semantic admission still follows the declared version profile, and no Binary writer is provided.
- **Extensions.** Named extension envelopes only. An unregistered entity type or form remains inspectable. Its presence holds the Fixed ASCII mechanical/document score at the last level that admits it as opaque.
- **Finite-element analysis.** Types 134, 136, 138, 146, 148, and 418 are admitted in their standard forms and retained as typed records in `native.iges.fem_entities`. The codec has no neutral finite-element IR or FEM writer; these records remain native-only and report the standard retained-unprojected disposition.
- **Electrical, artwork, and schematic.** Type 125 is admitted as a geometry location carrier, with its flash shape retained in `native.iges.flashes`. Type 402 Forms 8, 10, and 11 remain in the adjacent electrical-presentation envelope. Types 132, 320, and 420 remain in the mechanical/document profile for typed network definition, connection identity, and occurrence structure.
- **Macro and extension definitions.** Type 306 Form 0 and Macro Instance Entity types 600 through 699 and 10000 through 99999 are admitted as native-only records. The macro language is framed and retained, but not evaluated; unregistered extension types remain in the adjacent extension envelope.

### Ladder applicability

- **L0 preview/tessellation is inapplicable.** The envelope has no thumbnail or display-mesh record. Detection, fixed-card framing, document kind, and Global metadata satisfy the applicable L0 semantics. Derived tessellation is an optional recovery product.
- **L3 connected-model semantics split by source topology.** Explicit manifold B-rep records must produce a connected body-to-vertex graph with source sharing and orientation. Trimmed and bounded surfaces carry face-local boundary identity; they must produce valid sheet regions without invented adjacency. This is connected recovery of the topology represented by each source object.
- **L4 is inapplicable.** The envelope contains geometry, topology, presentation, associativity, and application records. It has no ordered feature-operation history or replayable sketch history.
- **L6 is inapplicable.** The envelope contains dimensions and associativity as document semantics. It has no parametric design system with constraints, expressions, configurations, and re-derivable feature history.
- **L7 mates are inapplicable.** Product definitions, occurrences, groups, placements, external references, and persistent source identities are required. The envelope has no assembly-mate constraint model.

### Read profile

- **Container and versions: Band-wide.** Bounded detection, inspection, and decode cover IGES 4.0, 5.0, 5.1, 5.2, and 5.3 Fixed and Compressed ASCII cards, Binary section envelopes, section order and counts, Global delimiters and metadata, Directory pairs, Parameter records, Macro statement framing, reference findings, entity/form census, physical line endings, and post-Terminate bytes. The Binary representation is structurally validated and normalized before the shared reader runs. Other ASCII versions decode with the declared version flag recorded verbatim, the effective version reported, and the `iges/source.dialect-unverified` loss charged. Every decode either returns a valid semantic document or a structured classified refusal under the active resource policy.
- **Geometry: Partial with closed admission.** Admitted point, vector, analytic curve and surface, conic, composite, copious-data, parametric-spline, rational B-spline, ruled, revolved, tabulated, offset, bounded, trimmed, face-local boundary, CSG primitive, sweep, and Boolean carriers decode into exact neutral geometry or typed native construction records. Units and nested definition, occurrence, entity, and reflected transformations are applied once. Unprojected or unsupported carriers remain native records with stable losses; an invalid projected carrier refuses semantic decode.
- **Topology: Partial with closed admission.** Type 141/142/143/144 face-local boundaries and Type 186/502/504/508/510/514 records have typed projection paths for shared vertex, edge, coedge, loop, face, shell, region, and body graphs, including seams, voids, open shells, and explicit non-manifold radial rings. Edge domains, endpoints, pcurves, ownership, and complete boundary projection are validated before a topology candidate is committed; a failed candidate remains retained with an attributed loss.
- **Design intent: Inapplicable.** L4 and L6 semantics are absent from the declared format model.
- **Product structure: Partial with closed retention.** Typed native records preserve subfigure and network definitions, occurrences, array occurrences, solid assemblies and instances, groups, connect points, external references without implicit opening, attributes, units, associativities, persistent Directory identity, and separate placements. Unsupported or omitted branches have stable losses, source provenance, retained records, and transfer-ledger entries.
- **Presentation and metadata: Partial with closed retention.** Global metadata, standard and definition colors, line fonts, text fonts and templates, views, visibility, drawings, notes, leaders, dimensions, symbols, witness geometry, sectioned areas, drawing properties, and admitted Type 406 property forms retain typed identity and links. Neutral appearance transfers where the common IR defines it; unresolved display and document semantics remain native with explicit losses and source identity.
- **Recovery and retention: Complete.** `native.iges` retains physical cards, generic entity records, typed domain arenas including macro definitions and instances, raw token values and spans, links, and source identities. The decoder retains the complete source image in `SourceFidelity` and records its document-local digest. The decode `transfer_ledger` records every non-null Directory entity and every quarantined record, and verifies its closure against the decoded model.

### Write and round trip

- **Native write: Semantic.** An unchanged decoded document with an intact source baseline replays byte for byte. Source-less documents and edited documents can write standalone points, finite lines, circles, ellipse/parabola/hyperbola conic arcs, NURBS curves, planes, and NURBS support surfaces, one-face trimmed sheet bodies with Type 141/144 boundaries and NURBS parameter curves, and bounded Type 186/502/504/508/510/514 manifold B-rep solids and multi-face sheet bodies, including vertex-only pole loops and non-manifold sheet radial rings. Circular cylinder, circular cone, sphere, and torus carriers are writable only when they support B-rep topology; other uses are refused because neutral IR supplies no finite domain for an equivalent Type 128 patch. Default-parameterization Revolution constructions with bounded directly evaluable generatrices emit their exact axis, generatrix, and Type 120 records for IGES 4.0, 5.0, and 5.1–5.3 targets; this includes analytic hyperbolas and does not use `procedural_reduced`. Bounded directly evaluable Extrusion constructions emit their exact directrix and Type 122 record for IGES 4.0, 5.0, and 5.1–5.3 targets; this includes analytic hyperbolas and piecewise-linear carriers and does not use `procedural_reduced`. Other exact solved carriers for ruled, revolved, tabulated, offset, and composite constructions are regenerated as writable neutral geometry with `procedural_reduced` information. Exact piecewise-linear carriers are encoded as degree-one NURBS. Analytic output uses Type 190 Form 1 for planes and pointer-defined Type 192, 194, 196, and 198 records for the other analytic families, with physically dependent Type 116 and Type 123 support entities. Parameter domains, knot vectors, weights, orthonormal frames, finite coordinates, topology ownership, radial incidence, and card widths are validated before output. The default target is IGES 5.3 Fixed ASCII; targets 4.0, 5.0, 5.1, and 5.2 are also emitted. Unsupported model arenas, native arenas, and native entity types are explicitly refused. Native direction, display, and occurrence-expansion records that are not regenerated produce `passthrough_record_omitted` warnings; `--reject-lossy` can refuse the plan before writing.
- **Round trip: Verified.** Generated output is decoded and validated by the IGES codec for the writable geometry, single-face trimmed-sheet profile, and bounded B-rep profile, including shared and non-manifold sheet edges, vertex-only pole loops, void shells, and multi-face sheet shells. The target-version matrix covers IGES 5.1, 5.2, and 5.3. Unchanged source documents preserve every source byte through replay. The independent FreeCAD workflow checks exact topology and measures for the geometry profile, then imports every successful writer golden and one edited neutral document at each target version; the broad pass allows presentation-only imports to be empty but rejects null or invalid shapes. [GitHub Actions run 31923613047](https://github.com/cadmpeg/cadmpeg/actions/runs/31923613047) passed the exact manifest with 11 of 11 files and the broad manifest with 37 of 37 valid shape imports, including edited points at `(11, 22, 33)` for all three targets. Artifact `iges-freecad-report-31923613047` retains the reports. See [`scripts/prepare-iges-freecad-golden.py`](../scripts/prepare-iges-freecad-golden.py), [`scripts/prepare-iges-freecad-edited.py`](../scripts/prepare-iges-freecad-edited.py), and [`scripts/verify-iges-freecad.py`](../scripts/verify-iges-freecad.py). Edited documents containing unsupported structures are refused rather than reduced silently.

- **Independent producer read: Verified.** An Autodesk Inventor 2019 sample and a FreeCAD 1.1.1/Open CASCADE 7.8 export decode and validate under the service profile. Their source identities, digests, entity counts, and the retained Type 402 projection warning are recorded in [`formats/iges-fixture-charter.md`](formats/iges-fixture-charter.md). The producer files are evidence inputs only and are not repository fixtures.

## Rhino `.3dm`

**Model:** 3DM object graph

<!-- generated: dialects rhino -->

**Ladder: L2.**

| Dialect            | Read                   | Write   |
| ------------------ | ---------------------- | ------- |
| `rhino:archive-1`  | detected               | none    |
| `rhino:archive-2`  | detected               | none    |
| `rhino:archive-3`  | L1                     | none    |
| `rhino:archive-4`  | L1                     | none    |
| `rhino:archive-5`  | detected               | none    |
| `rhino:archive-50` | L1                     | emitted |
| `rhino:archive-60` | L1                     | emitted |
| `rhino:archive-70` | L1                     | emitted |
| `rhino:archive-80` | L1                     | emitted |
| `rhino:archive-90` | detected               | none    |
| `rhino:unknown`    | unclassified-recovered | none    |

<!-- /generated: dialects rhino -->

Typed curves, surfaces, meshes, SubD, and extrusions with model-space placement and units set L2. Brep topology consistency blocks L3. Partial topology, presentation, and bounded source-less native writing show as extras. V1 decodes through the legacy flat-record path. Archive 5 uses the four-byte chunk scan and is admitted as `rhino:archive-5`.

### Read profile

- **Container and versions: Partial.** Archive 2, 3, 4, 50, 60, 70, 80, and 90 use bounded chunk, checksum, table, object-record, class, attribute, userdata, properties, settings, layer, and EOF framing. V1 uses its flat legacy-record decoder. Archive 5 has bounded header inspection.
- **Geometry: Partial.** Points, point clouds, lines, arcs, polylines, polycurves, curves on surfaces, persistent polyedge references, NURBS curves and surfaces, cages, morph controls, plane and procedural surfaces, hatches, detail boundaries, meshes, extrusions, SubD control cages, and supported Breps transfer into typed IR. The independent openNURBS witness records the exact per-version transfer floors. Unsupported classes, invalid topology, and payload variants remain named retained records.
- **Topology: Partial.** Valid supported Breps transfer atomically into connected body, region, shell, face, loop, coedge, edge, vertex, 3D-curve, surface, and pcurve graphs. Invalid or unsupported Breps retain the source record without committing partial topology. The openNURBS witness does not establish complete Brep coverage.
- **Tessellation: Partial for archive 50/60/70/80.** Mesh vertices, normals, faces, texture coordinates, colors, surface parameters, and ngons transfer where their channel invariants pass. Unsupported cache and channel metadata remains retained.
- **Design intent: Partial.** Supported construction and history records transfer with persistent identities and typed operands. Unsupported history values, dependencies, and embedded geometry produce losses.
- **Product structure: Partial.** Supported definitions, occurrences, placements, and external-file identities transfer. Unsupported instance and reference variants remain retained records. Assembly mates are inapplicable.
- **Presentation and metadata: Partial.** Supported layers, attributes, materials, resources, views, settings, annotations, previews, notes, revisions, units, and URLs transfer. Unsupported records and userdata remain named retained records and produce losses.
- **Recovery and retention:** Chunk boundaries isolate semantic failures. Complete unknown records are retained within per-record and per-document limits; larger records retain exact length and SHA-256 digest. Invalid Brep, extrusion, SubD, and instance candidates do not commit partial topology.

### Write and round trip

- **Native write: Bounded source-less regeneration.** Explicit archive 50, 60, 70, and 80 targets regenerate a narrowly writable IR. The writer does not consume `SourceFidelity` (`NotConsumed`). Writable families are point objects, grouped point clouds as free-vertex bodies, circles, native-canonical rational and non-rational NURBS curves, planes, native-canonical rational and non-rational NURBS surfaces, connected polygon sheet Breps with multiple faces, shared manifold edges, disjoint outer and inner loops, line and NURBS edges, closed manifold planar solid Breps, bounded nonperiodic rational and non-rational NURBS faces, and standalone triangle meshes. A carrier that 3DM holds only in another form is written as the rational NURBS form that equals it: a circle, ellipse, parabola, or hyperbola edge or free curve becomes a rational quadratic NURBS curve, a periodic or partly used NURBS edge becomes its clamped piece, a compound edge curve becomes the NURBS curve that joins its components over the edge's range, and a cylinder, cone, sphere, or torus face becomes a rational NURBS patch over the parameter box of its pcurves, with each pcurve carried into the patch parameters. A revolution or extrusion face uses its solved form, and a transformed surface uses its basis form with mapped poles. Generated archives declare millimetre units and contain the canonical table sequence, a persistent default layer, and object attributes bound to that layer. Multiple independently owned Breps, free-vertex groups, and standalone geometry coexist in one object table; each Brep is preflighted and serialized from its isolated ownership graph. Every generated object receives a deterministic native UUID derived from its IR identity. Every NURBS-face coedge carries an explicit line or nonperiodic NURBS pcurve over its own parameter interval. Pcurve uses of one coedge that chain end to end are joined into one pcurve, and uses on another support surface are left out. The pcurve remains inside the surface parameter domain, its image through the surface lies on the C3 edge, and its ends meet the coedge vertices within the declared face, edge, and pcurve tolerances. Planar NURBS edges retain their C3 carrier and generate an exact projected NURBS C2 for each directed face use. Explicit line and full-domain nonperiodic NURBS pcurves are written when they exactly equal that directed projection; their parameter range and fit tolerance are retained. A pcurve that leaves its surface parameter domain or misses its edge or vertices is written as stated and named in an `export:record.invalid` loss. A singular edge, which has no curve and one vertex at both ends, is written as a singular trim: trim type 4, edge index -1, and both ends at that vertex. Where its pcurve lies on one side of the parameter domain of its NURBS surface, the trim states that side as its iso value. Writable Breps retain edge parameter domains, directed coedge rings, radial edge incidence, sheet or solid body classification, and vertex and edge tolerances. Solid output requires two opposite directed uses of every edge, a connected shell, and nondegenerate face loops. A solid body with an edge of one use is written as an open Brep and named in an `export:record.invalid` loss. Free-vertex bodies and writable Breps retain object names, RGBA colors, and visibility through deterministic object attributes. Mesh normals, UV values, colors, surface parameters, and curvature channels retain their native scalar encodings. Archive 60, 70, and 80 use the double-vertex mesh extension; archive 50 uses float vertices and reports quantization. A body with more than one shell is written as one Brep for each shell, and a carrier that more than one Brep uses is copied into each. A body placement is applied to the Brep geometry. A placement that is not a proper rigid motion writes lines as degree-1 NURBS curves and planes with the orthonormal frame of their mapped axes, multiplies the tolerances by the largest stretch, and reverses each face under a reflection. A tolerance that the stretch carries past the finite range is left out and named in an `export:value.unwritable` loss. Free lines with a parameter range are written as bounded lines and polylines as degree-1 NURBS curves. NURBS knot vectors are written in the native form, which omits the end knots. The writer leaves out each record it cannot state, with the records only that record uses, and names it in a loss: native records the writer does not regenerate, faces with no exact NURBS form, with an edge that has no curve and is not singular, or with a carrier past a writer limit, which the loss names, bodies with non-manifold topology or a singular placement, free curves and surfaces of other kinds, topology and pcurves outside every written body, and mesh strips, feature edges, corner normals, triangle groups, texture assignments, and unknown channels. The other faces of a body that loses a face are written as open Breps, one for each edge-connected set of them. Face names and colors, which a 3DM Brep face does not hold, and object names cut at their first NUL character are named in a `rhino:writer.attributes-omitted` loss. Other values a 3DM archive does not hold, such as vertex tolerances, polyline deflections, and periodic flags that differ from the knot vector, are named in a `rhino:writer.value-omitted` loss.
- **Round trip: Bounded.** Generated archives decode through the codec for every supported target. Exact geometry and grouping are retained for the writable families except explicitly reported archive-50 mesh quantization. The independent openNURBS comparison also writes one point with `RhinoEncoder` for each target and requires its reader to enumerate that point before the codec decodes it as one transferred object. This checks object-record interoperability, not acceptance by a vendor UI. A decoded archive produced by this writer can be edited and semantically regenerated when its native namespace contains only the writer's accounting records, default layer, default object presentation, and supported object records. Any additional retained Rhino arena or nondefault native presentation state is left out and named in an `export:native.records-omitted` loss.

See [`formats/rhino_3dm.md`](formats/rhino_3dm.md), [`formats/rhino_3dm-open-items.md`](formats/rhino_3dm-open-items.md), and the [`openNURBS comparison`](formats/rhino_3dm-opennurbs-comparison.md).

## SolidWorks `.sldprt`

**Kernel:** Parasolid

**Role:** target format for full semantic support

<!-- generated: dialects sldprt -->

**Ladder: L3.**

| Dialect                        | Read                   | Write     |
| ------------------------------ | ---------------------- | --------- |
| `sldprt:sw-version-pre-12000`  | detected               | preserved |
| `sldprt:sw-version-12000-plus` | detected               | preserved |
| `sldprt:unknown`               | unclassified-recovered | emitted   |

<!-- /generated: dialects sldprt -->

Connected Parasolid B-rep from the active partition sets L3. Unresolved feature operands and sketch relation codes block L4. Unknown geometry carriers and appearance ownership block L5. Native write is byte replay and retained-partition patching; no independent application accepts source-less output.

### Read profile

- **Container and versions: Partial.** The codec validates CRC-framed blocks, enumerates cache cells and the tail directory, groups related Parasolid `partition` and `deltas` body streams by site (excluding ghost and ResolvedFeatures sections), selects the active configuration's source partition when identified, merges alternate sites as configuration-specific bodies, and preserves the source image. When multiple sites have no active selector, every site's model identities remain site-qualified and active geometry identity is unresolved. Coverage across historical schemas remains incomplete.
- **Geometry: Partial.** Analytic and NURBS surfaces and curves transfer into typed carriers, including compact count-in-tag control and knot arrays. Swept and spun surfaces convert to NURBS when their profile is a NURBS, circle, or ellipse curve. Circle and ellipse profiles use exact rational quadratic forms. Recursive offset surfaces transfer as typed procedural surfaces over analytic, NURBS, or nested offset supports. Constant-radius rolling-ball blends transfer as typed procedural surfaces when both supports resolve. Variable-radius blend result faces transfer through their solved NURBS carriers. Validated surface-intersection curves transfer as derived degree-one NURBS. Other unsupported families remain opaque or produce unknown carriers.
- **Topology: Partial.** The codec builds body, region, shell, face, loop, coedge, edge, and vertex ownership for supported layouts, including multiple regions and shells per body. Region and shell ownership follows the stored REGION and SHELL links when one unique chain closes bidirectionally: the BODY region head resolves through the direct or predecessor-sentinel form, each REGION previous/next pair agrees, and each SHELL reaches its region through the shell next-chain. A stored body-kind byte selects solid, sheet, wire, or general, and a stored region byte selects solid or void. A body whose links do not close gets one derived region and shell, and the decode report states the derived grouping. In both routes each shell divides into edge-connected face components, so interleaved faces separate by stored coedge and edge adjacency. The Parasolid schema token selects no traversal; the decoder reads it as an attribute only. Partition face membership excludes superseded deltas geometry; deltas update referenced points and complete missing subordinate records. Periodic cylinder seams follow the stored two-loop convention, and face senses follow the stored orientation markers. Analytic, exact NURBS isoparametric, ruled-surface, complete width-4 intersection-cache, and inverse analytic or positive-weight NURBS intersection pcurves transfer when their surface, complete-segment tolerance, and endpoint invariants pass. Older body layouts remain open.
- **Tessellation: Partial.** Display-list geometry transfers into tessellation arenas and can be regenerated. Stable face-to-triangle ownership remains open.
- **Design intent: Partial.** Configurations transfer as neutral records with material and property overrides. `SourceIndex`, else the Keywords `id`, binds each configuration to its configuration-specific solid partition independently of element order; a lone Keywords configuration without either owns the active partition. Source-less body membership remains unresolved and is reported. Active configuration names resolve uniquely and take precedence over the active geometry partition; unresolved active identity is reported. Geometry partitions without native configuration definitions produce explicitly reported inferred states. Keywords history retains feature element tags, exact containment including id-less nodes, order, names, suppression, dimensions, expressions, and attributes. Arithmetic parameter expressions evaluate across unambiguous dependency references with dimensional type checking. Semantic PMI dimensions enrich uniquely owner-qualified parameters; unbound records and native dimension subtypes are reported. Explicit feature output scopes resolve to model bodies; unresolved non-empty scopes are reported. Unknown operation families retain their kind, dimensions, and non-parameter attributes in the neutral native-operation definition. Reference planes, axes, points, and coordinate systems retain complete model-space placement. Planar profile B-reps nested in feature-input lanes transfer as placed sketches with solved lines, circles, arcs, ellipses, and rational or non-rational NURBS, plus oriented profile loops. Boss and cut extrusions retain blind, symmetric, two-sided, through-all, and native-face termination, explicit direction, draft, profile, and Boolean operation. Explicit-axis revolutions retain one-sided, symmetric, and two-sided angular extents, profile, axis placement, and Boolean operation. Projected split lines retain their planar sketch tool, generated target faces, and complete regeneration dependencies. Profile sweeps, lofts including boundary boss and cut forms, ribs, bending, twisting, tapering, and stretching flexes, drafts with selected faces and neutral planes, direct body Boolean combines, body deletion and isolation, body scaling about an explicit center, face deletion and replacement, face offset/translation/rotation, spherical and elliptical domes, linear patterns, circular patterns with a resolved axis, mirrors, constant and variable-radius fillets with selected edges, dimensional chamfers with selected edges, shells with removed faces, face thickening in either direction or both directions, and simple, counterbore, and countersink holes with explicit face, position, direction, and blind or through-all termination project to neutral operations and write edits through retained native records. A circular pattern with an unresolved axis retains its seed and native count and angle but reports the unresolved axis. An extrusion whose end-condition token is outside the defined set or whose blind depth scalar is absent or not a positive length, and a draft without a resolvable angle or outward flag, keep their remaining typed semantics and report the unresolved operand. The equation container projects as a typed feature-tree node, and its dimensions remain document-global. Decode reports parameters without evaluated scalars, expressions with unresolved quoted parameter references, history records with ambiguous identities or unresolved structural references, native sketch relation records omitted before constraint projection, native-only sketch geometry and constraints, native-only feature definitions, every typed feature retaining unresolved required operation semantics, and body delete/keep features whose retention mode is unresolved. Sketch constraints and other operation families remain open.
- **Product structure: Partial.** An `.sldasm` assembly's component instance tree transfers as product definitions and placed occurrences with external references to the component documents (`sldprt.md` §11.1, §11.2). Suppressed instances are omitted. Mates, embedded component documents, the component trees of other configurations, and bill-of-materials exclusions are reported as not transferred.
- **Presentation and metadata: Partial.** Parasolid face colors transfer. DisplayLists body defaults, VisualStates feature appearances, and face-local appearances transfer with body → feature → face precedence. Feature ownership requires agreeing framed persistent-surface references. Definition counts, table order, geometry proximity, and opaque ATOM values do not assign appearances. Part, configuration, and display-state ownership remains open. Previews, SolidWorks XML metadata, units, and selected attributes transfer.

### Write and round trip

- **Native write: Partial.** Unchanged IR with a retained source image writes byte for byte. Supported geometry edits can patch the native Parasolid partition when the entity graph and provenance remain stable. Retained writing can synchronize supported feature, sketch, parameter, configuration, active-configuration XML, and PMI edits and rejects structural edits it cannot safely rewrite. An edit that shapes the solid (a feature or parameter value, a suppression, a removed feature, or a configuration state) is written as edited over the stored solid, and `writer.solid-stale-after-edit` names each edited feature. Without the retained source image, one `writer.solid-stale-after-edit` names the kinds of record that differ from the decoded source, and says that the stored solid is written as decoded and that the writer cannot tell whether the edit shapes it. An edit of the synthesized active-configuration snapshot that the model does not state is not written, and `writer.configuration-snapshot-edit-unwritten` names it. An edit that the native records cannot carry keeps the stored record or value, and `export:edit.dropped` names it; a construction edit that the written part, decoded again, does not read back as edited is named the same way and keeps the stored definition record, and a feature that keeps its stored definition record names each edit of its definition, dependencies and source properties that the written part does not read back as edited. A record field that no edit moves keeps its stored state; an edit of one member of a field group that the decoder fills from the feature-input lane as one unit writes the whole group, and an extrusion depth is written under the dimension name the record holds. The written part, decoded again, must equal the decoded source with the carried edits applied, every record of the geometry, model, design and process arenas with the units, tolerances and source attributes, records paired by content because a write moves the offsets that ids embed, and strings compared exactly but for the locator digits of a native reference. A difference that a written edit causes keeps the stored definition record of that edit, and `export:edit.dropped` names the edit and each differing record; a difference that remains is named the same way, a difference that the unedited write of the source has as well is named by `writer.read-back-differs`, and a written part that does not decode again is named by `writer.read-back-unread`. A variant edit writes the record in the shape of the new variant, and `writer.feature-record-reshaped` names each parameter it adds or drops and each source property it drops. An edited compound-file part is written into a native envelope, and `export:native.records-omitted` names each compound-file stream that the write neither generates nor replaces. An edited part that the patch path cannot write, or writes on another dialect than the source's, is synthesized without its history, and `export:native.records-omitted` names the native records it does not write; where the synthesis also refuses or lands on another dialect, the output is the stored part, and `export:edit.dropped` states that no edit is written; `--reject-lossy=export` refuses such a write, and `--reject-errors` does not. A written edit marks the active configuration `swConfigurationNeedsUpdate`, and `export:evaluation.stale` names the edits. A part read from CADIR JSON with its decode sidecar is written with the history its retained source restores; an edit of its `design` records that this history cannot state is left out, and `export:edit.dropped` names it by its path. Where the retained source does not decode, the output is the stored part, and `export:edit.dropped` names it. Modified or source-less supported IR regenerates native blocks, DisplayLists, Keywords history, ResolvedFeatures lanes, and a section directory.
- **Semantic write limits:** at most five regions per body and six shells per solid region; sheet regions require one shell. Ellipses whose declared major radius is smaller than the minor radius, elliptical or non-acute cones, signed sphere or torus parameterizations, explicit face names, stored edge parameter ranges, periodic NURBS carriers, NURBS surface degrees outside 1–8 or shapes that do not re-infer identically, and unbounded appearance data are not encoded.
- **Round trip: Partial.** Byte-exact unchanged-file and semantic regeneration paths have generated-fixture tests. The public version and feature matrix remains to be built.

See [`formats/sldprt.md`](formats/sldprt.md) and [`formats/sldprt-open-items.md`](formats/sldprt-open-items.md).

## Fusion 360 `.f3d`

**Kernel:** ASM, derived from ACIS

<!-- generated: dialects f3d -->

**Ladder: L5.**

| Dialect                  | Read                   | Write    |
| ------------------------ | ---------------------- | -------- |
| `f3d:manifest-3-2-0-0`   | L4                     | verified |
| `f3d:f3z-multi-document` | detected               | none     |
| `f3d:unknown`            | unclassified-recovered | none     |

<!-- /generated: dialects f3d -->

Typed carriers throughout, with body and face colors in both Design segment generations, set L5. Untyped sketch relation classes, unresolved Extrude selections, and native-only feature families block L6. Tolerant coedge, edge, and vertex records decode across their release-gated layouts and round-trip through retained and source-less native writing. Native writing shows as extras.

### Read profile

- **Container and versions: Partial.** The codec joins the top-level manifest's asset-folder UUID to the matching per-asset manifest, scopes B-rep selection to that design folder, and composes every `.smb` and `.smbh` geometry blob referenced by the Design body map. Each body-map selector first matches an equal nonnegative ASM body key and otherwise selects the zero-based body-record ordinal. Selected body-connected components retain blob-qualified identities before merging. History and header streams are selected independently from geometry blobs by the ASM header flag, not by extension. Linked Protein and Design records decode. MetaStream primary indexes frame ACT records, and optional version contexts parse to their exact boundary. A `.f3z` multi-document archive decodes its root `.f3d` member and merges recursively resolved XREF targets with occurrence-local placements. A drawing-root archive decodes its sole derived `.f3d` model and reports the omitted F2D drawing document. Default desktop decoding accepts archives through 4 GiB, individual expands through 2 GiB, and at most 8 GiB total decompressed content. Nested Protein archives are capped separately at 256 MiB total inflated content and 128 MiB per nested entry. Entry declarations above these limits are rejected before payload allocation. A readable top-level manifest that declares a version other than `3-2-0-0` is classified as `f3d:unknown`, admitted with the `f3d:manifest-3-2-0-0` strategy, and charged `source.dialect-unverified`. A manifest whose bytes do not fit that layout is rejected as structurally malformed.
- **Geometry: Partial.** Analytic surfaces and curves, cached NURBS carriers, construction-backed cache-less translational-extrusion, straight-path law-sweep, constant-radius circular rolling-ball, one-radius circular and zero-corner rounded-chamfer variable-blend, and surface-helix carriers, cache-less exact helix-curve carriers, parameterizations, signed radii, point-degenerate curves, exact, compound, ruled, sum, revolution, offset, rolling-ball, pipe, taper-family, loft, and G2-blend spline surfaces, exact-cache curve, compound/deformable curves, helix, vector-offset, surface-offset, spring, subset, projection, silhouette/taper-silhouette, two- and three-surface intersection, two-sided offset, context-first blend/surface/parametric/skin constructions, and cache-first blend constructions with null, analytic, referenced, or inline NURBS surface/UV supports transfer under modern and legacy subtype names. Other law-dependent net/skin/sweep forms, variable/vertex blends, and related families remain incomplete when no solved cache resolves. A design that declares no body and no B-rep stream and whose content is sketch geometry transfers completely as a sketch-only design; a declared body whose B-rep stream is absent stays a reported geometry loss, and the report names which of the two conditions holds. The B-rep text encoding (`.sat`, `.smt`) decodes through the shared ASM decoders: a document whose geometry is in that form transfers its topology and geometry like a binary carrier, with lengths converted through the stream unit; a text carrier whose decode produces no geometry stays a reported loss that names the carrier.
  A variable-blend cache whose approximation-current field is zero does not become face geometry. The construction graph becomes the carrier and the stale cache tolerance is not an active fit contract.
  Variable-blend `two_ends`, `functional`, and `interp` radius laws evaluate in the shared slice parameter. Radius-function coordinates use document length units.
  Reference-image timeline objects transfer their embedded raster, plane placement, bounds, opacity, visibility, and independent u and v mirroring states.
  A Design document that declares no body or B-rep stream and contains a reference-image timeline object requires no B-rep carrier and reports no missing geometry or topology.
- **Topology: Partial.** Shell-reachable solid, sheet, wire, and mixed-dimensional general bodies transfer with shells, faces, loops, coedges, edge-ring wires, point wires, edges, and vertices. Tolerant coedges transfer their local 3D NURBS use curves and loop-ordered parameter intervals independently of the shared edge carrier. A null-curve edge whose two vertex references are identical transfers as a point edge on a degenerate carrier at that vertex. Closed edge incidence classifies solid bodies, and a point edge does not open a body; open face incidence classifies sheet bodies, face-less wire membership classifies wire bodies, and bodies containing both faces and wire edges classify as general. Unsupported surface records retain topology with unknown geometry; some procedural edges remain unresolved.
- **Tessellation: Partial.** Mesh-body `.paramesh` containers transfer into the IR tessellation arena with source triangle tuple order and the affine placement their Design mesh-body record stores, including reflected, sheared, and rotated placements and repeated component instances. A reflected placement reverses model-space geometric winding without reordering triangle corners or their attribute selectors. Vertex coordinates are stored at f32 precision, which the decode report states. Settled code-2, code-4, and code-5 channels transfer with their registry roles, element codes, value tables, addressing domains, and corner selectors; this includes authored per-corner colours and texture coordinates. Role-0 code-5 values also decode through their octahedral mapping into one unit normal per triangle corner. The placement cofactor transforms those normals and preserves their orientation under reflection and nonuniform scale. Registry field 7 transfers its unique source-classified topology pairs as neutral feature edges. Role-0 code-7 values transfer as the complete source face-group partition. An authored role-1 `tid` channel resolves its one-based values through the owning Design texture table and transfers disjoint per-resource triangle assignments; zero remains untextured. The version-2 descriptor grammar is closed over its six byte, terminal-delta, f32-vector, and packed-direction forms. The complete typed Design graph retains each tessellation's ordered mesh-feature/body ownership, reciprocal wrapper, shared Body owner, Scene records, Design join identity, and container-local version-4 mesh UUID. A mesh tessellation has no neutral B-rep body ID because its source body is triangle geometry. Texture-resource maps resolve by GUID to embedded image assets independently of map order. Display meshes of B-rep bodies remain outside the arena.
- **Design intent: Partial.** Document user parameters, sketch dimensions, and construction inputs transfer with source expressions, canonical evaluated values, dependency identities, local order, and full-fidelity native references. Coincident, midpoint, reflection-symmetry, curvature-continuity, orientation-preserving multi-pair offset, parameter-backed two-locus distance, parameter-backed angle-to-sketch-axis, single-locus radius and diameter, and parameter-driven rectangular-pattern relations transfer with typed operands. Rectangular patterns retain two unit directions, adjacent-instance spacing and count parameters, count including the seed, and complete instances whose fixed entity order and grid indices are proved by exact solved translations. Typed planar sketch curves form ordered closed profile loops when endpoint incidence is unambiguous, including bounded faces in branched line graphs. Nonplanar sketch lines, circles, arcs, and nonperiodic NURBS transfer into separate model-space spatial-sketch arenas with their owning Design placement applied. Planar and spatial Sketch nodes transfer the direct display visibility of the typed sketch container when that field is present. Extrude profile references distinguish an entire sketch, exact solved loop indices, exact bounded regions with immediate hole loops, and an unresolved native selection within a known sketch. Paired, repeated counted-, and other null-locus dimension frames retain their ordered sketch operands and role codes. Recipe-backed sketch dimensions transfer as native constraints with their complete ordered recipe-record operands. Every dimension without a typed locus or recipe frame transfers as a parameter-backed native constraint retaining its empty or payload-bearing companion. Indexed parameter scopes retain their family-local ordinal, serialized current and any serialized preceding ASM delta-state identities, ordered record-reference tables, state-linked cross-family feature dependencies, and exact authored feature-timeline position, including suppressed and state-null scopes. They transfer as neutral Sketch nodes and typed blind, two-sided, to-face, and target-shape Extrude nodes with profile-history dependencies, signed normal direction, independent first- and opposite-side draft angles, profile-plane, signed offset-profile-plane, or selected-face starts, signed termination-face offsets, and join, cut, intersect, or new-body result operation. Native scopes also retain their one-sided distance, one-sided to-face, and two-sided distance discriminators, typed body/profile/face/target-shape operand groups with ordered start and termination face roles, face operands resolved to exact face-recipe envelopes, counted i32 recipe nodes, and active B-rep candidate sets; neutral selected-face operands are disambiguated by membership in the scope's preceding history state. Ordered counted construction-operand groups, nested operand-identity chains and fixed persistent identities, ordered counted selection members resolved against persistent sketch geometry when possible, and typed edge Fillet, full-round Fillet, and Chamfer nodes with dimensional forms, center/side face semantics, and counted groups of ordered edge-recipe operands and complete i32 recipe programs also transfer. Fillet nodes retain each ordered edge group as a separate neutral radius assignment with its tangency weight. ASM history states, snapshot revision-reference runs, snapshot record revision identities, complete guarded per-state entity-version maps, fully normalized per-state RecordTables, re-derived stable topology and carrier graphs, and typed inserted/deleted/updated state transitions transfer. Unambiguous scope transitions trace changed topology and carrier slots through historical ownership to active body outputs. Design assignments, sketch-side records, construction recipes, body persistent-ID histories, variable-width face/edge design-reference tags, persistent references, MetaStream identities, and ACT change groups, table GUIDs, table references, channel registries, and document-root links transfer. Decode reports count native feature definitions, omitted feature scopes, retained native sketch constraints, omitted sketch relations, omitted dimensions, profile selections, face selections, edge-recipe selections, and lost edge selections independently for active and suppressed history. Unresolved dimension-companion operation semantics, recipe-to-B-rep identity, and unresolved Extrude selection identities remain open, so the Fusion feature history is not yet replayable.
  Configuration variants transfer with authored serialized order, active state, parameter and suppression overrides, material, and full native JSON.
  SurfaceTrim target faces, trimming paths, and selected removal-cell partitions transfer as typed operation semantics; the exact cell set remains explicit when it is not reducible to a canonical inside/outside region.
  Complete WorkPlane placement frames, including the referenced 362-byte and 373-byte forms, transfer as resolved datum-plane definitions; their construction-record references remain in the native scope.
  Surface extensions transfer their natural, tangent, and perpendicular boundary laws.
  `SpirePrimitive` scopes transfer as typed Coil nodes with exact driving dimensions, generated section, section placement, angular direction, taper, and result-body semantics.
  Compact `CoilPrimitive` scopes transfer as typed Coil nodes, including explicit origin, axis, and radial placement for the complete 432-byte or 442-byte eight-reference form; other placement forms retain their native construction.
  Ten-reference `CoilPrimitive` scopes transfer as typed Coil nodes with their Boolean or new-body operation and explicit matrix placement for the settled 572-byte matrix Boolean and 578-byte matrix new-body forms; the 450-byte Boolean form transfers its operation and retains the native construction when no matrix is serialized.
  Fixed-angle `Revolve` scopes transfer their operation, angle extent, axis, and sketch profile when the profile operand names a unique Sketch placement; unresolved profile groups remain native.
  Modern and legacy `Scale` scopes transfer as typed uniform body-scale nodes. Legacy five- and six-reference frames resolve their explicit point-data centers from centimetres to neutral millimetres, while modern fixed-center records remain native references. Body groups retain their exact construction identity when body-history resolution is incomplete.
  Single-edge sheet-metal `EdgeFlange` scopes, the class-keyed 591-byte full-edge multi-edge form, and the class-325/334 669-byte two-sided-per-edge form transfer as typed edge-flange nodes with resolved edge selections, distance or to-object height, angle, inside bend radius, inner-faces or outer-faces height datum, outside, inside, adjacent, or tangent-to-side bend position, and full-edge, symmetric, two-sided, or independent per-edge two-sided width. Multi-edge forms with other width-owner layouts remain native records.
  Single-edge sheet-metal `Hem` scopes transfer as typed hem nodes with their source edge selections, rule-derived bend radius, and the gap-length, rolled, or teardrop owner layout. Executed gap-length transitions project `Flat` or `Open` when their two bend carriers satisfy the settled radius invariant; otherwise the shared gap-length form remains explicit. Their direction projects from the signed carrier placement against the preceding source face, with ambiguous transitions unresolved.
  Surface-patch boundary components carry positional, tangency, or curvature continuity in source order. The neutral feature retains every known component condition and also exposes the uniform condition when all components agree.
  Fixed-path SurfacePatch boundary operands retain their alternate two-clause recipe structure. A unique shared-face boundary intersection resolves each operand to a preceding-state edge, and a complete ordered group resolves to one historical path with the scope selection retained as its native identity.
  Form scopes transfer their committed T-spline control cages into typed Form features through the serializer identity join or the validated compact one-cage envelope; T-spline topology, crease edges, grip coordinates, correspondence symmetry maps, symmetry plane frames, radial controls, and selector-preserving radial map pairs transfer into the subdivision arena. Radial map operands remain native until their namespace is resolved.
  Neutral-plane and parting-line `Draft` scopes transfer as typed draft nodes with their exact signed angle. Neutral drafts retain drafted-face and neutral-plane selections; parting-line drafts retain drafted-face and parting-tool selections, the WorkPlane pull direction, and the WorkPlane feature dependency. The pull direction composes the signed-angle sign with the oriented neutral carrier, and the neutral `outward` value is true for a negative signed angle. Any face recipe that does not resolve to active B-rep faces retains its native selection and the feature is reported incomplete. `SplitFace` scopes transfer typed face targets with either a Sketch path or one or more ordered WorkPlane tools.
  Extrusions driven by prior solid faces retain exact state-qualified profile faces when every counted selection member corroborates one owner face. Work-point records retain typed vertex, circle-center, two-edge, three-plane, edge-plane, and path-fraction construction rules with their exact source input arity. These rules project as neutral datum-point constructions while retaining the solved position. Edge-valued inputs retain their complete recipe operands and history context. Vertex-valued inputs resolve their persistent face references to an exact state-qualified historical vertex. Plane-valued inputs resolve to exact WorkPlane scopes and neutral feature dependencies through persistent identities. Other rule codes and counted inputs remain lossless native values.
  When design-intent decoding of a document fails, the decode keeps its geometry, topology, and product prerequisites and drops every design-intent record: sketches, features, parameters, and history. It reports the error-severity loss `design.intent-unreadable` when the Design records break their grammar, which a pinned decode refuses, or `design.intent-undecoded` when they hold a form the decoder has no reading for, which a pinned decode keeps. It records the failure in the native `design_intent_failures` arena. In an `.f3z` archive the failure is scoped to the member document. A resource refusal during design-intent decoding still refuses the whole document. Semantic patching refuses a source whose design intent was dropped.
- **Product structure: Partial.** Body transforms and root-component records transfer. `.f3z` archives merge multi-document XREF placements into the root document. Local components, occurrences, and fixed, revolute, and slider joints transfer. Component-path carriers place nested occurrences when their initial elements name one expanded instance or a complete local closing occurrence chain selects one of the element candidates. The closing chain lists the containing carriers outermost first and the target last; it resolves repeated holders even when the initial elements omit outer carriers. Conflicting element and closing-chain selectors retain the stored placement with `assembly.local-occurrence-path-pose-unresolved`. A carrier that names several instances is placed only by an inference that the decoder reports as `assembly.local-occurrence-path-pose-inferred` with the carrier, occurrence, and target counts, so it never reads as a stored placement. For each target, the decoder excludes instances claimed by paths that name one instance, then enumerates the assignments of the remaining carriers to distinct candidate instances, after the containing instances are corrected outermost first. It accepts an assignment only when it is the sole one under which every `inverse(W(parent)) * pose` agrees in rotation to 1e-6 and in translation to 1e-6 of its magnitude (at least 1 mm). Zero or several consistent assignments, or more than 100000 search steps, leave the carriers refused as `assembly.local-occurrence-path-pose-unresolved`. Other joint freedom codes remain open.
- **Presentation and metadata: Partial.** Linked source attributes, Protein appearance assets, material properties, body bindings, and per-body display visibility transfer. Appearance assets transfer from every document, including a document that serializes no B-rep stream. A document-local catalog that no body or face assignment names is a complete transfer; a serialized assignment that resolves to no topology is an appearance loss carrying the decoded asset count. Body appearance bindings resolve through an exactly framed named or bare typed owner, a browser-node GUID, or a browser-node reference, so a body carries its assigned colour in both Design segment generations. Face appearance bindings resolve through the B-rep face material attribute in both Design segment generations. External material-library display names and some schema fields remain unresolved.
  Canvas timeline objects with a structurally complete image-plane binding transfer as neutral reference-image features carrying their image asset, plane frame, opacity, and plane-local bounds; objects without a resolved binding remain identity-preserving native records and report an attribute loss. Decals transfer as presentation timeline objects. Neither counts as an incomplete shape-history operation.

### Write and round trip

- **Native write: Partial.** An unchanged retained source archive writes byte for byte. The writer patches model points, common analytic and NURBS B-rep curves and surfaces, rational/non-rational pcurves, procedural caches, sketch geometry, constraints, history fields, design records, supported ACT GUID, channel, registry, and root fields, and supported appearance properties in their original records. Source-less generation writes multi-body B-reps containing solid, sheet, wire, and mixed-dimensional general topology with analytic or rational/non-rational NURBS carriers; exact, compound, ruled, sum, revolution, offset, rolling-ball, taper, loft, G2-blend, and translational-extrusion surface constructions; exact-cache, compound, deformable, helix, vector-offset, and subset curve constructions; inline rational/non-rational NURBS pcurves; placements; document tolerance metadata; direct body/face color attributes; body/face/edge persistent-design tags; coedge-to-sketch provenance; typed ASM history; Design object and construction streams; sketch geometry and constraints; and Protein appearances with body bindings. Source-less ACT generation is rejected because it does not synthesize the required MetaStream record registry.
- **Write limits:** General writing requires a retained source archive and the original entity and record layouts. Source-less generation supports multiple placed bodies, regions, and shells with plane, cylinder, cone, sphere, torus, or rational/non-rational NURBS faces; multiple loops; shared radial edges; line, circle, ellipse, point-degenerate, or rational/non-rational NURBS edge curves; inline rational/non-rational NURBS pcurves; cache-local tolerant-coedge NURBS use curves; face-less wire bodies with chained regions and shells; edge-ring and point wires; and mixed face-and-wire shells containing either wire form. Retained cache-local tolerant-coedge NURBS use curves support structure-preserving geometry edits. Edits outside the listed fields are rejected.
- **Procedural write invariant:** One curve has at most one procedural construction. Exact-cache, compound, deformable, helix with or without a solved cache, vector-offset, surface-offset, spring (including conditional null-carrier ranges), subset, ranged and early-close projection, silhouette/taper-silhouette, two- and three-surface intersection, two-sided offset, and prefix-only blend/surface/parametric/skin definitions with paired analytic/NURBS surface and NURBS UV supports serialize with their native construction fields, child carriers, role fields, and solved caches. Scalar offset and blend-spine definitions remain rejected source-less until their external fields can be emitted without semantic loss.
- **Round trip: Partial.** Generated byte fixtures cover byte-exact replay and each writable geometry, history, Design, sketch, ACT, and appearance family.

See [`formats/f3d.md`](formats/f3d.md), [`formats/f3d-open-items.md`](formats/f3d-open-items.md), and [`formats/protein.md`](formats/protein.md).

## Siemens NX `.prt`

**Kernel:** Parasolid in an SPLMSSTR container

<!-- generated: dialects nx -->

**Ladder: L1.**

| Dialect         | Read     | Write |
| --------------- | -------- | ----- |
| `nx:splmsstr`   | detected | none  |
| `nx:legacy-cfb` | detected | none  |
| `nx:unknown`    | refused  | none  |

<!-- /generated: dialects nx -->

Connected B-rep on single-body, `RMFastLoad`-selected, and terminal-feature-lineage-resolved body images shows as extras. Feature and history transfer above that subset shows as extras until L4 coverage gates close. Unresolved multi-partition history blocks L3.

Legacy CFB directory streams are catalogued at their declared logical byte
spans, so the existing OM, structure, external-reference, and toggle extractors
can inspect them through the same bounded entry interface as SPLMSSTR streams.

Ordinary deltas REGION records retain the complete schema-selected fields.
Their native `region_type` stores the type byte, and `references` stores five,
six, or seven pointers in declared order. An undeclared `frame` or `owner` has
no entry; an explicit null retains XMT value `1`. First instances retain their
declaration and fields in the native schema-node arena.

Geometry annotations name the raw Parasolid stream and record offset, including
records selected from paired or unpaired deltas. Logical source-object identities
retain the selected model image's namespace.

### Read profile

- **Container and versions: Partial.** The codec decodes the SPLMSSTR directory, extracts and classifies embedded Parasolid partition, deltas, and related streams, resolves short and extended segment wrappers from their encoded extension lengths, retains fixed-ID NX object-model entities at their external index boundaries, retains offset-only object-model column storage as distinct bounded blocks, and exposes strictly framed JPEG preview dimensions and asset identity.
- **Geometry: Partial.** Points, analytic surfaces and curves, typed B-spline surfaces and curves, supported type-133 trimmed curves, and exact OFFSET_SURF and BLEND_SURF procedural carriers transfer into IR. A procedural carrier links bidirectionally to its typed construction. Nested OFFSET_SURF carriers evaluate recursively over analytic, NURBS, or evaluable procedural supports with cycle rejection. BLEND_SURF evaluation remains open where finite domains or branch selection are unresolved.
- **Topology: Partial.** Active body-image bands emit connected body, shell, face, loop, fin, edge, and vertex graphs with ownership, orientation, trimming, and incidence. A typed edge carrier remains attached when its serialized trim limits fail endpoint validation; the unvalidated parameter range is omitted. Validated intersection support-UV charts attach as coedge pcurves with their parameter ranges and fit tolerances. Missing and sentinel-bearing support lanes are reconstructed atomically by inverse parameterization only when every point forward-evaluates within the effective chart tolerance; nested procedural blend spines add their cache-fit tolerance and the dependent curve records the resulting bound. Carriers with exactly equal parameterization share a complete lane. Finite-tolerance EDGE records with a null curve pointer transfer as procedural tolerant-intersection carriers over their two adjacent face surfaces; the edge vertices bound the relation. Non-null shell BODY and REGION references supply ownership identity when either record is omitted; shell layouts use either a FACE chain or a face anchor with FACE back-references. Solid and sheet kinds derive from edge incidence. Inline Parasolid coordinates are in part-model space and bodies have identity placement. A validated partition shell defines a current topology image; paired deltas topology records remain revision history. Supported non-topology replacements and tombstones use the last event for each exact key, except that a surviving topology reference keeps its partition point, curve, or surface carrier when no later replacement exists. `RMFastLoad` selection intersects membership object IDs with topology node IDs and retains every body image whose complete nonempty FACE, EDGE, and VERTEX node-id set is a subset of the active object-id set. If no emitted body image has that complete-set relation, selection declines. When membership is incomplete, complete feature-history primary writers and later Boolean tool consumption select terminal bound partition images atomically. Feature-history composition remains unresolved when any emitted image lacks that complete lineage.
- **Tessellation: Partial.** Embedded JT 9 shape-LOD segments decode lossless and uniformly quantized coordinates, lossless and Deering normals, lossless and RGB/HSV-quantized colors, up to eight lossless or uniformly quantized texture-coordinate channels, and binary vertex flags. Topological dual-mesh connectivity and corner attribute indices reconstruct exactly. Logical shape-node to late-loaded payload ownership resolves through the property table. Common group-derived and instance-node paths accumulate affine transform attributes; each distinct root-to-shape path emits a tessellation with ordered instance provenance. Nonnegative-group triangles transfer in document units with transformed seam-preserving normals and codec-owned RGBA, texture, and flag channels parallel to deindexed vertices. Body association remains unresolved.
- **Design intent: Partial.** Feature-history record areas project ordered neutral features and retain exactly bounded operation records, byte-exact labels, and four object-index slots. `DATUM_PLANE` and `DATUM_CSYS` labels project as typed datum families with explicitly unresolved frames. Non-null header slots bind to uniquely addressed offset-only input blocks. Exact reuse of a resolved datum-plane or datum-coordinate-system construction block by a later operation input creates an ordered neutral feature dependency without assigning frame roles. Uniquely resolved parameter declarations appear as neutral parameter content on every consuming operation in serialized input order. Primary-body fields form ordered lineage dependencies and bind surviving segment body images as feature outputs; Boolean features also depend on the latest ordered tool-body writers. Unite, subtract, and intersect operations project as typed body-combine features with ordered native target/tool selections. `SEW` operations project as typed body-sew features; complete validated body operands supply the ordered body selection, while incomplete operands leave it unresolved. `TRIM BODY` operations project as typed body-trim features; one primary body and complete validated body operands supply the ordered target and tool selections, while incomplete operands leave both selections unresolved. The retained side remains unresolved. `TRIMMED_SH` and `EXTEND_SHEET` project as typed surface-trim and surface-extension operations with unresolved input selections and construction controls; output ownership does not identify their pre-operation operands. `EXTRUDE` operations project as typed extrusions; exactly one complete construction profile supplies its native profile identity, while absent or ambiguous profiles remain unresolved. A first-writer extrusion with one transferred solid or sheet output projects as new-body; later, wire, mixed-dimensional, multiple, and absent writer states remain Boolean-unresolved. Direction, termination, and draft remain unresolved. `OFFSET` operations project as typed surface-offset features; one output body with owned offset carriers at one exact carrier-normal distance supplies the support-surface selection. Each support resolves to a neutral face when ownership is unique and distinct; uniform face sense then supplies the face-normal-relative neutral distance with orientation-corrected sign. A single solid `THICKEN_SHEET` output body whose owned offset carriers have one exact finite nonzero signed distance projects one-sided thickness, while matched opposite equal-magnitude carrier sets over identical supports project twice that magnitude and a both-sided operation. The same support-face resolution rule applies; uniform agreement between a one-sided distance sign and resolved face senses projects the forward or reverse side. A single `BLEND` or `FACE_BLEND` output body whose owned blend carriers are circular projects with an exact common constant radius or a retained structural radius form. Complete bipartite support-surface graphs with unique face ownership project as resolved face blends. Other `BLEND` support graphs retain an unresolved edge selection as fillets; other `FACE_BLEND` support graphs retain unresolved face selections without changing family. `BLOCK` projects as a typed rectangular primitive; complete dimensions project in native order. With those dimensions, exactly one single-region, single-shell solid output body with a complete owned three-band orthogonal planar extent system supplies the derived right-handed rigid placement when exactly one dimension-to-band permutation matches. `SIMPLE HOLE` projects as a typed simple-hole operation; a `Hole_GeneralHole_Simple_Through_*` payload template projects through-all termination. A complete single construction group partitions through-hole operations by exact output-body ownership; each output is one connected solid region and shell, and equal-cardinality uniform owned bore cylinders supply one permutation-invariant diameter per body. Distinct output bodies may carry distinct diameters. The complete ungrouped operation set uses the same ownership rule. The complete `HOLE PACKAGE` operation set uses that ownership and bore-bijection rule without a simple-hole template. Every body partition with one hole operation and one bore supplies a canonical model-space axis position; common parallel axes supply direction independently of diameter correspondence. Complete output-body-owned pairs of coaxial conical boundary faces supply one common entry-and-exit chamfer diameter and included angle per body. Each neutral simple-hole feature owns its exact native template, redundantly witnessed scalar lane, and resolved construction-block references through source properties; entry-face ownership remains unresolved. `HOLE PACKAGE` retains unresolved form and entry-face fields. `RIB` and `CHAMFER` project as typed feature families with unresolved operands and dimensional fields. `Pattern Feature` and `Pattern Geometry` project as typed patterns with unresolved seed and transform fields. `SKETCH` operations project as ordered sketch history nodes with unresolved coordinate space and retain a typed sketch record joining the exact operation record to its resolved native input blocks in header-slot order. Named points bind through exact shared blocks or a unique same-store predecessor span; coordinate-pair records retain native sketch entities only when no stronger typed sketch entity graph exists, while solved sketch placement, remaining entity roles, profiles, and constraints remain unresolved. A separate named-point graph does not merge with coordinate-pair records without an explicit pair-to-entity relation. Segment tuples bind both serialized object-index aliases of each partition or plain cached-body image; either alias resolves feature selections and outputs to neutral body IDs when the image remains in the transferred model. Other named operations project as native features until their inputs are complete. Typed numeric expressions retain object identity, owning OM record, name, exact expression text, declared native unit, ordered exact-name parameter dependencies, and evaluated values for context-free and acyclic same-unit dependency arithmetic. Known millimeter, inch, and degree units normalize to canonical lengths or angles; other units remain native-only. Named arrangements retain ordered configuration names and default state. Exact agreement between the default arrangement and the part-level active-arrangement attribute assigns every selected current body to that active configuration; inactive configuration body states remain unresolved. Complete intermediate-body relations and other operation semantics remain open.
- **Product structure: Inspect.** Every indexed EXTREFSTREAM record retains its exact boundary and digest. Handle-set records additionally retain their declared counts, four raw ID slots, normalized persistent handles, closing-duplicate form, opaque-tail lengths, and exact byte offsets. Their four ID slots resolve atomically through the same-stream string table; slot zero names the child `.prt`, slot two supplies its directory, and each complete handle-set record binds to those child records. Equal persistent handles create explicit cross-stream identity edges between EXTREFSTREAM records and bounded OM records. End-anchored child-part names and paths transfer as ordered typed native records and also appear in source dependency metadata. Assembly graph instances, placements, and constraints remain open.
- **Presentation and metadata: Partial.** Every completely bounded Parasolid deltas transmit header, two- or four-null-reference stream trailer, full record, compact tombstone, BODY revision envelope with its bounded state tail, count-selected `term_use` numeric tail, maximal tagged-reference lane, and inline REGION schema declaration retains its stream, source bounds, identities, and decoded structural fields. Maximal inflated-stream spans outside those events retain exact bounds and digests. Length-bounded Parasolid attribute-class declarations retain stream-local class and field-record identities, exact printable class name, declared field count, typed primary storage, ordered catalog references, variant header words, and inflated-stream offset. Framed type-81 lists, type-82 integer lanes, type-83 finite binary64 lanes, and type-84 printable values retain exact identities, ordered reference slots, revision records, and byte spans. Every uniquely matched type-81 class discriminator resolves to its exact same-stream type-79 definition XMT independently of topology ownership. Topology records retain non-null attribute-list ownership. Unique topology-to-list and list-to-value chains transfer ordered integer, finite-double, and printable-string lanes to shell, face, loop, edge, coedge, and vertex source attributes with class-qualified family-and-ordinal names. Class-specific field assignment, BODY state-tail field roles, tagged-reference field roles, colors, materials, and other presentation semantics remain unresolved.

### Write and round trip

- **Native write: None.**
- **Round trip: None.**

Remaining geometry work includes unresolved procedural-intersection branches, freeform NURBS-offset blend spines, and other unsupported record families. Remaining structural work includes unmatched tombstones, multi-partition feature composition, assembly records, and NX object-model field serialization.

See the [format specification](formats/siemens_nx.md), [coverage contract](formats/siemens_nx-coverage.md), and [open items](formats/siemens_nx-open-items.md).

## CATIA V5 `.CATPart`

**Kernel:** CGM

<!-- generated: dialects catia -->

**Ladder: L3.**

| Dialect                           | Read                   | Write |
| --------------------------------- | ---------------------- | ----- |
| `catia:standard-nested`           | L1                     | none  |
| `catia:fbb-only`                  | L1                     | none  |
| `catia:e5-stream`                 | L1                     | none  |
| `catia:zero-entity`               | L1                     | none  |
| `catia:float-packed-inner-no-fbb` | L1                     | none  |
| `catia:inner-no-directory`        | L1                     | none  |
| `catia:unknown`                   | unclassified-recovered | none  |

<!-- /generated: dialects catia -->

Exact geometry and connected topology on the standard-nested and FBB-only bands set L3. Topology depends on resolved trim, support, and endpoint assignments; a part whose assignments do not resolve reports the unattached topology. Feature operations and sketches block L4.

### Read profile

- **Container and versions: Partial.** The codec decodes `V5_CFV2` containers, enumerates named outer and inner directory streams with reconstructed extents, inventories every bounded outer `FINJPL` block by stored name/type/family, reads the saved-by CATIA version/release/service-pack/hot-fix tuple, enumerates CATIA document references, and distinguishes standard-nested, FBB-only, zero-entity, float-packed, E5, and inner-without-directory layouts.
- **Geometry: Partial.** Standard-nested and FBB-only files transfer vertices, bridged planes, signed-axis analytic carriers, supported edge curves, consolidated NURBS carriers, uniquely domain-bound constant-offset constructions, exact two-support extrusion constructions, support-bound result/carrier/support surface closure, and fit-free rolling-ball surface jets. Standard binary32 cylinder, cone, sphere, and torus face carriers refine to complete consolidated binary64 frames when quantization selects one same-family record; repeated face carriers may share that exact source. Consolidated class-`0x60` group openers retain their type code after enforcing the fixed framing opcode. Class-`0x61` records retain their complete counted reference/tail form or long-form prefix, monotone member lane, five persistent references, and scalar. Consolidated cone-face records retain their complete reference-and-control program, angular scale, and half-angle. Their parameter-space point records retain all four prefix selectors and each exact finite scalar layout. Each chart binds its immediately following complete point run in serialized order; mixed class-`0x18` runs remain unbound atomically. Consolidated revolution records retain their unresolved profile reference, right-handed unit axis frame, full-turn angular chart, and profile interval. Consolidated class-`27` carriers retain five plane layouts with horizontal U, global-Z V, and increasing parameter bounds; a unique endpoint-lift witness supplies their neutral support binding. A profile interval selecting exactly one consolidated circle transfers a placed analytic directrix and neutral surface-of-revolution construction; absent and ambiguous matches remain native. E5 one-pcurve boundary supports lift analytic isoparametric lines and circles into exact 3D edge carriers and retain general nonplanar pcurves as exact parametric surface-curve constructions. Zero-entity streams transfer independently complete analytic and NURBS surface carriers and retain each carrier's complete face-local support tape, including exact inline UV endpoint pairs where stored. Freeform face aliases and unbridged planes remain unknown.
- **Topology: Partial.** Standard-nested and FBB-only files emit a connected body, shell, face, loop, coedge, edge, and vertex graph when trim, support, and endpoint assignment resolve. Reference-closed E5 graphs emit the same connected common-IR topology. Zero-entity topology retains a complete framed-record identity inventory, positionally aligned face, loop, and surface-support rosters with ordered logical members, loop classes, and absolute coedge senses, exact edge-stride references, positional oriented-use pairs, and counted vertex incidences in separate native registries. Edge strides atomically bind both adjacent support records, and counted incidence records bind their adjacent vertex owners. Loop-to-oriented-use, oriented-use-to-incidence, physical endpoint, and body/shell binding remain unresolved. Incomplete endpoint quotients and owner graphs decline atomically to disconnected geometry.
- **Tessellation: None.**
- **Design intent: Partial.** A formula with `LENGTH`, `ANGLE`, `Real`/`R`, or `Integer`/`I` scalar types transfers each uniquely bound scalar input independently of its sibling bindings and result closure. A compound relation-program instance whose selected typed expression and source symbols completely bind every distinct declared input transfers each compatible named scalar or unset input independently without assigning an output. A legacy named scalar with a unique acyclic descriptor chain ending in one of the same admitted numeric types transfers independently; a unique zero-input legacy relation replaces its generated literal when typed evaluation agrees exactly. Evaluated string and signed-integer packets transfer independently from their intrinsic packet types when their exact evaluated-value name production is present and no type descriptor competes with that packet type. A closed formula graph, including a zero-input constant formula, also transfers its resolved outputs when its arithmetic expression parses completely, evaluates with valid dimensions, and agrees exactly with any stored result. Formula outputs retain their defining expression when consumed downstream, including typed results without a saved evaluation. The source formula text and first-occurrence dependency order remain exact; evaluated lengths use millimetres, angles use radians, real values are dimensionless, and integer values require an exact signed 64-bit integral scalar. Generated input literals are marked derived. Standalone design objects consisting entirely of one exact empty principal-plane declaration class transfer built-in top, right, or front reference-plane history nodes. Sketch identity, placement, profiles, geometry, and constraints remain unresolved. Cyclic formula components, ambiguous input bindings, evaluated typed string relation incidence, remaining feature families, configurations, unresolved outputs, and incomplete relation outputs remain native.
- **Product structure: None.**
- **Presentation and metadata: Partial.** The summary-information JPEG preview transfers byte-exactly with its dimensions. Framed visualization value blocks retain source-schema identity, ordered presentation values, and exact encoded fields. Neutral visualization bindings, persistent tags, attributes, materials, and appearance bindings remain outside the IR.

### Write and round trip

- **Native write: None.**
- **Round trip: None.**

Remaining work includes endpoint incidence for additional variants, orientation signs, pcurve attachment, spline edge curves, remaining persistent edge/cache bindings, attributes, and the consolidated-stream tag resolver.

See the [coverage contract](formats/catia-coverage.md), [format specification](formats/catia.md), and [open items](formats/catia-open-items.md).

## Creo Parametric `.prt`

**Kernel:** Granite, serialized through PSB

<!-- generated: dialects creo -->

**Ladder: L1.**

| Dialect             | Read                   | Write |
| ------------------- | ---------------------- | ----- |
| `creo:depdb`        | L1                     | none  |
| `creo:nd`           | L1                     | none  |
| `creo:legacy-ascii` | detected               | none  |
| `creo:unknown`      | unclassified-recovered | none  |

<!-- /generated: dialects creo -->

Incomplete model-space coverage across analytic and spline carrier families blocks L2. Exact plane components, selected cylinders, placed sketches, and native design records show as extras.

### Read profile

- **Container and versions: Partial.** The codec detects `#UGC:2`, enumerates sections, identifies ND and DEPDB layouts, decodes supported PSB compact integers and floats, expands Unix-compress payloads, and retains complete counted `double_xar` scalar dictionaries with literal values and unresolved reference slots.
- **Geometry: Partial.** ActDatums and VisibGeom plane carriers transfer in model space. Finite `MdlRefInfo` lines and circular records transfer as model-space carriers; named conic records retain their endpoints, coefficients, parameters, and complete local-system slots without premature conic-family classification. Visible and nonvisible surface and curve namespaces remain separate and retain stable native identities, raw type bytes, feature ownership, topology links, exact parameter bodies, named prototype fields, and source offsets. Named surface prototypes, bounded curve parameter records, and tabulated-cylinder cubic curve replays retain typed named parameter wrappers, exact parameter and packed control-point bodies, and decoded two-coordinate control points where complete. Complete named ND plane and torus-family prototypes transfer their adjacent first positional instances from local frames and family parameters. Complementary five-coordinate hemisphere envelopes sharing a zero-major-radius prototype transfer as placed spheres. Other tagged positional torus/sphere radius overrides and complete terminal outline extents retain typed row-local fields until the same positional body establishes a complete model-space placement. Cylinder and cone prototype frames remain templates until a positional construction or feature placement establishes model space. Unbound straight `geom_type = 2c` rows transfer as planes and extrusion constructions. Replay-bound rows with a unique directrix-to-frame span assignment transfer as cubic NURBS curves, tensor-product extrusion surfaces, and extrusion constructions; other frame variants remain native. Topology-bound cylinders transfer when cap records establish their complete placement. Complete saved-section lines, arcs, and circles generate placed plane or cylinder carriers when the order and generated-entity tables bind them to a same-family surface owned by the linear sweep. Resolved linear sweeps also evaluate closed-profile vertex line carriers independently of extent trimming. A type-20127 zero-offset placement instruction resolves the blind class-917 circular section against its standard datum; the generated cap envelope aligns its saved circle with the model-space cylinder carrier. A class-913 slot fillet with two independent equal-gap parallel support pairs transfers its unique tangent cylinder. In a four-entry round table, a rowless third face inherits the complete cylinder equation of the following materialized cylinder under the schema-913 sibling invariant. A uniquely owned DEPDB section with one complete local-system frame uses its stored local z axis and origin as the section plane; this places its sketch against the stored perpendicular reference plane. Resolved rotational sweeps evaluate unbounded plane, cylinder, cone, sphere, torus, tensor-product NURBS, and non-axis profile-vertex circular orbit carriers independently of unresolved angular trimming. Explicit source-entity identifiers bind generated carriers to native surface rows. Feature-generated carriers are evaluated before native intersection curves and topology. Plane/plane intersections transfer as lines; unique plane/cylinder intersections transfer as circles, ellipses, or tangent lines; a two-generator plane/cylinder secant transfers when solved native endpoints select exactly one generator; internally or externally tangent parallel cylinders transfer their single common generator. Placed circular cones contribute perpendicular-plane section circles, tangent-plane generator lines, endpoint-selected two-generator apex sections, endpoint-selected coaxial-cone circles, endpoint-selected coaxial-cylinder circles, endpoint-selected coaxial-torus circles, and endpoint-selected coaxial-sphere tangent or secant circles. Placed spheres participate in plane-intersection and sphere-intersection circles; an equal-radius cylinder whose axis contains the sphere center contributes their single equatorial circle. Axis-normal planes contribute endpoint-selected tangent or secant torus circles. Coaxial cylinders, axis-centered spheres, and coaxial tori contribute endpoint-selected tangent or secant torus circles. Other secant cases with multiple components remain unresolved. Other analytic and spline families remain incomplete. Invariant-complete positional conic records additionally transfer as model-space ellipses. Strict-secant parallel cylinders transfer one common generator when solved native endpoints select exactly one of the two candidates. Analytic carrier pairs with one derived curve component transfer without solved endpoints; present endpoints must agree with that component. Multiple components require endpoints that select exactly one candidate. Every uniquely identified visible row without a solved carrier retains its native identity and containing geometry record as an explicit unknown carrier. Positive-ratio elliptical cones transfer tangent apex generators and endpoint-selected two-generator apex sections. Coaxial positive-ratio cones with proportional transverse quadratic forms transfer unique or endpoint-selected axis-normal elliptical sections, including reciprocal-ratio sections with exchanged principal frames. A cylinder through a sphere center transfers its equatorial tangent circle or one endpoint-selected secant circle. Third-plane intersections resolve vertices across every transferred multi-component analytic circle family when exactly one point remains. Planes containing a torus axis contribute the two exact meridian circles; paired solved endpoints select one component. Solved native edges on derived intersection lines use start-anchored unit carriers and `[0, length]` parameter intervals. Exact native line carriers retain their source parameterization and use projected endpoint intervals. Complete positional and uniquely face-bound labeled UV endpoint pairs transfer as straight pcurves when their face-surface images uniquely agree with the solved coedge traversal. Their mapped midpoints select minor, major, or full-turn parameter intervals on circular and elliptical native edges; adjacent face paths must agree. A periodic conic used only by one-edge closed native loops uses one full period from its seam vertex when no native pcurve candidate is present. Parabolic edges recover endpoint parameters from their focal frame. Hyperbolic edges recover endpoint parameters after paired vertices select exactly one of the two analytic branches. Degree-one nonperiodic NURBS edges algebraically invert positive-weight rational line spans and transfer any bounded interval whose solved vertices each have one global parameter. Higher-degree carriers use their full intrinsic knot domain when solved vertices uniquely match its endpoints. A positive-weight periodic NURBS used only by one-edge closed native loops uses its intrinsic domain when both bounds evaluate to the seam and no pcurve candidate exists. Exact line, conic, and NURBS edges on solved planar faces project into exact plane-chart pcurves when no native pcurve candidate is present, preserving the 3D carrier parameterization and edge interval. Coaxial constant-parameter circular edges on cylinders, spheres, and tori, plus circular or elliptical edges on matching cone parallels, project into exact affine surface-chart pcurves under the same absence rule, preserving their native angular parameter and edge interval across either cone nappe and signed torus ring branches. Exact sphere and torus meridian circles project to constant-azimuth affine pcurves, preserving their native angular parameter and edge interval through sphere poles. Exact generator lines on cylinders and positive-ratio cones project to constant-azimuth affine pcurves, preserving arbitrary nonzero native line scales and edge intervals. Positive-ratio elliptical cones participate in exact point containment, axis-normal and oblique ellipse, parabola, and hyperbola sections, and plane/plane/cone vertex solving; rotational-symmetry reductions remain restricted to circular cones.
- **Topology: Partial.** Native half-edges and closed loops decode. Canonical curve adjacency rows retain their feature owner, orientation bytes, incident faces, next-edge links, and source offsets as native records. The first resolved linear section sweep evaluates into a connected body, region, shell, correctly oriented cap and side faces, loops, coedges, edges, and vertices with exact plane and cylinder pcurves. It supports one line/arc outer profile with pairwise-disjoint, unnested, oppositely oriented line/arc holes; analytic line/line, line/arc, and arc/arc predicates reject touching or intersecting boundaries. A one-circle profile evaluates into two planar caps and one cylindrical side face with closed circular edges, seam vertices, constant-offset side pcurves, and paired radial uses. A full-turn, one-profile line/arc revolution evaluates into a connected solid across planar, cylindrical, conical, spherical, ring-torus, and spindle-torus faces. Axis vertices collapse; off-axis vertices become closed circular edges with exact analytic pcurves and paired radial uses. Later sweeps remain withheld until their Boolean operation is resolved. Native components with uniquely solved plane/plane/plane, plane/plane/cylinder, plane/plane/cone, plane/plane/sphere, plane/sphere/sphere, plane/coaxial-cone/cone, plane/coaxial-cone/cylinder, plane/coaxial-cone/torus, plane/coaxial-cone/tangent-sphere, plane/equal-radius-coaxial-cylinder/sphere, plane/axis-centered-tangent-sphere/torus, plane/plane/axis-containing-torus, plane/tangent-coaxial-tori, plane/plane/tangent-torus, or plane/tangent-cylinder-pair vertex coordinates also transfer as connected topology. Planar multi-loop faces require one strict containment outer boundary and transfer that loop as outer with every contained loop marked inner. Single-loop native faces transfer their sole loop as outer. Native non-planar faces transfer only with one loop until their byte-backed multi-loop discriminator is decoded. Multiple analytic intersection roots remain unresolved, and unsolved carriers stay linked opaque geometry.
- **Tessellation: Partial.** Complete named `prim_tristripsetwithatt` position arrays transfer as triangle strips with alternating winding. Primitive arrays without a complete position lane or persistent geometry binding remain native records.
- **Design intent: Partial.** Ordered stored feature-operation states and their current-state projection, the configuration driver-table root pointer, dependencies, the implicit `AllFeatur` entity/reference graph and mixed generated-entity tables, order-validated visible-to-nonvisible surface replay associations, placed and unplaced section sketches and their ordered planar-sketch history nodes, source-offset-scoped repeated sketch snapshots, typed and opaque `segtab` entities including type-10 circles, ordered saved lines, arcs, circles, and splines, typed horizontal, vertical, coincidence, point-on-object, tangency, perpendicular, parallel, equal, axial and central symmetry, same-coordinate, and radius/diameter constraints, snapshot-owned dimensions including geometry-free dimension tables and radius/diameter display semantics, curve-equation programs with scalar operators and standard mathematical functions, and cylindrical native-axis helix semantics transfer as typed or native design records. A resolved base linear section sweep carries its resolved sketch profile, direction, blind, symmetric, or two-sided extent, new-body operation, solid construction state, and evaluated output body. A resolved circular section sweep carries its resolved sketch profile, direction, blind extent, Boolean effect, solid construction state, and evaluated output body. A uniquely placed DEPDB rotational section carries its profile, axis, Boolean effect, solid construction state, native definition reference, full-turn angular extent when its angle choice is present, and evaluated output body. Repeated identical full-turn sequences remain separate native regeneration-state records. A class-923 datum without an owned plane row uses its uniquely owned definition's unique complete local-system frame when its stored x and z axes define a valid datum chart; incomplete sibling frames do not compete. Solver-only section entity identifiers transfer as shared native construction entities, preserving complete incidence references without assigning an unsupported geometry family. Current feature display names preserve the stored `id` or `ID` form while excluding the separate one-byte state prefix. Named datum-plane, draft, fill, surface-merge, boundary-surface, protrusion, extrusion, subtractive cut, and revolution families retain their exact operation family when their construction inputs remain unresolved. A current recipe supplies the linear or rotational construction and Boolean effect independently of the display-name family. Row-only class-927 and class-946 features remain typed drafts and surface merges when their display names and operands are absent. Non-rotational class-916 and class-917 section sweeps remain typed subtractive and additive extrusions when placement or extent operands are incomplete. Sketch entities reference model-space curve carriers only when a unique section placement materializes that carrier; unplaced entities and isolated sketch points retain no fabricated curve reference. Boolean classification treats only actual body outputs and prior new-body sweeps as established material; consuming operations do not fabricate a body when their source history is partial. The final stored state for each feature supplies its active recipe, Boolean effect, schema parent, and source tag while every preceding state remains an ordered native regeneration record. A nonzero geometry-row generator identity with no operation, feature row, or datum definition transfers as stored geometry. Unique feature-owned class-200 materialized surfaces also declare feature-result face identities; hole placement, thicken, and knit selections use those generated identities only with the corresponding producer dependency.
- **Product structure: Partial.** A unique native model-name header defines one product and one root identity occurrence. The product owns every transferred body. Each `NeuAsmSld` component row of an assembly transfers as a placed child occurrence of the root whose prototype is the referenced `.asm` or `.prt` model file (`creo_prt.md` §9). The referenced files are not opened. Placement constraints, family-table instance rows, and rows after the first row the grammar does not admit are reported as not transferred.
- **Presentation and metadata: Partial.** Container attributes transfer as source metadata; decode-coverage counts transfer as the decode report's coverage census. Materials and display data remain open.

`geometry_transferred` is true when any complete model-space carrier transfers.

### Write and round trip

- **Native write: None.**
- **Round trip: None.**

Remaining geometry work includes per-instance analytic parameter bindings, feature-generated carrier evaluation, dense curve and spline bodies, and complete face-instance placement.

See [`formats/creo_prt.md`](formats/creo_prt.md) and [`formats/creo_prt-open-items.md`](formats/creo_prt-open-items.md).

## Creo View `.pvz`

**Container:** ZIP package with one `.pvs` structure member and `.ol` geometry members

<!-- generated: dialects pvz -->

**Ladder: L3.**

| Dialect        | Read                   | Write |
| -------------- | ---------------------- | ----- |
| `pvz:pvs-0301` | detected               | none  |
| `pvz:pvs-0302` | detected               | none  |
| `pvz:pvs-0303` | detected               | none  |
| `pvz:pvs-0304` | detected               | none  |
| `pvz:pvs-0305` | detected               | none  |
| `pvz:unknown`  | unclassified-recovered | none  |

<!-- /generated: dialects pvz -->

The codec opens the ZIP framing, the `.pvs` stream directory, and the `.ol` stream directory, expands each GZIP stream under the decode caps and checks its CRC-32, classifies the package from the generation the `.pvs` member declares, and decodes product structure, exact B-rep, and tessellation. Every undecoded record family is named by a loss. Each exact stream becomes connected B-rep from bodies through vertices, with face regions, coedge senses, face sides, shells, and placed analytic and B-spline carriers in millimetres. Neutral structural validation passes on the decoded B-rep, and the solids convert to STEP. A package without exact streams carries placed tessellation and product structure. A geometry member with neither a tessellation stream nor an exact stream gives no body. Connected B-rep sets L3. No feature operation records transfer, which blocks L4. No evaluation covers `pvz:pvs-0302`; under scoring rule 2 that row is a named gap.

These gaps remain:

- A two-member radial ring can have two coedges with the same sense. The neutral check reports each such ring as a `coedge_pairing` warning.
- Composite edge curves and pcurves have no parameterisation (PVZ-23). Their edges have no neutral curve (`pvz/exact.curve-untyped`), their coedges have no pcurve, and their loops stay open (`pvz/exact.loop-open`).
- Secondary pcurves in the embedded B-spline domain are not written onto analytic faces (`pvz/exact.secondary-pcurve-omitted`).
- Coedges on some B-spline faces miss the edge ends by more than the agreement band (PVZ-24, PVZ-42, `pvz/exact.endpoint-mismatch`).
- Face records without a loop do not transfer (`pvz/exact.face-unbounded-omitted`).
- Exact-stream records with tag `0x0a` or an undefined tag do not transfer (PVZ-22, `pvz/exact.record-uninterpreted`).
- An `.ol` member that no definition names is not decoded (`pvz/geometry.member-unreferenced`).
- Texture images, texture bindings, and decals are not decoded (PVZ-17), and texture coordinates are dropped (`pvz/tessellation.texture-coordinates-dropped`).
- The patch-header face references are not decoded (PVZ-14), so appearances do not bind to exact faces and face colors do not transfer.
- Edge tessellation does not transfer (`pvz/tessellation.edges-not-transferred`).
- Loose `.pvs` and `.ol` files outside a package are not detected.

### Read profile

- **Container and versions: Partial.** The codec admits the ZIP package through the shared archive snapshot, requires exactly one `.pvs` structure member, and classifies the `PV-PVS0301` to `PV-PVS0305` binary structure signatures and the matching `version` attribute of the XML structure form. A structure member that declares any other generation is read on the residual path and reports `pvz/source.dialect-unverified`. Loose `.pvs` and `.ol` files outside a package are not detected.
- **Structure: Partial.** The binary and XML structure forms decode into product definitions with their names and properties, and into the expanded occurrence tree with placements as a rigid transform and a uniform scale. Appearance palettes, illustration and group elements, occurrence flags and extensions, typed definition bytes, and geometry-element bounds report `pvz/structure.*` losses.
- **Geometry and tessellation: Partial.** Each geometry member a definition names becomes a body owned by every such definition. When the member's exact-geometry stream decodes, the body holds its neutral B-rep: analytic and B-spline face carriers, edge curves, coedge pcurves, loops, vertices, closed shells, and regions, in millimetres. The open shells of the stream form a second, sheet body that the same definitions own. Edge records that store one model edge once per coedge use join into one shared edge. Carriers with no neutral form, omitted pcurves, open loops, gauge face sides, faces without a loop, and merged or collapsed edges report `pvz/exact.*` losses. A stream that does not decode is given up as an `ol-stream` part, and the member keeps its tessellation alone. The body also holds one tessellation per appearance and vertex layout, with per-patch triangle groups and the member's appearances bound to the tessellations. Edge tessellation, texture coordinates, the patch-header face references that would bind appearances to exact faces, and the other attribute and tessellation records report losses.

### Write and round trip

- **Native write: None.**
- **Round trip: None.**

## SolidWorks eDrawings `.eprt` and `.easm`

**Container:** ZIP package with an `eModel` member that holds a HOOPS Stream Format model

<!-- generated: dialects edrawings -->

**Ladder: L2.**

| Dialect               | Read                   | Write |
| --------------------- | ---------------------- | ----- |
| `edrawings:hsf-19-10` | detected               | none  |
| `edrawings:hsf-18-00` | detected               | none  |
| `edrawings:hsf-19-00` | detected               | none  |
| `edrawings:unknown`   | unclassified-recovered | none  |

<!-- /generated: dialects edrawings -->

The codec opens the ZIP framing, reads the wrapper of the `eModel` member, expands its zlib model stream under the decode caps, and classifies the package from the stream version in the comment line. The dialect `edrawings:hsf-19-10` covers streams re-saved by the eDrawings viewer, and `edrawings:hsf-18-00` and `edrawings:hsf-19-00` cover streams written directly by SolidWorks. The writer and the declared version occur together in the observed files (EDR-10). The codec walks the model stream with the exact record rules of the dialect and rebuilds each body from its display meshes as a faceted B-rep: planar faces with straight edges. A part becomes one part definition. An assembly becomes one part definition for each distinct list of bodies, group definitions for the assembly and its nested sub-assemblies, and an occurrence tree with the absolute placements of the instances.

These gaps remain:

- The stream holds display meshes only. Bodies come out as planar faces, and decode reports `edrawings/geometry.reconstructed-from-mesh` (EDR-08).
- Bodies that are not watertight become sheets (`edrawings/geometry.open-body`).
- Materials, document properties, and lighting do not transfer (EDR-06).
- Attribute records with an unknown mask stop the walk, and the model stream is given up as `decode/record.undecoded` (EDR-07).
- Stream versions other than `19.10`, `19.00`, and `18.00` are read on the residual path (EDR-04, `edrawings/source.dialect-unverified`).
- Colours of face groups, part-level colour overrides, and display-state colour overrides of `edrawings:hsf-18-00` and `edrawings:hsf-19-00` do not transfer (EDR-13, `edrawings/appearance.face-colour-reduced`, `edrawings/appearance.override-dropped`).

### Read profile
- **Container and versions: Partial.** The codec admits the ZIP package through the shared archive snapshot, requires an `eModel` member, and reads its wrapper and zlib stream. The package members are listed with their roles.
- **Geometry: Partial.** The model stream is walked and decoded. Shells become faceted bodies in millimetres, with colours, names, and the current display state. Only display meshes exist in the source.

### Write and round trip
- **Native write: None.**
- **Round trip: None.**

## Alibre Design `.AD_PRT` and `.AD_ASM`

**Container:** Microsoft Compound File with a flat root; the `SAB_DATA` stream holds an ACIS binary body

<!-- generated: dialects alibre -->

**Ladder: L3.**

| Dialect                  | Read     | Write |
| ------------------------ | -------- | ----- |
| `alibre:cfb-acis-binary` | detected | none  |
| `alibre:cfb-assembly`    | detected | none  |
| `alibre:unknown`         | refused  | none  |

<!-- /generated: dialects alibre -->

The codec detects a part from the streams `SAB_DATA` and `STEP_DATA`, frames the ACIS binary stream with the identifier table and the extended entity base (`alibre.md` §2), and decodes it through the shared ASM/ACIS decoders into a connected B-rep with analytic and B-spline carriers in millimetres. A part becomes one body under one root product definition. The feature history of `STEP_DATA` transfers as design records: one scope with a timeline, a feature for each state, sketches with their entities and constraints, and parameters. These design records are a partial extra above L3, which the B-rep sets. They cover the origin, axes, planes, offset planes, sketches, extrusions, revolutions, fillets, holes, and lofts, and the sheet-metal rule of a sheet-metal part. A `STEP_DATA` stream that does not read keeps the body and reports `alibre/history.stream-unread`. An `.AD_ASM` assembly becomes a root assembly definition whose occurrences place the parts and subassemblies it names, decoded from the files beside it.

These gaps remain:

- The side faces of a lofted solid keep the solved B-spline cache as carrier, and its `intcurve` edges have no typed 3D curve, and its coedges carry no pcurve (ALB-01, `alibre/geometry.procedural-surface-untyped`, `alibre/geometry.pcurve-undecoded`). The cap faces rest on `plane` carriers.
- Feature families without a decoded record, the loft settings, the selection of edges and faces by topology signature, and the logicals of the operation entities stay unread (ALB-02, ALB-06, ALB-07, ALB-08, `alibre/history.operation-unmapped`, `alibre/history.edge-selection-unresolved`, `alibre/history.face-selection-unresolved`).
- Every stream other than `SAB_DATA` and `STEP_DATA` does not transfer (ALB-03, `alibre/source.streams-undecoded`).
- A sheet-metal part (`.AD_SMP`) decodes as a part, and its sheet-metal settings transfer as one sheet-metal rule; the relief type code stays a native option (`alibre/history.sheet-metal-settings-unmapped`); its flat pattern and flange features are not read (ALB-04).
- A constraint on origin datums transfers as a joint; a constraint on a face or an edge, and every angle, does not (ALB-09, `alibre/assembly.constraint-unresolved`). The configurations of an assembly transfer as design configurations; the configuration of a component that an inclusion selects, and flexible subassemblies, do not (ALB-11, ALB-12, `alibre/assembly.configuration-unmapped`).

### Read profile
- **Container and versions: Partial.** The codec admits the compound file and requires one of two stream pairs: `SAB_DATA` and `STEP_DATA` for a part, `CONSTITUENTS` and `STEP_DATA` without `SAB_DATA` for an assembly. It classifies the ACIS save format of a part on the kernel layer; an assembly has no kernel layer and runs no admission gate.
- **Geometry: Partial.** Planes, cylinders, cones, tori, and B-spline carriers decode with exact topology. Procedural constructions stay unknown.
- **Design: Partial.** The feature history of the supported operations decodes into the design layer. Selections of edges and faces stay unread.

### Write and round trip
- **Native write: None.**
- **Round trip: None.**

## OpenUSD layers

**Model:** USDA text layer of prim, property, and metadata statements; USDC binary layers are identified by their bootstrap header

<!-- generated: dialects usd -->

**Ladder: L2.**

| Dialect           | Read                   | Write    |
| ----------------- | ---------------------- | -------- |
| `usd:usda-1.0`    | L2                     | verified |
| `usd:usda-1.1`    | detected               | emitted  |
| `usd:usda-1.2`    | detected               | emitted  |
| `usd:usda-1.3`    | detected               | emitted  |
| `usd:sdf-1.4.32`  | detected               | none     |
| `usd:usdc-0.0.1`  | L2                     | none     |
| `usd:usdc-0.1.0`  | L2                     | none     |
| `usd:usdc-0.2.0`  | L2                     | none     |
| `usd:usdc-0.4.0`  | L2                     | none     |
| `usd:usdc-0.5.0`  | L2                     | none     |
| `usd:usdc-0.6.0`  | L2                     | none     |
| `usd:usdc-0.7.0`  | L2                     | none     |
| `usd:usdc-0.8.0`  | L2                     | emitted  |
| `usd:usdc-0.9.0`  | L2                     | none     |
| `usd:usdc-0.10.0` | L2                     | none     |
| `usd:usdc-0.11.0` | L2                     | none     |
| `usd:usdc-0.12.0` | L2                     | none     |
| `usd:usdc-0.13.0` | L2                     | none     |
| `usd:usdc-0.14.0` | L2                     | none     |
| `usd:usdc-0.15.0` | L2                     | none     |
| `usd:usdz`        | L2                     | emitted  |
| `usd:unknown`     | unclassified-recovered | none     |

<!-- /generated: dialects usd -->

The codec detects USDA layers, USDC layers, and USDZ packages, classifies the layer from its header version, reads the whole USDA grammar and every USDC version from 0.0.1 to 0.15.0 into one layer model, and composes the root layer stack with the layers it names, opened from the package or beside the input: sublayers, references and payloads to other layers, selected variants, internal references and payloads, inherits, specializes, `over`, `class`, `active`, and instancing. Each scene prim becomes a product definition and an occurrence with its transform-op stack as an affine placement. Meshes become placed tessellations with their normals, texture-coordinate sets, and face subsets; basis curves and NURBS curves become wire bodies on exact NURBS carriers; NURBS patches become sheet-body faces on NURBS surfaces, bounded by their trim loops or by the sides of their parameter range; intrinsic primitives become exact B-rep solids, and a `Plane` an exact sheet; each B-rep of a `BrepArray` prim (the preliminary `UsdSolid` schema, §17) becomes a B-rep body on NURBS carriers with its trim curves as pcurves, or, with no trim curves, the projections of its edges onto its faces, the material of a `face` or `brep` subset of the prim binds to those faces or bodies, and a fallback `Mesh` that names the prim becomes the body's tessellation; `UsdPhysics` scenes, rigid bodies, articulation roots, mass properties, colliders, physics materials, joints, joint drives, and PhysX gear and rack-and-pinion joints become physical records and assembly joints in kilograms, millimetres, and radians, and a generic joint whose `PhysicsLimitAPI` instances lock every axis but rotation about and translation along its Z axis becomes a cylindrical joint, or a revolute or slider joint when one of those two is locked too, with the limits of its free axes, and the PhysX scene, rigid-body, articulation, collision, material, tendon-attachment, joint, joint-axis, limit, mimic-joint, drive-envelope, tendon-axis, and joint-state schemas become `physx` solver settings with dimensioned values; each joint is also a design `Joint` feature, held in an unordered group that is a root container of the stage's design scope, with frame connectors on the whole occurrences of its bodies at its local frames, and the settings of a joint prim and a relationship that names a joint name that feature (a decode at geometry depth states neither the features nor these settings, and charges `decode/depth.not-delivered` for `design`); constant display colors become body colors; and `UsdPreviewSurface`, `MaterialX` OpenPBR and Standard Surface, and MDL materials become appearances bound to the tessellations, to the triangle groups of their `materialBind` subsets, and to the faces of NURBS patches, with the inputs of every render context and the image textures that drive them; an MDL material keeps its module and subidentifier, and one with the OmniPBR parameters, such as an Omniverse material library preset, is read as OmniPBR; an image in the package becomes an embedded asset, and another image an external asset at the location the decode's companion source gives (`usd/appearance.texture-unlocated` when it gives none). Lengths are scaled from scene units to millimetres. Arcs to layers that do not open become external prototypes. Every construct with no neutral form is named by a `usd/*` loss. Placed meshes and NURBS geometry with units set L2.

These gaps remain:

- USDC splines, array edits, and unregistered list operations are not read (`usd/crate.value-not-read`).
- Sublayers and arcs to layers that do not open become external prototypes (`usd/composition.layer-unavailable`, `usd/composition.sublayers-not-composed`, `usd/composition.external-arc`).
- A `Capsule_1` with unequal radii is placed without geometry (`usd/prim.intrinsic-not-transferred`).
- Subdivision meshes transfer as their control cages (`usd/mesh.subdivision-not-applied`).
- Wire edges and point shells of `BrepArray` prims, and their geometry subsets other than `face` and `brep` subsets that bind a material, do not transfer (`usd/brep.element-not-transferred`, `usd/brep.subset-not-transferred`, USD-07, USD-08). A B-rep with a face between two solid regions does not transfer and is given up (`decode/record.undecoded`). A face on a plane, cylinder, or cone with no loop that holds an edge or a vertex is stated partial (`usd/topology.face-boundary-unstated`).
- A NURBS patch whose trim curves do not form closed loops in its parameter range is bounded by the sides of that range (`usd/nurbs.trim-not-transferred`).
- The face of a NURBS patch is the region inside an odd number of its trim loops; a loop whose direction disagrees with its nesting depth reports `usd/nurbs.trim-region-assumed` (USD-01).
- Primvars other than normals, texture coordinates, and display color; texture networks other than the image nodes of §15.6, such as packed `ORM_texture` inputs and procedural nodes; and materials other than UsdPreviewSurface, `MaterialX` OpenPBR and Standard Surface, and OmniPBR do not transfer.
- Time samples and splines transfer as their default value or first sample (`usd/attribute.animation-not-transferred`).

### Read profile

- **Container and versions: Partial.** USDA 1.0 to 1.3 and the legacy `#sdf 1.4.32` cookie are admitted; another text version is read on the residual path and reports `usd/source.dialect-unverified`. USDC 0.0.1 to 0.15.0 layers are read. A USDZ package is read through its first member, and its other members are the layers that the package's arcs name.
- **Structure: Partial.** Composition of the root layer stack and the layers it names gives the stage prims; scene prims become definitions and occurrences, and instances of one prototype share definitions. References and payloads to layers that do not open become external prototypes. Physics scenes, collision groups, lights, cameras, render settings, skeletons, and other prim types with no neutral form are reported by type. Applied API schemas with no neutral form, such as the PhysX schemas, are reported by name.
- **Geometry and tessellation: Partial.** Meshes, basis curves, NURBS curves, NURBS patches, `BrepArray` B-reps, and intrinsic primitives transfer in millimetres in their prims' local coordinates. Faces below three vertices or indexing no point, unmapped normals, overlapping subsets, and invalid curve and patch counts report losses.

### Write and round trip

- **Native write: Partial.** The writer emits a USDA layer in metres (`metersPerUnit = 1`), or in the metres per unit that the scene options of the write (`EncodeInput::scene`) select, with one root prim per root occurrence; the same layer as a USDC 0.8.0 binary layer (`usd:usdc-0.8.0`, selected by `--to usd:usdc` or a `.usdc` output path), with LZ4-compressed structural sections and compressed integer and floating-point arrays; or a USDZ package that holds the USDA layer (`usd:usdz`, selected by `--to usd:usdz` or a `.usdz` output path). Occurrences become `Xform` prims with `matrix4d` placements; a definition placed more than once is written once under the abstract `Prototypes` prim and referenced, with leaf placements marked instanceable; a body named other than its occurrence or prototype keeps its name on its own prim under it. Tessellations become `Mesh` prims with normals and triangle groups as `GeomSubset` prims; a body with faces becomes a `BrepArray` prim (§17) that holds its exact B-rep on rational NURBS carriers, with trim curves for its edgeuses and a `materialBind` `face` subset for each material bound to faces, beside fallback prims that name it in `customData`: the body's tessellation, or, for a body with no tessellation, a `NurbsPatch` prim for each untrimmed face on a NURBS surface and one `Mesh` prim of its other faces, meshed by `cadmpeg-tessellate`, where each `NurbsPatch` binds the material of its face and the `Mesh` binds each face material to the triangles of its faces in a `materialBind` subset; a face with no loop gets the boundary of its surface domain as its outer loop, with a seam edge where two sides coincide; a body with a carrier that has no NURBS form has fallback prims only and reports `usd/export.brep-not-written`, and a `BrepArray` prim with a pcurve that has no image on its NURBS surface has no trim curves and reports `usd/export.brep-untrimmed`, and a pole of a loop with no trim curve is left out of its loop and reports `usd/export.brep-pole-not-written`; line and NURBS wire edges and free curves become `NurbsCurves` prims; free points become a `Points` prim; appearances become materials with a `UsdPreviewSurface` shader and a `MaterialX` shader (the source's `MaterialX` node, or OpenPBR), and the source's MDL shader, by its module and subidentifier, for an MDL source; parameters the shaders share are translated between them, and textures become a `UsdUVTexture` network, `MaterialX` image nodes, and OmniPBR texture inputs. A USDZ package holds as members the embedded images and the images of external assets that the write's asset source reads (`cadmpeg convert` reads them relative to the input file); a texture image that the output names by a path reports `usd/export.texture-external`. Texture-coordinate sets become `texCoord2f[]` primvars, a triangle group with its own appearance a `materialBind` subset that binds it, and a triangle group that names a face the material bound to that face, in the subset of that material's other triangles. The scene options select the up axis, Y or Z, and the writer turns each root prim to it with an `xformOp:rotateX:upAxis` op and turns an authored gravity direction, and the initial velocities of a rigid body on a root prim, to match; they can also leave out the `BrepArray` prims, which reports `usd/export.topology-tessellated`, and the `MaterialX` shaders. A part occurrence states `kind = "component"`, or `"assembly"` above other parts, and its ancestors `kind = "group"`. `usdchecker` resolves the `MaterialX` shader ids only in an OpenUSD build with `MaterialX` support. Rigid bodies, articulation roots, mass properties, and colliders become `UsdPhysics` API schemas on their prims, physics scenes, physical materials, design `Joint` features, and assembly joints that no feature restates become prims of a `Physics` scope, `physx` solver settings become PhysX API schemas on the prims of their records, and the joints are fixed, revolute, prismatic, spherical, distance, and generic joints with their limits and drives, and PhysX gear and rack-and-pinion joints that couple other joints, in a layer of kilograms and metres. An occurrence that a joint connects applies `PhysicsRigidBodyAPI`. Joint families with no `UsdPhysics` type report `usd/export.joint-not-written`. Design features other than joints, and the configuration, arrangement, and occurrence state of a design scope, report `usd/export.design-not-written`. A body written as a group of prims carries its rigid body and mass on the group prim; one with a transform of its own reports them as `usd/export.physics-not-written`. Sketches and design parameters are not written. Faces that do not mesh and binary32 rounding report `usd/export.*` losses. The output passes `usdchecker`.
- **Round trip: Partial.** A decoded layer written and decoded again keeps its tessellations, NURBS patches, curves, occurrences, appearances, physical records, and joints, within one binary32 rounding of each coordinate, and its B-rep bodies, as NURBS carriers within the model tolerance; intrinsic primitives come back as B-rep bodies on NURBS carriers. `scripts/check-usd-simulation.py` simulates the scenes in `crates/cadmpeg-codec-usd/tests/simulation` in PhysX and Newton on the CPU, before and after a round trip: gear, rack-and-pinion, and mimic couplings, initial velocities, and gravity hold their stated relations and the two runs agree. A saved CADIR document holds the joints as design `Joint` features and writes the same joints and PhysX schemas. Instanced subtrees whose shared definitions hold child occurrences are written in full under each instance, so the second decode gives each of them its own definitions.

## STEP Part 21

**Model:** ISO 10303-21 clear-text exchange with AP203, AP214, or AP242 application data

<!-- generated: dialects step -->

**Ladder: L8.**

| Dialect                   | Read                   | Write    |
| ------------------------- | ---------------------- | -------- |
| `step:ap203-e1`           | L9                     | verified |
| `step:ap203-e2`           | detected               | emitted  |
| `step:ap214`              | L9                     | verified |
| `step:ap242`              | L9                     | none     |
| `step:ap242-e1`           | detected               | emitted  |
| `step:ap242-e2`           | L9                     | verified |
| `step:ap242-e3`           | detected               | verified |
| `step:part28-xml`         | refused                | none     |
| `step:ap242-bo-model-xml` | refused                | none     |
| `step:part26-hdf5`        | refused                | none     |
| `step:unknown`            | unclassified-recovered | none     |

<!-- /generated: dialects step -->

Part 28 XML, Part 26 binary/HDF5, and AP242 BO-Model sidecars are outside the declared bands. ZIP packaging is an extra read profile for the `ISO-10303.p21` root; subsidiary graph composition is outside the declared band. AP203/AP214 mark constructs their schemas cannot carry as inapplicable. The declared bands carry no feature replay histories, sketch-constraint systems, or assembly mates, so L4, L6, and the L7 mate requirement are inapplicable. AP242 construction-history entities are outside the declared bands.

### Read profile

- **Container and versions: Band-wide.** The codec detects clear-text exchanges, parses headers and all DATA sections, parses edition-3 ANCHOR, REFERENCE, and SIGNATURE sections, reports schemas and external dependencies, and names every undecoded entity family.
- **ZIP packaging: Extra read profile.** The codec recognizes a PKZIP 2.04g stored or Deflate archive with the exact `ISO-10303.p21` root, reports every physical member, validates root-relative REFERENCE paths, and decodes the root exchange. It does not merge subsidiary exchange graphs.
- **Geometry: Band-wide.** Millimeter-normalized points, placements, analytic curves and surfaces, polylines, rational and non-rational NURBS, parameter- and Cartesian-trimmed curves, composite and surface curves, 2D pcurve replicas, offsets, sweeps, revolutions, curve-bounded surfaces, and geometric sets transfer with their unit and orientation semantics.
- **Topology: Admitted construction set.** Schema-valid fixtures cover manifold and faceted B-reps, void and sheet shells, face-based surface models, shell- and edge-based wireframe models, geometrically bounded surface sets, oriented shells and faces, seam edges, subedges, connected subsets, polygon loops, edge loops, and singular vertex loops. These constructions transfer through connected body, region, shell, face, loop, coedge, edge, vertex, and pcurve ownership. Records claimed only by a failed mandatory root remain named opaque, and downstream product bindings omit the uncommitted body. Other STEP topology families remain outside this admitted construction set.
- **Tessellation: Band-wide where carried.** AP242 shared coordinate lists, local point-index tables, tessellated curve sets, normals, faces, strips, fans, shells, solids, product-linked tessellated shape representations, exact-body links, tessellated annotation descendants, and uniquely repositioned tessellation placements transfer without duplicating exact solids. Conflicting placements retain source coordinates with an explicit loss.
- **Design intent: Inapplicable.** These application protocols exchange solved product shape and structure.
- **Product structure: Band-wide.** Product identity, occurrences, mapped items, occurrence-specific mapped placements, relative placements, context-dependent transformations, and named external document/resource dependencies transfer. Mapped items directly owned by a drawing graph, or contained in its geometric or tessellated item sets, remain presentation mappings and do not alter product body placement. Repeated child uses resolve through their usage-owned shape representations; a source without that occurrence identity remains explicitly ambiguous.
- **Presentation and metadata: Band-wide.** Layers, direct and overriding styles, colors and surface transparency on topology, exact geometry, tessellation, geometric sets, null styles, semantic dimensions/tolerances/datums/datum targets and datum-target bases, resolved geometric-item PMI targets, presentation annotations including explicit occurrence visibility and annotation-placeholder occurrences with leader lines, validation properties, limits-and-fits classes, and the core drawing graph (definitions, revisions, sheet revisions, views, sizes, draughting models, callouts, and placeholder associations) transfer. Drawing relationships transfer when a source has one neutral, named opaque, or source-native identity; a terminal source-typed target without a neutral identity receives an identity-only record in the STEP `drawing_targets` native arena. Multiple identities remain in the raw source parameter with `drawing.relationship-target-ambiguous`. Context-dependent style branches without a selected neutral presentation context retain source references with an explicit loss. Unmodeled application records and drawing graphics remain named opaque records with identity and references.
- **Byte accounting: Band-wide.** Every input byte is structural, typed, or part of a named opaque record; unclassified bytes fail the accounting invariant.

### Write and round trip

- **Native write: Semantic.** The writer selects AP203 edition 1 or 2, AP214, or AP242 edition 1, 2, or 3 and declares the exact target schema. It emits source-less documents and typed edits for analytic and NURBS geometry, connected solid/sheet/wire topology, pcurves including 2D replicas, singular loops, rigid body placements, product occurrences, tessellation, visibility, layers, named colors, surface transparency, and semantic or presentation PMI where the selected application protocol carries them.
- **Drawing write boundary: Explicit.** The reader transfers the core drawing graph, but the writer does not generate drawing pages or views. Planning emits the representable model and records the omitted drawing graph; `--reject-lossy=export` refuses the plan before writing.
- **Procedural geometry: Native where modeled.** Trimmed and replica curves, spatial-offset curves, linear sweeps, axis revolutions, replica and parallel-offset surfaces, and degenerate tori emit as their native STEP entities. Other definitions emit their solved carrier with a machine-readable loss. Curve-bounded surfaces lack the boundary-curve surface association required for valid native regeneration and therefore reduce with a loss; `--reject-lossy=export` refuses the plan.
- **Fidelity policy: Explicit and atomic.** Planning returns the representable subset and every unsupported semantic fact. `--reject-lossy=export` rejects a lossy plan before writing any byte. Retained opaque records and opaque presentation targets produce losses. AP-specific tessellation and PMI compatibility is checked against the selected target.
- **Round trip: Complete for generated outputs.** Source-less, edited, schema-targeted, topology, geometry, product, tessellation, presentation, and PMI outputs re-decode to typed IR. No independent application acceptance gate runs on generated outputs, so the format does not pass L9. The optional [`verify-step-occt.py`](../scripts/verify-step-occt.py) and [`verify-step-gmsh.py`](../scripts/verify-step-gmsh.py) scripts are environment-driven validators for provided Part 21 files; they are not an in-tree generated all-target acceptance matrix.

## Maintaining these profiles

Per-format specifications in [`formats/`](formats/) define byte semantics. Adjacent `*-open-items.md` files contain unresolved fields and structures. Every **Partial** domain names its remaining work here or in the linked open-items document.

The generated cells and the profile prose answer different questions. A cell is the row's disposition after fixture gating: `detected` means the codec classifies the dialect but no fixture in the repository backs a score for it, so it can state capability the prose describes and the cell still reads `detected`. A `detected` cell does not limit the headline level. A recorded evaluation backs the level without a committed file. A level named in profile prose names the ladder rung that capability text describes. Edit a cell only through `crates/cadmpeg-registry/docs/dialect-support.toml`; edit prose only outside a generated region.

## Solid Edge `.par`, `.psm`, and `.asm`

Detected by compound-file content. The reader lists streams and reads primary
Parasolid partitions from every document kind it detects (part, sheet metal,
assembly, and family of assemblies) into bodies, regions, shells, faces, loops,
coedges, edges, and vertices with orientation and trimming, analytic carriers,
and NURBS. Void regions that own faces transfer as regions. Unreadable
partitions, untransferred faces, and unresolved carriers produce losses, and a
shell that does not state every member is marked. The primary-state selection
carries an assumption loss. The headline is L2: placed analytic and NURBS
carriers transfer, and the decoded document states one root definition over
the bodies its admitted partitions hold.
The codec is read-only. Feature history, display attributes, and assembly placements are pending.

See [`formats/solidedge.md`](formats/solidedge.md) and
[`formats/solidedge-open-items.md`](formats/solidedge-open-items.md).

<!-- generated: dialects solidedge -->

**Ladder: L2.**

| Dialect             | Read     | Write |
| ------------------- | -------- | ----- |
| `solidedge:cfb`     | detected | none  |
| `solidedge:unknown` | refused  | none  |

<!-- /generated: dialects solidedge -->

## IronCAD `.ics`

Detected by compound-file content: the scene root class and the `Brep Data`,
`Shape Data`, and `Document Data` streams. The reader lists streams, inflates
the framed `Brep Data` stream, and walks its record tree. Each Parasolid record
contributes a Parasolid dialect layer with its schema token, and each ACIS
record contributes an ACIS layer from its binary header. The ACIS or
Parasolid record that follows a part's child node decodes into B-rep topology
and geometry in the part frame; feature records are retained. Each part is
placed by the matrix of its `Public Access` part record and carries its
properties and mass density. When the assembly records and the assembly
nodes of the record tree agree in count, each assembly node becomes an
assembly definition, placed by the matrix of its assembly record, that holds
its parts and member assemblies; otherwise every part is placed in the scene.
The scene units come from `Document Data`. Feature history is pending, and
each non-empty scene stream other than `Brep Data`, `Public Access`, and
`Document Data` produces a loss. The headline is L0. The codec is read-only.

See [`formats/ironcad.md`](formats/ironcad.md) and
[`formats/ironcad-open-items.md`](formats/ironcad-open-items.md).

<!-- generated: dialects ironcad -->

**Ladder: L0.**

| Dialect           | Read     | Write |
| ----------------- | -------- | ----- |
| `ironcad:cfb`     | detected | none  |
| `ironcad:unknown` | refused  | none  |

<!-- /generated: dialects ironcad -->

## Onshape bundle

<!-- generated: dialects onshape -->

**Ladder: L4.**

| Dialect            | Read     | Write |
| ------------------ | -------- | ----- |
| `onshape:bundle-1` | detected | none  |
| `onshape:unknown`  | refused  | none  |

<!-- /generated: dialects onshape -->

The decoder reads the Part Studios and the root assembly of an offline
version 1 bundle, with captured Derived studios. It composes final STEP
geometry and maps sketches on default planes, offset planes and model faces,
variables, extrusions (including up to next), revolves, sweeps, fillets,
chamfers, holes, shells and subtractions after a Derived insert. Historical
picks use rollback topology. An assembly maps to product definitions,
occurrences with placements and suppression, grounded joints, and mate joints
with evaluated connector frames. Mate limits and offsets stay in the native
feature responses. Original members remain embedded assets. Typed features
with operation semantics, sketch geometry, ordering and dependencies set L4. A
recorded evaluation backs it. Body and face colours and the full sketch
constraint and feature-family set are not yet established, so L5 and L6 are
not claimed. Synthetic tests pin the reader projection and resource bounds.
