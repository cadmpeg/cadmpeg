<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Revit `.rvt` and `.rfa` format specification

## 1. Container

An Autodesk Revit project (`.rvt`), project template (`.rte`), family (`.rfa`), or family template (`.rft`) file is a Microsoft Compound File Binary (CFB) container. Version 4 CFB files use 4096-byte sectors (`major = 4`, `minor = 0x003e`) and a zero root storage class identifier (`00000000-0000-0000-0000-000000000000`).

Root directory entries define the top-level document structure:

- `BasicFileInfo` (stream, §2): release, build, worksharing state, locale, and document GUID. Absent in some saves before Revit 2008.
- `ProjectInformation` (stream, `.rvt`/`.rte`, §3) or `PartAtom` (stream, `.rfa`/`.rft`, §3): Atom XML identity and metadata.
- `TransmissionData` (stream, §4): external file references and load states.
- `RevitPreview4.0` (stream, §5): archive-wrapped embedded PNG preview image.
- `Contents` (stream, §5): archive-wrapped gzip-compressed `DocumentStorageIndexImpl` header object.
- `Formats/Latest` (stream, §6.2): complete class schema dictionary required to parse every instance record in `Global/*` and `Partitions/*`.
- `Global` (storage, §6.4): global document tables (`Latest`, `History`, `ElemTable`, `PartitionTable`, `DocumentIncrementTable`, `ContentDocuments`).
- `Partitions` (storage, §6.5): numbered element and geometry streams (`Partitions/0`, `Partitions/1`, ...).

Reading order is: open the CFB container, classify the document kind, parse optional metadata/preview streams (§§2–5), strip page gaps and inflate `Formats/Latest` (§§6.1–6.2), decode `Global/*` tables (§6.4), and stream `Partitions/*` element records using the schema and object-graph wire rules (§§6.3, 6.5).

Document kind classification checks `ProjectInformation` and `PartAtom` first:

- `PartAtom` present without `ProjectInformation` selects `rvt:family`.
- `ProjectInformation` present without `PartAtom` selects `rvt:project`.
- When neither stream disambiguates the document kind, a `BasicFileInfo` last-save path ending in `.rfa` or `.rft` selects `rvt:family`; otherwise `rvt:project` applies.

When a saved path extension (`.rvt`/`.rte` versus `.rfa`/`.rft`) contradicts the container stream signature, classification follows the container streams and reports `rvt:container.extension-mismatch`.

`rvt/container.noncanonical` carries strict floor Warning (CADIR §3.2): the
reader recovers from a container deviation or a damaged record.

## 2. `BasicFileInfo` stream

Earlier Revit files can omit `BasicFileInfo` and `PartAtom` completely. When present, `BasicFileInfo` begins with a little-endian `u32` record version, followed by a versioned binary section, a two-byte ASCII `\r\n` separator (`0x0d 0x0a`), and a UTF-16LE `Key: Value` text section terminated by ASCII `\r\n`.

Length-prefixed strings (`u16str`) use a little-endian `u32` UTF-16 code-unit count followed by `2 * count` little-endian bytes. A stored UTF-16 string with an unpaired surrogate keeps U+FFFD in its place, and `rvt/text.replaced` reports it.

### 2.1 Binary section

Common leading sequence across record versions `1`, `2`, `3`, `6`, `9`, `10`, `13`, and `14`:

1. `u32` record version (`1`, `2`, `3`, `6`, `9`, `10`, `13`, or `14`).
2. `u8` worksharing flag (`0` disabled, non-zero enabled) and `u8` central-model flag.
3. `u16str` username.
4. `u16str` central model path.
5. Version string fields:
   - Versions `1`, `2`, `3`, `6`, `9`, and `10`: one `u16str` combined Revit build string (for example `Autodesk Revit 2018 (Build: 20180329_1100(x64))` or `20070829_2300`).
   - Versions `13` and `14`: one `u16str` format year (for example `2020`, `2023`) followed by one `u16str` build string (for example `20220503_1030(x64)`).
6. `u16str` last save path.

Trailing binary fields by record version:

- Versions `1` and `2`: end after `last save path`.
- Version `3`: adds `u32` open workset default.
- Version `6`: adds `u8` Revit LT / project spark file flag, `u16str` central model identity GUID, and `u16str` locale code when saved (for example `ENU`).
- Version `9`: adds `u8` all local changes saved flag, `u32` central model reload-latest version number, `u16str` central model reload-latest episode GUID, `u16str` unique document GUID, and `u16str` unique document increment count.
- Version `10`: adds `u16str` model identity GUID after version `9` fields.
- Version `13`: adds `u8` single-user cloud model flag and `u16str` author after version `10` fields.
- Version `14`: adds `u16str` client application name after version `13` fields.

On Central workshared saves across versions `9` and `13`, byte `4` can be `1` while byte `5` is `0`; the text section reports `Worksharing: Central`.

### 2.2 Text section

Because single-byte fields precede the text section, the UTF-16LE block starts at either an even or an odd byte offset. Each line uses `Key: Value` separated by UTF-16LE `\r\n` (`0x0d 0x00 0x0a 0x00`). Keys include `Worksharing`, `Username`, `Central File Path` (versions `1` through `3`) or `Central Model Path`, `Revit Build` (versions `1` through `10`) or `Format` and `Build` (versions `13` and `14`), `Last Save Path`, `Open Workset Default`, `Revit LT File` (version `6`) or `Project Spark File` (version `9` and later), `Central Model Identity`, `Locale when saved`, `All Local Changes Saved To Central`, `Central model's version number corresponding to the last reload latest`, `Central model's episode GUID corresponding to the last reload latest`, `Unique Document GUID`, `Unique Document Increments`, `Model Identity`, `IsSingleUserCloudModel`, `Author`, and `ClientAppName`.

On the `IsSingleUserCloudModel` line, Revit writes the key and separator in UTF-16LE followed by null-terminated ASCII bytes (`False\0` or `True\0`) before the UTF-16LE `\r\n` terminator. A 5-byte `True\0` shifts the byte alignment of subsequent UTF-16LE lines by one byte.

Release year resolution prefers an explicit `Format` value or a standalone four-digit year in the build string; when neither is present, the release year equals the four-digit year prefix of a `YYYYMMDD_HHMM` build tag plus one.

## 3. `PartAtom` and `ProjectInformation`

Both streams carry UTF-8 Atom XML (`<entry xmlns="http://www.w3.org/2005/Atom" xmlns:A="urn:schemas-autodesk-com:partatom">`):

- In `.rfa` families and `.rft` family templates, `PartAtom` stores the XML directly.
- In `.rvt` projects and `.rte` project templates, `ProjectInformation` is a Deflate-compressed ZIP archive holding one UTF-8 XML member (matching `*.xml`, such as `project.xml` or `*.project.xml`).

Standard elements under `<entry>`:

- `<title>`: document title.
- `<updated>`: ISO 8601 UTC timestamp.
- `<category>`: contains `<term>` and `<scheme>`. The category whose `<scheme>` equals `adsk:revit:grouping` names the Revit family category; `<scheme>` `std:oc1` carries an OmniClass code.
- `<link>/<A:design-file>`: carries `<A:product>` (`Revit`) and `<A:product-version>` (release year).
- `<A:family>` (families): carries `<A:variationCount>` and `<A:part>` type entries with parameter values and units.
- `<A:features>/<A:feature>/<A:group>` (projects and families): carries grouped identity properties such as `Project_Name`, `Project_Number`, `Building_Name`, and `Organization_Name`.

## 4. `TransmissionData`

`TransmissionData` is a single `u16str` (§2.1) carrying UTF-16LE XML.

The root element `<TransmissionData>` carries `version` and `isTransmitted` attributes and zero or more `<ExternalFileReference>` children. Each `<ExternalFileReference>` contains `<ElementId>`, `<ExternalFileReferenceType>`, `<LastSavedPath>`, `<LastSavedAbsolutePath>`, `<LastSavedPathType>`, `<LastSavedLoadState>`, `<DesiredPath>`, `<DesiredPathType>`, and `<DesiredLoadState>`.

