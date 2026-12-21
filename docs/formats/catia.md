# Dassault Systèmes CATIA V5 `.CATPart`: Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

All multi-byte integers are little-endian unless explicitly marked **BE**. Float coordinates are in millimetres.

---

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/catia.md`](../layouts/catia.md), generated from `docs/layouts/catia.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Variant families

A file stores its geometry in one of six families; the family determines the record grammar.

| Variant                          | Detection                                                                                                            | Geometry source                                                                                                           |
| -------------------------------- | -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| **Standard nested `V5_CFV2`**    | Outer file contains a nested stream store (§3.2) with an admitted standard edge-table grammar; a coherent E5 stream does not supersede that complete spine | Inner-body BREP spine, trim mesh records, `00 33 <kind>` surface markers, `05 08 01` vertices                             |
| **FBB-only partial spine**       | Nested stream store with contiguous FBB face rows + `05 08 01` vertices but no standard edge-row table; a coexisting coherent E5 stream supersedes this partial spine | FBB face group + vertex records; post-FBB edge rows and trim `H` handles share a selected `u8`, `u16be`, or `u24be` width |
| **E5 `0D 03` stream**            | Coherent walked E5 record stream in the preamble or a FINJPL segment, with no admitted complete nested FBB spine | Native E5 records: faces, loops, edge-uses, p-curves, curve supports, surface carriers                                    |
| **Zero-entity `a9 03`**          | No nested stream store; outer preamble carries `a9 03 XX YY` record families                                      | Outer-preamble `a9 03` records                                                                                            |
| **Float-packed inner-no-FBB**    | Nested stream store with no standard FBB spine, large vertex/object-graph/float populations                             | Object-stream (`b5 <frame_flag>` / `a8 <frame_flag>`) records         |
| **Inner body without directory** | Nested stream store whose directory contains no BREP body; the body occupies the contiguous region before the directory | Contiguous inner records and freeform carrier families. The nested directory catalogues `SceneGraph`. |

Detection invariants: a standard file has one nested stream store past byte 8 (§3.2); the standard BREP spine contains the largest FBB run followed by parseable edge tables and a `kind=0x06` table of 15-byte `05 08 01` vertex records. An admitted standard edge-table grammar owns route selection when a coherent E5 walk coexists. When only the FBB-only grammar is admitted, a coherent E5 walk owns route selection because the FBB spine is partial; without that walk, the FBB-only route applies. E5 classification therefore requires a coherent record walk and no admitted complete nested FBB spine. When neither edge-table grammar admits a complete walk, an FBB run with a vertex population and no standard delimiter remains the FBB-only carrier route; a delimiter-bearing or vertexless unadmitted run is `Unknown`. Delimiter occurrences alone do not select a variant. Zero-entity classification requires no coherent E5 walk, no nested stream store, and at least one recognized `a9 03` family. Inner-body-without-directory classification requires no coherent E5 walk. A file with no selectable nested stream store, no coherent E5 walk, and no recognized `a9 03` family stays `Unknown` (CN-07).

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

The two u32 fields form a big-endian directory offset and length pair: `directory_offset + directory_length == file_size`. The trailing region `[directory_offset, EOF]` is a `CATIA_V5 CB0001` stream directory with a `CB__END` sentinel. It uses the inner-directory descriptor grammar (§3.4), except that outer-directory physical offsets are measured from file offset 0.

The outer logical stream named `Data` carries model-container declarations. An admitted declaration at offset `r` stores a `u32le` at `r+0`, a `u32le` at `r+4`, and a `u32le` at `r+24`. The decoder selects a stream from the declaration identifier, not from those three words. The table identifier is a `u32le` at `r+8` whose value is `0x00030001`, `0x00040001`, or `0x00050001`. The ordinal is a `u32le` at `r+12`. Bytes `r+16..r+24` are `01 00 6c 00 02 00 00 00`. The `u32le` at `r+28` is zero. Bytes `r+32..r+36` are `02 00 81 20`. The `u32le` at `r+36` equals `ceil((n1+n2+2)/8)+1`, where `n1` and `n2` are the byte lengths of the two names. Starting at `r+40`, two nonempty printable-ASCII NUL-terminated strings name the concrete container class and its base class. Zero padding extends that pair through `8*ceil((n1+n2+2)/8)` bytes, and the next eight bytes are `03 00 f7 00 03 00 00 00`. The following 16 bytes store the declaration identifier. The record occupies `64 + 8*ceil((n1+n2+2)/8)` bytes. Ordinals are local to their declaration group and may restart later in the stream.

A declaration of table `0x00030001` is published when that frame holds. A declaration of table `0x00040001` or `0x00050001` is published when that frame holds and the declaration identifier selects one logical stream. A framed declaration that selects no stream does not change the document kind.

`CATPrtCont` declares either `CATProdCont` or `CATFeatCont` as its base class. `CATProdCont` declares `CATFeatCont` as its base class. These ordered string pairs encode class ancestry. A base-class declaration supplies no ownership edge between serialized object graphs. Graph ownership requires a selected physical stream that uniquely contains the graph's complete extent.

Concrete container classes declared in the outer `Data` stream identify the V5 document kind in declaration order. `CATPrtCont` identifies a part document (`.CATPart`). Otherwise `CATProdCont` or `CATMechProdCont` identifies a product document (`.CATProduct`). Otherwise `CGMGeom` or `CATSeeBodyCont` identifies a part document. Otherwise `CATShapeCont` or `CATSmaCont` identifies a shape document (`.CATShape`), and `CATDrwCont` identifies a drawing document (`.CATDrawing`). An outer stream directory that catalogues `SceneGraph` without `Data` and `MainDataStream` identifies a standalone graphical representation cache (`.cgr`). When no concrete class has decided, an unframed `CATPrtCont`, `CGMGeom`, or `CATSeeBodyCont` in that `Data` stream still identifies a part, and an unframed `CATProdCont`, `CATMechProdCont`, or `ASMPRODUCT` there identifies a product. A declared product class wins over a declared geometry class; a geometry marker in the unframed fallback still wins over a catalog string that contains `ASMPRODUCT`.

The declaration identifier has four big-endian `u32` words. Its metadata stream name is `{w0:x}_{w1:x}_{w2:08x}_{w3:x}`. The length-framed directory name stores a `u16le` byte length, UTF-16LE text, a two-byte NUL, and one zero padding byte before the descriptor. The length includes the NUL and excludes the length cell and padding. The complete name frame lies after the preceding descriptor and its extents.

The metadata property table starts with `total_size:u32be`, `identity:u32be`, and `count:u32be` (12 bytes). Each counted record starts with `size:u32be`, `identity:u32be`, `value_type:u16be`, and `value_bytes:u32be` (14 bytes). The record size is 14 plus `value_bytes`; the records close at `total_size`. Type 2 stores an even-length UTF-16BE value ending in NUL. The content-reference table is a sequence of type-2 records: zero or more unprefixed `Cont_` names of other declared containers, `0003` plus `CATPropertySets`, `0003` plus `CATStorageProperty`, then the unprefixed content stream name. `CATPropertySets` is optional only when no leading name is present. A leading name selects no content and need not name a directory stream. All text ends in UTF-16BE NUL. The final name exactly selects one length-framed directory descriptor. Numeric table and property identities supply no graph ownership edge. The graph's complete physical extent must lie in the selected content stream; the UUID metadata stream is not its graph storage.

A `CATSeeBodyCont` visible-body list is
`<count:u32le> <allocation_end:u32le[count]> <zero:u32le[4]>`.
Each positive allocation end selects an A- or B-family class-`5b` frame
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
root follow that omission. The omission is the stored selection. The decoder
maps the list first through compact header widths, then through signed header
deltas, then through width-4 identity tokens. The list is unresolved when two
allocation windows of the accepted journal name different sets, or when no
journal and no unique identity-token map covers the allocation ends.

### 3.2 Inner `V5_CFV2`

The nested stream store is the catalog in a `CATStorageProperty` block. The block name selects the owner. Prefer `CATStdCont`, then `CATXDocLinkCont`, then `CATBRepModeContainer`, then `CameraStartupContainer`. A `CATSeeBodyCont` store does not replace a store owned by one of those four containers. An embedded-document catalog does not replace a stream store.

A header store starts with `V5_CFV2\0`. The next 24 bytes are the catalog offset `A`, the catalog length `B`, eight `ff` bytes, and eight zero bytes. `A` and `B` are big-endian and are measured from that magic. The catalog magic can start at `inner + A` or up to 40 bytes earlier, including when the magic straddles that offset. The catalog length stays `B`. Extent offsets are measured from the `V5_CFV2` magic. An extent may end at `inner + A` when the catalog magic starts earlier than that offset. A header store with no entry-0 discriminator still parses.

A header-less store has no `V5_CFV2` header in the owning block. Its catalog magic sits in the block. Extent offsets are measured from the start of that block. The catalog length omits a 126-byte registration tail when that length parses. Otherwise the catalog runs to the next storage block or to the outer directory.

At catalog offset 165 the entry-0 discriminator is the byte `01`, a big-endian u32, and a big-endian zero. The value 132 names a nested stream store. The value 110 names a `CGRHEADER` store. The value 94 names an embedded document and is not the stream store.

An owned store is selected when its largest `MainDataStream` has no FBB run, or when that stream admits a nested edge grammar. A stream that has an FBB run and admits no nested edge grammar is not selected. When no owned store is selected, the fallback header is the first nested magic after byte 8 whose catalog magic lies exactly at `diroff`:

```text
inner  = first "V5_CFV2\0" after outer byte 8
A      = u32be(inner + 8)    # directory offset-delta
B      = u32be(inner + 12)   # directory length
diroff = inner + A
```

The store catalogues fragmented named streams. Reconstruct each logical stream from its extents. An inner-body-without-directory store catalogues `SceneGraph`. A float-packed inner-no-FBB store catalogues `MainDataStream`, `SurfacicReps`, and `SceneGraph`.

### 3.3 FINJPL segments

`FINJPL  ` (two trailing spaces) marks named stream blocks after the outer preamble. The four bytes after the marker are the big-endian type word. When the following bytes are `<name_length:u32be> 00 <printable-ASCII name>`, they define the segment's primary name. Let `D = u32be(file+0x08)` and `P = u32be(file+0x0c)`. The outer body is `[64, D)` when any of these holds: bytes `0x10..0x17` are `ff` and bytes `0x18..0x37` are zero; byte `0x10` is a big-endian catalog offset that points at `CATIA_V5 CB0001\0` inside `[64, D)`; or bytes `0x10..0x37` are zero, `P > 64`, and a `FINJPL  ` marker lies in `[64, P)`. Otherwise the outer body is `[P, D)`. `P` stays the trailing directory length. Each segment starts and ends inside the outer body. It ends at the next `FINJPL  ` marker or at `D`, and its complete bounded bytes are retained under their offset, type, family, and optional primary name. Bytes in the trailing directory `[D, EOF)` are not segment markers or segment payload.

E5 selection has no field selector. Let `S` be the start of the outer body. Let `Q` be `P` when `P` lies in `[S, D)`, and `S` otherwise. Let `M` be the first `FINJPL  ` marker at or after `Q`, or `D` when no such marker exists. The preamble candidate is `[Q, M)`. Bytes in `[S, Q)` are named segments; they are not preamble records. The zero-entity ordinal walk and this E5 candidate start at `Q`, so a marker in `[S, Q)` cannot renumber the declared walk. A candidate is coherent when its complete range contains at least ten records in one declared-stride walk; the walk may cross only complete `05 08 01` vertex rows between records. If the preamble is coherent, select `[Q, M)`. Otherwise select the unique candidate segment that starts at or after `Q` and has the largest coherent walk. A segment with type `0x0000008e` wins an equal-count tie. Any remaining tie or absent candidate leaves the E5 range unselected.

Each length-closed `7C08` object graph retains the identity of the FINJPL segment that completely contains its framed extent. A graph before the first FINJPL marker has no segment identity. Segment containment is physical scope; references can cross segment boundaries.

A project-flags segment with type word `0x01010003` contains the summary-information fields. Its JPEG preview is the complete marker stream from `ff d8` SOI through `ff d9` EOI. The JPEG start-of-frame segment supplies pixel width, height, and component count. JPEG signatures outside this segment family are not previews.

The `LastSaveVersion` summary field stores ASCII values delimited by `<Version>`/`/<Version>`, `<Release>`/`/<Release>`, `<ServicePack>`/`/<ServicePack>`, `<BuildDate>`/`/<BuildDate>`, and `<HotFix>`/`/<HotFix>`. Repeated identical tuples are one saved-by version; conflicting tuples do not define a governing version.

A project-flags segment in the file image stores a document-name block as the atom sequence `34 12 "CATStorageProperty" 80 01 00 00 00 00 22 0c 00 00 00 34 01 01 00`, `34 10 "CATUnicodeString" a0 02 00 00 00 00`, `34 05 "CATIA" 9f a0 02 00 00 00 00`, then `34 <length:u8> <ASCII name> 9f`. When the bytes after `9f` are `3b 10` and sixteen zero bytes, the block is the document's own save-time name. A nonempty `name` ends in `.CATPart`, `.CATProduct`, `.CATShape`, or `.cgr`, compared case-insensitively. An empty `name` stores no save-time name. A file with exactly one such block contributes that nonempty name as the root definition's source name and as the source attribute `document_name`. A file with any other count of such blocks contributes no save-time name. A segment that starts before the outer body still stores this block. The save-time name is not an instance prototype (§3.7).

A `name` with one of those endings, whose tail is neither those sixteen zero bytes nor the atom `00 34 <length> "__NULL_POINTER"`, is an external CATIA document reference. Each reference retains the target-string offset and the identity of its containing project-flags segment.

The outer stream `CATDocumentProperty` does not carry `PartNumber`, `Nomenclature`, or `Revision` as framed text (CN-06).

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

A candidate is a descriptor when every extent validates: `inner + phys_off + phys_len <= filesize`, `phys_len != 0`, `log_off` cumulative from 0, `log_len == phys_len`, `sum(log_len) == logical_stream_length`. A logical stream is the concatenation of `file[inner+phys_off : inner+phys_off+phys_len]` over the descriptor's extents in `log_off` order. For a header store, `inner` is the nested `V5_CFV2` magic. For a header-less store, `inner` is the start of the owning storage block (§3.2). The standard descriptor form has `00 00 00` at `ds-3..ds`: a two-byte UTF-16LE name terminator followed by one padding byte. Its name is the complete run of pairs `<printable-ASCII-byte> 00` immediately before that tail, with at least three characters. When the run begins with a `u16le` length cell whose value equals the remaining run bytes plus the two-byte terminator, the cell is not part of the name; a name of 15 to 62 characters has a printable cell. The legacy descriptor form starts its name at `ds+0x10`; the name has the same UTF-16LE terminator, and every byte from the terminator through `ds+0x50` is zero. A descriptor with neither complete name form has no name.

The trailing word is reserved in the zero directory form: every extent stores `0`. In the ordinal directory form, extent `i` stores `i + 1` within its descriptor, giving the sequence `1, 2, ..., k`. All descriptors of a directory use the same form. The word does not control a content transform or logical placement; reconstruction uses only the four offset and length fields. Retain the raw word, including unrecognized values, without changing structural extent admission. A fresh zero-form directory emits zero for each extent; a preserved ordinal-form directory emits its descriptor-local one-based ordinal.

Container inspection reports the retained words in logical order as an ordered comma-separated list of eight-digit hexadecimal values in the `extent_words` attribute.

The descriptor names include `MAIN`, `MainDataStream`, `Header`, `SceneGraph`, `Describe`, and `SurfacicReps`. `MainDataStream` contains the topology spine, including FBB groups, `05 08 01` vertices, and `30 04 04` loops. `SurfacicReps` contains analytic surface and curve kind markers and trim records. Extents for these streams can interleave physically. The BREP stream is admitted only when the directory has one uniquely largest `MainDataStream` descriptor and one uniquely largest `SurfacicReps` descriptor by logical length. Names are exact; a repeated maximum or a non-canonical alias leaves the BREP stream unselected.

### 3.5 `SurfacicReps` parallel F/E/V roster

A parallel representation of faces/edges/vertices indexed by the same topological tags as the BREP spine.

- **Vertex roster:** trailing run of 7-byte records `54 <tag_u32le> 00 00`, with unique, strictly increasing tags. Roster row `i` names counted vertex-coordinate row `i`; edge endpoint identities use these tags directly.
- **Freeform surface cores:** `<tag_u32le> 00 00 <10×f32le> <sign_i8>` (47 bytes), `sign ∈ {+1=0x01, −1=0xff}` (per-face orientation). The ten f32 are `f[0:3]` AABB center, `f[3:6]` AABB half-extents, `f[6:9]` bounding-sphere center, `f[9]` bounding-sphere radius of the **trimmed** face; the per-coordinate containment `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` holds within three binary32 ulps at the largest magnitude among those four coordinate fields (a larger violation is invalid; the AABB-corner-containment reading does not apply). These cores interleave in face order with analytic surface records (`00 33 <kind>`) at non-uniform stride; a fixed 47-byte stride spans only the freeform prefix before the first analytic record.
- **Analytic surface cores:** each `00 33 <kind>` carrier parameter body is followed by the same ten-f32 trimmed-face bounds and one orientation byte. The same three-ULP per-coordinate containment rule applies. The bounds begin at marker-relative `+3` for plane, `+27` for cylinder and cone, `+19` for sphere, and `+31` for torus.
- **Freeform curve rows:** `60 <tag_u32le> 00 00 <face_ref> <face_ref>` (count tracks the freeform-curve subset).
- **`01 00 04 00 <tag_u32le>` alias:** a freeform surface tag can have one matching fixed alias row. The four-byte little-endian lead value is `0x00000001`, `0x0000008e`, `0x0000008f`; grouped rows admit other retained leads through their closed allocation header. The third F1 byte is a one-based object-graph record ordinal and links the tag to design-history storage. The row does not name a consolidated `a5 03 34` carrier. Vertex tags carry no such alias. Bounded storage-property members use the separate framing in §7.6.

### 3.6 `MainDataStream` `BagRep` and `3DRep` scene tree

When `MainDataStream` begins with `A3 FF`, it stores a recursive `BagRep` (`0x62`) and `3DRep` (`0x95`) scene tree starting at byte offset 6. Each `BagRep` header begins with `04 FD FF` within eight bytes of node start and occupies 42 bytes:

- `marker` at `+0`: `04 FD FF` (3 bytes). The marker can also be `04 FF FF`. The remaining fields keep the same offsets.
- `has_sphere` (`u32be`) at `+3`: `0` or `1`. A header whose marker is `04 FF FF` keeps the same field offsets.
- `reserved_a` (`bytes[21]`) at `+7`
- `entity_id` (`u32le`) at `+28`: `CATPrtCont` entity identity
- `kind` (`bytes[2]`) at `+32`: `FF 03` or `FF FF`
- `vis_byte` (`u8`) at `+34`: `0` hides the node and `1` shows the node
- `reserved_b` (`bytes[3]`) at `+35`
- `child_count` (`u32le`) at `+38`

Before each child entry, an optional `0x01` byte precedes lead `0x00` or `0x01`. The following opcode selects the child form:

- `0x62`: nested `BagRep` node starting at the byte after the opcode.
- `0x95`: `3DRep` span. When byte `+2` is `0xFF`, `length` is `u32le` at `+3`, `rstart` is `+7`, and `rend` is `+3 + length` (extended by four bytes when byte `rend - 1` equals `0xFF`). Otherwise `length` is byte `+2`, `rstart` is `+3`, and `rend` is `rstart + length`.
- `0x73`: span with the same length form as `0x95`.
- `0x64` or `0x78`: auxiliary span with `0xFF` at `+2` and `raw_len:u32le` at `+3`, `abs_len = (0x1_0000_0000 - raw_len) as u32` when `raw_len >= 0x8000_0000`, `rstart = +7`, and `rend = +1 + abs_len`.

Within a `3DRep` or auxiliary span, an allocation-end header begins with `04 FD FF` within ten bytes of `rstart` and occupies 32 bytes:

- `marker` at `+0`: `04 FD FF` (3 bytes)
- `has_sphere` (`u32be`) at `+3`: `0` or `1`
- `reserved` (`bytes[21]`) at `+7`
- `cgm_allocation_end` (`u32le`) at `+28`: matching `CATSeeBodyCont` allocation end in `CGMGeom`

A `BagRep` ancestor chain maps each `BagRep` `entity_id` to its paired `7C05` entity in `CATPrtCont`: `MechanicalTool` maps to `PartBody`, `HybridBody` maps to `HybridBody`, and `GSMTool` or `Open_body` maps to `GeometricalSet`. A leaf is marked hidden when any ancestor has `vis_byte == 0`, any ancestor `VPGlobal` sets `NoShow`, or `CATSeeBodyCont` omits its `cgm_allocation_end`; otherwise it is marked shown when any ancestor `VPGlobal` sets `Show`, or when a body container resolves with a complete `7C0B` block and every ancestor has `vis_byte == 1`.

---

### 3.7 Product structure

A product document may carry one structure pool: the largest exact `7C02` frame (§7.2) whose entries include `ASMPRODUCT` and at least one other product vocabulary token (`PRDREP`, `PRDBAGREP`, `_Component`, `_PartNumber`, `_RefProduct`, `_InstanceName`, `_Position`, `CONNECTOR`, `CONNECTION`, `IsRoot`, `_Version`, `_Reps`, `3DIC`). The count atom is one greater than the entry count, as in the catalog frame. The frame may begin with the source-schema catalog prefix (`CATCatalogManager`, `catalogManager`, `catalogLinks`); the instance records follow those schema names in the same frame. A frame contained by another exact `7C02` extent is entry data. Schema names alone, with no root name and no instance, transfer nothing.

When no frame is that pool, the pool is the largest exact `7C02` frame whose entries include `_InstanceName` and at least one other product vocabulary token, and only when that frame's pairing yields at least one instance. A smaller frame is not read in its place. A frame contained by another exact `7C02` extent is still entry data. A frame that contains neither marker is not a structure pool. The instance frame has no `ASMPRODUCT` entry, so it does not replace the root product's name. A frame that is the `ASMPRODUCT` pool and whose pairing yields nothing transfers nothing, including when another frame names instances.

The root product name is the first entry that follows an `ASMPRODUCT` entry and is not blank, not a vocabulary token (an entry whose text starts with `_`), and not a class token (`ASMPRODUCT`, `PRDREP`, `PRDBAGREP`, `CONNECTOR`, `CONNECTION`, `CONNECTORSFAMILY`, `ASMGEOMETRY`, `PUBLISHING`, `IsRoot`, `ElecLogTerm`, `ElecLogicalTermination`, `ElecCavity`, `AdaptativeSupport`, `R15HEADER`). The root definition's kind is assembly. Its document path is the file's save-time name (§3.3) when one is stored. The product file does not contain the referenced shape: there is no second container and no surface or facet store to read in place of the child document.

Instances are read in three passes. A description block is `_DescriptionInst`, a name, then the marker `_InstanceName` or an empty entry whose next entry is a dotted name. Its part number is the entry before `_DescriptionInst` when that entry is stated text; otherwise it is the name entry, or the stem before `:` when that name contains `:`. Its instance name is the name entry when that entry is dotted (`<stem>.<1 to 4 digits>`) or colon-shaped (`<stem>:<1 to 4 digits>`); otherwise it is the following stated entry. An identity triple is a stated part number, the same marker, and a stated instance name. A remaining dotted or colon-shaped entry is an instance. Its part number is the preceding entry when that entry equals the stem, and otherwise the stem. A dotted or colon-shaped entry immediately after `ASMPRODUCT` is the root name, not an instance. Several instances of one part-number stem share one prototype.

A dotted name whose text before the dot, compared case-insensitively and ignoring surrounding whitespace, starts with `coincidence`, `coïncidence`, `cx_coincidence`, `surface contact`, `contact surfacique`, `cx_surface contact`, `offset`, `décalage`, `fix`, `fixe`, `angle`, `contact linéique`, `line contact`, `contact ponctuel`, `point contact`, `parallelism`, `parallélisme`, `perpendicularity`, or `perpendicularité` is a constraint. Constraints are not instances.

A prototype stores the part number as its part number and as its document identity. That identity is not a path. The path is set only for a stored document filename: an external document reference (§3.3) whose stem equals the part-number stem, or a part number that is itself a `.CATPart`, `.CATProduct`, `.CATShape`, or `.cgr` filename. A filename whose stem equals the file's save-time name is not used as a path. A `.CATPart` filename gives the prototype kind part; a `.CATProduct` filename gives kind assembly; any other filename leaves the kind unset.

