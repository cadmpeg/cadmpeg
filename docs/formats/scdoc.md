<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Ansys SpaceClaim and Discovery (`.scdoc`, `.scdocx`, `.dsco`)

## 1. Container structure

Ansys SpaceClaim (`.scdoc`, `.scdocx`) and Ansys Discovery (`.dsco`) documents are Open Packaging Conventions (OPC) ZIP archives. Every package contains `SpaceClaim/document.xml` opening with a `<Document version="1.XXX" xmlns="urn:core">` root element.

Standard archive members:

| Member path | Role | Content |
| --- | --- | --- |
| `[Content_Types].xml` | Manifest | OPC MIME types. Geometry defaults include `modeler=Acis ; version=...` for `.sab` or `modeler=Parasolid ; version=...` for `.x_b`. |
| `_rels/.rels` | Manifest | Package-level relationships targeting `/docProps/app.xml`, `/SpaceClaim/document.xml`, `/docProps/thumbnail.png`, and core properties. |
| `docProps/app.xml` | Properties | `<Properties>` declaring `<Application>` (`SpaceClaim` or `Ansys Discovery`), `<AppVersion>`, `<LengthType>`, and optional `<LengthScale>`. |
| `docProps/thumbnail.png` | Preview image | PNG thumbnail image (`89 50 4E 47 0D 0A 1A 0A`). |
| `package/services/metadata/core-properties/<id>.psmdcp` | Properties | Standard OPC Dublin Core metadata (`title`, `creator`, `subject`, `description`, `keywords`, `lastModifiedBy`, `created`, `modified`, `revision`, `version`). |
| `SpaceClaim/Schemas/package.xsd` | Metadata | Schema stub whose `targetNamespace` URI ends with the release token (for example, `2020.1`, `2023.2`, `2026.1`). |
| `SpaceClaim/versions.xml` | Metadata | `<VersionHistory>` containing `<Versions>/<guid>` entries, `<History>` indices, and `<HighestSavedFromMajorReleases>/<int>` values. |
| `SpaceClaim/document.xml` | Document | Main document XML tree in `urn:core` and `urn:nom` namespaces carrying design hierarchy, units, captions, selections, and integrity `<EncryptedData>` metadata. |
| `SpaceClaim/_rels/document.xml.rels` | Manifest | Document relationships linking `versions.xml`, geometry streams, facets, render lists, UI state, and Discovery parts. |
| `SpaceClaim/Geometry/part<N>bodies.sab` | Geometry | Embedded ACIS binary (`.sab`) solid/surface stream opening with `ACIS BinaryFile`. |
| `SpaceClaim/Geometry/part<N>bodies.x_b` | Geometry | Embedded Parasolid binary transmit (`.x_b`) stream opening with `B3 00 00 00` followed by `: TRANSMIT FILE created by modeller version <digits>` and a `SCH_*` schema token. |
| `SpaceClaim/Graphics/facets.bin` | Model data | Pre-computed tessellation binary stream opening with ASCII `facets  ` (8 bytes). |
| `SpaceClaim/Graphics/renderlist.xml` | Metadata | Render view items, transforms, bounding boxes, and body appearance flags. |
| `SpaceClaim/UI/windows.xml` | Metadata | Persisted UI window layout state. |
| `SpaceClaim/checksums.bin`, `SpaceClaim/_rels/checksums.bin.rels` | Metadata | Integrity manifest linking package members to checksum IDs. |
| `SpaceClaim/Discovery/*` | Auxiliary | Present in Discovery `.dsco` packages: `discoverycore.xml` (`<DiscoveryApplicationPersistenceData>` with `<LastSaveTime>`), `discoveryphysicsdata.xml`, `discoveryexplore.xml`, result JSON files, and auxiliary XML/binary tables. |

Plain-text files using the `.scdoc` extension for Unix manual-page markup are not ZIP archives and fall outside this format.

`scdoc/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Document XML structure

`SpaceClaim/document.xml` uses `<Document version="1.XXX" xmlns="urn:core">` containing a `<Design xmlns="urn:nom">` subtree. Observed definition elements include:

- `PartDef`: part container node (one root part plus nested component parts).
- `NominalBodyDef` and `NominalMidsurfaceBodyDef`: solid and midsurface body definitions referencing `NominalFaceDef` and `NominalEdgeDef` nodes.
- `ComponentDef`: assembly instance node carrying `<source>` moniker reference and 4x4 `<trans>` matrix text.
- `NamedSelectionDef`: saved selection groups referencing faces, edges, or bodies.
- `LayerDef`: display layer definition (name, visibility, color, fill style).
- `MaterialDef`, `PhysicsObjectDef`, and `DrawingDef`: optional material, Discovery physics, and drawing definitions.
- `RootCaptionDef`: root design name in `<name>`.
- `DocumentUnitsDef`: `<units>` holding `<massFactor>`, `<timeFactor>`, and `<lengthProperties>` (`<scale>`, `<type>`, `<factor>`).
- `EncryptedData`: XML element containing a base64 `<CipherValue>` digest token alongside plaintext document and geometry members.

## 3. Dialect classification

| Dialect | Discriminant |
| --- | --- |
| `scdoc:dsco` | At least one non-folder entry under `SpaceClaim/Discovery/`, or `docProps/app.xml` `<Application>` contains `Discovery`. |
| `scdoc:parasolid` | Non-Discovery package containing `SpaceClaim/Geometry/*.x_b` or `[Content_Types].xml` declaring `modeler=Parasolid`. |
| `scdoc:acis` | Non-Discovery package containing `SpaceClaim/Geometry/*.sab` or `[Content_Types].xml` declaring `modeler=Acis`. |
| `scdoc:generic` | Valid SpaceClaim OPC package carrying `SpaceClaim/document.xml` with no Discovery marker and no recognized `.sab` or `.x_b` kernel marker. |
| `scdoc:unknown` | Any input outside the SpaceClaim/Discovery OPC package grammar. |

## 4. Embedded geometry framing

- **ACIS `.sab`:** Standard ACIS binary save file beginning with `ACIS BinaryFile` (`41 43 49 53 20 42 69 6E 61 72 79 46 69 6C 65`).
- **Parasolid `.x_b`:** Five-byte `B3 00 00 00` prefix followed directly by a Parasolid binary transmit stream beginning with `: TRANSMIT FILE created by modeller version <digits>`, a length-prefixed `SCH_<version>_<schema>_<format>` token, and neutral-binary node records.
