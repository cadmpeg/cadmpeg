# SolidWorks eDrawings package: Open Items

This document lists the parts of the eDrawings `.eprt`, `.easm`, and `.edrw` formats that we do not know. The specification `edrawings.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and tag values are technical names.

## 1. Container and wrapper

### EDR-01. Wrapper record meaning

**Question.** What do the `u32` bits of the `I` record (including `0x8000` in `0x8004`) and non-zero values of the `B` precision byte or flag byte mean? Which other wrapper tags occur?

**Known.** `edrawings.md` §2.1 gives the layout. The `I` record carries `0`, `4`, or `0x8004` (`32772`). Stream version `20.90` prepends a zero precision byte before the flag byte of `B`. The reader accepts `I`, `B`, `b`, and `Z` in any order before `Z`.

**Need.** We must know whether another `I` value, a non-zero precision byte, or another wrapper tag changes how we read the model stream.

### EDR-02. Bounds frame and unit label

**Question.** In which frame are the bounds of the `B` record stored when a model stream holds transformed assemblies, multiple drawing views, or an exchange-writer unit?

**Known.** Standard writers store model coordinates and `massprops` in metres; exchange-based writers store the authored unit and declare it in `model_units=` (`edrawings.md` §3.8). The six values of `B` flag `0` form a min/max box matching the coordinate unit of the model stream vertices.

**Need.** We must confirm whether the bounds lie in the world frame for transformed assemblies across all writers and compare them directly with decoded geometry.

### EDR-03. Records with unknown meaning
**Question.** What do these fields mean: the shell flag bits `0x02` and `0x04`, shell attribute `28` (`f32` tuples of width `2` and `5` in `20.90` shells), visibility mask bit `26` (`0x04000000`), the flag byte of the `&` record, the symbol codes of `@`, and the fields inside the application-data header block, the camera, and the texture matrix?

**Known.** `edrawings.md` §3.3 and §3.6.1 frame every listed record. Shell attribute `28` matches attribute `27` (a width byte followed by `vertex_count * width` little-endian `f32` values), and visibility bit `26` carries no additional operand byte. The colour mask of `~`, the `i32` priority of `0`, the `0xff` named-pattern flag of `-`, `0x0d`, and `@`, the orthographic camera fields (`projection == 0`: position, target, up, field width, field height) and view projection bits of `}`, and the `0xbe` application-data envelope framing are settled. The decoder checks record lengths and ignores unused values; non-zero camera projection bits remain unprojected.

**Need.** We must know whether an unobserved flag value, attribute `28`, or visibility bit `26` changes how we read the geometry, appearance, visibility, or placement.

### EDR-04. Other stream versions

**Question.** Which stream versions other than `18.00`, `19.00`, `19.10`, and `20.90` occur, and do they change the wrapper or the model stream?

**Known.** `edrawings.md` §2.2 maps `18.00`, `19.00`, `19.10`, and `20.90` to admitted dialects. The record walker uses the `(major, minor)` pair of every stream (version `20.90` inserts a zero precision byte after selected opcodes, §3.1). Versions `7.00`, `8.05`, `10.02`, `12.00`, `12.15`, `13.05`, `14.50`, `16.10`, `17.85`, `21.00`, and `21.15` have not been verified here and remain on `edrawings:unknown`, reported as `edrawings/source.dialect-unverified`.

**Need.** We must verify representative streams of each remaining version before adding dialect rows and record rules for them.

### EDR-05. Tail byte

**Question.** What does the zero byte after the zlib stream mean, and can the tail be longer?

**Known.** `edrawings.md` §2.3 gives the tail rule. Both samples hold one zero byte after the stream, and the zlib header is `78 da`. The inflated length is 282452 bytes (member size 87723) for the assembly sample and 122379 bytes (member size 46485) for the part sample.

**Need.** We must know whether the tail carries data that the codec must transfer.

### EDR-06. Auxiliary members

**Question.** What are the child elements of `CustomProperties` and `ConfigSpecificProperties` in `FileProperties.xml`, and how does `scene.xml` lighting relate to the model stream?

**Known.** `edrawings.md` §1.2 documents the verified layouts of `OLE`, `scene.xml`, `materials.xml`, `attachments.xml`, `Attachments.zip`, `AttachmentPreviews`, `*.markup`, and the outer elements of `FileProperties.xml` (`FileProperties`, `Entity`, empty `CustomProperties`, and empty `ConfigSpecificProperties`). Section 3.11 gives the `materials.xml` fields that the codec reads. The `OLE` member holds a little-endian `u32` equal to `(year - 2007) * 1000` followed by eight zero bytes.

**Need.** Save a part or assembly with populated custom and configuration-specific properties to establish the entry child elements of `FileProperties.xml`, and verify how `scene.xml` lighting maps onto the model stream.

## 2. Model stream
### EDR-08. Exact geometry and annotations
**Question.** Does any file carry exact surfaces, curves, edges, 2D drawing content, or annotations in the model stream?

**Known.** The model bodies hold display meshes only. The decoder rebuilds planar faces and reports `edrawings/geometry.reconstructed-from-mesh`. Geometry and image records inside reopened segments are framed and reported as `edrawings/annotation.not-transferred`.

**Need.** We must transfer exact geometry when a file holds it. Surface fitting on the meshes is a different work item.

### EDR-10. Writer-specific unit and option keys
**Question.** Do any exchange-based writers other than `HoopsExchange` store lengths in a unit other than metres without emitting `model_units=`?

**Known.** `edrawings.md` §3.11 applies one uniform rule set to every stream version and writer without version switches. Exchange streams starting with `HoopsExchange` or carrying `hefiletype=` charge `edrawings/structure.units-assumed` when `model_units=` is absent or invalid.

**Need.** We must verify whether other writers require unit-assumption checks.

### EDR-11. Header opaque fields and unverified revisions

**Question.** What do the opaque byte blocks and 48-byte tail of the `[` `0xBE` header block hold, why does its declared length differ from the payload bytes, and what tail layout do revisions below `44` use?

**Known.** `edrawings.md` §3.4 gives the verified field layout for revisions `44` and later, whose end follows directly from the fields and the closing `]`. Revisions below `44` (such as `17`, `22`, and `26`) have no verified sample here and fall back to the general bracket rule while keeping writer release, build string, and revision.

**Need.** Save files from writers that emit revisions below `44` or inspect the opaque header fields to settle their exact layouts.

### EDR-14. Visibility inheritance
**Question.** Does a part below a sub-assembly with `vis=off` stay hidden when a state lists the part with `vis=on`? Does a sub-assembly with `vis=on` show a part with `defaultvisibility=off` that no state lists?

**Known.** The decoder reads the visibility of a part in this order: the listing of the part in the applied state (the `current=` state, else the `default=` state) decides; if the state does not list the part, `defaultvisibility=off` hides it; otherwise the nearest listed ancestor decides, and a state that lists a sub-assembly with `vis=off` hides its unlisted parts; a part below no listed ancestor and without the option is not hidden. A sub-assembly shows only its own listing. The decoder reports a value from `defaultvisibility`, from a hidden listed ancestor (`vis=off`), and a listing that a listed ancestor with the other value contests, as `edrawings/structure.visibility-inferred`; an unlisted part without `defaultvisibility=off` below a visible listed ancestor (`vis=on`) is visible under both readings and is not charged. The observed file has no case that separates the remaining readings.

**Need.** We must show the visibility of every part as the source application shows it.

### EDR-15. Text object long length
**Question.** Does a text record (`x`) with the `0xfe` 16-bit length form occur in older stream versions?

**Known.** `edrawings.md` §3.6 gives the settled face-list width rule (8-, 16-, and 32-bit widths) and §3.3 frames the `0xfe` 16-bit length form of `x` text records.

**Need.** Save a file with a text object longer than 253 bytes in an `18.00` stream, and inspect the length prefix bytes of the `x` record.

### EDR-18. Non-drawing annotation semantics
**Question.** How do the primitive and image records inside reopened segments outside drawing sheets map to 3D annotations?

**Known.** `edrawings.md` §3.12 decodes `0x10` poly-polylines and other 2D primitives inside drawing sheet `view<M>` and `borderview<M>` subtrees into CADIR drawing curves and texts. `edrawings.md` §3.9.2 decodes reopened `l`, `L`, `G`, `0x10`, and `C` strokes and `X` markers attached to a `layer*` segment inside `dim_annot` or an active configuration's `view*/2dmodel` subtree, and `a_perim` slots inside referenced library bodies transformed by each active placement, into model-space `Polyline` and `Circle` curves and `Point` records referenced from the matching `PresentationLayer` (and, for curves inside `dim_annot`, `Presentation.curves`). Other geometry and image records in reopened segments outside drawing sheets remain reported as `edrawings/annotation.not-transferred`.

**Need.** We must define the mapping for 3D annotations and markups outside drawing sheets.

### EDR-19. Bodies that stay sheets
**Question.** Which sheet bodies of a stream are surface bodies of the source, and which are solids whose display mesh is incomplete?

**Known.** Every object of the stream belongs to a library body, so the decoder loses no shell. A library body is one body of the source: in a stream whose source also exists as an exchange file with a surface model, the open shells of the model and the sheet bodies correspond one to one, and the faces and the open edges have the same counts. Seen: sheet bodies that hold one face; two sheet bodies of one part whose boundary circles have the same centre and radius (the halves of a lens); flat pads of two coincident faces without thickness; bodies whose display mesh lacks one planar face (the boundary is one planar circle and no other body of the part closes it); one body whose triangulation has long fans of triangles with collinear vertices that the repair joins into more than two triangles at an edge. The decoder keeps every one of them a sheet. Display meshes of bodies that measure a few tens of micrometres have edges shorter than the weld distance of 1 micrometre; the first build welds them into degenerate triangles, and only the second build of a body that is not a solid uses a finer weld.

**Need.** We must know whether the source of a body with a missing planar face has the face. We must know whether a viewer joins the sheet bodies of one part that share their boundary. We must know a rule that keeps the geometry of micrometre-sized bodies without a separate weld per body.

### EDR-20. Unmapped node `showbits0` user option

**Question.** What does the `showbits0` user-option field of an instance node control?

**Known.** `edrawings.md` §3.9 gives the occurrence-name precedence including `mbd_comp_name` (last `/`-separated component before `@`) and `display name=`. `componentdescription`, `componentreference`, `refconfigname`, `mbd_comp_name`, `fulldescriptionname`, `display name`, `hx3d_type`, `__step/productname`, `__step/productid`, and `defaultdisplaymode` user options, together with `reference/configname` (`refconfigname`), `fulldescriptionname`, and `componentdescription` text slots, are emitted as `SourceAttribute` records, and `axislineseg` binds hole markers to their occurrence. `defaultcolor` and `defaulttransmission` are applied in appearance resolution (§3.11). The decoder does not apply `showbits0`.

**Need.** Save an assembly with a changed `showbits0` setting and compare the node user-option records.

### EDR-21. Unobserved surface mesh encodings

**Question.** Which eDrawings writers or versions emit quantized shell points, connectivity-compressed shell streams, signed face lists (fans or holes), polygons with more than three corners, or vertex normal compression schemes other than raw `f32` triples (scheme 0) and quantized polar `(theta, phi)` pairs (scheme 7)?

**Known.** `edrawings.md` §3.6 defines raw `f32` points, unsigned 8-, 16-, and 32-bit triangle-strip face lists, raw `f32` normals (scheme 0), and quantized polar normals (scheme 7). The decoder refuses quantized points and connectivity streams with `record.undecoded` errors that name the form. When a shell has an unsupported normal encoding or a malformed normal array, the decoder keeps its points and triangles, discards stored normals for the body, and reports a loss.

**Need.** Save a part or assembly with a writer that emits one of those encodings, and inspect the shell header flags, point compression fields, face-list encoding, and normal attribute header.

### EDR-22. Drawing sheet `fit width`/`fit height` swap and sheet scale
**Question.** Do all writers store sheet X width in `fit height` and sheet Y height in `fit width`, and where is a sheet-level scale stored when present?

**Known.** `edrawings.md` §3.12 swaps `fit height` (width) and `fit width` (height) and charges `edrawings/drawings.sheet-size-assumed` because the option names state the opposite axes and no stream field confirms the order. No sheet-level scale option appears; view scale comes from each view's `2dmodel` matrix.

**Need.** Save sheets with unequal width and height in landscape and portrait orientation to confirm which option stores the X width and which stores the Y height, and check whether any writer records a sheet-level scale option.

### EDR-23. Drawing text alignment byte `0xa5` and font `size_units = 6`
**Question.** Does alignment byte `0xa5` always mean left-baseline, and is font `size_units = 6` always sheet metres even when a view has a non-unit scale?

**Known.** `edrawings.md` §3.12 maps `0xa5` to left-baseline and treats `size_units = 0` and `6` as object-space metres scaled to sheet millimetres.

**Need.** Verify `0xa5`, `0xa9`, and `size_units = 6` on authored rotated and multi-scale drawing sheets across writers.

### EDR-24. Conjugate-axis ellipses and trimmed NURBS curves in drawings
**Question.** Do drawing streams store non-orthogonal conjugate axes in `E`/`e` or parameter sub-ranges (`options & 0x0c`) in `N`?

**Known.** `edrawings.md` §3.12 decodes orthogonal ellipses and untrimmed polynomial/rational `N` curves and drops conjugate-axis ellipses and trimmed NURBS curves with `edrawings/drawings.item-dropped`.

**Need.** Save drawings with rotated/sheared ellipses and trimmed splines to verify the exact conversion rules.

### EDR-25. Per-view shaded texture pixel payload
**Question.** Where are the pixel bytes referenced by `textures/perview/view<M>` placeholder grids and `viewtexture*` names stored?

**Known.** The placeholder segments hold a 2x2 raw `Grid` and a `Texture` referencing a `viewtexture*` name with no corresponding image record in the model stream or archive members; the decoder charges `edrawings/drawings.bitmap-missing`.

**Need.** Determine whether a package variant embeds those bitmaps in another member or generates them only in the viewer.

### EDR-26. Drawing curve style fields and non-rectangular clips
**Question.** How should CADIR drawings carry curve colour, weight, pattern, layer, and non-rectangular clip contours without loss codes?

**Known.** `edrawings.md` §3.12 stores curve styles in `edrawings.curve_style` source attributes (charging `edrawings/drawings.style-dropped`) and approximates non-rectangular `O` clips with bounding boxes (charging `edrawings/drawings.clip-approximated`).

**Need.** Decide whether to add typed style fields and polygon clip contours to CADIR drawings.

### EDR-27. Derived view kind from hyperlink labels
**Question.** Does any stream field state whether a `viewlink=` target represents a section view or a detail view without reading English label text?

**Known.** The `viewlink=` option states the target view link itself. The decoder infers `ViewDerivation::Section` or `ViewDerivation::Detail` from label text (`SECTION` or `DETAIL`) and charges `edrawings/drawings.derivation-assumed`.

**Need.** Save drawings with section views and detail views in non-English locales and compare view options and hyperlink segments for a language-independent kind code.

### EDR-28. Annotation dimension categories and face bindings

**Question.** What exact annotation classes do the numeric `annotdimcategory` codes (`1`, `2`, `4`) represent, and how does `faceids` map to `swfaceid` shell attributes after coplanar face merging?

**Known.** `dim_annot` child segments store `annotdimcategory=1:` and `annotdimcategory=2:` with `entitytype=0:` on `dim<N>` segments, and `annotdimcategory=4:0:` with `entitytype=0:5:` on `annot<N>` segments, alongside `faceids` and `edgeendpts`. The decoder classifies single-line dimension text only on `dim<N>` segments with `entitytype=0:` and `annotdimcategory=1:` or `2:`, stores metadata under `edrawings:` keys in `native_options` and `source_settings`, and targets the owning product definition.

**Need.** Save parts with one linear dimension, one reference dimension, one radial dimension, one angular dimension, one surface finish symbol, one datum, one geometric tolerance, and one note attached to a planar face, one change per save. Compare `annotdimcategory`, `entitytype`, `faceids`, and the matching `swfaceid` shell attributes.

### EDR-29. Narrow user-option code page

**Question.** Which Windows code page encodes non-ASCII bytes in narrow `U` user-option records such as `massprops` `material=`?

**Known.** `U` carries no code-page marker. Narrow `U` records contain non-ASCII bytes from Western European and East Asian locales; `0x16` carries UTF-16LE. The decoder assumes Latin-1 for narrow `U` and charges `edrawings/property.encoding-assumed` when a byte is `0x80` or above.

**Need.** Save the same part with a non-ASCII material name under two distinct system locales and compare the `U` record bytes and the header metadata for any locale indicator.

### EDR-30. Parent-node modelling matrices

**Question.** When a sub-assembly node carries a modelling matrix `%` and a child `part` segment also carries a matrix `%`, is the child matrix absolute in the assembly or local to the parent?

**Known.** `edrawings.md` §3.8 composes a matrix on a node segment with a matrix on its own `part` child in row-vector order (`p' = (p * M_part) * M_node`) and keeps a matrix on a sub-assembly node as the transform of the sub-assembly occurrence with `edrawings/structure.subassembly-placement-assumed`.

**Need.** Save an assembly whose sub-assembly segment carries a non-identity matrix `%` while its child `assempart/part` segments also carry matrices, and compare the stored `B` bounds and rendered view against both composed and absolute placement.