An occurrence records the instance name and no placement. When the pool transfers at least one instance, the decode charges `assembly.placements-not-transferred` once. A product whose pool transfers a root name or an instance does not also charge `source.non-part-document-kind`. A product container with no transferred pool still charges that loss. Shape, drawing, and graphical-representation containers are unchanged. A dotted name stored only in a legacy identity text field is not an instance of this pool. Instance placement remains untransferred (CN-01).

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
delimiter    := 10 24 04 ff ff 00 00 00
vertex_table := count_header(kind=0x06) vertex_record{count}
vertex_record:= 05 08 01 <x_f32le> <y_f32le> <z_f32le>
```

Spine invariants: the face population is the unique largest contiguous stride-8 FBB run when no source-closed population join selects another governing run. Its four-byte marker is `(30|b0) 04 04 ff`; bit 7 of the leading byte is a form flag and does not change row ownership. Shorter marker runs are not members of that population. Equal-largest runs do not identify one governing face population. The complete standard form uses `W=2` and admits one or more counted edge tables. A compact standard form is exactly one `kind=0x01` edge table, one delimiter, and the counted vertex table; its edge rows and trim packets use one common `W∈{1,2,3}`, and every edge row is a complete boundary run. The compact delimiter is `10 24 04 ff ff 00 00 00`. A one-byte standard form (`W=1`) also admits full-form rows. It is exactly one nonempty kind-01 table, one delimiter, and the counted vertex table, and it is the only width in `{1,2,3}` whose walk closes. Its delimiter is `10 14 04 ff ff 00 00 00` (opcode `10`, family 1, low kind 4, reserved suffix `04 ff ff 00 00 00`) or `10 24 04 ff ff 00 00 00`. A two-handle row is a complete boundary run. A longer row uses the full-form endpoint-port layout. A width other than 1, a second width-1 scope, or a wide count that does not land on the delimiter is not this one-byte form (SN-47). A row that begins `03 <n> 01` and stores `n` finite inline `xyz` binary32 points is not an edge-handle row. One nonempty kind-`0x01` table of those rows, closed by `10 24 04 ff ff 00 00 00` and followed by the counted `01 06` vertex table, is the straight-edge table of a planar solid when `SurfacicReps` holds one contiguous chain of that run's face count of plane records and a width-1 trim chain of the same count lands on the run. The planes within one binary32 ulp of every point of a row are exactly two; the ulp is taken at the larger of 1 and the absolute coordinates of the point and the plane origin. Face `i` takes the trim frame of record `i` and the plane record's bounding-sphere center when every trim record stores a frame and that reading closes; otherwise it takes the plane through that record's vertex-table handles when the distinct handle points are coplanar within eight binary32 ulps and that reading closes. Each plane normal is reversed when it points toward the vertex-table centroid, and the solid is rejected when that centroid lies within eight binary32 ulps of a face plane. Each face loop is the one degree-2 cycle of the edges on its plane, oriented so its Newell vector agrees with the outward normal. The solid is emitted only when every edge is used twice with opposite sense and the endpoint box equals the vertex-table box. A second point-run table, a chain that is not one plane record per face, or a reading that does not close is not this solid (SN-46). The count-header kind of a `03 <n> 01` table is `0x01` or `0x02`. A two-point row stores the endpoints of one straight edge. A longer row stores those endpoints and interior samples of the same edge; an interior sample is absent from the vertex table. Kind `0x01` and kind `0x02` each store both forms. Two faces of one surface chain can share one analytic carrier. A compact standard table with no edge rows is not a topology spine. A vertex pool with no edge table is not admitted as this spine (SN-45). Edge-row payloads are big-endian handles with one uniquely selected width across the applicable table sequence. A two-handle complete row is one boundary segment. A full-form row with more handles stores endpoint ports around its interior boundary handles. The counted `01 06` table is the vertex coordinate source. Only the declared `05 08 01` rows in that table are vertices; identical signatures outside the counted table are payload bytes. The FBB row payload is constant across the run and carries no per-face tag.

A source-closed surface population is a contiguous face-local surface-record chain ending at `0x60`, followed by one contiguous support table whose face references are less than that chain's face count. Each population's support references are local to that population. A source-closed FBB layout is one `(30|b0) 04 04 ff` run with a complete local trim chain, counted edge-table walk, and counted `01 06` vertex table. Its face, edge, and vertex counts are structural population keys. The source-closed FBB-layout lane and source-closed surface/support lane form one positional membership relation only when both lanes are nonempty, their population counts are equal, and each paired position has equal face and edge cardinalities. Pairing preserves each population's local face, edge, and vertex namespaces; repeated structural keys do not invalidate this relation. A lane-count or local cardinality mismatch admits no positional pair from these lanes. A complete FBB-only layout without a source-closed surface/support partner does not supply standard carrier membership; a coherent E5 walk owns that route under §2.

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

Invariant `N == 3*A + sum(K)`, with `N > 0`. The complete handle span must fit inside the containing input extent: `handle_offset + N·W` for ordinary packets, or `handle_offset + 2 + N·W` for the packed two-strip form. Handle **width is family-dependent** and is the only varying part: full-form standard meshing uses `u16be`; compact standard meshing uses the width selected by its one-table edge walk; FBB-only meshing uses the width selected by its two post-FBB edge tables. Under the correct width, packets chain end-to-end with zero leftover and land exactly on the FBB spine offset, one packet per face; a wrong width desyncs at the first packet.

The trim handle lane is ordered as the `A` independent-triangle triples, then the `B` triangle-strip lists in `K[0:B]` order, then the `C` triangle-fan lists in `K[B:B+C]` order.

For kinds `49`, `4a`, `4b`, `4c`, `4e`, and `4f`, the optional vector is the face frame normal. Its three binary32 components must be finite and satisfy `|x²+y²+z²−1| < 1e-6`; this accepts binary32 round-trip error for a unit direction and rejects a non-unit frame. Frame vectors come only from complete width-selected trim chains; incidental packet signatures outside those chains do not contribute. A single FBB face population uses its unique chain. When multiple FBB populations are present, each population is parsed independently and their vectors are concatenated in source order only when the total vector count equals the face-roster count; otherwise the governing single-population selection is used. A plane face takes the vector from its index-aligned trim packet. The vector includes the face orientation. The `SurfacicReps` sense relates the face to its serialized carrier chart. An independently stored plane chart composes its chart normal with the shell-member sense. Its face-roster carrier tag selects the `00 02 00 33 32` bounds record with the same tag. The ten f32 lanes of that record have the same trimmed-face AABB-center, AABB-half-extent, bounding-sphere-center, and bounding-sphere-radius semantics as a freeform surface core. The plane origin is the bounding-sphere center. Plane bounds record order does not define frame-vector binding.

Triangle expansion: independent `(H[3i],H[3i+1],H[3i+2])`; strips alternate winding by parity; fans pivot on `q[0]`. Boundary extraction emits directed edges per oriented triangle. A directed edge whose reverse is absent is a boundary segment; multiplicity-one segments form the exact ordered closed boundary cycles. At a vertex where more than one boundary segment leaves, each incoming segment continues with the outgoing segment reached by crossing the shared interior edges of that vertex's triangle fan; an incoming segment with no such continuation, or one whose continuation is already paired, leaves the face boundary unstated. **Loop count = boundary-cycle count**, with one outer cycle and one cycle per hole. Inner-hole loops require edge-row endpoint ports at their family-selected width. A face with no loop on a plane, cylinder, or cone is stated partial (`catia/topology.face-boundary-unstated`).

**`0x42 B=2` packed strip lengths:** a `0x42` packet with plain `B`=2 packs its two strip lengths as two `u8` bytes `K0,K1` only when both lengths fit in `u8` (`N <= 510` and `K0+K1==N`); otherwise it falls through to the standard `count()` length lane. When packed, a naive read of those two bytes as a `u24be` handle over-consumes one byte and desyncs; read them as two `u8`.

### 5.4 Physical-edge identity and port→vertex collapse

One trim-handle namespace spans the complete width-selected trim chain and its post-FBB edge tables. Equal handle values in different face packets or edge-table rows identify the same trim-mesh vertex. Full-form standard `u16be` edge rows are handle sequences `E = [p0, interior…, p1]`. Match the interior forward or reversed against a contiguous boundary run; the two flanking cycle handles are corner tokens `c0,c1`. The interior match fixes boundary coverage but does not order endpoint handles `p0,p1` against `c0,c1`; that endpoint gauge is selected by the closed face-boundary quotient and correlated endpoint-pair domains. Compact standard and FBB-only rows instead contain the complete same-width trim-boundary run, including their endpoint handles; an arity-two row directly covers one boundary segment. Logical vertices are the connected components of a **union-find** over edge ports and face-local corner tokens. For a complete compact-standard or FBB-only run, its first and last boundary handles are its corner tokens. Edge orientation comes from the recovered boundary path and endpoint quotient, not from a stored sense bit or the order of the two `0x60` face refs.

The row arity uses the table count form: values below `0xff` occupy one byte; `ff <count:u32le>` carries a widened cardinality. Long discretized boundary rows use the widened form.

Every matched occurrence is represented by `(edge row, face, boundary cycle, first segment, segment count, reversal)`. A standard row with `m` interior handles covers `m+1` boundary segments beginning at the segment before the interior match. A complete FBB row with `n` handles covers `n−1` boundary segments beginning at its first matched handle.

A trim-handle match on a face that the current owner pair of that row does not name is not an occurrence of that row. Coverage, port collapse, and boundary runs keep only matches on the two owner faces. The two `0x60` face references supply that pair; a repeated slot names one face until incidence closure fills the second slot. A standard boundary graph that still does not close after that omission stays unemitted (SN-50).

A standard `u16be` edge row with no interior handles does not match every boundary position. After all non-empty interiors are matched, maximal uncovered boundary-segment runs are retained separately from the incident edge rows having no occurrence on that face. Assigning those rows to an uncovered run requires additional endpoint or carrier constraints; empty-interior matching alone establishes no position, order, or orientation.

The placement domain for unmatched rows contains only assignments that partition every uncovered run end-to-end. Each assignment groups one placement for every missing edge use; its placements remain correlated and cannot be selected independently. For an unmatched standard full-form row, row arity fixes a trim-boundary span only when the stored interior handles match a contiguous boundary run. An unmatched FBB-only complete row covers exactly `n−1` segments when it has `n` handles, even when no handle matches the uncovered boundary; this is the span carried by its complete boundary sample chain. Unmatched standard rows whose interior handles do not match remain eligible for any positive remaining span because their stored curve discretization and the face trim tessellation may use different sample counts. Face incidence determines the eligible rows; span partitions do not determine edge orientation.

When every missing row has one endpoint pair, head-to-tail endpoint adjacency partitions the rows into trails. A trail binds to the uncovered run whose start and end corner domains contain its oriented endpoints and whose positive segment spans partition the run length. This endpoint-trail binding is exact for any number of missing rows and precedes exhaustive placement enumeration.

Merging an assignment with the exact interior-handle occurrences produces one ordered physical-edge sequence per trim cycle. Every boundary segment is covered exactly once. A standard occurrence retains its matched coverage span but its endpoint-port direction remains unresolved until endpoint constraints select it. A complete-run FBB occurrence retains the direction of its matched endpoint handles.

Selecting one assignment per face and one direction per unresolved occurrence defines the logical-corner quotient independently of coordinate rows. Consecutive uses in a trim cycle share a face-local corner. Each occurrence maps those two corners to the physical edge row's start and end ports according to its direction. Equal physical ports across the two incident occurrences collapse their face-local corners into one logical vertex.

A singleton endpoint-pair domain for every physical edge does not select one face-boundary assignment or occurrence direction. The complete boundary search remains subject to the ordered trim-cycle, quotient, and orientation constraints after all endpoint pairs become singletons; transfer requires one resulting topology modulo the topology gauges below.

When a face has one surviving positional assignment, intersect the port-corner equations induced by all of that assignment's surviving direction choices. Every equation in the intersection is independent of the unresolved direction choice and is merged into the initial quotient before global selection.

Boundary orientation is a parity problem over the selected face boundaries. The two uses of every physical edge must traverse it in opposite directions after applying an optional reversal to each complete boundary. A partial selection whose boundary-parity graph contains an inconsistent cycle is invalid. Apply the solved boundary reversals to the completed coedge graph before emitting topology.

Within one FBB face group, physical-edge incidence classifies the body. A face component is closed when every physical edge it uses has two uses. A group containing only closed components is solid, one containing only open manifold components is sheet, and one mixing closed and open components or containing an edge with more than two uses is general. Faces connected through a shared physical-edge row form one region and shell; disconnected face components remain separate regions and shells of the inferred body. Every physical edge belongs to at least one face boundary in exactly one FBB group; an unused edge or an edge shared by separate groups invalidates the grouping.

Initialize each physical edge row's two endpoint ports from its first and last stored handles. Equal terminal handles identify one port across row layouts, edge tables, and face packets in the complete trim chain. Exact mesh occurrences and face-boundary corner equations add further port collapses; unequal handles do not prove distinct topological vertices.

Assignments with the same ordered physical-edge rows and the same resolved occurrence directions induce the same logical-corner quotient. Differences confined to boundary-segment allocation do not create distinct quotient choices. Positional assignments remain distinct while deriving trim-corner endpoint constraints.

Boundary rotation, reversal with every resolved occurrence direction inverted, and permutation of separate boundaries leave the face's port-corner equations unchanged. These are one quotient choice. Canonicalize each cycle over all rotations and both traversal directions, sort the cycle signatures, and retain the first serialized representative.

An evidence-free topology automorphism is another quotient choice. It may jointly permute physical edge rows and coordinate-row labels when the row permutation preserves the row kind, boundary layout, handle cardinality, sorted incident face pair, and decoded curve-geometry class. Every row carrying native endpoint, support, port, ordered-endpoint, or limit-curve evidence is fixed. The induced coordinate permutation must be bijective, preserve the complete endpoint-option relation for every permuted row, preserve each evidence-bearing row's option set, and preserve face-boundary incidence. The exact coordinate-row table, including every stored XYZ value, is part of candidate identity; candidates with different coordinate tables are not equivalent. A coordinate permutation relabels endpoint references within that table and does not replace its stored values. Canonicalize each bounded admitted automorphism orbit before topology emission by retaining its lexicographically first topology signature. A row tag or raw handle value alone is allocation identity and does not block this quotient.

Each physical port initially admits every coordinate row present in one of its edge's endpoint-pair candidates. An edge with no local endpoint predicate admits the complete coordinate-row table. Collapsing two ports intersects their coordinate domains. Reject an empty intersection immediately. A complete quotient is valid only when it has one component per coordinate row and the component domains have one bijective coordinate assignment modulo rows storing the same exact coordinate.

Port-domain intersections preserve physical-edge pair correlation. For every edge with an explicit pair domain, retain in each current port component only coordinate rows participating in a pair with a row retained by the opposite component. Repeat this reduction across all edges to a fixpoint. A diagonal pair remains admissible while the two ports occupy distinct partial-quotient components because later corner equations can merge them. Equal endpoint ports encode a closed edge: both endpoint positions bind the same logical vertex, and its admissible domain consists only of diagonal pairs `[v,v]`. Apply the fixpoint after every corner merge and on the complete quotient.

After this fixpoint, a mesh-port component may be searched for a unique
unordered endpoint-pair assignment. The search enforces only that one physical
port maps to one coordinate row; a coordinate row may occur at multiple
incident ports. It canonicalizes edge direction and narrows a row only when
all surviving port assignments select the same unordered pair. No assignment
is selected when the component has no solution, more than one pair assignment,
or an exhausted bounded search. A row with an open repeated-face domain is
excluded from this search; it remains a deferred domain until the joint face
assignment resolves it.

An edge whose repeated face slot remains a face domain contributes no endpoint-pair support to this port fixpoint. Do not apply placement-derived or face-boundary-pruned endpoint domains to that row before the joint face assignment. Its complete candidate domain is retained while settled rows constrain the shared port components; the open row is filtered by those settled domains after propagation. An unresolved face domain therefore cannot be rejected or narrowed solely because another unresolved row in the same port component has a different provisional endpoint support.

Coordinate binding is one joint constraint problem over the complete quotient. Before the final bijection, assign every provisional component to a coordinate row, require every coordinate row to be used, and require every edge with an explicit unordered endpoint-pair domain to select one stored pair across its assigned components. When this surjective assignment is unique, provisional components assigned to the same row collapse. The resulting logical-vertex components bind bijectively to coordinate rows. A closed edge selects one diagonal pair. Coordinate rows with equal stored XYZ form one coordinate class whose capacity is its row population. The binding is resolved only when the capacity-constrained class assignment has exactly one solution; permutations among rows of the same class do not change vertex placement. Uniqueness of the independent component domains is insufficient.

Every consecutive edge pair in a candidate boundary requires a supported port adjacency. The possible traversal-end ports of the first use and traversal-start ports of the second use depend on their resolved or unresolved directions. At least one such port pair must have intersecting coordinate domains in the current quotient. A face assignment with an unsupported adjacency cannot extend that quotient.

Resolved matched edges constrain trim-cycle corner points by unordered endpoint pairs. Intersect the pair sets at shared corners, then propagate a singleton corner across its edge to the opposite endpoint. An unmatched placement whose start and end corners are bound contributes their unordered point pair to that edge's endpoint domain. A placement-derived domain is complete only when every retained placement has both corners bound; incomplete corner coverage does not narrow the edge.

Endpoint constraints prune complete face assignments atomically. A placement domain intersects the edge's resolved endpoint pair and the complete placement domain on its opposite incident face. Repeat assignment removal and domain intersection to a fixpoint. An unbound placement contributes no endpoint restriction; it does not invalidate its face assignment.

An endpoint-pair candidate is retained only when every incident face has a complete boundary assignment whose ordered edge uses admit a closed head-to-tail traversal containing that pair. Propagate supported pairs through each cycle in both directions, union support across alternative assignments on one face, intersect support across the edge's distinct incident faces, and repeat to a fixpoint.

The first and last handle of every edge-table row select its endpoint ports in the file-global trim-handle namespace. Equal terminal handles identify one endpoint across compact, full-form, and FBB-only rows and across counted table delimiters. A vertex can retain multiple unequal handle copies, so inequality supplies no separation evidence. Boundary-run corner unions establish the remaining cross-row port identities. Cross-face logical-vertex collapse is applied after terminal-handle identity is established.

The endpoint components induced by exact face-local run matches are provisional. Distinct occurrence components map to one logical vertex when their physical edge endpoints carry the same native endpoint identity, even when adjacent faces use different trim handles. Native endpoint identities are global within the topology; each edge's ordered identity pair is in physical edge-row direction and replaces its provisional corner pair. Coordinate-row indices therefore cannot be assigned directly from component ordinals; the native-identity quotient precedes coordinate binding.

Native edge records and the vertex roster may cover only a subset of the physical edge table. Each covered edge binds independently: its two endpoint tags select coordinate rows through the positional vertex roster. These exact partial bindings propagate through the trim-mesh endpoint quotient. A complete trim-mesh propagation supersedes equality in the table-local port namespaces because the mesh quotient includes the cross-table corner unions.

An uncovered row in a body without an indexed visualization-point table has no separate serialized row-to-coordinate discriminator. Its logical vertices bind to `05 08 01` rows only through the joint carrier predicates, trim-boundary occurrences, endpoint-port equations, and closed face-cycle incidence. The positional coordinate roster remains creation order; its order does not select a trim-motif column permutation or bind a physical endpoint pair.

A native edge or support carrier binds a standard row only by equality between the standard row tag and the native object id. A native object with no equal standard tag remains unbound; endpoint incidence does not substitute it for another row.

When an exact native support pcurve evaluates to the endpoints of a row, its two coordinate rows corroborate the native endpoint identity as an unordered pair. The support-pcurve wrapper order does not replace an already selected native identity direction; a reversed wrapper order is the same endpoint identity, while a different unordered pair conflicts.

The co-stored `b5 03 5d` identity graph supplies a world-space locus for a native endpoint identity when its parameter incidences lift through their carriers. That locus binds a `05 08 01` coordinate row only when exactly one row lies within the identity's stored tolerance, with a `2e-3` mm floor. Bound identities seed the global port-to-coordinate fixpoint; ambiguous or absent locus matches remain unbound.

Resolved physical-edge endpoint pairs constrain the port namespace. For every
port handle, intersect the unordered vertex pairs of all resolved edge rows
carrying that handle; a singleton intersection binds the port to that vertex.
On a resolved row, either bound port binds the other port to the other member
of the pair. A row with two distinctly bound ports acquires their unordered
endpoint pair. Repeat these two operations to a fixpoint. The collapse is valid
only when every row having two bound ports agrees with its independently
resolved endpoint pair; any contradiction invalidates the entire propagation.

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

`count(x)` is one byte, or `ff` followed by `x` as `u32le`. `entry_count` and `secondary_count` each use `count()`. The diagram is that wide form. The [layout table](../layouts/catia.md) records it as `indexed_visualization_point_header`, the raw XYZ row as `indexed_visualization_point_row`, and the mode-zero scalar prefix as `indexed_visualization_scalar_prefix`.

A mode-0 table can replace `00 00 00 mode` with an attribute prefix:

```text
01 00 01 k:u8
attribute:f32le[entry_count * k]
00
```

`k` is 1 or 2. Each attribute word is finite. The words are not coordinates, and their meaning is open (SN-44). The 2-bit control table follows the `00` byte.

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

A display tessellation reads coordinates from one admitted indexed visualization-point table: table entry `h` is the world-space position of trim handle `h`, including a handle that is only an interior sample of a face. Entry, secondary, and scalar counts use `count()`, including a one-byte scalar count, and a mode-0 attribute prefix is that header. The wide header is admitted when it is the only header of that form. When it is not, one exact `count()` table is admitted. Several exact `count()` tables are admitted when they store the same points. When several complete tables store different points, each complete face run selects one table. The run selects the unique table whose rows contain every coordinate of that run's vertex table. When several tables contain those coordinates, the run selects the nearest table that precedes the vertex table. Table starts and the vertex-table position are offsets in the reconstructed main data stream. A run that selects no table is omitted. A `count()` token is a table when its walk closes with finite coordinates. Any other token match is ordinary data. Several complete tables that the face runs do not select emit no tessellation, and the decode reports `geometry.display-mesh-table-unreadable`. Each complete face run emits one tessellation for each transferred body its addressed faces belong to, and one tessellation for the addressed faces that share no transferred body. Each addressed face is one triangle group in trim-record order. A planar point-run solid of §5.2 is one such face run: its width-1 trim chain supplies the triangles, and trim handle `h` still selects visualization-table entry `h`. The run keys its faces to one transferred body when exactly one standard face-ordinal group, or the point-run face-ordinal group, has the run's face count. A standard face group binds trim record `i` to face `i`. A point-run face group binds each trim face to the unique transferred face whose plane holds every triangle vertex within one binary32 ulp of the larger of 1 and the absolute coordinates of the vertex and the plane origin. Strip and fan winding follow §5.3. A triangle with a repeated handle is omitted. Consecutive handles of an edge-table row are the display segments of that edge. A face with a handle outside the admitted coordinate rows is omitted, and the decode reports `geometry.display-mesh-face-unmapped` with that omitted-face count. A compact face mesh is §5.4.3. Surfacic-rep face meshes stay open (SN-48).

In both modes, the first and last handles of an edge-table row select that row's endpoint coordinates in trim-occurrence order. Multiple unequal handles can select bit-identical coordinates and thereby identify one logical vertex. A same-id object-stream edge record gives physical edge direction independently. When both relations exist, their unordered endpoint pairs must agree; the object-stream order remains the physical edge direction. One store can contain several tokens. A token is a table only when its declared extent is present and its walk consumes exactly the declared scalar count, with every reconstructed coordinate finite. The wide `ff` + `u32le` header binds when it is the only header of that form and its terminal handles select every `05 08 01` row. When that header does not bind, every exact `count()` table is tried. That lane binds when every such table that selects every terminal handle does so with the same endpoint pairs, every terminal handle is less than `entry_count`, every selected coordinate equals one `05 08 01` row bit-for-bit as f32, and every coordinate row is selected. Two exact `count()` tables that select different endpoint pairs leave the lane unbound. A counted binding that disagrees with an endpoint assignment already recovered for that edge does not replace that assignment. A table row that is not a `05 08 01` row is not an additional vertex. Other modes use a different coordinate coding.

Each closed face cycle initially has an independent whole-cycle reversal gauge, including each outer and inner boundary of a multiply connected face. A closed edge is a one-coedge boundary whose start and end vertex are identical. Across a shell, the gauges are fixed by requiring the two coedge uses of every shared physical edge to have opposite traversal senses. The resulting Boolean parity system must be consistent across every connected boundary component; reversing a boundary reverses its coedge order, toggles every edge-use sense, and swaps each use's endpoints.

The parity system leaves one global reversal gauge on each closed shell. Choose that gauge from the signed volume of the shell, computed from the oriented boundary cycles after the edge carriers are sampled and after the planar and revolution winding repairs. An outer shell has positive volume. A shell whose centroid lies inside another closed shell of the same body is a void and has negative volume. Reverse every boundary of the shell when the current volume has the wrong sign and every face whose loop winding is determinable disagrees with the oriented surface normal of that face. A face is determinable when the absolute dot product of its loop normal and its oriented surface normal is at least `0.9`. Leave the gauge unchanged when the absolute volume is at most `0.001` mm³, when no face has a determinable loop winding, or when any determinable face already agrees with its oriented normal.

A standard face with one loop takes that loop as its outer boundary. A face carried by a plane, a cylinder, or a cone takes one outer loop and inner loops for the rest only when the loops are polygons in the carrier chart, one polygon has a strictly larger absolute area than every other, every other polygon lies strictly inside it, and no polygon touches or crosses another. The plane chart is the face frame. The cylinder and cone chart is unwrapped axial angle and axial height, and an inner polygon may be shifted by whole turns to the copy nearest the outer polygon. A loop whose unwrapped turn is a full period, a boundary that meets the axis, polygons of equal largest area, and an inner polygon that contains another inner polygon stay unclassified. A sphere, torus, spline, or any other carrier with more than one loop stays unclassified.

#### 5.4.3 Compact face mesh

A compact face-mesh node starts with `04 04 fd ff`. Within the next 64 bytes the node stores either `ff ff 02 00` and a `count()` of coordinate scalars, or `ff ff 00 ff` and `scalar_count:u32le`. The [layout table](../layouts/catia.md) records the count-first header as `compact_face_count_first_header`. The scalar count is a positive multiple of 3. The vertex count is that scalar count divided by 3.

Within 48 bytes after the count, the node stores an 8-byte prefix and the header `a5 d4 68 53`. The prefix is `sag:f32le` then `angle:f32le`. The sag is finite and not negative. The angle is finite. The [layout table](../layouts/catia.md) records the prefix and header as `compact_face_mesh_prefix`.

The byte after the header is the coordinate kind.

Kind `01` stores `coordinate:f32le[vertex_count][3]`.

Kind `00` stores a 2-bit control table of `ceil(vertex_count / 4)` bytes, then `write_count:u32le`, then `scalar:f32le[write_count]`. Codes match §5.4.2. The preceding row before row 0 is the origin. A keep code writes no scalar and names the previous written row. A keep code before the first written row names the origin. The decoder consumes exactly `write_count` scalars.

Index width is 1 when the vertex count is at most 255, otherwise 2. A width-2 index is `u16be`.

A face record starts with color `20` or `30`, then `04 04 ff ff`. The flag at `+8` is `50` or `51`. The [layout table](../layouts/catia.md) records that header as `compact_face_record_header`.

A `51` record stores `02 00 33 32` at `+13` and `00 03` at `+57`. Counts `n_tris`, `n_strips`, and `n_fans` are the three bytes at `+59`. An 8-byte trailer follows the counts. Triangle indices, then `n_strips + n_fans` loop lengths, then the loop indices follow.

A `50` record stores `extra:u16le` at `+13`. `extra` is at most 256. The kind `00 00` sits at `+55 + extra`. Counts follow. A 2-byte trailer follows the counts. Indices follow as for `51`.

Strip and fan winding follow §5.3. A triangle with a repeated index is omitted. A record is admitted when the index walk ends at the next face record or one byte before it, every index is less than the vertex count, and no directed edge occurs twice in that face. Each admitted face is one triangle group. The tessellation is unresolved. `chordal_deflection` is the stored sag.

When the decode already holds a display tessellation from §5.4.2, it does not emit a compact face mesh. When the decode holds surfaces, every mesh vertex lies on one of those surfaces. A vertex that lies on no measurable surface fails the check. The distance from a vertex to a surface is within the stored sag plus the Euclidean length of the binary32 spacings of the three vertex coordinates. When the decode holds vertices, each coordinate of the mesh box equals the corresponding coordinate of the stored vertex box within the stored sag plus the binary32 spacing of the mesh coordinate and the binary32 spacing of the stored coordinate. A compact node that admits no oriented triangle, or whose mesh fails either check, emits no tessellation, and the decode reports `geometry.display-mesh-compact-unreadable`. A face record that is not admitted is omitted, and the decode reports `geometry.display-mesh-compact-face-unread` with that omitted-face count. A `51` flag whose record omits the color header is not admitted.

### 5.5 `0x60` curve-support / edge-incidence table

```text
edge_support_row := 60 <tag:u32le> <curve_body> <face_ref> <face_ref>
line:    60 <tag> 02 00 33 36 <face_ref> <face_ref>
circle:  60 <tag> 12 00 33 37 <cx f32BE> <cy f32BE> <cz f32BE> <r f32BE> <face_ref> <face_ref>
spline:  60 <tag> 00 00 <face_ref> <face_ref>
face_ref := <u8>  |  ff <u32le>   (widened when the ordinal needs it)
```

A spline row has a seven-byte prefix: marker `60` at `+0`, allocation tag at
`+1` through `+4`, and discriminator `00 00` at `+5` through `+6`.
With two one-byte face references, the references occupy `+7` and `+8` and
the complete row is nine bytes. A widened reference occupies five bytes;
the row length is `7 + width(face_ref_0) + width(face_ref_1)`. The next row
starts immediately after the second face reference. This body contains no
degree, pole count, knot count, Cartesian poles, weights, or trailing cache.
The allocation tag is an object identity and does not encode a file offset.
Separately framed native records or source-closed support constructions
supply the spatial curve; an unresolved construction leaves that carrier
unknown.

At row-relative `+5`, a `u8` parameter-length byte is `2` for a line, `18` for a circle, and `0` for a spline. The nonzero lengths count the two-byte `00 33` prefix and the inline carrier-parameter bytes; the kind byte lies outside that count.

The table begins immediately after the complete face-local surface roster and has one row per spine edge. Circle center and radius use BE f32. The two trailing references are adjacent face ordinals and form an edge-to-face incidence graph. The `u32` `tag` is the edge object id in the file-global allocation journal. A `b5 03 5e` record with the same object id is that row's native edge record. Its second and third references are the ordered start and end vertex identities. Positional roster row `i` maps its identity to `05 08 01` coordinate row `i`; this fixes the row's ordered endpoint pair without a curve-identity condition. A checked `tag+1` identity present in the roster may corroborate one endpoint of an existing geometric domain when its coordinate belongs to that domain; `tag+2` is checked in the same way. These successor identities never establish a native ordered pair without the object-id edge relation. Shared identities constrain analytic and spline rows to one injective vertex-coordinate assignment. The byte sequence `ff 46` encodes a widened face ordinal as `ff <u32le>`.

The class-`5e` `curve_ref` names the edge's curve object in the same journal. It is not the edge object's id and does not bind the class-`5e` record to a standard row. Bind the row to the class-`5e` record by equality between `0x60.tag` and the class-`5e` record object id.

Equal trailing face ordinals retain one incidence with that face and leave the presence and identity of a second incidence unresolved. The row may remain a one-face boundary edge or acquire one admitted distinct second face. When the edge row has exact trim-boundary occurrences on two distinct faces, those occurrences supply the two incidences and the non-repeated face fills the second slot. Assign all remaining unresolved slots simultaneously. The unique assignment is the one in which every used face vertex has degree two, every face decomposes into closed endpoint cycles, every edge has an admissible placement in each incident trim boundary, and at least one stored endpoint pair lies on each candidate face carrier. Trim placement is required only to distinguish multiple endpoint-closed assignments; a unique endpoint-closed assignment already fixes the incidence. Assignments that differ only by permuting rows with the same unordered endpoint identities and the same analytic curve carrier are one edge-identity gauge. Zero or multiple non-equivalent assignments invalidate the incidence graph.

If repeated edge-row handles match more than two distinct face occurrences, the occurrence set is a face domain, not an incidence assignment. Retain the repeated slot until native edge ownership, endpoint closure, and complete trim-boundary assignment select one face; the unresolved domain does not establish a face pair.

The global trim-handle namespace supplies positive second-face incidence for a repeated row. Trust this relation only when every edge row's complete handle set is contained by its first serialized face packet. For a row with at least four distinct handles, another face is the second incident face when it is the unique non-owning face containing at least half of those handles and at least three handles. Zero or multiple qualifying faces leave the slot unresolved. For a row with two or three distinct handles, retain every non-owning face containing every row handle; one candidate fills the slot, while multiple candidates are resolved by the joint endpoint-closure and trim-coverage assignment below. Absence of shared handles supplies no negative incidence evidence.

Apply handle-derived candidates only while the current incidence still contains a repeated face slot. Once exact trim occurrences or native ownership supply two distinct faces, the repeated slot is consumed and later candidate sources cannot reopen it.

Before joint enumeration, a retained face domain with complete trimmed-face
bounds may be narrowed by the carrier relation. For a circular support, an
alternate whose face carrier differs from the serialized face carrier ranks
above a same-carrier alternate. The next rank is the number of world axes on
which the two trimmed-face AABBs overlap by more than `2e-3` mm. For other
curve kinds, only the AABB-overlap rank applies. Retain one alternate only when
the lexicographically highest rank is unique and has a positive overlap
dimension. A tie, missing carrier geometry, or missing bounds remains a face
domain and proceeds to the joint assignment.

For a retained face domain, the serialized one-face incidence and each member of the non-empty alternate set are the row's choices. Enumerate those choices as one joint assignment. When every row has one stored endpoint pair, first solve the bounded global endpoint-degree relation: every used coordinate row has degree two on each face, and selecting a distinct alternate adds that row's endpoints to the alternate face. A unique degree-closed assignment fixes the face slots before trim placement. Otherwise, use each concrete assignment for trim coverage, endpoint closure, port propagation, and incidence reconstruction. An alternate face is not a required trim edge before its assignment is selected. Exactly one complete assignment is admissible; zero assignments reject the incidence graph and multiple non-equivalent assignments remain ambiguous.

A concrete face assignment survives when at least one complete endpoint topology satisfies those constraints. Multiple endpoint topologies under the same concrete face assignment are endpoint ambiguity, not face-slot ambiguity. They block topology emission, but the repeated face slot is fixed when every other concrete face assignment rejects.

Before endpoint incidence is resolved for a concrete assignment, every selected incident face must retain trim-domain support for each edge in that assignment. An ordered boundary domain must contain the edge in at least one complete boundary assignment; an unordered complete-cycle domain must contain the edge; a deferred-validation domain must contain the edge either as an exact retained use or as an unmatched row awaiting placement in an uncovered boundary gap. A branch that fails this necessary trim-host check is rejected before quotient preparation. The check prunes an assignment; it does not select an alternate face.

A co-stored `b5 03 5e` edge whose object id equals the standard row `tag` supplies additional face-incidence identity. For each owning B5 face, match its face object id against the standard roster carrier identity: `target` for an analytic record and `tag` for a freeform record. A carrier identity binds a face only when it occurs once in the roster. For a repeated standard face ordinal, exactly one distinct matched owner face fills the unresolved slot before endpoint-cycle completion; absent, repeated, or conflicting matches supply no incidence.

The face-to-loop-to-edge membership in a structurally complete `b5 03 5f` face record and `b5 03 62` loop record is positive owner evidence even when the referenced surface, p-curve, or another graph dependency prevents full object-stream topology transfer. The membership may fill a repeated standard face slot only when it names one distinct alternate carrier; an incomplete graph supplies no negative evidence, so an observed serialized-face owner leaves the second slot unresolved.

The spline row identifies a required 3D curve carrier even when its spline definition is not resolved. It is not a curveless topological edge: the adjacent faces, native endpoint identities, and trim incidence belong to an opaque curve occurrence retained with the B-rep payload.

### 5.6 Curve carrier and endpoint semantics

**Edge endpoints by surface-intersection binding:** an edge lies on both adjacent analytic carriers. Two vertices on both carriers (`on(P,surf)` := signed distance within 1e-3 mm) define the endpoint pair. For a line edge whose faces share a carrier, use the two common vertices collinear with the surface-intersection direction `d` (`plane∩plane`: nonzero `n0×n1`; `plane∩cylinder`: axis; `cylinder∩cylinder`: shared ruling). Coincident planes provide no intersection direction; incidence closure selects among their common vertex pairs.

A face-local freeform core whose aliased carrier is not typed contributes no surface-membership predicate. Its known adjacent carrier, serialized curve support, endpoint identities, and closed incidence constraints continue to constrain the edge; an unknown carrier never means that a vertex is off the surface.

An identity-free freeform face core does not directly bind an external NURBS carrier. Its alias-row F1 ordinal binds design-history storage, not carrier geometry. Control-net bounds and vertex-to-surface coincidence are geometric evidence and do not establish persistent carrier identity. An indirect binding is complete when a consolidated edge block has one explicitly resolved side, its paired definition-site lifts select one external NURBS carrier, its endpoint loci select one standard edge, and the resolved side selects exactly one of that edge's incident face carriers; the other incident face then takes the selected NURBS carrier. Settle these face-carrier bindings before emitting either side's pcurve. Without that complete relation, the face remains an unknown surface while each independently decoded external carrier remains a separate native surface. For a typed NURBS carrier reached through an explicit carrier identity, the positive-weight control-net AABB is a sound reject bound. A bounded parameter search that finds a surface point within `2e-3` mm establishes membership; failure to find a witness does not reject a point inside that bound. For a standard line row on a typed NURBS carrier, sample the model-space endpoint chord at fractions `1/4`, `1/2`, and `3/4`; reject the face only when one sample is outside the serialized face bounds or has a proven negative NURBS membership result.

For an identity-free standard Bspline row with a concrete pair of distinct NURBS face carriers, derive the four boundary isocurves of each carrier. A shared-boundary witness exists when one curve from each carrier has the same degree, periodic flag, knot sequence, control points, and weights within `1e-9 * max(1, |a|, |b|)` per scalar, allowing reversal of the curve parameter. When this witness exists, retain only endpoint pairs whose two coordinate rows each lie on the shared curve within the NURBS membership tolerance. If no shared-boundary witness exists, or if no supplied endpoint pair passes it, preserve the original endpoint domain. This is a candidate-specific positive constraint; it does not assign a repeated face slot or infer row identity.

When multiple identity-free standard Bspline rows share one unordered pair of distinct NURBS face carriers, apply the shared-boundary witness as a group constraint. Every row in the group must have a non-empty witness relation. Let `W` be the union of the retained witness pairs over the rows in the group. Narrow the rows only when `|W|` is at least the number of rows; otherwise preserve every original endpoint domain in the group. A carrier-boundary witness that cannot cover the repeated row population does not identify a trimmed occurrence or a row, and must not remove the remaining endpoint alternatives.

When more than two vertex rows lie on the same analytic intersection, group unresolved line rows by their unordered adjacent-face pair. Enumerate unordered pairs of common vertex rows whose chord is parallel to the intersection direction and whose midpoint lies on both carriers. When the analytic pair has no single intersection direction, the midpoint-on-both-carriers test selects its straight branches. Retain the complete relation for every multi-row group until an exact object-journal endpoint identity, trim quotient, or endpoint-port collapse binds a physical row. Allocation order and lexicographic coordinate-row order do not bind a row. Resolve ambiguous endpoint pairs by selecting the edge with the fewest currently feasible pairs. Reject a partial assignment when a face-vertex degree exceeds two or a degree-one incidence cannot be completed by an unassigned edge. A complete assignment is valid only when every face has degree two at every used vertex, decomposes into closed cycles, and the shell-wide radial orientation equations are consistent.

Endpoint alternatives are resolved as complete face-closing graphs before trim-mesh port orientation. Each graph is then checked against the exact trim quotient. For each flexible circular occurrence, its two endpoints divide the carrier into two complementary angular intervals. Circular occurrences with the same carrier and owning face must admit one simultaneous interval selection in which exact coincident intervals are seam occurrences and all other open interiors are pairwise disjoint. Compare the alternatives in one canonical frame for the unoriented circle axis. This comparison does not change the emitted edge parameter direction. Distinct endpoint graphs must reduce to one topology modulo logical-vertex labels, intrinsic edge direction, and boundary-cycle start.

When a spline row has no decoded 3D carrier, or a line row has no locally decisive analytic branch, its endpoint domain is every unordered pair of distinct vertex rows incident to both adjacent carriers. Native endpoint identity is injective over this domain. The selected pairs must satisfy the same complete face-cycle and radial-orientation constraints; an unconstrained local pair is never emitted directly.

When no same-id object-stream edge and no indexed visualization endpoint relation covers a same-incidence row group, the file stores no additional per-row endpoint identity. Resolve the complete group through carrier membership, disjoint open carrier intervals, trim-boundary side membership, endpoint ports, and closed face-cycle incidence. Collinear line intervals bind consecutive points along the shared carrier because every crossed or nested alternative has overlapping open interiors. Allocation rank remains only a deterministic ordering inside an already proven topology gauge.

Same-incidence rows with one complete endpoint relation remain unresolved when the admitted evidence is invariant under their permutation. Standard-row order, object allocation order, vertex-roster order, partner-face allocation order, and lexicographic coordinate-row order are identity labels and do not assign endpoint pairs. Candidate assignments that differ only by an evidence-free topology automorphism are equivalent under the gauge in section 5.4. Any non-equivalent assignments remain ambiguous.

**Circle/arc endpoints by support intersection:** intersect the decoded circle (center `c`, radius `r`) with the vertex table (`|dist(v,c)−r| ≤ 1e-3`) and both incident faces' carrier and trimmed-face bounds. Two candidates define the endpoint pair. Coaxial arcs can share a circle and require connectivity or cycle closure. A full circle has antipodal on-circle candidates and uses `start==end`. **Line edges** derive from their endpoints (`origin=start`, `direction=end−start`). Use the mesh-derived port-to-vertex collapse rather than sorted handle rank.

**Analytic occurrence pcurves** are the inverse image of the bound edge endpoints in the owning face chart. Plane coordinates are orthogonal projections onto `(u_axis, normal×u_axis)`. Cylinder and cone coordinates are azimuth and axial distance; the cone's tangential component is divided by its elliptic ratio before `atan2`. Sphere coordinates are azimuth and latitude. Torus coordinates are major and minor azimuth. Periodic endpoint coordinates unwrap across the shortest congruent interval. A parameter-space segment transfers only when its lifted midpoint lies on the serialized line or circle within `2e-3` mm. Plane-circle images transfer as exact piecewise rational quadratic arcs only when the stored circle is contained in the plane: its center lies on the plane, both bound endpoints have the stored radius, and a known 3D circle axis is parallel to the plane normal. An off-plane or nonparallel circle retains its coedge without a derived plane pcurve.

A standard occurrence pcurve is parameterized in physical edge-row direction. Its `PcurveUse.parameter_range` is the derived carrier range for a forward boundary occurrence and the reversed range for a reversed boundary occurrence. The edge curve's own parameter direction is independent of this face-local pcurve direction.

### 5.7 Surface carrier semantics

- **Cylinder axis-frame** from its two parallel equal-radius rim circles: `origin=circle0.center`, `axis=normalize(circle1.center−circle0.center)`, `radius=circle.radius`.
- **Circle plane normal from the adjacent carrier** under per-kind exact on-carrier identity gates (plane: center in plane; cylinder: center on axis and `r==R` ⇒ normal=axis; torus meridional/latitude, cone latitude, sphere section each with an exact identity gate). A sphere whose section center is coincident with the stored circle center within the carrier tolerance supplies no plane normal; a distinct incident carrier or the endpoint rule must supply it. The gates matter: a center-on-axis circle not on the torus correctly declines.
- **Circle plane normal from endpoints:** when both endpoint distances from the stored center equal the stored radius and their radius vectors are non-collinear, their normalized ordered cross product is the circle normal. Without a face-side branch witness or native parameter incidence, the carrier has no trim interval.
- A serialized standard circle retains its curve identity with `CurveGeometry::Unknown` and no parameter interval when no admitted source supplies a plane normal, when incident carrier normals conflict, or when the full-circle endpoint frame is invalid. The decoder does not infer a plane, arc interval, pcurve, or procedural construction from that unknown carrier.
- **Plane normal** from three non-collinear incident circle centers (cross product) or two non-parallel line directions. A cap closing a cylinder uses the cylinder axis.
- Standard-family geometry uses single-precision storage (`05 08 01` = 3×f32le, `0x60` circles = BE f32). Incidence gates are no tighter than approximately 1e-5 mm.

### 5.8 Analytic surface records in `SurfacicReps`

Interleaved in face order with the 47-byte freeform cores. Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>`, record start = `marker_pos − 5`.

The `u8` `parameter_length` byte at record-relative `+4` counts the two-byte `00 33` prefix plus the carrier-parameter bytes. The kind byte is outside that count. Each record contains `parameter_length − 2` carrier-parameter bytes, ten little-endian f32 trimmed-face bounds, and one face-sense byte. Its complete length is `parameter_length + 47`. The admitted kind/length pairs are listed below. The sense byte is part of the record. Adjacent records need no separator; a marker inside a parameter or bounds field does not close the record.

Cylinder and torus payloads use the first three little-endian f32 values of the trimmed-face bounds block as a face-side witness: cylinder at marker-relative `+27`, torus at `+31`. This point is the trimmed face's AABB center. The same bounds block starts at plane `+3`, sphere `+19`, and cone `+27`.

A standard circle without an admitted native edge support and with two distinct endpoints has two complementary candidate arcs. Compute each arc's exact extrema in every coordinate. An arc fits a face when its extrema lie within the face's stored AABB with coordinate allowance `max(2e-3 mm, 3·f32::EPSILON·scale)`, where `scale` is the maximum of 1, the absolute AABB center, its half-extent, and the absolute arc extrema in that coordinate. Each endpoint must lie on the circle and its plane within `2e-3` mm. When exactly one arc fits every available incident-face AABB, that arc supplies the edge interval. Its midpoint supplies the branch witness for each incident pcurve. The same extrema test applies to an ellipse. When it leaves the ellipse interval unresolved, project each incident cylinder's AABB-center azimuth onto the ellipse to select a candidate interval. Retain that interval when its extrema fit every available incident-face AABB, or when its raw exact-extrema discrepancy is strictly smaller than its complement's in each box where it exceeds the coordinate allowance. All admitted cylinder selections must agree. For an interval retained with excess, charge `geometry.conic-branch-bounds-inferred` with the largest raw box excess. When every incident box is absent, this witness relation remains unresolved.

When the face boxes leave the branch unresolved, a cylinder section uses the witness azimuth and a torus isoparametric circle uses the corresponding major or minor chart coordinate. A candidate in either lane is valid only when its lifted pcurve midpoint lies on the stored circle within `2e-3` mm. Exactly one lane and interval must remain. The witness's constant chart coordinate need not equal the boundary circle's constant coordinate.

Circle-arc disambiguation runs four sequential passes: (1) revolution-surface boundary loop witnesses across coaxial four-coedge cylinder strips and multi-edge curved faces, (2) complementary two-edge circular loops sharing one carrier and endpoint pair, (3) incident face-box disambiguation admitting a circle branch whose raw extrema gap is at most `min(0.05·radius, 0.5 mm)` when its complement's raw gap is at least `max(0.05·radius, 10·max(selected_gap, 1e-3 mm))` and charging `geometry.conic-branch-bounds-inferred` whenever the raw gap exceeds the coordinate allowance, and (4) antipodal semicircle pair breaking on two-edge circular loops using opposite incident face-box centers or loop ordering with `geometry.antipodal-semicircle-inferred`.

When every circular edge incident to a solved standard sphere lies in a latitude or meridian plane of one incident off-center circle's axis, the sphere frame aligns its polar axis to that circle axis and marks its geometry derived.

A cylindrical face with a single four-coedge boundary supplies a circular branch witness for an unranged spline row. Two opposite line rows must run parallel to the cylinder axis within `2e-3` mm measured as the transverse endpoint displacement. The other two rows must resolve to coaxial circles at distinct axial positions, with corresponding endpoint radial vectors equal within `2e-3` mm. Exactly one circle must have an interval. Its midpoint, translated along the cylinder axis, selects the complementary endpoint interval on the other circle. All qualifying strips that supply a witness for the same edge must select the same directed interval within `1e-9` radians at each endpoint. A decreasing interval swaps the edge endpoints and reverses the occurrence sense relative to the stored traversal.

A generated standard line carrier begins at its stored start vertex, has unit direction toward its end vertex, and uses the distance interval `[0, |end-start|]`. A standard circle carrier uses radians in its orthonormal reference frame. When both endpoint identities select one vertex, the circle seam is that vertex and its interval is `[0,2π]`. An incident cylinder or torus witness selects the angular branch when it lies strictly inside exactly one complementary interval. A witness at an interval endpoint supplies no branch constraint and preserves the canonical unwrapped interval. Every incident witness that selects a branch must select the same oriented interval after conversion into the circle frame.

A full standard circle occurrence on a containing plane uses the exact piecewise rational quadratic image over the complete angular interval from its seam. The pcurve's endpoints map to the shared serialized vertex and its midpoint maps to the antipodal point on the stored circle.

Two exact object-stream support pcurves with one shared native parameter interval provide an independent standard-circle branch witness. Both pcurves are evaluated through their support surfaces at the interval endpoints and midpoint. The three lifted points must agree between the two supports within `1e-6` mm, the endpoint pair must match the physical edge endpoints within `2e-3` mm in exactly one direction, and every lifted point must lie on the stored circle within `2e-3` mm. Each support carrier must derive the same oriented circle axis. The lifted midpoint selects exactly one of the complementary endpoint intervals in the circle frame.

A derived face pcurve exists only when both physical edge endpoints lie on that face's carrier. Analytic inverse parameterization does not project an off-carrier endpoint into UV space. At a cone apex the angular parameter is singular; a generator ending at the apex uses the other endpoint's angular coordinate and the apex's axial coordinate. A trim-mesh endpoint allocation that is topologically valid but fails this carrier-incidence invariant retains its coedge without a pcurve.

A standard spline edge with two distinct adjacent face carriers is their exact intersection construction. The neutral construction uses the ordered adjacent-face pair and an endpoint-normalized `[0,1]` interval. When the row tag is also the unique object identity of a class-`5e` edge, the edge's first reference names a class-`23` wrapper whose two counted references name the ordered class-`20` support pcurves. Each pcurve's support resolves through class-`37` result-carrier constructions and class-`38` aliases. A class-`37` result reference to `a8 03 32` supplies the support's exact rolling-ball jet rather than analytic geometry. Equal pcurve ranges replace the normalized interval and retain the exact degree-5 UV jets on their resolved neutral support surfaces. A spline whose two adjacent carriers are one sphere and one plane has an exact circular intersection carrier when the plane is secant, the section center is the sphere center projected onto the plane, the section radius is `sqrt(R²−d²)`, and both stored endpoints lie on that section within the carrier tolerance. A spline whose adjacent carriers are one cylinder and one plane has an exact conic carrier when the plane cuts the cylinder obliquely: the center is the cylinder axis-plane intersection, the ellipse axis is the plane normal, the minor radius is the cylinder radius, the major radius is `r/|a·n|` for unit cylinder axis `a` and plane normal `n`, and both stored endpoints satisfy both carriers and the ellipse equation within the carrier tolerance. Two cylinders with radii equal within the carrier tolerance whose axis lines intersect have two planar ellipse branches: for unit axes `a` and `b`, the branch plane normals are proportional to `a−b` and `a+b`, the corresponding in-plane major directions are the other sum or difference, and the minor radius is `r`. For unit major direction `m`, the major radius is `r/sqrt(1−(a·m)²)`. Orthogonal axes give the major radius `sqrt(2)r`. The stored endpoints must select exactly one branch; if they select none or both, the carrier remains unresolved. These analytic carriers are full-circle or full-ellipse geometry; no edge parameter interval or pcurve is assigned without a branch witness or native parameter incidence selecting one endpoint arc. A same-face spline row is an exact line when its two endpoints lie on the carrier and their segment is a cylinder generator parallel to the axis or a cone generator passing through the apex; the line uses distance parameterization over the endpoint interval. An exact `a5 03 32` rolling-ball limit curve supplies a standard spline edge's 3D carrier when both physical endpoints have unique curve parameters, both endpoints and the parameter midpoint lie on every resolved adjacent face carrier, and the solved topology selects exactly one limit-curve candidate for the unordered endpoint pair. The two limiting loci are channels of one rolling-ball jet and carry no separate endpoint-occurrence reference. All within-tolerance candidates for one physical endpoint must occupy one parameter-tolerance cluster. Two separated parameter occurrences invalidate the endpoint binding even when their residuals differ. The edge uses the selected parameter subinterval; reversing the physical edge reverses that interval. Candidate pairs seed an otherwise empty endpoint domain but do not narrow an independently established domain because the limit-curve inventory is not exhaustive. A standard spline row retains an unknown spatial carrier when neither a separately framed native curve nor its support construction resolves.

