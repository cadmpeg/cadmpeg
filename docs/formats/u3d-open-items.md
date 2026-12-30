<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Universal 3D and 3D PDF open items

### UD-01. Arithmetic-coded bitstream reader for compressed U3D continuations

**Question.** How do the ECMA-363 §9.10 adaptive arithmetic coder and optional texture-coordinate diffs in `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`) align with real-world compressed U3D files?

**Known.** A bounded ECMA-363 §9.10 adaptive arithmetic bitstream reader (`src/bitstream.rs`) is implemented and wired into `CLOD Base Mesh Continuation` (`0xFFFFFF3B`) and `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`), verified round-trip against clean-room synthetic compressed meshes and progressive vertex-split updates.

**Need.** Validate exact symbol-context alignment against real-world third-party compressed U3D files and add optional texture-coordinate diff decoding in `0xFFFFFF3C` (currently reported as `ProgressiveContinuationPending` when flagged).

### UD-02. Point Set and Line Set continuation decoding

**Question.** How do optional per-point/per-line color channels and texture coordinates encode in real-world `Point Set Continuation` (`0xFFFFFF3E`) and `Line Set Continuation` (`0xFFFFFF3F`) streams?

**Known.** Uncompressed and arithmetic-coded `0xFFFFFF3E` and `0xFFFFFF3F` position, normal, shading ID, and segment payloads are decoded and lowered to CADIR `PointCloud` and wire `Body` (`BodyKind::Wire` with `Edge` + `LineCurve`) records under explicit `MAX_POINTS` and `MAX_LINES` caps.

**Need.** Verify optional per-point/per-line color channels and texture coordinates against real-world point-cloud and wireframe U3D exports.

### UD-03. Shading, material, shader, and texture resource lowering

**Question.** How should embedded `Texture Declaration` / `Texture Continuation` (`0xFFFFFF55`/`0xFFFFFF5C`) PNG/JPEG pixel streams bind as CADIR texture assets alongside the lowered material and shading-modifier bindings?

**Known.** `Material Resource` (`0xFFFFFF54`), `Lit Texture Shader` (`0xFFFFFF53`), and `Shading Modifier` (`0xFFFFFF45`) blocks are parsed and lowered to CADIR `Appearance` records and single-material (`Tessellation`) or multi-material (`TessellationTriangleGroup`) `AppearanceBinding`s. Unbound texture layer references emit `ShadingResourcesPending`.

**Need.** Decode embedded `0xFFFFFF55`/`0xFFFFFF5C` image streams and bind them as CADIR texture assets on matching shader texture layers.

### UD-04. 3D PDF view and node override dictionaries

**Question.** How do PDF `/Type /3DView` camera/projection dictionaries and `/Type /3DNode` visibility and matrix overrides combine with embedded U3D scene-graph nodes?

**Known.** 3D PDF containers carrying `/Subtype /U3D` streams can include companion `/Type /3DView` and `/Type /3DNode` dictionaries outside the U3D payload that adjust default camera views and per-node visibility.

**Need.** Export a multi-node U3D scene to 3D PDF with named views and node visibility overrides, then compare the PDF dictionaries against the embedded U3D `View Node` and `Model Node` records.
