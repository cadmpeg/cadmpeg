<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PRC and 3D PDF open items

### PRC-01. Schema-entry skipping and compressed IEEE-754 double encoding

**Question.** Do independent ISO 14739-1 exporters emit additional schema delta token payloads (such as string or nested type descriptors) when `number_of_schema_entries > 0`, or alternate compressed IEEE-754 double encodings beyond those decoded here?

**Known.** The bounded MSB-first compressed IEEE-754 double decoder (handling `0.0`, `±1.0`, dictionary repeats, full 64-bit big-endian IEEE-754 values, and byte-difference mantissa/exponent patches while rejecting `NaN`/`±Inf`), bounded schema-entry skipper (`(entity_type, token_count, tokens[])`), and `ModelFileData` (`301`) real attribute pairs (`pair_type == 2`), `unit_from_CAD_file`, `unit` scalar, and root occurrence references are implemented and covered by clean-room synthetic streams.

**Need.** Construct minimal PRC files from independent ISO 14739-1 exporters that differ only in a single real attribute value and in schema version pairs, then compare the inflated `FileStructureGlobals` and `ModelFileData` bitstreams bit by bit.

### PRC-02. Exact B-rep geometry and topology sections

**Question.** Which ISO 14739-1 topology (`PRC_TYPE_TOPO_*`), surface (`PRC_TYPE_SURF_*`), and curve (`PRC_TYPE_CRV_*`) entity encodings appear in `FileStructureGeometry` and `FileStructureExtraGeometry` across analytic and NURBS bodies, including compressed B-rep streams?

**Known.** `FileStructureGeometry` (`306`) parsing and lowering into neutral `cadmpeg-ir` are implemented for `PRC_TYPE_TOPO_Context` (`140`), `PRC_TYPE_TOPO_BrepData` (`143`–`151`), `PRC_TYPE_TOPO_SingleWireBody` (`141`–`152`), analytic and NURBS surfaces (`101`, `102`, `103`, `109`, `112`, `113`), 3D curves (`17`, `18`, `21`, `25`, `27`), and 2D UV pcurves (with analytic projection fallback on planes, cylinders, cones, spheres, and tori). Shared vertices/edges are deduplicated, `radial_next` rings are linked, and bodies bind to `PartDefinition` records via `RI_BrepModel` (`232`). `prc/geometry.decode-pending` is suppressed only when `306` decodes and lowers cleanly and `307` is empty; compressed B-rep (`PRC_TYPE_TOPO_BrepDataCompress` = `142`), unsupported procedural surfaces/curves, and non-empty `FileStructureExtraGeometry` (`307`) continue to emit `prc/geometry.decode-pending`.

**Need.** Export a single-body block, cylinder, cone, sphere, torus, and NURBS face as PRC and STEP AP242, then compare decoded `FileStructureGeometry` bitstreams against the STEP geometry.

### PRC-03. Display tessellation sections and face associations

**Question.** Which exporter-specific compressed tessellation variants (quantized coordinates/normals, markup tessellations, or textured/UV attributes) appear inside `FileStructureTessellation` (`305`)?

**Known.** `FileStructureTessellation` (`305`) decoding and lowering are implemented for `PRC_TYPE_TESS_3D` (`172`, with `PRC_TYPE_TESS_Face` `176` triangle lists, strips, and fans, unit normals, and per-face/per-RI appearance bindings) and `PRC_TYPE_TESS_3DWire` (`173` wireframe polylines). `prc/tessellation.decode-pending` is emitted only when unsupported tessellation variants appear or decoding fails.

**Need.** Export a faceted cube and a tessellated curved solid across independent PRC exporters with known vertex positions and normals, then compare the inflated `FileStructureTessellation` bitstreams against the source mesh tables.

### PRC-04. Product occurrence tree, placements, units, and 3D PDF view metadata

**Question.** How do multi-file-structure cross-references, `prototype` overrides, and exporter-specific header flags combine across assemblies exported from independent CAD applications?

**Known.** `FileStructureGlobals` (`303`) parsing (references, tessellation parameters, unit scale, RGB color table, materials `14`, styles `15`, and Cartesian `204` / general `205` transforms), `FileStructureTree` (`304`) parsing (`308`, `302`, `231`–`235`), and lowering into neutral `cadmpeg-ir` (`ProductDefinition`, `Occurrence`, unit-scaled `Transform`, `Appearance`, `AppearanceBinding`, `PointCloud`) are implemented alongside 3D PDF `/Type /3DView` and `/Type /3DNode` extraction. `prc/tree.decode-pending` is emitted only when unsupported entities appear or decoding fails.

**Need.** Export a two-part assembly with a known rigid translation and rotation to standalone PRC and 3D PDF across independent exporters, then compare `FileStructureGlobals`, `FileStructureTree`, `ModelFileData`, and PDF 3D view objects against the known transforms.
