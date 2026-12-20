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

### QA-01. Named construction-plane child CRC admission

**Question.** How does the named-construction-plane owner validate the CRC of
each counted `TCODE_VIEW_CPLANE` child before admitting its typed fields?

**Known.** Section 4.1 defines a CRC-bearing leaf as covering its direct body,
and section 20.4 states that the named-construction-plane list CRC excludes
each complete child while each `TCODE_VIEW_CPLANE` child has its own CRC.
`views.rs:1248-1260` frames each view-list child and calls
`direct_view_child_checksum_warning` (`views.rs:1074`) for
`VIEW_VIEWPORT`, `VIEW_CPLANE`, `VIEW_TARGET`, `VIEW_POSITION`, `VIEW_NAME`,
and `VIEW_WALLPAPER`. The named-construction-plane parser at
`views.rs:1660-1680` frames and parses each `TCODE_VIEW_CPLANE` child at
`views.rs:1674`; that path skips the checksum helper. `container.rs:333-345` validates only the
parent named-plane, named-view, and view lists over their direct ranges
(`Table::new` at `container.rs:204-225`; child enumeration for the direct
ranges at `container.rs:337-344`). OpenNURBS reads each child through
`EndRead3dmChunk` after `BeginRead3dmBigChunk` at
`opennurbs_3dm_settings.cpp:5663-5672`.

**Need.** The owner must validate each child CRC and apply the documented
recoverable integrity-warning or retention policy before transferring the
construction plane.

**Note.** If a child body changes while its child CRC is stale and the parent
list CRC is recomputed over its unchanged direct fields, the current parser
admits the changed `parse_cplane` result into `construction_planes` without an
integrity finding.

### QA-02. Nested anonymous CRC admission

**Question.** Which owner validates each CRC-bearing nested anonymous chunk
before transferring its fields?

**Known.** Section 4.1 gives nested CRC-bearing chunks independent boundaries.
The generic userdata reader checks its header and wrapper ranges at
`objects.rs:555-706` but excludes the anonymous payload child. The user-string
owner at `objects.rs:727` parses the list and each entry without validating
either anonymous chunk. The layer-extension owner at `settings.rs:1121`
likewise parses the outer and per-viewport anonymous chunks without validation.
The shared settings helper (`anonymous_payload`) at `settings.rs:1519` admits
anonymous plugin, earth-anchor, IO-settings, SubD-display, and
settings-attributes children without validating the returned chunk; the shared
presentation helper (`anonymous`) at `presentation.rs:1436` does the same for
material, texture, linetype, dimension-style, and other class-data children.
Source readers close these `TCODE_ANONYMOUS_CHUNK` records with
`EndRead3dmChunk`, including `ON_UserStringList` at
`opennurbs_userdata.cpp:761-820`, `ON__LayerExtensions` at
`opennurbs_layer.cpp:1299-1363`, `1368-1446`, and `1593-1668`, plugin
references at `opennurbs_pluginlist.cpp:50-80` and `117-168`, and settings
children at `opennurbs_3dm_settings.cpp:4178-4261` and `5110-5135`.
The same omission is present in the clipping-plane surface and detail-view
anonymous readers at `surfaces.rs:277-345` and `detail.rs:29-75`, and in the
SubD proxy reader at `subd.rs:299`; their source writers and readers also use
the anonymous chunk API and close the chunk.
By contrast, the rendering-attributes reader now validates each
mapping-channel anonymous chunk at `settings.rs:1997-2002` and emits
`container.integrity-failure` on mismatch, as well as validating the parent
mapping chunk excluding its channels at `settings.rs:2027-2032`.

**Need.** Each registered nested-chunk reader must validate the CRC-bearing
anonymous chunks it admits and route a mismatch through that owner's warning,
drop, or opaque-retention rule.

**Note.** A stale user-string entry CRC can still produce a typed user-string
record, a stale layer-extension entry CRC can still produce a typed
per-viewport setting, and a stale plugin-reference, material-texture,
clipping-plane, detail-view, or SubD-proxy CRC can still produce its typed
child. The generic userdata and parent record checks do not replace the nested
checks because their CRC ranges exclude complete children.

### QA-04. Instance-definition layout selection below archive 50

