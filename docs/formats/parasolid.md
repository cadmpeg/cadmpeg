# Parasolid transmit stream: Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

---

A Parasolid transmit stream serializes one modelling-kernel partition as a binary transmit header and a node sequence. Siemens NX `.prt` files carry these streams as described in [`siemens_nx.md`](siemens_nx.md) §3. SolidWorks `.sldprt` files carry them as described in [`sldprt.md`](sldprt.md) §3. Solid Edge documents carry these streams as described in [`solidedge.md`](solidedge.md) §2. This document gives the stream grammar, record framing, topology, and carrier semantics that the hosts share.

A transmit file carries `GUISE=transmit;`. A preamble declaring
`GUISE=journal;` (body description `: JOURNAL FILE created ...`) or
`GUISE=schema;` (body description `: SCHEMA FILE created ...`) identifies a
session journal or schema definition file rather than a transmit model and
carries no geometry.

## 1. Neutral-binary encoding

The binary transmit header begins with `PS`, a big-endian u32 description
length and its ASCII bytes, then a big-endian u32 schema-token length and its
ASCII bytes. `SCH_<modeller>_<schema>` selects that schema directly; its final
component is a decimal schema number.
`SCH_<modeller>_<schema>_<base>` selects embedded schema edits relative to
`<base>`; `<base>` is a decimal base-schema number. Bases `11000`, `11004`, and `13006` have established field lists, §2.1 gives the schema-30100 field lists, §2.2 gives the schema-26105 and schema-30000 field lists, §2.3 gives the pre-11004 direct schema field lists for `1012`, `3000`, `4035`, `4039`, `5054`, `5059`, `7007`, `9003`, `9008`, and `10004`, §2.4 gives the schema-34001 and schema-35001 field lists, and §2.5 gives the schema-12006 and schema-19008 field lists. An embedded
token declares its base component. An
embedded-schema header adds the maximum node type as a big-endian u16. The
following big-endian u32 is the user-field size.

XMT index encoding:

| Form        | Encoding                                                                                         |
| ----------- | ------------------------------------------------------------------------------------------------ |
| Small index | `uint16` BE, 2 bytes                                                                             |
| Large index | negative `int16` remainder + positive `int16` quotient, 4 bytes; `raw = quotient*32767 + abs(remainder)` |

A small index holds `0` through `0x7fff`. For a logical index `i` of at least
32767, the remainder is `-(i mod 32767 + 1)` and the quotient is `i div 32767`.
Both words are `int16`: a remainder word is `0x8001` through `0xffff`, and a
quotient word is `0x0001` through `0x7fff`. The largest raw value is
`32768*32767`. The node indices of one stream are `2` through the node count
plus one.

An encoded index is one greater than the logical node index; encoded `0001`
denotes the null reference. An extended pointer occupies four bytes instead of
two and shifts every later field by two bytes. Embedded schema information
precedes the ordinary variable count and index only at the first use of a node
type. A later `ff` at the index position is part of the index encoding.

A status-framed pointer is an encoded index followed by one status byte, `00`
or `01`. A Deltas stream stores its pointer fields in this form (§4.2); a
primary stream stores the encoded index alone. A small index with status `01`
is the three-byte cell `[hi][lo][01]`. A large index with its status byte
occupies five bytes.

### 1.1 Bare-binary encoding

A bare-binary stream begins with `B`, a little-endian u32 description length
and its ASCII bytes, then a little-endian u32 schema-token length and its
ASCII bytes. The schema token selects the field lists as in §1. An
embedded-schema header adds the maximum node type as a little-endian u16. The
following little-endian u32 is the user-field size.

The node sequence has the grammar of §1 and §2 with each multi-byte value in
little-endian order: node types and short and word fields as u16, variable
counts and integer fields as u32, and each real as binary64. An index keeps
the word sequence of the large form, the remainder word before the quotient
word, and stores each `int16` word in little-endian order. In a first-use
declaration, the pointer class is a little-endian u16 and the extent uses the
little-endian index words. Byte, character, logical, and short-string bytes
are the same in both encodings. An interval, vector, Hvec, or box stores its
reals in element order.

The neutral-binary stream with the same content replaces `B` with `PS` and
writes each multi-byte value in big-endian order. Each byte offset after the
signature is one greater in the neutral-binary stream.

## 2. Schema self-description

An embedded-schema stream maintains one field list for each node type. Its
first occurrence inserts schema information between the type and the ordinary
variable count and index. Later occurrences use that established field list
without another schema marker. A direct-schema stream uses its named schema
without embedded first-use information.

An effective base field has transmit flag one or variable extent. For a node
type present in the base schema, first-use byte `ff` declares an identical
effective field list. Any other first-use byte is the current effective-field
count, followed by an edit program:

| Operation | Effect |
| --- | --- |
| `C` | Copy the current base field and advance the base cursor. |
| `D` | Delete the current base field and advance the base cursor. |
| `I` | Read an inserted field without advancing the base cursor. |
| `A` | Read an appended field after the base fields are exhausted. |
| `Z` | End the edit program. |

The result contains exactly the declared number of effective fields. `Z` ends
the program once it has produced that count, and the base fields after the base
cursor are deleted. The letters name edit operations.

A type absent from the base schema declares its field count as a byte, then
its name and description as short strings, followed by its fields. A short
string is a byte count and that many printable ASCII bytes. Each field
declares its name as a short string, pointer class as a big-endian u16, and extent as a positive
integer using the biased index encoding. Extent zero is scalar, one is
variable, and a greater extent is a fixed array. A zero pointer class adds the
field type as a short string; a nonzero class identifies a pointer. A field of
type `t` stores a tag in the encoding of a pointer field. Variable
fields add their transmit flag as a byte. Fixed fields imply transmit flag
one.

Field presence follows the established list. LIMIT's base fields are `type`
and `hvec`; inserting `term_use` adds the second character before the Hvec
array. INTERSECTION's base construction fields are two `surface` references,
`chart`, `start`, and `end`. Appending `intersection_data` adds a sixth
construction reference. The first-use declaration selects these field edits.

The node-sequence cursor begins after the transmit header. Each declared node
consumes its type, first-use information when required, variable count when
required, index, and transmitted fields. Its endpoint is the next cursor. The
terminator is type `0001` followed by encoded null index `0001`. It closes the
node sequence. A node sequence can hold no node; the terminator then follows the
transmit header. Deltas sections continue with the enclosing grammar in §4.2.

An unestablished base leaves the node field lists unapplied. The stream retains
its bytes, and the fixed record families and their 13006-shaped layouts in §4.1
apply to its records.

A node starts at the cursor that the preceding node's endpoint gives. A
type-looking run inside a consumed field is payload. The complete u32
`node_id` domain participates in framing. A BODY's `highest_node_id` checks the
semantic consistency of a framed node. Node ownership requires the preceding
cursor and schema state.

Encoded widths accumulate per field, and each field takes its width from its
own encoding. An extended node index and an extended owner pointer each add two
bytes relative to their short forms. A first-use schema-match byte adds one
byte. Geometric doubles start after every preceding declared field has consumed
its full width.

### 2.1 Schema-30100 field lists

Schema 30100 declares its field lists as edits over base 13006. Its edits to
base types are:

| Type | Name | Effective fields in wire order |
| ---: | --- | --- |
| 10 | ASSEMBLY | the base fields with pointers `mesh` 1006 and `polyline` 1008 inserted after `point` and pointer `mesh_offset_data` 206 appended |
| 12 | BODY | `highest_node_id` u32; pointers `attributes_features` 1019, `attribute_chains` 70, `surface` 1006, `curve` 1008, `point` 29, `mesh` 1006, `polyline` 1008, `key` 102; reals `res_size`, `res_linear`; pointers `ref_instance` 11, `next` 12, `previous` 12; byte `state`; pointer `owner` 1040; bytes `body_type`, `nom_geom_state`; pointers `shell` 13, `boundary_surface` 1006, `boundary_curve` 1008, `boundary_point` 29, `boundary_mesh` 1006, `boundary_polyline` 1008, `region` 19, `edge` 16, `vertex` 18; u32 `index_map_offset`; pointers `index_map` 82, `node_id_index_map` 82, `schema_embedding_map` 82, `child` 12; u32 `lowest_node_id`; pointer `mesh_offset_data` 206 |
| 19 | REGION | the base fields, then pointer `owner` 12 |
| 38 | INTERSECTION | the base fields, then pointer `intersection_data` 204 |
| 41 | LIMIT | character `type`, character `term_use`, variable Hvec `hvec` |
| 70 | LIST | u32 `node_id`; byte `list_type`; logical `notransmit`; pointers `owner` 1013, `next` 70, `previous` 70; u32 `list_length`, `block_length`, `finger_index`; pointers `finger_block` 1012, `list_block` 1012 |
| 74 | POINTER_LIS_BLOCK | u32 `n_entries`, u32 `index_map_offset`, pointer `next_block` 74, variable pointer array `entries` 1001 |
| 101 | WORLD | pointers `assembly` 10, `attribute` 81, `body` 12, `transform` 100, `surface` 1006, `curve` 1008, `point` 29, `mesh` 1006, `polyline` 1008; logical `alive`; pointers `attrib_def` 80, `attdef_list` 74; u32 `highest_id`, `current_id`, `index_map_offset`; pointers `index_map` 82, `schema_embedding_map` 82, `mesh_offset_data` 206 |

Schema 30100 adds the types 185, 189 to 193, 200, and 201 with the field lists
of §6.6, and type 204 with the field list of §4.1. Every other type keeps its
base-13006 field list.

The wrapper `00 ce` instance owns the stream BODY (`child`), attribute-definition list (`attdef_list`), preview-mesh references (`mesh`/`polyline`/`lattice`), and index-map arrays (`index_map`, `node_id_index_map`, `schema_embedding_map`).

### 2.2 Schema-26105 and schema-30000 field lists

Schemas 26105 and 30000 declare their field lists as edits over base 13006.
Schema 26105 edits these base types:

| Type | Name | Effective fields in wire order |
| ---: | --- | --- |
| 12 | BODY | the base fields with pointer class 1040 for `owner`, then pointer `boundary_mesh` 1006, u32 `index_map_offset`, pointers `index_map` 82, `node_id_index_map` 82, `schema_embedding_map` 82, `child` 12, and u32 `lowest_node_id` |
| 19 | REGION | the schema-30100 REGION list |
| 70 | LIST | the schema-30100 LIST list |
| 74 | POINTER_LIS_BLOCK | the schema-30100 POINTER_LIS_BLOCK list |
| 101 | WORLD | pointers `assembly` 10, `attribute` 81, `body` 12, `transform` 100, `surface` 1006, `curve` 1008, `point` 29; logical `alive`; pointers `attrib_def` 80, `attdef_list` 74; u32 `highest_id`, `current_id`; pointer `mesh` 1006; u32 `index_map_offset`; pointers `index_map` 82, `schema_embedding_map` 82 |

Schema 30000 edits these base types:

| Type | Name | Effective fields in wire order |
| ---: | --- | --- |
| 10 | ASSEMBLY | the base fields with pointers `mesh` 1006 and `polyline` 1008 inserted after `point` |
| 12 | BODY | the schema-30100 BODY list without `mesh_offset_data` |
| 19 | REGION | the schema-30100 REGION list |
| 38 | INTERSECTION | the schema-30100 INTERSECTION list |
| 41 | LIMIT | the schema-30100 LIMIT list |
| 70 | LIST | the schema-30100 LIST list |
| 74 | POINTER_LIS_BLOCK | the schema-30100 POINTER_LIS_BLOCK list |
| 101 | WORLD | the schema-30100 WORLD list without `mesh_offset_data` |

Schema 30000 adds type 204 with the field list of §4.1. Every other base type
of both schemas keeps its base-13006 field list.

### 2.3 Pre-11004 direct schema field lists

Direct transmit streams for schemas `1012`, `3000`, `4035`, `4039`, `5054`,
`5059`, `7007`, `9003`, `9008`, and `10004` derive from base 11004:

| Schema | Differences from base 11004 |
| ---: | --- |
| 10004 | `FIN` (17) omits `attributes_features` (9 fields: `loop`, `forward`, `backward`, `vertex`, `other`, `edge`, `curve`, `next_at_vx`, `sense`); `ATTRIB_DEF` (80) carries 13 `legal_owners` flags |
| 9008 | schema 10004 with `BODY` (12) omitting `nom_geom_state` (22 fields) |
| 9003 | schema 9008 with `LIST` (70) omitting `notransmit` (11 fields) |
| 7007 | schema 9003 with `BODY` (12) also omitting `owner` (21 fields) |
| 5054, 5059 | `BODY` (12) holds 18 fields with `res_size`, `res_linear`, `key`, integer `state`, `ref_instance`, `next`, `previous`, integer `body_type`, `shell`, `boundary_surface`, `boundary_curve`, `boundary_point`; `SHELL` (13) omits `region` and `front_face` (7 fields); `FACE` (14) omits `next_front`, `previous_front`, `front_shell` and moves `tolerance`, `next_on_surface`, `previous_on_surface` after `sense` (11 fields); `EDGE` (16) omits `owner` and moves `tolerance`, `next_on_curve`, `previous_on_curve` after `curve` (9 fields); `FIN` (17) holds 7 pointers (`loop`, `forward`, `backward`, `vertex`, `other`, `edge`, `curve`); `VERTEX` (18) omits `owner` (7 fields); `CHART` (40) omits `base_scale` (6 fields); `LIST` (70) omits `notransmit` (11 fields); `ATTRIB_DEF` (80) places `type_id` before `identifier` and carries 12 `legal_owners` flags |
| 4035, 4039 | schema 3000 with `BODY` (12) adding trailing `tolerance`, `boundary_surface`, and `boundary_curve` (18 fields); `FIN` (17) adding `curve` (7 pointers); and `LINE` (30), `CIRCLE` (31), `ELLIPSE` (32), `B_CURVE` (35), `INTERSECTION` (38), and `CP_CURVE` (48) inserting `tolerance` after `sense` |
| 3000 | `BODY` (12) holds 15 fields (`highest_node_id`, `attributes_features`, `attribute_chains`, `surface`, `curve`, `point`, `res_size`, `res_linear`, `key`, byte `state`, `ref_instance`, `next`, `previous`, byte `body_type`, `shell`); `SHELL` (13) holds 10 fields (`node_id`, `attributes_features`, `body`, `next`, `face`, `edge`, `vertex`, `surface`, `curve`, `point`); `FACE` (14) holds 8 fields (to `sense`); `EDGE` (16) holds 6 fields (`node_id`, `attributes_features`, `halfedge`, `previous`, `next`, `curve`); `FIN` (17) holds 6 pointers (`loop`, `forward`, `backward`, `vertex`, `other`, `edge`); `VERTEX` (18) holds 6 fields (to `point`); `CHART` (40) omits `base_scale` (6 fields); `LIST` (70) omits `notransmit` (11 fields); `ATTRIB_DEF` (80) places `type_id` before `identifier` and carries 12 `legal_owners` flags |
| 1012 | schema 3000 with `CIRCLE` (31), `PLANE` (50), `CYLINDER` (51), `CONE` (52), and `TORUS` (54) omitting `x_axis`; `SPHERE` (53) omitting `axis` and `x_axis`; `INTERSECTION` (38) omitting `chart` (10 fields); and `ATTRIB_DEF` (80) carrying `node_id` and `type_id` without `next` or `identifier` (12 `legal_owners` flags) |

