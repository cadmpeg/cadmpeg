<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Plasticity open items

### PL-5340. Embedded tessellated display mesh `bufferViews` layout

**Question.** What exact binary layouts do the untyped `meshes[].primitives[]` sub-buffers (`groups`, `faces`, `faceOrder`, `edges`, `bboxes`) store inside the `BIN\0` chunk?

**Known.** Triangle primitives (`mode: 4`) reference typed `indices` (`uint16` or `uint32`), untyped `POSITION`, typed `NORMAL` (`float32`), and untyped `groups`, `faces`, `faceOrder`, and `bboxes` views. Line primitives (`mode: 1`) reference untyped `POSITION`, `groups`, `edges`, and `bboxes` views.

**Need.** Build a single unit cube in Plasticity, save it as `.plasticity`, and compare the `meshes[].primitives[]` buffer view byte lengths and contents against the cube face and edge counts and known vertex coordinates.

### PL-5340A. Non-body scene entries (`measurements`, `empties`, `images`, `objects`, `constructionPlanes`)

**Question.** What JSON schemas and optional `BIN\0` references do `measurements`, `empties`, `images`, `objects`, and `constructionPlanes` entries use?

**Known.** These five top-level arrays appear in the JSON manifest alongside `nodes`, `items`, `groups`, `meshes`, and `materials`, and are reported as `plasticity/extras.not-transferred` when non-empty.

**Need.** Save minimal Plasticity documents containing one linear measurement, one empty, one reference image, and one construction plane, then record each entry's JSON keys and referenced `bufferViews`.

### PL-5340B. Color space of `materials[].pbrMetallicRoughness.baseColorFactor`

**Question.** Are `baseColorFactor` RGB components stored in linear light or sRGB space, and how do clearcoat, specular, transmission, and IOR fields map to neutral appearance properties?

**Known.** Material entries store four floating-point `baseColorFactor` channels in `[0, 1]` along with `metallicFactor`, `roughnessFactor`, `clearcoatFactor`, `clearcoatRoughnessFactor`, `ior`, `sheen`, and `thicknessFactor`. The decoder copies `baseColorFactor` directly into neutral `Color` and charges `plasticity/material.color-assumed`.

**Need.** Save a single body assigned a known sRGB hex swatch in Plasticity and compare the stored `baseColorFactor` floats against linear and sRGB values.
