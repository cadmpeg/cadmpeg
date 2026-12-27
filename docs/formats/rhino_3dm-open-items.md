# Rhino 3DM Open Items

Settled format rules remain in
[`rhino_3dm.md`](rhino_3dm.md). OpenNURBS transfer evidence remains in
[`rhino_3dm-opennurbs-comparison.md`](rhino_3dm-opennurbs-comparison.md).

## Remaining items

### FV-01. Future object-class payloads

**Question.** What field grammar does each later built-in object-class major
define, and which of its fields can be admitted as typed data?

**Known.** The typed readers consume the specified class prefixes and bounded
minor suffixes. The current producer paths define the object-class families
specified in sections 12 through 18; they do not define a later object-class
major. Section 20.6 settles the CADIR half: a registered class UUID and a
retained source record do not admit a later major, and the complete containing
record remains opaque until its grammar and neutral mapping are specified.

**Need.** A producer implementation or independent versioned witness for each
later object-class major that is to enter typed decoding, with its field
grammar and boundaries. The same change must state the field-specific neutral
mapping required by the section-20.6 admission rule.

**Note.** The absence of a current later producer does not settle a future
layout. Opaque retention and refusal are settled CADIR decisions, not typed
compatibility evidence.

### FV-02. Future table-record payloads

**Question.** Which later table-record versions retain typed decoding, and what
fields do changed versions add or change?

**Known.** Current producer-defined additions include the direct V2/V3
material major-1 minor-1 grammar, dimension-style minor-10 and minor-11
fields, the archive-90 hatch-pattern tail, and layer extension item 37. These
individual branches do not define later table-record layouts in general.
The current table-record families use the bounded branches specified throughout
this document, including sections 8.3, 18, and 20.2 through 20.4; no current
writer defines a later table-record major or changed layout outside those
branches. Unknown table records remain bounded source records without typed
fields from their typecode alone. Section 20.6 settles the CADIR half: a later
table-record major or changed layout is not typed from its record typecode until
its grammar and neutral mapping are specified.

**Need.** Producer source or an independent witness for each later table-record
major or changed layout that is to be admitted as typed data, including field
order, boundaries, defaults, and normalization. The same change must state the
field-specific neutral mapping required by the section-20.6 admission rule.

**Note.** The dimension-style, hatch, and layer closures each settled only a
subset of this item. The later archive-90 and layer reopenings show that an
individual current field is not complete table-record coverage. Opaque
retention and refusal are settled CADIR decisions, not evidence that a future
layout has been characterized.

### FV-03. Future user-data payloads

**Question.** Which later user-data versions have a typed payload grammar, and
which fields remain admissible?

**Known.** The generic user-data headers and the audited class-owned payloads
have bounded children and source-defined minor gates. Unknown classes can be
retained, but the generic header does not define their payload fields. The
current OpenNURBS writer emits generic header version 2.2; its class-owned
payload writers remain the audited carriers and do not define a later
user-data major or an untyped class-specific payload grammar beyond them.
Section 20.6 settles the CADIR half: an unknown class or later major remains a complete opaque userdata-bearing record, and the generic header never supplies typed fields for the class-owned payload. Every audited class-owned owner retains its complete containing record when its userdata payload has an unsupported major or cannot be decoded, while preserving independent typed fields on the owner:

