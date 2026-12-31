<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk FBX open items

### FBX-01. Full FBX pivot chain and geometric offset transforms

**Question.** How should `RotationPivot`, `RotationOffset`, `ScalingPivot`, `ScalingOffset`, `GeometricTranslation`, `GeometricRotation`, and `GeometricScaling` compose when a `Model` carries non-zero pivots or Maya/3ds Max geometric offsets?

**Known.** `cadmpeg-codec-fbx` composes the full local pivot chain (`T * Roff * Rp * Rpre * R * Rpost^-1 * Rp^-1 * Soff * Sp * S * Sp^-1` with Euler orders `0..=5`) into `Occurrence.transform` and applies `GeometricTranslation`, `GeometricRotation`, and `GeometricScaling` strictly to each model's own geometry so child `Model` nodes do not inherit them.

**Need.** Cross-check additional fixtures from independent DCC exporters carrying mixed non-zero pivots and non-uniform scaling across deeply nested hierarchies.

### FBX-02. Layer elements (normals, UVs, vertex colors, and material indices)

**Question.** How should `LayerElementNormal`, `LayerElementUV`, `LayerElementColor`, and `LayerElementMaterial` (`ByPolygonVertex`, `ByVertice`, `ByPolygon`, `AllSame` with `Direct` vs `IndexToDirect`) map onto CADIR `TessellationMesh` shading channels and `Appearance` records across triangulated n-gons?

**Known.** `cadmpeg-codec-fbx` lowers `LayerElementNormal` (`ShadedList` / `CornerShadedList` with unit normals), all `LayerElementUV` channels in sorted index order (`"uv0"`, `"uv1"`, ... up to `MAX_UV_CHANNELS_PER_MESH`), `LayerElementColor`, and `LayerElementMaterial` (`TessellationTriangleGroup` partitions) across `ByPolygonVertex`, `ByVertice`, `ByPolygon`, and `AllSame` (`Direct` / `IndexToDirect`) preserving exact corner alignment during n-gon fan triangulation. `Material` nodes (Phong, Lambert, StingrayPBS, and Physical properties including `EmissiveColor`/`EmissiveFactor`, `SpecularFactor`, `Shininess`/`ShininessExponent` -> GGX roughness fallback, `ReflectionFactor`/`Metallic`, `TransparencyFactor`/`Opacity` -> alpha, and `BumpFactor`/`NormalScale`) and embedded PNG/JPEG `Video`/`Texture` payloads (including `BumpMap` metadata on `NormalMap`/`Bump` slots) lower into CADIR `Appearance`, `AppearanceBinding`, and `Asset` records. External unembedded textures, unsupported/corrupt image payloads, unlinked textures/videos, and layered/shader nodes emit `fbx/material.texture-not-transferred`.

**Need.** Extend coverage to external sidecar texture resolution, per-texture `UVSet` channel binding, and layered/node-graph shader networks.

### FBX-03. Coordinate-system basis conversion (`UpAxis` / `FrontAxis` / `CoordAxis`)

**Question.** Should `GlobalSettings` axis triples (`UpAxis`, `FrontAxis`, `CoordAxis` and signs) remain recorded as source metadata or apply a root basis-change transform into a canonical right-handed Z-up CAD frame?

**Known.** `UpAxis`, `FrontAxis`, and `CoordAxis` are currently parsed and exposed in `SourceMeta` attributes (`fbx.up_axis`, `fbx.front_axis`, `fbx.coord_axis`) while preserving source axis coordinates scaled to millimeters.

**Need.** Check cross-codec conventions against `cadmpeg-codec-usd` and `cadmpeg-codec-u3d` for root coordinate-system basis transforms vs metadata preservation.

### FBX-04. FBX NURBS curves, NURBS surfaces, trimmed surfaces, and SubD meshes

**Question.** What exact knot vector, multiplicity, rationality, and trimming conventions do FBX `NurbsCurve`, `NurbsSurface`, `TrimNurbsSurface`, and `SubDiv` objects use across versions 7.1–7.7?

**Known.** Open, closed, periodic, and unclamped exact `NurbsCurve` and `NurbsSurface` geometries (in both binary and ASCII FBX) clamp via exact homogeneous Boehm knot insertion and lower into CADIR wire and sheet `Body` records scaled by `UnitScaleFactor * 10.0` (cm to mm). `TrimNurbsSurface` assemblies connected to an underlying `NurbsSurface` and `Boundary` UV-curve loops lower into CADIR `BodyKind::Sheet` faces with classified outer and inner loops (`FaceLoops::classified`), `PcurveNurbs` pcurves, and surface-evaluated 3D edge curves. `SubDiv` meshes (inline cage or connected base `Mesh`) evaluate bounded Catmull-Clark subdivision into smooth-normal `Tessellation` meshes with material and UV propagation. Sharp crease/corner weights, capped subdivision levels, disconnected/invalid trim boundaries, unsupported `Patch`/`Nurbs` subtypes, and invalid knot vectors emit `fbx/geometry.nurbs-subd-not-transferred`.

**Need.** Extend coverage to semi-sharp Catmull-Clark creases/corners and bicubic Bezier `Patch` lowering.
