<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Dassault Systèmes 3DXML format specification

## 1. Container forms and dialects

A 3DXML file (`.3dxml`) has one of these identities:

1. **ZIP package (`3dxml:archive`):** a ZIP archive with a root-level `Manifest.xml`, one or more `<Model_3dxml>` documents, representation members (`.3DRep`, `.cgr`), and optional image, material, schema (`.xsd`), briefcase, and integrity members.
2. **Authored data (`3dxml:authored`):** a package or document that carries authored CATIA data: the manifest declares `<WithAuthoringData>true</WithAuthoringData>`, a member is a `.CATPart`, `.CATShape`, `.CATProduct`, `.CATDrawing` or `.CATMaterial` file, or a `<ReferenceRep>` names one.
3. **Standalone XML document (`3dxml:xml`):** a UTF-8 XML document whose root element is `<Model_3dxml>` in the `http://www.3ds.com/xsd/3DXML` namespace.

Member lookup for `Manifest.xml`, the root document, and referenced documents tries the name as written, then without leading `./`, then with percent escapes decoded, and last without regard to ASCII letter case. A member name can contain spaces, `$`, `%`, and non-ASCII text. A ZIP archive that carries markers of another package format (`DWF`/`DWFx`, `PVZ`, `SCDOC`, `F3D`, or `FCStd`) is not a 3DXML package. The `.3dxc` package form is not supported.

`3dxml/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. `Manifest.xml`

The root element is `<Manifest>`. `<Root>` (required) holds the member name of the root document. `<WithAuthoringData>` (optional) holds `true` or `false`. Other elements are free text about the export, for example `<Date>`, `<From>`, `<Destination>`, `<Title>`, `<Comment>`, and `<Copyright>`.

## 3. `<Model_3dxml>` documents

The top-level sections of a document are `<Header>`, `<ProductStructure>`, `<DefaultSessionProperties>`, `<DefaultView>`, `<GeometricRepresentationSet>`, `<CATMaterialRef>`, `<CATRepImage>`, and `<CATMaterial>`.

### 3.1 `<Header>`

Optional text elements: `<SchemaVersion>` (for example `2.0`, `3.0`, `4.0` to `4.3`), `<Title>`, `<Author>`, `<Generator>`, and `<Created>`.

### 3.2 `<ProductStructure>`

The `root` attribute holds the identifier of the root `<Reference3D>`. Child elements, each with an `id` that is unique in its document:

- `<Reference3D>`: a product definition.
- `<Instance3D>`: a placed use of a `<Reference3D>`. `<IsAggregatedBy>` names the parent reference, `<IsInstanceOf>` the placed reference, and `<RelativeMatrix>` the placement.
- `<ReferenceRep>`: a representation with optional attributes `format`, `version`, and `associatedFile`.
- `<InstanceRep>`: attaches a `<ReferenceRep>` (`<IsInstanceOf>`) to a `<Reference3D>` (`<IsAggregatedBy>`).
- `<RepFormat>` (schema versions `2.0` and `3.0`): gives the `<ReferenceRep>` with id `owner` its `format` and `associatedFile`. A target `urn:3DXML:Representation:loc:<id>` names `<GeometricRepresentationSet>/<Representation id="...">` in the same document, whose `<AssociatedXML>` holds the representation tree with the same form as `<Root>` inside `<XMLRepresentation>`.

Other `<ProductStructure>` elements, including `VPMReference`, `VPMInstance`, and `CAT3DRepReference`, are not read and emit `3dxml:assembly.element-unread`.

Names come from the `name` attribute or from child elements such as `<PLM_ExternalID>`, `<V_Name>`, `<V_description>`, and further `V_` or user elements.

`<RelativeMatrix>` holds twelve finite numbers in millimetres: the images of the x, y, and z axes, then the translation. With values `m0` to `m11`, a point maps to:

- `x' = m0 * x + m3 * y + m6 * z + m9`
- `y' = m1 * x + m4 * y + m7 * z + m10`
- `z' = m2 * x + m5 * y + m8 * z + m11`

### 3.3 References

A reference in `<IsAggregatedBy>`, `<IsInstanceOf>`, or `associatedFile` uses one of these forms:

| Form | Target |
| --- | --- |
| `<id>` | record in the same document |
| `urn:3DXML:Reference:loc:<id>` | record in the same document |
| `urn:3DXML:Reference:ext:<document>#<id>` | record in another document |
| `urn:3DXML:<document>#<id>` | record in another document |
| `urn:3DXML:Representation:loc:<id>` | representation in the same document |
| `urn:3DXML:<member>` | archive member |