| Owner | Registered carrier | Admitted form | Unsupported / malformed fallback & retained record |
| --- | --- | --- | --- |
| Light-table attributes | `ON_UserStringList` | — | Independent light fields remain typed; user-string fields omitted; complete light record retained. |
| Material-table | `ON_PhysicallyBasedMaterialUserData` | — | Independent material fields remain typed; physically-based value omitted; complete material record retained. |
| Material-table | `ON_RdkUserData` | — | Callback-owned version-2 UTF-8 payload supplies no typed fields; independent material fields remain typed; presentation loss emitted; complete material record retained. |
| V5 dimension-style | `ON_DimStyleExtra` | — | Independent packed dimension-style fields remain typed; extra value omitted; complete dim-style record retained. |
| Object attributes | `ON_UserStringList` | — | Admitted object geometry and attributes remain typed; user-string fields omitted; object decode loss emitted; complete object record retained. |
| Object attributes | `ON_PerObjectMeshParameters` | Outer major 1 supplies presentation `custom_render_mesh` | Point class data and attributes remain typed; `custom_render_mesh` omitted; bounded userdata diagnostic emitted; complete `TCODE_OBJECT_RECORD` retained. |
| Object attributes | Five registered mesh-modifier XML carriers | XML userdata version 2 reaches matching native modifier | Version 3 leaves point and attributes typed; modifier omitted; carrier-specific bounded diagnostic emitted; complete object record retained. |
| Top-level mesh | `ON_SubDMeshProxyUserData` | — | Parent tessellation remains typed; no SubD entity admitted; proxy decode warning emitted; complete object record retained. |
| Top-level mesh | `CTtMappingMeshInfoUserData`, `CTtRenderMeshInfoUserData` | — | Parent tessellation remains typed; correspondence state omitted; decode warning naming the carrier emitted; complete mesh object record retained. |
| Mesh | `ON_V5_MeshDoubleVertices` | Major 1 supplies synchronized f64 vertex array | Unsupported major, malformed child, or count mismatch leaves float mesh typed; redundant array omitted; bounded repair diagnostic emitted; complete object record retained. |
| Brep | `ON_V5_BrepRegionTopologyUserData` | — | Independent Brep geometry remains typed; optional region carrier discarded; repair warning emitted; complete object record retained. |
| Brep nested mesh | `ON_V4V5_MeshNgonUserData` | — | Nested mesh tessellation remains typed; n-gon grouping omitted; mesh userdata warning emitted; complete object record retained. |
| V5 extrusion display-mesh cache | `ON_V4V5_MeshNgonUserData` | — | Analytic extrusion and cached tessellation remain typed; nested mesh userdata warning emitted; complete extrusion object record retained. |
| Texture mapping | `MappingCRCCache` | — | Mapping fields and primitive class remain typed; `mapping_crc` omitted; presentation loss emitted; complete table record retained. |
| Render settings | Framed `TCODE_SETTINGS_RENDER_USERDATA` | — | Typed render-settings record remains; no class-owned fields enter native data; complete framed record retained. |
| Viewport / named view | Framed `TCODE_VIEW_VIEWPORT_USERDATA` | — | Typed view and viewport remain; no viewport-userdata fields enter native data; complete named-view list record retained. |
| Layer | Framed `ON__LayerExtensions` | — | Typed layer remains with empty per-viewport array; no class-owned userdata fields enter native data; complete `TCODE_LAYER_RECORD` retained. |
| Hatch | `ON_GradientColorData` | Major 1 supplies native gradient parameter | Hatch class data and loop curves remain typed; gradient parameter omitted; hatch-userdata diagnostic emitted; complete `TCODE_OBJECT_RECORD` retained. |
| Instance definition | `ON_OBSOLETE_IDefAlternativePathUserData` | Major 1 trims UTF-16 path into selected empty linked-definition slot | Linked definition remains typed; alternate path omitted; bounded diagnostic emitted; complete definition record retained in source fidelity. |
| V5 text | `ON_OBSOLETE_V5_TextExtra` | Anonymous major 1 child supplies nil-parent, mask, color, and border | Legacy text annotation remains typed; `v5_text_extra` omitted; annotation userdata loss emitted; complete object record retained. |
| Obsolete custom mesh | `ON_OBSOLETE_CCustomMeshUserData` | Direct legacy fields map to presentation `custom_render_mesh` | Point geometry and attributes remain typed; presentation field omitted; bounded userdata diagnostic emitted; complete object record retained. |
| V5 linear dimension | `ON_OBSOLETE_V5_DimExtra` (class + item UUID must match) | Anonymous 1.2 child supplies forced arrow position, detail distance scale, and measured-detail UUID | Unsupported child major or truncated child emits bounded dimension diagnostic; no dimension admitted; complete object record retained. |
| V5 angular dimension | `ON_AngularDimension2Extra` (class + item UUID must match) | Anonymous 1.0 child supplies two extension-line origin offsets in order | Unsupported child major or truncated child emits bounded dimension diagnostic; no angular dimension admitted; complete object record retained. |
| V5 hatch | `ON_OBSOLETE_V5_HatchExtra` (class + item UUID must match) | Anonymous 1.0 child supplies base point for packed V5 hatch | Hatch and loop curve remain typed with base point `[0,0]`; bounded hatch userdata diagnostic emitted; complete object record retained. |
| Obsolete layer settings | `ON_OBSOLETE_IDefLayerSettingsUserData`, `ON_OBSOLETE_LayerSettingsUserData` | Shared reader consumes one anonymous child without reading fields and deletes userdata | Well-framed child (including later child major) leaves typed layer unchanged with no `per_viewport_settings` and no loss; malformed/absent child discards userdata item and leaves typed layer unchanged. |

