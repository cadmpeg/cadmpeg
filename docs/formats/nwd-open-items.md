<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Navisworks open items

### NWD-01. `lichunk` binary section directory and stream framing table

**Question.** What exact binary record headers, chunk type tags, byte-length prefixes, and table-of-contents offsets organize sections inside `#LcUStream-V1.1 ... lichunk-###` `.nwd` and `.nwc` bodies across Navisworks release generations?

**Known.** Public PRONOM records (`fmt/857`–`fmt/860`) document the leading ASCII `#LcUStream-V1.1 binary double release C lichunk-###` header line and `lizlib` zlib-compressed payload blocks, while exact inner chunk-header field offsets vary across release schemas.

**Need.** Author a minimal single-cube `.nwc` cache and a published `.nwd` snapshot in Navisworks (both uncompressed and `lizlib`-compressed, plus with and without publish metadata), then diff the byte offsets immediately following the `#LcUStream` header line to map the section table and chunk framing.

### NWD-02. Scene graph hierarchy (`LcOaPartition`) and coordinate unit scaling

**Question.** How are model hierarchy nodes, instance transforms (`f64` matrices), and source-unit-to-meter scaling factors (including native foot-scaled translations) serialized inside scene-graph chunks?

**Known.** Navisworks stores a logical scene tree (`LcOaPartition` / node hierarchy) separating federated source models, layers, groups, and instanced geometry fragments, with 64-bit floating-point transforms.

**Need.** Publish a two-part translated assembly (one part at the origin and one shifted by a known distance in millimeters and in feet) as `.nwc` and `.nwd`, then identify the node hierarchy records, transform matrix layout, and model unit header field.

### NWD-03. Tessellated geometry fragment encoding and bounding volumes

**Question.** How are triangle meshes, line primitives, vertex quantization / `f32` vertex buffers, index strips, normal encodings, and per-fragment axis-aligned bounding boxes laid out inside geometry fragment streams?

**Known.** Navisworks caches faceted display geometry optimized for large-model walkthroughs inside compressed fragment streams rather than exact B-rep topology.

**Need.** Export a unit cube and a triangulated cylinder of known dimensions into `.nwc` and `.nwd`, then isolate the fragment stream records and verify vertex coordinates, index winding, and bounding boxes against the authored geometry.

### NWD-04. Viewpoints, Clash Detective tests, and object property table bindings

**Question.** How do object property categories, key-value property tables, saved viewpoints (`LcOpViewpoint`), and Clash Detective test definitions/results (`LcClTest`) reference scene-graph node identifiers, and what binary layout holds publish metadata and password/expiry flags in real published `.nwd` files?

**Known.** Published `.nwd` files carry document properties (`Title`, `Author`, `Publisher`, `Copyright`, `Subject`, `Published For`, `Comments`, `Keywords`), lifecycle controls (`Password`, `Display at Password`, `Expires`, `May be Re-saved`, `Prevent Object Property Export`), saved viewpoints, clash tests, and BIM/CAD element property tables.

**Need.** Author controlled `.nwd` files varying one publish field, one element property, one saved viewpoint, and one clash test at a time (without decrypting any password-protected payload), and map the exact record tags and node-ID cross-references.
