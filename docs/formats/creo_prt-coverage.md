# Creo Parametric `.prt` coverage

This document applies the cumulative support ladder to the Creo PSB reader.
It records implementation coverage and verification gates. Byte semantics
belong in [creo_prt.md](creo_prt.md); unresolved byte meanings belong in
[creo_prt-open-items.md](creo_prt-open-items.md).

## Stored section frames

The section-location reader admits named and nameless compact frames closed
by the four successor fields, including the hidden-entity successor array.
It retains competing records for placement refusal. Placement reconciles the
section frame with complete hidden-plane charts, model-plane equations, and
the datum definition frames that the current decoder supplies. Refusal removes
an earlier reconstructed placement and charges `section.frame-unresolved`.
Synthetic bytes cover both header forms, ND section names, successor bounds,
wide plane identifiers, datum joins, conflicting origins, incomplete frames,
and reflected bases. Dimensions and relations retain their existing readers.

The reader applies the positional copy transform of the enclosing feature, or
the type-20 row of the labelled `trf_arr` array of the definition, to the
section location, and requires the feature placement to confirm the result.
It also reads section locations whose axes are not parallel to a model axis.
Synthetic bytes and records cover a reflected copy, a start offset, a placement
that disagrees, and absent, unreadable, and repeated copy rows.

The reader states a copied feature as a mirror step when its transform relative
to the source that its record names is a pure reflection. The step names the
source and the datum plane. Synthetic bytes and records cover the source and
plane references, a mirrored pattern member, a tilted datum plane, rotations,
translations, and shifted reflections, a source that is listed later, and a
datum plane or faces that disagree. `feature.mirror-copy-assumed` marks each
mirror step, because no read field states that a copy depends on its source, and
`feature.mirror-copy-unread` marks a mirrored copy that keeps its own operation.
`feature.mirror-plane-reference-unread` marks a mirror step whose named plane is
not a datum plane that the step list holds before it.
SP-4500 holds the copies that this rule does not read.

Sweep start-cap frames, owner-less internal sections, and additional
datum-plane productions remain outside this addition. SP-08, SP-09, SP-10, and
SP-23 retain their unresolved owner and placement rules.
The enclosing feature record confirms copied and header-less sections. The
datum-plane work adds charts that this rule can reconcile when their stored
owner joins are available.

## Complete positional plane rows

The reader admits complete ten-slot envelopes and twelve-slot rotations through
one row grammar. It retains canonical envelope references and frame linkage,
uses the frame origin for point boxes, and keeps the row's stated signs.
Synthetic tests cover scalar widths, signed DICT values, constants, bounded
repeats, field boundaries, the positional first-instance wrapper, point-box
boundary types, and refused rows. Hidden and datum plane charts, fully named
plane rows, and incomplete envelope forms remain outside this addition.
SE-09 retains the unresolved envelope and named outline forms.

## Linear extrusion termination

Positional class-916 and class-917 form-1 rows transfer blind, symmetric-total,
and through-all choices. A unique positive owned type-62 model dimension
supplies a numeric depth. Synthetic `AllFeatur` and `BasFullData` tests cover
mode words, duplicate and missing dimensions, unread start modes, conflicting
rows, retained depth after trimming, and through-all projection under unit
conversion. Other start and termination choices remain unread with
`feature.extrude-extent-unresolved`. A unique ordered end-cap envelope can
recover travel when its distance from
a unique parallel section frame equals the stored depth, or half the symmetric
total. Synthetic `VisibGeom` tests cover an absent start face, a wrong distance,
duplicate frames, and duplicate surface ownership. The stored sense requires
a resolved relation to the profile normal; this addition supplies no default sense.

## Envelope

The implemented format band is `#UGC:2` PSB part documents using the legacy
ASCII, ND, or DEPDB section layouts recognized by the container scanner. The
evidenced release bounds for the ND section layout below are Creo 7 through
13. This evidence is one part re-saved in Creo 7 through 13. It establishes
release coverage for that directory layout, not every part made by those
releases. It does not extend the ASCII or DEPDB release bounds.

The full support envelope remains open: required and optional section
combinations and the admitted geometry and feature-family matrix have not
been fixed. Until that matrix is closed and exercised by representative
fixtures, scores above L1 remain blocked.

### Colors and layers

The reader projects referenced `NeuPrtSld` color rows as appearances and
bindings to the part definition by assumption, or to a unique face.
A face of a solid also takes a color that is stored for its outside only.
The part-owner assumption has its own loss note. Readable colors with no
readable owner stay native with a loss note.
Unknown component values remain native and charge a loss. `DispDataColor`
labels use a unique complete-value match with an assumption note.
Synthetic tests cover named and positional rows, scalar-lane restrictions,
replay bounds, split faces, conflicting references, incomplete tables, and
unmatched or ambiguous labels.
The layer tables and saved layer states remain native. Appearance precedence,
surface-side order outside solids, nonempty properties, textures, and ASCII
display-color projection are not read.

### Release checks

All seven saves select `creo:nd`. Each has three `ND:0:<Name>:1` entries for
`Model_L05_PX`, `UnitSystemDef_L03`, and `PDMTrail_L03`, eight `ModelView`
entries, and undecorated material-geometry and feature sections. None has a
header-adjacent ASCII object or a `DEPDB_DATA` section. The first TOC has 32
rows, including `NEXT_TOC_ENTRY`; the continuation has the row count below,
including its unused row. Both use 81-byte rows.

| Creo build | Valid sections | Continuation rows | Change in section names from preceding release | Expanded sections |
| --- | ---: | ---: | --- | ---: |
| `7.0.12.0` | 52 | 22 | Initial directory | 5 |
| `8.0.12.0` | 54 | 24 | Adds `IdsGenAllRepsDb`, `IdsGenSimpRepDb` | 6 |
| `9.0.12.0` | 54 | 24 | None | 6 |
| `10.0.11.0` | 55 | 25 | Adds `SldRegenRevInfo` | 7 |
| `11.0.9.0` | 55 | 25 | None | 7 |
| `12.4.5.0` | 55 | 25 | None | 7 |
| `13.4.2.0` | 55 | 25 | None | 7 |

The producer and banner declarations are tabulated in `creo_prt.md` §1.1.
The header's `VERS 0 0`, `REVS 0,`, and `RELL 0,` declarations do not change
in these saves. Counted model names and object identities remain source data.
The reader reports the first UGC line as `version_line`; the Creo banner and
nested version strings were inspected separately. `MdlStatus` retains older
`Proe_version` strings across the release changes.
Section offsets and payload lengths change. The following stored lengths
include each section's header; they are byte counts.

| Creo release | `VisibGeom` | `AllFeatur` | `MdlStatus` | `FeatDefs` | `DispDataTable` |
| --- | ---: | ---: | ---: | ---: | ---: |
| 7 | 7021 | 10811 | 3279 | 7889 | 1056 |
| 8 | 7021 | 10850 | 3424 | 8080 | 1127 |
| 9 | 7021 | 10778 | 3424 | 8080 | 1127 |
| 10 | 7021 | 10866 | 3447 | 8100 | 1193 |
| 11 | 7053 | 10882 | 3446 | 8137 | 1195 |
| 12 | 7053 | 10906 | 3761 | 8092 | 1228 |
| 13 | 7053 | 10906 | 3761 | 8139 | 1228 |

The release checks below used the reader before the extended order-table fix.
`dump`, `query`, and native `check` complete for every release. `check` has no
findings. Every decode then had 393 coverage counters and 20 loss notes.
These counts are stale: they predate #360 (Creo 11 through 13 order tables),
#415 (compact plane axes and boundary orientation), #416 (operation-state
projection), #418 (type-4 dimension radius), and #425 (circular sweep-table
source circle). `loss.rs` now defines 79 loss codes. The mandated rebuild
with the current reader and the confirmation of four retained order rows in
Creo 11 through 13, with repeated geometry, feature, and loss comparisons,
are still pending. The counts below read as historical until that rebuild confirms them.
The visible namespace contains 19 surface rows and 48 curve-topology rows.
Five surface carriers and 20 curve carriers remain untransferred. Face
admission retains nine faces and rejects ten: five lack a surface carrier and
five lack resolved boundary vertices. The neutral model has one general body,
two open shells, 30 edges, 23 vertices, eight history features, and one sketch.
Seven section segments retain native geometry. One sweep, one recognized
non-sweep operation, one native definition, and one explicitly unresolved
construction remain incomplete.

| Creo release | Generated-entity rows | Stored order-table rows | Affected-geometry replay records |
| --- | ---: | ---: | ---: |
| 7 | 179 | 3 | 1 |
| 8 | 180 | 3 | 1 |
| 9 | 176 | 3 | 0 |
| 10 | 176 | 3 | 0 |
| 11 | 177 | 0 | 0 |
| 12 | 177 | 0 | 0 |
| 13 | 177 | 0 | 0 |

The order-table counts above exclude the first row, which the reader then
dropped. The reader now keeps it.

Creo 11 through 13 add a null `rg_ref_id` field to the first order-table row
and each later row. The reader now accepts that declared form and requires
the null slot on every row. Synthetic tests cover the first row of named and
positional tables, both table forms, incomplete rows, and undeclared or non-null
slots. A rebuilt CLI must confirm four retained order rows in those releases
and repeat geometry, feature, and loss comparisons. The single authorized CLI
build preceded this fix.

`Model_L05_PX`, `UnitSystemDef_L03`, `PDMTrail_L03`, `SolidPersistTable`, and
`SolidPrimdata` expand in every release. `IdsGenSimpRepDb` also expands from
Creo 8, and `SldRegenRevInfo` also expands from Creo 10. These two additions
remain native expanded records. `DispDataTable` remains compressed in every
release: Creo 7 through 11 report invalid or incomplete LZW framing; Creo 12
and 13 report an undefined LZW code. The source bytes remain retained.
`VisibGeom`, `NovisGeom`, and `ActDatums` retain opaque source sections, and
the thumbnail remains a retained auxiliary asset. Display tessellation and
appearance do not transfer.

All six `cadmpeg diff --geometry` comparisons against the Creo 7 decode report
`agree`. The compared body signatures and measured vertex boxes agree; area,
volume, centroid, and the complete body box remain unavailable. Feature
identities, order, dependencies, and definitions agree. Source offsets,
offset-based references, native generated-entry counts, and retained feature
source properties change. Thus the neutral documents are not byte-identical.

The recipe's analytic solid is not verified. `cadmpeg measure` reports
`volume.shell-open` and `boundary.coedge-unresolved`; its measured vertex box
does not agree with the recipe's box. The retained operation set also exceeds
the recipe's single extrusion. Source-to-recipe confirmation and complete
carrier and boundary transfer are required before geometry correctness can
pass. Release agreement and a successful structural check do not satisfy
that gate.

## Cumulative gates

| Level | Required evidence                                                                                                                  | Current result         | Remaining gate                                                                                                                                                                                  |
| ----- | ---------------------------------------------------------------------------------------------------------------------------------- | ---------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| L0    | Signature and part-kind detection; bounded container metadata; preview or tessellation when present                                | Pass in implementation | Representative release-band fixtures                                                                                                                                                            |
| L1    | Section/stream navigation; ND and DEPDB dispatch; bounded Unix-compress expansion; version/layout reporting; named opaque sections | Pass                   | Close the release and layout envelope and verify every admitted section combination                                                                                                             |
| L2    | Placed points; analytic and NURBS curves and surfaces; correct units and parameterization across the envelope                      | Incomplete             | Remaining positional curve and surface bodies, prototype-instance joins, spline joins, type-26 placements, and lane-specific scalar forms                                                       |
| L3    | Connected bodies through vertices with ownership, orientation, trimming, placements, and transforms; unknown carriers permitted    | Incomplete             | Complete face-instance partitioning, rowless face-use binding, loop classification, vertex coordinates, and shell-to-body ownership                                                             |
| L4    | Typed feature operations, sketches, ordering, dependencies, profiles, directions, and extents                                      | Incomplete             | Resolve the remaining operation families and incomplete operands, including chamfer, draft, mirror, boundary, ambiguous surface-merge quilt-to-surface joins, and non-default sweep termination |
| L5    | Every admitted carrier and topology case; typed mainstream bodies throughout; body and face colors                                 | Incomplete             | Close all L2/L3 families, transfer appearance bindings and precedence, then demonstrate zero shape-domain loss across the envelope                                                              |
| L6    | Complete constraints, dimensions, parameters, expressions, feature semantics, configurations, and coherent re-derivation history   | Incomplete             | Complete solver relation/incidence families, dimension-variable joins, expressions, every admitted feature family, configuration driver tables, and history replay coherence                    |

## Implemented design slices

### Carrier and boundary verification

