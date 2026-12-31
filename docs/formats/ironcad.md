# IronCAD scene files

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

## 1. Container

An IronCAD `.ics` scene file uses Microsoft Compound File Binary. All scene
streams are entries of the root storage, except the streams of the VBA project
(§1.8). Entry names compare without regard to
ASCII case.

### 1.1 Document identity

The root storage CLSID is `0002c52b-0000-0000-c000-000000000046`. The CLSID is
written in the canonical GUID form; the directory stores its first three fields
little-endian. The root storage contains the streams `Shape Data` and
`Document Data`, together with `Brep Data` or `Shape Contents`. A compound file
with this CLSID and these streams is an IronCAD scene. Legacy scenes without
`Brep Data` store their ACIS bodies inside `Shape Data`.

### 1.2 Stream map

| Stream | Encoding | Content |
|---|---|---|
| `Brep Data` | frame (§2) | Kernel record tree (§3). |
| `Shape Data` | frame | Item data of the scene objects: parameter tables and curves (§6.2). |
| `Shape Contents` | frame | Scene objects (§6). |
| `Shared Objects` | frame or raw | Drafting styles and presentation layers (§1.7). |
| `Public Access` | frame | Scene-node tree and part property records (§5). |
| `Public Access Data` | frame | Display facet caches and SmartPaint appearances (§3.4). |
| `Image Data` | frame or raw | Embedded scene and texture images (§1.6). |
| `Document Data` | raw | Scene path and unit names (§4). |
| `Preview` | raw | Windows bitmap file, starting with `BM`. |
| `HSF` | raw | 12-byte wrapper, `;; HSF V21.00` header, bounding box, and zlib-compressed HOOPS stream (§1.12). |
| `View` | raw | 82-byte legacy or 98-byte modern display flags and `f64` view parameters (§1.10). |
| `MetaInfo` | raw | 20-byte header of five little-endian `u32` words (§1.11). |
| `Animation` | raw | Empty default animation container (§1.9). |
| `PMIDraftDb` | raw | PMI draft database header and records (§1.5). |
| `HSF_LIB`, `Public Access Cache` | raw | Empty. |
| `Vba`, `apc/The VBA Project/...` | raw | VBA project (§1.8). |
| `\x05SummaryInformation`, `\x05DocumentSummaryInformation` | raw | OLE property sets (§1.4). |

### 1.3 Preview bitmap

The `Preview` stream holds one Windows bitmap file: a 54-byte header, a colour
table, and the pixel rows. The header fields are little-endian. Where the table
gives a value, the decoder admits only that value; DR-1262 asks for other
values.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 2 | `signature` | `BM`. |
| 2 | 4 | `file_size` | The stream length. |
| 6 | 4 | `reserved` | Two `u16` words `0`. |
| 10 | 4 | `pixel_offset` | Offset of the first pixel row from the start of the stream. |
| 14 | 4 | `header_size` | `40`. |
| 18 | 4 | `width` | Pixel columns, a signed `i32` greater than `0`. |
| 22 | 4 | `height` | Pixel rows, a signed `i32` greater than `0`. The first stored row is the bottom row. |
| 26 | 2 | `planes` | `1`. |
| 28 | 2 | `bit_count` | `8` or `24`. |
| 30 | 4 | `compression` | `0`: the pixels are not compressed. |
| 34 | 4 | `image_size` | The byte length of the pixel rows. |
| 38 | 4 | `x_pixels_per_metre` | |
| 42 | 4 | `y_pixels_per_metre` | |
| 46 | 4 | `colours_used` | `0`. |
| 50 | 4 | `colours_important` | |

An 8-bit bitmap stores a colour table of 256 four-byte entries after the header,
and its `pixel_offset` is `1078`. A 24-bit bitmap stores no colour table, and its
`pixel_offset` is `54`. Each pixel row holds `width × bit_count` bits, padded to
a multiple of four bytes, and the last row ends at the end of the stream.

After it has decoded the rest of the scene, except the document properties
(§1.4), the decoder states a `Preview` of this form as the model asset `document preview` of media type `image/bmp`, with
the stream bytes. A `Preview` that does not open, that has another form, or
that the retained-byte or entity budget left by the scene cannot admit stays
undecoded with `ironcad/scene.decode-pending`, whose message names the reason or
the first check that the stream fails. An empty `Preview` holds no bitmap and is
not charged.

### 1.4 Document properties

The streams `\x05SummaryInformation` and `\x05DocumentSummaryInformation` each
hold one property-set stream (see [OLE property sets](property_set.md)).
`FMTID` is the format identifier of a section.

The decoder states these properties as source attributes:

| Section FMTID | Property | Type | Attribute |
|---|---|---|---|
| `F29F85E0-4FF9-1068-AB91-08002B27B3D9` | `8` | `VT_LPWSTR` | `last_author` |
| Any section that the decoder reads | `0x80000000` | `VT_UI4` | `locale` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `Created Date` | `VT_FILETIME` | `created_filetime` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `Last Saved Date` | `VT_FILETIME` | `last_saved_filetime` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `Last Saved In` | `VT_LPWSTR` | `last_saved_in` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `DocumentVersion` | `VT_LPWSTR` | `document_version` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `ShapeVersion` | `VT_LPWSTR` | `shape_version` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `TreeShapeVersion` | `VT_LPWSTR` | `tree_shape_version` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `File Name` | `VT_LPWSTR` | `file_name` |
| `D5CDD505-2E9C-101B-9397-08002B2CF9AE` | `File Name With Full Path` | `VT_LPWSTR` | `file_path` |

The user-defined section `D5CDD505-2E9C-101B-9397-08002B2CF9AE` names its
properties in its dictionary, and the table gives those names; the decoder
compares them without regard to ASCII case. A `VT_FILETIME` attribute is the
stored `u64` in decimal, and the `locale` attribute is the stored `u32` in
decimal. DR-1263 asks what the user-defined properties mean.

After it has decoded the rest of the scene and the preview (§1.3), the decoder
reads `\x05SummaryInformation`, then `\x05DocumentSummaryInformation`, and
states the attributes as follows:

- It reads the summary-information section
  `F29F85E0-4FF9-1068-AB91-08002B27B3D9` in `\x05SummaryInformation`, and the
  document-summary section `D5CDD502-2E9C-101B-9397-08002B2CF9AE` and the
  user-defined section `D5CDD505-2E9C-101B-9397-08002B2CF9AE` in
  `\x05DocumentSummaryInformation`. It reads the first section of each set
  that reads, and no other section.
- Of the property entries of one identifier in a section, it reads the first
  whose value type lies inside the section.
- It reads the dictionary only under code page `1200`. It keeps the names of
  the dictionary entries before the first entry that does not read.
- It does not read a property that the dictionary names more than once. Of the
  properties that the table gives under one name, it reads only the first,
  also when its value does not read.
- It reads the first locale. It does not read a later locale with another
  value.
- It removes control characters from a value. It does not state a blank value.
  It keeps the value that `\x05SummaryInformation` states for an attribute,
  and does not read another value for that attribute in
  `\x05DocumentSummaryInformation`.

The decoder charges `ironcad/property.unread` for each part that it does not
read, and for each property other than the code page and the dictionary that the
table does not give or whose value does not read, with the reason. It names at
most 32 such parts of one stream, each with at most 64 characters of a property
name, and then charges one note that counts the other parts. A section that lies
outside the stream or whose property list does not read is charged in the same
way, and the other sections of the stream are read. A property-set stream that
does not open, that is shorter than its header, whose `byte_order` is not
`FFFE`, whose section list lies outside the stream, or whose dictionary names
and listed strings, by their stored byte length, or attribute text the
retained-byte budget left by the scene cannot hold, stays undecoded with
`ironcad/scene.decode-pending`, whose message names the reason; the decoder then
states no attribute of that stream. The decoder compares the stored byte length
of each dictionary name and listed string with that budget before it allocates
the string. An empty stream holds no property set and is not charged.

### 1.5 PMI draft database (`PMIDraftDb`)

The `PMIDraftDb` stream starts with two little-endian `u32` words: `version`
and `record_count`. An 8-byte stream with `version = 1` and `record_count = 0`
holds no PMI records and is admitted without loss. Any shorter stream, other
version, nonzero record count, or trailing data stays undecoded with
`ironcad/scene.decode-pending`.

