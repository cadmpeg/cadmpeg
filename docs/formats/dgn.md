<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Bentley MicroStation DGN (`.dgn`)

Bentley MicroStation DGN files occur in two distinct binary container formats: V7 (Intergraph Standard File Format, ISFF) and V8 (Microsoft Compound File Binary, CFB).

## V7 (ISFF)

A V7 DGN file is a flat sequence of little-endian 16-bit-word-framed elements.

### Element Header

Every element begins with a 4-byte header:

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u16` LE | Bit 15: deleted flag. Bits 14..8: element type (`0..127`). Bit 7: complex flag. Bits 5..0: level (`0..63`). |
| `0x02` | `u16` LE | `words_to_follow` (`wtf`). Total element size is `(wtf + 2) * 2` bytes. |

The word value `0xFFFF` terminates the element stream as the EOF sentinel.

### Terminal Control Block (Element Type 9)

The file starts with an element of type `9` (Terminal Control Block, TCB), with the deleted and complex flags cleared. Standard files store a `wtf` of `766` (1536 bytes).

Fixed offsets relative to the start of the TCB element:

| Offset | Encoding | Field |
| --- | --- | --- |
| `1112` | Middle-endian `u32` (`hi` word at `+0`, `lo` word at `+2`) | `sub_per_master` |
| `1116` | Middle-endian `u32` (`hi` word at `+0`, `lo` word at `+2`) | `uor_per_sub` |
| `1120` | 2-byte ASCII | `master_unit_label` |
| `1122` | 2-byte ASCII | `sub_unit_label` |
| `1214` | `u8` bitfield | Bit `0x40` set marks a 3D file; clear marks a 2D file. |
| `1240` | VAX D-float (`8` bytes) | Global origin `X` in UORs |
| `1248` | VAX D-float (`8` bytes) | Global origin `Y` in UORs |
| `1256` | VAX D-float (`8` bytes) | Global origin `Z` in UORs |

When both `sub_per_master` and `uor_per_sub` are non-zero, dividing the global origin UORs by `sub_per_master * uor_per_sub` yields master units.

### VAX D-float Conversion

Each VAX D-float occupies four little-endian 16-bit words `(w0, w1, w2, w3)`:

- Sign bit: bit 15 of `w0`.
- Biased exponent: `(w0 >> 7) & 0xFF`. When zero and sign is zero, the value is `0.0`. When zero and sign is one, the value is a reserved operand.
- Value for non-zero exponent: `(-1)^sign * 0.1f * 2^(exp - 128)`, equal to `(-1)^sign * 1.f * 2^(exp - 129)` where `f` is the 55-bit fraction formed by `((w0 & 0x7F) << 48) | (w1 << 32) | (w2 << 16) | w3`.

### Common Element Types

Element type `5` carries the color table. Element types `2, 3, 4, 6, 7, 11, 12, 14–19, 21–28, 33–37, 87, 88, 94–97, 106, 107` carry graphic or cell geometry. Element types `8`, `9`, `10`, and `66` carry control and application records.

`dgn/container.noncanonical` carries strict floor Warning (CADIR §3.2) in both
forms: the reader recovers from a container deviation or a damaged element
stream.

## V8 (OLE2/CFB)

A V8 DGN file is a Microsoft Compound File Binary (CFB v3/v4) container with signature `D0 CF 11 E0 A1 B1 1A E1`.

### Detection Signature

To distinguish DGN V8 from other CFB-based CAD formats, the root directory carries DGN-specific entries:

- `Dgn~H` or `Dgn^H` paired with at least one of `Dgn~Mf`, `Dgn-Md`, `Dgn-Mh`, `Dgn~S`, `Dgn^Nm`, or `Dgn^Ix`; or
- `Dgn~Mf` paired with `Dgn-Md` or `Dgn-Mh`.

### Streams and Storages

| Path | Role | Encoding |
| --- | --- | --- |
| `Dgn~H` | File header | 20-byte prefix followed by a zlib (RFC 1950) stream (or direct zlib stream starting at offset `0`). |
| `Dgn~Mf` | Manifest | zlib (RFC 1950) stream. |
| `Dgn~S` | Session / settings | Binary stream. |
| `Dgn-Md/#<hex>/Dgn~Mh` | Model header | zlib (RFC 1950) stream containing fixed numeric fields followed by tagged UTF-16LE records. |
| `Dgn-Md/#<hex>/Dgn^G/*` | Model graphic elements | Storage holding chunked element streams (commonly 16-byte header + zlib payload). |
| `Dgn-Md/#<hex>/Dgn^C/*` | Model control elements | Storage holding chunked control element streams. |
| `Dgn^Ix/Dgn~Mix` | Model index | zlib (RFC 1950) stream. |
| `Dgn^Nm/*` | Non-model tables | Storage holding chunked table streams (commonly 16-byte header + zlib payload). |
| `\x05SummaryInformation` | OLE summary properties | `[MS-OLEPS]` property set (`FMTID F29F85E0-4FF9-1068-AB91-08002B27B3D9`), optionally carrying a `VT_CF` `CF_DIB` thumbnail at PID `17`. |
| `\x05DocumentSummaryInformation` | OLE document summary | `[MS-OLEPS]` property set (`FMTID D5CDD502-2E9C-101B-9397-08002B2CF9AE`). |

### Model Header Tagged Text Records

Inside an inflated `Dgn~Mh` stream, UTF-16LE string fields follow a 12-byte record prefix:

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u16` LE | Record flag/length word (`0x10xx`). |
| `0x02` | `u16` LE | Marker `0x56D2` (bytes `D2 56`). |
| `0x04` | `u32` LE | Field ID (`1` = model name, `2` = description, `19` = master unit label, `20` = sub unit label). |
| `0x08` | `u32` LE | Byte length of the following string value, including its 2-byte prefix. |
| `0x0C` | 2 bytes | String prefix `FF FD` followed by UTF-16LE code units. |

### OLE Thumbnail Extraction

When `\x05SummaryInformation` contains property ID `17` (`VT_CF`, type `71`) with built-in clipboard format `-1` (`0xFFFFFFFF`) and a leading `u32` LE tag equal to `8` (`CF_DIB`), the remaining bytes hold a Windows `BITMAPINFOHEADER` DIB. Prepending a 14-byte `BITMAPFILEHEADER` (`"BM"`, total file size, reserved zero, pixel-data offset derived from header size and color-table length) produces a standalone `image/bmp` asset.