Generic unregistered classes behave identically: a point object with an unregistered class, item, and application UUID in generic userdata 2.2 (or a later generic userdata header) retains typed point geometry and its complete object record without typed userdata fields.

The current built-in class-userdata inventory is complete. The registered
object, table, geometry, presentation, view, layer, and render-settings
carriers are covered by the owner rules above. `ON_AnnotationTextFormula` is
not an archived carrier: its source class forbids `Write` and `Read`, and the
formula is the direct minor-2 UTF-16 field in the legacy annotation record.
No current OpenNURBS writer defines another class-owned userdata major or
unlisted carrier.

**Need.** A later user-data class writer and reader, or an independent witness,
for each version that is to be typed, including its fields and boundaries. The
same change must state the field-specific loss or neutral mapping required by
the section-20.6 admission rule. The current-producer audit is complete; only a
future class-owned grammar can answer the remaining format question.

**Note.** No current later producer is evidence that future class-specific
payload semantics are settled. Opaque retention and refusal are settled CADIR
decisions, not evidence that a future payload has been characterized.

### FV-06. Later major payload grammar

**Question.** What wire fields and boundaries does a later major version of a
built-in table, object, geometry, presentation, or user-data payload define?

**Known.** Section 20.6 retains an unknown major record and withholds typed
fields until a grammar and neutral admission rule exist. The current producer
inventory defines no additional major family. The CADIR half is settled in
section 20.6: the codec never applies a known-major prefix to an undefined
major and retains the complete containing record.

**Need.** Producer source or an independent witness for each later major that
is to be admitted, naming its fields, boundaries, and validation. The same
change must add the field-specific neutral mapping before typed admission.

**Note.** This item retains only the format half of the question. Opaque
retention and refusal are settled CADIR decisions, not evidence that a later
major has been characterized.

### FV-07. Later minor payload suffixes

**Question.** Which fields and boundaries do future minor versions append after
the known prefix of each built-in payload?

**Known.** Source-defined later-minor fields are consumed at their version
gates, and bytes after a known prefix remain bounded source bytes. A generic
future-minor policy does not assign names or meanings to a suffix that no
audited producer writes. Section 20.6 settles the CADIR half: an undefined
minor suffix receives no typed field or neutral value and remains in its
containing bounded payload.

**Need.** A future producer writer and reader, or an independent witness, for
each suffix that is to be typed, with its field order, boundary, and
validation. The same change must state the field-specific neutral mapping
before typed admission.

**Note.** The current producer inventory and bounded retention policy do not
settle future suffix field semantics. Opaque retention and refusal are settled
CADIR decisions, not evidence that a future suffix has been characterized.

### QA-05. Archive OpenNURBS version gates that owners do not apply

**Question.** Which record owners must read the archive OpenNURBS version
before they frame or default their fields, and what does each gate change?

**Known.** The scan decodes the archive OpenNURBS version as the writer
version. Five owners apply it: `objects.rs`, `settings.rs`, `brep.rs`,
`mesh.rs`, and `presentation.rs` (`dimension_style_controls`, matching
`opennurbs_dimensionstyle.cpp:3111-3134`: when minor is 0, archive is 60, and
`writer_version <= 2348833437`, stop before the three arrow-block UUIDs). Two
source gates remain unapplied in owners that do not emit the gated fields or
band: `settings.rs` (`parse_earth_anchor`) validates and skips the earth-anchor
coordinates without admitting latitude, longitude, or elevation into native or
neutral data (so the `opennurbs_3dm_settings.cpp:4535-4546` unset-zero reset at
`<= 2348834428` must accompany any future admission of those fields);
`dimensions.rs` and `annotations.rs` select the direct packed legacy annotation
form from archive version `2..=4` alone while `container.rs` refuses raw
archive 5 (any future admission of archive 5 or pre-`200710180` archive-50
records must apply `opennurbs_internal_V2_annotation.cpp:1062`).

