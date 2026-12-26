<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks `.vwx` binary document specification

A Vectorworks `.vwx` file is a binary document composed of three contiguous regions:

1. A fixed-length big-endian outer header.
2. A little-endian length-prefixed document header record.
3. A body stream of 64-bit little-endian length-prefixed records, stored raw or as a sequence of Snappy-compressed blocks.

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
| `0x34` | 4 | `u32` BE | Internal format version integer (for example, `195`, `203`, `210`, `214`). |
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

All offsets below are before applying the shift for `doc_len`:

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

The secondary unit system repeats the primary unit layout (`0x118` through `0x272`) at a stride of `+0x5c6` bytes. Scene coordinates remain right-handed Z-up millimetres regardless of display units.

## 3. Body stream

The body stream spans `[hdr_len + doc_len, EOF)`.

### 3.1 Compression framing

- When the compression flag at `0x90` is `0`, the bytes from `hdr_len + doc_len` to EOF are the unpacked record stream directly.
- When the compression flag at `0x90` is `1`, the bytes from `hdr_len + doc_len` to EOF consist of contiguous framed blocks running to EOF with zero trailing bytes:
  - `compressed_len`: `u32` LE nonzero byte length of the block payload.
  - `payload`: `compressed_len` bytes forming one raw Snappy block stream (base-128 varint uncompressed length followed by literal and copy elements, up to 1 MiB uncompressed per block).

### 3.2 Record framing and header

The unpacked body stream is a sequence of contiguous little-endian length-prefixed records running to EOF with zero remaining bytes:

- Format versions `146`, `153`, `162`, and `176` use a `u32` LE length prefix, 32-bit addresses, and a 40-byte (`0x28`) header without a UUID (`+0x00` `u32` len, `+0x04` `u32` marker, `+0x08` `u32` optional address, `+0x0d` `u8` type, `+0x0e` `u32` ref_num, `+0x13` `u8` flags, `+0x14` `u32` class_num, `+0x18` `u16` class_attr_flags, `+0x1a` `u32` parent_addr, `+0x1e` `u16` kind).
- Format versions `182` and `186` use a `u64` LE length prefix, 64-bit addresses, and a 56-byte (`0x38`) header without a UUID (offsets `0x00..0x38` below).
- Format versions `195` and `199` use a `u64` LE length prefix and a 72-byte (`0x48`) header (offsets `0x00..0x48` below).
- Format versions `200` through `232` use a `u64` LE length prefix and an 80-byte (`0x50`) header with 8 trailing reserved zero bytes at `0x48..0x50`.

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
  - Format versions `146`, `153`, `162`: 68-byte payload (`+0x00` flags, `+0x04` fill palette `u16`, `+0x06` pen palette `u16`, `+0x0a` pen `u8`, `+0x0b` line weight `u8`, `+0x0c` fill `u8`; version `146` visibility `i16` LE at `+0x42`).
  - Format versions `176`, `182`, `186`: 72-byte (`176`) or 76-byte (`182`, `186`) payload (`+0x00` flags, `+0x04` fill palette `u16`, `+0x06` pen palette `u16`, `+0x0a` pen `i32`, `+0x0e` line weight `u16`, `+0x10` fill `i32`).
  - Format versions `195` through `232`: 108-byte payload (same attribute offsets as `176` through `186`, plus `+0x66` `u8` visibility: `0` visible, `2` greyed, `0xff` invisible).
  - Class names resolve by `ref_num` in the name list.
- **Layers (type `31`):** payload offsets depend on format version:

| Field | `146` | `153`, `162` | `176` | `182`, `186` | `195`, `199`, `203` | `210`–`220` | `223` | `228`–`232` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Name | Str63 `+0x6c` | Str63 `+0x6c` | Str63 `+0x74` | Str63 `+0x7c` | UTF-16 `+0x23e` | UTF-16 `+0x242` | UTF-16 `+0x254` | UTF-16 `+0x252` |
| Visibility (`i16` LE) | `+0xac` | `+0xac` | `+0xb4` | `+0xbc` | `+0x84` | `+0x88` | `+0x88` | `+0x88` |
| Layer scale (`f64` LE) | `+0xcc` | `+0xcc` | `+0xd4` | `+0xdc` | `+0xa4` | `+0xa8` | `+0xa8` | `+0xa8` |
| Elevation mm (`f64` LE) | `+0x1d0` | — | — | — | `+0x1ba` | `+0x1be` | `+0x1be` | `+0x1be` |
| Layer type (`u8`: `1` design, `2` sheet) | `+0x206` | `+0x206` | `+0x20e` | `+0x216` | `+0x1e8` | `+0x1ec` | `+0x1fe` | `+0x1fc` |

- **User data (type `76`):** payloads beginning with `TDMD` contain a 16-byte header (`"TDMD"`, `u16` LE version, 4-byte key stored in reverse byte order, `u16` LE field count, `u32` LE body size), followed by a field directory of `(u16 LE field_number, u32 LE offset)` entries relative to the start of the body and typed field payloads `(u16 LE kind, u32 LE count, bytes)`. Other user-data records begin with a 4-byte tag.
- **Colour palette (`TDMD:DCDN`):** document-level `TDMD` record with logical key `DCDN`. Field `1` holds the `u32` LE count in use. Fields `2`, `3`, `4`, and `5` hold cyan, magenta, yellow, and black channels as `f32` LE arrays in `[0, 1]`. Conversion to sRGB uses `(1 - ink) * (1 - black)`. Palette contents vary per document.

## 5. Solid caches and 3D geometry records

Offsets below apply to format versions `195` through `232` and use `header_len` (`0x48` for `195` and `199`, `0x50` for `200` through `232`), `ab` (`0x80` for `195` and `199`, `0x88` for `203`, `0x8c` for `210` through `232`), and `tbl` (`0x4e` for `195` and `199`, `0x56` for `203`, `0x60` for `210` through `232`), all measured from the start of the full record. 3D record offsets for legacy format versions `146` through `186` are not yet verified and are skipped with `vwx:layout.unsupported`.

### 5.1 Solid cache (type `114`)

A type `114` record stores a slot table prefixed by 6 bytes `(u16 LE slot_header, u32 LE total_size)` at `tbl - 6`. The slot table holds 14 active `(u16 LE section_id, u32 LE offset)` entries starting at `tbl`, where `0xffff` marks an unused slot and offsets are relative to `tbl`. The final section ends at `tbl + total_size`, leaving 6 trailing bytes (or 7 bytes for alignment in format version `195`).

- **Section `0`:** packed `3 x f64` LE point coordinates in millimetres.
- **Section `13`:** packed `(u16 LE count, u32 LE first_point)` edge polyline entries referencing section `0`.
- **Section `19`:** embedded `Parasolid` neutral-binary transmit stream beginning directly at offset `0` with `PS\x00\x00` and no section header prefix. One transmit unit equals `10 m` (`10_000 mm`), so decoded coordinates, lengths, and tolerances scale by `10.0` relative to `1 m/unit` transmit output.

### 5.2 Coordinate frames, placement, and skipped helpers

- **Parent-coordinate objects:** CSG solids (type `84`), NURBS surfaces (type `113`), walls (type `68`), slabs (type `71`), layers (type `31`), and primitive poly-meshes (type `85`) store their geometry in parent coordinates.
- **Local-coordinate objects:** extrudes (type `24`), sweeps (type `34`), plug-in objects (type `86`), and primitives (type `95`) store their cached section `19` bodies in local coordinates transformed by a 12-double row-vector matrix `[r0, r1, r2, t]` mapping `(x, y, z)` to `x*r0 + y*r1 + z*r2 + t`.
  - Types `24`, `34`, and `38` store the matrix at `ab + 0x40`.
  - Type `95` stores the matrix at `ab + 0x08`.
  - Type `86` stores the matrix at `0xe4` (`195` and `199`), `0xec` (`203`), or `0xf0` (`210` through `232`), and composes onto descendant objects and direct section `19` caches.
