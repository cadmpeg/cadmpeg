<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD `.dwg` binary drawing specification

An AutoCAD `.dwg` file is a binary drawing database. Every file opens with a 6-byte ASCII version signature at offset `0x00`. Drawings fall into four container generations:

1. **Pre-R13 legacy format (`AC1.40` through `AC1009`):** Fixed-offset headers, five-to-ten fixed-stride symbol tables, optional `EXTRAS` `JUMP` links, and R11/R12 section sentinels with CRC-16 checks.
2. **R13–R15 flat section-locator container (`AC1012`, `AC1014`, `AC1015`):** A fixed-offset file header carrying a 3-to-6-entry section-locator table, a 16-bit CRC, and a 16-byte ending sentinel.
3. **R2004/R2010/R2013/R2018 paged container (`AC1018`, `AC1024`, `AC1027`, `AC1032`):** A 128-byte metadata header and a 108-byte XOR-masked `AcFssFcAJMB\0` header pointing to LZ77-compressed system pages (section page map and data section map) and 32-byte XOR-masked data pages.
4. **R2007 Reed-Solomon paged container (`AC1021`):** A 128-byte metadata header and a 1024-byte (`0x400`) Reed-Solomon(255,239) file header page pointing to Reed-Solomon-encoded system pages and UTF-16LE section descriptors.

All multi-byte integers are little-endian unless explicitly noted as big-endian.

## 1. Version signatures

| Signature | Dialect | Release family | Container generation | Metadata string encoding |
| --- | --- | --- | --- | --- |
| `AC1.40` | `dwg:ac1.40` | AutoCAD R1.4 | Pre-R13 legacy | Single-byte |
| `AC2.10` | `dwg:ac2.10` | AutoCAD R2.10 | Pre-R13 legacy | Single-byte |
| `AC1003` | `dwg:ac1003` | AutoCAD R2.6 | Pre-R13 legacy | Single-byte |
| `AC1004` | `dwg:ac1004` | AutoCAD R9 | Pre-R13 legacy | Single-byte |
| `AC1006` | `dwg:ac1006` | AutoCAD R10 | Pre-R13 legacy | Single-byte |
| `AC1009` | `dwg:ac1009` | AutoCAD R11/R12 | Pre-R13 legacy | Single-byte |
| `AC1012` | `dwg:ac1012` | AutoCAD R13 | R13–R15 flat | Single-byte |
| `AC1014` | `dwg:ac1014` | AutoCAD R14 | R13–R15 flat | Single-byte |
| `AC1015` | `dwg:ac1015` | AutoCAD 2000–2002 | R13–R15 flat | Single-byte |
| `AC1018` | `dwg:ac1018` | AutoCAD 2004–2006 | R2004 paged | Single-byte |
| `AC1021` | `dwg:ac1021` | AutoCAD 2007–2009 | R2007 Reed-Solomon paged | UTF-16LE |
| `AC1024` | `dwg:ac1024` | AutoCAD 2010–2012 | R2004 paged | UTF-16LE |
| `AC1027` | `dwg:ac1027` | AutoCAD 2013–2017 | R2004 paged | UTF-16LE |
| `AC1032` | `dwg:ac1032` | AutoCAD 2018+ | R2004 paged | UTF-16LE |

A UTF-16LE string (`TU`) with an unpaired surrogate keeps its text with U+FFFD in that place, and the decoder reports `dwg/text.replaced`. The same applies to line type, table and proxy graphics texts, file metadata, and section names. An extended entity data string reads the same way and is not reported.

Bytes `0x06..0x0B` are five zero bytes. In R13 onward, byte `0x0B` stores the maintenance release version, byte `0x0C` takes value `0x00`, `0x01`, or `0x03`, bytes `0x0D..0x11` store the `u32` LE preview seeker address, and bytes `0x13..0x15` store the `u16` LE drawing codepage (`DWGCODEPAGE`).

## 2. Pre-R13 legacy format (`AC1.40` through `AC1009`)

Pre-R13 drawings do not use R13 section locators, handle maps, or bit-stream object records. Decoded legacy tables and entities translate into the same typed database model used for R13 onward.

### 2.1 File header and table directory (`AC2.10` through `AC1009`)

In `AC1.40`, a fixed header spans `0x0C..0x202` and is followed directly by 2-byte-type entity records up to `dwg_size`.

From `AC2.10` through `AC1009`, offset `0x0B` stores `(maintenance: u8, header_flag: u8, num_entity_sections: u16 LE, num_table_sections: u16 LE, num_header_vars: u16 LE, dwg_version: u8)`, followed at `0x14` by six `u32` LE values: `entities_start`, `entities_end`, `blocks_start`, `blocks_size`, `extras_start`, and `extras_size`. Mask `blocks_size` and `extras_size` with `0x00FF_FFFF` to obtain byte lengths.

Offset `0x2C` holds five 10-byte table locators (`BLOCK`, `LAYER`, `STYLE`, `LTYPE`, `VIEW`). Each locator stores `(record_size: u16 LE, count: i16 LE, flags: u16 LE, address: u32 LE)`. Header variables start at `0x5E` and embed additional 10-byte locators for `UCS` and `VPORT` (`num_header_vars > 129`), `APPID` (`> 158`), and `DIMSTYLE` and `VX` (`> 160`).

In `AC1009`, a CRC-16 (`0xC0C1` seed, reflected polynomial `0xA001`) over `[0, header_end)` and the 16-byte `ENTITIES` begin sentinel immediately precede `entities_start`. Each table section is read from its own locator `address`, independent of physical section order, slack bytes from erased slots, or surrounding sentinel labels.

### 2.2 Table records

Each table record opens with `(flag: u8, name: [u8; 32])`, plus `used: u16 LE` and a trailing CRC-16 in `AC1009`. Bit `0x80` in `flag` marks an erased record; entities keep referencing live entries by original 0-based table slot index.