**Question.** Which packed or anonymous instance-definition layout does an
archive-2, archive-3, or archive-4 record use, and which owner selects it?

**Known.** `rhino_3dm.md` §18 "Instance-definition records are in the
instance-definition table." states that archive versions through 50 use packed
major version 1, minor 6. `rhino_3dm.md` §19.6 "The instance-definition table
record contains the class payload." states the same packed form for archive 50,
and the anonymous V6 form for archives 60 and later. `instances.rs:1180-1181`
selects the packed layout only when the archive is 50, or when the archive is
60 and the first class-data byte is not zero. An archive-2, archive-3, or
archive-4 record therefore goes to the anonymous reader (`parse_v6`) at
`instances.rs:850`.
OpenNURBS selects the packed reader for every archive version through 50 at
`opennurbs_instance.cpp:2304-2331`, and its writer selects the packed writer
under the same rule at `opennurbs_instance.cpp:2294-2302`.

**Need.** The owner must state the archive band that selects each layout, and
the specification must state the same band. If archives 2 through 4 stay
outside typed decoding, the specification must state that boundary in place of
the packed rule.

**Note.** With the current rule, each archive-2, archive-3, and archive-4
instance definition fails its framing check at the anonymous reader, becomes an
opaque record with the retained-definition diagnostic, and supplies no
definition for the instance references that name it.

### QA-05. Archive OpenNURBS version gates that owners do not apply

**Question.** Which record owners must read the archive OpenNURBS version
before they frame or default their fields, and what does each gate change?

**Known.** The scan decodes the archive OpenNURBS version as the writer
version. Four owners apply it: `objects.rs:28`, `settings.rs:2177`,
`brep.rs:1570`, and `mesh.rs:346`. Three owners do not apply a source gate that
uses the same value. `presentation.rs:3327-3334` reads three arrow-block UUIDs
after the arrow types for every dimension-style minor, and `rhino_3dm.md` §20.3
"3 × UUID arrow block IDs" states the same field. The source reader stops
before those UUIDs when the minor is 0, the archive is 60, and the archive
OpenNURBS version is at most 2348833437, at
`opennurbs_dimensionstyle.cpp:2880-2913`. `settings.rs:1607-1632` admits the
earth latitude, longitude, and elevation as decoded; the source reader replaces
all three with the unset values when the minor is below 2, the three values are
zero, and the archive OpenNURBS version is at most 2348834428, at
`opennurbs_3dm_settings.cpp:4194-4206`. `dimensions.rs:616-620` and
`annotations.rs:244-247` select the direct packed legacy annotation form from
the archive version alone, and `rhino_3dm.md` §18.1 "For archive versions 2
through 4, the linear, radial, and angular class data" states the same rule;
the source reader also requires an archive OpenNURBS version of at least
200710180, at `opennurbs_internal_V2_annotation.cpp:1062`.

**Need.** Each owner must state whether its source gate applies to the archive
bands the codec decodes, and the specification must carry the same rule. An
owner that does not apply a gate needs the source citation that supports that
result.

**Note.** Without the dimension-style gate, an archive-60 record that has no
arrow-block UUIDs exhausts its bounded body, becomes an opaque record with a
presentation loss, and each dimension that names the style loses it. Without
the earth-anchor gate, an unset anchor enters native data as latitude 0,
longitude 0, and elevation 0, which is a valid position. The legacy annotation
gate has no effect now because `container.rs:1190-1194` refuses raw archive
value 5.

### QA-06. Material class-data form discriminator

**Question.** Which value selects the packed-`2.0` wrapper form or the direct
anonymous form of a material class-data payload, and for which archive
versions does each form occur?

**Known.** `rhino_3dm.md` §20.2 "For archive versions 4, 5, and 50, the
class-data payload begins with packed" gives the archive version as the
discriminator and names archives 4, 5, and 50. The OpenNURBS writer agrees with
that band, because it emits the packed form when the archive version is above 3
and below 60 (`opennurbs_material.cpp:130-133,321-337`). The OpenNURBS reader
is wider: it also reads the packed form for archives 60 and later when the
archive OpenNURBS version is below 2348833910
(`opennurbs_material.cpp:222-232`). `presentation.rs:2471-2485` does not use the
archive version. It selects the anonymous form when the first class-data byte
is zero and the packed form for any other first byte, and rejects a first byte
other than `0x20` in the packed branch.