For transfer through the shared base-11004 fixed-record layout, framed transmit
streams declaring schemas `1012`, `3000`, `4035`, `4039`, `5054`, and `5059`
map each differing node type by field name into its base-11004 field list:
absent pointers become null, absent tolerances become the null real, absent
`CHART.base_scale` becomes `1.0`, absent `BODY.nom_geom_state` and
`LIST.notransmit` become `0`, integer `BODY.{state,body_type}` narrow to bytes,
`ATTRIB_DEF.legal_owners` pads with false flags to 14 entries, absent curve or
surface `x_axis` fields take an orthonormal axis perpendicular to `normal` or
`axis` (and absent `SPHERE.axis` takes `(0, 0, 1)`), and curve `tolerance`
fields are omitted. For `FIN` (17), vertex-loop fins take sense `?`; edge fins follow §5.3
(`fin.vertex` is the end vertex, `fin.other_fin.vertex` or
`fin.backward.vertex` is the start vertex, and the sense is relative to the
curve's common-header sense), deriving `+`/`-` from `LINE` direction or
`CIRCLE`/`ELLIPSE` cross product where endpoints distinguish the direction, and
pairing unresolved partners oppositely. Because pre-7007 schemas carry no
`REGION` (19) records and store `edge` and `vertex` chain heads on `SHELL`
(13) rather than `BODY` (12), each body with shells receives one synthesized
base-11004 `REGION` per shell (linked in a chain under `BODY.region` and
referenced by `SHELL.region`, typed `S` when `BODY.body_type` is `1` and `V`
otherwise); for each shell with a non-null `face`, its `edge` and `vertex`
pointers move onto the owning `BODY` and clear to null on `SHELL`. Legacy
surface nodes `69` (control-point surface) and `61` (patch reference into a
parent `69` Bézier grid `104`) rewrite in place as base-11004 `B_SURFACE` (124)
nodes with synthesized `NURBS_SURF` (126), `KNOT_MULT` (127), `KNOT_SET` (128),
and `BSPLINE_VERTICES` (45) records and null `data`: type `66` B-spline data
stores `row_knots` along `u` (length `col_count + u_order`), `col_knots` along
`v` (length `row_count + v_order`), and `v`-major control points
(`iv * col_count + iu`), which transpose to the `u`-major order
(`iu * row_count + iv`) of `NURBS_SURF` (126) while preserving `sense`; type
`64` Bézier patches map to clamped knots `[0, 1]` with multiplicity equal to
each order; and single-level type `105` split Bézier patches merge along their
`split_dir` (`U` or `V`) when both children are type `64`, `0 < split < 1`, and
their shared seam control points agree within `1e-12`, inserting interior knot
`split` with multiplicity `order - 1`. Records with nested splits, missing or
ambiguous targets, or mismatched seams keep their original bytes unchanged.

### 2.4 Schema-34001 and schema-35001 field lists

A direct transmit stream declaring schema `34001` or `35001` uses the schema-30100 field
lists (§2.1) with these differences:

| Type | Name | Effective fields in wire order |
| ---: | --- | --- |
| 12 | BODY | the 36-field list adding `lattice` before `surface` and `boundary_lattice` before `boundary_surface` |
| 19 | REGION | the schema-30100 REGION list with one pointer inserted between `shell` and `type` (9 fields) |
| 80 | ATTRIB_DEF | the base-13006 list with 16 `legal_owners` flags |

Every other type keeps its schema-30100 field list.

### 2.5 Schema-12006 and schema-19008 field lists

A direct transmit stream declaring schema `12006` uses the base-11004 field lists
with `CURVE_DATA` (135) taking the two-field base-13006 list (`self_int`,
`analytic_form`).

A direct transmit stream declaring schema `19008` uses the base-13006 field lists
with `BODY` (12) taking the 27-field list that adds `index_map_offset`,
`index_map`, `node_id_index_map`, and `schema_embedding_map` after `vertex`
(without `mesh`, `polyline`, `boundary_mesh`, `boundary_polyline`, `child`,
`lowest_node_id`, or `mesh_offset_data`), and `LIST` (70) and
`POINTER_LIS_BLOCK` (74) taking their schema-30100 lists (§2.1).

## 3. Host stream extraction

A host inflates each Parasolid stream its container carries and delimits the stream by its container grammar. NX `.prt` extraction is in [`siemens_nx.md`](siemens_nx.md) §3. SolidWorks `.sldprt` extraction is in [`sldprt.md`](sldprt.md) §3. The stream grammar of §1 and §2 is the same for every host.

### 3.1 Transmit files

A standalone transmit file starts with a text preamble of lines. Each line
ends with LF or with CR LF. The first line is `**`, the 52 ASCII letters in
order, and `*` characters to 80 characters. The second line is
`**PARASOLID `, the ASCII punctuation, the ten digits, and `*` characters to
80 characters. Section lines `**PART1;`, `**PART2;`, and `**PART3;` follow,
each section holding `KEY=value;` entries. Multiple entries may share a line,
entries may follow `**PART<n>;` on the same line, standalone `;` lines carry
no entry, and an 80-character line that does not end with `;` continues
directly on the next line without inserting a separator. In `**PART1;`, `FORMAT=binary` names
the binary form and `FORMAT=text` names the text form. A line that
starts with `**END_OF_HEADER` and continues with `*` ends the preamble.

In the binary form (`.x_b`, `.xmt_bin`), the stream of §1 and §2 starts at the
byte after the end-of-header line and continues to the end of the file. The
stream is neutral binary (§1) or bare binary (§1.1). In the text form
(`.x_t`, `.xmt_txt`), the text stream of §3.2 starts at the same byte. The long
companion extensions `.xmt_bin` and `.xmt_txt` use the same preamble and stream
grammar as `.x_b` and `.x_t`, respectively.

### 3.2 Text transmit stream

The text stream states the values of the binary stream of §1 and §2 in the
same order. Each binary value has one text token. A reader that writes each
token as its binary encoding gets the binary stream.

The stream is divided into lines of at most 80 characters. A line terminator
is LF or CR LF, and it is not part of a token. A line break can split a token,
so a reader deletes every line terminator before it reads tokens.

| Token | Text | Separator |
| --- | --- | --- |
| Decimal | An optional `-`, digits, an optional `.` with digits, and an optional exponent `e` with an optional `-` and digits. An integer has no point and no exponent. A real can omit the digits before the point: `.0275`, `1e3`, `-242506364282893e-30`. | One space. The last token of the stream ends at the end of the stream. |
| Character | One byte. | None. |
| Logical | `T` for one, `F` for zero. | None. |
| Null | `?`. | None. |
| String | A decimal length with its space, then that many bytes. | None. |

The header tokens are `T`, the description as a string, the schema token as a
string, the maximum node type as a decimal when the schema token has four
components, and the user-field size as a decimal. The binary header of §1
holds the same values: `PS`, the two u32 lengths with their bytes, the u16
maximum, and the u32 user-field size.

A node states these tokens in the binary order of §2:

| Binary item | Text token |
| --- | --- |
| Node type | Decimal. |
| First-use count | Decimal; `255` declares the base field list. |
| Edit operation `C`, `D`, `I`, `A`, `Z` | Character. |
| Declared field name and type name | String. |
| Declared pointer class | Decimal. |
| Declared extent | Decimal extent: `0` scalar, `1` variable, a greater value a fixed array. |
| Declared variable-field transmit flag | Logical (`T` for one, `F` for zero), with no separator. |
| Variable count | Decimal. |
| Node index and pointer `p` | Decimal logical index: the encoded index minus one. `0` is the null reference. |
| `u`, `n`, `w`, `d` | Decimal. A negative decimal holds the two's-complement value of the field width. |
| `c` | Character. |
| `l` | Logical. |
| `f` | Decimal, or null for the null real. |
| `i`, `v`, `h`, `b` | The component reals in order. A null token in place of a vector states a vector whose three reals are the null real. |

A real token holds at most 16 significant digits. It reads as the binary64
value nearest to its decimal value. Writers running under a decimal-comma locale
can emit a single `,` in place of `.` in a real token; the reader normalizes it
and records the assumption. Integers, indices, and counts never use `,`. When
the header declares a nonzero
`user_fields` count, each non-terminator node is followed by that many decimal
integer words. The terminator is the node type `1` and the null index `0`.

Example: `70 11 CI9 list_type0 0 1 uI10 notransmit0 0 1 lCCCDCCDI12
finger_index0 0 1 dI12 finger_block1012 0 CZ5 0 4 T2 0 0 2 20 1 9 9` is the
first LIST node of a base-13006 stream: type 70, first-use count 11, an edit
program whose effective fields are the LIST row of §2.1, then index 5, `node_id` 0, `list_type` 4,
`notransmit` one, `owner` 2, null `next` and `previous`, `list_length` 2,
`block_length` 20, `finger_index` 1, and `finger_block` and `list_block` 9.

## 4. Record framing

### 4.1 Fixed record families

Lengths are logical, before escape/large-index shifts. BODY and REGION lengths
are ownership prefixes, not complete instance lengths. Each code is a
Parasolid XT node type. The INTERSECTION length includes the appended
`intersection_data` reference; without that reference the record is 29
bytes.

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
|   32 | ELLIPSE |    107 |      |               |            |
|   38 | INTERSECTION |  31 |      |               |            |
|   67 | SWEPT_SURF |   53 |   68 | SPUN_SURF     | 165        |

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
boundaries for a preceding fixed record. Attribute records of types 79 through
84 and 88 are record boundaries for a preceding fixed record. In a byte scan, a
complete type-81, type-82, type-83, or type-88 record that ends at a record
boundary and spans at most 16,384 bytes owns its bytes: a fixed-record-shaped
byte run inside that record is attribute data. An attribute-tag run with a
count that spans more than 16,384 bytes is schema text or node fields, and the
nodes inside that span frame as nodes. For a type-88 record of more than 8,192
values, the scan reads the first 8,192 values to accept the boundary. The
compact index 81, 82, 83, or 88 of a complete fixed record has the same two
bytes as these tags, so those bytes belong to the fixed record.

Type 38 is the XT `INTERSECTION` node. A first-use declaration may append
an `intersection_data` pointer to type 204 (`00cc`) `INTERSECTION_DATA`.
The type-204 declaration gives the node name `INTERSECTION_DATA`, description
`Intersection data`, and two fields: `uv_type` is a byte, and `values` is a
variable binary64 array. The array count precedes the node index. The
terminal ASCII `Z` (`5a`) ends that declaration; the first type-38 instance's
index follows it. It is not a separate node tag. Type 90 `GROUP` has the
two-byte nodetype `005a`.

Type 91 `MEMBER_OF_GROUP` has logical length 20: `dummy_node_id:u32 +4`,
then the owning-group, owner, next, previous, next-member, and
previous-member references. Its owner reference is non-null. A complete
`MEMBER_OF_GROUP` frame and the type-38 inline schema header each begin a
record, so each bounds the fixed record before it.

Type 90 `GROUP` has `node_id:u32 +4`, then the attributes, owner, next and
previous references, a one-byte type, and the first-member reference. Its owner
reference is non-null. A complete `GROUP` frame also bounds the fixed record
before it. §4.2 gives the GROUP and MEMBER_OF_GROUP field lists and their
names in schemas 11004 and 13006.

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
child. In a consistent graph, a mark named by `first_following` has
`preceding` equal to its parent and null `prev_sibling`, `next_sibling` and
`prev_sibling` are mutual inverses between marks with the same `preceding`,
and following `first_following` then `next_sibling` visits every mark with
that `preceding` once. The main line follows the initial mark to the
partition's current mark. A mark whose `first_following`, `next_sibling`, and
`prev_sibling` are all null has no following or sibling mark in a consistent
graph. These relations define the partition's PMARK graph.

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
the GROUP (kind 90) entries of the map of `M`. An NX operation body-write
frame that names one of these GROUPs as `group_node`
([`siemens_nx.md`](siemens_nx.md) §7.1) places the operation at `M`; the
state before the operation is the state at `P`.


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

Every pointer or tag value is a nonzero compact or extended XMT reference
followed by status `00` or `01`. Null pointer value `1` remains distinct from
the node's non-null identity. Characters and bytes occupy one byte, logicals
are `00` or `01`, short and word fields occupy two big-endian bytes, and
integer fields occupy four big-endian bytes, and all 32 bits of an integer
field are significant. Real values occupy eight big-endian bytes. Interval,
vector, and box values contain two, three, and six binary64 bit patterns. A
Deltas Hvec contains eleven binary64 bit patterns in the order defined in
section 6.3. Schema metadata and first-instance values retain separate
boundaries inside one complete first-node span. A subsequent node or schema
program owns its own storage.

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
34-field list omits both lattice fields. The 33-field list, the schema-30000
list of §2.2, also omits `mesh_offset_data`; a list that declares a lattice
field declares `mesh_offset_data`. The 29-field list also omits `mesh`,
`polyline`, `boundary_mesh`, `boundary_polyline`, and `mesh_offset_data`.
The 27-field list further omits `child` and `lowest_node_id`. Each list is
selected by its edit program; a following header does not bound a BODY tail.

The 27-field BODY has 20 pointers, two integers, two doubles, and three bytes.
The 29-field BODY has 21 pointers, three integers, two doubles, and three
bytes. The 33-, 34-, 35-, and 36-field forms have 25, 26, 27, and 28 pointers,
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

`child` heads a list of child BODY nodes, linked by `next` and `previous`,
whose `owner` is the listing BODY. Each child owns one run of the region chain
of the listing BODY: `region` of the child names the first REGION of the run,
and `owner` of each REGION in the run names the child. `body` of each such
REGION still names the listing BODY. `shell` of the child names a shell in one
REGION of the run. A run can be one solid REGION, or a void REGION and the
solid REGION after it.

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
schema information precedes its XMT according to §2.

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

### 4.3 Node-type census

The table gives each node type and its family. §4.1 gives the fixed
lengths, §4.2 the effective field plans, and §5 to §7 the field semantics.

| Family | Meaning |
| --- | --- |
| topology | Body, boundary, and point topology. |
| geometry | Curve, surface, point, or mesh geometry, or a record that a geometry node names. |
| attribute | Attribute definition, instance, field name, or value record. |
| group | Group or group-member record. |
| part | Part structure: assembly, instance, and placement. |
| auxiliary | List, list block, key, or world record. |

| Type | Name | Family |
| ---: | --- | --- |
| 10 | ASSEMBLY | part |
| 11 | INSTANCE | part |
| 12 | BODY | topology |
| 13 | SHELL | topology |
| 14 | FACE | topology |
| 15 | LOOP | topology |
| 16 | EDGE | topology |
| 17 | FIN | topology |
| 18 | VERTEX | topology |
| 19 | REGION | topology |
| 29 | POINT | geometry |
| 30 | LINE | geometry |
| 31 | CIRCLE | geometry |
| 32 | ELLIPSE | geometry |
| 38 | INTERSECTION | geometry |
| 40 | CHART | geometry |
| 41 | LIMIT | geometry |
| 45 | BSPLINE_VERTICES | geometry |
| 50 | PLANE | geometry |
| 51 | CYLINDER | geometry |
| 52 | CONE | geometry |
| 53 | SPHERE | geometry |
| 54 | TORUS | geometry |
| 56 | BLENDED_EDGE | geometry |
| 59 | BLEND_BOUND | geometry |
| 60 | OFFSET_SURF | geometry |
| 67 | SWEPT_SURF | geometry |
| 68 | SPUN_SURF | geometry |
| 70 | LIST | auxiliary |
| 74 | POINTER_LIS_BLOCK | auxiliary |
| 79 | ATT_DEF_ID | attribute |
| 80 | ATTRIB_DEF | attribute |
| 81 | ATTRIBUTE | attribute |
| 82 | INT_VALUES | attribute |
| 83 | REAL_VALUES | attribute |
| 84 | CHAR_VALUES | attribute |
| 85 | POINT_VALUES | attribute; geometry (polyline positions) |
| 86 | VECTOR_VALUES | attribute |
| 87 | AXIS_VALUES | attribute |
| 88 | TAG_VALUES | attribute |
| 89 | DIRECTION_VALUES | attribute |
| 90 | GROUP | group |
| 91 | MEMBER_OF_GROUP | group |
| 98 | UNICODE_VALUES | attribute |
| 99 | FIELD_NAMES | attribute |
| 100 | TRANSFORM | geometry (mesh placement); part (instance placement) |
| 101 | WORLD | auxiliary |
| 102 | KEY | auxiliary |
| 120 | PE_SURF | geometry |
| 121 | INT_PE_DATA | geometry |
| 122 | EXT_PE_DATA | geometry |
| 124 | B_SURFACE | geometry |
| 125 | SURFACE_DATA | geometry |
| 126 | NURBS_SURF | geometry |
| 127 | KNOT_MULT | geometry |
| 128 | KNOT_SET | geometry |
| 130 | PE_CURVE | geometry |
| 133 | TRIMMED_CURVE | geometry |
| 134 | B_CURVE | geometry |
| 135 | CURVE_DATA | geometry |
| 136 | NURBS_CURVE | geometry |
| 137 | SP_CURVE | geometry |
| 141 | GEOMETRIC_OWNER | geometry |
| 163 | HELIX_CU_FORM | geometry |
| 184 | HELIX_SU_FORM | geometry |
| 185 | POLYLINE_DATA | geometry |
| 189 | PSM_MESH | geometry |
| 190 | INTEGER_TOOTH | geometry |
| 191 | INTEGER_COMB | geometry |
| 192 | VECTOR_TOOTH | geometry |
| 193 | VECTOR_COMB | geometry |
| 200 | POLYLINE | geometry |
| 201 | MESH | geometry |
| 204 | INTERSECTION_DATA | geometry |

A schema field states a node class as its pointer-class word. The class names
the referenced entity family, and the field type fixes the width.

A system attribute definition uses the §7 attribute nodes. It states a name, a
type identifier, action codes, legal-owner flags, and field codes; its
instances state the §7 value lanes.

The primary framing of §2 reports each framed node family that no consumer
reads, except the four families whose records name nodes and state no values of
their own. A LIST (70) states a list header: its owner, its neighbours, its
lengths, and its blocks. A POINTER_LIS_BLOCK (74) states the entries of one
list. A WORLD (101) states the model roots and the identity counters. A
GEOMETRIC_OWNER (141) states the owner, the two ring neighbours, and the shared
geometry of one carrier. Every node these records name keeps the record of its
own type, and none of the four holds a coordinate, a name, or a count of model
content, so the framing reports no fact for them. The family column names
GEOMETRIC_OWNER as geometry because a geometry node names it: the `owner`,
`next`, `previous`, and `shared_geometry` fields of §4.3 are references, and no
face or edge borrows a value from the ring. A carrier that no emitted face,
edge, or construction references keeps whatever its own family charges. The other unread families state model content, and each reports one fact
per stream and node type: ASSEMBLY (10) and INSTANCE (11) state part structure,
KEY (102) states the name of a procedural form, PE_SURF (120), INT_PE_DATA
(121), EXT_PE_DATA (122), and PE_CURVE (130) state a procedural surface or
curve, and HELIX_CU_FORM (163) and HELIX_SU_FORM (184) state a helix by its
axis, hand, turns, and pitch. §2.1 gives the fields of the LIST,
POINTER_LIS_BLOCK, and WORLD records. These are the fields of the other
families: types 163 and 184 take their lists from schema 13006, and every other
row holds in both base lists.

| Type | Name | Effective fields in wire order |
| ---: | --- | --- |
| 102 | KEY | variable character `string` |
| 120 | PE_SURF | u32 `node_id`; pointers `attributes_features` 1019, `owner` 1007, `next` 1006, `previous` 1006, `geometric_owner` 141; bytes `sense`, `type`; pointers `data` 1027, `tf` 100, variable pointer array `internal_geom` 1028 |
| 121 | INT_PE_DATA | u32 `geom_type`; pointers `real_array` 83, `int_array` 82 |
| 122 | EXT_PE_DATA | pointers `key` 102, `real_array` 83, `int_array` 82 |
| 130 | PE_CURVE | u32 `node_id`; pointers `attributes_features` 1019, `owner` 1010, `next` 1008, `previous` 1008, `geometric_owner` 141; bytes `sense`, `type`; pointers `data` 1027, `tf` 100, variable pointer array `internal_geom` 1028 |
| 141 | GEOMETRIC_OWNER | pointers `owner` 1003, `next` 141, `previous` 141, `shared_geometry` 1003 |
| 163 | HELIX_CU_FORM | vectors `axis_pt`, `axis_dir`; byte `hand`; interval `turns`; reals `pitch`, `gap`, `tol` |
| 184 | HELIX_SU_FORM | vectors `axis_pt`, `axis_dir`, `point`; byte `hand`; interval `turns`; reals `pitch`, `tol` |

### 4.4 Layout-table scope

The layout table in `docs/layouts/parasolid.toml` holds fixed numbers: the
§4.1 record lengths, the §4.2 Deltas framing, the §5.1 topology field maps,
the carrier payload prefixes of §6.1 to §6.4, and the B-spline payload records
of §6.7. Variable-length families stay in this specification: the transmit
header with its length-prefixed description and schema strings, the Deltas
header tail, the §7 attribute nodes, and the §6.6 mesh pools. The table gives
these no fixed offsets.

## 5. Topology

### 5.1 Ownership graph

```text
body → shell → [region] → face → loop → fin → edge → vertex → point
                                    ↑ face → surface, edge → curve
```

**Common header** for analytic curve/surface types 30–32, 50–54: `attributes +8`, `owner +10`, `next +12`, `previous +14`, `group +16`, `sense +18`. For an analytic surface, `sense +` keeps the stored frame normal and `sense -` reverses it. The owning FACE's sense composes with the surface sense, so a reversed surface sense reverses the face orientation relative to the stored frame.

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
| SHELL (13)  | `node_id +4`, `attributes +8`, `body_ref +10`, `next_shell +12`, `first_face +14`, sentinels `+16/+18` (=1), `region_ref +20`, `face_anchor +22` (`1` or a FACE)                                                 |
| FACE (14)   | `attributes +8`, `tolerance:f64 +10`, `next_face +18`, `prev_face +20`, `loop +22`, `shell +24`, `surface +26`, `sense +28`, `next_on_surface +29`, `prev_on_surface +31`, `next_front +33`, `prev_front +35`, `front_shell +37` |
| LOOP (15)   | `attributes +8`, `fin +10`, `face +12`, `next_loop +14`                                                                                                                                                                          |
| EDGE (16)   | `attributes +8`, `tolerance:f64 +10`, `fin +18`, `prev_edge +20`, `next_edge +22`, `curve +24`, `next_on_curve +26`, `prev_on_curve +28`, `owner +30`                                                                            |
| FIN (17)    | `attributes +4`, `loop +6`, `forward_fin +8`, `backward_fin +10`, `vertex +12`, `other_fin +14`, `edge +16`, `curve +18`, `next_at_vertex +20`, `sense +22`                                                                      |
| VERTEX (18) | `attributes +8`, `fin +10`, `prev_vertex +12`, `next_vertex +14`, `point +16`, `tolerance:f64 +18`, `owner +26`                                                                                                                  |
| POINT (29)  | `attributes +8`, `owner +10`, `next +12`, `prev +14`, `xyz:3×f64 +16` (meters)                                                                                                                                                   |
| REGION (19) | `node_id +4`; referenced by SHELL                                                                                                                                                                                                |

A FACE `sense` of `+` (`2b`) keeps the orientation of its surface and `-` (`2d`) reverses it. In a record that the schema frames, a FACE `sense` byte of another value reads forward: the face keeps the forward sense, and the projection reports the FACE. A FACE that a tag scan finds without a schema frames only with `sense` `+` or `-`.

An edge FIN has `sense` `+` (`2b`) or `-` (`2d`) and a non-null `edge`, and bounds the EDGE that `FIN.edge` names; `+` reads forward and `-` reads reversed. A vertex-loop FIN has `sense` `?` (`3f`), `forward_fin` and `backward_fin` equal to its own xmt, null `other_fin`, and null `edge`; its `vertex` names the VERTEX at which its LOOP bounds the face. A vertex-loop FIN is the single FIN of its LOOP. The vertex-loop form is the complete grammar of a FIN with `sense` `?`, so a FIN with `sense` `?` of another form frames no FIN. An isolated loop is one vertex. Its single FIN is a vertex-loop FIN, or a FIN with `sense` `+` or `-` that is its own forward and backward partner, states null `other_fin`, `edge`, and `curve` references, and names a vertex. The isolated loop's boundary is that vertex. BODY and REGION ownership records admit
by identity and span; their payload field contract belongs to typed projections.

FACE (`00 0e`), LOOP (`00 0f`), EDGE (`00 10`), FIN (`00 11`), VERTEX
(`00 12`), and POINT (`00 1d`) nodes have a primary framing and a Deltas
framing. In both framings the node body follows the type tag and the optional
first-use `ff`, and a body offset is the table offset above less two. The body
starts with the node's XMT identity at body +0. FACE, LOOP, EDGE, VERTEX, and
POINT store `node_id:u32` at body +2, and their first pointer is at body +6. A
FIN has no `node_id`, and its first pointer is at body +2. The primary framing
stores each pointer as an encoded index (§1). With every index small, the
primary bodies are 37 (FACE), 14 (LOOP), 30 (EDGE), 21 (FIN), 26 (VERTEX), and
38 (POINT) bytes long. The Deltas framing stores the identity and `node_id`
with the same widths and each later pointer as a status-framed pointer (§1),
`[hi][lo][01]` for a small index. With every index small, the Deltas bodies
have these lengths and fixed-width field offsets:

| Node   | Body length | Fixed-width fields                |
| ------ | ----------: | --------------------------------- |
| FACE   |          48 | `tolerance +9`, `sense +32`       |
| LOOP   |          18 | none                              |
| EDGE   |          38 | `tolerance +9`                    |
| FIN    |          30 | `sense +29`                       |
| VERTEX |          32 | `tolerance +21`                   |
| POINT  |          42 | `xyz:3×f64 +18`                   |

A FACE, EDGE, or VERTEX with no stated tolerance holds the missing-tolerance
sentinel `c2 bc 92 8f 99 6e 00 00` in `tolerance`: in a FACE or EDGE at body +8 in
the primary framing and at body +9 in the Deltas framing, and in a VERTEX at body
+16 and +21. Each large index moves the fields after
it by two bytes in both framings.

The compact topology readers name the primary framing `bare` and the Deltas
framing `tripled`. With every index small, each body has these fields. `refs`
is the run of pointers after the fixed-width fields before it, in the order of
the node layout table above; `surface_front_refs` is the FACE run from
`next_on_surface`; `owner` is the VERTEX `owner` pointer. A `u16` pointer is the
primary small index and a `bytes[3]` pointer is the Deltas `[hi][lo][01]` cell.

| Record | Body length | Body fields |
| ------ | ----------: | ----------- |
| `face_bare` | 37 | `identity +0` (u16), `node_id +2` (u32), `attributes_head +6` (u16), `tolerance +8` (f64), `refs +16` (u16[5]), `sense +26` (u8), `surface_front_refs +27` (u16[5]) |
| `face_tripled` | 48 | `identity +0` (u16), `node_id +2` (u32), `attributes_head +6` (bytes[3]), `tolerance +9` (f64), `refs +17` (bytes[15]), `sense +32` (u8), `surface_front_refs +33` (bytes[15]) |
| `loop_bare` | 14 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (u16[4]) |
| `loop_tripled` | 18 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (bytes[12]) |
| `edge_bare` | 30 | `identity +0` (u16), `node_id +2` (u32), `attributes_head +6` (u16), `tolerance +8` (f64), `refs +16` (u16[7]) |
| `edge_tripled` | 38 | `identity +0` (u16), `node_id +2` (u32), `attributes_head +6` (bytes[3]), `tolerance +9` (f64), `refs +17` (bytes[21]) |
| `fin_bare` | 21 | `identity +0` (u16), `refs +2` (u16[9]), `sense +20` (u8) |
| `fin_tripled` | 30 | `identity +0` (u16), `refs +2` (bytes[27]), `sense +29` (u8) |
| `vertex_bare` | 26 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (u16[5]), `tolerance +16` (f64), `owner +24` (u16) |
| `vertex_tripled` | 32 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (bytes[15]), `tolerance +21` (f64), `owner +29` (bytes[3]) |
| `point_bare` | 38 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (u16[4]), `xyz +14` (f64[3]) |
| `point_tripled` | 42 | `identity +0` (u16), `node_id +2` (u32), `refs +6` (bytes[12]), `xyz +18` (f64[3]) |

**The chains of a body.** `next_shell` links the SHELLs of one REGION. The BODY owns
each non-wireframe EDGE and each VERTEX of its faces, and `next` and `previous` link
them in the chains that BODY `edge` and `vertex` head. VERTEX `fin` heads the chain
of the FINs whose `vertex` is that VERTEX, linked through `next_at_vertex` and closed
with null. A surface names a FACE that lies on it as owner, and a POINT names its
VERTEX. A curve on an EDGE names the EDGE. When the curve is a TRIMMED_CURVE, the
TRIMMED_CURVE names the EDGE, and its basis curve names the BODY. A curve on a FIN
names the FIN. The basis curve of a TRIMMED_CURVE on a FIN names the BODY, unless it is
on an EDGE. All these curves are in the chain that BODY `boundary_curve` heads. The
B_CURVE in the parameter space of an SP_CURVE has no owner and is in no chain. A FACE
of a sheet body has the same SHELL in `shell` and `front_shell`, and its REGION has
type `V`.

**The rings on a carrier.** The FACEs on one surface are a ring through
`next_on_surface` and `prev_on_surface`, and the EDGEs on one curve through
`next_on_curve` and `prev_on_curve`. A FACE or an EDGE that is alone on its carrier
has null in both fields. A TRIMMED_CURVE depends on its basis curve, and an SP_CURVE on
its surface, through a GEOMETRIC_OWNER (141): `owner` names the dependent curve,
`shared_geometry` the basis curve or the surface, and `geometric_owner` of the basis
curve or the surface one GEOMETRIC_OWNER. The GEOMETRIC_OWNERs of one curve or one
surface are a ring through `next` and `previous`. A ring of one names itself.

**Several bodies.** Node 2 of a transmit stream of one body is the BODY. In a stream
of several bodies without an ASSEMBLY, node 2 is a POINTER_LIS_BLOCK (74) whose
`entries` name the BODYs.

A **body-shape SHELL** requires the invariant fields `+16/+18` to equal `1`, non-null `body_ref` and `region_ref`, and a resolvable `first_face`. With null `face_anchor`, `FACE.next_face` defines a finite ownership chain whose members back-reference the SHELL. With a non-null `face_anchor`, the SHELL is that of a sheet: `first_face` heads the chain of its back faces and `face_anchor` that of its front faces, so each FACE is in both chains, and the two can start at different faces. Every FACE that back-references the SHELL belongs to it. The body and region references remain ownership identities when the stream omits the corresponding BODY or REGION record. The `attributes` field is the null reference or names the attribute list of the SHELL, and takes no part in the ownership. FACE and EDGE `tolerance` decode as the sentinel `-3.14158e13` (`c2 bc 92 8f 99 6e 00 00`) or a positive finite meter value whose converted millimeter value is finite. The format imposes no magnitude bound on a tolerance. `FIN.curve` is non-null only on tolerant edges (tolerant-edge trims use TRIMMED_CURVE→SP_CURVE). A corner of a LOOP at a pole of its surface is a VERTEX between two FINs. No EDGE states the pole.

In a SHELL with wire or free-vertex members, field `+16` (`edge`) heads the shell's wireframe-edge chain and field `+18` (`vertex`) heads its free-vertex chain, each linked through `next`. When the vertex that `SHELL.vertex` names has `owner` equal to the shell, its `next` chain can continue through the enclosing body's vertex list into vertices owned by another shell or by the body. Only vertices in that chain whose `owner` equals the shell transfer as free vertices of that shell.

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
| edges    | one per EDGE node; `FIN.vertex` is the vertex at the end of its FIN, and a FIN begins at `FIN.other_fin → FIN.vertex`, or at `FIN.backward_fin → FIN.vertex` when `other_fin` is null; a forward `EDGE.fin` runs along its EDGE and a reversed one against it; the EDGE runs along its curve when the curve's common-header sense is `+` and against it when the sense is `-`; canonical start/end order follows the curve direction and each coedge sense is relative to that order; the carrier resolves through non-null `EDGE.curve`, otherwise through the first `FIN.curve` in radial order from `EDGE.fin` that resolves to a carrier |
| loops    | walked from `FACE.loop` through the null-terminated LOOP chain; each FIN ring closes at its first FIN with reciprocal forward/backward links; when every FIN of a ring states a `forward_fin` but a `forward_fin` names no FIN of the LOOP whose `backward_fin` returns, the ring that the `backward_fin` links close is the ring, the unpaired `forward_fin` is not read, and the loss names the assumption; non-null partner FINs reciprocally reference one another and carry the same EDGE; a ring of one isolated FIN bounds the loop by its vertex; a LOOP whose ring does not resolve is omitted from its FACE, and a FACE from which a LOOP is omitted, or whose loop chain does not resolve, is partial |
| faces    | one per FACE node, with resolved surface when available                                                                                                                                                                                                                                                                                    |
| bodies   | one per validated body-shape SHELL                                                                                                                                                                                                                                                                                                         |

POINT is a geometric carrier. It becomes a topological vertex only through a validated `FIN.vertex → VERTEX.point` path. An unreferenced POINT is not a free vertex of an existing body.
Distinct fixed analytic carrier records retain physical record order within each point, surface, or curve family. A graph-bounded fixed analytic carrier and a scanner candidate at the same type-tag offset are one carrier; graph framing and XMT identity are authoritative.
An EDGE belongs to the assembled B-rep only when a FIN in a fully resolved owned LOOP references it.
If either endpoint's `FIN.vertex → VERTEX.point` path does not resolve, the EDGE and its dependent loop are omitted. The only coincident-endpoint exception is the explicit closed null-FIN witness: both FIN vertex references are null, both FIN links self-reference, and the FIN is its own forward and backward partner. On a closed laminar EDGE, `EDGE.fin` can name the loopless FIN, which states a null vertex, a null loop, and null links; its partner FIN of the same EDGE is then the witness. The vertex of a closed null-FIN EDGE is the curve point at its first trim limit, or at the start of the curve domain without trim limits, and the trim limits validate against that vertex. It is also the point that both `point_1` and `point_2` of the TRIMMED_CURVE state (§6.4). Where those are two points, or miss the curve point by more than the largest of the EDGE tolerance, the tolerance of an SP_CURVE to the original curve that carries the EDGE, and the linear resolution, plus the chordal error of a CHART that carries the EDGE, the loss `topology.ring-edge-start-conflict` states it and the curve point stays the vertex. Where the curve has no point there, for example on a BLEND_SURF without a solved section, the stored point is the vertex if the two stored points are one, and the EDGE is omitted if they are not.
A non-null endpoint that has no resolved POINT remains unresolved; it does not
become the other endpoint or a ring-edge witness. A null `FIN.other_fin`
selects the forward-FIN fallback. Procedural-curve endpoint witnesses use the
same partner-FIN incidence as the assembled EDGE.
An unresolved carrier placeholder belongs to the transferred model only when an
emitted FACE or EDGE references it. Fixed-record scanner candidates outside the
resolved body closure do not create free unknown carriers.
An edge's two serialized trim limits are an unordered interval. Canonical start/end order follows evaluation at the ascending limits. A periodic interval is then normalized by reducing its start modulo `2π` and preserving its nonnegative sweep; a seam-crossing interval therefore ends above `2π`. A start within `1e-9` rad below `2π` becomes 0, because the angle of a vertex at the reference direction rounds to either side of it.
The interval binds to the referenced typed curve when evaluating its two limits reaches the edge vertices within the coincidence allowance of [cadir-v11.md](../cadir-v11.md) part 10: the largest of the edge and vertex tolerances (using the linear tolerance for any that states none), plus the cache-fit tolerance of the curve, plus `2⁻⁴⁴` times the largest coordinate magnitude across the vertices and curve ends, and at least the larger of `0.01 mm` and the linear tolerance. A writer can state a VERTEX tolerance that equals the distance from the vertex to the end of its EDGE. The text stream rounds both, and the distance can then exceed the tolerance in the last digit. Trim limits on a non-periodic B_CURVE basis clamp to its active knot domain, and the clamped limits bind under the vertex rule above. Trim limits on a procedural basis whose solved cache is a non-periodic B-curve clamp to the knot domain of that cache in the same way. Trim limits that leave the knot domain of a periodic B_CURVE basis by more than `1e-6 · (1 + m)`, where `m` is the larger magnitude of the two domain ends, do not bind and follow the rule below for unbound trim limits. When stated trim limits fit in both directions, the direction stated by the curve senses and FIN sense stands if the curve states a sense; without a curve sense, the direction whose ends are closer to the vertices holds, or the FIN sense when both are equally close. If stated trim limits fit only in reverse, the EDGE reverses, whether or not the curve states a sense. When stated trim limits miss on a degree-one INTERSECTION chart over two analytic supports, the EDGE keeps its trim limits under these conditions: each limit evaluates within the coincidence allowance of the chart point closest to its vertex (using those chart foot positions in the allowance for orientation), each vertex lies within the allowance (using the vertex positions) of both supports, and each vertex lies no farther from the chart than the allowance plus the largest support distance of its closest chart point and of the midpoint of that chart span; the EDGE tolerance becomes at least the largest distance from a vertex to its edge end, and the decoder reports `topology.edge-interval-off-chart` with the edge and gap. An EDGE with stated trim limits and no decoded curve (absent or an unresolved placeholder) has no parameter range and reports `topology.edge-interval-curve-absent` with the edge; an EDGE with no decoded curve and no stated trim limits has no parameter range and charges no edge-interval loss. Otherwise, for an EDGE with a decoded curve that states no trim limits, or whose stated trim limits miss or do not bind (and the off-chart reading does not apply): (1) if the curve has a parameter domain (an explicit curve range or a non-periodic B-curve knot domain) and the domain ends meet the vertices only in reverse (or closer in reverse without a curve sense), the EDGE takes the curve domain and reverses, and the vertex readings below do not run; (2) else, if the domain misses on an open degree-one B-curve with positive weights, the decoder tries the control-polyline vertex range described in the next paragraph, and if it succeeds, the EDGE takes that range and direction; (3) else, on a vertexless ring EDGE over a periodic or closed non-periodic B-curve, the EDGE takes the closed domain of that curve (from its first knot for a periodic curve, or its active knot domain starting at the first knot otherwise) and keeps its sense direction; (4) else, on a non-periodic B-curve, the decoder searches the vertices on the curve, first under the inverse coordinate tolerance `max(1e-6 mm, scale · 8ε)` (where `scale` is the largest coordinate magnitude across the control points and target), and if either vertex is not unique there, then under the coincidence allowance of part 10, and if both vertices resolve to distinct parameters, the EDGE takes that range and direction (even if the domain also met the vertices forward, because an allowance as large as the EDGE lets both directions fit and shows nothing); (5) else, on a circle or ellipse (when no domain range already bound in reverse), if both vertices lie on the curve within `max(vertex tolerance, 1e-5 mm)` (not the coincidence allowance of part 10), off the axis, and either within `1e-5 mm` of each other (giving a full turn) or at distinct angles, the EDGE takes the forward arc between them and keeps its sense direction (from the curve and FIN senses when a curve sense is stated, or from the FIN sense alone otherwise); (6) else, if stated trim limits missed and a parameter domain met the vertices forward, the EDGE takes that curve domain and the direction chosen on it (the stated direction when a curve sense is stated, the closer direction or FIN sense otherwise, or forward if only forward fit). A line without trim limits (or a degenerate pole curve or cacheless lifted surface curve) has no parameter range and charges no edge-interval loss. A periodic B-curve without trim limits that is not a vertexless ring, a circle or ellipse without trim limits whose vertices do not select an arc, and a non-periodic B-curve without trim limits whose vertices do not select one range keep their curve without a parameter range and report `topology.edge-interval-unresolved` with the edge and reason. An EDGE with a decoded curve whose stated trim limits fail to bind under any reading keeps its curve without a parameter range and reports `topology.edge-interval-dropped` with the edge and reason. An EDGE whose stated trim limits are replaced by a vertex range or by the curve domain reports `topology.edge-interval-reanchored` with the edge, why the trim failed, and the source of the replacement range. Where an EDGE on a solved B-curve with distinct vertices and an open control polygon (first and last poles farther apart than `1e-6` times the control-polygon length, without checking periodicity) has no parameter range, it reverses when its end vertex lies before its start vertex along the control polygon.
When the domain ends of an open degree-one non-periodic B-curve with positive weights (polynomial or rational), such as an intersection chart, miss the EDGE vertices, the decoder first tries the control-polyline vertex range. Each vertex maps to the closest point of the control polyline using the coincidence allowance of part 10. The chords within that allowance of a vertex must form one consecutive run, with the shared corner pole between consecutive matching chords within twice the allowance of the vertex; the closest point in that run gives the vertex parameter. The two vertex parameters, in ascending order, are the derived EDGE range; a start parameter above the end parameter reverses the EDGE. This polyline reading declines a closed polyline, a vertex with no run or more than one run (or a corner past twice the allowance), and two equal parameters. The non-periodic B-curve vertex search described above then runs next, so a closed non-periodic polyline or a vertex that is unique under the tighter inverse coordinate tolerance can still obtain a range there.

A closed intersection chart has no fixed start. When the FIN and curve senses run an EDGE through the end of its parameter interval, the host reads the chart from one of its points outside the EDGE arc (`sldprt.md` §7.3). It does not take the other arc between the two vertices. This reading assumes that the senses give the arc, and the host reports it (`geometry.carrier-assumed` or `intersection.seam-arc-assumed`).
For a procedural carrier without a solved evaluator, the ascending native trim
interval remains authoritative and FIN incidence supplies endpoint order. Lack
of an evaluator does not replace an exact procedural construction with an
unknown carrier.

An EDGE may carry null curve reference `1` with a finite tolerance. When every
FIN of the EDGE has a null `FIN.curve`, this is a tolerant intersection edge: its carrier is the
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
A null `EDGE.curve` may instead have a non-null `FIN.curve` on one of its FINs.
`EDGE.fin` names an arbitrary FIN of the EDGE. The carrier path is the first
`FIN.curve` in radial order from `EDGE.fin` (`EDGE.fin`, then its `other_fin`
chain) that resolves to a 3D curve or a parameter-space curve. When it resolves through
`TRIMMED_CURVE → SP_CURVE` whose original 3D curve is null, the SP_CURVE's
surface and pcurve define a procedural parametric surface curve. Its finite
domain is the trim interval, or the solved NURBS pcurve knot domain when the FIN
references the SP_CURVE directly. Each FIN of a tolerant edge can carry its own
curve. When the curve of the first FIN does not resolve, the curve of the radial
partner FIN is the carrier path.
A surface curve built from a `FIN.curve` runs in increasing pcurve parameter.
The FIN that names the curve runs with it when its `TRIMMED_CURVE` has
`parm_1 < parm_2`, or, for a direct `SP_CURVE`, when the curve sense is `+`;
otherwise it runs against it. The EDGE's vertex order and the senses of its
coedges follow from that direction and the sense of that FIN.
A FIN pcurve attaches to a coedge only when its `SP_CURVE.surface` and the
owning `FACE.surface` reference the same surface in the same physical stream.
Coincident surface geometry does not establish this identity. Evaluation
through that surface must also reach both edge vertices within the largest of
the edge, vertex, and pcurve fit tolerances and the modeller linear precision
`1.0e-8` m. A blend surface evaluates through the support lanes of its spine
and of the spines of its blend supports, and the allowance on a blend adds the
cache fit tolerances of the spines below it. A spine lane that §6.3 completes
takes part in this evaluation. A pcurve whose ends evaluate and miss the
vertices of a curved edge does not attach. When that surface does not
evaluate at the pcurve ends, the pcurve attaches by the FIN reference. A pcurve carried on a different
support remains part of the procedural curve construction but is not attached
to that face. This relation also applies to plane and quadric supports without
a chart. The serialized pcurve's control points, weights, and knots define its
parameter-space interior; endpoint inversion does not define that interior.
A coedge pcurve taken from an intersection side carries the intersection
parameter range as its pcurve range when that range differs from the pcurve's
knot domain.
The BODY `body_type` byte is the kind of the body: `1` solid, `2` wire, `3` sheet, and `6` general. A body whose BODY record states another value, or whose BODY record is not stored, is solid when each assembled EDGE has as many `+` FIN uses as `-` FIN uses in that body. A body with faces and any other balance of edge uses is a sheet body. A body without faces is a wire body.

A SHELL, LOOP, FIN, or EDGE reference that stores node `0` names no node: it is the null reference. An EDGE whose FIN reference is null takes the first FIN, in physical order, that names the EDGE.

The REGION type follows its optional frame pointer. The S or V type after that pointer selects the solid or void side of the shell-role graph. The first REGION of a BODY is the infinite void. A manifold solid boundary FACE names its solid shell in the back-side links and its void shell in the front-side links. Reciprocal face chains pair the shells on the two sides of each boundary. If the FACE has a null front-shell cell, a unique complete front chain supplies its owner when the corresponding back chain names the same faces. A boundary paired to the infinite void is the exterior of its solid REGION. In a tree rooted at the infinite void, the shell toward the root bounds the exterior and the shells toward finite void regions bound cavities. The same rule applies to a general BODY with a complete manifold region graph. A shell whose role the face chains do not establish keeps its position in the REGION shell chain, and the REGION states its shells unclassified.

A SHELL whose BODY reference is null belongs to the BODY that its REGION names. A SHELL that lists a FACE that does not transfer states its members in the partial form. A SHELL whose faces all do not transfer stays in its REGION as a partial shell. A SHELL whose transferred faces fall into pieces that share no edge is one shell per piece. The faces of a SHELL link up with a body when the SHELL names a REGION that names a stored BODY and the SHELL names that BODY or no body, or when the SHELL names a body, whose BODY record the stream can omit (§5.1). Where the BODY, REGION, and SHELL nodes do not link up with the faces, the faces form one derived body and one region, with one shell per piece of faces that share edges. Where no SHELL names a face, the faces whose SHELL reference is null are the faces of that derived body. A stream that holds FACE records and emits no face reports the loss `topology.faces-not-emitted`, at error level, with the number of FACE records and the condition that its SHELL records break. A derived region of more than one shell leaves its shells unclassified, because no node states which shell bounds the outside. The derived body has the kind that the BODY nodes linked to a REGION state when they agree, and the kind its faces give otherwise. A BODY node is linked to a REGION when that REGION names it in its body field. A BODY node linked to no REGION, such as one that owns only vertices, states nothing about the body of the faces. When a face does not transfer, or a typed FACE node is not stated, each derived shell states its members in the partial form, because no node states which shell held that face.

BODY, REGION, and SHELL records contain no placement reference. POINT coordinates and the origins and axes stored by curve and surface carriers are part-model coordinates. An inline Parasolid body's part placement is therefore the identity transform.

Body-shape SHELL validation: invariant/ref predicate passes; `body_ref` and `region_ref` are non-null; `first_face`→FACE in the SHELL's stream. A null `face_anchor` requires the `FACE.next` walk to close at null with visited faces back-referencing the SHELL. A non-null `face_anchor` names a FACE that back-references the SHELL, as `first_face` does, and selects all FACE records that back-reference it.

**Periodic faces / closed edges.** Parasolid stores a periodic surface as one face. A full-circle/ellipse edge stores no trim interval or wrap-count field and references the bare CIRCLE/ELLIPSE. Its one-FIN loop has `forward_fin == backward_fin == self`. The FIN vertex is either a VERTEX shared by both edge ends or the null reference; the null form's canonical topological point is the analytic curve point at parameter zero. On a closed edge whose carrier is a procedural parametric surface curve, that point is the support surface at the start of the surface curve domain. A BLEND_SURF support gives that point by the canal law of §6.5 at the support parameters of the pcurve start. A pcurve can go on past the end of a spine that closes within the linear resolution but states no period; for the start of a ring EDGE and the ends of its TRIMMED_CURVE, the canal law then takes `u` a whole number of turns back in the domain of the spine. The pcurve of a FIN with a null vertex can start elsewhere on the ring than at that point; it fits the EDGE when its two ends meet on the curve of the EDGE. The full revolution has parameter identity `[0, 2π]`. A vertexless ring EDGE has two FINs with opposite senses and null vertex references, and both FINs name the EDGE. The interval of a TRIMMED_CURVE that bounds a ring EDGE, with its limits in ascending order, spans one revolution of a CIRCLE or ELLIPSE within `1e-9` rad, which allows for the rounding of each limit, or exactly the closed domain of another curve; an EDGE with any other interval, for example a half or a double revolution, is withheld. A FACE that loses a ring EDGE in this way is partial. Each face-owned FIN forms a one-FIN LOOP. On a sheet boundary, the partner of the face-owned FIN is a dummy FIN whose `loop`, `forward_fin`, and `backward_fin` are null. A standalone wireframe ring EDGE has two reciprocal partner FINs with opposite senses whose `loop`, `forward_fin`, `backward_fin`, and `vertex` references are all null and that both name the EDGE. A rangeless B_CURVE ring traverses its effective knot domain, whose evaluated ends coincide. Its canonical topological point is the B_CURVE point at the first knot. The EDGE's curve range is one period from the first knot on a periodic B_CURVE, and the knot domain on another B_CURVE whose domain starts at the first knot. A TRIMMED_CURVE interval that spans one revolution of a CIRCLE or ELLIPSE also forms a ring, and the low limit of the interval fixes its closure point. An EDGE with `curve == 1` has no curve record and is the surface-intersection locus of its incident faces. A FACE that stores no loop on a NURBS surface periodic in both parameters, or on an offset of such a support, covers the complete closed surface; a body whose faces are all such closed whole faces with no edges classifies as solid. Its BODY, REGION, and SHELL links retain their ownership roles.

### 5.4 Part structure

A part is a BODY (12) or an ASSEMBLY (10). An ASSEMBLY holds no topology; it
places other parts through INSTANCE (11) records. The ASSEMBLY base field list
is:

```text
highest_node_id, attributes_features, attribute_chains, list, surface,
curve, point, key, res_size, res_linear, ref_instance, next, previous, state,
owner, type, sub_instance
```

The extended list inserts `lattice` after `list`, `mesh` and `polyline` after
`point`, and appends `mesh_offset_data`. `ref_instance` heads the chain of
INSTANCE records that place this assembly as a part, linked by
`next_of_part` and `prev_of_part`. `sub_instance` heads the chain of INSTANCE
records that this assembly owns, linked by `next_in_part` and
`prev_in_part`. `owner` names the WORLD. `type` `1` is a collective assembly.
An ASSEMBLY that no INSTANCE names as its part is a root part.

The INSTANCE field list is:

```text
node_id, attributes_features, type, part, transform, assembly, next_in_part,
prev_in_part, next_of_part, prev_of_part
```

`part` has pointer class 1005 and names the placed BODY or ASSEMBLY.
`transform` names a TRANSFORM (100); the null value places the part by the
identity. `assembly` names the owning ASSEMBLY. `type` `1` is a positive
instance that places its part. The `sub_instance` chain order is the order of
the instances in their assembly. A BODY's `ref_instance` field heads the
instances that place that body.

An INSTANCE places its part in the coordinate space of its owning assembly by
`p' = scale · R · p + t`. `R` is the TRANSFORM `rotation_matrix` in row-major
order and applies to column vectors. `t` is `translation_vector` in metres.
A `perspective_vector` of three null reals states no
perspective. A nested ASSEMBLY places its own instances inside the placed
space of each instance that places it, so one INSTANCE has one placed use for
each path from a root part.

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

Validity gates: CIRCLE, ELLIPSE, CYLINDER, and SPHERE radii are positive. ELLIPSE has `major >= minor`. CONE reference radius is nonnegative. Each of `sin_half` and `cos_half` is in the open interval (0, 1), and `|sin_half² + cos_half² − 1| ≤ 1e-9`. The half-angle is `atan2(sin_half, cos_half)`. SPHERE has a unit axis. TORUS minor radii are positive, the minor radius can equal or exceed the major radius, and the major radius is nonzero. A TORUS major radius can be negative; that sign selects the opposite parameter handedness. The surface is the torus at the magnitude of the major radius, and the stored parameters `(u, v)` map to it by `(u + π, π − v)`. The face sense is relative to the normal `∂P/∂u × ∂P/∂v` of the stored parameters, which is opposite the normal of the torus at the magnitude of the major radius. A CADIR torus with a reversed parameter frame states the stored normal, so a negative major radius does not change the face sense against it. A LINE direction is a unit vector.

**Self-intersecting TORUS.** A TORUS whose minor radius is at least its major radius is self-intersecting. Let `d` be the distance of a point from the axis and `h` its signed distance along the axis. The point set is the outer sheet `(d − R)² + h² = r²` and the inner sheet `(d + R)² + h² = r²`, for the major radius `R` and the minor radius `r`. The parameterization covers both sheets: where `R + r·cos v` is negative, `u` names the point at `u + π` on the inner sheet. A point of the surface lies on one sheet, except on the axis, where the sheets meet. A circle coaxial with the torus lies on one sheet, and its constant-minor-angle pcurve states that sheet's latitude and its half-turn phase.

**SWEPT_SURF (67):** `section` ref `+19`, `sweep:v` at `+21`, and `scale:f64 +45` in meters, which can be null or zero when unset. The surface translates the section curve along the unit `sweep` direction. `scale` is the least curvature radius of the section, and does not scale the sweep: for a CIRCLE its radius, for an ELLIPSE `minor² / major`, and for a B_CURVE the least radius at the midpoints of its nonempty knot spans, or the least radius at its two ends. A section without curvature has the `scale` `1e4`. A parameter-space curve on a SWEPT_SURF states `u` as the section curve parameter and `v` as the distance along `sweep` in metres; a LINE section parameter is a distance in metres. The record states no bounds, so a parameter-space curve has its model-space points at the section point of `u` moved by `v` along `sweep`, whether or not a FACE bounds the surface. Where `u` leaves the knot domain of a B_CURVE section that is not periodic, the decoder gives the curve no solved form, and neither where the section is an INTERSECTION or another curve that has only an approximate solved form. The surface normal is `∂P/∂u × ∂P/∂v` in this parameter order. The header sense orients this normal, and the owning FACE's sense composes with it.

**SPUN_SURF (68):** `profile` ref `+19`, `base:v` at `+21`, `axis:v` at `+45`, `start:v` at `+69`, `end:v` at `+93`, `start_param:f64 +117`, `end_param:f64 +125`, `x_axis:v` at `+133`, and `scale:f64 +157`, in meters. The surface revolves the profile curve about the axis through `base`. Finite `start_param` and `end_param` values bound the profile curve; null `start`, `end`, `start_param`, and `end_param` values leave the profile unbounded. A parameter-space curve on a SPUN_SURF states `u` as the profile curve parameter and `v` as the revolution angle in radians, with angle zero at the profile; a LINE profile parameter is a distance in metres. The surface normal is `∂P/∂u × ∂P/∂v` in this parameter order. The header sense orients this normal, and the owning FACE's sense composes with it.

**OFFSET_SURF (60):** discriminator byte `+19` (`V`/`I`/`U`), `true_offset:u8 +20` (`0`/`1`), base surface ref `+21`, finite `offset_distance:f64 +23` (meters). The discriminator values are `V` valid, `I` invalid, and `U` unchecked. The discriminator records the surface check status. `true_offset` is an unused serialized logical field. Neither field selects U/V parameter reversal; OFFSET_SURF inherits its support’s parameterization and has the same surface sense as its support. A parameter-space curve on an OFFSET_SURF states the parameters of its recursive support in the units of that support. The signed distance follows the support’s sense-oriented normal. Surface `P = base(u,v) + offset_distance · unit_normal(u,v)`. A zero distance gives the support surface with the same parameterization and normal; its point equals the support point, also at a degenerate support normal. The validity check and the distance are independent fields. The OFFSET_SURF normal is `∂P/∂u × ∂P/∂v` in the parameters of its recursive support. The header sense orients this normal, and the owning FACE's sense composes with it. Outside a B_SURFACE support's active knot rectangle, the support extends each end span past the knot domain: the rational polynomial of the end span evaluates at the out-of-domain parameter. The offset at an extended point follows the B_SURFACE-oriented support normal at that extended point. The format imposes no magnitude bound on the finite distance. In the primary schema, `offset_distance` is followed by `scale:f64`, an internal-use field which may be null. The status-framed deltas form continues with one finite `state_scalar:f64 BE`; the null-real sentinel has bits `c2bc928f996e0000`. The state scalar's field role is unassigned. For a B_SURFACE base, the parametric unit normal comes from the rational quotient rule:

```text
Pu = (Au·W − A·Wu)/W²,  Pv = (Av·W − A·Wv)/W²,  normal = normalize(Pu × Pv)
```

An OFFSET_SURF used by a FACE transfers as a procedural surface carrier. The carrier and offset construction reference each other and the carrier references a complete typed source record. The source record retains the discriminator, true-offset flag, base-surface reference, signed millimeter offset, and inflated-stream offset. Model evaluation follows the base reference recursively, computes the normalized parameter-tangent cross product, reverses it over a B_SURFACE whose header sense is `-`, and applies the signed offset; cyclic base graphs do not evaluate.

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
type-135 node. A type-126 descriptor may place its type-45 node directly after
the five references. That node stores a big-endian `u32` value count, its xmt,
and the counted `f64` control values. Its xmt equals the descriptor's
control-value reference. A carrier whose `data` reference is the null token
resolves its control values through the descriptor's control-value reference.
Multiplicity and knot references in type 136 are
sequential encoded xmts, so an extended multiplicity reference shifts the knot
reference. Type 136 admits dimensions 2, 3, and 4; dimension 4 is homogeneous
three-dimensional control data. The periodic, closed, and rational fields are
binary logical bytes; the curve-form field is one byte. A periodic curve is closed,
and a B-surface is closed in each direction in which it is periodic. The curve-form byte
does not select reference cardinality. The status-framed form has three
`ref, 00` entries ordered as control-array, multiplicity, and knot references. Every reference is
non-null and may use compact or extended XMT encoding. The complete form ends
after the knot-reference status.

Control-grid stride = `double_count / (u_pole_count · v_pole_count)`; `3` = non-rational xyz and `4` = rational xyzw. A complete status-reference descriptor's declared vertex dimension and rational logical must agree with that stride. Within one physical stream, each support-record XMT is unique. A merged partition-and-delta view may contain compact and status-framed descriptors with the same XMT. They denote one descriptor only when their degree, pole counts, dimension or directional knot types, distinct-knot counts, and control-value, multiplicity, and knot references agree; any differing field rejects the descriptor. In each direction, degree is less than pole count and multiplicities satisfy `sum(mults) = n_poles + degree + 1`. Pole-grid ordering is u-major.

The type-126 `u_periodic` and `v_periodic` bytes are binary logical flags at `+4` and `+5`, after the optional envelope/index shift. The bytes at `+18` and `+19` are U/V knot-type values, not periodicity flags. Type 136 stores its knot type at `+16` and its periodic logical flag at `+17`. A type-136 dimension-2 carrier is a pcurve and uses the same periodic flag. Knot types use the Parasolid values `1` = unset, `2` = non-uniform, `3` = uniform, `4` = quasi-uniform, `5` = piecewise Bézier, and `6` = Bézier ends. Knot type is admission metadata only; it does not determine rationality, periodicity, parameter direction, or control-grid stride. A type-136 dimension-4 carrier is homogeneous. For other dimensions, rationality comes from the declared rational logical when the descriptor carries one, and otherwise from the control-grid stride. A type-136 dimension-3 carrier with the rational logical set is a pcurve with homogeneous `(u·w, v·w, w)` control points.

Degree, pole-count, and distinct-knot-count fields have no additional numeric ceiling beyond their encoded integer widths. The basis cardinality and the counted control, multiplicity, and knot lanes are the validity bounds. Multiplicity and knot arrays hold at least the distinct-knot count of entries; entries past the declared count are not read. Every distinct knot has a positive multiplicity, and the expanded knot count is exactly `pole_count + degree + 1` in each direction. A control lane holds at least the pole count times the vertex dimension; the read prefix is that length and an allocated tail is zero. A nonzero tail contradicts the declared grid. Every weight is positive.

### 6.3 Procedural intersection curves (type 38)

A type-38 record states a freeform edge curve or a blend rail as a construction relation with branch witnesses. The modern type-38 record has a compact header through sense `+18` and five construction xmt references at `+19,+21,+23,+25,+27`. A first-use declaration that appends `intersection_data` adds a sixth reference at `+29`, and every type-38 record after that declaration in its stream has six references. A type-38 record that no such declaration precedes has six references, except that it has five and ends after `+27` when a record tag is at its sixth reference and no record tag follows it.

The neutral curve carrier references a complete typed source record. The source record retains the five common-header references, orientation sense, construction references, and the type-38 nodetype’s inflated-stream offset. First-use and subsequent instances share one type identity.

A type-38 edit appending the type-204 pointer has this complete declaration:
`00260c43434343434343434343434111696e74657273656374696f6e5f6461746100cc00015a`.
Its final byte is ASCII `Z`, the end of the schema-edit program. The first
instance begins immediately afterward, with compact references in a partition
or plain transmit stream and reference/status pairs in a Deltas stream. A
later unrelated `5a` byte is not an instance of that declaration. Subsequent
instances begin with the ordinary two-byte nodetype `0026`.

`cache_fit_tolerance` belongs to a separately solved 3D curve cache, and states the largest distance between that cache and the exact curve. An intersection represented directly by its procedural construction has no cache-fit tolerance; its incident edge tolerance bounds support-chart completion and transfers to each derived pcurve fit contract. A cache whose tolerance does not exceed the linear resolution `1e-8` m states the exact curve at that resolution.

CHART_s, term-use, support-UV, and blend-bound XMT identities are unique within one physical stream. A duplicate identity rejects that auxiliary relation. A second chart record may supply native parameters and support-UV lanes only when its point count and model-space points agree with the geometric chart within the larger chordal tolerance. Unselected Deltas CHART_s records do not replace primary charts or supply auxiliary geometry inputs.

The stream-local intersection-construction identity is the type-38 XMT. A
first-use schema declaration and an ordinary subsequent nodetype do not create
separate construction families or identity namespaces. A selected image has
one construction per XMT. A duplicate XMT is a second physical record with
that XMT. The first-use instance after a schema declaration is one physical
record. Duplicate XMTs leave that construction unresolved,
including records with identical fields. Record spelling provides no priority. Repeated XMTs in a Deltas aggregate are
images at different main-line marks. Their chart, supports, witnesses and sense
belong to the type-38 node of the replayed state that holds the image (§4.2
"Main-line replay"). Physical order alone does not identify a state; the paired
partition supplies the current image.

The chart/start-term/end-term witness slots `ref[2:5]` carry a chart reference (null `1` or non-null `> 1`) and optional start/end term-use references (`>= 1`), with at least one non-null support in `ref[0..2]`. Pre-11004 schema `1012` omits `chart` (normalized to null `1`) and schema `4039` may also store a null `chart` with non-null term-use references. A closed chart may store null term-use references for both ends. An open chart that leaves either term-use reference null recovers that end from a unique matching carrying EDGE whose endpoints agree with the chart endpoints within the chart allowance, or keeps the chart endpoint as an assumed limit loss when the host permits it. Type-38 common-header `attributes` is null reference `1`. Deltas type-38 pointer fields carry binary status bytes (`00` or `01`); the status is separate from the reference identity.

A topology-referenced record with a non-null chart reference that does not resolve remains a typed unresolved intersection only when at least one serialized support resolves as a surface and its endpoint relation is independently witnessed by both term-use records or by one unique edge-endpoint pair. The all-null witness form remains a typed construction when a serialized support resolves. A type marker with no resolved support, or with a non-null unresolved chart and no endpoint relation, is not an intersection construction.

When the chart is absent, two resolved distinct serialized supports and one
unique carrying EDGE establish a bounded tolerant-intersection relation. The
EDGE supplies its ordered endpoint positions and positive finite tolerance;
when the EDGE tolerance is the missing-tolerance sentinel (as in pre-11004
schemas that omit `EDGE.tolerance`), the linear resolution `1e-5` mm supplies
it. The carrier retains no parameterization or parameter range until both
support charts are established. Missing, repeated, or equal supports, multiple
carrying edges, unresolved endpoint positions, and invalid non-sentinel EDGE
tolerance do not establish this bounded relation.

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
| 0/1 | support surfaces or type-59 bridges (order set by the `0x00cc` marker)                     |
| 2   | `0x28` CHART_s seed/control polyline                                                       |
| 3/4 | `0x29` term_use start / end endpoint                                                       |
| 5   | `0x00cc` values-array (support UV parameters)                                              |

Each support slot names a surface carrier or a type-59 BLEND_BOUND bridge. In a
type-38 record without a support-UV reference, a type-59 bridge can be in the
first support slot.
A surface carrier is a PLANE, CYLINDER, CONE, SPHERE, TORUS, B_SURFACE,
OFFSET_SURF, BLEND_SURF, SWEPT_SURF, or SPUN_SURF record. A bridge in either
slot resolves to its `blend_surface_ref`.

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
the null support slot. When the incident face surfaces contain more than one
such surface, the one surface that a face of every edge on the construction
uses occupies the slot. Two null slots, or several unmatched surfaces with no
single surface common to every edge, do not establish support order and remain
unresolved.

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
The endpoint contract compares the lane ends with the edge vertices. A
serialized lane that its chart validates, and a lane that the opposite-chart
transfer completes, have the chart ends as their lane ends.

**CHART_s (`0x28`):** branch selector and native-parameter certificate:

```text
00 28 [ff] count:u32 BE  xmt
base_parameter:f64  base_scale:f64  chart_count:u32  chordal_error:f64  angular_error:f64
parameter_error[2]:f64   (sentinel pair -31415800000000.0)
count × Hvec              (Hvec block always starts at pre+52, pre = end of count+xmt)
```

The counted description in the physical Parasolid transmit header selects the Hvec row width. The big-endian u32 at offset 2 after `PS` counts the description bytes that start at offset 6. A `TRANSMIT FILE (partition)` description or a `TRANSMIT FILE created` description without a subtype selects **`xyz3`**: 24-byte `(x,y,z)` rows in metres. A `TRANSMIT FILE (deltas)` description selects **`ext11`**: 88-byte `(x,y,z, p3,p4,p5,p6, tx,ty,tz, t)` rows. The schema token and record-local coordinates do not select the width. A malformed or unrecognized description, including `MESH FILE`, does not establish a Hvec layout. Layout selection precedes the semantic checks for a unit tangent and strictly increasing native `t`; failure of those checks does not select another row width. The two ext11 surface-parameter lanes are `(p3,p5)` and `(p4,p6)`. A non-sentinel lane belongs to a support when evaluating every lane pair on that support reproduces the corresponding chart point within `chordal_error` and no other support satisfies the same lane. Two assigned lanes address distinct supports. When exactly one of two complete lanes has a unique support assignment, the other lane belongs to the other distinct support. A sentinel-bearing, multiply matching, non-evaluating, or conflicting lane otherwise supplies no support chart. An `xyz3` chart states no parameter at its points, and the native parameters follow from the points and the curve tangents: `t_0 = base_parameter` and `t_{k+1} = t_k + chord_k · f_k`, with chords in metres, `f_0 = base_scale`, and `f_k = f_{k-1} · cos(T_k, chord_{k-1}) / cos(T_k, chord_k)`, where `T_k` is the tangent of the intersection at point `k`. An `ext11` chart with the same `base_parameter` and `base_scale` stores these values as `t`. Between two chart points the parameter is linear in the foot of the curve point on their chord, so the rate of the parameter along the curve is `f_k · cos(T, chord_k)`, and the rule for `f_k` makes that rate continuous at each chart point. A chart of two points needs no tangent.

The two supports give `T_k`. Where they cross, it is along the cross product of their normals. Where a constant-radius rolling-ball blend touches one of its own supports, that cross product is zero, and the ball gives the tangent. The ball centre is at the signed radius from both supports of the blend and moves along `D`, the cross product of the normals `n` and `m` at its two contacts. The contact on a plane moves along `D`. The contact `P` on a curved support moves along the `V` in its tangent plane for which `V + r · dn(V)` is along `D`, where the centre is `P + r · n` and `dn(V)` is the change of `n` along `V`; on a support of principal curvature `k` in that direction the factor is `1 - r · k` or `1 + r · k` by the sense of `n`. A chart point may lie past the end of the B-spline directrix of a SWEPT_SURF support; the surface goes on there in a straight line along the end tangent of the directrix. The decoder computes a tangent at each point between the first and the last. When one of them has none, all points of that chart keep `t_{k+1} = t_k + chord_k · base_scale`, and `intersection.chart-parameters-assumed` or `geometry.carrier-assumed` counts the chart when a TRIMMED_CURVE or a blend spine reads it. The tangent is that of the blend itself. A B-spline fitted to a blend passes the chart points at the distance of the fit and gives other tangents, so a stream that states a blend FACE by such a B-spline keeps the chart parameters only when the INTERSECTION names a BLEND_SURF as its support. A closed chart has the scale `base_scale` at its stored first point, so a closed chart read from another of its points follows the rule only on each side of the stored one. An `ext11` chart retains its serialized native `t` values; accumulated chords do not replace them. `chordal_error` defines the verification tolerance for chart-hosted carriers. It is a non-negative distance in metres, and any such value is valid, including values of the order of the chart chord length. A zero `chordal_error` states chart chords that lie on the curve. The null real `-31415800000000.0` in `chordal_error` states no chordal error. The chart carrier is then a solved cache with no stated fit tolerance, a chart point matches an endpoint witness or another record of the same chart within the linear resolution `1e-8` m, the support-UV rows of the chart give no pcurve, no TRIMMED_CURVE bounds the chart, and an edge on the chart takes the distances of its vertices from the chart as its tolerance. `chart_count` is at most the Hvec row count `count`, and the first `chart_count` rows are the chart points. `base_parameter` is finite, and `base_scale` is finite and nonzero (on XT `xyz3` charts in schemas that carry the field, the null real `-31415800000000.0` in `base_scale` defaults to unit metre chord speed `1.0` and reports the assumed parameterization when a trimmed curve or blend spine reads the chart; the public `chart_source_records*` scans and `ext11` charts continue to require a finite non-zero `base_scale`). Procedural-spine charts have `chart_count == count`, sentinel `parameter_error`, and finite non-zero `base_scale`. When `xyz3` and `ext11` records have the same xmt, count, and point sequence within the larger chordal error, the `ext11` native `t` sequence and surface-parameter lanes govern the shared chart carrier.

The leading count is positive and the complete Hvec lane is the record boundary. A chart carrier requires at least two distinct model-space points. No additional numeric ceiling applies.

Each physical direct or escaped CHART_s record remains a distinct typed source record, including duplicate XMT records. It retains both counts, all preamble scalars, the sentinel pair, ordered points, ext11 parameter and UV lanes, Hvec layout, framing, and inflated-stream offset. Carrier construction merges compatible duplicate XMT records only after retaining them separately.

**LIMIT (`0x29`, inserted field `term_use`)** records contain a leading count,
XMT, the one-byte limit type and inserted one-byte `term_use` field, and exactly
that many Hvec rows. Their two bytes form the endpoint discriminator. The limit
type is `L` (limit), `H` (help point), `B` (boundary), or `T` (terminator).
Forms `L?`, `H?`, and `B?` have count `1`; forms `TF` and `TS` have count `2`. The count and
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
directly after the limit type. Types `L`, `H`, and `B` have count `1`; type `T`
has count `2`. Form `L` before a coordinate that starts with byte `3f`
has the same two bytes as form `L?`; the form is the one whose rows end at a
record tag.

The first Hvec of every limit type identifies the exact curve endpoint: the
hard limit, boundary point, help point, or singularity. A help point is the
common start and end of a closed curve. Both term slots of the construction
reference the same help-point LIMIT, and the first and last chart points
coincide with it. A terminator's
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
hard-point admission. The hard limit takes the place of that endpoint. Where it
lies past the endpoint of an `xyz3` chart, its parameter goes on from the
parameter of the endpoint by their distance in metres times the scale of the
terminal chord, down at the start and up at the end. A TRIMMED_CURVE stores this
parameter with the limit as its point. When a terminator's singularity lies outside
`chordal_error` of the chart endpoint and its branch point lies within it, the
singularity is the hard limit beyond that chart endpoint: an `xyz3` chart gains
the singularity as its new terminal point, with the parameter that the rule for
`t_k` gives over its chord from the former endpoint. A values array of that construction holds one sample for
each point of the extended chart. When a term reference does not resolve, exactly one EDGE
must carry the intersection curve, both edge vertices must resolve through
VERTEX and POINT, and exactly one ordering must match the chart endpoints
within `chordal_error`. The matching topology point replaces only the missing
term witness. Without that EDGE match the construction stores no curve, unless the
host reads the chart endpoint as the missing end; that reading charges a named
loss (`sldprt.md` §7.3). Direct tagged, `0xff`-escaped, and descriptor-inline record framing
is retained. Within one physical stream a duplicate term-use XMT invalidates
that endpoint identity for carrier construction. Unselected Deltas records do not replace primary endpoint witnesses.

**`0x00cc` values-array** packs support UV samples by marker byte:

| Marker | Packing | Meaning                                                       |
| -----: | ------- | ------------------------------------------------------------- |
|    2/3 | `2·n`   | `(u,v)` on support 0                                          |
|      4 | `4·n`   | `(u0,v0,u1,v1)`: first pair on support 0, second on support 1 |

A lane holds one row for each of the `n` chart points, or `n + 1` rows when the curve crosses a periodic seam of a support; the extra row restates the endpoint in the wrapped parameterization.

The typed source record retains the scalar count, marker, ordered scalar lane, direct/escaped/descriptor-inline framing, and inflated-stream offset. Tuple grouping derives only from the marker and never reorders the serialized lane.

The value `-31415800000000.0` is a missing-parameter sentinel. Preserve the
tuple position and test for the sentinel before converting surface parameter
units. A support UV pair uses the parameter order and units of a parameter-space
curve on the same support surface. On a support with a periodic model parameter,
that parameter of each later lane pair takes the representative, by integral
periods, nearest the preceding lane pair; OFFSET_SURF inherits the periods of
its recursive support, and the first parameter of a BLEND_SURF has the period of
its spine curve. A serialized support lane transfers only when every evaluable lane point
reproduces its corresponding 3D chart point within the effective chart
tolerance. A finite lane that demonstrably misses the chart supplies no support
pcurve and remains eligible for independent inversion or coupled continuation.

CHART_s and its serialized or uniquely topology-backed endpoint witnesses define the bounded 3D carrier independently of the values-array. A null, sentinel-bearing, or count-mismatched values-array omits the corresponding pcurve; it does not invalidate the 3D chart carrier. A missing endpoint without a unique topology-backed match rejects the carrier atomically.

When independent support inversion still leaves a procedural support lane incomplete and that lane retains a finite non-sentinel first parameter pair, a transverse support pair continues the chart-selected intersection branch in the combined parameter space `(u0,v0,u1,v1)`. The retained pair seeds the unresolved support and the first chart point seeds the other inverse parameterization. Each later chart point is inversely mapped on both supports using the preceding corrected pair as the branch seed. Periodic analytic coordinates are lifted by integral periods to the representative nearest the preceding corrected coordinate. A periodic B_SURFACE uses the difference between its active knot-domain endpoints as its period; evaluation and first derivatives reduce an unwrapped coordinate modulo that period. OFFSET_SURF inherits the periods of its recursive support. The null vector of the three-row surface-equality Jacobian supplies the parameter-space tangent, and its mapped model-space direction must agree with the chart chord. When a tangential support pair makes that null vector non-unique, the chart chord independently maps into each support tangent plane; both normalized mapped tangents must reproduce the chord direction within `1e-8`, and identical support identity is rejected. Correction solves the three surface-equality equations plus the predictor's tangent-normal hyperplane. Every corrected support pair evaluates to one common model point and that point lies within `chordal_error` of the corresponding chart point. A rank-deficient predictor that does not already satisfy surface equality, reversed or stationary progress, non-finite steps, non-convergence, or a chart-tolerance failure rejects the coupled derived completion atomically.

A support lane derived from the chart reproduces each CHART_s point within the larger of the chart `chordal_error` and the modeller linear precision `1.0e-8` m.

Each CHART_s point first maps independently through one support carrier's inverse parameterization. Analytic planes, cylinders, cones, spheres, and tori use their closed-form inverse. A SWEPT_SURF and an OFFSET_SURF whose recursive support is a SWEPT_SURF share the sweep direction `d`, and the normal of each is perpendicular to `d`. For a directrix parameter `u`, the sweep parameter of the CHART_s point `p` on either surface is `(p - C(u)) · d / |d|²`. Without a seed, the directrix parameter is the one whose surface point is nearest `p` among evenly spaced samples of the B-curve knot domain or of one turn of a circle or ellipse directrix; a LINE directrix starts at `u = 0`. A SPUN_SURF and an OFFSET_SURF whose recursive support is a SPUN_SURF share the axis. Each profile point has an axial height and an axis distance, its meridian point. Without a seed, the profile parameter is the one whose meridian point is nearest the meridian point of `p` among evenly spaced samples of the B-curve knot domain or of one turn of a circle or ellipse profile. A LINE profile takes the parameters where its meridian point reaches the height of `p`, reaches the axis distance of `p`, and comes nearest the axis. The revolution angle is the signed angle about the axis from the profile point to `p`. Damped Gauss-Newton steps on the surface then refine that start. In each search, a parameter that repeats on a SWEPT_SURF, on a SPUN_SURF, or on an OFFSET_SURF whose recursive support is one of them stays in the one period around the start of the search. A positive-weight NURBS surface decomposes over every nonempty knot-span product into rational Bézier patches in homogeneous residual coordinates relative to the model point. The Euclidean residual control hull of each patch bounds its squared distance from the origin. Tensor de Casteljau subdivision at each parameter midpoint produces child patches with exact inherited domains. Branch-and-bound retains every patch whose lower bound can equal the best evaluated upper bound and subdivides until the patch squared-distance range is within the square of the governing geometric fit tolerance or its parameter interval is indivisible. When no geometric fit tolerance governs the inverse, binary64 arithmetic tolerance supplies this threshold. Safeguarded refinement remains inside the candidate patch; failed refinement retains the evaluated patch midpoint as its upper-bound witness. The closest solution is selected over the complete bounded knot domain to the governing tolerance, and each point after the first uses the preceding solution only to select between equal-distance solutions. A finite non-sentinel serialized point at the same ordinal is the preferred inverse seed. The seeds are the serialized points of the lane, then those of the opposite lane read as parameters of this support. After a completion wave in which the opposite lane completes, its point at the same ordinal, stated as serialized parameters of its own support, takes the place of an absent serialized opposite point. OFFSET_SURF preserves its support's parameterization. Inversion uses the support inverse before an offset-surface domain grid and refines against the offset surface; refinement terminates as soon as the mapped point lies within `chordal_error` of the CHART_s point. The complete derived lane atomically replaces an absent or sentinel-bearing lane only when forward evaluation reproduces every chart point within `chordal_error`. Each periodic model parameter of a derived lane point takes the representative, by integral periods, nearest the preceding lane point. A periodic B_SURFACE has its active knot-domain span as its period, and OFFSET_SURF inherits the periods of its recursive support. A complete serialized lane that already has a unique support assignment takes precedence.

Before OFFSET_SURF inversion, a positive-weight B_SURFACE support supplies a conservative spatial rejection bound. The rational support lies inside the axis-aligned bounds of its Euclidean control points. Expand those bounds by `chordal_error` plus the sum of the absolute distances of every OFFSET_SURF in the recursive support chain. A CHART_s point outside the expanded bounds has no admissible parameter on the offset carrier and rejects that derived lane point without closest-point subdivision. Nonpositive weights, nonfinite controls, cyclic support chains, and non-B_SURFACE terminal supports do not supply this rejection bound.

Two support carriers have identical parameterization when their typed surface geometries are equal, or when both are OFFSET_SURF constructions with bit-identical signed offsets, equal U/V senses, equal support-continuation laws, equal extension flags, and recursively identical support parameterizations. Distinct carriers with identical parameterization use the same complete support-UV lane. A cyclic comparison does not establish identity.

When a FIN carries the intersection and its owning FACE uses one of the intersection supports, that support's UV chart is the FIN pcurve. Transfer requires both pcurve endpoints, mapped through the FACE surface, to coincide with the EDGE vertices within the stored edge, vertex, face, or chart-fit tolerance. A derived lane whose support inverse places every sample within the chart tolerance of its CHART_s point maps its ends to the first and last CHART_s points; when the FACE surface does not evaluate at the lane ends, those chart points are the mapped endpoints. A chart that fails this incidence relation remains construction data and is not attached to the coedge.

```text
cylinder: P = O_mm + (v·1000)·A + r_mm·(cos u · X + sin u · (A×X))
plane:    P = O_mm + (u·1000)·X + (v·1000)·(N×X)
torus:    Y = A×X;  P = C_mm + (R + r·cos v)·(cos u · X + sin u · Y) + r·sin v · A
```

**UV validation.** The first and last evaluated UV samples reproduce the term endpoints within `1e-6` mm.

**Type-59 BLEND_BOUND (`0x003b`)** contains the XMT, five common-header references, sense, `boundary_index` (0/1), and `blend_surface_ref` to a BLEND_SURF construction surface. The optional `0xff` after the tag is an envelope escape. The typed source record retains every field, the escape form, and the inflated-stream offset. For participating support `A`, `B.support_refs[1 - boundary_index] == A`. `B.support_refs[boundary_index]` identifies the support that closes the blend rolling-ball law at the cap.

The curve of a BLEND_BOUND is the boundary of its blend surface at
`v = boundary_index`. For a solved NURBS cache clamped at `v = 0` and `v = 1`,
the first or last control column, with its weights, is the exact boundary
curve of that cache. The boundary curve has the cache's u degree, knots,
and periodicity.

### 6.4 TRIMMED_CURVE (133) and SP_CURVE (137)

**TRIMMED_CURVE (133):** basis_curve ref `+19` (large-index capable → shifts later fields +2), `point_1 +21`, `point_2 +45`, `parm_1:f64 +69`, `parm_2:f64 +77`. The curve is `basis(t)` restricted to the unordered interval bounded by `parm_1` and `parm_2`. The `sense` of the basis applies before the `sense` of the TRIMMED_CURVE: each `-` in the chain of basis curves reverses the direction in which an EDGE or a FIN runs along the carrier once. `point_1` and `point_2` are the basis evaluated at `parm_1` and `parm_2` within the linear resolution `1e-8` m; on an INTERSECTION basis they are points of the intersection beside the chords of its chart, and the parameter is that of the foot of the point on its chord; for an SP_CURVE basis, that evaluation maps the `b_curve` point through the support surface. A point whose three components are the null real `-31415800000000.0` is not stated. Parameters are in the basis's native units: LINE uses meters of arc length from the stored point (×1000 for mm), CIRCLE uses radians, and B_CURVE uses knot units. When the basis is a surface pcurve, the interval belongs to the coedge's pcurve occurrence; the shared pcurve carrier retains its intrinsic parameter domain. A FIN whose `curve` is a TRIMMED_CURVE runs from `parm_1` to `parm_2`: `parm_1` is the parameter at the start of the FIN, and the coedge's pcurve use is the directed interval from `parm_1` to `parm_2`. An SP_CURVE basis with sense `-` runs against its `b_curve` parameter, so a FIN trim on it has `parm_1 > parm_2`. On a periodic pcurve basis, the interval spans at most one period plus `1e-6 · max(|domain width|, 1.0)` and can cross the seam. On a non-periodic pcurve basis, endpoints outside the knot domain by at most `1e-6 · max(|domain width|, 1.0)` snap onto the domain ends; larger overshoots drop the interval unless a closed clamped `b_curve` is continued across its seam or a clamped non-rational degree-1 `b_curve` is extended. The interval of a TRIMMED_CURVE on an SP_CURVE can also lie whole widths of the knot domain outside a `b_curve` that is not periodic but closes on its surface. On a ring EDGE it then states the interval that those widths move into the domain: `point_1` and `point_2` are the points of the moved ends. Where they are not, within the linear resolution, or the support gives no point there, the interval keeps its place outside the domain. It also keeps it on an EDGE with vertices, because the parameters of the neighbouring FINs follow on from there. The decoder continues a clamped `b_curve` whose ends close on its support surface (modulo the support's parameter periods, with matching endpoint weights when rational) by concatenating C0 shifted copies across the seam for a trim interval crossing the domain boundary, and continues any other clamped, non-rational `b_curve` of degree 1 linearly to an interval outside its domain. On any other `b_curve`, and where `parm_1` equals `parm_2`, the coedge keeps the pcurve without the interval, and the loss `topology.pcurve-interval-dropped` counts it. A TRIMMED_CURVE that bounds an EDGE without a vertex has one point as `point_1` and `point_2`, and the EDGE starts there.