- **`BLOCK`:** Stores `block_offset: u32 LE` relative to `blocks_start` (masked by `0x3FFF_FFFF`), plus `block_entity: i16 LE` and `flag2: i16 LE` in `AC1009`. Anonymous table headers store a two-character prefix such as `*D` while the matching `BLOCK` entity carries the numbered name.
- **`LAYER`:** Stores `color_index: i16 LE` (negative when off) and `ltype_index: i16 LE`.
- **`STYLE`:** Stores `text_size`, `width_factor`, `oblique_angle`, `generation: u8`, `last_height`, `font_file: [u8; 64]`, and (from R2.4 onward) `bigfont_file: [u8; 64]`.
- **`LTYPE`:** Stores `description: [u8; 48]`, `alignment: u8`, `num_dashes: u8`, `pattern_len: f64 LE`, and twelve `f64` LE dash lengths.
- **`VIEW`:** Stores `view_height`, `view_center` (`2 × f64`), optional `view_width`, `view_dir` (`3 × f64`), and in R10–R12 `target` (`3 × f64`), `view_mode: u16 LE`, `lens_length`, `front_z`, `back_z`, `view_twist`, and trailing `flag_3d: u16 LE`.
- **`UCS`:** Stores `origin`, `x_dir`, and `y_dir` (`3 × f64` each).
- **`VPORT`:** Stores viewport bounds, target, view direction, twist, height, center, aspect ratio, lens, clip planes, snap/grid flags, snap angle, snap base/unit, and grid unit.
- **`DIMSTYLE`:** Stores 15 `f64` values (`DIMSCALE`..`DIMTVP`), 14 `u8` flags (`DIMTOL`..`DIMSOXD`), fixed strings (`DIMPOST[16]`, `DIMAPOST[16]`, `DIMBLK[16]`, `DIMBLK1[16]`, `DIMBLK2[66]`), three `u16` colors, `DIMUPT: u8`, `DIMTFAC: f64`, and `DIMGAP: f64`.
- **`VX`:** Stores `vport_entity_address: u32 LE` (`0xFFFF_FFFF` when absent, otherwise the absolute file offset of the `VIEWPORT` entity) and `prev_entry_index: i16 LE`.

### 2.3 Entities, `EXTRAS` jumps, EED, and auxiliary header

In `AC1.40`, each entity record starts with `(entity_type: i16 LE, layer_index: i16 LE)` with no record length; negative `entity_type` marks an erased record, and `TEXT` places `oblique_angle: f64 LE` before its `u16`-length-prefixed text string.

From `AC2.10` through `AC1009`, each entity record starts with `(raw_type: u8, flag: u8, size: u16 LE)` where bit `0x80` in `raw_type` marks an erased record and `size` spans the entire record including any trailing `AC1009` CRC-16. `JUMP` (type `18`) stores a `u32` LE target: bit `0x8000_0000` selects an offset relative to `extras_start`, and otherwise the target is an absolute offset in `ENTITIES`.

Entity flag bits select optional common fields in order: `extra: u8` (`0x40`), EED (`extra & 0x02`, `u16` length followed by `1000 + tag` items with no codepage word on tag `0`), unsigned ACI color (`0x01`, `u8`), linetype index (`0x02`, `i8` pre-R11 with `-1` as `BYBLOCK` and `-2` as `BYLAYER`, `i16` in R11/R12 with `32766` as `BYBLOCK` and `32767` as `BYLAYER`), elevation (`0x04`, omitted on R10+ `LINE`, `POINT`, `3DLINE`, and `3DFACE`), thickness (`0x08`), length-prefixed big-endian handle (`0x20`), and paper-space viewport index (`extra & 0x04`, `i16 LE`). In R10–R12, `LINE`, `POINT`, `3DLINE`, and `3DFACE` store 3D coordinates directly when `flag & 0x04` is clear.

The trailing `AC1009` auxiliary header is bracketed by 16-byte begin/end sentinels and repeats section pointers, `HANDLING`, big-endian `HANDSEED`, table-locator check entries, its own address, and a CRC-16 over the preceding `auxheader_size - 2` bytes.

## 3. R13–R15 flat container (`AC1012`, `AC1014`, `AC1015`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 6 | `[u8; 6]` | ASCII version signature (`AC1012`, `AC1014`, or `AC1015`). |
| `0x06` | 5 | `[u8; 5]` | Zero padding bytes (`0x00`). |
| `0x0B` | 1 | `u8` | Maintenance release version. |
| `0x0C` | 1 | `u8` | Header flag (`0x00`, `0x01`, or `0x03`). |
| `0x0D` | 4 | `u32` LE | Absolute file offset of the `AcDb:Preview` start sentinel. |
| `0x11` | 2 | `[u8; 2]` | Application version bytes. |
| `0x13` | 2 | `u16` LE | Drawing codepage. |
| `0x15` | 4 | `u32` LE | Section-locator record count `N` (`3 <= N <= 6`). |
| `0x19` | `9 * N` | records | `N` records of `(record_number: u8, seeker: u32 LE, size: u32 LE)`. |
| `0x19 + 9 * N` | 2 | `u16` LE | Header CRC-16 over `[0x00, 0x19 + 9 * N)` (reflected polynomial `0xA001`, seed `0`) XORed with `0xA598` (`N=3`), `0x8101` (`N=4`), `0x3CC4` (`N=5`), or `0x8461` (`N=6`). |
| `0x1B + 9 * N` | 16 | `[u8; 16]` | Header ending sentinel `95 A0 4E 28 99 82 1A E5 5E 41 E0 5F 9D 3A 4D 00`. |

Standard section-locator record numbers: `0` = `AcDb:Header`, `1` = `AcDb:Classes`, `2` = `AcDb:Handles`, `3` = `AcDb:ObjFreeSpace`, `4` = `AcDb:Template`, `5` = `AcDb:AuxHeader`.

## 4. R2004/R2010/R2013/R2018 paged container (`AC1018`, `AC1024`, `AC1027`, `AC1032`)

### 4.1 Metadata header (`0x00..0x80`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 6 | `[u8; 6]` | ASCII version signature (`AC1018`, `AC1024`, `AC1027`, or `AC1032`). |
| `0x06` | 5 | `[u8; 5]` | Zero padding bytes (`0x00`). |
| `0x0B` | 1 | `u8` | Maintenance release version. |
| `0x0C` | 1 | `u8` | Header flag (`0x00`, `0x01`, or `0x03`). |
| `0x0D` | 4 | `u32` LE | Absolute file offset of the `AcDb:Preview` payload (page offset + `0x20`). |
| `0x11` | 1 | `u8` | Writing application version. |
| `0x12` | 1 | `u8` | Writing application maintenance version. |
| `0x13` | 2 | `u16` LE | Drawing codepage. |
| `0x15` | 3 | `[u8; 3]` | Reserved / writer application version bytes. |
| `0x18` | 4 | `u32` LE | Security flags (`0x0001` encrypt data, `0x0002` encrypt properties, `0x0010` sign data, `0x0020` timestamp). |
| `0x20` | 4 | `u32` LE | Absolute file offset of the `AcDb:SummaryInfo` payload (page offset + `0x20`). |
| `0x24` | 4 | `u32` LE | Absolute file offset of the optional `AcDb:VBAProject` payload (`0` when absent). |
| `0x28` | 4 | `u32` LE | Fixed header pointer value `0x00000080`. |

### 4.2 Masked file header (`0x80..0xEC`)

