<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PRC and 3D PDF open items

### PRC-01. Schema-entry skipping and compressed IEEE-754 double encoding

**Question.** What exact bit-level token layout encodes schema difference entries (`number_of_schema_entries > 0`) and ISO 14739-1 compressed IEEE-754 double values inside `FileStructureGlobals` and `ModelFileData`?

**Known.** When `authoring_version` exceeds `minimal_version_for_read`, `FileStructureGlobals` can start with a non-zero `number_of_schema_entries` count preceding entity type `303`. Attribute pairs with pair type `2` and the `ModelFileData` unit scalar store compressed IEEE-754 double values using ISO 14739-1 dictionary-indexed mantissa/exponent coding.

**Need.** Construct minimal PRC files that differ only in a single real attribute value and in schema version pairs, then compare the inflated `FileStructureGlobals` and `ModelFileData` bitstreams bit by bit.

### PRC-02. Exact B-rep geometry and topology sections

**Question.** Which ISO 14739-1 topology (`PRC_TYPE_TOPO_*`), surface (`PRC_TYPE_SURF_*`), and curve (`PRC_TYPE_CRV_*`) entity encodings appear in `FileStructureGeometry` and `FileStructureExtraGeometry` across analytic and NURBS bodies, including compressed B-rep streams?

**Known.** `FileStructureGeometry` starts with entity type `306` (`PRC_TYPE_ASM_FileStructureGeometry`) and `FileStructureExtraGeometry` starts with entity type `307` (`PRC_TYPE_ASM_FileStructureExtraGeometry`). Both sections store zlib-compressed MSB-first bitstreams containing topological context records, exact bodies, shells, faces, loops, coedges, edges, vertices, and curve/surface definitions.

**Need.** Export a single-body block, cylinder, cone, sphere, torus, and NURBS face as PRC and STEP AP242, then compare decoded `FileStructureGeometry` bitstreams against the STEP geometry.

### PRC-03. Display tessellation sections and face associations

**Question.** How do `FileStructureTessellation` (`305`) `PRC_TYPE_TESS_3D` records encode indexed triangle lists, strips, fans, normals, face groups, and wireframe curves, and how do they bind to `FileStructureTree` representation items?

**Known.** `FileStructureTessellation` is section 3 of each `FileStructure`, stored as a zlib-compressed bitstream opening with entity type `305` (`PRC_TYPE_ASM_FileStructureTessellation`). Some PRC files store empty tessellation sections (3 inflated bytes) alongside exact geometry, while others store full display meshes.

**Need.** Export a faceted cube and a tessellated curved solid to PRC with known vertex positions and normals, then compare the inflated `FileStructureTessellation` bitstreams against the source mesh tables.

### PRC-04. Product occurrence tree, placements, units, and 3D PDF view metadata

**Question.** How do `FileStructureTree` (`304`) product occurrence records, `ModelFileData` root occurrence links, per-structure unit scales in `FileStructureGlobals` (`303`), and PDF `/Type /3DView` / `/Type /3DNode` dictionaries combine to define assembly placements and display metadata?

**Known.** Multi-part PRC streams store multiple `FileStructure` blocks linked from `ModelFileData` and `FileStructureTree` (`304`). 3D PDF containers carry companion `/Type /3DView` dictionaries (`/C2W`, `/CO`, `/P`, `/RM`) and `/Type /3DNode` visibility/matrix entries beside the `/Subtype /PRC` stream object.

**Need.** Export a two-part assembly with a known rigid translation and rotation to standalone PRC and 3D PDF, then compare `FileStructureGlobals`, `FileStructureTree`, `ModelFileData`, and PDF 3D view objects against the known transforms.
