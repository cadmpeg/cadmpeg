<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Revit open items

### RV-01. `Global/*` non-payload stream prefixes and opaque tails

**Question.** What exact semantics govern the 8-byte prefix before the gzip member, the opaque bytes after the terminal gzip trailer in `Global/*` streams, and the trailing status words of `Global/PartitionTable` entries?

**Known.** After stripping the 353-byte page interstitials that follow every 64,896 payload bytes, every gzip member in `Formats/Latest`, `Global/*`, and `Partitions/*` verifies against its RFC 1952 CRC-32 and `ISIZE` trailer. The internal schemas and binary layouts of `Formats/Latest`, `Global/History` (including four project GUID copies and episode terminators), `Global/ElemTable` (including graveyard records and `m_pSource` tokens), `Global/PartitionTable` (workset GUID and name entries), `Global/DocumentIncrementTable`, `Global/Latest` (`ESSchemaStorage`), and `Global/ContentDocuments` (`ContentMarker` entries) are specified in `rvt.md` §6.

**Need.** Save minimal Revit project files across workshared and non-workshared states and diff the 8-byte prefix, opaque trailing bytes, and `Global/PartitionTable` status words.

### RV-02. Element record class semantics and geometry payloads

**Question.** What exact field semantics govern building element classes, family form classes, saved B-rep/mesh geometry payloads, view/annotation records, and parameter records across releases?

**Known.** Partition segment framing (`header = 4, 5, 6, 7, 8, 9`), dual-length record wrappers, 32-bit vs 64-bit element ids, embedded family `ContentKey` blocks, and schema-driven object graph decoding are specified in `rvt.md` §6.

**Need.** Compare decoded element graphs for each domain class against Revit IFC exports across releases 2008 through 2027.

### RV-03. `BasicFileInfo` binary layouts outside versions `1`, `2`, `3`, `6`, `9`, `10`, `13`, and `14`

**Question.** What exact binary field sequences precede the `\r\n` separator in `BasicFileInfo` record versions `4`, `5`, `7`, `8`, `11`, `12`, and versions above `14`?

**Known.** Record versions `1`, `2`, `3`, `6`, `9`, `10`, `13`, and `14` share a common binary prefix through `last save path` (with versions `1`, `2`, `3`, `6`, `9`, and `10` combining release and build in one string and versions `13` and `14` splitting `Format` and `Build`). Versions `1` and `2` end after `last save path`; version `3` adds `Open Workset Default`; version `6` adds the LT/spark flag, `Central Model Identity`, and `locale`; version `9` adds local-save, reload, document GUID, and document increment fields; version `10` adds `Model Identity`; version `13` adds `IsSingleUserCloudModel` and `Author`; version `14` adds `ClientAppName`. Every version appends a `\r\n` separator and a UTF-16LE `Key: Value` text section.

**Need.** Save minimal Revit files across release generations spanning versions `4`–`5`, `7`–`8`, `11`–`12`, and `15+`, and compare the binary prefix byte-for-byte against the UTF-16LE text section.

### RV-04. `0x05221962` archive header trailing constants and `DocumentStorageIndexImpl` fields

**Question.** What exact semantics govern the prefix byte slice, the 66-byte primitive-size table trailer in archive versions through `0x1b`, the secondary `u32` word after the closing `0x05221962` magic, and the remaining `DocumentStorageIndexImpl` fields in `Contents`?

**Known.** `Contents` and `RevitPreview4.0` share the `0x05221962` archive header documented in `rvt.md` §5, including archive versions `0x16` through `0x1f` (compact versions `0x1c` and `0x1f` omit the primitive-size table). In `RevitPreview4.0`, the PNG stream is followed by `m_width` and `m_height` (8 bytes on older saves) or `m_dpiX`, `m_dpiY`, `m_widthInFeet`, `m_heightInFeet`, `m_width`, and `m_height` (40 bytes on newer saves). In `Contents`, the embedded gzip member inflates to `DocumentStorageIndexImpl`.