| Family | Admitted gate and semantics | Refusal loss and open items |
| --- | --- | --- |
| Quarter-turn positional cylinders | Shared compact rotation gate, stateful envelope scalars, positive radius, agreeing axial/radial intervals, and following canonical linkage references on closed compact plane frames. Coaxial circle boundaries select bounded intervals from the stored cylinder domain; planar circle pcurves retain the full arc with native endpoint constraints and full source compounds. | Synthetic checks cover carrier admission, conflicting-radius refusal, neutral validation, linkage framing, domain-bound circle intervals, and attributed losses. |
| Nonvisible plane and rotation-frame carriers | Complete held-coordinate `NovisGeom` plane envelopes transfer under their `NovisGeom` surface identity with the neutral positive basis reference direction; torus prototypes and positional torus rows admit the complete right-handed rotation-matrix production, and cone/torus inline compact rotation images admit the complete compact basis with the compact origin. | Synthetic checks cover the `NovisGeom` identity and chart, the rotation-matrix torus row, the compact rotation cone suffix, and the oblique angular plane-envelope close. |
| Bounded cylinder instances | Twelve-slot matrix, coordinate-axis, positive-radius, radial-envelope, and axial-bound gate; complete ten-slot envelopes bound following named cylinder prototypes; complete angular sample fields admit seven-byte `1d` and eight-byte `1e` scalar forms. | Synthetic checks cover both geometry namespaces, sample-field completion, extent/radius conflicts, neutral validation, and attributed refusals. |
| Complete cylinder rows | Positional rows, envelopes that a named prototype follows, and first rows with named `envlp` and `outline` fields are read in one scalar lane; a right-handed orthonormal frame, a positive radius, increasing limits, and an outline equal to the bounding box of the patch admit the cylinder for any axis direction; a one-point outline admits a half turn under the reported `geometry.cylinder-point-outline-assumed` assumption. | Synthetic checks cover an oblique frame, each token group, constant-low-byte forms, references, one-point outlines, reversed limits, a left-handed frame, conflicting outlines, precedence over per-layout frames, both named forms, and both geometry namespaces. |
| Hole owners and generators | Explicit hole owners pair plane/cylinder samples to prove circular edge intervals and complete cap pcurves under bounded-carrier, sample-agreement, endpoint, and strict-ordering predicates. Hole generators pair two partial cylinder domains with matching endpoints, a shared angular boundary, opposing interiors, bounded full-chart travel, and the rotation placement gate. | `geometry.hole-circle-interval-unresolved` (curve and offset); `geometry.hole-generator-unresolved`; remaining small scalar forms in SE-15. |
| Bend compounds and angular wall frames | Positive-lower-bound bend compounds validate stored signed matrices and radii against all XYZ extrema for circular interval selection. Angular-stream wall frames validate row-major columns and complete signed origins; rotation-reproduced plane envelopes take precedence, and conflicting reproductions are refused. | `creo/geometry.plane-angular-frame-unresolved` (source row and payload offset) for incomplete/extended fields or envelope conflict; synthetic tests cover both section namespaces, arbitration outcomes, and trailing-byte refusal. |
| Angular endpoint bodies | Shared reader for native scalar tokens and endpoint tuples (`tiny` and `low-byte` literals, exact field consumption, truncated/trailing-byte refusal). | `creo/geometry.angular-endpoint-literal-unresolved` (curve and payload offset) for unresolved full-width subunit literals; source body remains native. |
| Ruled side faces | Positional and first labelled `ruled_srf` rows read `arc_z` and `line` rails with at least one arc. Lines run over their arc rail's parameter interval. Rail and ruling boundaries require agreement between stored chart paths and solved vertices. The common face and shell gates admit the closed material body. | Synthetic tests cover both rail orders and row forms, reversed lines, shifted parameter bounds, conflicting paths, two-line and truncated-row refusal, and closed-body transfer. `creo/geometry.ruled-arc-end-bound-assumed` reports the half-turn upper-bound assumption. Other rail and chart forms remain in GS-32. |
| Tabulated cylinders with a control-point directrix | Named and positional `tab_cyl` rows with a `local_sys` and a four-point cubic directrix transfer as NURBS extrusions in their stored chart. The two stored corners must bound the surface. | Synthetic tests cover the named, mixed, and positional forms, the optional `color` field, a partial directrix interval, corners and intervals that disagree, frames that are not orthonormal, other curve productions, and truncated rows. `creo/geometry.tabulated-cylinder-row-unverified` reports a complete row that fails the check. Other directrix forms remain in GS-06. |

- Complete binary type-40 interpolation rows transfer bicubic NURBS carriers
  from their six arrays. Named extents and positional extent overrides are
  read in row order. Omitted extents use the preceding complete spline row
  under `creo/geometry.spline-row-extents-assumed`. Mixed
  corners follow the u-major point order. The note is charged once per
  transferred surface. Truncated, inconsistent,
  unordered, and out-of-box grids remain native. The complete grammar owns
  refusals and does not retry them through the prototype replay reader.
- Saved planar sections transfer placed sketch points, lines, arcs, splines,
  dimensions, and typed or identity-preserving native constraints.
- Paired `9e` and `a3` scalars require one distinct section-cache `46` image
  for their six-byte tail; duplicate images are valid and differing payload
  bytes withhold the scalar.
- Legacy ASCII `Sld_VisGeom.active_geom.srf_array` and
  `Sld_NonVisGeom.inactive_geom.srf_array` are namespace-bounded object arrays.
  Complete rows transfer their fixed-prefix surface fields. Complete plane and
  cylinder rows transfer analytic carriers from their matching primitive
  object and twelve-slot row-major `local_sys` frame, including canonical unit
  scaling. A complete legacy ASCII type-40 row transfers the bicubic NURBS
  carrier from its matching `srf_prim_ptr(splsrf)` interpolation arrays. The
  carrier transfer does not imply trim or face admission; the interpolation
  carrier remains excluded from cross-face pcurve endpoint reconciliation until
  the spline trim join is defined. Those uses require the common boundary and
  topology gates. Incomplete, duplicate, conflicting, or non-visible carriers
  remain native. Scoped non-visible topology rows join the visible graph only
  when they close a same-face successor cycle; a missing successor can join
  the unique same-face row whose stored parameter endpoint continues the
  walk. Their curve, edge, and loop identities use the `NovisGeom` namespace.
  A connected admitted-face shell whose faces all lack a visible surface row
  (only active-datum or non-visible carrier faces) is a non-body carrier shell
  and remains native; its retained rows neither open nor extend the closed
  material shell. A component's material body is solid
  when each curve used by its admitted face loops names faces of that component
  on both native half-edge sides, including a side outside every closed loop.
  Body ownership skips active-datum and non-visible-carrier faces without a
  visible row, excluding a carrier face whose admitted loops do not connect it
  to a body-owned face and dropping its exclusive loop curves; packed
  surface-row owner `list_id` values at least `0x4000` keep quilt components
  separate from material bodies. An unused legacy quilt that shares no surface
  row or loop curve with another body transfers as its own sheet body.
- ND single-root files without `n_bodies` or row owner fields use the stored
  `frst_geom_ptr` and counted quilt roster to assume surface owners. Quilt
  lists stay outside the solid. Boundary-`00` rows outside those lists name
  the solid; boundary-`06`, `08`, and `f6` rows remain unowned. A boundary-`01`
  row can join the unique same-feature quilt whose list reaches an unread
  target. Each affected transferred or excluded face receives
  `topology.row-owners-inferred` with its row identifier and offset. Incomplete
  frames, repeated identities, overlapping lists, and incompatible roots
  refuse this path. Body-owned rows can own wires in a component with no
  admitted face; admitted faces retain the strict owner gate.
- Legacy ASCII `Sld_VisGeom.active_geom.crv_array` joins complete curve objects
  to their two face references, two successor references, signed endpoint
  directions, and complete `crv_pnt_arr` sample paths. A path with samples
  between its endpoints supplies the same two-chart evidence for a curve
  carrier as a binary canonical two-chart body. These rows use the
  common guarded half-edge, vertex, and face-loop transfer path; incomplete or
  ambiguous curve objects remain native.
- Legacy ASCII topology admission filters persistence components by admitted
  visible faces. A component with at least one face that passes the visible
  carrier, boundary, edge, and vertex gates receives only those eligible faces
  and their incident edges; non-visible-only components and unresolved face
  references remain native.
- Complete compact plane rotations expand scalar repeats across the nine-slot
  row-major direction matrix and three-slot chart origin. Named prototypes and
  positional plane rows use one expansion gate. The direction columns must be
  a right-handed signed basis, and the twelve finite slots must consume the
  complete bounded body. A frame that fails either rule remains native with one
  `geometry.plane-compact-frame-unresolved` loss at the selected local-system
  row and offset. The search for the local-system compound close records no
  refusal at an `e3` inside a scalar payload. Existing carrier and chart
  witnesses remain active. The fixed-width `ec <tail7>` literal is a complete
  plane-lane scalar image `<tail7> 00`. Plane compact-origin and envelope
  stateful frames also read constant-replacement heads `00..02` with selector
  `0c` for 0.1 and the other stateful plane-lane constants. A topology face
  identifier absent from the surface rows, or whose visible cylinder row has
  unresolved geometry, takes a cylinder carrier from two coaxial equal-radius
  boundary circles and parallel boundary lines when one line pcurve endpoint
  pair fixes the chart. The topology direction flags order that line pair; an
  absent row derives the face orientation from its boundary winding, and an
  existing row keeps its stored orientation. Solved carriers are not replaced.
  `carrier.topology-bound-cylinders` counts those transferred carriers, and
  synthetic tests cover the chart witness, winding sign, direction order, and
  unknown-row replacement. A connected source
  component that uses this frame form transfers its faces only when every
  source face passes admission. Otherwise each projected face stays native with
  `geometry.brep-compact-frame-component-unresolved`.
- Native B-rep admission emits one derived `brep_face_admission_rejections`
  record for every rejected candidate face. The record keeps the stable
  first-failure predicate, face identity, and bounded unresolved half-edge and
  vertex operands. Aggregate loss text remains a bounded summary; the arena is
  the complete per-face diagnostic.
- Two-edge loops transfer when distinct typed non-linear edge carriers have
  complete native pcurve endpoints that close in traversal order. Multiple
  circular loops on one plane additionally require a common center, distinct
  radii, and antipodal endpoints so radius order proves outer versus inner;
  line-only and ambiguous circular loops remain native.
- A two-edge loop along one cylinder ruling and back, between the cylinder and
  one plane row, does not bound a cylinder face that has another loop. Its
  curves stay native with `topology.ruling-slit-native`. Synthetic coverage
  refuses ends on two rulings, coincident ends, a non-plane or second opposite
  row, a contour or stored path that contradicts it, and a face without
  another loop.
- A non-planar face whose loops have simple parameter polygons with
  pairwise disjoint parameter bounds splits into one region per loop.
  Overlapping, nested, or non-simple parameter polygons remain native. When a
  loop has no native pcurve or stored two-chart path, each solved curve carrier
  is sampled at 24 uniform stations (lines use endpoints), mapped onto the
  analytic surface chart within `1e-6` relative residual, and unwrapped across
  a periodic U seam before the same simple-polygon and disjoint-bound rules.
  Synthetic tests cover disconnected cylinder regions across the stored seam.
  An off-surface station leaves the face native.
- Legacy ASCII neutral body transfer requires one admitted component when body
  metadata does not resolve multi-quilt ownership. Ambiguous multi-component
  sets remain native until their body assignment is decoded.
- When a legacy ASCII part has no unique `principal_sys_units` scalar, its
  unique complete `unit_arr` length record supplies the stored-to-millimeter
  scale from `25.4 * factor`. Missing or ambiguous unit records do not select
  a scale.
- Complete legacy ASCII family-table roots transfer to the native
  `configuration_driver_tables` arena. The root, ordered item descriptors,
  uniquely named instance rows, and ordinally aligned typed values are retained
  with source offsets. Neutral configurations and parameter semantics remain
  untransferred.
- Named and positional segment rows retain the construction class from the
  `c0 80` or `c1 00` type wrapper. Plain types retain real class. Construction
  rows join no trim or endpoint profile chain. A copied section with an
  incomplete bucket frame uses closed real-row endpoint chains from its
  complete segment table. Open real lines retain their class without becoming
  profiles. Saved entities without joined segment rows leave class unread.
- Synthesized endpoints incident only to construction rows and neutral entities
  with unread stored class use explicit class assumptions. Applied assumptions
  report `feature.section-construction-inferred` once per definition. Synthetic
  tests cover stored and inferred paths, mixed endpoint classes, unread classes,
  wrapped diagonals in trim tables, circles, and open real axes. SP-4076 retains
  the unresolved authored fields for endpoint classes.
- Section-reference lines transfer as construction-line geometry when both
  stored endpoint references resolve to distinct section coordinates.
- Section lines with a uniquely proven fixed coordinate and unresolved
  along-line coordinates remain unbounded through solver intersections and
  construction-line transfer; no finite endpoint extent is inferred.
- Section-reference lines use their stored selector or a consistent
  perpendicular/parallel incidence component to establish the same unbounded
  fixed-coordinate construction when both referenced endpoint ordinates agree.
- The first `order_table` row joins its pair as each later row does. The first
  row of a positional `segtab`, which the table stores before its class close,
  is a segment as each later row is, and the order row that names it selects its
  positional saved row. When the fields after that first row do not end at the
  class close, the row remains unread and the table is incomplete.