Bytes `0x80..0xEC` (`0x6C` bytes) are XOR-masked with the 108-byte stream generated by `seed = (seed * 0x343FD + 0x269EC3) mod 2^32` starting from `seed = 1`, taking `(seed >> 16) & 0xFF` per byte. Unmasked fields:

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 12 | `[u8; 12]` | Fixed ASCII marker `AcFssFcAJMB\0`. |
| `0x10` | 4 | `u32` LE | Header data length (`0x0000006C`). |
| `0x14` | 4 | `u32` LE | Header format constant (`0x00000004`). |
| `0x34` | 8 | `u64` LE | Absolute file offset of the repeated second header at end of file. |
| `0x50` | 4 | `u32` LE | Section Page Map page ID. |
| `0x54` | 8 | `u64` LE | Section Page Map offset relative to `0x100`. |
| `0x5C` | 4 | `u32` LE | Data Section Map page ID. |
| `0x68` | 4 | `u32` LE | IEEE CRC-32 over all `0x6C` unmasked bytes with bytes `0x68..0x6C` set to zero. |

### 4.3 System and data section pages

All pages start at `0x20`-byte-aligned offsets beginning at `0x100`.

- **System section page header (`0x14` bytes):** `(page_type: u32 LE, decomp_size: u32 LE, comp_size: u32 LE, comp_type: u32 LE, checksum: u32 LE)`. `page_type` is `0x41630E3B` for the Section Page Map and `0x4163003B` for the Data Section Map. `comp_type` is `2` for R2004 LZ77 compression (opcodes `0x10`..`0xFF`, terminated by `0x11`). The checksum is the two-stage Adler-style checksum (modulo `0xFFF1`, chunk size `0x15B0`) over the 20-byte header with checksum zeroed, seeded into the compressed payload.
- **Section Page Map:** Sequence of `(page_num: i32 LE, page_size: u32 LE)` pairs giving cumulative physical offsets starting at `0x100`. Negative `page_num` marks a gap followed by 16 bytes of gap-tree metadata.
- **Data Section Map:** 20-byte header starting with `num_descriptions: u32 LE`, followed by `num_descriptions` section records `(logical_size: u64 LE, page_count: u32 LE, max_page_size: u32 LE, unknown: u32 LE, compressed: u32 LE, section_id: u32 LE, encrypted: u32 LE, name: [u8; 64])`, each followed by `page_count` local page entries `(page_num: u32 LE, data_size: u32 LE, start_offset: u64 LE)`.
- **Masked data section page header (`0x20` bytes):** Eight `u32` LE words XORed with `0x4164536B ^ (physical_offset & 0xFFFFFFFF)`. Word 0 equals `0x4163043B`; word 2 stores `data_size`; word 3 stores allocated `page_size`.

Logical section assembly verifies requested expansion size against the session budget before allocating.

## 5. R2007 Reed-Solomon paged container (`AC1021`)

Bytes `0x00..0x80` follow the R2004 metadata header layout with `0x2C..0x30` storing the `u32` LE `AcDb:AppInfo` address. Bytes `0x80..0x480` (`0x400` bytes) hold the file header page:

1. Bytes `0x80..0x37D` (`3 * 255 = 765` bytes) carry 3 interleaved systematic Reed-Solomon `(255, 239)` codewords whose 717 deinterleaved data bytes contain `(crc: u64, key: u64, comp_crc: u64, compr_len: i32, len2: i32)` followed by `|compr_len|` payload bytes.
2. Positive `compr_len` uses R2007 LZ77 compression (1..=32-byte permuted literal chunks and back-references) expanding to `0x110` bytes; negative `compr_len` stores uncompressed bytes directly.
3. The `0x110`-byte file header carries `header_size` (`0x70` at `0x00`), `file_size` (`0x08`), page-map correction factor (`0x18`), page-map offset relative to `0x480` (`0x38`), page-map compressed and uncompressed sizes (`0x50`, `0x58`), section-map compressed size (`0xB0`), section-map page ID (`0xC0`), section-map uncompressed size (`0xC8`), section-map correction factor (`0xD8`), and stream version (`0x00060100` at `0xE8`).
4. The system Page Map stores `(page_size: u64 LE, page_id: i64 LE)` pairs starting at physical offset `0x480`. The system Section Map stores 64-byte descriptors followed by UTF-16LE section names (`name_byte_len` bytes) and `num_pages` 56-byte page entries `(start_offset: u64 LE, alloc_size: u64 LE, page_id: i64 LE, uncomp_size: u64 LE, comp_size: u64 LE, checksum: u64 LE, crc: u64 LE)` (note `uncomp_size` sits at entry offset `0x18`, distinct from `alloc_size` at `0x08`). Truncated section-map entries emit a section-directory loss.

## 6. Metadata, preview, and codepages

- **`AcDb:Preview`:** Opens with the 16-byte start sentinel `1F 25 6D 07 D4 36 28 28 9D 57 CA 3F 9D 44 10 2B`, followed by `overall_size: u32 LE`, `images_present: u8`, and `images_present` 9-byte entries `(code: u8, start_abs: u32 LE, size: u32 LE)` (`1` = header data, `2` = DIB/BMP, `3` = WMF, `6` = PNG), ending at offset `20 + overall_size` with the 16-byte end sentinel `E0 DA 92 F8 2B C9 D7 D7 62 A8 35 C0 62 BB EF D4`.
- **`AcDb:SummaryInfo`:** Stores eight `u16` LE length-prefixed NUL-terminated strings (`title`, `subject`, `author`, `keywords`, `comments`, `last_saved_by`, `revision_number`, `hyperlink_base`) decoded with the drawing codepage in `AC1018` and UTF-16LE in `AC1021` through `AC1032`, followed by 24 bytes of timestamps and `property_count: u16 LE` custom `(key, value)` pairs. Multi-page `SummaryInfo` and `AppInfo` sections assemble through the logical section reader.
- **`AcDb:AppInfo`:** Stores application identification records named `AppInfoDataList` using single-byte length-prefixed strings (R2004 form) or a `u32` LE class version (`2` or `3`) with UTF-16LE length-prefixed strings and 16-byte checksum slots (R2007+ form).
- **`DWGCODEPAGE` mapping:** `0`/`45` = UTF-8, `1`/`2`/`30` = Windows-1252, `3`–`9` = ISO-8859-2 through ISO-8859-8, `10`/`33` = Windows-1254, `22`/`38` = Shift-JIS (`CP932`), `23` = Mac Roman, `24`/`41` = Big5 (`CP950`), `25`/`40`/`42` = Korean (`EUC-KR`/`CP949`), `27` = `IBM866`, `28` = Windows-1250, `29` = Windows-1251, `31`/`39` = GBK (`CP936`), `32` = Windows-1253, `34` = Windows-1255, `35` = Windows-1256, `36` = Windows-1257, `37` = Windows-874, `44` = Windows-1258. From `AC1021` onward, record strings use UTF-16LE (`TU`) in the trailing string stream.