The typed source record retains the basis reference, both stored model-space points in millimetres, both parameters in basis units, and the inflated-stream offset. Topological transfer aliases the wrapper to its terminal basis carrier and applies the validated parameter range to the owning edge.

TRIMMED_CURVE and SP_CURVE references form an XMT graph, not a record-order stack. A wrapper may reference another wrapper serialized later; resolve wrapper chains to a terminal curve carrier independent of record order.

**SP_CURVE (137):** surface ref `+19`, b_curve ref `+21`, original ref `+23`, `tolerance_to_original:f64 +25` (after ref shifts). It represents a curve-on-surface: a 2D B-curve in the surface parameter space. `tolerance_to_original` uses the same missing-tolerance sentinel as FACE and EDGE; the sentinel transfers as no tolerance. When the b_curve reference resolves through a TRIMMED_CURVE, the SP_CURVE states the trim interval of that parameter-space curve, as a TRIMMED_CURVE that wraps the SP_CURVE does.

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

A BLEND_SURF FACE is a procedural canal or envelope surface. Record layout:

```text
compact header through sense +18
subtype byte +19            (`0x52` / `R` = rolling-ball, `0x45` / `E`)
support refs +20,+22,+24    (large-index capable): support 0, support 1, spine
4 × f64                     values = (range[0], range[1], thumb_weight[0], thumb_weight[1])
4 × xmt refs                boundary[2], start, end (each may be null)
```