**Need.** Each owner must state whether its source gate applies to the archive
bands the codec decodes, and the specification must carry the same rule. An
owner that does not apply a gate needs the source citation that supports that
result.

**Note.** Without the dimension-style gate, an archive-60 record that has no
arrow-block UUIDs exhausts its bounded body, becomes an opaque record with a
presentation loss, and each dimension that names the style loses it. If
earth-anchor coordinates are later admitted without the earth-anchor gate, an
unset anchor would enter native data as latitude 0, longitude 0, and elevation
0, which is a valid position. The legacy annotation gate has no effect now
because `container.rs` refuses raw archive value 5.

### QA-10. Marked CADIR decisions have no decision records

**Question.** Where does each marked CADIR decision record its Question,
Silence, Rule, Ground, Cost, and Reopens fields?

**Known.** `rhino_3dm.md` marks CADIR decisions at sections 7.2.4, 7.2.5,
7.2.6, 7.2.18, 8.3, 13.2, 13.3, 13.4, 15.4, 18.2, 20.1, 20.6, and other
typed-transfer clauses. The working tree contains no Rhino decision-record
document and no record with the required Question, Silence, Rule, Ground,
Cost, and Reopens fields. For example, section 7.2.4 "CADIR decision: neutral
tessellation carries" assigns legacy mesh n-gon grouping to a loss, while
section 20.6 "CADIR decision: a major version" and the following marked
paragraphs define later-major, later-minor, and archive-version admission.
Those clauses state rules and some costs, but do not record the format silence,
grounds, or reopening conditions that make them auditable as project-owned
decisions.

**Need.** A decision record for each distinct marked rule, or a cited format
rule that removes the project-owned decision, with Question, Silence, Rule,
Ground, Cost, and Reopens present in the current tree. Grouped records must
identify every specification clause they own and every named loss or refusal
that charges their cost.

**Note.** A future audit cannot falsify a silence claim or distinguish a
deliberate transfer boundary from an unsupported promoted rule when the
silence, ground, and reopening condition exist only implicitly in prose and
code.

### QA-12. Earth-anchor unset-zero witness

**Question.** Which test fails when the earth-anchor unset-zero cutoff
(`2348834428`) in QA-05 chooses the wrong branch?

**Known.** Synthetic boundary tests now cover the archive-60 minor-0
dimension-style arrow-block UUID cutoff (`2348833437`), the archive-60
packed-`2.0` material form and cutoff (`2348833910`), valid OpenNURBS writer
versions across written archive versions 50/60/70/80, trimless legacy major-2
Brep edges, the Brep solid-cache cutoff (`200210020` vs `200210019`), and
malformed-first duplicate gradient userdata. No test covers a zero-valued
earth anchor at or below `2348834428` because `settings.rs`
(`parse_earth_anchor`) does not admit earth-anchor coordinates into neutral or
native data.

**Need.** When earth-anchor coordinates enter typed admission, add a witness
at `2348834428` and `2348834429` asserting that the unset-zero reset applies
only at or below `2348834428`.

### PC-01. Polycurve endpoints moved to an invented midpoint

**Question.** What neutral geometry can transfer from an `ON_PolyCurve` whose
adjacent child endpoints do not agree?

**Known.** `rhino_3dm.md` §12.6 states that the source validity rule rejects a
gap between adjacent children. The same section defines a CADIR midpoint
repair. `crates/cadmpeg-codec-rhino/src/curves.rs:1505-1571` computes the midpoint
of every unequal adjacent endpoint pair, replaces the last control point of the
preceding segment and the first control point of the next segment with that
midpoint, and reports the distance moved. The joined neutral NURBS therefore
contains neither source endpoint at that join.