## 7. Core database sections (`AC1012` through `AC1032`)

### 7.1 `AcDb:Template`

`AcDb:Template` starts with `desc_len: u16 LE`, followed by `desc_len` ASCII bytes (`AC1012` through `AC1018`) or `desc_len * 2` UTF-16LE bytes (`AC1021` through `AC1032`), then `MEASUREMENT: u16 LE` (`0` = imperial inches, `1` = metric millimeters).

### 7.2 `AcDb:Header`

`AcDb:Header` opens with the 16-byte sentinel `CF 7B 1F 23 FD DE 38 A9 5F 7C 68 B8 4E 6D 33 5F` and `size: u32 LE`. From `AC1021`, a trailing `bitsize: u32 LE` separates the data bit stream from the handle bit stream. When `(AC1024+ && maint_version > 3) || AC1032`, one additional `u32 LE` precedes `bitsize`, making `header_bits = 192` instead of `160`. Immediately after the variable bytes (at `sent_off + 20 + extra_4 + size`), a `u16 LE` CRC-16 with seed `0xC0C1` covers `sec[sent_off + 16..crc_off]`, followed by the 16-byte end sentinel `30 84 E0 DC 02 21 C7 56 A0 83 97 47 B1 92 CC A0`; a length, CRC-16, or end-sentinel mismatch emits `dwg/header.unreadable` without refusing the drawing. The optional trailing string stream ends at `sent_off * 8 + header_bits + bitsize - 1`, and the handle stream starts at `sent_off * 8 + header_bits + bitsize`. The trailing string stream stores the four unit-name strings, `MENU`, `DIMPOST`, `DIMAPOST`, `DIMALTMZS`/`DIMMZS` (`AC1024+`), `HYPERLINKBASE`, `STYLESHEET`, `FINGERPRINTGUID`, `VERSIONGUID`, and `PROJECTNAME`.

From `AC1018` onward, `CECOLOR` and other `CMC`/`ENC` colors store a method byte in bits `24..32` of `rgb` (`0xC0` = `ByLayer`, `0xC1` = `ByBlock`, `0xC2` = 24-bit RGB, `0xC3` = indexed ACI in the low byte); `color.index` alone reads `0` for `ByLayer` on `AC1018+`.

Drawing units resolve from `INSUNITS` (`1..=24`, introduced in `AC1015`), else `MEASUREMENT` from `AcDb:Template`, else unstated (coordinates remain unscaled). Valid `INSUNITS` codes lacking a neutral unit symbol remain scaled in millimetres and record the `dwg.units_no_neutral_symbol` document attribute. Planar entities use the AutoCAD arbitrary-axis algorithm (AAA, threshold `1/64`) to map Object Coordinate System (OCS) points and directions into right-handed Z-up World Coordinate System (WCS) millimetres; for extrusion `(0, 0, -1)`, AAA yields `ax = (-1, 0, 0)`, `ay = (0, 1, 0)`, and `az = (0, 0, -1)`.

### 7.3 `AcDb:Classes`

`AcDb:Classes` opens with the 16-byte sentinel `8D A1 C4 B8 C4 A9 F8 C5 C0 DC F4 5F E7 CF B6 8A` and `size: u32 LE`. `AC1012` through `AC1015` repeat inline `(number: BS, proxy_flags: BS, app_name: TV, cpp_name: TV, dxf_name: TV, is_zombie: B, item_class_id: BS)` until the end byte. `AC1018` through `AC1032` store `max_num: BS` (yielding `max_num - 499` entries when `max_num >= 500`) plus instance count and version longs; from `AC1021`, class name strings live in the trailing UTF-16LE string stream. Parsed classes are indexed by class number for constant-time record dispatch.

### 7.4 `AcDb:Handles` and second-header fallback

`AcDb:Handles` stores a sequence of pages headed by `page_size: u16 BE` (`2 < page_size <= 2050`), terminated by `page_size <= 2`. Each page contains `(handle_delta: UMC, offset_delta: MC)` pairs where handle accumulation wraps modulo `2^64` and offset accumulation adds signed deltas. In `AC1012` through `AC1015`, offsets are absolute file offsets; in `AC1018` through `AC1032`, offsets index the assembled `AcDb:AcDbObjects` section. Each page ends with a big-endian CRC-16 computed over the page bytes (including `page_size`) with seed `0xC0C1`. Duplicate offsets are deduplicated during loading so repeated handle-map entries cannot amplify memory, and both duplicate offsets and duplicate handles emit `dwg/container.noncanonical`.

If `AcDb:Handles` is missing or unreadable in `AC1012` through `AC1015`, the reader searches for the second-header sentinel `D4 7B 21 CE 28 93 9F BF 53 24 40 09 12 3C AA 01` and reads its section-locator record `2` as a fallback map.

### 7.5 `AcDb:AcDbObjects` record framing and core objects

Bit-stream integer primitive `BLL` encodes a fixed 3-bit byte length (`0..=7`) followed by that many little-endian bytes, distinct from the variable 1-to-3-bit `3B` code (`0`, `2`, `6`, `7`). `MC` modular chars decode signed values including `i32::MIN`.

Each framed record begins with `size: MS`, followed from `AC1024` by `handlestream_bits: UMC`, then `size` record bytes:

- Object type code: `BS` in `AC1012` through `AC1021`, or `BOT` in `AC1024` through `AC1032`.
- Data bit size: `RL` before `AC1024` (after type code in `AC1015`/`AC1018`/`AC1021`, after entity preview in `AC1012`/`AC1014`); derived as `size * 8 - handlestream_bits` from `AC1024`.
- Optional trailing UTF-16LE string stream from `AC1021`: flag bit `has_strings` at `bitsize - 1`, preceded by a 15-bit length (with bit `0x8000` extending by 16 high bits).
- Record handle `H`, Extended Entity Data (`EED`) blocks terminated by length `0`, and common entity or object header fields. Pre-`AC1018` null `owner`/`xdic` handle `0` represents absent (`None`). Entities with `entmode == 1` belong to paper space and `entmode == 2` to model space when no explicit owner handle is stored. R13–R2000 entities with `entmode == 3` omit the owner handle and are resolved from `BLOCK_HEADER` entity chains (`block_entity`, `endblk_entity`, `first_entity..=last_entity`) plus `POLYLINE_*`/`INSERT`/`MINSERT` child handle chains; any unchained `entmode == 3` entity reports `dwg/container.noncanonical`.

