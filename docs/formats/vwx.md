<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks `.vwx` binary document specification

A Vectorworks `.vwx` file is a binary document composed of three contiguous regions:

1. A fixed-length big-endian outer header.
2. A little-endian length-prefixed document header record.
3. A body stream of 64-bit little-endian length-prefixed records, stored raw or as a sequence of Snappy-compressed blocks.

## 1. Outer header

Modern Vectorworks documents begin with a 148-byte (`0x94`) big-endian outer header. Earlier Vectorworks 12.5 documents use an 84-byte (`0x54`) outer header.

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 4 | `u32` BE | Document header record length in bytes (`doc_len`, nonzero). |
| `0x04` | 4 | `u32` BE | Reserved zero (`0`). |
| `0x08` | 4 | `u32` BE | Outer header length in bytes (`0x00000094` = 148; `0x00000054` = 84 in Vectorworks 12.5). |
| `0x0c` | 2 | `[u8; 2]` | Fixed tag `0x00 0x20`. |
| `0x0e` | 18 | ASCII NUL-terminated | Version banner string starting with `VectorWorks ` (for example, `VectorWorks 195`, `VectorWorks 203`, `VectorWorks 210`) or `VW` (for example, `VW21.0.3 VW27.0.5`, `VW24.0.0 VW26.0.4`). |
| `0x20` | 14 | ASCII NUL-terminated | License/serial prefix string (omitted from decoded metadata and dialect declarations). |
| `0x34` | 4 | `u32` BE | Internal format version integer (for example, `195`, `203`, `210`, `214`). |
| `0x38` | 2 | `u16` BE | Body endianness and flags (`0x0100` for little-endian body). |
| `0x3a` | 12 | `[u8; 12]` | Fixed ASCII marker `VectorWorks\0`. |
| `0x54` | 4 | `u32` BE | Declared total file length in bytes. |
| `0x62` | 18 | ASCII NUL-terminated | Optional build identifier string of the form `BUILD: <number>`. |
| `0x90` | 2 | `u16` BE | Body compression flag: `0` = raw uncompressed body, `1` = Snappy-framed block stream. |

### Detection signature

A byte stream matches `vwx:document` when all of the following hold:

- Length is at least `0x94` bytes.
- `doc_len` at `0x00` is nonzero, the `u32` BE at `0x04` is `0`, `hdr_len` at `0x08` is `0x94`, and bytes `0x0c..0x0e` equal `0x00 0x20`.
- The NUL-terminated ASCII banner at `0x0e..0x20` begins with `VW` or `VectorWorks `.
- Bytes `0x3a..0x46` equal `VectorWorks\0`.

## 2. Document header record

The document header record spans `[hdr_len, hdr_len + doc_len)`. Its first 4 bytes store `doc_len` again as a little-endian `u32`. A mismatch between the outer header `doc_len` and this little-endian length prefix, or between the declared file length at `0x54` and the actual input length, is noncanonical.

## 3. Body stream

The body stream spans `[hdr_len + doc_len, EOF)`.

### 3.1 Compression framing

- When the compression flag at `0x90` is `0`, the bytes from `hdr_len + doc_len` to EOF are the unpacked record stream directly.
- When the compression flag at `0x90` is `1`, the bytes from `hdr_len + doc_len` to EOF consist of contiguous framed blocks running to EOF with zero trailing bytes:
  - `compressed_len`: `u32` LE nonzero byte length of the block payload.
  - `payload`: `compressed_len` bytes forming one raw Snappy block stream (base-128 varint uncompressed length followed by literal and copy elements, up to 1 MiB uncompressed per block).

### 3.2 Record framing

The unpacked body stream is a sequence of contiguous 64-bit length-prefixed records running to EOF with zero remaining bytes:

- `record_len`: `u64` LE total record length in bytes, including the 8-byte length field (`record_len >= 8`).
- `record_payload`: `record_len - 8` bytes.

## 4. Embedded kernel and image payloads

Unpacked body records contain embedded payloads identified by their native headers:

- **Parasolid neutral-binary transmit streams:** Begin with `PS\x00\x00`, include the ASCII marker `TRANSMIT FILE` within the stream prologue, and declare a `SCH_<modeller>_<schema>_<format>` schema token (such as `SCH_*_*_13006`).
- **Embedded PNG images:** Begin with the 8-byte PNG signature `\x89PNG\r\n\x1a\n`.