### 1.6 Embedded images (`Image Data`)

The `Image Data` stream is either framed (§2) or raw. Its payload opens with a
little-endian `u16` version word (`2`, `3`, or `5`). A 2-byte payload holds an
empty image table and is admitted without loss.

In versions `2` and `3`, a populated payload holds consecutive image entries to
the end of the stream:

- a `u8` byte length followed by that many printable ASCII path bytes;
- three little-endian `u32` fields: `width`, `height`, and `channels` (`3` for
  8-bit top-down RGB);
- three average RGB bytes and a little-endian `u32` `flags` word (`0`);
- `width × height × 3` raw RGB pixel bytes.

The decoder converts each image losslessly to an uncompressed 24-bit Windows
bitmap and states it as a model asset of media type `image/bmp` named after the
last path segment, under the remaining optional retained-byte and entity
budgets. Populated version `5` tables, unsupported channel counts, nonzero
flags, truncated entries, or streams exceeding the remaining budget stay
undecoded with `ironcad/scene.decode-pending`.

### 1.7 Presentation layers (`Shared Objects`)

The `Shared Objects` stream is framed (§2) or raw. Alongside line-style
(`0x3de2d029`), hatch-pattern (`0x3de00023`), dimension-style (`0x3de2d02b`),
text-style (`0x3de2d001`), and table-style (`0x3de30032`) objects, it stores
presentation layer objects tagged with class GUID
`{3DE2D03F-922D-11CF-AC2E-00A024581E5C}`:

- **Modern form:** a 12-byte header `(u32, 0, 0)` followed by the layer name
  and description in the UTF-16LE record-name form (§5), then `u32 4`,
  `u32 visible` (`0` or `1`), `u32 0`, and four colour bytes.
- **Legacy form:** an 8-byte header `(u32, 0)` followed by the layer name and
  description as `<u8 length><ASCII>` strings, then `u32 4`, `u32 visible`
  (`0` or `1`), `u32 0`, and four colour bytes.

The decoder projects each layer as a neutral presentation layer with its name,
optional non-empty description, and visibility flag under the remaining optional
budget. Because other drafting styles in `Shared Objects` are not decoded, the
stream remains charged with `ironcad/scene.decode-pending`: as decoded in part
when layers were admitted, or else as not decoded, with the reason.

### 1.8 VBA project (`Vba`, `apc`)

A legacy scene can store a VBA project. The `Vba` stream then holds the
little-endian `u32` `1`, and the storage `apc/The VBA Project` holds the
project. IronCAD writes this project also when the user has added no macro. The
storage `_VBA_Project` in it is a VBA project as MS-OVBA defines it, and the
other streams hold records of the host application.

The decoder reads each stream on its own. It admits only the form that this
section gives, which is a project whose one module is the document module
`ThisDocument` without macro source. A stream of another form stays undecoded
with `ironcad/scene.decode-pending`, whose message names the first check that
the stream fails. The decoder states these source attributes, after the document
properties (§1.4) and under the remaining optional retained-byte budget:

| Attribute | Stored in |
|---|---|
| `vba_project_name` | `dir`, record `0x0004`. |
| `vba_project_version` | `dir`, record `0x0009`: the major and the minor version, joined by `.`. |
| `vba_reference` | `dir`, record `0x000D`: the type library identifier. |
| `vba_project_id` | `PROJECT`, the `ID` line. |
| `vba_document_path` | `VBA Project Data`, record `0x01C2`. |

#### 1.8.1 MS-OVBA streams

- `_VBA_Project/VBA/dir` holds one compressed container (MS-OVBA §2.4.1) of one
  chunk. The records follow the order of MS-OVBA §2.3.4.2 and state system kind
  `1`, locale `0x0409`, code page `1252`, no description, no help file, no
  compilation constants, one registered reference named `stdole`, and one
  document module `ThisDocument`. The two forms of each name agree. MS-OVBA has
  readers ignore the two cookie records.
- `_VBA_Project/VBA/ThisDocument` holds a compiler cache up to the source offset
  that `dir` states in record `0x0031`, and then one compressed container of one
  chunk. The source is the eight `Attribute` lines of a document module and
  nothing else: `VB_Name` `"ThisDocument"`, `VB_Base`
  `"0{3DE05005-922D-11CF-AC2E-00A024581E5C}"`, `VB_GlobalNameSpace` `False`,
  `VB_Creatable` `False`, `VB_PredeclaredId` `True`, `VB_Exposed` `True`,
  `VB_TemplateDerived` `False`, and `VB_Customizable` `True`.
- `_VBA_Project/VBA/_VBA_PROJECT` starts with the `u16` `0x61CC`, a `u16`
  version, and a zero byte. MS-OVBA has readers ignore the rest.
- `_VBA_Project/PROJECT` holds the text lines of MS-OVBA §2.3.1: the project
  identifier, the document module, the name that `dir` states, help context `0`,
  the three protection settings, and the `[Host Extender Info]` section. The
  settings `CMG`, `DPB`, and `GC` decrypt (MS-OVBA §2.4.3.3) to protection state
  `0`, no password, and visibility `0xFF`. The key byte of each setting is the
  byte sum of the project identifier.
- `_VBA_Project/PROJECTwm` maps the one name `ThisDocument` to its UTF-16LE
  form.

#### 1.8.2 Host streams

Each host stream is a sequence of records: a little-endian `u16` identifier, a
`u32` byte length, and that many bytes. The streams in this table hold one `u32`
in each record, and the decoder admits only these values:

| Stream in `apc/The VBA Project` | Records |
|---|---|
| `VBA Project Signature` | `0x01CD` = `0`. |
| `Host Project Item Names/Host Project Item List Data` | `0x0136` = `0`, `0x0140` = `2`. |
| `Host Project Item Names/Project_Data_CurVer` | `0x012C` = `1`. |
| `Host Project Item Names/ThisDocument/Project Item Data` | `0x014A` = `1`. |
| `Host Project Item Names/ThisDocument/Control List Data/Control List Data` | `0x00D2` = `0`, `0x00DC` = `0`, `0x00E6` = `0`, `0x00F0` = `1`. |
| `Host Project Item Names/ThisDocument/Control List Data/Control_Data_CurVer` | `0x00C8` = `1`. |
| `Host Project Item Names/ThisDocument/ReqControl List Data/ReqControl List Data` | `0x0262` = `0`. |

`VBA Project Data` holds these records in this order:

| Record | Type | Meaning |
|---|---|---|
| `0x0190` | `u32` | `1`. |
| `0x019A` | `u32` | `1`. |
| `0x01A4` | `u32` | UTF-16 code units in `0x01AE`. |
| `0x01AE` | UTF-16LE | Class of the host document, `{3DE03008-922D-11CF-AC2E-00A024581E5C}`. |
| `0x01B8` | `u32` | UTF-16 code units in `0x01C2`. |
| `0x01C2` | UTF-16LE | Path of the scene file when the project was saved. |
| `0x01CC` | `u32` | Unknown (DR-4065C). |

The decoder charges `ironcad/property.unread` for the value of `0x01CC`.

`Host Project Items` holds record `0x01F4` = `1` followed by seven records,
each preceded by a 10-byte prefix `(u16 tag, u32 1, u32 cookie)` where
`cookie` is a multiple of `16`:

| Prefix tag | Record | Type | Value |
|---|---|---|---|
| `0x7B16` | `0x0208` | UTF-16LE | `ThisDocument` |
| `0x7B2A` | `0x021C` | `u32` | `1` |
| `0x7B35` | `0x021E` | UTF-16LE | `{3DE05005-922D-11CF-AC2E-00A024581E5C}` |
| `0x7B37` | `0x0220` | UTF-16LE | `{3DE03008-922D-11CF-AC2E-00A024581E5C}` |
| `0x7B39` | `0x0222` | `u16` | `3` |
| `0x7B3B` | `0x0224` | `u16` | `0` |
| `0x7B3D` | `0x0226` | `u32` | `0` |

When every prefix and record matches this single-document-module layout with
no trailing bytes, the decoder admits `Host Project Items` without loss; the
16-byte-aligned prefix cookies are ignored as opaque serialization words
(DR-4065C). Any other layout stays undecoded with
`ironcad/scene.decode-pending`.