- Omitted `order_table` line geometry is recovered only from one unique missing
  trimmed line, two unmatched saved endpoints, and a stored `verhor` selector
  those endpoints satisfy; absent or conflicting selectors remain unresolved.
- Active solver incidences drive coordinate, orientation, equality, radius,
  and supported dimensional equations; type-five and type-six arc-radius relations seed the
  joined radius component in radius and diameter form. Disabled incidences
  remain retained but do not affect solved geometry.
- Function-two and function-thirteen coordinate-equality equations transfer as
  typed same-coordinate constraints when both point keys resolve to unique
  section loci. Function-thirty-three endpoint-pair equations transfer as
  typed equal-distance constraints under the same unique-locus rule; inactive
  rows remain retained with their source activity. Function-thirty-five
  equations transfer as typed point-on-object constraints when the two
  reference point keys bind to one unique section line and the target key
  resolves to an emitted point locus. Function-three equations transfer as
  typed horizontal- or vertical-distance constraints when their dimension
  ordinal resolves to one emitted parameter, their inline or scalar-equality-
  resolved value agrees with the magnitude of that dimension, and both point
  keys resolve to emitted loci, including unique arc or circle centers.
  Function-forty-three equations transfer as
  typed horizontal- or vertical-distance constraints when their unique dimension
  parameter agrees with the solved one-axis coordinate difference and both point
  keys resolve to emitted loci. Direct function-sixteen angle-difference rows
  transfer as typed solver-scalar relations when both angle operands, the
  type-zero result, and the zero type-five selector satisfy the settled direct
  form; inactive rows retain their source activity. Active function-five direct
  scalar-equality rows transfer as typed solver-scalar equality and join the
  scalar equality graph when their type-five selector has a stored or
  independently reconciled zero value; inactive or conflicting rows remain
  native.
- Function-two type-3/type-0 radius equations transfer as typed radius
  constraints when the radius key binds to a unique emitted arc or circle
  entity, including a complete row in an incomplete segment table, and the
  complete type-3 dimension agrees with the inline or scalar-equality-resolved
  equation scalars; solver activity is retained.
- Function-zero equations transfer as typed polar-distance constraints when
  both point loci and finite radial and angular values reconcile. Zero-length
  rows omit the undefined direction, and a reconciled type-3 radius dimension
  remains attached as the driving distance parameter.
- Function-six equations transfer as typed fixed Euclidean locus-distance
  constraints when their positive scalar agrees with a complete point pair and
  both point loci reconcile. A
  reconciled type-3 radius dimension remains attached as an optional driving
  distance parameter.
- Function-thirty-one equations transfer as typed two-axis point-coordinate
  constraints when both type-6 scalar values and the point locus reconcile.
  Function-forty-two equations transfer as typed same-axis coordinate-mean
  constraints when the scalar value and both point loci reconcile. Inactive
  rows retain their source activity. Zero-valued auxiliary rows in functions
  thirteen, thirty-three, and thirty-five also reconcile through active scalar
  equality components; conflicting or incomplete rows remain native.
- Function-ten seven-slot axis-alignment equations transfer as typed
  same-coordinate constraints when their two reference points have distinct
  selected ordinates and equal opposite ordinates, their target has the
  selected ordinate and a missing opposite ordinate, both type-seven
  auxiliaries resolve to zero, and all point identities and coordinates are
  complete and unambiguous. Other function-ten forms remain native.
- Scalar-equality components compare stored `var_arr` values with finite
  dimension, relation, equation, and coordinate-derived candidates without source
  precedence. A non-finite source or any disagreement blocks every resolved
  scalar in that component; derived candidates cannot fill a conflicting member.
- Full-width section variable lanes without established numeric roles keep
  their exact bytes. The decode emits one
  `creo/section.variable-scalar-opaque` with the lane count.
- Every parsed equation row without a typed transfer is retained as a native
  equation constraint. The native record keeps the function and equation IDs,
  row and table offsets, explicit argument count, ordered argument slots
  including nulls, solver activity, and the source sketch reference; typed
  rows are not duplicated.
- Linear extrusions and rotations transfer when profile, placement, direction,
  and termination have independent byte-backed proofs. Additive linear
  extrusions also accept a closed one-entity circle section, a closed single
  full-turn arc section, and closed profiles containing interpolation-spline
  entities. Circular profiles preserve their complete geometry through area,
  cap p-curves, side p-curves, and edge-parameter derivation. Spline profiles
  preserve their intrinsic NURBS degree, knot vector, control points, weights,
  cap p-curves, edge parameter domains, and ruled side surfaces.
- Full-turn revolutions accept interpolation-spline profile entities and
  preserve their oriented directrix degree, intrinsic knot domain, poles,
  weights, periodic flag, exact angular NURBS surface, constant-parameter
  endpoint p-curves, and face sense.
- Full-turn revolutions reconstruct a missing section axis from their complete
  transferred carrier surfaces, requiring coaxial analytic axes, parallel
  carrier-plane normals, and carrier-sphere centers on the common axis.
- Class-942 `Surface` operations with a unique numbered `Extrude` reference
  transfer as independent sheet linear sweeps; the same class without that
  reference remains distinct from the sheet-sweep family.
- Generated cap-plane tables and complete positional-cylinder carriers provide
  blind extrusion spans to generated feature surfaces and first additive linear
  or one-circle B-reps when the section transform agrees with the carrier
  direction. Complete NURBS-translation and rectilinear-plane carriers provide
  the same span to generated NURBS or plane feature surfaces when their profile
  is supported. Retained
  unknown rows in the same plane, cylinder, or extrusion family do not
  invalidate this proof; every materialized carrier and cap must still agree.
- The four-entry circular sweep table binds its non-surface source circle to
  the owning sketch profile when both cap planes and the cylinder have unique
  same-feature rows. Competing tables and duplicate identities remain native.
- Cap tables with mixed profile entries retain unproved profile and extent joins
  outside the defined circular forms. Independently resolved carriers remain
  available (`SP-44`).
- Unbound `geom_type = 2c` rows with a complete direction prefix and
  lane-specific six-slot straight-directrix frame transfer as unbounded plane
  carriers. Rows owned by a cubic replay remain on the replay-bound path.
- Named `Protrusion`, `Cut`, and `Extrude` operations use the same independent
  generated-cap, positional-cylinder, NURBS-translation, and rectilinear
  carrier proofs as schema-backed linear sweeps. A resolved proof transfers
  its explicit model-space direction and one-sided, symmetric, or two-sided
  blind extent even when the profile remains unresolved.
- Rectilinear generated-plane fallback uses the uniquely owned section's
  `plane_flip`/section-`flip` parity for cap polarity; Boolean operation does not
  select the sweep direction, and missing section or cap evidence remains
  unresolved.
- Material base-body precedence uses unique section-transform and definition
  joins ordered by bounded definition-record offset; current operation-state
  offsets do not order material bodies.
- Named surface rows require byte-backed `orient` and `boundary_type`
  discriminators; absent or undefined values remain opaque.
- Complete positional surface contour chains retain their curve-header
  references, traversal bytes, ordered parameter-space envelope slots, and
  separator references as native records. The chain is not yet used to assign
  outer or inner loop roles or to relax strict face admission.
- Complete `lo_array` frame headers and bounded positional roster rows retain
  their fixed fields and exact bodies as native records. Their joins to faces,
  contours, and curve topology remain unresolved and do not affect neutral
  loop or face admission.
- Eight-slot type-24 terminal frames require mutually exclusive
  single-diameter and square-radial invariants; a collision withholds the
  carrier.
- Positional-cylinder bodies are admitted only when every matching defined
  row grammar agrees on the complete model-space frame; conflicting frame
  candidates remain native.
- Positional cylinder terminal radii require one positive scalar start that
  consumes the body remainder; overlapping starts withhold the carrier.
- Plane placement keeps `ActDatums` datum-geometry and model-surface
  namespaces independent; a complete numeric collision between them withholds
  the section frame.
- Layout dispatch uses the exact `DEPDB_DATA` root record; embedded `ND:` names
  do not override the persistence-layout discriminator, and missing
  discriminators remain unknown.
- A physical `DEPDB_DATA` section with geometry-like labels and no proven
  visible-geometry namespace owner keeps its complete bytes and emits
  `creo/container.physical-geometry-owner-unresolved`.
- Header-adjacent `P_OBJECT` start, end, and product-banner markers classify
  the legacy ASCII persistence family without interpreting its attribute
  payload as ND or DEPDB byte grammar. The decimal persistence schema and the
  `Version`/`Release` product token, including the concatenated `Release` form,
  are preserved as source metadata. Legacy `@Toc` rows enumerate exact
  banner-relative named-section extents; monolithic framing markers are not
  exposed as sections. A body that the file stores as Unix `compress` streams
  expands before these records are read. Attribute declarations, locally resolved depth/value
  rows, and immediate `$` continuations are structurally enumerated. A unique
  legacy type-10 `principal_sys_units` scalar transfers the active length
  system and its canonical millimeter scale. The neutral unit boundary applies
  that scale to model-space feature-motion distances and origins, explicit
  pattern-scale centers, explicit Boolean-operation fuzzy tolerances, and
  emitted procedural construction vectors, origins, and cache tolerances,
  while preserving unit directions, angles, scale factors, parameter
  intervals, and relative tolerances.
  Complete finite type-2 scalars and
  dimensioned run-length arrays transfer as exact typed native records without
  expanding repeated elements. Complete type-1 signed-integer scalars and
  arrays transfer with the same scoped identity and retained run
  representation. Declared type-1 arrays without stored elements remain
  unresolved and are counted as typed-record losses; the decoder does not
  synthesize zero elements. Type-3 nullable byte strings and type-4 byte
  strings transfer as exact scalar records. Type-6 compact-real values and
  type-5, type-7, type-9, and type-11 unsigned-decimal values transfer with the
  same exact scalar and run-length-array representation. Type-0 null, arrow,
  inline, and array nodes transfer with depth-defined parent links and direct
  array-element identities. Incomplete object arrays retain their headers and
  existing elements and produce a typed-record loss. Type-10 null,
  UTF-8, EUC-JP, opaque-byte, and direct-row array values transfer as exact
  native records. Incomplete string arrays retain their headers and present elements.
  EUC-JP values retain their exact bytes beside the decoded text. Values with no
  proved character set retain their exact bytes and report the missing
  character encoding.
- Compressed `THMB_IMG_MAIN` payloads expand to the JPEG marker before preview
  detection and retain the JPEG bytes as a derived native record.
- Primitive triangle strips accept position-only and normal-position arrays in
  either source order when every complete position representation agrees.
  Agreeing normal-position arrays transfer their normals. Conflicting position
  or normal representations withhold the strip and produce a geometry loss.
- Axis-aligned coaxial cone-cylinder intersections transfer the unique circle
  whose axial center coordinate agrees with the repeated `fc 14` held
  world-coordinate token.
- The complete physical `NeuPrtSld` section is retained byte-exact as opaque
  metadata. Its counted neutral attributes can also provide geometric-tolerance
  types, magnitudes, and ordered datum-reference labels through their
  annotation-element owners. The same owner join transfers dimensional
  characteristics, values, and supported tolerance modes. Shared datum
  identities are inferred from equal labels. A uniquely bounded datum-leader
  surface of the prototype or of a later definition row can select a datum face,
  and a leader attached to a dimension uses that dimension's targets. A type-2 tolerance placement with a surface
  attachment selects the unique bounded face of that surface for every
  tolerance segment. An annotation dimension's two attachment links select the
  faces of their surfaces, or for two edges each edge's face that the other
  edge does not bound; a tolerance attached to that dimension uses the same
  faces. Type-4 stacked frames and type-5 dimension leaders use the selected
  annotation's targets with an inference loss. Segment texts transfer zone
  forms, material and state modifiers, projected lengths, profile displacement,
  maximum values, and unit areas. Matching dual-unit brackets ` [<value>]`
  immediately after the primary magnitude are accepted across millimetres and
  inches within half of the displayed decimal unit; mismatches and repeated
  brackets remain unread. Conflicts and unread suffixes retain native
  text and name the affected segment in a loss. Displayed tangent symbols take
  precedence over clear logical fields with `pmi.tangent-plane-display-assumed`. Composite segments retain their
  grouping and separate datum systems; `PTC_GTOL_COMP_SHARE_DTM_REFS` accepts
  `false` and `PTC_GTOL_UNITAREA_DISP_TYPE` accepts `DXD`, while other values
  charge `pmi.modifiers-unresolved`. Frame text placed left, right, or below
  transfers as owner-linked presentation records. Other datum-feature and geometric-target
  associations remain unresolved. Failed compressed
  expansions retain their existing unresolved classification.
- Datum-tag and definition slot joins count intervening and trailing nulls.
  Each tag selects its stored definition slot, including the first tag.
  Additional tag text transfers separately. Unread rows keep the label roster
  incomplete and do not discard later readable labels.