- **Multiple cached bodies:** extrudes (type `24`) and sweeps (type `34`) can carry more than one direct type `114` section `19` child (one per disjoint profile component).
- **Groups and symbol definitions:** group records (type `11`) carry no 3D transform. Bodies inside symbol definitions (type `16`) belong to the definition once and are not copied per symbol instance (type `15`).
- **Layer elevation:** layer elevation is already applied to 3D object placement matrices and is not added again.
- **Skipped helper subtrees:**
  - Groups (type `11`) carrying a direct user-data (type `76`) child beginning with `gchw`, `ggcw`, `cotq`, `porc`, `onna`, `mnna`, or `hcac`.
  - Viewport subtrees (type `122`).
  - Operand children of a CSG solid (type `84`) that owns a section `19` cache.
  - Duplicate sibling faces and profile groups under a plug-in object (type `86`) that owns a section `19` cache.

### 5.3 Native 3D object records

- **Primitive solid (type `95`):** `u16` LE kind at `ab + 0x02`, row-vector matrix at `ab + 0x08`, and five `f64` LE parameters at `ab + 0x98`. Kind `0` (sphere) and kind `4` (hemisphere, pole along `+r2`) store `(rx, ry, rz)`; kind `3` (cone, base at origin, apex at `origin + height * r2`) stores `(top_x, top_y, height, rx, ry)`. Round spheres, hemispheres, and right circular cones decode as exact analytic B-rep solids; other forms fall back to the child type `85` mesh.
- **Primitive poly-mesh (type `85`):** `u32` LE counts `(np, nc, nf, ne)` at `ab`, followed by `np` `3 x f64` LE vertices, `nc` `u32` LE 1-based vertex indices, `nf` `(u32 LE count, u32 LE first_corner)` face records, and `ne` 16-byte edge records.
- **Mesh (type `40`) and mesh face (type `41`):** type `40` stores `u32` LE vertex count at `ab + 0x44`, followed by 28-byte vertex entries (`3 x f64` LE coordinates plus 4 trailing bytes). Type `41` stores `u16` LE index count at `ab + 0x02` and `u32` LE 1-based indices at `ab + 0x40` for format versions `195` and `199`, or count at `ab + 0x40` and indices at `ab + 0x42` for format versions `203` through `232`. Consecutive duplicate indices are collapsed and polygons are fan-triangulated in source winding order.
- **NURBS surface (type `113`):** `u32` LE `(nu, nv, ku, kv, du, dv)` at `ab + 0x0c`, followed at `ab + 0x24` by `nu * nv` homogeneous `(x*w, y*w, z*w, w)` `f64` LE poles with `u` running slowest (`poles[u * nv + v]`), then `ku` `u`-knots and `kv` `v`-knots as `f64` LE values. Direct child type `111` records encode 2D `(u, v, 0)` parameter-space trim curves.
- **NURBS curve (type `111`):** `u32` LE piece count at `ab`, followed by pieces consisting of `u32` LE `(ncp, nk, degree, flags)`, `ncp` homogeneous `(x*w, y*w, z*w, w)` `f64` LE poles, and `nk` `f64` LE knots. Some format versions (`223` and `228`) append a 48-byte 3D bounding box after the piece table.
- **3D polygon (type `25`):** stores `u16` LE vertex count at `ab + 0x02` and `3 x f64` LE points at `ab + 0x44` for format versions `195` and `199`, or count at `ab + 0x44` and points at `ab + 0x46` for format versions `203` through `232`.
- **3D locus (type `9`):** fixed length `header_len + 0x2e` bytes, with `(x, y, z)` as `3 x f64` LE in the final 24 bytes.

## 6. Embedded kernel and image payloads

Unpacked body records contain embedded payloads identified by their native headers:

- **Parasolid neutral-binary transmit streams:** Begin with `PS\x00\x00`, include the ASCII marker `TRANSMIT FILE` within the stream prologue, and declare a `SCH_<modeller>_<schema>_<format>` schema token (such as `SCH_*_*_13006`).
- **Embedded PNG images:** Begin with the 8-byte PNG signature `\x89PNG\r\n\x1a\n`.
