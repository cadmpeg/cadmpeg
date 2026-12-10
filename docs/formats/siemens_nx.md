# Siemens NX `.prt` (SPLMSSTR or CFB + Parasolid): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

---

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/nx.md`](../layouts/nx.md), generated from `docs/layouts/nx.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Format overview

`.prt` is the native part format of Siemens NX. NX uses either the **SPLMSSTR** (Siemens PLM Software Master Storage) hierarchical name-to-stream container or a Compound File Binary envelope. Geometry uses Parasolid neutral-binary streams. SPLMSSTR geometry members are zlib-compressed; the legacy CFB `UG_PART/UG_PART` stream stores clear Parasolid sections.

**Part and assembly storage.** A part stores geometry as Parasolid partition and deltas stream pairs. An assembly stores child part names and paths in `EXTREFSTREAM`.

**Byte order and units (global):**

- SPLMSSTR and UG_PART table fields are **little-endian**.
- Parasolid neutral-binary payload fields are **big-endian**.
- Parasolid geometric doubles are in **meters**; model geometry is conventionally millimeters (×1000).
- The Parasolid null reference value is `1`.
- Parasolid xmt indices are **stream-scoped**; the cross-stream merge key is `(stream_index, node_type, xmt_index)`.

---

## 2. SPLMSSTR container

```text
0x00..0x07   ASCII "SPLMSSTR"
0x08         version tag, constant 0x06
0x09..0x0b   file-specific uint24 LE (correlates with file complexity, not footer offset)
0x0c..0x0f   constant 0x00000000
0x10         constant 0x00
0x11..0x16   FOOTER offset, 48-bit LE (points into the FOOTER region near EOF)
0x17..0x18   two unassigned bytes (the parser skips them)
0x19..0x1e   ASCII "HEADER"
0x1f..0x22   entry_count:u32 LE
0x23..       exactly entry_count directory entries
```

The HEADER directory is `HEADER, entry_count:u32 LE`, followed by exactly
`entry_count` directory entries. The FOOTER offset addresses
`FOOTER, entry_count:u32 LE`, followed by exactly `entry_count` directory
entries and one terminal four-byte fingerprint ending at the file boundary.
An entry is `name_len:u32 LE, ASCII path[name_len], payload[16]`; the path
begins `/Root` and has length 6 through 128. A file payload is
`file_offset:u64 LE, size:u64 LE`, with nonzero size and a range ending no
later than the FOOTER offset. Other payloads remain exact opaque bytes. Entry
framing is contiguous; invalid framing rejects the complete containing
directory without bytewise recovery.

A FOOTER offset of `0xffffffffffff` states that the file has no FOOTER region.
The HEADER directory is then the complete directory, a file range ends no later
than the file boundary, and the file has no fingerprint.

The four-byte FOOTER fingerprint is retained exactly. The `/Root/` sentinel
node carries UUID `611ec9b3-fa60-d111-8ad9-0800362fb302` across files.

NX XML streams contain one UTF-8 XML document and may carry one terminal `00`
byte after the document. An embedded `00` or multiple terminal `00` bytes
invalidate the stream atomically.

`/Root/part/arrangements` has an `Arrangements` root. Each `Arrangement` child
has a nonempty `Name` and a `Default` value of `YES` or `NO`. At most one child
is default, and child names are unique. Child order is configuration order. The canonical arrangements and
part-attribute paths each occur at most once; a repeated path rejects that typed
XML table atomically.

A unique part-owned `NX_Arrangement` string attribute names the active
configuration when its value equals the unique `Default="YES"` arrangement
name. The two declarations form one active-configuration identity relation.
Arrangement identity and active-name agreement do not provide body membership.
Arrangement state belongs to assembly component occurrences. The XML supplies
no component suppression or controlling-expression relation.
An absent declaration, duplicate declaration, multiple defaults, type mismatch,
or unequal name does not form the relation.

No field with an assigned role states the suppression of a feature operation.
That a feature produces a current body, or that a feature which produces one
depends on it, does not state that the feature is not suppressed. A feature has
no suppression state in the decoded history.

NX expressions and their evaluated parameters belong to the part's current
parameter graph. Arrangements do not select parameter-value maps or parameter
overrides. A component suppression expression refers to that global graph.
The current feature history does not assign arrangement-local feature
definitions, dependencies, outputs, or suppression states.

The canonical `/Root/UG_PART/UG_PART` payload begins with a segment index of
12-byte little-endian rows:

```text
type_code:u32  subtype_code:u32  value:u32
```

Row ordinal 1 has `type_code = 1`, `subtype_code = 1`, and a `value` equal to
the payload-relative byte offset immediately after the index. Complete rows
occupy the declared region from offset zero; zero to eleven trailing bytes fill
the remainder when that offset is not divisible by twelve. Row order and all
three words are significant.

A segment-index word can point to a compressed-stream wrapper. The common
prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. The length counts the
complete zlib member, excluding its wrapper. The member starts after the fixed
header and any extension. Its complete range lies inside the UG_PART payload.

Marker `0x80000000 | extension_length` has an eight-byte fixed header and uses
the low 30 bits as the extension length. Exact marker `0xa0000000` instead has
a sixteen-byte fixed header, `duplicate_byte_len:u32 LE` at `+8`, and
`zero:u32 LE` at `+12`. Its duplicate length equals `compressed_byte_len`, its
zero word is zero, and it has no extension.