A subtype `E` record has the same fields as a subtype `R` record. Its two
support offsets have equal magnitudes, and both thumb weights are `1.0`. One
support of a subtype `E` record is a BLEND_SURF. Where that support has zero
offsets, it is the zero-radius canal of an edge: the ball rolls on the edge,
and the `E` spine lies on the pipe of radius `r` about the edge. The section is
then the circular arc of radius `r` about the spine point, as in a subtype `R`
record: the chart points of an INTERSECTION on the `E` surface lie at the
distance `r` from the spine. The support can also be a BLEND_SURF with nonzero
offsets.

A constant circular BLEND_SURF without a section cache has the surface
parameter `u` along its spine and the parameter `v` across the section, from
the contact on support 0 at `v = 0` to the contact on support 1 at `v = 1`. The
section centre is at the blend radius from both supports. A blend rail is that
contact, where the blend and its support are tangent.

A blend face with closed edges on a closed spine covers the complete spine
domain, independent of the parameters that its pcurves reach.

**Support forms.** Support 0 and support 1 each name a surface node or a
support pair. A BLEND_SURF with zero `range[0]` and `range[1]` is a support
pair: its support 0 and support 1 name two surfaces, and its spine names their
intersection curve. The pair is the material that the two surfaces bound at a
convex edge along that curve. A rolling ball on a pair touches that material
from outside. The ball touches one surface where its contact on that surface
lies on the material side of the other surface. Elsewhere the ball touches
the common edge, and its centre is at the ball radius from the edge. The
contact on the edge is the point of the pair's spine nearest the centre. The
material side of each surface is the side opposite the spine over the blend
face. The spine chart of a pair can continue past its blend face and cross a
surface there. One blend face can touch either surface, and the edge along its
spine. A face whose spine stays outside both surfaces touches only the edge,
and its spine is at less than the radius from each surface. The support of
the blend on the pair side is one member of the pair:

- the member whose distance from the spine differs from the radius by at most
  a quarter of the radius at every spine station of the face, when the
  distance of the other member differs from the radius by more than half of
  the radius at every station;
- else the member that shares an edge with the face.

The first rule applies only when both members are surfaces. A member that is
itself a constant-radius blend is that blend's rolling ball, and the pair is
then no wedge of two surfaces. Where such a pair supports a blend that another
blend rolls on, the inner ball at each spine station rolls on the member
whose distance from the station differs least from the radius.

A support reference that names neither a surface node nor a support pair
states no blend surface.

**Support sides.** Each `thumb_weight` is `+1` or `-1`, and a negative value
reverses the side of its support. The `range` and `thumb_weight` of a
surface support state the side against the oriented normal of that support:
its stored normal composed with the `sense` of its node (§5.1). The FACE
sense does not change the stated side. For a support pair, the stated side
is the side of the pair.

**Solved surface.** A BLEND_SURF stores no surface points. The blend surface
is the envelope of the ball along the spine: at each spine station, the
circular arc of the ball radius about the centre, between the two contact
points. The contact points are the points of the two supports closest to the
centre. The natural normal points away from the ball centre, and the FACE
sense is stated against that normal. A B-spline support can collapse to a point
along one parameter. At an end of the other parameter its normal there is the
limit of its normal along that parameter, not the cross product of the partials
at the point, where that limit is the same for every value of the collapsed
parameter. Where it is not, as at the apex of a cone, and between the ends, the
support has no normal there. A chart (§6.3) that ends at such an apex takes the
limit along the support's parameter line at its end. A spine that is a chart
(§6.3) of the centre locus approximates the locus. The exact centre at a chart
point is the point of the chart's normal plane at the ball radius from both
supports. Where the two contacts are one point, the section is that point. A
chart can end at such a point, where the supports touch. Within the rounding of
the supports, the centres solved just before it leave the locus sideways. The
centres then run from the last chart stretch to the stored end in one piece,
along which the ball touches both supports at its radius. A SWEPT_SURF
or SPUN_SURF support states its extent through the FACE that it carries. A
SWEPT_SURF support that no FACE carries is bounded along its ruling by the
vertices and edge points of the blend FACE, one ball diameter past each end of
them, and its profile and direction state it without a FACE. A support
construction of another kind that no FACE carries states no ruling extent, and
the blend then has no solved surface.