### 1.9 Empty animation container (`Animation`)

The `Animation` stream starts with a little-endian `u32` `version`. A default
container holds no animation tracks or keyframes and stores class identifier
`{0002C51D-0000-0000-C000-000000000046}`:

- **Legacy form (`142` bytes, `version` `3` or `4`):** `f64 duration` at `4`,
  8 padding bytes at `12`, `f64 fps` at `20`, `f64 frame_step` at `28`
  (`fps × frame_step` within `1e-12` of `1`), zero bytes at `36..52`, `u32 2` at `52`, zero bytes
  at `56..72`, `f64 1.0` at `72`, `f64 duration` at `80`, zero bytes at
  `88..100`, an opaque `u32` word at `100`, the CLSID at `104`, zero bytes at
  `120..132`, and `<u8 9>"Animation"` at `132`.
- **Modern form (`214` bytes, `version` `7`):** `f64 duration` at `4`, 8
  padding bytes at `12`, `f64 fps` at `20`, `f64 frame_step` at `28`
  (`fps × frame_step` within `1e-12` of `1`), zero bytes at `36..60`, `u32 1` at `60`, fixed
  identifier `{96D978F8-5C08-4DDB-8FB8-514164571DCE}` at `64`, zero bytes at
  `80..88`, `u32 4096` at `88`, `u32 0` at `92`, `u32 2` at `96`, zero bytes at
  `100..116`, `f64 1.0` at `116`, `f64 duration` at `124`, zero bytes at
  `132..144`, `u32 1` at `144`, the CLSID at `148`, zero bytes at `164..176`,
  the UTF-16LE record name `"Animation"` (§5) at `176`, and zero bytes at
  `198..214`.

The decoder admits an `Animation` stream of either exact form without loss.
Any shorter stream, unknown version, unexpected length, inconsistent timing,
nonzero reserved region, or differing identifier/name stays undecoded with
`ironcad/scene.decode-pending`.

### 1.10 View settings (`View`)

The `View` stream holds one little-endian record of either legacy or modern
length. Both forms share the same body after the header:

- **Legacy form (`82` bytes, version `0x0501` or `0x0601`):** `u32 version` at
  `0`, `u32 header_word_0` at `4`, `u32 header_word_1` at `8`,
  `u32 display_flags` at `12`, and the 66-byte body at `16`.
- **Modern form (`98` bytes, version `0x0b01`):** `u32 version` at `0`,
  `u32 header_word_0` at `4`, three `u32 1` words at `8..20`,
  `u32 header_word_1` at `20`, `u32 display_flags` at `24`, `u32 0xffffffff` at
  `28`, and the 66-byte body at `32`.

Relative to the start of the 66-byte body:

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `reserved` | `u32 0`. |
| 4 | 1 | `leading_flag` | `u8 1`. |
| 5 | 8 | `param_0` | Finite `f64` view parameter. |
| 13 | 4 | `marker_a` | `u32 1`. |
| 17 | 4 | `marker_b` | `u32 4`. |
| 21 | 32 | `param_1..param_4` | Four finite `f64` view parameters. |
| 53 | 1 | `trailing_flag` | `u8 1`. |
| 54 | 8 | `reserved_tail` | `u64 0`. |
| 62 | 4 | `trailer` | Opaque `u32` trailer word. |

The decoder validates the header, fixed sentinel words, reserved zero regions,
and finite parameters, and states `view_version`, `view_header_words`,
`view_display_flags`, `view_parameters`, and `view_trailer` as source
attributes under the remaining optional retained-byte budget (DR-5920). Any
short stream, unknown version, unexpected length, nonzero reserved region,
sentinel mismatch, or non-finite parameter stays undecoded with
`ironcad/scene.decode-pending`.

### 1.11 Metadata header (`MetaInfo`)

The `MetaInfo` stream is a 20-byte header of five little-endian `u32` words:
`(version, word_1, format, flag, word_4)`, where `version` is `46`, `format` is
`2`, and `flag` is `0` or `1`. The decoder validates those fields and states
`metainfo_version`, `metainfo_word_1`, `metainfo_format`, `metainfo_flag`, and
`metainfo_word_4` as source attributes under the remaining optional
retained-byte budget (DR-5921). Any other length, version, format, or flag
stays undecoded with `ironcad/scene.decode-pending`.

### 1.12 HOOPS display stream (`HSF`)

The `HSF` stream opens with a 12-byte little-endian wrapper
`(u32 11, u32 payload_len, u32 0)` where `12 + payload_len` equals the stream
length, followed by a `;; HSF V21.00 \n` header line and three HOOPS opcodes:

- `0x49` (`I`): `u32 12` file-info flags.
- `0x42` (`B`): `u16 0` followed by six finite little-endian `f32` bounding-box
  coordinates in metres `(min_x, min_y, min_z, max_x, max_y, max_z)` with
  `min_i <= max_i`.
- `0x5a` (`Z`): one zlib-compressed stream ending cleanly in the 4-byte
  termination sequence `29 01 01 7a`, followed by a single zero trailer byte.

The decoder validates the wrapper, header, bounding box, zlib framing, and
termination sequence, and states `hsf_version`, `hsf_bounds_min_m`, and
`hsf_bounds_max_m` as source attributes under the remaining optional
retained-byte budget. Because the compressed HOOPS scene-graph opcodes are not
decoded, the stream remains charged with `ironcad/scene.decode-pending`: as
decoded in part when validation succeeds, or else as not decoded, with the
reason.

## 2. Compressed stream frame

A framed stream holds a 20-byte little-endian header and one or more zlib
blocks.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `magic` | `0x3de3de00`. |
| 4 | 4 | `block_size` | `0x40000` or `0x10000`. The inflated size of each block. |
| 8 | 8 | `payload_length` | Number of payload bytes at the start of the inflated blocks. |
| 16 | 4 | `compressed_length` | Number of zlib bytes of the first block. |

The frame holds `⌈payload_length / block_size⌉` blocks, and at least one. The
first block is the `compressed_length` zlib bytes at offset 20. Each later
block is a little-endian `u32` compressed length followed by that many zlib
bytes. Each block inflates to exactly `block_size` bytes. The inflated blocks,
in stored order, form one buffer. Its first `payload_length` bytes are the
payload, and the remaining bytes are zero.

In a legacy `0x10000`-block frame, the stream may end cleanly at a block
boundary after at least one block with fewer inflated bytes than
`payload_length`. The decoder inflates every present block and returns the
available prefix up to `payload_length`.

## 3. Kernel record tree

The `Brep Data` payload is one node.

A **node** starts with a little-endian `u64` length. The length counts the
length field itself, so an empty node has length 8. The node content is a
sequence of nodes and kernel records that fills the node exactly.

A **kernel record** starts with a little-endian `u32` length. The length counts
the record header and the kernel bytes, and excludes the length field.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `length` | Header and kernel byte count. |
| 4 | 4 | `marker` | Low byte `0x01`; the upper 24 bits vary between records. |
| 8 | 4 | `kernel` | `0x80000001` for ACIS, `0x80000002` for Parasolid. |
| 12 | 12 | `words` | Three `u32` words. Each is `1`. |
| 24 | 4 | `reserved` | `0`, `1`, or `2`. |

The kernel bytes start at offset 28 and fill the remainder of the record.

The second `u32` of an item selects its kind. A nonzero value starts a kernel
record. A node length is less than 2³², so the second `u32` of a node is zero.

The payload node is the scene root. A **pair** is a child node that holds a
kernel record at any depth, directly followed by a kernel record. The child
node of a pair belongs to the feature tree of its part: a pair that it holds at
any depth is a feature shape of that part, and a node that it holds is not an
assembly.

A node below the scene root that holds pairs at any depth is an **assembly**:
each pair that it holds is a part of the assembly, and each assembly node that
it holds is a member assembly. The pairs that the scene root holds are the
parts of the scene.

### 3.1 Parasolid kernel bytes

The kernel bytes are a native binary Parasolid transmit
([`parasolid.md`](parasolid.md) §9). The description names the modeller
version, for example `: TRANSMIT FILE created by modeller version 3401176`. The
schema token has the form `SCH_<modeller>_<schema>_<base>`, for example
`SCH_3401176_34101_13006`. Lengths are metres.