**Need.** Save identical project files with different active 3D preview views, DPI settings, and worksharing central paths, and compare the archive header words and `DocumentStorageIndexImpl` records.

### RV-05. Unverified surface and curve carrier subclasses

**Question.** What exact parameter conventions and edge cases do `OffsetSurf`, `TempImportNurbsSurf`, and `GOffsetCurve` (Revit 2021+) carry inside saved channel-103 element graphs?

**Known.** All nine `Surface` subclasses (`Plane`, `CylSurf`, `ConeSurf`, `SurfRev`, `RuledSurf`, `HermiteSurf`, `OffsetSurf`, `SharedSurface`, `TempImportNurbsSurf`) and seven `GCurve` subclasses (`GLine`, `GArc`, `GEllipse`, `GHermiteSpline`, `GNurbSpline`, `GCylindricalHelix`, `GOffsetCurve`) appear in `Formats/Latest`. `Plane`, `CylSurf`, `ConeSurf`, `SurfRev`, `RuledSurf`, `HermiteSurf`, `GLine`, `GArc`, `GEllipse`, `GHermiteSpline`, `GNurbSpline`, and `GCylindricalHelix` are verified against shared-edge UV agreement and converted to exact CADIR carriers. `SharedSurface` delegates through `m_pGeom`.

**Need.** Construct minimal Revit families containing an offset surface, a temporary imported NURBS surface, and a 3D offset curve, then verify parameter evaluation against adjacent face edges.

### RV-06. Extended `FacetedTopology*` variants and `m_polyMeshFlags`

**Question.** How do `FacetedTopology1` through `FacetedTopology45` (including UV-storage and `t` variants introduced in Revit 2022) encode normals, edge visibility flags, and non-triangular facets, and what do `GPolyMesh.m_polyMeshFlags` bits signify?

**Known.** `FacetedTopology0` with `m_normalsFlag == 0` stores per-vertex normals in `m_normalsArr` alongside `m_pointsArr` and `m_facetsArr`, and `m_polyMeshFlags` values `0` and `2` occur on `SiteSurface` meshes.

**Need.** Save minimal Revit files containing imported meshes with flat shading, smooth shading, quads, edge visibility flags, and textured UVs, then compare the serialized `FacetedTopology*` fields against exported mesh geometry.

### RV-07. Exact bit labels of `m_famElemVisibility.m_flags`

**Question.** Which individual bits of `m_famElemVisibility.m_flags` correspond to coarse, medium, and fine detail levels, plan/RCP, front/back, left/right, and 3D view-direction visibility?

**Known.** Values span `0x403e` through `0xe076`. Bits `13..=15` (`0x2000`, `0x4000`, `0x8000`) and bits `1..=5` (`0x0002..=0x0020`) vary across forms, and bit `6` (`0x0040`) is occasionally set (`0xe076`).

**Need.** Save a family with one extrusion toggled through each single checkbox in the Family Element Visibility Settings dialog and diff `m_famElemVisibility.m_flags`.

### RV-08. Partial revolution turn sense when `m_bOldAxis` is `false`

**Question.** When `RevolutionCurveData.m_bOldAxis` is `false` on a partial revolution, does the turn direction use `cross(axis, radial)` or depend on `m_flip` and `SketchPlane.m_flipZ`?

**Known.** Partial revolutions with saved geometry use `m_bOldAxis = true` and agree with `cross(radial, axis)`.

**Need.** Save a minimal family containing a 90-degree revolution created under current Revit defaults (`m_bOldAxis = false`) and compare the saved solid bounds against both turn senses.

### RV-09. External `size_lookup` tables and additional formula opcodes

**Question.** How are CSV lookup tables referenced by `FunctionExpression` opcode `21` (`size_lookup`) resolved, and what are the meanings of function opcodes outside `1`, `2`, `3`, `9`, `10`, `12`, `13`, `14`, and `21`?