**Turns of a closed spine.** On a blend whose spine closes, the spine parameter
repeats after one turn. The B-curve of an SP_CURVE can state it in any turn, also
in a turn other than the one of the interval that a solved surface covers.

A solved cache of the blend surface is fitted to these sections. Several
FACEs can lie on one BLEND_SURF, for example the two images of a mirrored
feature. They have one cache, so its span covers the vertices of all of them,
and each test below against FACE vertices applies to all of them. A cache that
spans one of these FACEs can lie far from another. Where a
station beyond that vertex span has no support foot, ball centre, or
radius contact, the fit uses the vertex span without an added margin.
The cache omits an end margin where a contact that moves inside the FACE stops
or reverses in that margin; the FACE span includes its edge stations, and a
contact fixed inside that span keeps its section.
The cache runs along the spine in `u`, which is the spine parameter `t`, and across
each section in `v`, from the contact on the first listed support at
`v = 0` to the contact on the second at `v = 1`. The `v` of a stored pcurve on the blend is the `s` of
the canal law, which can start at the contact on the second serialized support. The construction
therefore lists its supports in rail order: the section turns against the spine tangent. A FIN that states an
interval on its pcurve (§6.4) goes before that order: where at least one such interval runs from the start
to the end of its FIN only on the section taken the other way, and none only on the section in rail order,
the cache is reflected in `v`, and the construction lists its supports in the other order. At each `t`,
its rails are the two contacts of the section at that `t`. Where `∂u × ∂v` points toward the ball centre, the cache states a
reversed normal, so that its oriented normal points away from the centre. Its fit
tolerance covers its largest distance from the FACE vertices, and a cache fitted
at the linear resolution `1e-8` m states the solved surface at that resolution. A cache
whose distance from a FACE vertex is more than a quarter of the radius lies on
another branch of the ball. A blend whose support is another constant-radius
blend solves after that support, and the solved cache of the support is its
surface in the section solve. A rolling-ball fit evaluates an uncached
`OFFSET_SURF` support whose lineage terminates at a solved surface
by offsetting each base foot along the base surface unit normal by the
accumulated signed offset distance. A support blend that the rolling-ball fit rolls
on reproduces its stored spine chart, not a refined spine. A refined spine
keeps the parameters of its stored chart; where no ball centre solves along
the refined spine, or the FACE vertices span no interval of it, the
rolling-ball fit runs along the stored chart. A cache is approximate when its distance from a
FACE vertex, or from a point along the FACE edges, is more than its fit
tolerance plus the largest tolerance that the FACE edges state (`1e-3` mm
when that is larger), or more than a quarter of the radius. The seam vertices
of a ring face alone do not show that a cache spans the complete ring.

