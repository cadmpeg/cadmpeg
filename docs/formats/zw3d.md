<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ZW3D `.z3`, `.z3prt`, and `.z3asm` container specification

A ZW3D file (`.z3` multi-object project container, `.z3prt` single-object part, or `.z3asm` single-object assembly) stores Overdrive kernel data inside a custom binary container opened by an ASCII asterisk-padded preamble. Legacy VX CAD/CAM files (`.vx` and older `.z3` files) share the same 768-byte preamble layout with a `VX` prefix in place of `Z3`.

## 1. Standard 768-byte preamble (`zw3d:z3`, `zw3d:vx-legacy`)

The standard preamble spans offsets `0x000..0x300` (768 bytes) and consists of newline-terminated (`0x0A`) ASCII lines padded with asterisk bytes (`*`, `0x2A`):

| Offset | Length | Content |
| --- | --- | --- |
| `0x000..0x002` | 2 | Magic prefix: `Z3` (`0x5A 0x33`) for `zw3d:z3` or `VX` (`0x56 0x58`) for `zw3d:vx-legacy`. |
| `0x002..0x07F` | 125 | Asterisk padding (`0x2A`). |
| `0x07F` | 1 | Line delimiter (`0x0A`). |
| `0x080..0x082` | 2 | Line 2 fixed prefix `@,` (`0x40 0x2C`). |
| `0x082..0x0B3` | 49 | Line 2 header field bytes, trailing-padded with `*`. |
| `0x0B3..0x0FF` | 76 | Reserved asterisk padding (`0x2A`). |
| `0x0FF` | 1 | Line delimiter (`0x0A`). |
| `0x100..0x11E` | 30 | Line 3 header field bytes, trailing-padded with `*`. |
| `0x11E..0x17F` | 97 | Reserved asterisk padding (`0x2A`). |
| `0x17F` | 1 | Line delimiter (`0x0A`). |
| `0x180..0x18A` | 10 | Line 4 header field bytes, trailing-padded with `*`. |
| `0x18A..0x1FF` | 117 | Reserved asterisk padding (`0x2A`). |
| `0x1FF` | 1 | Line delimiter (`0x0A`). |
| `0x200..0x2FF` | 255 | Asterisk padding (`0x2A`). |
| `0x2FF` | 1 | Line delimiter (`0x0A`). |

When line 1 matches `Z3` + 125 `*` + `\n` and the input is shorter than `0x300` bytes or has altered padding/delimiters in lines 2 through 5, the preamble classifies as `zw3d:z3` and emits `zw3d/container.noncanonical`.

## 2. Variant `Z3` preamble (`zw3d:z3-variant`)

Single-object `.z3prt` and newer ZW3D files open with the 8-byte prefix `Z3******` (`5A 33 2A 2A 2A 2A 2A 2A`) and may differ from the fixed 768-byte line layout after byte 8. Detection accepts `Z3******` at high confidence when a known internal marker appears within the first 64 KiB, and at medium confidence when at least 14 contiguous `*` bytes follow `Z3` terminated by `\n` (or at least 32 contiguous `*` bytes).

## 3. Body markers and embedded preview payloads

The container body follows the preamble (`[preamble_len, EOF)`). Known ASCII markers inside ZW3D containers are:

- `CGAT`
- `DMAT`
- `PMIDMAT`
- `WINDOWSNT`
- `ZWSOFT`

Standard PNG (`\x89PNG\r\n\x1a\n` with `IHDR` through `IEND`) and BMP (`BM` with consistent `file_size`, `dib_size`, `planes`, and `bpp`) image streams found during bounded body scanning are cataloged as embedded preview images.