A record that fails framing or leaves unexpected unconsumed bits isolates only itself; valid records at other offsets continue to decode.

- **Table control objects** (`BLOCK_CONTROL`, `LAYER_CONTROL`, `STYLE_CONTROL`, `LTYPE_CONTROL`, `VIEW_CONTROL`, `UCS_CONTROL`, `VPORT_CONTROL`, `APPID_CONTROL`, `DIMSTYLE_CONTROL`, `VX_CONTROL`) store `owner`, `reactors`, and `xdic` after `num_entries`. `LTYPE_CONTROL`, `UCS_CONTROL`, `VPORT_CONTROL`, `DIMSTYLE_CONTROL`, and `VX_CONTROL` encode `num_entries` as `BS`; the others use `BL`. `DIMSTYLE_CONTROL` reads an extra `num_morehandles: RC` from `AC1015` and trailing handles. `BLOCK_CONTROL` trails `model_space` and `paper_space` handles; `LTYPE_CONTROL` trails `byblock` and `bylayer` handles. Empty handle streams in `AC1012`/`AC1014` when `num_entries == 0` are permitted.
- **`COMMON_TABLE_FLAGS` (`BLOCK_HEADER`, `LAYER`, `VIEW`, `UCS`, `VPORT`, `APPID`, `STYLE`, `DIMSTYLE`, `LTYPE`):** Through `AC1018`, reads `name: T`, `is_xref_ref: B` (DXF `0x40`), `is_xref_resolved: BS` (`0` or `256`, DXF `0x20`), and `is_xref_dep: B` (DXF `0x10`). From `AC1021` onward, reads `name: T` and `is_xref_resolved: BS` (`256` marks xref dependency). Every table entry carries an external-reference handle in its handle stream.
- **`DICTIONARY` (`0x2A`) and `ACDBDICTIONARYWDFLT`:** `DICTIONARY` omits `cloning` and `is_hard_owner` in `AC1012`, writes `is_hard_owner: RC` in `AC1014`, and writes `cloning: BS` plus `is_hard_owner: RC` from `AC1015`. `ACDBDICTIONARYWDFLT` writes `cloning: BS` and `is_hard_owner: RC` across `AC1012` through `AC1032`.
- **`PLACEHOLDER`:** Empty body. **`DICTIONARYVAR`:** `schema: RC`, `value: T`.
- **`XRECORD` (`0x4F`):** `data_bytes: BL`, raw DXF group-code bytes, optional `cloning: BS` (`AC1015+`), and trailing object-ID handles until fewer than 8 padding bits remain.

## 8. Geometric entities, meshes, hatches, and wipeouts

- **Coordinate systems:** `ARC`, `CIRCLE`, `LWPOLYLINE`, `POLYLINE_2D`, `SOLID`, `TRACE`, `HATCH`, and `MPOLYGON` store coordinates in OCS (mapped to WCS via AAA). `LINE`, `POINT`, `RAY`, `XLINE`, `ELLIPSE`, `SPLINE`, `HELIX`, `POLYLINE_3D`, `POLYLINE_MESH`, `POLYLINE_PFACE`, `MESH`, `3DFACE`, `MLINE`, and `WIPEOUT` store coordinates directly in WCS. Zero-length `LINE` records are skipped with `dwg/curves.entity-invalid`. `RAY` and `XLINE` map as unbounded free curves with `dwg/curves.ray-unbounded` and `dwg/curves.xline-unbounded`.
- **Bulges (`LWPOLYLINE`, `VERTEX_2D`, `HATCH` polyline paths):** Nonzero bulge `b = tan(theta / 4)` encodes a circular arc from `p0` to `p1` with chord `c`, radius `r = c * (1 + b^2) / (4 * |b|)`, and center offset `d = c * (1 - b^2) / (4 * b)` along the left unit normal of the chord (`b > 0` sweeps CCW in OCS, `b < 0` CW).
- **Fit-point `SPLINE` (`0x24`):** In `AC1027` and `AC1032`, `spline_flags & 1` selects fit points (`scenario = 2`), while `knot_param == 15` selects control points (`scenario = 1`). When no control points are stored, a clamped cubic B-spline with `n + 2` control points and `n + 6` knots interpolates the `n` fit points using chord-length (`0`), square-root chord (`1`), or uniform (`2`) parameterization, with natural (`C'' = 0`) or clamped (`C' = tangent`) ends. Nonzero `fit_tol` triggers a diagnostic loss because interior relaxation is not replicated.
- **`HELIX` (`AcDbHelix`):** Embeds a full `AcDbSpline` curve followed by helix metadata (`major_version`, `maint_version`, `axis_base_pt`, `start_pt`, `axis_vector`, `radius`, `turns`, `turn_height`, `handedness`, `constraint_type`); the embedded spline supplies exact geometry.
- **Polyline vertex chains:** R13 through R2000 polyline headers (`POLYLINE_2D`, `POLYLINE_3D`, `POLYLINE_MESH`, `POLYLINE_PFACE`) store `(first_vertex, last_vertex, seqend)` handles forming a linked chain; R2004 onward stores an explicit `num_owned` handle list followed by `seqend`. Control-frame vertices carry flag `0x10`; spline-fit vertices carry `0x08`.
- **`MLINE` (`0x2F`):** At vertex `i`, offset line `j` anchors at `a = vertex_i + miter_i * seg_params[0]` and ends at `b = vertex_{i+1} + miter_{i+1} * seg_params_next[0]`. Values `seg_params[1..]` encode alternating drawn spans along `direction_i`: pairs `(start, end)` emit `[a + direction_i * start, a + direction_i * end]`, and an unpaired trailing `start` runs to `b`.
- **`WIPEOUT` (`AcDbWipeout`):** DWG omits the duplicate closing clip vertex that DXF appends to polygon clip boundaries. Clip vertices `(u, v)` transform from image coordinates to WCS by `origin + (u + 0.5) * uvec + (image_size_y - 0.5 - v) * vvec`.
- **`3DFACE` (`0x1C`) and `POLYLINE_PFACE` (`0x1D`):** `3DFACE` stores four WCS corners and edge-invisibility bits (`1`, `2`, `4`, `8`). `POLYLINE_PFACE` stores `VERTEX_PFACE` vertices and `VERTEX_PFACE_FACE` records with four 1-based signed indices (negative hides that edge, `0` unused).
- **`SOLID` (`0x1F`) and `TRACE` (`0x20`):** Corners are stored in bowtie order in OCS; perimeter order is `0 -> 1 -> 3 -> 2`, forming a triangle when corner 3 equals corner 4.
- **`MESH` (`AcDbSubDMesh`):** Stores subdivision level, watertight flag, subdivision vertex count, level-0 vertex positions, packed face rings `[arity, v0, ..., v_{arity-1}, ...]`, edge index pairs, crease weights, and optional per-subentity overrides.
- **`HATCH` (`0x4E`):** From `AC1018`, begins with gradient fill metadata, then elevation, extrusion, pattern name, solid/associative flags, and boundary paths (bit `2` selects a polyline path with optional bulges; otherwise typed edges `1` = line, `2` = circular arc, `3` = elliptical arc, `4` = spline with optional `AC1024+` fit points and tangents). Entity-specific `boundary_handles` follow common entity handles.
- **`MPOLYGON`:** Stores `class_version`, hatch-style gradient metadata (`AC1018+`), elevation, extrusion, pattern name, solid-fill flag, polyline bulge loops, pattern parameters, `pattern_color`, `offset_vector`, and optional degenerate loops.