**Conflict.** The source object is invalid because it does not define one
continuous join. The decoder creates a continuous curve by changing both
source geometries and admits the result as the neutral carrier.

**Need.** The answer keeps the ordered child carriers and their endpoint gap
without claiming one continuous curve, or defines an explicit repaired
geometry whose invented join and displacement remain queryable on that curve.
The ordinary neutral carrier must not present the midpoint as source geometry.

### BR-01. Region topology replaced by incidence-derived shells

**Question.** What neutral region and shell structure can transfer when a
minor-3 Brep's serialized region topology does not assign exactly one bounded
region to each face?

**Known.** The Brep stores explicit face-side and region records.
`crates/cadmpeg-codec-rhino/src/decode.rs:4632-4636` commits the staged
grouping and reports incidence-derived shells when the explicit topology is
unusable, falling back through `region_shell_groups_without_records` at
`crates/cadmpeg-codec-rhino/src/decode.rs:5573-5599`, which groups faces by
edge-incidence component and assigns generated numeric region labels.
The decoder commits those inferred shells and reports that incidence-derived
shells were used. The source region records remain in native data; the neutral ownership graph follows the inferred shells.

**Need.** Edge incidence can identify connected face components, but it does
not define the source's bounded-region membership. The answer withholds the
region and shell projection when the explicit relationship is unusable, or
represents the incidence grouping as inferred topology that cannot be mistaken
for the serialized Brep regions.

### WR-01. Unspecified loop role selected from neutral list order

**Question.** Which Rhino loop type can the writer emit for a neutral loop whose
`boundary_role` is `Unspecified`?

**Known.** Rhino Brep loop types distinguish outer, inner, slit,
curve-on-surface, and point-on-surface loops. `rhino_3dm.md` §15 states that an
unspecified neutral role makes the first loop of a face outer and all remaining
loops inner. `crates/cadmpeg-codec-rhino/src/writer.rs:2776-2783` implements
that rule in `brep_loop_type`, called with `first_on_face` at
`crates/cadmpeg-codec-rhino/src/writer.rs:2679`. List position alone establishes the distinction.

**Need.** Neutral loop order is traversal order, not an outer-boundary
declaration. The writer therefore creates Rhino topology semantics from list
position. The answer requires explicit representable boundary roles, or derives
the roles through a stated geometric containment result with an explicit
inference status. It must not silently classify the first loop as outer.

### LY-01. Duplicate layer identity rewritten during decode

**Question.** What neutral identity and archive index can a later layer retain
when its UUID or integer layer index duplicates an earlier layer record?

**Known.** `crates/cadmpeg-codec-rhino/src/settings.rs:2716-2720` keeps every
typed layer but assigns archive-identity ownership of a duplicate UUID to the
first serialized record. `crates/cadmpeg-codec-rhino/src/settings.rs:2789-2795`
keeps each duplicate integer index as serialized and reports
`duplicate layer index {index} occurs {count} times; raw indexes preserved
and object bindings withheld`. `LayerRecord` at
`crates/cadmpeg-codec-rhino/src/settings.rs:773-778` documents that the
serialized archive layer index passes through duplicate handling unsynthesized
and source identity uses the record range instead. An object whose layer index
is ambiguous remains layer-unbound at
`crates/cadmpeg-codec-rhino/src/objects.rs:1629-1637`. A
duplicate-resolution loss reports the collision.

**Need.** Preserved duplicates do not give the later record a distinct source
identity: first-record UUID ownership leaves the later record without archive
identity, and a duplicated integer index withholds each ambiguous object
binding. The answer preserves each
serialized identity and represents the collision explicitly, or withholds the
ambiguous archive-reference binding without manufacturing a replacement index.

### QA-15. Error-severity decode losses do not fail `cadmpeg check`

**Question.** Can `cadmpeg check` return success when decoding reports an
integrity failure at error severity?

**Known.** `crates/cadmpeg-ir/src/report/check.rs:476-494` counts only
validation findings (`error_count`) in `ValidationReport::is_ok`, while decode
losses stay outside `is_ok`. `crates/cadmpeg/src/commands.rs:734` checks
`report.error_count()`. `loss.rs:387` assigns `container.integrity-failure`
(and `writer.record-omitted`) `Severity::Error`, so a document with that loss
and no error finding still receives a successful check verdict.

