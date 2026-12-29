<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk FBX `.fbx` format specification

## 1. Physical encodings and dialects

Autodesk FBX (*Filmbox*) is a hierarchical node-tree 3D scene exchange format serialized in two physical representations that share the same logical node-and-property model:

1. **FBX Binary 32-bit (`fbx:binary-7100`):** Opens with the 23-byte magic signature `Kaydara FBX Binary  \0\x1a\0` followed by a little-endian `u32` version number `< 7500` (commonly `7100`–`7400`). Each binary node record begins with a 13-byte header (`end_offset: u32`, `num_properties: u32`, `property_list_len: u32`, `name_len: u8`), followed by the node name, typed property payloads, and optional nested child records terminated by a 13-byte all-zero null record.
2. **FBX Binary 64-bit (`fbx:binary-7500`):** Opens with the same 23-byte magic signature followed by a little-endian `u32` version number `>= 7500` (e.g. `7500`, `7700`). Node headers widen offset and count fields to 64-bit little-endian integers (`end_offset: u64`, `num_properties: u64`, `property_list_len: u64`, `name_len: u8` = 25 bytes), and child/top-level lists terminate with a 25-byte all-zero null record.
3. **FBX ASCII (`fbx:ascii`):** UTF-8/ASCII text with `;` line comments (commonly opening with `; FBX <major>.<minor>.<patch> ...`) and brace-delimited hierarchical nodes of the form `<NodeName>: [prop1, prop2, ...] [{ child_nodes... }]`. Array properties in ASCII v7 use `<Name>: *<count> { a: v0, v1, ... }`.

## 2. Binary property type codes

Each binary property begins with a 1-byte ASCII type code:

- **Primitives:** `Y` (`i16` LE), `C` (1-byte boolean), `I` (`i32` LE), `F` (`f32` LE), `D` (`f64` LE), `L` (`i64` LE), `S` (`u32` length + UTF-8/binary string; object names encode `Name\0\x01Class`), `R` (`u32` length + raw binary bytes).
- **Typed arrays:** `f` (`f32`), `d` (`f64`), `l` (`i64`), `i` (`i32`), `b` (1-byte boolean). Each array starts with `(array_len: u32, encoding: u32, compressed_len: u32)` followed by `compressed_len` bytes. `encoding == 0` stores raw little-endian elements; `encoding == 1` stores a zlib-compressed stream inflating to `array_len * element_size` bytes.

## 3. Scene sections and CADIR v11 lowering

- **`FBXHeaderExtension`:** Carries `FBXHeaderVersion`, `FBXVersion`, `Creator`, and `CreationTimeStamp` (`Year`, `Month`, `Day`, `Hour`, `Minute`, `Second`).
- **`GlobalSettings`:** Carries `Properties70` entries for `UnitScaleFactor` (centimeters per FBX scene unit; default `1.0` cm = `10.0` mm, scaled to CADIR millimeters via `unit_scale_factor * 10.0`), `UpAxis`/`UpAxisSign`, `FrontAxis`/`FrontAxisSign`, and `CoordAxis`/`CoordAxisSign`.
- **`Objects`:**
  - **`Geometry` (`Mesh`):** `Vertices` (flat `3 * N` coordinates) and `PolygonVertexIndex` (where negative entries `raw < 0` mark the closing vertex of each polygon with actual vertex index `!raw = -(raw + 1)`). Polygons with `>= 3` vertices are fan-triangulated into validated CADIR `Tessellation` meshes.
  - **`Model`:** Scene hierarchy nodes carrying local transforms in `Properties70` (`Lcl Translation`, `Lcl Rotation` in degrees, `Lcl Scaling`, `RotationOrder` `0..=5`, plus optional `PreRotation` and `PostRotation`) lowered into CADIR `ProductDefinition` and `Occurrence` records.
  - **Unlowered domains:** NURBS/SubD/Patch geometries, materials/textures/videos, skinning/deformers/blendshapes/skeletons, animation stacks/layers/curves/takes, and lights/cameras are inventoried with explicit typed `fbx/*` transfer losses.
- **`Connections`:** `C: "OO", <child_id>, <parent_id>` object-to-object links bind `Geometry -> Model` and `Model -> Model` (with `0` denoting the implicit scene root). Shared `Geometry` objects referenced by multiple `Model` nodes lower into a shared `ProductDefinition` placed via `Occurrence` records.
