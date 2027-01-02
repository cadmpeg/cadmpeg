<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks `.vwx` binary document specification

A Vectorworks `.vwx` file is a binary document composed of three contiguous regions:

1. A fixed-length big-endian outer header.
2. A little-endian length-prefixed document header record.
3. A body stream of 32-bit or 64-bit little-endian length-prefixed records, stored raw or as a sequence of Snappy-compressed blocks.

## 1. Outer header

Modern Vectorworks documents begin with a 148-byte (`0x94`) big-endian outer header. Earlier Vectorworks 12.5 documents use an 84-byte (`0x54`) outer header that shares bytes `0x00..0x46` and ends before offsets `0x54`, `0x62`, and `0x90`.

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 4 | `u32` BE | Document header record length in bytes (`doc_len`, nonzero). |
| `0x04` | 4 | `u32` BE | Reserved zero (`0`). |
| `0x08` | 4 | `u32` BE | Outer header length in bytes (`0x00000094` = 148; `0x00000054` = 84). |
| `0x0c` | 2 | `[u8; 2]` | Fixed tag `0x00 0x20`. |
| `0x0e` | 18 | ASCII NUL-terminated | Version banner string starting with `VectorWorks ` or `VW`. |
| `0x20` | 14 | ASCII NUL-terminated | License/serial prefix string (omitted from decoded metadata and dialect declarations). |
| `0x34` | 4 | `u32` BE | Internal format version integer (for example, `146` through `232`). |
| `0x38` | 2 | `u16` BE | Body endianness and flags (`0x0100` for little-endian body; `0x0000` for big-endian). |
| `0x3a` | 12 | `[u8; 12]` | Fixed ASCII marker `VectorWorks\0`. |
| `0x54` | 4 | `u32` BE | Declared total file length in bytes (148-byte header only). |
| `0x62` | 18 | ASCII NUL-terminated | Optional build identifier string of the form `BUILD: <number>` (148-byte header only). |
| `0x90` | 2 | `u16` BE | Body compression flag: `0` = raw uncompressed body, `1` = Snappy-framed block stream (148-byte header only). |

### Detection signature

A byte stream matches `vwx:document` when all of the following hold:

- Length is at least `hdr_len` bytes (`0x94` or `0x54`).
- `doc_len` at `0x00` is nonzero, the `u32` BE at `0x04` is `0`, `hdr_len` at `0x08` is `0x94` or `0x54`, and bytes `0x0c..0x0e` equal `0x00 0x20`.
- The NUL-terminated ASCII banner at `0x0e..0x20` begins with `VW` or `VectorWorks `.
- Bytes `0x3a..0x46` equal `VectorWorks\0`.

A stored UTF-16LE string with an unpaired surrogate keeps U+FFFD in its place, and `vwx/text.replaced` reports it.

`vwx/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Document header record

The document header record spans `[hdr_len, hdr_len + doc_len)`. In 148-byte header documents, its first 4 bytes store `doc_len` again as a little-endian `u32`. A mismatch between the outer header `doc_len` and this little-endian length prefix, or between the declared file length at `0x54` and the actual input length, is noncanonical.

Verified document header lengths shift internal offsets relative to the `0x9e0`-byte baseline (UTF-16LE strings, versions `195` through `232`):

| Document header length | Format versions | Shift |
| --- | --- | --- |
| `0x9c0` | `195` | `-12` bytes |
| `0x9d4` | `199` | `-12` bytes |
| `0x9dc` | `203` | `-4` bytes |
| `0x9e0` | `210` through `232` | `0` bytes |

Legacy document headers (versions `146` through `186`) store Pascal strings (1-byte length prefix followed by ASCII/system-codepage bytes):

| Document header length | Format versions | Primary name | Secondary name |
| --- | --- | --- | --- |
| `0x858`, `0x874` | `146`, `153`, `162` | `0xf2` | `0x624` |
| `0x880` | `176` | `0xfe` | `0x630` |
| `0x8a8` | `182`, `186` | `0x116` | `0x658` |

In legacy document headers, the angle unit `u16` LE lies at `primary_name - 0x1c`, primary `units_per_inch` `f64` LE at `primary_name - 0x1a`, secondary `units_per_inch` `f64` LE at `secondary_name - 0x1a`, and printable page fields at `primary_upi - 0x22` (columns `u16`), `-0x20` (rows `u16`), `-0x1c` (width `f64` inches), and `-0x14` (height `f64` inches).

All offsets below apply to UTF-16LE document headers (`195` through `232`), before applying the shift for `doc_len`:

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0xf6` | 2 | `u16` LE | Printable page columns. |
| `0xf8` | 2 | `u16` LE | Printable page rows. |
| `0xfc` | 8 | `f64` LE | Printable page width in inches. |
| `0x104` | 8 | `f64` LE | Printable page height in inches. |
| `0x116` | 2 | `u16` LE | Angle unit (`0` degrees, `1` radians, `2` gradians). |
| `0x118` | 8 | `f64` LE | Primary length units per inch. |
| `0x120` | 8 | `f64` LE | Primary area units per square inch. |
| `0x128` | 8 | `f64` LE | Primary volume units per cubic inch. |
| `0x130` | 2 | `u16` LE | Primary display format (`0` decimal, `1` fractional, `2` decimal feet/inches, `3` fractional feet/inches). |
| `0x132` | `0x2a` | UTF-16LE | Primary length unit name (NUL-terminated). |
| `0x15c` | `0x12` | UTF-16LE | Primary length unit mark (NUL-terminated). |
| `0x1d0` | 4 | `u32` LE | Primary display precision. |
| `0x1d4` | 2 | `u16` LE | Primary unit formatting flags. |
| `0x1d6` | 2 | `u16` LE | Primary dimension precision. |
| `0x1e4` | `0x2a` | UTF-16LE | Primary area unit name (NUL-terminated). |
| `0x20e` | `0x1a` | UTF-16LE | Primary area unit mark (NUL-terminated). |
| `0x228` | 2 | `u16` LE | Primary area precision. |
| `0x22c` | `0x2a` | UTF-16LE | Primary volume unit name (NUL-terminated). |
| `0x256` | `0x1a` | UTF-16LE | Primary volume unit mark (NUL-terminated). |
| `0x270` | 2 | `u16` LE | Primary volume precision. |
| `0x882` | 8 | `f64` LE | User origin Y coordinate in millimetres. |
| `0x88a` | 8 | `f64` LE | User origin X coordinate in millimetres. |