- The counted `Notes.notes` rows supply full multiline note text,
  `0x81` parameter-note runs, geometric-characteristic symbols (`0x845`),
  inline `00 0c 98`/`9a` height scalars after `txt_attrib`, displayed
  dimension slots, and single edge or surface leaders; empty `Sld_Notes`
  sections and `f2`-closed `notes` arrays read cleanly. Attribute-only text
  remains readable with losses for incomplete content and leaders. Prefix and
  displayed-reference text joins charge `pmi.note-text-assumed`. Stored
  `&ad<n>` references join typed dimension slots. Dimension callouts retain
  their displayed dimension semantics. Symbol names transfer with a loss for
  unread definition geometry. Every omitted note target names its owner.
- Count-selected curve frames retain their exact parameter bodies and literal
  topology references. When count evidence is necessary to fix a boundary, the
  generic Native scalar view exposes only literal zero slots as numeric tokens.
  The separate complete two-chart path decodes its scalar slots and can supply
  numeric samples to the ordinary carrier checks. Counted framing alone does
  not establish scalar meanings or geometry.
- Cross-section curve rows keep their complete parameter-body bytes. The
  decode emits one `creo/curve.cross-section-body-opaque` with the row count.
- Holes and rounds transfer typed operation definitions where their affected
  geometry, edge identities, radii, and extents resolve uniquely.
- Stored `SpecTopolRefs.edge_refs` arrays supply input-edge picks when each
  identifier joins exactly one visible or historical topology row with an
  earlier generator. Historical references without portable names remain
  native picks. Missing or ambiguous joins withhold the selection.
- Complete labelled and positional `AllFeatur.contours` arrays supply a
  round or chamfer input selection when stored `edge_refs` is unread. The
  boundary comparison assumes an edge removed from exactly two faces, absent
  from inserted boundaries, with no new edge shared by that pair. It charges
  `creo/feature.blend-edges-inferred` once per selection. Truncated arrays,
  unread count state, and unresolved historical joins withhold the selection
  with `creo/feature.blend-edges-unresolved`. Repeated seam uses count one
  face. Null inserted boundaries preserve the old face incidence.
- Stored input references remain authoritative. A comparison that omits a
  stored reference charges `creo/feature.blend-edges-conflict`. Additional
  boundary edges can be chain members (DE-53). Affected rosters remain native
  data; rounds and chamfers do not select their neighbors.
  Synthetic tests cover closed edges and seams; public-file verification of
  those cases remains open in DE-53.
- Round radius dimensions and equal chamfer distance dimensions supply literal
  constant sizes in millimetres. Quarter and half literals, half low-byte
  replacements, and packed dimension owners are read. Conflicting stored sizes
  stay unread with `creo/feature.blend-size-unresolved`. Equal chamfer setbacks
  retain the dimension-scheme assumption. Two distances, and a distance with an
  angle, transfer as literal two-value sizes. The placed planes beside each
  input edge select the reference face with
  `creo/feature.chamfer-reference-inferred`; otherwise the face stays unread
  with `creo/feature.chamfer-reference-unread` (DE-40).
- A generated round-table entry with no surface row of its own and no
  transferred carrier emits `creo/geometry.round-carrier-owner-unresolved`.
- A round with a complete placed set of generated cylinder carriers transfers
  their common positive radius even when generated cap or support rows are
  also present. A complete direct rolling-radius sample set must agree with the
  complete placed cylinder set; disagreement withholds the constant radius.
- An equal-distance chamfer uses a complete transferred model cone carrier
  when its row-local parameter body is opaque; duplicate parameter records do
  not supply an alternate placement.
- A round whose generated type-26 rows all replay the same uniquely associated
  prototype minor radius transfers that exact value as its constant radius;
  patch placement is independent of the radius proof.
- A legacy ASCII type-913 feature joins its feature-owned type-8,
  dim_type-3 dimension rows to one constant positive radius when all matching
  dim_dat_ptr values are finite and bit-identical. Its unique feature-owned
  curve rows select result edges. Missing or ambiguous joins retain the
  unresolved radius or edge selection.
- Curve-equation assignments retain source order and dependency identity;
  closed numeric and string operator and deterministic function values transfer,
  including exact and regular-expression whole-string matching.
  Local bindings are case-insensitive, scoped external symbols remain whole,
  and the reserved `PI` and dimensioned gravitational `G` constants evaluate.
  Simultaneous `SOLVE`/`FOR` blocks retain ordered equation sides,
  dependencies, block-local auxiliary assignments, and unknowns. Auxiliary
  assignments retain ordinary target, namespace, dependency, and evaluation
  semantics; simultaneous equations do not become sequential assignments.
  Complete dimensionally valid affine systems over previously valued or
  uniquely dimension-constrained numeric unknowns evaluate in canonical
  relation units when they have one finite consistent solution. Fixed Boolean
  annihilators, equal conditional branches,
  signed zero, and identity or zero powers reduce within affine equations even
  when the controlling operand remains unknown. Unknowns may have different
  physical dimensions, and
  known dimensioned coefficients participate in the affine system. Nonlinear,
  dimensionally inconsistent, dependency-unresolved, underdetermined, and
  inconsistent systems retain absent aligned solution values.
  Smooth nonlinear systems require one preceding finite numeric value of the
  resolved dimension for each unknown. That value initializes the accepted
  root; additional diagnostic starts can only reject competing roots.
  Constructs prohibited in datum-curve equations are retained but do not
  evaluate or generate a derived curve. Positive
  `exists()` queries resolve against the complete local assignment namespace
  and decoded `d<external_id>` section-dimension identities. Unambiguous
  decoded dimension values initialize those relation symbols in millimeters or
  degrees; conflicting and unresolved occurrences remain symbolic. Explicit
  length, area, volume, mass, time, force, energy, power, pressure, angle, and
  temperature units convert to canonical relation units and compound exponent
  vectors propagate through dimensionally valid arithmetic. Celsius and
  Fahrenheit apply affine conversion before evaluation. Length and angle
  results transfer as typed neutral values; other dimensions remain evaluated
  native values because the neutral parameter model has no corresponding scalar
  types.
  Conditional selection, range and deadband functions, sign and remainder,
  rounding, tolerance tests, and trigonometric results preserve dimensional
  validity and typed angular results. Integer and real string conversion accepts
  every numeric scalar in canonical relation units while keeping formatting
  controls dimensionless.
  Context-dependent cabling, case-study, graph, trajectory, mass-property, and
  material functions and series/list parameter queries retain their argument
  dependencies without treating the function name as a parameter; their values
  remain symbolic until the referenced namespace is decoded.
  Session-scoped `rel_model_name:<session_id>()` calls likewise remain symbolic
  model-context queries without becoming parameter dependencies.
  Colon-scoped assignment targets retain their complete typed identity and
  source-order value semantics without emitting false local parameters.
  Unscoped dimension, tolerance, and pattern targets retain their typed system
  namespace and source-order value semantics without emitting user parameters.
  Registered function-write targets retain their name, ordered argument
  expressions, and dependencies without emitting parameters.
  Left-hand `value(parameter,row[,column])` statements retain a typed table-cell
  target and its complete dependency order without emitting a false scalar
  parameter.
  Unit declarations on newly created assignment targets define typed parameter
  values and remain separate from parameter identity.
  A unique transferred dimension identity becomes the neutral parameter
  dependency; duplicate identities remain source metadata. Other namespaces
  remain unresolved. Affine
  cylindrical-coordinate programs transfer as helices.
- Feature rows, parent/input tables, affected geometry and edge identifiers,
  recipe effects, saved sections, and operation states retain stable native
  identities when neutral semantics remain incomplete. A class-100 generated
  entity reference adds a history dependency when that entity has exactly one
  other feature-owned class-200 producer.
- Same-ID operation display states retain their exact stored candidates. The
  neutral operation projection retains only fields on which all candidates
  agree and does not select a current candidate without a stored selector.
- `AllFeatur` rows are discovered at section start, after the raw section
  header, or after an `e3` boundary only when a known feature identifier and
  the complete bounded `e3 f6 <compact-class> e1` root prefix are present.
  Row headers are retained without a fixed-value allowlist, and row-shaped
  bytes inside an existing row do not split its owned tables.
- Class-913 and class-914 unanchored replay rows accept explicit affected-array
  pairs only with a bounded compound-close or generated-array separator prefix
  and exact consumption through the repeated-row suffix.
- Named `gsec3d_ptr` fields stay inside the span through their first
  `p_saved_result` close, or the next `gsec3d_ptr`/definition boundary when the
  close is absent; nested `ref_planes` identifiers use their typed field.
- A complete tagged type-26 radius trailer on the first prototype-associated
  row overrides the prototype radii while retaining the prototype local-system
  placement; an overridden zero major radius transfers as a sphere.
- Signed radial-envelope cylinders accept the terminal-zero axial endpoint
  form when its negative signed length, auxiliary bound, radial spans, and
  axial sample satisfy the same carrier invariants as the trailer form.
- Positional `gsec3d_ptr` reference rows retain all six row fields, and the
  geometrically selected orientation plane supplies its own `ref_type`,
  `seg_id`, and `flip_flag`.
- `ActDatums` positional datum promotion is limited to counted `srf_array`
  rows with compact-width identifiers, `geom_type = 22`, `boundary_type = 01`,
  and `next_geom_ptr = 0`; each row body is bounded at the next validated row
  or its containing frame boundary. Named and positional envelopes and complete
  stored frames use the surface scalar stream. The stored normal and outline
  must define the same plane. The carrier retains the stored parameter frame.
- `NovisGeom` planes with complete counted rows retain their stored frame when
  its parameter rectangle reproduces the outline box, including tilted planes.
  A one-point outline must lie in the frame plane. Both the null-contour suffix
  and the compound frame close are read. The shared surface scalar reader reads
  constant selectors, low-byte replacements, and the four-byte `eb` image.
  Each materialized plane row in an incomplete counted array reports
  `geometry.construction-plane-unread`; incomplete frames and conflicting
  outlines also report this code. When a complete stored row is not admitted,
  the existing held-coordinate outline reading is retained as an assumption
  with `geometry.construction-plane-envelope-assumed`. A complete stored row
  takes precedence. A point outline supplies no assumed plane. Construction
  planes do not supply solid faces. An `ActDatums` boundary plane of the material
  surface chain supplies one. Datum placement instructions, axes, points,
  and curves are outside this extension.
- Unique feature-owned materialized table surfaces emit feature-result topology
  face identities, including class-203 caps and class-210 transition results.
  Hole placement, thicken inputs, and knit inputs use generated face references
  only when those identities and their producer dependencies are declared;
  ambiguous, rowless, or foreign-owned surfaces remain native selections.
- Keyed `FeatDefs` class-911 entries place current holes from their frame and
  instructions 5104, 5528 and 5538. All instructions must match the declared
  count; duplicate keys leave the array unread. Stored placement fills a missing
  position or replaces a coaxial geometric placement and its assumed sense.
  A conflicting axis retains the geometric placement and records
  `feature.hole-placement-conflict`. When a generated directed bore has another
  start, its entry face is left out and its depth is measured from the stored
  start to the far end of the bore. An operand that is left out records
  `feature.hole-start-operands-unread`.
  Stored sense carries no direction assumption. Without an agreeing stored
  placement, the compact-cylinder sense retains `feature.hole-direction-assumed`.
  Holes without current visible geometry or an admitted model feature state
  keep the existing behavior. Geometry carriers and converted bodies are unchanged.
  Evidence: `corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5`, hole
  keys 333, 406, 407, 408, 2078 and 2108. The first four start at their frame
  origins along −z. The last two use profile length 45 and diameter 20 to
  move from the wall origin to starts (−30, −125, −25) and (30, −125, −25)
  along +y. These values come from a byte-level script, independently of the decoder.
- Class-911 hole cap planes retain their stored surface-row order. Before keyed-placement reconciliation, the first
  complete outline-backed plane is the placement face, and the second defines
  the signed blind direction and depth.
- Compact class-911 simple holes select the materialized cylinder in exact
  four-entry tables and in extended tables that retain non-materialized
  regeneration rows. The adjacent class-204 and class-203 topology pair is
  rowless or has exactly one owned plane; either member can own that plane. The
  positional cylinder frame supplies the simple-hole position, direction,
  blind extent, and diameter. This structure does not identify a placement
  face.
- Class-911 table-class-29 simple-drilled recipes transfer complete
  bore-radius, drill-point-angle, and blind-depth tuples. Paired cylinder
  type-24 terminal envelopes select among distinct document-level tuples by
  matching the bore diameter and depth to common, adjacent-union, or one-sided
  non-shared-bound spans on distinct axes. An optional rowless source-zero
  bottom precedes the four recipe groups, and exact `f7 17` compound-close
  trailers terminate the corner frame. Complementary half-cylinder envelopes
  with one common radial diameter, one adjacent-union radial diameter, and one
  common blind-depth span supply the hole position and signed direction. A
  one-sided pair with one common radial diameter and one common blind-depth
  span supplies the other radial coordinate when the patches share exactly one
  normalized bound and their two non-shared bounds differ by the bore diameter.
  A seven-token
  compound-close cone pair supplies a fully clipped radial coordinate only when
  each terminal triple exactly cross-binds the corresponding cylinder corner.
  Complete dimension-matched positional cylinder frames on the paired rows
  supply an unoriented hole axis when all available frames are coaxial.