Identifiers are local to a document. Two documents can reuse the same identifier for different records.

### 3.4 `<CATMaterialRef>`, `<CATRepImage>`, and `<CATMaterial>`

- `<CATMaterialRef>`: holds material references (`<CATMatReference>`), rendering domains (`<MaterialDomain format="TECHREP" associatedFile="urn:3DXML:<member>">`), and domain instances (`<MaterialDomainInstance>`, whose `<IsAggregatedBy>` names the reference and `<IsInstanceOf>` names the domain). A `<PLMRelation>` of a domain with `C_Role` `CATMaterialReferenceToTextureLink` names its image as `urn:3DXML:CATRepImage.3dxml#<id>`.
- `<CATRepImage>`: holds image records (`<CATRepresentationImage associatedFile="urn:3DXML:<member>">` with `<V_PrimaryFileName>`). Format and MIME fields can be bare names such as `bmp`; the leading bytes determine the media type. Recognized image payloads are embedded as assets; an unrecognized payload is kept without a media type and reported as `3dxml:material.decode-pending`.
- `<CATMaterial>`: holds material assignments (`<CATMatConnection>`). A `<PLMRelation>` with `C_Role` `CATMaterialToReferenceLink` names the material reference, and `CATMaterialDressByLink` lists the instance identifiers that lead to the dressed occurrence, outermost first. `<V_Layer>` orders multiple connections on the same path; the highest layer applies and lower layers are reported. Elements `V_Matrix_1` through `V_Matrix_12` hold a mapping transform in `<RelativeMatrix>` order; a non-identity transform is reported.

## 4. Embedded representation payloads

### 4.1 XML tessellated representation

An XML tessellated representation (`format="TESSELLATED"`, a `.3DRep` member, an inline `<XMLRepresentation>`, or `<AssociatedXML>`) is UTF-8 XML rooted at `<XMLRepresentation>`. `<Root>` and `<Rep>` elements are either bags (`xsi:type="BagRepType"`), which contain further `<Rep>` elements, or polygonal representations (`xsi:type="PolygonalRepType"`). The polygonal representations of one bag become one mesh per vertex layout and one wire body for the bag's edges.

A polygonal representation contains:

- `<VertexBuffer>`: holds `<Positions>` (millimetres), optional `<Normals>` (one per position, kept verbatim with stored length and direction), and optional `<TextureCoordinates dimension="1D|2D|3D" channel="n">` (one tuple per position). Values are separated by white space, commas, or both. A `1D` value sets `u`; a `3D` tuple sets `u` and `v` and also stores all three coordinates as a channel.
- `<Faces>` of `<Face>` elements: each face carries any of `triangles` (index triples), `strips`, and `fans` (runs separated by commas, indices inside a run by white space). Triangle `i` of a strip `v[0] v[1] v[2] ...` is `(v[i], v[i+1], v[i+2])` for even `i` and `(v[i], v[i+2], v[i+1])` for odd `i`. A fan anchors every triangle at its first index. Winding gives the front side. A triangle that names an out-of-range vertex is dropped alone.
- `<PolygonalLOD accuracy="...">`: `accuracy` is the chordal deviation from the surface, so smaller values are finer. Faces outside `<PolygonalLOD>` are preferred; without them the finest level is read. Omitted levels are reported as `3dxml:tessellation.lod-omitted`. An `accuracy` attribute on a representation sets its chordal deflection.
- `<Edges>` of `<Polyline vertices="...">`: lowered to wire bodies. `<LineAttributes lineType="..." thickness="...">` with an optional `<Color>` can stand on a bag, a representation, `<Edges>`, or a polyline; the nearest node wins. A line type other than `SOLID` is reported as `3dxml:representation.content-unread`.
- `<SurfaceAttributes>`: holds a `<Color red="..." green="..." blue="..." alpha="..."/>` and/or a `<MaterialApplication mappingChannel="n" mappingSide="..." blendType="...">` whose `<MaterialId id="urn:3DXML:<doc>#<id>">` names a material. It can stand on a bag, a representation, `<Faces>`, or a `<Face>`. Colour and material are each inherited from the nearest node that states them.

Invalid geometry or attributes cost only the affected item and emit `3dxml:tessellation.invalid`. Unread elements and unmapped values emit `3dxml:representation.content-unread`. A colour alpha outside `[0, 1]` is replaced with opaque alpha and reported as `3dxml:appearance.alpha-refused`.

