<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Universal 3D and 3D PDF open items

### UD-01. Arithmetic-coded bitstream reader for compressed U3D continuations

**Question.** How do the ECMA-363 §9.10 adaptive arithmetic coder and optional texture-coordinate diffs in `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`) align with real-world compressed U3D files?

**Known.** A bounded ECMA-363 §9.10 adaptive arithmetic bitstream reader (`src/bitstream.rs`) is implemented and wired into `CLOD Base Mesh Continuation` (`0xFFFFFF3B`) and `CLOD Progressive Mesh Continuation` (`0xFFFFFF3C`), including UV channel 0 texture coordinates and corner diffuse colors in `0xFFFFFF3B` and UV channel 0 diffs in `0xFFFFFF3C`, verified round-trip against clean-room synthetic compressed and uncompressed meshes.

**Need.** Validate exact symbol-context alignment and multi-layer texture coordinates (`texture_layer_count > 1`) against real-world third-party compressed U3D files (multi-layer diffs and omitted legacy flags still report `ProgressiveContinuationPending`).

### UD-02. Point Set and Line Set continuation decoding

**Question.** How do optional per-point/per-line color channels and texture coordinates encode in real-world `Point Set Continuation` (`0xFFFFFF3E`) and `Line Set Continuation` (`0xFFFFFF3F`) streams?

**Known.** Uncompressed and arithmetic-coded `0xFFFFFF3E` and `0xFFFFFF3F` position, normal, shading ID, and segment payloads are decoded and lowered to CADIR `PointCloud` and wire `Body` (`BodyKind::Wire` with `Edge` + `LineCurve`) records under explicit `MAX_POINTS` and `MAX_LINES` caps.

**Need.** Verify optional per-point/per-line color channels and texture coordinates against real-world point-cloud and wireframe U3D exports.

### UD-03. Shading, material, shader, and texture resource lowering

**Question.** How should non-PNG/JPEG texture encodings (such as TIFF) and multi-continuation mipmaps in `Texture Declaration` / `Texture Continuation` (`0xFFFFFF55`/`0xFFFFFF5C`) lower alongside embedded PNG/JPEG textures?

**Known.** `Material Resource` (`0xFFFFFF54`), `Lit Texture Shader` (`0xFFFFFF53`), `Shading Modifier` (`0xFFFFFF45`), `Texture Declaration` (`0xFFFFFF55`), and `Texture Continuation` (`0xFFFFFF5C`) blocks are parsed under explicit resource caps and `WorkBudget` (`src/texture.rs`). Embedded PNG and JPEG payloads (24-bit JPEG, PNG, 8-bit JPEG) validated by magic signature are stored in CADIR `model.assets` and bound via `Appearance::textures` (`TextureAssetId::Asset`). External URL textures, TIFF/unknown compression codes, missing continuations, corrupt signatures, and unresolved shader texture/material names emit `ShadingResourcesPending`.

**Need.** Validate TIFF or multi-continuation textures against real-world U3D exports and decide whether additional image decoders or external asset links are needed.

### UD-04. 3D PDF view and node override dictionaries

**Question.** How do real-world PDF `/Type /3DView` camera/projection dictionaries and `/Type /3DNode` visibility, opacity, and matrix overrides interact with multi-stream 3D PDFs and cross-section visuals?

**Known.** Parsed `/Type /3DView` dictionaries lower to neutral CADIR `SavedView` records, and `/Type /3DNode` overrides match decoded U3D scene-graph `Occurrence`s strictly by exact node name `/N` (`src/pdf_views.rs`). Default views (`/3DV`) apply visibility, transform (`/M`), and opacity (via `AppearanceTarget::Occurrence` `AppearanceBinding`) overrides. Non-default views validate node overrides without mutating default occurrence state. Unknown `/N` names emit `OccurrenceAssociationUnresolved` and invalid `/M` matrices or `/O` opacities emit `PdfViewIncomplete`.

**Need.** Verify against real-world multi-stream 3D PDF exports containing nested node hierarchies and per-stream view bindings.
