<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 3DXML & 3DEXPERIENCE `.3dxc` open items

### DX-01. `RelativeMatrix` storage order and coordinate units

**Question.** Does `<RelativeMatrix>` consistently store its 3x3 linear block as three column vectors (`Ux Uy Uz Vx Vy Vz Wx Wy Wz Tx Ty Tz`) across schema revisions `4.0` through `5.x` and `.3dxc` exports, and can a `<Model_3dxml>` or `.3dxc` document declare non-millimeter length units?

**Known.** `<Instance3D>` and `<VPMInstance>` elements carry `<RelativeMatrix>` containing twelve whitespace-separated floating-point scalars (`m0..m11`). The 3x3 block forms an orthonormal rotation matrix in assembly nodes, and translations are expressed in millimeters.

**Need.** Save an assembly containing a known non-symmetric rotation (for example, 90 degrees about X followed by 45 degrees about Z) and a known translation in both millimeter and inch sessions across 3DXML 4.3 and 3DEXPERIENCE `.3dxc`, then compare the twelve `<RelativeMatrix>` scalars against the resulting world coordinates of a reference vertex.

### DX-02. XML `<XMLRepresentation>` tessellation edge cases and multi-channel layouts

**Question.** Beyond standard `triangles`, `strips` (alternating odd-triangle winding), `fans` (hub-anchored), `<Normals>`, `<TextureCoordinates dimension="2">`, `<Edges>/<Polyline>`, and finest-accuracy `<PolygonalLOD>` selection, do real-world 3DXML 4.x exports emit multi-dimensional texture coordinates, per-corner normal indexing, or `<PolygonalLOD>` levels whose `accuracy` semantics invert across exporter versions?

**Known.** `format="TESSELLATED"` `.3DRep` files contain `<XMLRepresentation version="1.2">` with nested `<Rep xsi:type="BagRepType">` and `<Rep xsi:type="PolygonalRepType">` elements holding optional `<PolygonalLOD accuracy="...">` elements alongside primary `<Faces>`, `<Edges>`, and `<SurfaceAttributes>` elements. Index lists use comma-separated runs of space-separated non-negative integers. The decoder lowers primary `<Faces>` (or the smallest positive `accuracy` `<PolygonalLOD>` when primary `<Faces>` are absent), vertex positions, unit shading normals, 2D UVs (`UV0`, vertex-indexed or `3 * triangle_count` per-corner indexed), wireframe polylines with `<LineAttributes>` color and width, and rep/face RGBA colors.

**Need.** Save a box and cylinder with per-face colors, multiple UV sets, and multiple `<PolygonalLOD>` levels from a reference exporter to confirm `accuracy` ordering, strip winding on closed shells, and any additional `<VertexBuffer>` attributes.

### DX-03. Binary `UVR` and `CGR` `.3DRep` framing and geometry streams

**Question.** What binary header, compression framing, and geometry block layout govern `format="UVR"` and `format="CGR"` `.3DRep` members?

**Known.** `<ReferenceRep>` and `<VPMRepReference>` elements reference binary `.3DRep` or `.cgr` members with `format="UVR" version="1.0"` or `format="CGR"` via `associatedFile="urn:3DXML:..."`.

**Need.** Save a minimal unit cube in both `UVR` and `CGR` 3DXML export modes and map the binary `.3DRep` framing headers, compression blocks, and tessellation or exact-geometry records.

### DX-04. `<DefaultView>` `TECHREP` material payloads and `<CATRepImage>` texture binding

**Question.** What binary or XML parameter layout do `format="TECHREP"` `.3DRep` rendering domains carry, and how do `<PLMRelation>` texture links from `CATMaterialRef.3dxml` to `CATRepImage.3dxml` bind shader slots and UV transforms to specific instances and faces?

**Known.** The decoder parses `<DefaultView>` viewpoints (`<Viewpoint>`, `<Camera>`, `<View>`) into `CADIR` `SavedView` records, `<DefaultViewProperty>` occurrence paths (`<OccurenceId>` / `<OccurrenceId>`), `<GraphicProperties>` RGBA color overrides and `<Show>` visibility flags (`AppearancePrecedence::Outer`), and `<MaterialApplication>` links into `CATMaterialRef.3dxml` (`<CATMatReference>`, `<MaterialDomain>`, `<MaterialDomainInstance>`) and `CATRepImage.3dxml` (`<CATRepresentationImage>`). Validated PNG and JPEG archive image payloads are embedded as `CADIR` assets and bound onto `Appearance::textures` (`generic_diffuse`, `UV0`), and readable UTF-8 XML `TECHREP` material parameter files lower into `Appearance` properties. Binary/opaque `TECHREP` streams, unsupported image formats, missing archive image members, and corrupt image headers remain reported as `3dxml:material.decode-pending`.

**Need.** Save a two-part assembly where one part uses a solid RGBA color override and the second part uses a textured material from `CATMaterialRef.3dxml`, then compare `<DefaultView>`, `CATMaterialRef.3dxml`, `CATRepImage.3dxml`, and the `TECHREP` `.3DRep` member.

### DX-05. 3DEXPERIENCE `.3dxc` package manifest variants and authored stream framing

**Question.** What exact manifest schema variants (`Manifest.xml`, `3dxc.xml`, `3DXCManifest.xml`, `PLMXML` indexes) and binary stream containers (`.CATPart`, `.CATShape`, `CAT3DRepReference` authoring streams, `Authoring/*.stream`) appear across 3DEXPERIENCE releases, and can embedded `V5_CFV2` `.CATPart` / `.cgr` members be delegated to the CATIA / CGR codecs?

**Known.** `.3dxc` exchange packages and authored v4.x/v5.x `.3dxml` archives carry V6/3DEXPERIENCE product structure (`VPMReference`, `VPMInstance`, `VPMRepReference`, `VPMRepInstance`, `CAT3DRepReference`, `CATPart`, `CATShape`) alongside embedded `.CATPart`, `.CATShape`, `.cgr`, `.3DRep`, and binary authoring stream members.

**Need.** Export a minimal single-part and two-part assembly from CATIA V6 / 3DEXPERIENCE as both `.3dxc` and authored `.3dxml` (`WithAuthoringData=true`) to verify manifest filenames, XML namespaces, URN schemes, and whether embedded `.CATPart` / `.cgr` payloads match standalone `V5_CFV2` framing verbatim.