## 5. `0x05221962` archive header, `RevitPreview4.0`, and `Contents`

`RevitPreview4.0` and `Contents` share a common archive wrapper:

1. `u32` opening magic `0x05221962`.
2. `u32` archive version (`0x16` before Revit 2008, `0x17` on Revit 2008 through 2012, `0x18` on Revit 2013 and early 2014, `0x1a` on Revit 2014 through 2023, `0x1b` on Revit 2024, `0x1c` on Revit 2025 and 2026, `0x1f` on Revit 2027).
3. `u32` flag word (`1`).
4. `u32` prefix byte count `P`, followed by `P` ASCII prefix bytes.
5. For archive versions through `0x1b`, a 66-byte primitive-size table (`u32` `2`, `u32` `8`, sixteen `u16` primitive sizes `[1, 1, 1, 1, 2, 2, 4, 4, 4, 4, 4, 4, 8, 8, 8, 8]`, three `u32` words, `u16` `9`, and three `u32` words). Archive versions `0x1c` and later omit this table.
6. `u32` closing magic `0x05221962`, followed by one `u32` secondary word.

In `RevitPreview4.0`, payload bytes after the secondary word hold inline `FilePreview` and `ARasterImage` descriptors, a little-endian `u32` byte length, a standard PNG byte stream (`89 50 4E 47 0D 0A 1A 0A` through `IEND` and its 4-byte CRC), and trailing scalar fields (`m_width`, `m_height` as two `u32` values on Revit 2013; `m_dpiX`, `m_dpiY`, `m_widthInFeet`, `m_heightInFeet` as four `f64` values followed by `m_width`, `m_height` as two `u32` values on Revit 2019 and later).

In `Contents`, payload bytes after the secondary word hold a gzip-framed `DocumentStorageIndexImpl` object containing worksharing owner name, software version string, central model GUID, and stream revision fields.

## 6. `Formats`, `Global`, and `Partitions` streams

### 6.1 Paged framing and gzip members

Streams under `Formats/Latest`, `Global/*`, and `Partitions/<digits>` divide into fixed storage pages measured from offset `0`:

- Payload bytes per full page: `64,896` (`0xfd80`).
- Interstitial bytes after each full page: `353` (`0x161`).
- Full page stride: `65,249` bytes.

Removing each interstitial before decompression restores standard RFC 1952 gzip members whose CRC-32 and uncompressed length (`ISIZE`) trailers match their inflated payloads.

### 6.2 `Formats/Latest` binary schema

Inflated `Formats/Latest` stores a complete class schema followed by an 8-byte zero terminator. Classes take sequential serialization tags starting at `12`, assigned in definition order (including inline definitions introduced when a reference has bit `0x8000` set).

Each class definition contains:

1. `u16` zero pad and `u16` byte length followed by ASCII class name.
2. `u16` parent class reference (tag in bits `0..=14`; bit `0x8000` introduces an inline class definition).
3. `u32` version word and `u32` field count.
4. Field entries: `u32` name length, ASCII field name, `u32` descriptor (`base` in byte `0`, `modifier` in byte `1`, `flags` in bytes `2..=3`), optional `u32` array length when `modifier` is in `0x10..=0x13`, optional class reference when `base == 14` and `modifier` is in `{0x00, 0x10, 0x50}`, and nested descriptor when `base == 13`.
5. On Revit 2014 and later, a `u32` count followed by that many 16-byte GUID entries. Schemas before Revit 2014 omit this trailer.

Field flag bit `0x02` marks runtime-only fields omitted from serialized records (including `0x02`, `0x12`, and `0x22` on Revit 2027).

### 6.3 Serialized object-graph wire encoding

Instance records carry no field tags. Each record begins with a `u16` root class tag, followed by the root object's fields in base-first inherited order, followed by queued pointer-referenced objects in breadth-first (FIFO) order.

Field descriptor `base` codes (byte `0`):

- `1`: `bool` (`u8`, `0` or `1`).
- `2`: `u8` byte (`modifier = 0x50` encodes a length-prefixed raw byte array).
- `3`: `i16`, `4`: `i32`, `5`: `u32`, `6`: `f32`, `7`: `f64`, `11`: `i64` (all little-endian).
- `8` (with `modifier = 0x60`): `u16str` (§2.1).
- `9`: 16-byte GUID (Windows byte order).
- `10`: `ClassDefinitionRef` (`u16` tag).
- `13`: nested descriptor wrapper.
- `14`: class object (inline when `modifier = 0x00`, pointer otherwise).

Field descriptor `modifier` codes (byte `1`):

- `0x00`: scalar or inline class object.
- `0x01`, `0x02`, `0x04`: owning pointer (`u32` token; if non-zero, followed by `u16` class tag and queued in FIFO order on first occurrence of `token`; token `0xffffffff` is unshared and always queues a fresh object).
- `0x03`: token-only backreference or external pointer (`u32` token only, no class tag, never queued).
- `0x10`–`0x13`: fixed-length array of the base modifier `modifier & 0x0f`, using the schema's `array_count` (modifier `0x14` is unresolved; see `RV-24` in `rvt-open-items.md`).
- `0x50`–`0x54`: `u32`-counted dynamic array of the base modifier `modifier & 0x0f`.
- `0x60`: length-prefixed UTF-16LE string (`base = 8`).

Special cases: `ESEntity.m_blob` uses an `i32` discriminator (`0` absent, `-1` followed by a 16-byte Extensible Storage schema GUID from `Global/Latest`), and `VarSketchObj.m_params` encodes a dynamic pointer array (`0x51`). Element identifiers (`ElementId`) are 32-bit signed integers through Revit 2023 and 64-bit signed integers from Revit 2024 onward.

### 6.4 `Global/*` tables

Each `Global/*` stream begins with an 8-byte prefix before its gzip member (some project streams start at offset `0`).

- `Global/Latest`: root class `ADocument` referencing `AppInfoManager` and `ESSchemaStorage`, which defines file-local Extensible Storage schemas (`m_storedSchemas` through 2024, `m_schemaUsageMap` from 2025).
- `Global/History`: root class `DocumentHistory`. The header stores a `u32` episode count at offset `0x0e` and four project GUID slots (Windows byte order) at offsets `0x16`, `0x26`, `0x36`, and `0x56`. Offsets `0x16`, `0x36`, and `0x56` match across saves; on some Central workshared files, offset `0x26` stores a distinct GUID. After a `u32`-counted table at offset `0x66`, a matching `u32` count introduces 17-byte entries (16-byte episode GUID and a terminator byte such as `0x28` or `0x1e`), closed by a zero `u32` trailer. The project GUID XORed with `-16`, `-15`, and `-14` into its final 32 bits yields the IFC `GlobalId` of the project, building, and site.
- `Global/ElemTable`: root class `ElemTable`, holding a `u16` class tag, `u32` element count, fixed-width element records (`28` bytes from Revit 2008 through 2023 with 32-bit ids; `40` bytes from Revit 2024 with 64-bit ids; earlier files without `SegmentMarker` can also use `40`-byte rows carrying 32-bit ids), a `u32`-counted graveyard array, `m_pSource` (pointer token `0xffffffff` from Revit 2015, shared object token before 2015), boolean load flags (`m_bExpandAllOnLoad`, plus `m_bLastElementIdOverride` from Revit 2024), and a zero `u32` trailer.
- `Global/PartitionTable`: root class `PartitionTable`, holding `m_pADoc`, a `u32` partition count, and workset/partition entries storing a 16-byte GUID, a `u32` workset id, 16 bytes of metadata, one flag byte, a `u16str` partition name, and 20 trailing bytes (`5 x u32`).
- `Global/DocumentIncrementTable`: root class `DocumentIncrementTable`, mapping modification episodes to partition indices through `m_increments`, `m_localIncrements`, and redirect version chains.
- `Global/ContentDocuments`: sequence of `ContentMarker` records carrying 16-byte `ContentKey` GUIDs and element counts for live loaded family documents, followed by embedded document summary headers (`ADocument`, `ElemTable`, `DocumentHistory`).