The bodies of the transmit transfer by the rules of [`parasolid.md`](parasolid.md). Their neutral boundary is then completed as that of a SolidWorks partition ([`sldprt.md`](sldprt.md) §6, §7): a complete cylindrical, conical or spherical face receives its derived seam, a coedge whose face and edge carriers determine a parameter-space curve receives it, and a coedge that holds the pcurve of its FIN keeps only that pcurve. A vertexless ring EDGE also follows the partner rule of [`sldprt.md`](sldprt.md) §6.

An intersection support pcurve whose ends miss the solved curve is removed and
reported by `ironcad/body.parasolid-partial`. A spindle torus, whose minor radius
is larger than its major radius, states the outer or the inner sheet that the
boundaries of its faces select.
`ironcad/surface.torus-sheet-assumed` reports a sheet that a boundary point does
not fit in tolerance, and `ironcad/surface.torus-sheet-unresolved` a torus whose
faces select no sheet.

The attributes of the bodies, faces, loops, edges, and vertices of the transmit
transfer as source attributes. The system colour attribute
([`parasolid.md`](parasolid.md) §10) states the colour of its FACE, and the
attribute `SDL/TYSA_NAME` states the name of its BODY or FACE. An attribute record
or field that does not resolve reports
`ironcad/metadata.attribute-unresolved`.

### 3.2 ACIS kernel bytes

The kernel bytes are one interned ACIS binary save stream
([`asm.md`](asm.md) §2.4). It starts with the magic `ACIS BinaryFile` and ends
with the `End-of-ACIS-data` identifier. The save-format word is `3200`, and the
header product string names `IronCAD`. Lengths are centimetres (`asm.md` §4). For a
`helix_int_cur` record that stores the zero vector as its axis, the decoder
states the axis of [`asm-open-items.md`](asm-open-items.md) GC-49 and reports
`ironcad/geometry.helix-axis-assumed` with the count. For an edge without a
stored curve on a closed intersection, where nothing states which way round it
runs, the decoder takes the shorter way and reports
`ironcad/geometry.intersection-way-assumed` with the count.

### 3.3 Legacy ACIS SAT records

In a legacy scene whose `Brep Data` stream uses `0x10000`-block framing, the
payload is a flat sequence of little-endian `u32`-length-prefixed records rather
than a `u64`-length node tree. A 4-byte record holds an empty placeholder word.
Each kernel record opens with three little-endian `u32` words `(1, 1, count)`
followed by `count` consecutive ACIS SAT text streams, each prefixed by its
little-endian `u32` byte length. Active part result offsets come from
`Shape Data` items referenced by `Shape Contents` (§6.1). A record before the
last active part result that is not an active part result is the record of a
shape, whose sweep item holds its offset (§6.2). Stale bytes written past the
active scene records are ignored.
When `Shape Contents` or `Shape Data` is unavailable, the decoder takes the
last record that reads as the part result. If a record after it does not read,
`ironcad/body.legacy-result-assumed` reports the assumption.