A BLEND_SURF used by a FACE transfers as a procedural surface carrier. The
carrier references the complete typed source record. The carrier and blend
construction reference each other; oriented supports, spine, radius law, and
cross-section remain in the construction. A construction that no solved cache
carries lists its supports in rail order: the support whose contact is the
`s = 0` rail of the canal law comes first, so that the construction's `v`
runs from its first support as the FIN and intersection SP_CURVEs on the
blend state `s`. The curves in which the blend meets its two supports
are its rails, so that they decide the order: a point of each, at the same
section and at the distance `r` from `C`, gives `E0` and `E1`. This holds where
the two points are farther apart than the tolerance that the source states for
the spine; nearer points do not show the sign of `(E0×E1)·T`. Without such
curves, the rail order is read at the spine parameters nearest the vertices of
the blend's FACEs. A contact solved there from a coarse spine can invert `a(t)`;
a construction whose sections do not evaluate, or disagree, keeps the serialized
order. A lane that the reader derives
for the intersection of the blend with one of its two supports lies on the rail of
that support when its `v` is constant. The support gives that rail, not a measured
distance: beside a coarse spine both rails can lie equally far from the curve. The
source record retains both
signed support offsets and both dimensionless thumb weights in serialized
support order.

`values[0:2]` are the signed support offsets `range[2]` in meters. Both are zero, or both are nonzero with magnitudes equal within `1e-9` meter; the magnitude gives the rolling-ball radius `r = |range|`. Two zero ranges define the zero-radius canal of the edge between the two supports: the canal is the spine curve, which is the support intersection. A blend that rolls on that edge names the zero-radius canal as a support. Its spine lies on the offset of the zero-radius canal by `r`, which is the pipe of radius `r` about the edge. The neutral constant-radius law retains the `range` sign of the construction's first support; each oriented support independently retains its own range sign. `values[2:4]` are dimensionless `thumb_weight[2]`. Support reference 2 identifies the ball-centre spine. Spine families include:

- **Offset-intersection spine:** a type-38 whose two supports are both OFFSET_SURF, with base refs and offsets mirroring the blend's supports and `range` (`O_i = base_i + range_i · oriented_normal_i`). Freeform (NURBS-offset) bases.
- **Direct-supports spine:** a type-38 on the original analytic supports directly.
- **Fixed-curve spine:** an ELLIPSE (type 32); ellipse non-circularity encodes plane draft angle (`major/minor = 1/cos(draft)`).
- **Tool-body delta spine:** a type-38 intersection with a real (non-sentinel) `geometric_owner`.

**Canal law** `B(t,s)` uses the two supports, signed range, and the spine marker-4 UV chart:

```text
B(t,s) = C(t) + r · Rot_about_T(t)( s·α(t) ) · E_a(t)
  C(t)   = ball-centre spine = S0(u0,v0) + σ0·r·N0 = S1(u1,v1) + σ1·r·N1
  Q_i(t) = contact rail on support i = S_i(u_i(t), v_i(t))
  E_i(t) = (Q_i(t) − C(t)) / r        (unit; |Q_i − C| = r exactly)
  T(t)   = unit spine tangent C'(t)/|C'(t)|
  a(t)   = 0 when (E0×E1)·T ≤ 0, else 1;  b(t) = 1 − a(t)
  α(t)   = atan2((E_a×E_b)·T, E_a·E_b) ≤ 0   signed ball-arc angle, varying along the spine
  rails:  B(t,0) = Q_a(t),  B(t,1) = Q_b(t)
  normal: n(t,s) = (B(t,s) − C(t)) / r = B_t × B_s / |B_t × B_s|   (radial from ball centre; envelope-of-spheres)
```

`σ0, σ1 ∈ {+1,−1}` are the `range` signs, with `|range| = r`. The spine identity is `S0+σ0·r·N0 == S1+σ1·r·N1`. Each contact `Q_i` is a point of support `i` closest to `C`: `Q_i − C` is normal to the support at `Q_i`, and its length is `r`. The section arc turns from the `s = 0` rail to the `s = 1` rail against the spine tangent, so the parametric normal `B_t × B_s` points away from the ball centre. The `s = 0` rail is the contact on support `a(t)`, which the spine direction selects; the order of the two supports in the record does not select it. FIN SP_CURVEs on a BLEND_SURF face use this `(t,s)` parameterization. At each rail, the canal normal equals the support surface normal.

For an offset-intersection spine, each complete spine-side pcurve maps the spine parameter directly to the corresponding blend-support parameters. The spine side and blend support correspond when their recursive OFFSET_SURF lineages have the same base carrier and the magnitude of their accumulated signed-offset difference equals `r` within binary64 arithmetic tolerance. Separately serialized planes have the same offset lineage when their normals and u-axes are equal and the origin displacement is parallel to the normal; the signed normal projection is the lineage offset. Separately serialized cylinders have the same offset lineage when their origins, axes, and reference directions are equal; their signed-radius difference is the lineage offset. Separately serialized spheres require equal centers, axes, reference directions, and radius signs; their lineage offset is the radius difference. Opposite radius signs do not establish lineage across the singular center. Separately serialized circular cones have the same offset lineage when their axes are collinear, their axis and reference directions and half-angles are equal, and both elliptic ratios are exactly one. For cone-origin displacement `Δo`, radius difference `Δr`, common unit axis `a`, and half-angle `α`, parameter-preserving lineage additionally requires `Δr sin(α) + dot(Δo,a) cos(α) = 0` within binary64 arithmetic tolerance; the signed lineage offset is `Δr cos(α) - dot(Δo,a) sin(α)`. Separately serialized tori require equal centers, axes, reference directions, and major radii; both major radii exceed the absolute minor radii, and the minor-radius signs are equal. The parameter handedness is equal too. Their lineage offset is the minor-radius difference multiplied by the support minor-radius sign, and negated where the parameter frame is reversed. Opposite minor-radius signs and horn or spindle tori do not establish one global lineage. Two circular constant-radius blends have the same offset lineage when they use the same spine, exactly one support correspondence preserves both support senses, every corresponding support pair has offset magnitude equal to the blend-radius difference, and the blend-radius difference is the lineage offset. Offset sign varies with support ordinal and surface sense and does not select the support. The mapping is used only when exactly one same-lineage spine side has the required magnitude; zero or multiple candidates reject the mapping. Degree-1 non-rational pcurves invert piecewise linearly in support-parameter space. Higher-degree and rational NURBS pcurves invert over their complete active knot domain. Equal-distance inverse branches select the parameter nearest the preceding accepted parameter. Circular and elliptical blend spines use their angular parameterization; periodic inverses retain the branch nearest the preceding support-control parameter. A blend-boundary inverse transfers only when exactly one boundary reproduces the model-space point within the intersection `chordal_error`. Reconstructed support charts become available to dependent blend spines in monotone dependency order; reconstruction terminates when a complete pass adds no support lane. When exactly one intersection side has a complete chart, the opposite chart is its inverse image on the other support. The solved 3D intersection carrier supplies the shared model point when the complete side is an unevaluable procedural boundary. For a direct blend support, the complete support pcurve inverts the blend spine's same-lineage contact pcurve and fixes the blend boundary ordinal. When the contact pcurve is available, the boundary point that it gives at the nearest blend-spine parameter reproduces the solved point within the effective chart tolerance. When the contact pcurve is unavailable, the nearest blend-spine parameter fixes the same boundary only when the solved point lies at radius `r` from the spine and its normalized radial vector is perpendicular to the spine tangent. Radius error is bounded by the effective chart tolerance; angular error is bounded by `max(chordal_error / r, 1e-8)`. A chart sample outside every edge of the intersection curve lies outside each edge parameter interval and farther than the effective chart tolerance from each edge vertex. When no route places such a sample on a blend support within tolerance and the sample meets these section-circle invariants, the sample takes the section boundary of the opposite support at the nearest blend-spine parameter; the lane reproduces its chart at every other sample. The inverse chart first walks sixteen equal source-parameter intervals in order, seeding each target inverse from the preceding accepted target parameter. It then subdivides each interval until its piecewise-linear UV evaluation reproduces the complete side in model space or satisfies those canal-boundary invariants within the curve's cache-fit or edge tolerance. Failure at the subdivision bound rejects the entire chart. A tolerant edge with two absent charts uses a NURBS support boundary only when exactly one candidate from the two domain boundaries and two constant-parameter axes has a nonzero varying lane, both edge endpoints map to the candidate within the edge tolerance, and either a directly evaluable affine 3D carrier and affine support isocurve agree at the union of their breakpoints or, when no solved 3D carrier exists, the boundary and opposite support chart are certified coincident over the full interval `[0, 1]` within the edge tolerance. A same-vertex tolerant edge with a direct circular or elliptical carrier has the native full-turn interval `[0, 2π]`; an analytic rotational support supplies an affine isoparametric chart only when its position, first derivative, and second derivative equal the carrier throughout that native angular parameterization. The second support chart transfers from that boundary, or two independently identified boundary charts transfer together, only when the complete parameter range evaluates coincidently within the edge tolerance.

For an intersection CHART_s point on a constant-radius BLEND_SURF, the nearest resolved spine point over the complete active knot domain supplies an initial `t`. The normalized ball-centre-to-chart vector supplies the initial section direction. Its signed angle from `E0` about `T`, divided by `α`, supplies an initial `s`, including integral-turn alternatives. When this pair does not reproduce the chart within `chordal_error`, coupled least-squares refinement minimizes the three-dimensional canal residual in `(t,s)`. Each accepted refinement step decreases squared model-space distance; backtracking rejects an increasing step, and a finite NURBS spine domain bounds `t`. The derived `(t,s)` lane transfers only when the spine is an evaluable line or NURBS carrier, both support contact points resolve, and forward canal evaluation reproduces every CHART_s point within `chordal_error`. Continuation seeds select between equal-distance spine branches after the first chart point; they do not restrict the closest-point domain.

A closed spine whose carrier states no period, such as a degree-1 NURBS whose first and last poles agree, still closes the canal: `t` repeats with the length of its knot domain. A lane that crosses the ends of the domain continues past it, and the canal at such a `t` is the canal at the parameter one length back or forward.

A row of the spine chart gives the contact `Q_i` on a support only where the distance from `Q_i` to `C` is `r` within the cache-fit tolerance of the spine carrier. The rows of a coarse spine can name another point of the support; the contact there is solved from the support and `C`. A wrong contact beside the end of a blend whose two rails meet there also inverts `a(t)`, and `s = 1` then names the other rail.

A nested circular-blend support obtains its contact direction from the closest spine station and the nearest admissible section-angle branch, including both section boundaries. The section angle sets the contact direction in the section plane, and the component of the station-to-centre direction along the spine tangent stays. At a station whose radial is not normal to the spine tangent, such as a vertex of a degree-1 spine, the contact is the point of the station ball toward the outer ball centre when the angle lies on the section arc. This construction-specific contact solve precedes general surface inversion. Canonical grid search is not recursively entered while evaluating a nested support; failure of the construction-specific solve rejects that nested evaluation and leaves the bounded grid fallback to the outer inverse.

For a finite NURBS spine, failure of the nearest-centre initial pair invokes a bounded canonical-patch search over the complete active spine domain and section interval `s ∈ [0,1]`. A `9 × 5` grid includes both domain boundaries. Undefined canal evaluations reject only their grid positions. The closest finite grid position seeds the same decreasing-residual refinement, and a refined fallback leaving the closed section interval is rejected. Forward evaluation within `chordal_error` remains mandatory.

When a BLEND_SURF spine is itself a procedural curve represented by a cached carrier, forward support-chart evaluation uses the sum of the chart's `chordal_error` and the spine carrier's cache-fit tolerance. The sum is a bound and not a measured distance. A stored support-UV lane that reproduces CHART_s within `chordal_error` transfers as it stands. A stored lane that reproduces CHART_s only within the sum seeds the inverse solve of the chart, and a solved lane takes its place when it reproduces CHART_s within `chordal_error` and the farthest distance of the stored lane from the chart, at its points and between them, is more than twice that of the solved lane. Both distances hold the error of the cached spine, so that a smaller difference does not show which lane is nearer. A solved lane that leaves the section interval `s ∈ [0,1]` does not take the place of a stored lane: it is not on the blend, and only makes up for the error of the cached spine. Without such a solved lane, the stored lane transfers. A completed support lane whose ends, in the final rail order of the blend, miss the curve ends by more than the stated tolerance raises the dependent intersection curve's effective cache-fit tolerance to the measured distance of its lanes from the curve, at most that sum. The CHART_s `chordal_error` keeps its serialized value, and the decoded construction retains that value as its stated tolerance next to the effective one. An exact line or NURBS spine contributes no additional tolerance. This propagation preserves the independently serialized radius and bounds the accumulated deviation of nested cached constructions.

When pcurve inversion produces multiple equal-distance parameters, every parameter remains available to the model-space boundary witness. The preceding accepted parameter orders those candidates but does not eliminate a candidate before forward boundary evaluation. The first candidate whose boundary point reproduces the solved intersection point within `chordal_error` selects the branch.