### 6.5 `Partitions/<digits>` streams

Partition streams split records into three channels: `101` (element header/type/category summary), `102` (element data records), and `103` (saved graphics/geometry graphs). Each stream begins with an 8-byte header whose leading `u32` selects the framing generation:

- Header `4`–`5` (Revit 2008–2010): one gzip member containing channel `101`, `102`, and `103` sections in order. Header `4` omits element ids in channels `102` and `103`, matching records positionally to channel `101`.
- Header `6` (Revit 2011): tagless segments (`flags`, `size`, `raw_size`, `object_count`, `u64` channel, gzip payload, immediate `u32` checkback).
- Header `7`–`9` (Revit 2012+): tagged marker records (`ContentMarker`, `ContentKey`, `SegmentMarker`, `SegmentCheckback`, and optional `SignatureMarker` on header `8` and `9` from Revit 2018). Continuation flags in `m_continuationBits` join multi-segment groups.

Each reassembled group holds dual-length-framed records (`id`, optional channel `102`/`103` word, `u32` body length, body bytes, repeated `u32` body length). Element ids are 32-bit through Revit 2023 and 64-bit from Revit 2024 (§6.3). Groups preceded by a `ContentKey` belong to an embedded loaded family document identified by that 16-byte key.

## 7. Saved geometry records (channel `103`)

Channel `103` stores one serialized object graph per element rooted at `GElement`. Internal lengths are in feet (`1 ft = 304.8 mm` exact) and internal angles are in radians. Empty bodies (fewer than 2 bytes) act as sentinel records.

### 7.1 Container, instance, and filter nodes

- Container nodes: `GElement`, `GGroup`, `GFilter`, `GGTag`.
- Instance node: `GInstance` referencing `InstanceInfo` (`m_Trf`, `m_cda`, `m_symbolId`, and `m_GRepId` on Revit 2023 and later) and optional `m_oEmbeddedSymbolGRep`. `m_forbiddenTarget.m_targets == 53246` marks view-excluded hidden instances.
- Helper and non-body leaves: `GBiFlipControl`, `GFlipControl`, `GText`, `GImposter`, `GPointCloud`.
- `GGroup` and `Geometry` nodes whose `m_GInfo.m_categoryId` resolves through `GStyleElem` to `-2000896` (wall layer reference planes) are non-shape helpers and are skipped. Non-physical helper element classes (`VarSketch`, `Sketch`, `Path3d`, `SketchPlane`, `RefPlane`, `ProfileRefPlane`, `ReferencePoint`, `Hub`, `BasePoint`, `CoordinateSystemDisplayElem`, `AnalyticalModel*`, `AnalyticalMember`, `AnalyticalPanel`, `LineLoad`, `AreaLoad`, `PointLoad`, `BoundaryConditions`, `CurtainGridLine`, `SegmentCenterLine`, `PipeFittingCenterLine`, and `Viewer3d`) do not emit channel-103 model bodies. `CurveElem` records are classified from their channel-102 record: sketch curves (`SketchMembership`), path/rail/measurement/reference helper curves (`Path3dMembership`, `RailPathCurveData`, `RailCurveData`, `AreaMeasureCurveData`, `SkeletonCurveData`, `GeomRefCurveData`, `EdgeRefCurveData`, `CurveWallAssocProp`), room/area/space separation lines (`m_areaSeparation`, `m_bMEPSpaceSeparation`, `m_bMEPLoadAreaSeparation`), and project-view 2D detail lines (`m_detail` true with a view owner and no family owner) are excluded from model bodies, while standalone model lines and family symbolic lines without those helper markers remain.
- Uncut family instances carry no non-empty `Geometry` faces in channel `103` and reference their `FamilySymbol` through `GInstance`. Cut or joined family instances carry both their own trimmed `Geometry` solid and a `GInstance` (whose `m_oEmbeddedSymbolGRep` carries view-specific 2D linework).

`GFilter` evaluates `m_oConditions`:

- `GConditionInt`: `m_comp == 0` tests inequality (`!=`) and `m_comp == 3` tests equality (`==`). `m_param == 3` selects detail level (`1` coarse, `2` medium, `3` fine); `m_param == 1` selects view type (`4` is 3D); `m_param == 6` and `m_param == 7` occur on view-specific wall, roof, and topography wire branches.
- `Geometry.m_GInfo.m_flags`: bits `5..=8` (mask `0x1e0`) form a four-bit visibility/role field. On `Geometry` nodes, `0x00` marks visible model geometry, `0x20` marks opening/void/curve-driver geometry, and `0xe0` (`0x20 | 0x40 | 0x80`) marks hidden family geometry excluded from the active type or view (such as optional trims toggled off by visibility parameters). Other node classes (`Face`, `Edge`, `GGroup`, `GLine`, `GInstance`, `GBiFlipControl`) reuse the same mask with distinct role values.
- `GConditionDir`: `m_comp == 8` with `m_negateDirCondition == true` selects non-plan 3D model geometry; `m_comp` values `0`, `6`, `7`, `8` (unnegated), `10`, and `11` select directional or 2D symbolic branches.
- `GConditionCut`: `m_comp` values `6` and `7` with `m_negateDirCondition == false` select cut-view copies; negated conditions select uncut 3D solids.
- `GConditionSelected`: selection-only branch.

Opening elements (such as `SWallRectOpening`) store void `Geometry` solids in channel `103` that cut host elements and are not visible model bodies.

### 7.2 B-rep solids (`Geometry`)

`Geometry` lists `Face` objects in `m_pFaces` and `Edge` objects in `m_pEdges`.