## 9. `AcDb:AcDsPrototype_1b`, solids, surfaces, and solid history

### 9.1 `AcDb:AcDsPrototype_1b` storage layout (`AC1027`, `AC1032`)

- **File header (min 56 bytes, nominal 128 bytes):** `sig: u32 LE` (`0x6472616A`, `jard`), `header_size`, `unk1`, `version`, `unk2`, `ds_version`, `segidx_offset: u64 LE`, `num_segidx`, `schidx_idx`, `datidx_idx`, `search_idx`, `prvsav_idx`, and `file_size`.
- **Segment header (48 bytes):** `sig: u16 LE` (`0xD5AC`), 6-byte ASCII name (`segidx`, `datidx`, `_data_`, `schidx`, `schdat`, `search`, `blob01`, `prvsav`, or `freesp`), eight `u32 LE` words (`seg_index`, `is_blob01`, `segsize`, `unk2`, `ds_version`, `unk3`, `data_algn_offset`, `objdata_algn_offset`), and 8 padding bytes (`0x55`).
- **`segidx` / `datidx` / `_data_`:** `segidx` holds `num_segidx` entries of `(offset: u64 LE, size: u32 LE)` (`offset == 0` unused). `datidx` holds `(num_entries: u32 LE, unk: u32 LE)` and `(segidx, offset, schema_idx)` triples (skip `segidx == 0`). Each `_data_` record header at `seg_offset + 48 + offset` contains `(size, flags, handle: u64 LE, local_offset)`, pointing to `dlen: u32 LE` at `seg_offset + (objdata_algn_offset << 4) + local_offset`.
- **Multi-page `blob01`:** When `dlen == 0xBB106BB1`, a blob reference lists `total_size: u64 LE`, `num_pages`, `ref_len` (`32 + num_pages * 8`), 16 prefix bytes, and `(page_seg_index, page_size)` pairs. Each `blob01` page header at `page_offset + 48` (32 bytes) stores `start: u64 LE` (`+8`) and `size: u64 LE` (`+24`), covering `[0, total_size)` with no gaps or overlaps.
- **`schidx` / `schdat` / auxiliary:** `schidx` indexes property descriptors and `schdat` holds property entries, schema descriptors, and the `sss` ASCII string table (`AcDbDs::ID`, `ASM_Data`, `Thumbnail_Data`). `search` groups handles by schema index; `prvsav` stores a previous header snapshot; `freesp` lists free extents padded with `0x70`. Later records sharing a handle supersede earlier ones.

### 9.2 Solid, region, body, surface, and history entities

`REGION` (`0x25`), `3DSOLID` (`0x26`), `BODY` (`0x27`), and ACIS-backed surfaces (`SURFACE`, `PLANESURFACE`, `EXTRUDEDSURFACE`, `REVOLVEDSURFACE`, `LOFTEDSURFACE`, `SWEPTSURFACE`, `NURBSURFACE`) share the modeler header:

1. **ACIS/ASM stream:** `AC1012`–`AC1024` carry `B acis_empty`; when false, `B unknown` and `BS version`. `version == 1` (SAT text) repeats `(BL block_size, bytes)` until `0`, decoding bytes `> 32` as `159 - b`; save formats below `200` and some `400` streams omit `End-of-ACIS-data`. `version == 2` (binary SAB) starts at the current bit cursor (not necessarily byte-aligned) through its end marker. `AC1027`+ omits `acis_empty` and loads primary streams from `AcDb:AcDsPrototype_1b` by handle.
2. **Wireframe and trailing fields:** `B wireframe_present`, optional wire records and silhouette records (`BLL` viewport ID on `AC1027`+, else `BL`), `B acis_empty_bit` (`AC1021`+, or `AC1018` surfaces where `0` can gate a second inline SAB), and surface `(u_isolines: BS, v_isolines: BS)` or solid material/revision/visual-style/history fields.
3. **Units:** Drawing coordinates inside embedded ACIS/ASM streams are in drawing units. Unit-bearing SAT streams carry millimetres per unit on header line 3; unitless SAT streams fall back to `INSUNITS`/`MEASUREMENT`. Binary SAB streams record millimetres per unit in `header.scale`, rescaled from centimetres by `mm_per_unit / 10.0`. Unit scaling converts points, vertex/edge/face tolerances, body transform translations, analytic and cached NURBS carriers, line edge and line coedge `use_curve` parameter intervals, procedural curve/surface fit tolerances and supported construction lengths, and parameter-curve coordinates and metadata (`scale_chart`) using each owning surface's parameter rule: `[s, s]` for planes, `[1, s]` for cylinders and cones (angle `u`, axial length `v`), and `[1, 1]` for spheres, tori, NURBS, and polygonal surfaces. Inline support pcurves inside intersection and surface-curve definitions use the same per-surface rule. Unscalable or undecoded procedural payloads remain flagged with `dwg/acis.scale-unapplied`.
4. **Parameter-curve consistency:** After unit scaling, coedge parameter curves whose surface images miss their edge vertices beyond the neutral coincidence allowance are omitted, while each edge keeps its 3D curve and vertices. Unreferenced parameter-curve carriers are dropped, and `dwg/acis.decode-partial` records the omitted use and carrier counts and maximum mismatch per entity handle.
5. **History:** `ACAD_EVALUATION_GRAPH` / `EVALUATION_GRAPH`, `ACSH_*` history nodes (`AcDbEvalExpr` reads `BL nodeid` after `BS value_code`, followed by `AcDbShHistoryNode` and operation parameters), and `ACDBASSOC*SURFACEACTIONBODY` are parsed and reported with explicit untransferred losses.

## 10. Symbol tables, blocks, layouts, viewports, and object links

