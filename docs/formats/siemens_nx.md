# Siemens NX `.prt` (SPLMSSTR or CFB + Parasolid): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

---

Record offsets, field widths, and endianness are also maintained as machine-checked tables in [`docs/layouts/nx.md`](../layouts/nx.md), generated from `docs/layouts/nx.toml`, and for the embedded Parasolid XT records in [`docs/layouts/parasolid.md`](../layouts/parasolid.md), generated from `docs/layouts/parasolid.toml`. Those tables are the canonical source for the numbers; the prose below defines the semantics. `cargo test -p cadmpeg-layout-tables` proves they agree.

## 1. Format overview

`.prt` is the native part format of Siemens NX. NX uses either the **SPLMSSTR** (Siemens PLM Software Master Storage) hierarchical name-to-stream container or a Compound File Binary envelope. Geometry uses Parasolid neutral-binary streams. SPLMSSTR geometry members are zlib-compressed; the legacy CFB `UG_PART/UG_PART` stream stores clear Parasolid sections.

**Part and assembly storage.** A part stores geometry as Parasolid partition and deltas stream pairs. An assembly stores child part names and paths in `EXTREFSTREAM`. A part that is not an assembly also has an `EXTREFSTREAM`, which names no part but itself (§9.1).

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
0x09..0x10   part offset:u64 LE (the first byte of the `/Root/UG_PART/UG_PART` content)
0x11..0x18   FOOTER offset:u64 LE (points into the FOOTER region near EOF)
0x19..0x1e   ASCII "HEADER"
0x1f..0x22   entry_count:u32 LE
0x23..       exactly entry_count directory entries
```

A part offset that differs from the `file_offset` of the `/Root/UG_PART/UG_PART`
directory entry charges `container.noncanonical`. The value of the entry holds.

The HEADER directory is `HEADER, entry_count:u32 LE`, followed by exactly
`entry_count` directory entries. The FOOTER offset addresses
`FOOTER, entry_count:u32 LE`, followed by exactly `entry_count` directory
entries and the checksum, which ends at the file boundary.
An entry is `name_len:u32 LE, ASCII path[name_len], payload[16]`; the path
begins `/Root` and has length 6 through 128. Its bytes are `01` through `7e`: a stream
of an embedded OLE document keeps its name, which can begin with a control character,
as in `01 "CompObj"` and `05 "SummaryInformation"`. A file payload is
`file_offset:u64 LE, size:u64 LE`, with nonzero size and a range ending no
later than the FOOTER offset. Other payloads remain exact opaque bytes. Entry
framing is contiguous; invalid framing rejects the complete containing
directory without bytewise recovery.

Each directory has a `checksum:u32 LE`. It is the xxHash32 of its region with seed
zero. The FOOTER region starts at `FOOTER` and ends with the last entry. The
HEADER region starts at `HEADER` and ends with a counted record that follows the
last entry:

```text
word_count:u16 LE  word_count x word:u16 LE  checksum:u32 LE
```

The record has 270 words. These fields are known, with offsets from the word count:

```text
+22   marks:u16                 0x0080 the part holds a part family
                                0x0100 the part was made from a part family
                                0x4000 the part belongs to a part family, in each of these cases