- `Face` carries `m_pSurf`, `m_pFirstLoop`, `m_faceRegions` (painted sub-faces with distinct `m_renderStyleId` whose outer edges carry null second face pointers and lie along the parent face's boundary edges while internal seam edges link sibling regions; adjacent split faces can partition a shared boundary edge at different positions, so conformal takeover splits shared straight edges at the union of knot positions), `m_renderStyleId` (element id referencing `MaterialElem`, or negative sentinel/built-in id), `m_GInfo`, and face flags (`m_faceFlags` on Revit 2008–2013, `m_faceFlags_v9` on Revit 2014 and later; absent on Revit 2007). Bit `0x2` of the face flags toggles `Surface.m_orientFlag`. Faces with null `m_pFirstLoop` and `m_GInfo.m_flags` bit `0x8000` set are empty-trim placeholders.
- `EdgeLoop` and `EdgeLoopWithChainEnvelopes` chain along `m_nextLoop`, and reference the first loop edge via `m_next`.
- `Edge` carries no 3D curve pointer; it stores `m_pFace[2]`, `m_next[2]`, `m_prev[2]`, `m_firstAndLastEdgePnts[2]` (`uv[2]`), `m_interiorEdgePnts[]` (`uv[2]`), and `m_flags`. The backreferences `m_pFace`, `m_next`, and `m_prev` on `Edge` and `EdgeLoop` use pointer modifier `0x03` / `0x13` (token-only backreferences with no class tag). The last edge's `m_next[side]` points back to the owning `EdgeLoop`. Edge endpoint order is undirected relative to either face; chaining endpoints end-to-start establishes coedge sense.

### 7.3 Surface and curve carriers

`Surface` base fields are `m_Envelope` (`m_corners: [[u0, v0], [u1, v1]]`) and `m_orientFlag`. The nine schema subclasses are:

- `Plane`: `origin + u * xVec + v * yVec`.
- `CylSurf`: `center + radius * (cos(u) * xVec + sin(u) * yVec) + v * zVec`. Frames can be left-handed (`(xVec × yVec) · zVec < 0`).
- `ConeSurf`: `center + v * (cos(halfAngle) * zVec + sin(halfAngle) * (cos(u) * xVec + sin(u) * yVec))`; `v` is slant distance along the generator.
- `SurfRev`: revolves `m_pProfileCurve` (evaluated in the local frame `(xVec, yVec, zVec)`) about `zVec` by angle `u`. Spheres and tori are encoded as `SurfRev` with a `GArc` profile; cylinders, planes, and cones can also be encoded as `SurfRev` with a `GLine` profile.
- `RuledSurf`: linear ruling `(1 - v) * C1(u) + v * C2(u)` between `m_pProfileCurve1` and `m_pProfileCurve2`, with fallback apex points `m_Point1` / `m_Point2` when either curve pointer is null. When either rail is a `GCylindricalHelix`, the face carrier is emitted as an exact procedural ruled surface referencing the converted rail curves (with each helix rail encoded as a procedural helix curve).
- `HermiteSurf`: tensor-product bicubic Hermite patch grid over `m_uParams`, `m_vParams`, and `m_NodeArray` (`m_iPoint`, `m_iTangent[2]`, `m_iMixedDer` scaled by cell widths `du`, `dv`, and `du * dv`). `m_Envelope` can extend slightly past the outer parameter knots.
- `OffsetSurf`, `SharedSurface` (indirection via `m_pGeom`), and `TempImportNurbsSurf` (empty placeholder).

`GCurve` base field is `m_endParams: [t0, t1]`. The schema subclasses are `GLine`, `GArc`, `GEllipse`, `GHermiteSpline`, `GNurbSpline`, `GCylindricalHelix` (`basePnt + radius * (cos(t) * xVec + sin(t) * yVec) + (pitchOver2PI * t) * zVec`), and `GOffsetCurve` (Revit 2021 and later). Free curves and points outside view-specific `GConditionDir` branches represent 3D wire geometry.

### 7.4 Meshes (`GPolyMesh`)

`GPolyMesh` references a `FacetedTopology*` object via `m_pFacetedTopology` alongside `m_materialID` (referencing `MaterialElem` or `-1`), `m_interiorGStyleID` (referencing `GStyleElem` or `-1`), and `m_polyMeshFlags`. Schema revisions define 14 `FacetedTopology*` classes through Revit 2021 and 56 classes from Revit 2022 (adding UV-storage and `t` variants). `FacetedTopology0` stores `m_pointsArr`, `m_facetsArr`, `m_normalsFlag` (`0` per-vertex, `1` `m_commonNormal`, `2` per-facet), `m_commonNormal`, and `m_normalsArr`. `FacetedTopology8` carries the same arrays and adds `m_edgeVisFlagsArr`.

## 8. Family definitions, sketches, forms, and formulas

A Revit family uses the same element record format both inside a standalone `.rfa` file and inside a live keyed block (listed in `Global/ContentDocuments`) within an `.rvt` project.

### 8.1 Owning `Family` record, parameters, and types

- A family document's own `Family` record has an empty `m_name` and is not referenced by any `FamilySurrogate.m_elemId`. When a file holds more than one unnamed, unreferenced `Family` record, the document's own family carries the populated `FamilyTypeTable` and the smallest template element id.
- Family metadata flags on `Family` include `m_categoryId`, `m_omniClassCode`, `m_inPlace`, `m_bShared`, `m_bHasTypesFromCatalog`, `m_isWorkPlaneBased`, and `m_bIsHostBased`.
- `FamilyTypeTable` stores `m_pairs` (`name`, `params` holding a `FamilyParams` object) and the active zero-based type index `m_idx`. Families with no named types store either one blank `" "` entry or zero rows with active values directly on `Family`.
- `ParamElemFamily` and `SharedParameterElement` define parameters via `m_pParamDef` (`m_caption`, `m_specTypeId` on newer releases or legacy `m_unitType`, shared GUID, instance and reporting flags).
- `FamilyParams` stores each parameter slot with `m_paramId`, `m_value` (floating-point; lengths in feet, angles in radians), `m_int` (integer and boolean values), `m_str` (text), `m_elemId` (material or nested family symbol reference), and optional `m_oExpression` formula AST.
- Verified formula AST expression opcodes:
  - `BinaryOperatorExpression.m_binaryOperator`: `1` (`+`), `2` (`-`), `3` (`*`), `4` (`/`), `5` (`^`), `6` (`=`), `7` (`>`), `8` (`<`).
  - `UnaryOperatorExpression.m_unaryOperator`: `1` (unary negate).
  - `FunctionExpression.m_function`: `1` (`sin`), `2` (`cos`), `3` (`tan`), `9` (`sqrt`), `10` (`if`), `12` (`and`), `13` (`not`), `14` (`abs`), and `21` (`size_lookup`, retained as source text because lookup tables are external).
- `FamDimConstrMgrImpl.m_paramExprs` links form property slots to family parameters, and `LinearDimString.m_ArrSegInfo[i].m_paramId` holds the parameter label of a labeled dimension segment. `LinearDimString.m_useEqualityFormula` marks equality constraints.

### 8.2 Sketches, curves, and planes

- `SketchPlane` stores an orthonormal frame in `Trf` (`m_or` origin in feet; columns of `m_3x3` are `x_axis`, `y_axis`, and `raw_z`) together with `m_flipZ`.
- `CurveElem` owns a `CurveElemDriver` whose `m_pCrv` pointer identifies the profile curve (`GLine`, `GArc`, `GEllipse`, or `GNurbSpline`). Arc records can contain an auxiliary zero-length `GLine` center mark in the same object graph, so readers must follow `CurveElemDriver.m_pCrv`.
- `Path3d.m_curveLoops` stores three-dimensional sweep paths. `FamilySymbol.m_arrProfileLoops` stores loaded profile family cross-sections on `z = 0`.
- `RefPlane` records store datum planes via `m_bubbleEnd`, `m_freeEnd`, `m_cutVec`, and origin/closure flags. `Alignment` records store lock constraints.

### 8.3 Form elements and visibility

- Form built-in parameter ids stored in `ParamValueSetDouble` / `ParamValueSetInt`:
  - `ExtrusionElem`: start `-1001800`, end `-1001801` (feet along the effective sketch normal).
  - `RevolutionElem`: start angle `-1001802`, end angle `-1001803` (radians).
  - `BlendElem`: first offset `-1001804`, second offset `-1001805` (feet).
  - Form visibility: `IS_VISIBLE_PARAM` (`-1006205`), with parameter bindings in `FamilyParametrizedElemParamsCell`.
- When `ExtrusionElem.m_alwaysRefPlaneNorm` is `false` and the unflipped `SketchPlane` raw normal is `(0, 0, -1)` (with `m_flipZ = false`), Revit extrudes along `+Z`. A horizontal `SketchPlane` with `m_flipZ = true` and `m_alwaysRefPlaneNorm = false` also extrudes along `+Z`.
- `RevolutionElem` revolves its closed sketch loop around the curve marked as axis; `RevolutionCurveData.m_bOldAxis = true` uses `cross(radial, axis)` for positive turn direction.
- `SweepElem` references either a planar `m_pathSketchId` or a `m_path3dId`, and either a `m_profileSketchId` or a loaded `m_profileFamSymId` with `m_angle`, `m_xOffset`, `m_yOffset`, `m_flippedX`, and optional `ProfileRefPlane`.
- `FamilyGeomCombination.m_svMap` records solid-to-void cut lists (`solid_id -> void_ids`) alongside `m_alwaysVisibileVoids`.
- `RadialArray` records store `m_labelId` (count parameter), `m_origIds`, `m_copyIdArrs`, and `m_rotationAngles`.
- `ConnectorElem` stores MEP connector domain subclasses (`ConnectorElemDomainPiping`, `ConnectorElemDomainHvac`, `ConnectorElemDomainElectrical`), sizes, system type, flow fields, and parameter bindings.
- `m_famElemVisibility.m_flags` packs visibility bits across bits `1..=5` (`0x0002..=0x0020`), bit `6` (`0x0040`), and bits `13..=15` (`0x2000`, `0x4000`, `0x8000`); see `RV-07`.

## 9. Placement, hierarchy, links, coordinates, and visibility

- **Internal units and transform convention.** Revit stores lengths in feet (`1 ft = 304.8 mm`) and angles in radians. `InstanceInfo.m_Trf` holds a row-major 3x3 matrix (`m_3x3`) and a translation vector (`m_or`) in feet, mapping local points to parent space as `M * p + o`. Negative matrix determinants encode mirroring directly alongside flip flags (`FamilyInstance.m_flippedX`, `FamilyInstance.m_flippedY`, `FamilyInstance.m_workPlaneFlipped`).
- **World-space nested records and cut instances.** Nested shared `FamilyInstance` children (`m_superInstanceId` paired with parent `m_subInstTable`) and attached nested `RvtLinkInstance` children (`m_parentInstanceId`) store world coordinates in `InstanceInfo.m_Trf`. Tree emission computes `parent_world^-1 * child_world` under a local assembly wrapper to prevent double transforms. Instances carrying `CopyGeomToInstGStep` store their modified solid directly in world coordinates in channel 103, so placement assigns an owned `ProductDefinition` at the identity transform instead of reusing the symbol solid or re-applying `InstanceInfo.m_Trf`. Uncut instances bind their geometry prototype to `InstanceInfo.m_symbolId` (the drawn symbol) when resolved, falling back to `m_masterSymbolId`.
- **Symbols, names, and categories.** `FamilySymbol`, `SysPanelFamSym`, and `SysMullionFamSym` carry type names in `SymbolInfo.m_name` and parent families in `m_familyId`. Per-instance curtain panel and mullion symbols omit `SymbolInfo.m_name` and reference the named type symbol through `m_masterId`. Category lookup walks `Element.m_categoryId`, then the symbol and its `m_masterId` chain, then `Family` and `FamilySurrogate`.
- **Curve-driven families.** `FamInstCurveDriver` (and related curve-driver classes) stores reference-level bindings, rotation angles, insertion offsets, and pointer-referenced `GLine` curves (`m_origin`, `m_dirVec`, `m_endParams`).
- **Levels and containers.** Standalone project levels leave `Level.m_unplacedOwnerId` unset and expose `m_text`, `m_isBuildingStory`, and elevation through `m_pSurface` (`Plane.m_origin[2]`). Copies owned by groups or containers carry `m_unplacedOwnerId` and alias back to the matching standalone level. `ElementGroup` references its `ElementGroupType` via `GroupAssocMembership.m_groupId`, records members in `ElementIdIndexPairSet.m_data`, and lists omitted member indices in `m_excludedIndices`, `m_deletedIndices`, and `m_removedIndices`. `AssemblyInstance` pairs with `AssemblyType` through `AssemblyTracker.m_mapTypeInsts`. Structural `JoistSystem` records list active beam members in `m_heldBeams`; `TrussElement` records list active members in `m_heldElems`. `PartMaker.m_dividedElementIds` stores wrapper entries carrying `m_linkInstOrHostId`, while `DPart` carries `ElementPartMakerInfo.m_partMakerId`, `m_excluded`, and original element metadata.
- **Linked models.** `RvtLinkSymbol` stores the saved path (`m_otherDocModelLocation.m_lastKnownModelPath.m_path`), model identity GUID, attachment and relative flags (`m_isAttachment`, `m_relative`), and load flag (`m_shouldLoadSource`). `TransmissionData` load states mark unloaded links. Links map to external `ProductDefinition` references that remain unopened and hold no embedded bodies or occurrences.
- **Shared coordinates and site.** `ActiveGeoLocationTrackingElement` selects the active `GeoLocation`, whose `InstanceInfo.m_Trf` maps shared coordinates to internal coordinates and references `GeoSite` (latitude, longitude, elevation, time zone, place name, and coordinate system). `BasePoint` distinguishes project base point (`m_locationType = 0`) and survey point (`m_locationType = 1`). `TrueNorth.m_angle` records true north rotation in radians.
- **Phases, design options, and worksets.** Project phase order comes from `AllProjectPhases.m_phaseIds` (excluding records with `m_famId` set) and `ProjectPhase` names; the last phase acts as the default active phase. Non-spatial elements created after or demolished at or before the active phase remain in the document with `visible = Some(false)`. `RoomElem.m_phaseId` compares directly against the active phase. `DesignOptionSet.m_mainDesignOption` selects the primary option; elements in non-primary options remain in the document with `visible = Some(false)`, while unresolved sets stay visible with a loss note. Workset layers come from `Global/PartitionTable` (§6.4).
- **Document tree.** Elements appear once under `Project -> Storey -> Category -> [Model Groups | Assemblies | Structural Beam Systems | Structural Trusses | Links | FamilyInstance]` with `UpAxis::Z`.

## 10. Building system elements

Element object graphs store lengths, coordinates, widths, heights, offsets, and diameters in decimal feet (`1 ft = 304.8 mm`), areas in square feet, and volumes in cubic feet. Element identifiers use `m_id` (32-bit signed integer) through release `2023` and `m_id64` (64-bit signed integer) from release `2024` onward.

### 10.1 Walls, compound structures, and openings

- `SWall` and `ArcWall` inherit `VWall` and carry `m_WallAttributesId` (type element ID), `m_assocLevelId` (base level ID), `m_upToLevelId` (top constraint level ID), `m_wallKeyRef` (location line mode; `0` is wall centerline), `m_isFlipped`, `m_isStructuralSignificant`, `m_wallStructuralUsage`, and from release `2021` onward `m_wallCrossSection` (`1` is vertical).
- `VWallDriver.m_pCrv` points to a `GLine` (`m_origin`, `m_dirVec`, `m_endParams`) or `GArc` (`m_center`, `m_xVec`, `m_yVec`, `m_radius`, `m_endParams`).
- `VWallDriver.m_controlJoinsSet` stores `m_JoinInfo` entries with `m_wallJoinType` and `m_info` records (`m_elemId`, `m_joinedEnd` with `0` start, `1` end, `2` middle, and `m_bTangent`).
- Built-in wall parameters stored in `ParamValueSetDouble` use IDs `-1001105` (user/unconnected height), `-1001101` (unconnected height fallback), `-1001108` (base offset), `-1001109` (top offset), `-1012828` (top extension distance), and `-1012829` (base extension distance).
- Wall cut steps are recorded as `WallCutoutGStep`, `WallEmbedWallGStep`, `WallRectOpeningGStep`, and `WallShadowCutoutGStep` with cutter element ID `m_instId`.
- `BasicWallType`, `NewCurtainWallType`, and `StackedWallType` store their name in `SymbolInfo.m_name` and their wall function in `m_function` (`0` interior, `1` exterior, `2` foundation, `3` retaining, `4` soffit, `5` core shaft). `StackedWallType.m_subWalls` lists stacked sub-wall entries (`m_wallTypeId`, `m_height`, `m_sideOffset`, `m_topExtension`, `m_bottomExtension`, `m_flipped`).
- `CompoundStructure` (shared by wall, floor, roof, ceiling, building pad, and toposolid types) stores `m_layers` ordered exterior/top first (`m_layerWidth`, `m_layerFunction`, `m_materialId`, `m_profileId`, `m_layerId`, `m_layerCapFlag`, and from release `2026` onward `m_layerPriority`), `m_numShellLayersExt`, `m_numShellLayersInt`, `m_endCap`, `m_openingWrapping`, `m_structuralMaterialLayerIndex`, and `m_variableLayerIdx`.
- `SWallRectOpening` and `Opening` store `m_hostId` and `RectOpeningData` (`m_aPoint`, `m_lowerLeftCorner`, `m_upperRightCorner`). `ContFooting` stores `m_wallId`, `m_mainWallId`, `m_typeId`, `m_wallWidth`, `m_eccentricity`, and `m_bFlipped`.

### 10.2 Floors, roofs, ceilings, building pads, and terrain

- `Floor` stores `m_floorAttributesId`, `m_assocLevelId`, and `m_roomBounding`.
- `Ceiling` stores `m_ceilingAttributesId`, `m_assocLevelId`, and height offset parameter `-1002300`.
- `ProfileRoof` stores `m_roofAttributesId`, `m_assocLevelId`, `m_upToLevelId`, `m_sketchId`, `m_curveLoops`, `m_slopeCurves`, and built-in parameters `-1001710` (rafter cut), `-1001711` (fascia depth), and `-1001705` (max ridge height). Slope arrow curves carry `SlopeCurveData` (`m_startHeight`, `m_endHeight`, `m_angle`, `m_useAngle`).
- Extrusion `Roof` stores `m_roofAttributesId`, `m_baseLevelId`, `m_baseOffset`, `m_cutSketchId`, and `m_extrusionDepth` (two-element range in feet).
- `BuildingPad` stores `m_buildingPadTypeId`, `m_assocLevelId`, `m_cutSurfaceId`, `m_createdSurfaceId`, and height offset parameter `-1012502`.
- `SiteSurface` classifies ground (`m_isSiteArea = false`, unset `m_constrainingSurfaceId`), subregion (`m_isSiteArea = true`, `m_hostId`), and pad-cut surface (`m_isSiteArea = false`, set `m_constrainingSurfaceId`), with material parameter `-1002107`. `Toposolid` was introduced in release `2024` with `m_hostTopoId` and `m_asIsTopoId`.

### 10.3 Stairs, railings, structural systems, and curtain walls

- `StairsElement` stores `m_typeId`, `m_baseLevelId`, `m_topLevelId`, `m_actualRiserHeight`, `m_actualTreadDepth`, `m_actualNumberOfRisers`, and optional `MultistoryStairsDataCell.m_levelIdIndexPairSet.m_data` repeat level entries (`m_elementId`). `MultistoryStairs` links `m_standardStairsId`, `m_refLevelId`, and `m_excludedBaseLevelIds`. Each repeat level other than the base level and excluded levels produces an occurrence referencing the base stair assembly definition translated along Z by the level elevation difference. Legacy sketched `Stairs` and `Ramp` share `m_stairsAttrId`, `m_bottomId`, `m_topId`, `m_multistoryTopId`, `m_riserHeight`, `m_treadDepth`, `m_savedHeight`, and `m_sketchId`.
- `StairsRun` stores `m_stairsId`, `m_typeId`, `m_actualRunWidth`, `m_bottomElevation`, `m_topElevation`, `m_beginWithRiser`, `m_endWithRiser`, and `StairsTreadInfo` records. `StairsSupport` links its parent stair through `StairsElementMembership.m_groupId`. `BaseRailing` stores `m_stairsRailingAttrId`, `m_assocLevelId`, `m_stairsId`, and `m_stairsComponentId`.
- `CurtainGridLine` stores `m_hostId`, `m_isConstV`, `m_param`, and a `GLine`. `SysMullionFamSym` and `SysPanelFamSym` store mullion/panel geometry flags (`m_thickness`, `m_offset`, `m_angle`, `m_empty`, `m_isHostPanelSym`, `m_profileId`).
- `JoistSystem` stores `m_heldBeams` (`m_existingBeamId`), `m_spacing`, `m_clearSpacing`, `m_maximumSpacing`, `m_numberOfLines`, `m_elevation`, `m_symbolId`, and `m_sketchId`. `TrussElement` stores `m_heldElems` (`m_elemId`), `m_bearingOffset`, `TrussCurveDriver` (`m_pCrv`, `m_refLevelId`, `m_refLevelElev`), and `FamilyInstanceKeeper` (`m_famInstId`, `m_symbolId`).
- `Rebar` stores `m_hostId` and either an inline `m_instance` object (through release `2016`) or a pointer `m_oInstance` to `RebarInstance` (from release `2018` onward) carrying `m_barTypeId`, `m_shapeId`, `m_barLength`, `m_numberOfBarPositions`, and `m_distributionType` (from release `2026` onward), plus `RebarInstCache` centerline `GLine`/`GArc` curves. `RebarInSystem` links `m_systemId`, `m_scheduleMark`, and `m_key`. `RebarSystem` stores `m_hostId`, `m_symbolId`, `m_sketchId`, `m_totalVolume`, and `m_layers`.

### 10.4 Spatial elements and MEP linear networks

- `RoomElem` represents rooms (category `-2000160`), areas (`-2003200`), and MEP spaces (`-2003600`). Built-in parameters `-1006901` and `-1006900` store number and name; `m_levelId`, `m_upperLevelId`, `m_height`, `m_lowerOffset`, `m_upperOffset`, `m_cachedCircuitId`, `m_zoneElementId`, and `m_volumeBoundingElems` (`m_elemId`, `m_linkRef`) store spatial bounds. `LevelRoomPlan` stores `PlanTopology.m_segments` (`m_key`, `m_info.m_points` in feet) and `PlanTopology.m_circuits` (`m_id`, `m_area` in square feet, `m_sides`, `m_envelope`). Each entry in `m_sides` references a segment key by `(m_linkInstOrHostId, m_linkRef, m_majorIndex, m_subIndex)`; a negative `m_subIndex` reverses segment `-(m_subIndex + 1)`. Outer boundary loops carry a negative area; positive-area circuits (including `m_id = 0` when positive) correspond to rooms. Spatial elements are kept separate from building solid bodies.
- `RbsPipeCurve` and `RbsDuctCurve` store `m_idType` (`RbsPipeType`, `AbsDuctType`), `m_assocLevelId` (`m_idLevelStart` prior to release `2024`), `GLine` centerline, `m_dWidthOrDiameter`, `m_dHeight`, `m_vNormal` (aligned with `m_dHeight` for rectangular ducts), `m_dOffsetStart`, and `m_dOffsetEnd`. `PipeDomainDesignPropertyManager` supplies `m_dOuterDiameter`, `m_dInnerDiameter`, `m_dInsulationThickness`, `m_idSystemType`, and `m_sOverallSize`. `AbsDuctType` identifies cross-section shape via `AbsSysRectSweepProfile`, `AbsSysCircSweepProfile`, or `AbsSysOvalSweepProfile`.
- Pipe and duct element records (channel 102) store only history entries in `GeomTable.m_table` (`m_geomGeneratorId`) and `*ExtrusionGStep`; saved B-rep solids live in channel 103 when present. Straight circular pipes and straight rectangular or circular ducts are reconstructed analytically as closed B-rep solids and marked derived only when no saved solid is present.
- `Connector` objects carry `m_nIndex` and `m_arrRefs` (`m_connType = 1` for joined elements, including a self-reference to the opposite end of the same segment). Child `SegmentConnectorPosition` stores `m_paramOnCurve`; `SegmentConnectorCalculation` stores `m_idSystem`, `m_eSystemType`, `m_dFlow`, `m_dActualFlow`, and `m_eDirection` (`0` bidirectional, `1` in/sink, `2` out/source). `RbsHvacSystem`, `RbsPipingSystem`, and `RbsElectricalSystem` store system membership via `Connector.m_arrRefs`.

## 11. Parameters, definitions, categories, and project units

### 11.1 Parameter storage and sign rule

Every `Element` carries four optional pointers to typed parameter sets:

- `m_pParamValueSetDouble` (`ParamValueSetDouble`): floating-point values in Revit internal units (feet for lengths, square feet for areas, cubic feet for volumes, radians for angles).
- `m_pParamValueSetInt` (`ParamValueSetInt`): signed integer values and Yes/No booleans (`0` false, non-zero true).
- `m_pParamValueSetAString` (`ParamValueSetAString`): UTF-16LE text values.
- `m_pParamValueSetElementId` (`ParamValueSetElementId`): element-id references (`-1` when unset).

`FamilyInstance.m_pInstParams` and `FamilySymbol.m_pParams` point to a `FamilyParams` object (slot layout in §8.1, plus `m_instance` and `m_reporting`). A family type's slots hold both type parameters and family defaults for instance parameters; an instance inherits only type parameters whose definition omits `m_instanceParam`.

`FamilySymbol` links to its owning `Family` through `m_familyId` (rather than `m_famId`, which is `-1`) and stores its type name in `SymbolInfo.m_name` through `m_symbolInfo`. System types (`BasicWallType`, `FloorAttributes`, `RoofAttributes`) likewise store their type name in `SymbolInfo.m_name`.

Parameter identifiers follow a sign rule:

- Negative identifiers are built-in parameters (`BuiltInParameter`) with no in-file definition record.
- Positive identifiers reference a `ParamElem*` definition record in the same document (`ParamElemFamily`, `ParamElemExternal`, `ParamElemProject`, `ParamElemGlobal`, `ParamElemCategory`, `ParamElemRefTableEntry`, `ParamElemElectricalLoadClassification`).

### 11.2 Parameter definitions and category bindings

Each `ParamElem*` record points to a `ParamDef*` object through `m_pParamDef`. `ParamDef` carries `m_caption`, `m_paramElemId`, `m_allowVaryBetweenGroups`, `m_readOnly`, and `m_userVisible`, plus `m_groupTypeId` and `m_typeId` from Revit 2021 onward (or `m_groupElemId` on earlier releases). Concrete subclasses determine storage type:

- `ParamDefString`: text.
- `ParamDefValue`: floating-point value with `m_specTypeId` (Revit 2021+) or `m_unitType` (earlier releases).
- `ParamDefInt`: integer.
- `ParamDefYesNo`: boolean stored as integer `0`/`1`.
- `ParamDefMaterialBrowse` and `ParamDefFamType`: element-id reference.

`ParamElemExternal` stores a 16-byte Windows-order shared-parameter GUID in `m_externalParamKey.m_guidValue.m_guid`. `ParamElemProject` and `ParamElemExternal` list category bindings in `m_bindingIds`. Each `ParamBinding` stores `m_paramId`, `m_categoryId`, and `m_elemOrSymbol` (`1` for instance, `2` for type). `ParamElemGlobal` stores `m_constraintId`, `m_propertyId`, `m_reporting`, `m_value`, and `m_oExpression`.

### 11.3 Project information, display units, keynotes, and phase filters

- `ProjectInfo` stores document strings in `m_pParamValueSetAString`: `-1006316` (Project Number), `-1006317` (Project Name), `-1006318` (Project Address), `-1006319` (Client Name), `-1006320` (Project Status), `-1006321` (Project Issue Date), `-1019005` (Author), `-1019006` (Building Name), `-1019007` (Organization Description), and `-1019008` (Organization Name).
- `UnitsElem` stores `m_units` (`AUnits`) with `m_universalUnitSystem`, `m_decimalSymbol`, `m_digitGroupingSymbol`, and `m_digitGroupingAmount`. Revit 2021 onward stores `m_formatOptionsMap` mapping spec `ForgeTypeId` keys to `FormatOptions` (`m_unitTypeId`, `m_symbolTypeId`, `m_accuracy`, `m_roundingMethod`, and display flags). Releases through 2020 store a positional `m_formatOptionsArr` array whose entries hold integer `m_displayUnits` and `m_unitSymbol`; index `0` carries length (`0` or `7` metres, `1` centimetres, `2` millimetres, `3` or `4` feet, `5` or `6` inches). The project record has `m_famId` equal to `-1`; embedded family documents carry their family element id in `m_famId`.
- `KeynoteTable` stores `m_name`, `m_isBuiltIn`, `m_lastReadSucceeded`, and external reference cells (`ExternalFileReferenceCell`, `ExternalResourceReferenceCell`).
- `PhaseFilterElem` stores `m_name`, `m_bDefault`, and `m_phaseStatusPresentation`.

### 11.4 Categories and graphic styles

`CategoryElem` stores `m_ownerId`, `m_gstyleIds`, and `m_pCategory` (`Category`: `m_name`, `m_parentCategoryId`, `m_categoryType`, `m_flags`). `GStyleElem` stores `m_categoryId`, `m_ownerId`, `m_gstyleType` (`1` projection, `2` cut), and `m_pGStyle` (`GStyle`: `m_penNumber`, `m_color`, `m_linePatternId`, `m_materialElemId`, `m_isScreenSized`). Packed colors use Windows `COLORREF` (`0x00BBGGRR`) byte order.

### 11.5 Extensible storage

`Global/Latest` stores the document root (`ADocument`) referencing `AppInfoManager` (`m_pAppInfoManager`), whose `m_appInfoArr` holds `ESSchemaStorage`. Revit 2025 onward stores schemas under `m_schemaUsageMap` (`second.m_schema`); releases through Revit 2024 store them directly under `m_storedSchemas`. Each `ESField` stores `m_entryIndex`, `m_fieldName`, `m_fieldTypeName`, `m_containerType` (`0` scalar, `1` array, `2` map), `m_subSchemaGUID`, and either `m_specTypeId` (Revit 2021+) or `m_unitType` (earlier releases).

Elements carrying add-in data hold an `ESEntityCell` whose `m_entityMap` pairs schema GUIDs with entity pointers (`0` absent, `-1` followed by the 16-byte schema GUID when present).

## 12. Materials, appearance assets, and property sets

### 12.1 Material record

`MaterialElem` points to a `Material` object through `m_pMaterial`. Key fields are `m_name`, `m_color` (Windows `COLORREF`, `0x00BBGGRR`), `m_transparency` (`0.0` opaque to `1.0` transparent), `m_smoothness`, `m_shininess`, `m_glow`, `m_bUseRenderAppearance`, `m_sMaterialClass`, `m_sCategory`, `m_keywords`, `m_appearanceAssetId`, `m_structuralPropertySetId`, surface and cut pattern ids and colors (including background patterns from Revit 2019 onward), and `m_assetMap`.

`m_assetMap.m_sharedAssetIdMap` maps asset-kind GUIDs to `PropertySetElement` ids:

- `edc9f62d-48e4-4a9e-abb9-22c8664c012c`: structural property set (`m_propertySetType = 1`).
- `164800ec-0722-4b26-a235-04ffc53660d5`: thermal property set (`m_propertySetType = 2`).

### 12.2 Structural and thermal property sets

`PropertySetElement` stores `m_propertySetType` and `m_oParamSet` (`ParamSet` pointing to the four typed parameter sets). Dimensioned physical values use Revit's foot-based internal units (`1 ft = 0.3048 m`):

- `-1152313`: density in `kg/ft^3` (`value / 0.3048^3` gives `kg/m^3`).
- `-1152312`: specific heat in `ft^2/(s^2*K)` (`value * 0.3048^2` gives `J/(kg*K)`).
- `-1152308`: thermal conductivity in `kg*ft/(s^3*K)` (`value * 0.3048` gives `W/(m*K)`).
- `-1152307`, `-1140415`, or `-1140312`: thermal expansion coefficient in `1/K`.
- `-1152302` or `-1140302`: Young's modulus in `kg/(ft*s^2)` (`value / 0.3048` gives `Pa`).
- `-1152305` or `-1140308`: shear modulus in `kg/(ft*s^2)` (`value / 0.3048` gives `Pa`).
- `-1152304` or `-1140305`: Poisson's ratio (dimensionless).
- `-1150464`: structural asset class (`2` glass or generic, `3` metal, `4` concrete, `5` wood).
- `-1140318` and `-1140319`: minimum yield stress and minimum tensile strength in `kg/(ft*s^2)` for metal assets (`-1150464 = 3`).
- `-1140314`: concrete compressive strength in `kg/(ft*s^2)` for concrete assets (`-1150464 = 4`).
- `-1152320` and `-1152328`: emissivity and porosity (dimensionless).
- String metadata: `-1152342` (schema identifier), `-1150481` (description), `-1150466` (asset name), `-1150465` (material class), `-1152340` (source).

Fields `-1140414`, `-1140410`, and `-1140321` hold wood-grade defaults carried on non-wood assets and are not emitted as isotropic metal or concrete strengths.

### 12.3 Appearance assets and external textures

`AppearanceAssetElem` holds an `AppearanceAsset` with `m_Name` and `m_Asset`. Each asset stores `m_sName` (schema or preset name) and `m_aAProperties` pointing to `AProperty*` objects (`m_sName`, `m_value`, `m_aConnected`, and length unit `m_unitTypeId` from Revit 2021 onward or `m_unit` integer code earlier: `1` cm, `2` mm, `3` ft, `6` in). Connected `UnifiedBitmapSchema` and `BumpMapSchema` nodes reference external image files through `|`-delimited paths in `unifiedbitmap_Bitmap` or `bumpmap_Bitmap`, with transform properties `RealWorldScaleX/Y`, `RealWorldOffsetX/Y`, `WAngle` (degrees), and `URepeat/VRepeat` under `texture_` (or legacy `unifiedbitmap_`) prefixes.

The decoder moves a colour, transparency, roughness, or metallic value outside 0 to 1 to the range and reports `rvt/material.value-clamped`.

### 12.4 Material resolution precedence

Revit resolves the effective material of a face or solid in order:

1. Painted face override.
2. Solid face `m_renderStyleId`.
3. Instance form or material parameter (for example `-1005500`, Structural Material).
4. Type material (`FamilySymbol.m_geomTag2MaterialId`, `SysMullionFamSym`/`SysPanelFamSym`/`ContFootingType.m_renderStyleId`, `CompoundStructure.m_layers`, `StairsRunType`/`StairsLandingType`/`StairsSupportType`, `StairsRailingAttr`/`TopRailType`/`HandRailType`).
5. Category graphic style material (`GStyleElem.m_pGStyle.m_materialElemId`, preferring `m_gstyleType = 1` over `2`).

Phase filters and `GraphicOverrides` describe view-time presentation overrides without modifying the native material assignment.

## 13. Views, sheets, schedules, datums, annotations, and media

All view and annotation records live on channel `102` and use model feet for lengths and coordinates. Element ids use `m_id.m_id` through Revit 2023 and `m_id.m_id64` from Revit 2024.

### 13.1 Views and cameras

`DBView*` elements store the view plane (`m_origin`, `m_horzDir`, `m_vertDir`, `m_viewDir`), view name (`m_viewName`), scale (`m_scale`), view template (`m_viewTemplateId`, `m_isTemplate`), hidden element ids (`m_explicitlyHiddenElements` and `HiddenElementsViewSettings.m_hiddenElements`), and excluded categories (`IckyExcludedCategoriesSetPtrWrapper.m_categoryIds`).

- Plan views (`DBViewPlan`) store the generating level in `m_genElemId` (`m_assocLevelId` can be `-1`) and cut elevations in `m_bottomClipElev`, `m_columnSymbolElev`, `m_cutPlaneElev`, `m_levelBelowElev`, and `m_topClipElev`.
- Built-in view parameters use `ParamValueSetInt` and `ParamValueSetElementId` entries: `-1011002` (detail level), `-1005163` (discipline), `-1012102` (phase), and `-1012103` (phase filter).
- `Viewer` and `Viewer3d` store crop state in `m_bIsCropOn` (older schemas) or `m_viewerFlags & 1`, annotation crop margins in `AnnotationCropOffsets.m_leftRightTopBottomOffsets`, and the camera frame in `m_boundedSpace` (`m_orig`, `m_basis`, `m_boundOffset`, `m_boundActive`).
- `Viewer3d.m_basis` aligns right with `m_horzDir`, up with `m_vertDir`, and look with `-m_viewDir`. `m_projMethodType == 1` is orthographic. `m_projMethodType == 2` is perspective, where `m_projDist` is the projection distance and `m_boundOffset[1]` spans the vertical frustum height, so the vertical field of view is `2 * atan(height / (2 * m_projDist))`.
- `ModelClipBox.m_boundedSpace` defines the active 3D section box (`m_isOn`, `m_boundActive`, `m_boundOffset`).

### 13.2 Sheets, viewports, and schedules

- Sheets are `DBViewDrafting` (or `DBViewAnonDrafting`) elements with a non-empty `m_sheetNumber`. Sheet metadata includes `m_date`, `m_drawnBy`, `m_checkedBy`, `m_designedBy`, `m_approvedBy`, `m_issueDate`, `m_bScheduled`, `m_guideGridId`, and `m_explicitlyPresentRevisionIds`. Sheet paper size comes from the bounding box of the placed title block `FamilyInstance` (category `-2000280`) whose `m_ownerDBViewId` names the sheet, transformed into sheet coordinates from its `FamilySymbol` channel-103 line geometry.
- Placed viewports are `Viewport` records whose `m_ownerDBViewId` references the sheet and whose `m_dbViewId` references the placed view. Internal viewports listed in `m_sheetViewportElemIds` are not placed views. A viewport transforms view coordinates to sheet coordinates by `m_offset + turn(m_scale * point)`, where `m_viewportOrientation` maps `0` to `0`, `1` to `-pi/2`, and `2` to `+pi/2`.
- `DBViewSchedule` combines `ScheduleSchema` (`m_categoryId`, `m_fieldIds`, `m_pFields`, `m_headerSet`, `m_filterArr`, `m_sortFieldArr`, totals and display flags) with `ScheduleData` (`m_SectionData` entry `m_index == 1`, rows in `m_tableCells`, cells in `m_arrCells`). Cell type `0` stores text, `2` marks an editable cell with no cached value, `3` is blank, and `6` stores computed text.

### 13.3 Datums, curves, and annotations

- Linear `Grid` elements define a vertical `Plane` (`m_origin`, `m_xVec`, `m_yVec`, `m_Envelope.m_corners`) whose horizontal axis gives the line segment and whose vertical axis gives the Z reach. Curved `Grid` elements define a vertical `CylSurf` (`m_center`, `m_radius`, `m_xVec`, `m_yVec`, `m_zVec`, `m_Envelope.m_corners`); `m_xVec[0] * m_yVec[1] > m_xVec[1] * m_yVec[0]` selects anticlockwise orientation.
- `CurveElem` distinguishes detail lines (`m_detail`), area/space/room separation lines, host-sketch curves (`m_data.m_oUserData`), and standalone model lines, with geometry stored on `CurveElemDriver.m_pCrv`.
- Dimensions (`LinearDimString`, `AngularDim`, `RadialDim`, `ArcLengthDim`, `SpotElevation`) store segment values in `m_ArrSegInfo` (`m_lockedValue`, `m_values[0].m_value`), text overrides on `m_values[0].m_oTextFields` (`DimSegValueTextFields`: `m_above`, `m_below`, `m_prefix`, `m_suffix`, `m_valueOverride`), and references in `m_geomRef.m_elemId`. `SpotElevation` classifies mode via `SpotElevationState`, `SpotCoordinateState`, or `SpotSlopeState`.
- Tags (`IndependentTag`, `RoomTag`, `KeynoteTag`, `BeamSystemTag`, `ElectricalCircuitTag`, `TagNote`) store target ids in `m_taggedRoomElemId.m_linkInstOrHostId`, `m_taggedElementId.m_linkInstOrHostId`, `m_taggedLocalElemId`, or `m_taggedReferences`, and head placement in `TagOrientationCell.{m_headLocation, m_rotationAngle}`. `KeynoteTag` stores displayed text in `m_keynoteText`.
- `TextNote` stores plain fragments in `m_arrTextFragments` and/or RTF bytes in `RtfData.m_arrRtfStream` (encoded as a byte array, including font table `\f0` and half-point size `\fsN`). `TagNote` can also store RTF bytes in `RtfData.m_arrRtfStream`. `Text3dElem` stores model text, font, height, bold/italic flags, origin, and plane frame in `m_textOutline`.

### 13.4 Imports, images, point clouds, and decals

- `ImportInstance` holds placement in `InstanceInfo.{m_symbolId, m_Trf}`. `MasterImportSymbol` stores `ImportFileData` (`m_fullName`, `m_fileNameOnly`, `m_fileType`, `m_loadedStatus`, `m_bIsRelative`), and `SlaveImportSymbol` points to its master through the shadowed field `SlaveImportSymbol::m_masterSymbolId`.
- `ImageInstance` references `ImageInfoScaled` (`m_symbolId`, `m_Trf`, `m_baseVec`, `m_upVec`, `m_dWidthScale`, `m_dHeightScale`). `ImageSymbol` points through `m_idImageHolder` to `ImageHolder`, which embeds compressed raster bytes in `ARasterImage.m_compressedImage`. External paths may appear in `ExternalResourceReferenceCell.m_externalResourceReferences[*].second.m_displayPath`.
- `PointCloudType` stores scan metadata and path in `m_oPCInfo`, and `DecalType` stores image path data in `m_DSD.m_sFileName`.