- **`LAYER`:** `AC1012` and `AC1014` store `frozen`, `off`, `frozen_in_new`, and `locked` as separate bits (negative ACI color also marks off). From `AC1015`, a `BS` bitfield encodes `frozen` (`0x01`), `off` (`0x02`), `frozen_in_new` (`0x04`), `locked` (`0x08`), `plottable` (`0x10`), and `linewt` (`(flags & 0x03E0) >> 5`). Frozen and off states stay on `PresentationLayer::visible`; entities are not dropped.
- **`BLOCK_HEADER` (`0x31`):** Stores `is_anonymous`, `has_attrs`, `is_xref`, `is_xref_overlaid`, `is_loaded` (`AC1015+`), `num_owned` (`AC1018+` when not an xref), `base_point: 3BD`, `xref_pname: T`, insert handle count, `description`, preview size (`AC1015+`), and `insert_units`, `explodable`, `block_scaling` (`AC1021+`). External references remain named external definitions with attach/overlay mode and resolution state. Anonymous `*D...` and `*T...` blocks serving dimensions or tables are omitted from separate emission unless explicitly inserted by the user.
- **`INSERT` (`0x07`) and `MINSERT` (`0x08`):** Store `ins_pt: 3BD`, `scale` (`3BD_1` in `AC1012`–`AC1014`; 2-bit `scale_flag` with `DD` compression from `AC1015`), `rotation: BD`, `extrusion: 3BD`, and `has_attribs: B` (plus `num_owned: BL` from `AC1018`). `MINSERT` adds `num_cols: BS`, `num_rows: BS`, `col_spacing: BD`, and `row_spacing: BD`. Local block point `q` transforms as `ins_pt_wcs + R_ocs * R_z(rotation) * (scale * (q - base_point)) + grid_offset_wcs`, scaled to millimetres. Insert cycles are broken and reported with `dwg/block.cycle`.
- **`ATTDEF` (`0x03`) and `ATTRIB` (`0x02`):** Carry `tag`, `text_value`, `flags` (`0x01` invisible, `0x02` constant, `0x04` verify, `0x08` preset), `field_length`, `prompt` (`ATTDEF` only), `lock_position` (`AC1021+`), and `is_locked_in_block` (`AC1024+`). From `AC1032`, `mtext_type > 1` embeds a common entity header (`entmode`, `num_reactors`, `is_xdic_missing`, `has_ds_data`, raw `BS` color, `ltype_scale`, `ltype_flags`, `material_flags`, `plotstyle_flags`, `shadow_flags`, visual-style flags, `invisible`, `linewt`, and corresponding handles), a standard `MTEXT` body (whose non-empty text replaces `text_value`), and one `BS` separator before `tag` and the trailing attribute fields.
- **Dynamic blocks:** Placed anonymous representations hold `ACDB_BLOCKREPRESENTATION_DATA` (`flag: BS`, `block: H`) referencing the authoring `BLOCK_HEADER`, which links to `ACAD_EVALUATION_GRAPH` and `ACDB_DYNAMICBLOCKPROXYNODE`.
- **`PLOTSETTINGS` and `LAYOUT` (`0x52`):** Paper-space layouts emit separate sheet definitions. `plot_rotation_mode` values `1` and `3` swap sheet width and height (in millimetres). From `AC1018`, `LAYOUT` stores the ordered list of `viewport_handles` belonging to the sheet; its first entry names the overall sheet-frame viewport.
- **`VIEWPORT` (`0x22`) and `VX_TABLE_RECORD` (`0x47`):** `VIEWPORT` stores paper-space `center`, `width`, `height`, and from `AC1015` model-space `view_target`, `view_dir`, `view_twist`, `view_size`, `lens_length`, `front_z`, `back_z`, `view_center` (DCS 2D offset added along the twisted view plane axes), `num_frozen_layers`, `status_flag`, `style_sheet`, `render_mode`, UCS fields, frozen layer handles, and `clip_boundary`. `VX_TABLE_RECORD` stores `name`, `is_on`, and `viewport_handle` (before `AC1018`, `name == "1"` marks the overall sheet-frame viewport). Each sheet skips at most one viewport as the overall sheet frame:
  1. When `LAYOUT.viewport_handles` is non-empty (`AC1018+`), skip its first entry if it matches a viewport on the sheet; otherwise keep all viewports.
  2. Else when any `VX_TABLE_RECORD` references a viewport on the sheet, skip the viewport linked by a record named `"1"`; otherwise keep all viewports.
  3. Else compare camera fields (from the `VIEWPORT` record on `AC1015+`, or from `ACAD` `MVIEW` extended data on earlier releases): skip the viewport only when it is the sole viewport on the sheet with positive `height`, `view_size == height`, zero `view_target`, `+Z` `view_dir`, zero `view_twist`, perspective bit clear, no clip boundary, and either `view_center == center.xy` or (`center.xy == (0, 0)` on the layout's `active_viewport_handle`). Per-viewport frozen layers do not disqualify a frame.
  All other viewports emit `Drawing::View` records showing the root model definition. Null (`0`) frozen-layer handles are ignored; resolved layer overrides remain as attributes and native records and report `dwg/viewport.layer-freeze-not-applied`.
- **`VIEW` (`0x3D`), `UCS` (`0x3F`), `VPORT` (`0x41`), `GEODATA`:** Named `VIEW` records and active `VPORT` map to saved views (perspective FOV derived from `lens_length` on a 24 mm vertical frame when `view_mode & 1` is set). `UCS` and `GEODATA` (`class_version <= 10`) remain in native records and attributes.
- **Grouping/index objects & `EED`:** `GROUP` (`0x48`), `SORTENTSTABLE`, `IDBUFFER`, `LAYER_INDEX`, `LAYER_FILTER`, `SPATIAL_FILTER`, and `SPATIAL_INDEX` remain as native records. In `EED` code-0 strings, `AC1012`–`AC1018` store `(len: u8, codepage: u16 BE, bytes)` and `AC1021`–`AC1032` store `(char_count: u16 LE, UTF-16LE units)`.

## 11. Annotations, dimensions, leaders, and tables

- **`STYLE` TrueType metadata:** `ACAD` `EED` stores the typeface name (group `1000` / code `0x00`) and charset/pitch/family/weight flags (group `1071` / code `0x47`).
- **`TEXT` (`0x01`), `MTEXT` (`0x2C`), `RTEXT`, `ARCALIGNEDTEXT`:** `TEXT` uses compact `dataflags` from `AC1015`. `MTEXT` masks background fill flags with `0x11` in `AC1032` (versus `0x01` in `AC1018`–`AC1027`) and appends `is_not_annotative: B` in `AC1032`. Control codes (`%%c`, `%%d`, `%%p`, `%%%`, `%%u`/`%%o`/`%%k`, `%%nnn`, `\P`/`\N`/`\X`, `\~`, `\S...;`, `\f`/`\F`, `\C`/`\c`, `\H`/`\W`/`\T`/`\Q`/`\A`/`\p`, `\U+XXXX` surrogates, `\M+nXXXX`) decode while keeping raw text. `FIELD` objects link via `xdic -> ACAD_FIELD -> TEXT`.
- **Dimensions & `DIMSTYLE`:** Supports `ORDINATE` (`0x14`), `LINEAR` (`0x15`), `ALIGNED` (`0x16`), `ANG3PT` (`0x17`), `ANG2LN` (`0x18`), `RADIUS` (`0x19`), `DIAMETER` (`0x1A`), `LARGE_RADIAL_DIMENSION`, and `ARC_DIMENSION`. Measurements are computed in OCS (linear scaled by `|DIMLFAC|`; `ANG3PT` selects reflex vs minor sweep via the definition point); mismatches against stored `act_measurement` emit a diagnostic loss. `ACAD` `DSTYLE` `EED` overrides `DIMSTYLE` variables; `DIMTOL`/`DIMLIM` emit deviation/limit tolerances. `DIMASSOC` gates intersection subentity fields on `num_intsectobj > 0`.
- **`LEADER` (`0x2D`), `MULTILEADER`, `MLEADERSTYLE`:** Leader lines encode breaks as `(num_break_info: BL, [segment_index: BL, num_breaks: BL, (start: 3BD, end: 3BD)...]...)`.
- **`TOLERANCE` (`0x2E`):** Parses `{\Fgdt;...}` symbols, `%%v` dividers, and `\n` rows into `GeometricTolerance`, `Datum`, and `DatumSystem` records (setting `composite_of` only when consecutive rows share tolerance kind). A row holds the symbol box, then the tolerance boxes, then the datum boxes: the boxes after the symbol that hold a value or no letters, at most two, are tolerance boxes, and each later box keeps its place as a datum precedence.
- **Tables (`ACAD_TABLE`, `TABLECONTENT`, `TABLEGEOMETRY`, `TABLESTYLE`, `CELLSTYLEMAP`):** `CMTC` colors always encode `(index: BS, rgb: BL, flag: RC)`. Before `AC1024`, `ACAD_TABLE` uses grid cell records (`cell.type == 2` block cells read `has_attr_defs: B`, optional `(num_attr_defs: BL, [attdef: H, index: BS, text: T]...)`, then a separate `additional_data_flag: B`); from `AC1024`, it stores `TABLECONTENT` fields, break-row trailer, and trailing `tablestyle` handle.
- **Revision clouds:** `LWPOLYLINE` entities carrying `RevcloudProps` `EED` emit a linked note retaining raw typed items.

## 12. Appearances, media, lighting, and proxies

- **Colors, transparency, lineweights, `LTYPE`:** ACI `1..=255` maps to the fixed 256-entry RGB palette; `0` = `ByBlock`, `256` = `ByLayer`, flag `0x40` resolves against `DBCOLOR`. Built-in `Global`, `ByLayer`, and `ByBlock` materials (matched case-insensitively) and materials whose diffuse flag is `0` with no textures do not mask resolved entity color or transparency; materials with an explicit diffuse override color or texture bind directly. Along an `INSERT` chain, entities inside reusable blocks with `ByBlock` color or `ByLayer` color on layer `"0"` omit their own color and appearance binding so the enclosing `INSERT` occurrence binding (`Nearest`) propagates through nested inserts; explicit colors and `ByLayer` on non-`"0"` layers bind directly and override enclosing inserts. Packed `ENC` transparency high byte encodes `0` `ByLayer`, `1` `ByBlock`, `2` explicit alpha (`0` clear, `255` opaque), `3` `ByEntity`. Lineweight codes `0..=23` map to `0.00 mm`–`2.11 mm`; `28` and `29` = `ByLayer`, `30` = `ByBlock`, `31` = `LWDEFAULT`. Per-entity linetype and lineweight are not carried on neutral bodies, occurrences, or appearances and remain in native records only. `LTYPE` always carries a 256-byte single-byte `strings_area` before `AC1021`, and a 512-byte UTF-16LE `strings_area` from `AC1021` only when a dash sets `shape_flag & 2`.
- **Materials, styles, lighting, render:** `MATERIAL` stores fixed diffuse/ambient/specular/reflection/opacity/bump/refraction fields plus `AC1021+` lighting extensions. `VISUALSTYLE` stores `BS`/`RC` fields before `AC1024`, `(value, int_flag: BS)` pairs from `AC1024`, and 30 extended pairs from `AC1027`. `LIGHT`, `LIGHTLIST`, `SUN`, `SUNSTUDY`, `RENDERSETTINGS`, `MENTALRAYRENDERSETTINGS` (with `light_luminance_scale: BD`), `RAPIDRTRENDERSETTINGS`, `RENDERENVIRONMENT`, `RENDERGLOBAL`, `RENDERENTRY`, `CAMERA`, and the six `*_BACKGROUND` classes retain structured native records.
- **Media:** `IMAGE` shares layout with `WIPEOUT` and resolves external paths via `IMAGEDEF`. `PDFUNDERLAY`/`DWFUNDERLAY`/`DGNUNDERLAY` guard optional `num_clip_inverts` against remaining bits because `AC1018` may set `flag & 16` without trailing vertices. `OLE2FRAME` carries a 128-byte corner header (`3RD` corners at offset `2`, `cfb_size: u32 LE` at offset `124`) before optional Compound File Binary data. `POINTCLOUD`/`POINTCLOUDEX` keep external reference metadata and emit a loss.
- **Proxies and proxy graphics:** `PROXY_ENTITY` (`0x1F2`) and `PROXY_OBJECT` (`0x1F3`) store `class_id: BL` (`AC1015+`), optional `"cn:<cpp_name>"` (`AC1018+`), version words (`BL` before `AC1032`; `(dwg_version: BL, maint_version: BL)` from `AC1032`), and `from_dxf: B` gating `(code: BS, value)` DXF groups terminated by `0` (strings live in the trailing string stream on `AC1021+`; any opaque tail in both data and string sub-streams is consumed after framing). Entity common headers may embed vector proxy graphics `(total_size: u32 LE, chunk_count: u32 LE)` with chunk opcodes for curves (`2`–`7`, `32`, `33`, `44`), meshes/shells (`8`, `9` with outer + hole loops triangulated by planar hole-bridging ear clipping), texts (`10`, `11`, `36`, `38`), attributes (`14`, `16`, `18`–`20`, `22`, `23`, `25`, `34`), and transform stacks (`29`–`31`). Unrecognized opcodes emit an explicit loss.