- Class-911 counterbore recipes bind complete four- or five-row depth,
  bore-radius, and counterbore-radius tuples when the two source cylinder pairs
  uniquely match the two diameters on two axes and the counterbore depth on the
  remaining axis. One complete source pair can bind the tuple when it matches
  exactly one bore or stepped-counterbore role. Four-row tables admit both the
  retained-ID and shifted-ID layouts; the fifth row is the drill-point angle.
  Nonmatching document-level replays and class-29 tables without materialized
  source cylinders do not participate. Coaxial radial centers and adjacent
  counterbore and bore intervals supply the entry position, direction, and full
  blind extent without assigning a placement face. A complete frame on the
  recipe's axis-normal step plane supplies an unoriented hole axis without
  assigning the entry position or drilling direction.
- Complete paired terminal corner envelopes construct both source-cylinder
  pairs when no source carrier is already admitted. The unique bore and
  counterbore assignment supplies their exact radii, common entry origin,
  directed axis, and canonical radial reference direction. Incomplete,
  conflicting, or ambiguous observations remain native.
- A class-911 positional cylinder frame is admitted against a complete
  counterbore tuple only when its radius is the declared bore or counterbore
  radius. A mismatching frame remains native; an unavailable or ambiguous tuple
  does not gate the frame.
- Complete selector-corner interval cylinders transfer their source-bound axis
  line, radius, and extent independently of the owning feature's generated
  round replay. Split selectors and one reconstructed transverse placeholder
  span use the same admission rule. Ambiguous axis, sign, selector, or radius
  evidence remains native.
- Fill boundaries use the unique feature-bound section transform when present
  and otherwise the unique feature-owned section definition. The sketch
  identity remains available when its placement or profile geometry is
  unresolved; ambiguous joins remain unresolved.
- Positional `ActDatums` outlines require exactly one held coordinate. Outlines
  with zero or multiple held coordinate pairs remain unresolved instead of
  selecting an arbitrary plane normal.
- Bounded positional `A 18 e6 B 18 C 18` plane images transfer their signed
  X parameter and Y normal directions. The four eight-byte X-axis images
  retain both signed in-plane support directions. Both families require
  three following origin coordinates. Incomplete frames and frames with
  trailing bytes remain unresolved.
- Compact X-normal and Z-normal plane images retain their stored parameter
  and normal signs. Native loop transfer reverses successor order and both
  coedge senses to produce neutral boundary traversal.
- Named and positional `ActDatums` outlines decode their shared bounded
  model-coordinate forms, including `73`, `9f`, `a5`, and `bb`, into complete
  corner coordinates. Both forms retain `45` and `5c` tokens as bounded slots
  with unresolved numeric values.
- Unique feature-owned `crv_array` topology rows now emit feature-result edge
  identities. Fillet and chamfer affected-edge selections use generated edge
  references only when the topology row is unique and its producer result
  declares the matching local edge identity. The coverage map counts both
  result-topology states and their declared result edges.
- Feature-local pre-rollback, post-rollback, and post-regeneration outlines
  retain each of their six exact scalar bodies independently of numeric decode.
- Bare `Body`, `Körper`, and `Surface` operation states without a recipe,
  schema row, or operation-selecting reference name transfer as solid-body and surface-body
  model-tree nodes. Recipe-, schema-, and reference-backed records retain their
  modeling-operation precedence.
- Every decoded section-dimension row transfers as a definition-scoped design
  parameter; table completeness gates ordinal relation joins, not row
  preservation. Each row retains the exact bounded scalar bodies for its primary
  and auxiliary values. Decoded dimensions whose primary scalar semantics remain
  unresolved retain the source-native value token and raise a decode loss note.
- Section-segment coverage counts decoded rows, rows with resolved neutral
  geometry, decoded rows retaining source-native geometry, and declared rows
  that did not decode. Each nonzero unresolved or missing count raises a decode
  loss note. A uniquely joined evaluated saved entity resolves its corresponding
  generic bounded-curve or saved-conic segment row as well as the emitted sketch
  entity.
- Section-coordinate solving accepts a complete variable table or no variable
  table. An incomplete variable table contributes no coordinate equations;
  missing declared rows are counted and raise a decode loss note. Complete
  variable rows retain the exact encoded value and pre-solve guess bodies
  independently of scalar interpretation. Complete endpoints from
  uniquely joined saved lines and arcs, and the center of a joined saved arc or
  circle, seed the corresponding segment-point equations even when no variable
  table is present or the segment table is incomplete. A joined saved circle
  also seeds its radius-reference component. Disagreement with stored or
  constraint-derived coordinates or radii withholds the inconsistent derivation.
- Trim-vertex intersections and saved-section generated-entity replay accept a
  uniquely identified ordinary segment row from an incomplete segment table.
  Profile chains, model-space placement, and whole-table topology continue to
  require the complete-table proof.
- Section arcs with `arcorient=0` run counterclockwise from their first point
  to their second. Solved segments, saved entities, trimmed carriers, midpoint
  constraints, endpoint references, and profile uses share that order. Other
  orientation values remain undrawn. Saved-arc `t0` and `t1` read angular
  literals, replaced-byte forms, and positive scalar forms. A parameter that
  disagrees with its endpoint angle leaves the saved arc native and reports
  `geometry.section-segment-unresolved`. Synthetic cases cover a closed rounded
  corner with a quarter turn, agreeing and conflicting saved angles, incomplete
  angular tokens, and an undrawn orientation-one arc.
- A unique ordinary arc row with complete center and endpoint coordinates adds
  its consistent radius to radius solving despite an incomplete segment table;
  active complete equal-radius incidences use that row's radius reference.
- A unique ordinary point row supplies its sense-zero or sense-four solver point
  identity from an incomplete segment table; duplicate ordinary or cross-family
  identifiers remain unresolved.
- Positional `entity(line)` rows require exactly one six-scalar endpoint suffix
  start that consumes the complete row body; competing starts withhold the
  line.
- `line3d` and `arc_z` rows use their next validated row or list-block end as
  the complete body bound; no fixed byte window truncates candidate geometry.
- `MdlRefInfo` reference lists name the step of every feature that they list. A
  step keeps the name of its operation state when it has one, and stays unnamed
  when the reference names of its feature disagree, with
  `creo/feature.reference-names-differ`. A list that breaks off before its stored
  count emits `creo/reference.list-incomplete`. A section step without a feature
  identifier stays unnamed.
- A class-`916` or class-`917` feature of form `4` transfers as a sweep of its
  section along the sketch curves that its reference list names. The role of the
  curves, the constant section, and the solid result are assumptions with their
  own loss codes. The orientation of the section along the path is unread.
- Positional `MdlRefInfo` conics require exactly one complete twelve-slot
  local-system prefix immediately before the trailing compound record;
  incomplete or competing frame boundaries remain unresolved.
- A positional `MdlRefInfo` ellipse with an unresolved flip prefix keeps its
  complete source section opaque and emits
  `creo/reference.conic-prefix-unresolved`.
- Any other `MdlRefInfo` line, arc or conic row whose fields state no curve,
  including a line with equal end points, keeps its source section opaque and
  emits `creo/reference.row-unread`. A conic row that reads and gives no ellipse
  emits `creo/reference.conic-without-curve`.
- Type-zero and type-three coincidence incidences add point-coordinate
  equalities when their selected point or endpoint-bearing section entities are
  unique, including endpoints from unique ordinary line or arc rows in an
  incomplete segment table. This includes type-12 bounded-curve and type-25
  reference-line endpoints and the two-sense-zero-point form of type three;
  contradictory components retain stored non-conflicting coordinates.
- Same-coordinate incidences and type-35 line or arc midpoint equations use
  selected endpoint or center point identities from unique ordinary line or arc
  rows in an incomplete segment table. Duplicate ordinary or cross-family
  identifiers withhold the affected affine source.
- Active point-symmetry equations use selected endpoint or center point
  identities from unique ordinary line or arc rows in an incomplete segment
  table; duplicate ordinary or cross-family identifiers withhold the equation.
- Active axis-symmetry equations use selected endpoint or center point
  identities from unique ordinary line or arc rows in an incomplete segment
  table when the fixed axis has an independent stored-selector, saved, or
  complete proof.
- Type-three and type-nine point-on-line equations accept a unique ordinary
  line row from an incomplete segment table when its stored `verhor` selector
  or an independent active unary or line-incidence proof supplies the held
  coordinate; selected unique ordinary endpoint rows are also admitted.
  Duplicate or unresolved-orientation rows remain unresolved.
- Type-zero relations supply section coordinates along the axis that their `b`
  vector states, with their stored sign. A relation of an inactive incidence
  completes only an open coordinate and charges
  `section.inactive-relation-assumed`.
- Reference rows of positional placements supply the held coordinate of the
  line that they join, and a zero direction component supplies the held axis.
  Contradicted line evidence charges `section.line-evidence-contradiction`.
- Type-zero dimension constraints select their measured coordinate from a
  unique spanning line, or from one equal endpoint coordinate on uniquely
  incident section entities when no segment spans the pair. Standalone type-1
  point rows supply whole-point loci for this proof. Type-12 bounded curves,
  type-25 reference lines, and validated type-47 centered lines supply their
  ordered endpoint loci as well. Stored and uniquely joined saved endpoint
  coordinates both participate in that axis proof. A pair of separate incident
  lines does not select an axis. The selected equation can derive a missing
  ordinate; ambiguous endpoint or orientation evidence does not derive one.
- Schema-defined zero-valued relation rows with complete relation, incidence,
  and dimension joins emit typed horizontal or vertical constraints from a
  unique ordinary line row even when the segment table is incomplete.
- Constraint coverage separates typed and native `skamp_ptr` incidences and
  `relat_ptr` relations by discriminator, including the active native subset.
  It also counts decoded and missing declared relation, incidence, and
  relation-incidence join rows. A zero relation allocation count is counted
  separately. Diagnostics report every nonzero row shortfall, malformed
  relation allocation, and active native discriminator.
- Positional solver-incidence rows retain their nested items when an auxiliary
  frame occurs between solver status and the item array. Matching item-table
  and item-row classes delimit the auxiliary body and prevent an embedded
  counted value from becoming the item array.
- Named solver-incidence prototypes accept both the inner item-trailer form
  and the one-item form closed directly by the outer table trailer. The
  declared count and every complete instantiated row remain available in both
  forms.
- Every decoded non-null `segtab.verhor` field transfers as a distinct source
  constraint. Values zero and one on a line use the defined neutral vertical
  and horizontal forms; other segment families and selector values retain the
  exact scalar and segment identity in a native constraint.
- Every decoded non-null primary and secondary `segtab` radius field transfers
  as a distinct source constraint with its segment identity, field role, and
  dimension ordinal. A uniquely identified type-10 circle whose primary field
  resolves to a type-three or type-four dimension uses the neutral radius or
  diameter form; all other bindings remain native.
- Type-five arc-radius and type-fourteen circular-size relations accept every
  linear dimension type. Type four propagates its stored radius and uses twice
  that value for the neutral diameter parameter; the other linear types propagate
  a radius. Angular and schema-defined dimensions remain native.
- Type-four dimension parameters and literal expressions use twice the stored
  radius. Native dimension values and encoded value bodies remain unchanged. A
  non-finite doubled value retains an unresolved neutral parameter and reports
  `creo/section.diameter-value-unresolved`. Active neutral diameter constraints
  with resolved circular geometry and length parameters are checked against twice
  the radius by `cadmpeg-ir` sketch geometric-consistency validation.
- A complete endpoint-selection or type-35 incidence whose non-target operand
  resolves to a point locus establishes its sense-zero operand's line role
  independently of solver activity. A unique unary type-one or type-two
  incidence can therefore transfer as a neutral horizontal or vertical
  constraint on that native line without activating the corroborating equation.
  The type-35 incidence itself transfers as a neutral midpoint constraint when
  that native line or arc and point locus are both emitted. Resolved line and
  centered-line targets add affine midpoint equations; resolved arc targets add
  their oriented analytic midpoint after the center and endpoints are known.
  A sense-zero circular operand supplies its center as the midpoint locus; an
  unresolved centered type-47 line supplies its stored sense-four center
  without becoming a bounded midpoint target or acquiring line coordinates.
- A type-four incidence with one sense-zero line or arc and one
  endpoint-selected operand transfers as an explicit tangent-loci constraint
  when the selected section-point identifier matches exactly one endpoint of
  the sense-zero entity. This structural join is independent of solver
  activity and does not require evaluated tangent vectors.
- A two-item type-five incidence transfers as entity-level perpendicularity
  when both sense-zero operands have uniquely established curve families.
  A unique two-line type-five, type-seven, or type-eight incidence retains the
  native line family even when disabled. Line-only coordinate-orientation
  propagation remains restricted to two uniquely established lines and active
  incidences.