**Need.** Define one verdict rule for error-severity losses and error-severity
findings. If an integrity loss is recoverable enough for a successful check,
its severity and strict consequence must say so instead of placing an ignored
error in a successful report.

### QA-16. Ignored OpenNURBS comparison gate skips the fast suite

**Question.** What parity evidence does the ignored OpenNURBS object-walk gate
provide for the transfer floor?

**Known.** `integration_tests.rs:1688-1690` marks
`opennurbs_object_walk_and_transfer_floor` with `#[ignore = "requires
OPENNURBS_ROOT and an openNURBS example_read executable"]`. The gate needs
`OPENNURBS_ROOT` with a built `example_read` binary, 153 example files, and
`OPENNURBS_SYNTH_DIR` witnesses; it asserts per-archive object-walk totals
against `example_read` output and transfer minimums against `BASELINE`.
Ignored tests stay out of the normal fast suite, so routine verification misses this parity comparison.

**Need.** A regularly executed parity witness: either run the ignored gate in
an environment with its prerequisites and record the outcome, or check in a
runnable witness set with the same totals so the fast suite covers the floor.

### TP-01. Decoder output fails geometric-consistency validation

**Question.** Which topology and geometry can the decoder return as a
successful Rhino decode?

**Known.** `decode::stage_brep` builds the draft of each Brep, also of a V1
one. It does not test geometric consistency. Returned models can fail final
geometric consistency: edge curves miss their
declared vertex positions, and pcurves mapped through their face surfaces miss
the same vertices. The observed displacement reaches `190.716486` model
units. The same defect is present in archive-2 and current class-table Breps,
so it is not confined to V1 framing.

**Need.** Every Brep transfer path must establish edge/vertex and
pcurve/surface consistency before commit. A failing candidate must remain
opaque or retain only independently valid carriers; a successful decode must
pass the same geometric checks used by `cadmpeg check`.

### TP-02. Legacy Breps emit equal senses in two-member radial rings

**Question.** Which orientation relation must the two coedges of a shared V1
edge have in neutral topology?

**Known.** `LegacyBrepReader` in `legacy.rs` reads the V1 trims, and
`decode::stage_brep` builds their coedges and radial rings.
Final validation at `validate/topology/graphs.rs:174` reports
`two-member radial ring has equal coedge senses` when both incident coedges
carry the same sense. The condition occurs across many decoded V1 Breps and
produces thousands of warnings, rather than an isolated degenerate edge.

**Need.** Establish whether the V1 trim-reversal mapping or the neutral
validator's sense invariant is wrong, then make the decoder and invariant
agree. Add a two-face shared-edge witness that checks face reversal, trim
reversal, coedge sense, and radial order together.

### OF-01. V1 settings records with no typed reading

**Question.** What do the fields of the V1 settings records
`TCODE_ANNOTATION_SETTINGS` (`0x00200001`) and `TCODE_RENDERMESHPARAMS`
(`0x00400020`) mean?

**Known.** openNURBS names both typecodes and reads neither. Both hold document
settings and no object, and each typecode has a `settings.record-not-typed`
loss. An annotation-settings body reads as one `i32`, six `f64`, eight `i32`, a
length-prefixed font face, and one `i32`. A render-mesh body is 80 bytes:
`i32`, `i32`, three `f64`, `i32`, `i32`, three `f64`, and four `i32`. The widths
do not say which setting each field holds.

**Need.** Two witnesses of each record that differ in one known annotation or
render-mesh setting.

### AN-01. Annotation style binding

**Question.** How can a dimension or a text state the style it takes its
appearance from?

**Known.** Text, leader, text-dot, and dimension objects are PMI annotations
(§18.1.1 and §20.3.1 of `rhino_3dm.md`). A modern dimension states its style
UUID as an option, and the style is a native record. A modern dimension or text
states no text height or font, which its style gives. The displayed height is
the style text height multiplied by a dimension scale and by the annotation
scaling of the space. The horizontal direction of a text and its alignment
stay in the native record.

