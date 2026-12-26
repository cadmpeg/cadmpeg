<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Dassault Systèmes 3DXML `.3dxml` format specification

## 1. Container

A `.3dxml` file uses one of two container forms:

1. **ZIP package (`3dxml:archive`):** a standard ZIP archive (Stored or Deflate entries) carrying a root-level `Manifest.xml` entry alongside one or more `.3dxml` XML documents, `.3DRep` or `.cgr` geometry representations, and optional image, material, schema, and integrity members.
2. **Standalone XML document (`3dxml:xml`):** an uncompressed UTF-8 XML document whose root element is `<Model_3dxml>` in the `http://www.3ds.com/xsd/3DXML` namespace.

Archive member lookup for `Manifest.xml` and for the `<Root>` target is case-insensitive on ASCII names when an exact match is absent.

## 2. `Manifest.xml`

`Manifest.xml` is a UTF-8 XML document rooted at `<Manifest>` (optionally declaring `xsi:noNamespaceSchemaLocation="Manifest.xsd"`). Child elements:

- `<Root>` (required): relative member path of the root `.3dxml` document inside the archive.
- `<Date>` (optional): export date string (`YYYY-MM-DD`).
- `<WithAuthoringData>` (optional): boolean text (`true` or `false`) indicating whether authoring data accompanies visualization data.

## 3. Root `<Model_3dxml>` document

A `<Model_3dxml>` document uses default namespace `http://www.3ds.com/xsd/3DXML` with standard `xsi` and `xlink` declarations. Top-level child sections include:

### 3.1 `<Header>`

Document metadata elements:

- `<SchemaVersion>`: 3DXML schema revision (for example `4.2` or `4.3`).
- `<Title>`: document title.
- `<Author>`: authoring user or tool identifier.
- `<Generator>`: exporting application name.
- `<Created>`: creation date string.

### 3.2 `<ProductStructure>`

Product hierarchy rooted at the identifier named by the `root` attribute on `<ProductStructure>`. Child elements carry integer `id` attributes and `name` attributes:

- `<Reference3D xsi:type="Reference3DType">`: product or part reference node, with optional PLM attributes (`<PLM_ExternalID>`, `<V_Name>`, `<V_description>`, `<V_nature>`, `<V_version>`, `<V_maturity>`).
- `<Instance3D xsi:type="Instance3DType">`: placement of one `Reference3D` inside an aggregating `Reference3D`. Child elements:
  - `<IsAggregatedBy>`: parent `Reference3D` `id`.
  - `<IsInstanceOf>`: target `Reference3D` `id`.
  - `<RelativeMatrix>`: twelve whitespace-separated floating-point numbers representing a 3x3 rotation/scale submatrix followed by a 3-component translation vector in millimeters.
- `<ReferenceRep xsi:type="ReferenceRepType">` (or schema-extended `xsi:type` for 3DShape references): geometric representation reference. Attributes:
  - `format`: representation encoding token (`TESSELLATED`, `UVR`, `CGR`, or `TECHREP`).
  - `version`: representation format version (for example `1.2` for XML tessellated `.3DRep`, `1.0` for `UVR`).
  - `associatedFile`: URN pointing to the payload member, prefixed with `urn:3DXML:` (for example `urn:3DXML:Part.3DRep`).
- `<InstanceRep xsi:type="InstanceRepType">`: attaches a `ReferenceRep` (`<IsInstanceOf>`) to a `Reference3D` (`<IsAggregatedBy>`).

### 3.3 `<CATMaterialRef>`, `<CATRepImage>`, and `<DefaultView>`

- `<CATMaterialRef>`: declares material references (`<CATMatReference>`), rendering domains (`<MaterialDomain format="TECHREP" associatedFile="urn:3DXML:...">` with optional `<PLMRelation>` texture links referencing `urn:3DXML:CATRepImage.3dxml#<id>`), and domain instances (`<MaterialDomainInstance>`).
- `<CATRepImage>`: declares texture image entries (`<CATRepresentationImage associatedFile="urn:3DXML:..." format="jpg">`) with `<V_PrimaryMimeType>` and `<V_PrimaryFileName>`.
- `<DefaultView>`: declares view-level display, visibility, and material-assignment properties (`<DefaultViewProperty>`).

## 4. Representation payloads (`.3DRep`)

- **XML tessellated representation (`format="TESSELLATED"`):** UTF-8 XML rooted at `<XMLRepresentation version="1.2" xmlns="http://www.3ds.com/xsd/3DXML">`. Contains `<Root xsi:type="BagRepType">` nesting `<Rep xsi:type="BagRepType">` and `<Rep xsi:type="PolygonalRepType">` nodes with `<PolygonalLOD>`, `<Faces>`, `<Face triangles="..." strips="..." fans="...">`, `<SurfaceAttributes>/<Color xsi:type="RGBAColorType">`, and `<VertexBuffer>` coordinate and normal arrays.
- **Binary representation (`format="UVR"` or `format="CGR"`):** binary stream stored inside a `.3DRep` or `.cgr` member.
- **Technical material representation (`format="TECHREP"`):** rendering material parameter payload referenced by `<MaterialDomain>`.