**Need.** The specification and the owner must state the same discriminator. If
the first class-data byte is the intended discriminator, the specification must
state that rule and the byte values that select each form, together with the
archive bands in which each form occurs.

**Note.** A material record in an archive-60, archive-70, or archive-80 file
whose archive OpenNURBS version is below 2348833910 has the packed form. The
specification does not admit that record, while the owner accepts it through
the first-byte test. The obsolete transparent-color substitution is bound to
the same branch, so the two rules must select the same records.

### QA-07. Declared archive OpenNURBS version in written archives

**Question.** Which archive OpenNURBS version value must a written 3DM archive
declare, and how is that value obtained?

**Known.** `rhino_3dm.md` §6.3 "| writer version" gives `0xa0000026` as the
typecode of the writer-version record, and `settings.rs:36`,
`container.rs:77`, and `writer.rs:76` all hold that same value as a typecode.
`writer.rs:77` holds `0xa000_0026` again as `OPENNURBS_WRITER_VERSION`, and
writes it as the declared archive OpenNURBS version. A
reader therefore obtains 2684354598. Decoded under the source version-number
rule at `opennurbs_version_number.cpp:81-113`, that value is major 16, dated
9 January 2000. No OpenNURBS release has that number. `settings.rs:2674-2676`
stores the value as the writer version, and the owners at `objects.rs:28`,
`settings.rs:2177`, `brep.rs:1570`, `mesh.rs:346`, `chunks.rs:31`, and
`presentation.rs:1924-1929` compare it against source thresholds.

**Need.** The writer must declare a version it can support, and the
specification must state which value a written archive carries and why. The
same change must confirm the record layouts that the value selects.

**Note.** The written records are read back with the current-generation rules
only because the declared value is above every threshold the owners compare
against. Two of those selections change the record layout, not a repair: the
object-attributes reader selects the item-coded form only at or above
200712190 (`opennurbs_3dm_attributes.cpp:925-929`), and the mesh reader
expects the mapping tag only at or above 200606010
(`opennurbs_mesh.cpp:2692`). A corrected value must stay above both.

### QA-08. Legacy major-2 Brep vertices for an edge with no trim

**Question.** What vertex identity does a legacy major-2 Brep edge with no
trim receive, and what does the transfer record for it?

**Known.** `rhino_3dm.md` §15.0 "Major-2 has no serialized vertex table."
states that an edge with no trim uses its C3 endpoints as independent vertex
positions. `brep.rs:1056-1076` does not keep them independent: `legacy_vertex`
at `brep.rs:1762` (`legacy_vertex`) returns an existing vertex when its stored point is
exactly equal to the new point, so two such edges share a vertex and
`brep.rs:1078-1097` then averages their endpoints. The source reader creates
one edge for each C3 curve at `opennurbs_brep_io.cpp:1239-1244`, but builds
vertices only from loop rings at `opennurbs_brep.cpp:5994-6006`; an edge with
no trim keeps the `ON_BrepEdge` initial vertex indices of `-1`
(`opennurbs_brep.cpp:158-171`). The transfer emits no loss for the added
vertices.

**Need.** The owner must state the vertex identity rule for a trimless legacy
edge, the specification must state the same rule, and the added vertices need
a named loss or finding because the source admits none.

**Note.** Exact floating-point equality is the current identity test. Two
trimless edges whose endpoints differ by one unit in the last place receive
separate vertices, and a trimless edge whose two C3 endpoints are exactly
equal collapses to one vertex used twice. Each result changes the vertex
count, the averaged vertex position, and the vertex tolerance that §15.0
derives from that position.

### QA-09. Brep solid-cache reset threshold

**Question.** Which archive OpenNURBS version values make the serialized Brep
`m_is_solid` cache unusable, and does any source reader discard it?

**Known.** `rhino_3dm.md` §15.5 "For minor at least 2, the writer copies the
Brep" states that the source reader resets the value to 0 when the archive
OpenNURBS writer version is before 2 October 2002.
`brep.rs:850,874` puts that rule in code: `SOLID_FLAG_WRITER_VERSION` is
`200_210_020`, and `serialized_body_kind` keeps the stored value when the
writer version is absent or at least `200_210_020`. The source literal is not
that value. `opennurbs_brep_io.cpp:1134-1137` reads
`ArchiveOpenNURBSVersion() < 20021002`, which is eight digits, while every
archive value in the year-month-day form has nine digits and starts at
200012210 (`opennurbs_version_number.cpp:167-174`). The source condition is
therefore false for every such archive, and the source reader keeps the stored
value in each of them.

