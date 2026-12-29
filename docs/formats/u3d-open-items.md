<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Universal 3D and 3D PDF open items

### UD-01. Arithmetic-coded bitstream reader for compressed U3D continuations

**Question.** How should the ECMA-363 §9.10 adaptive arithmetic coder (static `cStaticFull + N` contexts, dynamic contexts, bit-reversal within 32-bit words, and escape symbols) be validated against real-world compressed `CLOD Base Mesh Continuation` (`0xFFFFFF3B`) and `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`) streams?

**Known.** Standard U3D files without the `PROFILE_NO_COMPRESSION` (`0x04`) flag encode base face corner indices in `0xFFFFFF3B` and all vertex-split records in `0xFFFFFF3C` with the ECMA-363 arithmetic coder. Uncompressed base positions and normals in `0xFFFFFF3B` are already readable before the face section.

**Need.** Author minimal single-mesh U3D files in both uncompressed (`0x04`) and compressed modes from the same indexed triangle mesh, then verify bit-exact decoded triangles and vertex splits across both encodings.

### UD-02. Point Set and Line Set continuation decoding

**Question.** How do `Point Set Continuation` (`0xFFFFFF3E`) and `Line Set Continuation` (`0xFFFFFF3F`) encode predicted positions, normals, colors, and segment topology in both uncompressed and arithmetic-coded modes?

**Known.** `Point Set Declaration` (`0xFFFFFF36`) and `Line Set Declaration` (`0xFFFFFF37`) declare point/line counts, shading descriptions, and inverse quantization parameters, while `0xFFFFFF3E` and `0xFFFFFF3F` carry the encoded coordinate and connectivity payloads.

**Need.** Construct minimal U3D point-cloud and wireframe samples with known coordinates and compare decoded `PointCloud` and wireframe records against the inputs.

### UD-03. Shading, material, shader, and texture resource lowering

**Question.** How should `Material Resource` (`0xFFFFFF54`), `Lit Texture Shader` (`0xFFFFFF53`), `Shading Modifier` (`0xFFFFFF45`), and `Texture Declaration`/`Continuation` (`0xFFFFFF55`/`0xFFFFFF5C`) blocks bind to CADIR appearances and per-face `TessellationTriangleGroup` shading IDs?

**Known.** `Material Resource` stores ambient, diffuse, specular, emissive RGB triples, reflectivity, and opacity; `Lit Texture Shader` binds a material name and texture channels; `Shading Modifier` maps per-face `shading_id` slots on a model chain to shader names.

**Need.** Author a two-material U3D assembly with per-face shading IDs and embedded PNG/JPEG texture continuations, then verify appearance bindings and texture extraction.

### UD-04. 3D PDF view and node override dictionaries

**Question.** How do PDF `/Type /3DView` camera/projection dictionaries and `/Type /3DNode` visibility and matrix overrides combine with embedded U3D scene-graph nodes?

**Known.** 3D PDF containers carrying `/Subtype /U3D` streams can include companion `/Type /3DView` and `/Type /3DNode` dictionaries outside the U3D payload that adjust default camera views and per-node visibility.

**Need.** Export a multi-node U3D scene to 3D PDF with named views and node visibility overrides, then compare the PDF dictionaries against the embedded U3D `View Node` and `Model Node` records.
