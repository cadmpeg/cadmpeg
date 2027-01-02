# Dassault Systèmes CATIA V5 `.CATPart`: Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

All multi-byte integers are little-endian unless explicitly marked **BE**. Float coordinates are in millimetres.

---

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/catia.md`](../layouts/catia.md), generated from `docs/layouts/catia.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Variant families

A file stores its geometry in one of six families; the family determines the record grammar. A document can also store no geometry.

| Variant                          | Detection                                                                                                            | Geometry source                                                                                                           |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| **Standard nested `V5_CFV2`**    | Outer file contains a nested stream store (§3.2) with an admitted standard edge-table grammar; a coherent E5 stream does not supersede that complete spine | Inner-body BREP spine, trim mesh records, `00 33 <kind>` surface markers, `05 08 01` vertices                             |
| **FBB-only partial spine**       | Nested stream store with contiguous FBB face rows + `05 08 01` vertices but no standard edge-row table; a coexisting coherent E5 stream supersedes this partial spine | FBB face group + vertex records; post-FBB edge rows and trim `H` handles share a selected `u8`, `u16be`, or `u24be` width |
| **E5 `0D 03` stream**            | Coherent walked E5 record stream in the preamble, in a FINJPL segment, or in an early form (§9.1), with no admitted complete nested FBB spine | Native E5 records: faces, loops, edge-uses, p-curves, curve supports, surface carriers                                    |
| **Zero-entity `a9 03`**          | No nested stream store; outer preamble carries `a9 03 XX YY` record families                                      | Outer-preamble `a9 03` records                                                                                            |
| **Float-packed inner-no-FBB**    | Nested stream store with no FBB face run, or with a face run whose edge tables no FBB grammar admits; large vertex/object-graph/float populations | Object-stream (`b5 <frame_flag>` / `a8 <frame_flag>`) records         |
| **Inner body without directory** | Nested stream store whose directory contains no BREP body; the body occupies the contiguous region before the directory | Contiguous inner records and freeform carrier families. The nested directory catalogues `SceneGraph`. |
| **No geometry store**            | The outer `Data` stream declares containers (§3.1), and the file holds none of the forms that the absence rule below lists | None. The design containers are the complete content. |

Detection invariants: a standard file has one nested stream store past byte 8 (§3.2); the standard BREP spine contains the largest FBB run followed by parseable edge tables and a `kind=0x06` table of 15-byte `05 08 01` vertex records. An admitted standard edge-table grammar owns route selection when a coherent E5 walk coexists, except a compact form that is one table of kind `0x02` (§5.2): the E5 walk owns that file. When only the FBB-only grammar is admitted, a coherent E5 walk owns route selection because the FBB spine is partial; without that walk, the FBB-only route applies. E5 classification therefore requires a coherent record walk and no admitted complete nested FBB spine. When that E5 result transfers no face, or reports `topology.e5-stage-tie`, `topology.e5-face-unread`, or `geometry.e5-face-carrier-unread`, and the nested store admits a complete standard or FBB-only walk or a closed point-run solid (§5.2), the decode transfers the nested population when every transferred vertex agrees with a stored `05 08 01` row within `1e-5` mm and the standard boundary graph is emitted, and reports `topology.e5-nested-spine-fallback`. When the E5 result has faces, the nested population must also have no fewer faces, and a vertex within `2e-3` mm of each vertex of the E5 result. When the nested population holds faces and fails one of those checks, the decode keeps the E5 result and reports `topology.e5-nested-spine-withheld`. Both reports state the two face counts. When neither edge-table grammar admits a complete walk, a coherent E5 walk owns route selection. Without that walk, a closed point-run solid (§5.2) is standard nested, and an FBB run with a vertex population and no standard delimiter remains the FBB-only carrier route. For another unadmitted run, the object stream (§11) owns the topology, because the geometry container stores the records of the same body in the `b5`, `b2`, and `a8` forms. Delimiter occurrences alone do not select a variant. Zero-entity classification requires no coherent E5 walk, no nested stream store, and at least one recognized `a9 03` family. Inner-body-without-directory classification requires no coherent E5 walk. A file with no selectable nested stream store, no coherent E5 walk, and no recognized `a9 03` family stays `Unknown` (CN-4565A). An `Unknown` file stores no boundary representation when it has no nested stream store, no `MainDataStream` name, no recognized `a9 03` family, no contiguous FBB face run of two or more rows, no counted `kind=0x06` table of `05 08 01` vertex records, no `e5 0d 03` marker, no `00 33` analytic marker whose preceding parameter-length byte is at least 2, no visualization-table token `ff ff 02 00 01`, and no outer stream with the header of an early geometry stream (§9.1). Such a file whose `Data` stream declares its containers is the no-geometry-store family. A product stores the carriers of its connectors (§3.7.8) and no body, and a drawing stores 2D drafting records and no 3D part body, so a marker of the `a9 03`, `e5 0d 03`, or `00 33` form in a product or drawing is such a carrier or an accidental byte sequence. A product or drawing whose `Data` stream declares its containers is in the no-geometry-store family when it has none of the other forms, also when it has such a marker. The layout of the family is identified, and the decode charges no dialect loss. `source.dialect-unverified` states that a file matches no family: its geometry has a form that no family names, or it declares no container. The release of the save does not enter that decision. An E5 file stores no boundary representation when its selected record stream (§9) holds no class-`0x01` body record and no class-`0x00` face record other than the faces of datum planes and axis systems, and the file has no contiguous FBB face row, no counted `05 08 01` vertex table, and no two adjacent `05 08 01` rows; such a stream stores template frames, datum planes, and curves only. The metadata fallback then reports `geometry.brep-absent` and builds no body. That report states a normal state and has the severity `info`. A product does not get it, because the documents of its components store the bodies.

Freeform NURBS geometry uses a **three-way storage-class split** cutting across the variants: the consolidated `a5 03 34/32/20` class, the common object-stream `a8 <frame_flag> 34/32/20` class, and the zero-entity `a9 03 34` family. There is no single universal freeform marker.

---

## 2. Identity layers (allocation / occurrence / geometry)

The persisted CGM graph keeps three identity classes separate. Conflating them mislabels allocation metadata as a topology gap.

- **Allocation identity**: one file-global object journal contains standard `0x60` row tags, positional `54` vertex identities, analytic-surface targets, and `b5 03` and `e5 0d 03` object ids. Equal values in these lanes name the same object. Stored `05 08 01` coordinate row `i` belongs to positional roster identity `i`. This is creation and registration order.
- **Occurrence identity**: the face-local objects (loop members, support occurrences, pcurve occurrences, coedge uses); this layer holds the topology.
- **Geometric definition**: the exact curve/surface/endpoint an occurrence evaluates to.

The occurrence graph and geometry determine an analytic BREP up to isomorphism. Graphs with the same edge-endpoint incidence and coordinates represent the same BREP even when their vertex and edge tables differ in order. The persistent allocation index identifies serialized rows and tags.

---

## 3. Container layout

### 3.1 Outer `V5_CFV2`

```text
0x00..0x07  magic            = "V5_CFV2\0"
0x08..0x0B  directory_offset = u32 BE   # file offset where the trailing stream directory begins
0x0C..0x0F  directory_length = u32 BE   # that directory's byte length
0x10..0x17  fill_ff          = ff * 8
0x18..0x37  fill_00          = 00 * 32
0x38..0x3F  hdr_flags        = 8 raw bytes (not constant)
```

The two u32 fields form a big-endian directory offset and length pair: `directory_offset + directory_length <= file_size`. The region `[directory_offset, directory_offset + directory_length)` is a `CATIA_V5 CB0001` stream directory with a `CB__END` sentinel. Streams can follow the directory. It uses the inner-directory descriptor grammar (§3.4), except that outer-directory physical offsets are measured from file offset 0.

The outer logical stream named `Data` carries model-container declarations. An admitted declaration at offset `r` stores a `u32le` at `r+0`, a `u32le` at `r+4`, and a `u32le` at `r+24`. The decoder selects a stream from the declaration identifier, not from those three words. The word at `r+4` is the length of the complete declaration in units of eight bytes. The table identifier is a `u32le` at `r+8` whose value is `0x00030001`, `0x00040001`, or `0x00050001`. Its high half is the number of blocks of the declaration, and the first block starts at `r+16`. The ordinal is a `u32le` at `r+12`. Bytes `r+16..r+24` are `01 00 6c 00 02 00 00 00`. The `u32le` at `r+28` is zero. Bytes `r+32..r+36` are `02 00 81 20`. The `u32le` at `r+36` equals `ceil((n1+n2+2)/8)+1`, where `n1` and `n2` are the byte lengths of the two names. Starting at `r+40`, two nonempty printable-ASCII NUL-terminated strings name the concrete container class and its base class. Zero padding extends that pair through `8*ceil((n1+n2+2)/8)` bytes, and the next eight bytes are `03 00 f7 00 03 00 00 00`. The following 16 bytes store the declaration identifier. These parts end at `r + 64 + 8*ceil((n1+n2+2)/8)`. Ordinals are local to their declaration group and may restart later in the stream.

The three blocks of the frame are the class block, the name block, and the identifier block. Each later block is `<ordinal:u16le> <code:bytes[2]> <units:u32le> <content>`, and `units` is the length of the block in units of eight bytes, with its eight-byte head. The blocks close at the length of the declaration. The code `FC 3F` marks a block that holds the content of the container. The code `C0 20` marks a block that holds properties of a container whose content is in another place.

A declaration of table `0x00030001` is published when that frame holds. A declaration of table `0x00040001` or `0x00050001` is published when that frame holds and the declaration identifier selects one logical stream, or when the blocks close and one of them holds the content of the container. A framed declaration that has neither does not change the document kind.

`CATPrtCont` declares either `CATProdCont` or `CATFeatCont` as its base class. `CATProdCont` declares `CATFeatCont` as its base class. These ordered string pairs encode class ancestry. A base-class declaration supplies no ownership edge between serialized object graphs. Graph ownership requires a selected physical stream that uniquely contains the graph's complete extent.

Concrete container classes declared in the outer `Data` stream identify the V5 document kind in declaration order. `CATPrtCont` identifies a part document (`.CATPart`). Otherwise `CATProdCont` or `CATMechProdCont` identifies a product document (`.CATProduct`). Otherwise `CATDrwCont` identifies a drawing document (`.CATDrawing`). Otherwise `CGMGeom` or `CATSeeBodyCont` identifies a part document. Otherwise `CATShapeCont` or `CATSmaCont` identifies a shape document (`.CATShape`). An outer stream directory that catalogues `SceneGraph` without `Data` and `MainDataStream` identifies a standalone graphical representation cache (`.cgr`). When no concrete class has decided, an unframed `CATPrtCont`, `CGMGeom`, or `CATSeeBodyCont` in that `Data` stream still identifies a part, and an unframed `CATProdCont`, `CATMechProdCont`, or `ASMPRODUCT` there identifies a product. A declared product or drawing class wins over a declared geometry class; a geometry marker in the unframed fallback still wins over a catalog string that contains `ASMPRODUCT`.

The declaration identifier has four big-endian `u32` words. Its metadata stream name is `{w0:x}_{w1:x}_{w2:08x}_{w3:x}`. The length-framed directory name stores a `u16le` byte length, UTF-16LE text, a two-byte NUL, and one zero padding byte before the descriptor. The length includes the NUL and excludes the length cell and padding. The complete name frame lies after the preceding descriptor and its extents.

The metadata property table starts with `total_size:u32be`, `identity:u32be`, and `count:u32be` (12 bytes). Each counted record starts with `size:u32be`, `identity:u32be`, `value_type:u16be`, and `value_bytes:u32be` (14 bytes). The record size is 14 plus `value_bytes`; the records close at `total_size`. Type 2 stores an even-length UTF-16BE value ending in NUL. The content-reference table is a set of type-2 records in any order: one `0003` plus `CATStorageProperty`, at most one `0003` plus `CATPropertySets`, and one or more unprefixed `Cont_` names. Because each declared container carries its own `CATStorageProperty` and at most one `CATPropertySets` child stream in the flat outer directory, repeated descriptors of those two metadata stream names are normal container structure rather than a duplicate-stream ambiguity; conflicting summaries and document identities across them are reported separately by `source.summary-ambiguous` and `source.document-name-ambiguous`. Multiple descriptors sharing any other named outer stream (such as `CATPreview` or `Data`) with differing content are reported as `source.outer-stream-ambiguous`, whereas identical duplicates do not conflict. The content stream name is `Cont_` plus the metadata stream name, and the table holds it one time. Each other `Cont_` name is the name of another declared container. Such a name selects no content and need not name a directory stream. All text ends in UTF-16BE NUL. The content stream name exactly selects one length-framed directory descriptor. Numeric table and property identities supply no graph ownership edge. The graph's complete physical extent must lie in the selected content stream; the UUID metadata stream is not its graph storage.

A `CATSeeBodyCont` visible-body list is
`<count:u32le> <number:u32le[count]>`. The stream is exactly five such lists.
The first list names the groups that the part shows, and each of its numbers
is positive. The other four lists do not select a body, and each of them can
have a count of zero. The first list does not resolve when the five lists do
not close at the end of the stream.

In an object stream of common-form A8 and B5 frames (§6.7), a number is the
object id of a class-`5b` frame. In a stream of consolidated A- and B-family
records, a number is an allocation end. Each allocation end selects an A- or
B-family class-`5b` frame
with flag `13` in the declared `CGMGeom` stream. The allocation counter starts at zero
at the beginning of its contiguous allocated record sequence. A compact
`4n+1` or `4w` header integer advances that counter by `n`. A `4n+3`,
`06 <u8>`, `0a <u16le>`, or width-4 `0e <u24le>` header steps the counter
backward by `n+1`. In the identity dialect every width-4 header stores
the allocation end as a little-endian `u32` identity, and the counter takes
that identity when it is greater than the preceding end. An identity list
number also selects the unique class-`5b` flag-`13` frame whose width-4
header identity equals that number. The list
selects visible result bodies independently of the current feature.
A selected class-`5b` frame with an owned-child reference zero can own the
adjacent class-`65`/`60`/`61` body chain.
A resolved list names one set of those frames. The decoder omits every other
class-`5b` flag-`13` frame on the same source. A body root and a backward
root follow that omission. The omission is the stored selection. A stream
keeps the group of an earlier state of a body when a later feature replaces it,
and such a group can share vertices, faces, or its complete boundary with a
named group. A display span (§3.6) whose allocation end is that of a
class-`5b` group draws a named group, and a hidden body or set has no span. No
record thus tells the group of a hidden body from an earlier state, and the
decoder transfers no group that a non-empty list does not name. The decoder
counts each omitted valid class-`5b` flag-`13` body root on the same source
and charges `topology.unselected-bodies-retained`, stating that assumption; the
native records stay retained. The decoder
maps the list first through compact header widths, then through signed header
deltas, then through width-4 identity tokens. The list is unresolved when two
allocation windows of the accepted journal name different sets, or when no
journal and no unique identity-token map covers the allocation ends.

The list names everything that the part shows, and not only result bodies. A
named group is a result body unless it is one of these groups:

- a point group: each member is a class-`64` or class-`5d` frame;
- a datum plane: its class-`61` sheet holds only class-`5f` faces with flag
  `83`;
- an axis system: three class-`27` planes and then three class-`0e` axes are
  the six frames before its class-`5b` frame, and its class-`61` sheet holds
  one face on each plane.

A class-`5e` edge with flag `83` is the edge form of a datum. No result wire
uses it.

Two named groups are two bodies, also when all their vertices coincide. The
part shows both. A list with a count of zero shows no body. Each class-`5b`
flag-`13` frame of the source is then a hidden body, and no wire edge is a
result.

In an object stream, a class-`5b` group owns its class-`5f` faces through
class-`65`, class-`60`, and class-`61` rosters. A group is one body, and its
faces, loops, and edges close without the records of the other groups. A group
that does not close gives up only its own faces. When the list names groups of
the stream and none of them owns a face other than a datum face, the one group
with a class-`65` roster is the body, and it is hidden. The decoder charges
`topology.b5-hidden-body-assumed` for that body. Otherwise, each closed
class-`5b` body group that the list does not name is omitted, and the decoder
charges `topology.unselected-bodies-retained` with that count, stating the
assumption that each omitted group is an earlier state or a hidden body; the
stream bytes stay retained.

### 3.2 Inner `V5_CFV2`

The nested stream store is the content of one stream of the outer directory. The content starts with `V5_CFV2\0`, a big-endian catalog offset `A`, a big-endian catalog length `B`, eight `ff` bytes, and eight zero bytes. `A` and every extent offset of the store count bytes of that logical stream. The outer directory can give the stream in several extents, in any file order. The decoder thus reads the catalog and each nested stream through the logical order of the outer stream, and one nested extent can continue in another outer extent.

At catalog offset 165 the entry-0 discriminator is the byte `01`, a big-endian u32, and a big-endian zero. The value 94 names an embedded document, which is not the stream store. When several outer streams hold a store, the store that catalogues a `MainDataStream` and a `SurfacicReps` is selected, and otherwise the first one in directory order.

When no outer stream holds a store, the fallback header is the first nested magic after byte 8 whose catalog magic lies exactly at `diroff`:

```text
inner  = first "V5_CFV2\0" after outer byte 8
A      = u32be(inner + 8)    # directory offset-delta
B      = u32be(inner + 12)   # directory length
diroff = inner + A
```

The store catalogues fragmented named streams. Reconstruct each logical stream from its extents. An inner-body-without-directory store catalogues `SceneGraph`. A float-packed inner-no-FBB store catalogues `MainDataStream`, `SurfacicReps`, and `SceneGraph`. A consolidated journal whose class-`27` records use a 41-byte payload of 24 zero bytes, one selector, and two binary64 values equal to `1` is the reference-plane complex. The selectors are `ee`, `dd`, and `f3`, in that order. A later record may repeat `dd`. Each class-`5f` face of that journal has flag `83`, the flag of a datum face (§3.1), and payload `82 1d 03 01 00`. Each class-`5b` group of that journal has flag `13`. That complex is the principal planes through the origin. It is not the part body. The same three planes occur as `b5 03 27` records whose origin is the coordinate origin and whose directions are the coordinate axes.

### 3.3 FINJPL segments

`FINJPL  ` (two trailing spaces) marks named stream blocks after the outer preamble. The four bytes after the marker are the big-endian type word. When the following bytes are `<name_length:u32be> 00 <printable-ASCII name>`, they define the segment's primary name. Let `D = u32be(file+0x08)` and `P = u32be(file+0x0c)`. The outer body is `[64, D)` when any of these holds: bytes `0x10..0x17` are `ff` and bytes `0x18..0x37` are zero; byte `0x10` is a big-endian catalog offset that points at `CATIA_V5 CB0001\0` inside `[64, D)`; or bytes `0x10..0x37` are zero, `P > 64`, and a `FINJPL  ` marker lies in `[64, P)`. Otherwise the outer body is `[P, D)`. `P` stays the trailing directory length. Each segment starts and ends inside the outer body. It ends at the next `FINJPL  ` marker or at `D`, and its complete bounded bytes are retained under their offset, type, family, and optional primary name. Bytes from `D` to the end of the file are not segment markers or segment payload.

E5 selection has no field selector. Let `S` be the start of the outer body. Let `Q` be `P` when `P` lies in `[S, D)`, and `S` otherwise. Let `M` be the first `FINJPL  ` marker at or after `Q`, or `D` when no such marker exists. The preamble candidate is `[Q, M)`. Bytes in `[S, Q)` are named segments; they are not preamble records. The zero-entity ordinal walk and this E5 candidate start at `Q`, so a marker in `[S, Q)` cannot renumber the declared walk. A candidate is coherent when its complete range contains at least ten records in one declared-stride walk; the walk may cross only complete `05 08 01` vertex rows between records. If the preamble is coherent, select `[Q, M)`. Otherwise select the unique candidate segment that starts at or after `Q` and has the largest coherent walk. A segment with type `0x0000008e` wins an equal-count tie. Any remaining tie or absent candidate leaves the E5 range unselected. The outer directory can list the E5 container stream in extents that the file does not store in logical order. The records then follow the logical order: the decoder concatenates the extents of the unique listed stream that contains the selected range, and a record frame can cross an extent boundary. The assembled stream replaces the physical range when its coherent walk is not shorter.

Each length-closed `7C08` object graph retains the identity of the FINJPL segment that completely contains its framed extent. A graph before the first FINJPL marker has no segment identity. Segment containment is physical scope; references can cross segment boundaries.

The outer directory stores the preview stream as `CATPreview`. The stream starts with a four-byte zero prefix (`00 00 00 00`), followed by a complete JPEG marker stream from `ff d8` SOI through `ff d9` EOI when a preview is present. The JPEG start-of-frame segment supplies pixel width, height, and component count. A four-byte zero stream without a JPEG carries no preview. A preview can span multiple non-contiguous outer-directory extents; its logical byte stream holds the prefix and JPEG in `log_off` order.

The outer directory stores document property sets in the `CATPropertySets` stream. The stream opens with a seven-byte header: a three-byte byte-order marker (`01 01 00` for little-endian or `00 00 01` for big-endian) and a `u32` set count. Each set starts with a `u16` byte length and a UTF-8 set name. The `CATPreview` marker set has no property count and no properties. Every other set continues with a `u32` property count and that many properties, each storing a `u16` key length, a UTF-8 key, a `u32` type code, and a typed value:

| Type code | Layout |
| --- | --- |
| `2` | `u16` |
| `3` | `u32` |
| `4` | `u16` |
| `7` | `u8` |
| `12` | `u32` item count, followed by items of `<type_code:u32> <value>` |
| `13` | `u32` byte length, followed by raw bytes |
| `14` | `u32` byte length, followed by UTF-8 text bytes |

The `CATSummaryInformation` set holds document-level save metadata. `LastSaveVersion` and `FirstStreamed` store ASCII values delimited by `<Version>`/`/<Version>`, `<Release>`/`/<Release>`, `<ServicePack>`/`/<ServicePack>`, and `<BuildDate>`/`/<BuildDate>`, with optional `<HotFix>`/`/<HotFix>`, or an untagged text string. `LastSaveVersion` is authoritative for the release that saved the document; `CNEXTINFOS` can hold an older release. `MinimalVersionToRead`, `CATBuildLevel`, and `Author` store type-`14` text. `OMBDocument_0001` stores a type-`3` Unix save timestamp in seconds. `CATUserProperties` holds type-`14` user-defined text properties. Container-level `CATPropertySets` streams hold container sets such as `CATProjectFlags` and `CATPDMInformation` and do not hold `CATSummaryInformation`. Completed sets remain valid when trailing padding follows the declared set count or when the stream ends cleanly before an omitted trailing set. When records state one property more than one time, the first stated value in directory order stays, and `source.summary-ambiguous` names each property whose records disagree. Source-metadata text fields (`last_save_version`, `first_streamed_version`, `first_streamed_build_date`, `minimal_version_to_read`, `build_level`, `author`, `user_property_<key>`, `document_name`, external references, and FINJPL segment names) omit control characters and report `metadata.header-controls-omitted`.

A project-flags segment in the file image stores a document-name block as the atom sequence `34 12 "CATStorageProperty" 80 01 00 00 00 00 22 0c 00 00 00 34 01 01 00`, `34 10 "CATUnicodeString" a0 02 00 00 00 00`, `34 05 "CATIA" 9f a0 02 00 00 00 00`, then `34 <length:u8> <ASCII name> 9f`. When the bytes after `9f` are `3b 10` and sixteen zero bytes, the block is the document's own save-time name. A nonempty `name` ends in `.CATPart`, `.CATProduct`, `.CATDrawing`, `.CATShape`, or `.cgr`, compared case-insensitively. An empty `name` stores no save-time name. The first nonempty name of such a block, in segment order, is the root definition's source name and the source attribute `document_name`. When a later block states another nonempty name, `source.document-name-ambiguous` reports it. A file with no such block contributes no save-time name. A segment that starts before the outer body still stores this block. The save-time name is not an instance prototype (§3.7).

A `name` with one of those endings, whose tail is neither those sixteen zero bytes nor the atom `00 34 <length> "__NULL_POINTER"`, is an external CATIA document reference. Each reference retains the target-string offset and the identity of its containing project-flags segment.

The outer stream `CATDocumentProperty` does not carry `PartNumber`, `Nomenclature`, or `Revision` as framed text (CN-4565).

### 3.4 Nested-container stream directory

```text
file[diroff : diroff+16] == "CATIA_V5 CB0001\0"
directory region = file[diroff : diroff+B]      # ends with "CB__END"
```

Per descriptor header at offset `ds` (found by a self-consistency scan):

```text
ds+0x0c : logical_stream_length  (u32be)
ds+0x50 : extent_count k         (u32be)
ds+0x54 : k extent structs, 20 bytes each:
            phys_off u32be   # measured from the inner magic
            phys_len u32be
            log_len  u32be
            log_off  u32be
            trailing_word u32be
```

A candidate is a descriptor when every extent validates: `inner + phys_off + phys_len <= filesize`, `phys_len != 0`, `log_len == phys_len`, `sum(log_len) == logical_stream_length`, and the extents in `log_off` order cover the logical stream from offset 0 without a gap or an overlap. The directory can store the extents of a stream in any order. A logical stream is the concatenation of `file[inner+phys_off : inner+phys_off+phys_len]` over the descriptor's extents in `log_off` order. The decoder reads a stream only when its logical length is at most the file size. This limit applies to each stream by itself; different streams can share bytes of the file. `inner` is the nested `V5_CFV2` magic. When the outer directory gives the store in several extents, the offsets count bytes of the logical outer stream (§3.2). The standard descriptor form has `00 00 00` at `ds-3..ds`: a two-byte UTF-16LE name terminator followed by one padding byte. Its name is the complete run of pairs `<printable-ASCII-byte> 00` immediately before that tail, with at least three characters. When the run begins with a `u16le` length cell whose value equals the remaining run bytes plus the two-byte terminator, the cell is not part of the name; a name of 15 to 62 characters has a printable cell. The legacy descriptor form starts its name at `ds+0x10`; the name has the same UTF-16LE terminator, and every byte from the terminator through `ds+0x50` is zero. A descriptor with neither complete name form has no name.

The trailing word is reserved in the zero directory form: every extent stores `0`. In the ordinal directory form, extent `i` stores `i + 1` within its descriptor, giving the sequence `1, 2, ..., k`. All descriptors of a directory use the same form. The word does not control a content transform or logical placement; reconstruction uses only the four offset and length fields. Retain the raw word, including unrecognized values, without changing structural extent admission. A fresh zero-form directory emits zero for each extent; a preserved ordinal-form directory emits its descriptor-local one-based ordinal.

Container inspection reports the retained words in logical order as an ordered comma-separated list of eight-digit hexadecimal values in the `extent_words` attribute.

The descriptor names include `MAIN`, `MainDataStream`, `Header`, `SceneGraph`, `Describe`, and `SurfacicReps`. `MainDataStream` contains the topology spine, including FBB groups, `05 08 01` vertices, and `30 04 04` loops. `SurfacicReps` contains analytic surface and curve kind markers and trim records. Extents for these streams can interleave physically. The BREP stream is admitted only when the directory has one uniquely largest `MainDataStream` descriptor and one uniquely largest `SurfacicReps` descriptor by logical length. Names are exact; a repeated maximum or a non-canonical alias leaves the BREP stream unselected.

### 3.5 `SurfacicReps` parallel F/E/V roster

A parallel representation of faces/edges/vertices indexed by the same topological tags as the BREP spine.

- **Vertex roster:** trailing run of 7-byte records `54 <tag_u32le> 00 00`, with unique, strictly increasing tags. Roster row `i` names counted vertex-coordinate row `i`; edge endpoint identities use these tags directly.
- **Freeform surface cores:** `<tag_u32le> <mid> <10×f32le> <sign_i8>` (47 bytes), `mid ∈ {00 00, ff ff}`, `sign ∈ {+1=0x01, −1=0xff}` (per-face orientation). The ten f32 are `f[0:3]` AABB center, `f[3:6]` AABB half-extents, `f[6:9]` bounding-sphere center, `f[9]` bounding-sphere radius of the **trimmed** face; the per-coordinate containment `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` holds within five binary32 ulps at the largest magnitude among those four coordinate fields (a larger violation is invalid; the AABB-corner-containment reading does not apply). These cores interleave in face order with analytic surface records (`00 33 <kind>`) at non-uniform stride; a fixed 47-byte stride spans only the freeform prefix before the first analytic record. A core whose mid-bytes are `ff ff` uses the same bounds and sense layout. The decoder charges `geometry.freeform-core-mid-bytes-assumed` when it admits that mid-byte form.
- **Analytic surface cores:** each `00 33 <kind>` carrier parameter body is followed by the same ten-f32 trimmed-face bounds and one orientation byte. The same five-ULP per-coordinate containment rule applies. The bounds begin at marker-relative `+3` for plane, `+27` for cylinder and cone, `+19` for sphere, and `+31` for torus.
- **Freeform curve rows:** `60 <tag_u32le> <disc> <face_ref> <face_ref>`, `disc ∈ {00 00, ff ff}` (count tracks the freeform-curve subset). The decoder charges `topology.curve-support-spline-form-assumed` when it admits a `ff ff` discriminator.
- **`01 00 04 00 <tag_u32le>` alias:** a freeform surface tag can have one matching fixed alias row. The four-byte little-endian lead value is `0x00000001`, `0x0000008e`, `0x0000008f`; grouped rows admit other retained leads through their closed allocation header. The third F1 byte is a one-based object-graph record ordinal and links the tag to design-history storage. The row does not name a consolidated `a5 03 34` carrier. Vertex tags carry no such alias. Bounded storage-property members use the separate framing in §7.6.

### 3.6 `MainDataStream` `BagRep` and `3DRep` scene tree

When `MainDataStream` begins with `A3 FF`, it stores a recursive `BagRep` (`0x62`) and `3DRep` (`0x95`) scene tree starting at byte offset 6. Each `BagRep` header begins with `04 FD FF` or `04 FF FF` within eight bytes of node start. The short header occupies 42 bytes:

- `marker` at `+0`: `04 FD FF` (3 bytes). The marker can also be `04 FF FF`. The remaining fields keep the same offsets.
- `has_sphere` (`u32be`) at `+3`: `0` or `1` when the marker is `04 FD FF`. The decoder admits any stored `u32be` at `+3`. A header whose marker is `04 FF FF` keeps the same field offsets.
- `reserved_a` (`bytes[21]`) at `+7`
- `entity_id` (`u32le`) at `+28`: `CATPrtCont` entity identity
- `kind` (`bytes[2]`) at `+32`: `FF 03`, `FF FF`, or `09 00`
- `vis_byte` (`u8`) at `+34`: `0` hides the node and `1` shows the node
- `reserved_b` (`bytes[3]`) at `+35`
- `child_count` (`u32le`) at `+38`

When `reserved_b` starts with `00`, the header occupies 42 bytes and `child_count` is the `u32le` at `+38`. When `reserved_b` starts with `01`, the header is longer: after `+38` a payload runs to `01 00 FF` or `02 00 FF`, and `child_count` is the `u32le` after that terminator.

Before each child entry, an optional `0x01` byte precedes the lead byte when the next byte is a lead and the byte after that lead is an opcode. A lead of `01` followed by an opcode is the child itself; the next byte is the span length and is not read as an opcode. The following opcode selects the child form. The lead byte can be `00`, `01`, `02`, `03`, `04`, or `07`:

- `0x62`: nested `BagRep` node starting at the byte after the opcode.
- `0x95`: `3DRep` span. When byte `+2` is `0xFF`, `length` is `u32le` at `+3`, `rstart` is `+7`, and `rend` is `+3 + length` (extended by four bytes when byte `rend - 1` equals `0xFF`). Otherwise `length` is byte `+2`, `rstart` is `+3`, and `rend` is `rstart + length`.
- `0x73`: span with the same length form as `0x95`.
- `0x64` or `0x78`: auxiliary span with `0xFF` at `+2` and `raw_len:u32le` at `+3`, `abs_len = (0x1_0000_0000 - raw_len) as u32` when `raw_len >= 0x8000_0000`, `rstart = +7`, and `rend = +1 + abs_len`.

Within a `3DRep` or auxiliary span, an allocation-end header begins with `04 FD FF` within ten bytes of `rstart` and occupies 32 bytes:

- `marker` at `+0`: `04 FD FF` (3 bytes)
- `has_sphere` (`u32be`) at `+3`: `0` or `1`
- `reserved` (`bytes[21]`) at `+7`
- `cgm_allocation_end` (`u32le`) at `+28`: matching `CATSeeBodyCont` allocation end in `CGMGeom`

An auxiliary span draws a line or a symbol of a reference element. Each offset is relative to the marker of the allocation-end header. A coordinate is in the model frame.

| Element | Fields |
|---|---|
| point | `kind` (`bytes[6]`) at `+32`: `FF FF 02 00 01 54`; `position` (`f32le[3]`) at `+46` |
| plane | `kind` (`bytes[6]`) at `+32`: `FF FF 02 00 01 56`; `center` (`f32le[3]`) at `+44`; `first_diagonal` (`f32le[3]`) at `+56`; `second_diagonal` (`f32le[3]`) at `+68`; `side` (`f32le`) at `+80` |
| line | `mark` (`bytes[4]`) at `+32`: `FF FF 02 00`; `ends_mark` (`bytes[4]`) at `+55`: `33 36 02 01`; `start` (`f32le[3]`) at `+59`; `end` (`f32le[3]`) at `+71` |

Byte `+36` of a symbol is the number of its parts, and byte `+37` is the kind of the first part. The center of a plane symbol is a point of the plane. The normal of the plane is the direction of `second_diagonal × first_diagonal`, and its horizontal direction is that of `first_diagonal + second_diagonal`. The symbol of an axis system has seven parts: its origin, its three axes, and its three planes.

`cgm_allocation_end` states no visibility. A shown span can be absent from the visible-body list (§3.1).

In an E5 body stream (§9), a class-`0x0d` reference bundle with payload `81 <body_ref> 01 00 00 00 03 00` immediately preceding its class-`0x01` body record (`bundle_id + 1 == body_id`) binds that body to the unique non-auxiliary `3DRep` span whose `cgm_allocation_end` equals `bundle_id - 1`.

Each `BagRep` node displays the `CATPrtCont` entity that its `entity_id` names. The ancestor chain of a representation span is the run of nodes from the root node to the node that lists the span. The deepest node of the chain that names a `MechanicalTool`, a `HybridBody`, a `GSMTool`, or an `Open_body` names the body or the set that the span displays. The span is shown where each node of its chain has `vis_byte` 1. It is hidden where one node has `vis_byte` 0. A hidden body or set (§7.4) has no node with children, so the tree holds no span for its records. A hidden body transfers with its geometry and with the visibility `false`.

---

### 3.7 Product structure

The product structure of a document is one object graph (§7.3) or one legacy run (§7.1): the first graph whose catalog names `_Component` and that stores a product definition, or else the first legacy run whose object records store a product definition. The records name each other by entity identity. Only a product document transfers the structure.

| Record | How the store names it | What it stores |
|---|---|---|
| definition | its `_RefProduct` field is its own identity, or it has no owner and it has a `_Component` field | the instances, in the `_Component` field |
| instance | a member of the `_Component` field of its owner definition | the component, in the head; the representation, in the `_BagRepsList` list |
| representation | the item of the `_BagRepsList` list of the instance | the `_Position` attribute; the shapes of a part, in the `_Reps` list |

The first definition in record order is the root product. A definition that an instance places is a sub-assembly or a component that the document stores. A definition that no path of instances from the root reaches places nothing. No definition is placed inside itself. A root product without an instance is an empty product, and the decode charges nothing for it.

A product has no part design. When the structure has a reading and no container of the class `CATPrtCont` stores a graph, the decode reports no unresolved modeling scope, no unresolved legacy run, and no line profile without a sketch. The line records of a product are the carriers of its connectors.

The graph of the product structure also holds the formulas of the product. That graph has no container, or its container is `CATProdCont`. The container `CATMechProdCont` holds the constraint records, `CATCtorProxyCont` the proxies of the connectors, `CATKweProxyCont` the proxies of the parameters of the components, `CATMaterialCont` the materials, and `CameraStartupContainer` the standard views. Each other container holds the data of another application. A container with one or two records holds no data: they are its root and an empty list. The decode charges `assembly.application-data-not-transferred` once with the number of the other container classes that have three or more records.

#### 3.7.1 Class and part number

In an object graph, the definition prefix of a definition or an instance is the compact form of §7.3.2. The second field of a definition is its part number. The second field of an instance is the part number that the component had when the instance was inserted. An instance does not follow a later change of that number. A prefix that is not the compact form names the part number by its first token and names no class.

In a legacy run, the class that the record head names is the part number: the own number of a definition, and the recorded number of an instance.

#### 3.7.2 Attributes

In an object graph, the attributes are the properties of the record (§7.3.3).

In a legacy run, the attributes are the text and real fields of the design record (§7.1).

`_InstanceName` is the name of an instance. `_PartNumber` is the part number of a definition. An instance without an `_InstanceName` text has no name.

| Attribute | Record | Value |
|---|---|---|
| `_DescriptionRef` | definition | text: the description of the component |
| `_Definition`, `_Nomenclature`, `_Revision`, `_Source` | definition | text: the descriptive property with that name |
| `_DescriptionInst` | instance | text: the description of the instance |
| `_ComponentActivationState` | instance | 1 where the instance is part of the product, 0 where it is not |
| `_ActivateBOM` | instance | 1 where the instance is part of the bill of materials, 0 where it is not |

A text that is empty or has only spaces states nothing. The decode reads the last two attributes in an object graph only. The meaning of the number 0 is the most likely reading (CN-4565F).

In an object graph, the `_AttrForLiterals` field of a definition or an instance lists the properties that the user added. A member is a value record (§7.3), or a record of class `ParameterSet` whose `Components` field lists more members. The `name` text of a value record is the name that the user gave the property. A value record without that text has its display name. A value record with a `RefRefLink` field repeats a parameter of another document and stores the value that the parameter had. Each of the two fields holds a list, or one entity in place of a list with one member.

#### 3.7.3 Component of an instance

In an object graph, the persistent identity slot in the head of an instance (§7.3) names the component:

| Persistent identity slot | Component |
|---|---|
| a token without a prefix | the definition of the same store that has the identity |
| a token with an `E5` prefix | the document link that the bytes of the prefix store |
| none, or the identity zero without a prefix | none |

In a legacy run, the object record of an instance names the component:

| Object record of the instance | Component |
|---|---|
| it has a prototype | the prototype |
| it has no prototype, and its type is an entity of the run | the type |
| it has no prototype, and its type is a link to another document than the link that is the type of the root definition | the type |
| another form | none |

A prototype is an unread link when it names no entity of the run that can be a component, or a stored identity of another form than a document link.

The classes of the product structure itself are types of one catalog document. That document types the root definition, and a component document is a different document. An entity that an instance names as its component is a definition when no entity owns it, also when it stores neither a `_RefProduct` nor a `_Component` field.

A document link is a stored identity (§7.3.4) that has a time and an entity name. The entity is the root definition of the other document. The token after the `E5` prefix of a document link is equal for all links to one document. In an object graph, a slot that names an entity that is not a definition, or that stores another identity, is an unread link.

A document stores its own identity: it is the identifier of a container declaration (§3.1) whose base class is `CATFeatCont`. A copy of a document keeps the identity and stores another time, so the identity and the time together name one document.

Instances with equal document links place one component. An instance whose head names no component states only the class and the recorded part number, and instances with equal classes and part numbers place one component.

#### 3.7.4 Placement

In an object graph, the `_Position` property is a list of twelve reals. The first nine coefficients are a 3×3 matrix and the last three are a translation in millimetres. The matrix is admitted only when it is finite, orthonormal, and right-handed. The occurrence transform stores the transpose of that 3×3 as its linear rows and the same translation.

In an object graph, an instance stands at the frame of its assembly when the graph stores each representation that the instance lists and no representation has the attribute. The placement is then the identity transform. The property table of such a representation must have no byte outside its properties. An instance states no placement when it lists no representation, when the graph does not store a listed representation, when a stored position is not a rigid transform, or when its representations store two positions.

A nested instance (§3.7.6) states what an instance inside a component has at one place of that component. Its representation can store a `_Position`, which replaces the position that the component gives the instance. The decode reads this position in the frame of the component that directly holds the instance (CN-4565D). A nested instance without the attribute keeps the position that the component gives. The activation states of §3.7.2 on a nested instance also apply to that place only.

In a legacy run, `_Position` is a list of twelve reals with the same meaning. The representations of the `_BagRepsList` list state the placement. The `_Position` field of a representation in the `_RepresentedBy` list is the position of the shape in its own document, and it does not place the instance. An instance without a representation, or whose representation has no such field or a field without a value, is read as a component at the frame of its assembly (CN-01). The decode then transfers the identity transform and charges `assembly.instance-placement-assumed` for each such occurrence. A loss that names an occurrence or a component definition has one entry for each assumption. A container-only read creates neither record. It charges one entry for each of these losses, with the number of assumptions. It does not select a path, and it does not charge `assembly.component-path-assumed` (§3.7.5). An instance states no placement when its stored position is not twelve reals or not a rigid transform, when its representations store two positions, or when the run does not store a listed representation.

#### 3.7.5 Transfer

| Source | Product definition |
|---|---|
| root definition | kind assembly; name and part number of the definition; path is the save-time name of the file (§3.3) |
| other placed definition | stored in the document; name and part number of the definition; kind assembly when it places an instance |
| document link | external; document identity is the 16 bytes and the time in hexadecimal; object is the entity identity; kind from the representation |
| unread link | external, without a document identity; one component for each distinct link |
| no component | external, without a document identity |

The representation of a part stores its shapes in a `_Reps` field, and the representation of an assembly stores none. In an object graph, a representation without that field has the kind assembly. An instance without a stored representation, or with a representation whose payload has a byte outside its fields, states no kind. In a legacy run, the object record of a part representation stores the `_Reps` field. A representation whose design record has the role `_Reps` and whose object record does not store the field has the kind assembly. A representation without the role states no kind.

The document stores the part number of an external component only as its instances recorded it. The decode transfers the number that the instance with the highest entity identity recorded, because that instance was inserted last, and charges `assembly.instance-part-number-assumed` once for the component definition when one of its instances records a part number. When the last inserted instance records none, the component has no part number. A component whose instances record no part number gives no charge. The component document states the current number.

The path of an external component is set only for a stored document filename: an external document reference (§3.3) whose stem equals the part-number stem, or a part number that is itself a `.CATPart`, `.CATProduct`, `.CATShape`, or `.cgr` filename. The path stays unset when two external components have the same stem, or when that stem is the stem of the file's save-time name. Where different stored filenames have the stem, the path is the one that gives the kind of the representation. Without a stated kind it is the only `.CATPart` or `.CATProduct` filename. Where this selects no single filename, the path is the first of the filenames that it admits, or else of all of them, and the decode charges `assembly.component-path-assumed` for the component definition. A single filename is the path also when it gives another kind. The kind that the representation of a document link states takes precedence. Where no representation states a kind, a `.CATPart` filename gives the kind part, a `.CATProduct` filename gives the kind assembly, and a component with another filename or without a filename has no kind.

The description of a definition is the description of its product definition, and the other descriptive texts are its bill-of-materials properties under their stored names. A user property of a definition is a parameter with the user's name and the stored value. The description and the user properties of an instance are attributes of its occurrence. `history.external-parameter-unlinked` counts the user properties of both that repeat a parameter of another document. A length there is in millimetres, and an angle is in degrees.

A nested instance is an override of the outermost occurrence of its path, with the position, the show state (§7.4), and the activation state that it states. Where two nested instances have one path, the first in record order has the override. The decode charges `assembly.nested-placement-assumed` for each of these positions. The entry names the outermost occurrence of the path, which holds the override, and its text gives the path of the nested instance. It charges `assembly.nested-state-not-transferred` once with the number of nested instances with a state that no override holds: the instance has no one path to a definition, an earlier instance of its path has other states, its bill-of-materials state is 0, or it is flexible (§3.7.6). It charges `assembly.activation-assumed` for the occurrence of each instance that has an activation state or a bill-of-materials state of 0, and for the outermost occurrence of each override that has an activation state of 0. The text of the second gives the path of the nested instance. The occurrence of such an instance is suppressed, or excluded from the bill of materials, and such an override suppresses the instance at its place.

Each instance is one occurrence in the definition that lists it. The decode charges `assembly.placements-not-transferred` once when an occurrence has no placement. It charges `assembly.component-link-unread` once when an instance has an unread link. It charges `assembly.instances-not-transferred` once when the `_Component` field names an identity without a record or an instance that places a definition inside itself, when that field has no reading, or when a definition without the field has a byte outside its fields. The `_Component` field of a definition or of an instance holds a list, or one entity in place of a list with one member. An empty list and the entity zero name no instance. A product container without a product definition charges `source.non-part-document-kind`, as do shape, drawing, and graphical-representation containers.

#### 3.7.6 Connections

A connection is a record of class `CONNECTION`. The second name of its definition prefix is the name of the constraint.

| Record | Field | What the field names |
|---|---|---|
| definition or instance | `_RepresentedBy` | its geometry records |
| geometry record | `_hasConnections` | the connections, in a list |
| connection | `_ToConnectorsFamily` | the connector families, in a list |
| connection | `_ShapeConnector` | the constraint record of the connection (§3.7.7) |
| connector family | `_ToConnectors` | the connectors, in a list |
| instance | `_Connectors` | the connectors on that instance, in a list |

The second name of the definition prefix of a family is `_Reference`, `_Related`, or `_Children`. A constraint between two elements has the families `_Reference` and `_Related`, and each family lists one connector. A constraint that fixes one component has the family `_Reference` only. A constraint that keeps components together has the family `_Children`, which lists one connector for each component. In a legacy run, `_hasConnections` identifies the connection records, whose class names can differ from `CONNECTION`.

A connection without the field `_ShapeConnector` and with a family of another name is no constraint. It holds the inputs of an assembly feature: a pattern, a symmetry, a split, or a Boolean operation. The decode charges `assembly.feature-inputs-not-transferred` once with the number of these connections (CN-4565B).

A family that lists no connector can name a published element. Its `_ToPublicNames` property is then a list with one text: the names of the instances from the definition to the component, and the name of the publication, with `!` between them. The name of an instance is its `_InstanceName` text. The document stores the instances inside its own definitions only, so a name below a component of another document has no record. A blank text and an unset text name no element. A family without a connector and without a published name has lost its element. A family that lists two or more names has no reading.

A connection belongs to the definition that its geometry record represents. A geometry record that represents an instance holds copies of the constraints of a flexible sub-assembly. The document of the sub-assembly stores the originals. A copy relates components at that one place of the sub-assembly, and the path of each of its connectors goes through that instance. The copy has the type, the value, and the orientation of the original. An instance with such a geometry record is a flexible occurrence. When the instance is a nested instance (§3.7.4), the copies transfer, but no override holds that the component is flexible. The instance counts in `assembly.nested-state-not-transferred`.

The component of a connector is the instance that lists it. When the `_Component` field of another instance names that instance, the listed instance stands for an instance inside a sub-assembly. The owners give the path from the definition of the connection to the component. The persistent identity slot (§3.7.3) of such a nested instance is a document link whose entity identity names the instance in the document of the sub-assembly, or an identity token that names another instance of this graph.

The persistent identity slot of a connector on a nested instance has the same two forms. A document link names the original connector in the document of the sub-assembly. An identity token names the original connector in this graph. The family of the original connector lists the proxy (§3.7.8) when the family of the copy lists none.

#### 3.7.7 Constraint records

The constraint records are in another object graph of the document. The catalog of that graph names the class `ConstraintASM` or `AsmBloc`. The `_ShapeConnector` field holds a stored identity (§7.3.4). Its entity name is the entity identity of the constraint record. In a legacy run, constraint records can also reside in the product graph itself.

The `ftype` field of a `ConstraintASM` record holds a stored identity (§7.3.4) that names the constraint type. The document of that identity is `09 DC 64 11 00 00 01 0B 35 DC 49 EA 00 00 00 01`. The name has two forms. An entity name is the number of the type. A prefixed name (§7.3.4) has the prefix `80 94 19 D2 00 00 42 8A 37 80 BB 56`, and its number names the type:

| Number | Prefixed name number | Constraint |
|---|---|---|
| 2 | `0x0004CE21` | offset |
| 4 | `0x0004D3D6` | coincidence |
| 6 | `0x0004D7CF` | surface contact of curved faces |
| 7 | `0x0004DA02` | surface contact of planes |
| 9 | unknown | point contact |
| 10 | unknown | line contact |
| 11 | unknown | angle |
| 13 | unknown | parallelism |
| 15 | unknown | perpendicularity |
| 16 | `0x0004FC88` | fix |
| 17 | unknown | annular contact |

The relation of the types 6, 9, 15, and 17 is the most likely reading: coincidence for type 6, tangency for the types 9 and 17, and perpendicularity for type 15 (CN-4565G). The decode charges `assembly.constraint-kind-assumed` once with the number of these constraints, and each joint keeps the stored type number as the option `catia:constraint-type`. Type 10 is a tangency. The relation of type 14 is unknown.

An `AsmBloc` record keeps its components together and stores no type.

Each other field of a constraint record names one value record. The suffix of the value record holds the value (§7.3).

| Field | Value |
|---|---|
| `values` | a list with one real: the offset in millimetres or the angle in degrees |
| `CstAttr_Orientation` | 1: the normals have the same sense; 2: the normals have opposite senses; 3: the constraint fixes no sense |
| `CstAttr_Reference` | 0: a fix constraint fixes the component in space |
| `Activity` | 0: the constraint is not active; a record without this value is active |
| `mode` | an integer without a known meaning |

A field that names no value record, or a value record without an integer, is an unread attribute. It is different from an absent field. In a legacy run, a field that holds an in-document descriptor (§7.3.4) can select a value record in the product graph whose class equals the field name. A constraint with an unread `Activity` is active, and a constraint with an unread `CstAttr_Orientation` or `mode` transfers without that value. The decode charges `assembly.constraint-attribute-unread` once with the number of these constraints. A fix constraint with an unread `CstAttr_Reference` does not transfer.

A fix constraint with the reference 1 holds its component relative to the other components. A fix constraint fixes nothing in space when it is not active, or when its component is inside another component.

The offset is the distance from the first plane to the second element along the outward normal of the first plane. When only the second element is a plane, the offset is the distance from that plane to the first element along the outward normal of that plane. The cosine of the angle is the dot product of the two outward normals. The orientation of an angle constraint does not change that rule.

#### 3.7.8 Connector geometry

The `_ToProxies` property of a connector family lists one stored identity (§7.3.4). Its entity name is the identity of a proxy. When the application string of the identity (§7.3.4) is empty, another document stores the entity. The product stores no geometry for such an element, also when a row of its geometry table has the same number.

The proxies are inline entity records with the lead `08` in the run of each graph whose catalog names `CATAsmCstProxy`. The body of a proxy after the record length is:

```text
proxy   := 08 <field> <field> [stamp] <identity> <identity> EA <entity:u32le> element [<count> link{count}] point
stamp   := FE F6 <bytes[16]> | <identity> <byte>
element := FE | <identity> E6 | <identity> E5 <length:u32le> <bytes[length]>
link    := <field> <identity>
```

`<field>` is a field token of §7.3.2, and `<identity>` and `<count>` are identity tokens of §7.3. The proxies of two graphs with one entity identity and different contents name no proxy.

The bytes of `element` are the stored identity of the picked element in the component document. An entity name is the entity identity of the element. Another name is a `u32le` and an ASCII label of a boundary cell. `FE` and `E6` state no element.

The point part has 38 bytes with an entity identity, or 34 bytes without one:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `A5 0D 00 00 00` | opening, little-endian coordinates, with entity identity |
| `+5` | `i32le` | side: 1, −1, or 0 |
| `+9` | 3 × `f64le` | a point on the element, in component coordinates |
| `+33` | `u32le` | entity identity |
| `+37` | `FE` | terminator |

The opening `A5 01 00 00 00` has the same 38-byte layout with `f64be` coordinates.

The short point part has 34 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `A1 0B 00 00 00` | opening, little-endian coordinates |
| `+5` | `i32le` | side: 1, −1, or 0 |
| `+9` | 3 × `f64le` | a point on the element, in component coordinates |
| `+33` | `FE` | terminator |

The opening `A1 01 00 00 00` has the same 34-byte layout with `f64be` coordinates.

The outward normal of a picked face is the stored normal of its plane multiplied by the side. A side of 0 does not change the normal.

Where no graph stores the proxy, the row of its number gives the carrier. The document then does not state the side of a plane.

The geometry table gives the carrier of each proxy. A `u32le` row count precedes the first row. The rows are contiguous, and the count is equal to the number of rows. Each row opens with 26 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `02 00` | row opening |
| `+2` | `u32le` | cell |
| `+6` | `u32le` | number of bytes after this field |
| `+10` | `00` | opening of the row body |
| `+11` | 8 bytes | time as `u32le`, and four bytes without a known meaning |
| `+19` | `04 00` | proxy marker |
| `+21` | `u32le` | entity identity of the proxy |
| `+25` | `01` | opening of the cell list |

The cell count follows as `u16le` in a row whose length has no bytes after the carrier name. Otherwise the count is `u32le`, and two or six bytes follow the carrier name. After the count come one `u32le` for each cell, `00 00 01 00 04 00`, and the carrier name as `u32le`.

The carrier name names a record between the start of the `FINJPL` segment (§4) that stores the table and the first row. The name is the record identity of an `E5 0D` record (§9) or a `B5` record (§6). When no such record has the name as its identity, the name is the absolute allocation address of a consolidated record (§3.1) in the first contiguous run of the segment. The low four bits of the kind byte of these `E5 0D` and `B5` records are 3.

| Carrier | `E5` class | `B5` class | Consolidated class |
|---|---|---|---|
| plane | `C8` | `27` | `27` |
| line | `64` | `0E` | `0E` |
| point | none | `02` | `02` |

An `E5` plane has the payload of §9, and a `B5` or consolidated plane has the payload of §6. A line payload is a point, a unit direction, `1.0`, and two parameter limits, all as `f64le`. A point payload is three `f64le`. The payload of an `E5` or `B5` line or point opens with `80`. The carrier is in the coordinates of the last component on the path of the connector.

#### 3.7.9 Transfer of constraints

A constraint between two elements transfers when each of its families has a connector with a path, a published name, or no element.

| Constraint | Elements | Joint |
|---|---|---|
| coincidence | two lines | `Concentric` |
| coincidence, or surface contact of curved faces | other | `Coincident` |
| surface contact of planes | two planes, or an element without a read carrier | `Coincident` |
| point, line, or annular contact | not two planes | `Tangent` |
| offset | at least one plane, or an element whose geometry the document does not store | `Coincident` with the offset; the plane is the first connector |
| offset | other, or the first connector is a plane without a side | `Distance`, with the absolute value |
| angle | two planes, two lines, or an element without a read carrier | `Angle`, in radians |
| parallelism | two planes, two lines, or an element without a read carrier | `Parallel` |
| perpendicularity | two planes, two lines, or an element without a read carrier | `Perpendicular` |
| fix that fixes nothing in space | one component | rigid `Motion` between the frame of the assembly and the component |

The resolved value of a connector is its carrier with the outward normal. Its pick names the path and the element, and it has the stored point on the element and the direction of a plane or a line. The name of the element is its stored identity, or else the published name, the number of its connector in the document of the component, or `connector#` and the number of its connector in this document. A connector without a read carrier, and the curved face of a tangency, transfer as the pick alone. An element that the constraint has lost transfers as a selection of nothing. The decode charges `assembly.connector-geometry-unread` once with the number of elements whose carrier the document stores in a form without a reading, such as a cylinder, a cone, or an edge (CN-4565B). It charges `assembly.connector-sense-assumed` once with the number of planes without a side, and takes the stored normal as the outward normal of each. The orientation gives the alignment of the joint: 1 is `Aligned`, 2 is `Opposed`, and 3 is `Nearest`. Another number, or the number 1 or 2 for elements that are not two planes with a side, is a native alignment. In a contact, an element without a read carrier is a plane, so the numbers 1 and 2 keep their meaning. An angle joint has no alignment. An `AsmBloc` constraint of two or more components becomes a `RigidGroup`. An active fix constraint with the reference 0 or no reference grounds the occurrence of a component of the definition. The option `catia:reference` keeps the reference of the other fix constraints. An active fix constraint with the reference 1 does not transfer. A constraint that is not active transfers as a suppressed feature.

The joints and the rigid groups are the members of one unordered group in the design scope of the root product. A constraint of an embedded sub-assembly names that sub-assembly as its component. A copy of a constraint for one place of a sub-assembly is a joint between components at that place. Each other connection charges `assembly.constraints-not-transferred` with the number of connections (CN-4565B).

### 3.8 Drawing structure

A `.CATDrawing` document stores its drafting hierarchy in a `CATDrwCont` `7C08` object graph (§7.3). The root `DrwDrawing` record lists sheets in `SheetList`. An accompanying `DrwStandard` record names the drafting standard in `StandardName` (such as `ISO`).

Each `Sheet` record names a `DrwFormat` record in `FormatSheet`, lists views in `ViewList`, and lists view placements in `ViewMU`. Its properties store `Scale` (positive dimensionless ratio) and `ProjectionMethod` (`0` for first-angle projection, `1` for third-angle projection). A `DrwFormat` record stores `FormatName` and links `FormatWidth` and `FormatHeight` `LENGTH` value records (§7.3); those values are stored in micrometres and convert to millimetres by multiplying by `1e-3`.

Each `ViewMakeUp` record links a `View` record in `View`, `Real` value records for sheet coordinates `X` and `Y` (millimetres) and `Scale` (positive dimensionless ratio), and an `ANGLE` value record for `Angle` (radians). Each `View` record links a `ViewName` record whose `PrefixRef` (when not `NO VALUE`) or `Prefix`, `Ident`, and `Suffix` string records assemble the view display name. Its properties store `Type`, `Lock`, and `HiddenLinesMode`.

A drawing that transfers its `DrwDrawing` structure emits neutral `Set`, `Sheet`, and `View` records without `source.non-part-document-kind`, `history.modeling-scope-unresolved`, or `geometry.brep-absent`. Unresolved `SheetList` or `ViewList` entries charge `drawing.records-unread`. Retained `DrwText`, `DrwDimension`, `ConstraintDRW`, and 2D curve/point records (`2DPoint`, `2DLine`, `2DCircle`, `2DArc`, `2DEllipse`, `2DSpline`, `2DParabola`, `2DHyperbola`, `2DCurve`) charge `drawing.content-not-transferred`.

## 4. Marker inventory

| Marker                                | Region                     | Meaning                                                                  |
| ------------------------------------- | -------------------------- | ------------------------------------------------------------------------ |
| `FINJPL  `                            | after outer preamble       | starts named stream blocks                                               |
| `7C 02`                               | outer preamble             | total-length-framed source-schema string catalog                         |
| `7C 05` / `7C 08` / `7C 09` / `7C 0A` | outer preamble             | entity table / object-graph root / object records / tagged-atom payloads |
| `7C D9`                               | outer preamble             | literal float-data bytes (not a framed record family)                    |
| `(30                                  | b0) 04 04 ff`              | inner body                                                               | face outer-bound (FBB) spine row marker |
| `10 24 04 ff ff 00 00 00`             | inner body                 | standard edge-table delimiter                                            |
| `05 08 01`                            | inner body / E5 areas      | 15-byte vertex XYZ record (3×f32le)                                      |
| `00 33 30`                            | inner body                 | surface-of-revolution kind tag (geometry in a `b2 03 2d` record)         |
| `00 33 32/33/34/35/38`                | inner body                 | plane / cylinder / cone / sphere / torus kind markers                    |
| `00 33 36/37`                         | inner body                 | line / circle curve kind markers                                         |
| `0x60`                                | inner body                 | per-edge curve-support / edge-incidence row prefix                       |
| `0x52`                                | inner body                 | per-edge curve row of a point-run store, without face references         |
| `a9 03`                               | outer preamble             | zero-entity native record family                                         |
| `E5 0D 03`                            | preamble or FINJPL segment | E5 native record family                                                  |

---

## 5. Standard nested `V5_CFV2`: topology spine

### 5.1 Positional binding

```text
trim_record[i] -> face_outer_bound_row[i] -> face i
edge_row[i]    -> edge i
vertex_row[i]  -> vertex i
```

Face identity is the native ordinal within the FBB row sequence.

### 5.2 Spine grammar

```text
face_outer_bound_group := ((30|b0) 04 04 ff <4 raw bytes>){N}  at stride 8
count_header := 01 <kind> <count_u8>  |  01 <kind> ff <count_u32le>
edge_table   := count_header(kind∈{0x01,0x02}) edge_row{count} [delimiter]
edge_row     := 02 <arity_u8> <payload[arity*W]>  where W is one unique width in {1,2,3}
delimiter    := 10 <F4> 04 ff ff <B> <G> <R>
vertex_table := count_header(kind=0x06) vertex_record{count}
vertex_record:= 05 08 01 <x_f32le> <y_f32le> <z_f32le>
```

Spine invariants: the face population is the unique largest contiguous stride-8 FBB run when no source-closed population join selects another governing run. Its four-byte marker is `(30|b0) 04 04 ff`; bit 7 of the leading byte is a form flag and does not change row ownership. Shorter marker runs are not members of that population. Equal-largest runs do not identify one governing face population. The spine holds one edge table of kind `0x01` or kind `0x02`, or a kind-`0x01` table and then a kind-`0x02` table. `W` is the one width in `{1,2,3}` whose walk ends on the counted vertex table. A delimiter follows each table. The high nibble of its second byte is a family digit of 1 or more, and the low nibble is 4. Both delimiters of one spine have the same family digit. The bytes `<B> <G> <R>` are a display color and select no grammar. A width-2 spine with two tables and family digit 2 is the full form. Every other spine is a compact form. A two-handle row is a complete boundary run. A longer row of the full form holds an endpoint port at each end and its boundary handles between them. A longer row of a compact form is a complete boundary run, or it has the layout of the full form. A row that begins `03 <n> 01` and stores `n` finite inline `xyz` binary32 points is not an edge-handle row. One nonempty kind-`0x01` table of those rows, closed by `10 24 04 ff ff 00 00 00` and followed by the counted `01 06` vertex table, is the straight-edge table of a planar solid when `SurfacicReps` holds one contiguous chain of that run's face count of plane records and a width-1 trim chain of the same count lands on the run. The planes within one binary32 ulp of every point of a row are exactly two; the ulp is taken at the larger of 1 and the absolute coordinates of the point and the plane origin. Face `i` takes the trim frame of record `i` and the plane record's bounding-sphere center when every trim record stores a frame and that reading closes; otherwise it takes the plane through that record's vertex-table handles when the distinct handle points are coplanar within eight binary32 ulps and that reading closes. Each plane normal is reversed when it points toward the vertex-table centroid, and the solid is rejected when that centroid lies within eight binary32 ulps of a face plane. Each face loop is the one degree-2 cycle of the edges on its plane, oriented so its Newell vector agrees with the outward normal. The solid is emitted only when every edge is used twice with opposite sense and the endpoint box equals the vertex-table box. The count-header kind of a `03 <n> 01` table is `0x01` or `0x02`. A two-point row stores the endpoints of one edge. When no `52` row states the curve (§5.5), a two-point row is a straight edge. A longer row stores those endpoints and interior samples of the same edge; an interior sample is absent from the vertex table. Kind `0x01` and kind `0x02` each store both forms. Two faces of one surface chain can share one analytic carrier. One kind-`0x01` table, one kind-`0x02` table, or a kind-`0x01` table followed by a kind-`0x02` table is the complete edge set of an analytic solid when `SurfacicReps` holds one unique contiguous chain of that run's face count of analytic records, every row endpoint is a vertex-table point, every sample of a row lies on exactly two of those faces within `2e-3` mm and inside the face AABB with coordinate allowance `max(2e-3 mm, 3·f32::EPSILON·scale)`, every longer row is a line or a circle of the same residual, each face is a set of degree-2 cycles of its rows, every edge is used twice with opposite sense, and the endpoint box equals the vertex-table box. A plane takes the trim frame of its face when a width-1 trim chain of the face count lands on the run and every plane trim stores a frame; otherwise it takes the plane of the samples of its incident rows at the plane record's bounding-sphere center. A cylinder, cone, sphere, or torus takes the stored §5.8 parameters. Each face loop is oriented so its Newell vector agrees with the carrier normal when that alignment is determined. An inner loop is reversed against the outer loop. The shell is oriented so every edge is used twice with opposite sense. Face sense is forward when the outer-loop Newell vector agrees with the carrier normal at the face AABB center, and reversed otherwise. When that center does not determine a carrier normal aligned with the Newell vector, the normal is taken at the AABB center offset along the Newell vector. A freeform core in that chain, a cone whose stored half-angle is rejected by §5.8, a longer row that is neither a line nor a circle, or a reading that does not close is not this solid (SN-4565B). When the display triangles bind the rows as the next paragraph states, that reading replaces this one. A compact standard table with no edge rows is not a topology spine. A vertex pool with no edge table is not admitted as this spine (SN-4565A). Edge-row payloads are big-endian handles with one uniquely selected width across the applicable table sequence. A two-handle complete row is one boundary segment. A full-form row with more handles stores endpoint ports around its interior boundary handles. The counted `01 06` table is the vertex coordinate source. Only the declared `05 08 01` rows in that table are vertices; identical signatures outside the counted table are payload bytes. The FBB row payload is constant across the run and carries no per-face tag. A table of kind `0x03` can follow the edge tables. It holds counted `05 05 01` rows of three binary32 coordinates and closes on an eight-byte delimiter whose bytes differ from those of the edge tables; no edge row names its points.

The display triangles of a point-run store name the two faces of every row. Every sample of a row is a vertex of the display mesh, so two mesh vertices with equal coordinates are one point. The trim chain that ends on the face run gives the triangles of face `i` in packet `i`, with coordinates from the visualization-point table before its marker (§5.4.4). The directed boundary segments of one face follow each row from its first sample to its last sample, and those of one other face follow it from its last sample to its first sample. The face pair of a row is that pair, the coedge follows the row on the first face and opposes it on the second face, and the boundary cycles of §5.3 are the loops. In `SurfacicReps`, one contiguous chain of face records, one `52` curve row per edge row (§5.5), and one `54` row per vertex are one surface population in this order. A store with several face runs holds one body per run. The runs and the populations of equal face, edge, and vertex counts pair in stream order. The reading is a solid when every face run of the stream has such a population and chain; every row has one face in each direction; no boundary segment is left; the edges join all faces of the run; the triangles hold a positive volume; every stored vertex ends a row; every vertex of a face triangle lies in the box of its face record; and every such vertex lies on an analytic carrier. The tolerance on a plane is `2e-3` mm. The tolerance on another carrier is the larger of `2e-3` mm and the stored chordal deflection of the chain. A cone record whose last parameter is not less than `π/2` stores no half-angle, and its point is a point on the axis. The cone is then the surface of revolution about that axis through the two face vertices of least and greatest axial coordinate; every other vertex of the face lies on it within `2e-3` mm. Its radius and half-angle are derived from the display mesh, and the decoder charges `geometry.point-run-cone-fitted`. A plane takes the frame vector of its trim packet, or the area vector of its triangles when the packet stores none, at the bounding-sphere center of its record. The face sense is the sign of the agreement of the triangle normals with the carrier normal. A freeform core names its carrier by its tag, as in §3.5; the face takes that carrier when it holds every vertex of the face triangles within the same tolerance, and otherwise it transfers its loops without a surface under `geometry.face-local-freeform-not-transferred`. A store that does not meet these conditions has the reading of the preceding paragraph (SN-4565B).

A source-closed surface population is a contiguous face-local surface-record chain ending at `0x60`, followed by one contiguous support table whose face references are less than that chain's face count. Each population's support references are local to that population. A source-closed FBB layout is one `(30|b0) 04 04 ff` run with a complete local trim chain, counted edge-table walk, and counted `01 06` vertex table. Its face, edge, and vertex counts are structural population keys. The layouts take the surface populations in source order. Each layout takes the first population after the population of the layout before it that has the same face and edge counts. A population that no layout takes has no boundary graph in the spine. When a later population also has the counts of a layout and keeps the order, the decoder charges `topology.surface-roster-sequential-assumed`. A layout without such a population admits no pair, and a spine with one layout admits no pair when several populations have its counts. Pairing keeps the local face, edge, and vertex namespaces of each population. A complete FBB-only layout without a source-closed surface/support partner does not supply standard carrier membership; a coherent E5 walk owns that route under §2.

### 5.3 Trim records (indexed triangle-mesh packets)

Each `0x4x` trim record precedes the FBB group and corresponds positionally to one face. **It is an indexed triangle mesh**; the face boundary is recovered by triangle-edge incidence cancellation, not from any stored coedge list. `kind = 0x40 | mask`:

| Bit    | Block                           |
| ------ | ------------------------------- |
| `0x01` | `A` independent triangles       |
| `0x02` | `B` triangle strips             |
| `0x04` | `C` triangle fans               |
| `0x08` | a 12-byte `3×f32le` unit vector |

```text
count(x) := <x:u8> | ff <x:u32le>
01 <kind>
[count(A)] [count(B)] [count(C)]
ff <N:u32le>
[vector 3×f32le  if mask & 0x08]
K[0 : B+C]  each count()
H[0 : N]    handles, BIG-ENDIAN, width family-dependent
```

The `A`, `B`, and `C` counts always use `count()`. For a width-2 packet, the
ordinary primitive-length lane may instead use one `u16be` value for each
`K` entry. This width-matched lane is not used by the packed `0x42` two-strip
form, which keeps its two `u8` lengths when `N <= 510` and `K0 + K1 == N`. A complete trim chain selects one
length grammar. Equal parses that produce the same records are one parse; two
different complete parses do not admit the chain.

Invariant `N == 3*A + sum(K)`. `N` is 0 exactly when `mask & 0x07` is 0. Such an empty packet, kind `40` or kind `48`, stores no triangle, and it keeps its place in the chain. Its face has no display triangles and no trim cycle. When a standard face run holds such a packet, the face takes its boundary from the edge rows, and the decoder charges `topology.empty-trim-packet-assumed`. The complete handle span must fit inside the containing input extent: `handle_offset + N·W` for ordinary packets, or `handle_offset + 2 + N·W` for the packed two-strip form. Handle **width is family-dependent** and is the only varying part: full-form standard meshing uses `u16be`; compact standard meshing uses the width selected by its one-table edge walk; FBB-only meshing uses the width selected by its two post-FBB edge tables. When a visualization-point table of §5.4.2 governs the chain, its entry count states the same width: one byte for at most 255 entries, two bytes for at most 65535, and three bytes above. Under the correct width, packets chain end-to-end with zero leftover and land exactly on the FBB spine offset, one packet per face; a wrong width desyncs at the first packet.

The trim handle lane is ordered as the `A` independent-triangle triples, then the `B` triangle-strip lists in `K[0:B]` order, then the `C` triangle-fan lists in `K[B:B+C]` order.

For kinds `49`, `4a`, `4b`, `4c`, `4e`, and `4f`, the optional vector is the face frame normal. Its three binary32 components must be finite and satisfy `|x²+y²+z²−1| < 1e-6`; this accepts binary32 round-trip error for a unit direction and rejects a non-unit frame. Frame vectors come only from complete width-selected trim chains. The edge tables after the face run give the handle width, and a run without readable edge tables takes the only width that reads its chain; incidental packet signatures outside those chains do not contribute. A single FBB face population uses its unique chain. When multiple FBB populations are present, each population is parsed independently and their vectors are concatenated in source order only when the total vector count equals the face-roster count; otherwise the governing single-population selection is used. A plane face takes the vector from its index-aligned trim packet. The vector includes the face orientation. The `SurfacicReps` sense relates the face to its serialized carrier chart. An independently stored plane chart composes its chart normal with the shell-member sense. Its face-roster carrier tag selects the `00 02 00 33 32` bounds record with the same tag. The ten f32 lanes of that record have the same trimmed-face AABB-center, AABB-half-extent, bounding-sphere-center, and bounding-sphere-radius semantics as a freeform surface core. The plane origin is the bounding-sphere center. Plane bounds record order does not define frame-vector binding.

Triangle expansion: independent `(H[3i],H[3i+1],H[3i+2])`; strips alternate winding by parity; fans pivot on `q[0]`. Boundary extraction emits directed edges per oriented triangle. A directed edge whose reverse is absent is a boundary segment; multiplicity-one segments form the exact ordered closed boundary cycles. At a vertex where more than one boundary segment leaves, each incoming segment continues with the outgoing segment reached by crossing the shared interior edges of that vertex's triangle fan; an incoming segment with no such continuation, or one whose continuation is already paired, leaves the face boundary unstated. **Loop count = boundary-cycle count**, with one outer cycle and one cycle per hole. Inner-hole loops require edge-row endpoint ports at their family-selected width. A face with no loop on a plane, cylinder, or cone is stated partial (`catia/topology.face-boundary-unstated`).

**`0x42 B=2` packed strip lengths:** a `0x42` packet with plain `B`=2 packs its two strip lengths as two `u8` bytes `K0,K1` only when both lengths fit in `u8` (`N <= 510` and `K0+K1==N`); otherwise it falls through to the standard `count()` length lane. When packed, a naive read of those two bytes as a `u24be` handle over-consumes one byte and desyncs; read them as two `u8`.

### 5.4 Physical-edge identity and port→vertex collapse

One trim-handle namespace spans the complete width-selected trim chain and its post-FBB edge tables. Equal handle values in different face packets or edge-table rows identify the same trim-mesh vertex. A full-form standard `u16be` edge row is a handle sequence `E = [p0, interior…, p1]`. The interior can equal a contiguous boundary run, forward or reversed; the terminal handles `p0,p1` are separate copies of the two corner handles that flank that run. A compact standard or FBB-only row contains the complete same-width trim-boundary run, including its endpoint handles; an arity-two row covers one boundary segment. Unequal handles do not prove different vertices, because one vertex can have several handle copies. Edge orientation comes from the trim boundary and the stored positions, not from a stored sense bit or the order of the two `0x60` face refs.

The row arity uses the table count form: values below `0xff` occupy one byte; `ff <count:u32le>` carries a widened cardinality. Long discretized boundary rows use the widened form.

The indexed visualization-point table of §5.4.2 gives the boundaries. A position is one distinct coordinate of the counted vertex table. A terminal handle of an edge row whose table entry is no stored coordinate selects the one position within `1e-3` mm of that entry. When no position is that near, it selects the one position within `1.5e-2` mm, and the decoder charges `topology.table-vertex-tolerance-relaxed`. A table binds when each terminal handle of each edge row selects one position. Among several tables that bind, the table that leaves the fewest positions unselected governs, and then the table that leaves the fewest faces open.

The positions divide each trim cycle of §5.3 into runs. A run is one use of the edge row that has the same two positions at its ends and the same table entries between them, in either direction. The rules apply in this order:

1. A row takes a run on each face that its `0x60` references name. It takes the one run with its positions and its entries. A row that repeats one face takes two runs of that face when both have its entries and they run in opposite directions. When one row and one run stay between two positions, that row takes that run, although their entries differ.
2. A row that repeats one face and has one use takes a second run. The second run is the one free run between its positions against the first use. A run through the entries of the row is selected before the others. When no free run goes through those entries, the selection charges `topology.repeated-owner-slot-inferred`.
3. The display boundary of a face can pass by a stored vertex. The face then has rows without a run and runs without a row. Those rows replace those runs. The rows and the other runs join end to end into closed boundaries, and exactly two of their ends meet at each position. A row runs against its use on the other face. Without such a use, the order in which the free runs pass the entries of the row gives its direction. Without shared entries, its direction is the one that closes the boundary. A boundary closes in both directions when no run and no use directs one of its rows. The faces whose boundaries all have a direction close first, because their rows direct the faces beside them. A boundary that then still has no direction runs along its first row, and the decoder charges `topology.boundary-direction-assumed` (SN-4565E).
4. Each run that stays free is a further use of the row with its positions and its entries. Two parts of a body that touch along an edge share one row, and the row names the faces of one part only. When no row has the entries of the run, the run takes the only row between its positions, and the decoder charges `topology.boundary-run-row-inferred`.

A use goes from the first position of its run to the last. The entries of a closed row give its direction. When those entries read the same in both directions, the use runs against the other use of the row.

A face with a free run or a free row transfers without a loop, and the decoder charges `topology.stored-boundary-open` (SN-4565E). The other faces keep their boundaries. A row that no boundary uses is a wire edge of the shell of its first face. A stored vertex that no row selects is a free vertex.

Several stored vertices at one position are different vertices. Two row ends that follow each other in a boundary belong to one vertex. The sets of row ends that this relation connects are the vertex fans. Each stored vertex at the position takes one fan, in table order, and the last vertex takes the fans that remain. Those vertices store the same three values and no edge row names a vertex ordinal, so this assignment is a gauge. The division charges `topology.coincident-vertex-fan-inferred`.

Within one FBB face group, physical-edge incidence classifies the body. A face component is closed when the uses of each physical edge run equally often in both directions. An edge where two parts of a body touch has two uses in each direction. A face without a transferred loop counts as the use that its rows name. A face on a sphere or torus that names no row is a closed component. A group containing only closed components is solid, one containing only open components is sheet, and one mixing closed and open components is general. Faces connected through a shared physical-edge row form one region and shell; disconnected face components form separate shells of the inferred body. Each shell has its own region, except a void shell that §5.4.2 nests in another region. An edge shared by separate groups invalidates the grouping.

A body whose edge rows bind no visualization-point table stores no other relation between a row and a coordinate. The order of the counted vertex table is creation order and binds no row. The faces of that body do not transfer, and the decoder reports them.

A native edge or support carrier binds a standard row only by equality between the standard row tag and the native object id. A native object with no equal standard tag remains unbound; endpoint incidence does not substitute it for another row. An E5 class-`0xff` record whose record id equals the row tag gives the row its start and end class-`0xfe` vertex references. This join does not use the selection of the E5 result bodies (§9), because the record id is unique in the stream. The order of the two references is not evidence for the direction of the row. When the terminal handles of the row select the same two vertices in the opposite order, the handle order is the row direction.

#### 5.4.1 Regular trim-motif vertex allocation

Regular-motif bodies serialize vertex allocation as a walk over the ordered trim packets. A column is `(H[0],H[1])` or `(H[N-2],H[N-1])`. Emitting a handle assigns the next `05 08 01` row on its first occurrence and reuses that row thereafter.

- Three opening `4a` packets emit `(packet2.first, packet0.last, packet0.first, packet2.last)` by column.
- The first `42,4a,42` group emits `(strip0.last, strip0.first, quad.first, strip1.first)` by column.
- Each following `4a` transition packet emits its first and last columns.
- A steady-state `42,4a,42` group with `quad.last == strip0.first` and `strip1.last == quad.first` names columns `strip0=(a0,b0),(a1,b1)`, `quad=(c,d),(a0,b0)`, and `strip1=(e,g),(c,d)` and emits handles `(a1,b1,b0,d,g,a0,c,e)`.
- A steady-state `4a,4a` connector emits `(packet1.H0, packet0.H2, packet0.H3, packet1.H1)`.

The walk is complete when its first-occurrence population equals the vertex-table count. Each edge-row endpoint port maps through this allocation. The mapping is valid only when every circle row having exactly two on-circle vertex rows maps to that same unordered pair. Face-local edge incidence then comes from the two `0x60` face references; each face decomposes into closed degree-two endpoint cycles.

#### 5.4.2 Indexed visualization-point allocation

The visualization lane can store a trim-handle-indexed coordinate table. The wide form is:

```text
ff ff 02 00 01 ff
entry_count:u32le
ff secondary_count:u32le
00 00 00 mode:u8
```

`count(x)` is one byte, or `ff` followed by `x` as `u32le`. `entry_count` and `secondary_count` each use `count()`. The diagram is that wide form. The [layout table](../layouts/catia.md) records the raw XYZ row as `indexed_visualization_point_row`. The tables of a part are the closed tables of the reconstructed `MainDataStream`, which can store one table across two extents. When that stream stores no closed table, they are the closed tables of the file image. Every use of a table in this document reads that one set.

A table can replace `00 00 00 mode` with an attribute prefix:

```text
01 00 01 k:u8
attribute:f32le[entry_count * k]
mode:u8
```

`k` is 1 or 2. Each attribute word is finite. The words are not coordinates, and their meaning is open (SN-4565). `mode` selects the coordinate coding that follows, as in the header without attributes.

For mode `1`, `coordinate:f32le[entry_count][3]` follows the header directly. Table entry `h` is the world-space XYZ coordinate of trim handle `h`. `secondary_count` is no greater than `entry_count`.

Mode `0` compresses repeated coordinate prefixes:

```text
control:u8[ceil(entry_count / 4)]
ff
scalar_count:u32le
scalar:f32le[scalar_count]
```

The scalar count uses `count()` as well. The wide form is `ff` followed by `scalar_count:u32le`. A one-byte scalar count occupies that place by itself.

Each control byte contains four two-bit codes from least-significant to most-significant bits. Codes reconstruct each table row from the preceding row:

- `0`: read X, Y, and Z;
- `1`: repeat X, Y, and Z;
- `2`: repeat X and Y, then read Z;
- `3`: repeat X, then read Y and Z.

The preceding row before row `0` is the origin `(0, 0, 0)`, so any two-bit code `0` through `3` can start the table. The decoder must consume exactly `scalar_count` values after reconstructing `entry_count` rows.

A display tessellation reads coordinates from one admitted indexed visualization-point table: table entry `h` is the world-space position of trim handle `h`, including a handle that is only an interior sample of a face. Entry, secondary, and scalar counts use `count()`, including a one-byte scalar count, and an attribute prefix is that header. The wide header is admitted when it is the only header of that form. When it is not, one exact `count()` table is admitted. Several exact `count()` tables are admitted when they store the same points. When several complete tables store different points, each complete face run selects one table. The run selects the unique table whose rows contain every coordinate of that run's vertex table. When several tables contain those coordinates, the run selects the nearest table that precedes the vertex table. Table starts and the vertex-table position are offsets in the reconstructed main data stream. A run that selects no table is omitted. When one table is admitted and the stream holds several face runs, a run reads that table when more than half of the coordinates of its vertex table are table entries; otherwise, when `MainDataStream` holds other closed tables, the run selects from all closed `MainDataStream` tables by the multi-table rule above, and a run that still selects no table is omitted and reported under `geometry.display-mesh-face-unmapped`. A `count()` token is a table when its walk closes with finite coordinates. Any other token match is ordinary data. Several complete tables that the face runs do not select, and that no declared trim chain below or of §5.4.4 reads, emit no tessellation, and the decode reports `geometry.display-mesh-table-unreadable`. Each complete face run emits one tessellation for each transferred body its addressed faces belong to, and one tessellation for the addressed faces that share no transferred body. Each addressed face is one triangle group in trim-record order. A point-run solid of §5.2 is one such face run: its width-1 trim chain supplies the triangles, and trim handle `h` still selects visualization-table entry `h`. The run keys its faces to one transferred body when exactly one standard face-ordinal group, or the point-run face-ordinal group, has the run's face count. A point-run spine whose solid did not transfer stays unbound, even when one standard group has the same face count. A run with another start still keys by that rule. A standard face group binds trim record `i` to face `i`. A point-run face group binds trim record `i` to face `i` when every nonempty record lies on the carrier of its face. When one does not, it binds a trim face to the unique transferred plane that holds every triangle vertex within one binary32 ulp of the larger of 1 and the absolute coordinates of the vertex and the plane origin. A trim face that lies on no such plane binds to the unique transferred face whose carrier holds every triangle vertex within `2e-3` mm and whose loop AABB holds those vertices within `2e-3` mm. The loop AABB is the box of the loop vertices and of each circular edge's axis-aligned extrema on the stored parameter range. Strip and fan winding follow §5.3. A triangle with a repeated handle is omitted. Consecutive handles of an edge-table row are the display segments of that edge. A face with a handle outside the admitted coordinate rows is omitted, and the decode reports `geometry.display-mesh-face-unmapped` with that omitted-face count. A face run whose edge walk closes, but whose trim chain or vertex table does not, is omitted the same way and the count is the run's face count. Edge rows whose width is not the width of a trim chain that does close are not that loss. A compact face mesh is §5.4.3. When the standard and FBB edge walks of §5.2 do not close, the display walk admits exactly one of two forms that use delimiter `10 14 04 ff ff 00 00 00`. A width-2 form is one counted table of kind `0x01` or `0x02`, that delimiter, and the counted vertex table. A width-1 form is a kind `0x01` table and a kind `0x02` table, that delimiter after each table, and the counted vertex table. The walk is admitted when exactly one of those two forms closes. A mesh emitted from that walk charges `geometry.display-mesh-delimiter-assumed`. When no face run emits a tessellation, a trim chain that states its own packet count supplies the run. The chain follows the marker `00 <form> 02 0a` of §5.4.4. Its table is the nearest closed table before the marker. The chain is the trim chain of a face run when the run has as many rows as the chain has packets and the last packet ends on the first row. That run needs no closed edge table and emits its tessellation as stated above. Its `chordal_deflection` is the stored sag. Other declared trim chains and an E5 surfacic face mesh are §5.4.4. An inner-body-without-directory `MainDataStream` stores no closed §5.4.2 table, no compact face-mesh node that §5.4.3 admits, and no triangle index block. Inner-body-without-directory surfacic-rep face meshes stay open (SN-4565C).

In both modes, the first and last handles of an edge-table row select that row's endpoint coordinates in trim-occurrence order. Multiple unequal handles can select bit-identical coordinates and thereby identify one logical vertex. A same-id object-stream edge record gives physical edge direction independently. When both relations exist, their unordered endpoint pairs must agree; the object-stream order remains the physical edge direction. One store can contain several tokens. A token is a table only when its declared extent is present and its walk consumes exactly the declared scalar count, with every reconstructed coordinate finite. §5.4 selects the table of a face run and states how an entry near a stored coordinate and several stored vertices at one coordinate select their vertices. A table row that is not a `05 08 01` row is not an additional vertex. Other modes use a different coordinate coding.

Each closed face cycle initially has an independent whole-cycle reversal gauge, including each outer and inner boundary of a multiply connected face. A closed edge is a one-coedge boundary whose start and end vertex are identical. Across a shell, the gauges are fixed by requiring the two coedge uses of every shared physical edge to have opposite traversal senses. The resulting Boolean parity system must be consistent across every connected boundary component; reversing a boundary reverses its coedge order, toggles every edge-use sense, and swaps each use's endpoints.

The parity system leaves one reversal gauge on each boundary component. A boundary component is the set of loops that shared physical edges join. The display triangles of a face set that gauge, because the stored triangle winding faces away from the material. This rule applies to every transferred face whose triangle group names it, in every storage family, after the planar and revolution winding repairs. The group can state its face, or the decoder can bind it to its face by §5.4.5.

The directed boundary of a triangle group is the set of its directed triangle edges without an opposite edge in the group. A face vertex takes the nearest boundary node within `2e-3` mm. A coedge votes when the directed boundary joins its two vertices with no other face vertex between them. The vote is with the triangles when the boundary runs from the start vertex to the end vertex of the coedge, and against the triangles when it runs from the end vertex to the start vertex. When the boundary joins the two vertices in both directions, the coedge follows the run that is nearer to the middle sample of its edge curve. A component uses these nearer-run votes only when it has no other vote. Reverse every loop of the component when all votes are against the triangles. Leave the component unchanged when it has no vote or when its votes contradict each other. A face without a triangle group turns with its component.

A face whose loops all belong to a component that the triangles decide takes its sense from the same triangle group. The sense is forward when the carrier normal at the centroid of the largest triangle has a dot product of at least `0.3` with the normal of that triangle, and reversed when that dot product is at most `-0.3`. The largest triangle is used because a short edge on a curved face can tilt a small triangle past the tangent plane. Leave the sense unchanged between those limits, when the height of the largest triangle is at most `2e-3` mm, when the carrier normal is degenerate, and when a NURBS carrier does not pass within the height of the triangle from its centroid.

A component without a vote from display triangles follows the stored sense of its planar faces. The largest-area loop of a planar face runs counterclockwise about the oriented surface normal, and every other loop of the face runs clockwise. A loop whose doubled area divided by its perimeter is at most `2e-3` mm encloses no width and has no direction. Reverse every loop of the component when each planar loop of the component runs the other way. Leave the component unchanged when it has no planar loop with a direction or when its planar loops contradict each other.

The display triangles of a closed shell face away from its material. In a solid body, a shell whose triangles enclose a negative volume bounds a void. Such a shell joins the region of the smallest shell of the body that has a positive volume and encloses it. This rule applies when the body has several regions of one shell each and display triangles name every face of the two shells. A shell that no such shell encloses keeps its region.

A standard face with one loop takes that loop as its outer boundary. A face carried by a plane, a cylinder, or a cone takes one outer loop and inner loops for the rest only when the loops are polygons in the carrier chart, one polygon has a strictly larger absolute area than every other, every other polygon lies strictly inside it, and no polygon touches or crosses another. The plane chart is the face frame. The cylinder and cone chart is unwrapped axial angle and axial height, and an inner polygon may be shifted by whole turns to the copy nearest the outer polygon. A loop whose unwrapped turn is a full period, a boundary that meets the axis, polygons of equal largest area, and an inner polygon that contains another inner polygon stay unclassified. A sphere, torus, spline, or any other carrier with more than one loop stays unclassified. The polygon of a standard loop has the start vertices of its edges, and on a plane also samples of its curved edges. A face of a point-run solid (§5.2) follows the same rule. Its polygons have the stored points of the edge runs, and on a plane each point is moved onto the plane.

#### 5.4.3 Compact face mesh

A compact face-mesh node starts with `04 04 fd ff`. Within the next 64 bytes the node stores `ff ff 02 00` and a `count()` of coordinate scalars, or `ff ff 00 ff` and `scalar_count:u32le`, or `ff ff 00` and a one-byte `scalar_count` other than `ff`. The [layout table](../layouts/catia.md) records the count-first header as `compact_face_count_first_header` and the one-byte count header as `compact_face_count_u8_header`. The scalar count is a positive multiple of 3. The vertex count is that scalar count divided by 3.

Within 48 bytes after the count, the node stores an 8-byte prefix and the header `a5 d4 68 53`. The prefix is `sag:f32le` then `angle:f32le`. The sag is finite and not negative. The angle is finite. The [layout table](../layouts/catia.md) records the prefix and header as `compact_face_mesh_prefix`.

The byte after the header is the coordinate kind.

Kind `01` stores `coordinate:f32le[vertex_count][3]`.

Kind `00` stores a 2-bit control table of `ceil(vertex_count / 4)` bytes, then `write_count:u32le`, then `scalar:f32le[write_count]`. Codes match §5.4.2. The preceding row before row 0 is the origin. A keep code writes no scalar and names the previous written row. A keep code before the first written row names the origin. The decoder consumes exactly `write_count` scalars.

Index width is 1 when the vertex count is at most 255, otherwise 2. A width-2 index is `u16be`.

A face record starts with color `20`, `30`, or `b0`. The mark prefix is `04 04 ff`. Color `20` or `30` stores `ff` after that prefix. Color `b0` stores four header bytes after the prefix. The flag at `+8` is `50` or `51`. The [layout table](../layouts/catia.md) records that header as `compact_face_record_header`.

A `51` record stores `02 00 33 32` at flag `+5` and `00 03` at flag `+49` when the record carries that tag. A `51` record that omits the tag stores `00 03` at flag `+47`. A `51` record may omit the color header. Counts `n_tris`, `n_strips`, and `n_fans` are the three bytes after `00 03`. An 8-byte trailer follows the counts. The triangle indices follow, then `n_strips` lengths and the strip indices, then `n_fans` lengths and the fan indices.

A `50` record stores `extra:u16le` at `+13`. The value `ffff` states an `extra` of 0. Any other `extra` is at most 256. The kind `00 00` sits at `+55 + extra`. Counts follow. A 2-byte trailer follows the counts. Indices follow as for `51`.

Strip and fan winding follow §5.3. A triangle with a repeated index is omitted. A record is admitted when the index walk ends at the next face record or one byte before it, every index is less than the vertex count, and no directed edge occurs twice in that face. A candidate start inside the closed walk of an earlier record is not another face record. Each admitted face that keeps a triangle is one triangle group, and its source identity is the ordinal of the face record in the node. An admitted record that keeps no triangle is not a group and not an omitted face. The tessellation is unresolved. `chordal_deflection` is the stored sag.

When the decode already holds a display tessellation from §5.4.2, it does not emit a compact face mesh. When the decode holds surfaces, every mesh vertex lies on one of those surfaces. A vertex that lies on no measurable surface fails the check, except when a transferred face has no measurable surface or the decode reports `topology.e5-face-unread`, and each stored vertex of the decode lies on a coordinate row of the node within 1e-3 mm plus the Euclidean length of the binary32 spacings of its coordinates. An analytic surface, a NURBS surface, and a swept surface are measurable. The distance to an extrusion is the distance to the profile, measured across the extrusion direction. The distance to a revolution is the distance to the profile in the half-plane of the axis. The distance to a rolling-ball surface is the distance to its section arcs. The distance from a vertex to a surface is within the stored sag plus the Euclidean length of the binary32 spacings of the three vertex coordinates. When the decode holds vertices, the box of those vertices lies inside the mesh box; in a decode with several bodies, the box of the vertices of one body can take that place: each lower bound of the mesh box is at most the stored lower bound, and each upper bound is at least the stored upper bound, within the stored sag plus the binary32 spacing of the mesh coordinate and the binary32 spacing of the stored coordinate. A decode that reports `topology.e5-result-unread` keeps the mesh without these checks. A compact node that admits no oriented triangle, or whose mesh fails either check, emits no tessellation, and the decode reports `geometry.display-mesh-compact-unreadable`. A face record that is not admitted is omitted, and the decode reports `geometry.display-mesh-compact-face-unread` with that omitted-face count. A node admitted through the one-byte count, color `b0`, or a `51` record that omits the color header charges `geometry.display-mesh-compact-form-assumed`.

#### 5.4.4 Declared trim-chain face mesh

A `MainDataStream` stores display coordinates in one or more closed `count()` visualization-point tables of §5.4.2. This walk applies to every store layout. It reads the tables of a stream that emits no tessellation through §5.4.2 or §5.4.3. An E5 part whose `MainDataStream` stores no closed table reads the file image. After a table, the stream stores the marker `00 <form:u8> 02 0a` and a `count()` of trim packets. The [layout table](../layouts/catia.md) records that marker as `surfacic_face_mesh_marker`. The four bytes before the marker are a finite non-negative `sag:f32le` when those bytes decode as such a value; otherwise the marker states no sag. A byte of the table is not part of a sag.

The trim packets follow §5.3. The table entry count states the handle width. The chain reads its declared packet count and ends before the next closed table. A width-2 chain uses `count()` primitive lengths in every packet, or `u16be` primitive lengths in every packet. Two readings that close on different packets admit no chain. Every handle is less than the table entry count. Trim handle `h` selects table entry `h`.

Strip and fan winding follow §5.3. A triangle with a repeated handle is omitted. Each nonempty packet is one triangle group, and its source identity is the packet ordinal in the chain. The tessellation is unresolved. `chordal_deflection` is the sag, and it is absent when the marker states none. A chain of empty packets displays nothing and reports no loss.

Each admitted table emits one unresolved tessellation. A counted `01 06` table of `05 08 01` rows is a stored B-rep vertex table. Every stored vertex of those tables lies on a mesh vertex within the corner reach: 1e-3 mm plus the Euclidean length of the binary32 spacings of its three coordinates, and at most 1 mm. Each edge of a tessellation has one or two uses. A shared edge has opposite orientation in its two triangles. Each triangle has positive area. A transferred face on an analytic surface, with at least three loop vertices more than 2e-3 mm apart, names the triangle groups that contain all its loop vertices within the corner reach. Every vertex of at least one named group lies on that surface within 1e-3 mm plus the Euclidean length of the binary32 spacings of its three coordinates. A face that names no group is not evidence.

When the decode already holds a display tessellation from §5.4.2 or §5.4.3, it keeps that mesh. A closed table with no following `00 <form> 02 0a` marker is outside this walk. A table whose marker is present and whose declared trim chain admits no oriented triangle, whose mesh fails the topology check, or whose groups named by one face all leave the surface of that face, emits no tessellation; the meshes of the other tables stay. When a stored vertex of a counted `01 06` table misses every vertex of the complete reading by more than the corner reach, the decode keeps no surfacic tessellation. The complete reading holds the mesh of every closed chain, before the topology and surface checks. Each of those cases reports `geometry.display-mesh-surfacic-unreadable`.

When §5.4.2 and §5.4.3 emit no tessellation, and every transferred face is an E5 face, the file image can store the same production: a closed indexed visualization-point table of §5.4.2, a finite non-negative sag as binary32, `00 <form> 02 0a`, and `count()` trim packets of §5.3. The chain is admitted when exactly one such chain has as many trim packets as transferred faces. A chain without an empty packet takes precedence over a chain with one. The face of an empty packet has no display triangles, and the mesh does not name it. When no such chain exists, and the file image stores exactly one closed table and one following one-packet trim chain for each transferred face, those chains are admitted in file order. Chain `i` is triangle group `i` of transferred face `i`. Each chain reads coordinates from its own table. The decoder searches and parses each chain between a closed table and the next closed table, or the end of the file image. Transferred face `i` is the E5 face whose record identity is the `i`-th identity in ascending numeric record-id order. Trim packet `i` is triangle group `i` of transferred face `i`. Table entry `h` is the world-space position of trim handle `h`. The table entry count states the handle width. Strip and fan winding follow §5.3. A triangle with a repeated handle is omitted.

The E5 mesh is emitted when every triangle vertex lies on that face's decoded surface within the stored sag plus the Euclidean length of the binary32 spacings of the three vertex coordinates, and the box of the stored body vertices lies inside the mesh box within the stored sag plus the binary32 spacing of the mesh coordinate and the binary32 spacing of the stored coordinate. Each one-packet chain uses its stored sag for the surface check of its bound face. The stored sag is the chordal deflection. When several one-packet chains contribute, the box check and the chordal deflection use the largest stored sag. A tessellation keys to one transferred body. When the faces of the chains belong to several bodies, each body takes the triangle groups of its faces and the vertices that they use. When no chain matches all transferred faces and the result has several bodies, the decoder applies the same rules to the faces of each body alone, with the box of the stored vertices of that body. The decode charges `geometry.display-mesh-surfacic-form-assumed`. A closed chain that fails either check, or a one-packet table that holds more than one closed one-packet chain, emits no tessellation, and the decode reports `geometry.display-mesh-surfacic-unreadable`. When some bodies take a mesh, each chain that matches the face count of a body and gives no body mesh adds one to the count of this report. When two or more chains match the transferred face count, no chain is bound to a face, and the walk above emits one unresolved tessellation for each table. When the E5 meshes do not give each transferred body its mesh, and each chain ends on the first row of an FBB face run with one row per packet, the FBB face runs emit one unresolved tessellation for each table in place of the E5 meshes. §5.4.5 then states the bodies.

#### 5.4.5 Body of an unresolved display mesh

The meshes of §5.4.2, §5.4.3, and §5.4.4 can state no body. After all display tessellations are attached, an unresolved tessellation shows a transferred body when both of these conditions hold:

- each stored vertex of the body is a mesh vertex within 1e-3 mm plus the Euclidean length of the binary32 spacings of its three coordinates;
- each triangle group holds all loop vertices of one face of the body, and each vertex of the group lies on the surface of that face within the stored sag, or 1e-3 mm when the sag is smaller, plus the same binary32 length. The surface distances of §5.4.3 apply. On a carrier that a search measures, at most 16 vertices of the group are tested. They are at equal steps of the ascending vertex indices of the group.

The tessellation keys to the body when it shows exactly one body and no other tessellation shows that body. A body that already has a tessellation is not a candidate. Each triangle group names its face when each group shows exactly one face and no two groups show the same face. Otherwise the tessellation names the body and no face. Bodies with coincident vertices are ambiguous, and their tessellations stay unresolved. A mesh of a body with undecoded faces has a group that shows no decoded face, and it stays unresolved.

### 5.5 `0x60` curve-support / edge-incidence table

```text
edge_support_row := 60 <tag:u32le> <curve_body> <face_ref> <face_ref>
line:    60 <tag> 02 00 33 36 <face_ref> <face_ref>
circle:  60 <tag> 12 00 33 37 <cx f32BE> <cy f32BE> <cz f32BE> <r f32BE> <face_ref> <face_ref>
spline:  60 <tag> 00 00 <face_ref> <face_ref>
      |  60 <tag> ff ff <face_ref> <face_ref>
face_ref := <u8>  |  ff <u32le>   (widened when the ordinal needs it)
```

A spline row has a seven-byte prefix: marker `60` at `+0`, allocation tag at
`+1` through `+4`, and discriminator `00 00` or `ff ff` at `+5` through `+6`.
The decoder charges `topology.curve-support-spline-form-assumed` when it
admits the `ff ff` discriminator.
With two one-byte face references, the references occupy `+7` and `+8` and
the complete row is nine bytes. A widened reference occupies five bytes;
the row length is `7 + width(face_ref_0) + width(face_ref_1)`. The next row
starts immediately after the second face reference. This body contains no
degree, pole count, knot count, Cartesian poles, weights, or trailing cache.
The allocation tag is an object identity and does not encode a file offset.
Separately framed native records or source-closed support constructions
supply the spatial curve; an unresolved construction leaves that carrier
unknown.

At row-relative `+5`, a `u8` parameter-length byte is `2` for a line, `18` for a circle, and `0` for a spline. A spline discriminator of `ff ff` occupies the same two bytes. The nonzero lengths count the two-byte `00 33` prefix and the inline carrier-parameter bytes; the kind byte lies outside that count.

A point-run store (§5.2) states its edges by `52` rows in place of `60` rows. A `52` row is `52 <tag:u32le> <curve_body>` with the curve bodies of the `60` row and no face reference:

```text
line:    52 <tag> 02 00 33 36
circle:  52 <tag> 12 00 33 37 <cx f32BE> <cy f32BE> <cz f32BE> <r f32BE>
spline:  52 <tag> 00 00  |  52 <tag> ff ff
```

Row `i` states the curve of edge row `i`. A circle row gives the center and the radius, and the samples of the edge row give the plane and the direction of the arc, also when the edge row stores its two endpoints only. A spline row gives no curve. Consecutive samples of an edge row are chords that leave the edge by less than the chordal deflection of the trim chain, so the edge is the polyline through its samples with that deflection, under `geometry.point-run-edge-sampled`.

The `60` table begins immediately after the complete face-local surface roster and has one row per spine edge. Circle center and radius use BE f32. The two trailing references are adjacent face ordinals and form an edge-to-face incidence graph. The `u32` `tag` is the edge object id in the file-global allocation journal. A `b5 03 5e` record with the same object id is that row's native edge record. Its second and third references are the ordered start and end vertex identities. Positional roster row `i` maps its identity to `05 08 01` coordinate row `i`; this fixes the row's ordered endpoint pair without a curve-identity condition. The byte sequence `ff 46` encodes a widened face ordinal as `ff <u32le>`.

The curve of an edge can miss a stored vertex of that edge by more than the model tolerance. The edge states a miss of at most `0.1` mm as its tolerance. With a larger miss the edge keeps the curve without a parameter range. The decoder charges `topology.edge-curve-misses-vertex`.

The class-`5e` `curve_ref` names the edge's curve object in the same journal. It is not the edge object's id and does not bind the class-`5e` record to a standard row. Bind the row to the class-`5e` record by equality between `0x60.tag` and the class-`5e` record object id.

Equal trailing face ordinals name one face and leave the second face of the row unstated. The runs of §5.4 give the second use of the row, on the same face or on another face.

A co-stored `b5 03 5e` edge whose object id equals the standard row `tag` has its owner faces in the `b5 03 5f` face records and the `b5 03 62` loop records. The object id of such a face equals the carrier identity of one roster face: `target` for an analytic record and `tag` for a freeform record.

The spline row identifies a required 3D curve carrier even when its spline definition is not resolved. It is not a curveless topological edge: the adjacent faces, native endpoint identities, and trim incidence belong to an opaque curve occurrence retained with the B-rep payload.

### 5.6 Curve carrier and endpoint semantics

The terminal handles of an edge row select the endpoints of its edge (§5.4). An edge lies on both adjacent carriers.

A resolved spline carrier contains its face, so its control points and the stored bounds of the face have a common point. A carrier whose control-point bounds are disjoint from the bounds of its face is not the carrier of that face. The decoder withholds it and counts it in `geometry.face-local-freeform-not-transferred`.

A transferred face has its stored loop vertices on its surface within 2e-3 mm. A stored vertex can lie farther away, because an edge joint keeps its own tolerance. A vertex that states a tolerance wider than 2e-3 mm lies on the surface within that tolerance. A fitted carrier adds its stated distance to that limit. The decoder keeps the surface and the vertex of the other faces, and `geometry.face-loop-off-surface` states these faces and the largest distance of the first such vertex of a face. When the search finds no distance for a vertex, the same code states that the distance of the face is not known.

**Surface caches.** A record can state a surface only as a construction: an extrusion of a curve, a rolling-ball jet, or an offset. The decoder keeps the construction and adds a NURBS cache when a face uses the surface. The cache has the parameters of the construction, so the pcurves of the face apply to both. A solved result that the file stores comes first. An extrusion of a positive-weight NURBS directrix is an exact NURBS surface of degree 1 along the direction. It covers the whole directrix and the sweep distances of the loops widened by one eighth (`0.125`) of their span on each side, checks against the construction within `1e-6` mm at four points of each cell, and states no tolerance. A constant-radius or variable-radius rolling-ball jet is fitted over all its stations (admitting interior station multiplicities `1`, `3`, and `6` on degree-5 jets) and over the arc between its rails; because this fit does not depend on edge curves, it runs before section edges so the cached NURBS surface is available as a border carrier. An offset (including chained offsets) is fitted over the loop feet on its support, widened by one eighth (`0.125`) on each side up to the ends of the support. A fit states the largest distance between equal parameters of the fit and the construction at four points of each cell. A fit farther than `2e-3` mm is no cache. A station outside an extrusion or offset construction measures nothing. `geometry.surface-cache-not-transferred` states every face on a construction that ends without a cache: an extrusion whose directrix is not a positive-weight NURBS curve, whose sweep window cannot be formed, or whose exact form exceeds `1e-6` mm; a rolling-ball jet that cannot be fitted, fails to evaluate a sampled station, or exceeds `2e-3` mm; an offset whose support has no solved or cached NURBS surface or whose foot window fails; or any construction for which no station measures or a sampled station fails on the cache itself.

An identity-free freeform face core does not directly bind an external NURBS carrier. Its alias-row F1 ordinal binds design-history storage, not carrier geometry. Control-net bounds and vertex-to-surface coincidence are geometric evidence and do not establish persistent carrier identity. An indirect binding is complete when a consolidated edge block has one explicitly resolved side, its paired definition-site lifts select one external NURBS carrier, its endpoint loci select one standard edge, and the resolved side selects exactly one of that edge's incident face carriers; the other incident face then takes the selected NURBS carrier. Settle these face-carrier bindings before emitting either side's pcurve. Without that complete relation, the face remains an unknown surface while each independently decoded external carrier remains a separate native surface. For a typed NURBS carrier reached through an explicit carrier identity, the positive-weight control-net AABB is a sound reject bound. A bounded parameter search that finds a surface point within `2e-3` mm establishes membership; failure to find a witness does not reject a point inside that bound.

**Line edges** derive from their endpoints (`origin=start`, `direction=end−start`).

**Section edges.** An edge that takes no curve from a record lies on the section of its two adjacent carriers. An edge with more than two carriers takes the section of the first pair of them whose section lies on the others within `0.1` mm. The display triangles (§5.3) give the points of the edge in order: the common boundary of the triangles of its two faces, from the start vertex to the end vertex. When the two faces have no such boundary, the points come from the only displayed edge between the vertices. These points select the branch and the arc of the section. A carrier is an evaluated surface, or an extrusion, revolution, rolling-ball, or offset construction that evaluates without a solved surface. The decoder uses the first of these forms that applies:

1. The lift of a stored support pcurve of the edge, when its ends are within `0.1` mm of the vertices and it is within `0.1` mm of both carriers. An edge without display points also takes the lift of the pcurve of one of its coedges. The points of a lift that runs from the end vertex to the start vertex, or of a lift that does not fit, select forms 2 and 3. When they give no form, the display points select it.
2. The exact section: a line, a circle about a common axis, the great circle between two sides of one sphere when the display points and the center lie on one plane within `1e-5` mm, the ellipse of a plane and a cylinder or of two cylinders, the conic of a plane and a cone as a rational quadratic arc, or an isoparametric curve of a NURBS carrier. An exact form is admitted when it is within `1e-5` mm of both carriers at points between the display points. An isoparametric curve along which the carriers touch is admitted within `1e-2` mm. When the carriers cross at both vertices, a line between the vertices needs no display points. The section of an edge whose vertices are at most `0.2` mm apart also needs none: such an edge can be a point of the display mesh, and the section is the arc nearest to the chord. A longer edge without display points takes the same arc. An edge without display points whose carriers touch takes the line between its vertices or another exact form that both carriers hold. When none of these gives a curve, such an edge takes the border of a NURBS carrier that passes both vertices within `2e-3` mm and lies on the other carrier within `1e-2` mm. This holds also where the border starts at a corner at which the carrier shrinks to a point. In these three cases, the vertices do not fix the curve, and the decoder counts the edges in `geometry.edge-section-assumed`. A displayed edge for which forms 1 to 3 give no curve likewise takes the border of a NURBS carrier when it passes both vertices and every interior display point monotonically within `2e-3` mm and lies on both carriers within `1e-5` mm (or `1e-2` mm when both carriers are tangent at every measured interior point); it counts in `geometry.edge-section-assumed` only when the trace has no interior display points.
3. A cubic spline with a continuous tangent through the section points nearest to the display points. The decoder splits a span until the section is within `5e-5` mm at the quarters of the span, or until the split limit.
4. The polyline of the display points, when a carrier is not resolved and form 1 does not apply on the other carrier, when a display point is more than `0.1` mm from the section, or when the distance of the spline is more than `0.1` mm. An edge that has no display points, no section, and vertices at most `0.2` mm apart is the segment between its vertices. The decoder reports these edges as `geometry.point-run-edge-sampled`.

Forms 1 to 3 are the cache of the intersection construction or of the surface-curve construction of the edge. The construction stays. A form that leaves the carriers or the vertices states the largest measured distance as the edge tolerance. The distance is measured between the points that define the form. Where the carriers touch, their distance does not fix the edge across the contact, and only the display points do. Each of these forms, and the border of a NURBS carrier, also gives the pcurve of each adjacent coedge that has none, when the lift of the pcurve is within `1e-2` mm of the edge. The same holds for an edge whose record states its curve and the pcurve of only some of its coedges. The poles of such a pcurve stay inside the parameter ranges of the surface. An exact line or conic on an analytic carrier states no such pcurve, because the carrier inverts the curve in closed form. An edge to which no form applies has no curve, and the decoder counts it in `geometry.edge-curve-not-transferred`. The search for display points has a work bound. An edge after the bound has no display points, and the same code states that the search reached the bound.

**Analytic occurrence pcurves** are the inverse image of the bound edge endpoints in the owning face chart. Plane coordinates are orthogonal projections onto `(u_axis, normal×u_axis)`. Cylinder and cone coordinates are azimuth and axial distance; the cone's tangential component is divided by its elliptic ratio before `atan2`. Sphere coordinates are azimuth and latitude. Torus coordinates are major and minor azimuth. Periodic endpoint coordinates unwrap across the shortest congruent interval. A parameter-space segment transfers only when its lifted midpoint lies on the serialized line or circle within `2e-3` mm. Plane-circle images transfer as exact piecewise rational quadratic arcs only when the stored circle is contained in the plane: its center lies on the plane, both bound endpoints have the stored radius, and a known 3D circle axis is parallel to the plane normal. An off-plane or nonparallel circle retains its coedge without a derived plane pcurve.

A circular edge with an angular interval on a sphere takes its image from the edge circle and that interval, not from a segment between the endpoint coordinates. A parallel maps to a line of constant latitude. A meridian maps to a line of constant azimuth, and an endpoint at a pole takes the azimuth of the meridian. Any other great circle maps to the great-circle locus `tan(v) = m·cos(u−φ)`, where the circle plane gives the slope `m` and the phase `φ`. A section that is not a parallel and whose plane misses the sphere center has no closed form in the chart. Its image is a degree-5 spline through the exact azimuth, latitude, and first two derivatives at equal angular steps, and it states a fit tolerance of `1e-7` mm. An image transfers only when 17 lifted stations lie on the edge circle within `max(1e-5 mm, 3·f32::EPSILON·scale)`, where `scale` is the largest absolute circle-center coordinate plus the circle radius. The stations of a line or a spline are compared at the same fraction of the angular interval. The great-circle locus is parameterized by azimuth, so its stations are compared with the directed arc as a point set. A great-circle arc that passes within `1e-3` mm of a pole between its endpoints has no image in that chart. A circular edge without an image from this rule uses the endpoint segment, and the segment is withheld under `geometry.pcurve-circle-plane-mismatch` when its lifted midpoint leaves the circle plane.

A standard occurrence pcurve is parameterized in physical edge-row direction. Its `PcurveUse.parameter_range` is the derived carrier range for a forward boundary occurrence and the reversed range for a reversed boundary occurrence. The edge curve's own parameter direction is independent of this face-local pcurve direction. A winding repair that reverses a boundary loop reverses the directed range of every occurrence pcurve in that loop.

### 5.7 Surface carrier semantics

- **Cylinder axis-frame** from its two parallel equal-radius rim circles: `origin=circle0.center`, `axis=normalize(circle1.center−circle0.center)`, `radius=circle.radius`.
- **Circle plane normal from the adjacent carrier** under per-kind exact on-carrier identity gates (plane: center in plane; cylinder: center on axis and `r==R` ⇒ normal=axis; torus meridional/latitude, cone latitude, sphere section each with an exact identity gate). A sphere whose section center is coincident with the stored circle center within the carrier tolerance supplies no plane normal; a distinct incident carrier, the endpoint rule, or the boxes of two faces of that sphere must supply it. The gates matter: a center-on-axis circle not on the torus correctly declines.
- **Circle plane normal from endpoints:** when both endpoint distances from the stored center equal the stored radius and their radius vectors are non-collinear, their normalized ordered cross product is the circle normal. Without a face-side branch witness or native parameter incidence, the carrier has no trim interval.
- A serialized standard circle retains its curve identity with `CurveGeometry::Unknown` and no parameter interval when no admitted source supplies a plane normal, when incident carrier normals conflict, or when the full-circle endpoint frame is invalid. The decoder does not infer a plane, arc interval, pcurve, or procedural construction from that unknown carrier.
- **Plane normal** from three non-collinear incident circle centers (cross product) or two non-parallel line directions. A cap closing a cylinder uses the cylinder axis.
- Standard-family geometry uses single-precision storage (`05 08 01` = 3×f32le, `0x60` circles = BE f32). Incidence gates are no tighter than approximately 1e-5 mm.

### 5.8 Analytic surface records in `SurfacicReps`

Interleaved in face order with the 47-byte freeform cores. Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>`, record start = `marker_pos − 5`.

The `u8` `parameter_length` byte at record-relative `+4` counts the two-byte `00 33` prefix plus the carrier-parameter bytes. The kind byte is outside that count. Each record contains `parameter_length − 2` carrier-parameter bytes, ten little-endian f32 trimmed-face bounds, and one face-sense byte. Its complete length is `parameter_length + 47`. The admitted kind/length pairs are listed below. The sense byte is part of the record. Adjacent records need no separator; a marker inside a parameter or bounds field does not close the record.

Cylinder and torus payloads use the first three little-endian f32 values of the trimmed-face bounds block as a face-side witness: cylinder at marker-relative `+27`, torus at `+31`. This point is the trimmed face's AABB center. The same bounds block starts at plane `+3`, sphere `+19`, and cone `+27`.

The stored display samples of an edge are the first-ranked witness of its circle or ellipse interval. The interior handles of an edge-table row select points of that edge in order from its start point to its end point. The visualization-point table that gives the boundaries of the face run (§5.4) gives these points, also when its entries at the terminal handles only lie near the stored endpoints. Each endpoint must lie on the conic and in its plane within `0.1` mm, and each interior sample within `2e-3` mm. The conic has one candidate interval in each direction from the start point to the end point. A candidate is followed when the samples advance along it and no step between consecutive points, endpoints included, exceeds a quarter turn of the conic parameter by more than `2e-3` mm divided by the smaller conic radius. When exactly one candidate is followed, that candidate is the edge interval, and its midpoint is the branch witness of each incident pcurve. A row without interior samples is one display segment, so it selects only an arc of at most a quarter turn, with the same allowance. The face-box, azimuth, native-support, and loop relations below apply to a row that its display samples leave unresolved. No pass and no winding repair replaces an interval that the display samples select. A circle or ellipse edge that keeps two distinct endpoints and no interval after every relation charges `geometry.conic-branch-unresolved` with the count of those edges.

A standard circle without an admitted native edge support and with two distinct endpoints has two complementary candidate arcs. Compute each arc's exact extrema in every coordinate. An arc fits a face when its extrema lie within the face's stored AABB with coordinate allowance `max(2e-3 mm, 3·f32::EPSILON·scale)`, where `scale` is the maximum of 1, the absolute AABB center, its half-extent, and the absolute arc extrema in that coordinate. Each endpoint must lie on the circle and its plane within `2e-3` mm. When exactly one arc fits every available incident-face AABB, that arc supplies the edge interval. Its midpoint supplies the branch witness for each incident pcurve. The same extrema test applies to an ellipse. When it leaves the ellipse interval unresolved, project each incident cylinder's AABB-center azimuth onto the ellipse to select a candidate interval. Retain that interval when its extrema fit every available incident-face AABB, or when its raw exact-extrema discrepancy is strictly smaller than its complement's in each box where it exceeds the coordinate allowance. All admitted cylinder selections must agree. For an interval retained with excess, charge `geometry.conic-branch-bounds-inferred` with the largest raw box excess. When every incident box is absent, this witness relation remains unresolved.

A standard circle between two faces of one sphere can have the center and the radius of the sphere, and opposite points of the sphere as its vertices. No carrier or endpoint then gives its plane. Each face lies between two meridians from vertex to vertex. The sides of its stored AABB give the azimuths of these meridians when exactly one pair of meridians has that AABB within `3·f32::EPSILON·scale`. When the two faces have exactly one meridian in common within `5e-3` mm at the equator, the edge is that half circle, and the decoder charges `geometry.conic-branch-bounds-inferred`.

When the face boxes leave the branch unresolved, a cylinder section uses the witness azimuth and a torus isoparametric circle uses the corresponding major or minor chart coordinate. A candidate in either lane is valid only when its lifted pcurve midpoint lies on the stored circle within `2e-3` mm. Exactly one lane and interval must remain. The witness's constant chart coordinate need not equal the boundary circle's constant coordinate.

Circle-arc and ellipse-arc disambiguation runs four sequential passes on the rows that remain: (1) revolution-surface boundary loop witnesses across coaxial four-coedge cylinder strips and multi-edge curved faces (circles on revolution surfaces and ellipses on cylinders), (2) complementary two-edge circular loops sharing one carrier and endpoint pair, (3) incident face-box disambiguation admitting a circle or ellipse branch whose raw extrema gap is at most `min(0.05·scale, 0.5 mm)` when its complement's raw gap is at least `max(0.05·scale, 10·max(selected_gap, 2e-3 mm))`, where `scale` is the circle radius or the ellipse minor radius, and charging `geometry.conic-branch-bounds-inferred` whenever the raw gap exceeds the coordinate allowance, and (4) antipodal semicircle pair breaking on two-edge circular loops using opposite incident face-box centers or loop ordering with `geometry.antipodal-semicircle-inferred`.

In pass 1, the azimuth of each point of the boundary loop about the revolution axis constrains a circular arc of that loop, or an elliptic arc on a cylinder. A point of another edge on the same circle lies outside the arc, so the arc is the candidate that excludes that azimuth. Every other point lies at an azimuth that the arc spans. All points must select one candidate. When the stored AABBs of the incident faces contradict the selected arc — the complement's raw extrema gap is at most `min(0.05·scale, 0.5 mm)` and the selected arc's raw gap is at least `max(0.05·scale, 10·max(complement_gap, 2e-3 mm))`, where `scale` is the circle radius or the ellipse minor radius — pass 1 drops the proposal so pass 3 decides. A sphere record states no axis, so a sphere face supplies no pass 1 witness.

A standard sphere record stores a center and a radius and no chart frame. The decoder selects the frame. The polar axis is the model Z axis when that chart maps every incident circular edge to a line. Otherwise the candidate axes are at most eight distinct axes of the incident circles, with the circles off the sphere center first, and the lines in which pairs of their planes meet. The decoder selects the axis that leaves the fewest circular edges without an image, then the fewest spline images, then the fewest great-circle loci, and it marks the sphere geometry derived. The Z axis stays when no candidate is better. A sphere that a consolidated binary64 record refines keeps the stored frame, and a sphere with an incident procedural curve keeps its frame.

A cylindrical face with a single four-coedge boundary supplies a circular branch witness for an unranged spline row. Two opposite line rows must run parallel to the cylinder axis within `2e-3` mm measured as the transverse endpoint displacement. The other two rows must resolve to coaxial circles at distinct axial positions, with corresponding endpoint radial vectors equal within `2e-3` mm. Exactly one circle must have an interval. Its midpoint, translated along the cylinder axis, selects the complementary endpoint interval on the other circle. All qualifying strips that supply a witness for the same edge must select the same directed interval within `1e-9` radians at each endpoint. A decreasing interval swaps the edge endpoints and reverses the occurrence sense relative to the stored traversal.

A generated standard line carrier begins at its stored start vertex, has unit direction toward its end vertex, and uses the distance interval `[0, |end-start|]`. A standard circle carrier uses radians in its orthonormal reference frame. When both endpoint identities select one vertex, the circle seam is that vertex and its interval is `[0,2π]`. An incident cylinder or torus witness selects the angular branch when it lies strictly inside exactly one complementary interval. A witness at an interval endpoint supplies no branch constraint and preserves the canonical unwrapped interval. Every incident witness that selects a branch must select the same oriented interval after conversion into the circle frame.

A full standard circle occurrence on a containing plane uses the exact piecewise rational quadratic image over the complete angular interval from its seam. The pcurve's endpoints map to the shared serialized vertex and its midpoint maps to the antipodal point on the stored circle.

Two exact object-stream support pcurves with one shared native parameter interval provide an independent standard-circle branch witness. Both pcurves are evaluated through their support surfaces at the interval endpoints and midpoint. The three lifted points must agree between the two supports within `1e-6` mm, the endpoint pair must match the physical edge endpoints within `2e-3` mm in exactly one direction, and every lifted point must lie on the stored circle within `2e-3` mm. Each support carrier must derive the same oriented circle axis. The lifted midpoint selects exactly one of the complementary endpoint intervals in the circle frame.

A derived face pcurve exists only when both physical edge endpoints lie on that face's carrier. Analytic inverse parameterization does not project an off-carrier endpoint into UV space. At a cone apex the angular parameter is singular; a generator ending at the apex uses the other endpoint's angular coordinate and the apex's axial coordinate. A trim-mesh endpoint allocation that is topologically valid but fails this carrier-incidence invariant retains its coedge without a pcurve.

A standard spline edge with two distinct adjacent face carriers is their exact intersection construction. The neutral construction uses the ordered adjacent-face pair and an endpoint-normalized `[0,1]` interval. When the row tag is also the unique object identity of a class-`5e` edge, the edge's first reference names a class-`23` wrapper whose two counted references name the ordered class-`20` support pcurves. Each pcurve's support resolves through class-`37` result-carrier constructions and class-`38` aliases. A class-`37` result reference to `a8 03 32` supplies the support's exact rolling-ball jet rather than analytic geometry. Equal pcurve ranges replace the normalized interval and retain the exact degree-5 UV jets on their resolved neutral support surfaces. A spline whose two adjacent carriers are one sphere and one plane has an exact circular intersection carrier when the plane is secant, the section center is the sphere center projected onto the plane, the section radius is `sqrt(R²−d²)`, and both stored endpoints lie on that section within the carrier tolerance. A spline whose adjacent carriers are one cylinder and one plane has an exact conic carrier when the plane cuts the cylinder obliquely: the center is the cylinder axis-plane intersection, the ellipse axis is the plane normal, the minor radius is the cylinder radius, the major radius is `r/|a·n|` for unit cylinder axis `a` and plane normal `n`, and both stored endpoints satisfy both carriers and the ellipse equation within the carrier tolerance. Two cylinders with radii equal within the carrier tolerance whose axis lines intersect have two planar ellipse branches: for unit axes `a` and `b`, the branch plane normals are proportional to `a−b` and `a+b`, the corresponding in-plane major directions are the other sum or difference, and the minor radius is `r`. For unit major direction `m`, the major radius is `r/sqrt(1−(a·m)²)`. Orthogonal axes give the major radius `sqrt(2)r`. The stored endpoints must select exactly one branch; if they select none or both, the carrier remains unresolved. A circular section without native support pcurves is a solved circle carrier without an intersection construction. These analytic carriers are full-circle or full-ellipse geometry; no edge parameter interval or pcurve is assigned unless the display samples, a branch witness, or a native parameter incidence selects one endpoint arc. A same-face spline row is an exact line when its two endpoints lie on the carrier and their segment is a cylinder generator parallel to the axis or a cone generator passing through the apex; the line uses distance parameterization over the endpoint interval. An exact `a5 03 32` rolling-ball limit curve supplies a standard spline edge's 3D carrier when both physical endpoints have unique curve parameters, both endpoints and the parameter midpoint lie on every resolved adjacent face carrier, and the solved topology selects exactly one limit-curve candidate for the unordered endpoint pair. The two limiting loci are channels of one rolling-ball jet and carry no separate endpoint-occurrence reference. All within-tolerance candidates for one physical endpoint must occupy one parameter-tolerance cluster. Two separated parameter occurrences invalidate the endpoint binding even when their residuals differ. The edge uses the selected parameter subinterval; reversing the physical edge reverses that interval. A standard spline row retains an unknown spatial carrier when neither a separately framed native curve nor its support construction resolves.

The first and last handles of the edge-table row select the endpoints of the edge. A limit curve with another unordered endpoint pair does not bind that edge. The parameter order of a limit curve does not replace the edge direction.

Generated analytic circles and ellipses use their canonical angular edge parameter, independent of the native interval used by a support pcurve. The intcurve context maps that angular interval affinely to the shared native pcurve interval, and reverses both support pcurves when their stored direction is opposite to the selected endpoint order.

Endpoint angles alone identify the full analytic carrier, not the serialized edge interval. A derived circle or ellipse retains no edge parameter interval or pcurve until the display samples, a face-side branch witness, or a native parameter incidence selects one endpoint arc.

| Surface  | kind   | parameter length | record length | sign byte |
| -------- | ------ | ---------------- | ------------: | --------- |
| plane    | `0x32` | `0x02` |     49 | start+48  |
| cylinder | `0x33` | `0x1a` |     73 | start+72  |
| cone     | `0x34` | `0x1a` |     73 | start+72  |
| sphere   | `0x35` | `0x12` |     65 | start+64  |
| torus    | `0x38` | `0x1e` |     77 | start+76  |

Cylinder and cone share the parameter-length word and record length; the kind byte distinguishes them. The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. For curved surface kinds, the sign defines face sense relative to the canonical normal.

Carrier parameters start at record-relative `+8`. Each scalar uses big-endian f32. The following table gives the scalar count and the record-relative start of the ten little-endian f32 bounds.

| Surface | Carrier scalar count | Bounds start |
| ------- | -------------------: | -----------: |
| plane | 0 | `+8` |
| cylinder | 6 | `+32` |
| cone | 6 | `+32` |
| sphere | 4 | `+24` |
| torus | 7 | `+36` |

A complete analytic record requires finite carrier scalars and valid trimmed-face bounds under §3.5. Zero-valued carrier scalars and zero spatial bounds remain valid raw fields. Solved carrier geometry has separate parameter constraints. The fixed-length carrier body contains no nested surface record.

A sequential walker over the SURFACE section consumes exactly one fixed-length analytic record or 47-byte freeform core per face and terminates on the first `0x60` curve-support row. `SurfacicReps` opens with a nine-byte prefix, the header `a5 d4 68 53` at byte 9, and one further byte. When that byte is `00`, the SURFACE section begins at byte 14. Another value is the face count of the run. The SURFACE section then also begins at byte 14, and a section whose content is open lies between the last surface record and the first `0x60` row (SN-4565G). The support table is then the one contiguous support chain with the edge count of the run. A null core is a freeform core with tag 0 and zero bounds. Null cores follow the records of the run and fill the surface slots of face rows outside the run. The unique contiguous chain fixes face-carrier order; raw `00 33` signature order does not, because identical signatures also occur inside parameter payloads. When that unique chain is absent, the decoder takes the first sequential SURFACE walk as the roster and the support table that follows it as the edge-incidence table, and charges `topology.surface-roster-sequential-assumed`. When that sequential walk is also absent, the decoder takes the analytic prefixes in raw `00 33` signature order as the roster and charges `topology.surface-roster-signature-assumed`.

**Standard analytic parameter records** (BE f32 unless noted): sphere `12 00 33 35 [cx cy cz radius]`; torus `1e 00 33 38 [cx cy cz ax ay major minor]` (`az = sign(major)·sqrt(1−ax²−ay²)`, major radius `|major|`); cone `1a 00 33 34 [apex_x apex_y apex_z ax ay semi_angle]` (in the form with a half-angle, `|semi_angle| < π/2` and `apex` is where radius=0, `az = sign(semi_angle)·sqrt(1−ax²−ay²)`, half-angle `|semi_angle|`); cylinder `1a 00 33 33 [px py pz ax ay radius]` (`az` sign carried by the sign of `radius`, radius `|radius|`). Sphere, torus, and cone parameters are inline in the kind record. Plane parameters use a tag-bridged record. Cylinder and torus records use the trimmed-face AABB center at marker-relative cylinder `+27..+38` and torus `+31..+42` as the witness under the chart and midpoint invariants above.

The standard torus carrier is the full surface of revolution of the minor circle about that axis, with major radius `|major|`. Where `minor` exceeds `|major|`, the point set contains the outer sheet `(ρ − |major|)² + h² = minor²` and the inner sheet `(ρ + |major|)² + h² = minor²`: `ρ` is the distance from the axis and `h` is the axial distance from the center. The face occupies the region of that surface that contains its boundary.

For each stored binary32 axis pair, compute `norm2 = f64(ax)*f64(ax) + f64(ay)*f64(ay)` before recovering `az`. If `1−norm2 <= 4*ε_f32`, set `az=0`; otherwise use `sign*sqrt(1−norm2)`, where `sign` is taken from the signed companion field. Normalize the recovered axis after this step. This removes binary32 unit-sphere roundoff while preserving a genuine third component and the stored hemisphere. A tag-bridged plane normal is normalized under the same rule. A zero or non-finite reconstructed direction does not define a carrier.

The standard binary32 cylinder, cone, sphere, or torus carrier is refined by a consolidated binary64 carrier of the same family when exactly one consolidated record reproduces every standard field under binary32 conversion. Axis matching converts the consolidated X and Y components to binary32, reconstructs Z from the unit-sphere equation with the consolidated Z hemisphere, and applies the standard normalization. Cylinder origin and radius, the cone apex and half-angle that section 5.12 derives, sphere center and radius, and torus center and radii must convert bit-identically. One consolidated carrier may refine multiple identical face carriers. No refinement is assigned when the converted fields are absent or select multiple consolidated records.

**Two-step param→face binding:** param→surface by shared tag (`plane.tag_u32 == prefix.target_u32`), then surface→face positionally (`surface_prefix[i]` → FBB row `i` by ascending offset). `0x60` `curve_support_row[i]` → spine `edge_row[i]` positionally.

### 5.9 Circle record `b2 03 19`

Payload layouts `0x32..=0x34` store `<record_id:compact> <center_pair:2f64le> <radius:f64le> <arc_range:2f64le> 01 <chart_shift:f64le>`. The radius is positive, both centre coordinates have magnitude at most `1e6`, the arc-length interval is strictly increasing, and the length-valued angular chart shift is finite. A complete circle satisfies `|(arc_hi-arc_lo)-2π·radius|<1e-9`.

### 5.10 Line-profile record `b2/b3/b4 03 0e`

The 72-byte payload is `<origin:3f64le> <direction:3f64le> <one:f64le> <parameter_min:f64le> <parameter_max:f64le>`. The direction is unit length, `one=1` bit-exactly, and the stored parameter interval is strictly increasing.

Every record defines a placed line carrier with the stored origin and direction. Its neutral parameter is signed distance in millimetres over the stored interval.

### 5.11 Cylinder record `b2 03 28`

Each cylinder payload is `<origin:3f64le> <zero-mask:u8> <radial-components:f64le[]> <radius:f64le> <u_range:2f64le> <v_range:2f64le> <tail>`.
Bits 0 through 5 of the mask correspond to the X, Y, and Z components of each of two
successive radial directions. A set bit elides the corresponding zero.
Bits 6 and 7 are clear. The directions form a perpendicular unit pair;
the first is the reference direction and their cross product is the axis.
For example, mask `1d` stores two components, and the axis is `(1,0,0)` when both are `1`.
Mask `0e` stores the X component of the first direction and the Y and Z components of the second.

The consolidated `b2 03 28` axis-mask cylinder uses the same `origin:f64le[3]`
at `+0`, `zero-mask:u8` at `+24`, non-zero radial components, `radius`, `u_range`,
`v_range`, and either `07` (114 bytes when `zero-mask == 0`) or `03 <range_origin:f64le>`
(122 bytes when `zero-mask == 0`). Each elided component makes the payload 8 bytes shorter.

The radius is positive, both ranges are strictly increasing, and U spans at most one turn
within `1e-6`. The range origin is typically `(u0+u1)/2−π·radius`, and any finite origin
whose full-turn domain `[range_origin, range_origin + 2π·radius]` contains `[u0, u1]`
(within `max(1e-9, 4ε·max(|range_origin|, |u0|, |u1|))`) is accepted (for example,
`range_origin = 0.5·radius`). It is a redundant origin for the stored circumferential
interval, not an additional rotation. The chart
evaluates with `azimuth=U/radius` and
`P(U,V)=origin+V·axis+radius·(cos(azimuth)·reference_direction+sin(azimuth)·(axis×reference_direction))`.

The cylinder that a class-`30` offset names as its result can have the tail
`06 <angular_factor:f64le>` in place of these two. Its chart uses
`azimuth=U·angular_factor/radius`, and its U range is one turn of that chart.
The factor is the radius of the result divided by the radius of the support.
The result and the support therefore have one chart.

A sheet face can select this cylinder directly or through class `37`.
The analytic bridge starts with `85` and five allocation references; the
first selects the carrier. Its tail is `<kind> 05 <radius:f64le>
<control:2u8> 00{8} <01|05> 05`. Both control bytes are `03` or `05`.
Kind `05` selects a cylinder, and kind `09` selects a torus. The positive
radius agrees with the cylinder radius or the minor torus radius.

### 5.12 Cone record `b2 03 29`

The 184-byte payload is `<origin:3f64le> <direction_x:3f64le> <direction_y:3f64le> <axis:3f64le> <radial_angle:f64le> <reference_radius:f64le> <angular_range:2f64le> <slant_range:2f64le> <angular_scale:f64le> <one:f64le> <zero:f64le> <angular_domain:2f64le>`. `origin` is the axis point where the cross-section has the radius `reference_radius`, and V is zero there. `radial_angle` is the angle of a ruling from the radial plane, and the half-angle of the cone is `π/2−radial_angle`. The three directions are orthonormal. In a left-handed frame `direction_y` is the negative of `axis×direction_x`, and the azimuth runs clockwise about the axis. `0<radial_angle<π/2`, the angular scale is positive, and the slant interval is increasing. `|slant_min|≤1e-12` canonicalizes to zero. The stored axis differs by at most `1e-7` from `direction_x×direction_y` or its opposite, and that product replaces an axis that differs by more than `2e-12`. The radius at `slant_min` is not negative. It is zero when its magnitude is at most `1e-12·max(1,|reference_radius|)`. The angular range is strictly increasing and lies inside the angular domain, which spans `2π`. The two fixed tail scalars are exactly `1` and `0`. The chart evaluates with `azimuth=U/angular_scale` and `P(U,V)=origin+V·sin(radial_angle)·axis+(reference_radius+V·cos(radial_angle))·(cos(azimuth)·direction_x+sin(azimuth)·direction_y)`. A sheet-owned cone and a cone that refines a standard carrier have the same chart. The apex is `origin−reference_radius·tan(radial_angle)·axis`.

### 5.13 Sphere record `b2 03 2a`

The 152-byte payload is `<center:3f64le> <stored_x:3f64le> <stored_y:3f64le> <stored_axis:3f64le> <radius:f64le> <azimuth_range:2f64le> <latitude_range:2f64le> <construction_radius:f64le> <range_origin:f64le>`. The radius and construction radius are positive. The azimuth interval is strictly increasing with span at most `2π`; the latitude interval lies inside `[-π/2,π/2]` (allowing `4ε·π/2` endpoint rounding). `construction_radius` scales the native azimuth and latitude chart and may differ from `radius` on an offset sphere. `range_origin` typically equals `construction_radius·((azimuth_lo+azimuth_hi)/2−π)` within `4ε·(construction_radius·(|azimuth_lo|+|azimuth_hi|+π)+|expected|)`, and any finite origin whose full-turn domain `[range_origin, range_origin + 2π·construction_radius]` contains `[azimuth_lo·construction_radius, azimuth_hi·construction_radius]` within that rounding is accepted. Each stored direction has length `radius`; dividing the three directions by `radius` produces a right-handed orthonormal frame.

### 5.14 Torus record `b2 03 2b`

The 200-byte payload is `<center:3f64le> <direction_x:3f64le> <direction_y:3f64le> <axis:3f64le> <major_radius:f64le> <minor_radius:f64le> <major_range:2f64le> <major_domain:2f64le> <minor_range:2f64le> <minor_domain:2f64le> <major_scale:f64le> <minor_scale:f64le> <major_shift:f64le>`. The three directions form an orthonormal frame. Both radii and both scales are positive. Each angular range is strictly increasing, spans at most `2π`, and lies inside its corresponding full-turn domain. Each domain spans `2π` and has the same midpoint as its active range, within `1e-12`. When `minor_radius` is greater than `major_radius`, the tube crosses the axis, and `minor_domain` is `[-w,w]` with `w = acos(-major_radius/minor_radius)`: the arc of the tube outside the axis. `major_shift` is `0` or `-2π`, thus it does not move a point. Native parameters use the independent gauges `major_angle=U/major_scale` and `minor_angle=V/minor_scale`. Sheet-owned trims use the full-turn domains for their U and V limits. The point is `center+(major_radius+minor_radius·cos(minor_angle))·(cos(major_angle)·direction_x+sin(major_angle)·direction_y)+minor_radius·sin(minor_angle)·axis`. In a left-handed frame `direction_y` is the negative of `axis×direction_x`: the same formula holds, and the major angle runs clockwise about the axis.

### 5.15 Surface-of-revolution record `b2 03 2d`

The `00 33 30` kind tag selects a surface of revolution. A `b2 03 2d` frame has a 174-byte payload. Its complete width-one frame has 179 bytes. Offsets from that frame's start are `+5` reference lead (`08` or `0a`), `+6` nonzero profile reference (u16le), `+8` 12×f64le (axis origin XYZ + three basis vectors), and `+104` 4×f64le angular/profile bounds. Both reference leads carry a two-byte value. The fixed tail is `+136` controls `05 05`, `+138` positive angular scale (f64le), `+146` fixed unit scalars `1,1` (2×f64le), `+162` fixed zero (f64le), `+170` terminal `01`, and `+171` mean angular parameter (f64le), which exhausts the payload. For header width `w`, add `w−1` to these offsets and to the complete frame length. Consolidated `b2 03 2d` records also admit a 52-byte uncompressed tail (`<first_arc=1:u32le> <last_arc>=1:u32le>` and `<flag:u32le <= 1>` in place of `05 05` and `01`). The three basis vectors form a right-handed orthonormal frame. Both stored ranges are strictly increasing. Three normalized relations hold to f64 bit-equality: `angular_lo/scale==0.5`, `(angular_hi−angular_lo)/scale==2π`, and `mean/scale==π+0.5`. Consolidated journal `b2 03 2d` records also resolve `allocation_ref`-addressed class-`0f`, `15`, `16`, `18`, `19`, `20`, `21`, or `23/24/25`-aliased profile curves over the stored profile interval with `0 < (angular_hi − angular_lo)/scale <= 2π + 1e-6`. A class-`0f` circle in a plane through the axis turns into a sphere when its center is on the axis, and into a torus when its center is beside it. The azimuth is `V/angular_scale` from the side of the profile, and the angle on the circle is the profile parameter divided by the radius. A non-`0f` profile curve is revolved as a rational quadratic NURBS surface whose U axis holds the profile parameter and whose V axis holds the stored angular parameter at its breaks. A direct `0x15` or `0x16` profile or a planar `0x18`, `0x20`, or `0x21` profile transfers without fitting; a class-`19` profile or a profile on a curved support is fitted as a degree-5 NURBS curve. The two controls after the profile limits are the knot ordinals of §6.5. A class-`19` circle in the chart of a plane is a profile whose parameter is arc length. The revolution angle is `V/angular_scale`, counted from the profile: the point at `V = 0` is on the profile, also when the angular range starts at another value.

A revolution profile binds to exactly one complete `b2 03 19` circle with an arc-length interval bit-identical to the stored profile interval. The profile reference is an allocation reference (§6): lead `08` counts addresses back from the revolution, and lead `0a` counts them forward. In a stated allocation journal it names the profile curve, or a class-`24` or class-`14` record of that curve, and no interval match is necessary. Numeric equality between the profile reference and a circle record identity supplies no binding. Missing or multiple interval matches leave the profile unresolved. Let `(X,Y,A)` be the revolution's right-handed frame, `O` its axis origin, and `(c1,c2,r)` the circle fields. The model-space profile circle has center `(O·X)X + c1Y + c2A`, normal `X`, zero-angle direction `Y`, radius `r`, and the stored profile interval. The surface revolves that directrix about `(O,A)` over `[angular_lo/scale, angular_hi/scale]`.

For `c1 != 0`, the construction is an exact torus with center `(O·X)X + c2A`, axis `A`, zero-azimuth direction `sign(c1)Y`, major radius `|c1|`, and minor radius `r`. The minor radius may exceed the major radius. A face-local free-form carrier binds to this torus only when its boundary has at least two distinct witnesses and every witness lies on exactly one resolved revolution carrier. The witnesses are the vertices and the middle of each edge that has a curve and an interval. When an edge construction names two face carriers bound to the same torus, its endpoints select a unique meridian-circle center and its endpoint sweep equals the stored profile-interval length divided by `r`; that edge is the corresponding exact meridian arc. Missing or multiple face-carrier or meridian-center matches remain unresolved.

---

## 6. Object-stream record framing (`a5` / `a8` / `b5` families)

The object stream is a contiguous run of length-framed records in two width-prefixed families.

```text
A-family (u32 length):  byte0 = 0xA4 + W  (a5/a6/a7 for W=1/2/3), flag 0x03/0x13/0x83
  +2 class  +3 payload_len:u32le  +7 header_token (W bytes)  payload @ +7+W  next @ +7+W+payload_len
B-family (u8 length):   byte0 = 0xB1 + W  (b2/b3/b4), flag bytes 0x03/0x13/0x83
  +2 class  +3 payload_len:u8  +4 header_token (W bytes)  payload @ +4+W  next @ +4+W+payload_len
```

Header width and flag are independent; all three flags occur with width-1 records and wide records retain flag `0x03`. Flag bit `0x08` adds a two-byte header suffix. `W` counts the suffix, so the token has `W−2` bytes and the suffix follows it. A suffixed frame occurs only in an allocation run. The header token is a retained compact integer, not a per-record object id. In a consolidated class-`5e` edge header, width 1 stores `4n+1`, width 2 stores `04 <n:u8>`, and width 3 stores `08 <n:u16le>`. Use the shortest admitted width: 1 for `n <= 63`, 2 for `64 <= n <= 255`, and 3 for larger u16 values. The integer does not select the edge payload grammar, reference forms, terminal, flag, or definition class. Retain its raw encoding and declared width independently of the five-reference payload. The native `header_token` field stores the little-endian packed token bytes; it is not the decoded compact integer. The frame is length-closed (walking lands exactly on each next record and on the cluster end). A literal marker scan (e.g. `find b"\xa5\x03\x20"`) is both lossy (misses wide-header `a6`/`a7` records, real geometry) and noisy (in-payload coincidences); census by the frame walk, not by marker hits. The compact integer code (shared by `4n+1` header ints and leading operands): read byte `F`: if `F ≡ 1 (mod 4)` value is `(F−1)/4`; if `F = 4·w`, value is the next `w` bytes LE.

An `allocation_ref` accepts the compact integer code, `06 <u8>`, `0a <u16le>`, or one nonzero byte whose low two bits are `10` or `11`. The encoding form is part of the reference. References count allocation addresses, not records. In frame headers, `4n+1` and `4w` (`w`-byte LE) tokens step the running allocation address forward by `n`. The `4n+3`, `06 <u8>`, `0a <u16le>`, and width-4 `0e <u24le>` header tokens step it backward by `n+1`. The address of a frame is the running address after its token. In payload references, `4n+1` and `4w` name the frame at `address − n`. The `4n+3`, `06 <u8>`, `0a <u16le>`, and `0e <u24le>` forms name the frame at `address + n + 1`. `4n+2` is a distinct selector form.

A consolidated stream can state its allocation journal. The stream starts with `01 <u32le>`, where the word is the stream length minus five, and two version strings that each follow a `u32le` length. The preface ends with an 11-byte frame:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8[3]` | journal lead `a8 06 7a` |
| `+3` | `u32le` | retained preface word |
| `+7` | `u32le` | journal length in bytes |

The journal follows this frame. Length-closed A-family and B-family frames fill the journal exactly, and each header token is a valid address step. The running address is zero before the first frame, and every frame of the journal applies its step. The first token can have four bytes. A stream whose stated extent does not close in this way has no stated journal, and marker runs supply its frames.

Object-stream `05 08 01` coordinate rows are unframed allocations outside the complete A/B and B5/A8 record ranges. Marker-like bytes within a length-closed payload are payload data and do not participate in endpoint-locus binding.

### 6.1 `a5 03 34` freeform surface (consolidated class)

Payload: `degU` and `K_U` (`4n+1` codes), array marker (forms below), `K_U` distinct finite U knots (f64le), then `degV`/`K_V`/marker/V-knots, a mode byte (`0x01` non-rational / `0x05` rational), the pole grid (nu×nv×3 f64le, 24-byte stride), an optional weight payload, and a limit/parameterization tail. **Only strictly increasing distinct knots are stored.** A direction with exactly two distinct knots is a single Bézier span for every positive stored degree: both endpoint multiplicities are `degree+1`, and the pole count is `degree+1`. Degree-1 and degree-3 directions use clamped multiplicities `[degree+1,1,…,1,degree+1]`. Degree 5 uses the clamped C2 policy `[6,3,…,3,6]`, so `n_control = Σmult − degree − 1 = 3·K`. The other degrees take the implied multiplicities and the losses of an uncompressed `A_34` axis (below). Poles and `05 08 01` vertex coordinates share the identity world frame. Rational weights (mode `0x05`) are either `00` followed by a complete `nu×nv` f64le grid or a row program. A row command is `01` or `05` followed by a row control; `05` also stores a count. Command `02` copies the preceding expanded row. Mode `0x05` also stores the weight grid as `nu×nv` finite positive `f64le` values in pole order. That direct grid charges `geometry.surface-weight-grid-inferred`. Uncompressed `u32le` class-`0x34` surfaces store positive `f64le` weights and refuse zero, negative, or non-finite weights. The tail carries current-limits + original parameterization (`param_after = coef·param_before + shift`) and extrapolation flags/data.

The array marker is `0x0c` or `0x08` followed by one canonical one-byte
`4n+1` compact value (`0 ≤ n ≤ 63`). A sheet-owned surface admits every
such compact value. A non-owned surface restricts the compact value to
decoded integers one through five. The value *n* is the count of knots before
the first patch of the axis. It is zero for the marker `0x0c`. These knots
belong to the extrapolated part of the surface.

The three-byte weight-row prefix stores its command and row control:

| Weight-row offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | row command `01` or `05` |
| `+1` | `u16le` | row control |

The five-byte repeated weight-row prefix adds one field:

| Weight-row offset | Type | Meaning |
| --- | --- | --- |
| `+3` | `u16le` | leading-repeat count for command `05` |

Command `01` with row control `0003` or `0007` stores `ceil(nv/2)` finite nonzero f64le seeds. Append the first `floor(nv/2)` seeds in reverse order to complete the row. The reading of another row control is an assumption and charges `geometry.surface-weights-inferred` (RW-01).



The frame carries no inline persistent object id. Its byte offset in the object stream identifies the consolidated surface carrier.

A non-owned A5 surface tail is length-closed and has one of three forms. Each begins with `05 <u_code:4n+1> 05 <v_code:4n+1>`, eight finite f64 values `<u_min,u_max,v_min,v_max,coef_u,shift_u,coef_v,shift_v>` with `u_min<u_max`, `v_min<v_max`, and nonzero `coef_u` and `coef_v` (admitting `|coef - 1.0| <= 1e-12` with `shift == 0.0` as an identity affine map), then three flags. The 133-byte form uses flags `01 01 01`, seven continuation f64 values that are all zero, and suffix `01 00 01 00 07 07`. The 141-byte form uses flags `01 01 01` or `05 05 01`, eight finite continuation f64 values, and suffix `01 00 01 00 07 07`, `01 00 09 00 07 07`, `09 00 09 00 07 07`, or `01 00 01 00 07 01`. Suffix `01 00 01 00 07 01` charges `geometry.surface-weight-grid-inferred`. The flag lane and suffix choice are independent. The 142-byte form uses either flag lane, eight finite continuation f64 values, and suffix `<4n+1> 00 (01|05|09|0d|11|15|19) 01 <4n+1> 07 07`. The frame ends after the suffix.

In an A5 sheet-owned surface, a degree-one axis with two distinct knots also admits the one-byte array marker `0e`. Two increasing f64 knot values follow that marker, and the axis has two poles. The distinct-knot counts use compact unsigned
integers. The four terminal patch identifiers also use compact unsigned integers. The eight parameter values follow the fourth identifier. The continuation and suffix lengths are independent of the identifier widths. The 141-byte tail also admits suffixes `05 00 05 00 07 07`,
`05 00 09 00 07 07`, and `09 00 01 00 07 07`. In the 142-byte tail
the second control pair can begin with `01` and the V limits can descend.
In the 142-byte owned tail, an upper U patch identifier above one admits
a descending U local interval.

Sheet-owned tails are length-closed by their descriptor suffix. Their total length follows the compact identifier widths, continuation count, and descriptor widths. The continuation has seven zero f64 values in the 133-byte form and eight finite f64 values in the other forms. The flags are `01 01 01` or `05 05 01`; the seven-value continuation uses `01 01 01`. The lengths 133, 141, and 142 count one byte per identifier; wider identifiers shift every following field by their additional byte count.

The sheet-owned tail suffix stores one extrapolation descriptor per axis in U, V order, followed by `07 07`. Each descriptor contains one compact unsigned count, one presence byte, and a second compact unsigned count when presence is `01`. Presence `00` ends the descriptor after the first count. The presence bytes and compact widths determine the suffix length. Both descriptors can contain a second count.
The pole grid and its increasing knot vectors define the carrier chart.

The four identifiers of an A5 tail are the lower and the upper patch of U, and
then of V. A patch identifier counts from one. A limit is an offset from the
first knot of its patch: `t = K[n + patch − 1] + local`, where *n* is the count
of the array marker. The limits thus select a part of the knot domain. The
faces of the surface lie in that part, and their loops trim the surface. The
neutral surface keeps its full knot domains. A limit that is not at an end of a
patch, or a map that is not the identity, charges
`geometry.surface-parameters-not-transferred`.

The 6-byte `b2 03 2e 01 05 05` record following an `a5 03 34` core is a standalone object.

A class-`2e` sheet surface wrapper contains one allocation reference to a
class-`34` tensor surface. The wrapper uses the referenced chart unchanged.

### 6.2 `a5 03 32` freeform 3D curve / rolling-ball fillet

Frames an explicit rolling-ball surface jet. A `u32le`-headed `a5 03 32` record uses `<count:u32le> <degree=5:u32le> <count_repeat:u32le>` (`2 <= count <= 4096`, `count == count_repeat`), knot marker `0x04` or `0x00 <flag:u32le>`, `count` strictly increasing `f64le` knots, a multiplicity mode, and three `count × 10 × f64le` jet blocks in position, first-derivative, and second-derivative order. Mode `0x01` stores no multiplicity lane. Mode `0x00` stores `count` `u32le` multiplicities: each end is `6`, and each interior value is `1` or `3`. An owned jet in this form ends with a 63-byte tail: `<t0:f64le> <t1:f64le> <zero:f64le> <r1:f64le> <r2:f64le> <sign:i32le> <delta_r:f64le> <r3:f64le> <one:u16le> <zero:u8>`, with `sign` in `{-1, 1}`, `one = 1`, `zero = 0`, and chart V end `r1`. The transferred jet uses multiplicity six at every distinct knot. The width-1 frame header token is one canonical compact integer, encoded as `4n+1` for `0 ≤ n ≤ 63`; it is not a fixed enumeration. The header value does not select the construction kind, site count, degree, or numeric-continuation length. Retain its raw canonical value independently of the class-specific payload. The payload header is (`K`, degree 5, K-repeat, array marker), followed by K distinct knots and three K×80-byte blocks carrying values, first derivatives, and second derivatives. The array marker is the one-byte `0x0c` form, `0x08` followed by one canonical `4n+1` compact value, or `0x08 0x0f`. In a sheet-owned jet, the second byte after `0x08` also admits the `4n+3` compact form. Both compact forms close the same array header. Each aligned row has ten f64 channels: Limit1 `[0:3]`, Limit2 `[3:6]`, Center `[6:9]`, θ `[9]`, satisfying `|Center−Limit1|=|Center−Limit2|` and `θ = 2·arcsin(|Limit2−Limit1|/(2·|Limit1−Center|))`. Every scalar channel is reconstructed fit-free by the stored per-span quintic Hermite jet. The surface is `P(t,φ) = Center(t) + Rot(Limit1(t)−Center(t), normalize((Limit1(t)−Center(t))×(Limit2(t)−Center(t))), φ·θ(t))`. The complete aligned jet defines the native procedural carrier with multiplicity six at every piece boundary. Per-site radius classifies constant versus variable-radius instances. A part with freeform edges can carry zero `a5 03 32` records.

The rolling-ball tail starts after the knot lane, the multiplicity lane when the mode is `0x00`, and the three jet blocks. If
`R` is the frame offset, `W` is its header-token width, `H` is the encoded
`K,degree,K` prefix length, and `M` is the array-marker width, the tail starts at
`R + 7 + W + H + M + 248*K`. Use the encoded prefix length when a compact
integer occupies more than one byte. The 57-byte tail prefix is:

| Offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `f64le[5]` | current U limits, current V limits, reference scalar |
| `+40` | `u8` | retained control `03` or `05` |
| `+41` | `f64le[2]` | maximal V limits |

Every scalar is finite. Current U and V limits are ordered. The reference
scalar is positive. In the 79-byte, 87-byte, and `87 + 24*K`-byte forms, it
is bit-identical to the current V upper limit. Maximal V contains current V.
The station rails and center define the ball radius. The terminal transverse
chart extent sets the V parameter scale. A class-`30` result window retains
that scale and the support's native U knot domain. The retained V limits keep
the full transverse chart extent. A stated V window that differs beyond the
chart tolerance charges `geometry.rolling-result-window-inferred`, including
when only a cached carrier is available.

The 79-byte form has this 22-byte suffix after the prefix:

| Suffix offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[6]` | absent scalar jet: `05 00 a b 00 00` |
| `+6` | `f64le[2]` | maximal U limits |

The flag `a` is one when the maximal U lower limit is above the first knot, and
`b` is one when the maximal U upper limit is below the last knot. Each flag is
zero otherwise. The flags have this meaning in the 79-byte, 87-byte, and
89-byte forms. On the 79-byte and 87-byte forms, maximal U contains current U;
on the 89-byte form, `a` or `b` equal to one (or limits strictly
inside the knot range) permits maximal U inside the corresponding current U
limit. When a flag disagrees with the maximal U limits against the knot range
while the numeric limits themselves are consistent, the decoder keeps the
surface and reports `geometry.rolling-tail-flag-inferred`. Both curve decoding
and retained continuation extraction apply the same tail rule. The 89-byte
sheet forms (`05 00 a b 00 00` with a positive terminal transverse extent, and
`01 00 a b 00 00` with a doubled current V span) and the `89 + 24*K` mapped
sheet form are admitted for owned/sheet records and retained continuations. On
non-owned records, the repeated or 89-byte form-5 tail requires the terminal
scalar to match the reference scalar bit for bit, and the `01` doubled-span
form is rejected.

The 87-byte form adds one `f64le` copy of the reference scalar. The absent-jet
branch supplies no parameter map.

The 89-byte form has a six-byte branch `05 00 a b 00 00`, where `a` and `b` are each zero or one. It then stores maximal U limits, one positive terminal transverse extent scalar, and a two-byte zero terminal. The branch state is retained with the source record.

| Suffix offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[6]` | branch `05 00 a b 00 00` |
| `+6` | `f64le[2]` | maximal U limits |
| `+22` | `f64le` | terminal transverse extent |
| `+30` | `bytes[2]` | zero terminal |

The 89-byte form with branch `01 00 a b 00 00` uses the same suffix field
offsets. Current V runs from zero to twice the reference scalar. Divide
native V by the reference scalar to obtain the multiplier of the stored
opening angle. The terminal scalar equals the reference scalar.
For a variable-radius section, evaluate the first rail and center at the
section's U parameter. Their distance is the section radius. A jet whose
station radii differ by more than the station tolerance is a variable-radius
jet. The `u32le`-headed tail starts with the same five scalars.

The explicit scalar-jet form is `87 + 24*K` bytes. After the prefix it stores
`01 01`, then three finite `f64le[K]` lanes in value, first-derivative, and
second-derivative order. The derivatives use the rolling-ball U parameter.
The lanes define a scalar quintic Hermite jet on the same knots as the surface
jet. A `u32le` terminal in `{0,1}` follows the lanes, then maximal U limits and
one bit-identical reference-scalar copy. The tail carries no curve identity.

The sheet-owned scalar-jet form has length `89 + 24*K`. Its suffix ends
with a scalar equal to the current V upper limit, then two zero bytes.
Current V starts at zero. Divide native V by the terminal scalar to obtain
the multiplier of the stored opening angle.

Maximal U is ordered and lies inside the knot domain. In the 89-byte branch with `b=1`, its upper limit may be below the current U upper limit; its lower limit remains at or below the current U lower limit. In the other branches, maximal U contains current U.
In the sheet-owned 89-byte form, `a=1` also permits the maximal U
lower limit to exceed the current U lower limit. In branch `05 00 a b 00 00`,
the terminal transverse chart extent is positive and independent of the
current V interval.
Current and maximal U limits are separate from the knot extremes. Each tail
production exhausts its declared logical frame. Retain the control, scalar
jet, terminal, and both limit pairs in the source record independently of the
transferred geometric jet.

### 6.3 Consolidated class-`0x20` pcurve-on-surface (`CATPSpline`)

A 2D spline in a support surface's parameter space. Its payload stores `degU`, `K` definition points, one global curve parameter, one `(U,V)` pair per point, and 2D tangent and second derivative values. The leading operand `op1` is the underlying support's persistent CGM tag within its geometry factory. Explicit and implicit factories have separate tag namespaces. A tag remains stable through object creation, removal of other objects, and factory streaming. The array marker is `0x0c` or `0x08` followed by a one-byte `4q+1` or `4q+3` value. Both compact forms encode the leading-extrapolation count `q`. A sheet-owned
pcurve can instead use `08 06 <q:u8>` for counts from 64 through 255. This form
repeats the same count as `06 <q:u8>` after the knot array and the repeated
definition-point count. With a one-byte extrapolation control, the sheet-owned channel header after the knots can instead be `14 <K:u16le>`. This three-byte header repeats the definition-point count `K`.

The sheet-owned form with a compact array marker can use `14 <K:u16le>`
after the knot array. This header supplies the repeated site count and
precedes the first UV channel.

For a sheet-owned count between 256 and 511, a second form uses
`14 <low byte of K> <4n+1>`, where `n` repeats the leading extrapolation
count. Accept this reading only with the trailer `07 01 04 m:u8 00`
and when the active interval equals knots `n` and `K-1-m`. The trailing
count `m` excludes the sites following the active interval.

The compact tag is separate from a physical file offset, record ordinal, allocation reference, and framed header token. Numeric equality supplies a candidate for an admitted typed identity relation; uniqueness and that relation's chart and endpoint invariants must also hold. Tags in separate factories or documents do not define a common identity.

The complete consolidated A-family width-1/2/3 class-`34` surface and B-family width-1/2/3 class-`27`, `28`, `29`, `2a`, `2b`, and `2d` carrier payloads store geometry without their own persistent surface tag. The class-`2d` profile reference names its profile. A unique construction or geometric witness can bind one of these carriers as neutral support geometry. Such a binding does not assign `op1` to the carrier record. An unresolved support retains its tag and pcurve; numeric proximity and equal geometric loci do not supply the missing identity relation.

`b2 03 20` is the B-family form with the same support reference, degree, knot-site parameters, U/V values, first derivatives, second derivatives, and native range. Wide `a6/a7` and `b3/b4` records use identical payload grammars. The standard trailer is `07` or `07 00`. A sheet-owned occurrence also uses
`07 01 <control:u8> 00` after the active interval. The control is odd and is
retained independently of the knot, derivative, and active-interval lanes.

Class-`16` curves, class-`21` pcurves, and `u32le`-headed class-`34` surfaces store a spline axis in one form: `<degree> <K> <marker> <knots:f64le[K]> [multiplicities]`. The knots are distinct and strictly increasing, with `K >= 2`. A header with `u32le` integers and a header with compact integers have these markers:

| Header | Marker | Meaning |
|---|---|---|
| compact | `0c` | no leading knots, implicit multiplicities |
| compact | `08 <leading:compact>` | leading knots, implicit multiplicities |
| compact | `04` | no leading knots, `K` compact multiplicities after the knots |
| compact | `00 <leading:compact>` | leading knots, `K` compact multiplicities after the knots |
| `u32le` | `04` | no leading knots |
| `u32le` | `00 <leading:u32le>` | leading knots |

With `u32le` integers, a byte after the knots selects the multiplicities: `01` for implicit ones, or `00` and `K` `u32le` values. The leading count is the number of knots before the active range. An implicit multiplicity is `degree + 1` at the two ends. It is `1` at an interior knot for degrees `1` through `3`, and `3` for degree `5`. A stored multiplicity is in `1..=degree + 1`. The axis has `sum(multiplicities) - degree - 1` poles, and at least `degree + 1`.

A `u32le`-headed class-`21` pcurve (`A_21` and `B_21`) stores `<support_ref> 00 00 <axis> <poles:f64le[2*pole_count]> 01 00 <span_count:u32le> <leading:u32le> 00 00 <last_span:f64le> <scale:f64le=1> <shift:f64le=0> 00 fe ff`. The active range starts after `leading` knot intervals and has `span_count` intervals.

A compact class-`21` pcurve stores `<support_ref> <form:u8> [span_count:compact] [scalar:f64le] <last_span:f64le> <axis> <poles:f64le[2*pole_count]> [trailing:compact] [terminal:compact]`. The bits of the form select the optional fields. Forms with bit `04` (`16`, `1e`, `3e`, and `7e`) have one active span and store no span count. Forms `1a`, `3a`, and `7a` store it. The two-byte head `38 01` has the same fields as `3a`. Form `16` stores one positive scalar before the span length. Forms with bit `20` (`3a`, `3e`, `7a`, and `7e`) store the count of trailing spans after the poles. Forms with bit `40` (`7a` and `7e`) store a terminal control after that count. `last_span` is the length of the last active span. The leading, active, and trailing spans fill the knot intervals. The active range is the parameter range of the pcurve, and the NURBS keeps all knots and poles. The terminal control is `1` in the ordinary form. A form with a leading or trailing span can have terminal control `2`. Its role remains unassigned; see PT-01.

Form `0e` stores one cubic span with explicit limits: `<support_ref> 0e <span:f64le> <upper:f64le> <lower:f64le> 0d 09 0e <lower:f64le> <upper:f64le> <poles:f64le[8]>`. The limits repeat exactly, with `lower < upper` and `span = upper - lower`. They are the end knots, each with multiplicity four.

Class-`0x20` (`A_20` and `B_20`) `u32le`-headed quintic UV jet pcurves store `<support_ref> <degree:u32le> <nknots:u32le> <knot_marker> <knots:f64le[nknots]> 01 <nknots2:u16le> <lane_flag:u16le> <u,v,du,dv:f64le[4*nknots]> 01 00 <d2u,d2v:f64le[2*nknots]>`, where `degree == 5`, `2 <= nknots <= 4096`, `knot_marker` is `0x04` or `0x00 <flag:u32le>`, `knots` are strictly increasing, `nknots2 == nknots`, and marker `01 00` precedes the second-derivative lanes. An optional 18-byte `fe ff` range tail appends `<t0:f64le> <t1:f64le> fe ff` with `t0 < t1` after the second derivatives; an empty tail selects `[knots[0], knots[nknots-1]]`.

A `b2 03 18` UV line pcurve with a one-byte `support_ref` and marker `00 00` has a fixed 51-byte payload `<support_ref:u8> <marker:00 00> <u0:f64le> <v0:f64le> <du:f64le> <dv:f64le> <t0:f64le> <t1:f64le>` with `t0 < t1`, defining `(u(t), v(t)) = (u0 + t*du, v0 + t*dv)` on `[t0, t1]`.

An uncompressed `u32le`-headed `A_34` (`a5 03 34`) NURBS surface stores U then V axes, `[mode:u16le]` (`0` polynomial, `1` rational), `u_count * v_count` XYZ poles (`3×f64le`), optional `u_count * v_count` positive `f64le` weights when rational, and a tail of at least 152 bytes. Each axis stores `<degree:u32le> <distinct_count:u32le>` (`1 <= degree <= 64`, `distinct_count >= 2`), knot marker `0x04` (or `0x00` plus `<flag:u32le>`), `distinct_count` strictly increasing `f64le` distinct knots, and multiplicity mode `0x01` (standard clamped interior multiplicity `1` for degrees `1..=3` or two knots, `2` for degree `4`, `3` for degree `5`, and `degree-2` for a higher degree) or `0x00` plus `distinct_count` explicit `u32le` multiplicities in `1..=degree+1`. Implied multiplicities of an axis with more than two distinct knots charge `geometry.nurbs-degree4-interior-inferred` for degree 4 and `geometry.nurbs-interior-multiplicity-inferred` for a degree above 5. A 152-byte `A_34` tail stores the knot ordinals `<u_lo,u_hi,v_lo,v_hi:u16le[4]>` at `+0`, `<u_min,u_max,v_min,v_max,u_scale,u_shift,v_scale,v_shift:f64le[8]>` at `+8`, 76 reserved bytes at `+72`, and one `u16le` terminal per axis at `+148` (or in the final four bytes of any tail of 152 or more bytes). Terminal `fffe` states an open axis and `0000` a closed axis. The word after a `0x00` knot marker counts the knots before the active range. Each stored limit is an offset from the knot that its ordinal selects, by the rule for swept surfaces in §6.5. The surface keeps its full knot domains, and its pcurves use the knot parameters. The loops of a face trim the surface where its limits do not reach the first and last knot. A limit that is not at an end of a patch, a scale other than 1, and a shift other than 0 charge `geometry.surface-parameters-not-transferred`.

When the `op1` support identity equals the persistent record identifier of exactly one class-`19` analytic circle and the pcurve has constant V with the same arc-length U range, that circle is the pcurve's support. Repeated class-`19` records carrying the identity leave the support unresolved. Without an identity match, the same chart invariants bind a circle only when exactly one class-`19` record satisfies them.

A consolidated class-`0x28` cylinder retains the compact representation operand when its complete frame header closes under the compact grammar. The packed header token and declared width are retained for every cylinder. A class-`0x20` support operand selects a cylinder only when that value occurs on exactly one retained cylinder and on no class-`19` record, and both pcurve endpoint lifts reach serialized object-stream vertices within `2e-3` mm. A duplicate operand or a failed endpoint witness leaves the support unresolved. Other consolidated analytic carriers require their chart and endpoint witnesses. Cylinder frames retain their own byte offsets and parameter domains independently of adjacent class-`0x60` reference lists.

When the class-`0x20` support identity equals the tag of exactly one decoded standard `00 33` carrier in the face-local `SurfacicReps` roster, that carrier is the pcurve support. The pcurve uses the carrier's stored parameter chart without a rechart. Its parameter-interval endpoints must lift through that carrier to the edge's serialized endpoint loci before the side can bind to a standard edge or face. Duplicate standard carrier tags, an unknown carrier geometry, or a failed endpoint lift leave the side unresolved; the decoder does not select a face-local row by output order.

Before this standard-carrier lookup, a class-`0x20` `op1` identity is canonicalized through the outer alias rows in §7.5 when its raw tag selects exactly one retained alias row with a canonical surface-roster tag. A direct surface-support row canonicalizes to its own tag. A grouped non-surface row canonicalizes to the tag of the unique direct surface-support row with the same `(prototype, group_id)`. A missing group target, duplicate raw alias tag, or duplicate direct target produces no canonical identity and prevents the standard-carrier lookup; the raw alias tag is not used as a fallback. This alias closure applies to the persistent support identity only. B5 object-stream references and allocation operands remain in their own namespaces.

For a validated class-`2b` torus chart, stored pcurve coordinates map to neutral torus angles as `u = U/major_scale` and `v = V/minor_scale`. The torus is the pcurve's support when both endpoint lifts match stored object-stream vertices within `2e-3` mm and exactly one class-`2b` chart satisfies that relation. Multiple matching torus charts leave the support unresolved.

For a validated class-`2a` sphere chart, stored pcurve coordinates are the neutral azimuth and latitude angles multiplied by the `construction_radius` of the record (§5.13); divide both coordinates and both derivative lanes by it to obtain the neutral chart. The sphere is the pcurve's support when both endpoint lifts match stored object-stream vertices within `2e-3` mm and exactly one class-`2a` chart satisfies that relation. Multiple matching sphere charts leave the support unresolved.

For a co-parametric edge block, each uniquely bound analytic carrier lifts every pcurve definition site into the common edge parameterization. A NURBS carrier with signed normal offset `d` lifts a site as `S(u,v) + d·normalize(Su(u,v)×Sv(u,v))`; a degenerate tangent pair has no lift. When neither side has an analytic binding, the ordered pair of zero-offset NURBS carriers is bound only when exactly one ordered carrier pair gives equal site counts and index-aligned 3D sites agreeing within `2e-3` mm. A repeated or alternate agreeing carrier pair leaves both sides unresolved. A nonzero NURBS offset requires a previously bound side to provide the shared 3D sites. All liftable sides have equal site counts and their index-aligned 3D sites agree within `2e-3` mm. Disagreement invalidates the shared locus sequence rather than selecting one side. Its first and last sites are the shared 3D endpoint loci.

A resolved edge block binds to a standard edge when its shared 3D endpoint loci match the vertex positions of exactly one pcurve-less standard edge within `2e-3` mm. Either endpoint order matches; the reverse order reverses every side pcurve over the block's parameter range. The block's two sides bind to that edge's two face carriers by locus identity: a side with a uniquely bound carrier takes the standard carrier with the same locus, and the free side takes the other. The block carries no face reference, so no other correspondence between a side and a face exists.

Each side stores its jet in its own carrier's chart. The free side's carrier is not the standard face carrier, so its stored chart needs a chart relation before the jet describes the face:

| free-side standard carrier | chart relation | recovery                               |
| -------------------------- | -------------- | -------------------------------------- |
| plane                      | plane isometry | solved from the block's shared 3D loci |
| any other kind             | none defined   | none                                   |

The plane isometry is the one rigid motion of the parameter plane that carries every stored definition site onto the image of its shared locus in the target plane's chart. It exists when every shared locus lies on the target plane and the stored sites are not collinear. It applies to the stored positions, and its linear part alone applies to the stored first and second derivatives.

A side pcurve binds to a face's coedge only with an endpoint-lift witness: the pcurve's parameter-interval extremes, mapped through that face's carrier, reach the edge's two vertex positions in either order, within `0.01` mm widened by any stored edge, vertex, or face tolerance. A lifted consolidated 3D curve binds to the standard edge under the same endpoint witness, using the stored edge and vertex tolerances. A carrier with no geometry has no chart, admits no witness, and keeps the pairing. Each side takes the witness independently; a side without it is not bound.

A complete consolidated edge run is the contiguous framed sequence `F:20, F:20, B:23, B:06, B:06, B:5e`, where both class-`20` records use the same A or B family. The first two records are its side pcurves, `23` is their shared parameter packet, the two `06` records are the side uses in the same order, and `5e` is the native edge node. In the five-reference `5e` layout the references identify, in order, the 3D curve support, start vertex, end vertex, start endpoint parameter, and end endpoint parameter. Curve and parameter references use compact integers. Each vertex reference independently uses a compact integer, `06 <u8>`, `0a <u16le>`, or a raw byte that is not a compact token. An intervening framed record terminates the run.

The compact successor edge run is `B:5e, B:24, B:06, B:06`. Let `d` be the class-`24` compact operand. The node endpoint selectors are `(1,2)` and the two use vectors are `(1,d+1)` and `(2,d+2)`, with senses `88` and `84`. Checked addition is required. A compact counted class-`62` owner uses only `4n+3` references to name zero-based allocation ordinals of owned class-`5e` frames. The allocation sequence begins with the first contiguous frame after the owner packet and ends at a source boundary, framing gap, class-`5f` or class-`62` frame, or the single-child class-`65` separator. Edge-node ordinals therefore identify occurrences within that owner allocation, not objects in the file-global journal.

A sheet-owned class-`5e` edge can store its curve map and two parameter
references as `0e <u24le>`. Read this form only when the map value exceeds
65535, the two vertex operands follow the map, and the parameter values
are the map value plus one and plus two in order. A single terminal must
close the frame. Else use the compact reference grammar, in which `0e`
can be a one-byte selector.

A separate width-coded class-`5e` production has a five-byte payload: four
one-byte allocation references followed by one terminal. Each reference uses
`4n+1` or `4n+3`. The terminal uses the same single-byte decomposition as the
five-reference production. The terminals are `01`, `02`, `21`, and
`25`. For example, `b2 03 5e 05 05 09 0f 07 0b 21` is one complete frame, with
header value one, four reference values `(2,3,1,2)` in forms
`(backward_distance,owned_child,owned_child,owned_child)`, and terminal value
eight in backward-distance form.

For compact class-`5e` endpoint walks, the local allocation sequence contains only B-family class-`5d` vertex records and class-`5e` edge records. A framing gap or bounded record-source boundary starts a new allocation scope. A source is one directory descriptor, and its extents are concatenated in logical-offset order. Extent fragmentation does not add a scope boundary or remove a spanning frame from ordinal accounting. Relative endpoint walks, predecessor-layout ownership, and logical adjacency can cross physical extents of one source but never cross a bounded record-source boundary. From edge ordinal `i`, a `4n+3` endpoint targets ordinal `i+1+n`, and a `4n+1` endpoint targets ordinal `i-n`; both operations are checked. A class-`5d` target is the endpoint vertex. A class-`5e` target resolves recursively to that edge's end endpoint. A cycle or a target outside the same scope leaves the endpoint unresolved.

An adjacent counted face owner can also close its endpoint allocation over every framed record following the owner. Each second reference in its pairs selects a distinct owned-child `B:5e` frame. For those edges the same relative endpoint operations select direct `B:5d` frames in that allocation. A complete candidate has at least three edges and forms one connected simple cycle. A framing gap, source boundary, `B:5f` or `B:62` frame, or the single-child `B:65` allocation separator ends the allocation. An edge selected by the counted owner whose two endpoints use relative forms receives endpoint identities only from a complete candidate. When this candidate and the filtered endpoint walk both form complete cycles with different endpoint records, the endpoints remain unresolved.

When both middle references use the `4w` width-coded form, each operand is a forward distance in the complete consolidated framed-record sequence of the same bounded record source. From edge-record index `i`, operand `d` selects record `i+d`. The pair supplies ordered endpoint identities only when both checked targets are B-family class-`18` endpoint records. Equal target-record offsets join incident edges. A missing target, a source-boundary crossing, a target of another class, or a mixed middle-reference encoding leaves both endpoints unresolved. The other explicit selector forms do not participate in either endpoint walk.

More generally, an immediately adjacent B-family class-`23`, class-`24`, or class-`25` record is the edge-definition frame owned by a `B:06, B:06, B:5e` run. The relation is structural: an intervening framed record leaves the use run without an edge-definition frame. Each definition retains its width, flag, header token, class, and complete class-specific payload.

The nine-scalar class-`23` definition has payload `82 <compact operand> <compact operand> <persistent operand> <nine f64le scalars>`. The persistent operand uses the compact grammar or `0a <u16le>`. The scalar lane consumes the remainder of the frame, every value is finite, and the three `(start,end,tolerance)` triples are equal with unit scalar 5. The preceding width-coded frame header token is separate from the payload operands.

An eight-scalar class-`23` parameter map has this 70-byte payload:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | map marker `82` |
| `+1` | `u8[2]` | ordered local slots `05 09` or `09 05` |
| `+3` | `bytes[3]` | fixed operand `0a 87 0d`, value 3463 |
| `+6` | `f64le[2]` | target parameter interval |
| `+22` | `f64le` | positive endpoint tolerance |
| `+30` | `f64le[2]` | source parameter interval |
| `+46` | `f64le` | positive parameter scale |
| `+54` | `f64le` | parameter offset |
| `+62` | `f64le` | repeated endpoint tolerance |

Every scalar is finite. Both intervals are strictly increasing. The two tolerance
words are identical. For local slot order `(1,2)`, the map is
`target=scale·source+offset`; each endpoint residual is at most the stored
tolerance. The reversed `(2,1)` identity form has identical source and target
intervals, unit scale, and zero offset. Retain the slot order. The fixed operand
is the constant 3463. The surrounding source-closed production supplies the
representation identity and geometric placement.

A compact class-`24` definition has payload `81 <compact operand d> 0f 87` and no scalar lane. A source-closed edge-use production has use vectors `(1,d+1)` and `(2,d+2)` and senses `88` and `84`. The contiguous sequence is either `24,06,06,5e`, with node parameter selectors `(2,1)`, or `5e,24,06,06`, with selectors `(1,2)`. The compact operand supplies an edge-use relation.

A sheet-owned class-`24` map retains allocation-reference operands in target-then-source order. Its source relation maps the second representation to the first.

A scalar class-`24` domain relation begins with marker `82`, two representation operands, and `0a <selector:u16le>` or `0b <selector:u16le>`. The generic compact-operand production uses source-then-target order:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | domain-relation marker `82` |

The first scalar follows the selector. Offsets in the next table are relative to that scalar:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `f64le` | target lower parameter |
| `+8` | `f64le` | target upper parameter |
| `+16` | `f64le` | signed accuracy |

The selector determines every subsequent word:

| Selector | Source relation after the target fields | Target sites after the source relation |
| --- | --- | --- |
| `0587` | absent | absent |
| `0586` | absent | lower |
| `0585` | absent | upper |
| `0584`, `0001` | absent | lower, upper |
| `0987` | source lower, upper; implicit identity map | absent |
| `0985` | source lower, upper; implicit identity map | upper |
| `0984` | source lower, upper; implicit identity map | lower, upper |
| `0d87` | source lower, upper, scale, offset | absent |
| `0d86` | source lower, upper, scale, offset | lower |
| `0d85` | source lower, upper, scale, offset | upper |
| `0d84`, `0003` | source lower, upper, scale, offset | lower, upper |

Every scalar is finite, and target and stored source intervals are strictly increasing. Affine scale is nonzero and may be negative. The affine equation is `target=scale·source+offset`; negative scale pairs source upper with target lower and source lower with target upper. Identity endpoints and affine evaluations agree with target endpoints under `abs=1e-7`, `rel=1e-12`, using the sum of absolute and relative bounds. The same bound admits rounding at stored target sites; both sites, when present, are ordered lower then upper. Absent source relations and absent sites have no serialized words.

Lead `0a` appends one absolute-accuracy word, bit-identical to the magnitude of the signed accuracy. Lead `0b` omits this word and requires signed accuracy to be zero, retaining its sign. The complete frame is consumed. Selectors `0001` and `0003` retain their distinct encoded values. The two operands refer to source-local parameter representations. Geometric data belongs to the referenced carriers.

A B-family scalar class-`25` parameter map uses the complete key `b2/b3/b4 03 25`. The A8 key `a8 03 25` identifies a separate extrusion directrix. The `a5 03 25` map uses the same scalar-map payload grammar with a 32-bit payload length and a one-byte header token. Source-map fit-tolerance resolution also accepts class-`23` (`a5/a6/a7 03 23` and `b2/b3/b4 03 23`) records using this same scalar-map payload grammar (including affine and sampled `0x1584`–`0x1587` selectors). A scalar map begins with marker `82`, a target-representation allocation operand, a source-representation allocation operand, and `0a <selector:u16le>` or `0b <selector:u16le>`. Allocation operands use the compact grammar, `06 <u8>`, `0a <u16le>`, or a nonzero single-byte `4n+2` or `4n+3` form. Their addressing forms remain distinct. The selector is a layout code, not a third operand.

In a contiguous bounded record source, the allocation address after a frame is the sum of the decoded compact header integers through that frame. A width-coded class-`25` operand selects the frame at the map address minus the operand value. An owned-child operand selects the corresponding forward record in the map's owned allocation. The first operand selects the representation of the stored target range. The second operand selects the representation of the source relation. A class-`18` line or class-`20` pcurve selects its carrier at its own address minus its leading compact operand. Each lookup stays in the same contiguous source scope and requires one target at the selected address.

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | parameter-map marker `82` |

The first scalar follows the selector. These offsets are relative to that scalar:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `f64le` | target lower parameter |
| `+8` | `f64le` | target upper parameter |
| `+16` | `f64le` | signed accuracy |

The selector determines the source relation and the target sites:

| Selector | Source relation | Target sites |
| --- | --- | --- |
| `0d87` | affine | absent |
| `0d86` | affine | lower |
| `0d85` | affine | upper |
| `0d84` | affine | lower, upper |
| `0585` | absent | upper |
| `1587` | paired samples | absent |
| `1586` | paired samples | lower |
| `1585` | paired samples | upper |
| `1584` | paired samples | lower, upper |

An affine source relation follows the target fields with these words:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+24` | `f64le` | source lower parameter |
| `+32` | `f64le` | source upper parameter |
| `+40` | `f64le` | source-to-target scale |
| `+48` | `f64le` | source-to-target offset |

Both intervals are strictly increasing, and scale is finite and nonzero. The equation is `target=scale·source+offset`. Negative scale pairs source upper with target lower and source lower with target upper. Evaluated endpoints agree under the sum of `abs=1e-7` and `rel=1e-12` bounds. Selector `0585` stores no source interval or coefficients.

A sampled source relation requires lead `0a`. Its source bounds and count marker follow the target fields:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+24` | `f64le` | sampled source lower parameter |
| `+32` | `f64le` | sampled source upper parameter |
| `+40` | `u8` | paired-sample count `80+n` |

The count marker is followed by exactly `n` target parameters, then exactly `n` source parameters, all `f64le`. Array index pairs the two parameters. Target parameters are strictly increasing; source parameters are strictly increasing or strictly decreasing. Each sample lies within its named interval, allowing endpoint rounding by `1e-7 + 1e-12·max(|sample|,|endpoint|)`. The intervals are validity bounds; the arrays need not include interval endpoints. Array order supplies the pairing.

Stored target sites follow the affine coefficients or both sample arrays. Every site is finite and inside the target interval, with the endpoint rounding of the samples. Lower and upper sites, when both present, are ordered. Sites may be interior trim bounds.

Every scalar is finite. Lead `0a` appends one fit-tolerance word after the sites, with `fit_tolerance >= abs(signed_accuracy)` within `1e-12` times the largest endpoint magnitude of the target and source ranges. Fit tolerance is a distinct field. Lead `0b` omits that word and requires signed accuracy to be zero, retaining its sign. The selector-derived fields consume the complete frame. The two operands identify source-local parameter representations; the record contains parameter relations, not Cartesian geometry.

A class-`25` map with width-coded source and target operands `s` and `t` can be followed in the same bounded source by two contiguous B-family class-`06` frames. Each has flag `03`, one-byte header token `05`, and a payload with three allocation references. The first payload is `83 05 <s+1:width-coded> <t+1:width-coded> 8a`; the second is `83 09 <s+2:width-coded> <t+2:width-coded> 85`. Addition is checked. The frames retain their source offsets and payloads with the map.

A class-`25` descriptor edge run is the contiguous B-family sequence `18,25,06,06,5e`. Its class-`18` payload is `08 <identity:u16le> <control> <two or three f64le scalars>`, where control is `02` or `0a` and every scalar is finite. The descriptor is owned by that edge run only when the adjacent class-`25` payload closes under its scalar grammar.

An analytic circle edge run is the contiguous B-family sequence `18,19,23,06,06,5e` in one bounded record source. Its class-`23` affine map has local slots `(1,2)`, and the two use vectors are `(1,2)` and `(2,3)`. The map target interval is bit-identical to the class-`19` arc-length interval. The exact class-`18` descriptor supplies the source representation, and class `19` supplies the circle center pair, radius, interval, and chart shift. In source descriptors with control `08` or `88`, the first scalar and its negation repeat the map source limits within the stored map tolerance. Control `08` carries an explicit unit direction in its final scalar pair. Any intervening framed record breaks the carrier relation.

Every structurally complete `a5/a6/a7` or `b2/b3/b4 03 20` jet is retained as a typed native pcurve record when its support reference or edge run remains unbound. Once bound to a support surface and edge occurrence, the equivalent neutral degree-5 NURBS uses sixfold piece boundaries and retains the native evaluation range. Support identity and leading-extrapolation count remain attached to the native record.

A consolidated `b2/b3/b4 <flag> 27` plane carrier has a width-coded frame with flag `03`, `13`, or `83`, payload marker `b4`, a selector, and a finite f64 lane. Payload offsets are `+0` marker `b4` and `+1` selector. Selectors `ec`, `e4`, `c4`, `dc`, and `d4` have `+2` point XY (`2×f64le`). Selectors `d8` and `d0` have `+2` origin XYZ (`3×f64le`). The selector fixes the remaining layout:

| Selector | Direction fields | U direction | Bounds offset | Payload bytes |
|---|---|---|---:|---:|
| `ec` | none | `(1,0,0)` | `+18` | 50 |
| `e4` | `+18` direction X (`f64le`) | `(direction_x,0,0)` | `+26` | 58 |
| `c4` | `+18` direction XY (`2×f64le`) | `(direction_x,direction_y,0)` | `+34` | 66 |
| `dc` | none | `(0,1,0)` | `+18` | 50 |
| `d4` | `+18` direction Y (`f64le`) | `(0,direction_y,0)` | `+26` | 58 |
| `d8` | none | `(0,1,0)` | `+26` | 58 |
| `d0` | `+26` signed Y component (`f64le`) | `(0,direction_y,0)` | `+34` | 66 |

The one-component layout stores `+18` direction component (`f64le`): X for `e4` and Y for `d4`. The 50-byte implicit-axis payload has bounds at `+18`; the 58-byte one-component direction payload has bounds at `+26`; the 58-byte spatial-origin payload has bounds at `+26`; the 66-byte two-component direction payload has bounds at `+34`. Each bounds lane is `u_min,u_max,v_min,v_max` (`4×f64le`) and exhausts the payload. Both intervals are strictly increasing. All scalars are finite. U is horizontal and its hypot length differs from one by at most `1e-12`; no bound supplies a direction component. For selectors `ec`, `e4`, `c4`, `dc`, and `d4`, `origin=(point_x,point_y,0)`. For selectors `d8` and `d0`, `origin=(origin_x,origin_y,origin_z)`. Selector `d0` stores a Y component of magnitude one. In all selectors, `v_axis=(0,0,1)`, `normal=unit(u_axis×v_axis)`, and `P(U,V)=origin+U·u_axis+V·v_axis`. Header width and frame flag do not change the scalar layout. An unknown selector retains its complete nonempty finite lane without a neutral plane frame. A known selector with a different lane length, non-unit direction, or unordered bounds is invalid.

Sheet-owned class-`27` plane selectors retain their axis components and signs. Selector `08 68 1d` stores origin XYZ and V's signed Y component, with U=(1,0,0) and V=(0,v_y,0). Selector `08 e8 1d` has the same axes with v_y=1 and omits the direction scalar. These unrestricted payloads end after the frame scalars.

Selector `d4 a0` stores origin XYZ, U's X and Z components, and four bounds, with U=(u_x,0,u_z) and V=(0,1,0). This implicit-V form is 74 bytes. The 82-byte `d4 a0` form stores V's signed Y component between U and the four bounds. Its V axis is (0,v_y,0), with v_y equal to -1 or +1. Selector `d4 20` adds V's signed Y component before those bounds. Each axis is a unit vector and the completed frame is orthonormal. The bounds are ordered U and V intervals. The [CATIA record layouts](../layouts/catia.md) give their field offsets and lengths.

A packed consolidated class-`27` plane chart has packed marker `08`, a two-byte little-endian control word, origin `(x,y,z)`, and a scalar lane. The control word selects the chart axes and the scalar order after the origin:

| Control word | U axis | V axis | Scalars after the origin | Payload bytes |
|---|---|---|---|---:|
| `1900` | `(u_x,u_y,u_z)` | `(0,v_y,v_z)` | `u_x,u_y,u_z,v_y,v_z` | 67 |
| `1968` | `(1,0,0)` | `(0,v_y,v_z)` | `v_y,v_z` | 43 |
| `1960` | `(u_x,0,0)` | `(0,v_y,v_z)` | `u_x,v_y,v_z` | 51 |
| `1c38` | `(0,0,1)` | `(v_x,v_y,0)` | `v_x,v_y` | 43 |
| `1c30` | `(0,0,u_z)` | `(v_x,v_y,0)` | `u_z,v_x,v_y` | 51 |

An implicit U component gives a 43-byte payload. Its two V components follow the origin. An explicit U component gives a 51-byte payload. Its U component follows the origin, then its two V components exhaust the payload. Control `1900` stores all three U components and two V components in a 67-byte payload. Every coordinate and direction component is finite. Each axis has hypot length within `1e-12` of one. The chart is `P(U,V)=origin+U·u_axis+V·v_axis`, with normal `u_axis×v_axis`. The [CATIA record layouts](../layouts/catia.md) give the fixed payload layouts. The B-family frame bounds the complete packed payload.

A consolidated pcurve side binds to a known plane chart only when both endpoint lifts reach serialized object-stream vertices within `2e-3` mm and exactly one carrier wins all support candidates. Every definition site lifts through the same chart, and the neutral pcurve chart is identity. Multiple matching carriers leave the side unresolved.

A counted B-family class-`5f` face payload begins with `0x80+n`, followed by `n` allocation references and a terminal `03`, `05`, `01 00`, or `ff ff`. The first reference selects its surface carrier. Each remaining reference selects a distinct class-`62` owner whose final reference selects the same carrier. The preceding owner references form representation and class-`5e` edge pairs. Each representation selects the same carrier. For a class-`5e` edge with two face occurrences, each occurrence representation and carrier bind to the corresponding class-`25` map operand.

A `B:06` side-use payload ending in `0x84` or `0x88` stores `0x80+n`, exactly `n` compact allocation references, then that terminal sense byte. The counted vector must consume the complete preceding payload; a non-closing payload has no decoded reference vector. The two terminal values are the two edge-use senses. For a complete five-reference edge run whose node curve reference is `c`, the two use-reference vectors are `(c−2,c−1)` then `(c−1,c)`. Checked subtraction is required. The node's final two references are the allocation-local endpoint selectors `(2,1)` and do not occupy the use chain. The use vectors do not identify the owning faces.

In complete predecessor-layout edge runs, the middle reference pair forms a native vertex-identity namespace within one bounded record source. Equal decoded values in that source join incident physical edges independently of endpoint coordinates and independently of whether either value uses the `4n+2`, `06 <u8>`, or `0a <u16le>` wire form. Equal values in different sources remain distinct. These forms encode an identity value; they do not select a target record. In compact successor runs, the middle pair contains endpoint addresses, not vertex identities. Relative child and backward forms resolve to class-`5d` record identity under the local allocation walk. Paired width-coded forms resolve to class-`18` record identity under the forward framed-record walk. A successor endpoint's vertex identity is its resolved target record. A standalone five-reference class-`5e` record does not by itself assign endpoint semantics to either reference pair. Curve-support references are local to each run allocation and repeat across distinct physical edges; serialized run occurrence identifies the graph edge. Connected components of resolved endpoint identities partition disconnected edge populations before face ownership is applied.

Every complete run is retained as a typed native historical edge record referencing the two typed pcurve records by identity. A run without two typed side uses or two typed pcurve records is absent from that record set, and the decoder charges `topology.consolidated-edge-run-unread`. It retains the shared range and tolerance, both use vectors and senses, endpoint identities, local selectors, and terminal node layout byte.

### 6.4 Consolidated guide and topology metadata

- **`a5 03 39`** stores `K`, degree, repeated `K`, distinct finite knots, three `K × 6 × f64le` blocks, and a 48-byte tail. Every scalar in the three blocks is finite. Each position-site pair is two triples `(P,Q)`; `P` is a guide-curve point. In a reference-direction jet `|Q−P|=1` and `Q−P` is the unit reference direction. The next two blocks contain first and second derivatives of all six channels. For degree 5, the first three channels of the position and derivative blocks define the exact guide curve. Each knot span becomes one quintic Bézier segment using its two endpoint positions, first derivatives, and second derivatives; adjacent segments join in one non-rational clamped B-spline with multiplicity six at every stored knot. A `u32le`-headed form stores `K:u32le`, `degree:u32le` equal to 5, repeated `K:u32le`, marker `0x04` or `0x00`, and when the marker is `0x00` one following `u32le`. Knots follow as `K` finite strictly increasing `f64le` values, then mode `0x01`, the three `K × 6` blocks, and the 48-byte tail. The tail is `<u_limits:2f64le> <v_limits:2f64le> <guide_v:2f64le>`. `u_limits` lies in the knot interval. `v_limits` increases and gives the V domain of the ruled surface. `guide_v` increases and gives the V value `Vp` of the guide `P` and the V value `Vq` of the guide `Q`. The surface is `S(U,V)=P(U)+(V−Vp)/(Vq−Vp)·(Q(U)−P(U))`, linear in V. A guide pair at unit distance has `guide_v` `0, 1`. A ruled guide can hold pairs whose distance is not one and changes along U; `Vq−Vp` is then one constant length.
  A counted class-`38` or class-`3b` record and a class-`31` offset can name the record directly as this surface. The U and V limits of the offset are limits in this chart. A frame whose payload crosses extent boundaries is read from the payload concatenated in logical-offset order.
- **`b2/b3/b4 03 0f` spatial circle:** the complete payload is fourteen finite `f64le` values: `<center:3> <reference_direction:3> <transverse_direction:3> <radius> <parameter_lower> <parameter_upper> <scale=1> <chart_shift>`. Both directions are unit and mutually perpendicular. Their cross product is the circle axis. Radius is positive and `parameter_lower < parameter_upper`. Parameters are arc lengths in millimetres.

When these clamped NURBS or bounded spatial-circle carriers are the complete geometric population and no surface graph is present, each carrier can be one wire edge. When the visible-body list of §3.1 resolves, a carrier is a wire edge only when a shown wire uses it. The chain from a named group is class `5b` to class `5c` to a class-`5e` edge without flag `83`, to its class-`24` curve map, to the carrier. A six-field edge names the map in its first field. A five-field edge names its two class-`06` endpoint parameters in fields three and four, and the first reference of each parameter names the map. Both parameters name the same map. The other carriers stay curves without an edge. Without a resolved list, each carrier is one wire edge. The NURBS edge range is the active range of the class-`16` record. A curve whose limits do not resolve has no edge, and the decoder reports `geometry.parameter-range-invalid`. The circle edge range is the stored arc-length interval divided by its radius. Evaluating those exact ranges supplies the edge vertices.

- **`a5/a6/a7 13 16` and `b2/b3/b4 03 16` NURBS curve:** the payload is `<axis> <rational> <control_points:[f64le;3]^pole_count> [weights:f64le[pole_count]] <first> <last> <lower:f64le> <upper:f64le> <scale:f64le=1> <offset:f64le=0> <terminal>`, with the spline axis of §6.3. In a compact record, `rational`, `first`, and `last` are compact integers and the terminal is `00 07`. In a `u32le`-headed record, they are `u16le` values and the terminal is `00 fe ff`. `rational` is `1` when positive weights follow the control points, and `0` when none do. The axis is clamped: each end knot has the multiplicity `degree + 1`. `first` and `last` are knot ordinals, and each limit is an offset from the knot that its ordinal selects, by the rule for swept surfaces in §6.5. The curve is active between the two limits, which increase and lie in the knot range. The curve is non-periodic and keeps all knots; those before and after the active range extend it. Control points and weights retain source order.
- **`b2/b3/b4 03 18` parameter-space record:** header token `5`, then a compact unsigned operand, a control byte, and an ordered finite `f64le` lane. The operand names a source-local curve or parameter representation within its enclosing production. Equal values in separate productions do not join. Several records may use one operand. The compact forms are inline `4n+1` for values 0 through 63, `04 <u8>`, `08 <u16le>`, `0c <u24le>`, and `10 <u32le>`. Retain the value and exact encoding. For a one-byte inline operand, the parameter-space payload prefix is:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | inline compact representation operand |
| `+1` | `u8` | scalar control |
| `+2` | `f64le` | first stored scalar |

For an operand occupying `w` bytes, the control is at `+w` and the scalar lane starts at `+(w+1)`. The complete payload length is `w+1+8·count`. A control below `0x20` with low two bits `01` stores the conceptual tuple `(U,V0,V1)` of a constant-U line; low bits `02` store `(V,U0,U1)` of a constant-V line. Bits `10`, `04`, and `08` omit the first, second, and third tuple field respectively. Each omitted field is exact zero. The lane is the ordered subsequence of fields whose omission bit is clear, with count `3−popcount(control & 0x1c)`. This production requires at least one stored scalar.

Control `08` stores `(t0,originU,originV,dirU,dirV)`, with `t0<0` and a unit direction under `1e-12` absolute norm tolerance. Its parameter interval is `[t0,−t0]` and its line is `P(t)=origin+t·direction`. Controls `48` and `88` store `(t0,originU,originV)` with `t0<0` and the same symmetric interval. They select a V-axis or U-axis locus respectively; the omitted direction sign requires an enclosing directed relation. All scalars are finite and the lane consumes the frame exactly. Other controls and non-closing lanes do not enter this production. The first two operands of an adjacent scalar class-`24` map refer to the source and target local representations defined in §6.3. Operand values alone supply no side, endpoint, or carrier identity.

A two-byte control is the wide form of this record: the operand, `<control:u16le>`, and every scalar with no omission. Controls `1` and `2` store `(U,V0,V1)` and `(V,U0,U1)`. Control `0` stores `(originU,originV,dirU,dirV,t0,t1)` with a unit direction. The payload length after the operand is 26 bytes for controls `1` and `2`, and 50 bytes for control `0`. The parameter of a class-`18` line is its arc length. A profile or a station that resolves to a line in the chart of a surface reads both control widths, and admits a direction whose norm is within `1e-9` of one. A class-`24` wrapper or a swept surface states its limits in that parameter.

In a sheet group, control `00` stores `(t0,t1,originU,originV,dirU,dirV)`.
The interval increases and the unit direction uses the same norm tolerance
as control `08`. Controls `40` and `80` store both limits and the origin and
select the V and U axes respectively. Their direction sign is resolved by
the owned loop and its endpoint incidences. Control `0e` on a cylinder
stores a constant V value and uses the cylinder's U limits. A line record
defines the locus through its stored origin. An exact incidence can select
a station beyond its stored interval.
A consolidated class-`5d` vertex selects its class-`05` incidence roster with
one allocation reference followed by terminal `00`. Its wide forward-reference
production is five bytes:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | wide roster-reference marker `0e` |
| `+1` | `u24le` | forward allocation ordinal |
| `+4` | `u8` | roster-reference terminal `00` |

The ordinal starts at the allocation end of the vertex record. The selected
class-`05` record belongs to the same bounded source.

The owned vertex's class-`05` incidence roster supplies the active endpoint
when a class-`06` member names the occurrence curve. A two-reference
incidence with tail `80 <t:f64le>` assigns `t` to the second reference.
The tail can add one compact code after `t`. A terminal `84` or `88` alone
selects the second reference's ending or starting station respectively.
A three-reference incidence with a `80` lead and two untagged scalars
assigns them to the second and third references in that order. Terminal
`85`, `86`, `89`, or `8a` uses the two low two-bit selectors in reference
order, with value 1 for the ending station and 2 for the starting station.
For a tagged spline station, a compact arc number selects a distinct
knot span and the scalar is measured from that span's first knot. The
station can select a point inside the knot domain beyond the curve's active
interval. A four-reference incidence with lead `80` stores three scalar
lanes. The second and third scalars address its third and fourth
references when the first tag is compact and the second tag is zero. The 28-byte four-reference form is `80 a:f64le tag0:u8 b:f64le tag1:u8 00 c:f64le`; both tags have the inline compact form `4n+1`, lane 2 uses compact-tagged `b`, and lane 3 uses absolute `c`.
An edge's class-`25` sampled relation also carries separate active ranges
for its two curve representations. A line incidence can supply a spline
station through an exact sample pair or a sampled identity relation.
Each paired coordinate of an identity relation agrees within the greater of `1e-9` and `4·epsilon·max(|target|,|source|)`, where `epsilon` is binary64 machine epsilon.

An extended spline-span tag is `04 <span:u8>`. The span byte is
`44 + i`, where `i` is the zero-based index in the complete distinct-knot
array. The station is `knots[i] + t` and `t` lies in
`[0, knots[i+1] - knots[i]]`. This tag uses the complete knot array's
index independently of the compact arc-number base.

For compact arc tags, the first active span follows the leading
extrapolation sites when their stored count equals the number of negative
knots preceding a zero knot. The compact span index includes that leading
count. The scalar remains local to the selected span. A zero arc number
selects a leading extrapolation span when the adjusted index is nonnegative.
For encoded arc number `a`, first active arc `b`, and leading span count `e`,
the distinct-knot index is `a + e - b`.

The following incidence tails preserve separate parameter gauges for each
referenced curve. Lane indices are zero-based.

| References | Tail | Assigned lanes |
| --- | --- | --- |
| 2 | `00 a:f64le 04 span:u8 b:f64le` | Lane 0 uses extended-tagged `a` and lane 1 uses absolute `b`. |
| 2 | `80 t:f64le 04 span:u8` | Lane 1 uses the extended spline-span tag. |
| 3 | `81 t:f64le 04 span:u8` | Lane 1 uses the extended spline-span tag. |
| 3 | `80 a:f64le b:f64le compact:u8` | When only the final tag position holds a compact code, lane 1 uses absolute `a`; lane 2 uses compact-tagged `b`. |
| 3 | `10 a:f64le compact:u8 b:f64le` | Lane 1 uses compact-tagged `a`; lane 2 uses absolute `b`. |
| 3 | `80 a:f64le compact:u8 b:f64le` | When only the first scalar's tag position holds a compact code, lane 1 uses compact-tagged `a`; lane 2 uses absolute `b`. |
| 3 | `80 a:f64le 04 span:u8 b:f64le` | Lane 1 uses extended-tagged `a`; lane 2 uses absolute `b`. |
| 3 | `00 a:f64le 04 first:u8 b:f64le c:f64le 04 last:u8` | Lanes 0 and 2 use the extended tags; lane 1 uses absolute `b`. |

Each addressed spline station lies in its selected knot span. An incidence
that names one curve twice supplies no unique lane for that curve.
A parameter-map companion spline uses its own knot array and extrapolation
count before its station is mapped through the affine or sampled relation.

The class-`21` pcurve of a sheet is the compact record of §6.3.
The sheet circle form adds `05 05` between the two center coordinates
and the radius, followed by the two arc-length limits and the chart
shift trailer.

A spatial class-`27` plane starts with `84 <mask>` and three origin
coordinates. Two unit direction vectors follow in U, V order. Mask `00`
stores both complete; `10` elides U's zero X component, and `40` elides
its zero Z component. Layout `c4 30` stores U's Z component and V's X and
Y components. Four binary64 limits follow the directions. Selector `08 00 18` stores origin XYZ and both complete direction vectors,
in U then V order, and defines an unrestricted plane. Selector `08 e8 1d`
stores origin XYZ and uses the implicit positive X and Y directions for
U and V. Both selectors store no bounds. The latter ends after the origin
and stores no direction fields. Selector `08 68 1d` stores origin XYZ
followed by V's signed Y component; U is positive X. The stored component
has magnitude one. This selector stores no bounds and ends after the signed V component. Selector `d4 a0` stores origin XYZ, U's X and Z
components, and the four increasing bounds. U's Y component is zero.
In the 74-byte `d4 a0` form, mask bit `80` supplies V's positive unit Y
component. The 82-byte `d4 a0` form stores V's signed Y component between
U and the bounds. Selector `d4 20` adds V's signed Y component between U
and the bounds. Selector `a4 00` stores origin XYZ, U XYZ, and V XZ;
V's Y component is zero. Selector `b4 50` stores origin XYZ, U's signed Y
component, and V's signed Z component. Selector `d4 68` stores origin
XYZ and V's signed Y component, with U along positive X. Selector
`b4 de` stores origin X with implicit zero Y and Z, with U along
positive Y and V along positive Z. Selector `d4 e8` stores origin XYZ,
with U along positive X and V along positive Y. Selector `e4 58`
stores origin XYZ and V's signed X component, with U along positive Y.
The remaining direction components are zero. Four binary64 bounds follow
the stored direction components in these bounded layouts.

Selector `08 00 1a` stores origin XYZ, U XYZ, and V XZ; V's Y component
is zero. Selector `08 40 1b` stores origin XYZ, U XY, and V's signed Z
component; U's Z component and V's X and Y components are zero.
Selector `08 50 1b` stores origin XYZ, U's signed Y component, and V's
signed Z component; the remaining direction components are zero.
Selector `08 58 1b` stores origin XYZ and V's signed Z component, with
U along positive Y. Selector `08 d0 1b` stores origin XYZ and U's signed
Y component, with V along positive Z. Selector `08 d8 1b` stores origin
XYZ, with U along positive Y and V along positive Z. The remaining
direction components are zero. These six unbounded layouts end after
their direction fields and store no bounds. Each completed U/V frame
is orthonormal. For each layout, `P(U,V)=origin+U·u_axis+V·v_axis`.
The [CATIA record layouts](../layouts/catia.md) give the fixed payload layouts.

A sheet class-`38` ruled surface has two allocation references, one to a
class-`39` guide jet and one to a profile pcurve. The profile pcurve can be an
A- or B-family class-`20` pcurve, a B-family class-`18` line pcurve, or a
B-family class-`1a` ellipse pcurve. The reference lane starts
with `82`. Its tail is `05 01 01`, a finite signed binary64 value, a unit
vector, and the four increasing U and V limits. The guide jet supplies
two XYZ positions and the first and second derivatives of both positions
at each knot. The surface is the ruled surface of the guide jet (§6.4): the
48-byte tail of the jet gives the V value of each guide, and the chart is
linear in V. The V limits can lie on either side of a guide. The U domain is
the guide's knot interval.

A class-`40` ruled carrier stores `82`, one allocation reference to a class-`39` guide, one allocation reference to a profile, a control, four finite `f64le` bounds, and two counted ruling lanes. The first lane holds the rulings at the lower guide limit and the second lane those at the upper guide limit. The control is `01 00` with `u16le` lane counts, or `05` with compact lane counts. A ruling is a point and a unit direction, six `f64le` values. The two lanes exhaust the payload. The stored bounds and rulings do not set the chart. The U domain is the guide knot interval. The surface and its V domain are those of the guide jet and its 48-byte tail, also when the V limits start below zero. The V domain also covers the chart rectangles of the class-`62` loops of the face, and the ruling is linear outside the limits.

A sheet class-`31` offset cache can name the class-`39` guide directly.
Its basis is the ruled surface of the guide jet. It adds the stored signed distance
along the unit normal of the ruled chart. The outer class-`30` record
gives the U and V intervals of the cached result. The guide knot interval remains the offset chart's U domain.

The outer-loop numeric tail supplies the trimmed face's parameter rectangle
and model-space bounds. Its parameter rectangle can exceed the cached
result's V interval. The face rectangle selects the ruled face window when
its U interval lies within the guide knot interval and the shared shell
boundary fits both the selected chart and the outer-loop model bounds.

An A-family class-`34` carrier followed by four contiguous B-family class-`18` records owns those four parameter-space sides. Each side header is a positive compact integer. Its operand is the sum of the header integers from the first side through that side. Their controls include the tuple and line forms above. The explicit direction is axis-aligned and unit within `1e-12`. Two sides have constant U and two have constant V. Their fixed coordinates define the carrier rectangle, and each side interval intersects the other axis's rectangle interval. A side interval can cover part of a rectangle side.

- **`b2 03 37`** stores a compact-int persistent-tag reference list followed by f64 `1.0`; its payload length is `0x22`, `0x24`, or `0x26`.
- **`b2/b3/b4 03 62` owner packet:** `0x89`, exactly nine identities, and a 62-byte numeric tail. Three reference encodings are admitted. The all-compact encoding uses compact integers for all nine identities. The tagged alternating encoding uses `0x0a <u16le>` for the five even-position identities and compact integers for the four odd-position identities. The width-coded alternating encoding uses compact integers for the five even-position identities and raw one-byte values for the four odd-position identities. Retain the allocation-reference addressing form of every compact identity; the four raw weak identities in the width-coded alternating encoding remain a distinct raw-u8 form. A `4n+1` identity resolves by backward distance in the packet's contiguous local class-`0x5d`/`0x5e` allocation sequence. A source boundary or an unframed gap resets that sequence. A frame is typed only when exactly one of these encodings consumes the complete reference lane and the numeric tail. The tail is `<header:5B> <lower:[f64le;2]> <upper:[f64le;2]> 01 <bound0:[f32le;2]> <bound1:[f32le;2]> <bound2:[f32le;2]>`. Every scalar is finite, both coordinates of `lower` are strictly less than the corresponding coordinates of `upper`, and each binary32 bound is strictly increasing. Header bytes zero and four are `0x84` and `0x0d`; header byte one is `0x41` or `0xc1`. In the all-compact encoding, `bound0`, `bound1`, and `bound2` are the model-space X, Y, and Z intervals of the owned face boundary. The binary32 lane is not a face-boundary witness for tagged alternating packets, and width-coded bounds may enclose more than one face boundary.
- A fixed-nine backward-distance identity is resolved only within the packet's contiguous class-`0x5d`/`0x5e` allocation sequence. The exact class-`0x65` separator payload `81 03 05 0d` starts a new sequence even when its frame is physically contiguous; raw weak identities do not enter this walk.
- **Owner carrier chart:** the contiguous source-closed production `<carrier:B:28|B:2b|A:32> <bridge:B:37> B:18[1] B:18[2] B:18[3] B:18[4] B:62` binds the fixed-nine owner to the carrier chart. The bridge begins with compact header byte `05` (value `1`), then `0x80+n` and exactly `n` allocation references. Retain each reference's decoded value and addressing form. The `n=5` form is the allocation-reference dialect of the class-`0x37` supported-surface construction: its references are `<carrier_surface> <support_surface[2]> <support_pcurve[2]>`, and its 22-byte tail is `<controls[0..2]> <construction_radius:f64le> <controls[2..4]> <zero:f64le> <controls[4..6]>`. A width-coded support-surface or support-pcurve value selects an outer alias row only when exactly one alias row has that persistent tag. Other addressing forms remain allocation-local and do not enter the outer alias namespace. The selected alias row supplies the canonical surface tag defined in §7.5. In this production the controls serialize as `<carrier_selector> 05 <middle:u8[2]> <terminal:u8> 05`; both middle controls are `03` or `05`, the terminal is `01` or `05`, the zero is exact, and the construction radius is positive. The `A:32` sheet-group form also admits control sequence `11 05 01 03 01 09`, with alternate terminal `01 09`. For `n=8`, the unassigned tail is `11 09 05 05 00^8 01 05`. The carrier selector is `05` for `B:28`, `09` for `B:2b`, and `11` for `A:32`; the eight-reference form therefore belongs to `A:32`. The first counted reference is the backward-distance token `05`, whose decoded distance is `1` and selects the immediately preceding carrier. The remaining eight-reference fields retain no higher-level role. The bracketed value after `B:18` is the decoded compact operand. For `B:28`, operands 1 and 2 are the two constant-first-parameter sides. For `B:2b` and `A:32`, they are the two constant-second-parameter sides. Let the constant-side coordinate be `a` and the orthogonal interval be `[b0,b1]`. The two records store the tuples `(a0,b0,b1)` and `(a1,b0,b1)` in either side order, where `[a0,a1]` and `[b0,b1]` are the owner `lower` and `upper` coordinates under that axis assignment. Each constant-side record has the axis control and zero-elision bits defined above, and its lane equals the ordered nonzero tuple subsequence. Operands 3 and 4 are the orthogonal sides at `b0` and `b1` respectively. An orthogonal tuple has the other axis control and stores `(b,a0,a1)` with the same zero elision. An implicit-axis line has `t0=−(a1−a0)/2` and its varying coordinate origin is `(a0+a1)/2`; its constant coordinate origin is `b`. For `B:28` it uses control `88` and `(t0,midpoint,b)`. For `B:2b` and `A:32` it uses control `48` and `(t0,b,midpoint)`. The tuple relation requires exact finite scalar equality. The implicit-line relation allows `1e-12` relative or absolute rounding error. The relation also requires the exact operand order, complete framed adjacency, and one bounded record source.

The first byte `80+n` of a B-family class-`37`, class-`38`, or class-`3b` record counts its references, and the first reference names the result surface. The other references name supports and contact curves. A face that names one of these records lies on the result surface.

A five-reference B-family class-`37` rolling-ball construction has payload `85 <allocation_ref[5]> 11 05 <radius:f64le> <middle0:u8> <middle1:u8> <zero:f64le> 01 05`. The radius is positive and the zero lane is exact zero. In the backward-distance form the middle controls are `03 05`. The five references select, in order, an `A:32` rolling-ball carrier, two support records of class `B:30` or `B:2e`, and two class-`20` A- or B-family support pcurves in the same contiguous logical record source. The two pcurves correspond by index to the two supports. The sheet-group allocation form admits `01`, `03`, or `05` in the first middle control and `03` or `05` in the second. This sheet form also admits terminal `01 09` when the middle controls are `01 03`; the other admitted middle-control pairs require terminal `01 05`.

In a sheet-owned compact `A:32` jet, the array marker can be `08 04 n` or `08 06 n` for a one-byte count `n >= 64`. The knot and jet arrays still use the repeated site count. When reconstructing rails at the construction radius, at least one rail must agree to 0.000002 mm at each station. Neither may move more than 0.001 mm. Report the largest displacement.

The seven-reference B-family class-`37` rolling-ball construction has payload
`87 <allocation_ref[7]> 11 0d <controls:u8[3]> <zero:bytes[8]> 01 05`.
Each control is `03` or `05`. The first reference selects an extended
`A:32` carrier. The remaining references select B-family classes
`(2e|37|38)`, `(27|30)`, `(18|20)`, `(18|20)`, `(2e|37|38)`, and `(18|20)`,
in that order. The complete terminal exhausts the payload.

An eight-reference B-family class-`37` construction payload is `88 <allocation_ref[8]> <tail:14B>`. Its complete tail is:

| Tail offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[4]` | construction controls `11 09 03 03` or `11 09 05 05` |
| `+4` | `bytes[8]` | construction zero lane |
| `+12` | `bytes[2]` | construction terminal `01 05` |

Reference zero is backward distance one to the preceding class-`32` rolling-ball carrier in the same contiguous logical record source. That carrier can be an extended sheet carrier whose explicit V end equals its chart V end, or a mapped rolling-ball carrier that carries an explicit scalar jet without the two-byte extended sheet trailer. Retain each of the other seven references with its addressing form. The construction grammar alone does not assign a standard face ordinal or a higher-level geometric role to those references. The complete payload length is `1 + Σ reference_width + 14`. A complete construction payload does not by itself admit an owner chart or convert a count-framed owner into a fixed-nine owner.

A reference-closed eight-reference form uses the same framing and tail offsets.
Reference zero names an A-family class-`32` extended rolling carrier whose
explicit V end equals its chart V end. The next seven targets, in order, are
`B:30|B:37`, `A:34`, `A:20|B:20`, `A:20|B:20`, `A:15`, `B:48`, and `A:48`.
Each reference resolves in the construction's allocation scope. The controls
at tail offsets `+2` and `+3` each store `03` or `05`. The carrier reference
can cross other records. The control meanings and the geometric roles of
the remaining references stay unassigned; see RC-01.

The eight-reference spherical construction selects a `B:2a` carrier as its
first reference. Its tail is
`0d 09 <controls:u8[2]> <zero:bytes[8]> 05 09`. Each control is `03` or `05`.

- An admitted owner-chart relation supplies the carrier context for the inline parameter rectangle and validates its four sides against the framed parameter-point records, independently of the fixed-nine identity dialect.

A fixed-nine numeric tail stores its parameter rectangle inline. `lower` and `upper` are the two U/V corners; a chart relation supplies their carrier context rather than the numbers. An unbound rectangle remains retained parameter data. A backward allocation reference names a local topology allocation, not an identity-free surface carrier.

In tagged alternating and width-coded packets, the three binary32 pairs are a conservative Cartesian X/Y/Z envelope of the limited surface section. The envelope can be loose and contains the rectangle image on its carrier. It is separate from the parameter rectangle and from an owned face-boundary identity. Domain, corner, or interior containment can reject incompatible geometry; a geometrically unique candidate does not establish a serialized carrier identity. No fixed expansion amount is required.

The complete fixed-nine numeric tail is 62 bytes:

| Tail offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[5]` | owner numeric header |
| `+5` | `f64le[2]` | owner lower U/V corner |
| `+21` | `f64le[2]` | owner upper U/V corner |
| `+37` | `u8` | owner numeric marker `01` |
| `+38` | `f32le[2]` | owner Cartesian X bounds |
| `+46` | `f32le[2]` | owner Cartesian Y bounds |
| `+54` | `f32le[2]` | owner Cartesian Z bounds |

- **Fixed-nine owner to standalone A5 carrier and standard face:** an owner admits an `a5 03 34` carrier candidate when its `lower`/`upper` rectangle lies inside the carrier domain and all four evaluated rectangle corners lie inside the three stored binary32 model-space intervals within `2e-3` mm. An all-compact owner admits a standard face when the face's complete trimmed AABB lies inside the same intervals, the boundary supplies at least three distinct serialized loci, and every supplied locus lies on one common owner-candidate carrier within `2e-3` mm. Tagged alternating and width-coded owners do not use their binary32 lanes as this face-boundary predicate. Standard faces with unresolved surfaces form the left domains of a distinct matching and fixed-nine owners form the right identities. The relation requires a matching that covers every such standard face; an extra duplicate owner may remain unmatched. Retain every face-owner edge that occurs in any complete matching. The face binds to a carrier only when every retained edge for that face selects the same carrier. Swapping owner identities between faces on the same carrier is a topology gauge. A swap that changes a face carrier withholds the binding.
- **Count-framed `b2/b3/b4 03 62` owner packet:** `0x80+n`, exactly `n` allocation references, then a nonempty class-specific tail. Each identity uses `allocation_ref`. The count fixes the reference-lane boundary.

An odd-count owner with `n=2m+1` references can carry a numeric tail. Its header is five or six bytes: byte zero is `0x80+m`, byte one is `41` or `c1`, and the final byte is `0d`. The 57-byte body follows the header:

| Body offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `f64le[2]` | counted owner lower U/V corner |
| `+16` | `f64le[2]` | counted owner upper U/V corner |
| `+32` | `u8` | counted owner numeric marker `01` |
| `+33` | `f32le[2]` | counted owner Cartesian X bounds |
| `+41` | `f32le[2]` | counted owner Cartesian Y bounds |
| `+49` | `f32le[2]` | counted owner Cartesian Z bounds |

All values are finite and each interval increases strictly. An adjacent counted face owner admits an A5 chart in the same bounded source when its U/V rectangle agrees with the chart rectangle to `1e-9` relative or absolute tolerance. It admits a standard face when the face's complete AABB lies within the Cartesian bounds to `2e-3` mm and every boundary witness of the face lies on the carrier to `2e-3` mm. The boundary witnesses are the face vertices and the middle of each edge that has a curve and an interval. A distinct matching covers all standard faces with unresolved carriers. A face takes a carrier when every matching-supported owner and chart candidate selects that carrier.

- **Counted `b2/b3/b4 03 61` roster:** `80+n`, exactly `n` allocation references under §6, an optional zero byte, exactly `ceil((n+4)/8)` packed bytes in little-endian order, and terminal `03`. The count is in `1..127`. The count and each reference's addressing form fix the reference-lane boundary. The packed word's low four bits form the roster control; bit `4+i` belongs to reference occurrence `i`. Every bit above `n+3` is zero. The optional zero precedes the packed word and has no member slot.

The class-`0x61` count prefix has this fixed layout:

| Payload offset | Type | Field |
|---|---|---|
| `+0` | `u8` | nonzero reference count prefix `80+n` |

Member bits retain serialized occurrence order independently of numeric reference order. A closed owning domain and independently resolved member identities are required before interpreting those bits as final face orientation. The control and a matching face count do not resolve member identities. A roster member has no fixed positional geometry role.

A roster with count `b5` (53), seven one-byte owned-child references, 41 tagged-`u8` references, and five tagged-`u16` references has 104 reference bytes after the count. With no zero prefix, eight packed bytes and terminal `03` exhaust its 114-byte payload. A tagged reference's value byte remains part of that reference, including value `fe`. Packed bytes remain a bitfield independently of their binary64 interpretation.
A wide `a5 03 61` face roster follows the contiguous `b2 03 65` payload `81 03 05 0d` and `b2 03 60` payload `81 03`. All three headers carry token `05`. Each of the first two records owns the following record. The wide roster count prefix is:

| Payload offset | Type | Field |
|---|---|---|
| `+0` | `u8` | wide count marker `18` |
| `+1` | `u16le` | nonzero face count |

The reference lane starts with `03` for allocation zero. Its remaining entries are strictly increasing allocation indices encoded as `06 <u8>`, `0a <u16le>`, or `0e <u24le>`. A zero byte follows the reference lane. The packed lane contains `ceil((n+4)/8)` bytes and ends at terminal `03`. Its low four bits are `1`, bit `4+i` belongs to member `i`, and unused high bits are zero.

Allocation zero starts at the frame after the roster. The compact header integer of each following consolidated frame gives the number of allocation slots it occupies. Advance by this number through the contiguous logical source. Each roster reference selects the start of a one-slot class-`5f` frame. A gap, another body root, a non-face target, or an index inside a multi-slot frame invalidates the roster binding.

- **`b2/b3/b4 <flag> 5b` and `b2/b3/b4 <flag> 5c` records:** `<flag>` is one of `03`, `13`, or `83`. The B-family length byte closes the frame. Retain the complete payload with the frame width, flag, class, header token, bounded source index, and source offset. These source-local control lanes do not establish a cross-source identity relation.

The class-`5b` interval prefix is `81 03 05 01` at payload `+0`, followed by three finite closed binary32 intervals at `+4`, `+12`, and `+20`. Each interval stores its lower and upper values as two `f32le`; equality is admitted. The remaining payload is a separate retained suffix.

A sheet group uses a B-family class-`5b` frame with flag `13`, a positive
allocation width, and payload
`<80+n> <shell-ref>{n} <4*n+1> 01 <bounds:f32le[6]> <tail>`.
The bounds are three finite ordered intervals. The tail is `03` or
`08 <word:u16le>`. The forward-only partition form uses header token `05`
and tail `08 d6 28`. An uncompressed group has
`<n:u32le> <00|01 bounds:f32le[6]> <word:u16le>` after its shell references.
The word is a build level of the writer in both forms and does not select a
grammar.
In the forward-only partition form, the first shell reference is `03`;
the remaining allocation indices increase strictly. Each index names a
class-`61` roster in the contiguous allocation
run starting after the group frame. The rosters partition the run in index
order. The face references of each roster start at allocation zero after that
roster and select the one-slot class-`5f` frames in its partition.

A sheet roster has count `80+n`, or `08 <n:u8>` for an A-family frame.
An A-family sheet roster with count `18 <n:u16le>` uses the wide allocation
reference lane.
Increasing allocation references are followed by an optional `00`, exactly
`ceil((n+4)/8)` packed bytes, and terminal `03` or `01`. Releases V5R28 and
later write the `00`; V5R21 to V5R27 omit it. An uncompressed roster has the
packed bytes and the terminal `ff ff` or `00 00`. The packed control is `3`;
bit `4+i` is the member orientation. For a standalone roster, zero follows the
carrier chart normal and one opposes it. For a group named by a resolved
visible-body list, the decoder reads one as forward and zero as reversed.
The loops turn with the face. A selected sheet keeps this direction when
the display triangles show its other side. Opposite votes report
`topology.boundary-direction-assumed`. The independent check of this
reading is open (SN-23). In this group, owned-child and tagged references count
forward from the end of their frame's allocation. Width-coded and compact
backward references count backward from its start. In the forward-only
partition form, each roster member reference selects an allocation start.

A governing sheet root belongs to its complete logical record source. Its
allocation header and payload can span physical extents. Allocation counts
include the full header width, including four-byte allocation headers.
Source-local root and face ordinals remain distinct from physical byte
positions. A governing roster selects its listed members from that source;
additional face allocations can remain outside its member list. Member
supports can precede the group within the retained allocation run.

A backward sheet group has payload
`81 <shell-distance> 05 01 <bounds:f32le[6]> <tail>`.
The width-coded or compact backward shell distance selects a preceding
roster by its allocation end. Intervening allocations can separate that
roster from the group. The group allocation width and the shell distance
occupy separate fields.
The referenced class-`61` roster uses its family's count and allocation-reference grammar. The A-family wide count is `18 <n:u16le>`; the B-family compact count is `80+n`. The count is followed by `n` allocation references and the packed sheet orientation lane. The references name distinct class-`5f` faces in roster order.
The member lane can mix new owned faces with reused preceding faces.
In this group, a backward distance counts from the end of its frame's
allocation and selects the end of a preceding frame's allocation.
An owned-child or tagged forward reference counts from the end of its
frame's allocation and selects the last slot of the target frame.
An adjacent class-`61` sheet roster can mix these forward references with
backward references. Its count has the same compact and A-family forms.
Its packed control is `3`, and its references select distinct class-`5f`
frames in occurrence order through the allocation-end address rules above.
The same rules apply to an adjacent roster whose first reference is not the
allocation index zero.
A visible sheet group that is no axis system can name one roster by a nonzero
owned-child or tagged forward reference. The reference counts from the end of the group's allocation
and selects the last slot of the class-`61` frame. The allocation-end address
rules above apply to the references of that roster.
A governing sheet group with a forward roster owns the listed class-`5f`
frames. Member supports can occur before and within the group in the
complete logical run.
The contiguous allocation run admits `a8` A-family and `b5` B-family frames
with a four-byte header token `0c <width:u24le>` and positive increment (`width > 0`).
In an object-stream `a8` or `b5` frame, the four header-token bytes store
`object_id:u32le`, so an id whose low byte is `0x0c` shares the `0c` prefix;
requiring a positive increment keeps zero-valued tokens out of the allocation run.
A frame of the run with the flag `0b` stores one `u16le` word after its header
token. Its marker byte is the marker of the header width plus two, so `b4 0b`
opens a B-family frame with a one-byte token. The length does not count the
word, the word does not change the allocation increment, and the payload is that
of the frame with the flag `03`.
Its address scope includes the contiguous allocations before a class-`65`
body owner. A body owner retains that allocation scope. An unframed gap
ends the contiguous frame sequence of a run.

On a rolling-ball face the decoder tries the recovered transverse limits
before a join inferred from neighboring trims. If a shared edge cannot
transfer to its second surface, the decoder can fit a curve through the
midpoints of the two readings at equal fractions in the same direction.
The readings must first agree within the 0.005 mm search limit. Each
parameter curve must lift to the shared curve within 0.001 mm at the
check points. Both faces must retain their holes. The decoder reports
`topology.shared-boundary-reconciled` when it replaces a shared edge.

When a rolling-ball trim ends outside the fitted window, retry on the
complete native chart. Process faces with the most established edges
first. Require at least two such edges, opposite traversal on each
shared edge and agreement with the existing body vertices within
0.001 mm. A class-`25` parameter map can state a separate fit accuracy.
For that occurrence only, check the lifted parameter curve against the
space curve within the map accuracy plus 0.001 mm and report the
measured discrepancy as `geometry.parameter-map-accuracy-inferred`.
A neighboring chart can shorten the space curve only at a station
located on it within 0.001 mm. Keep the shared vertex and record its
actual distances to the space curve and surface endpoints.

Two non-linear trims split from the same pcurve can share a station
when exactly one reading lies inside its native map and that parameter
lies on both trims. A primary station can also be confirmed by the
same edge on another face in the body.

A meridian within the chart rounding allowance can bound a spherical
great circle. For a triangular cap with a reflected circle, the two
adjacent meridian edges can supply the three vertices for a second fit.
They must agree at their common vertex within 0.001 mm.

A cylinder trim can supply a shared great-circle endpoint when its
station agrees with the fitted endpoint and the point lies within
0.001 mm of the sphere. Two primary stations on distinct edges of one
face can also locate a corner when a second face confirms the position
on a shared edge. Each incident curve end and vertex must lie within
the CADIR coincidence tolerance (0.01 mm) of the chosen point.

A cylinder and an adjacent plane or spline surface can split their
common generator at different stations. Retry the cylinder at the
adjacent face's split point only when both faces in the same body share
the vertex and the two edges. For a spline neighbor, both cylinder
trims must be straight lines at constant angular coordinate. The
split must lie outside the CADIR coincidence tolerance of the two
other endpoints. A planar trim can also project its
stored station onto the adjacent trim within 0.001 mm. For two lines
without such a projection, only a unique pair of ends within 0.002 mm
can share their midpoint.

For a cylinder trim outside the chart rounding allowance, measure
angular overrun by the arc length at the cylinder radius. Retain the
native trim coordinate if the overrun is at most 0.001 mm.
When two spline trims have primary stations more than 0.001 mm apart,
prefer their common midpoint to an intersection of the extended trims.
For an unresolved join, use the stored stations or project a single
station onto the other trim. Require at least one stored station and
keep each parameter inside the active trim range. Each end must stay within 0.001 mm of the
midpoint. Check the lift at the quarter points of the chart segment
between the stations as well as at its ends.

At a plane, cylinder and rolling surface junction, nearby indirect
stations may locate a common point within 0.001 mm of each station.
Otherwise the cylinder and rolling surface can corroborate the station
on their shared edge when it lies on the plane within 0.001 mm.
The same incident-edge coincidence check applies.

At a recovered corner the decoder can extend the rolling surface fit
within the native rail limits. It moves the end poles of a clamped edge
to the selected vertices only if the resulting curve lifts from every
incident face within 0.001 mm. Otherwise it keeps the original curve.
It reports the change under `topology.shared-boundary-reconciled`.

The counted class-`62` sheet loop tail begins with
`<80+n> <sense> <packed:ceil(3*n/8) bytes>` for `n` edges.
The B-family reference lane begins with `<80+2*n+1>`. The A-family
reference lane begins with `08 <2*n+1:u8>`.
Outer loops use sense `41` or `c1` and inner loops use `50` or `d0`.
The short form ends in `01`. An outer loop can end in
`0d <lower:f64le[2]> <upper:f64le[2]> <spans> 01 <xyz_bounds:f32le[6]>`.
`<spans>` is empty or four compact integers: the first carrier span in U, the
first in V, the last in U, and the last in V. The spans are non-negative (zero
can appear), and the first is not greater than the last. An uncompressed outer loop ends in
`<01|03> 00 <lower> <upper> <spans:u32le[4]> 01 <xyz_bounds>` with the same
four numbers.
The chart coordinates are finite and strictly ordered by axis, and the
three finite model-space intervals are ordered lower before upper.
A wide form replaces `0d` with `03 00` or `01 00` and stores four `u32le` knot
ordinals between the chart coordinates and `01`. A chart coordinate counts from
the knot that its ordinal selects, by the rule for swept-profile limits (§6.5).
The chart rectangle is the extent of the loop in the native chart of the
surface. On a class-`2c` or class-`2d` surface, the first axis is the profile
parameter and the second axis is the distance or the angle. On a class-`40`
surface, the second axis is V.

The four-byte class-`5c` item production is `<80+n> <allocation_ref>{n} <80+n> <item:u16le[2]>{n} <terminal:u8[2]>`. Both counts agree, and the two terminal bytes exhaust the frame. Each item is `(1,1)` or `(1,65535)`. Item order follows reference occurrence order. Each item and both terminal controls remain byte-exact. Other item widths retain their complete payload independently.

The short nine-reference owner tail is `<header:u8[4]> 01`, exactly five bytes. The six-byte tail is `<header:u8[4]> 00 <residue:u8>`. Retain all four header bytes independently. Tail byte `+4` selects these two lengths; neither form supplies the fixed-nine numeric chart. A 62-byte tail with byte `+4 = 05` remains distinct from the typed numeric tail with byte `+4 = 0d`. Preserve its complete bytes through the counted-owner grammar.

- **`b2/b3/b4 <flag> 5f` face node:** payload `82 <target> <terminal[2]>`, where `<target>` is one compact integer, one owned-child allocation reference, or the strong persistent form `0a <u16le>`. The two terminal bytes exhaust the payload. The frame flag is `03`, `13`, or `83` and is retained independently of the incidence test. Retain the complete frame, logical source offset, target encoding, and terminal pair.
- **Adjacent `5f,62` relation:** the face node and owner packet form a source-local face-to-boundary-domain incidence when their frames are logically adjacent within one bounded source and the packet's final reference equals the checked successor `5f.target + 1`. A counted incidence has an odd reference count of at least five: reference pairs followed by one support-side reference. An independently resolved owned-child class-`5e` reference occupies the second slot of a pair; an addressing form alone does not type its target. A fixed-nine incidence has four reference pairs and a final support reference. Its member, carrier-chart, and boundary-cycle relations require their separate closure invariants. Terminal `03 05` admits both packet dialects. Terminal `03 03` admits an all-compact fixed-nine packet or a counted packet with a compact face target and width-coded final reference. A byte gap, intervening record, or source boundary breaks adjacency. Retain each physical occurrence and its bounded source independently, including repeated value tuples. Final face and loop identities and boundary location require separately resolved evidence.

A unique fixed-nine dialect takes precedence over the generic counted grammar. A fixed-nine raw-`u8` weak reference remains a literal value; it is not an owned-child token. Counted packets retain every allocation-reference addressing form. Complete owner and face-node frames, logical source coordinates, and parsed fields remain consistent on native wire loading.

- **Owned-child `5f,62` relation:** for a counted owner packet, an owned-child face target selects a source-contiguous class-`37` construction record by `face_index + 1 + target`. An owned-child first terminal byte selects a class-`62` loop by the same rule. The second terminal byte is `03`. The loop's final backward-distance reference resolves to that construction record. Retain the face node with the counted owner when both targets remain in the same bounded source. The construction record's carrier reference resolves separately.

- **Fixed-nine boundary-prelude `5f` relation:** a structurally complete `5f` face node is retained on a closed owner-boundary cycle when it immediately precedes the first resolved `5e` target, the node-to-owner source span is contiguous, the span contains only `5d` and `5e` records with exactly four `5e` records, the node terminal pair is `27 03` or `27 05`, and `5f.target` equals the owner packet's ninth identity plus `10`. Retain the node target encoding, target, terminal, and source span with the owner-boundary cycle. The relation is allocation-scoped and does not assign a standard face ordinal or a global edge identity.
- **`b2/b3/b4 03 3b`** has width-coded header token `5` and a two-support chamfer payload `85 05 support0_ref support1_ref pcurve0_ref pcurve1_ref <controls:6u8> <scalar0:f64le> <scalar1:f64le>`. Literal `05` selects the preceding result carrier by backward frame distance one. Support references are width-coded compact unsigned integers; the two pcurve references are both inline or both width-coded. The references and the 22-byte tail exhaust the payload. The six controls and scalar modes follow the shared chamfer definition below. Result kind `01` requires a class-`39` guide jet, `05` a class-`29` cone, and `09` a class-`27` plane. Sheet-owned support references also admit B-family class-`30` offset surfaces. The result kind selects the result carrier independently of the support types. Complete nested frames retain their own construction identity. Two immediately following source-contiguous class-`18` points with operands `1,2` supply the ordered support contacts when they have the same constant axis, increasing shared interval, and the control-selected lower/upper order. A further pair with operands `3,4` belongs to the construction only when its endpoint sets close the two remaining sides of that rectangle. Additional records do not extend the construction's contact list.
- **`b2 03 23`** stores `[lo,hi,eps, lo,hi,1.0, lo,hi,eps]` as nine finite f64 values with `lo<hi`. The repeated range is the native parameter interval shared by the two preceding pcurves.

- A fixed-nine packet has a closed owner-boundary cycle only when its complete resolved target set contains exactly four class-`0x5e` records, every target endpoint resolves to a distinct class-`0x5d` record pair, and those four pairs form one simple four-vertex cycle. The derived relation retains the fixed-nine slots, edge-record offsets, and endpoint-record offsets in slot order. It is owner-local evidence and does not assign a standard face ordinal; packets with another target class, an incomplete endpoint walk, a repeated edge, or a non-cycle graph remain unclassified.

### 6.5 `b2 03 19/28/29/31/30/60` support and construction records

- **`b2 03 19`** stores the circle supports defined in §5.9.
- **`b2 03 28`** stores the cylinder charts defined in §5.11.
- **`b2 03 29`** stores the cone charts defined in §5.12.
- **`b2 03 31`** constant-offset support: token `05`, a width-coded carrier reference, signed `d:f64le`, then a strictly increasing parameter box `[u0,v0,u1,v1]:4×f64le` with `u0<u1` and `v0<v1`. It defines `O(u,v) = S(u,v) + d·n(u,v)` reconstructed from the carrier's analytic NURBS partials. The referenced consolidated carrier is the unique NURBS whose parameter domain contains the box and whose V-knot lane contains both `v0` and `v1` within `1e-3`. The construction preserves the carrier's U/V senses and has no extension flags. When the allocation journal binds a `b2 03 30` wrapper or its `b2 03 31` cache record to a face (including over a rolling-ball or analytic support), that binding supersedes the pool knot-domain lookup and clears the unbound-support report for that record. When fitting a B-spline offset patch, a parameter bound within `1e-9` of an interior knot on a span wider than `1e-8` snaps onto that knot so a rounding sliver does not span a `C0` discontinuity.
- **`b2 03 30`** construction-use wrapper `<result_ref> <support_ref> <distance:f64le> <kind:u8> <u0:f64le> <u1:f64le> <v0:f64le> <v1:f64le>`: `result_ref` selects the result carrier and `support_ref` selects the un-offsetted support. `kind` is a compact integer, or a `u16le` value in a 42-byte tail. It names the class of the result: `0` class-`31` offset cache, `1` cylinder, `2` sphere, `3` torus, `4` cone, `5` plane, `6` class-`32` rolling ball, `7` class-`2d` revolution, and `8` class-`2c` extrusion. The four limits are the strictly increasing parameter box `[u0,u1]×[v0,v1]` in the native chart of the support. The offset of the support by `distance` along its chart normal is the same surface as the result. A curve on the offset uses the chart of the result record. When that record does not resolve, or its class is not the one that `kind` names, the curve uses the chart of the support. The decoder reports the second case as `geometry.offset-result-class-disagrees`.
- **`b2 03 2c`** consolidated extrusion surface: optional `0x81` lead, `directrix_ref`, `<direction:3f64le> <u0:f64le> <u1:f64le> <scale=1:f64le> <offset=0:f64le> <v0:f64le> <v1:f64le>` and two knot ordinals. The ordinals are two compact integers or two `u32le` values, with `1 <= first <= last`. `direction` is unit and `u0 < u1`. The surface is `P(U, V) = directrix(V) + U·direction` over `[u0, u1]` and the resolved limits of V. The directrix can name a class-`15` uncompressed quintic C2 Hermite jet, a class-`16` compact or `u32le`-headed 3D NURBS curve, or a class-`23`, `24`, or `25` wrapper over one of those curves or over a class-`18`, `19`, `20`, or `21` pcurve on another carrier. A wrapper range uses the `b2 03 24/25` `0f` range forms below or a class-`25` map. Uncompressed class-`20`/`21` pcurves store `<count:u16le> <extrapolation_count:u16le>` as their channel header after the knots. Uncompressed class-`15` 3D jets use `<degree=5:u32le> <count:u32le> <extrap_flag>`, `count` strictly increasing knots, `01 <count:u16le> <extrap:u16le>`, nine `count`-element `f64le` lanes (positions, first derivatives, second derivatives), `<lo:f64le> <hi:f64le>`, and terminal `fe ff`. When an extrusion directrix, revolution profile, or parameterized `b5 03` pcurve lift has no exact neutral form, the decoder fits a degree-5 NURBS curve, records the largest 65-sample deviation, and charges `geometry.directrix-curve-fitted` (DF-4565).
- **Distant sheet-group roots:** a `b2 13 5b` group whose sole slot is nonzero can target a `b2 03 61` sheet roster or the chain `b2 03 65` (`81 03 05 0d`) -> `b2 03 60` (`81 03`) -> `b2 03 61` (reference flags `1`) whose members resolve to `b2 03 5f` faces outside an axis system. A group whose target resolves to non-face records or an axis system is not a distant sheet root. Two class-`65` lumps of one group can name one `b2 03 5f` face. The face then belongs to both shells, in each with the sense that the roster of that shell states. A roster that names one face twice is not valid.
- **Swept-profile limits:** a class-`2c` or class-`2d` record states each profile limit as an offset and a knot ordinal. Let `k` be the distinct knots of the profile curve and `m` the number of knots before its active range, which the word or compact integer after its knot marker states. The limit is `k[m + ordinal − 1] + offset`. A curve without a knot lane (class `0f`, `18`, or `19`) has one span with origin zero and ordinals `1, 1`. The limits increase and lie in the knot range. A class-`24` or class-`25` wrapper names the curve. A swept surface can extend past the wrapper range, and two faces can share one surface on both sides of its limits. The surface over a curve without a knot lane therefore covers the limits and the wrapper range. A profile reference can also name a class-`25` sampled map with marker `82` (§6.3). The two curves of the map have the same points, and its target curve, the first operand, is the profile and gives the profile parameter. The decoder reports `geometry.sampled-map-profile-assumed` (SN-4565H). When the ordinals do not resolve, the wrapper range applies. The loop of a face can leave the limits of its surface. The surface then continues along the same profile, sweep, or ruling, and its domain covers the chart rectangles of the class-`62` loops of the face (§6.4). The limits of a rectangle on the profile axis are offsets from the knots of the profile, and the domain ends at the last knots of the profile. An angular range and the loops that together pass one turn use different turns; the range of the loops then applies. The support of a class-`30` or class-`31` offset covers the parameter box of the offset and the chart rectangles of the loops of the face on the offset.
- **`b2 03 24/25`** `0x81 <curve_ref> 0f` directrix range accepts `<lo:f64le> <hi:f64le>` (16 bytes), `0x84 <lo:f64le> <hi:f64le>` (17 bytes), `0x85 <hi:f64le>` (9 bytes; interval `[0, hi]` when `hi > 0` in journal directrices, otherwise absent), `0x86 <bound:f64le>` (9 bytes; interval absent per SN-4565D), or `0x87` (1 byte, absent).
- **`b2 03 27`** bitmask plane payloads use bounded `(layout & 0x8f) == 0x84` with `mask` and four ordered bounds `(u0, u1, v0, v1)`, or unbounded three-byte header `08 <mask:u8> <frame:u8>` with `frame` in `0x18..=0x1f`. Bits `mask & 0x07` omit zero origin coordinates, `mask & 0x78` encodes omitted/unit U-axis components, and `(layout & 0x70) | ((mask & 0x80) >> 4)` (or `((frame - 0x18) << 4) | ((mask & 0x80) >> 4)` for unbounded frames) encodes omitted/unit V-axis components. Uncompressed `b2 03 27` axis-mask planes store `origin:f64le[3]` at `+0`, `mask:u8` at `+24` (`0xc0 | zero_mask` unbounded, `0x40 | zero_mask` bounded), and stored non-zero `f64le` axis components `(ux,uy,uz,vx,vy,vz)` for cleared bits `0..6` of `zero_mask` followed by four `f64le` bounds when bounded; when `zero_mask == 0`, the unbounded form is 73 bytes and the bounded form is 105 bytes.
- **`b2 03 5f`** face-to-carrier binding: a counted class-`0x5f` record stores `0x80+n` (`n >= 2`), `n` `allocation_ref` operands, and one terminal exhausting the payload (`<carrier_ref>` at `+1`). The terminal is `03`, `05`, `01 00`, or `ff ff`. The counted carrier binds a standard face only when `<carrier_ref>` selects a consolidated surface carrier and every remaining operand selects a distinct `B:0x62` counted owner whose final reference selects that same carrier and whose `(representation, edge)` pairs resolve to that carrier and `B:0x5e`. The node binds a standard face when the allocation address of the record equals the face-local freeform tag and every counted owner names the same surface as the node. The terminal does not replace the freeform-core orientation. A class-`2e`, class-`37`, class-`38`, or class-`3b` wrapper resolves through its first allocation reference. Otherwise the face stays unknown and charges `geometry.unresolved-carriers`.
- **`b2 03 65`** has the one-child allocation form `81 03 05 0d`: one owned-child reference of ordinal zero, count control `05`, and terminal `0d`.
- **`b2/b3/b4 <flag> 60`** stores a counted allocation-reference vector. Its payload is `80+n` followed by exactly `n` allocation references under the allocation-reference grammar in §6. The count is in `0..127`. The last reference ends at the frame boundary; the vector has no tail. Each reference retains its numeric value and addressing form. The raw frame retains the declared header width, independent flag, packed header token, and exact reference-token bytes. Reference values have bounded source-local scope.

The class-`0x60` count prefix has this fixed layout:

| Payload offset | Type | Field |
|---|---|---|
| `+0` | `u8` | reference count prefix `80+n` |

For `81 09`, the list contains one backward-distance reference of value 2. For `84 03 07 0b 0f`, it contains four owned-child references of ordinals 0 through 3. Logical source coordinates order the records independently of physical extent placement. Class-`0x28` cylinders are independently length-closed geometry frames; a reference value in an adjacent list does not define cylinder ownership.

### 6.6 `a8` common object-stream freeform class

Frame: `a8 <frame_flag> <cls> <payload_len:u32le @+3> <object_id:u32le @+7> <payload @+11>`, where `frame_flag` is `03`, `13`, or `83`. The family stores an inline `object_id` at `+7`, explicit multiplicity vectors, mixed degrees, and an inline rational weight grid after the poles. `a8 <frame_flag> 32` stores the same complete degree-5 rolling-ball value/derivative jet and exact procedural surface as the consolidated `a5 03 32` form. Its compact form ends with a fixed 59-byte tail. Its `u32le` form is `80 <count:u32le> <degree=5:u32le> <zero:u32le> <zero:u32le> <count:u32le> <leading_knots:u32le> <knots:f64le>{count} <multiplicities:u32le>{count}`, then the three jet blocks and a fixed 63-byte tail. The decoder charges `geometry.rolling-ball-wide-form-assumed` when it reads this form. The knots are strictly increasing. The endpoint multiplicities are six and every interior multiplicity is one or three. A station at which the two limit curves meet can store θ = 0 while a chord of at most 0.01 mm separates its limits. The chord gives the angle of that station by the formula of §6.2, and the decoder charges `geometry.rolling-ball-angle-assumed`. A class-`20` frame stores a pcurve under every valid frame flag.

Reconstruct the logical stream from its descriptor extents before reading an A8 frame. Physical extent order does not define record order. A frame can cross an extent boundary, and the next logical extent can start at a lower physical address.

For `a8 <frame_flag> 34`, the lead byte, U degree/flags, finite strictly increasing distinct U knots and multiplicities, V degree/flags, finite strictly increasing distinct V knots and multiplicities, and mode form a complete parameter-lattice header. The pole counts are `sum(multiplicities) - degree - 1` independently in U and V. The `nu*nv*24` inline XYZ bytes follow mode. Mode `05` adds `nu*nv*8` inline weight bytes after the XYZ grid.

The fixed 141-byte terminal-span tail follows the complete inline grid. Its controls contain the U lower/upper patch identifiers, then the V lower/upper patch identifiers. The lower identifiers are one; the upper identifiers select the last distinct-knot span on each axis. The lower local coordinates are zero on the first patch; the upper local coordinates are the final knot-span lengths on the last patch. Its affine pairs are identity pairs.

| Tail offset | Width | Value |
| ----------- | ----: | ----- |
| `+0` | 4 | `05, 4*(K_U-1)+1, 05, 4*(K_V-1)+1` |
| `+4` | 64 | `8*f64le`: `0, U[-1]-U[-2], 0, V[-1]-V[-2], 1, 0, 1, 0` |
| `+68` | 3 | `01 01 01` |
| `+71` | 64 | eight zero `f64le` values |
| `+135` | 6 | `01 00 01 00 07 07` |

Apply the patch identifiers when interpreting the local coordinates. The local coordinate pairs alone are not global surface limits. The full knot domain comes from the knot vectors. Preserve the fixed flag, continuation and suffix bytes.

The inline-pole form ends after its XYZ pole grid and optional rational weight grid, or places a complete structured surface tail after that grid. The inline tail uses the common A5 tail grammar in §6.1: four compact patch identifiers, eight finite f64 values, three flags, a continuation, and a suffix. Both affine coefficients are nonzero, and the flag lane is `01 01 01` or `05 05 01`. The U lower and upper patch identifiers come before the V pair, and count from one. A local limit counts from the start of its patch, so the limits of one axis increase first by patch and then by value. The neutral surface keeps its full knot domains. A tail whose lower identifier is not one, or whose local limits do not increase, charges `geometry.surface-parameters-not-transferred`. The 133-byte form has seven zero continuation values and suffix `01 00 01 00 07 07`. The 141-byte form has eight finite continuation values and a six-byte suffix from §6.1. Suffix `01 00 01 00 07 01` charges `geometry.surface-weight-grid-inferred`. In the forms with eight finite continuation values, the suffix is one extrapolation descriptor for each axis and `07 07`. A descriptor is `<n> 00` or `<n> 01 <m>` with compact unsigned integers `n` and `m`. The widths of the identifiers and descriptors give the length of the tail: 141 bytes with one-byte identifiers and no second count, 142 bytes with one second count, and 143 bytes with two. Flag and suffix choices are independent.

The byte after the tail, or after an inline grid when no tail is present, is the end of the `a8` frame or the first owned B5 child record. The complete pole and weight grids lie inside the declared logical frame. A pcurve reference does not bind an unframed byte gap to a surface grid.

**In-stream object-id resolver:** `a8 <frame_flag>` and `b5 <frame_flag>` records hold an inline `object_id`; references are compact tokens selecting an id width (`18`→u16, `38`→u24). Binding is an **in-stream walk** (index `object_id → record` while walking; resolve each ref), not a byte-offset directory. Each contiguous object-record run in one reconstructed logical stream has an independent object-id namespace. A run does not resolve references through another logical-stream descriptor or another run, except for the explicitly referenced isolated geometry frame admitted below. The `object_id` is a dense creation-order ordinal (monotonic with offset, with clean segment resets), so ids can equivalently be assigned by counting objects.

### 6.7 Object-stream topology (`b5 03`)

Object records occur in length-closed runs containing both common-form A8 and
B5 frames. The flag byte is `03`, `13`, `83`, or `93`; alternate-flag records can
bridge adjacent topology frames in the same run. Flag bit `80` marks a datum
and is independent of flag bit `10`. A B5 frame can also have the lead byte
`b7` and the flag `0b`. Its header is
`b7 0b <class:u8> <length:u8> <object_id:u32le> <word:u16le>`, `length` does not
count the word, and its payload is that of the B5 frame with the same class.
Starting at a frame boundary, advance by the declared frame length;
the next byte begins another A8/B5 frame, a complete `05 08 01` coordinate
allocation, or the run terminator.
A complete coordinate allocation does not end the surrounding object-id
namespace. Any other non-frame byte ends the run. Marker bytes inside an
accepted frame payload do not start peer records. An A8 wrapper may
own a nested length-closed B5 run; that run is walked recursively within the A8
payload boundary. Repeated byte-identical typed records with the same object id
in one run are one object. A unique isolated geometry frame in the same
reconstructed logical stream is admitted
when a retained `5f` or `62` topology record references its object id and no
record in the owning run has that id. An unreferenced, conflicting, or
cross-descriptor isolated frame is not part of the topology graph. Surface classes `2c`, `2e`, `30`,
and `38` retain their identity and payload as opaque carriers, so
their faces and loops remain connected without assigning unsupported geometry.

- `b5 03 5f` (per-face node): the counted form is `<0x80+n> <reference>{n} <terminal_control>`, where `terminal_control` is `03` or `05` and exhausts the payload. A face with flag `83` bounds a datum plane, and the three faces of an axis-system group (§3.1) bound its coordinate planes. These faces and their loops are not part of the topology graph, and no body has them. The first reference names the surface (`b5 03 27` plane / `28` cylinder / `2d` revolution / `a8 03 34` bspline), resolved through the object-id map; the remaining references name its loops. The bspline subset binds injectively to `a8 03 34`. The `5f` stream rank is the native face ordinal. Retain the terminal independently of loop location, loop orientation, and face-to-carrier sense; it does not select any of them.
- `b5 03 62` and wide-header `a8 03 62` (loop node): payload `<n_refs> (pcurve_ref edge_ref)* surface_ref <edge_count> <loop_control> <location_control> 03 <edge_controls> <metadata_terminal>`, `n_refs = 2*edge_count+1`. A cardinality below 128 is one byte `80+n`; larger cardinalities use the same positional-byte token as an object id. Member ref tokens use a positional-byte mask: `08 <lo>`, `10 <mid>`, `18 <lo><mid>`, `20 <page>`, `28 <lo><page>`, `30 <mid><page>`, and `38 <lo><mid><page>`. Omitted id bytes are zero; present bytes occupy bits 0–7, 8–15, and 16–23 respectively. A single byte in `80..ff` names object id `byte - 80`. `loop_control` and `location_control` are independently `03` or `05`. The location control is `05` for an exterior boundary and `03` for a hole boundary. A face has exactly one exterior loop; its other loops are holes. The first control is retained independently on each loop. Neither its value nor selection of the exterior loop alone establishes absolute face-to-carrier orientation relative to the native chart normal `S_u × S_v`. The fixed following byte `03` and the class-`5f` terminal do not assign either relation. `edge_controls` contains three source-ordered signed little-endian i16 values per edge, each equal to `-1` or `1`. The first control in each triple is the edge-occurrence sense. All members of one loop state it in one of two forms. In the direct form, `1` follows the edge's stored endpoint order and `-1` reverses it. In the opposed form, `1` reverses the stored endpoint order and `-1` follows it. The form is the one that closes the complete sense-oriented edge sequence cyclically. A loop of one or two members can close in both forms. Its form is opposed when, for each member with a nonzero pcurve span, the pcurve station of the edge start is less than the station of the edge end exactly when the first and third controls differ; otherwise its form is direct. The second control is the selected pcurve's composite parameter direction relative to the edge curve's composite parameter direction: `1` means the same direction and `-1` means the opposite direction. At the edge's ordered start and end class-`06` incidences, select the stations for the occurrence pcurve and for the class-`5e` first curve reference. Compare arc numbers first; compare local parameters only within one arc. The second control equals the product of those two nonzero direction signs. Missing or conflicting stations and zero spans leave this relation unassigned; neither other signed control supplies it. The third control is the paired pcurve-occurrence sense: `1` follows the pcurve's stored parameter order and `-1` reverses it, in both forms of the first control. `metadata_terminal` is either the single byte `01` or the complete numeric terminal below. Each compact control uses its canonical one-byte form `raw = 4*value+1`; all six controls remain distinct. Every numeric value is finite, and the selected terminal exhausts the payload. The metadata tail does not alter member identity or order.

The numeric object-loop terminal is exactly 62 bytes, relative to the end of the signed occurrence lane:

| Offset | Type | Field |
| ---: | --- | --- |
| `+0` | `u8` | compact lead control |
| `+1` | `4×f64le` | local coordinates U0, V0, U1, V1 |
| `+33` | `5×u8` | patch IDs U0, V0, U1, V1, then compact zero |
| `+38` | `6×f32le` | Cartesian X low/high, Y low/high, Z low/high |

The four local coordinates and four compact patch identifiers form two surface-parameter corners: `((PatchU0,U0),(PatchV0,V0))` and `((PatchU1,U1),(PatchV1,V1))`. Each direction orders by patch identifier first, then local scalar within one patch. A local scalar can decrease across an increasing patch identifier. The compact field at `+37` is zero. The six finite binary32 values form three ordered axis pairs for a conservative Cartesian box of the whole limited surface rectangle. Preserve their stored bits; a fresh box requires the actual carrier, patch-aware limits and a conservative full-rectangle bound with outward binary32 rounding. The compact lead remains a separate retained control.

Its first control can differ from `0d`, and its remaining controls can differ from `05 05 <odd> 05 01`. The complete terminal remains part of the selected object-loop frame. Compact construction-domain owners, zero-family A9 loops, E5 loops and trim-derived FBB cycles retain their own substrate grammar.

- `b5 03 21` and `a8 03 21` (B-spline pcurve): payload `81 support_ref 01 <degree> 01 01 <knot_count> <leading_knots> <knot:f64le>{knot_count} <multiplicity>{knot_count} <uv_pole:f64le,f64le>{pole_count} <arc0> <arc1> <local0:f64le> <local1:f64le> <one:f64le> <zero:f64le> <terminal>`. Compact unsigned tokens encode the degree, knot count, leading-knot count, multiplicities, and arc numbers. The curve is one clamped polynomial B-spline. `degree` is `1` through `5`. The knots are finite and strictly increasing. Each end multiplicity is `degree+1`, and each interior multiplicity is from `1` through `degree`. `pole_count` is the sum of the multiplicities minus `degree+1`. The UV poles are stored point by point. `(arc0, local0)` and `(arc1, local1)` are the limits of the active interval, by the arc rule below. `terminal` is at most two end-extension descriptors `01 <code>`, then `00` when there are fewer than two, then `07`. It exhausts the payload. `support_ref` is the owning surface's `object_id` directly. The 3D edge is the pcurve lifted through the surface (plane / cylinder arc-length `θ=u/r` / surface-of-revolution / bspline), and the clamped end poles land on `05 08 01` vertices to f32 round-trip.
- Arc rule of classes `20` and `21`: arc number `a` names the knot interval that starts at `K[m + a − 1]`, where `K` is the zero-based lane of distinct knots and `m` is the leading-knot count. A stored parameter with an arc number is local to the arc: the curve parameter is `K[m + a − 1] + local`. This is the rule for swept-profile limits of §6.5. A class-`06` arc number that names no knot of the lane counts from arc number `1`. The rule applies to the limits of a class-`21` pcurve, to the profile limits of a class-`2c` extrusion and a class-`2d` revolution, to the bounds of a class-`3d` copy, and to the stations of a class-`06` incidence. The arcs before arc number `1` extend the curve past its first limit.
- `a8/b5 03 20` (degree-5 pcurve jet): the common object-stream payload stores a width-coded support reference, degree, the distinct-knot count, the leading-knot count, strictly increasing distinct knots and multiplicities, then UV position, first-derivative, and second-derivative channels and an increasing native range. The native range lies in the range of the knots. Terminal `0x07` exhausts the frame. Endpoint multiplicities are six and every interior multiplicity is three. The support reference uses the object-stream reference token grammar, including the split 24-bit `28 lo hi` form. The leading-knot count is a compact unsigned token, or `08` and one byte. It selects the knot that starts arc number `1`. Each adjacent knot pair defines the exact quintic Bézier poles from its two endpoint jets; knot multiplicity is six at every piece boundary in the equivalent piecewise representation.
- An `a8 03 20` jet transfers to the pcurve arena when its object-stream topology is not reference-closed. Its object id, support reference, leading-knot count, explicit multiplicities, and native evaluation range remain attached to the exact piecewise carrier.
- `b5 03 18` (analytic line pcurve): mode `01` payload `81 surface_ref 01 <u0:f64le> <v0:f64le> <du:f64le> <dv:f64le> <t0:f64le> <t1:f64le>` defines `P(t) = (u0,v0) + t(du,dv)`. Mode `05` payload `81 surface_ref 05 <u:f64le> <v0:f64le> <v1:f64le>` defines the isoparametric line from `(u,v0)` to `(u,v1)`. Mode `09` payload `81 surface_ref 09 <v:f64le> <u0:f64le> <u1:f64le>` defines the transverse isoparametric line from `(u0,v)` to `(u1,v)`. Intervals are increasing. The equivalent clamped B-spline has degree 1, endpoint knots with multiplicities `[2,2]`, and endpoint poles equal to the interval endpoints. The interval bounds the line at the time of its construction. A class-`06` station outside the interval lies on the same line at that parameter, and widens the interval.
- `b5 03 19` (analytic circle pcurve): payload `81 surface_ref <center_u:f64le> <center_v:f64le> 05 05 <radius:f64le> <t0:f64le> <t1:f64le> <orientation:f64le> <phase:f64le>`, with positive radius, increasing arc-length interval, and `orientation` equal to `-1` or `+1`. Every scalar is finite. Its angle is `orientation*t/radius`. The stored `phase` does not rotate the UV circle. Split the interval into angular spans of at most π/2; each span is an exact rational quadratic with middle weight `cos(Δangle/2)`, while its knots remain in the stored arc-length parameter.
- `b5 03 1a/1d` (conic pcurves): both begin `81 surface_ref`. Class `1a` is an ellipse and then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le`. Every scalar is finite. The support reference binds the record to its loop surface. The half axes `A` and `B` are positive, `orientation ∈ {-1,1}`, and the two stations increase. With `k = sqrt(A²+B²)` and `t = orientation·s/k`, station `s` is the point `center + A cos(t)·(cos φ, sin φ) + B sin(t)·(−sin φ, cos φ)`, where `φ` is the rotation. The interval spans at most one full turn, and `period_origin` is the mean of the two stations minus `πk`. This curve is an exact rational quadratic arc over the stored station interval.
- A rational quadratic span of a class-`19` or class-`1a` pcurve has the native station only at its two ends. Break the spans at each class-`06` station of the curve, so that every vertex has its native parameter on the exact arc.
- When an omitted cylinder-line coordinate admits both the carrier-bound and zero-origin interpretations, ring closure alone does not select the bound-derived interpretation. Candidate joins must stay within the retained finite line intervals, allowing only the existing 0.001 mm fitting tolerance. Measure interval excess using unwrapped circumferential arc length and axial displacement, so an extra revolution cannot appear coincident. Explicit native station readings can extend those intervals before fitting. An already resolved lower-coordinate value remains valid when restoring the four-sided cylinder trim; contradictory upper or axial sides still refuse restoration.
- A sphere class-`1d` pcurve stores `u_min:f64le u_max:f64le v_min:f64le v_max:f64le 05 81 chart_shift:f64le direction:f64le zero:f64le 1d chart_scale:f64le slope:f64le reciprocal_scale:f64le phase:f64le zero:f64le`. `direction ∈ {-1,1}`, `reciprocal_scale = -direction/chart_scale`, and both zero fields are zero. `chart_scale` equals the sphere carrier's construction radius and may differ from its geometric radius. Its length-valued chart bounds satisfy `chart_scale·azimuth_min ≤ u_min < u_max ≤ chart_scale·azimuth_max` within `1e-12·max(1,|chart_scale·azimuth_min|,|chart_scale·azimuth_max|,|u_min|,|u_max|)`, while `[v_min,v_max] = [chart_origin,chart_origin + 2π chart_scale]`. The repeated values (`chart_scale`, `reciprocal_scale`, the V length, and `v_min` with `chart_origin`) agree within `1e-9`. Native station `s ∈ [u_min,u_max]` maps to `azimuth = s/chart_scale` when `direction = 1`, and to `azimuth = (chart_shift − s)/chart_scale` when `direction = -1`. In both cases, principal-branch `latitude = atan(slope·cos(azimuth − geometric_phase))`, where `geometric_phase = chart_shift/chart_scale + phase`. This analytic pcurve lifts to a great circle at the sphere carrier's geometric radius. Its chart-bound stations provide the loop endpoint loci, and its native stations provide the corresponding class-`06` incidence loci.
- An equator-reflected sphere class-`1d` pcurve stores the same four chart bounds, followed by two coordinate expressions. Each expression begins with the 27-byte coordinate selector `41 11 82 a:f64le b:f64le c:f64le`. The U selector is `(a,b,c)=(1,0,0)`, and the V selector is `(0,-1,0)`. Each selector is followed by the complete `41 05 81` affine expression and `41 1d` circle expression of the principal-branch form. The two copies of these inner expressions are byte-identical. The affine expression maps intrinsic station `t` to chart coordinate `U = chart_shift + direction·t`. Incidence stations and parameter-map intervals use `t`; the first stored bound pair uses `U`. Inverting the affine expression gives the intrinsic interval, with endpoint order reversed when `direction = -1`. The latitude is `−atan(slope·cos(reciprocal_scale·t + phase))`, and the length-valued V coordinate is that latitude times `chart_scale`. The complete second expression exhausts the payload.
- In a `b5 03 1d` record, the principal form has 99 bytes after the support reference. The equator-reflected form has 218 bytes after it. Its selectors and its inner expressions have no leading `41`: the U selector is `11 82 (1,0,0)`, the V selector is `11 82 (0,-1,0)`, and each inner expression is the 67-byte string from `05 81` to the end of the principal form.
- `b5 03 2e` (freeform surface alias): the complete payload is either one reference token or cardinality `81` followed by one reference token, naming an `a8 03 34` freeform surface. The alias and target identify the same surface carrier and parameter chart.
- `b5 03 38` (surface-chart alias): the complete payload is `81 surface_ref 05 05 09`. The alias and target identify the same surface carrier and parameter chart.
- `b5 03 2c` (extrusion surface): payload `81 directrix_ref <direction:3f64le> <s0:f64le> <s1:f64le> <scale:f64le> <origin:f64le> <local0:f64le> <local1:f64le>` and two arc numbers. `direction` is unit length, `s0<s1`, `scale=1`, and `origin=0`. The arc numbers are two compact integers or two `u32le` values, the first is not greater than the second, and they exhaust the payload. The surface is `directrix(t) + s·direction`, and its pcurve chart is `(t, s)`. `[s0,s1]` bounds the signed distance `s`. `(arc0, local0)` and `(arc1, local1)` are the two limits of the directrix parameter `t`. When the directrix rests on a class-`20` or class-`21` pcurve, the arc rule of that pcurve gives each limit. The directrix can name the pcurve directly, through a class-`24` wrapper, or through a class-`14` offset of such a wrapper. Arc number zero names the arc before arc number `1`. A class-`18`, class-`19`, or class-`1a` pcurve has no knots, its arc numbers are `1, 1`, and its limits are parameters. A class-`25` sampled map also takes its limits as parameters, with arc numbers `1, 1`. With other arc numbers on those directrices, the surface covers the complete interval of the directrix. The parameter `t` is the native parameter of the pcurve, so pcurves on the surface use it without a translation. A class-`30` kind-`21` construction names an extrusion of a class-`14` directrix as its result carrier. Its source extrusion rests on the class-`14` source directrix, the signed distances and plane-normal directions agree, and the class-`30` bound pairs equal the class-`14` result interval and the class-`2c` interval `[s0,s1]`, in that order. Affine reparameterization changes knots or line origin and direction without changing the geometric locus.
- `b5 03 40` (ruled surface): payload `82 guide_ref profile_ref` and the control, bounds, and ruling lanes of the compact class-`40` carrier in §6.4. `guide_ref` names an `a8 03 39` guide jet. The surface, its U domain, and its V domain are those of §6.4.
- `a8 03 39` (guide jet): payload `80 <count:compact> <degree:compact> 01 01 <count:compact> <leading_knots:compact> <knots:f64le>{count} <multiplicities:compact>{count}`, then three blocks of `count` rows of six `f64le` values and the 48-byte tail of `a5 03 39`. The degree is 5. The end knots have multiplicity 6 and the interior knots have multiplicity 1 or 3. The blocks hold the positions, first derivatives, and second derivatives of the two guide curves.
- `b5 03 3d` (surface copy): payload `81 base_ref` and a 132-byte tail: `<u0:f64le> <v0:f64le> <u1:f64le> <v1:f64le>` at `+0`, one compact knot ordinal for each bound at `+32`, and `<image_x:3f64le> <image_y:3f64le> <image_z:3f64le> <translation:3f64le>` at `+36`. A base point `(x,y,z)` maps to `x·image_x + y·image_y + z·image_z + translation`. The three images are orthogonal and have one common length, which can differ from 1. The bounds are in the native chart of the base surface, and each bound counts from the knot that its ordinal selects, by the rule for swept-profile limits. A base surface without knots has ordinals `1`. A consolidated `b2 03 3d` copy stores four `u32le` ordinals `>= 1` at `+32` (144-byte tail) with ordered finite bounds `u0 < u1`, `v0 < v1` and orthogonal positive-scale image vectors whose lengths may differ. A class-`40` record can name a class-`3d` copy of an `a8 03 39` guide jet. Its surface is the copy of the ruled surface over that guide jet, with the lanes of the class-`40` record. The decoder binds a face to a copied surface and charges `geometry.surface-copy-assumed`. The copy of an extrusion is the extrusion of the copied directrix: the directrix keeps its parameter, and the U limits take the common length of the images as a factor. The copy of an offset is the offset of the copied support by the distance times that length.
- `a8/b5 03 25` (sampled parameter map): payload `82 reference_ref co_curve_ref 81 15 <reference_lower:f64le> <reference_upper:f64le> <fit_tolerance:f64le> <co_lower:f64le> <co_upper:f64le> <count:positional> <reference_parameters:f64le>{count} <co_parameters:f64le>{count} <active_reference_lower:f64le> <active_reference_upper:f64le> <repeated_fit:f64le> 01`. Each operand names a direct pcurve or a class-`24` surface-curve wrapper. A wrapper is dereferenced once. The first operand supplies the reference parameter gauge; the second supplies the paired co-curve gauge. Both `a8 03 25` and `b5 03 25` share this payload and serve as directrices for `b5 03 2c` extrusions and `b5 03 14` planar offset curves.
- `b5 03 24` (surface-curve directrix): payload `81 pcurve_ref 81 01 <t0:f64le> <t1:f64le> <zero:f64le> 01`. The interval is increasing, `zero=0`, and lies inside the referenced pcurve's knot domain. The directrix is the pcurve lifted through its support surface over that interval. A class-`23` payload of two class-`20` references, then `81 03` and binary64 values, is not this directrix (OS-4565). A class-`24` payload that continues after the terminal `01` is not this directrix (OS-4565).
- `b5 03 14` (planar offset directrix): payload `81 source_ref <source_t0:f64le> <source_t1:f64le> 05 <distance:f64le> <direction:3f64le> <result_t0:f64le> <result_t1:f64le>`. Both intervals are increasing, `distance` is finite and nonzero, and `direction` is a unit plane normal defining the positive offset side. `source_ref` names a class-`24` surface curve or class-`25` sampled-map directrix whose support interval equals the source interval. The result is the constant-distance planar offset of the source curve at the same parameter. The result interval can extend past the source interval into the flanking knot spans of the source pcurve.
- `b5 03 30` (offset surface): payload `82 result_carrier_ref source_surface_ref <distance:f64le> <carrier_kind:u8> <u0:f64le> <u1:f64le> <v0:f64le> <v1:f64le>`. The bounds are strictly increasing. `carrier_kind` is `15` for a plane result carrier, `05` for a cylinder, `09` for a sphere, `0d` for a torus, `11` for a cone, `19` for an `a8 03 32` rolling-ball result carrier, `21` for a class-`2c` extrusion result carrier, and `01` for a class-`31` result cache. Plane, cylinder, sphere, and torus result and source carriers require the same family and geometry agreeing with the stored signed distance, which is measured along `∂P/∂U × ∂P/∂V` of the source: parallel planes have that normal separation; cylinders are coaxial with that radius difference; spheres are concentric with that radius difference; and tori are concentric and coaxial with equal major radii and that minor-radius difference. A class-`21` result uses parallel source and result extrusions; its class-`14` result directrix names the source directrix, repeats the signed surface distance and extrusion direction, and maps its source and result intervals exactly to the corresponding extrusion charts. A cone result is transferred without its offset construction and charges `geometry.b5-cone-offset-not-transferred`. The first reference supplies the result geometry and parameter chart; the second reference and signed distance define the exact offset construction. The source can be another class-`30` offset. The result is then the offset of the first support by the sum of the signed distances, and a class-`31` result cache states that support and that sum.
- A class-`30` carrier kind `0x11` selects a canonical cone offset. Source and result have the same oriented radial frame, axis, and radial-plane angle `a`. Define `R(θ)=cos(θ)X+sin(θ)Y`, `T(θ)=−sin(θ)X+cos(θ)Y`, `G(θ)=sin(a)A+cos(a)R(θ)`, and `N(θ)=normalize(T(θ)×G(θ))`. For stored signed distance `d`, one azimuth-independent generator translation `λ` satisfies `(O_result+r_result R)−(O_source+r_source R)=λG+dN`. Thus `P_result(θ,L)=P_source(θ,L+λ)+dN` in local generator coordinates. The result parameter shift minus the source parameter shift equals `λ`. Class-`30` V bounds `[v0,v1]` use the external chart and correspond to result-carrier local bounds `[v0−result_shift,v1−result_shift]`. The result reference supplies the result's geometry and local chart.
- `b5 03 31` (offset result cache): payload `81 cached_source_ref <distance:f64le> <u0:f64le> <v0:f64le> <u1:f64le> <v1:f64le>`. Its source resolves to the same surface as the enclosing class-`30` source alias. Its distance and bounds equal the class-`30` values, with the bounds interleaved instead of grouped.
- `b5 03 37` (support-bound surface construction): a constant-radius two-support fillet. Its payload is `85 result_carrier_ref support0_ref support1_ref pcurve0_ref pcurve1_ref <control0:u8> <control1:u8> <construction_radius:f64le> <control2:u8> <control3:u8> <zero:f64le> <control4:u8> <control5:u8>`. All five references use object-id encoding and the payload has no residue. Each pcurve names its index-aligned support. The first reference supplies the exact result geometry and parameter chart independently of support-carrier resolution. The fillet tail starts immediately after the five references:

  | Offset | Type | Meaning |
  |---|---|---|
  | `+0` | `u8` | result selector: `05` class-`28` cylinder, `09` class-`2b` torus, `0d` class-`2a` sphere, `11` `a8 03 32` rolling-ball jet |
  | `+1` | `u8` | fixed literal `05` |
  | `+2` | `f64le` | positive construction radius R |
  | `+10` | `u8` | support-0 normal side: `03` positive, `05` negative |
  | `+11` | `u8` | support-1 normal side: `03` positive, `05` negative |
  | `+12` | `f64le` | bit-exact positive zero |
  | `+20` | `u8` | support contact order: `01` lower/upper, `05` upper/lower |
  | `+21` | `u8` | sphere pole closure, or `05` for a non-sphere result |

  A wide form of the tail has 28 bytes: `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>`. A side is `1` for the negative normal and `ffff` (`-1` as `i16le`) for the positive normal. `order` is `0` or `1`. `closure` is `1`, or `4` for a sphere result (`result = 3`). Each other integer `n` has the meaning of the byte `4n+1` at the same position of the compact tail. For a rolling-ball result (`result = 4`), `side0` and `side1` are in `{-1, 1}`, `zero` is eight zero bytes, `order` is `0` or `1`, and `closure` is `1`.

  A record with seven references ends in `<result:u8> 0d <sides:u8[3]> <zero:f64le> <order:u8> <closure:u8>`. A record with eight references ends in `<result:u8> 09 <sides:u8[2]> <zero:f64le> <order:u8> <closure:u8>`. The bytes have the values of the five-reference tail, and neither form states a radius. The first reference names the result surface. A face, an offset, or a copy that names the record uses that surface.

  With contact point P and native support normal `N=normalize(dSu × dSv)`, the rolling center is `C=P−R·N` for control `03` and `C=P+R·N` for `05`. Contact order assigns the two supports to opposite transverse result bounds: cylinder U, torus minor angle, or sphere latitude. Construction radius equals cylinder radius, torus minor radius, or the sphere carrier's stored construction radius within relative `1e-5`; the last may differ from the sphere radius. A sphere reaching both poles (`−π/2` and `+π/2`) has closure `81`; a sphere reaching only one pole (`−π/2` or `+π/2`) has closure `11` for contact order `01` and `09` for contact order `05`. An `a8 03 32` result supplies the complete rolling-ball jet and its persistent carrier identity. The pcurve chart of a construction with that result is `(t, w)`: `t` is the jet station, and `w` runs from `0` at the first rail to the construction radius at the second rail. The normalized section coordinate of the jet is `w/R`.

- `b5 03 3b` (two-support chamfer): payload `85 result_carrier_ref support0_ref support1_ref pcurve0_ref pcurve1_ref <controls:6u8> <scalar0:f64le> <scalar1:f64le>`. All five references use object-id encoding and the payload has no residue. Each pcurve names its index-aligned support; a B5 pcurve carries that reference first, while an A8 class-`20` pcurve carries it in the class-`20` support field. The first reference supplies the exact result carrier and parameter chart. Control 0 requires a class-`39` guide jet for `01`, a class-`29` cone for `05`, and a class-`27` plane for `09`. The ruled surface of the guide jet is that of §6.4.
- The shared chamfer tail starts immediately after the five references:

  | Offset | Type | Meaning |
  |---|---|---|
  | `+0` | `u8` | result kind: `01` ruled surface, `05` cone, `09` plane |
  | `+1` | `u8` | support contact order: `01` lower/upper, `05` upper/lower |
  | `+2` | `u8` | fixed literal `01` |
  | `+3` | `u8` | support-0 inward halfspace: `03` negative, `05` positive |
  | `+4` | `u8` | support-1 inward halfspace: `03` negative, `05` positive |
  | `+5` | `u8` | definition mode: `0d` two lengths, `11` length and angle |
  | `+6` | `f64le` | positive support-0 setback Length1 |
  | `+14` | `f64le` | positive support-1 setback Length2 for `0d`, acute result/support-0 angle for `11` |

  Contact order assigns support 0 and support 1 to opposite transverse result bounds. The inward halfspace sign uses the native support normal `normalize(dSu × dSv)` and a result-interior displacement from the contact at fixed orthogonal parameter. Setbacks are measured from the support intersection along the corresponding support. The angle lies strictly between zero and π/2 and equals `acos(abs(N_support0 · N_result))`; it is independent of the cone carrier's stored radial-plane angle.
- A face using a reference-closed class-`37` or class-`3b` result transfers the distinct result carrier, both support surfaces, and every transitive offset source and result carrier as identity-bearing neutral surfaces. Class-`3b` retains the typed chamfer definition and support controls in native records; its exact result carrier supplies neutral geometry. Class-`37` retains its construction controls in native records.
- `b5 03 5f` (face node): counted payload `<0x80 + n_refs> surface_ref loop_ref... terminal_control>`, where `terminal_control` is `03` or `05`. Exactly one reference names the carrier: reference zero. The other `n_refs-1` references name owned class-`62` loops, and every loop repeats that same carrier at the end of its counted reference lane. Additional references do not select or combine surfaces. Result, support, and source surfaces are construction dependencies of the selected carrier. The terminal is retained independently and no residual bytes follow it.
- `b5 03 5e` (edge node): its record object id is the edge identity in the file-global allocation journal. The payload is `85 curve_ref start_vertex_ref end_vertex_ref start_parameter_ref end_parameter_ref <terminal_control>`. `terminal_control` is `01`, `02`, `21`, `22`, `25`, `26`, `29`, or `2a` and exhausts the payload. The second and third references are ordered native `5d` vertex identities in the same journal. Their sharing closes the fixed loop sequence exactly; coincident coordinate loci do not merge distinct identities. The fourth and fifth references name the ordered class-`06` incidences for the edge start and end. They remain distinct when a closed edge has equal start and end vertex identities.
- `b5 03 5d` (vertex identity): payload `81 incidence_ref <terminal_control>` binds the vertex to one class `05` incidence roster. `terminal_control` is `00` or `04` and exhausts the payload. Both forms encode the same vertex-to-roster relation and retain distinct raw bytes. The record object id is the vertex identity. The reference selects the roster; edge boundaries determine endpoint side. Source-preserving serialization emits the retained terminal byte. Native serialization requires retained terminal provenance.
- `b5 03 05` (vertex incidence roster): payload `<0x80 + count> incidence_ref{count}` names vertex-incidence members in stored order. A class-`06` member supplies curve-parameter stations.
- `b5 03 06` (parameter incidence): payload `<0x80 + count> curve_ref{count} <0x80 + count> (<local_parameter:f64le> <arc_number:compact-u32>){count}`. Each finite local parameter and compact arc number form one `CATCrvParam` station, index-aligned with its curve reference. On a class-`20` or class-`21` pcurve, the arc rule of the pcurve gives the curve parameter of the station. On another pcurve, the local parameter is the curve parameter. A station orders by arc number first and local parameter within one arc. A local scalar can decrease when its arc number increases. Repeated references resolve only when both the local parameter and arc number agree; conflicting pairs leave the station unassigned. References to typed pcurves evaluate their selected stations and lift through the pcurve support to the vertex locus.
- `b2/b3/b4 03 5e` (width-coded edge node): after the B-family payload length is one canonical `compact_int` header token whose encoded width equals the width declared by the record lead. The payload is `curve_ref start_vertex_ref end_vertex_ref start_parameter_ref end_parameter_ref <terminal>`, with all five references encoded by `allocation_ref`. The terminal is one single-byte `allocation_ref` with value/form pairs `(0,backward_distance)`, `(0,selector2)`, `(8,backward_distance)`, `(8,selector2)`, `(9,backward_distance)`, `(10,backward_distance)`, or `(10,selector2)`, encoded respectively as `01`, `02`, `21`, `22`, `25`, `29`, or `2a`. It is retained as its raw byte and decoded value/form, and exhausts the payload. The second and third references are native vertex identities in the compact allocation namespace. The terminal reference is not one of the five payload references. Sheet-owned records also admit `19` (backward distance six) and selector2 values four and six.
- An `a8 03 34` surface with an unresolved pole data remains an identity-bearing surface node. Its object id participates in face, loop, and pcurve references and its payload is retained byte-exactly; unresolved carrier geometry does not erase those topology references.
- `b5 03 27/28/29/2a/2b/2d` analytic surfaces: plane origin+unit chart basis, cylinder origin+unit frame+radius+angular gauge, cone reference origin+orthonormal frame+radial-plane angle+slant chart, sphere center+radius-scaled frame, torus center+orthonormal frame+major/minor radii, and revolution profile reference+axis origin+direction+angular gauge. The profile reference uses the same positional-byte token forms as loop members; the axis fields immediately follow its variable-width token.

The B5 edge terminal has the following one-byte allocation-reference
decomposition. Preserve both its value and its addressing form; equal values
in different forms have distinct wire encodings. The terminal exhausts the
payload after the five object references.

| Terminal | Value | Form |
| --- | ---: | --- |
| `01` | 0 | backward distance |
| `02` | 0 | selector2 |
| `21` | 8 | backward distance |
| `22` | 8 | selector2 |
| `25` | 9 | backward distance |
| `26` | 9 | selector2 |
| `29` | 10 | backward distance |
| `2a` | 10 | selector2 |

Distinct edge objects can have identical ordered curve, vertex, and parameter
references with different terminals. In one part, edge
objects 4425557, 4469071, and 4527226 all reference
`(4425502,3978457,3978459,4425503,4425504)`; their terminals are `21`, `29`, and
`29`, respectively. Keep their object identities distinct.

For `b5 03 0e`, the 73-byte payload is `80 point:3f64le direction:3f64le one:f64le parameter_range:2f64le`. The direction is unit length, the fixed scalar is exactly `1`, and the parameter interval is strictly increasing. The chart is `P(U)=point+U·direction`.

The A8 sampled-map scalar header begins after `82 reference_ref co_curve_ref 81 15`:

| Offset | Type | Field |
|---|---|---|
| `+0` | `f64le` | sampled reference lower parameter |
| `+8` | `f64le` | sampled reference upper parameter |
| `+16` | `f64le` | sampled map fit tolerance |
| `+24` | `f64le` | sampled co-curve lower parameter |
| `+32` | `f64le` | sampled co-curve upper parameter |

References and the sample count use positional integers: `80..ff` encode
`lead-80`; `08 lo`, `10 mid`, `18 lo mid`, `20 page`, `28 lo page`,
`30 mid page`, and `38 lo mid page` place the following bytes in the low,
middle, and high positions of a 24-bit integer. The payload length is
`68 + width(reference_ref) + width(co_curve_ref) + width(count) + 16·count`.
All scalars are finite. Both domains increase strictly. Fit tolerance is
nonnegative; its repeated tail word has the same binary64 bits.

The arrays are two consecutive blocks, paired by index. Reference parameters
increase strictly. Co-curve parameters either increase strictly or decrease
strictly. Each parameter lies within its corresponding domain, allowing
`max(fit_tolerance, 64·ε·max(1, |stored scalars|))` for binary64 roundoff.
Sample extrema do not define the domains. The active reference interval
increases strictly and lies inside the stored reference domain. The tail
begins immediately after both arrays:

| Offset | Type | Field |
|---|---|---|
| `+0` | `f64le` | sampled map active reference lower |
| `+8` | `f64le` | sampled map active reference upper |
| `+16` | `f64le` | sampled map repeated fit tolerance |
| `+24` | `u8` | sampled map terminal `01` |

Each pair associates parameters on two representations of the same
model-space curve. The entries are parameter values, not Cartesian poles.
An extrusion uses the first representation lifted through its support over
the active reference interval. The map alone does not establish a unique
intersection of the two support surfaces. Where every stored pair matches
within `max(1e-9, 4·ε·max(|a|, |b|))`, the map acts as the identity across
its stored parameter interval. Where at least three stored pairs share one
constant offset `b − a` within `64·ε·max(1, |stored parameters|)` and the
stored fit tolerance satisfies the same bound, the map translates
parameters within its stored interval by that offset. Where exactly two
stored pairs connect two analytic `0x18` line or `0x19` circle pcurves whose
3D arc-length speeds are constant along their resolved support surfaces
(`plane` line/circle, `cylinder` line, or axis-aligned `cone`/`sphere`/`torus`
line), the stored fit tolerance is at most `1e-9`, and the two curves' 3D arc
lengths across the stored pair agree within
`max(1e-9, 64·ε)·max(|lengths|)`, the map is the unique affine map between
those two pairs.

For `b5 03 0f`, the 113-byte payload is `80 center:3f64le direction_x:3f64le direction_y:3f64le radius:f64le parameter_range:2f64le one:f64le chart_origin:f64le`. The directions are orthogonal unit vectors, the radius is positive, and `one=1`. Dividing the active parameter interval and `chart_origin` by the radius produces a strictly increasing angular interval inside a centered full-turn domain beginning at `chart_origin/radius`; the active interval spans at most `2π`. The arc-length chart is `P(U)=center+radius·(cos(U/radius)·direction_x+sin(U/radius)·direction_y)`.

For `b5 03 27`, the 121-byte payload is `80 origin:3f64le direction_u:3f64le direction_v:3f64le one:f64le one:f64le u_range:2f64le v_range:2f64le`. The directions are orthogonal unit vectors, both fixed scalars are exactly `1`, and both parameter intervals are strictly increasing. The native chart is `P(U,V)=origin+U·direction_u+V·direction_v`.

For `b5 03 28`, the 137-byte payload is `80 origin:3f64le reference_x:3f64le stored_v:3f64le radius:f64le u_range:2f64le v_range:2f64le angular_factor:f64le one:f64le chart_origin:f64le`. The two stored directions are orthogonal unit vectors, the cylinder axis is `reference_x×stored_v`, the radius and angular factor are positive, the fixed scalar is exactly `1`, and both parameter intervals are strictly increasing. Define `angular_scale=radius/angular_factor`. The active U interval lies within the full-turn domain `[chart_origin,chart_origin+2π·angular_scale]`. The native chart uses `azimuth=U/angular_scale` and `P(U,V)=origin+radius·(cos(azimuth)·reference_x+sin(azimuth)·(axis×reference_x))+V·axis`. `chart_origin` bounds the periodic domain and does not rotate the reference frame.

For `b5 03 29`, the 185-byte payload is `80 origin:3f64le direction_x:3f64le direction_y:3f64le axis:3f64le radial_angle:f64le reference_radius:f64le angular_range:2f64le slant_range:2f64le angular_scale:f64le parameter_scale:f64le parameter_shift:f64le angular_domain:2f64le`. The origin is the axis point at the reference-radius cross section. The generator angle is measured from the radial plane and satisfies `0<radial_angle<π/2`. The three directions form an orthonormal frame; the stored axis may have either sign relative to `direction_x × direction_y` and differs from it by at most `1e-7`. The slant interval is increasing and may include negative coordinates. `|slant_min|≤1e-12` canonicalizes to zero. The active angular range and full-turn domain obey the `b2 03 29` range/domain invariants.

The parameter-map coefficient is `1`. Define local generator length `L=V−parameter_shift`, `azimuth=U/angular_scale`, `R=cos(azimuth)·direction_x+sin(azimuth)·direction_y`, and `h=sign((direction_x×direction_y)·axis)`. The stored slant interval bounds `L`. The native chart is `P(U,V)=origin+reference_radius·R+L·(sin(radial_angle)·axis+cos(radial_angle)·R)`. Neutral cone parameters are `(h·azimuth,(L-slant_min)·sin(radial_angle))`. The neutral carrier origin is `origin+slant_min·sin(radial_angle)·axis`, its radius is `reference_radius+slant_min·cos(radial_angle)`, and its axis half-angle is `π/2−radial_angle`. A negative slant coordinate does not imply a negative radius. A latitude circle uses the signed angular divisor `h·angular_scale` so its curve orientation agrees with the stored second radial direction.

The fixed payload offsets are:

| Offset | Type | Field |
|---:|---|---|
| `+0` | `u8` | lead `80` |
| `+1` | `3f64le` | reference cross-section origin |
| `+25` | `3f64le` | first radial direction |
| `+49` | `3f64le` | second radial direction |
| `+73` | `3f64le` | axis direction |
| `+97` | `f64le` | radial-plane generator angle |
| `+105` | `f64le` | reference radius |
| `+113` | `2f64le` | active angular interval |
| `+129` | `2f64le` | active slant interval |
| `+145` | `f64le` | angular divisor |
| `+153` | `f64le` | parameter-map coefficient |
| `+161` | `f64le` | parameter-map shift |
| `+169` | `2f64le` | full-turn angular domain |

For `b5 03 2a`, the 153-byte payload is `80 center:3f64le scaled_x:3f64le scaled_y:3f64le scaled_axis:3f64le radius:f64le azimuth_min:f64le azimuth_max:f64le latitude_min:f64le latitude_max:f64le construction_radius:f64le chart_origin:f64le`. The sphere radius and construction radius are independently positive. Each scaled direction has length `radius`, and their normalized forms satisfy `direction_x × direction_y = axis`. The azimuth interval is strictly increasing and spans at most `2π`; the latitude interval is strictly increasing within `[-π/2,π/2]`. `chart_origin = construction_radius·((azimuth_min+azimuth_max)/2−π)` within the tolerance of the `b2 03 2a` range origin. The exact sphere carrier has `center`, `radius`, polar `axis`, zero-azimuth `direction_x`, and a periodic construction chart interval `[chart_origin,chart_origin + 2π construction_radius]`.

For `b5 03 2b`, the 201-byte payload is `80 center:3f64le direction_x:3f64le direction_y:3f64le axis:3f64le major_radius:f64le minor_radius:f64le major_range:2f64le major_domain:2f64le minor_range:2f64le minor_domain:2f64le major_scale:f64le minor_scale:f64le major_shift:f64le`. The three directions are orthonormal. `direction_x × direction_y` is `axis` or its opposite; the opposite reverses the sense of the major angle about the axis. Both geometric radii and both parameter scales are positive. The active angular ranges and full-turn domains obey the `b2 03 2b` range/domain invariants, and `major_shift` has the same two values. Native parameters use the independent gauges `major_angle=U/major_scale` and `minor_angle=V/minor_scale`. The point is `center+(major_radius+minor_radius·cos(minor_angle))·(cos(major_angle)·direction_x+sin(major_angle)·direction_y)+minor_radius·sin(minor_angle)·axis`. The neutral chart is `(σ·major_angle,minor_angle)`, where `σ` is the sign of `(direction_x × direction_y)·axis`.

For `b5 03 2d`, the payload is `81 profile_ref axis_origin:3f64le reference_x:3f64le reference_y:3f64le axis_direction:3f64le angular_range:2f64le profile_range:2f64le 05 05 angular_scale:f64le one:f64le one:f64le zero:f64le 01 angular_middle:f64le`; `81` declares the single profile reference, and the payload has exactly 171 bytes after that variable-width reference. The three directions are unit length and `reference_x × reference_y = axis_direction`. Both ranges are strictly increasing, the angular range divided by the angular scale spans at most `2π`, the angular scale is positive, the three fixed scalars are exactly `1`, `1`, and `0`, and `angular_middle` is a finite value: `π·angular_scale` or the mean of the two angular limits. The profile is a `0e` line, a `0f` arc, a class-`24` curve over a class-`19` or class-`1a` pcurve of a plane, or another curve that a class-`2c` directrix reference can name. The profile range lies in the interval that a line, an arc, or a plane conic stores. For another curve, the two controls `05 05` after the profile range are the arc numbers of the two limits. Surface U is that profile parameter and surface V is stored revolution arc length. The revolution angle is `V/angular_scale`. An exact rational NURBS representation uses degree-2 angular spans of at most π/2 with middle weight `cos(Δθ/2)`; its U knots are the stored profile range and its V knots remain in the stored angular range. A rational quadratic states the angle exactly only at its breaks. Between two breaks, the spline parameter at a stored V is the one whose point has the angle `V/angular_scale`; a stored V used as the spline parameter gives a point up to 0.92 degrees away on a span of π/2.

**Object-stream topology:** `b5 03 5f` nodes are faces in native ordinal order. Distinct `b5 03 5e` identifiers referenced by loop nodes are physical edges. A face's loop references select its topology-owning `b5 03 62` nodes; structurally parseable `62` allocations not referenced by a face do not belong to the B-rep. Each selected loop is named by exactly one face; a loop named by multiple faces is not a valid topology assignment. Each selected loop stores its ordered edge occurrences. A paired pcurve lifted through its carrier defines the edge curve. The edge's `5d` references define logical vertex identity independently of coincident or separated endpoint loci. The fixed serialized loop sequence has exactly one head-to-tail endpoint-sense assignment through those identities. A shell-wide Boolean gauge requires the two uses of every twice-used physical edge to have opposite traversal senses. Flipping one loop reverses its member order and toggles both its edge and pcurve occurrence senses; an inconsistent gauge invalidates the connected topology. A logical vertex's residual is the maximum distance from its representative coordinate to an incident lifted endpoint. Pcurve degree and carrier identify lines, circles, and B-splines. A face-bearing ownership population must be nonempty, have unique face identifiers, resolve every face-to-loop relation, and give each selected loop exactly one owner. Closure is a property of a complete ownership population: a connected face component is closed when it has an edge and every used edge has exactly two occurrences. Endpoint coordinates come from complete binary32 XYZ allocations or from the native curve-parameter incidence chain. Pcurves include analytic lines and circles and degree-one, degree-two, and degree-five B-splines.

A source-closed face-body ownership chain is `b5 <flag> 65 -> 60 -> 61 -> 5f`.
A roster whose payload exceeds the one-byte `b5` length uses the wide-header
`a8 <flag>` form.
Class `65` contains a nonempty counted reference lane, followed by the
count-derived byte `4*n+1` and terminal `0d`. Each reference names a class-`60`
record. Class `60` contains only a nonempty counted reference lane; each
reference names a class-`61` face roster. Its payload has no trailing control.
Class `61` contains a nonempty counted face-reference lane, an independent
signed-member count equal to the face count, one raw roster control in
`03`, `05`, or `0d`, one signed little-endian i16 member per face, and terminal
`03`. Every member is `-1` or `+1`. These fields exhaust the ownership payloads;
none supplies a body-kind enum. A body can own more than one face roster,
and its rosters can have different controls. Class-`61` membership belongs
to the face occurrence in that roster, independently of the bare face id.

The chain states the kind of the body. A class-`65` record is a volume: the body
is a solid, and each of its edges has an even number of uses. A class-`5b` group
that references a class-`61` roster with no class-`65` record between them is a
sheet, also when all its edges have two uses. Such a closed sheet can have face
normals that point into the volume it encloses.

The signed member `M` of a face states its sense in the shell. The normal of
the face, which points out of the material of a solid, is `-M` times the normal
`∂P/∂U × ∂P/∂V` of the native surface chart: member `-1` keeps the chart normal
and member `+1` reverses it. The rule holds for every surface class. The first
framing control `W` of a class-`62` loop states its traversal in the native
chart: `05` is the traversal about the chart normal and `03` is the opposite
traversal. The traversal in the shell keeps the interior of the face on the left
of the face normal. Thus the stored member order and the stored senses of a loop
reverse in the shell when `W` is `05` and `M` is `+1`, or when `W` is `03` and
`M` is `-1`. The two uses of each edge are then opposite. When no class-`61`
record names the face, or two records give it different members, the opposite
uses of the shared edges relate the traversals of the loops of one shell, and
the first loop keeps its stored traversal. The neutral sense of the face is its
native sense, reversed when the neutral normal of the carrier opposes the native
chart normal.

For a selected plane face in a unique source-closed ownership chain, let
`M` be its class-`61` signed member. Its orientation relative to the native
plane chart is `-M`: member `-1` is positive and member `+1` is negative.
The standard face sign agrees with `-M` in that chart. Let `P` be `+1`
when the native and neutral plane normals agree and `-1` when they are
opposite. The face orientation relative to the neutral plane is `(-M)*P`.
A chart reversal changes this relative orientation without changing the
oriented face. The ownership chain must cover exactly the selected face
domain. A bare face identifier, a partial roster, or multiple matching
ownership chains does not select a member.

An object-stream run is topology-rooted when it contains a `b5 03 5f` face frame, a `b5 03 62` loop frame, or an `a8 03 62` wide-header loop frame. Population partitioning and population selection use this same root predicate.

A loop pcurve occurrence may have no standalone object frame. Its occurrence id is still support-bound when the loop pairs it with an edge and either the edge's class `23`/`24`/`25` curve wrapper names the id or both endpoint `06` parameter-incidence records contain the id. Class `23`/`24`/`25` curve wrappers begin `82 pcurve0_ref pcurve1_ref`; the references are the edge's two support-side occurrences. The loop surface is the occurrence's carrier. Such an occurrence has no serialized parameter-space control net.

Plane lifting is affine: every pcurve pole `(u,v)` maps to `origin + u·direction_u + v·direction_v`, preserving degree, knots, and weights. On a cylinder, constant U with varying V is an axis-parallel line; constant V with varying U is a circle centered at `origin + V·axis`, with cylinder axis, reference direction, and radius. Other pcurve/carrier compositions retain the pcurve-on-surface construction until an exact solved 3D carrier is available.

The class-`5e` start and end parameter references select the edge's trim stations on its pcurve. Their ordered span is the parameter interval of the pcurve-on-surface boundary or intersection construction, and their lifted loci determine the logical-vertex residuals; the pcurve's full knot domain applies only when no valid incidence span exists. Two references at the same end of the domain give no span. The class-`23`, class-`24`, or class-`25` curve wrapper that the edge names holds the parameter map of its pcurves (below). Its active interval is not the edge trim when those incidences select a proper subinterval of the map. A 3D cache lifted over the full pcurve knot domain can then evaluate off the stored `5d` vertex at one interval end. When a transferred ranged edge evaluates off its vertices beyond the coincidence allowance, the decoder withholds that body and keeps the stored vertices as unbound points (SN-4565F). Each serialized loop slot is a pcurve occurrence. Multiple slots may reference one source pcurve object; they retain the same control net but have independently selected parameter ranges, with equal-range occurrences sharing one geometric carrier. The two support occurrences of one physical edge retain independent ordered pcurve intervals. Equal increasing intervals are the construction's solved-curve interval directly; otherwise the solved curve uses `[0,1]` and maps that interval affinely onto each support interval, including a decreasing support traversal. An affine plane lift retains those stations as the 3D NURBS edge interval; when their order decreases, reverse the 3D control points, weights, and reflected knot vector so the edge interval remains increasing. An analytic line lift uses signed distance along its unit direction and reverses that direction when the native start station follows the native end station. For a cylinder or cone latitude, torus latitude, or torus meridian, the varying native chart coordinate divided by its carrier scale is an unwrapped circle angle. Positive rational weights and monotone control ordinates in that angular coordinate prove a branch with no turnback. A branch of at most one turn becomes a canonical increasing circle interval; a decreasing branch reverses the circle axis, and a negative latitude radius reverses the reference direction. Both interval endpoints evaluate to the edge's ordered `5d` vertex loci within `0.001` mm.

A `b5 03 23`, `b5 03 24`, or `b5 03 25` curve wrapper has the payload `<counted pcurve_refs> 81 <form:u8> <scalars> 01`. The parameter `w` of the wrapper is the parameter of the first pcurve. One pcurve has form `01` with the scalars `[w0,w1,0]`. For two pcurves the form selects the parameter `p` of the second pcurve:

| Form | Scalars (`f64le`) before the terminal `01` | Parameter of the second pcurve |
| --- | --- | --- |
| `05` | `[w0,w1,e] [a0,a1] e` | `p = w` |
| `09` | `[w0,w1,e,p0,p1] [a0,a1] e` | `p = w − w0 + p0` |
| `0d` | `[w0,w1,e,p0,p1,scale,offset] [a0,a1] e` | `p = (w − offset)/scale` |
| `15` | `[w0,w1,e,p0,p1]`, `u8` `80+n`, `n` values of `w`, `n` values of `p`, `[a0,a1] e` | linear interpolation of `p` between the samples of `w` |

`[w0,w1]` and `[p0,p1]` are the parameter intervals of the two pcurves, `[a0,a1]` is the active interval in `w`, and `e` is the fit tolerance. The samples of `w` increase. The record states no value between two samples, so the decoder reports an interpolated edge station as `topology.endpoint-station-reading-inferred`. A negative `scale` states that the pcurves run in opposite directions. A class-`06` incidence of the edge can name the wrapper and only one of its pcurves. Its station on the wrapper then gives the station on each pcurve that it does not name. When the first pcurve counts its stations by arc, the incidence states the station as an arc number and a local parameter, and the map applies to the parameter in the knot vector.

A degree-1 cylinder pcurve with both U and V varying is a circular helix. Its angular interval is `[U0/r,U1/r]`; its axial rise per radian is `(V1−V0)/(U1/r−U0/r)`, so the pitch vector per full turn is `2π·rise_per_radian·axis`. Reversing the two endpoints to order the angular interval does not change the curve. The helix radius vectors are `r·reference_x` and `r·(axis×reference_x)` and its radial growth is zero.

A constant-U or constant-V pcurve on a tensor-product NURBS surface, including an exact revolution cache in the native chart, is the corresponding exact surface isocurve. Fixing U contracts each V-column in homogeneous coordinates by the U basis values; fixing V contracts each U-row by the V basis values. The varying direction retains its degree, knot vector, and periodic flag. Each resulting control point is the contracted homogeneous numerator divided by its contracted weight. Positive pcurve weights and monotone poles in the varying surface coordinate prove that an endpoint-incidence span has no turnback. Evaluating the two incidences yields the isocurve's trim coordinates; decreasing traversal reverses the isocurve poles, weights, and reflected knot vector, and both resulting interval endpoints agree with the ordered edge vertices.

For a class-`62` owner with exactly two subsequent class-`5e` edges, let its fifth payload byte be `4n+3`, and let `(a,b)` and `(c,d)` be the second and third allocation-reference values of those edges. The endpoint orders agree when `a+c=b+d=n−1` and oppose when `a+d=b+c=n−1`; exactly one relation must hold for a two-edge boundary.

Coincident `05 08 01` rows share an endpoint locus. For topology subsets whose
allocation identity is otherwise unresolved, the locus binds to the lowest
serialized matching row. A one-edge loop is closed when the edge's ordered
vertex identities are equal and traverses in the native edge direction. A
multi-edge loop is emitted only when the resulting ordered edge sequence has
exactly one closed head-to-tail sense assignment. Faces or loops
with unresolved references, endpoint lifts, or chain sense remain outside the
connected graph.

---

### 6.8 Reference-closed object-stream graphs

A class-`5d` vertex identity references a class-`05` roster. For rosters whose members are class-`06` parameter incidences, each incidence names its curves and their stations. A curve can be a pcurve, a class-`23`, class-`24`, or class-`25` curve wrapper, or a curve of a construction. A station can pass the end of the stored interval of its pcurve by at most 0.001 mm, and it is then that end. The stations on the pcurves with a decoded carrier are the ends of fitted curves. The vertex is at the point that most of these stations share within 0.001 mm, or at the first station when no two stations agree within 0.001 mm. The other stations lie within 0.01 mm of it, because the pcurves of one edge agree only within a fit tolerance. A station can instead lie up to 0.1 mm from the vertex. The greatest distance is then the tolerance of the vertex, and the decode charges `topology.b5-vertex-gap-assumed`. A roster with a station at a greater distance gives no coordinate. An out-of-domain station on any parsed pcurve withholds the vertex even without a decoded carrier. Evaluation failure on an unplaced pcurve, or a station on another curve, gives no coordinate and does not withhold the vertex. References that close to distinct vertex loci do not establish a vertex coordinate.

A plane triangle with three separate degree-one class-`21` boundaries and a complete parameter-derived vertex chain has 18 frames: one class-`27` carrier; three each of classes `21`, `5e`, `5d`, `05`, and `06`; one class-`62` loop; and one class-`5f` face. Each edge names its pcurve, ordered vertices, and corresponding endpoint incidences. Each vertex's one-member roster names the incidence evaluating the two adjoining pcurves at that vertex. Neither binary32 coordinate allocations nor class-`60/65` body-kind records are required by that reference-closed graph.

The corresponding four-edge cone sector has 23 frames, using one class-`29` carrier and four each of classes `21`, `5e`, `5d`, `05`, and `06`. Its vertex stations use the cone chart in §6.7, including the reference radius and radial-plane generator angle. The carrier class is a geometric choice within the graph, rather than a discriminator of the enclosing storage variant.

When the selection of the object-stream graph passes its work bound and the route states no face, the decoder gives up the object stream as an `object-stream` part. The stub of the part links to the retained payload record, which keeps the payload bytes. The part keeps only the length and digest of those bytes.

## 7. Outer schema and object records

### 7.1 Legacy entity identity runs

A legacy schema catalog opens with `DE 04 FE FE 12 CATCatalogManager`. A complete compact schema program follows that opener as `FE FE FE <program>`, where `program` is nonempty and ends in `FE`. The first `4E` or `4D` tag followed by `11 00 00 00 DASSAULT-SYSTEMES 05 00 00 00 CATIA` and preceded by the terminal `FE`, before the next catalog opener or end of stream, closes the program. An earlier `4E` tag keeps the boundary when a later `4D` tag is also present. When no such footer precedes the validated outer `CATIA_V5 CB0001 00` stream-directory boundary, a terminal `FE` immediately before that boundary closes the program. Preserve the program offset, boundary offset, boundary kind, and exact program bytes including the terminal `FE`. Within a complete program, `<inclusive-length:u8> <identifier:utf8>` is an identifier packet when the length is one plus the nonzero identifier-byte length, the value uses the schema-role identifier grammar, and the following byte is a control in `81..FF` or the packet ends at the program boundary. Preserve every packet offset and value in source order. The design data that a catalog opener closes is a legacy run.

A run is in one stream, and it starts with the stream header:

```text
stream header := <marker> text* <version:u8> <order:81 | 82> text*
opening head  := 00 0F "catalogManager" <tag> <selector>{1,2} <stamp> <byte[1..12]>
```

`marker` is `OSMN`, `OSMB`, or `SPEC`. The stream version is `version − 81`. The
byte `order` states the byte order of the selectors, the text lengths, the type
header lengths, the record stamps, and the reals of the run: `82` is
little-endian, and `81` is big-endian. An identity is little-endian in both
orders. A wide table reference has the byte order of the stream. The productions
of this section show the little-endian order. The opening head follows the
header after a type header or after a few bytes that hold no name. The version
selects these forms:

| Production | Versions | Form |
|---|---|---|
| identity | 0 to 5 | `EA <entity_id:u32le>` |
| | 6 to 9 | `EA <entity_id:u32le> (81 \| 82 \| E5 \| FD)` |
| | 10 to 25 | `EA <entity_id:u32le> (81 \| 82 \| 83 \| 84)` |
| | 26 and later | `EA <entity_id:u32le> (00 \| 01)? (81 \| 82 \| 83 \| 84)` |
| record head | 0 to 13 | `<marker> <name> <tag> <selector> <stamp> <byte[1..12]>` |
| | 14 and later | `<marker> <name> <tag> <selector> <selector> <stamp> <byte[1..12]>` |
| type descriptor | 0 to 12 | `FE <selector> <type> (FE \| <name>)` |
| | 13 and later | `FE <selector> <type> (81 \| 82) (FE \| <name>)` |

A run whose extents do not abut in the file is read from its logical stream
(§3.4), and each of its offsets is the file offset of the byte.

Identity one follows the opening head. A record opening stands immediately
before each later identity, and the nonzero identities strictly increase.
Identities may be sparse. A record opening is one of these productions:

- a record head with the marker `00`, `02`, `03`, or `07`;
- a record head with the marker `00` and the byte `01` in place of the name;
- `08 <name> <name> <selector> <selector>`;
- `03 (01 | <name>) <name>`.

A text in a record opening has printable bytes only. An `EA` that no record opening
precedes is a value byte and no identity. A
stream without a stream header and an opening head after the catalog opener
before it has the form of version 14 and little-endian order. The run of such a
stream is the maximal source-ordered suffix of the
`EA <entity_id:u32le> (81 | 82 | E5 | FD)` productions whose identities strictly
increase from one. Each production ends at or before the catalog opener, and a
candidate that begins inside an earlier production is not an identity.

The bytes after an identity state the type of the entity. From version 10, the
record lead is `81 + n`, and `n` names follow it, the names of the extensions of
the entity. A type token follows the names. In versions 6 to 9, the record lead is
the first byte of the type token, and earlier versions store no type token:

| Type token | Type of the entity |
|---|---|
| `E5 <length:u32> <link> <selector>` | the entity of another document that `link` identifies; the link becomes the next type of the run |
| `FD <selector>` | the type of the run at that one-based place |
| `81` | none in this record |

Preserve each delimiter offset, identity, record lead, and the catalog-opener
offset. The decoder retains no native run of a version below 6, whose identities
have no record lead, and it reads the design records of such a run. It retains no
native run whose identities do not stand in file order.

The native record keeps the compact program as an opaque span. Identifier candidates retain their offsets and text; they do not establish internal record boundaries or operations. A candidate match does not consume bytes, so candidates can overlap.

Every complete legacy identity run retains the unique outer `Data` declaration
whose selected physical stream contains the entire range from its first identity
delimiter through the byte before its catalog opener. No binding is assigned
when the range crosses extents or zero or multiple declared streams contain it.
A run whose extents do not abut has the binding of the one declaration that names
its stream. A legacy parameter authors the part model only when this binding
equals the binding of the unique object graph contained by the declared
`CATPrtCont` stream. Files without outer container declarations retain fragment
behavior.

A legacy design run holds one string table. A name in the run is a text or a
reference to a table entry. Each text enters the table at its first occurrence,
in source order, and occurs one time as a text:

| Form | Bytes | Value |
|---|---|---|
| text | `<inclusive-length:02..33> <byte[inclusive-length-1]>` | the text; it becomes the next entry |
| byte reference | `34..FD` | the entry at zero-based ordinal `byte − 34` |
| wide reference | `32 <ordinal:u32>`, with `ordinal` above 202 | the entry at one-based ordinal `ordinal` |

The table starts before the first identity. Its first entries are the texts of
the stream header, and the next entry is the class `catalogManager` of the
opening record head.

A selector has one of these forms:

| Form | Bytes | Value |
|---|---|---|
| compact | `81..D0` | `byte − 81`, from 0 to 79 |
| two-byte | `<page:D1..E4> <low:u8>` | `(page − D1) · 256 + low`, from 80 to 5119 |
| fixed | `80 <u32le>` | the value, from 5120 |

Each value has one form, so two selectors of one record are equal in value and
in form.

These positions of an identity interval hold a name:

| Position | Production |
|---|---|
| field role | `<name> <selector> (E8 \| E9) <flags:u8> <kind:u8> <value>` |
| record class | `<marker:00 \| 02 \| 03> <name>` at the start of a record head |
| value class of a kind `08`, `0B`, `17`, `18`, `1A`, or `1C` field | a name in place of the value lead `01` |
| text value of a kind `12` or `1D` field | `01 <name>`; a text here can hold a tab, a line feed, or a carriage return, and `00 <length:u32le> <text>` is its wide form |
| type descriptor | `FE <selector> <type> (81 \| 82) (FE \| <name>)`, without the byte `81` or `82` before version 13; a type `93` value is also a name |
| qualifier | a text after `FE` and immediately before a field; it can hold a control character |

`flags` bit `20` marks a list, whose value is `01 <count> 81` and `count`
items. `count` is a selector. A kind `07` item is a real: `E6 <f64le>`, or `E7`,
`E8`, or `E9`, which store one, zero, and minus one. A kind `0A` value is
`01 <count> 81` and `count` octets. A kind
`08` or `1C` value is `01 <selector>`, and the selector is the stored number. An octet or a real holds no name. The type
header `E5 <length:u32le> 11 03 …` holds `length` bytes after the length field
and no name. An `E9` field stores one byte before its value. An `FE` before a
complete field ends the value before that field and opens no type descriptor. A
type descriptor of the type `81` stores no name, and only `FE` can follow its last
byte. A type descriptor without the byte `81` or `82` has the type `88`, `92`, `93`, `96`,
`97`, `98`, `99`, or `9D`.

A type descriptor states the type of the value that follows it:

| Type | Value | Type name |
|---|---|---|
| `88` | a real without a quantity | none |
| `92` | a selector, the number of the enumeration value | the enumeration, or `Boolean` |
| `93` | a text value, or `01` for no text | none |
| `96` | a real | the quantity; `LENGTH` is in millimetres, and `ANGLE` is in degrees |
| `9D` | a selector, a signed integer in the fixed form | none |

The values of types `97`, `98`, and `99` stay unread.

The compact program starts with the object records of the run: one record for each
identity after identity one, in the same order. They state the type, the
prototype, the owner, and the references of each entity:

```text
object record := <lead:u8> type? prototype? member? number? owner? root field* FE
               | FE owner 82 <n> item{n} 82 <n> item{n}
type          := FD <selector> | FE (FE | reference) <name> | reference
prototype     := FE | reference
member        := (FE | <name>) <selector>
number        := <selector>
owner         := FE | reference
root          := FE | reference
field         := <name> value
value         := list | entry | 7F <selector> <n> <selector>{n} <n> <selector>{n}
list          := <count> <offset:selector> <dimensions:name>? (FB? item <selector>?){count}
item          := FE | entry
entry         := reference | FD reference <name>
reference     := 05? (E5 <length:u32> <link> | F6 <byte[16]>)? <selector>
               | 07 <selector> E5 <length:u32> <link>
               | 09 (E5 <length:u32> <link>)? <selector> <name>
```

`FE` in a slot is null, and `FE` in a list is a null item that keeps its place. An
`entry` with a name selects that field of the entity. The low bits of `lead` state
the slots, and the other bits are the type index. The low part has three bits
before version 15, and four bits from version 15:

| Bit | Slot |
|---|---|
| `01` | `prototype` |
| `02` | `number` |
| `04` | `owner` |
| `08` | `member`, from version 15 |

A type index is a one-based place in the types of the run. The types are the links
of the type tokens in source order, and then each other type that an object record
stores, at its first occurrence. A lead with the type index zero is followed by
`type`: a wide type index, or the type itself. The type index of an object record
equals the index that the type token of the same entity states. A record that
stores no type token before the catalog opener has the index zero, or an index
past the links of the run. This equality binds each object record to its
identity.

A `reference` that stores a link names an entity of that document. A `reference`
without a link and without `F6` names the entity of the run with the identity
`<selector>`. A name of an object record is a text or a reference to the string
table of the run. `CATCatalogManager` of the catalog opener is the entry after the
last entry of the run, and the texts of the object records follow it. A text of an
object record can repeat an entry, and it then adds none.

The `dimensions` of a list are a digit, or pairs of a digit and `_`. They do not
state the number of items. From version 26, a selector follows each item.

A value stores no length. A record names each field one time, each field is a
schema field of the design record of the entity, and a value ends before such a name
or before `FE`. The readings of a value have this order: a list with the offset zero
and with dimensions, the same list without dimensions, one `entry` or the `7F` form,
and then the two lists with another offset. The record has the first readings with
which it closes and with which the type index of the next record agrees. When the
records of a run do not all close with this rule, a value ends before any name, and
that reading holds when all records then close. In all other cases, the records
before the first one that does not close hold.

The second form of an object record is a node of a location. The entity has a record
opening without a name. The first list has the entity of the node, and the second
list has its child nodes. The design record of the node stores its key:

```text
node key := 82 81 82 <name> <name> <count> <selector>{count}
```

Each selector is one byte of the key. The key is `<length:u32le>` and that number of
characters, or one or more integers. A count of zero is no key.

The display properties of the entities follow the last object record. Each entity has
one group, also identity one, in source order:

```text
display := group{entities} 81? FE
group   := <count> (<name> value){count}
```

`value` is a value of a property group of §7.4 with one difference: `8F` stores no
field. The selectors, the names, and the lengths have the forms of the run.

A record head stands before the `EA` delimiter of its record, and it ends at the
next identity delimiter. `stamp` is a selector of the fixed or the two-byte form, or
`FE F6 <byte[16]>`. The marker is no byte of a value, a field, or a type header.
The bytes after the stamp have no assigned meaning. The head at the end of an
identity interval therefore names the class of the next identity. `tag`
identifies the record in the run. A marker `00` opens a design record. A head
with the byte `01` in place of the name opens a design record without a class. A
marker `02` opens a value record, such as a length. A value record stores its value
after its one type descriptor.

A record with one typed value and a text field `name` is a named value, and it
transfers as a parameter with that name. A `LENGTH` is a length, an `ANGLE` is an
angle, a type `88` value is a dimensionless real, a type `9D` value is an integer,
and a type `93` value is a string. A string without a text is a parameter without
a value. A type `96` value of another quantity transfers as its stored real, and a
type `92` value transfers as its stored number. The part reports
`history.legacy-inline-quantity-unread` for both. A `Boolean` has the number one
for false and the number two for true. Zero is no value. When a feature reads a
named value as an operand, the parameter belongs to that feature.

A field of kind `07` that stores one real and no list is an inline value. It
transfers as a parameter with the role name. When the final `_`-separated segment
of the role is `Diameter`, `CBDiameter`, or `Radius`, the value is a length in
millimetres. Another role establishes no physical quantity: the value transfers as
its stored real, and the part reports `history.legacy-inline-quantity-unread`. When
a reference selects no entry or a text repeats, no reference of the run states a
name. An inline value whose role is a reference and a named string that is a
reference then do not transfer, and the part reports
`history.legacy-names-unresolved`. Named values and inline values transfer from a
run that authors the part model. When the modeling container is unresolved, they
also transfer from a run bound to `CATPrtCont` or `CATProdCont`.

The kind `1C` field `synchrone` states the update of a relation: one is
synchronous, and zero is asynchronous.

A relation record stores an expression in the text field `body` and a signature in
the text field `param`. The complete signature is
`(<clause>{,<clause>}) : <result-type>`, and its parameter names are unique. A
clause is `<parameter> : #In <value-type>` or `<parameter> : #Out <value-type>`. At
most one output clause is present. `VoidType` requires one output clause; every
other result type requires none.

**Design of a run.** The store of a run and the store of §7.3 have one schema: the
same classes, fields, properties, and values. Each rule of §7.3, §7.4, and §7.7 for a
class, a field, a property, or a value also applies to a run, with this
correspondence:

| Run | Object graph |
|---|---|
| entity identity | entity identity |
| type of the entity, or else the name in its record head | class of the compact record |
| name in the record head | second name of the compact record |
| type of a value record, or else `Real`, `Integer`, or `String` | class of the value record |
| `name` text of a value record, or else the name in its record head | name of the value |
| typed value | the value of a value record, with the same type byte |
| schema field with its value | property of the `7C07` record |
| owner and fields of the object record | owner and fields of the `7C0A` record |
| group of display properties | property group of the `7C0B` block |

A record states its class by its type, because the name in its head can be a name
that the user gave. A type is the stored identity (§7.3.4) of the entity that defines
the class:

| Document | Entity and class |
|---|---|
| `8086F01C00006EF135DAEBC0000B71B7` | 35 `Formula`, 38 `RelationExpFct`, 42 `RelationSymetric`, 43 `RelationSet`, 173 `DesignTable`, 177 `ParameterSet` |
| `09DC64110000011E35DC47A100000001` | 4 `MechanicalPart`, 10 `Solid`, 13 `MechanicalShapeFeature`, 16 `FeatureAXIS`, 18 `FeatureFSUR`, 19 `FeatureRSUR`, 20 `FeatureFEDGE`, 21 `FeatureREDGE`, 22 `FeatureFVERTEX`, 23 `FeatureBORDERREDGE`, 24 `FeatureWIREREDGE`, 25 `FeatureBORDERFVERTEX`, 26 `FeatureWIREFVERTEX`, 30 `ConstraintDYS`, 62 `MechanicalTool`, 68 `DefaultValuesBag`, 69 `MechanicalPartProperties`, 77 `GSMTool`, 87 `MfInput`, 106 `HybridBody` |
| `09DC6411000000EB35DC480000000001` | 8 `2DAxis_HDirection`, 9 `2DAxis_VDirection`, 10 `SolveManager`, 11 `SketchSupport`, 12 `2DPoint`, 13 `2DLine`, 14 `2DCircle`, 15 `2DEllipse`, 18 `2DSplineCurve`, 19 `2DCstPoint`, 20 `2DCstPointTangent`, 28 `2DAxis_Origin` |
| `809BE8250000584B36FA40D80008119E` | 4 `GSMMonoDim`, 5 `GSMBiDim`, 10 `GSMPoint`, 17 `GSMLine`, 24 `GSMCircle`, 32 `GSMCurvePar`, 33 `GSMCurve`, 35 `GSMCorner`, 36 `GSMBoundary`, 38 `GSMDirection`, 40 `GSMPlane`, 52 `GSMOffset`, 53 `GSMSweep`, 57 `GSMFill`, 59 `GSMLoft`, 62 `GSMFillet`, 64 `GSMIntersect`, 65 `GSMProject`, 66 `GSMAssemble`, 68 `GSMSplit`, 71 `GSMNear`, 74 `GSMSymmetry`, 75 `GSMRotate`, 76 `GSMTranslate`, 77 `GSMAffinity`, 78 `GSMExtrude`, 79 `GSMRevol`, 80 `GSMExtract`, 87 `GSMExtremum`, 92 `GSMHelix`, 93 `GSMBlend` |
| `09DC6411000000E935DC497800000001` | 3 `Direction`, 4 `Axis1`, 6 `SimpleLimit`, 9 `Limit`, 10 `ChamferRibbon`, 11 `Chamfer`, 12 `CircPattern`, 13 `PullDir`, 14 `Draft`, 18 `CstEdgeRibbon`, 22 `EdgeFillet`, 24 `HoleTaperedType`, 26 `HoleCounterBoredType`, 27 `HoleCounterDrilledType`, 28 `HoleLimit`, 29 `Hole`, 30 `Mirror`, 32 `Pad`, 33 `Pocket`, 34 `RectPattern`, 36 `Shaft`, 39 `Shell`, 40 `Split`, 43 `Rib`, 44 `Slot`, 45 `Thickness`, 47 `Add`, 48 `Remove`, 49 `Intersect`, 50 `Assemble`, 51 `Trim`, 53 `Profile`, 54 `CenterCurve`, 55 `UserPattern`, 58 `ThickSurface`, 60 `GenerativeTool`, 78 `PatternSpacing` |
| `09DC64110000010335DC485300000001` | 2 `PRTSketch` |
| `808998C700004E46364C066900098F57` | 2 `BrpBRedge`, 3 `BrpLocation`, 4 `BrpIRedge`, 5 `BrpRsur`, 6 `BrpVertex`, 7 `BrpWire`, 8 `ShortBrpLocation` |
| `8301432B000001B13918213200000001` | 2 `AxisSystem` |
| `690B9E1600001C2335DD39050004C6F9` | 5 `MaterialFeature` |
| `80926F310000263D38A3DB44000A0813` | 7 `SAMIsotropicMaterial` |
| `AC9603670000005A37F35C4900000001` | 3 `UdfFeatureSet`, 4 `UdfFeature`, 6 `UdfFeatureOutput` |

A type that this table does not have gives the class that the record head names.

A location of §7.7 is a tree of nodes. A field of a record that is no node selects its
first node with one `entry`. A node of the class `BrpLocation` has a record head with a
name, its key is the octet field `_Name`, its entity is the field `_Creating_Spec`, and
its children are the list `_Idents`. The tree has the meaning of a `ShortBrpLocation`
record whose `_SpecList` has the entities of the nodes, in the order in which the nodes
open, and whose `_Label` has the letter `E` and the text key of each node. A node without
an entity and without a key has the letter `S`. A node with a key of integers has the
letter `T`.

The design run of a part is the one legacy run that is bound to `CATPrtCont`. When no
run has that binding and the file has no entity table, the design run is the one run
with a record that stores a `MainTool` field. That record is the root of a part. A file
with two such runs has no design run. Each run that is bound to `CATMaterialCont` holds
materials (§7.4). When a document has no design run, the first run that stores a product
definition, every run bound to `CATMechProdCont` or storing `ConstraintASM` or `AsmBloc`
records, and every run bound to `CATCtorProxyCont` or storing inline `CATAsmCstProxy`
records are restated. Inline proxy records keep their entity identities, element
descriptors, and point parts as lead-`08` entity records (§3.7.8). A stored field of
kind `18` keeps each length-framed identity, and uses `E8 01 6F` for a local or null
entry. A `F6` reference in an object head keeps its sixteen bytes. In document
`09 DC 64 11 00 00 01 1E 35 DC 47 A1 00 00 00 01`, entity `28` names `ConstraintASM` and
entity `61` names `AsmBloc`. A design applies only when every reference of the run
selects an entry and no text repeats.

The native records keep such a run also as an object graph with its entity records, its
value block, and its catalog. The graph gives the catalog offset of the run, and the
offsets of these records count after the last byte of the file.

An inline value belongs to the feature whose identity interval stores it. An inline
value in another identity stays at document scope.

### 7.2 `7C02` source-schema catalogs

```text
catalog := 7C 02 <total_len:u32le> <count:atom> entry{count-1}
entry   := <inclusive_len:u8> <utf8[inclusive_len-1]>
```

`total_len` includes the marker and length field. The entries consume the frame exactly. A `7C02` candidate contained by another complete catalog extent is entry data, not an independent catalog. The catalog names source classes and fields available to the serialized object schema; a name does not declare an object instance.

A source-schema catalog opens with `CATCatalogManager`, `catalogManager`, `catalogLinks`, and an empty entry, or with `catalogManager`, `catalogLinks`, and an empty entry. Both openings use this entry grammar. The shorter opening does not store `CATCatalogManager`, and it does not shift the ordinals of the entries that follow. A frame whose first entry is neither opening is not a source-schema catalog, except directly after a `7C0B` value block (§7.4), where the end of the block fixes the framing. There a catalog can also have no entries (`7C02 07000000 81`) or no opening, and its count and declared length must agree exactly.

### 7.3 `7C08` object graph

An object graph is preceded by a contiguous entity-table run containing one `7C05` record for each serialized `7C09` record. A nested `7C05` record is `7C 05 <total_len:u32le> <lead:00|01|02|07> <definition> <value> <record_suffix>`, where `definition := 7C 06 <definition_len:u32le> <definition_prefix> EA <entity_id:u32le> <definition_suffix>` and `value := 7C 07 <value_len:u32le> <value_payload>`. Lead `07` uses those same nested frames. Both nested lengths are total lengths measured from their markers. The definition frame ends at the value marker, and the value frame ends at or before the enclosing record end. An inline entity record is `7C 05 <total_len:u32le> 03 <inline_body>` and has no nested `7C06` or `7C07` frame; preserve the complete body including lead `03`, and do not assign definition, value, or suffix semantics to it. An inline entity record with the lead `08` has the body of §3.7.8, and the `EA <entity_id:u32le>` of that body is its only identity delimiter. Within a nested definition prefix or an inline body, `32` begins a fixed-width five-byte atom, so an `EA` among its four value bytes is not an identity delimiter. The unique source-ordered path of `EA <entity_id:u32le>` candidates whose nonzero identities strictly increase across the complete run selects one identity per record; identities may be sparse. A nested definition that begins with the compact prefix of §7.3.2 and then `EA <entity_id:u32le>` for a nonzero identity uses that `EA` as its only identity delimiter. An `EA` later in that definition is not a delimiter. An inline lead-`03` body that begins with two field tokens of §7.3.2 (each a one-byte tag in `34..=FD` or `32 <ordinal:u32le>`) and then `EA <entity_id:u32le>` for a nonzero identity likewise uses that `EA` as its only identity delimiter; an `EA` later in that body is not a delimiter. Other inline bodies keep the candidate scan. One `DE` byte separates the run from its paired `7C08` marker, and the run has the same record count as that graph. Pair `7C05` and `7C09` records by serialized position. Preserve the complete definition prefix, definition suffix, value payload, record suffix, or inline body according to the selected form.

An unframed `EA` in the definition prefix is also a literal definition byte when a later `EA` yields the run's unique strictly increasing identity sequence. Within a nested definition frame or inline body, `FE F6 <payload[16]>` is one fixed-width field; its payload bytes cannot delimit an identity. Where that compact prefix does not select the identity, enumerate every `EA` outside fixed-width `32` atoms and `FE F6` fields whose following four bytes fit within the containing definition frame or inline body. The complete contiguous table is valid only when exactly one delimiter assignment gives every record a nonzero strictly increasing identity. A table before an object graph that has no such assignment, or more than one, gives the graph no entities, and the decoder charges `history.entity-tables-unread`.

Walk the complete definition prefix from its first byte. `32 <ordinal:u32le>` is one fixed-width source-schema selector; its four ordinal bytes cannot begin another selector. Every other byte advances the walk by one. A `32` with fewer than four remaining ordinal bytes is not assigned. The ordinal selects a catalog entry as the wide field form of §7.3.2: it is one-based. Preserve the stored ordinal, the selected entry identity, the UTF-8 name, and the prefix-relative marker offset. An ordinal of zero, or above the number of entries, remains a selector without an entry or name.

A complete nullable numeric-pair value payload is `<prefix0:one_byte_atom> <prefix1:one_byte_atom> E8 <type:compact_atom=4872> 37 <layout:one_byte_atom=3> <value:one_byte_atom=1> <slot0> <slot1> FE FE`. Each slot is `E6 <bits:u64le>` or `E8`, the value zero with no payload, and at least one slot is binary64. A binary64 value is finite; a payload with another value is not assigned. Preserve both prefix atoms, both source-ordered slots, exact binary64 bits, and payload-relative slot offsets. A one-byte atom is `80..D0 → byte-80`. A compact atom additionally admits `D1..E4 <low:u8> → (prefix-D1)*256+low+1`. The production is assigned only when it consumes the complete `7C07` payload. The prefix has eight bytes: the two prefix atoms at offsets zero and one, `E8` at two, `E4 07` at three, `37` at five, `83` at six, and `81` at seven. Slot zero starts at offset eight. When both slots are binary64, the payload has twenty-eight bytes: `E6` at eight and seventeen, the two `u64le` bit fields at nine and eighteen, and `FE FE` at twenty-six. A nullable slot changes the following offsets.

A complete reference-signature value payload is `32 <first:u32le> <prefix:one_byte_atom> E8 <type:compact_atom=3851> 37 <extent:one_byte_atom> 81 <signature> FE 32 <second:u32le> <entity_count:one_byte_atom> E9 <closing_type:compact_atom=3864> 08 37 FE FE FE`. The prefix atom is `2` or `35`. The extent atom equals the signature byte length plus one. The entity-count atom equals one plus the number of `E` symbols in the signature. `first` and `second` are wide fields of §7.3.2, and `second` equals `first + 1` without unsigned overflow. `first` selects the catalog entry `_Label`, whose text is the signature, and `second` selects `_SpecList`. The first field marker is payload byte zero. A signature is one outer `2(...)` descriptor expression. An expression begins with symbol `E`, `S`, or `T`, or a nonempty ASCII decimal. A postfix call contains one or more comma-separated expressions. A postfix qualifier is `#` followed by one uppercase hexadecimal digit. Infix `-` separates two expressions. Calls and qualifiers may follow any complete expression. Preserve the variable prefix and a source-ordered instruction program containing every symbol, decimal, call delimiter, comma, qualifier, and difference operator with payload-relative offsets; preserve qualifier marker and digit offsets separately. Preserve the payload-relative offsets of the first signature byte and the second field marker. Both fields and the signature are assigned only when this production consumes the complete `7C07` payload.

Every complete `7C07` payload also uses the lossless value-field tokenization defined for `7C0B`: schema selectors, binary64 values, tagged zero-payload markers, untagged `E6..E9` opcodes, `37` packet separators, inline byte strings, compact atoms, `FE` terminators, and literal bytes. `E5 <length:u32le> <bytes[length]>` is a length-framed byte string. Typed multi-byte fields take precedence over marker-shaped bytes inside their payloads. Bytes outside an assigned production remain ordered literal fields.

A complete non-value entity-record suffix uses one of four exact productions: `80 <word:u32le> <state:u8>`, standalone `81 49`, `FE F6 <payload[16]>`, or `<paged-atom> 01`. The escaped-word state is `00`, `01`, `03`, `04`, or `09`; a paged atom is `D1..E4 <low:u8>` and uses the compact-atom value mapping. Preserve the escaped word and state, fixed-frame payload, or decoded paged-atom value according to the selected production. Fixed-width word and frame bytes do not participate in atom or opcode recognition. Another length, escape, state, or token remains outside these productions.

A lead-`2` entity holds one typed value and its name. Its record suffix is:

```text
suffix  := <identity> <type> <identity> <class slot> <value> [<trailer>]
trailer := 81 <byte> | FE F6 00{16}
```

Each `<identity>` and the `<type>` is one identity token. `<class slot>` is a field token of §7.3.2 or `FE`, which selects no entry. All suffixes of one file have the same trailer byte. The definition has one of two forms:

- The compact prefix of §7.3.2: the class field names the value type and the second field names the parameter. The class slot selects the entry of the class field, or no entry. After an empty class slot, the suffix holds a value only where the value has a reading.
- Another prefix, whose first field token names the parameter by its role, such as `Offset`, or by its value type. The class slot names the value type.

The type gives the form of the value:

| Type | Kind | Value |
|---|---|---|
| `88` | `07` | a real token: a number without a quantity |
| `92` | `11` | an identity token: the number of the enumeration value; a `Boolean` is false for one and true for two |
| `93` | `12` | a field token: the text of the selected catalog entry |
| `96` | `15` | a real token: a quantity |
| `9D` | `1C` | an identity token: a signed integer |

The kind is the number that the type token stores. The kinds of §7.3.3 have the same numbers.

| Real token | Number |
|---|---|
| `E6 <f64le>` | the finite binary64 value |
| `E7` | one |
| `E8` | zero |
| `E9` | minus one |

The type selects the form before the first byte of the value is read: a text value can have the tag `E6`, `E7`, `E8`, or `E9`. A `LENGTH` is in millimetres and an `ANGLE` is in degrees. A `Real` is dimensionless. An `AREA` is in square metres, a `VOLUME` in cubic metres, a `MASS` in kilograms, and a `DENSITY` in kilograms per cubic metre (open item DI-4565C in `catia-open-items.md`). A value of another form has no reading: the parameter keeps its type and name and has no value.

When the paired `7C09` field of the entity has an owner identity, the value belongs to that owner-grouped design object.

Each `32 <ordinal:u32le>` value field whose one-based ordinal is within the object graph's associated schema catalog selects that entry. Preserve its payload-relative offset, ordinal, selected entry identity and name, the complete ordered token sequence through the byte before the next catalog-valid selector or through payload end, and every complete value packet within that token sequence. A marker with an out-of-range ordinal remains part of the preceding encoded value and does not create a selection.

The `7C07` value payload of a record in the compact form is a property table (§7.3.3).

A relation expression is an entity whose compact class is `Formula`, `Program`, or `Check` and whose property table (§7.3.3) has one `body` text and one `param` text. The text of `body` is the source expression, and the text of `param` is the type signature. A repeated property or a property without text gives no relation expression. Preserve the payload offset of each text token, the selected entry identity, and the text. The typed signature form is `() : <result-type> [LF]` or `(<clause> [,<clause>]*) : <result-type> [LF]`, where a clause is `<parameter> : <space*> (#In | #Out) <space*> <type>`. An `#In` clause names an input and an `#Out` clause names an output, which only a rule or a law has (§7.3.5). The clauses of the two roles can be in any order. Preserve the inputs and the outputs in order after excluding surrounding whitespace from each parameter and type. Parameters are nonempty and distinct and each type is nonempty. Other signature strings remain preserved without typed roles.

A hole-standards table is a record of class `DesignTable` whose second name is a thread series, such as `Metric_Thick_Pitch` or `Metric_Thin_Pitch`. Its payload fields are `paramin`, `sheet` (one `DTTextSheet` or `DTModelSheet` record), `active` (one `Boolean` record), and `Components`. The table supplies thread sizes to the holes of the part. It binds no parameter of the part, so its rows are no configurations of the part (§7.3.5).

A formula relation is an object of class `RelationExpFct`. Its payload fields (§7.3.2) name the relation:

| Field | Value | Role |
|---|---|---|
| `expression` | one entity | the relation expression, a `Formula` record |
| `paramin` | list | the parameters that the expression reads, in signature order |
| `paramout` | list of one entity | the parameter that the formula drives |
| `active` | one entity | the `Boolean` value that states whether the formula is active |

A formula with no inputs has no `paramin` field. When the signature declares only `#In` clauses and its clause count equals the length of `paramin`, a symbol selects its `paramin` item by its unique clause position rather than by its numeric suffix; a symbol absent from that signature has no binding. A formula whose `active` value is false does not drive its output: the output holds the value of another definition, which can be another formula with the same output. A formula without an `active` field, or whose value has no reading, is active. A payload that the field grammar does not cover completely, a repeated or missing field, or a `paramout` list of another length is not a formula relation. Each entity retains its payload offset, stored identity, selected same-graph entity, and selected entity class. Identity zero is a null entity. A list item whose entity token has a descriptor is a parameter that no entity of the graph holds: it is a null input or output, and it keeps its position in the list. The descriptor is the stored identity (§7.3.4) of a parameter of another document, and the number after the descriptor names no entity of the graph. An active formula with such an input or output does not transfer: the decoder counts it, with the user properties that repeat a parameter of another document (§3.7.2), in `history.external-parameter-unlinked`, and the stored values transfer (CN-4565E). A relation that lists a field of a same-graph record (prefix `09`, §7.3.2) stays native.

Outside a double-quoted string literal and a comment, a relation source symbol is `#<digits>_`. A `/` after the symbol is the division operator. A symbol-shaped byte sequence between an opening quote and the next quote is string content and does not form a dependency; without a closing quote, all remaining bytes are string content. When the signature does not have only `#In` clauses matching the length of `paramin`, the symbol `#<n>_` names entity `n` of the `paramin` list, counted from one. The name of a parameter does not select an input, and two parameters can store equal names. Preserve the occurrence's UTF-8 byte offset, exact text, and the stored identity, selected entity, and selected class of the input. A symbol whose clause is absent, whose number is outside the list, or that names a null entity, leaves the dependency unresolved. A formula authors a modeling parameter only when its formula entity belongs to the unique object graph physically contained by the declared `CATPrtCont` stream, or to the object graph that stores the product structure (§3.7). This scope gate does not change reference resolution: the expression remains same-graph and the stored parameter identity may resolve outside it.

Two properties (§7.3.3) of a lead-`2` parameter bound its value. Both are lists of reals. The property `name` of the parameter, where it is not blank, is the name that the user gave: the second name of the record is then the type or a default name.

| Property | Reals |
|---|---|
| `Tolerance` | an empty list, or the lower deviation and the upper deviation |
| `Range` | the lower bound, the lower mark, the upper bound, and the upper mark |

A mark of zero states no bound on its side, and its bound is not used. A mark of one states that the value can equal the bound. A lower mark of two states that the value is more than the bound, and an upper mark of two is read as the same state of the upper bound. A `Range` whose length is not four stays native under `catia:range` and charges `history.parameter-domains-native`.

A `Tolerance` list that is absent, null, empty, or `[0.0, 0.0]` states no tolerance. Two finite reals `[lower, upper]` with `lower < upper` on a quantity parameter transfer as neutral deviations in the canonical unit of the parameter (millimetres for `LENGTH`, radians converted from stored degrees for `ANGLE`). A nonempty `Tolerance` that does not meet those conditions (such as equal nonzero, reversed, non-finite, unread, or non-quantity values) stays native under `catia:tolerance` and charges `history.parameter-tolerance-native` (DI-18).

The property `ListOfValues` holds the values that a parameter can take, in stored order: a list of texts for a `String`, and a list of reals for a numeric type. A null item is an empty text. An empty list states no restriction. The stored value is an item of the list, or it is empty.

The type of an input or an output is the value type of its record. Where the record names no known type, the relation signature declares the type. A record and a declaration that state two value types give the formula no reading. In an expression, a `LENGTH` is in millimetres and an `ANGLE` is in radians; `Real` and `R` are binary64 numbers, and `Integer` and `I` are whole numbers. Every input parameter of a signature is exactly `#` followed by one or more ASCII decimal digits and `_`. An input whose record holds no named value, such as a curve that the expression measures, is an unread operand.

An active formula defines its output when its expression has a reading and one of these conditions holds:

- The expression, evaluated at the stored values of its inputs, is the stored value of the output. Two values agree under the document tolerances, which is the rule of CADIR for a stored cache ([cadir-v11.md](../cadir-v11.md), part 10).
- The output stores no value.
- The expression has no value here, because an operand is unread or stores no value, or a function has no neutral form. The formula is then unchecked.

The output then holds the expression, its dependencies, and its stored value. A formula whose expression evaluates to another value, or fails at the stored values, does not define its output: the output keeps its stored value, and the formula stays native. An output of more than one active formula keeps its stored value. So does an output that depends on itself. An output that reads such an output holds its own expression. A parameter that is one formula's output and another formula's input holds its defining expression.

A member of a parameter set (§7.3.5) is at document scope. Another member of the direct parameter collection below is owned by its feature, also when a formula reads or drives it. A named value that a relation reads or drives, and that is in neither, is owned by the first feature on its owner chain. Another lead-2 named parameter is at document scope. Within one feature, member position is the paired object-record byte offset, then the entity byte offset, then the neutral parameter identifier. Document-scoped parameters use a separate contiguous source-order ordinal sequence after feature ownership is assigned.

The expression grammar is, in rising precedence:

```text
expression := or-term [? expression ; expression]
or-term    := and-term (or and-term)*
and-term   := comparison (and comparison)*
comparison := sum [(== | <> | >= | <= | > | <) sum]
sum        := product ((+ | -) product)*
product    := unary ((* | /) unary)*
unary      := (+ | - | not) unary | power
power      := postfix [** unary]
postfix    := primary ((. | ->) <name> ( [arguments] ))*
primary    := <number> [<unit>] | <symbol> | <string> | <constant> | ( expression ) | <name> ( [arguments] )
arguments  := expression (, expression)*
```

ASCII whitespace separates tokens and has no other meaning. A comment is `/*`, any text, and `*/`, and has the function of whitespace. A comment without its end goes to the end of the text. A number is decimal, with an optional fraction and an optional exponent. A unit is `micron`, `mm`, `cm`, `m`, `km`, `in`, `ft`, `yard`, `mile`, `rad`, `grad`, or `deg`, in upper or lower case. A constant is `PI`, `E` (the base of the natural logarithm), `true`, or `false`; the last two can be in upper case or have an upper-case initial. A string is UTF-8 text between double quotes without a quote, a backslash, or a control character. The character U+2212 is a minus sign. A power binds more tightly than a sign, so `-2**2` is `-(2**2)`, and powers associate to the right. Comparisons do not chain. The nesting depth is at most 128, and a call has at most 128 arguments. A text outside this grammar has no reading.

Each operator checks the quantities of its operands, which are exponents of length, mass, angle, and time. `+`, `-`, a comparison, `min`, `max`, and the two branches of a conditional take operands of one quantity. An angle is its number of radians: where an operator or the output takes a dimensionless number and gets an angle, or takes an angle and gets a dimensionless number, the number of radians passes unchanged. `PI-#1_` is an angle when `#1_` is an angle, and `sin(1)` is the sine of one radian. Products add exponents and quotients subtract them. A base with a quantity takes a whole literal exponent. `==` and `<>` also compare two texts or two Boolean values, `and`, `or`, and `not` take Boolean values, and the condition before `?` is a Boolean value. `and` and `or` are read as the evaluation of both operands; open item DI-33 in `catia-open-items.md` records the order.

| Function | Value |
|---|---|
| `sin`, `cos`, `tan` | of an angle |
| `asin`, `acos`, `atan` | an angle |
| `sinh`, `cosh`, `tanh`, `asinh`, `acosh`, `atanh` | the hyperbolic functions and their inverses |
| `log`, `ln`, `exp` | the logarithm of base ten, the natural logarithm, and its inverse |
| `ceil`, `floor`, `int` | the next whole number up, down, and toward zero, of a dimensionless number |
| `mod(a, b)` | the remainder of the whole part of `a` divided by `b`, with the sign of `a` |
| `abs`, `min`, `max` | with the quantity of the operands; `min` and `max` take one or more |
| `sqrt` | with half the exponents of its operand |
| `LinearInterpolation(a, b, f)` | `a + (b - a) * f` |
| `CubicInterpolation(a, b, f)` | `a + (b - a) * f² * (3 - 2 * f)` |

These functions and the operators have neutral forms. The other constructs have a place in the grammar and no neutral form, and an expression that holds one keeps its text:

- `round(a)` resolves a half to the even neighbour. `round(a, unit, digits)` rounds a length or an angle in the unit that the string names, to the number of decimal places.
- The measures of geometry, such as `length`, `area`, and `angle`, take unread operands.
- `+` joins two texts, and `-` removes each occurrence of the second text from the first.
- `ToString(a)`, `ReplaceSubText(text, search, replacement)`, `ToUpper(text)`, and `ToLower(text)` give a text.
- A text has the methods `Length()`, `Search(search[, start[, forward]])`, `Extract(start, length)`, and `ToReal()`. `Search` gives the zero-based offset of the first occurrence, or minus one. Offsets and lengths count characters.
- A law has the method `Evaluate(a)`.

The conversion of a real result to an `Integer` output has no neutral form.

`<prefix0:compact_atom> <prefix1:compact_atom> E8 <type-selector:u16le> 37 <layout:one_byte_atom> <value:one_byte_atom> <item+> FE+` is an embedded numeric value packet. An item is `E6 <bits:u64le>`, `E7` for the value one, `E8` for the value zero, or `E9` for the value minus one, and at least one item is binary64. A binary64 value is finite; a packet with another value is not assigned. The first prefix atom begins at a lossless value-field boundary. The second prefix atom and `E8` are either separate compact-atom and opcode tokens or the combined `87 E8` marker token. Marker-shaped bytes inside another typed field do not begin a packet. Preserve the packet offset, prefix atoms, fixed-width little-endian selector, layout and value atoms, ordered items with payload offsets, and terminator count. Overlapping candidate packets are not assigned. A payload assigned to the complete nullable numeric-pair production is not also assigned as an embedded packet.

`83 E9 C0 07 01 E1 E6 <bits:u64le> 88 81 81 81 81 81 82 E7 81 FE` is an E9 scalar packet. The leading `83` must begin at a lossless compact-atom boundary, and `E9` must be an opcode boundary. Preserve the packet offset, the `E6` opcode offset, and the exact finite binary64 bits. A non-finite scalar, changed fixed byte, incomplete trailer, or marker-shaped occurrence inside another typed field does not form this packet.

`E8 <value-selector:u16le> 37 FE FE` is a double-terminated compact value packet. Preserve the `E8` payload offset and the two-byte little-endian selector. The selector bytes are fixed-width data even when either byte is also valid as a value-program atom or opcode. Packet assignment requires the complete six-byte production.

`E9 <type-selector:u16le> <layout:u8> 37 FE FE` is a double-terminated layout-bearing value packet. Preserve the `E9` payload offset, two-byte little-endian type selector, and uninterpreted layout byte and its payload offset. The selector and layout bytes are fixed-width data independent of their value-program token classes. Packet assignment requires the complete seven-byte production.

Each nested total-length tree is rooted at `7C 08`; every root is an independent object graph whose consecutive `7C09` children exactly cover the declared root extent. A `7C09` object contains either a lead-coded head followed by a `7C0A` tagged-atom payload or this complete inline body:

```text
10 FE <owner_ref>
  (82 F2 F0 82 | 82 69 6A 82 | 82 32 <u32le> 32 <u32le> 82)
  <anchor_field_ref>
  (81 06 | 82 <value_field_ref> 06)
```

An object record names an entity with an identity token. The identity selects a record of the paired `7C05` run. The token has one reading in every position:

| Token | Bytes | Entity identity |
|---|---|---|
| compact | `81..D0` | `byte − 81` |
| paged | `D1..E4 <low>` | `(byte − D1)·256 + low` |
| escaped | `80 <identity:u32le>` | `identity` |

| Position | Entity that the token names |
|---|---|
| head owner slot | the owner of the object |
| head root slot | the root entity that contains the object |
| inline body | the owner, the anchor, and the value |
| single field value | the entity |
| list item | the entity; the token after it is the item's persistent identity |
| `FD` field value | the record whose field is named |

Identity zero names no entity. A compact or paged token read as a generic `7C0A` atom has a value one greater than its identity, and an escaped token has the same value in both readings. The count in a list header is an identity token too: its value is the number of items, and its atom value is one greater. A selector is not an identity: `32 <ordinal:u32le>` and the tag bytes `34..FF` name catalog entries under the field-form rule of §7.3.2.

A nested head has one of two forms. All heads of one document have the same form. A head has the form whose grammar covers it completely. A head that both grammars cover has the form of the other heads of the document. When the other heads do not settle the form, such a head has the form of most of them, or else the marked form, and the decoder charges `history.object-head-form-assumed`.

A marked head is `<lead> [<marker>] <slot>*`. The bits of the lead state which slots the head stores. The slots stand in this order:

| Lead bit | Slot | Value |
|---|---|---|
| `01` | field | one field token of §7.3.2 |
| `02` | class | the runtime class number |
| `04` | persistent identity | the persistent identity of the object |
| `08` | link | an entity |
| `10` | owner | the entity that owns the object |
| `40` | root | the root entity that contains the object |

A lead with bit `04` and without the bits `01` and `02` stores one marker byte before its slots. The marker takes the place of bit `04`:

| Marker | Slots before the link |
|---|---|
| `00` | persistent identity |
| `01` | class |

A class-lead head is `<lead> [FD <class>] <slot>* <root>`. The high four bits of the lead are the runtime class number. When they are zero, `FD` and the class slot follow the lead. The low four bits state the slots before the root, in this order:

| Lead bit | Slot |
|---|---|
| `01` | persistent identity |
| `02` | link |
| `04` | owner |

Lead bit `08` is zero. The root is always stored, and `FE` in its place states that there is none.

Each slot other than the field is `[<prefix>] <token>`. The token is one identity token, or the null handle `80 FF FF FF FF`, which names no entity. The prefix is `E5 <length:u32le> <bytes[length]>` or `F6 <bytes[16]>`. A prefixed token names an entity outside the graph, and a prefixed owner or root assigns no role. An owner identity of zero assigns no owner and no root. A lead of a marked head has the bits `20` and `80` zero. A head that neither grammar covers completely assigns no role; preserve its bytes.

The class name of an object is the compact class of its paired entity (§7.3.2). The runtime class number is not a catalog ordinal and does not select a class name. In a separator-form head, whose marker is `01`, the paired entity definition ends with `03 <runtime_class>`.

The fixed bytes in the inline production are structural and the complete inline body is preserved. The first reference selects the entity that owns the current record; the middle reference selects an anchor field in the same graph's entity-identity namespace; the optional last reference selects a value-bearing field in that namespace. A field's selected target retains its own roles. Numeric equality with a catalog ordinal does not change a field reference's namespace.

The schema tuple has two selectors between matching `82` count atoms. A short tail `81 06` declares one more incidence, the anchor. An extended tail `82 <value_field_ref> 06` declares two, the anchor and value field. `10` discriminates this complete production, `FE` separates it from the owner, and `06` closes it. A fixed `81` or `82` in these count positions is separate from a reference token.

The wide schema tuple is twelve bytes: opening count at offset zero, outer selector marker `32` at offset one, outer selector `u32le` at offset two, field selector marker `32` at offset six, field selector `u32le` at offset seven, and closing count at offset eleven. Its two complete words are wide fields of §7.3.2. The paired inline entity body repeats the outer and field selectors after its identity and places the field and member selectors before that identity. The assigned path is `BrpLocation → CATEarlySpecBrpLocation → data`. Only the complete matching chain and these three resolved catalog entries assign its ordered outer-object, field-storage, and member roles. The member selector is stored independently; adjacency of catalog ordinals does not select it. The compact `F2 F0` and `69 6A` tuples are exact two-token productions without a token-to-name mapping. An anchor can select a compact lead-`12` or lead-`52` field with a design-object incidence. A node of a record tree (§7.7) has an inline body of another form.

A graph with the exact preceding entity-table boundary and equal entity/object cardinality also admits a nonempty childless `7C09` body as opaque; preserve the complete body, assign its first byte as the lead, and assign no head roles or payload fields. Without that paired population, a childless record must consume the complete inline production above. A `7C08`, `7C0B`, or `7C02` candidate contained by another complete root extent is payload data, not an independent graph, value block, or catalog. A nested payload begins at the unique `7C0A` frame whose stored total length lands exactly on the enclosing `7C09` end and ends with an unconsumed `FE+` terminator run. Preserve every terminator in the final run. An interior `FE` is an ordinary atom and does not end the payload. Literal `7C0A` bytes in the variable head do not delimit the payload, and multiple length-closing candidates invalidate the graph. It is the **feature/object-ownership layer**, not the expanded face→loop→coedge table or the port→vertex collapse. A generic `7C0A` atom is `80..D0 → byte−80` or `D1..E4 <byte> → (prefix−D1)·256+byte+1`. A paged prefix without its low byte remains a literal. Atoms also have the raw form `0x51..0x7F` and the escaped form `0x80 <value:u32le>`. The escaped form is assigned only when its four-byte value leaves the payload's final `FE`; otherwise `0x80` is the compact atom zero. The field selector `32 <ordinal:u32le>` and the escaped identity after an `81` byte are fixed-width under the same final-terminator boundary; their four value bytes are not independent atoms. `E5 <length:u32le> <bytes[length]>` is a blob only when its declared extent leaves at least one final `FE`. An extent landing at the payload end consumes the required terminator and invalidates the graph; an extent beyond the payload boundary leaves `E5` as an atom. Assigned E5 blobs inside `7C0A` are templated descriptor records (≈59 or 46 bytes), not NURBS payloads. The class30 pair records and `76 ac 7f`-delimited handle table are coedge/half-edge sub-tables, not the port→vertex relation.

All `7C09` records in one graph carrying the same `owner_ref` are fields of one serialized design object. Design objects are ordered by the byte offset of their first field in the graph; each retains that first-field offset and its zero-based position in this order. Preserve each group's field source order and class-specific storage forms. A `storage_ref` equal to an identity in the paired entity table selects that exact positionally paired field and its design object when the selected field has an owner. A storage identity absent from the entity table remains unresolved. Preserve the distinct resolved field-class entries and names in first field order as the object's field vocabulary. When `owner_ref` equals an identity in the paired entity table, it selects the positionally paired `7C09` record. The design object grouping that contains this selected record is the object's structural owner; a selected record contained by its own group contributes no owner link. Use the selected record's second decoded head token to determine both the design-object owner class and owner storage. If that token is the separator `01`, use that record's resolved class entry and name for the owner class when they resolve, and retain its `storage_ref` as owner storage when present. Otherwise, leave the design object's owner class and owner storage unset. In either case, preserve the selected record as `owner_record` and retain its own resolved class on that field record when available. Preserve the group's ordered, distinct field-class vocabulary separately. An unresolved owner identity does not invalidate the field group. A schema class name labels its field record and is not by itself a neutral feature operation. Feature transfer uses modeling graph scope. When outer container declarations are present, only the unique object graph physically contained by the declared `CATPrtCont` stream is eligible; if the declarations do not identify exactly one such graph, no graph is eligible. When outer declarations are absent, there is no container-based graph restriction. When a transferred feature's design object has an `owner_design_object`, follow its owner-design-object links until the first transferred feature, a missing link, or a cycle. Set that first feature as the child's `parent` only when it differs from the child and has an earlier ordinal; a missing link or cycle before a transferred feature, a same-or-later first feature, or a resulting cycle among parent links leaves the affected parent unset. A payload-reference occurrence in a transferred feature's field establishes one structural dependency when its resolved target design object follows `owner_design_object` links to the first transferred feature, and that feature differs from the source feature and has an earlier ordinal. Preserve the first qualifying relation occurrence order and retain each target feature once. Storage selectors, unresolved targets, missing or cyclic owner-chain paths before a transferred feature, self-links, and same-or-later targets do not establish dependencies. This dependency is structural and does not assign an operation role.

A compact entity definition that selects `PRTSketch` and then `Sketch` establishes one sketch instance. In a catalog that opens with `catalogManager`, a record of the class `Sketch` whose `AbsoluteAxis` field selects a `SketchSupport` or an `AbsoluteAxis` record is also a sketch instance: the early form. A `Sketch` or `PRTSketch` field class alone does not establish one. When the sketch record has a nonblank `MMAlias` text property, that text is the sketch's name. The sketch's native record and history ordinal are the entity's design object and that object's first-field offset; when the graph holds no design object for the entity, they are the paired object record and the entity's offset. The paired object record's payload is a run of the fields of §7.3.2, and the sketch's roster is the list of its one `_FtrList` field. The first two members of the roster are the `SolveManager` and the `SketchSupport`. The entity identity of that `SolveManager` is one greater than the identity of the sketch. Another list field can stand before the roster. The roster is the set of records whose object head names the sketch as their owner. References in other fields do not establish membership.

A sketch record selects its `SketchSupport` record with the field `AbsoluteAxis`. In the early form this record can have the class `AbsoluteAxis`. The property `DataBloc` (§7.3.3) of the support is nine reals: the horizontal axis H, the vertical axis V, and the origin O. H and V are orthogonal unit vectors, and O is in millimetres. Model coordinates satisfy `P = O + u H + v V`; the normal is `H × V`. A sketch whose `AbsoluteAxis` selects no such record has no placement.

A keyed definition suffix is `80 <key:u32le> 80 <word:u32le> (80 <word:u32le> | 81 | 82) 03 <runtime_class>`. An `Open_body` roster and a Fill `Boundary` field carry `(entity,key)` pairs. The entity selects a unique paired record in the same graph; its definition key must equal the stored key. The Fill and its selected sketch have the same owner, and the owner's roster contains both keyed members.

The scalars of an admitted roster member are the reals of its property `DataBloc` (§7.3.3). Each scalar is finite. The class of the member assigns the scalars. The early form names these classes without `2D`: `Point`, `Line`, `Circle`, and `Ellipse`.

| Class | Count | Scalars |
|---|---|---|
| `2DPoint`, `2DCstPoint` | 2 | local coordinates `(u,v)` |
| `2DLine` | 7 | local origin `(u,v)`, unit direction `(du,dv)`, bounds `(t0,t1)`, sense |
| `2DCircle` | 7 | local center `(u,v)`, rotation, positive radius, bounds `(t0,t1)`, sense |
| `2DEllipse` | 8 | local center `(u,v)`, rotation, first radius, second radius, bounds `(t0,t1)`, sense |
| `2DPolyline` | `2n + 5` | vertex count `n`, closure, `n` vertices `(u,v)`, bounds `(t0,t1)`, sense |
| `2DSplineCurve` | 3 | bounds `(t0,t1)`, sense |

The sense is one or negative one. The fields `StartPoint` and `EndPoint` of a curve (including a projected line) select point records whose coordinates agree with the curve evaluated at its bounds within the document linear tolerance. The field `Center` of a circle, arc, or ellipse selects the point record at its center within that tolerance. A selected point that is a transferred element of the sketch holds the start, end, or center defining role of the place where it lies within that tolerance. Where sense negative one exchanges the ends of an arc, `StartPoint` lies at its end and `EndPoint` at its start. A target that is the sketch origin, disagrees in position, or is an unread point carries no defining role.

- A line endpoint is the origin plus the bound times the direction. The bounds are not equal. The line starts at the first bound and ends at the second for each sense. Sense negative one goes with decreasing bounds, so it does not exchange the endpoints.
- A circle point is the center plus the radius times `(cos(t+rotation), sin(t+rotation))`. An ellipse point is the center plus the first radius times `cos t` along the direction at the rotation angle, plus the second radius times `sin t` along that direction turned a quarter counterclockwise. Either radius of an ellipse can be the larger one. Equal bounds and a span of one full turn give the full curve. Another span of at most one turn gives an arc: sense one takes it from the first bound to the second, and negative one from the second bound to the first.
- A polyline parameter is the vertex index. Closure one returns the polyline to its first vertex, and closure zero ends it at its last vertex. The bounds are zero and the number of segments. Sense negative one traverses the vertices from last to first. The curve is a degree-one spline.
- A spline passes through its control points. The `_FtrList` list of the spline's object payload (§7.3.2) selects their `2DCstPoint` records in parameter order. The parameter is the sum of the chord lengths between consecutive control points. The spline owns them, so the sketch roster does not hold them; they are points of the spline's sketch.

A roster member with the scalars of its class transfers one sketch entity in sketch coordinates. A spline whose bounds are zero and the total chord length transfers as a native form, and its control points are its ordered fit points. The conditions at its ends, which select the curve between the control points, stay unread. The entity states no curve, and the decoder reports `design.sketch-spline-conditions-unread` (DI-20). A spline with other bounds stays native, and its control points transfer. Another number of scalars, a property `DataBloc` without a reading, or an invalid bound, radius, direction, or sense leaves the member native. A member without the property stores no geometry. A member that stays native is unread, and the sketch reports `design.sketch-entities-unread`. Every other `2D` class except `2DAxis` stays native. In the early form, each roster member that is no `SolveManager`, support, constraint, selection record, or set of projected elements is an element. The property `MngFlgs` (§7.3.3) of a roster curve is a run of octets, and its first octet marks the curve. Bit `02` is construction. On a line without bit `02`, bit `01` is a rotation axis, and an axis is also construction. Bits `08` and `40` also occur on curves that belong to a profile. Any other bit on a curve without bit `01` or bit `02` (such as bit `10`, which occurs on projected curves that generate no face) has no settled meaning (DI-20). A curve without the property has no mark. A line selected by the sketch's `CurrentCenterLine` field is also marked as a centerline and as construction regardless of `MngFlgs`. A `PRTSketch` stores no loop list. The curves of a profile are the curves with neither construction nor centerline mark, except that a curve whose mark is not settled stays unread. The mark of a point stays unread (DI-20).

A roster member can be a set of elements that the sketch computes from model geometry. The class of the set gives the operation:

| Class of the set | Operation |
|---|---|
| `ProjectedGeomSet`, `Projected3DGeometrySet`, `R6ProjectedGeometrySet`, `R7ProjectedGeometrySet`, `R21ProjectedGeometrySet` | projection onto the sketch plane |
| `IntersectedGeomSet`, `Intersected3DGeometrySet`, `R6IntersectedGeometrySet`, `R7IntersectedGeometrySet`, `R21IntersectedGeometrySet` | intersection with the sketch plane |
| `SilhouetteGeomSet`, `R6SilhouetteGeometrySet` | silhouette of a face, projected onto the sketch plane |
| `Offset`, `OffsetGeometrySet` | offset of a projection |

The field `ImportedGeometry` of the set selects the source: a selection record of a face or an edge (§7.7), a plane, a point, or a sketch. Its `_FtrList` list holds the elements, of the classes `ImportedGeometry`, `Imported3DGeometry`, `R7Imported3DGeometry`, and `Imported3DArc`; it can also hold the source. The property `DataBloc` of an element has the scalars of the table above, and the integer property `DataType` names the row:

| `DataType` | Curve |
|---|---|
| 1 | point |
| 2 | line |
| 20 | circle |
| 21 | ellipse |

An element of an unbounded source can have the bounds `-1000000` and `1000000` mm. `MngFlgs` marks an element as it marks a roster curve, and the elements without a mark belong to the profile. An element transfers as a derived sketch entity with its operation, its source, its stored curve, and, where the set holds several elements, its place in the list. The value that gives the distance of an offset has no reading of its sign, so the operation of an offset stays native. An element of another `DataType` has no curve. It transfers with its source, and it does not transfer where the source has no reading either. A constraint of type 32, and a constraint of type 34 with a point, relate such an element where it transfers. The sketch reports `design.sketch-entities-unread` for an offset, for a source or a curve without a reading, and for a set with a source and no element.

One axis-aligned form of the `DataBloc` property uses only `E7` and `E8` scalar controls. Its complete token production is `82 86 E8 E0 07 37 8A 81 <H[3]> <V[3]> <O[3]> FE`. The nine components start at program offset eight; the terminator is at offset seventeen. They encode the horizontal axis, vertical axis, and origin, in that order.


The `ftype` field of a compact `ConstraintDYS` object payload holds a stored identity (§7.3.4) that names the constraint type. An entity name is the number of the constraint type. A prefixed name (§7.3.4) of document `09 DC 64 11 00 00 01 1E 35 DC 47 A1 00 00 00 01` with prefix `09 DC 64 11 00 00 01 1E 35 DC 47 A9` stores a number that is three greater than the constraint type number. The two forms state the same relation with the same operands. A prefixed name of document `09 DC 64 11 00 00 01 1E 35 DC 47 A1 00 00 00 01` with prefix `AC 96 17 E5 00 00 00 DB 38 3B E9 D3` and number `20` states an un-doubled radial distance between a sketch centerline (`MngFlgs` bit `01` or `CurrentCenterLine`) and a parallel line or a point. Where exactly one of the two operands is a centerline and the stored `values` length equals the distance within the document linear tolerance, it transfers as an aligned `Distance` with `doubled` set to `false`. A prefixed name of any other document, prefix, or number stays unread.

The payload is a run of the tagged segments of §7.3.2. The blob is the descriptor of the entity token that is the value of the `ftype` field. The catalog entry of a segment's field names the operand role. The stored order of the fields is not fixed, so a field is selected by its name and not by its position:

| Field | Value | Role |
|---|---|---|
| `ftype` | persistent identity | the stored identity (46 bytes for an entity name, 59 bytes for a prefixed name) |
| `elts` | list | the ordered operands |
| `values` | list of one entity | the value record of a dimension |

The entity of each list item is one integer token of §7.3.2. A compact or paged atom is thus one greater than the entity identity it selects, and an escaped token stores the entity identity. A persistent identity of `81` in a list is null. That byte belongs to its item and does not separate two items. A payload that the walk does not complete, a repeated one of the three fields, or a `values` list of more than one entity leaves the constraint native.

A compact sketch owns the `ConstraintDYS` records that its roster holds. A record that more than one roster holds stays native. An operand is a transferred point, line, circle, arc, or ellipse of that roster or of a set of projected elements in it, a projected element without a curve, or a sketch axis. The support record of the roster lists the axis records of the sketch in its `_FtrList` field: `2DAxis_Origin` is the sketch origin, `2DAxis_HDirection` is the horizontal axis, and `2DAxis_VDirection` is the vertical axis. The early form names them `Origin`, `HDirection`, and `VDirection`. An axis record that this list does not hold is not an operand of the sketch. In the table, the origin is a point and an axis is a line. Where the type has two different operand classes, they occur in either order, except where the table states an order:

| Type | Operands | Relation |
|---|---|---|
| 32 | one point, line, circle, arc, ellipse, axis, or projected element without a curve, without a value | fixed (assumed; reports `design.sketch-fixed-assumed`) |
| 33 | two points, two lines, or a point and a line | aligned distance equal to the value |
| 33 | a circle and a point, line, or circle, where the value is their shortest distance | aligned distance equal to the value |
| 33 | point, point, line | distance of the two points along the line, equal to the value |
| 34 | a point and a point, line, circle, ellipse, or projected element without a curve | coincident |
| 34 | two lines | collinear |
| 34 | two circles | concentric and equal (two constraints, the second keyed with `/equal`) |
| 35 | two circles | concentric |
| 35 | a point and a circle or ellipse | the point is the center of the curve where it lies there and `Center` gives no other point; otherwise coincident with the curve's center (the standing `Center` point, the sketch origin when `Center` names it, or a minted `:center` point when no point stands there) |
| 36 | two circles, a circle and a line, or an ellipse and a line | tangent |
| 37 | line | aligned distance between the line's ends equal to the value (using standing `StartPoint` and `EndPoint` points, or minted `:start` and `:end` points where none stand) |
| 37 | a line, then the horizontal or the vertical axis | distance of the ends of the line along the axis, equal to the value |
| 38 | two lines | angle equal to the value |
| 40 | two lines | parallel |
| 42 | two lines | perpendicular |
| 44 | circle | radius equal to the value |
| 45 | two points, two lines, or two circles, then a line | the first two operands are symmetric about the last operand |
| 46 | two points or two lines, then a point | the last operand is at equal distances from the first two operands |
| 49 | a line and the horizontal axis | horizontal |
| 50 | a line and the vertical axis | vertical |
| 51 | a point and a line | the point is the midpoint of the line |
| 52 | ellipse | second radius equal to the value (major when `r0 < r1`, minor otherwise) |
| 53 | ellipse | first radius equal to the value (minor when `r0 < r1`, major otherwise) |

The value is the finite suffix evaluation of the record that `values` selects. It is in millimetres, and in degrees for type 38. An angle transfers in radians. For every transferred dimensional relation (distances including line lengths, angles, and radii), when that value record transfers as a parameter in the same scope with the matching quantity kind and canonical value, the dimension binds that parameter instead of repeating a literal. The integer property `mode_integer` on a `ConstraintDYS` record is `1` for a driving dimension (whose value is stored directly or computed by a formula) and `2` for a driven reference dimension (whose value the constraint computes); when `mode_integer` is `2` and the bound parameter holds a literal expression, the parameter transfers as driven. A dimension without its value evaluation stays native. Type 32 has one operand and no value; a point has only a position, so the decoder assumes type 32 holds its operand in place and reports `design.sketch-fixed-assumed` until a second record confirms it (DI-22). A type 34 constraint of two circles transfers as two relations: the circles are concentric, and they are equal (the second keyed with `/equal`). On a type 35 constraint of a point and a circle or ellipse, where `Center` names the sketch origin the point is coincident with the origin; where `Center` gives a standing point, another point is coincident with it; otherwise a point that lies at the center within the document linear tolerance holds the center role (with no coincidence stated and no minted point), and where no point stands there the decoder mints `:center` and states coincidence with it. A type 37 constraint transfers as the distance of the two ends of its line, aligned or along the horizontal or vertical axis when that axis follows the line. An end is the point that holds the start or the end role of the line; where the sketch stores no such point, the decoder adds it. On a type 38 angle, integer attribute records selected by `CstAttr_Orientation` and `CstAttr_Side` with values in `0..=2` state the directed sector: `second_reversed` is true when `CstAttr_Orientation` is `2`, and `clockwise` is true when `CstAttr_Side` is `2`. Because the attributes refer to each line's `DataBloc` unit direction while the model measures a line from start to end, `second_reversed` is inverted when exactly one of the two lines has sense negative one (an axis operand has sense one). On a type 33 distance with a circular operand, `CstAttr_Crv1Param` and `CstAttr_Crv2Param` hold the curve parameter of the point on the circle that the dimension measures. This point can be on the near side or on the far side of the circle. The neutral aligned distance is the shortest distance. The decoder compares the value with the shortest distance of the complete circles and unbounded lines, and the distance transfers where the two agree within the document linear tolerance. A distance to the far side stays native. A midpoint constraint with a sketch axis operand stays native. Any other compact `ConstraintDYS` type, operand list, or untransferred operand stays native, and the sketch reports `design.sketch-constraints-unstated` (DI-22).

A value record is a record whose compact class is `LENGTH`, `ANGLE`, `Real`, or `Integer`. A record of another class, such as `Radius` or `Depth`, is a value record of the kind that the class field of its suffix value names. A `LENGTH` is in millimetres. An `ANGLE` is in degrees in every feature, and it transfers in radians. A `Real` and an `Integer` have no unit. `E6` carries the finite binary64 magnitude, `E7` is one, and `E8` is zero.

A feature owns each value record that its fields select, and each value record that its operand records select (§7.3.3). An operand record that selects another operand record passes its values on. The first feature in list order that reaches a value owns it. A value that no feature reaches is a member of the first feature on its owner chain. A sketch or a plane that a listed feature owns is a feature on that chain, also when the tree does not list it. The chain follows the head owner of each object, starting at the value, through nested objects such as a constraint, a direction, or a point. A value whose chain reaches the root before a feature is no member. The member's name is the catalog entry of its compact second field. A repeated name keeps the first spelling, and each later member takes that spelling, `#`, and the smallest decimal absent from the collection's names. Position is the feature-owned ordinal above.

An exact separator-form owner declaration with class name `GSMPlaneAngle` or `GSMPlaneOffset` transfers one unresolved constructed-reference-plane family node. Where the structural owner is a `GSMPlane`, the declaration is the definition record of that plane, and the node is the `GSMPlane`. The complete declaration requires the matching class entry, owner entity, and structural owner. The family assignment does not assign the support plane, angle, signed offset, normal, in-plane frame, or construction dependencies. Separator-form owner declarations retain structural ownership and class identity. The labels `Prism_EndLimit_Length`, `Prism_ThickThin1`, `Prism_ThickThin2`, `Revol_ThickThin1`, `Sweep_ThickThin1`, `EdgeFillet`, and `CircPattern_RadialNumber` name schema groups. Their structurally owned fields, values, and relations retain their native identities. The length, angle, and real values of one feature instance are the suffix evaluations of its direct parameter collection.

A design object with at least two fields forms a parallel reference table when every field payload begins with one complete list of at least two references, every list has the same declared and actual cardinality, every field ends with its payload terminator, and only compact atoms occur between the list and terminator. The fields are table columns in source order. Each column retains its source field, the list tag's payload-relative byte offset, and its exact field class when the source-schema ordinal resolves. List items having the same zero-based ordinal form one row. The row position is the item ordinal. Each cell retains its payload-relative byte offset, target entity identity, and the selected field, exact field class, and design object when that identity resolves. A row matches one design object only when every column has an exact class, every cell resolves to a distinct field with that same class, and every selected field belongs to that design object. Mixed owners, an unresolved column or cell class, an unresolved field, repeated selected fields, or a class mismatch prevents a match. This structural match does not establish schema membership, a feature instance, or semantic operand roles.

A `7C0A` payload is a run of the fields of §7.3.2 before its final `FE` run. Selectors, identity tokens, and `81` bytes alternate in that run, and an `81` byte in it is a zero token: the opener of a list, or the zero persistent identity of a list item. When an entity token directly follows the `81` byte, the decoder retains one reference to that entity, with the payload offset of the `81` byte. When the next token is a field selector or the final `FE` run, the `81` byte opens no entity and is a null reference. The zero persistent identity of the last item of a list is such a byte, and so is the zero identity of an entity token before a field.

An object list is `3B <count> [81 (<entity> <persistent-id>){count - 1}]`. Every count, entity, and persistent identity is an identity token (§7.3.2), whose generic atom value is one greater in compact and paged forms. The count atom is thus one greater than the number of members, and a list of no members is `3B 81` alone. A nonempty list can store a nonzero selector below its member count in place of `81` when the payload fields close to the final `FE` run; the decoder reads its members and reports `history.object-list-opener-assumed`. The persistent identity zero is the byte `81`: a list whose members have no persistent identity is a run of `81`-tagged entity references that a final `81` closes, and the field after that `81` is outside the list. A list whose final member has a nonzero persistent identity ends with that identity instead of `81`. When the final member has an entity and no persistent-identity token follows it, the list keeps the member, ends after the entity, and charges `history.object-list-end-assumed`. A `3B` without a count token, or with a nonzero member count and no accepted opener selector after it, is an ordinary atom. Preserve each nonzero persistent identity with its payload offset. A list with fewer entities than its count declares contributes no reference links. A payload terminator cannot satisfy a list item. A null reference contributes no link; an identity that the entity table does not hold remains unresolved. A decoded reference retains whether it is a standalone field or a list item; a list-item reference retains the list tag offset and its zero-based position among the members of that list. Preserve every stored identity in payload order and link each resolved identity to its positionally paired field record. When the selected record has an owner, preserve the corresponding design-object link on the reference. Every resolved outbound occurrence from a design-object field retains its source field, source field class, structural source, stored target identity, exact target field, target field class, and optional target design object. This includes occurrences within one design object. A head root occurrence precedes that field's payload occurrences; payload occurrences retain their payload offset and reference container in payload order. Repeated occurrences are distinct. A field class is absent from the relation when its record has no compact class. These links form a general cyclic object graph; their order does not imply construction order or regeneration dependency.

The following `7C02` schema catalog stores UTF-8 strings. The file states no other code page, so a stored name has exactly the characters of its UTF-8 string, also when the saving application took them from the bytes of another code page. A nonzero first byte is the inclusive one-byte-header-plus-string length. A zero first byte selects a following `u32le` string-byte length after the five-byte header. It either immediately follows the `7C08` graph or follows the graph's intervening `7C0B` value block. A value block whose payload holds more than the null tokens `81` and `FE` and that has no readable catalog after it has no reading for its keys, and the decoder charges `source.value-block-catalog-unread`. Preserve the graph's exact catalog link and the catalog's framing offset. String values may contain line feeds and non-ASCII unit symbols.

#### 7.3.1 Geometric tolerance records

A tolerance-family entity has an inline body `03 <schema0> <schema1> EA <entity_id:u32le> <declarations>`. Schemas use the compact form `34..FF`, which selects ordinal `byte − 0x34`, or the fixed form `32 <ordinal+1:u32le>`. The catalog entry of `schema1` is the entity type: `CATTPSToleranceWithDRF`, `CATTPSToleranceWithoutDRF`, `CATTPSReferenceFrame`, `CATTPSDatum`, `CATMmrTTRS`, or `CATMmrRGE`.

The entity's paired object record has the inline field body `<owner> <field_count:identity> <field>{field_count}`, where `owner` is `10 <identity>` or, for no owner, `00`. A field is `<schema0> <schema1> <references> <parameters> <roles:u8>`. Each group is `<0x81+count:u8>` followed by `count` items. An item is `FE` for a null slot, `E5 <length:u32le> <bytes[length]> 81` for an opaque slot, or one identity. `roles` is `0`, `2`, `4`, or `6`; bit `2` admits a nonempty reference group and bit `4` admits a nonempty parameter group. The field count equals the number of fields, and the selected schema pair names exactly one field. The named fields are `TolBloc`/`CATTPSToleranceData`, `TolWiDRF`/`CATTPSToleranceWiDRFData`, `FrameBloc`/`CATTPSFrameData`, `LabelBloc`/`CATTPSCkeData`, `TTRSBloc`/`CATTPSTTRSData`, `AnnotBloc`/`CATTPSAnnotDataUpgrade01`, `UnitBasisBloc`/`CATTPSTolUnitBasisData`, `ShiftedProfBloc`/`CATTPSShiftedProfData`, `TolWithDRFProjExtBloc`/`CATTPSDatumProjectedModifierData`, `Components`/`RGESpecObject`, and `AgregatedGeom`/`RGEComponent`.

A scalar declaration for a selected field is `<schema0> <schema1> <0x81+n> <identity>{n} 81 81 <0x81+a> <identity>{a} 81 81 <02|12> D5 00 82 82 <key>`, where the schema pair equals the field's pair and `key` is `81` for no key or `80 <key:u32le>`. The declaration ends the body or precedes the schema pair of the field that follows the selected field in the field body.

Read the declarations as a token walk that starts at the byte after the entity identity. At each token start, `8E <c:E8..EF> 84` opens a paged operand of `3 + (c − E7)` bytes. Every other token start is a declaration candidate, and the token then has one of these widths: the width of a schema pair that names a field of the paired object record; `5` for `32 <u32le>` and `80 <u32le>`; `9` for `E6 <f64le>`; `5 + length` for `E5 <length:u32le> <bytes[length]>`; `18` for `FE F6 <payload[16]>`; `2` for a paged atom `D1..E4 <low>`; and `1` for every other byte. A schema pair that names a field takes its pair width even when its first byte also begins one of the other tokens. The walk tests each candidate before it advances by that token's width, so a candidate that begins inside an earlier completed candidate is still tested. The declaration of a field is the unique token-aligned candidate that completes. A token or paged operand that extends past the end of the body leaves the body with no declaration, and so does a second completed candidate.

A `TolBloc` declaration has five scalars. Its first scalar and the entity type give the characteristic:

| Entity type | First scalar | Characteristic |
| --- | --- | --- |
| `CATTPSToleranceWithDRF` | `0` | angularity |
| `CATTPSToleranceWithDRF` | `3`, `5`, `27` | perpendicularity |
| `CATTPSToleranceWithDRF` | `6` | parallelism |
| `CATTPSToleranceWithDRF` | `9`, `11`, `12`, `13`, `29` | position |
| `CATTPSToleranceWithDRF` | `14` | concentricity |
| `CATTPSToleranceWithDRF` | `19` | line profile |
| `CATTPSToleranceWithDRF` | `21`, `22` | surface profile |
| `CATTPSToleranceWithDRF` | `23` | circular runout |
| `CATTPSToleranceWithDRF` | `25` | total runout |
| `CATTPSToleranceWithoutDRF` | `0` | straightness |
| `CATTPSToleranceWithoutDRF` | `6` | flatness |
| `CATTPSToleranceWithoutDRF` | `9` | roundness |
| `CATTPSToleranceWithoutDRF` | `11` | cylindricity |
| `CATTPSToleranceWithoutDRF` | `16` | surface profile |

A tolerance with another first scalar stays native (DI-28).

The high byte of the third scalar gives the material condition: `0` and `8` none, `9` maximum material, and `10` least material. The fourth scalar is `0` for a tolerance in the free state and `1` for one that is not. The last scalar of a `TolWiDRF` declaration is `1` for a tangent plane tolerance and `0` for another one.

The `TolBloc` parameter group holds a `TolNumValue` magnitude and a `TolTabValue` tabulation. A parameter entity has lead `2`, a definition prefix of two lead bytes (`00`/`10` then `00`, `04`, `08`, or `0C`; or `01 04`; or `08 08`) and two selectors that name the value type (`LENGTH` for a magnitude, `String` for a tabulation or label) and the role, and a paired object frame `14 01 <class:compact> <owner:identity> 7C 0A 07 00 00 00 FE` whose owner is the tolerance entity. Its definition suffix ends with `03 <class:compact>` exactly once. When the declaration stores a key, the magnitude or exactly one entity of the reference group carries it. A parameter entity carries a key where its definition suffix holds `80 <key:u32le> 80 <u32le> (81 | 82)` or `80 <key:u32le> 80 <u32le> 80 <u32le>` immediately before that ending, exactly once. An inline entity, such as a `CATMmrTTRS`, carries a key where its body continues `EA <entity_id:u32le> 81 80 <key:u32le>`. A tolerance whose key has another carrier stays native.

A magnitude record suffix is `<atom>{3} <schema=LENGTH> <value> 81 <trailer>`, with `trailer` in `92`, `93`, `9A`, `9B`, and `DB`. `E6 <bits:u64le>` is a finite length in millimetres. An unset magnitude, `E7`, is `1` mm, and the control `E8` is `0` mm. A tolerance whose magnitude has another value form, or a negative value, transfers without a magnitude. A tabulation has the value payload `FE` and the suffix `<atom>{3} <schema=String> <37 | 32 <entry:u32le>> 81 <trailer>`.

A `TolWiDRF` field selects the datum frame with a one-item reference group naming a `CATTPSReferenceFrame` entity. The frame's `FrameBloc` references are distinct `CATTPSDatum` entities in precedence order, and its parameter group is empty. Its declaration has one scalar fewer than the datum count. Scalar `i` relates datums `i` and `i+1`: `1` starts the next precedence and `2` places both in one common compartment. Each datum's `LabelBloc` has one parameter, a `Label` `String` entity whose suffix is `84 93 82 <schema=String> <label-entry> 81 <trailer>`. The label is the nonblank catalog entry. A `CATTPSToleranceWithDRF` whose frame or one of its datums does not read transfers without a datum system and states `unstated: members`.

A `TolWiDRF` declaration has four scalars. Scalar `1` is the number of leading frame datums that a secondary tolerance uses; `0` leaves the secondary values inactive. The `TolWiDRF` parameter group holds a `RefTolNumValue` magnitude and a `RefTolTabValue` tabulation with the productions above, and the secondary takes the characteristic of its owner. The secondary is the lower segment of a composite frame, and the tolerance of the `TolBloc` field is its upper segment. When the `TolWiDRF` declaration stores a key, one member of the field's reference or parameter group carries it, with the key productions of the `TolBloc` field. Every entity member of the field must resolve before the carrier is known. The secondary value transfers in each case. Open item DI-28 records a key that zero or several distinct members carry, or a field with a member that fails to resolve.

**Shape aspects.** A `TTRSBloc` field references the `CATMmrTTRS` roots of a tolerance or datum. Each root is a source shape aspect. Its `Components` field has no parameter and references its members, which are other `CATMmrTTRS` aspects and `CATMmrRGE` components. The `AgregatedGeom` field of a component has no reference, and its one parameter is a selection record. That record is a `FeatureRSUR` or `FeatureFSUR` record, or a `BRepFtrWithContract` record with a `Label` of the same form. The annotation applies to the current faces, edges, or plane that the selections of all components name (§7.7), each one time. A component whose selection names none of these transfers with its own identity as an unresolved target, and the part reports `attributes.pmi-topology-target-unresolved`. A component with an empty `AgregatedGeom` field is a constructed element, such as the axis or the plane between two features. Its `ReferencedGeom` field relates it to other aspects, but they are not its geometry (DI-28).

**Stored lengths.** Three fields of a tolerance store lengths in millimetres. The parameter entities have the productions of the `TolBloc` parameters.

| Field | Content |
| --- | --- |
| `UnitBasisBloc` | The declaration has two scalars. The second one is the shape of the unit basis: `1` a circle, `2` a length, `3` a rectangle. The third and fourth parameters are `UnitBasisLength1` and `UnitBasisLength2`. The first is the length, the diameter, or the first side. The second is the second side of a rectangle and has no use for another shape |
| `ShiftedProfBloc` | The first parameter, `ProfNumValue`, is the displacement of an unequally disposed zone |
| `TolWithDRFProjExtBloc` | The references are `TPSCGExtendedCylinder` records (§7.3.2), one for each projected element. The fields `Length` and `Offset` of each select a `LENGTH` entity: the extent of the projected zone and its distance from the reference plane |

A tolerance also keeps lengths that it does not use, so a stored length alone does not state a unit basis or a displacement. The displayed control frame tells which of them apply.

**Control frame.** The one opaque reference of an `AnnotBloc` field links the annotation to the drawing record that displays it: `11 03 <uid[16]> 07 00 00 00 05 00 09 <entity_id:u32le> 05 "CATIA"`, and then bytes without a known meaning. The entity is a `DftGDT` record of a drawing graph. It has these properties (§7.3.3):

| Property | Content |
| --- | --- |
| `BoxNumber` | the number of boxes of each row, in order. A tolerance has one row, and a composite tolerance has one row for each segment |
| `StringList` | the text of each box, row by row, and then blank texts |
| `UpperText`, `LowerText` | the texts above and below the frame |

The field `IndicatorRows` lists `AnnIndicatorsRow` records, whose fields `Indicators` and `Indication` list the indicators beside the frame. A `DrwLeader` record whose owner is the frame has the property `SymbolTypeTail` only where its tail has a symbol; the value `1` is the all-around circle.

A nonempty text is `{<group>{n}}`. A group is a font table `{\fonttbl{...}}`, a color table `{\colortbl...}`, or a run. A run is `{<format> <content>}`, where the format is a list of the control words `\ql`, `\fs`, `\f`, `\cf`, and `\expnd`, each with an optional number. The content is plain text, in which CR LF `\par` breaks a line, or one symbol `\symb <NAME>`. Underscores can precede `<`, and `__` and a font name can follow `>`.

The first box of a row holds the tolerance, and each other box holds the datums of one precedence:

```text
tolerance := [["S"] DIAMETER] number [unit] modifier*
unit      := "/" (number | DIAMETER number | number "X" number)
modifier  := MAXMATERIAL | LEASTMATERIAL | FREESTATE | TANGENTPLANE | ST
           | PROJTOLZONE number | Unequally number
datums    := label condition* ("-" label condition*)*
condition := MAXMATERIAL | LEASTMATERIAL | FREESTATE
```

`DIAMETER` states a cylindrical or circular zone, and `S` before it a spherical zone. `ST` states a statistical tolerance, `PROJTOLZONE` a projected zone, and `Unequally` an unequally disposed zone.

The box states the form of the tolerance and the modifiers. Every length that transfers is a stored length, never a number of the text. A row has a statement only where all of these conditions hold:

- the frame has one row for each segment of the tolerance, and every token of the row is in the grammar;
- the datum boxes have the labels and the precedences of the datum frame;
- in the first row, the material, free state, and tangent plane modifiers are those of the scalars;
- a stored length exists for each displayed unit, displacement, and projection, the shape of the unit is the stored shape, and all `TPSCGExtendedCylinder` records of the tolerance have one `Length` and a zero `Offset`;
- all numbers of the tolerance box show the stored magnitude and lengths in one unit, either millimetres or inches, with an error below one unit of the last displayed place.

The projection applies to each segment that displays one. The unit basis and the displacement belong to the upper segment. The modifiers of a datum are on its reference in the datum system. The datum systems of two tolerances that share a `CATTPSReferenceFrame` can have different modifiers, so a system with modifiers takes its identity from its tolerance.

The text `SEP REQT` above or below the frame is a separate requirement, and an all-around leader applies to every segment. Another text without a symbol transfers as a note on the tolerances of the frame. A tolerance without a statement transfers without modifiers, zones, and unit. It reports `attributes.pmi-semantics-unresolved`, and so does a tolerance whose frame has a text with a symbol, an indicator, or a leader tail with another value.

#### 7.3.2 Compact record form and feature-tree membership

A nested `7C05` record is in the compact record form when its complete definition prefix is `<lead> <flags> <class> <second>`:

| Field | Offset | Values |
|---|---|---|
| `lead` | 0 | a value below `20` |
| `flags` | 1 | a combination of bits `01`, `04`, and `08`; bit `04` marks a record that waits for an update |
| `class` | 2 | a tag byte, or a wide field `32 <ordinal:u32le>` |
| `second` | after `class` | a tag byte, or a wide field `32 <ordinal:u32le>`; it ends the prefix |

| `class` | `second` | Prefix length |
|---|---|---|
| tag | tag | 4 |
| tag | wide | 8 |
| wide | tag | 8 |
| wide | wide | 12 |

| Field form | Values | Entry the field selects |
|---|---|---|
| tag | `34` through `33 + n`, for a catalog of `n` entries; another value selects no class | zero-based catalog ordinal `tag − 34` |
| wide | `1` through `n`; another value selects no class | one-based catalog ordinal `ordinal` |

A tag byte is never `32`, so the first byte of each field gives its form.

A definition prefix that is not this compact form names its class by its first token. A first byte `34` through `33 + n`, for a catalog of `n` entries, selects zero-based ordinal `byte − 34`. A first token `32 <ordinal:u32le>` whose ordinal is `1` through `n` selects one-based ordinal `ordinal`. Another value selects no class. The bytes after that token are not a second field. A compact lead is below `32`, so the first byte tells the two forms apart. The compact form is recognized from its lead, its flags, and its two field tokens, without a catalog.

The class field names the record's class. The second field selects one entry of the same catalog:

| Class | Entry the second field selects |
|---|---|
| `HybridBody` | `HybridBody` |
| `MechanicalTool` | `MechanicalTool` |
| `GSMTool` | `Open_body` |
| `MechanicalPart` | the part's name |
| `GSMPlane` of a principal plane | `xy-plane`, `yz-plane`, or `zx-plane` |

The display name of a record is the text of its `MMAlias` property (§7.3.3). A record that stores no such property, or a blank text, has the catalog entry of its second field as its name, where that entry differs from the class name and is not the subtype `Open_body` of a `GSMTool`. A transferred feature, body, or geometrical set carries the display name of its record.

Preserve the class tag or wide ordinal, the selected zero-based ordinal, and the selected entry and name. `Open_body` and `Solid` also occur as compact class or subtype entries.

Bit `04` of `flags` states that the record waits for an update. In a `7C07` reference field of type `17` or `1A` (or `paramin` of type `0B`) with state `E8`, marker bit `10` is clear when that input reference is not synchronized and agrees with header bit `04`. A `DataBloc` field of type `07` and a `RelationExpFct.paramout` field of type `0B` do not follow marker bit `10`. Bookkeeping records (`CATCatalogManager`, `DefaultValuesBag`, `MFparameter`, `Formula`, `PartAlgoConfigs`, `ShortBrpLocation`), `MechanicalPart`, `MechanicalPartProperties`, `Solid` records, mass properties, and sketch primitive curves can carry bit `04` on an updated part. Bit `04` on a `PRTSketch` or `Sketch` record sets `Sketch.solve.status` to `Stale`. Bit `04` on a body or set record (`MechanicalTool`, `HybridBody`, `GSMTool`, or `Open_body`), or on a non-suppressed body-producing feature record other than `Solid`, sets the affected `CurrentState.status` to `Stale` without changing the transferred geometry. The decoder emits one `design.state-stale` warning that lists those features, sketches, and bodies or sets without a listed stale feature.

The paired `7C0A` payload of a part root, a body, a geometrical set, or a Boolean feature (`Add`, `Remove`, `Assemble`, `Intersect`) in the compact form is a run of tagged segments:

```text
payload := segment* FE+
segment := <field> value
field   := <tag> | 32 <ordinal:u32le>
value   := list | field-of | entity
list    := <count> <offset:selector> (entity <persistent-id>){count}
field-of := FD entity field
entity  := [05] [descriptor] <identity>
         | 07 <identity> descriptor
         | 09 [descriptor] <identity> field
descriptor := E5 <length:u32le> <bytes[length]>
```

A field is a tag byte or a wide field, and it names a catalog entry under the field-form rule above. Every count, offset, identity, and persistent identity is one identity token of §7.3 that ends before the payload's final byte. The walk tries offset zero (`81`) first. If the payload does not reach the final `FE` run, the walk retries with nonzero offsets below `count` (when `count` is positive) and keeps the retry only when it reaches the final `FE` run.

| Condition | Reading |
|---|---|
| all `count` items are present, and the list ends at the final `FE` run or at the start of a field | `list` |
| `FD`, one entity token, and one field, which end at the final `FE` run or at the start of a field | `field-of`: the field of the record that the entity selects |
| any other value | one `<entity>` token |
| bytes that start no field where a segment starts | the walk stops; the remaining bytes are unsegmented |
| the final `FE` run | the walk is complete |

Preserve each segment's field tag or wide ordinal, payload offset, selected entry and name, and value, and the payload offset where an incomplete walk stops. An entity token selects the same graph's unique paired entity and object record, and the compact class of that record is preserved with it. An entity token with prefix `09` selects the field of that record that follows its identity, and not the record. An entity token with a descriptor names its entity by the stored identity in the descriptor (§7.3.4), also of another document. The number after the descriptor selects no entity of the graph. In a list the token keeps its place. An identity that selects no paired record keeps its value and position. A persistent identity is preserved as stored.

| Class | Record |
|---|---|
| `MechanicalPart` | the part root |
| `MechanicalTool` | a body |
| `HybridBody` | the main body where the root's `MainTool` selects it; a body where its `_FtrList` lists a solid feature or a `Solid` record, or where a Boolean feature selects it as its tool; otherwise a body, an ordered geometrical set, or a geometrical set |
| `GSMTool` | an ordered geometrical set or a geometrical set |
| `UdfFeatureSet` | a group of user-feature records listed in `UdfElts` |

In a catalog that opens with `catalogManager` and stores no `MechanicalPart` entry, the part root is the one record whose complete segment walk has one `_FtrList` list, one `MainTool` entity, and one `_ReferencePlanes` list. Its class entry is the part's stored name.

A solid feature is a record of class `Pad`, `Pocket`, `Shaft`, `Groove`, `Hole`, `Rib`, `Slot`, `Stiffener`, `EdgeFillet`, `TritangentFillet`, `Chamfer`, `Draft`, `Shell`, `Thickness`, `ThickSurface`, `CloseSurface`, `SewSurface`, `Add`, `Remove`, `Assemble`, `Intersect`, `Split`, `RemoveFace`, `Thread`, or `Mirror`. Only a body holds a solid feature.

Each container's `_FtrList` segment lists its members in stored order. A member that is a container is a set nested in the set that lists it. A member list states containment and order. The `_FtrList` of a `GSMMultiSel` lists the results that the feature states, such as one `GSMExtract` for each selected element. A result that no other member list holds is a member of the container that lists the `GSMMultiSel`, right before it. The feature has no operation, and it keeps the list as a native option.

| Stored `_FtrList` | Member list |
|---|---|
| one segment whose value is a list | the list's entities, in stored order |
| no segment, in a complete walk | empty |
| no segment before the walk stops, a single-token value, or a repeated segment | unread |

The part root's other segments are its remaining fields:

| Root field | Value | Selects |
|---|---|---|
| `CurrentFeature` | entity | the in-work object: a member of a body or set, a body, or a set |
| `MainTool` | entity | the main body |
| `_ReferencePlanes` | list | the principal planes |

A set that is itself the in-work object builds each of its members, and no rollback states it. An in-work object that is a member of a set whose kind is unread, or that no stated body or set lists, reports `design.rollback-unread`.

The root's other fields, such as `PartAlgoConfigs`, have the same segment form. The `_ReferencePlanes` list selects the same three `GSMPlane` records as the first three members of the root's `_FtrList`. The list order is the xy plane, the yz plane, and the zx plane. Each of these records states its plane by name: its class is `GSMPlane` and its second name is `xy-plane`, `yz-plane`, or `zx-plane`, or its class is that name. The normal of the xy plane is +z, of the yz plane +x, and of the zx plane +y. A record with one of these definitions transfers as that principal plane.

A Boolean feature's `_FtrList` starts with the result record. The list can end after the result or carry a second member. When that member is a body, it is the Boolean's tool. `ToolList` lists the tool body independently of the result list. In the two-member form it can repeat the second member. The tool body stands outside the set member lists. A Boolean feature that a body lists gives the place of its tool body in the tree. A Boolean feature that a `UdfFeature` expands into a body also holds its tool body when that tool body differs from the body that contains the instance. The decoder states the tool body as a root of the scope and the Boolean feature as its user. A set that no list holds and that no such Boolean feature selects reports `design.sets-unlisted`. `SecondOperand` selects the tool by a `field-of` value that selects the `ResultOUT` field of the tool body. `ToolList` can also list one solid feature, such as a `ThickSurface` or a `CloseSurface`. The tool is then the solid of that feature. All fields that select a body select the same one. A `Remove` can also store a record of class `Boolean` as the second member. A Boolean feature listed by a body targets that body.

A body can store `ResultOUT`. A `field-of` value selects the `ResultOUT` field of the member that produced the body's current solid. A token value selects a `Solid` record. Where the body stores no `ResultOUT`, the current solid is the result of the last member at the rollback that produces a solid: a solid feature, a pattern, a loft, a sheet-metal feature, a `Solid` record, or a `Manifold Solid` record. A member that neither adds material nor changes the body's material is not that result.

Each FBB population of `MainDataStream` lies in one representation span. The `BagRep` ancestor chain of that span names the design entity of the body that owns the population (§3.6). The transferred body of that population is the current result of that body. Where the ancestor chain names no body container, the first feature ancestor under the part owns the population, and the current state of that feature holds the transferred body. An unprefixed leftover point or wire body is not FBB population 0.

A transferred body has the name of the body or the set that its ancestor chain names. Where that record stores no name, the body has the name of the first `Solid` record of the chain that stores one. Where the chain names no body and no set, the body has the name of the first record under the part that stores one. A solid or a sheet that is not an FBB population is in the one body or set that the ancestor chains of the representation spans name, of any class, and has the name and the visibility of that record. Where the scene tree gives no owner for the one solid of a part and displays no other body or set, that solid has the name and the visibility of the body whose current solid it is.

A transferred solid or sheet that is not an FBB population takes the unique `HybridBody` named by the `BagRep` ancestor chains of the representation spans. Where those chains name more than one body container, or name a `MechanicalTool`, a `GSMTool`, or an `Open_body`, that transferred body stays unproduced unless another rule joins it.

The transferred solid of a part with one solid is the current solid of the main body when the scene tree does not name another body. Where the main body holds no solid and one other body has a producing result, that unique solid is the current solid of that body. The decoder states one current state per joined body. An ordered body takes the state at its rollback. An unordered set takes the state at `After` of the producing member. An unordered set with no producing member leaves the transferred body unproduced. A feature that owns a population takes the state at `After` of that feature (CADIR v11 §5.5). A body whose owner the scene tree does not give takes the feature of its result (§7.7). Where an ordered body lists that feature, the transferred body is in the state at the rollback of the ordered body, except for a solid that a later member replaces. The rule of the one solid also applies to such a solid. Where no ordered container lists the feature, the transferred body is in the state at `After` of the feature. A transferred body that this rule does not join stays unproduced. The decoder clears `history.features-unread` only when every spanned body is held.

The compact class of a member names its feature kind. Each class below has the operation family of CADIR v11 §6:

| Family | Classes |
|---|---|
| `Sketch` | `PRTSketch`, `Sketch` |
| `Datum` | `GSMPoint`, `GSMPointBetween`, `GSMPointCenter`, `GSMPointCoord`, `GSMPointOnCurve`, `GSMPointOnPlane`, `GSMPointOnSurface`, `GSMExtremum`, `GSMPlane`, `GSMPlane2Lines`, `GSMPlane3Points`, `GSMPlaneAngle`, `GSMPlaneBetween`, `GSMPlaneEquation`, `GSMPlaneMean`, `GSMPlaneNormal`, `GSMPlaneOffset`, `GSMPlaneOffsetPt`, `GSMPlaneTangent`, `xy-plane`, `yz-plane`, `zx-plane`, `AxisSystem` |
| `Extrude` | `Pad`, `Pocket`, `GSMExtrude`, `CATSmCutOut` |
| `Revolve` | `Shaft`, `Groove`, `GSMRevol` |
| `Sweep`, `ImplicitSweep` | `Rib`, `Slot`, `GSMSweep` |
| `Rib` | `Stiffener` |
| `Loft` | `GSMLoft`, `GSMBlend` |
| `Fillet` | `EdgeFillet`, `TritangentFillet`, `FaceFillet`, `GSMFillet`, `CATSmCorner` |
| `Chamfer` | `Chamfer`, `CATSmChamfer` |
| `Shell` | `Shell` |
| `Draft` | `Draft` |
| `Thicken` | `ThickSurface` |
| `Offset` | `GSMOffset`, `Thickness` |
| `Hole` | `Hole`, `CATSm_Hole3D`, `CATSmHole` |
| `Thread` | `Thread` |
| `Pattern` | `RectPattern`, `CircPattern`, `UserPattern`, `Mirror`, `CATSHM_RectPattern`, `CATSHM_CircPattern`, `CATSHM_Mirror` |
| `TemplateInstance` | `UdfFeature` |
| `Combine` | `Add`, `Remove`, `Assemble`, `Intersect` |
| `Split` | `Split`, `GSMSplit`, `GSMTrim` |
| `DeleteFaces` | `RemoveFace` |
| `Patch` | `GSMFill`, `StFillFeature` |
| `Knit` | `GSMAssemble`, `GSMHealing`, `CloseSurface` |
| `Graft` | `SewSurface` |
| `Extract` | `GSMExtract`, `GSMMultiExtract`, `GSMBoundary`, `GSMNear`, `GSMInverse` |
| `Extend` | `GSMExtrapol` |
| `TransformBodies` | `GSMTranslate`, `GSMRotate`, `GSMSymmetry`, `GSMScaling`, `GSMAxisToAxis` |
| `Curve` | `GSMLine`, `GSMLinePtDir`, `GSMLinePtPt`, `GSMAxisLine`, `GSMHelix`, `GSMSpiral`, `GSMIntersect`, `GSMProject`, `GSMCombine`, `GSMCircle`, `GSMCurve`, `GSMCorner`, `GSMCurvePar`, `GSMConnect`, `GSMCurveSmooth`, `St3DCurveFeature` |
| `Stored` | `Solid`, `GSMBiDim`, `GSMMonoDim`, `GSMZeroDim` |
| `SheetMetal` | `ShePart`, `PredefinedFlange`, `CATSmd_Stamp`, `CATSmd_Extrusion`, `CATSmd_Wall`, `CATSmd_NewWallOnEdge`, `CATSmd_WallOnEdge`, `CATSma_Web`, `CATSmd_Bend`, `CATSm_FlatBend`, `CATSm_Unfold`, `CATSm_Fold`, `CATSm_ExtrudedHolePunch`, `CATSmd_BendExtremity` |

The class of a member states its operation. Each operand that §7.3.3 does not read is an unread selection, and the feature is marked `unstated` (CADIR v11 §5.10). These readings come from the class:

| Classes | Stated by the class |
|---|---|
| `Pad`, `Shaft`, `Rib`, `Stiffener` | the feature adds material: `Join`, or `NewBody` where it is the body's first material |
| `Pocket`, `Groove`, `Slot`, `CATSmCutOut` | the feature removes material: `Cut` |
| `GSMExtrude` | a sheet that is a body of its own |
| `GSMOffset`, `GSMAssemble`, `GSMHealing` | a body of its own |
| `Thickness` | an offset that moves the faces |
| `TritangentFillet` | a full round |
| `RemoveFace` | the neighbouring faces extend to close the gap |
| `CloseSurface` | planar caps close the surface |
| `Split`, `SewSurface` | the feature acts on the body that lists it |
| `Add`, `Remove`, `Assemble`, `Intersect` | the feature acts on the body that lists it, and absorbs its tool |
| `GSMTrim` | the elements trim each other |
| `GSMBoundary` | an extract of the surface's boundary |
| `GSMSpiral` | a helix of the spiral shape |
| `GSMBiDim`, `GSMMonoDim`, `GSMZeroDim` | the geometry of a surface, a curve, or a point with no operand; the feature that made it is not in the file |

A solid feature is a body's first material where the body stores no `ListOfImports` segment, every listed member has its first placement in the body, and each earlier member is a sketch, a datum, a curve, a surface feature other than a loft, or a nested set. A loft counts as material: its class does not tell a solid from a surface. The file stores no Boolean for a solid feature, so a stated `NewBody` is inferred. The classes of the families `Sketch`, `Loft`, `Pattern`, `TemplateInstance`, and `TransformBodies`, the classes `GSMRevol`, `GSMSweep`, `GSMFillet`, `GSMCircle`, `GSMCurve`, `GSMCorner`, `GSMCurvePar`, `GSMConnect`, `GSMCurveSmooth`, and `St3DCurveFeature`, and every `SheetMetal` class except `CATSmd_Wall`, store the form of the operation in their payload. Where that payload is not read the operation is unresolved in its family. A `SheetMetal` class whose fields have no reading states the native kind of its class.

A design object that the decoder admits as a plane or a sketch states one native option, on the datum or on the sketch. `catia:parents` is an ordered selection of the earlier admitted features that its payload relations select, in relation order. A pick names the feature where the container orders it before the holder or is unordered. Elsewhere the pick's native name is the design object.

The root also lists records that hold no operation: `MechanicalPartProperties` (the part's properties), `TTRSSet` and `CATTPSSet` (its annotation sets), `RelationSet` and `ParameterSet` (its relation and parameter sets, §7.3.5), `String` (a parameter), `GSMWSupportSet` (its work-on-support set), and `StDynAnalysisRootNodeFeature` (its analysis root).

A `CATTPSSet` record has an inline body (§7.3) and no compact definition prefix. The inline entity body opens with `03 <name:field> <class:field> EA <identity:u32le>`. The first field selects the name of the record, and the second selects its class. `identity` is the identity of the record itself. A listed member with this body has the class that the second field selects. A body with another opening, with the identity of another record, or with a class field outside the catalog states no class. The set owns the records of its annotations, so a value whose owner chain reaches the set before another feature is a member of the set.

#### 7.3.3 Property tables and feature operands

A `7C07` value payload in the compact form is a table of properties:

```text
payload  := FE* property* FE*
property := <name:field> <identity> type <class:field> value [state] <slot>
type     := E8 <flags:u8> <kind:u8> | E9 <flags:u8> <kind:u8> <layout:u8>
value    := FE | item | <count> 81 item{count}
state    := 88 81 81 81 81 link <count> <real>{count} link
link     := 81 | <negative identity −n> <field>{n}
slot     := FE | <field>
```

`<field>` is a field token of §7.3.2. `<identity>` and `<count>` are identity tokens and `<real>` is a real token of §7.3. The name field names the property, and the class field names the class of its value. `FE` is an unset value. When flags bit `20` is set, the value is the counted list, and the `81` of a list without items is optional. A `state` follows the value when layout bit `01` is set. The kind selects the form of an item:

| Kind | Item |
|---|---|
| `07` | a real token |
| `0A` | octets: with flags bit `20`, the list is `<count> 81 <bytes[count]>`; without it, one identity token |
| `12`, `1D` | a field token, which selects a text |
| `18` | `<identity> (E5 <length:u32le> <bytes[length]> \| E8 01 6F)`: a stored identity (§7.3.4), or an entity without one; in a list, one identity token follows each item |
| other | one identity token; for `1C` it is a signed integer |

`FE` is also an unset item. The properties before a byte that belongs to no property keep their values. A property whose name occurs two times has no value.

A feature selects its operands by the names of the fields of its paired object record (§7.3.2). The order of the fields is not significant. A field that selects one record holds it alone or as the one member of a list. An enumeration record stores its number as an integer suffix value (§7.3).

**Sketch-based features.** A `Pad`, `Pocket`, `Shaft`, or `Groove` selects one record of class `Profile` with `Profile`. A `Rib`, `Slot`, or `Stiffener` selects it with `ExtendedProfile`. Where that `Profile` record holds `ProfileList` as a list of one element, the profile is that element: a sketch, a curve of a sketch, a face, or a curve or surface feature. Extra fields or unread bytes after `ProfileList` do not withhold the profile. A stored `Profile` or `ExtendedProfile` field that gives no profile reports `design.profile-unread` (DI-23). The element of that list and each member of the body's `_FtrList` list have a persistent identity. Where both state a nonzero identity for one sketch and the two differ, the feature takes no pick of that sketch or of its axes: its profile is a native reference to the `Profile` record, a direction, an axis, a path, or a limit that selects the sketch or a part of it is a native reference to the selected record, and the decoder reports both identities as `design.profile-identity-mismatch`. An identity that is zero or absent on one side is not compared. The decoder compares only these two copies: where they agree, it keeps the pick, whatever identity another record states for the sketch. Two features can select the same sketch. A `FeatureWIREREDGE` record is the sketch curve that its `Label` names, in the form that an axis has below. A feature that selects a `PRTSketch` directly uses every outline of that sketch except construction elements and center lines, except where a curve carries an unsettled `MngFlgs` mark (DI-20) or is degenerate or overlaps another curve of the same outline. Where such a sketch holds a curve with an unsettled `MngFlgs` mark, the decoder states the whole sketch and reports `design.profile-marks-unread`. A feature that takes only a part of a sketch's curves selects a `FeatureWIREREDGE` record or a separate selection feature (such as `GSMExtract` or `GSMMultiExtract`) as its `ProfileList` member.

A solid feature whose `Activity` field selects a `Boolean` record with value false and whose `ResultOUT` field is `FD <self> ResultIN` passes its input through and does not contribute its own solid. The decoder states `Feature.suppressed` as true, excludes that feature from `design.state-stale`, and charges `design.suppression-assumed` (DI-23). `NewActivity` does not state suppression, and `ResultOUT` alone without a false `Activity` `Boolean` does not state suppression.

A `Pad` or a `Pocket` selects a limit record with each of `EndLimit` and `StartLimit`, and a direction record with `Direction`. When the direction record's own `Direction` selects the profile of the feature, the feature runs along the normal of the sketch. A direction record whose `Direction` selects a settled plane and carries `Rev` runs along that plane's normal without charging `design.operand-sense-assumed`; another element (a face, an unplaced or assumed plane, or a line) or a direction without `Rev` reports `design.operand-sense-assumed` (DI-4565A). The property `Rev` one reverses the direction. Without `Rev` the sense stays unread. The end limit is measured along the direction, and the start limit is measured against it. A stored length can be negative. Where the sum of the two lengths is negative, the end lies before the start. The feature then transfers with the opposite direction and with both lengths negated, which gives the same two planes and a positive depth. A limit record selects a length with `Length`, an offset with `OffsetFromSurface`, an element with `Init`, and its kind with `Type`:

| `PrismLimitType` | Limit |
|---|---|
| 0, 1 | the stored length |
| 2 | the next face of the body (up to next) |
| 3 | the last material (up to last); the stored length is a result and is not current |
| 4 | the plane that `Init` selects (up to plane) |
| 5 | the surface or plane that `Init` selects (up to surface) |
| 6 | the next face that the cut passes through (up through next); the stored length is a result and is not current |
| other | not read |

The decoder transfers kinds 2 and 6 as next, and for kind 6 also keeps the integer 6 on the feature as `catia:StartLimitType` or `catia:EndLimitType` for the end that stores it. The decoder transfers another kind as its stored number and charges `design.limit-unread`. When a feature has only one of the two limits, or when a limit record has no reading, the other limit transfers and that end is stated as unread, with the same charge.

A `Shaft` or a `Groove` turns from `StartAngle`, against the axis sense, to `EndAngle`. A record without these fields selects limit records with `StartLimit` and `EndLimit`, whose `Length` is an angle for the kinds 0 and 1. An end without an angle is stated as unread, or as its stored kind, and the part reports `design.limit-unread`. A turn that is not a full turn has an assumed sense, and the part reports `design.operand-sense-assumed` (DI-4565A). A record without the field `Axis`, or whose `Axis` record has no field `Direction`, turns about the line that the sketch selects with `CurrentCenterLine`. An `Axis` record whose `Direction` selects a `2DAxis_HDirection` or a `2DAxis_VDirection` of the support of the same sketch is the horizontal or the vertical axis of that sketch. An `Axis` record whose `Direction` selects a `FeatureWIREREDGE` record turns about a sketch line. The `Label` of that record selects a `BrpWire` record, whose `_Support` names the line as a sketch node (§7.7). An `Axis` record whose `Direction` selects another record turns about that record.

The property `Thin` one of a `Pad`, a `Pocket`, a `Shaft`, or a `Groove` makes a wall about the profile. `ThickThin1` is the thickness on the inside of the profile, and `ThickThin2` is the thickness on the outside. With the property `NeutralFiber` one, the wall has the whole thickness `ThickThin1` and is symmetric about the profile. The part reports `design.thickness-side-assumed` (DI-4565A). A feature with another value of `Thin` stores the two thicknesses also and has no wall.

A `Rib` or a `Slot` selects a center record with `ExtendedCenterCurve`, and the `Item` of that record is the path. The `ThicknessValue` of a `Stiffener` is the whole thickness of its wall. The transferred wall is symmetric about the profile, and the part reports `design.thickness-side-assumed` (DI-4565A).

**Sketch supports.** The support record of a sketch, which `AbsoluteAxis` selects, names the plane or the face that the sketch lies on. The support is the one element that `GenerElts` selects, or else the one element that `SupportElts` selects. A record without these elements states no support, and the placement (§7.3) alone locates the sketch. The property `SupportMode` agrees with the fields: 4 with `GenerElts`, 1 or 6 with `SupportElts`, and 5 with neither. A record with `GenerElts` can store no `SupportMode`.

The plane of a sketch with `GenerElts` is that plane, with the same normal. The normal of a sketch with `SupportElts` can be opposite. Where no other source gives the position of a plane, the decoder takes it from a sketch with `SupportElts`, with the normal of the sketch, and the part reports `design.datum-definition-assumed` (DI-4565F).

**Datums.** A `GSMPlane`, a `GSMPoint`, or a `GSMLine` selects its definition record with `TypeObject`. A `GSMExtremum` is a point and its own definition record. A definition record of the class `GSMInternal` defines nothing: the element is a principal plane when the second prefix field of its record names one (§7.3.2), or else an element without a history. `RefPlane`, `RefPoint`, `Support`, `Curve`, and the other fields that select no value select the elements that the definition uses.

| Definition | Meaning |
|---|---|
| `GSMPlaneOffset` | parallel to `RefPlane` at `Distance` |
| `GSMPlaneOffsetPt` | parallel to `RefPlane` through `RefPoint` |
| `GSMPlaneAngle` | through the line `Direction`, at `Angle` to `RefPlane` |
| `GSMPlaneBetween` | between `Element1` and `Element2`, at the fraction `Ratio` |
| `GSMPlaneNormal` | normal to `Curve` at `RefPoint` |
| `GSMPlaneTangent` | tangent to `Support` at `RefPoint` |
| `GSMPlane1Curve` | through the planar curve `Element1` |
| `GSMPlane2Lines` | through `Element1` and `Element2` |
| `GSMPlane3Points` | through `Element1`, `Element2`, and `Element3` |
| `GSMPlaneMean` | the mean plane of the points `Elements` |
| `GSMPlaneEquation` | a·x + b·y + c·z = d, with the reals `Ratio` as a, b, and c and with `Length` as d; with `RefPoint`, through that point with the normal (a, b, c) |
| `GSMPointCoord` | at the three coordinates `Values` |
| `GSMPointOnPlane` | on `Support`, at the two coordinates `Values`, along `Direction` and along the property `Position` |
| `GSMPointOnCurve` | on `Support`, at `Values`: a real is a ratio of the length of the curve, and a `LENGTH` is a length along it, from the start of the curve or from `RefPoint` |
| `GSMPointOnSurface` | on `Support` |
| `GSMPointCenter` | the center of `Curve` |
| `GSMPointTangent` | on `Curve`, where its tangent is parallel to `Direction` |
| `GSMExtremum` | on the element `Reference`, where it ends along `Direction`: at the maximum for the value one of the property `ExtremumType`, and at the minimum for negative one |
| `GSMPointBetween` | on the line from `FirstPoint` to `SecondPoint`, at the fraction `Ratio`; at that point where both fields select one point |
| `GSMLinePtPt` | from `FirstPoint` to `SecondPoint`, extended by `Length1` and `Length2` |
| `GSMLinePtDir` | through `RefPoint` along `Direction`, between the two lengths `Values` |
| `GSMLineNormal` | through `RefPoint` normal to `RefSkin`, between the two lengths `Values` |
| `GSMLineAngle` | through `RefPoint` on `Support`, at `Angle` to `Curve`, between the two lengths `Values` |

A `GSMAxisLine` has no definition record. It is the axis of the element that its own field `Element` selects.

`RefAxis` selects the axis system that coordinates are in, and `RefPoint` selects the point that they start at. Without them, coordinates are in the frame of the part. A `GSMDirection` record is the direction of the element that `ElementDir` selects, or it has the components `RatioX`, `RatioY`, and `RatioZ`. The direction of a plane is its normal.

The value one of the property `Orientation` reverses the sense of a definition. `Distance` is positive along the normal of `RefPlane`. When `RefPlane` selects a face of a body, the normal of the offset plane is opposite to the outward normal of the face, and `Distance` is positive along the normal of the plane.

The first coordinate of a `GSMPointOnPlane` is along `Direction` projected onto the plane. The second is along the direction whose components in the frame of the part the three reals of the property `Position` state. It is perpendicular to the first direction and to the normal of the plane. Without `Position`, the decoder takes the cross product of the normal and the first direction. The origin is the projection of `RefPoint`, or of the origin of the part.

A `GSMPlaneEquation` with `RefPoint` also stores `Length`. That value is not the constant of the plane: the plane passes through the point.

An `AxisSystem` stores its result in the twelve values of `_Coord`: the origin, and the components of the X, Y, and Z axes. A direction in `_Coord` can have a length other than one. `_Origin`, `_XAxis`, `_YAxis`, and `_ZAxis` select the elements that define the parts of the system. The low four bits of the property `_Mode` state which parts have an element: 1 for the origin, 2 for X, 4 for Y, and 8 for Z. A record without these four fields lists the elements in `_Elts`, in the order of the bits. An axis that selects a point runs from the origin of the system toward that point. The axes are perpendicular to each other, so an axis that a second element limits runs toward the projection of its point.

A `GSMAxisExplicit` record is the X, Y, or Z axis of the part's own frame, for the values 1, 2, and 3 of the property `AxisReferenceNumber`.

No definition record stores the position of its element. The decoder evaluates a `GSMPlaneOffset` from a plane, a `GSMPlaneOffsetPt`, a `GSMLinePtPt` without extensions, a `GSMPointCoord`, a `GSMPointOnPlane` with `Position` and without `RefPoint`, a `GSMPointBetween` at the fraction one half, a `GSMPointOnCurve` at a length of zero from its `RefPoint`, and a `GSMPointOnCurve` at the real ratio one half without `RefPoint` or a nonzero `OnCurveType` where the positions of the elements that they select are known. The zero-length `GSMPointOnCurve` is at the position of `RefPoint`, and has a position only where `Support` is a line through that point; the half-way ratio `GSMPointOnCurve` is at the midpoint of a placed line segment `Support`. Elsewhere the position of a plane is the placement of a sketch that `GenerElts` puts on it, the position of a displayed element is that of its symbol (§3.6), and the position of another element is its stored geometry (§7.7, Tagged groups). An edge, a vertex, or a `GSMIntersect` that a definition selects has the position of its stored line or point. The stored plane of a selected face does not position a definition, because its normal is the outward normal of the face. An element whose results have two different geometries of its kind takes no position from them. An equation states no horizontal direction, so a position that the decoder evaluates from a `GSMPlaneEquation` is assumed. A `GSMLinePtDir` with the value zero of `Orientation` and a direction of three components (the property `DirType` one) also has a position: its ends lie at the two lengths `Values` from `RefPoint` along the direction. These definitions also have a settled reading:

- a `GSMPlaneOffset` from a face of a body, a `GSMPointCenter`, and a `GSMPlaneEquation` with `RefPoint`;
- a `GSMPlaneBetween` or a `GSMPointBetween` whose `Ratio` is one half, because that fraction is the same from each end;
- a `GSMPointOnCurve` with `RefPoint` whose one value of `Values` is zero, or without `RefPoint` and without a nonzero `OnCurveType` whose one value of `Values` is the real ratio one half, because `Orientation` then has no effect;
- a `GSMAxisLine` whose `Element` selects a face: the stored line is the axis of the surface of that face;
- a `GSMPlane2Lines`, and a `GSMPlaneNormal` with `RefPoint` where `Ratio` is zero or absent; neither states the sense of the normal, so a position that the decoder evaluates from them is assumed;
- a `GSMExtremum` with the value one of `ExtremumType`, a direction of three components, and neither `Direction2` nor `Direction3`: the point of `Reference` that is farthest along the direction.

The other definitions have an assumed reading, and the part reports `design.datum-definition-assumed` (DI-4565F). The reading of a `GSMPointBetween` covers neither the value one of `Orientation` nor a `Support` curve, so such a definition gives no position. A line has a position when its two ends are known. A `GSMLinePtDir` with two equal lengths gives only the direction of the line. An element without a position reports `design.datum-unplaced`.

**Holes.** A `Hole` selects with `Sketch` the sketch whose point places it. `Profile` selects an internal axial section sketch (`PRTSketch`, or `Sketch` in the early form), owned by the hole and not listed as a separate feature of the body; its `HoleType` equals the hole's `Type` (0 plain, 1 tapered, 2 counterbored, 3 countersunk, 4 counterdrilled), and its `HoleLimitType` is one less than `HoleLimitType` on `StartLimit` (0 and 1 map to 0, 3 to 2, 4 to 3, 5 to 4, and 6 to 5). The horizontal axis `H` of the section sketch's `SketchSupport` gives the drilling direction (`u = 0` at the entry toward `u > 0` at the bottom), and its `2DLine` segments store the section in `(axial u, radial v)` coordinates. Without a section sketch frame, the integer property `Rev` gives the drilling direction relative to the positioning sketch normal: 1 runs against the normal, and -1 runs along it. The hole transfers the section sketch owned by the hole feature and names it in `catia:Profile`. `Diameter` is the bore diameter. The record that `StartLimit` selects has the depth `Length` and the tip angle `BottomAngle`. For the `HoleLimitType` values 0 and 1 the depth is the end of the hole. The value 2 ends at the next face, 3 ends at the last material, 4 ends at the plane that `Init` selects, 5 ends at the surface or plane that `Init` selects, and 6 ends through the next wall. Both 2 and 6 transfer as next; for 6, the decoder also keeps the integer 6 on the hole as `catia:StartLimitType`. The stored depth of these holes is a result and is not current. For another value, and without that element, the hole transfers with the stored depth and reports `design.limit-kind-assumed`. The property `BottomType` zero is a flat bottom on a length limit and stays unstated on a bounded-face limit (2 through 6). The value one is a cone whose included angle is `BottomAngle`, and the depth then runs to the shoulder. The value two is a trimmed bottom on a bounded-face limit and stays unstated on a length limit. The property `AnchorType` zero places the recess from the start face (`u = 0` to `Depth`); the value one places the anchor at the bottom of the recess (`-Depth` to `0` along `u`) and is kept as `catia:AnchorType`. The record that `TypeObject` selects is the recess. A `HoleCounterBoredType` record has `Diameter` and `Depth`. A `HoleCounterSunkType` record has `Diameter`, `Depth`, and `Angle`, and its property `Mode` names the two that are current: zero is the depth and the angle, one is the depth and the diameter, and two is the diameter and the angle. The third value is not current and does not transfer. A record without `Mode` transfers with the diameter and the angle. A `HoleCounterDrilledType` record has the `Diameter` and the `Depth` of a cylinder, and the included `Angle` of the cone that follows it down to the bore diameter. `Depth` does not include the cone. It transfers as a counterbore and a neck chamfer. A `HoleTaperedType` record has the included `Angle` of a conical bore that narrows toward the bottom, where the bore `Diameter` holds, and no recess. The slope of the wall is half of that angle. It transfers as a literal, because a dimension cannot bind to half of a parameter. A counterbore, a taper, and a countersink with `Mode` zero, one, or two transfer without `design.hole-recess-assumed`. A counterdrill, and a countersink without `Mode` or with another value of `Mode`, report `design.hole-recess-assumed` (DI-4565B). A record of another class, and a property `Type` other than zero without a record, have no reading. The hole then transfers without a recess, and the part reports `design.hole-recess-unread`.

The property `ThreadType` one of a `Hole` is a threaded hole. `DiameterThread` is the major diameter, `Pas` the pitch, and `ThreadDepth` the length of the thread, and `Diameter` stays the diameter of the bore. A hole with another value can store the same fields and has no thread. The text `ThreadDescription` is the size in the standard that the property `comment` of the record `StandardTable` names.

A `Thread` selects its cylinder with `FaceSupport` and its start face with `FaceLimit`, where the threaded length begins (also when an end chamfer or fillet trims the cylinder). `Diameter` is the major diameter, `Pitch` the pitch, and `Depth` the length. `InternalDiameter` is the minor diameter where it is positive and less than the major one. The cylinder has the diameter `SupportDiameter`: the value one of the property `TypeThread` is an internal thread in a bore, and zero is an external thread, whose cylinder has the major diameter. `ThreadDescription` is the size in the standard `StandardType`. A record with a blank size has no standard, and its `StandardType` states that in the language of the writer. The property `SensThread` zero is assumed to be a right-hand thread, and the part reports `design.thread-reading-assumed` (DI-4565L).

**Dress-up features.** The `RibbonList` of an `EdgeFillet` or a `Chamfer` lists ribbon records, and the `ObjectList` of each ribbon lists its edges. A `CstEdgeRibbon` has one `Radius`. The `FilletRadiusList` of a `VarEdgeRibbon` lists `FilletRadius` records, each with a `Radius` and the point `Vertex` where it holds. That point is a point feature, or a `FeaturePOINTONEDGE` record, which stores its position in the model frame in the reals `XptOnEdge`, `YptOnEdge`, and `ZptOnEdge`. The law between the points is not read, and the part reports `design.blend-size-unread` (DI-4565I). A `VarEdgeRibbon` without `FilletRadiusList` or `Radius` merges into the last `CstEdgeRibbon` before it and takes that ribbon's `Radius` without charging `design.blend-size-unread` when that radius is stored and valid; if there is no preceding `CstEdgeRibbon` with a valid radius, it reports `design.blend-size-unread`. The property `Mode` of a `ChamferRibbon` zero is the two setbacks `Length1` and `Length2`. The value one, which is the default, is the setback `Length1` and the angle `Angle` from the reference face. A `CstEdgeRibbon` without the field `Radius`, and a `ChamferRibbon` without the fields `Length1`, `Length2`, and `Angle`, has the size of the last ribbon of its class with that field before it. A ribbon whose size field has no reading is an edge set without that size, and the part reports `design.blend-size-unread`.

| Class | Operands |
|---|---|
| `TritangentFillet` | the side faces `Face1` and `Face2`, and the removed face `RemoveFace` |
| `FaceFillet` | the faces `Face1` and `Face2`, and the radius `Radius` |
| `Shell` | the removed faces `FaceList`, the outside thickness `ExtOffset`, the inside thickness `IntOffset` |
| `ThickSurface` | `Surface`, and the offsets `TopOffset` and `BotOffset` |
| `Thickness` | the faces `FaceList` and the offset `Thickness` |
| `Draft` | the faces `SupportToDraft`, the neutral element `Neutral`, the angle `Angle`, and the record `PullDir` with the reals `XVector`, `YVector`, and `ZVector` |
| `RemoveFace` | the faces `RemoveFacesList` |
| `Split`, `SewSurface` | `SplitPlane` |
| `CloseSurface` | `CloseElement` |

The property `SplitType` zero of a `Split` keeps the side that the normal of the tool points to, and one keeps the other side. Where the tool is a plane whose normal is settled, the side is settled; otherwise the part reports `design.surface-side-assumed` (DI-4565G).

`IntOffset` of a `Shell` lies inside the boundary of the solid. The inner face that the name key `1` states (§7.7) is its source face moved by `IntOffset` against the outward normal of that face, and it faces the opposite way. The side of another wall thickness and of an offset is assumed, and the part reports `design.thickness-side-assumed` (DI-4565A). A `Shell` reports it only where `ExtOffset` is not zero.

A positive `Angle` of a `Draft` tilts the outward normal of each drafted face toward `PullDir`, and a negative one tilts it away. Thus a positive angle removes material on the pull side of the neutral element. The property `Orientation` of the `PullDir` record does not change this: the three stored components already have the sense of the pull. A `Draft` without a read `PullDir`, or with a nonzero `BothSidesType`, `Mode`, `Mode2`, or `Variation`, has an assumed sense, and the part reports `design.operand-sense-assumed` (DI-4565A).

**Patterns.** `ListSpec` and `Item` select the features that a pattern repeats. A pattern without them repeats the body that lists it.

| Class | Operands |
|---|---|
| `RectPattern` | the direction `Line1`, the count `Nb1`, the step `Step1`, and the seed position `i`; for the second direction `Line2`, `Nb2`, `Step2`, and `j` |
| `CircPattern` | the axis `Direction`; `AngularNumber`, `AngularStep`, and `AngularPosition`; `RadialNumber`, `RadialStep`, and `RadialPosition` |
| `Mirror` | the plane `SymPlane` |
| `UserPattern` | the feature `Item`; the points `VertexList`, one for each instance but the seed; the point `AnchorPoint` of the seed that lies on each point |

A `RectPattern` has a run only for a direction that it selects. A stored seed position starts at one. When the property `CompleteCrown` of a `CircPattern` is one, the count divides a full turn, and the stored step is not used. The `ListSpec` of a `UserPattern` selects no feature: it selects the sketch or the points that `VertexList` names. A record without `VertexList` has an instance at each point of `ListSpec`, and the part reports `design.surface-reading-assumed` (DI-4565H). The properties `Sens1` and `Sens2` transfer as options, because their relation to the element that `Line1` or `Line2` selects is not settled (DI-4565A).

The copies in the current body state the direction of a `RectPattern` run. The name of a copied face holds its steps from the seed (§7.7). A blend face whose moved sides all share one pattern and step also measures that step when its stationary sides allow rigid translation along the direction (planes parallel to the direction and cylinders with axis parallel to it); a blend against a sphere, torus, cone, or other surface does not. Two faces that copy one face, and that differ by `n` steps along one run only, are one translation apart: `n` times the stored step along the direction of the run. Two parallel planes give the component of that translation along their normal, two parallel cylinders give the two components across their axis, and two matching spheres, parallel tori, or parallel circular cones give all three components from their center or apex. The direction is stated where at least two independent components fix a unit vector and all the pairs agree with it. A run whose stored count is one has only the seed and needs no direction. A pattern with another run that no copy fixes reports `design.operand-sense-assumed` (DI-4565A).

A `CircPattern` whose `AngularNumber` times `AngularStep` is a full turn has the same copies in both senses. Any other `CircPattern` without a `CompleteCrown` of one has an assumed sense, and the part reports `design.operand-sense-assumed` (DI-4565A).

**Sheet-metal features.** The bend radius of each feature is the radius of the inner face of its bend, and the outer face has that radius plus the thickness.

| Class | Operands |
|---|---|
| `ShePart` | the defaults of the part: the thickness `Thickness`, the bend radius `BendRadius`, and the K factor `KFactor`, which is absent where the value is not positive |
| `CATSmd_Wall` | the sketch or the face `Wall_Profile` and the thickness `Wall_Thickness`; the property `Wall_MaterialDir` one puts the material along the normal of the profile, and zero against it |
| `CATSmd_NewWallOnEdge` | the edges `NewWallOnEdge_EdgeList`, the height `NewWallOnEdge_Length`, the angle `NewWallOnEdge_Angle`, and the bend radius `NewWallOnEdge_BendRadiusValue`; `NewWallOnEdge_HeightLimit` ends the wall where the property `NewWallOnEdge_HeightLimitType` is one; the sketch `NewWallOnEdge_WallProfile` is the outline of the wall |
| `PredefinedFlange` | the edges `Flange_Guide`, the height `PredefinedFlange_Length`, the angle `PredefinedFlange_Angle`, and the bend radius `PredefinedFlange_Radius`, for `Flange_Type` two |
| `CATSmd_Extrusion` | the open profile `Extrude_Profile`, `Extrude_StartLength` against its normal, `Extrude_EndLength` along it, `Extrude_Thickness`, and the bend radius `Extrude_Radius`; the property `Extrude_InvertExtrusionDirection` negative one turns both lengths, `Extrude_StartLimit` ends the sheet at its start where `Extrude_StartLimitType` is one, and `Extrude_EndLimit` ends the sheet at its end where `Extrude_EndLimitType` is one |
| `CATSmd_Bend` | the walls or the faces `Bend_FirstSupport` and `Bend_SecondSupport`; the record `Bend_Surface` has the bend radius `CylindricalBendSurf_Radius` |
| `CATSm_FlatBend` | the sketch lines `FlatBend_LinesFeaturized`, the angle `FlatBend_AngleList`, and the bend radius `FlatBend_RadiusList` |
| `CATSm_Unfold`, `CATSm_Fold` | the fixed face `FoldUnfold_ReferenceFaces` and the bend faces `FoldUnfold_FoldUnfoldFaces` |
| `CATSmCutOut` | the profile `CATSmCutOutProfile`, the direction `CATSmCutOutDirection`, and the limits `CATSmCutOutStartLimit` and `CATSmCutOutEndLimit`, which are those of a `Pocket` (limit kind 6 is kept as `catia:CATSmCutOutStartLimitType` or `catia:CATSmCutOutEndLimitType`) |
| `CATSmCorner` | the edges `CornerChamferEdges` and the radius `CornerRadius` |
| `CATSmChamfer` | the edges `CornerChamferEdges`, and for `ChamferType` one the setback `ChamferLength1` and the angle `ChamferAngle` |
| `CATSm_Hole3D` | those of a `Hole` |
| `CATSmHole` | the point or the sketch `CATSmHolePoint` and the diameter `Diameter` |
| `CATSHM_RectPattern`, `CATSHM_CircPattern` | those of a `RectPattern` and of a `CircPattern` |
| `CATSHM_Mirror` | the feature `ObjectToMirror` and the plane `MirroringPlane` |
| `CATSmd_Stamp` | the fillet radius `Stamp_FilletRadius` and the punch `Stamp_Punch`, see below |

The angle of a `CATSmd_NewWallOnEdge`, a `CATSm_FlatBend`, and a `PredefinedFlange` is the angle between the two walls. The sheet turns through its supplement. The property `PredefinedFlange_AngleType` one of a `PredefinedFlange` stores the turn. Where the turn is not the stored angle, it transfers as a value, and the stored angle transfers as an option.

`NewWallOnEdge_LengthCotation` zero measures the height from the intersection of the outer faces of the two walls. `PredefinedFlange_LengthType` one measures it from the intersection of the inner faces, two from the intersection of the outer faces, and three from the line that is tangent to the bend and parallel to the flange. Another number states no such line, and transfers as an option. The number zero of `PredefinedFlange_LengthType` is the length of the flat part of the flange.

A `CATSmd_NewWallOnEdge` with the offsets `NewWallOnEdge_WidthOffset1` and `NewWallOnEdge_WidthOffset2` zero and without limits of its width is as wide as its edge. A `PredefinedFlange` without `Flange_Limit1` and `Flange_Limit2` is as wide as its edge. Another width has no reading. A `CATSmd_NewWallOnEdge` with `NewWallOnEdge_Type` other than zero, and a `PredefinedFlange` with another `Flange_Type`, are features of another form, and they keep their values as options. A `PredefinedFlange` without the property `Flange_Type` is read as the type two.

The sketch `Punch_Sketch` of a punch gives the place or the outline of its form:

| Punch | Form |
|---|---|
| `CATSm_ExtrudedHolePunch` | a hole of the diameter `ExtrudedHolePunch_Diameter` with a collar of the height `ExtrudedHolePunch_Height` |
| `CATSm_FlangedCutoutPunch` | a hole with the outline of the sketch and a collar of the height `FlangedCutoutPunch_Height` |
| `CATSm_PointPunch` | a round raised form with the diameter, the height, and the angle of the `ExtrudedHolePunch` fields, the rim radius `ExtrudedHolePunch_FilletRadius`, and the floor radius `PointPunch_Radius` |
| `CATSm_NewSurfacePunch` | a raised form with the outline of the sketch, `NewSurfacePunch_Height`, `NewSurfacePunch_Angle`, and the floor radius `NewSurfacePunch_Radius` |
| `CATSm_BeadPunch` | a bead along the sketch with `BeadPunch_Height`, `BeadPunch_CrossSectionRadius`, and `BeadPunch_EndRadius` |
| `CATSm_LouverPunch` | a louver of the outline of the sketch, open at `LouverPunch_OpenedEdgeList`; `LouverPunch_Param1` is the angle of the flap, `LouverPunch_Param2` the angle of the walls, `LouverPunch_Param3` the depth, and `LouverPunch_Radius` the rim radius |
| `CATSm_BridgePunch` | a bridge with `BridgePunch_Height`, `BridgePunch_Angle`, `BridgePunch_Length`, `BridgePunch_Width`, `BridgePunch_Radius`, `BridgePunch_ReliefLength1`, and `BridgePunch_ReliefLength2` |
| `CATSm_StiffeningRibPunch` | a rib across the bend face `Punch_Support` with `StiffeningRibPunch_Length`, `StiffeningRibPunch_Radius` at its bottom, and `StiffeningRibPunch_Angle` |

`Stamp_FilletRadius` is the radius of the root of a collar, and of the rim of a `CATSm_NewSurfacePunch` or a `CATSm_StiffeningRibPunch`. A stamp with another punch, or with an extruded hole whose Boolean `ConeOption` is true, keeps the records and the values of its punch as options. So do a `CATSmd_WallOnEdge` and a `CATSma_Web`.

The part reports `design.sheet-metal-reading-assumed` (DI-4565M) for each of these features except a `CATSmCorner`, a `CATSm_Hole3D`, a pattern, and a `CATSmd_Wall` without the value one of `Wall_Position`, which centers the material, and without a `Wall_OffsetValue`.

**Surface, wireframe, and transform features.** The record that `TypeObject` selects holds the operands of a `GSMSweep`, a `GSMCircle`, or a `GSMFillet`, and its class names the variant. A `GSMDirection` record states a direction. The property `DirType` zero is the direction of the element `ElementDir`: the normal of a plane or the direction of a line. Without `ElementDir` it is the normal of the profile. The value one is the vector (`RatioX`, `RatioY`, `RatioZ`) in the axis system `RefAxis`, or in the part axes.

| Class | Operands |
|---|---|
| `GSMExtrude` | the profile `Element1`, the direction `Direction`, `Length1` along it, and `Length2` against it; the property `Orientation` one reverses the direction, and `FirstUpto` and `SecondUpto` select an element that ends the extrude |
| `GSMRevol` | the profile `Element1`, the axis `Line` or the `CurrentCenterLine` of the profile's sketch, the end angle `Angle1`, and the start angle `Angle2` |
| `GSMSweep` | by variant, see below |
| `GSMLoft` | the sections `Sections`, the guides `Guides`, and the spine `Spine`; a `GSMLoftSection` record selects its curve with `SectionCurve` and its closing point with `SectionPoint` |
| `GSMBlend` | the records `StartLimit` and `EndLimit`, each with `Curve`, `Point`, `Support`, and `Continuity` |
| `GSMTranslate` | the element `ToTransfor`; for `Type` zero `Direction` and `Distance`, for `Type` one `FirstPoint` and `SecondPoint` |
| `GSMRotate` | `ToTransfor`, `Axis`, and `Angle`, for `RotationType` zero |
| `GSMSymmetry` | `ToTransfor` and the plane, line, or point `Reference` |
| `GSMScaling` | `ToTransfor`, the plane or the point `Reference`, and the factor `Ratio` |
| `GSMAxisToAxis` | `ToTransfor`, and the axis systems `AxisOrigin` and `Axis` |
| `GSMSplit` | the element `ToCut`, the tools `Cutting`, and the properties `Orientation` and `BothSides` |
| `GSMTrim` | the elements `Trimmed`, or `Element1` and `Element2`; a `GSMTrimElement` record lists its elements with `Elements`, or it is the element |
| `GSMFill`, `StFillFeature` | the boundary curves `Boundary`; a `GSMFillBoundary` record selects its curve with `BoundaryWire` and its support with `Support` |
| `GSMAssemble` | the elements `Elements`, the merging distance `DevUser`, and the property `Simplify` |
| `GSMHealing` | the elements `BodyToHeal`, the merging distance `MergeDist`, the distance objective `DevUserG0`, the tangency angle `TangencyAngle`, and the tangency objective `DevUserG1` |
| `GSMExtract` | the element `ExtractElem` and the property `ExtractType` |
| `GSMBoundary` | the surface or the border edge `Boundary`, the property `TypeExtrapol`, and the vertices `BoundaryFrom` and `BoundaryTo` that end the boundary |
| `GSMMultiExtract` | the `MultiExtractConstraint` of each record that `ListOfMultiExtractConstraints` lists |
| `GSMNear` | the piece of the elements `MultiElement` that is nearest to `ReferenceElement` |
| `GSMInverse` | the element `InverseElem`, with the opposite sense |
| `GSMExtrapol` | the boundary `ToExtrapol` and the length `Length` |
| `GSMOffset` | the surface `Offset` and the distance `Length` |
| `GSMFillet` | the surfaces `Element1` and `Element2` and the radius `Radius` of a `GSMFilletBiTangent` record |
| `GSMIntersect` | the elements `ToIntersect1` and `ToIntersect2` |
| `GSMProject` | the element `ToProject` and the surface `Support`; the property `Normal` one projects along the normal of the surface, and zero along `Direction` |
| `GSMCombine` | the curves `Curve1` and `Curve2` |
| `GSMHelix` | the axis `Direction`, the start point `RefPoint`, the pitch `Pitch`, and the height `Number` |
| `GSMCurve` | the points `Elements`, the support `Support`, and the property `SplineClose`, which is one for a closed curve; a `GSMCurvePt` or a `GSMCurvePtCstCrv` record selects its point with `Pt`, its tangent with `TgtDir` or `Curve`, and its tension with `TgtNorme` |
| `St3DCurveFeature` | the points `ConstructionPoints`; the Boolean record `ClosureMode` closes the curve |
| `GSMCircle` | by variant, see below |
| `GSMCorner` | the curves `Element1` and `Element2`, the radius `Radius`, the support `Support`, and the property `Trim` |
| `GSMCurvePar` | the curve `Offset`, the support `Support`, the distance `Length1`, and the property `Geodesic` |
| `GSMConnect` | for each end the curve, the point, the continuity, and the tension: `Curve1`, `Point1`, `Continuity1`, `Tension1`, and `Curve2`, `Point2`, `Continuity2`, `Tension2` |
| `GSMCurveSmooth` | the curve `CurveToSmooth`, the deviation `MaximumDeviation`, and the angle `TangencyThreshold` |

| Variant | Operands |
|---|---|
| `GSMSweepUnspec` | in the record `PositioningInputs`: the profile `Profile`, the guides `Guide`, the spine `Spine`, and the limits `RelimElem1` and `RelimElem2`; without a spine the profile follows the first guide |
| `GSMSweepSegment` | a line section with the guides `GuideCrv` and the lengths `Length`; the property `Mode` one is the line between two guides, four the line at `Angle` from the surface `GuideSurf`, and six the line at `Angle` from the direction `DraftDirection` |
| `GSMSweepCircle` | for the property `Mode` six the circle of `Radius` about the guide `Guide` |
| `GSMCircleCtrRad` | the center `Center`, the radius `Radius`, and the support `Support` |
| `GSMCircleCtrPt` | the center `Center`, the point `RefPoint` on the circle, and the support `Support` |
| `GSMCircle2PointsRad` | the points `FirstPoint` and `SecondPoint` on the circle, and the radius `Radius` |
| `GSMCircle3Points` | the points `Element1`, `Element2`, and `Element3` on the circle |
| `GSMCircleBitangentRad` | the tangent curves `Element1` and `Element2`, and the radius `Radius`; the circle passes through an element that is a point |

A `GSMSymmetry` about a plane is a mirror pattern of its element. A symmetry about a line is a half turn, and a symmetry about a point is a scale by negative one. A `GSMScaling` about a plane scales along the normal of that plane alone. A transform makes a copy. Where a body lists the transform and `ToTransfor` selects the field `ResultOUT` of another member, the transform moves the solid of that body.

The property `ExtractType` of a `GSMExtract` and the property `TypeExtrapol` of a `GSMBoundary` state how the selection extends from its element:

| `ExtractType` | `TypeExtrapol` | Selection |
|---|---|---|
| 3 | 3 | the element alone |
| | 4 | all border edges of the selected surface |
| 1 | 1 | the element, and the elements that touch it one after the other |
| 2 | 2 | the element, and the elements that are tangent to it one after the other |

A selected vertex does not extend. Another selection with the value 1 or 2 has an assumed reading, and the part reports `design.propagation-assumed` (DI-4565J). A value outside this table transfers as the native propagation `catia:extract-type-<number>` or `catia:boundary-type-<number>`. The decoder states the selected element and the propagation, and it does not state the elements that the propagation adds. An extract with the property `EXTRACTSOLIDE_COMPLEMENTAIRE` other than zero has the complement of its selection, which has no reading. The decoder states a boundary without its end vertices, keeps them as native options, and the part reports `design.pick-limits-unread`.

A `GSMAssemble` or a `GSMTrim` can have one element. That element transfers as the seed of a selection that adds no other element. A `GSMSplit` can also cut a curve or a sketch, and a point or a line can cut it. A sketch, a sketch element, or an edge in `ToCut`, and a point or an axis that is the only element of `Cutting`, transfer as a native pick of their record.

The property `BooleanOperation` of a `GSMLoft` or a `GSMBlend` makes a solid: two adds it to the body, and three removes it. Without that value the feature makes a sheet.

The property `Orientation` one of a `GSMSplit` keeps the side that the normal of the tool points to, and zero keeps the other side. A split whose tools store different numbers states no side. `BothSides` one keeps all pieces. A `GSMTrim` of *n* elements stores two integer lists. `OrientationNext` holds *n* numbers: number *i* is the side of element *i* + 1 that element *i* keeps, and the last number has no element. `OrientationPrevious` holds *n* − 1 numbers: number *i* is the side of element *i* that element *i* + 1 keeps. The value one is the side that the normal of the element points to. An element whose two neighbors keep different sides states no side. `Orientation` one of a `GSMOffset` lies along the normal of the surface, and zero lies against it. `Orientation` zero of a `GSMCurvePar` lies along the positive side of its curve. A `GSMSplit` with one settled plane tool does not charge `design.surface-side-assumed`; the decoder charges `design.surface-side-assumed` for the other sides above (DI-4565G).

The decoder charges `design.surface-reading-assumed` (DI-4565H) for each `FaceFillet` and for each feature of these classes, except for:

- a `GSMExtrude` whose direction names an element or has components;
- a `GSMSymmetry` about a plane, and a `GSMTranslate` or a `GSMRotate` with a distance or an angle, where the transform makes a copy;
- a `GSMCircle` with a center;
- a `GSMProject`;
- a `GSMExtract` or a `GSMBoundary` whose property states how its selection extends;
- a `GSMSplit`, a `GSMOffset`, or a `GSMCurvePar` that reports its side;
- a `GSMAssemble` without `SubElementsToRemove`;
- a `GSMIntersect` with both elements, where `IntersectSolid`, `IntExtendMode`, `IntExtrapolateMode`, and `IntIntersectMode` are zero or have no value;
- a `GSMFill` whose boundaries select no `Support`, where `Continuity` is zero or has no value.

For the last three classes the naming report (§7.7) confirms the roles. The sources of the stored result are the elements of `Elements`, of `ToIntersect1` and `ToIntersect2`, or of `Boundary`, in the stored order. An element that is a feature of a body stands for the solid that this feature leaves.

These stored numbers have an assumed reading:

- the continuity numbers zero, one, and two are a contact in position, tangency, and curvature, and the `ContinuityType` zero and one of a `GSMExtrapol` are tangency and curvature;
- the `SectionCoupling` one through four are ratio, tangency, tangency then curvature, and vertices, and the `SectionOrientations` value negative one is a reversed section;
- the numbers of `BooleanOperation`, and the `Mode` of a `GSMSweepSegment` or a `GSMSweepCircle`.

The sense of a rotation, a partial turn, and a translation along a stored line, a plane, an unplaced or `RefAxisSystem`-relative axis system, or components in a `RefAxis` frame is assumed, and the part reports `design.operand-sense-assumed` (DI-4565A). A `GSMTranslate` along an axis of a settled `AxisSystem` without `RefAxisSystem`, along a principal part-frame axis, or with explicit vector components in the part frame (`DirType` one without `RefAxis`) has a settled sense. A stored value that no operand states transfers as a native option by the name of its field or property. The `ReferenceElement` of a `GSMNear` has no place in an extract and transfers as such an option. A feature with no reading, such as the extract of a complement, a `GSMSweep` of another mode, or a `GSMMultiSel`, keeps every record that its fields select as such options.

**User features.** A `UdfFeature` is an instance of the template that the text `UdfType` names. The list `UdfInputsRole` holds two texts for each input: a key and the role name, between backquotes. Each text of the list `UdfInputsRoleTable` is a place that uses a key: `<field>-<number>#<key>`. The field is a field of the instance, such as `UdfInputSpec1`, whose `field-of` value names a component record and one of its fields. The number zero is the one element of that field, and another number is the place of the element in the list of that field, from one. All places of one key select one element, which is the input. The records that `UdfParameters` lists are the parameters of the instance, and the text at the same place of `UdfParamRoles` is the role name of each. The unplaced modeling, datum, and sketch records that `UdfComponents` lists are the members of the instance; they exclude containers, nested `UdfFeature` records, external specifications, and non-feature records. They follow the instance in `ResultIN`/`ResultOUT` order where chained, and otherwise in `UdfComponents` order. The sketches that a member uses and that no list holds before the instance stand before the instance in an ordered container, so the members remain contiguous. When the instance is `CurrentFeature`, the rollback includes its members. A `UdfFeatureSet` holds user-feature records listed in `UdfElts` as an unordered group. The fields `UdfComponents`, `UdfOutputs`, and `UdfShapeIn` transfer as options (DI-36), and the part reports `design.surface-reading-assumed` (DI-4565H).

**Place of a sketch.** A body lists a sketch, or a feature selects a sketch that no list holds. A sketch that no list holds, and a sketch that a body lists after its first user in that body, is a member of that body right before that user. The rollback position follows the stored list.

An operand selects a feature that the tree states, or it selects another record, such as an edge or a face of a feature. A selection of a face or an edge transfers by its name (§7.7). A selection whose name is not read transfers as a native pick that names the record. A plane or a sketch that no body lists has no state of its own, so an operand selects it in the current geometry. A member of a set selects the result of a member of another set or of a body in the current geometry also.

A `2DAxis_HDirection` or a `2DAxis_VDirection` record is the horizontal or the vertical axis of a sketch, and a `SketchSupport` record is the plane of a sketch. The sketch is the owner of the `SketchSupport` that `PlanarSupport` selects, or that owns the axis record. A `Direction` record with the properties `DX`, `DY`, and `DZ` is a direction with these components in the frame of the part.
A sketch, or a surface, wireframe, or datum feature, can be in no list. A feature selects it directly or through its operand records. The head owner of a listed member is the container that lists it. The head owner of an unlisted feature is the feature or the operand record that it was made for, such as the `Hole` that its sketch places, the `AxisSystem` whose origin it is, or a section of a loft. The owner chain (§7.3) of such a feature reaches a listed feature, and the feature is a member of the container of that listed feature. In a body it is right before the listed feature, after each feature of the same owner that it selects. The rule for the place of a sketch then applies. A member of a user feature is part of its instance, so a feature that the member owns is right before the instance.

The record `GenerativeTool` that `GenerTool` of a pattern selects owns a copy of each feature that the pattern repeats. A copy can own a sketch. That sketch restates the sketch of the repeated feature: its elements can have no `DataBloc`, and its constraints can have no `ftype`. It is a computed record of the pattern and does not transfer as a sketch.

A feature whose owner chain ends, returns to one of its links, or reaches a set or the part root before a listed feature is a member of the group of the part. The part reports `design.features-ungrouped`. The record that `TypeObject` selects defines a datum and is no feature.

A record with the field `FromExternalSpecification` stands for an element of another document. A selection of it stays a native pick, and the part reports `design.pick-external`.

**States without a body.** A body whose solid does not transfer has a current state without a body. A result of a member of a set has one where a selection in the current geometry needs it. The part reports `design.result-untransferred`. A selection in the current geometry of a feature on which no current state depends transfers as a native pick.

#### 7.3.4 Stored identities

A stored identity names an entity of a document:

```text
identity := 11 03 <document:bytes[16]> <length:u32le> name+ [<n:u8> <bytes[n]> time]
name     := <n:u16le> <bytes[n]>
```

`<length>` is the length of all names with their length words. A stored identity opens with 24 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `11 03` | opening |
| `+2` | 16 bytes | identity of the document |
| `+18` | `u32le` | length of the names with their length words |
| `+22` | `u16le` | length of the first name |

The name ends where its stored length ends, also when a time follows it. A name of the five bytes `09 <entity:u32le>` is an entity name: the entity has that entity identity in the document. An identity with two or more names has no entity name.

A prefixed name has 18 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `02 10` | opening |
| `+2` | 12 bytes | prefix of the number sequence |
| `+14` | `u32be` | number |

The prefix names a sequence of numbers, and the number is one entry in that sequence. An identity with two or more names has no prefixed name.

The string between the names and the time is the application string. It is not empty when another container of the same document stores the entity, and it is empty when another document stores the entity.

The time part has 16 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `0C`, ten zero bytes, and `04` | opening |
| `+12` | `u32le` | time of the document, in seconds since 1970-01-01 |

#### 7.3.5 Parameter sets, rules, checks, and design tables

A parameter set is a record of class `ParameterSet`. Its `Components` list holds the parameters of the set and the sets below it. The property `CkeAliasName` of a set, or of a relation, is the name that the user gave. A set with the second name `ExternalParameterSet` holds copies of the parameters of other documents, and a member of another set with a `RefRefLink` field is also such a copy (§3.7.2). A copy transfers with its stored value, and `history.external-parameter-unlinked` counts it. The members of a set are the parameters of the user. A member can have a value type that has no exponents of length, mass, angle, and time, such as `VOLTAGE`: its number is in the unit that the source uses for that type. The type byte of its suffix gives the form of the value. A text needs no unit, so a member that holds a text is a text under each type name. A member whose value has no reading transfers without a value.

A relation other than a formula has one of these classes. Each has the `active` field of a formula relation (§7.3), and a relation whose `active` value is false drives nothing. The relations of the object graph that stores a product structure (§3.7) are read in the same way:

| Class | Fields | Relation |
|---|---|---|
| `EquivalentDimensions` | `value`, `paramout` | each output has the value of the parameter in `value` |
| `RelationExpCtr` | `expression`, `paramin`, `result`, `sever`, `warning` | a check |
| `RelationExpPg` | `expression`, `paramin`, `paramout` | a rule |
| `CkeLaw` | `expression`, `paramin`, `formalparam`, `paramout` | a law |
| `DesignTable` | `sheet`, `paramin`, `paramout` | a design table |

A parameter that a relation drives names that relation in its `Valby` field.

The fields `value`, `result`, `paramin`, and `paramout` can name a parameter of another document by a descriptor (§7.3.2). The parameter keeps its place in the list. An active equivalence does not transfer to such an output, or from such a value to any output. Another active relation transfers without that parameter where its text allows it. `history.external-parameter-unlinked` gives the numbers of both.

A check has a `Check` expression whose value is Boolean. Its `result` value is true where the check holds. A result of zero states no evaluation. `sever` is the `Integer` severity, and `warning` is the `String` message.

A rule has a `Program` expression, whose signature has the result type `VoidType`. The `#In` clauses name the entities of `paramin` in order, and the `#Out` clauses name those of `paramout`. A symbol selects its entity by its clause, not by its number. The text is a list of statements:

```text
program    := statement*
statement  := ; | { statement* } | assignment | condition | message
assignment := <output symbol> = expression
condition  := if expression statement [else statement]
message    := Message ( [arguments] )
```

The expression grammar is that of §7.3. `if` and `else` can be in upper or lower case. A statement reads the value that an earlier statement assigned. An output that no statement on the taken path assigns keeps its value. `Message` shows its text and changes no value. The nesting depth of statements is at most 40.

A rule drives its outputs when its text, evaluated at the stored inputs, gives each output its stored value. Numbers agree as for a formula. A rule whose text is outside the grammar, or that reads an entity without a value, drives its outputs unchecked. A rule that gives an output another value than it stores stays native.

A law is a rule over formal parameters: `formalparam` lists them, and the signature names them as inputs and outputs. The stored value of the formal output is the value of the law at the stored value of the formal input.

A design table binds parameters of the part where its property `associations` holds the name of one column for each entity of `paramout`, in order. The property `configrow`, and the `Integer` parameter `Configuration` in `paramin`, hold the row in force. The `sheet` field selects a `DTSheet`, `DTTextSheet`, or `DTModelSheet` record with these properties:

| Property | Value |
|---|---|
| `sheetCopy` | the texts of the cells, row by row; empty where only an external document holds them |
| `columnsNb`, `rowsNb` | the number of columns, and the number of rows with the header row |
| `filepath`, `SourceFileOut` | the external document |

The first row holds the headers, and a row number counts the rows from one below it: the upper bound of `Configuration` is `rowsNb - 1`. A header is `<name>` or `<name> (<unit>)`, and the name is that of an association. A cell holds a number, which can have a decimal comma and its own unit, or a text. A number without a unit is in the unit of its header, or else in millimetres or degrees. Open item DI-13 in `catia-open-items.md` records the evidence of the binding.

Each row of the one active table that binds parameters is a configuration of the part. The cells of the row in force are the stored values of the bound parameters. A table whose row in force holds other values states no configuration. Several active tables are independent selectors, so none of them states the configurations of the part.

These classes hold text that is no relation between parameters, and stay native: a reaction (`kweReaction`, with its `kweAction`), whose text runs on an event of its sources, and whose signature names the source by a symbol `#Ext<digits>_`; a rule base (`CATKWERuleBase` or `RuleBase`) with its rule sets; and an `OptOptimizationSet`.

### 7.4 `7C0B` visualization value blocks

```text
value_block := 7C 0B <declared_len:u32le> <payload[declared_len-6]> FE 7C 02 ...
```

`declared_len` measures from the `7C0B` marker through the byte before the terminator. The complete block occupies `declared_len + 1` bytes. The trailing `FE` is followed immediately by the associated `7C02` source-schema catalog (§7.2 states its forms).

The value block begins at the exact end offset of its preceding `7C08` object graph and owns the immediately following catalog as its source schema. It stores visualization, color, display-offset, chirality, scale-context, and presentation schema values rather than feature parameters. The two frame boundaries identify both structural relations without scanning or name matching. A `7C0B` or `7C02` candidate contained by a complete value-block extent is value payload, not an independent block or catalog.

Each eight-byte standard FBB face row stores that face's effective color as `marker[4] A B G R`; the leading byte of a color-bearing FBB marker can set bit 7 without changing its face-row role. The governing FBB population supplies effective colors in face order when its count equals the selected standard face population. When several standard face populations transfer, each source-closed FBB population supplies effective colors in that population's face order. The first population binds those colors to unscoped standard face identities. Each later population binds those colors to the matching `population-N` face identities. The faces of point-run solids take the rows of all runs in stream order when these are as many as the faces, and else the rows of the largest run. The number of a face in its identity is the position of its row. The assignment applies to a population when each of its transferred faces has a row. The faces of an E5 result take the same rows. Order the E5 faces by record identity and concatenate the FBB runs of the nested `MainDataStream` in stream order. When the two counts are equal, row `i` supplies the effective color of E5 face `i`. A color row without a transferred face counts in `attributes.visualization-unbound`. This assignment is independent of the display colors of the records, which do not replace the effective FBB colors. A file can hold several nested stores. When the rows of the selected store differ in number from the E5 faces, the only other store whose rows equal them in number supplies the colors.

A `FeatureForColor` schema selection can carry `EC 03 R G B A`, followed by a `SelectingFeatureForColorUuid` selection with compact atom `1` and a UUID-shaped catalog entry with compact atom `12`. The UUID-shaped text is the entry name, not the selector's stored value. Neither atom assigns a B-rep face identity.

The payload is a serialized token stream. `32 <ordinal:u32le>` stores a source-schema selector candidate. The ordinal is one-based, as in the wide field form of §7.3.2. An ordinal of zero, or above the number of entries, remains a fixed-width field without delimiting a schema-selected value. `87 E6 <bits:u64le>` stores one IEEE-754 binary64 value. `87 E7` and `87 E8` are zero-payload markers. `8E <code:E8..EF> 84 <bytes[code-E7]>` stores one through eight inline bytes. `80..D0` stores the unsigned atom `byte - 80`; `D1..E4 <low:u8>` stores `(byte - D1) * 256 + low + 1`. The longer assigned forms take precedence over atom recognition. Multi-byte token payloads are opaque to token recognition: marker-like bytes inside them do not start another token. Bytes outside these forms are single-byte literals, so tokenization preserves the complete payload without residual bytes.

Resolve every in-range selector to the exact entry in the block's source schema and preserve both the entry identity and its UTF-8 string value. An in-range selector begins one stored value; its complete encoded value is every following token before the next in-range selector or the end of the payload. Consecutive delimiting selectors give the first selector an empty encoded value. The selector's absolute marker offset is its persistent source identity; preserve its containing block, payload offset, and serialized order.

The payload stores one property group for each entity of the `7C05` run, in entity order:

```text
payload := group*
group   := <count:identity> (<key field> value){count}
value   := 81
         | 83..86 <identity>
         | 87 E6 <f64le> | 87 E7 | 87 E8 | 87 E9
         | 8C <field> | 8F <field>
         | 8D <count:identity> value{count}
         | 8E <E8..EF> <type:u8> <bytes[code-E7]>
         | 8E <F0..FD> 04 <bytes[code-E7]>
         | 8E E5 <length:u32le> <bytes[length]>
         | E5 <length:u32le> <bytes[length]>
```

`<identity>` is an identity token of §7.3, and each field is a field token of §7.3.2. The key names the property. An entity without properties stores a group of count zero. A block has a reading where the groups consume the complete payload. The groups describe the entities where the two numbers are equal. The extended inline form `8E <F0..FD> 04 <bytes[code-E7]>` consumes its `code - E7` bytes without supplying a single attribute set.

The first byte of the inline value of `VPGlobal` holds the show state. Bit `01` marks a stated show state, and bit `08` hides the record where bit `01` is set. A record that states no show state is shown. A record is hidden where it, or a container that lists it below the part root, is hidden. This state gives the visibility of a body that has no representation span (§3.6).

The inline values of `VPMesh`, `VPLine`, `VPPoint`, `VPEdge`, and `VPAsm` are attribute sets. The first byte has one bit for each stored attribute, and the attributes follow in bit order:

| Bit | Attribute | Bytes |
|---|---|---|
| `01` | color, red, green, blue | 3 |
| `02` | opacity, `FF` is opaque | 1 |
| `04` | symbol of a point | 1 |
| `08` | line type: 1 is solid | 1 |
| `10` | thickness number | 1 |
| `20` | one attribute | 1 |

In `VPAsm`, bit `20` marks the mask of the attributes that pass to the content of the component. The mask is the last byte of the set, its bits are the bits of the table, and it names only stored attributes.

A record can store the look that a user did not change. That look is no loss where the record has no neutral target:

| Record | Attribute | Unchanged value |
|---|---|---|
| sketch, sketch curve without the construction mark, `2DCstPoint` | color | `FF FF FF` |
| sketch curve with the construction mark, other sketch point | color | `8C 8C 8C` |
| sketch point with bit `40` of `MngFlgs` set | color | `FF FF 00` |
| sketch curve or point without the construction, centerline, or `40` mark | color | `00 00 00` |
| projected sketch element | color | `FF FF 00` |
| `GSMAxisExplicit` | color of `VPLine` | `00 FF 00` |
| `MechanicalTool`, `HybridBody` | color of `VPEdge` | `00 00 00` |
| sketch curve without a mark | line type, thickness | 1, 2 (or 1, 1 with color `00 00 00`) |
| sketch curve or point with the construction mark | line type, thickness | 3, 1 |
| sketch line with the axis mark | line type, thickness | 4, 1 |
| `GSMAxisExplicit` | line type, thickness | 4, 2 |
| `MechanicalTool`, `HybridBody` | line type, thickness of `VPEdge` | 1, 2 |
| sketch curve or point | symbol | 8 |
| `2DCstPoint` | symbol | 8 or 6 |
| each record | bit `20` outside `VPAsm` | 0 |

A line type, a thickness, a symbol, or bit `20` with another value does not transfer. The remaining bits of `VPGlobal` have these unchanged values: none in a value of one byte; none, or `22`, in a value of two bytes whose second byte is `00`; and `C4` or `E6` in a value of three bytes whose last two are `FF 00`. The properties `FromArtToShape`, `FromCATPart`, `IsRoot`, `CATCkeRelationVersion`, and `ContextualPart` with the value 1 mark a record and state no look. The properties `vertical_offset`, `center_offset`, and `vertical_callout_offset` move the text of a constraint, and the value zero moves nothing. Each other value that is not null counts in `attributes.visualization-unbound`, which names the properties (CN-04).

`VPMesh` holds the display of the surfaces of a record, `VPLine` of its curves, `VPPoint` of its points, `VPEdge` of its edges, and `VPAsm` of a component. The first of `VPMesh`, `VPLine`, `VPPoint`, `VPEdge`, and `VPAsm` that stores a color gives the color of the record. The color belongs to the feature, the body, the set, the sketch entity, or the sketch constraint of that record. A `VPEdge` color of a body or a set colors its edges and is not the color of the body or the set. The color of a `FeatureRSUR` or a `FeatureFSUR` record belongs to the current faces that its label names (§7.7). It is the color that the FBB face rows give to these faces. A second, different color of the record, the color of a selection whose face has another color or is not a current face, and the color of a record that does not transfer, keep the entity identity and the value block as their source. `attributes.visualization-unbound` counts these colors by the class of the record and the attribute set, without the unchanged colors.

The surfaces of a transferred body have the `VPMesh` color of the innermost record of its ancestor chain that stores one. The part root does not give a color. A body without a chain takes the color of its body or set, or of the innermost container that holds it.

In a product document, `VPAsm` on the record of an instance colors the occurrence, and on the record of a definition it colors the product definition. On the record of a nested instance (§3.7.6) it colors the occurrence at that place, when the document stores the instance that the nested instance stands for. The color of another nested instance has no object of this document, and it counts in `attributes.visualization-unbound`. The colors of the objects of a drawing (container `CATDrwCont`) in a product count there also. A color that the mask passes to the content overrides the colors inside the component. Another color yields to the colors inside the component. This rank is the most likely reading, and the decoder charges `assembly.component-color-rank-assumed` once with the number of these colors (CN-4565C). An opacity that the mask does not pass, beside a color that it passes, does not transfer. Where that opacity is not `FF`, it counts in `attributes.visualization-unbound`.

The show state of `VPGlobal` on the record of an instance is the visibility of the occurrence, and on the record of a nested instance it is the visibility of the instance at that place. A record without a stated show state gives no visibility.

A part, a body, or a set names its material. The container field `MaterialLiteral` selects a lead-`2` entity of type `String` and name `Material` (§7.3), whose text is the name of the material. The text `None` states that no material is applied. The material of the part root belongs to the part. The material of a body or a set belongs to each transferred body in it that names no nearer material. A material name on another record, or on a set that holds no transferred body, does not transfer, and the decoder charges `attributes.material-untransferred`.

The object graph of the `CATMaterialCont` container describes the materials. A `MaterialFeature` record is one material, and the text of its `Label` property is the name. A material without that property has its display name. The list `ApplicativeSpecList` of the material holds one `SAMIsotropicMaterial` record, and the list `SonsList` of that record holds the entity with the name `SAMDensity`. Its value is the density in kg/m³. Materials that share a label state its density when their densities are equal. When a named material has a density without a reading, or when the materials of its label differ in the density, the material transfers without a density and the decoder charges `attributes.material-untransferred`.

The list `ApplicativeSpecList` can also hold one record with the second name `RenderingMaterial`, of the class `RenderingMaterial` or `PlasticMaterial`. It states the look of the material in properties (§7.3.3). `DiffuseColor`, `AmbientColor`, `SpecularColor`, and `TransparencyColor` are three reals from 0 through 1: red, green, and blue. `Luminosity`, `Contrast`, `Shininess`, `Reflectivity`, `Transparency`, `Refraction`, and `SpecularExponent` are one real each. The property `Color` does not follow the look of the material. The rendering transfers as an appearance with the diffuse color as its base color and the other values as properties, and it binds to the material and not to the bodies. A rendering without a diffuse color gives an appearance without a base color. A rendering that stores none of these values states no look, and its material has no appearance. The text of the property `Texture` names an image file that the container does not hold. A property that is missing or unset states nothing. A property with another number of reals, or with a color outside 0 through 1, has no reading, and the other properties transfer. A named texture, a property without a reading, and materials of one label that differ in the rendering report `attributes.material-untransferred`.

### 7.5 Outer alias rows

```text
surface_alias_lead := <u32le whose low byte is 01>
                    | 8e 00 00 00
                    | 8f 00 00 00
alias_row         := surface_alias_lead 01 00 04 00 <tag:u32le> <flag:u8>
                     <f1:3B> <f2:u32le> <f3:u32le>
```

The low 24 bits of `tag` are the persistent roster tag; the high byte remains part of the stored word. A literal `01 00 04 00` without `surface_alias_lead` or a complete `alias_group_header` and `alias_group_storage` is not an alias row. The same literal occurs in outer container declarations, counted allocation tables, and framed geometry payloads. A source-closed storage-property member (§7.6) is separate from an alias row. An alias core overlapping a complete `7C02`, `7C08`, or `7C0B` extent is framed field or payload data rather than an outer roster row. Exact lead values `0x0000008e` and `0x0000008f` are ordinal-linked storage forms. `f1[2]` is a one-based `7C09` ordinal in the unique object graph physically contained by the declared `CATPrtCont` stream. An in-range ordinal links the row to that exact record. When the selected record carries an `owner_ref`, the row also links to the corresponding design object. A missing or multiply matching part-container graph, ordinal zero, and values beyond that graph's record population carry no object-record or design-object link. The complete lead, flag, F1, F2, and F3 fields remain attached to the alias row.

Grouped alias rows carry this header before a bounded storage prefix:

```text
alias_group_header := 02 00 <prototype:u32le> <group_id:u32le>
                      00 05 00 01 00 00 00 30 00 00

alias_group_storage := <bit:u8> 00 00
                     | <bit:u8> <bit:u8> 00 00
                     | <bit:u8> 01 00 <word:u32le>
                     | <bit:u8> <bit:u8> 01 00 <word:u32le>

grouped_alias_row := alias_group_header alias_group_storage
                     01 00 04 00 <tag:u32le> <flag:u8>
                     <f1:3B> <f2:u32le> <f3:u32le>
```

Each `bit` is exactly zero or one. `prototype` identifies the node kind and `group_id` identifies the node group. The group's four-byte target allocation slot begins at `f1[2]` and continues through the first three bytes of `f2`; its low byte is therefore also the object-record ordinal. The complete storage prefix remains attached to the alias membership.

A grouped row whose four-byte word immediately before `01 00 04 00` is `01 00 00 00` selects its own persistent surface-roster tag. A grouped row whose preceding word is `00 00 00 00` selects the tag of the unique `01 00 00 00` row with the same exact `(prototype, group_id)`. It selects no surface tag when that group has zero or multiple `01 00 00 00` rows. Other preceding words do not enter this group closure.

---

### 7.6 `CATStorageProperty` member rows

Type-`0x0000008e` FINJPL segments contain storage-property members. A numbered label is `<length+4:u16le> <length:u32le> <ASCII digits[length]> 00 00`. The numbered-label header is six bytes: the inclusive `u16le` length is at offset zero and the `u32le` digit count is at offset two. The two lengths must agree and the digits must end immediately before the row prefix. A direct numbered member has prefix `01 00 00 00`. A nullable surface member has prefix `<state:u32le> 33 01 00 00`, where state `0x00010001` declares a present carrier and state `0x00010000` declares an absent carrier. Nullable members can have an unassigned prefix instead of a numbered label. Both prefixes are followed by this exact twenty-byte core:

```text
storage_member_core := 01 00 04 00 <tag:u32le> <flag:u8>
                       <prefix:2B> <slot:u32le> <tail:5B>
```

The marker is at core offset zero, the stored tag at offset four, flag at offset eight, retained prefix at offset nine, slot at offset eleven, and retained tail at offset fifteen. The direct prefix is four bytes; the nullable prefix is eight bytes, with state at prefix offset zero and discriminator at offset four. The discriminator selects nullable framing; the preceding state selects presence. A present nullable member's stored tag selects its separately serialized surface carrier; an absent member selects no carrier. The production admits analytic and freeform carrier substrates. It supplies no design-history owner or geometric construction.

The complete four-byte slot spans core offsets eleven through fourteen. Its low byte alone is not a record identity. Numbered labels and storage order do not assign face ordinals. The flag, two-byte prefix, and five-byte tail remain unassigned. These members are separate from outer alias rows. A discriminator overlapping a complete framed string is string data; the final `33` byte of `GC.3` followed by `01 00 00` does not form a nullable prefix.


### 7.7 Names of faces, edges, and vertices

A selection of a face, an edge, or a vertex has a record whose class name starts with `Feature`, such as `FeatureREDGE`, `FeatureFEDGE`, `FeatureRSUR`, or `FeatureFSUR`. The field `Label` of the record selects a `BrpRsur` record for a face or a `BrpIRedge` record for an edge between two faces. A `FeatureIntersectionEdge` record selects another selection record with `AreteInit`, and it names the edge of that record. A `FeatureAXIS` record selects the `FeatureFSUR` record of a face with `Support`, and it names the face that has the axis.

A `BrpRsur` record selects one `ShortBrpLocation` record with `_Support`. A `BrpIRedge` record selects the two `BrpRsur` records of the faces beside the edge, with `_LeftSupport` and `_RightSupport` or with the list `_Supports`. The lists `_Limits`, `_BeginLimits`, and `_EndLimits` hold the faces that limit the selected part. For a selection that a feature reads, their exact meaning is not settled. The decoder states the edge or face without them, and the part reports `design.pick-limits-unread` (DI-4565D). A selection of the current geometry uses the `_Limits` list of a `BrpRsur` record as given below.

The other selections have these records:

| Selection | Label record | Element |
|---|---|---|
| `FeatureFVERTEX` | `BrpVertex`, with two or more `BrpRsur` records in `_Supports` | the vertex where the faces meet. A `BrpBRedge` record in the list is a border edge that ends there. The name does not have it, and the part reports `design.name-form-assumed` |
| `FeatureWIREFVERTEX` | `BrpVertex`, with two `BrpRsur` records in `_Supports` | the one point record that the fields `StartPoint` and `EndPoint` of both sketch elements share |
| `FeatureWIREREDGE` | `BrpWire`, with one `_Support` | the sketch element, or the edge of a curve feature |
| `FeatureBORDERREDGE` | `BrpBRedge`, with one `_Support` | the sketch element that makes the border edge, or the border edge of a feature |
| `FeatureBORDERFVERTEX` | `BrpBRedge`, with one `_Support` | the sketch point that makes the border vertex, or the border vertex of a feature |

A `_Support` and each `BrpRsur` record select one `ShortBrpLocation` record.

**Label.** The property `_Label` of a `ShortBrpLocation` record is an ASCII text:

```text
label := "2" node
node  := "(" letter ["," key] ref* node* ref* ")"
ref   := "#" <hexadecimal number>
```

The nodes have the numbers 1, 2, and so on, in the order in which they open. A node derives from its child nodes. A `ref` adds an earlier closed node as a further child. The letter `E` takes the next record of the list `_SpecList`, in the order in which the nodes open. The letter `S` takes none and is one face that the children merge into. The letter `T` takes none and wraps a sheet-metal thickness node with the key `0`, `1`, or `2`; it needs at least one child. When `T` wraps one `E` node with an empty key, the key of `T` applies to that node. When that `E` node already has a key, the decoder keeps the key of `E` and marks the name assumed. A `T` node with more than one child has no reading. A label is read only when its nodes use the complete list.

**Record tree.** A `ShortBrpLocation` or `BrpLocation` record without a `_Label` is the first node of a tree of records, and each record is one node. The node has the meaning of a label node. The object record of a node is an inline body with two groups of identity tokens:

```text
object := [10] [FE] <owner> 82 schema group group 06
group  := <count> <identity>{count}
entity := 03 <field> <member> EA <identity:u32le> 82 81 00 82 [80 <u32le> 00]
          schema 81 81 81 81 <count> <octet>{count} ...
schema := <outer> <field>
```

The first group holds the record that makes the entity of the node. An empty group is the letter `S` of a label. The second group holds the records of the child nodes. The entity record holds the key: each octet is one identity token, and the octets have the form of a `key` of the naming report. The two schema pairs are equal, and the first `<field>` of the entity record is the second selector of the pair. A node whose first group holds the null identity `FE` has no reading.

A record of the class `Solid` or `SurfaceSolid` in the list stands for the feature that owns it. A record of the class `CATSm_ExtrudedHolePunch` owned by a `CATSmd_Stamp` whose `Stamp_Punch` selects it stands for that `CATSmd_Stamp`. A record of the class `MechanicalShapeFeature` with second name `InternalPattern` owned by a stated pattern (`RectPattern`, `CircPattern`, or `UserPattern`) stands for that pattern (also when referenced through its owned `Solid` or `SurfaceSolid`). A record for a feature copy inside a `GenerativeTool` (or a `Solid` or `SurfaceSolid` owned by one) stands for the pattern that owns that `GenerativeTool` when the node has no key and at least one child. When the owning pattern is a `Mirror` and the node has a key or no child, the copy's same-graph persistent head identity selects its seed feature (which must share the copy's class and appear in `ListSpec` or `Item` of that `Mirror`), and the node names instance `[1]` of the seed entity under the `Mirror`. When the owning pattern is a one-dimensional `RectPattern` whose seed is the first instance (`Line1` present, `Line2` absent or `Nb2` equal to `1`, `Nb1 >= 2`, `i` and `j` absent or equal to `1`) and the node has a key or no child, the copy's same-graph persistent head identity selects its stated seed feature (which must share the copy's class and appear in `ListSpec` or `Item` of that `RectPattern`); the copy must appear once in the `GenerativeTool`'s `_FtrList` among copies sharing that class and seed, the total count of such copies must equal `Nb1 - 1`, and the node names instance `[p]` (or `[p, 0]` when `Line2` is present with `Nb2` equal to `1`, where `p` is the copy's 1-based ordinal among those copies) of the seed entity under the `RectPattern`. A sketch owned by such a `Mirror` or `RectPattern` copy, or directly by a `RectPattern`'s `GenerativeTool` with its seed sketch listed in `ListSpec` or `Item`, resolves its keyed element through its same-graph persistent head identity to the seed sketch of the same class. A record of the class `CATSHM_FeatForTopoStorage` stands for the unique feature whose `_FtrList` holds it. A node of a sketch is the element of that sketch whose last `ReportName` integer is equal to the key. A node of a sketch without a key and with one projected, intersected, silhouette, or offset set child is the unique decoded element of that set. A node without a key whose class is a projected, intersected, silhouette, or offset set is the unique decoded element of that set. A node of a feature is a face:

| Class of the feature | Key | Children | Face |
|---|---|---|---|
| any | none | none | a face that the feature generates |
| any | none | one face | that face, which the feature changes |
| `EdgeFillet`, `TritangentFillet`, `FaceFillet`, `Chamfer`, `CATSmCorner`, `CATSmChamfer` | none | two or more faces | the blend or the chamfer of the faces |
| another body feature, a sheet-metal feature, a Boolean, or a pattern | none | two or more faces | one face that the children merge into |
| `CATSmd_Wall`, `CATSmCutOut` | none | one sketch element | a face generated from the element |
| `CATSmCutOut` | none | one unassumed face and one sketch element | a partial face generated from the element (the cut face is omitted) |
| `Rib`, `Slot` | `0` | one profile sketch element and one or more path curves or elements | a side face with role `catia:key:0`, partial (the paths are omitted; two sketch elements or multiple path sources require `Profile` or `ExtendedProfile` to select the unique profile element, and no path entity may be assumed) |
| `GSMLoft` | none | two or more sketch elements or unassumed edge or face entities (at least one decoded sketch element) | a face generated by the loft, partial (the section, guide, and support generators are omitted) |
| `Pad`, `Pocket` | `0` | one sketch element | the side face of the element |
| `Pad`, `Pocket` | `1` | none | the cap at the start limit |
| `Pad`, `Pocket` | `2` | none | the cap at the end limit |
| `CATSmd_Wall` | `0` | none, one sketch element, or one face | the side face of the wall |
| `CATSmd_Wall` | `1` | none or one face | the profile-plane face of the wall (`Start`) |
| `CATSmd_Wall` | `2` | none or one face | the offset face of the wall (`End`) |
| another sheet-metal feature | `0` | none, one sketch element, or one face | a side face of the feature |
| another sheet-metal feature | `1`, `2` | none or one face | a sheet face with role `catia:key:1` or `catia:key:2` |
| `Shell`, `ThickSurface` | a number | one face | the offset of that face |
| `Shell`, `ThickSurface` | a number | two or more faces | the offset of the merged face |
| `RectPattern` | `i-j` | one face | the copy of the face at step `i` of `Line1` and step `j` of `Line2` |
| `RectPattern` | `i-j-k-l` | one face | when the pattern's unique seed is another `RectPattern`, the outer copy at step `(i, j)` of the inner copy at step `(k, l)` (or of the seed face directly when `k` and `l` are both `0`) |
| `RectPattern` | `r-i-j` | one unindexed `Skt2DWire` owned by the pattern's unique `Hole` seed | the copy at step `(i, j)` of the face generated by that `Hole` with role `catia:key:<r>` |
| `CircPattern` | `i-j` | one face | the copy of the face at radial step `i` and angular step `j` |
| `UserPattern` | `n-0` | one face | the copy of the face at the 1-based position of `n` in `InstanceNumberList` (matching `VertexList`, where `n >= 1` appears once and `InstanceNumberList.len() == VertexList.len()`) |

A node of an `AxisSystem` without children is a plane of the system: key `1` is the XY plane, `2` is the YZ plane, and `3` is the ZX plane. An edge between two of these planes is the axis in which they meet, and a vertex of the three planes is the origin.

For a selection of a wire or a border, the outer nodes are edges or vertices:

| Class of the feature | Key | Children | Edge or vertex |
|---|---|---|---|
| any other than a point or a plane | none or a number | none | the one that the feature makes with that number |
| any other than a point or a plane | a number | one sketch element | the one that the feature makes from the element |
| `GSMTranslate`, `GSMRotate`, `GSMSymmetry`, `GSMScaling`, `GSMProject`, `GSMNear`, `GSMTrim`, `GSMSplit`, `GSMAssemble`, `GSMExtract`, `GSMBoundary`, `GSMExtrapol` | none | one edge, vertex, or sketch element | that one, which the feature changes |
| `RectPattern`, `CircPattern` | `i-j` | one edge or vertex | its copy, as for a face |
| `RectPattern` | `i-j-k-l` | one edge or vertex | its copy from a nested `RectPattern`, as for a face |
| `UserPattern` | `n-0` | one edge or vertex | its copy at the 1-based position of `n` in `InstanceNumberList` (matching `VertexList`, where `n >= 1` appears once and `InstanceNumberList.len() == VertexList.len()`) |

A number has no known role for the other features, and the face transfers with the role `catia:key:<number>`. The steps of a `RectPattern` or `CircPattern` count from its seed. They are read only when the seed is the first instance. The number `n` of a `UserPattern` is mapped to its 1-based position in `InstanceNumberList` to match the pattern's `VertexList` order.

A key of `*` and an uppercase hexadecimal number without leading zeros is the integer key of a member in the naming report. A node with such a key, or with a decimal key without leading zeros, of a body that has one stored `Solid` is that entity of the solid, such as a face of an imported solid. A node with a `*` key of a `GSMBiDim` (face, edge, or vertex), a `GSMMonoDim` (edge or vertex), or a `GSMZeroDim` (vertex) is that entity of the stored result. The name of such an entity is the stored feature and the number. A body without one stored `Solid` has no feature for the face, so the face has only its native name. A selection of it finds the current face that has the same body and the same key.

**Assumed forms.** These nodes have an assumed reading:

| Node | Element |
|---|---|
| a `Feature*` selection record without a key, and with one child | the child |
| a `Feature*` selection record without a key, for a face, with two or more faces as children | one face that the children merge into |
| a `Feature*` selection record, a `GSMSplit`, a `GSMTrim`, or a `GSMIntersect`, for an edge, with two faces as children | the edge between the faces |
| a `Feature*` selection record, for a vertex, with two or more faces as children | the vertex where the faces meet |
| a body with one stored `Solid`, without a key, and with one face as child | that face, which the solid takes |
| a pattern with a number as key, and with faces as children | one face that the children merge into |
| a feature that makes new entities (including a sheet-metal feature), with children that the tables above do not have | the entity that the feature makes with the key from one child |

The kind of a child follows from its class: a wireframe feature makes edges, a point makes vertices, and a `Feature*` record has the kind of its selection. Another child has the kind of its parent. The children of a node that cuts elements or that selects an edge or a vertex by several children are faces.

The one child of the last row is the profile that a `GSMPositionTransfo` record puts in place, or else the element of the profile sketch (`Profile` or `ExtendedProfile`), or else the one element of a sketch, or else the only child. Where none of them applies, the name has no child. A name with an assumed form, other than a selection record with one child, reports `design.name-form-assumed`, and no current face takes it as its name.

**Partial names.** A name is partial when it leaves out a child of the last row, or a sketch element that is not known. The element is not known when the node of the sketch has no key, as for a projected element, or when the sketch does not state the element. More than one entity can have a partial name. A label with a partial name takes the later features of a member of the naming report only where every member of the report is read and one member makes all the entities of the report with this name. A selection or a current face with a partial name reports `design.name-form-assumed`.

Other keys and other sets of children have no reading (DI-4565E).

**Naming report.** One `FINJPL` segment stores the naming report of a part. The report follows the property table of the segment, whose length is the type word:

```text
report  := version:u16le 01 last:u32le [u32le] results:u32le result{results}
           members:u32le member{members}
result  := row body [flag:u8] members:(u16le | u32le) <member:u32le>*
           [extras] tags [sources:u16le <result:u32le>*] [u32le]
member  := row <result:u32le> sources:u16le <member:u32le>* <u8> key key
           [<u8> [u8] extras] tags [00]
extras  := count:u16le <u32le>*
tags    := count:u16le (kind:u16le [tag:u32le])*
key     := length:u16le value[length]
```

The optional `u32le` of the report is present from version 16. The flag and the `extras` of a result, and the bytes and the `extras` after the keys of a member, are present from version 10. The flag has no known meaning. The last byte of a member is present from version 11, and an earlier version stores it or leaves it out. The member count of a result is a `u16le` before version 11 and a `u32le` from version 11. The sources of a result are present from version 12, and its last `u32le` from version 13. The second byte after the keys is present from version 15. A tag is present only for the kind 4. A value of length 4 is an integer. A longer value is a `u32le` count, and then that number of characters or that number of `u32le`. A list of integers has no neutral name. The first `key` of a member is its key. The second one has no known meaning. The versions 7 through 16 are read. A segment is a naming report when, after the property table, its third byte is 01, its result count is not zero, and its first row has the kind 2.

Each row opens with 10 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `u16le` | row kind: 2 for a result, 3 for a member |
| `+2` | `u32le` | row identity |
| `+6` | `u32le` | length of the row body |

The body of a result opens with 15 bytes:

| Offset | Bytes | Meaning |
|---|---|---|
| `+0` | `u8` | 0 or 1, without a known meaning |
| `+1` | 8 bytes | time as `u32le`, and four bytes without a known meaning |
| `+9` | `u16le` | 4 |
| `+11` | `u32le` | entity identity of the record that has the result |

Each row body ends exactly at its stored length. A member is one node of a name: the entity of its result, its key, and its sources have the meaning of the record, the key, and the children of a label node. A member of a `GSMTranslate`, `GSMRotate`, `GSMSymmetry`, `GSMScaling`, `GSMProject`, `GSMNear`, `GSMTrim`, `GSMSplit`, `GSMAssemble`, `GSMExtract`, `GSMBoundary`, or `GSMExtrapol` result with no own kind and one entity source inherits the kind of that source.

The result of a `Solid` record lists each cell of the solid that its owner feature makes. The sources of that result include the solids that the feature reads. A tag of a member is the kernel tag of a carrier (§5). For a face of an E5 stream, it is the record identity of the face (§9). The last result of a `Solid` record that lists the tag has the current name of the face on that carrier, or of the face with that record identity. Where no `Solid` result lists it, the last other result that lists it has the name.

**Tagged groups.** A tag of a result is the name of the kernel body group that is the geometry of the result. In an allocation journal (§3.1), the tag is the allocation end of the group. In an object stream whose frames have width-4 identity tokens, it is the identity of the group. In an E5 stream (§9), it is the record id of the group. The E5 stream applies only where no stream states a journal.

A group that has the geometry of a point, a line, a plane, or an axis system has one member. The first references of each record lead to the geometry. The table gives the class of each record in a journal and in an E5 stream:

| Record | Journal | E5 | References |
|---|---|---|---|
| group | `5b` | `f4` | its members |
| point set | `64` | `0c` | the vertices |
| wire | `5c` | `f6` | the edges |
| sheet | `61` | `08` | the faces |
| vertex | `5d` | `fe` | a roster, or one incidence |
| edge | `5e` | `ff` | the curve map, the start vertex, the end vertex, and two incidences; an addressed edge can omit the curve map |
| face | `5f` | `00` | first the surface |
| roster | `05` | `0d` | the incidences of a vertex |
| point | `02` | `0a`, `0b` | none; three `f64le` coordinates |
| incidence on a surface | `04` | `0c` | the surface; then the two `f64le` chart coordinates |
| incidence on curves | `06` | `0e` | the curves; then the stations |
| curve map | `24`, `25` | `c0` | first the curve whose parameter the map has |
| plane | `27` | `c8` | none |
| line | `0e` | `64` | none |
| line in a chart | `18` | `96` | the surface |
| circle in a chart | `19` | `97` | the surface |

- **Point:** the member is a point set, and its first vertex has the position.
- **Line:** the member is a wire with one edge. The line runs from the start vertex to the end vertex.
- **Plane:** the member is a sheet with one face, and the face lies on the plane. The normal is the cross product of the two chart directions of the plane. In an E5 stream, the face is a template record.
- **Axis system:** the member is a sheet with one face on each of the three planes that open the six records before the group (§3.1). The normals of these planes are the Z, X, and Y axes in that order, and the origin of the first plane is the origin.

All incidences of one vertex give one point. The stations of an incidence on `n` curves have one of these forms:

- `80 <value:f64le>{n-1}`, with an optional last byte: the values belong to the last `n-1` curves;
- `(<80+n:u8> | <n:u32le>) (<value:f64le> <arc>){n}`, with an optional last byte, where `<arc>` is a compact integer or a `u32le`: one value for each curve. The count can be absent when `<arc>` is a `u32le`;
- `84` or `88` for two curves: the upper or the lower end of the range of the second curve.

A value is a parameter of its curve. The circle in a chart has the parameter arc length. A point whose curves are all splines or circles in space is not read.

**Bodies.** The kernel tag of a face is the tag of its carrier in a standard population, the identity of the face record in an E5 object stream (§9), and the allocation address after the class-`5f` face record in a consolidated journal (§3.1). A transferred body is the last result whose members have the tags of all its faces. That result belongs to the feature that owns its `Solid` or `SurfaceSolid` record, or to the feature that the entity of the result is. A body with a face without a tag, and two bodies that share a tag, have no result by this rule.

A `Solid`, `GSMBiDim`, `GSMMonoDim`, or `GSMZeroDim` feature names each body of a current state that is its result. Where a body that lists a `Solid` record lists no other member that makes or changes material, the current solid of that body is the result of the record. Where only the count of solids joins the solid to that body, the part reports `design.stored-result-assumed`. A stored result that a later feature changes, that a Boolean absorbs, or that has no transferred body names no body, and the part reports `design.stored-result-unlinked` (DI-4565K).

**Transfer.** A label does not have the features that only changed a face. A selection of a body feature names a face of the state that enters the feature. A sketch or a feature that makes no material reads the state that enters the first body feature that depends on it or that owns it. It reads the current state when no body feature does. A report before version 12 does not tell which solid a feature reads, so a selection of a body feature has only its label there. When the members of that state with the label have one name, that name transfers, with the features that changed the face. In all other cases the label transfers without them. An edge between two faces transfers by the two faces beside it, and a label with the same face two times is not read. A vertex of faces transfers by its faces. An edge or a vertex of a wire or a border transfers by its own node. The name states the face that the source selects. It does not state that the current body still has that face.

**Selection of the current geometry.** An annotation or a property applies to the faces and the edges of the current body. Its selection finds each current face whose member of the naming report has the same stored name. A stored name is the record that makes the entity, the key, and the stored names of the sources in order. The comparison does not need the meaning of a key. These rules make a label and a member comparable:

- an entity with an empty key and one source keeps the name of the source, unless the source is a sketch or a `Skt2DWire` record;
- an entity with an empty key and several sources, made by a body feature, a pattern, or a Boolean, or without a maker, has the set of the names of its sources. A source that is such a set adds its members;
- the key of a `T` node applies to its one child `E` when that child has an empty key. Another `T` node has no stored name.

Several current faces have one stored name when a later feature divides a face. A `BrpRsur` record without limits selects all of them. A record with the list `_Limits` selects one piece. A piece is a group of faces with the stored name that shared edges connect. It is the one piece that shares an edge with a face of each limit; when no piece or more than one does, the selection finds nothing. A `BrpIRedge` record without limits selects the edges between a face of one side and a face of the other side, where these edges are one connected chain. A `BrpRsur` record whose label is one node with an empty key, made by a plane feature, selects that plane.

The faces of the current body transfer in the name table with their tag and, where it is read, their name. The part uses the single valid naming report that has a `Solid` result, or, when none has one, the single valid naming report, using its other result rows in reverse order. A selector result (`Feature*FSUR`, `Feature*RSUR`, `Feature*REDGE`, `Feature*FEDGE`, `Feature*FVERTEX`, or `Feature*IntersectionEdge`) whose member has no key and no source does not shadow another member with the same tag; the decoder keeps it only as a fallback when no other member carries that tag. A face that no feature makes has only the tag. A name that is not read stays native, and so does the name of a face of a body that no result of the history holds; the part reports `design.names-unstated` (DI-4565E). A name also stays native when it mentions a feature on which the current state does not depend. A part has no name table when more than one valid naming report has a `Solid` result, or when none has one and the part holds more than one valid naming report. The part reports `design.names-unstated` for these reports, and for each naming report that has another version or a row that does not close.


## 8. Zero-entity `a9 03` variant

Let `D` be the outer `directory_offset` and let `[Q, M)` be the outer preamble
defined in §3.3. The zero-entity record stream is `[Q, M)`. A record is in
the stream only when its complete logical extent ends at or before `M`. Bytes
before `Q`, and bytes at and after `M`, including later FINJPL segments and
`[D, EOF)`, cannot define zero-entity records.

Record framing `a9 03 XX YY <payload[YY+8]>`, `record_length = YY + 12`;
records reference each other by **one-based global record ordinal** into the
`a9 03` stream.

Unframed `05 08 01` coordinate rows lie outside every declared record extent and outside the extended logical extents of support records whose inline data continues past the nominal frame. Marker-like bytes within either extent are record payload, not vertex rows. Logical vertex coordinates derive from lifted support endpoints after the support-occurrence and vertex-incidence registries resolve. Unframed coordinate rows remain unbound while those registries are unresolved.

Record families: `5f 0c` face (24 B), `5e 1a` edge-stride (38 B), `62 xx` edge-loop, `06 38` coedge (68 B, two per edge), `5d 06` vertex marker, `25 69` edge side-pair header, `21 71` curve-support-on-surface, `27 6a` plane, `28 8a` cylinder-family, `29 b8` cone-family, `2b c8` circle/arc/torus, `34 c8`/`34 5e` bspline carriers, `05 0b/10/15` vertex-incidence.

A `29 b8` cone stores origin, reference direction, axis, stored polar angle, and reference radius. The stored polar angle is the complement of the half-angle. The reference radius is finite and nonnegative. A zero reference radius places the origin at the apex. A negative radius is refused. The half-angle lies strictly between zero and `π/2`.

- **`62xx` loop** has count byte `0x81+2e` at `+12`, followed by alternating tagged `u32le` lanes `A[0], Q[0], ..., A[e-1], Q[e-1], T`. The even lane satisfies `A[j] = T − g − j` for positive gap `g`; every `A[j]` is nonterminal. Each `Q[j]` is a backward record distance from the loop ordinal `L` to the physical-edge `5e1a` ordinal `E = L − Q[j]`. The trailer is `0x80+e`, one loop-class byte, `ceil(3e/8)` packed sense bytes, then `01`. Loop class `0x50` is inner (hole); `0x41`/`0xc1` is non-inner. The `0x50` count equals the hole count. The outer loop is first, followed by inner loops in ascending terminal-id order.
- A `5fxx` face record contains `10 01 00 00 00` at `+7`, count byte `0x80+n` at `+12`, `n` nonzero tagged `u32le` allocation values `[R0, R1, ..., Rm]` from `+13` at stride 5, and terminal control `03` or `05`. Terminal `05` means positive face orientation relative to the underlying surface; `03` means negative orientation. The outer loop must have class `41` for `05` and class `c1` for `03`. A mismatch invalidates the complete face-to-loop binding. It defines positive ordered loop terminals `T[j] = R0 - R[j+1]`. The complete face roster aligns positionally with the complete surface-support-run roster. Concatenate loops in face-record order and each loop's members in serialized order. For an owned `21xx` support occurrence with nonzero local slot `s` at `+12`, its first-lane loop member is `A = T - s`. `A` identifies a face-local support occurrence rather than a global `0638` identifier.
- Within one aligned face, every loop member binds to the unique owned `21xx` occurrence whose local slot is `T - A`. The member-to-support binding exists only when it is a bijection over the face's complete support run; a missing slot, repeated slot, repeated occurrence, or unused support leaves the complete face binding absent.
- **Coedge sense** is a packed 3-bit-per-coedge stream after the reference lane: code 7 = forward and code 2 = reversed relative to the stored edge direction. The `0638` `(1,2)` byte identifies the positional twin; the `62xx` stream stores orientation.
- A `2569` side-pair header supplies base columns `[B0, B1]`. Its two following `0638` records carry side numbers `1` and `2` and store the allocation pair `(B0 + side, B1 + side)`. This pair identifies an oriented use in the `2569`/`0638` topology namespace and does not directly address a `21xx` support or `05xx` vertex item.
- A `5e1a` edge-stride record contains the fixed tagged-one prefix `10 01 00 00 00` at `+7`, five nonzero tagged `u32le` allocation values `[T,X,Y,T−1,T−2]` at `+12,+17,+22,+27,+32`, and terminal byte `21` at `+37`. At physical-edge ordinal `E`, the backward distance `T` selects header ordinal `H = E − T`. The fourth and fifth distances select its side-one and side-two `0638` records at `U1 = H + 1` and `U2 = H + 2`. `X` and `Y` select persistent `5d06` vertex owners at `V1 = E − X` and `V2 = E − Y`. A `2569` header contains `10 01 00 00 00` at `+7`, count byte `82` at `+12`, and its base columns `[B0,B1]` as tagged `u32le` values at `+13,+18`. Each immediately following `0638` record contains the same tagged-one prefix at `+7`, count byte `83` at `+12`, its side number at `+13`, and two nonzero tagged allocation values at `+18,+23`.
- The face-local support occurrence for side one is the unique loop member whose `E = L − Q` and `A − Q = T + B0`. Side two uses `A − Q = T + B1`. These joins must cover the complete support roster, with one occurrence per use and two uses per physical edge.
- Vertex-incidence families `050b`, `0510`, and `0515` contain the tagged-one prefix at `+7`, count bytes `82`, `83`, and `84` at `+12`, and respectively two, three, and four nonzero tagged allocation values from `+13` at stride 5. Each incidence is immediately followed by an 18-byte `5d06` vertex-owner record containing tagged-one values at `+7` and `+12` and terminal byte zero at `+17`. At incidence ordinal `I`, each stored distance `D` selects use ordinal `U = I − D`. Its vertex owner has ordinal `V = I + 1`. This owner must also equal `E − X` for side one or `E − Y` for side two. Equivalently, `D = T − R − side − 1`, with `R = X` or `Y`. Each use occurs in exactly one incidence lane. Side one selects raw lifted endpoint zero; side two selects raw lifted endpoint one. All lifted endpoint contributions to one owner agree within `2e-3` mm. No stored field is known to mark a closed edge. The reader assumes that `X = Y` states one: it takes such an edge when both lifted endpoints of each use lie at the one owner and each support curve ends where it starts, takes the direction of the curve from the stored support parameters and the sense of the second use from the tangents at the owner, and reports the edge with `topology.zero-entity-closed-edge-assumed`. The incidence binds the owner only when this complete production closes.
- The terminal ownership hierarchy is three consecutive records. A `6142` face-roster root contains `10 01 00 00 00` at `+7`, count byte `0x80+n` at `+12`, and the descending allocation sequence `n,n-1,...,1` as tagged `u32le` values from `+13` at stride 5. Its logical extent continues beyond the nominal frame through the 11-byte trailer `00 01 c0 ff ff 3f 00 00 00 00 03`. The immediately following `6006` shell root contains the tagged-one prefix, count byte `81`, and tagged allocation `1`. The following `6508` body root has the same one-entry allocation and terminates `05 0d`. This hierarchy binds the complete face roster to one shell and that shell to one body. The shell and body payloads are fixed, and the triple stores no candidate number, parent reference, or active state. A zero-entity range with more than one complete triple selects no ownership root; its candidates remain native.
- **Carrier run = per-face surface:** a carrier (`276a`/`288a`/`29b8`/`2bc8`) followed by a maximal run of `21xx` supports; face order aligns 1:1. Surface kind is in the payload f64, not the tag.
- **Zero-entity edge carrier:** a `21xx` coedge's f64 tail is `(u0,v0,u1,v1)` on its owner-run carrier. Lift per kind: plane direct-UV; cylinder `θ=u/radius`; circular cone `P(u,v)=origin+v·cos(half_angle)·axis+(radius+v·sin(half_angle))·(cos(u)·ref+sin(u)·(axis×ref))`; torus `θ=u/R` and `φ=v/r`; NURBS by direct tensor-product evaluation. The two lifted UV pairs define the edge endpoint coordinates. Bspline carriers `34c8`/`345e` store the **full NURBS pole grid inline** (`34c8` 7×7 @+167, `345e` 5×7 @+141).
- **Physical edge carrier from radial supports:** either radial `21xx` occurrence supplies the physical edge's 3D carrier. A plane support maps every UV NURBS pole affinely through the plane frame and preserves degree, knots, weights, and periodicity. A constant-U cylinder or cone support maps to a line; a constant-V cylinder maps to a circle; a constant-V cone maps to a circle or ellipse according to its carrier ratio. Constant-U and constant-V torus supports map to meridian and latitude circles. A constant-U or constant-V support on a tensor-product NURBS surface contracts the fixed-direction basis in homogeneous coordinates; the varying direction's degree, knots, and periodicity become the curve representation. The physical edge retains this carrier when its opposite radial occurrence uses a support family without inline poles.
- A physical edge with two radial `2191` occurrences is the intersection of the two owner-run surfaces. Both occurrences store cubic UV pcurves on the same increasing parameter interval. The two surface-evaluated traces are approximation caches of that intersection and may differ in model space; neither trace replaces the two-surface construction.
- A `34c8`/`345e` carrier stores distinct U knots, tagged U multiplicities, two tagged V-dimension words, a one-byte V marker, distinct V knots, tagged V multiplicities, a three-byte pole marker, then the row-major f64 XYZ pole grid. The grid continues past the carrier's nominal framed length. Degrees are `first_multiplicity-1`; control counts are `sum(multiplicities)-degree-1`.
- Packed loop sense orients each lifted endpoint pair. A complete oriented endpoint tape exists only when consecutive occurrences satisfy `end[j] = start[(j+1) mod n]` within `2e-3` mm. A single unlifted occurrence between two lifted occurrences has endpoints `[end[j-1], start[j+1]]`; two or more unlifted occurrences leave the tape absent. Each pcurve support also retains the surface point evaluated at the midpoint of its bounded pcurve parameter interval. Persistent edge and vertex identities come from the complete allocation joins. Equal coordinates alone do not establish either identity.
- Every face has exactly one outer loop. Outer-loop class `0x41` gives forward face sense and class `0xc1` gives reversed face sense. Class `0x50` marks an inner loop. For non-seam boundaries, the packed occurrence senses produce positive UV winding for `0x41` and negative UV winding for `0xc1`; the class remains authoritative when a periodic seam makes the signed UV area zero.
- **`2bc8` carrier kind:** `major≠minor` is a torus. `major==minor` is a degenerate horn torus.
- Edge curve kind: two coaxial surfaces of revolution intersect in circles (exact theorem); a plane cuts a cylinder in a circle (⊥), lines (∥), or ellipse (oblique): classify per `|cos∠(plane_normal, cyl_axis)|`.

The `5e1a` edge-stride, `0638` coedge-twin, `2569` side-pair header, and `2171` support head have the layouts described above. The `2171` f64 tail stores `(u0,v0,u1,v1)` at `+93`, `+101`, `+109`, and `+117`.

Inline support pcurves share a clamped NURBS grammar. Distinct f64 knots are followed by equally many tagged `u32` multiplicities; `degree = first_multiplicity - 1`, `control_count = sum(multiplicities) - degree - 1`, and the full knot vector repeats each distinct knot by its multiplicity. Pole pairs follow the final multiplicity token. The families are:

| Tag    | Distinct knots        | Multiplicities             | Pole start | Degree/control count | Weights                          |
| ------ | --------------------- | -------------------------- | ---------- | -------------------- | -------------------------------- |
| `2145` | `+67..+107`, stride 8 | `+115..+140`, stride 5     | `+145`     | 3 / 12               | none                             |
| `2171` | `+67,+75`             | `+83,+88`                  | `+93`      | 1 / 2                | none                             |
| `2172` | `+67..+115`, stride 8 | `+123..+153`, stride 5     | `+158`     | 3 / 14               | none                             |
| `2191` | `+67,+75`             | `+83,+88`                  | `+93`      | 3 / 4                | none                             |
| `2199` | `+67,+75`             | `+83,+88`                  | `+93`      | 2 / 3                | three f64 values after the poles |
| `219f` | `+67..+123`, stride 8 | `+131..+166`, stride 5     | `+171`     | 3 / 16               | none                             |
| `21d6` | `+67,+75,+83`         | `+91,+96,+101`             | `+106`     | 2 / 5                | five f64 values after the poles  |
| `21e8` | `+67,+75,+83,+91,+99` | `+107,+112,+117,+122,+127` | `+132`     | 3 / 7                | none                             |

The pole coordinates use the carrier's native parameter units. Neutral IR conversion is `(u/r,v)` for cylinders, `(u,v cos α)` for cones, `(u/R,v/r)` for tori, and identity for planes and NURBS surfaces. The first and last neutral poles equal the support endpoint pair. `2118` is degenerate and has no pcurve payload. A radial `2118` pair owned by a plane and torus defines their intersection branch. The plane normal is perpendicular to the torus axis. Let `d` be the signed plane offset from the torus center, `R,r` the torus radii, `φ` the torus minor angle, and `q` the in-plane transverse coordinate; the branch satisfies `ρ=R+r cos φ`, `q=±sqrt(ρ²-d²)`, and axial coordinate `r sin φ`. The endpoint signs select `±`, and the edge occupies the shorter monotone `φ` interval between its endpoints. The `2145`, `2172`, and `219f` logical records own the 256 bytes following their nominal frames. Their logical lengths are respectively 337, 382, and 427 bytes; the continuation contains the remainder of the inline row-major f64 `(u,v)` pole array.

---

## 9. E5 `0D 03` stream variant

Framing `E5 0D 03 <cls> <sub> <payload_size_u16le> 00 00 <record_id_u32le> <payload>`, stride `payload_size + 13`, from the preamble or the strongest FINJPL walk. The kind byte at record `+2` is `0x03`, `0x13`, `0x43`, or `0x53`. The four kinds share the stride and the payload layouts of each class. A `E5 0D 83` or `E5 0D C3` frame is a template record: it has the same stride and is not a record of the model. A template frame that starts at the end of the previous frame is skipped whole; a template marker elsewhere is payload. No two records of one stream have the same record id. The carriers of the connectors of a product use other kinds (§3.7.8).

A reference token is a byte mask followed by the selected bytes of the value. Bit `0x80` set gives the value `b−0x80` with no further byte. Otherwise bits `0x08`, `0x10`, and `0x20` select the value bytes 0, 1, and 2 in that order, and a byte that is not selected is zero: `08 <b0>`, `10 <b1>`, `18 <b0> <b1>`, `20 <b2>`, `28 <b0> <b2>`, `30 <b1> <b2>`, and `38 <b0> <b1> <b2>`. Every reference of an E5 record admits every token. The face count of a class-`0x08` root, the member count of a class-`0x09` loop, and the repeated edge count of a loop use the same token.

Classes: `0x01` body, `0x00` advanced face, `0x08` datum/template face, `0x09` edge loop, `0x0d` reference bundle, `0x0e` parameter-bound, `0x6e` parallel offset curve, `0x78` jet curve in model space, `0x82` NURBS curve in model space, `0x96`/`0x97`/`0x98` UV line/circle/ellipse pcurve, `0x9b` chart-function pcurve, `0xa0` complex/spline pcurve, `0xaa` NURBS pcurve, `0xc0`/`0xbf`/`0xc1` boundary/intersection curve support, `0xc8`/`0xc9`/`0xca`/`0xcb`/`0xcc` plane/cylinder/cone/sphere/torus carrier, `0xd2` extrusion surface, `0xd3` revolution surface, `0xd4` referenced NURBS surface, `0xd6` offset result, `0xd7` offset surface, `0xd8` rolling-ball jet carrier, `0xe7` tensor-product NURBS carrier, `0xf1`/`0xf4` surface wrapper, `0xf4` referenced analytic surface, `0xf2` plane wrapper, `0xf3` ruled surface, `0xfe` vertex, `0xff` trimmed edge-use.

A class-`0xf1` surface wrapper payload is `85` and five reference tokens followed by a 28-byte tail `kind:u16le flag:u16le scalar:f64le sense0:i16le sense1:i16le extra:f64le mark0:i16le mark1:i16le`. Token width sets the payload length. The first reference names the underlying surface. Kind `1` selects a class-`0xc9` cylinder, kind `2` a class-`0xcc` torus, and kind `3` a class-`0xcb` sphere. The scalar is that carrier's radius: the cylinder radius, the torus minor radius, or the sphere radius. The second and third references name the two bounding surfaces. The fourth and fifth references name the pcurves. Those pcurves store the class-`0xf1` record id and evaluate on the underlying surface. The result-body walk uses the first reference only when the kind selects that reference's class. Kind `4` selects a class-`0xd8` rolling-ball carrier whose stored radius is the scalar. A pcurve on that carrier stores `U_native` as the spine parameter `t` and `V_native` as the arc length `r·s`, with `0 ≤ V_native ≤ r`, so the neutral chart scale is `(1, 1/r)`. A kind that does not select the first reference's class is not a result-body join. A standard freeform face tag that equals the class-`0x00` face id therefore has an exact carrier join when that first reference names an admitted E5 surface class. A class-`0xf1` payload can store six references and the same 28-byte tail, or seven references and a 22-byte tail that starts with the same kind word. The first reference and the kind have the same meaning in these forms. The other references do not enter the result body. A payload with eight references is unread (E5-4565D). An unsupported underlying class does not acquire analytic geometry through this wrapper. A standard freeform face tag that equals a class-`0x00` face id also has an exact carrier join when that face names one class-`0xe7` surface, or one direct class-`0xd2` extrusion or class-`0xd3` revolution. The named class-`0xe7` surface transfers when its limits lie inside the knot domain. A face on a surface whose record is not in the settled form reports `geometry.e5-nurbs-form-assumed`, as in a result body (E5-11). On this standard freeform join, a class-`0xd2` extrusion also admits a class-`0x66` ellipse profile in model space: payload `80 center:f64le[3] u_axis:f64le[3] v_axis:f64le[3] r_u:f64le r_v:f64le lo:f64le hi:f64le one:f64le shift:f64le`, where `u_axis` and `v_axis` are orthogonal unit vectors, `r_u` and `r_v` are positive semi-axes, `lo < hi`, and `one = 1`.

A class-`0xd4` record payload is `81` and one reference and no further bytes. That reference names a class-`0xe7` surface. The record stores no offset. The result-body walk uses the named class-`0xe7` surface. A result face that uses this form reports `geometry.e5-referenced-nurbs` (E5-4565A).

A class-`0xf4` record with lead `85`, five references, and a 9-byte tail uses its first reference when that reference resolves to a class-`0xc8`, class-`0xca`, or class-`0xf3` carrier. A one-reference class-`0xf4` record is not this carrier. A result face that uses the five-reference form reports `geometry.e5-referenced-carrier`.

A class-`0xf2` record payload is `81`, one restricted reference to a class-`0xc8` plane, and 60 further bytes. The result-body walk uses that plane.

A class-`0xd6` record is the evaluated offset of a surface. Its payload is `82`, two restricted references, and the 42-byte tail `distance:f64le kind:u16le first_range:f64le[2] second_range:f64le[2]`. The first reference names the result carrier. The second reference names the base carrier. The result carrier is complete: the pcurves of the face evaluate on it, and the decoder does not apply the distance again. Kind `0` selects a class-`0xd2`, class-`0xd7`, or class-`0xe7` result, kind `1` a class-`0xc9` cylinder, kind `3` a class-`0xcc` torus, kind `5` a class-`0xc8` plane, kind `6` a class-`0xd8` rolling-ball carrier, and kind `8` a class-`0xd2` extrusion over a class-`0x6e` parallel offset curve. Another kind, or a kind that does not select the class of the first reference, is not a result-body join (E5-4565D). The chart of the result keeps the scale of the base chart. A class-`0xc9` result thus stores `mark_u` equal to the result radius divided by the base radius, and a class-`0xcc` result stores the base radii as its chart radii. The tail radius of a class-`0xd8` result is the base radius `r`, and its section radius is `r − sense·distance`.

A class-`0xd7` record is an unevaluated offset surface. Its payload is `81`, one restricted reference to the base surface, and the 40-byte tail `distance:f64le u_lo:f64le v_lo:f64le u_hi:f64le v_hi:f64le`. `distance` is finite, and `u_lo < u_hi` and `v_lo < v_hi`. Its surface is `S(u, v) = S_base(u, v) + distance · unit(S_u × S_v)`. When the base reference names a decoded class-`0xe7` surface, the neutral carrier is `Offset` over that surface. This reading is unconfirmed by independent saves, so a transferred face reports `geometry.e5-form-assumed` (E5-4565D). A class-`0xd7` record whose base is not a decoded class-`0xe7` surface stays unread (E5-4565D).

A class-`0x6e` record is a parallel offset curve used as the profile of a class-`0xd2` extrusion. Its payload is `81`, one restricted reference to the base profile support, and the 68-byte tail `source_range:f64le[2] word:u32le offset:f64le normal:f64le[3] parameter_range:f64le[2]`. `word` is `1`, `offset` is finite, `normal` is a unit vector that aligns with the owning extrusion direction, and `parameter_range` is strictly increasing. The extrusion surface is `P(q) + w · direction + offset · unit(P'(q) × direction)`, where `P` is the base profile. When `offset` is nonzero, the neutral carrier is `Offset` over an owned `LinearSweep` of `P` along `direction` (with `offset` negated if the neutral profile reverses parameter direction); when `offset` is zero, it is that `LinearSweep`. This reading is unconfirmed by independent saves, so a transferred face reports `geometry.e5-form-assumed` (E5-4565D).

A class-`0xd2` record is an extrusion surface. Its payload is `81`, one restricted reference to the profile, and the 80-byte tail `direction:f64le[3] length_range:f64le[2] one:f64le zero:f64le slot:f64le profile_limit:f64le words:u32le[2]`. The direction is a unit vector, `one` is exactly 1, and `zero` is exactly 0. The chart is `S(q, w) = P(q) + w·direction`, where `P` is the profile in its native parameter `q`. The neutral carrier is a linear sweep of the profile curve along the direction.

A class-`0xd3` record is a revolution surface. Its payload is `81`, one restricted reference to the profile, and the 180-byte tail `origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] angles:f64le[2] profile_range:f64le[2] words:u32le[2] angle_scale:f64le ones:f64le[2] zero:f64le word:u32le last:f64le`. The three frame rows are unit and orthogonal. The angle scale is positive, both `ones` are exactly 1, and `zero` is exactly 0. The chart is `S(q, w)`: the profile point `P(q)` rotated about the axis through the origin by the angle `w/angle_scale`. A positive angle turns `frame_u` toward `frame_v`, and the profile lies at angle zero. The neutral carrier is an axis revolution of the profile curve, whose chart states the angle first and the profile parameter second.

The profile of an extrusion or a revolution is a class-`0x78` or class-`0x82` curve in model space, a class-`0x6e` parallel offset curve (for a class-`0xd2` extrusion), or a curve support whose reference facet is such a curve or is a pcurve on a class-`0xc8` plane. A class-`0x97`, `0x98`, `0xa0`, or `0xaa` pcurve on a plane states the profile through the plane chart: a circle, an ellipse whose first radius is not less than the second, or a spline. The native parameter of a circle profile is the arc length, and the native parameter of an ellipse profile is the ellipse angle times the hypotenuse of its radii. For a class-`0xd2` extrusion, a class `0x96`, `0x97`, `0x98`, `0xa0`, or `0xaa` pcurve on a decoded non-planar carrier (a class-`0xe7` surface directly or through a class-`0xd4` reference, or another class-`0xd2` extrusion) fits a model-space NURBS curve to `q ↦ S(p(q))` over the pcurve's native range and keeps the native parameter `q`. The fit charges `geometry.directrix-curve-fitted` with its largest measured distance. Such a face reports `geometry.e5-form-assumed` (E5-4565D). A revolution with a non-planar profile, or an extrusion with another profile, is unread (E5-4565D).

A class-`0x78` payload is `80 5:u32le 0:u32le 0:u32le <n:u32le> <first_arc:i32le> <knot:f64le>{n} <multiplicity:u32le>{n} 3:u16le`, the lanes `x`, `y`, `z`, `x′`, `y′`, and `z′` of `n` `f64le` values each, `1:u16le`, the lanes `x″`, `y″`, and `z″`, and the range pair. The multiplicities and the B-spline that the jet fixes are those of an E5 `0xa0` jet. A class-`0x82` payload is `80`, one axis in the class-`0xe7` form, `mode:u16le`, `3×f64le` per control point, one positive `f64le` weight per control point in mode `1`, and a 37-byte current-limit program. The stored knots, poles, and weights define the curve.

A class-`0xcb` record of length 153 is a sphere. Its payload is `80 center:f64le[3] axis_u:f64le[3] axis_v:f64le[3] axis_w:f64le[3] radius:f64le azimuth:f64le[2] latitude:f64le[2] construction_radius:f64le chart_origin:f64le`. The three axes are radius-scaled, mutually orthogonal, and right-handed: the cross product of the first and the second equals the third times the radius. The azimuth pair and the latitude pair are strictly increasing. The azimuth pair spans at most one turn, and the latitude pair lies between the poles. The construction radius is the radius of the sphere that gave the chart, and it differs from the radius on an offset of that sphere. The chart origin agrees with `construction_radius * ((azimuth_0 + azimuth_1) * 0.5 - π)`. The third axis is the pole and the first axis is the reference. The neutral chart scale is `1/construction_radius` on both axes. A class-`0xcb` record of length 145 is the same sphere and ends before the chart origin. A class-`0xcb` record of another length is unread.

A face or result-loop pcurve whose surface reference names no record does not resolve, and the face leaves the result. A pcurve that is not on a result-body loop is not required to name an admitted surface. A face, its loops, and its pcurves that name a wrapper resolving to a carrier share that carrier's identity. The result-body graph reads a loop, p-curve, edge-use, parameter bound, or curve support only when a face of the selected result body reaches that record through its loop members or through a curve-support reference chain. A curve-support reference chain admits a class-`0xc0` boundary support and a support with one reference facet and one or more co-facets. A reached support closes when every child is a p-curve or a support that closes. A face that reaches a missing child or a cycle leaves the result. A record outside that closure does not have to match its production. A face that reaches a record that does not match its production leaves the result. One reached record is not under that rule: a class-`0xc0`, `0xbf`, or `0xc1` support with two or more references, an admitted header, a first mode of `1`, `2`, `3`, or `5`, and strictly increasing reference limits keeps its facet references when its correspondence programs do not match a production. Those references close the support. An unread correspondence does not enter the edge geometry: the edge takes its curve from its occurrence pcurve, and the occurrence bounds and vertices are checked as for every other edge. The neutral edge states no parameter map between the facets. A facet can also be a class-`0x64` record, which is a line in model space: `80 origin:f64le[3] direction:f64le[3] scale:f64le limits:f64le[2]`. The line closes the support chain and does not enter the edge geometry. A transferred result that reaches such a support reports `geometry.e5-support-program-unread` (E5-4565B). A result graph that parses and does not transfer emits no body, and its vertex roster is not a wire.

An E5 class-`0xd8` record is a rolling-ball jet carrier. Its payload size is `88 + 252*K` bytes, where `K≥2`. The payload is:

```text
80
K:u32le degree:u32le 0:u32le 0:u32le K:u32le 0:u32le
knot:f64le{K}
multiplicity:u32le{K}
channel:f64le{30*K}
tail[63]
```

`degree` is `5`. The two K fields agree. The knot values are finite and strictly increasing. The multiplicities are `[6, 3, …, 3, 6]`, with no interior `3` when `K=2`. The channel lane is structure-of-arrays: `K` ten-f64 rows of position values, followed by `K` ten-f64 rows of first derivatives and `K` ten-f64 rows of second derivatives. A position row is `(first_limit[3], second_limit[3], center[3], angle)`. The derivative rows contain the parameter derivatives of the same ten channels.

The tail is `parameter_min:f64le parameter_max:f64le section_min:f64le section_max:f64le radius:f64le sense:i32le widest_min:f64le widest_max:f64le 01 00 00`. The parameter limits increase and lie inside the knots. They are the current spine range. When the knots are wider than that range, the pcurves of a face can use each stored station, and the neutral carrier keeps them all. A transferred face on such a record reports `geometry.e5-form-assumed`. The pcurves of a face can also run past the last knot. Such a face of an E5 result keeps its boundary without a surface (E5-4565D). `radius` is finite and positive, and `sense` is `+1` or `−1`. `section_min` and `section_max` are the current limits of `V_native`, as in the tail prefix of §6.2: a zero of either sign, and the radius within storage tolerance. `widest_min` and `widest_max` are the maximal limits, and they contain the current limits. When the maximal limits are wider, the pcurves of a face can run past a limiting point. The neutral section ends at the limiting points, so such a face of an E5 result keeps its boundary without a surface (E5-4565D). A transferred face on a record with wider maximal limits reports `geometry.e5-form-assumed`. A standard freeform face that joins such a record takes its surface and makes the same report. Each position row has equal positive distances from its centre to both limiting points, its angle equals the angle between those radius vectors, and its radius agrees with the section radius. The section radius is the tail radius, except on the result of a class-`0xd6` offset. The decoder retains the tail sense as native carrier data. The neutral carrier is `RollingBallJet` with the stored angle channel; the face wrapper and face orientation remain the identity relation for the owning face.

For a standard freeform face admitted through the face → class-`0xf1` wrapper → carrier join, the face orientation flag is tied to the D8 tail sense: `forward` is true exactly when `sense == -1`, and false exactly when `sense == +1`. The relation validates the owning-face orientation; it does not swap the stored limiting points or negate the stored opening angle. A contradictory pair is not an admitted D8 carrier join.

A standard freeform face takes the E5 carrier of the class-`0x00` face whose record id is its tag. That face names a class-`0xc9` to `0xcc` analytic carrier, a class-`0xd2` extrusion or class-`0xd3` revolution, a class-`0xe7` surface, or a class-`0xf1` wrapper. An E5 record can cross the end of an extent of its stream (§3), so the decoder reads these records in the logical order of the stream.

The neutral D8 parameterization is `(t,s)`, where `t` is the native spine parameter and `s` is the arc fraction in `[0,1]`. On a knot span `[k_i,k_{i+1}]`, each of the ten stored channels is the quintic Hermite interpolant fixed by its value, first derivative, and second derivative at both span ends. Let `C(t)`, `A(t)`, `B(t)`, and `α(t)` be the interpolated centre, first limiting point, second limiting point, and opening angle, and let `r` be the stored radius. Define `e₁=(A(t)-C(t))/r` and let `e₂` be the unit component of `B(t)-C(t)` orthogonal to `e₁`. The model-space point is `C(t) + r (cos(s α(t)) e₁ + sin(s α(t)) e₂)`. This evaluator retains the stored parameter domain and fixed-radius construction; it does not replace the jet with a fitted endpoint chord.

An E5 class-`0xf3` record is a ruled surface between two limit curves. Its payload size is `73 + 156*K` bytes, where `K≥2`. The payload starts with the same fields as class `0xd8`, up to the multiplicities. Then follow `channel:f64le{18*K}` and `tail[48]`. The channel lane has `K` six-f64 rows of position values, `K` rows of first derivatives, and `K` rows of second derivatives. A position row is `(first_limit[3], second_limit[3])`. `tail[48]` is `parameter_range:f64le[2] section_range:f64le[2] widest_section:f64le[2]`. The parameter range equals the first and last knots. The two section ranges are equal, start at zero, and end at the positive section width `w`. Each limit curve is the quintic Hermite interpolant of its stations. The surface point at `(U_native, V_native)` divides the segment between the limit points at `U_native` in the ratio `V_native : w − V_native`. The segment length can differ from `w`. The neutral carrier is the NURBS surface of degree five in `u` and degree one in `v` on the native parameters. A transferred face on this record reports `geometry.e5-form-assumed`.

E5 `05 08 01` coordinate rows occupy an unframed contiguous run outside the declared extents of `e5 0d 03` records. The governing run is the unique run whose row count equals the distinct endpoint-vertex population referenced by the transferred edge uses. A matching byte sequence inside a framed record payload is payload data, and multiple matching runs leave the coordinate binding unresolved. A run of a different length does not compete with that unique run. When no governing run exists, an occurrence pcurve whose surface is a class-`0xc8` plane lifts through that plane's stored chart. Endpoints produced by that lift do not refit the chart. When a bound names an occurrence pcurve, that entry is the occurrence parameter at that edge end, including a value outside the pcurve's stored native range. A bound that names the other facet of the edge's curve support also fixes the occurrence: the correspondence program of the support maps the named parameter onto the occurrence pcurve, and the image is the occurrence parameter when its lift meets the stored vertex within the tolerance of the vertex. A sampled program gives an image at its stored sites only. When no governing run exists, the image gives the vertex at an edge end that no named bound fixes. An image fixes the vertex before the end of a native pcurve range does, because the edge can stop inside that range. When the support names other supports as its facets, the correspondence of the first support that relates a named facet to the occurrence pcurve applies. A bound that names the curve support of its edge states the parameter of the support's reference facet, on the arcs of that facet. A bound can store that entry twice with one parameter and one arc. A bound can name the pcurve at one edge end only. A stored end selects the branch of a closed pcurve at its seam, and the native range is not the occurrence when it does not contain that end. An occurrence end that no bound fixes takes its parameter from a vertex already fixed by a named bound, or from the stored vertex of that end when a governing run exists. On a line pcurve around a periodic axis, the vertex fixes the parameter only to whole turns, and the parameter is the turn inside the stored native range when that range holds one. A component with no fixed vertex leaves the binding unresolved.

An E5 face component is closed when every used edge has exactly two uses. A body containing only closed components is solid, one containing only open manifold components is sheet, and one mixing closed and open components or containing a non-manifold edge is general.

**Topology:** a class-`0x01` body references one class-`0x08` root whose counted face roster names the body's class-`0x00` faces. A stream stores one class-`0x01` body for each feature stage. Two rosters that name the same class-`0x00` records are one roster. The file stores the vertices of each result population in one counted vertex table `01 06 <count>` of `05 08 01` rows, or in one compact face mesh (§5.4.3) when it stores no counted table. Those coordinates select the result bodies when the stream stores two or more rosters. The decoder resolves each roster alone and lifts its vertices through its occurrence pcurves. A roster is placed when each of its vertices lies within `2e-3` mm of a stored position and no position holds more vertices of the roster than the file stores there.

- A placed roster whose vertices are the rows of one whole table, with repetitions, is the result of that table. Several such rosters are one result when they store equal shapes, and each is a result when the file stores at least as many equal tables.
- Another table selects the placed rosters that account for every one of its rows exactly once. A roster whose positions a longer roster contains is an earlier stage. Of several rosters that store one result on the same positions, the table keeps as many as its repetitions admit.
- A compact face mesh states positions in its coordinate block, also when its triangle records are unread. It also stores positions that are not vertices, so it selects the longest placed rosters that share no vertex. Of the rosters on the same positions, it takes the one with the most faces and reports `topology.e5-stage-tie` (E5-4565). No roster without lifted vertices can have more faces than a selected roster.

Two rosters store one result when their faces have equal surface, pcurve, loop, and sign records apart from record identities. They also store one result when, face by face in roster order, the surface records and the root senses are equal and the loops have their edge ends at equal positions.

The unique longest roster is the result body when the file stores one roster, or when the stored coordinates do not select two or more rosters that include it. When shorter rosters account for every table and the longest roster has a vertex that no table stores, the decoder transfers the longest roster and reports `topology.e5-unstored-body`. When two or more longest rosters remain and no stored coordinates select one, longest rosters that store one result are that result. Otherwise the last longest roster in stream order is the result body, and the decoder reports `topology.e5-stage-tie` (E5-4565). A result accounts for a counted table when it has one vertex of its own for each row of the table. Each counted table that the result does not account for adds one to the count of `topology.e5-result-unread`, also when the record evidence alone selects the result. When compact display meshes select the result, each mesh that selects no roster adds one. A result that reports `topology.e5-unstored-body` does not report this count. When counted tables select the result bodies, each selected vertex takes the stored row that it accounts for. Rosters other than the results stay in the source records. A class-`0x08` root named by a class-`0x01` body has `H_root=+1` and `S_root=−1`. A class-`0x08` root that names class-`0x00` faces and is named by no class-`0x01` body has `H_root=+3` and `S_root=−1`. Such a root is a skin: its faces form a sheet body, also when they close, and each face keeps its stored sense. When the stream stores no class-`0x01` record, the `H_root=+3` rosters use the same stored coordinates. Without them, the result body is the unique `H_root=+3` roster that names every class-`0x00` record of the stream other than the faces of datum planes and axis systems. When no roster names every such record, the rule for two or more longest rosters applies. The root is `<count> <face_ref>{count} <count> <sign:i16le>{count+2}`. Both counts are the same reference token. The sign lane is `H_root, R_face[0..count], S_root`: one leading word, one word per face in roster order, and one final word. Each face-aligned sign `R_face` is `−1` or `+1`. The rooted orientation production uses `S_root=−1`. `H_root` does not enter that product. Faces in one body connected through a shared `0xff` edge-use identity form one region and shell; disconnected face components remain separate regions and shells of that body. A face is `<0x81 + loop_count> <surface_ref> <loop_ref>* <F_face:i16le>`, optionally followed by one byte `00` or `01`, where `F_face` is `−1` or `+1`. A face with the byte `01` that no body roster names is a datum face: it lies on a class-`0xc8` plane, it is the only face of an `H_root=+3` root, and it is not a face of a boundary representation. An `H_root=+3` root of three single-loop faces on class-`0xc8` planes states an axis system when the planes are perpendicular, store one origin, and have natural UV bounds of one magnitude. Its faces are not faces of a boundary representation. A transferred result that stores `01` reports `topology.e5-record-tail-unread` (E5-4565C). In a face, loop location is structural (`loop_count==1` simply bounded, `>1` = 1 outer + `loop_count−1` holes; `Σ(loop_count−1)` = part hole count). A loop is `<member_count> (pcurve_ref edge_use_ref)* surface_ref`, where `member_count` is the token of `1 + 2*edge_count`. A loop whose `member_count` is `2*edge_count` omits the surface reference; that loop uses the face's surface reference. An edge-use (`0xff`) is `85 <curve_support_ref> <start_vertex> <end_vertex> <param_start> <param_end> <tail>`; the `0x85` lead counts the five object references. The tail has two forms, and each closes the record. The packed form is one byte. Its low two bits are the sense, `1` for positive and `2` for negative, and bits `0x04`, `0x08`, and `0x20` are flags. One attribute can follow the packed byte: `81 <length:u32le>` and `length` bytes with flag `0x08`, or `81 <type:u16le> <length:u32le>` and `length` bytes with flag `0x04`. The wide form is `<sense:i16le> 80`, optionally followed by `<word:i16le> 80`; the sense is `+1` or `−1`, and `80` counts no attribute. The sense is positive when the edge runs from `param_start` to `param_end` in increasing parameter of the first facet of its curve support, and negative when that parameter decreases. The references already state that direction, so the decoder does not use the sense. The flags, the word, and the attribute content are not assigned; a transferred result that stores an attribute or a nonzero word reports `topology.e5-record-tail-unread` (E5-4565C). `param_start` and `param_end` select class-`0x0e` bound records. Each bound pairs its counted representation refs positionally with 12-byte `(parameter:f64le, code:u32le)` entries: the local parameter occupies bytes `0..8` and the arc-number bits occupy bytes `8..12`. The reference-count lead is `0x80+n`. The following count is the byte `0x80+n`, or a `u32le` equal to `n` when its first byte is below `0x80`. The record ends on the last pair. The tuple represents a curve-local `CATCrvParam`; its arc number belongs to the named representation, so two representations of one endpoint can use different arc numbers. For the admitted `0xa0` jet and `0xaa` NURBS productions, `parameter` is local to one distinct knot span: `t = knots[first_arc + code − 1] + parameter`, where `first_arc` is the stored knot index at which arc one starts (zero for an `0xaa` pcurve). That index is negative when the knots before that arc are not stored. Expanded NURBS knot repetitions do not add arcs. The code must select an existing adjacent distinct knot pair and the local scalar must lie in that span's width. A nonzero first knot is added even for code `1`. The `0x96` line and `0x97` circle productions use arc `1` with their stored scalar coordinate. The 32-bit word stores the arc-number bits. A separately stored current curve limit does not replace the selected arc domain. When a bound names the loop's occurrence pcurve, the unique entry for that pcurve gives the resolved parameter at that edge end. That parameter is the occurrence coordinate on the named pcurve. The stored native range is the curve domain and can be wider or narrower than the occurrence interval. One pcurve record can bound several loop occurrences, and each occurrence keeps its own bound interval. The emitted pcurve keeps a domain that covers every occurrence of that record. Each coedge stores that occurrence interval. Its span sign relative to the evaluated occurrence range fixes occurrence parameter direction. A reversed NURBS or jet surface-curve or intersection-side occurrence reverses the pcurve over the knot domain and maps that occurrence interval by `t' = domain start + domain end - t`. Named bounds whose start parameter is greater than the end parameter state such an occurrence: the edge curve runs over the ascending interval of the reversed pcurve. The shared pcurve record keeps the native direction, and each coedge stores the occurrence interval in that native domain. A bound that does not name the occurrence leaves that direction unresolved and does not reject the result body. When a governing coordinate-row run exists, an unnamed occurrence binds when each mapped vertex lies on the occurrence curve within f32 precision. An entry that names a reached pcurve still uses that pcurve's arc rule: an unknown arc, a repeated entry, or an out-of-span value leaves the face unread. An entry that names the edge's curve support is not a pcurve parameter. The loop's pcurve is the face occurrence curve. The edge's `0xc0`/`0xbf`/`0xc1` support separately references its boundary or intersection construction views; those record identities need not equal the occurrence pcurve identity. **Vertex ref → index** is sorted-ref-rank. The binding is valid only when each edge endpoint identity closes against decoded bytes: evaluating the paired occurrence pcurve at the occurrence interval through its referenced surface, or evaluating an explicit 3D curve carrier, yields the two mapped `05 08 01` coordinates within f32 precision. When no governing coordinate-row run exists, a named bound end lifts that occurrence at the bound parameter and assigns the mapped vertex. An unnamed end takes a vertex already fixed by a named bound when the native endpoints of that occurrence meet the fixed vertex. The tolerance of a vertex is the larger of `2e-3` mm and twice the greatest map accuracy of the curve supports of its edges. Only a map accuracy that the support repeats bit for bit as the fit tolerance enters, also when the correspondence program is unread. The fit tolerance and the zero terminal are the last 12 bytes of the record in every mode with a co-facet. All candidates for each vertex reference agree within that tolerance; a face that disagrees keeps its boundary without a surface. A vertex that an occurrence end misses by more than `2e-3` mm states its tolerance, and the decode reports `geometry.e5-vertex-tolerance-assumed` with the count of those vertices.

A result transfers the faces that it reads. A face leaves the result when a loop, edge, bound, curve-support, or pcurve record of its boundary does not resolve, or when no stored row and no pcurve places one of its vertices. Two uses of one edge in the same absolute sense contradict each other. The faces with the most contradictory uses leave the result one after the other until none remains; of equal faces, the one with the highest record identity leaves. The result then reports `topology.e5-face-unread` with the count of those faces. A face whose surface record has no reading, or whose pcurves do not meet its vertices on that surface, keeps its loops, edges, and vertices without a surface, and the result reports `geometry.e5-face-carrier-unread` with the count of those faces. The decoder withholds a result body when no face keeps a surface.

**E5 orientation** is `absolute_sense = g_loop × chain_i`. `chain_i` is `+1` for traversal from the stored edge start to its end and `−1` for the reverse traversal. An edge whose start and end are one vertex closes the chain in both directions: its `chain_i` is the value that gives `g_loop` the sign of the loop's other edges, and it is `+1` in a loop that has no other edge. The canonical closed chain follows the fixed cyclic member list; a two-edge digon's canonical gauge traverses the first serialized edge forward. The exact loop trailer is `<edge_count> <h0:i16le> <loop_role:i16le> <-1:i16le> (A_i:i16le M_i:i16le B_i:i16le){edge_count} <0:i16le>`. A trailer 73 bytes longer stores `<3:i16le>` in place of the terminal zero and does not use the 73-byte suffix for orientation. A loop that omits its surface reference stores this sign prefix through `B_i` and omits the terminal word. Its three-word header precedes the member triplets. `h0` and `loop_role` are `−1` or `+1`; `loop_role=+1` denotes an outer boundary and `−1` an inner boundary. Member words are signed ternary values. `A_i × chain_i` must give one identical nonzero value `q_loop` for every member. A rooted loop has `g_loop = q_loop × F_face × R_face × S_root`, with the owning face's root word at sign-lane index `face_position+1`. Applying `g_loop=−1` reverses cyclic member order and toggles every traversal sense. An edge with exactly two loop occurrences imposes `g_A × g_B = −chain_A × chain_B`; contradictory relations have no absolute orientation. Boundary and non-manifold edges impose no pair equation. The loop-local `q_loop` is separate from its owning body's traversal gauge. An unanchored parity component has no absolute sign.

For a two-member plane-cap digon, the face-local relation is `q_loop = F_face × loop_role × arc_branch`. Both occurrence p-curves must have the same nonzero signed native-UV winding in the canonical relative chain. Each member's winding is its native winding multiplied by its resolved occurrence parameter direction and `chain_i`. For a degree-5 `0xa0` jet, native winding is the sign of `cross2(P(t0)−center, P′(t0))`. The class-`0x97` circle production has positive native winding for increasing arc-length parameter. The paired `0x0e` bounds identify occurrence directions only when each endpoint names the occurrence p-curve exactly once. A missing or repeated occurrence entry leaves that relation unresolved. An unknown arc on a reached pcurve entry leaves the face unread. The body-context gauge remains `g_loop = q_loop × F_face × R_face × S_root`.

A transferred face takes the root sense `R_face × S_root`: `+1` is forward and `−1` is reversed. The root sense is relative to the normal of the native chart. When the neutral chart mirrors the native chart, the neutral face has the opposite sense. This applies to a revolution, whose neutral chart exchanges the native axes, and to a surface whose neutral chart reverses one native coordinate. `F_face` does not enter the root sense. It applies to the loop directions of the face.

**E5 surface carriers** use these byte layouts: a masked plane `0xc8` payload is `74+8k` B, an unmasked plane `0xc8` payload is 121 B, cylinder `0xc9` is 129 B or 137 B, cone `0xca` is 185 B, sphere `0xcb` is 153 B or 145 B, and torus `0xcc` is 201 B. A masked plane stores prefix `0x80` at payload `+0`, its origin at record `+14` (payload `+1`), and a zero-mask at payload `+25`. Cleared bits `0..5` store `ux,uy,uz,vx,vy,vz` as `f64le` values and a set bit elides a zero component; bits 6 and 7 are clear. The stored components are followed by markers `(1.0, 1.0)` and four natural UV bounds, and those six trailing `f64le` values occupy the final 48 payload bytes. The 121-byte payload stores the same prefix, origin, six axis components, two markers, and four bounds with no mask byte. A stored chart is admitted when both axes are unit, their dot product is within `1e-9` of zero, and both markers are exactly `1.0`. **Edge curve descriptors** evaluate pcurves on their carriers: cylinder isoparametric curves yield circles or lines, torus isoparametric curves yield circles, and cone isoparametric curves yield circles. A non-intersection `0xc0` support with one analytic line pcurve lifts to that exact 3D line or circle; a plane `0x97` pcurve lifts to the corresponding plane-frame circle. A non-isoparametric pcurve on a nonplanar carrier remains the exact parametric surface-curve construction `C(t)=S(p(t))`. Its cache is a spline with a stated fit tolerance (§5.6), and no endpoint chord replaces it. Lifted edges use the endpoint-ordered distance or canonical increasing angular interval. Torus and cone boundary UV pcurves are co-parameterized to the 3D edge angle parameter. The `0xa0` UV jet encodes a degree-5 C2 curve; a square Hermite solve recovers its exact control net. On a plane carrier, the affine plane frame maps that UV control net and unchanged knots, weights, and parameter interval to the exact 3D edge curve. A sampled inverse of a jet or NURBS pcurve refines the nearest native-span grid parameter. When that grid parameter lifts within `2e-3` mm and the refined parameter does not, the inverse keeps the grid parameter.

E5 `0x96` p-curves store `<surface_ref>` and then either six f64 values `origin_u, origin_v, dir_u, dir_v, param_lo, param_hi` or eight f64 values `origin_u, origin_v, sentinel, dir_u, dir_v, param_lo, param_hi, marker`. The sentinel is the bytes `cd f8 ce fe cd f8 ce fe`. The marker is the f64 value 1 within `1e-12`. The line uses the six finite coefficients. E5 `0x97` p-curves store `<surface_ref>, center_u, center_v, <arc_u:u32>, <arc_v:u32>, radius, param_lo, param_hi` and then either `tail0, tail1` or one scale f64 whose value is 1 within `1e-12`. Their native UV circle is converted to a rational quadratic arc before the owning carrier's independent U/V chart scales transform every control point; unequal scales therefore produce an exact neutral-chart ellipse, not a circle with a rescaled scalar radius. Cylinder U is arc length (`u=U_native/radius`); torus U and V are the angles times the chart radii (`u=U_native/chart_major_radius`, `v=V_native/chart_minor_radius`). U increases from `frame_u` toward `frame_v`, so the native-to-neutral U scale is negative when the stored frame is left-handed. Sphere U and V are arc lengths (`u=U_native/radius`, `v=V_native/radius`). A cone carrier stores `u_scale:f64` at record `+158` and `v_scale:f64` at `+166`. U increases from `frame_u` toward `frame_v`. When the stored frame is left-handed, the native-to-neutral U scale is `-1/u_scale`; otherwise it is `1/u_scale`. The neutral V chart is `v=V_native*cos(half_angle)/v_scale`. `0xc0` is a boundary support with one pcurve, or an intersection support with one reference facet and one or more co-facets. `0xc1` is an intersection support. A two-reference class-`0xbf` record uses the class-`0xc0` productions, including the header-range rule. A one-reference class-`0xbf` record is not a curve support. Edge type follows `0xff -> 0xc0/0xbf/0xc1 -> pcurve -> carrier`. The first support reference is the reference facet; each other reference is a co-facet. A reference can name another support record. Following its first reference preserves the reference facet's parameterization. An intersection edge takes its curve from the occurrence whose pcurve is that reference facet. When an edge has no occurrence on the reference facet, an exact lift of that facet supplies the edge curve. When that facet has no exact lift and the edge has one occurrence on a co-facet, that occurrence supplies the edge curve, and the decode reports `geometry.e5-cofacet-curve-assumed` with the count of those edges. The useful reference interval does not replace a pcurve's full current domain.

Curve supports use `counted_refs 80+n mode:u8 00 reference_lo:f64le reference_hi:f64le tail` or `counted_refs n:u32le mode:u8 00 reference_lo:f64le reference_hi:f64le tail`. Both headers store the same mode byte and the same zero separator. The count `n` is the number of correspondence programs; it is `1` for one or two references. A support with three references stores two programs, one for each co-facet. Class `0xc0` with one reference uses mode `0`. Class `0xc0` with two references, and a two-reference class-`0xbf` record, use mode `1`, `2`, `3`, or `5`. Class `0xc1` with two references uses mode `3` or `5`. A support with more than two references keeps its facet references and no correspondence. Limits are finite and strictly ordered. The record ends at the tail's terminal word.

Mode `1` has this 36-byte tail after the header range. Both stored intervals increase. Fit tolerance repeats map accuracy bit for bit. Mode `1` stores no scale and no offset: both facets share one parameter, and the correspondence is the identity. The co-facet limits and the header range are independent useful limits of the two facets. The useful reference interval is the header range.

Mode `2` has a 52-byte tail. It is the mode-`1` tail with a second pair of reference limits, `2×f64le`, between the co-facet limits and the fit tolerance. The correspondence is the identity. The second pair can differ from the header range, and the useful reference interval remains the header range.

| Mode-1 tail offset | Type | Field |
| --- | --- | --- |
| `+0` | `f64le` | map accuracy in millimetres |
| `+8` | `2×f64le` | useful co-facet limits |
| `+24` | `f64le` | fit tolerance in millimetres |
| `+32` | `u32le` | zero terminal |

Mode `0` has a 12-byte suffix. It has no co-facet or parameter map.

| Mode-0 tail offset | Type | Field |
| --- | --- | --- |
| `+0` | `f64le` | zero boundary tolerance |
| `+8` | `u32le` | zero boundary terminal |

Mode `3` has this 68-byte tail, measured after the fixed reference limits:

| Tail offset | Type | Field |
| --- | --- | --- |
| `+0` | `f64le` | map accuracy in millimetres |
| `+8` | `2×f64le` | useful co-facet limits |
| `+24` | `f64le` | co-to-reference scale |
| `+32` | `f64le` | co-to-reference offset |
| `+40` | `2×f64le` | active reference limits |
| `+56` | `f64le` | fit tolerance in millimetres |
| `+64` | `u32le` | zero terminal |

Its equation is `q_reference = scale*q_co + offset`. Scale is finite and nonzero; negative scale reverses parameter direction. The co-facet limits and the reference limits are independent: the equation can map the co-facet limits to an interval that differs from the reference limits, and a facet on a line can store the unbounded natural range of that line. On a class-`0xc0` record, and on a two-reference class-`0xbf` record, the stored active-limit pair need not repeat the header range. The useful reference interval remains the header range.

Mode `5` has the variable tail `accuracy:f64le co_lo:f64le co_hi:f64le <count> reference_sample:f64le{n} co_sample:f64le{n} active_reference_lo:f64le active_reference_hi:f64le fit_tolerance:f64le 0:u32le`. Count `n` is at least 2. The count is the byte `80+n` when the tail length is `53+16*n`, and `n` is then at most 127. The count is `n` as `u32le` when the tail length is `56+16*n`. The two arrays are separate contiguous lanes. Equal array indices identify corresponding parameters. Each lane is finite and strictly monotone, independently increasing or decreasing. Every site lies within its facet limits, allowing 32 ULPs of the largest site or limit. The direction-ordered outer co-facet sites are bit-exact copies of the useful co-facet limits. Reference sites need not be bit-exact interval endpoints. A transferred result that reaches a `u32le` count reports `geometry.e5-wide-sample-count`.

The mode-5 prefix ends at the sample count. Its size is 25 bytes for the byte count and 28 bytes for the `u32le` count.

| Mode-5 byte-count prefix offset | Type | Field |
| --- | --- | --- |
| `+0` | `f64le` | sampled map accuracy |
| `+8` | `2×f64le` | sampled co-facet limits |
| `+24` | `u8` | sample count encoded as `80+n` |

The mode-5 suffix begins immediately after both sample lanes; its fixed size is 28 bytes.

| Mode-5 suffix offset | Type | Field |
| --- | --- | --- |
| `+0` | `2×f64le` | sampled active reference limits |
| `+16` | `f64le` | sampled fit tolerance |
| `+24` | `u32le` | zero sampled terminal |

In modes `3` and `5`, accuracy and fit tolerance are finite and nonnegative. On a class-`0xc1` record the active reference limits are bit-exact copies of the fixed header limits. Fit tolerance is a bit-exact copy of map accuracy. These are separate stored fields. Other curve families do not inherit their equality.

The reference facet supplies the edge curve when its lift is an exact curve, also when that facet lies on a face outside the result body. Otherwise a co-facet whose lift is an exact curve supplies it, when the map accuracy of the support is not greater than `2e-3` mm. When the reference facet is a curve in model space, or lies on no face of the result body and has no exact lift, the first co-facet on such a face takes its place, and the decoder reports `geometry.e5-cofacet-curve-assumed`. A line pcurve along one chart axis of a class-`0xe7` surface lifts to the exact isoparametric curve of that surface. A line pcurve of constant angle on a revolution lifts to the profile turned by that angle.

Map accuracy is the greatest distance between corresponding points of the two facets. It follows the reference limits in every mode with a co-facet, so a support whose program matches no production also states it. The neutral pcurve of a facet takes the greatest map accuracy of the supports that name the facet as its fit tolerance.

E5 `0xaa` p-curves use `81 <surface_ref> <mode:u16le> <degree:u32le> 0:u32le 0:u32le <knot_count:u32le> 0:u32le <knot:f64le>{knot_count} <multiplicity:u32le>{knot_count} <uv_control:f64le,f64le>{control_count} <weight:f64le>{control_count, mode 1} <tail:37 bytes>`. Mode `0` is polynomial. Mode `1` is rational: one positive weight per control point follows the control points, and a transferred result that reaches it reports `geometry.e5-nurbs-form-assumed`. The knot values are finite and strictly increasing; multiplicities are positive; the expanded knot count is `Σ multiplicity`, and `control_count = Σ multiplicity − degree − 1`. The p-curve is nonperiodic, and the expanded knots define its complete underlying domain. Its 37-byte current-limit program defines the active native range.

A class-`0xc8` plane stores its origin, a unit orthogonal in-plane frame, and its natural UV bounds. The frame is the zero-mask or 121-byte axis pair. A record without such a pair is not a plane carrier. Classify an `0x96` line as constant-V when `|dir_v|/max(|dir_u|,|dir_v|) ≤ 1e-8` and the normalized U component is nonzero, or as constant-U under the swapped condition. This scale-normalized test admits finite serialization noise in the nominally constant component; endpoint and surface-midpoint agreement still gates the lifted circle or line.

An E5 `0xe7` surface carrier begins with `80`, then stores one U axis and one V axis. Each axis is `<degree:u32le> 0:u32le <word:u32le> <distinct_knot_count:u32le> <first_arc:i32le> <knot:f64le>{count} <multiplicity:u32le>{count}`. The knot values are finite and strictly increasing; multiplicities are positive; `control_count = Σ multiplicity − degree − 1` for each axis. `first_arc` is the index of the knot at which arc one of the axis starts. A nonzero index occurs on a surface whose poles extend past its useful limits. The word is `0` or `1`, and its meaning is not assigned. The axis control counts form a tensor product. The axis header is followed by `mode:u16le`, where `0` stores `3×f64le` polynomial control points and `1` stores the same points followed by one finite, nonzero `f64le` weight per control point. The complete carrier ends with a current-limit program: 142 fixed bytes, then an extrapolation suffix. The suffix is one descriptor per axis, `<count:u16le> <presence:u8>`, with a second `<count:u16le>` when the presence byte is `1`. A suffix without a second count has 6 bytes. A record can also end without a suffix. The expanded knot vectors, control counts, control points, and optional weights define a nonperiodic `NurbsSurface`; the carrier uses neutral UV scale `[1,1]`.

The E5 `0xaa` current-limit program has the following fields. A one-based arc selects two adjacent distinct knots, and `t_original = K[arc−1] + local`. The active parameter is `t_active = coefficient*t_original + shift`. Both limits are finite, lie inside their selected arcs, and are ordered. A rational p-curve can store the upper limit as arc one and a local scalar that passes the end of that arc; the local scalar is then the offset from the first knot, and the limit lies inside the knot domain. The identity parameterization is `coefficient=1, shift=0`; extrapolation control `0` disables extrapolation. Current limits can inset the complete knot domain.

| Offset | Type | Field |
| ---: | --- | --- |
| `+0` | `u16le` | lower arc number |
| `+2` | `u16le` | upper arc number |
| `+4` | `f64le` | lower arc-local parameter |
| `+12` | `f64le` | upper arc-local parameter |
| `+20` | `f64le` | original-to-active coefficient |
| `+28` | `f64le` | original-to-active shift |
| `+36` | `u8` | extrapolation control |

The E5 `0xe7` current-limit program uses the local-to-global equation `t_original = K[first_arc + patch − 1] + local` in each distinct-knot direction. Its affine charts are `u_active=coefficient_u*u_original+shift_u` and `v_active=coefficient_v*v_original+shift_v`. The identity, disabled branch has coefficients `1`, shifts `0`, and zero extrapolation flags, continuation scalars and suffix controls. The complete-domain production selects patches `(1,k_u−1,1,k_v−1)`, with zero lower locals and upper locals equal to the last distinct-knot gaps. The limits of an axis with a nonzero `first_arc` select a sub-interval of the knot domain. The neutral surface keeps the complete knot domain, and the face loops trim it. The knots and poles of a record with active extrapolation already include the extrapolated arcs, and the p-curves use the stored knot parameters. The decoder thus reads the knots, poles, and weights as stored, and does not apply the coefficients, the shifts, or the extrapolation lanes. A transferred face on a surface that is not in the disabled identity form, that has an axis word `1`, or that has no suffix reports `geometry.e5-nurbs-form-assumed` (E5-11).

| Offset | Type | Field |
| ---: | --- | --- |
| `+0` | `u16le` | lower U patch number |
| `+2` | `u16le` | upper U patch number |
| `+4` | `u16le` | lower V patch number |
| `+6` | `u16le` | upper V patch number |
| `+8` | `f64le` | lower U patch-local parameter |
| `+16` | `f64le` | upper U patch-local parameter |
| `+24` | `f64le` | lower V patch-local parameter |
| `+32` | `f64le` | upper V patch-local parameter |
| `+40` | `f64le` | U original-to-active coefficient |
| `+48` | `f64le` | U original-to-active shift |
| `+56` | `f64le` | V original-to-active coefficient |
| `+64` | `f64le` | V original-to-active shift |
| `+72` | `3×u16le` | extrapolation flags |
| `+78` | `8×f64le` | extrapolation continuation scalars |
| `+142` | `6×u8` | extrapolation suffix controls, when neither descriptor has a second count |

The plane chart is `P-O = U*u_axis + V*v_axis`. The stored class-`0xc8` frame supplies `u_axis` and `v_axis`, and the plane normal is `u_axis × v_axis`. The native and the neutral chart are equal.

The center of a `0x97` circle and of a `0x98` ellipse is local to one knot span of the surface on each chart axis. `arc_u` and `arc_v` are the one-based numbers of those spans, counted from the `first_arc` of the axis. On a class-`0xe7` surface the center is `(K_u[first_arc_u + arc_u − 1] + center_u, K_v[first_arc_v + arc_v − 1] + center_v)`. A surface without knots has one span, starting at zero, and both numbers are 1.

An E5 `0x98` p-curve is an ellipse. Its payload is `81 <surface_ref> <center:f64le[2]> <arc:u32le[2]> <radii:f64le[2]> <rotation:f64le> <range:f64le[2]> <1.0:f64le>`, optionally followed by one `f64le` value. With `h = hypot(A, B)` and `θ = t/h`, the curve is `c + Rot(rotation)·(A cos θ, B sin θ)`. Both radii are positive.

An E5 `0x9b` p-curve states one function per chart coordinate. Its payload is `81 <surface_ref> <range:f64le[2]> <domain:f64le[2]>` and two functions of the parameter `t`. A function is one tag and its operands:

| Tag `u16le` | Operands | Value |
| ---: | --- | --- |
| `1` | count 1, `a, b, 0` | `a + b·t` |
| `2` | `a, φ, ω, d` | `a·cos(ω·t − φ) + d` |
| `3` | two functions | first function divided by the second |
| `4` | count 2, `k0, k1, d`, two functions | `k0·f0 + k1·f1 + d` |
| `7` | `r, s, ω, φ, d` | `r·atan(s·cos(ω·t + φ)) + d` |

The scalar operands are `f64le`. A count `n` is the byte `80+n` or `n` as `u32le`. Two coordinates that are quotients of `1`, `cos θ`, and `sin θ` with one denominator state a conic in the chart. On a cylinder or cone, a linear azimuth and a `cos θ` height state the section by a plane. On a sphere, a linear azimuth and a tag-`7` latitude state the section by a plane through the center. The neutral p-curve is a rational quadratic, a polar rational quadratic, or a spherical great circle, in that order. Another combination of functions leaves the face unread (E5-4565D).

Plane `0x97` circle pcurves use arc-length parameters, normalized to angle by `t_neutral=t_native/radius`; they transfer as exact piecewise rational quadratic arcs. A rational quadratic states an angle exactly only at its breaks, so the breaks include the ends of the native range and of each occurrence. `0xa0` pcurves store degree-5 position/first-derivative/second-derivative jets at distinct knot sites. Each UV component and both derivative orders scale by the owning carrier's native-to-neutral chart factor. Each adjacent site pair defines one exact quintic Bézier span from the two endpoint jets. The neutral NURBS uses sixfold span boundaries, preserving every quintic span and its native parameterization without fitting. A plane carrier additionally maps the complete UV control net affinely into the exact 3D edge curve.

E5 carrier frames use f64 fields. A class-`0xc9` cylinder payload is 129 bytes or 137 bytes. Both lengths store `80 origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] radius:f64le u_range:f64le[2] v_range:f64le[2] mark_u:f64le mark_v:f64le`. The 137-byte payload appends `trailing:f64le`. `frame_u` and `frame_v` are orthogonal unit vectors, and the axis is `frame_u × frame_v`. The radius is finite and positive. `u_range` and `v_range` are strictly increasing. The neutral azimuth is `U·mark_u/radius`. `mark_u` is positive, and it is 1 on a cylinder that is not an offset result, where U is the arc length. The decoder reads the origin, the two frame rows, the radius, and `mark_u`. A class-`0xca` payload is 185 bytes: `80 origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] angle:f64le reference_radius:f64le u_range:f64le[2] v_range:f64le[2] u_scale:f64le v_scale:f64le zero:f64le`. The stored zero is exactly 0. The final 16 bytes are unread. `frame_u`, `frame_v`, and `axis` are orthogonal unit vectors. The stored frame may be left-handed. `u_range` and `v_range` are strictly increasing. The native-U scale is at record `+158`. Its reference radius is finite and nonnegative, and its half-angle lies strictly between zero and π/2. A zero reference radius places the origin at the apex. A class-`0xcc` payload is 201 bytes: `80 origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] major_radius:f64le minor_radius:f64le u_angles:f64le[2] v_angles:f64le[2] limits:f64le[4] chart_major_radius:f64le chart_minor_radius:f64le last:f64le`. All four radii are finite and positive. The stored frame may be left-handed. The neutral chart is `u=U/chart_major_radius`, `v=V/chart_minor_radius`, and `u=−U/chart_major_radius` in a left-handed frame.

An E5 `0xa0` UV jet is a nonperiodic degree-5 C2 B-spline p-curve. Its payload is `81 <surface_ref> 5:u32le 0:u32le 0:u32le <n:u32le> <first_arc:i32le> <knot:f64le>{n} <multiplicity:u32le>{n} <n:u16le> <first_arc:i16le>`, then the lanes `u`, `v`, `u′`, and `v′` of `n` `f64le` values each, `1:u16le`, the lanes `u″` and `v″`, and the range pair. The knots are strictly increasing. The first and the last multiplicity are 6 and the others are 3. `first_arc` is the index of the knot at which arc one of the parameter bounds starts. Its knot-site position, first derivative, and second derivative determine the B-spline poles through a square Hermite system. Duplicating each interior knot yields the local quintic Bezier controls. The two trailing `f64le` values are the stored native range. The range is strictly increasing and lies inside `[first knot, final knot]`. A range that is not the full knot domain is that stored native range. A transferred result that reaches such a jet reports `geometry.e5-jet-native-range`.

The E5 root `0x08` sign tape is `H_root, R_face{face_count}, S_root`. `R_face[j]` occupies word `j+1`. A root named by a class-`0x01` body stores `H_root=+1`. A root that names class-`0x00` faces and is named by no class-`0x01` body stores `H_root=+3`. Both productions store `S_root=−1`. The orientation product uses `R_face` and `S_root`. The meaning of other `H_root` values remains unassigned (E5-05).

A class-`0xc1` intersection can pair a six-scalar `0x96` line on a cylinder, cone, or torus with a degree-5 `0xa0` jet on a plane. The line is `(U(q),V(q)) = (OU,OV) + q*(DU,DV)` over its stored ordered range. When the line is constant-V, its carrier supplies the circle section and its ordered angle map is `theta(q) = sU*(OU + DU*q)`: `sU=1/radius` for `0xc9`, `sU` is the signed cone U scale for `0xca`, and `sU=1/major_radius` for `0xcc`. The cone scale is stored at record `+158`; the physical section radius does not replace it. The support range and its `0x0e` bounds for the support and line agree with the line's stored range. Offset, slope sign, and endpoint order are retained. The carrier lift at the interval midpoint selects the physical circle branch, including antipodal endpoints.

The paired plane jet approximates the circle section with its own quintic parameterization. Its span-local bounds resolve against its knot sites; that native parameter is not an exact affine circle-angle parameter. The jet's polynomial locus and the analytic circle are distinct representations. The explicit support relation binds them; no scalar in the jet selects the analytic branch.

### 9.1 Early record forms

An early save stores the geometry in one outer stream whose content starts with `order:u8 length:u32 text_length:u32 text:bytes[text_length]`. `order` is `01` for a little-endian stream and `00` for a big-endian stream, and it applies to every number of the stream. `length` counts the bytes after itself, so the content ends at `5 + length`. A stream that is shorter does not have an early form, and bytes after that end are not records. The text starts with `CGA-`, `CGM-`, or `CXR`. A little-endian stream can store the `E5 0D` records of this section after that header. The two other forms are the wide form and the big-endian token form. The records of both forms have the classes, the identities, and the payload fields of the `E5 0D` records.

A wide record is `id:u32 class:u16 b3:u16 0:u32 payload_size:u32 0:u32 kind:u8` and the payload. `b3` is the constant `0x00b3`. `class` is `cls + 256*sub`. The wide kinds `00`, `80`, and `81` are the kinds `03`, `13`, and `53`. A wide payload stores a `u32` in each place where the `E5 0D` payload stores a reference token, also for the reference count.

A big-endian token record is `e5 0d kind:u8 class:u16be payload_size:u32be id:u32be` and the payload. The value bytes of a reference token are little-endian, as in the `E5 0D` form.

The records tile the stream from the first record of the model, whose identity is 1. The decoder selects a stream whose tiled walk has ten or more records, and rewrites each record in the little-endian `E5 0D` form. In this table, `T` is a token, `R` is a count token and that number of tokens, `D` is an `f64`, `I` is a `u32`, `H` is a `u16`, and `B` is a byte.

| Class (`sub cls`) | Payload fields |
| --- | --- |
| `0a`, `64`, `65`, `c8`, `c9`, `ca`, `cb`, `cc` | `T D…` |
| `0c`, `96` | `R D…` |
| `0d` | `R T` |
| `0e` | `R I(k) (D I){k}` |
| `97` | `R D D I I D…` |
| `9b` | `R D{4}` and two chart functions |
| `a0` | `R I{3} I(k) I D{k} I{k} H H D{4k} H D…` |
| `bf`, `c0`, `c1` | `R(n) I H(mode) D{3}`; for `n > 1` also `D{2}`, then mode `2`: `D{2}`, mode `3`: `D{4}`, mode `5`: `I(k) D{2k+2}`, then `D`; the field `I` closes the first program |
| `d3` | `R D{16} I I D{4} I`, and `D` when bytes remain |
| `f1` | `R (H H D){2} H H` |
| `01 f4` | `R I B D…` |
| `01 f6`, `02 08`, `02 09` | `R T H…` |
| `01 fe` | `R`, and `T` when bytes remain |
| `01 ff` | `R H`, and `T` when bytes remain |
| `02 00` | `R H B` |
| `02 01` | `R` |
| `02 0c` | `R H` |
| `02 0d` | `R I H` |

A chart function starts with `H`: `1` is `I D{3}`, `2` is `D{4}`, `3` is two chart functions, `4` is `I D{3}` and two chart functions, and `7` is `D{5}`. The oldest streams store function `1` as `I D D`; the third scalar is then zero. A `d3` record that ends before its last scalar has the value zero there. An `aa` record can store a 36-byte current-limit program that ends before the extrapolation control; the control is then `0`. The little-endian forms also give the classes `69`, `78`, and `e7` as `T` and `aa` and `d2` as `R`, and the remaining payload bytes are equal in the two forms. A record of another class, or a record whose payload does not match its row, is unread, and the decode reports `geometry.e5-early-record-unread` (E5-4565E).

The stream trailer follows the last record. It starts with `count:N id:N[count] last_id:N f32 0.001:f64`, where `N` is a `u32` in the wide form and a token in the token forms. `last_id` is not less than the identity of any record. Other `f64` values end the trailer. When other bytes follow the last readable record, the decode reports their number under `geometry.e5-early-record-unread`.

---

## 10. FBB-only partial-spine variant

A nested-`V5_CFV2` file with a valid FBB face group and `05 08 01` vertices whose post-FBB edge tables and trim packets use one common selected handle width `W∈{1,2,3}` across **two** edge tables (`kind=0x01` then `kind=0x02`). The delimiters are those of §5.2, except that a width-2 spine has a family digit other than `2`. The table walk selects the width that lands exactly on both delimiters and the counted vertex table.

```text
edge_table := 01 <kind∈{0x01,0x02}> count(row_count) edge_row{row_count}
edge_row   := 02 count(arity) <arity × handle:u(8W)be>
post_fbb   := edge_table(kind=0x01) delimiter edge_table(kind=0x02) delimiter vertex_table
```

The two tables end at the vertex table. Their combined row count equals the `0x60` curve-support count. The selected width preserves record boundaries. The concatenation binds in row order to the `0x60` table: where `0x60_row[i]` is a line, `FBB edge_row[i].arity == 2`. The table split carries no line-versus-curve meaning. The bound `0x60` row provides edge kind, adjacent faces, circle center, and radius. Surface intersection resolves endpoints between analytic faces.

Each FBB-only edge-row handle is a same-width trim-mesh boundary-vertex handle. Each row matches a contiguous forward or reversed recovered trim-boundary run, and its analytic curve comes from the positionally bound `0x60` row. A row with `n` handles covers `n−1` trim segments. If a row is unmatched during boundary recovery, the same `n−1` span remains fixed while the row is assigned to an uncovered run; only its start, direction, and face placement remain unresolved. Endpoint-port to logical-vertex collapse remains separate.

### 10.1 Route precedence

For an FBB-bearing nested body, a complete standard edge/vertex walk selects the standard route. Otherwise a complete two-table FBB-only walk establishes a provisional route. A partial spine also establishes that provisional route when its scoped standard-delimiter count is zero and its coordinate-row population is positive. A coherent independently bounded E5 stream then selects E5; otherwise the provisional route is FBB-only. An incomplete delimiter-bearing spine or a vertexless spine leaves the family unresolved. With no FBB-bearing body, coherent E5 can select its route directly. Selection applies to the container's governing logical stream. When the E5 result has no face or is incomplete, the nested population can take its place under the conditions of §1.

The delimiter high nibble identifies a consistent table-delimiter family. Geometry route selection uses the complete structural relations above and the independently bounded E5 witness from §3.3.

When a route refuses records and states no model, the decode continues with the next route, and after the last route with the metadata fallback. Each refused record has one give-up (§13). The metadata fallback keeps the payload as one retained record and gives up no other record. When the file stores no boundary representation (§1), the fallback reports `geometry.brep-absent`. A product gets no such report. In each other case the fallback reports `geometry.brep-not-transferred` and `topology.graph-not-built`.

A standard result with no edges, faces, or surfaces retains all standard arenas and annotations alongside an independently decoded wire body. The standard free vertices keep their unbound-points shell, region, and body. Wire endpoints use separate vertex and point identities. A curve with the same identity and equal record fields in both results uses the standard copy; other curves remain distinct. Colliding wire identities receive the first available `wire-merge-N/` key prefix, with positive decimal `N`, in arena traversal order. All wire references use the same identity map. The loss `topology.standard-points-unlinked` occurs once when standard vertices or points remain unlinked to wire edges.

### 10.2 Subordinate E5 topology populations

An E5-selected container can carry these source-closed populations in its nested stream:

```text
D(F) := 10 <(F<<4)|4> 04 ff ff 00 00 00
subordinate_two_table :=
    edge_table(kind=0x01,W=1) D(1)
    edge_table(kind=0x02,W=1) D(1)
    vertex_table D(1)
subordinate_kind2_only :=
    edge_table(kind=0x02,W=2) D(1)
    vertex_table D(1)
```

Counts use one byte, or `ff u32le`. Each edge row has arity at least two. A vertex table is `01 06 count(vertices)` followed by exactly that many `05 08 01 f32le[3]` rows with finite coordinates. Every delimiter in one population is identical. The final delimiter ends the population after its eight bytes. The kind-2-only form carries one serialized table.

These productions describe subordinate boundaries under independently selected E5 ownership when the E5 result transfers a face. When the E5 result has no face or is incomplete, the fallback of §1 can transfer a complete nested walk. The strict two-table width/delimiter grammar continues to govern FBB-only route admission. E5 geometry belongs to its selected preamble or FINJPL bound. Its record inventory holds every record in that bound (§9), including records outside the longest coherent route witness.

---

## 11. Float-packed inner-no-FBB variant

A nested-`V5_CFV2` file without an admitted FBB spine uses the object-stream `b5 03` grammar (§6.6) for topology. The nested directory catalogues `MainDataStream`, `SurfacicReps`, and `SceneGraph`. Its `SurfacicReps` stream can also contain analytic records and 47-byte freeform face cores in local rosters followed by `0x60` support rows. The fixed-length grammar in §5.8 closes each analytic record. A complete analytic or freeform record at the next expected position takes precedence over a `0x60` byte in its tag. The following support row closes the local roster. Surface-kind markers alone do not identify faces, loops, or edges. A closed visualization-point table and the trim chain of §5.4.4 supply the display tessellation when the decode holds none.

---

## 12. Units & tolerances

- **Length unit is millimetres.** No unit word or scale slot is stored. `05 08 01` vertices, pole grids, and surface origins use world-frame coordinates. Do not scale coordinates.
- **Angles are radians**; cone/torus half-angle is `|semi_angle|` (the stored sine/semi-angle sign is a frame bit, not magnitude). Knot parameters, pcurve `(U,V)` parameters, and surface-parameter tails are dimensionless and are never scaled.
- **Storage precision is variant-dependent, and it sets the incidence gate:**

  | Family                                      | Coordinate storage                                                                              | Effective precision   |
  | ------------------------------------------- | ----------------------------------------------------------------------------------------------- | --------------------- |
  | Standard nested / FBB-only / float-packed   | `05 08 01` = 3×f32le; `0x60` circle center/radius = BE f32; `SurfacicReps` freeform cores = f32 | ~1e-5 mm              |
  | Object-stream (`a5 03` / `a8 03` / `b5 03`) | poles/knots/jet sites = f64le (24-byte pole stride); revolution `b2 03 2d` = f64le              | full f64              |
  | Zero-entity (`a9 03`)                       | surface + pcurve parameter tails = f64le                                                        | full f64              |
  | E5 (`0D 03`)                                | carrier layouts and NURBS fields = f64le; an admitted `05 08 01` roster = f32le                  | ~1e-5 mm with a roster; f64-derived otherwise |

  A single-precision family stores geometry to ~1e-5 mm; incidence gates cannot be tighter than the source storage precision.

- **On-carrier incidence tolerance is 1e-3 mm.** A point lies on a surface when its distance from the surface is ≤ 1e-3 mm; circle/arc vertex matching uses `|dist(v,c) − r| ≤ 1e-3` (§5.6); per-coordinate cylinder rim/axis identity gates and the plane/cylinder/torus/cone/sphere on-carrier gates (§5.7) run at the same order. Standard plane surfaces prefer a parallel consolidated journal plane (`cos >= 0.999` with sign matched to the trim-packet normal). Coplanar `0x60` circle-circle intersection snaps (up to `2.0e-4` mm for f32 rounding or `2.5e-2` mm for shallow tangency cusps) mark `position` derived and report `catia/geometry.planar-circle-vertex-refined`. Post-attachment revolution wire winding repair takes the shorter arc of a circular edge without an interval, synchronizes overlapping two-edge complementary cap partners until no partner changes, rebuilds coplanar planar circle pcurves as derived geometry, and reports `catia/geometry.revolution-winding-pcurves-dropped` for any non-planar pcurve uses removed after an arc flip.
- **Normalized-relation checks are exact (f64 bit-equality)** where the source is f64: the surface-of-revolution angular relations (`angular_lo/scale == 0.5`, `(angular_hi−angular_lo)/scale == 2π`; §5.15) and the `SurfacicReps` bounding-sphere containment `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` (§3.5) hold to bit-equality, not within a tolerance band.
- **Consolidated revolution chart and closed-shell solid promotion.** The consolidated `b2 03 2d` revolution carrier preserves its stored angular bounds `[ang_lo, ang_hi]` in its V knot vector while revolving the profile over `(ang_hi − ang_lo) / angular_scale`, and maps native linear angular pcurve coordinates onto each rational-quadratic NURBS arc segment via the exact half-tangent reparameterization when lifting 3D curves or attaching face pcurves. Closed manifold owned-patch shells that enclose a volume at any size promote to `BodyKind::Solid`. A shell is flat when its volume is within the rounding of its own terms. A closed shell is a cavity only when it lies inside an outer shell of its container, and is a solid of its own otherwise. The stored order of the two shells does not matter. A shell lies inside another when the box of the other contains its box and the other turns once about one of its points. Boxes alone do not decide: a solid in the notch of another one lies in its box and not inside it. A shell inside a cavity is a solid of its own. A body with closed and open shells is a `BodyKind::General` body. These bodies promote while retaining inferred face-sense annotations (`topology.owned-patch-sense-inferred`), reporting `catia/topology.closed-shell-solid-inferred` for the OS-04 volume assumption without `complete_exact` suppression, and withholding `complete_exact` when any selected sheet group remains unresolved.

## 13. Partial decode

These records are the parts of a partial decode (CADIR §3.3). The part kind names the record in the loss of its give-up. The offset of a part is its offset in the file image. The offset of an `fbb-face-row` part is its offset in the logical `MainDataStream+SurfacicReps` stream (§3.4), which the loss names `catia:MainDataStream+SurfacicReps`.

| Part kind | Record | Framing |
| --- | --- | --- |
| `a5-nurbs-curve` | One `a5/a6/a7 13 16` NURBS curve (§6.4) | The A-family record (§6) |
| `a5-nurbs-surface` | One `a5 03 34` freeform surface (§6.1) | The A-family record (§6) |
| `a8-nurbs-surface` | One `a8 <flag> 34` frame in a record pool (§6.6) | The frame. A frame in a logical source of several extents has the offset of its first byte in the extent that holds that byte |
| `b2-nurbs-curve` | One `b2/b3/b4 03 16` NURBS curve (§6.4) | The B-family record (§6) |
| `zero-entity-nurbs-surface` | One zero-entity NURBS surface carrier (§8) | From the first byte of the record to the end of its inline pole grid |
| `e5-nurbs-surface` | One E5 `0xe7` surface carrier (§9) | The E5 record |
| `fbb-face-row` | One FBB face row of a standard nested body (§5) | The 8-byte row |
| `object-stream` | The object stream of a graph selection that passes its work bound (§6.8) | The object stream |

A carrier record is a part when its knots, poles, or weights break a rule of the NURBS carrier. When a kept record holds the whole file image, the stub of a carrier part links to that record, and the part keeps only the length and digest of its frame. The `21` support records after a `zero-entity-nurbs-surface` part form no support run. The part drops the curve of each support record whose NURBS pcurve bounds a parameter range, and the construction of that curve when the record states no UV endpoints, the pcurve is periodic, or its poles share neither one `u` coordinate nor one `v` coordinate. A refused `a8` frame that a reference-closed object graph selects (§6.8) gives no surface. The face that refers to the frame takes an unknown surface, and the refusal is a note. An FBB face row is a part when its run is outside every standard population, and when the population that takes its run has a face count different from its count of face-sense bindings. The stub of an `fbb-face-row` part links to the retained payload record, which keeps the stream bytes. The part keeps only the length and digest of the row.

The decoder gives up a record (CADIR §3.3) in these cases. Each give-up is one entry.

| Record | Case | Cause |
|---|---|---|
| A NURBS carrier record | A pole is not finite, or a weight is zero or not finite. | `record.unreadable` |
| A NURBS carrier record | The record states other lanes that the IR carrier refuses. | `record.undecoded` |
| An `fbb-face-row` part | The row is outside every standard population's run, or its population's face count differs from its count of face-sense bindings. | `record.undecoded` |
| The `object-stream` part (§6.8) | The selection of the object-stream graph passes its work bound and the route states no face. | `record.undecoded` |
| A `b5 03 5f` face record | The face/loop/pcurve/edge graph does not close and the route states no face. | `record.undecoded` |
| An E5 face record | The E5 reference graph does not close or does not parse. | `record.undecoded` |
| A zero-entity face record | The face has no complete allocation graph or face geometry. | `record.undecoded` |
| A standard face | The standard boundary graph is not emitted. | `record.undecoded` |

A NURBS carrier record that a second route reads and refuses keeps its one
give-up. A face give-up of an unclosed `b5 03 5f` or E5 graph states the
unclosed graph. `topology.b5-graph-unclosed` and `topology.e5-graph-unclosed`
record the unclosed graph only where the decoder gives up no face record.

No CATIA code carries a strict floor (CADIR §3.2).

---

## 14. Decode depth

A geometry-depth decode, which the STEP, IGES, and Rhino writers request, reads the same native records as a design-depth decode and transfers the same neutral model, without the display colors of design records (§7.4). It stores in `native.catia` only the records that a `native_ref` of the model names, for example the `7C0B` value block (§7.4) of a display-color binding. A decode note gives the number of stored records and the number of records that the decode read. The losses that count native records state them as records that the CATIA source holds.