The secondary unit system repeats the primary unit layout (`0x118` through `0x272`) at a stride of `+0x5c6` bytes. Legacy Pascal strings in format versions `146` through `186` carry no codepage field; bytes `>= 0x80` that decode strictly under Shift-JIS to ASCII and Japanese Kana, CJK, or fullwidth characters are decoded as Shift-JIS, while other non-ASCII sequences stay Latin-1 and report `vwx:record.fields-incomplete`. Scene coordinates remain right-handed Z-up millimetres regardless of display units.

## 3. Body stream

The body stream spans `[hdr_len + doc_len, EOF)`.

### 3.1 Compression framing

- When the compression flag at `0x90` is `0`, the bytes from `hdr_len + doc_len` to EOF are the unpacked record stream directly.
- When the compression flag at `0x90` is `1`, the bytes from `hdr_len + doc_len` to EOF consist of contiguous framed blocks running to EOF with zero trailing bytes:
  - `compressed_len`: `u32` LE nonzero byte length of the block payload.
  - `payload`: `compressed_len` bytes forming one raw Snappy block stream (base-128 varint uncompressed length followed by literal and copy elements; the declared uncompressed length cannot exceed the maximum output possible from `compressed_len` under raw Snappy encoding).

### 3.2 Record framing and header

The unpacked body stream is a sequence of contiguous little-endian length-prefixed records running to EOF with zero remaining bytes:

- Format versions `146`, `153`, `162`, and `176` use a `u32` LE length prefix, 32-bit addresses, and a 40-byte (`0x28`) header without a UUID (`+0x00` `u32` len, `+0x04` `u32` marker, `+0x08` `u32` optional address, `+0x0d` `u8` type, `+0x0e` `u32` ref_num, `+0x13` `u8` flags, `+0x14` `u32` class_num, `+0x18` `u16` class_attr_flags, `+0x1a` `u32` parent_addr, `+0x1e` `u16` kind).
- Format versions `182` and `186` use a `u64` LE length prefix, 64-bit addresses, and a 56-byte (`0x38`) header without a UUID (offsets `0x00..0x38` below).
- Format versions `195` and `199` use a `u64` LE length prefix and a 72-byte (`0x48`) header (offsets `0x00..0x48` below).
- Format versions `200` through `232` use a `u64` LE length prefix and an 80-byte (`0x50`) header with 8 trailing reserved zero bytes at `0x48..0x50`. Format versions `200` through `202` are unverified and emit `vwx:layout.unsupported` when read with this layout.

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 8 | `u64` LE | Total record length in bytes, including this field. |
| `0x08` | 8 | `u64` LE | Record header marker value. |
| `0x10` | 8 | `u64` LE | Optional object address or zero. |
| `0x19` | 1 | `u8` | Record type number. |
| `0x1a` | 4 | `u32` LE | Object reference number (`0` when unnamed or unreferenced). |
| `0x1f` | 1 | `u8` | Record flags byte. |
| `0x20` | 4 | `u32` LE | Class reference number. |
| `0x24` | 2 | `u16` LE | By-class attribute flags. |
| `0x26` | 8 | `u64` LE | Memory address of the parent object at save time. |
| `0x2e` | 2 | `u16` LE | Record storage kind tag. |
| `0x38` | 16 | `[u8; 16]` | Object UUID (zero when unset). |

### 3.3 Record tree rule

Records appear in depth-first pre-order. The parent address at `0x26` encodes tree structure against an open stack of ancestor frames initialized with the first record's parent address as the document root:

- A parent address present on the open stack unwinds the stack to that frame and attaches the record as a child of that frame.
- A nonzero parent address absent from the open stack opens a new child frame under the immediately preceding record.
- A zero parent address attaches the record to the active frame without pushing onto the stack.
- A type `0` record (`header_len + 8` bytes total) terminates the children of its enclosing container, or the document root at EOF.
- When a type `0` record carries a nonzero `u64` LE value at offset `0x10`, an immediately following type `76` user-data record whose parent address matches the enclosing type `11` group record's tail auxiliary pointer (immediately before the unset `-f64::MAX` 3D bounding-box sentinel at payload `+0x48` in versions `195` through `203` or `+0x4c` in versions `210` through `232`) attaches to that group without pushing a stack frame.

## 4. Document tables

Payload offsets below are measured from the start of the record payload (`header_len`).

- **Reference table (type `33`):** `u32` LE count at `+0x00`, followed by fixed-width slots from `+0x04`:
  - Format version `146`: `count + 1` 4-byte slots `(u32 LE address)`.
  - Format versions `153`, `162`, and `176`: `count + 1` 8-byte slots `(u32 LE address, u32 LE extra)`.
  - Format versions `182`, `186`, `195`, and `199`: `count + 1` 12-byte slots `(u64 LE address, u32 LE extra)`.
  - Format versions `200` through `232`: `count` 12-byte slots `(u64 LE address, u32 LE extra)`.
- **Name list (type `55`):**
  - Format version `146`: `u32` LE `count` at `+0x00`, followed from `+0x48` by `count` fixed 68-byte slots `(u32 LE ref_num, Pascal Str63)`.
  - Format versions `153` through `186`: `u32` LE `count` at `+0x08`, followed from `+0x50` by `count` fixed 68-byte slots `(u32 LE ref_num, Pascal Str63)`.
  - Format versions `195` and `199`: `u32` LE `count` at `+0x08`, followed by `count + 1` entries in split arrays (`count + 1` 12-byte structs `(u32 LE ref_num, u32 LE reserved0, u32 LE reserved1)` at `+0x0c`, then `count + 1` `(u32 LE byte_len, UTF-16LE[byte_len])` strings).
  - Format versions `200` through `232`: `u32` LE `count` at `+0x08`, followed from `+0x0c` by `count` interleaved entries `(u32 LE ref_num, u32 LE byte_len, UTF-16LE[byte_len])`.