**Known.** Binary opcodes `1`–`8`, unary opcode `1`, and function opcodes `1`, `2`, `3`, `9`, `10`, `12`, `13`, and `14` match cached `FamilyParams` slot values. `CalculatedParameterExpression` and `size_lookup` have no neutral expression translation and remain source text.

**Need.** Save a family embedding a minimal lookup table and test each remaining Revit formula function (`asin`, `acos`, `atan`, `exp`, `log`, `or`, `round`, `roundup`, `rounddown`, `pi`).

### RV-10. Blend vertex connections, swept blend offsets, and segmented sweeps

**Question.** How do `VtxConnections.m_vtxPairSet` entries index vertices on `BlendElem` and `SweptBlendElem`, how do `m_angle`/`m_xOffset`/`m_yOffset`/`m_flippedX` transform sweep profiles relative to `ProfileRefPlane`, and how does `SweepElem.m_isTrajSegmented` alter the generated body?

**Known.** These fields parse cleanly on `BlendElem`, `SweptBlendElem`, and `SweepElem` records, but exact body construction is only performed for unrotated, unflipped straight sweeps and extrusions/revolutions.

**Need.** Save minimal families toggling each vertex connection, profile rotation/offset/flip, and trajectory segmentation flag, then diff the saved geometry against the parsed fields.

### RV-11. Free forms, arrays, model text, splines, and type catalogues

**Question.** How do `FreeFormElement`, `LinearArray`, `RadialArray`, conceptual mass `Form` elements, `Text3dElem` glyph geometry, `GHermiteSpline`/`GNurbSpline` profile curves, and sidecar `.txt` type catalogues encode parametric definitions and parameter bindings?

**Known.** The decoder parses `RadialArray` (`m_labelId`, `m_origIds`, `m_copyIdArrs`) and `Text3dElem` depth/text strings and emits `GNurbSpline` spatial curves, but `FreeFormElement`, `LinearArray`, conceptual mass `Form`, and sidecar `.txt` catalogues remain unverified against minimal authored examples.

**Need.** Save minimal families containing one free form, one labeled linear array, one conceptual mass form, one `Text3dElem`, one spline profile, and one `.rfa` paired with a `.txt` type catalogue.

### RV-12. `Global/PartitionTable` workset default visibility flags

**Question.** Which bit or word in the 20-byte trailing per-entry block of `Global/PartitionTable` encodes whether a workset is open or visible by default?

**Known.** Current releases serialize a 10-byte table header (`u32` tag, `u16` zero, `u32` entry count) followed by entries holding a 16-byte GUID, `u32` ID, 16 bytes of metadata, one flag byte, a `u32` UTF-16LE character count, the workset name, and 20 trailing bytes (`5 x u32`). Workset layers currently leave `visible` unset (`None`).

**Need.** Save two workshared project files that differ only in toggling one workset's default visibility and diff the trailing 20-byte block in `Global/PartitionTable`.

### RV-13. Array regeneration, divided parts, and adaptive components

**Question.** How should `Pattern`, `RadialArray`, `PartMaker`/`DPart` geometry cuts, and adaptive component constraint solving (`AdaptiveOwnerFamCell`, `PointElement`) translate into parametric CADIR design records?

**Known.** Array records (`m_num`, `m_origIds`, `m_copyIdArrs`, `m_rotationAngles`), part division links (`PartMaker.m_dividedElementIds[].m_linkInstOrHostId`, `DPart` original metadata and `m_excluded`), and adaptive flags (`FamilySurrogate.m_bIsAdaptive`, `AdaptivePointElementData`) are extracted as structure attributes and loss notes.

**Need.** Save minimal project files exercising linear arrays, radial arrays, wall part divisions with gap/cut sketches, and a multi-point adaptive component placed on curved geometry.