In a legacy scene without `Brep Data` (`Shape Contents` version `0x88`), each
part's `kind = 0x0c` item in `Shape Data` embeds one `[u32(1), u32(1), u32
length]`-prefixed ACIS SAT text stream directly inside the item span.

### 3.4 SmartPaint appearances (`Public Access Data`)

The `Public Access Data` stream is framed (§2). Its payload mirrors the
`u64`-length node tree of `Brep Data` (§3), followed by one 297-byte scene
highlight record. Inside the root node, a 297-byte scene-level ambient
SmartPaint record can precede the root's trailing empty 8-byte nodes. Inside a
node, feature and part data records start with
`i32 -4` (`fc ff ff ff`) and end with a 297-byte SmartPaint material record
opening with class GUID `{00028F53-0000-0000-C000-000000000046}`:

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 16 | `class_guid` | `{00028F53-0000-0000-C000-000000000046}`. |
| 16 | 4 | `flags` | Material flags. |
| 20 | 24 | `diffuse_rgb` | Three little-endian `f64` diffuse RGB channels in `[0, 1]`. |
| 44 | 24 | `specular_rgb` | Three little-endian `f64` specular RGB channels. |
| 68 | 24 | `ambient_rgb` | Three little-endian `f64` ambient RGB channels. |
| 92 | 8 | `shininess` | Little-endian `f64` specular exponent. |
| 100 | 8 | `diffuse_intensity` | Little-endian `f64` diffuse weight. |
| 108 | 8 | `specular_intensity` | Little-endian `f64` specular weight. |
| 116 | 8 | `transparency` | Little-endian `f64` transparency in `[0, 1]` (`opacity = 1 - transparency`). |
| 140 | 8 | `ior` | Little-endian `f64` index of refraction. |

As in `Brep Data` (§3), a data record directly following a non-empty child node
corresponds to a part result record. When the extracted part-result count
matches the decoded part results, the decoder projects deduplicated
`IronCAD SmartPaint` appearances with base colour and shader scalars and binds
each part's decoded bodies to its appearance under the remaining optional
budget.

Ahead of the `SmartPaint` record, a part-result data record can hold one
display facet mesh tagged with class GUID
`{00028F47-0000-0000-C000-000000000046}`:

- at offset `24` of the data record, a face-identifier table
  `(u32 3, u32 1, u32 face_count, u32 max_face_id)` followed by `face_count`
  little-endian `u32` face identifiers;
- directly following that table, a 16-byte header
  `(u32 byte_len, u32 0, u32 0, u32 last_face_index)` where
  `last_face_index + 1 == face_count` and `byte_len` spans the header, the
  16-byte class GUID, and every face record exactly;
- `face_count` consecutive face records: either a 4-byte `u32 0` placeholder
  for an empty face slot, or a full face record opening with a 32-byte header
  `(u32 1, u32 0x0900, u32 prim, u32 n_vertices, u32 n_polys, u32 n_poly_words,
  u32 first_poly_arity, u32 0)`;
- `n_vertices` records of six little-endian `f32` values `(px, py, pz, nx, ny,
  nz)` with positions in metres and unit shading normals;
- a `u32 strip_words` count followed by `strip_words × 4` bytes of display
  triangle-strip cache (opcodes `0x11` with count and vertex indices, or `0`
  separators);
- a `u32 poly_block_len` count followed by `n_poly_words` little-endian `u32`
  polygon words (`0xC0000000 | arity` with `arity >= 3` followed by vertex
  indices masked by `0x3FFFFFFF`, yielding exactly `n_polys` polygons),
  `n_poly_words` flag bytes (`0` or `1`), `(n_polys + 1)` little-endian `u16`
  monotonic polygon start offsets (starting at `0` and ending at
  `n_poly_words` when `n_polys > 0`), a `u32 n_edges` count, and `n_edges × 32`
  bytes of edge topology records filling `poly_block_len` exactly.

When a part-result record holds a valid facet mesh and binds to one decoded
body, the decoder scales vertex positions from metres to millimetres,
triangulates each polygon by ear clipping projected onto the dominant axis of
its average vertex normal (preserving outward winding on both convex and
concave faces), and emits a shaded triangle-list tessellation targeting that
body under the remaining optional budget. Feature-level records, edge
topology records, display strip caches, and the 297-byte scene highlight
record remain undecoded, so `Public Access Data` remains charged with
`ironcad/scene.decode-pending`: as decoded in part when SmartPaint bindings
were admitted, or else as not decoded, with the reason.

In legacy scenes (versions `0x11` and `0x14`), each part object's first-list
item `kind = 7` in `Shape Contents` (§6.1) locates a 185-byte `SmartPaint`
record in `Shape Data` opening with the same class GUID and sharing the same
channel and scalar offsets through `ior` (offset `140`). The decoder projects
deduplicated `IronCAD SmartPaint` appearances and binds each legacy part's
decoded bodies under the remaining optional budget.

In version `0x14` legacy scenes, the item `kind = 10` immediately preceding
each part object's `kind = 12` item in `Shape Contents` (§6.1) locates a
display facet mesh in `Shape Data`, spanning from the `kind = 10` offset up to
the `kind = 12` offset:

- a 36-byte header `(i32 -3, u32 7, u32 10, u32 0, u32 0, u32 1, u32 1, u32
  face_count, u32 max_face_id)` followed by `face_count` little-endian `u32`
  face identifiers;
- `(u32 skipped_faces, u32 last_face_index)` where `skipped_faces <=
  face_count` and `last_face_index + 1 == face_count`, followed by the 16-byte
  facet mesh class GUID `{00028F47-0000-0000-C000-000000000046}`;
- `face_count - skipped_faces` consecutive face records filling the rest of
  the item span exactly: either a 4-byte `u32 0` empty slot, or a 32-byte
  header `(u32 1, u32 0x0500, u32 prim, u32 n_vertices, u32 n_polys, u32
  n_poly_words, u32 first_poly_arity, u32 0)`;
- `n_vertices` records of six little-endian `f32` values `(px, py, pz, nx, ny,
  nz)` with positions in metres and unit shading normals;
- `n_poly_words` little-endian `u16` polygon words (`0xC000 | arity` followed
  by vertex indices masked by `0x3FFF`), `n_poly_words` flag bytes (`0` or `1`),
  `(n_polys + 1)` six-byte offset triples `(u16 word_start, u16 flag_start, u16
  0)` (with the single trailing triple ignored when `n_polys == 0`), a `u32
  n_edges` count, and `n_edges × 28` bytes of legacy edge topology records.

A `kind = 10` span can hold the face identifiers and no facets: the header
`(i32 -2, u32 7, u32 10, u32 0, u32 0, u32 1, u32 0, u32 face_count, u32
max_face_id)` followed by `face_count` `u32` face identifiers, which fill the
item span exactly. Such a part has no display mesh, and nothing is charged.

The decoder scales vertex positions from metres to millimetres, triangulates
each polygon with the same ear-clipping routine used for modern display facet
meshes, and emits a shaded triangle-list tessellation targeting each
single-body legacy part under the remaining optional budget.

## 4. Units

The `Document Data` stream stores the scene path, then four unit entries in
this order: a length entry, an angle entry, a second length entry, and a mass
entry. An entry is an f64 directly followed by three adjacent strings: the unit
name, the unit abbreviation, and a precision string. The strings use the
record-name form of §5. The first length entry, the angle entry, and the mass
entry state the scene units, and their f64 is the scale of the unit to the SI
unit. A scene in millimetres stores `0.001`, `Millimeters`, and `mm`, then
`π/180`, `Degrees`, and `deg`, then the second length entry, then `1.0` and
`Kilograms`. A scene in inches stores `0.0254` and `Inches` in the first length
entry. Parasolid kernel lengths are in metres. The root definition states the
scene units also when the scene transfers no body.

Legacy `Document Data` streams open with a little-endian `u32` version word
`0x11` or `0x14` followed by a 44-byte header, then four consecutive unit
entries starting at offset 48. Each entry stores an `f64` scale followed by
three `<u8 length><ASCII bytes>` strings (name, abbreviation, and optional
precision string, which may have length `0`). Version `0x14` stores length
scales in SI metres per unit (`0.001` for `Millimeters`, `0.0254` for
`Inches`), and may store 7-significant-digit conversion constants such as
`0.453592432` for `Pounds`; the decoder compares stored scales to SI factors
within a relative tolerance of `1e-6`. Version `0x11` stores length scales in
centimetres per unit (`0.1` for `Millimeters`), matching the centimetre
internal unit of its SAT body transforms and `Shape Data` placements.

## 5. Scene records

The `Public Access` stream is framed (§2). Its payload is a recursive scene
node tree whose nodes open with the little-endian `u16` tag `0xffe1` followed
by the `u32` scene object identifier (§6). The root node (`id = 0`) carries a
122-byte header before its `u32 kind` word; each descendant node carries a
114-byte header (containing the 12-byte sentinel `04 00 00 00 ff ff ff ff ff ff
ff ff` at offset 38) before its `u32 kind` word. A leaf node (`kind = 4`)
continues with `u32 0xffffffff` and has no child nodes; a branch node
(`kind = 1` for scene containers, `kind = 5` for feature containers) continues
with a `u64` child span, a `u32` part flag (`1` for a part, `0` for an assembly
or feature), and a `u32` child count followed by that many recursive child
nodes. After its children close, each container node writes its own named scene
object record in post-order. When this tree closes cleanly and agrees 1-to-1
with the scene object records, every part and assembly record carries its exact
root-to-node identifier path and binds structurally to its unique matching
`Shape Contents` object (§6) and `Brep Data` span (§3) without charging
`ironcad/placement.bound-by-identity`.

When no complete `0xffe1` tree is present or records include copies, the
decoder falls back to linear record scanning. A record name is the bytes
`ff ff fe`, a `u8` count of UTF-16 code units, and that many little-endian
UTF-16 code units. The count byte `0xff` is followed by the count as a `u16`.
Every counted text behind this marker has this form. A marker with count `0`
opens a record with an empty name when the header of a part copy record of a
nonzero version follows it, and no record otherwise.

The bytes `ff ff ff ff e1 ff` and a `u32` scene object identifier (§6) come
before sibling records whose preceding node ended with `0xffffffff`.

A **feature record** continues after the name with `00 00 00 00 01 00`.

A **scene object record** continues after the name with a 20-byte header.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `version` | Record version. |
| 4 | 4 | `class` | First field of the class GUID. |
| 8 | 12 | `class_tail` | `2d 92 cf 11 ac 2e 00 a0 24 58 1e 5c`. |

The class GUID is `{<class>-922D-11CF-AC2E-00A024581E5C}`. The header of a
class `0x3de1004a` record opens a property set; the version is `2` or `3`. A
class `0x3de1004a` record that follows a feature record, with no class
`0x3de1004a` record between them, is a **part record**. The feature records of
a part come before its part record. A class `0x3de1004a` record that follows
no such feature record is an **assembly record**. An assembly record comes
after the part records of its parts.

A class `0x3de1004b` record is a **part copy record**. A version `2` part copy
record holds the `ModelGUID` property, then a property set of class
`0x3de1004a`, then the matrix. A version `1` part copy record holds the
`ModelGUID` property and the matrix, and places one more occurrence of a part
or an assembly. The decoder reads a part copy record of another version as
a version `2` record and a class `0x3de1004a` record of another version as a
version `2` or `3` record, and reports each with
`ironcad/placement.record-version-unrecognized`. Scene object records of other classes come between feature
records.

The kind of the scene object of a record (§6) selects whether the record
places a part or an assembly. A record places the body of the part result
record (§3) that ends at the `end` of its scene object. A part copy record
whose scene object ends at an empty node holds a **copy path** in its bytes
before its name: twelve zero bytes, the `u32` `1`, and the identifiers of the
scene object whose body the copy places and of its ancestors, from the root
down, each greater than `1`, then a `u32` `0` or `1`. The copy lies in the
assembly that holds that scene object.

Without a readable scene object, the decoder binds by rank: the part records,
without the copy records, bind to the part result records in stored order. A
part result record whose body does not decode keeps its rank.

The property set holds named properties. A property is the bytes `f4 ff`, a
`u32` name length in bytes, the NUL-terminated little-endian UTF-16 name, a
`u16` value type, and the value. Type `8` is a string: a `u32` byte length and
the NUL-terminated UTF-16 text. Type `5` is an f64; the value `-1e300` marks an
unset property. Type `3` is an i32. Type `0` holds no value. The properties include `PartName`, `Part Number`,
`Description`, `Classification`, `PartVolume`, `PartMass`, `MassDensity`,
`SizeboxHeight`, `SizeboxLength`, `SizeboxWidth`, `StartTaper`, `EndTaper`,
and `ModelGUID`. Values are SI: lengths are metres, masses are kilograms, and
`MassDensity` is kilograms per cubic metre.

The decoder states the texts `PartName`, `Part Number`, `Description`, and
`Title` as the label, the part number, the description, and the title of the
product definition, and a positive `PartMass` and a positive `MassDensity` in its
mass record. Every other set property is a source attribute of the definition
with the stored number or text. When a property set repeats a name, the first
value is that of the field or the mass record, and each other value is an
attribute.

The `ModelGUID` value is a brace-enclosed GUID string. The record matrix
follows the end of that string and a flag byte `1`. In a class `0x3de1004a`
record of version `2`, the flag is at a fixed offset.

In the **short form**, the flag directly follows 32 bytes.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 32 | `gap` | Bytes after the `ModelGUID` text. |
| 32 | 1 | `flag` | `1`. |
| 33 | 128 | `matrix` | Sixteen little-endian f64 values in row order. |

In the **long form**, two `u32` words come between those 32 bytes and the flag.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 32 | `gap` | Bytes after the `ModelGUID` text. |
| 32 | 8 | `words` | `0`, `1`. |
| 40 | 1 | `flag` | `1`. |
| 41 | 128 | `matrix` | Sixteen little-endian f64 values in row order. |

In a part record of version `3`, a property set of class `0x3de50020` comes
between the `ModelGUID` text and the flag. In a version `2` part copy record,
the part property set comes there.

Rows 1 to 3 of `matrix` hold a 3 × 3 block and the value `0`. Row 4 holds a
translation in metres and the value `1`. The matrix of a part record places
the part frame in the frame of its parent: a point `p` of the part frame lies
at `p · R + t`, where `R` is the 3 × 3 block and `t` the translation. The
parent of a part that an assembly holds is that assembly. The matrix of an
assembly record places the assembly in the frame of its parent in the same
form. The parent of an assembly that the scene root holds is the scene, and the
parent of a member assembly is the assembly that holds it. A part at
the scene origin stores the identity matrix. A part turned by 30° about the
scene Z axis stores the rows `(cos 30°, sin 30°, 0)` and `(-sin 30°, cos 30°, 0)`
in the first two rows of `R`.

`Shape Data` holds one matrix of the same form for each shape of a part. It
maps a point of the kernel body of the shape to the part frame as `p · R + t`
(§6.2).

## 6. Scene objects

The `Shape Contents` stream is framed (§2). Its payload holds the scene
objects in scene browser order: features, parts, assemblies, patterns, lights,
and views. The features of a part come before the part, and the members of an
assembly come before the assembly. A **scene object entry** is a 20-byte
header, the object name in the record name form of §5, a `u32` `0`, and a
sequence of 56-byte items that ends with a terminating item.

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `version` | `0x250`, `0x253`, or `0x26d`. |
| 4 | 8 | `end` | Offset in the `Brep Data` payload where the kernel data of the object ends. |
| 12 | 4 | `reserved` | `0`. |
| 16 | 4 | `id` | Object identifier. |

An item has this form:

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `tag` | `4`. |
| 4 | 8 | `handle` | All bytes `ff` in the terminating item. |
| 12 | 2 | `kind` | Item kind. |
| 14 | 2 | `count` | `1`. |
| 16 | 8 | `reserved` | `0`. |
| 24 | 8 | `data_offset` | Offset of the item data in the payload that `size_tag` names. |
| 32 | 4 | `size_tag` | `16` where the item data lie in `Shape Data`, `17` where they lie in `Public Access Data`. |
| 36 | 4 | `data_size` | Byte count of the item data. |
| 40 | 4 | `object_version` | The header `version`. |
| 44 | 8 | `object_end` | The header `end`. |
| 52 | 4 | `trailer` | `0`. |

An object that holds an item of kind `20` has a body: it is a part or a
feature. An object that holds an item of kind `25` and no item of kind `20` is
an assembly. The identifiers of the children of one parent differ from each
other.

The `end` of a part is the end of its part result record. A copy that places
the body of a part stored before it has the `end` of that part. A copy stored
before the part whose body it places, a pattern, and another object without
kernel data each add an empty node, and their `end` is the end of that node.
The `end` of an assembly is the end of its assembly node, which is also the
end of its last member. The `end` of a feature lies inside the child node of
the pair of its part, or is the end of that child node.

A shape and a part store two names. The first name and an item sequence, which
directly follows it, come before the entry. The first name of an edge treatment
is empty. The entry header starts at the byte 40 of the terminating item of that
first sequence, so the last 16 bytes of the item are the first 16 bytes of the
header, and only the `id` lies between the item and the entry name. The profile
of a sweep comes before the sweep. It stores the name `2D Profile1` and one item
sequence, and has no entry of its own.

### 6.1 Legacy scene objects and placements

Legacy scenes store an unframed `Public Access` tree opening with a `u16` tag
`0xfffb` (version `0x14`) or `0xfffd` (version `0x11`). Each node stores its
`u32` object identifier, a zero-terminated list of `u32` copy-path identifiers,
a `has_children` word, and a `has_props` word; a branch node lists its `u32`
child count, its recursive children, a counted list of class property blocks
(`[16-byte GUID][u8 flag][u32 length][bytes]`), and a 17-byte (`0xfffb`) or
16-byte (`0xfffd`) trailer. The children of the root node (`id = 0`) identify
the active top-level parts of the scene; trailing bytes after the root node are
stale records from an earlier save.

Legacy `Shape Contents` streams open with a `u32` version word `0x88` (unframed,
version `0x11`) or `0x9c` / `0x9d` (`0x10000`-framed, version `0x14`). Each
object carries a first list of 24-byte items ending in `kind = 0`, followed by
its `u32` identifier, a `<u8 length><ASCII>` name, a `u32` `0`, and a second
list of 24-byte items ending in `kind = 0`. Each 24-byte item stores `u16 kind`,
`u16 flags`, `u32` `1`, two `u32` header words, and a `u64` byte offset into
`Shape Data`. For a part object, first-list item `kind = 0x0c` locates the part
B-rep descriptor in `Shape Data` (a `(1, 1, offset)` triple pointing into
`Brep Data` in version `0x14`, or an embedded `(1, 1, length)` SAT stream in
version `0x11`), and second-list item `kind = 0x04` locates the placement
parameter block in `Shape Data`.

An item ends where the next item of its list starts. The offset of the
terminating item is the end of the last item.

The placement parameter block is a placement table (§6.2). Its lengths are
metres in version `0x14` and centimetres in version `0x11`.

A part object holds an item of kind `12`. Its shapes are the children of its
node in the `Public Access` tree, in the order of the children. The objects of
`Shape Contents` have the same order, and each part comes after its shapes. The
profile of a sweep comes before the sweep; it has an empty name and the
identifier `0`. Zero bytes can stand between the last shape and the part.

A child of a part can be a part. This **nested part** comes directly after its
own shapes. It holds an item of kind `12` that locates its own part result, and
it has one placement, from the frame of that result to the frame of the outer
part. The solid of a nested part is a shape of the outer part.

A shape whose first list is absent starts with its identifier directly after the
second list of the object before it. This **linked shape** repeats another shape
at its own placement and has no kernel record. The copy path of its node holds
the identifier of a part and then the identifier of the shape that it repeats.
The linked shape can come before that shape.

### 6.2 Shapes of a part

The item kinds of a shape, a profile, and a part are:

| Kind | Object | Item data |
|---|---|---|
| 1 | Profile, edge treatment | Table 3: size box. |
| 3 | Profile | Two `u32` words, then a profile curve. The second word is the ordinal of the curve. One item for each curve. |
| 4 | All | A `u32`, then table 6: placement. |
| 5 | All | A `u32`, then table 5: anchor. |
| 7 | Part | In a legacy scene, a 185-byte `SmartPaint` material record (§3.4). |
| 10 | Part | In a version `0x14` legacy scene, a display facet mesh (§3.4). |
| 12 | Part | In a legacy scene, the `u32` words `1` and `1` and the `u32` offset of the part result in `Brep Data`. |
| 13 | Edge treatment | Table 17: edge treatment. |
| 14 | Sweep | A topology block, table 13: sweep definition, and the sweep ends. |
| 20 | Shape, part | Table 19, then the placement matrix in a modern scene. |

A **parameter table** holds the parameters of an item. All words are
little-endian. A modern table has this header:

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `marker` | `i32` `-4`. |
| 4 | 4 | `length` | Byte count of the table after this field. |
| 8 | 4 | `version` | Table version. |
| 12 | 4 | `table` | Table number. |
| 16 | 4 | `reserved` | `0`. |
| 20 | 4 | `slot_count` | Count of the slots that follow. |

A legacy table has the marker `-3`, or `-2` in version `0x11`, and no `length`
field. A slot has this form:

| Size | Field | Meaning |
|---|---|---|
| 4 | `lead` | A word that varies. |
| 4 | `index` | Slot number. |
| 4 | `elements` | Element count. |
| 4 | `formula_count` | Count of the formulas that follow. |
| variable | `formulas` | For each: the `u32` element, a `u32` that is not `0` where a text follows, and that text. |
| 2 | `type` | `1` length, `2` angle, `4` number, each an f64; `0x100` and `0x200` an `i32`. The bit `0x8000` marks an array. |
| 2 | `count` | Value count. |
| 2 | `flags` | `0` where the values follow. `0x1000` where the slot has no value and no more bytes. |
| variable | `values` | `count` values. For array slots (`type & 0x8000`), `count` may be less than or equal to `elements`. |

A formula text is a record name (§5) in a modern table, and a `u8` count with
that many ASCII bytes in a legacy table. The stored value is the result of the
formula. Lengths are metres and angles are radians. A placement or anchor slot
without a value is `0`.

**Anchor and placement.** In tables 5 and 6, slots `1` to `3` hold a
translation, slots `4` to `6` an axis, and slot `7` a right-handed angle about
that axis. In table 6, slot `9`, when set to `1`, reflects the local `x` axis
before the rotation and translation; a value of `0` or an unset slot leaves it
unchanged. A table is the map that applies that optional reflection, turns by
the angle about the axis through the origin, and then moves by the translation. With `A`
the anchor of a shape and `P` its placement, `P · A⁻¹` maps the frame of the
shape to the frame of its part.
Item 20 of a modern shape holds the same map: table 19 without a slot, four
`u32` words, and sixteen f64 values in the form of the record matrix of §5. The
placement of a profile maps the profile plane, `z = 0`, to the frame of its
sweep.

**Profile curve.** Table 4 holds arrays with one element for each point:

| Slot | Meaning |
|---|---|
| 1, 2 | `x` and `y` of the point. |
| 3 | Radius of a rounded corner. For a circle, `x` of a vector from the centre to a point of the circle. |
| 4 | Not `0` for an arc. For a circle, `y` of that vector. |
| 9 | Bulge of the edge that ends at the point: the height of the arc over the length of its chord. It is positive where the arc lies to the left of the chord, so the arc turns clockwise. |
| 10 | Code of the point. The first point of a construction line has `4` in a modern and `2` in a legacy scene. In a legacy scene, the first point of a construction circle has `1` and of a profile circle `0`. In a modern scene, the first point of a profile circle has `1`. |

After the table come a `u32` edge count `n` and the edges. The curve has the
points `0` to `n`; the arrays can hold more elements, which have no meaning. The
second `u32` after the table is the kind of the first edge: `0` a line, `1` an
arc, `3` a circle, `7` a rounded corner. In a legacy scene, each edge is the
`u32` kind and a `u32` identifier.

Where the first edge of a closed chain is a rounded corner, it rounds the corner
between the last edge and the second edge. Two arcs of one circle that together
make a full turn are that circle.

A circle has one edge. Its first point is the centre, and its radius is the
length of the vector in slots `3` and `4`. The second point is the centre or the
point of the circle at the end of the vector. A construction line has one edge
and two points, and has no ends. An edge that ends where it starts is no curve.
A circle whose radius is not positive is not stated, and
`ironcad/sketch.curve-degenerate` reports it.
Where such an edge has a radius in slot `3`, an arc of that radius replaces the
corner at the point, tangent to the lines on both sides. A chain of edges that
does not close is a reference line and bounds no region.

**Sweep definition.** The slots of table 13 that define a sweep are:

| Slot | Meaning |
|---|---|
| 1 | `1` where the shape removes material. No value where it adds material. |
| 37 | Angle of a revolved shape. The axis is the `y` axis of the profile plane. The turn starts at the profile plane and is right-handed about that axis. |
| 47 | Draft angle of an extrusion. No value where the side faces are parallel to the normal of the profile plane. |
| 55 | Length ahead of the profile plane, along its normal. |
| 56 | Length behind the profile plane. |

A shape with a value in slot `55` and none in slot `37` is an extrusion. A shape
with a value in slot `37` and none in slot `55` is a revolution. Modern tables
also hold `3` in slot `62`, `1` in slot `75`, and `2` in slot `78`.

An extrusion with a draft has the section of the profile in the profile plane.
Each side face leans by the draft angle from the normal of that plane. A negative
angle makes the section smaller with the distance from the plane.

**Sweep ends.** After table 13 of an extrusion come the kinds of its two ends:

| Offset | Size | Field | Meaning |
|---|---|---|---|
| 0 | 4 | `revolved` | `0` for an extrusion, `1` for a revolution. |
| 4 | 4 | `constant` | `1`. |
| 8 | 8 | `varying` | Two words without a known meaning. |
| 16 | 4 | `ahead` | Kind of the end ahead of the profile plane. |
| 20 | 4 | `behind` | Kind of the end behind the profile plane. |

The kind `0` is an end at the length in slot `55` or `56`. The kind `1` is an end
through all of the part: the slot holds a length that has no effect, and the
kernel record ends at or past the material of the part. The kind `2` is an end at
a face of the part.

In a legacy scene, the topology block of item 14 starts with the `u32` words `1`
and `1` and the `u32` offset of the kernel record of the shape in `Brep Data`.
In a modern scene, the `end` of a shape is the end of its kernel record. The
kernel record holds the solid of the sweep in the frame of the shape. A kernel
body has one edge where consecutive profile edges lie on the same line or
circle. An edge treatment has no kernel record; its `end` in a modern scene is
the end of an empty node.

**Edge treatment.** Table 17 holds `3` for a blend and `4` for a chamfer in slot
`1`, and two sizes in slots `3` and `4`. The slot `1` can have no value.

**Loft and shell.** In a legacy scene, item `30` of a loft starts with the
`u32` words `1`, `1`, and the `u32` offset of its kernel record in `Brep Data`,
followed by section data and parameter table `14` (marker `-3`), where slot
`1` holds `1` if the loft removes material and has no value if it adds
material. Item `32` of a shell starts with `1`, `1`, and the `u32` offset of
its kernel record in `Brep Data`, followed by face data and parameter table
`50` (marker `-3`), where slot `1` holds `1` and slot `57` holds the wall
thickness in metres.

### 6.3 Feature history

The decoder states an ordered body container for each part whose shapes read and
have different identifiers, with one feature for each shape in stored order. It
types a shape as an extruded or revolved profile only where all of these
conditions hold:

- Each slot of table 13 that has a value is in the table of §6.2 or is one of
  the three constant slots with its constant.
- The profile has at most 4096 edges.
- The profile of a revolution lies on one side of the axis, and no arc of it is
  a half circle or more.
- The profile of an extrusion with a draft is one closed curve whose edges are
  tangent where they meet, and no material lies behind the profile plane.
- The kernel record holds one solid body. Each face of the body lies on a face
  of the sweep with the same outward normal, and each face of the sweep holds a
  face of the body. The vertices and the arcs of the two are the same.
- The placement of the shape puts faces of the sweep on faces of the part
  result, with opposite normals where the shape removes material. The planes
  must have two directions, or one face must be curved. Free-form NURBS face
  carriers (including under proper-rigid placement wrappers) are evaluated via
  their nearest-point foot distance and oriented unit normal (`du × dv`,
  negated when `normal_reversed` is set), and count as curved only when at
  least two matched face samples have non-parallel normals.
- An end through all of the part has no vertex of the part result past it.
- The first shape of a part adds material. The one shape of a part has all of
  the faces of the part result and no others.

A nested part is a shape of its outer part where the faces of its own part result
lie on faces of the outer part result in the same way. As the first shape it is
a stored body. As a later shape it is a native operation with that solid as its
tool body, because no field states whether it adds or removes material. A loft
with a recognized boolean sense in table `14` slot `1` is verified in the same
way using that sense, and emitted as an unresolved loft with option
`ironcad:removes` and its verified solid as its tool body. A shell after the
first shape with `slot 1 = 1` and a positive wall thickness in table `50` slot
`57` is verified against the outer part result with reversed normals, and
emitted as an unresolved shell with option `ironcad:thickness` and its verified
solid as its tool body. An extrusion whose table `13` holds only recognized
slots and whose ends are in `0..=2` with at least one end of kind `2` (up to a
face) is verified in the same way using its boolean sense, and emitted as an
unresolved extrusion with options `ironcad:removes` and
`ironcad:end_up_to_face` and its verified solid as its tool body (or as a
stored base body when adding at index `0` in a multi-shape part). A hollow sweep
whose table `13` holds `slot 13` in `1..=3` and a positive wall thickness in
`slot 14` and whose legacy `Brep Data` record stores two SAT streams is
verified by matching the first (outer) solid against the part result with the
sweep's boolean sense and the second (inner cavity) solid with the opposite
sense; when both match, it is emitted as an unresolved extrusion or revolution
with options `ironcad:removes` and `ironcad:thickness` and both verified solids
as its tool bodies (including when it is the first or only shape of a part,
unless it removes material at index `0`), settling both streams of the record.
A linked shape has the profile, the sweep or loft definition, and the kernel record of
the shape that it repeats, and is typed or verified under the same conditions where that
shape is typed. In a legacy scene, when the referenced group anchor has no kernel record
of its own and exactly one sibling in the same group holds a record, that sibling serves
as the canonical source for the other recordless members of the group.

A closed curve inside an odd number of other closed curves bounds a hole. The
first typed shape makes a new body. Each later typed shape joins its solid to
the body or cuts it from the body. The decoder states the profile as a sketch
that a sketch feature holds. A construction line, a construction
circle, and an open chain are construction curves of the sketch.

The solid of a typed shape is a stored state of the design: the state after the
first shape, or the tool body of a later shape. The current model is the state of
a part of one shape, so the decoder states no other. It then retains the kernel
record as a record that can hold other model content. It also retains the record
where an attribute of the solid has an owner that a stored state cannot name, for
example a loop or a surface, and charges
`ironcad/metadata.attribute-unresolved`.

Every other sweep is an extrusion or a revolution without operands. An edge
treatment is a fillet or a chamfer without operands, or a native operation where
slot `1` has no value, and states its sizes. A nested part that is not a shape of
its outer part is a native operation. A kernel record without a typed shape is retained with
`ironcad/body.feature-shape-retained`. The decoder does not read the shapes of a
version `0x11` scene. A decode at geometry depth reads no shapes and does not
charge the retained kernel records.

## 7. Given-up parts and strict floors

The decoder gives up a part (CADIR §3.3) in these cases:

| Part kind | Bytes | Cause |
|---|---|---|
| `stream` | The `Brep Data` stream, as its digest, when the stream does not open, its frame (§2) does not read, or its record tree (§3) does not read. | `record.unreadable` |
| `stream` | The `Public Access` stream, as its digest, when the stream does not open or its frame (§2) does not read. Bodies remain in their part frames. | `record.unreadable` |
| `stream` | The `Shape Contents` stream, as its digest, when the stream does not open or its frame (§2) does not read. The records bind by rank (§5). | `record.unreadable` |
| `stream` | The `Brep Data`, `Public Access`, or `Shape Contents` stream, as its digest, when its frame (§2) declares a block above the decoder's limit for one inflate. | `record.undecoded` |
| `stream` | `Brep Data`, `Public Access`, `Shape Contents`, or `Document Data` when its joined copy exceeds the remaining retained-byte budget. | `record.undecoded` |
| `stream` | The `Document Data` stream, as its digest, when the stream does not open. The root definition then states no units (§4). | `record.unreadable` |
| `stream` | An inventoried compound stream has a broken sector chain or a physically short extent. Its digest covers accessible bytes in chain order. | `record.unreadable` |
| `stream` | Another stream that the scene can spare (§1.3 to §1.12, §3.4), as its digest, when it does not open in the budget left by the scene. | `record.undecoded` |
| `kernel-record` | The kernel bytes of a record whose kernel tag is not that of ACIS or Parasolid (§3). `ironcad/record.kernel-unrecognized` states the tag. | `record.undecoded` |
| `kernel-record` | The kernel bytes of an ACIS result record whose save stream does not frame. | `record.unreadable` |
| `kernel-record` | The kernel bytes of an ACIS record whose header does not read, of a result record whose framed ACIS records or Parasolid transmit the decode does not read, or of a result record whose identities do not move into its record namespace. | `record.undecoded` |

Container depth and inspect check stream extents and hash the accessible bytes of a stream that they give up. A joined copy is made for a fragmented stream whose contents the scene reader uses.

The digest is bounded by the declared stream length. A chain that reaches
no available sector gives the empty digest. A session-wide resource refusal
stops the decode.

`ironcad/container.noncanonical` carries strict floor Warning (CADIR §3.2)
for other compound deviations. The stream give-up charges a broken chain.
Other IronCAD diagnostics use their default severity without a strict floor.

## 8. 2D drawing files (`.icd`)

An IronCAD `.icd` 2D drawing uses Microsoft Compound File Binary (OLE2 CFBF),
dispatched alongside `.ics` scenes under dialect `ironcad:icd` (DR-5860).

### 8.1 Drawing container identity

A compound file that does not match the `.ics` scene identity (§1.1) is
classified as an IronCAD 2D drawing (`ironcad:icd`) when any of the following
hold (entry names compare without regard to ASCII case):

- The root directory contains an `ICDrawing` storage or stream (or any entry
  under `ICDrawing/`).
- The root directory contains `DrawingDocument` (or an entry under
  `DrawingDocument/`) together with at least one drawing companion entry
  (`Contents`, `Document Data`, `Preview`, `Shared Objects`, `Sheets`, `Views`,
  `\x05SummaryInformation`, or `\x05DocumentSummaryInformation`).
- The root storage CLSID is `0002c52c-0000-0000-c000-000000000046` together
  with `Drawing Data`, `DrawingDocument`, or a drawing companion entry.
- The root storage CLSID is `0002c52b-0000-0000-c000-000000000046` without the
  `.ics` B-rep/shape identity, paired with `Drawing Data`, `DrawingDocument`,
  or both `Contents` and `Document Data`.

This identity is disjoint from SolidWorks, Autodesk Inventor, Alibre Design,
Solid Edge, Revit, MicroStation DGN v8, legacy NX, and generic OLE2 Office
documents.

### 8.2 Extracted metadata and explicit losses

At container depth, `.icd` inspection and decode report the compound directory
entries, any container deviations (`ironcad/container.noncanonical`), and any
damaged stream give-ups without reading drawing payloads.

At full decode depth, the decoder:

- Reads `\x05SummaryInformation` (`title`, `subject`, `author`, `keywords`,
  `comments`, `template`, `last_author`, `revision_number`, `created_filetime`,
  `last_saved_filetime`, `application`), `\x05DocumentSummaryInformation`
  (`category`, `manager`, `company`), and user-defined IronCAD properties
  (§1.4 plus `DrawingVersion`, `AppVersion` / `ApplicationVersion`,
  `SheetCount`, and `ReferencedScene` / `LinkedScene` / `SceneFile`), accepting
  both UTF-16LE (`VT_LPWSTR`) and section code-page (`VT_LPSTR`) strings.
- Extracts a valid `Preview` bitmap (§1.3) as a `document preview` `image/bmp`
  model asset, presentation layers from `Shared Objects` (§1.7) when present,
  and document units from `Document Data` (§4) when present.
- Inspects drawing directory structure (`Sheets/...`, `Views/...`) and bounded
  drawing metadata streams (unframing §2 payloads where framed) to collect
  declared sheet names, view names, and referenced `.ics` scene paths.
- Emits structured CADIR source attributes (`document_kind = "drawing"`, sheet,
  view, and referenced-scene metadata), `Drawing` records (`Sheet` with
  `Unstated::Members` and `Set`) when sheets are declared, external
  `ProductDefinition` entries for referenced `.ics` scenes, and a root
  `ProductDefinition` carrying units, title, description, and file name.
- Emits explicit typed losses for unmodeled 2D drawing content:
  `ironcad/drawing.sheets-not-transferred`,
  `ironcad/drawing.views-not-transferred`,
  `ironcad/drawing.dimensions-not-transferred`,
  `ironcad/drawing.annotations-not-transferred`,
  `ironcad/drawing.referenced-scenes-external` (when `.ics` references exist),
  and `ironcad/drawing.decode-pending` for unread or partially-scanned drawing
  streams.