- A type-37 incidence transfers as a projected-copy relation when its two
  sense-zero operands are consecutive reference/result identities and the
  result has a unique row in the trimmed profile.
- A sense-two or sense-three incidence item establishes a solver-only entity's
  endpoint-bearing curve family independently of solver activity. A sense-four
  incidence item establishes its circular family independently of solver
  activity. A sense-zero type-35 target with a point-locus operand establishes
  the native line-or-arc family, which line evidence narrows to line and
  circular evidence narrows to arc. A sense-zero entity paired with a proven
  endpoint or center locus in a type-zero coincidence retains the point family
  independently of solver activity. A disabled type-three incidence can
  therefore transfer its selected center onto a sense-zero curve. A disabled
  type-three incidence between two emitted sense-zero point entities transfers
  as coincident loci.
- Unary type-ten and type-eleven incidences on a uniquely established arc
  transfer as neutral 90-degree and 180-degree fixed arc-angle constraints.
  Solver activity controls constraint activity, not the stored arc role or
  fixed angle.
- Unary type-twelve and type-thirteen incidences on a uniquely established arc
  transfer as horizontal and vertical alignment of the arc endpoint loci.
  Active forms also add the corresponding endpoint-coordinate equality to the
  affine solver; inactive forms retain the neutral constraint without adding
  an equation. Solver activity controls constraint activity, not the stored
  arc role or endpoint selection.
- A unary type-thirty-three incidence transfers as a fixed-entity constraint
  when its flags are `34`, its sole operand has sense `10`, and that operand is
  a unique bounded curve. Other type-thirty-three shapes remain native.
- Two-locus type-fifteen incidences transfer the same flag-selected
  same-coordinate constraint as type seventeen. Disabled forms retain
  endpoint-selected loci on emitted solver-only carriers without requiring a
  solved section-point identity. Unsupported flags remain native.
- Neutral incidence definitions are emitted only when every selected locus is
  compatible with its emitted entity family, regardless of solver activity;
  incompatible active and inactive candidates remain native constraints.
- A native `relat_ptr` constraint retains each decoded non-null `a`, `b`, and
  `c` operand at its fixed vector slot. Null slots remain absent rather than
  becoming zero-valued object references. Native `relat_ptr` and `skamp_ptr`
  constraints retain the complete stored `used` and solver-status values,
  respectively. Native `relat_ptr` constraints retain the stored sign and
  dimension selector as scalar properties distinct from object-reference
  operands. Native `skamp_ptr` constraints also retain the complete stored flags
  separately from solver status. Each ordered incidence item retains its owning
  sketch namespace and `items.entity_id` field with its entity identifier; the
  item sense is its numeric native role. An incomplete or duplicate incidence
  identity remains an exact scalar property. The known status low bit is
  projected as constraint activity. A native `relat_ptr` constraint retains its
  `triples_ptr.skamp_id` incidence link when the relation, join, and incidence
  identities are complete and unique. The same unique join retains its
  non-null equation identity without assigning semantics to that namespace. An
  equation-bearing join whose incidence identity and equation-bearing rows are
  complete and unique also retains the equation identity on a native
  `skamp_ptr` constraint, including when the join has no relation identifier. An
  incomplete or duplicate relation identity remains a scalar property and does
  not become an ambiguous relation-record operand.

## Evidence required to raise the score

1. Declare a finite release/layout/feature matrix for the primary envelope.
2. Manifest representative fixtures for every admitted matrix cell, including
   negative and ambiguity cases.
3. Record per-fixture geometry, topology, design, and configuration loss
   expectations and require no blocking loss through the scored level.
   The decode report's coverage map records unique, transferred, and
   untransferred visible surface- and curve-row counts. Surface counts are
   partitioned by family; curve counts are partitioned by raw type byte because
   the curve namespace does not independently define geometric families.
   Every unique row without a transferred carrier retains an explicit unknown
   carrier linked to its containing native geometry record. The map counts
   these retained unknown carriers separately, including the same surface-family
   and curve-type partitions; they remain untransferred for shape-domain
   coverage.
   Duplicate native identifiers are counted separately as ambiguous rows.
   Nonzero untransferred and ambiguous row counts each raise a decode loss note.
   The coverage map separately counts decoded, transferred, typed, and native
   `relat_ptr` and `skamp_ptr` constraints, with active typed and native
   partitions. It counts decoded `triples_ptr` joins and missing declared rows
   in all three constraint tables. Relation tables with the invalid zero
   allocation count are counted separately. Every missing row, malformed
   relation allocation, and active native constraint raises a decode loss
   note.
   It also counts all transferred history features, partitions their
   definitions into typed and native forms, and separately counts typed
   definitions whose model-space construction is explicitly unresolved. Every
   native definition raises a decode loss note. Geometry rows whose nonzero
   generator identity has no operation, feature row, or datum definition
   transfer as stored-geometry features and are counted separately. The
   unresolved typed count is
   partitioned into datum-plane, datum-coordinate-system, boundary-surface, and
   draft families. Every explicit unresolved definition raises a decode loss
   note. Extrusions are counted separately, with
   unresolved and native profiles, incomplete start-face operands, incomplete
   termination operands, and unresolved Boolean operation partitions.
   Revolutions are counted separately, with missing or unresolved profiles,
   native profiles, missing axes, missing or incomplete angular extents, and
   unresolved Boolean operation partitions. A sweep with any required operand
   in one of these partitions raises a decode loss note. Recognized holes,
   fillets, chamfers, and drafts are counted separately. Hole coverage
   partitions missing location, unresolved and native profiles, unresolved and
   native placement faces, direction, kind, diameter, and incomplete
   termination operands. Fillet and chamfer coverage partitions unresolved and
   native edge selections from unresolved radius or dimensional specifications.
   Unresolved fillet radii are further partitioned by whether the feature owns
   any generated surface row, separating absent radius carriers from generated
   carriers whose radius proof is incomplete.
   Draft coverage
   partitions unresolved and native face selections and neutral planes, pull
   direction, angle, outward sense, and wholly unresolved definitions. A
   recognized feature with any required operand in one of these partitions
   raises a decode loss note. Filled-surface coverage partitions unresolved
   boundaries, support faces, continuity, and merge controls. Knit-surface
   coverage partitions unresolved faces, entity merging, and solid creation.
   Thicken coverage partitions unresolved faces, thickness, and side. Any
   incomplete surface construction raises a decode loss note. Section-shape
   coverage counts operations and operations with unresolved input shape sets.
   Pattern coverage partitions unresolved seed selections and transform
   operands. Affine cylindrical curve-equation programs with complete local
   frames transfer neutral helix axes and exact procedural helix carriers;
   programs without a complete frame retain native-axis semantics. Each
   incomplete construction raises a decode loss note.
4. Validate semantic fingerprints for units, placements, carrier parameters,
   connected topology, feature order, dependencies, sketches, constraints,
   dimensions, expressions, and configuration state. The coverage map counts
   decoded section-segment rows, resolved and unresolved segment geometry, and
   missing declared segment rows separately. The decoded row total includes
   ordinary and every typed special segment family and equals the sum of
   resolved and unresolved geometry. It also counts decoded and missing
   solver-variable rows separately. It counts
   decoded and transferred section dimensions separately and counts dimensions
   whose scalar values resolve or remain unresolved.
   The map likewise counts decoded, transferred, and evaluated active
   curve-equation assignments separately, counts typed table-cell targets, and
   partitions assignments by active, inactive, and unresolved-conditional
   state. Complete simultaneous-solve blocks, equations, auxiliary assignments,
   and unknowns are counted separately, as are records with malformed or
   incomplete solve control. Prohibited active records and their distinct
   prohibited construct kinds are counted separately. Every nonzero prohibited
   or solve-control count raises a decode loss note. Container and census
   facts about the file — version line, layout, section table, namespace array
   sizes, principal unit, family-table pointer, and configuration state — remain
   in the source metadata attribute map. Binary driver-table references and
   complete legacy family-table roots are counted separately. Legacy item and
   instance row counts are reported separately from neutral configuration
   transfer, and every unresolved binary reference raises a decode loss note.
5. Run malformed-input and fuzz gates for every admitted parser family.

The current public score remains L1. Capabilities above L1 are extras
until every cumulative gate through their level passes for a closed envelope.

- Class-932 positional cylinders with a complete cap-envelope body retain the
  entire body as opaque Native data. Generic scalar and terminal-support frame
  interpretations are withheld before Native and neutral construction. The
  gate requires unique row ownership, a resolved feature class, and complete
  body consumption; a short prefix alone does not select it. This does not
  promote an axis, radius, chart direction, or face binding. Every curve whose
  topology row references a withheld visible chart is excluded from pcurve
  carrier and endpoint promotion, including its other chart. An ordinary
  missing chart remains a separate case. Independent carrier recovery and
  finite endpoint authority remain separate open questions in GS-17.

Same-ID operation candidates project only when the family, recipe, root schema
class, and parent identifier agree. Disagreement retains the native candidates
and reports `creo/feature.state-selection-unresolved`. Coverage and source
metadata record `unresolved_feature_state_selection_count`. A consensus does
not mark a repeated native candidate as current.

## Plane origin admission

Positional Y-rotation plane frames retain the full signed middle row and use
matrix columns for the parameter direction and normal. One shared gate checks
unit length, orthogonality, handedness, and finite origins before transfer.
Their origins use the signed first-coordinate lane at all three positions. Compact plane origin repeats
carry the preceding scalar from the direction production and through later
origin literals. Complete control-only rotations share the compact frame gate with named
analytic prototypes. Explicit curve-equation and feature-definition frames
retain their owned support-slot languages.
The complete scalar-frame function supplies both boundary validation and slot
decoding. Synthetic tests cover matrix columns, handedness refusal, signed
origins, repeats of zero and nonzero values, scalar-owned delimiter bytes,
trailing-byte refusal, and neutral validation. A bounded local system without
a complete scalar frame remains native and emits
`creo/geometry.plane-local-system-unresolved`; the synthetic refusal test also
asserts the untransferred-surface loss.

Direct positional eight-slot pcurve bodies use one bounded stateful scalar
parser for token values and endpoint tuples. Repeats carry across chart-coordinate
boundaries. Invalid repeats and unconsumed bytes remain native; newly refused
claimed eight-slot bodies emit `creo/geometry.pcurve-scalar-frame-unresolved`.
Held-scalar bodies keep their separate token-boundary production.

Standard positional plane envelopes outside the four-initial-`0f` compatibility
production use signed literals and bounded repeats through the same complete scalar-table function used for
boundary admission. The corner values and held-coordinate plane therefore use
the same scalar interpretation. Leading-compact and structural-prefix terminal scalar frames retain
their row-lane production. A bounded envelope without a complete scalar table
emits `creo/geometry.plane-envelope-unresolved`. Synthetic tests cover nonzero
repeats, signed units, bounds, and attributed refusal. An oblique standard
envelope close is admitted when the following angular local system rotation
reproduces the stored envelope extrema; a synthetic fixture covers that close
proof.

Complete signed axis-permutation plane matrices also use the shared unit, orthogonality, and
handedness gate. Matrix columns define the chart, including signed axis
permutations. Axis-aligned matrices retain envelope reconciliation. Compact
analytic-prototype frames use the same complete plane-frame gate; named
prototype pcurves use the same eight-slot parser as direct pcurve bodies.
Cylinder and torus prototype general rotation matrices use the stateful
pcurve and cylinder-rotation scalar stream, with columns as reference,
transverse, and axis. Named analytic surface-radius fields read prefix `04` as
the largest double below one. Synthetic tests assert complete admission and
attributed refusal for both named forms.

Pcurve scalar streams preserve the quarter-turn literal and positive counted
repeats through both native token values and geometric endpoints. Counted
two-chart arrays and their uniquely scoped replays use the same scalar gate,
validate the complete four-times-count extent, and allocate through the decode
context. Invalid explicit sampled frames emit
`creo/geometry.two-chart-scalar-frame-unresolved`. Rejected compact analytic
prototype matrices emit `creo/geometry.prototype-local-system-unresolved`.
Synthetic tests cover counted repeats, invalid counts, stock angles, matrix
columns for a cylinder, and both attributed refusal paths. Named local-system
inheritance remains separate from pcurve repetition.

A complete standard ten-slot envelope keeps its selected scalar language before
the terminal reference. Boundary validation and corner transfer use the same
complete table. The auxiliary-corner parser excludes that complete production.
Synthetic coverage asserts its signed held coordinate, complete consumption,
and the absence of a competing row-lane plane.

A positional plane with an unresolved local system retains its pcurve chart
coordinates as native data and emits `creo/geometry.pcurve-chart-unresolved`.
The complete-frame predicate gates direct endpoint evidence, sampled
two-chart mapping, and analytic pcurve construction. An envelope-derived
geometric plane remains available to carrier intersections. Synthetic tests
assert the shared chart gate, retained plane geometry, attributed loss, and
neutral validation.

