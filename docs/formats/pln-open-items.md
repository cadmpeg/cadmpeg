<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Graphisoft ArchiCAD PLN/PLA open items

### PL-5391. `ROF FDB ` `BL` header descriptor bytes (`+0x09..+0x0B`) and inner payload checksum (`+0x21`)

**Question.** What exact fields do bytes `+0x09` and `+0x0A` encode across `BL` block kinds, and which checksum or hash algorithm produces the `u32` LE word at `+0x21` before inner `QuickLZ` streams?

**Known.** Byte `+0x08` is `0x01` across all observed top-level `BL` blocks. Byte `+0x09` clusters around `0xA1..0xA8` and `0xB1..0xB7`, and byte `+0x0A` clusters around `0x80` and `0x84..0x86`. The `u32` LE word at `+0x21` does not match standard IEEE CRC-32 or Adler-32 over either the compressed or decompressed bytes.

**Need.** Compare minimal `ROF FDB ` v2 project files with single-byte payload edits inside a compressed `BL` block to identify the `+0x09..+0x0B` flags and `+0x21` checksum algorithm.

### PL-5391A. `0xFDE9`, `0xFDEA`, and `0xFDEB` directory/index semantics and root header word (`0x3F`)

**Question.** How do `0xFDE9` (primary directory), `0xFDEA` (cluster descriptors), and `0xFDEB` (secondary index) map GUIDs to file offsets and `ZBLK` super-blocks, and what version/build value does the `u32` LE word at `0x3F` inside `0xFDE8` represent?

**Known.** Observed files contain exactly one `0xFDE8`, one `0xFDE9`, one `0xFDEB`, and one `0xFDEA` per `ZBLK` super-block. Different files from the same release share the same `0x3F` value (`0x8236`), while a file from another release records a distinct value (`0x951A`).

**Need.** Save minimal projects across known ArchiCAD releases (for example 22 through 28) and diff `0xFDE8`..`0xFDEB` after adding a single element to verify the version/build word and directory entry structure.

### PL-5391B. `.pla` archive embedded-library framing vs `.pln` solo projects

**Question.** Do ArchiCAD 17+ `.pla` archive files add extra block kinds or trailing embedded-library sections beyond the standard `.pln` `ROF FDB ` v2 stream?

**Known.** PRONOM `fmt/1913` documents that both `.pln` and `.pla` files from ArchiCAD 17 onward open with `ROF FDB `. No real `.pla` sample was available during initial L0 derivation.

**Need.** Inspect a minimal saved `.pla` archive alongside its equivalent `.pln` solo project to verify whether library parts and textures live solely inside `BL` blocks or in a distinct archive trailer.

### PL-5391C. Legacy ArchiCAD 6–9 (`MM`/`mm`/`WW`) and ArchiCAD 10–16 container layouts

**Question.** What framing, compression, and section-table formats govern legacy ArchiCAD 6–9 (`fmt/1955`) and ArchiCAD 10–16 project files preceding the `ROF FDB ` container?

**Known.** PRONOM `fmt/1955` documents `mm*ArchiCAD`, `MM*ArchiCAD`, and `WW*ArchiCAD` headers for ArchiCAD 6–9. ArchiCAD 10–16 framing is absent from the current sample set.

**Need.** Collect minimal ArchiCAD 6–9 and 10–16 project files to verify detection signatures, header fields, and body layouts.