- **Classes (type `94`):** fixed payload sizes by version:
  - Format versions `146`, `153`, `162`: 68-byte payload (`+0x00` flags, `+0x04` fill palette `u16`, `+0x06` pen palette `u16`, `+0x0a` pen `i8`, `+0x0b` line weight `u8`, `+0x0c` fill `u8`; version `146` visibility `i16` LE at `+0x42`).
  - Format versions `176`, `182`, `186`: 72-byte (`176`) or 76-byte (`182`, `186`) payload (`+0x00` flags, `+0x04` fill palette `u16`, `+0x06` pen palette `u16`, `+0x0a` pen `i32`, `+0x0e` line weight `u8`, `+0x10` fill `i32`).
  - Format versions `195` through `232`: 108-byte payload (same attribute offsets as `176` through `186`, plus `+0x15` `u8` fill opacity percent, `+0x16` `u8` pen opacity percent, `+0x4e..+0x66` six `u32` LE texture reference numbers, and `+0x66` `u8` visibility: `0` visible, `2` greyed, `0xff` invisible).
  - Class names resolve by `ref_num` in the name list.
- **Layers (type `31`):** payload offsets depend on format version:

| Field | `146` | `153`, `162` | `176` | `182`, `186` | `195`, `199`, `203` | `210`–`220` | `223` | `228`–`232` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Name | Str63 `+0x6c` | Str63 `+0x6c` | Str63 `+0x74` | Str63 `+0x7c` | UTF-16 `+0x23e` | UTF-16 `+0x242` | UTF-16 `+0x254` | UTF-16 `+0x252` |
| Visibility (`i16` LE) | `+0xac` | `+0xac` | `+0xb4` | `+0xbc` | `+0x84` | `+0x88` | `+0x88` | `+0x88` |
| Layer scale (`f64` LE) | `+0xcc` | `+0xcc` | `+0xd4` | `+0xdc` | `+0xa4` | `+0xa8` | `+0xa8` | `+0xa8` |
| Elevation mm (`f64` LE) | `+0x1d0` | — | — | — | `+0x1a8` | `+0x1ac` | `+0x1be` | `+0x1be` |
| Default delta Z mm (`f64` LE) | — | — | — | — | `+0x1ba` | `+0x1be` | `+0x1d0` | `+0x1ce` |
| Layer type (`u8`: `1` design, `2` sheet) | `+0x206` | `+0x206` | `+0x20e` | `+0x216` | `+0x1e8` | `+0x1ec` | `+0x1fe` | `+0x1fc` |

- **User data (type `76`):** payloads beginning with `TDMD` contain a 16-byte header (`"TDMD"`, `u16` LE version, 4-byte key stored in reverse byte order, `u16` LE field count, `u32` LE body size), followed by a field directory of `(u16 LE field_number, u32 LE offset)` entries relative to the start of the body and typed field payloads `(u16 LE kind, u32 LE count, bytes)`. Other user-data records begin with a 4-byte tag.
- **Colour palette (`TDMD:DCDN`):** document-level `TDMD` record with logical key `DCDN`. Field `1` holds the `u32` LE count in use. Fields `2`, `3`, `4`, and `5` hold cyan, magenta, yellow, and black channels as `f32` LE arrays in `[0, 1]`. Conversion to sRGB uses `(1 - ink) * (1 - black)`. Palette contents vary per document.

## 5. Scene structure, textures, and record attributes

### 5.1 Common drawn-object header

Payload offsets below are measured from the start of the record payload (`header_len`, which is `0x48` for format versions `195` and `199` and `0x50` for `200` through `232`). Drawn-object payloads begin with a `0x18`-byte attribute header (`i32` LE pen style at `+0x00`, `u16` LE line weight at `+0x04`, four `u16` LE palette indices at `+0x06..+0x0e` with fill at `+0x08` and pen at `+0x0a`, fill and pen opacity percent bytes at `+0x0e..+0x10`, padding at `+0x10..+0x14`, and `i32` LE fill style at `+0x14`), followed at `+0x18` by a `0x20`-byte 2D plan bounding box `(top, left, bottom, right)` = `(maxY, minX, minY, maxX)` as four `f64` LE values in millimetres. Empty containers store sentinel extrema (`±f64::MAX`) and are rejected unless finite with `right > left`, `top > bottom`, and magnitude below `1e100`.

Format versions `210` through `232` insert 4 bytes immediately after the plan box (`extra = 4`, payload-relative `ab_rel = 0x3c`, record-relative `ab = 0x8c`); format versions `182` through `203` omit them (`extra = 0`, `ab_rel = 0x38`, `ab = 0x80` in `195`–`199` or `0x88` in `203`). Letting `d = (header_len + 0x38 + extra) - 0x8c`, record header byte `0x24` holds by-class flags (`0x10` pen colour, `0x40` fill colour, `0x80` fill) and byte `0x25` holds opacity by-class flags (`0x01` fill opacity, `0x02` pen opacity). All 2D point pairs are stored `(y, x)` as `f64` LE in millimetres.

