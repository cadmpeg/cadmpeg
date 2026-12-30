<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg-codec-zw3d

Read-only decoder for ZW3D (`.z3`, `.z3prt`, `.z3asm`) and legacy VX CAD/CAM container files into `CadIr`.

<!-- generated: capability zw3d -->

Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#zw3d-z3-z3prt-and-z3asm)).

<!-- /generated: capability zw3d -->

This crate validates the 768-byte asterisk-padded `Z3` and legacy `VX` preambles as well as `Z3******` variant headers, extracts printable ASCII preamble fields, inventories known internal markers (`CGAT`, `DMAT`, `PMIDMAT`, `WINDOWSNT`, `ZWSOFT`) and well-formed embedded PNG/BMP preview images under decode resource ceilings, and reports pending directory, metadata, preview, and Overdrive body decoding as explicit losses.
