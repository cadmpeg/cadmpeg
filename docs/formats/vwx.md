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

## 5. Document preview, sheets, viewports, annotations, and resources

Payload offsets below are measured from the start of the record payload (`header_len`). Drawn records share a 2D plan bounding box `(top, left, bottom, right)` as four `f64` LE values at `+0x18`. Empty containers store sentinel extrema (`±f64::MAX`) and are rejected unless finite with `right > left`, `top > bottom`, and magnitude below `1e100`.

### 5.1 Document preview (`TDMD:dprv`)

A top-level type `76` user-data record with logical key `dprv` stores field `0` as a `u32` LE flag (`1`), a 4-byte reversed format tag (`gepj` for JPEG, ` gnp` for PNG), and the raw image bytes (with optional trailing zero padding after JPEG EOI or PNG `IEND`). The decoder embeds it as `vwx:document:asset#preview`. Earlier pre-TDMD `pd` records use an 8-byte header before the same field payload.

### 5.2 Sheet layers (type `31`) and viewports (type `122`)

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
- Child groups (type `11`) are identified by grandchild type `76` raw 4-byte reversed tags: `onna` (annotations), `mnna` (annotation markers), `porc` (crop), `hcac` (cached line work), and `hcsc` (section cut). For format versions `195` through `232`, supported 2D shape records inside `porc`, `hcac`, and `hcsc` (including nested groups) decode through the shared 2D curve reader into `Drawing::curves`, and unreadable or unsupported records report `vwx:viewport.curves-pending`.

### 5.3 Font table (type `74`), text (type `10`), dimensions (type `63`), and callouts (type `86`)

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

- **Dimensions (type `63`):** `u16` LE kind at `+0x48` (`195`–`203`) or `+0x4c` (`210`–`232`): `0` constrained linear, `1` aligned linear, `3` radius, `4` diameter, `5` angular. Six `f64` LE values `(y1, x1, y2, x2, offset_mm, aux)` immediately follow. Child type `10` text supplies the displayed label.
- **Callouts (type `86`):** record format definitions (type `47`: `u32` LE field count at `+0x00`, 136-byte descriptors from `+0x10` holding `u16` kind, `u16` offset, and UTF-16LE name from `+0x08`) index child record instances (type `48`: `u32` LE format ref, `u16` LE field count, `field_count` bytes, fixed buffer at `off0 = 6 + field_count`) to extract `Text` and leader coordinates.

### 5.4 Saved views, styles, worksheets, and embedded images

- **Saved views (type `49` wrapping child type `43`):** retained under native arena `vwx.saved_views` with `vwx:saved-views.native`.
- **Styles:** hatches (type `66`: `u16` level count at `+0x04` in `195`/`199` or `+0x06` in `203`–`232`, `8 + 60 * count` bytes), line types (type `96`: 18-byte stub, dashed `pl[7] == 3` with segments from `+0x12`, or complex `pl[7] == 2`), gradients (type `120`: `u16` stop count at `+0x02`, `4 + 24 * count` bytes), tiles (type `108`: 42 bytes), and text styles (type `109`: `f64` LE size in inches at `+0x08`). Retained under native arena `vwx.styles` with `vwx:styles.native`.
- **Worksheets (type `18`, `56`, `60`):** `cols`/`rows` (`u16`, `u16`) sit at `+0x6c` (`203`) or `+0x70` (`210`–`232`); `(cols + 1) * (rows + 1)` 8-byte slot entries `(u32 flag, u32 end_rel)` relative to `slot_table - 8` start at `+0x1d6` (`203`) or `+0x1da` (`210`–`232`). Slots with `end_rel == 0` are empty. Compact cell summaries are retained under native arena `vwx.worksheets` with `vwx:worksheets.native`.
- **Placed bitmaps (type `14`) and image resources (type `119`):** placed bitmaps store a placement matrix at `+0x38` (`195`–`203`) or `+0x3c` (`210`–`232`) and image bytes at `+316` or `+320`, optionally preceded by a 16-byte `dexa` metadata header. Type `119` records carry a reversed 4-byte tag (` gnp`/`gepj`) within `+0x40..+0x68` and image bytes starting inside `+130..+280`; shader bitmaps (parent `93`), named image fills (parent `57`), and named texture images (parent `97`, nonzero `ref_num`) are embedded as assets, while anonymous resource-browser thumbnails are skipped with `vwx:thumbnails.skipped`.

## 6. Embedded kernel and image payloads

Unpacked body records contain embedded payloads identified by their native headers:

- **Parasolid neutral-binary transmit streams:** Begin with `PS\x00\x00`, include the ASCII marker `TRANSMIT FILE` within the stream prologue, and declare a `SCH_<modeller>_<schema>_<format>` schema token (such as `SCH_*_*_13006`).
- **Embedded PNG images:** Begin with the 8-byte PNG signature `\x89PNG\r\n\x1a\n`.
