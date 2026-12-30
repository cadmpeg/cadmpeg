<!-- SPDX-License-Identifier: Apache-2.0 -->

# `cadmpeg-codec-jt`

Read-only inspector and decoder for standalone Siemens JT (`.jt`, ISO 14306) files.

<!-- generated: capability jt -->

Support: L1 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-jt-jt)).

<!-- /generated: capability jt -->

- Content detection validates the 80-byte `Version <major>.<minor>` header, byte order, zero reserved word, and table-of-contents framing across JT 8.x, 9.x, and 10.x.
- Container inspection (`inspect`) lists the JT version, byte order, table-of-contents offset, logical scene-graph segment ID, and every data segment with its type and compression envelope (uncompressed, ZLIB, or LZMA).
- Bounded decode projects logical scene-graph structure (assemblies, parts, instances, transforms, external partition references, and range-LOD selection), material diffuse colors, and JT 9 topologically compressed tri-strip meshes (coordinates, normals, vertex colors, texture coordinates, and vertex flags) through `cadmpeg-jt`, while reporting unread segment types and unsupported version encodings through explicit loss codes.