Marker `0xc0000000 | extension_length` uses the low 30 bits as the extension
length. Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` select
the fixed header. Code 37 and version 4 select 33 bytes, with `zero:u32 LE` at
`+14` equal to zero and bytes `+18..+32` opaque. Code 45 and version 5 select
45 bytes, with `duplicate_byte_len:u32 LE` at `+14` equal to
`compressed_byte_len` and bytes `+18..+44` opaque. The extension may contain a
Parasolid text header.

Code 61 and version 4 select 57 bytes. The `zero:u32 LE` at `+14` equals zero.
Bytes `+18..+56` are opaque.

The computed position is a candidate member start. A wrapper resolves only when
that position begins a checksum-valid zlib stream that consumes exactly
`compressed_byte_len` bytes. A position without a zlib header stays unresolved;
it does not select a nearby member. The containing row ordinal and word position
preserve the wrapper's segment order.

When the canonical segment index is present, its validated wrapper words are
the preferred compressed-stream directory. Unique physical members are ordered
by the first wrapper that addresses them in row and word order; additional
words addressing the same zlib header remain additional links to that member.
Words addressing one member with different compressed lengths reject the
indexed stream directory. Distinct indexed members have disjoint compressed
extents; overlap rejects the directory. Supplemental members cannot overlap
indexed members.
An unindexed member is admitted only when its inflated bytes contain a complete
Parasolid structural record or, for a Deltas stream, a complete sequentially
owned partition prefix. Supplemental members are read in
physical order. Each enters the roster before the first existing member with
a greater file offset, or at the end if none exists. Indexed members keep their
relative row and word order. For a primary partition or plain stream, the counted header selects
base schema 11004 or 13006 and a sequential schema walk owns each complete
record. Any owned record admits the stream, including standalone geometry
without topology. An unsupported header or an incomplete first record does
not admit it. Bytes inside a field are never searched for replacement record
starts. A text-only unindexed payload is not admitted as a body stream.
When an indexed wrapper target begins with a standards-conforming zlib header,
failure to reach its checksum-validated stream end exactly
`compressed_byte_len` bytes later rejects the indexed stream directory atomically.

A partition or plain cached-body wrapper word begins a five-word segment tuple.
The following word is zero, the next two words are object-index aliases naming
the same body image, and the final word is the stream role. Either body alias
may occur in feature-history primary-body and Boolean operand fields. The tuple
can cross a 12-byte row boundary. The body-image binding is valid only when the
wrapper word resolves to the exact compressed stream position and both aliases
are non-zero.

A primary feature body field in the object namespace reuses a segment body
image when its index equals either alias of exactly one partition or plain
cached-body tuple. The relation retains the primary field and segment binding
identities; those records retain the operation, stream classification and
ordinal, indices, and token offsets. A field resolved to an offset-store block
can reuse a segment image only under the exact unique alias join defined for
offset-store body fields. No relation transfers when an object-namespace index
matches zero or multiple segment bindings.

A primary field with one complete offset-store data-block use in its operation's
unique input store is owned by that offset-store namespace. A coincident segment
alias does not override that field relation. A field uses the segment namespace
when its exact field-to-segment binding is retained; that explicit bridge owns
the field when both the offset-store and segment relations are present. A
missing, duplicate, partial, or cross-store relation leaves the field in its
native namespace and does not use integer equality as a cross-store identity.

A deltas stream applies to the nearest preceding partition stream in segment
order with the same Parasolid schema token. Non-history compressed streams do
not break this relation. A later partition begins a distinct body-history unit;
a deltas stream does not cross an intervening equal-schema partition.

A segment-index word can also point directly to an OM section signature, or to
`c0 d1 f1 ed` followed immediately by that signature. The latter form has a
four-byte separator. The row ordinal and word position order the pointed OM
section relative to the compressed stream wrappers in the same segment index.

Linked OM registries define their schema role by exact declarations:
`UGS::Solid::Topol` marks the model store, `UGS::FEATURE_RECORD` marks feature
history, `UGS::EXP_expression` marks expressions, and `UGS::OCC_instance` marks
assembly. `UGS::OM::SaveAuditTrail` marks audit data when no specialized marker is
present. Exactly one specialized marker assigns its role. A registry with no
specialized marker and the audit marker assigns `audit_trail`; a registry with
no marker assigns `other`. More than one specialized marker assigns
`ambiguous`; no role-specific extractor consumes that section.

A size-framed OM section can identify its internal record area with a
section-relative little-endian pointer after its type registry. The pointer is
valid only when it is the unique `u32 LE` word whose target is forward from the
pointer, remains inside the same size-framed section, and begins with three
`u32 LE` control words followed by `04|05 01 text_length:u8 "NX " product_text
00`. When this pointer exists, the field registry ends at the pointer word;
every length-framed `m_` declaration before it belongs to that registry. The
pointed record area extends to the size-framed section boundary.
Legacy feature-history sections use the same section boundary and operation
headers with a legacy record-area pointer form. The section must declare
`UGS::FEATURE_RECORD`. A unique five-byte lane `01 relative:u32 LE` identifies
the pointer; the record-area control prefix begins at
`section_offset + relative + 1`. It contains three `u32 LE` control words,
followed by `01 text_length:u8 "NX " product_text 00`, and extends to the
size-framed section boundary. The legacy product frame is selected only for a
feature-history section and does not change the modern product-frame grammar.
Feature-history sections are traversed in ascending physical section-offset
order. Multiple validated segment-index links to one section identify one
semantic feature-history section; the complete segment-link set remains raw
container linkage. Operations within a section retain record order.
Within a feature-history record area, an operation header is encoded as the
marker `80 cd 01 04 01, shifted-f64, ff ff`, four object-index slots, then
an optional `03 length:u8 name 00` label frame. The shifted binary64 value is
finite and uses the common shifted-IEEE encoding. An index below 128 is one byte. Values
through 4095 use `80..8f low:u8` and decode as `(prefix - 80) * 256 + low`.
Larger values use `90 value:u16 BE`; `ff` is null. The four slots retain their
decoded values and exact serialized tokens. When present, `name` contains printable
ASCII bytes and `length = name_length + 2`.
Each non-null header slot addresses the zero-based entity-record ordinal in the
offset-only OM store. The addressed record retains its external index boundary
as the operation's ordered input block. The input binding retains the exact
object-index token and its offset. A slot binds only when exactly one offset-only
store contains that ordinal.
Within the feature-history namespace, a non-null slot contributes the unique
content-backed identity of its addressed offset-store column block. The
record-order-independent ordered tuple of those block identities and the
literal `null` slots is an operation identity witness when every non-null slot
resolves uniquely and no other operation has the same tuple. An all-null tuple,
an unresolved or duplicate block identity, or a duplicated tuple has no
operation identity witness. This witness identifies the operation header only;
it does not replace the ordinal slot, or assign a body, operand, input, output,
or other semantic role.
Input bindings from two or more distinct operation headers form an identity
group when they resolve to the same bounded data block. Group members retain
their input-binding identity, operation-label identity, header slot, and
object-index token offset in ascending token-offset order. Repeated slots from
only one operation do not form a group. The group assigns no direction or
semantic role between its operations.
All resolved bindings from one operation to one exact numeric expression form
one parameter-use relation. Binding identities and source offsets remain in
ascending source-offset order. Multiple input slots may witness the same use;
they do not create multiple operation-expression relations.

The fixed marker begins an operation record. Without a complete family-specific
boundary, the record extends through the byte before the next validated
operation marker; the final record extends through the feature-history
record-area boundary. The complete `MOVE_FACE`, `CYLINDER`, and `MOVE_OBJECT` cores below supply
family-specific boundaries and exclude following registry-selected object lanes. The four object-index slots are part
of the header. A complete `03` label frame after those slots labels the record.
A validated header without that frame is an unlabeled operation record and
still bounds both adjacent records. Its payload begins after the fourth header
slot and extends through its record boundary. The record retains the four
header slots, their token offsets, complete record and payload bounds and
digests, and source offsets. Body-write frames in this payload belong to the
unlabeled record and use the same body-identity, GROUP-node, and body-image
grammar as labeled operation writes; they do not attach to an adjacent label.
Operation identities use the zero-based ordinal in the complete validated
header sequence. An unlabeled header consumes its ordinal. Filtering unlabeled
records does not renumber later labels or pair a payload with another label.

An operation-payload text frame is `marker:u8, length:u8,
text[length - 2], 00`. The length is `text_byte_count + 2`, and the trailing
terminator is at `marker + length`. Markers `03` and `04` select text-frame
lanes. The text is nonempty printable UTF-8. A `SYMBOLIC_THREAD` operation
retains its complete type-`03` frames in serialized order when the payload
contains at least two such frames. Each retained frame keeps its marker, text,
and absolute source offset.

`UNITE`, `SUBTRACT`, and `INTERSECT` labels are followed by the fixed Boolean
header `31 00 00 01 00 14 2f a4 7a e1 47 ae 14 7b 03 00 00 e0 7f ff ff ff 01 01`,
then a target list and a tool list separated and terminated by `00`. Each list
is encoded as `01 count:u8 refs`, contains `count - 1` object indices using the
operation-header index encoding, and contains no null indices. Every reference
retains its exact object-index token and offset. The target list contains exactly
one reference. The tool list contains at least one reference and preserves tool
order.

When a Boolean target and every ordered tool index each address exactly one block
ordinal in one offset-only store, the participant fields resolve to those exact
feature-local data-block identities. The target and tool lists must resolve in the
same store. A missing ordinal, duplicate ordinal across stores, or a cross-store
participant leaves the offset-store selection unresolved. This relation is
independent of a primary-body field and does not bind an offset-store block to a
segment body image.

Each of these labels projects as a neutral combine with join, cut, or intersect
semantics respectively. A complete Boolean header supplies the target and
ordered tool selections. Target and tool selections retain input-local body
identities atomically only when every serialized participant belongs to a
segment body-image alias component and the participant sets are pairwise
disjoint. When one feature-history namespace supplies an exact unique
offset-store block for every participant, the selections retain those block
identities as feature-local bodies when the participant sets are pairwise
disjoint. This local projection does not bind an offset-store body to a saved
segment image. An absent or invalid header, an unresolved body binding, an
ambiguous block relation or namespace collision, or identity overlap leaves
both native selections unresolved without discarding the operation family or
Boolean kind.

A direct primary-body field is `01 02 10 reference_index ff`. Each index uses
the operation-header encoding and retains its exact token and offset. Exactly
one direct field identifies one input-body selection in the operation-selected
namespace. An offset-store direct field may also retain the exact segment-alias
bridge defined for its body image. Zero or multiple direct fields do not assign
that selection.

Nested body-write frames define outputs independently of direct primary-body
fields. Ordered `MOVE_FACE` result-list entries use the same body-identity
lineage and output rules. Operations sharing one body identity form one ordered write lineage.
Each operation depends on the preceding operation in every body lineage that it
writes. A Boolean additionally depends on the preceding operation in each
target and tool lineage, preserving tool order and omitting duplicate
dependencies. A wrapped body operand that resolves to an offset-store block
participates in that block's tool lineage. A Boolean with no direct
primary-body field uses its target identity for the input lineage in the
target's selected namespace. A resolved body-write image supplies the
operation's output body. A Boolean whose complete target and tool participant
set resolves to one offset store has no segment-image consumption effect;
equal integer values in the two namespaces do not establish a cross-store
relation. Partial, duplicate, or cross-store offset-store participant evidence
is also unresolved in the segment namespace and has no segment-image
consumption effect.

For a complete Boolean offset-store participant set, that one-store relation
owns every participant even when an integer also names a segment alias. A
segment image enters the Boolean selection only through the complete segment
body relation for the selected namespace; integer equality alone never changes
the selected namespace.

Every non-`DELETE` operation declares one intermediate result for each complete
body-write frame. The result body's persistent feature-local identity is the
frame's body identity, and its write-state image is the frame's body-image
object. This result declaration is independent of whether the image resolves
to neutral geometry. A `DELETE` direct primary-body field consumes its selected
body and declares no result body.

A Boolean target list also establishes the operation's intermediate result
body. When the operation has no primary-body writer, the result body's local
identity is the retained Boolean-operation identity followed by `:target`.
The Boolean-operation identity is the result state's native reference.

A body selection retains input-local identity atomically only when every
serialized object identity belongs to a segment body-image alias component.
The identity is the smallest object index in the complete transitive alias
component. Local identities retain first serialized occurrence order. Multiple
serialized aliases in the same component contribute that identity once. Alias
overlap between distinct selection roles does not collapse those roles and
leaves them unresolved. A local identity does not assert that the segment's
saved terminal image is the body's pre-operation geometry.

`DELETE` is a body-deletion operation only when its bounded record contains the
primary-body field. A `DELETE` record without that field does not identify a
body target and remains native.

A `DELETE` payload begins with one nullable reference field `control:u8, 00 00 01 00 01, count:u8, nullable-reference[count-1], 00`. The control byte is the one-based class-registry ordinal for `UGS::CM_STUB_PARMS`. A non-null reference uses the canonical payload object-index form `f0, value:u8` for `0..255` or `f1, value:u16 BE` for `256..65535`; a null slot is one `ff` byte. Every non-null slot independently uses the unique-store resolution rule. The field retains the control byte, all ordered nullable indices, exact tokens, resolved blocks, and source offsets. The count includes one implicit slot and lies in `2..255`. A fixed-byte mismatch, a reference-count mismatch, noncanonical or truncated reference, missing terminator, or wrong operation family rejects the field atomically without rejecting the bounded operation record. The field does not identify a body target.

Each explicit slot selects one column fragment of the construction payload. When all slots are non-null and resolve in one offset store, bytewise concatenation of their blocks in field order is the logical `DELETE` construction payload. Physical block boundaries do not delimit payload fields. The payload retains its exact length and hash, reference-field identity, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets. A null, unresolved, or cross-store slot leaves the payload unreconstructed.

A feature operation's native label record carries its payload text in source
order and its associated body-write records. A uniquely resolved body-ID match
states its stream, body identity, and source record identities on that write.
The label also states the unique operation record, its admitted common and
terminal frames, Boolean mode, linked-face fields, and native record links
grouped by arena. The design feature names the label through `native_ref`.
The native arrangement record states its source index and the matching active
attribute-use record when one exists.

An operation label equal to `SKETCH` denotes a sketch history operation. Its
position in the operation sequence is the sketch's history position. The
sketch record consists of that label, the operation record beginning at the
same header, and its uniquely resolved non-null input blocks in header-slot
order. A missing operation boundary prevents formation of the sketch record;
an unresolved input slot remains absent without reordering the other slots.

### 2.1 Stream inventory

| Stream                                    | Role                                                                           |
| ----------------------------------------- | ------------------------------------------------------------------------------ |
| `/Root/UG_PART/UG_PART`                   | canonical part payload: OM sections + Parasolid partition/deltas/plain streams |
| `/Root/FastLoad/RMFastLoad`               | physical column storage and fast-load object-id membership                     |
| `/Root/FastLoad/Structure`                | fast-load structure stream                                                     |
| `/Root/FastLoad/JT`                       | preview/JT mesh and metadata                                                   |
| `/Root/UG_PART/DisplayJT`                 | indexed embedded JT display-model documents                                    |
| `/Root/UG_PART/LastSavedToggleInfoStream` | saved toggle-information stream                                                |
| `/Root/images/preview`                    | JPEG preview image                                                             |
| `/Root/images/model_views/<view>`         | JPEG image of the saved model view `<view>`                                    |
| `/Root/materialsTif/<name>`               | named TIFF material texture                                                    |
| `/Root/*/ExternalReferences`              | `EXTREFSTREAM`; child-part names, filesystem paths, occurrence handles         |
| `/Root/part/attrs`                        | `<UgAttributes>` UTF-8 XML key/value part metadata                             |
| `/Root/qafmetadata`                       | UTF-8 XML catalog for stored and logical asset paths                           |
| `/Root/part/arrangements`                 | (assemblies) UTF-8 XML arrangement config                                      |

Any file entry outside these canonical paths and path families is a named
opaque stream. Its directory identity and exact bounded payload remain one
content unit; marker-shaped bytes inside it do not create an implicit known
stream.

### 2.2 Saved toggle-information stream

`/Root/UG_PART/LastSavedToggleInfoStream` is one atomic payload:

```text
version:u8 = 1
count:u32 LE
member[count]
trailer:byte[4]

member := byte_len:u16 LE, value:utf8[byte_len]
value  := toggle_id, ":", state
toggle_id := 32 lowercase hexadecimal digits
state := "On" | "Off"
```

The count covers all members and the four-byte trailer ends the entry. A
member retains its order, exact length word, toggle identity, state, and source
offsets. The stream retains the exact count word and terminal word. A version,
count, member, UTF-8, identity, state, or terminal-boundary mismatch rejects the
typed stream atomically.
When a toggle identity occurs exactly once in the stream, that member also has
an order-independent identity witness formed from the 32 hexadecimal digits.
Duplicate toggle identities retain their ordered members but have no such
witness. The `On` or `Off` state is not part of the identity witness.

### 2.3 Fast-load component roster

`/Root/FastLoad/Structure` begins with the twelve-byte envelope
`ff ff ff ff 00 00 00 00 payload_len:u32 BE`. `payload_len + 12` equals the
bounded directory-entry size. The payload begins `OM 01 01` and carries
length-framed NX OM class and member declarations. A complete component-roster
candidate has one of these exact anchors:

```text
01 02 42 00 01 02 04
01 metadata_count_plus_one:u8 04 07 "MODEL" 00
```

For the first anchor, the candidate starts at the second `01`; the final
`04` is the first metadata tag. For the second anchor, the candidate starts at
its first `01`, and `MODEL` is the first metadata value. The two anchors can
identify the same candidate. Exactly one complete roster follows the anchors
in the bounded entry. Its component roster has this grammar:

```text
01 metadata_count_plus_one:u8
metadata[metadata_count]
01 03 occurrence_lane_form:u8 00
01 occurrence_count_plus_one:u8
occurrence_marker[occurrence_count]
01 02 ff ff ff ff
01 prototype_count_plus_one:u8
prototype[prototype_count]
01 occurrence_count_plus_one:u8
prototype_index:u8[occurrence_count]
01 uuid_count_plus_one:u8
uuid[uuid_count]
01 occurrence_count_plus_one:u8
uuid_index:u8[occurrence_count]
```

Each `metadata` and `prototype` is `04 record_len:u8`, followed by
`record_len - 2` non-control UTF-8 bytes and a zero terminator; `record_len`
counts its own length byte, the string bytes, and the terminator. The first
metadata value is nonempty. Its text does not identify a component. The
`occurrence_lane_form` is `00` or `01`. Each
`occurrence_marker` is `31` or `39`; the marker and its source offset are
retained with the corresponding occurrence. The form and marker bytes delimit
the occurrence lane but do not assign hierarchy, placement, or state. Each
occurrence index is one-based and lies in `1..=prototype_count`. Occurrence
order and repeated indices preserve distinct uses of the same named prototype.
The roster does not assign hierarchy or a placement transform.

Each `uuid` uses string tag `03` and the same length framing, and contains 36
lowercase hexadecimal UUID characters with hyphens at positions 8, 13, 18, and 23. Each UUID index is one-based and lies in `1..=uuid_count`. It associates
the corresponding occurrence ordinal with the UUID table independently of the
prototype index.

`part/attrs` has an `UgAttributes` root. Each `Attribute` supplies `owner`,
`pdmBased`, `title`/`utf8title`, `value`/`utf8value`, `version`, and an XML schema
type. UTF-8 title and value fields take precedence over their compatibility
duplicates. JT and LWPA payloads are preview meshes.

`/Root/UG_PART/DisplayJT` begins with `version:u32 LE, count:u32 LE`, followed by `count` rows. Each row is `value:word_swapped_u64, header_offset:word_swapped_u64`. A word-swapped integer stores its high and low 32-bit words in significance order, with each word encoded little-endian: `integer = u32_le(first) << 32 | u32_le(second)`. The count and every row value are nonzero. Header offsets fit `u32`, are strictly increasing, follow the complete row table, remain within the stream, and address ASCII `Version ` JT headers. The index and rows retain their exact source offsets. The row value has no assigned byte-length, identity, topology, or presentation role. A missing row, zero value, oversized or nonmonotone offset, or missing JT header rejects the index atomically.

Each indexed JT document extends from its header offset to the next indexed header or the `DisplayJT` stream boundary. Its header is `version_field[80], byte_order:u8, reserved:u32, toc_offset:u32, lsg_segment_id[16]`. The version field begins with ASCII `Version ` and otherwise contains printable ASCII or whitespace. Byte order is zero and the reserved word is zero. At `toc_offset`, `count:u32 LE` is nonzero and is followed by `count` fixed 28-byte entries: `segment_id[16], segment_offset:u32 LE, segment_byte_len:u32 LE, attributes[4]`. Every segment length is nonzero and its document-relative range begins after the complete table of contents and ends within the bounded document. The document retains its outer-index row, exact version field, byte-order flag, logical scene-graph segment identifier, physical length, entries, exact attribute bytes, and source offsets. A truncated header or table, unsupported byte order, nonzero reserved word, empty table, or out-of-bounds segment rejects all documents from that outer index atomically.

Each TOC range contains `segment_id[16], segment_type:u32 LE, segment_byte_len:u32 LE, payload[]`. The segment identifier and byte length equal the owning TOC entry. The TOC attribute field is the segment type encoded as `u32 BE`. A payload beginning `compression_flag:u32 LE = 2, compressed_data_byte_len:u32 LE, algorithm:u8 = 2` contains one zlib member in all remaining bytes. `compressed_data_byte_len` equals one algorithm byte plus the physical zlib-member length. The member must consume the complete compressed range. Segments retain their document and TOC identities, identifier, type, physical length, payload hash, source offset, and validated compression lengths and inflated hash. Any header/TOC mismatch or incomplete compressed envelope rejects all segments atomically.

A type-7 shape-LOD payload is an ordered sequence of `element_byte_len:u32 LE, object_type_id[16], object_base_type:u8, object_id:u32 LE, body[]` elements. Every element has object base type 4. `element_byte_len` counts every byte after its own word, so `body` has length `element_byte_len - 21`. The sequence ends with `element_byte_len = 16, object_type_id = ff[16]`, followed by the exact six-byte segment tail `01 00 00 00 00 00`. Elements retain their segment, order, exact object-type identifier, object identifier, base-type discriminator, body length and hash, and source offset. An undersized or out-of-bounds element, wrong base type, absent end marker, or noncanonical segment tail rejects all shape-LOD elements atomically.

A JT 9 tri-strip shape-LOD element has object-type identifier `ab10dd10-c82a-d111-9b6b-0080c7bb5997`. Its body begins `base_version:u16 LE = 1, vertex_version:u16 LE = 1, vertex_bindings:u64 LE, topological_mesh_version:u16 LE, vertex_records_object_id:u32 LE, compressed_lod_version:u16 LE`, where both mesh versions are 1 or 2. The remaining bytes are the complete compressed mesh representation. The header retains both fixed versions, the exact binding mask, both mesh versions, vertex-record object identifier, remaining byte length and hash, and source offset. A truncated header or unsupported version rejects all tri-strip headers atomically.

The JT 9 topologically compressed representation begins with Int32 Compressed Data Packet Mk. 2 vectors in this order: eight face-degree contexts; vertex valences, vertex groups, and vertex flags; eight 30-bit face-attribute-mask contexts; the next 30 bits and upper four bits of context seven; one or more high-degree face-attribute-mask lanes; split-face symbols; and split-face positions. An absent high-degree collection is represented by one empty lane. Each packet begins `value_count:u32 LE`; a zero count ends the packet after four bytes. A nonempty packet continues with `codec:u8`. Bitlength and arithmetic packets contain `code_text_bit_len:u32 LE` and `ceil(code_text_bit_len / 32)` 32-bit code words. A chopper packet contains `chop_bits:u8`; zero chop bits are followed by one recursively framed packet, while nonzero chop bits are followed by `value_bias:i32 LE, value_span_bits:u8` and recursively framed MSB and LSB packets. Every nested chopper packet has the outer value count. Every arithmetic packet ends with one recursively framed out-of-band packet whose value count equals the number of decoded escape symbols; zero escapes require the four-byte zero-count packet. Arithmetic probability contexts and out-of-band packets are included in their owning packet envelope. A `composite_hash:u32 LE` follows the outer vectors. No count field is serialized for the high-degree lane collection. Its count is the unique positive packet-prefix length for which two following split packets and the vertex-record header reproduce the shape-LOD vertex binding mask and valid quantization and nonnegative count fields; absence or ambiguity rejects the topology envelope.

The topologically compressed vertex-record block immediately follows the composite hash. Its header is `vertex_bindings:u64 LE, vertex_quantization_bits:u8, normal_quantization_factor:u8, texture_quantization_bits:u8, color_quantization_bits:u8, topological_vertex_count:i32 LE`, followed by `vertex_attribute_count:i32 LE` only when the topological vertex count is positive. Both serialized counts are nonnegative; an omitted attribute count has value zero. Vertex, texture, and color quantization do not exceed 24 bits; the normal factor does not exceed 13. The topology packet sequence retains every semantic lane name, value count, codec, complete byte length, digest, relative offset, composite hash, total topology length, and source offset. A decoded lane also retains its reconstructed primal values; vertex flags and split-face symbols use Lag1 prediction and all other topology lanes use null prediction. The vertex-record header retains its binding mask, quantization parameters, counts, remaining compressed-array length and digest, and source offset. Invalid packet framing, nested count disagreement, invalid quantization, negative counts, or truncation rejects both arenas atomically.

When the topological vertex count is positive, the compressed coordinate array begins `unique_vertex_count:i32 LE, component_count:u8`, followed by three uniform quantizers. Each quantizer is `minimum:f32 LE, maximum:f32 LE, quantization_bits:u8`. The unique count equals the topological vertex count, the component count is three, every range endpoint is finite and ordered, and each component's quantization bits equal the vertex-record quantization value. The coordinate-array header retains the unique count, component count, three ranges, three bit counts, remaining compressed-component length and digest, and source offset. A zero topological vertex count omits the coordinate array. Count disagreement, an invalid component count, nonfinite or reversed ranges, bit counts above 32, bit disagreement, or truncation rejects all topology, vertex-record, and coordinate-array arenas atomically.

When all three coordinate quantization widths are zero, each XYZ component is encoded as an exponent-and-sign Int32 Compressed Data Packet Mk. 2 followed by a mantissa packet. Both vectors have the unique vertex count and use Lag1 prediction. The low nine bits of each reconstructed exponent-and-sign integer and the low 23 bits of its reconstructed mantissa integer form one IEEE 754 binary32 bit pattern. All reconstructed coordinates are finite. When the widths are nonzero, each XYZ component is one Int32 Compressed Data Packet Mk. 2 code vector with the unique vertex count and Lag1 prediction. For width `bits`, `maximum_code` is `2^bits - 1` below 32 bits and `0xffffffff` at 32 bits. Each reconstructed code is interpreted as unsigned, does not exceed `maximum_code`, and decodes to `minimum + (code - 0.5) * (maximum - minimum) / maximum_code`. A `coordinate_hash:u32 LE` follows the six lossless packets or three quantized packets. The decoded coordinate array retains the owning header, ordered XYZ points in metres, coordinate hash, complete encoded byte length, and source offset. A packet failure, count disagreement, out-of-range code, nonfinite coordinate, or missing hash rejects all decoded coordinate arrays atomically.

An Int32 Compressed Data Packet Mk. 2 begins with `value_count:u32 LE`; a zero count ends the packet. A nonempty packet continues with a codec byte. Codec 1 contains `code_bit_count:u32 LE` and `ceil(code_bit_count / 32)` little-endian code words consumed most-significant-bit first. Its first code bit selects fixed mode when zero and variable mode when one. Fixed mode contains `minimum_width:u6, maximum_width:u6`, signed minimum and maximum fields of those widths, then one unsigned range code per value using `ceil(log2(maximum - minimum + 1))` bits; adding the minimum produces each value. Variable mode contains `mean:i32, width_delta_bits:u3, run_length_bits:u3`, then blocks until the declared value count is reached. Each block changes the current signed-value width, initially zero, by one or more signed width deltas; the minimum and maximum delta values continue the delta sequence and any interior value ends it. The resulting width is zero through 32. A nonzero run length follows, then that many signed values of the current width, each added to the mean with wrapping 32-bit arithmetic. The code-text bit count is consumed exactly. Codec 3 contains the same code-text fields, followed by one probability context and a recursive out-of-band packet. The probability context begins with a big-endian entry count; its field widths, minimum value, and entries are a byte-aligned MSB-first bit stream. Zero-frequency entries occupy no arithmetic interval. Every escape symbol consumes one value from the out-of-band packet, including when the escape count is zero. Codec 4 begins with `chop_bits:u8`. A zero chop width continues with one complete recursively encoded packet having the outer value count. A nonzero chop width continues with `bias:i32 LE, span_bits:u8`, then recursive MSB and LSB packets; each nested packet has the outer value count and each reconstructed value is `(lsb | (msb << (span_bits - chop_bits))) + bias`. An invalid codec, field width, count, padding bit, range, or packet bound rejects the packet.

Predictor reconstruction operates on decoded Int32 packet values. The first four values are unmodified primers. Each later Lag1 or Lag2 value is its residual plus the preceding primal value at distance one or two. Stride1 predicts `v1 + (v1 - v2)`; Stride2 predicts `v2 + (v2 - v4)`. StripIndex predicts `v2 + (v2 - v4)` when that stride is strictly between -8 and 8, and `v2 + 2` otherwise. Ramp predicts the zero-based value index. Xor1 and Xor2 combine the residual with the Lag1 or Lag2 prediction by bitwise XOR instead of addition. Null prediction leaves every value unchanged. Integer addition and subtraction use wrapping 32-bit two's-complement arithmetic.

The first topological-mesh packet is the context-zero face-degree symbol vector. Its record retains every decoded symbol in topology-coder visit order, the complete packet byte length and hash, and its source offset. Failure to decode or bound this packet rejects all initial face-degree records atomically.

The topology vectors encode the dual vertex-facet mesh. Each vertex-valence symbol creates one dual vertex and consumes the corresponding group and flag symbols. Each nonzero face-degree symbol creates a dual face with that many ordered vertex slots; zero denotes a split reference. The face-degree context is determined from the current dual vertex valence and the count and total degree of its already known incident faces: valence three selects contexts zero through two relative to degree six, valence four selects contexts three through five relative to degree four, valence five selects context six, and every other valence selects context seven. Newly created faces enter an active list. The next face is the member with the fewest empty slots among the last sixteen active entries, preferring the newest on a tie; completed entries encountered in that window are removed. A split-face symbol is a one-based offset from the end of this active list and its paired position is the target face's vertex slot. All degree, valence, group, flag, split-face, and split-position symbols are consumed exactly.

Each newly created dual face consumes one attribute mask from context `min(7, max(0, degree - 2))`. Contexts zero through six contain the low 30 mask bits. Context seven combines its low 30-bit lane, following 30-bit lane, and upper four-bit lane into a 64-bit mask. Faces above degree 64 consume `ceil(degree / 32)` consecutive high-degree words. Bits beyond the face degree are zero. The number of set bits allocates that many consecutive global vertex-attribute identifiers. At a face vertex, attribute selection starts with the face's last identifier and advances cyclically at every set mask bit through that vertex slot. A face without set bits has no attribute identifier. All mask words are consumed exactly.

Every completed dual vertex becomes one output polygon. Its cyclic incident-face identifiers are coordinate-array indices, while its group and flag values become the polygon group and flags. Dual faces may have degree one or two at non-manifold display seams, but output polygons have nonzero valence. Every polygon index is below the coordinate array's unique vertex count. A missing symbol, invalid context, zero valence, invalid degree, conflicting slot assignment, out-of-range split, incomplete dual ring, unconsumed symbol, or out-of-range coordinate index rejects all polygon meshes atomically. The polygon-mesh record retains the topology sequence, coordinate header, ordered index rings, groups, flags, and source offset.

A polygon with a nonnegative group is a rendered triangle; negative-group polygons are structural dual-mesh records and do not enter the rendered triangle list. A canonical tessellation requires one exact property-table binding from the owning logical shape node to the type-7 segment and payload object containing the coordinate and topology records. The logical node resolves through its common node element in the binding's type-1 scene segment. Every group-derived node has common node data followed by `version:u16 LE = 1, child_count:u32 LE, child_object_id:u32 LE[child_count]`; bytes after this common group prefix belong to the concrete node family. These ordered child lists supply parent links for group, metadata, part, LOD, range-LOD, and partition nodes within the segment. Base-node flag bit zero prunes every root-to-shape path through that node. An instance node has common node data followed by `version:u16 LE = 1, child_object_id:u32 LE`; it contributes one parent link from its own object identifier to the referenced child. Transform attributes accumulate from each root-to-shape path. An ignored transform has no effect; a final transform suppresses later attributes unless their force bit is set. A local matrix premultiplies the inherited matrix. Each acyclic root-to-shape path produces one tessellation and retains the ordered instance-node identities on that path. The matrix transforms serialized metre coordinates before conversion to document millimetres. Normals use the normalized inverse transpose of its linear part. When normals, colors, texture coordinates, or vertex flags are bound, triangle corners are deindexed so each output vertex has the corner's coordinate and mask-selected attribute record; this preserves attribute seams at a shared coordinate. Normals become the parallel canonical normal vector. RGBA binary32 values use codec-owned channel kind `0x4e580001`, item size 16, and the two-bit color binding as flags. Vertex flags use codec-owned kind `0x4e580002`, item size four, flags zero, and little-endian `u32` values. Texture channel ordinal `n` uses codec-owned kind `0x4e580100 + n`, item size `4 * component_count`, and flags `n | (binding_nibble << 8)`. Channel payload counts equal the deindexed vertex count. The canonical tessellation retains the shape-node source identity, root-to-shape node path, ordered instance-node path, ordered coordinates, rendered triangles, normals, and channels; it has no body association until a separate NX body-to-scene-node relation is present. A missing or ambiguous scene binding, invalid group prefix, cyclic or incomplete scene path, non-triangular rendered polygon, missing coordinate array, out-of-range attribute index, incomplete bound attribute lane, inconsistent texture component count, or empty rendered triangle set rejects all JT tessellations atomically.

A JT 9 material attribute has object-type bytes `30 10 dd 10 c8 2a d1 11 9b 6b 00 80 c7 bb 59 97` and base type three. Its body is `base_version:u16 LE = 1, state_flags:u8, field_inhibit_flags:u32 LE, material_version:u16 LE, data_flags:u16 LE`, followed by ambient, diffuse, specular, and emission RGBA vectors and `shininess:f32 LE`. State flags use only the low four bits. Inhibit-mask bits zero through eight address the material fields; higher bits are zero. In material version one, bit one inhibits the legacy combined diffuse RGBA field. In material version two, bit seven inhibits diffuse RGB and bit eight independently inhibits diffuse alpha. Data-flag bit four enables blending, bit five overrides vertex colors, bits six through ten contain the source blend factor, and bits eleven through fifteen contain the destination blend factor. Each blend factor is zero through ten and data-flag bits zero through three are zero. Each RGBA component is finite and lies in `[0,1]`; shininess lies in `[1,128]`. Material version one ends after shininess. Version two adds `reflectivity:f32 LE` in `[0,1]`. A malformed version, flag, factor, component, range, or body length rejects the material attribute atomically. Material attributes retain their node-addressable object identity, base state, inhibit mask, data flags, four colors, shininess, optional reflectivity, and source position. Material values accumulate by replacement along each root-to-shape scene path. An ignored attribute does not participate. A final material blocks descendant materials unless the descendant force flag is set. Inhibited diffuse and vertex-color-override fields retain the inherited values. A complete effective diffuse RGBA value becomes the tessellation source-object color when no vertex-color array is bound or when the effective material overrides bound vertex colors. Otherwise, the per-vertex color channel defines effective tessellation color.

When vertex binding bit three is set and the vertex-attribute count is positive, a compressed normal array follows the coordinate array and begins `normal_count:i32 LE, component_count:u8 = 3, quantization_bits:u8`. The normal count equals the vertex-attribute count and the quantization width equals the vertex-record normal factor. Width zero encodes each XYZ component as exponent-and-sign and mantissa Int32 Compressed Data Packet Mk. 2 vectors without prediction; their low nine and 23 bits form finite binary32 values. A nonzero width from one through 13 encodes four unpredicted packet vectors: sextant, octant, theta, and psi. Sextants are zero through five, octants zero through seven, and angular codes are below `2^bits`. Deering reconstruction uses a 13-bit angular grid with maximum psi `0.615479709`, applies the sextant coordinate permutation, then negates each component whose corresponding octant bit `4,2,1` is zero. A `normal_hash:u32 LE` follows the packets. The normal array retains its vertex-record header, ordered vectors, hash, complete byte length, and source offset. Invalid counts, components, widths, codes, packets, nonfinite results, or missing hash reject all normal arrays atomically.

A compressed texture-coordinate array begins `texture_coordinate_count:i32 LE, component_count:u8, quantization_bits:u8`; its count equals the vertex-attribute count, its component count is one through four, and its width is zero through 24. Width zero stores one unpredicted exponent-and-sign and mantissa packet pair per component. Nonzero width stores one uniform quantizer `minimum:f32 LE, maximum:f32 LE, bits:u8` per component followed by one Lag1-predicted code packet per component. Every quantizer width equals the array width and codes use the uniform dequantization rule. Component-major values are transposed into attribute-record order. A `texture_coordinate_hash:u32 LE` follows every representation. Invalid counts, components, quantizers, packets, codes, nonfinite values, or missing hash reject the array atomically.

Color binding bits four and five select one compressed color array after the optional normal array and before all texture-coordinate arrays. The array begins `color_count:i32 LE, component_count:u8, quantization_bits:u8`; its count equals the vertex-attribute count, its component count is three or four, and its width is zero through eight. Width zero stores one Lag1-predicted exponent-and-sign and mantissa packet pair per component; three-component colors receive alpha one. A nonzero width stores `hsv_flag:u8` followed by four component quantizers and four Lag1-predicted code packets in hue/red, saturation/green, value/blue, alpha order. RGB quantizers are four complete `minimum:f32 LE, maximum:f32 LE, bits:u8` records. HSV quantizers are four bit widths with fixed ranges `[0,6]`, `[0,1]`, `[0,1]`, and `[0,1]`. HSV values convert to RGBA by the six-sector hue model. A `color_hash:u32 LE` follows every representation. The decoder retains ordered RGBA values, the hash, complete byte length, and source offset. Invalid counts, component counts, widths, flags, ranges, packets, codes, nonfinite results, or missing hash reject the array atomically.

Compressed vertex arrays occur in binding order: coordinates, normals, colors, texture-coordinate channels zero through seven, then vertex flags. Each present array starts at the exact end of its predecessor. Binding bit six selects the vertex-flag array `flag_count:i32 LE, flags:Int32CDP2`. Its count equals the vertex-attribute count and every decoded value is zero or one. The retained array stores the owning vertex-record header, ordered values, exact byte length, and source offset. Count disagreement, packet failure, or a nonbinary value rejects all vertex-flag arrays atomically.

The inflated content of a compressed segment uses the same element-length, object-type, object-identifier, base-type, and end-object-marker framing. Bytes after the end-object marker are a segment-type-specific tail and remain exact rather than being interpreted as another element. A compressed sequence retains the owning segment and type, ordered element identities, framed byte length, exact tail bytes and hash, and physical envelope offset. Each element retains its inflated offset. An invalid element length or absent end-object marker rejects all compressed element sequences atomically.

Every element in a type-31 segment is a string property atom with object-type identifier `6e10dd10-c82a-d111-9b6b-0080c7bb5997`, base type 5, and body `01 00 00 00 00 40 01 00, code_unit_count:u32 LE, value[code_unit_count]:u16 LE`. The body ends after the declared UTF-16 code units. Each atom retains its compressed-element identity, object identifier, exact code units, decoded string, and physical envelope offset. A different object type or base type, invalid UTF-16, count mismatch, or trailing body byte rejects all type-31 string property atoms atomically.

The JT major and minor version are the unsigned decimal components after ASCII `Version ` and before the following whitespace in the 80-byte version field. A missing component, nondecimal component, or component exceeding `u16` rejects all documents from the outer index atomically.

Every graph-node element in a type-1 logical scene-graph segment has base type 0, 1, or 2 and begins with common node data. JT major versions below 10 encode `version:u16 LE, flags:u32 LE, attribute_count:i32 LE, attribute_object_ids[attribute_count]:i32 LE`; major versions 10 and later encode the version as `u8` and retain the remaining fields in the same order. The count is nonnegative. Family-specific node data begins immediately after the ordered attribute identifiers. Object identifiers retain their exact 32-bit bit patterns as unsigned values. The common node record retains its compressed-element identity, exact object-type identifier, node object identifier, version, flags, ordered attribute references, and the family-data byte length and hash. A negative or truncated count, truncated reference lane, or non-graph-node base type rejects all type-1 common node records atomically.

A JT 9 geometric-transform attribute has object-type identifier `8310dd10-c82a-d111-9b6b-0080c7bb5997`, base type 3, and body `base_version:u16 LE = 1, state_flags:u8, field_inhibit_flags:u32 LE = 0, transform_version:u16 LE = 1, stored_values_mask:u16 LE, values[]:f32 LE`. State bits outside `0x0f` are zero. Matrix elements use row-major order from bit 15 through bit zero; a clear bit supplies the corresponding identity-matrix value and a set bit consumes one finite value. The matrix is affine: its final column is `(0,0,0,1)`. Its three linear rows are nonzero and mutually orthogonal within binary32 arithmetic tolerance, admitting rotation and positive or negative nonuniform scale while excluding shear, projection, and singular scale. The retained attribute stores its logical element, object identifier, accumulation state, mask, complete matrix, and physical envelope offset. Invalid versions, flags, inhibition, value count, nonfinite values, trailing bytes, shear, projection, or singular scale reject all transform attributes atomically. Base-type 3 elements are attributes and do not enter the common-node arena.

A JT 9 tri-strip shape node has object-type identifier `7710dd10-c82a-d111-9b6b-0080c7bb5997` and base type 2. Its family data is `shape_version:u16 LE = 1, reserved_bounds[6]:f32 LE, untransformed_bounds[6]:f32 LE, area:f32 LE, vertex_count_range[2]:i32 LE, node_count_range[2]:i32 LE, polygon_count_range[2]:i32 LE, memory_byte_len:u32 LE, compression_level:f32 LE, vertex_version:u16 LE, vertex_bindings:u64 LE, vertex_quantization_bits:u8, normal_quantization_factor:u8, texture_quantization_bits:u8, color_quantization_bits:u8`. Vertex version 1 ends after the quantization bytes and occupies 100 bytes. Vertex version 2 appends `version_2_vertex_bindings:u64 LE` and occupies 108 bytes. Each bounding-box minimum is no greater than its maximum. Area is finite and nonnegative. Count minima are nonnegative and do not exceed their maxima. Compression level is finite and in the inclusive range zero through one. Vertex version is 1 or 2. Vertex, texture, and color quantization do not exceed 24 bits; the normal factor does not exceed 13. The node retains its common node, object identifier, bounds, area, ranges, memory size, compression level, vertex version, binding masks, quantization parameters, and physical envelope offset. Invalid values, truncation, or trailing bytes reject all JT 9 tri-strip shape nodes atomically.

After the logical scene-graph element end marker, a type-1 payload contains a second element sequence of property atoms followed by a property table. A late-loaded property atom has object-type identifier `e55bb0e0-bdfb-d111-a3a7-00aa00d10954`, base type 8, and body `base_version:u16 LE = 1, state_flags:u32 LE, property_version:u16 LE, segment_id[16], segment_type:u32 LE, payload_object_id:u32 LE, reserved_value:u32 LE`; `reserved_value` is nonzero. A string property atom uses the type-31 string-atom body and base type 5. The property table is `version:u16 LE, element_count:u32 LE`, followed by `element_object_id:u32 LE` and zero or more `key_object_id:u32 LE, value_object_id:u32 LE` pairs for each element; a zero key terminates each element's pairs. The key `JT_LLPROP_SHAPEIMPL` names a late-loaded value whose segment identifier and type resolve exactly one type-7 segment in the same document. The resulting binding retains the table version, shape-node, key and value object identifiers, property flags and version, resolved segment, payload object identifier, reserved value, and source offset. Truncation, trailing table bytes, an invalid recognized atom, or an unresolved or ambiguous shape implementation rejects all shape-LOD bindings atomically.

In JT major versions below 10, a partition node has object-type identifier `3e10dd10-c82a-d111-9b6b-0080c7bb5997`. After common node data it contains `group_version:u16 LE, child_count:i32 LE, child_object_ids[child_count]:i32 LE, partition_flags:u32 LE, file_name_count:i32 LE, file_name[file_name_count]:u16 LE`. Only partition flag bit zero is defined. Six finite `f32 LE` values form each axis-aligned bounding box as minimum XYZ then maximum XYZ, with each minimum no greater than its maximum. If flag bit zero is set, the filename is followed by transformed bounds; otherwise it is followed by reserved bounds and then transformed bounds. The remaining fields are `area:f32 LE, vertex_count_range[2]:i32 LE, node_count_range[2]:i32 LE, polygon_count_range[2]:i32 LE`, followed by untransformed bounds only when flag bit zero is set. Area is finite and nonnegative. Each count minimum is nonnegative; its maximum is `-1` or at least the minimum. The record ends after these fields. Partition nodes retain their common node, ordered children, exact filename code units, decoded filename, flags, bounds, area, count ranges, and physical envelope offset. Invalid UTF-16, control characters, unknown flags, invalid bounds or ranges, truncation, or trailing bytes reject all JT 9 partition nodes atomically.

JT major versions below 10 encode group data as `group_version:u16 LE, child_count:i32 LE, child_object_ids[child_count]:i32 LE`. A range-LOD node has object-type identifier `4c10dd10-c82a-d111-9b6b-0080c7bb5997`; after group data it contains `lod_version:u16 LE, reserved_count:i32 LE, reserved_values[reserved_count]:f32 LE, reserved_value:i32 LE, range_version:u16 LE, range_count:i32 LE, range_limits[range_count]:f32 LE, center[3]:f32 LE`. Both counts are nonnegative and all floating-point values are finite. Range limits are nonnegative and strictly increasing. The record ends after the centre. Range-LOD nodes retain their common node, ordered alternate-representation children, all versions, reserved fields, range limits, centre, and physical envelope offset. Invalid counts, unordered limits, truncation, nonfinite values, or trailing bytes reject all JT 9 range-LOD nodes atomically.

`/Root/images/preview` is a JPEG marker stream beginning with SOI `ff d8`.
The first SOF segment supplies sample precision, non-zero big-endian height and
width, and a non-zero component count. Its payload length is exactly
`6 + 3 * component_count`. The bounded entry length and SHA-256 identify the
preview asset; malformed marker lengths or a scan/EOI marker before SOF do not
produce preview metadata.

A `/Root/images/model_views/<view>` stream, where `<view>` is one non-empty
path component without `/`, is a JPEG marker stream of the same form; it holds
the image of the saved model view named `<view>`.

Each `/Root/materialsTif/<name>` file entry contains one TIFF stream. The first
eight bytes are byte-order magic `II`, version `42:u16 LE`, and a little-endian
first-IFD offset, or byte-order magic `MM`, version `42:u16 BE`, and a big-endian
first-IFD offset. The first IFD begins at an offset of at least eight and before
the bounded entry end. Entry offset, entry length, byte order, version,
first-IFD offset, and SHA-256 identify the texture asset. The path suffix is the
stored stream name; it is not a material display name when the suffix is an
`unmap$` alias. An invalid TIFF header or out-of-bounds first IFD does not
produce an asset.

`/Root/qafmetadata` has a `folderContents` root and ordered `folderProperties`
children. Each child carries `location` and `unmappedLocation` attributes,
followed by one `createTime` and one `modifyTime` element. A material-texture
catalog entry exists when `location` begins `materialsTif/` and exactly equals
the path of a decoded `/Root/materialsTif/<name>` asset after removing
`/Root/`. `unmappedLocation` begins `materialsTif/` and its nonempty suffix is
the logical material-texture name. The relation retains both complete relative
paths and both time strings. Duplicate asset mappings, a missing texture asset,
an unexpected child element, or incomplete time children invalidate the
catalog atomically.

`EXTREFSTREAM` contains 12-byte `EXTREFSTREAM` magic, `version:u32 LE (3)`, `payload_size:u32 LE`, four unassigned bytes, a record region, and a trailing string table: `01` + `count:u32 LE` + `count × (len:u16 LE + control-free UTF-8)`. The record region's leading `0x00` is at byte 24 and the first directory pair follows at byte 25. The string table contains child `.prt` names and paths.

Assembly `.prt` files contain no inline Parasolid partition, deltas, or plain cached-body streams. Their component geometry resides in the external child `.prt` files named by `EXTREFSTREAM`. Occurrence placement binds each external component instance.

**Assembly placement frames.**

An assembly placement frame in `/Root/UG_PART/UG_PART` begins with
`ff 00 45 01 04 01`. Twelve scalar atoms follow in row-major order as a
three-by-four matrix. Each row contains three rotation entries and one
translation entry.

Atoms `00`, `01`, `80`, and `81` encode positive zero, positive one,
negative zero, and negative one. An eight-byte atom starts with a byte in
`20..3f` or `a0..bf`: add `0x10` to that byte, interpret the eight bytes as
big-endian binary64, then divide by four. A four-byte atom starts with a
byte in `40..5f` or `c0..df`: subtract `0x10` from that byte, append four
zero bytes, interpret the resulting eight bytes as big-endian binary64,
then divide by four. The four-byte form truncates binary64; it is not
binary32. Every decoded entry is finite. Rotation row dot products differ
from the identity matrix by less than `1e-4`, and the rotation determinant
differs from positive one by less than `1e-4`.

The matrix is followed by `00 00 00 01`, a five-byte trailer whose second
byte is `f0`, a label frame, and a UUID frame. Each text frame is
`03, length:u8, ASCII[length-2], 00`, with `length >= 2`. Text payloads
contain no zero bytes. The UUID frame contains 36 canonical lowercase UUID
characters and has `length = 38`.

An assembly placement frame at the start of an ID-bounded object record
belongs to that record when its complete bytes fit within the record extent.

The native placement retains the complete frame bytes, matrix, label,
UUID, and container-image source offset. Equal UUIDs or matrices do not
merge placement records. Physical placement order does not define a
FastLoad occurrence ordinal.

The matrix maps the child part frame into the frame of the assembly part
that contains the placement. A child point `p` has the assembly position
`R p + t`, where `R` is the three-by-three rotation block and `t` is the
translation column. The translation uses the length unit of the assembly
part.

A placement UUID that occurs once in the FastLoad UUID table selects the
FastLoad uses that reference that table entry. When every selected use names
one prototype and the number of uses equals the number of placements with
that UUID, each of these placements places that prototype. Placements of
distinct child parts can share one UUID.

### 2.4 Legacy CFB envelope

Legacy NX parts use the Compound File Binary envelope with the eight-byte header
signature `d0 cf 11 e0 a1 b1 1a e1`. The last DIFAT sector links to ENDOFCHAIN;
a FREESECT link there is malformed. The CFB directory contains the
`UG_PART/UG_PART` stream. The CFB signature alone does not identify NX; the
`UG_PART/UG_PART` directory path is required.

The sections in `UG_PART/UG_PART` have two stored forms. NX 8 parts store clear
transmit sections. NX 9 parts store each section as a zlib member. A part without
a clear transmit section is scanned for zlib members.

Every reachable CFB stream has one exact logical byte span bounded by its
declared stream size. Storage entries have no stream bytes. Stream payloads are
addressed by their directory paths; their physical sector chains do not join
adjacent streams or extend a stream beyond its declared logical size.

The physical CFB image has one header sector followed by regular sectors. Its
physical sector count is the ceiling of `(file_length - header_sector_size) /
sector_size`; therefore the file may end inside its final regular sector. The
bytes present in that final sector are addressable physical bytes. FAT, DIFAT,
directory, and mini-FAT sectors are complete sectors and cannot use a partial
final sector. A regular stream may use the partial sector, but its declared
logical size must not exceed the bytes available through its sector chain.
Unallocated directory entries carry no semantic fields; their retained bytes
are ignored, and only reachable storage and stream entries participate in the
directory tree.

The opened `UG_PART/UG_PART` payload begins with:

```text
0x00..0x01   bytes `0d 01`
0x02..0x05   ASCII `UGII`
0x06..0x07   ASCII two spaces
0x08         UGII version byte
```

Clear Parasolid sections follow the UGII prefix. Each section begins with
`PS 00 00`, `description_length:u32 BE` at the section start plus 2, and a
printable description at plus 6. The description contains `TRANSMIT FILE`.
Sections are concatenated in stream order. A complete transmit header starts
the next section; the final section ends at the `UG_PART/UG_PART` stream
boundary. A description-shaped byte sequence without a complete printable
transmit header does not split a section.

The sections after the UGII prefix are clear sections or text-wrapped sections.
A text-wrapped section is a text header that ends with `**END_OF_HEADER`, zero
or more `*` bytes to the line end, the newline byte `0a`, an optional `+` byte,
and one zlib member with the integrity trailer of §3. The inflated member is
one complete transmit stream, which §3 classifies by its prologue.

---

## 3. Parasolid stream extraction

Text-wrapped envelope:

```text
**PARASOLID ... **END_OF_HEADER <zlib payload>
```

The partition zlib stream is preceded by `c0 d1 f1 ed`. Small zlib streams use repeating `<u32 BE count> 0x02000002` marker pairs. The wrapper-header counts are segment or record counts.

Each compressed member uses the zlib wrapper: a standards-conforming CMF/FLG
header, one DEFLATE stream, and the terminal big-endian Adler-32 of the complete
inflated bytes. The member boundary is the first successful zlib stream end and
includes the complete four-byte integrity trailer. A checksum mismatch,
truncated trailer, or DEFLATE error invalidates the complete candidate; partial
inflated bytes do not form a stream.

Inflated prologue text classifies each stream:

| Prologue bytes                                      | Stream kind         |
| --------------------------------------------------- | ------------------- |
| contains `(partition)`                              | partition           |
| contains `(deltas)`                                 | deltas              |
| contains `TRANSMIT FILE created by` without subtype | plain (cached body) |
| otherwise                                           | stream              |

Without a segment index, each complete zlib member whose compressed extent is
inside `/Root/UG_PART/UG_PART` is one embedded stream. The zlib end marker and
integrity trailer bound the member. The inflated stream has no minimum byte
length. With a segment index, the ordered segment wrapper selects the zlib
member and supplies the same compressed extent boundary.

### 3.1 Neutral-binary encoding

[`parasolid.md`](parasolid.md) §1 defines the binary transmit header and the
XMT index encoding.

### 3.2 Schema self-description

[`parasolid.md`](parasolid.md) §2 defines the base and embedded schema field
lists and the node sequence.

### 3.3 NX object-model framing

An indexed object-model section carries an entity-boundary array followed by an object count and object-ID array. Boundary slot zero is zero. Subsequent values are monotonic offsets relative to the section base. Object IDs in slots `1..count` pair with entity spans bounded by adjacent boundary values. In a size-framed part section, the ID table is followed by `(04|05|06) 01 text_length:u8 "NX "`.

An offset-only object-model store instead carries an absolute boundary array,
then a record count. Boundary slot zero bounds the store root/control block;
slots `1..count+1` bound column-storage blocks. These blocks have no individual
object identity. A block may split a string, fixed array, or field lane across
adjacent boundaries, so marker-shaped bytes inside one block do not define an
entity string or reference. Concatenating the column-storage blocks in boundary
order reconstructs the exact logical storage region; block boundaries add no
separator or padding. Block ordinals include the root/control block when it is
present: that block is ordinal zero and column blocks begin at one. A store
without a distinct root/control block numbers its first column block zero.

An offset-only store contains exactly one self-framed product/version header in
the combined control and first-data-block span:
`(04|05) 01 text_length:u8 "NX " version_text 00`. `text_length` equals the
printable text length plus two. Store metadata may precede the header inside
either bounded block. An ID-bounded store in a size-framed part section uses the
same header with first byte `04`, `05`, or `06`.

Class and member declarations before the boundary array use
`declared_length:u8 + name[declared_length-1] + first_registry_byte`, where
`declared_length` includes the first registry byte after the name. A registry token is one
of the following forms:

```text
direct       = value:u8                         # 00..7f
compact      = prefix:u8, low:u8                 # 80..8f
wide         = prefix:u8, value:u16 BE           # 90, a0..af, or f1
null         = ff
```

Direct tokens decode to their byte. Compact tokens decode to
`(prefix - 0x80) * 256 + low + 1`. Wide tokens decode to
`((prefix & 0x0f) * 65536) + value + 1`. The `+1` belongs to this registry
token family only; operation-header compact indices use their own zero-based
encoding. A null token has no value and consumes one byte.

The first byte after the name is the storage-token prefix. It is not a
standalone trailing code. The legacy `trailing_code` field and
`registry_suffix` form one byte sequence: `trailing_code || registry_suffix`.
The prefix selects the token width before the next token is read.

A complete `UGS::` class declaration has one storage token, one base token,
an eight-byte schema fingerprint, and one reference token in that order. A
complete `m_` member declaration begins with one storage token and one owner
token in that order. Null storage or base tokens, truncated tokens, and a zero
or null class reference do not form a complete class tail. A zero base token
denotes the root. A complete member head requires nonnull storage and a nonzero owner.
The complete member head ends immediately after the owner token. This boundary
requires neither a terminal marker nor a record-area pointer. Token widths are
selected by their prefixes; bytes after the owner do not belong to the head.
A final head retains both complete tokens when its owner joins the proven
same-section class registry. An incomplete token, null storage, or zero, null,
or out-of-range owner does not establish a complete head.

The decoded token values are registry metadata, not object-record identities
or field values. Within a bounded registry lane, a complete member head can be
followed by separate declarations with plain printable names. Each declaration
has the same length framing, a storage token, and a nonzero owner token that
joins a class in the same section. Bytes after a final complete head do not
supply a bound for a following plain-name declaration lane. The declarations must consume the bounded
post-member bytes exactly. They are independent fields, including when their
owners differ from the preceding member's owner. Incomplete or legacy declarations retain their raw trailing
bytes without being promoted to a complete registry layout. Declaration order
supplies section-local class and member identity.

The class reference token is a one-based ordinal into the maximal contiguous
raw `UGS::` reference-declaration run immediately before the class registry.
The run ends with `01`. Reference value `n` selects declaration `n - 1` in
that run; it does not select the declaration's raw code byte. A zero, null,
or out-of-range reference does not establish a join. Each reference declaration
retains its name, one raw code byte, and source offset. The eight-byte class
signature is one opaque value.

Registry owner tokens are one-based class ordinals. Owner value `n` selects
class ordinal `n - 1` in the same section. Reference-list declarations do not
increment class ordinals. A zero, null, or out-of-range owner does not bind a
member to a class.

A storage code does not identify one member. Distinct member names of one
class can share a storage code. One class can also declare the same member
name with distinct storage codes. Each declaration retains its own ordinal;
equal names or storage codes do not merge declarations.

Class and member declaration ordinals are local to one OM section. The containing
section base plus the declaration ordinal forms their identity; equal ordinals in
distinct sections do not identify the same class or member. Entity-record
ordinals are likewise local to the indexed section whose base governs the
external boundary array.

A compact-index lane is a concatenation of entries. Bytes `00..7f` encode their
unsigned value directly. A byte in `80..fe` followed by `low:u8` encodes
`(prefix - 0x80) * 256 + low`. Byte `ff` encodes a null entry and consumes no
following byte. A two-byte prefix without its low byte does not form a complete
lane.

A numeric expression table contains a `hostglobalvariables` root entity. Each expression entity contains:

```text
<handle:u8> 04 text_length:u8
"(Number [" unit "]) " name ": " expression "; " [comment]
00
```

`text_length` includes the leading marker byte, the complete text, and the trailing zero, so it equals the text length plus two. The nearest preceding `hostglobalvariables` marker starts the expression table; a later marker starts a distinct table even within the same directory entry. `unit` is a nonempty ASCII graphic label. `mm`, `in`, and `degrees` have neutral mappings: `mm` and `in` are lengths, the neutral length unit is millimeters, one inch is exactly `25.4` millimeters, `degrees` is angular, and the neutral angular unit is radians. Other unit labels remain native strings and do not produce a neutral typed value. An optional `comment` begins with `//` after the formula terminator and contains printable comment bytes with an optional line ending; it is not part of the formula. Parameter names use `p<decimal-index>` or `p<decimal-index>_<qualifier>`. The qualifier is nonempty and contains ASCII alphanumerics or underscores. The complete name is bounded on both sides by non-name bytes. The qualifier remains part of the parameter name; equal decimal indices with distinct qualifiers are distinct parameters. A context-free arithmetic expression over finite decimal scalars, parentheses, unary signs, `^`, `*`, `/`, `+`, and `-` supplies its evaluated value. Parameter references are atomic operands. Exponentiation precedes unary signs and associates right; multiplication and division precede addition and subtraction. Formula text retains ordered exact parameter-name dependencies; repeated references denote one dependency at its first occurrence. A dependency resolves only when its exact name and the consuming expression's declared unit identify one parameter in the same expression table. Acyclic formulas evaluate after same-unit dependencies have values. Equal names in distinct tables or distinct declared units do not conflict or cross-resolve. Ambiguous same-unit names within one table, cycles, references without a same-unit target, unknown names, calls, and noncanonical parameter tokens remain unevaluated.

---

## 4. Record framing

### 4.1 Fixed record families

Lengths are logical, before escape/large-index shifts. BODY and REGION lengths
are ownership prefixes, not complete instance lengths. Each code is a
Parasolid XT node type.

| Type | Name    | Length | Type | Name          | Length     |
| ---: | ------- | -----: | ---: | ------------- | ---------- |
|   12 | BODY    |     24 |   50 | PLANE         | 91         |
|   13 | SHELL   |     24 |   51 | CYLINDER      | 99         |
|   14 | FACE    |     39 |   52 | CONE          | 115        |
|   15 | LOOP    |     16 |   53 | SPHERE        | 99         |
|   16 | EDGE    |     32 |   54 | TORUS         | 107        |
|   17 | FIN     |     23 |   56 | BLEND_SURF    | 66 + shift |
|   18 | VERTEX  |     28 |   60 | OFFSET_SURF   | 31         |
|   19 | REGION  |     16 |  124 | B_SURFACE     | 23         |
|   29 | POINT   |     40 |  133 | TRIMMED_CURVE | 85 + shift |
|   30 | LINE    |     67 |  134 | B_CURVE       | 23         |
|   31 | CIRCLE  |     99 |  137 | SP_CURVE      | 33 + shift |
|   32 | ELLIPSE |    107 |   67 | SWEPT_SURF    | 53         |
|   38 | INTERSECTION |  31 |      |               |            |

Types carrying `node_id:u32` place it at record offset `+4` (after shifts). Every `u32` value is valid; node admission has no smaller numerical bound. FIN has no `node_id`. EDGE and VERTEX candidates with denormal tolerance (`abs(tol) < 1e-100`) are payload coincidences, not records. Every POINT coordinate is finite and its converted millimeter value is finite; no normality or model-magnitude condition applies.

In a terminated node sequence, a node keeps these field positions and roles
when its effective field list begins with the base fields of its type. Each
leading field has its base name, data type, extent, transmit flag, and
pointer class. BODY `owner` also keeps its role with pointer class 1040; its
base class is 101. Fields after the base fields do not move the base
positions.

A complete body-topology graph owns all of its fixed node frames. A typed XMT
slot also owns one unique fixed node of the required family: SHELL owns BODY and
REGION; FACE owns a surface carrier; EDGE and FIN own curve carriers; and
VERTEX owns a POINT. OFFSET_SURF, BLEND_SURF, TRIMMED_CURVE, and SP_CURVE extend
this ownership transitively through their typed support, spine, basis, pcurve,
and original-curve slots. A fixed-record-shaped byte run with no such owner is
not part of the body topology image.

A CHART and a type-141 record of five non-null references are also record
boundaries for a preceding fixed record. Attribute records of types 79 through 84
are record boundaries for a preceding fixed record. In a byte scan, a complete
type-81, type-82, or type-83 record that ends at a record boundary and spans at
most 16,384 bytes owns its bytes: a fixed-record-shaped byte run inside that record
is attribute data. The byte bound is a scan heuristic. Schema text and node fields
can read as an attribute tag with a large count, and the scan reads the nodes
inside such a longer span. The compact index 81, 82, or 83 of a complete fixed
record has the same two bytes as these tags, so those bytes belong to the fixed
record.

Type 38 is the XT `INTERSECTION` node. A first-use declaration may append
an `intersection_data` pointer to type 204 (`00cc`) `INTERSECTION_DATA`.
The type-204 declaration gives the node name `INTERSECTION_DATA`, description
`Intersection data`, and two fields: `uv_type` is a byte, and `values` is a
variable binary64 array. The array count precedes the node index. The
terminal ASCII `Z` (`5a`) ends that declaration; the first type-38 instance's
index follows it. It is not a separate node tag. Type 90 `GROUP` has the
two-byte nodetype `005a`.

Type 91 `MEMBER_OF_FEATURE` has logical length 20: `dummy_node_id:u32 +4`,
then the owning-feature, owner, next, previous, next-member, and
previous-member references. Its owner reference is non-null. A complete
`MEMBER_OF_FEATURE` frame and the type-38 inline schema header each begin a
record, so each bounds the fixed record before it.

Type 90 `FEATURE` has `node_id:u32 +4`, then the attributes, owner, next and
previous references, a one-byte type, and the first-member reference. Its owner
reference is non-null. A complete `FEATURE` frame also bounds the fixed record
before it.

### 4.2 Deltas-stream framing

A Deltas stream holds the main-line history of its paired partition as
backward deltas; replay (below) gives the state at each main-line mark.
A paired partition keeps its own input bytes. Raw Deltas
bytes do not enter Graph, NURBS, intersection, attribute, or native family
scanners. Primary-only Graph ownership remains a separate obligation.

The counted `PS` header names the 13006 base and has zero user-field words.
Its printable description contains `(deltas)`. A three-part schema token uses
the base directly. A four-part token also declares the maximum node kind and
uses embedded first-use information. The header precedes a status-free
PARTITION/current-PMARK prefix.

Embedded first use reads the schema metadata after the kind. `ff` selects the
base definition on that first use; an edit program selects its complete effective
field list. Subsequent instances use the shared plan; `ff` at their identity
position is part of the extended integer encoding. Plain-schema first use takes
its definition from the base. Unknown scalar descriptors stop the sequence even
when a zero count would hide them.

After the prefix, sections have this grammar. `T` is `00 01 00 01`.

```text
leading       = ordinary_node* T
map_section   = map_prefix ordinary_node* T
pmark_section = primary_pmark+ ordinary_node* T
stream_tail   = leading map_section (pmark_section map_section)* final_T
              | leading map_section (pmark_section map_section)* pmark_section EOF
```

An ordinary node has kind 2 or a kind from 5 through the declared maximum.
Kinds 1, 3, and 4 are not ordinary nodes. Kind 2 is WORKSPACE; its `ws` field is
a transmitted variable character array. Each ordinary node consumes its
established status-framed fields. A primary PMARK has kind 4 and the same
status-free fields as the prefix's current PMARK, without another declaration.
A PMARK section starts with one or more such nodes. A kind-4 head after its first
ordinary node is not a supported transition.

A map prefix consists of zero or more pairs `(nonnull_XMT, kind:u16 BE)`, followed
by `null_XMT, terminal_bytes:4`. Each kind is from 2 through the
declared maximum. The null XMT is `00 01`. Map XMT encoding is canonical: direct
zero, an extended zero quotient, and an `80 00` remainder are invalid. This
canonicality rule is local to map entries. The four terminal bytes take every
byte value, and the map ends after them. The six-byte map tail places null XMT
at `+0` and the terminal bytes at `+2`, relative to the end of the entry pairs.

After a closed leading section, a map section is required. After a closed map
section, a PMARK section or one exact final `T` is required. That final `T`
consumes the entire remaining input and has the neutral label
`FinalTerminator`. After a closed PMARK section, EOF completes the stream;
otherwise another map section is required. EOF after a closed leading or map
section is incomplete.

Each section stages its events, first-use definitions, and first-use lookup
state. Its closing `T` commits all three. A failed section changes none of the
committed collections. First-use state remains stream-global across closed
sections and includes earlier staged declarations within the open section.
EOF, malformed fields, or unsupported content inside an open section retains
the exact suffix from that section's start. A failure between sections retains
from the current cursor. Invalid headers and unsupported bases retain the whole
input. Type-looking bytes inside consumed fields are payload. No byte search,
reference match, complement interval, or repaired byte image establishes a
record start. PMARK counts and map tails frame no production.

Generic native output uses `parasolid_deltas_schemas` and
`parasolid_deltas_instances`. Enclosing productions use
`parasolid_deltas_metadata`, one row for each map prefix, primary PMARK,
section terminator, or final terminator. Each metadata row retains its stream
ordinal, inflated offset, byte length, SHA-256, and tagged production. A map
retains every ordered entry and its four terminal bytes. A PMARK retains every field.
A section terminator retains the closed section's kind and start offset.
Metadata spans do not overlap. Each definition is shared in memory and serialized
once, including custom type name and description. An instance row joins its
schema and retains its XMT, variable count, identity offset, and event range. It
does not copy the field values: the retained inflated stream holds them, and
extraction and source admission read them from it. Extraction reads floating
values as their bit patterns, so nonfinite and subnormal physical values are
preserved. Pointer value `1` is null, node identities exceed one, direct zero
and an extended zero quotient are invalid, and the independent pointer status is
`0` or `1`.

Physical coverage is the sequential owned prefix. A declaration plus first
instance contributes once; its schema metadata view does not add coverage.
The stopped suffix retains offset, length, and digest, with the original bytes
available in the retained stream. Extraction checks joins, cardinalities, ranges,
values, and hashes against that source. Reopened admission additionally needs an
re-read through the same sequential owner. Exact per-stream record-set
comparison authenticates identities, values, spans, digests, and absence,
including every metadata production. A hash alone cannot authenticate a mutated
effective plan or custom metadata. GROUP and REGION source projections
are derived from the same generic owned fields for their existing consumers.

A type-3 `PARTITION` instance contains `xmt, current_pmark:ref,
highest_id:u32 BE`. The identity belongs to the partition node;
`current_pmark` names its current type-4 `PMARK` node. `highest_id` is the
highest allocated persistent identifier, not an XMT index. The partition and
current mark have distinct identities; their indices need not be consecutive.
For an embedded schema, first-use schema information precedes each instance.
The schema-match byte `ff` selects the base field list for that node type.

A type-4 `PMARK` instance contains `xmt, preceding:ref,
first_following:ref, next_sibling:ref, prev_sibling:ref,
n_new_nodes:u32 BE, n_del_nodes:u32 BE, n_copy_mod_nodes:u32 BE,
delta_key:u32 BE, delta_is_forward:u8, identifier:u32 BE`.
Each reference uses compact or extended XMT encoding; `1` is the null value.
The node's own identity is non-null. `identifier` retains all 32 bits and is
distinct from the stream-local XMT identity. `delta_is_forward` is `0` or `1`.
The four preceding words count new, deleted, and copied-or-modified nodes and
identify the delta. A delta contains a unidirectional change between adjacent
partition marks and is associated with the succeeding mark. The transmitted
`delta_key` identifies the delta. Delta keys, PMARK XMT values, and persistent
identifiers have separate identity roles; their numeric values can coincide.

A PMARK scalar tail starts immediately after the five encoded indices. Its
21 bytes contain `n_new_nodes` at `+0`, `n_del_nodes` at `+4`,
`n_copy_mod_nodes` at `+8`, `delta_key` at `+12`, `delta_is_forward` at `+16`,
and `identifier` at `+17`. The logical byte precedes the full identifier; it
does not follow a fifth state word.

The initial partition mark is the unique mark with null `preceding`.
`first_following` names the first successor; `next_sibling` and `prev_sibling`
link the following marks with the same predecessor. A sibling is not a second
child. The main line follows the initial mark to the partition's current mark.
These relations define the partition's PMARK graph.

**Delta assignment.** The leading section and the first map section hold the
delta of the current mark. Each PMARK section and the map section after it
hold the delta of the section's last PMARK; the section's other PMARKs have
empty deltas. A PMARK section that ends the stream at EOF has the initial mark
as its last PMARK and holds no node. The delta of a mark `M` has three parts:
the node images of its leading or PMARK section, the entries of its map
prefix, and the node images of its map section. Following `preceding` from
the current mark reaches the initial mark through every main-line mark once.
The PMARK sections of the main line occur in that order or in the reverse
order, and the sections of marks off the main line can occur between them.

**Main-line replay.** Each main-line mark other than the initial mark has
`delta_is_forward` `0`, and its delta is backward. The backward delta of `M`
turns the state at `M` into the state at the `preceding` mark `P`. The images
of its leading or PMARK section are the restored nodes, absent at `M` and
present at `P`. Its map entries name the created nodes, present at `M` and
absent at `P`. The images of its map section are the older images: the images
at `P` of nodes present at both marks. The partition and every delta share
one node-index space. The state at the current mark is the partition. One
step removes the node of each map entry, adds each restored image, and then
replaces each node that has an older image by that image. Before the step,
each map entry names a present node of the entry's kind, each restored image
names an absent node, each older image names a node of its own kind that
remains after the removal, and no two restored images and no two older
images name one node. Every non-null pointer of every state resolves in that
state, and the state at the initial mark holds no BODY, FACE, EDGE, or VERTEX
node. A zero-length delta leaves the state unchanged.

**Forward deltas.** A mark with `delta_is_forward` `1` is off the main line.
Its `preceding` names a main-line mark or another mark off the main line.
Its delta is forward: it turns the state at `P` into the state at `M`. The
images of its PMARK section are the nodes present at `M` and absent at `P`.
Its map entries name the nodes present at `P` and absent at `M`. The images
of its map section are the images at `M` of nodes present at both marks.

**Feature join.** The GROUP nodes that the change from `P` to `M` creates are
the GROUP (kind 90) entries of the map of `M`. An operation body-write frame
that names one of these GROUPs as `group_node` (§7.1) places the operation at
`M`; the state before the operation is the state at `P`.


The first node of each declared type inserts the schema information from
section 3.2 between its type tag and its ordinary instance. The edit program
reconstructs the complete ordered effective field list. `Z` ends the metadata;
it does not end the node. A variable-length instance then stores its variable
count as a big-endian u32 before its non-null XMT identity. A fixed instance
begins with its non-null XMT identity. Only transmitted fields consume value
storage. Scalar extent zero consumes one value, extent one consumes the
instance count, and a greater extent consumes that fixed number of values.
An untransmitted variable field retains its descriptor and count but has no
value storage.

Every pointer value is a nonzero compact or extended XMT reference followed
by status `00` or `01`. Null pointer value `1` remains distinct from the
node's non-null identity. Characters and bytes occupy one byte, logicals are
`00` or `01`, short and word fields occupy two big-endian bytes, and integer
fields occupy four big-endian bytes. Integer projection preserves all source
bits. Real values occupy eight big-endian bytes. Interval, vector, and box
values contain two, three, and six binary64 bit patterns. A Deltas Hvec
contains eleven binary64 bit patterns in the order defined in section 6.3.
Schema metadata and first-instance values retain separate boundaries inside
one complete first-node span. A subsequent node or schema program owns its
own storage.

The BODY effective field order with both lattice fields is:

```text
highest_node_id, attributes_features, attribute_chains, lattice,
surface, curve, point, mesh, polyline, key, res_size, res_linear,
ref_instance, next, previous, state, owner, body_type, nom_geom_state,
shell, boundary_lattice, boundary_surface, boundary_curve, boundary_point,
boundary_mesh, boundary_polyline, region, edge, vertex, index_map_offset,
index_map, node_id_index_map, schema_embedding_map, child, lowest_node_id,
mesh_offset_data
```

This list has 36 fields. The 35-field list omits `boundary_lattice`. The
34-field list omits both lattice fields. The 29-field list also omits `mesh`,
`polyline`, `boundary_mesh`, `boundary_polyline`, and `mesh_offset_data`.
The 27-field list further omits `child` and `lowest_node_id`. Each list is
selected by its edit program; a following header does not bound a BODY tail.

The 27-field BODY has 20 pointers, two integers, two doubles, and three bytes.
The 29-field BODY has 21 pointers, three integers, two doubles, and three
bytes. The 34-, 35-, and 36-field forms have 26, 27, and 28 pointers,
respectively, with three integers, two doubles, and three bytes each. The
instance length is the XMT identity width, plus four bytes per integer,
sixteen bytes for the two doubles, three enum bytes, and the sum of each
pointer's XMT width plus one status byte. A pointer status of zero remains
part of that field. An extended pointer changes the instance length without
changing its field count.

`highest_node_id` is the upper bound on node identifiers in the body, not a
record count. `attribute_chains` references the LIST of attribute chains,
with one chain for each attribute definition used by the body. `surface`,
`curve`, and `point` head the construction-geometry chains.
`boundary_surface` and `boundary_curve` head the geometry chains attached
directly or indirectly to topology. `boundary_point` heads the points
attached to vertices. `ref_instance` heads the instances that reference the
body as a part. `region` heads the region chain at the infinite region;
`edge` heads the non-wireframe edges and `vertex` heads the vertices.

`res_size` stores the transmitted size-box value; `res_linear` stores the
transmitted modeller linear precision. `body_type` values are `1` solid,
`2` wire, `3` sheet, and `6` general. `nom_geom_state` values are `1` off
and `2` on. `state` and the referenced KEY do not determine the transferred
body geometry. The `shell` link is an obsolete shortcut to a shell in a
region. `index_map_offset`, `index_map`, `node_id_index_map`, and
`schema_embedding_map` are indexed-transmit fields; an ordinary unindexed
body has offset zero and null map pointers.

The REGION field list is `node_id, attributes_features, body, next, previous,
shell, frame, type, owner`. Its eight-field form omits `frame`; its seven-field
base form omits both `frame` and `owner`. `attributes_features` has pointer
class 1019, `body` and `owner` class 12, `next` and `previous` class 19,
`shell` class 13, and `frame` class 230. `next` and `previous` link the body's
region chain. `shell` heads the region's shell chain. `type` is `53` (`S`)
for a solid region or `56` (`V`) for a void region. Each pointer stores its
own nonzero XMT value and status; `1` is the null XMT value. The complete
instance ends after its final declared field. Four reference/status pairs
do not complete this node. A shell reference, null frame, type character,
and null owner remain REGION fields; they do not form a separate packet.

The INTERSECTION list is `node_id, attributes_features, owner, next, previous,
geometric_owner, sense, surface[2], chart, start, end, intersection_data`.
The V13 base list omits `intersection_data`. The appended field has pointer
class 204. `surface` is one fixed two-pointer field. The three following references and
`intersection_data` are separate fields. A following LIMIT schema and its
instance do not belong to this INTERSECTION instance.

The LIMIT list is `type, term_use, hvec[count]`. Its count precedes the XMT
identity. Each Hvec consumes its complete eleven-double carrier. The two
character fields and the count remain independent; they are not a fixed
`4c3f` marker followed by an uncounted numeric tail.

The base TRANSFORM list has nine transmitted fields: `node_id, owner, next,
previous, rotation_matrix[9], translation_vector, scale, flag,
perspective_vector`. The base `max_scale` field is not transmitted.
An appended `precision` pointer produces a ten-field list.
`translation_vector` and `perspective_vector` are three-double vectors.
`precision` is a status-framed pointer. Neither a constant matrix nor a
sentinel perspective vector changes those field roles.

The LIST list is `node_id, list_type, notransmit, owner, next, previous,
list_length, block_length, finger_index, finger_block, list_block`.
`list_type` is a byte and `notransmit` is a logical. The POINTER_LIS_BLOCK
list is `n_entries, index_map_offset, next_block, entries[count]`. Its
variable count precedes the XMT identity; `next_block` is independent of the
counted entries. These node names correspond to types 70 and 74.

The SWEPT_SURF (type 67) `owner` targets the SURFACE_OWNER union, pointer
class 1007; it is not a fixed BODY reference. Its `sense` is positive `2b` or
negative `2d`.

The fifteen-field WORLD list is `assembly, attribute, body, transform,
surface, curve, point, alive, attrib_def, attdef_list, highest_id, current_id,
index_map_offset, index_map, schema_embedding_map`. The eighteen-field list
inserts `mesh, polyline` before `alive` and appends `mesh_offset_data`.
The nineteen-field list additionally inserts `lattice` after `polyline`.
Every field except logical `alive` and the three u32 integer words is a
status-framed pointer. The pointer counts are eleven, fourteen, and fifteen,
respectively. Every first instance ends after its final declared pointer
status. The following production follows the enclosing section grammar.


A primary type-90 `GROUP`, named `FEATURE` in schemas 11004 and 13006,
contains `node_id:u32`, four pointers, `type:u8`, and a final pointer.
The pointers are `attributes_features`, `owner`, `next`, `previous`, and
`first_member`. Each uses the independently sized biased index encoding.
Primary pointers have no status bytes. The record ends immediately after
`first_member`, before the next type or node-sequence terminator. First-use
schema information precedes its XMT according to §3.2.

The public GROUP field `attributes_groups` is named `attributes_features`
in schemas 11004 and 13006. The public MEMBER_OF_GROUP field `owning_group`
is named `owning_feature` in those schemas. These pairs name the same fields.

`owner` references the owning part. `next` and `previous` chain groups and
attributes within that part. `attributes_features` starts the group's own
attribute chain. `first_member` references the first `MEMBER_OF_GROUP`
node. A member's `owning_group` points back to the group, and its `owner`
references the member entity. The member-chain directions and the entity's
attribute-chain directions are distinct pointer fields.

Each GROUP pointer has a nonzero biased index token. The owning-part pointer
is non-null; the other four pointers permit null XMT 1.

Type 91 is `MEMBER_OF_GROUP`, named `MEMBER_OF_FEATURE` in schemas 11004 and
13006. Its fields are `dummy_node_id:u32 BE`, `owning_group`, `owner`, `next`,
`previous`, `next_member`, and `previous_member`. The integer occupies four
bytes and is separate from the six pointer fields. The
`owning_group` and `owner` pointers are non-null; the four chain pointers
permit null XMT 1. A primary record uses six plain biased pointers and ends
immediately after `previous_member`.

The GROUP `type` names its allowed member family:

| Value | Family |
| --- | --- |
| 1 | INSTANCE |
| 2 | FACE |
| 3 | LOOP |
| 4 | EDGE |
| 5 | VERTEX |
| 6 | SURFACE |
| 7 | CURVE |
| 8 | POINT |
| 9 | Mixed |
| 10 | REGION |

The concrete member kinds are INSTANCE (11), FACE (14), LOOP (15), EDGE (16),
VERTEX (18), REGION (19), and POINT (29). CURVE comprises LINE (30), CIRCLE
(31), ELLIPSE (32), INTERSECTION (38), PE_CURVE (130), TRIMMED_CURVE (133),
B_CURVE (134), and SP_CURVE (137). SURFACE comprises PLANE (50), CYLINDER
(51), CONE (52), SPHERE (53), TORUS (54), BLEND_SURF (56), BLEND_BOUND (59),
OFFSET_SURF (60), SWEPT_SURF (67), SPUN_SURF (68), PE_SURF (120), and
B_SURFACE (124). Schemas 11004 and 13006 name kind 56 `BLENDED_EDGE`.
Every listed primary kind starts with a transmitted `node_id:u32 BE` field.
Kind 100 is TRANSFORM, not INSTANCE. BODY, SHELL, FIN, ASSEMBLY, and TRANSFORM
are outside the member union.

**Deletion framing:** complete enclosing fields own their bytes. A six-byte
`kind, xmt, 00 01` shape does not establish a deletion event. A node that the
change from `P` to `M` deletes is a restored node of the delta of `M`
(§4.2 "Main-line replay"); its frame, node index, and byte extent are those of
that node image.

---

## 5. Topology

### 5.1 Ownership graph

```text
body → shell → [region] → face → loop → fin → edge → vertex → point
                                    ↑ face → surface, edge → curve
```

**Common header** for analytic curve/surface types 30–32, 50–54: `attributes +8`, `owner +10`, `next +12`, `previous +14`, `group +16`, `sense +18`.

A FACE on a SPHERE with a null loop reference covers the whole sphere. Its body is closed although it has no EDGE. The neutral model bounds the face with a one-vertex loop at each pole. No face covers a PLANE, CYLINDER, or CONE whole, so a FACE with a null loop reference on one of them states no boundary; the neutral face is partial.

Fixed-record lengths are logical lengths before framing bytes. A frame begins at
the owned type tag, consumes its first-use schema information, reads the compact
or extended xmt, and then parses the complete family field grammar. Each
extended xmt in a field that the family grammar admits inserts two bytes before
the remaining logical fields and extends the frame by two bytes. The complete
frame therefore establishes every shifted field offset and the first byte after
the record.

At the first use of an unchanged base-schema type, `ff` is the schema-match
marker and the ordinary fields begin one byte later. At subsequent uses,
`ff` can begin an extended XMT. The stream-local schema ledger selects these
forms before the instance fields are decoded. Neither reading has priority
merely because both local field grammars are complete.

Topology node layouts (logical offsets, pre-shift):

| Type        | Fields                                                                                                                                                                                                                           |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| BODY (12)   | `node_id +4`; owner of shells/faces/edges/vertices                                                                                                                                                                               |
| SHELL (13)  | `node_id +4`, `attributes +8` (=1), `body_ref +10`, `next_shell +12` (=1), `first_face +14`, sentinels `+16/+18` (=1), `region_ref +20`, `face_anchor +22` (`1` or `first_face`)                                                 |
| FACE (14)   | `attributes +8`, `tolerance:f64 +10`, `next_face +18`, `prev_face +20`, `loop +22`, `shell +24`, `surface +26`, `sense +28`, `next_on_surface +29`, `prev_on_surface +31`, `next_front +33`, `prev_front +35`, `front_shell +37` |
| LOOP (15)   | `attributes +8`, `fin +10`, `face +12`, `next_loop +14`                                                                                                                                                                          |
| EDGE (16)   | `attributes +8`, `tolerance:f64 +10`, `fin +18`, `prev_edge +20`, `next_edge +22`, `curve +24`, `next_on_curve +26`, `prev_on_curve +28`, `owner +30`                                                                            |
| FIN (17)    | `attributes +4`, `loop +6`, `forward_fin +8`, `backward_fin +10`, `vertex +12`, `other_fin +14`, `edge +16`, `curve +18`, `next_at_vertex +20`, `sense +22`                                                                      |
| VERTEX (18) | `attributes +8`, `fin +10`, `prev_vertex +12`, `next_vertex +14`, `point +16`, `tolerance:f64 +18`, `owner +26`                                                                                                                  |
| POINT (29)  | `attributes +8`, `owner +10`, `next +12`, `prev +14`, `xyz:3×f64 +16` (meters)                                                                                                                                                   |
| REGION (19) | `node_id +4`; referenced by SHELL                                                                                                                                                                                                |

A **body-shape SHELL** requires the invariant fields `attributes`, `next_shell`, and `+16/+18` to equal `1`, non-null `body_ref` and `region_ref`, and a resolvable `first_face`. With null `face_anchor`, `FACE.next_face` defines a finite ownership chain whose members back-reference the SHELL. With non-null `face_anchor == first_face`, every FACE that back-references the SHELL belongs to it. The body and region references remain ownership identities when the stream omits the corresponding BODY or REGION record. FACE and EDGE `tolerance` decode as the sentinel `-3.14158e13` (`c2 bc 92 8f 99 6e 00 00`) or a positive finite meter value whose converted millimeter value is finite. The format imposes no magnitude bound on a tolerance. `FIN.curve` is non-null only on tolerant edges (tolerant-edge trims use TRIMMED_CURVE→SP_CURVE).

A FIN has one of two forms. An edge FIN has `sense` `+` (`2b`) or `-` (`2d`) and bounds the EDGE that `FIN.edge` names. A vertex-loop FIN has `sense` `?` (`3f`), `forward_fin` and `backward_fin` equal to its own xmt, null `other_fin`, and null `edge`; its `vertex` names the VERTEX at which its LOOP bounds the face. A vertex-loop FIN is the single FIN of its LOOP. The vertex-loop form is the complete grammar of a FIN with `sense` `?`.

Within one physical graph view, each fixed-record `(type, XMT)` identity is
unique. When a byte scan finds several complete records with the same identity,
the one record among them that ends at a record boundary transfers. When several
of them end at a record boundary, or none does, the identity is invalid and
transfers no node. Delta replacements are resolved before graph
construction and do not form duplicate identities.

For SHELL, FACE, LOOP, FIN, EDGE, and VERTEX, a non-null `attributes`
reference identifies the stream-local attribute list owned by that exact topology
record. The topology type and xmt together identify the owner. Attribute-list
identity does not assign a class, value, or presentation meaning until the
referenced list and its instances resolve.

### 5.2 Reference domains

- Ordinary BREP references (`FACE.surface`, `EDGE.curve`, `FIN.curve`, `VERTEX.point`, BLEND_SURF/INTERSECTION support refs) resolve within the same stream.
- SHELL ownership records resolve within the primary stream. A SHELL's non-null BODY and REGION references remain ownership identities when either referenced record is not serialized.

### 5.3 Topology assembly

| Entity   | Rule                                                                                                                                                                                                                                                                                                                                       |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| vertices | FIN-referenced VERTEX nodes; coordinates from same-stream POINT nodes                                                                                                                                                                                                                                                                      |
| edges    | one per EDGE node; `FIN.vertex` is the vertex at the end of its FIN, and a FIN begins at `FIN.other_fin → FIN.vertex`, or at `FIN.backward_fin → FIN.vertex` when `other_fin` is null; a forward `EDGE.fin` runs along its EDGE and a reversed one against it; the EDGE runs along its curve when the curve's common-header sense is `+` and against it when the sense is `-`; canonical start/end order follows the curve direction and each coedge sense is relative to that order; the carrier resolves through non-null `EDGE.curve`, otherwise through the owning `FIN.curve` |
| loops    | walked from `FACE.loop` through the null-terminated LOOP chain; each FIN ring closes at its first FIN with reciprocal forward/backward links; non-null partner FINs reciprocally reference one another and carry the same EDGE; a LOOP whose `fin` is a vertex-loop FIN of that LOOP is a vertex loop, and its boundary is the vertex at `FIN.vertex → VERTEX.point`; a vertex loop whose vertex has no resolved POINT is omitted from its FACE; a FACE from which a LOOP is omitted is partial |
| faces    | one per FACE node, with resolved surface when available; its orientation relative to an analytic surface's stored parameter frame is the composition of the FACE sense and the surface common-header sense                                                                                                                               |
| bodies   | one per validated body-shape SHELL                                                                                                                                                                                                                                                                                                         |

POINT is a geometric carrier. It becomes a topological vertex only through a validated `FIN.vertex → VERTEX.point` path. An unreferenced POINT is not a free vertex of an existing body.
Distinct fixed analytic carrier records retain physical record order within each point, surface, or curve family. A graph-bounded fixed analytic carrier and a scanner candidate at the same type-tag offset are one carrier; graph framing and XMT identity are authoritative.
An EDGE belongs to the assembled B-rep only when a FIN in a fully resolved owned LOOP references it.
If either endpoint's `FIN.vertex → VERTEX.point` path does not resolve, the EDGE and its dependent loop are omitted. The only coincident-endpoint exception is the explicit closed null-FIN witness: both FIN vertex references are null, both FIN links self-reference, and the FIN is its own forward and backward partner.
A non-null endpoint that has no resolved POINT remains unresolved; it does not
become the other endpoint or a ring-edge witness. Only null token `1` in
`FIN.other_fin` selects the forward-FIN fallback. Zero is an unresolved
reference and does not select that fallback. Procedural-curve endpoint
witnesses use the same partner-FIN incidence as the assembled EDGE.
An unresolved carrier placeholder belongs to the transferred model only when an
emitted FACE or EDGE references it. Fixed-record scanner candidates outside the
resolved body closure do not create free unknown carriers.
An edge's two serialized trim limits are an unordered interval. Canonical start/end order follows evaluation at the ascending limits. A periodic interval is then normalized by reducing its start modulo `2π` and preserving its nonnegative sweep; a seam-crossing interval therefore ends above `2π`.
The interval binds to the referenced typed curve only when evaluating its two limits reaches the edge vertices within the edge and vertex tolerances. A failed interval binding omits the parameter range but does not replace or discard the referenced curve carrier.
For a procedural carrier without a solved evaluator, the ascending native trim
interval remains authoritative and FIN incidence supplies endpoint order. Lack
of an evaluator does not replace an exact procedural construction with an
unknown carrier.

An EDGE may carry null curve reference `1` with a finite tolerance. With a null
owning `FIN.curve`, this is a tolerant intersection edge: its carrier is the
intersection relation between the two distinct surfaces reached through its
radial FIN pair, bounded by the EDGE vertices, within the serialized edge
tolerance. Transfer represents the relation as a procedural intersection
carrier with the two face surfaces, the ordered EDGE vertex positions, and the
serialized tolerance. The relation initially has no solved-curve parameter
interval and the EDGE therefore has no parameter range. When the endpoints
identify a constant-parameter boundary on a NURBS support and the corresponding
chart on the other support is coincident throughout the edge tolerance,
transfer assigns both charts the neutral interval `[0,1]` and assigns that
interval to the EDGE. The parameterization is atomic: both charts and their
common interval are present or all three are absent. Evaluation maps the common
parameter through both charts and succeeds only while the resulting support
points agree within the EDGE tolerance. Inverse parameterization on a
constant-parameter NURBS support extracts the exact rational isocurve from the
surface tensor product. Chart coincidence is certified over the complete
interval. Affine analytic charts and degree-one equal-weight NURBS isocurves
use the union of their exact knot breaks; endpoint agreement on each resulting
piece bounds the complete affine piece. Other rational isocurves subdivide
against the sum of the two model-space speed bounds; an interval is accepted
only when its midpoint separation plus the maximum possible travel to either
endpoint is within tolerance. Search exhaustion, non-finite evaluation, or an
interval that cannot be certified leaves the parameterization absent. A
supplied branch seed selects among repeated
model-space points; interval rejection uses a rational speed bound, and the
selected parameter must forward-evaluate through both support charts within
the EDGE tolerance. Transfer does not synthesize a model-space line between
the vertices. A null EDGE and FIN curve without exactly two distinct adjacent
support surfaces, two resolved endpoint positions, or endpoint incidence on
both surfaces within the EDGE tolerance remains carrierless.
A null `EDGE.curve` may instead have a non-null owning `FIN.curve`. The FIN
reference is the carrier path. When it resolves through
`TRIMMED_CURVE → SP_CURVE` whose original 3D curve is null, the SP_CURVE's
surface and pcurve define a procedural parametric surface curve. Its finite
domain is the trim interval, or the solved NURBS pcurve knot domain when the FIN
references the SP_CURVE directly. Each FIN of a tolerant edge can carry its own
curve. When the curve of the first FIN does not resolve, the curve of the radial
partner FIN is the carrier path. The first FIN of such an edge can be on a swept
surface; open item PS-44 holds the parameterization of that surface.
A FIN pcurve attaches to a coedge only when its `SP_CURVE.surface` and the
owning `FACE.surface` reference the same surface in the same physical stream,
and evaluation through that surface reaches both edge vertices within the
larger of the edge, vertex, and pcurve fit tolerances. Coincident surface
geometry does not establish this identity. A pcurve carried on a different
support remains part of the procedural curve construction but is not attached
to that face. This relation also applies to plane and quadric supports without
a chart. The serialized pcurve's control points, weights, and knots define its
parameter-space interior; endpoint inversion does not define that interior.
A body is solid when every assembled EDGE has exactly two FIN uses in that body. A body with faces and any edge-use count other than two is a sheet body.

BODY, REGION, and SHELL records contain no placement reference. POINT coordinates and the origins and axes stored by curve and surface carriers are part-model coordinates. An inline Parasolid body's part placement is therefore the identity transform.

Body-shape SHELL validation: invariant/ref predicate passes; `body_ref` and `region_ref` are non-null; `first_face`→FACE in the SHELL's stream. A null `face_anchor` requires the `FACE.next` walk to close at null with visited faces back-referencing the SHELL. A non-null `face_anchor` equals `first_face` and selects all FACE records that back-reference the SHELL.

**Periodic faces / closed edges.** Parasolid stores a periodic surface as one face. A full-circle/ellipse edge stores no trim interval or wrap-count field and references the bare CIRCLE/ELLIPSE. Its one-FIN loop has `forward_fin == backward_fin == self`. The FIN vertex is either a VERTEX shared by both edge ends or the null reference; the null form's canonical topological point is the analytic curve point at parameter zero. The full revolution has parameter identity `[0, 2π]`. Where the FIN vertex is null and the edge's curve is a bare CIRCLE or ELLIPSE with no trim interval, the decoder states that interval as the edge's parameter range, with the vertex at parameter zero at both ends. An EDGE with `curve == 1` has no curve record and is the surface-intersection locus of its incident faces. A null-vertex EDGE can have a partner FIN with a null loop, null forward and backward references, and a null vertex. This partner closes the EDGE at the same point as the FIN in the loop.

---

## 6. Geometry carriers

All geometric doubles are finite binary64 values in meters → ×1000 for mm, and their converted millimeter values are finite. The format imposes no model-magnitude bound. Directions and axes are unit vectors (not scaled); angular parameters are radians; linear curve parameters are meters of arc length.

### 6.1 Analytic curves and surfaces

Payload offsets are relative to the record's type tag, after the common header (§5.1).

| Type          | Payload                                                                              |
| ------------- | ------------------------------------------------------------------------------------ |
| LINE (30)     | point `+19`, direction `+43`                                                         |
| CIRCLE (31)   | center `+19`, normal `+43`, x_axis `+67`, radius `+91`                               |
| ELLIPSE (32)  | center `+19`, normal `+43`, x_axis `+67`, major `+91`, minor `+99`                   |
| PLANE (50)    | origin `+19`, normal `+43`, x_axis `+67`                                             |
| CYLINDER (51) | origin `+19`, axis `+43`, radius `+67`, x_axis `+75`                                 |
| CONE (52)     | origin `+19`, axis `+43`, radius `+67`, sin_half `+75`, cos_half `+83`, x_axis `+91` |
| SPHERE (53)   | center `+19`, radius `+43`, axis `+51`, x_axis `+75`                                 |
| TORUS (54)    | center `+19`, axis `+43`, major `+67`, minor `+75`, x_axis `+83`                     |

Every analytic normal or axis and its x-axis are finite unit vectors with an absolute dot product below `1e-6`. A non-unit or non-orthogonal frame rejects the analytic carrier.

Each extended reference in the five-reference common header shifts the analytic payload and record end by two bytes. The shifts accumulate across the header. Analytic scanner candidates use this same complete fixed-record frame as graph-owned carriers; a candidate is not admitted from a payload field shift alone. Bytes before that shifted end remain owned by the record and cannot open another analytic carrier.

Validity gates: CIRCLE, ELLIPSE, CYLINDER, and SPHERE radii are positive. ELLIPSE has `major >= minor`. CONE reference radius is nonnegative. Each of `sin_half` and `cos_half` is in the open interval (0, 1), and `|sin_half² + cos_half² − 1| ≤ 1e-9`. The half-angle is `atan2(sin_half, cos_half)`. SPHERE has a unit axis. TORUS major and minor radii are positive, and the minor radius can equal or exceed the major radius.

**OFFSET_SURF (60):** discriminator byte `+19` (`V`/`I`/`U`), `true_offset:u8 +20` (`0`/`1`), base surface ref `+21`, finite `offset_distance:f64 +23` (meters). The discriminator values are `V` valid, `I` invalid, and `U` unchecked. The discriminator records the surface check status. `true_offset` is an unused serialized logical field. Neither field selects U/V parameter reversal; OFFSET_SURF inherits its support’s parameterization and has the same surface sense as its support. The signed distance follows the support’s sense-oriented normal. Surface `P = base(u,v) + offset_distance · unit_normal(u,v)`. Outside a B_SURFACE support's active knot rectangle, clamp each out-of-domain parameter to its nearest boundary value and continue from that boundary point in the boundary tangent plane: `base(u,v) = base(uc,vc) + (u-uc)·Pu(uc,vc) + (v-vc)·Pv(uc,vc)`. The continued offset uses the B_SURFACE-oriented boundary normal. The format imposes no magnitude bound on the finite distance. In the primary schema, `offset_distance` is followed by `scale:f64`, an internal-use field which may be null. The status-framed deltas form continues with one finite `state_scalar:f64 BE`; the null-real sentinel has bits `c2bc928f996e0000`. The state scalar's field role is unassigned. For a B_SURFACE base, the parametric unit normal comes from the rational quotient rule:

```text
Pu = (Au·W − A·Wu)/W²,  Pv = (Av·W − A·Wv)/W²,  normal = normalize(Pu × Pv)
```

An OFFSET_SURF used by a FACE transfers as a procedural surface carrier. The carrier and offset construction reference each other and the carrier references a complete typed source record. The source record retains the discriminator, true-offset flag, base-surface reference, signed millimeter offset, and inflated-stream offset. Model evaluation follows the base reference recursively, computes the normalized parameter-tangent cross product, and applies the signed offset; cyclic base graphs do not evaluate.

A graph-only OFFSET_SURF produces a FACE-owned B_SURFACE cache when exactly one construction and exactly one cache satisfy the full-domain fit contract. A B_SURFACE support with positive weights has a constant oriented normal when its control net is a separable planar translation grid, every consecutive U increment is a positive multiple of one nonzero U direction, every consecutive V increment is a positive multiple of one nonzero V direction, the two directions are independent, and every derivative knot denominator is positive. A candidate cache with identical degrees, knots, counts, weights, and periodicity is a full-domain fit when every cache pole differs from the corresponding support pole plus the signed normal translation by at most the document linear tolerance. The maximum pole residual is the cache-fit tolerance because the surface residual is a convex combination of the pole residuals. Ambiguous construction-to-cache relations do not transfer.

For a nonplanar support, every weight is finite and strictly positive. The homogeneous position and weight control nets and their first and second U/V derivatives bound the rational support partials by the quotient rule over the complete active knot rectangle, including periodic directions; the minimum pole weight is a positive lower bound for the evaluated weight. A cache with the same active parameter rectangle and periodicity may use a different spline basis. For a shared basis and weights, the same construction applied to the weighted cache-minus-support poles bounds the rational residual derivatives. For differing bases, the sum of the independently bounded support and cache derivatives bounds the residual derivative. Let `N = Pu × Pv`, with derivative bounds `|Pu|≤U`, `|Pv|≤V`, `|Puu|≤UU`, `|Puv|≤UV`, and `|Pvv|≤VV`. Then `|Nu|≤UU·V + U·UV` and `|Nv|≤UV·V + U·VV`. Adaptive subdivision begins on every nonempty U/V knot-span product. At each rectangle, the midpoint value of `|N|` minus its two derivative bounds times the parameter half-widths must be a positive lower bound `m`; the unit-normal derivative bounds are then `|Nu|/m` and `|Nv|/m`. The rational residual-derivative bounds plus the signed unit-normal-derivative bounds give directional Lipschitz bounds for cache error. A rectangle is a full-domain fit when its evaluated midpoint error plus each directional bound times its parameter half-width does not exceed the document linear tolerance. Every rectangle subdivides on the larger unresolved directional contribution, or on the other axis when the preferred binary64 interval is indivisible, until it certifies or both intervals are indivisible. The largest certified rectangle bound is the cache-fit tolerance. A nonpositive weight, mismatched active parameter rectangle or periodicity, discontinuous derivative knot denominator, malformed basis, nonfinite evaluation, or a fully indivisible uncertified rectangle rejects the cache relation.

### 6.2 B-spline carriers (B_SURFACE 124 / B_CURVE 134)

B_SURFACE / B_CURVE are compact: header through sense `+18`, then `nurbs` ref `+19` and `data` ref `+21` (both large-index capable). B_SURFACE sense `+` selects the parametric normal `normalize(Pu × Pv)` and sense `-` selects its negative without changing the point parameterization. The full NURBS resolves through support records:

| Type | Tag    | Role                                                                                                                                                        |
| ---: | ------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------- |
|   45 | `002d` | B-spline control values (`BSPLINE_VERTICES`): `double_count`, xmt, `double_count × f64`                                                                    |
|  125 | `007d` | B-surface data (`SURFACE_DATA`)                                                                                                                             |
|  126 | `007e` | B-surface descriptor: `u_periodic +4`, `v_periodic +5`, `u_degree +6`, `v_degree +8`, `u_pole_count +10`, `v_pole_count +14`, U/V knot types `+18/+19`, distinct-knot counts `+20/+24`, rational `+28`, U/V closed `+29/+30`, form `+31`, vertex dimension `+32`, control-value/mult/knot refs |
|  127 | `007f` | multiplicity arrays (`alloc`, ref, `alloc × u16`)                                                                                                           |
|  128 | `0080` | knot arrays (`alloc`, ref, `alloc × f64`)                                                                                                                   |
|  135 | `0087` | B-curve data (`CURVE_DATA`)                                                                                                                                 |
|  136 | `0088` | B-curve descriptor: `degree +4`, `pole_count +6`, `dimension +10` (2=UV, 3=XYZ), distinct-knot `+12`, knot type `+16`, periodic/closed/rational `+17/+18/+19`, curve form `+20`, control-value/mult/knot refs from `+21`                  |

Types 45, 125, 126, 135, and 136 may place an `ff` envelope escape before their
count or xmt. This shifts every subsequent logical field by one byte. The
type-126 and type-136 `bspline_vertices` field names the type-45 node that holds
the control values; the type-124 and type-134 `data` field names the type-125 or
type-135 node. Multiplicity and knot references in type 136 are
sequential encoded xmts, so an extended multiplicity reference shifts the knot
reference. Type 136 admits dimensions 2, 3, and 4; dimension 4 is homogeneous
three-dimensional control data. The periodic, closed, and rational fields are
binary logical bytes; the curve-form field is one byte. The curve-form byte
does not select reference cardinality. The status-framed form has three
`ref, 00` entries ordered as control-array, multiplicity, and knot references. Every reference is
non-null and may use compact or extended XMT encoding. The complete form ends
after the knot-reference status.

Control-grid stride = `double_count / (u_pole_count · v_pole_count)`; `3` = non-rational xyz and `4` = rational xyzw. A complete status-reference descriptor's declared vertex dimension and rational logical must agree with that stride. Within one physical stream, each support-record XMT is unique. A merged partition-and-delta view may contain compact and status-framed descriptors with the same XMT. They denote one descriptor only when their degree, pole counts, dimension or directional knot types, distinct-knot counts, and control-value, multiplicity, and knot references agree; any differing field rejects the descriptor. In each direction, degree is less than pole count and multiplicities satisfy `sum(mults) = n_poles + degree + 1`. Pole-grid ordering is u-major.

The type-126 `u_periodic` and `v_periodic` bytes are binary logical flags at `+4` and `+5`, after the optional envelope/index shift. The bytes at `+18` and `+19` are U/V knot-type values, not periodicity flags. Type 136 stores its knot type at `+16` and its periodic logical flag at `+17`. A type-136 dimension-2 carrier is a pcurve and uses the same periodic flag. Knot types use the Parasolid values `1` = unset, `2` = non-uniform, `3` = uniform, `4` = quasi-uniform, `5` = piecewise Bézier, and `6` = Bézier ends. Knot type is admission metadata only; it does not determine rationality, periodicity, parameter direction, or control-grid stride. A type-136 dimension-4 carrier is homogeneous. For other dimensions, rationality comes from the declared rational logical when the descriptor carries one, and otherwise from the control-grid stride. A type-136 dimension-3 carrier with the rational logical set is a pcurve with homogeneous `(u·w, v·w, w)` control points.

Degree, pole-count, and distinct-knot-count fields have no additional numeric ceiling beyond their encoded integer widths. The basis cardinality and the complete counted control, multiplicity, and knot lanes are the validity bounds. Multiplicity and knot arrays hold at least the distinct-knot count of entries, and every entry past that count has zero multiplicity. Every distinct knot has a positive multiplicity, and the expanded knot count is exactly `pole_count + degree + 1` in each direction. Every weight is positive.

#### 6.2.1 Swept surface (SWEPT_SURF 67)

**SWEPT_SURF (67):** header through sense `+18`, section curve ref `+19` (large-index capable), unit `sweep` vector `+21`, `scale:f64 +45`, length `53`. Transfer gives a linear sweep of the section curve along `sweep × scale`, in millimetres. The header sense gives the face normal in the same way as an analytic surface. Open item PS-44 holds the surface parameterization.

### 6.3 Procedural intersection curves (type 38)

NX stores freeform edges and blend rails as construction relations with branch witnesses. The modern type-38 record has a compact header through sense `+18` and five construction xmt references at `+19,+21,+23,+25,+27`. A first-use declaration that appends `intersection_data` adds a sixth reference at `+29`; without that declaration the record ends after `+27`, as in older schemas such as `SCH_2400143`. A byte scan reads every type-38 record after that declaration in its stream with six references. A type-38 record that no such declaration precedes has five references when a record tag is at the sixth reference and no record tag is after it.

The neutral curve carrier references a complete typed source record. The source record retains the five common-header references, orientation sense, construction references, and the type-38 nodetype’s inflated-stream offset. First-use and subsequent instances share one type identity.

A type-38 edit appending the type-204 pointer has this complete declaration:
`00260c43434343434343434343434111696e74657273656374696f6e5f6461746100cc00015a`.
Its final byte is ASCII `Z`, the end of the schema-edit program. The first
instance begins immediately afterward, with compact references in a partition
or plain transmit stream and reference/status pairs in a Deltas stream. A
later unrelated `5a` byte is not an instance of that declaration. Subsequent
instances begin with the ordinary two-byte nodetype `0026`.

`cache_fit_tolerance` belongs to a separately solved 3D curve cache. An intersection represented directly by its procedural construction has no cache-fit tolerance; its incident edge tolerance bounds support-chart completion and transfers to each derived pcurve fit contract.

CHART_s, term-use, support-UV, and blend-bound XMT identities are unique within one physical stream. A duplicate identity rejects that auxiliary relation. A second chart record may supply native parameters and support-UV lanes only when its point count and model-space points agree with the geometric chart within the larger chordal tolerance. Unselected Deltas CHART_s records do not replace primary charts or supply auxiliary geometry inputs.

The stream-local intersection-construction identity is the type-38 XMT. A
first-use schema declaration and an ordinary subsequent nodetype do not create
separate construction families or identity namespaces. A selected image has
one construction per XMT. Duplicate XMTs leave that construction unresolved,
including records with identical fields. Record spelling provides no priority. Repeated XMTs in a Deltas aggregate are
images at different main-line marks. Their chart, supports, witnesses and sense
belong to the type-38 node of the replayed state that holds the image (§4.2
"Main-line replay"). Physical order alone does not identify a state; the paired
partition supplies the current image.

The chart/start-term/end-term witness slots `ref[2:5]` are atomic: all three are null reference `1`, or all three are non-null. Mixed null and non-null witness slots do not form a complete intersection witness relation. Type-38 common-header `attributes` is null reference `1`. Deltas type-38 pointer fields carry binary status bytes (`00` or `01`); the status is separate from the reference identity.

A topology-referenced record with a non-null chart reference that does not resolve remains a typed unresolved intersection only when at least one serialized support resolves as a surface and its endpoint relation is independently witnessed by both term-use records or by one unique edge-endpoint pair. The all-null witness form remains a typed construction when a serialized support resolves. A type marker with no resolved support, or with a non-null unresolved chart and no endpoint relation, is not an intersection construction.

When the chart is absent, two resolved distinct serialized supports and one
unique carrying EDGE establish a bounded tolerant-intersection relation. The
EDGE supplies its ordered endpoint positions and positive finite tolerance.
The carrier retains no parameterization or parameter range until both support
charts are established. Missing, repeated, or equal supports, multiple carrying
edges, unresolved endpoint positions, and absent or invalid EDGE tolerance do
not establish this bounded relation.

For a planar support, inverse mapping of the two distinct EDGE endpoints defines
one affine line pcurve candidate over the neutral interval `[0,1]`. The
candidate is a bounded parameterization only when a directly evaluable affine
3D carrier reproduces it at the union of the carrier breakpoints and the
support breakpoints within the EDGE tolerance. Endpoint agreement alone does
not establish the candidate. Two accepted planar candidates must also have
coincident model-space images throughout the interval. Forward evaluation
requires both support points to agree. Inverse evaluation projects onto the
exact model-space line and accepts the parameter only after the two-support
forward check. A procedural carrier without a directly evaluable affine 3D
carrier remains unresolved.

For a cylindrical or conical support, the two endpoint inverses establish a
generator pcurve only when fixing the first endpoint's azimuth and varying the
axial parameter reproduces both EDGE endpoints within tolerance and a directly
evaluable affine 3D carrier reproduces the generator at every affine break.
The resulting chart is linear in the common parameter. Its inverse recovers
the analytic surface parameters, solves the axial affine map, and applies the
complete two-support forward check. Other cylindrical and conical endpoint
relations do not become generator charts.

A FIN-carried SP_CURVE is a serialized terminal-branch witness when its original-curve reference resolves to the same type-38 construction and its support reference is the FIN's FACE carrier. Two such witnesses establish the bounded parameterization when exactly one belongs to each ordered support, their effective trimmed parameter intervals are bit-identical and increasing, both interval endpoints reproduce the ordered EDGE vertices within the EDGE tolerance, and the sum of their finite SP_CURVE fit tolerances does not exceed the EDGE tolerance. The shared interval becomes the EDGE and tolerant-intersection parameter range. A witness running from the second EDGE vertex to the first is reflected over the shared interval before transfer. When both endpoint orders match, exactly one orientation must have a positive model-space tangent alignment with the 3D carrier at the interval start. Line, circle, harmonic, hyperbolic, polar-harmonic, polar-NURBS, and ordinary NURBS carriers have an exact reflection over any finite interval. A signed offset reflects its basis and negates its distance. Ellipse, parabola, and hyperbola carriers reflect without changing family when the interval endpoints sum exactly to zero; their positive transverse axes reverse. Over any other finite increasing interval, an ellipse reflects as exact first-order cosine/sine coefficients, a parabola as the exact degree-2 non-rational NURBS polynomial, and a hyperbola as exact first-order hyperbolic-cosine/hyperbolic-sine coefficients over that same interval. The two canonical pcurves retain their exact geometry; their fit contracts bound their separation throughout the interval through their common original curve. Missing, repeated, differently bounded, unreflectable, endpoint-inconsistent, or insufficiently precise witnesses do not select a branch.

| Ref | Role                                                                                       |
| --- | ------------------------------------------------------------------------------------------ |
| 0/1 | primary support surface + type-59 second-support bridge (order set by the `0x00cc` marker) |
| 2   | `0x28` CHART_s seed/control polyline                                                       |
| 3/4 | `0x29` term_use start / end endpoint                                                       |
| 5   | `0x00cc` values-array (support UV parameters)                                              |

Type-38 constructions use the type-204 `0x00cc` marker to
associate values with the original serialized support slots. Marker 2 stores
one `(u,v)` lane for reference 0. Marker 3 stores one `(u,v)` lane for reference
1 and makes that support primary. Marker 4 stores `(u0,v0,u1,v1)` tuples for
references 0 and 1 in that order and preserves support order. Normalizing a
marker-3 construction changes the support association, not the scalar order
within its values array. The opposite reference can name a type-59 bridge to
the second surface.

Without one unique values array, the construction retains its serialized
reference order. Missing or repeated arrays do not supply a selector.
Sentinel-bearing or unevaluable lanes do not establish a validated pcurve.

When completing a support lane, a complete finite serialized values lane for
the same established support precedes inverse candidates when its sample count
matches the chart and every sample forward-evaluates within the effective
chart and cache fit tolerance. A constant UV curve cannot represent spatially
distinct chart points, so such a derived lane does not complete the support at
any numerical tolerance. Native values retain their raw identity. A sample certificate does not establish a continuous
inverse or resolve indistinguishable branches.

When exactly one serialized support is null, an edge using the construction
supplies the missing support if its incident face surfaces contain exactly one
surface not already named by the construction. That unique complement occupies
the null support slot. Two null slots or more than one unmatched incident
surface do not establish support order and remain unresolved.

After support completion, an incident FIN supplies a missing support-UV chart
when its coedge has a validated pcurve, its owning face uses that exact support
surface, and no second distinct pcurve satisfies the same curve/surface pair.
The pcurve geometry transfers into the matching construction side.

Support and chart incidence is evaluated over the complete decoded model across
all decoded Parasolid streams in the part. The loop, face, edge, coedge, pcurve, and
intersection-construction identity joins are not limited by stream order. A
relation completed by a later stream is admitted when the complete model is
evaluated. A derived coedge pcurve retains the stream identity of its owning
coedge and requires one unique construction chart plus the validated endpoint
contract for that coedge; a chart from another stream does not supply ownership.

**CHART_s (`0x28`):** branch selector and native-parameter certificate:

```text
00 28 [ff] count:u32 BE  xmt
base_parameter:f64  base_scale:f64  chart_count:u32  chordal_error:f64  angular_error:f64
parameter_error[2]:f64   (sentinel pair -31415800000000.0)
count × Hvec              (Hvec block always starts at pre+52, pre = end of count+xmt)
```

The counted description in the physical Parasolid transmit header selects the Hvec row width. The big-endian u32 at offset 2 after `PS` counts the description bytes that start at offset 6. A `TRANSMIT FILE (partition)` description or a `TRANSMIT FILE created` description without a subtype selects **`xyz3`**: 24-byte `(x,y,z)` rows in metres. A `TRANSMIT FILE (deltas)` description selects **`ext11`**: 88-byte `(x,y,z, p3,p4,p5,p6, tx,ty,tz, t)` rows. The schema token and record-local coordinates do not select the width. A malformed or unrecognized description, including `MESH FILE`, does not establish a Hvec layout. Layout selection precedes the semantic checks for a unit tangent and strictly increasing native `t`; failure of those checks does not select another row width. The two ext11 surface-parameter lanes are `(p3,p5)` and `(p4,p6)`. A non-sentinel lane belongs to a support when evaluating every lane pair on that support reproduces the corresponding chart point within `chordal_error` and no other support satisfies the same lane. Two assigned lanes address distinct supports. When exactly one of two complete lanes has a unique support assignment, the other lane belongs to the other distinct support. A sentinel-bearing, multiply matching, non-evaluating, or conflicting lane otherwise supplies no support chart. For an `xyz3` chart, `t_0 = base_parameter` and `t_{k+1} = t_k + chord_k · base_scale`, with chords in metres. An `ext11` chart retains its serialized native `t` values; accumulated chords do not replace them. `chordal_error` defines the verification tolerance for chart-hosted carriers. A chart with points on one straight line can state a `chordal_error` of zero, because the points give the line exactly. A curved chart states a positive `chordal_error`. `base_parameter` is finite, and `base_scale` is finite and nonzero. Procedural-spine charts have `chart_count == count`, sentinel `parameter_error`, and finite non-zero `base_scale`. When `xyz3` and `ext11` records have the same xmt, count, and point sequence within the larger chordal error, the `ext11` native `t` sequence and surface-parameter lanes govern the shared chart carrier.

The leading count is positive and the complete Hvec lane is the record boundary. A chart carrier requires at least two distinct model-space points. No additional numeric ceiling applies.

Each physical direct or escaped CHART_s record remains a distinct typed source record, including duplicate XMT records. It retains both counts, all preamble scalars, the sentinel pair, ordered points, ext11 parameter and UV lanes, Hvec layout, framing, and inflated-stream offset. Carrier construction merges compatible duplicate XMT records only after retaining them separately.

**LIMIT (`0x29`, inserted field `term_use`)** records contain a leading count,
XMT, the one-byte limit type and inserted one-byte `term_use` field, and exactly
that many Hvec rows. Their two bytes form the endpoint discriminator.
Form `L?` has count `1`; forms `TF` and `TS` have count `2`. Older schemas, such
as `SCH_2400143`, store the limit type alone. Their one-byte forms are `L` with
count `1` and `T` with count `2`. Form `L` before a coordinate that starts with
byte `3f` has the same two bytes as form `L?`. The form is the one whose rows end
at a record tag. The count and
discriminator remain separate fields. Partition `xyz3` rows
contain three model-space coordinates in metres. Deltas `ext11` rows contain
`x, y, z, u0, u1, v0, v1, tx, ty, tz, t`, all big-endian binary64. The support
parameter pairs are `(u0,v0)` and `(u1,v1)`. Only `x,y,z` are model lengths and
convert to millimetres. UV values, tangent components, and native `t` remain
unscaled. A missing UV component retains the sentinel `-31415800000000.0`.
Each row must be complete and finite; an `ext11` tangent has unit length
within `1e-9`, without normalizing the stored components. The record ends after its last row,
including the second point in a count-2 partition record.

A LIMIT whose stream schema has no inserted `term_use` field holds the
leading count, XMT, the one-byte limit type, and the Hvec rows. Its rows start
directly after the limit type.

The first Hvec identifies the exact hard limit or singularity. A terminator's
second Hvec selects a nearby branch point; it is distinct from the singularity
and can coincide with a chart endpoint while the singularity lies outside the
chart. Its native parameter is distinct from the singularity parameter. A
chart's accumulated chord length does not replace either serialized parameter.
The typed source record retains all rows, their layout, count, form, framing,
and inflated-stream offset. Its identity includes the source offset; duplicate
XMT records remain distinct source records. A tag inside an owned Deltas field does not identify a separate LIMIT.

The chart-backed carrier's hard-point admission requires each resolved hard
limit (`ref[3]` start, `ref[4]` end) to lie within CHART_s `chordal_error` of the
corresponding chart endpoint. A branch selector alone does not satisfy this
hard-point admission. When a term reference does not resolve, exactly one EDGE
must carry the intersection curve, both edge vertices must resolve through
VERTEX and POINT, and exactly one ordering must match the chart endpoints
within `chordal_error`. The matching topology point replaces only the missing
term witness. Direct tagged, `0xff`-escaped, and descriptor-inline record framing
is retained. Within one physical stream a duplicate term-use XMT invalidates
that endpoint identity for carrier construction. Unselected Deltas records do not replace primary endpoint witnesses.

**`0x00cc` values-array** packs support UV samples by marker byte:

| Marker | Packing | Meaning                                                       |
| -----: | ------- | ------------------------------------------------------------- |
|    2/3 | `2·n`   | `(u,v)` on support 0                                          |
|      4 | `4·n`   | `(u0,v0,u1,v1)`: first pair on support 0, second on support 1 |

The typed source record retains the scalar count, marker, ordered scalar lane, direct/escaped/descriptor-inline framing, and inflated-stream offset. Tuple grouping derives only from the marker and never reorders the serialized lane.

The value `-31415800000000.0` is a missing-parameter sentinel. Preserve the
tuple position and test for the sentinel before converting surface parameter
units. A serialized support lane transfers only when every evaluable lane point
reproduces its corresponding 3D chart point within the effective chart
tolerance. A finite lane that demonstrably misses the chart supplies no support
pcurve and remains eligible for independent inversion or coupled continuation.

CHART_s and its serialized or uniquely topology-backed endpoint witnesses define the bounded 3D carrier independently of the values-array. A null, sentinel-bearing, or count-mismatched values-array omits the corresponding pcurve; it does not invalidate the 3D chart carrier. A missing endpoint without a unique topology-backed match rejects the carrier atomically.

When independent support inversion still leaves a procedural support lane incomplete and that lane retains a finite non-sentinel first parameter pair, a transverse support pair continues the chart-selected intersection branch in the combined parameter space `(u0,v0,u1,v1)`. The retained pair seeds the unresolved support and the first chart point seeds the other inverse parameterization. Each later chart point is inversely mapped on both supports using the preceding corrected pair as the branch seed. Periodic analytic coordinates are lifted by integral periods to the representative nearest the preceding corrected coordinate. A periodic B_SURFACE uses the difference between its active knot-domain endpoints as its period; evaluation and first derivatives reduce an unwrapped coordinate modulo that period. OFFSET_SURF inherits the periods of its recursive support. The null vector of the three-row surface-equality Jacobian supplies the parameter-space tangent, and its mapped model-space direction must agree with the chart chord. When a tangential support pair makes that null vector non-unique, the chart chord independently maps into each support tangent plane; both normalized mapped tangents must reproduce the chord direction within `1e-8`, and identical support identity is rejected. Correction solves the three surface-equality equations plus the predictor's tangent-normal hyperplane. Every corrected support pair evaluates to one common model point and that point lies within `chordal_error` of the corresponding chart point. A rank-deficient predictor that does not already satisfy surface equality, reversed or stationary progress, non-finite steps, non-convergence, or a chart-tolerance failure rejects the coupled derived completion atomically.

Each CHART_s point first maps independently through one support carrier's inverse parameterization. Analytic planes, cylinders, cones, spheres, and tori use their closed-form inverse. A positive-weight NURBS surface decomposes over every nonempty knot-span product into rational Bézier patches in homogeneous residual coordinates relative to the model point. The Euclidean residual control hull of each patch bounds its squared distance from the origin. Tensor de Casteljau subdivision at each parameter midpoint produces child patches with exact inherited domains. Branch-and-bound retains every patch whose lower bound can equal the best evaluated upper bound and subdivides until the patch squared-distance range is within the square of the governing geometric fit tolerance or its parameter interval is indivisible. When no geometric fit tolerance governs the inverse, binary64 arithmetic tolerance supplies this threshold. Safeguarded refinement remains inside the candidate patch; failed refinement retains the evaluated patch midpoint as its upper-bound witness. The closest solution is selected over the complete bounded knot domain to the governing tolerance, and each point after the first uses the preceding solution only to select between equal-distance solutions. A finite non-sentinel serialized point at the same ordinal is the preferred inverse seed. OFFSET_SURF preserves its support's parameterization. Inversion uses the support inverse before an offset-surface domain grid and refines against the offset surface; refinement terminates as soon as the mapped point lies within `chordal_error` of the CHART_s point. The complete derived lane atomically replaces an absent or sentinel-bearing lane only when forward evaluation reproduces every chart point within `chordal_error`. Consecutive analytic azimuth parameters unwrap by integral turns to preserve chart continuity. A complete serialized lane that already has a unique support assignment takes precedence.

Before OFFSET_SURF inversion, a positive-weight B_SURFACE support supplies a conservative spatial rejection bound. The rational support lies inside the axis-aligned bounds of its Euclidean control points. Expand those bounds by `chordal_error` plus the sum of the absolute distances of every OFFSET_SURF in the recursive support chain. A CHART_s point outside the expanded bounds has no admissible parameter on the offset carrier and rejects that derived lane point without closest-point subdivision. Nonpositive weights, nonfinite controls, cyclic support chains, and non-B_SURFACE terminal supports do not supply this rejection bound.

Two support carriers have identical parameterization when their typed surface geometries are equal, or when both are OFFSET_SURF constructions with bit-identical signed offsets, equal U/V senses, equal support-continuation laws, equal extension flags, and recursively identical support parameterizations. Distinct carriers with identical parameterization use the same complete support-UV lane. A cyclic comparison does not establish identity.

When a FIN carries the intersection and its owning FACE uses one of the intersection supports, that support's UV chart is the FIN pcurve. Transfer requires both pcurve endpoints, mapped through the FACE surface, to coincide with the EDGE vertices within the stored edge, vertex, face, or chart-fit tolerance. A chart that fails this incidence relation remains construction data and is not attached to the coedge.

```text
cylinder: P = O_mm + (v·1000)·A + r_mm·(cos u · X + sin u · (A×X))
plane:    P = O_mm + (u·1000)·X + (v·1000)·(N×X)
torus:    Y = A×X;  P = C_mm + (R + r·cos v)·(cos u · X + sin u · Y) + r·sin v · A
```

**UV validation.** The first and last evaluated UV samples reproduce the term endpoints within `1e-6` mm.

**Type-59 BLEND_BOUND (`0x003b`)** contains the XMT, five common-header references, sense, `boundary_index` (0/1), and `blend_surface_ref` to a BLEND_SURF construction surface. The optional `0xff` after the tag is an envelope escape. The typed source record retains every field, the escape form, and the inflated-stream offset. For participating support `A`, `B.support_refs[1 - boundary_index] == A`. `B.support_refs[boundary_index]` identifies the support that closes the blend rolling-ball law at the cap.

### 6.4 TRIMMED_CURVE (133) and SP_CURVE (137)

**TRIMMED_CURVE (133):** basis_curve ref `+19` (large-index capable → shifts later fields +2), `point_1 +21`, `point_2 +45`, `parm_1:f64 +69`, `parm_2:f64 +77`. The curve is `basis(t)` restricted to the unordered interval bounded by `parm_1` and `parm_2`; parameters are in the basis's native units: LINE uses meters of arc length from the stored point (×1000 for mm), CIRCLE uses radians, and B_CURVE uses knot units. Unscaled meter spans on a LINE basis place the trim interval 1000× too small. When the basis is a surface pcurve, the ordered interval belongs to the coedge's pcurve occurrence; the shared pcurve carrier retains its intrinsic parameter domain.

The typed source record retains the basis reference, both stored model-space points in millimetres, both parameters in basis units, and the inflated-stream offset. Topological transfer aliases the wrapper to its terminal basis carrier and applies the validated parameter range to the owning edge.

TRIMMED_CURVE and SP_CURVE references form an XMT graph, not a record-order stack. A wrapper may reference another wrapper serialized later; resolve wrapper chains to a terminal curve carrier independent of record order.

**SP_CURVE (137):** surface ref `+19`, b_curve ref `+21`, original ref `+23`, `tolerance_to_original:f64 +25` (after ref shifts). It represents a curve-on-surface: a 2D B-curve in the surface parameter space. `tolerance_to_original` uses the same missing-tolerance sentinel as FACE and EDGE; the sentinel transfers as no tolerance.

The typed source record retains the support-surface, parameter-space B-curve, and nullable original-curve references, the serialized meter tolerance including its sentinel form, and the inflated-stream offset.

A B_CURVE descriptor with `dimension = 2` stores `(u,v)` control points rather than model-space coordinates. Rational payloads store homogeneous `(u·w,v·w,w)` triples. The coordinates use the supporting surface's native parameter units. Transfer to canonical IR multiplies both plane parameters by 1000 and multiplies the axial parameter of cylinders and cones by 1000; angular parameters and NURBS knot-space parameters remain unchanged. The SP_CURVE tolerance is a model-space distance in meters and transfers to millimeters.

Surface-intersection continuation uses the ordered `CHART_s` points to select
and orient one branch. Each step independently inverts both support surfaces,
lifts periodic parameters relative to the preceding step, and corrects the four
support parameters against three surface-equality equations and one
chart-tangent gauge equation. A full-rank correction uses pivoted Newton
elimination. A rank-deficient tangential correction uses a diagonally damped
minimum-norm least-squares step. Either path is accepted only when the two
surface evaluations agree and the corrected point remains inside the serialized
chart tolerance.

### 6.5 Rolling-ball blend surface (BLEND_SURF 56)

A subtype `E` record has the same fields as a subtype `R` record. One support of a subtype `E` record is a subtype `R` record with zero offsets. That zero-radius record has collapsed onto its spine, so the ball touches the other support and passes through that spine. In a type-38 record without a support-UV reference, a type-59 blend bound can be in the first support slot. The bound resolves to its blend surface in either slot. A blend face with closed edges on a closed spine covers the complete spine domain, independent of the parameters that its pcurves reach.

A BLEND_SURF FACE is a procedural canal or envelope surface. Record layout:

```text
compact header through sense +18
subtype byte +19            (`0x52` / `R` = rolling-ball, `0x45` / `E` = cliff-edge)
support refs +20,+22,+24    (large-index capable): support 0, support 1, spine
4 × f64                     values = (range[0], range[1], thumb_weight[0], thumb_weight[1])
4 × xmt tail refs           `1` (null references)
```

A constant circular BLEND_SURF without a section cache has a surface parameter
`u` along its spine and a parameter `v` across the section, from the contact on
support 0 at `v = 0` to the contact on support 1 at `v = 1`. The section center is
at the blend radius from both supports. A blend rail is that contact, where the
blend and its support are tangent. A degree-one CHART_s node parameter is cumulative chord length in metres.

A BLEND_SURF used by a FACE transfers as a procedural surface carrier. The
carrier references the complete typed source record. The carrier and blend
construction reference each other; oriented supports, spine, radius law, and
cross-section remain in the construction. The source record retains both
signed support offsets and both dimensionless thumb weights in serialized
support order.

`values[0:2]` are nonzero signed support offsets `range[2]` in meters. Their magnitudes are equal within `1e-9` meter and give the rolling-ball radius `r = |range|`. The neutral constant-radius law retains the sign of `range[0]`; each oriented support independently retains its own range sign. `values[2:4]` are dimensionless `thumb_weight[2]`. Support reference 2 identifies the ball-centre spine. Spine families include:

- **Offset-intersection spine:** a type-38 whose two supports are both OFFSET_SURF, with base refs and offsets mirroring the blend's supports and `range` (`O_i = base_i + range_i · oriented_normal_i`). Freeform (NURBS-offset) bases.
- **Direct-supports spine:** a type-38 on the original analytic supports directly.
- **Fixed-curve spine:** an ELLIPSE (type 32); ellipse non-circularity encodes plane draft angle (`major/minor = 1/cos(draft)`).
- **Tool-body delta spine:** a type-38 intersection with a real (non-sentinel) `geometric_owner`.

**Canal law** `B(t,s)` uses the two supports, signed range, and the spine marker-4 UV chart:

```text
B(t,s) = C(t) + r · Rot_about_T(t)( s·α(t) ) · E0(t)
  C(t)   = ball-centre spine = S0(u0,v0) + σ0·r·N0 = S1(u1,v1) + σ1·r·N1
  Q_i(t) = contact rail on support i = S_i(u_i(t), v_i(t))
  E_i(t) = (Q_i(t) − C(t)) / r        (unit; |Q_i − C| = r exactly)
  T(t)   = unit spine tangent C'(t)/|C'(t)|
  α(t)   = atan2((E0×E1)·T, E0·E1)    signed ball-arc angle, varying along the spine
  rails:  B(t,0) = Q0(t),  B(t,1) = Q1(t)
  normal: n(t,s) = (B(t,s) − C(t)) / r   (radial from ball centre; envelope-of-spheres, no differentiation)
```

`σ0, σ1 ∈ {+1,−1}` are the `range` signs, with `|range| = r`. The spine identity is `S0+σ0·r·N0 == S1+σ1·r·N1`. Rail incidence is `B(t,0)=Q0(t)`. At each rail, the canal normal equals the support surface normal.

For an offset-intersection spine, each complete spine-side pcurve maps the spine parameter directly to the corresponding blend-support parameters. The spine side and blend support correspond when their recursive OFFSET_SURF lineages have the same base carrier and the magnitude of their accumulated signed-offset difference equals `r` within binary64 arithmetic tolerance. Separately serialized planes have the same offset lineage when their normals and u-axes are equal and the origin displacement is parallel to the normal; the signed normal projection is the lineage offset. Separately serialized cylinders have the same offset lineage when their origins, axes, and reference directions are equal; their signed-radius difference is the lineage offset. Separately serialized spheres require equal centers, axes, reference directions, and radius signs; their lineage offset is the radius difference multiplied by the support-radius sign. Opposite radius signs do not establish lineage across the singular center. Separately serialized circular cones have the same offset lineage when their axes are collinear, their axis and reference directions and half-angles are equal, and both elliptic ratios are exactly one. For cone-origin displacement `Δo`, radius difference `Δr`, common unit axis `a`, and half-angle `α`, parameter-preserving lineage additionally requires `Δr sin(α) + dot(Δo,a) cos(α) = 0` within binary64 arithmetic tolerance; the signed lineage offset is `Δr cos(α) - dot(Δo,a) sin(α)`. Separately serialized tori require equal centers, axes, reference directions, and major radii; both major radii exceed the absolute minor radii, and the minor-radius signs are equal. Their lineage offset is the minor-radius difference multiplied by the support minor-radius sign. Opposite minor-radius signs and horn or spindle tori do not establish one global lineage. Two circular constant-radius blends have the same offset lineage when they use the same spine, exactly one support correspondence preserves both support senses, every corresponding support pair has offset magnitude equal to the blend-radius difference, and the blend-radius difference is the lineage offset. Offset sign varies with support ordinal and surface sense and does not select the support. The mapping is used only when exactly one same-lineage spine side has the required magnitude; zero or multiple candidates reject the mapping. Degree-1 non-rational pcurves invert piecewise linearly in support-parameter space. Higher-degree and rational NURBS pcurves invert over their complete active knot domain. Equal-distance inverse branches select the parameter nearest the preceding accepted parameter. Circular and elliptical blend spines use their angular parameterization; periodic inverses retain the branch nearest the preceding support-control parameter. A blend-boundary inverse transfers only when exactly one boundary reproduces the model-space point within the intersection `chordal_error`. Reconstructed support charts become available to dependent blend spines in monotone dependency order; reconstruction terminates when a complete pass adds no support lane. When exactly one intersection side has a complete chart, the opposite chart is its inverse image on the other support. The solved 3D intersection carrier supplies the shared model point when the complete side is an unevaluable procedural boundary. For a direct blend support, the complete support pcurve inverts the blend spine's same-lineage contact pcurve and fixes the blend boundary ordinal. When the contact pcurve is unavailable, the nearest blend-spine parameter fixes the same boundary only when the solved point lies at radius `r` from the spine and its normalized radial vector is perpendicular to the spine tangent. Radius error is bounded by the effective chart tolerance; angular error is bounded by `max(chordal_error / r, 1e-8)`. The inverse chart first walks sixteen equal source-parameter intervals in order, seeding each target inverse from the preceding accepted target parameter. It then subdivides each interval until its piecewise-linear UV evaluation reproduces the complete side in model space or satisfies those canal-boundary invariants within the curve's cache-fit or edge tolerance. Failure at the subdivision bound rejects the entire chart. A tolerant edge with two absent charts uses a NURBS support boundary only when exactly one candidate from the two domain boundaries and two constant-parameter axes has a nonzero varying lane, both edge endpoints map to the candidate within the edge tolerance, and a directly evaluable affine 3D carrier and affine support isocurve agree at the union of their breakpoints. A same-vertex tolerant edge with a direct circular or elliptical carrier has the native full-turn interval `[0, 2π]`; an analytic rotational support supplies an affine isoparametric chart only when its position, first derivative, and second derivative equal the carrier throughout that native angular parameterization. The second support chart transfers from that boundary, or two independently identified boundary charts transfer together, only when the complete parameter range evaluates coincidently within the edge tolerance.

For an intersection CHART_s point on a constant-radius BLEND_SURF, the nearest resolved spine point over the complete active knot domain supplies an initial `t`. The normalized ball-centre-to-chart vector supplies the initial section direction. Its signed angle from `E0` about `T`, divided by `α`, supplies an initial `s`, including integral-turn alternatives. When this pair does not reproduce the chart within `chordal_error`, coupled least-squares refinement minimizes the three-dimensional canal residual in `(t,s)`. Each accepted refinement step decreases squared model-space distance; backtracking rejects an increasing step, and a finite NURBS spine domain bounds `t`. The derived `(t,s)` lane transfers only when the spine is an evaluable line or NURBS carrier, both support contact points resolve, and forward canal evaluation reproduces every CHART_s point within `chordal_error`. Continuation seeds select between equal-distance spine branches after the first chart point; they do not restrict the closest-point domain.

A nested circular-blend support obtains its contact direction from the closest spine station and the nearest admissible section-angle branch, including both section boundaries. This construction-specific contact solve precedes general surface inversion. Canonical grid search is not recursively entered while evaluating a nested support; failure of the construction-specific solve rejects that nested evaluation and leaves the bounded grid fallback to the outer inverse.

For a finite NURBS spine, failure of the nearest-centre initial pair invokes a bounded canonical-patch search over the complete active spine domain and section interval `s ∈ [0,1]`. A `9 × 5` grid includes both domain boundaries. Undefined canal evaluations reject only their grid positions. The closest finite grid position seeds the same decreasing-residual refinement, and a refined fallback leaving the closed section interval is rejected. Forward evaluation within `chordal_error` remains mandatory.

When a BLEND_SURF spine is itself a procedural curve represented by a cached carrier, forward support-chart evaluation uses the sum of the chart's `chordal_error` and the spine carrier's cache-fit tolerance. A completed support lane raises the dependent intersection curve's cache-fit tolerance to at least that sum. An exact line or NURBS spine contributes no additional tolerance. This propagation preserves the independently serialized radius and bounds the accumulated deviation of nested cached constructions.

When pcurve inversion produces multiple equal-distance parameters, every parameter remains available to the model-space boundary witness. The preceding accepted parameter orders those candidates but does not eliminate a candidate before forward boundary evaluation. The first candidate whose boundary point reproduces the solved intersection point within `chordal_error` selects the branch.

**Chained blend-on-blend** recurses into the support blend canal. A cyclic support graph does not define a canal and is invalid. Offsetting a constant-radius canal along its normal gives a canal with radius `r+δ`: `B(t,s; r+δ) = B(t,s; r) + δ·n(t,s)`. A spine uses one branch pair `(i0,i1)` for each polyline point.

**Primitive reduction.** A constant-radius blend with a circular spine has torus parameters `major = circle radius`, `minor = r`. A line spine has cylinder radius `r`. Reduction requires `|range[0]| == |range[1]|` and a circular or linear spine with at least five points.

---

## 7. Metadata, history, and body composition

### 7.1 NX object model (OM)

UG_PART begins with a 12-byte row table of LE u32 triples pointing at OM sections and Parasolid wrapper headers. An OM section starts at signature `ff ff ff ff`, optionally preceded by `c0 d1 f1 ed`, and stores `payload_size:u32 BE` at `+8` with `section_end = signature_offset + 16 + payload_size`. Bytes `+4..+8` are unassigned. Bytes `+12..+14` are `OM`. Bytes `+14..+16` belong to the 16-byte header and are unassigned. The section decomposes into preamble, type registry, field registry, object-id table, and entity records.

**Externalized record boundaries.** Every OM section with an id-table carries, immediately before its `object_id_table`, a `(count+1)`-entry monotone `u32 LE` **entity_index** with `index[0] == 0`. OM entity records have no inline length prefix; lengths live in the entity_index:

```text
oid_end = object_id_table_off + 4 + count*4
base = section_signature_offset + 14
record 0 = bytes[oid_end, base + index[2])
record i = bytes[base + index[i+1], base + index[i+2])  # 1 <= i < count-1
object_id(i) = object_id_table[i+1]
```

The product/version preamble begins at `oid_end`. The first indexed boundary
follows that preamble within record zero. An index without an enclosing
standard size-framed OM section uses `base = oid_end - index[1]`.

Each bounded record retains the decoded object ID, exact source offset of its four-byte object-ID table word, exact payload boundary, and payload byte identity.

An ID-bounded record also has a content-backed identity when its canonical
rooted record graph is unique within the containing directory entry. The
canonical graph retains every non-reference byte and replaces each validated
same-section `RecordOrdinal16` token with the referenced record's traversal
edge. The graph includes cycles through back-edges, does not include section
or record position, and retains persistent-handle bytes as serialized. Equal
canonical graphs in the same directory entry remain position-dependent because
no serialized owner distinguishes them.

The bytes at `oid_end` begin `(04|05|06) 01, declared_len:u8, version_text[declared_len-2], 00`. `version_text` is printable ASCII beginning with `NX ` and may end in a space. The registry then has a reference-list region, a class region, and a member region. A reference-list declaration is `declared_len:u8, name[declared_len-1], code:u8`; `name` is printable ASCII beginning with `UGS::`, and the region ends with `01`. A class declaration is `declared_len:u8, name[declared_len-1], storage_code:token, base:token, schema_fingerprint[8], reference:token`; the class region normally ends with `02`. An alternate class/member boundary may place one opaque separator byte between the final class tail and the first member declaration; that byte is outside both declarations. A member declaration has the same length framing with a printable name, followed by `storage_code:token, owner:token`. Plain printable declarations after a complete `m_` head form independent fields when their exact frames consume the bounded lane and their owners join same-section classes. Class and field ordinals count declarations in their own regions. Incomplete declarations retain their bounded raw bytes without borrowing following bytes.

The part member `m_objectStateCollection` has trailing code `78`. The code is
not a section-local class ordinal: the UG_PART class registry declares
`UGS::OM::ObjectStateCollection` at other ordinals, and the RMFastLoad member
registry carries the same member declaration without that class declaration.
The member declaration does not identify an object record or a serialized
collection value.

The primary UG_PART section uses an offset-only index. A trailing `record_count:u32 LE` follows `record_count+2` monotone offsets. Offsets are relative to the UG_PART payload start. `index[0]` starts identity metadata, `index[1]` starts the first entity, and the remaining entries bound `record_count` entities:

```text
identity_metadata = bytes[index[0], index[1])
record i = bytes[index[i+1], index[i+2])   # 0 <= i < record_count
```

The offset-only form does not assign one fixed-width object ID to every record. A bounded record has entity identity only when it contains a persistent handle.

A bounded offset-only store control lane selects one control-array form. A zero-prefixed form is an atomic array of four-byte words wholly contained in the control block. Each word is `00, value:u24 LE`; the array is nonempty and its byte length is divisible by four. Values retain their zero-based word order and byte offsets. A nonzero prefix byte or incomplete final word excludes this form. When the same bytes also form the prefix of a product-anchored lane that crosses the control boundary mid-value, the complete product-anchored lane is authoritative; both forms decode the overlapping prefix values identically.

A product-anchored form has an optional one-to-three-byte unsigned little-endian leading value, followed by a nonempty aligned array of `value:u32 LE`, followed immediately by the unique self-framed `04|05 01 ... "NX " ... 00` product record in the control block or first column block. The lane begins at the control-block start. It continues through the first column block only when the physical control boundary splits one aligned array value. An aligned control boundary does not extend the lane into the first column block. The leading value width equals the product-record offset from the control-block start modulo four and aligns the following array to its own four-byte boundary. A value smaller than the same section's total control-plus-column block count addresses the block at that ordinal; other values remain unbound. Bytes following the product record belong to independent bounded fields in the block that carries them. Multiple product records in the control-plus-first-column span or a partial aligned value invalidates this form.

Independently of the control-block form, complete `e0, handle:u32 BE` and four-byte high-nibble-`c` tagged-reference tokens are retained in byte order within the bounded control block. Record-ordinal tokens are not defined for offset-only control storage and are excluded.

A maximal run of exactly two adjacent persistent-handle tokens forms a control handle pair: `e0, first:u32 BE, e0, second:u32 BE`. The pair retains both reference occurrences and values. A single token or a maximal run of three or more tokens does not form a pair.

The same maximal-run rule applies independently within each externally bounded
object record. An object-record handle pair retains its owning record, object
ID when present, both reference occurrences and values, and the first marker's
source offset. A run cannot cross a record boundary. A single token or a
maximal run of three or more adjacent persistent handles does not form a pair.

The contiguous storage covered by an ID-bounded record index may carry a UUID
string frame `03 26, uuid[36], 00`. The UUID is lowercase hexadecimal with
hyphens at positions 8, 13, 18, and 23. The frame is a logical value over the
contiguous record storage and may intersect more than one physical record. It
retains every intersected record in source order.

An OM UUID group joins this value family to the fast-load roster when a roster
UUID has a nonzero number of occurrences and exactly the same number of OM UUID
frames. The group retains the ordered occurrence identities and ordered OM
value identities as separate lists. Equal cardinality does not pair individual
members across the lists.

An offset-store block may carry a counted block-index lane `01, declared_count:u8, anchor, member[declared_count-2], 01 11`, with `declared_count >= 3`. The anchor and members are non-null compact indices: `00..7f` are direct, `80..fe, low:u8` decode as `(marker-80)*256+low`, and `ff` is null. Every index addresses the same offset-only store's control-plus-column block ordinal. The lane is retained only when its count is complete, its terminator is exact, and every addressed block exists. It retains decoded indices, exact serialized tokens, and source offsets. Anchor and member order remain distinct; no semantic role is assigned by the lane framing.

Contiguous offset-store column storage may carry an `ABR` reference lane `11, slot[16], 02 11 41 42 52 ff 03`. Each ordered slot is a nullable compact block index: `ff` is null and non-null values use the direct and extended forms. Every non-null value addresses the same offset-only store's control-plus-column block ordinal. The lane is retained only when all sixteen slots and the complete literal terminator are present and every non-null target exists. It retains decoded slots, exact serialized tokens, and source offsets. Physical data-block boundaries do not constrain the lane.

Contiguous offset-store column storage may also carry a self-framed index row `2d 02 0b, first:compact_index, 93 8a, flag:u8, index[4], 00 47 04 04 01 c0 44 04 00`, where `flag` is `03` or `07` and every compact index is non-null. Each member of the four-index lane addresses the same offset-only store's control-plus-column block ordinal. The row retains the unresolved leading index, ordered block lane, exact serialized index tokens, flag, token offsets, block containing its opening byte, and opening offset within that block without assigning operand, object, class, or block-ownership roles. A null or out-of-range block index, other lane arity, other flag, changed discriminator, or incomplete terminator rejects the candidate atomically. Physical data-block boundaries do not constrain the row.

`RMFastLoad` uses entry-relative physical column storage. Its compact terminal
envelope is `ff ff ff ff 00 00 00 00 payload_len:u32 BE`, with
`payload_len + 12` equal to the directory-entry size. Bytes `+12..+16` are
`OM 01 01`. An opaque fifteen-byte prefix follows. At `+31`, a `u32 LE`
length bounds the platform bytes. A second `u32 LE` length bounds the source
filename bytes. Nine `u32 LE` header words follow those strings:

```text
h[0] = physical_span_count
h[1] = opaque word
h[2] = 0
h[3] = ordered class-registry count
h[4] = terminal triple-row count
h[5] = h[6] = h[7] = 0
h[8] = entry-relative terminal table offset
```

Exactly one adjacent structure satisfies the header's physical span count:
`boundary[N+1]:u32 LE, N:u32 LE, table_word[N]:u32 LE`, where `N = h[0]`.
The first boundary is zero, the second is nonzero, all boundaries are
monotone, and the last boundary is at most `h[8]`. The complete arrays follow the header and precede
the terminal table. Boundary values are relative to the directory-entry
start. Adjacent boundaries delimit physical spans, including the initial
control span. They do not delimit class-owned entities. One complete product
string or logical row can cross a span boundary. Parse a logical row over
the joined storage and retain its physical offsets.

At `h[8]`, the terminal table is an opaque twelve-byte preamble, exactly
`h[4]` triple rows, and an opaque twelve-byte trailer ending at the entry end.
A triple row is `05 00, token[0], token[1], token[2], 4e`. Each token retains
its exact bytes. A `00..7f` leader occupies one byte; `80..8f` occupies two;
`a0..af` occupies three; `c0` occupies four. The terminal count, physical span
ordinal, and token positions do not select a class declaration. A class
binding requires an independently validated selector in the complete logical
row. Table words become active membership identities only through the
separate membership-table admission.

The `RMFastLoad` record area carries creation-display relations selected by the section-local class registry entry named `UGS::RM_creation_display_data`. A relation uses one complete self-framed index, linked-index, or target-index row. The selecting class ordinal is the fourth post-flag index of an index row or the third post-marker index of a linked-index or target-index row. The relation retains the registered class definition, row form, ordered decoded indices, exact compact-index tokens, flags, modes, discriminators, and absolute token offsets. In linked-index and target-index rows, the target index is the zero-based ordinal of a member in the section's counted object-ID table; an in-range target retains that member identity. The leading index retains its serialized role only. This framing does not assign a topology kind, display value, color-table index, or inheritance rule.

A `UGS::COLOR_table` offset store carries one counted name roster followed by the part palette. The name roster begins `02 80 d9 01` and contains 217 consecutive frames. Each frame is `byte_len:u8, printable_name[byte_len-2], 00`, where `byte_len >= 2`; entry zero names the background and entries 1 through 216 name the corresponding NX color indices. The palette preamble is `02 14 ff 06 00 f0 02 80 9d 80 c7 00 c0 13 0a c6 01 80 d9 80 c8`, followed by the three background component atoms. Each color record is `05, index_token, 01 80 c8, red, green, blue`. Indices 1 through 127 use the one-byte token equal to the index; indices 128 through 216 use `80, index-1`. A component atom is `00` for zero, `01` for one, a shifted binary32 scalar, or a shifted binary64 scalar. Binary scalar values are divided by four and must produce a finite normalized component in `[0,1]`. The complete table retains all names, normalized components, exact index tokens, exact component atoms, and absolute offsets. A missing name, index discontinuity, changed marker, malformed scalar, component outside `[0,1]`, or truncated record rejects the table atomically.

An `RMFastLoad` linked-index or target-index row has an explicit display-color assignment when a canonical color-index token occurs immediately before its row opener and immediately after the preceding row's exact `01 c0 44 04 00` suffix. The linked opener is `02 0b`; the target-index opener is `02 01 01 01 16`. Indices 1 through 127 use the one-byte token equal to the index. Indices 128 through 216 use `80, index`. The assignment retains its complete row encoding, resolved part color definition, exact compact-index and color tokens, and absolute token and row offsets. The linked encoding retains the unresolved leading object identity, discriminator, target index, three post-marker indices, flag, and mode. The target encoding retains its target index, three post-marker indices, and mode. The target index is the zero-based ordinal of a member in the section's counted object-ID table; an in-range target retains that member identity. The other row indices retain serialized roles only. Index zero, an index greater than 216, a changed preceding suffix, a missing unique part color definition, or intervening bytes reject the assignment atomically.

An explicit display-color assignment remains native source metadata. Joining its object identity through an unselected Deltas FACE does not assign a current neutral face color or appearance binding.

Every display-color assignment with one resolved `RMFastLoad` object-ID target also creates one neutral source appearance binding for that target when every assignment for the target resolves to the same palette definition. Duplicate rows share one appearance binding. A conflicting palette definition or absent target identity creates no source appearance binding. This source binding does not establish body or face ownership.

A second self-framed row is `02 0b, first:compact_index, 93 8c, discriminator:u8, target:compact_index, ff ff 90 fe, index[3], 00 47, flag:u8, mode:u8, 01 c0 44 04 00`. The discriminator is `16`, `17`, or `18`; the flag is `03` or `07`; the mode is `04` or `07`; and `target` plus all three trailing indices are non-null in-range block ordinals in the same offset-only store. The unresolved leading index, discriminator, ordered four-block lane, exact serialized index tokens, flag, mode, token offsets, block containing its opening byte, and opening offset within that block are retained. The opening block does not own the logical row because the row may cross physical block boundaries. A changed marker, other discriminator, flag, or mode, null or out-of-range block index, or incomplete row rejects the candidate atomically.

A target-index row is `02 01 01 01 16, target:compact_index, ff ff 90 fe, index[3], 00 47 03, mode:u8, 01 c0 44 04 00`. The mode is `04` or `07`; the target and all three trailing indices are non-null in-range block ordinals in the same offset-only store. The row retains its ordered four-block lane, exact serialized index tokens, mode, token offsets, block containing its opening byte, and opening offset within that block. Physical block boundaries do not delimit the row or assign ownership. A changed marker, other mode, null or out-of-range block index, other lane arity, or incomplete row rejects the candidate atomically.

A complete column-index table begins with one mode-`07` linked row, continues with one or more target-index rows, and ends with one or more mode-`04` linked rows. Every target block ordinal across the three portions decreases by exactly one in source order. Every target-index row except the last has mode `07`; the last has mode `04`. All linked suffix rows have mode `04`. The complete table is retained atomically with its opening row, ordered target rows, ordered linked suffix rows, inclusive target interval, and opening source offset. A missing portion, other mode sequence, source-order reversal, target gap, store boundary, or entry mismatch rejects the table without assigning a semantic role to the target interval.

When an operation-header input and a slot in any of the three row grammars resolve to the same bounded data block, one common exact reuse relation retains the operation, header slot, row grammar and identity, row slot, shared block, and row-token offset. In the linked and target grammars the target is row slot zero and the three post-marker indices are slots one through three. A row belonging to exactly one complete composite table also retains that table identity; an ordinary index row or ambiguously repeated row has no table identity. Repeated row slots remain distinct uses. The relation does not assign a semantic operand or class role.

A feature input has a column target when exactly one linked or target-index row in a complete composite table addresses the input block in row slot zero. The relation retains the input, operation and header slot, row grammar and identity, composite table, target block and token offset, row mode, and all three post-marker field indices, resolved blocks, and token offsets. For a linked row it also retains the leading compact value and offset, discriminator, and flag; these fields are absent for a target-index row. Zero or multiple complete-table target rows, or a missing or duplicate grammar-specific row, leave the input without a column target. Trailing-lane and ordinary index-row reuse cannot establish a column target.

A primary feature body field addresses a data block when all resolved header inputs of the same operation select one offset store and that store contains the field's serialized index as a block ordinal. The relation retains the exact primary field and addressed block. Inputs selecting zero or multiple stores, or a missing block ordinal, leave the field unresolved in the offset-store namespace. An offset-store field binds to a segment body-image tuple only when its addressed data block contains exactly one complete object frame whose persistent `object_id` equals the field's decoded object identity, and that identity equals exactly one `body_alias_object_index` in the segment body-binding set. The object frame is the cross-store witness that lifts the block-local address into the persistent object namespace. A missing, duplicate, wrong-block, or mismatched object frame, equality with a `body_object_index`, zero alias matches, multiple alias matches, multiple primary fields, or an operation with missing or ambiguous offset-store inputs does not bind a segment image.

An offset-store object frame is `object_id:compact_index, 00 72 01 c0 20 02 01 c0 45 04 00 80 86 02 01 02 80 a4`. The compact index is non-null and uses the same direct and extended forms. Its value is a persistent object ID. The frame and discriminator lie within one bounded data block; non-overlapping frame order, exact compact-index token, and compact-index byte offset are retained.

A zero-prefixed offset-store control block begins with an ordered class-selection lane. Each word is `00, class_identity:u24 LE`. The lane is the unique nonempty prefix whose identities are distinct and whose maximum is smaller than the minimum value in the remaining metadata lane. Registries in the same stream form one identity space by concatenating their declarations in physical section order and declaration order. Each identity resolves to the declaration at the same zero-based position in that concatenation; an out-of-range identity remains typed but unresolved. No unique split rejects the class-selection lane atomically.

A printable OM string value is framed as `66 32 03, declared_len:u8, text[declared_len-2], 00`. The text is non-empty printable ASCII. The marker, declared length, text, and null terminator lie within one externally bounded record.

A labeled feature-history operation record begins at the fixed operation-header marker and ends at its complete family-specific boundary, or otherwise at the next validated operation header or the record-area boundary. Its label is `03, declared_len:u8, printable_name[declared_len-2], 00`. The operation payload begins immediately after that null terminator and extends through the operation-record boundary. Payload strings use `04, declared_len:u8, utf8_text[declared_len-2], 00`; the text is non-empty valid UTF-8 and contains no control characters.

Within one feature-history record area, operation records are stored in reverse
construction order. Exact native records and labels retain source order.
Neutral feature ordinals and dependency precedence order labels by descending
absolute label source offset within each record area. Record areas are ordered
by the ascending absolute source offset of their first label. These serialized
offsets are the construction-order fields; no sequence field, timestamp, or
predecessor reference is required.

The feature-history state block follows the operation records. Its object-index
token is one byte for `00..7f`, `80..8f` plus one low byte for
`(prefix-80)*256+low`, `90` plus big-endian `u16`, `a0..af` plus big-endian
`u16` for a 20-bit value, `f1` plus big-endian `u16` for an extended value,
or `ff` for null. A tagged state value is `a0..bf` plus big-endian `u16`,
`c0..df` plus three big-endian payload bytes, or `e0`/`ff` plus big-endian
`u32`. Every token retains its marker, decoded value, exact bytes, and source
offset.

The state journal consists of one or more groups opened by
`04, selector[2], 00` with an optional additional `00`. Each row is
`e0, timestamp:u32 BE, tagged_value, schema_id, ordinal, 13`; the schema and
ordinal use the object-index token. Journal ordinals are the state-counter
value space. An operation's terminal duplicated local ordinal is the journal
ordinal at which that operation was last modified.

The status lane consists of rows
`status_code, object_index, payload`. A plain payload is `3f`. A linked
payload is `link_code, ff, linked_object_index, ff`. A diagnostic payload is
the complete message grammar below. An opaque status retains its exact bounded
payload bytes through its lane terminator. A feature-record slot lane is
`02 01 11, object_index*, 02 11`; null slots are retained in order. Status
code `41` with plain payload is the built, normal state. Other status codes
retain their exact values and payloads without a semantic suppression name.

A diagnostic or standalone message is
`03, declared_len:u8, text[declared_len-2], 00, 00 00 00 00,
tagged_value, count_or_severity:u16 BE`. The text is printable ASCII. The
record retains its declared length, text, tagged value, count or severity, and
source offsets. A high byte of `01` is an update alert. A high byte of `03` is
a failed update outcome. Other high-byte values remain untyped. These outcomes
do not encode feature suppression. In the terminal-message form, the two-byte count or severity
word is also the first two bytes of the first roll-forward-state group opener;
the message ends two bytes after the group-table offset. This shared boundary
is admitted only when both complete grammars consume the same two bytes.

The field roster of a feature-history section declares `m_rollForwardStates`
only when its value is present. Its value is a sequence of counted groups. A
group opener is `01 00` or `01 01`, followed by either `00` for an empty
group or `01, declared_count:u8`; the counted row count is
`max(declared_count-1, 0)`. A list row is `4a, endpoint, position, ff`.
A relation row is `4f` or `48`, two endpoints, and `ff ff`. Endpoint and
position tokens use the non-null operation-state index encoding. Rows retain
order, exact tokens, and source offsets. The table ends before the state-counter
map with either no boundary bytes or the exact `01 01` boundary marker.

In three retained part tables, all 261 endpoint values fall within the
zero-based row-ordinal ranges of their following counter maps, which contain 1,073, 1,109,
and 1,447 rows respectively. Each table's largest endpoint equals its last
counter-row ordinal. List positions are a separate lane; a position can exceed
the counter-row count. An endpoint does not directly contain the counter row's
object-index value: 69 of 70, 71 of 73, and 66 of 66 distinct endpoints,
respectively, do not occur in that value lane. Aligning equal list positions
or pair tags within corresponding group and row ordinals in the first two
tables yields 81 uses of a bijection between 70 endpoint identities. These
observations support a save-local counter-row ordinal relation; they do not
supply a Boolean suppression value or a unique operation-to-state-object binding.

The object state-counter map is the contiguous suffix
`05, row_kind:u8, object_index, introduced_state:u8, modified_state:u8, 4e`.
Modern row kinds are `01` and `02`. The map retains every row and its exact
trailing bytes. A section without the field-declared group table may carry
message records directly before this map. The state block does not assign
feature suppression from a status code, group endpoint, common-frame byte, or
empty collection without both serialized operation-to-state-object and
state-object-to-value relations.

An audit-trail record area in an `audit_trail` or `assembly` OM section follows
the record-area product header and its `41 00` marker. A complete audit row is
`04, ordinal, 13, [04 05 selector:u8 00], e0,
timestamp:u32 BE, tagged_value`. The ordinal is a non-null operation-state
object-index token. The optional selector envelope is admitted only in the
shown four-byte form. The timestamp marker is `e0`; the tagged value uses the
state-value forms above. Audit rows are retained in source order with strictly
increasing ordinals, exact row bytes, and the offsets of every retained token.
Bytes outside complete rows remain untyped. This grammar does not assign event
or feature-suppression meaning to a row.

A `SKETCH` operation carries one ordered counted-reference field beginning `01 00, nonempty:u8`. When `nonempty` is one, `declared_count:u8` follows and is nonzero, followed by `declared_count - 1` contiguous indices. When `nonempty` is zero, the declared count is zero and no leading indices follow. The field then contains `00 00`, one terminal index, and `01 00 00 00`. Each index uses a canonical width marker: `f0, value:u8` represents `0..255`, while `f1, value:u16 BE` represents `256..65535`. Each reference retains the exact two- or three-byte index token and its width-marker offset. The indices address offset-only OM data blocks; resolution is retained only when one indexed store contains the addressed block.

A complete sketch construction-input record requires exactly one joined sketch operation record, a consistent declared count, contiguous reference ordinals, exactly `max(declared_count-1, 0)` leading member references, one final terminal reference, and unique data-block resolution for every reference. It retains the leading member lane and separated terminal reference as distinct ordered fields. Any missing, duplicated, inconsistent, noncontiguous, multiply terminal, or unresolved field is rejected atomically.

The logical sketch construction payload is the bytewise concatenation of the resolved leading member blocks followed by the resolved terminal block. Block boundaries do not delimit values or named-record boundaries. The payload retains its exact concatenated byte length and hash, ordered source-block identities, each block's payload offset and byte length, and each block's absolute source offset.

A shifted binary64 atom is `marker, payload[7]`, where `marker` is in `20..3f` or `a0..bf`. Adding `0x10` to `marker` and retaining `payload[7]` produces one big-endian IEEE-754 binary64 value. The reconstructed value is finite. A first byte outside these marker ranges is not a shifted binary64 atom and does not form a shifted-binary64 field.

A sketch payload scalar field is `50 59 66, field_code:u8, 00, shifted_f64`. The shifted binary64 uses the extrusion shifted-IEEE transform. Each complete finite field retains its discriminator, decoded value, exact eight-byte encoding, payload-relative marker offset, and absolute source offset. The field frame does not assign a geometric or constraint role to the value.

A sketch repeated-type scalar pair is `00, type:u8, type, 41, 00 03 01 03 01 c0 45 04 00 80 86 02 00 03, first:shifted_f64, second:shifted_f64`. `type` is nonzero and the two serialized type bytes are equal. Both values are finite. The pair retains the exact discriminator through the final `03`, both decoded values, both exact eight-byte encodings, payload-relative offsets, and absolute source offsets. The frame does not assign a point, curve, constraint, or coordinate-space role to either value.

A sketch fixed pair has one of four exact forms: `04 e0 48 0e 02 03 80 84, 30, first:shifted_f64_suffix[7], 00, 30, second:shifted_f64_suffix[7]`; `08 02 03 01 03 01 c0 45 04 00 80 86 02 00 01, 30, first:shifted_f64_suffix[7], 30, second:shifted_f64_suffix[7]`; `08 02 03 01 c0 40 02 01 c0 45 04 00 80 86 02 00 01, 30, first:shifted_f64_suffix[7], 30, second:shifted_f64_suffix[7]`; or `0b 02 03 01 03 01 c0 45 04 00 80 86 02 00 03, 30, first:shifted_f64_suffix[7], 00, 30, second:shifted_f64_suffix[7]`. Each `30` marker and following seven bytes form one shifted binary64 atom. The emitted value is the finite shifted binary64 reconstruction multiplied by `1/4`; the seven-byte suffix is retained exactly. The pair retains its exact discriminator, both decoded values, raw suffixes, payload-relative offsets, and absolute source offsets. This field-specific scale does not change the common shifted binary64 transform and does not assign a point, vector, plane, entity, or constraint role to either value.

A sketch mixed pair is `04 e0 48 0e 02 03 80 84, 30, first:shifted_f64_suffix[7], 00, shifted_f32`. The first `30` marker and following seven bytes form a shifted binary64 atom; its emitted value is the finite reconstruction multiplied by `1/4`. The four-byte shifted binary32 atom has marker `40..5f` or `c0..df`; subtracting `0x10` from that marker and retaining the following three bytes produces one finite big-endian IEEE-754 binary32 value, widened exactly to binary64 without this scale. The pair retains its exact discriminator, both decoded values, both exact atom encodings, payload-relative offsets, and absolute source offsets. The frame does not assign a common unit or any geometric or constraint role to either value.

A sketch scalar-vector lane is one of two exact forms: `25 25 41 00 04 01 03 01 c0 45 04 04 80 86 81 02 00 01 00, atom+, 00`; or `25 25 41 00 04 01 07 01 c0 45 10 00 80 86 02 00 01 00, atom+, 00`. Each atom is one nonzero shifted binary64 or shifted binary32 scalar atom: binary64 uses marker `20..3f` or `a0..bf` and eight bytes, while binary32 uses marker `40..5f` or `c0..df` and four bytes. The final `00` is the lane terminator and is not a scalar value. Every atom decodes to a finite value. The lane retains its exact discriminator, ordered values and raw atoms, payload-relative discriminator, atom, and terminator offsets, and absolute source offsets. The lane does not assign a point, curve, constraint, unit, coordinate-space, or placement role to its values.

A datum-coordinate-system fixed pair has one of two exact forms: `0b 02 03 01 03 01 c0 45 04 00 80 86 02 00 03, 30, first:i56 BE, 00, 30, second:i56 BE`; or `80 8d 00 ff 80 81 01 02 01 00 00 00 87 d7 01 01 01 01 02 a5 30 21 a5 30 21 01 00 01 af ff df 02 01 02, 30, first:i56 BE, 00, 30, second:i56 BE`. Each signed atom has value `i56 / 2^55`. Its binary64 projection rounds the exact rational to nearest with ties to even; the exact seven-byte atom remains unchanged. The pair retains the datum operation and payload identities, exact discriminator, both decoded dimensionless values, both exact seven-byte two's-complement payloads, payload-relative offsets, and absolute source offsets. The frame does not assign an origin, axis, orientation, sketch coordinate, or constraint role to either value.

A sketch payload name field is `66, compact_type, 03, declared_len:u8, text[declared_len-2], 00`. The compact type is non-null; its decoded value, exact serialized token, payload offset, and absolute source offset are retained. At reconstructed payload offset zero, the type-free form is `03, declared_len:u8, text[declared_len-2], 00`; it has no compact type. In both forms text is nonempty printable ASCII. A complete name field opens a named payload interval ending exclusively at the next complete name field or the reconstructed payload boundary. Framed shifted-binary64 scalars, fixed pairs, and mixed pairs within that interval are retained independently in payload order. Bytes preceding the first complete name field remain outside named intervals.

A named payload interval whose name is exactly `Point` followed by a positive decimal ordinal is a named two-scalar record when the interval contains exactly two framed scalar fields. The values retain scalar-field order. The record assigns no axes, coordinate unit, geometric role, or placement. A zero ordinal, nondecimal suffix, missing scalar, or additional scalar rejects the typed record atomically.

A named payload interval whose name is exactly `Point` followed by a positive decimal ordinal is a fixed-point record when it contains no shifted-binary64 scalar, no mixed pair, and exactly one fixed pair whose discriminator begins with `04` or `08`. The fixed pair supplies two ordered scaled shifted-binary64 values. Three-member pairs beginning with `0b` remain independent native fields and do not participate in the fixed-point cardinality. The record retains the name, pair identity, decoded values, and source offset without assigning a sketch-coordinate, model-coordinate, annotation, or constraint role. A shifted scalar, mixed pair, zero or multiple point-pair forms, or an invalid point suffix rejects this fixed-point form atomically.

All same-name two-scalar records in one `SKETCH` operation form one native point group when their two values are bit-identical in order. The group retains every record in payload order and the common values. Any value conflict rejects the group atomically without rejecting the individual records. This grouping assigns no solved point position or coordinate axes.

An offset-store named point object begins at a bounded data block whose offset zero carries the type-free `Point<positive decimal>` name frame. Its extent is the minimal consecutive-block span containing exactly two complete framed scalars and no second complete name. Zero or one scalar extends the span; a second name or a third scalar rejects the object. The object retains every block identity in the span, scalar order and values, exact shifted-binary64 encodings, and exact source offsets. The record assigns no sketch ownership, coordinate unit, or model-space frame.

A sketch named-point block use exists when one resolved reference in the sketch's counted field addresses a block in a typed named-point span. It retains the sketch reference and ordinal, named-point identity, shared block, and block position within the point span. The relation assigns no ownership when the reference field does not address the point span.

A sketch preceding-named-point use exists when one typed named-point span ends at block ordinal `N` and one sketch operation's complete reference lane begins at block ordinal `N+1` in the same offset store. Every reference resolves, all references carry the lane length as their declared count, ordinals are contiguous from zero, and only the final reference carries the terminal marker. Exactly one named-point span must satisfy the predecessor relation. The use retains the complete point block span, first sketch reference, and following construction block. A block gap, store mismatch, incomplete lane, or multiple predecessor points rejects the relation atomically. This relation binds the named point to the construction lane without assigning a sketch plane or geometric role.

One or more sketch named-point block uses and one reconstructed sketch-point group form one native identity relation when they belong to the same sketch operation and named-point object, their `Point<positive decimal>` names are identical, and the group's two scalar values are bit-identical to the named-point values in order. The relation retains the point group, the independently framed named point, and every block use and sketch reference in reference order. No identity is assigned when the reconstructed payload has no matching conflict-free point group. The relation assigns no coordinate axes, unit, or solved point position.

A later `DATUM_CSYS` construction depends on a `SKETCH` operation when exactly one sketch-point identity addresses a named-point span related to the coordinate-system construction. The block relation is either one exact block shared by the point span and construction or a complete point span whose final block immediately precedes the construction's first block in the same offset store. The dependency retains the point-identity witness and the typed shared or consecutive block relation. The sketch must precede the coordinate-system operation. No dependency is assigned for zero, multiple, or later sketch candidates.

For that dependency, a datum-coordinate-system scalar aliases one scalar of a named sketch record when both typed fields have the same absolute scalar-marker offset and therefore address the same shifted-binary64 encoding. The alias retains the zero-based scalar ordinal, datum-coordinate-system scalar identity, and shared marker offset. Equal decoded values at different offsets do not establish an alias.

An `EXTRUDE` operation carries an ordered profile-reference field `01 02, field_tag:u8, 01, count:u8, reference[count-1], 01 03 79`, with `count >= 2`. The field tag is retained without assigning a semantic role to its numeric value. The payload may repeat the identical ordered encoded references as `01, count, reference[count-1], 00 00`; an exact unique repetition is retained as an independent witness of the list, including the duplicate index offsets. Profile indices use the same canonical `f0` and `f1` widths, retain their exact tokens and offsets, and resolve against offset-only OM data blocks under the same uniqueness rule.

The extrusion payload begins `0f 00 00 01 00` followed by two shifted-IEEE scalars. A shifted-IEEE scalar occupies eight bytes: adding `0x10` to its first byte and retaining the following seven bytes verbatim produces one big-endian IEEE-754 binary64 value. The header retains both finite decoded values and both exact eight-byte encodings. Overflow of the first-byte addition and non-finite reconstructed values invalidate the scalar header atomically.

The three-scalar extrusion branch places `11` and three self-delimiting scalar atoms after its unique body-reference field. `00` is exact zero. Markers `20..3f` and `a0..bf` begin eight-byte binary64 atoms decoded by adding `0x10` to the marker. Markers `40..5f` and `c0..df` begin four-byte binary32 atoms decoded by subtracting `0x10` from the marker; the finite binary32 value is widened exactly to binary64. The three atoms retain their ordered values, width forms, exact serialized bytes, and source offsets.

The same three-scalar clause framing applies independently to every complete body-reference occurrence in any operation record: the body-reference terminator is followed by a one-byte branch discriminator and three self-delimiting scalar atoms. Each complete clause retains its body-reference occurrence order, body object index, discriminator, scalar values, width forms, exact scalar bytes, and source offsets. A body occurrence without three complete scalar atoms does not produce a scalar clause.

A branch-`11` body clause may continue with a wrapped member lane `01, count:u8, (2e, compact_index, 00)[count-1]`, where `count >= 2` and compact indices use the non-null compact-index form. The lane is atomic and retains body-reference occurrence order, member order, decoded index, exact compact-index token, and source offset.

For `TRIM BODY`, the branch-`11` member lane is followed by `01, 02, compact_index, 00, 00, 01, object_index, 00, 00`. The compact index and terminal object index are non-null. The continuation is atomic and retains the anchoring body index, continuation index, terminal object index, both exact index tokens, and their source offsets.

A branch-`11` or branch-`1c` body clause may continue after its three scalars with an unwrapped reference lane `01, count:u8, reference[count-1], 00, 00, 0b, 00`, where `count >= 2`. Every reference in one lane uses either non-null compact-index encoding or `f0`/`f1` payload object-index encoding; encodings are not mixed. The indices address offset-only OM data blocks under the unique-resolution rule used by construction references. The lane is atomic and retains the body-reference occurrence, branch discriminator, encoding, ordered decoded indices, exact encoded index tokens, ordered resolved targets, and source offsets. A wrapped branch-`11` member lane begins with `2e` after its count and is disjoint from this form.

An `EXTRUDE` construction profile is complete when its profile-reference field has contiguous zero-based ordinals, every reference resolves uniquely, and exactly one duplicate list repeats the same non-empty ordered object-index sequence byte-for-byte. The construction profile retains the ordered object indices, resolved blocks, and index source offsets from both encodings. A missing or repeated duplicate list, gapped ordinals, or an unresolved input rejects the complete profile atomically. The direct body-reference bytes inside the body-write frame are the body-image endpoint of that same frame and are not an independent profile witness.

A wrapped operation-body member is a body operand when its compact index differs from the anchoring body index and resolves within the body identity namespace selected by the owning operation. An operation whose inputs select one offset store resolves operands only to body-reference fields selecting the same store and requires the indexed data block to exist in that store. The operand retains the exact target block. An operation without input-selected stores resolves operands only to body-reference fields from operations without input-selected stores or to validated segment body-binding tuples. Segment body aliases do not resolve offset-store operands. Inputs selecting multiple stores establish no body operands. Every operand retains its body clause, member order, serialized identity, resolved target, and source offset. Other wrapped members retain only their native member representation.

A `SEW` operation projects as a neutral body-sew feature. Without a unique
primary-body field or without body operands, the body selection is unresolved.
With both fields, the primary body is the first participant and the remaining
participant order is the wrapped-member order. A segment-body selection
resolves only when every participant has a surviving segment body identity. An
offset-store selection resolves to feature-local bodies only when the primary
body and every operand address distinct blocks in the same selected store. A
mixed segment/offset selection, a missing operand identity, or an ambiguous
namespace retains the complete ordered native object-index selection
atomically. The operation record does not assign a gap tolerance, so the
neutral tolerance remains absent.

A `TRIM BODY` operation projects as a neutral body-trim feature. One
unambiguous primary body identifies the target independently. One or more body
operands are required to identify the tools; wrapped-member order defines the
ordered tool-body selection. Target and tools resolve atomically through
surviving segment body bindings only when their participant body sets are
pairwise disjoint. When the operation selects one offset store, the primary
body retains its exact local data-block identity. Every tool also retains its
exact local data-block identity when the target and ordered tool indices are
distinct. Mixed or ambiguous segment/offset namespaces retain both complete
native selections atomically. The body clauses do not assign which side is
retained, so the neutral retained side is unresolved.

A `DELETE` operation with a primary-body field projects as a neutral
delete-selected-bodies feature. The field identifies the selected body, not an
output. A uniquely bound body image resolves the selection; an ambiguous body
binding retains the native selection. Without the primary-body field, the
record does not identify a body target and remains a native operation.

A `TEXT` operation is a history feature that builds curves, the outlines of a
text. §7.1 "The `TEXT` operation label identifies a text curve." defines its
projection.

Bodies named by validated segment binding tuples exist at the start of retained feature history when their streams reconstruct neutral bodies. A body-write frame without a reconstructed body retains its native result identity and does not synthesize neutral geometry. A `DELETE` primary-body field consumes the selected body image and never establishes a writer. A Boolean target list writes its selected body image. A `SEW` or `TRIM BODY` body operand consumes that body image when the body's latest decoded writer precedes the operation. Boolean tool operands follow the same ordering rule. A later writer supersedes earlier consumption. Every segment binding receives one terminal or consumed lineage status when the complete ordered history resolves atomically. A lineage mapping is complete only when one status exists for every validated segment binding and those bindings cover every emitted partition image. An empty ordered operation set is complete: each bound image is an initial terminal image. Missing or ambiguous status, or incomplete image coverage, leaves lineage selection unresolved and retains every emitted image. A complete mapping may retain every emitted body; this is a resolved all-terminal result, not an unresolved selection. Terminal selection retains at least one but fewer than all images; an all-terminal mapping is retained without pruning.

An `OFFSET` operation projects as a neutral surface-offset feature. Exactly one
segment-bound output image establishes a native support selection when its
region, shell, and face ownership graph contains at least one OFFSET_SURF and
every owned OFFSET_SURF construction carries the same bit-exact signed
distance. The distinct base-surface identities form that selection. Each base
surface resolves to a neutral face only when exactly one distinct face owns it.
The neutral distance is the carrier distance when every resolved face has
forward sense and its negation when every resolved face has reversed sense. A
missing or multiply owned base surface, or mixed resolved face senses, leaves
the neutral distance unresolved; missing or multiply owned base surfaces retain
only the native selection. Procedural surfaces in other bodies of the same
stream do not participate.

The `BLEND` operation label identifies an edge-blend construction, and `FACE_BLEND` identifies a face-blend construction. Output-body BLEND_SURF membership does not assign carriers, support faces, radius, or radius-law form to an individual operation. A body can contain surfaces associated with several operations. The GROUP-owned FEAT and FACE-owned FACR integer-key relation is structural and does not establish face creation direction.

The structured extrusion branch begins `32 00 00` after its unique body-reference field, followed by one shifted-IEEE binary64 scalar whose finite value and exact eight-byte encoding are retained. A counted fixed-width lane follows as `01, count:u8, (3d, extended_compact_index, 00)[count-1]`, where `count >= 2`. Each wrapped index uses exactly `80..fe, low:u8` and decodes as `(marker-80)*256+low`; direct and null forms are invalid in this lane. The complete fixed-width atoms and their exact source offsets are retained. Two counted compact-index lanes follow, each framed `01, count:u8, index[count-1]` with `count >= 2`. Compact indices use `00..7f` as direct values, `80..fe, low:u8` as `(marker-80)*256+low`, and `ff` as null; null is invalid in these lanes. Both lanes retain their decoded indices, exact tokens, and exact source offsets. Indices in all three lanes address offset-only OM data blocks under the unique-resolution rule used by profile references. The branch ends `00 01, object_index, 00 00`, using the feature object-index form. The terminal object index retains its exact token and offset and equals the body object index anchoring the branch.

A complete structured-`32` extrusion construction requires exactly one self-witnessed structured branch, one non-empty profile-reference field with contiguous ordinals, and unique data-block resolution for every profile reference and every member of the branch's three index lanes. It retains the branch, body identity, ordered profile references, and the four resolved block lanes without assigning unresolved semantic roles to the three branch lanes. A duplicate branch rejects the construction atomically.

An `EXTRUDE` operation projects as a neutral extrusion. Exactly one complete construction profile supplies its native profile identity; no complete profile or simultaneous branch-`11` and structured-`32` profiles leave the profile unresolved. A nonempty complete transferred output set containing only solid bodies selects solid construction; one containing only sheet bodies selects sheet construction. An empty, incomplete, mixed, wire, or general output set leaves the solid selection unresolved. When the primary body has no preceding writer, resolves to exactly one transferred solid or sheet output, and the extrusion is its first writer, the Boolean mode is new-body. Wire, mixed-dimensional, multiple, absent, and later writer states leave the Boolean mode unresolved. The scalar lanes do not assign direction, start condition, termination, or draft, so those fields remain unresolved.

A `BLOCK` payload begins `control:u8, 00 00 01 00 00`, eighteen contiguous canonical payload references, `01`, one terminal canonical payload reference, eleven `ff` bytes, and four zero bytes. A canonical payload reference is `f0, value:u8` for `0..255` or `f1, value:u16 BE` for `256..65535`; noncanonical widths invalidate the complete field. The nineteen ordered references retain their exact tokens and offsets and address offset-only OM data blocks under the uniqueness rule used by sketch and extrusion profile references. The control byte is retained independently of the ordered reference lane.

The logical `BLOCK` construction payload is the bytewise concatenation of all eighteen resolved member blocks followed by the resolved terminal block. Fields may cross source-block boundaries. The reconstructed payload retains its exact length and hash, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets.

Within the reconstructed `BLOCK` construction payload, shifted-binary64 scalar fields and compact-code name fields use the sketch payload field frames, including exact scalar encodings. A complete name field opens an interval ending at the next complete name or the payload boundary, and retains every complete scalar field in that interval in payload order. A `Point<positive decimal>` interval containing exactly two scalar fields is a typed construction point with the two values in native coordinate order. The record assigns no placement frame or geometric role to the coordinates. Any other scalar count rejects the typed point atomically without rejecting the underlying name or scalar fields.

All same-name construction points in one `BLOCK` operation form one point group when their two coordinate values are bit-identical in order. The group retains every point record in payload order and the common coordinates. Any coordinate conflict rejects the group atomically without rejecting the individual point records.

A `BLOCK` operation parameter binding selects the first declaration of its dimension run. The run consists of exactly three consecutive, unqualified declarations `pN`, `p(N+1)`, and `p(N+2)` in one OM section's expression-record order. Each declaration resolves uniquely to one finite millimeter expression in one shared expression table in that section. The typed dimension set retains every anchor binding, the three ordered declarations and expression records, and the three values in model millimeters. A section or expression-table boundary, nonconsecutive name or index, ambiguity, non-length unit, or unevaluated value rejects the complete dimension set.

The owning `BLOCK` feature links the complete typed dimension set and construction independently. Dimension order is native parameter order. Placement requires that complete ordered dimension set. The placement body is the feature's exactly one transferred solid output, or, when the feature has no transferred output relation, the document's exactly one connected solid body. In the latter form, a complete unique placement proof also identifies that surviving body as the block output. Its complete ownership graph contains exactly one region and one shell. The shell's planar surfaces form exactly three mutually orthogonal normal bands, every band has two distinct extrema, and exactly one permutation of the three extrema separations matches the ordered dimensions within the document linear tolerance. Owned non-planar faces do not participate; this preserves the primitive frame after later curved operations modify the terminal body. Faces outside the placement body do not participate. Each normal is initially oriented so its first non-zero model-space component is positive. After dimension ordering, the third axis and its offsets are reversed when required for a right-handed frame. The three resulting minimum plane offsets define the origin. These ordered axes and origin form the local-to-model transform. Missing dimensions, multiple explicit outputs, multiple candidate fallback bodies, a non-solid body, multiple regions or shells, an incomplete ownership graph, additional owned plane directions, non-orthogonal bands, missing extrema, zero or multiple dimension-to-band permutations, or a separation outside the document linear tolerance leave placement absent.

The unique-body fallback has no serialized output field. Its output identity is
derived only from the complete body and placement proof above.

The dimension and placement constructions do not by themselves identify the
Boolean result operation. When the operation has no explicit transferred body
relation and the unique-body placement form identifies the surviving solid,
the block is new-body only when no preceding history operation writes that
solid. A segment binding is not itself a history writer. With an explicit output, the
block is new-body only when that output and its native primary-body identity
have no preceding writer. Other forms leave the Boolean result operation
unresolved.

A `BLOCK` operation projects as a neutral rectangular block. A complete typed
dimension set supplies its ordered local x, y, and z dimensions. The feature
binds its dimensions to the design parameters for those expressions. Each
parameter names its native expression record. Placement transfers only
when the planar extents uniquely map to that ordered dimension set; absent
placement does not imply the identity transform.

A complete block construction requires nineteen contiguous reference ordinals, one uniform control byte, exactly eighteen nonterminal members, one final terminal reference, and unique data-block resolution for every reference. It retains the member lane and terminal reference as distinct fields. Missing, reordered, differently controlled, incorrectly terminated, or unresolved inputs reject the construction atomically.

A direct body-reference field is `01 02 10, object_index, ff`. `object_index` uses the feature object-index form: `00..7f` is direct, `80..8f` contributes the high index byte and is followed by one low byte, `90` is followed by a big-endian `u16`, and `ff` is null. Every complete non-null direct field in a bounded operation record is retained in byte order. Exactly one direct field identifies an unambiguous primary-body selection; records containing zero or multiple direct fields do not establish that selection.

A nested operation body-write frame is `01 02, body_identity:u8, group_node:relation_object, 97 75 01 02, endpoint_class_index:u8, body_image:relation_object, ff`. `endpoint_class_index` is a nonzero one-based ordinal in the owning section's contiguous class registry. The selected class is `UGS::CM_BREF_DATA`. A zero index, an index outside that registry, or another class rejects the body-write relation. Both object indices are non-null and use the canonical operation relation-index form: direct `00..7f`, compact `80..8f` plus one low byte, `90` plus big-endian `u16`, `a0..af` plus big-endian `u16`, or `f1` plus big-endian `u16`. Body identities are allocated from `0b` and remain persistent across all operations and record areas that write the same body. `group_node` is the partition-local Parasolid GROUP node that owns the entities created by the feature. `body_image` is the offset-store object containing the body's serialized image at this write state. Every frame is one output-body write. One operation may contain multiple frames and writes every body named by those frames; all frames of one operation use the same group node. The newest record area's frame identifies the current image of its body. Frames in older record areas retain historical write-state images. Each frame retains its body identity, group node, endpoint class index, body-image object, exact serialized index tokens, byte length, and absolute offsets. The body image resolves through the data-block, object-frame, and segment-alias chain. A plain cached-body stream alias equal to the body identity is an explicit body-binding witness. Partition-stream aliases use a separate identity namespace.

The body-image object selects a data block only when exactly one offset-only
indexed section contains that nonzero block ordinal. Zero matching sections or
multiple matching sections leave the body-image block unresolved.

A resolved body-image block uses a plain cached-body stream when exactly one
plain segment tuple has `body_alias_object_index` equal to the frame's body
identity. Partition tuples do not participate in this alias namespace. Zero or
multiple matching plain aliases leave the segment use unresolved.

Independently of body-image block resolution, exactly one plain segment tuple
whose `body_alias_object_index` equals the frame's body identity establishes a
persistent body-identity segment use. The relation maps the body write to the
unique body in that plain stream. Partition aliases do not participate. Zero or
multiple matching plain aliases, or zero or multiple bodies in the selected
stream, leave the body-write output unresolved.

Plain cached-body streams form consecutive body-history runs in the segment
stream directory. The final plain tuple in a complete run has stream role 16,
no earlier tuple in that run has role 16, and the following compressed stream
is the run's partition. Every plain binding in that complete run belongs to
the following partition's local kernel-node namespace. A missing or duplicate
plain tuple, an intervening non-plain stream, a missing following partition,
or an absent or repeated terminal role leaves the partition scope unresolved.

A body-write GROUP node resolves only inside the partition scope selected by
its body-image stream's complete run. Every retained GROUP update with the
same node ID in that scope belongs to the relation in stream order. Equal node
IDs in other partitions do not participate. A resolved partition scope with no
retained GROUP update keeps the scoped node relation without importing a
record from another partition.

A labeled or unlabeled body-write GROUP also establishes a direct partition
scope when at least one retained Partition or Deltas GROUP record has that node
ID and every such record belongs to one partition namespace. Plain GROUP
records use their own primary-stream namespace and do not participate in this
partition relation. Zero records, an unpaired Deltas record,
or matches in multiple partition namespaces reject the relation. The relation
binds the frame's persistent body identity to that partition. Every labeled
write carrying the same body identity writes the unique body in that partition
when the partition contains exactly one body. Zero or multiple partition bodies
leave operation outputs unresolved. This direct GROUP relation is independent
of the plain cached-body history relation and does not equate a partition tuple
alias with a body identity.

A Parasolid GROUP uses the primary or status-framed Deltas field grammar in
§4.2. Its `first_member` pointer is the head of the MEMBER_OF_GROUP chain.
A member row has six pointers. Slot zero references the owning GROUP, slot one
references the member entity, slots two and three are `next` and `previous` in
the entity's attribute/group chain, and slots four and five are `next_member`
and `previous_member` in the GROUP's member chain.

The head has null `previous_member`. Following `next_member` to null yields
head-to-tail order without reversal. Each non-null adjacent link has the
reciprocal `previous_member`, and every row points back to the same GROUP.
The two chains use distinct pointer pairs. The member entity belongs to
INSTANCE, FACE, REGION, LOOP, EDGE, VERTEX, SURFACE, CURVE, or POINT, subject
to the GROUP's member-family selector. A mixed GROUP permits those families
in one chain. A cycle, duplicate identity, missing row, cross-GROUP row, or
broken reciprocal link does not form a complete membership chain.

Each GROUP member carries its serialized source node label. The GROUP and its
members share the owning Plain or Partition primary-stream namespace. A
duplicate primary XMT does not identify a unique source record. Duplicate GROUP
node labels do not select a chain.
For a represented graph family, the member XMT is first checked as an exact
identity in that primary stream's current graph;
the graph record must have the same entity family and serialized node label.
When that exact identity is absent or carries a different node identity, a
current member XMT may instead be selected only when exactly one record of the
same entity family in the graph carries the serialized node label. Node
labels are not compared across families. A missing node label, an
invalid exact identity, zero same-family matches, or multiple same-family
matches leaves the historical member XMT retained without a current-member
identity.

A body-write result state contains the current FACE, EDGE, and VERTEX members
of its resolved GROUP in GROUP order. These are feature-local intermediate
topology identities. They do not require the member to survive in the saved
neutral body. BODY, SHELL, LOOP, FIN, and REGION members remain native GROUP
evidence because the feature result state has no corresponding member lane.
All body writes of one operation form one feature result state. Its body
identities follow write order; GROUP members follow write and member order.
An identity shared by distinct GROUP lists occurs once. Repeated member
claims within one GROUP list reject that result state.

An explicit Boolean operation admits a body-write output relation only when it
has exactly one body-write frame, that frame's body-image object equals the
Boolean target object, and the same object is absent from the ordered tool
lane. A mismatching or repeated frame remains exact native evidence but does
not establish feature output lineage.

A direct operation tagged-reference field is `01 02 17, object_index, ff 80 00 00 02`. `object_index` is non-null and uses the canonical feature object-index form. The field retains the tag, object index, exact serialized token, byte length, and absolute offsets. The object index independently resolves to one offset-only OM data block only under the unique-store resolution rule; an unresolved target remains unresolved. The field does not assign a body, operand, input, output, seed, transform, or construction role.

A direct operation data-block reference field is `01 02 03, object_index, 01 00 00 00 00 00`. `object_index` is non-null and uses the canonical feature object-index form. The field retains the object index, exact serialized token, byte length, and absolute offsets. The object index independently resolves to one offset-only OM data block only under the unique-store resolution rule; an unresolved target remains unresolved. The field does not assign a body, operand, input, output, seed, transform, or construction role.

A bounded operation payload's terminal common-frame suffix is
`local_ordinal, local_ordinal, object_index, 00`. Both local-ordinal tokens are
non-null, byte-identical, and canonical. The object index is canonical and may
be null. The suffix is admitted only when it has one unique framing.

An exact common frame is `prefix, local_ordinal, local_ordinal, object_index,
00`. The general prefix is
`direct_index, extended_compact_index[2], 01 03 02, state[8]`;
`direct_index` is one byte in `00..7f` and each extended compact index is
`80..fe, low:u8`. A `DELETE` payload may instead use
`direct_index[3], 01 01 01, state[8]`. All prefix indices are non-null. The
duplicated ordinal and object index use the terminal-suffix rules. Every exact
common frame in a bounded operation payload is retained in source order with
its layout marker, ordered indices, eight state bytes, duplicated ordinal,
nullable object reference, exact tokens, byte length, and token offsets. The
fourth state byte is the Boolean `m_legacyInactiveModules`, and the fifth state
byte is the Boolean `m_modifiesParasolidData`. For either Boolean field, `00` is
false, `01` is true, and another value retains the state lane without a typed
Boolean value. The sixth and seventh state bytes are the exact two-byte
`m_splitTrackingData` representation. The eighth state byte is the unsigned
`m_groupCount`. The first three state bytes are retained as an untyped
operation-state prefix. They do not identify a Boolean suppression value or
an operation-state object. A suppression assignment requires the independent
operation-to-state-object and state-object-to-typed-value relations defined in
OM-10; neither relation follows from the common-frame bytes.
When the nullable object index is non-null and exactly one offset-only store
contains that ordinal in its indexed block range, the common frame retains the
corresponding native data-block identity. Otherwise it retains the exact
object-index lane without a data-block target. A terminal suffix applies the
same rule to its object index. This data-block relation identifies serialized
object storage only; it does not assign an operation state or suppression role.
Legacy module inactivity does not assign feature suppression. A terminal suffix
links the common frame ending at that suffix. Absence of that link does not
invalidate the terminal suffix because an outer terminal suffix may follow a
nested common frame.

The Parasolid `UGS/ObjectState` attribute is not a common-frame state field. Its
code-3 character value and any topology owner follow section 9.4; the class
name alone does not assign operation suppression.

An object-ID-bounded record in a section declaring `UGS::EXP_expression` declares a parameter name as `04, declared_len:u8, name[declared_len-2], 00`. `name` is `p`, one or more decimal digits, and an optional underscore-prefixed qualifier composed of ASCII letters, digits, and underscores. A declaration record contains exactly one such name frame. The parameter index is the decimal integer after `p`. The record may contain one additional frame with the same framing whose text is a context-free constant numeric expression; this is the declaration-local literal. Multiple numeric-expression frames make the declaration literal ambiguous without invalidating the parameter declaration. An exact unique name match binds the declaration to the value record carrying `(Number [mm|degrees]) name: expression; `.

A declaration can contain a `02 (01|03) 82 (cc|c8) 01` scalar lane, a one-byte control, three slots, and `f0 (00|01)`. The first slot states the expression's cached numeric value. A scalar is `00` for zero, `01` for one, `02` for two, or a four- or eight-byte quarter-scaled scalar in the pattern atom encoding. Single-scalar lanes have prefix `02 03 01 0c`, `22 01 82 c8 01`, or `02 (01|03) 82 (c8|cc) 01`, followed by the scalar and `f0 (00|01)`. The cache is stated only when one complete lane is found and the declaration binds uniquely to the expression. The other two slots do not state the cache. In a size-framed expression section without an indexed declaration, a complete named declaration with a repeated compact trailer can bind its cache to the single expression of that name in the entry. When the declaration has inline formula text, it must match that expression.

An offset-only OM data block references a persistent OM object as `04 00, object_index, 02 0b`, using the same object-index form as feature operation headers. Complete fields retain their decoded object ID, exact serialized token, and block byte order. An object ID resolves to a target record or parameter declaration only when exactly one record with that ID occurs in the same directory entry.

An operation input slot depends on every uniquely resolved parameter declaration referenced by its target data block. Binding order is operation-header slot order followed by reference byte order within each block. When exactly one numeric-expression record names the declaration, the consumption edge also identifies that expression record. The binding establishes parameter consumption but does not assign a dimensional role to the parameter.

All binding occurrences for one operation and one expression form one parameter
use. Its occurrences retain ascending source-offset order, including repeated
slots. Parameter uses are references, not ownership: their native records retain
the use relations. Payload strings remain in their native records.

Each expression becomes a design parameter. Where all expressions come from one table, the parameter's position follows its physical record offset. Its native expression record names the table, and `nx:expression-table-marker` keeps the table marker. Formula text remains available in the native expression record.

A version 11 operation binds an operand to the expression parameter where the operand's role is read. Each other representable parameter use is a Rule N(a) native option `nx:<parameter use id>`, the id without its leading `nx:`, bound to the expression parameter. The uses of a `SKETCH` operation are options of its sketch. A preceding body writer or construction dependency is a Rule N(a) feature selection under `nx:parents`.

The `Container` label identifies an object-model grouping record, not a modeling operation. Its bounded native record and payload remain retained, and it does not create a neutral feature. Later feature ordinals retain their physical label positions.

The `MASTER SNAPSHOT BODY` label identifies a captured-result base feature.

The `BREP` label identifies direct stored boundary-representation geometry. It
projects to `Stored` when its result-body list is nonempty and contains
each body identity once. A body-writing `BREP` record without a resolved
result-body relation identifies a body-affecting direct BREP whose result-body
relation remains unresolved. It retains the `BrepUnresolved` family and its
feature-result topology; a BREP record without the body-write frame remains
native.

The `MIRROR_FACE` operation label with a body-write frame identifies a
body-affecting face-mirror construction. Its source-face, mirror-plane, and
copy or replace roles remain unresolved until the serialized construction
relations assign them. A record without the body-write frame remains native.

The `Mirror Feature` operation label identifies a mirror of features about a
plane.

The `SUBDIVISION_BODY` operation label with a body-write frame identifies a
body-affecting subdivision-body construction. Its first payload selector names
`UGS::ModlSubdiv::SubdivisionBodyFeatureParms` in the owning OM class list. The
selector value is the class ordinal plus one. A record without the body-write
frame remains native.

The `TOPOLOGY_OPTIMIZATION` operation label with a body-write frame identifies
a body-affecting topology-optimization construction. Its input and optimization
roles remain unresolved until the serialized construction relations assign
them. A record without the body-write frame remains native.

The `DATUM_PLANE` and `EXTRACT_DATUM_PLANE` operation labels identify datum-plane
history operations. Their model-space frame remains unresolved until the
operation's scalar-pair roles and coordinate space are established.

The `SPHERE` operation label identifies a primitive spherical construction.
Neutral projection requires exactly one connected solid result body with one
face whose owned surface is a valid sphere with finite center and positive
radius. When the operation has no result-body relation, that complete witness
must be unique among the model bodies. A spherical surface in a larger result,
an ambiguous body set, or a result body with an earlier writer remains a
native operation.

The `SIMPLE HOLE`, `CBORE_HOLE`, and `CSUNK_HOLE` payload template is the unique payload string beginning `Hole_` and is underscore-delimited. The admitted templates are `Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer`, `Hole_GeneralHole_Counterbored_Through`, `Hole_GeneralHole_Simple_Blind`, `Hole_GeneralHole_Countersunk_Through`, and `Hole_GeneralHole_Countersunk_Blind`. The first identifies a general simple hole extending through all material, with chamfer treatments at its entry and exit. The second identifies a counterbored hole extending through all material. The third identifies a simple hole with a blind termination. The fourth identifies a countersunk hole extending through all material. The fifth identifies a countersunk hole with a blind termination. The template tokens form one atomic construction; a missing or additional `Hole_` string or missing, reordered, or unknown token does not produce a typed hole template. Neutral projection retains through-all extent for the through templates, the simple, counterbored, or countersunk entry form, and both chamfer tokens when present. Blind extent projects only when the complete body-topology witness defined below supplies it. Counterbore and countersink dimensions remain unresolved unless the complete body-topology witness defined below supplies them; scalar lanes do not assign those dimensions.

A `SIMPLE HOLE` operation can also carry exactly one of `Hole_ThreadedHole_M Profile_Blind` or `Hole_ThreadedHole_UNC_Blind`. The template retains the `M Profile` or `UNC` family token and `Blind` axial extent. It is a native threaded-hole template only; it does not assign thread designation, diameter, pitch, hand, depth, or neutral `HoleSpecification` fields. Those fields require independent serialized roles.

The operation labels `HOLE PACKAGE`, `RIB`, `CHAMFER`, and `THICKEN_SHEET` identify their corresponding construction families. Neutral projection preserves the family as a hole, rib, edge chamfer, or face-thickening operation. Undeclared operands, sidedness, draft, Boolean state, and dimensions outside the rules below remain unresolved.

The `SHELL` operation label identifies a thin-wall shell construction. Its leading parameter-class selector is a one-based index into the owning section's class registry and selects `UGS::HOLLOW_PARMS`. The parameter class and body-write endpoint class belong to separate fields. Its input bodies, removed faces, wall thickness, outward side, offset mode, corner join, and intersection policies remain unresolved until their serialized construction roles are assigned.

The operation labels `ASSOCIATIVE_INTERSECTION` and `Intersection Curve`
identify section constructions producing intersection curves from two source
shapes. Neutral projection retains unresolved source selections and unresolved
approximation state until their serialized construction fields are assigned.

The `LINE` operation label identifies an associative line: a line segment
that a construction builds from references.

A `THICKEN_SHEET` operation with exactly one solid output body has a resolved thickness when that body's complete topology owns one or more `OFFSET_SURF` carriers in one of two forms. In the one-sided form every owned carrier has the same bit-exact finite nonzero signed distance; the absolute distance is the thickness. For resolved support faces, positive distance is forward on a forward-sense face and reverse on a reversed-sense face; negative distance reverses that mapping. The neutral side resolves only when every selected face produces the same result. In the symmetric form the owned carriers divide into positive and negative distances with one common absolute bit pattern and identical nonempty sets of support surfaces; twice the absolute distance is the thickness and the side is both. Other distinct signed distances or unequal positive and negative support sets leave the thickness unresolved. The selected support surfaces retain their native identities. They resolve to neutral faces only under the same one-support-to-one-distinct-face ownership rule as `OFFSET`; otherwise the selection remains native.

An `FSET` parameter payload begins with `class_index:u8, 00 00 01, zero[17]`. The class index is nonzero and addresses the owning OM section class declaration at ordinal `class_index - 1`, naming `UGS::FSET_parms`. The construction field begins at payload offset 21.

A prefix-anchored `FSET` index lane is `01, declared_count:u8, compact_index[declared_count-1], 00 03 00`. The count is at least two. Each index uses the non-null compact-index encoding and retains its exact token, decoded value, serialized order, and absolute source offset. The distinct empty spelling is `00 00 03 00`; it has no count byte or index members. The empty and counted layouts retain their parameter-class index and payload source offset. A malformed parameter prefix, zero class index, null or truncated compact token, count mismatch, or missing suffix rejects the complete lane atomically. Compact values have no assigned target namespace or selection role.

An `FSET` operation payload contains at most one two-group reference graph framed as `01, byte-length:u8, 3c, selector, reference[2], 3e, reference[3], 00 03 00`. `byte-length` counts from `3c` through `3e` inclusive. The selector is nonempty printable ASCII and excludes `3e`. Every reference is the non-null feature object-index form `90, object-index:u16 BE` and independently uses the unique-store resolution rule. The graph retains the selector, the two reference groups without merging or reordering them, exact reference tokens, and source offsets. An incorrect bound or suffix, an empty or nonprintable selector, a malformed reference, an incorrect group cardinality, or multiple complete graphs rejects the graph atomically without rejecting the bounded operation record.

When every reference in one `FSET` group resolves in one offset store, bytewise concatenation of that group's blocks in serialized order is its logical construction payload. The first and second groups remain separate payloads. Physical block boundaries do not delimit payload fields. Each payload retains its group, exact length and hash, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets. An unresolved or cross-store group remains unreconstructed without preventing independent reconstruction of the other group.

The operation labels `Pattern Feature`, `Pattern Geometry`, `Geometry Instance`,
and `Multi Instance Output` identify repetition constructions. Neutral
projection preserves an unresolved pattern with an unresolved seed selection
until its input records supply the pattern form, transform, and seeds.

`Pattern Feature` and `Pattern Geometry` payloads contain at most one ten-slot construction-reference graph in one of two exact layouts. The canonical layout is `61, reference[0], ff 00 ff 01, reference[1], reference[2], 61, reference[3], ff 00 ff 01, reference[4], reference[5], ff 62, reference[6], reference[7], ff 00 00 01, reference[8], nullable-reference[9], ff ff 01`. The compact layout is `3b, reference[0], ff 00 01, reference[1], reference[2], 3b, reference[3], ff 00 01, reference[4], reference[5], ff 3c, reference[6], reference[7], ff 00 00 01, reference[8], nullable-reference[9], ff ff 01`. In both layouts a null terminal slot is one `ff` byte. `Geometry Instance` payloads contain at most one reference field framed as `00 ff ff, reference, 01 02 00 ff ff ff ff ff ff ff ff ff 00 00 00 01 02`. Non-null references use the canonical object-index encoding and unique-store resolution rule and retain their exact tokens, offsets, and layout. Missing fixed bytes, null required slots, noncanonical references, or multiple complete fields across either graph layout reject the entire field without rejecting the bounded operation record.

When the nine required graph references and optional non-null terminal reference resolve to one offset store, bytewise concatenation of their blocks in slot order is the logical pattern construction payload. Physical block boundaries do not delimit its fields or assign semantic roles to graph slots. The payload retains its exact operation family, reference layout, length and hash, ordered non-null references and block identities, payload-relative block starts, exact block lengths, and absolute source offsets. An incomplete, out-of-order, unresolved, or cross-store graph remains unreconstructed. Complete canonical `66 32 03` printable-string frames in the logical payload retain their values, payload-relative offsets, and exact absolute source offsets across block boundaries.

A canonical named-target envelope begins with `e0 3c 01 16 a1` in a logical pattern construction payload or a complete witnessed extrusion profile payload. The profile payload is the bytewise concatenation of its ordered resolved profile blocks. Physical block boundaries do not delimit the envelope. The complete field is `e0 3c 01 16 a1, reference, a7 01 66 32 03, length:u8, name[length-2], 00`. The reference uses its shortest non-null feature-object encoding: one direct byte for `0..127`, `80..8f, low:u8` for `128..4095`, or `90, value:u16 BE` for `4096..65535`. The name contains `1..253` printable ASCII bytes, including spaces; its length byte equals the name length plus two. A null, noncanonical or truncated reference, mismatched fixed byte, invalid name length, nonprintable name, or missing terminator rejects that envelope without rejecting other complete fields in the payload.

The named target retains its construction owner and owner kind, operation label, field ordinal, exact name, numeric reference and token, payload-relative envelope offset, and absolute source offsets of the envelope, reference token, and `66 32 03` name marker. The reference resolves through the unique offset-store rule. Index zero remains unresolved because it names the store control, not a column record. An unresolved or ambiguous reference retains the complete named field without a block target. Equal names do not establish block identity. One exact shared resolved target associates construction owners without assigning a seed role or pairing the individual named members that address that target.

A `Geometry Instance` reference addresses one offset-store block. The block can contain a fragment of an inner field; its bounds do not define a complete instance record or assign a seed or transform role.

The logical pattern construction payload also uses the shifted-IEEE binary64 lane defined for draft construction graphs. Each complete lane retains its ordered decoded values, exact eight-byte atoms, payload-relative discriminator and atom offsets, and absolute source offsets across block boundaries.

`Pattern Feature` payloads contain at most one counted reference lane. Its exact framing is `01, declared_count:u8, reference[declared_count-1], 00 00 00 37 ff ff 01 00 00 00 38 ff 01 ff ff ff ff 01 ff`, with `declared_count >= 2`. Each reference is a non-null canonical object-index encoding and uses the unique-store resolution rule. The lane retains its declared count, ordered references, exact reference tokens, and absolute reference offsets. The fixed trailer terminates this lane. The framing does not assign seed, transform, or output roles to the references.

`Pattern Feature` and `Pattern Geometry` payloads contain at most one transform lane. The scalar-row form is `01, count, row[count-1], row-schema-index-1, 00 00 01`, where `count >= 2` and every row uses one common nonzero `row-schema-index`. A `Pattern Feature` row is `row-schema-index, 01 00 00, shifted-scalar, 00 01 00 00 00 00 01 00 00 00 00 01 01 03, selector, 01, ordinal, 00 00 ff 00 00`. A `Pattern Geometry` row is `row-schema-index, 01 00 00 00 00 01 00, shifted-scalar, 00 00 01 00 00 00 00 01 01 03, selector, 01, ordinal, 00 00 ff 00 00`. Each shifted scalar is one self-delimiting pattern atom. A first byte in `40..5f` or `c0..df` opens a four-byte atom, and a first byte in `20..3f` or `a0..bf` opens an eight-byte atom; another first byte opens no pattern atom. A four-byte atom `b0 b1 b2 b3` expands to binary64 bytes `(b0 - 0x10) b1 b2 b2 b2 b2 b2 b3`. An eight-byte atom is a shifted binary64. Every pattern atom states four times its value, so the decoded value is the binary64 scaled by `1/4`. Each selector is a non-null compact index and row ordinals are exactly `1..count-1`. The lane retains its row schema index, count, ordered scalar encodings, in which `binary32` names a four-byte atom and `binary64` an eight-byte atom, exact scalar bytes and offsets, decoded values, selectors, exact selector tokens and offsets, and source offset. A zero or changed row schema index, mismatched terminal schema index, malformed count, a first byte that opens no pattern atom, null selector, incorrect ordinal, incomplete row or terminator, or multiple complete lanes rejects the lane atomically. Scalar and selector roles are not assigned by this framing.

The pattern row schema index addresses the owning OM section class declaration at ordinal `row-schema-index - 1`. The instance class is `UGS::ModlUtils::PatternInstance`, whose base chain is `UGS::ModlUtils::PatternInstanceBase`, `UGS::OM::SubObject`, and `UGS::OM::MethodicObject`. Class identity does not assign physical roles or units to the row scalars. The compact row key is an unsigned value in the owning operation lane, including zero. Its numeric value is separate from the explicit row ordinal and does not establish an offset-store or feature-operation reference.

`Pattern Feature` also admits the wide-row form `01, count, row[count-1], row-schema-index-1, 00 00 02`, with the same count, common nonzero row schema index, selector, ordinal, and row-tail invariants. Each row is `row-schema-index, pattern-atom8, pattern-atom8, 00 00, pattern-atom8, pattern-atom8, 00 00 00 00, terminal-scalar, 00 00 00 00 01 01 03, selector, 01, ordinal, 00 00 ff 00 00`. Each `pattern-atom8` is an eight-byte pattern atom. The terminal scalar is either the exact-one byte `01`, the value 1, or one four-byte pattern atom. The lane retains its wide-row layout, row schema index, count, five values per row in row-major order, ordered encodings (`binary64` for a leading atom, `binary32` for a four-byte terminal atom, and `exact_one` for the terminal byte `01`) and exact bytes and offsets, selectors, exact selector tokens and offsets, and source offset. A leading value that is not an eight-byte pattern atom, an unsupported terminal scalar, changed row schema index, mismatched terminal schema index, malformed count, null selector, incorrect ordinal, incomplete row or terminator, or multiple complete transform lanes rejects the lane atomically. The framing does not assign semantic roles to the five values or selector.

`Multi Instance Output` payloads contain at most one counted output lane `3a 00 00 01 00 00 00 00 25 01, count, row[count-1], 00 3b, reference[instance-count-1], 01, instance-count`, where `count >= 2` and `instance-count >= 2`. Each row is `26 27 01 02 65 01 02, selector, 28, ordinal, row-index`. Selectors are non-null compact indices. Row indices are exactly `2..count` in serialized order. For every distinct selector, its rows carry the complete ordered ordinal interval `2..instance-count`; the maximum row ordinal defines `instance-count`. Trailing references are non-null canonical object indices. The lane retains both counts, row order, row indices, decoded selectors and references, exact selector and reference tokens, and token offsets. A count mismatch, incorrect row index, incomplete selector group, null or noncanonical token, incorrect suffix, or multiple complete lanes rejects the lane atomically.

The schema bytes in the counted output lane address class declarations in its owning OM section at ordinal `index - 1`: `3a` selects `UGS::ModlFeature::MultipleOutputInstanceParms`, `25` selects `UGS::TRACK_label_table`, `26` selects `UGS::TRACK_topol_target_entity`, `27` selects `UGS::TRACK_origination`, `65` selects `UGS::TRACK_tag_source_entities`, `28` selects `UGS::TRACK_int_source_entity`, and `3b` selects `UGS::ModlUtils::PatternMasterObjectToInstanceObjectsMap`. The compact selector is a source-topology tag. The serialized row index is a target-label index in the tracking table. The table count equals the explicit row count plus one; the reserved table slot is not an implicit seed row.

The instance count includes the master instance numbered one. Tracking rows enumerate instances from two. The trailing references are ordered handles in the master-to-instance object map. A handle carries no separate ordinal byte. The tracking table does not identify a tag with a Parasolid FACE identity, equate a target-label index with a FACE index, or assign an instance ordinal or a body-image identity to a map handle.

`IDENTICAL INSTANCE OUTPUT` payloads contain at most one counted selector lane `leading-schema-index, count-schema-index, 01, count, row[count-1], 00, count+1, e0 7f ff ff ff 00 00`, where `2 <= count < 255`. The three row schema indices are `count-schema-index+1..count-schema-index+3`. Each row is `count-schema-index+1, count-schema-index+2, 01 02, count-schema-index+3, selector, 00, ordinal`. Selectors are non-null compact indices and row ordinals are exactly `2..count`. The lane retains the leading, count, and row schema indices, declared count, ordered decoded selectors, exact selector tokens and offsets, and source offset. A schema-index overflow, count overflow, null or truncated selector, incorrect ordinal, malformed sentinel, or multiple complete lanes rejects the lane atomically. `IDENTICAL INSTANCE OUTPUT` and `Instance Feature` are pattern-history families; their retained lanes do not by themselves assign seed or transform roles.

The `POINT` operation payload begins with one construction header. Its exact framing is `72 00 00 01 00 00 00, reference, 00 ff ff ff ff ff ff ff ff ff 00 00 00 00 00 00 00 00 00 00 00 00 0d 01 02 01 00 00 00 89 02 01 01 01 00 a5 57 95 01 00 00 ff, mode, c0 1f ff fd 01 00 00 01 01 01 03 02 01 01 01 00 00 00 00 00`, where `mode` is `02` or `03`. The reference uses the canonical object-index encoding and unique-store resolution rule and retains its exact token and offset. A wrong operation family, malformed fixed byte, unsupported mode, null or noncanonical reference, or incomplete suffix rejects the header atomically without rejecting the bounded operation record. Bytes following the header belong to separate point-construction fields. The operation label identifies a datum-point family.

The header reference selects a six-scalar lane ending in its addressed offset-store block. The lane begins with the final three bytes of the immediately preceding block, continues through the first 45 bytes of the target block, and contains six consecutive shifted binary64 scalars. The target-block suffix at offsets `45..64` is `00 25 25 41 00 04 01 07 01 c0 45 10 00 80 86 02 00 01 00`. Both block identities, all six finite values, their exact eight-byte encodings, and their exact source offsets are retained. A missing predecessor, malformed suffix, truncated lane, non-finite scalar, or non-unique target store rejects the lane atomically.

The reference identifies the block in which the lane ends. Bytes after the fixed suffix lie outside that six-scalar lane. A column can carry the end of one lane and the beginning of the next lane in separate byte ranges.

The `DRAFT` operation payload begins `67 00 00 01 00 2f a4 7a e1 47 ae 14 7b 03`, eight `ff` bytes, and a counted compact-index lane. The lane is `01, declared_count:u8, compact_index[declared_count-1]`, where `declared_count >= 2`; every index is non-null and the following bytes are `01 02`. The count, ordered values, exact compact-index tokens, and exact token offsets are retained. When exactly one offset store contains every leading index and all four references in the construction graph, the leading indices resolve atomically to blocks in that store. No common store, multiple common stores, or an out-of-range leading index leaves the complete block lane unresolved without rejecting the numeric lane. A malformed count, null or truncated index, or missing terminator rejects the numeric lane atomically.

The bytewise concatenation of the resolved leading blocks in lane order is the logical draft construction payload. Physical block boundaries do not delimit its fields. The payload retains its exact length and hash, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets.

A complete draft construction identity frame is either `41, compact_index, f0, compact_index, branch, 01, identity, 3f`, where the first index is non-null and `branch` is `02` or `03`, or `41 f0, compact_index, ff 02 01, identity, 3f`. The identity is one or more lowercase hexadecimal digits. Frames are decoded across physical block boundaries and retain their typed prefix form and index values, exact prefix bytes, identity, payload-relative offsets, and absolute source offsets. An incomplete prefix, null first index, unsupported branch, empty or non-lowercase-hexadecimal identity, or missing terminator does not form a frame.

The same payload contains exactly one four-reference construction graph. The graph is `01 02, reference[0], 01 02, reference[1], 68 2f 70 62 4d d2 f1 a9 fc 03 50 44 00 00 01 46 8a 2a 01 a3 60 10 01 01 01 04 02 01 02 01 00 00 00 00 01, reference[2], ff 00 00 00, reference[3], ff`. References use the canonical object-index encoding and unique-store resolution rule and retain their exact tokens and offsets. Missing fixed bytes, a null or noncanonical reference, an incomplete graph, or multiple complete graphs reject the field atomically without rejecting the bounded operation record. The operation label identifies the draft family, while its construction operands and angle remain unresolved in neutral projection.

When the counted leading lane and all four graph references select one offset store, bytewise concatenation of the four referenced blocks in graph order is the logical draft construction graph payload. Physical block boundaries do not delimit its fields. The graph payload retains its exact length and hash, ordered construction references and block identities, payload-relative block starts, exact block lengths, and absolute source offsets. An incomplete, out-of-order, or cross-store graph remains unreconstructed.

The draft construction graph payload contains zero or more shifted-IEEE binary64 lanes. A lane is `25 25 41 00 04 01 07 01 c0 45 10 00 80 86 02 00 01 00, atom+, 00`; each atom is eight bytes with first byte `30` or `b0`. Add `10` hex to the first byte and interpret the complete atom as an IEEE binary64 value in big-endian order. The first byte carries the sign and exponent. The lane retains ordered finite values, exact eight-byte atoms, payload-relative offsets, and absolute source offsets across physical block boundaries. An empty lane, unsupported marker, truncated atom, or missing zero terminator rejects that lane atomically.

The same graph payload contains zero or more shifted-IEEE binary32 lanes. A lane begins with either `90 18 45 01 04 01 04 01 c0 45 04 04 80 86 02 00 03 00` or `90 18 45 01 04 01 03 01 c0 45 04 00 80 86 02 00 03 00`, followed by one or more shifted-binary32 scalar atoms and a zero terminator. The lane retains its exact `04` or `03` branch and discriminator, ordered finite values and raw encodings, payload-relative offsets, and absolute source offsets. An empty lane, unsupported or nonfinite scalar encoding, truncated scalar, or missing zero terminator rejects that lane atomically.

Canonical `66 32 03, declared_length, printable_text, 00` string frames are decoded over the complete draft construction graph payload. Each string retains its exact value, payload order and offset, graph-payload ownership, and absolute source offset. Physical block boundaries do not delimit the string scan.

The payload ends with one terminal lane: `extended_compact_index[0], extended_compact_index[1], 01 03 02 01 02 01 01 01 00 00 00, tail[3], 00`. Each index uses the two-byte `80..fe, low:u8` form. The ordered indices, exact two-byte tokens, their exact offsets, and the three uninterpreted tail bytes are retained. A direct, null, or truncated index, malformed fixed byte, missing terminal zero, trailing byte, or multiple complete end-anchored parses rejects the lane atomically.

The `CPROJ` operation projects a source curve section onto a target face or plane with a projection-direction method and projection options. The `CPROJ_CMB` operation combines two curve sections with two projection-direction option objects, curve-fit controls, and curve options. The combined construction does not define a target-face selection. Its two-section, two-direction relation is distinct from a source path projected onto target faces. Storage-reference order does not assign these semantic input roles.

The first payload byte of a `CPROJ` or `CPROJ_CMB` operation is a one-based class-declaration index in its owning OM section. The class ordinal is that byte minus one. A `CPROJ` payload selects `UGS::CPROJ_hidden_normal_parms` or `UGS::CPROJ_vector_feature_parms`; a `CPROJ_CMB` payload selects `UGS::CPROJ_CMB_feature_parms`. In a hidden-normal counted lane, the pair-element leader is one greater than the payload leader and selects `UGS::CPROJ_lookup_table` in the same section.

A `CPROJ` construction-reference lane begins with `leader:u8, 00 00 01 00 00 00, raw_scalar[8], 00 00 00, 01 02, header_index, ff 01, count`. The header index uses the non-null compact-index encoding. A direct count byte gives one more than the number of pair elements; a two-byte count gives the number of pair elements. The lane contains at least one pair element. Each element is `leader+1, 00 00 01 00 00 00 00 00 00 00 00 ff 00 00 01 01 ff ff 01 01 01 00 00, 01 02, reference, reference, header_index`. Every repeated header token must be byte-identical to the initial token. The lane ends with `00 02 01, reference`, then either `ff 01 02 02 7d` or `ff 01 01 01 50`. A lane with `p` pair elements retains all `2p+1` references in serialized order. Each reference uses the canonical `f0 + u8` or `f1 + u16 BE` object-index form, retains its exact token and offset, and resolves only when exactly one offset-only store contains the addressed block. A missing or malformed fixed field, null or truncated index, count mismatch, repeated-token mismatch, noncanonical reference, or multiple complete lanes rejects the lane atomically without rejecting the bounded operation record. The header index and pair positions have no assigned curve, surface, or direction role.

A `CPROJ_CMB` payload contains at most one construction-reference graph framed as one of two complete layouts. The eight-fragment layout starts with `3c 32 01 02 32 01 04 36 01 33, anchor[0], 33, anchor[1], 00, reference, 00 00 00 00 00 00, reference`, followed by two branch lanes and one tail. Branch lane `i` is `16 01 02, anchor[i], 01 02 00 00 00 00 00 ff 01 02, reference, 00 81 5c`; its repeated anchor must equal the corresponding initial anchor. The tail is `ff 01 ff 01, reference, reference, 04 02`. All ten reference occurrences, including both repeated anchors, retain serialized order.

The branch-network layout starts with `01 01 1d 01 11`, then sixteen triples `1f 20 01 02 20 01 04 21 01 22, reference, 22, reference, 00, reference`. Six zero bytes and one reference follow. The first branch is `1e 01 0d, reference[12], 00 00 00 00 00 ff 01 02, reference, 00 09`. The second branch is `1e 01 04, reference[3], 00 00 00 00 00 ff 01 02, reference, 00 1d`. The tail is `ff 01 ff 01, reference, reference, 04 02`. All 68 reference occurrences retain serialized order. References in both layouts use the same canonical encoding and unique-store resolution rule as `CPROJ`. A mismatched repeated anchor, missing fixed byte, null or noncanonical reference, or multiple complete graphs rejects the graph atomically without rejecting the bounded operation record.

When every reference resolves in one offset store, bytewise concatenation of all `CPROJ` lane blocks in reference order is the logical projected-curve construction payload. For `CPROJ_CMB`, each distinct block is appended once in first-reference order; repeated references retain graph edges without repeating storage fragments. Physical block boundaries do not delimit payload fields. The payload retains its exact length and hash, operation family, all ordered construction references, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets. An incomplete, out-of-order, unresolved, or cross-store field remains unreconstructed.

Canonical `66 32 03, declared_length, printable_text, 00` string frames are decoded over the complete projected-curve construction payload. Each string retains its exact value, payload order and offset, construction-payload ownership, and absolute source offset. Physical block boundaries do not delimit the string scan.

The `TRIMMED_SH` operation label identifies a surface-trim construction. Its
selected input faces, trim path, and retained region remain unresolved. Output
face ownership does not identify the pre-operation face selection.

The `EXTEND_SHEET` operation label identifies a surface-extension construction.
Its selected input faces, distance, and continuation law remain unresolved.
Output face ownership does not identify the pre-operation face selection.

The `ENLARGE` operation label identifies a surface-enlarge construction.
Its bounded construction prefix is `parameter-class-index, 00 00 01 00,
reference[0], reference[1], middle-index, zero[6], ff 00 05 02 a0 4c 4a
01 05, scalar[4], 01 03 08 02, reference[2..6], ff[9], zero[4]`.
The nonzero parameter class index is one-based in the owning OM section
and selects `UGS::MODIFYSRF_isotrim_parms`. Each of the six references uses
the required `f0` or `f1` payload-index grammar. The separate middle index
uses the direct, compact, or word feature-index grammar. Each scalar is
one zero byte or one finite shifted-binary64 atom. The ordered indices,
exact scalar encodings, and complete prefix span are retained in
`feature_enlarge_construction_envelopes`. References without decoded
storage targets retain their indices; they do not acquire face identities.
The body-write frame following the prefix is a separate result relation.
Selected input faces, extension law, directional extents, and copy or
associativity controls remain unresolved. Output face ownership does not
identify the pre-operation face selection.

The `EXTRACT_FACE` operation label identifies a face-extraction construction.
Its bounded construction prefix is `parameter-class-index, 00 00 01 00,
(01, word:u32 BE)[4], zero[6], lane[0], lane[1], ff, terminal-index,
zero[5], 03, text-length:u8, navigator-text, 00`.
The nonzero parameter class index is one-based in the owning OM section
and selects `UGS::ModlFeature::ExtractFaceParms`. The fixed prefix through
`zero[6]` occupies 31 bytes: the class index is at offset 0, the four-byte
marker at offset 1, the four tagged words at offsets 5 through 24, and the
six zero bytes at offset 25. Each lane is `01, count:u8, triple[count - 1]`
with a nonzero count. Each triple is `key:u8, left-index, right-index`.
The two endpoints and the terminal index use required direct, compact, or
word feature-index tokens. Zero is an index value, not a null token.
The lanes preserve order, duplicate keys, duplicate relations, and exact
index encodings. An empty lane has count 1; count 0 is invalid. A lane
contains at most 254 triples. The terminal index follows the `ff` separator.
The text length is its UTF-8 byte count plus two, with a maximum of 255.
The terminator is outside that declared length. Four tagged words, two
ordered lanes, terminal index, navigator text, and complete prefix span
are retained in `feature_extract_face_construction_envelopes`.
The lanes name construction revision relations; neither lane is a literal
result-face or result-edge list. The following body-write relation is separate.
When its body-write relation resolves, the result body is a sheet body. The
selected source faces and associativity, copy, and sew controls remain
unresolved. Result body ownership does not identify the source face selection.

The `COPY_FACE` operation label identifies a body-affecting face-copy
construction owned by `UGS::ModlDirect::CopyFaceParms`. Its complete core
starts with the owner selector and `00 00 01 00`, followed by a feature-index
token. An ordered label map has prefix `01, count:u8`, with count at least 2.
Each of its `count - 1` entries contains the `UGS::LABEL_tag_labels` selector,
`01 02`, a local ordinal starting at 2, and a feature-index token. The map ends
with `ff ff`. The next components select `UGS::ModlDirect::FaceRecognition`,
`UGS::ModlUtils::OrientXpress`, and `UGS::ModlDirect::Constrain::ManagerOptions`
in the same owning registry. Their payload-index tokens address column-store
fragments. Such fragments can split logical rows and scalar encodings; they
are not standalone selected-face objects.

The result body-write frame precedes a `UGS::CM_RECIPE_tags` component. That
component starts with `00`, then two atoms, then `01, count` and `count - 1`
feature-index tokens. An atom is one-byte zero or ordinary signed shifted
binary64. Clearing its sign bit changes the value. The recipe count equals the
label-map count. The inherited suffix includes two byte-identical three-byte
tuples, a nine-byte state lane, two byte-identical local-ordinal feature-index
tokens, a terminal feature-index token, and `00`. The complete core has no
trailing bytes. Header inputs, recipe values, result topology tags, and equal
expression values alone assign no authored source-face, motion, target-body,
paste, or reverse-direction control.

The `LINKED_FACE` operation label identifies a WAVE face link owned by
`UGS::ModlFeature::ExtractFaceParms`. A link creates a sheet body in its
destination part. Its named cache describes an external source body and face,
destination part, assembly context, and position-dependence. A destination part
is not a target body to modify.

The payload starts with the owner selector, `00 00 01 00`, four tagged words
`01 00 00 00 00`, six zero bytes, and `01 02`. A `UGS::CM_track_map` component
contains `selector ff`, a feature-index token, `01, count:u8`, and `count - 1`
entries `selector ff, feature-index`, followed by `ff`. Count is at least 2.
The following `UGS::ModlUtils::CachedWaveLinkData` component contains three
`01 03` text lanes with respectively two, two, and four strings, then
`00 01 03`. A string is `03, length:u8, UTF-8[length - 2], 00`, with length at
least 2 and no embedded NUL. An empty string is `03 02 00`.

Three `UGS::ModlUtils::CachedAttributes` tables follow in source-body,
source-face, and WAVE-context order. Each table has `selector 01 0a`, nine key
strings, `01 0a`, and nine value strings in the same order. The first two key
lists are `Name`, `Type`, `Parent_Part`, `Last_Modified_By`, `Modified_Date`,
`Handle`, `PIO_Handle`, `Defining_Feature`, and `WV_Part_Spec`. The third list is
`Rules`, `Parent_Part`, `Description`, `Interpart_Link_Type`, `Assembly_Context`,
`Context_Time_Stamp`, `Arrangement`, `Cached_Referenced_Entities`, and
`Cached_Referenced_Time_Stamps`. An empty string terminates the cache. The
following bounded payload tail remains unassigned. The complete retained
payload, including that tail, must match its payload length and digest.

`Type = Body` and `Type = Face` identify the first two tables. The face table's
`Handle` is distinct from `PIO_Handle`; an empty latter value supplies no handle.
For a face handle of the form `RM<part>.prt R<eight decimal digits>00000000`,
the decimal sequence resolves in the named source part through one
`UGS/ObjectState` attribute instance and one owning type-14 face reference.
This rule does not apply to hexadecimal source-body handles. A source face in
another part is not a local result-face identity. `Interpart_Link_Type =
Position Dependent` names position-dependence; invariant `Rules` and timestamp
strings do not assign associativity or timestamp-update policy.

The `SYMBOLIC_THREAD` operation label identifies a non-geometric cosmetic-thread
annotation. Complete type-`03` profile, designation, and mode text frames remain
in the native feature arena. Its construction witness requires the owning
one-based parameter-class selector to name `UGS::SYMB_THD_PARMS` and exactly one
complete `Cut` or `CUT` text frame.

Immediately before that mode frame, the witness contains two byte-identical
three-coordinate tuples followed by the fixed two-byte prefix `01 03`, three canonical payload object
indices, and an optional `ff`. A coordinate is a one-byte zero or finite shifted
binary64 atom. Exactly one tuple reading must fit the complete adjoining frame;
competing readings, including zero atoms inside a binary64 encoding, leave the
witness unassigned. The native record retains the class selector, exact atoms,
ordered reference tokens, sentinel presence, and complete witness span. Its
point in millimetres is the coordinate tuple multiplied by 250. The reference
lane has no assigned authored face or axial extent role. No byte of the record
has an assigned start, hand, or length role.

For an admitted witness, the second complete type-`03` text frame supplies the
nominal diameter when it is `M<diameter>_x_<pitch>` (also uppercase `X`), or
`<numerator>/<denominator>-<threads>_UNC` or `_UNF`. Decimal components must be
positive and finite; fraction components and threads are positive integers.
Metric diameter is in millimetres; fractional-inch diameter is multiplied by
25.4. This is the nominal thread diameter, independent of the cylindrical BRep
diameter.
The thread pitch is the metric `<pitch>` in millimetres, or 25.4 divided by
`<threads>`. The first frame is the name of the thread profile, and the pair of
frames is the thread's standard size.

The point selects a cylindrical face group only when exactly one candidate
has its axis within 1e-6 mm of the point, includes the point in its boundary
vertices' axial interval within 1e-6 mm, and has radius no greater than half the
nominal diameter plus 1e-7 mm. Seam faces group only within one shell when their
canonical axis directions agree within 1e-10 and their axis lines, radii, and
vertex intervals agree within those distance tolerances. Ownership must be
unique and reciprocal through shell, region, and body; placed bodies and
incomplete geometry remain unassigned. Zero or multiple candidates leave face
selection unresolved. Boundary vertex intervals do not establish general
curved-trim extrema. The axial thread extent remains unresolved and is never
replaced by the selected face span. The operation has no body output relation.

The `EXTRACT_BODY` operation label identifies a body-extraction construction. Its
source is the operation's unique primary-body field `01 02 10 reference_index
ff`. A source field in the segment-object namespace uses the body-image alias
and selection rules above. A source field in one offset-only store retains the
exact local data-block identity when that store contains exactly one matching
block. A missing, repeated, or ambiguous primary-body field or store relation
leaves the source selection unresolved. This source relation is independent of
the operation's output bodies.

An `EXTRACT_STRING` operation with four null operation-label object-index fields, no body output, no body-reference field, no body operand, no payload-string frame, one operation record, one terminal frame, and no common frame is a non-modeling history node. Its operation label, operation record, terminal frame, and bounded bytes remain retained. It assigns no string value, body relation, or feature output. A record that does not satisfy every condition remains a native operation.

The `SKIN` and `THRU_CURVE` operation labels identify loft-family constructions.

The `SWP104` operation label is shared by revolved, swept, and cable constructions. The owning parameter-class declaration distinguishes these families. Its profile, path, result mode, orientation, transition, transformation, tangent propagation, simplification, twist, and scale remain unresolved until their serialized construction fields are assigned.

A bounded `SWP104` payload begins with one construction branch: `parameter-class-index, 00 00 01 00, shifted-f64[4], optional-zero, profile-class-index, 01, declared-count, member-reference[declared-count - 1], count-witness?, state-lane, ff 01 02, successor-reference, 00`. Both class indices are one-based declaration indices in the owning OM section. The parameter class is `UGS::SWEEP_revolved_parms_mbf`, `UGS::SWEEP_swept_parms`, or `UGS::SWEEP_cable_parms`. The profile class is `UGS::CM_profile`. These class identities do not assign authored profile, path, orientation, twist, or scale values.

The branch has `declared-count >= 2`, and each shifted binary64 value is finite. The optional zero is exactly one byte when present. A count witness is `01, witnessed-count`, where `witnessed-count >= 2`; its state lane contains exactly `witnessed-count + 3` byte-exact state bytes. A branch without a count witness contains exactly five zero state bytes. The witness count is independent of the declared count.

Member and successor references are non-null canonical payload object indices. Their values form one consecutive sequence in serialized order; the successor is one greater than the final member. Each index resolves only when exactly one offset-only store contains its column block. Within that store, the consecutive indices address physically adjacent column fragments. A physical column boundary may split a framed string and does not delimit a logical object or semantic field.

The native branch retains the class indices, both counts, exact scalar encodings, state lane, ordered members, successor, and source offsets. Zero class indices, non-finite scalars, invalid counts, malformed witnesses, invalid unwitnessed state lanes, null or noncanonical references, a nonconsecutive column sequence, or an incomplete successor reject the branch atomically without rejecting the bounded operation record. Bytes after the successor's terminating zero are not part of this branch.

A `THRU_CURVE` payload begins with the exact construction-reference envelope `discriminator, 00 00 01 00, reference[0..2], 01 08, controls[9], reference[3..8], 04, trailing-control, a0, trailing-value[2], 13 01`. The discriminator and trailing control are nonzero. The final control byte is `07`. The other controls and the two-byte trailing value remain byte-exact. All nine references use the canonical object-index encoding, retain their exact tokens and offsets, and resolve only when exactly one offset-only store contains the addressed block. The references retain serialized order. A different operation label, zero discriminator or trailing control, malformed fixed byte, invalid final control byte, null or noncanonical reference, or incomplete suffix rejects the envelope atomically without rejecting the bounded operation record. The bytes after the suffix are not part of this envelope.

The envelope is followed by one counted branch group. Its first byte is a count that includes one implicit owner slot, so it serializes `count - 1` branches and is at least two. A branch is `mode, 01, branch-count, member-reference[branch-count - 1], 01, branch-count, state-lane, ff 01 02, terminal-reference, 00 81, suffix-code`. The mode is nonzero, `branch-count >= 2`, and `suffix-code` is `48` or `58`. A standard state lane contains `branch-count + 3` zero bytes. An extended state lane is permitted only when `branch-count = 5` and is `00 00 00 00, 01 05, controls-a[4], 01 05, controls-b[4], 00 00`; both control arrays remain byte-exact. All member and terminal references use the canonical object-index encoding and the unique-store resolution rule. The group ends with `00 00 00 00 00 00 ff 00 ff 01` or `00 00 00 00 00 00 ff ff 01`. The group retains its declared count, branch order, modes, counts, exact state lanes, ordered references, suffixes, terminator, and source offsets. A zero mode, invalid count, malformed repeated count, invalid state lane, null or noncanonical reference, invalid suffix, missing branch, or missing terminator rejects the group atomically without rejecting the envelope or bounded operation record. Bytes after the terminator are not part of the group.

The complete `THRU_CURVE` construction allocation is positional. The nine
envelope-reference blocks precede the branch member and terminal blocks in
branch order. The branch terminal is a separate block and is not one of the
nine envelope references. The references select storage fragments. A fragment
boundary can split a structured row, scalar-codec header, or scalar atom,
including an atom split between a branch member and its terminal block.
Concatenate the member and terminal bytes in reference order before reading
their records. This allocation order establishes storage ownership and branch
order only; it does not assign a branch to a neutral section, guide, continuity
mode, or result role.

`SKIN` and `Studio Surface` payloads share one exact common construction-reference envelope. Its header is `discriminator, 00 00 01 00, reference[0..2], 01 09, header[8], 01 09, reference[3..10]`; `SKIN` discriminators are `3e` and `3f`, while the `Studio Surface` discriminator is `14`. The same bounded payload contains exactly one trailing lane framed as `03 03 2f a4 7a e1 47 ae 14 7b, reference[11..13], 01 01 ff ff ff ff ff ff ff ff ff 00 00 00 00 01 02`. All references use the canonical object-index encoding and unique-store resolution rule and retain their exact tokens and offsets. An invalid discriminator, malformed header, absent or repeated trailing lane, null or noncanonical reference, or incomplete suffix rejects the common envelope atomically without rejecting the bounded operation record.

A complete surface construction allocation contains the first eleven common-envelope references, every counted branch member and terminal reference, and the final three common-envelope references in serialized source order. `Studio Surface` inserts eight post-branch storage references before the trailing envelope references. These object indices form one positive consecutive run in one unique offset store. Their resolved blocks are byte-adjacent. Bytewise concatenation of the complete run forms the logical surface construction payload. The fourteen common-envelope slots surround the branch allocation; concatenating only those slots omits source content.

The complete payload retains the operation kind, fourteen common-envelope reference identities, ordered branch identities, the eight post-branch reference identities for `Studio Surface`, exact length and hash, ordered block identities, payload-relative block starts, exact block lengths, and absolute source offsets. An absent or incomplete branch group, missing Studio post-branch lane, unresolved reference, repeated or nonconsecutive object index, cross-store graph, or physical storage gap leaves the allocation unreconstructed. Primitive admitted envelopes and branches remain independently retained. The nine-reference `THRU_CURVE` envelope does not use this reconstruction rule.

Physical block boundaries can split a structured row, reference token, or scalar atom. Concatenate the complete allocation before reading its records. Branch member counts are storage counts, not curve counts. The allocation order and storage role do not assign section, guide, continuity, terminal, or control semantics.

A `Studio Surface` post-branch lane begins immediately after the uniquely admitted branch group's eight-byte terminator. Its fixed prefix is `00 00 00 00 00 00 00 00 00 01 04 02 01 01 01 05 01 01 01 01 01 09` (22 bytes), followed by eight non-null canonical object-index references and the fixed suffix `01 05 ff ff ff ff 15 01 10 04 04 02 02 a0 5a 50 08 08 02 02 01 01 01 01 02 02 01 05 2f a4 7a e1 47 ae 14 7b` (36 bytes). The suffix ends exactly at the common envelope's trailing prefix. Each reference retains its slot, exact serialized token, source offset, and unique-store resolution. A malformed neighboring group or envelope, changed fixed byte, null or noncanonical token, missing reference, or intervening byte rejects the post-branch lane atomically.

The logical surface construction payload uses the common object-payload scalar-pair frame `08 02 03 01, branch, c0 45 04 00 80 86 02 00 03, shifted-f64, 00, shifted-f64`, where `branch` is `03 01` or `81 02 01`. Each complete occurrence is retained in payload order. Both values are finite. The typed frame preserves its owning logical payload, exact discriminator including the branch, both exact scalar encodings, payload-relative discriminator and scalar offsets, and their exact absolute source offsets across source-block boundaries. An incomplete or non-finite frame is rejected atomically.

A surface-referenced printable string frame is `66 1b 03, byte-length, UTF-8[byte-length], 00`. The value is nonempty and contains no control characters. An incomplete frame, invalid UTF-8, empty value, control character, or absent terminator rejects the frame atomically.

The payload contains at most one counted branch group beginning `a0 5a, family, header-code, 01, branch-count`. Supported family bytes are `14` and `50`. Each branch is `mode, 01, count, member-reference[count-1], count-witness?, zero-lane, ff 01 02, terminal-reference, 00, suffix[1..5]`, where `mode` is `16` or `40` and `count >= 2`. Member and terminal references retain their exact canonical object-index tokens and offsets. A count witness is `01, count`; its zero lane contains `count + 3` bytes, while an unwitnessed branch contains five zero bytes. The suffix is retained byte-exact and is bounded by the uniquely parsed next branch. The final suffix is followed by `00 00 00 01 03 00 00 00 ff ff 01` for `SKIN` or `00 00 00 00 00 ff ff 01` for `Studio Surface`. The declared branch count must produce exactly one complete parse; ambiguity, a malformed count or witness, a null or noncanonical reference, or a missing family terminator rejects the group atomically.

The `Studio Surface` operation label identifies a freeform-surface construction. Its control geometry and construction controls remain unresolved until the corresponding parameter fields are assigned.

The `TEXT` operation label identifies a text curve. The owning OM registry
declares `UGS::TTG_feature_parms`, derived from `UGS::FEATURE_CURVE_PARMS`. A
payload that contains exactly two ordered strings, the first nonblank, projects
a text curve. The first string is the text and the second string is the font
family. The size and the placement are unread: the curve states no height and
no placement, and the feature is marked `unstated: members`. Any other payload
cardinality is a native operation.

One complete construction-identity group projects hole diameters when its operation set equals the complete typed through-hole template set. Without a construction group, the complete set of distinct typed through-hole operations uses the same rule. Every operation either resolves through its primary-body field to exactly one transferred output body, or every operation lacks that relation and the document contains exactly one connected solid body. Mixed resolved and unresolved ownership or more than one candidate connected solid rejects the projection. Operations are partitioned by equal output-body identity. Each output body is solid and owns exactly one region containing exactly one shell. For each partition, that shell's complete face ownership graph contains exactly one reversed two-loop cylindrical face per operation. Every coedge in both loops resolves to a circular carrier whose radius equals the cylinder radius within the document linear tolerance, whose axis is parallel to the cylinder axis within the angular tolerance, and whose center lies on the cylinder axis within the linear tolerance. All carriers in one loop occupy one axial station within the linear tolerance, and the two loop stations differ by more than that tolerance. Every cylinder radius in the partition is finite, positive, and bitwise equal. Every operation in the partition receives twice that radius. When the unique-connected-solid form satisfies the complete rule, every operation also receives that solid as its output. Distinct output bodies may carry distinct diameters. This is permutation-invariant for operations sharing one output image. Multiple construction groups, unmatched templates or owned cylinders, a non-through template, duplicate operation identity, missing or ambiguous output ownership, a sheet or structurally disconnected output, an incomplete topology ownership graph, an empty, noncircular, off-axis, coincident, or differently bounded cylinder loop, or differing radii within one output partition leave every diameter absent atomically.

A through `CBORE_HOLE` operation projects its counterbore dimensions only when its output body is one unambiguous solid body and that body's complete face graph contains exactly one reversed two-loop cylindrical face for the through bore and exactly one distinct coaxial reversed two-loop cylindrical face with a larger radius. The two cylinder faces have exactly one common axial boundary station. An owned planar face at that station has exactly two circular boundary loops, the smaller and larger radii, and the same boundary edge identities as the corresponding cylinder loops. The smaller radius supplies the hole diameter, the larger radius supplies the counterbore diameter, and the absolute span from the common station to the other large-cylinder station supplies the positive counterbore depth. Every cylindrical candidate in the body must belong to this one pair; a second operation sharing the body has no operation-to-pair relation. A missing or ambiguous output, sheet or disconnected body, extra cylindrical candidate, noncoaxial or multiply shared station, absent shoulder face, mismatched boundary edge, or nonpositive depth leaves the counterbore dimensions and placement unresolved.

A simple blind-hole operation projects its diameter, blind termination, and directed placement only when its typed template is unique for the operation and its output resolves to one solid body containing one region and one shell. That shell's complete face graph contains exactly one reversed two-loop cylindrical face and exactly one planar face with one circular loop. The planar loop is circular, has the cylinder radius and axis, and reuses exactly the cylinder loop's boundary edge identities at one cylinder station. No other planar face may reuse either cylinder boundary loop. The non-cap station is the entry station; the cap station is the termination station. The blind depth is their positive absolute span. The placement position is the point on the cylinder axis at the entry station, and its direction points from entry to cap. Every additional cylindrical candidate, cap candidate, missing or ambiguous output, sheet or disconnected body, noncircular or off-axis loop, mismatched edge identity, nonpositive span, or multiple operation partition leaves the blind projection absent.

A body partition containing exactly one hole operation and exactly one validated through-bore cylinder supplies one unoriented axis placement. The axis is normalized and sign-canonicalized so its first component exceeding the angular tolerance is positive. The origin is the point on the cylinder axis closest to the model origin: for normalized axis `a` and serialized cylinder origin `o`, `p = o - dot(o, a) a`. The origin is invariant under an arbitrary axial shift of `o`, and canonical axis sign is a serialization gauge only. A partition containing multiple operations or multiple bores has no operation-to-axis correspondence and supplies no placement. A missing or non-unitizable axis also leaves placement absent. An inferred axis placement does not populate the authored hole position or directed drilling vector.

A `HOLE PACKAGE` operation related to one simple-hole construction group owns
the group's `SIMPLE HOLE` operations as its internal per-location body
operations. The package projects as one neutral hole feature only when every
internal operation has one simple through-hole template, all internal
operations resolve to the same single output body and diameter, and their end
treatments resolve identically. The package receives that output, diameter,
through-all extent, and common entry and exit treatments. When the output body
contains exactly one validated through-bore cylinder per internal operation,
the canonical unoriented axes of those cylinders define the package placements
in deterministic order. The internal operations do not also project as neutral
history features. An ambiguous package or group relation, incomplete child
template, differing output, diameter, or treatment retains the operations
independently.

The serialized `HOLE PACKAGE` operation label is the owner-role field. Its
unique four-block relation selects the owned simple-hole construction group;
the block equality alone does not select the owner side.

Entry and exit chamfer dimensions project when every typed through-hole operation requests both chamfers and has the same explicit-output or unique-connected-solid body resolution used for bore diameters. Operations are partitioned by output-body identity. In each partition, every owned matched bore cylinder has exactly two reversed coaxial conical faces and no additional owned candidate cone remains. Cones outside those output-body ownership graphs do not participate. Each conical face has two circular boundary carriers: the inner radius equals the partition's common bore radius bitwise and the outer radius is larger. All outer radii in one partition agree within the document linear tolerance and all cone half-angles in that partition agree within the document angular tolerance. Their arithmetic means define that partition's canonical outer radius and included angle. The neutral chamfer diameter is twice the canonical outer radius and its included angle is twice the canonical cone half-angle. Distinct output bodies may carry distinct treatments. Missing or ambiguous output ownership, an incomplete topology ownership graph or boundary, ambiguous bore axis, unequal treatment within one output partition, noncircular boundary, or unmatched owned cone rejects every chamfer dimension atomically.

Before its unique `Hole_` template string, a `SIMPLE HOLE` payload may carry an even nonzero count of marker-`30` shifted-binary64 scalars. The second half must be byte-identical to the first half in order. The payload retains the first half as one ordered scalar lane with finite decoded values and exact eight-byte encodings, and retains the absolute offset of every scalar in both witnesses. An odd or zero count or any unequal aligned encoding rejects the repeated lane atomically. No unit, coordinate frame, or geometric role is assigned to these values.

Each complete scalar-lane witness is followed by two tagged object indices. The
pair is either adjacent to the last scalar or follows one exact eight-byte
wrapper. The first-witness wrapper is `50 10 00 04 50 49 66 2e`; the
repeated-witness wrapper is `50 21 66 62 50 49 66 2e`. `f0,lo` encodes an
ordinal below 256. `f1,hi,lo` encodes a big-endian ordinal of at least 256.
Both reference pairs address blocks by direct ordinal in the offset store that
owns the operation-header input blocks. The four indices resolve atomically:
the operation inputs must select one store and every addressed ordinal must
exist in that store. The first and repeated reference pairs retain their order
and optional wrappers independently.

Two or more `SIMPLE HOLE` operations belong to one construction-identity group when their resolved first-witness block pair and repeated-witness block pair are equal in order. The group retains the shared four-block identity and aligns operation labels, scalar lanes, and block-reference lanes in feature-history order. Each operation contributes exactly one scalar lane and one block-reference lane; a duplicate operation identity or lane rejects the group. A different block in any position prevents the join. The equality assigns no parent, dependency, placement, or scalar role.

A `HOLE PACKAGE` payload contains at most one construction-group lane framed as `00 00 01 00 00, selector:u8, 00, branch:u8, 00 00 00 00, reference[2], branch, 00 00 00 00, reference[2], 00 00 ff`. `selector` and `branch` are nonzero. The repeated branch bytes are equal. References use the canonical `f0`/`f1` object-index form, retain their exact tokens and offsets, and resolve atomically through the unique offset-store rule. A missing fixed byte, zero selector or branch, unequal branch witness, null or noncanonical reference, unresolved reference, or multiple complete lanes rejects the lane atomically without rejecting the bounded operation record.

One package lane relates to one simple-hole construction group when their four resolved block identities are equal in serialized order and that identity selects exactly one package lane and exactly one simple-hole group. The relation is the hierarchy witness: it retains the package operation, package lane, and simple-hole group, and the package owns the group's simple-hole operations as internal per-location body operations. Ambiguous or partial equality produces no relation. The equality does not assign hole parameters, placement, output, suppression, or dependency direction; those values transfer only after the internal operations satisfy the independent complete-template, common-output, common-diameter, common-treatment, and topology rules above.

A `DATUM_CSYS` payload begins `control:u8, 00 00 01 00 00 01 01 00 01 00 00 00 00`, followed by exactly eight canonical `f0`/`f1` object indices and `01 01 00 01 00 00 00 00`. The control byte is retained independently. The eight indices retain their exact tokens and offsets and resolve atomically to blocks in the single offset store selected by the operation-header inputs. Their serialized order is retained. A missing, noncanonical, unresolved, differently stored, or incorrectly terminated reference rejects the complete coordinate-system construction lane.

When a datum-coordinate-system construction block and a slot in any column-row grammar resolve to the same bounded data block, an exact reuse relation retains the construction and operation, construction slot, row grammar and identity, row slot, shared block, and both object-index token offsets. A row belonging to exactly one complete composite table also retains that table identity; an ordinary index row or ambiguously repeated row has no table identity. Every construction slot is matched independently, and repeated row slots remain distinct uses. The relation does not assign an origin, axis, orientation, or other geometric role to either slot.

The logical payload formed by the first two resolved `DATUM_CSYS` blocks uses the common `50 59 66, field_code, 00, shifted_f64` scalar frame. Complete finite fields retain their discriminator, value, exact eight-byte encoding, payload-relative offset, and exact file offset across the two source blocks. Their coordinate or dimensional role is not assigned by the frame. Scalar fields, binary64 pairs, and fixed pairs are optional numeric records. Their absence does not supply a default origin or orientation.

The first two resolved datum-coordinate-system blocks form one logical object payload in serialized lane order. Their bytewise concatenation is authoritative: fields may cross the source-block boundary. The reconstructed payload retains its exact length and hash, both block identities, payload-relative block starts, exact block lengths, and absolute source offsets. The other six construction lanes remain independently bounded records.

The `DATUM_CSYS` operation label establishes a coordinate-system feature family. Its neutral construction remains unresolved until the payload fields establish a complete model-space frame.

An object-payload scalar-pair frame is `08 02 03 01, branch, c0 45 04 00 80 86 02 00 03, shifted-f64, 00, shifted-f64`, where `branch` is `03 01` or `81 02 01`. Each complete occurrence in a reconstructed datum-coordinate-system or sketch payload is retained in payload order. Both values are finite. The typed frame preserves its owning logical payload, exact discriminator including the branch, both exact scalar encodings, payload-relative discriminator and scalar offsets, and their exact absolute source offsets across source-block boundaries. A preceding `6d 00 f0` prefix belongs to the containing record and does not create a second pair.

Each sketch feature links its ordered typed coordinate-pair records by payload ordinal. Source-block boundaries do not delimit sketch entities and cannot assign coordinate ownership; a coordinate frame crossing a block boundary remains one field in the owning logical sketch payload.

A complete coordinate-pair record is retained as one native sketch geometry record linked by its pair identity when the sketch has no stronger typed sketch entity graph. This retention assigns no point, curve, constraint, unit, or model-space frame role. The sketch placement remains unresolved and the record does not enter a profile chain. A separate named-point graph does not merge with coordinate-pair records without an explicit pair-to-entity relation.

Each of datum-coordinate-system construction lanes 5–7 is an independently bounded descriptor block. A typed block contains exactly one maximal run of 30–32 lowercase hexadecimal digits. Bytes before and after the identity remain exact prefix and suffix fields. The descriptor retains its construction lane, resolved block, identity, exact prefix and suffix, block offset, and identity offset. A block with no qualifying run or multiple qualifying runs remains untyped.

Equal typed descriptor identities join datum-plane and datum-coordinate-system constructions. The relation retains both typed descriptors, both operations, the shared identity, and the coordinate-system lane ordinal. Feature dependency follows serialized operation order: the later operation depends on the earlier operation. Identity equality does not impose a fixed plane-to-coordinate-system ownership direction.

Each resolved coordinate-system block is joined to every operation-header input addressing the identical store block. The relation retains the coordinate-system construction, reference ordinal, shared block, input binding, consuming operation, and input slot. Equal numeric indices in different stores do not join. No origin, axis, input, or output role follows from block equality alone.
When the coordinate-system construction precedes the consuming operation in the same ordered feature area, the consuming feature depends on the coordinate-system feature.

A `DATUM_PLANE` payload begins `control:u8, 00 00 01 00 01, declared_count:u8, branch_tag:u8, 01 02`, with `declared_count >= 2`. The control, count, and branch tag are retained independently. A nonzero in-range control or branch selector binds the class at ordinal `selector - 1` in the owning operation's OM section. Class ordinals are local to that section. The following exact token grammar determines the retained reference lanes; a class selector supplies no plane-kind, origin, or normal.

A count-two descriptor/object construction retains a nonzero branch selector. Its header is followed by one non-null compact descriptor index, `01`, one canonical `f0`/`f1` object index, and `00 14 02 00 01 00 00 00 00 ff ff 00`. The descriptor and object indices remain separate ordered fields, and both exact index tokens and offsets are retained. Both indices resolve atomically in the single offset store selected by the operation-header inputs; a missing, ambiguous, or differently stored target leaves both unresolved. The branch does not assign a plane-kind, origin, normal, or dependency role to either index.

A two-object branch with branch tag `29` carries two canonical object indices. With declared count two they are separated by `01 01 18 03 00 01 00 00 00 00 ff` and followed by `01`, nine `ff` bytes, twelve zero bytes, and `0d`. With declared count three they are separated by `01 01 3a 01 02` and followed by `01 17 02 00 01 00 00 00 00 ff ff 00`, nine `ff` bytes, twelve zero bytes, and `0d`. Both indices retain their exact tokens and offsets and resolve atomically under the same operation-selected-store rule. Their serialized order is retained without assigning plane-frame or dependency roles.

Branch tag `28` with declared count three carries one non-null compact descriptor index, `01 29 01 02`, one canonical object index, `01 01 07 02 00 00 00 00 00 00 ff ff 00`, nine `ff` bytes, twelve zero bytes, and `0d`. Its two indices use the same separate ordered lanes, exact descriptor-token retention, and atomic same-store resolution as the count-two descriptor/object form.

Each resolved datum-plane descriptor or object block is joined to every operation-header input addressing the identical store block. The relation retains the construction operation, lane kind, lane ordinal, shared block, consuming operation, and input slot. Equality across different offset stores does not join and the relation alone assigns no plane-frame role. When the datum-plane construction precedes the consuming operation in the same ordered feature area, the consuming feature depends on the datum-plane feature.

The logical datum-plane object payload is the bytewise concatenation of its resolved object blocks in serialized lane order. Block boundaries do not delimit fields. The payload retains its exact length and hash, ordered block identities, each block's payload offset and byte length, and each block's absolute source offset.

A terminal datum-plane object-index lane is `01, declared_count:u8, compact_index[declared_count-1], 00, trailer:u32 BE`, with `declared_count >= 2`. Every compact index is non-null and the trailer ends at the reconstructed payload boundary. A unique complete lane retains its payload offset, count, ordered values, exact serialized index tokens, value offsets, and trailer word. Truncation, null indices, trailing bytes, or multiple complete candidates leave the typed lane absent.

A datum-plane object scalar-pair frame is `6d 00 f0 08 02 03 01 03 01 c0 45 04 00 80 86 02 00 03, shifted-f64, 00, shifted-f64`. Each occurrence in the reconstructed logical payload is independent and ordered by payload offset. Both scalars are finite. The native record retains the frame offset, both scalar offsets, decoded values and exact encodings, and their exact absolute source offsets across source-block boundaries.

A datum-plane descriptor block is exactly 40 bytes: `lowercase_hex_identity, 3f 41, compact_schema_index, ff 02 01, printable_label`, where the identity and label are nonempty and the compact index is non-null. Descriptor references resolve within the operation-selected offset store. The typed descriptor retains its owning plane header, descriptor-lane ordinal, resolved block, identity, exact delimiter-prefixed suffix, schema index, label, and absolute block offset. Malformed framing or a non-40-byte block leaves the descriptor untyped.

The `DATUM_PLANE` operation label establishes a reference-plane feature family. Its neutral construction remains unresolved until the payload fields establish a complete model-space plane frame.

The `DATUM_AXIS` and `EXTRACT_DATUM_AXIS` operation labels identify datum-axis
history operations. Their leading nonzero class selector resolves at ordinal
`selector - 1` in the owning OM section. The construction classes are
`UGS::DAXIS_CONSTR_PARMS` and `UGS::DATUM_axis_extract_parms`, respectively.
A class identity does not assign a source-geometry role.

Datum-axis input indices retain the addressing rules of their owning offset
store. A column block is a physical storage partition; its boundary can split
a serialized value or registry name. An input that addresses that block does
not identify a complete source object. Repeated state ordinals identify
lifecycle rows in their own OM section. Neither a state ordinal nor a selector
shared with datum-plane or string-extraction records identifies a unique
geometric axis.

The model-space origin and direction remain unresolved until a serialized
relation assigns the source and reference roles of a complete axis line.
A cylinder or cone axis alone supplies no datum-axis ownership relation.

The `BRIDGE_CURVE` operation label identifies a bridge-curve history operation.
Its leading nonzero selector resolves in the owning one-based OM registry to
`UGS::BRIDGECRV_tang_ends_parms`, derived through
`UGS::BRIDGECRV_shape_parms` and `UGS::BRIDGECRV_feature_parms` from
`UGS::FEATURE_CURVE_PARMS`. A registry field declaration belongs to its class;
it is not a per-operation source reference.

Bridge construction references and terminal common-frame references retain
the addressing rules of their offset store. A referenced column block can
split a serialized row or value and can be shared by distinct operations.
Its block identity alone assigns no endpoint, continuity, or output-curve role.
A bounded history-record extent can also contain global lifecycle rows after
the construction fields; the record extent does not define their ownership.

The source curves, end conditions, and continuity remain unresolved until a
serialized relation assigns the complete construction. Geometrically equal
curves on adjacent sheets and sheet-local topology attributes do not establish
a bridge-feature identity or an authored source-curve relation.

The `THRU_CURVE_MESH` operation label identifies a through-curve mesh surface
construction owned by `UGS::FF_CURVE_MESH_PARMS`. Its complete core starts with
the owner selector, `00 00 01 00`, and three payload-index tokens. The following
`UGS::MODL_refit_data` component contains two ordered profile groups. Each
group starts with `01, count:u8`, with count at least 2, and contains
`count - 1` `UGS::CM_profile` members. Each member carries two payload-index
tokens; its second token follows `00 00 00 00 00 ff 01 02`. Group 0 has an
additional `01 02` after the first token and ends each member with `00 89 5c`;
group 1 ends each member with `00 1d`. The refit selector repeats after both
groups. Two ordinary shifted binary64 atoms must have identical encodings.
Three further payload-index tokens precede the result body-write frame. The
inherited suffix contains duplicated three-byte tuples and local ordinals,
the nine-byte state lane, terminal index, and final `00`; the complete core
has no trailing bytes. Class selectors resolve in the owning registry.

Profile and header indices address physical column fragments; a fragment
boundary can split a 32-character token. They do not identify authored source
curves, and the ordered groups do not name primary and cross directions.
Result-boundary geometry does not assign authored continuity controls or a
requested Solid/Sheet preference.

A mesh body-write identity can resolve through the named Parasolid `body_id`
attribute. This relation requires one definition of that name in a stream,
one instance of that definition, one trailing reference, and one referenced
type-82 record containing exactly one equal unsigned integer. Its declared
field code 0 stays an ignored extension; the actual type-82 record establishes
the stored integer family. Duplicate matches across streams are unresolved.
The instance's first leading reference identifies the owning body XMT in that
stream. A result body requires that exact decoded body identity. A partition
stream without decoded body topology supplies no neutral output; an unrelated
plain stream cannot substitute for it. Authored curve networks, mesh directions,
continuity, and result preference remain unresolved.

The `THREADS` and `DETAILED_THREAD` complete cores select `UGS::THD_PARMS`
in the owning class registry. After the selector and `00 00 01 00 00 01 03`,
two compact feature tokens precede five payload-index columns. Their lengths
are 1, 1, 3, 6 and 6; columns 1–4 start with `01 02`, `01 03`, `01 07` and
`01 07`. Four inline text fields precede a payload-index token and the inline
text `Cut`. An inline string is `03, count:u8, printable_ascii[count-2], 00`,
with count at least 2; bare `00` is an empty field. Three nullable payload
references follow `ff`; a null reference is `ff`. Another `ff`, ten state
bytes, nine `ff` bytes and four zero bytes precede the body-write frame.
The result association is `00 00 00 0b 00, payload_index, 02 02,
relation_object, 01 00 00 00 00 00`. Its next byte is either `00` or the
start of `01 02, body_identity:u8, relation_object, 97 75`.

The inherited thread suffix starts with `0d 01 02 01 00 00 00`, a feature
token and `01 01 01 01 02`. One three-byte state tuple repeats exactly.
`01 00 00 ff 00 ff, state:u8, c0 1f ff ff 01 00 00` precedes two feature
tokens and `01 03 02 01`. The family byte is 2 for `THREADS` and 1 for
`DETAILED_THREAD`. The next lane is either `03 00 00 01 00 00 00` or
`03 00 01 00 00 00`. Two identically encoded local feature ordinals and
one terminal feature token precede the final `00`. A complete retained core
ends at that byte. The body-write endpoint selects `UGS::CM_BREF_DATA`.

The `DELETE FACE` complete core selects `UGS::ModlDirect::DeleteFaceParms`.
Its one-based base-class chain is `UGS::FEATURE_PARMS`, `UGS::OM::SubObject`,
then `UGS::OM::MethodicObject`. After `00 00 01 00`, one scalar, `03` and
a payload-index token precede a `UGS::ModlDirect::Constrain::ManagerOptions`
selector and a second scalar. Each scalar is a one-byte zero or an ordinary
finite shifted binary64 atom. The manager suffix is
`03 50 44 00 00 01 46 85 1a 01 8f ff 01 01 02 04 02 01 02 01 00 00 00 00`.
A payload-index token and two zeros precede two lanes, each `01 08` followed
by seven operation relation-index tokens. `01`, a payload-index token,
`ff 01 01 01 00 00 01 00`, nine `ff` bytes and four zeros precede the
body-write frame. Its endpoint selects `UGS::CM_BREF_DATA`. The following
association is `00 00 00 0b 00 f0 01 02 02, relation_object, 01` and six zeros.

The inherited Delete Face suffix starts with `10 01 02 01`. Its branch is
`00 00 00` or `01 02 11 00, feature_index, 01 01 00 00`. A journal feature
token and `02 01 01 01` precede a count of at least 2 and that many three-byte
state tuples. The first and last tuples match. The suffix then contains
`01 00 00 ff 1e c0 1f ff ff 01 00 00`, two feature tokens and
`01 03 01 01 01 01 00 01 00 00 00`. Two identically encoded local ordinals,
a terminal feature token and `00` finish the complete core.

A `BREP` body-write identity also resolves through a named Parasolid `body_id`
attribute whose declared field is one integer, code 1, and whose type is 9000.
This representation stores the nonzero body-write identity minus one. It
requires one same-stream definition of the name, one uniquely identified
instance, exactly one trailing reference and one uniquely identified type-82
record with exactly one matching scalar integer. The instance's first leading
reference selects the owning body XMT. Duplicate matches across streams remain
unresolved. This declared-integer representation is distinct from the mesh
ignored-field exact-identity representation. Only the exact decoded body in
the selected stream supplies an output. A BREP feature with resolved outputs
projects `Stored`; a referenced body without decoded topology supplies
no output. Conflicting body-image, identity, GROUP/partition or attribute
witnesses reject their shared result selection.

A body-writing `CONE` operation identifies a body-affecting conical primitive.
Its dimensions and placement remain unresolved until the serialized
construction roles establish a complete primitive. A complete create core
assigns the Boolean result mode as specified below. A record without the
body-write frame remains native because the label alone does not assign a
body result.

A body-writing `SPHERE` operation identifies a body-affecting spherical
primitive. Its authored construction type, center, and diameter-expression
binding remain unresolved until serialized construction roles establish a
complete primitive. A complete subtract core assigns the Boolean result mode
as specified below. A record without the body-write frame remains native
because the label alone does not assign a body result.

An operation labeled `THREADS` or `DETAILED_THREAD` with a body-write frame
identifies a body-affecting thread construction. Its selected faces, thread
standard, pitch, handedness, axial extent, and physical or cosmetic result mode
remain unresolved until the serialized construction roles establish a complete
thread operation. A record without the body-write frame remains native because
the label alone does not assign a body result.

A `BLEND` operation with a body-write frame identifies a body-affecting
edge-blend construction. A complete owned circular blend-carrier projection
may supply a neutral fillet family and constant radius. Otherwise its edge
selection, radius law, tangency, created-face relation, and Boolean result mode
remain unresolved until the serialized construction roles establish a complete
fillet operation. A record without the body-write frame remains native because
the label alone does not assign a body result.

A `FACE_BLEND` operation with a body-write frame identifies a body-affecting
face-blend construction. A complete owned circular blend-carrier projection
may supply a neutral face-blend family and constant radius. Otherwise its two
face selections, radius law, created-face relation, and Boolean result mode
remain unresolved until the serialized construction roles establish a complete
face-blend operation. A record without the body-write frame remains native
because the label alone does not assign a body result.

A `DELETE FACE` operation with a body-write frame identifies a body-affecting
face-deletion construction. Its selected faces and healing policy remain
unresolved until the serialized construction roles establish a complete
delete-face operation. A record without the body-write frame remains native
because the label alone does not assign a body result.

The `FILL_HOLE` operation label identifies a body-affecting hole-fill
construction. Its leading nonzero class selector resolves in the owning
one-based OM registry to `UGS::ModlSurface::FillHoleParms`, derived from
`UGS::FEATURE_PARMS`, `UGS::OM::SubObject`, and `UGS::OM::MethodicObject`.
A complete body-write frame retains the body-affecting result relation. A
resolved body can also be written by another history operation; the body
identity alone does not identify a filled face or a source loop.

The operation-header and counted payload references address their own offset
store. Each counted member retains two byte-identical selector tokens and its
ordered row ordinal. Referenced column boundaries can split scalar encodings,
row atoms, and text identifiers. These storage addresses do not assign
source-hole, fill, continuity, or healing roles.

A three-scalar post-write continuation uses an independent encoding for each
finite component: a one-byte zero, shifted IEEE binary32, or shifted IEEE
binary64. The continuation is shared with other body-writing families. Its
position and scalar values alone do not establish a model-space point.

The source-hole, fill, continuity, and healing roles remain unresolved until a
serialized relation establishes the complete construction.

The `MOVE_FACE` operation label identifies a body-affecting direct face-motion
construction. A complete core begins with three class-selected components:
`UGS::ModlDirectDB::AdmMoveFaceParms`, `UGS::ModlDirect::FaceRecognition`, and
`UGS::ModlUtils::OrientXpress`, in that order. Each selector is a nonzero
one-based ordinal in the owning section's registry. The first component has one
feature reference, and the other two have two canonical `f0`/`f1` references
each. The first frame is `class, 00 00 01 00, reference, 00 ff ff`; the second
is `class, reference, 00, reference`. The third begins `class, 01 01, control`.
Control `06` precedes `ff, reference, ff, 00 00 00, reference`; control `05`
precedes `reference, ff ff, 00 00 00, reference`. Both forms end with one zero,
nine `ff` bytes, and four zero bytes. The control changes framing only; it
does not assign a motion mode. The references address their selected offset
store and do not identify typed faces, vectors, axes, or transforms.

The result list is `01, count`, followed by `count - 1` ordered entries
`body_identity:u8, group_node:relation_object, 97 75`, then the repeated
`01, count`. The count is at least two. Each corresponding image entry is
`endpoint_class_index:u8, body_image:relation_object, ff,
00 00 00 0b 00 f0 01 02 02, association:feature_reference, 01`.
Each endpoint class resolves to `UGS::CM_BREF_DATA` in the owning registry.
The body/GROUP and image entries pair in serialized order. An association
reference is retained without assigning an input or result-object role.
Each pair is one body write. For a list with multiple entries, its retained
source span starts at that entry's body-identity byte and ends after its image
terminator; its GROUP and image tokens retain their distinct absolute offsets.
Duplicated entries remain distinct native occurrences.

Six zero bytes follow the list. The inherited frame is
`0d 01 02 01 00 00 00, journal:feature_reference, 01 01 01 01 02,
triplet[3], triplet[3], 01 00 00 ff 00 ff, control:u8,
c0 1f ff ff 01 00 00, reference[2], 01 03 02, state[9]`.
The two triplets are byte-identical. The terminal frame is one feature
reference repeated byte-for-byte, then one terminal feature reference. A zero
can terminate the core. If a nonzero byte follows the terminal frame, it is a
one-based selector for `UGS::CM_object`; that lane is outside the core. A
complete native core retains its exact bytes and ends the operation record.
Incomplete or inconsistent framing does not establish a core boundary or a
complete ordered result list.

The component frames assign no scalar motion slot. Result GROUP membership
identifies result topology and does not establish the authored face selection.
Its selected faces and motion law remain unresolved until a serialized
relation establishes the complete construction.

The native operation record retains a complete core as `core`, with `kind`
equal to `move_face`, `copy_face`, `curve_mesh`, `delete_face`, `threads`,
`detailed_thread`, `cylinder`, `cone`, `sphere`, or `move_object`, and
`bytes` equal to its exact hexadecimal bytes. Wire admission replays the
complete family grammar,
requires the core length to equal the payload length, and checks its SHA-256
against the payload digest. Native model checking admits these records through
the same wire validator. A core ends the operation record; following lanes are
excluded from both record and payload digests.

The `MOVE_OBJECT` operation label identifies a body-affecting object-motion
construction. Its complete core starts with a selector for
`UGS::ModlFeature::MoveObjectParms`, `00 00 01 00`, a selector for
`UGS::Modl::MotionOptions`, one canonical payload reference, `ff 02`, nine
`ff` bytes, and four zero bytes. Selectors are nonzero one-based ordinals in
the owning registry. The motion reference addresses the selected offset store;
a column block is a physical fragment, not a complete typed motion object.
One nested body-write frame follows; its endpoint class selects
`UGS::CM_BREF_DATA`. Then come `00 00 00 0b 00 f0 01 02 02`, one feature
reference, `01`, and six zero bytes. The inherited frame has the same journal,
duplicated triplet, local control, two references, and nine state bytes as
`MOVE_FACE`. The terminal frame repeats one feature reference byte-for-byte,
then contains either a feature reference and zero, or the null byte `ff`
without a zero. A following lane is admitted only after a null terminal and
begins with a selector for `UGS::OM::MethodicObject`; it is outside the core.
The core assigns no selected-object, translation, rotation, move/copy, or
copy-count field.

The `CYLINDER` operation label identifies a body-affecting cylinder primitive.
Its complete core starts with a selector for `UGS::CYLINDER_PARMS`,
`00 00 01 00`, one control byte, six scalar atoms, and nine canonical payload
references. Scalar bytes `00`, `80`, `01`, and `81` represent positive zero,
negative zero, positive one, and negative one. Other atoms use the shifted
binary32 or binary64 grammar above, with the decoded value scaled by `1/4`.
The scalar frame ends with `ff 01 00`, nine `ff` bytes, and four zero bytes.
One nested body-write frame follows and selects `UGS::CM_BREF_DATA` in the
owning registry. The result association is `00 00 00 0b 00 f0 01 02`,
`kind:u8`, one feature reference, and `01`. Kind `01` has six zero separator
bytes. Kind `02` has five zero bytes and a secondary relation
`01 02, body_identity:u8, group_node:relation_object, 97 75`.

The cylinder inherited frame begins `0d 01 02 01 00 00 00`, one journal
feature reference, `01 01 01 01 02`, two byte-identical three-byte triplets,
`01 00 00 ff 00 ff`, one local control byte, and
`c0 1f ff ff 01 00 00 81 73 80 b4 01 03 02 01 02`.
The next three bytes assign Boolean mode: `02 00 00` is create and requires
association kind `01`; `02 00 01` is unite and `03 00 00` is subtract, both
requiring kind `02`. Then come `01 00 00 00`, one feature reference repeated
byte-for-byte, a nullable feature reference, and zero. The complete core
has no trailing bytes. The mode is retained as source property
`cylinder.boolean_mode`. The six scalar slots retain their exact encoding;
they do not bind dimension expressions, an authored origin, or an authored
axis. The native references do not by themselves establish those roles.

The `CONE` create core selects `UGS::CONE_PARMS` and uses the cylinder
scalar encoding for six slots. It starts with the owning selector,
`00 00 01 00`, one control byte, six scalars, thirteen payload references,
`01`, one auxiliary payload reference, two `ff` bytes, thirteen `01`
bytes, nine `ff` bytes, and four zero bytes. The body-write and result
association frames use the cylinder grammar with association kind `01`.
The inherited frame and repeated ordinal use the cylinder create grammar;
the terminal feature reference is non-null. No trailing bytes are part of
the core. Source property `cone.boolean_mode` is `create`. The scalar and
reference lanes do not bind an authored base point or dimension expression.

The `SPHERE` subtract core selects `UGS::SPHERE_PARMS`. It starts with
`00 00 01 00`, one control byte, six cylinder-encoded scalar slots, four
payload references, `ff`, one payload reference, `01`, nine `ff` bytes,
and four zero bytes. A body-write frame follows. Its result association
uses `00 00 00 0b 00 f0 01 02`, kind `02`, one relation-object token,
`01`, five zero bytes, and a secondary body relation ending `97 75`.
The association token admits packed body-reference encodings; it is not
restricted to the feature-reference grammar.

The sphere inherited frame starts `0d 01 02 01`. Branch byte `00` has two
zero bytes. Branch byte `01` has `02 11 00`, one feature reference, and
`01 01 00 00`. Both branches continue with one journal feature reference,
`01 01 01 01`, and a byte count of three-byte states. The count is at least
two; the first and last states are byte-identical. Middle states are
opaque. Then follow `01 00 00 ff 0d c0 1f ff fd 01 00 00`, two feature
references, `01 03 01 01 01`, mode `03 00 01`, three zero bytes, one
byte-identically repeated feature reference, one non-null terminal feature
reference, and zero. The core consumes its complete bounded payload.
Source property `sphere.boolean_mode` is `subtract`.

A result sphere carrier supplies its center and radius; its effective
diameter is twice the radius. A sphere face is trimmed through its loops
and adjacent faces. That trimming does not define an authored angular
extent. Carrier dimensions and orientation do not assign the construction
type or bind a native center or diameter expression.

**Persistent-handle identity.** `e0 + handle:u32 BE` values are persistent handles forming a cross-stream bridge (RMFastLoad ↔ UG_PART OM ↔ EXTREFSTREAM). Equal handle values group their ordered distinct bounded OM records, offset-store control blocks, and indexed EXTREFSTREAM records under one native handle identity. A second family is a four-byte big-endian word whose high nibble is `0xC` and low 28 bits are the reference value. In an externally bounded object record, that second token is a typed reference only when it immediately follows one complete `e0 + handle:u32 BE` token; an unpaired high-nibble-`c` word remains field data. Both tokens remain within the same record and form one `(e0-handle, c-ref)` pair.

Each persistent-handle identity separately counts serialized occurrences in OM/control storage and EXTREFSTREAM storage. The external count includes every normalized handle-set prefix occurrence, its omitted closing duplicate when present, and every exact tail-pair occurrence.

**Same-section record references.** A counted reference run is `01, count:u8, (count - 1) × (90, record_ordinal:u16 BE)`, with `count >= 2`. Every ordinal addresses an entity record in the same external entity-index directory. The containing record depends on the addressed records; the addressed records have the containing record as a dependent. The complete run lies within one bounded record; any out-of-range ordinal invalidates the run atomically. Token order is operand order, and inverse dependent order follows containing-record ordinal.

### 7.2 Partition images and Deltas states

A complex part contains current body images and historical or tool bodies, each with its own partition/deltas pair and stream-local xmt namespace, plus optional plain cached tool bodies. `RMFastLoad` object-ID membership identifies the current body images. Multiple decisively represented images are distinct current bodies. When membership does not distinguish current images from historical or tool bodies, the final body set requires the operand bindings and order encoded by NX OM feature-history records.

`/Root/part/attrs` is a versioned XML attribute table. Each `Attr` element
contains its owner token, UTF-8 title and value, schema type, PDM-ownership flag,
and record version. These part-level values transfer as document attributes;
the native record retains the remaining ownership and schema fields.

The partition image is the state at the current mark. The paired Deltas
stream gives the state at each earlier main-line mark by the replay of §4.2.
A Deltas stream pairs with the partition stream that precedes it in the same
carrier.

A delta contains a unidirectional change between two adjacent pmarks. An
aggregate transmit can contain several such changes. Its physical node order
is not a chronology of BODY snapshots. A BODY's `highest_node_id` bounds
kernel node identifiers; neither its numerical direction nor BODY XMT 3
selects a revision interval.

The WORLD `body` pointer identifies the head of the current BODY chain.
BODY `owner`, `next`, and `previous` are separate pointers; they are not pmark
identifiers. WORLD `current_id` identifies the current pmark, and `highest_id`
is the highest pmark identifier in the partition. A change applies through its
source and target pmarks in the owning partition (§4.2 "Delta assignment"),
not through a source-order reset of an unrelated integer field.

Equal numeric XMT values in separate partition namespaces do not identify one
node. A replayed state is a complete node set: its bodies, topology, geometry,
attributes, and GROUPs read as those of a partition image. Attribute
definitions stay in the partition and resolve from every state.

`RMFastLoad` stores the active object-id set alongside the partition and deltas body records. The membership table contains a little-endian `count:u32` followed by exactly `count` ordered `object_id:u32` words. FACE, EDGE, and VERTEX `node_id` values share this identity space. Membership assigns each represented body image independently; the set may select more than one body. A body image without active membership is retained unless another image has a decisive membership assignment.

An object-id word whose decoded value occurs exactly once in this table has an order-independent value witness scoped by the table identity. Duplicate values retain their serialized members and ordinal identities but have no value witness. The value witness does not replace the ordinal identity used by table-indexed target fields.

An `RMFastLoad` membership assignment is decisive for a body image when the image's complete nonempty FACE, EDGE, and VERTEX node-id set is a subset of the active object-id set. The set is complete only when every retained FACE and every EDGE or VERTEX identity referenced by its retained FIN records supplies one node ID; a missing referenced entity or node ID produces no complete relation. Every body image satisfying that complete-set relation is retained. If no body image has a complete-set relation, membership does not select bodies and all emitted images remain retained. Active object ids outside an emitted body's node-id set do not invalidate a complete relation.

A nonempty complete-set membership result is authoritative for body selection,
including when it retains every emitted body. Terminal feature lineage is
considered only when no body image has a complete-set membership result. When
membership selects fewer than all emitted bodies, geometry from other streams
is omitted and retained as opaque data; when it selects every body, no stream
is omitted by membership.

Across the ordered feature-history sections, the newest record area's last non-`DELETE` body-write frame for one body identity is that body's latest writer and current image. Older record areas retain historical write-state images. A segment-bound image exists before the retained operations when it has no decoded writer. The two body-object indices in a segment tuple are aliases for one body image and are interchangeable in operand fields. Plain cached-body aliases also use the body-identity namespace and bind equal body-write identities; partition-stream aliases do not. Alias equality closes transitively across tuples that share either index; the smallest index canonically identifies the connected alias component. A `DELETE` consumes its direct primary body. A later Boolean consumes each tool image; a later `SEW` or `TRIM BODY` consumes each typed body operand. Consumption applies only when the image's latest writer precedes the consuming operation, and a still later writer supersedes it. Every segment binding receives one terminal or consumed lineage status when the complete ordered history resolves atomically. A lineage mapping is complete only when one status exists for every validated segment binding and those bindings cover every emitted partition image. An empty ordered operation set is complete: each bound image is an initial terminal image. Missing or ambiguous status, or incomplete image coverage, leaves lineage selection unresolved and retains every emitted image. A complete mapping may retain every emitted body; this is a resolved all-terminal result, not an unresolved selection. Terminal selection retains at least one but fewer than all images; an all-terminal mapping is retained without pruning.

A deleted node is a restored node of the delta of the mark whose change
deletes it (§4.2 "Main-line replay"). A type-looking byte run inside a
complete node or map is payload.

A complete `GROUP` record retains its source stream, XMT identity, kernel node
identity, ordered references, byte extent, and inflated-stream offset. A GROUP
in a primary partition omits `linked_reference_status` from its native record.
A Deltas GROUP requires that field and retains its binary source value. A GROUP
in a partition stream owns that partition's node-id namespace. A GROUP in a
paired deltas stream owns the paired partition's node-id namespace. An
unpaired deltas GROUP retains no partition assignment. Equal node identities
in different partition namespaces do not identify one GROUP.

---

## 8. Units and tolerances

- Geometric doubles are meters; multiply by 1000 for mm. Applies to point coordinates, radii, offsets, tolerances, chart chords, TRIMMED_CURVE LINE parameters.
- Do not scale unit axes/directions/normals, `thumb_weight`, angular parameters (radians), UV surface parameters, knot values, or ratios.
- The part's linear tolerance comes from BODY `res_linear` of each body that the document holds after the body selections of §7.2, and its angular tolerance is the Parasolid angular precision ([`parasolid.md`](parasolid.md) §4). The geometry of a Parasolid stream is evaluated at the largest linear precision among the bodies that a SHELL of that stream names and that the stream preselection keeps. The value is read from the BODY node the primary records frame, or from a BODY node past the primary stop offset that reads as a primary record under the field lists declared before that offset. A body that the document holds and for which neither read gives a `res_linear` is charged `body.resolution-unread`, which names the body.
- The native feature recognisers compare evaluated B-rep geometry at the document tolerances, each raised to a floor of `1e-9` mm or `1e-12` rad. The hole recognisers run on a part that holds a simple hole template, and the block recogniser on a BLOCK operation with stored dimensions. Where a recogniser runs and a document tolerance is below its floor, the part is charged `feature.recognition-tolerance-floor`. The native attachment keeps every record.
- `chordal_error` defines the verification tolerance for chart-hosted procedural carriers.
- Exactness certificates for procedural geometry are floor bounds `max(1e-12, 128·eps·scale)` mm; the relations are zero in exact arithmetic (S0==S1 spine identity, envelope-of-spheres normal).

## 9. Additional record semantics

### 9.1 `EXTREFSTREAM`

An `EXTREFSTREAM` record region begins at byte 24 with `0x00`, followed by little-endian `(record_id, record_offset)` pairs terminated by a single `record_id == 0`. Bytes 20..24 are unassigned. Record IDs are nonzero and unique, offsets are strictly increasing, the directory ends no later than the first record, and the last record ends at the trailing string table. Every indexed record transfers with its ID, exact byte boundary and digest. An empty indexed record is exactly `01 00 00 00 00 01`, optionally followed by a closing `01`; the form retains whether that marker is present. A handle-set record at `record_offset` begins `01 00 00 00`, then `n:u16 BE`, `01`, four `u32 LE` ID slots, `01`, `count:u8`, `count - 1` occurrences of `e0 + handle:u32 BE`, and a closing byte equal to `count`. Handles are non-decreasing. The final occurrence may repeat the preceding handle as a closing duplicate; transfer records whether that closing duplicate is present and omits only that final duplicate from the normalized handle list. Earlier repeated handles remain separate serialized occurrences. Within the remaining bounded tail, an adjacent pair `e0 + handle:u32 BE + tagged:u32 BE` is retained when the high nibble of `tagged` is `0xC`; the normalized tagged reference is its low 28 bits. Unpaired tokens and other tail structure remain opaque. Other indexed record layouts remain opaque. The trailing string table is `01 + count:u32 LE + count × (len:u16 LE + nonempty control-free UTF-8)`. The final string ends at the stream boundary. The nominal `16 + payload_size` boundary can fall inside a string record. Each string transfers with its table ordinal and absolute byte offset.

Each of the four ID slots indexes the trailing string table in the same `EXTREFSTREAM`. A complete record-to-string relation retains the record, slot, serialized index and byte offset, and target string identity. If any slot is out of range or its `(stream, ordinal)` target is not unique, none of the record's four relations transfer.

Slot zero names the child `.prt`, slot one is the reference code, slot two is the child directory, and slot three is the load-mode token. A record with exactly one complete ordered four-slot relation and a `.prt` child name binds its handle-set record to the slot-zero child name and slot-two directory. The code-token values remain uninterpreted.

### 9.2 Stream and deltas framing

The `00 ce` stream-root schema declares `index_map`, `node_id_index_map`,
and `schema_embedding_map`. An empty array supplies no relation between a
reference and a deletion target.

BODY and WORLD field roles are defined in §4.2. The partition's current
roots and pmark identity identify its current state; §4.2 "Delta assignment"
binds the Deltas sections to their marks. A BODY's highest node
identifier and physical position do not define a revision counter or
snapshot delimiter.

### 9.3 B-spline payloads

The scanner layouts below apply to primary semantic input. Deltas physical
instances use their effective field plans from §4.2, retain floating bits, and
supply no current geometry or auxiliary replacement input.

A type-45 control-value node is `002d [ff], double_count:u32 BE, xmt, value[double_count]:f64 BE`. The count is nonzero, the XMT is non-null, and every value is finite. A type-125 surface-data header is `007d [ff], xmt, value[8]:f64 BE, marker, marker_lane[12], ref 01, ref 01, ref 01, ref 01`. The XMT is non-null, every value is finite, and `marker` is `01` or `02`. `marker_lane` contains either `marker * 4` bytes `42` followed by `(3 - marker) * 4` bytes `3f`, or, for marker `01`, eight bytes `42` followed by four bytes `3f`.

A type-135 curve-data header is `0087 [ff], xmt, mode, ref 01`, where `mode`
is `01` or `02`. Its XMT is non-null.

A type-126 B-surface descriptor stores U/V periodic logical flags, degrees, pole counts, U/V knot types, distinct-knot counts, rational and U/V closed logical flags, surface form, vertex dimension, and the control-value, multiplicity, and knot references. A deltas layout instead stores the five references as non-null variable-width references, each followed by status `00`.

Type 136 stores degree, pole count, dimension, distinct-knot count, knot type, periodic/closed/rational logical flags, curve form, control-value reference, multiplicity reference, and knot reference.

Type 127 stores `00 7f [ff], count:u32 BE, xmt, value[count]:u16 BE`. Type 128 uses the same envelope and stores `value[count]:f64 BE`; every type-128 value is finite. Counts are nonzero and XMT identities are non-null. Each record ends after its declared value lane. Without the optional envelope, the count starts at offset 2 and the XMT at offset 6 for types 127 and 128. The envelope shifts both positions by one byte. The count is one four-byte integer; a zero high word does not form a separate field.

Degrees and individual knot multiplicities use 16-bit fields. Pole counts, distinct-knot counts, and variable-node element counts use 32-bit fields. The declared count determines the complete value-lane length in units of the element width. The complete lane lies within its owning stream.

The B-spline knot type does not determine whether a control grid is rational or periodic. A complete status-reference descriptor's vertex dimension and rational logical select its control representation. Non-rational dimensions 2 and 3 store UV and XYZ respectively. Rational dimensions 3 and 4 store UVW and XYZW respectively, with a positive final weight. The declared control-array count equals the pole count times the complete vertex dimension; a surface uses the product of its U and V pole counts. A contradictory count, dimension, or rational flag has no neutral control grouping.

The knot-type byte is `SCH_knot_type_t` metadata. The order is the degree plus one.

| Value | Name | Declared knot property |
| ---: | --- | --- |
| 1 | `SCH_unset` | Unknown or not classified. |
| 2 | `SCH_non_uniform` | Non-uniform; not classified as a special knot set. |
| 3 | `SCH_uniform` | Equally spaced distinct knots, each with multiplicity one. |
| 4 | `SCH_quasi_uniform` | Equally spaced distinct knots, end multiplicities equal to the order, and interior multiplicities one. |
| 5 | `SCH_piecewise_bezier` | Interior multiplicities equal to the degree. |
| 6 | `SCH_bezier_ends` | End multiplicities equal to the order; no other property declared. |

These classifications can overlap. Preserve the transmitted value rather than
derive a replacement from the knot vector. The code does not replace the stored
knots, multiplicities, or periodic, closed, and rational logical fields. A periodic
vector can store imaginary knots outside its valid parameter interval. Its outer
stored multiplicities do not supply an additional admission rule from the
knot-type code.

### 9.4 Attributes and expressions

Parasolid type-79 attribute identifiers are `00 4f [ff], name_len:u32 BE, xmt, name[name_len]`. The name is non-empty printable ASCII. Type-79 records are independent nodes and need not be adjacent to the type-80 definition that references them.

A type-80 attribute definition is `00 50 [ff], field_count:u32 BE, xmt, next_definition, identifier, type_id:u32 BE, action[8], field_names, legal_owner[field_owner_count], field_code[field_count]`. `field_owner_count` is the extent of `legal_owners` in the stream's effective type-80 definition: 14 in base schema 13006, or 16 when an embedded schema edit declares it. Base schema 11004 has no `field_names` field. XMT and reference fields use the compact or extended XMT encoding. The definition XMT, identifier reference, and type ID are non-null. `identifier` must resolve uniquely to a type-79 record in the same stream; otherwise the definition remains untyped. `next_definition` and `field_names` may be null reference `1`. Each action code is in `0..=6`, and each legal-owner flag is binary. Each field code is in `0..=10`; zero is an ignored user-field extension, and codes 1 through 10 denote integer, real, character, point, vector, direction, axis, tag, pointer, and Unicode storage respectively. The definition identity is the type-80 XMT, not its type-79 identifier XMT. Definition order and physical adjacency do not participate in the join.

A type-99 field-name list is `00 63 [ff], field_count:u32 BE, xmt, name[field_count]`. The count is nonzero, and the XMT and every name reference are non-null. A type-80 `field_names` reference resolves only when exactly one same-stream type-99 record has that XMT, its count equals the definition's field count, and every ordered name reference resolves uniquely to a same-stream type-84 character or type-98 Unicode value. The resulting names correspond positionally to the definition's field codes.

A type-81 entity/attribute-list record is `00 51 [ff], flags:u32 BE,
xmt, sequence:u32 BE, definition, references`. XMT fields use the
compact or extended XMT encoding. `xmt` is non-null, `sequence` is nonzero, and
`flags` is in `1..=0x20`. The reference count is seven for `flags = 02`, nine
for `flags = 04`, and in general five plus `flags`. The definition reference does not
affect framing.

In a terminated node sequence, type-81 references are consecutive XMT values.
The first byte of a reference is the first byte of its XMT encoding, so an index
cell can start with `01`. Open item PS-41 records the reference form in a stream
without a terminated node sequence.

A topology attribute-list identity resolves only when exactly one type-81 record
in the same stream has that xmt. The head record must have the topology XMT in
its first leading reference. Once the head is valid, every type-81 record in
the same stream whose first leading reference is that topology XMT is owned by
the topology. The third leading reference is retained as a structural reference
but is not required for this ownership relation. Duplicate XMT identities,
missing heads, or a different head owner leave the topology relation unresolved.

In Deltas, terminal-looking bytes belong to their declared field spans; no
shared-byte or following-record shape establishes a transition.

The first five type-81 references form a fixed leading lane. The remaining `flags` references form the trailing payload lane. Only trailing references address attribute value records; their reference ordinals retain the five leading slots, so the first trailing reference has ordinal five. Leading references remain structural and do not produce attribute values even when their values collide with value-record XMT identities.

The type-81 definition reference selects an attribute class when it equals the
XMT of exactly one type-80 attribute definition in the same stream.
Every matched instance retains the definition XMT, type-81 instance, and type-80 definition independently of
topology ownership. A topology-owned matched instance additionally retains its
topology ownership relation. A missing, overflowing, or multiply declared
definition XMT leaves the class unresolved. Definition declaration order,
type-79 identifier identity, and type-81 field values do not participate in class selection.

A type-80 attribute definition named `UGS/ObjectState` has one declared code-3
character field. Its assigned value is an ordinary type-84 string. When its
type-81 instance has a topology attribute-list identity, the owner is the exact
topology relation above; the class name does not assign an operation owner or a
suppression value. This Parasolid attribute class is distinct from the OM
registry classes `UGS::OM::ObjectStateCollection` and `UGS::OM::ObjectState`.

A printable type-84 value record is `00 54 [ff], length:u32 BE, xmt,
text[length]`. The length is nonzero, xmt is non-null, and every text byte
is printable ASCII. The record ends after its final text byte; the zero byte
that follows it is the first byte of the next node type. A
type-81 reference slot addresses the value only when exactly one type-84 record
in the same stream has the referenced xmt; reference order is retained.

A type-82 unsigned-integer value record is `00 52 [ff], count:u32 BE, xmt,
value[count]:u32 BE`. A type-83 numeric value record is `00 53 [ff], count:u32
BE, xmt, value[count]:f64 BE`. Counts are nonzero, XMT identities are non-null,
and every type-83 value is finite. Each record ends after its final value and
has no terminator. A type-81 reference slot resolves a numeric value record only
when exactly one type-82 or type-83 record in the same stream has the referenced
xmt; reference order and the value lane order are retained.

Type-85 point, type-86 vector, and type-89 direction value records are `00 <55|56|59> [ff], count:u32 BE, xmt, value[count]`, where every value is three finite `f64 BE` components in serialized xyz order. Type-87 axis value records are `00 57 [ff], vector_count:u32 BE, xmt, vector[vector_count]`, with the same three-component vector representation. `vector_count` is positive and even; consecutive vector pairs form axes in lane order. Type-88 tag value records are `00 58 [ff], count:u32 BE, xmt, value[count]:u32 BE`.

A type-98 Unicode value record is `00 62 [ff], count:u32 BE, xmt, code_unit[count]:u16 BE`. The count is positive and the complete code-unit lane is valid UTF-16. The decoded value is the Unicode scalar string represented by that lane. Type-85 through type-89 and type-98 records have non-null XMT identities, end after their counted lane, and have no terminator.

A trailing type-81 reference resolves a value only when exactly one value record of all type-82 through type-89 and type-98 families in the same stream has the referenced XMT. A collision between families or duplicate records leaves the reference unresolved. Reference order and every serialized value lane remain ordered. Pointer fields have no value-record family and are always transmitted empty.

Value-record framing ownership and semantic value resolution are separate.
Repeated Deltas instances with one XMT remain exact native events when reached
by sequential ownership. A reference does not establish their physical boundary
or select a current field value.

Snapshot value discovery first checks that the candidate XMT is referenced by
an unambiguous complete type-81 trailing lane or an owned type-99 field-name
list. An unreferenced value-shaped byte sequence does not claim a frame or
exclude later referenced records inside its apparent counted span. Complete
referenced frames retain their payload boundaries; duplicate snapshot value
identities remain unresolved. Deltas ownership follows §4.2 and retains repeated sequential events separately.

The named `UG2/CMOD_FEAT_ATTRIBUTE` instances with one trailing reference carry
one scalar type-82 value. The named `UG2/CMOD_FACR_ATTRIBUTE` instances with two
trailing references carry two scalar type-82 values. The type-80 name is selected
through the unique same-stream type-79 identifier and definition relation.
These stored integer values remain available when the corresponding declaration
uses field code zero; that does not change code zero into an integer field.

For a `BLEND` or `FACE_BLEND` operation with one body write and a uniquely
resolved partition GROUP, a unique GROUP-owned FEAT instance supplies a key.
Every FACE-owned FACR instance in that partition whose first integer equals
that key supplies a structural face relation. FACE ownership requires the
attribute-list head and first leading reference described above. All matching
instances are retained, including several instances on one FACE. The second
FACR integer is retained separately and is not the partition join key or a
global FACE identity. The relation does not depend on the surface family and
does not establish when a face was created. Missing or ambiguous records leave
the relation unresolved.

Trailing type-81 reference slot `5 + i` supplies declared type-80 field `i`.
The assignment is valid only when the referenced value family matches the
declared field code: types 82, 83, 84, 85, 86, 89, 87, 88, and 98 match codes
1, 2, 3, 4, 5, 6, 7, 8, and 10 respectively. Code 9 is an empty pointer field
and has no value assignment. An absent field declaration, an ambiguous class or value
relation, or a value-family mismatch leaves the field unassigned.

A shell, face, loop, edge, FIN, or vertex topology record with one uniquely resolved
attribute-list identity owns every uniquely resolved attribute value referenced by
each uniquely resolved type-81 record whose first leading reference names that
topology. Each value record transfers as
one topology-targeted source attribute whose values retain serialized lane
order. The independently resolved class relation identifies the owning
attribute definition. Integer and tag lanes transfer as integers, real lanes as
floating-point values, character and Unicode lanes as strings, point/vector/direction
lanes as three-component vectors, and axis lanes as six-component vectors retaining
their serialized vector pair. A uniquely assigned field is
named by its exact class name and resolved declared field name. Without a resolved
field-name list, it is named by the zero-based declared field ordinal and declared
field code. `SDL/TYSA_DENSITY` field zero is `density` and field one is `units`.

When a value resolves without a unique declared-field assignment, its neutral
source-attribute name retains the exact class name when available, followed by
its value-record family and zero-based type-81 reference ordinal.
Without a resolved class it retains only the family and ordinal.

`hostglobalvariables` stores numeric expressions as independently length-framed ASCII records:

```text
handle:u8  04  length:u8  "(Number [units]) name: expression; "  00
```

`length - 2` is the ASCII text length. `units` is `mm` or `degrees`; `name` contains ASCII alphanumerics and underscores. `expression` is a finite decimal scalar or formula. Context-free arithmetic uses parentheses, unary signs, `^`, `*`, `/`, `+`, and `-`. Formula parameter references use `p<decimal-index>` tokens. The nearest preceding `hostglobalvariables` marker supplies table identity. The record framing is independent of the OM entity-index and object-ID arrays. An enclosing indexed entity supplies persistent object identity when present; otherwise the record's entry-relative byte offset supplies identity.

## 10. Given-up records

A Parasolid record is a part (CADIR §3.3): the bytes of the complete record, from its offset in the inflated stream. The decoder gives up a record that it reads and then refuses as a `parasolid-record` part in the stream `nx:parasolid#<index>:<kind>`, where `<index>` is the stream index and `<kind>` is the stream kind. The part is contained in the retained record `nx:container:parasolid#<index>`, which holds the inflated stream, so the part keeps the length and the digest of its bytes. These records are a refused NURBS carrier, a carrier whose control values do not resolve, a CONE or TORUS whose fields state a form that has no surface, a primary node or EDGE frame that has no typed projection, each copy of a surface-intersection record whose identity another surface-intersection record of the stream also has, a surface-intersection record whose references state no construction (a null reference, two surface references that name no record, or chart and term references that are neither a chart with its terms nor all null), a SHELL that has no admitted FACE or whose REGION another BODY owns, and a topology record that names a record that does not resolve. When the primary framing of a stream stops before the end of the stream, each span past the stop that no record the decoder reads holds is one `parasolid-unframed` part of that stream. The records that the decoder reads past the stop are the topology nodes of the fixed scan, the surface-intersection records, the NURBS arrays, control values and descriptors, and the charts. A refused carrier record is a part also when the file has no carrier that decodes and the document holds the metadata of the file only. When the stream graph holds no node for a BODY that has no emitted SHELL and no given-up SHELL, the decoder withholds the body and charges `topology.shell-withheld`, which names the BODY.

A topology record that needs a given-up record is dropped with it, and the charge of the given-up record names it by its id `nx:s<index>:<kind>#<xmt>`: a FACE with its SHELL, a LOOP with its FACE or with the EDGE or VERTEX of a FIN of its ring, a FIN with its LOOP, an EDGE with the VERTEX at one of its ends, with the FIN that names it, or with the FIN that its fin field or end FIN names, and a VERTEX with the POINT it names or with the EDGE or FIN that names it. A LOOP whose ring or loop chain fails on a given-up FIN, EDGE, or VERTEX is dropped with that record. When emission states a FACE partial because it omits a LOOP, the charge of the given-up record that the LOOP needs, or of the LOOP itself, marks the FACE. A LOOP whose FACE has a loop chain or FIN ring that does not resolve is a `parasolid-record` part when the FACE is kept, and is dropped with the FACE when the FACE is given up or dropped. Each FIN of that LOOP is dropped with the LOOP, the VERTEX of a vertex LOOP is dropped with the LOOP, and an EDGE or VERTEX that no kept FIN names is dropped with the FIN that names it. A BODY that has no emitted SHELL and has a given-up SHELL is dropped with that SHELL when an admitted SHELL or a BODY record carries the body id `nx:s<index>:body#<xmt>`. A BODY record that has no emitted SHELL and no given-up SHELL is a `parasolid-record` part of its own.

An indexed object-model entry is a part. When the section search of an entry stops at its work bound, the decoder gives up the entry as an `om-entry` part in the stream `nx:container`, at the file offset of the entry, with the entry path as its name. The part keeps the entry's bytes when they fit in the session's retained-byte ceiling, which the caller's `max_retained_bytes` bounds. Otherwise the part keeps their length and digest, and its charge names that ceiling.

When the native object model does not attach, the decoder gives up the container as one `object-model` part in the stream `nx:container`, from offset 0 to the end of the container bytes, and keeps the decoded geometry and topology. The charge holds the error text. Each native record, retained record, and document record that the attachment wrote before it failed is dropped with that part.

Each given-up part is one entry. Its cause is:

| Part kind | Bytes | Cause |
|---|---|---|
| `parasolid-record` | A NURBS carrier that a terminated node sequence frames and that stores a control-point weight that is zero or negative, a dimension, count, or multiplicity that contradicts its fields or arrays, or a degree that is not less than its pole count (§6.2). | `record.unreadable` |
| `parasolid-record` | A CONE whose half-angle sine and cosine have a squared sum that differs from one by more than 1e-9. | `record.unreadable` |
| `parasolid-record` | Each copy of a surface-intersection record whose identity another surface-intersection record of the stream also has. | `record.unreadable` |
| `parasolid-record` | A NURBS carrier that a byte scan reads and that the IR refuses, a NURBS carrier that a terminated node sequence frames and whose lanes state no IR carrier for another reason, a carrier whose control values do not resolve, a CONE with a negative half-angle sine or cosine, or a TORUS with a negative major radius. | `record.undecoded` |
| `parasolid-record` | A primary node or EDGE frame that has no typed projection, and a surface-intersection record whose references state no construction. | `record.undecoded` |
| `parasolid-record` | A SHELL that has no admitted FACE or whose REGION another BODY owns, a BODY that the stream graph holds as a node and that has no emitted or given-up SHELL, and a topology record that names a record that does not resolve. | `record.undecoded` |
| `parasolid-unframed` | A span past a primary framing stop that no record the decoder reads holds. | `record.undecoded` |
| `om-entry` | An indexed object-model entry whose section search stops at its work bound. | `record.undecoded` |
| `object-model` | The container, when the native object model does not attach. | `record.undecoded` |

The one NX code that carries a strict floor is `body.resolution-invalid`, with the floor Warning (CADIR §3.2).
