# SolidWorks `.sldprt`: Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

---

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/sldprt.md`](../layouts/sldprt.md), generated from `docs/layouts/sldprt.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. File container

SLDPRT uses two outer envelopes. The block envelope begins with the header and
frames below. The compound-document envelope begins with the OLE2 magic
`d0 cf 11 e0 a1 b1 1a e1`; its UTF-16LE directory contains the
`ISolidWorksInformation` stream, or a root `Header2` stream together with a
`Contents/<name>-ResolvedFeatures` stream.

The compound-document envelope uses Compound File Binary version 3 or 4. Its
header sector is 512 or 4096 bytes respectively; regular sectors have the same
size and mini sectors are 64 bytes. Header DIFAT entries and chained DIFAT
sectors identify FAT sectors; the last DIFAT sector links to ENDOFCHAIN, and a
FREESECT link there is malformed. FAT chains identify the directory stream, the
root mini stream, the mini-FAT stream, and regular streams. Directory entries
are 128 bytes and carry a NUL-terminated UTF-16LE name, object type, left and
right sibling identifiers, child identifier, first sector, and u64 stream size.
The sibling trees and storage children form slash-qualified stream paths such
as `Contents/Config-0-Partition`.

The decoder reads a compound document whose last DIFAT sector links to
FREESECT, and a stream whose chain has no ENDOFCHAIN terminator. Each such
deviation is the loss `sldprt/container.noncanonical`. This code carries
strict floor Warning (CADIR §3.2), so a pinned decode refuses the document. A
stream whose chain is broken is given up as a `compound-stream` part (§1.5).
No other SolidWorks code carries a strict floor.

A directory slot whose object-type byte is zero is unallocated. Its name,
links, color, sector, and size fields are not interpreted, even when those
fields contain nonzero stale bytes. The slot remains in the directory index so
directory identifiers retain their numeric positions, but it does not enter a
sibling tree or a storage path. A nonzero object type is `1` for a storage, `2`
for a stream, or `5` for the root storage.

Streams smaller than the 4096-byte mini-stream cutoff use 64-byte sectors in
the root storage stream and follow the mini FAT. Other streams follow the
regular FAT. In both allocation modes, the chain contains exactly
`ceil(stream_size / sector_size)` sectors and the final sector is truncated to
the directory entry's stream size.

Compound streams whose names end in `__ZLB` use a nested semantic-payload
wrapper. The wrapper is the 16-byte magic
`23 1d d5 71 da 81 48 a2 a8 58 98 b2 1b 89 ef 99`, followed by the
uncompressed byte count as u32 LE, the complete zlib-member byte count as u32
LE, that zlib member, and an 8-byte trailer. The zlib member expands to exactly
the declared uncompressed byte count. A wrapper whose uncompressed byte count
or zlib-member byte count is zero holds an empty stream, as does such a frame
of the chained-section form. Decoders retain the wrapper bytes and
apply semantic parsers to the inflated bytes.

Native block payloads that carry wrapped Parasolid streams use a chained-section
form. The payload is a sequence of sections, with optional zero padding inside
each section:

```
section := chain_len u32 LE, magic bytes[16], frame+, zero padding
frame   := uncompressed_size u32 LE, zlib_member_size u32 LE,
           zlib_member[zlib_member_size]
```

The magic is the same 16-byte value as the compound wrapper. `chain_len` is the
number of bytes after the `chain_len` field and before the next `chain_len`
field, or the end of the payload. It includes the magic, every frame, and the
section's zero padding. Each frame inflates to exactly `uncompressed_size`;
the declared member extent is the complete zlib member. Concatenating the
inflated frames of one section in payload order produces one complete
Parasolid stream. A frame whose uncompressed byte count or zlib-member byte
count is zero adds no bytes to the concatenation, and the next frame starts
after its declared member. The concatenation occurs before stream-header parsing and
record scanning, so records may cross frame boundaries. Every section is
extracted independently, including partition and deltas sections. A section
with one frame is the degenerate chained form.

A frame whose member does not inflate to `uncompressed_size`, a frame whose
member runs past the section, or bytes after the frames that are neither a
frame nor zero padding cut the section at that frame. The frames before the
cut concatenate to the section's stream, which then ends early; the bytes from
the cut to the section end are given up. A section cut at its first frame holds
no stream and is given up whole.

### 1.1 Outer header and block frame

The file starts with an 8-byte header: `file_id` (u32), then `version` (u32 **big-endian**; observed value `0x00000004`). The decoder stores the word in the `outer_version` attribute. Every value decodes; another value applies the native block grammar as an assumption and charges `source.dialect-unverified`. A compound-file part has no outer header and no `outer_version` attribute. The rest is a sequence of compressed blocks.

Native compressed members use ZIP local-file-header fields with a substituted
four-byte signature token and nibble-swapped member names. The signature token
is retained as opaque bytes. Every local header of one file carries one local
token, every central header carries one central token (§1.3), and the
end-of-directory root carries a third (§1.4). The three tokens are nonzero and
pairwise distinct. `file_id` is nonzero, and files with the same `file_id`
carry the same three tokens. The archive coordinate zero is absolute file offset
8. The field marker begins four bytes after the local signature. In the native
DEFLATE profile, the marker is `14 00 06 00 08 00`: version needed 20,
general-purpose flags 6, and compression method 8.

The layout follows [PKWARE ZIP APPNOTE §§4.3.7 and 4.4.6](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT).
All fields below use little-endian order. `zip_local_header` fixed size is 30 bytes.
Offsets start at the substituted local signature.

| Offset | Type | Field |
| ---: | --- | --- |
| +0 | bytes[4] | signature |
| +4 | u16 | version_needed |
| +6 | u16 | flags |
| +8 | u16 | method |
| +10 | u16 | mod_time |
| +12 | u16 | mod_date |
| +14 | u32 | crc32 |
| +18 | u32 | comp_sz |
| +22 | u32 | uncomp_sz |
| +26 | u16 | name_len |
| +28 | u16 | extra_len |


The encoded name follows the fixed header, then `extra_len` extra bytes, then
`comp_sz` raw-DEFLATE bytes. The payload expands to exactly `uncomp_sz` bytes
and has CRC-32 `crc32`. Swapping the high and low nibble of each name byte
produces names such as `Contents/Config-0-Partition` and `PreviewPNG`.

The declared compressed interval contains one complete raw-DEFLATE stream.
End-of-stream coincides with the interval end; trailing compressed-interval
bytes are invalid. Empty members obey the same size, CRC, and stream-end
rules. Marker-shaped bytes inside a validated compressed interval are payload
bytes, not cache cells or directory records.

The zero-extra local-field projection has a 26-byte fixed prefix. It starts at
the field marker and preserves the existing packed field names:

```text
marker bytes[6] ; version needed, flags, method
type_id u32 LE ; packed ZIP modification time/date
crc32 u32 LE ; CRC-32 of decompressed payload
comp_sz u32 LE ; compressed size
uncomp_sz u32 LE ; uncompressed size
pre_sz u32 LE ; name length with zero extra length
```

In that projection, `pre_sz` packs the adjacent ZIP u16 name length and zero
u16 extra length; `block_end = marker_offset + 26 + pre_sz + comp_sz`.
With a nonzero extra length, the complete ZIP extent instead uses the sum of
the two u16 lengths. The packed u32 is not that sum.

`type_id` packs two ZIP u16 fields: MS-DOS modification time in the low half
and modification date in the high half. It does not identify a payload type.
The time encodes seconds divided by two in bits 0..4, minutes in bits 5..10,
and hours in bits 11..15. The date encodes day in bits 0..4, month in bits
5..8, and year minus 1980 in bits 9..15. Preserve the raw bits even when they
do not form a valid calendar date or clock time. Several members of one file
can carry the same word. Local and central fields for
one member carry the same raw time/date, CRC, sizes, name length, and name.

### 1.2 Cache-cell section-index grid

The cache marker-relative fixed prefix is 26 bytes. `cache.marker at +0`
is the six-byte marker; `cache.type_id at +6` is the packed ZIP time/date
u32 LE. The size and name-length fields are u32 LE.

The bytes before the first valid block and the long inter-block gaps hold a **fixed-cell section-index grid** reusing the outer marker. These cells are **not** compressed payloads. The three size-shaped header fields are redundant scalings of one logical value `L`:

```
field@+10 == 2*L
field@+14 == L // 2
field@+18 == L
field@+22 == name_len       ; nibble-swapped section name follows at +26
```

Each file has one cache-cell stride `S`; every `L` is an integer multiple (`L = N*S`, `N in 5..14`).

A valid cache cell satisfies `two_L == 2L`, `half_L == L//2`, `0 < name_len < 500`, and has a printable nibble-swapped name.

The outer-header end or the exact end of a preceding validated block anchors
a cache-cell run. Each following cell starts at the preceding cell's end.
For an independently anchored `cell_start`, the complete ranges are:

```
marker_offset = cell_start + N
name_end      = marker_offset + 26 + name_len
cell_end      = cell_start + S
prefix        = bytes[cell_start .. marker_offset]
trailing      = bytes[name_end .. cell_end]
```

The marker displacement equals `L/S`; the complete header and name fit within
the cell. Cell ranges do not overlap each other or validated block ranges.
The prefix and trailing ranges are opaque retained bytes. A retained cell
preserves both ranges byte for byte. Bytes between the last complete cell and
the following block are outside that cell.

A physically attached run ends exactly four bytes before a validated local
field marker; the four bytes are that member's substituted local signature.
Each cell in that run carries the successor local member's complete raw
modification time/date u32. The decoded cell name does not select that word.
A cell without that physical-successor relation retains its raw word
without a current-member association.

### 1.3 Tail section directory

The tail directory consists of contiguous ZIP central-directory file headers
with substituted four-byte signature tokens and nibble-swapped member names.
Its field order follows [PKWARE ZIP APPNOTE §4.3.12 and §§4.4.12–4.4.16](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT).
All multibyte fields are little-endian. `zip_central_header` fixed size is 46 bytes.
Offsets start at the substituted central signature.

| Offset | Type | Field |
| ---: | --- | --- |
| +0 | bytes[4] | signature |
| +4 | u16 | version_made_by |
| +6 | u16 | version_needed |
| +8 | u16 | flags |
| +10 | u16 | method |
| +12 | u16 | mod_time |
| +14 | u16 | mod_date |
| +16 | u32 | crc32 |
| +20 | u32 | comp_sz |
| +24 | u32 | uncomp_sz |
| +28 | u16 | name_len |
| +30 | u16 | extra_len |
| +32 | u16 | comment_len |
| +34 | u16 | disk_start |
| +36 | u16 | internal_attrs |
| +38 | u32 | external_attrs |
| +42 | u32 | local_offset |


The encoded name follows the fixed header, then `extra_len` extra bytes, then
`comment_len` comment bytes. The next central header begins at
`central_start + 46 + name_len + extra_len + comment_len`. A marker-like
pattern elsewhere in the file does not establish a directory entry.

`zip_central_descriptor` fixed size is 14 bytes. It is the final fixed portion
of a central header, beginning at central signature +32:

| Descriptor offset | Type | Field |
| ---: | --- | --- |
| +0 | u16 | comment_len |
| +2 | u16 | disk_start |
| +4 | u16 | internal_attrs |
| +6 | u32 | external_attrs |
| +10 | u32 | local_offset |


`comment_len` is the file-comment byte count. `disk_start` identifies the disk
on which the local member begins. In the ZIP APPNOTE, `internal_attrs` bit 0 is
the producer's apparently-text hint. In SolidWorks files the bit does not
identify XML or a SolidWorks payload family, and the rule that sets it is open
(CM-16). `external_attrs` uses the host
system interpretation selected by `version_made_by`. `version_made_by`,
`comment_len`, `disk_start` and `external_attrs` are zero.

`local_offset` is relative to archive coordinate zero at absolute file offset
8. Thus the local signature is at `local_offset + 8` and its field marker is
at `local_offset + 12`. The referenced local header carries the same member
name, raw time/date, CRC, and compressed/uncompressed sizes. An empty member
has its own local header with CRC zero, compressed size two, uncompressed size
zero, and raw-DEFLATE payload `03 00`.

The empty-member scan projection has a 40-byte marker-relative fixed prefix.
It preserves these existing packed field names:

```text
tail.marker at +0       bytes[6] ; version needed, flags, method
tail.type_id at +6      u32 LE ; packed modification time/date
tail.zero_at_10 at +10  u32 LE ; CRC zero
tail.size at +14        u32 LE ; compressed size
tail.zero_at_18 at +18  u32 LE ; uncompressed size zero
tail.name_len at +22    u32 LE ; name length plus zero extra length
tail.descriptor at +26  bytes[14]
```

This projection describes the empty-member, zero-extra-length subset of the
central header. It does not describe ordinary nonempty central entries. The
six bytes after an encoded name in a contiguous zero-extra, zero-comment
chain are the next central signature token and its u16 version-made-by field.
They are not an entry-local trailer. The final entry has no implied next-header
trailer. Existing container projections may retain those lookahead bytes
without assigning them to the preceding entry.

### 1.4 Tail padding grids and end-of-directory root

The real central directory contains one record per validated local member,
including each empty member. An EOCD root carries the real record count and
the archive-relative central-directory offset. Its body follows
[PKWARE ZIP APPNOTE §4.3.16](https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT).
The substituted signature is opaque retained bytes.

Let `S` be the first real central signature, `M=S+6` its field marker, and `R`
the real central-record count. A root with body start `h` has disk fields zero,
both counts equal to `R`, zero comment length, and both locator equations:

```text
central_offset + 8 = S
central_size = root_signature_start - S = (h+2)-M
```

The declared size spans from the first real central signature to the root
signature, including intervening padding. The count selects real central
records; central-like padding headers do not increase it. Root selection uses
both locators and the count, rather than a zero-valued field or position alone.

`named_padding_header` fixed size is 40 bytes. All multibyte fields are little-endian.

| Offset | Type | Field |
| ---: | --- | --- |
| +0 | bytes[6] | marker |
| +6 | u32 | time_date |
| +10 | u32 | two_l |
| +14 | u32 | half_l |
| +18 | u32 | l |
| +22 | u16 | name_len |
| +24 | u16 | extra_len |
| +26 | bytes[14] | descriptor |


`footer_padding_body` fixed size is 18 bytes. All multibyte fields are little-endian.

| Offset | Type | Field |
| ---: | --- | --- |
| +0 | u32 | disk_fields |
| +4 | u16 | entries_disk |
| +6 | u16 | entries_total |
| +8 | u32 | named_stride |
| +12 | u32 | five_l |
| +16 | u16 | comment_len |


`zip_eocd_header` fixed size is 22 bytes. All multibyte fields are little-endian.

| Offset | Type | Field |
| ---: | --- | --- |
| +0 | bytes[4] | signature |
| +4 | u16 | disk_number |
| +6 | u16 | central_disk |
| +8 | u16 | entries_disk |
| +10 | u16 | entries_total |
| +12 | u32 | central_size |
| +16 | u32 | central_offset |
| +20 | u16 | comment_len |


The named padding grid, when present, starts two bytes after the final real
central name. Its stride is `B`; each cell starts at `x` and its marker is at
`x+N`. Its scalars obey `L=N*B`, `two_l=2L`, and `half_l=L//2`. The name uses
the central-like prefix above and has zero extra length. The fixed prefix and
name fit wholly inside `[x,x+B)`. Adjacent cells begin exactly one stride
apart. Prefix and residual bytes remain opaque. These records are padding,
not local members or additional central-directory entries.

If `T` is the end of the final named cell, the anonymous footer starts at
`T-2`. The two bytes lie in the named cell's opaque residual. Ordinary footer
cells have stride `Q`, body displacement `N`, zero disk fields and comment
length, both apparent counts equal to `R`, `named_stride=B`, and
`five_l=5*N*Q`. The complete body fits within its physical cell.

The real root is a 22-byte cell whose body begins four bytes after its
substituted signature. Walk the footer by `Q` for each ordinary cell and 22
for the root; the resulting ranges tile the footer through EOF. A root can
occur between ordinary cells. In the root-only form, the final real name ends
at the root signature and the 22-byte root ends at EOF; no named or ordinary
footer stride is inferred.

A valid grid has independently anchored cell starts, complete cell bounds,
consistent scaling equations, and exact EOF closure. Opaque prefix, residual, and signature bytes are retained exactly;
zero or `ff` bytes are valid opaque values. Their values do not select
directory membership.

### 1.5 Parts

Each part below has its own framing, and its end follows from that framing.
The part kind names the part in its give-up loss. The loss is
`record.unreadable` when the bytes break a rule of the format, and
`record.undecoded` when the bytes obey the format and the decoder has no
reading for them. A part that a resource limit stops is `record.undecoded`.

| Part kind | Unit | Framing |
| --- | --- | --- |
| `compound-stream` | One compound-document stream | Its directory entry: stream size and the sector chain from its first sector (§1) |
| `native-block` | One native block | The block frame: header, preamble of `pre_sz` bytes, DEFLATE member of `comp_sz` bytes (§1.1) |
| `parasolid-streams` | The Parasolid streams of one block or compound stream | Direct `PS 00 00` streams, wrapped streams, and chained sections in the section payload (§1, §3.1.1) |
| `parasolid-site` | The partition and deltas streams of one site | The streams of one block or one compound stream (§3.2) |
| `feature-input-parasolid-stream` | One Parasolid stream in a `ResolvedFeatures` section | Its stream header and its extent in the section (§3.1, §3.3) |
| `imported-body-stream` | One Parasolid stream in a `Config-N-FeatureBodies` section | Its stream header and its extent in the section (§3.3) |
| `history-member` | One Keywords history member that the decoder reads no record from | The block or compound stream that holds the member (§1) |
| `component-tree` | One component tree section that gives no occurrence | The section's stream (§11.1) |
| `wrapped-member` | One ZLB wrapper or chained section whose frames do not read: a zlib member whose inflated size is not its declared size or whose declared size passes the frame ceiling, or a frame that runs past its section | The wrapper: its magic, its declared sizes, and its member; for a chained section, the section from its chain length to its end (§3.1.1) |
| `property-carrier` | One default-property or configuration-property carrier whose content is malformed | The block or compound stream that holds the carrier (§1) |

A compound stream's bytes are the sectors its chain reaches through the
sectors its size requires. Two streams whose chains reach one sector are
both given up, and so is a stream whose chain reaches a sector of the
compound structure; every other stream is read. A given-up stream keeps the
bytes of the sectors its chain reached before it stopped. A native block
that a ZIP central entry names and whose DEFLATE member, size or CRC fails is
given up; the directory and its other members are read.

A `history-member` part is `record.unreadable` when the member holds no XML
payload, when its bytes are not text, and when its XML is not well formed. It
is `record.undecoded` when the XML parser stops at one of its bounds, and when
the root element is not `Keywords`.

A Parasolid site whose streams frame entity records that build no face,
surface, point or body is given up as an undecoded `parasolid-site` part. A site
that states a body whose faces are all lost keeps that body. A component tree
gives no occurrence when its XML does not parse, when it repeats a model or
file id, when it
names no active configuration or more than one, when its active model has no
valid identity or no definition, and when the document holds two different
trees. Each tree section is then given up as a `component-tree` part. The
loss is `record.unreadable` when the tree text has no UTF-16 byte-order mark
and is not UTF-8, when its XML is not well formed, when it repeats a model or file id, and when its
active model has no valid identity or no definition. A valid identity is a
decimal `id` (§11.1). The loss is `record.undecoded` when the
document holds two different trees, when the root element is not
`swSolidWorks`, when the tree names no active configuration or more than one,
and when the tree passes a bound of the XML reader: more than 256 attributes
on one element, more than 256 namespace prefixes, or more nodes than the
reader holds. The give-up is the one loss of the tree. The loss
`assembly.structure-not-transferred` records an assembly document that holds
no component tree section. The
section that the decoder reads is also kept whole, so the part keeps only
the length and digest of its bytes.

A property carrier that stores its properties in a form
that the decoder does not read is kept with the loss
`metadata.default-carrier-unsupported` or
`metadata.configuration-property-carrier-unsupported`.

A record that the decoder parses and then drops is given up without a part.
Its `record.undecoded` loss names the record by its id, and gives its stream
and offset where the decoder holds them. Such records are a B-rep face that
names no loop and does not cover a whole closed surface, a B-rep loop whose
ring or vertex does not decode, a B-rep edge that the topology walk
withholds, a component instance that has a valid identity and no proper
rigid placement or no model, a PMI
dimension map that does not parse, a feature-input sketch whose face
projects no edge to a sketch entity, and a sketch entity whose edge projects
to no entity and no profile. The loss text tells why the decoder dropped the
record. A component instance that names a model the component tree does not
define, a model that contains the instance, or a model with no valid
identity is given up with the loss `record.unreadable`. A record of an alternate configuration is named by its id with the
`@<site>` suffix of that configuration.

A record that the decoder drops only because it needs a given-up record is
not given up by itself. The loss of the given-up record lists it as dropped.
A withheld face drops its surface, its loops, and the coedges, surface-parameter
curves, edges, curves, vertices, and points that only its loops use. A loop
that uses a withheld edge drops with the edge. A given-up loop drops its
coedges, and the edges that only those coedges use. A face that names a loop
is kept: where a loop of the face is given up, drops, or is not found, the
face states the loops that decode in the partial form (CADIR §5.6). A shell
that holds such a face is not split into components on its edges.

---

## 2. Block payload families

Payload kind is determined from **decompressed bytes**, not from `type_id`.

| Signature at/near payload start                 | Family                      |
| ----------------------------------------------- | --------------------------- |
| `89 50 4e 47`                                   | PNG preview                 |
| BITMAPINFOHEADER size 40 + valid bit depth      | BMP thumbnail               |
| OLE2 compound-file header                       | OLE2                        |
| `PS 00 00`                                      | plain Parasolid stream      |
| Parasolid chained-section magic at offset 4     | wrapped Parasolid           |
| nested compressed member → `PS 00 00`           | nested Parasolid            |
| `uoTempBodyTessData_c` / `uoTempFaceTessData_c` | tessellation / DisplayLists |
| `ff ff 01 00`                                   | SW Objects                  |
| `<?xml` / UTF-16LE BOM+XML / byte0 `86`+XML / byte0 `85`+`<?xml` | XML       |
| `unqlite`                                       | UnQLite database            |

An XML payload stores its text as UTF-8, as UTF-16LE after the BOM `ff fe`, or as UTF-8 after one lead byte `85` or `86`. The `swXmlContents/KeyWords` section and a compound-file `KeyWords__ZLB` stream hold the Keywords feature history, a `Keywords` root element. Its first child element can be an `Application` element whose `Keyword` children each hold a `Name` attribute and a text value (CM-18).

The object-name records in the active configuration’s Contents/Config-N-ResolvedFeatures give construction order for the features they identify. Duplicate rosters must agree. In a non-empty roster, an established lights-and-cameras folder, ambient light, directional light, or exploded-view metadata role fixes the Keywords sibling slot of metadata with no object-name candidate. Source object identity selects a unique name record; a unique display name supplies the match when no source match exists. Sibling features follow increasing name-record offsets. Ordinals place each parent and its nested features in one contiguous run. Features with neither a unique, exclusively claimed name record nor a fixed metadata slot keep their Keywords sibling slots and charge history.construction-order-assumed when the history has at least two features. An absent or conflicting active roster retains Keywords order with the same loss. The feature tree retains its parent links; sibling nodes follow construction ordinals and absorbed nodes precede their owner.

For a version 11 native operation, a source dimension uses `sldprt:<dimension name>` for its parameter binding, and a feature attribute uses `sldprt:<attribute name>` for its stored text, in Rule N(a) native options.

A stored Keywords member begins with the XML declaration `<?xml version="1.0" encoding="UTF-8"?>` and CRLF before the `Keywords` root, after lead byte `86`, after lead byte `85`, or with no lead byte (CM-17).

PNG preview dimensions and encoding fields are in `IHDR`. BMP thumbnail width, height, planes, bit depth, compression, and image size are in the 40-byte BITMAPINFOHEADER after the leading file-size word. The `swSolidWorks` XML root carries version, creation time, and path; its `swModel` child carries model and configuration names.

`Contents/Config-0-Partition` and `Contents/Config-0-Deltas` carry body B-rep records. `Contents/Config-0-ResolvedFeatures` carries feature-input objects and nested Parasolid streams. A nested stream whose Parasolid description begins `: TRANSMIT FILE` has a kernel transmit header. This header and its numeric `SCH_<n>_…` schema do not identify a sketch or a support snapshot, and a sketch that a planar face of a stream under this header gives has no source name. A nested kernel transmit with a solid BODY (`body_type` `1`) established by the typed ownership graph is a solid-body snapshot. Its planar faces are not sketch profiles. A profile can instead carry a sheet BODY (`body_type` `3`) under the same kernel header and schema. A nested stream described by the sketch's name with schema `SCH_SW_33103_11000` is the sketch's profile. Legacy compound documents with no `ResolvedFeatures` stream store the same feature-input arena directly in the numeric `Contents/Config-N` stream. When explicit `ResolvedFeatures` streams exist, plain `Config-N` streams do not supply modeling-operation classes, parameters, configuration state, or history feature classes. A numeric `Config-N` stream containing `sgSketch` and at least one sketch-entity class is a supplemental config-object lane. Its complete persistent component paths remain operation operands when they bind uniquely to an already classified history feature. When `moFeatureDimHandle_c` is present, only sketch markers before its first declaration belong to user sketch objects; later markers belong to display state. Without that declaration, the sketch-marker interval extends to the end of the lane. Runs separated by at least 4096 bytes are distinct sketch objects. The runs bind in stream order to otherwise unrepresented non-origin sketch history objects in ascending source-identifier order, and only when the run and owner counts are equal. Constraint-bearing markers in a bound run belong to the same sketch object as the run's geometry markers. `Config-0-GhostPartition`, `Contents/Definition`, and `Config-0-LWDATA` are separate payload families.

A supplemental hex-profile sketch object has one coordinate marker for each object index 9 through 14 in ascending stream order, coordinate markers 4 and 5 for the horizontal construction axis, coordinate markers 7 and 8 for the vertical construction axis, an origin coordinate marker with object index 3 or a null object index and zero coordinates, a circle-center coordinate marker 15, a construction-circle radial marker 16, and an ordinary-circle radial marker 17. It has exactly nine non-coordinate line-or-circle markers in stream order: horizontal axis, vertical axis, construction circle, and six cyclic profile edges. The six indexed vertices form the outer profile; markers 15 and 17 define the ordinary circle; the origin and marker 16 define the construction circle.

A supplemental collinear dimension sketch object has exactly four non-coordinate line-or-circle markers. The first stores `1e 00` at marker +56, a finite negative f64 horizontal coordinate at marker +58, and zero f64 at marker +66. The unique null-index coordinate marker is the origin. Coordinate markers 18, 19, and 21 are collinear with the origin, have nonnegative horizontal coordinates, and form a strictly ordered four-point chain after coincident loci are collapsed. The first line joins the inline negative point to the origin; the remaining lines join consecutive chain points. Every distinct coordinate locus and the inline negative locus is a neutral sketch point.

`ResolvedFeatures` sketch entities begin with `ff ff 1f 00 03`. A little-endian u32 at marker +17 is interpreted with the record layout. Coordinate-bearing values `0`, `1`, `2`, and `3` denote point, curve, arc, and constrained point, except in a record of a framed `sgSketch` object ("A marker whose record is a point record or a curve record"). In a current-layout curve record of an `sgSketch` curve list (§2.3) with selector `4` or `12`, curve type `0` selects a line. Curve type `1` followed by u16 `0`, or curve type `0xffff` followed by u16 `0xffff`, selects an arc or circle when four i32 `-2` words follow the centre index. These records take their entity kind from the curve type irrespective of +17. Other list curves also take their geometry from their record; whether their +17 states a relation is open item DI-77. Marker +48 stores a finite little-endian f64 state value. The trailing little-endian u32 is the feature-local object identifier; `ff ff ff ff` is null. A coordinate-bearing marker has the 12-byte prefix `ff ff ff ff ff ff ff ff 00 00 80 bf` at marker +5. One layout stores `1e 00` at marker +64 and two finite little-endian f64 coordinate fields at marker +66 and +74, in metres. Current and compact legacy profile-point candidates may instead store `1e 00` at marker +56 and the coordinate pair at marker +58 and +66. A compact legacy profile-point candidate ends at the next sketch marker at marker +134, +138, +146, +150, +154, +161, or +162. Legacy solved-geometry-locus markers use the same offsets for all geometry types. The four bytes `04 00 02 00` at marker +23 identify an extended profile vertex, or a coordinate marker used as a vertex when an indexed profile curve owned by the same feature references its object index. A coordinate-bearing geometry-locus marker selected by a resolved object-index, coordinate-roster, or local-link curve endpoint is likewise a profile vertex, irrespective of its native value, unless the marker itself resolves as a two-ended curve. Vertex status propagates transitively through the typed endpoint graph. Other unselected coordinate markers with these loci are display handles and do not participate in solved sketch geometry. Marker +84 stores a little-endian u16 local-link count of one or two. Marker +86 begins that many adjacent 12-byte cells. Every cell uses one homogeneous curve-selector tag, followed by a little-endian u16 feature-local object identifier, `ff ff ff ff`, and four zero bytes. Two zero bytes and `fe ff ff ff` terminate the vector. Coordinate records are 142, 152, 154, 158, or 162 bytes. Their object identifier is layout-selected at marker +138, +148, +150, +144, or +158 respectively, and they may be followed by a four-byte separator before the next marker. The 92-byte reference-bearing variant stores two little-endian u16 feature-local object identifiers at marker +64 and +66, a little-endian u16 selector at marker +68, zero at marker +70, little-endian f64 `-1.0` at marker +72, and its object identifier at marker +88. Each referenced identifier is resolved independently against typed sketch markers owned by the same feature object as the referencing marker.

A marker whose record is a point record or a curve record of a framed `sgSketch` object (§2.3 "Sketch objects") takes its geometry from that record, ahead of the other rules of this section, when the record's selector has bit 0 clear and every point record the record indexes is a marker of the same feature object and writes planar coordinates. A marker that the other rules of this section leave without geometry takes its record's geometry and construction mark also where a point record the record indexes is a marker of another feature object or of none. A point record is a point for every value of its u32 at marker +17. A curve record is the line, arc or full circle that its point-record positions give (§2.3), and an arc runs about its centre point record in its sense. A curve record whose selector has bit 3 set (`8`, `12`) is construction geometry. The construction state of a full circle with role u16 `1` at +27 is open item DI-77. The endpoints of a line or arc read this way are the point records at its positions, so the curves of a framed sketch join at its point records. Every curve record of a framed `sgSketch` object that a feature object holds is read this way, also where no marker layout of this section admits a marker on the record (for example a record with `ff ff ff ff 00 00 ff ff` at +5) and where those layouts skip the marker on the record. A curve record of state `0` is a curve outside the sketch's profile and joins no profile loop (open item EV-32). The profiles of a sketch whose curves are read this way are the closed loops of its curves; where the curves read from records close more loops alone than together with the curves that the other rules read, the profiles are the loops of the record curves. An arc record gives no geometry when its point records are not all read, or when its endpoints lie at different distances from its centre. Neither does a record whose selector has bit 0 set (open item EV-27), an ellipse, or a record of a curve type that §2.3 does not state. The rules of this section read the other markers.

The extended prefix has a geometry-locus profile vertex with value u32 `1`, locus `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31, f64 `1` at marker +48, `1e 00` at marker +56, and its finite planar coordinates at marker +58 and +66. The 134-byte form stores state u32 `0` or `1` at marker +74, zero through marker +83, `fe ff ff ff` at marker +84, zero through marker +129, and `ff ff ff ff` at marker +130 before the next marker. The 138-byte identity-bearing form stores state u32 `1` at marker +74, zero through marker +83, `fe ff ff ff` at marker +84, zero through marker +123, the same nonzero, non-null u32 identity at marker +124 and +128, and `00 00 01 00 00 00` at marker +132 before the next marker.

The extended prefix defines a 138-byte geometry-locus point with header `ff ff ff ff ff ff ff ff` at marker +5, native value u32 `2`, locus `05 00 01 00`, role u16 `1`, marker +29 u16 zero, selector `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66. Marker +74 stores u16 state `0` followed by u16 link count `1`; marker +78 through +81 are zero; marker +82 stores i32 `-1`; marker +86 through +123 are zero; marker +124 and +128 store distinct nonzero, non-null u32 identities; and marker +132 stores `00 00 01 00 00 00`. The next sketch marker begins at marker +138.

The current prefix has a 134-byte geometry-locus profile vertex with value u32 `1`, locus `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66. Marker +74 stores `00 00 01 00`, marker +78 is zero u32, marker +82 stores u16 `1`, marker +84 stores i32 `-2`, marker +88 through +129 are zero, and marker +130 stores the following marker's nonzero, non-null u32 object identifier. The following sketch marker begins at marker +134.

The legacy prefix has the same 134-byte geometry-locus point layout, coordinate offsets, state fields, sentinel, zero trailer, following-object identifier, and record boundary. A native value `2` variant stores u32 `1` at marker +74, zero bytes through marker +125, and two distinct nonzero, non-null u32 identities at marker +126 and +130 before the next marker.

An extended-prefix 134-byte value-2 geometry-locus record is a selected construction line when marker +29 is zero u16, marker +74 stores u32 state `1`, marker +78 through marker +83 are zero, marker +84 stores i32 `-2`, marker +88 through marker +125 are zero, and marker +126 and marker +130 store nonzero, non-null u32 identities. Its first endpoint is the finite coordinate at marker +58 and +66. The identity at marker +130 selects the unique coordinate-bearing point, constrained-point, line-or-circle, or arc marker with that object index in the same feature object. That marker's coordinate is the second endpoint. A sequence whose trailing identities select subsequent coordinate-bearing curve markers defines consecutive construction-line segments and can terminate at a point marker.

The extended prefix defines a 96-byte geometry-locus selected construction line with header `ff ff ff ff 04 00 ff ff` at marker +5, native value u32 `0`, locus `05 00 01 00`, role u16 `2`, marker +29 u16 zero, selector `00 00 80 bf 00 00 0c 00` at marker +31, and f64 `1` at marker +48. Its distinct nonzero u16 endpoint object identifiers are at marker +56 and +58; marker +60 through +63 are zero; marker +64 stores f64 `-1`; marker +72 through +79 are zero; marker +80 stores `00 00 04 00`; marker +84 through +87 are zero; and nonzero, non-null u32 identities occupy marker +88 and +92. The next sketch marker begins at marker +96. The endpoint identifiers select unique coordinate-bearing markers by feature-local object index, and the neutral geometry is their construction-line chord.

The compact `ff ff 07 00 01` generation stores its native value u32 at marker +13, bytes +17 through +18 are zero, profile locus `04 00 02 00` at marker +19, and role u16 at marker +23. Its header at marker +5 is either eight `ff` bytes or `ff ff ff ff 04 00 ff ff`. A role-1 vertex has value `1`, `1e 00` at marker +42, and two finite f64 coordinates at marker +44 and +52 in metres. A role-1 indexed line has value `0`, state u16 `1` at marker +25, bytes +27 through +30 are zero, byte `04` at marker +31, zero byte at marker +32, u16 `0` or `24` at marker +33, and seven zero bytes at marker +35 through +41, zero-based endpoint u16 values at marker +42 and +44, u32 `1` at marker +46, and f64 `-1` at marker +50. In the profile variant with u16 `24`, marker +58 stores zero u16, marker +60 stores a feature-local object u16, marker +62 stores zero u16, marker +64 stores a feature-local object u16, and marker +66 stores zero u16. The 68-byte form ends at the next sketch marker; adding one to each endpoint value gives the object index of an endpoint vertex owned by the same feature object. A role-2 68-byte curve uses byte `0c` at marker +31 and the same endpoint fields. When its one-based pair does not resolve two distinct coordinate-bearing points, the raw fields are zero-based ordinals in the feature-owned coordinate-bearing marker roster in marker order. The geometry-locus 90-byte line form has native value `1`, bytes +17 through +18 are zero, locus `05 00 01 00` at marker +19, role u16 `1`, state u16 `1`, bytes +27 through +30 are zero, the same byte `04` body at marker +31, u32 `1` at marker +58, bytes +62 through +63 are not interpreted by this form, four consecutive i32 `-2` cells at marker +64, zero u16 at marker +80, nonzero non-null u32 identities at marker +82 and +86, and the next sketch marker at marker +90. Its endpoint values are zero-based ordinals in the feature-owned sketch-marker roster, ordered by marker offset; each selected entry must be a coordinate-bearing point. The terminal form extends the line record through marker +137, has zero bytes from marker +82 through +135, and is followed by `08 80` at marker +136. An 84-byte compact-legacy roster curve uses native/role/selector combinations `(0, 1, 05)`, `(1, 1, 0c)`, or `(2, 2, 0c)`, with f64 `1` at marker +48, zero u32 at marker +60, f64 `-1` at marker +64, and the next sketch marker at marker +84. Its distinct endpoint u16 values at marker +56 and +58 are zero-based ordinals in the complete feature-local coordinate-bearing marker roster, including coordinate-bearing relation markers, and each selected entry is a point, constrained point, line-or-circle, or arc. Profile curves use trailer state `00 00 00 00` or `00 00 02 00`; selected construction curves use state `00 00 01 00` with zero plus a nonzero non-null identity, or zero state with one repeated nonzero non-null identity.

A packed compact-generation curve stores four zero bytes at marker +25, f64 `1` at marker +40, distinct zero-based coordinate-roster endpoint ordinals at marker +48 and +50, zero u32 at marker +52, f64 `-1` at marker +56, zero u16 at marker +64, local state u16 at marker +66, zero u32 at marker +68, a nonzero non-null identity at marker +72, and the next sketch marker at marker +76. A value-0 role-1 curve uses selector byte `05` at marker +29 and local state `0`, `1`, or `2`; it is a profile line. A value-1 role-2 curve uses selector byte `0c` and local state `2`; it is the selected construction line. When both profile-line ordinals lie beyond the explicit coordinate roster, the sole such unresolved line in a feature closes the unique connected open chain of solved role-1 curves; the chain's two degree-one points are its endpoints.

A compact line profile is a closed loop with at least three segments. Each segment has finite length greater than `1e-8` mm. A loop with fewer segments, or with a segment of no finite length, retains its line entities, has no profile, and charges `sketch.profile-rejected`. A closed loop whose segments cross keeps its profile, in the order the record joins the segments, and charges `sketch.profile-crossing-kept` (DI-112 in [sldprt-open-items.md](sldprt-open-items.md)). The paired-address rectangle fallback and the packed-address form use the same segment check.

A compact-generation full circle has value u32 `1`, profile locus `04 00 02 00`, role u16 `1`, state u16 `1` at marker +25, byte `04` followed by ten zero bytes at marker +31, the same zero-based radial-point ordinal at marker +42 and +44, u32 `1` at marker +46, f64 `-1` at marker +50, u32 `1` at marker +58, zero u16 at marker +62, four i32 `-2` cells at marker +64, and zero u16 at marker +80. The continuation form stores a nonzero, non-null identity at marker +82, the following marker's nonzero, non-null object identifier at marker +86, and the next sketch marker at marker +90. The terminal form stores 30 zero bytes at marker +82, u16 `4` at marker +112, and an `sgCircleDim` class declaration at marker +114. Feature-owned sketch markers form a zero-based roster ordered by marker offset. The first coordinate-bearing point is the center and the repeated ordinal selects a coordinate-bearing radial point. Their finite nonzero distance is the radius.

A current- or extended-prefix 154-byte linked profile-point record stores value u32 `0` or `2` at marker +17, profile locus `04 00 02 00` at marker +23, role u16 `1` at marker +27, `1e 00` at marker +56, and the finite planar coordinate pair at marker +58 and +66. Marker +74 is zero, marker +76 stores link count u16 `2`, and two typed 12-byte curve-incidence cells occupy marker +78 through +101. Each cell stores a recognized curve-selector tag, a u16 curve identifier, `ff ff ff ff`, and four zero bytes. The identifiers are distinct. The bytes `00 00 fe ff ff ff` terminate the links at marker +102, marker +108 through +145 are zero, and marker +146 stores a non-null u32 record identity. The following marker's object identifier occupies marker +150, and its sketch prefix begins at marker +154. The extended prefix also has a 158-byte form with zeros from marker +108 through +143, non-null u32 identities at marker +144 and +148, zero u16 at marker +152, the following marker's object identifier at marker +154, and its sketch prefix at marker +158. The legacy prefix uses this 158-byte tail for a value u32 `1` geometry-locus point with locus `05 00 01 00` and link count u16 `2`. For a current-prefix kind-1 indexed curve, its feature-local object index selects incidence cells by curve identifier. A selector tag supplies the curve's endpoints when exactly two linked profile-point records carry that tag and curve identifier and no second selector tag supplies another pair.

Two 154-byte coordinate-only linked-point forms use the same header, coordinate pair, incidence cells, terminator, 42-byte zero trailer, and following marker position. The extended-prefix form has profile locus `04 00 02 00`, state u16 `1`, and link count u16 `3`. The legacy-prefix form has geometry locus `05 00 01 00`, zero state u16, and link count u16 `2`. Their native code is `0` or `2`. Each incidence selector is nonzero and non-null, and the two `(selector, identifier)` pairs are distinct. These incidence cells identify the point record but do not define curve endpoints.

A legacy-prefix 154-byte geometry-locus linked profile-point record has native value `1`, role u16 `1`, zero state u16 at marker +29, coordinate tag `1e 00` at marker +56, finite coordinates at marker +58 and +66, zero u16 at marker +74, link count u16 `2` at marker +76, and two typed 12-byte incidence cells at marker +78 and +90. The cells share the record's curve-selector type and store a u16 feature-local identifier, `ff ff ff ff`, and four zero bytes. The link terminator begins at marker +102, marker +108 through +149 are zero, the record-local identifier is at marker +150, and the next sketch marker begins at marker +154. Zero is a valid incidence identifier.

A legacy-prefix geometry-locus alternate-tag point family has eight `ff` bytes at marker +5, f32 `-1` at marker +13, zero bytes at marker +21 and +22, geometry locus `05 00 01 00` at marker +23, native value `0`, `1`, or `2`, role u16 `1`, state u16 `1` at marker +29, `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31, zero bytes from marker +39 through +47, f64 `1` at marker +48, and coordinate tag `12 00`, `13 00`, or `16 00` at marker +56. Its finite planar coordinates are at marker +58 and +66. The 134-byte forms store either a nonzero, non-null u16 count at marker +74 followed by zero bytes through marker +83, or zero at marker +74, u16 `1` at marker +76, zero bytes through marker +81, and u16 `1` at marker +82. Both forms store i32 `-2` at marker +84, zero bytes from marker +88 through +129, a u32 value other than `ffff` at marker +130, and the next sketch marker at marker +134. The 138-byte form stores zero at marker +74, u16 `1` at marker +76, zero bytes through marker +81, u16 `1` at marker +82, i32 `-2` at marker +84, zero bytes from marker +88 through +123, nonzero non-null u32 identities at marker +124 and +130, zero bytes at marker +128 and +129, the marker +130 identity again at marker +134, and the next sketch marker at marker +138. The 154-byte form stores zero at marker +74, link count u16 `2` at marker +76, and two typed 12-byte incidence cells at marker +78 and +90. Each cell stores a recognized line-or-circle/arc selector, a u16 identifier other than `ffff`, `ff ff ff ff`, and four zero bytes; the `(selector, identifier)` pairs are distinct. The terminator `00 00 fe ff ff ff` begins at marker +102, marker +108 through +149 are zero, marker +150 stores a u32 value other than `ffff`, and the next sketch marker begins at marker +154. Every form emits a point.

A legacy-prefix 84-byte geometry-locus indexed curve has eight `ff` bytes at marker +5, f32 `-1` at marker +13, native value u32 `2` at marker +17, zero bytes at marker +21 and +22, geometry locus `05 00 01 00` at marker +23, role u16 `1`, state u16 `2` at marker +29, selector `00 00 80 bf 00 00 04 00` at marker +31, zero bytes through marker +47, and f64 `1` at marker +48. Its distinct endpoint u16 values at marker +56 and +58 are zero-based ordinals in the complete feature-local coordinate-bearing marker roster. Marker +60 stores u32 `1`, marker +64 stores f64 `-1`, marker +72 stores zero u32, and distinct nonzero, non-null u32 identities occupy marker +76 and +80. The next sketch marker begins at marker +84. The record is a bounded-arc candidate; when no unique center or following tangent detail defines an arc, its endpoint chord is a line.

The standard extended and legacy 146-byte linked profile-point record has kind u32 `0`, `1`, or `2`. It has profile locus `04 00 02 00` or geometry locus `05 00 01 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, a coordinate tag at marker +56, and finite f64 coordinates at marker +58 and +66. The extended prefix uses coordinate tag `1e 00`; the legacy prefix uses `1a 00` or `1e 00`. Marker +74 is zero and marker +76 is u16 `2` or `3`. Two eight-byte incidence cells at marker +78 and +86 each store a nonzero selector tag, a u16 curve identifier, and u32 `-1`. The `(selector, identifier)` pairs are distinct; an identifier may be zero or may occur under two different selectors. The link terminator `00 00 fe ff ff ff` begins at marker +94. The 146-byte trailer contains zero bytes through marker +133, state u16 `0` or `1` at marker +134, six zero bytes, and one non-null u32 identity at marker +142; 38 zero bytes followed by distinct nonzero, non-null u32 identities at marker +138 and +142; or 36 zero bytes, a nonzero, non-null u32 identity at marker +136, zero u16 at marker +140, and a distinct nonzero, non-null u32 identity at marker +142. A terminal form requires zero state at marker +74, link count u16 `2`, zero bytes from marker +100 through +141, and null u32 identity at marker +142. The next sketch marker begins at marker +146. A 150-byte continuation form requires zero state u16 at marker +74 and link count u16 `2` at marker +76. It has 36 zero bytes at marker +100, a nonzero, non-null u32 identity at marker +136, zero u16 at marker +140, u32 state `1` at marker +142, and the following marker's nonzero, non-null object index at marker +146; the next sketch marker begins at marker +150. Both link-state values and every complete identity trailer define a point.

A scaled extended-prefix 146-byte linked profile-point record has native value u32 `0`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, selector `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite f64 coordinates at marker +58 and +66. Marker +74 is zero. Marker +76 stores a link count equal to twice the u16 trailer state at marker +134; the trailer state is at least `2`. Two distinct eight-byte incidence cells at marker +78 and +86 store nonzero selector tags, u16 curve identifiers, and u32 `-1`. The link terminator `00 00 fe ff ff ff` begins at marker +94. Bytes +100 through +133 and +136 through +141 are zero, marker +142 stores a non-null u32 identity, and the next sketch marker begins at marker +146. This form emits a point.

An extended-prefix four-link-state profile point has native value u32 `0`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, selector `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite f64 coordinates at marker +58 and +66. Marker +74 is zero, marker +76 stores link count `4`, and two distinct eight-byte incidence cells at marker +78 and +86 store nonzero selector tags, u16 identifiers, and u32 `-1`. The link terminator `00 00 fe ff ff ff` begins at marker +94. Bytes +100 through +133 are zero and marker +134 stores trailer state `2`. The variable trailer contains a sketch-marker prefix at marker +146, +150, +162, or +174; the +150 form may begin a nested child body. This form emits a point.

The legacy prefix has a 140-byte single-incidence profile-point record with native code and link-state u16 pairs `(0, 2)`, `(1, 2)`, or `(2, 1)`. It stores eight `ff` bytes at marker +5, f32 `-1` at marker +13, native code u32 at marker +17, zero bytes at marker +21 through +22, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite f64 coordinates at marker +58 and +66. Marker +74 is zero. One 12-byte incidence cell at marker +78 stores a nonzero selector, a nonzero u16 curve identifier, u32 `-1`, and four zero bytes. The terminator `fe ff ff ff 00 00` begins at marker +90. The terminal trailer stores zero bytes from marker +96 through +135 and a nonzero u32 identity at marker +136; the identity may be null. The paired trailer stores zero bytes from marker +96 through +127, a nonzero, non-null u32 identity at marker +128, four zero bytes at marker +132, and a distinct nonzero, non-null u32 identity at marker +136. The next sketch marker begins at marker +140.

A shared-f32 140-byte profile-point variant has native code `1`, link-state u16 `1`, `2`, or `3`, and the same fixed fields through the link terminator. Its incidence selector is nonzero and non-null; its u16 curve identifier may be zero but is not `ffff`. A terminal trailer has zero bytes from marker +96 through +135 and a nonzero, non-null u32 identity at marker +136. A shifted paired trailer has zero bytes from marker +96 through +131, a nonzero, non-null u32 identity at marker +132, and a distinct nonzero, non-null u32 identity at marker +136. A paired trailer can also use the marker +128 identity and zero bytes at marker +132 through +135. The next sketch marker begins at marker +140. These complete identity trailers define a point.

A legacy-prefix 144-byte shared-f32 single-incidence profile point has native code `1`, link-state u16 `1`, `2`, or `3`, and the same fixed fields through its incidence cell. Its incidence selector is nonzero and non-null; its u16 curve identifier may be zero but is not `ffff`. Four zero bytes occupy marker +90 through +93. The terminator `fe ff ff ff 00 00` begins at marker +94. The trailer stores zero bytes from marker +100 through +139 and a nonzero, non-null u32 identity at marker +140. The next sketch marker begins at marker +144. This complete identity trailer defines a point.

The extended prefix has a terminal 180-byte profile-point record with kind u32 `2`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite f64 coordinates at marker +58 and +66. Marker +74 stores u32 `1`, marker +78 through +83 are zero, marker +84 stores i32 `-2`, and marker +88 through +173 are zero. Marker +174 stores a nonzero, non-null u16 identity, marker +176 stores a nonzero, non-null u16 selector, and marker +178 is zero.

The compact generation's selected-axis line has value `0`, role u16 `2`, `0c` followed by seven zero bytes at marker +31, endpoint u16 values at marker +42 and +44, f64 `-1` at marker +50, zero u32 at marker +58, and the next sketch marker at marker +80. Its header bytes at marker +5 are `ff ff ff ff 04 00 ff ff`. Adding one to each endpoint value gives the object index of a coordinate-bearing endpoint marker owned by the profile object.

The compact `moCompRefPlane_c` reference record is 67 bytes. It stores a nonzero, non-null u32 identity at record +0, six zero bytes at record +4, the referenced plane's u16 feature-object identifier at record +10, 27 zero bytes at record +12, f64 `1` at record +39, and the 16-byte trailer `00 00 00 04 00 00 00 f9 ff ff ff 00 00 00 00 65` at record +47. The referenced identifier resolves against feature-object name identifiers in the same feature-input lane.

A current- or extended-prefix coordinate marker with value u32 `1` at marker +17, profile locus `04 00 02 00` at marker +23, role u16 `1` at marker +27, and `1e 00` at marker +56 is a profile vertex. Its coordinates are the f64 pair at marker +58 and +66 even when the record contains an inline line-handle declaration.

A current-prefix marker with value u32 `2` at marker +17, geometry locus `05 00 01 00` at marker +23, and role u16 `1` at marker +27 is a profile line. Its neutral geometry is the chord between its two linked or indexed point markers. This locus rule applies to coordinate-bearing and indexed record layouts. A current-prefix value-2 marker with profile locus `04 00 02 00` is instead a bounded arc.

An extended-prefix 134-byte value-2 profile-locus record carries `1e 00` at marker +56 and a finite planar center pair at marker +58 and +66. Marker +74 and marker +76 select either direct form `(1, 0)` or counted form `(0, 1..3)`. Marker +78 through +81 are zero. Marker +82 is zero in direct form and zero or one in counted form. Marker +84 stores i32 `-2`, marker +88 through +129 are zero, marker +130 stores the object index, and the next sketch marker begins at marker +134. When the next two coordinate-bearing markers owned by the same feature object are distinct and their midpoint equals the stored center, the record is the line chord between those markers. A non-midpoint center remains a native curve handle.

An extended-prefix kind `0` bounded curve in the 104-byte compact indexed layout carries a circular arc. The profile-locus form carries selector `00 00 04 00` at marker +35. The geometry-locus form carries selector `00 00 05 00` at marker +35. Both forms store zero-based coordinate-roster endpoint indices at marker +56 and +58; one less than the smaller endpoint index selects the center. The selector identifies the complete coordinate-roster entry at that zero-based position. If that entry is not equidistant from the two distinct endpoints, the selector identifies the unique coordinate-bearing marker whose object index has the same value. If that indexed center is absent, exactly one coordinate-bearing geometry marker in the feature object must be equidistant from both endpoints. When more than one record-specific roster or index-base interpretation is structurally admissible, every successful interpretation must identify the same ordered endpoint pair and center. A conflicting interpretation leaves the curve unresolved. The angle order represents the minor arc between the endpoints. An absent or ambiguous center leaves the curve unresolved.

An extended-prefix kind `0` profile-locus terminal 102-byte bounded-arc record has the same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc. Marker +94 through marker +101 are zero bytes, and no sketch marker follows at marker +102. It uses the same coordinate-roster, object-index, and unique-equidistant-center resolution rules as the 104-byte form. A distinct endpoint pair with no admissible center remains unresolved.

A second extended-prefix kind `0` geometry-locus 104-byte bounded-arc form carries selector bytes `00 00 80 bf 00 00 04 00` at marker +31, role and state u16 values `1` at marker +27 and +29, f64 `1` at marker +48, u32 `1` at marker +60, f64 `-1` at marker +64, signed selector `1` or `-1` at marker +72, and a u16 center index at marker +76. Its endpoint indices at marker +56 and +58 are zero-based positions in the complete coordinate-bearing geometry roster. The marker +76 value selects the center directly from that roster. The selected center must be equidistant from two distinct endpoints. If the direct roster entry does not resolve, the same feature-local object-index and unique-equidistant-center fallbacks apply. When more than one record-specific roster or index-base interpretation is structurally admissible, every successful interpretation must identify the same ordered endpoint pair and center. A conflicting interpretation leaves the arc unresolved. The two u32 trailer identities are at marker +96 and +100, and the next sketch marker begins at marker +104. Equal endpoint indices use the full-circle rule below; distinct endpoint indices define the minor arc.

The same geometry-locus arc header has a 116-byte relation-tail form. It stores zero bytes at marker +94 through +101, u32 `4` at marker +102, zero bytes at marker +106 through +111, a nonzero, non-null u32 object index at marker +112, and the next sketch marker begins at marker +116. Its endpoint and center indices use the same complete coordinate-bearing geometry roster as the 104-byte form.

An equal-index geometry-locus circle uses a terminal dimension tail when marker +94 through +127 are zero, marker +128 stores u16 `4`, marker +130 stores a nonzero, non-null u32 reference, marker +134 stores zero u16, marker +136 stores a nonzero, non-null u32 value, marker +140 through +147 stores `ff fe ff 02 44 00 31 00`, marker +148 stores f64 `2`, and marker +156 through +159 are `ff`. Marker +56 and marker +58 contain the same nonzero one-based index in the complete coordinate-bearing geometry roster. That index selects the radial point, and the preceding roster entry is the center. Marker +76 stores u16 auxiliary index.

An extended-prefix value-1 compact indexed profile-locus or geometry-locus bounded curve that ends at marker +84, marker +96, or marker +104 carries the straight chord between its two distinct endpoints when no complete role-2 tangent record follows it. A profile-locus chord can carry selector `00 00 45 00` at marker +35 instead of selector `00 00 04 00`. The value-0 marker +104 form is the circular-arc layout defined above.

A current-prefix compact indexed profile-locus bounded curve that ends at marker +84, marker +96, or marker +104 carries the straight chord between its two distinct endpoints when no complete role-2 tangent record follows it. Equal endpoint indices do not carry a chord.

An extended-prefix kind `0` geometry-locus record in the 104-byte compact indexed layout carries a full circle when marker +56 and marker +58 contain the same nonzero one-based point-roster index. Its selector bytes at marker +31 are `00 00 80 bf 00 00 04 00`; its role and state u16 values are `1`; marker +60 stores u32 `1`; marker +64 stores f64 `-1`; marker +72 stores signed selector `1` or `-1`; marker +78 contains four i32 `-2` cells; and marker +94 is zero u16. The indexed point is the radial witness, and the immediately preceding point in the feature-local point roster is the center. Their positive distance is the radius.

A current-prefix kind `2` profile-locus record in the same 104-byte compact indexed layout carries a full circle when marker +56 and marker +58 contain the same nonzero one-based coordinate-roster index. The indexed coordinate is the center, and the immediately following coordinate is the radial witness. Their positive distance is the radius.

A legacy-prefix 96-byte profile-locus record with native value `1`, state u16 `1`, and distinct nonzero, non-null identities at marker +88 and +92 first resolves marker +56 and +58 after adding one to each value as point object identifiers. If that pair does not resolve two coordinate-bearing point markers, the raw values are one-based positions in the complete feature-local sketch-marker roster in marker order. Both addressed entries must carry coordinates, and their chord is the profile line.

A compact-legacy kind `2` bounded curve with locus `05 00 01 00` and the compact indexed endpoint layout is a semicircle when exactly one feature-local point marker lies at the endpoint midpoint. That point is the circle center and the endpoint chord is the diameter.

When a compact indexed curve record admits more than one record-specific
roster or index-base interpretation, each interpretation resolves its stored
pair through the owning feature's object-indexed, coordinate-bearing marker
roster. If exactly one interpretation resolves two distinct markers, that pair
is selected. If multiple interpretations resolve complete pairs, their endpoint
coordinates must match as an unordered pair; coincident alternatives use the
stable marker identity order. Different coordinate pairs leave the indexed
interpretation unresolved, and no raw index-base reading is selected.

The current, compact legacy, and extended marker prefixes have a solved curve or arc with role u16 `1` at marker +27 that uses a compact indexed record. Its locus is `05 00 01 00` or the profile locus `04 00 02 00`. It stores `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and two little-endian u16 endpoint indices at marker +56 and +58. Values `0` and `1` at marker +17 denote curves; value `2` denotes a bounded curve. For current-prefix records and compact-legacy records with locus `05 00 01 00`, adding one to each endpoint index first produces the object index of a coordinate-bearing point marker owned by the same feature object. A current-prefix profile-locus record with distinct nonzero, non-null identities in its 84-byte, 96-byte, or 104-byte ending uses one-based positions in the complete feature-local sketch-marker roster in marker order; both addressed entries must carry coordinates. A value-1 or value-2 84-byte record whose addressed complete-roster entries do not both carry coordinates instead uses zero-based ordinals in the feature-owned coordinate-bearing point roster in marker order. When another current-prefix 84-byte, 96-byte, or 104-byte record does not resolve two distinct point object indices, raw fields that directly select two distinct point object indices are zero-based object identifiers; otherwise the raw fields are zero-based ordinals in the feature-owned coordinate-bearing point roster in marker order. A compact legacy profile-locus record uses either zero-based ordinals in all coordinate-bearing geometry markers owned by the feature object, ordered by marker offset, or direct nonzero object indices when both fields uniquely select coordinate-bearing point markers. An extended-prefix 84-byte, 104-byte, or terminal 102-byte profile-locus record first adds one to each endpoint index and resolves the resulting point object indices. If that pair does not resolve, each raw field is a direct point object identifier; identifier zero selects the unique coordinate-bearing point without an explicit object identifier. If that pair also does not resolve, both fields are direct ordinals in the complete feature-local sketch-marker roster in marker order; both addressed entries must be coordinate-bearing point markers. In an extended-prefix 96-byte record, adding one to each endpoint index produces the object index of a coordinate-bearing point marker owned by the same feature object. A current-prefix value-2 profile-locus 84-byte record is a bounded arc when exactly one coordinate-bearing marker owned by the feature object is equidistant from its two distinct endpoints; the selected marker is the center. A complete following role-2 detail record supplies the bounded curve's unit tangent and distinguishes a circular arc from a straight line. Without that detail record, a current-prefix or extended-prefix wide indexed profile-locus bounded curve and a compact legacy profile-locus bounded curve are the straight endpoint chord, unless its record is a curve record of a framed `sgSketch` object ("A marker whose record is a point record or a curve record"). Neighbouring curve incidence does not supply a tangent carrier in place of the detail record or a tangent relation. One layout is 84 bytes and ends immediately before the next sketch marker; its little-endian u32 at marker +80 is the object index, not an endpoint identifier. The 96-byte layout stores little-endian u32 selector `1` at marker +60, f64 `-1` at marker +64, zero u32 fields at marker +72 and +76, a zero u16 and state u16 at marker +80, zero u32 at marker +84, and two u32 identifiers at marker +88 and +92. The 104-byte layout stores the same selector and f64, signed selector `1` or `-1` at marker +72, a u16 state at marker +76, four consecutive little-endian i32 `-2` cells at marker +78, zero u16 at marker +94, and two u32 identifiers at marker +96 and +100. The 102-byte terminal layout has the same signed selector, state, and four i32 cells, followed by eight zero bytes at marker +94 and no following sketch marker.

In a compact-legacy profile-locus 104-byte record or terminal 102-byte record, equal coordinate-roster ordinals at marker +56 and +58 identify one radial witness of a complete circle rather than two curve endpoints. Ordinary circles have kind `1` or `2`, role u16 `1` at marker +27, state u16 `1` at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, and selector u32 `1` at marker +60. Their 104-byte form has the compact indexed trailer and a next sketch marker at marker +104; their terminal form has eight zero bytes at marker +94 and ends at marker +102. A construction circle has kind `7`, bytes `ff ff ff ff 04 00 ff ff` at marker +5, role u16 `2`, state u16 `0` at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, selector u32 `0` at marker +60, signed selector `1` at marker +72, state u16 `8` at marker +76, four i32 `-2` cells at marker +78, zero u16 at marker +94, and the next sketch marker at marker +104. Both forms store f64 `1` at marker +48 and f64 `-1` at marker +64. The ordinal addresses the complete feature-local coordinate-bearing marker roster in marker order, including relation markers with coordinates. The circle center is the unique coordinate position whose distance from the radial witness equals one positive diameter parameter owned by the profile, divided by two. Coordinate markers at the same position are one center candidate. Zero or multiple center-radius pairs leave the record unresolved.

An extended-prefix kind-`1` profile circle uses the same equal-index 104-byte or terminal 102-byte compact trailer. Its locus is `04 00 02 00`; its role, state, selector, sentinel cells, and record endings are the ordinary-circle form above. The first feature-local point marker is the center. The repeated nonzero u16 at marker +56 identifies the radial point by direct object identifier and by one-based position in the feature-local point roster. Exactly one distinct positive-radius locus selected by those interpretations supplies the circle radius; conflicting loci leave the circle unresolved.

An extended-prefix kind-`2` terminal repeated-circle roster has locus `04 00 02 00`, role u16 `1`, state u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, equal nonzero u16 values at marker +56 and +58, selector u32 `1` at marker +60, f64 `-1` at marker +64, signed selector `-1` at marker +72, four i32 `-2` cells at marker +78, and ten zero bytes at marker +94. No sketch marker follows at marker +104. The repeated u16 is the one-based position of the terminal marker in the complete feature-local coordinate-bearing marker roster. Consecutive roster markers form a repeated circle when the first marker's object index is one greater than the second marker's object index and their distance equals half one positive diameter parameter owned by the profile. At least two disjoint pairs must satisfy the same diameter, and the addressed terminal marker must be the radial marker of the final pair. Each pair supplies one circle center and radial witness.

A compact-legacy kind-`1` profile circle has eight zero bytes at marker +56 and repeats one nonzero radial index at marker +64 and +66. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 stores signed selector `1`, marker +84 is zero u16, four i32 `-2` cells begin at marker +86, and marker +102 is zero u16. The identity-bearing form stores the same nonzero, non-null u32 identity at marker +104 and +108 and begins the next sketch marker at marker +112. The terminal form stores 24 zero bytes at marker +104. The first feature-local coordinate-bearing marker is the center. The radial index addresses both the zero-based coordinate-bearing marker roster and its one-based positions; exactly one distinct selected locus may have positive distance from the center. That distance is the radius.

The current, compact legacy, and extended marker prefixes have a solved curve or arc with locus `05 00 01 00` and role u16 `1` that uses a 92-byte record. All three prefixes also use this record with profile locus `04 00 02 00`. It stores `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, endpoint u16 values at marker +64 and +66, `01 00 00 00` at marker +68, and f64 `-1` at marker +72. The compact legacy link-bearing forms store `00 00 80 bf 00 00 44 00` or `00 00 80 bf 00 00 84 00` at marker +31 and have the same endpoint semantics. Values `0` and `1` at marker +17 denote curves; value `2` is not construction geometry. A current-prefix profile-locus record with a nonzero, non-null identity at marker +88 uses one-based ordinals in all coordinate-bearing geometry markers owned by the feature object, ordered by marker offset, unless marker +84 stores u32 `1`; that trailer selects the direct point-object-identifier form. In a framed `sgSketch` object (§2.3), both trailer forms index point records by position ("A marker whose record is a point record or a curve record"). Other current-prefix and extended-prefix profile-locus records use zero-based ordinals in the same roster. A value-2 record is a bounded arc when the endpoints and a unique equidistant center marker define a circle, or when a complete following role-2 detail record supplies a nonparallel start tangent. A detail tangent parallel to the endpoint chord defines a line. Without either arc construction, the profile-locus record is a line between its endpoints. An extended-prefix value-2 geometry-locus record uses the same arc constructions and is otherwise the straight line between its endpoints. For locus `05 00 01 00`, adding one to each endpoint value produces the object index of a coordinate-bearing point marker owned by the same feature object. For a compact legacy record with profile locus `04 00 02 00`, each value is instead a zero-based ordinal in all coordinate-bearing geometry markers owned by the feature object, ordered by marker offset. A current- or extended-prefix value-1 profile-locus record uses direct point object identifiers when the indexed interpretation does not resolve both endpoints. Direct identifier zero selects the unique coordinate-bearing point without an object identifier in the feature object. The endpoint trailer belongs to the curve record and is not a relation-link vector. The next sketch marker begins at marker +92.

A 142-byte geometry-locus coordinate record uses any shared marker prefix and kind u32 `1` or `2`. It has locus `05 00 01 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes at marker +56, coordinate tag `1e 00` at marker +64, and two finite f64 coordinates at marker +66 and +74. The trailer stores i32 `-2` at marker +92. It then stores either 42 zero bytes at marker +96 and one u32 identity cell at marker +138, or 38 zero bytes at marker +96 and nonzero, non-null u32 identity cells at marker +134 and +138. The next sketch marker begins at marker +142. The record is a point regardless of its kind value.

An extended-prefix 92-byte construction line has value u32 `2`, profile locus `04 00 02 00`, role u16 `2`, zero state at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store distinct zero-based ordinals in the complete feature-local sketch-marker roster in marker order. Both addressed markers carry coordinates and define the line endpoints. Marker +68 through marker +71 are zero and marker +72 stores f64 `-1`. State `00 00 00 00` at marker +80 pairs with a nonzero, non-null u32 identity at marker +84; state `00 00 01 00` pairs with zero at marker +84. Marker +88 stores a nonzero, non-null u32 identity in both forms, and the next sketch marker begins at marker +92.

An extended-prefix 92-byte profile-roster construction line has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, zero state at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store distinct zero-based ordinals in the complete feature-local coordinate-bearing marker roster in marker order. The addressed coordinates define the construction-line endpoints. Marker +68 through marker +71 are zero, marker +72 stores f64 `-1`, marker +80 is zero u32, and marker +84 and marker +88 store the same nonzero, non-null identity. The next sketch marker begins at marker +92.

An extended-prefix 84-byte value-2 profile-locus construction line has role u16 `1`, zero state at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, zero u32 at marker +60, f64 `-1` at marker +64, and one of `00 00 00 00`, `00 00 01 00`, or `00 00 02 00` at marker +72. Its two endpoint u16 values at marker +56 and marker +58 are zero-based point-object indices; adding one selects the two distinct coordinate-bearing point markers owned by the same feature object. Marker +76 and marker +80 store distinct nonzero, non-null u32 identities. The next sketch marker begins at marker +84. This record is selected construction geometry.

An extended-prefix 84-byte profile-locus construction line has value u32 `2`, role u16 `2`, zero state at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, distinct endpoint u16 values at marker +56 and +58, zero u32 at marker +60, and f64 `-1` at marker +64. In the following-marker form, marker +72 stores `00 00 02 00`, marker +76 is zero, marker +80 stores the following marker's nonzero, non-null object index, and marker +84 begins the following marker; the endpoint values are zero-based ordinals in the feature-local coordinate-bearing marker roster. In the terminal form, marker +72 through +84 are zero and no sketch marker begins at marker +84; the endpoint values are one-based positions in the complete feature-local sketch-marker roster. Both addressed markers carry coordinates, and their chord is selected construction geometry.

A compact-legacy 112-byte referenced profile arc has value u32 `0`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store distinct zero-based ordinals in the complete feature-local coordinate-bearing marker roster. The coordinate immediately preceding the lower endpoint ordinal is the arc center. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 stores i32 `1`, marker +84 is zero u16, marker +86 contains four i32 `-2` cells, marker +102 is zero u16, and marker +104 and marker +108 store the same nonzero, non-null identity. The next sketch marker begins at marker +112.

A current-prefix 104-byte indexed profile line has value u32 `2`, geometry locus `05 00 01 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store distinct zero-based ordinals in the complete feature-local coordinate-bearing marker roster. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 through marker +87 are zero, marker +88 stores `00 00 01 00`, marker +92 and marker +96 are zero u32, and marker +100 stores u32 `1`. The next sketch marker begins at marker +104.

A current-prefix 104-byte compact profile line has value u32 `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. Marker +56 and marker +58 store distinct endpoint indices, marker +60 stores u32 `1`, marker +64 stores f64 `-1`, marker +72 stores u32 `1`, marker +76 is zero u16, marker +78 contains four i32 `-2` cells, and marker +94 is zero u16. Marker +96 and marker +100 store the same nonzero, non-null identity. The next sketch marker begins at marker +104.

A current-prefix referenced profile curve has value u32 `1` or `2` and distinct endpoint values. Its 84-byte form stores zero u32 at marker +72 and distinct nonzero, non-null identities at marker +76 and marker +80. Its 96-byte form stores ten zero bytes at marker +72, a nonzero state u16 at marker +82, zero u32 at marker +84, and distinct nonzero, non-null identities at marker +88 and marker +92. Its 104-byte form stores signed selector `1` or `-1` at marker +72, a nonzero local state at marker +76, four i32 `-2` cells at marker +78, zero u16 at marker +94, and distinct nonzero, non-null identities at marker +96 and marker +100. Each form ends at the next sketch marker. The endpoint values are one-based positions in the complete feature-local sketch-marker roster in marker order. Both addressed markers carry coordinates and define the curve endpoints. A value-1 or value-2 84-byte form whose one-based complete-roster positions do not both carry coordinates uses the zero-based coordinate-bearing point roster instead. Value `1` carries the line chord. Value `2` carries a bounded arc when a unique equidistant center marker exists and otherwise carries the line chord.

A current- or extended-prefix zero-tail 92-byte profile curve has native value `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes at marker +56, distinct endpoint u16 values at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, and twelve zero bytes at marker +80. The 92-byte curve body ends before any following relation payload. Its endpoint values are zero-based positions in the feature-owned coordinate-bearing geometry roster. Both addressed markers must carry coordinates and be distinct; `ffff` is not an endpoint ordinal. Value `1` carries the line chord. Value `2` uses the bounded-arc rules above and otherwise carries the line chord. A missing or out-of-range roster entry leaves the curve native.

A current-prefix 92-byte direct profile line has value u32 `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store distinct nonzero point-object identifiers, marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 is zero u32, marker +84 stores u32 `1`, and marker +88 stores a nonzero, non-null identity. The next sketch marker begins at marker +92. In a framed `sgSketch` object (§2.3), its endpoint values are point-record positions ("A marker whose record is a point record or a curve record").

An extended-prefix terminal profile line has value u32 `0`, geometry locus `05 00 01 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. Marker +56 and marker +58 store the compact indexed endpoints, marker +60 stores u32 `1`, and marker +64 stores f64 `-1`. Marker +72 through marker +141 are zero, marker +142 stores `08 80`, marker +144 through marker +153 are zero, and marker +154 begins the control sequence `01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00`.

A compact-legacy long profile line has value u32 `0`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +23 and +25, zero at marker +27 through marker +30, u16 `4` at marker +31, and nine zero bytes at marker +33. Marker +42 and marker +44 store distinct nonzero point-object identifiers, marker +46 stores u32 `1`, marker +50 stores f64 `-1`, marker +58 stores u32 `1`, marker +62 stores u16 `7`, marker +64 contains four i32 `-2` cells, marker +80 through marker +119 are zero, and marker +120 stores u32 `16`.

A current-prefix long full circle has value u32 `2`, geometry locus `05 00 01 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 and marker +66 store the same nonzero coordinate-roster index. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 stores u32 `1`, marker +84 is zero u16, marker +86 contains four i32 `-2` cells, marker +102 through marker +133 are zero, and marker +134 stores u16 `4`. Marker +136 begins `f1 80 00 00 00 00 f3 80 04 80 ff fe ff 02 44 00 31 00`. The first coordinate-bearing point is the center; the indexed coordinate-bearing point is radial.

A compact-legacy 84-byte construction line has value u32 `2`, profile locus `04 00 02 00`, role u16 `2`, zero state at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, and distinct nonzero u16 point-object identifiers at marker +56 and marker +58. Marker +60 is zero u32 and marker +64 stores f64 `-1`. State `00 00 01 00` at marker +72 pairs with zero at marker +76 and a nonzero, non-null u32 identity at marker +80. State `00 00 00 00` pairs with the same nonzero, non-null u32 identity at marker +76 and marker +80. The identified coordinate-bearing points define the construction-line endpoints, and the next sketch marker begins at marker +84.

A compact legacy 92-byte kind `0` profile line also uses either locus with `00 00 80 bf 00 00 05 00` at marker +31. It stores f64 `1` at marker +48, zero u32 at marker +60, zero-based coordinate-roster ordinals at marker +64 and +66, a u16 local-link selector at marker +68, reserved zero u16 at marker +70, and f64 `-1` at marker +72. The 84-byte identity-bearing variant instead stores the endpoint ordinals at marker +56 and +58, zero u32 at marker +60, f64 `-1` at marker +64, zero u32 at marker +72, and two distinct nonzero, non-null u32 identities at marker +76 and +80; the next sketch marker begins at marker +84. The coordinate roster and endpoint semantics are the compact legacy profile roster defined above.

A compact legacy linked coordinate marker has kind `0`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. Marker +56 stores coordinate tag `1a 00`; marker +58 and marker +66 store the finite planar coordinate pair in metres. Marker +74 is zero u16, and marker +76 stores local-link count u16 `2`. The 154-byte variant stores two homogeneous 12-byte cells at marker +78. Each cell stores its selector tag, a distinct nonzero u16 feature-local marker identifier, `ff ff ff ff`, and four zero bytes. Bytes `00 00 fe ff ff ff` terminate the links at marker +102, marker +108 through +149 are zero, marker +150 stores the coordinate marker's object index, and the next sketch marker begins at marker +154. The 146-byte variant omits each cell's four zero bytes, terminates the links at marker +94, stores zero bytes from marker +100 through +137, stores its local identifier at marker +138 and object index at marker +142, and begins the next sketch marker at marker +146. The 162-byte shifted variant stores eight zero bytes at marker +56, coordinate tag `1a 00` at marker +64, and the finite planar coordinate pair at marker +66 and +74. Marker +82 is zero u16, marker +84 stores link count u16 `2`, and two homogeneous 12-byte cells begin at marker +86. The terminator begins at marker +110, marker +116 through +157 are zero, marker +158 stores a nonzero, non-null local identifier, and the next sketch marker begins at marker +162.

A compact-legacy 170-byte profile point may carry an `sgLineHandle` child after its coordinate pair. The marker has value u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66 in metres. Marker +74 stores zero u16 followed by handle-state u16 `2` or `3`, `ff ff 01 00 0c 00`, and the 12 bytes `sgLineHandle`. The `(value, handle-state, declaration-tag)` tuple at marker +17, +76, and +96 is `(0, 2, 1)`, `(0, 3, 3)`, `(1, 2, 0)`, `(1, 2, 3)`, `(1, 3, 0)`, `(1, 3, 3)`, `(2, 2, 0)`, or `(2, 2, 3)`. The value-1 `(1, 2, 0)` tuple also permits geometry locus `05 00 01 00`. The declaration tag is followed by `ff ff ff ff 00 00 00 00`. A reference cell at marker +106 has a variable two-byte selector and little-endian u16 identifier, followed by `ff ff ff ff` and four zero bytes. Marker +118 stores `00 00 fe ff ff ff`. The trailer contains 42 zero bytes at marker +124, or 38 zero bytes followed by identical nonzero, non-null u32 identities at marker +162 and +166. The next sketch marker begins at marker +170. The child makes the owning marker a point in every value form.

The value-1 or value-2 compact-legacy point also has a combined handle declaration with profile locus `04 00 02 00` or geometry locus `05 00 01 00`. After `sgLineHandle`, marker +96 stores a non-null u16 line-handle identifier. The 177-byte form stores `ff ff ff ff ff ff 01 00 0b 00` at marker +98, the 11 bytes `sgArcHandle` at marker +108, a distinct non-null u16 arc-handle identifier at marker +119, `ff ff ff ff` at marker +121, and `00 00 fe ff ff ff` at marker +125. Marker +131 through +172 are zero, marker +173 stores a nonzero, non-null u32 identity, and the next sketch marker begins at marker +177. The 185-byte form stores `ff ff ff ff 00 00 00 00 ff ff 01 00 0b 00` at marker +98, `sgArcHandle` at marker +112, the distinct non-null arc-handle identifier at marker +123, `ff ff ff ff 00 00 00 00` at marker +125, and `00 00 fe ff ff ff` at marker +133. Marker +139 through +180 are zero, marker +181 stores the next object's nonzero, non-null u32 identifier, and its sketch marker begins at marker +185. The coordinate pair remains a point handle.

A compact-legacy 169-byte arc-handle point has value u32 `1` or `2`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66 in metres. Marker +74 stores zero u16 followed by handle state u16 `2`. Marker +78 stores a typed 12-byte reference cell with a nonzero, non-null selector and identifier, `ff ff ff ff`, and four zero bytes. Marker +90 stores `ff ff 01 00 0b 00` and the 11 bytes `sgArcHandle`. Its zero u16 identifier is followed by `ff ff ff ff`, four zero bytes, `00 00 fe ff ff ff`, 42 zero bytes, and a nonzero, non-null u32 identity at marker +165. The next sketch marker begins at marker +169. The coordinate pair is a point handle.

A legacy-prefix geometry-locus alternate-tag line-handle point is a 170-byte record with native value `0`, `1`, or `2`, the alternate-tag point header, handle state u16 `2` or `3` at marker +76, `ff ff 01 00 0c 00` and `sgLineHandle` at marker +78 and +84, and a non-`ffff` u16 handle identifier at marker +96. The reference and terminator fields are `ff ff ff ff 00 00 00 00` at marker +98, `ff ff ff ff` at marker +110, and `00 00 fe ff ff ff` at marker +118. Zero bytes from marker +124 through +165 or a complete identity trailer occupy the remainder, and the next sketch marker begins at marker +170. The corresponding 169-byte arc-handle point has native value `1` or `2`, handle state u16 `2` at marker +76, a selector and u16 identifier at marker +78, `ff ff ff ff 00 00 00 00` at marker +82, `ff ff 01 00 0b 00` and `sgArcHandle` at marker +90 and +96, zero u16 at marker +107, `ff ff ff ff 00 00 00 00` at marker +109, `00 00 fe ff ff ff` at marker +117, 42 zero bytes at marker +123, and a nonzero, non-null u32 identity at marker +165. Its next sketch marker begins at marker +169. The alternate coordinate tags are valid in these handle records, and both records emit points.

A current-prefix 167-byte geometry-locus arc-handle point has eight `ff` bytes at marker +5, shared selector `00 00 80 bf` at marker +13, native value u32 `0` at marker +17, zero bytes at marker +21 through +22, geometry locus `05 00 01 00` at marker +23, role u16 `1` at marker +27, zero bytes at marker +29 through +30, selector `00 00 80 bf 00 00 04 00` at marker +31, zero bytes at marker +39 through +47, f64 `1` at marker +48, zero bytes at marker +56 through +63, coordinate tag `1e 00` at marker +64, and finite planar coordinates at marker +66 and +74 in metres. Marker +82 and marker +84 store `02 00`; marker +86 stores class declaration marker `ff ff 01 00`, marker +90 stores u16 class length `11`, and marker +92 stores `sgArcHandle`. Marker +103 stores a u16 handle identifier, marker +105 stores `ff ff ff ff`, marker +109 through +116 are zero, marker +117 stores `fe ff ff ff`, and marker +121 through +162 are zero. The following marker's object index is at marker +163 and its prefix begins at marker +167. A terminal variant inserts four zero bytes at marker +163, stores the following object index at marker +167, and begins the next marker at marker +171. The marker is a point handle. When a declared `sgEntHandle` circular-dimension operand references this exact marker, the point coordinate is the circle center and the driving radius supplies the circle radius; the relation does not require a radial-circle record.

An extended-prefix line-handle point has native code `0` or `2`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66 in metres. The declaring 170-byte form has native code `2` and stores handle state `00 00 02 00` or `00 00 03 00` at marker +74, followed by `ff ff 01 00 0c 00` and `sgLineHandle`. Its null reference cell begins with u16 zero for state `2`, or u16 `1` or `3` for state `3`, followed by `ff ff ff ff` and four zero bytes. One typed reference cell, `00 00 fe ff ff ff`, and 42 zero bytes complete the record before the next marker. The compact declaring 162-byte form has native code `2` and the same handle states and declaration string. Marker +96 stores u16 `0` or `1` for state `2`, or u16 `3` for state `3`, followed by `ff ff ff ff`. Marker +102 stores a nonzero, non-null selector and marker +104 stores its nonzero, non-null u16 identifier, followed by `ff ff ff ff`, `00 00 fe ff ff ff`, 42 zero bytes, and a nonzero, non-null u32 identity at marker +158. The linked 154-byte form pairs native code `2` with state `00 00 02 00` or native code `0` with state `00 00 03 00`. It stores two typed 12-byte reference cells at marker +78 and marker +90 with one nonzero selector and consecutive u16 identifiers, `00 00 fe ff ff ff` at marker +102, 36 zero bytes at marker +108, two zero bytes at marker +148, and a nonzero u32 identity at marker +150 before the next marker. All forms define points.

The compact 162-byte declaration also has two geometry-locus forms with locus `05 00 01 00` and handle state `00 00 02 00`. The compact-legacy prefix pairs native code `2` with declaration tag u16 `0`. The extended prefix pairs native code `1` with declaration tag u16 `12`. Their coordinate, declaration, typed-reference, identity, and next-marker fields otherwise match the profile-locus compact declaration. Both forms define points.

A legacy-prefix shifted geometry-locus handle point is a coordinate marker that stores eight zero bytes at marker +56 through +63, a coordinate tag at marker +64, and finite planar coordinates at marker +66 and +74. Tags `12 00`, `13 00`, `16 00`, and `1e 00` are coordinate-bearing forms. For the handle-point form, native code `2` requires the `sgLineHandle` child declaration at marker +86, and native code `1` requires the `sgArcHandle` child declaration at marker +98. The coordinate tag `1e 00` is at marker +64 in that form. The 162-byte and 178-byte line forms use sentinels at marker +112 and +128, respectively; the 177-byte arc form uses a sentinel at marker +127. The following sketch marker begins at the record size. The child declaration is required to classify the `1e 00` marker as a line or arc handle point.

An extended-prefix compact linked line-handle point has native code `0`, `1`, or `2`, header bytes `ff ff ff ff ff ff ff ff`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite planar coordinates at marker +58 and +66 in metres. Marker +74 stores `00 00 02 00`. Marker +78 and marker +86 contain typed eight-byte reference cells with one common nonzero selector and consecutive u16 identifiers, followed by `ff ff ff ff`. Marker +94 stores `00 00 fe ff ff ff`, marker +100 through +141 are zero, and marker +142 stores a non-null u32 identity. The next sketch marker begins at marker +146 or follows a four-byte zero separator at marker +150. The record defines a point.

A current- or extended-prefix 146-byte kind-`2` profile curve with state `00 00 03 00` at marker +74 uses the same compact two-cell body as a direct line. It has profile locus `04 00 02 00`, role u16 `1`, f64 `1` at marker +48, coordinate tag `1e 00` at marker +56, and finite auxiliary coordinates at marker +58 and +66. Two typed eight-byte endpoint cells begin at marker +78 and +86. Each cell contains a selector, a distinct u16 feature-local point object index, and `ff ff ff ff`. The terminator `00 00 fe ff ff ff` begins at marker +94, marker +100 through +141 are zero, marker +142 is a nonzero, non-null identity, and the next sketch prefix begins at marker +146. The referenced coordinate-bearing points are the line endpoints.

A current-prefix 146-byte geometry-locus profile point has native code `2`, locus `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes, coordinate tag `1e 00` at marker +64, and finite planar coordinates at marker +66 and +74 in metres. Marker +82 stores u32 `1`, marker +86 through +91 are zero, marker +92 stores `fe ff ff ff 00 00`, marker +98 through +131 are zero, marker +132 stores a nonzero, non-null u32 identity, marker +136 through +141 are zero, marker +142 stores `ff ff ff ff`, and the next marker begins at marker +146.

A compact-legacy 146-byte inline arc has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and eight zero bytes at marker +56. Marker +64 stores `1a 00`. The finite planar center pair is at marker +66 and +74, and the finite start and end pairs are at marker +96/+104 and marker +112/+120, in metres. Marker +86 through +91 are zero, marker +92 stores u16 `1`, marker +128 through +131 and marker +136 through +141 are zero, and the next sketch marker begins at marker +146. The two endpoint pairs have equal nonzero distance from the center. Each pair binds the unique coordinate-bearing point marker in the same feature object with equal coordinates.

A compact-legacy 142-byte profile curve has eight `ff` bytes at marker +5, f32 `-1` at marker +13, native value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, zero bytes at marker +29 through +30, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. Marker +56 through +63 are zero. Marker +64 stores `12 00`, `16 00`, or `1a 00`; the finite auxiliary pair is at marker +66 and +74. Marker +82 stores u32 `11`, marker +86 through +91 are zero, and marker +92 stores an opaque variant u32. The finite start and end pairs are at marker +96/+104 and marker +112/+120. Marker +128 through +137 are zero, marker +138 stores a nonzero, non-null feature-local identity, and the next sketch marker begins at marker +142 or after an uninterpreted four-byte separator at marker +142 through +145. When the auxiliary pair has equal positive distance from both distinct endpoints, it is the arc center and the record emits the minor arc. Otherwise the record emits the straight line between the endpoints. Each endpoint pair binds the unique coordinate-bearing point marker in the same feature object with equal coordinates.

A compact-legacy 138-byte inline corner arc has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and tag `16 00` at marker +56. The finite planar corner pair is at marker +58 and +66. Marker +74 stores u16 `11`, marker +76 through +83 are zero, and marker +84 stores u32 `9`. The finite start and end pairs are at marker +88/+96 and marker +104/+112, in metres. Marker +120 through +123 and marker +132 through +133 are zero, marker +128 stores u32 `2`, marker +134 stores a non-null object index, and the next sketch marker begins at marker +138. The corner combines one coordinate from each endpoint; the opposite rectangle corner is the circle center. Exactly one of the two coordinate pairings must equal the stored corner, and the endpoints must be distinct and equidistant from the opposite corner. Each endpoint pair binds the unique coordinate-bearing point marker in the same feature object with equal coordinates.

A geometry-locus 138-byte inline arc has locus `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, u16 `11` at marker +74, eight zero bytes at marker +76, u32 `1` at marker +84, and finite start and end pairs at marker +88/+96 and marker +104/+112. Marker +120 is zero u32, marker +124 stores a nonzero, non-null identity, marker +132 is zero u16, marker +134 stores the following marker's nonzero, non-null object identifier, and the next sketch marker begins at marker +138. The extended-prefix form has value u32 `2`, tag `12 00` at marker +56, its finite center pair at marker +58 and +66, and `00 00 02 00` at marker +128. The legacy-prefix form has value u32 `1`, tag `1a 00` at marker +56, a finite corner pair at marker +58 and +66, and u32 `1` at marker +128. The legacy corner combines one coordinate from each endpoint; the opposite rectangle corner is the center. The endpoints are distinct and equidistant from the center.

The extended prefix also has a 134-byte geometry-locus inline arc with value u32 `2`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, tag `1a 00` at marker +56, and its finite center pair at marker +58 and +66. Marker +74 stores u16 `11`, marker +76 through +87 are zero, and the finite start and end pairs are at marker +88/+96 and marker +104/+112. Marker +120 through +129 are zero, marker +130 stores the following marker's nonzero, non-null object identifier, and the next sketch marker begins at marker +134. The endpoints are distinct and equidistant from the center.

A packed compact-legacy 126-byte inline arc has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, `04 00 00 00` at marker +29, f64 `1` at marker +40, and tag `12 00` or `16 00` at marker +48. Its finite planar center, start, and end pairs begin at marker +50, +80, and +96, in metres. Marker +66 stores u16 `11`, marker +68 through +75 are zero, marker +76 stores a nonzero, non-null u32 identity, marker +112 through +121 are zero, and marker +122 stores a nonzero, non-null u32 object index. The next sketch marker begins at marker +126. The endpoints are distinct and have equal nonzero distance from the center.

When a revolution has no separate axis reference, one current-prefix compact or 92-byte indexed curve with value `2` at marker +17 carries the selected axis as its endpoint chord. An indexed curve with value `0` or `2` carries the selected chord when it is immediately followed by a complete role-2 curve-detail record. In both forms, every endpoint-owned point marker in the profile object lies on one side of the infinite line through the chord. Unreferenced coordinate handles do not participate in this bound. The curve remains profile geometry; the chord line is the revolution axis. A detailed arc therefore contributes its diameter, not its tangent, as the axis.

The extended-prefix horizontal-axis form is a 92-byte record with value u32 `4` at marker +17, profile locus `04 00 02 00` at marker +23, role u16 `2` and zero u16 at marker +27, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, zero through marker +63, endpoint u16 values at marker +64 and +66, zero u32 at marker +68, f64 `-1` at marker +72, and zero u32 at marker +80. Adding one to each endpoint value gives the object index of an endpoint point marker owned by the profile object. The endpoint chord is the selected revolution axis.

The compact-legacy kind-`1` selected-axis form is a 92-byte record with profile locus `04 00 02 00`, role u16 `2`, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, and zero through marker +63. Marker +64 and +66 store distinct zero-based ordinals in the complete feature-local coordinate-bearing marker roster, marker +68 is zero u32, and marker +72 is f64 `-1`. Marker +80 stores state u16 `0` or `2` followed by zero u16, marker +84 is zero u32, marker +88 is a nonzero, non-null u32 identity, and the next sketch marker begins at marker +92. The placed endpoint chord is construction geometry and the selected revolution axis.

The current-prefix vertical-axis form is an 84-byte record with value u32 `5` at marker +17, profile locus `04 00 02 00` at marker +23, role u16 `2` and zero u16 at marker +27, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, endpoint u16 values at marker +56 and +58, zero u32 at marker +60, f64 `-1` at marker +64, and zero u32 at marker +72. Adding one to each endpoint value gives the object index of an endpoint point marker owned by the profile object. The endpoint chord is the selected revolution axis.

A compact-legacy-prefix 84-byte profile line has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 08 00 58 00` at marker +31, seven zero bytes at marker +41, f64 `1` at marker +48, zero u32 at marker +60, f64 `-1` at marker +64, and the next sketch marker at marker +84. The extended-prefix form has the same fields and uses u16 tag `40 00` or `58 00` at marker +39. The distinct u16 values at marker +56 and +58 are zero-based ordinals in the feature-local coordinate-bearing sketch-marker roster in marker order. Marker +72 stores zero u16 and state u16 `0` or `2`; marker +76 is a non-sentinel trailer and marker +80 is a nonzero, non-sentinel identity. The endpoint chord is profile geometry.

An extended-prefix 84-byte selected construction line has value u32 `2`, profile locus `04 00 02 00`, role u16 `2`, zero state u16 at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, zero u32 at marker +60, f64 `-1` at marker +64, and the next sketch marker at marker +84. In the terminal roster form, marker +72 stores zero u16 and state u16 `2`, marker +76 is zero u32, and marker +80 is u32 `-1`. Adding one to each distinct u16 value at marker +56 and +58 first selects endpoint object indices. If that pair does not resolve, the values are one-based ordinals in the complete feature-local sketch-marker roster in marker order; both addressed markers must carry coordinates. In the direct-trailer form, marker +56 and +58 store u16 `0` and `1`, marker +72 stores zero u16 and state u16 `0` or `1`, and marker +76 and +80 store distinct nonzero u32 endpoint object identifiers. The endpoint chord is selected construction geometry.

The extended-prefix 92-byte selected construction line has the same value, locus, role, zero state, body, and f64 state value. Marker +56 through marker +63 are zero. Two distinct u16 endpoint values are at marker +64 and +66, marker +68 is zero u32, marker +72 stores f64 `-1`, marker +80 stores zero u16 and state u16 `2`, marker +84 is zero u32, and the next sketch marker begins at marker +92. Marker +88 is an identity or the null identity. Adding one to each endpoint value first selects unique coordinate-bearing point object indices owned by the feature object. If that pair does not resolve, each nonzero value is a one-based ordinal in the feature-local coordinate-bearing point roster in marker order. The endpoint chord is selected construction geometry.

The current prefix also has an alternate 84-byte indexed-curve roster with geometry locus `05 00 01 00`. A role-1 curve has state u16 `1` at marker +29, `00 00 80 bf` at marker +31, a nonzero four-byte state at marker +35, f64 `1` at marker +48, zero-based endpoint u16 values at marker +56 and +58, u32 `1` at marker +60, f64 `-1` at marker +64, zero u32 at marker +72, two u32 identities at marker +76 and +80, and the next sketch marker at marker +84. Its marker +5 header is either eight `ff` bytes or `ff ff ff ff 00 00 ff ff`. Adding one to each endpoint value gives endpoint object indices.

The selected-axis member of the alternate roster has role u16 `2`, zero state u16 at marker +29, `00 00 80 bf 00 00 0d 00` at marker +31, zero u32 at marker +60, header `ff ff ff ff 04 00 ff ff` at marker +5, and two nonzero u32 identities at marker +76 and +80. A role-2 member with `00 00 80 bf 00 00 0c 00` and null identities is not selected. The selected member's endpoint chord is the revolution axis.

The compact-legacy selected-axis form uses role u16 `2` and endpoint u16 values at marker +64 and +66. Adding one to each endpoint value gives the object index of a coordinate-bearing endpoint marker owned by the profile object. The selected-axis reference establishes point semantics for those endpoints even when an endpoint marker reuses a curve or arc native code.

A compact-legacy 92-byte profile selected-axis record has value u32 `2`, profile locus `04 00 02 00`, role u16 `2`, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, and zero bytes from marker +56 through +63. Marker +64 and +66 are zero-based ordinals in all coordinate-bearing geometry markers owned by the profile object in marker order. Marker +68 is zero u32 and marker +72 is f64 `-1`. The state trailer stores `00 00 01 00` or `00 00 02 00` at marker +80 and zero u32 at marker +84. The identity trailer instead stores zero u32 at marker +80 and the same nonzero, non-null u32 identity at marker +84 and +88. The next sketch marker begins at marker +92. The endpoint chord is selected construction geometry, and both addressed markers are profile points irrespective of their native value.

Another compact legacy selected-axis form is a 92-byte kind `0` record with locus `05 00 01 00`, role u16 `2`, `00 00 80 bf 00 00 0d 00` at marker +31, f64 `1` at marker +48, two zero-based coordinate-roster ordinals at marker +64 and +66, zero u32 at marker +68, and f64 `-1` at marker +72. The coordinate roster contains every coordinate-bearing geometry marker owned by the profile object in marker order. The next sketch marker begins at marker +92.

A legacy-prefix 92-byte selected-axis record has profile locus `04 00 02 00` at marker +23, role u16 `2` and zero state u16 at marker +27, `00 00 80 bf 00 00 0c 00` at marker +31, f64 `1` at marker +48, zero through marker +63, endpoint u16 values at marker +64 and +66, zero u32 at marker +68, and f64 `-1` at marker +72. Value u32 `5` at marker +17 has zero u32 at marker +80 and two distinct nonzero u32 identities at marker +84 and +88. Value u32 `6` at marker +17 has `00 00 02 00` at marker +80, zero u32 at marker +84, and a nonzero u32 identity at marker +88. The next sketch marker begins at marker +92. Adding one to each endpoint value gives endpoint object indices. The endpoint chord is the selected revolution axis. A role-2 value-3 record with endpoint values at marker +56 and +58 is not selected construction geometry.

A legacy wide indexed curve may end at marker +112 instead of marker +92. This trailer stores selector i32 `-1` or `1` at marker +80, a nonzero u16 local state at marker +84, four consecutive i32 `-2` reference sentinels at marker +86, zero u16 at marker +102, and two distinct non-sentinel u32 identities at marker +104 and +108. Its endpoint u16 values remain at marker +64 and +66; adding one gives endpoint object indices. The current-prefix 112-byte profile-line variant has kind u32 `2`, locus `05 00 01 00`, role u16 `1`, selector u16 `1` at marker +29, state bytes `00 00 44 00` at marker +35, eight zero bytes at marker +56, signed selector i32 `-1` at marker +80, and local state u16 `4` at marker +84. It uses the same four `-2` sentinels, zero u16, two distinct identities, and one-based endpoint object-index interpretation.

A legacy-prefix 112-byte profile-roster curve has native kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes at marker +56, and zero-based coordinate-roster endpoint ordinals at marker +64 and +66. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 stores selector i32 `-1` or `1`, and marker +84 stores zero u16. Four i32 `-2` reference sentinels occupy marker +86 through +101, marker +102 stores zero u16, and distinct non-sentinel u32 identities occupy marker +104 and +108. The next sketch marker begins at marker +112. The endpoint ordinals address every coordinate-bearing point, constrained point, line-or-circle, and arc marker owned by the same feature object in marker order.

A legacy-prefix 104-byte profile-roster curve has native kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes at marker +56, and zero-based coordinate-roster endpoint ordinals at marker +64 and +66. Marker +68 stores u32 `1`, marker +72 stores f64 `-1`, marker +80 through +87 are zero, marker +88 stores the marker local identifier, marker +92 through +95 are zero, marker +96 stores u32 `4`, and marker +100 stores u32 `1`. The next sketch marker begins at marker +104. The endpoint ordinals address the same complete coordinate-bearing geometry roster as the 112-byte form.

A terminal legacy wide indexed curve ends at marker +128. It has profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero-based coordinate-roster ordinals at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, and 48 zero bytes from marker +80 through +127. Its coordinate roster contains every coordinate-bearing geometry marker owned by the profile object in marker order.

An extended-prefix terminal wide indexed curve has kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero through marker +63, zero-based coordinate-roster ordinals at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, and 48 zero bytes from marker +80 through +127. Marker +128 stores the two-byte `0a 00` class-declaration lead-in, and a valid ASCII class declaration begins at marker +130. Its coordinate roster contains every coordinate-bearing geometry marker owned by the profile object in marker order.

An extended-prefix 104-byte wide indexed profile curve has kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero bytes at marker +56 through +63 and +80 through +87, zero-based coordinate-roster endpoint ordinals at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, `00 00 01 00` at marker +88 and +92, zero bytes at marker +96 through +99, and u32 `1` at marker +100. The next sketch marker begins at marker +104.

An extended-prefix terminal 164-byte wide indexed profile curve has kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero bytes at marker +56 through +63, zero-based coordinate-roster endpoint ordinals at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, zero bytes from marker +80 through +133, u16 `3` at marker +134, eight zero bytes at marker +136, the null u32 identity at marker +144, and 16 zero bytes at marker +148. The record ends at marker +164. Its endpoint fields are zero-based ordinals in the feature-owned coordinate-bearing geometry roster.

An extended-prefix value-2 wide indexed curve in either the 104-byte or 164-byte form is the straight chord between its two endpoints when no unique center or tangent defines a bounded arc.

A terminal legacy-prefix wide indexed line ends at marker +136 immediately before the two-byte `05 00` class-declaration lead-in. It has kind u32 `1`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero-based coordinate-roster ordinals at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, selector i32 `1` at marker +80, local state u16 `12` at marker +84, four consecutive i32 `-2` reference sentinels at marker +86, and 34 zero bytes from marker +102 through +135. A valid ASCII class declaration begins at marker +138.

An extended-prefix compact indexed curve may end at marker +96. It has kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, direct point object identifiers at marker +56 and +58, u32 `1` at marker +60, f64 `-1` at marker +64, ten zero bytes at marker +72, a nonzero, non-null u16 state at marker +82, zero u32 at marker +84, a u32 value at marker +88, and u32 `1` at marker +92. The next sketch marker begins at marker +96. Point object identifier zero selects the unique coordinate-bearing point without an object identifier.

An extended-prefix 96-byte selected-axis record has value u32 `2`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 0c 00` at marker +31, and f64 `1` at marker +48. Marker +56 and marker +58 store distinct zero-based object indices, marker +60 is zero u32, marker +64 is f64 `-1`, and marker +72 through +81 are zero. Marker +82 stores a nonzero, non-null u16 state, marker +84 is zero u32, marker +88 stores the same value as a u32 identity, marker +92 is u32 `1`, and the next sketch marker begins at marker +96. Adding one to each endpoint value selects two distinct coordinate-bearing markers owned by the same feature object, irrespective of their native geometry kind. Their chord is the selected construction axis.

A compact-legacy 96-byte profile-roster curve has native kind u32 `1`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, and `00 00 80 bf 00 00 0c 00` at marker +31. Its header at marker +5 is eight `ff` bytes or `ff ff ff ff 04 00 ff ff`, and marker +13 stores f32 `-1`. Marker +48 stores f64 `1`; marker +56 and marker +58 store distinct zero-based ordinals in the complete feature-local roster of coordinate-bearing point, constrained-point, line-or-circle, and arc markers; marker +60 is zero u32; marker +64 is f64 `-1`; and marker +72 through +81 are zero. Marker +82 stores a nonzero, non-null u16 state, marker +84 is zero u16, marker +86 is u16 `1`, marker +88 is zero u32, marker +92 is u32 `1`, and the next sketch marker begins at marker +96. Both addressed markers must carry coordinates and be distinct. The endpoint chord is profile geometry.

An extended- or current-prefix compact indexed curve may end at marker +120 before a typed continuation. It has kind u32 `0`, `1`, or `2`, profile locus `04 00 02 00`, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero-based coordinate-roster ordinals at marker +56 and +58, u32 `1` at marker +60, f64 `-1` at marker +64, and 48 zero bytes from marker +72 through +119. Marker +120 stores a nonzero, non-null u16 continuation discriminator. The continuation is either a valid ASCII class declaration beginning at marker +122 or a relation header containing a nonzero, non-null u16 selector at marker +122, zero u32 at marker +124, distinct nonzero, non-null u16 selectors at marker +128 and +130, and `ff fe ff 02 44 00 31 00` at marker +132.

A current-prefix terminal relation carrier has kind u32 `2`, geometry locus `05 00 01 00`, role and state u16 values `1` at marker +27 and +29, selector `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. It stores eight zero bytes at marker +56, `01 00 01 00` at marker +64, u32 `1` at marker +68, f64 `-1` at marker +72, u32 `1` at marker +80, zero u16 at marker +84, four i32 `-2` cells at marker +86, 32 zero bytes at marker +102, and u16 `3` at marker +134. A valid class declaration begins at marker +136. The terminal carrier has no coordinate-bearing or endpoint geometry; its class declaration owns the relation carrier.

A current-prefix compact indexed curve may end at marker +126 before a reference table. It has kind u32 `0`, `1`, or `2`, locus `04 00 02 00` or `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero-based point object identifiers at marker +56 and +58, u32 `1` at marker +60, f64 `-1` at marker +64, and 54 zero bytes from marker +72 through +125. Marker +126 stores a nonzero, non-null u16 table count, marker +128 through +135 are zero, marker +136 stores u32 `-1`, and marker +140 through +153 are zero. The first 52-byte table row starts at marker +154 with a nonzero, non-null u32 kind, u32 `2`, zero u32, `fe ff 00 00`, a nonzero, non-null u16 selector, zero u16, u32 `-1`, twelve zero bytes, u32 `-1`, and twelve zero bytes. Adding one to each point identifier gives its object identifier.

A terminal legacy state-2 profile curve has kind u32 `0`, profile locus `04 00 02 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 05 00` at marker +31, and f64 `1` at marker +48. The wide 92-byte form has eight zero bytes at marker +56, endpoint u16 identities at marker +64 and +66, zero u32 at marker +68, f64 `-1` at marker +72, `00 00 02 00` at marker +80, and two non-null u32 trailer cells at marker +84 and +88. The compact 84-byte form shifts the endpoint, selector, f64, state, and trailer cells eight bytes earlier. A trailer cell may be zero. The endpoint identities are consecutive. An identity selects the unique point whose local ID equals it or whose object index plus one equals it. The next sketch marker begins at marker +92 or +84.

A legacy unlocated geometry handle has kind u32 `0`, geometry locus `05 00 01 00`, role u16 `1`, zero state u16 at marker +29, `00 00 80 bf 00 00 05 00` at marker +31, and f64 `1` at marker +48. The wide form stores `12 00` at marker +64, 26 zero bytes, `fe ff ff ff` at marker +92, and 42 zero bytes through marker +137; the next sketch marker begins at marker +142 after its four-byte object-index prefix. The compact form shifts these fields and the next marker eight bytes earlier. The handle carries no coordinate, curve, or constraint incidence and defines no neutral sketch geometry.

A compact-legacy kind-1 profile curve in the 112-byte wide layout is a complete circle when its endpoint u16 values at marker +64 and +66 are equal and greater than zero. The common value is a zero-based ordinal in all coordinate-bearing geometry markers owned by the profile object in marker order. It selects a radial witness; the immediately preceding coordinate-roster marker is the center. The distance between those positions is the positive circle radius.

The same complete-circle layout uses extended prefix `ff ff 1f 00 01` with kind u32 `2`. Its referenced 112-byte trailer stores selector i32 `1` at marker +80, a nonzero local state at marker +84, four consecutive i32 `-2` reference sentinels at marker +86, zero u16 at marker +102, two nonzero non-sentinel identities at marker +104 and +108, and the next sketch marker at marker +112. The two trailer identities can be equal. Its terminal form has the same selector and reference sentinels, followed by either 32 zero bytes from marker +102 through +133, the two-byte `04 00` class-declaration lead-in at marker +134, and a valid ASCII class declaration at marker +136, or 26 zero bytes from marker +102 through +127 and a valid ASCII class declaration at marker +128. The terminal local state may be zero. The equal endpoint ordinal is the zero-based radial index in the coordinate-bearing geometry roster for the referenced form and the one-based radial index in all coordinate-bearing markers owned by the profile object for the terminal form. In a terminal form, when that roster interpretation does not provide a preceding center, the equal value is also a direct point object identifier; a unique coordinate-bearing point with that object identifier supplies the radial point. The center coordinate immediately precedes the radial coordinate in every accepted interpretation. Conflicting positive-radius interpretations leave the circle unresolved.

An extended-prefix horizontal relation may carry a boundary-axis candidate in a 112-byte record. It has value u32 `4` at marker +17, profile locus `04 00 02 00` at marker +23, role and state u16 values `1` at marker +27 and +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, zero through marker +63, endpoint u16 values at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, u32 `-1` at marker +80, a nonzero u16 state at marker +84, four consecutive i32 `-2` cells at marker +86, zero u16 at marker +102, and two u32 identities at marker +104 and +108. Adding one to each endpoint value gives endpoint object indices. When exactly one such relation chord has every object-indexed profile-curve endpoint on one side of its infinite line, that chord is the selected revolution axis.

The selected axis line may be omitted from the curve roster while its two endpoint markers remain. In this form, exactly two coordinate-bearing point markers in the profile object are not endpoints of any indexed profile curve. Every object-indexed profile-curve endpoint lies on one side of the infinite line through their chord. The two retained points are the revolution axis endpoints.

The selected axis may instead omit its line while retaining one coordinate-bearing marker at the profile origin. Candidate axis lines pass through that origin marker and an object-indexed profile-curve endpoint. Collinear candidates denote one line. Among candidates having every object-indexed profile-curve endpoint on one side, the unique line incident to the greatest number of distinct object-indexed profile-curve endpoints is the revolution axis.

The selected axis and its endpoint markers may both be omitted when the axis is a principal axis of the profile sketch. The horizontal and vertical lines through the profile origin are candidates. A candidate must have every object-indexed profile-curve endpoint on one side and be incident to at least two distinct object-indexed profile-curve endpoints. The candidate with uniquely greatest endpoint incidence is the revolution axis.

An omitted axis may coexist with other unreferenced coordinate handles. In this form, exactly two non-curve endpoint markers store little-endian u32 `1` at marker +76. Every object-indexed profile-curve endpoint lies on one side of the infinite line through the selected pair.

An omitted axis may share its first point with a profile curve. Its sole non-curve endpoint immediately follows that shared coordinate-bearing point in the feature-local marker roster and stores little-endian u32 `1` at marker +76. Every object-indexed profile-curve endpoint lies on one side of the infinite line through the retained pair.

The extended marker prefix `ff ff 1f 00 01` has a profile-vertex layout with type u32 `1` at marker +17, `04 00 02 00` at marker +23, role u16 `1` at marker +27, `1e 00` at marker +56, and vertex coordinates at marker +58 and +66. Coordinate-bearing geometry values use record boundaries at marker +134, +138, +140, or +144. Its 84-byte curve records use the same marker +23 and +27 values, u32 `1` at marker +60, and zero-based endpoint u16 values at marker +56 and +58. Each endpoint value indexes all coordinate-bearing geometry markers owned by the feature object in marker order. A curve followed at marker +84 by a complete coordinate-bearing marker is a line. A curve followed by the extended marker prefix with a non-coordinate curve-detail body uses that detail to distinguish line and arc geometry.

Four extended-prefix 84-byte value-1 profile-locus records define an axis-aligned rectangle when their zero-based endpoint values form one simple four-vertex cycle in the complete feature-local sketch-marker roster. Two coordinate-bearing point markers at opposite cycle vertices determine the rectangle when their coordinates differ on both axes. Three coordinate-bearing point markers determine the rectangle when their three positions occupy distinct members of a two-by-two Cartesian product; the fourth position is the missing product member. Marker +72 is zero u16, marker +74 is state u16 `0` or `2`, and the following record begins at marker +84. Four current-prefix 84-byte kind-1 or kind-2 records use the same body and ending fields with profile locus `04 00 02 00` or geometry locus `05 00 01 00`. Adding one to each raw endpoint value gives its feature-local vertex object identifier. When the four pairs form one simple four-vertex cycle, two identified coordinate-bearing points at opposite vertices determine the rectangle when their coordinates differ on both axes. Three identified coordinate-bearing points determine the rectangle when their three positions occupy distinct members of a two-by-two Cartesian product; the fourth vertex is the missing product member.

Four compact-prefix value-1 role-1 records with state u16 `1`, selector byte `04` at marker +31, endpoint u16 values at marker +42 and +44, u32 `1` at marker +46, and f64 `-1` at marker +50 carry the same rectangle cycle in the point-object namespace. Adding one to each endpoint value gives a vertex object index. The first three records end at the next sketch marker at marker +68. The fourth record can own the relation payload that follows its 68-byte curve body. Exactly four distinct pairs must form one simple four-vertex cycle, and exactly three uniquely identified coordinate-bearing points must occupy distinct members of a two-by-two Cartesian product. The fourth point is the missing product member.

Three current-prefix 92-byte indexed records define an axis-aligned rectangle with one implicit side when two records have native value `1`, one has native value `2`, and their endpoint pairs form one simple four-vertex path. Each record has geometry locus `04 00 02 00` or `05 00 01 00`, role u16 `1`, state u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, two zero-based complete sketch-marker-roster indices at marker +64 and +66, u32 `1` at marker +68, f64 `-1` at marker +72, and the following sketch marker at marker +92. All four addressed markers must be coordinate-bearing points whose positions form one two-by-two Cartesian product. Each stored edge joins two adjacent product members. The two degree-one vertices define the implicit fourth side.

The same extended 84-byte line layout may use geometry locus `05 00 01 00`. A complete sketch marker at marker +84 distinguishes the line from a non-coordinate curve-detail body.

An extended-prefix compact profile curve with native code `1` or `2` and geometry locus `04 00 02 00` may store two zero-based feature-local point object identifiers as u16 values at marker +56 and marker +58. Object identifier zero selects the unique coordinate-bearing point without an explicit object identifier. The pair is valid only when both identifiers resolve uniquely to distinct point markers. This direct-object form may end at a marker at +84 or +104, or at the 102-byte terminal record boundary. The terminal form may store either the compact `-1` or `1` selector and reference sentinel, or 30 zero bytes after the f64 `-1` at marker +64.

A compact indexed curve record whose two endpoint identifiers resolve to a relation marker and another feature-local marker is a relation display carrier. If one object index also identifies non-relation display markers, the unique relation marker owns that endpoint reference. It is not an independent sketch curve. An independent indexed curve requires two distinct point endpoints in the owning feature-local object namespace.

An extended-prefix 104-byte geometry-locus line with native code `0` stores reference tag `1e 00` at marker +56, its first direct nonzero point object identifier at marker +58, u32 `1` at marker +60, f64 `-1` at marker +64, i32 `1` at marker +72, and its second distinct direct nonzero point object identifier at marker +76. Four i32 `-2` reference sentinels occupy marker +78 through +93, marker +94 is zero u16, and the next sketch marker begins at marker +104.

A legacy-prefix 104-byte geometry-locus profile line has native code `0`, role u16 `1`, state u16 `1`, `00 00 80 bf 00 00 05 00` at marker +31, and f64 `1` at marker +48. Marker +56 and marker +58 store distinct zero-based endpoint u16 values; adding one to each value gives the object index of a coordinate-bearing point owned by the same feature object. Marker +60 stores u32 `1`, marker +64 stores f64 `-1`, and marker +72 stores u32 `1`. Marker +76 is zero u16, four i32 `-2` sentinels occupy marker +78 through +93, and marker +94 is zero u16. Marker +96 repeats the line object's nonzero u32 identifier. Marker +100 stores the next object's distinct nonzero u32 identifier, and its sketch marker begins at marker +104.

The same tagged line may terminate before a reference-table envelope instead of a following sketch marker. Marker +94 through +149 are zero, marker +150 is `08 80`, marker +152 through +161 are zero, and marker +162 is `01 00 01 00`. Four strictly descending positive u32 counts begin at marker +166, followed by twelve u32 `1` values at marker +182 and zero u32 at marker +230. The fixed control bytes at marker +234 are `00 00 ff fe ff 00 ff ff 00 00 80 bf ff ff ff ff 01 00 00 00 ff ff ff ff`; marker +258 through +281 are zero, marker +282 is a non-sentinel u32 identity, and marker +286 through +337 are zero. Marker +338 stores u32 `3`, marker +342 stores u32 `1`, marker +346 through +352 are zero, marker +353 stores a non-sentinel u32 identity, marker +357 stores u16 `5`, and a valid ASCII class declaration begins at marker +359.

A 104-byte compact profile-locus full circle uses the extended prefix with native code `1` or the current prefix with native code `1` or `2`. The current kind `1` form is a `LineOrCircle` marker; the current kind `2` form is an `Arc` marker. Equal nonzero u16 values at marker +56 and marker +58 select the radial point. The first coordinate-bearing point marker owned by the feature object is the center. The radial value is interpreted both as a direct point object index and as a one-based index in the coordinate-bearing point roster; exactly one distinct positive-radius position must result. The record has role u16 `1`, u16 `1` at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, u32 `1` at marker +60, f64 `-1` at marker +64, i32 `1` at marker +72, four `fe ff ff ff` sentinels at marker +78, and zero u16 at marker +94. It ends at a sketch marker at +104 or at the 102-byte terminal boundary.

Native point object indices and positions in a coordinate-bearing point roster are separate address spaces. Use the address interpretation defined for the complete record family. A family that permits both interpretations still requires one unique admitted physical result; a new auxiliary form does not inherit that permission from a similar record. A center/radius match or absence from the selected profile does not establish construction state or bind a diameter relation to that center.

A current-prefix kind `1` profile-locus circle-dimension record has the same fixed header and equal nonzero u16 values at marker +56 and marker +58. Marker +60 stores u32 `1`, marker +64 stores f64 `-1`, marker +72 stores signed selector `1` or `-1`, and marker +78 through marker +93 store four `fe ff ff ff` sentinels. Marker +94 through marker +125 are zero. Marker +126 stores u16 `2` or `4`, followed at marker +128 by the class marker, length `11`, and class name `sgCircleDim`. The repeated index is a one-based ordinal in the feature-local coordinate-bearing point roster. The first point is the center and the indexed point is radial; their finite positive distance is the radius.

An extended-prefix full circle has native code `0`, geometry locus `05 00 01 00`, role u16 `1`, u16 `1` at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. Equal nonzero u16 values at marker +56 and marker +58 select a zero-based point from the feature-local coordinate point roster; roster point zero is the center and the selected point is radial. Marker +60 stores u32 `1`, marker +64 stores f64 `-1`, marker +72 stores i32 `1`, marker +78 through +93 store four `fe ff ff ff` sentinels, and marker +94 is zero u16. The record ends at a sketch marker at +104 or at the 102-byte terminal boundary. The distance from the center point to the radial point is the circle radius.

An extended-prefix kind `1` geometry-locus 104-byte record carries a full circle when marker +56 and marker +58 contain the same nonzero zero-based radial index. It has the same fixed header, selector, state, endpoint selector, signed-radius selector, reference sentinels, and zero terminator as the 104-byte geometry-locus arc. Marker +72 stores signed selector `-1` or `1`, marker +76 stores the zero-based center index, and marker +96 through +103 are trailer identities. The radial and center indices address the complete feature-local coordinate-bearing geometry roster, whose entries are ordered by marker offset and may be points, constrained points, arcs, or line-or-circle markers. Both addressed entries must carry finite coordinates, and their positive distance is the circle radius. The record ends at a sketch marker at +104.

A compact-legacy 162-byte full-circle record has native code `2`, geometry locus `05 00 01 00`, role u16 `1`, zero u16 at marker +29, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, eight zero bytes at marker +56, coordinate tag `1e 00` at marker +64, and the finite center pair at marker +66 and +74. Marker +82 is zero and marker +84 stores link count u16 `2`. Two typed 12-byte reference cells occupy marker +86 through +109; they share one nonzero selector, carry nonzero u16 indices, and end with `ff ff ff ff` and four zero bytes. The terminator `00 00 fe ff ff ff` occupies marker +110, followed by 42 zero bytes and the next point's u32 object identifier at marker +158. The point record beginning at marker +162 has that object identifier and supplies the radial point. The center-to-point distance is the circle radius.

An `sgSlot_c` declaration may immediately precede a current-, legacy-, or extended-prefix slot record with geometry locus `05 00 01 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, and f64 `1` at marker +48. The current prefix stores six 12-byte typed reference cells from marker +72. The legacy prefix stores six packed 8-byte cells from marker +64. The extended prefix stores either cell form from marker +64. A 12-byte cell stores a nonzero u16 selector, a u16 index, `ff ff ff ff`, and four zero bytes. A packed cell omits the four zero bytes. Packed records are 126 bytes and may repeat consecutively after one declaration. The first, third, and fourth cells have one selector; the second has a distinct selector. Their indices order the four feature-local non-coordinate curve markers around the slot boundary. The fifth and sixth cells have a third selector and index the feature-local coordinate-bearing point roster. Packed indices are selector-scoped and need not form a zero-based permutation. In the 12-byte four-curve form, the boundary indices are one permutation of `0..3`, the center indices select two distinct points, and the ordered boundary contains two lines and two arcs. When one arc is native, the other three curves form one unambiguous partial cycle, and exactly one selected center is not the solved arc's center, the missing arc joins the two open cycle endpoints about that remaining center. The completed boundary is one closed profile.
The slot record is an aggregate boundary descriptor. It does not define an additional sketch curve.

An `sgCircleDim` operand whose explicit marker is an `sgSlot_c` record and whose reference class is `sgEntHandle` uses one `sgSlotHandle` class between that `sgEntHandle` declaration and the slot marker. The class must contain exactly two current 12-byte cells with selector bytes `e7 88`, `ff ff ff ff` at cell +4, and four zero bytes at cell +8. The first cell index equals both the operand entity index and the slot marker local identifier. The second cell index equals the local identifier of exactly one of the two coordinate-bearing points selected by the slot record's fifth and sixth cells. The selected point is the dimension center. A missing class, multiple classes, malformed cells, mismatched slot identity, or an unselected center leaves the relation native. The dimension carries a full construction circle centered at that point; the slot aggregate remains boundary metadata and does not add a sketch curve.

A sketch block is a run of point records followed by the curve records that use them, in stream order, within one feature object; a point record after a curve record, or a point record of another feature object, begins the next block. An indexed curve record has any of the three marker prefixes, locus `04 00 02 00` or `05 00 01 00` at marker +23, role u16 `1` or `2` at marker +27, a u16 at marker +29 that is `1` when the curve is a member of a profile contour and `0` otherwise, `00 00 80 bf 00 00` at marker +31, a flag byte at marker +37, f64 `1` at marker +48, zero bytes at marker +56 through +63, u16 start and end positions at marker +64 and +66, a u32 at marker +68 equal to the u16 at marker +29, and f64 `-1` at marker +72. The u32 at marker +17 of such a record is not an entity kind. Role `2`, or bit 3 of the flag byte, marks construction geometry. The start and end positions are zero-based positions in the block's point roster: every point record of the block in stream order, where a point record is a marker that carries coordinates or an external-reference point. An external-reference point has a serialized object in the slot at marker +35 where a local point stores a null u16; it holds a roster position. A point record with f64 `1` at marker +48 that stores `5e 00`, `1a 00`, or `16 00` at marker +64, where a local point stores `1e 00`, also holds a roster position; the two f64 values after such a tag are not the point's sketch coordinates, and a curve record that names the position is not read by roster position. The `5e 00` records occur as two consecutive records with equal f64 values that precede the first `1e 00` point record of their feature object's block. After the block's first curve record, a marker with a non-null object slot is an external-reference curve and holds no roster position. An indexed arc record additionally stores a sweep sense i32 at marker +80, `1` for counter-clockwise from start to end and `-1` for clockwise, a u16 centre position in the same roster at marker +84, and four consecutive i32 `-2` cells at marker +86. A record without those cells is a line when the u16 at marker +80 is zero. A record without those cells whose i32 at marker +80 is `1` or `-1` is an ellipse arc: that value is its sweep sense, and five u16 positions at marker +84 name the ellipse's centre and the four ends of its two axes in turn, on which its start and end lie. A record without those cells whose u32 at marker +80 is `2` is a spline: the u16 at marker +84 is its order, the degree plus one, and an object of class `cptsSplineList_c` or `modifSplineList_c` follows at marker +86. Its class tag takes one of three forms: `ff ff`, a u16 schema, a u16 name length and the name; `ff 7f` and a u32 class index; or a u16 with its high bit set. A u16 count of point handles follows, each twelve bytes: a u16 class tag with its high bit set, a u16 roster position, and eight bytes. 86 bytes after the last handle the record stores a u32 knot count, that many f64 knots in non-decreasing order, a u32 pole count, that many poles of three f64 each (x and y in the roster's coordinates, then z), and a u32 weight count. An ellipse arc or a spline is not the line between its start and end positions. An ellipse arc defines a neutral ellipse bounded from its start to its end in its sweep sense when its seven positions are local points, its two axes are perpendicular, the third and fourth axis ends are the reflections of the first and second through the centre, and its start and end satisfy the ellipse equation; the longer axis is the major axis, and equal start and end positions denote the full ellipse. An ellipse arc that does not satisfy these defines no neutral curve. A spline defines a neutral non-rational B-spline in sketch coordinates when its knot count is its pole count plus its order, its order is at least `2`, its knots are finite and span a non-empty interval, its weight count is zero, every pole's z is zero, its start and end positions are distinct local points, and its first and last poles are those points; such a spline runs from its start to its end. A spline that does not satisfy these defines no neutral curve: in some records the arrays are followed by a zlib-compressed Parasolid transmit of the curve, and in many of those the arrays are in other coordinates and their end poles are not the record's points. Some records with i32 `1` or `-1` at marker +80 store u16 `0` at marker +88 and `fe ff ff ff` at marker +90; they are not ellipse arcs and do not satisfy the ellipse arc's conditions. An arc whose start and end positions are equal is the full circle through that point. The start and the end of an arc are equidistant from its centre; a block in which an indexed arc record does not satisfy this is not read by roster position. A block stores a contour member a second time with the contour u16 `0`; the two records are one curve. A curve record with bit 0 of the flag byte set has the same body and is not read as a sketch curve: it may name a roster position at or past the block's stored point count, and the positions it names within the roster are mostly point records with the same bit set. A point record carries the flag byte at the same offset; a point with bit 0 set holds its roster position, carries no curve-incidence cell, and remains a sketch point. Ten bytes precede each record of a block: a u16 external-reference flag, the record's u32 ordinal in its profile contour, and a u32 identifier. External-reference flag `1` reserves an array slot for the referenced object. The first-entry prefix of each sketch array is 14 bytes: the array count u32 at prefix +0, external-reference flag u16 at prefix +4, contour ordinal u32 at prefix +6, and identifier u32 at prefix +10. The first marker starts at prefix +14. Array order preserves point-address slots; the contour ordinal gives the entry's position in its profile contour.

A detailed curve record is immediately followed by a curve-detail marker of the same generation: at curve +84 for the compact record, curve +92 for the 92-byte wide indexed record, and curve +112 for the 112-byte wide indexed record. The detail stores `ff ff ff ff 04 00 ff ff` at detail +5, repeats the curve's four-byte locus at detail +23, stores role u16 `2` at detail +27, `00 00 80 bf 00 00 0c 00` at detail +31, f64 `1` at detail +48, and a unit 2D start tangent as f64 values at detail +64 and +72. A tangent parallel to the endpoint chord defines a line. Otherwise the tangent and endpoints determine one circle: its center lies on the endpoint normal to the tangent and is equidistant from both endpoints. The tangent is a circle witness and does not select a major-sweep alternative. The bounded arc is the minor sweep between those endpoints.

A profile-locus marker with role u16 `2` and body `00 00 80 bf 00 00 0c 00` is an auxiliary curve record rather than an independent sketch entity. It may supply detail, selection, or display state to another curve. It defines independent neutral geometry only when its complete record matches a construction-axis or construction-circle layout.

Keywords feature attributes that contain object identifiers use the feature's `id` namespace. `DissectableChildren` is a separator-delimited ordered list of child object identifiers. A single sketch child of an extrusion is that extrusion's profile dependency.

The decimal `id` of a Keywords `Layer` element indexes the layers of its document and shares no namespace with feature object identifiers. The reserved `id` `-1` names no object. Several elements can carry `-1`, and none of them takes part in the uniqueness of feature object identifiers.

A classless Keywords `Extrusion` element is a blind solid extrusion. When no `Operation` attribute or type token states its Boolean operation, a complete operation trailer on its feature-input object sets it. Without that trailer, the element joins. Its sole distinct positive Keywords dimension is the blind depth independently of the dimension name and of additional dimensions recovered from the feature-input stream. Repeated references to that same Keywords dimension do not make the depth ambiguous. An explicit profile attribute, a single dissected sketch child, or a resolved feature-input ownership relation identifies the profile. Source identifier order does not identify a profile.

The `DissectableRoot` marker does not identify a sketch profile or replace an explicit or class-derived Boolean operation. A profile dependency requires an explicit or independently resolved ownership relation.

Keywords records bound to `moAlignGroup_c`, `moAttribute_c`, and `moConfigCommentsFolder_c` are metadata objects, not regeneration features. A classless source `-1` `Feature` record with type `Attribute-Definition` and a nonempty name defines an attribute family. A classless source `-1` record whose name prefixes an `moAttribute_c` instance name also defines that attribute family.

A classless Keywords `Note` element whose type is `Note`, whose text is nonempty, and which has no parameters or properties is a standalone note. It is not a regeneration feature. It is a PMI presentation of form `Note`. Its element text is the text of the note, with each CR LF or CR as LF, and its `Name` is the name of the annotation. The element states no placement and no target, and the presentation states none.

A classless Keywords `Feature` whose ordered dimension children exactly cover its parameters uses the parameter schema as its operation class. A `D2` value with a diameter modifier and no parameter outside `D1` and `D2` is a cosmetic thread. Exactly `D1` and `D2`, with positive distance `D1` and an explicitly unit-suffixed `D2` angle strictly between zero and pi, is a distance-angle chamfer.

An extrusion bound to `moCut_c` has Boolean operation cut independently of its localized Keywords type token. A Keywords type token that normalizes to `CutExtrudeThin` also has Boolean operation cut. Its feature-input scalars named `D5`, `D6`, and `D7` are lengths stored in metres. An extrusion whose object class ends in `Thin_c`, and one of that type token, sweeps a wall about its profile.

The Keywords dimensions of an extrusion are its depth `Depth` or `D1`, the depth `Depth2` or `D2` of its second direction, and its draft angle `D3`. The draft angle is an angle; the sense in which it tapers the sides is open item EV-43. A `D3` that is the only dimension of its record and a positive length is the depth.

Counterbore and drilled-countersink axial profile topology is independent of the sketch origin. All required profile segments must match after one common planar translation; each segment cannot use a different translation.

An explicitly owned generated profile with one diameter dimension and one length dimension defines a simple blind hole from those dimensions. Without explicit ownership, that dimension pair participates in ordered Hole-profile pairing only when at least two sides of its closed axial rectangle are nonconstruction lines and the other sides have both endpoint markers. A completed Hole's transient profile ownership removes that profile from later ordered pairing.

In the legacy repeated-class form, a non-direct feature name carries a u16 class token immediately before its name marker. A token group is a Hole Wizard group when the feature-input lane declares exactly one Hole Wizard class and every uniquely named history feature in the group is immediately followed by two consecutive profile-feature records. The two profiles are the operation's position and generated-profile sketches. When a Hole operation's direct child list contains exactly two typed sketches and exactly one carries a complete axial Hole profile, the other sketch is its position sketch. Child order does not assign these roles. The Hole operation depends on its position and generated-profile sketches in every configuration. For a Hole operation without a direct child list, a typed position-sketch reference first identifies the uniquely named profile object serialized after that position sketch. Cosmetic threads may intervene when their source identities lie strictly between the Hole and the next Hole. The profile must be a complete generated Hole profile, and all applicable lanes must agree. This serialized-successor form admits a profile source identity strictly between the Hole and position identities; immediately before the position identity when the position precedes the Hole; after the Hole when the position precedes it by at most two and either the profile follows the Hole by at most two, the position immediately precedes the Hole, or intervening cosmetic threads were skipped; or exactly two after the position when the position immediately follows the Hole. If no serialized successor qualifies, a typed position-sketch reference identifies the unique generated Hole profile adjacent to that position sketch by source identity. Without an adjacent profile, it owns the sole complete generated Hole profile whose source identity lies strictly between the position-sketch and operation source identities. Without either source-identity form, it owns the unique generated profile adjacent to the position sketch by history ordinal. If these position-sketch forms yield no profile, the operation owns the unique generated Hole profile at its next two history ordinals. When those forms yield no profile, the operation owns the sole complete generated Hole profile whose source identity lies strictly between its source identity and the next Hole operation source identity. Source adjacency, bounded position-to-operation identity, and the ordinal or operation-interval forms apply in that precedence order. A generated profile has one Hole owner; an existing owner or multiple equal-precedence claims leave later ownership unresolved. When a history contains the same nonzero number of unowned Holes and unclaimed complete generated profiles, increasing Hole ordinal owns increasing profile ordinal. Unequal cardinalities leave this ownership form unresolved. A missing source identity on the generated profile leaves the native history-record identity as the child identity.

A generated Hole Wizard profile with two diameter-displayed dimensions, two length dimensions, and one angle dimension is threaded when its ordered dimension roles are diameter, length, diameter, length, angle. These fields are the drill diameter, drill depth, nominal thread major diameter, thread depth, and drill-point included angle. The profile is counterbored when the same dimension multiset terminates with a diameter-displayed dimension: the smaller and larger diameters are the drill and counterbore diameters, the smaller and larger lengths are the counterbore and drill depths, and the angle is the drill-point included angle. A profile with two diameter-displayed dimensions, two lengths, and two angles carries a tapered threaded hole. The smaller and larger diameters are the drill and thread-major diameters, the smaller and larger lengths are the thread and drill depths, and the smaller and larger angles are the included thread taper and drill-point angles. Ordered roles length, diameter, angle, length, diameter, diameter carry a counterbored through hole with a countersunk exit. The three increasing diameters are the bore, exit-countersink, and counterbore diameters; the two increasing lengths are the counterbore depth and current through-body span; and the angle is the exit-countersink included angle. The through-body span locates the generated far-side profile and does not change the through-all termination. A generated axial profile with two diameter-displayed dimensions, two lengths, and no angle carries a counterbored through hole when at least two of its entry-wall, radial-step, and bore-wall segments are nonconstruction lines and the remaining segment has both endpoint markers. The smaller and larger diameters are the bore and counterbore diameters, and the smaller and larger lengths are the counterbore depth and current through-body span. The bore wall terminates at that span, 0.000025 mm beyond it, 0.00005 mm beyond it, or 0.001 mm beyond it. A 180° drill angle changes this construction to a blind flat-bottom counterbore and makes the larger length its depth. A generated axial profile with two diameter-displayed dimensions, one length, and one angle carries a countersunk through hole when its nonconstruction lines contain the countersink wall and the adjoining bore wall. The two walls can occupy the same radial half or opposite radial halves of the axial profile. The smaller and larger diameters are the bore and countersink diameters, the angle is the countersink included angle, and the length is the current through-body span. The bore wall terminates at that span, 0.000025 mm beyond it, 0.00005 mm beyond it, or 0.001 mm beyond it. A generated axial profile with two diameter-displayed dimensions, one length, and two angles carries a drilled countersink when at least two of its countersink, bore-wall, and drill-tip segments are nonconstruction lines and the remaining segment has both endpoint markers. The smaller and larger diameters are the bore and countersink diameters, the smaller and larger angles are the countersink and drill-point included angles, and the length is the blind drill depth. A profile with three diameter-displayed dimensions, two lengths, and two angles carries a counterdrilled blind hole. The three increasing diameters are the bore, cylindrical recess, and surface-entry diameters; the two increasing lengths are the recess and drill depths; and the two increasing angles are the entry-transition and drill-point included angles. A profile with one diameter and one length carries a flat-bottomed simple hole with bore diameter and blind depth. Adding one angle changes the bottom to the conical drill point with that included angle. A closed four-line axial profile with one axis segment, entry and terminal radial segments, and one full-depth sloping wall carries a tapered flat-bottomed hole. Its entry diameter is the radial span at axial zero, its blind depth is the axis length, and its included taper angle is twice the arctangent of the absolute radial-span difference divided by the depth.

Keywords elements follow serialization order. Parent and dependency references order the features that the active partition's PMARK main line does not order (§3.4). Unrelated features retain their serialization order. A sweep depends on the one sketch feature that owns a section of it, including a section that the sweep record encloses. In a history containing a classless `Extrusion` element with one distinct Keywords dimension, positive source identifiers order otherwise unrelated features before dependency ordering.

Feature-tree node roles are invariant across configurations. A configuration snapshot changes a tree node's suppression and graph state without changing its role.

Late neutral resolution of active-model hole placement and construction fields propagates to the active configuration snapshot only when the corresponding snapshot fields are empty or unresolved. It does not replace resolved configuration-local fields or inactive configuration state.

A named feature-input object bound to a classless history `Sketch` record with a nonzero source identifier is a profile-feature object. It participates in the same object-order ownership rules as an object whose class is `moProfileFeature_c`.

An extrusion feature-input object stores a little-endian u32 form code before its object-name record. A direct class declaration is preceded by the form code and four or eight zero bytes. A repeated-class name is preceded by the form code, four or eight zero bytes, and its little-endian u16 class token. A repeated `moICE_c` object may instead store the form code immediately before its non-sentinel high-bit class token. The decimal `swVersion` value in the `Contents/SolidWorks` metadata selects four-byte padding below `12000` and eight-byte padding at `12000` or above. Missing or invalid `swVersion` does not select a width. A direct `moICE_c` declaration immediately preceded by `ff ff ff ff` stores no form code, and the sentinel does not determine the Boolean operation.

An extrusion object-name record is followed by four zero bytes, a little-endian u16 family word, a one-byte Boolean operation, one schema byte, the repeated little-endian u32 object identifier, and four zero bytes. The terminated trailer then stores `ff fe ff`. The 40-byte sparse form stores six zero bytes at trailer +16, u16 `1` at +22, a nonzero u16 token at +24, an optional u32 identity at +26, eight zero bytes at +30, and a second nonzero u16 token at +38. The optional identity is zero or non-null. The 44-byte long-zero sparse form has the same header and stores twelve zero bytes at +30 and a nonzero final token at +42. The 24-byte boundary form stores six zero bytes at trailer +16 and u16 `1` at +22. The 20-byte boundary form stores two zero bytes at trailer +16 and u16 `1` at +18. In a boundary form, the next object starts immediately after the marker with its non-sentinel high-bit u16 class token, followed by a feature-name record. The family word establishes the operation family independently of a shared class token. Family `0x0140` with operation byte `00` joins an ordinary extrusion result. The `moCutThin_c` class is outside this mapping. Family `0x01ca` with operation byte `00` or `02` subtracts it. The zero byte in the `0x01ca` form is not an operation discriminator independent of the family word. Objects without a complete recognized trailer use class-scoped form semantics. `moExtrusion_c` form codes `1`, `4`, and `82` join. `moICE_c` form codes `6`, `21`, and `0x3ee4f8b5` join; codes `0`, `1`, `2`, `5`, `7`, `10`, `14`, `15`, and `22993` subtract. Form code `3` joins for either class. Form code `11` does not determine the Boolean operation.

The 40-byte compact extrusion operation trailer has the same 16-byte operation header. Its continuation contains a little-endian u16 continuation word, a u16 marker equal to `1`, a short archive object reference in `1..0x7fff`, twelve zero bytes, a nonzero u16 final token, and four zero tail bytes. The archive reference grammar is defined in §2.2. The continuation word belongs to the record framing. The `0x0140`/`00` join reading applies to the ordinary extrusion classes `moExtrusion_c`, `moICE_c`, and `moBossThin_c`. The family word and operation byte retain the operation semantics defined above. The record layout is [extrusion_compact_operation_trailer](../layouts/sldprt.md#extrusion_compact_operation_trailer).

A compact extrusion end-spec child carries its class either as a lane-scoped class token whose high byte has its high bit set and which is not `ff ff`, or as a direct `ff ff 01 00 0b 00 moEndSpec_c` declaration followed by two zero bytes. The direct form uses the declaration's final `_c` bytes as its anchor; the declaration ends at anchor +2. Header-shaped byte runs with zeros at the class position belong to fillet edge-set records of the `edgeRadiusObject_c` family, not to end specs; those runs carry a class token at anchor +24, the constant `02 02 01 00` at anchor −32, and two f64 `0.5` values ending at anchor −11 and anchor −3. Anchor +2 is zero. The little-endian u32 at anchor +4 is the direction count: `1` means the extrusion travels in the first direction only, and `0` enables the second direction. Anchor +8 is a little-endian u32 Boolean word, anchor +12 is the little-endian u32 reversal flag, and anchor +16 is a zero u16. In a one-direction extrusion that adds material, reversal flag `1` reverses the first direction: the first direction then travels against the sketch normal. DI-16 holds the travel sense of a cut. The end caps of a two-direction extrusion that adds material give the side of its first direction: the first direction travels against the sketch normal where end caps lie at the first depth against the normal and at the second depth along it, the two depths differ, and no complete pair of end caps lies at the first depth along the normal and the second against it. A mid-plane extent and a through-all extent in both directions keep their extent under either flag value. The solid contradicts a reversal where no point of the solid lies on the reversed side of the sketch plane, or where a start cap on the sketch plane holds the profile and the only end cap at the depth lies along the normal; the side that the solid shows then holds. A travel along the sketch normal is contradicted where a start cap on the sketch plane holds the profile and the only end cap at the depth lies against the normal; the side against the normal then holds and the contradiction is charged. Three witnesses give the side of the first direction of an extrusion that adds material, in this order: the solid (a contradiction, or the end caps of a two-direction extrusion as above), then the travel that the depth dimension stores where it lies on the sketch normal, then the reversal flag. A witness that the solid overrules is not dropped silently: the contradicted reversal is charged. A cut has no flag witness, and its stored travel gives its side. The record layout is [extrusion_end_spec_header](../layouts/sldprt.md#extrusion_end_spec_header). The little-endian u32 first-direction termination code is at anchor +18 and the little-endian u32 second-direction termination code is at anchor +22. The second-direction word holds one of the termination codes this section defines. Code `0` is blind, code `1` is through-all, code `2` is through-next, and code `9` is through-all in both directions and always carries second-direction code `1`. A one-direction through-next header can also carry the legacy class token `03 00`. This form requires the complete traversal tail; the token alone does not establish an end spec. A one-direction blind child stores an inactive second-direction word and owns its depth as the display-distance dimension child at anchor +26; the dimension name does not alter its role. A blind child with `0` at +4 owns its first-direction depth as the dimension child at anchor +26, and its second-direction code gives the termination of the second side. Second-direction code `0` is a blind second side whose depth is the feature's `D2` dimension; when the feature has no Keywords `D2`, the first following value-only scalar named `D2` in the same object supplies it in metres. Without that dimension, the second side's depth is unresolved. Second-direction code `1` is a through-all second side. Other second-direction codes leave the second side unresolved. When the feature has no Keywords depth, the first following value-only scalar named `D1` or `Depth` in the same object supplies the depth in metres. The compact blind form omits the second-direction word and begins the same dimension child at anchor +22. A single-direction through-all or through-next child has the stored inactive u32 at +22 and a zero u32 at +26, `01 00 00 01`, 56 zero bytes, a control word `00 00 01 00` or little-endian u32 `1`, and six zero bytes. Its follow-on is a u16 object token with two zero bytes or the direct-class prefix `ff ff 01 00`. A third form stores a u16 object token, little-endian u32 `5`, and a complete display-distance dimension child. A single-direction through-all child may instead own a display-distance dimension child immediately at anchor +26; that retained display dimension does not change the termination. The dimensioned traversal form has the stored inactive u32 at +22 and a zero u32 at +26, `01 00 00 01`, ten zero bytes, little-endian u32 `1`, twenty zero bytes, and the display-distance dimension child at anchor +68; its retained dimension likewise does not change the termination. A two-direction child with first-direction code `1` continues after a zero u32 word at +26 with the same `01 00 00 01` run; both directions are through-all. A two-direction child with first-direction code `9` continues at +26 with a display-distance dimension child carrying the retained blind depth, which the through-all-both termination does not consume. When `1` at +4 disables the second direction, its stored termination word does not create a second extent. The blind first-direction depth remains the owned dimension child at +26, or at +22 in the compact form that omits the second-direction word. A one-direction traversal likewise retains its first termination independently of the inactive second-direction word. The dedicated first-direction code `9` retains its explicit both-directions meaning. End-spec children belong to the extrusion object whose bound feature-name record precedes them; native classes `moExtrusion_c`, `moICE_c`, and `moCut_c` establish that object independently of its Keywords element tag. Repeated feature-name records bound to the same feature are segments of one object. The end-spec header and its reference operands end before the next distinct feature-name record. The extrusion object extends through immediately following profile-feature and `moCosmeticThread_c` child objects to the next non-child feature-name record, but those child objects do not extend the end-spec operand interval.

An extrusion depth dimension stores the travel of its direction after its value. Offsets count from the f64 value of the first scalar named `D1` or `Depth` that follows the end-spec anchor in the same object, or of the first such scalar named `D2` for the second direction. The value is followed by three zero bytes and the scalar object identifier at +11, sixteen zero bytes at +15, the start point at +31 and the end point at +55 as three f64 values each, twenty-four zero bytes at +79, the u16 `1` at +103, and the unit direction at +105 as three f64 values. The points and the direction are in model coordinates, and the points are in metres. The record layout is [extrusion_depth_dimension_travel](../layouts/sldprt.md#extrusion_depth_dimension_travel). The direction is the unit vector from the start point to the end point, and the distance between the two points equals the value as it was written with them; an edit of the value writes the value alone and leaves the points and the direction of the earlier value, so the distance need not equal the value of an edited dimension. A sketch dimension has a nonzero byte at +29. The direction of the depth dimension of a blind end spec is the travel of the first direction, for a cut and for an extrusion that adds material, with one direction or two: the first direction travels against the sketch normal where the direction lies against the normal. This is the stored-travel witness of the end-spec header rule above, which ranks it against the solid and the reversal flag. In a two-direction end spec with a blind second side, the `D2` direction is opposite to the first direction. A cut with reversal flag `0` can store a travel against the sketch normal, and a cut with flag `1` a travel along it.

When operation objects and their dimension children form separate ordered groups, a blind end-spec belongs to the unique extrusion whose sole dimension has the same name and value as the first named scalar following that end-spec. A zero or multiple matching extrusion leaves the end-spec unbound.

Termination code `6` is mid-plane and code `5` is offset-from-face. A mid-plane child is one symmetric extent with either direction count, and its second-direction word has no effect. An offset-from-face child has one zero u32 word after the code. Both children then store a display-distance dimension child at anchor +26, either as a direct `moDisplayDistanceDim_c` class declaration or as a repeated lane-scoped class token followed by two zero bytes. The dimension child continues with a 16-byte block. Byte 8 is `0` or `0x40`, byte 9 is a flags byte whose low three bits are clear, and every other byte is zero. The block is followed by `ff ff 00 00`, a mark byte `01` or `03`, `ff ff ff ff`, four zero bytes, and the little-endian f32 `-1.0` or `0.0`. A mid-plane extrusion owns its `Depth` or `D1` scalar as the total travel split evenly around the profile plane. A mid-plane extrusion without a `Depth` or `D1` scalar that owns exactly one length-valued scalar under a user-defined name uses that scalar as the total travel. An offset-from-face extrusion owns its dimension scalar as the offset distance from the terminating face. That face follows later in the same feature interval as the bytes `01 01 00` and an `moSingleFaceRef_w` child, either as a direct class declaration or as repeated lane-scoped class tokens, whose reference body opens with a token followed by `02 00 00 00 40 00 00` and continues with a termination-reference selection vector selecting the face.

A legacy `moSingleFaceRef_w` body starts with two non-null high-bit u16 tokens, u32 value `2`, a one-byte form `0` or `0x40`, two zero bytes, and two copies of one nonzero u32 owner identifier. After zero fill, a control record begins at body +44 or +48 with a non-null high-bit u16 token, u32 value `1`, four zero bytes, a u32 component count, and a component-vector selector whose byte 1 is `02` or `03`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero. One four-byte value and two identical eight-byte witnesses follow. Component entries begin 40 bytes after the control record. Each has a non-null high-bit u16 instance, two zero bytes, a 12-byte type signature, and an optional u32 local identifier; zero gaps of 2, 4, 6, or 8 bytes separate entries. The serialized count is either the component count or exceeds it by two implicit roots. The path terminates with `ff ff ff ff` and four zero bytes, or with 20 or 24 zero bytes followed by a nonzero u32 source identifier.

Termination code `3` is up-to-vertex. The child has two zero u32 words after the code and then a point-reference child at +30 in one of two forms. A point form is declared `ff ff 01 00 0c 00 moPointRef_w` or begins directly with its repeated lane-scoped tokens; its body is a class token, a second token `a9 80` or `2b 80`, u32 `2`, a zero selector byte, and two zero bytes, followed by object identifiers and a termination-reference selection vector whose final counted entry's component identifier is the feature-local vertex identifier. An edge-endpoint form is declared `ff ff 01 00 0f 00 moEndPointRef_w` with a nested `ff ff 01 00 0c 00 moCompEdge_c` child whose body is a class token, u32 `2`, and selector byte `40`; an `moEdgeRef_c` child and a u32 endpoint selector precede the selection vector, which selects the edge carrying the endpoint. The four-byte little-endian word immediately before the duplicated selection-vector marker is retained as the opaque `endpoint_selector`; its endpoint semantics are unresolved.

Termination code `4` is to-face. Token +22 is a Boolean reference-side flag, token +26 is zero, and +30 through +32 are `01 01 00`. The following child is an `moSingleFaceRef_w`, either as a direct class declaration or as a repeated lane-scoped class token. Its body starts with two non-null lane-scoped class tokens followed by `02 00 00 00 40 00 00`. Its selection vector uses the duplicated 16-byte component marker. Marker −12 stores a positive little-endian u32 slot count, marker −8 stores a component-vector selector whose byte 1 is `02` or `03`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, and marker +16 is zero. The end-spec header and complete single-face child establish to-face termination even when the vector entries remain a native selection. A declared long single-face body places the marker at body +209 in its standard layout. An earlier single-face path form instead repeats a nonzero owner word at body +11 and +15. Its path control begins at body +44, +48, +84, or +88. Bytes between body +19 and the control are zero, or contain one 16-byte `ff` run with zero bytes on both sides. The control has a non-null lane token, a little-endian u32 `1`, four zero bytes, a positive slot count, the same component-vector selector grammar, and two equal eight-byte identity words. Its path entries begin at control +40. Path entries have a four-byte instance cell whose u16 token is non-sentinel and has its high bit set, a 12-byte type signature, and an optional little-endian u32 component identifier. The slot count equals the typed-entry count or includes one or two serialized root slots; a root-adjusted path is complete only when the resulting typed entries end at a terminal slot. A positive u16-range u32 path-slot word may separate entries. Inter-entry padding is zero fill of two, four, or eight bytes, `ff ff ff ff`, `ff ff ff ff 00 00 00 00`, `a0 86 01 00 00 00 00 00`, or `ff ff ff ff` followed by six zero bytes. Signature bytes 4 through 7 are the little-endian native object id of the feature traversed by that path entry; one path may traverse multiple feature identities. The final counted slot may be `ff ff ff ff 00 00 00 00` or a terminal-owner cell containing 20 or 24 zero bytes and the nonzero little-endian u32 native object id of the feature result owning the selected face. The same inter-entry gap grammar may separate the final typed component from this terminal slot. Otherwise the final entry's signature identifies that result. An explicit terminal owner is also a producer of the selected surface even when its identity is absent from the typed component path. The final typed component identifier is the result's feature-local face id. The ordered typed components form the native terminating-face path and are retained as a feature-input surface selection owned by the extrusion. Instance tokens, type signatures, and byte offsets are lane-local. Paths in separate configuration lanes select the same face when their ordered component identifiers, traversed feature identities, and terminal feature identity are equal. The consuming extrusion depends on every uniquely identified history feature traversed by the path. Up-to-vertex and offset-from-face termination-reference vectors share this grammar and may additionally carry a leading identifier-less component cell that repeats the first counted entry's signature, an `a0 86 01 00` filler word, or an `01 00 00 00` slot word between counted entries; their counted slots need not all carry component entries. Each end-spec reference child has one complete component vector position in its owning feature interval. A missing or multiple complete vector leaves the component reference unresolved. Up-to-vertex and offset-from-face terminations are likewise retained as feature-input surface selections, and the up-to-vertex and offset-from-face extrusions depend on every uniquely identified traversed feature.

An extrusion object without an `EndCondition` attribute, without an owned `Depth` or `D1` scalar, and without a decoded compact end-spec termination has an unresolved extent unless it is the classless Keywords `Extrusion` form. An `EndCondition` token outside the defined token set has an unresolved extent. A blind, symmetric, or offset-from-face extent whose length scalar is absent or is not a positive length has an unresolved extent. The class, the retained end-condition token, the retained depth, second-depth, and draft scalars, the retained terminating-face and vertex references, the profile reference, the direction, and the Boolean operation remain independently meaningful.

An extrusion object without `Profile` or `DissectableChildren` has an unresolved profile unless it is the classless Keywords form or has one of the feature-input adjacency forms defined below. A nested profile stream owned by an extrusion resolves the profile to its transferred sketch, when the stream is a sketch profile (§ on `Config-0-ResolvedFeatures` above); a SolidWorks support-face snapshot resolves nothing.

A profile that names a sketch feature, by feature identity, native record, or unresolved owner, selects the sketch bound to that feature. The selection is the complete sketch when the sketch has one or more profile chains. This rule applies after every sketch binding of the feature, including a sketch bound by profile-stream enclosure, by dissection, or by a radius signature. A bound sketch without a profile chain does not resolve the profile, and the profile remains the feature reference.

An extrusion immediately followed by an `moProfileFeature_c` object whose `Description` equals its name and whose name ends in `<n>` for decimal `n` uses that following feature as its dissected profile. This child signature applies when the extrusion omits its `Dissectable` property and supersedes an immediately preceding generic profile object. An ordinary following profile without the child signature is not an extrusion operand.

A dissected child with exactly one dependency on a planar sketch feature selects that feature's complete profile when the sketch contains exactly one profile chain. The child is a profile-selection tree record, not another owner of the sketch. Named scalars serialized after this child and before the next feature object belong to the parent extrusion. A sketch with multiple profile chains does not identify which chain the child selects and leaves the child profile unresolved.

A planar Parasolid profile stream is enclosed by the feature object whose bound feature-name record precedes the stream offset and whose next bound feature-name record follows it. A sweep object with exactly one enclosed planar profile stream uses the transferred sketch as its cross-section profile. Zero or multiple enclosed profile streams leave the sweep profile unresolved.

A compact line-only planar profile carries one `moSketchRegion_c` object in its feature interval. The class name is followed by a schema-local u16 region token, a u16 curve count, and that many ordered 12-byte curve references. Every reference contains one common curve-family u16 token, a one-based u16 line-handle ordinal, `ff ff ff ff`, and four zero bytes. The ordinals form the complete set `1..count`; their stored order is the closed profile order. The sole `sgLineHandle` declaration in the interval owns the consecutive coordinate-bearing handle records beginning with the record that encloses the declaration. Each ordered handle coordinate is the start of its line and the next ordered coordinate is its end; the final line ends at the first coordinate.

A compact line-only planar profile may instead carry an `moSketchChain_c` roster. Its u16 vertex count is followed by that many one-based u32 point-handle ordinals. The ordinals form the complete set `1..count`. The roster continues with u32 `1`, u16 zero, u32 `count + 2`, `ff ff ff ff`, eight zero bytes, two u32 values equal to `count + 1`, `ff fe ff 00 00 00`, and `ff ff ff ff`. The unique consecutive run of `count` coordinate-bearing point or constrained-point handles in the feature interval supplies the vertices. Roster order is closed profile order; each ordered vertex begins one line and the next ordered vertex ends it.

When one compact profile contains both rosters with the same count, corresponding region and chain entries are the first and second handle ordinals of one line. Each line retains both native endpoint identities, and shared physical coordinates have one canonical locus. The line set is ordered into the closed profile by shared endpoint incidence. Every handle is incident to exactly two lines, all lines belong to one cycle, and each profile use records whether traversal reverses the stored endpoint pair.

If the paired entries do not consume every addressed handle as one closed cycle, four unique addressed handle coordinates still define a line profile when their sketch coordinates are exactly the Cartesian product of two distinct u values and two distinct v values. The profile is the four axis-aligned perimeter segments in counterclockwise corner order. Duplicate corners, a third value on either axis, or a missing Cartesian corner do not define a profile.

A marker-only profile without either roster defines the same rectangle when exactly one set of four owned coordinate-bearing handles forms such a Cartesian product and its two positive axis spans match two distinct owned driving linear-dimension scalars. Linear-dimension scalars store metres; comparison uses their millimetre values. Angular and circular-diameter scalars do not select rectangle spans. Multiple dimension-compatible Cartesian products leave the profile unresolved.

A marker-only circular profile with exactly one coordinate-bearing line-or-circle handle uses that handle coordinate as its common center. Its coordinate-bearing point and constrained-point handles are radial witnesses. The profile defines one circle per owned diameter-displayed length when the number of radial witnesses equals the number of diameters and Euclidean marker distance establishes a one-to-one match between every witness and one half-diameter. Missing, repeated, or ambiguous matches leave the circles unresolved.

An `moRevolution_c` or `moRevCut_c` history record stores its one-sided revolution angle in named parameter `Angle`, otherwise in `D1`, otherwise in the first dimension child in feature-content order whose value is a positive history angle. A two-sided revolution uses the corresponding `Angle2`, `D2`, or second ordered positive angle dimension. `moRevCut_c` is a subtractive revolution and therefore has cut Boolean semantics.

The native kinds `Revolve-Thin` and `Cut-Revolve-Thin` store their angle
dimension `D1` and wall dimensions `D3` and `D4`. The complete and value-only
scalar forms supply these values. The `D1` scalar uses radians when its
dimension states angular units. The wall-length reading treats the scalar
values of `D3` and `D4` as metres and their unitless
dimension displays as millimetres. A dimension display can round a nonzero
length to zero. The stored scalar supplies the full value. A dimension
display can be absent when its scalar is present. Explicit angular units keep their
angle reading. The loss
`feature.thin-revolve-retained` names this reading and the unread wall
placement and end controls of a retained native operation (EV-70).

The revolution object interval may contain a declared or repeated `moLineRef_w` instance that stores its profile owner and placed revolution axis. Before the handle words, one source cell contains the u32 source identifier of one profile object in the same history, a nonzero opaque u32 identity, a non-null high-bit u16 token, a u16 variant, and `ff ff ff ff`. Two or three consecutive `c7 cf ff ff` handle words are followed by a zero u32 and a nonzero u32 stream address. Zero padding of 0, 4, or 8 bytes precedes a scalar record containing 7 to 10 little-endian f64 values. The record ends with its tail: one positive scalar at tail offset `+0`, a point on the axis in metres at tail offset `+8`, the unit axis direction at tail offset `+32`, and one zero byte at tail offset `+56`. An eight-, nine- or ten-value record stores one, two or three zero values before the scalar. The next class declaration or non-null high-bit instance token follows the zero byte, except in the nested-sketch-handle variant below. Where the last values of a record are zero, a shorter read also ends in zero bytes before that boundary; the record is the longest read that ends in zero bytes before a class declaration or instance token. A read of eight, nine or ten values is the record only when its first one, two or three values are zero; a shorter record followed by zero bytes otherwise also reads as a longer record. The scalar record lies inside the object interval; the class declaration or instance token after it may lie after the interval end. Every `moLineRef_w` record in the object interval ends in this tail, whatever its words before the scalar record hold. The axis line lies in the plane of the profile sketch within the linear resolution, `1e-5` mm; an axis outside that plane is open item DI-85 in [sldprt-open-items.md](sldprt-open-items.md). A record whose words before the scalar record take a form that this section and the variants below do not describe is open item DI-86.

A declared `moLineRef_w` variant stores the source cell at declaration offset `+64`, followed by u32 values `1`, `1`, `0`, a nonzero stream address, 12 zero bytes, and two `c7 cf ff ff` handle words. Sixteen zero bytes follow the handles. The scalar record at declaration offset `+132` holds seven values, the tail without its zero byte.

A three-handle declared variant stores the source cell at declaration offset `+100`, followed by a zero u32, a nonzero variant u32, u32 value `1`, a zero u32, a nonzero stream address, 12 zero bytes, and three `c7 cf ff ff` handle words. One record layout stores a zero u32 after the handles and ten little-endian f64 values at declaration offset `+164`, three zero values and the tail. Another stores a zero u32, a nonzero stream address, 12 zero bytes, and `ff ff ff ff` after the handles, followed by eight little-endian f64 values at declaration offset `+184`.

A three-handle addressed prefix stores, relative to the end of the handles, a zero u32 at +0, a nonzero stream address at +4, twelve zero bytes at +8, four `ff` bytes at +20, and a zero f64 at +24. The axis tail starts at +32.

An extended two-handle variant stores the source cell at declaration offset `+64`, followed by a zero u32, a nonzero variant u32, u32 value `1`, a zero u32, a nonzero stream address, 12 zero bytes, and two `c7 cf ff ff` handle words. Ten little-endian f64 values at declaration offset `+120` store three zero values and the tail.

The nested-sketch-handle variant stores the source cell at declaration offset `+87`, followed by a nonzero variant u32, u32 value `1`, a zero u32, a nonzero stream address, 12 zero bytes, and two `c7 cf ff ff` handle words. A zero u32, a nonzero stream address, and eight zero bytes follow the handles. Seven little-endian f64 values at declaration offset `+155` hold the tail. Its end follows the seventh value: five zero bytes at end offset `+0` and a nonzero selector byte at end offset `+5`, which selects the seven-value record length.

An `moTempAxisRef_w` declaration stores two `c7 cf ff ff` handle words at declaration offsets `+223` and `+227`, followed by a zero u32 and a stream-address word; zero is a valid address. Nine little-endian f64 values begin at declaration offset `+239`. The first xyz triple is auxiliary. The middle xyz triple is the model-space axis point in metres. The final xyz triple is the unit axis direction. The nine-scalar body ends at `+311`. It ends with either seven zero bytes and the complete six-byte prologue `ff fe ff 00 04 00`, or one zero byte and a complete class declaration. The class declaration starts with `ff ff 01 00`, a nonzero u16 name length, and that many ASCII alphanumeric or underscore name bytes. These boundaries start exactly at the scalar-body end; no zero-window search applies. The compact boundary has zero bytes at boundary offset `+0` and the prologue at `+7`. The declared boundary has zero at `+0`, the class marker at `+1`, and name length at `+5`; the class name follows at `+7`. The same handle prefix has an eight-scalar form whose body ends at `+303`, followed by the same seven-zero-byte compact boundary. Its boundary bytes do not form a ninth scalar.

The Hole Wizard `moTempAxisRef_w` form stores the handle pair at declaration offsets `+267` and `+271`, a zero u32 at `+275`, and a nonzero stream address at `+279`. Seven little-endian f64 values begin at `+299`: the first is the hole depth in metres, the next xyz triple is an axis point in metres, and the final xyz triple is the unit operation direction. The scalar record ends at `+355`; at most 24 zero bytes separate it from the next class declaration or typed high-bit token.

An `moRevolution_c` object's Boolean form is the little-endian u32 followed by four or eight zero bytes immediately before its declared class marker or compact object-name token; `corpus/sldprt/Pair5/revolve_90_default.SLDPRT` and `corpus/sldprt/Pair5/revolve_90_flipped.SLDPRT` follow it with eight. Form `8` joins existing bodies. Form `6` occurs on a revolution that makes the first body of the part and on a revolution whose material joins an earlier body, so it does not determine the Boolean operation (open item DI-92). Other forms, and an object whose form frame is not one of these, leave the Boolean operation unread. An unread operation does not leave the design's Boolean unstated where nothing before the revolution can hold a body: the design states a revolution that adds material as a new body when no unsuppressed member before it can hold a body, whatever its stored form, and states no Boolean, under `design.operand-unread`, when such a member precedes it. Datum planes, axes, points and coordinate systems, sketches, spatial sketches and curves hold no body. The two `corpus/sldprt/Pair5` revolutions are stated as a new body.

An `moRevolution_c` or `moRevCut_c` object consumes the immediately preceding profile feature-input object as its profile. When profile objects and revolution objects form separate ordered groups, the line-reference source identifies the consumed profile object. A profile history record without an XML source ID uses its unique feature-input object ID. A non-unique display name does not establish object identity. The consumed sketch supplies the revolution profile region. Construction lines supply axis candidates separately from the region boundary. The placed axis stores a point in model space and a unit direction. A sketch line coincident with that axis supplies its neutral line operand; its endpoints use the sketch placement. The turn reverse byte reverses the placed axis direction and preserves the positive angle (open item EV-25).

The compact `moCompRefPlane_c` record binds profiles to a principal plane. Its nonzero little-endian u32 feature source identifier precedes an opaque u32 identity, `00 00 03 00` (u16 `0` and the principal-plane selector `3` of Front), 27 zero bytes, the little-endian f64 value `1`, three zero bytes, a roster count from `2` through `4`, three zero bytes, one byte `f9`, `fb`, or `ff`, three `ff` bytes, four zero bytes, and an object-kind byte. A feature-input lane that writes the class name `moCompRefPlane_c` writes it once, ahead of its first record of the class; a record that follows the name belongs to the object whose bytes hold it, whether or not that object holds the name. Some other feature-input lanes hold records of the class and no class name: where a lane that writes the name holds the class declaration, they hold a class-reference word, a u16 with its high bit set, so the class was declared before the lane's bytes begin. A record inside the profile object applies to that profile. Otherwise a record spanning the immediately preceding object through the profile applies. A sole declared record in the complete feature-input lane is the lane default. A profile-local or immediately preceding component reference overrides that default; component references belonging to other profile objects do not make the declared default ambiguous. A principal-plane component record inside the profile object names the profile's plane ahead of a declared Front record of the same object, a record of the preceding object and the lane default. Which record binds a profile object that holds a principal-plane component record together with another declared or component record, or whose preceding object or own object holds a component frame record, is open item SF-01. A source identifier is the plane's feature number: the feature-input object identifier of the plane's feature object in the lane. The Front, Top, and Right principal planes have feature numbers `2`, `3`, and `4`, or `3`, `4`, and `5` in parts that number their feature-input objects from `3`. The Front model-space `(origin, normal, u-axis)` frame is `((0,0,0),(0,0,1),(1,0,0))`. The Top frame is `((0,0,0),(0,1,0),(1,0,0))`, the frame its principal-plane component record stores. The Right frame is `((0,0,0),(1,0,0),(0,0,-1))`. The v-axis is `normal × u-axis`. The Front compact profile stores its sketch coordinates `(u,v) = (x,y)`. A sketch point maps to `origin + u*u-axis + v*v-axis`. A profile-local `moFaceRefPlnData_c` class declaration followed by a valid 97-byte constructed reference-plane frame supplies the face support frame before a reference inherited from the preceding object or lane. Equal repeated face frames give one placement. Conflicting or invalid face frames leave the inherited binding unresolved.

A principal-plane component record has the 138-byte extent in `compact_principal_plane_component` in `docs/layouts/sldprt.toml`. Its selector is the principal-plane selector: selector `2` is Top and selector `1` is Right. The record has two forms. In the first, the u32 at +0 is the plane's feature number, `3` for Top and `4` for Right, or `4` and `5` in parts that number the principal planes from `3`, and the u32 at +4 is a time stamp. In the padded form, `compact_principal_plane_component_padded`, the plane's feature number is the u32 directly before the record, the u32 at +0 is a time stamp, and the u32 at +4 is zero: the feature number and the time stamp lie one word earlier, and a zero word follows them. From the reserved field on, the two forms are the same. In both, the u32 at +0 is nonzero. Reserved fields are zero. The matrix-present byte is `1`. The trailer-kind word is `2`, `3`, or `4`, and the trailer-sentinel word is `0xffffffff`. Its f64 matrix is row-major, with the principal frame's u-axis, v-axis, and normal as columns. Its translation is zero and its homogeneous scale is `1`. The Top matrix is `[1,0,0,0,0,1,0,-1,0]`, with U=+X, V=-Z and N=+Y. This record stores the referenced principal-plane frame. Section 3.3 gives the placement and the sketch coordinates of a profile on the plane the record names.

An offset reference-plane object has a length-valued `D1`. An angular `D1` does not carry offset distance; a reference-plane object with angular `D1` and a complete frame carries that frame as direct datum-plane placement. An offset reference-plane object identifies its source plane with the unique nonzero little-endian u32 source identifier immediately followed by `02 00 00 00 00 05 00 00 00 00 00 00 00 00 00 2d 80 2b 80`. The typed 46-byte form stores the source identifier at +0. A principal-plane target has signature `79 2a e1 3b` at +4, zero u16 at +8, and principal selector u32 `1` or `2` at +10. A constructed-plane target has signature `30 92 ab 53` at +4 and six zero bytes at +8. Both forms store u32 `1` at +14, u32 zero at +18, an identity word at +22, twelve zero bytes at +26, and terminator `c7 cf ff ff c7 cf ff ff` at +38. Exactly one known non-self source across the compact and typed forms identifies the reference. A source that names a record of another class than a reference plane identifies no reference. The object may instead carry one complete plane frame whose plane is parallel to exactly one decoded datum frame at the absolute `D1` distance; that datum is the source plane. Coincident or multiply matching frames do not identify a source. The offset plane inherits the source plane normal. `D1` is a magnitude. The plane's `D1` parameter object is the first `D1` name record after the plane's own name record in the plane's object, and its named-scalar value stores the distance in metres. The history text of `D1` displays that distance in the document's length unit, rounded to the display precision. The offset plane's origin is the source origin translated by the stored distance along the normal or against it. A complete frame the object stores parallel to the source plane at `D1` from it is the offset plane's own frame: its origin states the side. Where its normal points the way of the source plane's normal, its u-axis is the offset plane's u-axis; the u-axis of such a frame whose normal points the other way is open item DI-81. The dual-frame layout always stores such a frame. A single complete frame whose origin lies in the source plane is the source plane's frame (its origin, normal and u-axis are the source plane's) and states no side. An object without the offset plane's frame inherits the source plane u-axis. The plane's plane-data object follows the reference plane's own bytes. Its head is the plane's point (three f64, metres), its unit normal (three f64) and a flag byte: the point and normal of the offset plane. The point lies at the stored distance from the source plane, along the source normal or against it, and so states the side. With flag `1` the head continues as the 97-byte frame. A legacy face-alias reference stores the support-face point, normal, and u-axis as its reference frame. A surface-component face selection stores the resulting plane frame; its support frame is that result frame translated by signed `D1` along the normal. Explicit face-frame records store the support frame directly.

The dual-frame offset layout stores exactly two complete 97-byte fixed frames in the reference-plane object interval. The first frame is the offset result and the second frame is its source plane. Their normals and u-axes have the same direction, their origin displacement has no component tangent to the source plane, and the absolute normal displacement equals `D1`. The second frame identifies exactly one geometrically coincident preceding datum plane or reserved principal plane. A reserved principal plane remains a valid source when its feature-tree record follows the offset-plane record because its native identity denotes a built-in datum.

The paired result and support frames are in model space. A profile on a paired-frame offset plane can carry a component transform with the matrix, translation, scale, and trailer fields in `compact_principal_plane_component` in `docs/layouts/sldprt.toml`. Its selector is zero. Its row-major matrix `M` has the model-space axes as columns: u-axis, v-axis, and normal. For translation `t`, sketch coordinates satisfy `s = transpose(M) * p + t`; the model-space origin is `-M * t`. The profile marker coordinates in this form are sketch-local. The inverse component frame and offset result frame are coplanar.

A component reference-plane record may instead store its nonzero u32 feature source identifier before an opaque u32 identity, six zero bytes, a one-byte value `1`, and a right-handed 3×3 orthonormal f64 basis beginning at offset `+15`. The first, second, and third basis triples are the u-axis, v-axis, and normal. Three f64 values at offsets `+87`, `+95`, and `+103` store the origin in metres. The homogeneous f64 value `1` at offset `+111`, three zero bytes, u32 value `4` at offset `+122`, and `ff ff ff ff` terminate the placement. Records of this layout with u32 `3` or `2` at offset `+122`, or with the byte `fb` at offset `+126`, are open item DI-73. The source identifier identifies the referenced datum-plane feature; the placement itself supplies the profile frame. This placement is authoritative for a profile attached to a mid-plane datum.

A profile consisting of one full circle also carries a geometric owner signature. Its solved radius equals one radius dimension or half one diameter dimension owned by the corresponding planar sketch feature. When exactly one sketch feature has that radius signature, the signature owns the profile and supersedes interval enclosure. The profile remains interval-bound when the signature has zero or multiple matching sketch features.

The marker records of a sketch feature (§2) can supersede a profile-stream sketch of one full circle bound to it. The cases apply in this order. First, the profile-stream sketch stays bound when the marker sketch has an entity without planar geometry, closes no loop, or has exactly the circle's loop. A profile-stream sketch that is not one full circle also stays bound. In these cases the marker sketch joins the model only when it adds geometry to the stream sketch: loops that do not have the geometry of the stream sketch's loops, curves that close no loop, or free points. Each marker loop repeats a stream loop when its curves match curve for curve: lines with the same ends, circles with the same centre and radius, and arcs with the same ends, midpoint and radius, each within the linear resolution. Where both placements are resolved, the curves are compared in model space, and the two sketches must lie on one plane: their normals are parallel and their origins are apart along the normal by no more than the linear resolution. Where both placements are unresolved, the curves are compared in their sketch coordinates. A resolved placement and an unresolved placement give no loop match. A loop with a curve of another kind has the geometry of no loop. A free point is a point that no curve of the marker sketch names as its end or centre and that lies at no end or centre of such a curve within the linear resolution. A marker sketch that adds none of these gives no sketch and no loss. A marker sketch that adds geometry and whose entities all have planar geometry joins the model unbound, with its points and curves; `sketch.marker-reading-unbound` names it, the stream sketch, the feature, and which of loops, curves that close no loop, and free points it adds. Where the feature binds a profile-stream sketch that is not read, a marker sketch that closes no loop is not compared with it: the marker sketch joins the model unbound, the feature keeps that binding, and `sketch.marker-reading-unbound` states that the stream sketch is not read. In both cases, a marker sketch that has an entity without planar geometry is not read; `sketch.marker-reading-dropped` names it with the same items, once for each distinct configuration, placement, drawn geometry and reason of the feature and stream sketch in a projection pass. Other losses that the projection of a marker sketch charges and that name it are removed when the marker sketch does not join the model. The binding comparison uses loop lengths: a loop has the circle's loop when their lengths are equal within the linear resolution per curve, and two sets of loops are the same when, ordered by length, their loops are pairwise equal in this way. Second, when a revolve takes the feature as its profile, the marker sketch binds the feature on its own placement. Third, when the marker sketch's normal is not parallel to the stream sketch's, or one of the two placements is unresolved, the profile-stream sketch stays bound. Fourth, the marker sketch moves along the normal onto the stream sketch's plane, through its own origin projected onto that plane. Where the two normals have the same sense, it keeps its own normal and u axis. Where they are opposed, it takes the stream sketch's normal and u axis. Fifth, the decoded solid is the witness between the two readings on that plane. Where the circle lies on an edge of the solid and a curve of the marker sketch's loops lies on no edge, the profile-stream sketch stays bound. Otherwise the marker sketch binds the feature. A line lies on an edge when both of its ends lie on the line of a line edge and its midpoint lies within that edge. A circle or an arc lies on an edge when a circular edge has its centre and radius and an axis parallel to the sketch normal, each within the linear resolution. A curve of another kind gives no verdict, so loops whose other curves all lie on edges give none. Where the profile-stream sketch stays bound in the third and fifth cases, the marker sketch joins the model unbound, named by `sketch.marker-reading-unbound` with its reason: its normal is not parallel to the stream sketch's, one of the two placements is unresolved, or its loops on the stream sketch's plane miss the solid's edges where the circle lies on them. A marker sketch that joins the model unbound has no name, because the feature's name stays with the feature. Where another feature-input lane already gives an unbound marker sketch of the same feature with the same configuration, placement and entities of the same geometry, one for one, the marker sketch does not join the model again and charges no second loss. The entities of both sketches include their held arc handles, each with the geometry that its `sgSketch` record gives it at the finalize pass where the record gives one. Lanes with different configurations each retain their marker sketch. A profile-stream sketch that no feature or configuration state binds is a second reading of a sketch of its lane that a sketch feature binds and no profile stream gives, when its loops have that sketch's loop lengths and those of no other such sketch.

Each compact `moDeleteBodyData_c` body-state roster is followed by a `30 80` Boolean field. Value `1` deletes the selected bodies; value `0` retains the selected bodies and deletes the complement.

A sketch marker belongs to the Keywords feature object whose bound feature-name record precedes the marker and whose next bound feature-name record follows it. The little-endian u32 immediately before `ff ff 1f 00 03` is the feature-local object index; `ff ff ff ff` denotes no index. The marker's trailing u32 is its separate local identifier. Object indices and local identifiers are independently scoped to the feature object.

A current-prefix compact profile-locus spatial point has native kind u32 `0` or `1` at marker +17, profile locus `04 00 02 00` at marker +23, profile role u16 `1` at marker +27, selector `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, coordinate tag `0e 00` at marker +56, and three little-endian f64 coordinates at marker +58. Its fixed prefix ends at marker +82. The next sketch marker begins at marker +82, or four separator bytes at marker +82 through +85 precede it at marker +86; the feature-input lane end is also a boundary. A wide spatial point stores the coordinate tag at marker +64 and its coordinates at marker +66. The compact interpretation is not admitted without its boundary.

A current-prefix indexed XYZ spatial point or relation point has the same fixed prefix through xyz coordinates. The relation-point form has native kind `1`, profile locus `04 00 02 00`, profile role `1`, u16 `8` for an ordinary point or `1` for a relation point at marker +82, and u16 `1` for an ordinary point or `0` for a relation point at marker +84. It has six zero bytes at +86 and `fe ff ff ff` at +92. A next sketch marker begins at +158 or +162 after the indexed marker. The `1,0` tail selects the relation-point interpretation; it is not an ordinary geometry point. Its coordinate triplet is exposed as the model-space point carried by the relation marker, while the marker remains a relation handle in the feature-input roster.

Coordinate-bearing marker codes `0`, `1`, `2`, and `3` identify point, line-or-circle, arc, and constrained-point geometry handles. Relation codes `1..27` identify distance, angle, radius, horizontal, vertical, tangent, parallel, perpendicular, coincident, concentric, symmetric, midpoint, intersection, equal, diameter, offset-edge, fixed, the seven quadrant and cardinal arc-angle relations, horizontal-points, vertical-points, and collinear relations in that order. Codes `4..27` retain relation semantics in both coordinate-bearing and reference-bearing layouts, except in the current-layout `sgSketch` list curves with selector `4` or `12` and either curve type `0` or the arc layout defined in §2. These records take their geometry kind from the curve type. Other list curves retain their layout-selected reading, including relation semantics, and remain open under DI-77. The marker layout disambiguates the reused codes `1..3`.

Coordinate-bearing geometry handles and no-coordinate relation handles reuse feature-local identifiers. A handle reference with one coordinate-bearing candidate selects that geometry handle. With zero or multiple coordinate-bearing candidates, the identifier resolves only when it has one candidate in the complete feature-local marker set.

A compact legacy non-coordinate kind `0` profile line may carry its endpoint incidence as a counted local-link vector. It has profile locus `04 00 02 00`, role u16 `1`, `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, and link count u16 `2` at marker +84. Two homogeneous 12-byte selector cells begin at marker +86. Each cell stores the selector u16, an endpoint local ID u16, `ff ff ff ff`, and four zero bytes. The vector terminator is two zero bytes followed by `fe ff ff ff`. The two local IDs resolve against coordinate-bearing geometry markers owned by the same feature object.

A referenced line-or-circle handle with exactly two incident coordinate-bearing point handles carries the line from the first point in marker order to the second. Point incidence may be stored by a link in either direction. Every admissible sketch placement must produce the same two distinct endpoints. When the endpoint pair identifies one existing profile line under every admissible placement, the handle identifies that line; otherwise it carries a construction line and retains its native identity there. Geometry-handle reachability is the undirected transitive closure of dimensional operands and marker links.

A current or extended profile line-or-circle handle with the geometry-locus tuple, profile role `1`, coordinate tag `1e`, and one forward coordinate-bearing point link carries the line from its own coordinate to that point. A self-link does not count as a forward link. Additional forward links to same-feature relation markers are incidence metadata. A second point link, a forward curve link, an unresolved link, or coincident endpoint coordinates leaves the handle unresolved.

A coordinate-less line-or-circle handle with one linked coordinate-bearing point can complete its line through one radius-relation marker owned by the same feature and carrying the same non-null object index. The radius-relation marker has exactly two distinct linked coordinate-bearing points, and one is the line handle's linked point. The relation's ordered point pair is the line endpoint pair. Zero or multiple matching radius-relation markers leave the line unresolved.

A horizontal, vertical, or fixed relation marker constrains its sole resolved reverse-owner curve when every forward entity is either that curve or a relation-owned construction point. Otherwise, a horizontal or vertical relation constrains the single profile entity common to all of its resolved linked loci. When its two linked markers instead identify two distinct profile loci, it aligns those loci along the corresponding sketch coordinate. A fixed relation marker constrains the single profile entity common to all of its resolved linked loci. The relation remains native when none of these arity forms resolves uniquely.

A recognized relation marker whose resolved operands do not satisfy the relation's typed arity and locus-kind invariants remains a native constraint with its ordered local identifiers and resolved native references.

A parallel, perpendicular, tangent, equal, collinear, or concentric relation marker constrains its two distinct reverse-owner curves when every resolved forward entity is one of those curves or a relation-owned construction point. Otherwise it constrains its two distinct linked profile entities when every link identifies exactly one entity. The relation remains native when neither form resolves exactly two entities.

A coincident relation marker constrains its distinct linked profile loci when every link identifies exactly one locus and at least two loci remain after deduplication. The relation remains native when a link identifies zero or multiple loci.

A horizontal-points or vertical-points relation marker aligns its two distinct linked profile loci along the corresponding sketch coordinate when every link identifies exactly one locus. The relation remains native when a link identifies zero or multiple loci or the resolved locus count is not two.

A compact dimensional relation instance contains one or two adjacent scalar records with the same owning sketch and ordered operand cells. The relation class selected by a driving scalar is authoritative. When a display scalar is the immediately preceding relation scalar before that declaration and the next relation scalar is a driving scalar with the same operands, the display scalar belongs to the driving scalar's instance. Otherwise each scalar uses the nearest preceding compatible declaration before the next relation-class declaration and within the owning feature interval. A display scalar and the driving scalar after it with the same operands, both in the token form with the same tokens, whose parameter-class token is two above its relation-class token, form an instance of the relation class whose declaration ends four zero bytes before the lane's one declaration of the parameter class that token names: the relation class, its first relation object and the parameter class declared inside that object take consecutive map indices (§2.2). For a token-form scalar whose tokens meet this rule, the class they name is its relation class, and the nearest-preceding-declaration rule above applies to every other scalar (open item DI-91). When the record of the scalar that this rule gives a declaration states a parameter class (below) of another kind than that declaration's relation, the declaration takes no scalar. That scalar's relation class is then the class its relation-class token names (below), where that class's kind is the stated parameter class and its family fits the scalar's operands. A third scalar starts another instance even when its operands repeat, except for the repeated circular-dimension form below. A circular-dimension instance may instead contain one display-role scalar with one operand followed immediately by two same-name scalars with the same two operands; their first operand equals the display operand and their second operand is the circle center. A repeated circular-dimension instance contains a contiguous run of at least two display-role scalars. Every scalar has exactly one operand, all operands have the same native tag and distinct feature-local entity indices, and all scalar names resolve to one name. The first scalar's operand is the instance operand. The run has no unique display scalar field. An operandless driving scalar that follows the run and belongs to it by the rule for separated driving scalars below is its parameter scalar. A run without that scalar has no parameter scalar field; its first value supplies a reference diameter or radius parameter. A scalar separated by any other scalar record starts another instance. An instance has a parameter scalar only when exactly one member has the driving role and has a display scalar only when exactly one member has the display role. Except for a repeated circular-dimension run, an instance without a parameter scalar does not encode a dimensional constraint.

Non-coordinate sketch-marker type codes `1..85` use the constraint taxonomy. Codes `1..27` are distance, angle, radius, horizontal, vertical, tangent, parallel, perpendicular, coincident, concentric, symmetric, midpoint, at-intersection, equal-size, diameter, offset-edge, fixed, arc-angle-90, arc-angle-180, arc-angle-270, arc-cardinal-top, arc-cardinal-bottom, arc-cardinal-left, arc-cardinal-right, horizontal-points, vertical-points, and collinear. Codes `28..47` are coradial, grid-snap, length-snap, angle-snap, use-edge, ellipse-angle-90, ellipse-angle-180, ellipse-angle-270, ellipse-cardinal-top, ellipse-cardinal-bottom, ellipse-cardinal-left, ellipse-cardinal-right, at-pierce, doubled-distance, merge-points, three-point-angle, arc-length, normal, normal-points, and sketch-offset. Codes `48..67` are along-X, along-Y, along-Z, along-X-points, along-Y-points, along-Z-points, parallel-YZ, parallel-ZX, intersection, patterned, iso-by-point, same-isoparametric, fit-spline, equal-curvature, equal-tangent, tangent-face, along-X-3D, along-Y-3D, along-X-points-3D, and along-Y-points-3D. Codes `68..85` are traction, belt-traction, block-fixed-lock, block-normal-lock, block-rotate-lock, fake-slot, fixed-slot, same-slots, linear-pattern-count, circular-pattern-count, radial-offset, planar-offset, aligned-equal-curvature-3D, flange-face-distance, conic-rho, C3-touch, doubled-angle, and same-curve-length. Codes outside this range are native extensions.

A coradial relation has exactly two circular entities. Their solved centers and radii are equal. Full circles and bounded circular arcs participate with the radius and center of their common supporting circle.

A merge-points relation has two or more point loci at one solved sketch position. It has the same neutral coincidence invariant as a coincident-loci relation; its distinct native code is retained as source identity.

A sketch block in a feature-input lane is a chain of counted arrays of sketch-marker records: points, then lines, then arcs, then other curves. A little-endian u32 at record −14 of the first record of an array gives the record count of the array. Ten bytes precede each record: a u16 external-reference flag at record −10, the u32 contour ordinal at record −8, and a u32 identifier at record −4. An external-reference record (flag `1`) holds a slot in its array as a local record does. A marker record in an array can store `ff ff ff ff 04 00 ff ff` at marker +5 instead of eight `ff` bytes; such a record in a line array is a construction line.

A local point record with coordinate tag `1e 00` at marker +56 or marker +64 stores its planar coordinates as two f64 values after the tag, then four bytes, then the handle cells of the curves that end at the point. A handle cell stores a class reference, the u16 slot of the curve in the array of its kind, `ff ff ff ff`, and four zero bytes. The class reference is a u16 `0x8000 | index`, a u16 `ff 7f` and a u32 index, or `ff ff`, a u16 schema, a u16 length and that many ASCII class-name bytes. The tag of a class is `0x8000` or-ed with the archive index of the class. Ascending tags follow the order of the first declarations of the handle classes.

The relation table of a sketch block follows the last record of the block. Each relation row has this layout:

| Offset | Field |
|---|---|
| +0 | u32 relation code. The codes use the constraint taxonomy of the sketch-marker type codes. |
| +4 | `02 00` |
| +6 | u16 row flag, `0` or `1` |
| +8 | `00 00 fe ff 00 00` |
| +14 | the operand handle cells |

The kind of an operand is the class of its handle tag: `sgPointHandle`, `sgLineHandle`, or `sgArcHandle`. The u16 in the cell is the slot of the operand in the point, line, or arc array of the same block. The solved planar geometry of a flag-`0` row satisfies the relation of its code. An offset-edge row (`16`) between two local operands has two parallel lines or two concentric arcs. A patterned row (`57`) has two lines of equal length or two arcs of equal radius. The meaning of flag `1` is open.

A block's relation rows follow its last record, in any array, and continue to the next sketch-marker record of the lane. A flag-`0` row of codes `4..9`, `11..14` and `25..28` holds a typed neutral constraint when each operand names an entity or locus of the sketch and the row's geometry satisfies the constraint. A point operand names the start, end, or center of a curve that names the point's slot, when that locus lies at the point record's coordinates; otherwise it names the point entity. Tangency between two lines and symmetry of two lines are not typed: SolidWorks holds a symmetric-lines relation on the line carriers, not on their end points. Each other row of a known sketch holds a native constraint `sldprt:sketch-relation:<code>`. The native constraint keeps the row flag and, for each operand, the kind, the slot, the class tag, and the marker reference; an operand that does not resolve has the suffix `:unresolved`. The constraint of a row has the identifier `sldprt:model:sketch-constraint#relation-row:<lane>:<offset>` and no native reference. A row that does not identify one sketch has no constraint.

Within one operand-kind sequence, the bytes that follow a row's handle cells have the same form for every typed code: 28 bytes after one line operand, 68 bytes after two operands.

Ellipse-angle codes `33`, `34`, and `35` constrain a bounded ellipse's positive parameter sweep to π/2, π, and 3π/2 radians. The sweep is `(end − start) mod 2π`; a nonzero whole-turn difference represents 2π. The relation is invalid on a full ellipse or another geometry family.

A named scalar begins with `04 80 ff fe ff`, followed by a u8 UTF-16 code-unit count, that many UTF-16LE code units, a scalar header, and a value cell. A length, angle, or scaler cell holds a finite little-endian f64; a count cell holds an i32 as described below. The primary and legacy layouts use the 22-byte header `00 00 00 00 00 00 00 40 ff ff ff ff 00 00 00 00 ff fe ff 00 00 00`. Scalar trailer offsets are relative to the byte immediately after the f64. Trailer +3 stores the little-endian u32 scalar object identifier of a parameter with no tolerance (§2.3). In the primary layout trailer +24 stores `00 00 00 02 00`, trailer +29 stores role `0` for driving or `1` for display, and operand cells begin at trailer +35. In the legacy layout trailer +24 stores `0f 00 00 00 02 00`, trailer +30 stores the same role, and operand cells begin at trailer +36. These operand cells repeat every 12 bytes. Each cell stores its little-endian u16 tag at +0, its u16 marker address at +2, `ff ff ff ff` at +4, and four zero bytes at +8. The compact layout uses the 18-byte header `00 00 00 00 00 00 00 40 ff ff ff ff 00 00 00 00 00 00`; trailer +21 stores `01 00 00 00 02 00`, trailer +27 stores the same role, and two adjacent eight-byte operand cells begin at trailer +35. Each compact cell stores its tag and marker address at +0 and +2 and `ff ff ff ff` at +4. A value-only scalar uses the 14-byte header `00 00 00 00 00 00 00 40 ff ff ff ff 00 00`; its trailer does not assign a driving or display role or carry relation operands. The name length therefore moves the value and every trailer field together. An `moIntegerParameter_c` scalar stores a little-endian i32 value in four bytes in place of the f64, after the 22-byte, 18-byte or 14-byte header, and its trailer begins immediately after those four bytes. The value is a count. Trailer +0 through +2 are zero (the zero byte and the null tolerance pointer of §2.3) and trailer +3 is the nonzero scalar object identifier, which is below 2^24. The value cell is a four-byte i32 exactly when such a trailer occurs at value +4 and does not occur at value +8. An f64 cell whose trailer instead begins with a zero byte and a class token or class declaration does not satisfy the bound at value +4, because the token's high-bit byte is the identifier's high byte. A repeated class token can carry an integer scalar, so the trailer, not a class declaration, establishes the cell width. A part writes all of its named scalars with one header width; another 22-byte header is the 14-byte value-only header and eight zero bytes (open item DI-89). In a part that writes the 18-byte header, a value-only scalar also begins with that header: four zero bytes follow the 14-byte value-only header, the f64 begins at the 18-byte header's end, and the trailer begins after the f64. That trailer opens with three zero bytes and the scalar object identifier, or with a zero byte and a class token or class declaration (open item DI-90). Trailer +21 of the first form can store the compact layout's `01 00 00 00 02 00` with the role at trailer +27 (the shifted value-only scalar record below), or `xx 00 00 00 02 00` with another first byte and `0` or `1` at trailer +27; other trailers of this form hold `01 00 00 00 03 00` or an f64 at trailer +21, zero bytes from trailer +7 on, or a small u32 at trailer +11 (open item DI-79).

When a 12-byte operand cell introduces a lane-local class token, the defining class declaration begins at cell +12. Every reference cell with that tag in the same lane uses the declared class. The declaration is unambiguous only when the tag introduces exactly one class.

A named scalar is the value of a parameter object. The object's class precedes the scalar's name record, as a class declaration that ends at the name record or as a class token in the two bytes before it, and states the value's unit: `moLengthParameter_c` metres, `moAngleParameter_c` radians, `moIntegerParameter_c` a count in an i32 cell, and `moScalerParameter_c` a plain real. The scalar of a sketch dimension is preceded by its relation object: the relation class, a little-endian u32 `0`, and then the parameter class. In the token form this is an 8-byte prefix: the relation class token at prefix +0, a zero u32 at prefix +2, and the parameter class token at prefix +6. The relation classes of sketch dimensions include `sgPntPntDist`, `sgLLDist`, `sgPntLineDist`, `sgPntPntHorDist`, `sgPntPntVertDist`, `sgPntLineHorDist`, `sgPntLineVertDist`, `sgOffsetDim`, `sgSkOffsetDim`, `sgPoint3DPlaneDist`, `sg3DPlane3DPlaneDist` and `sgCircleDim` (lengths), `sgAnglDim` and `sgValG3Dim` (angles), and `sgCircularPattCntDim` and `sgLinearPattCntDim` (counts). `sgArcLenDist`, `sgBsOrdHDim` and `sgBsOrdVDim` also take the relation slot. The relation class states the parameter's class: the parameter of a length relation is a `moLengthParameter_c`, of an angle relation a `moAngleParameter_c`, and of a count relation a `moIntegerParameter_c`. A relation class can instead be declared in place; its declaration then ends at prefix +2, where the relation class token would end, and the zero u32 and the parameter class token follow it at the same offsets. The relation's kind is then one statement of the class of the parameter class token that follows the declaration, beside the class the map holds at the token's index (§2.2) and the class the lane's parameter-class declarations give the token (below). None of the three takes precedence over another.

Class tokens ascend in the order in which their classes are declared in the stream, and each token follows its class's declaration (§2.2). In a lane whose stream opens with the map count at which `Config-N` ends (§2.2), the lane's own tokens are those at or above that count, and a token below it names the class `Config-N` holds at that index. A compound-file lane continues the `Config-N` map without stating that count (open item EV-05). The lane's own parameter-class tokens of its driving and display scalars, in ascending order, map onto the lane's parameter-class declarations, in stream order, with each token first used after its declaration. A token to which every such mapping gives the same class has that class. The lane's own relation-class tokens of the driving and display scalars of its sketches, together with these parameter-class tokens, map in the same way onto the lane's declarations of the classes that take the relation slot and of the parameter classes, each token onto a class of its own slot, and a relation-class token to which every such mapping gives the same declaration names that declaration's class.

The instance operand list is the first scalar record's complete ordered operand-cell list. Tag `d6 80` uses a zero-based ordinal within its marker family, ordered by marker byte offset in the owning feature object. In a compact profile, its marker family is the feature-owned coordinate-bearing point and constrained-point roster; coordinate-bearing line-or-circle and arc handles do not occupy `d6 80` slots. Tag `e1 80` uses that compatible-family ordinal after its object-index and identifier rules. Circular-dimension tag `fe 83` uses a zero-based curve-handle ordinal. Circular-dimension tags `b6 8a`, `9d 92`, and `69 bd` use a zero-based point or constrained-point ordinal. Tags `7b 83`, `86 83`, `cb 8d`, and `da 8d` first use a feature-local marker identifier qualified by the tag's marker family. For `e1 80` and `86 83`, a unique compatible marker with the same feature-local object index takes precedence over trailer-identifier and ordinal fallback. When no identifier or object-index match selects a marker in the qualified family, the same value is a zero-based ordinal within the compatible marker family in byte order. Multiple identifier matches remain unresolved. Tags `7c bc` and `87 bc` use the precedence defined below.

A `d6 80` point ordinal beyond its applicable ordinal sequence addresses the relation handle with that feature-local identifier. The transitive closure of its local links selects one point or constrained-point terminal. If that terminal is already selected by the paired operand, the uniquely remaining compatible point terminal in the feature object is selected. Multiple unclaimed terminals remain unresolved.

When a qualified curve operand identifier or object-index address selects no coordinate-bearing curve handle, a reference-bearing marker with that address selects the unique line, circle, or arc handle among its resolved local links. A relation marker supplies that line handle only when its two forward links resolve to distinct coordinate-bearing point or constrained-point markers. This indirection precedes compatible-family ordinal fallback. Zero linked curve handles continue to ordinal fallback; multiple linked curve handles remain unresolved.

Operand-cell tags `d6 80`, `cc 80`, `b6 8a`, `cb 8d`, `9d 92`, and `69 bd` address point loci. Tags `7b 83` and `7c bc` address point-qualified geometry handles. Tags `e1 80`, `86 83`, `fe 83`, `da 8d`, and `87 bc` address line-or-circle handles. Tags `cc 80`, `fe 83`, `b6 8a`, `9d 92`, and `69 bd` are used by circular dimensions.

A two-cell dimensional relation scalar whose cells are native tags outside a fixed family signature is a family-scoped pair. The relation family and operand position define each cell's point or curve role; the tag has no global marker-kind meaning. A point role selects a finite point or constrained-point marker, and a curve role selects a finite line-or-circle or arc marker. Address and identifier matches precede the feature-local compatible-marker ordinal. When an explicit reference does not supply the required role, the operand may use the complete finite point roster for a point role or the solver-line roster for a curve role. Coincident point and endpoint representations count as one physical point in this complete-roster join and use the canonical shared-coordinate locus. A typed relation requires exactly one ordered geometry match at the scalar's length or angle; zero or multiple matches retain the native relation and its ordered operand cells.

For a family-scoped angular curve role, a solver-line pair is an unoriented line carrier. If `theta` is the endpoint-direction angle in `[0, pi]`, its angular witness is `min(theta, pi - theta)`. This rule applies only to the solver-line carrier; a resolved profile line keeps its stored endpoint direction.

An `sgCircleDim` operand-cell tag `4c 81` addresses the unique finite point or constrained-point marker with the same feature-local object index. This form does not use the marker's local identifier or a compatible-family ordinal.

A point operand projects to a typed sketch constraint only when its marker identifies exactly one profile locus. A coordinate shared by multiple profile loci does not select one by ordering. A referenced coordinate-bearing point handle remains a distinct point locus when its coordinate coincides with profile geometry.

When exactly one operand of a horizontal-points or vertical-points relation identifies a profile locus, the other operand identifies the sole distinct locus in the complete owning sketch with the same vertical or horizontal coordinate, respectively. Zero or multiple aligned loci leave the relation unresolved.

A circular dimension whose operand marker does not identify a profile locus selects the unique circle or circular arc in the owning sketch whose solved radius equals the radius parameter or half the diameter parameter. Zero or multiple radius matches leave the relation native.

A repeated circular-dimension run selects every circle or circular arc in the owning sketch whose solved radius equals the run's reference radius. The candidate population has at least two members and no more members than the run has scalar records. A population that fails either bound leaves the relation native.

A unique profile-derived coordinate transform supersedes placement-derived projection. When multiple profile-compatible transforms remain, an axis-aligned placement selects the transforms with its signed axis permutation while retaining the profile-derived translation. When no profile transform exists and the sketch normal, u-axis, and `normal × u` axis are each parallel to distinct world axes, the marker coordinate pair supplies the two ascending world-coordinate components other than the normal axis. The signed axis permutation and sketch origin supply the fallback sketch coordinates.

A circular dimension with one point, constrained-point, or line-or-circle handle operand and one length parameter with radius or diameter display measures a circle or circular arc of its sketch. Its handle marker is the measured curve's center or a point of that curve: an end of an arc, or a point on a circle at the dimension's radius from its center (open item DI-83). In the two-operand circular form, the second operand's marker is the center and the first is the display handle. The marker coordinate maps into the sketch through a unique feature-input-to-sketch coordinate transform. Multiple equally scoring transforms are equivalent when they produce the same multiset of centers and radii for every circular dimension owned by the feature; the canonical transform orders axis swap, axis signs, then translation. The relation record holds the dimension value and its operands, and the sketch's curve records hold the measured curve where the sketch stores it.

A point or constrained-point marker addressed by a sketch relation and absent from selected-profile geometry carries a construction point when principal-plane placement supplies its sketch coordinate or every admissible signed-axis transform maps it to the same sketch coordinate. The point handle remains a distinct construction locus when its coordinate is occupied by a profile endpoint, curve center, or point.

When a circular-dimension operand with tag `83fe` has no explicit line-or-circle marker, the feature's non-origin coordinate point markers form ordered center/radial-point pairs. The operand index addresses the pair ordinal. The pair is accepted only when its Euclidean radius equals the driving radius or half the driving diameter.

When an `sgCircleDim` operand has tag `6e 83`, no explicit marker, and a lane-local `sgEntHandle` reference, the owning feature's finite point and constrained-point markers form an even ordered roster. Each adjacent pair is a center/radial pair: the center has a nonzero local identifier, the radial marker's object index equals that center identifier, and the radial marker has a nonzero local identifier. The operand's entity index selects the pair ordinal. Every roster pair must satisfy these joins, and the selected pair's distance must equal the driving radius or half the driving diameter.

When an `sgCircleDim` operand has tag `d4 80` or `d5 80`, its explicit marker must be a finite point or constrained-point marker in the unique lane declared by the operand's `sgEntHandle` reference. The marker's local identifier equals the operand address, and the marker coordinate is the circle center. These tags use that identity directly; adjacent point-pair and radius-only carrier searches do not apply.

For any other native `sgCircleDim` tag except `4c 81`, an explicit `sgEntHandle` marker reference may supply the center only after no declared pair, child, geometry-locus, or unique circular-witness carrier resolves. The reference must resolve to a finite same-feature point or constrained-point marker in the unique declaring lane, and its local identifier must equal the operand address. A point that is the radial member of a declared pair cannot supply this fallback center. Its coordinate is the circle center. An invalid or ambiguous identity leaves the relation native.

An `sgCircleDim` operand that selects an arc marker carries a bounded arc when inline center, start, and end coordinates or exactly two endpoint markers provide finite distinct endpoints with equal nonzero radius equal to the driving radius. When neither endpoint form resolves, the arc marker carries a full circle only when exactly one later point or constrained-point marker owned by the same feature has finite distance equal to the driving radius. A missing, repeated, or inconsistent radial witness leaves the relation native. A relation or native operand handle uses the unique duplicated-link distance relation and its following radial point to select the same arc center; the radius must equal the driving radius.

A coordinate-less `line_or_circle` marker before a declared `sgEntHandle` operand identifies an arc carrier when it has exactly two identical links to one earlier same-feature `Arc` marker. Both links must carry the arc marker's local identifier, and the target arc must pass the inline-endpoint or unique-later-radial-witness test above. Exactly one such linked arc carrier is required; a missing, mismatched, or repeated carrier leaves the relation native.

An `sgCircleDim` operand whose lane-local token declares `sgEntHandle`, except tag `4c 81`, uses two adjacent markers in the feature's coordinate-bearing point, constrained-point, line-or-circle, and arc roster. The first marker identifies the circular carrier's center. The ordinary linked form requires the second marker to be a point or constrained point, the center's nonzero local identifier to equal the second marker's object index, and the second marker's local identifier to be absent or zero. The indexed point form has the same center-to-object join but requires the second point or constrained-point marker's local identifier to be nonzero. Their finite nonzero distance equals the driving radius or half the driving diameter. Exactly one matching linked pair defines the circular carrier; zero or multiple pairs leave the relation native. When no linked pair exists, exactly one admissible circular marker defines the carrier. A line-or-circle requires exactly one later point or constrained-point marker at the driving radius. An arc uses its bounded endpoints when they define the driving radius; when no endpoints resolve, it requires exactly one later point or constrained-point marker at that radius. Missing, repeated, or conflicting carriers leave the relation native.

The slot-handle circular form is separate from the adjacent point-pair forms. Its slot identity and selected-center identity must both be carried by the two exact `sgSlotHandle` cells; a radius or coordinate coincidence cannot substitute for either identity.

The wide child form declares `sgArcHandle` or `sgLineHandle` after the radial point and before the next feature marker. `sgArcHandle` declares the preceding arc-plus-point pair; `sgLineHandle` declares the preceding line-or-circle-plus-point pair. The pair is valid only when its finite center-to-point distance equals the driving radius or half the driving diameter. A declared child pair takes precedence over radius-only carrier search; multiple declared pairs or a mismatched radius leave the relation native.

A uniquely enclosed planar B-rep belongs to that sketch only when it contains every circle or arc defined by an `sgEntHandle` operand at the same transformed center and radius. A B-rep that omits any such circular carrier is the sketch's planar support geometry. Its faces, profile entities, and derived endpoint constraints are not neutral sketch records.

An explicit point center binds a circular dimension to an existing same-sketch circle or arc only when exactly one point entity has that marker as its native reference and exactly one circular entity has the same quantized center and driving radius. Multiple center points or circular entities leave the relation native.

When profile loci do not determine the feature-input coordinate transform, cylindrical surface carriers normal to the sketch plane provide circle-center anchors. The cylinder axis origin projects into sketch coordinates along the sketch `u` axis and `normal × u` axis. A cylinder is compatible with a circular dimension when its radius equals the driving radius or half the driving diameter. A signed-axis transform qualifies only when it maps every dimensioned center to a distinct compatible projected cylinder center. Multiple qualifying transforms are equivalent only when they produce the same complete multiset of centers and radii.

A non-coordinate marker with type code `12` is a midpoint relation. It has exactly two linked markers: one point or constrained-point marker and one line, circle, or arc marker. Link order is not significant. Each linked marker must identify exactly one profile locus; the point locus is constrained to the midpoint of the entity owning the other locus.

Non-coordinate marker codes `18`, `19`, and `20` constrain one resolved circular-arc entity to positive angles π/2, π, and 3π/2 radians respectively. The relation remains native unless all linked loci identify the same single profile entity.

A feature-input class declaration is `ff ff 01 00`, a little-endian u16 byte length, and an ASCII class name. When the following record begins at declaration offset `+ 6 + length`, that record is an instance of the declared class. A feature-name record begins with the lane's u16 name-class token, `ff fe ff`, a u8 UTF-16 code-unit count, and the UTF-16LE name. The token has its high bit set and is established by the lane's first name record: the first class declaration directly followed by the token and the `ff fe ff` prefix. Every feature-name record in the lane repeats the same token. The little-endian u32 at eight bytes after the name is the feature object ID. It equals the corresponding Keywords feature `id` and binds the records independently of the display name. When a Keywords feature omits that ID, one exact feature name and one directly declared class bind the feature-input object; a repeated name or class leaves it unbound.

An `moRefPoint_c` feature-input object stores its solved model-space position relative to the byte after its UTF-16LE feature name. At name-end +0, the object header is `00 00 00 00 00 00 00 c0`; name-end +8 stores the feature object ID as u32 LE; and name-end +12 stores four zero bytes. At name-end +227 or +243, sixteen zero bytes precede the position. At name-end +243 or +259, three finite f64 LE values store xyz in metres. At name-end +267 or +283, a u16 LE construction form is `4` or `5`. At name-end +269 or +285, eight zero bytes terminate the solved-position cache. The short solved-point layout ends at name-end +277. The long solved-point layout ends at name-end +293. Exactly one complete layout within the feature object supplies the datum point. Multiple layouts are equivalent only when they store the same position.

An `moCoordSys_c` feature-input object with a component-point origin and two line-axis references stores one solved X/Y coordinate frame. The 151-byte component-point record begins with family byte `2d` or `2f` and suffix `80 02 00 00 00 00 00 00 00`, followed by 35 zero bytes, sixteen `ff` bytes, and eight zero bytes. Record +69 stores a nonzero u32 LE source ID, +73 stores a nonzero non-sentinel u32 LE source stamp, +77 stores u16 zero, +79 stores u16 `1`, +81 stores six zero bytes, +87 stores a nonzero u32 LE object ID, and +91 stores twelve zero bytes. Record +103 stores `c7 cf ff ff c7 cf ff ff`, +111 stores u32 zero, +115 stores a nonzero non-sentinel u32 LE generation word, and +119 stores eight zero bytes. Three finite f64 LE values at +127, +135, and +143 store the solved origin in metres.

The extended component-point record is 165 bytes and has the same prefix through the source stamp at +73. Record +77 stores a nonzero non-sentinel u32 reference ID, +81 stores `ff ff ff ff`, +85 stores u32 zero, +89 stores a positive non-sentinel u32 reference count, +93 stores u32 `1`, +97 stores u32 zero, +101 stores a nonzero u32 object ID, and +105 stores twelve zero bytes. Record +117 stores `c7 cf ff ff c7 cf ff ff`, +125 stores u32 zero, +129 stores the shared nonzero non-sentinel generation word, and +133 stores eight zero bytes. Three finite f64 LE values at +141, +149, and +157 store the solved origin in metres.

A component-path point record has the same 69-byte prefix and nonzero source ID as the fixed component-point records. Record +73 stores seven `ff` bytes. Record +80 stores a positive u32 LE path-entry count, +84 stores a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, +88 stores four zero bytes, +92 stores the duplicated compact component marker, and +108 stores two zero bytes. The counted typed component path starts at +110 and uses the compact component-path entry and separator grammar. An optional terminal null slot `ff ff ff ff 00 00 00 00` follows the path. Relative to the byte after the path or optional null slot, fourteen zero bytes, u32 LE `1`, four zero bytes, a nonzero non-sentinel u32 LE object ID, and twelve zero bytes precede the solved suffix. The 48-byte solved suffix stores `c7 cf ff ff c7 cf ff ff`, u32 zero, the shared nonzero non-sentinel generation word, eight zero bytes, and three finite f64 LE origin coordinates in metres. The component path must have one complete interpretation.

A component-point origin without line-axis references uses an ordinal-axis tail. Two distinct u16 LE values at tail +0 and +2 are in the range `1..3` and select the ordered X and Y axes from the global X, Y, and Z basis. Tail +4 stores 23 zero bytes. The f64 LE value at tail +27 repeats the component-point origin Z coordinate in metres. One or two nonzero u16 LE tokens terminate the feature object. The selected X and Y axes and their cross product form the solved frame.

A two-point coordinate frame contains exactly two extended component-point records with one generation word. The 14-byte separator between the records stores u16 LE values `2`, `1`, and `0`, a nonzero u16 token, u16 `1`, and two nonzero u16 tokens. A 94-byte solved tail follows the second record. Tail +0 and +8 repeat the first point's Y and Z coordinates in metres. A unit X direction occupies tail +16 through +39. Byte +40 is zero, and the same direction is repeated at unaligned f64 offsets +41, +49, and +57. Tail +65 stores three zero bytes. Three f64 LE values at +68 store the complete first point, and tail +92 stores a nonzero u16 token. The first point is the frame origin. The perpendicular component of the vector from the first point to the second point supplies Y. The two points must not differ only along X. The cross product `X × Y` supplies Z.

An endpoint-path origin is used only when the coordinate-system object contains no fixed or component-path point origin. Its record begins with `2f 80 02 00 00 00 40 00 00 75 00 00 00 75 00 00 00`, followed by 28 zero bytes, sixteen `ff` bytes, and eight zero bytes. Record +69 stores a nonzero non-sentinel u32 LE selector, +73 stores seven zero bytes, +80 stores a positive u32 LE path-entry count, +84 stores a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, +88 stores a nonzero non-sentinel u32 LE token, +92 stores the duplicated compact component marker, and +108 stores two zero bytes. The counted component path starts at +110. A required null slot `ff ff ff ff 00 00 00 00` follows the path. Relative to the byte after that slot, 70 zero bytes, u32 LE `1`, four zero bytes, a nonzero non-sentinel u32 LE object ID, and twelve zero bytes precede the 48-byte solved suffix. The solved suffix uses the component-path point handles, generation, zero padding, and finite origin-coordinate layout. A coordinate-system object can contain auxiliary endpoint-path records; they do not compete with a fixed or component-path point origin.

Each line-axis record is 113 bytes. Record +0 stores `c7 cf ff ff c7 cf ff ff`, +8 stores u32 zero, +12 stores the same generation word as the component-point record, and +16 stores sixteen zero bytes. Record +32 stores a positive finite f64 carrier scalar. Three finite f64 LE values at +40 store a point on the selected line. Three f64 LE values at +64 store a unit direction. Byte +88 is zero. The same direction is repeated as three f64 LE values at +89. The first line-axis record is the X direction reference and the second is the Y direction reference.

The 29 bytes immediately after the second line-axis record complete a two-axis frame. A one-axis frame stores the same tail immediately after its sole line-axis record or after two zero bytes. Bytes +0, +1, and +2 are Boolean X, Y, and Z direction-reversal flags. The complete X/Y forms have a zero Z flag. Three finite f64 LE values at +3 store the origin in metres and equal the component-point origin. The final u16 token is nonzero. The X and Y flags reverse their corresponding directions. In the two-axis form, the solved X axis is the normalized first reference. The solved Y axis is the normalized component of the second reference perpendicular to X. The two references must not be parallel. In the one-axis form, the solved X axis is the normalized line direction. The vector from the component-point origin to the line point supplies Y after removal of its X component. The line must not contain the origin. The solved Z axis is `X × Y`. Exactly one component-point record and either one or two ordered line-axis records with one common generation word supply a solved frame. Distinct frames in configuration lanes leave the coordinate system unresolved.

A repeated class instance stores a little-endian u16 class token immediately before its feature-name marker. The token is scoped to the `ResolvedFeatures` lane. Repeated instances with the same token have the same declared class.

A sketch-input entity starts with the prefix `ff ff 1f 00 03`, `ff ff 07 00 01`, or `ff ff 1f 00 01`. Each prefix is followed by eight `ff` bytes and the little-endian f32 `-1.0`; each stores the kind at marker +17, the geometry/display role at marker +23, and the state value at marker +48. A model-space point with geometry role `05 00 01 00` and profile role u16 `1` stores marker `0e 00` followed by three finite little-endian f64 xyz coordinates in metres. The `ff ff 1f 00 03` kind-`0` layout places the marker at +56 and coordinates at +58; its kind-`1` layout places them at +64 and +66. The `ff ff 07 00 01` kind-`0` layout places them at either +56 and +58 or +64 and +66. An object-indexed `ff ff 1f 00 01` kind-`0` point places them at +64 and +66. The `ff ff 1f 00 01` kind-`1` layout with geometry role `04 00 02 00` also places them at +64 and +66. In either `... 00 01` geometry-locus layout, `1e 00` is at marker +56 and the two finite little-endian f64 coordinate fields are at marker +58 and +66, in metres. In the `ff ff 1f 00 01` indexed-curve layout, a non-coordinate profile curve has role u16 `1` at marker +27, stores zero-based feature-local marker-roster indices as little-endian u16 values at marker +56 and +58, and stores little-endian u32 `1` at marker +60. A complete indexed-curve body remains non-coordinate when its first u16 endpoint index is `30` and therefore encodes `1e 00` at marker +56. The 84-byte object-indexed profile-line layout instead has kind `0`, role bytes `04 00 02 00`, profile role u16 `1`, selector bytes `00 00 80 bf 00 00 05 00` at marker +31, little-endian f64 `1.0` at marker +48, two nonzero distinct little-endian u16 feature-local point object IDs at marker +56 and +58, four zero bytes at marker +60, and little-endian f64 `-1.0` at marker +64. The next sketch-input marker starts at marker +84. In a sequence of `ff ff 1f 00 01` kind-`0` indexed profile lines with the same body, the final 84-byte record remains a line when no subsequent sketch-input marker follows it. A 92-byte `ff ff 1f 00 03` kind-`2` indexed arc with a coordinate-bearing kind-`2` center carrier stores two nonzero distinct direct feature-local point object IDs at marker +64 and +66. The unique coordinate-bearing kind-`2` marker equidistant from both points supplies the arc center. Kind `2` without that compact profile selector or a 92-byte indexed-curve trailer is the selected construction line. A connected run of at least two indexed arcs carries circular arcs when it addresses at least three distinct roster points, exactly one circle contains every addressed point, and every ordered endpoint pair has a positive counterclockwise sweep no greater than π. The shared circle supplies each arc center and radius. In the `ff ff 07 00 01` indexed-line layout, coordinate-bearing records are the same one-based point roster. A non-coordinate record with profile-curve role `1` or `2` at marker +27 stores its zero-based point-roster indices as little-endian u16 values at marker +64 and +66. Role `1` is a profile line and role `2` is the selected construction line. Marker-backed curve components form neutral profiles only when every endpoint has degree two and the component is one closed cycle; traversal direction records whether each stored endpoint pair is reversed. Role `2` curves are construction geometry and do not participate in profiles. Other marker entities are not construction geometry. A planar profile object may carry one complete reference-plane frame using the same matrix, fixed, angular, minimal, or compact frame encoding as a constructed reference plane. That frame places every coordinate-bearing entity owned by the profile object. The sole selected construction line in a revolution profile is its placed axis.

An extended-prefix kind-`0` selector-`44` indexed line has profile locus `04 00 02 00` or geometry locus `05 00 01 00`, role and state u16 values `1` at marker +27 and +29, selector bytes `00 00 80 bf 00 00 44 00` at marker +31, and f64 `1` at marker +48. Marker +56 and marker +58 store distinct zero-based indices in the feature-owned coordinate-bearing point roster. Marker +60 stores u32 `1`, and marker +64 stores f64 `-1`. Both terminal endings store zero bytes at marker +39 through +47. A continuation ending instead stores `00 00 01 00 00 00 00 00 00` at marker +39 through +47, `00 00 01 00 02 00 00 00 02 00 00 00` at marker +72 through +83, and the next sketch-input marker begins at marker +84. A counted terminal ending stores zero bytes at marker +72 through +127, a nonzero non-null u32 at marker +128, six zero bytes at marker +132 through +137, four `ff` bytes at marker +138 through +141, and two zero bytes at marker +142 through +143. A control terminal ending stores zero bytes at marker +72 through +141, `08 80` at marker +142 through +143, zero bytes at marker +144 through +153, and the control sequence `01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00` at marker +154 through +169. Each form emits a straight line between its two selected endpoints.

A compact legacy code-`2` profile point is a 132-byte record with eight `ff` bytes at marker +5, native code u32 `2` at marker +13, zero bytes at marker +17 through +18, profile locus `04 00 02 00`, role u16 `1`, zero bytes at marker +25 through +30, selector bytes `04 00 00 00 00 00 00 00 00 00 00` at marker +31, coordinate tag `1e 00` at marker +42, and finite f64 coordinates at marker +44 and +52 in metres. Marker +60 through +61 are zero, marker +62 stores u16 `4`, and two homogeneous eight-byte operand cells begin at marker +64 and +72. The cells have one common selector kind, distinct non-sentinel u16 identifiers, and four `ff` bytes. Marker +80 stores `00 00 fe ff ff ff`, marker +86 through +119 are zero, marker +120 stores u32 `2`, marker +124 through +127 are zero, and marker +128 stores the non-null feature-local object identifier. The next sketch marker begins at marker +132. This record emits a point and contributes its coordinate to the raw coordinate roster.

An embedded compact legacy geometry handle is a 120-byte record with eight `ff` bytes at marker +5, native code u32 `0`, zero bytes at marker +17 through +18, geometry locus `05 00 01 00`, role u16 `1`, zero bytes at marker +25 through +30, selector bytes `05 00 00 00 00 00 00 00 00 00 00` at marker +31, coordinate tag `1e 00` at marker +42, and finite f64 coordinates at marker +44 and +52 in metres. Its u32 state at marker +60 is zero or nonzero and non-null, marker +64 through +69 are zero, marker +70 stores i32 `-1`, marker +74 through +115 are zero, and marker +116 stores a non-null feature-local identity. The next sketch marker begins at marker +120. This record contributes its coordinate to the raw coordinate roster and emits no sketch entity.

A terminal compact legacy diameter-circle record has kind u32 `1`, geometry locus `04 00 02 00`, profile role u16 `1`, state u16 `1`, selector bytes `04 00 00 00 00 00 00 00 00 00 00` at marker +31, a zero-based radial-roster ordinal at marker +42, u16 `0` at marker +44, u32 `1` at marker +46, and f64 `-1.0` at marker +50. Bytes +17 through +18 are zero, and bytes +27 through +30 are zero. Bytes +58 through +101 are zero, u16 `3` is at marker +102, and the terminal class declaration is `ff ff 01 00`, u16 length `11`, and class name `sgCircleDim` at marker +110. The first coordinate-bearing marker in the feature-owned raw coordinate roster is the center; the ordinal at marker +42 selects the radial marker from that same roster, including coordinate-bearing geometry handles that do not emit sketch entities. The finite nonzero center-to-radial distance is the circle radius.

An `moCosmeticThread_c` or `moDerivedCosmeticThread_c` feature is a non-geometric thread annotation. Its diameter-displayed `D2` length scalar is the nominal thread diameter. A `D1` length scalar selects blind termination and stores the axial blind length; omission of `D1` selects through termination. Both scalar payloads use native meters. The `D2` scalar object identifier is one less than the thread feature object identifier. Its following child tail begins after the scalar value and ends before the next scalar value or feature-name record. An `moCylinderRef_w` child in either the thread feature object or that scalar child tail carries the attached cylindrical face. Its body starts with its class token, a nested class token, `02 00 00 00`, a selector byte `00` or `40`, and two zero bytes. The component-path marker starts 46, 62, 66, 70, 90, 94, 102, 106, or 110 bytes after the body. A direct class declaration ends 21 bytes before the body, placing the marker 67, 83, 87, 91, 111, 115, 123, 127, or 131 bytes after the declaration. The marker has a positive little-endian u32 slot count at −12, a component-vector selector whose byte 1 is `02` or `03`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero at −8, and two zero bytes after its duplicated 16-byte identity. The first ordered typed component is the attached face; subsequent typed components retain its owning path. A marker whose slots use persistent object tokens instead of typed component entries still identifies the cylinder-reference operand. Multiple structurally complete cylinder-reference bodies in the same thread object are repeated carriers of that operand. When none of their markers has a decodable component path, exactly one B-rep cylindrical face is the attached face; zero or multiple cylindrical faces leave it unresolved. When the cylinder-reference child is absent, exactly one B-rep cylindrical face whose radius is half the nominal diameter is the attached face; zero or multiple matching faces leave it unresolved.

A `moCompEdge_c` child in a cosmetic-thread object is an alternate attached-face carrier. A declared class or a lane-scoped repeated class token opens the carrier. The carrier body either carries a compact edge-selection vector directly or begins a fixed component-edge wrapper prefix of 17 bytes: an inner high-bit u16 class token at body +0, byte `02` at +2, zero bytes at +3..+8, and equal nonzero little-endian u32 component counts at +9 and +13. The wrapper body carries an immediate `moEdgeRef_c` child whose body carries the compact edge-selection vector. A repeated `moEdgeRef_c` child body begins with `01 00 00 00 00 00 00 00`. A declared carrier interval ends at the next class declaration in the thread object. A repeated carrier interval ends at the next feature-name record. Exactly one complete compact edge-selection vector in the selected carrier interval supplies the thread surface selection; its first typed component is the generated face identity and the remaining components preserve the owning path. Component-edge carriers are considered only when neither an `moCylinderRef_w` nor an `moCompFace_c` carrier produces a candidate. Multiple complete vectors or conflicting parses leave the thread face unresolved.

When `D2` is absent, a surface selection owned by the thread supplies the nominal diameter only when it identifies one threaded-hole producer; that producer's major thread diameter is the inherited `D2` value, and differing producer diameters leave `D2` unresolved.

An `moCompFace_c` body starts with its class token and `02 00 00 00`. A following `00 00` flag places its component-path marker 68 or 92 bytes after the body start. A compact full-round fillet face carrier uses the fixed zero-flag prefix with its component-path marker 64 bytes after the body start and a zero marker tail at `+80..+81`. A `40 00` flag places the marker 100 bytes after the body start in a face-supported reference-plane body and 68 bytes after the body start in an operation face carrier. An operation `moCompFace_c` body with `40 00` flags has its component-path marker at `+68` and a zero marker tail at `+84..+85`; in this carrier, `40 00` flags at `+6..+7` and component-path marker 68 bytes after the body start. `moCylinderRef_w` uses a zero-flag layout.

A zero-flag face-supported reference-plane body may contain a nested `moFaceRef_c` class declaration before its component path. When that declaration is present, the component-path marker begins 84 bytes after the `moCompFace_c` body start. The nested declaration occupies the interval before that marker. Relative to the `moCompFace_c` body, this fixed prefix has the class token at `+0`, u32 `2` at `+2`, zero flags at `+6`, the nested declaration region at `+8..+83`, the component marker at `+84`, and a zero marker tail at `+100..+101`; the variable path follows. The marker uses the same counted component-path grammar and identifies the supporting face.

The legacy face-alias body used by an offset reference plane begins with a non-null class token and `02 00 00 00`. Bytes `+6..+41` are zero, bytes `+42..+44` are zero, bytes `+45..+60` are `ff`, and bytes `+61..+68` are zero. The u32 at `+69` is `2`; `+73` holds a nonzero four-byte type identity; bytes `+77..+90` are `00 00 03 00 00 00 01 00 00 00 00 00 00 00`. The u32 at `+91` identifies the native object that owns the selected face. Bytes `+95..+98` are zero, the u32 at `+99` is `3`, bytes `+103..+106` are zero, and two `c7 cf ff ff` handles terminate the record. When the owner is a projected feature, its component-face selection is the support face. The CADIR native name (v11 §5.9) of the alias reference is the integer name `[identity, owner]`: the u32 type identity at `+73` and the u32 owner identifier at `+91`.

The sketch-surface component-path variant stores u32 count `5`, a component-vector selector whose byte 1 is `03`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, four opaque bytes, the component-path marker, and two zero bytes. The count includes two implicit root slots; three 20-byte heterogeneous component entries follow. A two-byte zero alignment word may precede the third entry. A selector whose byte 1 is `02` uses a nonzero selector in the four bytes before the marker and terminates the entries with an ownership trailer. The trailer contains u32 `1`, one zero u32, one nonzero owner u32, and three zero u32 words. It is preceded by 8 or 20 zero bytes, or by one nonzero u32 and 8 zero bytes.

A `Fillet_c` object with exactly three compact full-round face carriers uses those carriers in center, first-side, and second-side order. Each carrier has the role-03 component-vector selector and a counted component path. Other role-03 carrier counts do not identify a full-round fillet.

A compact `moDeleteBody_c` object ends with a little-endian u32 schema word `11000`, two zero u32 words, a u32 selection count, that many ordered u32 regeneration-input-local body identifiers, the sentinel `ff ff ff ff`, and three zero u32 words. The object ends after those zero words or one additional zero u32 word. The ordered identifiers are the persistent body selection consumed by the delete/keep operation. When another instance of the same declared class follows, its lane-scoped u16 repeated-class token lies between the selection terminator and the next feature-name marker.

The lane-scoped u16 token immediately following the sole `moDeleteBodyData_c` class declaration opens each body-state record owned by a compact delete/keep object. The token is followed by `2b 80 02 00 00 00 00 00 00`, the feature-local u32 body identifier twice, 28 zero bytes, 16 `ff` bytes, and 20 zero bytes. Body-state records precede the selection vector and retain their ordered local identifiers independently of the selected identifier list. The retained roster equals the ordered records between the owning feature-name record and its selection vector. The state roster is not a retention-mode discriminator.

A `moCompEdge_c` child carries an ordered compact edge-selection vector. The vector framing is complete without a corresponding class declaration. The vector marker is `7d c3 94 25 ad 49 b2 54 7d c3 94 25 ad 49 b2 54`. A little-endian u32 count occurs at marker −12, marker −8 stores a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, and two zero bytes follow the marker. An entry-form vector contains count typed entries. A compact entry contains a four-byte instance cell, a 12-byte type signature, and a little-endian u32 feature-local identifier. An intermediate traversal entry may omit the identifier and end after its type signature; its absent path position is retained as `_`. A wide entry inserts one zero u32 after the type signature and stores the feature-local identifier at entry offset +20, for a total entry length of 24 bytes. Wide vectors use the same width for every entry. Type signatures may be uniform or heterogeneous. Consecutive entries are adjacent or separated by four zero bytes, four `ff` bytes, eight or 12 zero bytes, `ff ff ff ff 00 00 00 00`, or `ff ff ff ff 01 00 00 00`. An eight-byte ordinal separator stores a nonzero, non-`ff` little-endian u32 path ordinal followed by a zero u32. An eight-byte state separator stores a zero u32 followed by a nonzero, non-`ff` little-endian u32 state. A four-byte root separator stores a non-null high-bit u16 token followed by `01 00`. The count may instead cover one terminal feature-reference cell following `count − 1` entries. That 36-byte cell begins `01 00 00 00 00 00 00 00 4a 80 00 00`, carries a nonzero class token, `37 00`, a nonzero little-endian u32 feature source identifier, a nonzero four-byte type identity, and 12 zero bytes. A compact-ID vector instead contains count nonzero little-endian u16 path identifiers. It is terminated by either 16 zero bytes and `ff fe ff`, or eight zero bytes followed immediately by the non-sentinel high-bit class token of the next object body. An entry-form vector is valid only when its width, separators, root slots, and terminal form yield one complete parse; conflicting parses remain native.

A reference-list edge vector stores a record identifier at marker −4 and begins its references after the two zero bytes at marker +16. The selector at marker −8 has byte 1 equal to `02`; byte 0 is a lane-specific subtype. Each reference contains one or more adjacent hops followed by one little-endian u32 local identifier. A hop is a non-sentinel high-bit u16 instance token, u16 zero, and a 12-byte type signature. The signature contains a four-byte prefix learned from the lane, a nonzero u32 producer object identifier, and a nonzero u32 timestamp. The prefix is constant within a lane and is not fixed across lanes; its first u16 is a non-sentinel high-bit token and its second u16 is nonzero. The producer object identifier is the native object identifier of the feature that created the referenced entity. The local identifier closes the reference because it is not followed by another valid hop signature. An `ff ff ff ff` sentinel and zero through ten zero padding bytes may separate consecutive references; the references may instead be adjacent when the next hop is structurally valid. The count at marker −12 is the reference count and frames the complete reference list. It may include one terminal null slot encoded as 16 through 18 zero bytes followed by `ff fe ff`; the preceding non-null references remain complete. Reference and hop boundaries are retained independently.

Structurally valid edge-selection vectors in a fillet or chamfer feature-object interval whose component path or terminal feature-reference cell identifies a feature preceding the consumer are the feature's input edge operands. Within one history, a positive feature object ID smaller than the consumer's positive object ID precedes it; when either object omits a positive ID, Keywords serialization order supplies the fallback. When the interval contains at least one such input-owned vector, vectors without a preceding producer are cached result references and do not belong to the selection. Multiple input-owned vectors retain stream order as one ordered native edge selection. If no vector identifies a preceding producer, every structurally valid vector remains the native selection. The first vector following a child declaration and repeated children whose body begins `2d 80 02` use the same vector grammar.

The input-edge roster of a fillet object ends before its first `moEdgeDim_c` or `moVertDim_c` child. A direct dimension child begins with `20 81 08 00`, the direct class declaration, and the lane-scoped class token. A repeated dimension child begins with `20 81 10 00`, a non-sentinel high-bit instance token, and that same class token. Component vectors inside these dimension children are radius-control references and are not fillet edge operands.

In an entry-form edge-selection vector, type-signature bytes 4 through 7 contain the native feature object ID traversed by that path entry. The ordered component identifiers form the persistent edge identity. The terminal feature-reference cell identifies the feature result owning that identity when present. Otherwise the last entry whose native object ID uniquely names a history feature identifies the owner; trailing entries may name non-feature result components. An object ID shared by multiple history features leaves the owner unresolved. The consuming fillet or chamfer depends on the ordered unique features traversed by all entries and terminal feature-reference cells.

A `moCompSurfaceBody_c` child of `moThicken_c` carries the selected surface components. Its lane-scoped class token occurs 103 bytes before the duplicated vector marker. Marker −12 is the little-endian schema word `6`; marker −8 begins with `04 02 00 00`; two zero bytes follow the marker. Entries contain a four-byte instance cell, one 12-byte type signature shared by the vector, and one little-endian u32 feature-local component identifier. Entries are adjacent or separated by one four-byte instance ordinal. The vector ends when the shared entry signature ends.

A `moCompSurfaceBody_c` child of a face or surface operation carries selected surface components in the same compact vector grammar. The vector marker is the unique duplicated marker in the bounded feature-object interval after the class body. Marker −12 is the little-endian schema word `6`; marker −8 has a lane-specific subtype byte followed by `02 00 00`; two zero bytes follow the marker. Entries contain a four-byte instance cell, one 12-byte type signature, and one little-endian u32 feature-local component identifier. Entries are adjacent or separated by one four-byte instance ordinal. The vector ends when the entry signature changes or the bounded feature-object interval ends.

An `moSurfCut_c` feature-input interval contains one target-body vector followed by one cutting-surface vector. Both vectors have selector byte 1 equal to `02` and lane-specific subtype byte 0; byte 0 does not identify the semantic role. The target vector uses the counted reference-list grammar and retains every selected body/entity path in order, including an unframed flat form. The later cutting-surface vector belongs to the `moCompSurfaceBody_c` child and uses the compact surface-component grammar. The first and second role-02 vectors in the bounded interval therefore project as the target body and cutting-surface face, respectively. The target vector's terminal producer object ID identifies the generated target feature result, and the cutting-surface vector's terminal producer object ID identifies the cutting-surface feature result. The target projects as a body selection and the cutting surface projects as a face selection. The retained/discarded-side flag is independent of both vectors and remains unresolved when no native Boolean field is present.

An `moPlanarSurface_c` feature-input interval contains exactly two defining component-path vectors. Each vector has selector bytes with a nonzero lane-specific subtype followed by `02 00 00` at marker −8 and uses the counted component-path grammar. A lineage path may encode a nonterminal hop as its 16-byte instance cell and type signature without a local identifier; the next high-bit instance cell immediately follows it. The terminal hop has the same 16-byte prefix followed by its four-byte local identifier. A path may contain repeated instance tokens in consecutive hops; every hop remains an independent lineage entry. The terminal path producer object ID and local identifier identify the defining entity. The later `moPlanarSurfIdKeeper_c` vectors use selector suffix `03 00 00` and are generated-output identity records, not defining operands.

An `moPLine_c` feature-input object containing exactly one `moPLineProject_c` class in its bounded feature-object interval is a projected split-line operation. Its splitting tool is the unique planar `moProfileFeature_c` object in the same history whose positive object ID is smaller than the split-line object ID and whose complete nonempty named dimension map equals the split-line dimension map before evaluated scalar substitution. No match or multiple matches leave the tool unresolved.

`moPLineProjIdRep_c` and `moPLineSurfIdRep_c` records carry repeated persistent target-face paths. The first typed component's type-signature object ID equals the consuming `moPLine_c` object ID. The terminal typed component's type-signature object ID identifies the earlier feature result owning the selected face, and its local identifier is that result's feature-local face ID. The records can occur outside the bounded split-line feature object and bind by the consuming object ID. Repeated paths with one terminal producer and local face ID are one target face. Distinct terminal producer and local face-ID pairs are distinct target faces in stream order. The split-line operation depends on the splitting sketch and every uniquely identified target-face producer.

`moExtrusion_c` and `moICE_c` are extrusion feature classes. `moProfileFeature_c` and `mo3DProfileFeature_c` are planar and spatial sketch feature classes. `moOriginProfileFeature_c` is the built-in model-origin tree node and carries no sketch geometry. `moCombineBodies_c` is the body-Boolean feature class. `moConstSurfRef_w`, `moEndPointRef_w`, `moGeneralCurveRef_w`, `moLineRef_w`, `moSingleFaceRef_w`, `moSolidRef_w`, `moCompReferenceCurve_c`, and `moCompSurfaceBody_c` identify reference objects rather than feature operations.

A spatial-sketch vertex record begins with `ff fe ff 06` followed by the UTF-16LE string `Vertex`. At record offset `+43`, `0e 00` identifies three little-endian f64 model-space coordinates at offsets `+45`, `+53`, and `+61`. A vertex-record run contains a positive even number of records. Each consecutive pair owns one bounded line in stored vertex order. An object-indexed marker-backed spatial point begins with `ff ff 07 00 01`, `ff ff 1f 00 01`, or `ff ff 1f 00 03`, eight `ff` bytes, little-endian f32 `-1.0`, role bytes `04 00 02 00`, and profile role u16 `1`. Its non-sentinel little-endian u32 feature-local object ID immediately precedes the marker. In the `ff ff 07 00 01` form, marker +56 contains `0e 00` and the three little-endian f64 model-space coordinates begin at marker +58. In either `ff ff 1f` form, the native kind is at marker +17, marker +48 stores f64 `1`, marker +56 through +63 are zero, marker +64 contains `0e 00`, and the coordinates begin at marker +66. A current-prefix indexed XYZ spatial point has the same fixed prefix through xyz coordinates at marker +58. A continuation-bounded point stores u16 `8` at marker +82, u16 `1` at marker +84, six zero bytes at marker +86, and `fe ff ff ff` at marker +92; its admitted native-kind/locus pairs are `(0, 04 00 02 00)`, `(0, 05 00 01 00)`, and `(1, 04 00 02 00)`, and its following marker starts at marker +158 or at marker +162 after a four-byte separator at marker +158. A terminal geometry-locus kind-0 point stores u16 `1` at marker +82, u16 `0` at marker +84, six zero bytes at marker +86, and `fe ff ff ff` at marker +92, followed by zero bytes from marker +96 through +219, `08 80` at marker +220, either ten or fourteen zero alignment bytes, and the table header `01 00 01 00`. The short alignment form has ten zero alignment bytes at marker +222 through +231 and places that header at marker +232; the long form has fourteen zero alignment bytes at marker +222 through +235 and places it at marker +236. Both forms then store u32 values `1`, `2`, twelve u32 values `1`, u32 `0`, u32 `1`, u32 `0`, two zero bytes, and the fixed terminal control sequence `00 00 ff fe ff 00 ff ff 00 00 80 bf ff ff ff ff 01 00 00 00 ff ff ff ff` at marker +306 or +310. An unindexed zero-valued geometry-locus marker is an anchor and does not enter the spatial-sketch point roster. The wide forms use native kind zero for a point or a constraint-taxonomy kind from 1 through 85 for a relation handle. Each coordinate is zero or a normal finite f64. Point and line records retain their byte order within one spatial-sketch feature object. These spatial point records identify a spatial profile independently of its feature-class declaration. Spatial geometry is not projected into a planar sketch coordinate system.

A detached spatial relation-manager object begins with `moRelMgr_c`, contains `sg3DPlaneHandle`, and ends before the following `suObList`. Its owner is the unique `mo3DProfileFeature_c` whose complete `D`-numbered length-parameter name set equals the object's non-display `D`-numbered scalar name set and whose parameter lengths equal corresponding native scalar values after metre-to-millimetre conversion. No match or multiple matches leave the object unbound. Object-indexed coordinate-bearing relation handles in the bound object are the spatial-sketch point roster; coordinate-bearing native-kind-zero records are reference-geometry points. Three or more distinct, noncollinear roster points that lie on one plane define the normal axis of a hole-position sketch. Every roster point is one hole-axis origin. A collinear or noncoplanar roster does not define hole placements.

A compact `moCombineBodies_c` object carries its target and tool as the outermost recognized type-3 component-path vectors in its feature-object interval. Additional type-3 vectors may occur between these operands and are auxiliary carriers, not operands. A type-3 vector uses the duplicated component marker, a positive count at marker −12, a component-vector selector whose byte 1 is `03`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero at marker −8, two zero bytes after the marker, and typed path entries with the same separator grammar as edge component paths. A 20-byte entry contains an instance cell, a 12-byte type signature, and a local identifier. A 16-byte continuation entry contains an instance cell and a type signature with no local identifier; it is followed immediately by the next high-bit instance cell in the same lineage path. The terminal entry carries the local identifier. A 16-byte anonymous entry instead contains a type signature and local identifier with no instance cell. The count either equals the entry count or includes one terminal null slot. The standard null slot is `ff ff ff ff 00 00 00 00`; the alternate slot is ten zero bytes and may be followed by two zero alignment bytes. Each lineage hop remains an ordered component, including consecutive hops with the same instance token. The two paths retain their ordered native identities independently of the Boolean operation.

The compact Combine operation is a little-endian u32 at feature-name marker offset `+ 117 + 2 × name-code-unit-count`. Twelve zero bytes precede it. The standard trailer is six zero bytes followed by `ff ff ff ff`; the alternate trailer is two zero bytes followed by four `ff` bytes. Values `0`, `1`, and `2` mean join, subtract, and intersect respectively.

An extrusion object immediately following a `moProfileFeature_c` object consumes that profile feature. History metadata records do not interrupt this adjacency. A classless history `Extrusion` or `Cut` record with a nonzero source identifier and one bound feature-input object participates as an extrusion object in this ordering. A profile feature may instead be followed by a sequence containing only sketch-block definition and sketch-block instance objects and then the extrusion. The block sequence belongs to the profile when the profile's `DissectableChildren` identifiers equal the distinct object identifiers of the intervening definitions. Without `DissectableChildren`, one distinct positive sketch-block definition and one or more distinct positive sketch-block instances form the compact block sequence. When an instance carries a `BlockDefinition` identifier, it identifies that definition; when the field is absent, the sole definition in the sequence supplies the ownership. The extrusion consumes the profile containing that block sequence. A compact extrusion without `DissectableChildren` also consumes a `moProfileFeature_c` object immediately following it. The profile feature is an ordered dependency of the extrusion. These adjacency forms are independent of the extrusion's `Dissectable` and `DissectableChildren` attributes; an explicit dissected-child association has precedence over ordinary adjacency.

A sketch-block definition stores reusable planar geometry in its local `(u, v)` coordinates. Each block instance maps `(u, v, 0)` into the owning profile space through its placement transform. All instances in one block sequence share one oriented plane; the first instance establishes the profile origin and `u` axis. The assembled sketch contains one transformed copy of every definition entity for every instance and preserves each source profile chain in instance order. Construction entities remain in the assembled sketch even when they do not participate in a profile chain. The block definition's own sketch placement is not applied again to an instance.

A block sequence holds two `sgSketch` objects. The first follows the definition's name and holds the definition's records. The second holds the owning profile's own records; it follows the first, inside the stream interval of the definition or of a later instance object of the sequence. An `sgSketch` object written by class token is the token, a u32, two zero bytes, and its records, each led by two u32 cells. The first marker after the definition's name opens the definition's `sgSketch`; the next marker led at marker −16 by the same class token and at marker −10 by two zero bytes opens the profile's. Every marker from there to the end of the sequence belongs to the profile, and an instance object holds no `sgSketch` of its own. The profile's plane reference follows its `sgSketch`.

The profile's `sgSketch` is followed by one sketch-block instance record for each instance of the sequence. The record lies in the stream that holds that `sgSketch`, which is the `Config-N-ResolvedFeatures` stream or the numeric `Config-N` stream. An instance record has the sketch-marker prefix, f64 `1` at marker +48, eight zero bytes at marker +56, and the object identifier of its instance as the u32 at marker −4. Nine f64 values at marker +64 are three rows: the images of the definition's `u` axis, `v` axis, and normal in the owning sketch. The first two rows are orthonormal and have a zero third component. The third row is `(0, 0, d)`, where `d` is the determinant of the in-plane components of the first two rows, `1` or `−1`. The u32 at marker +136 is `1` when the three rows are the identity and `0` otherwise; the four bytes at marker +140 are padding with no defined value. Three f64 values at marker +144 are the image of the definition's origin in metres, with a zero third component. The f64 at marker +168 is the instance scale `s`; it is positive, and an instance whose scale is not a positive finite value has no placement. The u64 at marker +176 is `1` when `d` is `−1`, a mirrored instance, and `0` otherwise. Three f64 triples at marker +184, +208, and +232 are the centre, the maximum corner, and the minimum corner of the instance's bounding box in the owning sketch; the centre is the mean of the two corners.

An instance maps a definition point `(u, v)` to `origin + s · (u · u_axis + v · v_axis)` in the owning sketch's coordinates. The placement transform is that map with `s` times the third row as its normal column, so a mirrored instance is a half turn about an in-plane axis. A mirrored copy of an arc sweeps counter-clockwise from the image of the definition arc's end to the image of its start. When the owning profile has its own sketch, each instance adds its copies of the definition's entities that have neutral geometry, and of the profile chains those copies complete, to that sketch, in that sketch's plane. An instance with no resolved definition or placement adds none. The dimension and reference records that follow the profile's `sgSketch` in the sequence belong to the profile.

The inline extrusion operation trailer establishes the extrusion object family independently of its class token. This applies when a repeated token is shared by more than one declared extrusion class.

An integer or Boolean Keywords dimension without dimensional-relation ownership is discrete. A same-named native f64 scalar binds to that dimension only when it exactly represents the existing integer or Boolean value. Other same-named native scalars in the feature-object interval belong to a different semantic field.

`moSweep_c` produces a solid sweep. Compact operation code `15` joins the swept result to the existing body. A compact word that is not recognized leaves its Boolean operation unresolved. `moSweepRefSurface_c` produces a surface sweep.

A solid or surface sweep's `moGeneralCurveRef_w` child before the wire contact identifies its cross-section. A declared component-profile form contains an `moCompProfile_c` child followed immediately by a ten-byte child prefix: a lane-local non-sentinel high-bit u16 class token, byte `02`, and seven zero bytes. A compact component-profile form prefixes the child prefix `2b 80 02 00 00 00 00 00 00 00` with `01 00 dd 94 df 94`. In an unextended child, when prefix +45 through +60 is `ff`, the source record starts at prefix +69 or at prefix +81. Other unextended children place the source record at prefix +45. Exactly one of these placements holds a complete source record. A component source record stores the referenced feature's nonzero u32 source ID at source +0 and a nonzero u32 stamp at source +4. Source +12, +20, and +28 are zero u32 values, source +24 is zero or `ff ff ff ff`, and source +32 and +36 are `c7 cf ff ff`. The two-handle record stores zero at source +40 and a u32 version word at source +44. The three-handle record stores `c7 cf ff ff` at source +40, zero at source +44, and the u32 version word at source +48. A pre-contact component-profile source ID naming a planar sketch feature selects that sketch as the cross-section.

An explicit sweep operand belongs to its owned reference record. A neighboring profile-feature record does not replace that explicit reference. A selected feature and its consumer belong to the same history, and a generated input producer precedes its consumer.

A repeated general-curve form before the wire contact with a two-byte wrapper token, two zero bytes, a two-byte child token, and the compact child prefix `2b 80 02 00 00 00 00 00 00 00` uses the wrapper offset as its section-reference identity when it carries no component-profile source record.

An `moCompReferenceCurve_c` child identifies the sweep path independently of the `moGeneralCurveRef_w` cross-section. In the declared direct form, the class name is followed by the same ten-byte child prefix as a component profile, and the referenced curve feature's nonzero source ID uses the same source-record placements and layouts as a component-profile source. In the generated-component form, the lane-scoped wrapper token is followed by a child token and `2b 80 02 00 00 04 00 00`. Its duplicated component marker carries a positive count at marker −12 and `04 02 00 00` at marker −8. The homogeneous 20-byte typed entries use a six-byte first-entry separator consisting of a nonzero u16 and four zero bytes when present. The count includes one terminal slot after the entries; that slot is eight zero bytes followed by `f8 2a 00 00`. Type-signature bytes 4 through 7 identify the feature result owning the persistent curve components, and the entry order, type signatures, and identifiers belong to the path reference.

A sweep wire-contact body has two three-component f64 vectors separated by a zero u32, a unit u32, a signed sentinel i32 `-1`, and a dimension u16 `2`. Its first vector and second vector have finite components. The general-curve reference immediately after this body selects the sweep path. Its child is a component profile or a component-reference curve. Class declarations and lane-local repeated class tags use the same operand positions.

An extended path component-profile prefix stores its ten-byte child prefix, a sixteen-byte `ff` sentinel block, and a u32 header word before the complete component source record. The header word is independent of the source record's trailing version. The source record starts at the end of this prefix. The fixed fields are tabulated as `sweep_component_profile_extended_prefix` in `docs/layouts/sldprt.toml`.

A component-reference tail follows its complete component source record. It stores a leading zero block of twelve bytes, a reference sentinel of four `ff` bytes, a second zero block of eight bytes, a unit f64 `1`, and a body flag byte. Body flag `1` is followed by a compressed body; body flag `0` is followed directly by the component-reference suffix. The suffix stores an eight-byte `ff` block and a six-byte zero block. The compressed-body prefix stores a first zero byte, an outer length u32, a second zero byte, and an inner length u32 equal to the outer length minus five. The inner body stores its 16-byte identifier, an unpacked length u32, a packed length u32, the packed bytes, and eight trailer bytes. Its inner length equals the packed length plus 32.

The sweep options follow the path component-reference suffix. Their circular-section selector u16 is `1` for a generated circular section and `0` for a referenced section. A zero section word follows the selector. The section diameter f64 is in metres. A positive finite diameter defines a filled circular region centered on the path, with half that diameter as its radius. The options occupy 105 bytes. The fixed fields are tabulated as `sweep_options` in `docs/layouts/sldprt.toml`. Section and path references are independent of the circular-section diameter. A referenced section uses the pre-contact operand; a generated circular section uses the diameter and the post-contact path operand.

A path `moCompProfile_c` source ID selects a preceding sketch feature in the same history. The point-position line and arc forms address the point roster of that sketch's framed `sgSketch` object. A planar path is the set of curve records of the path sketch that are neither construction geometry nor in a later curve list, with a role u16 `1` and bit 3 of the selector clear. The point records of the roster carry the same role and selector, and are not path members. A selected first-list curve without an admitted sketch marker keeps the path native with `feature.sweep-path-retained`. Planar path coordinates use the sketch placement. Spatial point-position lines use the addressed point records' model-space xyz coordinates. An unframed spatial path uses one-based positions in its primary-point roster: coordinate-bearing markers with role `1` and selector low four bits `4`, in stream order. No file establishes that reading for an unframed spatial line with an identifier trailer (§2.3), and a path read so states `feature.sweep-path-roster-assumed`. Curve endpoints join in path order.

`moBlend_c` produces a solid loft. After its name record, the loft stores its section count twice, as a u32 and then a u16 of the same value, immediately followed by that many section operands. A loft has two or more sections. A section operand is a `moGeneralCurveRef_w` whose child is a `moCompProfile_c` with a ten-byte child prefix and a complete component source record at one of the placements of a component-profile cross-section. The source ID names the sketch feature that supplies the section. The operands are consecutive; the first is the loft's start section and the last its end section. A loft section tail follows each source record: a zero block of twenty bytes, a unit f64 `1`, and a body flag byte `0`. The component-reference suffix follows the tail. The fixed fields are tabulated as `loft_section_tail` in `docs/layouts/sldprt.toml`. After the last section operand, the loft stores its guide-curve count as a u16, immediately followed by that many guide curves. A guide curve is a `moWireContact_c` with the body of a sweep wire contact, followed by a `moGeneralCurveRef_w` whose child is a `moCompEntGroup_c` with a ten-byte child prefix. Each guide curve ends with the component-reference suffix, and the next guide curve starts immediately after it.

A `moCombineBodies_c` object is a body-Boolean feature independently of whether its Keywords element carries `Operation`, `Target`, or `Tools` attributes. Compact operation and component-path carriers supply absent attributes independently.

An `moBaseBody_c` feature is stored body geometry. Its display name and Keywords `Type` value do not identify the construction. The feature's resolved output-body scope identifies the stored geometry that enters the subsequent history.

A Keywords `Draft` element is a face-draft operation. `Direction` is the pull direction, the `Angle` dimension is the draft angle, and `Outward` is the outward flag of a neutral-plane draft. An absent or non-angular `Angle` dimension leaves the angle unresolved. An absent or non-Boolean `Outward` value leaves the outward operand of a neutral-plane draft unresolved. The `Faces` and `NeutralPlane` selections, the pull direction, and the retained angle and outward values remain independently meaningful.

A Draft feature-input interval uses the lane-scoped `moPlaneRef_w` token for its neutral plane and drafted faces. Each plane-reference prefix has this fixed layout before its variable component path:

| Offset | Type      | Meaning                                                                                                      |
| -----: | --------- | ------------------------------------------------------------------------------------------------------------ |
|     +0 | u16 LE    | lane-scoped plane-reference token                                                                            |
|     +2 | u16 LE    | non-`ffff` tagged child token                                                                                |
|     +4 | u32 LE    | value `2`                                                                                                    |
|     +8 | bytes[3]  | `00 00 00` or `40 00 00` wrapper flags                                                                       |
|    +11 | u32 LE    | nonzero reference identity                                                                                   |
|    +15 | u32 LE    | repeated reference identity                                                                                  |
|    +19 | bytes[28] | zero                                                                                                         |
|    +47 | bytes[16] | `ff`                                                                                                         |
|    +63 | bytes[9]  | zero                                                                                                         |
|    +72 | u16 LE    | tagged instance token                                                                                        |
|    +74 | u32 LE    | role word                                                                                                    |
|    +78 | u32 LE    | zero                                                                                                         |
|    +82 | u32 LE    | component-vector cell count in `2..65`                                                                       |
|    +86 | bytes[4]  | component-vector selector: byte 1 is `02` or `03`, byte 0 is a lane-specific subtype, and bytes 2–3 are zero |
|    +90 | u32 LE    | component selector                                                                                           |
|    +94 | bytes[16] | duplicated component-vector marker                                                                           |
|   +110 | u16 LE    | zero marker tail                                                                                             |

The first complete plane-reference record in the interval identifies the neutral plane. Later complete records identify the drafted faces; semantically identical component paths denote one face. The component vector uses the count-minus-one, count-minus-two, or mixed-entry forms defined for duplicated component-vector records. An odd cell count can also encode `N` mixed entries interleaved with `N−1` u32 path-slot words; in that form, `cell_count = 2N−1`. A declared neutral-plane Draft has a 120-byte addressed frame between its complete neutral-plane reference and the following plane-reference record. Its fields are the handle pair `c7 cf ff ff c7 cf ff ff` at +0, u32 zero at +8, nonzero u32 address at +12, eight zero bytes at +16, four f64 bounds `[-1,+1,+1,-1]` at +24, finite plane origin in metres at +56, signed unit plane normal at +80, and sixteen zero bytes at +104. All scalar fields are little-endian. The auxiliary triple at +129 in an extended enclosing body does not replace this normal. Missing, repeated, truncated, or malformed frames leave this direction unresolved. The stored normal alone does not identify an independent pull reversal, an unflipped neutral-plane orientation, or an outward flag.

The other direction-frame layouts are separate from the declared neutral-plane frame. The frame starts with `c7 cf ff ff c7 cf ff ff`, u32 zero, a nonzero u32 address, and eight zero bytes. Twelve finite f64 LE values occupy offsets +24 through +119. In the 120-byte aligned form, the xyz pull-direction unit vector is the final three values at +96, +104, and +112. In the 153-byte extended form, the aligned direction slots are not a unit vector, nine zero bytes occupy +120 through +128, and an unaligned xyz unit vector occupies +129, +137, and +145. Missing, repeated, non-unit, or lane-disagreeing direction frames leave the native pull direction unresolved. Explicit Keywords face selections and direction take precedence over these feature-input operands.

An addressed Draft face-reference prefix has 128 bytes. Bytes +0 through +62 match the plane-reference prefix. Twenty zero bytes at +63 precede a nonzero u32 LE address at +83 and a zero byte at +87. The fields at +88 through +127 match the plane-reference fields at +72 through +111. The first wrapper can declare its component-face class inline. The following wrappers use tagged class references. The component paths retain the face of each wrapper independently of their class tokens. A component path shared with a surface selection carries that selection's face-identity hop. The component instances, type signatures, and local identifiers identify the shared path.

The addressed normal frame has 128 bytes. Its fields through +23 match the 120-byte declared neutral frame. Four zero bytes at +24 and four `ff` bytes at +28 precede the four bounds at +32, finite origin at +64, signed unit normal at +88, and sixteen zero bytes at +112. A complete frame between the first and second wrappers supplies the pull direction.

A compact parting-line Draft uses direct duplicated component-vector records without a plane-reference wrapper. The 30-byte fixed prefix starts 12 bytes before the duplicated marker: a bounded u32 LE cell field in `1..65`, a component-vector selector whose byte 1 is `02` for the parting-tool selection or `03` for a drafted-face selection, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero, a u32 LE selector, the 16-byte duplicated component marker, and a u16 LE zero tail. Each selection contains one or more mixed component paths. The exact eight-byte `ff ff ff ff 00 00 00 00` separator terminates each path. The shortest complete mixed path ending at that separator is one path; a separator followed by no component terminates the selection. One parting-tool record precedes the addressed pull-direction frame. The drafted-face records follow that frame. A complete compact parting-line Draft sets the parting-tool faces, drafted faces, pull direction, and angle. It leaves the neutral plane unresolved and has no outward operand.

A planar sketch history name ending in `<N>`, where `N` is one or more decimal digits, aliases the uniquely named unsuffixed sketch when both records have the same XML element tag, resolved feature-input class, ordered content, and complete parameter map. The unsuffixed history feature remains the sole owner of the solved sketch geometry, and the geometry-less alias feature depends on that owner. Feature operands naming the alias bind to the owner's sketch and depend on the unsuffixed owner. A missing base, multiple matching bases, or any record-content difference leaves the alias operand native.

Keywords `Configuration` elements carry a non-empty, document-unique `Name`; `Material` carries the configuration material override. The decimal `id` is the configuration's index `N` and is retained as a named value: it names the configuration's own streams, `Config-N`, `Config-N-Partition`, `Config-N-ResolvedFeatures` and `Config-N-Properties` among them. Every stored `id` names a stored `Config-N` stream index. A configuration binds to `Config-N-Partition` through its `SourceIndex`, else through its `id`, subject to the manifest identity rules below. Keywords that define one configuration with neither attribute define the document's only configuration: it is the active configuration and owns the active partition. When Keywords define one configuration and it stores an `id`, a stored partition is `Config-N-Partition` with that `id` as `N`. The active configuration name selects the active configuration by its `Name`; that configuration's `id` is the active partition index. Other attributes are configuration-local named values. Indices are document-unique and independent of element order. A successfully decoded partition supplies the configuration body set. A missing partition leaves membership unresolved; a decoded empty partition supplies an empty body set. A configuration without `SourceIndex` or `id` has no ordinary partition binding; the uniquely manifest-selected configuration receives the selected `swID` when its name binds uniquely.

The complete saved identity join binds a configuration without a Keywords
`SourceIndex`, including an absent Keywords carrier. Its unique
`swConfiguration/@swName` agrees with the Keywords `Name` when present; the row's
`swModelRef` references exactly one `swModel` in the same XML document;
the model's `swConfigurationName` equals that name and its
`swConfigurationId` equals the row's decimal `swID=N`. The numeric `swID`
is unique across the document's manifest rows and selects `Config-N-Partition`.
Both explicit and manifest indices, when present, agree. A missing target or
an incomplete, duplicate, or conflicting identity leaves membership unresolved.
The row's generic `id`, model object reference, and row position do not select
partitions. Inactive `swMostRecentConfiguration="NO"` rows use the same join.

Exactly one `swMostRecentConfiguration="YES"` row identifies the active
configuration through its decimal `swID`. That index matches a unique valid
explicit Keywords `SourceIndex`, or the complete identity join above. Present
row names and referenced model identities agree with the bound configuration name
and index. Missing alternate-carrier fields do not erase an independently
valid explicit binding. A valid conflicting manifest binding, duplicate
identity, or contradictory active identity remains unresolved. An unresolved
manifest does not select the first model name or a synthetic partition
configuration.
`swConfigurationNeedsUpdate`, `swConfigurationFlags`, and
`swConfigurationAlternateName` retain their stored configuration metadata.
Regeneration-needed state does not erase the saved configuration identity or
its stored partition. This join does not establish current feature definitions
or regenerated geometry. A partition-backed configuration without a decoded
Keywords definition retains the manifest name and body set without assigning
a native definition or feature states.

Keywords `Feature` elements use the `Type` attribute as their operation-family token. Feature instances with the same exact `Type` token and the same class token use the same feature-input class. A directly object-ID-bound class instance therefore supplies the class of the other instances that carry that `Type` token and its class token. Instances with one `Type` token can carry different class tokens: a `Boss-Extrude` instance's name record can carry the repeated class token of `moICE_c`. `Helix/Spiral`, `Surface-Sweep`, and `Thicken` denote helix, surface-sweep, and face-thickening operations independently of the localized display name in `Name`.

Sketch relations use named scalar records with reference cells at fixed scalar-record slots. Point references use `d6 80`, `b2 81`, `cc 80`, `52 81`, `7b 83`, `7c bc`, or `dd 81`; line references use `e1 80`, `86 83`, `87 bc`, or `e7 81`. Point-point, line-line, and point-line distance relations follow from the operand pair. Two `b2 81` cells carry a point-point distance; their u16 addresses are zero-based ordinals over the coordinate-bearing point and constrained-point markers in the owning feature, in marker order. Two `dd 81` cells carry a point-point distance over the same coordinate-point roster. Two `e7 81` cells carry a line-line distance over the solver-line roster defined below. A `dd 81` cell followed by an `e7 81` cell carries a point-line distance. Two `52 81` or two `cb 8d` cells carry horizontal or vertical point-point distance according to the relation declaration. Two `da 8d` cells carry an angular relation. An `sgCircleDim` declaration followed by one `cc 80`, `fe 83`, `b6 8a`, `9d 92`, or `69 bd` cell carries a diameter dimension. A relation declaration owns the first following scalar within 128 bytes in the same feature interval when its operand signature matches. A scalar claimed by zero or multiple declarations remains native. Adjacent scalar records can continue an anchored relation only within the same feature interval, with the same operands, and without an intervening relation declaration; after a complete relation, an adjacent driving scalar starts a new instance with the anchored family. A display-role scalar names an existing dimension owned by the same sketch when no driving relation or earlier display-only relation claims that dimension. The relation family supplies the dimension unit independently of the display scalar value. Scalar records with the same owning sketch, relation family, and ordered operand sequence belong to one relation instance. Display-role and driving-role scalars are distinct. A unique driving scalar stores the target parameter. An operandless driving scalar separated from its display records by another complete relation belongs to the unique unresolved relation with the same owning sketch and dimension name, unless the dimension's display states the other unit than the relation's family: a display with an angular unit is an angle, and another dimension display is a length.

A shifted value-only scalar record has a 35-byte trailer after its little-endian f64 value. The trailer starts with three zero bytes, a little-endian u32 object identifier at trailer +3, fourteen zero bytes at trailer +7, `01 00 00 00 02 00` at trailer +21, a role byte at trailer +27 (`0` driving or `1` display), and seven zero bytes at trailer +28. Four zero padding bytes precede the value after the 14-byte value-only header. The fixed trailer prefix is `feature_input_shifted_scalar_trailer`; zero or more 12-byte operand cells follow it.

An explicit scalar feature reference assigns the scalar to that feature independently of top-level feature-object byte boundaries. Byte-interval ownership applies only when the scalar has no feature reference. A driving scalar named by a declared sketch dimension stores an angle when the dimension expression has an angular unit and otherwise stores a length when the expression is a dimension display. Native lengths are metres and convert to millimetres in CADIR. A diameter display retains its diameter role after conversion.

When an `e1 80` or `e7 81` cell of a line operand does not select an explicit curve marker, the cell's u16 value is a zero-based index in a solver-line roster. Coordinate-bearing point and constrained-point markers owned by the feature form that roster in marker order: each consecutive pair defines one line. The addressed pair is valid when its transformed endpoint pair is unique and nondegenerate. For a line-line relation, both addressed pairs must be unique, nondegenerate, parallel, and have a perpendicular separation equal to the relation's driving distance. For a point-line relation, the point operand and addressed pair must have a perpendicular separation equal to the relation's driving distance.

A curve marker selected by a family-scoped line operand supplies its roster-arbitrated endpoint pair as the first candidate. When that pair fails the relation family's evaluated distance or angle invariant, the addressed solver-line pair is evaluated. A relation remains native unless one candidate interpretation supplies the required distinct, nondegenerate entities and satisfies the stored invariant.

For an `fe 83` circular-dimension operand, the one-based operand index selects a distance-relation marker by object index. Both links of that marker select the same coordinate-bearing center marker. The next coordinate-bearing marker in the same feature object is the radial point. The finite nonzero center-to-radial distance is the circle radius. Other coordinate-bearing markers in the feature object do not participate in this center/radial roster.

An `fe 83` circular-dimension object can instead end its coordinate roster with a radial point that has no local identifier. The center is the unique earlier coordinate-bearing point whose distance from that terminal point equals the stored radius. Zero or multiple radius-compatible points leave the center unresolved.

Two `00 81` or `0f 82` reference cells in a driving scalar address solver-point indices through their u16 entity-index fields. The scalar value is the Euclidean distance in metres between those points. Solver points occupy the finite coordinate positions of coordinate-bearing markers in the owning feature object. A solver-point index has a resolved position when the complete connected point-distance graph has at least one satisfying assignment and arc consistency leaves one position for that index. A coordinate-roster ordinal beyond the explicit marker roster uses the resolved solver-point position with the same index.

In a Hole Wizard position sketch, `52 81` marker addresses are opaque point-node identities shared across its dimensional relations. Matching bore-cylinder axes and the sketch origin are candidate node loci. A placement set is defined when exactly one set of loci admits an injective node assignment satisfying every driving point distance, horizontal distance, and vertical distance. Horizontal and vertical relation axes may be exchanged as a pair to account for the native-to-sketch coordinate ordering. The bore origins are projected onto the sketch plane and the placement direction is the sketch normal. Multiple satisfying bore sets leave the placements unresolved.

A Hole Wizard position sketch may instead store each authored position as the coordinate pair of an object-indexed line-or-circle or arc marker. The complete marker-position set selects bore axes of the hole radius when exactly one set of consistently directed parallel axes is congruent to it: a bijection must preserve every pairwise distance. A uniquely congruent curve-marker set has precedence over paired object-locus point handles in the same sketch. Coaxial cylindrical surfaces form one candidate axis. A Hole Wizard temporary-axis record selects the surface direction on each carrier. Without that record, oppositely directed surfaces on the same axis leave the carrier unresolved. Multiple congruent axis sets or an incomplete marker set leave the placements unresolved.

When exactly one active Hole Wizard operation has a given diameter, its typed position-sketch plane owns every reversed cylindrical face of that radius whose carrier is normal to the plane. A reversed cylinder bounds excluded material; a forward cylinder bounds material on its radial exterior. Each owned carrier intersects the position plane at the placement origin, and the position-sketch normal is the placement direction. Another active hole with the same diameter, a nonparallel carrier, an inconsistent position plane, or an empty carrier set leaves this ownership form unresolved.

When a typed position-sketch frame does not own carriers through plane incidence, its Hole Wizard operation owns every reversed cylindrical carrier of the hole radius when exactly one active operation has that diameter. Coaxial face segments are one carrier. Each distinct carrier supplies one placement axis. Another active hole of the same diameter or an empty carrier set leaves this ownership form unresolved.

A spatial Hole Wizard position sketch may contain construction points, relation handles, and paired points on bore axes. An object-indexed coordinate-bearing marker selects a placement only when its model-space position lies on exactly one cylinder carrier of the hole radius. The cylinder origin and axis define the placement. Multiple markers selecting the same carrier collapse to one placement. Markers selecting no carrier are construction geometry. A marker selecting multiple distinct carriers leaves the placements unresolved.

Identical blind drilled-hole siblings with nonempty exact placements partition the remaining reversed cylindrical carriers of their primary diameter when each sibling's seeds have one direction, sibling directions are distinct, and every residual carrier has exactly one seed direction. Placements from other complete holes of the same diameter claim their matching carriers before the partition. An unplaced same-diameter hole, an unowned carrier direction, a shared seed direction, or a seed absent from the carrier set leaves the sibling placements unexpanded.

A `7b 83` point reference is qualified by its local identifier. The identifier can select a point, constrained-point, line-or-circle, or arc marker.

A `7c bc` point reference first selects the sole coordinate-bearing point, constrained-point, line-or-circle, or arc marker whose object index equals the address. Relation markers sharing that object index do not participate. Without an indexed coordinate marker, the reference selects a point or constrained-point marker with the addressed local identifier, then the in-range zero-based point-family marker ordinal in byte order. When the ordinal is out of range, one line-or-circle or arc marker with the addressed local identifier supplies the qualified point. For a curve marker selected by either tag, the marker's stored coordinate is the point locus; the curve marker retains its curve identity independently of that qualified locus.

In the compact legacy prefix, a coordinate-bearing kind `1` marker with `04 00 02 00` at marker +23 and profile role u16 `1` at marker +27 is a line whose start is its own coordinate and whose end is the coordinate of the immediately following sketch marker in the same feature object. The following marker retains its independent geometry identity; its coordinate also serves as the line endpoint.

An `87 bc` curve reference first selects the sole coordinate-bearing line-or-circle or arc marker whose object index equals the address. Without an indexed coordinate marker, the reference selects a curve marker with the addressed local identifier, follows one reference-bearing marker with that identifier to its unique curve target, then uses the in-range zero-based curve-family marker ordinal in byte order.

A coordinate-less point or constrained-point handle used by a dimensional relation can be relation-qualified. When exactly one point-point, horizontal-distance, or vertical-distance operand has a profile locus and the stored distance selects one physical coordinate in the complete owning sketch under the relation's Euclidean, horizontal, or vertical metric, that coordinate is the other operand's construction-point locus for that relation. Coincident profile loci at the selected coordinate are one physical-coordinate match. The relation-qualified locus does not assign a global position to the native handle and is distinct for each relation and operand position. A point marker may also carry a non-point dimension or reference carrier; the relation-qualified point remains a separate construction entity.

Distinct operand addresses in one binary relation select distinct markers. When address resolution initially converges on one marker, resolution of either operand excludes that marker from the other operand's exact local-identifier and reference-link candidates.

A point-point dimension projects to neutral form only when its operands resolve to distinct profile loci. A line-line distance or angular dimension projects only when its operands resolve to distinct profile entities.

When exactly one point-distance operand identifies a locus, the other operand identifies the sole distinct point locus in the complete owning sketch at the stored distance. Zero or multiple distance-compatible loci leave the operand unresolved.

When both point-distance references identify loci whose separation differs from the stored distance, each referenced locus independently selects its sole distinct locus at the stored distance. The dimension uses the resulting pair only when these searches produce one unique unordered pair. The repaired pair therefore retains a referenced locus; two different pairs, no pair, or a scalar-compatible pair unrelated to both references leaves the relation native.

When neither point-distance operand identifies a locus, the operands identify the sole unordered pair of profile loci in the complete owning sketch separated by the stored distance. Zero or multiple distance-compatible pairs leave both operands unresolved.

When exactly one line-distance operand identifies a profile line, the other operand identifies the sole distinct parallel profile line in the complete owning sketch at the stored perpendicular distance. When neither operand identifies a line, the operands identify the sole unordered parallel line pair at that distance. Zero or multiple compatible lines or pairs leave the missing operands unresolved.

When both line-distance references identify lines whose perpendicular separation differs from the stored distance, each referenced line independently selects its sole distinct parallel line at that distance. The dimension uses the resulting pair only when these searches produce one unique unordered pair. The repaired pair retains a referenced line; ambiguity and unrelated scalar-compatible pairs leave the relation native.

When exactly one angular-dimension operand identifies a profile line, the other operand identifies the sole distinct profile line in the complete owning sketch whose unsigned direction angle equals the stored angle. When neither operand identifies a line, the operands identify the sole unordered profile-line pair at that angle. The unsigned direction angle is the arccosine of the normalized direction dot product and lies in `[0, pi]`. Zero or multiple compatible lines or pairs leave the missing operands unresolved.

When both angular-dimension references identify lines whose unsigned direction angle differs from the stored angle, each referenced line independently selects its sole distinct line at that angle. The dimension uses the resulting pair only when these searches produce one unique unordered pair. The repaired pair retains a referenced line; ambiguity and unrelated angle-compatible pairs leave the relation native.

For a point-line dimension, a resolved point operand identifies the sole profile line in the complete owning sketch at the stored perpendicular distance, and a resolved line operand identifies the sole profile locus at that distance. When neither operand resolves directly, the operands identify the sole ordered profile-locus and profile-line pair at that distance. Zero or multiple compatible candidates leave the missing operands unresolved.

When both point-line references identify operands whose perpendicular separation differs from the stored distance, the referenced point independently selects its sole line at that distance and the referenced line independently selects its sole point locus at that distance. The dimension uses the resulting ordered pair only when these searches produce one unique pair. The repaired pair retains a referenced operand; ambiguity and unrelated scalar-compatible pairs leave the relation native.

For horizontal and vertical point-point dimensions, the first and second feature-input coordinate fields are the native horizontal and vertical axes. A unique signed-axis transform maps the declared native axis to profile `u` or `v`; a resolved operand identifies the sole distinct profile locus in the complete owning sketch whose displacement on that mapped profile axis equals the stored distance. When neither operand resolves directly, the operands identify the sole unordered profile-locus pair with that mapped-axis displacement. A transform that mixes the declared axis, zero compatible loci, or multiple compatible loci leaves the missing operands unresolved.

When both horizontal- or vertical-distance references identify loci whose mapped-axis displacement differs from the stored distance, each referenced locus independently selects its sole distinct locus at that displacement. The dimension uses the resulting pair only when these searches produce one unique unordered pair. The repaired pair retains a referenced locus; ambiguity, an axis-mixing transform, and unrelated scalar-compatible pairs leave the relation native.

A relation instance without a driving scalar carries a measured value in its display scalar. The decoder uses that scalar's attached name to identify a same-named parameter owned by the same sketch feature only when the parameter's typed value matches the relation-family value. If no unique matching parameter exists, the decoder materializes a reference parameter keyed by the relation and display scalar; its `native_ref` is absent because a display scalar is not writable. The reference parameter has `driving=false` on its relation constraint. A typed constraint requires unique geometry operands and agreement with the measured value; otherwise the native relation and its operands remain retained.

Distance, horizontal-distance, vertical-distance, and circular-dimension driving scalars store metres. Angular driving scalars store radians. These relation-family units apply independently of the owning Keywords dimension's expression spelling.

A same-feature, same-name Keywords dimension with a finite bare floating-point literal uses the unique nonnegative owned driving scalar of its point-point or point-line distance instance as its evaluated length. The driving binding requires one scalar record for that dimension. A driving value and its resolved operand loci form an active dimensional constraint when their solved distance agrees with that value.

A bare integer Keywords dimension bound to a unique driving distance or circular-dimension scalar denotes millimetres rather than a discrete count. The scalar supplies its evaluated length and native identity while the original expression remains unchanged.

A bare `0` or `1` Keywords dimension bound to a unique driving distance or circular-dimension scalar denotes millimetres rather than a Boolean. The scalar supplies its evaluated length and native identity while the original expression remains unchanged.

A bare integer Keywords dimension bound to a unique driving angular scalar denotes milliradians rather than a discrete count. The scalar supplies its evaluated angle in radians and native identity while the original expression remains unchanged.

A bare `0` or `1` Keywords dimension bound to a unique driving angular scalar denotes milliradians rather than a Boolean. The scalar supplies its evaluated angle in radians and native identity while the original expression remains unchanged.

An offset-edge marker relation retains native handles and a selector. Native relation code `16` alone does not establish a complete neutral offset constraint. Its state and sentinel fields are not the offset magnitude. A repeated handle does not establish a zero-distance self-offset.

A resolved line-offset pair has parallel supporting lines and one positive perpendicular separation. The finite source and result segments can have different lengths and endpoints. A chain requires every resolved source/result pair to share one positive magnitude and a known source orientation. A native marker, a nearby driving distance, or a final STEP support alone does not establish the complete source/result/driver/chain join. Unresolved relations remain Native.

The equation angular-unit mode is the byte in the `moRelMgr_c` post-relation settings prefix. Let `H` be the first packed settings scalar after the complete variable-length relation list and any preceding drafting-standard text. The prefix through the mode byte is 29 bytes. `H` has no fixed displacement from the manager class declaration.

| Offset from H | Type | Field |
| --- | --- | --- |
| +0 | f64 | first_settings_scalar |
| +8 | bytes[9] | settings_between_scalars |
| +17 | f64 | second_settings_scalar |
| +25 | bytes[3] | settings_before_mode |
| +28 | u8 | equation_angular_mode |

The native mode values are `0` for Degrees and `1` for Radians. Other values supply no recognized mode. These native values differ from the public angular-equation API enum, whose Degrees and Radians values are `1` and `2`. The setting selects the angular unit for equation evaluation. An explicit angular unit remains part of its operand expression.

The mode is document-wide and is replicated in configuration relation managers. All configuration copies must be present, parsed, recognized, and equal to establish a document mode. Missing or unparsed copies and disagreeing values establish no mode. The `moAngleUserUnits_c` display-angle record and the `moEqnFolder_c` feature-tree folder do not establish an equation angular-unit mode. The two settings scalars and neighboring settings bytes do not identify the mode or replace a parsed relation-list boundary.

An otherwise untyped bare Keywords integer, including `0` and `1`, is a dimensionless integer. The case-insensitive literals `true` and `false` are Boolean values.

A uniquely owned feature-input scalar is the evaluated value of the same-named Keywords dimension. Length-valued feature scalars store metres and angular feature scalars store radians. Keywords dimension text remains the parameter expression; its unitless numeric spelling does not replace the evaluated scalar. Feature operation semantics use the evaluated scalar converted to millimetres or radians.

`VarFillet_c` is a fillet feature class. Its canonical endpoint-radius dimension names are `D0`, `D01`, `D02`, and so on, with the decimal suffix after `D0` supplying the zero-based dimension ordinal. An older lane may encode ordinal `1` as `D1`; inside `VarFillet_c`, that name is a variable-radius control and is not the constant-radius `D1` of an ordinary fillet. These radius-displayed dimensions are length-valued feature scalars. Each named dimension precedes its three-reference control vector. Exactly one reference in that vector contains instance token `8083`; that hop's type signature is the controlled vertex identity. An older edge-control vector may omit `8083` and contain three edge references; when the feature has exactly the two ordered controls `0` and `1`, their radii form the feature-wide profile for endpoint-less selected-edge vectors. A selected-edge reference-list vector contains two `8083` endpoint references in parameter order. The declared reference count frames the roster even when its references have no sentinel or padding. Matching endpoint type signatures to the control vectors assigns the evaluated vertex radii to parameters `0` and `1`. Selected edges with equal ordered endpoint radii form one variable-radius group. When every endpoint-bearing selected edge has one common ordered radius pair, that feature-wide profile also applies to selected-edge vectors that omit endpoint references.

Within one owned variable-fillet object, a reference identity includes its complete ordered component path: every instance token, type signature, and component identifier. An endpoint-less selected-edge vector has an ordered list of unique reference identities. Two radius-control vectors identify its endpoints when each is a proper subset of the selected list, each omits exactly one reference, and the two distinct omitted references are exactly the final two references of the selected list. The final-two order is the endpoint order. A control supplies the radius of the final endpoint that it retains, not the endpoint that it omits. A control equal to the whole selected list supplies no endpoint association. Multiple controls for one endpoint, duplicate identities, or omission of an earlier reference do not establish an endpoint pair. Separate selected edges may share a control. Reversing the ordered endpoint radii defines a different endpoint pair. The scalar associated with a control belongs to the same complete named dimension record and the same variable-fillet object.

A Keywords dimension name `TXD` followed by one or more decimal digits is formatted dimension text. A `TXD` value that is one finite scalar has that scalar's neutral value. A non-scalar `TXD` value with one or more complete angle-bracket formatting tags has a string value. The tags and surrounding text remain unchanged in the parameter expression.

A nonempty Keywords parameter value with no scalar literal, operator, grouping delimiter, function delimiter, or definite parameter-reference spelling is literal text. Leading and trailing whitespace are not part of the text value. A double-quoted identifier, an identifier containing `@`, and `D` followed only by decimal digits remain parameter-reference spellings.

A `Config-N-ResolvedFeatures` lane supplies the evaluated parameter state for configuration slot `N`. Scalars from configuration-scoped lanes do not replace the document-level parameter value or its native identity. Every evaluable document expression and every scalar resolved in the scoped lane contributes its typed value to that configuration's parameter state. A dependency-free document expression has the same evaluated value in every resolved configuration unless that configuration supplies a typed scalar override.

The same lane supplies configuration-local feature operation state. Feature classes, operation discriminators, compact termination records, profile adjacency, path references, and selection records are evaluated within their `Config-N-ResolvedFeatures` lane. Sketch geometry and relation records in the lane belong to the configuration-local sketch owner and sketch identity. Configuration-local records do not define document-global feature semantics unless every applicable lane yields the same state. The base definition of a feature in the design is the active configuration's: where the lanes state an extrusion or a revolution otherwise, its base is what the active configuration's lane states. A value that the active configuration's lane does not store for the feature is the one that every lane that stores it states. Where the lane of another configuration states another kind of end of an extrusion, or another operation of an extrusion or a revolution, the feature has a definition of its own in that configuration: the base with that alternative. A dimension or a selection of that lane gives no definition. A lane that holds the feature with an end or an operation that is not read gives none. A resolved configuration carries one evaluated feature state for every document feature. The bodies a feature produces in a configuration are the bodies of that configuration's `Config-N-Partition` whose faces carry a `FACE_ID_2001` list that names the feature as producer, or whose `LAST_BODY_MODIFYING_FEATURE_ID` names the feature (§5). When the active partition is an empty partition/deltas model, the active configuration's bodies are the bodies of its `Config-N-FeatureBodies/LocalBodies` streams (§3.3). What a `Config-N-FeatureBodies` stream states for a configuration that is not active and whose partition holds no body or is missing is open (DI-84).

A configuration-local offset datum plane that omits its support reference, or retains a valid support frame with an unresolved face selector, reuses the document-level datum reference when that reference is resolved and its support frame matches. A feature reference includes its preceding datum-plane dependency. A resolved face reference preserves its selected face identity. A missing or nonmatching frame remains unresolved.

A Keywords configuration's decimal `id` attribute is the slot identity for `Config-N-ResolvedFeatures`, the same index that names its `Config-N-Partition`. The stored configuration id selects the same-numbered resolved-features lane before regeneration ordinal fallback. A configuration with an explicit stored id does not participate in ordinal fallback.

When exactly one configuration is active and no configuration-scoped lane supplies its state, the document-level feature and parameter projections are its evaluated state. Its snapshot contains the final document-level state of every feature and every parameter with an evaluated value. Configuration-scoped lanes take precedence and supply independently evaluated snapshots.

An unquoted Keywords expression identifier does not begin with an ASCII digit or `.`. A numeric-leading token is a numeric literal, including when a parameter in the same owner has that token as its name. A numeric parameter name is referenced with double quotes.

Keywords length literals use the suffixes `uin`, `mil`, `mm`, `cm`, `in`, `ft`, `nm`, `um`, `µm`, `μm`, `Å`, `A`, and `m`. Their millimetre scale factors are respectively `0.0000254`, `0.0254`, `1`, `10`, `25.4`, `304.8`, `0.000001`, `0.001`, `0.001`, `0.001`, `0.0000001`, `0.0000001`, and `1000`. A unit suffix is part of the numeric literal and determines its length dimension before expression evaluation.

Point-reference cells address feature-local object indices within the owning feature object. A reference resolves when that object index is unique in the feature object. Marker trailer local identifiers are a separate namespace used by operand tags whose layout specifies local-identifier resolution.

Operand tags `80d6`, `80cc`, `837b`, `8ab6`, `8dcb`, `929d`, `bc7c`, and `bd69` select point loci, including the point-qualified curve forms defined above. Tags `80e1`, `8386`, `83fe`, `8dda`, and `bc87` select line, circle, or arc markers. In a declared `sgPntPntDist`, `sgPntPntHorDist`, `sgPntPntVertDist`, or `sgAnglDim` relation, tag `80d5` is the ordered two-operand point or relation-marker form. In a declared `sgPntPntDist` relation, tags `8138` and `80ac` are additional ordered two-operand point or relation-marker forms. In a declared `sgLLDist` relation, tag `810f` is the ordered two-operand line or relation-marker form. The relation class selects the operand family; these tags do not change the generic object-index and local-identifier rules.

A uniquely linked reference-handle chain resolves to its terminal profile locus. Linked loci intersect a non-unique coordinate-derived locus or entity set for the same handle; a single remaining locus or entity resolves the handle. Cyclic chains and chains with multiple terminal loci remain unresolved. A relation handle whose linked chains identify one common profile entity identifies that entity.

Constraint incidence is bidirectional. A coordinate-bearing geometry marker owns a relation marker when one of its resolved local-link cells targets that relation marker. Native constraints retain these reverse owners in marker order separately from the relation marker's forward reference-handle operands.

A geometry marker's link to a relation marker records constraint incidence, not locus equivalence. Locus resolution does not traverse from a geometry marker through the relation marker to another operand of that relation. An axis relation may traverse its non-owner links through intermediate relation handles; those handles are not geometric operands, and the traversal collects only point or constrained-point loci reached through the relation graph and reverse point incidence.

Feature-input geometry-handle coordinates and the nested Parasolid profile differ by a signed axis permutation and constant translation per sketch feature. A unique transform mapping at least two distinct geometry-handle coordinates onto compatible profile anchors binds every matching geometry or relation marker coordinate to those loci. A projected entity whose native reference is the coordinate marker supplies a direct anchor; a unique transform over direct anchors takes precedence. Profile loci are the primary unbound anchors. When they do not determine a frame, point handles admit entity endpoints and centers, line-or-circle handles admit line endpoints, midpoints, and circular centers, and arc handles admit arc centers. Relation-marker coordinates do not participate in selecting the frame. The identity axis permutation has precedence when it has a unique translation. When equally scoring signed axis permutations include zero-translation transforms, translated transforms are excluded. A reference marker whose linked endpoint markers share one profile entity identifies that entity.

A point-point dimension is a full line-length dimension when one point operand directly owns one bounded profile line, the other point operand is the sole linked operand of a `Distance` relation marker, one stored coordinate delta is half the dimension value, and the owned line length equals the dimension value. The neutral dimension constrains the two endpoints of the owned line.

When profile anchors do not determine the transform, planar sketch placement supplies it. When the sketch lies on the frame of its support plane, the two feature-input coordinate fields are the local sketch coordinates along that frame's `u` axis and `normal × u` axis from its origin on these frames: a frame whose normal is oblique to the model axes; a frame with normal `+X` and u-axis `-Z` whose origin `(x,0,0)` lies on the `X` axis, as the Right frame and its offset planes have, where the pair `(a,b)` is the point `(x,b,-a)`; a frame with normal `-X` and u-axis `+Z` whose origin `(x,0,0)` lies on the `X` axis, where the pair is `(x,b,a)`; a frame with normal `+Y` and u-axis `-X` whose origin `(0,y,0)` lies on the `Y` axis, where the pair is `(-a,y,b)`; and a translate of the Top frame along `Y` to a nonzero `y`, with u-axis `+X`, where the pair is `(a,y,-b)`. Section 3.3 gives the same local reading on the Top frame itself for a profile that a principal-plane component record places. On the Front frame the local coordinates equal the model coordinates `(x,y)`. The model-component reading of the two fields takes them as the model-coordinate components along the two model axes other than the normal's, in ascending axis order; subtracting the sketch origin and projecting the resulting model-space vector onto the sketch `u` axis and `normal × u` axis yields the local sketch coordinate, and on an axis-parallel frame it reduces to a signed axis permutation and translation. Which of the two readings holds on the other frames whose normal is parallel to a model axis, and on a sketch frame computed from other geometry, is open item DI-80.

Multiple valid signed-axis transforms bind a marker when every transform maps that marker to the same normalized profile locus set. A transform-dependent marker remains unresolved.

A primary line-or-circle geometry handle on a transformed line segment identifies that line entity. Line-interior entity anchors are scoped to primary line-or-circle geometry records and cannot satisfy point operands or display handles. A curve handle matching an endpoint or center locus identifies the owning curve entity rather than an endpoint locus.

When a point or constrained-point marker maps to a shared profile coordinate, its incident start and end loci are geometrically equivalent. The lexicographically first locus is the canonical operand. Line-or-circle and arc markers retain every compatible entity at a shared coordinate.

A coordinate-less point or constrained-point marker linked to two or more resolved profile entities identifies their endpoint only when every linked entity has exactly one common stored endpoint coordinate. The lexicographically first locus at that coordinate is canonical. Center loci, analytic intersections away from stored endpoints, multiple shared endpoints, unresolved links, and links spanning sketches leave the point marker unresolved.

Point-distance operands select explicit profile loci. Line-distance and angular operands select the profile entity shared by their linked endpoint markers. A line handle with two forward links can use any coordinate-bearing marker as an endpoint when that marker's coordinate has one materialized point locus; the two distinct linked loci select the unique bounded profile line containing both points. A direct point locus on the line handle does not replace this line identity. An `8386` line operand can address a non-relation handle by local identifier or object index when that handle has exactly two distinct forward-linked coordinate-bearing markers. A relation marker can supply the same line identity when its object index or local identifier selects it and its two forward links are distinct coordinate-bearing point or constrained-point markers. A coordinate-bearing line operand with one forward coordinate-bearing point link and additional relation-incidence links uses its own coordinate and that point as the line endpoints. A self-linked coordinate-bearing line operand uses its own coordinate and its one other coordinate-bearing link in the same way. A non-dimensional relation's point-locus roster is the unique loci selected by its forward local links plus coordinate-bearing markers whose local link targets the relation marker. Three-operand symmetric and at-intersection relations therefore combine the reference marker's two forward links with one reverse-owned locus. A relation with resolved operands and one driving scalar maps to the corresponding neutral distance, horizontal-distance, vertical-distance, angle, radius, or diameter constraint. Relation-marker coordinates do not identify constraint operands. A reference identifier equal to the relation marker's local identity identifies the relation marker itself, even when the generic identifier resolver selects another marker with the same value; it is not constraint incidence. The relation marker's object index is not a constraint-owner discriminator. A relation marker without another linked marker or a reverse geometry owner does not produce a sketch constraint. A known relation whose completely resolved neutral entities cannot belong to the relation's required operand family remains native, with its native definition and operands.

When every stored operand of a dimensional relation instance resolves to the relation family's required locus or entity family, the resolved operands are the instance's candidate operands. Paired display and driving scalars repeat the same ordered operands. Point-point distance uses Euclidean locus distance; horizontal and vertical distance use absolute displacement on the profile axis mapped from the declared native axis by a unique signed-axis transform; point-line and line-line distance use perpendicular distance; angle uses the angle between the two line directions or its supplement; radius and diameter use the circular entity radius. A relation whose candidate operands measure another value than the driving scalar remains native (open item DI-95). Evaluated measurement resolves only missing or ambiguous operand identities; the relation remains native when no unique satisfying assignment exists. An unresolved `8386` address that uniquely identifies a coordinate-bearing point marker restricts its line candidate to bounded profile lines containing that point. The stored distance must leave one candidate relative to the resolved line operand. When distinct line operand identifiers resolve through compatibility fallback to the same line, the resolved line and its unique partner at the stored distance are the ordered operands.

Horizontal and vertical relation codes determine the native coordinate axis and are not inferred from evaluated geometry. A unique signed-axis transform maps that native axis to profile `u` or `v`, and the neutral definition uses the mapped profile axis. A transform with a mixed axis, or multiple transforms that map the native axis differently, retains the relation native. An axis relation with intermediate relation handles maps to a two-point relation only when exactly two distinct point loci resolve through the handle graph. An axis relation with no reverse geometry owner and exactly two forward point or constrained-point links uses both links as operands even when one link's local identifier equals the relation marker's local identifier or object index. A coordinate-bearing target selects its unique same-native point entity. A coordinate-less point proxy selects its unique linked point locus. The relation remains native when its evaluated operands do not satisfy the mapped profile-axis displacement.

Parallel, perpendicular, collinear, tangent, equal-size, and concentric relations require the resolved entities to satisfy the corresponding evaluated geometric invariant. Parallel and perpendicular compare line directions; collinearity additionally requires zero line separation; tangency compares line-to-circle or circle-to-circle contact; equal-size compares line length, circular radius, or both ellipse radii; concentricity compares centered-entity centers. Unsupported entity-family combinations and geometrically inconsistent operands retain native relation semantics.

Coincident relations require every resolved locus to evaluate to one sketch coordinate. A midpoint relation requires its point locus to evaluate to the midpoint of the resolved bounded line or circular arc. A symmetric relation with two point loci and one line-entity locus uses the line as its axis; the point projections onto the axis are equal and their signed perpendicular distances are opposites. An at-intersection relation has one point locus and two distinct entity loci. The point must lie within both bounded line, circle, circular-arc, or ellipse domains. Fixed arc-angle codes `18`, `19`, and `20` require the resolved arc sweep to equal π/2, π, and 3π/2 radians respectively. Identity-resolved operands whose evaluated geometry does not satisfy the relation retain native relation semantics.

`Helix/Spiral` history records use positional dimensions when explicit axis placement is absent: `D3` is the signed total axial rise, `D4` is the signed axial rise per revolution, `D5` is the positive revolution count, and `D7` is the start angle. A conical helix also has `D6`, the unsigned taper angle; a cylindrical helix has no `D6`. The history record does not state the construction axis, the start radius, or the turn sense. The circular fit of the nested construction curve supplies them for a cylindrical helix, and the conical fit for a conical helix.

The corresponding feature-input object contains a nested schema-format `13006` neutral-binary Parasolid construction curve. Its wire `BODY` has `body_type=2`. The embedded BODY schema supplies the effective field sequence, including inserted fields; `BODY.boundary_curve` selects the boundary-curve chain. Each eligible chain member is type 134 `B_CURVE`; its `nurbs` reference selects type 136 `NURBS_CURVE`, whose `bspline_vertices` reference selects type 45 `BSPLINE_VERTICES`. The scalar count equals `n_vertices * vertex_dim`; XYZ construction requires `vertex_dim=3`, a false rational flag, and finite coordinates. Stored small XMT values are logical node indices plus one. `00 22` is stored XMT 34, not an array tag or a curve selector. Reference identity selects the array independently of its size or position. Every wire BODY in the feature-input stream contributes its boundary-curve path; record order does not select one.

A BODY-leading schema-13006 construction stream has an eight-byte prefix immediately after its schema token: u16 BE maximum node type at `+0`, u32 BE zero user-field width at `+2`, and u16 BE BODY type `12` at `+6`. Embedded BODY schema data follows this prefix.

First-of-type schema data occurs between the u16 BE node type and its payload. The matching-base-schema marker is `ff`; later nodes of the same type omit it. A fixed-node payload begins with its XMT identity. A variable-node payload begins with a u32 BE element count and then its XMT identity. The BODY schema edit sequence applies Copy, Delete, Insert, and Append operations to the base effective fields and ends with `Z`. Unknown or inconsistent schema edits supply no construction path. A missing or wrong-type reference, duplicate reachable identity, invalid count or dimension, non-finite coordinate, boundary cycle, or more than one complete eligible path supplies no unique construction curve. An unreferenced finite array supplies no path.

With short XMT and pointer fields, the B_CURVE payload is 21 bytes: XMT at `+0`, u32 node ID at `+2`, attribute pointer at `+6`, owner at `+8`, next at `+10`, previous at `+12`, geometric owner at `+14`, sense byte at `+16`, NURBS pointer at `+17`, and auxiliary data pointer at `+19`. Its sense is ASCII `+` or `-`. The NURBS_CURVE payload is 25 bytes: XMT at `+0`, u16 degree at `+2`, u32 vertex count at `+4`, u16 vertex dimension at `+8`, u32 distinct-knot count at `+10`, knot-type byte at `+14`, periodic/closed/rational logical bytes at `+15`/`+16`/`+17`, curve-form byte at `+18`, control-vertex pointer at `+19`, multiplicity pointer at `+21`, and knot pointer at `+23`. Larger pointer indices use the variable-width XT pointer encoding and shift later fields. Curve-form values are unsigned bytes; the base enum names `1` as unset and `3` as polyline. The type-45 variable count/XMT prefix is the [B-spline array header](../layouts/sldprt.md#bspline_array_header).

Type 45 stores NURBS control vertices, which need not lie on the represented curve. An unset curve form does not declare a polyline. Model-space coordinates in these embedded SolidWorks XT streams are metres; multiplication by 1000 converts them to millimetres. The NURBS_CURVE multiplicity pointer selects a type 127 array of u16 knot multiplicities and its knot pointer selects a type 128 array of f64 distinct knot values. Both arrays use the [B-spline array header](../layouts/sldprt.md#bspline_array_header), and each count equals the distinct-knot count of the NURBS_CURVE. The full knot vector repeats each distinct knot as often as its multiplicity states. It holds the vertex count plus the degree plus one values, no multiplicity is zero or exceeds the degree plus one, and the knots do not decrease. A stream that breaks one of these rules states no knot vector.

A circular-helix fit reads points on the stated curve, not its control vertices. The points are the two curve end points and eight equally spaced parameter values in each knot span of non-zero length from index *degree* up to the vertex count minus one, evaluated with the de Boor recurrence in the span. Where the stream states no knot vector, the fit reads the control vertices. The fit is approximate. Its maximum absolute coordinate residual is bounded by `5e-4` times the fitted radius. The fitted unit axis is the normalized cross product of the cosine and sine fit vectors; no residual-dependent component snapping applies. The fit gives the same residual for either turn sense. It orients the axis so that the advance from its first point to its last point has the sign of `D3`, and the turn sense about that axis is the fitted sweep, reversed where that advance runs against the axis.

The radius of a conical helix is the start radius plus the axial distance from the first point multiplied by the tangent of the taper angle `D6`. The circular fit does not meet its bound for such a curve. The conical fit reads the same points, takes the axis of the circular fit as its seed, and orients the axis as the circular fit does. It refines the axis, a point on the axis, and the start radius by least squares of the radial distance of each point to the cone, once for each sign of the radial change along the axis. It accepts the points when exactly one sign gives a maximum radial residual of at most `5e-4` times the mean distance of the points from the axis, and the angle that the points sweep about the axis equals `D5` revolutions within the same relative bound. Two successive points sweep less than a quarter turn; otherwise the sweep is ambiguous and the fit fails. The start radius is the distance of the first point from the axis, and the origin is the foot of the first point on the axis. The turn sense is the sign of the sweep about the direction in which the curve advances. The taper angle of the helix is `D6` with positive sign where the radius grows along that direction and negative sign where it narrows; `D6` states the magnitude only. A conical helix with no `D6`, a negative `D6`, or points outside the bound keeps its placement, start radius, and turn sense unresolved.

An `moCurvePattern_c` feature-input object is immediately preceded by its seed feature object and followed by its path feature object. The preceding object identifies the repeated neutral feature. When the following object is an `moProfileFeature_c` sketch with one resolved neutral sketch, that sketch is the curve-driven pattern path. Seed and path resolve independently. A missing or multiply addressed adjacent object leaves its operand unresolved; a following object that is not a resolved sketch leaves the path unresolved.

An `moLineRef_w` declaration has two direction layouts. When two consecutive `c7 cf ff ff` words occur at declaration offsets `+136` and `+140` and `f8 2a 00 00` occurs at `+148`, three little-endian f64 values at `+200`, `+208`, and `+216` store its unit xyz direction. When three consecutive `c7 cf ff ff` words occur at `+144`, `+148`, and `+152` and `f8 2a 00 00` occurs at `+160`, the unit xyz direction is at `+220`, `+228`, and `+236`.

A declared line-reference interval may instead contain two consecutive `c7 cf ff ff` words followed by a zero u32, a nonzero stream address, 16 zero bytes, and seven finite little-endian f64 values. The seven-scalar form continues with 16 zero bytes, u32 values `1` and `1`, 12 zero bytes, a non-sentinel high-bit u16 instance token, 16 zero bytes, and `ff ff`. Its final three scalar values are the unit xyz direction. Each structurally complete form in declaration order supplies one direction.

An addressed compact line reference can have exactly eight finite f64 values in a 136-byte token-terminated record. Its handle pair is at +0, zero u32 at +8, nonzero stream address at +12, and eight zero bytes at +16. Five leading scalar values start at +24; the unit xyz direction starts at +64. Fourteen zero bytes start at +88, u32 values `1` and `1` are at +102 and +106, 24 zero bytes start at +110, and a non-sentinel high-bit u16 instance token is at +134. The indexed next feature-input object begins at +136. This complete trailer and object boundary select the eight-scalar layout even when a shifted triple at +72 is also unit. A handle pair preceded immediately by another handle word is not the start of this compact record. Without the complete framing, this layout selects no direction.

A compact line reference starts with two consecutive `c7 cf ff ff` words and one zero u32. Addressed forms then store a nonzero u32 stream address. One layout continues with 16 zero bytes and nine finite little-endian f64 values, followed by u32 values `1` and `1`. Its trailer is either 16 zero bytes or 12 zero bytes followed by a non-sentinel high-bit u16 instance token. A seven-scalar form with the same 16-byte prefix is selected by a nonzero eight-byte cell after the seventh scalar or by a tagged trailer: either 34 zero bytes, or 14 zero bytes followed by u32 values `1`, `1` and 12 zero bytes, then a non-sentinel high-bit u16 token, 16 zero bytes, and `ff ff`. A six-scalar layout continues with 24 zero bytes, six finite little-endian f64 values at offsets +40 through +87, 16 zero bytes, u32 values `1` and `1`, and 24 zero bytes. Shifted layouts continue with eight zero bytes and begin their scalar sequence at +24. The shifted nine-scalar trailer is u32 values `1`, `1`, 12 zero bytes, a non-sentinel high-bit u16 token, 16 zero bytes, and `ff ff`. A shifted seven-scalar trailer is either 36 zero bytes followed by that token-and-`ff ff` suffix or eight zero bytes followed by two nonzero u32 values. Addressless forms store zero in the stream-address field. One continues with eight zero bytes and seven finite scalars at +24 through +79; a zero u32 terminates the object or precedes its high-bit instance token. The other continues with 16 zero bytes, seven finite scalars at +32 through +87, 16 zero bytes, u32 values `1`, `1`, and 24 zero bytes. In every layout, the final three scalar values are the unit xyz direction. If an unshifted compact body has zero at the byte after the eighth scalar and both the eight-scalar final triple and the overlapping nine-scalar final triple are unit vectors, no width is selected by geometric plausibility; the handle contributes a direction only when both triples are identical. Distinct candidates leave the handle unresolved and never produce two references. Handle words belonging to a declared `moLineRef_w` layout are not a second compact reference.

An `moLPattern_c` interval without a line-reference record carries each displayed translation direction in the corresponding `D3` or `D4` dimension instance. Relative to the dimension's UTF-16 name marker, a positive little-endian f64 spacing in metres is at `+32` and the unit xyz direction is the unaligned little-endian f64 triple at `+161`, `+169`, and `+177`. The stored spacing identifies the dimension instance against the history parameter. `D3` is the first direction and `D4` is the second. A missing, duplicate, non-unit, or spacing-inconsistent instance does not supply that direction.

An `moLPattern_c` seed roster is its owned archive list (§2.3). An immediately following `moDerivedCosmeticThread_c` object is a generated child and does not terminate the pattern interval. One structurally valid declared or compact line reference before the next feature object supplies the first linear-pattern direction. Two ordered references supply both directions. When no line-reference layout is present, the `D3` and `D4` display-dimension instances supply the corresponding directions. `D1` and `D3` carry the first count and spacing, while `D2` and `D4` carry the second count and spacing. A unique `moNumberDim_c` and `ParallelPlaneDistanceDim_c` pair may instead carry the first count and spacing. The first parameter-name marker within 128 bytes of each declaration identifies its history parameter; the count is a positive integer and the spacing is a positive length in millimetres. More than two line-reference directions leave the corresponding linear-pattern input unresolved.

An `moCirPattern_c` interval retains its repeated seed through `moCirPatternSurfIdRep_c` generated-surface identity records. A complete identity path whose first component signature identifies the consuming circular-pattern object and whose terminal `feature_source_id` identifies one unique earlier history feature binds that feature as the seed. All matching identity records must agree on that terminal feature; records that disagree name no seed. The interval's axis is one complete `moTempAxisRef_w` nine-scalar carrier in the same feature-input object interval. The declaration starts with `ff ff 01 00`, name length `15` at `+4`, and class name `moTempAxisRef_w` at `+6`. Its nine-scalar body ends at `+311` and uses the exact compact or complete declared boundary described above for `moTempAxisRef_w`. The middle xyz triple at `+263` is the axis point in metres; the final xyz triple at `+287` is the unit axis direction. The first triple is auxiliary, and zero is a valid stream address. All complete carriers in the interval must agree on the origin and direction. Carriers that disagree name no axis. A resolved axis combines with positive `Angle` and `Count` parameters to form the neutral circular pattern. The circular pattern's own object (§2.3) also states its seeds and axis: each entry of its seed list is the map index (§2.2) of a seed feature object, and its axis tail gives a point on the axis and the axis direction. The object holds an integer and an angle parameter object for each of its two directions. The feature's Keywords dimensions list one integer and one angle parameter of the object: the instance count and the angle. An angle of a full turn spreads the count evenly around the axis. What an angle below a full turn spaces is open item EV-39.

An `moMoveFace_c` feature with exactly one `moDirectionSpec_c` declaration and exactly one `moLineRef_w` declaration in its object uses translation mode. Its `D1` scalar is a length stored in metres. The unique unit direction from the declared or compact line-reference layouts is the translation direction, and `D1` is the translation distance. A missing declaration, repeated declaration, or non-unique line-reference direction leaves the motion unresolved.

An `moMoveCopyBody_c` non-copy translation owns one `moMoveCopyBodyData_c` child. The child stores a positive u32 body count followed by that many nonzero u32 feature-local body identities, `ff ff ff ff`, and eight zero bytes. Nine little-endian f64 values form an identity 3 by 3 matrix. Little-endian u64 `1`, three finite origin coordinates, f64 `1.0`, and three finite translation coordinates follow. Coordinates use metres. The non-copy trailer at matrix offset +200 is `01 00 00 00 00 00 01 00`. A non-identity matrix or a different trailer does not use this translation form.

An `moMirrorPattern_c` or `moMirrorSolid_c` component vector uses the duplicated 16-byte marker and complete component-path framing. Such a path carries component provenance. The seed selection is in §2.3. A generated cosmetic-thread child belongs to the pattern output. The mirror plane is an independent operand. A unique compact plane source within the mirror object names its reference-plane feature. The CADIR mirror plane uses a coincident input to that feature when it precedes the mirror, and retains the resolved plane frame. The mirror layout supplies one reflected copy. Its implicit instance list holds overrides; an empty list applies no overrides.

The mirror-plane surface vector uses the same duplicated marker with a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero at marker −8. Its little-endian u32 count at marker −12 either equals the mixed component count or includes one root slot that has no component. The terminal component's feature source identifier and feature-local identity select the surviving face through `FACE_ID_2001`. Exactly one planar face supplies the mirror-plane origin and normal. A proper-rigid transformed plane supplies its transformed origin and normal.

Built-in reference-plane history records have native class `moRefPlane_c` and no dimensions or extra attributes. Within that class, source IDs `2`, `3`, and `4` identify the Front, Top, and Right principal planes.

A classless `Feature` record with native type token `Plane` is a reference-plane record. Legacy compound histories without feature-input classes identify the principal planes by a complete triplet of classless, parameterless, propertyless `Plane` records at source IDs `2`, `3`, and `4`. An incomplete triplet or differing type tokens has no principal-plane identity.

Native-class principal-plane roles require the source IDs `2`, `3`, and `4`. A native-class triplet at source IDs `3`, `4`, and `5` has no principal-plane role. These are history source IDs. The plane records of the feature-input lane (`moCompRefPlane_c`) name a principal plane by its feature number, the feature-input object identifier, which is `3`, `4`, or `5` for Front, Top, or Right in parts that number their feature-input objects from `3`. A classless `Feature` triplet with no source IDs uses its ordered records as Front, Top, and Right only when exactly one complete candidate triplet exists; a history with more than one complete candidate triplet does not bind any of them.

Among classless, parameterless, propertyless history records, `Feature` source ID `1` is the annotations container and `Sketch` source ID `5` is the model origin. Other source IDs are positions in an optional-node sequence rather than role codes.

A classless Keywords `Feature` whose `Type` token is `EquationDriven` is the equation container node. The token is a role code and identifies the container independently of its source identifier, its display name, and its dimension children. The container's dimensions are document-global: an unqualified expression identifier that names no dimension of the referencing feature resolves to the same-named container dimension.

A dimension's Keywords text, of a container or of a feature such as a sketch, can be one literal, a number with an optional unit, followed by the dimension's own name, bare or double-quoted and in any letter case: `0.13Port1 C`, `15°Port1 H`, `5"Lg (E)"`. The name is the dimension's label and no reference to it: the parameter's expression holds no reference to the parameter itself. A container dimension's text before the name is its literal. A feature dimension's bare number is a display in the document's unit; a record that types the dimension, such as its displayed annotation, gives the value, and without one the stored text stays the value. A text that reads another dimension keeps that reference.

The Keywords history stores each dimension's displayed value, not the equation that drives it. The equation manager is in the configuration object stream `Contents/Config-N`, where `N` is a decimal configuration slot. The class declaration `ff ff 01 00 0a 00` + `moRelMgr_c` is followed by a little-endian u16 relation count and that many relation objects, with the objects each relation owns between them. The first relation opens with the class declaration `ff ff 01 00 0c 00` + `moRelation_c`. Every later relation opens with the u16 repeat token of that class, which has bit 15 set. A relation's text follows its class tag as a counted UTF-16LE string: `ff fe ff`, a u8 code-unit count, then those code units. A count byte of `ff` is followed by a u16 count. Six bytes follow the text; byte 1 is `00`, `02`, or `03` and bytes 3 through 5 are zero. Byte 0 is `00`, `01`, or `08` and byte 2 is `00` or `01`; their meaning is not established. The relation's first equation-side object follows them. The first relation's side opens with the class declaration `ff ff 01 00 13 00` + `moRelEquationSide_c`; because that class is declared directly after the relation class, every later side opens with the relation repeat token plus two. A string behind a class token is a relation only when that side token follows its six bytes.

The relation text is one line of the equation manager, in the manager's stored order. A line that opens with an apostrophe is a comment. Any other line is a double-quoted name, `=`, and an expression; an apostrophe outside double quotes ends the expression and starts a trailing comment. A name containing `@` is `dimension@feature` and the line drives that dimension. A name without `@` is a document-global variable. Names inside an expression are double-quoted in the same two forms. A name may be assigned by more than one line, and a line may read a name that a later line assigns. A dimension name in an expression may differ in letter case from the dimension it names. A relation object may also occur in `Contents/Config-N-ResolvedFeatures` with no manager in that section. A part that stores several configuration object streams stores the manager in each.

A relation whose byte 1 after its text is `02` or `03` stores its sides as tokens. A token is a non-empty counted string followed by four little-endian u32 values: a lead word, the token's first and one-past-last character position within its side, and a kind. A quoted name has lead word 1; an operator, a number, and a function name have lead word 8; a trailing comment has lead word 4. A name's range is as long as its text. An operator's range can be wider than its text. The assigned side follows the side class tag and a u16 token count. The assigned name is then repeated as a counted string with no token words. Ten bytes follow, `00 00 00 00 01 00 00 00` and a u16, then the expression side: the equation-side class tag, a u16 token count, and the tokens. A token other than a name is an object of its own class, whose class tag precedes its counted string; an operator's class is `moRelOperator_c`. A side's token count can be 0; it then holds no token, and the stream holds no value beside the line's names.

A global-variable name token directly follows a counted string that holds the variable's evaluated number as decimal text. That string is empty on the assigned side. The number has no unit. A dimension reference opens with the class tag of `moRelDimension_c`, four zero bytes, the class tag of `moDimRefWrapper_c`, and the dimension's value as a little-endian f64: metres, radians, or a count. The dimension's handle objects follow, then its name token: the first counted string after the value that holds the quoted name and whose lead word is 1. The handle objects hold counted strings and, in the first relation of a stream, their class declarations. The wrapper class is declared directly after the relation-dimension class, so its repeat token is that class's plus two. On the assigned side the reference follows the side's tag and count. In the expression it follows the previous token's four words. A global-variable reference opens with the class tag of `moRelGlobalVar_c`, two zero bytes, the class tag of `moGlobalVarRefWrapper_c`, and its handle objects, of class `moCompGlobalVar_c`; the reference stores no f64.

A token's four words are 16 bytes after its counted string, at these offsets from the string's end:

| Offset | Type | Field |
| --- | --- | --- |
| +0 | u32 | token_lead_word |
| +4 | u32 | token_first_character |
| +8 | u32 | token_end_character |
| +12 | u32 | token_kind |

The ten bytes before the expression side follow the repeated assigned name:

| Offset | Type | Field |
| --- | --- | --- |
| +0 | bytes[8] | separator_lead, `00 00 00 00 01 00 00 00` |
| +8 | u16 | separator_word |

A dimension reference whose two classes the stream has already declared is 16 bytes: the relation-dimension class's repeat token, four zero bytes, the wrapper class's repeat token, and the value.

| Offset | Type | Field |
| --- | --- | --- |
| +0 | u16 | dimension_class_token |
| +2 | bytes[4] | dimension_pad, zero |
| +6 | u16 | wrapper_class_token, `dimension_class_token` + 2 |
| +8 | f64 | stored_value |

The name in a token is the name the manager resolved. It can differ from the line's text in letter case, and it differs wholly when the line names a dimension that does not resolve. An assigned name without `@` can be stored as a dimension reference. The value stored on the assigned side is not recomputed from the line and can be the result of an earlier input. In a part that stores several streams it can be another configuration's value while the value stored where the dimension is read is the stream's own, and a whole stream can hold another configuration's values.

A complete native-class roster selects one feature-manager allocation layout. The current layout has `moDocsFolder_c`, `moCommentsFolder_c`, `moSolidBodyFolder_c`, and `moSurfaceBodyFolder_c` at source IDs `7`, `8`, `9`, and `10`. The legacy layout has `moOriginProfileFeature_c`, `moSurfaceBodyFolder_c`, `moSolidBodyFolder_c`, `moDocsFolder_c`, and `moCommentsFolder_c` at source IDs `6`, `9`, `10`, `12`, and `13`. The default-frame layouts have `moDetailCabinet_c`, three `moRefPlane_c` records, and `moOriginProfileFeature_c` at source IDs `1` through `5`. One default-frame layout has classless light nodes at `6`, `7`, and `8`. Another also has `moSolidBodyFolder_c` and `moSurfaceBodyFolder_c` at `7` and `8`, with classless light nodes at `6`, `10`, `11`, and `12`. The origin-at-six layout has `moDetailCabinet_c` at `1`, three `moRefPlane_c` records at `3`, `4`, and `5`, `moOriginProfileFeature_c` at `6`, and classless light nodes at `2`, `7`, and `8`. A layout is valid only when exactly one complete roster matches.

Within the current layout, classless `Feature` source ID `6` is the lights-and-cameras container, `12` is an ambient light, and `13`, `14`, and `15` are directional lights. Within the legacy and origin-at-six layouts, source ID `2` is the lights-and-cameras container, `7` is an ambient light, and `8` is a directional light. Within the default-frame light layout, source IDs `6`, `7`, and `8` have those roles. Within the folders-at-seven layout, source ID `6` is the lights-and-cameras container, `10` is an ambient light, and `11` and `12` are directional lights. Another classless or scene-class light with the same nonempty native kind as the layout's unique ambient-light or first directional-light node has that node's role. A classless payload-free `Feature` whose source identifier a DisplayLists scene-class declaration of a light class binds (§8) has that class and the light role of its tree node, whatever its source identifier and whatever the layout, also when no roster matches; the design layer reads that class as the feature-input reads it. Within a matched layout, a classless payload-free `Feature` at source ID `-1` is the sheet-metal node, and a classless `Feature` with an empty name and no payload is the exploded-views container.

`moConstraintCoincLineParallelPlaneRefplaneData_c`, `moConstraintPerpPlnTanOneCylinderRefplaneData_c`, and `moFacePtRefPlnData_c` store a 97-byte constructed reference-plane frame immediately after the class name. `moFixedRefPlnData_c` uses the same 97-byte extent and either the pairwise-orthogonal form or the repeated-normal form. `moDefaultRefPlnData_c` and `moConstraintPrllPlnTanOneCylinderRefplaneData_c` store the 81-byte minimal frame at the same position. `moFaceRefPlnData_c` stores either 97-byte form or the 81-byte form. `moPerLinePtRefPlnData_c` stores either the 121-byte matrix frame below or the 81-byte frame. Three f64 values at offsets `+0`, `+8`, and `+16` store xyz origin coordinates in metres. Three f64 values at `+24`, `+32`, and `+40` store the unit normal. Byte `+48` is `1` in the 97-byte frame. In the pairwise-orthogonal form, unit in-plane u- and v-axes occupy the unaligned f64 triples at `+49`, `+57`, `+65` and `+73`, `+81`, `+89`; the three basis vectors are pairwise orthogonal. In the repeated-normal form, exactly one of those two triples is a unit vector orthogonal to the normal and the other is codirectional or antiparallel to the normal; the orthogonal triple is the plane u-axis. The 81-byte frame has byte `0` at `+48`, the negated origin as three f64 at `+49`, `+57`, and `+65`, and f64 `1` at `+73`; its normal is `(0, 0, 1)` and its plane u-axis is `(1, 0, 0)`. The frame belongs to the immediately preceding feature object and precedes the next feature object.

An operation `moCompFace_c` body with `40 00` flags at `+6..+7` has its component-path marker at `+104`, with a zero marker tail at `+120..+121`, or, in the extended form, at `+108`, with a zero marker tail at `+124..+125`. A Shell open-face operand uses a counted mixed component path with selector role `03`. The slot count equals the entry count or includes one root slot. The ordered entries keep the persistent face identity that the input-state face join uses. Exactly one matching face resolves the operand.

An `moFaceRefPlnData_c` record may carry the supporting face after its frame as one counted component-path vector. The vector has the duplicated 16-byte component marker, a positive little-endian u32 slot count at marker −12, a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero at marker −8, and two zero bytes at marker +16. Its tagged and identifier-less entries use the compact mixed component-path grammar. The slot count equals the entry count or includes one serialized root slot. Exactly one complete vector in the reference-plane object identifies the supporting face. The final component identifier is the feature-local face identifier, and the final component source is the producing feature. A profile object that holds exactly one declaration of the class between its name and the name of the next feature object, and one complete vector after it, owns that vector as the selection of its supporting face. The first hop of the vector is the supporting face; the hops after it are the faces beside it.

`moConstraintCoincLineAtAnglePlaneRefplaneData_c` and `moConstraintCoincLinePerpPlaneRefplaneData_c` store a 121-byte matrix reference-plane frame immediately after the class name. Its origin, normal, and byte `1` use offsets `+0` through `+48` of the 97-byte frame. A right-handed orthonormal 3×3 matrix occupies the unaligned f64 fields at offsets `+49` through `+113` in row-major order. The first matrix column is the plane u-axis, and the third column is codirectional with the stored normal.

When no data-class anchor selects a reference-plane frame layout, every structurally valid encoding in the feature interval participates in one uniqueness check. A valid 121-byte matrix frame owns the 97-byte prefix at the same byte offset; the prefix is not a separate fixed frame. A valid 97-byte pairwise-orthogonal or repeated-normal fixed frame is one candidate at its byte offset. A compact candidate whose byte range overlaps a valid matrix or fixed candidate is nested in that frame and is not an independent candidate. Distinct non-nested frames at different offsets leave the reference plane unresolved.

A valid 121-byte angular frame whose byte range overlaps a valid matrix or fixed frame is nested in that frame and is not an independent candidate.

An offset reference-plane object may store two ordered frame records using the same or different frame layouts. The first frame is the constructed plane and the second is its support plane. Their normals are codirectional, and the support origin equals the constructed origin plus `D1` times the constructed normal. A support frame that does not identify another reference-plane object denotes the coincident planar face. When the second frame is omitted, the same translation recovers the support plane from the constructed frame.

The `moConstraintMidPlaneRefplaneData_c` class declaration is followed by an eight-byte body prefix, an f64 geometric tolerance, an f64 signed plane distance in metres, and an xyz unit normal as three f64 values. The body prefix is opaque to plane construction and may be zero or nonzero. The resulting plane satisfies `normal · position = distance`. The record does not store an independent in-plane axis. A coordinate frame chosen to represent this plane is not the profile orientation; an attached profile uses the in-plane basis and origin from its component reference-plane placement.

A reference-axis data class stores an 88-byte axis frame immediately after its class name. `moLineAxisData_c`, `moPlaneInterAxisData_c`, `moSurfaceAxisData_c`, and `moTwoPtsAxisData_c` use this layout. Two endpoint xyz triples occupy offsets `+0` through `+40` as little-endian f64 values in metres. Two finite f64 scalar fields occupy `+48` and `+56`. A unit direction xyz triple occupies `+64` through `+80`; it is codirectional with the endpoint delta. The frame belongs to the reference-axis feature interval containing the data-class declaration. The canonical axis origin is the closest point on the endpoint line to the model origin, expressed in millimetres.

A zero-origin angular reference-plane frame stores redundant normal z and y components as two f64 values, followed by byte `1`, an unaligned xyz unit u-axis, an xyz unit normal, and an xyz unit v-axis. The three vectors begin 17, 41, and 65 bytes after the first redundant component and are pairwise orthogonal. Normal x is zero; the redundant components equal normal z and y. Twenty-four zero bytes and f64 value `1` terminate the 121-byte frame.

A compact reference-plane frame stores xyz origin coordinates in metres at offsets `+0`, `+8`, and `+16`, normal x and y at `+24` and `+32`, and the complete xyz unit u-axis at `+40`, `+48`, and `+56`. Byte `+64` is zero. V-axis x and y are unaligned f64 values at `+65` and `+73`, and byte `+81` is zero. The omitted v-axis z and normal z are the unique values that make u and v unit and orthogonal and make `normal = u × v` while preserving the stored normal components.

Legacy coordinate-frame groups without serialized plane-reference wrappers contain three consecutive `moRefPlane_c` history records followed by three consecutive `moRefAxis_c` records. All six history ordinals and source IDs are consecutive. The axes use ordered plane pairs `(0,1)`, `(0,2)`, and `(2,1)` in axis-record order. The three axis directions form the ordered right-handed relations `d0 = d2 × d1`, `d1 = d0 × d2`, and `d2 = d1 × d0`. If two stored axis lines are perpendicular and intersect, their intersection point and the applicable relation define the third axis line.

Each `PMISemanticDataDB` dimension uses `cadText` value `<dimension-name>@<feature-name>` to identify its owning history parameter. `dimItems` is a one-element array whose element is a `DimSemData` map. The binding is valid when the feature name is unique and all records for the same owner and dimension name encode one equivalent semantic dimension with the same subtype, value, precision, display text, and flags. `Linear`, `Diameter`, and `Radial` values are f64 metres. These values supply history dimensions when the Keywords record omits them; an explicit Keywords dimension has precedence. Precedence decides which dimension a parameter is, not which number it holds. Keywords stores a dimension as the text the document displays: a number in the document's length unit or in degrees, rounded to the display precision, with no unit, so `11` is 11 mm in one document and 10.9985 in in another. Where a `Linear`, `Ordinate`, `Diameter`, `Radial`, or `Angle` record and the Keywords text are the same value, the record supplies the parameter's value and kind: the length in millimetres or the angle in radians, to the record's full precision. They are the same value when the decoded Keywords number times 0.001, 0.0254, or 1 equals the record's metres to one part in 10⁹; when a real Keywords number equals an `Angle` record's radians; or when the number the text opens with, after a `<MOD-DIAM>` or `R` modifier, is the record's value in millimetres, inches, metres, or degrees rounded to the decimal places the text shows. A fraction (`17/32"`, `2 3/4"`) is exact and has no rounding. A parenthesized note after the number is a comment: `<MOD-DIAM>3.7(72t gear)` displays 3.7. Text with an operator (`+`, `-`, `*`, `/`, `^`, `=` or `,`) anywhere else after the number, or with an exponent, is an expression or a raw scalar and is never such a display. In a document whose length unit is read, a bare number is exactly the record's metres or its value in that unit, or is that value rounded to the places the text shows and to no coarser places than the document's length precision; in a document whose length unit is not read, the exact form takes any of the three units and a rounded number has to be explained by exactly one of millimetres, inches and metres. A record the Keywords text contradicts leaves the parameter as Keywords gives it; a sheet-metal bend-allowance factor displayed `0.35` beside a `Linear` record of zero is one. The parameter's expression becomes the literal of that value (`279.4mm`, `<MOD-DIAM>12.7mm`, `R25.4mm`, `0.5rad`), keeping the diameter or radius modifier the Keywords text had; the Keywords text itself stays in the native history. The records are the document's, one per dimension, and Keywords, the record and the `ResolvedFeatures` scalar can all describe a configuration other than the one whose body is stored: in a part with several configurations a refined length is exact for what the document displays and is not thereby the active body's. A configuration's evaluated value has the kind of its parameter, so each configuration's value of a refined parameter is kept in step: a value equal to the parameter's displayed value becomes the refined value; a value already of the refined kind is the configuration's own `ResolvedFeatures` length or angle and is kept; a real or integer is that configuration's display, in the unit the parameter's display was in (millimetres, inches, metres, or degrees), and is converted; and when no single unit explains the parameter's display, as for a zero, such a number is removed.

A dimension with no `PMISemanticDataDB` record can still have its exact value in the equation manager of the active configuration's `Contents/Config-N` stream, which stores an f64 beside each dimension a line drives or reads. The stream is the one the active configuration's lines are read from, as the next paragraph states. The stored value has no subtype: it is metres, radians, or a count. It refines the parameter under a stricter agreement than a record's, for a length only. The value used is the one stored where a line reads the dimension, when every line of the stream that stores one stores the same f64; lines that disagree give none. A dimension for which no reading line stores a value takes the value on the assigned side of the line that drives it, when every driving line stores the same one. The assigned side can hold an earlier input. The stored number is the parameter's length when the decoded Keywords number times exactly one of 0.001 and 0.0254 equals it to one part in 10⁹, or when the number the text opens with is the stored value in exactly one of millimetres and inches, rounded to the document's length precision, the number of decimal places the units table states beside the length unit (§2 "The u16 a `moLengthUserUnits_c` adds after its base"). A length text shows no more places than that precision, whether the document drops trailing zeros or writes every length at exactly that many places, so in a document of two places `8` is 8.00 and shows neither an earlier input of 8.3 mm nor a stored 7.823 mm. A full-precision literal, a raw scalar, a count, and a revolution number carry decimal places of their own. A fraction is exact. The stored number is not a length when it equals the decoded number itself, which is how a count, a ratio, and radians are stored, or when both units explain it, as for a length near zero. A rounded display also has to exclude the other readings: when the text at its own places equally shows the stored number itself or the stored number in degrees, as `0.02` shows both 1/64 in and 0.0227°, the parameter is left as Keywords gives it unless Keywords already made it a length. A parameter Keywords made an angle is left alone. A parameter bound to a PMI record never takes the manager's value, whether or not its record agrees with its display. The expression and each configuration's value follow as for a record. A configuration other than the active one whose value equalled the displayed value therefore takes the active configuration's exact value. Its own stream's stored value is not consulted and usually differs: such a value is the active configuration's, typed, and is not that configuration's own.

The active configuration's equation-manager lines are parameter expressions. A line is evaluated as SolidWorks evaluates it: every operand is a number in document units, a length in the document length unit, an angle in degrees, and a count or a global variable as itself; `round` rounds to the nearest whole number, and `int` truncates a positive number, except that a number within 256 machine epsilons of a whole number, relative to it, is that whole number, because an angle stored in radians reads in degrees a few ulps off (a stored 1° reads as 1.0000000000000022°, and `int(1 / "Min_count@Clipboard")` is 1 in the manager's stored sequence). The trigonometric functions take and give the unit the document's Angular Equation Units setting names, degrees or radians (DI-43). The manager also states the document length unit: a driven length line that reads no dimension stores its value in metres beside an expression whose number is in document units, and the unit is their quotient, a millimetre, centimetre, metre, inch, or foot, when every such line gives the same one; a line whose number differs between two trial units holds a literal with its own unit and is not used. The lines read are those of the stream whose `N` is the active configuration's `SourceIndex`; a part whose only manager is in one stream reads that stream. A name resolves to the parameter it names in the same letter case, else to the one parameter it names ignoring letter case; a name two parameters bear resolves to none. A global variable that a line assigns and that no parameter bears, ignoring letter case, is a user parameter of the part's definition: where the line is one literal, of the quantity the literal's unit states, or dimensionless, with the literal's value; otherwise dimensionless, with the line's right-hand side as its expression. A line that reads a name states the expression of the parameter it assigns, and its trailing comment becomes the parameter's comment; the parameter's kind and value stay the ones its dimension states. Where every name resolves and every construct translates, the expression is the neutral tree of §5.13's unit-blind rule: a bare number or global variable that is an operand of `+` or `-` beside a length, or the whole expression of a length, is in the definition's length unit, and beside an angle or as an angle's whole expression in degrees. A count is the line's number rounded to the nearest whole number with ties away from zero, a number within a billionth of a half counting as the tie (`"width"/2` with `"width"` 29 drives a count of 15). A count's tree is `round` of the line, except a line that is one reference to a count; `round` has no such band, so the two differ for a number within a billionth below a half, where the agreement test below states the line as source text. A tree that is one reference is stated as it is. Any other tree is stated where its evaluation over the decoded values of the parameters it reads equals the parameter's decoded value, as part 10 compares a cache with its expression, and where each parameter it reads whose value the relation stores beside the name has that value as its decoded value to one part in 10⁹. Evaluated over the values a relation stores beside the names it reads, each line gives the value of the dimension it drives. A decoded value can differ from the value stored beside the name: the display rounds it, a later line drives the dimension and the relation stores the earlier value, or the stream holds another configuration's values (DI-78). A tree over such a value states the line as source text even where the numbers agree. Any other line is SolidWorks source text in which each name that resolves is a reference, except a line that is one resolved name, which is one text token holding the whole line. A line is not read when it is not a quoted name, `=`, and an expression, when two lines assign its name, when its assigned `dimension@feature` names no parameter, or when it assigns a reference dimension. In a part with several streams that hold lines, no line is read when the active configuration has no single stream or its manager is not read, and a line is not read when another such stream is not read or does not hold exactly one line that assigns the same name with the same right-hand side. A line may read a dimension of any feature, a later one included; a line on a dependency cycle, one that reads the name it assigns included, states a cycle of the document. The manager evaluates its lines in stored order, so a line that reads a dimension a later line drives reads the earlier value, and stores that value beside the reading.

Each configuration has its own equation manager, in the `Contents/Config-N` stream whose `N` is that configuration's `SourceIndex` or Keywords `id`, and Keywords displays the active configuration's dimensions only. An inactive configuration's value that equals the parameter's value, for a parameter that a line of its stream drives or reads, is replaced by the value the stream establishes, when that value differs from it. A line that drives a dimension and also reads it stores the dimension's input beside that reading, not its result. The stream establishes the f64 stored where a line that does not drive the dimension reads it, when every line that reads the dimension stores one and all store the same one; lines that disagree, or a reading line with no stored value, establish nothing. When no line other than its drivers reads the dimension and exactly one line drives it, the stream establishes that line evaluated once, as above, over the values stored beside its own references, each in its parameter's kind. When several lines drive the dimension and, in the stored order, every one after the first reads it, the values stored beside them show that the manager evaluates them in that order, each refining the value the one before gave, though the stored order is not an evaluation order in general: a line between two of them stores the earlier value beside the dimension. The stream then establishes the last of them evaluated once over the values stored beside its own references, provided every line after it that reads the dimension stores that value; the read side is not otherwise used. Several drivers that are not such a chain, or two at one position, are treated as above, which establishes a value only from the read side. The value on a driving line's assigned side is not used, because it can hold an earlier input. A stored number is a millimetre length of its metres, an angle of its radians, a real as itself, or a count when it is whole. A parameter is replaced only where it is anchored: the same rule applied to the active configuration's stream gives the parameter's value, the value is not a zero, which every unit gives alike and a display rounded to no places can show for a small value, and, when the value is a line's evaluation, every dimension read by a line that drives the parameter is anchored. The document length unit is the one the manager gives as above. When the manager gives none, it is the trial unit, millimetre or inch, in which a line of the active stream reproduces its parameter's value while the other unit does not, counting only a parameter that exactly one line drives and no line reads, and only when no such line names the other unit. A value that is not the parameter's, and a value of a parameter no line of the stream drives or reads, is kept. The decode reports how many values it keeps that a line of their stream drives or reads and that are not replaced or equal to the established value; with no active stream, or one with no lines, that is every such value.

Before that, an angle whose value in the active configuration's snapshot is a rounded display takes the value the active stream establishes for it, as above: Keywords displays an angle in degrees at the document's angular precision and drops trailing zeros, so the bearing's cage span reads `0°` where every stream stores 0.001°. The display must be that value at the finest number of decimal places any angle display of the document shows (a number with that many places, within half a unit in the last), and the stream must confirm the value: a line that does not drive the parameter reads it, or the first line that drives it, in stored order, stores it. A line stores the parameter's value from before the line runs, so the first driving line stores what the last rebuild left, and a later one an earlier line's output. The active stream is the one whose `N` is the active configuration's slot. A parameter with dependencies keeps its expression, and the parameter must hold the display or the established value. The parameter takes the value and its literal as its expression, and every configuration value equal to the display takes the value, which is the copy rule above.

A legacy-prefix 140-byte relation-display profile curve has native code `1`, profile locus `04 00 02 00`, role and state u16 `1` at marker +27 and +29, selector `00 00 80 bf 00 00 04 00` at marker +31, f64 `1` at marker +48, distinct u16 endpoint ordinals at marker +56 and +58, u32 `1` at marker +60, f64 `-1` at marker +64, and zero bytes from marker +72 through +119. Its header at marker +5 is eight `ff` bytes and its shared selector at marker +13 is `00 00 80 bf`. Its typed relation continuation stores a nonzero, non-null u16 at marker +120, a nonzero, non-null two-byte selector at marker +122, four zero bytes at marker +124, two distinct nonzero, non-null two-byte selector tags at marker +128, and `ff fe ff 02 44 00 31 00` at marker +132. The endpoint ordinals are zero-based positions in the complete feature-local marker roster. A selected relation marker makes the curve a display carrier; selected coordinate-bearing points are required before the same layout can define a neutral line.

### Wrap scalar records

The `moEmboss_c` object carries a named feature and a scalar record after the UTF-16 name. The scalar record starts with f64 `2`. Its compact form has a scalar at +55, a high-bit u16 class token at +63, u32 `30` at +65, and an empty Unicode CString at +69. Its expanded form has the scalar at +63, the token at +71, the marker at +73, and the empty text at +77. The scalar is finite.

### 2.1 SWIFT semantic PMI

A `SWIFT/ConfigN-SchemaM` stream contains one GDT-analysis part object. The
part object begins with the Pascal string `Entity`, the Pascal string
`PrizMetrik.GdtAnalysisSupport.GdtPart`, an assembly-name Pascal string, and a
u32 LE object version. A Pascal string is one u8 byte length followed by that
many UTF-8 bytes. The complete stream can contain other data before and after
the part object. Exactly one complete part object selects the semantic graph.

Each entity has this header and terminator:

| Field      | Encoding                  | Semantics                  |
| ---------- | ------------------------- | -------------------------- |
| marker     | Pascal string `Entity`    | Entity start               |
| class      | Pascal string             | Qualified runtime class    |
| assembly   | Pascal string             | Runtime assembly name      |
| version    | u32 LE                    | Serialization version      |
| sections   | section sequence          | Typed fields and relations |
| terminator | Pascal string `EndEntity` | Entity end                 |

Entity sections use these grammars:

| Start token      | Counted values                                                                                       | End token           |
| ---------------- | ---------------------------------------------------------------------------------------------------- | ------------------- |
| `Strings`        | u32 LE count; Pascal-string key and Pascal-string value                                              | `EndStrings`        |
| `Integers`       | u32 LE count; Pascal-string key and i32 LE value                                                     | `EndIntegers`       |
| `Doubles`        | u32 LE count; Pascal-string key and f64 LE value                                                     | `EndDoubles`        |
| `Features`       | u32 LE count; feature ID and type Pascal-string pairs; owned entity definitions follow the roster    | `EndFeatures`       |
| `Annotations`    | u32 LE count; annotation ID and type Pascal-string pairs; owned entity definitions follow the roster | `EndAnnotations`    |
| `RelatedObjects` | u32 LE count; relation name and type Pascal-string pairs; one entity for each pair                   | `EndRelatedObjects` |

The part `Features` section owns the semantic feature definitions. The part
`Annotations` section owns the semantic annotation definitions. Other feature
and annotation rosters reference these part-owned identities. A
`GdtAppliedDatumCollection` owns its ordered `GdtAppliedDatum` objects through
`SubAnnotationN` related objects. Each applied datum references one part-owned
`GdtDatum` annotation. The relation names `PrimaryDatums`, `SecondaryDatums`,
and `TertiaryDatums` set datum precedence 1, 2, and 3. The applied datums of one
collection are one common datum. CADIR decision: a tolerance does not transfer
where a member of a common datum references no datum of the part.

A `GdtPattern` owns its ordered members through the `SubFeatures`
`GdtAppliedFeatureCollection`. Each `SubFeatureN` related object is one
`GdtAppliedFeature` with one feature reference. An annotation that references
the pattern applies to these member feature identities in collection order.
Nested patterns apply the same rule recursively.

A `GdtPosition` that references a `GdtCompoundHole` selects the non-empty
`CadIdentifier` values owned by its applied `GdtCylinder` children in
`SubFeatures`. The compound's `CadReferences` collection aggregates child
identifiers. Each child feature's class determines its role. Repeated paths to
one child identify the same feature.

GDT-analysis double fields use millimetres for lengths and radians for angles.
`Tolerance` is the geometric-tolerance magnitude. A tolerance with no such field
of at least 0 transfers without a magnitude. `Nominal`, `LowerLimit`,
`UpperLimit`, `MinusTolerance`, and `PlusTolerance` are dimension values. A
signed `MinusTolerance` is already the lower deviation. A zero `Nominal` with
an absent or zero integer `Dimension` is an omitted nominal sentinel, not a
zero-length dimension. A nonzero `Dimension` retains zero as the dimension
value. `ToleranceLowerTier` is the lower segment of a composite surface-profile
tolerance. A zero `LowerLimit` or `UpperLimit` is an omitted limit sentinel and
does not replace a zero `MinusTolerance` or `PlusTolerance`. A nonzero limit
supplies the corresponding deviation relative to the recovered nominal when
the tolerance field is zero.

SWIFT rendered strings use bytes `ff fe ff`, a u8 UTF-16 code-unit count, and
that many UTF-16LE code units. In a rendered dimension string,
`<MOD-DIAM>` or `<HOLE-DEPTH>` followed by optional whitespace and a positive
decimal literal marks an explicit diameter or hole-depth nominal in the
document display length unit. The number of digits after the decimal point
equals `BlockToleranceDecimalPlaces` on the corresponding `GdtDiameter` or
`GdtDepth`.

An omitted `GdtDiameter.Nominal` is recoverable from the rendered literal and
the applied nominal geometry. Feature references traverse direct child feature
references and `SubFeatures` applied-feature collections recursively. A
`GdtCylinder` contributes twice `NomCylinder.R`; a `GdtSphere` contributes
twice `NomSphere.R`. Reachable diameter contributors agree when their absolute
difference is at most the greater of `1e-5` millimetres and `1e-9` times their
largest absolute value or one millimetre. The rendered literal binds when
rounding this geometric diameter in a SolidWorks display length unit to
`BlockToleranceDecimalPlaces` produces the literal. Conversion of every
matching literal and unit must produce one millimetre value; multiple values
leave the nominal absent.

When no rendered literal binds, the common diameter of all reachable
contributors supplies the evaluated nominal. This applies to direct features,
patterns, and compound holes. A binding rendered literal has precedence over
the unrounded evaluated geometry. A compound stack containing different
diameters remains unresolved; the decoder does not select one contributor by
position or magnitude. An empty `SubFeatures` collection contributes no
geometry. A `CadRef` whose `CadIdentifier` string is empty contributes no
topology identity or nominal geometry. A rendered literal binds to applied
nominal geometry.

The non-empty `CadIdentifier` form is `<lane>:<suffix>`. The lane prefix is
local to the SWIFT schema lane. The active partition contributes one sequence
index from its `00 0e` bridge, `00 10` edge-use, and `00 12` vertex-use
records. Each sequence selects its record attribute, and that attribute binds
to the emitted primary face, edge, or vertex with the corresponding identity.
The sequence index is checked before any emitted-arena suffix index. A
sequence with no emitted or unique primary target is unresolved and blocks
arena fallback; a sequence shared by different primary targets is unresolved.
Only a suffix absent from the sequence index may use a unique body, edge, or
vertex identity suffix. Supporting geometry and boundary identities do not
bind directly. A missing, non-decimal, duplicate, or non-primary identity
retains the source `ShapeAspect` target.

A `GdtDiameter` on a multi-diameter counterbore pattern pairs with a
`GdtCounterBore` annotation whose non-cylinder feature-reference set equals the
diameter annotation's feature-reference set. The counterbore annotation's
direct cylinder defines the counterbore diameter. Contributors equal to that
diameter are removed from the diameter annotation's reachable geometry. At
least one contributor must be removed, and every remaining contributor must
agree. Their common value is the hole diameter. The rule does not depend on
cylinder order or relative magnitude.

An omitted `GdtDepth.Nominal` uses the same rendered-literal binding. Each
reachable `GdtCylinder` contributes the axial distance from its `NomBottom`
plane origin to its `NomTop` plane origin. `NomCylinder.I`, `J`, and `K` must
form a unit vector, and the complete top-to-bottom displacement must be
parallel to that vector. All reachable cylindrical contributors must agree. If
the annotation also references one direct operation-specific `GdtCylinder`,
that cylinder's axial distance supplies the nominal when no rendered literal
binds. A binding rendered literal has precedence because it carries the
displayed nominal rather than the unrounded evaluated geometry.

A `GdtDepth` with nonzero `IsThreadDepth` uses the positive `ThreadDepth` of
its direct `GdtCylinder`. The cylinder must have nonzero `IsThreaded`; ordinary
cylinder depth does not replace the named thread-depth field.

A counterbore-depth annotation can reference the counterbore bottom as a
direct `GdtPlane` instead of referencing the counterbore cylinder. It pairs
with a `GdtCounterBore` annotation whose non-operation feature-reference set is
identical. The counterbore annotation has one direct `GdtCylinder`, and the
depth annotation has one direct `GdtPlane`. The plane's `NomOrigin` equals the
cylinder's `NomBottom` origin, the origin lies on `NomPlane`, and the plane
normal is parallel to the cylinder axis. The cylinder's axial top-to-bottom
distance supplies the depth. Multiple valid sibling cylinders must agree.

An omitted `GdtDistanceBetween.Nominal` with `ComputeAnswerBy` zero,
`Direction` 4, `NormalTo` 1, and an identity `NominalTransform` uses its unit
`DirectionVector` and exactly two applied features. Identity requires exact
identity-matrix entries and zero translation. A `GdtPlane`,
`GdtIntersectPlane`, or `GdtBestfitPlane` contributes the projection of
`NomPlane.X`, `Y`, and `Z`
when its unit normal is parallel to the direction. A direct `GdtCylinder` or
`GdtCone` contributes the projection of its nominal-axis origin when its unit
axis is perpendicular to the direction. A `GdtCompoundHole` recursively uses
its cylindrical and conical axes; all such axes must have one common
projection. Support planes do not define the compound-hole location. The
positive absolute difference between the two feature projections is the
location nominal.

When `FeatureFosUsage` and `OriginFeatureFosUsage` are both 2, a directional
distance can pair one `GdtCompoundClosedSlot3D` with one descendant
`GdtCylinder`. `NomClosedSlot.LongitudeI`, `LongitudeJ`, and `LongitudeK` form
a unit vector parallel to the measurement direction. The cylinder diameter
equals `NomClosedSlot.Width`, its unit axis is parallel to the slot normal, and
its origin lies on the slot longitude at `(Length - Width) / 2` from the slot
origin. Under these invariants, the positive `NomClosedSlot.Length` is the
location nominal.

An omitted `GdtWidth.Nominal` is the positive millimetre `Width` field of its
applied nominal slot geometry. `GdtCompoundWidth` uses
`NomCompoundWidth.Width`, and `GdtCompoundClosedSlot3D` uses
`NomClosedSlot.Width`. Feature references use the same recursive direct-child
and `SubFeatures` traversal. All reachable width contributors must agree.
`NomHeight` and `NomLength` are feature extents and do not define the width
dimension.

An omitted `GdtRadius.Nominal` is the positive millimetre radius of its
applied semantic geometry. `GdtFillet` uses its `Radius` field,
`GdtCylinder` uses `NomCylinder.R`, and `GdtSphere` uses `NomSphere.R`.
Feature references use the same recursive traversal, and all reachable radius
contributors must agree.

An omitted `GdtLength.Nominal` applied to a `GdtCompoundClosedSlot3D` is the
positive millimetre `NomClosedSlot.Length`. Feature references use the same
recursive traversal, and all reachable length contributors must agree.

Compound-hole size annotations reference the complete hole feature or pattern
and the operation-specific nominal geometry as separate direct features. An
omitted `GdtCounterBore.Nominal` is twice `NomCylinder.R` from its direct
`GdtCylinder` feature. It does not use cylinders reached through the companion
pattern. An omitted `GdtCounterSinkAngle.Nominal` is `NomCone.FullAngle` in
radians from its direct `GdtCone` feature.

An omitted `GdtCounterSinkDiameter.Nominal` is the top diameter of its direct
`GdtCone`. `NomCone.X`, `Y`, and `Z` define the cone apex, and `NomCone.I`,
`J`, and `K` define its unit axis. The `NomTop` plane origin lies on that axis,
and the plane normal is parallel to the axis. If the axial apex-to-plane
distance is `h` and `NomCone.FullAngle` is `a`, the diameter is
`2 h tan(a / 2)`. The axis and plane-normal vectors must be unit vectors, the
complete apex-to-plane displacement must be axial, and `a` must be positive
and less than pi.

The geometric-tolerance classes map by their suffix: `GdtStraightness`,
`GdtFlatness`, `GdtRoundness`, `GdtCircularity`, `GdtCylindricity`,
`GdtCoaxiality`, `GdtLineProfile`, `GdtSurfaceProfile`,
`GdtCompositeSurfaceProfile`, `GdtAngularity`, `GdtPerpendicularity`,
`GdtParallelism`, `GdtPosition`, `GdtConcentricity`, `GdtSymmetry`,
`GdtCircularRunout`, and `GdtTotalRunout`. Dimension classes include
`GdtDiameter`, `GdtRadius`, `GdtAngle`, `GdtAngleBetween`,
`GdtCounterSinkAngle`, `GdtDistanceBetween`, `GdtWidth`, `GdtLength`,
`GdtDepth`, `GdtCounterBore`, and `GdtCounterSinkDiameter`. `GdtCounterBore`
and `GdtCounterSinkDiameter` state diameters.

A `GdtDistanceBetween` or `GdtAngleBetween` measures between its feature
references. With exactly two references, the targets of the first reference are
the first side and those of the second the second side. `first_side` states the
count of the first side's targets where each reference names one or more and
the two reach no feature in common.

A `GdtDiameter` with one direct feature reference whose declared class matches
the referenced `GdtSphere` entity defines a spherical diameter. A `GdtRadius`
with one such direct feature reference defines a spherical radius.

`GdtPosition.ZoneType` value `2` defines a spherical tolerance zone.

`GdtParallelism.IsTangentPlane` stores the tangent-plane modifier state: `0`
clears it, and `1` sets it. `GdtParallelism.IsFreeState` stores the free-state
modifier with the same encoding for values `0` and `1`.

The integer field `Modifier` uses `0` for no material requirement, `1` for
maximum material requirement, and `2` for least material requirement. The same
values apply to `GdtAppliedDatum.Modifier`. `ProjectedZoneEnabled` selects the
millimetre value in `ProjectedZoneValue`. `IsMaxTolerance` selects the
millimetre value in `MaxTolerance`. `PerUnitAreaType` value `0` defines a
rectangular unit from `PerUnitAreaLength` and `PerUnitAreaWidth`; value `1`
defines a circular unit from `PerUnitAreaDiameter`.

The bytes before the GDT-analysis part object hold the presentation archive: a
u32 LE schema version and an MFC `CArchive` serialization (§2.2) of one
`moSwiftSchema_c` object. The archive head declares `moSwiftSchema_c`,
`moNodeName_c`, and `moDetailFolder_c` in that order and writes the folder's
name object, so these classes take map indices 1, 3, and 5, and a name object
opens with tag `0x8003`. The folder writes its display lists. A display list
is a u16 LE item count and that many display objects. The first list holds the
geometric-tolerance displays: its first item declares `moDisplayGtol_c` at map
index 8, and each later item opens with that class's tag. The u16 LE count of
the second list ends the last geometric-tolerance display; the second list
holds the datum-tag displays, and the first item of a non-empty second list
declares `moDisplayDatumTag_c`.

| Offset | Field                                                         |
| ------ | ------------------------------------------------------------- |
| +0     | u16 LE geometric-tolerance display tag `0x8008`               |
| +2     | u16 LE display word                                           |
| +4     | u32 LE display body word `6`                                  |
| +8     | u16 LE compound geometric-tolerance tag `0x800a`              |

A named presentation object carries the named-object header of §2.3. A
positive semantic `UserAttribute` equals the object identifier of the
presentation object whose name equals the entity's `ObjectName`.

A `moSwiftFR_c` object references one presentation object. Every
`moSwiftFR_c` object after the class declaration uses one class tag. One object
identifier has one timestamp.

| Offset | Field                                            |
| ------ | ------------------------------------------------ |
| +0     | u16 LE `moSwiftFR_c` class tag                   |
| +2     | u32 LE referenced presentation object identifier |
| +6     | u32 LE reference timestamp                       |

A feature path is a u16 LE count *n* from 1 through 8 and *n* `moSwiftFR_c`
objects. The first object names the outermost feature, such as a pattern; each
later object names a member of the feature before it. The feature paths of one
geometric-tolerance display are suffixes of its longest path. A path object
identifier selects the semantic feature whose `UserAttribute` equals it, or
else the one semantic feature whose `ObjectName` equals the presentation
object's name.

A frame row stores its characteristic as the framed string `<GTOL-name>`:
`POSI` position, `PERP` perpendicularity, `PARA` parallelism, `ANGULAR`
angularity, `FLAT` flatness, `STRAIGHT` straightness, `CIRC` roundness, `CYL`
cylindricity, `SPROF` surface profile, `LPROF` line profile, `CONC`
concentricity, `SYMMETRY` symmetry, `SRUN` circular runout, and `TRUN` total
runout. The same framed-string slot also stores `<IGTOL-FLAT>`.
The display's `moGtolData_c` object writes four adjacent framed
strings: the two between-extent labels, the frame template, which contains
`<Gtol>`, and the note below the frame. A display depicts the semantic
geometric-tolerance annotations that directly reference a feature on its
longest path when their characteristics equal the characteristics of its rows
as a multiset. A composite surface profile with a lower tier supplies two
`SPROF` rows, the upper tier first.

The strings after a row's tolerance literal and before the next row or the
four-string block are its compartments. A compartment string that equals the
`DatumIdentifier` of a semantic `GdtDatum` names a datum reference; datum
references take precedence in row order, and a `<MOD-` token after one
modifies it.

A geometric-tolerance display without a feature path attaches to faces through
`moFaceRef_c` objects (§2.3). A first hop of class `moSimpleSurfIdRep_c`,
`moFromSktEntSurfIdRep_c`, `moFilletSurfIdRep_c`, `moThinOffsetSurfIdRep_c`,
`moEndFaceSurfIdRep_c`, `moThinClosingSurfIdRep_c`, `moUnBendSurfIdRep_c`,
`moBendEndSurfIdRep_c`, `moWzdHoleSurfIdRep_c`,
`moFromSktEnt3IntSurfIdRep_c`, or `moEndFace3IntSurfIdRep_c` names the faces
whose `FACE_ID_2001` identity (§5) is its `moFR_c` feature identifier, its
first own u32 as the feature-local face identity, and its remaining own u32
values as the ordered path fields. Such a display
depicts the semantic geometric tolerances of its rows' characteristics that
target a face its references select, when their characteristics equal those
of its rows as a multiset.

Class map indices rise in declaration order (§2.2). When the archive declares
as many identity-representation classes as there are class tags that open a
hop, the sorted tags name those classes in declaration order. The tags that
open `moFaceRef_c` and `moEdgeRef_c` objects name the declared reference
classes in the same way. A reference tag otherwise names the one reference
class whose declaration lies between the identity classes with the next lower
and next higher indices.

### 2.2 Object stream class map

`Contents/Config-N` and `Contents/Config-N-ResolvedFeatures` are MFC `CArchive` serializations. The other SW Objects streams (`Contents/CnfgObjs`, `Contents/CMgr`, `Contents/Config-N-ModelHeader`, `Contents/Definition`) use the same class declaration. An object is written as a class tag followed by the object's body; the body's layout belongs to its class and carries no length, so a body cannot be skipped without knowing its class.

| Tag (little-endian u16)            | Meaning                                                                     |
| ---------------------------------- | --------------------------------------------------------------------------- |
| `ff ff`, u16 schema, u16 *n*, *n* ASCII bytes | new class: its schema number and run-time class name; an object of it follows |
| `0x8000 \| index` (index < `0x7fff`) | an object of the class at map `index`                                       |
| `0x7fff`, then u32 `0x80000000 \| index` | an object of the class at map `index`, in a map whose indices reach `0x7fff` |
| `00 00`                            | null object (MFC's form)                                      |

A `suObList` object is an MFC `CObList`: a u16 element count, then that many objects. The root class `moPart_c` has one object, the one its declaration opens.

A new class takes the next map index, and the object that follows its declaration takes the index after it. A body field that refers to an object already written stores that object's map index as a little-endian u16 with bit 15 clear, or, for an index of `0x7fff` or above, as `ff 7f` followed by the index as a little-endian u32. The index can name an object of the `Config-N` stream from the `ResolvedFeatures` stream, because the two streams share one map. A field that refers to a later object holds that object, written in place.

A class tag is followed by the first field of the object body. The map-entry rule below selects class tags in bytes that no rule reads.

Unicode strings inside a body are `ff fe ff`, a length byte, and that many UTF-16LE code units; a length byte of `ff` is followed by a u16 length.

Classes and objects share one map counter. A new-class declaration takes the next index for the class and the one after it for the object it opens; a class tag takes the next index for the object it opens. One map spans `Contents/Config-N` and `Contents/Config-N-ResolvedFeatures`: the `ResolvedFeatures` stream begins with a u32, the map count at which `Config-N` ended, and a u16, and its first declaration takes that count as its index. A `ResolvedFeatures` stream that instead opens with a class declaration, or, in a compound-file part, with a u16 and then a class declaration, carries no map count. The compound-file stream continues the `Config-N` map: its first declaration takes the index at which `Config-N` ends. A stream that opens with a class declaration starts a map of its own and declares `moNodeName_c` itself. The u16 after the map count is the number of top-level objects in the stream minus two. A stream can end with four zero bytes after its last object, a stream whose last object is a favourite handle can end with the eight bytes i32 `-1` and u32 `0` after the zero bytes that follow the handle, and an in-context part can write two zero bytes after a top-level `moProfileFeature_c` whose sketch plane is written in place; none has an established owner (open item EV-24). `Config-N` starts its map after entries the stream does not write, so indices are not fixed. The `moNodeName_c` index is not fixed: an object name opens `04 80 ff fe ff`, `05 80 ff fe ff` and so on for the index the map holds. Before the `moNodeName_c` declaration, `Config-N` writes only class declarations. A map that places `moNodeName_c` at `0x46` also declares `moHeader_c`, `su_CStringArray`, `moLogs_c` and `moStamp_c` after `moPart_c` and before the part's own objects. A class declared in `Config-N` and instantiated in `ResolvedFeatures` is written there by its `Config-N` index. When the class-index scan of `Config-N` does not end at the map count that its `ResolvedFeatures` stream states, the decoder does not run the archive walk of that lane and charges `feature.input-class-map-unreconciled` with the counter the scan reached and the count it needed; the scan of `corpus/nist-pmi/sldprt/nist_ftc_08_asme1_rc_sw1802.SLDPRT` ends one short. Bytes that no rule reads still hold map entries: every class declaration in them takes two indices and adds its class to the map, and a class tag of a declared class takes one index when the following u16 is below `0x100`, or is below `0x1000` and either below the map counter or after a `moPMarkRecord_c` tag. A following word with bit 15 set permits the index only when it names a declared class, starts a complete class declaration, or starts a Unicode `CString`. An object of the bend's display chain (§2.3) lies in such bytes: the data after the last display object of a bend holds class declarations and objects between the last favourite handle and the next named object, and the data between two display objects can hold objects of its own.

---

### 2.3 Object classes

When the face-list candidate sets admit no order-preserving assignment of hop tags to identity declarations, declaration order applies with only singleton joins as constraints. A fallback class outside its tag's candidate set charges `design.hop-class-join-contradicted` once per lane and the loss names the affected tags.

A configuration declares each class at most once across its `Contents/Config-N` and `Contents/Config-N-ResolvedFeatures` streams; a class one configuration declares in `Config-N` another can declare in `ResolvedFeatures`. The class of an object fixes its body layout (§2.2).

An object of a named class opens its body with its name object: a `moNodeName_c` object, written as that class's declaration on its first use in the stream and as its tag after, whose body is a Unicode `CString` holding the name. A named class's body bytes after the name object belong to the class. The name object's tag, string marker and length byte are the same for every named class whose names have the same length, so they do not identify the class.

After the name string, a named object's body holds a named-object header, at offsets from the end of the name string:

| Offset | Field |
| --- | --- |
| +0 | little-endian u32 |
| +4 | little-endian u16 family word, one Boolean-operation byte and one schema byte (§2) |
| +8 | little-endian u32 object identifier; `ff ff ff ff` when the object has none |
| +12 | little-endian u32 |
| +16 | optional Unicode `CString` |

The header ends at +16 or after the Unicode `CString`. Open item DR-1245 describes the version observations. The object identifier at name string +8 is the identifier that §2's object-name records read. A named `moExtFeature_c` object writes a second name object after its name string instead of the header.

No two `KeyWords` records of a part hold the same object identifier. A part holds one of two layouts of its first identifiers. In the first, `1` is the `moDetailCabinet_c` annotations folder; `2`, `3` and `4` are the Front, Top and Right `moRefPlane_c` planes; and `5` is the `moOriginProfileFeature_c` origin. In the second, `2` is the `moEnvFolder_c`, `3`, `4` and `5` are the planes and `6` is the origin. Parts of `swVersion` 14000 hold the first layout, and parts of other versions from 8000 to 16000 hold either layout (open item EV-37). In a part of `swVersion` 14000, the default nodes after `5` take identifiers from one of two sets, completely or in part. In the first set, `6` is the `moEnvFolder_c` of `Contents/Config-N`; `7` the `moDocsFolder_c`; `8` the `moCommentsFolder_c`; `9` the `moSolidBodyFolder_c`; `10` the `moSurfaceBodyFolder_c`; `11` the `moMaterialFolder_c`; `12` the `moAmbientLight_c` and `13`, `14` and `15` the `moDirectionLight_c` objects of the `moEnvFolder_c`; `16` the `moEqnFolder_c`; `17` the `moPrtExplViewManager_c` of `Contents/Config-N`; `19` the `moSensorFolder_c`; `20` the `moFavoriteFolder_c`; `21` the `moHistoryFolder_c`; and `22` the `moSelectionSetFolder_c`. In a part that holds the complete first set, the first user feature is `23`. In the second set, the `moEnvFolder_c` holds a fourth `moDirectionLight_c` `16`, the `moMaterialFolder_c` is `29` and the `moEqnFolder_c` `61`, and the `moPrtExplViewManager_c` can be `63`. The `moSensorFolder_c`, `moFavoriteFolder_c`, `moHistoryFolder_c` and `moSelectionSetFolder_c` can take identifiers above the first user feature's. A parameter object's identifier (its trailer's, below) can be above every `KeyWords` record's identifier, and it can equal a `KeyWords` record's identifier (open item EV-36). A sketch and the extrusion that extrudes it hold, in identifier order: the sketch, the sketch's dimension parameters, the extrusion's depth parameter, four identifiers (open item EV-33), and the extrusion, whose identifier is five above its depth parameter's. The two `moNotesAreaFtrFolder_c` notes folders take consecutive identifiers, and the `moInkMarkupFolder_c` markups folder a larger one. A reference to a node writes the node's identifier: the feature number of a `moCompRefPlane_c`, of the origin point projection's `moCompSketchEntHandle_c`, of a history item's `moCompFeature_c`, and of a `moFR_c` hop's producing feature. In the first layout, a `moCompRefPlane_c` names the Front, Top and Right planes by feature number `2`, `3` or `4` with plane word `3`, `2` or `1`, and the origin projection names `5`.

`Contents/Config-N-ModelHeader` holds the part's creation log and its next object identifier, and the top-level stream `Header2` holds the same log and next object identifier. Each stream's `moHeader_c` object holds the log as a `suObList` of `moLogs_c` records in increasing identifier order from the part's `0`: one for every node a `KeyWords` record holds except the exploded-views container (a classless `Feature`), whose `KeyWords` record has no `moLogs_c` record, and records of deleted nodes. A `moLogs_c` record with a deleted stamp holds an identifier no `KeyWords` record holds. A `moLogs_c` writes a little-endian u16 count, that many `moStamp_c` objects, the node's little-endian u32 object identifier and its name as a `CString`. A `moStamp_c` writes a little-endian u16 kind (`0` created, `1` modified, `2` deleted), a little-endian u32, a little-endian u32 time stamp and the kind's name (`Created`, `Modified` or `Deleted`) as a `CString`. After the last `moLogs_c` record come a little-endian u32 time stamp and a little-endian u32, the part's next object identifier. The next object identifier is above every identifier a `KeyWords` record or a `moLogs_c` record holds (open item EV-35).

A feature or folder object writes a feature-object block after the named-object header. The head of the block opens with a list of the block's *inputs*: a little-endian u32 `0`, a little-endian u16, a little-endian u16 count *n*, *n* object pointers (§2.2), and twelve zero bytes. The fields after the list are at the offsets below when *n* is zero; inputs move them by their length. A feature that holds a child object can write a run of 17 to 32 zero bytes in place of the twelve zero bytes; the fixed bytes of the block follow that run. The u16 at +4 is zero in every class but `moBaseBody_c`, where it can be nonzero. An extrusion feature's one input is a reference to the `moProfileFeature_c` sketch feature it extrudes, which is why the extrusion classes write two more bytes before +20. A revolution feature's profile input is a reference to its `moProfileFeature_c` sketch feature. A `moDetailCabinet_c` cabinet's inputs are its notes folders (open item EV-15).

| Offset | Field |
| --- | --- |
| +0 | little-endian u32 `0` |
| +4 | little-endian u16 |
| +6 | little-endian u16 count *n*, then *n* object pointers |
| +8 | twelve zero bytes (after the *n* pointers) |
| +20 | little-endian u32 |
| +24 | little-endian u32 |
| +28 | one byte |
| +29 | little-endian u32 version number |
| +33 | little-endian u32 date, year × 1000 + day of year; zero when +29 is zero |
| +37 | little-endian u32 version number |
| +41 | little-endian f64 |
| +49 | little-endian u32 date, year × 1000 + day of year |
| +53 | little-endian u16 `0` |
| +55 | Unicode `CString` |

A `moProfileFeature_c` block with one in-place `moSketchBlockInst_c` input can write eleven zero bytes after that input. The following two u32 fields, byte, version and date fields, f64 and zero u16 keep their order and widths. The block string and tail follow these fields.

The tail of the block has offsets from the end of the +55 string:

| Offset | Field |
| --- | --- |
| +0 | `00 ff ff 00 00` |
| +5 | one byte, `01` or `03` |
| +6 | eight `ff` bytes |
| +14 | little-endian f32 `-1` |
| +18 | six little-endian u32 |
| +42 | little-endian u32 |
| +46 | FILETIME, its high u32 first and then its low u32, both little-endian |
| +54 | little-endian u16 `2` |
| +56 | little-endian u32 |
| +60 | optional little-endian u32 |
| +64 | optional little-endian u32 |

A base-body feature's compact block tail has the same opening marker and an opaque remainder; the compact-tail layout gives its extent. A base-body feature's short block tail ends after the word at +56. Its body head follows at +60. When the `Config-N-ResolvedFeatures` lanes of a part read different head fields for one imported base body, when a second history holds a feature of the same name, or when the feature already holds a value for a key, the decoder keeps the first lane's reading in the feature's native properties without replacing a held value and reports `feature.imported-head-lane-disagreement`.

The block ends at tail +60, +64 or +68 (open item DR-1245). A folder class (a class whose name ends in `Folder_c`) can then write a little-endian u32 `0`. The class's own bytes follow.

After the feature-object block and its u32 `0`, a folder class writes these bytes of its own:

| Class | Own bytes |
| --- | --- |
| `moDocsFolder_c`, `moCommentsFolder_c`, `moEqnFolder_c`, `moSensorFolder_c`, `moNotesAreaFtrFolder_c`, `moConfigTableFolder_c`, `moRefAxisFtrFolder_c`, `moMateReferenceGroupFolder_c`, `moFoldUpDownSketchFolder_c`, `moMateGroup_c` | none |
| `moSurfaceBodyFolder_c`, `moFeatSurfaceBodyFolder_c`, `moFeatSolidBodyFolder_c` | twelve zero bytes; ten zero bytes in a file whose `swVersion` is below 10000 |
| `moSolidBodyFolder_c` | twelve zero bytes (ten zero bytes in a file whose `swVersion` is below 10000), then a reference to an object already written, or nothing when the next object is written in place |
| `moInkMarkupFolder_c` | a reference to an object already written, or nothing when the next object is written in place |
| `moMaterialFolder_c` | a Unicode `CString`, then a little-endian u32, or nothing when the next object is written in place |
| `moHistoryFolder_c` | a little-endian u16 count, then that many `moHistoryFeatItemData_c` or `moHistoryCompItemData_c` objects |
| `moFavoriteFolder_c` | little-endian u32 `0` and u32 `1`; u32 `1` alone before an object written in place; or nothing when the next object is written in place |
| `moSelectionSetFolder_c` | little-endian u16 `0` and u32 `1` |
| `moLiveSectionFolder_c` | little-endian u32 `1` (open item EV-45) |

In a file whose `swVersion` is below 10000, the first u16 of the ten zero bytes of a body folder can be u16 `1`; the eight bytes after it are zero.

`moFeatSurfaceBodyFolder_c` has the same surface-bodies tree role as `moSurfaceBodyFolder_c`.

In a file whose `swVersion` is below 10000, the first u16 of the ten zero bytes of a body folder can be u16 `1`; the eight bytes after it are zero.

The references that `moSolidBodyFolder_c` and `moInkMarkupFolder_c` store name the `Config-N` stream's `moEnvFolder_c` object.

A `moFtrFolder_c` feature folder writes, after its u32 `0`, a reference to the folder written before it, eight zero bytes, and little-endian u32 `1`, `1`, `0` and `1`. Most folders then write a reference to their own object, and end there. A folder can instead continue as open item EV-13 describes.

An imported feature tree (the inputs of a `moMBimport_c` import feature) brackets each group of features with a pair of folders: an opening folder and a `moFtrFolder_c` whose name ends with `___EndTag___`. The opening folder's link writes the end-tag folder in place as its first reference, then eight zero bytes, the u32 run and a reference to the end-tag folder; an opening folder of a class that otherwise writes no link (`moRefAxisFtrFolder_c`) writes this link too. The end-tag folder's own link is one reference, back to its opening folder. After such inputs, the block's zero run before its fixed fields is two bytes instead of twelve. The end-tag folder can be of another folder class, as a `moNotesAreaFtrFolder_c` pair (`Notes`, `Notes1___EndTag___`) in a detail cabinet. In a part that declares `swVersion` 17000, such an end-tag folder's link follows its block's tail at once, with no u32 of the block and no u32 `0` of the folder; the detail cabinet's block likewise writes no u32, and the rest of the stream follows the layout of files before 11000 (four bytes fewer in a reference plane's end and six rather than twelve after a plane's data). The cabinet's fields do not fit after the u32 and do fit without it.

After the feature-object block, a `moRefPlane_c` reference plane writes these bytes of its own, at offsets from the block end:

| Offset | Field |
| --- | --- |
| +0 | 34 zero bytes |
| +34 | little-endian u32 `1` |
| +38 | sixteen zero bytes |
| +54 | little-endian u32 `1` |
| +58 | six zero bytes |
| +64 | little-endian u32 |
| +68 | 44 zero bytes |
| +112 | little-endian f64 |
| +120 | little-endian f64 |
| +128 | little-endian f64 |
| +136 | little-endian u32 |
| +140 | ten zero bytes, or six in a file whose `swVersion` is below 13000 |

The plane's plane-data object follows these bytes, as a class token or a class declaration and the object's fields. A plane-data object written as a class token behind six zero bytes stores its frame immediately after the token, in the 121-byte matrix form, the 97-byte fixed form or the 81-byte form (open item DI-96).

A `moRefAxis_c` reference axis writes the same bytes as a reference plane. The explicit line frame of a `moLineAxisData_c` (two end points, two f64 parameters and a unit direction) stores the parameters as the end points' coordinates along the direction, so the end-point separation equals the difference of the parameters. A scan of the 88 bytes at every offset reads a second, shifted frame beside an axis along a coordinate direction (the zeros between its scalars line up one scalar later, for example a +Z line also reads as a +Y line); the frame whose parameters agree with its end points is the axis. A frame whose parameters disagree stays a candidate only when no candidate agrees.

A `moOriginProfileFeature_c` object writes ten zero bytes of its own.

A `moHelix_c` helix writes little-endian u16 `0` and u16 `1` of its own.

A `moWeldmentFeature_c` weldment feature writes little-endian u32 `0` and u32 `1` of its own; the next object follows them (open item EV-42).

After the feature-object block, a `moAmbientLight_c` ambient light writes these bytes of its own:

| Offset | Field |
| --- | --- |
| +0 | little-endian f64 |
| +8 | little-endian f64 |
| +16 | little-endian f64 |
| +24 | little-endian u32 |
| +28 | little-endian u32 |
| +32 | little-endian u32 |
| +36 | little-endian u32 |
| +40 | little-endian u32 |
| +44 | Unicode `CString`, the light's name |

After the name string, at offsets from its end:

| Offset | Field |
| --- | --- |
| +0 | little-endian u32 `0` |
| +4 | little-endian u32 |
| +8 | little-endian u32 `0` |
| +12 | little-endian f64 |
| +20 | little-endian u32 |
| +24 | little-endian f64 |
| +32 | little-endian u32 |

The light's bytes end at name string +36.

A `moDirectionLight_c` directional light writes the same bytes through name string +36. Three little-endian f64 follow at name string +36. A feature-object block, head and tail, follows at name string +60, and further bytes follow that block (open item EV-09).

After the feature-object block, most feature classes begin their own bytes with a *feature body head*. The classes that write one are the extrusion feature classes `moExtrusion_c`, `moICE_c`, `moRevolution_c`, `moRevCut_c`, `moCut_c` and `moSweepCut_c`; `moSweep_c`, `moBlend_c`, `moBaseBody_c` and `moSavedExtBody_c`; the pattern classes `moCirPattern_c`, `moLPattern_c`, `moAPattern_c`, `moMirrorPattern_c` and `moSketchPattern_c`; `moMirrorSolid_c`, `moCombineBodies_c`, `moMoveCopyBody_c`, `moMoveFace_c`, `moScale_c`, `moThicken_c`, `moMoldPartingLine_c` and `moPLine_c`; the sheet-metal and weldment classes `moTemplateSheetMetal_c`, `moUiBend_c`, `moBending_c` and `moWeldCornerFeat_c`; the reference classes `moRefPlane_c`, `moRefAxis_c` and `moRefPoint_c`; and `Fillet_c` and `Chamfer_c`. The head's fields are, in order:

| Field |
| --- |
| little-endian u32 `0` and u16 `0` |
| little-endian u16 *h*, `1` or `0` |
| little-endian u16 `0` |
| little-endian u16 count *n*, then *n* objects: references to objects already written, or objects written in place (§2.2); *n* is zero when *h* is `0` |
| little-endian u32 *f*, `0` or `1` |
| when *f* is `1`: a little-endian u16 count, then that many objects |
| when *h* is `1`: little-endian u16 `0` |
| little-endian u32 count *m*, then *m* little-endian u32 |
| little-endian u32 *t*: `3`, `2` or `0` |
| little-endian u32 *g*, `0` or `1` |

When *g* is `1`, a little-endian u16 count from `1` to `3` follows, then that many objects, the first written in place. When *g* is `0`, a little-endian u32 *e* (`0` or `1`) and a little-endian u16 *x* (`0` or `1`) follow. When *x* is `0`, the head ends with little-endian u16 `1`, eighteen bytes (zero in every object but one), and little-endian u32 `1`. A compact base-body head has ten bytes between these two closing words. The bytes after *x* when it is `1`, and the meaning of *h*, *f*, *t*, *g*, *e*, *x* and the *m* values, are open item EV-10.

After *g* `1`, the objects are `moCompSolidBody_c` objects written in place, each beginning with a `moUnitComponent_c` object; in another form the first object is declared inline, followed by a `moUnitComponent_c` object as in a solid body. When *x* is `1`, a little-endian u16 equal to *m* follows, and then a `moPerBodyChooserData_c` object written in place. A `moBaseBody_c` or `moSavedExtBody_c` head is followed by a `moPMarkRecord_c` object written in place.

*t* is `3` in the extrusion feature classes, the fillet, `moMirrorSolid_c` and most of the classes that change existing bodies, and `0` in the reference classes, the base body, the saved body and most patterns.

A `moExtrusion_c` extrusion has *h* `1`, *f* `0`, *t* `3`, *g* `0`, *e* `1` and *x* `1`; a `moBoss_c` (an older extruded boss) is written as an extrusion. The objects of its first list are references to `moAtom_c` objects. A `moBaseBody_c` object has *h* `1`, *f* `0`, *t* `0`, *g* `0` and *x* `0`, and ends with the head.

The `moSplitBody_c` single-input head has *h* `1`, *n* `1`, *f* `0`, *m* `1`, and *t*, *g*, *e*, *x* `0`. Its input is a short object pointer: zero is null, and a nonzero value below `0x7fff` references an existing object. The native properties `SplitBodyInputObject`, `SplitBodyMValue`, and `SplitBodyHeadState` retain the input reference, the one *M* value, and the eighteen state bytes. The state property is lowercase hexadecimal. An inline `moExtObject_c` whose first object declares `moCStringHandle_c` supplies a referenced document path. When the `moCStringHandle_c` declaration follows the `moExtObject_c` declaration directly, the class index of `moCStringHandle_c` is two above that of `moExtObject_c`. A later `moExtObject_c` object of the lane then opens with the class tag of `moExtObject_c`, the class tag of `moCStringHandle_c` and the path `CString`. The class tag of `moExtObject_c` is the one tag of that pair form that opens a complete `moExtObject_c` object in the lane. When no single tag does, each object of that pair form in the feature span counts as an unread path. The feature span starts at the feature's name and ends at the next history feature name of the lane. After the last history feature it ends at the next object name of the lane. A lane with no later object name holds no span for the feature, and the feature reports `feature.split-body-operands-unread`. The numbered native properties `SplitBodyReferencedDocumentPath0`, `SplitBodyReferencedDocumentPath1`, and so on retain the distinct paths in lane and byte order. A path that a later lane repeats, or that a second history with the same feature id repeats, is retained once. Document references in the feature span are assigned to the feature with `feature.split-body-documents-inferred`. A path that cannot be read is reported with `feature.split-body-operands-unread`. The head ends with u32 `1`. The operands after the head are open item EV-120. The native operation keeps class `moSplitBody_c` and reports `feature.split-body-operands-unread`. The first readable head pattern in lane and byte order is read with `feature.split-body-head-inferred`. An absent head is reported with `feature.split-body-head-unread`. A source property that holds a different value keeps the source value and is reported with `feature.split-body-source-value-kept`.

The reference-plane layout below is the head with *h*, *n*, *f* and *m* `0` and *t*, *g*, *e* and *x* `0`, which fills the bytes from the block end through +58. The fillet and chamfer layout below is the same head with *t* at +20, except that a fillet or chamfer's u32 *f* at +12 holds *k* in its upper sixteen bits.

A face or edge selection is stored as a persistent identity: a `moFaceRef_c` or `moEdgeRef_c` object holding a list of *hops*, each an identity-representation object whose class name ends in `IdRep_c`. These objects are written as follows.

A `moFaceRef_c` or `moEdgeRef_c` object writes a 38-byte header: little-endian u32 `1`, u32 `0`, u32 count *c*, a four-byte selector, a little-endian u32 record identifier, the 16 bytes `7d c3 94 25 ad 49 b2 54 7d c3 94 25 ad 49 b2 54`, and u16 `0`. Then come *c* entries, each an object pointer (§2.2): an identity-representation object written in place, a reference to one already written, or a null pointer (u16 `0`). Eight zero bytes follow the entries; in a `moEdgeRef_c`, `moLoopRef_c` or `moSilhEdgeRef_c` object of a file whose `swVersion` is below 10000, four zero bytes follow them, and the structure after the object can begin with four more zero bytes. In a file whose `swVersion` is 14000 or above, a little-endian u32 version number and u32 `0` follow them. A `moFaceRef_c` then writes four zero bytes, also in files below `swVersion` 14000; a reader that finds a non-zero byte there takes them as absent. The first entry of a `moFaceRef_c` names the face, and the entries after it name the faces beside it.

An identity-representation object writes u16 `0`, then a `moFR_c` object written in place, then bytes of its own class:

| Class | Bytes after the `moFR_c` object |
| --- | --- |
| `moSimpleSurfIdRep_c`, `moFromSktEntSurfIdRep_c`, `moFilletSurfIdRep_c`, `moThinOffsetSurfIdRep_c`, `moSimpleEdgeIdRep_c` | a little-endian u32 |
| `moEndFaceSurfIdRep_c`, `moThinClosingSurfIdRep_c`, `moUnBendSurfIdRep_c`, `moBendEndSurfIdRep_c`, `moWzdHoleSurfIdRep_c`, `moSweepSideSurfIdRep_c`, `moSegmLeftTrimEdgeIdRep_c`, `moSegmRightTrimEdgeIdRep_c`, `moRadiateSurfIdRep_c` | two little-endian u32 |
| `moFromSktEnt3IntSurfIdRep_c`, `moEndFace3IntSurfIdRep_c`, `moSideFace3IntSurfIdRep_c`, `moCornerRelief3IntSurfIdRep_c` | three little-endian u32 |
| `moSurfaceIdRep_c`, `moIndirectSurfIdRep_c` | none |
| `moLPatternSurfIdRep_c`, `moCirPatternSurfIdRep_c`, `moCirPatternSurfIdRep2_c` | an object pointer to the hop it repeats, then little-endian u32 instance number and u32 `0` |
| `moMirPatternSurfIdRep_c` | an object pointer to the hop it mirrors |
| `moShellSurfIdRep_c` | an object pointer to the hop of the face it offsets |

An edge selection with two surface-identity hops names its two bounding faces. A selection with four surface-identity hops also names the two end faces. The design selection stores the bounding faces and the available end faces in a `Bounded` name. Each face name uses the producing feature and the identity class fields.

The hop a pattern, mirror or shell hop points to is written in place inside it, and so is not a separate entry of the list.

A `moFR_c` object names the feature that produced the entity. It writes an object pointer to a `moExtObject_c` object (written in place on its first use, and referenced after), a little-endian u32, and a little-endian u32 time stamp in seconds since 1970-01-01 UTC. The u32 is the object identifier of the producing history feature, the identifier that `FACE_ID_2001` value 1 carries (§5).

A hop whose `moFR_c` object is written with a class tag and refers to a document already written has a 14-byte head after its own class tag or declaration: u16 `0`, the u16 class tag of `moFR_c`, the u16 reference to the `moExtObject_c` object, the u32 object identifier of the producing feature, and the u32 time stamp. The bytes of its own class follow.

The class of a hop written with a class tag follows from the declaration order (§2.2). In the sequence of the identity-representation classes that `Config-N` declares and then those that its `ResolvedFeatures` stream declares, each at its first declaration, the tags that open the stream's hops, ascending, name classes in order. A class that the stream itself declares is declared before the first use of its tag. A hop whose producer, time stamp and own words equal those of a `FACE_ID_2001` list (§5) has the class of that list. A hop can equal the lists of two classes where the words of the class with more words begin with the words of the class with fewer; the tag of the hop then names one of those classes, and the tags of all its hops must share it. Where every assignment of tags to classes that these rules admit gives a tag one class, the tag names that class.

A `moExtObject_c` object names a document. It writes two object pointers to `moCStringHandle_c` objects (the document's path and its name), little-endian u16 `2`, a byte, a little-endian u32, one to three Unicode `CString` values, 17 or 18 bytes, and a Unicode `CString` holding a configuration name; in a file whose `swVersion` is below 17000, 12 bytes follow the configuration name. A `moCStringHandle_c` object writes one Unicode `CString`. The other `moExtObject_c` forms are open item EV-14.

After the feature-object block, a `Fillet_c` fillet and a `Chamfer_c` chamfer write these bytes of their own, or one of the forms of open item EV-12:

| Offset | Field |
| --- | --- |
| +0 | fourteen zero bytes |
| +14 | little-endian u16 *k* |
| +16 | four zero bytes |
| +20 | little-endian u32, `3` in a fillet and `0` in a chamfer |
| +24 | ten zero bytes |
| +34 | little-endian u32 `1` |
| +38 | sixteen zero bytes |
| +54 | little-endian u32 `1` |
| +58 | little-endian u32, written only when *k* is not zero |

The fields that follow have offsets from the end of the +54 u32, or of the +58 u32 when it is written:

| Offset | Field |
| --- | --- |
| +0 | little-endian u16 `0` |
| +2 | little-endian u32 |
| +6 | little-endian u32, `0` or `1` |
| +10 | little-endian u32 |
| +14 | sixteen zero bytes |
| +30 | little-endian u32 |
| +34 | thirty zero bytes |
| +64 | little-endian u32 |

The object's bytes end at +68 of the second table.

A one-entry sketch block map has a u32 count `1` at +0 and a u32 instance identifier at +4. Its following `sgBlock` declaration opens an object with u32 `0` at +0 and the same instance identifier at +4. This map can follow the settings' 24 zero bytes directly.

A `moProfileFeature_c` or `mo3DProfileFeature_c` sketch feature writes ten zero bytes of its own, then its `sgSketch` object: written in place, or a reference to one already written (§2.2). The `sgSketch` object of a spatial sketch has the layout of a planar sketch's.

The parameter classes `moLengthParameter_c`, `moAngleParameter_c`, `moIntegerParameter_c` and `moScalerParameter_c` write no feature-object block. Their objects are §2's named scalars: the 22-byte scalar header is the named-object header and a little-endian u16 `0`.

A `moLengthParameter_c`, `moAngleParameter_c` or `moScalerParameter_c` object writes its named-object header, little-endian u16 `0`, its little-endian f64 value and a trailer; a `moIntegerParameter_c` writes a little-endian u32 value in place of the f64. The trailer is a zero byte, an object pointer to the parameter's `moDimTolerance_c` (a null pointer, two zero bytes, when it has none), the little-endian u32 object identifier, and 28 more bytes, among them a little-endian u16 operand count at identifier +24 and a little-endian u32 role at identifier +26 (`0` driving, `1` display); in files of `swVersion` 18000 and above one more byte precedes the count. A parameter with no tolerance has a 35-byte trailer with its identifier at trailer +3. That many operand objects follow the trailer; §2's 12-byte operand cells are these objects, each a class tag and a 10-byte handle body.

A `moDetailCabinet_c` object writes, after its feature-object block, little-endian u16 `0`, two little-endian f64 and ten zero bytes, or six zero bytes in a file whose `swVersion` is below 12000. The f64 can instead be followed by two zero bytes and a little-endian u16 link word, or by that word directly. The link word is nonzero with bit 15 clear. The next object starts immediately after the link word (open item DR-1245). The selector can be u16 `1` followed by another u16 before the two f64. The tail values have no assigned parameter meaning (open item EV-105).

A `moDefaultRefPlnData_c` object, written after each default reference plane, holds six little-endian f64 (a point and a normal), a flag byte, nine further f64 when the flag is `1`, four f64, a byte, four f64 (the plane's display half-extents), six bytes, two little-endian i32, a byte, three f64, little-endian u32 `1` and twelve bytes: 169 bytes, or 241 with the flag set.

A `moHistoryFeatItemData_c` object writes little-endian u16 `0`, four little-endian u32 and a Unicode `CString`, then an object pointer to its `moCompFeature_c` object. A file whose `swVersion` is below 10000 writes no `CString` there. A `moHistoryCompItemData_c` object, which a history folder can write where a feature's item stands, has the same fields; its pointer is to a `moChainComponent_c` object, which writes little-endian u16 `2`, an object pointer to a `moReferenceChain_c` (described under in-context references) and a little-endian u32 whose meaning is open item EV-47. A `moCompFeature_c` object writes a `moUnitComponent_c` object in place, then a little-endian u32 feature number and a little-endian u32 time stamp, as `moFR_c` does. A `moCompFace_c`, `moCompEdge_c` or `moCompVertex_c` object writes a `moUnitComponent_c` object, one byte, and an object pointer to its `moFaceRef_c`, `moEdgeRef_c` or vertex reference; a `moCompSolidBody_c` object writes the pointer without the byte.

A `moUnitComponent_c` object writes little-endian u16 `2`, a little-endian u16 flag word, 39 bytes, sixteen `ff` bytes and 20 bytes (16 in files of `swVersion` below 13000): 79 bytes. In files before `swVersion` 11000 the sixteen `ff` bytes and the bytes after them are absent: 43 bytes. A `moCompFeature_c` can refer back to a component already written instead of writing one. Most objects then write a little-endian u32 version number; an object in a file of `swVersion` 14000 or 15000 can omit it. The version number is a multiple of 1000 from 9000 to 40000, and the field that follows can hold any other value.

#### Configuration objects

`Contents/Config-N` holds one `moPart_c` object, which ends at the stream's last byte. Every named object here and in the history opens with a *named head*: an object pointer to its `moNodeName_c` (null for an unnamed object), a little-endian u32, a little-endian u16 family, a byte, a schema byte (`0x40` or `0xc0`), a little-endian u32 object identifier, a little-endian u32 and a Unicode `CString`. A `moNodeName_c` object writes one `CString`.

An atom's data region is 64 bytes. A compact `moAtom_c` in a base-body input list has a null name pointer and an opaque header remainder before this region; the compact atom-header layout gives the boundary.

A `moPart_c` object writes, in order:

| Field |
| --- |
| little-endian u32, u32 `0`, the part's u32 version, a named head, a little-endian u32 |
| object pointers to `moVisualProperties_c`, `moUnitsTable_c`, `moUnitComponent_c`, `gcCurvatureObject_c` and `moTransRefPlaneData_c` objects |
| sixteen zero bytes, little-endian f64 density, little-endian f64 tolerance, little-endian u32 `2`, a little-endian u16 flag; when set, a `CString` and a `moFaceRef_c` object |
| a marker block, an object pointer to `gcXhatch_c`, one to `moMaterial_c` |
| one record per body (the material's body count): an object pointer to a `moCompSolidBody_c` or `moCompSurfaceBody_c`, 28 bytes, a little-endian u32 flag and, when it is set, a `moVisualProperties_c` body written in place |
| twenty zero bytes, little-endian u32, u32, u16, the next object identifier as u32, a u32 count and that many `moAtom_c` objects (named head and 64 bytes) |
| a little-endian u32 version, u32 `10000 + k`, a u32 holding *k* and flags, and *k* records: u32 identifier, u32 type, u32, i32 `-1`, u32 *f*; twelve bytes when *f* is `1`; when *f* is `0`, a u32 *g* and then an object when *g* is set, a u32 when not |
| a `moRelMgr_c` object, a `moEnvFolder_c` object, a null pointer, a `suObList`, and `moView_c` objects while one follows |
| a byte, u32 `50`, u32 `108`, a `moFeatColorTab_c` object and a `moSketchBlockMgr_c` object |
| optionally 29 bytes of thread data written without a tag, a `moCThreadRefMgr_c` and a `moPrtExplViewManager_c` object |
| with the view manager, eight zero bytes, eight `ff` bytes and 26 bytes; without it, 51 zero bytes; then the next object identifier as u32 and eight zero bytes |

The part's first u32 is the byte count from its end to the u32 that follows the twenty zero bytes. That u32 is the byte count from its end to the end of the stream.

In a part of `swVersion` 14000 the bytes between the `moSketchBlockMgr_c` and the `moPrtExplViewManager_c` are a `moCThreadRefMgr_c` object or untagged thread data. The untagged thread data opens with thirteen zero bytes and little-endian u32 `1`. Its shortest form is 25 bytes: thirteen zero bytes, u32 `1`, u32 `0` and a u32.

The *marker block* writes `aaaaaaaa bbbbbbbb`. Before `swVersion` 12000 it continues with a fixed 74 bytes (10000) or 82 (11000). Otherwise it writes a little-endian u32 *a*; when *a* is `1`, u32 `0x18`, u32 `0x10`, u32 `1`, a u32 count and that many points of three f64; then 78 bytes (12000) or 82 (14000 and above), the next object identifier as u32, from 19000 a u32 count *k*, *k* eight-byte entries and a u32, and u16 `0`.

A `moVisualProperties_c` body writes u32 colour, u32, u32 colour, two `CString` values (the second the material), six f64 and a u32 flag. With the flag set: two f64, 88 bytes, a `CString`, six bytes, two f64 and six u32 (five before 15000); with it clear, five u32. Then a `CString`, a u32 and a u32 appearance flag. With an appearance: u32 count, u32, the appearance name, 81 bytes, the texture path, twelve bytes, a `CString`, 76 bytes; from 13000 a `CString` and u32; from 13000 up to 19000 three `CString` values and 92 bytes. Then a `CString`, a u32 and, except in 13000–14999, a second u32; a `CString`, two u32, a `CString` and twenty bytes. From 17000 a u32 follows; when it is non-zero, 192 bytes, five `CString` values, four bytes, two `CString` values, 28 bytes, two `CString` values, eight bytes and three `CString` values.

A `moUnitsTable_c` writes a little-endian u16 count (12, 16 or 17) and that many unit objects. One of them is a `moLengthUserUnits_c`, the document's length unit. A table writes it in one of two places, in block-container and compound documents alike. Either the length unit is the table's first object, or the table opens with `moAngleUserUnits_c` and its last two objects are the length unit and a `moDensityUnits_c`, the other unit class that holds a length-unit pointer. In both, the first `moLengthUserUnits_c` declaration after the count opens the length unit itself. The base writes u32 display decimal places, u32, f64 value, u32, u32, f64 and three or four u32 words. A compound document writes the three-word base, 44 bytes, or the four-word base, 48 bytes. A block-container document writes the four words, then an f64, a u32 and a u16, 62 bytes. `moAngleUserUnits_c`, `moUnitSysUnits_c`, `moForceUnits_c`, `moPowerUnits_c`, `moEnergyUnits_c` and `moTimeUnits_c` add a u16; `moLengthUserUnits_c` adds a u16 and an object pointer to a dual length unit or null; `moPercentUserUnits_c` adds a u32; `moDensityUnits_c` adds u16, u16, a flag byte, a length-unit pointer when the flag is set, u16 and u32. The other unit classes add nothing. A class declaration opens the object after the table's `moNumberUserUnits_c`, so the bytes from the end of the `moNumberUserUnits_c` declaration to the next class declaration are one base, and their count selects the base form; DI-87 asks whether every unit object of the table has that form.

The u16 a `moLengthUserUnits_c` adds after its base is the unit in which the document displays lengths: `0` millimetre, `1` centimetre, `2` metre, `3` inch. Keywords dimension text and equation-manager numbers are in that unit. The first u32 of a `moLengthUserUnits_c` base is the number of decimal places at which the document displays lengths, and Keywords dimension text shows a length rounded to that many places. A document either drops trailing zeros from that text or writes every length at exactly that many places: in a document of two places, a length of 8 mm is `8` in the first and `8.00` in the second. No length text shows more places than the precision. The u32 at base +16 is not the precision: it holds 4 or 10 whatever the precision. The base's layout is [units_length_unit_compound_three_word](../layouts/sldprt.md#units_length_unit_compound_three_word) or [units_length_unit_compound_four_word](../layouts/sldprt.md#units_length_unit_compound_four_word) in a compound document and [units_length_unit_block](../layouts/sldprt.md#units_length_unit_block) in a block-container document.

The part's `moUnitComponent_c` (its *part-header form*) writes u16 `2`, a byte, a u32 count and that many face-appearance entries (a u32 flag, a visual-properties body when set, a `moCompFace_c` pointer, a u32, a `moExtObject_c` pointer and three u32), then u32 `0` and a zero byte. The long form (sixteen `ff` bytes at +43) is the one the history writes.

| Class | Layout |
| --- | --- |
| `gcCurvatureObject_c` | five f64 and a u64 FILETIME |
| `moTransRefPlaneData_c` | six u32 (`1`, `1`, two colours, `0x5f`, `0`), a flag byte, ten f64 (a box) when set, u32 `0`, a u32 count and that many (u32 key, object pointer) pairs |
| `gcXhatch_c` | a `CString` name, three f64, four u32 |
| `moMaterial_c` | a `moDensityParameter_c` pointer, a byte, a `uoModelData_c` pointer or null, u32 body count, u32, and a visual-properties body when the count is non-zero |
| `moDensityParameter_c` | a named head (null name), u16, f64 |
| `uoModelData_c` | six zero bytes |
| `moView_c` | a `CString`, a flag byte, nine f64 when set, 119 bytes (115 before 15000), u16 |
| `moAnnotationView_c` | the `moView_c` layout without its final u16, then 50 bytes |
| `moFeatColorTab_c` | u16 count (`0` in every stream), four u32: eighteen bytes |
| `moPMarkRecord_c` (in `Config-N`) | u32 *X* (`1`–`3`), a further u32 when *X* ≥ 2, a u32 count *n*, *n* six-byte entries, u32 *f*, a feature written in place (named head and feature block) when *f* is `1`, u16 and 30 bytes |
| `moCThreadRefMgr_c` | 15, 19 or 23 zero bytes (14000, 15000, 16000 and above), u32, u32 *b*, u32 *n*; only *b* = *n* = `0` has been read |
| `moPrtExplViewManager_c` | a feature head and feature block |
| light (in `moEnvFolder_c`) | three f64, twenty bytes, a `CString`, twelve bytes, f64, u32, f64, u32; a directional light adds three f64 and eight bytes |

The 115 bytes of a `moView_c` hold f64 `1` at +24, the view's scale as an f64 at +58 (`1`, or `0.8` in the notes-area view), i32 `-1` at +69, f64 `-1` at +73 and the view's index as a little-endian u32 at +85: `0` to `9` for the ten standard views in the order *Normal To*, *Front*, *Back*, *Left*, *Right*, *Top*, *Bottom*, *Isometric*, *Trimetric*, *Dimetric*, and `200` and up for the annotation views. Their other bytes are zero. The 50 bytes after an annotation view's bytes hold a byte at +10 (`4` in the notes-area view, `0` in the others), little-endian u32 `1` at +28, i32 `-1` at +34, a little-endian u32 at +38, and i32 `-1` at +42 and +46; their other bytes are zero.

A `moSketchBlockMgr_c` writes a named head (null name) and feature block, twelve more bytes of a 16-byte identifier, u32, u32 identifier, u32, u16, a `suObList`, u32, u32, a u32 count *k*, *k* identifiers, 30 bytes and a `moPMarkRecord_c` pointer (a null pointer is followed by the record's body in place), a `suObList`, a u32 and two `CString` values.

A `moRelMgr_c` writes a u16 relation count and that many `moRelation_c` objects, a u16, and the document's detailing settings in place: a head (`CString`, 24 or 32 bytes, the standard name, 205 bytes, `CString`, u32, `CString`), unit names (48 or 52 bytes, a u32 count and that many `CString` values), a u32, 108 bytes (before 15000) or 200, from 16000 a u16 count and that many `CString` values, a font (`CString`, 64 bytes and, from 17000, a u32 weight), a header block, and ten dimension styles. **The remainder of the detailing settings is read by a per-version template of gap lengths and `CString` positions, not by a decoded grammar** (open item EV-19). In a part of `swVersion` 14000 the remainder also holds `moLengthUserUnits_c` objects among its byte runs and `CString` values. Each is a length unit whose dual-unit pointer is null, followed in place by a unit's base form and a little-endian u16. The manager ends with 0, 8, 12, 16 or 20 bytes by version, a u16 count and that many parameter objects (named head, u16 `0`, f64, a byte).

#### Sketch objects

A sketch is an `sgSketch` object. Its geometry is a sequence of inline *records*, not separate objects; separate *handle* objects (`sgPointHandle`, `sgLineHandle`, `sgArcHandle`, `sgEntHandle`) point at records by slot. Every record opens with a 64-byte head:

| Offset | Field |
| --- | --- |
| +0 | an attribute record: `ff ff`, a little-endian u16 record schema version (`1f 00` or `07 00`), a slot byte, little-endian i32 `-1`, two little-endian u16 (usually `ff ff`), and little-endian f32 `-1` |
| +17 | little-endian u32 kind |
| +21 | little-endian u16 `0` |
| +23 | two little-endian u16, the locus (`04 00 02 00` profile, `05 00 01 00` geometry) |
| +27 | little-endian u16 role |
| +29 | little-endian u16 state |
| +31 | little-endian f32 `-1` |
| +35 | an object pointer: null, or an `sgExtEnt_c` object for a record projected from outside the sketch |
| +37 | little-endian u16 selector |
| +39 | nine bytes |
| +48 | little-endian f64 `1` |
| +56 | eight zero bytes |

In files before `swVersion` 11000 the eight zero bytes are absent: the coordinate mask or the curve's first fields stand at +56. Offsets after +35 move by the length of an object written there. §2's "marker" offsets for sketch records count from the start of this head in these layouts.

A *point record* continues with a little-endian u16 coordinate mask at +64, f64 *x* and *y*, and f64 *z* when bit 4 of the mask is clear (`1e 00` and `1f 00` write two coordinates, `0e 00` three). Then come two little-endian u16, three object pointers (the handles of the curves that meet at the point, then null pointers), little-endian i32 `-2`, 36 zero bytes, a little-endian u32, a little-endian u16 and a little-endian u32 record identifier. In some records a small little-endian u32 (`3`, `8` or `10`) stands in place of the `-2`, and the 42 bytes that follow hold four little-endian f64 and ten bytes.

A *text record* has a curve record's fields up to its f64 `-1` and then, in place of the curve type, a `moDimText_c` object (below). A *curve record* continues with two little-endian u16 endpoint indices at +64, a little-endian u32, little-endian f64 `-1` at +72, and a little-endian u16 curve type at +80: `0` for a line, `0x40` for a style spline, and `1` or `0xffff` for an arc. In an arc the curve type and the u16 after it form a little-endian i32 sense: `1` sweeps counterclockwise and `-1` clockwise. A style spline (`swVersion` 19000) writes u16 `0`, a u16 (`0xffff`), a `cptsSplineList_c` of its control points' handles, eight zero bytes, two f64 `-1000`, 60 zero bytes, u16 `1`, twelve zero bytes, i32 `-1`, u32 `0`, u32 `1` and six zero bytes before the common ending. A record of type `0xffff` whose next u16 is also `0xffff` is a clockwise arc when four little-endian i32 `-2` follow its centre index, and a partial ellipse otherwise: u16 `0xffff`, the centre index and four axis-point indices, and a list of them ends with 20, 22 or 24 zero bytes. An arc then writes the little-endian u16 index of its centre point record and four little-endian i32 (`-2`). An ellipse also has curve type `1` but writes little-endian u16 `0`, the u16 index of its centre point and four u16 indices of its axis points. A parabola also has curve type `1` and writes little-endian u16 `0`, the u16 index of its vertex point, u16 `0`, two little-endian i32 `-2`, two f64 and u32 `1`; `corpus/sldprt/Pair4/sketch_parabola.SLDPRT` holds one. All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier: 92 bytes for a line, 112 for an arc, 104 for an ellipse, 126 for a parabola. Records of schema version `07 00` have the same layout as version `1f 00`.

In a curve record whose selector (+37) has bit 0 clear and whose locus (+23) is not `05 00 01 00`, the endpoint indices and an arc's centre index are zero-based positions in the *N* point records of the same `sgSketch` object. This holds as well for such a line with an identifier trailer, which has the eight zero bytes at +56 and stores u32 `1` at +84, or u32 `0` at +84 and an identity other than `0` and `ff ff ff ff` at +88. The current-prefix 92-byte line (`ff ff 1f 00 03`, eight zero bytes at +56) with selector `4` and locus `05 00 01 00` of a framed `sgSketch` object indexes point records by zero-based position as well: the four lines of a corner rectangle are such records, in a plain rectangle and in one with one or four filleted corners, and positions close each profile on the corners of the solid extruded from it, where the object-index rule of §2 repeats one side and leaves another out. The decoder reads the indices of the bit-0-clear arcs with locus `05 00 01 00` as positions too; what confirms them outside these profiles is open item EV-27. With the eight zero bytes at +56 the endpoint indices stand at +64 and +66, the sense at +80 and the centre index at +84. In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76. A curve record whose selector has bit 3 set (`8`, `12`) is construction geometry. A curve record stores a little-endian u16 state at +29: `0`, `1` or `2`. The u32 after its endpoint indices is `0` where the state is `0`, and `1` where the state is `1` or `2`. A curve record of state `0` is a curve outside the sketch's profile, and a curve record of state `1` or `2` is a curve of the profile (open item EV-32). Every construction curve has state `0`. A point record is a point of the sketch for every value of its u32 at +17. A curve record after the first curve list indexes the point records of the nearest `sgSketch` object whose point records precede it. A point record's coordinates are in metres in the sketch plane. A line runs from the point record of its first endpoint index to that of its second. When an arc's two endpoint indices are equal, the record is the full circle about the centre through that point. When they are distinct, the arc runs about the centre from its first endpoint to its second in its sense, and both endpoints lie at one distance from the centre. §2 gives the endpoint readings of the other sketch-entity record forms ("`ResolvedFeatures` sketch entities begin with"). The indices of a record whose selector has bit 0 set are open item EV-27. The construction state of a full circle with role u16 `1` at +27 and of a line with that role is open item DI-77.

An `sgSketch` object writes, in order:

| Field |
| --- |
| little-endian u32 count *N*, a u16 (`0`; `1` in some parts of `swVersion` 10000, open item EV-52), u16, u16 `0`, little-endian u32 |
| *N* point records; in a spatial sketch each record before the last is followed by a 16-byte gap: eight zero bytes, a little-endian u32 (`0` in most sketches) and the little-endian u32 index (`1` to `15`) of the next record |
| little-endian u32, then curve records for as long as one follows (lines and arcs); a record projected from outside the sketch (an `sgExtEnt_c` at +35) can stand among them, and it can be a point record: a coordinate mask (`1e 00`, `1f 00` or `0e 00`) follows its head where a curve record holds its endpoint indices, and no f64 `-1` stands eight bytes after the mask. The list ends at its last curve record |
| further curve lists: a 12-byte header (little-endian u32 `0` or `0x10000`, a little-endian u32, and a little-endian u32 flag `1`) before each later run of curve records, or a 16-byte header (little-endian u16 `0`, a little-endian u16, then the 12-byte form) before a run of ellipses; or a little-endian u32 alone (as before the first list), or two zero bytes alone (before a list of text records), or — after a list ending in a line from an external reference (5 parts) — eight zero bytes, u32 `0x10000`, a u32 (`0x80000`, `0x800000`), a u32 (`4`, `7`) and u32 `1`; or — after a line that follows a point record or a curve record — six zero bytes, u16 `1`, u16 `0`, two bytes, a little-endian u32, and u32 `1`; then zero bytes, 36 of them in the sketches examined when the last curve list holds lines, 22 when it holds arcs, 20 or 24 when it holds ellipses and 14 when it ends with a parabola (open item EV-16) |
| three dimension groups, each a little-endian u16 count and that many dimension objects; after offset dimensions a group's entries can be relation entries, as in the relation groups (2 designs) |
| eight relation groups, each a little-endian u16 count and that many entries; an entry is an object (a dimension, for example the `sgOffsetDim` objects of an offset) when its first word is a class tag or declaration, a polygon or sketch-pattern entry (below), and an inline relation otherwise. A group that holds polygon or pattern entries is followed by a little-endian u16 count *m* and *m* two-operand relations, each followed by 20 bytes. Some sketches write fewer groups (seven; three in a block definition's sketch): no group count has bit 15 set, so a class tag or declaration where a count would be ends the groups |
| an object pointer to a `suObList` (the sketch's dimension displays) |
| the in-context block: little-endian u32 `0`, a little-endian u16 group count *n*, a little-endian u16 size *k* of the first group, *n* in-context groups (below) — or, when *n* is `0` and *k* is not, chains alone (preceded by 14 zero bytes in some parts of `swVersion` 10000, open item EV-51) — and little-endian u32 `0`; twelve zero bytes in a sketch with no external references |
| when the sketch holds offset entities: `00 00 02 00` and an `sgPGMProfileData_c` object |
| a settings block: 76 bytes (78 in files of `swVersion` 19000 and above, except 76 after offset chains in three parts; in a file below 19000 the block can lead with two more zero bytes, and its four preceding zero bytes can end before the block's first byte; 82 in files of `swVersion` 20000, where the block leads with six more zero bytes), a Unicode `CString`, 42 bytes, a little-endian u32 flag word, a little-endian u32, a little-endian u32 count and that many `moExtensionLineIndicator_c` objects (an object pointer and a little-endian u16 each), and 24 zero bytes: 78 bytes when the count is zero |
| an object pointer to a second `suObList`, holding the sketch's `moSketchRegion_c` regions |
| 38 zero bytes when the second list is empty; when the sketch holds slots, eighteen zero bytes and then its slot map (and after the map, or after the zero bytes alone in a sketch without slots, a little-endian u32, a little-endian u32 count and that many objects: `moSketchChain_c` objects or handles): an MFC `CMap` written as a little-endian u32 next free key, a little-endian u32 count and that many pairs of a little-endian u32 key and an `sgSlot_c` object, followed by zero bytes; an empty map writes the next free key and a count of `0`, and the tail follows at once. An `sgSlot_c` writes a little-endian u32, a little-endian u32 identifier (its key plus one), a 72-byte record head (above; a little-endian u32 at +17, `0` to `3`, not tied to the slot's kind) and six handle objects. The six-handle form holds from `swVersion` 11000; a file of 10000 differs |
| little-endian u32 `3` (or `7`; a sketch with a block list has the form below); a flag byte, `0` when a compressed body (below) follows in place of it; little-endian u32 `0`; a little-endian u16 count *c* and *c* face or edge references; when *c* is non-zero, little-endian u32 `4`, u32 `16`, u32 `1`, a u32 count and that many u32 identifiers; little-endian u32 `0` (absent after a reference list when the leading u32 is `7`); u32 `100000`, u16 `0`, — or u32 `100000` + *G* (the u32 `0` before it is also absent after a reference list whose leading u32 is `3`), a little-endian u16 group count *G* and *G* groups, each a `moOneContour_c` object, a little-endian u16 count and that many `moBBoxCenterData_c` objects (here u32 `1`, four f64, u32 `1`, a u16 identifier, a u16 and eighteen bytes), a u16 and a u32 identifier, the identifiers being `100000` to `100000` + *G* − 1 in some order — an object pointer (null, or a handle), and an object pointer to the `moCompRefPlane_c` object that names the sketch plane |

The compressed body after the u32 `3` (or `7`) and zero flag byte of an `sgSketch` object's last row is the sketch's profile body. The compressed bodies after an in-context group's support reference are snapshots of that support. The profile body of a profile feature is the one in the `sgSketch` object that the feature writes, or in the sketch tail it writes after an `sgSketch` reference.

A relation writes eight zero bytes, little-endian i32 `-1`, sixteen zero bytes (seventeen in files of `swVersion` 18000 and above), a little-endian u32 relation type, a little-endian u32, a little-endian u16 (`0`, or `2` in some) and a little-endian u32 (`0xfffe`, or a small index `0`, `1`, `2`, … in type `47`), then its operand handles, written in place. In files of `swVersion` below 10000 the relation writes fourteen zero bytes after the i32, then the u32 relation type, a u32, a u32 in place of the u16 (its high half is zero) and the last u32; the 30 bytes from the zero run to the last u32 are the same length in both forms. A relation with two operands then writes six zero bytes, a little-endian u16 (`0`, or `3` in some), two `ff ff ff ff` and 24 zero bytes.

A *polygon* or *circular pattern* entry (relation group 7) writes a little-endian u32 identifier, a little-endian u32 count *n* (sides, or instances), ten bytes, a little-endian u16 written twice (*n* for a polygon; for a circular pattern a count that is not always *n*), the centre as three little-endian f64, two line handles, a little-endian u16, the handle of the construction circle, a little-endian u32, the handle of the centre point, u16 `1` and u32 `0`; a placeholder handle (slot `0x777f`, i32 `-2`) is followed by u32 `0`. A polygon then writes u16 `0`; a pattern writes its instance-count dimension, an `sgCircularPattCntDim`. A *linear pattern* writes one entry per direction (relation group 5): a little-endian u32 identifier, a little-endian u32 instance total, eighteen bytes holding the direction's count *n1* and the other's *n2* twice, the direction as three little-endian f64 (a unit vector), two line handles (each placeholder followed by u32 `0`), a little-endian u16 (`1` with real handles), eight zero bytes — or, for a direction taken from a line, u32 `1` (`01 00 01 00` in some), a `moLineRef_w`, its handle block (absent when the reference is a sketch entity's, whose tail holds it), u32 `0` (eight zero bytes in some), seven f64 and seven zero bytes (three or one in some; and in some a zero byte, a second `moLineRef_w` with its block, u32 `0` and seven f64 come first) — its `sgLinearPattCntDim`, the spacing as a little-endian f64 and u16 `1`. Before `swVersion` 11000, the entry can end at the spacing before a counted list of one or more type-`57` relations. Each relation in this form is 126 bytes: eight zero bytes, i32 `-1`, a 30-byte relation head, two 12-byte handle cells, six zero bytes, a u16, eight `ff` bytes, 24 zero bytes and 20 member bytes. The handle cells use known class tags, i32 `-1` after their slots and four zero bytes. At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes, a u16 flag (`0` or `1`), u32 relation type, u32, u16 and u32. The relations after such a group bind the members: for a polygon, *m* relations of type `57` between consecutive sides, each followed by 20 bytes (u16 `0`, the previous, next and own vertex index as u16, u32 `1`, u32 `1`, u32 `0`). Types `4` and `5` take one line operand and type `9` two operands. A relation with three operands (type `13`, symmetric) then writes six zero bytes. A two-operand relation on a spline (type `9`, flags `0x10002`) writes, after its operands, little-endian u32 `0` and a `suObArray` of two entries, an `sgDimEntityHelpData_c` (a little-endian f64, a curve parameter, then u32 `0`) and a null pointer, before its suffix. A `swVersion` 19000 two-operand suffix ends with one more i32 `-1`.

A handle object (`sgPointHandle`, `sgLineHandle`, `sgArcHandle`, `sgEllipseHandle`, `sgParabolaHandle`, `sgSplineHandle`, `sgTextHandle`) writes a little-endian u16 slot, little-endian i32 `-1` (`-2` in a polygon's placeholder handles; a small index, with u32 `0` after it, for an entity of a block instance) and a little-endian u32: ten bytes. An `sgEntHandle` writes a little-endian u16, two little-endian u32 and u16 `0`. An `sgSlotHandle` writes a handle's ten bytes, in any form a handle takes, and then a second twelve-byte cell (a little-endian u16 selector, a little-endian u16 point index, i32 `-1`, u32 `0`) that is not an object and takes no index. An `sgPntPntDist` or `sgCircleDim` dimension writes little-endian u32 `0`, its parameter object in place (whose operands are the dimension's handles), and 34 bytes, or 32 when a class tag follows at +32 (36 after some placeholder entity handles). The last dimension of a group ends where the next group's non-zero count and a dimension's class tag follow, which can be at +32 or +34. A parameter's operand count can exceed the handles written: one `sgPntLineDist` counts 3 operands and writes two handles; a pattern count writes its operands, a back-reference and a null. An `sgValG3Dim` (a three-entity dimension) writes little-endian u32 `0`, its parameter object (two handle operands), the third handle and a little-endian u16 (`1` or `3`). When the parameter's operands already hold three handles, the third handle is not written again; and the last such dimension of a group has no u16, the next group's count following it instead. An `sgCircularPattCntDim` or `sgLinearPattCntDim` writes little-endian u32 `0` and a `moIntegerParameter_c`: the parameter layout with a little-endian u32 value in place of the f64. An `sgOffsetDim` or `sgSkOffsetDim` dimension writes little-endian u32 `0` and its parameter object, whose operands are written as little-endian u16 values (the dimension's index within its relation group, then `1`) rather than handle objects; no bytes follow. A parameter object's trailer with a null tolerance pointer (§ *Dimension display objects*) is 35 bytes, with the operand count at +27; in files of `swVersion` 18000 and above it is 36 bytes with the count at +28. A `suObList` object is an MFC `CObList`: a little-endian u16 count and that many object pointers.

A handle's slot is the position of the record it names among the `sgSketch` object's records of the handle's kind: an `sgPointHandle` counts the point records, an `sgLineHandle` the line records, and an `sgArcHandle` the arc and circle records. Each run of records of one kind holds its count in the little-endian u32 that ends ten bytes before its first record: *N* in the `sgSketch` head; for the lines after the points, the u32 before the last point record's u16 and identifier; for a run after a 12-byte list header, the u32 that ends with the header's first two bytes. The ten bytes before a record are a little-endian u16 external flag, a little-endian u32 and a little-endian u32 identifier. Before a curve record that u32 is the curve's chain identifier, by which a `moSketchChain_c` names the curve. A relation-group entry's operand handles name records the same way.

A CADIR native sketch relation keeps the handle order. For each operand, `sldprt:operand.<i>.kind` identifies its decoded class or marker role, `sldprt:operand.<i>.index` holds its slot when read, and `sldprt:operand.<i>.class-tag` preserves the relation-table class tag. The row flag is `sldprt:native_flags`. These are native options under Rule N(a). An unresolved handle is a model operand with a native pick, by marker identity where available and by slot otherwise. Its typed home is the entity or model pick the handle identifies.

The parameter of a sketch dimension writes, after its tolerance pointer, a 32-byte trailer: the parameter's object identifier as a little-endian u32 at trailer +0, sixteen bytes, the relation code of the dimension's measure as a little-endian u32 at trailer +20 (`1` a distance, `3` a radius, `15` a diameter), the operand count as a little-endian u16 at trailer +24, a little-endian u32 at trailer +26 and two bytes. In files of `swVersion` below 10000 the trailer holds fourteen bytes after the identifier in place of sixteen, the operand count stands at trailer +22, the u32 at trailer +24 and four bytes follow it. In an `sgCircleDim` the 34 bytes after the parameter hold f64 `1` or `0` at +10 and zero bytes elsewhere. In an `sgPntPntDist`, `sgPntLineDist`, `sgLLDist` or `sgPntPntHorDist` they open with a little-endian u16 *a*, *a* again (`1` or `2`) and u16 `1`, and the other 28 bytes are zero.

An `sgExtEnt_c` object writes an object pointer to a `moSketchExtRef_w` object, which writes an object pointer to a `moCompSketchEntHandle_c` object. That object writes a component (a `moUnitComponent_c` or `moContextChainComponent_c` object), a little-endian u32 feature number, a little-endian u32 time stamp, a handle object, a little-endian u32, u16 `0` and an object pointer. When that pointer is null, 58 bytes follow (holding a little-endian u32 at +4, three i32 `-12345` at +20 and a version number at +36, and ending with twelve zero bytes, i32 `-1` and u16 `0`, or with eighteen zero bytes after the version); the version is zero or a multiple of 100 from 4400, or 54 in older files and in some of `swVersion` 14000, which end with fourteen zero bytes after the version; when it is a second context component, twelve zero bytes, i32 `-1` and u16 `0` follow (fourteen zero bytes in older files). Then come an object pointer to a `moPointBackedUpData_c` object, and, when six zero bytes and a string marker follow, those six bytes and a Unicode `CString` naming the external entity (for example `Point1@Origin`). A named two-sentinel sketch handle block has 20 native bytes, two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes; its name follows at block +54. The version word can be zero. When the component is a `moCompEdge_c`, its `moEdgeRef_c` ends with its hops and eight zero bytes; the two i32 `-12345` of the handle block stand 86 bytes after those zero bytes (82 in files of `swVersion` below 10000), the version word stands 12 bytes after them, and the name follows the block. When the component is a `moCompVertex_c` whose reference has a name, six zero bytes follow the component and then a handle block of 54 bytes: 20 bytes, the two i32 `-12345`, four zero bytes, the version word (zero, or a multiple of 100 from 4400) and eighteen zero bytes; the name's string marker stands directly behind it. In files of `swVersion` below 10000 the block is 50 bytes: the two i32 `-12345` stand 16 bytes into it and the name's string marker 50 bytes into it. A `moPointBackedUpData_c` object writes three little-endian f64.

A sketch can hold the origin point's projection: a point record at (0, 0) whose +35 pointer is an `sgExtEnt_c`, whose `moCompSketchEntHandle_c` names the origin sketch (its feature number and time stamp) and its point (`sgPointHandle` slot `0`), holds a `moUnitComponent_c` whose u32 at +15 is `10001`, `10002` or `10021`, and ends with the origin point's name, which is localized (`Point1@Origin` in English); the record writes kind `1` or `2`, locus `04 00 02 00`, u16 `6` after its coordinates and no curve use, and the record before it writes u32 `1` (the count of the one-record array that follows) in place of its u32 `0`. A user sketch can also hold a point record at (0, 0) without the projection. A sketch of one circle about the origin holds three point records: the centre (kind `1`, locus `04 00 02 00`, u16 `0`, one curve use and no handle), the circle's point (kind `0`, locus `05 00 01 00`, u16 `2`, two curve uses and the circle's `sgArcHandle`) and the projection. The u32 before the records is `2` and the records' next identifiers are `1`, `3` and `0`: the circle's point is record `1`, the centre `2` and the projection `3`. Its curve record writes kind `1` and locus `04 00 02 00`, or kind `0` and locus `05 00 01 00`, and the third relation group holds one coincident relation (type `9`) on the projection's point handle and then the centre's. A full circle's point record lies at 17° from the centre: at (*r* cos 17°, *r* sin 17°) from the centre in the sketch's axes, for radius *r*. A top-level sketch of one circle writes u32 `10001` in its projection's unit component and the arc list header's chain identifier `1`; one written in place writes `10002` and `2`. In a top-level sketch of one circle the handle's block is the 58-byte form with eighteen zero bytes after the version (`9000` or `5000`) and no backed-up point, or the 54-byte form holding version `14000`, whose u32 at +4 is the sketch's plane-reference identifier, followed by a `moPointBackedUpData_c` at the origin and six zero bytes before the name. What the u32 at +4 and the unit component's u32 number is open (EV-16).

A `moCompRefPlane_c` object writes a `moUnitComponent_c` object, a little-endian u32 feature number and a little-endian u32 time stamp. When the feature number is `-1` the plane is a `moRefPlane_c` feature written in place (its name pointer null), followed by its plane-data object, and the object ends there. A plane reached from a sketch's external entity writes, after the time stamp, u16 `0` and the tail of a `moCompSketchEntHandle_c` instead. Otherwise it writes little-endian u16 `0`, the plane's little-endian u16 feature-object identifier, u16 `0` and a flag byte; twelve little-endian f64 (a transform) when the flag is `1` and three when it is `0`; little-endian f64 `1`; and a trailer: one or three zero bytes, a little-endian u32 (`4` or `3`), a little-endian i32, u32 `0`, a little-endian u32 identifier, a little-endian u32, a little-endian u16 count and that many identity hops of the face the plane lies on, a little-endian u16 count and that many identity hops of that face's boundary edges, and four zero bytes (31 bytes when both counts are zero; §2 describes its start). The object is 70 bytes after the time stamp without the transform and 142 with it when the counts are zero. A sketch on the Front plane writes identifier `3`, flag `0` and three zero f64. A sketch on the Top or Right plane writes identifier `2` or `1` and flag `1`, and its transform is the plane's rotation, row by row, whose columns are the plane's first axis, second axis and normal, then a zero translation: `1, 0, 0, 0, 0, 1, 0, -1, 0` for Top and `-0, 0, 1, -0, 1, 0, -1, 0, 0` for Right. In a part of `swVersion` 14000 the origin sketch's plane reference writes, after its three zero bytes, u32 `4` or `3`, i32 `-7`, u32 `0`, an identifier (`101`, `102`, `103`, `104` or `107`) and u32 `0`; a top-level user sketch's writes u32 `4`, i32 `-1`, u32 `0`, an identifier and u32 `1` or `6`. The user sketch's identifier is greater than the origin sketch's in the same part. The origin sketch's identifier can equal a body identifier of the part's `moAtom_c` objects; the user sketch's equals none of them. What the identifier numbers is open (EV-16). A plane in an assembly's context (`swVersion` 17000) writes, after the identifier and u16 `0`, little-endian u16 `1` and a `moContextChainComponent_c` (form C, below), four f64 (a box), six f64 (a point and a normal) and its frame twice: the flag byte, f64 values and f64 `1`; then 31 zero bytes, a byte `1` and 15 zero bytes; then the second frame and the trailer. A hop's producer pointer can write the producing feature in place, so a sketch on a face of an earlier feature holds that feature, and the features it references, inside its plane reference.

A `moDimText_c` (sketch text, `swVersion` 14000 to 19000) writes the text as a Unicode `CString`, its position (three little-endian f64), little-endian u32 `1` and a `utCharFormat_c`. The `utCharFormat_c` writes the font name (`CString`); eight eight-byte slots: the height as an f64, or f64 `-1` and the point size as a little-endian u32 in the next slot, then a spacing f64 and a width factor `1` among the others; a little-endian u32 (`0` or `1`, or a u32 code followed by u32 `1`); four f64; and the text's outlines: a little-endian u32 loop count *n* (three for a `B`), *n* little-endian u32 segment counts summing to *S*, *S* little-endian u32 segment kinds (`1` or `2`), *S* little-endian u32 point counts summing to *P* (a segment's end points are counted in each segment), and *P* points of three f64. The `moDimText_c` then writes little-endian u32, u32 and a character count *m*; when *m* is non-zero, *m* character positions (three f64), *m* little-endian u32 loop counts (in reverse character order), then per character its normal (two f64) and an eight-byte font identifier, then a little-endian u32 of flags (`1` in a vertical text) and u32 `0`; two f64 (`1e-6`), 18 zero bytes, f64 `1` and little-endian u32 `0`. A text whose u32 after its position is `3` has a null format pointer, and the format's flag, four f64 and the outlines follow in place. Text on a path then writes a `suObArray` of the path's curve references (whose handle tails write u16 `1` where others write u16 `0`), six f64, nine zero bytes and a compressed body (the path's geometry). A path's `moLineRef_w` can write a little-endian u32 `0` after its handle block, before the six f64. Both forms end with the text again (`CString`), little-endian u32 `1` and u32 `1`. A list of text records is preceded by two zero bytes in place of a curve list's header.

A `moSketchRegion_c` region writes an object pointer to a `suObList` of the handles of its boundary curves; when 30 zero bytes do not follow, the region ends there. Otherwise it writes 30 zero bytes, two little-endian u32, and one or more `moSketchChain_c` objects written in place. In a file of `swVersion` below 11000 whose region has no chain, the 30 zero bytes are followed by six zero bytes in place of the two u32, and the sketch tail's marker (u32 `3` or `7`) follows at once (open item EV-48). A `moSketchChain_c` chain writes a little-endian u16 count *n*, *n* little-endian u32 curve identifiers, a little-endian u16 count *k* and *k* little-endian u32 (*k* is `1`, `2` or `3`; `2` and `3` in a sketch holding text), six little-endian u32 (`6`, `-1`, `0`, `0`, `5`, `5`), a Unicode `CString`, a little-endian u16 count (`0` or `2`) and that many handles, a little-endian u32 and twenty zero bytes. A curve identifier is the chain identifier the ten bytes before the curve's record hold. When *k* is `1`, its u32 is the chain's index among the sketch's chains: the indices are `0` to the chain count less one, each once, in any order. A sketch whose region list is empty writes its chains in that tail list: after the list's 30 zero bytes, the chain count twice as little-endian u32, then the chains in place; 38 zero bytes are that form with no chains. A region holds the same 30 zero bytes, count pair and chains after its handle list.

An *in-context group* records sketch geometry converted from another document in an assembly. It writes *k* `moSketchExtRef_w` objects, *k* little-endian u32 identifiers, *k* handle lists (a little-endian u16 count and that many sketch handle objects), a little-endian f64 (an offset distance) and a little-endian u16, a little-endian u32 support type (`1` a face, `2` a loop), the support reference (a `moSingleFaceRef_w` or `moLoopRef_w` object), `00 00` for a face or little-endian u32 `2` and u32 `0` for a loop; then, in an in-context part, little-endian u16 `1`, a `moContextChainComponent_c` object, twelve zero bytes and i32 `-1` (twelve zero bytes alone after a component written at version 14000), or otherwise eight zero bytes and the handle block of a `moCompSketchEntHandle_c` up to its i32 `-1` (three values in place of its three i32 `-12345` in older files); for a face, four little-endian f64; then a little-endian u32 count and that many compressed bodies; for a face, u16 `0` when bodies were written and two little-endian u32; then one or more chains. A chain writes a little-endian u32 count *c*, *c* little-endian u32 identifiers, a little-endian u32 (`0`, `1` or *c*), a little-endian u32 (the chain's index in its block) and six little-endian f64, and is followed by a little-endian u16: `1` when another chain follows, otherwise the next group's size, `0` after the last group. A group's size can be `0` before the last group: an empty group writes ten zero bytes, a little-endian u32 support type, `00 00 01 00 01 00` and its chains, which omit the u32 after their identifiers. A non-zero word after the last group introduces one more chain list before offset-entity data. A group with support type `0` (no support; an offset group, with a non-zero offset distance) writes u16 `0` and then its chains. An offset group's chain can have no identifiers: u32 `0`, then the group's size, u32 `1` and u32 index. A chain whose index is `0` and whose sixth f64 after an extra f64 is followed by u16 `2` and an `sgPGMProfileData_c` carries offset entities (the u32 after its identifiers can differ from `0`, `1` and the count): an f64 offset distance precedes its six f64, and u16 `2` and the offset profile data (`sgPGMProfileData_c`) follow it in place of its u16 and of the settings' u32 `0` and `00 00 02 00`. A *compressed body* writes a zero byte, a little-endian u32 *A*, a zero byte, a little-endian u32 *B* = *A* − 5 and *B* bytes: a 16-byte identifier (`23 1d d5 71 da 81 48 a2 a8 58 98 b2 1b 89 ef 99`), the little-endian u32 uncompressed and compressed lengths, a zlib stream that inflates to a Parasolid transmit file, and eight bytes.

A `moSketchExtRef_w`, `moSingleFaceRef_w`, `moLoopRef_w`, `moLineRef_w`, `moCircleRef_w`, `moCylinderRef_w` or `moSurfaceRef_w` object writes an object pointer to the referenced model entity (`moCompEdge_c`, `moCompFace_c`, `moCompLoop_c`, `moCompSketchEntHandle_c`). For a reference that keeps a backed-up copy, 58 zero bytes and the tail of a `moCompSketchEntHandle_c` follow (from its little-endian u32 after the handle): in an in-context part the component pointer is the `moContextChainComponent_c` the copy was taken through, followed by twelve zero bytes, i32 `-1` and u16 `0`. In some parts of `swVersion` 10000 the handle block has twelve zero bytes after its version u32, and the next non-zero word follows them (open item EV-56). Then comes the backed-up geometry: a `moLineBackedUpData_c` object (two `moPointBackedUpData_c` objects and a little-endian f64) or a `moArcBackedUpData_c` object (two points, a little-endian f64, little-endian u32 `1`, a centre point and a little-endian f64). When six zero bytes and a string marker follow, those bytes and a Unicode `CString` naming the entity end the object. `moCompLoop_c` has the layout of `moCompEdge_c`, and `moLoopRef_c` that of `moEdgeRef_c`.

The relation groups' meaning, the fields this section leaves unnamed, the compact `ff ff 07 00 01` record generation, and the 4 zero bytes some sketches write after the relation groups are open item EV-16.

#### In-context references

A part edited in the context of an assembly refers to other documents through context components. A `moContextChainComponent_c` object stands where a `moUnitComponent_c` may: it writes little-endian u16 `2`, an object pointer to its `moReferenceChain_c`, an object pointer to a component, the bytes `00 00 04 00 01 00 00 00` (`05` in place of `04` in some; in some parts of `swVersion` 10000 a word of 70 or more, open item EV-57), a little-endian u32 flag word (`0` or `0x4000`) and a little-endian u32 identifier. When the next u32 repeats the identifier (form A), it writes that u32, a little-endian u32, 24 bytes (mostly zero), sixteen `ff` bytes, 20 bytes and the optional version number. In some parts of `swVersion` 10000 the 24 bytes are 25 (four zero bytes, u32 `1` and seventeen zero bytes) and the object of the referenced entity (a `moEdgeRef_c` or a `moVertexRef_c`) follows them in place of the sixteen `ff` bytes and the 20 bytes (open item EV-57). In form C (`swVersion` 17000) it writes one transform block, ten zero bytes, four little-endian u32, the version number, twelve zero bytes and little-endian i32 `-1`, and ends there. Otherwise (form B) it writes two transform blocks, six little-endian u32 (the first two `0`, or a pair such as `0x2007, 0` or `0, 3`) and the optional version number. A transform block writes `01 00`, a flag byte, twelve little-endian f64 when the flag is `1` and three when it is `0`, little-endian f64 `1` and a zero byte.

A `moReferenceChain_c` object writes a little-endian u16 (`0` or `1`) and an object pointer to a `moExtFeatureList_c`, which writes a little-endian u32 count and that many `moExtFeature_c` objects. A `moExtFeature_c` object writes object pointers to the `moCStringHandle_c` objects holding the referenced document's path and title, three bytes (`03 00 00`), a little-endian u32 time stamp, two Unicode `CString` values, a third `CString` when i32 `-1` does not follow the second value, a zero byte and a `CString` (both absent when i32 `-1` follows the second or third value at once), i32 `-1`, a zero byte, a little-endian u32, an object pointer to the `moCStringHandle_c` holding the component instance name, u16 `0` and a little-endian u32 (usually `-1`). The `moExtFeatureList_c` holding them writes, after its features, a little-endian u32, the configuration name as a Unicode `CString` and a little-endian u32 (`0`, or `-1` when the name is empty); a list holds one feature per assembly level. A `moExtObject_c` object writes 12 bytes after its configuration name in files of `swVersion` below 17000 and 16 from 17000.

A `moFaceRefPlnData_c` object has the layout of `moDefaultRefPlnData_c` with these differences: the three f64 after the two u32 and the byte are absent; the u32 that follows is `1` or `5`; and after the twelve final bytes, an object pointer follows (a `moCompFace_c`, or a `moCompRefPlane_c` when the u32 is `5`). A copy of the face's geometry can follow, after either the in-context sequence below or a handle-style block (u32 `0`, u32 `0`, u32 `1`, three i32 `-12345`, the version, i32 `-1`). When the geometry has no trailer of the form below (files below `swVersion` 15000, and some later), it is the plane as a mirror pattern's plane writes it: a box (f64 `-1`, `1`, `1`, `-1`), a point and a normal, a flag byte, three or twelve f64, f64 `1` and zero bytes up to the next object. Otherwise its layout is not decoded; it ends with a fixed trailer: a transform block's f64 `1`, one or three zero bytes, little-endian u32 `4` (`2` or `3` in some), i32 `-1`, u32 `0`, a little-endian u32 identifier, a little-endian u32 and either six zero bytes (eight, or four, before an object or the end of the stream) or, as in the plane trailer, a little-endian u16 count and that many hops, a little-endian u16 count and that many hops, and four zero bytes (none before the next object in parts of `swVersion` 10000; open items EV-18, EV-54). A `moAbsoluteRefPlnData_c` (a thread's plane) has the layout of `moDefaultRefPlnData_c` without the three f64 before the u32 `1`; `moFixedRefPlnData_c` has the same layout (a hole wizard's sketch plane, written in place with the frame and short trailer). A plane defined by references (`moConstraintCoincPlaneRefplaneData_c`, `moConstraintMidPlaneRefplaneData_c` and the other `moConstraint…RefplaneData_c` classes) has the same layout without those three f64, a u32 that is not `1` (for example `29`), and after the twelve final bytes a `moConstraintRefplaneInterfaceData_c`. That object writes three object pointers, one per reference slot: a geometry object (`moRefPlaneCoincidentGeom_c`, `moRefPlaneMidPlaneGeom_c`, `moRefPlanePerpendicularGeom_c`, …) or null. A geometry object writes the reference (a `moPlaneRef_w`, or null); when the reference's entity is a face, its handle block and the plane as a mirror pattern's plane writes it (a box, a point and a normal, a flag byte, three or twelve f64, f64 `1` and 21 zero bytes) follow, and a `moCompRefPlane_c` entity has that form itself. The handle block of a geometry object holds three i32 `-12345`, u32 `0`, the u32 version word, 12 zero bytes and i32 `-1`; the shorter form holds two i32 `-12345`, u32 `0`, the u32 version word and eight zero bytes. A `moPerLinePtRefPlnData_c` or `moFacePtRefPlnData_c` plane writes object pointers to its references after the twelve final bytes, and ends before the next object with eight zero bytes and u32 `1`, with four zero bytes, seven f64 and fifteen bytes, or, after a `moCompReferenceCurve_c` reference, with four zero bytes, u32 `1` and six zero bytes. Then come u32 `0` after a reference, two little-endian f64 and 24 zero bytes; a line reference whose slot ends at once writes none of them and the next geometry object follows. In an in-context part, `00 00`, little-endian u16 `1`, a context component, twelve zero bytes, i32 `-1` and the face's geometry follow: six f64 (a box), an f64, three f64 (a normal), a transform block without its leading `01 00` (a flag byte, twelve or three f64, f64 `1`), a flag byte and three f64, and further fields of varying length (open item EV-18).

`moCompVertex_c` has the layout of `moCompEdge_c`, `moVertexRef_c` that of `moEdgeRef_c`, and `moTempAxisRef_w` that of `moSketchExtRef_w`.

A `moOneContour_c` writes a little-endian u16 count and that many edge references. An edge reference whose first u32 is `2` has a 36-byte header and holds a `moVertexRef_c` before its counted hops. A `moVertexRef_c` writes a 38-byte header (i32 `-1` twice, a little-endian u32 count, a u32, u32 `0`, two f64 and u16 `0`), its hops, eight zero bytes, the optional version number and u32 `0`, then a little-endian u32 count and that many points of three f64 (a u32 `2` can stand in place of the first four of the eight zero bytes). A vertex reference from a sketch (`moCompVertex_c`) is followed by six zero bytes, the 58-byte block (54 in older files, whose name follows 18 zero bytes after the version in place of 22 (open item EV-50); and in some older files the three i32 `-12345` of a handle block are other values) of a `moCompSketchEntHandle_c`, the backed-up point and an optional name; in an in-context part, by u32 `0`, a `moContextChainComponent_c`, twelve zero bytes, i32 `-1`, u16 `0`, the backed-up point and the name. A `moContourChooser_c` with several contours, each with its own boxes, writes a little-endian u16 count *G* and *G* groups of a `moOneContour_c`, a u16 count and that many boxes, then the fields below once. With no contours it writes u16 `0`, u16 `1`, a null box, a u16 identifier, two little-endian u32, a u16, a `suObArray` of `moSketchChain_c` objects and the two hop lists; or the fields below without the u32 that follows a box. Otherwise it writes a little-endian u16 count and that many `moOneContour_c` objects, then a little-endian u16 count and that many entries of a `moBBoxCenterData_c` (here u32 `1`, four f64, u32 `1`, a u16 identifier, u16 `1`, fourteen zero bytes and a u32), a little-endian u32, a u16 identifier, two little-endian u32, three little-endian u16, a u16 count and that many face hops, and a u16 count and that many edge hops. In both forms the second and third of the three u16 can be replaced by a `suObArray` of `moSketchChain_c` objects, as in the form with no contours. A box whose u16 after the identifier is `2` writes two more zero bytes after its u32. A plane trailer's u32 type can be `2`, and the form with the u32 can end with two, six or eight zero bytes before the next object; the short trailer of an in-place plane can be twelve zero bytes in place of its last three u32 (an edge flange's or hole wizard's sketch). A plane reference's trailer, and the trailer of an in-context face geometry, can omit the u32 after the identifier; it then ends with two zero bytes rather than four. When a `moContourChooser_c` follows the identifier, the trailer writes a little-endian u16 (`1` or `6`), the chooser, a little-endian u16 count and that many hops, and two zero bytes. In parts of `swVersion` 10000 the count and the hops, or the two zero bytes, are absent where the next object follows the chooser, or the hops, at once; the geometry trailer of a `moFaceRefPlnData_c` ends the same way (open item EV-49).

A `moDimTolerance_c`, the tolerance a parameter's trailer points to, writes a little-endian u32 kind, a u32, two f64 (the limits), a group of a byte `1`, three f64 and two `CString` values, a byte, u32 `1`, a byte `1`, three f64 and zero bytes: six, or two in files of `swVersion` below 10000. Three `CString` values and u32 `0` follow when a `CString` stands after the zero bytes.

A `moTempAxisRef_w` temporary axis writes an object pointer to the face it comes from (in older files the zero runs after the version, or after a context component, are twenty bytes with no i32 `-1`); then `00 00`, little-endian u16 `1`, an object pointer (a context component, or null); after a context component twelve zero bytes and i32 `-1`; after null, u32 `0`, a little-endian u32 identifier, twelve zero bytes, three i32 `-12345`, u32 `0`, the optional version number, twelve zero bytes and i32 `-1`; then eight zero bytes, seven little-endian f64 (a point, a scalar and a unit direction), 59 zero bytes (7 in files of `swVersion` 14000) and a Unicode `CString`. After a null context pointer the block that follows the twelve zero bytes can instead hold two i32 `-12345`, u32 `0`, a little-endian u32 stream address and sixteen zero bytes; the seven f64, the zero run and the `CString` follow it unchanged.

A `moCompEdge_c` written in a fillet's edge list is followed by 62 zero bytes (the 58 zero bytes and the zero u32 that open an empty backed-up tail). A `moCompFace_c` or `moCompEdge_c` whose component is an in-context one of form A writes a `CString` (`NONE`) after its byte. A mark record of the id-range form whose hops are such faces writes u16 `0` and the face's GUID (`CString`) after each, and then sixteen zero bytes and a second hop list and reference list before its six zero bytes. An `edgeRadiusObject_c` can end after its edge's 66 zero bytes when the next radius follows, and its byte `1` is `0` in another.

A `Fillet_c` fillet writes a feature, 58 bytes, and a `moPMarkRecord_c` in its *id-range* form: a little-endian u32, a little-endian u32 identifier, u32 `1`, a second identifier, sixteen zero bytes, a little-endian u32, 30 zero bytes (16 in some), a little-endian u32 count and that many identity hops, a little-endian u16 count and that many edge references, and six zero bytes — or, in place of the six bytes, a `suObList` of edge references (a chamfer's; in files of `swVersion` 12000 there are no six bytes). Then come `suObList` objects (the first holds the filleted edges), little-endian u32 `1`, u32 `0`, a `suObList`, u16 `0` and a `suObList` of `edgeRadiusObject_c` objects. An `edgeRadiusObject_c` writes its radius display dimension, a `moCompEdge_c`, 66 zero bytes (62 in files of `swVersion` below 10000), a byte `1`, a `suObList`, 58 bytes (two f64 `0.5` among them), a little-endian u32 count and that many component objects. Then come edge and face objects (`moCompEdge_c`, `moCompFace_c`), an edge preceded by a little-endian u16 (`0`, `2` or `16`) and sometimes followed by its 62-byte tail; a run of zero bytes and eight `ff` bytes; eight zero bytes; a little-endian u32 count *K* and *K* entries of two little-endian u32 (the second a flag), the radius as a little-endian f64 and a `moCompEdge_c` with its 62-byte tail; and an end block of 39 or 40 bytes: u32 `6`, u16 `0`, five little-endian u32 of at most `0xffff` (the first `0x5230`) and 13 zero bytes, or 14 when the next byte is zero too. A face fillet writes a `moCompFace_c` and u16 `0` between its `suObList` objects, `faceRadiusObject_c` radii, little-endian u32 `0` and a u32 identifier in place of the eight zero bytes, and faces in place of the entries' edges. A `faceRadiusObject_c` writes its radius display dimension, a `moCompFace_c`, u16 `0`, a byte `1`, a `suObList`, 58 bytes (two f64 `0.5` among them), a little-endian u32 count *n* and *n* triples of a `moCompFace_c`, a null pointer and a `moCompEdge_c`. In fillet identity hops, the u16 before the `moFR_c` can be non-zero. A `moIndirectSurfIdRep_c` hop wraps one child hop, as the mirror-pattern hop does.

A `moShell_c` feature (parts of `swVersion` 10000) writes a feature and 58 bytes, and then a `moPMarkRecord_c` in its id-range form. The record there has no hop count, no reference count and no six zero bytes after its 30 zero bytes: its `suObList` of the faces follows them at once (open item EV-53). Then come a block of selection data and the thickness, a `moLengthParameter_c` written in place after a u32 `1` and shown as a feature dimension. After the thickness come an object reference, further selection data, a second placement block, zero bytes, a second `suObList` and u16 `0`. That second placement block has, after its four `CString` values, zero bytes and a short block of two `CString` values, 12 bytes and a `CString`, in place of the 262 bytes, the `CString`, the 40 bytes and the `CString` (parts of `swVersion` 10000). The decoder frames the selection data by the thickness, the first named object behind the record, and by the second placement block, the first `CString` behind the thickness (open item EV-53).

The edge references inside a blend's `moPMarkRecord_c` are the record's own references, and they can name edges that the blend does not select. The edges a fillet blends are the `moCompEdge_c` objects of its first `suObList` and of its `edgeRadiusObject_c` objects, which lie outside the record; a chamfer's edge list lies after its record in the same way. A compact edge-selection vector that lies inside a `moPMarkRecord_c` is not an operand of the feature that holds the record.

Offset entities: an `sgPGMProfileData_c` object writes a little-endian u16 count and that many `sgPGMLoopOffsetData_c` loops, a little-endian u16 (`0x245`), the offset distance as a little-endian f64, zero bytes (eight, or 22), and a little-endian u32 count *n* with *n* little-endian u32 loop identifiers (those of the next profile). When *n* is `0` the profile ends; otherwise a little-endian u32, u32 `0`, the next offset distance as an f64, six f64 (two points), u16 `2` and the next `sgPGMProfileData_c` written in place follow. An `sgPGMLoopOffsetData_c` writes two little-endian u32 identifiers and a little-endian u16 count and that many `sgPGMLoopOffsetEdgeData_c` objects (one little-endian u32 each). A sketch with several offsets thus writes `00 00 02 00` and a chain of profiles.

A `moContextUnitComponent_c` (a component in another configuration or document) stands where a `moUnitComponent_c` may. It writes little-endian u16 `2`, a little-endian u16, little-endian u32 `1`, the configuration name as a Unicode `CString`, 44 bytes, sixteen `ff` bytes, 20 bytes and the optional version number. A `moSolidRef_w` writes one object pointer (a `moCompSolidBody_c`). A `moSavedExtBody_c` saved body writes a feature, a feature body head, a `moPMarkRecord_c`, sixteen zero bytes, a `moSolidRef_w`, a little-endian u32 count and that many u32 identifiers, i32 `-1`, u32 `0`, four little-endian u32, a transform block, ten zero bytes, four little-endian u32, the optional version number, twelve zero bytes, i32 `-1`, u32 `0`, a little-endian u32 count and that many compressed bodies. Then come u16 `1`, an object pointer, a rotation (nine f64), u32 `1`, a translation (three f64), u32 `0`, f64 `1`, 55 zero bytes, the configuration name as a Unicode `CString` and u32 `0` (four more zero bytes when the stream ends there). A `moDerivedSurfIdRep_c` identity hop wraps one child hop and ends with a little-endian u32.

A `moMBimport_c` import feature writes a feature (whose inputs are the imported tree's folders, below), a feature body head, a `moPMarkRecord_c`, the import's name and source path as Unicode `CString` values, little-endian u32 `1`, a little-endian u32 body count *n* and *n* pairs of a little-endian u32 body identifier and a `mbBodyImportIDMaps_c` object; then a little-endian u32, u16 `4`, u16 `1`, u16 `0`, a FILETIME, the source format and schema as `CString` values (`STEP`, `AP214`), u32 `0`, a little-endian u32 and u32 `0`. A `mbBodyImportIDMaps_c` object writes a little-endian u32 count and that many entries of a `CString` (`MISSING_PERSISTENT_ID`) and two little-endian u32.

#### Dimension display objects

A feature or sketch dimension is shown by a display object, `moDisplayDistanceDim_c`, `moDisplayRadialDim_c`, `moDisplayAngularDim_c`, `moDisplayDiameterDim_c` or `moDisplayRevolveDim_c`. In files of `swVersion` 9000 and above, each writes 151 bytes, a little-endian u32 count and that many little-endian u32 object identifiers, a Unicode `CString` after 105 bytes (below `swVersion` 11000), 109 bytes (from 11000 below 14000) or 261 bytes (from 14000), and 132 bytes; in older files the object is 404 bytes long with no count entries and no string. It then writes an object pointer to its dimension handle and one to its `moFavoriteHandle_c`. The 122 bytes once read after a `moDisplayRevolveDim_c`'s favourite are that handle's view block.

A parameter shown by a feature dimension (under a `ParallelPlaneDistanceDim_c` or `AngleDim_c`) writes, after its value, a zero byte and its `moDimTolerance_c` when it has a tolerance (some parts), or else a 23-byte trailer (a zero byte, a null tolerance pointer, the little-endian u32 object identifier, sixteen zero bytes) and then a placement block: a prefix of 84 bytes plus 82 bytes for each of a number of items, four Unicode `CString` values, 262 bytes (234 for a `moScalerParameter_c` or `moIntegerParameter_c`), a `CString`, 40 bytes and a `CString`. The prefix's item count is open item EV-17. The prefix holds numbers only: a word in it that looks like the class tag of a known class opens no object and takes no map index. A dimension that shows a back-referenced parameter writes the same prefix after its object pointer. The dimension objects under a `moFeatureDimHandle_c` can be `ParallelPlaneDistanceDim_c`, `AngleDim_c`, `moScalerDim_c`, `ThreeDRadiusDim_c`, `ThreeDdiameterDim_c` and `moNumberDim_c` (integer); each writes little-endian u32 `1` and an object pointer to its parameter.

A `moFeatureDimHandle_c` object writes 42 bytes, sixteen `ff` bytes, 20 bytes, the optional version number (as in `moUnitComponent_c`), 14 bytes, a zero byte, little-endian i32 `-1` and six zero bytes (103 bytes, or 107 with the version); in files of `swVersion` below 11000 it writes 42 bytes, fourteen zero bytes, a zero byte, little-endian i32 `-1` and six zero bytes (67 bytes), then an object pointer to the dimension object it shows (for example a `ParallelPlaneDistanceDim_c`, which writes little-endian u32 `1` and an object pointer to its parameter). When the dimension object is new but its parameter is a back-reference, the parameter's post-value data and placement block follow the dimension object (sheet metal). In both back-reference forms the placement gap is 234 bytes for a count (an integer parameter) and 262 otherwise. When that pointer is a back-reference to a dimension written before, the handle itself carries the dimension's placement block: six bytes, four `CString` values, 262 bytes, a `CString`, 40 bytes and a `CString` (files of `swVersion` 12000). A sketch dimension handle (`moSkDimHandleValG2_c`, `moSkDimHandleRadial_c`, `moSkDimHandleOffset_c`) writes the same 103- or 107-byte prefix, 12 bytes, four Unicode `CString` values and 310 bytes; `moSkDimHandleLinearPattCnt_c` and `moSkDimHandleCircularPattCnt_c` write 282 in place of the 310. `moDisplayScalarDim_c`, `moDisplayCircularPattCntDim_c` and `moDisplayLinearPattCntDim_c` have the display-object layout.

A `moRefDimHandle_c` object (the display dimension of a spatial sketch) writes the same 103- or 107-byte prefix and then an object pointer to a `moRefDim2E_c` object. A `moRefDim2E_c` object has a 29-byte prefix (30 bytes in files of `swVersion` 19000): u32 `2` at +0, two native u32 words at +4 and +8, sixteen zero bytes at +12 (seventeen at 19000), and a frame flag at +28 (+29 at 19000). Flag `0` selects three f64 translation components. Flag `1` selects nine f64 rotation components and three f64 translation components. The frame is followed by a 45-byte tail: f64 scale `1` at +0, bytes `0`, `1` at +8, three f64 direction components at +10, bytes `0`, `1` at +34 and nine zero bytes at +36. All numbers use little-endian order. The object is 98 or 170 bytes (99 or 171 at 19000). The two native words retain their stored values (DR-1184).

A `moSkDimHandleValG2_c` object of a spatial sketch writes the same 103- or 107-byte prefix and then, in place of the 12 bytes of a planar handle, an 18-byte spatial head, in files of `swVersion` 19000 a u32 `1`, and two operands. The spatial head stores a u16 identifier at +0, a u32 flag of `0` or `1` at +2, and twelve zero bytes at +6. Each operand is a u16 `13` and an object pointer to a `moCompSketchEntHandle_c`. The object of an operand writes a unit component, two u32 words, an entity handle object, and a u32 ordinal (`2,3` or `3,5` in operand order); it writes no tail block. A block of 16 bytes (files of `swVersion` 14000) or 18 bytes (files of `swVersion` 16000 and 19000) follows the second operand. Four Unicode `CString` values and 310 bytes follow the block, as in a planar handle. A spatial sketch writes the display dimension objects that follow its tail object in the same way as the first: a `moDisplayDistanceDim_c` object, with its handle objects, and a `moFavoriteHandle_c` object after it. The sketch's settings follow the last of them.

A `moFavoriteHandle_c` object writes 206 bytes, four Unicode `CString` values, 92 bytes, two `CString` values, 12 bytes, a `CString`, 40 bytes (in files of `swVersion` below 10000 the block is 36 bytes for the handle of a sketch dimension's display, and for every other handle whose 36 bytes a nonzero u32 follows: the flag word, or the class tag of an object that follows at once), a `CString` (absent in files of `swVersion` below 11000), a little-endian u32 flag word and 50 bytes: 436 bytes when its strings are empty (432 below 11000). When bit 7 of the flag word is set, 52 bytes, a `CString` and 18 bytes follow (14 in files below `swVersion` 16000, 12 in files of `swVersion` 13000 unless an object starts 14 bytes on and not 12; 8 for a handle that has the 36-byte block). When bit 16 is set, the 50 bytes are 85: a byte `1`, ten little-endian f64 and a little-endian u32; with bit 0 also set, little-endian u32 `0` and a `CString` follow. Other tails: none after the last `CString` for a pattern-count dimension's handle, or when an object follows at once; u16 `0` when an object follows it (a circular pattern's); 28 bytes (u32 values `0`, `0`, `1`, `0`, `1`, twelve zero bytes) before a reference object; a flag and 46 bytes below `swVersion` 15000 when neither bit 7 nor bit 16 is set (`0x200`); and, in files of `swVersion` 20000, four more zero bytes than the 50 of the flag word's tail before the next object; and, before an extrusion's 76-byte block, 54 zero bytes, 50 in files of `swVersion` 14000 and 52 (open item EV-20); 52 rather than 50 before a sketch's in-context block, told by what follows: a header read without the two bytes gives group counts or a first chain count that is not a count. When bits 11 and 15 of the flag word are both set (`0x388886`, `0x388896`, `0x1b88886`, `0x1b88896`), the handle ends with a view block: little-endian u32 (`0` or `1`), nine little-endian f64 (two directions and a point), eight zero bytes, a flag byte, three or twelve little-endian f64 (twelve when the flag is `1`), f64 `1`, a zero byte and little-endian u32 `1` — 122 or 194 bytes. No handle without both bits writes it. In files of `swVersion` 10000 and 11000, twelve zero bytes can follow the bit-7 `CString` when the complete view block follows them. A complete view block after the standard string tail keeps that tail.

#### Split surface-reference prefix

`moSplit_c` shares the common feature-block tail through its word-56 field. A u16 surface-reference count follows. The narrow prefix places the count at the tail's word-60 position. The wide prefix inserts four zero bytes before the count. The first reference can declare `moEndFace3IntSurfIdRep_c` or use a repeated surface-identity class token or an object reference. References use the object-pointer grammar in §2.2. See [split_surface_prefix](../layouts/sldprt.md#split_surface_prefix) and [split_surface_wide_prefix](../layouts/sldprt.md#split_surface_wide_prefix).

The short first surface identity of `moEndFace3IntSurfIdRep_c` writes one u16 word, a repeated `moFR_c` class token, a short producer reference, a u32 feature identifier, a u32 stamp, and three u32 identity words, in that order. All scalar fields are little-endian. The producer reference is null or an object back-reference. See [split_first_surface_identity_short](../layouts/sldprt.md#split_first_surface_identity_short).

An extended factory or producer reference uses the u32 tag after its `0x7fff` marker (§2.2). A declaration of `moFR_c` replaces its repeated class token with the class header of §2.2. `moSimpleSurfIdRep_c` has the same leading word and `moFR_c` fields, followed by one u32 identity word. See [split_first_simple_surface_identity_short](../layouts/sldprt.md#split_first_simple_surface_identity_short).

#### Native net-blend inputs

A `moNetBlend_c` object uses the named feature-object header and block.
The reader accepts a block tail of 60, 64 or 68 bytes (open item DR-1245) and takes the length after which the reference prefix follows.
The compact reference prefix is 18 bytes. A zero u16 precedes two reference cells.
Each cell starts with the four-byte marker `01 00 00 00`.
A little-endian u16 `1` and a positive little-endian u16 archive back-reference follow.
The back-reference is below `0x8000` and addresses the archive object map.
Each reference cell is eight bytes. Six native control cells follow the reference prefix:
a u16, four u32 cells, and a u16, all little-endian.
Contact, direction, compound-profile and loft-synchronization objects follow.

#### Extrusion feature objects

A blind extrusion's feature block holds one input, a back-reference to the `moProfileFeature_c` of the sketch it extrudes; its feature body head (*h* `1`) holds one input, a back-reference to the part's `moAtom_c` in `Config-N`, and its identifier list holds the identifier of the body it makes or changes. After its feature body head (*x* `1`), an extrusion feature writes a little-endian u16 and then one or more per-body units. A unit is a `moPerBodyChooserData_c` object (a little-endian u16 count, that many object pointers to face references, and the bytes `00 00 01 00`) followed by a `moBBoxCenterData_c` object. The u32 at +8 of each such face reference's header is its hop count. A blind extrusion's chooser holds two face references, whose hops name the extrusion or are null pointers: a `moEndFaceSurfIdRep_c` hop names one of its ends (`0` or `1`) and a region, and a `moFromSktEntSurfIdRep_c` hop names a curve identifier of the sketch it extrudes (EV-17); a `moPerBodyChooserDataWithFileName_c` has the same layout, and its box writes, after its flag word, u16 `0`, a GUID `CString` and u32 `0`. A `moBBoxCenterData_c` object writes little-endian u32 `1`, four little-endian f64, two little-endian u32 `0`, a little-endian u32 flag, a further u32 `0` when that flag is `1`, little-endian u16 `0`, a little-endian u16 identifier, a little-endian u16 continuation flag, a little-endian u32, the identifier again when the continuation flag is `1`, and eight or twenty bytes of little-endian u32 values `0`, `1` or `0x10001`; another unit follows when the last of those values is `0x10001`. A component-body continuation closes the box with little-endian u32 `1`, followed by a little-endian u16 body count and that many `moCompSolidBody_c` objects. A little-endian u32 identifier count, that many u32 identifiers and four u32 words follow the bodies, before the feature's `moPMarkRecord_c`. The body count takes `1` or `2` (`swVersion` 16000). The selection role of this continuation and the four words is open item EV-106. In an *id-list* box (`swVersion` 14000 to 17000) a little-endian u16 count *n*, *n* little-endian u32 identifiers `100000`+*k* and u32 `0` stand in place of the flag word, its u32 and the u16 `0`; the fields from the identifier on follow, and the closing bytes are ten bytes of `0` and `1` when no unit follows. A `moPMarkRecord_c` object and a `moEndSpec_c` object follow the units. Then come the display objects of the feature's dimensions, 76 bytes (`00 00 01 00 00 01 00 00`, 56 zero bytes, little-endian u32 `1` — `0` before a thread — and eight zero bytes), a `moFromEndSpec_c` object, an object pointer (null, a `moThinSpec_c` object in a thin extrusion, or a feature written in place) and a second object pointer: null, or the next feature written in place (`moICE_c`, `moSweepThread_c` or `moScale_c`); both are absent when the extrusion is the stream's last object. A `moThinSpec_c` object writes two dimension display objects, a little-endian u32, the wall thickness as a little-endian f64, a little-endian f64, eight bytes, a third dimension display object and twelve zero bytes.

A `moEndSpec_c` object writes sixteen bytes and a little-endian u32 end type at +16, then a little-endian u32: 24 bytes for types `0`, `5`, `6` and `9`. Types `1` and `2` write two more bytes and, for a second direction, a 76-byte block of the extrusion's kind (recognised when another such block follows it). Type `4` (up to a surface) continues with little-endian u32 `0`, a byte `1`, a little-endian u16 count, and that many face references, each followed by the in-context support sequence of a sketch's face group (`00 00`, u16 `1`, a context component, twelve zero bytes, i32 `-1`, four f64, a count and compressed bodies — or, outside an assembly context, the face form of the handle block, four f64 and the count), then five bytes (three in files of `swVersion` 15000). In some parts of `swVersion` 10000 the face form holds two i32 `-12345` in place of three, and eight zero bytes in place of twelve before the four f64 (open item EV-55). Type `3` (up to a vertex) continues with u32 `0`, four zero bytes and a `moEndPointRef_w`; in an in-context part that reference writes zero bytes, u16 `1`, a context component, twelve zero bytes, an optional i32 `-1`, the point (three f64), the fraction along the edge as an f64 and u16 `0`. An extruded cut can write, in place of its `moPMarkRecord_c`, 64 zero bytes before its `moEndSpec_c`; its bounding-box record then ends with 20 bytes of u32 values `0` and `1`. The extrusion's 76-byte block is 78 bytes in some parts, with two more zero bytes after its first four. In a file of `swVersion` 9000 it is 72 bytes: u32 `0x10000`, `00 01 00 00`, 56 zero bytes, a u32 `0` or `1` and four zero bytes. This block starts at the end of the `moEndSpec_c` body or four bytes behind it. Its two bytes at +40, zero in the plain block, are a pointer slot: a drafted extrusion of `swVersion` 11000 and of 14000 to 19000 writes there the draft angle's display dimension (a `moDisplayAngularDim_c`), with u32 `1` at +16, and the block's last 34 bytes (22 zero bytes, u32 `1`, eight zero bytes) follow the dimension. A display-dimension object can stand before the drafted tail. It uses the dimension-object layout. The draft direction remains open item EV-43. The extrusion's 76-byte block then writes a non-zero byte at +1 and the offset from the surface as a little-endian f64 at +8. A `moFromEndSpec_c` object writes a little-endian u32 `0` and a 16-byte stamp (all zero bytes in some parts; open item DR-1165), a little-endian u32 flag in files of `swVersion` 16000 and above, a little-endian f64 offset and a little-endian i32: 32 or 36 bytes. A start other than the sketch plane replaces those twenty bytes: type `5` (offset) writes u32 `5`, the offset's display dimension, a u32 and twelve zero bytes; type `1` (from a face) writes u32 `1`, a `moSingleFaceRef_w`, its handle block, four f64, u32 `0`, two u32 and twenty zero bytes (sixteen in some); the fields above follow. A face of another part of an assembly (`swVersion` 17000) writes, after the `moSingleFaceRef_w`, the in-context support sequence of a sketch's face group (`00 00`, u16 `1`, a context component, twelve zero bytes, i32 `-1`, four f64, a count and compressed bodies), u16 `0`, two u32 and sixteen zero bytes.

At `swVersion` 9000, the drafted extrusion tail has 30 bytes: 22 zero bytes, a little-endian u32 flag `1`, and four zero bytes. A `moFromEndSpec_c` object follows this tail. Its layout is [extrusion_drafted_short_tail](../layouts/sldprt.md#extrusion_drafted_short_tail). At `swVersion` 10000, the compact drafted tail has 32 bytes: 20 zero bytes, a little-endian u32 flag `1`, and eight zero bytes. A `moFromEndSpec_c` object follows the compact tail. Its layout is [extrusion_drafted_compact_tail](../layouts/sldprt.md#extrusion_drafted_compact_tail).

The `moFromEndSpec_c` object follows the extrusion's block, which is 76 bytes or 72 bytes. The 72-byte block has no u32 word: 64 zero bytes follow its eight header bytes. In some files of `swVersion` 14000 the block is 74 bytes: the 76-byte block without its first two zero bytes, so it opens `01 00 00 01` (`cut_blind_default.SLDPRT`, `cut_two_dir_unequal.SLDPRT`, `extrude_two_dir_unequal.SLDPRT`). The class of the object is a class token or the direct declaration `ff ff 01 00 0f 00 moFromEndSpec_c`, and its body follows at once. The first little-endian u32 of the body is the start type. Type `0` starts on the sketch plane, and its body begins with the u32 `0` and the 16-byte stamp. Type `5` starts on a plane parallel to the sketch plane: the u32 `5` is followed by the object pointer of the offset's display-distance dimension. The first named value-only scalar after the type word is the value of that dimension, a distance in metres. The start plane lies at that distance from the sketch plane, on one side of it.

An extrusion that ends at a face writes its 76-byte block in two parts: the first five bytes, `00 00 01 01 00` (byte 3 set), then a `moSingleFaceRef_w`, its handle block, four f64 (after u16 `0` in files of `swVersion` 15000), u32 `0` and two little-endian u32 identifiers, then the block's remaining 71 bytes (`01 00 00`, the f64 offset, 48 zero bytes, u32 `1` and eight zero bytes in files of `swVersion` 14000, 15000 and 17000). A reference's handle block can end with twelve zero bytes and no i32 `-1` in files of `swVersion` 14000 and 15000. An extrusion that ends at a vertex writes `00 00 01 00 00`, five zero bytes, a little-endian u16, fourteen zero bytes, three i32 `-12345`, u32 `0`, a little-endian u32 identifier, twelve zero bytes and the vertex as three f64, then the 74-byte form of the block (`extrude_up_to_vertex_high.SLDPRT`, `extrude_up_to_vertex_low.SLDPRT`).

A `moPMarkRecord_c` object writes a little-endian u32 and a little-endian u32 form flag. In the flag-`0` form a further little-endian u32 can precede the object (a record with X `5`); after the object and its u16, further pairs of a GUID `CString` and a face object can follow, and a last GUID `CString`. The object pointer and u16 after the 32 zero bytes and the u32 are, when the next word is not a class token, a little-endian u32 count *n*, *n* eight-byte entries (a little-endian u32 Unix time stamp and a u32; or, when that u32 is `-1`, 24-byte entries: the time stamp, i32 `-1`, u32 `1`, `2`, `0`, `1`) and, when *n* is non-zero, little-endian u32 `0`; a count of zero writes the same four zero bytes as a null pointer and u16 `0`. With flag `1` it writes a little-endian u32 count *n*, *n* six-byte entries, eight zero bytes, little-endian u32 `20`, u32 `0`, u32 `20` and sixteen zero bytes. With flag `0` it writes 32 bytes — twelve bytes (zero, or a u32 time stamp first, `swVersion` 15000), then two lists each of a little-endian u32 count, that many pairs of u32 (body identifiers: a body mirror's) and u32 `0`, then u32 `0`; zero when both lists are empty — a little-endian u32, an object pointer, a little-endian u16 and a little-endian u32 *g*: fourteen zero bytes follow when *g* is `0`; when *g* is `1`, a little-endian u32, a Unicode `CString` holding a GUID, fourteen zero bytes and, when a string follows, an empty `CString`, little-endian u32 `1` and a `CString` naming the body (a base body's import name).

A `Chamfer_c` chamfer writes a feature, 58 bytes and a `moPMarkRecord_c` (id-range form), `suObList` objects and the display objects of its dimensions. In files of `swVersion` 15000 and 16000, three zero bytes, `0a 01`, the chamfered edge (`moCompEdge_c`), 66 zero bytes, u32 `1`, a 40-byte block of the fillet's form (u32 `6`, u16 `0`, five u32 values, fourteen zero bytes; `0x58b6` and `0x59cf` where the fillet writes `0x58b7` and `0x59d1`), u32 `1`, `00 01` and, in some, four zero bytes follow; files of `swVersion` 14000 and 16000 can write `00 00 01 0a 01` for the first five bytes, and files of 17000 and 19000 write the edge without them. A chamfer of `swVersion` 17000 can also open with a face or edge, u16 `0`, a `suObList` and its display objects before the five bytes and the edge. Other chamfer forms are open item EV-17.

A revolve (`moRevolution_c`, `moRevCut_c`) shares the extrusion's head up to its `moPMarkRecord_c`. Then comes the nine-byte turn block: two zero bytes, the reverse byte at +2, two zero bytes at +3, and a little-endian u32 at +5 (`0`, or `1` in files whose `moRevEndSpec_c` also holds a u32 `6` at +8 of its 24 zero bytes). The reverse byte is `0` or `1`, and `1` turns the revolution the other way about its axis (open item EV-25). After the turn block come a `suObList` (empty), a little-endian u32 (`3` or `5`), a little-endian u32, the axis reference (a `moLineRef_w`), u32 `0` in files of `swVersion` 16000 and above, seven f64 (a point on the axis, its direction and a value) and a zero byte, then a `moRevEndSpec_c` (a little-endian u32 end type, 24 zero bytes, two f64 (`0.01`) and eight zero bytes), the display objects of its dimensions, and six zero bytes (seven from `swVersion` 18000, and in some `swVersion` 17000 revolves; when an object follows at once the run is seven and not six). It writes no 76-byte block, `moFromEndSpec_c` or trailing pointers. The axis's handle tail writes u16 `1` where a sketch entity handle writes u16 `0`. When the axis reference holds a `moCompRefAxis_c`, the u32 `0`, the seven f64 and the zero byte follow that object's handle block and its zero bytes, and the `moRevEndSpec_c` follows the zero byte at once.

A `moHelix_c` helix or spiral (`swVersion` 12000) writes a feature, u16 `0`, a little-endian u16 count and that many identity hops (`moWireEdgeIdRep_c`, a hop with four bytes of its own), a 142-byte block (u32 `1` at +30 and +50 and u32 `5` at +132), a compressed body, u32 `6`, an 18-byte block (eighteen zero bytes, or fourteen zero bytes and u32 `1`), a u32 word (`1`, or `0`), five f64 (the total rise, the pitch, the number of revolutions, the taper angle and a length (open item DI-113); the total rise equals the `D3` value and the taper angle is zero for a cylindrical helix and equals the `D6` value for a conical helix), zero bytes (41), optionally a table of range records, the display objects of its dimensions and a zero byte. The table is a byte `1`, u32 `2` and records. A record is u32 `8`, u32 `16`, u32 `1`, a u32 count of `1` or `2` and that many f64; zero bytes (6) follow the last record. A favourite handle among those display objects can end with its flag word (`0` or `2`) when the next display object follows at once. In files of `swVersion` 17000 the block before the compressed body is 148 bytes, and the eighteen bytes after u32 `6` hold an f64 (π/2) at +6. A favourite handle whose flag has neither bit 7 nor bit 16 set can also end with six zero bytes, a `CString` and 28 bytes (u32 `0`, `0`, `1`, `1`, i32 `-1`, eight zero bytes) before the next feature (sheet-metal features).

A sweep cut (`moSweepCut_c`) shares the extrusion's head up to its `moPMarkRecord_c`, then writes u16 `1`, its cross-section (a `moGeneralCurveRef_w`, which holds a `moCompProfile_c`), u16 `1`, a `moWireContact_c` (three f64, u32 `0`, u32 `1`, i32 `-1`, u16 `2` and three f64), the path (a second `moGeneralCurveRef_w`, which holds a `moCompReferenceCurve_c`; read as a bare u16 and pointer, its object index is lost and every later class tag in the stream is misread), 105 bytes of options, a pointer to the guide curve (a back-reference to the helix) and 17 bytes. A `moCompProfile_c` or `moCompReferenceCurve_c` writes a component, a little-endian u32 feature number, a little-endian u32 time stamp, a handle block (two or three i32 `-12345`, u32 `0`, the version), zero bytes, f64 `1`, a flag byte, a compressed body when the flag is `1` (a body of the referenced feature), eight `ff` bytes and six zero bytes.

A loft (`moBlend_c`) shares the extrusion's head up to its `moPMarkRecord_c`, then writes a little-endian u32 and a little-endian u16 that both hold the number of cross-sections, that many cross-sections (each a `moGeneralCurveRef_w`, which holds a `moCompProfile_c`), u32 `0` and the 201-byte loft options block. The loft options block writes u32 `1` at +4, u32 `0` at +12, two f64 at +16, eight zero bytes at +32, three f64 at +40, 24 zero bytes at +72, f64 `1` at +99, sixteen zero bytes at +107, f64 `1` at +123 and f64 `1` at +131, the sixteen bytes `01 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00` at +160 and the nine bytes `01 01 01 01 01 00 00 00 00` at +192. The u32 words at +0 and +8, the two u32 words at +64, the three bytes at +96, the 21 bytes at +139 and the sixteen bytes at +176 are not fixed (open item DR-1191). An object or the end of the stream follows the block.

Sheet metal (`swVersion` 15000 to 17000). A `moTemplateSheetMetal_c` feature writes the feature, a 122-byte block (u32 `3` at +20, bytes `1` at +34 and +54), the bend radius's display object, 15 bytes, the bend table's path as a Unicode `CString`, u32 `1`, a byte `1`, two display objects (the K-factor, whose placement gap is 262 bytes rather than a scalar's 234, and the thickness), u32 `0` or `1`, u32 `0`, four `CString` values, and two groups of bytes (46 and 4), each followed by a display object. A `moSMBaseFlange_c` base flange shares the extrusion's head up to its `moPMarkRecord_c`, then writes its display objects, 19 bytes, a `moCompSheetmetalFeat_c` (the layout of `moCompFeature_c`) and 75 bytes (74 at 16000, 71 at 15000: two flag bytes, u32 `1` twice and two f64 gaps among zero bytes). The tail is 77 or 79 bytes in some files: two u16 values, u32 `1` three times and an f64 among zero bytes (open item EV-23). `moEdgeFlange_c`, `moTemplateFlatPattern_c` and the other sheet-metal features are open.

The sheet-metal allowance form is five bytes after the bend-table Unicode
`CString` and before the next display object. The complete form
`01 00 00 00 01` selects the dimensionless `D2` K-factor. Other forms retain
the native allowance with `design.sheet-allowance-unread`. A typed rule refers
to its template's `Thickness`, `D1` and `D2` parameters. Repeated template
readings must agree on the complete allowance form.

A base flange consumes the `moProfileFeature_c` object that is the nearest
object before it in the object stream. Objects are ordered by the offset of the
first name marker that holds their object identifier. Only a
`moTemplateSheetMetal_c` object or a `moSMEnvTableFeat_c` object can stand
between the profile and the flange. A base flange with a
`moTemplateSheetMetal_c` object before it, after its profile, starts the sheet
and uses the thickness of that template. A base flange with no such object
follows a flange that started the sheet.

The closing block of a base flange tail is 55 bytes: four little-endian u32
words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes. The
first two words are flags with the value `0` or `1`. The other two words are
`1`. The closing block is the last block of the object. The second flag selects
the side of a one-sided thickness against the oriented normal of the profile:
`1` places the thickness along the normal and `0` places it against the normal.
Where the second flag is `1`, the first flag is `0` or `1`, and one
construction of a flange writes either. Where the second flag is `0`, the
first flag is `0`. The role of the first flag is open, so a reader takes no
side from the pair `1`, `0` (open item EV-23).
The decoder types a flange of the pair `1`, `1` from its second flag alone and
charges the loss `design.sheet-wall-first-flag-unread` for it, because the
first flag, which a flange of two thicknesses may set, is unread; the pairs
`0`, `1` and `0`, `0` carry no such loss.


Sheet-metal dimensions (`swVersion` 19000). The Keywords history of a `moTemplateSheetMetal_c` feature (tag `Sheet-Metal`) holds `D1`, the bend radius (displayed `R<number>`), `D2`, the K-factor, and `Thickness`; the feature's scalar records give `D1`, `D2`, `D3` and `D6`, and have no record for `Thickness`. `D1` and `D2` are the sheet-metal feature's own bend radius and K-factor; `Thickness` is its thickness, a length rather than a dimensionless ratio. The `PMISemanticDataDB` records `D1@Sheet-Metal` (`Radial`), `D2@Sheet-Metal` (empty subtype), `D3@Sheet-Metal` (`Linear`), `D6@Sheet-Metal` (empty subtype) and `Thickness@Sheet-Metal` (`Linear`) state them, the lengths as f64 metres and the ratios as themselves. The Keywords text of `Thickness` is a bare number in the document's length unit rounded to the document's length precision, so a part of 2 mm in a document of inches and two places shows `0.08`; the `Thickness@Sheet-Metal` record states `0.002`, and the parameter's length is 2 mm (§5, the rule for a record and a bare Keywords number). A `moSheetMetal_c` feature after the template (`Sheet-Metal3`) holds copies of `D1`, `D2`, `D3` and `D6` as scalar records and `PMISemanticDataDB` records, with no Keywords parameter. A base flange (`moSMBaseFlange_c`, tag `Base-Flange`) holds one scalar record `D1`, its bend radius. An edge flange (`moEdgeFlange_c`, tag `Edge-Flange`) writes its feature object and a `moOneBend_c` child (tag `EdgeBend`), then a `moMultiEdgeFlangeDataPerEdge_c`. The child's dimensions are `D1`, its bend radius (`Radial`), `D4`, its angle (`Angle`), `D5`, `D8` and `D9`. The edge flange's own dimensions follow the child: `D1`, its own radius (`Radial`), `D2`, its own K-factor (empty subtype), `D3` and `D6`, lengths (`Linear`), and `D7`, its flange length (`Linear`); its Keywords parameters are `D4` and `D7` only. The child's `D1` is the inner radius of the bend's cylindrical face. An edge flange's own `D1` and `D2` are stored whatever radius and K-factor the bend has (open item DI-93).

The object stream of an edge flange holds one bend block. It holds an f64 angle that is greater than zero and less than π and equals π minus `D4`, the f64 `0.5`, an f64 length in metres that equals the child's `D8` and `D9`, the same f64 again, and little-endian u32 words from +32. The word at +32 is `0` or `1`, and the word at +36 is `0`. The word at +40 states where the bend lies against the picked edge: `1` is material inside the plane of the edge, `2` is material outside it. The word at +64 states the datum of the flange length `D7`: `1` measures the length from the intersection of the outer faces of the sheet and the flange, and `0` from the intersection of their inner faces. No other value of these two words is read (open item DR-1172). The flange length `D7` is the distance along the flange from that datum, and `D4` is the angle through which the flange turns from the plane of the face that the edge bounds. The bend child's `D7`, `D4` and, where it holds one, `D1` state the length, the angle and the inner radius of the bend; a child that holds no `D1` uses the radius of the sheet-metal template. The stored extent of the flange along the edge is not read (open item DR-1171).

The edge record of an edge flange is the `moMultiEdgeFlangeDataPerEdge_c` object that follows its dimension objects. The first edge flange of a stream declares the class in place; the record holds a `moLinearEdgeGeom_c` object, declared in place after it, and one edge reference whose hops are generated-face identities. From +76 of the class declaration of `moLinearEdgeGeom_c` the record holds three points, each three little-endian f64 in metres: a point on one of the two faces beside the picked edge, a point on the other face, and a point on the edge. The three points lie in the plane perpendicular to the edge through the middle of the extent of the flange along the edge. The record of a flange whose stream does not declare the class in place is not read.

The thickness of a `moTemplateSheetMetal_c` is also the value of its thickness dimension object, a `ParallelPlaneDistanceDim_c` that the object stream declares after the template. A `moSMEnvTableFeat_c` object can stand between the template and that declaration. The object holds the thickness in metres in four f64 cells, at +0, +24, +170 and +194 from the first cell. The four cells state one value, and the cell values can differ in the last bits. The Keywords text of `Thickness` is that value rounded to the document's length precision, so the cells give the exact thickness. A template whose stream writes the dimension class as a token and does not declare it after the template has no such cells. The scalar named `D1` that the template holds is its bend radius in metres. The radius and the thickness equal the radius and the thickness of the concentric bend cylinders that the template's default bends produce. A bend whose own `D1` differs from the template's has other cylinders.

A cut-list folder (`moCutListFolder_c`, a child of `moSolidBodyFolder_c`) writes the feature, twelve zero bytes (ten in files of `swVersion` below 10000), a `suObList` of the bodies in the list, then items (a u32 count *n*, *n* u32 identifiers, three u32 words (i32 `-1` and two u32 `0`, or three identifiers) and u32 `1` among zero bytes, 38 bytes, and a component: `moCompSolidBody_c` or `moCompFeature_c`), and u32 `1`, i32 `-1`, u32 `2` or `3`, 23 zero bytes, u32 `1` or `0`, u32 `1`. An item whose lead is followed by u32 `1` and its zero bytes can write a property list in place of the 38 bytes: a u32 property count, then for each property three Unicode `CString` values (the name, the type name and the expression), eight bytes, a Unicode `CString` value and three u32 words. The item's component follows the last property. Its body folder then writes u32 `0` or `1`, six zero bytes and a `moCutListSortOptions_c` (a little-endian u32 and three u16, the last u16 absent when an object follows the second at once) in place of its twelve zero bytes.


A `moSurfaceAxisData_c` (a reference axis through a cylindrical face) writes fourteen f64 (points, the axis direction and the radius), a `moCylinderRef_w` with its handle block and the cylinder's geometry. In a feature body head with *g* `1`, bodies after the first can be preceded by a little-endian u32 count *n*, *n* little-endian u32 identifiers, a u32 (`-1`, or a value) and eight zero bytes (a cut's feature scope); a mark record's flag *g* can be `2`, writing two pairs of a u32 identifier and a GUID `CString`.

A body mirror (`moMirrorSolid_c`) writes the feature, its body head and `moPMarkRecord_c` (whose lists hold the mirrored body identifiers), 60 bytes (u16 `0`, u32 `1`, u32 `1`, f64 `1` at +34), a little-endian u16 count of bodies, each a `moCompSolidBody_c` followed by u32 *n*, *n* identifiers, i32 `-1` and two u32; u32 `0`; the mirror plane (a `moPlaneRef_w` whose `moCompRefPlane_c` has the mirror pattern's plane form); u32 `0`; a `moMatrixIndexHelper_c` (u16, a `suUIntArray` — a u32 count and that many u32 — u32, a u16 count and that many result bodies); u32 *n*, *n* identifiers, i32 `-1`, eight zero bytes, u32 `2`, six zero bytes, `01 01` and thirteen zero bytes. A mirror of two bodies writes fourteen more bytes in its helper (open).

A sheet-metal bend (`moOneBend_c`, the child of a `moEdgeFlange_c`) writes the feature, 122 bytes, the bend radius's display object, a `moCompFeature_c`, 33 bytes, a `moCompEdge_c` and its display objects. A block follows. It opens with u32 `0`, u32 `8` or `9` and u32 `0x01000000`, is 215 or 287 bytes long, and ends with a 67-byte trailer: f64 `1`, a zero byte, eight `ff` bytes, u32 `1`, u32 `1`, 26 zero bytes, a u32 word of `0` or `1` and twelve `ff` bytes. In a file of a later version, the trailer is followed by the flange's own feature-object block (twelve zero bytes, 35 bytes and the block tail of §2.3 with an empty +55 string). The first display object begins 142 bytes after the end of that block, or 130 bytes after it in the bend of a hem. Display objects follow, each with its dimension and its parameter object (the dimension's name is the parameter's `CString`). A display object's class is followed by sixteen zero bytes, two `ff` bytes, u16 `0`, u8 `3` and four `ff` bytes. Between the fields of a display object's favourite handle and the class of the next display object lie 0 to 161 bytes of the handle's view data. A favourite handle whose flag word has bit 16 set writes the 85 bytes of its view fields after the flag word, unless a display object begins 30 bytes after the flag word; then the handle ends there. The flange's edge data follows a display object of the flange: 18 zero bytes, a u16 count of edges and that many `moMultiEdgeFlangeDataPerEdge_c` objects, the first with a class declaration. An edge object holds a u16 back-reference, a `moCompEdge_c` object, 66 zero bytes and a `moLinearEdgeGeom_c` object. The `moLinearEdgeGeom_c` object holds u32 `0` and fifteen f64 values. The pointer to it is null (u16 `0`) in some edge objects. In files of `swVersion` 18000 and later, an edge object ends in u32 `0`. A display object can follow the last edge object at once. Otherwise 194 bytes follow the last edge object, and the next named object follows them. In the bend of a hem, the flange's display objects are followed by the hem's edge data: four empty `CString` values, 24 bytes, a `moCompFeature_c` object, `moCompEdge_c` objects and class declarations of hem edge chains (open item DR-1186). The last display objects of the flange follow within 1024 bytes of the end of the display object before the edge data, and the next named object follows them. In other files the next named object follows the block within 400 bytes. A named object opens with its class (a class tag or a class declaration) and the `moNodeName_c` tag, then the name as a `CString`, eight bytes and the u32 object identifier. The identifier of a dimension's parameter object is `0xffffffff`.

A flange whose bend radius takes its value from a bend table writes the table in two parts among its display objects. The first part follows the first display object of the flange: u16 `0`, u8 `1`, three axes, a `CString` (the path of the bend table file), u32 `3` and u8 `1`. An axis is a 16-byte head, u32 `8`, u32 `16`, u32 `1` and a u32 count, and that many f64 values. A display object begins after the u8 `1`. The second part follows the display objects that follow the first part: u32 `1`, u32 `0`, one f64 value for each combination of one value of each axis (the product of the three axis counts), four empty `CString` values, 24 zero bytes, a `moCompSheetmetalFeat_c` or `moCompFeature_c` object and an 18-byte tail: eight zero bytes, u16 `1`, a u16 back-reference, u32 `1` and a u16 back-reference. A display object begins after the tail.

A sheet-metal corner relief (`moCornerRelief_c`) writes the feature, whose block has no children, and then 126 bytes: 14 zero bytes, a u32 word, 16 zero bytes, u32 `1`, 16 zero bytes, u32 `1`, a u16 class tag and the 16 bytes of the object it opens (two u32 identifiers, u32 `1` and a u32 identifier), and 50 zero bytes (open item DR-1179). The radius's display objects follow at once, each with its dimension and its parameter object. The relief's own objects follow the display objects: 19 bytes (three zero bytes, u32 `1`, u32 `1` and eight zero bytes), a `moCompFeature_c` object and objects that class declarations open (open item DR-1185). The next named object lies within 6144 bytes of the end of the display objects. A sheet-metal hem (`moHem_c`) writes the feature, whose block has a child count of `2` and whose first child is a `moProfileFeature_c`. The block has no head zero bytes, fixed bytes or tail after its children. The first child ends with its in-place plane, a `moRefPlane_c` object. The second child, an object that a class tag opens, follows the plane at once, and the hem's own fields follow it: 359 bytes in all, with fields that are open (open item DR-1180). The next named object follows at once.

A sheet-metal break corner (`moBreakCornerFeat_c`) writes the feature, whose block has no children, and then the 126 bytes of a corner relief's tail. The size's display objects follow at once, each with its dimension and its parameter object. The break corner's own objects follow the display objects: named parameter objects with the identifier `-1`, `moCompEdge_c` objects, `moEdgeRef_c` objects and objects that class declarations open, with fields that are open (open item DR-1190). The next named object lies within 12288 bytes of the end of the display objects.

A sheet-metal flat pattern (`moTemplateFlatPattern_c`, and `moFlatPattern_c` after a `moSheetMetal_c`, in files of `swVersion` 16000) writes the feature, whose block holds its bend-lines sketch features (and, for `moFlatPattern_c`, a `moFoldUpDownSketchFolder_c` followed by a `moFoldUpDownSketchXformData_c` of sixteen zero bytes and a `moFoldUpDownFeatXformData_c` of eight zero bytes before the block's twelve zero bytes), then 122 bytes (as a sheet-metal feature's), a null pointer and a `moCompFeature_c`. A `moTemplateFlatPattern_c` then writes 269 bytes ending in u32 `4` four times, i32 `-1`, u32 `0`, a u32 count of `1` or more (open item DR-1173) and an identifier, and a `moPerBodySheetMetalDataNew_c` (u16 `0` and two u32, the first of which repeats the identifier). A `moFlatPattern_c` writes 17 bytes, a `moCompSheetmetalFeat_c`, sixteen zero bytes, its two fixed faces (`moCompFace_c`, u16 `0` between), 66 bytes (two f64 `0.005` among them), a `moCompFeature_c` and a closing block: f64 values (104 or 128 bytes; open items EV-23 and DR-1174), u32 `4` four times, a u32 identifier that is not zero, u32 `0`, a u32 flag of `0` or `1`, a u32 that is the identifier of the previous body when the flag is `1` and `ffffffff` when it is `0`, i32 `-1` and u32 `0` (40 bytes from the first u32 `4`). The block ends the stream when no further sheet-metal body follows. A part with more than one sheet-metal body writes, after the block, the identifier of the next body as a u32, a `moPerBodySheetMetalDataNew_c`, and the `moSheetMetal_c` and `moFlatPattern_c` of that body. A `moPerBodySheetMetalDataNew_c` writes a u16 count, that many u32 identifiers of earlier bodies, the body's identifier and a u32 (the identifier also stands as a u32 before the object's tag). The first body writes count `0` and its identifier is the last u32 of the `moTemplateFlatPattern_c` block; each later body writes count `1` and the identifier of the body before it, and its identifier is greater than that identifier. A `moSheetMetal_c` has the layout of `moTemplateSheetMetal_c`, except that in files of `swVersion` 16000 and 19000 it can write one group after its four `CString` values in place of two: 52 bytes and a display object, which the next object follows at once. The bend-lines sketch's point records can end with twelve zero bytes and u32 `2`, its list headers' first u32 can be `0x20000`, and its tail can hold u32 `1` and an empty list before the marker. A feature block's twelve zero bytes after its children can be u32 `0`, u32 `1`, u32 `0` in other classes too, and a block's child count includes folders written in place inside earlier children (a mirrored part's; the block ends at its tail).

The block of a `moFlatPattern_c` of a part with sheet-metal bends holds one `moUiBend_c` child for each bend, after the bend-lines sketch features and before the `moFoldUpDownSketchFolder_c`, and the block's child count includes them. A `moUiBend_c` writes the feature, whose block has no children, and a 130-byte bend trailer: 34 zero bytes, u32 `1`, 16 zero bytes, u32 `1`, six zero bytes, a u32 word that is zero in most files (open item DR-1175), 54 zero bytes, the u32 identifier of an earlier feature, and u32 `0`. A `moBendSketchLineData_c` object follows the trailer, or four zero bytes when the bend has no line data; the next child of the block follows either. A `moBendSketchLineData_c` writes a u32 value, i32 `-1`, in files of `swVersion` 18000 and above u32 `1`, a u16 count, and that many `moBendSketchLineData_c` objects of the nested form. A nested object writes a u32 value, i32 `-1` and, in files of `swVersion` 18000 and above, u32 `1`, and no count.

A `moFlatPattern_c` derives a flat state. Its CADIR operation is `SheetMetal::FlatPattern` in a second root Timeline of the product definition. The folded Timeline holds the current body state. The template class `moTemplateFlatPattern_c` remains a separate native operation. An unresolved fixed-face selection has an absent `fixed` field and a `design.flat-pattern-fixed-unread` loss. A display folder that spans both timelines has a `design.flat-pattern-folder-split` loss; its grouping is absent.

The Keywords feature-type tokens `Attribute`, `Sketch Picture`, `Annotations`, `Weldment`, `Coincident`, and `Surface-Imported` accompany feature attributes and child content. Class-specific records carry the corresponding parameters (open items EV-95 through EV-100).

The `moConfigTableFolder_c` class identifies the Tables tree container. Its children carry the configuration tables. A configuration table is a feature of class `moConfigTableFeature_c` or `moNativeConfigurationTableFeature_c`, with no parameter. A table holds no body operation: the decoder gives the feature the tree-node role `Tables`, so that it is no timeline member.

A group of mate references is three history nodes that hold no class, parameter, property, or text. The node of type `MateReferences` opens the group. The next node in order is a folder of type `Folder` whose name is the opening node's name and `___EndTag___`. The entry is the node written just before the opening node. Its type token is the name of a configuration or the node's own name, and its name is either that token or the configuration name, a hyphen, and a decimal instance number in angle brackets. A file that declares `moMateReferenceGroupFolder_c` binds that class to the opening node. None of the three nodes states a body operation. The decoder gives each the tree-node role `MateReferences`: the node is no timeline member and carries no design feature. What the entry holds is open item EV-250.

A corner relief (`moCornerRelief_c`) holds `moOneCornerRelief_c` objects. A `moOneCornerRelief_c` object writes twelve zero bytes, a little-endian u16 `2` and a `moOneBendEnd_c` object. A `moCircularCornerReliefParameters_c` object writes 64 bytes: eight zero bytes, an f64 at +8, little-endian u32 values at +16 and +20, eight zero bytes at +24, little-endian u32 values at +32, +36, +40 and +44, and f64 values at +48 and +56. A rectangular or tear relief has a `moRectangularCornerReliefParameters_c` or `moTearCornerReliefParameters_c` parameter record instead, one per relief type. A hem (`moHem_c`) writes the feature, then its profile sketch feature and its `HemBend` child feature. The `HemBend` child is written as an object of a class declared earlier in the stream, and the bytes after its name have the layout of a `moOneBend_c` object. A `moHemEdgeChainData_c` object writes a `moHemEdgeChain_c` object in place, which writes a little-endian u16 count and that many `moHemEdgeChainElement_c` objects. The meaning of the corner relief and hem control fields is open (open item EV-247).

A configuration table (`moNativeConfigurationTableFeature_c`, a child of `moConfigTableFolder_c`) writes the feature, an empty `CString`, twelve zero bytes and i32 `-1`. A `moDetailFolder_c` whose features date from version 4400 (some parts) writes, after its u32 `0`, zero bytes (28), a frame (a flag byte `1`, twelve f64, f64 `1`) and zero bytes to the next object (43); the `moDetailCabinet_c` that holds it writes u16 `1` and a u16 identifier in place of its u16 `0`. A `moDetailFolder_c` that holds an object directly writes, after its 64-byte block tail, a little-endian u16 `1` and then that object, with neither the block tail's u32 nor the folder's u32 `0` before it. A part with no configuration 0 keeps its features in the `Contents/Config-N` streams of its lowest-numbered configuration (`Config-121`, `Config-8199`, ...). In some exported parts an empty `moHistoryFolder_c` and a `moSelectionSetFolder_c` write neither the block tail's u32 nor the folder's u32 `0` before their own bytes, and a `moDetailCabinet_c` ends with two zero bytes. The layout of a mirrored part (`moMirrorStock_c`) and of an add-in's custom feature (`moMacroFeature_c`) is open (open item EV-23).

A reference point (`moRefPoint_c`) writes the feature, 112 bytes, the point (three f64), a little-endian u32 type (`4`: a face's centre), ten zero bytes and its data object; a `moFaceCenterRefPointData_c` writes the face reference, its handle block (whose face form can have twelve zero bytes after the identifier and no i32 `-1`), a box (four f64) and about fifteen bytes to the next object. A `moCompRefPoint_c` has the layout of `moCompRefAxis_c`, with the point's three f64 as its geometry. A `moFacePtRefPlnData_c` (a plane through a point on a face) has the layout of `moPerLinePtRefPlnData_c` with a kind of `6` and ends with eight zero bytes and u32 `1` after its references. A move-face feature (`moMoveFace_c`) writes the feature, its body head, units and `moPMarkRecord_c`, two f64 (distances), fourteen bytes of u16 flags, a u16 count and that many faces (`moCompFace_c`, u16 `0` between them), u32 `0`, a `suObList`, its display objects and 260 bytes (a frame among them) to the next object or the stream's end. A `moLineAxisData_c` (an axis along a line) writes fourteen f64, the line's reference and an axis tail.

A sketch picture (`moSketchBitmap_c`) writes the feature and a `moSketchBitmapData_c`: six f64 (an origin, two pixel scales, an angle), the width and height in pixels (little-endian u32), u32 `0`, the picture's name (`CString`) and u32 `1`; references and a further record follow (open item EV-23). A `moBaseBody_c` writes, after its `moPMarkRecord_c`, a `CString`, a little-endian u32 and its name as a `CString`; the next object follows the name. The optional trailer is one group: its first `CString`, word and final `CString` belong to the same base-body object. The head's *m* list and the trailer word are separate fields. A thin feature's specification can end with eight zero bytes before the next object (`swVersion` 18000). A plane referenced from a face's plane data can take the mirror form (a box, a point and a normal, the frame and 21 zero bytes after the handle block's i32 `-1`) outside a mirror pattern. A version-12000 handle block's version can be `0` (some parts).

A combine-bodies feature (`moCombineBodies_c`) writes the feature, its body head, units and `moPMarkRecord_c`; its target body (`moCompSolidBody_c`); a little-endian u32 count and that many body identifiers; a u32 (the operation); eight zero bytes; a little-endian u16 count and that many tool bodies (`moSolidRef_w`); a u32 count and that many identifiers; a u32; a handle block (zero bytes, an identifier, u32 `0`, i32 `-1`, u32 `0`, three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`), eight zero bytes and u32 `1` (and a zero byte in some). A `moCompRefAxis_c` (a reference axis used by a sketch) writes its component, the feature number, a time stamp, bytes up to a handle block whose identifier precedes its three i32 `-12345` by twelve zero bytes (u32 `0`, the version, twelve zero bytes, i32 `-1` after them), and the axis geometry (105 bytes: a value, a point, a direction, two f64 `0.5`); the next object ends it (open item EV-23). A reference's handle block can be the in-context form (u16 `0`, u16 `1`, a context component, twelve zero bytes and i32 `-1`; a surface axis's cylinder). An axis tail whose reference already holds its handle block up to the i32 `-1` and four zero bytes continues with four zero bytes and its seven f64. A linear pattern can end with thirteen zero bytes. An entity's name in an old handle block (some parts) is preceded by two zero bytes.

A `moMoldSrfBodyFolder_c` (a mould's Cavity or Core surface bodies, a child of `moSurfaceBodyFolder_c`) writes the folder, twelve zero bytes and a little-endian u32 (`2`). In some exported parts the u32 that follows a feature block's tail, and a folder's u32 `0`, are absent when the next object follows at once; a `moFavoriteFolder_c` there writes its u32 `1` alone.

A reference surface (`moRefSurface_c`, a surface derived from faces; `swVersion` 17000) writes the feature, a little-endian u16 count and that many identity hops of its faces, a little-endian u16 count and that many hops of its edges (`moSimpleEdgeIdRep_c` among them), 62 bytes, its `moPMarkRecord_c`, and 44 bytes: fourteen zero bytes, little-endian u32 `4`, ten zero bytes, u32 `1`, u32 `1` and eight zero bytes.

A hole's start face can be the support face of its placement sketch. The placement sketch of a hole placed on a face writes its plane as a `moFaceRefPlnData_c` object with the supporting face as a counted component-path vector, and owns that vector as its surface selection. The decoder uses a single surface selection owned by that sketch when the hole has no explicit `Face` property. This reading carries `design.hole-start-assumed`. The selection retains its persistent face name or its native component path; an unresolved native path carries `design.operand-native`. Multiple placement-sketch selections leave the start face unread. The profile sketch supplies the bore shape. The selection role for multiple supports is open item EV-240.

A hole-wizard feature (`moHoleWzd_c` in files of `swVersion` 16000) writes the feature, whose block holds two profile features (the placement and profile sketches), and an extrusion-style body head whose block after *x* `0` is u16 `1`, fourteen zero bytes and u32 `1`. Then come a little-endian u16 count and that many bodies it cuts (`moCompSolidBody_c`), a little-endian u32 count and that many identifiers, four u32, its `moPMarkRecord_c`, and the hole's data: the data header, two parameter names (`Hole Dia.`, `Hole Depth`), u32 `200`, u32 `1`, u32 `0`, the standard, the fastener type and the size as Unicode `CString` values (`ANSI Metric`, `Hex Bolt - ANSI B18.2.3.5M`, `M5`), five f64 (`0`, `1`, `0`, `0`, `0`), a `CString`, two u32, the description (`CBORE for M5 Hex Head Bolt`), a `CString`, two u32, a `CString`, u32 `0`, a little-endian u32 count *n* and *n* entries of a u32 index and an f64, 52 zero bytes, a `CString`, twelve zero bytes, the catalogue tail prefix, two `CString` values, u32 `0`, an f64 (`0.01`), twelve zero bytes, a u32 (`0` or `1`) and ten zero bytes; a file of `swVersion` 14000 writes the u32 `1` before the twelve zero bytes. A `moWzdHoleSurfIdRep_c` identity hop has eight bytes of its own. A generated profile depth is a length operand; it does not identify the operation's end condition. The position-sketch frame locates positions and directions; a start-face selection requires a face reference. The catalogue designation consists of the standard, fastener type and size strings after the two parameter names and the three control words. These strings map to the hole operation's standard, kind and literal size. The parameter names and control words identify the catalogue group. Conflicting catalogue groups leave the designation unread.

The 18-byte Hole Wizard data header writes six native bytes, a little-endian f64 diameter slot, and little-endian u32 `1`. The diameter slot can hold zero. The native-cell field widths and types and the diameter source for a zero slot remain open (DI-111). The 20-byte Hole Wizard catalogue tail prefix writes little-endian u32 `1`, u32 `1`, u32 `0xffffffff`, and eight native bytes. A Hole Wizard record ends with a zero-byte suffix before the next declared or class-tagged object or the end of the stream.

A sketch entity's name after its backed-up geometry can be preceded, instead of by six zero bytes, by u16 `0` and a `moSkIntersectInfo_c` (an intersection's record; 20 bytes). A `moEllipseBackedUpData_c` writes its start and end points (`moPointBackedUpData_c`), an f64, u32 `1`, and its centre and four axis points. A line record whose second endpoint index is `0xffff` and whose u32 is `-2` writes a u32 `0` more before its f64 `-1`, and the f64 of an arc record that is a full circle can hold a value other than `-1`. A spline record's u32 `1` can be `0` (with f64 `-1000`, `-1000` and `0` after it), and its end-handle list can be a `modifSplineList_c`. The u32 pair after the end handles can be `01 00 01 00` (a u16 `1` and u32 `1`) as well as u32 `1` or `0`. A spline can carry its geometry as a compressed Parasolid body in place of its weights: after the poles, u32 `0`, u32 `0`, u32 `2`, the parameter range as two f64, u32 `0` and u32 `1`. A compressed body follows after a zero run (24 or 56 bytes) and u16 `1`; the record's u16, u32 and u32 identifier follow the body. A spline of this form with no body ends after the u32 `1`, followed by those three fields. The last ellipse of a run can end after its u16 when a 16-byte list header follows, whose 12-byte part can open with `0x10000`. A relation entry's sixteen zero bytes can hold u16 `1` in their last two. A favourite handle's tail can be 30 bytes (zero bytes, f64 `-1`, i32 `-1`, zero bytes) before the next display object of a sheet-metal bend. A `moCompSilhEdge_c` (a silhouette edge) has the layout of `moCompEdge_c` followed by the `moFaceRef_c` objects of the faces it bounds, and `moSilhEdgeRef_c` has that of `moEdgeRef_c`. A `moCompSilhVertex_c` (a silhouette vertex) has the layout of `moCompSilhEdge_c`, and `moSilhVertexRef_c` that of `moEdgeRef_c`; a sketch's reference to it writes a little-endian u32 (`9`, `12`), two f64, a u32 (`1`, `2`), ten zero bytes, an identifier, twelve zero bytes, three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, u16 `0`, the backed-up point and a name. A sketch's external reference to a silhouette edge can also have no frame (some parts): after its u32 and two f64, zero bytes, an identifier, three u32, three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, ten zero bytes and the name. A sketch's external reference to a silhouette edge (`swVersion` 16000 and 19000) then writes a little-endian u32 (`9`, `10` or `12`), two f64 (π or `0`, then a tolerance), zero bytes (62), little-endian u32 `1`, a frame (a flag byte, twelve or three f64 and f64 `1`), a zero byte, and the tail of a `moCompSketchEntHandle_c` without its first u32. A `suObArray` is an MFC `CObArray`, written as a `suObList` is. A `moSketchBlockDef_c` block definition has the layout of a profile feature, followed after its `sgSketch` by the block's frame and plane trailer as in a `moCompRefPlane_c` (from the flag byte on); when the trailer's two counts are zero, a 16-byte GUID and a u32 follow the counts, and then six or eight zero bytes stand before the next object; its sketch's records can include splines, whose record, after the poles, writes a u32 weight count (`0`), i32 `-1`, u32 `1`, u32 `1`, the pole count again, u32 `2`, two f64 (a parameter range), that many f64 (`1`), eight zero bytes, a u16 flag, an f64, a second f64 when the flag is `1`, and twelve zero bytes. A `moSketchBlockInst_c` (a block instance) is a feature whose block holds its `moSketchBlockDef_c` (which then ends with a 16-byte GUID, a u32 and eight zero bytes) and a `moDetailFolder_c`, and then, before the block's twelve zero bytes, the instance's placement data (288 bytes). After the block it writes u16 `0`, a 16-byte GUID, u16 `0`, u16 `1`, a `moAbsolutePoint_c` (three f64: the insertion point) and 160 bytes (the rotation angle, a scale `1`, u32 `1` and an identifier among them). A sketch's tail can hold, after its zero bytes, u32 `1`, an identifier and an `sgBlock` object holding the block's own geometry. The object writes u32 `0`, the instance identifier, the sketch-block instance record (marker prefix, f64 `1` at +48, eight zero bytes, nine f64 at +64 as the block's u, v and normal rows, the identity flags at +136, the origin at +144, the scale at +168, the mirror word at +176 and the centre, maximum and minimum box triples at +184, +208 and +232), one f64, u32 `0`, a count and that many 12-byte (block, entity, sketch entity) triples, u32 `1` and an `sgPointHandle` (whose small entity index is its object index) or `sgLineHandle`. Then comes an `sgEntHandleData_c` declaration: u32 `0`, a u32, 22-byte entries (a handle class token and 20 bytes of data) until a null token, a zero run, u32 `3` and either a compressed body or u32 `1`, seven bytes and u64 `100000`. An object written in place (a `moCompRefPlane_c`, a `moContextChainComponent_c` or a `moSketchBlockMgr_c`) follows, then a `moProfileFeature_c` named by the block's definition, which holds the block's `sgSketch`. After a sketch's block list, a little-endian u16 count *c* and *c* references follow the blocks; when *c* is non-zero, u32 `4`, u32 `16`, u32 `1`, a u32 count and that many identifiers follow. Then come u32 `0` and u32 `100000` + *G* with its *G* groups. One block of 720 triples does not follow the triple layout. A polygon or linear-pattern relation entry can have identifier `-1` (and, for a polygon, u32 `1` with the side count in the u16 pair; for a pattern, a null pointer in place of the count dimension); `ff ff` there is not a class declaration.

A profile feature can also reuse another profile's sketch: after its feature, u32 `0`, u16 `0`, a u32 (`3`), a back-reference to the source profile and a `moContourChooser_c` of the contours it takes, in place of the ten zero bytes and the `sgSketch`. A profile that refers to a sketch written in an earlier stream with two zero u32 after it also occurs at `swVersion` 19000. A revolve whose block head writes u32 `0`, u32 `1`, u32 `0` after its child (the fields that follow two bytes shorter than an extrusion's) writes zero bytes (64) in place of its `moPMarkRecord_c`. A `moPerLinePtRefPlnData_c` (a plane through a point normal to a line) has the face form of the plane data, then an end-point reference, u32 `0`, a point (three f64), u32 `0`, a line reference, u32 `0`, seven f64 and fifteen bytes; its references' handle tails write u16 `1` where others write u16 `0`. `sgSplineLengthDim` and `sgSplineTanMagnitudeDim` dimensions have the layout of `sgPntPntDist` (a point and a spline handle as operands), except a tangent-magnitude dimension whose operands are written as data (open item EV-17).

A `moVertexRef_c` reference of a plane by references (`moPerLinePtRefPlnData_c`, `moFacePtRefPlnData_c`) can be followed by a 58-byte handle block: u16 `0`, u32 `1`, u32 `0`, a u32 identifier, 12 zero bytes, three i32 `-12345` at +26, u32 `0`, the u32 version word at +42 and 12 zero bytes. An optional i32 `-1`, 16 zero bytes and an f64 follow the block, and the object of the next reference follows at once. A `moCompProfile_c` or `moCompReferenceCurve_c` whose flag byte is `1` and whose next byte is `1` has no compressed body: the eight `ff` bytes follow that next byte.

Files of `swVersion` 12000 differ in these places: a profile feature can refer to a sketch written in an earlier stream and then write u32 `1`, u32 `1` (or two zero u32), its `moSketchChain_c` objects and the sketch's tail from the marker on; a face reference has no version after its eight zero bytes but keeps the face's u32 `0`; the block of a `moCompSketchEntHandle_c` tail holds two i32 `-12345` and ends after 56 bytes with nothing after it, or with u16 `0` and the entity's name, or after 52 bytes (sixteen zero bytes after the version); a vertex projected into a sketch writes six zero bytes, a 58-byte block of that form (22 zero bytes after the version) and its name, with no backed-up point; an in-context group's support block is eight zero bytes, the identifier, twelve zero bytes, two i32 `-12345`, u32 `0`, the version and twelve zero bytes; a fillet writes ten zero bytes before its `suObList` objects, and a radius's edge is followed by a zero byte, the edge's u32 identifier and 64 zero bytes in place of 66 zero bytes; a display object writes 109 bytes in place of 261 before its `CString`; and a dimension handle's prefix is 99 bytes.

A feature pattern (`moLPattern_c`, `moCirPattern_c`, `moMirrorPattern_c`) writes the feature, its body head with *g* `1` and the extrusion's fields after it, and its `moPMarkRecord_c`. Then come a `suObList` of the seed features, an empty `suObList`, u32 `1`, u16 `0`, u16 `1` (`2` in some), three zero bytes, a `suObList`, a fixed block of 192 bytes (228 in a circular pattern; two groups of eight `ff` bytes, zero bytes and four `ff` bytes among them), a `suObList`, and eleven zero bytes (thirteen in a mirror pattern). A linear pattern then writes four display objects (`moDisplayDim_c` for each direction's count and `moDisplayDistanceDim_c` for its spacing), a u32, u16 `0`, the first direction's reference (a `moLineRef_w`) and its axis tail, the second direction's reference and tail or a null pointer, thirteen zero bytes, u32 `1`, u32 `1`, twelve zero bytes, two more display objects and nine zero bytes. An axis tail is the handle block of the edge form up to the version, twelve zero bytes, i32 `-1` and eight zero bytes (twenty zero bytes in files of `swVersion` 15000), seven f64 and a zero byte. A mirror pattern then writes its plane, a `moCompRefPlane_c` whose handle block ends at its i32 `-1` and is followed by a box (four f64), a point and a normal (six f64), a flag byte, three or twelve f64, f64 `1` and 21 zero bytes . A circular pattern then writes u16 `0`, its axis (a `moLineRef_w`) and its axis tail, whose seven f64 are a value, a point on the axis in metres and the unit axis direction, then a byte (`0` or `1`, open item EV-39), its display objects, the bytes `01 00 00 00 00 01 00 00 00` and seven zero bytes; in files of `swVersion` 17000 eight zero bytes and five f64 follow when no object does, or, as the last object of a stream, six f64 and four zero bytes.

The fixed block of a feature pattern, between its third and its fourth `suObList`, has a later form in files of `swVersion` 19000. A mirror pattern's block is then 197 bytes, and a linear or circular pattern's is 233 bytes; the fourth `suObList` follows the block at once, which tells the two forms apart. In the later form the zero bytes after the fourth `suObList` are followed by a byte `01` (a mirror pattern writes two more zero bytes after it, before its plane), a linear pattern writes its u32 `1` words and the zero bytes around them (33 bytes) as zero, and a circular pattern can write one zero byte before its display objects. In that form the `moCompRefAxis_c` of a line reference ends at the version word of its handle block, so that eight zero bytes, the seven f64 of the axis tail and a zero byte follow it at once, with no object between them and the tail.

The seed list of `moLPattern_c`, `moCirPattern_c` and `moMirrorPattern_c` contains pointers to source features in selection order. Each pointer resolves through the configuration archive object map to a named feature head. The named head identifies the history feature and its source identifier. The list belongs to the enclosing pattern and its configuration. Its count specifies the complete seed roster.

A `moInkMarkupView_c` (in a `moInkMarkupFolder_c`) is a feature whose block holds its markup sketches; its block ends inside its name string, whose characters follow, then a flag byte, three or twelve f64 (the view's transform; twelve when the flag is `1`) and 101 bytes (f64 `1`, view fields, i32 `-1`, f64 `-1`, u32 `2002` among them, and a u32 identifier), and a `moDetailFolder_c`. A `moDetailFolder_c` is a folder whose block is followed by 104 bytes (zero but for an f64 `1`), a little-endian u32, the author as a Unicode `CString` and a u32 time stamp. A markup sketch's plane is a reference plane written in place with `moAbsoluteRefPlnData_c`, then u32 `0`, the frame (flag byte, three or twelve f64, f64 `1`) and a short trailer: the identifier's fields, u32, u32 `0`, u32 `1`; the sketch of a sheet-metal edge flange writes twelve zero bytes in place of the last three u32.

Files of `swVersion` 11000 differ further: a unit component has eight bytes after its sixteen `ff` bytes, plane data six bytes after its u32 `1`, a dimension handle's prefix is 91 bytes, a favourite handle with bit 7 writes twelve zero bytes after its last `CString`, a plane trailer can end after its u32 and two zero counts, and a `moCompSketchEntHandle_c` tail holds two i32 `-12345`, the version, eighteen zero bytes and the entity's name. The sketch settings of these files are open item EV-16.

A compact mirror-plane tail of `moCompRefPlane_c` at `swVersion` 9000 starts after the component, feature identifier and timestamp. Its 260-byte body has u16 `0`, u32 `2`, u16 `1`, a null pointer, 20 native handle bytes, two i32 `-12345` and 16 zero bytes. Four f64 box values and six f64 point-and-normal values follow. The frame has byte `1`, twelve f64, f64 scale `1` and 21 zero bytes. The compact tail ends after those zero bytes.

A `moScale_c` feature writes the feature, its body head, units and `moPMarkRecord_c` as an extrusion does, then a little-endian u32 (`0` or `1`), three little-endian f64 scale factors, u32 `0`, u16 `0`, a little-endian u16 count *b* of scaled bodies (`0` or `1`), *b* object pointers to the scaled bodies (a `moCompSolidBody_c`, its face reference inside), a little-endian u32 count and that many identifiers, i32 `-1` and twelve zero bytes. A `moScale_c` that ends the stream ends after its identifier list.

The three factors of a `moScale_c` apply along the x, y, and z axes. Three equal factors are one uniform factor. The class `moScale_c` and the Keywords type token `Scale` give the transformation family of the feature, and the decoder states the factors as the scale step of a body transformation. The archive walk stores the factors in the `ScaleFactors` property of the history feature, as three comma-separated numbers, when exactly one walked scale object carries the name and exactly one history feature has that name. When the walk stops before the object, a `moScale_c` that is the last declared class and the last named object of its stream and scales no body gives its factors from the stream end: the tail has a length for each identifier count, and the factors are those of the one count for which the u32 `0`, the u16 `0`, the u16 body count `0`, and the identifier count fit. A factor that is not finite or is zero, or a record without the property, leaves the factors unread. The bytes name no center and no frame, so the decoder leaves the center unstated and, for unequal factors, the frame. Both carry `design.operand-unread` (open item EV-249).

A `moSweepThread_c` thread feature (in files of `swVersion` 16000) writes a feature whose inputs are a reference plane, followed by its `moAbsoluteRefPlnData_c`, and the thread-profile `moProfileFeature_c`; the plane's feature-object block has eight zero bytes and little-endian u32 `2` where other blocks have twelve zero bytes. The body head has *g* `1`, and the extrusion's fields follow it (u32 count, identifiers, five u32, u16 *x*). Then come the `moPMarkRecord_c`; `CString`, i32 `-2`, `CString`, i32 `-2`, two `CString` values, 36 zero bytes and little-endian u32 `1`; the pitch as a little-endian f64; the size (`M6x1.0`) and the thread-profile library path as Unicode `CString` values; a `moCircleRef_w` to the edge the thread starts at; zero bytes, u32 `1`, u32 `0`, a u32 identifier, twelve zero bytes, three i32 `-12345`, u32 `0`, the version, twelve zero bytes and i32 `-1`; two f64, a zero byte, eight `ff` bytes and six zero bytes; a point and an axis (six f64) and a length (f64); u32 `1`, u32 `0`; an optional `moSingleFaceRef_w`, which is followed by ten zero bytes, a u32 identifier, u32 `0`, i32 `-1`, u32 `0`, the `-12345` block with the version, four f64, u32 `0` and two u32; then 40 bytes, u32 `1`, u32 `1` and 26 zero bytes (in files of `swVersion` 17000 the same 74 bytes hold eight zero bytes, u32 `1`, u32 `0`, u32 `1` and 54 zero bytes). A sequence of objects ends the feature: display dimensions (each with its `moFeatureDimHandle_c` and favourite), and `moCylinderRef_w` and `moSurfaceRef_w` references. Each reference is followed by a handle block of the edge form or the face form above, then its geometry: a cylinder's eleven f64 and u16 `0`, a surface's four f64, a little-endian u32 (`0` or `1`) and nine f64. The fields this paragraph leaves unnamed are open item EV-21.

The bytes of an extrusion after its end specification, the bounding-box forms of other lengths, and the ICE forms that write a body chooser by value are open item EV-17.


The table lists the classes whose bodies this specification describes, the stream that declares them, and whether they are named. *Either* means that a configuration declares the class in one of the two streams. *Varies* means that the class's objects are named in some bodies and not in others.

| Class | Declared in | Named | Body |
| --- | --- | --- | --- |
| `cptsSplineList_c` | either | no | §2 |
| `edgeRadiusObject_c` | either | no | §2 |
| `faceRadiusObject_c` | `ResolvedFeatures` | no | §2 |
| `Fillet_c` | either | yes | §2 |
| `mo3DProfileFeature_c` | `ResolvedFeatures` | yes | §2 |
| `moAbsolutePoint_c` | `ResolvedFeatures` | no | §2 |
| `moAngleParameter_c` | either | yes | §2 |
| `moAttribute_c` | `ResolvedFeatures` | yes | §2 |
| `moBaseBody_c` | `ResolvedFeatures` | yes | §2 |
| `moBBoxCenterData_c` | `ResolvedFeatures` | no | §8 |
| `moBlend_c` | `ResolvedFeatures` | yes | §2 |
| `moBoss_c` | `ResolvedFeatures` | yes | §2 |
| `moBreakCornerFeat_c` | `ResolvedFeatures` | yes | §2 |
| `moCirPattern_c` | `ResolvedFeatures` | yes | §2 |
| `moCirPatternSurfIdRep_c` | either | no | §2 |
| `moCombineBodies_c` | `ResolvedFeatures` | yes | §2 |
| `moCommentsFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moCompEdge_c` | either | no | §2 |
| `moCompFace_c` | either | no | §2 |
| `moCompFeature_c` | `ResolvedFeatures` | no | §8 |
| `moCompProfile_c` | `ResolvedFeatures` | no | §2 |
| `moCompReferenceCurve_c` | `ResolvedFeatures` | no | §2 |
| `moCompRefAxis_c` | `ResolvedFeatures` | no | §2 |
| `moCompRefPoint_c` | `ResolvedFeatures` | no | §2 |
| `moCompRefPlane_c` | either | no | §2 |
| `moCompSheetmetalFeat_c` | `ResolvedFeatures` | no | §2 |
| `moCompSilhVertex_c` | `ResolvedFeatures` | no | §2 |
| `moCompSurfaceBody_c` | either | no | §2 |
| `moConfigCommentsFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moConstraintCoincCurveRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintCoincLineAtAnglePlaneRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintCoincLineParallelPlaneRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintCoincLinePerpPlaneRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintCoincPlaneRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintCoincTwoLinesRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintMidPlaneRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintPerpPlnTanOneCylinderRefplaneData_c` | `ResolvedFeatures` | no | §2 |
| `moConstraintRefplaneInterfaceData_c` | `ResolvedFeatures` | no | §2 |
| `moConstSurfRef_w` | `ResolvedFeatures` | no | §2 |
| `moCosmeticThread_c` | either | yes | §2 |
| `moCornerRelief_c` | `ResolvedFeatures` | yes | §2 |
| `moCut_c` | `ResolvedFeatures` | yes | §2 |
| `moCutListFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moCutListSortOptions_c` | `ResolvedFeatures` | no | §2 |
| `moCylinderRef_w` | either | no | §2 |
| `moDefaultRefPlnData_c` | `ResolvedFeatures` | no | §2, §8 |
| `moDeleteBody_c` | `ResolvedFeatures` | varies | §2 |
| `moDeleteBodyData_c` | `ResolvedFeatures` | no | §2 |
| `moDerivedCosmeticThread_c` | `ResolvedFeatures` | yes | §2 |
| `moDetailCabinet_c` | `ResolvedFeatures` | yes | §2 |
| `modifSplineList_c` | `ResolvedFeatures` | no | §2 |
| `moDimRefWrapper_c` | either | no | §2 |
| `moDirectionSpec_c` | `ResolvedFeatures` | no | §2 |
| `moDisplayDistanceDim_c` | either | no | §2 |
| `moDimText_c` | `ResolvedFeatures` | no | §2 |
| `moDisplayRevolveDim_c` | `ResolvedFeatures` | no | §2 |
| `moDocsFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moEdgeDim_c` | `ResolvedFeatures` | no | §2 |
| `moEdgeRef_c` | either | no | §2 |
| `moEllipseBackedUpData_c` | `ResolvedFeatures` | no | §2 |
| `moEndPointRef_w` | `ResolvedFeatures` | no | §2 |
| `moEndSpec_c` | `ResolvedFeatures` | no | §2 |
| `moExtrusion_c` | `ResolvedFeatures` | yes | §2 |
| `moFaceCenterRefPointData_c` | `ResolvedFeatures` | no | §2 |
| `moFacePtRefPlnData_c` | `ResolvedFeatures` | no | §2 |
| `moFaceRef_c` | either | no | §2 |
| `moFaceRefPlnData_c` | `ResolvedFeatures` | no | §2 |
| `moFeatureDimHandle_c` | either | no | §2 |
| `moFixedRefPlnData_c` | `ResolvedFeatures` | no | §2 |
| `moGeneralCurveRef_w` | either | no | §2 |
| `moHeader_c` | either | no | §2.2 |
| `moFlatPattern_c` | `ResolvedFeatures` | yes | §2 |
| `moFoldUpDownFeatXformData_c` | `ResolvedFeatures` | no | §2 |
| `moFoldUpDownSketchXformData_c` | `ResolvedFeatures` | no | §2 |
| `moHelix_c` | `ResolvedFeatures` | yes | §2 |
| `moHem_c` | `ResolvedFeatures` | yes | §2 |
| `moHoleWzd_c` | `ResolvedFeatures` | yes | §2 |
| `moICE_c` | `ResolvedFeatures` | yes | §2 |
| `moIntegerParameter_c` | either | yes | §2 |
| `moLengthParameter_c` | either | yes | §2 |
| `moLengthUserUnits_c` | `Config-N` | no | §8 |
| `moLineAxisData_c` | `ResolvedFeatures` | no | §2 |
| `moLineRef_w` | either | no | §2 |
| `moLogs_c` | either | no | §2.2 |
| `moLPattern_c` | `ResolvedFeatures` | yes | §2 |
| `moMateCoincident` | `ResolvedFeatures` | yes | §11.3 |
| `moMateConcentric` | `ResolvedFeatures` | yes | §11.3 |
| `moMatrixIndexHelper_c` | `ResolvedFeatures` | no | §2 |
| `moMirrorPattern_c` | `ResolvedFeatures` | varies | §2 |
| `moMirrorSolid_c` | `ResolvedFeatures` | yes | §2 |
| `modifSplineList_c` | `ResolvedFeatures` | no | §2 |
| `moMoldSrfBodyFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moMoveCopyBody_c` | `ResolvedFeatures` | yes | §2 |
| `moMoveCopyBodyData_c` | `ResolvedFeatures` | no | §2 |
| `moMoveFace_c` | `ResolvedFeatures` | varies | §2 |
| `moNodeName_c` | `Config-N` | no | §2.2 |
| `moNumberDim_c` | either | no | §2 |
| `moOriginProfileFeature_c` | `ResolvedFeatures` | yes | §2 |
| `moNativeConfigurationTableFeature_c` | `ResolvedFeatures` | yes | §2 |
| `moPart_c` | `Config-N` | no | §2.2, §8 |
| `moPerBodySheetMetalDataNew_c` | `ResolvedFeatures` | no | §2 |
| `moPerLinePtRefPlnData_c` | `ResolvedFeatures` | no | §2 |
| `moPlanarSurface_c` | `ResolvedFeatures` | yes | §2 |
| `moPlanarSurfIdKeeper_c` | `ResolvedFeatures` | no | §2 |
| `moPlaneInterAxisData_c` | `ResolvedFeatures` | no | §2 |
| `moPlaneRef_w` | `ResolvedFeatures` | no | §2 |
| `moPLine_c` | `ResolvedFeatures` | yes | §2 |
| `moPLineProject_c` | `ResolvedFeatures` | no | §2 |
| `moPLineProjIdRep_c` | either | no | §2 |
| `moPLineSurfIdRep_c` | either | no | §2 |
| `moPointRef_w` | `ResolvedFeatures` | no | §2 |
| `moProfileFeature_c` | either | yes | §2 |
| `moRadiateSurfIdRep_c` | `ResolvedFeatures` | no | §2 |
| `moRefAxis_c` | `ResolvedFeatures` | yes | §2 |
| `moRefPlane_c` | `ResolvedFeatures` | yes | §2 |
| `moRefPlaneAngleGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPlaneCoincidentGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPlaneMidPlaneGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPlaneParallelGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPlanePerpendicularGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPlaneTangentGeom_c` | `ResolvedFeatures` | no | §2 |
| `moRefPoint_c` | `ResolvedFeatures` | yes | §2 |
| `moRefSurface_c` | `ResolvedFeatures` | yes | §2 |
| `moRelation_c` | either | no | §2 |
| `moRelDimension_c` | either | no | §2 |
| `moRelEquationSide_c` | either | no | §2 |
| `moRelMgr_c` | `Config-N` | no | §2, §2.2 |
| `moRevCut_c` | `ResolvedFeatures` | yes | §2 |
| `moRevolution_c` | either | yes | §2 |
| `moSheetMetal_c` | `ResolvedFeatures` | yes | §2 |
| `moShell_c` | `ResolvedFeatures` | yes | §2 |
| `moShellSurfIdRep_c` | `ResolvedFeatures` | no | §2 |
| `moSilhVertexRef_c` | `ResolvedFeatures` | no | §2 |
| `moSimpleEdgeIdRep_c` | `ResolvedFeatures` | no | §2 |
| `moSingleFaceRef_w` | either | no | §2, §5 |
| `moSketchBitmap_c` | `ResolvedFeatures` | varies | §2 |
| `moSketchBitmapData_c` | `ResolvedFeatures` | no | §2 |
| `moSketchBlockInst_c` | `ResolvedFeatures` | varies | §2 |
| `moSketchChain_c` | either | no | §2 |
| `moSketchRegion_c` | either | no | §2 |
| `moSkIntersectInfo_c` | `ResolvedFeatures` | no | §2 |
| `moSMBaseFlange_c` | `ResolvedFeatures` | yes | §2 |
| `moSolidBodyFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moSolidRef_w` | `ResolvedFeatures` | no | §2 |
| `moStamp_c` | either | no | §2.2 |
| `moSurfaceAxisData_c` | `ResolvedFeatures` | no | §2 |
| `moSurfaceBodyFolder_c` | `ResolvedFeatures` | yes | §2 |
| `moSurfCut_c` | `ResolvedFeatures` | yes | §2 |
| `moSweep_c` | `ResolvedFeatures` | yes | §2 |
| `moSweepCut_c` | `ResolvedFeatures` | yes | §2 |
| `moSweepRefSurface_c` | `ResolvedFeatures` | yes | §2 |
| `moTempAxisRef_w` | either | no | §2 |
| `moTemplateSheetMetal_c` | `ResolvedFeatures` | yes | §2 |
| `moThicken_c` | `ResolvedFeatures` | yes | §2 |
| `moTransRefPlaneData_c` | `Config-N` | no | §8 |
| `moVertDim_c` | `ResolvedFeatures` | no | §2 |
| `moTemplateFlatPattern_c` | `ResolvedFeatures` | yes | §2 |
| `moVisualProperties_c` | `Config-N` | no | §8 |
| `moWeldmentFeature_c` | `ResolvedFeatures` | yes | §2 |
| `moWireContact_c` | `ResolvedFeatures` | no | §2 |
| `moWireEdgeIdRep_c` | `ResolvedFeatures` | no | §2 |
| `moWzdHoleSurfIdRep_c` | `ResolvedFeatures` | no | §2 |
| `ParallelPlaneDistanceDim_c` | either | no | §2 |
| `sg3DPlaneHandle` | `ResolvedFeatures` | no | §2 |
| `sgAnglDim` | either | no | §2 |
| `sgArcHandle` | either | no | §2 |
| `sgCircleDim` | either | no | §2 |
| `sgDimEntityHelpData_c` | `ResolvedFeatures` | no | §2 |
| `sgEntHandle` | either | no | §2 |
| `sgLineHandle` | either | no | §2 |
| `sgLLDist` | either | no | §2 |
| `sgPGMLoopOffsetData_c` | `ResolvedFeatures` | no | §2 |
| `sgPGMLoopOffsetEdgeData_c` | `ResolvedFeatures` | no | §2 |
| `sgPGMProfileData_c` | `ResolvedFeatures` | no | §2 |
| `sgPntPntDist` | either | no | §2 |
| `sgPntPntHorDist` | either | no | §2 |
| `sgPntPntVertDist` | either | no | §2 |
| `sgPointHandle` | either | no | §2 |
| `sgSameCircleDim` | `ResolvedFeatures` | no | §2 |
| `sgSketch` | either | no | §2 |
| `sgSlot_c` | `ResolvedFeatures` | no | §2 |
| `sgSlotHandle` | `ResolvedFeatures` | no | §2 |
| `sgSplineLengthDim` | `ResolvedFeatures` | no | §2 |
| `sgSplineTanMagnitudeDim` | `ResolvedFeatures` | no | §2 |
| `sgTextHandle` | `ResolvedFeatures` | no | §2 |
| `su_CStringArray` | either | no | §2.2 |
| `suObList` | `Config-N` | no | §2, §2.2 |
| `suUIntArray` | `ResolvedFeatures` | no | §2 |
| `utCharFormat_c` | `ResolvedFeatures` | no | §2 |
| `VarFillet_c` | `ResolvedFeatures` | yes | §2 |

## 3. Parasolid stream

[`parasolid.md`](parasolid.md) gives the transmit-stream grammar that SLDPRT shares with NX: the binary transmit header, the XMT index encoding, and the schema self-description.

### 3.1 Stream header

```
PS 00 00
desc_len    u16 BE
description ASCII[desc_len]
padding
schema_len  u8
schema      ASCII[schema_len]      ; SCH_<modeller>_<schema>_<format>
```

The schema identifier names the modeller and schema; an embedded-schema token
also names its base schema. First use of a node type carries its effective
fields: `ff` leaves the base fields unchanged; an edit sequence uses `C` for
Copy, `D` for Delete, `I` for Insert, `A` for Append, and `Z` for the end of
edits. These instructions describe schema fields. Partition and deltas
stream descriptions identify their roles.

A direct schema token whose schema has no established field lists frames
with the field lists that open item "Field lists of a direct schema without
established lists" in [`parasolid-open-items.md`](parasolid-open-items.md)
states. The B-rep that the decoder reads from such a node sequence charges
`source.kernel-schema-fields-assumed`, which names the schema and the
assumed field-list set.

### 3.1.1 Stream endpoint and direct carrier extent

The unordered XT node sequence ends with node type 1 and public index zero.
In neutral binary, the `parasolid_terminal` record is four bytes: node type u16 BE at +0 is 1, and null-index wire u16 BE at +2 is 1. A small public
index is stored as index+1, so the terminal wire is `00 01 00 01`. The record
is a terminal only when the effective-schema node cursor reaches it.
Terminal-shaped bytes inside a counted field remain field data.

A direct entry in `ThirdPty/WELDMENT_STORAGE` has the `weldment_xt_entry_prefix` immediately before `PS 00 00`: leading_word u32 LE at +0 is 1, and stream_len u32 LE at +4 is the positive XT byte length.
The XT start is prefix+8, and the outer extent ends at start+stream_len.
The complete header and terminal wire are inside that extent. Bytes after
that end belong to the carrier, including records before a later XT entry.
This prefix applies to this carrier; other direct carriers have separate
framing rules.

A declared outer extent bounds the stream independently of its node cursor.
A terminal-shaped suffix at that bound does not establish that a complete
schema-driven node walk reaches it. A full node walk applies the selected
base schema and first-use field edits, then advances by every node's fields
and variable counts. An interior header-shaped signature does not end the
current stream.

### 3.2 Sites and attribute scope

An attribute id is **not** globally unique. A **site** is one validated outer block (identified by its marker offset) or one named compound stream. Partition and deltas streams in the same outer block share a site namespace; streams in different outer blocks or compound streams are distinct sites.

An untyped surface or curve belongs to the retained outer block or compound stream that contains its site. Merging sites qualifies model entity identities but does not change this document-global source-record identity.

The Features manifest is the namespaced `swSolidWorks` XML document in
`swXmlContents/Features` or the compound-document `Features` stream. Element
names use their local names with the SolidWorks namespace URI
`http://www.solidworks.com/sw2003/schema`. A `Features__ZLB` member has the
same semantic identity after its container compression is validated. In a
compound document the `__ZLB` alias requires a valid ZLB wrapper; bare XML
under that physical name is not a decoded manifest. The physical stream name
and bytes remain distinct retained source facts.

The complete Keywords, manifest-row, and referenced-model identity join in
§2 binds both active and inactive current snapshots by decimal `swID`.
`swModelRef` is local to its XML document. A valid explicit `SourceIndex`
(else `id=N`) agrees with a present manifest binding. Multiple or incomplete
matching rows, models, names, indices, or active declarations leave the
identity unresolved. A conflicting manifest does not fall back to a sole
remaining partition. Without manifest rows, a valid explicit source index or a
sole non-ghost partition can select a geometry site. A `Deltas`,
`GhostPartition`, or `ResolvedFeatures` section is not a partition substitute.
A manifest with zero or several `YES` rows supplies no index. Partition indices
need not be dense. When the manifest selects a source-less Keywords
configuration by name, the selected `swID` establishes its partition binding.
With one `swModel`, `swConfigurationName` supplies the same active name used by
the first rule; with several model rows, the linked manifest row is
authoritative. If no index is established, multiple partition sites do not
establish active geometry identity.

Compact analytic records, `00 11` coedges, `00 12` vertex-uses, and `00 1d` points use `(site_id, attr)` identity because their attributes can repeat across sites. Bridges (`00 0e`), loop heads (`00 0f`), and edge-uses (`00 10`) carry globally unique attributes, but their references to site-scoped families remain in the referring record's site. Partition and deltas records in one site share an attribute namespace.

### 3.3 Feature-local bodies

`Contents/Config-<N>-Partition` holds the current bodies of configuration
`N`. The partition of the active configuration holds the document's current
model. The partition of each other configuration holds that configuration's
model, in a site namespace of its own (§3.2); its bodies belong to that
configuration alone. A body that only the partitions of configurations
that are not active hold is never current: the evaluation of its
configuration states it (§5.4), and where no configuration record that the
design states joins its partition, the body and the records only it
reaches leave the geometry, and a `config.state-unstated` loss names the
body and its partition. A body that the design holds as an unproduced body
of its scope stays: the root definition lists it, and a
`design.configuration-body-unplaced` loss names it, or
`design.configuration-state-unplaced` where the feature tree holds no
feature. `Contents/Config-<N>-StockBodies` holds source bodies for Insert Part
and Mirror Part features. The section name supplies the stock-body role.
Both sections carry partition transmit headers and use independent site
namespaces. Stock bodies remain derived-feature inputs. Configuration body
membership comes from the current partition. The stock-body role also applies
to the corresponding compound stream, with ASCII case-insensitive section
names and either path separator.

`Config-<N>-FeatureBodies/LocalBodies` holds the bodies an Imported feature owns. It starts with a
`u32` LE count, which equals the stream count, i.e. one body per feature.

Per feature, an MFC CString name (`ff fe ff`, a length byte, UTF-16LE), followed by one of two
framings:

| form | after the name |
|---|---|
| solid Imported, SW 2012 and later | `u32 0`, `u32` body count, then per body `00×5`, `u32 L`, `u8 0` |
| pre-2012 CFB, and `Surface-Imported` | `00×5`, `u32 L`, `u8 0`; no body count |

In both forms `L` is the chained section's `chain_len + 5`, and the chained Parasolid section (§3)
follows; it carries one plain transmit stream.

A plain stream's description is `: TRANSMIT FILE created by modeller …`, naming neither
partition nor deltas.

A part whose only geometry is imported stores its bodies here, and leaves
`Contents/Config-<N>-Partition` an empty partition/deltas model.

**The bodies are independent.** Each stream reuses the same small attribute ids; each stream is its
own site, never a partition with its deltas. A partition that carries geometry
is the result of the features that follow the import, and its LocalBodies are then that
import's input, not the part.

**Tolerance slots.** FACE, EDGE and vertex-use tolerance slots (§4) hold the null-real
sentinel or a real value. FACE permits `0.0` and valued tolerances in partition and plain
streams. A FACE or EDGE header frames on the sentinel, `0.0`, or a tolerance in
`[1e-12, 1e-2]` m. A two-byte big-endian integer pair read as one f64 is a NORMAL value near
1e-302, below that range.

#### Principal-plane profile placement

A marker or compact sketch profile whose own feature-input object holds a
principal-plane component record (§2) lies on the principal plane that the
record's selector names: selector `2` names Top and selector `1` names Right.
That plane's feature number, a feature-input object identifier, is the u32 at
+0 of the record, or the u32 before it in the padded form (§2): `3` for Top and
`4` for Right, or `4` and `5` in parts that number their feature-input objects
from `3`. The record names the profile's
plane ahead of a declared Front record of the same object, the plane reference
of the preceding object, and the lane default. Which record binds a profile
object that holds another declared or component record as well, or whose
preceding or own object holds a component frame record, is open item SF-01.

The Top frame is
`origin=(0,0,0)`, `u=(1,0,0)`, `v=(0,0,-1)`, `normal=(0,1,0)`.
The Right frame is
`origin=(0,0,0)`, `u=(0,0,-1)`, `v=(0,1,0)`, `normal=(1,0,0)`.
The stored marker pair `(a,b)` supplies sketch coordinates `(u,v)=(a,b)`.
A profile point maps to `(a,0,-b)` in model space on Top and to `(0,b,-a)` on
Right. The principal plane that the selector names supports the sketch. The
same coordinate mapping applies to profile curves, construction points,
dimensions, constraints and profile-derived axes.

---

### 3.4 Partition marks and the rollback position

A `Contents/Config-<N>-Partition` section holds two Parasolid transmits in order: the partition (`TRANSMIT FILE (partition)`) and its deltas (`TRANSMIT FILE (deltas)`), each in its own zlib member. The deltas transmit opens with a PARTITION node (type 3) and the PMARK node (type 4) its `current_pmark` names, both with the base schema fields (`parasolid.md`). That PMARK's `id` is the current mark: the mark the stored partition is at. Following `preceding` through the PMARK nodes of the transmit from the current mark gives the main line back to the initial mark, whose `preceding` is null.

The first twelve bytes of a `moPMarkRecord_c` body (§2.3) are its head: the mark, a little-endian u32 at +0; the form, a little-endian u32 at +4; and the form word, a little-endian u32 at +8. The form is `0` or `1`, or a feature identifier in the id-range form, whose form word is `1`. The mark is the `id` of the PMARK set after the feature that holds the record. `Contents/Config-<N>` declares `moPMarkRecord_c`, so each record in `Config-<N>-ResolvedFeatures` opens with that class's token: u16 `8000|index`, or `7fff` and u32 `80000000|index` for an index of `7fff` and above.

The records follow the order of their features. The persistent PMARK identifiers join these features to the main line in regeneration order. The main line orders the recorded features independently of their element order in Keywords. A record's feature is the innermost named object (`moNodeName_c` header) that holds it. The rollback position of the feature tree joins the current mark of the active configuration to these records:

- The current mark is the mark of the last record: the bar stands after the feature of that record.
- The current mark is the mark of record k and every later record's mark lies off the main line: the features of the later records are not built. The bar stands after the feature of record k and before the first of them that is not suppressed; where each of them is suppressed, the tree is built through its end.
- Otherwise the marks do not fix the position: the current mark follows the last record's mark on the main line (a later feature holds no tagged record), or it is the mark of no record.

Compatible main lines from other configurations supplement the active main line when they order features that it does not. A configuration whose order conflicts with the shared CADIR timeline still supplies its own states in its stored mark order. Where the shared position cannot express the dependency of a structured name, the evaluation keeps the native name attached to its entity.

A feature that holds no record sets no mark. Where such a feature lies after the feature at the current mark and before the first unbuilt feature that is not suppressed (or the end of the tree), the marks do not place the bar before or after it.

The deltas transmit also stores the states before the current mark. The deltas of the main line, applied from the current mark back, give the node set of the state at each earlier mark of the main line (`parasolid.md`). The state at the mark of a record is the state after one feature of the record:

- The features of a record are the named objects with an object id before the record, from the nearest back to the first feature that changes the state, its holder. A named object whose history record is no feature of the timeline is a part of the holder. A feature that does not change the state, such as a sketch or a datum, and a cosmetic thread come inside the feature that they belong to.
- The state at the mark is the state after the last feature of the record, in the timeline, that changes the state.
- An imported body (`moBaseBody_c`) has no state of its own: its bodies merge into the delta of the next feature.

A later record names the same mark as an earlier record or a mark nearer the current mark.

## 4. Typed topology records

Primary ownership chain:

```
face → 00 0e bridge → support surface
face → 00 0f loop head → 00 11 coedge ring → 00 10 edge-use → support curve
00 11 coedge → 00 12 vertex-use → 00 1d world point
```

| Tag     | Role                           | Bare length | Magic       |
| ------- | ------------------------------ | ----------: | ----------- |
| `00 0c` | XT BODY ownership node        |    variable | first/edit or tagged |
| `00 0d` | XT SHELL ownership node       |    variable | first/edit or tagged |
| `00 0e` | bridge / face-use→surface link |          37 | at body +8  |
| `00 0f` | loop head                      |         ≥14 | none        |
| `00 10` | edge-use                       |          30 | at body +8  |
| `00 11` | oriented coedge                |          21 | none        |
| `00 12` | vertex-use                     |          26 | at body +16 |
| `00 13` | XT REGION ownership node       |    variable | first/edit or tagged |
| `00 1d` | world point                    |          38 | none        |

Magic-bearing records use `c2 bc 92 8f 99 6e 00 00`.

The `00 0c`, `00 0d`, `00 0e`, and `00 13` tags are Parasolid XT node types
BODY, SHELL, FACE, and REGION. Their node pointers use the XMT index encoding
of `parasolid.md` §1: one big-endian u16 for values `0` through `0x7fff`, and
four bytes for a larger value. Values `0` and `1` are null-like sentinels where
a field permits them.

- **Bridge `00 0e`:** `attr` is a pointer cell at body +0, `sequence` is u32 BE after it, and the ATTRIBUTE-chain head (`attributes_groups`) is the pointer cell after `sequence`. `sequence` is the active-partition face identity used by SWIFT `CadIdentifier` suffixes; it is distinct from `attr`, and sequence values are unique within one partition stream. `refs[2]` = owning loop-head, `refs[4]` = primary surface carrier (compact analytic or `00 7c`), `marker` = face orientation versus the surface natural normal (`0x2b` forward / `0x2d` reversed), which the carrier's own marker orients (§7.1). `refs[0]` and `refs[1]` are the next and previous FACE pointers; `refs[3]` is the SHELL pointer. The five references are either adjacent big-endian u16 cells followed by the marker at body +26 or `[hi][lo][01]` cells followed by the marker at body +31.

The FACE sense is local to each FACE. The bridge sense takes precedence over a different typed ownership FACE sense; `topology.face-sense-conflict` records the disagreement. An invalid sense byte retains the FACE with forward sense and records `topology.face-sense-invalid` with the FACE identity. The support surface orientation and the FACE sense compose as §7.1 states: a reversed support orientation reverses the FACE sense in the neutral surface frame when every loop of the face is forward linked (§4.2), and on a FACE that stores no loop.

- **Loop head `00 0f`:** `refs[1]` = first coedge, `refs[2]` = owning bridge, `refs[3]` = next sibling loop head.
- **Edge-use `00 10`:** `sequence` is u32 BE at body +2. Bare `refs[0]` = canonical forward coedge (`0x2b`) when the reference is not a sentinel, `refs[3]` = support curve (compact analytic or `00 86`), or the null `1` on a tolerant edge, whose geometry its fins carry (§7.6). The complete tripled form has the same seven post-magic pointer fields, including its canonical-fin and owner pointers.
- **Coedge `00 11`:** `refs[1]` owning loop, `refs[2]`/`refs[3]` FIN links (forward/backward), reciprocal when both ends are stored in a forward-linked loop (§4.2); a link that names no coedge whose opposite link returns is open item BC-10, `refs[4]` the vertex-use at the coedge's end in a forward-linked loop and at its start in another loop, `refs[5]` next fin around the edge, `refs[6]` edge-use, `refs[7]` the fin's own curve, which a tolerant edge's geometry is read from (§7.6), `refs[8]` the next fin around its vertex (`next_at_vx`), `marker` sense vs canonical (`0x2b` forward, `0x2d` reversed). A FIN with `marker` `0x3f` is the sole fin of a vertex loop: `refs[2]` and `refs[3]` name its own attribute, `refs[5]` and `refs[6]` are null, and `refs[4]` names the loop's vertex-use. It bounds no edge.
- **Vertex-use `00 12` / point `00 1d`:** `00 12.sequence` is u32 BE at body +2, `00 12.refs[1]` = the first fin of the vertex's fin ring, and `00 12.refs[4]` = point attr; a bare `00 1d` record has four references at body +6, reference 0 is its ATTRIBUTE-group head (`0` or `1` when null), and it stores xyz as three f64 BE at body +14, in metres. Attrs `0` and `1` are sentinels, not world points. A `[00 1d][attr]` adjacency-table entry supplies no POINT node ID, four-pointer block, or coordinate vector and is not a point record. Two byte positions can frame a point of one `attr`, and the later reading is kept, except that a reading with a non-zero coordinate below 1e-30 m does not replace one without: it is a misaligned reading, which on three parts left a vertex 13.8 to 1 498 mm from its edges.

The complete short-index bodies below exclude the type tag and optional
first-of-type `ff` byte. A tripled pointer is a big-endian u16 followed by
`01`. The complete FACE includes five pointers after its sense, ordered as
next-on-surface, previous-on-surface, next-front, previous-front, and
front-shell. The complete EDGE includes seven post-tolerance pointers:
fin, previous, next, curve, next-on-curve, previous-on-curve, and owner.
The complete VERTEX has five pointers before tolerance and its owner pointer
after tolerance. In the native index form, the transmit index, each of the five
pointers, and the owner independently use the XMT index encoding. A wide
pointer moves all subsequent fields by its additional word. The node ID
remains u32 BE and tolerance remains f64 BE. The optional first-of-type
`ff` precedes the transmit index. A bare POINT stores its transmit index at body +0 and node ID at body +2.
POINT has exactly four pointers before its coordinate vector.
A node tag or stream boundary after the coordinate vector delimits a
complete POINT when a wide index beginning with `ff` also frames a
first-of-type prefix.
Coordinate bytes do not extend that pointer list. Coordinates are finite
big-endian f64 values in metres, with no format magnitude limit. A deltas
POINT in the tripled form has no bare-pointer fallback.
Complete POINT frames include the optional `ff`, transmit index, node ID,
four pointer cells, and all coordinate bytes. Equal coordinate values do not
establish equal POINT frames. A partition POINT supplies the current value
for its transmit index; companion deltas retain historical versions.

`face_bare` has a 37-byte body: `face_bare.attr at +0` (u16), `face_bare.node_id at +2` (u32), `face_bare.attributes_head at +6` (u16), `face_bare.tolerance at +8` (bytes[8]), `face_bare.refs at +16` (u16[5]), `face_bare.sense at +26` (u8), `face_bare.surface_front_refs at +27` (u16[5]).

`face_tripled` has a 48-byte body: `face_tripled.attr at +0` (u16), `face_tripled.node_id at +2` (u32), `face_tripled.attributes_head at +6` (bytes[3]), `face_tripled.tolerance at +9` (bytes[8]), `face_tripled.refs at +17` (bytes[15]), `face_tripled.sense at +32` (u8), `face_tripled.surface_front_refs at +33` (bytes[15]).

A complete LOOP stores its node ID before its four pointers. Complete LOOP
frames include the optional `ff`, transmit index, node ID, and all four pointer
cells. Equal owning-FACE and first-FIN pointers do not establish equal LOOP
frames. A partition LOOP supplies the current record for its transmit index;
companion deltas retain historical versions. A FIN has no node ID. Its nine pointers are attributes_groups, loop, forward, backward,
vertex, other, edge, curve, and next_at_vx, followed by its sense.
Complete FIN frames include the optional `ff`, transmit index, all nine pointer
cells, and sense. Equal loop, vertex, and edge pointers do not establish equal
FIN frames. A partition FIN supplies the current record for its transmit index;
companion deltas retain historical versions.

One site can hold more than one complete FACE, LOOP, FIN, VERTEX, or POINT
record of one transmit index. These rules apply to each pair of records of
one index:

1. A partition record supplies the current record. A deltas record of the
   same index does not change it, and does not resolve a partition index that
   rule 3 leaves unresolved.
2. Two records of one section with equal complete frames are one record.
3. Two records of one section with different complete frames leave the index
   unresolved. Two records of one section of which one has no known frame end
   also leave the index unresolved. No record is selected, and a later record
   of the section does not select one.

A null-loop typed FACE and a loop-bearing compact FACE of one transmit index
are one FACE, not a pair under rules 2 and 3: the typed record supplies
ownership and the compact record supplies the frame (§7.1).

The format has no field that gives precedence between two records of one
section. An unresolved FACE is withheld and gives the loss
`topology.face-record-ambiguous`. An unresolved LOOP, FIN, or POINT that a
current record refers to gives `topology.loop-record-ambiguous`,
`topology.fin-record-ambiguous`, or `geometry.point-record-ambiguous`. An
unresolved VERTEX that a current FIN or vertex loop refers to gives
`topology.vertex-record-unresolved`. The rule for EDGE records is open item
BC-04.

`loop_bare` has a 14-byte body: `loop_bare.attr at +0` (u16), `loop_bare.node_id at +2` (u32), `loop_bare.refs at +6` (u16[4]).

`loop_tripled` has an 18-byte body: `loop_tripled.attr at +0` (u16), `loop_tripled.node_id at +2` (u32), `loop_tripled.refs at +6` (bytes[12]).

`fin_bare` has a 21-byte body: `fin_bare.attr at +0` (u16), `fin_bare.refs at +2` (u16[9]), `fin_bare.sense at +20` (u8).

`fin_tripled` has a 30-byte body: `fin_tripled.attr at +0` (u16), `fin_tripled.refs at +2` (bytes[27]), `fin_tripled.sense at +29` (u8).

`edge_bare` has a 30-byte body: `edge_bare.attr at +0` (u16), `edge_bare.node_id at +2` (u32), `edge_bare.attributes_head at +6` (u16), `edge_bare.tolerance at +8` (bytes[8]), `edge_bare.refs at +16` (u16[7]).

`edge_tripled` has a 38-byte body: `edge_tripled.attr at +0` (u16), `edge_tripled.node_id at +2` (u32), `edge_tripled.attributes_head at +6` (bytes[3]), `edge_tripled.tolerance at +9` (bytes[8]), `edge_tripled.refs at +17` (bytes[21]).

`vertex_bare` has a 26-byte body: `vertex_bare.attr at +0` (u16), `vertex_bare.node_id at +2` (u32), `vertex_bare.refs at +6` (u16[5]), `vertex_bare.tolerance at +16` (bytes[8]), `vertex_bare.owner at +24` (u16).

`vertex_tripled` has a 32-byte body: `vertex_tripled.attr at +0` (u16), `vertex_tripled.node_id at +2` (u32), `vertex_tripled.refs at +6` (bytes[15]), `vertex_tripled.tolerance at +21` (bytes[8]), `vertex_tripled.owner at +29` (bytes[3]).

`world_point_tripled` has a 42-byte body: `world_point_tripled.attr at +0` (u16), `world_point_tripled.node_id at +2` (u32), `world_point_tripled.refs at +6` (bytes[12]), `world_point_tripled.xyz at +18` (f64[3]).

A support surface belongs to a face through `face -> bridge -> bridge.refs[4] -> carrier`. Face and carrier attribute equality does not establish ownership. The carrier reference uses the bridge's site.

The fixed body offsets above hold only while every pointer in the record is
at most `0x7fff`. A bare compact record stores its `attr` and every reference in
the same variable-width pointer form as the XT ownership nodes, and so does a
compact analytic carrier (§7.1). The `sequence`, the tolerance and the marker
keep their widths, and each wide pointer moves the fields after it by two
bytes. A LocalBodies stream can hold a loop head that begins `00 0f f2 7e 00 01`
(attr 36225), FACE records whose own attr is in the 4-byte form, and
narrow-attr FACE records carrying a pointer past `0x7fff`. The deltas forms of
§4.3 keep their fixed `[hi][lo][01]` cells.

A 4-byte cell whose magnitude `m` is at most 256 begins with the byte `ff`,
which is also the optional first-of-type byte after a type tag. After
`00 TT ff`, the `attr` starts after the `ff` when that start frames a complete
record, and at the `ff` otherwise.

A record key is the decoded stream-local `attr` in the pointer domain.
A wide record key and a wide reference use the same encoding. The complete
record fields determine the framing. Complete analytic carriers, bounded-curve records, spline wrapper headers, curve and surface descriptors, and their referenced value arrays form enclosing node scopes. Their node IDs, references, and scalar payloads belong to that node. A byte pair equal to a node tag inside a field retains its field meaning.

The loss `geometry.carrier-approximated` counts intersection chart curves, fitted surface-parameter curves, fitted blend surfaces, inverse NURBS boundary caches, and charts with absent tolerance per decoded stream and kind, and reports the largest fit tolerance or sampled distance in millimetres for each kind, with an unavailable size for charts with absent tolerance. A chart whose `chordal_error` is zero is exact and is not counted. A rolling-ball blend face (§7.4) whose kept cache is approximate adds one `geometry.carrier-approximated` note that names the face, the cache's largest miss, and whether that miss is at a face vertex or at a point sampled along the face's edges. A rolling-ball blend face (§7.4) whose cache does not solve is the loss `geometry.blend-cache-unsolved`, one per face, naming what each of the two fits did.

A vertex loop decodes to a vertex boundary on its vertex-use. A framed FACE record with no decoded loop gives up with `record.undecoded` (§1.5). A vertex loop whose vertex-use does not resolve and a loop whose FIN is ambiguous each give up with the same code. Their FACE keeps its other loops in the partial form.
The loss `topology.ownership-withheld` counts current typed ownership nodes with no decoded node of the same kind and identity. The face count covers every valid typed ownership face. When hierarchy selection from the full typed face set resolves, the body, region and shell counts cover the nodes in that hierarchy set; the region count leaves out a void REGION that owns no face in a BODY with a solid REGION or a REGION that owns a face. One loss note gives the count for each kind.
A FACE whose loop chain names a loop record that is missing, or one that another FACE owns, keeps the loops before it in the partial form and carries the loss `topology.loop-chain-cut` when the cut has no separate loop give-up.
A SHELL that lists a FACE the decode does not state states its members in the partial form. A SHELL with all its faces withheld stays in its REGION as a partial shell. A SHELL whose stated faces fall into pieces that share no edge is stated as one shell per piece. A retained shell keeps its role when the stored face chains establish it. Unresolved shell roles keep the REGION shell-chain order. Where the region holds both proven and unresolved roles, `topology.shell-role-unstated` records the proven roles.
Where the BODY, REGION and SHELL nodes do not link up with the faces, the decode derives one body and one region, with one shell per piece of faces that share edges (`topology.body-hierarchy-derived`). A derived region of more than one shell leaves its shells unclassified, since no node says which bounds the outside. The derived body takes the kind that the BODY nodes linked to a REGION state when they agree, and is classified from its faces otherwise. A BODY node is linked to a REGION when that REGION names it in its body field. Where merged streams or sites derive bodies whose kinds come from different sources, one note names each source. A BODY node linked to no REGION, such as one that owns only vertices, says nothing of the faces' body. Once a face is given up, or a typed FACE node is not stated, each derived shell states its members in the partial form, since no node says which shell held that face.

### 4.1 XT ownership nodes

The first node of an XT type carries its schema-reconciliation data between
the type tag and its fields. The fields of a BODY, SHELL, or REGION node hold no complete edited type header that copies or deletes every
base field before `Z`, so a reading that spans one is not that node. A
program that ends with base fields left has the bytes of reference cells:
`00 0d 00 5a` is the header of a zero-field SHELL and also the cells 13 and
90. A matching base-schema type uses one `ff` byte.
An edited first-of-type schema header has three bytes: u16 BE node type at `+0`
and u8 current effective-field count at `+2`. The field count precedes the
`C`, `D`, `I`, and `A` field-edit instructions ending in `Z`. Effective fields
are transmittable or variable-length fields. The base schema-13006 effective
field counts are BODY 23, SHELL 9, REGION 7, FACE 14, INTERSECTION 11, and
WORLD 11. WORLD (type 101) and INTERSECTION (type 38) use the same complete
schema-program grammar. The program extent ends at `Z`.
Pointer-type words and field names inside that extent are field
descriptors, not topology or data records. `C` consumes one base
field and produces one current field; `D` consumes one base field; `I` produces
one current field before the base fields are exhausted; `A` produces one
current field after the base fields are exhausted. `Z` ends the edit program
once it has produced the stated current field count; base fields that remain
after `Z` are deleted (`parasolid.md` §2).

An inserted or appended field contains a byte-length-prefixed field name,
u16 BE pointer class, and XT positive-integer element count. A zero pointer
class adds a byte-length-prefixed field type. An element count of one adds a
logical transmission flag. These field descriptors are part of the schema
program. Their bytes do not start topology or data nodes. The node type that
starts the program determines the class of the following value payload.
Later nodes use the type tag followed by the fields. The first BODY's
fields follow the `Z` terminator of its first-of-type edit sequence; later
BODY nodes start with `00 0c`.

A BODY payload follows `attr u16 BE` and `node_id u32 BE` directly. The first
BODY of an edited type follows the schema edit sequence's `Z` terminator; a
tagged BODY starts after `00 0c` and its optional `ff` byte. There is no
length/index frame between the prefix and the fields.

```
header_refs        u16 references[ schema-defined count ]
resolution_size    f64 BE
resolution_linear  f64 BE
body_links         u16 references[3]
state              u8              ; 1
owner              u16 reference
body_type          u8              ; 1 solid, 2 wire, 3 sheet, 6 general
nominal_state      u8
ownership_fields   schema-defined pointer and index-map fields
```

The header reference count and the placement of the ownership fields come
from the embedded schema. The ownership field sequence contains the shell,
boundary-surface, boundary-curve, boundary-point, region, edge, and vertex
references plus the index-map fields. The region head is selected by a unique
FACE → SHELL → REGION → BODY closure; a fixed ordinal or numeric chain is not
an ownership selector. A header reference count reads a BODY when the
complete field grammar holds at that count: `resolution_size` is in
`[1, 1e6]`, `resolution_linear` is finite and nonzero, `state` is `1`, and
`body_type` is one of the four defined values. A count that is too high reads
reference bytes as `resolution_size`, which gives a value near `1e-302`
outside its range. A count one reference too low can also read a BODY: where
the last header reference has the bytes of the high word of an f64 in
`[1, 1e6]`, `resolution_size` reads in range and `resolution_linear` reads a
subnormal value. When one count reads a BODY, that count is the layout. When
more than one count reads a BODY, the layout is the one count whose
`resolution_linear` magnitude is in `[1e-15, 1e-2]` m. A BODY with no count,
or with several counts and no such single count, is not valid. A `00 0c` tag
offset that no edited schema header frames has two readings: the node after
an `ff` byte that follows the tag, and the node directly after the tag. A
two-word index pointer starts with `ff`, so both readings can hold a BODY.
The BODY of the tag is the reading whose `resolution_linear` magnitude is in
`[1e-15, 1e-2]` m; where both or neither are in that range, it is the reading
after `ff`. A tagged BODY with a `resolution_linear` magnitude outside
`[1e-15, 1e-2]` m is valid only when a SHELL or REGION names its index in the
`body` field and no other BODY holds the same index: neither a BODY that an
edited schema header frames, whatever its magnitude, nor a tagged BODY with a
magnitude in that range.

`resolution_size` and `resolution_linear` are the BODY fields `res_size` and
`res_linear` in metres. `resolution_linear` takes every finite nonzero value.
The part's linear tolerance comes from `resolution_linear` of its bodies, and
its angular tolerance is the Parasolid angular precision
([`parasolid.md`](parasolid.md) §4). A `resolution_linear` that states no
linear precision leaves its body valid and is charged
`body.resolution-invalid`. A body that the decode derives without a BODY
node that reads is charged `body.resolution-unread`.

A SHELL has eight references:

```
[attribute_chain, body, next_shell_in_region, back_face_head,
 edge, vertex, region, front_face_head]
```

The seventh reference is the owning REGION. A FACE has an attribute-chain
reference, an eight-byte tolerance field, five references, and a sense marker:

```
[next_face, previous_face, loop, shell, surface]  sense
```

The fourth FACE reference is the owning SHELL. The tolerance field is a finite
nonnegative big-endian f64 or the stream's eight-byte tolerance sentinel
`c2 bc 92 8f 99 6e 00 00`. A REGION has five references followed by one type
byte:

```
[attribute_chain, body, next_region, previous_region, shell_head]  type
```

The type byte is `S` for a solid region or `V` for a void region. A void region
that owns no face has its boundary in the shell of the neighbouring region, and
transfers no neutral region when its body also has a solid region or a region
that owns a face. Each typed
ownership relation is accepted only when FACE → SHELL → REGION → BODY closes,
the SHELL and REGION links agree, and each BODY region chain has reciprocal
next/previous links terminating in a null-like value. The stored BODY
`body_type` supplies the neutral body kind; attribute-list shape and
geometric connectivity do not.


### 4.2 Stored edge direction

```
bare canonical coedge = same-site coedge with attr == 00 10.refs[0]   (attr > 1; marker 0x2b)
prefixed canonical coedge = the unique same-site coedge with refs[6] == edge-use attr and marker 0x2b
forward-linked loop:  edge.end_vertex   = canonical.vertex_use → 00 12 → 00 1d
other loop:           edge.start_vertex = canonical.vertex_use → 00 12 → 00 1d
```

The bare `00 10.refs[0]` coedge anchors the stored edge direction. A prefixed deltas edge-use has no serialized anchor; its direction is resolved from the unique same-edge forward coedge. Sentinel attributes `0` and `1` do not reference topology records. A non-sentinel bare reference must resolve to a same-edge forward coedge. If the explicit reference is invalid, or the prefixed same-edge forward coedge is absent or non-unique, the edge direction is unresolved.

A loop is forward linked when every coedge of the loop stores a non-null `refs[2]`. Each `refs[2]` of a forward-linked loop names a coedge of the loop whose `refs[3]` names it back; a `refs[2]` that names no such coedge is open item BC-10 in [sldprt-open-items.md](sldprt-open-items.md). The ring of a loop follows `refs[3]` from the loop's first coedge until it returns to that coedge. In a forward-linked loop, a coedge runs from the vertex-use of the previous coedge of its loop to its own `refs[4]` vertex-use. Followed through `refs[2]`, the coedges of a forward-linked loop run counter-clockwise about the face normal: the face is on the left of each coedge, seen from the side the face normal points to.

In a loop that is not forward linked, `refs[3]` names the next coedge, and a coedge runs from its own `refs[4]` vertex-use to the `refs[4]` vertex-use of the next coedge.

The two coedges of an edge with two uses have opposite markers. Coedge markers do not constrain face senses: each bridge marker gives the sense of its own face (§4, §7.1).

### 4.3 Deltas encodings

Deltas streams re-encode records in prefixed/tripled forms (each ref stored as a `[hi][lo][01]` triple) or as `[disc][attr]` adjacency tables; the magic occurs at the family-specific position within the record window.

| Tag                    | Deltas form | Magic    | Anchor                                                                            |
| ---------------------- | ----------- | -------- | --------------------------------------------------------------------------------- |
| `00 0e`                | tripled     | body +9  | ATTRIBUTE-chain head triple before magic; five ref triples then marker after                     |
| `00 0f`                | tripled     | none     | four ref triples at body +6                                                       |
| `00 10`                | prefixed    | body +9  | post-magic cell 2 = curve carrier; direction from unique same-edge forward coedge |
| `00 11`                | tripled     | none     | slot4 vuse, slot5 twin, slot6 edge-use                                            |
| `00 12`                | prefixed    | body +21 | refs-before-magic slot 4 = point attr                                             |
| `00 1d`                | prefixed    | none     | xyz after `[hi][lo][01]*` run                                                     |
| `00 1e/1f/20/32/33/35` | prefixed    | none     | f64 block after `2b`/`2d` marker                                                  |
| `00 86`                | tripled     | none     | five ref triples at body +6, sense byte at body +21, NURBS cell `[hi][lo][00]` at body +22, data cell at body +25 |

Post-magic `00 10` reference cells appear as `[01][hi][lo]` or `[hi][lo][01]` triples. Partition and deltas streams in the same outer block share a site namespace. Prefixed and tripled references encode the same u16 attribute values as bare references.

The post-magic cell order has no discriminator byte. A valid `00 10` interpretation has a zero or a curve-carrier attribute in `refs[3]`; a valid `00 11` interpretation has a loop attribute in `refs[1]`, a same-loop coedge in `refs[3]`, a vertex-use attribute in `refs[4]`, and an edge-use attribute in `refs[6]`. The frame is the unique interpretation that satisfies these reference invariants. If more than one interpretation satisfies them, the record has no selected topology interpretation.

A deltas stream is a Parasolid Deltas transmit (`siemens_nx.md` §4.2) that holds the main-line history of the partition in its site. It holds the current mark's delta, then a PMARK section and a map section for each earlier main-line mark down to the mark after the initial mark, and ends at EOF with the initial mark's PMARK section (`siemens_nx.md` §4.2 "**Delta assignment.**"). The sections of marks off the main line can occur between those of main-line marks. Each delta is a change set. Its **change roster** is a section terminator followed by the delta's map prefix:

```
00 01 00 01  ( attr u16 BE  class u16 BE )*  00 01  terminal:4
```

Roster entries name, by attribute and node class, the nodes that the change into the delta's mark creates. Every entry names a node of the state at that mark. The state at the current mark is the partition, and the replay of `siemens_nx.md` §4.2 "Main-line replay" gives the state at each earlier mark.

A deltas change set can re-create subordinate topology and geometry records under new attributes. Partition records are the base set for one site. A deltas record with an identity already present in the partition does not replace the partition topology, point coordinate, or carrier record. A deltas record with an absent identity fills that missing subordinate record. A deltas stream can hold several saved versions of one identity: versions with equal data fill the record once, and versions with differing data leave the identity unresolved.

Partition topology is the base set for one site. Typed BODY, SHELL, REGION,
and FACE nodes are combined before body membership is validated. A deltas
node with an identity present in the partition does not replace the partition
node. When the partition bridge table is nonempty, a deltas bridge with an
absent identity is retained only when its FACE transmit index is
named by the validated typed FACE set. Without valid typed ownership, no
deltas bridge is added to a nonempty partition bridge table.

A terminated partition with zero nodes is empty at the current mark when its
first backward delta contains only restored nodes or has no content. Those
nodes belong to the preceding state. For other partitions, an empty bridge
table adopts all deltas bridges when valid typed ownership is absent. With valid typed ownership, it adopts only deltas bridges
selected by FACE transmit index. This adoption fills an empty
table; it does not replace a partition face. In every branch, missing loop,
edge-use, coedge, vertex-use, and point identities are filled from deltas.
Existing partition point coordinates remain unchanged.

A compact FACE bridge and a change-roster cell contain no old-face-to-new-face
relation. A different bridge identity does not select a partition face for
replacement. Sequence equality, attribute-chain changes, reference overlap, geometry,
record order, and roster adjacency do not establish partition-face replacement.

The FACE `attributes_groups` pointer names the head of its ATTRIBUTE chain.
An ATTRIBUTE names its owning FACE through its first pointer slot. The head
is metadata identity; it does not select a FACE, assign it to a BODY, or
identify another FACE use. Each FACE transmit index supplies a distinct face
identity. A LOOP belongs to the FACE named by its owning-FACE pointer.

## 5. Entity records and face families

Top-level entity families include `00 4f` KEY nodes, `00 50` ATTRIB_DEF nodes,
`00 51` ATTRIBUTE nodes, `00 52` INT_VALUES nodes, `00 53` REAL_VALUES
nodes, and `00 54` CHAR_VALUES nodes.

ATTRIBUTE and value-array indices use the node pointer encoding of §4. The offsets below describe short pointers.

A `00 51` header is
`flags u32 BE`, `attr u16 BE`, `seq u32 BE`, and `disc u16 BE`.

Every node id and pointer in these records — a bare ATTRIBUTE's `attr`, `disc`
and slots, a KEY, ATTRIB_DEF or INT_VALUES node id, and a REAL_VALUES `attr` —
takes the variable-width pointer form of §4: past `0x7fff` it is 4 bytes, and
each wide field moves the fields after it by two bytes. The counts, `seq` and
the values keep their widths, so the u16 offsets in this section hold only
while every pointer is at most `0x7fff`. A REAL_VALUES record can carry a 4-byte `attr` (`00 53 00 00 00 03 bc bf 00 01`,
attr 49 984), following an ATTRIBUTE whose last slots are wide. The
prefixed (deltas) ATTRIBUTE keeps its fixed header cells and `[01][hi][lo]`
slots.

The low byte `flo` of `flags` is the ATTRIBUTE value count. In a bare
ATTRIBUTE, the five pointer slots precede the `flo` value slots, so the
complete slot count is `5 + flo`. A bare ATTRIBUTE is framed only when
`1 <= flo <= 0x20`; `00 51` and `00 52` byte values inside its slots are
data. An optional `ff` byte occurs between the first `00 51` type tag and
the first-of-type fields when the base schema fields are unchanged. A
prefixed ATTRIBUTE carries `[01][hi][lo]` slots followed by a zero
terminator.

The header fields have these meanings:

- `attr` is the file-local transmit index.
- `seq` is the XT node id.
- `disc` is the file-local pointer to the ATTRIBUTE's `ATTRIB_DEF` node.
  It is not a class, layout, or body discriminator.
- The slots are
  `[owner, previous, next, next_of_type, previous_of_type, value...]`.
  The first slot names the owner node; the next two walk that owner's
  ATTRIBUTE list; the last two walk the list for one definition.

A stream declares named attribute families through KEY and ATTRIB_DEF nodes.
A `00 4f` KEY node carries a big-endian u32 byte length, a transmit index in
the pointer form of §4, and that many printable ASCII bytes. A `00 54` CHAR_VALUES node carries the
same u32 byte length and u16 transmit index, followed by that many bytes. No
record starts inside the length, index or text of either node. The
ATTRIB_DEF `identifier` pointer selects that KEY in the same stream.
Adjacency does not bind a name to a definition. The instance's `disc`
resolves to the definition by transmit index. Low-index system definitions
can have no KEY name. Conflicting KEY names or definition identities do not
supply a named family.

A definition is named by its `identifier`; one whose `identifier` names no
framed KEY takes the KEY immediately before it. The KEY need not follow its
definition: `HK 0810-2RS` stores `DEF 15 (identifier 18)`, `DEF 17`,
`KEY 18 SDL/TYSA_COLOUR`, `DEF 19`, so the record after a KEY is the next
definition but one.

An unchanged base-schema ATTRIB_DEF with short references has a 38-byte body prefix.
The prefix follows the `00 50` tag and its optional first-of-type `ff` byte.
field_count is the number of trailing field-type bytes.
node_index identifies the definition.
next_definition links the definition chain.
identifier names the KEY containing the family name.
type_id is the native numeric attribute type.
actions contains eight event-action bytes.
field_names is the field-name reference.
legal_owners contains fourteen Boolean owner-class fields.
node_index, next_definition, identifier and field_names are pointers (§4):
each wide one moves the fields after it by two bytes.
An embedded schema edit of ATTRIB_DEF can declare another `legal_owners`
extent, such as sixteen; the field-type bytes then start after that extent.
The complete record includes every declared field-type byte. Field codes
`1`, `2`, `3`, and `5` denote integer, real, character, and vector fields.
The family name does not determine the field types.

An ATTRIBUTE with short references has a 22-byte prefix. Offsets begin after
the `00 51` tag and its optional unchanged-schema `ff` marker. The value count is u32 BE at `+0`; the transmit index is u16 BE at `+4`; the sequence is u32 BE at `+6`; and the definition pointer is u16 BE at `+10`. Five u16 BE
references follow: owner at `+12`, previous at `+14`, next at `+16`,
next_of_type at `+18`, and previous_of_type at `+20`. The schema-ordered value
references start at `+22`. The supported short-reference form has one value
reference per definition field and a value count equal to that field count.
An extended reference does not use these short-reference offsets.

The `FACE_ID_2001` definition has field codes `[9, 9, 1, 1]`.
Its first integer field supplies the persistent face list. The
`LAST_BODY_MODIFYING_FEATURE_ID` definition has field codes `[9, 1]`.
Its integer field supplies the last modifying feature source identifier.
An owner-chain reference or pointer field does not supply either integer
payload. A different field schema does not select these consumers.

A `00 51` ATTRIBUTE instance whose `seq` is below `0x1_0000` (the zero u16 at
body +6 with narrow pointers) carries its definition node id in `disc` and its
owner attribute in its first slot; its remaining slots follow. A `00 52` INT_VALUES node carries a
big-endian u32 count, a u16 node id, and that many big-endian u32 values.
Names, definitions, lists, and instances must fit their node framing. A
definition or list identity with conflicting payloads is not selected. The
supported named attribute families include `FACE_ID_2001`,
`LAST_BODY_MODIFYING_FEATURE_ID`, and `SDL/TYSA_COLOUR`; their consumers use
the definition name and the owner relation. An `SDL/TYSA_COLOUR` instance
whose final value slot is null-like frames the inline `00 53` color record at
the exact node boundary. A non-null final value slot names the linked color
through the same owner-local reference roster. In a bare stream it also names
the `00 53` node of that id wherever the stream frames it: the color need not
follow its ATTRIBUTE, and a stream can place every color away from it, while
each color is named by exactly one ATTRIBUTE's value slot. A node id framed with two different RGB
values names no color. The prefixed (deltas) form carries versions of a node
and keeps the owner-local roster only. An unnamed system definition uses the
same structural forms when its color record is valid; no numeric definition
id selects that family.

The FACE `attributes_groups` pointer joins the FACE to its ATTRIBUTE-chain
head. Each ATTRIBUTE owner pointer joins that ATTRIBUTE to its owning FACE.
The ATTRIBUTE-chain head does not supply the FACE identity. Typed FACE
ownership remains the face-to-shell relation in §4.

A face-color record is an inline child of a framed `00 53` link record:

```
00 53
[ff]?
flags      u32 BE       ; low byte = 3
attr       u16 BE       ; color identity within the site
red        f64 BE       ; finite, 0.0 through 1.0
green      f64 BE       ; finite, 0.0 through 1.0
blue       f64 BE       ; finite, 0.0 through 1.0
```

The first color record begins at the exact end of the preceding `00 51`
bare slot frame or prefixed terminated slot frame, or anywhere a bare
ATTRIBUTE's value slot names it (above). With a narrow `attr` its length is 32 bytes
without `ff` and 33 bytes with `ff`. Its exact end can frame another
`00 53`; one link can therefore own a contiguous color-record run. A color
in a bare stream is on the node its ATTRIBUTE's owner slot names, and binds
only when that node is a framed FACE the decode emits and the current link
version is unique; an owner that is an edge or a body binds no face color. A deltas ATTRIBUTE absent
from the partition is superseded history, so a deltas color's owner slot is
not read: a face can have a partition attribute chain with
no color and a deltas version of that chain with one, and the partition can hold
ATTRIBUTEs newer than every deltas color. An ATTRIBUTE with no owner slot read
binds the face whose bridge owner field names it. A face can own several color
ATTRIBUTEs, because a partition and its deltas store different ATTRIBUTE nodes
for one face; the one with the greatest `seq` is current. Equal current colors on one face bind it
once. Two current colors that differ on one face (at equal `seq`), conflicting
current records for one face, or conflicting RGB values for one color
attribute, select no color binding. A framed FACE (a compact bridge or a typed
FACE record) that the decode does not emit, and whose current color is
therefore not transferred, is the loss `appearance.face-color-not-transferred`,
counted once per face.

A color's `attr` is local to its stream. A stream's identities are qualified
by its site; a color's identity is qualified the same way, so two streams'
colors with one `attr` stay distinct.

Partition and deltas ATTRIBUTE records share the site namespace. A current
record is the one with the greatest sequence; a deltas record wins an
equal-sequence tie. A deltas record with an identity absent from the
partition adds that identity.

`FACE_ID_2001` instances hang on face bridge records and reference one
integer list of four through seven values whose value 3 is zero. A four-word
form `[36, source, timestamp, 0]` identifies a feature-scoped set of current
FACE owners. It has no feature-local face selector and cannot select one
face when multiple owners carry it. Local-bearing forms have five through
seven values. Value 2 is the producer timestamp. Value 1 is
the native object id of the history feature that produced the face and value
4 is that producer's feature-local face identity. Values 5 through the end
are optional signed path fields; a field with bit pattern `0xffffffff` is
written as decimal `-1`. The complete persistent identity is value 1,
value 4, and this ordered optional tail. Equality includes the tail length
and every field in order. An empty tail differs from a tail containing zero.
A complete reference selects a face only when its complete identity has one
distinct current target.

The list is a chain of *hops*; value 0 is the first hop's class, and the
feature-local identity and path fields above are that class's fields. Each hop
is `[class, producer, timestamp, 0, class fields...]`: the class is the code of
a `mo*SurfIdRep_c` identity class, the producer and timestamp name the feature
that made the face, and a wrapping class is followed, after its own fields, by
the hop it wraps. The codes join to their classes through DisplayFace strings
(§8), whose `<class>,<producer>,<fields>` sequence equals a list's hop
sequence, and through the hops a consuming feature's face reference stores
(§2). A one-hop list is four to seven values:

| Code | Class | Fields | Design name (CADIR §5.7) |
|---:|---|---|---|
| 74 | `moFromSktEntSurfIdRep_c` | the face's local identifier | `Generated`, role `Side`, `index` the local identifier when the sketch generator is unresolved |
| 83 | `moFromSktEnt3IntSurfIdRep_c` | the face's local identifier, two integers | `Generated`, role `Side`; unresolved generators use the local identifier as `index`; equal local identifiers share one name |
| 40 | `moEndFaceSurfIdRep_c` | end (0 start, 1 end), region | `Generated`, role `Start` or `End`, `index` the region |
| 81 | `moEndFace3IntSurfIdRep_c` | end, region, 0 | as code 40 |
| 72 | `moFilletSurfIdRep_c` | ordinal, 1 to the blend face count | `Blend`, `index` the ordinal |
| 36 | `moSurfaceIdRep_c` | none: the feature's set of faces | `Generated`, no role |
| 49 | `moWzdHoleSurfIdRep_c` | two integers | `Generated`, role `Other("sldprt:49")` |
| 46 | `moSweepSideSurfIdRep_c` | two integers | role `Other("sldprt:46")` |
| 77 | `moSimpleSurfIdRep_c` | one integer | role `Other("sldprt:77")` |
| 78 | `moThinOffsetSurfIdRep_c` | one integer | role `Other("sldprt:78")` |

A code-83 list stores the local identifier and two further integers. Two lists
can store one local identifier and differ in those integers, for example
`[83,45,0,0,5,0,1]` and `[83,45,0,0,5,1,1]`. The file does not state which
role the two integers play, so the decoder derives no index from them: such
faces share one name, and a pick tells them apart by its resolved entities.

Code 72 names fillet and chamfer faces alike; which edge takes which ordinal is
not known. A cap's region is nonzero on each cap of an end with several
regions, and mostly 0 on the one cap of an end with one; the rule that assigns
it is not known. Some code-81 caps carry 1 as their third field; what it states
is not known, and such a cap is `Other("sldprt:81")`. The producer and the
timestamp are allocations: they stay in the native name. The side-face field is a local identifier. A unique profile-line join supplies
the generating sketch entity; otherwise the local identifier supplies the index.

The local identifier of a side face of a feature that extrudes a closed polygon
of lines joins to the profile line that sweeps it through the profile's 92-byte
line records (§2). In the contour-ordered form, the
line of each record shares a corner with the line of the next record, and the
order can run in either rotational direction. In a line record whose u32 at
marker +80 is zero, the u32 at marker +84 is the local identifier of the side
face that the next line record sweeps. A u32 `1` at +84 with a nonzero,
non-null identity at +88 is also the direct-form selector of the §2
current-prefix direct profile line: it names side face 1 where 1 is one of the
feature's side-class identifiers and no other +84 value of the profile is 1,
and names no side face otherwise. In a centre rectangle whose second record
stores `1` this way, a fillet path that lists faces 1 and 4 rounds the corner
of the third and fourth lines. A record of a
construction line is not a line of the polygon. The last line record whose u32
at +80 is zero stores zero at +84.
The first line record sweeps the one side identifier among the feature's
side-class generated-surface identities that no +84 value of the profile
names. The identifiers are not in record order, they can start above 1, and
each piece of a side face that a later feature cuts keeps its identifier. A
line after a record whose u32 at +80 is nonzero is not named by the profile.

An inline surface identity and a later one-cell identity with the same type
prefix, feature source, local identifier and component signature bind that
cell to the inline identity's declared class. When these joins leave one cell
and one end-face class without an inline identity, the decoder assigns that
cell to the end-face class (`feature.surface-class-cell-assumed`).

A complete object-linked line list also joins side identifiers to profile
lines in creation order. Each line's identity word names the next line's
object index; the terminal line has a zero identity word and the zero-tail
profile-curve form. The object indices are distinct and nonzero. The lines
form one closed polygon, with one continuation at each corner. For this list,
the side word names the next record's side face. Side identifier 1 is never
stored as a side word, because a +84 value of 1 with a nonzero +88 is the
direct-form selector. Every record has zero line state. The terminal side word
is zero, and the first record takes the one remaining side identifier, 1. All
side identifiers must resolve exactly once.

A component path of an edge selection lists the two faces beside the edge, then
the faces at the edge's two ends. Each entry carries an instance cell and a
local identifier equal to those of a generated-surface identity of the feature
that holds the terminal component. An entry that names a side face carries its
local identifier, so the rule above joins it to its profile line. The two end
faces of an extrusion carry the local identifiers 0 (start) and 1 (end) in the
end-face class. A path of an edge along a side face between the two end faces
lists the two side faces, then the end-face entries 1 and 0. A path of an edge
on the end face with local identifier 1 lists that face, the side face beside
the edge, then the two side faces at the edge's ends.
A side-face name carries its sketch-entity generator when the profile join
resolves it. Otherwise its index carries the local side-face identifier.
An unresolved blend generator loss names the selection and the zero-based
component position. It identifies a side face without a unique sketch
generator, an unresolved face class or local identifier, or an incomplete
four-face path. An unresolved surface-class table or terminal producer
source is reported at selection scope.

An entry's instance cell is the tag of its class in the feature-input stream.
The classes of this family that the stream declares take, in stream order, the
cells that its identities carry, in ascending order. A class takes its cell in
its turn also where the stream holds no first identity of the class inline
after the declaration: a part whose end-face class is declared before its
side-face class and holds no inline end-face identity pairs the lower cell with
the end faces.
Wrapping classes are `moLPatternSurfIdRep_c` (57: two instance indices),
`moCirPatternSurfIdRep2_c` (124: instance, 0), `moCurvePatternSurfIdRep_c` (54:
instance, 0), `moMirPatternSurfIdRep_c` (59: none), `moMirPatternSurfIdRep2_c`
(132: one integer), `moCopySurfIdRep_c` (53: the copy's step for a Move/Copy
Body), `moShellSurfIdRep_c` (65: none), and the derived, indirect and punch
classes (55, 56, 96: one integer each). A wrapped list is longer than seven
values. Every other code is a role whose meaning is not known,
`Other("sldprt:<code>")`. A face can carry several `FACE_ID_2001` lists where
faces merged, and the pieces of a split face carry equal lists.

A single-face component selection that supplies only the source and local
identity selects a face only when that pair has one distinct current target.
Document, configuration, and mirror-plane selections use this rule. Earlier
component-path entries do not supply an implicit persistent-identity tail.
A generated-hole surface reference instead names all current faces with its
source and local identity. Cylinder type and bore radius restrict that set;
coincident axes coalesce. A feature whose produced faces survive is a
producer of every body owning one of them.

`ATOM_ID_2001` has definition field codes `[9, 1]`. Its first integer field
carries one nonzero body identity scalar. The scalar and its complete current
BODY owner relation establish body identity; face identity uses `FACE_ID_2001`.

`SWEntUnchanged` has definition field codes `[1]`. Its integer field names one
`00 52` INT_VALUES node with one u32, the face key `K` of its FACE owner (§8).
Zero, `0xffffffff`, and a different field schema supply no key.

`LAST_BODY_MODIFYING_FEATURE_ID` instances hang on BODY attributes and
resolve one `00 52` integer-list payload containing one native feature source
identifier. The source identifier selects the Keywords modeling-feature
record with the same `id`. A history ordinal does not select this record.
The body attribute names `sldprt:brep:body#<attr>`. Zero, `0xffffffff`, a
missing or non-scalar value, and a conflicting or ambiguous source identity
leave the body-history relation unresolved. A resolved relation adds that
body to the named feature's output bodies without fabricating a body or
replacing an explicit body scope.

The VERTEX owner is a non-null `SHELL_OR_BODY` reference: BODY for a non-acorn vertex, SHELL for an acorn vertex. Its FIN reference may be null. EDGE ownership uses the same union: BODY for a non-wire edge and SHELL for a wire edge. An owner transmit index is admitted when exactly one typed ownership class claims it. VERTEX tolerance is a double; the null-double sentinel (`-3.14158e13`) denotes an accurate vertex with tolerance half the modeller linear resolution.

An INT_VALUES node has a six-byte prefix in the short-index form: its element count is u32 BE at body +0
and its transmit index is u16 BE at body +4. Exactly that many u32 BE values
follow at body +6. The count determines the complete payload extent; values
that contain node-tag byte patterns remain integer data. The extent ends at
the end of the stream or at the zero byte that begins the next node's tag. A
`00 52` pair whose stated extent ends anywhere else lies inside another
record's fields and frames no INT_VALUES node.

A `00 52` pair can be a pointer to node 82 followed by a null pointer. The null
pointer then reads as the high u16 of the count. A `00 52` pair whose count is
`0x10000` or more and whose extent holds the null-real sentinel is this pointer
pair and frames no INT_VALUES node.

## 6. Body records

Body membership is the typed XT ownership graph. The `00 0c` BODY node
supplies the body identity, the stored `body_type`, the shell head, and the
region-chain head. Each `00 0e` FACE node supplies its owning shell in
`refs[3]`. Each `00 0d` SHELL supplies its owning REGION in `refs[6]`, and
each `00 13` REGION supplies its owning BODY in `refs[1]`.

A face belongs to a body only when this closure is complete:

```
FACE.refs[3] → SHELL.refs[6] → REGION.refs[1] → BODY
```

The BODY region-chain head is the attribute of its first REGION, whose
`previous_region` is null-like; a null-like head names no REGION. Follow
`next_region` and require the following REGION's `previous_region` to equal
the current REGION. The
chain ends at a null-like value and may not repeat an attribute. A SHELL's
region and body links must agree with the REGION closure. A shell with a
non-null-like body reference must name that same BODY; a null-like shell body
reference is valid for a void-region shell.

The first REGION of a BODY is the infinite void. A manifold solid boundary FACE names its solid shell in the back-side links and its void shell in the front-side links. Reciprocal face chains pair the shells on the two sides of each boundary. If the FACE has a null front-shell cell, a unique complete front chain supplies its owner when the corresponding back chain names the same faces. A boundary paired to the infinite void is the exterior of its solid REGION. In a tree rooted at the infinite void, the shell toward the root bounds the exterior and the shells toward finite void regions bound cavities. The same rule applies to a general BODY with a complete manifold region graph.

The BODY `body_type` byte is the body kind: `1` solid, `2` wire, `3` sheet,
and `6` general. The kind is not inferred from an ATTRIBUTE list, a chain
shape, a region disc, shell position, face count, or geometric connectivity.
A typed graph with a duplicate node identity, an unknown body type, an invalid
pointer, or an incomplete reciprocal closure selects no body relation for
the affected graph.

Partition and deltas streams share the typed node identity space for one
site. Partition nodes are authoritative for an identity present in both
streams. A deltas typed node with an identity absent from the partition
enters the typed graph when a partition typed node references it, directly
or through other entered deltas nodes; the other deltas typed nodes are
historical versions. Typed graph validation runs after the streams are
combined, so a subordinate node can complete a closure without replacing an
existing partition node.

A cylindrical face spanning a complete angular period stores two loops. Each
loop contains one coedge whose edge is closed and whose carrier is a circle
coaxial with the cylinder. The stored topology omits the longitudinal seam.
A circle vertex is fixed when the file stores its point or another edge also
ends at it. A hole circle that touches a straight edge of its face shares the
touching vertex with that edge. A fixed vertex keeps its position. The seam's
endpoints are the two circle points `center - ref_direction * radius`, where
`ref_direction` is the cylinder carrier's reference direction. When a fixed
vertex lies off its circle point by more than the linear resolution, the seam
is the cylinder ruling through that vertex, and its endpoints are the two
circle points on that ruling. Each vertex that is not fixed moves to its
endpoint. When a fixed vertex lies off its endpoint by more than the linear
resolution, the neutral topology keeps the two loops and adds no seam. The
neutral topology joins the seam endpoints
with one line edge, inserts two oppositely oriented radial coedges for that
edge, and combines the two circular coedges and two seam coedges into one
loop.

## 7. Geometry carriers

A `FACE.surface` pointer names one stream-local XT node index. The target node type selects its surface family. Analytic, B-surface, offset, rolling-ball, swept, and spun surfaces do not have separate index namespaces or a family-precedence rule. Conflicting complete node types at one index do not define a unique typed surface.

All length fields are metres. Directions, normals, axes, reference directions, knots, and weights are dimensionless.

### 7.1 Compact analytic records

Stream-scope support-geometry carriers encoding untrimmed surface/curve placement. Generic layout:

```
00 TT  [ff]?  attr u16 BE  ordinal u32 BE  refs u16 BE[5]  marker u8 (0x2b|0x2d)  values f64 BE[n]
```

The partition form uses the five adjacent u16 references shown above; its marker is at `hdr + 16`, where `hdr` is the attr offset after `00 TT` and the optional `ff`. The attr and the references are pointers (§4): past `0x7fff` each takes the 4-byte form, and the marker moves two bytes later for each one. A deltas compact analytic record uses five `[hi][lo][01]` reference triples instead:

```
00 TT [ff]? attr u16 BE ordinal u32 BE refs [hi][lo][01][5] marker u8 (0x2b|0x2d) values f64 BE[n]
```

Its marker is at `hdr + 21`, and the values begin one byte after the marker in both forms. The five triple terminators are `01`. All scalar payload values are finite; the format imposes no coordinate-magnitude cutoff. A carrier is selected only when exactly one of the two framings satisfies these byte invariants and the analytic geometry invariants below.

| Tag     | Kind     | f64 count | Payload                                                                  |
| ------- | -------- | --------: | ------------------------------------------------------------------------ |
| `00 1e` | line     |         6 | point xyz, direction xyz                                                 |
| `00 1f` | circle   |        10 | center xyz, axis xyz, refdir xyz, radius                                 |
| `00 20` | ellipse  |        11 | center xyz, axis xyz, refdir xyz, major r, minor r                       |
| `00 32` | plane    |         9 | origin xyz, normal xyz, refdir xyz                                       |
| `00 33` | cylinder |        10 | origin xyz, axis xyz, radius, refdir xyz                                 |
| `00 34` | cone     |        12 | origin xyz, axis xyz, radius, sin half-angle, cos half-angle, refdir xyz |
| `00 35` | sphere   |        10 | center xyz, radius, axis xyz, refdir xyz                                 |
| `00 36` | torus    |        11 | center xyz, axis xyz, major r, minor r, refdir xyz                       |

The line direction is unit length. Every axis, normal, and reference direction is unit length; each axis or normal is orthogonal to its paired reference direction. Each cone field `sin` and `cos` is in the open interval (0, 1), and `|sin² + cos² − 1| ≤ 1e-9`. The half-angle is `atan2(sin, cos)`. A torus major radius is nonzero and its minor radius is positive. A negative major radius reverses the native surface parameter frame; neutral geometry uses its absolute magnitude and reverses the face sense. The minor radius can equal or exceed the major-radius magnitude (a spindle torus).

Tags `00 43` and `00 44` use the same compact header. The orientation marker is followed by a nonzero profile-curve attribute in the pointer form (§4). Tag `00 43` then stores a unit translation direction as three f64 values. It defines the ruled surface `R(u,v) = C(u) + v·D`, where `C` is the selected profile curve and `D` is the stored direction. Tag `00 44` instead stores an axis point and unit axis direction as six f64 values, then the two points at which the profile meets the axis as six f64 values and the profile's parameter at each as two more, low parameter first, then a unit direction square to the axis as three f64 values and one more f64. Each meeting is stored or absent on its own: an absent one holds the absent-value sentinel `-3.14158e13` in its point and its parameter, a profile that does not meet the axis holds it in all eight, and a line or B-curve profile that meets the axis at one end stores that end only. The record defines the surface obtained by revolving `C` through `2π` about that axis; the two parameters, when both are stored, are the ends of the part of `C` between its meetings with the axis. The profile-intersection prefix uses the `spun_surface_profile` layout. The orientation marker is `0x2b` on a spun record and is not read. A circle or ellipse profile is an exact rational quadratic curve, whole or over its stored interval (below); a NURBS profile retains its degree, knots, poles, weights, and closure in the surface profile direction.

A `00 44` record whose profile is a circle about a point of the axis, in a plane containing the axis, and whose two stored parameters are half a turn apart with the first on the axis, is a sphere: its centre and radius are the circle's and its polar axis is the spin axis. Revolving the whole circle would cover that sphere twice, with the surface normal (profile tangent × direction of revolution, `A × (C - Z)`) pointing out of the sphere on one covering and into it on the other; the stored interval names the covering the record means. The sphere's zero azimuth is the direction of the profile at the middle of the interval, taken square to the axis, and the face sense is reversed against the sphere's outward normal when the normal there points into the sphere. A circle whose centre is more than 1e-9 of its radius off the axis is not this case, and neither is a record that does not store both parameters, or whose parameters differ from half a turn by more than 1e-9, or whose first parameter is more than 1e-9 rad off the axis; a circle that starts on the axis has the axis in its plane. For any other circle or ellipse profile, a stored interval applies when both parameters are stored, finite, increasing, and span at most one turn (`2π` radians) within a tolerance of `1e-9` radians. Otherwise the whole profile is revolved. An applied interval defines the conic from the low parameter to the high one in its own direction, an exact rational quadratic arc cut into equal spans of at most a quarter turn. An ellipse about one of its own axes is then a spheroid covered once, with the surface normal on one side throughout; the whole ellipse revolved would cover it twice. For a NURBS profile the stored interval is read and not applied: the whole profile is revolved.

Surface support for an intersection curve or a spline-on-surface edge uses the same bridge-referenced carrier grammar. The bridge's `refs[4]` selects the ordinary compact analytic or B-spline surface carrier; neither relation introduces a separate surface-record family. The relation describes the edge curve and its pcurve, not a replacement surface carrier.

Compact records omit trim intervals, loop membership, and vertex points. Typed topology records contain those relations.

The marker of a compact line, circle, or ellipse gives the direction of a stored edge on that curve relative to the curve parameter. The stored edge direction is the direction of its canonical forward coedge. When that coedge, or for a boundary dummy its partner, is in a forward-linked loop (§4.2), marker `0x2b` means that the stored edge runs in the direction of increasing curve parameter and marker `0x2d` means that the stored edge runs against it. When it is in a loop that is not forward linked, the two markers have the opposite meanings. The neutral edge runs in the direction of increasing curve parameter. When the stored edge runs against the curve parameter, the neutral edge reverses its canonical vertices and every incident coedge sense. A bounded-curve wrapper range (§7.2) sets the direction of its edge instead of the marker.

The orientation marker of a compact surface record (`00 32` through `00 36`) orients the surface normal against the natural normal `∂u × ∂v` of the neutral surface: `0x2b` keeps it and `0x2d` reverses it. The neutral face sense composes three reversals: a `0x2d` bridge marker (§4), a `0x2d` surface marker, and a negative torus major radius. Each one reverses the face sense once. The surface marker reverses the face sense when every loop of the face is forward linked (§4.2), and on a FACE that stores no loop. A FACE whose `refs[2]` is null stores no loop. A FACE with a null loop pointer on a sphere or torus covers the whole surface when its transmit identity has no framed compact topology FACE with a non-null loop pointer. The same condition makes a null-loop FACE on a NURBS surface periodic in both parameters cover its complete parameter domain. A loop-bearing compact FACE supplies the surface and loops for a shared transmit identity; the null-loop typed FACE supplies ownership. These FACE records carry their surface and shell references.

### 7.2 B-spline and list carriers

A bridge's `refs[4]` can point to a `00 7c` **surface-use wrapper** (a first-class carrier for list/NURBS surfaces) instead of a compact analytic surface. Ownership check: `00 7c.refs[1] == owning 00 0e bridge attr`. The wrapper's `child0` → `00 7e` **surface descriptor**. After the optional marker, the descriptor body is 42 bytes. Offsets below are relative to the descriptor attribute (`+0`): `+0` is the descriptor attribute (`u16`); `+2` is the `u_periodic` logical byte; `+3` is the `v_periodic` logical byte; `+4` and `+6` are `u_degree` and `v_degree` (`u16`); `+8` and `+12` are `u_pole_count` and `v_pole_count` (`u32`); `+16` and `+17` are the `u_knot_type` and `v_knot_type` bytes; `+18` and `+22` are `u_distinct_knot_count` and `v_distinct_knot_count` (`u32`); `+26` is the `rational` logical byte; `+27` is the `u_closed` logical byte and `+28` is the `v_closed` logical byte; `+29` is the `surface_form` byte; `+30` is `vertex_dim` (`u16`); and `+32..+41` are the five terminal u16 BE refs `[control_grid, u_mult, v_mult, u_knot, v_knot]`. The wrapper attribute, its `child0` and `child1`, the descriptor attribute and its five references are pointers (§4); each wide one moves the fields after it by two bytes. Logical bytes are `0` or `1`. `vertex_dim` is `3` for non-rational control data and `4` for rational homogeneous control data, matching `rational`. `u_pole_count` and `v_pole_count` exceed their degrees. The referenced control array has `u_pole_count * v_pole_count * vertex_dim` values. Each multiplicity sum is `pole_count + degree + 1`, and each unique-knot array has its declared distinct count. A knot array can contain trailing physical entries after the descriptor's distinct-knot count when every matching trailing multiplicity is zero. Those entries contribute no knots, and their f64 bits are ignored. The wrapper's sense byte `+` selects the parametric normal `normalize(Pu × Pv)`, and `-` selects its negative; the point parameterization is the same for both. `child1` → `00 7d` **scale node** (for a curved surface, a diagonal parameter-space scale; both `1.0` = identity).

B-spline **array records** are reached by attr reference, not inline:

```
00 2d  marker [ff?]  value_count u32 BE  attr u16 BE  f64[value_count] BE   ; poles / homogeneous control grid
00 7f  marker [ff?]  count       u32 BE  attr u16 BE  u16[count]  BE        ; knot multiplicities
00 80  marker [ff?]  count       u32 BE  attr u16 BE  f64[count]  BE        ; unique knot values
00 count:u8 attr u16 BE values[count]                                      ; compact referenced array
```

The `attr` of each array record is a pointer (§4): past `0x7fff` it takes the 4-byte form, and the values follow it.

The compact form has a nonzero count. A compact array does not start inside a framed descriptor: a quotient word `00 0q` followed by a reference there is part of the descriptor's references (§4). The descriptor reference role selects its element width: control-grid and unique-knot references select f64 BE values, and multiplicity references select u16 BE values. A compact control array count equals `u_pole_count * v_pole_count * vertex_dim`. A compact knot and multiplicity pair has one common physical count at least as large as the declared distinct-knot count. Multiplicities inside the declared prefix are nonzero, and every trailing multiplicity is zero.

For rational arrays (`dimension == 4`) `00 2d` and compact control arrays store `[x*w, y*w, z*w, w]` per pole, and every weight `w` is positive. Surface control grids use native index `u*n_v + v`. A trailing zero-multiplicity array entry is not part of the knot vector; its paired f64 slot is physically present but ignored.

Curve carriers: an edge's `00 10.refs[3]` can point to a `00 86` B-spline/list curve carrier, whose body references a `00 88` **curve descriptor** (attr, degree, control_count, dimension, knot_count, subtype, flags, then control/multiplicity/knot array attrs). The descriptor attr and the three array attrs are pointers (§4). Among the flags, body +15 is the `periodic` logical and body +17 the `rational` logical. The multiplicity and knot arrays hold at least `knot_count` entries. The multiplicities in that prefix are nonzero and sum to `control_count + degree + 1`; every trailing multiplicity is zero. A `00 86` carrier has the [`parasolid_b_curve_short`](../layouts/sldprt.md#parasolid_b_curve_short) layout (§2): its NURBS pointer, after the sense byte, names the descriptor. A wide pointer shifts the later fields (§4), and a tripled carrier stores its pointers in cells (§4.3). Adjacent `00 87`/`00 b8`/`00 a3` are 3D prolog/wrapper records, not 2D UV pcurves.

An edge's support curve can instead point to a `00 85` **bounded-curve wrapper**. The header stores the transmit index, a u32 node ID, five node pointers and the orientation marker. The header pointers and source-curve index use the node pointer encoding of §4. After the header, the wrapper stores the source curve attr, start xyz, end xyz, and the source parameter interval as eight f64 BE values. The optional `ff` byte after the tag shifts the compact header by one byte. The stored endpoint coordinates are the referenced source curve at the two interval parameters to within the linear resolution, `1e-8` m (`1e-5` mm), and a wrapper whose two ends each lie within that distance of the source retains the source curve's geometry and bounds its use. A wrapper whose source is a surface-intersection carrier follows the rule in §7.3 instead.

A bounded wrapper whose endpoint evaluations match its vertices has its two source parameters as the edge's parameter range. A line source stores signed distance parameters in metres along its unit direction. The neutral line uses millimetres and multiplies these parameters by 1000. Other analytic parameters and NURBS parameters retain their stored values, except that a circle or ellipse interval may be stored on any equivalent angular branch, such as `[-1.47, 0]` for an arc ending at the seam from below; the neutral interval moves by whole turns to start within `[0, 2π)`. The wrapper interval follows source-curve orientation. The neutral interval is ascending. An end matches a vertex when it lies within that vertex's bound: the linear resolution, or the vertex's stored tolerance when it is a tolerant vertex (§7.6) and stores more. When the endpoint evaluations match the edge's ordered vertices in the opposite order, the neutral edge reverses its canonical vertices and every incident coedge sense; an edge shorter than its vertices' bounds matches both ways and takes the order whose worse end is nearer, and a closed edge, whose one vertex matches both ways equally, keeps its stored order.

An edge whose support curve is a compact circle or ellipse record without a bounded wrapper obtains its range from its vertex positions and the record's orientation marker. `θ(p)` is the carrier angle of position `p`: the angle from the reference direction toward `axis × reference`, after the two in-plane coordinates are divided by the major and minor radii. The marker is the sense of the curve against its edge: traversed from its stored start vertex to its stored end vertex, the edge runs in the positive carrier direction for marker `0x2b` and in the negative carrier direction for marker `0x2d`. Marker `0x2b` gives the range `[θ(start), θ(start) + ((θ(end) − θ(start)) mod 2π)]`, and the neutral edge keeps the stored vertex order. Marker `0x2d` gives the range `[θ(end), θ(end) + ((θ(start) − θ(end)) mod 2π)]`, and the neutral edge reverses its canonical vertices and every incident coedge sense. When the edge's canonical coedge, or for a boundary dummy its partner, is in a loop that is not forward linked (§4.2), the two markers exchange these meanings. A closed edge spans `[θ(v), θ(v) + 2π]` from its vertex `v`; for a closed circle with sentinel vertex uses, `v` is its derived vertex, which is the seam endpoint on a complete cylindrical face (§5). The marker selects the direction of a closed edge by the same rule. Every closed circle or ellipse edge whose range spans one turn starts it at `θ(v)`, also after a seam moves its derived vertex, and a range moved this way is derived. The range is unresolved when a vertex lies further from the carrier than its bound (the linear resolution, or its stored tolerance when it is a tolerant vertex and stores more), when the two vertices of an open edge coincide, or when compact records with one attribute and identical geometry carry different markers.

A closed edge with sentinel vertex uses whose support curve is not a compact conic derives its vertex from the carrier's own closure point: the position at which the curve begins and ends, which the carrier states exactly. For a surface-intersection carrier (§7.3) that position is the ring terminator the composite names in both endpoint slots, so the derived vertex is exact and needs no inversion. The edge spans the carrier's whole parameter domain. The derived vertex is unresolved when the carrier's first and last positions differ, and a near-closing carrier is left unresolved rather than closed onto either end.

A vertexless ring EDGE has reciprocal FINs with opposite senses and null vertex pointers. Both FINs name the EDGE. Each face-owned FIN forms a one-FIN LOOP. A sheet boundary pairs a face-owned FIN with a dummy FIN whose loop, forward, and backward pointers are null. A rangeless circle or ellipse traverses `[0, 2π]` from its reference or major-axis point. A rangeless NURBS curve traverses its effective knot domain, whose evaluated ends coincide. A bounded circle or ellipse interval spanning one revolution carries the same closed ring. The stored bounds can increase or decrease. Admission compares their ordered interval with one full traversal. The interval's low parameter fixes its closure point. A canonical dummy FIN and its face-owned partner both carry null vertices on a vertexless sheet boundary.

The fin ring of a VERTEX starts at its `refs[1]` FIN and follows each FIN's `next_at_vx` (`refs[8]`) until a null pointer or the first FIN. It names the FINs that end at the VERTEX. For a dummy edge whose endpoint pointers are not all null, an unwalked canonical dummy FIN joins its edge when its vertex-use and its partner's vertex-use resolve and the dummy's end is the partner's start, which the rules below give. A stored FIN `vertex` pointer is read by its slot role (§4.2): the end of its FIN in a forward-linked loop and the start in another loop. A dummy FIN belongs to no loop, and its stored pointer is read as the pointer of its partner's loop. For a null pointer, the one VERTEX whose fin ring names the FIN gives the end of that FIN. A null partner pointer is read this way only in a forward-linked loop. The dummy runs the edge opposite to its partner, so its end is the partner's start: the vertex-use that the partner's ring order supplies in a forward-linked loop, and the partner's own pointer in another loop. A dummy end that the fin ring supplies is corroborated when it equals that vertex-use, or in a forward-linked loop whose ring order supplies none. A stored dummy pointer is corroborated when it equals the vertex-use that the partner's ring order supplies, or, in a forward-linked loop whose ring order supplies none, when the fin ring of that VERTEX names the dummy. In another loop the dummy's start is the partner's end, which only the partner's ring order supplies; when it supplies none, the edge is withheld. A dummy edge whose endpoint pointers are all null is a vertexless sheet boundary and takes none of the above. For an edge with vertices whose dummy FIN has a null pointer, in a loop whose ring order supplies the vertex-use, the edge is withheld when no VERTEX or more than one VERTEX names the FIN, or when the dummy's end is another vertex-use.

An unwrapped NURBS edge obtains its range from its two vertex positions only when each position has exactly one parameter in the complete nonzero-knot-span domain within numerical roundoff. Multiple parameter values for either endpoint leave the range unresolved. One approach of the carrier to a vertex is one parameter: points of the carrier that are all within roundoff of the vertex, with the carrier between them also within it, are the same parameter. The carrier can extend past both vertices. The neutral interval is ascending; when the start vertex's parameter is greater than the end vertex's, the neutral edge reverses its canonical vertices and every incident coedge sense. This rule is for an exact NURBS carrier; an edge carried by a surface-intersection chart, which declares its own accuracy, takes its range by the rule in §7.3 instead.

A sketch entity projected from an edge spans the edge carrier between the edge vertices. A NURBS entity is the carrier clamped to the edge parameter interval. The interval is the stored edge range. Without a stored range, the interval runs from the start vertex parameter to the end vertex parameter, each found on the carrier within the largest of the edge tolerance, the vertex tolerances, and `1e-2` mm. The first and last control points of a clamped entity are the projected edge vertices. An edge with two distinct vertices and no interval that the carrier can represent projects as the chord between the vertices. An edge with one vertex, or on a periodic carrier, keeps the complete carrier when it has no such interval. An end of a non-periodic complete carrier within `1e-2` mm of its projected vertex moves to that vertex. When the start vertex parameter is greater than the end vertex parameter, the entity endpoint references swap and the profile use reverses. An arc starts at the projected start vertex and sweeps by the edge parameter interval. A bounded ellipse takes the edge parameter interval as its bounds. The sweep and the bounds change sign when the carrier frame projects onto the sketch plane with opposite handedness.

The `00 2d`, `00 7f`, and `00 80` arrays carry control nets and knot data. A model-space B-curve's descriptor has `dimension` 3, or 4 with homogeneous poles. The one two-dimensional control net is an SP_CURVE's `b_curve` (§7.6), whose descriptor has `dimension` 2, or 3 with the `rational` logical set; `dimension` alone does not tell a rational parameter-space curve from a polynomial model-space one.

Planar pcurves are the exact inverse of the edge carrier in the support plane frame. Lines remain lines. Coplanar circles and ellipses remain analytic circles and ellipses with the same angular parameter; an edge axis opposite the plane normal reverses the parameter-plane rotation.

An elliptical edge on a cylindrical face has a polar-harmonic pcurve. Its radial-plane coefficients determine cylinder azimuth with `atan2`; its axial coefficients preserve the ellipse carrier's angular parameter. The radial harmonic has constant magnitude equal to the cylinder radius.

A coaxial circle on a circular cylinder or cone is a constant-axial-coordinate pcurve. A coaxial circle on a torus is a constant-minor-angle pcurve. A coaxial circle on a sphere is a constant-latitude pcurve, its latitude the arcsine of the circle centre's axial offset divided by the sphere radius. The azimuth origin is the circle reference direction expressed in the surface frame; the azimuth parameter direction is positive when the circle and surface axes agree and negative when they oppose.

A spherical pole-closing edge collapses to a pole. For a face of one loop of three circle coedges it is added at `center + radius·axis` or `center - radius·axis`, whichever is an existing boundary vertex of the patch within the linear resolution, 1e-5 mm, the first of the two when both are; the seam does not add a point or vertex, a patch with no vertex on a pole has no pole-closing edge, and neither has one whose pole vertex is not the end of exactly one coedge of the loop. Its spatial carrier is degenerate at the pole, and it follows, in the loop, the coedge that arrives at the pole. Its pcurve is the line `v = π/2` or `v = -π/2` over the parameter interval `[0, 1]`, from the azimuth at which the arriving coedge's pcurve ends to the azimuth at which the leaving coedge's pcurve begins or a whole turn from it, in the direction the loop runs: a loop has its face on its left, so on a forward face it runs towards lesser azimuth at `v = π/2` and towards greater at `v = -π/2`, and on a reversed face the other way. A great-circle pcurve is a line on its circle's own parameter `t`. Its phase moves by whole turns so that its latitude at the middle of the edge's range lies within half a turn of the equator. When that latitude lies within the poles, the pcurve is `v = phase + t` at the circle's longitude. Beyond a pole it is `v = ±π - phase - t` at the opposite longitude, because the point `(u, v)` is the point `(u + π, π - v)` of the sphere's chart, so its latitude stays within the poles over the range. A great-circle interval that crosses a pole is split at each interior parameter `t = π/2 + k·π - phase`, for every integer `k`. The interval is the edge's range or, for an edge without one, the sweep from the circle angle of its start vertex to that of its end vertex, a whole turn for an edge closed on one vertex. Each piece uses the chart selected at its own midpoint, and a coedge that runs against its edge takes the pieces in reverse order with their ends exchanged. A pole parameter within the fit tolerance, divided by the sphere radius, of an interval end does not split the interval. A pole end has the azimuth of its line, and the pole is the one the sign of its latitude names. Every parameter value maps to the same pole vertex. A pole-closing edge whose arriving or leaving coedge has no pcurve, or whose two azimuths are equal, has none. A face of another shape with a corner on a pole gets no pole-closing edge. A stored fourth edge with no curve in a loop of three circles is a pole-closing edge whichever pole its vertex is stored at, and is placed at `center + radius·axis`.

A NURBS edge is isoparametric when it equals the exact surface isocurve at either endpoint of one active parameter domain. The edge and isocurve have the same degree, complete knot vector, periodic state, control points, and rational weight vector. The pcurve fixes that endpoint parameter and varies in the other surface parameter.

A NURBS surface axis that has degree one, two poles, a clamped knot vector, and equal weights at corresponding endpoint poles is affine. A NURBS edge with the other axis's degree, knot vector, periodic state, and weight vector is an interior isocurve when one common interpolation factor reproduces all its control points from the corresponding endpoint-pole pairs. That factor uniquely fixes the affine surface parameter. A degenerate affine axis or matches in both parameter axes leave the pcurve unresolved.

A quadratic rational NURBS edge on a cylinder has a polar-NURBS pcurve when every Bézier span satisfies the homogeneous polynomial identity `X² + Y² = R²W²` in the cylinder radial frame. Its axial control channel is the projection of the same spatial poles onto the cylinder axis. The pcurve shares the edge curve's degree, knots, weights, and parameter; its stored range is the interval whose evaluated endpoints coincide with the edge vertices.

A NURBS surface is ruled in one parameter when that parameter axis has degree one, two poles, a clamped knot vector, and equal weights at corresponding endpoint poles. A spatial line coincident with a ruling at a fixed value of the other parameter has an affine pcurve. The fixed parameter is the common endpoint-isocurve parameter. The varying parameter is the spatial line parameter projected onto the evaluated ruling vector.

The fixed parameter is selected only when the ruling inverse has one parameter candidate across the complete active knot domain. Both parameter axes are tested. Exact boundary matches are candidates alongside interior rulings. Multiple parameters or matches in both axes leave the pcurve unresolved; residual magnitude does not select one candidate.

An extended isoparametric NURBS edge carries the isocurve of the underlying surface before the face domain was re-clamped. Its curve domain contains the face's active domain in the running axis. The decoder inserts each running-axis face-domain endpoint into the curve's homogeneous knot representation until multiplicity `degree + 1`, extracts the middle segment, and accepts it only when its degree, knot vector, poles, and weights equal the exact surface isocurve at one fixed parameter. Fixed-parameter candidates are both active-domain boundaries and the unique interior value obtained by seeded inversion of an interior edge point. Both fixed axes are tested; exactly one axis and value is required. The resulting pcurve is the fixed-coordinate line with the edge's vertex parameter range.

A degree-one, non-rational NURBS edge with a list-curve knot vector is a boundary cache when its edge-range endpoints invert to the bound surface. Each pole is inverted with the preceding UV as the branch seed. The pcurve keeps the carrier degree, knots, and parameter, and its fit tolerance is the maximum distance between the surface-evaluated pcurve and the stored edge curve over every nonzero knot span. This family is accepted at its carrier error; no stricter fixed exactness floor or subdivision applies. An edge that declares its own accuracy is the exception: a chart edge (§7.3) takes the cache only when that error is within its `chordal_error`.

Before either construction, the edge curve is evaluated over its vertex parameter range and its endpoints are tested against the bound surface. A range whose endpoints are off the surface is an upstream face, loop, or surface-association defect: the pcurve is withheld and the topology defect is reported. A full curve-domain endpoint test is not used for an extended isocurve because its carrier intentionally extends beyond the face domain.

### 7.3 Surface-intersection curve carriers

An edge's `00 10.refs[3]` can point to an INTERSECTION composite for a curve defined by the intersection of two support surfaces. The composite has this shape:

```
00 26 [ff]? attr  node_id u32 BE  refs[5]  marker u8 (0x2b|0x2d)
            surface0  surface1  chart  start  end  [intersection_data]
```

Every attribute and pointer in the composite and in its witness records uses the XT positive-integer form (§4). A four-byte cell moves the fields after it by two bytes. The base schema has five payload pointers. The `intersection_data` pointer is present only when the embedded schema declares the field `intersection_data`. The INTERSECTION base schema has 11 fields. The first composite of an edited type follows the `Z` terminator of its schema program (§4.1). A stream declares the type once, at its first composite, so the declaration is the first complete edited header: its program copies or deletes every base field before `Z` (§4.1). Every composite of the stream uses the layout that this header declares, and a stream without an edited header uses the base layout. A program that ends with base fields left has the bytes of reference cells: `00 26 00 5a` is the header of a zero-field type, the tag and attr cell of the composite with attr 90, and the cells 38 and 90. An edited program that changes a base field, or that appends a field other than `intersection_data`, gives no known composite layout. The next node tag follows the last payload pointer.

`surface0` and `surface1` reference the two intersected surface records. `chart`, `start`, and `end` resolve to witness records, and `intersection_data` resolves to a support-UV record:

- **`00 28` chart** — the solved point cache: `count u32 BE` and `attr`. The chart field offsets count from the byte after the `attr` cell, not from the body start. A four-byte `attr` cell moves every chart field by two bytes. From the byte after `attr`, the chart has `base_parameter f64 BE` at +0, `base_scale f64 BE` at +8, `chart_count u32 BE` at +16, `chordal_error f64 BE` at +20, one further f64 at +28, two absent-value sentinels `-3.14158e13` at +36 and +44, and `count` point entries at +52. An entry is either 88 bytes (point xyz, then a finite nonzero tangent at entry +56) or a bare 24-byte point. The chart has no stride discriminator. `chart_count == count`; `base_scale` is nonzero. `chordal_error` is the null value `-3.14158e13` or a finite value of zero or more. A null value gives no fit tolerance. Zero and null remain distinct: zero declares a zero chordal bound; null leaves the approximation bound unknown. Chart points lie exactly on both support surfaces. The parameter at point `k+1` is the parameter at point `k` plus the chord length times `base_scale`, starting from `base_parameter`. The referenced terminators select the unique entry width with the least total endpoint displacement. Equal displacement leaves the chart unresolved. The optional support-UV record does not select the chart width.
- **`00 29` terminator** — an exact curve endpoint: `count u32 BE (1|2)`, `attr`, a kind label, then the endpoint xyz as f64 BE. The label is one kind character `L` (limit), `H` (ring), `T` (terminator), or `B` (spine boundary), optionally followed by a second character `?`, `F`, or `S`. A ring composite names one `H` terminator in both endpoint slots and its chart closes onto itself. The terminator, not the approximate chart endpoint, is the exact curve end.
- **`00 cc` support-UV values** — `count u32 BE`, `attr`, `width u8 (2|3|4)`, then `count` f64 BE values, `width` per chart point. A width-4 row is `[support0.u, support0.v, support1.u, support1.v]` and is co-parameterized with the corresponding chart point. The value count is `width × n` for `n` chart points, or `width × (n + 1)` when the curve crosses a periodic seam of a support surface and the extra row restates the endpoint in the wrapped parameterization. Plane `u` and `v` values and cylinder or cone axial `v` values are lengths in metres. Angular and NURBS-knot parameters are dimensionless.

Terminator and support-UV bodies also occur inline after their field labels: `term_use` followed by `00 00 00 01 01 63 43 5a`, and `values` followed by `00 00 00 02 01 66 01`, each directly preceding the same body layout.

Each non-null chart and limit pointer resolves to a node in the same stream. Do not use a record from another stream. The chart and terminators alone define the solved curve. A chart pointer that does not resolve gives a chartless composite (below). A start or end pointer that names no terminator record in the stream gives no exact end. The chart endpoint at that end lies on both supports and stands for the exact end, within `chordal_error`; the loss `geometry.intersection-terminator-absent` names the curve. Where the authoritative end is stored is open item GC-02. An absent terminator gives no endpoint displacement: when two entry widths remain and no terminator separates them, the displacement is equal and the chart is unresolved.

The chart is a solved cache: the exact curve is the surface–surface intersection, and the stored chart polyline reproduces it to within `chordal_error`. The referenced terminators replace the approximate chart endpoints and are the exact ends of the intersection curve. They are an edge's endpoints when they reproduce its vertex positions; a composite whose terminators lie past an edge's vertices carries more of the intersection than that edge, and the edge is a sub-arc of the terminated curve. An absent or structurally inconsistent optional support-UV record does not invalidate the model-space curve. A unique complete width-4 UV cache with exactly `n` rows forms two degree-one NURBS pcurves over the chart's chord-length parameter knots. Length-valued surface parameters convert to millimetres. When that UV cache is unavailable, the inverse of each chart point on an analytic or positive-weight NURBS support forms the pcurve. Each periodic analytic parameter and each NURBS inverse selects the branch nearest to its preceding value. The exact inverse of each terminator replaces its endpoint UV on the same branch. A pcurve attaches only when all surface-evaluated controls reproduce the endpoint-corrected chart within `chordal_error`, its two surface-evaluated endpoints reproduce the edge vertices, and the face surface selects exactly one of the two support slots. For an analytic support, a second-derivative bound keeps every mapped segment within `chordal_error` of its model-space chord. For a NURBS support, each parameter segment splits at every surface knot; its positive-weight rational Bézier residual control hull bounds the complete mapped segment against the model-space chord within `chordal_error`. The pcurve fit tolerance is `chordal_error` converted to millimetres.

An edge's support curve can instead be a `00 85` bounded-curve wrapper (§7.2) whose source is an intersection carrier. The wrapper's two stored parameters are in the chart's parameter and its two stored points are exact points of the intersection. A stored point between two chart points lies off their chord by up to `chordal_error`, and its stored parameter is near that of its foot on the chord but is not that parameter. A stored point that is one of the chart's ends does not always carry that end's chord-length parameter either, so a stored parameter can lie outside the chart's domain. That excess is not bounded by `chordal_error`, and no field bounds it. A wrapper is admitted when each stored point lies within `chordal_error` of the chart at its stored parameter, that parameter held to the chart's domain. The source is the chart the wrapper names. The neutral curve is then the chart between the two parameters: a degree-one curve whose first and last poles are the stored points at the stored parameters, and whose other poles are the chart points with a parameter strictly inside both the stored interval and the chart's domain. A chart point within the linear resolution of a stored point is that end, and not a pole beside it: a stored end that is a chart point carries a parameter that differs from the chart's in the eleventh place. It is a solved cache like the chart, on the chart's two supports, and its fit tolerance and the edge's tolerance are `chordal_error`. The stored interval is the edge's parameter range by the rule of §7.2. The chart's support-UV rows belong to the chart's own points, so the wrapper's pcurves are the inverse construction below. A wrapper with a zero-width interval, or with no part of its interval inside the chart's domain, bounds no curve. Neither does a ring wrapper, whose interval runs once round a closed chart from an interior parameter, unless that parameter is within `chordal_error` of the seam: its high end, held to the domain, is the chart's seam and not the stored point. An edge whose vertex lies outside its bound of the stored end keeps this curve and has no range, and its curve then ends off that vertex. A wrapper is read only where no other carrier has its attribute.

An edge whose support curve is an intersection carrier itself, with no wrapper, obtains its range by inverting each of its two vertex positions onto the chart. The inversion admits a departure of `chordal_error`, not numerical roundoff, because the chart reproduces the exact curve only to that bound and a vertex on the exact curve need not lie within roundoff of the chart. The allowance is at least the linear resolution, 1e-5 mm; a null `chordal_error` contributes no bound to it. Each vertex selects the interval of consecutive chart segments that passes within `chordal_error` of it, and the parameter of that interval's closest approach is the vertex's parameter. Two separated such intervals, or none, leave the range unresolved, as do two equal parameters; a closed chart's first and last segments are one interval, and a vertex whose interval contains the seam has both domain ends as parameters, which leaves the range unresolved. The neutral edge keeps its stored vertex order when the start vertex's parameter is the lower of the two, and reverses its canonical vertices and every incident coedge sense otherwise. The edge's tolerance is `chordal_error` converted to millimetres.

A tolerant vertex (§7.6) whose stored tolerance exceeds `chordal_error` admits that tolerance instead. The edge's tolerance is the larger of `chordal_error` and the two vertex distances from the chart. A null `chordal_error` leaves the vertex distances alone, and an edge whose vertices lie on the chart then has no tolerance.

When both supports of a degree-one chart are analytic surfaces, rolling-ball blend surfaces (§7.4) or blend-boundary contact tracks, its neutral curve is the exact intersection within the linear resolution. The curve keeps the chart's parameter domain. Each node is a chart point at its chart parameter, moved to the nearest point of the intersection, or kept where it is stored when it lies on both supports within the linear resolution where they touch. Between nodes the curve is a cubic Hermite piece. A chart that is the spine of a `00 38` record (§7.4) keeps its stored points. The curve of a closed chart has one closure point, and a closed spine's seam has two parameters that name one point. That curve replaces the chart when its ends lie within `chordal_error` of the chart's ends and it departs from the intersection by at most `chordal_error`. Its fit tolerance is that departure, at least the linear resolution. Its vertices invert with the stored `chordal_error` as their allowance, and the edge's tolerance is the larger of the fit tolerance and the vertex distances from the curve.

A composite whose chart pointer is null or names no chart record stores no curve. A `00 85` wrapper that names such a composite bounds the intersection of the composite's two supports between the wrapper's two stored points. The supports are analytic surfaces, rolling-ball blend surfaces or blend-boundary contact tracks. Its parameter is chord length in millimetres from the first stored point, and the wrapper's stored parameters do not apply. Its fit tolerance is its departure from the intersection, at least the linear resolution, and its vertices invert with that allowance.

### 7.4 Constant-radius rolling-ball surfaces

A `00 38` surface carrier defines a circular rolling-ball blend between two support surfaces:

```
00 38 [ff]? attr u16 BE  ordinal u32 BE  refs u16 BE[5]
             marker u8 (0x2b|0x2d)
             selector u8 (45|52)  support0 u16 BE  support1 u16 BE  spine u16 BE
             offset0 f64 BE  offset1 f64 BE  side0 f64 BE  side1 f64 BE
```

`support0` and `support1` each name either a support-surface carrier directly or a support-pair record. **The record present at that reference determines the form, not `selector`.** A reference is a support pair when a support-pair record carries that attribute and a direct support surface when a surface carrier does; neither leaves the blend unresolved. The two forms are disjoint, because a support-pair record is itself a `00 38` record and a surface carrier is not. `selector` distinguishes the two serialized layouts and does not constrain either reference; the field offsets of `support0`, `support1`, and `spine` are the same for both values.

A support-pair record has zero `offset0` and `offset1`; its first two references name candidate surfaces and its third reference names their intersection curve. The pair is the material the two surfaces bound at a convex edge along that curve, and the rolling ball touches that material from outside: it touches one surface where its contact there lies on the material side of the other surface, and the common edge elsewhere, where the ball's center lies at the rolling-ball radius from the edge. The material side of each surface is the side opposite the spine over the blend face; the stored spine chart can run on past its face and cross a surface there. One blend face may touch either surface and the edge along its spine; a face whose spine stays beyond both surfaces touches only the edge, at less than the radius from each surface. Where, at every spine station of the face, one member's distance from the spine differs from the radius by at most a quarter of the radius and the other's by more than half of it, the blend's support on that side is that member; otherwise it is the member that shares an edge with the face.

For a blend record, `spine` names the center/spine curve that selects the blend branch. The spine is the locus of rolling-ball centers: it lies at the common offset magnitude from each support, on the side each support's resolved sense selects, and it is therefore not a curve on either support and not their intersection curve. `abs(offset0) == abs(offset1) > 0`; their common magnitude is the constant rolling-ball radius. A sign difference between the offsets reverses the second support relative to the first. Each `side` value is exactly `+1` or `-1`; a negative value independently reverses that support's side. Lengths are metres.

The side a direct support's offset and `side` value select is stated against that carrier's ORIENTED normal (§7.1), not the neutral surface's natural normal: a `0x2d` compact support carrier reverses the stated side once more, exactly as it reverses a face's sense. A `0x2b` carrier under a `0x2d` bridge keeps the stated side, so the carrier's marker decides. For a support-pair reference, the stated side is the pair's.

The record stores no surface. The blend surface is the envelope of the ball along the spine: at each spine station, the circular arc of the ball radius about the centre between the two contact points, the closest points of the two supports to the centre. Its natural normal points away from the ball centre, and a face's sense is stated against that normal. A spine that is a chart (§7.3) of the centre locus lies near the locus, not on it. The exact centre at a chart point is the point of the chart's normal plane at the ball radius from both supports. Where the two contacts meet, the section is one point. A fitted cache's fit tolerance covers its largest distance from the face's vertices, and a cache further than a quarter of the radius from a vertex lies on another branch of the ball. A cache further from a face vertex or from a point sampled along the face's edges than the largest tolerance the face's edges state (or `1e-3` mm where that is larger) plus the fit tolerance it was fitted to, or further than a quarter of the radius, is approximate: a ring face's seam vertices alone do not show that a cache spans the whole ring. A cache that spans one whole period of a closed spine is periodic in u; its first and last sections are the one section at the start of the period. The face keeps an approximate cache, and the loss `geometry.carrier-approximated` names it. A support that is a `00 43` or `00 44` construction states its surface through the face that carries it. A support construction that no face carries states no ruling extent, so the blend has no cache.

A blend whose cache solves by neither the sections along the spine nor the rolling-ball fit keeps its construction alone, without a cache, and the loss `geometry.blend-cache-unsolved` names the face, the radius, and what each fit did: not run, and for which support; or which section or spine station failed; or by how much its cache misses a face vertex beyond a quarter of the radius.

A `00 3b` blend-boundary record names one side of a rolling-ball blend:

```
00 3b [ff]? attr u16 BE  ordinal u32 BE  refs u16 BE[5]
             marker u8 (0x2b|0x2d)
             side u16 BE (0|1)  blend u16 BE
```

`blend` names a `00 38` blend record. Side `0` bounds the blend's contact on `support1`, and side `1` its contact on `support0`. A surface-intersection carrier (§7.3) whose support is a blend-boundary record runs along that side's contact track: the contact point on that support of the ball at each spine station.

A variable-radius blend result uses a `00 7c` B-spline surface-use wrapper and the solved NURBS carrier defined in §7.2. The B-rep stores the result surface, not a second procedural blend record or its radius law. The feature-history record carries the variable-radius design intent.

### 7.5 Offset surfaces

An `OFFSET_SURF` node has type `00 3c`. Its index and pointers are XT positive-integer cells (§4), and each encodes the cell value minus one. The cell `00 01` is null. Every four-byte index or pointer moves the following fields by two bytes.

The all-short Partition form is:

```
00 3c [ff]? attr u16 BE  ordinal u32 BE  refs u16 BE[5]
             marker u8 (0x2b|0x2d)
             discriminator u8 ('V'|'I'|'U')  true_offset u8 (0|1)
             support u16 BE  distance f64 BE  scale f64 BE
```

This all-short record is 39 bytes, or 40 bytes with `ff`. The scale field follows distance and belongs to the record. The short deltas form stores each common-header reference and `support` as `[hi][lo][01]` before the distance and scale fields. The fixed layout table applies only when every identity and pointer has the short encoding.

`discriminator` records the native validity check: `V` is valid, `I` is invalid, and `U` is unchecked. The `V` and `U` states carry the same offset construction. The support, its sense, and the signed distance determine the construction independently of the check state. `true_offset` is an unused logical. `scale` is nullable internal scalar data. Its null value is the XT null real, encoded as `c2 bc 92 8f 99 6e 00 00` in binary and `?` in text. A present scale is finite. The offset equation uses the stored distance directly.

`support` names the underlying surface. For support point `S(u,v)`, natural normal `N = unit(S_u × S_v)` and support sense sign `sigma`, the construction is

```
O(u,v) = S(u,v) + distance * sigma * N(u,v).
```

A zero distance gives the support surface with the same parameterization and normal. Its point equals the support point, including at a degenerate support normal. The validity check and the distance are independent fields.

The offset retains the support parameterization and has the same surface sense as its support. FACE sense is separate and does not negate the stored distance. Nested supports must be acyclic. A loop-free FACE on an offset of a NURBS support periodic in both parameters covers the complete closed surface. Its BODY, REGION and SHELL links retain their ownership roles.

### 7.6 Tolerant edges and surface-parameter curves

An edge-use whose support-curve slot holds the null `1` is a tolerant edge. Its tolerance slot holds a value rather than the null-real sentinel, and its geometry is carried by its fins: each `00 11` coedge names its own curve in `refs[7]`. Every fin's curve of a tolerant edge is null or a `00 85` bounded curve (§7.2) whose source is a `00 89` SP_CURVE on the fin's face's support surface, and every such edge-use stores a valued tolerance. A tolerant edge-use is read only when no other edge-use record in its stream has the same `attr`. An ordinary edge's own curve slot can also name an SP_CURVE, bounded or bare.

```
00 89 [ff]? attr  node_id u32  refs[5]  marker u8 (0x2b|0x2d)
            surface  b_curve  original  tolerance_to_original f64
```

The header has the bounded curve's layout. `surface` names the support-surface carrier and `b_curve` a `00 86` B-curve whose `00 88` descriptor is two-dimensional: `dimension` 2 with poles `u v`, or `dimension` 3 with the `rational` logical set and poles `u·w v·w w`. The poles are surface parameters in the support's stored units: a plane's two parameters and a cylinder's or cone's axial parameter are lengths in metres, and angles and B-surface parameters are dimensionless. `original` is null or names a model-space curve. Every pointer uses the XT form (§4).

The bounded curve's stored start and end points are the support evaluated through the B-curve at its two stored parameters, to within `1e-5` mm. The two fins of one edge carry different SP_CURVEs, one on each face, which agree with each other only to about the edge's tolerance. An edge's vertices can lie further off, by up to the vertex's own stored tolerance.

A tolerant edge's neutral curve is the parametric curve on the support of its canonical fin's bounded SP_CURVE, else its partner fin's, over the bounded interval; a fin curve on a swept or spun construction is taken after one on any other support, and the edge runs from that interval's low end. A tolerant ring edge, with no vertex, seams at the low end; its bounded SP_CURVE's two stored end points lie within 1e-5 mm of each other. The curve is lifted from a fin to the edge, so it is derived rather than stored, and the edge carries its stored tolerance. A vertex whose bare vertex-use stores a value in `[1e-12, 1e-2]` m in its tolerance slot is a tolerant vertex and carries that value, converted to millimetres, as its tolerance. A VERTEX frames on any finite tolerance slot; a slot outside that range and not the sentinel, such as zero, a negative value or a misread pointer pair near 1e-302, keeps the frame and gives the vertex no geometry; the tripled vertex-use form is read with none.

An ordinary edge whose own curve slot names an SP_CURVE directly, with no `00 85` between them, has no stored end points and no interval for it. Its curve is the support evaluated through the B-curve over the B-curve's whole knot domain, from knot `degree` to knot `count - degree - 1`: the edge's two vertices are the support's points at the two ends of the domain. Such an SP_CURVE holds the parametric curve on the support over the whole domain when the two vertices of every edge that names it lie within 1e-5 mm of the domain's two ends in exactly one order. It is derived like the tolerant edge's, with the cache below over that domain; the edge runs from the domain's low end and, being an ordinary edge, carries no tolerance. The support surface is an independent referenced node; a FACE can use another surface.

An SP_CURVE is not admitted, and its edges keep an opaque curve, when an edge that names it has no vertex pair, has an end further than 1e-5 mm from its vertex, or has ends that fit in both orders (one vertex on a closed curve, which leaves the direction undetermined), or when a tolerant edge reaches it through a fin, whose vertices are promised only to the edge's tolerance. 

The neutral curve carries a solved cache: a cubic model-space B-curve in the SP_CURVE's own parameter over the bounded interval, fitted to the support evaluated through the B-curve with a bound of 1e-5 mm. It is fitted, not stored. The fit is a cubic Hermite span between consecutive distinct knots of the two-dimensional B-curve inside the interval (knots within a billionth of the interval of each other or of its ends are one). A span is halved until its departure at seven parameters is within a quarter of the bound, and, on a B-surface support, until it crosses at most one knot line of the support in each direction: a B-surface is one polynomial piece between knot lines, and a span over several can hold detail between the seven parameters. The cache passes through the support at both ends of the interval and at every span end. A span end takes a triple knot in the cache when sharing one derivative across it would move a pole by more than 1e-7 mm, and a double knot otherwise. The cache-fit tolerance is 1e-5 mm. The bound is tested, not proved. A curve has no cache when its support does not evaluate somewhere on the interval, when halving reaches 4 096 spans, or when a span a billionth of the interval wide is still outside the bound.

## 8. Auxiliary lanes

- **DisplayLists tessellation** uses a 6-descriptor table: List A strip lengths, Positions/Normals f32 metres, and Lists B/C/D. Each descriptor is `item_size u32 LE`, `kind u32 LE`, `flags u32 LE`, `count u32 LE`, then `item_size * count` data bytes. All six descriptors have `flags = 2`. Their `(item_size, kind)` pairs are `(4, 8)`, `(12, 100)`, `(12, 100)`, `(4, 8)`, `(4, 8)`, and `(1, 8)`. Let `N = len(ListA)`, `C = sum(ListA)`, and `E = sum(2*ListA[i] - 2)`. The Positions count is `C`; the Normals count is zero or `C`; `ListC[i] = 2*ListA[i] - 2`; and `TriCount = C - 2*N`. Lists B and D are both empty or both have `E` entries. List B contains finite f32 values. List D contains byte values.

  A table ends at the end of its sixth descriptor payload. The following framed metadata belongs to that table until the next validated table starts.

  A document stores one `DisplayLists` stream whatever the number of its configurations. Its face tables are the faces of the active configuration: the faces of the active partition (§3.3). A face of another configuration's partition owns no table, even where it coincides with an active face.

  A `uoBodyPropInfo_c` class declaration separates body-property groups inside the face-table sequence. Face descriptor tables continue after that declaration without another `uoTempFaceTessData_c` declaration. A following `uoTempFaceTessData_c` declaration, or the end of the `DisplayLists` payload when there is no following declaration, ends the sequence.

  A `uoTempFaceTessData_c` class token has two table-header forms. Offsets are from the byte after the class token. Both forms start with the first table's triangle count as u32 LE at `+0` and strip count as u32 LE at `+4`. These values equal `C - 2*N` and `N` for that table. In the compact form, the first descriptor starts at `+8`. The extended form has u32 LE values `1`, `0`, `0`, and one nonzero token at `+8`, `+12`, `+16`, and `+20`, followed by 16 zero bytes at `+24`; its first descriptor starts at `+40`. The fixed cells and nonzero token select the extended form. A header that does not satisfy the complete extended grammar uses the compact offset and must frame a valid descriptor table there.

  Each extended table can carry the same 40-byte header immediately before its first descriptor without another class declaration. Its triangle and strip counts agree with that table. Let `M` be the exact sixth-descriptor payload end. The extended-form metadata has Boolean u32 LE cells `A` at `M+0x5c`, `B` at `M+0x68`, and `C` at `M+0x6c`; u32 LE `1` at `M+0x60`; a face key `K` as u32 LE at `M+0x64`; and a four-f32 LE tuple at `M+0x70`. All cells through `M+0x80` belong to the same bounded metadata interval, before the following table header.

  The supported extended form words are:

  | A | B | C | header word |
  |---|---|---|-------------|
  | 0 | 0 | 0 | `0x00201296` |
  | 0 | 0 | 1 | `0x00201a96` |
  | 1 | 0 | 1 | `0x00201b96` |
  | 0 | 1 | 1 | `0x00201e96` |

  For these four triples, the word equals `0x00201296 | (A << 8) | (B << 10) | (C << 11)`. Other triples have no defined word. The face key at `M+0x64` does not contribute. `A=1` requires one repeated 12-byte stored normal pattern; `A=0` requires more than one pattern. This classification requires a nonempty normal channel and compares bytes, including signed-zero bits. `B=0` requires sixteen zero tuple bytes. `B=1` requires a positive finite scalar and a finite unit three-vector within f32 rounding; the unit-length validation tolerance is `1e-6`. These cells do not identify a surface family, face sense, or winding.

  The mapping requires the complete six-descriptor table, header shape and counts, bounded metadata cells, supported Boolean triple, normal classification, tuple constraints, and agreement between the stored and calculated word. A missing or contradictory field, unsupported triple, or unknown word supplies no known form. The structurally framed table and its channels remain intact. A writer can regenerate a supported word from its three stored flags; the base word is not a default for other states.

  The FACE owner of an `SWEntUnchanged` ATTRIBUTE (§5) carries a face key `K`. A complete six-descriptor table in either header form, whose metadata before the next table header has u32 LE `1` at `M+0x60` and the same nonzero `K` at `M+0x64`, belongs to that face, and its body is the face's topological owner. `K` selects a face only when exactly one table and exactly one current FACE carry it. A table without such a key uses the rules that follow. The key has equality meaning only.

  An exact-support table has every position on its owning B-rep face support surface. The f32 coordinate precision limits this incidence test. When exactly one B-rep face has an analytic support incident to all table positions, that face owns the table and its body is the face's topological owner.

  A NURBS support uses the same incidence rule with a constructive parameter witness. For every table position, a bounded surface inversion must return a parameter pair whose forward-evaluated surface point is within the greater of the face tolerance and the display quantization tolerance. When exactly one NURBS face admits every table position, that face owns the table. A nearest-support result without a bounded within-tolerance witness does not establish ownership.

  A table may instead be a chordal support cache on an analytic surface. The normal-supported path requires a finite source normal at every position and an analytic surface normal at every corresponding position. The absolute normal dot product is at least `1 - 1e-4`. The candidate's measured support deflection is the maximum analytic-surface residual over the table positions. The candidate with the least deflection is unique after the display quantization tolerance; a tie remains unresolved. A complete bounded-face relation is applied only among candidates tied at that least deflection. When finite source normals are present but no candidate has normal agreement, a unique complete bounded-face relation plus the same analytic residual witness can certify an analytic candidate; an unbounded geometric coincidence cannot. The selected cache keeps its measured deflection as `chordal_deflection`; this value is not replaced with a fixed accuracy floor.

  Coincident planar supports are distinguished by a complete bounded-face relation. This relation consists of one ordered simple loop whose edges are lines or bounded ellipse arcs, one one-edge closed circular outer loop, or one ordered simple outer loop with zero or more one-edge closed circular inner loops. An ellipse edge is the endpoint-constrained shorter arc of its carrier; an ambiguous half or full arc does not establish the relation. Every table position is inside or on the outer boundary and outside or on each circular inner loop. An indexed triangle does not cross a circular inner loop. An edge between two circle-boundary positions can be the chordal approximation of that loop. When exactly one coincident face contains the complete table under these rules, that face owns the table. An incomplete boundary relation does not establish ownership; a validated inner circular loop can still reject a candidate when a table position lies inside it.

  Coincident cylindrical supports are distinguished by a complete axial and angular boundary relation. The face has one loop whose boundary edges are axial lines or support-radius circles. The axial interval is the minimum and maximum projection of every boundary vertex onto the cylinder axis. The angular interval is the shortest circular interval containing every boundary vertex; a single seam angle denotes the full circumference. Every table position must lie within both intervals. When exactly one coincident face contains the complete table under this rule, that face owns the table. A face with a different boundary grammar does not eliminate a coincident candidate.

  Coincident conical supports use the same complete axial and angular boundary relation. The face has one loop whose boundary edges are axial lines, degree-one non-periodic two-pole NURBS generatrices, or support cross-section circles when `ratio = 1` and aligned ellipses for other positive ratios. Let `a` be the unit cone axis, `r` the support reference direction projected orthogonal to `a`, `t = a × r`, `q = (P - origin) · a`, and `s = tan(half_angle)`. The axial interval is the minimum and maximum `q` over the boundary vertices. The angular coordinate is `atan2((P - origin) · t / ratio, (P - origin) · r)`; the angular interval is the shortest circular interval containing every boundary vertex. The local cross-section radius is `abs(radius + q*s)`. Every table position must lie within the axial interval and angular interval, using the display quantization tolerance scaled by that local radius. When exactly one coincident face contains the complete table under this rule, that face owns the table. A face with a different boundary grammar does not eliminate a coincident candidate.

  A direct DisplayLists visual-property instance begins with its stream's `moVisualProperties_c` class-reference tag, a u16 LE value with bit 15 set. Its packed `0x00BBGGRR` colour is u32 LE at `+2`. Bytes `ff fe ff` at `+18` and a u8 UTF-16 code-unit count at `+21` frame its material name at `+22`. This is a tokenless `moVisualProperties_c` payload.

  The tag's low 15 bits are the class's index in the stream's archive map, which numbers each class and each object in the order the stream first stores it. The index therefore depends on what the stream stores before the `moVisualProperties_c` class declaration, among it the `uiLineFontMgr_c` line-font count (u16 LE after that class name) and the lights; `32 80`, `33 80`, `34 80` and `38 80` all occur. A stream's tag is the one value from `01 80` to `fe 80` that follows the `moVisualProperties_c` class declaration and precedes a visual-property payload whose two packed colours have a zero high byte, and whose two framed names are present. A stream with no such declaration, or with two such values, states no direct instance. A wider high byte is not read as a tag: the bytes after `00 00 80 bf`, an f32 -1.0, can frame as a payload.

  A visual-property instance in the framed property slot after a validated `uoTempFaceTessData_c` table assigns a face-local appearance. A visual-property instance in a following `uoBodyPropInfo_c` interval assigns a body default to the structurally preceding table group.

  A DisplayFace metadata slot can contain duplicated framed UTF-16LE strings. Their frame is `ff fe ff`, a u8 code-unit count, then the UTF-16LE payload. A payload of the form `<SurfIdRep class>,<feature source ID>,<local surface ID>[,<signed path field>...],` is a persistent surface reference when the class begins with `mo` and ends with `SurfIdRep_c`. The terminal comma is part of the framed text convention. A signed path field is a decimal signed 32-bit value compared by its u32 bit pattern; decimal `-1` therefore denotes `0xffffffff`. When every trailing field is signed numeric, the complete identity is the source ID, local surface ID, and ordered trailing fields. All complete references in one slot must agree on that identity, which joins the slot to the surviving face whose `FACE_ID_2001` carries the same values; the join is valid only when it selects one face and that face has one body. A reference with an opaque trailing field remains a source-level reference for appearance matching but cannot establish face ownership. A missing, conflicting, or multiply resolved complete identity leaves face ownership unresolved. The feature source ID alone remains sufficient for feature-appearance matching only when all references agree on that source ID.

  A `ThirdPtyStore/VisualStates` appearance instance begins with an unconstrained u32 LE object prelude, the feature source ID, the feature timestamp, u32 LE values `1`, `1`, and `2`, bytes `07 80 01 00 00 00`, and marker `09 80`. The packed `0x00BBGGRR` colour follows the marker. The source and timestamp select a feature assignment only through one Keywords feature, one neutral model feature, and one feature-input object. Current `FACE_ID_2001` owners with that source and timestamp establish the generated-face scope, including four-word feature-scoped owners. A matching DisplayFace persistent surface source ID binds a validated feature appearance to the table. Effective appearance precedence is part, body, feature, then face. Equal-rank conflicting assignments supply no unique native face appearance. An unresolved VisualStates relation supplies no colour. The independently stored DisplayFace colour remains bound to its display mesh.
  A framed string with a u8 code-unit count of `ff` stores its count in the following u16 LE; the payload then begins after that u16.

  A visual-property payload begins at its packed colour. Offsets in this paragraph are from that colour. An opaque u32 LE is at `+4` and a second packed colour is at `+8`. Two framed strings begin at `+12`: the display name, then the material name. Either can be empty. The appearance name is the material name when it is not blank, and the display name otherwise. Six f64 LE optical scalars follow the material name, then a u32 LE texture flag. Flag `1` introduces a texture block: 104 bytes, the framed texture image path, then 22 bytes. Flag `0` states no texture block. Five or six u32 LE state cells follow, then an empty framed string, 16 bytes, the framed appearance short name, 81 bytes, the framed appearance file path, 12 bytes, and the framed surface-finish map path. The state-cell count is the first of five and six for which every later frame of this run is present. An empty path states no image. The texture image path feeds the appearance colour; the surface-finish map path feeds its surface relief.

  A `moDecalProperties_c` instance is an 84-byte body, the framed decal preset path, and the framed decal image path. The preset path ends with `.p2d`. The first instance follows the class declaration. A later instance follows a class-reference tag, a u16 LE value with bit 15 set. The body stores the decal horizontal location as f64 LE at `+8`, the decal vertical location as f64 LE at `+16`, the decal rotation in degrees as f64 LE at `+24`, the decal width as f64 LE at `+32`, and the decal height as f64 LE at `+40`.

  A DisplayLists decal record stores its framed image path. Offsets in this paragraph are from the end of that path. An extent pair is two f64 LE values at `+6` and `+14`. Two empty framed strings begin at `+22`. A nonzero u32 LE face-entry count is at `+315`, and that many 32-byte decal face entries follow it. A decal face entry stores the face identifier as u32 LE at `+0`, 16 zero bytes at `+4`, the extent pair as two f32 LE at `+20` and `+24`, and a zero u32 LE at `+28`. Each entry's f32 pair, widened to f64, equals the record's extent pair. A record that does not satisfy this complete grammar states no face list.

  The trailer of a face table stores that table's face identifier as u32 LE after its visual-property object slot; two zero bytes precede the identifier. A decal face identifier joins the one face table whose trailer stores it. An identifier that no trailer stores, or that several trailers store, joins no table. A DisplayLists decal record and a `moDecalProperties_c` instance whose image paths are equal without ASCII case are one decal when each path occurs once among the records and once among the instances.
- A DisplayLists scene-class declaration scopes its following scene objects. The byte sequence `00 00 00 00 00 00 30 40 00 00 00 00` followed by a nonzero u32 LE source identifier binds that object class to the Keywords record with the same source identifier. Anonymous object counts do not identify Keywords records.
- **Materials / metadata** live in SW Objects blocks: `moVisualProperties_c` contains appearance definitions with material names and RGB `0x00BBGGRR` values; names use UTF-16LE. A class-token occurrence does not establish an appearance assignment. A document metadata record starts with its ASCII class token. Offsets below are from the end of that token. Scalar fields are little-endian.

| token                   | offset | type      | field                               |
| ----------------------- | ------ | --------- | ----------------------------------- |
| `moBBoxCenterData_c`    | +0     | u32       | `1`                                 |
|                         | +4     | f64[3]    | bounding-box center xyz, metres     |
|                         | +28    | f64       | maximum radius, metres              |
| `moDefaultRefPlnData_c` | +0     | f64[3]    | datum origin xyz, metres            |
|                         | +24    | f64[6]    | datum frame, dimensionless          |
| `moTransRefPlaneData_c` | +0 | bytes[24] | opaque serializer prologue |
| | +24 | u8 | extent presence: 0 or 1 |
| | +25 | f64[3] | stored enclosure center xyz, metres; present branch |
| | +49 | f64[3] | axis-aligned upper xyz, metres; present branch |
| | +73 | f64[3] | axis-aligned lower xyz, metres; present branch |
| | +97 | f64 | stored enclosing-sphere radius, metres; present branch |
| `moLengthUserUnits_c`   | +0     | bytes[3]  | `ff fe ff`                          |
|                         | +3     | u8        | UTF-16 code-unit count `n`          |
|                         | +4     | bytes[2n] | linear-unit name, UTF-16LE          |

An MFC new-class declaration starts with `u16 LE 0xffff`, a `u16 LE` schema, a `u16 LE` ASCII class-name byte count, and that counted class name. The section-root `moPart_c` declaration uses schema 1. Its short direct scalar prefix is one u32 LE word and is followed by a schema-1 `moHeader_c` declaration. Its long direct scalar prefix is three u32 LE words, with the middle word zero, followed by a schema-1 `moNodeName_c` declaration. The short prefix has no third word. The next class declaration belongs to the continuation and is not a scalar terminator. A class-name string inside another serialized object does not establish this section-root object. These prefix rules do not define the complete class-specific object graph.

The `moConfigurationMgr_c` scalar prefix uses offsets after its 20-byte ASCII class name. The minor version is u32 LE at `+66`, the state count is u8 at `+107`, and the FILETIME is u64 LE at `+117`. A supported scalar prefix has at least 125 bytes, a minor version below `0x10000`, and a FILETIME on or after `1995-01-01T00:00:00Z` and before `2100-01-01T00:00:00Z`. FILETIME counts 100-nanosecond intervals since `1601-01-01T00:00:00Z`; these bounds are `124333920000000000` inclusive and `157469184000000000` exclusive. These 125 bytes do not define the end of the versioned configuration object or its child graph.

The direct `moTransRefPlaneData_c` declaration has the six-byte prefix `ff ff 01 00 15 00` before its 21-byte ASCII token. The body has a 25-byte fixed prologue. Presence zero omits all ten enclosure doubles; presence one includes exactly 80 bytes at body +25. The 24 opaque bytes precede the presence byte without a fixed `ff` gap. Stored center and radius are independent fields; they are not derived from the two corners. The following class continuation is separate from this optional enclosure.

- **Per-face appearance** uses the inline `00 53` child defined in §5.
- **Embedded images** live in the `UserTextures` storage. `UserTextures/TextureNameMap` is a u32 LE count followed by that many framed strings. String `n` is the source path of `UserTextures/Texture_n`, whose payload is the image file. A texture path names an embedded image when the two paths are equal without ASCII case, or when the texture path begins with `<SystemTexture>` and its remaining components are the final components of the source path.
- **XML / UnQLite** carry OPC parts, document/feature metadata, unit metadata (`SW_UnitsLinear=0` = millimetres), and MessagePack UI data: auxiliary, not the exact B-rep.

---


`ThirdPtyStore/VisualStates` and the inflated payload of
`ThirdPtyStore/VisualStates__ZLB` carry the same semantic appearance stream.
One `visStateKeyData_c` interval carries a framed UTF-16LE key formed from a
configuration name and a nonempty display-state name separated by `_`.
A configuration name can appear inside angle brackets. A unique exact name
prefix selects its configuration. An absent name match supplies no configuration
scope. An inactive configuration does not
supply the active geometry's appearance scope. Multiple keys or multiple
matching configuration names supply no unique active scope.

A part-default definition follows one of these class sequences:
`moCompHolder_c`, `moUnitComponent_c`, `visStateVisualPropertiesAttribute_c`,
`moVisualProperties_c`; the same sequence with `visStateVisualStateAttribute_c`
between the attribute and definition; or `moUnitComponent_c`,
`visStateVisualPropertiesAttribute_c`, `visStateVisualStateAttribute_c`,
`moCompHolder_c`, `moVisualProperties_c`. The property-attribute body is
`01 00 00 00` or `01 00 00 00 00 00`. Class order establishes the relation;
a fixed distance between class tokens does not. A definition alone supplies
no part scope. An empty material name does not invalidate the stored colour.

A `VisualStates` body-component identity prefix is 17 bytes relative to the
`moCompSolidBody_c` body: a non-null high-bit u16 LE class token at `+0`,
seven zero bytes at `+2..+8`, and equal nonzero u32 LE body identity scalars
at `+9` and `+13`. The complete scalar resolves through a unique current
BODY `ATOM_ID_2001` owner. A conflicting or missing owner supplies no body
appearance scope.


### 8.1 Default document properties

The document default-property namespace is owned by the block member `docProps/ISolidWorksInformation.xml` or the root compound stream `ISolidWorksInformation`. The UserDefinedProperties FMTID is `{D5CDD505-2E9C-101B-9397-08002B2CF9AE}`. The complete carrier identity, FMTID and PID identify a saved value. FMTID alone does not select a namespace: `docProps/custom.xml` or the root `\005DocumentSummaryInformation` stream owns document custom properties, and `docProps/Config-N-Properties.xml` or the root `Config-N-Properties` stream owns configuration custom properties. `Contents/CusProps` is a separate optional cache.

Modern configuration custom properties use `docProps/Config-N-Properties.xml`. The unique `Keywords/Configuration` with canonical decimal `id=N` owns that carrier; its exact `Name` is the configuration name. Element position and `SourceIndex` do not supply the property-carrier key. A Features manifest, when present, confirms the same identity through matching `swConfiguration/@swName` and `swID`, and `swModel/@swConfigurationName` and `swConfigurationId`. Missing or conflicting name/ID/carrier joins supply no configuration property namespace.

A compound file without `id` values on its `Keywords/Configuration` elements stores the configuration property carrier as the root stream `Config-0-Properties`. When the file has exactly one `Keywords/Configuration` and that stream is its only `Config-N-Properties` stream, the configuration owns that stream. Other configuration or carrier counts without `id` values supply no configuration property namespace.

The configuration XML carrier orders DocumentSummaryInformation FMTID `{D5CDD502-2E9C-101B-9397-08002B2CF9AE}` before UserDefinedProperties FMTID `{D5CDD505-2E9C-101B-9397-08002B2CF9AE}`. A named custom property is selected from the UserDefinedProperties section, not the first section. Its name and saved typed value remain exact, including whitespace. The configuration namespace remains separate from document custom properties and saved default properties. Carrier ownership does not establish that a saved calculated value is current.

The default XML root is `Properties` in namespace `http://schemas.openxmlformats.org/officeDocument/2006/SolidworksInformation-properties`. Its `propertySection`, `property` and `propertyNameDictionaryElement` records use the empty namespace. A section has a `fmtid`; a property has a decimal `pid`, an optional `name` and a typed child in namespace `http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes`. A dictionary entry has a `name` and `pid`. XML prefixes do not change these namespace identities.

The legacy stream uses MS-OLEPS PropertySetStream framing. Its fixed header is byte-order u16, version u16, system identifier u32, CLSID bytes[16] and section count u32, all integer fields little-endian. Byte order is 0xfffe, version is 0 or 1, and section count is 1 or 2. Each descriptor is FMTID bytes[16] followed by a stream-relative section offset u32. The two-section form orders DocumentSummaryInformation FMTID `{D5CDD502-2E9C-101B-9397-08002B2CF9AE}` before UserDefinedProperties. GUID fields use the standard mixed-endian GUID representation.

A property set begins with total size u32 and property count u32. Each property-directory entry is PID u32 followed by set-relative value offset u32. Entries are ordered by increasing value offset; PID order is independent. Offsets are unique, aligned to four bytes, outside the directory and within the declared set size. A typed value begins with type u16 and zero padding u16. PID 0 instead begins with dictionary-entry count u32. A dictionary entry starts with PID u32 and name length u32. Code page 1200 counts UTF-16 code units including the null terminator and pads each name to four bytes; other codepages count 8-bit characters including the null terminator and do not pad each name.

Every property set has unnamed PID 1 with type VT_I2 as its codepage control. The control denotes a codepage identifier; its word is not a user property value. The XML rendering can state 65001 in its `vt:i2` element. Decode dictionary and LPSTR strings with the declared codepage; LPWSTR strings use UTF-16LE.

VT_EMPTY (type 0) and VT_NULL (type 1) have no scalar payload. Their XML forms are empty `vt:empty` and `vt:null` elements. Each states a present property with no scalar value, distinct from an absent property record and from zero-length text.

The native default dictionary permits multiple names for one PID and an administrative empty-name PID 0 entry. These extend the generic MS-OLEPS dictionary rules. Retain all alias entries. A name identifies a saved default value only when it selects one PID and that PID has one usable typed value. Names, whitespace and parenthesized suffixes remain exact source text. An alias with an empty or absent saved value does not select another PID by similarity. A name assigned to conflicting PIDs supplies no unique value. Saved values and formula companions are distinct records; a stored snapshot does not establish live calculation or cache freshness.

An `SW-MassProp-Config-N` value with 14 comma-separated decimal fields, each with six fractional digits, stores a saved mass-properties vector for `Config-N`. Its first twelve values follow the metric mass-properties order: center-of-mass x, y and z in metres; volume in cubic metres; surface area in square metres; mass in kilograms; and six moments of inertia in kilogram square metres. Each recognized value has a source representation bound of one half unit in its last decimal place.

The f64 density fields in `moPart_c` and `moDensityParameter_c` are in kilograms per cubic metre. The latter is referenced by `moMaterial_c`.

### 8.2 Fixed-form streams

A block-envelope part holds these streams in these forms:

| Stream | Form |
| --- | --- |
| `Contents/OleItems` | little-endian u32 `0`, or a longer stream |
| `Contents/eModelLic` | little-endian u32 |
| `Contents/MBLinkData` | six zero bytes, or a longer stream; the part can omit it |
| `_MO_VERSION_<v>/AssyVisualData` | little-endian u32 `0`; `<v>` is a version number, and the part can omit the stream or hold two |
| `Contents/User Units Table` | no bytes, or a longer stream; the part can omit it |
| `Contents/View Orientation Data` | no bytes, or a UTF-8 XML document whose root element is `VIEWS`; the part can omit it |
| `Contents/CnfgObjs` | in a part with no configuration objects, little-endian u32 `0` and one or two empty `CString` values; otherwise the class declarations of §2.2 |

`swXmlContents/Features` is a UTF-8 XML document, the XML declaration and a carriage return and line feed, then a root element `swSolidWorks` in namespace `http://www.solidworks.com/sw2003/schema`. Its `swVersion` attribute is the part's version. Section names of the form `_MO_VERSION_<v>/...` supply decimal version tokens. The decoder reads these tokens with or without an envelope and reports each disagreement between tokens or with `swVersion`, naming the sources. The envelope takes precedence. Without an envelope, tokens that all select the same side of the 12000 padding boundary select that row; the first token supplies the reported storage version. Tokens that select different rows leave the row unknown. A storage-selected row is retained with an assumption loss when given-up sections can hold an envelope; the loss names those sections and the storage-name source. It holds `swHeader/swFile` (`swDocType`, `swCreationTime`, `swPath`), `swModelList/swModel` (`swName`, the active configuration's `swConfigurationName` and `swConfigurationId`), one `swConfigurationList/swConfiguration` per configuration (`swName`, `swID`, `swReference`) and `swExtFeatureList`.

`swXmlContents/KeyWords`, or `swXmlContents/KeyWords__ZLB` in a compound-file part, holds the Keywords document after a lead byte `0x85` or `0x86`: the XML declaration, a carriage return and line feed, and the `Keywords` root element. Its child elements are grouped by tag in ascending tag order, and ordered within one tag by `id` compared as text.

## 9. Units

- **Length fields are metres.** Model-space coordinates, radii, and length-bearing values in compact analytic records, `00 1d` points, and B-spline control grids are stored in metres.
- Coordinates and radii convert from metres to millimetres by a factor of `1000`. Rational B-spline poles require dehomogenization (`[x*w, y*w, z*w, w] -> xyz`) before conversion.
- Directions, normals, axes, reference directions, knot values, and weights are dimensionless.
- `SW_UnitsLinear=0` denotes millimetre document units. It does not change stored coordinate values.
- Model coordinates use the world frame. No per-file rotation, translation, or scale field applies to these coordinates.

---

## 10. Inline record framing

Bare inline `00 51` ATTRIBUTE subrecords use the stored value count: their
slot count is `5 + flo`, where `flo` is the low byte of `flags`. The `disc`
field points to the ATTRIBUTE definition and does not select the framing.
`00 51` and `00 52` byte occurrences inside slots do not delimit records.

For a prefixed subrecord, `body[14] == 0x01`, each slot is `[01][hi][lo]`, and the first byte after the slot run is `00`. The zero byte self-delimits the slot run, and `end = pos + 14 + 3*slot_count + 1`, where `slot_count` is the number of complete triples. For a bare subrecord, `end = pos + 14 + 2*(5 + flo)`; the stored `flo` value is required to find the end.

---

## 11. Assembly documents

An `.sldasm` assembly document uses the container of §1. A document is an assembly when it has a `Contents/Config-N-MatesList` section or a `swXmlContents/COMPINSTANCETREE` section. A part document has neither.

### 11.1 Component instance tree

`swXmlContents/COMPINSTANCETREE` is a UTF-8 `swSolidWorks` XML document in the namespace `http://www.solidworks.com/sw2003/schema`. A compound-file envelope (§1) can store this section, a mate list (§11.3) or an embedded document (§11.4) as a wrapped stream whose name ends in `__ZLB`; the name without that suffix identifies the section.

- `swHeader/swFile` lists documents. `id` is the file identity, `swDocType` is `ASSEMBLY` or `PART`, and `swPath` is the absolute path that the saving system used. The first `swFile` is the assembly document itself.
- `swModelList/swModel` is one model of one document in one configuration. `id` is the model identity, `swFileRef` is the `swFile` identity and `swConfigurationName` is the configuration name. The `swName` of a sub-assembly model is the name of the top assembly, not of the sub-assembly; the document name comes from the `swFile` path.
- The `swReference` children of an assembly model are its placed component instances. `id` is the instance identity and `swModelRef` is the model of the component. A component whose model's `swFile` has `swDocType` `ASSEMBLY` is a sub-assembly. A model with `swReference` children is an assembly model. `swName` and `swReferenceNumber` make the instance name `<swName>-<swReferenceNumber>`. `swSuppressed`, `swHidden`, `swFlexible`, `swExcludeFromBOM`, and `swIsVirtualComponent` are `YES` or `NO`. An instance with `swExcludeFromBOM="YES"` states `excluded_from_bom` (CADIR §8.1). A sub-assembly instance with `swFlexible="YES"` is flexible: the assembly solves the placements of its components for that instance. The `swReference` children of the `swModelRef` model hold placements that all instances of that model share, not the placements solved for one instance; the display data holds those (§11.6).
- A suppressed instance (`swSuppressed="YES"`) keeps its `id`, `swModelRef`, and `swTransform`. The model of a suppressed sub-assembly keeps its `swReference` children, also when every instance of that model is suppressed. Each child states its own `swSuppressed` value; the suppression of a parent instance does not change it.
- `swConfigurationList/swConfiguration` lists the configurations of the assembly document. Exactly one has `swMostRecentConfiguration="YES"`; its `swModelRef` is the root model of the active configuration. Other configurations can have other root models, for example the generated `<name>-_flexible<n>` configuration of a flexible sub-assembly.

The `id` values of `swModel` and `swReference` elements are decimal numbers, distinct within the document. Models form a directed acyclic graph: one sub-assembly model can have more than one `swReference`. The placed-instance tree has one occurrence for each path from the root model. A suppressed instance is an occurrence that states its suppression (CADIR §8.1).

A sub-assembly model retains its document path and configuration independently of its child instances. `swFileRef` selects the document path; `swConfigurationName` selects the object within that document. Multiple instances can share this model and link. The root model is the document itself and has no link. A virtual component model (§11.5) has its document in the assembly document and has no link.

The decoder records one link for each sub-assembly definition, in the native arena `native.sldprt/assembly_links`. The record id is `sldprt:assembly:link#<model id>`, `definition` is the product definition and `document` is the path with the configuration as its object. The neutral definition has `Embedded` storage and keeps the instances that the model places, also when no instance places the definition (§11.2). One `assembly.document-link-native` loss counts and names these definitions. A sub-assembly model without `swFileRef`, whose `swFile` is missing or whose `swPath` is blank, has no readable document identity: one `assembly.document-link-unread` loss counts and names these definitions. A model is virtual when an instance of it has `swIsVirtualComponent="YES"` or when its file stem is `<name>^<assembly>` with `<assembly>` the stem of the decoded document.

### 11.2 Instance placement

`swTransform` is 16 decimal numbers: a 4x4 matrix `M` in row-major order for row vectors, `p' = p M`. Rows 0 to 2 hold the rotation, with a fourth column of `0`. Row 3 holds the translation in metres, then `1`. The column-vector rotation is the transpose of the upper-left 3x3 block. The translation converts to millimetres by a factor of `1000` (§9).

The placement is relative to the assembly model that contains the `swReference`. The world placement of an occurrence is the product of the placements on its path from the root model.

An instance that the Mirror Components command makes is a `swReference` with a proper rigid `swTransform`. Its model selects the geometry:

- A copy names the model of its source component, for a part and for a sub-assembly. The instances of that sub-assembly model keep their placements. The rigid placement turns or moves the source geometry, so the copy of a component without mirror symmetry has the hand of the source.
- An opposite-hand part names a model whose geometry is the mirror image: a model of a separate part document, or a model of another configuration of the source part document (`swConfigurationName`).
- An opposite-hand sub-assembly can name a model of a separate assembly document, whose instances name opposite-hand part documents.

An instance with a valid, unrepeated identity is given up by its occurrence id. The loss is `record.undecoded` when it names no model or when its `swTransform` is not a proper rigid motion. The loss is `record.unreadable` when its model is not defined, when its model contains the instance, or when its model has no valid identity. Where the model of a given-up instance has no valid identity, the `record.unreadable` loss lists as dropped the instances that this model places. Every other model of a given-up or omitted sub-assembly instance is kept as a definition that no occurrence places, with the instances it places. An instance with no valid identity, an instance that repeats an earlier identity, and an instance with a mirrored placement are omitted, and the loss `assembly.placement-unresolved` records each of them.

### 11.3 Mate lists

`Contents/Config-N-MatesList` holds the mates of configuration `N` as `SWObjects` records (§2). A section without an `moMate` class name holds no mate. The section is a part of an MFC `CArchive` object graph. All integers are little-endian. A framed string is `ff fe ff`, a count of UTF-16 code units (§2.3) and the UTF-16LE code units.

The list starts with a 6-byte header: the u32 class-map count that precedes the section, then the u16 number of mates. The compact list header holds only the u16 number of mates. Its first class declaration follows that word. A list with no mate is the header alone.

Each mate record starts with its class tag. A new-class tag is `ff ff`, a u16 schema, a u16 length and the ASCII class name. A class reference is a u16 with the high bit set; its low bits are the class-map index. The first mate record declares its class, and that class takes the index that the 6-byte header states. The compact header leaves that index unstated. The mate classes include `moMateCoincident`, `moMateConcentric`, `moMateDistanceDim_c`, `moMatePlanarAngleDim_c`, `moMateParallel`, `moMatePerpendicular`, `moMateTangent`, `moMateSymmetric`, `moMateWidth` and `moMateCoordinate`. A coincident mate between two origins is a `moMateCoincident` when it leaves the axes free and a `moMateCoordinate` when it aligns the axes. Other classes whose names start with `moMate` are objects inside a record.

After the class tag are a class reference for the name object, the mate name as a framed string, and the 163-byte name tail. In the name tail, the u32 `0x40000000` is at +4, the u32 mate identifier is at +8, a u32 zero is at +12 and the suppression byte is at +32: `0` for an active mate, `1` for a suppressed mate. The mate identifier is not `0xffffffff`.

The 13-byte operand-list head follows the name tail: the u16 alignment, the u8 flag, `1` or `0`, two zero bytes, the u32 operand count and a u32 zero. The first operand follows the head. The flag is `1` in most mates; its meaning is not known. Alignment `1` is aligned, `2` is anti-aligned, and `0` is no sense; a perpendicular mate and a mate between two points or two origins store `0`.

The operand count is the number of references to component geometry. A width mate between two faces of each of two components counts four. A symmetric mate between two component faces about a plane of the assembly counts two, and a coincident mate between a component face and a plane of the assembly counts one: the reference to the assembly's own plane is not in the operand list. A mate between the origin of the assembly and the origin of a component also counts one.

Each component operand holds the framed string `<instance name>@<assembly name>`. The instance name is the `<swName>-<swReferenceNumber>` of a component instance (§11.1) of the assembly of the document. The assembly name is not always the stem of the document that holds the list: it can keep the stem that the assembly had when the mate was made. An operand that picks a reference feature of an instance also holds `<feature name>@<instance name>@<assembly name>`. A face operand names its face by a `SurfIdRep` string, the form of a part-feature face reference.

The value of a distance mate and of an angle mate is a `D1` parameter inside the mate record. The parameter name is the framed string `D1` and a name tail with the identifier `0xffffffff`; its f64 value is at +22 from the end of the name. A distance is in metres and an angle is in radians.

Each component operand is a side. A side is a wrapper class tag, an inner class tag and the 20-byte side mark: a 2-byte marker, the bytes `02 00` and 16 zero bytes. The wrapper class states the kind of geometry: `moPlaneRef_w`, `moCylinderRef_w`, `moLineRef_w` or `moPointRef_w`. The marker is the same in every side of a list: it is the two bytes after the two class tags of the first side, and the first side starts at the end of the operand-list head of the first mate. A tag is a new-class tag or a class reference. The listed sides come first in a record, as many as the operand count. A side after them has no component name: it is a reference to geometry of the assembly itself. A class reference to the wrapper class that the list declares first has the class-map index of the list header plus 3. Where the list has declared exactly one other wrapper class before the reference, any other class reference names that class. After two or more other wrapper classes, a reference names no class that the reader can state. A compact list states no class-map index, so its sides are found and read by their marks and a reference to its first wrapper class names no class; the reader charges each side whose wrapper class it cannot name.

The strings between one side and the next belong to the first. A side holds one component string. A face side is a plane or cylinder wrapper with one `SurfIdRep` string and no feature string. A plane wrapper with a feature string such as `Top Plane`, and a point wrapper with the feature string `Origin`, name a reference feature of the component. A line wrapper with one `SurfIdRep` string is an edge and a point wrapper with one `SurfIdRep` string is a vertex; the string is that of a face of the body and does not name the edge or vertex.

A concentric mate record ends with a 16-byte concentric tail: two empty framed strings, the u32 rotation lock (`0` free, `1` locked) and u32 `0xffffffff`.

A distance mate record ends with a 16-byte distance tail: the u16 distance flip word, then the bytes `01 00 03 00 00 00 03 00 00 00 00 00 00 00`. An angle mate record ends with a 38-byte angle tail: u32 `24`, the u32 angle flip word, 14 bytes, then the f64 values `1` and `-1`. A flip word is `1` for a dimension that is not flipped and `0` for a flipped dimension.

### 11.4 Embedded components

`ImportedComp/<name>` sections, and sections whose names end in `.sldprt` or `.sldasm` (ASCII case-insensitive), are complete embedded documents of the container of §1. An embedded document can be an assembly. The Parasolid streams of an embedded document belong to that document, not to the assembly document.

### 11.5 Virtual components

A virtual component (`swIsVirtualComponent="YES"`) has its document stored in the assembly document that places it. The document of a virtual component model has a file stem `<name>^<assembly>`, where `<assembly>` is the stem of the assembly document that holds the section. Its section is `VirtualComp/<name>-sldprt`, where `<name>` matches without ASCII case. The section holds a complete part document of the container of §1, with the partition of each of that document's configurations. The Parasolid streams of the section belong only to the virtual component's document. A virtual component of a sub-assembly is stored in the sub-assembly's document.

### 11.6 Display instance placements

`Contents/DisplayLists` of an assembly document holds one object for each placed instance of the active configuration. The class is `uoTempSubAssemblySHDData_c` for a sub-assembly instance and `uoTempAssemblySHDData_c` for a part instance. A class declaration (§2.2) or a class reference, a u16 LE tag with bit 15 set, opens the object. An instance record follows:

| Field | Form |
| --- | --- |
| Instance path | Framed string (§2): `<instance name>@<assembly name>` segments, from the root, joined by `/` |
| Rotation flag | u8, `0` or `1` |
| Rotation | Present when the flag is `1`: nine f64 LE. Each of the three triples is the image of one local axis, in x, y, z order, so it is one column of the column-vector rotation |
| Translation | Three f64 LE, in metres |
| Scale | f64 LE `1` |

With flag `0`, the rotation is the identity. The names before `@` on a path are the instance names of §11.1 from the root model of the active configuration. The name after `@` is not part of the identity.

The placement is relative to the root assembly. For an instance outside each flexible instance, and for a flexible instance that no flexible instance contains, it equals the world placement of §11.2. For an instance in a flexible instance, the placement relative to the containing instance is the inverse of the containing instance's record placement times its own record placement. This also holds for each instance in a flexible sub-assembly that a rigid sub-assembly contains. It is the solved placement, which the `swTransform` of the shared sub-assembly model does not state.

The reader uses the records below a flexible instance when the record of the outermost flexible instance on the path agrees with its world placement within 1e-6 mm in translation and 1e-9 in each rotation coefficient. An instance path with exactly one record has a record placement. An assembly instance with a solved placement below it that differs from the `swTransform` by more than these limits has its own product definition; other instances of the model share the model's definition. A component without a record placement keeps its `swTransform`, as do the components that it contains, and the loss `assembly.flexible-placements-not-transferred` names the flexible instance. When no record names an instance below a rigid sub-assembly instance that contains a flexible instance, the loss names the rigid instance.

### 11.7 Component mirrors

The `swXmlContents/KeyWords` index lists each Mirror Components feature as a `Feature` element whose `Type` is `MirrorComponent`. Its `id` is the feature identifier.

A class declaration in the streams below is `ff ff`, a little-endian u16 class schema, a little-endian u16 name length, and the class name. After the declaration, a named object writes a u16 tag, its name as a Unicode `CString`, u32 `0`, a u32 of flags, and its u32 identifier. A later object of a declared class writes a class tag in place of the declaration.

The `Contents/Config-N-ResolvedFeatures` stream holds the feature record of configuration `N`. The record holds these objects in order:

1. `moMirrorCompFeat_c`, a named object whose identifier is the feature identifier.
2. `moPlaneRef_w`, the mirror plane reference. It holds the plane as a point (three f64) and a unit normal (three f64) in metres, a flag byte, a frame, and f64 `1`. With the flag `1`, the frame is the three rows of a rotation (nine f64), whose columns are the first axis of the plane, its second axis, and the normal or its opposite, then a translation (three f64). With the flag `0`, the rotation is the identity and the frame is the translation. The translation is a point of the plane. The [layout table](../layouts/sldprt.md) gives the offsets of the flag-`1` form.
3. `moMirrorCompFeatData_c`: after the declaration, a u16 and the u16 orientation code of a component copy.
4. In the data object, a `su_CDWordArray` (class schema `0`): a little-endian u16 count and that many little-endian u32. Each is the `swTransformStamp` of the `swReference` of a seed component (§11.1).

The orientation code names an axis of the seed component's own frame:

| Code | Reversed |
|---|---|
| `0` | the Z axis |
| `1` | the X axis |
| `2` | the Y axis |
| `3` | all three axes |

The placement of a component copy is the placement of its seed reflected in the plane, with the seed then reversed along the axes that the code names, through a centre of the seed. For one axis, the position of that centre moves the copy only along the reversed axis.

In `Contents/Config-N`, a component that a pattern or mirror makes is a `moReferencePattern_c`, a named object whose name is the instance name and whose identifier is the `swID` of its `swReference`. Later in the object, the instance name occurs again, followed by a u16 and the u32 identifier of the feature that made the component. Eight `ff` bytes and that feature identifier also come immediately before the component's `moLPatternItemId_c`.

A mirror joins its seed and its result when all of these conditions are true: its feature record has the feature identifier and one seed stamp; the stamp names one component that the root model places; and the declared `moReferencePattern_c` names the feature, and its identifier names another such component. A listed mirror that does not join is a native operation of kind `sldprt:MirrorComponent`. A joined mirror is a component mirror feature of the root definition with its seed, plane, and result when one plane reads from the plane reference. A result that names another component model than the seed (§11.2) is an opposite-hand result, with no orientation. A result that names the seed's component model is a copy, with its orientation, when the two placements agree with the plane and the orientation code. The point of the reversal is not stated. Each other joined mirror is a feature of the component mirror family with no operands. The loss `assembly.mirror-not-typed` names each mirror that has no operands, and the reason. The mirror features are members of an unordered group in a design scope of the root definition.

## 12. Codec digests

The `SourceFidelity.codec_digests` of a SLDPRT decode (CADIR §3.1, Rule B) holds the SHA-256 digests below. Each digest covers the canonical JSON of the records its row names, as the decode states them. Each covers values computed with floating-point functions.

| Key | Records |
| --- | --- |
| `brep_local_sha256` | The B-rep: geometry, topology, and face appearances, without names, colors, tessellations, history, and native records. |
| `sldprt_linear_tolerance_local_sha256` | The linear tolerance. |
| `sldprt_pmi_local_sha256` | The PMI annotations that the SWIFT block supplies (§2.1), whose ids start with `sldprt:model:pmi#`. The notes of the Keywords history (§2) are not among them: a writer compares each note with the history it writes. |
| `sldprt_swobjects_local_sha256` | The metadata attributes and the materials of the `swObjects` stream. |
| `sldprt_swobjects_material_local_sha256` | The materials of the `swObjects` stream. |
| `sldprt_swobjects_metadata_identity_local_sha256` | The ids and names of the metadata attributes of the `swObjects` stream. |

## 13. SOLIDWORKS CAM

The CAM member names are `ThirdPty/GSSLMachineWorks` and
`ThirdPty/GSSLCAMWorksPDM`. These names select distinct payload readers.

`MWBoundingBoxGeometry` schema 1 has six little-endian f64 bounds after its
class name: x minimum, x maximum, y minimum, y maximum, z minimum, and z
maximum. Each maximum exceeds its minimum. The bounds use metres.

`CToolCribStruct` schema 4 starts with a u32 identity and an MFC Unicode
`CString` name. The name uses the archive string length encoding.

`MWWorkpieceOffset` schema 1 starts with an archive reference word followed
by six little-endian f64 face offsets in metres. The first four values are
side-face offsets; the last two values are the top and bottom offsets.

The decoder applies the side-face offsets in +x, -x, +y, -y order with loss
`cam.stock-side-order-assumed`. The top and bottom offsets map to +z and -z.
The offsets map to `StockRule::Relative`. The decoder keeps the evaluated
box bounds in a native note. The setup remains unstated for its unread frame,
workpieces, and steps.

`MWBaseMachine` schema 8 carries the machine name as a counted Unicode string.
The label `CString` begins with `ff fe ff` within the
first 32 bytes of the declared body. The decoder reads this name for `Machine`
and uses the first `MWConfiguration` label when the machine name is unread. The partial setup
selects the first declared machine with loss `cam.machine-selection-assumed`.
When no label is found in that window, the machine is still emitted with no
name and the same loss names the declaration whose label was unread.

A setup that declares `MWSetup` schema 5 stays in the decode when its
`MWWorkpieceOffset` schema 1 record is absent, cut short, or holds a
non-finite offset. It then has no stock and carries loss
`cam.stock-record-unread`.
The crib identity and name remain native with loss `cam.crib-native`.
Tool, operation, and toolpath class declarations remain native notes with
losses `cam.tools-native`, `cam.operations-native`, and `cam.toolpaths-native`.
Class declarations state class schemas; object references state repeated
instances. The partial reader uses declaration anchors with loss
`cam.class-anchor-assumed`.

The 6-byte declaration prefix has a u16 declaration tag (`0xffff`), a u16
schema, and a u16 name length. ASCII name bytes follow. The crib identity
prefix is one u32; its counted name follows that prefix.

`MWOpSetupOrigin` schema 6 and `MWOpSetupAxis` schema 4 declare setup
placement records. Class declarations identify classes and schemas; setup
references select evaluated instances. These records remain native with
loss `cam.setup-frame-native`; `Setup.wcs` remains unset. The rotation
about the axis remains unread.

`MWPost` schema 5 declares post data. Its selector and its machine or program
references remain native with loss `cam.post-native`; `Program.post` remains
unset. Crib membership, pocket numbers, operation order, tool links, and motion
record extents remain unread. The reader keeps class declarations in native
notes. Instance counts and motion coordinates remain unread.

`MWActiveToolSet` schema 3, `MWToolStation` schema 18, and `MWTool`
schema 13 select `cam.tools-native` even when a cutter class declaration is
absent. Their declarations identify tool membership records. The list count,
station assignment, and cutter parameters remain unread.

`CMillcStruct` schema 15 starts with a u32 selector and a counted
`CString` label, then three little-endian f64 values. The partial reader
keeps finite positive values in `cam.tools-native`. It reads the first
class-declared prefix. Field roles, repeated instances, and station links
remain unresolved; the prefix does not create a typed tool.

The mill prefix continues with a u32 selector, a counted `CString`,
two u32 selectors, one f64 scalar, a counted `CString`, and three f64
scalars. The reader keeps the three selectors and four finite scalars in
`cam.tools-native`, in stream order. Zero and signed scalar values are
retained. The prefix and continuation are read independently; a truncated
continuation does not discard the prefix.