### 5.2 Structure, appearances, and attached records
- **Object descriptions (`CSED`, type `76`):** forward ASCII tag `b"CSED"`, `u32` LE byte length at payload `+0x14`, followed by a BOM-prefixed UTF-16LE string.
- **Symbol definitions (type `16`), folders (type `92`), and instances (type `15`):** folders under the symbol list store slash-joined definition paths. Each symbol instance stores its definition `ref_num` at record `0x8e + d`, a 12-`f64` LE row-vector transform `(row0, row1, row2, offset)` at `0x96 + d`, and a 3-`f64` LE local axis scale `(sx, sy, sz)` at `0x100 + d`. Vectorworks rows transpose into column-vector columns scaled by `(sx, sy, sz)`, preserving negative-determinant mirroring.
- **Groups (type `11`), plug-in objects (type `86`), walls (type `68`), slabs and roof faces (type `71`), and roofs (type `83`):** groups carrying child user-data tags `b"gchw"`, `b"ggcw"`, or `b"cotq"` are wall-cut and wall-component helper containers and are omitted from product structure; under walls (type `68`), child groups carrying `TDMD:TDcc` (component/cap display helpers) are also omitted. Container traversal is iterative and registers each parent-to-child occurrence edge before descending so indirect symbol cycles through groups or plug-in objects are rejected with `vwx:product.cycle` (and work-budget exhaustion during cycle checks reports `vwx:body.scan-capped`, never a cycle). Plug-in objects store a texture `ref_num` at record `0xec + d`, nine axis `f64` LE values at `0xf0 + d`, and three translation `f64` LE values at `0x138 + d`; their name comes from the last child type `48` record's format name.
- **Textures (type `97`), texture assignments (`TDMD:rwtt`), and images (type `119`):** texture records carry shader child type `48` records (`NNAMaxon Plain Color`, `NNAMaxon Plain Transparency`, `NNAMaxon Image Color`). Shader RGB channels above `255` represent 16-bit values (`0..65535`) and scale by `65535`. `NNAMaxon Image Color` stores child bitmap containers (type `93`) holding type `119` image records with reversed format tag `b" gnp"` (PNG) or `b"gepj"` (JPEG) at payload `+0x48` and image bytes at payload `+0x9a` (or `+0xaa` when payload `+0x98..+0x9a` equals `0xffff` and the magic signature follows the 16-byte header). Trailing padding after PNG `IEND` or JPEG EOI (within 16 bytes) is trimmed by the single shared `type 119` reader. `TDMD:rwtt` stores part IDs in field `1` and signed `i32` texture references in field `3` (part `3` denotes overall assignment; zero and negative values are sentinels). A transparency record value outside `0..1` reads as opaque, and the stored value stays on the appearance; the loss for the unverified record states how many did so. A class opacity byte above `100` reads as opaque and reports `vwx:appearance.opacity-unread`.
- **Record formats (type `47`) and attached records (type `48`):** type `47` payloads start with a `u16` LE field count at `+0x00` and `u16` LE flags at `+0x02`, followed by 136-byte entries from `+0x10`: `(u16 LE field_kind, u16 LE field_offset, 4B reserved, UTF-16LE name[128])`. Field widths are: `1` byte (`27`), `2` bytes (`2`, `28`), `4` bytes (`1`, `16`, `23`–`26`, `29`, `30`), `8` bytes (`4`, `8`, `9`, `14`, `18`, `19` as `(u32 len, u32 offset)` UTF-16LE descriptors), and `10` bytes (`3`, `7`, `10`, `11`, `20`–`22` carrying an `f64` LE value). Type `48` payloads begin with `u32` LE format `ref_num` and a `u16` LE value at `+0x04`. In format versions `203` through `232`, that `u16` is the byte skip before the fixed record body (`fixed_start = 6 + skip`). In format versions `195` and `199`, `fixed_start = 6`; records use either the 8-byte UTF-16LE layout or a sequential legacy layout with 4-byte `(u16 len, u16 offset)` single-byte string descriptors (platform-dependent encoding for bytes `>= 0x80`) and an optional trailing `0x00` even-alignment byte. Format names prefixed with `NNA_Ifc`, `NNA_TIfc`, `NNA_4Ifc`, or `NNA_Pset_` pair `prm{n}_name` with `prm{n}_value`. `Title Block Project Data` also populates document-level project attributes.
- **Document user data (type `76`):** root records tagged `b"feRG"` carry a BOM-prefixed `"WKT"` label followed by a BOM-prefixed CRS WKT string (`PROJCS[...]`, `GEOGCS[...]`, `PROJCRS[...]`, or `GEOGCRS[...]`). Under the class/list root record (type `57`), `b"LTLL"` user-data containers hold `b"PTLL"` children carrying a BOM-prefixed UTF-16LE level type name at `+0x14`, and `b"LTLS"` containers hold `b"TLTS"` children carrying a BOM-prefixed UTF-16LE template name at `+0x14`, followed by `u32(8)`, an `f64` LE elevation offset, and a BOM-prefixed UTF-16LE level type name.

## 6. 2D shapes and modelling steps

Payload offsets below use `ab_rel` and `(y, x)` point pairs from §5.1.

### 6.1 2D shape records

- **Line (type `2`):** length `0x3c`; endpoints `(y1, x1, y2, x2)` at `+0x18`, followed by a 4-byte tail.
- **2D locus (type `17`):** length `0x28`; position `(y, x)` at `+0x18`.
- **Rectangle (type `3`):** length `ab_rel + 0x30`; `origin (y, x)` at `ab_rel`, direction vector `(y, x)` at `ab_rel + 0x10` (normalized before use), signed width at `ab_rel + 0x20`, signed height at `ab_rel + 0x28`. The local Y axis equals `(-ux_y, ux_x)` for the normalized direction `(ux_x, ux_y)`.
- **Oval (type `4`):** length `ab_rel + 0x30`; same local frame as rectangle, encoding the inscribed circle or ellipse. Its stored plan box matches the enclosing rotated rectangle.
- **Rounded rectangle (type `13`):** length `ab_rel + 0x40`; same local frame as rectangle, followed by corner height diameter (along Y) at `ab_rel + 0x30` and corner width diameter (along X) at `ab_rel + 0x38`.
- **Polygon (type `5`):** length `ab_rel + 4 + 16 * count`; flags byte at `ab_rel`, closed byte at `ab_rel + 1` (`0` open, `1` closed; values above `1` on two-vertex records decode open with `vwx:shape.unverified`), `u16` LE vertex count at `ab_rel + 2`, and `count` `(y, x)` pairs from `ab_rel + 4`.
- **Arc (type `6`):** length `ab_rel + 0x46`; 4-byte tag at `ab_rel`, `start (y, x)` at `ab_rel + 4`, `end (y, x)` at `ab_rel + 0x14`, `center (y, x)` at `ab_rel + 0x24`, `angle_deg` at `ab_rel + 0x34`, `sweep_deg` at `ab_rel + 0x3c`, and a 2-byte tail at `ab_rel + 0x44`. Counterclockwise angles from `+X` are `start = 90 - (angle_deg + sweep_deg)` and `end = 90 - angle_deg` for positive `sweep_deg` (negative partial `sweep_deg` reports `vwx:shape.unverified`). Full circles carry `|sweep_deg| == 360`.
- **Polyline (type `21`):** length `ab_rel + 4 + 36 * count`; header bytes at `ab_rel..ab_rel + 2`, `u16` LE vertex count at `ab_rel + 2`, and 36-byte vertices from `ab_rel + 4` storing `(y, x)` at `+0x00`, `u32` LE flags at `+0x10` (bit `0x80` = outgoing side visible; bit `0x40` reports `vwx:shape.unverified`; `(flags >> 8) & 0xff` = vertex kind), radius or `aux_y` at `+0x14`, and `aux_x` at `+0x1c`. Closure requires at least three vertices and final vertex flag `0x80`; `ab_rel + 1` bit `0` without final `0x80` and two-vertex records with final `0x80` stay open and report `vwx:shape.unverified`:
  - Kind `0`: corner vertex (ignore trailing radius value, including non-finite values).
  - Kind `1`: quadratic Bezier curve with control point at the vertex.
  - Kind `2`: quadratic B-spline curve with control point stored at `(aux_x, aux_y)`.
  - Kind `3`: circular arc fillet corner with radius at `+0x14` (or maximum fitting radius when zero); when followed by a curve vertex whose anchor lies past the tangent exit, a straight segment bridges the gap.
  - Kind `4`: circular arc passing through `(prev_anchor, vertex, next_anchor)`; collinear fallbacks emit a straight line segment between the two anchors.
  - Bytes `+0x14..+0x24` carry meaningful floating-point values only for vertex kind `2` (`aux_y`, `aux_x`) and kind `3` (`radius`); other kinds may contain unused padding bytes (including `NaN`).
  - Child type `21` records represent interior holes of the parent polyline.