**Chained blend-on-blend** recurses into the support blend canal. A cyclic support graph does not define a canal and is invalid. Offsetting a constant-radius canal along its normal gives a canal with radius `r+δ`: `B(t,s; r+δ) = B(t,s; r) + δ·n(t,s)`. A spine uses one branch pair `(i0,i1)` for each polyline point.

**Primitive reduction.** A constant-radius blend with a circular spine has torus parameters `major = circle radius`, `minor = r`. A line spine has cylinder radius `r`. Reduction requires `|range[0]| == |range[1]|` and a circular or linear spine with at least five points.

### 6.6 Mesh surfaces (MESH 201)

Type 201 (`MESH`, description `Mesh`) has this effective scalar field list:

| Field | Encoding |
| --- | --- |
| `node_id` | u32 BE |
| `attributes_features` | pointer, class 1019 |
| `owner` | pointer, class 1007 |
| `next` | pointer, class 1006 |
| `previous` | pointer, class 1006 |
| `geometric_owner` | pointer, class 141 |
| `sense` | character |
| `mesh_box` | box: six f64 BE values |
| `transform` | pointer, class 100 |
| `rcv_key` | pointer, class 1041 |
| `rcv_index` | u32 BE |
| `psm_imesh` | pointer, class 189 |
| `pff_imesh` | pointer, class 188 |

A mesh-support FACE names its MESH record in the `surface` field. The MESH `owner` field names that FACE. The FACE `shell` field names a SHELL whose `body` field names the owning BODY. Several mesh-support faces can belong to one body. A BODY with `state` value `1` is active. Node indices identify these links within one stream. The `mesh_box` values are the minimum and maximum for x, y, and z, in that order. `psm_imesh` names the PSM_MESH record (189) that holds the facets. `pff_imesh` names a debug mesh record.

A stream description beginning `: MESH FILE created ` identifies a mesh node sequence. Its header carries the same schema token, maximum node type, and user-field size as a transmit node sequence. A mesh node sequence follows the transmit node sequence whose MESH records receive their facets from it. Its first node is a POINTER_LIS_BLOCK (74) chain whose first `n_entries` `entries` of each block list the received PSM_MESH records in order. A MESH record with a null `psm_imesh` and a positive `rcv_index` takes its facets from the PSM_MESH that entry `rcv_index - 1` names, with the comb and tooth records of the mesh node sequence and the MESH `transform` of the transmit node sequence.

A face on a MESH surface whose facets form a closed triangle set, with each triangle side shared by exactly two triangles, has a null `loop` pointer. Positions with equal coordinates are one corner of a triangle set. A mesh with per-vertex normals states a corner where its normals differ once for each normal, because `normal_indices` equals `position_indices`. A BODY whose faces are all such loopless faces, or loopless faces on a sphere or torus, is a solid that uses no edge.

A MESH record with a non-null `psm_imesh` names a PSM_MESH in its own node sequence. A comb with `encoding` 1 holds its values in teeth of `2^shift` entries, and the unused entries of the last tooth are zero.

The PSM_MESH record (189) has this effective scalar field list:

| Field | Encoding |
| --- | --- |
| `precision` | byte |
| `owner` | pointer, class 201 |
| `position_pool` | pointer, class 193 |
| `normal_pool` | pointer, class 193 |
| `position_indices` | pointer, class 191 |
| `normal_type` | byte |
| `normal_indices` | pointer, class 191 |
| `combs` | variable pointer array, class 1042 |

`precision` is 1 for double-precision positions. `position_pool` names a VECTOR_COMB record (193) and `position_indices` an INTEGER_COMB record (191). `normal_type` is 1 for no normals, 2 for per-vertex normals, and 3 for per-facet normals; `normal_pool` and `normal_indices` name the same comb kinds when normals are stored. When `normal_type` is 2, `normal_indices` equals `position_indices`, and `normal_pool` holds as many vectors as `position_pool`, normal `k` belongs to position `k`. The MESH `transform` places a normal `n` as `sign(scale) · R · n`. Where `sign(scale) · det(R)` is negative, the placed corners of a triangle in stored order wind against its placed normal, so the placed triangle has its last two corners exchanged.

The tooth and comb records have these effective field lists:

| Type | Name | Fields in wire order |
| ---: | --- | --- |
| 190 | `INTEGER_TOOTH` | `values` variable u32 BE array |
| 191 | `INTEGER_COMB` | `encoding` byte; `n_integers`, `n_max_integers`, `n_bits_per_integer`, and `shift` u32 BE; `teeth` variable pointer array class 190 |
| 192 | `VECTOR_TOOTH` | `values` variable f64 BE array |
| 193 | `VECTOR_COMB` | `encoding` byte; `n_vectors`, `n_max_vectors`, and `shift` u32 BE; `teeth` variable pointer array class 192 |

A comb holds `encoding`, a used count, a capacity, `shift`, and a `teeth` array of pointers to tooth records. The used count is `n_vectors` on a VECTOR_COMB and `n_integers` on an INTEGER_COMB; the capacity is `n_max_vectors` or `n_max_integers`. The teeth hold equal power-of-two chunks of the array in order: `values` reals on a VECTOR_TOOTH (192) and `values` integers on an INTEGER_TOOTH (190). The used count bounds the entries that belong to the mesh and the capacity bounds the stored entries. The `teeth` array can hold null pointers after the populated teeth. A position holds three reals. A position index is one-based, and every three indices form one triangle.

The MESH `transform` field names a TRANSFORM record (100) that holds `rotation_matrix` as nine reals in row-major order, `translation_vector`, and `scale`. A placed position is `scale · (R · p + t)`: the scale applies to the translation as well as to the rotated position. The placed positions are in metres and the model is in millimetres. The `mesh_box` values are the bounds of the placed positions.

#### Mesh boundary polylines

A MESH face with boundary loops states each boundary edge on a polyline curve. Type 200 (`POLYLINE`, description `Polyline`) has this effective scalar field list:

| Field | Encoding |
| --- | --- |
| `node_id` | u32 BE |
| `attributes_features` | pointer, class 1019 |
| `owner` | pointer, class 1010 |
| `next` | pointer, class 1008 |
| `previous` | pointer, class 1008 |
| `geometric_owner` | pointer, class 141 |
| `sense` | character |
| `data` | pointer, class 185 |

Type 185 (`POLYLINE_DATA`, description `Polyline data`) has this effective scalar field list:

| Field | Encoding |
| --- | --- |
| `n_pvecs` | u32 BE |
| `closed` | logical |
| `base_parm` | f64 BE |
| `pvec` | pointer, class 85 |

An EDGE names its POLYLINE in the `curve` field, and the POLYLINE `owner` field names that EDGE. `data` names the POLYLINE_DATA record. `pvec` names a POINT_VALUES record (85) whose variable `values` vector array holds the positions in metres; its first `n_pvecs` vectors belong to the polyline. Each position is a placed position of the MESH that the face names. Consecutive positions are joined by straight segments. A polyline with `closed` value `1` states its first position again as its last, and its edge is a ring. The `sense` character is `+` or `-`, as on the other curve types.

An open polyline runs from the vertex of the EDGE partner FIN to the vertex of the EDGE `halfedge` FIN. A closed polyline edge starts and ends at its first position. Its FINs name one vertex at that position, or they state null vertices. In the null-vertex form, the `halfedge` FIN closes its own `forward` and `backward` links, and the loopless partner FIN states null `loop`, `forward`, and `backward` links.

### 6.7 B-spline payload records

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

The B-spline knot type does not determine whether a control grid is rational or periodic. A complete status-reference descriptor's vertex dimension and rational logical select its control representation. Non-rational dimensions 2 and 3 store UV and XYZ respectively. Rational dimensions 3 and 4 store UVW and XYZW respectively, with a positive final weight. The control lane holds at least the pole count times the complete vertex dimension; a surface uses the product of its U and V pole counts. The read prefix is that length and any allocated tail is zero. A shorter lane, a nonzero tail, or a contradictory dimension or rational flag has no neutral control grouping.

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

## 7. Attributes

Attribute material is a set of independent node types joined by stream-local
XMT.

| Type | Name         | Layout                                                                                                                                                     |
| ---: | ------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
|   79 | ATT_DEF_ID   | `00 4f [ff], name_len:u32 BE, xmt, name[name_len]`                                                                                                         |
|   80 | ATTRIB_DEF   | `00 50 [ff], field_count:u32 BE, xmt, next, identifier, type_id:u32 BE, action[8], field_names, legal_owner[flag_count], field_code[field_count]`           |
|   81 | ATTRIBUTE    | `00 51 [ff], flags:u32 BE, xmt, sequence:u32 BE, definition, reference[5+flags]`                                                                           |
|   82 | INT_VALUES   | `00 52 [ff], count:u32 BE, xmt, value[count]:u32 BE`                                                                                                       |
|   83 | REAL_VALUES  | `00 53 [ff], count:u32 BE, xmt, value[count]:f64 BE`                                                                                                       |
|   84 | CHAR_VALUES  | `00 54 [ff], count:u32 BE, xmt, text[count]`                                                                                                               |
|   85 | POINT_VALUES | `00 55 [ff], count:u32 BE, xmt, xyz[count]`                                                                                                                |
|   86 | VECTOR_VALUES | `00 56 [ff], count:u32 BE, xmt, xyz[count]`                                                                                                               |
|   87 | AXIS_VALUES  | `00 57 [ff], vector_count:u32 BE, xmt, xyz[vector_count]`                                                                                                  |
|   88 | TAG_VALUES   | `00 58 [ff], count:u32 BE, xmt, value[count]:reference`                                                                                                    |
|   89 | DIRECTION_VALUES | `00 59 [ff], count:u32 BE, xmt, xyz[count]`                                                                                                            |
|   98 | UNICODE_VALUES | `00 62 [ff], count:u32 BE, xmt, code_unit[count]:u16 BE`                                                                                                  |
|   99 | FIELD_NAMES  | `00 63 [ff], name_count:u32 BE, xmt, name[name_count]`                                                                                                     |

XMT and reference fields use the compact or extended XMT encoding. A reference
value `1` is the null token. A type-88 value is a reference, so the length of its
record depends on the encoding of each value. A value that names no node of the
stream keeps its index.

A type-79 record is an independent node. `name` is non-empty printable ASCII,
and the record carries no other field. A type-84 `CHAR_VALUES` payload may
carry non-ASCII printable bytes (without control characters); the transmit
header declares no character encoding, so valid UTF-8 is kept verbatim and
invalid byte sequences are decoded with U+FFFD replacement.

In a type-80 declaration, `field_count` is the declared field count and `xmt`
is the declaration identity. `next` and `field_names` admit the null token;
`identifier` and `type_id` are non-null. `flag_count` is the extent the
stream's effective type-80 field list declares for `legal_owners`: 14 in base
schema 13006, and 16 or 17 when an embedded schema edit declares the wider
extent. Base schema 11004 has no `field_names` field and states 14 flags. Each action
code is in `0..=6`, and each legal-owner flag is `0` or `1`. Each field code is
in `0..=10`: `0` is an ignored user-field extension, `9` is a pointer field, and
`1`, `2`, `3`, `4`, `5`, `6`, `7`, `8`, and `10` select integer, real,
character, point, vector, direction, axis, tag, and Unicode storage. The
`identifier` reference joins the declaration to the unique type-79 record with
that XMT. Declaration order and physical adjacency take no part in the join.
The declaration identity is the type-80 XMT.

When a byte scan finds a declaration whose `identifier` names a type-79 record,
and a later field of that declaration is outside its domain, the declaration
states no class. Its type-81 records then have no class.

A type-99 record holds a nonzero `name_count`, and every reference is non-null.
The list resolves a type-80 `field_names` reference when exactly one type-99
record in the stream has that XMT, its `name_count` equals the declaration
`field_count`, and every reference resolves to exactly one type-84 or type-98
value record. The resolved names correspond positionally to the declaration
field codes.

In a type-81 record, `flags` is in `0..=0x20`, `xmt` is non-null, and `sequence`
is nonzero. The reference lane holds five leading references and `flags`
trailing references. A record with `flags = 0` belongs to a class that declares
no fields, and states only its class and its owner. The leading references are
the owner, the next and the previous record of that owner, and the next and the
previous record of the same definition. They carry no field value. Trailing
reference `i` addresses declared field `i`.

A reference lane has a plain or a prefixed form (§1). In the prefixed form, one
byte `00` or `01` comes before each reference, the first of these bytes is `01`,
and one more such byte ends the record. That last byte can be the first byte of
the next record tag. A plain lane whose owner index is in `256..=511` also starts
with `01`. A byte scan reads the lane in both forms:

- When only one form reads, the lane has that form. A prefix byte other than
  `00` and `01`, or an invalid pointer, excludes a form.
- When the plain form reads and the bytes end inside the prefixed form, the lane
  is plain if a record starts at its end, and incomplete if none does.
- When both forms read, the lane has the form at whose end a record starts. For
  the prefixed form, the record starts after the last byte or at that byte.
- When this is true of both forms or of neither, the transmit description
  selects the form: plain in a partition or a plain transmit, and prefixed in
  other streams.

A record starts at the tag of a known node type, at the terminator, and at the
end of the bytes. A tag value inside a reference lane does not start a record. A
byte scan reads a type-81 record with `flags = 0` only when its owner is
non-null, because a value lane can hold the value 81 before the value 0.

Every counted value record is a complete frame: the count is nonzero, the XMT
is non-null, and the payload holds exactly `count` elements. Type-83 values are
finite binary64. Types 85, 86, and 89 store three finite binary64 components in
serialized xyz order per value. Type-87 stores a positive even vector count, and
each consecutive vector pair is one axis. Type-84 stores printable ASCII bytes.
Type-98 stores a valid UTF-16 code-unit lane whose value is the decoded Unicode
scalar string. Each counted value record ends after its declared element lane.

A declared field value assigns when exactly one value record in the stream has
the reference XMT and its family matches the field code: type 82 with code 1,
type 83 with code 2, type 84 with code 3, type 85 with code 4, type 86 with code
5, type 89 with code 6, type 87 with code 7, type 88 with code 8, and type 98
with code 10. Codes 0 and 9 assign no value. A null reference, an unresolvable
reference, or a family mismatch leaves the field unassigned.

A type-81 `definition` reference selects a class when exactly one type-80
declaration in the stream has that XMT. A missing or repeated declaration
identity leaves the class unassigned.

When a byte scan finds several records of one type with the same XMT and the same
fields, they are copies of one record. The records of an XMT that states
different fields assign nothing.

The host rules for attribute-list ownership, class-qualified field names, and
the named system attribute families are in [`siemens_nx.md`](siemens_nx.md)
§9.4.

## 8. Modeller precision

A BODY node stores `res_size` and `res_linear` as f64 BE values in metres.
`res_linear` is the linear precision of the body: two positions closer than
`res_linear` are one position. The modeller default is `1.0e-8` m. The angular
precision of the modeller is `1.0e-11` rad, and no node stores it.

A `res_linear` states a linear precision when it is finite and positive in
metres and in millimetres. The linear tolerance of a part is the largest
`res_linear` that states a linear precision among the bodies that the
document holds after body selection, in every configuration and stored
state, converted to millimetres. When no such body stores one, the linear
tolerance is the modeller default, `1.0e-5` mm. The angular tolerance of a
part is the modeller angular precision. The geometry of one stream is
evaluated at the largest linear precision among the bodies of that stream.

## 9. Native binary encoding

A native binary transmit holds the header fields and the node grammar of the
neutral-binary encoding (§§1–2) in other widths and byte order. The header is
the byte `0x41`, a little-endian `u16` description length and the description,
a little-endian `u32` schema-token length and the token, the maximum node type
as a little-endian `u16` when the token selects embedded schema edits, and the
user-field size as a little-endian `u32`.

| Element | Neutral binary | Native binary |
| --- | --- | --- |
| Node type, short, word | `u16` BE | `u16` LE |
| Integer, variable count | `u32` BE | `u32` LE |
| Real and each real of an interval, vector, Hvec, or box | f64 BE | f64 LE |
| Node index and pointer | biased index encoding of the index plus one | `u32` LE index; `0` is null |
| Field pointer class | `u16` BE | `u16` LE |
| Field extent | biased index encoding of the extent plus one | `u32` LE extent |

Bytes, characters, logicals, short strings, and edit-program operations have
the same form in both encodings. The terminator is node type `1` and the null
index. A node of one encoding has the same fields, in the same order, as the
node of the other encoding.

## 10. Colour attributes

An ATTRIBUTE node (type `81`) whose definition (type `80`) names the identifier
`SDL/TYSA_COLOUR` states a colour. Its `fields` list names one REAL_VALUES node
(type `83`) of three reals: red, green, and blue, each in `0` to `1`. The
attribute's `owner` is the coloured entity, and the attribute lies in the
`attributes_features` chain of that entity, linked by `next`. A BODY or FACE node
whose chain holds a colour attribute has that colour.

The declaration of this class has the `type_id` 8001, the action codes
`0 0 0 0 3 5 0 0`, the legal owner flags `0 0 0 0 1 0 1 0 0 0 0 0 0 0`, and one field
of code 2. The attributes of one class in a body are a chain through `next_of_type`
and `previous_of_type`. BODY `attribute_chains` names a LIST (70) whose block names
the first attribute of each chain.

`SDL/TYSA_NAME` states an entity name. Its declaration has `type_id` 8017 and one
character field (code 3). In pre-11004 schema `1012`, `ATTRIB_DEF` omits the
`identifier` pointer, and a declaration with `type_id` 8017 and one code-3 field
still names `SDL/TYSA_NAME`.