### RV-14. Pre-2016 and non-zero coordinate edge cases

**Question.** Do `BasePoint`, `GeoLocation`, `AssemblyInstance`, and mirrored `FamilyInstance` records change field encoding across older releases or when shared coordinates and reflections are non-trivial?

**Known.** Schema definitions for `InsertableInst`, `InstanceInfo`, `Level`, `DatumPlane`, `RvtLinkInstance`, `GeoLocation`, `DesignOptionSet`, `DesignOption`, `ElementGroup`, `ElementGroupType`, `AssemblyType`, `AssemblyTracker`, `AllProjectPhases`, `ProjectPhase`, `PartMaker`, and `RadialArray` match across recent releases. `BasePoint.m_oGPoint` moved to `CoordinateElemBase` in newer schemas, and `AssemblyInstance` gained `m_precastAssemblyFrozen`.

**Need.** Save minimal files with non-zero project base point, non-zero survey point, rotated true north, mirrored family instances, and `AssemblyInstance` elements across older and newer releases, then compare against Revit IFC exports.

### RV-15. Unverified building element instance layouts

**Question.** Do `FaceWall`, `StairsLanding`, and `CableTray` instances carry additional fields or geometry storage conventions beyond their schema declarations?

**Known.** Schemas for these classes are stable across releases `2015` through `2027` aside from `CableTray` adding `m_calculatedSize` in `2016` and `m_oDesignPropManager` in `2023`. Type definitions (`StairsLandingType`, `RbsCableTrayType`) are decoded.

**Need.** Construct minimal Revit project files containing one instance of each class with known dimensions and host links, export companion IFC files, and verify each decoded field and geometry representation against the exports.

### RV-16. Wall `m_wallKeyRef` location line modes and curved/joined wall geometry

**Question.** Which integer codes of `VWall.m_wallKeyRef` map to each Revit location line setting (wall centerline, core centerline, finish face exterior/interior, core face exterior/interior), and how do `WallSweep` / `ExtrusionGStep` edited wall profiles store their profile curves?

**Known.** Value `0` corresponds to wall centerline and agrees with IFC wall axis placement for straight unjoined walls; `m_wallKeyRef` is emitted as `rvt.wall.location_line`. Straight unjoined vertical walls without cuts or offsets can be reconstructed deterministically as closed six-face prisms; joined, curved, cut, or offset walls require saved solid geometry.

**Need.** Save minimal Revit project files containing one straight wall for each location line option, one arc wall, one edited-profile wall, and one wall sweep/reveal, and verify the integer codes and profile curve storage against IFC exports.

### RV-17. Positional `AUnits.m_formatOptionsArr` spec mapping prior to Revit 2021

**Question.** Which exact spec `ForgeTypeId` corresponds to each index in `AUnits.m_formatOptionsArr`, and what is the complete enum mapping of `FormatOptions.m_displayUnits` and `m_unitSymbol` across releases through 2020?

**Known.** Releases through 2020 store `AUnits.m_formatOptionsArr` as an array of `FormatOptions` pointers with integer `m_displayUnits` and `m_unitSymbol` values and no spec key.

**Need.** Save one minimal metric project and one minimal imperial project in Revit 2019 or 2020, change one display unit per save, upgrade copies to Revit 2021+, and diff `m_formatOptionsArr` against `m_formatOptionsMap`.

### RV-18. Global parameter formulas and remaining `m_oExpression` opcodes

**Question.** Do `ParamElemGlobal` expressions share the exact opcode table decoded from `FamilyParams.m_params` (see `RV-09`), and which additional function/operator opcodes appear outside basic arithmetic and conditionals?

**Known.** `FamilyParams.m_params` entries decode binary, unary, conditional, and common function opcodes from `m_oExpression` (verified against cached values; unsupported opcodes fall back to verbatim source text). `ParamElemGlobal` exposes the same `m_oExpression` field pointer, null when no formula is authored.