A selected limit-curve pair corroborates endpoint identity as an unordered pair. Its parameter order does not replace an object-stream edge direction.

Generated analytic circles and ellipses use their canonical angular edge parameter, independent of the native interval used by a support pcurve. The intcurve context maps that angular interval affinely to the shared native pcurve interval, and reverses both support pcurves when their stored direction is opposite to the selected endpoint order.

Endpoint angles alone identify the full analytic carrier, not the serialized edge interval. A derived circle or ellipse retains no edge parameter interval or pcurve until a face-side branch witness or a native parameter incidence selects one endpoint arc.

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

A sequential walker over the SURFACE section consumes exactly one fixed-length analytic record or 47-byte freeform core per face and terminates on the first `0x60` curve-support row. The unique contiguous chain fixes face-carrier order; raw `00 33` signature order does not, because identical signatures also occur inside parameter payloads.

**Standard analytic parameter records** (BE f32 unless noted): sphere `12 00 33 35 [cx cy cz radius]`; torus `1e 00 33 38 [cx cy cz ax ay major minor]` (`az = sign(major)·sqrt(1−ax²−ay²)`, major radius `|major|`); cone `1a 00 33 34 [apex_x apex_y apex_z ax ay semi_angle]` (`apex` is where radius=0, `az = sign(semi_angle)·sqrt(1−ax²−ay²)`, half-angle `|semi_angle|`); cylinder `1a 00 33 33 [px py pz ax ay radius]` (`az` sign carried by the sign of `radius`, radius `|radius|`). Sphere, torus, and cone parameters are inline in the kind record. Plane parameters use a tag-bridged record. Cylinder and torus records use the trimmed-face AABB center at marker-relative cylinder `+27..+38` and torus `+31..+42` as the witness under the chart and midpoint invariants above.

The standard torus carrier is the full surface of revolution of the minor circle about that axis, with major radius `|major|`. Where `minor` exceeds `|major|`, the point set contains the outer sheet `(ρ − |major|)² + h² = minor²` and the inner sheet `(ρ + |major|)² + h² = minor²`: `ρ` is the distance from the axis and `h` is the axial distance from the center. The face occupies the region of that surface that contains its boundary.

For each stored binary32 axis pair, compute `norm2 = f64(ax)*f64(ax) + f64(ay)*f64(ay)` before recovering `az`. If `1−norm2 <= 4*ε_f32`, set `az=0`; otherwise use `sign*sqrt(1−norm2)`, where `sign` is taken from the signed companion field. Normalize the recovered axis after this step. This removes binary32 unit-sphere roundoff while preserving a genuine third component and the stored hemisphere. A tag-bridged plane normal is normalized under the same rule. A zero or non-finite reconstructed direction does not define a carrier.

The standard binary32 cylinder, cone, sphere, or torus carrier is refined by a consolidated binary64 carrier of the same family when exactly one consolidated record reproduces every standard field under binary32 conversion. Axis matching converts the consolidated X and Y components to binary32, reconstructs Z from the unit-sphere equation with the consolidated Z hemisphere, and applies the standard normalization. Cylinder origin and radius, cone apex and half-angle, sphere center and radius, and torus center and radii must convert bit-identically. One consolidated carrier may refine multiple identical face carriers. No refinement is assigned when the converted fields are absent or select multiple consolidated records.

**Two-step param→face binding:** param→surface by shared tag (`plane.tag_u32 == prefix.target_u32`), then surface→face positionally (`surface_prefix[i]` → FBB row `i` by ascending offset). `0x60` `curve_support_row[i]` → spine `edge_row[i]` positionally.

### 5.9 Circle record `b2 03 19`

Payload layouts `0x32..=0x34` store `<record_id:compact> <center_pair:2f64le> <radius:f64le> <arc_range:2f64le> 01 <chart_shift:f64le>`. The radius is positive, both centre coordinates have magnitude at most `1e6`, the arc-length interval is strictly increasing, and the length-valued angular chart shift is finite. A complete circle satisfies `|(arc_hi-arc_lo)-2π·radius|<1e-9`.

### 5.10 Line-profile record `b2/b3/b4 03 0e`

The 72-byte payload is `<origin:3f64le> <direction:3f64le> <one:f64le> <parameter_min:f64le> <parameter_max:f64le>`. The direction is unit length, `one=1` bit-exactly, and the stored parameter interval is strictly increasing.

Every record defines a placed line carrier with the stored origin and direction. Its neutral parameter is signed distance in millimetres over the stored interval.

### 5.11 Cylinder record `b2 03 28`

Layout `0x5a` is `<origin:3f64le> <frame_token:u8> <vector:2f64le> <one:f64le> <radius:f64le> <u_range:2f64le> <v_range:2f64le> 07`. The vector is unit length and `one=1`. Frame token `0x19` makes `(vx,vy,0)` the axis and `(-vy,vx,0)` the reference direction. Frame token `0x1c` makes `(vx,vy,0)` the reference direction and `(vy,-vx,0)` the axis. Layout `0x52` is `<origin:3f64le> 1d <one:f64le> <one:f64le> <radius:f64le> <u_range:2f64le> <v_range:2f64le> 07`; its axis is `(1,0,0)` and reference direction is `(0,1,0)`.

For both resolved layouts, the radius is positive, both intervals are strictly increasing, and `u1-u0=2π·radius` within `1e-6`. The chart evaluates with `azimuth=U/radius` and `P(U,V)=origin+V·axis+radius·(cos(azimuth)·reference_direction+sin(azimuth)·(axis×reference_direction))`.

Layout `0x62` is `<origin:3f64le> 0e <vector:2f64le> <one:f64le> <radius:f64le> <u_range:2f64le> <v_range:2f64le> 03 <range_origin:f64le>`. The vector is unit length, `one=1`, the radius is positive, both intervals are strictly increasing, and `u1-u0≤2π·radius+1e-6`. The tail satisfies `range_origin=(u0+u1)/2−π·radius` exactly. It is a redundant origin for the stored partial circumferential interval, not an additional rotation. The cylinder axis is `(0,1,0)` and its reference direction is `(vector_x,0,vector_y)`.

The layout-`0x62` cylinder payload is exactly 98 bytes:

| Payload offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `f64le[3]` | cylinder origin |
| `+24` | `u8` | cylinder frame token `0e` |
| `+25` | `f64le[2]` | cylinder stored unit vector |
| `+41` | `f64le` | cylinder fixed unit scalar |
| `+49` | `f64le` | cylinder radius |
| `+57` | `f64le[2]` | cylinder U limits |
| `+73` | `f64le[2]` | cylinder V limits |
| `+89` | `u8` | cylinder terminal `03` |
| `+90` | `f64le` | cylinder redundant range origin |

A cylinder in the sheet ownership domain of §6.4 can use the spatial frame
layout `<origin:3f64le> <zero-mask:u8> <radial-components:f64le[]> <radius:f64le> <u_range:2f64le> <v_range:2f64le> 03 <range_origin:f64le>`.
Bits 0 through 5 correspond to the X, Y, and Z components of each of two
successive radial directions. A set bit elides the corresponding zero.
Bits 6 and 7 are clear. The directions form a perpendicular unit pair;
the first is the reference direction and their cross product is the axis.
The ranges are increasing, U spans at most one turn, and the range origin
is the midpoint of U minus `π·radius`. The chart uses `azimuth=U/radius`.
The consolidated `b2 03 28` axis-mask cylinder uses the same `origin:f64le[3]`
at `+0`, `zero-mask:u8` at `+24`, non-zero radial components, `radius`, `u_range`,
`v_range`, and either `07` (114 bytes when `zero-mask == 0`) or `03 <range_origin:f64le>`
(122 bytes when `zero-mask == 0`).

A sheet face can select this cylinder directly or through class `37`.
The analytic bridge starts with `85` and five allocation references; the
first selects the carrier. Its tail is `<kind> 05 <radius:f64le>
<control:2u8> 00{8} <01|05> 05`. Both control bytes are `03` or `05`.
Kind `05` selects a cylinder, and kind `09` selects a torus. The positive
radius agrees with the cylinder radius or the minor torus radius.

### 5.12 Cone record `b2 03 29`

The 184-byte payload is `<apex:3f64le> <direction_x:3f64le> <direction_y:3f64le> <axis:3f64le> <half_angle:f64le> <reference_radius:f64le> <angular_range:2f64le> <slant_range:2f64le> <angular_scale:f64le> <one:f64le> <zero:f64le> <angular_domain:2f64le>`. `reference_radius` is the conical-surface reference radius. It is independent of the active chart ranges and does not enter the native chart evaluator. The three directions form a right-handed orthonormal frame, `0<half_angle<π/2`, the angular scale is positive, and the slant interval is increasing. `|slant_min|≤1e-12` denotes the apex and canonicalizes to zero. The angular range is strictly increasing, spans at most `2π`, and lies inside the full-turn angular domain. The domain spans `2π` and has the same midpoint as the active range, within `1e-12`. The two fixed tail scalars are exactly `1` and `0`. In a sheet-owned cone the first triple is the reference origin and the stored angle is measured from the radial plane. The sheet chart uses the reference radius and the parameter formula of the corresponding reference-origin cone in §6.7, with no V shift. A reversed radial direction changes the angular sign and the chart winding. The apex form evaluates with `azimuth=U/angular_scale` and `P(U,V)=apex+V·(cos(half_angle)·axis+sin(half_angle)·(cos(azimuth)·direction_x+sin(azimuth)·direction_y))`.

### 5.13 Sphere record `b2 03 2a`

The 152-byte payload is `<center:3f64le> <stored_x:3f64le> <stored_y:3f64le> <stored_axis:3f64le> <radius:f64le> <azimuth_range:2f64le> <latitude_range:2f64le> <repeated_radius:f64le> <range_origin:f64le>`. The radius is positive. The azimuth interval is strictly increasing with span at most `2π`; the latitude interval lies inside `[-π/2,π/2]`. `repeated_radius` is bit-identical to `radius`. `range_origin` is bit-identical to `radius·((azimuth_lo+azimuth_hi)/2−π)` and is the redundant origin of the centered full-turn azimuth domain. Each stored direction has length `radius`; dividing the three directions by `radius` produces a right-handed orthonormal frame.

### 5.14 Torus record `b2 03 2b`

The 200-byte payload is `<center:3f64le> <direction_x:3f64le> <direction_y:3f64le> <axis:3f64le> <major_radius:f64le> <minor_radius:f64le> <major_range:2f64le> <major_domain:2f64le> <minor_range:2f64le> <minor_domain:2f64le> <major_scale:f64le> <minor_scale:f64le> <zero:f64le>`. The three directions form a right-handed orthonormal frame. Both radii and both scales are positive. Each angular range is strictly increasing, spans at most `2π`, and lies inside its corresponding full-turn domain. Each domain spans `2π` and has the same midpoint as its active range, within `1e-12`. Native parameters use the independent gauges `major_angle=U/major_scale` and `minor_angle=V/minor_scale`. Sheet-owned trims use the full-turn domains for their U and V limits. The point is `center+(major_radius+minor_radius·cos(minor_angle))·(cos(major_angle)·direction_x+sin(major_angle)·direction_y)+minor_radius·sin(minor_angle)·axis`.

### 5.15 Surface-of-revolution record `b2 03 2d`

The `00 33 30` kind tag selects a surface of revolution. A `b2 03 2d` frame has a 174-byte payload. Its complete width-one frame has 179 bytes. Offsets from that frame's start are `+5` reference lead (`08` or `0a`), `+6` nonzero profile reference (u16le), `+8` 12×f64le (axis origin XYZ + three basis vectors), and `+104` 4×f64le angular/profile bounds. Both reference leads carry a two-byte value. The fixed tail is `+136` controls `05 05`, `+138` positive angular scale (f64le), `+146` fixed unit scalars `1,1` (2×f64le), `+162` fixed zero (f64le), `+170` terminal `01`, and `+171` mean angular parameter (f64le), which exhausts the payload. For header width `w`, add `w−1` to these offsets and to the complete frame length. Consolidated `b2 03 2d` records also admit a 52-byte uncompressed tail (`1u32 1u32` and `<flag:u32le <= 1>` in place of `05 05` and `01`). The three basis vectors form a right-handed orthonormal frame. Both stored ranges are strictly increasing. Three normalized relations hold to f64 bit-equality: `angular_lo/scale==0.5`, `(angular_hi−angular_lo)/scale==2π`, and `mean/scale==π+0.5`. Consolidated journal `b2 03 2d` records also resolve `allocation_ref`-addressed class-`16`, `18`, `20`, `21`, or `24/25`-aliased profile curves over the stored profile interval with `0 < (angular_hi − angular_lo)/scale <= 2π + 1e-6`.

A revolution profile binds to exactly one complete `b2 03 19` circle with an arc-length interval bit-identical to the stored profile interval. Numeric equality between the unresolved profile reference and a circle record identity supplies no binding. Missing or multiple interval matches leave the profile unresolved. Let `(X,Y,A)` be the revolution's right-handed frame, `O` its axis origin, and `(c1,c2,r)` the circle fields. The model-space profile circle has center `(O·X)X + c1Y + c2A`, normal `X`, zero-angle direction `Y`, radius `r`, and the stored profile interval. The surface revolves that directrix about `(O,A)` over `[angular_lo/scale, angular_hi/scale]`.

For `c1 != 0`, the construction is an exact torus with center `(O·X)X + c2A`, axis `A`, zero-azimuth direction `sign(c1)Y`, major radius `|c1|`, and minor radius `r`. The minor radius may exceed the major radius. A face-local free-form carrier binds to this torus only when every boundary vertex lies on exactly one resolved revolution carrier. When an edge construction names two face carriers bound to the same torus, its endpoints select a unique meridian-circle center and its endpoint sweep equals the stored profile-interval length divided by `r`; that edge is the corresponding exact meridian arc. Missing or multiple face-carrier or meridian-center matches remain unresolved.

---

## 6. Object-stream record framing (`a5` / `a8` / `b5` families)

The object stream is a contiguous run of length-framed records in two width-prefixed families.

```text
A-family (u32 length):  byte0 = 0xA4 + W  (a5/a6/a7 for W=1/2/3), flag 0x03/0x13/0x83
  +2 class  +3 payload_len:u32le  +7 header_token (W bytes)  payload @ +7+W  next @ +7+W+payload_len
B-family (u8 length):   byte0 = 0xB1 + W  (b2/b3/b4), flag bytes 0x03/0x13/0x83
  +2 class  +3 payload_len:u8  +4 header_token (W bytes)  payload @ +4+W  next @ +4+W+payload_len
```

Header width and flag are independent; all three flags occur with width-1 records and wide records retain flag `0x03`. The header token is a retained compact integer, not a per-record object id. In a consolidated class-`5e` edge header, width 1 stores `4n+1`, width 2 stores `04 <n:u8>`, and width 3 stores `08 <n:u16le>`. Use the shortest admitted width: 1 for `n <= 63`, 2 for `64 <= n <= 255`, and 3 for larger u16 values. The integer does not select the edge payload grammar, reference forms, terminal, flag, or definition class. Retain its raw encoding and declared width independently of the five-reference payload. The native `header_token` field stores the little-endian packed token bytes; it is not the decoded compact integer. The frame is length-closed (walking lands exactly on each next record and on the cluster end). A literal marker scan (e.g. `find b"\xa5\x03\x20"`) is both lossy (misses wide-header `a6`/`a7` records, real geometry) and noisy (in-payload coincidences); census by the frame walk, not by marker hits. The compact integer code (shared by `4n+1` header ints and leading operands): read byte `F`: if `F ≡ 1 (mod 4)` value is `(F−1)/4`; if `F = 4·w`, value is the next `w` bytes LE.

An `allocation_ref` accepts the compact integer code, `06 <u8>`, `0a <u16le>`, or one nonzero byte whose low two bits are `10` or `11`. The encoding form is part of the reference. In payload references, a one-byte `4n+1` reference is backward distance `n` in the local allocation, a one-byte `4n+3` reference is zero-based owned-child ordinal `n` (`address + n + 1`), and `4w` (`w`-byte LE), `4n+2`, `06 <u8>`, and `0a <u16le>` are distinct explicit selector forms (`06 <u8>` and `0a <u16le>` also resolve forward `address + n + 1` in owner closure). In frame headers, `4n+1` and `4w` tokens step the running allocation address forward by `+n`, whereas `4n+3`, `06 <u8>`, `0a <u16le>`, and width-4 `0e <u24le>` header tokens step the running allocation address backward by `-(n+1)` (checked against underflow) and charge `source.allocation-backward-delta-inferred` when applied.

Object-stream `05 08 01` coordinate rows are unframed allocations outside the complete A/B and B5/A8 record ranges. Marker-like bytes within a length-closed payload are payload data and do not participate in endpoint-locus binding.

### 6.1 `a5 03 34` freeform surface (consolidated class)

Payload: `degU` and `K_U` (`4n+1` codes), array marker (forms below), `K_U` distinct finite U knots (f64le), then `degV`/`K_V`/marker/V-knots, a mode byte (`0x01` non-rational / `0x05` rational), the pole grid (nu×nv×3 f64le, 24-byte stride), an optional weight payload, and a limit/parameterization tail. **Only strictly increasing distinct knots are stored.** A direction with exactly two distinct knots is a single Bézier span for every positive stored degree: both endpoint multiplicities are `degree+1`, and the pole count is `degree+1`. Degree-1 and degree-3 directions use clamped multiplicities `[degree+1,1,…,1,degree+1]`. Degree 5 uses the clamped C2 policy `[6,3,…,3,6]`, so `n_control = Σmult − degree − 1 = 3·K`. Poles and `05 08 01` vertex coordinates share the identity world frame. Rational weights (mode `0x05`) are either `00` followed by a complete `nu×nv` f64le grid or a row program. A row command is `01` or `05` followed by a row control; `05` also stores a count. Command `02` copies the preceding expanded row. Mode `0x05` also stores the weight grid as `nu×nv` finite positive `f64le` values in pole order. That direct grid charges `geometry.surface-weight-grid-inferred`. The tail carries current-limits + original parameterization (`param_after = coef·param_before + shift`) and extrapolation flags/data.

The array marker is `0x0c` or `0x08` followed by one canonical one-byte
`4n+1` compact value (`0 ≤ n ≤ 63`). A sheet-owned surface admits every
such compact value. A non-owned surface restricts the compact value to
decoded integers one through five.

The three-byte weight-row prefix stores its command and row control:

| Weight-row offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | row command `01` or `05` |
| `+1` | `u16le` | row control |

The five-byte repeated weight-row prefix adds one field:

| Weight-row offset | Type | Meaning |
| --- | --- | --- |
| `+3` | `u16le` | leading-repeat count for command `05` |

Command `01` with row control `0003` or `0007` stores `ceil(nv/2)` finite nonzero f64le seeds. Append the first `floor(nv/2)` seeds in reverse order to complete the row.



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

The 6-byte `b2 03 2e 01 05 05` record following an `a5 03 34` core is a standalone object.

A class-`2e` sheet surface wrapper contains one allocation reference to a
class-`34` tensor surface. The wrapper uses the referenced chart unchanged.

### 6.2 `a5 03 32` freeform 3D curve / rolling-ball fillet

Frames an explicit rolling-ball surface jet. A `u32le`-headed `a5 03 32` record uses `<count:u32le> <degree=5:u32le> <count_repeat:u32le>` (`2 <= count <= 4096`, `count == count_repeat`), knot marker `0x04` or `0x00 <flag:u32le>`, `count` strictly increasing `f64le` knots, `0x01`, and three `count × 10 × f64le` jet blocks in position, first-derivative, and second-derivative order. The width-1 frame header token is one canonical compact integer, encoded as `4n+1` for `0 ≤ n ≤ 63`; it is not a fixed enumeration. The header value does not select the construction kind, site count, degree, or numeric-continuation length. Retain its raw canonical value independently of the class-specific payload. The payload header is (`K`, degree 5, K-repeat, array marker), followed by K distinct knots and three K×80-byte blocks carrying values, first derivatives, and second derivatives. The array marker is the one-byte `0x0c` form, `0x08` followed by one canonical `4n+1` compact value, or `0x08 0x0f`. In a sheet-owned jet, the second byte after `0x08` also admits the `4n+3` compact form. Both compact forms close the same array header. Each aligned row has ten f64 channels: Limit1 `[0:3]`, Limit2 `[3:6]`, Center `[6:9]`, θ `[9]`, satisfying `|Center−Limit1|=|Center−Limit2|` and `θ = 2·arcsin(|Limit2−Limit1|/(2·|Limit1−Center|))`. Every scalar channel is reconstructed fit-free by the stored per-span quintic Hermite jet. The surface is `P(t,φ) = Center(t) + Rot(Limit1(t)−Center(t), normalize((Limit1(t)−Center(t))×(Limit2(t)−Center(t))), φ·θ(t))`. The complete aligned jet defines the native procedural carrier with multiplicity six at every piece boundary. Per-site radius classifies constant versus variable-radius instances. A part with freeform edges can carry zero `a5 03 32` records.

The rolling-ball tail starts after the knot lane and the three jet blocks. If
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
| `+0` | `bytes[6]` | absent scalar jet: `05 00 00 00 00 00` |
| `+6` | `f64le[2]` | maximal U limits |

The 87-byte form adds one `f64le` copy of the reference scalar. The absent-jet
branch supplies no parameter map.

The 89-byte form has a six-byte branch `05 00 a b 00 00`, where `a` and `b` are each zero or one. It then stores maximal U limits, one bit-identical reference-scalar copy, and a two-byte zero terminal. The branch state is retained with the source record.

| Suffix offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[6]` | branch `05 00 a b 00 00` |
| `+6` | `f64le[2]` | maximal U limits |
| `+22` | `f64le` | reference-scalar copy |
| `+30` | `bytes[2]` | zero terminal |

The 89-byte form with branch `01 00 a b 00 00` uses the same suffix field
offsets. Current V runs from zero to twice the reference scalar. Divide
native V by the reference scalar to obtain the multiplier of the stored
opening angle. The terminal scalar equals the reference scalar.
For a variable-radius section, evaluate the first rail and center at the
section's U parameter. Their distance is the section radius.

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

The compact tag is separate from a physical file offset, record ordinal, allocation reference, and framed header token. Numeric equality supplies a candidate for an admitted typed identity relation; uniqueness and that relation's chart and endpoint invariants must also hold. Tags in separate factories or documents do not define a common identity.

The complete consolidated A-family width-1/2/3 class-`34` surface and B-family width-1/2/3 class-`27`, `28`, `29`, `2a`, `2b`, and `2d` carrier payloads store geometry without their own persistent surface tag. The class-`2d` profile reference names its profile. A unique construction or geometric witness can bind one of these carriers as neutral support geometry. Such a binding does not assign `op1` to the carrier record. An unresolved support retains its tag and pcurve; numeric proximity and equal geometric loci do not supply the missing identity relation.

`b2 03 20` is the B-family form with the same support reference, degree, knot-site parameters, U/V values, first derivatives, second derivatives, and native range. Wide `a6/a7` and `b3/b4` records use identical payload grammars. The standard trailer is `07` or `07 00`. A sheet-owned occurrence also uses
`07 01 <control:u8> 00` after the active interval. The control is odd and is
retained independently of the knot, derivative, and active-interval lanes.

Class-`0x21` (`A_21` and `B_21`) `u32le`-headed 2D B-spline pcurves store `<support_ref> 00 00 <degree:u32le> <nknots:u32le> <knot_marker> <knots:f64le[nknots]> <mult_mode> <poles:f64le[2*pole_count]>`, where `degree` is `1`, `3`, or `5` and `2 <= nknots <= 4096`. `knot_marker` is `0x04` or `0x00 <flag:u32le>`, and `knots` are strictly increasing. `mult_mode` is `0x01` (clamped interior multiplicity `3` for degree `5` when `nknots > 2` and `1` for degrees `1` and `3` or `nknots == 2`, with endpoint multiplicity `degree + 1`) or `0x00 <multiplicities:u32le[nknots]>` (explicit positive multiplicities up to `degree + 1` where `pole_count = sum(multiplicities) - degree - 1 > degree`). Compact class-`0x21` (`0x1a`, `0x3a`, `0x1e`, and `0x3e`) pcurves store `<support_ref> <form:0x1a|0x3a|0x1e|0x3e> [span_count:compact] <chord_len:f64le> <degree:compact(1..=5)> <nknots:compact(2..=4096)> <marker> <knots:f64le[nknots]> [mults:compact[nknots]] <poles:f64le[2*pole_count]> [trailing:4n+1]`. Forms `0x1e` and `0x3e` are single-span encodings that omit `span_count` (implying `span_count == 1`); forms `0x1a` and `0x3a` store `<span_count:compact>`. Non-extended forms (`0x1a` and `0x1e`) require `span_count == nknots - 1` (so `nknots == 2` for `0x1e`), accept marker `0x0c` (implicit multiplicities) or `0x04` (explicit `compact` multiplicities), and store no trailing byte. Extended forms (`0x3a` and `0x3e`) admit `1 <= span_count < nknots`, markers `0x0c` or `0x08 <extra:compact>` (implicit multiplicities) or `0x04` or `0x00 <extra:compact>` (explicit `compact` multiplicities), and one trailing `4n+1` byte. With implicit multiplicities, endpoint multiplicity is `degree + 1` and interior multiplicity (when `nknots > 2`) is `1` for degrees `1..=3` and `3` for degree `5` (multi-span degree `4` requires explicit multiplicities). With explicit multiplicities (`0x04` or `0x00`), each stored `compact` multiplicity lies in `1..=degree + 1` with `pole_count = sum(multiplicities) - degree - 1 > degree`.

The extended single-span form `0x7e` stores degree 5, one active knot span,
implicit endpoint multiplicity 6 and interior multiplicity 3, a trailing-span
count, and one compact terminal control. Marker `0c` supplies zero leading
spans; `08 <leading:compact>` supplies the leading-span count. Leading,
active and trailing spans exhaust the stored distinct knot intervals. The
terminal control is 1 in the ordinary form. A padded form with at least one
leading or trailing interval carries terminal control 2. Its control role
remains unassigned; see PT-01.


Class-`0x20` (`A_20` and `B_20`) `u32le`-headed quintic UV jet pcurves store `<support_ref> <degree:u32le> <nknots:u32le> <knot_marker> <knots:f64le[nknots]> 01 <nknots2:u16le> <lane_flag:u16le> <u,v,du,dv:f64le[4*nknots]> 01 00 <d2u,d2v:f64le[2*nknots]>`, where `degree == 5`, `2 <= nknots <= 4096`, `knot_marker` is `0x04` or `0x00 <flag:u32le>`, `knots` are strictly increasing, `nknots2 == nknots`, and marker `01 00` precedes the second-derivative lanes. An optional 18-byte `fe ff` range tail appends `<t0:f64le> <t1:f64le> fe ff` with `t0 < t1` after the second derivatives; an empty tail selects `[knots[0], knots[nknots-1]]`.

A `b2 03 18` UV line pcurve with a one-byte `support_ref` and marker `00 00` has a fixed 51-byte payload `<support_ref:u8> <marker:00 00> <u0:f64le> <v0:f64le> <du:f64le> <dv:f64le> <t0:f64le> <t1:f64le>` with `t0 < t1`, defining `(u(t), v(t)) = (u0 + t*du, v0 + t*dv)` on `[t0, t1]`.

An uncompressed `u32le`-headed `A_34` (`a5 03 34`) NURBS surface stores U then V axes, `[mode:u16le]` (`0` polynomial, `1` rational), `u_count * v_count` XYZ poles (`3×f64le`), optional `u_count * v_count` positive `f64le` weights when rational, and a tail of at least 152 bytes. Each axis stores `<degree:u32le> <distinct_count:u32le>` (`1 <= degree <= 64`, `distinct_count >= 2`), knot marker `0x04` (or `0x00` plus `<flag:u32le>`), `distinct_count` strictly increasing `f64le` distinct knots, and multiplicity mode `0x01` (standard clamped interior multiplicity `1` for degrees `1..=3` or two knots, `2` for degree `4`, and `3` for degree `5`) or `0x00` plus `distinct_count` explicit `u32le` multiplicities in `1..=degree+1`. A degree-4 axis with more than two distinct knots charges `geometry.nurbs-degree4-interior-inferred`. A 152-byte `A_34` tail stores `<u_lo,u_hi,v_lo,v_hi:u16le[4]>` at `+0` (`u_lo == 1`, `v_lo == 1`, `u_hi > 0`, `v_hi > 0`), `<u_min,u_max,v_min,v_max,1.0,0.0,1.0,0.0:f64le[8]>` at `+8` (admitting `|scale - 1.0| <= 1e-12` with zero shift), 76 reserved bytes at `+72`, and `fe ff fe ff` at `+148` (or in the final four bytes of any tail of 152 or more bytes). When `[u_min, u_max, v_min, v_max]` differs from the full knot extents `[u_knots[0], u_knots[last], v_knots[0], v_knots[last]]`, the surface retains the full knot domains and charges a surface-parameters-not-transferred loss.

When the `op1` support identity equals the persistent record identifier of exactly one class-`19` analytic circle and the pcurve has constant V with the same arc-length U range, that circle is the pcurve's support. Repeated class-`19` records carrying the identity leave the support unresolved. Without an identity match, the same chart invariants bind a circle only when exactly one class-`19` record satisfies them.

A consolidated class-`0x28` cylinder retains the compact representation operand when its complete frame header closes under the compact grammar. The packed header token and declared width are retained for every cylinder. A class-`0x20` support operand selects a cylinder only when that value occurs on exactly one retained cylinder and on no class-`19` record, and both pcurve endpoint lifts reach serialized object-stream vertices within `2e-3` mm. A duplicate operand or a failed endpoint witness leaves the support unresolved. Other consolidated analytic carriers require their chart and endpoint witnesses. Cylinder frames retain their own byte offsets and parameter domains independently of adjacent class-`0x60` reference lists.

When the class-`0x20` support identity equals the tag of exactly one decoded standard `00 33` carrier in the face-local `SurfacicReps` roster, that carrier is the pcurve support. The pcurve uses the carrier's stored parameter chart without a rechart. Its parameter-interval endpoints must lift through that carrier to the edge's serialized endpoint loci before the side can bind to a standard edge or face. Duplicate standard carrier tags, an unknown carrier geometry, or a failed endpoint lift leave the side unresolved; the decoder does not select a face-local row by output order.

Before this standard-carrier lookup, a class-`0x20` `op1` identity is canonicalized through the outer alias rows in §7.5 when its raw tag selects exactly one retained alias row with a canonical surface-roster tag. A direct surface-support row canonicalizes to its own tag. A grouped non-surface row canonicalizes to the tag of the unique direct surface-support row with the same `(prototype, group_id)`. A missing group target, duplicate raw alias tag, or duplicate direct target produces no canonical identity and prevents the standard-carrier lookup; the raw alias tag is not used as a fallback. This alias closure applies to the persistent support identity only. B5 object-stream references and allocation operands remain in their own namespaces.

For a validated class-`2b` torus chart, stored pcurve coordinates map to neutral torus angles as `u = U/major_scale` and `v = V/minor_scale`. The torus is the pcurve's support when both endpoint lifts match stored object-stream vertices within `2e-3` mm and exactly one class-`2b` chart satisfies that relation. Multiple matching torus charts leave the support unresolved.

For a validated class-`2a` sphere chart, stored pcurve coordinates are the neutral azimuth and latitude angles multiplied by the sphere radius; divide both coordinates and both derivative lanes by the radius to obtain the neutral chart. The sphere is the pcurve's support when both endpoint lifts match stored object-stream vertices within `2e-3` mm and exactly one class-`2a` chart satisfies that relation. Multiple matching sphere charts leave the support unresolved.

For a co-parametric edge block, each uniquely bound analytic carrier lifts every pcurve definition site into the common edge parameterization. A NURBS carrier with signed normal offset `d` lifts a site as `S(u,v) + d·normalize(Su(u,v)×Sv(u,v))`; a degenerate tangent pair has no lift. When neither side has an analytic binding, the ordered pair of zero-offset NURBS carriers is bound only when exactly one ordered carrier pair gives equal site counts and index-aligned 3D sites agreeing within `2e-3` mm. A repeated or alternate agreeing carrier pair leaves both sides unresolved. A nonzero NURBS offset requires a previously bound side to provide the shared 3D sites. All liftable sides have equal site counts and their index-aligned 3D sites agree within `2e-3` mm. Disagreement invalidates the shared locus sequence rather than selecting one side. Its first and last sites are the shared 3D endpoint loci.

A resolved edge block binds to a standard edge when its shared 3D endpoint loci match the vertex positions of exactly one pcurve-less standard edge within `2e-3` mm. Either endpoint order matches; the reverse order reverses every side pcurve over the block's parameter range. The block's two sides bind to that edge's two face carriers by locus identity: a side with a uniquely bound carrier takes the standard carrier with the same locus, and the free side takes the other. The block carries no face reference, so no other correspondence between a side and a face exists.

Each side stores its jet in its own carrier's chart. The free side's carrier is not the standard face carrier, so its stored chart needs a chart relation before the jet describes the face:

| free-side standard carrier | chart relation | recovery                               |
| -------------------------- | -------------- | -------------------------------------- |
| plane                      | plane isometry | solved from the block's shared 3D loci |
| any other kind             | none defined   | none                                   |

The plane isometry is the one rigid motion of the parameter plane that carries every stored definition site onto the image of its shared locus in the target plane's chart. It exists when every shared locus lies on the target plane and the stored sites are not collinear. It applies to the stored positions, and its linear part alone applies to the stored first and second derivatives.

A side pcurve binds to a face's coedge only with an endpoint-lift witness: the pcurve's parameter-interval extremes, mapped through that face's carrier, reach the edge's two vertex positions in either order, within `0.01` mm widened by any stored edge, vertex, or face tolerance. A carrier with no geometry has no chart, admits no witness, and keeps the pairing. Each side takes the witness independently; a side without it is not bound.

A complete consolidated edge run is the contiguous framed sequence `F:20, F:20, B:23, B:06, B:06, B:5e`, where both class-`20` records use the same A or B family. The first two records are its side pcurves, `23` is their shared parameter packet, the two `06` records are the side uses in the same order, and `5e` is the native edge node. In the five-reference `5e` layout the references identify, in order, the 3D curve support, start vertex, end vertex, start endpoint parameter, and end endpoint parameter. Curve and parameter references use compact integers. Each vertex reference independently uses a compact integer, `06 <u8>`, `0a <u16le>`, or a raw byte that is not a compact token. An intervening framed record terminates the run.

The compact successor edge run is `B:5e, B:24, B:06, B:06`. Let `d` be the class-`24` compact operand. The node endpoint selectors are `(1,2)` and the two use vectors are `(1,d+1)` and `(2,d+2)`, with senses `88` and `84`. Checked addition is required. A compact counted class-`62` owner uses only `4n+3` references to name zero-based allocation ordinals of owned class-`5e` frames. The allocation sequence begins with the first contiguous frame after the owner packet and ends at a source boundary, framing gap, class-`5f` or class-`62` frame, or the single-child class-`65` separator. Edge-node ordinals therefore identify occurrences within that owner allocation, not objects in the file-global journal.

A separate width-coded class-`5e` production has a five-byte payload: four
one-byte allocation references followed by one terminal. Each reference uses
`4n+1` or `4n+3`. The terminal uses the same single-byte decomposition as the
five-reference production. The observed terminals are `01`, `02`, `21`, and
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

Stored target sites follow the affine coefficients or both sample arrays. Every site is finite and inside the target interval. Lower and upper sites, when both present, are ordered. Sites may be interior trim bounds.

Every scalar is finite. Lead `0a` appends one fit-tolerance word after the sites, with `fit_tolerance >= abs(signed_accuracy)`. Fit tolerance is a distinct field. Lead `0b` omits that word and requires signed accuracy to be zero, retaining its sign. The selector-derived fields consume the complete frame. The two operands identify source-local parameter representations; the record contains parameter relations, not Cartesian geometry.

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

Every complete run is retained as a typed native historical edge record referencing the two typed pcurve records by identity. It retains the shared range and tolerance, both use vectors and senses, endpoint identities, local selectors, and terminal node layout byte.

### 6.4 Consolidated guide and topology metadata

- **`a5 03 39`** stores `K`, degree, repeated `K`, distinct finite knots, three `K × 6 × f64le` blocks, and a 48-byte tail. Every scalar in the three blocks is finite. Each position-site pair is two triples `(P,Q)` satisfying `|Q−P|=1`; `P` is a guide-curve point and `Q−P` is its unit reference direction. The next two blocks contain first and second derivatives of all six channels. For degree 5, the first three channels of the position and derivative blocks define the exact guide curve. Each knot span becomes one quintic Bézier segment using its two endpoint positions, first derivatives, and second derivatives; adjacent segments join in one non-rational clamped B-spline with multiplicity six at every stored knot.
- **`a5/a6/a7 13 16` degree-5 NURBS curve:** the payload is `<5:compact> <K:compact> 0C <distinct_knots:f64le^K> 01 <control_points:[f64le;3]^(6+3·(K−2))> <1:compact> <2:compact> <range_origin:f64le=0> <knotK−1:f64le> <scale:f64le=1> <offset:f64le=0> 00 07`, with `2 <= K <= 8192`. Distinct knots are finite and strictly increasing. The repeated upper limit is bit-identical to the final distinct knot. The neutral non-periodic curve expands each endpoint knot six times and each interior knot three times.
- **`b2/b3/b4 03 0f` spatial circle:** the complete payload is fourteen finite `f64le` values: `<center:3> <reference_direction:3> <transverse_direction:3> <radius> <parameter_lower> <parameter_upper> <scale=1> <chart_shift>`. Both directions are unit and mutually perpendicular. Their cross product is the circle axis. Radius is positive and `parameter_lower < parameter_upper`. Parameters are arc lengths in millimetres.

When these clamped NURBS or bounded spatial-circle carriers are the complete geometric population and no surface graph is present, each carrier is one wire edge. The NURBS edge range is its knot domain. The circle edge range is the stored arc-length interval divided by its radius. Evaluating those exact ranges supplies the edge vertices.

- **`b2/b3/b4 03 16` rational NURBS curve:** the payload is `<degree:compact> <2:compact> 0C <knot0:f64le> <knot1:f64le> <1:compact> <control_points:[f64le;3]^(degree+1)> <weights:f64le^(degree+1)> <1:compact> <1:compact> <knot0:f64le> <knot1:f64le> <scale:f64le=1> <offset:f64le=0> 00 07`. The degree is in `1..=64`, both knots are finite with `knot0 < knot1`, every coordinate is finite, and every weight is finite and positive. The repeated knots are bit-identical to the first pair. The neutral curve is one non-periodic clamped span with each endpoint knot repeated `degree+1` times. Control points and weights retain source order. Consolidated polynomial (`0x01`) `A_16`/`B_16` curves with `2 <= K <= 4096` distinct knots also admit `<degree:compact(1..=64)> <K:compact> <marker:0x0c|0x04> <knots:f64le[K]> [mults:compact[K]] 01 <control_points:[f64le;3]^control_count> <start_span=1:compact> <end_span=K-1:compact>` followed by a fixed 34-byte domain tail (`dom0:f64le` at `+0`, `dom1:f64le` at `+8`, `scale:f64le=1.0` at `+16`, `offset:f64le=0.0` at `+24`, and terminal `00 07` at `+32`). Marker `0x0c` selects implicit clamped multiplicities (endpoint `degree + 1`, and for `K > 2` interior multiplicity `1` in degrees `1` and `3` or `3` in degree `5`; any degree `1..=64` when `K == 2`). Marker `0x04` precedes `K` explicit `compact` multiplicities (endpoints equal to `degree + 1`, interior multiplicities in `1..=degree`, any degree `1..=64`) with `control_count = sum(multiplicities) - degree - 1 > degree`. The 34-byte domain tail admits full `[knot0, knotK-1]`, zero-origin `[0, knotK-1]`, or terminal-span `[0, knotK-1 - knotK-2]` limits within `1e-6 * max(1, |knotK-1|, |knotK-2|)`. A `u32le`-headed `0x16` NURBS curve uses the `u32le` axis grammar in §6.3, `[mode:u16le]` (`0` polynomial, `1` rational), poles, optional weights, `<start_span=1:u16le> <end_span>0:u16le>`, `<dom0:f64le> <dom1:f64le> <scale=1:f64le> <offset=0:f64le>`, and a tail of at least 3 bytes ending in `fe ff`.
- **`b2/b3/b4 03 18` parameter-space record:** header token `5`, then a compact unsigned operand, a control byte, and an ordered finite `f64le` lane. The operand names a source-local curve or parameter representation within its enclosing production. Equal values in separate productions do not join. Several records may use one operand. The compact forms are inline `4n+1` for values 0 through 63, `04 <u8>`, `08 <u16le>`, `0c <u24le>`, and `10 <u32le>`. Retain the value and exact encoding. For a one-byte inline operand, the parameter-space payload prefix is:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+0` | `u8` | inline compact representation operand |
| `+1` | `u8` | scalar control |
| `+2` | `f64le` | first stored scalar |

