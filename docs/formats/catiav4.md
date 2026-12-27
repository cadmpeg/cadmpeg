<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA V4 `.model` binary specification

A CATIA V4 `.model` file is an 80-byte-record-framed big-endian binary database. All multi-byte integer and IEEE 754 floating-point values are big-endian. String fields in the file header use IBM EBCDIC code page 037 (`CP037`), padded with `0x40`. Strings inside the data chunk use ASCII.

## 1. Fixed file header (`0x00..0xF0`)

The file opens with three 80-byte (`0x50`) header records.

### Record 0 (`0x00..0x50`)

80-byte EBCDIC `CP037` model name, right-padded with `0x40`.

### Record 1 (`0x50..0xA0`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 8 | `[u8; 8]` | Fixed ASCII signature `CATIA   ` (`43 41 54 49 41 20 20 20`). |
| `0x08` | 24 | `[u8; 24]` | Zero padding bytes (`0x00`). |
| `0x20` | 4 | `u32` BE | Header version word. |
| `0x24` | 44 | `[u8; 44]` | Zero padding bytes (`0x00`). |

### Record 2 (`0xA0..0xF0`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 40 | `[u8; 40]` | EBCDIC `CP037` model identifier and creation timestamp string. |
| `0x28` | 8 | `[u8; 8]` | Zero padding bytes (`0x00`). |
| `0x30` | 4 | `[u8; 4]` | EBCDIC `CP037` 4-byte character-set tag (for example `ASCI`). |
| `0x34` | 4 | `u32` BE | Platform or mode code. |
| `0x38` | 24 | `[u8; 24]` | Zero padding bytes (`0x00`). |

## 2. Framed chunk stream (`0xF0..EOF`)

Beginning at offset `0xF0`, the stream carries length-prefixed chunks aligned to 80-byte record boundaries.

- **Chunk header record (80 bytes):** `length: u32 BE` followed by 76 EBCDIC space bytes (`0x40`).
- **Chunk payload:** `length` bytes followed by `0..79` EBCDIC space bytes (`0x40`) padding to the next multiple of 80 bytes.
- **Terminator records:** End of file is marked by one or more 80-byte records containing `0xFFFF_FFFF` in bytes `0..4` and 76 bytes of `0x40`.

Standard chunks appear in order:

1. **Chunk 0 — Control header:** Model capacities, chunk word counts, scale factor, summary counts, and tolerance/sheet parameters.
2. **Chunk 1 — Data section:** Sequential 8-byte-word-framed element and metadata records ending with an optional 8-byte ASCII `TCX-` trailer tag.
3. **Chunk 2 — Index section:** Directory index tables ending with an optional 8-byte ASCII `TCX-` trailer tag.

## 3. Control header (Chunk 0)

Offsets are relative to the start of Chunk 0's payload.

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 4 | `u32` BE | Control header byte length (matches the Chunk 0 framing length). |
| `0x0C` | 4 | `u32` BE | Allocated data-area capacity in bytes. |
| `0x10` | 4 | `u32` BE | Allocated index-area capacity in bytes. |
| `0x28` | 4 | `u32` BE | Data section length in 8-byte words (`data_words * 8 == chunk[1].length`). |
| `0x2C` | 4 | `u32` BE | Index section length in 8-byte words (`index_words * 8 == chunk[2].length`). |
| `0x38` | 4 | `u32` BE | Duplicate of `data_words`. |
| `0x3C` | 4 | `u32` BE | Duplicate of `index_words`. |
| `0x50` | 8 | `f64` BE | Model unit/scale factor. |
| `0x98` | 4 | `u32` BE | Summary count of plane elements (`*PLN`). |
| `0x9C` | 4 | `u32` BE | Summary count of surface elements (`*SUR`). |
| `0xA0` | 4 | `u32` BE | Summary count of face elements (`*FAC`). |
| `0xA4` | 4 | `u32` BE | Summary count of volume/solid elements (`*VOL`). |
| `0x4C8` | 8 | `f64` BE | Sheet width in millimeters. |
| `0x4D0` | 8 | `f64` BE | Sheet height in millimeters. |

## 4. Data section records (Chunk 1)

From offset `0` to the start of the optional 8-byte `TCX-` trailer tag, Chunk 1 is a sequence of self-delimiting records aligned to 8-byte words:

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 4 | `u32` BE | Element identifier. |
| `0x04` | 4 | `u32` BE | Total record length `word_len` in 8-byte words (`word_len >= 1`; byte size is `word_len * 8`). |
| `0x08` | `word_len * 8 - 8` | bytes | Record header words and payload. |

### Named element marker

Records with `word_len >= 4` whose bytes `0x10..0x18` equal `00 01 00 01 00 00 00 02` store an 8-byte ASCII space- or NUL-padded name at bytes `0x18..0x20`. System and geometric element names start with `*` (for example `*BASIC`, `*MASTER`, `*AXS`, `*SET`, `*DRAFT`, `*VU`, `*PLN`, `*SUR`, `*CRV`, `*FAC`, `*VOL`). Names without a leading `*` identify solid bodies.

### `*BASIC` metadata record

Inside the `*BASIC` record, the ASCII marker `CATIA SOLUTIONS V4` opens a 48-byte release description string (for example `CATIA SOLUTIONS V4      RELEASE 2.4 FR 4.2.4`). Immediately preceding the marker are a 10-byte creator user string (`marker - 24 .. marker - 14`) and a 14-byte modification timestamp string (`marker - 14 .. marker`).

### `DATAMARK` capability records

Records whose bytes `0x10..0x18` equal ASCII `DATAMARK` store space-padded ASCII capability tags prefixed with `CAT_`.