### 6.2 Modelling steps

- **Extrude (type `24`):** length `ab_rel + 0xb8`; child pointer pair at `ab_rel`, local 3D box `(maxX, maxY, maxZ, minX, minY, minZ)` at `ab_rel + 0x10`, 12 `f64` LE orthonormal frame `(x_axis, y_axis, z_axis, origin)` at `ab_rel + 0x40`, bottom offset at `ab_rel + 0xa4`, and top offset at `ab_rel + 0xac`. Profile children reside inside the record; child type `114` caches store geometry in local coordinates.
- **Multiple extrude (type `38`):** length `ab_rel + 0xb8`; identical field layout to extrude, holding multiple profile children. Section `0` sits at `bot` and the final section sits at `top` along the frame Z axis; more than two sections are spaced linearly with `vwx:step.unverified`.
- **Profile points grid (type `42`):** format version `195` stores `ppr` and `rings` (`u16` LE each) at `+0x1c` with 24-byte 3D points from `+0x20`; format versions `203` through `232` add `u16` LE `total` at `+0x20` with points from `+0x22`.
- **Sweep (type `34`):** length `ab_rel + 0xd8`; shares the extrude layout through `ab_rel + 0xb0`, followed by `pitch` at `ab_rel + 0xb4`, `step_deg` at `ab_rel + 0xbc`, `start_deg` at `ab_rel + 0xc4`, and `arc_deg` at `ab_rel + 0xcc`. A child 2D locus (type `17`) defines the revolution axis X coordinate when present; otherwise the minimum analytic X coordinate across profile and hole segments is used. Mirrored frames, helical sweeps, and pure revolutions with nonzero `start_deg` report `vwx:step.unverified`.
- **CSG solid (type `84`):** minimum length `ab_rel + 0xf6`, with opcode byte at `ab_rel + 0xf1`: `0x01` union, `0x02` intersection, `0x03` subtraction (first geometry operand is target, remaining operands are tools; unreadable or non-step geometry operands keep native placeholder picks so positions do not shift), `0x11` blend/fillet (length `ab_rel + 0x140`, scalar at `ab_rel + 0x126`), `0x13` shell (length `ab_rel + 0x144` with thickness at `ab_rel + 0x126`, or `ab_rel + 0x102` with a 12-byte zero tail), and `0x1a` generic stored solid. Child type `114` caches store geometry in parent coordinates.
- **Roof (type `83`), roof face (type `71`), and plug-in objects (type `86`):** `Tapered Extrude` and `Slab` plug-in objects link via child type `48` record-format references to type `47` format definitions whose name in the name list equals `"Tapered Extrude"` or `"Slab"` exactly.
- **Associative links (type `110`):** payload length `0x28`; stores bidirectional endpoint links (`kind = 1` dimension/vertex attachments, `kind = 14..16` wall joins) keyed by partner `ref_num` at `+0x04`.

## 7. Document preview, sheets, viewports, annotations, and resources

Payload offsets below are measured from the start of the record payload (`header_len`), sharing the plan bounding box rules from §5.1.

### 7.1 Document preview (`TDMD:dprv`)

A top-level type `76` user-data record with logical key `dprv` stores field `0` as a `u32` LE flag (`1`), a 4-byte reversed format tag (`gepj` for JPEG, ` gnp` for PNG), and the raw image bytes (with optional trailing zero padding after JPEG EOI or PNG `IEND`). The decoder embeds it as `vwx:document:asset#preview`.

### 7.2 Sheet layers (type `31`) and viewports (type `122`)

Sheet layers (`layer_type == 2`) project to CADIR `DrawingDefinition::Sheet` records carrying name, visibility, and `vwx:sheet_title` / `vwx:sheet_level` / `vwx:bbox_mm` source settings. `Sheet::size` is omitted because child print records (type `112`) store printer paper dimensions rather than sheet bounds.

Viewports (type `122`) project to `DrawingDefinition::View` records placed on their owning sheet layer:

| Field (payload-relative) | `195`, `199`, `203` | `210`–`217` | `220` | `223` | `228`–`232` |
| --- | --- | --- | --- | --- | --- |
| Sheet placement matrix (`[f64; 9]`) | `+0x38` | `+0x3c` | `+0x3c` | `+0x3c` | `+0x3c` |
| Offset `(y, x)` (`[f64; 2]`) | `+0x80` | `+0x84` | `+0x84` | `+0x84` | `+0x84` |
| Title slot (NUL-terminated UTF-16LE) | `+0xdc` | `+0xe0` | `+0xe0` | `+0xe0` | `+0xe0` |
| View orientation matrix (`[f64; 9]`) | `+0x1e4` | `+0x1e8` | `+0x1e8` | `+0x1e8` | `+0x1ee` |
| Background / foreground render (`u8`, `u8`) | `+0x244` / `+0x246` | `+0x248` / `+0x24a` | `+0x248` / `+0x24a` | `+0x248` / `+0x24a` | `+0x24e` / `+0x250` |
| Scale denominator `S` (`f64` LE; CADIR scale `1/S`) | `+0x278` | `+0x27c` | `+0x27c` | `+0x28e` | `+0x294` |
| Layer/class visibility counts (`u16`, `u16`) | `+0x2e6` | `+0x2ea` | `+0x2ee` | `+0x300` | `+0x306` |

