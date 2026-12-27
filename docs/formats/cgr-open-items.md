<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA Graphical Representation (`.cgr`) open items

### CG-5401. Packed and compressed `SceneGraph` payload and tessellation primitive layout

**Question.** What framing, compression header, and record layout encode `3DFaceGP` / triangle-strip vertices, normals, indices, and texture coordinates inside a standalone `.cgr` `SceneGraph` stream when it does not open with `V5_CFV2\0` or `A3 FF`?

**Known.** A standalone CATIA V5 `.cgr` file wraps `SceneGraph` in an outer `V5_CFV2` stream directory without `Data` or `MainDataStream`. `SceneGraph` payloads can store compressed or binary graphic primitive streams (including `BagRep` / `3DRep` containers) carrying tessellated geometry without exact B-rep surfaces.

**Need.** Export a unit cube, a cylinder, and a sphere from CATIA V5 as standalone `.cgr` files (uncompressed and with cache compression enabled), then compare the `SceneGraph` stream bytes and primitive headers to establish vertex, normal, index, and compression framing.

### CG-5401A. Standalone `Header` stream layout and bounding-box fields

**Question.** Which offsets inside the outer `Header` stream of a standalone `.cgr` file store document bounding boxes, units, tessellation sag/tolerance, and visualization flags?

**Known.** Standalone `V5_CFV2` `.cgr` files catalogue a `Header` stream alongside `SceneGraph`.

**Need.** Export a 10 mm cube and a 100 mm cube from CATIA V5 as `.cgr` files with identical options, plus one pair differing only in tessellation sag, and diff their `Header` logical streams.

### CG-5401B. Embedded `format="CGR"` representation streams inside `.3dxml` packages

**Question.** When a `.3dxml` package contains a `.cgr` or `.3DRep` member tagged `format="CGR"`, does the payload carry a standalone `V5_CFV2` container header, a bare `SceneGraph` stream, or a distinct 3DEXPERIENCE framing?

**Known.** [`3dxml.md`](3dxml.md) notes that binary `.3DRep` and `.cgr` members may carry `format="CGR"` inside a ZIP-packaged `.3dxml` archive.

**Need.** Export a single box part as `.3dxml` with `CGR` representation mode and inspect the embedded member header against a standalone `.cgr` export of the same part.

### CG-5401C. Material, color, transparency, and graphic-attribute encoding

**Question.** How are per-part and per-face RGB colors, transparency, line styles, and material references stored inside a standalone `.cgr` `SceneGraph` tree?

**Known.** Visualization representations carry graphic attributes (color, transparency, visibility) alongside tessellated geometry. `vis_byte` in `BagRep` headers (`catia.md` §3.6) encodes node Show/NoShow state.

**Need.** Export two identical unit cube `.cgr` files differing only in assigned RGBA color and transparency, then compare the `SceneGraph` stream bytes around the differing attributes.