For an operand occupying `w` bytes, the control is at `+w` and the scalar lane starts at `+(w+1)`. The complete payload length is `w+1+8·count`. A control below `0x20` with low two bits `01` stores the conceptual tuple `(U,V0,V1)` of a constant-U line; low bits `02` store `(V,U0,U1)` of a constant-V line. Bits `10`, `04`, and `08` omit the first, second, and third tuple field respectively. Each omitted field is exact zero. The lane is the ordered subsequence of fields whose omission bit is clear, with count `3−popcount(control & 0x1c)`. This production requires at least one stored scalar.

Control `08` stores `(t0,originU,originV,dirU,dirV)`, with `t0<0` and a unit direction under `1e-12` absolute norm tolerance. Its parameter interval is `[t0,−t0]` and its line is `P(t)=origin+t·direction`. Controls `48` and `88` store `(t0,originU,originV)` with `t0<0` and the same symmetric interval. They select a V-axis or U-axis locus respectively; the omitted direction sign requires an enclosing directed relation. All scalars are finite and the lane consumes the frame exactly. Other controls and non-closing lanes do not enter this production. The first two operands of an adjacent scalar class-`24` map refer to the source and target local representations defined in §6.3. Operand values alone supply no side, endpoint, or carrier identity.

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

The sheet class-`21` pcurve stores a compact operand, a chart prefix,
degree and distinct-knot count as compact unsigned integers, an array marker,
the increasing f64 knots, optional explicit multiplicities, and the UV pole
pairs. Prefix `1e <span:f64le>` selects one span of degree one through five.
Prefix `1a <spans:compact> <last_span:f64le>` selects a degree-five
spline with threefold interior knots under marker `0c`, or explicit `compact`
multiplicities (endpoints equal to `degree + 1`, interior multiplicities in
`1..=degree`) following the knots under marker `04`. Prefix
`16 <scalar:f64le> <span:f64le>` selects one degree-eleven span with a
finite positive scalar. End knots have multiplicity degree plus one.
The stored span equals the difference between the last two active knots.

Prefixes `3a <spans:compact> <last_span:f64le>`, `3e <span:f64le>`, and
`7e <span:f64le>` select extended degree-five splines. Prefixes `3e` and
`7e` have one active span. The array marker `0c` sets the leading count to zero
with threefold interior knots; `08 <leading:compact>` stores a leading count,
including zero, with threefold interior knots. For prefix `3a`, marker `04`
sets the leading count to zero and `00 <leading:compact>` stores a leading
count, both with explicit `compact` multiplicities following the knots. A
compact trailing extrapolation count follows the poles. Prefix `7e` then ends
with control `05`. The leading, active, and trailing span counts sum to one less
than the distinct-knot count. The active interval starts at the leading
span count and covers the declared active spans. The NURBS keeps all poles
and knots, including both extrapolation regions.

Prefix `0e` selects an explicit-domain cubic. Its payload after that prefix
is `<span:f64le> <upper:f64le> <lower:f64le> 0d 09 0e
<lower:f64le> <upper:f64le> <UV poles:4*(2*f64le)>`. The limits repeat
exactly, `lower<upper`, and `span=upper-lower`. Both endpoint knots have
multiplicity four. The fourth pole exhausts the payload.
The sheet circle form adds `05 05` between the two center coordinates
and the radius, followed by the two arc-length limits and the usual chart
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
class-`39` guide jet and one to a profile pcurve. The reference lane starts
with `82`. Its tail is `05 01 01`, a finite signed binary64 value, a unit
vector, and the four increasing U and V limits. The guide jet supplies
two XYZ positions and the first and second derivatives of both positions
at each knot. For the reconstructed quintic curves `P` and `Q`, let
`D(U)=unit(Q(U)−P(U))`. The origin is `P(U)` when the stored V limits start
at zero and increase into positive V. The origin is `Q(U)` for the negative
V form. The chart adds `V·D(U)` to that origin. Its U domain is the guide's
knot interval.

A sheet class-`31` offset cache can name the class-`39` guide directly.
Its basis uses `P(U)` as the origin and adds the stored signed distance
along the unit normal of the ruled chart. The outer class-`30` reference
confirms the U and V intervals of the cached result. The guide knot interval remains the offset chart's U domain.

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

A five-reference B-family class-`37` rolling-ball construction has payload `85 <allocation_ref[5]> 11 05 <radius:f64le> <middle0:u8> <middle1:u8> <zero:f64le> 01 05`. The radius is positive and the zero lane is exact zero. In the backward-distance form the middle controls are `03 05`. The five references select, in order, an `A:32` rolling-ball carrier, two support records of class `B:30` or `B:2e`, and two class-`20` A- or B-family support pcurves in the same contiguous logical record source. The two pcurves correspond by index to the two supports. The sheet-group allocation form admits `01`, `03`, or `05` in the first middle control and `03` or `05` in the second. This sheet form also admits terminal `01 09` when the middle controls are `01 03`; the other admitted middle-control pairs require terminal `01 05`.

The seven-reference B-family class-`37` rolling-ball construction has payload
`87 <allocation_ref[7]> 11 0d <controls:u8[3]> <zero:bytes[8]> 01 05`.
Each control is `03` or `05`. The first reference selects an extended
`A:32` carrier. The remaining references select B-family classes
`(2e|38)`, `(27|30)`, `(18|20)`, `(18|20)`, `(2e|37|38)`, and `(18|20)`,
in that order. The complete terminal exhausts the payload.

An eight-reference B-family class-`37` construction payload is `88 <allocation_ref[8]> <tail:14B>`. Its complete tail is:

| Tail offset | Encoding | Field |
| --- | --- | --- |
| `+0` | `bytes[4]` | construction controls `11 09 03 03` or `11 09 05 05` |
| `+4` | `bytes[8]` | construction zero lane |
| `+12` | `bytes[2]` | construction terminal `01 05` |

Reference zero is backward distance one to the preceding class-`32` rolling-ball carrier in the same contiguous logical record source. Retain each of the other seven references with its addressing form. The construction grammar alone does not assign a standard face ordinal or a higher-level geometric role to those references. The complete payload length is `1 + Σ reference_width + 14`. A complete construction payload does not by itself admit an owner chart or convert a count-framed owner into a fixed-nine owner.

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

All values are finite and each interval increases strictly. An adjacent counted face owner admits an A5 chart in the same bounded source when its U/V rectangle agrees with the chart rectangle to `1e-9` relative or absolute tolerance. It admits a standard face when the face's complete AABB lies within the Cartesian bounds to `2e-3` mm and every face vertex lies on the carrier to `2e-3` mm. A distinct matching covers all standard faces with unresolved carriers. A face takes a carrier when every matching-supported owner and chart candidate selects that carrier.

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
and tail `08 d6 28`.
In the forward-only partition form, the first shell reference is `03`;
the remaining allocation indices increase strictly. Each index names a
class-`61` roster in the contiguous allocation
run starting after the group frame. The rosters partition the run in index
order. The face references of each roster start at allocation zero after that
roster and select the one-slot class-`5f` frames in its partition.

A sheet roster has count `80+n`, or `08 <n:u8>` for an A-family frame.
An A-family sheet roster with count `18 <n:u16le>` uses the wide allocation
reference lane.
Increasing allocation references are followed by `00`, exactly
`ceil((n+4)/8)` packed bytes, and terminal `03`. The packed control is `3`;
bit `4+i` is the member orientation, with one denoting forward in the native
rolling-ball chart. In this group, owned-child and tagged references count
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
A governing sheet group with a forward roster owns the listed class-`5f`
frames. Member supports can occur before and within the group in the
complete logical run.
The contiguous allocation run admits `a8` A-family and `b5` B-family frames
with a four-byte header token `0c <width:u24le>` and positive increment (`width > 0`).
In an object-stream `a8` or `b5` frame, the four header-token bytes store
`object_id:u32le`, so an id whose low byte is `0x0c` shares the `0c` prefix;
requiring a positive increment keeps zero-valued tokens out of the allocation run.
Its address scope includes the contiguous allocations before a class-`65`
body owner. A body owner retains that allocation scope. An unframed gap
ends the contiguous frame sequence of a run.

The counted class-`62` sheet loop tail begins with
`<80+n> <sense> <packed:ceil(3*n/8) bytes>` for `n` edges.
The B-family reference lane begins with `<80+2*n+1>`. The A-family
reference lane begins with `08 <2*n+1:u8>`.
Outer loops use sense `41` or `c1` and inner loops use `50` or `d0`.
The short form ends in `01`. An outer loop can end in
`0d <lower:f64le[2]> <upper:f64le[2]> 01 <xyz_bounds:f32le[6]>`.
The chart coordinates are finite and strictly ordered by axis, and the
three finite model-space intervals are ordered lower before upper.

The four-byte class-`5c` item production is `<80+n> <allocation_ref>{n} <80+n> <item:u16le[2]>{n} <terminal:u8[2]>`. Both counts agree, and the two terminal bytes exhaust the frame. Each item is `(1,1)` or `(1,65535)`. Item order follows reference occurrence order. Each item and both terminal controls remain byte-exact. Other item widths retain their complete payload independently.

The short nine-reference owner tail is `<header:u8[4]> 01`, exactly five bytes. The six-byte tail is `<header:u8[4]> 00 <residue:u8>`. Retain all four header bytes independently. Tail byte `+4` selects these two lengths; neither form supplies the fixed-nine numeric chart. A 62-byte tail with byte `+4 = 05` remains distinct from the typed numeric tail with byte `+4 = 0d`. Preserve its complete bytes through the counted-owner grammar.

- **`b2/b3/b4 <flag> 5f` face node:** payload `82 <target> <terminal[2]>`, where `<target>` is one compact integer, one owned-child allocation reference, or the strong persistent form `0a <u16le>`. The two terminal bytes exhaust the payload. The frame flag is `03`, `13`, or `83` and is retained independently of the incidence test. Retain the complete frame, logical source offset, target encoding, and terminal pair.
- **Adjacent `5f,62` relation:** the face node and owner packet form a source-local face-to-boundary-domain incidence when their frames are logically adjacent within one bounded source and the packet's final reference equals the checked successor `5f.target + 1`. A counted incidence has an odd reference count of at least five: reference pairs followed by one support-side reference. An independently resolved owned-child class-`5e` reference occupies the second slot of a pair; an addressing form alone does not type its target. A fixed-nine incidence has four reference pairs and a final support reference. Its member, carrier-chart, and boundary-cycle relations require their separate closure invariants. Terminal `03 05` admits both packet dialects. Terminal `03 03` admits an all-compact fixed-nine packet or a counted packet with a compact face target and width-coded final reference. A byte gap, intervening record, or source boundary breaks adjacency. Retain each physical occurrence and its bounded source independently, including repeated value tuples. Final face and loop identities and boundary location require separately resolved evidence.

A unique fixed-nine dialect takes precedence over the generic counted grammar. A fixed-nine raw-`u8` weak reference remains a literal value; it is not an owned-child token. Counted packets retain every allocation-reference addressing form. Complete owner and face-node frames, logical source coordinates, and parsed fields remain consistent on native wire loading.

- **Owned-child `5f,62` relation:** for a counted owner packet, an owned-child face target selects a source-contiguous class-`37` construction record by `face_index + 1 + target`. An owned-child first terminal byte selects a class-`62` loop by the same rule. The second terminal byte is `03`. The loop's final backward-distance reference resolves to that construction record. Retain the face node with the counted owner when both targets remain in the same bounded source. The construction record's carrier reference resolves separately.

- **Fixed-nine boundary-prelude `5f` relation:** a structurally complete `5f` face node is retained on a closed owner-boundary cycle when it immediately precedes the first resolved `5e` target, the node-to-owner source span is contiguous, the span contains only `5d` and `5e` records with exactly four `5e` records, the node terminal pair is `27 03` or `27 05`, and `5f.target` equals the owner packet's ninth identity plus `10`. Retain the node target encoding, target, terminal, and source span with the owner-boundary cycle. The relation is allocation-scoped and does not assign a standard face ordinal or a global edge identity.
- **`b2/b3/b4 03 3b`** has width-coded header token `5` and a two-support chamfer payload `85 05 support0_ref support1_ref pcurve0_ref pcurve1_ref <controls:6u8> <scalar0:f64le> <scalar1:f64le>`. Literal `05` selects the preceding result carrier by backward frame distance one. Support references are width-coded compact unsigned integers; the two pcurve references are both inline or both width-coded. The references and the 22-byte tail exhaust the payload. The six controls and scalar modes follow the shared chamfer definition below. Result kind `05` requires a class-`29` cone, and `09` a class-`27` plane. Sheet-owned support references also admit B-family class-`30` offset surfaces. The result kind selects the result carrier independently of the support types. Complete nested frames retain their own construction identity. Two immediately following source-contiguous class-`18` points with operands `1,2` supply the ordered support contacts when they have the same constant axis, increasing shared interval, and the control-selected lower/upper order. A further pair with operands `3,4` belongs to the construction only when its endpoint sets close the two remaining sides of that rectangle. Additional records do not extend the construction's contact list.
- **`b2 03 23`** stores `[lo,hi,eps, lo,hi,1.0, lo,hi,eps]` as nine finite f64 values with `lo<hi`. The repeated range is the native parameter interval shared by the two preceding pcurves.

- A fixed-nine packet has a closed owner-boundary cycle only when its complete resolved target set contains exactly four class-`0x5e` records, every target endpoint resolves to a distinct class-`0x5d` record pair, and those four pairs form one simple four-vertex cycle. The derived relation retains the fixed-nine slots, edge-record offsets, and endpoint-record offsets in slot order. It is owner-local evidence and does not assign a standard face ordinal; packets with another target class, an incomplete endpoint walk, a repeated edge, or a non-cycle graph remain unclassified.

### 6.5 `b2 03 19/28/29/31/30/60` support and construction records

- **`b2 03 19`** stores the circle supports defined in §5.9.
- **`b2 03 28`** stores the cylinder charts defined in §5.11.
- **`b2 03 29`** stores the cone charts defined in §5.12.
- **`b2 03 31`** constant-offset support: token `05`, a compact `08 <u16le>` or `0c <u24le>` carrier reference, signed `d:f64le`, then a strictly increasing parameter box `[u0,v0,u1,v1]:4×f64le` with `u0<u1` and `v0<v1`. It defines `O(u,v) = S(u,v) + d·n(u,v)` reconstructed from the carrier's analytic NURBS partials. The referenced consolidated carrier is the unique NURBS whose parameter domain contains the box and whose V-knot lane contains both `v0` and `v1` within `1e-3`. The construction preserves the carrier's U/V senses and has no extension flags.
- **`b2 03 30`** construction-use wrapper `<result_ref> <support_ref> <distance:f64le> <kind:u8> <u0:f64le> <u1:f64le> <v0:f64le> <v1:f64le>`: `result_ref` selects the result carrier (`0x31` offset cache, `0x27` plane, `0x28` cylinder, or `0x2c` extrusion) and `support_ref` selects the un-offsetted support. `kind` discriminates `0x01` offset, `0x19` offset-of-fillet (`R_eff = R_support + |d|`), and `{0x05,0x15}` variable-radius domain wrappers. For `0x01` and `0x15`, the four scalar fields are the strictly increasing parameter box `[u0,u1]×[v0,v1]`.
- **`b2 03 2c`** consolidated extrusion surface: optional `0x81` lead, `directrix_ref`, `<direction:3f64le> <u0:f64le> <u1:f64le> <scale=1:f64le> <offset=0:f64le> <v0:f64le> <v1:f64le> <c0:u8> <c1:u8>`. `direction` is unit, `u0 < u1`, `v0 < v1`, and the direct controls are `05 05` or `[01|05, 29]`. The directrix is decoded over `[v0, v1]` (trimmed inside the curve domain when narrower), and `P(U, V) = directrix(V) + U·direction` over `[u0, u1] × [v0, v1]`. Scaled or shifted controls (`05 11`, `05 15`, `05 19`, `01 09`, `01 15`) and unstated 8-byte tails are rejected on `b2 03 2c`.
- **`b2 03 24/25`** `0x81 <curve_ref> 0f` directrix range accepts `<lo:f64le> <hi:f64le>` (16 bytes), `0x84 <lo:f64le> <hi:f64le>` (17 bytes), or `0x85 <hi:f64le>` (9 bytes, interval `[0, hi]`).
- **`b2 03 27`** bitmask plane payloads use bounded `(layout & 0x8f) == 0x84` with `mask` and four ordered bounds `(u0, u1, v0, v1)`, or unbounded three-byte header `08 <mask:u8> <frame:u8>` with `frame` in `0x18..=0x1f`. Bits `mask & 0x07` omit zero origin coordinates, `mask & 0x78` encodes omitted/unit U-axis components, and `(layout & 0x70) | ((mask & 0x80) >> 4)` (or `((frame - 0x18) << 4) | ((mask & 0x80) >> 4)` for unbounded frames) encodes omitted/unit V-axis components. Uncompressed `b2 03 27` axis-mask planes store `origin:f64le[3]` at `+0`, `mask:u8` at `+24` (`0xc0 | zero_mask` unbounded, `0x40 | zero_mask` bounded), and stored non-zero `f64le` axis components `(ux,uy,uz,vx,vy,vz)` for cleared bits `0..6` of `zero_mask` followed by four `f64le` bounds when bounded; when `zero_mask == 0`, the unbounded form is 73 bytes and the bounded form is 105 bytes.
- **`b2 03 5f`** face-to-carrier binding: a counted class-`0x5f` record stores `0x80+n` (`n >= 2`), `n` `allocation_ref` operands, and terminal `0x03` or `0x05` exhausting the payload (`<carrier_ref>` at `+1`). Compact three-dialect `82 <target> <terminal[2]>` face nodes are excluded. The counted carrier binds a standard face only when `<carrier_ref>` selects a consolidated surface carrier and every remaining operand selects a distinct `B:0x62` counted owner whose final reference selects that same carrier and whose `(representation, edge)` pairs resolve to that carrier and `B:0x5e`. An oriented class-`0x5f` record stores `82`, one `allocation_ref`, control `0x03` or `0x05`, and sense `i16le` `+1` or `−1`. The payload ends after the sense. The oriented record binds a standard face when the record allocation address equals the face-local freeform tag and the reference selects a consolidated carrier that resolves to an A-family class-`34` surface. A class-`2e`, five-reference class-`37`, or class-`38` wrapper resolves through its first allocation reference. The oriented sense does not replace the freeform-core orientation. Otherwise the face stays unknown and charges `geometry.unresolved-carriers`.
- **`b2 03 65`** has the one-child allocation form `81 03 05 0d`: one owned-child reference of ordinal zero, count control `05`, and terminal `0d`.
- **`b2/b3/b4 <flag> 60`** stores a counted allocation-reference vector. Its payload is `80+n` followed by exactly `n` allocation references under the allocation-reference grammar in §6. The count is in `0..127`. The last reference ends at the frame boundary; the vector has no tail. Each reference retains its numeric value and addressing form. The raw frame retains the declared header width, independent flag, packed header token, and exact reference-token bytes. Reference values have bounded source-local scope.

The class-`0x60` count prefix has this fixed layout:

| Payload offset | Type | Field |
|---|---|---|
| `+0` | `u8` | reference count prefix `80+n` |

For `81 09`, the list contains one backward-distance reference of value 2. For `84 03 07 0b 0f`, it contains four owned-child references of ordinals 0 through 3. Logical source coordinates order the records independently of physical extent placement. Class-`0x28` cylinders are independently length-closed geometry frames; a reference value in an adjacent list does not define cylinder ownership.

### 6.6 `a8` common object-stream freeform class

Frame: `a8 <frame_flag> <cls> <payload_len:u32le @+3> <object_id:u32le @+7> <payload @+11>`, where `frame_flag` is `03`, `13`, or `83`. The family stores an inline `object_id` at `+7`, explicit multiplicity vectors, mixed degrees, and an inline rational weight grid after the poles. `a8 <frame_flag> 32` stores the same complete degree-5 rolling-ball value/derivative jet and exact procedural surface as the consolidated `a5 03 32` form, followed by a fixed 59-byte tail. Its knots are strictly increasing. The endpoint multiplicities are six and every interior multiplicity is one or three. A class-`20` frame stores a pcurve under every valid frame flag.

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

The inline-pole form ends after its XYZ pole grid and optional rational weight grid, or places a complete 133-byte, 141-byte, or 142-byte structured surface tail after that grid. The inline tail uses the common A5 tail grammar in §6.1: its range and affine lanes are finite and ordered, both affine coefficients are nonzero, its flag lane is `01 01 01` or `05 05 01`, and its continuation and suffix close one of the three defined lengths. The 133-byte form has seven zero continuation values and suffix `01 00 01 00 07 07`. The 141-byte form has eight finite continuation values and a six-byte suffix from §6.1. Suffix `01 00 01 00 07 01` charges `geometry.surface-weight-grid-inferred`. The 142-byte form has eight finite continuation values and suffix `<4n+1> 00 09 01 <4n+1> 07 07`. Flag and suffix choices are independent in the 141-byte and 142-byte forms.

The byte after the tail, or after an inline grid when no tail is present, is the end of the `a8` frame or the first owned B5 child record. The complete pole and weight grids lie inside the declared logical frame. A pcurve reference does not bind an unframed byte gap to a surface grid.

**In-stream object-id resolver:** `a8 <frame_flag>` and `b5 <frame_flag>` records hold an inline `object_id`; references are compact tokens selecting an id width (`18`→u16, `38`→u24). Binding is an **in-stream walk** (index `object_id → record` while walking; resolve each ref), not a byte-offset directory. Each contiguous object-record run in one reconstructed logical stream has an independent object-id namespace. A run does not resolve references through another logical-stream descriptor or another run, except for the explicitly referenced isolated geometry frame admitted below. The `object_id` is a dense creation-order ordinal (monotonic with offset, with clean segment resets), so ids can equivalently be assigned by counting objects.

### 6.7 Object-stream topology (`b5 03`)

Object records occur in length-closed runs containing both common-form A8 and
B5 frames. The flag byte is `03`, `13`, or `83`; alternate-flag records can
bridge adjacent topology frames in the same run. Starting at a frame boundary, advance by the declared frame length;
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

- `b5 03 5f` (per-face node): the counted form is `<0x80+n> <reference>{n} <terminal_control>`, where `terminal_control` is `03` or `05` and exhausts the payload. The first reference names the surface (`b5 03 27` plane / `28` cylinder / `2d` revolution / `a8 03 34` bspline), resolved through the object-id map; the remaining references name its loops. The bspline subset binds injectively to `a8 03 34`. The `5f` stream rank is the native face ordinal. Retain the terminal independently of loop location, loop orientation, and face-to-carrier sense; it does not select any of them.
- `b5 03 62` and wide-header `a8 03 62` (loop node): payload `<n_refs> (pcurve_ref edge_ref)* surface_ref <edge_count> <loop_control> <location_control> 03 <edge_controls> <metadata_terminal>`, `n_refs = 2*edge_count+1`. A cardinality below 128 is one byte `80+n`; larger cardinalities use the same positional-byte token as an object id. Member ref tokens use a positional-byte mask: `08 <lo>`, `10 <mid>`, `18 <lo><mid>`, `20 <page>`, `28 <lo><page>`, `30 <mid><page>`, and `38 <lo><mid><page>`. Omitted id bytes are zero; present bytes occupy bits 0–7, 8–15, and 16–23 respectively. A single byte in `80..ff` names object id `byte - 80`. `loop_control` and `location_control` are independently `03` or `05`. The location control is `05` for an exterior boundary and `03` for a hole boundary. A face has exactly one exterior loop; its other loops are holes. The first control is retained independently on each loop. Neither its value nor selection of the exterior loop alone establishes absolute face-to-carrier orientation relative to the native chart normal `S_u × S_v`. The fixed following byte `03` and the class-`5f` terminal do not assign either relation. `edge_controls` contains three source-ordered signed little-endian i16 values per edge, each equal to `-1` or `1`. The first control in each triple is the edge-occurrence sense: `1` follows the edge's stored endpoint order and `-1` reverses it. The second control is the selected pcurve's composite parameter direction relative to the edge curve's composite parameter direction: `1` means the same direction and `-1` means the opposite direction. At the edge's ordered start and end class-`06` incidences, select the stations for the occurrence pcurve and for the class-`5e` first curve reference. Compare arc numbers first; compare local parameters only within one arc. The second control equals the product of those two nonzero direction signs. Missing or conflicting stations and zero spans leave this relation unassigned; neither other signed control supplies it. The third control is the paired pcurve-occurrence sense with the same convention relative to the pcurve's stored parameter order. The complete sense-oriented edge sequence closes cyclically. `metadata_terminal` is either the single byte `01` or the complete numeric terminal below. Each compact control uses its canonical one-byte form `raw = 4*value+1`; all six controls remain distinct. Every numeric value is finite, and the selected terminal exhausts the payload. The metadata tail does not alter member identity or order.

The numeric object-loop terminal is exactly 62 bytes, relative to the end of the signed occurrence lane:

| Offset | Type | Field |
| ---: | --- | --- |
| `+0` | `u8` | compact lead control |
| `+1` | `4×f64le` | local coordinates U0, V0, U1, V1 |
| `+33` | `5×u8` | patch IDs U0, V0, U1, V1, then compact zero |
| `+38` | `6×f32le` | Cartesian X low/high, Y low/high, Z low/high |

The four local coordinates and four compact patch identifiers form two surface-parameter corners: `((PatchU0,U0),(PatchV0,V0))` and `((PatchU1,U1),(PatchV1,V1))`. Each direction orders by patch identifier first, then local scalar within one patch. A local scalar can decrease across an increasing patch identifier. The compact field at `+37` is zero. The six finite binary32 values form three ordered axis pairs for a conservative Cartesian box of the whole limited surface rectangle. Preserve their stored bits; a fresh box requires the actual carrier, patch-aware limits and a conservative full-rectangle bound with outward binary32 rounding. The compact lead remains a separate retained control.

Its first control can differ from `0d`, and its remaining controls can differ from `05 05 <odd> 05 01`. The complete terminal remains part of the selected object-loop frame. Compact construction-domain owners, zero-family A9 loops, E5 loops and trim-derived FBB cycles retain their own substrate grammar.

- `b5 03 21` (pcurve): after the support reference and control `01`, the curve lane is `<degree> 01 01 <two> 01 <knot0:f64le> <knot1:f64le> <degree+1> <degree+1> <uv_pole:f64le,f64le>{degree+1}`. `degree` is `1`, `2`, or `5`; the two knots are strictly increasing. Compact unsigned tokens encode the degree, knot count, and multiplicities. This is one clamped Bézier segment in B-spline form. The exact suffix is `05 05 <zero:f64le> <S:f64le> <one:f64le> <zero:f64le> 00 07`; `S` is positive and bit-identical to `knot1-knot0`. The suffix declares the zero-based occurrence interval `[0,S]` and identity affine lanes. Occurrence station `s` evaluates the serialized curve at native knot parameter `knot0+s`; the equivalent neutral B-spline subtracts `knot0` from every expanded knot while retaining the serialized knots and suffix. Every scalar is finite, and the suffix exhausts the payload. `catia_support_ref` is the owning surface's `object_id` directly. The 3D edge is the pcurve lifted through the surface (plane / cylinder arc-length `θ=u/r` / surface-of-revolution / bspline), and the clamped end poles land on `05 08 01` vertices to f32 round-trip.
- `a8 03 21` (degree-5 pcurve jet): payload `81 support_ref 01 <degree> 01 01 <knot_count> <channel_mode> <knot:f64le>{knot_count} <multiplicity>{knot_count} <u:f64le>{knot_count} <v:f64le>{knot_count} <du:f64le>{knot_count} <dv:f64le>{knot_count} <ddu:f64le>{knot_count} <ddv:f64le>{knot_count} <tail>`. Compact unsigned tokens encode `degree=5`, `knot_count`, and the multiplicities. The knots are finite and strictly increasing; endpoint multiplicities are six and every interior multiplicity is three. `channel_mode` is `01`, `11`, or `19`. Each adjacent knot pair defines an exact quintic Bézier segment from the endpoint UV positions and first and second derivatives; the equivalent piecewise B-spline has multiplicity six at every boundary. The tail is `05 (05|11) <zero:f64le> <positive_span:f64le> <one:f64le> <zero:f64le> [01 (11|19)]? 00 07` and exhausts the payload.
- `a8/b5 03 20` (degree-5 pcurve jet): the common object-stream payload stores a width-coded support reference, degree, strictly increasing distinct knots and multiplicities, a channel-mode byte, then UV position, first-derivative, and second-derivative channels and an increasing native range. Terminal `0x07` exhausts the frame. Endpoint multiplicities are six and every interior multiplicity is three. The support reference uses the object-stream reference token grammar, including the split 24-bit `28 lo hi` form. Channel modes are `4n+1` codes carrying the same complete Euclidean UV jet. Each adjacent knot pair defines the exact quintic Bézier poles from its two endpoint jets; knot multiplicity is six at every piece boundary in the equivalent piecewise representation.
- An `a8 03 20` jet transfers to the pcurve arena when its object-stream topology is not reference-closed. Its object id, support reference, channel mode, explicit multiplicities, and native evaluation range remain attached to the exact piecewise carrier.
- `b5 03 18` (analytic line pcurve): mode `01` payload `81 surface_ref 01 <u0:f64le> <v0:f64le> <du:f64le> <dv:f64le> <t0:f64le> <t1:f64le>` defines `P(t) = (u0,v0) + t(du,dv)`. Mode `05` payload `81 surface_ref 05 <u:f64le> <v0:f64le> <v1:f64le>` defines the isoparametric line from `(u,v0)` to `(u,v1)`. Mode `09` payload `81 surface_ref 09 <v:f64le> <u0:f64le> <u1:f64le>` defines the transverse isoparametric line from `(u0,v)` to `(u1,v)`. Intervals are increasing. The equivalent clamped B-spline has degree 1, endpoint knots with multiplicities `[2,2]`, and endpoint poles equal to the interval endpoints.
- `b5 03 19` (analytic circle pcurve): payload `81 surface_ref <center_u:f64le> <center_v:f64le> 05 05 <radius:f64le> <t0:f64le> <t1:f64le> <orientation:f64le> <phase:f64le>`, with positive radius, increasing arc-length interval, and `orientation` equal to `-1` or `+1`. Every scalar is finite. Its angle is `orientation*t/radius`. The stored `phase` does not rotate the UV circle. Split the interval into angular spans of at most π/2; each span is an exact rational quadratic with middle weight `cos(Δangle/2)`, while its knots remain in the stored arc-length parameter.
- `b5 03 1a/1d` (conic pcurves): both begin `81 surface_ref`. Class `1a` then stores `center_u:f64le center_v:f64le 05 05 diameter_u:f64le diameter_v:f64le conjugate_angle:f64le parameter_start:f64le parameter_end:f64le orientation:f64le period:f64le`. Every scalar is finite. The support reference binds the record to its loop surface. Class `1a` requires a nonzero diameter vector, `conjugate_angle = π/2`, `orientation ∈ {-1,1}`, `parameter_start < parameter_end`, and `period = π hypot(diameter_u, diameter_v)`. Its radius is half the diameter-vector length, its zero-station direction is the normalized diameter vector, and station `s` has angle `orientation 2πs/period`. This curve is an exact rational quadratic arc over the stored parameter interval.
- When an omitted cylinder-line coordinate admits both the carrier-bound and zero-origin interpretations, ring closure alone does not select the bound-derived interpretation. Candidate joins must stay within the retained finite line intervals, allowing only the existing 0.001 mm fitting tolerance. Measure interval excess using unwrapped circumferential arc length and axial displacement, so an extra revolution cannot appear coincident. Explicit native station readings can extend those intervals before fitting. An already resolved lower-coordinate value remains valid when restoring the four-sided cylinder trim; contradictory upper or axial sides still refuse restoration.
- A sphere class-`1d` pcurve stores `u_min:f64le u_max:f64le v_min:f64le v_max:f64le 05 81 chart_shift:f64le direction:f64le zero:f64le 1d chart_scale:f64le slope:f64le reciprocal_scale:f64le phase:f64le zero:f64le`. `direction ∈ {-1,1}`, `reciprocal_scale = -direction/chart_scale`, and both zero fields are zero. `chart_scale` equals the sphere carrier's construction radius and may differ from its geometric radius. Its length-valued chart bounds satisfy `chart_scale·azimuth_min ≤ u_min < u_max ≤ chart_scale·azimuth_max` within `1e-12·max(1,|chart_scale·azimuth_min|,|chart_scale·azimuth_max|,|u_min|,|u_max|)`, while `[v_min,v_max] = [chart_origin,chart_origin + 2π chart_scale]` exactly. Native station `s ∈ [u_min,u_max]` maps to `azimuth = s/chart_scale` and principal-branch `latitude = atan(slope·cos(azimuth − geometric_phase))`, where `geometric_phase = chart_shift/chart_scale + phase`. This analytic pcurve lifts to a great circle at the sphere carrier's geometric radius. Its chart-bound stations provide the loop endpoint loci, and its native stations provide the corresponding class-`06` incidence loci.
- An equator-reflected sphere class-`1d` pcurve stores the same four chart bounds, followed by two coordinate expressions. Each expression begins with the 27-byte coordinate selector `41 11 82 a:f64le b:f64le c:f64le`. The U selector is `(a,b,c)=(1,0,0)`, and the V selector is `(0,-1,0)`. Each selector is followed by the complete `41 05 81` affine expression and `41 1d` circle expression of the principal-branch form. The two copies of these inner expressions are byte-identical. The affine expression maps intrinsic station `t` to chart coordinate `U = chart_shift + direction·t`. Incidence stations and parameter-map intervals use `t`; the first stored bound pair uses `U`. Inverting the affine expression gives the intrinsic interval, with endpoint order reversed when `direction = -1`. The latitude is `−atan(slope·cos(reciprocal_scale·t + phase))`, and the length-valued V coordinate is that latitude times `chart_scale`. The complete second expression exhausts the payload.
- `b5 03 2e` (freeform surface alias): the complete payload is either one reference token or cardinality `81` followed by one reference token, naming an `a8 03 34` freeform surface. The alias and target identify the same surface carrier and parameter chart.
- `b5 03 38` (surface-chart alias): the complete payload is `81 surface_ref 05 05 09`. The alias and target identify the same surface carrier and parameter chart.
- `b5 03 2c` (extrusion surface): payload `81 directrix_ref <direction:3f64le> <u0:f64le> <u1:f64le> <u_scale:f64le> <u_origin:f64le> <tail0:f64le> <tail1:f64le> <control0:u8> <control1:u8>`. `direction` is unit length, `u0<u1`, `u_scale=1`, and `u_origin=0`. The controls are `05 05`, `05 11`, `05 15`, `05 19`, `01 09`, `01 15`, or `control0` is `01` or `05` and `control1` is `29`. For every direct chart, `[tail0,tail1]` is an increasing V interval and the native chart is `directrix(V) + U·direction`; the V interval lies inside the directrix's solved parameter range. Endpoint containment admits binary64 roundoff up to `64·ε·max(1, |directrix bounds|, |V bounds|)`. A class-`24` directrix backed by an `a8 03 21` jet may instead use a translated parameter origin when its interval span and the class-`2c` V span agree with the class-`21` positive tail span within `64·ε·max(1, |span values|)`. Controls `05 11` select a four-to-one affine chart: the class-`24` interval contains exactly four consecutive knot spans, every span and the class-`2c` V interval equal the positive tail span within that tolerance, and directrix station is `t0 + 4·(V-v0)`. Controls `05 15` and `05 19` select the terminal span of a direct class-`20` pcurve having exactly five and six knot spans respectively. The pcurve's native range equals its first and last knots, the terminal knot span and class-`2c` V span agree within that tolerance, and directrix station is `k[n−1] + V−v0`. Controls `01 09` and `01 15` store two finite limits with separate source-knot origins instead of V bounds. They select a class-`14` planar-offset directrix backed by a class-`24` wrapper and an `a8 03 21` pcurve. Let the increasing distinct source knots be `K`, the wrapper and class-`14` source interval be `[K_i,K_j]`, and the class-`14` result interval be `[R0,R1]`. The inclusive source-knot count `j−i+1` is two for `01 09` and five for `01 15`. Both flanking knots exist and `K_(i−1)<R0<K_i<K_j<R1<K_(j+1)`. The stored limits are bit-identical to `tail0=R0−K_(i−1)` and `tail1=R1−K_j`; their numerical order has no invariant. The result interval is the extrusion V interval. The extrusion exists only when at least one class-`30` kind-`21` construction names it and every such construction agrees: its source extrusion and the class-`14` source directrix identity agree, the signed distances and plane-normal directions agree, and the class-`30` bound pairs equal the class-`14` result interval and stored class-`2c` U interval. The class-`14` source interval maps affinely onto its result interval. Affine reparameterization changes knots or line origin and direction without changing the geometric locus.
- `a8 03 25` (sampled parameter map): payload `82 reference_ref co_curve_ref 81 15 <reference_lower:f64le> <reference_upper:f64le> <fit_tolerance:f64le> <co_lower:f64le> <co_upper:f64le> <count:positional> <reference_parameters:f64le>{count} <co_parameters:f64le>{count} <active_reference_lower:f64le> <active_reference_upper:f64le> <repeated_fit:f64le> 01`. Each operand names a direct pcurve or a class-`24` surface-curve wrapper. A wrapper is dereferenced once. The first operand supplies the reference parameter gauge; the second supplies the paired co-curve gauge.
- `b5 03 24` (surface-curve directrix): payload `81 pcurve_ref 81 01 <t0:f64le> <t1:f64le> <zero:f64le> 01`. The interval is increasing, `zero=0`, and lies inside the referenced pcurve's knot domain. The directrix is the pcurve lifted through its support surface over that interval.
- `b5 03 14` (planar offset directrix): payload `81 source_ref <source_t0:f64le> <source_t1:f64le> 05 <distance:f64le> <direction:3f64le> <result_t0:f64le> <result_t1:f64le>`. Both intervals are increasing, `distance` is finite and nonzero, and `direction` is a unit plane normal defining the positive offset side. `source_ref` names a class-`24` surface curve or class-`25` sampled-map directrix whose support interval equals the source interval. The result is the constant-distance planar offset of the source curve, with the source interval mapped affinely onto the result interval.
- `b5 03 30` (offset surface): payload `82 result_carrier_ref source_surface_ref <distance:f64le> <carrier_kind:u8> <u0:f64le> <u1:f64le> <v0:f64le> <v1:f64le>`. The bounds are strictly increasing. `carrier_kind` is `15` for a plane result carrier, `05` for a cylinder, `09` for a sphere, `0d` for a torus, `11` for a cone, `19` for an `a8 03 32` rolling-ball result carrier, `21` for a class-`2c` extrusion result carrier, and `01` for a class-`31` result cache. Plane, cylinder, sphere, and torus result and source carriers require the same family and geometry agreeing with the stored distance magnitude: parallel planes have that normal separation; cylinders are coaxial with that radius difference; spheres are concentric with that radius difference; and tori are concentric and coaxial with equal major radii and that minor-radius difference. A class-`21` result uses parallel source and result extrusions; its class-`14` result directrix names the source directrix, repeats the signed surface distance and extrusion direction, and maps its source and result intervals exactly to the corresponding extrusion charts. The first reference supplies the result geometry and parameter chart; the second reference and signed distance define the exact offset construction.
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

  With contact point P and native support normal `N=normalize(dSu × dSv)`, the rolling center is `C=P−R·N` for control `03` and `C=P+R·N` for `05`. Contact order assigns the two supports to opposite transverse result bounds: cylinder U, torus minor angle, or sphere latitude. Construction radius equals cylinder radius, torus minor radius, or the sphere carrier's stored construction radius; the last may differ from the sphere radius. Sphere latitude ends at `+π/2`. A sphere starting at `−π/2` has closure `81`; otherwise closure is `11` for contact order `01` and `09` for contact order `05`. An `a8 03 32` result supplies the complete rolling-ball jet and its persistent carrier identity.