- The orientation matrix maps model vectors to view vectors, so column `0` (`[m0, m3, m6]`) is `x_direction` and column `2` (`[m2, m5, m8]`) is `direction` (model toward viewer).
- The visibility tail contains `(layer_count + class_count)` 8-byte entries: `(u32 LE ref_num, i16 LE vis, u8, u8)` where `vis` is `0` visible, `-1` invisible, or `2` greyed.
- Child groups (type `11`) are identified by grandchild type `76` raw 4-byte reversed tags: `onna` (annotations), `mnna` (annotation markers), `porc` (crop), `hcac` (cached line work), and `hcsc` (section cut). For format versions `195` through `232`, supported 2D shape records inside `porc`, `hcac`, and `hcsc` (including nested groups) decode through the shared 2D curve reader into `Drawing::curves`; `END` (type `0`), `USER_DATA` (type `76`), and placed bitmaps (type `14`, handled by the resource pass) are skipped without loss, while other unsupported or unreadable records report `vwx:viewport.curves-pending`.

### 7.3 Font table (type `74`), text (type `10`), dimensions (type `63`), and callouts (type `86`)

- **Font table (type `74`):** `u16` LE entry count at `+0x00`, followed by `count` 518-byte entries (`u16` pad, `u16` font code, 512-byte NUL-terminated UTF-16LE name, 2 tail bytes). Text style runs select fonts by 0-based table index rather than the repeating font code.
- **Text (type `10`):** payload offsets are:

| Field (payload-relative) | `195`, `199`, `203` | `210` | `214`–`232` |
| --- | --- | --- | --- |
| Character count (`u16` LE) | `+0x52` | `+0x56` | `+0x56` |
| Transform `[y, x, sin, cos, dx, dy]` (`[f64; 6]`) | `+0x54` | `+0x58` | `+0x58` |
| Vertical / horizontal alignment (`u8`, `u8`) | `+0x94` / `+0x95` | `+0x98` / `+0x99` | `+0x98` / `+0x99` |
| Line / run / span counts (`[u16; 3]`) | `+0xac` | `+0xb0` | `+0xb0` |
| Style run size / font-index offset | `26` B / `+4` | `26` B / `+4` | `38` B / `+16` |

Alignment codes map horizontal `1/2/3` to Left/Center/Right and vertical `1/2/3/4/5` to Top/Baseline/Middle/Baseline (approximate)/Bottom. After `line_count` `u16` line lengths come `run_count` style runs, `u32(0)`, `(span_count - 1)` `(u16 char_start, u16 run_idx)` pairs, `g` 10-byte glyph-advance entries, `char_count` `f64` advance widths, and `char_count` UTF-16LE code units (`\r` normalized to `\n`). Records that omit the trailing UTF-16LE code units end immediately after the advance widths and report `vwx:text.unavailable`.

- **Dimensions (type `63`):** `u16` LE kind at `+0x48` (`195`–`203`) or `+0x4c` (`210`–`232`): `0` constrained linear, `1` aligned linear, `3` radius, `4` diameter, `5` angular. Six `f64` LE values `(y1, x1, y2, x2, offset_mm, aux)` immediately follow. For linear dimensions (`0` and `1`), `aux` and the following `f64` LE form the unit axis `(dir_y, dir_x)` onto which `[x2 - x1, y2 - y1]` projects. Child type `10` text supplies the displayed label.
- **Callouts (type `86`):** decoded through the shared type `47` / type `48` record-format reader described in section 5 to extract `Text` and leader coordinates. The type `86` transform supplies placement on the sheet or plane.

### 7.4 Saved views, styles, worksheets, and embedded images

- **Saved views (type `49` wrapping child type `43`):** retained under native arena `vwx.saved_views` with `vwx:saved-views.native`.
- **Styles:** hatches (type `66`: `u16` level count at `+0x04` in `195`/`199` or `+0x06` in `203`–`232`, `8 + 60 * count` bytes), line types (type `96`: 18-byte stub, fixed 274-byte dashed buffer `pl[7] == 3` with `u8` count at `+17` and up to 32 `f64` LE segments from `+0x12`, or complex `pl[7] == 2`), gradients (type `120`: `u16` stop count at `+0x02`, `4 + 24 * count` bytes), tiles (type `108`: 42 bytes), and text styles (type `109`: 30 bytes, `f64` LE size in inches at `+0x08`). Retained under native arena `vwx.styles` with `vwx:styles.native`.
- **Worksheets (type `18`, `56`, `60`):** `cols`/`rows` (`u16`, `u16`) sit at `+0x6c` (`203`) or `+0x70` (`210`–`232`); `(cols + 1) * (rows + 1)` 8-byte slot entries `(u32 flag, u32 end_rel)` relative to `slot_table - 8` start at `+0x1d6` (`203`) or `+0x1da` (`210`–`232`). Slots with `end_rel == 0` are empty. Database row header blocks begin with `u16 == 4`. Cell blocks store a 106-byte header, a `u8` kind at `+106` (`0` text, `1` formula, `2` number), and a `u32` LE count at `+108`: text cells carry 34 value-room bytes and UTF-16LE characters from `+146` (or length `148` with count `0` when empty); number and formula cells carry a value token at `+112` (`0` `f64` LE at `+114`, `7` `i32` LE at `+114`, `1` `u32` bool at `+114`, `5` `u32` length plus UTF-16LE at `+118`, `4` error). Compact cell summaries are retained under native arena `vwx.worksheets` with `vwx:worksheets.native`.
- **Placed bitmaps (type `14`) and image resources (type `119`):** placed bitmaps store a placement matrix at `+0x38` (`195`–`203`) or `+0x3c` (`210`–`232`) and image bytes at `+316` or `+320`, optionally preceded by a 16-byte `dexa` metadata header. Type `119` records carry a reversed 4-byte tag (` gnp`/`gepj`) at `+0x48` across versions `195` through `232` and use the single shared reader defined in §5 (image bytes at `+0x9a` or `+0xaa` after an `0xffff` metadata marker). Shader bitmaps referenced by textures (type `97` -> `93` -> `119`) are embedded once by structure decoding and skipped by the sheet/resource pass; remaining standalone shader bitmaps (parent `93`), named image fills (parent `57`), and named texture images (parent `97`, nonzero `ref_num`) are embedded once by the resource pass, while anonymous resource-browser thumbnails are skipped with `vwx:thumbnails.skipped`. Images dropped by the decode retention budget report `vwx:image.budget-exceeded` rather than `vwx:record.damaged`.