**Need.** State the text height, font, and number format that the style gives,
with the rule that selects the scale in model space, page space, and detail
space.

### AN-02. Unit of a distance scale

**Question.** Where the page unit is not the model unit, is the measurement of
a page-space dimension, after its distance scale, in page units or in model
units?

**Known.** openNURBS multiplies the plane distance by the distance scale
without a unit conversion, and the detail's page-per-model ratio is
dimensionless. The decoder states no nominal length there.

**Need.** The stored value of the distance scale beside the page-per-model
ratio of the detail it measures, in a file whose two units differ.

### AN-03. Annotations with no neutral shape

**Question.** What neutral shape holds the direction of a page-space dimension
that measures its sheet along neither sheet axis, and an annotation of an
instance definition?

**Known.** `along` names a sheet axis or a model direction. An annotation that
is a member of an instance definition is retained and charges
`reference.annotation-not-placed`; the expansion holds the other members.

**Need.** A home for each, or a reason for its absence.

### MS-01. Mesh face topology is reduced during decode

**Question.** How can Rhino quadrilateral and n-gon face identity survive in
neutral tessellation?

**Known.** `mesh.rs:549` triangulates faces into a flat triangle list (`triangulate_faces` at `mesh.rs:707`), and
`decode.rs:3365-3428` (`commit_mesh`) reports every quad through
`mesh.quad-topology-triangulated` and every n-gon through
`mesh.ngon-grouping-dropped`. A mesh with many quads produces one loss per
mesh and no machine-readable relation from the emitted triangles back to the
serialized face. Section 14 currently documents this reduction as the chosen
transfer.

**Need.** Preserve source face grouping for both quads and n-gons, including
the selected quad diagonal, or add a neutral mesh-face carrier that keeps the
original face topology. The loss report alone cannot reconstruct which
triangles belonged to one source face.

### PR-01. Viewport userdata of an application class has no typed owner

**Question.** Which viewport userdata classes state a view property that a
typed CADIR view can hold?

**Known.** `views.rs` frames viewport userdata and reports
`viewport.userdata-dropped` for a class that has no registered reader. The
class and the application UUID identify the owner of the payload. An
application can store any payload, such as an XML document, in its own class.

**Need.** A published payload grammar for each class that states a view
property. A class without one stays opaque with its loss.

### SD-01. SubD content that the neutral cage does not hold

**Question.** Which neutral or native owner holds the SubD content that §17 of
`rhino_3dm.md` lists as having no member of the neutral cage?

**Known.** `subd.rs` names each kind of content that a SubD stores, and each has
its own `object.decode-diagnostic` loss. A reflection is a symmetry of the
neutral cage. The caches are skipped without a loss.

**Need.** A neutral or native member for rotations and other symmetries,
texture mappings and points, face packing, per-face material channels and
colors, component groups, and refined levels.

### CT-01. Hatch fill has no neutral owner

**Question.** Which neutral member holds the fill of a hatch, and the view state
that a detail's view does not state?

**Known.** The boundary loops of a hatch are neutral curves. The fill is a
native feature with its pattern, scale, rotation, base point, gradient, and loop
roles, and `hatch.fill-not-transferred` reports it. CADIR has no member for a
filled region: a presentation draws curves, and a drawing record of a hatch is
`Native`. A detail object is a view of the sheet of its page, with its camera
and scale (§18.3.1 of `rhino_3dm.md`); its border is a linked curve, and the
display mode, layers, and clipping planes of its view record stay native.

**Need.** A neutral filled region with its boundary, pattern, and gradient, and
the view state that a detail's view does not state.

### IN-01. Instance references are retained when expansion is incomplete

**Question.** What neutral occurrence survives when an instance transform,
definition, or definition member cannot be expanded?

**Known.** Under proper rigid transforms, instance expansion preserves
revolution, axis-revolution, sum, and extrusion procedural surfaces
(`place_procedural_surface` in `decode.rs`) and removes links to dropped
procedural carriers via `drop_expansion_links` (`decode.rs:1652`, `2087`).
Remaining instance diagnostics cover non-rigid or non-affine transforms, other
procedural constructions, missing definitions, and undecoded definition
members. `decode.rs:2408-2416` then leaves retained instance-reference records
in `object.family-not-transferred`. The document can lose occurrence structure
even when the definition and exact untransformed carriers remain available.

