<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Dassault Systèmes 3DXML & 3DEXPERIENCE `.3dxml` / `.3dxc` format specification

## 1. Container forms and dialects

A Dassault Systèmes 3DXML / 3DEXPERIENCE exchange file uses one of four container identities:

1. **Visualization ZIP package (`3dxml:archive`):** a standard ZIP archive (Stored or Deflate entries) carrying a root-level `Manifest.xml` entry (`<WithAuthoringData>false</WithAuthoringData>` or omitted) alongside one or more `<Model_3dxml>` visualization documents, `.3DRep` or `.cgr` geometry representations, and optional image, material, schema, and integrity members.
2. **Authored v4.x/v5.x 3DXML package or document (`3dxml:authored`):** a `.3dxml` ZIP archive or standalone XML document carrying authoring data (`<WithAuthoringData>true</WithAuthoringData>`, `<Authoring>` / `<AuthoringData>` sections, V6/3DEXPERIENCE PLM product-structure nodes such as `VPMReference` / `CAT3DRepReference` / `CATPart` / `CATShape`, or embedded `.CATPart`/`.CATShape`/binary authoring stream members).
3. **CATIA V6 / 3DEXPERIENCE `.3dxc` exchange ZIP package (`3dxml:3dxc`):** a ZIP exchange package carrying `.3dxc` manifest/descriptor metadata (`Manifest.xml` declaring a `3DXC` package format/namespace/schema or `<Root>` targeting `.3dxc`, or a root-level `3dxc.xml` / `3DXCManifest.xml` / `*.3dxc.xml` descriptor), V6/3DEXPERIENCE product structure, and embedded representation members (`.CATPart`, `.CATShape`, `.3DRep`, `.cgr`, auxiliary `.3dxml`, binary authoring streams, and `.plmxml` metadata).
4. **Standalone visualization XML document (`3dxml:xml`):** an uncompressed UTF-8 XML document whose root element is `<Model_3dxml>` in the `http://www.3ds.com/xsd/3DXML` namespace without authored V6/3DEXPERIENCE sections.

Archive member lookup for `Manifest.xml`, `3dxc.xml`, `3DXCManifest.xml`, and the `<Root>` target is case-insensitive on ASCII names when an exact match is absent. ZIP package classification explicitly avoids colliding with rival ZIP containers carrying `manifest.xml` or XML descriptors (`DWF`/`DWFx`, `PVZ`, `SCDOC`, `F3D`, `FCStd`, and generic ZIP archives).

`3dxml/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Package manifests (`Manifest.xml`, `3dxc.xml`, `3DXCManifest.xml`)

`Manifest.xml` is a UTF-8 XML document rooted at `<Manifest>` (optionally declaring `xsi:noNamespaceSchemaLocation="Manifest.xsd"` or a `http://www.3ds.com/xsd/3DXC` namespace). In `.3dxc` exchange packages, a root-level `3dxc.xml`, `3DXCManifest.xml`, or `*.3dxc.xml` member may alternatively serve as the package manifest or inline package root (`<Package_3dxc>`, `<Model_3dxc>`, `<Exchange_3dxc>`, `<Briefcase_3dxc>`, or `<CAT3DXC>`).

Recognized manifest elements and attributes:

- `<Root>` / `<RootDocument>` / `<MainDocument>` / `<EntryPoint>` (required on standard `Manifest.xml`): relative member path of the root `.3dxml` or `.3dxc` document inside the archive.
- `<Date>` / `<ExportDate>` / `<CreationDate>` (optional): export date string (`YYYY-MM-DD`).
- `<WithAuthoringData>` (optional): boolean text (`true` / `false`) indicating whether authoring data accompanies visualization data.
- `<PackageType>` / `<PackageFormat>` / `<ExchangeType>` / `<Format>` (optional): exchange package type token (for example `3DXC`).
- `<Version>` / `<SchemaVersion>` / `<PackageVersion>` (optional): package or schema version string.
- `<Platform>` / `<Application>` / `<Generator>` / `<Release>` (optional): exporting platform identifier (for example `3DEXPERIENCE`).
- `<ExportedFile>` / `<Files>/<File>` (optional): explicit inventory of exported payload members.

## 3. Root `<Model_3dxml>` and `.3dxc` XML documents

A `<Model_3dxml>` document uses default namespace `http://www.3ds.com/xsd/3DXML` (or `http://www.3ds.com/xsd/3DXC` for `.3dxc` XML roots) with standard `xsi` and `xlink` declarations. Top-level child sections include:

### 3.1 `<Header>`

Document metadata elements:

- `<SchemaVersion>`: 3DXML/3DEXPERIENCE schema revision (for example `4.2`, `4.3`, `5.0`, or `5.1`).
- `<Title>`: document title.
- `<Author>`: authoring user or tool identifier.
- `<Generator>`: exporting application name.
- `<Created>` and `<Modified>`: creation and modification date strings.
- `<Comment>`: optional document comment.
- `<PackageFormat>` / `<PackageType>`: optional package format declaration.

### 3.2 `<ProductStructure>` and V6 / 3DEXPERIENCE authored product nodes

Product hierarchy rooted at the identifier named by the `root` attribute on `<ProductStructure>` (or `<VPMProductStructure>` / `<PLMProductStructure>` / `<Authoring>`). Both standard 3DXML visualization nodes and V6 / 3DEXPERIENCE authored PLM nodes are supported:

- **Product references:** `<Reference3D xsi:type="Reference3DType">`, `<Product3D>`, `<VPMReference>`, and `<CATProduct>` nodes carrying `id`, `name`, optional `xsi:type`, and optional PLM attributes (`<PLM_ExternalID>`, `<V_Name>`, `<V_description>`, `<V_nature>`, `<V_version>` / `<revision>`, `<V_discipline>`, `<V_usage>`, `<V_maturity>`).
- **Product instances:** `<Instance3D xsi:type="Instance3DType">` and `<VPMInstance>` nodes placing one product reference inside an aggregating parent:
  - `<IsAggregatedBy>`: parent product reference `id`.
  - `<IsInstanceOf>`: target product reference `id`.
  - `<RelativeMatrix>`: twelve whitespace-separated floating-point numbers representing three 3D column basis vectors (`Ux Uy Uz Vx Vy Vz Wx Wy Wz`) followed by a 3-component translation vector (`Tx Ty Tz`) in millimeters.
- **Representation references:** `<ReferenceRep>`, `<VPMRepReference>`, `<CAT3DRepReference>`, `<CATRepReference>`, `<CATPart>`, `<CATShape>`, and `<3DRep>` nodes carrying:
  - `format`: representation encoding token (`TESSELLATED`, `UVR`, `CGR`, `TECHREP`, `AUTHORING`, `CATPart`, `CATShape`, `3DShape`, `3DPart`, `EXACT`, or `BREP`).
  - `version`: representation format version (for example `1.2` for XML tessellated `.3DRep`, `1.0` for `UVR`).
  - `associatedFile` (or `<Stream>` / `<V_PrimaryFileName>`): URN pointing to the payload member, prefixed with `urn:3DXML:` or `urn:3DXC:` (for example `urn:3DXML:Part.3DRep` or `urn:3DXC:Bracket.CATPart`).
- **Representation instances:** `<InstanceRep>`, `<VPMRepInstance>`, `<CAT3DRepInstance>`, and `<CATRepInstance>` attaching a representation reference (`<IsInstanceOf>`) to a product reference (`<IsAggregatedBy>`).

### 3.3 `<Authoring>`, `<CATMaterialRef>`, `<CATRepImage>`, and `<DefaultView>`

- `<Authoring>` / `<AuthoringData>` / `<CATAuthoring>`: authored CATIA V6 / 3DEXPERIENCE section containing `<CATPart>`, `<CATShape>`, `<CAT3DRepReference>`, or `<AuthoringStream>` payload references.
- `<CATMaterialRef>`: declares material references (`<CATMatReference>`), rendering domains (`<MaterialDomain format="TECHREP" associatedFile="urn:3DXML:...">` with optional inline `<SurfaceAttributes>/<Color>` and `<PLMRelation>` texture links referencing `urn:3DXML:CATRepImage.3dxml#<id>`), and domain instances (`<MaterialDomainInstance>` connecting `<IsAggregatedBy>` and `<IsInstanceOf>`).
- `<CATRepImage>`: declares texture image entries (`<CATRepresentationImage associatedFile="urn:3DXML:..." format="png|jpg|jpeg">`) with `<V_PrimaryMimeType>` and `<V_PrimaryFileName>`. Validated PNG and JPEG archive payloads are extracted into `CADIR` embedded assets and bound onto `Appearance::textures` (`TextureAssetId::Asset`, slot `generic_diffuse`, `UV0` mapping).
- `<DefaultView>`: declares camera viewpoints (`<Viewpoint>`, `<Camera>`, `<View>` with `PerspectiveViewpointType` / `ParallelViewpointType`, position/eye, target or sight + target distance, up, angle/FOV, or height/zoom) lowered into `CADIR` `SavedView` records, plus view-level display, visibility, and material-assignment properties (`<DefaultViewProperty>`). Each property addresses an occurrence path via `<OccurenceId>` (or `<OccurrenceId>`) `<id>` elements and supplies `<GraphicProperties>` (`<SurfaceAttributes>/<Color>` RGBA override and `<Show>` boolean visibility) and/or `<MaterialApplication>` (`<MaterialId>/<id>` referencing `urn:3DXML:CATMaterialRef.3dxml#<id>`), bound with `AppearancePrecedence::Outer`.