**Need.** The owner and the specification must state the reset rule that the
source applies, or state that the codec deliberately departs from the source
literal and name the evidence for the departure.

**Note.** A Brep in an archive whose writer version is between 200012210 and
200210019 has a minor at least 2 record whose `m_is_solid` the source keeps and
the codec discards. When that stored value is 1 or 2 and the topology does not
close, the neutral `BodyKind` becomes a sheet where the source is solid. The
codec emits `topology.body-kind-gauge-substituted` when the writer stamp is
absent (`brep.rs:837-845`), but has no diagnostic when the stamp is below
`200_210_020`.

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

### QA-11. Gradient userdata duplicate arbitration

**Question.** Does the first serialized matching gradient userdata item own
the hatch gradient when that item is malformed, or may a later duplicate
supply the typed value?

**Known.** Section 7.2 "An object accepts one userdata item" states that
attachment rejects a duplicate item UUID, the first serialized item owns
object state, and attached built-in extension readers use the first serialized
matching item. The gradient rule in section 18.2 "If a registered gradient
userdata item" states that a malformed registered gradient omits the typed
parameter and retains the object record. `hatch.rs:306-333` instead parses
every matching class UUID and stores the first gradient that parses. The
integration tests cover one valid item and one malformed item separately; they
do not cover a malformed first item followed by a valid duplicate.

**Need.** An OpenNURBS attachment or read witness containing duplicate
`ON_GradientColorData` item UUIDs, including the result when the first payload
is malformed. The owner, specification, and a duplicate-order test must then
state the same arbitration and diagnostic rule.

**Conflict.** If a file contains a malformed matching gradient followed by a
valid duplicate, the specification withholds the gradient because the first
item owns the state, while the codec admits the later duplicate as typed
native data. Reversing the two records admits the same valid gradient, so the
current gate does not enforce serialized ownership.

**Note.** The obsolete V5 hatch extension is not a counterexample. It is
consumed after reading and section 18.2 "The obsolete hatch extension is
consumed after reading" explicitly gives that class a last-valid-record
side-effect rule.

### QA-12. Shipped-guess paths lack discriminating witnesses

**Question.** Which tests fail when the shipped selection and version-gate
rules named by QA-04 through QA-09 and QA-11 choose the wrong branch?

**Known.** The current tests exercise archive-2 framing, current instance
definitions, individual valid and malformed gradient carriers, current earth
anchors, and current material forms. No test contains an archive-2 through
archive-4 packed instance definition, an archive-60 dimension style below the
arrow-block writer threshold, a zero-valued old-writer earth anchor, an
archive-60-or-later old-writer packed material, a trimless legacy major-2 Brep
edge, a Brep solid cache on either side of the disputed threshold, or a
malformed-first duplicate gradient sequence. The source tree contains no test
literal for thresholds `2348833437`, `2348834428`, or `2348833910`.
`brep.rs:3478-3530` (`serialized_solid_state_uses_valid_values_and_topology_fallback`)
now exercises `200_210_020` and `200_210_019` on `serialized_body_kind`, but
uses synthetic enum values rather than an independent archive witness. Writer
round-trip tests accept the writer-version value emitted by
the same implementation and therefore do not independently establish QA-07.

**Need.** One independent or source-derived witness per branch boundary named
above, plus a test that asserts the specification-owned result. The writer
version needs a value obtained independently of the codec constant. Each test
must fail under the current disputed rule before that rule is changed.

**Note.** The existing tests establish local framing and ordinary transfers;
they do not close the selection questions because none supplies the competing
candidate or boundary value that makes the arbitration observable.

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

### QA-13. Instance-definition record CRC coverage

**Question.** Which direct byte ranges does a
`TCODE_INSTANCE_DEFINITION_RECORD` CRC cover?