## 8. Solid caches and 3D geometry records

Offsets below apply to format versions `195` through `232` and use `header_len` and `ab` from §5.1 together with `tbl` (`0x4e` for `195` and `199`, `0x56` for `203`, `0x60` for `210` through `232`), all measured from the start of the full record. 3D record offsets for legacy format versions `146` through `186` are unverified and are skipped with `vwx:layout.unsupported`.

### 8.1 Solid cache (type `114`)

A type `114` record stores a slot table prefixed by 6 bytes `(u16 LE slot_header, u32 LE total_size)` at `tbl - 6`. The slot table holds 14 active `(u16 LE section_id, u32 LE offset)` entries starting at `tbl`, where `0xffff` marks an unused slot and offsets are relative to `tbl`. The final section ends at `tbl + total_size`, leaving 6 trailing bytes (or 7 bytes for alignment in format version `195`).

- **Section `0`:** packed `3 x f64` LE point coordinates in millimetres.
- **Section `13`:** packed `(u16 LE count, u32 LE first_point)` edge polyline entries referencing section `0`.
- **Section `19`:** embedded `Parasolid` neutral-binary transmit stream beginning directly at offset `0` with `PS\x00\x00` and no section header prefix. One transmit unit equals `10 m` (`10_000 mm`), so decoded coordinates, lengths, and tolerances scale by `10.0` relative to `1 m/unit` transmit output.

### 8.2 Coordinate frames, placement, and skipped helpers

- **Parent-coordinate objects:** CSG solids (type `84`), NURBS surfaces (type `113`), walls (type `68`), slabs (type `71`), layers (type `31`), and primitive poly-meshes (type `85`) store their geometry in parent coordinates. Direct section `19` caches on walls (type `68`) and slabs (type `71`) report `vwx:solid.body-partial` pending wider cross-group verification.
- **Local-coordinate objects:** extrudes (type `24`), sweeps (type `34`), plug-in objects (type `86`), and primitives (type `95`) store their cached section `19` bodies in local coordinates transformed by a 12-double row-vector matrix `[r0, r1, r2, t]` mapping `(x, y, z)` to `x*r0 + y*r1 + z*r2 + t`.
  - Types `24`, `34`, and `38` store the matrix at `ab + 0x40`.
  - Type `95` stores the matrix at `ab + 0x08`.
  - Type `86` stores the matrix at `0xe4` (`195` and `199`), `0xec` (`203`), or `0xf0` (`210` through `232`). Each plug-in object owns a `ProductDefinition` whose occurrence carries that matrix, so geometry and direct section `19` caches inside the plug-in object remain in local coordinates and the transform applies once. Non-identity plug-in objects with direct section `19` caches report `vwx:solid.body-partial`. Orientation-reversing transforms (`det < 0`) reverse triangle winding on meshes (types `85`, `40`/`41`) and face sense on NURBS surfaces (type `113`) when baked into coordinates.
- **Multiple cached bodies:** extrudes (type `24`) and sweeps (type `34`) can carry more than one direct type `114` section `19` child (one per disjoint profile component); multiple section `19` bodies on sweeps (type `34`) report `vwx:solid.body-partial`.
- **Profile reconstruction when section `19` is absent:**
  - **Extrudes (type `24`):** bottom and top heights (`f64` LE) sit at `ab + 0xa4` and `ab + 0xac`. A polygon (type `5`) with closed flag `0` produces an open `BodyKind::Sheet` even when its final vertex repeats its first vertex; closed polygons (`cl == 1`), rectangles, ovals, rounded rectangles, closed polylines (with optional child polyline holes), and full circles produce `BodyKind::Solid` bodies with planar caps and `Plane`, `Cylinder`, or extruded `NurbsSurface` side faces. Open profiles produce `BodyKind::Sheet` bodies.
  - **Sweeps (type `34`):** local axis Z offset (`bot`), pitch, start angle (`start_deg`), and sweep arc (`arc_deg`) sit as `f64` LE values at `ab + 0xa4`, `ab + 0xb4`, `ab + 0xc4`, and `ab + 0xcc`. The revolution axis is parallel to local `+Y` at `(axis_x, 0, bot)` where `axis_x` is the child locus (type `17`) X coordinate or else the exact minimum X over the profile curve points. Each profile point `(x, y)` maps to `(axis_x + (x - axis_x) * sin(a), y, bot + (x - axis_x) * cos(a))` for `a` in `[start_deg, start_deg + arc_deg]`. Zero-pitch sweeps emit exact `Plane`, `Cylinder`, `Cone`, `Sphere`, `Torus`, or revolved `NurbsSurface` faces; open profiles produce `BodyKind::Sheet` even when both endpoints lie on the axis. Full-turn sweeps tolerate small over-sweeps around `360°`. Pitched sweeps and profiles that cross the revolution axis remain `vwx:solid.cache-missing`.
  - **Multiple extrudes (type `38`):** child type `42` profile point grids store `u16` LE `(ppr, rings)` at `header_len + 0x1c` and `header_len + 0x1e`, followed by `ppr * rings` `3 x f64` LE points at `header_len + 0x20` (`195` and `199`) or `header_len + 0x22` (`203` through `232`). When `rings == 2`, entries alternate `(top_i, bot_i)` vertex pairs. Planar polygonal frustums (two rectangles or two polygons with planar side quads) and pyramids (a polygon paired with a locus, where the top ring collapses to an apex) reconstruct exact planar-face solids; other configurations remain `vwx:solid.cache-missing`.
  - Reconstructed bodies share the same identity (`u<uuid_hex>`, `r<ref_num>`, or `o<index>`), ownership, placement matrix, and `design.names` generated-body link as cached section `19` bodies.