## 4. Embedded representation payloads

- **XML tessellated representation (`format="TESSELLATED"`, `.3DRep` or inline `<XMLRepresentation>`):** UTF-8 XML rooted at `<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML">`. Contains `<Root xsi:type="BagRepType">` nesting `<Rep xsi:type="BagRepType">` and `<Rep xsi:type="PolygonalRepType">` nodes with:
  - `<VertexBuffer>` carrying `<Positions>` (triples of finite coordinates in millimeters), optional `<Normals>` (triples of non-zero finite shading normals), and optional `<TextureCoordinates dimension="2">` (2D UV pairs matching either vertex count or `3 * triangle_count` per-corner indexing, attached as `UV0`).
  - `<Faces>` and `<Face>` elements with `triangles` (direct index triplets), `strips` (comma-separated runs of space-separated indices with alternating odd-triangle winding reversal), and `fans` (comma-separated runs anchored at the first index of each run). Per-face `<SurfaceAttributes>/<Color xsi:type="RGBAColorType" red="..." green="..." blue="..." alpha="..."/>` overrides rep-level and inherited bag-level colors via triangle groups.
  - `<PolygonalLOD accuracy="...">` levels. When primary `<Faces>` exist alongside `<PolygonalLOD>`, the primary `<Faces>` mesh is lowered and omitted coarser LOD levels are reported as `3dxml:tessellation.lod-omitted`; when primary `<Faces>` are absent, the finest positive-accuracy `<PolygonalLOD>` is selected.
  - Optional `<Edges>/<Polyline vertices="...">` wireframe curves with `<LineAttributes>` color and width (`width` / `thickness` / `<LineWidth>`), lowered to wire bodies with color and `line_width` appearance properties attached to the owning product definition.
  - Malformed, non-finite, missing, or out-of-range geometry is reported as `3dxml:tessellation.invalid` without aborting valid siblings. When all referenced XML tessellated `.3DRep` members decode cleanly, `3dxml:body.decode-pending` is omitted.
- **Binary tessellation/visualization streams (`format="UVR"` or `format="CGR"`, `.3DRep` / `.cgr`):** binary stream stored inside a `.3DRep` or `.cgr` member (`V5_CFV2` CGR or `UVR` framing). Reported as `3dxml:authored.tessellation-opaque`.
- **Authored CATIA V5/V6 B-rep & feature streams (`.CATPart`, `.CATShape`, `.CATProduct`, `.CATDrawing`, `Authoring/*` / `.stream` / `.bin`):** opaque binary authoring payloads (`V5_CFV2` or 3DEXPERIENCE authoring streams) referenced by `<VPMRepReference>`, `<CAT3DRepReference>`, `<CATPart>`, or `<AuthoringStream>`. Reported as `3dxml:authored.brep-opaque`.
- **Technical material representation (`format="TECHREP"`):** rendering material parameter payload referenced by `<MaterialDomain>`. Readable UTF-8 XML `TECHREP` files carrying `<MaterialDomain>`, `<RenderingDomain>`, `<SurfaceAttributes>`, or `<Parameter>` entries (diffuse/ambient/specular/emissive RGB colors, transparency/opacity, roughness, shininess, metallic, texture links, and UV scale/offset/rotation/repeat) are lowered into `CADIR` `Appearance` records with embedded PNG/JPEG `<CATRepImage>` assets bound via `Appearance::textures`. Binary/opaque `TECHREP` streams, unsupported image formats (such as BMP or TIFF), missing archive image members, corrupt image magic headers, and unresolved material definitions remain reported as `3dxml:material.decode-pending`. When all referenced material domains and textures decode cleanly, `3dxml:material.decode-pending` is omitted.