- `b5 03 3b` (two-support chamfer): payload `85 result_carrier_ref support0_ref support1_ref pcurve0_ref pcurve1_ref <controls:6u8> <scalar0:f64le> <scalar1:f64le>`. All five references use object-id encoding and the payload has no residue. Each pcurve names its index-aligned support; a B5 pcurve carries that reference first, while an A8 class-`20` pcurve carries it in the class-`20` support field. The first reference supplies the exact result carrier and parameter chart. Control 0 requires a class-`29` cone for `05` and a class-`27` plane for `09`.
- The shared chamfer tail starts immediately after the five references:

  | Offset | Type | Meaning |
  |---|---|---|
  | `+0` | `u8` | result kind: `05` cone, `09` plane |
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
- `b5 03 06` (parameter incidence): payload `<0x80 + count> curve_ref{count} <0x80 + count> (<local_parameter:f64le> <arc_number:compact-u32>){count}`. Each finite local parameter and compact arc number form one `CATCrvParam` station, index-aligned with its curve reference. A station orders by arc number first and local parameter within one arc. A local scalar can decrease when its arc number increases. Repeated references resolve only when both the local parameter and arc number agree; conflicting pairs leave the station unassigned. References to typed pcurves evaluate their selected stations and lift through the pcurve support to the vertex locus.
- `b2/b3/b4 03 5e` (width-coded edge node): after the B-family payload length is one canonical `compact_int` header token whose encoded width equals the width declared by the record lead. The payload is `curve_ref start_vertex_ref end_vertex_ref start_parameter_ref end_parameter_ref <terminal>`, with all five references encoded by `allocation_ref`. The terminal is one single-byte `allocation_ref` with value/form pairs `(0,backward_distance)`, `(0,selector2)`, `(8,backward_distance)`, `(8,selector2)`, `(9,backward_distance)`, `(10,backward_distance)`, or `(10,selector2)`, encoded respectively as `01`, `02`, `21`, `22`, `25`, `29`, or `2a`. It is retained as its raw byte and decoded value/form, and exhausts the payload. The second and third references are native vertex identities in the compact allocation namespace. The terminal reference is not one of the five payload references.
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
intersection of the two support surfaces.

For `b5 03 0f`, the 113-byte payload is `80 center:3f64le direction_x:3f64le direction_y:3f64le radius:f64le parameter_range:2f64le one:f64le chart_origin:f64le`. The directions are orthogonal unit vectors, the radius is positive, and `one=1`. Dividing the active parameter interval and `chart_origin` by the radius produces a strictly increasing angular interval inside a centered full-turn domain beginning at `chart_origin/radius`; the active interval spans at most `2π`. The arc-length chart is `P(U)=center+radius·(cos(U/radius)·direction_x+sin(U/radius)·direction_y)`.

For `b5 03 27`, the 121-byte payload is `80 origin:3f64le direction_u:3f64le direction_v:3f64le one:f64le one:f64le u_range:2f64le v_range:2f64le`. The directions are orthogonal unit vectors, both fixed scalars are exactly `1`, and both parameter intervals are strictly increasing. The native chart is `P(U,V)=origin+U·direction_u+V·direction_v`.

For `b5 03 28`, the 137-byte payload is `80 origin:3f64le reference_x:3f64le stored_v:3f64le radius:f64le u_range:2f64le v_range:2f64le angular_factor:f64le one:f64le chart_origin:f64le`. The two stored directions are orthogonal unit vectors, the cylinder axis is `reference_x×stored_v`, the radius and angular factor are positive, the fixed scalar is exactly `1`, and both parameter intervals are strictly increasing. Define `angular_scale=radius/angular_factor`. The active U interval lies within the full-turn domain `[chart_origin,chart_origin+2π·angular_scale]`. The native chart uses `azimuth=U/angular_scale` and `P(U,V)=origin+radius·(cos(azimuth)·reference_x+sin(azimuth)·(axis×reference_x))+V·axis`. `chart_origin` bounds the periodic domain and does not rotate the reference frame.

For `b5 03 29`, the 185-byte payload is `80 origin:3f64le direction_x:3f64le direction_y:3f64le axis:3f64le radial_angle:f64le reference_radius:f64le angular_range:2f64le slant_range:2f64le angular_scale:f64le parameter_scale:f64le parameter_shift:f64le angular_domain:2f64le`. The origin is the axis point at the reference-radius cross section. The generator angle is measured from the radial plane and satisfies `0<radial_angle<π/2`. The three directions form an orthonormal frame; the stored axis may have either sign relative to `direction_x × direction_y`. The slant interval is increasing and may include negative coordinates. `|slant_min|≤1e-12` canonicalizes to zero. The active angular range and full-turn domain obey the `b2 03 29` range/domain invariants.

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

For `b5 03 2a`, the 153-byte payload is `80 center:3f64le scaled_x:3f64le scaled_y:3f64le scaled_axis:3f64le radius:f64le azimuth_min:f64le azimuth_max:f64le latitude_min:f64le latitude_max:f64le construction_radius:f64le chart_origin:f64le`. The sphere radius and construction radius are independently positive. Each scaled direction has length `radius`, and their normalized forms satisfy `direction_x × direction_y = axis`. The azimuth interval is strictly increasing and spans at most `2π`; the latitude interval is strictly increasing within `[-π/2,π/2]`. `chart_origin = construction_radius·((azimuth_min+azimuth_max)/2−π)` within `2ε·max(1,|chart_origin|,|computed_origin|)`, where `ε` is binary64 machine epsilon. The exact sphere carrier has `center`, `radius`, polar `axis`, zero-azimuth `direction_x`, and a periodic construction chart interval `[chart_origin,chart_origin + 2π construction_radius]`.

For `b5 03 2b`, the 201-byte payload is `80 center:3f64le direction_x:3f64le direction_y:3f64le axis:3f64le major_radius:f64le minor_radius:f64le major_range:2f64le major_domain:2f64le minor_range:2f64le minor_domain:2f64le major_scale:f64le minor_scale:f64le 00 00 00 00 00 00 00 00`. The three directions form a right-handed orthonormal frame. Both geometric radii and both parameter scales are positive. The active angular ranges and full-turn domains obey the `b2 03 2b` range/domain invariants. Native parameters use the independent gauges `major_angle=U/major_scale` and `minor_angle=V/minor_scale`. The point is `center+(major_radius+minor_radius·cos(minor_angle))·(cos(major_angle)·direction_x+sin(major_angle)·direction_y)+minor_radius·sin(minor_angle)·axis`. The neutral chart is `(major_angle,minor_angle)`.

For `b5 03 2d`, the payload is `81 profile_ref axis_origin:3f64le reference_x:3f64le reference_y:3f64le axis_direction:3f64le angular_range:2f64le profile_range:2f64le 05 05 angular_scale:f64le one:f64le one:f64le zero:f64le 01 angular_half_turn:f64le`; `81` declares the single profile reference, and the payload has exactly 171 bytes after that variable-width reference. The three directions are unit length and `reference_x × reference_y = axis_direction`. Both ranges are strictly increasing, the angular range lies within `[0,2·angular_half_turn]`, the angular scale is positive, the three fixed scalars are exactly `1`, `1`, and `0`, and `angular_half_turn` is exactly `π·angular_scale`. The profile range equals the complete interval stored by the referenced `0e` line or `0f` arc. Surface U is that profile parameter and surface V is stored revolution arc length. The revolution angle is `V/angular_scale`. An exact rational NURBS representation uses degree-2 angular spans of at most π/2 with middle weight `cos(Δθ/2)`; its U knots are the stored profile range and its V knots remain in the stored angular range.

**Object-stream topology:** `b5 03 5f` nodes are faces in native ordinal order. Distinct `b5 03 5e` identifiers referenced by loop nodes are physical edges. A face's loop references select its topology-owning `b5 03 62` nodes; structurally parseable `62` allocations not referenced by a face do not belong to the B-rep. Each selected loop is named by exactly one face; a loop named by multiple faces is not a valid topology assignment. Each selected loop stores its ordered edge occurrences. A paired pcurve lifted through its carrier defines the edge curve. The edge's `5d` references define logical vertex identity independently of coincident or separated endpoint loci. The fixed serialized loop sequence has exactly one head-to-tail endpoint-sense assignment through those identities. A shell-wide Boolean gauge requires the two uses of every twice-used physical edge to have opposite traversal senses. Flipping one loop reverses its member order and toggles both its edge and pcurve occurrence senses; an inconsistent gauge invalidates the connected topology. A logical vertex's residual is the maximum distance from its representative coordinate to an incident lifted endpoint. Pcurve degree and carrier identify lines, circles, and B-splines. A face-bearing ownership population must be nonempty, have unique face identifiers, resolve every face-to-loop relation, and give each selected loop exactly one owner. Closure is a property of a complete ownership population: a connected face component is closed when it has an edge and every used edge has exactly two occurrences. Endpoint coordinates come from complete binary32 XYZ allocations or from the native curve-parameter incidence chain. Pcurves include analytic lines and circles and degree-one, degree-two, and degree-five B-splines.

A source-closed face-body ownership chain is `b5 <flag> 65 -> 60 -> 61 -> 5f`.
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

The class-`5e` start and end parameter references select the edge's trim stations on its pcurve. Their ordered span is the parameter interval of the pcurve-on-surface boundary or intersection construction, and their lifted loci determine the logical-vertex residuals; the pcurve's full knot domain applies only when no valid incidence span exists. Each serialized loop slot is a pcurve occurrence. Multiple slots may reference one source pcurve object; they retain the same control net but have independently selected parameter ranges, with equal-range occurrences sharing one geometric carrier. The two support occurrences of one physical edge retain independent ordered pcurve intervals. Equal increasing intervals are the construction's solved-curve interval directly; otherwise the solved curve uses `[0,1]` and maps that interval affinely onto each support interval, including a decreasing support traversal. An affine plane lift retains those stations as the 3D NURBS edge interval; when their order decreases, reverse the 3D control points, weights, and reflected knot vector so the edge interval remains increasing. An analytic line lift uses signed distance along its unit direction and reverses that direction when the native start station follows the native end station. For a cylinder or cone latitude, torus latitude, or torus meridian, the varying native chart coordinate divided by its carrier scale is an unwrapped circle angle. Positive rational weights and monotone control ordinates in that angular coordinate prove a branch with no turnback. A branch of at most one turn becomes a canonical increasing circle interval; a decreasing branch reverses the circle axis, and a negative latitude radius reverses the reference direction. Both interval endpoints evaluate to the edge's ordered `5d` vertex loci within `0.001` mm.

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

- An equator-reflected sphere class-`1d` pcurve stores the same four chart bounds, followed by two coordinate expressions. Each expression begins with the 27-byte coordinate selector `41 11 82 a:f64le b:f64le c:f64le`. The U selector is `(a,b,c)=(1,0,0)`, and the V selector is `(0,-1,0)`. Each selector is followed by the complete `41 05 81` affine expression and `41 1d` circle expression of the principal-branch form. The two copies of these inner expressions are byte-identical. The affine expression maps intrinsic station `t` to chart coordinate `U = chart_shift + direction·t`. Incidence stations and parameter-map intervals use `t`; the first stored bound pair uses `U`. Inverting the affine expression gives the intrinsic interval, with endpoint order reversed when `direction = -1`. The latitude is `−atan(slope·cos(reciprocal_scale·t + phase))`, and the length-valued V coordinate is that latitude times `chart_scale`. The complete second expression exhausts the payload.

### 6.8 Reference-closed object-stream graphs

A class-`5d` vertex identity references a class-`05` roster. For rosters whose members are class-`06` parameter incidences, each incidence names its curves and their stations; every station must lift through the curve's carrier to the same vertex point. The same coincidence requirement applies across all incidences in one roster. References that close to distinct vertex loci do not establish a vertex coordinate.

A plane triangle with three separate degree-one class-`21` boundaries and a complete parameter-derived vertex chain has 18 frames: one class-`27` carrier; three each of classes `21`, `5e`, `5d`, `05`, and `06`; one class-`62` loop; and one class-`5f` face. Each edge names its pcurve, ordered vertices, and corresponding endpoint incidences. Each vertex's one-member roster names the incidence evaluating the two adjoining pcurves at that vertex. Neither binary32 coordinate allocations nor class-`60/65` body-kind records are required by that reference-closed graph.

The corresponding four-edge cone sector has 23 frames, using one class-`29` carrier and four each of classes `21`, `5e`, `5d`, `05`, and `06`. Its vertex stations use the cone chart in §6.7, including the reference radius and radial-plane generator angle. The carrier class is a geometric choice within the graph, rather than a discriminator of the enclosing storage variant.

When the selection of the object-stream graph passes its work bound and the route states no face, the decoder gives up the object stream as an `object-stream` part. The stub of the part links to the retained payload record, which keeps the payload bytes. The part keeps only the length and digest of those bytes.

## 7. Outer schema and object records

### 7.1 Legacy entity identity runs

A legacy schema catalog opens with `DE 04 FE FE 12 CATCatalogManager`. A complete compact schema program follows that opener as `FE FE FE <program>`, where `program` is nonempty and ends in `FE`. The first `4E` or `4D` tag followed by `11 00 00 00 DASSAULT-SYSTEMES 05 00 00 00 CATIA` and preceded by the terminal `FE`, before the next catalog opener or end of stream, closes the program. An earlier `4E` tag keeps the boundary when a later `4D` tag is also present. When no such footer precedes the validated outer `CATIA_V5 CB0001 00` stream-directory boundary, a terminal `FE` immediately before that boundary closes the program. Preserve the program offset, boundary offset, boundary kind, and exact program bytes including the terminal `FE`. Within a complete program, `<inclusive-length:u8> <identifier:utf8>` is an identifier packet when the length is one plus the nonzero identifier-byte length, the value uses the schema-role identifier grammar, and the following byte is a control in `81..FF` or the packet ends at the program boundary. Preserve every packet offset and value in source order. The design data immediately preceding the catalog opener contains `EA <entity_id:u32le> <record-lead:u8>` identity productions, where `record-lead` is `81`, `82`, `E5`, or `FD`. Each production is six bytes and ends at or before the catalog opener. A candidate that begins inside an earlier production is not an identity. The complete run is the maximal source-ordered suffix of these admissible productions whose nonzero identities strictly increase and whose first identity is one. Identities may be sparse. Preserve each delimiter offset, identity, record lead, and the catalog-opener offset. Other bytes following an `EA <u32le>` candidate do not establish an identity. The bytes between identity productions are not independently record-framed by this invariant.

The compact program remains an opaque span. Identifier candidates retain their offsets and text; they do not establish internal record boundaries or operations. A candidate match does not consume bytes, so candidates can overlap.

Within one identity interval, `E8 00 12 01` opens a UTF-8 schema text field. Zero selects the wide single-value form: `<text-byte-length:u32le> <text:utf8> FE`, with nonempty text. A nonzero byte is an inclusive one-byte-header-plus-text length. After that declared text, `FE` closes the nonempty single-value form. The compound form instead continues with `<role> E3 <selector-low:u8>`, where `role` is either `<role-inclusive-length:u8> <role-name:utf8>` or one nonzero unresolved schema-selector byte. Its text may be empty. A literal role name is nonempty and uses the schema-role identifier grammar. `E3 <selector-low>` is the paged target selector `(E3−D1)·256+selector-low+1`. The complete field must close before the next identity delimiter or catalog opener. Preserve its opener offset, containing identity, framing production, and value. Preserve the compound form's literal role name or exact unresolved schema-selector byte and its paged target selector as one independent role selector; because that selector ends at the field boundary, it binds an immediately following schema text field.

Within an identity interval, `<inclusive-length:u8> <name:utf8> <selector>` is a literal schema role selector when `inclusive-length` equals one plus the nonzero name-byte length, `name` begins with an alphabetic character or underscore and otherwise contains only alphanumeric characters or underscores, and `selector` is either `80 <identity:u32le>` or `<page:d1..e4> <low:u8>`. An unresolved selected role is `<role-selector:u8> <selector>` when `role-selector` is nonzero, the production ends immediately before an `E8 <field-code:u16le> 01` schema-field opener, and no complete literal role selector ends at the same boundary. The paged selector is `(page−d1)·256+low+1`; zero is invalid. Preserve every complete role offset, containing identity, literal name or unresolved schema-selector byte, target-selector production, target selector, and immediately bound field code in source order. A role selector binds the schema field whose opener immediately follows its target selector. Intervening bytes prevent the binding.

An unresolved role-selector byte retains no named role. Its numeric target and the following field code establish separate framing fields; neither assigns a name to that byte.

A role-bounded schema field is `<binding-role> E8 <field-code:u16le> 01 <payload> <boundary-role>`. The two roles are consecutive complete role selectors in the same identity interval, the binding role ends at the field opener, and the boundary role either binds another schema field or is the inline role tail of the current compound text field. The payload is every byte after the four-byte opener and before the boundary role. Preserve both role offsets, the field offset and code, and the exact payload.

When the binding role is a literal name, the bytes immediately after `E8 <field-code:u16le> 01` are a parameter when they are `E6 <bits:u64le> FE` with finite bits, or `E7 FE`, and that production ends at or before the next role in the same identity interval or the identity boundary. A further `E6` before that boundary does not form this parameter. The payload contains no unit. `E6` stores the finite value. When the role's final `_`-separated segment is `Diameter`, `CBDiameter`, or `Radius`, that value is a length in millimetres. Other literal roles do not establish a physical quantity: the decoder transfers the stored real without a unit and reports `history.legacy-inline-quantity-unread`. `E7 FE` stores an unset value of the role's quantity. The parameter uses the role's literal name. It transfers from a run that a typed legacy parameter would use. When the modeling container is unresolved, it also transfers from a run bound to `CATPrtCont` or `CATProdCont`. A transferred parameter stays at document scope.

When a literal `synchrone` role selector is immediately followed by `E8 00 1C 01 <state> FE` inside the same identity interval, `state=81` stores asynchronous relation update and `state=82` stores synchronous relation update. An unresolved selected role admits the unterminated form `E8 00 1C 01 <state>` only when another role selector begins immediately after `state` in the same identity interval. Other state bytes, a different field prefix, a missing literal-form terminator, an absent selected-form successor role, intervening bytes, or an identity boundary inside the field do not form this production. Preserve the role offset, containing identity, selector, and update state independently of relation-expression incidence.

A typed relation consists of an expression field followed by a signature field whose value has the complete form `(<clause>{,<clause>}) : <result-type>` with unique parameter names. The pair is admitted when it is the identity interval's complete two-field population; when the identity has exactly one `body`-bound field, exactly one later `param`-bound field, and no competing field with either role; or when the complete interval is three compound fields comprising an empty prelude that is unbound or bound through an unresolved selected role, followed by two fields bound through unresolved selected roles. Other fields in the literal-role form remain independent. A clause is `<parameter> : #In <value-type>` or `<parameter> : #Out <value-type>`. At most one output clause is present. `VoidType` requires one output clause; every other result type requires none. Preserve both field offsets and values, ordered inputs, optional output, result type, the expression field's `body` selector when present, and the signature field's `param` selector when present. Schema-selected roles do not establish either semantic selector. When the `body` selector equals the containing identity and the `param` selector selects an identity in the same run, that selected identity is the relation's parameter identity. A different role name, a non-self `body` selector, or a `param` selector outside the run leaves the parameter identity unresolved without discarding either selector.

A legacy type descriptor begins with `FE 84 92 82`. A literal descriptor continues with `<inclusive-length:u8> <name:utf8> 83`, where the length equals one plus the nonzero name-byte length and the name uses the schema-role identifier grammar. A compact selector descriptor continues with `<selector:81..d0> 83` and selects identity `selector−80`. The closing `83` and complete descriptor must remain inside one identity interval. Preserve the prefix offset, containing identity, and literal name or unresolved selector identity.

A stored value name is supplied by the identity interval's unique role-bound text field named `name`. The evaluated-value form instead requires exactly one preceding nonempty identifier text field bound to field code `1200` and exactly one later role selector bound to `E8 C4 17 01 FE FE`, whose end is the typed value's prefix offset. The evaluation role may be literal or unresolved; its representation does not assign a semantic role name. Each name form requires exactly one value packet of that type in the identity interval. Preserve the name-field offset and text.

A legacy scalar prefix is `FE <form> 88 82 FE`, where `form=84` is the named form and `form=85` is the standalone form. `E6 <bits:u64le>` follows it for a finite binary64 evaluation; `E7` follows it for an unset evaluation. The complete opcode and payload must remain inside one identity interval. Preserve the prefix offset, form, containing identity, evaluation state, exact binary64 bits, and a stable scalar identity formed from the run ordinal and prefix offset. Resolve its declared type from the identity's unique type descriptor: a literal terminates the resolution, while a selector continues at the selected identity's unique descriptor. A repeated identity or an identity with zero or multiple descriptors leaves the type unresolved. A named-form scalar with a stored name and a resolved terminal type of `LENGTH`, `ANGLE`, `Real`, `R`, `Integer`, or `I` is a typed parameter. `E7` produces an unset parameter with no evaluated value. For `E6`, `LENGTH` values are millimetres, `ANGLE` values are radians, `Real` and `R` are dimensionless, and `Integer` and `I` require an exact signed-64-bit integral binary64 value. Standalone forms, unresolved descriptor chains, other literal types, nonintegral integer values, and out-of-range integer values do not form a neutral parameter.

A legacy string-value packet is `FE 85 93 82 FE <inclusive-length:u8> <value:utf8>`, where the inclusive length equals one plus the string byte length. The complete packet must remain inside one identity interval. The value may be empty and contains no control characters other than horizontal tab, line feed, and carriage return. Preserve the prefix offset, containing identity, value, and a stable string identity formed from the run ordinal and prefix offset. A string packet with a stored name whose unique resolved terminal type descriptor is `String` is a typed string parameter. The packet opcode supplies the same type when its name uses the evaluated-value form and its identity contains no type descriptor. A present unresolved, ambiguous, or non-`String` descriptor prevents this intrinsic type assignment.

A legacy signed-integer packet begins with `FE 85 9D 82 FE`. An inline payload byte from `81` through `FF` stores the value `payload−81`. A wide payload is `80 <value:i32le>`. The complete payload must remain inside one identity interval. Preserve the prefix offset, containing identity, encoding form, signed value, and a stable integer identity formed from the run ordinal and prefix offset. An integer packet with a stored name whose unique resolved terminal type descriptor is `Integer` or `I` is a typed integer parameter. The packet opcode supplies canonical type `Integer` when its name uses the evaluated-value form and its identity contains no type descriptor. A present unresolved, ambiguous, or non-integer descriptor prevents this intrinsic type assignment.

A typed legacy relation with an exact parameter identity, no input clauses, no output clause, and a non-`VoidType` result is a constant formula for that parameter when the selected identity contains exactly one typed parameter. Its expression uses the arithmetic grammar and dimensional rules below. The evaluated result type must equal the selected parameter's declared type. An `E6` parameter also requires exact equality with its stored binary64 value; an `E7` parameter retains the expression without an evaluated value. Multiple relations selecting the parameter, incomplete or unsupported expressions, mismatched types, and mismatched finite values leave the generated scalar literal or unset state unchanged.

A typed legacy relation with an exact parameter identity and a complete local input binding is transferable when each `#In` clause names exactly one same-run typed named packet, the packet's canonical type equals the clause type, all input identities are distinct, every declared input occurs outside quoted strings as a bare or ordinal source symbol, and every input packet has an evaluated value. A non-`VoidType` relation has no output clause and uses its complete expression. A `VoidType` relation uses the right-hand expression only when its output clause parameter is the exact left-hand symbol in `<output-parameter> = <expression>` and the assignment operator is not a comparison operator. The result type or output clause type must equal the selected parameter's declared type, and the evaluated result must satisfy that type. Record dependencies in signature order. A selected packet with an evaluated value requires exact equality; an unset selected packet retains the expression without an evaluated value. Multiple relations selecting the parameter, an unresolved or nonlocal selector, an unmatched output symbol, missing or ambiguous input packets, incomplete or unsupported expressions, mismatched types, and mismatched finite values leave the generated parameter unchanged.

For a `String` input, the packet's stored name equals the clause parameter byte-for-byte. Packet order and entity order do not affect the binding. An ordinal source-symbol suffix selects the base parameter name; it does not become part of the stored-name lookup. The result packet belongs to the exact same-run identity selected by `param` under the self-`body` rule. Its name need not equal the `#Out` symbol. An agreeing unselected packet cannot replace a selected packet whose value disagrees. A same-named packet in another run supplies neither an input nor a result.

Every complete legacy identity run retains the unique outer `Data` declaration
whose selected physical stream contains the entire range from its first identity
delimiter through the byte before its catalog opener. No binding is assigned
when the range crosses extents or zero or multiple declared streams contain it.
A legacy parameter authors the part model only when this binding equals the
binding of the unique object graph contained by the declared `CATPrtCont`
stream. Files without outer container declarations retain fragment behavior.

An identity interval names its class in one of two endings. The equal form is
`<inclusive-length:u8> <name> <selector> 80 <B:u32le> 80 <B:u32le> 80 <C:u32le> 00 <a:u8> 00 <b:u8>`.
The two `B` words are equal and nonzero. `selector` is `80 <A:u32le>` with `A`
nonzero, or `<page:D1..E4> <low:u8>`. The four-word form is
`<inclusive-length:u8> <name> 80 <A:u32le> 80 <W:u32le> 80 <X:u32le> 80 <Y:u32le> 00 <a:u8> 00 <b:u8>`
with `A` nonzero. `W`, `X`, and `Y` need not match, and a page selector does
not replace `A` in this form. `inclusive-length` is one plus the name's byte
length. The name starts with an ASCII letter or `_` and continues with ASCII
letters, digits, `_`, `.`, or `-`. When the modeling scope is unresolved and
exactly one legacy run is bound to `CATPrtCont`, a name that the feature-class
table maps is a feature of that class. Features transfer in identity order,
each with that stored name. The suffix carries no operand, so every operand
stays unresolved. An inline value in the same identity interval is owned by
that feature. An inline value in another identity stays at document scope.
Zero `CATPrtCont` runs, several `CATPrtCont` runs, a `CATProdCont` run, and a
resolved object graph do not transfer these features. The compact schema
program does not name the class.

### 7.2 `7C02` source-schema catalogs

```text
catalog := 7C 02 <total_len:u32le> <count:atom> entry{count-1}
entry   := <inclusive_len:u8> <utf8[inclusive_len-1]>
```

`total_len` includes the marker and length field. The entries consume the frame exactly. A `7C02` candidate contained by another complete catalog extent is entry data, not an independent catalog. The catalog names source classes and fields available to the serialized object schema; a name does not declare an object instance.

A source-schema catalog opens with `CATCatalogManager`, `catalogManager`, `catalogLinks`, and an empty entry, or with `catalogManager`, `catalogLinks`, and an empty entry. Both openings use this entry grammar. The shorter opening does not store `CATCatalogManager`, and it does not shift the ordinals of the entries that follow. A frame whose first entry is neither opening is not a source-schema catalog.

### 7.3 `7C08` object graph

An object graph is preceded by a contiguous entity-table run containing one `7C05` record for each serialized `7C09` record. A nested `7C05` record is `7C 05 <total_len:u32le> <lead:00|01|02|07> <definition> <value> <record_suffix>`, where `definition := 7C 06 <definition_len:u32le> <definition_prefix> EA <entity_id:u32le> <definition_suffix>` and `value := 7C 07 <value_len:u32le> <value_payload>`. Lead `07` uses those same nested frames. Both nested lengths are total lengths measured from their markers. The definition frame ends at the value marker, and the value frame ends at or before the enclosing record end. An inline entity record is `7C 05 <total_len:u32le> 03 <inline_body>` and has no nested `7C06` or `7C07` frame; preserve the complete body including lead `03`, and do not assign definition, value, or suffix semantics to it. Within a nested definition prefix or an inline body, `32` begins a fixed-width five-byte atom, so an `EA` among its four value bytes is not an identity delimiter. The unique source-ordered path of `EA <entity_id:u32le>` candidates whose nonzero identities strictly increase across the complete run selects one identity per record; identities may be sparse. A nested definition that begins with the compact prefix of §7.3.2 and then `EA <entity_id:u32le>` for a nonzero identity uses that `EA` as its only identity delimiter. An `EA` later in that definition is not a delimiter. The prefix is recognized from its lead, flags, and two field tokens, without a catalog. Inline bodies keep the candidate scan. One `DE` byte separates the run from its paired `7C08` marker, and the run has the same record count as that graph. Pair `7C05` and `7C09` records by serialized position. Preserve the complete definition prefix, definition suffix, value payload, record suffix, or inline body according to the selected form.

An unframed `EA` in the definition prefix is also a literal definition byte when a later `EA` yields the run's unique strictly increasing identity sequence. Within a nested definition frame or inline body, `FE F6 <payload[16]>` is one fixed-width field; its payload bytes cannot delimit an identity. Where that compact prefix does not select the identity, enumerate every `EA` outside fixed-width `32` atoms and `FE F6` fields whose following four bytes fit within the containing definition frame or inline body. The complete contiguous table is valid only when exactly one delimiter assignment gives every record a nonzero strictly increasing identity.

Walk the complete definition prefix from its first byte. `32 <ordinal:u32le>` is one fixed-width source-schema selector; its four ordinal bytes cannot begin another selector. Every other byte advances the walk by one. A `32` with fewer than four remaining ordinal bytes is not assigned. Resolve an in-range ordinal to the exact entry in the object graph's associated catalog and preserve the ordinal, selected entry identity, UTF-8 name, and prefix-relative marker offset. An out-of-range ordinal remains a selector without an entry or name.

A complete nullable numeric-pair value payload is `<prefix0:one_byte_atom> <prefix1:one_byte_atom> E8 <type:compact_atom=4872> 37 <layout:one_byte_atom=3> <value:one_byte_atom=1> <slot0> <slot1> FE FE`. Each slot is `E6 <bits:u64le>` or `E8`, the value zero with no payload, and at least one slot is binary64. Preserve both prefix atoms, both source-ordered slots, exact binary64 bits, and payload-relative slot offsets. A one-byte atom is `80..D0 → byte-80`. A compact atom additionally admits `D1..E4 <low:u8> → (prefix-D1)*256+low+1`. The production is assigned only when it consumes the complete `7C07` payload. The prefix has eight bytes: the two prefix atoms at offsets zero and one, `E8` at two, `E4 07` at three, `37` at five, `83` at six, and `81` at seven. Slot zero starts at offset eight. When both slots are binary64, the payload has twenty-eight bytes: `E6` at eight and seventeen, the two `u64le` bit fields at nine and eighteen, and `FE FE` at twenty-six. A nullable slot changes the following offsets.

A complete reference-signature value payload is `32 <first:u32le> <prefix:one_byte_atom> E8 <type:compact_atom=3851> 37 <extent:one_byte_atom> 81 <signature> FE 32 <second:u32le> <entity_count:one_byte_atom> E9 <closing_type:compact_atom=3864> 08 37 FE FE FE`. The prefix atom is `2` or `35`. The extent atom equals the signature byte length plus one. The entity-count atom equals one plus the number of `E` symbols in the signature. The second reference equals `first + 1` without unsigned overflow. The first reference marker is payload byte zero. A signature is one outer `2(...)` descriptor expression. An expression begins with symbol `E`, `S`, or `T`, or a nonempty ASCII decimal. A postfix call contains one or more comma-separated expressions. A postfix qualifier is `#` followed by one uppercase hexadecimal digit. Infix `-` separates two expressions. Calls and qualifiers may follow any complete expression. Preserve the variable prefix and a source-ordered instruction program containing every symbol, decimal, call delimiter, comma, qualifier, and difference operator with payload-relative offsets; preserve qualifier marker and digit offsets separately. Preserve the payload-relative offsets of the first signature byte and second reference marker. Both stored identities independently select same-graph entity records and their object classes; the graph's terminal null identity remains distinct from an unresolved identity. Both references and the signature are assigned only when this production consumes the complete `7C07` payload.

Within one object graph, all complete reference-signature records carrying the same consecutive identity pair form one cohort. Cohorts are ordered by their first member; members retain entity-table source order. The pair and both resolved, terminal-null, or unresolved incidences are common to the cohort. When every member's value selectors begin with `_SpecList`, admit at most one following selector, and all present following selectors select the same catalog entry, that entry is the cohort's descriptor schema.

Every complete `7C07` payload also uses the lossless value-field tokenization defined for `7C0B`: schema selectors, binary64 values, tagged zero-payload markers, untagged `E6..E9` opcodes, `37` packet separators, inline byte strings, compact atoms, `FE` terminators, and literal bytes. `E5 <length:u32le> <bytes[length]>` is a length-framed byte string. Typed multi-byte fields take precedence over marker-shaped bytes inside their payloads. Bytes outside an assigned production remain ordered literal fields.

A complete non-value entity-record suffix uses one of four exact productions: `80 <word:u32le> <state:u8>`, standalone `81 49`, `FE F6 <payload[16]>`, or `<paged-atom> 01`. The escaped-word state is `00`, `01`, `03`, `04`, or `09`; a paged atom is `D1..E4 <low:u8>` and uses the compact-atom value mapping. Preserve the escaped word and state, fixed-frame payload, or decoded paged-atom value according to the selected production. Fixed-width word and frame bytes do not participate in atom or opcode recognition. Another length, escape, state, or token remains outside these productions.

A complete entity-record suffix value begins `<prefix-atom0:compact_atom> <prefix-atom1:compact_atom> <prefix-atom2:compact_atom> <prefix-code:u8>`. The payload `E6 00 00 00 E6 <bits:u64le>` is a zero-padded finite binary64 scalar for every prefix code and takes precedence over the shorter productions. Otherwise, when `prefix-code` is `32`, the payload begins `<selector:u32le>` followed by one `one_byte_atom`, `E7` for the value one with no payload, `E8` for the value zero with no payload, `E6 <bits:u64le>` for a direct finite binary64 scalar, `37` for a zero-payload separator, or `32 <value-selector:u32le>` for a schema-selected schema value. A selector within the containing object graph's source-schema catalog selects that exact entry and binds its schema name to the typed following value; an out-of-range selector retains the typed payload without a schema binding. Within a resolved binding, resolve a `value-selector` independently against the same catalog. Preserve the record-suffix-relative marker offset of both the outer selector and a nested value selector. For other prefix codes, the payload is one `one_byte_atom`, `E7` for the value one with no payload, `E8` for the value zero with no payload, `E9` for a zero-payload control state, `37` for a zero-payload separator, or `E6 <bits:u64le>` for a direct finite binary64 scalar. The trailer is empty, one exact token `81 49`, `81 4A`, `81 52`, `81 92`, `81 93`, or `81 DB`, or the fixed zero frame `FE F6 00{16}`. The production is assigned only when it consumes the complete suffix. Preserve the record-suffix-relative effective evaluation-opcode offset: the direct `E6`, `E7`, or `E8`, the selected value's `E6`, `E7`, or `E8`, or the second `E6` in a zero-padded scalar. Preserve the three decoded prefix atoms and their widths, exact prefix code, typed payload and its evaluation encoding, and exact trailer framing independently of their field-specific semantic roles. A suffix with another prefix, payload, or trailing form remains outside this production.

A lead-`2` entity with exactly one catalog-resolved definition selector, a `7C07` payload consisting only of its terminator, and a complete suffix value binds that definition entry to the suffix payload. A schema-selected payload carries its independently resolved suffix selection in the binding. Additional or unresolved definition selectors and any other `7C07` field do not form a definition-bound value.

A lead-`2` entity with exactly two catalog-resolved definition selectors, a `7C07` payload consisting only of its terminator, and a schema-selected suffix payload binds one two-definition value chain. The suffix selector must resolve to the same catalog entry and name as the first definition selector. Preserve that repeated selector definition, the second role definition, and the catalog-resolved selected atom, evaluation, `37` separator, or nested schema selector. A different suffix selection, any other definition cardinality, or any other `7C07` field does not form this production.