- **Groups and symbol definitions:** group records (type `11`) carry no 3D transform. Bodies and wire shapes inside symbol definitions (type `16`) belong to the definition once and are not copied per symbol instance (type `15`). For format versions `195` through `232`, modelling steps inside symbol definitions transfer into one `DesignScope` per non-empty symbol definition (owned by that definition's product ID, in file order), assigning nested definitions to the innermost enclosing definition; earlier format versions keep standalone 2D wire shapes and modelling steps from symbol definitions on the root scope.
- **Layer elevation (absolute vs relative heights):** extrudes (type `24`), sweeps (type `34`), multiple extrudes (type `38`), primitives (type `95`), CSG solids (type `84`), walls (type `68`), slabs (type `71`), and 3D plug-in objects (type `86`) store absolute world Z (layer elevation already baked into their matrix or body coordinates; child extrudes inside a 3D plug-in object sit in PIO-local frame at `z = 0`). Plug-in objects with identity matrix and child `type 69` pointer blocks hold their 3D geometry in child CSG solids (type `84`) that already store absolute world Z. Standalone 2D shapes directly on an elevated design layer (or inside transform-free groups directly under it) add the layer elevation; 2D shapes inside symbol definitions (and groups inside them) remain at `z = 0`, and 2D shapes inside plug-in objects are not emitted as standalone layer-elevated wire bodies. Symbol instances (type `15`) on elevated design layers are not shifted because their height is unverified; they emit `vwx:layout.unsupported`.
- **Sheet layers and design-vs-drawing separation:** sheet layers (`layer_type == 2`), private layers, and unverified non-design layers are skipped during 3D solid and 2D design-shape decoding so drawing geometry stays inside `model.drawings`.
- **Skipped helper subtrees:**
  - Groups (type `11`) carrying a direct user-data (type `76`) child beginning with `gchw`, `ggcw`, `cotq`, `porc`, `onna`, `mnna`, or `hcac`, and wall child groups carrying `TDMD:TDcc`.
  - Viewport subtrees (type `122`).
  - Operand children of a CSG solid (type `84`) that owns a section `19` cache.
  - Duplicate sibling faces and profile groups under a plug-in object (type `86`) that owns a section `19` cache.

### 8.3 Native 3D object records

- **Primitive solid (type `95`):** `u16` LE kind at `ab + 0x02`, row-vector matrix at `ab + 0x08`, and five `f64` LE parameters at `ab + 0x98`. Kind `0` (sphere) and kind `4` (hemisphere, pole along `+r2`) store `(rx, ry, rz)`; kind `3` (cone, base at origin, apex at `origin + height * r2`) stores `(top_x, top_y, height, rx, ry)`. Round spheres, hemispheres, and right circular cones decode as exact analytic B-rep solids; other forms fall back to the child type `85` mesh and report `vwx:solid.body-partial`.
- **Primitive poly-mesh (type `85`):** `u32` LE counts `(np, nc, nf, ne)` at `ab`, followed by `np` `3 x f64` LE vertices, `nc` `u32` LE 1-based vertex indices, `nf` `(u32 LE count, u32 LE first_corner)` face records, and `ne` 16-byte edge records.
- **Mesh (type `40`) and mesh face (type `41`):** type `40` stores `u32` LE vertex count at `ab + 0x44`, followed by 28-byte vertex entries (`3 x f64` LE coordinates plus 4 trailing bytes). Type `41` stores `u16` LE index count at `ab + 0x02` and `u32` LE 1-based indices at `ab + 0x40` for format versions `195` and `199`, or count at `ab + 0x40` and indices at `ab + 0x42` for format versions `203` through `232`. Consecutive duplicate indices are collapsed and polygons are fan-triangulated in source winding order.
- **NURBS surface (type `113`):** `u32` LE `(nu, nv, ku, kv, du, dv)` at `ab + 0x0c`, followed at `ab + 0x24` by `nu * nv` homogeneous `(x*w, y*w, z*w, w)` `f64` LE poles with `u` running slowest (`poles[u * nv + v]`), then `ku` `u`-knots and `kv` `v`-knots as `f64` LE values. Direct child type `111` records encode 2D `(u, v, 0)` parameter-space trim curves; if any piece of a trim loop is invalid or has nonzero Z magnitude above `1e-6`, the whole loop is skipped with `vwx:solid.body-partial`.
- **NURBS curve (type `111`):** `u32` LE piece count at `ab`, followed by pieces consisting of `u32` LE `(ncp, nk, degree, flags)`, `ncp` homogeneous `(x*w, y*w, z*w, w)` `f64` LE poles, and `nk` `f64` LE knots. A trailing 48-byte block, when present, stores the exact 3D control-point bounding box `(min_x, min_y, min_z, max_x, max_y, max_z)` as six `f64` LE values.
- **3D polygon (type `25`):** stores `u16` LE vertex count at `ab + 0x02` and `3 x f64` LE points at `ab + 0x44` for format versions `195` and `199`, or count at `ab + 0x44` and points at `ab + 0x46` for format versions `203` through `232`.
- **3D locus (type `9`):** fixed length `header_len + 0x2e` bytes, with `(x, y, z)` as `3 x f64` LE in the final 24 bytes.

## 9. Embedded kernel and image payloads

Unpacked body records contain embedded payloads identified by their native headers:

- **Parasolid neutral-binary transmit streams:** Begin with `PS\x00\x00`, include the ASCII marker `TRANSMIT FILE` within the stream prologue (`256` bytes, scanned monotonically in linear time per payload), and declare a `SCH_<modeller>_<schema>_<format>` schema token (such as `SCH_*_*_13006`).
- **Embedded PNG images:** Begin with the 8-byte PNG signature `\x89PNG\r\n\x1a\n`.

## 10. Loss-accounting precision

- `vwx:body.decode-pending` counts only undecoded non-skipped `type 114` Parasolid transmit streams (not streams decoded into bodies or reported per stream via `vwx:solid.body-unreadable`).
- `vwx:scene.decode-pending` counts only records whose record type has no decoder or dedicated loss note, reporting a per-type breakdown.
- `vwx:step.missing-body` is omitted for format versions `195` and newer because `vwx:solid.cache-missing` already counts missing section `19` caches per step type.