An analytic carrier inferred from a sampled pcurve must contain every mapped
source sample. A failed candidate emits
`creo/geometry.sampled-pcurve-carrier-unresolved`; endpoint constraints and
native samples remain retained. When native B-rep transfer later admits the
same curve through the paired-cylinder intersection carrier, it withdraws that
sampled-carrier loss for the admitted curve; a paired cylinder carrier that
never reaches admission leaves the loss in place. Synthetic coverage admits a
sampled line, refuses an endpoint chord with a displaced interior sample, and
checks the paired-cylinder loss withdrawal and retention cases.

Legacy `Sld_BasicData` part accuracy places a vertex whose chart images agree
only within that accuracy, and admits a sampled edge curve whose two chart paths
agree only within it. It opens a vertex that carrier intersections place outside
that accuracy from a chart image. The edge and vertex tolerances record the
measured gaps. It also trims a line or an open spline edge at the places nearest
to its vertices. A legacy sampled path on one placed surface supplies the edge
curve and that surface's pcurve. Synthetic coverage checks each accuracy bound,
an intersection that an image refutes, a contradicted far end, an edge shorter
than the accuracy, and an endpoint off the one-surface path.

Sampled two-chart mapping, endpoint evidence, and vertex-domain agreement use
a `1e-5` relative tolerance on the largest coordinate, including non-angular
paths whose stored chart samples carry rounding. A parallel-axis circular
cylinder and cone pair with a complete paired sample path transfers by the
sampled clamped cubic B-spline cone carrier and its polar cylinder and cone
pcurves. Synthetic coverage checks stored sample rounding in mapping, endpoint
evidence, and vertex domains, the parallel-axis cylinder-cone carrier, and the
projected pcurves on both surfaces.

A model curve from a row that only a complete sample count frames takes its
placement from its incident surface charts alone. Each such transfer emits
`creo/geometry.count-framed-curve-carrier-unverified` with the curve
identifier, in the inferred-carrier-axis taxonomy class.

## Angular sweep carriers

Angular paths supply model-space constraints after both incident charts have
independently resolved complete frames and every corresponding point agrees.
The native directed endpoint binding must satisfy every admitted analytic
carrier incident to each vertex orbit.
Legacy paths supply the existing plane-frame branch witnesses. The scan keeps the
scalar-production tag outside the IR. `geometry.angular-pcurve-pair-unresolved`
identifies each path whose paired chart or directed endpoint construction is unavailable. Independent
angular chart construction remains in GS-31. Legacy
one-sided endpoint evidence retains its established admission.

Complete angular two-chart arrays select one scalar production for every
sample. Canonical, replayed, and named arrays share the exact slot-count gate;
complete legacy frames retain their scalar production. Signed angles,
tiny explicit coordinates, seven-byte zero-padded (`ec`) and repeated-fill
(`ee` with fill byte `99` or `ff`) scalars, and constant low-byte replacements
feed the same paired-chart and neutral boundary checks. A terminal counted zero run that begins inside a compact direction matrix
completes the matrix and its three zero origin slots.

A class-917 envelope-only cylinder or ring-torus replay binds to one preceding
first-instance prototype of the same family and feature in a complete counted
surface array. The signed basis and complete parameter rectangle must reproduce
all six stored XYZ extrema. A conflict retains the native row with
`geometry.sweep-envelope-replay-unresolved`, including its surface identifier
and source byte position. `carrier.sweep-envelope-replays` counts transferred
surfaces. Complete paired sweep samples constrain circular boundaries and
their oriented intervals. Plane trims use the exact circle projection.
`carrier.sampled-sweep-circles` counts transferred circular carriers.
A named sample array records `geometry.pcurve-sample-coordinates-dropped`
with its curve identifier, byte position, and decoded sample count because
the individual array is omitted from the IR. Spatial fillet constructions remain in GS-30; extended scalar forms
remain in SE-04.

## Plane-carrier and sampled-path reports

The transferred-plane note counts admitted neutral plane rows through
`transferred_visible_plane_surface_row_count`. Envelope-derived equations can
supply carrier constraints while their plane row remains unresolved. Each
untransferred plane row retains `geometry.plane-carrier-unresolved` with its
source identifier and byte location.

Sample containment distinguishes an evaluated point outside its inferred
carrier from a surface evaluation refusal. The first case retains
`geometry.sampled-pcurve-carrier-unresolved`; the second retains
`geometry.sampled-pcurve-evaluation-unresolved`. Both retain the sampled path.
Synthetic tests assert the distinct outcomes and losses.

Positional pcurve endpoint paths and their analytic vertex-domain
intersections agree at the stored positional sample precision of `1e-7`
relative. In the analytic vertex solver, the fixed-point candidate,
endpoint-ambiguity, and analytic-candidate dedupe gates keep the strict `1e-9`
relative comparison, while the fixed-endpoint conflict gate uses `1e-7`
relative. Fitted analytic carrier intersections do not discard a stored
endpoint within that precision of every incident analytic carrier. Incident
analytic carrier membership and endpoint-domain agreement use the stored
sample precision of `1e-5` relative, and line and circle containment compare
their residuals against the model coordinate scale. Synthetic tests cover
positional path agreement and analytic-domain retention.

A placement-complete positional torus local system is a row-major 3x3 rotation
matrix followed by three center coordinates. The matrix columns are the
reference direction, transverse direction, and signed axis of a right-handed
orthonormal frame. Direction slots decode `0f` as positive one, `10` as
negative one, `18` as zero, and `e4` through `e6` as repeats of the preceding
scalar; origin slots decode `0e` as positive one half. The frame gate requires
equal-scale columns, pairwise orthogonality, and the stored axis equal to the
column cross product. Synthetic tests cover the rotation frame, signed origin
repeats, near-zero slot tokens, and the `41` signed coordinate form.

An `fc 05` curve body whose byte after the prefix is `46` or `2d` remains the
cap-circle point production. Other `fc 05` bodies are counted five-sample
two-chart frames. Synthetic tests cover both branches.


### Reviewed scalar productions

The 53-file envelope inventory has 436 retained records. The stateful reading
agrees in all 347 evaluable complete standard envelopes; 89 remain unresolved.
The literal-control alternative agrees in 80 and disagrees in 267. The four
initial literal `0f` bytes identify a separate compatibility production with
zero occurrences in this inventory. That production retains the surface-row
literal reading and must reconcile with its local frame. An unresolved
visible carrier receives `geometry.plane-carrier-unresolved` with its row ID
and source offset.

The 2,149 complete pcurve frames contain 9,670 odd slots. The other 633
retained curve-parameter bodies use another production or fail the complete
frame predicate. The signed
first-coordinate reading changes 810 values and gives 232 uniquely agreeing
paired samples; the second-coordinate alternative gives zero unique
agreements. Both readings agree in 78 samples, fail in 98, and leave 402
unevaluable. Standalone `12` occurs 285 times in 177 complete frames. Positive
pi/2 gives 43 uniquely agreeing samples, the zero alternative gives zero,
both agree in ten, both fail in 18, and 214 remain unevaluable.

The diagonal middle-sign relation holds in all 410 images examined across the
53 files. The compact rotation gate requires a direction repeat and a complete
right-handed rotation. Bounded rotation cylinders also accept the §9.1
`frame_scalar` lattice (with `0d` denoting `0.25`) across their ten-slot
envelope, `e3`-separated twelve-slot `local_sys`, and trailing radius when
the envelope contains at least one grouped-lattice token (`19..4a`) and agrees
with the cylinder patch box; synthetic tests cover acceptance and box-mismatch
refusal. The repeated-origin test supplies a right-handed
negative-unit matrix and retains its signed-origin assertion.

The frozen `axis_aligned_plane` and `closed_plane_intersection_brep` envelopes
use the compatibility prefix. Their base geometry is retained. The latter's
six curve-parameter bodies are empty; its plane placements, line directions,
and parameter ranges derive from those envelopes.


Complete base-literal envelopes remain admitted when the stateful stream
cannot parse their extent, including initial `e4` literals. Literal fallback
also resolves a stateful/frame conflict when the literal corners agree with
the stored frame. Four-unit stateful domain prefixes retain the base-literal
compatibility production. The source section supplies its scalar cache.
Both model and cross-section namespaces use the same reconciliation helper.
The two original rows tests retain their original inputs and assertions.
Generic support-frame tests retain `18 0f 18` rank markers: the Y-rotation
production owns that span after its direction columns satisfy the unit and
orthogonality gate. Invalid rotation origins and reflected unit rotations
retain their refusal gates.

Each nonzero direction opener of a retained Y-rotation frame is `71` or `b9`. The rotation production also owns
the explicit `41`/`45` floating forms; other DICT components retain generic
support-frame ownership. All five original generic support byte images and
assertions remain covered.

Compact-frame face components require a unique solved carrier for every
boundary curve before neutral face admission. An unresolved boundary retains
the complete component as native topology and emits
`geometry.brep-compact-frame-boundary-unresolved` for each withheld face.

Bounded cylinder rotation matrices share one complete gate for row framing,
active-datum prototype placement, carrier transfer, and contour framing. Signed stored origins and axes must
agree with every envelope corner. Compact angular constants, low-byte
constant variants, and signed tiny short forms feed the stateful pcurve
stream. Synthetic tests cover signed placement, bounded repeats, scalar
values, decoder/validator agreement, and attributed surface refusal. Conflicting
cylinder rotation frames emit `creo/geometry.cylinder-rotation-frame-unresolved`.

Later positional rotation bodies bind to the unique preceding complete named
cylinder prototype in their counted surface array. Synthetic coverage refuses
both named and positional conflicts in that scope. Complete legacy inline
cylinder productions retain their frame and envelope gate.

Validated active-datum cylinder identities participate in named-edge topology
admission. The same uniqueness and successor-reference gate closes their cap
cycles. First-instance named cylinder matrices retain their chart origin and
signed basis when positional envelope carriers transfer later.

Planar caps with one strictly convex line perimeter and disjoint two-edge
circle holes use analytic disk containment. Circle carriers, diametric native
pcurve endpoints, strict perimeter containment, and pairwise disk separation
remain required. Synthetic coverage admits separated holes and refuses
boundary tangency and intersecting holes.

Planar face regions with multiple disjoint outer cycles compare axis-aligned
bounds of each bounded boundary. A circular arc contributes only the bounds of
its stored angular interval, including circle axis extrema inside that
interval. Synthetic coverage separates two arc-bounded outer cycles whose
complete-circle bounds overlap.

Equal-radius cylinder pairs try either cylinder's angle parameter when the
first lacks a monotone sample progression. At a first or last two-chart sample
whose chart images differ, one chart image must match a solved edge endpoint
and that endpoint is the sample's model point; an interior sample disagreement
still refuses the carrier. Synthetic coverage admits an equal-radius
skew-cylinder intersection and an endpoint-only chart mismatch, and refuses an
interior mismatch.

## Datum steps and stored placements

A datum feature row without a stored name or operation is a design step when a
`FeatDefsDtm` row of its class or an `ActEntity` group head names its feature
(§8.13). A row whose feature and class have no such record is not a step.
A datum plane that only its definition row places does not count as unplaced.

Datum definition rows (§8.13) supply principal-plane, signed-offset, and
signed two-plane alignment inputs. Repeated frames, all axes, and the
projected origin are checked before the inputs transfer. Other instruction
combinations retain their stored placement with a named loss. Hidden-plane
and outline placement rules are separate.

A read class-926 datum definition supplies an axis step instead of a section
step. The stored z column gives its direction. Plane-incidence and cylinder
axis inputs transfer only after checks against their parent carriers. A
class-926 row without a section or a unique axis definition reports the
missing definition and direction.

Class-931 features transfer stored point positions from definition transforms
or a complete owned `ActEntity` group. Unchecked supports, dimensions, and
support parameters have an explicit unread construction and loss.

A class-949 datum curve that is the only user of its one section is a sketch
step of that section and keeps its row's parents and settings on the sketch.
A class-949 row without a section, with more than one section, or with a
section that another step uses stays native. Only native datum curves report
missing component ownership, parameterization, and end constraints. Synthetic
checks cover each of these cases.

Class-979 coordinate-system steps take a unique complete `ActEntity` frame,
named or positional, without a required display name. Asymmetric axis matrices
carry an explicit axis-order assumption. Duplicate, incomplete, nonorthogonal,
or left-handed frames remain unresolved. Translation and rotation constraints
remain unread with a named loss.

Datum records retain independent row bounds when a preceding frame or header
is unread. The frame scalar reader accepts bounded repeats and the four-byte
`eb` image. Each unread record has `feature.datum-record-unread`.
Group admission checks the first entity type: points, lines, coordinate systems,
and composite curves establish their own datum class. Other types admit no
datum feature. An instruction boundary inferred through unread picks has
`feature.datum-record-boundary-assumed`; that construction keeps unread inputs.
Construction-geometry placements take precedence over disagreeing definition
frames with `feature.datum-sources-differ`. Projection updates operations in
place and retains the stored history order.

