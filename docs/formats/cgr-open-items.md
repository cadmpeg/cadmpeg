<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA Graphical Representation (`.cgr`) open items

### CG-5401. Other graphical payloads

**Question.** What do the logical streams of a standalone `.cgr` store when they begin with neither a nested `V5_CFV2` store nor a scene tree?

**Known.** [`cgr.md` §2](cgr.md#2-logical-streams-and-scene-graph) gives the scene-tree forms and the surface and wire representations. Other payloads are reported.

**Need.** `.cgr` files of one part saved with and without cache compression.

### CG-5401A. Standalone `Header` stream layout and bounding-box fields

**Question.** Which offsets inside the outer `Header` stream of a standalone `.cgr` file store document bounding boxes, units, tessellation sag/tolerance, and visualization flags?

**Known.** Standalone `V5_CFV2` `.cgr` files catalogue a `Header` stream alongside `SceneGraph`.

**Need.** Export a 10 mm cube and a 100 mm cube from CATIA V5 as `.cgr` files with identical options, plus one pair differing only in tessellation sag, and diff their `Header` logical streams.

### CG-5401B. Embedded `format="CGR"` representation streams inside `.3dxml` packages

**Question.** When a `.3dxml` package contains a `.cgr` or `.3DRep` member tagged `format="CGR"`, does the payload carry a standalone `V5_CFV2` container header, a bare `SceneGraph` stream, or a distinct 3DEXPERIENCE framing?

**Known.** [`3dxml.md`](3dxml.md) notes that binary `.3DRep` and `.cgr` members may carry `format="CGR"` inside a ZIP-packaged `.3dxml` archive.

**Need.** Export a single box part as `.3dxml` with `CGR` representation mode and inspect the embedded member header against a standalone `.cgr` export of the same part.

### CG-5401C. Material and line-style attributes

**Question.** How are line styles and material references stored in a representation?

**Known.** [`cgr.md` §2.4](cgr.md#24-3drep-spans) gives the RGBA record of each face and the node visibility byte. The flag byte of the colour record has no established meaning.

**Need.** Representations of one box that differ only in edge line style, and only in applied material.
