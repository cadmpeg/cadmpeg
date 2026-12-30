<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk FBX open items

### FBX-01. Full FBX pivot chain and geometric offset transforms

**Question.** How should `RotationPivot`, `RotationOffset`, `ScalingPivot`, `ScalingOffset`, `GeometricTranslation`, `GeometricRotation`, and `GeometricScaling` compose when a `Model` carries non-zero pivots or Maya/3ds Max geometric offsets?

**Known.** `cadmpeg-codec-fbx` currently lowers `Lcl Translation`, `Lcl Rotation` (with Euler orders `0..=5`), `Lcl Scaling`, `PreRotation`, and `PostRotation` into `Occurrence.transform`.

**Need.** Author synthetic FBX binary and ASCII fixtures with non-zero rotation/scaling pivots and geometric offsets in an independent DCC exporter and verify resulting world vertex positions against the composed local matrix.

### FBX-02. Layer elements (normals, UVs, vertex colors, and material indices)

**Question.** How should `LayerElementNormal`, `LayerElementUV`, `LayerElementColor`, and `LayerElementMaterial` (`ByPolygonVertex`, `ByVertice`, `ByPolygon`, `AllSame` with `Direct` vs `IndexToDirect`) map onto CADIR `TessellationMesh` shading channels and `Appearance` records across triangulated n-gons?

**Known.** Polygons are currently lowered as unshaded `TessellationMesh::List` triangles, and `Material`/`Texture`/`Video` objects emit `fbx/material.texture-not-transferred`.

**Need.** Verify corner-index alignment during fan triangulation of n-gons for `ByPolygonVertex` normals and UVs, and map `Material` diffuse/PBR properties onto CADIR appearances.

### FBX-03. Coordinate-system basis conversion (`UpAxis` / `FrontAxis` / `CoordAxis`)

**Question.** Should `GlobalSettings` axis triples (`UpAxis`, `FrontAxis`, `CoordAxis` and signs) remain recorded as source metadata or apply a root basis-change transform into a canonical right-handed Z-up CAD frame?

**Known.** `UpAxis`, `FrontAxis`, and `CoordAxis` are currently parsed and exposed in `SourceMeta` attributes (`fbx.up_axis`, `fbx.front_axis`, `fbx.coord_axis`) while preserving source axis coordinates scaled to millimeters.

**Need.** Check cross-codec conventions against `cadmpeg-codec-usd` and `cadmpeg-codec-u3d` for root coordinate-system basis transforms vs metadata preservation.

### FBX-04. FBX NURBS curves, NURBS surfaces, and SubD meshes

**Question.** What exact knot vector, multiplicity, rationality, and trimming conventions do FBX `NurbsCurve`, `NurbsSurface`, and `TrimNurbsSurface` objects use across versions 7.1–7.7?

**Known.** Non-mesh `Geometry` subclasses (`NurbsCurve`, `NurbsSurface`, `SubDiv`, `Patch`, `TrimNurbsSurface`) are currently inventoried with `fbx/geometry.nurbs-subd-not-transferred`.

**Need.** Collect clean-room authored NURBS curve and trimmed NURBS surface `.fbx` files and validate exact control point, weight, and knot lowering into CADIR `NurbsCurve` / `NurbsSurface`.