### 4.2 Rendering feature file (`format="TECHREP"`)

The `.3DRep` member referenced by a `<MaterialDomain>` is an `<Osm>` document whose `<Feature Alias="RenderingFeature">` holds `<Attr Name="..." Type="double|int|boolean|external" Value="..."/>`. Colours use `[r,g,b]`. Supported attributes include `AmbientCoef`, `AmbientColor`, `DiffuseCoef`, `DiffuseColor`, `EmissiveCoef`, `EmissiveColor`, `SpecularCoef`, `SpecularColor`, `SpecularExponent`, `Transparency`, `AlphaTest`, `BlendColor`, `Filtering`, `FlipU`, `FlipV`, `MappingType`, `PreviewType`, `Reflectivity`, `Refraction`, `Rotation`, `ScaleU`, `ScaleV`, `TextureDimension`, `TextureFunction`, `TextureImage`, `TranslationU`, `TranslationV`, `WrappingModeU`, and `WrappingModeV`.

The base colour is `DiffuseColor` without multiplying by `DiffuseCoef`, with alpha `1 - Transparency`. Every parsed numeric, boolean, and vector attribute is retained as an appearance property. `TextureImage` names a `<CATRepresentationImage>`; `ScaleU`, `ScaleV`, `TranslationU`, `TranslationV`, `MappingType`, and the mapping channel form the texture mapping. Unreadable attributes, active flips, and nonzero `Rotation`, `WrappingModeU`, or `WrappingModeV` values are reported as `3dxml:material.decode-pending`.

### 4.3 Appearance precedence

From highest to lowest priority:

1. `<CATMatConnection>` on an occurrence path (highest `<V_Layer>`). A `<DefaultViewProperty>` colour on the same occurrence path sets that material's base colour instead of emitting a second binding.
2. `<DefaultViewProperty>` on an occurrence path or on the root reference.
3. Representation `<SurfaceAttributes>` inherited from `<Face>`, `<Faces>`, `<Rep>`, and enclosing bags.

Where a face or override states both a material and a colour, a colour that matches the material's `DiffuseColor` and `1 - Transparency` within tolerance adds nothing; a differing colour replaces the material's base colour.

### 4.4 Binary visualization representations (`UVR`, `CGR`)