When the entity's paired `7C09` field has an owner identity, its definition-bound value or two-definition value chain belongs to that owner-grouped design object. Preserve each population's entity identities independently in the serialized order of their paired fields. An unowned field retains either value without assigning it to a design object.

A two-definition value chain retains a catalog selector, a primitive role, and a selected value. These incidences do not declare a named design parameter. A scalar evaluation preserves its typed value; a `Boolean` selected value is raw compact atom `80` for `false` or `81` for `true`. Another Boolean atom or a scalar Boolean evaluation does not assign a Boolean value. `E7` supplies the value one and `E8` the value zero. A formula input can select a chain through an explicit entity reference and an independently declared compatible type. The catalog selector does not supply that input's parameter name. Preserve the full selector, role, and value-encoding incidences independently of a formula consumer.

Each `32 <ordinal:u32le>` value field whose ordinal is within the object graph's associated schema catalog selects that entry. Preserve its payload-relative offset, ordinal, selected entry identity and name, the complete ordered token sequence through the byte before the next catalog-valid selector or through payload end, and every complete value packet within that token sequence. A marker with an out-of-range ordinal remains part of the preceding encoded value and does not create a selection.

Every typed semantic role derived from a catalog-resolved definition or value selector retains the selector's byte offset within its containing definition prefix or value payload, stored ordinal, selected entry identity, and UTF-8 value.

A relation-expression entity has two equal definition selectors naming `body`. The six-selector placeholder-state framing orders local placeholder, source expression, `param`, source type signature, `opened`, `RelationExpFct`. The six-selector Boolean parser-version framing orders `Boolean`, source expression, `ParserVersion`, `param`, source type signature, `RelationExpFct`. The five-selector parser-version framing orders source expression, `ParserVersion`, `param`, source type signature, `RelationExpFct`. The seven-selector opened Boolean parser-version framing orders `Boolean`, source expression, `ParserVersion`, `param`, source type signature, `opened`, `RelationExpFct`. Preserve the selector incidence for every role. A missing, additional, or reordered selector, unequal definition selector, or different fixed role name is not a relation-expression entity. The typed signature form is `() : <result-type> [LF]` or `(<parameter> : <space*> #In <space*> <input-type> [,<parameter> : <space*> #In <space*> <input-type>]*) : <result-type> [LF]`. Preserve inputs in order after excluding surrounding whitespace from each parameter and type. Parameters are nonempty and distinct and input and result types are nonempty. In placeholder-state framing, a nonempty input list begins with the trimmed local placeholder and an empty input list requires an empty trimmed local placeholder. Other signature strings remain preserved without typed roles.

A compact compound relation-program instance is a lead-`12` object with assigned owner and class roles, no storage role, and this exact decoded payload token sequence: `ref(a), atom(3), ref(b), atom(c), atom(d), atom(5), atom(89), atom(1127154762), ref(e), atom(f), ref(g), atom(2), ref(f), ref(h), atom(2), ref(b), atom(program), ref(i), atom(self), FE`.

A separator-form compound relation-program instance is a lead-`54` object with assigned owner, class, and storage roles and this exact decoded payload token sequence: `atom(244), atom(2), ref(a), atom(program), atom(2142008808), atom(247), atom(f), ref(b), atom(self), atom(249), atom(2), ref(f), ref(c), atom(2), ref(a), atom(d), atom(129), FE`.

In both productions, `self` equals the paired entity identity. Preserve every reference occurrence in payload order, including repeated identities, with its payload-relative byte offset, stored identity, terminal-null state, selected same-graph entity, and selected object class. Preserve the stored program identity with the same incidence fields. Preserve `f` as one identity selected by its atom/reference pair. In the compact form, preserve context identity `h`; in the separator form, preserve trailing identity `d`. The result incidence is framing-specific: lead-`12` selects `h`, and lead-`54` selects `d`; assign that incidence as `output_entity` only when its selected same-graph object class is exactly `paramout`. A terminal-null or unresolved identity, or an identity with another class, remains an incidence but does not select an output. Classify the selected program entity independently when it carries a complete relation-expression program. For such a program, preserve every relation source-symbol occurrence's UTF-8 byte offset and exact text in source order and every same-graph named parameter-value entity whose binding equals the complete symbol. Its ordered program inputs are complete when the expression has a typed signature, every source-symbol occurrence matches exactly one declared input by the complete parameter prefix followed by end of symbol or ASCII whitespace, every declared input occurs, all occurrences of one input uniquely select the same resolved entity, and different inputs select different entity identities. Preserve complete inputs in signature order with their declared source types and selected entity incidences. A failed repeated-identity or self-identity equation leaves the object outside the production; a terminal-null or unresolved reference, program, `f`, compact `h`, or trailing `d` identity remains part of the production. The atoms retain only their assigned equality and generic payload semantics.

A self-defining schema-configuration record is a lead-`12` object with an assigned owner, no storage role, class name `Configuration`, class identity equal to the paired entity identity, and exact payload `ref(schema), atom(2), ref(entity), atom(129), FE`. The `schema` value equals exactly one value-schema selector on the paired entity. Preserve its payload-relative byte offset, ordinal, selected catalog entry, and name. Preserve `entity` independently with its payload-relative byte offset and stored same-graph identity, preserve whether it is the graph's terminal null identity, preserve the selected entity when it exists, and preserve that entity's object class when present. A missing or repeated matching schema selector leaves the object outside the production. A terminal-null or unresolved `entity` identity remains part of the production. This production configures the selected value schema. It does not define a document design configuration.

Metric-thread standards state has a separate object production. A paired `Part2` entity with ordered definition selectors `Metric_Thick_Pitch`, `paramin`, selected through a `StandardType` field of a `MechanicalPart` record, holds a standards table. Its `sheet`, `Rrights`, and `active` value selections belong to that table. Preserve the complete `active` program `82 E8 C0 1C 37 83 FE` and its terminal atom three without assigning a document configuration row. `DesignTable` suffix values selected by `SensThread`, and `Configuration` suffix values selected by `TypeThread`, also belong to standards fields. Suffix values on the standards `Part2` record's exact child references retain that same standards context.

A `DesignTable` value selection can label cached data. A `HoleCounterSunkType` enumeration with metric `M` labels in a `Base de règles` field group is a hole standards enumeration. A sheet with `ThreadDiam.`, `Pitch`, `HoleDiam.`, `M`, `columnsNb`, `rowsNb`, `copymode`, and `excelSheet` selections is metric-thread sheet data. The ordered `FaceSupport`, `DesignTable` selections are a separate reference-cache program. These selected values retain their schema and field identities independently of a document design-table relation.

A schema-configuration-row link is a lead-`12` object with an assigned owner, no storage role, class name `configrow`, class identity `c`, and exact payload `atom(250), atom(next), FE`. Preserve `c` and `next` independently as stored identities and preserve the payload-relative byte offset of `next`. Preserve whether either identity is the graph's terminal null identity, preserve each same-graph entity selected by the identity when it exists, and preserve each selected entity's object class when present. The class identity may select the row entity itself or another row entity. A terminal-null or unresolved class or successor identity remains part of the production.

Schema-configuration-row links with the same graph and class identity form one complete ordered row chain when the row whose entity identity equals the class identity exists, following `next` visits every row in the group exactly once, and the final `next` identity does not select another schema-configuration-row link. Preserve the chain as ordered link incidences. Each incidence retains its row identity, successor atom payload offset, and successor identity with the terminal-null state, selected entity, and object class of both identities. The final incidence's successor is the chain terminal. A repeated row, a disconnected row, or a final successor selecting a row under another class identity leaves the group unordered. The terminal identity may select a non-row entity, be terminal null, or remain unresolved. The row order does not assign a document configuration name, active state, body membership, parameter override, or feature replay order.

For each link whose successor identity is greater than its row identity, preserve every same-graph entity whose identity lies strictly between them as the link's open successor interval. The interval may be empty. A non-increasing successor leaves that link's interval absent without invalidating the link-ordered chain. A chain is source ordered when every link has an interval. An intervening entity's position does not assign a configuration name, value, active state, or parameter role.

An intervening entity has a schema-field role when an independent same-graph source entity declares a catalog-resolved value-schema ordinal and its paired object payload contains the adjacent fields `ref(schema_ordinal), atom(target_entity_identity)`. The target identity equals the intervening entity's identity. The selected catalog name supplies the role. Require the source's own value-schema declaration; catalog validity alone is insufficient. Exactly one distinct field name across those incidences assigns one role. Missing incidences or different selected names leave the role unassigned. Preserve the source entity, source object, schema selection, and payload offsets independently of the row interval. The role does not change the target's object class or payload production.

A formula relation has two equal definition selectors naming `Formula`. Its paired object payload is the exact field sequence atom `249`, atom `4`, formula-entity reference, relation-expression-entity reference, parameter-entity reference, atom `129`, terminator. The first reference equals the formula entity identity. The second retains one expression incidence comprising its payload-relative byte offset, stored identity, selected same-graph entity, and selected entity class; the selected entity carries a complete relation-expression program. The third retains one output incidence comprising its payload-relative byte offset, stored parameter identity, terminal-null state, selected same-graph entity, and selected entity class. The output identity may resolve within the graph, carry the graph's terminal null identity, or remain unresolved. Outside a double-quoted string literal, a relation source symbol is either `#<digits>_` or `#<digits>_<ASCII-whitespace*>/<digits>`. A symbol-shaped byte sequence between an opening quote and the next quote is string content and does not form a dependency; without a closing quote, all remaining bytes are string content. Each source-symbol occurrence selects every named parameter-value entity in the same graph whose binding equals the complete symbol. Preserve the occurrence's UTF-8 byte offset, exact text, and each candidate's stored identity, selected entity, and selected class in source order. Exactly one candidate resolves the dependency; zero or multiple candidates leave it unresolved. A formula authors a modeling parameter only when its formula entity belongs to the unique object graph physically contained by the declared `CATPrtCont` stream. This scope gate does not change reference resolution: the expression remains same-graph and the stored parameter identity may resolve outside it.

A lead-`2` named parameter-value entity has exactly two value selectors, naming the parameter and its scope, expression, or presentation binding. Its record suffix is `85 96 82 6A E7 81 52` for the value one, `85 96 82 6A E8 81 52` for the value zero, or `85 96 82 6A E6 <value:f64le> 81 52` for one finite evaluated scalar. Preserve both selector incidences and the exact scalar bits. A transferred typed parameter retains the second selector's exact UTF-8 value in `properties["catia_binding"]`, including an empty value; this property does not assign a feature or configuration role. Other leads, selector cardinalities, suffixes, and non-finite scalars are not named parameter values.

A catalog-resolved value selection named `Range` carries one complete interval production from the byte after its selector through the byte before the next catalog-valid selector or through value-payload end. The production is `<prefix> E8 atom(3848) 37 <body> FE+`. The prefix is one compact atom with its exact one- or two-byte width, or `80 <word:u32le>` when the following byte is `E8`. Body `FE+` and body `atom(1) FE+` have no tolerance-deviation slots. Body `atom(3) atom(1) <lower> <upper> FE+` has two source-ordered tolerance-deviation slots. Each slot is `E6 <value:f64le>` for one finite deviation or `E8` for a zero deviation. A suffix value with compact prefix atoms `84 96 82`, a direct finite scalar, `E7` for one, or `E8` for zero, and one of the code/trailer pairs `D8`/`81 93`, `D8`/`81 DB`, `DC`/`81 DB`, or `DF`/`81 92` supplies the interval's nominal value. Preserve the prefix form and value, whether the deviation pair exists, each slot state, finite deviation bits and payload-relative slot offset, and the nominal's scalar bits, suffix-relative evaluation-opcode offset, and exact code/trailer pair. Preserve every same-graph payload reference selecting the range in graph-record and payload order, including its source object record, paired source entity identity and class when present, payload offset, and field or list-item container. Separately preserve every object-head storage selector selecting the range in graph-record order, including its source object record and paired source entity identity and class when present. A malformed prefix, type atom, body, scalar, slot count, selector boundary, terminator run, or suffix dialect remains outside the corresponding interval or nominal production.

A lead-`2` constraint-range entity has exactly two value selectors. The first names `Range`. The second, the record-suffix prefix code, and its trailer form one of five exact tuples: `CstAttr_Dimension` with `B8` and no trailer, `CstAttr_Dimension` with `C1` and no trailer, `CstAttr_Dimension` with `DC` and trailer `81 DB`, `CstAttr_Dimension` with `DF` and trailer `81 92`, or `ComplexCst` with `C9` and no trailer. The suffix prefix atoms are `84 96 82`, and the payload is direct `E7` for one, `E8` for zero, or `E6 <value:f64le>` finite scalar. Preserve both selector incidences, the exact framing tuple, and the evaluation bits. Preserve every same-graph payload reference selecting the range in graph-record and payload order, including its source object record, paired source entity identity and class when present, payload offset, and field or list-item container. Separately preserve every object-head storage selector selecting the range in graph-record order, including its source object record and paired source entity identity and class when present. Other selector names, role/code/trailer tuples, suffix framings, and non-finite scalars are not constraint-range values. `B8` and `C1` constraint evaluations do not supply a Range nominal. `DC`/`81 DB` and `DF`/`81 92` supply the same nominal production. These framing tuples and their scalar evaluations do not assign a physical quantity.

A Range-only size dimension is a lead-`2` entity with exactly one catalog-resolved definition selector, exactly one value selector naming `Range`, one payload-reference owner carrying a resolved non-null paired source entity, no storage owner, one suffix nominal, and two deviation slots, each finite or `E8` zero. Definition `DiameterThread` selects a diameter dimension. Definition `FeatureRSUR` selects a general feature-size dimension. The nominal and both source-ordered deviations are lengths in millimetres. An additional or unresolved owner, another definition or value selector, or an absent or non-finite nominal leaves the production native. The dimension target remains unresolved.

A feature-local `GSMProject` diameter attribute is a lead-`2` entity with one definition selector `T`, ordered value selectors `ProfileList`, `GSMProject`, and `Range`, a finite positive nominal in millimetres, and two `E8` deviation slots. Its paired lead-`14` object record and exactly one paired lead-`54` frame record in the same graph have the same nonzero head storage selector. The frame entity has two definition selectors `_Elts`, `_Elts` and one `R` value selection. The complete selected R program is `FE <a:atom8> DC 72 E8 D4 08 37 82 FE <b:atom8> E2 E5 E8 C0 1C 37 82 FE`: 19 bytes, with canonical one-byte atoms at offsets one and ten. Those two atoms do not assign frame coordinates. Equality of the storage selectors establishes this local join; resolving the storage selector as an entity identity or using the broad design-object owner does not establish it.

The frame object's terminal payload production is `<81 80 id:u32le>{14} 81 FE`: 86 bytes, with 14 distinct source-ordered identities. Each identity resolves to one paired entity and object record in the same graph. The first three identities supply the frame origin in millimetres; the next nine supply a row-major orthonormal matrix with determinant positive one. The final two identities retain support incidences. Each of the first 12 scalar entities selects `GSMProject`. Origin suffixes are `82 96 82 DC E6 <f64le> 81 DB` or `82 96 82 DF E6 <f64le> 81 92`. Matrix suffixes are `<p> 88 82 EA E6 <f64le> 81 DB` or `<p> 88 82 ED E6 <f64le> 81 92`. Prefix `p` is `84` for matrix positions three through five and `82` for the other positions, using zero-based matrix positions. Matrix position two has `E8` instead of the binary64 payload and denotes zero in this complete frame. All other lanes are finite binary64 values. The ordered incidence establishes the component positions independently of the scalar entities' definition names.

The diameter target is the pair of faces on exactly two distinct cylindrical carriers of one axis through the frame origin. Each carrier has radius equal to half the nominal; each has exactly one target face. Point-to-axis distance and distance between the two parallel carrier axes are at most `1e-4` mm and radius residual is at most `1e-5` mm. The matrix orthogonality, positive-one determinant, and absolute dot product of the two unit cylinder directions have residual at most `1e-10`. The local frame matrix does not assign the cylinder direction. Missing or duplicate identities, another same-storage frame, an incomplete scalar or terminal-reference production, a non-orthonormal frame, or an ambiguous carrier or face set leaves the target unresolved. Preserve the exact frame entity and both face identities. The two deviation slots remain unset. The feature-local incidence does not assign a PMI annotation owner.

A complete constraint-range transfers as one opaque sketch constraint only when its total incoming incidence is exactly one: one payload reference with no storage selector, or one storage selector with no payload reference. The source incidence must carry a non-null entity identity that resolves to the same graph's paired entity record and object record. That source object record must carry a design object whose complete owner chain reaches exactly one transferred `Sketch` before any other transferred feature. A missing or duplicate endpoint, graph mismatch, owner cycle, or non-sketch feature leaves the range in the native namespace. The transferred constraint retains the range entity as `native_ref` and the source object record as one unresolved native operand. The `Range` interval and `CstAttr_Dimension` evaluation retain their exact scalar bits natively and do not assign a neutral parameter. No sketch entity, locus, dimensional subtype, physical quantity, driving state, or operation role is assigned. Its native properties retain both selectors, their offsets, ordinals, entries, and values, the exact framing name, evaluation state and scalar bits, and the evaluation opcode offset.

A formula assigns each input and result scalar semantics from its typed relation signature. Every input parameter is exactly `#` followed by one or more ASCII decimal digits and `_`. `LENGTH` values are millimetres, `ANGLE` values are radians, `Real`/`R` values are dimensionless binary64 scalars, and `Integer`/`I` values are exact integral binary64 scalars in the signed 64-bit range. A nonintegral or out-of-range scalar does not satisfy an integer signature. Every declared input occurs in the expression and resolves to one distinct named parameter identity. Repeated occurrences of one input name one dependency in first-occurrence order. A complete declared input set assigns those input types independently of whether the formula's result identity resolves. An `E7` or `E8` input retains its typed parameter identity and value and prevents formula evaluation; an `E7` or `E8` result retains the typed expression and dependencies, and its stored value when the evaluated expression agrees with it. A parameter is a formula result only when exactly one formula relation selects its identity; multiple selecting relations are ambiguous even when their programs agree. An ambiguously defined parameter that is independently a complete input retains its stored scalar literal and input type without a defining expression. Conflicting input signatures for one identity do not establish an independent scalar fallback. When a parameter is both one formula's result and another formula's input, its defining expression and dependencies replace the generated scalar literal after the input type and evaluated value agree. A downstream input type that disagrees with that unique defining result invalidates the downstream formula without erasing the definition. A formula component is closed only when dependency expansion reaches scalar roots without a cycle.

Each complete compound relation-program input independently assigns its declared type to the selected named parameter. Transfer `LENGTH`, `ANGLE`, `Real`/`R`, and `Integer`/`I` evaluations under the same value rules as formula inputs. Transfer an unset evaluation with any of those types or `Boolean` or `String` without assigning a value. Conflicting complete input types for one parameter prevent its independent transfer. This input transfer does not assign a relation-program output.

A lead-2 named parameter remains at document scope. A member of the direct parameter collection below is owned by its feature. Within one feature, member position is the paired object-record byte offset, then the entity byte offset, then the neutral parameter identifier. Document-scoped parameters use a separate contiguous source-order ordinal sequence after feature ownership is assigned.

The transferable expression grammar is finite decimal literals, the Boolean literals `true` and `false`, `micron`, `mm`, `cm`, `m`, `km`, `in`, `ft`, `yard`, `mile`, `rad`, `grad`, and `deg` unit suffixes separated from a numeric literal by zero or more ASCII whitespace bytes, the dimensionless constants `PI` and `E`, resolved relation symbols, parentheses, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `sinh`, `cosh`, `tanh`, `asinh`, `acosh`, `atanh`, `log`, `ln`, `exp`, `ceil`, `floor`, `int`, `round`, `mod`, `abs`, `sqrt`, `min`, `max`, `LinearInterpolation`, and `CubicInterpolation` calls, right-associative `**` powers, unary `+`, `-`, and `not`, products and quotients, sums and differences, comparisons, conjunctions with `and`, disjunctions with `or`, then ternaries of the form `predicate ? when_true ; when_false` in precedence order. Comparisons are `==`, `<>`, `>=`, `<=`, `>`, and `<`. Power binds more tightly than unary sign, so `-2**2` is `-(2**2)`; a signed exponent is permitted. Ternary branches associate to the right. Parentheses, function arguments, unary operators, recursively nested powers, and ternary branches share a maximum nesting depth of 128. A function accepts at most 128 comma-separated arguments. Length literals convert to millimetres using `micron=0.001`, `mm=1`, `cm=10`, `m=1000`, `km=1000000`, `in=25.4`, `ft=304.8`, `yard=914.4`, and `mile=1609344`; `grad` and `deg` literals convert to radians using π/200 and π/180. `PI` is π and `E` is the base of the natural logarithm. Expression dimensions are signed 32-bit integer exponents of length and angle; multiplication adds exponents and division subtracts them with checked arithmetic. A power exponent must be dimensionless. A dimensionless base accepts any exponent whose result is finite. A dimensioned base requires an integral signed 32-bit exponent and multiplies both dimension exponents by it with checked arithmetic. Addition and subtraction require equal dimensions. Ordered comparisons require equal scalar dimensions. Equality and inequality accept either equal scalar dimensions or two Boolean values. Comparisons produce Boolean values; `not` requires one Boolean value and produces its complement; `and` and `or` require two Boolean values and produce a Boolean value. `and` does not evaluate its right operand when its left operand is false. `or` does not evaluate its right operand when its left operand is true. This order is open item DI-33 in `catia-open-items.md`. A ternary requires a Boolean predicate and two scalar branches or two branches of the same Boolean or string type. It evaluates only the selected branch. The unselected operand or branch remains subject to syntax, arity, and type checks but not runtime value-domain checks. `min` and `max` accept one or more equal-dimension arguments and retain that dimension. `sin`, `cos`, and `tan` accept an angle in radians or a dimensionless radian value and produce a dimensionless result. `asin` and `acos` require a dimensionless argument in `[-1,1]` and produce an angle; `atan` accepts any finite dimensionless argument and produces an angle. Hyperbolic and inverse-hyperbolic functions require a dimensionless argument and produce a dimensionless result; `acosh` requires an argument at least one and `atanh` requires an argument strictly between negative one and one. `log` and `ln` require one positive dimensionless argument; `log` computes the base-10 logarithm and `ln` computes the natural logarithm. `exp` requires a dimensionless argument. `ceil`, `floor`, `int`, and the one-argument `round` require a dimensionless argument and produce a dimensionless integral value. `int` truncates toward zero. `round` resolves a half-integer to the nearest even integer. `round(value,unit,digits)` requires a length or angle, a compatible admitted unit string, and a nonnegative integral digit count. It rounds the value in that unit to the requested number of decimal places and retains the input dimension. `mod` requires a dimensionless dividend and a nonzero signed-64-bit integral divisor, truncates the dividend toward zero, and returns the division remainder as a dimensionless value. `abs` retains its argument dimension. `sqrt` requires a nonnegative argument with even length and angle exponents and halves both exponents. `LinearInterpolation(start,end,fraction)` requires exactly three scalar arguments, with `start` and `end` having the same dimension and `fraction` dimensionless, and returns `start + (end - start) * fraction`. `CubicInterpolation(start,end,fraction)` has the same argument dimensions and returns `start + (end - start) * fraction² * (3 - 2 * fraction)`. Division by zero, exponent overflow, non-finite evaluation, trailing syntax, unsupported units, unsupported function names, invalid arity, invalid function domains, incompatible comparison or logical operands, chained comparisons, and excess nesting or argument count do not form a transferable formula result when they occur on an evaluated path. The evaluated scalar dimension or Boolean type must equal the declared result type. An `E6` scalar result must equal the evaluated binary64 value; an `E7` or `E8` result requires the same syntactic and type closure, and its stored value is compared when the formula is evaluated.

The string-valued expression grammar additionally admits double-quoted UTF-8 literals containing no quote, backslash, or control character; `+` concatenation; `-` removal of every nonoverlapping occurrence of a nonempty string; `==` and `<>`; `ToString(value)` for a dimensionless integral scalar; `ReplaceSubText(source,search,replacement)` with a nonempty search string; `ToUpper(value)` and `ToLower(value)`; and postfix `Length()`, `Search(search)`, `Search(search,start)`, `Search(search,start,forward)`, `Extract(start,length)`, and `ToReal()` methods on strings. `ReplaceSubText` replaces every nonoverlapping occurrence. Case conversion uses Unicode case mappings. `Length()` returns the Unicode-scalar count. `Search` returns the zero-based Unicode-scalar offset of the first occurrence or negative one; `start` is a nonnegative Unicode-scalar offset, and `forward=false` searches backward from the corresponding end-relative offset. `Extract` selects a Unicode-scalar range from nonnegative integral offsets. `ToReal()` accepts a complete finite decimal scalar. The evaluated string type and value must equal the declared and stored result.

`<prefix0:compact_atom> <prefix1:compact_atom> E8 <type-selector:u16le> 37 <layout:one_byte_atom> <value:one_byte_atom> <item+> FE+` is an embedded numeric value packet. An item is `E6 <bits:u64le>`, `E7` for the value one, `E8` for the value zero, or the zero-payload control `E9`, and at least one item is binary64. The first prefix atom begins at a lossless value-field boundary. The second prefix atom and `E8` are either separate compact-atom and opcode tokens or the combined `87 E8` marker token. Marker-shaped bytes inside another typed field do not begin a packet. Preserve the packet offset, prefix atoms, fixed-width little-endian selector, layout and value atoms, ordered items with payload offsets, and terminator count. Overlapping candidate packets are not assigned. A payload assigned to the complete nullable numeric-pair production is not also assigned as an embedded packet.

`83 E9 C0 07 01 E1 E6 <bits:u64le> 88 81 81 81 81 81 82 E7 81 FE` is an E9 scalar packet. The leading `83` must begin at a lossless compact-atom boundary, and `E9` must be an opcode boundary. Preserve the packet offset, the `E6` opcode offset, and the exact finite binary64 bits. A non-finite scalar, changed fixed byte, incomplete trailer, or marker-shaped occurrence inside another typed field does not form this packet.

`E8 <value-selector:u16le> 37 FE FE` is a double-terminated compact value packet. Preserve the `E8` payload offset and the two-byte little-endian selector. The selector bytes are fixed-width data even when either byte is also valid as a value-program atom or opcode. Packet assignment requires the complete six-byte production.

`E9 <type-selector:u16le> <layout:u8> 37 FE FE` is a double-terminated layout-bearing value packet. Preserve the `E9` payload offset, two-byte little-endian type selector, and uninterpreted layout byte and its payload offset. The selector and layout bytes are fixed-width data independent of their value-program token classes. Packet assignment requires the complete seven-byte production.

Each nested total-length tree is rooted at `7C 08`; every root is an independent object graph whose consecutive `7C09` children exactly cover the declared root extent. A `7C09` object contains either a lead-coded head followed by a `7C0A` tagged-atom payload or this complete inline body:

```text
10 FE <self_field_ref>
  (82 F2 F0 82 | 82 69 6A 82 | 82 32 <u32le> 32 <u32le> 82)
  <anchor_field_ref>
  (81 06 | 82 <value_field_ref> 06)
```

Terminal-lane leads set bit `40` on their base lead and append the unassigned terminal reference `83`. Lead `56` retains the complete fixed or extended `16` grammar. Lead `5A` retains the fixed `1A <class_ref> 80 <null_handle> <nonzero owner_ref>` grammar.

The fixed bytes in the inline production are structural and the complete inline body is preserved. The first reference selects the current positionally paired entity record; the middle reference selects an anchor field in the same graph's entity-identity namespace; the optional last reference selects a value-bearing field in that namespace. These incidences are distinct from ordinary owner, class, and storage head roles. A field's selected target retains its own roles. Numeric equality with a catalog ordinal does not change a field reference's namespace.

The schema tuple has two selectors between matching `82` count atoms. A short tail `81 06` declares one non-self incidence, the anchor. An extended tail `82 <value_field_ref> 06` declares two, the anchor and value field. `10` discriminates this complete production, `FE` separates it from self, and `06` closes it. A fixed `81` or `82` in these count positions is separate from a reference token.

The wide schema tuple is twelve bytes: opening count at offset zero, outer selector marker `32` at offset one, outer selector `u32le` at offset two, field selector marker `32` at offset six, field selector `u32le` at offset seven, and closing count at offset eleven. Its two complete words are graph-local schema selectors. The paired inline entity body repeats the outer and field selectors after its identity and places the field and member selectors before that identity. The assigned path is `Projected3DGeometrySet → CATEarlySpecBrpLocation → data`. Only the complete matching chain and these three resolved catalog entries assign its ordered outer-object, field-storage, and member roles. The member selector is stored independently; adjacency of catalog ordinals does not select it. The compact `F2 F0` and `69 6A` tuples are exact two-token productions without a token-to-name mapping. An anchor can select a compact lead-`12` or lead-`52` field with a design-object incidence. A lead-`52` anchor must retain present class and storage head slots. The retained head slots and any associated catalog lookup remain separate from the inline incidence.

A graph with the exact preceding entity-table boundary and equal entity/object cardinality also admits a nonempty childless `7C09` body as opaque; preserve the complete body, assign its first byte as the lead, and assign no head roles or payload fields. Without that paired population, a childless record must consume the complete inline production above. A `7C08`, `7C0B`, or `7C02` candidate contained by another complete root extent is payload data, not an independent graph, value block, or catalog. A nested payload begins at the unique `7C0A` frame whose stored total length lands exactly on the enclosing `7C09` end and ends with an unconsumed `FE+` terminator run. Preserve every terminator in the final run. An interior `FE` is an ordinary atom and does not end the payload. Literal `7C0A` bytes in the variable head do not delimit the payload, and multiple length-closing candidates invalidate the graph. It is the **feature/object-ownership layer**, not the expanded face→loop→coedge table or the port→vertex collapse. A separator-form `7C09` head with lead `14` or `54` is `<lead> 01 <runtime_class> <owner_ref> [storage_ref]`. The paired entity definition ends with `03 <runtime_class>`. The lead `54` form carries one additional reference. In this form, compact and paged owner references select the entity identity one less than their decoded atom value. An escaped `80 <u32le>` owner reference selects the exact stored identity. Compact heads encode their roles in the lead: `02 <owner_ref>`, `12 <owner_ref> <class_ref>`, `16 <class_ref> <storage_ref> <owner_ref>`, `1A <class_ref> <storage_ref> <null_handle> <owner_ref>`, and `52 <owner_ref> <class_ref> <storage_ref>`. The fixed terminal-lane head is `56 <class_ref> <storage_ref> <nonzero owner_ref> 83`; the terminal reference `83` remains unassigned. The complete extended `1A` forms append either `<reference> 00 00` or `<token> <14|15|16|17|1a|1b|1c> 00 00` after owner identity zero. The appended tokens remain unassigned. Role assignment stops at the first non-reference role token; a later reference never shifts left across that token unless a complete production assigns its fixed slot. An extended owner-only compact head is `12 <nonzero owner_ref> 80 <suffix> 00 00`, where the decoded head contains six or seven tokens including the lead; `80` and the suffix tokens remain unassigned beyond the owner role. An extended class-storage-owner head additionally retains `16 <class_ref> <nonzero storage_ref> 80 <reference> 00 00` and `16 <class_ref> 80 <owner_token> <15|17> 00 00 <reference>`; the final reference remains unassigned. It otherwise retains either `16 <class_ref> <nonzero storage_ref> 80 <token> <14|15> 00 00`, `16 <class_ref> 80 <owner_token> <21|22|23|26|27|28> 00 00 80 <token> <20|21|24|25|28> 00 00`, or the `16 <class_ref> 80 <nonzero owner_ref>` prefix before `16|17 00 00 80 <reference> 00 00` or `00 00 80 <token> 1c 00 00`. A reference-shaped `owner_token` is the owner identity; a literal or separator leaves the owner unassigned without erasing the preceding class and storage roles. Preserve a literal occupying this assigned owner slot separately from an absent owner role. The short form assigns owner identity zero. In the other forms, the zero storage reference is the assigned storage role. An extended owner-class-storage head is `52 <nonzero owner_ref> 80 <storage_token>` followed by `<control> 00 00 83`, `00 00 83`, `00 00 80 <same storage_ref> 00 00`, or `<control> 00 00 80 <same storage_token> <same control> 00 00`. `storage_token` is a reference or literal. `80` is the assigned zero class reference; a literal storage token leaves storage unassigned. Every suffix token remains unassigned. Other separator-free leads do not assign reference-shaped tokens to these roles. Its ordinary references use `80..d0 → byte−80` and its paged references use `d1..e4 <byte> → (prefix−d1)·256+byte+1`. A paged prefix without its low byte and bytes outside those assigned forms remain literals; they do not create references. `owner_ref` is an entity identity in the paired `7C05` run. Class catalog selectors are zero-based ordinals in the containing graph's schema catalog. Preserve the raw positional `class_ref` head-slot value when its catalog lookup is unresolved. In compact lead-`12` and lead-`52` heads, a value outside the associated catalog does not select a class name; do not reinterpret it as a global type code. `7C0A` atoms use the same compact and paged forms, plus raw `0x51..0x7F` and escaped `0x80 <value:u32le>`. The escaped form is assigned only when its four-byte value leaves the payload's final `FE`; otherwise `0x80` is the compact atom zero. A fixed-width reference is `0x32 <entity_id:u32le>` under the same final-terminator boundary; its four identity bytes are not independent atoms. In a `3B` list, `80 <atom>` is one tagged compact or paged atom. When four bytes after `80` fit before the final terminator, the longer direct `80 <value:u32le>` fixed-width atom takes precedence. A direct `32 <entity_id:u32le>` is one fixed-width reference. After a reference tag `81`, both `80 <entity_id:u32le>` and `32 <entity_id:u32le>` are fixed-width reference values under that boundary; identity bytes are opaque to terminator recognition. `E5 <length:u32le> <bytes[length]>` is a blob only when its declared extent leaves at least one final `FE`. An extent landing at the payload end consumes the required terminator and invalidates the graph; an extent beyond the payload boundary leaves `E5` as an atom. Assigned E5 blobs inside `7C0A` are templated descriptor records (≈59 or 46 bytes), not NURBS payloads. The class30 pair records and `76 ac 7f`-delimited handle table are coedge/half-edge sub-tables, not the port→vertex relation.

All `7C09` records in one graph carrying the same `owner_ref` are fields of one serialized design object. Design objects are ordered by the byte offset of their first field in the graph; each retains that first-field offset and its zero-based position in this order. Preserve each group's field source order and class-specific storage forms. A `storage_ref` equal to an identity in the paired entity table selects that exact positionally paired field and its design object when the selected field has an owner. A storage identity absent from the entity table remains unresolved. Preserve the distinct resolved field-class entries and names in first field order as the object's field vocabulary. When `owner_ref` equals an identity in the paired entity table, it selects the positionally paired `7C09` record. The design object grouping that contains this selected record is the object's structural owner; a selected record contained by its own group contributes no owner link. Use the selected record's second decoded head token to determine both the design-object owner class and owner storage. If that token is the separator `01`, use that record's resolved class entry and name for the owner class when they resolve, and retain its `storage_ref` as owner storage when present. Otherwise, leave the design object's owner class and owner storage unset. In either case, preserve the selected record as `owner_record` and retain its own resolved class on that field record when available. Preserve the group's ordered, distinct field-class vocabulary separately. An unresolved owner identity does not invalidate the field group. A schema class name labels its field record and is not by itself a neutral feature operation. Feature transfer uses modeling graph scope. When outer container declarations are present, only the unique object graph physically contained by the declared `CATPrtCont` stream is eligible; if the declarations do not identify exactly one such graph, no graph is eligible. When outer declarations are absent, there is no container-based graph restriction. Within that scope, a design object transfers a feature only when exactly one of the principal-plane, Sketch, or unresolved constructed-reference-plane candidates matches; no matching candidate or multiple matching candidates leaves it untransferred. A selected separator-form owner record is a Sketch candidate only when its resolved class entry names `Sketch`, its own resolved field class entry is the same entry, and its `design_object` equals the selected design object's `owner_design_object`. If it is the sole matching candidate, it transfers one sketch identity for the selected design object. The identity uses the design-object id; the declaration does not assign placement, geometry, profile membership, or constraint incidence. A principal-plane candidate requires a selected `owner_record` and a complete field set of one or more empty declarations bound to the design object and owner entity, all selecting the same principal-plane class name and catalog entry. Each declaration has no storage selector or payload references, and its payload consists only of the final `FE` terminator. Transfer `xy-plane` as top, `yz-plane` as right, and `zx-plane` as front, with the first field's byte offset as the history ordinal, only when the principal-plane candidate is the sole candidate. An unresolved or differing field class or catalog entry, storage selector, reference, or nonempty payload prevents a principal-plane candidate. When a transferred feature's design object has an `owner_design_object`, follow its owner-design-object links until the first transferred feature, a missing link, or a cycle. Set that first feature as the child's `parent` only when it differs from the child and has an earlier ordinal; a missing link or cycle before a transferred feature, a same-or-later first feature, or a resulting cycle among parent links leaves the affected parent unset. A payload-reference occurrence in a transferred feature's field establishes one structural dependency when its resolved target design object follows `owner_design_object` links to the first transferred feature, and that feature differs from the source feature and has an earlier ordinal. Preserve the first qualifying relation occurrence order and retain each target feature once. Storage selectors, unresolved targets, missing or cyclic owner-chain paths before a transferred feature, self-links, and same-or-later targets do not establish dependencies. This dependency is structural and does not assign an operation role.

The initial count-framed reference list at payload offset zero of a separator-form `Sketch` owner declaration is its ordered member roster. Its first byte is `3B`; the count atom follows at payload offset one. The count is one greater than the number of tagged member references. Each member begins with `81`, and a final `81` closes the list. Preserve every item ordinal and reference offset, including unresolved identities. Standalone references after the list and references in later lists do not establish membership. Resolve a roster item only through the same graph's unique paired entity and object record. The selected field's `owner_ref` identifies its containing field group; the item's entity identity separately selects a child design object whose `owner_ref` equals that identity. These are distinct joins. A containing group can hold numeric pairs in fields absent from the roster. Group containment does not assign those pairs to a selected child geometry field. An exact `2DPoint` field belongs to a selected child when its owner record and design-object identities agree and the field has matching graph, entity, owner, and class-entry identities. Preserve distinct point-field identities when they share an owner. Roster membership, a point class, and a coordinate pair do not assign standard or construction state, or profile membership. These identities and values do not assign standard or construction state. A two-scalar numeric pair remains native. An empty `OutputGeometries` field carries no geometry-reference incidence. A solver list is a separate relation and does not assign profile membership. A `Sketch` or `PRTSketch` field class alone does not establish a sketch instance or member geometry. A compact entity definition that selects `PRTSketch` and then `Sketch` does establish one sketch instance. The sketch's native record and history ordinal are the entity's design object and that object's first-field offset; when the graph holds no design object for the entity, they are the paired object record and the entity's offset. The paired object record's resolved references, the first occurrence of each entity identity in payload order, are the sketch's roster.