**Known.** The record is a CRC-bearing table record whose body contains a
complete nested OpenNURBS class chunk. OpenNURBS writes that child between
`BeginWrite3dmChunk(TCODE_INSTANCE_DEFINITION_RECORD, 0)` and
`EndWrite3dmChunk()` at
`opennurbs_archive.cpp:11778-11791`. Section 4.1
excludes complete nested chunks from a container CRC. The class-owning
table-record branch in `container.rs:474-495` supplies an empty direct range,
and it includes `TCODE_INSTANCE_DEFINITION_RECORD` at `container.rs:486`, so
the record CRC covers only the empty direct range and excludes the nested
class chunk.

**Need.** A witness whose nested class chunk is nonempty and whose record CRC
is the CRC of its empty direct range.

### QA-14. Failed candidate admission leaves native-record links behind

**Question.** What state can a failed Rhino candidate admission change?

**Known.** `decode.rs:620-669` stages each candidate in a separate `CadIr`
with a sparse annotation transaction and commits it through
`try_admit_append`, appending source links (`append_link` at `decode.rs:561`)
after admission. During instance expansion, `drop_expansion_links`
(`decode.rs:1652`, called at `decode.rs:2087`) removes links to omitted
procedural carriers. The open half is whether any other rejected candidate or
history projection can leave an object record linked to a rolled-back entity
and surface as a `native_links` error at final validation.

**Need.** Candidate admission must be atomic across the model, annotations,
and native unknown records. A failure witness must assert that both the staged
entity and every link to it are absent after rollback.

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

**Known.** The V1 path appends legacy Breps directly at
`legacy.rs:2107-2444` and never applies the Rhino candidate-admission gate.
The object path commits Brep drafts at `decode.rs:3320-3405`. Returned models
from both paths can fail final geometric consistency: edge curves miss their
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

**Known.** `legacy.rs:1382-1770` builds V1 edges, coedges, and radial rings.
Final validation at `validate/topology/graphs.rs:174` reports
`two-member radial ring has equal coedge senses` when both incident coedges
carry the same sense. The condition occurs across many decoded V1 Breps and
produces thousands of warnings, rather than an isolated degenerate edge.

**Need.** Establish whether the V1 trim-reversal mapping or the neutral
validator's sense invariant is wrong, then make the decoder and invariant
agree. Add a two-face shared-edge witness that checks face reversal, trim
reversal, coedge sense, and radial order together.

### BR-02. Invalid face surface slots discard complete Brep topology

**Question.** What can transfer when a Brep face references a surface slot
that the current reader does not admit?

**Known.** `brep.rs:738-744` rejects the complete raw topology when
`face.surface` does not identify a typed surface slot. `decode.rs:3406-3428`
then retains decoded child curves, surfaces, or mesh caches but discards the
body, regions, shells, faces, loops, edges, coedges, vertices, points, and
pcurves. The resulting `topology.brep-fallback` loss has occurred repeatedly
for otherwise readable Breps.

**Need.** Determine whether the rejected indexes use an unhandled serialized
slot form or genuinely reference absent data. Admit the correct slot grammar
when present. When the source reference is absent, retain the complete Brep
record and expose only carriers whose identity does not imply discarded
topology.

### BR-03. Valid Brep not-solid cache value is reported as invalid

**Question.** Which values are valid for the serialized Brep `m_is_solid`
cache?

**Known.** OpenNURBS defines `0` as unset, `1` as outward solid, `2` as inward
solid, and `3` as not solid at `opennurbs_brep.cpp:6977-6996`.
`brep.rs:394-401` (`RawSolidFlag::parse`) accepts only `0..=2` and reports
value `3` as `OutOfRange`, emitting `container.enumeration-value-degraded` at
`brep.rs:981-988`.

**Need.** Accept all four source-defined values and map value `3` to the
documented non-solid result. Add a witness for each cache value and for a value
outside the source-defined range.

### OF-01. Built-in object families remain opaque

**Question.** Which current built-in Rhino object classes must have a typed
geometry or annotation transfer?