**Need.** Save a minimal project file containing global parameters with arithmetic, unit-conversion, and conditional formulas, then confirm the expression graph layout matches `RV-09`.

### RV-19. Wood and non-metal structural `PropertySetElement` fallback values

**Question.** Which `m_propertySetType = 1` wood-strength and concrete-tensile fields represent uninitialized defaults rather than explicitly authored values when `StructuralAssetClass` (`-1150464`) is not Wood (`5`) or Concrete (`4`)?

**Known.** Metal (`-1150464 = 3`) stores authored minimum yield stress in `-1140318` and minimum tensile strength in `-1140319`; Concrete (`-1150464 = 4`) stores authored compressive strength in `-1140314`. Fields `-1140414`, `-1140410`, and `-1140321` hold shared fallback values on non-wood classes alongside wood-grade defaults.

**Need.** Save a minimal project assigning distinct custom wood and concrete structural assets and diff `m_paramSet` values before and after editing each strength field.

### RV-20. Sketch loops for `FilledRegion`, `RevisionCloud`, and `Matchline`

**Question.** Which curve element records and loop-order flags encode closed boundaries for `FilledRegion`, `RevisionCloud`, and `Matchline` elements across releases?

**Known.** Each element stores `m_ownerDBViewId` and `m_sketchId` (plus `m_attrId` for `FilledRegion` and `RevisionCloud`, and `m_projRevId` for `RevisionCloud`).

**Need.** Cross-reference `m_sketchId` against decoded `VarSketch` and `CurveElem` graphs on minimal files containing one filled region, one revision cloud, and one matchline.

### RV-21. Embedded vector geometry inside `ImportInstance`

**Question.** Where are the 2D/3D vector curves, layers, and transforms stored for imported DWG/DXF drawings inside `ImportInstance` and `MasterImportSymbol`?

**Known.** Placement and file metadata live in `InstanceInfo` and `ImportFileData` (with `SlaveImportSymbol::m_masterSymbolId` linking to the master symbol).

**Need.** Inspect a minimal file containing one imported 2D DXF line/arc drawing and check whether geometry lives in `GElement` geometry steps or child symbol records.

### RV-22. Perspective `Viewer3d` camera angle and far clip semantics

**Question.** Does Revit store an explicit aspect ratio or sensor dimension separately from `m_boundOffset` and `m_projDist`, and are `m_boundOffset[2]` values always far/near clip distances when `m_boundActive[2]` is false?

**Known.** Perspective cameras (`m_projMethodType == 2`) store `m_projDist` and symmetric X/Y `m_boundOffset` values whose ratio matches 16:9 and whose vertical angle `2 * atan(height / (2 * m_projDist))` matches standard Revit camera framing.

**Need.** Save minimal project files with two perspective 3D views using known focal lengths and crop box sizes, then compare `m_boundOffset` and `m_projDist`.

### RV-23. Unconditional vs Coarse-level solid geometry on duct transition families

**Question.** On rectangular duct transition family symbols, when a conditional `GFilter` branch guarded by `GConditionInt(m_param = 3, value = 1)` (Coarse) carries full-height solids while an unconditional sibling `GFilter` branch carries a half-height solid, which branch represents the rendered Fine-level geometry?

**Known.** Across other element families, unconditional `GFilter` branches hold the Fine-level solid while conditional branches exclude Fine or Medium detail levels, so the decoder keeps `DETAIL_LEVEL_FINE = 3` and retains unconditional branches. On rectangular duct transitions, the Coarse branch holds three solids spanning the full transition height while the unconditional branch holds one half-height solid; IFC export confirms the full-height envelope.

**Need.** Save a minimal project file containing one rectangular duct transition at Coarse, Medium, and Fine detail levels, export companion IFCs for each level, and compare the serialized `GFilter` conditions and `ginfo` flags against the exported solids.