+32   status:u16                0 where the part has none
+34   description_length:u16    0 through 132
+36   description:bytes[132]    one byte for each letter, then zeros
```

The description transfers to the root product definition. A status other than zero and the
mark `0x0080` transfer as its attributes `status` and `holds_part_family`. The record states
no encoding: a description with a byte from `80` on is read as Windows-1252 and charges
`metadata.description-encoding-assumed`. A record with another number of words, a
length above 132, a control character, or a byte that Windows-1252 does not assign charges
`metadata.description-unread`.

Zero bytes fill the space from the HEADER checksum to the first file content. In
a file whose first content leaves no room for the record and the checksum, the
HEADER directory has none. The checksums do not cover the file contents, nor the
bytes before `HEADER`. A stated checksum that differs from the computed value
charges `container.noncanonical`, and the directory is read as it stands.

A FOOTER offset of `0xffffffffffffffff` states that the file has no FOOTER region.
The HEADER directory is then the complete directory, a file range ends no later
than the file boundary, and the file has no FOOTER checksum.

The `/Root/` sentinel node carries UUID `611ec9b3-fa60-d111-8ad9-0800362fb302` across files.

NX XML streams contain one UTF-8 XML document and may carry one terminal `00`
byte after the document. An embedded `00` or multiple terminal `00` bytes
invalidate the stream atomically.

`/Root/part/arrangements` has an `Arrangements` root. Each `Arrangement` child
has a nonempty `Name` and a `Default` value of `YES` or `NO`. At most one child
is default, and child names are unique. Child order is configuration order. The canonical arrangements and
part-attribute paths each occur at most once; a repeated path rejects that typed
XML table atomically. An arrangement table that breaks one of these rules is
given up as an `arrangements` part (§10). A table without an `Arrangement` child
states no arrangement.

A unique part-owned `NX_Arrangement` string attribute names the active
configuration when its value equals the unique `Default="YES"` arrangement
name. The two declarations form one active-configuration identity relation.
Arrangement identity and active-name agreement do not provide body membership.
Arrangement state belongs to assembly component occurrences. The XML supplies
no component suppression or controlling-expression relation.
An absent declaration, duplicate declaration, multiple defaults, type mismatch,
or unequal name does not form the relation.

The state byte of a feature operation states whether the feature is suppressed
(§7.1). That a feature produces a current body, or that a feature which produces
one depends on it, does not state it.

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

When its first word is 2, the same region is a counted segment table:

```text
version:u32 = 2  row_count:u32  next_segment_id:u32
row_count x (segment_id:u32  segment_type:u32  offset:u64  reference:u32)
c0 d1 f1 ed
```

All words are little-endian, and `offset` is relative to the payload. Segment
type 1 is the model OM section, 16 a partition, and 19 the Deltas stream of a
partition. Types 10, 12, 13, and 14 are plain cached-body streams. A segment
extends to the next larger offset. The offset of a body segment addresses its
stream wrapper.

A body segment with the wrapper marker `40000000` has no stream of its own. It
shares the stream of another segment. `share_kind:u32 LE` at `+24` is 1 for a
plain stream and 2 for a partition, and `owner_segment_id:u32 LE` at `+29`
names the segment that owns the stream.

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
operation-header index encoding, and contains no null indices. The bytes from `e0` on are
the start of the component of §7.1 "**Combined bodies.**", which states the body that each
reference names. Every reference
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
body target. Where its parameter class is `UGS::CM_STUB_PARMS` and it has no body
write, the record is the stand-in of the part: a part has one, whether its history
has other operations or none, and it stands in no operation chain (§7.1). It is no
step of the construction and creates no neutral feature. Its native record remains.
The slots of its payload can name objects of the `model` section through the
external-object link table: a datum plane, a datum axis and three others. Another
`DELETE` record without the primary-body field remains native.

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
| `/Root/display/images/<name>`             | picture that was put into the part                                             |
| `/Root/materialsTif/<name>`               | named TIFF material texture                                                    |
| `/Root/*/ExternalReferences`              | `EXTREFSTREAM`; own name, child-part names, filesystem paths, occurrence handles |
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
its first `01`, and `MODEL` is the first metadata value. A third anchor is a
lane-state header `01 lane_state_count_plus_one:u8 lane_state[lane_state_count]`
with `lane_state_count >= 2` and every state byte `00` or `01`, followed by
`01 occurrence_count_plus_one:u8` and one occurrence marker. Its candidate
starts at the `01 metadata_count_plus_one:u8` header of the metadata table that
ends at the lane-state header. The third anchor applies only when the other
two locate no complete roster. The anchors can identify the same candidate.
Exactly one complete roster follows the anchors
in the bounded entry. Its component roster has this grammar:

```text
01 metadata_count_plus_one:u8
metadata[metadata_count]
01 lane_state_count_plus_one:u8
occurrence_lane_form:u8 occurrence_lane_flag[lane_state_count - 1]
01 occurrence_count_plus_one:u8
occurrence_marker[occurrence_count]
01 reference_count_plus_one:u8
reference[reference_count + 3]
01 prototype_count_plus_one:u8
prototype[prototype_count]
01 occurrence_count_plus_one:u8
prototype_index:u8[occurrence_count]
01 uuid_count_plus_one:u8
uuid[uuid_count]
01 occurrence_count_plus_one:u8
uuid_index:u8[occurrence_count]
```

A second `/Root/FastLoad/Structure` entry, a missing payload, an envelope
other than that twelve-byte frame, or a recognized component roster that breaks
its own counts or ends leaves the component roster unread and reports
`record.unreadable`. A framed stream whose `MODEL` metadata list is followed by
five zero bytes (empty state, occurrence, reference, prototype, and UUID lanes)
and either a sixth zero byte or a tagged string list is a valid single-part
stream with an empty roster and no such loss. A framed stream with neither a
recognized roster anchor nor that empty single-part form reports
`record.undecoded`. A part with no such entry has no component roster and no
such loss. The rest of the part is kept.

Each `metadata` and `prototype` is `04 record_len:u8`, followed by
`record_len - 2` non-control UTF-8 bytes and a zero terminator; `record_len`
counts its own length byte, the string bytes, and the terminator. The first
metadata value is nonempty. Its text does not identify a component.
`lane_state_count` is at least 2. No minimum for `reference_count` is known.
The `occurrence_lane_form` and each `occurrence_lane_flag` are `00` or `01`; the base lane state is one flag `00`.
Each `occurrence_marker` is `31`, `39`, or `3a`; the marker and its source
offset are retained with the corresponding occurrence. The form, flag, and
marker bytes delimit the occurrence lane but do not assign hierarchy,
placement, or state. Each `reference` is a nullable compact index: `ff`, one
byte in `00..7f`, or `80..fe, low:u8`. The references have no assigned role. Each
occurrence index is one-based and lies in `1..=prototype_count`. Occurrence
order and repeated indices preserve distinct uses of the same named prototype.
The roster does not assign hierarchy or a placement transform.

Each `uuid` uses string tag `03` and the same length framing. Its text is a
canonical UUID of 36 lowercase hexadecimal characters with hyphens at
positions 8, 13, 18, and 23, or a persistent NX identifier: printable ASCII
text that contains `.`, such as `host.GenuineInt.1.0.2.3`. A placement
identity frame carries the same text. Each UUID index is one-based and lies in `1..=uuid_count`. It associates
the corresponding occurrence ordinal with the UUID table independently of the
prototype index.

`part/attrs` has an `UgAttributes` root. Versions `3` and `4` (and later) share
the same `Attribute` shape: each `Attribute` supplies `owner`, `pdmBased`,
`title`/`utf8title`, `value`/`utf8value`, `version`, and an XML schema type.
UTF-8 title and value fields take precedence over their compatibility
duplicates. An empty `<UgAttributes/>` element states no attributes and charges
no loss. When an element with `Attribute` children omits the root `version`, uses an
undeclared `xsi` namespace prefix, or (without a root `version`) omits
`pdmBased` or `version` on an `Attribute`, the decoder reads it with the same
shape (treating `xsi` as the XML Schema instance namespace) and charges
`attribute.part-schema-assumed`. JT and LWPA payloads are preview meshes.

`/Root/UG_PART/DisplayJT` begins with `version:u32 LE, count:u32 LE`, followed by `count` rows. Each row is `value:word_swapped_u64, header_offset:word_swapped_u64`. A word-swapped integer stores its high and low 32-bit words in significance order, with each word encoded little-endian: `integer = u32_le(first) << 32 | u32_le(second)`. The count and every row value are nonzero. Header offsets fit `u32`, are strictly increasing, follow the complete row table, remain within the stream, and address ASCII `Version ` JT headers. The index and rows retain their exact source offsets. The row value has no assigned byte-length, identity, topology, or presentation role. A missing row, zero value, oversized or nonmonotone offset, or missing JT header rejects the index atomically.

Each indexed JT document extends from its header offset to the next indexed header or the `DisplayJT` stream boundary. The JT document header, table of contents, segment headers, compression envelopes, element framing, logical scene-graph nodes and attributes, Int32 Compressed Data Packet Mk. 2 encoding, and JT 9 topological dual-mesh representation are specified in [`jt.md`](jt.md). Embedded NX `DisplayJT` documents require little-endian byte order (`byte_order = 0`), segment ranges beginning after the table of contents, and exact ZLIB compression (`compression_flag = 2`, `algorithm = 2`). When a document declares a non-9 major version, non-little-endian byte order, or a segment with an unsupported compression algorithm, the decoder charges `nx/container.display-jt-unread` once for that document naming the reason; a segment with an unsupported compression algorithm stays in the segment list without an inflated payload while other valid segments continue to decode. Each retained arena rejects atomically on invalid framing or range disagreement.

A canonical NX `DisplayJT` tessellation requires one exact `JT_LLPROP_SHAPEIMPL` property-table binding from the owning logical shape node to the type-7 segment and payload object containing the coordinate and topology records. Transform and material attributes accumulate along each acyclic root-to-shape path as defined in [`jt.md`](jt.md) §4. Each path transforms serialized metre coordinates before conversion to document millimetres, computes normals via the normalized inverse transpose of the linear part, and reverses triangle winding when the linear part reverses orientation. When normals, colors, texture coordinates, or vertex flags are bound, triangle corners are deindexed so each output vertex carries its corner coordinate and mask-selected attribute record. Normals become the parallel canonical normal vector; RGBA binary32 values use codec-owned channel kind `nx:jt-color-binding-<n>`, vertex flags use `nx:jt-vertex-flags`, and texture channels use `nx:jt-texture-<ordinal>-channel-<channel>-binding-<nibble>`. A complete effective diffuse RGBA value becomes the tessellation source-object color when no vertex-color array is bound or when the effective material overrides bound vertex colors. The canonical tessellation has no body association until a separate NX body-to-scene-node relation is present.

`/Root/images/preview` is a JPEG marker stream beginning with SOI `ff d8`.
The first SOF segment supplies sample precision, non-zero big-endian height and
width, and a non-zero component count. Its payload length is exactly
`6 + 3 * component_count`. The bounded entry length and SHA-256 identify the
preview asset; malformed marker lengths or a scan/EOI marker before SOF do not
produce preview metadata.

A `/Root/images/model_views/<view>` stream, where `<view>` is one non-empty
path component without `/`, is a JPEG marker stream of the same form; it holds
the image of the saved model view named `<view>`.

A `/Root/display/images/<name>` file entry, where `<name>` is one non-empty path
component without `/`, holds a picture that was put into the part, such as a complete PNG
image with the name and the pixels of the source file. The entry can stand in the FOOTER
directory. A PNG image whose chunks fill the entry, or a JPEG marker stream, transfers as a
document asset with the exact bytes of the entry. Another form is retained as an unknown
record and charges `image.not-transferred`. A `UGS::Display::RasterImage` of the `model`
section places the picture; its place charges `image.placement-not-transferred` (OM-6585B).

Each `/Root/materialsTif/<name>` file entry contains one TIFF stream. The first
eight bytes are byte-order magic `II`, version `42:u16 LE`, and a little-endian
first-IFD offset, or byte-order magic `MM`, version `42:u16 BE`, and a big-endian
first-IFD offset. The first IFD begins at an offset of at least eight and before
the bounded entry end. Entry offset, entry length, byte order, version,
first-IFD offset, and SHA-256 identify the texture asset. The path suffix is the
stored stream name; it is not a material display name when the suffix is an
`unmap$` alias. An invalid TIFF header or out-of-bounds first IFD does not
produce an asset; its bytes are retained as an unknown record and the decoder charges `container.noncanonical`.

`/Root/qafmetadata` has a `folderContents` root and ordered `folderProperties`
children. Each child carries a `location` attribute and an optional
`unmappedLocation` attribute, followed by one `createTime` and one `modifyTime`
element. A child without `unmappedLocation` states no material-texture mapping
and produces no catalog entry and no loss. A material-texture catalog entry
exists when `location` begins `materialsTif/`, `unmappedLocation` is present,
and `location` exactly equals the path of a decoded `/Root/materialsTif/<name>`
asset after removing `/Root/`. `unmappedLocation` begins `materialsTif/` and its
nonempty suffix is the logical material-texture name. The relation retains both
complete relative paths and both time strings. Duplicate asset mappings, a
repeated `/Root/qafmetadata` entry, a missing texture asset, an unexpected child
element, or incomplete time children invalidate the catalog atomically and give
up each `/Root/qafmetadata` entry as an `asset-catalog` part
(`record.unreadable`).

`EXTREFSTREAM` contains 12-byte `EXTREFSTREAM` magic, `version:u32 LE (3)`, `payload_size:u32 LE`, four unassigned bytes, a record region, and a trailing string table: `01` + `count:u32 LE` + `count × (len:u16 LE + control-free UTF-8)`. A string can have zero length. The record region's leading `0x00` is at byte 24 and the first directory pair follows at byte 25. The string table contains the name of the part itself, child `.prt` names, and paths (§9.1).

Assembly `.prt` files contain no inline Parasolid partition, deltas, or plain cached-body streams. Their component geometry resides in the external child `.prt` files named by `EXTREFSTREAM`. Occurrence placement binds each external component instance.

**Assembly placement frames.**

An assembly placement frame in `/Root/UG_PART/UG_PART` begins with
`45 01 04 01`. Sixteen scalar atoms follow in row-major order as a
four-by-four homogeneous matrix. Each of the first three rows contains three
rotation entries and one translation entry. The fourth row contains three
zero atoms and the weight `w`.

Atoms `00`, `01`, `80`, and `81` encode positive zero, positive one,
negative zero, and negative one. An eight-byte atom starts with a byte in
`20..3f` or `a0..bf`: add `0x10` to that byte, interpret the eight bytes as
big-endian binary64, then divide by four. A four-byte atom starts with a
byte in `40..5f` or `c0..df`: a four-byte atom `b0 b1 b2 b3` expands to
the big-endian binary64 bytes `(b0 - 0x10) b1 b2 b2 b2 b2 b2 b3`; divide
that value by four. This is the four-byte pattern-atom expansion of §7.1.
The four-byte form is not binary32. It is lossless: it states a binary64 whose
third to seventh bytes are equal. Every decoded entry is finite and `w` is
positive. The rotation block is a right-handed rotation. The decoder refuses a
frame where an entry of `RᵀR − I` is larger than `1e-4` or the determinant is
not positive, and charges `assembly.placement-frame-unresolved` with the
frame offset.

The matrix is followed by the trailer
`lead:compact_index, part_reference, compact_index, u8`, a label frame,
and an identity frame. Each trailer compact index is one byte in `00..7f`,
the null byte `ff`, or two bytes `80..fe, low:u8`. `part_reference` uses the
canonical payload object index `f0, value:u8` or `f1, value:u16 BE`. Each text frame
is `03, length:u8, ASCII[length-2], 00`, with `length >= 2`. Text payloads
contain no zero bytes. The identity frame text is nonempty. It is a
canonical lowercase UUID or a persistent NX identifier such as
`host.GenuineInt.1.0.2.3`. One identity can occur in the
frames of distinct child parts.

An assembly placement frame belongs to the ID-bounded object record with the
nearest preceding start when that start is unique and the record extent
contains the complete frame.

The native placement retains the complete frame bytes, matrix rows, weight,
part reference, label, identity, and container-image source offset. Equal
identities or matrices do not merge placement records. Physical placement
order does not define a FastLoad occurrence ordinal.

The matrix maps the child part frame into the frame of the assembly part
that contains the placement. A child point `p` in the length unit of the
child part has the assembly position `(R p + t) / w` in the length unit of
the assembly part, where `R` is the three-by-three rotation block and `t` is
the translation column. `1/w` is the ratio of the child length unit to the
assembly length unit, so `t / w` is the translation in the assembly length
unit.

The decoder states the rotation nearest to `R` as the linear part of the
occurrence placement. The native placement keeps the stored entries.

Equal part references select one child part, and distinct part references
select distinct child parts. The `O` children of the part are the slot-zero
child names of the `/Root/UG_PART/ExternalReferences` entries whose
slot-one code is `O`, in first serialized order, without the name at string
ordinal zero (§9.1). When the number of distinct part references equals the
number of `O` children, the part reference with rank `k` in ascending order
selects the `O` child at position `k`.

A placement UUID that occurs once in the FastLoad UUID table selects the
FastLoad uses that reference that table entry. When every selected use names
one prototype and the number of uses equals the number of placements with
that UUID, each of these placements places that prototype. Placements of
distinct child parts can share one UUID. The part-reference child of a
placement can differ from the external file of the FastLoad prototype that the
same placement places. That placement places the FastLoad prototype. The decoder
keeps the part-reference child of each placement that no FastLoad prototype
selects, and charges `assembly.placement-order-contradicted`.

### 2.4 Legacy CFB envelope

Legacy NX parts use the Compound File Binary envelope with the eight-byte header
signature `d0 cf 11 e0 a1 b1 1a e1`. The CFB directory contains the
`UG_PART/UG_PART` stream. The CFB signature alone does not identify NX; the
`UG_PART/UG_PART` directory path is required.

The sections in `UG_PART/UG_PART` have two stored forms. NX 8 parts store clear
transmit sections. NX 9 parts store each section as a zlib member. A part without
a clear transmit section is scanned for zlib members.

Every reachable CFB stream has one exact logical byte span bounded by its
declared stream size. Storage entries have no stream bytes. Stream payloads are
addressed by their directory paths; their physical sector chains do not join
adjacent streams or extend a stream beyond its declared logical size.

The last DIFAT sector links to ENDOFCHAIN, and a stream chain ends with
ENDOFCHAIN after the sectors its size requires. The reader admits a DIFAT chain
that ends with FREESECT, and reads a stream whose chain is not terminated from
the sectors its size requires. A stream other than `UG_PART/UG_PART` whose chain
cannot be followed has no bytes. Each such deviation charges
`nx/container.noncanonical`.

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
or more `*` bytes to the line end, an LF or CR LF line end, an optional `+`
byte, and one zlib member with the integrity trailer of §3. The inflated member is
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
member and supplies the same compressed extent boundary. A zlib member that the
segment wrapper does not select is a stream when it frames a complete
partition, plain, or mesh node sequence.

A stream whose description begins `: MESH FILE created ` is the mesh node
sequence of the partition or plain stream that precedes it in file order
([`parasolid.md`](parasolid.md) §6.6). It supplies the facets of that stream's
received MESH records and forms no stream of its own.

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
signature is retained. Its last four bytes are the hash of the own fields of the
class (§3.4).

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

### 3.4 OM section frame

A size-framed OM section is one contiguous run of these parts. The segments of type 1, 3,
4, 6, and 15 of a part payload are such sections, and so are `/Root/FastLoad/RMFastLoad`
and `/Root/FastLoad/Structure`. Each *place* in it is a `u32 LE` count of bytes from
byte 12, the `OM` marker.

```text
+0    ff ff ff ff 00 00 00 00
+8    payload_size:u32 BE            from byte 12 through the check words
+12   4f 4d 01 01
+16   version of the frame:u32 BE, coding of the values:u32 BE
+24   three flag bytes; bit 0 of the first one states that member declarations
      follow the classes
+27   time of the save:u32 LE, in seconds from 1970-01-01 UTC
+31   two texts, the platform and a file name, each length:u32 LE, text[length]
      nine header words:u32 LE
      declaration count, reference declarations; class declarations; member
      count, member declarations; one registry token for each class
      one place for each class; one place for each record
      object count:u32 LE, object ids:u32 LE
      data of the first class, then the records
      row table
      three check words:u32 BE
      in a segment, the end marker c0 d1 f1 ed, or ff ff in a segment of type 15
```

Header word 0 is the number of records, word 3 the number of classes, word 4 the
number of rows, and word 8 the place of the row table. The declaration count and the member
count are registry tokens that hold one more than the count. The first record
starts with a link, and word 1 is the ordinal of the record that this link names. That
record is the main object of the section, such as the `UGS::RM_part`. Word 6 is the number
of sections that the rows lead to: the entries in the `EXTREFSTREAM` record of the segment
(§9.1). Word 5 is the number of those sections that are in another file: the entries whose
first ID slot is not 0. Words 2 and 7 have no assigned meaning.

The object ids belong, in order, to the records whose class has
`UGS::OM::TaggedObject` among its bases.

The place of a class is zero, or the place of the data that its objects share. This data
can stand between two records, so a record ends at the next place of a record or of a class,
or at the row table. The data of the first class follows the object ids.
The data of a class with text
fields are two lists of texts: the length of each list as a number, then
`length, text[length - 2], 00` for each text of the first list and of the second.

A row names an object of another section:

```text
05  section:u8  object id  made:short  changed:short  4e
```

The object id has the form of the external-object link table (§7.1). The two save numbers
are shorts in the form of a field, so `01` is the save 0, `7f` the save 126, and `80 7f`
the save 127. The first one is the save that made the object, and the second one the last
save that changed it. They are the first two numbers of the record of the object.

**Saves.** The first record states each save of the section as
`time, tag, last object id, save number, closing number`. The first three fields are numbers
and the last two are shorts (**Fields of a record** gives both forms), and the time is in
seconds from 1970-01-01 UTC. The meaning of the closing number is not known: it is `10` (15) in
the first 20 saves of `nist_ctc_03_asme1_nx1980_rc.prt` and `13` (18) in the later ones and in
`NIST mtc crada assembly.prt`. The save number rises by one from entry to entry, but an entry
with the time 0 repeats the one before it. After the last entry stand the next free object id,
the last save number, and `00 00`. The state journal and the audit trail of §7.1 are these
entries.

A repeated entry has the tag 0 and the last object id and the save number of the entry before
it. In the known files it stands in the section of segment type 1 and in
`/Root/FastLoad/RMFastLoad`, which have no journal and no audit trail of §7.1. Its time is the
one byte `01`.

An entry is a `UGS::OM::SaveAuditTrailEntry`, and `04` is the class ordinal of that class in
each known section. The entry holds the entry before it in front of its own numbers.
Therefore the class ordinals and the user names of a chain of entries stand first, for each
entry `04` and the user name, then `00` for the end of the chain, and then the numbers of the
entries, the oldest entry first. The user name is a string of the types below: `00` for none,
`05 n` for a place in the shared list, or an own string, which is `03 02 00` without letters.
§7.1 calls the ordinal and the user name an item. In front of the first chain stand the
messages of the `UGS::OM::SaveAuditTrail` objects in the same form, with `03` for `04`: one
message for each chain, then `00`.

**Fields of a record.** A record holds the fields of its class and of all its bases, those
of the first base first, without a gap. A field has one of these types:

```text
type     stored form
short    00..7f, 80..8f lo   as a number
         c0 hi lo            u16, from 4096
number   00..7f              the number plus one
         80..8f lo           u12
         91..9f lo           the 13 low bits of a number from -3840
         a0..af hi lo        u20
         b0..bf hi lo        the 21 low bits of a number from -2^20
         c0..cf b1 b2 b3     u28
         d0..df b1 b2 b3     the 29 low bits of a number from -2^28
         e0, ff b1 b2 b3 b4  i32, from 2^28 and below -2^28
link     ff for null, a record, or f0 row:u8 or f1 row:u16 BE for a row
id       as a link, to an object with an object ID
held     00 for none, or the class ordinal as a number and all fields of that object
real     an OM scalar (§7.1)
byte     one byte
truth    00 or 01
entity   a topological entity: a number for the body, a number for the node, and its class
         in two bytes, such as 93 8c for a face and 93 8a for an edge, or 01 01 01 for none
string   00 for none, 03, length, string[length - 2], 00, or 05 and a number: the place in
         the first text list of the class
text     00 for none, or 04, length, string[length - 2], 00
```

The length of a string is one byte to 127, and a longer one is `80..8f lo`, a u12 that
holds the length minus one. A list is `00` when it is empty, or `01`, its length as a
number, and its items. A class ordinal, a place, and a row count from zero. A link to a
record is `00..7f`, the distance from the own record plus `40`, or the ordinal of the record:
`80..8f lo` for 12 bits, and `90..9f hi lo` or `a0..af hi lo` for 20 bits.

An optional field has no place in the record. A record that has it holds an object
of a child of `UGS::OM::OptAttValue`. That class has two own fields: the held object with
the next optional value, and a link whose row number is the ordinal of a member declaration
of the section. The child has the value as its own field. The field of
`UGS::OM::OptPointerValue` is a held object or a link, as the optional field that the member
names.

**Version objects.** In newer releases the second held object of `UGS::SO_parms` is a version
object: an object of a class with the base `UGS::System::NativeVersioningService`. Its field
list is not known. Each field behind it is a single value of a class with a known list
(**Field lists**), and the last one ends with the record. The decoder takes the one length of
the version object with which this is so, reads no field of it, and charges
`nx/feature.version-object-assumed`. Where no length or more than one fits, the record does
not read. The decoder uses this rule for the direction of an extrude (§7.1).

**Field lists.** The second half of the signature of a class declaration is the XXH32 with
seed 0 of the own fields of the class. Each field is a run of `u32 LE` words: the number of
values, the type, the sum of `10000` for a held object and `8000` for an optional field, and,
for a list or an array, its length. A single value and a list have one value, an optional
field has none, and the length of a list is `ffffffff`. The types are 0 truth, 2 short,
3 number, 4 link and held object, 6 real, 7 byte, 9 id, 13 string, and 17 entity. The
declaration stores the hash as `u32 LE`. A class without own fields has the hash `055dcc02`.

The own field of `UGS::OM::TaggedObject` is the object ID, which stands in the list of
the object ids and not in the record. The classes that construct a datum (§7.1) have these own
fields. `[]` is a list, `[3]` is an array, `x n` is a run of n fields, and a question mark marks
an optional field:

```text
class                              signature  own fields
UGS::SO_parms                      1a468405   id[] link held held number x 2 short x 2 held?
UGS::CSYSTEM                       7cafc836   real held truth number?
UGS::CSYSTEM_xform_parms           280be790   id
UGS::XFORM                         55b16ec7   real[3] x 3 real held truth
UGS::XFORM_parms                   4f799a6d   truth x 3
UGS::XformPlaneAxisPointParms      013aaf44   id x 4
UGS::XFORM_point_two_dirs_parms    013aaf44   id x 4
UGS::DIRR                          77e42a58   real[3] x 2 held
UGS::DIRR_line_parms               bbdb51d1   id truth
UGS::POINT                         4ab9d4b5   real[3] held truth x 2 short?
UGS::POINT_parms                   01ae02d8   number
UGS::POINT_on_curve_parms          7ad1b44b   real real[3] real id x 2 number x 2 id truth x 2
                                              id?
UGS::POINT_three_scalars_parms     b7871a51   id x 3
UGS::SCALAR_generic                80a79fe6   held string
UGS::SCALAR                        18c368cb   real link number
UGS::SCALAR_generic_parms          427b1dcb   id[] x 2 held[] number x 5 truth
UGS::SCALAR_exp_parms              b2d5efe9   id number held?
UGS::FEATURE_PARMS                 56823c5d   held[] held number truth held? x 3
UGS::DATUM_PARMS                   a785acea   held[] number short byte truth x 4
UGS::DATUM_CSYS_PARMS              c83f565c   held id x 2 id[3] x 2 number x 2 truth x 6
UGS::DATUM_PLANE_PARMS             fe1af457   held link
UGS::DPLANE_CONSTR_PARMS           bbdb51d1   id truth
UGS::CONSTR_PARMS                  c447590f   id[] short
UGS::CONSTR_DIM_PARMS              280be790   id
UGS::CONSTR_DIST_PARMS             50d64388   truth
UGS::CM_object                     a10c8df7   link x 2
UGS::CM_reference                  75b5643d   held number link? held[]?
UGS::FACE_REFERENCE                c30ed42b   link number id entity link? held?
UGS::EDGE_REFERENCE                9e644d0e   link[2] number[2] id entity link? held?
UGS::RM_entity                     039ba682   link held short x 4 held? x 2 number? truth?
                                              string?
UGS::RM_displayable_entity         5f32d8a6   number short x 2
UGS::SO                            cbe2e68c   held number link[]? number?
UGS::OM::VersionedObject           56517a38   short x 2
UGS::OM::OptAttValue               fe1af457   held link
UGS::OM::OptPointerValue           03856518   link
```

## 4. Record framing

[`parasolid.md`](parasolid.md) §4 defines the fixed-record families and the Deltas section grammar.

### 4.1 Native Deltas output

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

---

## 5. Topology

[`parasolid.md`](parasolid.md) §5 defines the ownership graph, reference domains, and topology assembly rules.

---

## 6. Geometry carriers

[`parasolid.md`](parasolid.md) §6 defines the shared analytic, B-spline, intersection, TRIMMED_CURVE, SP_CURVE, blend, offset, mesh, and B-spline payload semantics of the carriers that NX streams carry.

---

## 7. Metadata, history, and body composition

### 7.1 NX object model (OM)

UG_PART begins with a 12-byte row table of LE u32 triples pointing at OM sections and Parasolid wrapper headers. An OM section starts at signature `ff ff ff ff`, optionally preceded by `c0 d1 f1 ed`, and stores `payload_size:u32 BE` at `+8` with `section_end = signature_offset + 16 + payload_size`, where the last four bytes are the end marker of a segment. §3.4 states the frame of such a section. The section decomposes into preamble, type registry, field registry, object-id table, and entity records.

**Externalized record boundaries.** Every OM section with an id-table carries, immediately before its `object_id_table`, a `(count+1)`-entry monotone `u32 LE` **entity_index** with `index[0] == 0`. OM entity records have no inline length prefix; lengths live in the entity_index:

```text
oid_end = object_id_table_off + 4 + count*4
base = section_signature_offset + 14
record 0 = bytes[oid_end, base + index[2])
record i = bytes[base + index[i+1], base + index[i+2])  # 1 <= i < count-1
object_id(i) = object_id_table[i+1]
```

This index is for a reader without the class registry. `index` is the array of places of
§3.4: `index[0]` is the zero place of the last class, and the other entries are the places
of the records, counted from byte 12. With the `base` of 14, a bounded record starts two
bytes behind its object and ends with the first two bytes of the next one. These bytes are
the save numbers of the objects where both of them take one byte. The object ids
belong to the records with an id only (§3.4), so the ordinals of both agree up to the first
record without one.

The product/version preamble begins at `oid_end`. The first indexed boundary
follows that preamble within record zero. An index without an enclosing
standard size-framed OM section uses `base = oid_end - index[1]`.

The object tables of a `model` and an `expressions` section, described below, start an object at its place, counted from byte 12.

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

`RMFastLoad` is an OM section (§3.4) without an end marker. Its two texts and its nine
header words are those of the frame. Each of its records has an object id, so the number of
the places of records, the object count, and header word 0 are equal. Its rows have the
section `00`, and header words 5 and 6 are 0.

A reader without the class registry finds the arrays by header word 0. Exactly one adjacent
structure satisfies it: `boundary[N+1]:u32 LE, N:u32 LE, table_word[N]:u32 LE`, where
`N = h[0]`. The first boundary is the place of the last class, which has no data and is
zero. The others are the places of the records, and the table words are the object ids. The
places are monotone, and the last one is at most the place of the row table, `h[8]`. Such a
reader measures the boundaries from the start of the entry and not from byte 12, so
adjacent boundaries delimit physical spans that lie 12 bytes before the records. They do
not delimit class-owned entities. One complete product string or logical row can cross a
span boundary. Parse a logical row over the joined storage and retain its physical offsets.

In the same way, the twelve bytes at `h[8]` from the start of the entry belong to the last
record, `h[4]` rows follow them, and the three check words end the entry. A row is
`05 00, token[0], token[1], token[2], 4e`: the object id and the two save numbers. Each
token retains its exact bytes. The row count, the physical span ordinal, and the token
positions do not select a class declaration. A class binding requires an independently
validated selector in the complete logical row. Table words become active membership
identities only through the separate membership-table admission.

The `RMFastLoad` record area carries creation-display relations selected by the section-local class registry entry named `UGS::RM_creation_display_data`. A relation uses one complete self-framed index, linked-index, or target-index row. The selecting class ordinal is the fourth post-flag index of an index row or the third post-marker index of a linked-index or target-index row. The relation retains the registered class definition, row form, ordered decoded indices, exact compact-index tokens, flags, modes, discriminators, and absolute token offsets. In linked-index and target-index rows, the target index is the zero-based ordinal of a member in the section's counted object-ID table; an in-range target retains that member identity. The leading index retains its serialized role only. This framing does not assign a topology kind, display value, color-table index, or inheritance rule.

The part palette is one list of 217 entries. It is in the model OM section, or
in an offset store with a `UGS::COLOR_table` class:

```text
00 c0 13 0a c6 01 80 d9
217 x (class:token  red  green  blue  name  01)
```

`class` is a registry token (§3.3). It is equal in all entries of one palette,
and its value differs between parts. Entry zero is the background, with the
name `Background`. Entries 1 through 216 are the colors with those NX color
indices.

A `name` has one of two forms. `03, byte_len:u8, printable_name[byte_len-2], 00`
states the name in the entry. `05, roster_index:token` refers to a name roster
that precedes the palette in the same section or store. The value of the token
is the ordinal of the entry plus one. The roster is `02 80 d9 01` and 217 consecutive frames
`byte_len:u8, printable_name[byte_len-2], 00`. In both forms `byte_len >= 2`.

A component atom is `00` for zero, `01` for one, or an eight-byte or four-byte
matrix atom (§2.3 "Atoms `00`, `01`, `80`, and `81` encode"), in `[0,1]`. The
complete table retains all names, normalized components, exact component atoms,
and absolute offsets. A missing name, a changed class token, a roster reference to
another ordinal, another component atom, or a truncated entry rejects the table
atomically.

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

**The operation chain.** A feature-history section has an object table: ascending
`u32 LE` object offsets from byte 12 of the section, a `u32 LE` count, and that many
distinct `u32 LE` object ids. Each object starts with its two save numbers (§3.4), the
fields of `UGS::OM::VersionedObject`. Where both take one byte, they end
at the boundary that **Externalized record boundaries** gives with its `base` of 14. An
operation record lies in one object. After the two numbers, the object has a link to the
next operation in construction order, in the form of a model-object reference: `00..7f` is relative to the object that holds it, where `40` is the object
itself, `80..8f` and one byte, and `90..9f` or `a0..af` and two bytes are object
numbers, and `ff` ends the chain. One chain links all operations of the section but the stand-in `DELETE` (§2),
which is no step of the construction. The order of the records in the section is not the construction
order.

Exact native records and labels retain source order, and each label retains its place in
the chain. Neutral feature ordinals and dependency precedence follow the chain. Where the
table or the links do not give one chain of all operations but the stand-in, also where
a `DELETE` that names a body stands outside it, they order the labels by
descending absolute source offset. Record areas are ordered by the ascending absolute
source offset of their first label.

**Edge names.** An object of the section can be the name record of an edge. The record
ends with the name:

```text
number:u8  record_ref[2]  label[2]  (ff | payload_ref)  entity
entity = (record_ref | ff)  node  93 8a    the edge exists
       | 01 01 01                          the edge no longer exists
```

A `record_ref` has the form of the link of an operation, and is relative to the name
record. `label` and `node` have the form of the object ids of the external-object link
table, so a one-byte value is stored plus one. The two `record_ref` name the operations
that made the two faces beside the edge, and the two `label`, in the same order, name
the faces in these operations. `number` is `01..3f`. It counts the edges of the same two
faces from 1. An edge record can name one operation twice with `00` as the second label;
such an edge has no name here. The name record of a face ends with `01 record_ref label
(ff | payload_ref) record_ref node 93 8c`, with the one operation that made the face.

**Picked edges.** A `BLEND` and a `CHAMFER` list the name records of the edges that they
change. A `length` is a number (§3.4). A
`record_ref` is relative to the object of the operation.

```text
BLEND            01 00 00 00 (00|01) 00  tolerance:8  ff 01  length  item[length]  00 00 01 02
item             class ff ff ff 01 01 01 00  tolerance:8  record_ref  00 ff ff ff ff 00 (00|01)

CHAMFER          class 00 00 01 00  tolerance:8  01 02 payload_ref  01 02 class  size[3]
                 01  length  chain[length]
size             ff | payload_ref
chain            class 01  length  record_ref[length]  01  length  (00|01)[length]
                 (00|01) 00

CHAMFER, older   class 00 00 01 00  tolerance:8  scalar[15]  payload_ref[3]  ff
                 01  length  record_ref[length]  00  length  01
```

The decoder states each picked edge by the two faces: the feature that made the face, and
the label as the index of the face in it. A face that an `EXTRUDE` makes from a sketch curve
is a side with this curve as its generator. `number` is the index of the edge. The role of
the `(00|01)` fields is not known. Where a list or a name does not read, or names a
feature that is not earlier in the history, the edges of the operation are unread. The
name records state no geometry; the decoder does not join them to the edges of a stored
body.

**Inputs of a coordinate system.** The payload of a `DATUM_CSYS` is a held object
of the class `UGS::DATUM_CSYS_PARMS` (§3.4), from its class ordinal on. Its two own ids are
the `UGS::CSYSTEM` and the origin, a `UGS::POINT`. The first array has the X, Y, and Z axis, and
the second one the planes XY, YZ, and XZ. Each id is a row of the external-object link
table. An object of the `model` section that one of these rows names is this part of
the coordinate system.

The object that the `UGS::CSYSTEM` holds is a `UGS::CSYSTEM_xform_parms`, whose id leads to a
`UGS::XFORM`. The three arrays of the `UGS::XFORM` are the origin, the direction of the X axis,
and a second direction in the XY plane, which is not always at a right angle to the first one.
The next field is a scale. The class of the object that the `UGS::XFORM` holds is the rule
that constructs the coordinate system. Its ids are links in the `model` section, and the scale
is a `UGS::SCALAR`:

```text
held object                         ids
none                                the coordinate system is fixed
UGS::XformPlaneXaxisPointParms      plane  direction  point  scale
UGS::XFORM_point_zx_dirs_parms      point  direction of Z  direction of X  scale
```

The plane is a plane of a coordinate system, the result of a `DATUM_PLANE`, or a
`UGS::Solid::Face`. The XY plane of the result lies on it. The X axis is the direction laid
into the plane, and the origin is the point projected on it. The third truth of
`UGS::XFORM_parms` is 1 where the Z axis is against the normal of the plane.

A direction is a `UGS::DIRR`. Its first array is the vector, and the second one is a place.
For an edge, this can be an end of the edge, a point inside it, or a point on its line, and
which one it is, is not fully known. The rule uses the vector only. Without a held object it
is fixed. A held `UGS::DIRR_line_parms` names an axis of a coordinate system or a
`UGS::Solid::Edge`, and its truth is 1 where the vector is against the axis. A point is a
`UGS::POINT`. Its array is the position. Without a held object it is fixed, or it is the
origin of a coordinate system. A `UGS::POINT_three_scalars_parms` names a `UGS::SCALAR` for
each coordinate. Where the three values are not the position, the position is the place of the
point, and the loss states it. A `UGS::POINT_on_curve_parms` names an edge first and then a
`UGS::SCALAR`, its parameter on the edge. A `UGS::SCALAR` has its value in its real field.
Where it holds a `UGS::SCALAR_exp_parms`, an expression drives it, and the id is a link row of
the `model` section to this expression.

The fields without a known meaning have one value each: 0, 0, and the truths 0 1 0 0 0 0
behind the arrays of `UGS::DATUM_CSYS_PARMS`, 1 in the truth of the `UGS::CSYSTEM`, 0 in the
last truth of the `UGS::XFORM`, 1 and 0 in the two truths of a `UGS::POINT`, and 0 in the
numbers of a `UGS::SCALAR` and a `UGS::SCALAR_exp_parms`. Another value leaves the input
unread. The number of `UGS::SO`, 0 or 2, has no known meaning. The real of the `UGS::CSYSTEM`
is nearly always 1.25. No rule uses it, and another value is a loss.

**Names of faces and edges.** A `UGS::FACE_REFERENCE` is the name record of a face, and a
`UGS::EDGE_REFERENCE` that of an edge (**Edge names**). Their id is a row of the
external-object link table to the `UGS::Solid::Face` or the `UGS::Solid::Edge`, or to a plane of
a coordinate system. So an entity of the `model` section has the name that the record
with this row states. Several faces can have one operation and one label. The number of
`UGS::CM_reference` counts them from 0. Such a face transfers by its operation and its label,
and the loss states that its name is that of several faces.

**Inputs of a datum plane.** The payload of a `DATUM_PLANE` that has constraints is a held
`UGS::DPLANE_CONSTR_PARMS`. The list of its `UGS::DATUM_PARMS` holds the constraints, and the
short is 1 where the plane keeps the normal of its construction. A plane at a distance has one
constraint, a `UGS::CONSTR_DIST_PARMS`. The number of its `UGS::DATUM_PARMS` is 19. The list
of the constraint names one `UGS::FACE_REFERENCE`, and the id of `UGS::CONSTR_DIM_PARMS` is a
row to the expression of the distance. The distance goes along the normal of the reference.
Where the short of `UGS::CONSTR_PARMS` and the truth of `UGS::CONSTR_DIST_PARMS` are both 1,
it goes against the normal, and the plane keeps the direction of the reference.

The decoder states each input by the feature that it names. A `DATUM_CSYS` on a plane states
the plane, then the same plane as the reversed direction of the Z axis where the Z axis is
against the normal, then the direction and the point. The rule of two directions states the
point first. A direction along an edge has no stated sense, and the parameter of a point on an
edge transfers only as the position of the point (OM-04). A coordinate whose expression has no
unit of length is a number. A scale that is not 1, or that an expression drives, does not
transfer. An input that does not read is unread, and the loss `feature.datum-input-unread`
states the reason. The value of the datum is the stored one in each case.

**Extrude labels.** The payload of an `EXTRUDE` holds one table of the labels of its faces:

```text
01 00 00 class  rows[4]  01  length  loop[length]
rows            00 | 01  length  row[length]
row             class 01 02  label  (ff | payload_ref)
loop            class 01  length  payload_ref[length]  01  length  label[length]  00
```

The class of the table is `UGS::EXTRUDE` and the class of a row is `UGS::LABEL_tag_labels`.
`length` and `label` have the forms of **Picked edges** and **Edge names**. A row joins the
label of a face to the curve of the profile that makes it, and has `ff` for a face that no
curve makes. A loop lists its curves in order, and then the labels of the caps that it
bounds. The reference of a curve resolves through the external-object link table to the
curve that a row of the section chain puts into the profile, and that row gives the sketch
curve.

**Operands of an extrude.** The payload of an `EXTRUDE` is the parameter object
`UGS::MSWP_extrude_parms`, whose own fields are not known as a list. Its parts are:

```text
class  00 00 01 00  tolerance:real[2]  00 03 00
limits     held UGS::LIMITS
offsets    held UGS::LIMITS, or 00
thicken    held UGS::THICKEN, or 00
02  section:link  01 00 00
labels     held UGS::EXTRUDE
00  (taper:held  angle:link)[6]
boolean    held UGS::ModlUtils::BooleanComponent
a0 3c 01  direction:link  values  ff[9]
```

The first tolerance is a length in the unit of the part, and the second one is 0.95 of it. The
section is a row to the `UGS::SC_section` of the profile. The rows and loops of `UGS::EXTRUDE`
are those of **Extrude labels**, and its last truth is 1. The two numbers in front of it have
no known meaning. The decoder reads over them without a loss.

The field list of `UGS::ModlUtils::BooleanComponent` is not known. Its bytes are:

```text
class  tolerance:real  03 00 00 [00]  e0 7f ff ff ff 01
combines:truth  targets:id[]
00 00 00 ff ff 00 ff 00 00 00 ff 00 00
mode  01 00 00 01 00  same:truth  01 00  has_target:truth  [00 [00 [00]]]
options    held UGS::ModlUtils::CurvyToPSMOptionData, or 00
```

The tolerance is the first one of the extrude. `has_target` is 1 where the list of the targets
is not empty. The first `00` behind them is the empty list of the tools (**Combined bodies**).
`combines` is 0 in all extrudes of a part, or it equals `has_target`. `same` and
the options are the same in all extrudes of a part. The options are the reals 0.2 mm in the unit
of the part, 5 or 20, and 0 three times, and the truths 1 1 0 0 0. The bytes in brackets are
in newer forms of the class. So besides the mode and the targets, the component states no choice
of the extrude. Another value in it, in the tolerances, or in the constants above charges
`nx/feature.extrude-operand-unread`. The tolerances do not transfer.

`UGS::LIMITS_NON_SYMMETRIC` holds the limit at the start and the one at the end, and
`UGS::LIMITS_SYMMETRIC` holds one. The truth of `UGS::SNAP_TO` is 1 in the limit at the start
and 0 in the other one, and its other fields give the kind with the class:

```text
class                     number  number  byte
UGS::SNAP_TO_distance     0       0       0
UGS::SNAP_TO_thru_all     0       0       0
UGS::SNAP_TO_thru_next    0       9       0
UGS::SNAP_TO_selected     0       5       0 | 1
```

The link of a distance is a row to its expression. The id of a limit through a body is the
`UGS::BREF` of the target of the Boolean. The id of `UGS::SNAP_TO_selected` is a
`UGS::FACE_REFERENCE`, which names the face that ends the extrude (**Names of faces and
edges**).

The link behind `a0 3c 01` is a row to the `UGS::DIRR` of the direction. Without a held object
the direction is fixed. A held `UGS::DIRR_plane_parms` names a `UGS::SKETCH_new_sketch`, the
object of one `SKETCH`, or a `UGS::Solid::Face`. The direction is the normal of it, and is
against the normal where the truth is 1. The normal of a sketch is the product of the two
rows of its `UGS::MATRIX`, and that of a face is the outward one.

Behind the link stands one value, which is `01`, or three. The first two follow the limits at
the start and the end, and the third one is `00`, `01`, or `02`:

```text
start            end              values
distance         next, selected   01 03
all              next             03 02
selected         selected         02 02
distance, all    distance, all    01 01
next             distance         01 01
symmetric                         01 01
```

The values of other pairs are not known. The decoder charges
`nx/feature.extrude-operand-unread` for them, and for a listed pair with other values. The
third value has no known meaning and no loss.

Where the extrude makes a thin wall, `offsets` is a `UGS::LIMITS_NON_SYMMETRIC` of two
distances, the offsets of the wall from the profile, and the fields of `UGS::THICKEN` are
empty and 0. Where the extrude has a taper, the first pair holds a
`UGS::TAPER_SIMPLE_FROM_EDGE` and a row to the expression of its angle.

The decoder states a direction on the sketch of the profile as the normal of the profile, and
one on another sketch or a face by a pick of it. Where the vector is not the normal of the
sketch that its rule names, the vector transfers without the reference. A wall with one
offset of 0 has the other one as its thickness, and its side is not stated. The angle of a
taper transfers as the one toward the end limit. The loss
`feature.extrude-operand-unread` names each operand that is not read, the side of a wall,
the start and the sense of a taper, how the face at a limit is extended, and its offset.

The classes above have these own fields, in the form of §3.4 "**Field lists.**":

```text
class                              signature  own fields
UGS::DIRR_plane_parms              bbdb51d1   id truth
UGS::LIMITS_NON_SYMMETRIC          c75e2e48   held[2]
UGS::LIMITS_SYMMETRIC              a5570547   held
UGS::SNAP_TO                       36f7c941   number x 2 byte truth
UGS::SNAP_TO_distance              3ef8cddf   link number
UGS::SNAP_TO_selected              76bcba38   held link id
UGS::SNAP_TO_thru                  43e75fd2   link id
UGS::THICKEN                       67045dd3   held[] x 2 number
UGS::TAPER                         01ae02d8   number
UGS::EXTRUDE                       e30c0e0a   held[] x 5 number x 2 truth
UGS::LABEL_tag_labels              a04c0687   number[] id
UGS::LABEL_tags_label              c3fc0fb3   id[] number[] held number?
```

**Owned features.** An operation payload lists the features that the operation owns:

```text
ff[9]  objects  objects  inputs  results
objects         00 | 01  length  (record_ref | ff)[length]
inputs          00 | 01  length  { class record_ref ff 80 00 00 number state[15|14] }[length]
results         00 | 01  length  { class record_ref number state[15|14] }[length]
```

The `inputs` are the features that the operation is made from, such as the sketch of a hole
or the coordinate system of that sketch, and the `results` those that it makes. `number` has
the form of a `label`, and each byte of `state` is at most `0f`. Earlier `UGS::CM_FEATURES`
revisions omit the trailing byte and store 14-byte states instead of 15; the decoder uses
14-byte states for a section only when no operation in that section parses a multi-row owned
list at 15 bytes and at least one parses strictly at 14 bytes. Null references can stand
before the `ff[9]`, so the lists are at the one place of the payload where all four read.

**Combined bodies.** A body of the section has a name record, an object that ends with

```text
payload_ref number 01 93 8e 01
```

An operation that joins, cuts or intersects bodies lists them at the start of its
`UGS::ModlUtils::BooleanComponent`:

```text
e0 7f ff ff ff 01 (00|01)  targets  00  tools
targets, tools  00 | 01  length  record_ref[length]
```

Each `record_ref` names the record of a body. An `EXTRUDE` has one target and no tools. An
operation that makes a new body has no targets. The body image of a body-write frame is
the same reference: `00..7f` is relative to the object of the operation. The operation
writes its target again, so the target is the result of the last operation before it that
writes this body. The decoder states a target by that feature, where the section has one
chain and the operation writes one body. `(00|01)` is `combines` of **Operands of an
extrude**.

The first of the `inputs` of a `SKETCH` is the `DATUM_CSYS` on which it lies: the plane of
the sketch is the frame of this coordinate system. The decoder states it as the input of
the plane where the coordinate system is earlier in the history and has the same frame.
A `SKETCH` can also have the projected and intersected curves in it as `inputs`. The
decoder reads no constraint and no dimension of a sketch, and charges
`sketch.constraints-unread`.

**Pattern members.** A `Pattern Feature` payload begins with
`class 00 00 01 00 00 01  length  record_ref[length]`, its seeds. Its `results` are the
`Instance Feature` operations of its instances, and the `results` of these are the copies of
the seeds. The group of a seed, and of a copy, is the operation with all that it owns.

An `Instance Feature` payload states the number of its instance:

```text
class 00 00 01 00  (record_ref | ff)[5]  (00 | u8 (record_ref | ff)[2])
01  length  { class record_ref objects[3] 00 00 }[length]  number  u8[2]  ff[9]
```

The transform row whose `key` is this number less one gives the place of the instance in the
grid of the pattern. The transform lane below states the row and its end.

Where the group of each instance repeats the operations of the seeds (as a multiset of
operation labels, since owned helper operations such as `EXTRACT_FACE` and
`EXTRACT_STRING` may appear in a different chain order), and the groups follow
the pattern in the operation chain, the pattern states the group of the seeds as its seeds and
the group of each instance as a member at its place. An `Instance Feature` then creates no
neutral feature. Otherwise the pattern states the seeds of its list, and its instances stay
implicit.

A `Mirror Feature` payload begins with
`class 00 00 01 00 00 01  length  record_ref[length]  01  length  record_ref[length]`,
where the second seed list repeats the first. When both lists match and its
`results` hold one `Instance Feature`, that `Instance Feature` is the single
reflected member at index `[1]`; the same group and chain rules govern whether
it creates no neutral feature.

When a seed of a `Pattern Feature` is a `Mirror Feature` that has already resolved,
its mirrored copies are already expanded into `originals`, and the outer pattern's
instances may list those flattened copies without the nested `Mirror Feature` wrapper.
The decoder accepts that flattened match only when the nested mirror has already
resolved, no member contains a `Mirror Feature` copy label, and removing those
resolved mirror wrappers leaves a multiset matching every member.

When a `Pattern Feature` or `Mirror Feature` has non-empty seeds and members, every
seed resolves to a feature, `originals` contains no `IDENTICAL INSTANCE OUTPUT`,
every member has a valid instance index for its layout and non-empty `Instance Feature`
entries, and each member owns exactly one unique `IDENTICAL INSTANCE OUTPUT` per seed
(and no other owned feature), the decoder absorbs those `Instance Feature` and
`IDENTICAL INSTANCE OUTPUT` records into the owning pattern or mirror while keeping
its instances implicit with its exact seeds and layout.

The feature-history state block follows the operation records. Its object-index
token is one byte for `00..7f`, `80..8f` plus one low byte for
`(prefix-80)*256+low`, `90` plus big-endian `u16`, `a0..af` plus big-endian
`u16` for a 20-bit value, `f1` plus big-endian `u16` for an extended value,
or `ff` for null. A tagged state value is a number in the form of a field (§3.4) that
takes three bytes or more: `a0..bf`, `c0..df`, `e0`, or `ff` and the bytes after it. The
reader does not take the forms of one and two bytes, which are not distinct from the tokens
beside it. The decoded value is the 32-bit word of the two's complement. Every token
retains its marker, decoded value, exact bytes, and source offset.

The state journal consists of one or more groups opened by `04, selector[2], 00` with an
optional additional `00`: the last user name of a chain of entries (§3.4), where the
selector is `05 n`, or `03 02` with the additional `00`. Each row is
`e0, timestamp:u32 BE, tagged_value, schema_id, ordinal, closing_number`, the entry of one
save. The ordinal and the closing number are shorts. `schema_id` is the last object id. The ordinal is the save number, and so are the two numbers of
a state-counter row. The save numbers of a journal rise. The duplicated local ordinal at
the end of an operation record is a save number too. It belongs to the next object of the
section and not to the operation (**Externalized record boundaries**), and an equal pair
says that this object did not change after the save that made it. An operation joins the
journal row of the last save that changed it by the two save numbers at the start of its
own object, the object of the section that holds its header and no other. Where that
object is not known, the operation joins no row.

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
`05, row_kind:u8, object_index, introduced_state, modified_state, 4e`.
Modern row kinds are `01` and `02`. `object_index` is the object id and
`introduced_state` and `modified_state` are the two save numbers of a row (§3.4).
The map retains every row and its exact trailing bytes. A section
without the field-declared group table may carry message records directly before
this map. The state block does not assign feature suppression: a status code, a
group endpoint or an empty collection does not state it.

An audit-trail record area in an `audit_trail` or `assembly` OM section follows the
record-area product header and its `41 00` marker. An audit row is the entry of one save
(§3.4), like a row of the state journal:
`[04 05 selector:u8 00], e0, timestamp:u32 BE, tagged_value, last_object_id, ordinal, closing_number`.
The last object id has the form of an object id. The ordinal, which is the save number,
and the closing number are shorts (§3.4). The optional selector envelope opens a group of
rows and is admitted only in the shown four-byte form. A user name in another form is no
part of the row. The timestamp marker is `e0`; the tagged value uses the state-value forms
above. After the first row, only items (§3.4) stand between two rows, and the first other
bytes end the trail. Audit rows are retained in source order with strictly increasing
ordinals, exact row bytes, and the offset of each row. This grammar does not assign event
or feature-suppression meaning to a row.

A `SKETCH` operation carries one ordered counted-reference field beginning `01 00, nonempty:u8`. When `nonempty` is one, `declared_count:u8` follows and is nonzero, followed by `declared_count - 1` contiguous indices. When `nonempty` is zero, the declared count is zero and no leading indices follow. The field then contains `00 00`, one terminal index, and `01 00 00 00`. Each index uses a canonical width marker: `f0, value:u8` represents `0..255`, while `f1, value:u16 BE` represents `256..65535`. Each reference retains the exact two- or three-byte index token and its width-marker offset. The indices address offset-only OM data blocks; resolution is retained only when one indexed store contains the addressed block.

Cross-section projection from `feature_history` into the `model` and `expressions` OM sections uses three framing structures:

- **Extended `feature_history` external-object link table.** At the end of a `feature_history` OM section (immediately before the 16-byte section trailer ending in `c0 d1 f1 ed`), a contiguous sequence of rows `05, section_kind:u8, object_id, introduced, modified, 4e` maps each zero-based `f0`/`f1` feature reference index to `(section_kind, object_id)`. `section_kind` is `01` or `02`; `object_id` uses the 1..4-byte state-index encoding (`01..7f`, `80..8f lo`, `90|f1 hi lo`, `a0..af hi lo`, `c0..df b1 b2 b3`). The one-byte form is the id plus one, so it holds the ids 0 to 126, and the longer forms start at 127; `introduced` and `modified` are the two save numbers of a row (§3.4).
- **`model` OM section indexed object table.** Inside a framed `OM` section (`ff ff ff ff 00 00 00 00, payload_len:u32 BE, "OM"`), the table is the end of the array of places of §3.4: `00 00 00 00`, one place for each object in ascending order, `count:u32 LE`, and `object_ids[count]:u32 LE`. An object starts at its place, with its two save numbers (§3.4), and ends at the next place. The table holds more places than object IDs, because the classes of the layout caches do not have `UGS::OM::TaggedObject` among their bases: there is one `UGS::LAYOUT_layout_cache` for each layout with a cache, and one `UGS::LAYOUT_view_cache` for each view in it. A part whose drawing is open has a cache for each view of the sheet. An object reference selects a place, also behind the last object ID. The first object without an object ID is a layout cache. The reader finds it as the first cache that a layout lists (**Named views**) and knows the object IDs of the objects before it only: a join by the object ID of a later object does not resolve.
- **`expressions` OM section indexed object table.** Inside a framed `OM` section declaring `UGS::EXP_expression`, the index table has the same structure, and the number of places can equal `count`. The forms below follow the two save numbers of the object. Named expressions begin `04, len:u8, name[len-2], 00` and carry either a direct numeric literal formula `04, len:u8, text[len-2], 00` or an evaluated OM scalar after `ff 00 (0a|0b) 00*10 11 <number> <b1> <b2> (01 00 | <number> 01 [00])` before `ff`, `00 00 ff`, or `f0 00`; unnamed constant scalar expressions begin `00 00 ff 00 00 21 01 01 01`, followed by `01 01 00` or `41 01`, one OM scalar, and a terminating `ff` (with optional zero padding).

Inside `model`-section objects, whose fields have the types of §3.4:

- **Head of an object.** After its two save numbers, an object with a type number has a link to the next object of its type, the optional values, and the shorts `type`, `subtype`, `state`, and use count. A `state` of 3 is an object that the part has now.
- **Self-delimiting OM scalars** encode exact one-byte constants `00`/`80` (`±0.0`), `01`/`81` (`±1.0`), `02`/`82` (`±2.0`), `03`/`83` (`±0.5`), and `04`/`84` (`±0.25`); eight-byte shifted binary64 values with lead byte `20..3f` or `a0..bf` (`raw[0] = b0 + 0x10`, big-endian IEEE-754 binary64 multiplied by `0.25`); and four-byte values with lead byte `40..5f` or `c0..df` in the four-byte pattern-atom expansion: `b0 b1 b2 b3` states the big-endian binary64 `(b0 - 0x10) b1 b2 b2 b2 b2 b2 b3`, multiplied by `0.25`. `4f f9 99 9a` is `0.4`. Non-finite values are rejected.
- **Intra-section object references** at object index `self_idx` encode `ff` as null, `00..7f` as relative index `self_idx + (b0 - 0x40)`, `80..8f lo` as `((b0 - 0x80) << 8) | lo`, `90..9f hi lo` as `((b0 - 0x90) << 16) | (hi << 8) | lo`, and `a0..af hi lo` as `((b0 - 0xa0) << 16) | (hi << 8) | lo`.
- **`UGS::MATRIX`** contains `00 38 01, (03|07), refcount:short` (optionally preceded by an object-header prefix) followed by six OM scalars `(ux, uy, uz, vx, vy, vz)` with `w = u × v`, admitted only when `u` and `v` are unit-length and mutually orthogonal.
- **`UGS::CSYS`** carries `e0 40 01 00 61, model_ref` (`UGS::MATRIX`) and `cc 04 00 20 01 04` followed by three OM scalars `(ox, oy, oz)` stating an orthonormal `FrameValue`.
- **`UGS::DIRR`** carries `80 d9 01 03 01 c0, b1:u8, 00 00, b2:u8, (01|02) 00, (01|03)` followed by three unit-length OM scalars `(dx, dy, dz)`.
- **`UGS::AXIS`** carries `80 f1 01 03 01 c0, b1:u8, 00 00, b2:u8, 01 00, (01|03)` followed by six OM scalars `(ox, oy, oz, dx, dy, dz)` with unit-length `(dx, dy, dz)`.
- **Model sketch objects.** A `SKETCH` operation's terminal reference resolves through the external-object link table to a `UGS::SKETCH_new_sketch` object carrying an optional ASCII name (an own string of §3.4) and a reference `cc 01 0a 01, model_ref` to `UGS::CS2_permanent_cs`. The `UGS::CS2_permanent_cs` object stores its plane basis at `e0 40 01 00 61, model_ref` (`UGS::MATRIX`), its 3D origin at `2d fb 7c df d9 d7 bd bb` followed by three OM scalars, its excluded reference-entity list at `cc 01 15 e1 01, n:number, model_ref[n]`, and its geometry-entity list at `e0 1c 01 16 a1 01, n:number, model_ref[n]`. Non-reference geometry entities carry an embedded `<tag> (01|03|04) <attr:short> 01 c0 ... <color:short> <layer:short>` body (`attr` is 2, 3, or 6, or from 128 on for included curves): `tag = 03` (`POINT`, flags `00 (01|03)`, three 3D scalars), `tag = 04` (`Line`, flags `00 (01|03) 00`, six 3D endpoint scalars), and `tag = 06` (`ARC`, flags `00 (01|03) 00`, six scalars `(cx, cy, cz, radius, start_angle, end_angle)` plus a trailing `UGS::MATRIX` reference whose local frame transforms `(cx, cy, cz)` and `(start_angle, end_angle)` into 3D). Elliptic sketch curves carry `e0 40 01 00 61, model_ref` (`UGS::MATRIX`) and `cc 04 00 20 01 0e` followed by 13 OM scalars `(start_angle, end_angle, cz, sx, sy, ex, ey, cx, cy, semi_major, semi_minor, sin_rot, cos_rot)` verified against the start and end points `(sx, sy)` and `(ex, ey)`. Polynomial B-spline sketch curves carry `a3 35 60 01 04, num_poles:number, order:number, (03|05|07|08)` (clamped piecewise-polynomial form `03`, open form `05`, piecewise-linear form `07`, or closed/periodic form `08`), knots at `cc 04 35 80 01, n:number`, and homogeneous unit-weight poles at `cc 10 35 c0 01, n:number`. Entities are projected onto the sketch plane as `Free` planar curves (`SketchOrigin::Stored`) only when they lie on the sketch plane within tolerance, have positive length or radius, and (for arcs and ellipses) have a normal parallel to the sketch normal; arcs and ellipses whose local normal opposes the sketch normal reverse their projected angles so the neutral curve remains counterclockwise, full `2π` circular sweeps emit `Circle`, and full `2π` elliptic sweeps omit `range`. Point, line, and arc entities whose header carries `attr = 03` and flag byte `10` at `01 c0 <class:u8> <flag:u8>` represent external reference geometry (extracted edges, datum curves, or external curves); when such an entity lies off the sketch plane (with a parallel normal for arcs), it is excluded rather than charged as an unprojected planar curve, while in-plane ones still project. When `SKETCH_GEOM_ENTITIES_MARKER` is decoded cleanly and every non-reference entity projects (including a genuinely empty sketch whose geometry list contains only reference entities), no `nx/sketch.design-unprojected` loss is charged.
- **Model sketch constraints and dimensions.** Immediately after its geometry-entity list, `UGS::CS2_permanent_cs` stores a counted constraint list anchored at `e0 18 01 10 81 01, n:number, model_ref[n]`. A `model_ref` is an **Intra-section object reference** as above. Each referenced `UGS::CS2_constraint` or `UGS::CS2_dim_constraint` carries entity references at `c4 01 0a 81 01, n:number, model_ref[n]` (or a single reference at `c4 01 0a 81, model_ref`), either before or immediately after the owning-sketch reference at `e0 38 01 10 81, model_ref`, an optional dimension reference at `c4 01 0a 61, model_ref` (present on `UGS::CS2_dim_constraint`), and a class version header `04 01 c0 (40|43|45)` within nine bytes of the preceding field. Geometric constraints follow the version header with `00 00 01 (01|02) 00 00 01 01`, `00 00 03 01 00 00 01 01`, `00 00 03 (01|02|06) 00 00 01`, `04 00 65, short, 00 00 01`, or `04 00 80 d8, short, 00 00 01 [01]` and a two-byte `(type, subtype)` code: `(0x0a, 0x01)` and `(0x07, 0x01)` are internal endpoint and arc-center vertex bindings; `(0x15, 0x01)` is an internal three-vertex curve binding when all three vertices share one owning curve binding; `(0x0a, 0x0c)` relates two distinct resolved vertices (`Coincident`); `(0x0a, 0x0f)` places a resolved vertex on a non-reference line or circular curve (`Coincident`); `(0x07, 0x0d)` relates two distinct circular curves whose centers coincide within tolerance (`Concentric`); `(0x13, 0x01)` locks a single entity (internal when it has an empty entity list `c4 01 0a 81 01` immediately before `e0 38 01 10 81`, or targets a reference entity or a single-owner `CS2_vertex` linked via `e0 2c 01 17 21 <ref_entity>` without list-form `01` headers or conflicting non-reference curve bindings, otherwise `Fixed` on a geometry entity or resolved vertex); `(0x13, 0x02)` locks a reference entity; `(0x05, 0x03)` and `(0x05, 0x04)` constrain a sketch line against a reference axis aligned with the sketch `x` or `y` axis (`Horizontal` / `Vertical`); `(0x05, 0x05)`, `(0x06, 0x06)`, and `(0x0a, 0x07)` relate two distinct sketch lines (`Parallel`, `Perpendicular`, `Collinear`); `(0x0b, 0x11)` relates two distinct sketch curves (`Tangent`); `(0x11, 0x09)` relates two distinct lines or two distinct circular curves (`Equal`); `(0x15, 0x10)` relates three distinct resolved vertices `[a, b, c]` with equal distances `|a - c| == |b - c|` (`EqualDistance`, covering both midpoint and perpendicular-bisector cases); `(0x16, 0x08)` relates two pairs of resolved vertices `[a, b]` and `[c, d]` with equal distances `|a - b| == |c - d|` (`EqualDistance`); and `(0x0c, 0x1d)` relates two distinct resolved vertices `[a, b]` symmetric about a line entity or aligned reference axis (`Symmetric`). Entity-list-free mirror records under `04 00 80 d8 02 00 00 01 01 27 2a 00 00 00 01 00` or `04 00 65 02 00 00 01 27 2a 00 00 00 01 00` with two zero `om_scalar` values, equal-length paired reference lists `01, n:number, model_ref[n]` separated by `01 02, model_ref`, a matching flag list `01, n:number, u8[n]` with each byte in `{0x00, 0x01}`, and a mirror axis line or aligned reference axis framed by `01 01 ff ff 00 00 ff 00 ff 00 ff, axis_ref, 03 02` or `01 01 ff ff 00 ff 00 ff ff, axis_ref, 03 02` emit one `Symmetric` constraint per distinct resolved pair after every pair (including self-symmetric pairs verified and skipped) satisfies symmetry within part tolerances. Entity-list-free non-zero-pitch 1D pattern records under the same `(0x27, 0x2a)` prefixes carry `pitch1:om_scalar`, `pitch2:om_scalar` (zero for 1D), a seed reference list `01, n:number, model_ref[n]`, and an instance list `01, inst_count:number` whose entries contain a metadata reference, equal-length entity reference list, equal-length flag list with bytes in `{0x00, 0x01}`, two step bytes `(idx_a, idx_b)`, and separator `ff ff 00 00` (`04 00 80 d8 02`) or `ff ff 00` (`04 00 65 02`); records verified by rigid 2D circular rotation about an existing frame origin, point, or resolved vertex center, or by 1D linear translation matching `|pitch1|`, emit `SketchRelation::Pattern`. Auxiliary `(0x28, 0x01)` records carrying `00 00 01 01`, `00 00 03 01`, or `04 00 80 d8 01 00 00 01 01`, one finite `om_scalar`, `00 01 [01] 28 01 00 00 01 00 00`, and a non-null `model_ref` are internal when the same sketch holds a parsed non-zero-pitch `(0x27, 0x2a)` pattern record. Entity-list-free `(0x23, 0x26)` offset records under `04 00 80 d8 02, s1:om_scalar, 00 01 01 23 26 00 00 00 01 00, s2:om_scalar, tol:om_scalar` or `04 00 65 02, s1:om_scalar, 00 01 23 26 00 00 00 01 00, s2:om_scalar, tol:om_scalar` with equal non-zero `s1` and `s2` encode a source chain, separator `01 01 <byte>`, and a result chain explicitly naming each source entity reference; pairs verified against solved parallel-line or concentric-circle/arc geometry at distance `|s1|` within linear tolerance emit `SketchRelation::Offset`, split by left-normal sign when opposite signs occur in one record. Bound CS2 vertex objects carry optional 3D world coordinates at `(03|04) 01 c0 (40|43|45) (00|04) 00, schema:short, 01, x:om_scalar, y:om_scalar, z:om_scalar` (scaled to millimetres and projected onto the sketch plane within planarity tolerance). A single-owner `CS2_vertex` linked exclusively to a reference entity whose projected 3D coordinates lie at `(0, 0)` within linear tolerance resolves to `Frame::Origin` in `Distance` dimensions (`(0x01, 0x01)` tags `0x16`/`0x17`, and `(0x01, 0x03)` tags `0x14`/`0x15`). When a `(0x07, 0x01)` binding targets a circle or arc, the vertex resolves to its `Center` role; when a `(0x0a, 0x01)` binding targets a line or open arc, the vertex resolves to `Start` or `End` when its projected position uniquely matches one endpoint within linear tolerance (applying a rigid 2D transform inferred from a bound line only when it matches every bound vertex on the sketch). Helper point entities are emitted only for vertices referenced by at least one decoded constraint. Single-vertex `UGS::CS2_vertex` objects bidirectionally linked to a projected non-reference `Point` entity (`cc 01 17 21 <vertex_ref>` on the point and `e0 2c 01 17 21 <point_ref>` on the vertex, skipping list-form `01` headers) resolve directly to that owning `Point` entity without emitting a duplicate helper point. Dimensional constraints follow the version header with `00 00 80 d8 01, raw_value:om_scalar, flag0:u8, flag1:u8, type:u8, subtype:u8` (inline active scalar; signed distance scalars are checked by magnitude against solved sketch geometry and emitted as non-negative lengths) or with alternate prefixes `00 00 03 01`, `00 00 65 01`, or `04 00 65, short` followed by `initial_value:om_scalar, flag0:u8, flag1:u8, type:u8, subtype:u8` (whose active scalar is read from the linked dimension object referenced at `c4 01 0a 61`, immediately after a unique occurrence of `01 01 00 00 01 01 01 00 00 00`): `(0x01, 0x08)` / `(0x08, 0x12)` and `(0x01, 0x09)` / `(0x09, 0x13)` state a circular curve's `Radial` radius or diameter in part length units (scaled to millimetres); `(0x01, 0x04)` / `(0x04, 0x18)` state an `Angle` in degrees (converted to radians) between two distinct sketch lines or between a sketch line and a reference line aligned with the sketch `x` or `y` axis (`Frame::XAxis` / `Frame::YAxis`); `(0x01, 0x16)` (or `(0x01, 0x01)` followed by tag `0x16`) states aligned point-to-point `Distance`; `(0x01, 0x17)` (or `(0x01, 0x01)` followed by tag `0x17`) states aligned line-to-entity `Distance`; and `(0x03, 0x14)` / `(0x03, 0x15)` (or `(0x01, 0x03)` followed by tag `0x14` / `0x15`) state `Horizontal` / `Vertical` point-to-point `Distance` against a verified `x` / `y` reference line in `refs[2]`. Every decoded `Coincident`, `Concentric`, `EqualDistance`, and `Distance` constraint — and every alternate-prefix `Radial`, `Angle`, and `Distance` dimension — is checked against the solved sketch geometry within part tolerances before emission. Unresolved constraint codes and records whose linked dimension-object value marker is missing or repeated remain unread and are charged via `nx/sketch.constraints-unread`.
- **Model section and sketch-profile links.** A `UGS::SECTION_section` object (`00 72 01 c0 20 02 01 c0 <attr:u8> 04 00 80 86 02` behind its two save numbers and the link of its head, four tolerance OM scalars, `01 01`, `n:number`, `chain_ref[n]`) references chain objects with the same 14-byte header, `01, row_count:number`, and five `model_ref` entries per row followed by `03 00`. Slot 4 names the curve that the row puts into the profile. Rows with null slots 2 and 3 carry an optional `<start:om_scalar> <end:om_scalar> 00` parameter interval and name the source sketch curve in slot 1. The interval is absent where the five entries and the `03 00` of the next row follow. Other rows carry `<start:om_scalar> <end:om_scalar> 00` and name in slots 2 and 3 the source sketch curves of the next and the previous curve of the loop, which trim this one; so the source of the curve itself is slot 2 of the previous row and slot 3 of the next. A smart collector object may also carry a direct owner link `01 00 01 af ff df 01 01, model_ref` to `UGS::SKETCH_new_sketch`. When every resolved sketch curve and owner link belongs to a single earlier `SKETCH` feature in the timeline, `EXTRUDE` and revolved `SWP104` operations bind `profile` to `PickTarget::Sketch`. An `EXTRUDE` whose label table (**Extrude labels**) names fewer curves than the sketch has binds `profile` to these curves.
- **Model datum geometry.** Resolved datum geometry is projected onto neutral `Datum` constructions. The construction inputs are those of **Inputs of a coordinate system** and **Inputs of a datum plane**, and `Unread` for the other datums:
  - `DATUM_CSYS` checks slots 0 and 1 for a `UGS::CSYS` object first, and otherwise resolves slots 2, 3, and 4 to three `DatumAxis` objects (`cc 04 00 20 01 07`, six OM scalars `(start, end)`, `80 c4`, with `origin = start` and `direction = normalize(end - start)`) verified to share an origin and form a right-handed orthonormal `FrameValue`.
  - `DATUM_PLANE` (reference immediately preceding `<byte> c0 1f ff (ff|fd) 01 00 00` or between `a1 ff fd 00 00` and `<byte> a1 ff fd 01 00 00`) and `EXTRACT_DATUM_PLANE` (reference at payload offset 27 after the 26-byte prefix with `01` at offset 12, or at payload offset 25 with `00` at offset 12 and `00 00` at offset 23..25, before `01 00 00 ff ff ff ff ff`) resolve to a `DatumPlane` object (`cc 04 00 20 01 (13|07)`, six OM scalars `(origin, normal)`, not followed by `80 c4`) plus its stored `e0 40 01 00 61, model_ref` (`UGS::MATRIX`) providing an orthonormal in-plane `x_axis` (`PlaneValue`).
  - `DATUM_AXIS` and `EXTRACT_DATUM_AXIS` resolve via the same payload reference positions to `DatumAxis` (`AxisValue`).
  - `POINT` (reference at payload offset 7 after `<control:u8> 00 00 01 00 00 00` and before `00 ff*9`) resolves to a `UGS::POINT` object (`FinitePoint3`).
- **Named views.**
  - The main object of the section (§3.4) is the `UGS::RM_part`. It holds, after its save numbers, a list of links `head[n]`, a list of held `UGS::RM_creation_display_data` (three numbers, two shorts, and one byte each), three links, and a list of numbers `type[n]`. `head[i]` is the first object of type `type[i]`, and the link in the head of each object leads to the next one of the type, up to a null link. Type 60 is `UGS::VIEW_base`, and type 61 is `UGS::LAYOUT_base` with `UGS::LAYOUT_canned`.
  - The optional values are a chain of held objects. Each one holds the next one as its first field, so the class ordinals of the chain stand first, then `00`, and then the other fields of the objects, the last object first. A `UGS::OM::OptPointerValue` has a link of the row form, whose number is the ordinal of a member, and a chain of record areas in the same form. The fields of a record area are a number that identifies it, and its value: a link (`UGS::RM_one_link_record_area`), a list of links (`UGS::RM_link_record_area`), a number, a list of numbers or of reals (`UGS::RM_one_int_record_area`, `UGS::RM_int_record_area`, `UGS::RM_double_record_area`), or a held object (`UGS::RM_one_complex_record_area`). The area `70166` (hexadecimal) holds a `UGS::NAMREC`, a string with the name and a number. The area `40010061` (hexadecimal) links to the `UGS::MATRIX` of the view.
  - After its head, a view holds a number with the line font and width, the shorts color and layer, and the reals `origin[3]`, `box[6]`, and `scale`. The matrix gives the directions to the right (`u`), up (`v`), and to the viewer (`w`). The view coordinates of the point `p` are `(u · p, v · p, w · p) + origin`, in the length unit of the part. The box is `-x, x, -y, y, -z, z` in these coordinates. Thus the view shows the height `2y`, and the point with the view coordinates zero is at its center.
  - Subtype 7 is a model view, and subtype 17 is a section view, which has a cutting plane. Whether a view of subtype 7 has one is open (OM-6547). The views of drawing sheets have other subtypes, such as 2 and 10.
  - A layout holds, after its head, a list of held `UGS::LAYOUT_member_view` (four reals and a link to a view), a list of links to `UGS::LAYOUT_layout_cache`, a link to its work view, a short, and one byte, which is 1 for the layout of the drawing sheets and else 0. The layout on the display has a cache. The cache holds a link to the set of its view caches and a link to the view that the display showed at the save. This view can differ from the views that the layout lists. `/Root/images/preview` is an image of it.
  - Each model view and each section view transfers as a saved view with a camera. The view of the cache is the home view. A view object whose `state` is not 3 is no view of the part and has no loss. Charges: `view.not-transferred` for a view object of another form and for a view of another subtype, such as that of a drawing sheet, `view.section-not-transferred` for the plane of a section view, `view.section-absent-assumed` for the views of subtype 7, which transfer as not cut, `view.projection-assumed` for the projection of each camera (OM-6547), and `view.length-unit-assumed` where the length expressions of the part do not state one unit.
- **Materials.** A `UGS::PHYS_material` of the `model` section has the type 136 in the list of first objects of the part record. Its head is that of a view (**Named views**). The area `70166` (hexadecimal) holds its name, and the area `280178a1` (hexadecimal) the link to the `UGS::Solid::Body` that has the material, or the list of these links. Each of these bodies has an area `80178a1` (hexadecimal) with the link back. After the head stand a string with the file name of the library, which is empty for a material that was made in the part, and a link to the `UGS::Part::PropTableEntity::PropTable` with its values. The body record (§7.2) in the object of the body names its image. A material transfers as a physical material with its name, the library as its attribute `library`, and one mass record for each emitted body with the material. The bodies of a shared stream have a material only when all of them have the same one. A material or a body object whose state is not 3 is none of the part and has no loss. Charges: `material.not-transferred` for a record or a list that does not read and for a part with two sections that declare materials, `material.body-unresolved` for a link that gives no body its material, and `material.values-not-transferred` for the values (OM-6585A).
- **Occurrences.** The segment of type 6 holds the occurrences of the part and of its components.
  - Its main object is the `UGS::OCC_part`: the two save numbers, the link to the first `UGS::OCC::BasicInstance`, the link to the first `UGS::OCC_part_occurrence`, an empty list, two links, three empty lists, a link, and the link to a `UGS::PART_family_instance`.
  - After its save numbers, an occurrence holds the link to the next one and optional values. Then follow `40 02 04 01` (type 63, subtype 1, state 3, and a zero), a number, two shorts, and a matrix of 16 reals in row order. The other fields are the links to the first occurrence below and to the next one beside, an empty list, a link, the link to the occurrence above, `00` or a held object of one number, two links, a text, the link to its instance, two links, a number, the link to an override, a short, and two bytes. One form of the class has one link more, between the text and the instance.
  - The first occurrence of the tree is the part itself. It has no occurrence above and no instance. The instance of an occurrence directly below it is an object of the same section, which holds the placement frame (§2.3). The instance of a deeper occurrence is a link row, because the file of the component above holds it.
  - The last two bytes state whether the component is suppressed: `01 01` for suppressed, and `00 00` for not suppressed. They give the state at the last save, also where an arrangement states it.
  - A `UGS::Assy::Core::BasicInstanceOverride` records that this part changes an instance below one of its components. It holds, after its save numbers, two matrices of 16 reals and a list of links that leads to the instance, the innermost first. The last link names the instance in this section, and the links before it are rows. A suppressed occurrence with an override is suppressed by this part.
  - The state of a component transfers to its neutral occurrence. An instance that the override suppresses transfers as a nested override of that occurrence. Its steps are the object ids of the instances in their own files, because the document does not hold these occurrences. Charges: `assembly.suppression-unread` for occurrences that do not read, for a placed component without one state, and for a part with two sections of occurrences, and `assembly.override-not-transferred` for an override of another kind or with another path, and for a deeper occurrence that is suppressed without an override (OM-6585D).
  - A `UGS::PART_family_instance` states that the part was made from a part family. It holds two numbers and two rows. The first row leads to the `UGS::PART_family` of the family part. The section of a row counts the entries of the `EXTREFSTREAM` record whose ID is that of the segment, from 1, and slot zero of the entry names the file (§9.1). The family part transfers as an external product definition from which the root definition is generated. Charges: `part.family-row-not-transferred` for the row of the family (OM-6585C), and `part.family-link-unread` where the link or the file name does not read, or where the header record (§2) has the mark and the section has no link.
- **Feature construction operands.** Cross-section `ExtLinkTable` joins into `model` and `expressions` project typed operands onto core feature definitions while retaining unprojected selections as `Unread` (scaling raw OM coordinate triples from part length units to millimetres when all declared length expressions use inches; this holds for every position, radius and spline pole of a `model` object, with sketches and datums included):
  - **`UGS::ModlUtils::BooleanComponent`** (`e0 7f ff ff ff 01 ... <mode:u8> 01 00 00 01 00 (00|01) 01 00`) maps mode `01` (without target marker) to `NewBody` and modes `02`, `03`, `04` (with target marker `01 01 02` or `00 01 02`) to `Join`, `Cut`, and `Intersect`.
  - **`EXTRUDE`** decodes limits at payload offset 21 (`00 03 00, limits_cls:u8`), handling `UGS::LIMITS_SYMMETRIC` (single `UGS::SNAP_TO_distance` expression before `00 00 (01|02)`, mapped to symmetric total span) and `UGS::LIMITS_NON_SYMMETRIC` (start side `01` and end side `00` items of `UGS::SNAP_TO_distance`, `UGS::SNAP_TO_thru_all`, `UGS::SNAP_TO_thru_next`, or `UGS::SNAP_TO_selected` before `00 00 (01|02)` or a repeated limits block), an extrusion direction `UGS::DIRR` that the first reference behind the bytes `a0 3c 01` names (falling back to a unique `UGS::DIRR` in the payload), Boolean mode, and owning sketch profile. `UGS::SNAP_TO_selected` uses either `<cls> 03 03 00 <side> 00 (ff | <offset_exp_ref>) <compact_u15>` or `<cls> 01 06 (00|01) 00 00 ff <compact_u15>`, mapping to `Limit::ToGeometry` with no offset (because the stored offset reference does not distinguish a normal offset from a translation along the extrusion direction). **Operands of an extrude** states what the direction and the second form of this limit refer to.
  - **`SWP104`** distinguishes revolved features (`(01|81) 00 00 00, start_angle_ref, end_angle_ref, ff ff ff, axis_ref` resolving to a `UGS::AXIS` and angle expressions, plus Boolean mode and owning sketch profile, emitted as `Revolve`) from tube features (`UGS::SWEEP_cable_parms` carrying outer and optional inner diameter expressions plus Boolean mode, emitted as `Sweep` with a generated circular section).
  - **`BLEND`** decodes a unique constant rolling-ball radius expression preceding `ff 01 01 00 00 00 00 00` and a shifted binary64 tolerance, or in the legacy edge-blend form `00 00 01 02 <collector_ref> 01 02 <rad_ref> 00 ff ff 00 01 02 <cls> ff ff 00 01 01 01 00 00 ff 01 03 01 02`.
  - **`CHAMFER`** decodes the three nullable expression slots after `<cls> 00 00 01 00 <tol:8> 01 02 <collector> 01 02 <chain_cls>` or the legacy `<cls> 00 00 01 00 <tol:8> <15 om_scalars> <d1> <d2> <angle> ff` form as symmetric, asymmetric, or offset-and-angle.
  - **`SHELL`** decodes the wall-thickness expression following `<cls> 00 00 01 00 <tol:8>` and six OM scalars before `ff ff`.
  - **`DRAFT`** decodes a unique slope-angle expression, `UGS::DIRR` pull direction, and `DatumPlane` neutral plane.
  - **`Mirror Feature`** decodes a unique `DatumPlane` mirror plane, or falls back to the inline 3×4 Householder reflection matrix `[M | t]` encoded as twelve OM scalars between `ff 06 ff ff ff ff 01 ff 00 00 01 02 <matrix_cls>` and `00 00 00 01 01 03 02 01 01 00 00 ff`. The normal `n` is extracted from the largest-norm row of `M - I` and verified to satisfy `M = I - 2 n n^T`, `det(M) = -1`, and `t = 2 (n · p0) n`, giving a plane origin `0.5 * (t · n) * n` scaled from part length units to millimetres and an arbitrary orthonormal in-plane `x_axis`.
  - **`CYLINDER`** decodes eight consecutive expression references (six unnamed constant scalars for origin and unit axis, plus named diameter and height expressions).
  - **`SPHERE`** decodes `<cls> 00 00 01 00 01 00 00 01 01 00 00 <cx> <cy> <cz> <diameter_exp> ff` as center point and diameter expression.
  - **`BLOCK`** decodes the 18-expression layout `<cls> 00 00 01 00 00 <origin:3> <size:3> <corners:6> <x_axis:3> <y_axis:3>` as orthonormal `FrameValue` placement and three length expressions.
  - **`THICKEN_SHEET`** decodes the first and second offset expressions after `00 00 01 00 <om_scalar>`; when one offset is zero and the other is nonzero, the nonzero offset states one-side wall thickness (`Outside` when positive, `Inside` with negated dimension when negative).
  - **`SIMPLE HOLE`**, **`HOLE PACKAGE`**, **`CBORE_HOLE`**, and **`CSUNK_HOLE`** anchor at `ff (01|02) 02 <ext_code: 01..06> 01 00 00 01 00` followed by six nullable placement/direction constant-scalar slots (or `UGS::POINT` objects referenced before the anchor in a `HOLE PACKAGE` header) and dimension expressions: blind holes (`ext_code = 1`) carry three references `(diameter, depth, tip_angle)` for simple bores or five references `(diameter, head_diameter, depth, head_second, tip_angle)` for counterbored/countersunk bores; non-blind holes (`ext_code = 3|4` through, mapped to `Limit::ThroughAll`; `ext_code = 2` until-selected, mapped to `Limit::ToGeometry` with an unread target and no offset) replace depth with a compact tag. The quantity of `head_second` disambiguates counterbore depth (length) from countersink included angle (angle), and blind tip angle maps `0` to `HoleBottom::Flat` and `(0, π)` to `HoleBottom::DrillPoint`.
  - **`Pattern Feature`** and **`Pattern Geometry`** decode linear patterns (two `<cls> <count_exp> ff 00 [ff] (01|02) <pitch_exp> <span_exp>` runs followed by `ff <cls> <angle_exp> <ref_dir> ff 00 00 01 <dir1> (<dir2>|ff)`) into `PatternLayout::Linear` and circular patterns (`<cls> <count_exp> ff 00 [ff] (01|02) <pitch_angle_exp> <rad_aux> <span_angle_exp> 01`, radial run, and `ff <cls> <offset_angle> <ref_dir> ff 00 [00] <axis_ref>`) into `PatternLayout::Circular`, reading integer counts from `UGS::EXP_expression` scalars and binding pitch expressions with `PatternSeeds::Features` or `PatternSeeds::Bodies`.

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
distinct and every tool addresses a distinct block in that store. Otherwise the
tools retain the complete ordered native object-index selection. Mixed or ambiguous segment/offset namespaces retain both complete
native selections atomically. The body clauses do not assign which side is
retained, so the neutral retained side is unresolved.

A `DELETE` operation with a primary-body field projects as a neutral
delete-selected-bodies feature. The field identifies the selected body, not an
output. A uniquely bound body image resolves the selection; an ambiguous body
binding retains the native selection. Without the primary-body field, the
record does not identify a body target; §2 states which of these records is the
stand-in of the part, and the others remain native operations.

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

An `EXTRUDE` operation projects as a neutral extrusion. Exactly one complete construction profile supplies its native profile identity; no complete profile or simultaneous branch-`11` and structured-`32` profiles leave the profile unresolved. A nonempty complete transferred output set containing only solid bodies selects solid construction; one containing only sheet bodies selects sheet construction. An empty, incomplete, mixed, wire, or general output set leaves the solid selection unresolved. When the primary body has no preceding writer, resolves to exactly one transferred solid or sheet output, and the extrusion is its first writer, the Boolean mode is new-body. Wire, mixed-dimensional, multiple, absent, and later writer states leave the Boolean mode unresolved. The scalar lanes do not assign direction, start condition, termination, or draft. **Operands of an extrude** gives these fields.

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

A nested operation body-write frame is `01 02, body_identity:u8, group_node:relation_object, 97 75 01 02, endpoint_class_index:u8, body_image:relation_object, ff`. `endpoint_class_index` is a nonzero one-based ordinal in the owning section's contiguous class registry. The selected class is `UGS::CM_BREF_DATA`. A zero index, an index outside that registry, or another class rejects the body-write relation. Both object indices are non-null and use the canonical operation relation-index form: direct `00..7f`, compact `80..8f` plus one low byte, `90` plus big-endian `u16`, `a0..af` plus big-endian `u16`, or `f1` plus big-endian `u16`. Body identities are allocated from `0b` and remain persistent across all operations and record areas that write the same body. `group_node` is the partition-local Parasolid GROUP node that owns the entities created by the feature. `body_image` is the offset-store object containing the body's serialized image at this write state. In a section with an object table, it names the name record of the body, and a one-byte value is relative to the object of the operation (**Combined bodies.** in this section), so that two operations can state one body by two values. The frame retains the value of the token as it stands. Every frame is one output-body write. One operation may contain multiple frames and writes every body named by those frames; all frames of one operation use the same group node. The newest record area's frame identifies the current image of its body. Frames in older record areas retain historical write-state images. Each frame retains its body identity, group node, endpoint class index, body-image object, exact serialized index tokens, byte length, and absolute offsets. The body image resolves through the data-block, object-frame, and segment-alias chain. A plain cached-body stream alias equal to the body identity is an explicit body-binding witness. Partition-stream aliases use a separate identity namespace.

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
[`parasolid.md`](parasolid.md) §4.2. Its `first_member` pointer is the head of the MEMBER_OF_GROUP chain.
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

The main line of the partition gives the part of each feature whose result
GROUPs hold one current entity ([`parasolid.md`](parasolid.md) §4.2 "Main-line
replay" and "Feature join"). A change creates a node when the map of its mark
lists the node. The parts are:

- **Maker.** One change creates the entity and the GROUP, and puts the entity
  in the GROUP. The feature that names the GROUP makes the entity.
- **Modifier.** A change later than the entity's creates the GROUP and puts the
  entity in it. The feature that names the GROUP takes an existing entity into
  its result, and modifies it.
- **Collector.** The entity is a FACE, and the GROUP is older than it. The
  change that creates the FACE also creates its surface and puts the FACE in
  the GROUP, so the FACE is no piece of an older face. A `HOLE PACKAGE`
  collects the faces of its hole operations in this way. A `HOLE PACKAGE` is
  also a collector where one change creates its GROUP and the GROUP of a
  `SIMPLE HOLE`, `CBORE_HOLE`, or `CSUNK_HOLE`: the hole operation is then the
  maker or the modifier.

A change puts an entity in a GROUP when the state after it, and each later
state, holds a MEMBER_OF_GROUP node that names both. A later change can replace
that node with another node of the same GROUP and entity: the membership holds
since the first of them.

An entity has a lineage when it has exactly one maker, every other feature is a
modifier or a collector, no two modifiers have GROUPs of one change, and body
writes of one feature alone name each GROUP. The maker generates the entity.
Each modifier modifies it in main-line order. A collector is no part of its
name.

Except for a `HOLE PACKAGE` and its hole operation, a GROUP that the change of
another GROUP also creates has no order against it. A membership that is newer
than both its GROUP and its entity states no part. In these cases, and where no
feature is the maker, the name of the entity is the merge of the generated name
of each feature.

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
`m_groupCount`. The first state byte is the state of the operation. The second
and third state bytes have no assigned meaning.

The state byte is the first byte of `state[8]` in every operation payload. A
payload holds one state frame:

```text
00 00  object  feature_number  tagged_value  (01 | tagged_value)  u8[2]
compact_index[3]  (01 | 03)  (01 | 02)  state[8]  ordinal[2]
```

Earlier feature records insert a second nullable object separated by `00` and
carry either `state[8]` or a nine-byte state lane before `ordinal[2]`:

```text
00 00  object  00  object  feature_number  tagged_value  (01 | tagged_value)  u8[2]
compact_index[3]  (01 | 03)  (01 | 02)  (state[8] | state[9])  ordinal[2]
```

In the two-object form, each `object` is `ff` or a payload reference. In
`state[9]`, the first five bytes and the last byte keep the bounds of
`state[8]`, the sixth byte is at most `01`, and the seventh and eighth bytes
are at most `0f`. When both `state[8]` and `state[9]` match at one offset,
only the layout whose two `ordinal` references are equal is accepted.

`object` is `ff`, a payload reference or a feature reference. `feature_number` is
a compact index. `tagged_value` has the forms of the operation-state tagged
integers. The two `ordinal` are the save numbers of the next object of the section (§3.4),
in the forms of a canonical feature reference: the bounds of a payload reach into that
object. The sixth and the
eighth state byte, the second and the third state byte and `u8[2]` are at most
`0f`, and the seventh state byte (`m_splitTrackingData` low byte) is `00` or
`01`. Earlier feature records carry only `state[1..8]` (seven bytes after
`(01 | 02)`) with no leading operation-state byte, so they do not state
suppression. The common frame above is the end of this frame in its two exact
layouts.

| State byte | Operation |
| ---: | --- |
| `01` | active |
| `02` | suppressed, itself or with a feature that it depends on |
| `03` | suppressed by an expression |
| `05` | not suppressed; its construction failed or gives a warning |
| `06` | the value of each `DELETE` operation |

The high digit `1` says that the operation follows the current feature, and the low
digit is its state: `11` is active and `12` is suppressed.

A feature takes `suppressed` from the low digit: false for `1` and `5`, true for `2` and
`3`. The decoder does not read which expression suppresses a feature. Another value, or
a payload without exactly one state frame, does not state whether the feature is
suppressed and charges `feature.suppression-unresolved`. The decoder does not state that
a feature failed or that it follows the current feature, and charges
`feature.state-omitted` for them. Operations that belong to one feature, such as the
sketch inside an extrude, each have a state byte of their own.
The object index after the ordinal pair, in a common frame and in a terminal suffix,
belongs to the next object too. It is the link of that operation to the operation after it
(**The operation chain**), `ff` at the end of the chain, and the `00` behind it is the
byte before the header of that operation. It names no data block. The frame retains the
exact object-index lane. Legacy module inactivity does not assign feature suppression. A terminal suffix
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

`Pattern Feature` and `Pattern Geometry` payloads contain at most one transform lane. The scalar-row form is `01, count, row[count-1], row-schema-index-1, 00 00 01`, where `count >= 2` and every row uses one common nonzero `row-schema-index`. A `Pattern Feature` row is `row-schema-index, 01 00 00, shifted-scalar, 00 01 00 00 00 00 01 00 00 00 00 01 01 03, place[2], key, 00 00 ff 00 00`. A `Pattern Geometry` row is `row-schema-index, 01 00 00 00 00 01 00, shifted-scalar, 00 00 01 00 00 00 00 01 01 03, place[2], key, 00 00 ff 00 00`. Each shifted scalar is one self-delimiting pattern atom. A first byte in `40..5f` or `c0..df` opens a four-byte atom, and a first byte in `20..3f` or `a0..bf` opens an eight-byte atom; another first byte opens no pattern atom. A four-byte atom `b0 b1 b2 b3` expands to binary64 bytes `(b0 - 0x10) b1 b2 b2 b2 b2 b2 b3`. An eight-byte atom is a shifted binary64. Every pattern atom states four times its value, so the decoded value is the binary64 scaled by `1/4`. Each `place` and each `key` has the form of a `label`. `place` is the place of the instance in the grid of the pattern, from 0 in each of its two directions; the seed is at `0, 0`. The keys of a lane are distinct, and they can have gaps. The lane retains its row schema index, count, ordered scalar encodings, in which `binary32` names a four-byte atom and `binary64` an eight-byte atom, exact scalar bytes and offsets, decoded values, places, keys, their exact tokens and the offset of the first one, and source offset. A zero or changed row schema index, mismatched terminal schema index, malformed count, a first byte that opens no pattern atom, a place or a key that does not read, a repeated key, incomplete row or terminator, or multiple complete lanes rejects the lane atomically. Scalar roles are not assigned by this framing.

The pattern row schema index addresses the owning OM section class declaration at ordinal `row-schema-index - 1`. The instance class is `UGS::ModlUtils::PatternInstance`, whose base chain is `UGS::ModlUtils::PatternInstanceBase`, `UGS::OM::SubObject`, and `UGS::OM::MethodicObject`. Class identity does not assign physical roles or units to the row scalars. In a `Pattern Feature`, the key of a row is the number less one of an instance of the pattern. A key is no offset-store reference and no operation reference.

`Pattern Feature` also admits the wide-row form `01, count, row[count-1], row-schema-index-1, 00 00 02`, with the same count, common nonzero row schema index, places, keys, and row end. Each row is `row-schema-index, pattern-atom8, pattern-atom8, 00 00, pattern-atom8, pattern-atom8, 00 00 00 00, terminal-scalar, 00 00 00 00 01 01 03, place[2], key, 00 00 ff 00 00`. Each `pattern-atom8` is an eight-byte pattern atom. The terminal scalar is either the exact-one byte `01`, the value 1, or one four-byte pattern atom. The lane retains its wide-row layout, row schema index, count, five values per row in row-major order, ordered encodings (`binary64` for a leading atom, `binary32` for a four-byte terminal atom, and `exact_one` for the terminal byte `01`) and exact bytes and offsets, places, keys, their exact tokens and offsets, and source offset. A leading value that is not an eight-byte pattern atom, an unsupported terminal scalar, changed row schema index, mismatched terminal schema index, malformed count, a place or a key that does not read, a repeated key, incomplete row or terminator, or multiple complete transform lanes rejects the lane atomically. The framing does not assign semantic roles to the five values.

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
`<size>-<threads>_UNC` or `_UNF` where `<size>` is a fraction
`<numerator>/<denominator>`, a decimal inch size, or a Unified number size
`#<n>` (`0.060 + 0.013 * n` in). Decimal components must be positive and
finite; fraction components and threads are positive integers.
Metric diameter is in millimetres; Unified inch diameter is multiplied by
25.4. This is the nominal thread diameter, independent of the cylindrical BRep
diameter.
The thread pitch is the metric `<pitch>` in millimetres, or 25.4 divided by
`<threads>`. The first frame is the name of the thread profile, and the pair of
frames is the thread's standard size; when the designation does not yield a
nominal diameter, the thread keeps its standard size and mode with no diameter,
pitch, or selected face.

The point selects a cylindrical face group only when exactly one candidate
has its axis within 1e-6 mm of the point, includes the point in its boundary
vertices' axial interval within 1e-6 mm, and has radius no greater than half the
nominal diameter plus 1e-7 mm. Seam faces group only within one shell when their
axis directions agree within 1e-10 (up to sign, orienting intervals to match)
and their axis lines, radii, and vertex intervals agree within those distance
tolerances. A face that matches more than one group marks those groups
ambiguous without discarding unrelated groups. Ownership must be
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

An `EXTRACT_STRING` operation with four null operation-label object-index fields, no body output, no body-reference field, no body operand, no payload-string frame, one operation record, one terminal frame, and no common frame — or only common frames whose legacy-inactive, Parasolid-mutation, split-tracking, and group-count fields are all false or zero — is a non-modeling history node. Its operation label, operation record, terminal frame, any inert common frame, and bounded bytes remain retained. It assigns no string value, body relation, or feature output. A record that does not satisfy every condition remains a native operation.

The `THRU_CURVE` operation label identifies a loft-family construction. The `SKIN` operation label is shared by swept (`UGS::FF_SWEPT_PARMS`), ruled-surface (`UGS::FF_RULED_PARMS`), and bounded-plane (`UGS::FF_BOUNDED_PLANE_PARMS`) constructions. The payload's leading one-based parameter-class selector before `00 00 01 00` identifies the class in the owning OM section when that class name is declared once in that section; an unresolved or unknown class keeps the operation native.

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

A `DATUM_CSYS` payload begins `control:u8, 00 00 01 00 00 01 01 00 01 00 00 00 00`, followed by exactly eight canonical `f0`/`f1` object indices and `01 01 00 01 00 00 00 00`. These bytes are the object of **Inputs of a coordinate system**: the control byte is the class ordinal of `UGS::DATUM_CSYS_PARMS` as a number (§3.4), the fixed bytes are the fields of its bases, and the eight indices are its ids. This lane retains their tokens, and its rules below give them no role. The control byte is retained independently. The eight indices retain their exact tokens and offsets and resolve atomically to blocks in the single offset store selected by the operation-header inputs. Their serialized order is retained. A missing, noncanonical, unresolved, differently stored, or incorrectly terminated reference rejects the complete coordinate-system construction lane.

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

A `DATUM_PLANE` payload begins `control:u8, 00 00 01 00 01, declared_count:u8, branch_tag:u8, 01 02`, with `declared_count >= 2`. These bytes are the start of the object of **Inputs of a datum plane**: the control byte is the class ordinal of `UGS::DPLANE_CONSTR_PARMS` or of another class as a number (§3.4), the count is the length of the list of constraints in the same form, and the branch tag is the class ordinal of the first constraint. The lanes below retain their tokens and give them no role. The control, count, and branch tag are retained independently. A nonzero in-range control or branch selector binds the class at ordinal `selector - 1` in the owning operation's OM section. Class ordinals are local to that section. The following exact token grammar determines the retained reference lanes; a class selector supplies no plane-kind, origin, or normal.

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
may supply a neutral fillet family and constant radius. Its edge selection is
the picked edges of §7.1. Otherwise its radius law, tangency, created-face
relation, and Boolean result mode remain unresolved until the serialized
construction roles establish a complete fillet operation. A record without the
body-write frame remains native because the label alone does not assign a body
result.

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

The model OM section holds one body record for a body image.
The record names the segment of the image (§2) and states whether the part
exports the body:

```text
47 01 04 01 c0 44 04
blank:u8  color:token  disposition:token  body_name:token
01 93 8e  body_kind:u8
```

Each token is a non-null registry token (§3.3). `body_name` is the segment ID
plus one.

`body_kind` is 2 for a solid and 3 for a sheet. A part exports a body when
`blank` is `00` and `disposition` is the direct token `02`. It does not export
a body when `disposition` is the compact token `81 0f`. The token form is
significant: a wider token of an equal value is not one of these values.

The records are decisive only as a complete set. Each record names a body
segment, no two records name the same segment, every field has one of the
values above or a value with an assumed reading (OM-66), and at least one body
is exported. The bodies of a shared stream project as the regions of one body,
so the set is also not decisive when the part exports only some of them. A
decisive set selects the current bodies, and `RMFastLoad` membership and
feature lineage are not considered. A selection that uses an assumed reading
charges `history.body-record-state-assumed`. Without a decisive set, the rules
below select the bodies.

The model OM section holds one face record for a face of a body image:

```text
47 03 04 01 c0 44 04
blank:u8  color  disposition:token  body_name:token  face_name:token
93 8c
```

`body_name` is the segment ID of the body image plus one, and `face_name` is
the `node_id` of the FACE plus one.

A `color` token holds an index of 1 through 216 into the part palette (§7.1), plus
one. In a face record, the three bytes `c0 7f ff` replace the token when the face
has the color of its body. The body record gives the color of the body, and a face
record with a token gives a color of the face alone. These colors take precedence
over the color attributes of the Parasolid stream. A record whose color is not
decoded, or whose own color belongs to no FACE of the stream, charges
`attribute.display-color-unresolved`.

`/Root/part/attrs` is a versioned XML attribute table. Each `Attr` element
contains its owner token, UTF-8 title and value, schema type, PDM-ownership flag,
and record version. These part-level values transfer as document attributes;
the native record retains the remaining ownership and schema fields.

The partition image is the state at the current mark. The paired Deltas
stream gives the state at each earlier main-line mark by the replay of §4.2.
A Deltas stream pairs with the partition stream that precedes it in the same
carrier.

A Deltas stream is the history of its partition when every main-line delta
applies to the state at its mark, and the state at the initial mark holds no
BODY, FACE, EDGE, or VERTEX node. The partition is then the selected state, and
no Deltas record changes it. A Deltas stream with no partition, or whose replay
stops, gives no history. Bytes after the main line stay unread and do not
change the states before them.

A mark that zero-length deltas join to the current mark has the state of the
partition. A state that holds no BODY, FACE, EDGE, or VERTEX node, such as the
state at the initial mark, has no current-geometry content. Each other mark is
a stored state of the part.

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
- The part's linear tolerance comes from BODY `res_linear` of each body that the document holds after the body selections of §7.2, and its angular tolerance is the Parasolid angular precision ([`parasolid.md`](parasolid.md) §8). The geometry of a Parasolid stream is evaluated at the largest linear precision among the bodies that a SHELL of that stream names and that the stream preselection keeps. The value is read from the BODY node the primary records frame, or from a BODY node past the primary stop offset that reads as a primary record under the field lists declared before that offset. A body that the document holds and for which neither read gives a `res_linear` is charged `body.resolution-unread`, which names the body.
- The native feature recognisers compare evaluated B-rep geometry at the document tolerances, each raised to a floor of `1e-9` mm or `1e-12` rad. The hole recognisers run on a part that holds a simple hole template, and the block recogniser on a BLOCK operation with stored dimensions. Where a recogniser runs and a document tolerance is below its floor, the part is charged `feature.recognition-tolerance-floor`. The native attachment keeps every record.
- `chordal_error` defines the verification tolerance for chart-hosted procedural carriers.
- Exactness certificates for procedural geometry are floor bounds `max(1e-12, 128·eps·scale)` mm; the relations are zero in exact arithmetic (S0==S1 spine identity, envelope-of-spheres normal).

## 9. Additional record semantics

### 9.1 `EXTREFSTREAM`

An `EXTREFSTREAM` record region begins at byte 24 with `0x00`, followed by little-endian `(record_id, record_offset)` pairs terminated by a single `record_id == 0`. Bytes 20..24 are unassigned. Record IDs are nonzero and unique, offsets are strictly increasing, the directory ends no later than the first record, and the last record ends at the trailing string table. Every indexed record transfers with its ID, exact byte boundary and digest. An empty indexed record is exactly `01 00 00 00 00 01`, optionally followed by a closing `01`; the form retains whether that marker is present. A handle-set record at `record_offset` begins `01 00 00 00`, then `n:u16 BE`, `01`, four `u32 LE` ID slots, `01`, `count:u8`, `count - 1` occurrences of `e0 + handle:u32 BE`, and a closing byte equal to `count`. The bytes after `n` start the first of `n - 1` entries, and one optional `01` byte ends the record. An entry is `01`, four `u32 LE` ID slots, `01`, `count:u8`, `count - 1` occurrences of `e0 + handle:u32 BE`, a closing byte equal to `count`, and a token tail. `count` is the one-byte form of an object-id token (§7.1, external-object link table), which stores the number of handles plus one. From 127 to 4095 handles, the two-byte form `80..8f low:u8` of that token stands in its place and stores the number itself, so `80 86` precedes 134 handles. The closing bytes repeat the token. A tail token starts with a byte in `80..9f`, `a0..bf`, or `c0..df`, and then has a length of two, three, or four bytes, or it is `e0` or `ff` and four bytes more. The tail ends before the next byte below `80` or at the record end. Where an entry or a tail holds bytes of another form, the entries before them transfer, and the bytes are part of the tail of the last one. Handles are non-decreasing. The final occurrence may repeat the preceding handle as a closing duplicate; transfer records whether that closing duplicate is present and omits only that final duplicate from the normalized handle list. Earlier repeated handles remain separate serialized occurrences. Within the remaining bounded tail, an adjacent pair `e0 + handle:u32 BE + tagged:u32 BE` is retained when the high nibble of `tagged` is `0xC`; the normalized tagged reference is its low 28 bits. Unpaired tokens and other tail structure remain opaque. Other indexed record layouts remain opaque. The trailing string table is `01 + count:u32 LE + count × (len:u16 LE + control-free UTF-8)`. A string can have zero length and occupies its table ordinal. The final string ends at the stream boundary. The nominal `16 + payload_size` boundary can fall inside a string record. Each string transfers with its table ordinal and absolute byte offset.

Each of the four ID slots indexes the trailing string table in the same `EXTREFSTREAM`. A complete record-to-string relation retains the record, slot, serialized index and byte offset, and target string identity. If any slot is out of range or its `(stream, ordinal)` target is not unique, none of the record's four relations transfer.

Slot zero names the child `.prt`, slot one is the reference code, slot two is the child directory, and slot three is the load-mode token. String ordinal zero is the name of the part that owns the stream. The stream names another part when slot zero of an entry is not zero, or when a later string is the file name of a `.prt`. It names no other part when it has no such entry or string, its own name is the file name of a `.prt`, and each of its records is empty or reads to its end. Otherwise the stream does not state it, and the file counts as an assembly. A file without inline body streams is an assembly only when its stream names another part. It is a part without a body when its stream names no other part, its segment index has no body segment (§2), and its model section has no body record (§7.2). Slot zero is zero in a record of the part itself, which has no child. A record with exactly one complete ordered four-slot relation, a slot zero other than zero, and a `.prt` child name binds its handle-set record to the slot-zero child name and slot-two directory. The code-token values remain uninterpreted.

### 9.2 Stream and deltas framing

The `00 ce` stream-root schema declares `index_map`, `node_id_index_map`,
and `schema_embedding_map`. An empty array supplies no relation between a
reference and a deletion target.

BODY and WORLD field roles are defined in [`parasolid.md`](parasolid.md) §4.2. The partition's current
roots and pmark identity identify its current state. Each Deltas section
holds the delta of one mark by [`parasolid.md`](parasolid.md) §4.2 "Delta
assignment". A BODY's highest node
identifier and physical position do not define a revision counter or
snapshot delimiter.

### 9.3 B-spline payloads

[`parasolid.md`](parasolid.md) §6.7 defines the type-45, type-125, type-126, type-127, type-128, type-135, and type-136 payload layouts.

### 9.4 Attributes and expressions

Parasolid type-79 attribute identifiers are `00 4f [ff], name_len:u32 BE, xmt, name[name_len]`. The name is non-empty printable ASCII. Type-79 records are independent nodes and need not be adjacent to the type-80 definition that references them.

A type-80 attribute definition is `00 50 [ff], field_count:u32 BE, xmt, next_definition, identifier, type_id:u32 BE, action[8], field_names, legal_owner[field_owner_count], field_code[field_count]`. `field_owner_count` is the extent of `legal_owners` in the stream's effective type-80 definition: 14 in base schema 13006, and 16 or 17 when an embedded schema edit declares the wider extent. Base schema 11004 has no `field_names` field. XMT and reference fields use the compact or extended XMT encoding. The definition XMT, identifier reference, and type ID are non-null. `identifier` must resolve uniquely to a type-79 record in the same stream; otherwise the definition remains untyped. `next_definition` and `field_names` may be null reference `1`. Each action code is in `0..=6`, and each legal-owner flag is binary. Each field code is in `0..=10`; zero is an ignored user-field extension, and codes 1 through 10 denote integer, real, character, point, vector, direction, axis, tag, pointer, and Unicode storage respectively. The definition identity is the type-80 XMT, not its type-79 identifier XMT. Definition order and physical adjacency do not participate in the join.

A type-99 field-name list is `00 63 [ff], field_count:u32 BE, xmt, name[field_count]`. The count is nonzero, and the XMT and every name reference are non-null. A type-80 `field_names` reference resolves only when exactly one same-stream type-99 record has that XMT, its count equals the definition's field count, and every ordered name reference resolves uniquely to a same-stream type-84 character or type-98 Unicode value. The resulting names correspond positionally to the definition's field codes.

A type-81 entity/attribute-list record is `00 51 [ff], flags:u32 BE,
xmt, sequence:u32 BE, definition, references`. XMT fields use the
compact or extended XMT encoding. `xmt` is non-null, `sequence` is nonzero, and
`flags` is in `0..=0x20`, and is `0` only in a record of a class that declares
no fields. The reference count is seven for `flags = 02`, nine for `flags = 04`,
and in general five plus `flags`. The definition reference does not
affect framing.

In a terminated node sequence, type-81 references are consecutive XMT values.
The first byte of a reference is the first byte of its XMT encoding, so an index
cell can start with `01`. [`parasolid.md`](parasolid.md) §7 gives the selection
of the reference form in a stream without a terminated node sequence. Open item
PS-41 records what is not known about that form.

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

Type-85 point, type-86 vector, and type-89 direction value records are `00 <55|56|59> [ff], count:u32 BE, xmt, value[count]`, where every value is three finite `f64 BE` components in serialized xyz order. Type-87 axis value records are `00 57 [ff], vector_count:u32 BE, xmt, vector[vector_count]`, with the same three-component vector representation. `vector_count` is positive and even; consecutive vector pairs form axes in lane order. Type-88 tag value records are `00 58 [ff], count:u32 BE, xmt, value[count]:reference`, where each value is a compact or extended XMT reference.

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
identities remain unresolved. Deltas ownership follows [`parasolid.md`](parasolid.md) §4.2 and retains repeated sequential events separately.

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
field-name list, it is named `field{i}` using its zero-based declared field
ordinal. `SDL/TYSA_DENSITY` field zero is `density` and field one is `units`.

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

### Parasolid stream parts

A given-up Parasolid record is stored as a `parasolid-record` part (CADIR §3.3) containing the complete record bytes from its offset in the inflated stream, within stream `nx:parasolid#<index>:<kind>` (where `<index>` is the stream index and `<kind>` is the stream kind). The part belongs to the retained `nx:container:parasolid#<index>` record, which contains the inflated stream and preserves the byte length and digest of the given-up part.

The decoder gives up the following Parasolid records as `parasolid-record` parts:

- a refused NURBS carrier or a carrier whose control values do not resolve;
- a `CONE` whose fields specify a form without a surface;
- a primary node or `EDGE` frame with no typed projection;
- each copy of a surface-intersection record whose identity duplicates another surface-intersection record in the same stream;
- a surface-intersection record whose references specify no valid construction (a null reference, two surface references pointing to no record, or chart/term references that are neither a complete chart-and-terms group nor all null);
- a `SHELL` with no admitted `FACE` or whose `REGION` belongs to another `BODY`;
- any topology record other than `FACE`, `LOOP`, or `EDGE` that references an unresolved record.

A `FACE`, `LOOP`, or `EDGE` record that references an unresolved record is given up under its own record ID without creating a separate part.

When a stream's primary framing stops before the end of the stream, each trailing span not covered by any decoded record becomes a `parasolid-unframed` part of that stream. Records decoded past the framing stop are the fixed-scan topology nodes, surface-intersection records, NURBS arrays, control values and descriptors, and charts. A refused carrier record still produces a part even when no carrier in the file decodes and the document contains metadata only. When the stream graph contains no node for a `BODY` that has neither an emitted `SHELL` nor a given-up `SHELL`, the decoder withholds the body and reports `topology.shell-withheld` naming that `BODY`.

### Cascading topology drops

A topology record that depends on a given-up record is dropped alongside it and attributed using its ID `nx:s<index>:<kind>#<xmt>`:

- **Dropped with dependencies:** a `FACE` drops with its `SHELL`; a `LOOP` drops with its `FACE` or with the `EDGE` or `VERTEX` of any `FIN` in its ring; a `FIN` drops with its `LOOP`; an `EDGE` drops with an endpoint `VERTEX` or a referencing `FIN`; and a `VERTEX` drops with its `POINT` or any referencing `EDGE` or `FIN`.
- **Loop and face cascades:** a `LOOP` whose ring or loop chain fails on a given-up `FIN`, `EDGE`, or `VERTEX` drops with that record. When emission marks a `FACE` partial because it omits a `LOOP`, the `FACE` records the diagnostic of the omitted `LOOP` or its blocking dependency. A `LOOP` whose `FACE` has an unresolved loop chain or `FIN` ring becomes a `parasolid-record` part if the `FACE` is kept, or drops with the `FACE` if the `FACE` is dropped or given up. Each `FIN` of a dropped `LOOP`, the `VERTEX` of a vertex `LOOP`, and any `EDGE` or `VERTEX` referenced by no kept `FIN` drops with it.
- **Body cascades:** a `BODY` with no emitted `SHELL` and at least one given-up `SHELL` drops with that `SHELL` when an admitted `SHELL` or `BODY` record supplies the body ID `nx:s<index>:body#<xmt>`. A `BODY` record with neither an emitted `SHELL` nor a given-up `SHELL` becomes its own `parasolid-record` part.

### Container and object-model parts

When the section search for an indexed object-model entry hits its work limit, the decoder gives up the entry as an `om-entry` part in stream `nx:container` at its file offset, named by its entry path. The part retains the entry bytes when they fit within the session's `max_retained_bytes` limit; otherwise it retains only the length and digest and reports the ceiling in its loss message. Inspection reports `source.scan-bounded` for that entry, naming the entry path and the same work bound.

When the arrangement table breaks a rule of its grammar, the decoder gives up each `/Root/part/arrangements` entry as an `arrangements` part in stream `nx:container` at its file offset, named by its entry path. The document then states no arrangement.

When the part attribute table (`/Root/part/attrs`) or material-texture catalog (`/Root/qafmetadata`) breaks a rule of its grammar or occurs more than once, the decoder gives up each entry as a `part-attributes` or `asset-catalog` part in stream `nx:container` at its file offset, named by its entry path.

When the native object model fails to attach, the decoder gives up the container as one `object-model` part in stream `nx:container` spanning offset `0` to the end of the container bytes, while preserving decoded geometry and topology. The loss message retains the error text, and every native, retained, and document record created before attachment failed is dropped with the part.

### Given-up part causes and strict floors

Each given-up part produces one entry with the cause listed below:

| Part kind | Bytes | Cause |
|---|---|---|
| `parasolid-record` | A NURBS carrier framed by a terminated node sequence whose control-point weight is zero or negative, or whose dimension, count, or multiplicity contradicts its fields or arrays ([`parasolid.md`](parasolid.md) §6.2). | `record.unreadable` |
| `parasolid-record` | A `CONE` whose half-angle sine and cosine have a squared sum differing from `1` by more than `1e-9`. | `record.unreadable` |
| `parasolid-record` | Each copy of a surface-intersection record whose identity duplicates another surface-intersection record in the stream. | `record.unreadable` |
| `parasolid-record` | A NURBS carrier read by a byte scan that the IR refuses, a NURBS carrier framed by a terminated node sequence whose lanes yield no IR carrier for another reason, a carrier with unresolved control values, or a `CONE` with a negative half-angle sine or cosine. | `record.undecoded` |
| `parasolid-record` | A primary node or `EDGE` frame with no typed projection, or a surface-intersection record whose references specify no construction. | `record.undecoded` |
| `parasolid-record` | A `SHELL` with no admitted `FACE`, a `SHELL` whose `REGION` is owned by another `BODY`, a `BODY` present as a stream-graph node with no emitted or given-up `SHELL`, or a topology record referencing an unresolved record. | `record.undecoded` |
| `parasolid-unframed` | A span past a primary framing stop not covered by any decoded record. | `record.undecoded` |
| `om-entry` | An indexed object-model entry whose section search stops at its work bound. | `record.undecoded` |
| `object-model` | The container, when the native object model fails to attach. | `record.undecoded` |
| `arrangements` | A `/Root/part/arrangements` entry whose table breaks a rule of its grammar. | `record.unreadable` |
| `part-attributes` | A `/Root/part/attrs` entry whose table breaks a rule of its grammar or occurs more than once. | `record.unreadable` |
| `asset-catalog` | A `/Root/qafmetadata` entry whose catalog breaks a rule of its grammar or occurs more than once. | `record.unreadable` |

The NX codes with a strict floor are `body.resolution-invalid` and `container.noncanonical`. Each carries the floor Warning (CADIR §3.2).