**Known.** `decode.rs:766-836` dispatches classes through the current family
predicates (`decode_geometry` supported-class chain), while
`decode.rs:2407-2416` groups every object that remains in the retained state
under `object.family-not-transferred`. Current built-in records
that reach that state include
obsolete V2 annotation arrows, instance references, the legacy `TL_Brep` alias, and
ordinary `ON_Point`, `ON_LineCurve`, and `ON_ArcCurve` records. The V1 path
also retains flat geometry typecodes `0x80400025`, `0x02000014`, `0x02000013`,
`0x00400020`, `0x00200001`, `0x0200000f`, `0x00400010`, and `0x00800001`
without neutral geometry. Some nonempty documents consequently produce no
neutral geometry.

**Need.** Inventory each listed UUID and V1 typecode against its source class,
then distinguish an unsupported dispatch from a failed supported decode and
add the missing typed reader or repair the failing reader. Ordinary point,
line, arc, and Brep aliases must reach their owning geometry decoder and leave
the retained state for every valid versioned payload.

### AN-01. Annotation style binding

**Question.** How can a dimension or a text state the style it takes its
appearance from?

**Known.** Text, leader, text-dot, and dimension objects are PMI annotations
(§18.1.1 and §20.3.1 of `rhino_3dm.md`). A dimension states its style
reference as an option, and `dimension.style-unresolved` charges a modern
style reference. A modern text states no text height or font, which its style
gives. The horizontal direction of a text and its alignment stay in the native
record.

**Need.** Close dimension-style references against every versioned
dimension-style table grammar, and state the text height, font, and number
format that the style gives.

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
that measures its sheet along neither sheet axis, a V2 annotation arrow, and an annotation of an instance definition?

**Known.** `along` names a sheet axis or a model direction. A leader path needs a plane,
and an arrow is two points in space. An annotation that is a member of an
instance definition is retained.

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

### PR-01. Presentation and viewport records have no typed owner

**Question.** Which V1 presentation records and viewport userdata fields can
enter typed CADIR presentation?

**Known.** `legacy.rs:58-59` declares V1 presentation typecodes
`0x02000005` (`TCODE_NAMED_VIEW`) and `0x02000006` (`TCODE_VIEWPORT`), which
remain opaque records. `views.rs:1374-1420` frames
viewport userdata and reports `viewport.userdata-dropped` when its content has
no typed CADIR owner. Current documents therefore lose view- and
presentation-specific behavior even when the records are bounded and readable.

**Need.** Identify the fields owned by these records and map each field to a
typed presentation or view carrier. Keep only genuinely application-owned
suffixes opaque, with a field-specific loss rather than dropping the complete
readable record semantically.

### SD-01. SubD cache, texture, symmetry, and packing metadata is untyped

**Question.** Which serialized SubD metadata must remain associated with a
typed neutral SubD surface?

**Known.** `decode.rs:2187-2189` commits the SubD surface but reduces cache,
texture, symmetry, or packing state to an `object.decode-diagnostic` warning.
The neutral SubD has no typed representation of those fields and the generic
diagnostic does not identify which individual metadata channels were omitted.

**Need.** Map each source-defined SubD metadata channel to a typed neutral or
native field and emit a field-specific loss for any channel that still has no
owner. Cache data that is only derived acceleration state must be distinguished
from symmetry and packing data that changes editing or parameterization.

### CT-01. Hatch fill is passthrough only

**Question.** Which hatch and detail-view semantics are represented by the
neutral model?

**Known.** `decode.rs:994-1122` transfers hatch boundary curves and records
the fill as native passthrough (`HatchFillNotTransferred` at `decode.rs:1121`). A detail object is a view of the sheet of its
page, with its camera and scale (§18.3.1 of `rhino_3dm.md`); its border is a
linked curve, and the display mode, layers, and clipping planes of its view
record stay native.

**Need.** Add typed hatch pattern, scale, rotation, base point, gradient, and
loop-role state, and the view state that a detail's view does not state.

### IN-01. Instance references are retained when expansion is incomplete

**Question.** What neutral occurrence survives when an instance transform,
definition, or definition member cannot be expanded?

**Known.** Under proper rigid transforms, instance expansion now preserves
revolution, axis-revolution, and sum procedural surfaces (`decode.rs:2047`,
`5945`) and removes links to dropped procedural carriers via
`drop_expansion_links` (`decode.rs:1652`, `2087`). Remaining instance
diagnostics cover non-rigid or non-affine transforms, other procedural
constructions, missing definitions, and undecoded definition members.
`decode.rs:2408-2416` then leaves retained instance-reference records in
`object.family-not-transferred`. The document can lose occurrence structure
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