`PRTSketch` and `Sketch` select field schemas independently of the generic `7C0A` payload grammar. Neither class selects one common atom, list, or reference layout. A compact `PRTSketch` field with a count-complete leading list remains an ordinary field unless a complete owner declaration independently assigns a role. After an admitted `Sketch` owner list, count-coherent standalone reference runs remain separate ordered native incidence vectors. Preserve their atom values, target identities, resolution states, containers, and offsets. Repeated targets across the list and a standalone run retain separate incidences and do not extend the member roster.

An exact `2DPoint` field denotes an isolated local point and receives local planar coordinates from its owner entity's complete two-scalar numeric-pair value. Resolve the field's `owner_ref` through the same graph's unique paired entity and object record; the design object's `owner_record` must select that same record. Each slot is a finite binary64 value or `E8`, the coordinate zero. Slot zero is the first local coordinate and slot one is the second, in millimetres. Multiple distinct point fields can share one coordinate owner and receive the same ordered tuple. Preserve their identities and exact scalar bits. An absent pair, non-finite scalar, or mismatched owner leaves the point's coordinates unassigned. The point's own value, another field's value, payload references, and geometric proximity do not replace this owner incidence. These separator-form coordinates stay on the native point binding; the decoder emits no neutral sketch entity from them, and the sketch reports `design.sketch-entities-unread` (DI-20). Local coordinates do not assign the sketch's model-space placement. A `Point` field class is distinct from `2DPoint`; neither its class word nor a value program shared with `Length` or `Offset` assigns point coordinates. A `Circle` field selected by `CstAttr_Crv1Param` retains a curve-parameter value under its complete scalar grammar; the class word does not supply a center and radius.

A `Sketch` declaration's `AbsoluteAxis` reference selects a `SketchSupport` member of its initial roster. The support's `DataBloc` value stores the chart as `<schema selector> <counter> E8 E0 07 37 8A 81 <H[3]> <V[3]> <O[3]> FE`. The schema selector is a compact catalog selector or `32 <one-based ordinal:u32le>`; the counter is a compact, paged, or escaped atom. Each scalar is `E7` for one, `E8` for zero, `E9` for negative one, or `E6 <f64le>`. The axes H and V and origin O are finite; the axes are orthonormal and O uses millimetres. Model coordinates satisfy `P = O + u H + v V`; the normal is `H × V`. A type-`0x07e0` layout-10 numeric packet with this chart can also stand in a roster `SketchSupport` value of a compact sketch, at the start of the value payload or immediately after one schema selector and one counter. That packet does not place the sketch (DI-19). The support and sketch roster references close in the same source graph and use the selected entity identity encoding.

A keyed definition suffix is `80 <key:u32le> 80 <word:u32le> (80 <word:u32le> | 81) 03 <runtime_class>`. An `Open_body` roster and a Fill `Boundary` field carry `(entity,key)` pairs. The entity selects a unique paired record in the same graph; its definition key must equal the stored key. The Fill and its selected sketch have the same owner, and the owner's roster contains both keyed members.

An admitted `2DPoint` member's `DataBloc` uses value type `E8 E4 07`, layout `83 81`, and two finite scalars for its local coordinates. An admitted `2DLine` member uses the same value type, layout `88 81`, and seven finite scalars: local origin `(u,v)`, unit direction `(du,dv)`, parameter bounds `(t0,t1)`, and marker one or negative one. Named `StartPoint` and `EndPoint` references select roster point records. The endpoint values equal the line evaluated at its bounds within the model's linear tolerance. A `Sense` value of one traverses start to end; negative one traverses end to start. An admitted `2DCircle` member uses the same value type and layout `88 81`, and seven finite scalars: local center `(u,v)`, rotation, positive radius, parameter bounds `(t0,t1)`, and sense one or negative one. The endpoint values equal the center plus the radius times `(cos(t+rotation), sin(t+rotation))` at each bound. A span of one full turn is a circle. Another nonzero span of at most one turn is an arc. Sense one takes the arc from the first bound to the second; negative one takes the arc from the second bound to the first. When the member is a roster reference of a compact `PRTSketch`/`Sketch` entity, a unique packet of that class transfers one sketch entity in sketch coordinates. The direction of a line must be a unit vector; a second packet of that type and layout, equal bounds, a non-positive radius, or a direction that is not a unit vector leaves the member native. A roster support chart does not assign the sketch frame or model coordinates of these curves. Construction state and profile membership stay unread, so the sketch still reports `design.sketch-entities-unread`. Every other `2D` class except `2DPoint`, `2DLine`, `2DCircle`, and `2DAxis` stays native. A feature reference to `SolveManager` or `PRTSketch` does not by itself select the profile that feature consumes.

One compact axis-aligned form uses only `E7` and `E8` scalar controls. Its complete token production is `82 86 E8 E0 07 37 8A 81 <H[3]> <V[3]> <O[3]> FE`. The nine components start at program offset eight; the terminator is at offset seventeen. They encode the horizontal axis, vertical axis, and origin, in that order.


A `Sketch` owner list retains one source-closed sketch constraint relation when an exact `2DPoint` field selected by an ordered owner-record incidence has a payload reference to a complete `ConstraintDYS` field, and the target field's design object is independently selected by another exact incidence in the same owner list. The source and target fields, their paired entity records, graph, design-object identities, target class entry, and target owner identity must agree. A missing, ambiguous, or mismatched incidence does not form the relation. Retain the source and target fields, paired entities, class entries, target ordinal, target field and entity offsets, and every source-field and reference offset as native records. This incidence alone does not establish a neutral sketch entity or constraint. Do not assign a neutral constraint type, parameter, coordinate, driving or active state, or solver semantics.

Retain every outbound payload-reference occurrence on the target `ConstraintDYS` field in source order. Each occurrence retains its entity identity, payload offset, field or list-item container and list position, resolved/null/unresolved state, selected target record, selected target class and entry when resolved, and selected target design object when present. These occurrences are native relation properties; they do not assign constraint operands or roles. A reference to a field named `Sketch` selects that exact field, not a sketch identity selected by another owner declaration. The field and declaration must close by identity before a sketch role is assigned. Repeated reference layouts can select different field-class columns. Their shared layout does not assign constraint roles to `ftype`, `elts`, `blocs`, or `father`. The presence of `mode`, `mode_integer`, `CstAttr_Mode`, `activity_boolean`, or `display_parameter_mode` does not assign a driving or active value.

A compact `ConstraintDYS` object payload holds one 46-byte blob. Bytes 22, 23, and 24 of that blob are `05 00 09`. The little-endian unsigned 32-bit integer at blob offset 25 is the constraint type. The first counted reference group of the payload is an atom count followed by that many references. References in that group whose compact class is `2DPoint`, `2DLine`, `2DCircle`, `2DAxis_Origin`, `2DAxis_HDirection`, or `2DAxis_VDirection` are the geometric operands, in group order. A compact sketch owns a `ConstraintDYS` record when the sketch roster holds that record, or when a head reference of the `ConstraintDYS` object selects the `SolveManager` whose entity identity is one greater than the sketch entity identity. A `ConstraintDYS` record owned by more than one sketch stays native. Type 49 with geometric operands `2DLine` then `2DAxis_VDirection` transfers one vertical constraint of the transferred line. Type 50 with the single geometric operand `2DLine` transfers one horizontal constraint of the transferred line. Type 46 with geometric operands `2DLine` then `2DLine` transfers one parallel constraint of the two transferred lines. The line operands are the transferred sketch entities of those members. Any other compact `ConstraintDYS` type, operand list, or untransferred line stays native, and the sketch reports `design.sketch-constraints-unstated` (DI-22).

A value-bearing field retains its immediate design-object incidence. A feature's direct parameter collection is the walk of the references on the object record paired with the feature entity. A `LENGTH`, `ANGLE`, or `Real` reference whose suffix evaluation is finite is a member: `E6` carries the finite binary64 magnitude, `E7` is one, and `E8` is zero. A `LENGTH` magnitude is millimetres. A `Chamfer` `Angle` magnitude is degrees and transfers in radians. A `Shaft` `FirstAngle` magnitude and a `Groove` `FirstAngle` magnitude are degrees and transfer in radians. A `Hole` `Angle` magnitude is degrees and transfers in radians. A `CircPattern`, `RectPattern`, or `UserPattern` `AngularStep` magnitude is degrees and transfers in radians. A `Draft` `Angle` magnitude is degrees and transfers in radians. Any other feature-suffix `ANGLE` magnitude is read as degrees and transfers in radians, and a part that transfers one reports `history.feature-angle-unit-assumed`. A `Real` magnitude is dimensionless. A `Limit` reference contributes each value-class reference that precedes its first nested `Limit`, `Profile`, `PRTSketch`, or `SolveManager`, and then the same contribution of that nested `Limit`. A `ChamferRibbon`, `CstEdgeRibbon`, or `RelationSymetric` reference contributes that record's direct value-class references. The walk enters those four classes. The member's name is the catalog entry of its compact second field. A repeated name keeps the first spelling, and each later member takes that spelling, `#`, and the smallest decimal absent from the collection's names. Position is the feature-owned ordinal above. On a `Pad` or a `Pocket`, the first `Length` or `Depth` contributed by the outer `Limit` is the end of a `Between` span and the nested `Limit`'s first `Length` or `Depth` is the start. A direct `Radius` of an `EdgeFillet` and an `ANGLE` of a `Chamfer` are members; the chamfer angle is the angle from the reference face. An `EdgeFillet` that stores one positive `Radius` uses that magnitude as the rolling-ball radius of its edge set. A repeated reference to that same `Radius` is still one radius. A later feature does not change the assignment when it removes the blend face from the result body. A `Hole` that stores one positive direct `Diameter` uses that magnitude as the bore diameter. `Length1`, `Length2`, `ThickThin1`, `ThickThin2`, `OffsetFromSurface`, `Offset`, and `ConicRatio` are members. Open item DI-37 records a scalar reached through `PRTSketch`, a pattern step, a draft angle, the chamfer setback, a fillet that stores more than one `Radius`, and a revolve span.

An exact separator-form owner declaration with class name `GSMPlaneAngle` or `GSMPlaneOffset` transfers one unresolved constructed-reference-plane family node. The complete declaration requires the matching class entry, owner entity, and structural owner. The family assignment does not assign the support plane, angle, signed offset, normal, in-plane frame, or construction dependencies. Separator-form owner declarations retain structural ownership and class identity. The labels `Prism_EndLimit_Length`, `Prism_ThickThin1`, `Prism_ThickThin2`, `Revol_ThickThin1`, `Sweep_ThickThin1`, `EdgeFillet`, and `CircPattern_RadialNumber` name schema groups. Their structurally owned fields, definition-bound values, range intervals, and relations retain their native identities. The length, angle, and real values of one feature instance are the suffix evaluations of its direct parameter collection.

A design object with at least two fields forms a parallel reference table when every field payload begins with one complete list of at least two references, every list has the same declared and actual cardinality, every field ends with its payload terminator, and only compact atoms occur between the list and terminator. The fields are table columns in source order. Each column retains its source field, the list tag's payload-relative byte offset, and its exact field class when the source-schema ordinal resolves. List items having the same zero-based ordinal form one row. The row position is the item ordinal. Each cell retains its payload-relative byte offset, target entity identity, and the selected field, exact field class, and design object when that identity resolves. A row matches one design object only when every column has an exact class, every cell resolves to a distinct field with that same class, and every selected field belongs to that design object. Mixed owners, an unresolved column or cell class, an unresolved field, repeated selected fields, or a class mismatch prevents a match. This structural match does not establish schema membership, a feature instance, or semantic operand roles.

A compact `0x81` reference field, a fixed-width `0x32` reference field, and every reference item in a count-complete `0x3b` list carry an identity in the paired `7C05` namespace. The terminal null identity is one greater than the greatest entity identity in that graph. A reference equal to this terminal identity is null; another identity absent from the entity table remains unresolved. Each decoded reference and list item retains the byte offset of its tag or item start within the `7C0A` payload. A decoded reference also retains whether it is a standalone field or a list item; a list-item reference retains the list tag offset and its zero-based position among all items in that list. A payload terminator cannot satisfy a list item, and a list that reaches the terminator before its declared item count contributes no reference links. Preserve every stored identity in payload order and link each resolved identity to its positionally paired field record. When the selected record carries an `owner_ref`, preserve the corresponding design-object link on the reference. Every resolved outbound occurrence from a design-object field retains its source field, source field class, structural source, stored target identity, exact target field, target field class, and optional target design object. This includes occurrences within one design object and occurrences whose source and target are the same field. A head `storage_ref` occurrence precedes that field's payload occurrences; payload occurrences retain their payload offset and reference container in payload order. Repeated occurrences are distinct. A field class is absent from the relation when its record has no resolved source-schema entry. These links form a general cyclic object graph; their order does not imply construction order or regeneration dependency.

A `0x3c` payload form is `0x3c <count_atom> <table_count:u32le> row[table_count]`. Each row is `0x81 <row_id> 0x80 <handle:u32le>`. The row id uses one compact atom, one paged atom, or the escaped `0x80 <u32le>` atom. The `0x81` byte assigns the row-id lane; the following `0x80` byte is the fixed-width handle lane and its four bytes are not separate atoms. `table_count` is a row count, not a byte length, and is the complete extent of the table body. The row count must be consumed exactly before the payload continues with its ordinary fields and terminator. A row-id escape is accepted only when the row boundary is unique; an incomplete or ambiguous row invalidates the payload. If the declared row count is greater than the remaining payload-byte count after the four-byte count, the `0x3c` sequence remains a literal atom. A `0x3c` sequence without a complete table header is also a literal atom. Bulk-table rows retain their source offsets and allocation values; they do not create object-reference incidences or geometric entities.

A repeated-reference suffix is `<48:atom> <count:atom> <references[count]> <count:atom> <references[count-1]> <129:atom> FE`, with `count >= 2`. The second reference vector must equal the first vector without its final item, and the suffix must end the complete `7C0A` payload. The repeated vector is preserved as ordered entity identities; the final item of the first vector is preserved as the terminal reference. Preserve both count-atom offsets. A count mismatch, changed repeated reference, non-reference vector item, or trailing field prevents assignment of this production.

The payload prefix can bind this suffix to a source-schema ordinal in either of two productions: `<59-byte blob> <5:atom> <46:atom> <schema-ref:atom>` or `<schema-ref:atom> <34:atom> <59-byte blob> <5:atom>`. The production can occur after earlier fields. Preserve the schema ordinal, its payload offset, which field order was serialized, and the exact selected entry and name from the graph's schema catalog. Assign no preamble when neither production occurs or when more than one production occurs before the suffix.

The following `7C02` schema catalog stores UTF-8 strings. A nonzero first byte is the inclusive one-byte-header-plus-string length. A zero first byte selects a following `u32le` string-byte length after the five-byte header. It either immediately follows the `7C08` graph or follows the graph's intervening `7C0B` value block. Preserve the graph's exact catalog link and the catalog's framing offset. String values may contain line feeds and non-ASCII unit symbols. For a head class slot whose value is in range, retain the associated catalog entry identity and string value on the field record. An out-of-range value remains unresolved. The second head slot in compact lead-`12` and lead-`52` forms is not universally a catalog selector. A resolved catalog lookup does not change the separate entity namespace of an inline incidence.

#### 7.3.1 Geometric tolerance records

A tolerance-family entity has an inline body `03 <schema0> <schema1> EA <entity_id:u32le> <declarations>`. Schemas use the compact form `34..FF`, which selects ordinal `byte − 0x34`, or the fixed form `32 <ordinal+1:u32le>`. The catalog entry of `schema1` is the entity type: `CATTPSToleranceWithDRF`, `CATTPSToleranceWithoutDRF`, `CATTPSReferenceFrame`, `CATTPSDatum`, or `CATMmrTTRS`.

The entity's paired object record has the inline field body `10 <identity> <field_count:identity> <field>{field_count}`. A field is `<schema0> <schema1> <references> <parameters> <roles:u8>`. Each group is `<0x81+count:u8>` followed by `count` items. An item is `FE` for a null slot, `E5 <length:u32le> <bytes[length]> 81` for an opaque slot, or one identity. `roles` is `0`, `2`, `4`, or `6`; bit `2` admits a nonempty reference group and bit `4` admits a nonempty parameter group. The field count equals the number of fields, and the selected schema pair names exactly one field. The named fields are `TolBloc`/`CATTPSToleranceData`, `TolWiDRF`/`CATTPSToleranceWiDRFData`, `FrameBloc`/`CATTPSFrameData`, `LabelBloc`/`CATTPSCkeData`, and `TTRSBloc`/`CATTPSTTRSData`.

A scalar declaration for a selected field is `<schema0> <schema1> <0x81+n> <identity>{n} 81 81 <0x81+a> <identity>{a} 81 81 <02|12> D5 00 82 82 <key>`, where the schema pair equals the field's pair and `key` is `81` for no key or `80 <key:u32le>`. The declaration ends the body or precedes the schema pair of the field that follows the selected field in the field body.

Read the declarations as a token walk that starts at the byte after the entity identity. At each token start, `8E <c:E8..EF> 84` opens a paged operand of `3 + (c − E7)` bytes. Every other token start is a declaration candidate, and the token then has one of these widths: the width of a schema pair that names a field of the paired object record; `5` for `32 <u32le>` and `80 <u32le>`; `9` for `E6 <f64le>`; `5 + length` for `E5 <length:u32le> <bytes[length]>`; `18` for `FE F6 <payload[16]>`; `2` for a paged atom `D1..E4 <low>`; and `1` for every other byte. A schema pair that names a field takes its pair width even when its first byte also begins one of the other tokens. The walk tests each candidate before it advances by that token's width, so a candidate that begins inside an earlier completed candidate is still tested. The declaration of a field is the unique token-aligned candidate that completes. A token or paged operand that extends past the end of the body leaves the body with no declaration, and so does a second completed candidate.

A `TolBloc` declaration has five scalars. Its first scalar and the entity type give the characteristic:

| Entity type | First scalar | Characteristic |
| --- | --- | --- |
| `CATTPSToleranceWithDRF` | `0` | angularity |
| `CATTPSToleranceWithDRF` | `3` | perpendicularity |
| `CATTPSToleranceWithDRF` | `6` | parallelism |
| `CATTPSToleranceWithDRF` | `9`, `11`, `12` | position |
| `CATTPSToleranceWithDRF` | `21`, `22` | surface profile |
| `CATTPSToleranceWithoutDRF` | `6` | flatness |
| `CATTPSToleranceWithoutDRF` | `16` | surface profile |

The `TolBloc` parameter group holds a `TolNumValue` magnitude and a `TolTabValue` tabulation. A parameter entity has lead `2`, a definition prefix of two lead bytes (`00`/`10` then `00`, `04`, `08`, or `0C`; or `01 04`; or `08 08`) and two selectors that name the value type (`LENGTH` for a magnitude, `String` for a tabulation or label) and the role, and a paired object frame `14 01 <class:compact> <owner:identity> 7C 0A 07 00 00 00 FE` whose owner is the tolerance entity. Its definition suffix ends with `03 <class:compact>` exactly once. When the declaration stores a key, the magnitude's definition suffix holds `80 <key:u32le> 80 <u32le> 81` or `80 <key:u32le> 80 <u32le> 80 <u32le>` immediately before that ending, exactly once.

A magnitude record suffix is `<atom>{3} <schema=LENGTH> <value> 81 <trailer>`, with `trailer` in `92`, `93`, `9B`, and `DB`. `E6 <bits:u64le>` is a finite length in millimetres. An unset magnitude, `E7`, is `1` mm, and the control `E8` is `0` mm. A tolerance whose magnitude has another value form, or a negative value, transfers without a magnitude. A tabulation has the value payload `FE` and the suffix `<atom>{3} <schema=String> <37 | 32 <entry:u32le>> 81 <trailer>`.

A `TolWiDRF` field selects the datum frame with a one-item reference group naming a `CATTPSReferenceFrame` entity. The frame's `FrameBloc` references are distinct `CATTPSDatum` entities in precedence order, and its parameter group is empty. Its declaration has one scalar fewer than the datum count. Scalar `i` relates datums `i` and `i+1`: `1` starts the next precedence and `2` places both in one common compartment. Each datum's `LabelBloc` has one parameter, a `Label` `String` entity whose suffix is `84 93 82 <schema=String> <label-entry> 81 <trailer>`. The label is the nonblank catalog entry.

A `TolWiDRF` declaration has four scalars. Scalar `1` is the number of leading frame datums that a secondary tolerance uses; `0` leaves the secondary values inactive. The `TolWiDRF` parameter group holds a `RefTolNumValue` magnitude and a `RefTolTabValue` tabulation with the productions above, and the secondary takes the characteristic of its owner. When the `TolWiDRF` declaration stores a key, one member of the field's reference or parameter group carries it: an inline entity whose body continues `EA <entity_id:u32le> 81 80 <key:u32le>`, or a parameter entity whose definition suffix holds the key production of the magnitude. Every entity member of the field must resolve before the carrier is known. The secondary value transfers in each case. Open item DI-28 records a key that zero or several distinct members carry, or a field with a member that fails to resolve.

A `TTRSBloc` field references the `CATMmrTTRS` roots of a tolerance or datum. Each root is a source shape aspect. Open item DI-28 records its face and edge relation.

#### 7.3.2 Compact record form and feature-tree membership

A nested `7C05` record is in the compact record form when its complete definition prefix is `<lead> <flags> <class> <second>`:

| Field | Offset | Values |
|---|---|---|
| `lead` | 0 | `00`, `01`, `08`, or `10` |
| `flags` | 1 | a combination of bits `04` and `08` |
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

A definition prefix that is not this compact form names its class by its first token. A first byte `34` through `33 + n`, for a catalog of `n` entries, selects zero-based ordinal `byte − 34`. A first token `32 <ordinal:u32le>` whose ordinal is `1` through `n` selects one-based ordinal `ordinal`. Another value selects no class. The bytes after that token are not a second field. A compact prefix is recognized first: a lead `00`, `01`, `08`, or `10` is not this token.

The class field names the record's class. The second field selects one entry of the same catalog:

| Class | Entry the second field selects |
|---|---|
| `HybridBody` | `HybridBody` |
| `MechanicalTool` | `MechanicalTool` |
| `GSMTool` | `Open_body` |
| `MechanicalPart` | the part's name |

Where the catalog entry selected by the second field differs from the class name, that entry is the record's stored name, and a transferred feature carries it.

Preserve the class tag or wide ordinal, the selected zero-based ordinal, and the selected entry and name. Each wide field is also a definition selector under the walk above, which resolves each stored ordinal as a zero-based entry. The compact class reading is a separate reading of the same bytes. `Open_body` and `Solid` also occur as compact class or subtype entries. A `7C07` value payload can store `MMAlias 37 <alias_selector>`, where both selectors follow the `7C0B` value-field selector encoding (`32 <zero_based_ordinal:u32le>` or compact `0x34..0x7F` byte minus `0x34`). For a body container (`MechanicalTool`, `HybridBody`, `GSMTool`, `Open_body`), `MMAlias` supplies the body name, falling back to a distinct subtype name or a `Solid` subtype name (`__CADM` suffix stripped when matching).

The paired `7C0A` payload of a part root, a body, a geometrical set, or a Boolean feature (`Add`, `Remove`, `Assemble`, `Intersect`) in the compact form is a run of tagged segments:

```text
payload := segment* FE+
segment := <field> value
field   := <tag> | 32 <ordinal:u32le>
value   := list | field-of | <entity>
list    := <count> 81 (<entity> <persistent-id>){count}
field-of := FD <entity> field
```

A field is a tag byte or a wide field, and it names a catalog entry under the field-form rule above. Every count, entity, and persistent identity is one integer token:

| Token | Bytes | Value |
|---|---|---|
| escaped | `80 <value:u32le>` | `value`; the token ends before the payload's final byte |
| compact atom | `81..D0` | `byte − 81` |
| paged atom | `D1..E4 <low>` | `(byte − D1)·256 + low` |

| Condition | Reading |
|---|---|
| all `count` pairs are present, and the list ends at the final `FE` run or at the start of a field | `list` |
| `FD`, one entity token, and one field, which end at the final `FE` run or at the start of a field | `field-of`: the field of the record that the entity selects |
| any other value | one `<entity>` token |
| bytes that start no field where a segment starts | the walk stops; the remaining bytes are unsegmented |
| the final `FE` run | the walk is complete |

Preserve each segment's field tag or wide ordinal, payload offset, selected entry and name, and value, and the payload offset where an incomplete walk stops. An entity token selects the same graph's unique paired entity and object record, and the compact class of that record is preserved with it. An identity that selects no paired record keeps its value and position. A persistent identity is preserved as stored.

| Class | Record |
|---|---|
| `MechanicalPart` | the part root |
| `MechanicalTool` | a body |
| `HybridBody` | the main body where the root's `MainTool` selects it; a body where its `_FtrList` lists a solid feature; otherwise a body, an ordered geometrical set, or a geometrical set |
| `GSMTool` | an ordered geometrical set or a geometrical set |

In a catalog that opens with `catalogManager` and stores no `MechanicalPart` entry, the part root is the one record whose complete segment walk has one `_FtrList` list, one `MainTool` entity, and one `_ReferencePlanes` list. Its class entry is the part's stored name.

A solid feature is a record of class `Pad`, `Pocket`, `Shaft`, `Groove`, `Hole`, `Rib`, `Slot`, `Stiffener`, `EdgeFillet`, `TritangentFillet`, `Chamfer`, `Draft`, `Shell`, `Thickness`, `ThickSurface`, `CloseSurface`, `SewSurface`, `Add`, `Remove`, `Assemble`, `Intersect`, `Split`, `RemoveFace`, `Thread`, or `Mirror`. Only a body holds a solid feature.

Each container's `_FtrList` segment lists its members in stored order. A member that is a container is a set nested in the set that lists it. A member list states containment and order.

| Stored `_FtrList` | Member list |
|---|---|
| one segment whose value is a list | the list's entities, in stored order |
| no segment, in a complete walk | empty |
| no segment before the walk stops, a single-token value, or a repeated segment | unread |

The part root's other segments are its remaining fields:

| Root field | Value | Selects |
|---|---|---|
| `CurrentFeature` | entity | the in-work object: a member of a body or set, or a body |
| `MainTool` | entity | the main body |
| `_ReferencePlanes` | list | the principal planes |

The root's other fields, such as `PartAlgoConfigs`, have the same segment form. The `_ReferencePlanes` list selects the same three `GSMPlane` records as the first three members of the root's `_FtrList`. A catalog that opens with `catalogManager` names its principal-plane records `xy-plane`, `yz-plane`, and `zx-plane`. Each of those classes states a plane feature.

A Boolean feature's `_FtrList` starts with the result record. The list can end after the result or carry a second member. When that member is a body, it is the Boolean's tool. `ToolList` lists the tool body independently of the result list. In the two-member form it can repeat the second member. The tool body stands outside the set member lists. A `Remove` can also store a record of class `Boolean` as the second member. A Boolean feature listed by a body targets that body.

A body can store `ResultOUT`. A `field-of` value selects the `ResultOUT` field of the member that produced the body's current solid. A token value selects a `Solid` record. Where the body stores no `ResultOUT`, the current solid is the result of the last member at the rollback that produces a solid: a solid feature, a pattern, a loft, a sheet-metal feature, a `Solid` record, or a `Manifold Solid` record. A member that neither adds material nor changes the body's material is not that result.

Each FBB population of `MainDataStream` lies in one representation span. The `BagRep` ancestor chain of that span names the design entity of the body that owns the population (§3.6). The transferred body of that population is the current result of that body. Where the ancestor chain names no body container, the first feature ancestor under the part owns the population, and the current state of that feature holds the transferred body.

The transferred solid of a part with one solid is the current solid of the main body when the scene tree does not name another body. Where the main body holds no solid and one other body has a producing result, that unique solid is the current solid of that body. A transferred solid whose name equals the name of one listed `Solid` or `Manifold Solid` member is the current solid of the body that lists that member. The decoder states one current state per joined body. An ordered body takes the state at its rollback. An unordered set takes the state at `After` of the producing member. A feature that owns a population takes the state at `After` of that feature (CADIR v11 §5.5). A transferred body that this rule does not join stays unproduced. The decoder clears `history.features-unread` only when every spanned body is held.

The compact class of a member names its feature kind. Each class below has the operation family of CADIR v11 §6:

| Family | Classes |
|---|---|
| `Sketch` | `PRTSketch`, `Sketch` |
| `Datum` | `Point`, `GSMPoint`, `GSMPointBetween`, `GSMPointCenter`, `GSMPointCoord`, `GSMPointOnCurve`, `GSMPointOnPlane`, `GSMPointOnSurface`, `GSMPlane`, `GSMPlane2Lines`, `GSMPlaneAngle`, `GSMPlaneBetween`, `GSMPlaneEquation`, `GSMPlaneNormal`, `GSMPlaneOffset`, `GSMPlaneOffsetPt`, `GSMPlaneTangent`, `xy-plane`, `yz-plane`, `zx-plane`, `AxisSystem` |
| `Extrude` | `Pad`, `Pocket`, `GSMExtrude` |
| `Revolve` | `Shaft`, `Groove` |
| `Sweep` | `Rib`, `Slot` |
| `Rib` | `Stiffener` |
| `Loft` | `GSMLoft` |
| `Fillet` | `EdgeFillet`, `TritangentFillet` |
| `Chamfer` | `Chamfer` |
| `Shell` | `Shell` |
| `Draft` | `Draft` |
| `Thicken` | `ThickSurface` |
| `Offset` | `GSMOffset`, `Thickness` |
| `Hole` | `Hole`, `CATSm_Hole3D` |
| `Thread` | `Thread` |
| `Pattern` | `RectPattern`, `CircPattern`, `UserPattern`, `Mirror` |
| `TemplateInstance` | `UdfFeature` |
| `Combine` | `Add`, `Remove`, `Assemble`, `Intersect` |
| `Split` | `Split`, `GSMSplit`, `GSMTrim` |
| `DeleteFaces` | `RemoveFace` |
| `Patch` | `GSMFill` |
| `Knit` | `GSMAssemble`, `CloseSurface` |
| `Graft` | `SewSurface` |
| `Extract` | `GSMExtract`, `GSMBoundary` |
| `Extend` | `GSMExtrapol` |
| `TransformBodies` | `GSMTranslate`, `GSMRotate`, `GSMSymmetry` |
| `Curve` | `Line`, `GSMLine`, `GSMLinePtDir`, `GSMLinePtPt`, `GSMAxisLine`, `GSMHelix`, `GSMSpiral`, `GSMIntersect`, `GSMProject`, `GSMCombine` |
| `SheetMetal` | `ShePart`, `PredefinedFlange`, `CATSmd_Stamp`, `CATSmCorner`, `CATSmCutOut`, `CATSmd_Extrusion`, `CATSmd_Wall`, `CATSmd_NewWallOnEdge`, `CATSm_ExtrudedHolePunch`, `CATSmd_BendExtremity` |

The class of a member whose payload is not read states its operation, with each operand the operation needs an unread selection, and the feature is marked `unstated` (CADIR v11 §5.10). These readings come from the class:

| Classes | Stated by the class |
|---|---|
| `Pad`, `Shaft`, `Rib`, `Stiffener` | the feature adds material: `Join`, or `NewBody` where it is the body's first material |
| `Pocket`, `Groove`, `Slot` | the feature removes material: `Cut` |
| `GSMExtrude` | a sheet that is a body of its own |
| `GSMOffset`, `GSMAssemble` | a body of its own |
| `Thickness` | an offset that moves the faces |
| `TritangentFillet` | a full round |
| `RemoveFace` | the neighbouring faces extend to close the gap |
| `CloseSurface` | planar caps close the surface |
| `Split`, `SewSurface` | the feature acts on the body that lists it |
| `Add`, `Remove`, `Assemble`, `Intersect` | the feature acts on the body that lists it, and absorbs its tool |
| `GSMTrim` | the elements trim each other |
| `GSMBoundary` | an extract of the surface's boundary |
| `GSMSpiral` | a helix of the spiral shape |

A solid feature is a body's first material where the body stores no `ListOfImports` segment, every listed member has its first placement in the body, and each earlier member is a sketch, a datum, a curve, a surface feature other than a loft, or a nested set. A loft counts as material: `GSMLoft` does not tell a solid from a surface. The file stores no Boolean for a solid feature, so a stated `NewBody` is inferred. The classes of the families `Sketch`, `Loft`, `Pattern`, `TemplateInstance`, and `TransformBodies`, and every `SheetMetal` class except `CATSmd_Wall`, store the form of the operation in their payload. Where that payload is not read the operation is unresolved in its family.

A design object that the decoder admits as a plane or a sketch states one native option, on the datum or on the sketch. `catia:parents` is an ordered selection of the earlier admitted features that its payload relations select, in relation order. A pick names the feature where the container orders it before the holder or is unordered. Elsewhere the pick's native name is the design object.