Synthetic datum checks cover visible and hidden plane conflicts, shared parent
identifiers, parent feature kinds, consistent axis output identifiers, complete
class tokens at instruction boundaries, and coordinate-system groups beyond
4096 records. Refused cases retain unread inputs or no placed value. Coverage
and loss checks use the final datum operation, including native rows that
become placed or unplaced datums. Datum-only files charge the millimetre-scale
assumption only when a placed value uses it. An existing definition frame stays
placed when an entity frame is absent or unread; duplicate entity frames remain
refused.

### Bounded rotation carriers and cap charts

The reader shares the complete rotation-frame gate across named parameters,
positional carriers, and plane-frame validation. Bounded cylinder admission
also checks the stored parameter limits and extent witnesses. An active
boundary plane uses one source-ownership predicate for namespace selection,
frame transfer, orientation, and boundary joins. Conflicting carriers retain
`geometry.revolution-carrier-unresolved`; incomplete active plane joins retain
`geometry.active-boundary-plane-unresolved`.

Partial cylinder domains and complete boundary charts can prove circular edge
intervals. Planar cap projection retains the complete circle and its interval. A complete
plane chart and proved circle intervals can supply cap endpoint paths when
both native paths are absent. An existing native candidate keeps its endpoint
authority.
Paired partial cylinder domains can prove a shared generator from complete
endpoint charts, one exactly constant angular path, matching domain boundaries,
and agreeing full paths. Recognized conflicting generator charts retain the
boundary-interval loss. Synthetic checks refuse full-turn travel and a missing
constant path.
A mixed cap requires a strictly convex line perimeter and disjoint complete
circular holes. An unresolved stored-domain interval retains
`geometry.revolution-boundary-interval-unresolved`, and the faces it bounds
remain native. Synthetic checks cover
frame completion, shared carrier refusal, directed circle intervals, bounded
generator paths, and cap containment.

A materialized native solid that contains a source-owned face represents that
feature's material result. Procedural circular extrusion, linear extrusion,
and revolution bodies defer to that native result. Feature ownership follows
the unique surface row through its admitted face, shell, region, and body.
Synthetic checks distinguish the owning feature, another feature, and a sheet.

## Assembly component tables

`NeuAsmSld.members` rows transfer as placed child occurrences of the root
occurrence. A row's prototype is the external `.asm` or `.prt` model file it
names. A placement transfers only when its frame is a rigid transform; a mirrored frame is one.
The first row that the row grammar does not admit ends the table; the rows
before it transfer, and the decoder gives up the rest of the section as one
`component-rows` part. A table that closes with a row count other than its
declared count retains `assembly.member-table-incomplete`. A `members` field
whose table does not transfer is given up from the field to the end of its
section as a `component-table` part. The component features of a legacy ASCII
assembly transfer in the same way, with the suppressed state of the component
and the family-table instance that its model reference names. An `ASSEMBLY`
header with neither a `members` field in a `NeuAsmSld` section nor a legacy
feature list retains `assembly.member-table-unread`, and so does a component
feature that does not read or that is not placed.
`assembly.components-external` counts the external occurrences and files, and
`assembly.constraints-not-transferred` records that placement constraints do
not transfer. Synthetic checks cover each frame-slot form, repeat runs, row
order, offsets, declared-count and row-grammar stops, unframed, repeated and
duplicated tables, rigid-placement refusal, and the external prototypes and placements of a decoded assembly.

## Native edge interval orientation

A native conic edge interval starts at the edge's start vertex. When the arc
that a native pcurve midpoint selects, or the parabola or hyperbola branch
interval, runs from the end vertex to the start vertex, the carrier reverses its
parameter direction and the interval maps to the reversed parameters. A
periodic start angle lies in `[0, tau)`; an angle that wraps to one full turn
becomes zero. A stored two-chart interior sample that is not the arc midpoint
selects the ellipse arc that contains it; synthetic checks cover both arcs,
endpoint-only ambiguity, and an off-curve point. Synthetic checks cover
reversed circle, parabola, and hyperbola intervals, an unchanged forward arc, a
seam-crossing arc, and an endpoint just below the seam.

Arc completion reads complete five-row chart bodies with world-coordinate
openers without changing their cap-circle reading. It uses the existing
counted scalar parser and stored-sample evaluator. Ordered chart paths use
linear conic residuals at stored precision. One admitted chart charges
`geometry.conic-interval-single-chart`; an open conic with no selected range
charges `geometry.conic-interval-unresolved` unless a refused revolution
interval or a refused sample path already names the edge. Faces keep their admission.
Synthetic checks cover complete and incomplete five-row bodies, rounded
circle and ellipse paths, disagreeing and unordered paths, single-chart
selection and refusal, one unresolved-edge loss, and existing-range precedence.

The legacy and pcurve stateful scalar streams read the four-byte `ea` literal
with the angular and frame-slot reconstruction. Synthetic coverage checks the
bit image and consumed length.

A fillet NURBS carrier normalizes its longitudinal knot vector by
`par_v_1 - par_v_0` and subdivides each angular quadrant into eight rational
quadratic spans. Synthetic coverage checks the `[0, 1]` domain, linear
longitudinal station coordinates, and cross-section angle agreement.

Complete two-chart sample paths over any solved surface pair produce cubic
NURBS intersection curves and two parameter-space NURBS pcurves when the charts
agree at stored sample precision and dense chart-mapped samples remain on the
3D curve. A solved NURBS carrier is typed non-linear geometry for a two-edge
loop, and complete sample paths supply loop chart polygons when start-vertex
polygons are degenerate. Synthetic coverage checks the curve and both chart
pcurves, refuses a mismatched sample and an incomplete chart path, and checks
the NURBS two-edge classification.

Section ownership and frame reconciliation:

- Read datum-table references from bounded `AllFeatur` rows independently of
  model-feature admission. Reconcile crossed single-section labels with a charged owner
  assumption. Refuse competing section claims without selecting by generated
  faces.
- Keep named placement-array transforms separate from the section-location
  field. An unrelated transform does not remove a complete section placement.

## Stored part metadata

Named materials, set density, and the mass and time units of `BasicText` transfer
by the rules in `creo_prt.md` §8.12, including legacy ASCII `@Sld_BasicText`
persistence trees and `HOURS` time units. Body assignment requires a stored identifier
joined through every admitted face. A calculated mass result does not transfer and
charges a loss, because the field that marks it as current is not known. No field
of the mass record transfers as a source attribute. Synthetic tests cover legacy
ASCII two- and three-entry unit arrays, `HOURS`, the `-1` unset revision sentinel,
and missing time units when `p_unit_info` is present.

`LargeText` symbol sets of the part and of its features transfer as design
parameters with their current typed value, unit, description, owner, and part
order. Symbols of the program, symbols with no name, and symbols of other owners
are counted and left out. Unread symbol layouts use `NeuPrtSld.attributes`. A
number with an unknown unit transfers without a quantity. A parameter that a
relation of its set names transfers with an unread expression. Synthetic tests
cover both symbol layouts and each refusal.

## Complete cone, torus, and sphere rows

The complete row reader supplies each cone apex, signed axis, reference
direction, and half angle, and each torus or sphere centre, frame, and radii.
One scalar lane reads the envelope, frame, and suffix. The same reader owns
bounded inline cones and named first instances. A complete named local-system
close preserves subsequent positional rows in a counted surface array. The
envelope of a named first instance ends by its slot count at the prototype
header of its own family; a partial scalar lane does not search for that header.
Complete type-26 rows supply their own carriers in round features; other
round-family admission rules remain in force.

Synthetic bytes cover all three kinds, negative cone angles and axial limits,
scalar replacements, bounded repeats, complete named frames, the next
counted row, and a named envelope whose last scalar the partial lane misreads.
Refusal cases cover missing fields and closes, a prototype of another family,
a named outline that the frame does not reproduce, malformed
references, invalid frames, domains, radii and angles, nonfinite values, and
inconsistent extents. Exact extents incur no assumption note. An admitted
shortened extent charges `geometry.revolved-row-extent-assumed`; GS-4066 tracks
the unresolved shortening rule. Tests check both paths at decode.

## Complete curve-body boundaries

The curve reader selects a competing suffix from complete endpoint or
four-column sample bodies when face identifiers do not select it. This path
retains full compact face references without requiring admitted surfaces.
Endpoint, named endpoint, counted, and replay paths read token-boundary `0d`
as positive one quarter, including its bounded repeats. Synthetic tests cover
complete bodies, partial rows, truncated literals, and excess repeats.

If no body is complete, the rows of the next edges can replace a face by a longer
identifier. `topology.curve-face-contradicted` reports each replacement and each
face that stays in doubt.

The remaining scalar-lane unification, other topology-based suffix selection,
raw-type-05 endpoint admission, and divided cap-circle body classification
remain outside this coverage. Face admission and arc interval selection use
the existing chart and boundary checks. No support level changes.

## Native corner and chart admission

The binary `BasBasData` reader now reads relative part accuracy from complete
`rel_part_eps`, `max_part_size`, and zero `fixed_model_eps` fields. The corner
solver applies that stored bound and records measured vertex spreads. A short
edge requires disjoint endpoint spreads; part accuracy alone does not collapse
its distinct vertices. Sampled curve admission applies the same stored bound
when both incident surface charts are placed.

A default chart supplies export coordinates only. It interprets no native UV
value when the plane comes from an outline, from positional corners without a
complete local system, or from its solved boundary. A complete local system and
a complete named prototype `local_sys` state the native chart. Each refused
chart that a curve references emits `creo/geometry.pcurve-chart-unresolved`
when the decode transfers geometry. A straight planar endpoint pcurve can
instead bind a line to independently solved vertices on the plane.

The counted two-row reader with a `19` scalar reads `41` with its negative sign
and `58..5a` through the DICT table, as the other two-chart readers do.

The stored direction of a curve row orients a sampled edge that is shorter than
the part accuracy. A plane or cylinder face whose loops are apart by more than
two times the part accuracy transfers one face for each loop.

Synthetic tests cover complete and refused binary accuracy fields, short edges
with distinct or overlapping endpoint spreads, and absent native plane charts.
They cover outline, positional-corner, boundary, and named-prototype planes,
complete and incomplete prototype frames, and chords with on-plane and
off-plane endpoints. They also cover short edges with and without a stored
direction, the signed forms in a two-row body, and separate loop regions. The
refused region cases are a path outside the accuracy, an absent accuracy, loops
that are too near, and a loop that goes round the cylinder.

### Hole extents

Straight class-911 rows with a complete agreeing through-all choice project
`Limit::ThroughAll` with no bottom. Synthetic tests cover the choice, a different
choice, a non-straight form, a truncated choice, a repeated prefix, and the v11 projection.

A numeric hole depth from generated planes or cylinder/cone boundaries charges
`feature.hole-depth-computed`. Stored dimension depths and through-all extents
exclude this note. Synthetic tests cover the measured path and conflicting
plane records. Stored-start adjustments charge the computed-depth note only
when the numeric depth changes.

Counterbore sizes prefer one positively owned class-911 section, including a
section joined through its positional model-dimension slot list. Sections
assigned to other holes are excluded. Synthetic tests cover slot ownership,
conflicting values, duplicate sections, unread current-entry bounds, and
selection of another hole's sizes.
A qualified four-row common-point length is an assumption with
`feature.hole-length-inferred`; incomplete relations, invalid radii, and lengths below the
measured span or a second relation for the same dimension refuse that inference. Missing counterbore sizes charge `feature.hole-section-unresolved`.

## Class-only designated areas

Class `1242` states a designated-area mark and retains its related face and
closed sketch-loop references. Synthetic cases cover complete loops, unread
loops, incomplete counted lists, conflicting sketch owners, repeated entries
and wrong attributes. A
mark whose curves bound another feature stays native. Sketch ownership and
timeline order use the existing joins and listings. No support level changes.

## Class-only geometry and annotation steps

Classes `932`, `962`, `1266`, `920` and `1234` now state imported geometry,
face splits, separated regions, ribs and annotation nodes when their geometry
conditions hold. Synthetic cases cover each accepted rule and each refusal.
Surface-relation cases refuse competing entries even when one source is unread.
Annotation cases refuse nonvisible surfaces. Split projection marks an unread
target selection as partial. Repeated definition classes retain
distinct sketch identities and the existing native operation path.
The dividing sketch is an assumption with a path-specific loss. Unread bodies,
boundaries and rib sizes retain an operand loss. Existing listings and sketch
ownership remain in use. Class `1052` has no rule in this change.

## Class-only cosmetic threads

Class `1070` retains metric symbol sizes as cosmetic thread data. Synthetic
cases cover symbol counts, truncation, repeated sets, other units, cylinder
admission, unread faces and inferred cylinder/plane roles. Inferred roles
carry their own loss. Length, hand and standard remain unread.

### Section scalar positions

Variable, dimension, and saved-entity fields use the bounded section scalar
language. Synthetic tests cover signed eight-byte forms, seven-byte DICT
heads, small-value forms, constants, adjusted constants, tokens without a
value, and short-image refusals. They cover angle constants in both slots of
labeled and positional dimension rows of angle and other types. Saved line endpoints and `var_arr` values share
that reader.