**Need.** Preserve a typed occurrence and its serialized transform and
definition reference independently of geometry expansion. Expansion failures
must affect only derived placed geometry, not erase the source assembly
relationship.

### PF-01. Rhino decode repeatedly validates the full accumulated model

**Question.** What validation work may one object commit perform as the Rhino
model grows?

**Known.** `decode.rs:637` calls `try_admit_append`, which uses
`AdmittedState` (`crates/cadmpeg-ir/src/validate/admit/incremental.rs`) with
hashed identity lookup (`FastBuildHasher`) to validate independent appended
graphs without re-validating the accumulated document. History records also
bypass full-model re-validation by writing directly into the document.
When an appended graph shares neutral references or touches dirty native
unknowns or annotations, `incremental.rs:177` still falls back to combined
`admit_with_annotations` over the restored candidate. The previously recorded
timing (for an archive of 69 object records, 27 decoded: 8.36 seconds full
check, 0.02 seconds container-only, 4.7 seconds emitted 49 MiB CADIR) predates
these incremental-admission changes.

**Need.** Re-benchmark against the current incremental admission path, avoid
full-model fallback on shared-reference candidates or batch candidates before
commit, and add a scaling benchmark that varies accumulated entity count and
object count with a regression ceiling.

### DR-4065A. Post-2006 `ON_Mesh` and `ON_Layer` fields omitted without a writer-version stamp

**Question.** How can a decoder distinguish the presence of post-2006
`ON_Mesh` tail fields (mapping tag, n-gons, double vertices) and `ON_Layer`
parent-link/expanded fields when an archive omits the writer-version stamp?

**Known.** When `writer_version` is absent (`None`), `mesh.rs:452` drops
trailing post-2006 bytes and `settings.rs:2427` skips reading the layer parent
link and expanded state, each charging `source.writer-stamp-unverified`. The
archive minor version alone does not gate those fields.

**Need.** Compare stamped and unstamped archives across the same minor versions
to verify whether minor-gated framing alone safely distinguishes the present
fields from older layouts without relying on the writer-version stamp.

### DR-4065B. Unresolved material and parent color sources

**Question.** How should the decoder resolve `ColorSource::Material` and
`ColorSource::Parent` for a definition member when building neutral object
colors?

**Known.** OpenNURBS defines both rules: `ON::color_from_material` uses the
diffuse color of the object's render material selected via `MaterialSource`
(`opennurbs_3dm_attributes.h:146-148`); `ON::color_from_parent` copies the
parent attributes' color source and color, and when the parent uses
`ON::color_from_layer` with a valid parent layer index uses the parent layer's
per-viewport color (`opennurbs_3dm_attributes.cpp:2508-2523`). `objects.rs`
does not have the render-material table or parent instance-reference
attributes at attribute-resolution time, so it leaves the object color
unresolved and emits `container.scan-diagnostic`.

**Need.** Pass the resolved material-table diffuse colors and parent
instance-reference attributes into object-color resolution (or keep them
explicitly unresolved when a definition member is inspected outside an
instance placement).

### AN-4065. Dimension style overrides retained without application

**Question.** How are per-dimension style overrides framed and applied to
neutral dimension values and formatting?

**Known.** `dimensions.rs` parses the override envelope matching
`ON_BinaryArchive::Internal_Write3dmDimStyleOverrides`
(`opennurbs_annotationbase.cpp:113-155`: anonymous version-1 chunk, `bool`
presence flag, and when true one `ON_DimStyle` object wrapper) and skips the
override style wrapper. `decode/annotations.rs` checks
`dimension.override_present` and emits `dimension.override-dropped` without
applying the override fields to the projected dimension. Distinct from `AN-01`
(resolving the base style reference), the dimension resolves to its base style
or no style while its per-object overrides stay unapplied.

**Need.** Save a linear and angular dimension referencing the same dimension
style, override one formatting field (for example text height, tolerance, or
unit rounding) on one dimension only, and compare the override payload and its
neutral projection mapping.