Binary `.3DRep` and `.cgr` members begin with `V5_CFV2\0` or `V5_CFV3\0` and are decoded through the shared visualization reader specified in [`cgr.md` §2](cgr.md#2-logical-streams-and-scene-graph). `format="UVR"` members use `V5_CFV3\0` containers. Decoded meshes attach to the owning product definition; unread spans, colours, normals, edges, per-point values, exact data, and other binary payloads remain reported as `3dxml:authored.tessellation-opaque`, `3dxml:authored.brep-opaque`, or `3dxml:material.decode-pending`.

### 4.5 Authored CATIA archive members

Standalone `.CATPart`, `.CATShape`, `.CATProduct`, and `.CATDrawing` archive members named by a `<ReferenceRep>` are not decoded directly and are reported as `3dxml:authored.brep-opaque`.

## 5. Default view

The `<DefaultView>` section of the root document holds `<Viewpoint>` and `<DefaultViewProperty>` elements. Lengths are in millimetres.

### 5.1 Viewpoint

`<Viewpoint>` defines one camera. `xsi:type` selects the projection. Child elements are three-number vectors:

- `<Position>`: eye point.
- `<Sight>`: line of sight.
- `<Right>`: image right direction, `<Sight>` crossed with `<Up>`.
- `<Up>`: image up direction.

Attributes:

- `targetDistance`: positive distance from `<Position>` along `<Sight>` to the viewed point.
- `ParallelViewpointType` carries `visualizedHeight`: the half height of the orthographic image. The view height is twice this value.
- `PerspectiveViewpointType` carries `fieldOfView`: the half angle of the vertical field of view, in degrees.
- `nearPlaneDistance` and `farPlaneDistance` (optional): clipping plane distances, reported as `3dxml:view.not-transferred` because saved views hold no clip planes.

Where the default view turns the root reference (§5.3), `<Sight>`, `<Right>`, and `<Up>` are directions of the turned scene, and `<Position> + targetDistance * <Sight>` is a point in root coordinates. The camera in root coordinates looks at that point with the directions turned back by the root rotation, and `3dxml:view.frame-assumed` records this assumption.

### 5.2 Instance paths

Each `<DefaultViewProperty>` states an instance path in `<OccurenceId>` (spelled with one `r`). Its `<id>` children have the form `urn:3DXML:<document>#<id>` and name `<Instance3D>` identifiers from the root down to the target instance. A path containing only the root reference identifier describes the root. Properties apply only to their path.

### 5.3 Position

`<RelativePosition>` holds twelve numbers in `<RelativeMatrix>` order and places the last instance of the path in its parent. Usually it repeats `<RelativeMatrix>` and changes nothing. Where it differs on a nested path, it becomes a nested override. Where it differs on a top-level instance, the product structure placement is kept and `3dxml:view.property-not-transferred` is emitted.

A pure right-handed rotation on the root reference turns the product in the scene without modifying model coordinates. A rotation that maps `+Y` to `+Z` sets `up_axis` to `Y`.

### 5.4 Graphic properties

`<GraphicProperties xsi:type="GraphicPropertiesType">` holds:

- `<SurfaceAttributes>`: a `<Color red="..." green="..." blue="..." alpha="..."/>` (optional `alpha` in `[0, 1]`; `-1, -1, -1` marks no colour, and a non-unit `alpha` with `-1, -1, -1` is reported as `3dxml:view.property-not-transferred`) and/or a `<MaterialApplication>` referencing a material via `<MaterialId id="..."/>`.
- `<GeneralAttributes xsi:type="GeneralAttributesType">`: `visible` and `selectable` booleans.

Other elements inside `<DefaultView>` or `<DefaultViewProperty>` are reported by name as `3dxml:view.property-not-transferred`.

### 5.5 Preview picture

An image member whose name contains `preview` or `thumbnail`, or whose file stem is `thumb` or starts with `thumb_` or `thumb-` (for example `Preview2D.png`), is embedded as an asset even when no XML element refers to it.

## 6. The briefcase of an export with authoring data

A package whose manifest declares `<WithAuthoringData>true</WithAuthoringData>` can carry a `.PLMBriefcase` member whose product document references only visualization representations while the authored documents reside inside the briefcase.

### 6.1 Container

The member begins with `V5_CFV4\0`, followed by `u32be` directory offset and `u32be` directory length. The directory begins with `CATIA_V5 CB0001\0`. Each directory record holds a `u16be` byte length, that many bytes of UTF-16BE name ending in NUL, the `u32be` record size `0x6a`, and the record body. Offsets from the start of the record size:

| Offset | Field |
| --- | --- |
| `8` | `u16be` entry type: `1` directory, `2` stream |
| `14` | `u32be` logical stream length |
| `82` | `u32be` extent count |
| `86` | `u32be` file offset of the extent |
| `90` | `u32be` stored extent length, equal to the logical length |

A stream stores raw bytes or a sequence of compressed chunks. Each chunk starts with `Z`, a `u32be` expanded length, `Z`, and one zlib member.

### 6.2 Tables

Streams named `Section1` hold XML tables told apart by their root element:

- `<TOSIDENTRIES>`: `<TOSIDENTRY PLMComponentId FileName>` records. `FileName` names the stream that holds the document, and `<STREAMDESCRIPTOR TypeLate="...">` names its type (such as `CATPart`, `cgr`, `CATDrawing`, or `CATData`).
- `<PLMCOMPONENTS>`: `<PLMCOMPONENT PLMID CoreType>` records with `<ATTRIBUTE Name Value>` children. `PLM_ExternalID` matches the `PLM_ExternalID` of the `<ReferenceRep>` in the product document. `V_Name` gives the component name.

### 6.3 Transfer

Each `CATPart` stream is decoded by the CATIA reader ([`catia.md`](catia.md)) supplied by the caller and placed under the product definition that instances the representation with the same `PLM_ExternalID`. All identities of the embedded part are rescoped so separate parts never collide. A `CATPart` with no matching representation, a failed part decode, or a build without the CATIA reader is reported as `3dxml:authored.brep-opaque`. Other briefcase document types are counted in `3dxml:briefcase.stream-not-read`.

Where the vertices of the exact geometry lie within the bounds of the definition's visualization mesh (with a tolerance of `max(1% of mesh diagonal, 0.1 mm)`), the mesh becomes the display form of the exact body (or of the definition when there are several bodies). Otherwise both remain and `3dxml:exact.mesh-disagrees` is emitted.
