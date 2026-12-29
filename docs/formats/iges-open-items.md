# IGES open items

This document lists the parts of the IGES format that we do not know. The specification `iges.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

Each item has an identifier. Use the identifier in commit messages and in code comments.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

Status requirements for resource-bounded decode, valid semantic output,
complete transfer accounting, semantic writing, target selection, independent
application acceptance, and writer stress are settled in the IGES
specification and support profile. They are not open format items.

# Unrecorded format rules

The items below record decode and write rules that the codec applies and that
neither IGES nor `iges.md` states. They come from a directed sweep of the codec
on 2026-08-08. Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now, with the code that depends on it.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and
  the code. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

Use the identifier in commit messages and in code comments. This document uses
ASD-STE100 Simplified Technical English. Record names, field names, and token
values are technical names. They keep their source spelling.

Many items have one shape: the codec refuses an entity because a value misses a
threshold that the codec selected, or because a field is blank where the codec
requires an explicit value. A refusal is not a safe default. It removes geometry
from a conformant file.



## 1. Physical representation and binary framing

### BIN-01. Binary envelope fixture coverage

**Question.** Which committed fixtures establish the Binary representation envelope?

**Known.** The golden harness pins `FIXTURE_EXTENSION=igs` only (`golden_tests.rs:24`). No committed fixture exercises the Binary Flag, section, control-byte, or null-padding envelope. Binary coverage is unit tests in `binary.rs` only. `format-support.md` calls the Binary representation structurally validated.

**Need.** Binary producer files or generated Binary fixtures must establish the envelope before the validated claim is settled.

## 2. Global metadata

## 3. Directory fields, the reference graph, and the native arenas

### DIR-01. Unreadable Directory interpretation fields

**Question.** What disposition applies when a Directory interpretation field is unreadable?

**Known.** The decoder charges `iges/directory.metadata-unreadable` when line font, level, view, label display, line weight, color, or subscript is unreadable (`directory.rs:273`). Interpretation fields and exact source cards remain available for a specimen.

**Need.** Producer documentation or controlled files must establish whether an unreadable field means a default, a null, or a refusal.

### DIR-4065. Type 314 color definitions with out-of-range fallback color

**Question.** Should a Type 314 Form 0 color definition remain usable when its Directory color field lies outside `0..=8`?

**Known.** IGES 5.3 §4.76 defines Type 314 Form 0 RGB percentages in Parameter Data. `iges.md` retains Type 314 entries with valid RGB percentages, valid optional name (or a delimited `0H` zero-length Hollerith name retained without a name under `iges/parameter.literal-unusable`), valid fallback color in `0..=8`, and valid-but-noncanonical subordinate switch or entity-use flag under `iges/directory.metadata-noncanonical`. `crates/cadmpeg-codec-iges/src/entities/presentation.rs` still refuses a Type 314 entry with `record.unreadable` and `iges/presentation.display-data-not-projected` when its Directory color field lies outside `0..=8` or its status code is undefined.

**Need.** Controlled saves from systems that emit a Type 314 Directory color field outside `0..=8`, compared against how receiving CAD tools resolve the referencing entities' colors.

### DIR-4065A. Noncanonical Line Font, Entity Use Flag, and dependency fields on Type 102 and Type 142

**Question.** When a Type 102 composite curve or a Type 142 curve-on-surface entity carries a zero Line Font, entity-use flag `05` on a Type 102, a non-`05` entity-use flag on a Type 142 parameter curve, or a Type 102 child not marked physically dependent, does that field alter ownership or display meaning?

**Known.** The decoder retains the geometry and charges `iges/directory.metadata-noncanonical` for each of those combinations (blank-padded status numbers, zero Line Font on geometry entities, Type 102 with use flag `05`, Type 142 parameter curve without use flag `05`, and Type 102 children without physical dependence). `iges.md` states the canonical field rules for each version.

**Need.** Exports with each noncanonical field value compared in receiving CAD systems to determine whether the field changes entity visibility, parent ownership, or curve-on-surface status.

### DIR-4065B. Directory line-weight number outside the Global gradation range

**Question.** When a Directory line-weight number is positive and exceeds Global field 16 (maximum number of line-weight gradations), should a receiver clamp it to the maximum gradation, treat it as an absolute width index, or omit line weight?

**Known.** `iges.md` states that a positive Directory line-weight number selects an increment bounded by Global field 16. `crates/cadmpeg-codec-iges/src/entities/presentation.rs:603-612` charges `iges/presentation.display-data-not-projected` when the stored number exceeds Global field 16 and does not project a physical width.

**Need.** A file with a line-weight number exceeding Global field 16 opened in a receiving CAD system, recording the displayed stroke width and whether clamping occurs.

### DIR-4065C. Receiver tolerance for non-orthonormal Type 124 transformations

**Question.** What repair rule applies when a Type 124 linear part fails orthonormality under declared-real interval arithmetic and its canonical frame can move a model point by the Global minimum resolution or more?

**Known.** `iges.md` admits a matrix by its declared-real precision intervals, or when the canonical frame moves no model point by the minimum resolution. A Type 100 arc bounds its own points for the second rule; for every other entity the rule needs a nonzero Global field 20. The rule needs a matrix without a parent. In all other cases every referencing curve (such as Type 100 arcs and Type 104 conics) fails projection with `record.undecoded` and `iges/geometry.not-projected`.

**Need.** Producer files with an unspecified maximum coordinate or a larger deviation, compared against receiving systems to establish whether receivers admit a wider tolerance, re-orthonormalize the basis, or reject referencing entities.

## 4. Geometry carriers and tolerances

### SUP-4065. Unjoined and transformed Type 102 composite curves

**Question.** What join tolerance and transformed-child projection rule apply when a Type 102 composite curve has child endpoints separated past the Global minimum resolution, or carries a Directory transformation when child concatenation fails?

**Known.** `crates/cadmpeg-codec-iges/src/entities/composite.rs` concatenates children only within the Global minimum resolution. Children that join within it once some of them are reversed (in model coordinates, or for parameter-space Type 102 composites on every referencing support surface) state an ordered native composite carrier with those children reversed and charge `iges/curve.composite-child-sense-assumed`; any other failed join retains the children as stated in that carrier and charges `iges/curve.composite-carrier-degraded`. When a Directory transformation is present on the retained ordered native composite, the decoder wraps it in `SolvedCurveGeometry::Transformed(PlacedCurve)` and drops the entity with `record.undecoded` and `iges/geometry.not-projected` only when the placement is invalid or produces non-finite endpoints (or when no ordered native composite carrier can be constructed).

**Need.** Exports of Type 102 composite curves with gaps above Global minimum resolution and with Directory transformations, checked in receiving systems for join tolerance and child-placement behavior.

## 5. Surfaces and topology

### BND-01. Boundary pcurve outside support domain

**Question.** What disposition applies when a boundary parameter curve leaves the finite parameter domain of its support surface by a step that is discernible in model space?

**Known.** `iges.md` admits a NURBS or linear parameter curve whose rational Bézier convex hull stays inside the finite support bounds after midpoint subdivision, or whose source control poles (with high-precision decimal real uncertainty intervals floored at `0.5 × 10^(e - f)` for tokens with at least 7 decimal places past the unit and 5 significant digits, or 4 significant digits at 9 or more decimal places) either meet the support bounds or have any remaining excess move the support by less than the Global minimum resolution. For a larger excess the decoder charges `iges/topology.boundary-pcurve-outside-support-domain`. An authoritative pcurve then fails the boundary, and an alternate pcurve is omitted and the model-space curve is kept.

**Need.** Producer files with such pcurves must establish the correct disposition for each path.

### NUR-01. Non-finite NURBS transform result

**Question.** What disposition applies when a NURBS coordinate or parameter transformation produces a non-finite value?

**Known.** When reversed second-rail knots of a Type 118 ruled surface are non-finite, the decoder gives up the surface with one `record.undecoded` whose message names the non-finite knots. When the placement of a Type 122 directrix or a Type 120 generatrix produces a non-finite pole, or the placement of a Type 120 axis produces a non-finite origin, the decoder gives up the surface in the same way. When the length unit or the placement makes a Type 128 pole non-finite, the decoder gives up that Type 128 surface in the same way.

**Need.** A source file that produces a non-finite knot or pole under transformation must show whether the stored values state a finite surface that a different evaluation order reaches. Such a file lets the decoder keep the surface; otherwise the give-up stays.

### NUR-4065. Type 126 and Type 128 redundant spline claims disagreeing with carrier data

**Question.** When a Type 126 B-spline curve or Type 128 B-spline surface stores `PROP1`–`PROP3` flags or a plane normal that its serialized knots, poles, and weights contradict, which representation governs downstream evaluation and export?

**Known.** `iges.md` admits a Type 126 planarity or closure flag that is correct at the Global minimum resolution or at the declared precision of the stored digits. On any other disagreement the decoder retains the serialized knots, poles, weights, and active bounds, recomputes the property from the carrier, and charges `iges/geometry.spline-claim-recovered`. The remaining disagreements are planar curves that state `PROP1 = 0`, plane normals that are zero or not normal to the curve, and equal weights that state `PROP3 = 0`.

**Need.** Producer documentation or controlled files with conflicting `PROP` flags opened in receiving CAD systems to confirm whether receivers trust the serialized mathematics over the declared flags.

### BND-4065. Curve-on-surface boundary carrier disagreement beyond Global minimum resolution

**Question.** Which carrier governs a boundary segment when its parameter-space image and its model-space curve disagree past the Global minimum resolution and the preference field selects neither of them?

**Known.** `iges.md` gives the rule for a segment whose preference field selects one representation. For `PREF` values `0` and `3`, and for a parameter-preferred Type 141 item with sense `2`, the decoder drops the trimmed face with `record.undecoded` and `iges/geometry.not-projected`.

**Need.** Exports with these preference values where the 3D and 2D boundary curves separate past the Global minimum resolution, checked in receiving systems to establish whether the parameter-space curve, the model-space curve, or a wider tolerance governs trimming.

### BND-4065A. Winding of Type 144 boundaries with open or zero-area images

**Question.** Which side of a Type 144 boundary encloses the trimmed face when the boundary has no closed parameter-space image, no verified closed curved-surface preimage, and no planar model-space image, or encloses zero area at the sampling resolution?

**Known.** `iges.md` describes how the decoder orients closed parameter-space images (including images unwrapped across integer-period jumps along closed support axes), open parameter-space images closing along a verified degenerate pole, planar model-space images, verified curved-surface model-space preimages (including loops visiting a single collapsed pole isocurve on a surface closed on exactly one axis), and turning boundaries on single-periodic analytic, NURBS, and procedural supports. For any remaining open, seam-turning, off-surface, or zero-area boundary, and for a zero-area boundary of a Type 108 face, the decoder keeps the source traversal order and charges `iges/topology.boundary-winding-unresolved`.

**Need.** Controlled Type 144 faces with open, single-turning, or nearly degenerate boundary loops opened in receiving CAD systems to establish how each system selects the active region.

## 6. Product structure, annotation, and presentation

### OCC-01. Product occurrence expansion limits

**Question.** What output and nesting limits bound product occurrence expansion?

**Known.** The decoder stops expansion at a configured output limit and charges `iges/occurrence.expansion-output-truncated`. It stops at a configured nesting-depth limit and charges `iges/occurrence.expansion-depth-truncated`.

**Need.** The largest honest product structure in producer files must establish limits that admit it, or a source rule must bound nesting.

### ATT-01. Unstatable attribute table count

**Question.** What disposition applies when a Type 422 attribute table instance states a count that no row grid supports?

**Known.** The decoder charges `iges/parameter.attribute-table-count-unstatable` once on the instance and skips the attribute rows. `iges.md` states the Type 322 and Type 422 layout.

**Need.** Files with degenerate attribute counts must establish the correct disposition.

### BNA-01. Conflicting body and face names

**Question.** Which name applies when one body owner, one Type 510 face, or one Type 408 instance has conflicting valid Type 406 Form 15 names?

**Known.** The decoder charges `iges/presentation.body-name-ambiguous` and leaves the body unnamed, charges `iges/presentation.face-name-ambiguous` and leaves the face unnamed, and charges `iges/occurrence.name-ambiguous` and leaves the occurrence unnamed. One function (`entities/properties.rs`, `attached_property`) reads the names of all three and of drawings and notes. `iges.md` states that Form 15 attaches one name.

**Need.** A file with conflicting valid names must establish the correct selection rule.

### VSU-01. Drawing unit of an unplaced view

**Question.** Which drawing unit applies to the scale of a Type 410 view that no Type 404 drawing places?

**Known.** IGES 5.3 §4.96 states the view scale as a drawing-unit length over a model-unit length, and takes the drawing unit from the Form 17 property of the drawing that places the view. No section states a drawing unit for a view that no drawing places. The decoder reads the scale with the model unit as its drawing unit and charges `iges/presentation.view-scale-unit-assumed` (`entities/drawing.rs`, `view_scale`).

**Need.** A file with an unplaced view and a known receiving-system reading must establish the drawing unit.

## 7. Write path

### PRO-01. Procedural reduction in the writer

**Question.** Which procedural definitions reduce to solved carriers, and which refuse the write?

**Known.** The semantic writer reduces procedural surface and curve definitions to writable solved carriers and charges `iges/geometry.procedural-reduced` (`writer.rs:1709`).

**Need.** Neutral documents with procedural definitions must establish the reduction boundary.

### EDG-01. Sampled edge agreement and fitting

**Question.** What sample count and residual bound establish recovered edge agreement and B-spline fits?

**Known.** The writer compares recovered coedge curves at five parameters and charges `iges/geometry.edge-pcurve-agreement-sampled` for the sampled comparison (`writer/target.rs:90`). It fits recovered edges as B-splines and charges `iges/geometry.edge-pcurve-sampled-to-bspline` with a sampled residual bound (`writer/target.rs:96`).

**Need.** A tolerance basis must establish the sample count and the residual limit.

### SRC-01. Unavailable preserved source image

**Question.** What disposition applies when the preserved source image for byte-exact replay is unavailable?

**Known.** The writer declines replay and regenerates semantically; the export report's synthesis cause states that the source fidelity holds no IGES source image (`writer/target.rs`). `iges.md` states the replay rule for an intact source baseline.

**Need.** Source-less edit workflows must establish when regeneration is accepted and when it is refused.

### PAS-01. Omitted passthrough records

**Question.** Which native arenas does the semantic writer regenerate, and which does it omit?

**Known.** The semantic writer declares the native arenas it regenerates; the export wrapper charges `export:native.records-omitted` with the record count of every other arena (CADIR §3.2). A record that failed typing is a given-up part: the wrapper does not charge its `unknowns` stub, and the writer declares its cards dropped as cards of no typed entity. The writer declares each native entity record after it emits the file. A surface entity is regenerated when the file holds the neutral surface projected from it; the writer declares it dropped when it withholds that surface, as it withholds an analytic surface (Types 192 to 198) on no face and a support surface with no written owner. A Type 123 direction is regenerated, in its `directions` record and its entity, when a written analytic surface (Types 190 to 198) names it as an axis or reference direction, and dropped otherwise. A curve entity, Type 106 included except Forms 1 to 3, is regenerated when the file holds a neutral curve projected from it. It is dropped when the writer withholds each such curve, as it withholds a support curve with no written owner. A Type 106 form with no neutral curve, such as a witness line, a centerline or a section line, is dropped in its entity and its `copious_data` record. A Type 116 point is regenerated when the file holds its neutral point or a written analytic surface names it as its location, and Type 106 Forms 1 to 3 when the file holds a neutral point of their tuples. Otherwise each is dropped: the location of withheld analytic surfaces, a point whose neutral point the writer withholds, as it withholds a support point with no written owner, and a point with no neutral point. A Type 124 transformation is regenerated when an entity the writer keeps names it, directly or through another kept transformation, and dropped in its entity and its `transformations` record otherwise. A model with no neutral faces gets no trimmed surface, B-rep shell or solid, so the writer declares its native topology entities (Types 141 to 144, 186 and 502 to 514), `manifold_solids` and `boundary_vertex_sewing` dropped. A Directory or Parameter card in `cards` takes the disposition of the entity that holds it, and a card of no typed entity is dropped. The writer writes its own Start text, so the Start section cards are dropped, and it regenerates the Global and Terminate sections. The wrapper lists by id each record it drops from an arena that the writer regenerates.

**Need.** A complete arena inventory must establish the regenerated set and the omitted set.

### SUP-01. Withheld support and free geometry

**Question.** Which support and free geometry does the semantic writer withhold on the topology path?

**Known.** The writer withholds a standalone edge whose curve is support geometry and charges `iges/writer.support-edge-not-represented` (`writer.rs:1148`). It withholds free geometry that cannot be written, and the free vertices that end a withheld duplicate edge, and charges `iges/writer.free-geometry-omitted` (`writer.rs:944,1200,1409,2398`, `writer/degrade.rs:200,263`). It writes every other free point beside the faces as a Type 116. It withholds free edges and curves that duplicate a written carrier and charges `iges/writer.duplicate-carrier-omitted` (`writer.rs:3192,3198`). `iges.md` states the withheld-parent rule.

**Need.** Topology-path writes must establish which support and free geometry is withheld and which is written.

### OUT-01. Body presentation without Directory owner

**Question.** Which body presentation has no Directory representation?

**Known.** The writer charges `iges/writer.body-name-not-represented` when a body name cannot encode as a Type 406 Form 15 name (`writer/dispositions/presentation.rs:101`). It charges `iges/writer.body-color-not-represented` when a free-geometry body has no owning Directory Entry for color (`writer.rs:744`) or when a trimmed-surface face carries its own color instead of the body color (`writer/dispositions/presentation.rs:110`). It charges `iges/writer.body-opacity-not-represented` when Directory color cannot carry opacity (`writer/dispositions/presentation.rs:117`). It charges `iges/writer.body-visibility-not-represented` when a free-geometry body has no single Directory Entry for visibility (`writer.rs:751`).

**Need.** Body presentation variants must establish the encoding for each case or the refusal condition.

### NUR-02. Type 128 closure flags that the boundary controls do not decide

**Question.** What closure flag must the writer state for a Type 128 entity whose boundary curves the decoder's control comparison cannot decide?

**Known.** The writer states `PROP1` and `PROP2` with the decoder rule `surface_boundary_is_closed` (`entities/surfaces.rs`). That rule gives no decision where it cannot form exact homogeneous Bezier controls of both boundary curves over the same spans: for example, where a normalized boundary control has no finite nonzero homogeneous form, where the boundary extraction runs out of evaluation work, or where the stated range or resolution is not usable. The writer then evaluates the two boundary curves at both ends and the midpoint of the other range. It states the surface open if the two points of one sample lie farther apart than the Global minimum resolution, and closed if the points of each sample lie within it (`writer.spline-claim-sampled`). Where no sample parts and a sample has no evaluated finite point, the writer states the periodic flag of that direction (`writer.spline-claim-assumed`). Three meeting samples do not prove that the boundaries coincide (`undecided_closure`, `writer.rs`).

**Need.** An exact comparison that admits these controls, or a decision that the flag of such a surface is informational, must replace the sampled rule.

### ENC-01. Encode golden target coverage

**Question.** What pins writer output for targets other than IGES 5.3?

**Known.** The encode golden decodes each fixture and re-encodes through the semantic writer with an explicit IGES 5.3 target only. Readback tests in `integration_tests/write_targets.rs` cover the declared version and permitted entity forms at all five targets, and check topology and geometry for supported constructions. Targets 4.0, 5.0, 5.1, and 5.2 have no encode golden.

**Need.** Encode goldens for the remaining targets, or a settled statement that the 5.3 golden pins the shared writer path, must establish coverage.

### FLS-01. Flash target plane

**Question.** Which placement of a Type 125 Form 0 target counts as lying in the flash definition plane?

**Known.** IGES 5.3 §4.22 states that the defining entity is a closed area in the definition space of the flash. `iges.md` states the closure test per target type. The decoder does not compare the target's Z values or its Directory transformation with the `ZT=0` plane of the reference point.

**Need.** A statement of the plane test, with the tolerance, must establish whether a closed target outside `ZT=0` charges `iges/presentation.display-data-not-projected`.