### BR-4065. `ON_Mesh` minor-5 tri-state flags outside `0..=2`

**Question.** Which values are valid for the three `u8` tri-state flag bytes
in a major-3, minor-5-or-later `ON_Mesh` post-2006 tail, and what semantics do
values above `2` carry?

**Known.** `mesh.rs:348-361` reads three consecutive `u8` bytes after the
mapping tag when `major == 3`, `minor >= 5`, and the archive writer version is
at least `200_606_010`. Any byte value greater than `2` appends
`invalid mesh tri-state flag retained` to `object.decode-diagnostic` without
typing the flags or rejecting the mesh. Valid `.3dm` files frequently store
bytes above `2` at these positions.

**Need.** Confirm whether these three bytes encode signed values (for example
`-1` stored as `0xff`), packed bitfields, or an offset table rather than three
unsigned `0..=2` tri-states, by saving meshes with each orientation/validity
flag toggled and comparing the three bytes.

### BR-4065A. Brep faces whose first serialized loop is not `Outer`

**Question.** What neutral loop topology applies when a serialized `ON_BrepFace`
lists a loop of a type other than `Outer` at index `0`?

**Known.** `brep.rs:745-754` checks `raw.loops[*outer].loop_type != RawLoopKind::Outer`
and rejects the complete Brep topology with `topology.brep-fallback`
(`face first loop is not outer`), retaining only decoded child carriers.
Distinct from `BR-02` (invalid face surface slot), saved Breps can list an
inner, slit, curve-on-surface, or unknown loop first.

**Need.** Save a valid trimmed Brep with multiple loops where the outer loop is
not at index `0`, or isolate a Brep whose first loop is `Inner`/`Slit`/
`Unknown`, and determine whether loop-array order is non-authoritative or
whether the face is invalid in OpenNURBS.

### DR-4065. Redundant `ON_InstanceDefinition` unit-detail fields contradicting the unit code

**Question.** Which unit field is authoritative when an `ON_InstanceDefinition`
unit-detail anonymous chunk stores a standard unit code (`unit != 11`) paired
with a nonempty `custom_name` or a `meters_per_unit` value that disagrees with
that unit code?

**Known.** `instances.rs:446-474` reads `unit: u32`, `meters_per_unit: f64`,
and `custom_name` (UTF-16 string) from the anonymous unit-detail chunk. When
`unit != 11` and either `custom_name` is nonempty or the standard scale for
`unit` differs from `meters_per_unit`, the decoder emits
`container.redundant-field-repaired` and retains both `meters_per_unit` and
`custom_name` verbatim.

**Need.** Save a linked instance definition with a standard unit, change its
unit system and custom name independently, and check which field OpenNURBS
prefers when reopening the block with a mismatched `meters_per_unit` or
nonempty `custom_name`.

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

### DR-4065B. Unresolved material and parent color sources and nil object UUIDs

**Question.** Which color value applies when an object's `ColorSource` is
`Material` or `Parent` (for a definition member), and how should object
identity behave when an object record stores a nil UUID?

**Known.** `objects.rs:1660-1670` leaves object color unresolved (`None`) and
emits `container.scan-diagnostic` when `color_selector` is
`ColorSource::Material`, or when `ColorSource::Parent` appears on a
definition member. Saved archives also contain object records with the nil
object UUID, which emit `container.scan-diagnostic`.

**Need.** Confirm the precedence chain for `ColorSource::Material` (material
diffuse vs display color) and `ColorSource::Parent` on definition members,
and define the neutral identity rule for objects serialized with a nil UUID.

### AN-4065. Dimension style overrides retained without application

**Question.** How are per-dimension style overrides framed and applied to
neutral dimension values and formatting?

**Known.** `decode/annotations.rs:353-360` checks `dimension.override_present`
and emits `dimension.override-dropped` without applying the override fields to
the projected dimension. Distinct from `AN-01` (resolving the base style
reference), the dimension resolves to its base style or no style while its
per-object overrides stay unapplied.

**Need.** Save a linear and angular dimension referencing the same dimension
style, override one formatting field (for example text height, tolerance, or
unit rounding) on one dimension only, and compare the override payload and its
neutral projection mapping.
