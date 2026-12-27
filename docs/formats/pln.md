<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Graphisoft ArchiCAD `.pln` and `.pla` binary specification

Graphisoft ArchiCAD stores solo projects (`.pln`) and self-contained archive projects (`.pla`) in a proprietary binary container. Two container generations are recognized:

1. **Modern `ROF FDB ` v2 container (ArchiCAD 17+, PRONOM `fmt/1913`):** An 8-byte ASCII signature `ROF FDB ` followed by a 24-byte header and a contiguous 16-byte-aligned stream of `BL` blocks and `QuickLZ` 1.5.0 level-1 compressed `ZBLK` super-blocks.
2. **Legacy ArchiCAD 6–9 container (PRONOM `fmt/1955`):** Opens with a 2-byte endian/platform tag (`MM`, `mm`, or `WW`) followed by an `ArchiCAD` ASCII marker inside the first 64 bytes.

All multi-byte integers inside `ROF FDB ` v2 containers are little-endian unless noted otherwise.

## 1. File header (`0x00..0x20`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 8 | `[u8; 8]` | ASCII signature `ROF FDB ` (`52 4F 46 20 46 44 42 20`). |
| `0x08` | 2 | `u16` LE | Block alignment granularity in bytes (`16` in observed files). |
| `0x0A` | 2 | `u16` LE | Container format version (`2` in observed files). |
| `0x0C` | 2 | `u16` LE | Reserved (`0` in observed files). |
| `0x0E` | 2 | `[u8; 2]` | Container flags (`0x01, 0x01` in observed files). |
| `0x10` | 16 | `[u8; 16]` | Zero padding bytes (`0x00`). |

## 2. Top-level record stream (`0x20..EOF`)

Beginning at offset `0x20`, the file consists of contiguous `block_align`-aligned records until EOF. Each record is either a `BL` block or a `ZBLK` compressed super-block.

### 2.1 `BL` block record

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 2 | `[u8; 2]` | ASCII tag `BL` (`42 4C`). |
| `0x02` | 4 | `u32` LE | Block size in `block_align`-byte paragraphs (`byte_len = npara * block_align`). |
| `0x06` | 2 | `u16` LE | Block kind identifier. |
| `0x08` | 1 | `u8` | Block header version (`0x01` in observed files). |
| `0x09` | 2 | `[u8; 2]` | Payload/layout descriptor bytes. |
| `0x0B` | 16 | `[u8; 16]` | Block GUID (present when `byte_len >= 27`). |
| `0x1B` | `byte_len - 27` | bytes | Kind-specific header fields and payload. |

Structural and asset block kinds:

| Kind | Role | Notes |
| --- | --- | --- |
| `0xFDE8` | Root header block | First block at `0x20` (`64` bytes). Offset `+0x1B` holds `u32` LE payload length (`0x14`), `+0x1F` holds a `u32` LE header word, and `+0x23` holds a secondary 16-byte GUID. |
| `0xFDE9` | Primary directory | Present once per observed file. |
| `0xFDEA` | Cluster descriptor | Count matches the number of `ZBLK` super-blocks in observed files. |
| `0xFDEB` | Secondary index | Present once per observed file. |
| `0xFFDC` | Auxiliary directory | Appears multiple times per file. |
| `0x00C2` | Embedded PNG | Carries a `u32` LE length-prefixed PNG stream (`89 50 4E 47 0D 0A 1A 0A` .. `IEND`). |
| `0x0112` | Preview cache | Carries length-prefixed MIME entries `0x0A "image/jpeg"` followed by `u32` LE byte length and raw JPEG bytes (`FF D8 FF`). |

### 2.2 `ZBLK` compressed super-block

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 16 | `[u8; 16]` | Fixed marker `79 A8 A9 96 45 B4 4A F3 98 38 33 C3 3A 06 1B 06`. |
| `0x10` | 8 | `u64` LE | Declared total uncompressed byte length across all chunks. |
| `0x18` | 8 | `u64` LE | Chunk count `N` (`N >= 1`). |
| `0x20` | variable | chunks | `N` consecutive chunks of `(comp_len: u32 LE, qlz_frame: [u8; comp_len])`. |
| `pos` | 2 | `u16` LE | Trailing zero pad count `pad_len = (block_align - ((pos + 2) % block_align)) % block_align`. |
| `pos + 2` | `pad_len` | `[u8; pad_len]` | Zero bytes aligning the next record to `block_align`. |

Each chunk uses `QuickLZ` 1.5.0 level-1 framing (`flags & 0x0C == 0x04`):

- `flags & 0x02 == 0`: 3-byte header `(flags: u8, csize: u8, dsize: u8)` (`0x44` uncompressed).
- `flags & 0x02 != 0`: 9-byte header `(flags: u8, csize: u32 LE, dsize: u32 LE)` (`0x46` uncompressed, `0x47` compressed).

Multi-chunk `ZBLK` records split payloads above `1 MiB` (`0x100000` bytes). Concatenating all decompressed chunks yields an exact sequence of inner `BL` blocks totaling `declared_uncompressed_len` bytes.

### 2.3 Inner `QuickLZ` `BL` payloads

Certain `BL` blocks (both top-level and inside unpacked `ZBLK` super-blocks) wrap their payload in a `QuickLZ` 1.5.0 level-1 frame at block offset `+0x25` (`37`), preceded by:

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x1B` | 2 | `u16` LE | Inner `QuickLZ` compressed frame length (`csize`). |
| `0x1D` | 4 | `u32` LE | Inner `QuickLZ` decompressed payload length (`dsize`). |
| `0x21` | 4 | `u32` LE | Checksum/tag word (algorithm unresolved). |
| `0x25` | `csize` | bytes | `QuickLZ` 1.5.0 level-1 frame whose header matches `csize` and `dsize`. |