The root also lists records that hold no operation: `MechanicalPartProperties` (the part's properties), `TTRSSet` (its annotation set), `RelationSet` and `ParameterSet` (its relation and parameter sets), `String` (a parameter), `GSMWSupportSet` (its work-on-support set), and `StDynAnalysisRootNodeFeature` (its analysis root).

### 7.4 `7C0B` visualization value blocks

```text
value_block := 7C 0B <declared_len:u32le> <payload[declared_len-6]> FE 7C 02 ...
```

`declared_len` measures from the `7C0B` marker through the byte before the terminator. The complete block occupies `declared_len + 1` bytes. The trailing `FE` is followed immediately by the associated `7C02` source-schema catalog.

The value block begins at the exact end offset of its preceding `7C08` object graph and owns the immediately following catalog as its source schema. It stores visualization, color, display-offset, chirality, scale-context, and presentation schema values rather than feature parameters. The two frame boundaries identify both structural relations without scanning or name matching. A `7C0B` or `7C02` candidate contained by a complete value-block extent is value payload, not an independent block or catalog.

An inline `EB 01 R G B` value encodes an opaque RGB display color. An inline `EC 03 R G B A` value encodes an RGBA display color. These packets can style presentation objects independently of B-rep faces; their co-residence in a value block does not pair a base color with face overrides. Each eight-byte standard FBB face row stores that face's effective color as `marker[4] A B G R`; the leading byte of a color-bearing FBB marker can set bit 7 without changing its face-row role. The governing FBB population supplies effective colors in face order when its count equals the selected standard face population. When several standard face populations transfer, each source-closed FBB population supplies effective colors in that population's face order. The first population binds those colors to unscoped standard face identities. Each later population binds those colors to the matching `population-N` face identities. The assignment applies when every transferred population's face count equals its FBB row count. This assignment is independent of inline color packets. Without an `EB` value, an `EC` population joins those face colors when its count and RGBA sequence equal the FBB sequence. With one `EB` value, the packet population agrees when the multiset of FBB colors unequal to its opaque RGB color exactly equals the `EC` multiset. Packets that do not join the face population retain their source presentation targets and do not replace the effective FBB colors.

A `FeatureForColor` schema selection can carry `EC 03 R G B A`, followed by a `SelectingFeatureForColorUuid` selection with compact atom `1` and a UUID-shaped catalog entry with compact atom `12`. The UUID-shaped text is the entry name, not the selector's stored value. Neither atom assigns a B-rep face identity.

The payload is a serialized token stream. `32 <ordinal:u32le>` stores a source-schema selector candidate. An ordinal below the source schema's entry population selects that zero-based entry; an ordinal equal to the population is the absent-schema sentinel. A larger ordinal remains a fixed-width field without delimiting a schema-selected value. `87 E6 <bits:u64le>` stores one IEEE-754 binary64 value. `87 E7` and `87 E8` are zero-payload markers. `8E <code:E8..EF> 84 <bytes[code-E7]>` stores one through eight inline bytes. `80..D0` stores the unsigned atom `byte - 80`; `D1..E4 <low:u8>` stores `(byte - D1) * 256 + low + 1`. The longer assigned forms take precedence over atom recognition. Multi-byte token payloads are opaque to token recognition: marker-like bytes inside them do not start another token. Bytes outside these forms are single-byte literals, so tokenization preserves the complete payload without residual bytes.

Resolve every in-range selector to the exact entry in the block's source schema and preserve both the entry identity and its UTF-8 string value. An in-range selector begins one stored value; its complete encoded value is every following token before the next in-range selector, absent-schema sentinel, or end of the payload. Consecutive delimiting selectors give the first selector an empty encoded value. The selector's absolute marker offset is its persistent source identity; preserve its containing block, payload offset, and serialized order. Preserve the absent-schema sentinel as a selector without an entry link, name, or encoded value.

When a `7C0B` value block accompanies a `7C05` entity run, its payload stores one positional group per entity: `<count_plus_1:vb_int> (<key_selector> <value>){count_plus_1 - 1}`. Integer `vb_int` encodes `0x80 <u32le>`, `0x81..=0xD0` (`byte - 0x80`), or `0xD1..=0xE4 <low:u8>` (`(byte - 0xD1) * 256 + low + 1`). `key_selector` is `32 <zero_based_ordinal:u32le>` or compact `>= 0x34` (`byte - 0x34`). Value packets decode as `0x81`, `0x83..=0x86 <vb_int>`, `0x87 E6 <8B>`, `0x87 E7..=E9`, `0x8C|0x8F <selector>`, `0x8E <E8..EF> 84 <bytes[code-E7]>`, `0x8E EE <8B>`, `0x8E E5 <len:u32le> <bytes[len]>`, or `0xE5 <len:u32le> <bytes[len]>`.

An inline packet keyed by `VPGlobal` carries display visibility flags in byte 0: bit `0x01` marks an explicit show-attribute override, and bit `0x08` marks `NoShow` (hidden) when bit `0x01` is set.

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

- **`62xx` loop** has count byte `0x81+2e` at `+12`, followed by alternating tagged `u32le` lanes `A[0], Q[0], ..., A[e-1], Q[e-1], T`. The even lane satisfies `A[j] = T − g − j` for positive gap `g`; every `A[j]` is nonterminal. Each `Q[j]` is a backward record distance from the loop ordinal `L` to the physical-edge `5e1a` ordinal `E = L − Q[j]`. The trailer is `0x80+e`, one loop-class byte, `ceil(3e/8)` packed sense bytes, then `01`. Loop class `0x50` is inner (hole); `0x41`/`0xc1` is non-inner. The `0x50` count equals the hole count. The outer loop is first, followed by inner loops in ascending terminal-id order.
- A `5fxx` face record contains `10 01 00 00 00` at `+7`, count byte `0x80+n` at `+12`, `n` nonzero tagged `u32le` allocation values `[R0, R1, ..., Rm]` from `+13` at stride 5, and terminal control `03` or `05`. Terminal `05` means positive face orientation relative to the underlying surface; `03` means negative orientation. The outer loop must have class `41` for `05` and class `c1` for `03`. A mismatch invalidates the complete face-to-loop binding. It defines positive ordered loop terminals `T[j] = R0 - R[j+1]`. The complete face roster aligns positionally with the complete surface-support-run roster. Concatenate loops in face-record order and each loop's members in serialized order. For an owned `21xx` support occurrence with nonzero local slot `s` at `+12`, its first-lane loop member is `A = T - s`. `A` identifies a face-local support occurrence rather than a global `0638` identifier.
- Within one aligned face, every loop member binds to the unique owned `21xx` occurrence whose local slot is `T - A`. The member-to-support binding exists only when it is a bijection over the face's complete support run; a missing slot, repeated slot, repeated occurrence, or unused support leaves the complete face binding absent.
- **Coedge sense** is a packed 3-bit-per-coedge stream after the reference lane: code 7 = forward and code 2 = reversed relative to the stored edge direction. The `0638` `(1,2)` byte identifies the positional twin; the `62xx` stream stores orientation.
- A `2569` side-pair header supplies base columns `[B0, B1]`. Its two following `0638` records carry side numbers `1` and `2` and store the allocation pair `(B0 + side, B1 + side)`. This pair identifies an oriented use in the `2569`/`0638` topology namespace and does not directly address a `21xx` support or `05xx` vertex item.
- A `5e1a` edge-stride record contains the fixed tagged-one prefix `10 01 00 00 00` at `+7`, five nonzero tagged `u32le` allocation values `[T,X,Y,T−1,T−2]` at `+12,+17,+22,+27,+32`, and terminal byte `21` at `+37`. At physical-edge ordinal `E`, the backward distance `T` selects header ordinal `H = E − T`. The fourth and fifth distances select its side-one and side-two `0638` records at `U1 = H + 1` and `U2 = H + 2`. `X` and `Y` select persistent `5d06` vertex owners at `V1 = E − X` and `V2 = E − Y`. A `2569` header contains `10 01 00 00 00` at `+7`, count byte `82` at `+12`, and its base columns `[B0,B1]` as tagged `u32le` values at `+13,+18`. Each immediately following `0638` record contains the same tagged-one prefix at `+7`, count byte `83` at `+12`, its side number at `+13`, and two nonzero tagged allocation values at `+18,+23`.
- The face-local support occurrence for side one is the unique loop member whose `E = L − Q` and `A − Q = T + B0`. Side two uses `A − Q = T + B1`. These joins must cover the complete support roster, with one occurrence per use and two uses per physical edge.
- Vertex-incidence families `050b`, `0510`, and `0515` contain the tagged-one prefix at `+7`, count bytes `82`, `83`, and `84` at `+12`, and respectively two, three, and four nonzero tagged allocation values from `+13` at stride 5. Each incidence is immediately followed by an 18-byte `5d06` vertex-owner record containing tagged-one values at `+7` and `+12` and terminal byte zero at `+17`. At incidence ordinal `I`, each stored distance `D` selects use ordinal `U = I − D`. Its vertex owner has ordinal `V = I + 1`. This owner must also equal `E − X` for side one or `E − Y` for side two. Equivalently, `D = T − R − side − 1`, with `R = X` or `Y`. Each use occurs in exactly one incidence lane. Side one selects raw lifted endpoint zero; side two selects raw lifted endpoint one. All lifted endpoint contributions to one owner agree within `2e-3` mm. The incidence binds the owner only when this complete production closes.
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

Framing `E5 0D 03 <cls> <sub> <payload_size_u16le> 00 00 <record_id_u32le> <payload>`, stride `payload_size + 13`, from the preamble or the strongest FINJPL walk. A class-`0xc8` plane and a class-`0x96`, `0x97`, `0xa0`, or `0xaa` pcurve also use kind `0x13` with that stride and the same payload as the kind-`0x03` record of that class. Every other `E5 0D 13` frame and every `E5 0D 83` frame is not a geometry record. Reference tokens: hi-bit byte `b`→`b−0x80`; `08 <lo>`→lo; `10 <hi>`→hi<<8; `18 <lo><hi>`→u16le; `38 <b0><b1><b2>`→u24le. The five references of a class-`0xff` edge also admit `30 <u16le>`→u16le<<8.

Classes: `0x01` body, `0x00` advanced face, `0x08` datum/template face, `0x09` edge loop, `0x0d` reference bundle, `0x0e` parameter-bound, `0x96`/`0x97` UV line/circle pcurve, `0xa0` complex/spline pcurve, `0xaa` NURBS pcurve, `0xc0`/`0xbf`/`0xc1` boundary/intersection curve support, `0xc8`/`0xc9`/`0xca`/`0xcb`/`0xcc` plane/cylinder/cone/sphere/torus carrier, `0xd4` referenced NURBS surface, `0xd8` rolling-ball jet carrier, `0xe7` tensor-product NURBS carrier, `0xf1`/`0xf4` surface wrapper, `0xf4` referenced analytic surface, `0xfe` vertex, `0xff` trimmed edge-use.

A class-`0xf1` surface wrapper payload is `85` and five restricted-reference tokens followed by a 28-byte tail `kind:u16le flag:u16le scalar:f64le sense0:i16le sense1:i16le extra:f64le mark0:i16le mark1:i16le`. Token width sets the payload length. The first reference names the underlying surface. Kind `1` selects a class-`0xc9` cylinder, kind `2` a class-`0xcc` torus, and kind `3` a class-`0xcb` sphere. The scalar is that carrier's radius: the cylinder radius, the torus minor radius, or the sphere radius. The second and third references name the two bounding surfaces. The fourth and fifth references name the pcurves. Those pcurves store the class-`0xf1` record id and evaluate on the underlying surface. The result-body walk uses the first reference only when the kind selects that reference's class. Kind `4` is not a result-body join. A kind that does not select the first reference's class is not a result-body join. A standard freeform face tag that equals the class-`0x00` face id therefore has an exact carrier join when that first reference names an admitted E5 surface class. An unsupported underlying class does not acquire analytic geometry through this wrapper.

A class-`0xd4` record is one restricted reference and no further bytes. That reference names a class-`0xe7` surface. The record stores no offset. A result face whose surface is a class-`0xd4` record does not resolve (E5-14).

A class-`0xf4` record with lead `85`, five restricted references, and a 9-byte tail uses its first reference when that reference resolves to a class-`0xc8` or class-`0xca` carrier. A one-reference class-`0xf4` record is not this carrier. A result face that uses the five-reference form reports `geometry.e5-referenced-carrier`.

A class-`0xcb` record of length 153 is a sphere. Its payload is `80 center:f64le[3] axis_u:f64le[3] axis_v:f64le[3] axis_w:f64le[3] radius:f64le azimuth:f64le[2] latitude:f64le[2] construction_radius:f64le chart_origin:f64le`. The three axes are radius-scaled, mutually orthogonal, and right-handed: the cross product of the first and the second equals the third times the radius. The azimuth pair and the latitude pair are strictly increasing. The construction radius agrees with the radius. The chart origin agrees with `radius * ((azimuth_0 + azimuth_1) * 0.5 - π)`. The third axis is the pole and the first axis is the reference. The neutral chart scale is `1/radius` on both axes. A class-`0xcb` record whose length is not 153 is unread (E5-13).

A face or result-loop pcurve whose surface reference names no record does not resolve, and the result body stays unclosed. A pcurve that is not on a result-body loop is not required to name an admitted surface. A face, its loops, and its pcurves that name a wrapper resolving to a carrier share that carrier's identity. The result-body graph reads a loop, p-curve, edge-use, parameter bound, or curve support only when a face of the selected result body reaches that record through its loop members or through a curve-support reference chain. A record outside that closure does not have to match its production. A reached record that does not match its production leaves the result body unclosed. A result graph that parses and does not transfer emits no body, and its vertex roster is not a wire.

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

The tail is `parameter_min:f64le parameter_max:f64le 0:f64le radius:f64le radius:f64le sense:i32le 0:f64le radius:f64le 01 00 00`. The parameter limits equal the first and last knots. The two zero fields are binary zero. The three radius fields are finite and positive and agree within storage tolerance, and `sense` is `+1` or `−1`. Each position row has equal positive distances from its centre to both limiting points, its angle equals the angle between those radius vectors, and its radius agrees with the tail radius. The decoder retains the tail sense as native carrier data. The neutral carrier is `RollingBallJet` with the stored angle channel; the face wrapper and face orientation remain the identity relation for the owning face.

For a standard freeform face admitted through the face → class-`0xf1` wrapper → carrier join, the face orientation flag is tied to the D8 tail sense: `forward` is true exactly when `sense == -1`, and false exactly when `sense == +1`. The relation validates the owning-face orientation; it does not swap the stored limiting points or negate the stored opening angle. A contradictory pair is not an admitted D8 carrier join.

The neutral D8 parameterization is `(t,s)`, where `t` is the native spine parameter and `s` is the arc fraction in `[0,1]`. On a knot span `[k_i,k_{i+1}]`, each of the ten stored channels is the quintic Hermite interpolant fixed by its value, first derivative, and second derivative at both span ends. Let `C(t)`, `A(t)`, `B(t)`, and `α(t)` be the interpolated centre, first limiting point, second limiting point, and opening angle, and let `r` be the stored radius. Define `e₁=(A(t)-C(t))/r` and let `e₂` be the unit component of `B(t)-C(t)` orthogonal to `e₁`. The model-space point is `C(t) + r (cos(s α(t)) e₁ + sin(s α(t)) e₂)`. This evaluator retains the stored parameter domain and fixed-radius construction; it does not replace the jet with a fitted endpoint chord.

E5 `05 08 01` coordinate rows occupy an unframed contiguous run outside the declared extents of `e5 0d 03` records. The governing run is the unique run whose row count equals the distinct endpoint-vertex population referenced by the transferred edge uses. A matching byte sequence inside a framed record payload is payload data, and multiple matching runs leave the coordinate binding unresolved. A run of a different length does not compete with that unique run. When no governing run exists, an occurrence pcurve whose surface is a class-`0xc8` plane lifts through that plane's stored chart. Endpoints produced by that lift do not refit the chart. When a bound names an occurrence pcurve, that entry is the occurrence parameter at that edge end, including a value outside the pcurve's stored native range. An occurrence whose parameter bound does not name its pcurve takes each unnamed end from a vertex already fixed by a named bound, or from the stored vertex of that end when a governing run exists. A component with no fixed vertex leaves the binding unresolved.

An E5 face component is closed when every used edge has exactly two uses. A body containing only closed components is solid, one containing only open manifold components is sheet, and one mixing closed and open components or containing a non-manifold edge is general.

**Topology:** a class-`0x01` body references one class-`0x08` root whose counted face roster names the body's class-`0x00` faces. A stream stores one class-`0x01` body for each feature stage. The result body is the unique body whose face roster is the longest, and the decoder transfers that body. Stage rosters other than the result stay in the source records. When two class-`0x01` bodies have face rosters of equal maximum length, the decoder reports `topology.e5-stage-tie` and withholds a result body (E5-12). The root uses either the compact form `<counted_ref>* <sign_marker:u8> <sign:i16le>{count+2}`, where `sign_marker=0x80+count` and `count≤127`, or the widened form `08 <count:u8> <reference_token>{count} 08 <count:u8> <sign:i16le>{count+2}`, where every widened-roster reference token represents a `u16` face identity. The sign lane is `H_root, R_face[0..count], S_root`: one leading word, one word per face in roster order, and one final word. Each sign is `−1` or `+1`. The rooted orientation production has `H_root=+1` and `S_root=−1`. Faces in one body connected through a shared `0xff` edge-use identity form one region and shell; disconnected face components remain separate regions and shells of that body. A face is `<0x81 + loop_count> <surface_ref> <loop_ref>* <F_face:i16le>`, where `F_face` is `−1` or `+1`: loop location is structural (`loop_count==1` simply bounded, `>1` = 1 outer + `loop_count−1` holes; `Σ(loop_count−1)` = part hole count). A loop is `<0x81 + 2*edge_count> (pcurve_ref edge_use_ref)* surface_ref`. A loop can instead be `<0x80 + 2*edge_count> (pcurve_ref edge_use_ref)*` and omit the surface reference; that loop uses the face's surface reference. An edge-use (`0xff`) is `85 <curve_support_ref> <start_vertex> <end_vertex> <param_start> <param_end> <allocation_terminal:u8>`; the `0x85` lead counts the five object references. Exactly one allocation token closes the record. The token uses the allocation namespace, separately from those object identities. Its addressing form and value are `01→BackwardDistance(0)`, `02→Selector2(0)`, `21→BackwardDistance(8)`, `22→Selector2(8)`, `25→BackwardDistance(9)`, `29→BackwardDistance(10)`, and `2a→Selector2(10)`. Equal-valued forms remain distinct. The terminal does not assign endpoint direction, loop role, or edge-use orientation. `param_start` and `param_end` select class-`0x0e` bound records. Each bound pairs its counted representation refs positionally with 12-byte `(parameter:f64le, code:u32le)` entries: the local parameter occupies bytes `0..8` and the arc-number bits occupy bytes `8..12`. The reference-count lead is `0x80+n`. The following count is the byte `0x80+n`, or a `u32le` equal to `n` when its first byte is below `0x80`. The record ends on the last pair. The tuple represents a curve-local `CATCrvParam`; its arc number belongs to the named representation, so two representations of one endpoint can use different arc numbers. For the admitted `0xa0` jet and `0xaa` NURBS productions, `code` is the one-based distinct knot span and `parameter` is local to that span: `t = knots[code−1] + parameter`. Expanded NURBS knot repetitions do not add arcs. The code must select an existing adjacent distinct knot pair and the local scalar must lie in that span's width. A nonzero first knot is added even for code `1`. The `0x96` line and `0x97` circle productions use arc `1` with their stored scalar coordinate. The 32-bit word stores the arc-number bits; other curve arc decompositions can begin at a different or negative arc number and require their own conversion. A separately stored current curve limit does not replace the selected arc domain. When a bound names the loop's occurrence pcurve, the unique entry for that pcurve gives the resolved parameter at that edge end. That parameter is the occurrence coordinate on the named pcurve. The stored native range is the curve domain and can be wider or narrower than the occurrence interval. One pcurve record can bound several loop occurrences, and each occurrence keeps its own bound interval. The emitted pcurve keeps a domain that covers every occurrence of that record. Each coedge stores that occurrence interval. Its span sign relative to the evaluated occurrence range fixes occurrence parameter direction. A bound that does not name the occurrence leaves that direction unresolved and does not reject the result body. When a governing coordinate-row run exists, an unnamed occurrence binds when each mapped vertex lies on the occurrence curve within f32 precision. An entry that names a reached pcurve still uses that pcurve's arc rule: an unknown arc, a repeated entry, or an out-of-span value leaves the result body unclosed. An entry that names the edge's curve support is not a pcurve parameter. The loop's pcurve is the face occurrence curve. The edge's `0xc0`/`0xbf`/`0xc1` support separately references its boundary or intersection construction views; those record identities need not equal the occurrence pcurve identity. **Vertex ref → index** is sorted-ref-rank. The binding is valid only when each edge endpoint identity closes against decoded bytes: evaluating the paired occurrence pcurve at the occurrence interval through its referenced surface, or evaluating an explicit 3D curve carrier, yields the two mapped `05 08 01` coordinates within f32 precision. When no governing coordinate-row run exists, a named bound end lifts that occurrence at the bound parameter and assigns the mapped vertex. An unnamed end takes a vertex already fixed by a named bound when the native endpoints of that occurrence meet the fixed vertex. All candidates for each vertex reference agree within `2e-3` mm; disagreement leaves the vertex binding unresolved.

**E5 orientation** is `absolute_sense = g_loop × chain_i`. `chain_i` is `+1` for traversal from the stored edge start to its end and `−1` for the reverse traversal. The canonical closed chain follows the fixed cyclic member list; a two-edge digon's canonical gauge traverses the first serialized edge forward. The exact loop trailer is `<0x80+edge_count:u8> <h0:i16le> <loop_role:i16le> <-1:i16le> (A_i:i16le M_i:i16le B_i:i16le){edge_count} <0:i16le>`. A trailer 73 bytes longer stores `<3:i16le>` in place of the terminal zero and does not use the 73-byte suffix for orientation. A loop that omits its surface reference stores this sign prefix through `B_i` and omits the terminal word. Its three-word header precedes the member triplets. `h0` and `loop_role` are `−1` or `+1`; `loop_role=+1` denotes an outer boundary and `−1` an inner boundary. Member words are signed ternary values. `A_i × chain_i` must give one identical nonzero value `q_loop` for every member. A rooted loop has `g_loop = q_loop × F_face × R_face × S_root`, with the owning face's root word at sign-lane index `face_position+1`. Applying `g_loop=−1` reverses cyclic member order and toggles every traversal sense. An edge with exactly two loop occurrences imposes `g_A × g_B = −chain_A × chain_B`; contradictory relations have no absolute orientation. Boundary and non-manifold edges impose no pair equation. The loop-local `q_loop` is separate from its owning body's traversal gauge. An unanchored parity component has no absolute sign.

For a two-member plane-cap digon, the face-local relation is `q_loop = F_face × loop_role × arc_branch`. Both occurrence p-curves must have the same nonzero signed native-UV winding in the canonical relative chain. Each member's winding is its native winding multiplied by its resolved occurrence parameter direction and `chain_i`. For a degree-5 `0xa0` jet, native winding is the sign of `cross2(P(t0)−center, P′(t0))`. The class-`0x97` circle production with codes `(1,1)` has positive native winding for increasing arc-length parameter. The paired `0x0e` bounds identify occurrence directions only when each endpoint names the occurrence p-curve exactly once. A missing or repeated occurrence entry leaves that relation unresolved. An unknown arc on a reached pcurve entry leaves the result body unclosed. The body-context gauge remains `g_loop = q_loop × F_face × R_face × S_root`.

A transferred plane face takes its sense from the signed area of its oriented line and circle boundaries in the plane chart. A transferred cylinder, cone, sphere, or torus face takes its sense from the signed area of its oriented occurrence pcurves in the carrier chart. Periodic chart coordinates unwrap to the nearest period along the loop. An outer loop with positive signed area and an inner loop with negative signed area give a forward face; the opposite winding gives a reversed face. The loops of one face give one sense. A zero signed area, a loop that wraps a periodic coordinate, or disagreeing loops leave the result body untransferred.

**E5 surface carriers** use these byte layouts: a masked plane `0xc8` payload is `74+8k` B, an unmasked plane `0xc8` payload is 121 B, cylinder/circle `0xc9` is 129 B or 137 B, cone `0xca` is 185 B, sphere `0xcb` is 153 B, and torus `0xcc` is 201 B. A masked plane stores prefix `0x80` at payload `+0`, its origin at record `+14` (payload `+1`), and a zero-mask at payload `+25`. Cleared bits `0..5` store `ux,uy,uz,vx,vy,vz` as `f64le` values and a set bit elides a zero component; bits 6 and 7 are clear. The stored components are followed by markers `(1.0, 1.0)` and four natural UV bounds, and those six trailing `f64le` values occupy the final 48 payload bytes. The 121-byte payload stores the same prefix, origin, six axis components, two markers, and four bounds with no mask byte. A stored chart is admitted when both axes are unit, their dot product is within `1e-9` of zero, and both markers are exactly `1.0`. **Edge curve descriptors** evaluate pcurves on their carriers: cylinder isoparametric curves yield circles or lines, torus isoparametric curves yield circles, and cone isoparametric curves yield circles. A non-intersection `0xc0` support with one analytic line pcurve lifts to that exact 3D line or circle; a plane `0x97` pcurve lifts to the corresponding plane-frame circle. A non-isoparametric pcurve on a nonplanar carrier remains the exact parametric surface-curve construction `C(t)=S(p(t))`; no endpoint chord or fitted cache replaces it. Lifted edges use the endpoint-ordered distance or canonical increasing angular interval. Torus and cone boundary UV pcurves are co-parameterized to the 3D edge angle parameter. The `0xa0` UV jet encodes a degree-5 C2 curve; a square Hermite solve recovers its exact control net. On a plane carrier, the affine plane frame maps that UV control net and unchanged knots, weights, and parameter interval to the exact 3D edge curve.

E5 `0x96` p-curves store `<surface_ref>` and then either six f64 values `origin_u, origin_v, dir_u, dir_v, param_lo, param_hi` or eight f64 values `origin_u, origin_v, sentinel, dir_u, dir_v, param_lo, param_hi, marker`. The sentinel is the bytes `cd f8 ce fe cd f8 ce fe`. The marker is the f64 value 1. The line uses the six finite coefficients. E5 `0x97` p-curves store `<surface_ref>, center_u, center_v, <code0:u32>, <code1:u32>, radius, param_lo, param_hi` and then either `tail0, tail1` or one marker f64 whose value is 1. Their native UV circle is converted to a rational quadratic arc before the owning carrier's independent U/V chart scales transform every control point; unequal scales therefore produce an exact neutral-chart ellipse, not a circle with a rescaled scalar radius. Cylinder U is arc length (`u=U_native/radius`); torus U and V are arc lengths (`u=U_native/major_radius`, `v=V_native/minor_radius`). Sphere U and V are arc lengths (`u=U_native/radius`, `v=V_native/radius`). A cone carrier stores `u_scale:f64` at record `+158` and `v_scale:f64` at `+166`; its neutral chart is `u=U_native/u_scale`, `v=V_native*cos(half_angle)/v_scale`. `0xc0` is a boundary support with one pcurve, or a two-pcurve intersection support. `0xc1` is a two-pcurve intersection support. A two-reference class-`0xbf` record uses the class-`0xc0` productions, including the header-range rule. A one-reference class-`0xbf` record is not a curve support. Edge type follows `0xff -> 0xc0/0xbf/0xc1 -> pcurve -> carrier`. The first support reference is the reference facet; the second is the co-facet. A reference can name another support record. Following its first reference preserves the reference facet's parameterization. The useful reference interval does not replace a pcurve's full current domain.

Curve supports use `counted_refs 81 mode:u8 00 reference_lo:f64le reference_hi:f64le tail` or `counted_refs 01 00 00 00 mode:u8 00 reference_lo:f64le reference_hi:f64le tail`. Both headers store the same mode byte and the same zero separator. Class `0xc0` with one reference uses mode `0`. Class `0xc0` with two references, and a two-reference class-`0xbf` record, use mode `1`, `3`, or `5`. Class `0xc1` has two references and mode `3` or `5`. Limits are finite and strictly ordered. The record ends at the tail's terminal word.

Mode `1` has this 36-byte tail after the header range. Both stored intervals increase. Fit tolerance repeats map accuracy bit for bit. Scale and offset are omitted; they are the increasing affine map of the co-facet limits onto the header range. The useful reference interval is the header range.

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

Its equation is `q_reference = scale*q_co + offset`. Scale is finite and nonzero; negative scale reverses parameter direction. The equation maps the co-facet limits to the direction-ordered reference limits. Binary64 endpoint arithmetic permits 32 ULPs of the largest multiplication term, offset or reference endpoint. On a class-`0xc0` record, and on a two-reference class-`0xbf` record, the stored active-limit pair need not repeat the header range. The useful reference interval remains the header range, and the affine map is checked against that range.

Mode `5` has the variable tail `accuracy:f64le co_lo:f64le co_hi:f64le (80+n):u8 reference_sample:f64le{n} co_sample:f64le{n} active_reference_lo:f64le active_reference_hi:f64le fit_tolerance:f64le 0:u32le`, of length `53+16*n`. Count `n` is in `2..=127`. The two arrays are separate contiguous lanes. Equal array indices identify corresponding parameters. Each lane is finite and strictly monotone, independently increasing or decreasing. Every site lies within its facet limits, allowing 32 ULPs of the largest site or limit. The direction-ordered outer co-facet sites are bit-exact copies of the useful co-facet limits. Reference sites need not be bit-exact interval endpoints.

The mode-5 prefix ends at the sample count; its fixed size is 25 bytes.

| Mode-5 prefix offset | Type | Field |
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

E5 `0xaa` p-curves use `81 <surface_ref> 0:u16le <degree:u32le> 0:u32le 0:u32le <knot_count:u32le> 0:u32le <knot:f64le>{knot_count} <multiplicity:u32le>{knot_count} <uv_control:f64le,f64le>{control_count} <tail:37 bytes>`. The knot values are finite and strictly increasing; multiplicities are positive; the expanded knot count is `Σ multiplicity`, and `control_count = Σ multiplicity − degree − 1`. The p-curve is nonperiodic, has no weight lane, and the expanded knots define its complete underlying domain. Its 37-byte current-limit program defines the active native range.

A class-`0xc8` plane stores its origin, a unit orthogonal in-plane frame, and its natural UV bounds. The frame is the zero-mask or 121-byte axis pair. Parallel axes from adjacent cylinder, cone, or torus carriers are the plane-normal constraint for rank-one boundary charts; the relevant shared `0xc1` support contains a circumferential `0x96` pcurve. Classify an `0x96` line as constant-V when `|dir_v|/max(|dir_u|,|dir_v|) ≤ 1e-8` and the normalized U component is nonzero, or as constant-U under the swapped condition. This scale-normalized test admits finite serialization noise in the nominally constant component; endpoint and surface-midpoint agreement still gates the lifted circle or line.

An E5 `0xe7` surface carrier begins with `80`, then stores one U axis and one V axis. Each axis is `<degree:u32le> 0:u32le 0:u32le <distinct_knot_count:u32le> 0:u32le <knot:f64le>{count} <multiplicity:u32le>{count}`. The knot values are finite and strictly increasing; multiplicities are positive; `control_count = Σ multiplicity − degree − 1` for each axis. The axis control counts form a tensor product. The axis header is followed by `mode:u16le`, where `0` stores `3×f64le` polynomial control points and `1` stores the same points followed by one finite, nonzero `f64le` weight per control point. The complete carrier ends with a 148-byte current-limit program. The expanded knot vectors, control counts, control points, and optional weights define a nonperiodic `NurbsSurface`; the carrier uses neutral UV scale `[1,1]`.

The E5 `0xaa` current-limit program has the following fields. A one-based arc selects two adjacent distinct knots, and `t_original = K[arc−1] + local`. The active parameter is `t_active = coefficient*t_original + shift`. Both limits are finite, lie inside their selected arcs, and are ordered. The identity parameterization is `coefficient=1, shift=0`; extrapolation control `0` disables extrapolation. Current limits can inset the complete knot domain.

| Offset | Type | Field |
| ---: | --- | --- |
| `+0` | `u16le` | lower arc number |
| `+2` | `u16le` | upper arc number |
| `+4` | `f64le` | lower arc-local parameter |
| `+12` | `f64le` | upper arc-local parameter |
| `+20` | `f64le` | original-to-active coefficient |
| `+28` | `f64le` | original-to-active shift |
| `+36` | `u8` | extrapolation control |

The E5 `0xe7` current-limit program uses the same local-to-global equation in each distinct-knot direction. Its affine charts are `u_active=coefficient_u*u_original+shift_u` and `v_active=coefficient_v*v_original+shift_v`. The identity, disabled branch has coefficients `1`, shifts `0`, and zero extrapolation flags, continuation scalars and suffix controls. The complete-domain production selects patches `(1,k_u−1,1,k_v−1)`, with zero lower locals and upper locals equal to the last distinct-knot gaps. The extrapolation lanes are state fields.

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
| `+142` | `6×u8` | extrapolation suffix controls |

The plane chart is `P-O = U*u_axis + V*v_axis`. A stored class-`0xc8` frame supplies `u_axis` and `v_axis` when the occurrence-pcurve endpoints do not determine one orthonormal frame. When they do, that solved frame is the chart: a full-rank endpoint set solves both axes by least squares and must produce one orthonormal frame within `2e-3` mm, and a rank-one diameter set determines its represented in-plane axis while the known plane normal supplies the perpendicular axis. Simultaneous reversal of both in-plane axes, for either the stored or the solved pair, is fixed by requiring the first nonzero component of `u_axis` to be positive; both native-to-neutral UV scales are then `-1`.

Plane `0x97` circle pcurves use arc-length parameters, normalized to angle by `t_neutral=t_native/radius`; they transfer as exact piecewise rational quadratic arcs. `0xa0` pcurves store degree-5 position/first-derivative/second-derivative jets at distinct knot sites. Each UV component and both derivative orders scale by the owning carrier's native-to-neutral chart factor. Each adjacent site pair defines one exact quintic Bézier span from the two endpoint jets. The neutral NURBS uses sixfold span boundaries, preserving every quintic span and its native parameterization without fitting. A plane carrier additionally maps the complete UV control net affinely into the exact 3D edge curve.

E5 carrier frames use f64 fields. A class-`0xc9` cylinder payload is 129 bytes or 137 bytes. Both lengths store `80 origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] radius:f64le u_range:f64le[2] v_range:f64le[2] mark_u:f64le mark_v:f64le`. The 137-byte payload appends `trailing:f64le`. `frame_u` and `frame_v` are orthogonal unit vectors, and the axis is `frame_u × frame_v`. The radius is finite and positive. `u_range` and `v_range` are strictly increasing. U is arc length, so the neutral chart scale is `1/radius`. The decoder reads the origin, the two frame rows, and the radius. `0xca` stores origin, `frame_u`, `frame_v`, axis, angle, reference radius, UV bounds, and the native-U scale at `+158`. Its reference radius is finite and positive, and its half-angle lies strictly between zero and π/2. `0xcc` stores origin, `frame_u`, `frame_v`, axis, major radius, minor radius, and UV bounds. Both radii are finite and positive.

An E5 `0xa0` UV jet is a nonperiodic degree-5 C2 B-spline p-curve. Its knot-site position, first derivative, and second derivative determine the B-spline poles through a square Hermite system. Duplicating each interior knot yields the local quintic Bezier controls.

The E5 root `0x08` sign tape is `H_root, R_face{face_count}, S_root`. `R_face[j]` occupies word `j+1`. The meaning of `H_root` at higher topology levels and the orientation equations for other root endpoint-sign productions remain unassigned. A fitted plane chart's oriented boundary area has positive projection onto its face normal for an outer loop and negative projection for an inner loop; all loops on one face give the same normal direction.

A class-`0xc1` intersection can pair a six-scalar `0x96` line on a cylinder, cone, or torus with a degree-5 `0xa0` jet on a plane. The line is `(U(q),V(q)) = (OU,OV) + q*(DU,DV)` over its stored ordered range. When the line is constant-V, its carrier supplies the circle section and its ordered angle map is `theta(q) = sU*(OU + DU*q)`: `sU=1/radius` for `0xc9`, `sU=1/ca_u_scale` for `0xca`, and `sU=1/major_radius` for `0xcc`. The cone scale is stored at record `+158`; the physical section radius does not replace it. The support range and its `0x0e` bounds for the support and line agree with the line's stored range. Offset, slope sign, and endpoint order are retained. The carrier lift at the interval midpoint selects the physical circle branch, including antipodal endpoints.

The paired plane jet approximates the circle section with its own quintic parameterization. Its span-local bounds resolve against its knot sites; that native parameter is not an exact affine circle-angle parameter. The jet's polynomial locus and the analytic circle are distinct representations. The explicit support relation binds them; no scalar in the jet selects the analytic branch.

---

## 10. FBB-only partial-spine variant

A nested-`V5_CFV2` file with a valid FBB face group and `05 08 01` vertices whose post-FBB edge tables and trim packets use one common selected handle width `W∈{1,2,3}` across **two** edge tables (`kind=0x01` then `kind=0x02`). Widths 1 and 3 use delimiter `10 24 04 ff ff 00 00 00`. A width-2 delimiter is `10 F4 04 ff ff 00 00 00`, where the high nibble `F` is a nonzero family discriminator other than `2`; both delimiters carry the same discriminator. The table walk selects the width/delimiter pair that lands exactly on both delimiters and the counted vertex table.

```text
edge_table := 01 <kind∈{0x01,0x02}> count(row_count) edge_row{row_count}
edge_row   := 02 count(arity) <arity × handle:u(8W)be>
post_fbb   := edge_table(kind=0x01) delimiter edge_table(kind=0x02) delimiter vertex_table
```

The two tables end at the vertex table. Their combined row count equals the `0x60` curve-support count. The selected width preserves record boundaries. The concatenation binds in row order to the `0x60` table: where `0x60_row[i]` is a line, `FBB edge_row[i].arity == 2`. The table split carries no line-versus-curve meaning. The bound `0x60` row provides edge kind, adjacent faces, circle center, and radius. Surface intersection resolves endpoints between analytic faces.

Each FBB-only edge-row handle is a same-width trim-mesh boundary-vertex handle. Each row matches a contiguous forward or reversed recovered trim-boundary run, and its analytic curve comes from the positionally bound `0x60` row. A row with `n` handles covers `n−1` trim segments. If a row is unmatched during boundary recovery, the same `n−1` span remains fixed while the row is assigned to an uncovered run; only its start, direction, and face placement remain unresolved. Endpoint-port to logical-vertex collapse remains separate.

### 10.1 Route precedence

For an FBB-bearing nested body, a complete standard edge/vertex walk selects the standard route. Otherwise a complete two-table FBB-only walk establishes a provisional route. A partial spine also establishes that provisional route when its scoped standard-delimiter count is zero and its coordinate-row population is positive. A coherent independently bounded E5 stream then selects E5; otherwise the provisional route is FBB-only. An incomplete delimiter-bearing spine or a vertexless spine leaves the family unresolved. With no FBB-bearing body, coherent E5 can select its route directly. Selection applies to the container's governing logical stream.

The delimiter high nibble identifies a consistent table-delimiter family. Geometry route selection uses the complete structural relations above and the independently bounded E5 witness from §3.3.

When a route refuses records and states no model, the decode continues with the next route, and after the last route with the metadata fallback. Each refused record has one give-up (§13). The metadata fallback keeps the payload as one retained record and gives up no other record.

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

These productions describe subordinate boundaries under independently selected E5 ownership. The strict two-table width/delimiter grammar continues to govern FBB-only route admission. E5 geometry belongs to its selected preamble or FINJPL bound. Its complete record inventory includes every declared-size `E5 0D 03` frame in that bound, including frames outside the longest coherent route witness, and every `E5 0D 13` frame of class `0xc8`, `0x96`, `0x97`, `0xa0`, or `0xaa`. A class-`0xc8` frame with kind `0x13` is a plane carrier and uses the class-`0xc8` plane payload. A kind-`0x13` pcurve frame uses the same payload as the kind-`0x03` record of its class. The route witness still counts only kind-`0x03` frames. At an exact frame end, every other complete `E5 0D 13` frame and every `E5 0D 83` frame has the same `payload_size+13` boundary; its payload remains inside that frame. Geometry inventory and route-witness searches resume at its declared end.

---

## 11. Float-packed inner-no-FBB variant

A nested-`V5_CFV2` file without a standard FBB spine uses the object-stream `b5 03` grammar (§6.6) for topology. The nested directory catalogues `MainDataStream`, `SurfacicReps`, and `SceneGraph`. Its `SurfacicReps` stream can also contain analytic records and 47-byte freeform face cores in local rosters followed by `0x60` support rows. The fixed-length grammar in §5.8 closes each analytic record. A complete analytic or freeform record at the next expected position takes precedence over a `0x60` byte in its tag. The following support row closes the local roster. Surface-kind markers alone do not identify faces, loops, or edges.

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

- **On-carrier incidence tolerance is 1e-3 mm.** Endpoint-by-surface-intersection binding uses `on(P,surf)` := signed distance ≤ 1e-3 mm (§5.6); circle/arc vertex matching uses `|dist(v,c) − r| ≤ 1e-3` (§5.6); per-coordinate cylinder rim/axis identity gates and the plane/cylinder/torus/cone/sphere on-carrier gates (§5.7) run at the same order. Standard plane surfaces prefer a parallel consolidated journal plane (`cos >= 0.999` with sign matched to the trim-packet normal). When strict 1e-3 mm incidence yields fewer than two candidates on an edge whose incident faces carry bounds, bounded endpoint recovery checks `1.5e-2` mm (`RELAXED_STANDARD_SURFACE_POINT_TOLERANCE`) inside face bounds and reports `catia/topology.surface-membership-tolerance-relaxed`; if incident-face filtering empties all candidate pairs on a `b2 03 5e`-evidenced edge, retaining that single native endpoint pair without on-face verification reports `catia/topology.native-endpoint-pair-on-face-unverified`. Coplanar `0x60` circle-circle intersection snaps (up to `2.0e-4` mm for f32 rounding or `2.5e-2` mm for shallow tangency cusps) mark `position` derived and report `catia/geometry.planar-circle-vertex-refined`. Post-attachment revolution wire winding repair synchronizes overlapping two-edge complementary cap partners, rebuilds coplanar planar circle pcurves as derived geometry, and reports `catia/geometry.revolution-winding-pcurves-dropped` for any non-planar pcurve uses removed after an arc flip.
- **Normalized-relation checks are exact (f64 bit-equality)** where the source is f64: the surface-of-revolution angular relations (`angular_lo/scale == 0.5`, `(angular_hi−angular_lo)/scale == 2π`; §5.15) and the `SurfacicReps` bounding-sphere containment `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` (§3.5) hold to bit-equality, not within a tolerance band.
- **Consolidated revolution chart and closed-shell solid promotion.** The consolidated `b2 03 2d` revolution carrier preserves its stored angular bounds `[ang_lo, ang_hi]` in its V knot vector while revolving the profile over `(ang_hi − ang_lo) / angular_scale`, and maps native linear angular pcurve coordinates onto each rational-quadratic NURBS arc segment via the exact half-tangent reparameterization when lifting 3D curves or attaching face pcurves. Closed manifold owned-patch shells with positive enclosed volume above `1e-3 mm³` promote to `BodyKind::Solid` while retaining inferred face-sense annotations (`topology.owned-patch-sense-inferred`), reporting `catia/topology.closed-shell-solid-inferred` for the OS-04 volume assumption without `complete_exact` suppression, and withholding `complete_exact` when any selected sheet group remains unresolved.

## 13. Partial decode

These records are the parts of a partial decode (CADIR §3.3). The part kind names the record in the loss of its give-up. The offset of a part is its offset in the file image. The offset of an `fbb-face-row` part is its offset in the logical `MainDataStream+SurfacicReps` stream (§3.4), which the loss names `catia:MainDataStream+SurfacicReps`.

| Part kind | Record | Framing |
| --- | --- | --- |
| `a5-nurbs-curve` | One `a5/a6/a7 13 16` NURBS curve (§6.4) | The A-family record (§6) |
| `a5-nurbs-surface` | One `a5 03 34` freeform surface (§6.1) | The A-family record (§6) |
| `a8-nurbs-surface` | One `a8 <flag> 34` frame in a record pool (§6.6) | The frame. A frame in a logical source of several extents has the offset of its first byte in the extent that holds that byte |
| `b2-nurbs-curve` | One `b2/b3/b4 03 16` rational NURBS curve (§6.4) | The B-family record (§6) |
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

A geometry-depth decode, which the STEP, IGES, and Rhino writers request, reads the same native records as a design-depth decode and transfers the same neutral model. It stores in `native.catia` only the records that a `native_ref` of the model names, for example the `7C0B` value block (§7.4) of a display-color binding. A decode note gives the number of stored records and the number of records that the decode read. The losses that count native records state them as records that the CATIA source holds.
