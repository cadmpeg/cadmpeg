# SolidWorks eDrawings package: Open Items

This document lists the parts of the eDrawings `.eprt` and `.easm` formats that we do not know. The specification `edrawings.md` gives the parts that we know.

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

**Question.** In which frame are the bounds of the `B` record stored, and where is the unit stated when a stream uses document units instead of metres?

**Known.** The six values of `B` flag `0` form a min/max box matching the coordinate unit of the model stream vertices: metres in `SWeModels` streams, and unscaled document units (mm, m, or inches) in add-in streams that write coordinates in those units.

**Need.** We must confirm whether the bounds lie in the world frame for transformed assemblies and whether another member states the unit scale.

### EDR-03. Records with unknown meaning
**Question.** What do these fields mean: the shell flag bits `0x02` and `0x04`, shell attribute `28` (`f32` tuples of width `2` and `5` in `20.90` shells), visibility mask bit `26` (`0x04000000`), the flag byte of the `&` record, the symbol codes of `@`, and the fields inside the application-data header block, the camera, and the texture matrix?

**Known.** `edrawings.md` §3.3 and §3.6.1 frame every listed record. Shell attribute `28` matches attribute `27` (a width byte followed by `vertex_count * width` little-endian `f32` values), and visibility bit `26` carries no additional operand byte. The colour mask of `~`, the `i32` priority of `0`, the `0xff` named-pattern flag of `-`, `0x0d`, and `@`, the view projection bits of `}`, and the `0xbe` application-data envelope framing are settled. The decoder checks record lengths and ignores unused values.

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

**Question.** What are the child elements of `CustomProperties` and `ConfigSpecificProperties` in `FileProperties.xml`, and how do `scene.xml` lighting and `materials.xml` entries map onto the model stream?

**Known.** `edrawings.md` §1.2 documents the verified layouts of `OLE`, `scene.xml`, `materials.xml`, `attachments.xml`, `Attachments.zip`, `AttachmentPreviews`, `*.markup`, and the outer elements of `FileProperties.xml` (`FileProperties`, `Entity`, empty `CustomProperties`, and empty `ConfigSpecificProperties`). The `OLE` member holds a little-endian `u32` equal to `(year - 2007) * 1000` followed by eight zero bytes.

**Need.** Save a part or assembly with populated custom and configuration-specific properties to establish the entry child elements of `FileProperties.xml`, and verify how `materials.xml` and `scene.xml` override or supplement HSF attributes.

## 2. Model stream
### EDR-08. Exact geometry and annotations
**Question.** Does any file carry exact surfaces, curves, edges, 2D drawing content, or annotations in the model stream?

**Known.** The model bodies hold display meshes only. The decoder rebuilds planar faces and reports `edrawings/geometry.reconstructed-from-mesh`. Geometry and image records inside reopened segments are framed and reported as `edrawings/annotation.not-transferred`.

**Need.** We must transfer exact geometry when a file holds it. Surface fitting on the meshes is a different work item.

### EDR-09. Sub-assembly matrices and display configurations
**Question.** Can a sub-assembly node carry a matrix, and how do the matrices of the instances below it combine with it? How do configurations other than the current display state change the tree?

**Known.** `edrawings.md` §3.8 gives the rule that the observed files follow. No sub-assembly of any sample carries a matrix. If a sub-assembly had a matrix, it would apply after the matrices of its children. The decoder takes a matrix of a sub-assembly as the transform of the sub-assembly occurrence and reports it as `edrawings/structure.subassembly-placement-assumed`. The decoder applies only the current display state, or the default state when the stream names no current state, and reports the other states as `edrawings/structure.display-states-dropped`.

**Need.** We must place the instances of a file with such a matrix, and show the visibility of every state.

### EDR-10. Writer and version
**Question.** Do scene-level colour, visibility, and display-state rules depend on the stream version or on the writer?

**Known.** Record framing follows the version-driven rules in `edrawings.md` §3 for every stream version. Scene collection still applies `"` material colours, `defaultvisibility`, `defaultcolor`, and `default=` display-state fallback only for versions `18.00` and `19.00` (`edrawings.md` §3.11).

**Need.** We must know whether `19.10` and `20.90` streams also require those scene-level rules.

### EDR-11. Header opaque fields and unverified revisions

**Question.** What do the opaque byte blocks and 48-byte tail of the `[` `0xBE` header block hold, why does its declared length differ from the payload bytes, and what tail layout do revisions below `44` use?

**Known.** `edrawings.md` §3.4 gives the verified field layout for revisions `44` and later, whose end follows directly from the fields and the closing `]`. Revisions below `44` (such as `17`, `22`, and `26`) have no verified sample here and fall back to the general bracket rule while keeping writer release, build string, and revision.

**Need.** Save files from writers that emit revisions below `44` or inspect the opaque header fields to settle their exact layouts.

### EDR-13. Colour precedence and face colours
**Question.** Which colour wins when a part, a sub-segment, and a body each hold a material? Which faces does a sub-segment colour cover?

**Known.** `edrawings.md` §3.11 gives the three levels. The decoder uses the body material. It reports the sub-segment colours that differ as `edrawings/appearance.face-colour-reduced` and the part-level and display-state overrides as `edrawings/appearance.override-dropped`.

**Need.** We must give the faces and the occurrences their colours.

### EDR-14. Visibility inheritance
**Question.** Does a part below a sub-assembly with `vis=off` stay hidden when a state lists the part with `vis=on`? Does a sub-assembly with `vis=on` show a part with `defaultvisibility=off` that no state lists?

**Known.** The decoder reads the visibility of a part in `edrawings:hsf-18-00` and `edrawings:hsf-19-00` in this order: the listing of the part in the applied state (the `current=` state, else the `default=` state) decides; if the state does not list the part, `defaultvisibility=off` hides it; otherwise the nearest listed ancestor decides, and a state that lists a sub-assembly with `vis=off` hides its unlisted parts; a part below no listed ancestor and without the option is not hidden. A sub-assembly shows only its own listing. The decoder reports a value from `defaultvisibility` or from an ancestor, and a listing that a listed ancestor with the other value contests, as `edrawings/structure.visibility-inferred`. The observed file has no case that separates the readings.

**Need.** We must show the visibility of every part as the source application shows it.

### EDR-15. Text object long length
**Question.** Does a text record (`x`) with the `0xfe` 16-bit length form occur in older stream versions?

**Known.** `edrawings.md` §3.6 gives the settled face-list width rule (8-, 16-, and 32-bit widths) and §3.3 frames the `0xfe` 16-bit length form of `x` text records.

**Need.** Save a file with a text object longer than 253 bytes in an `18.00` stream, and inspect the length prefix bytes of the `x` record.

### EDR-18. Non-drawing annotation semantics
**Question.** How do the primitive and image records inside reopened segments outside drawing sheets map to 3D annotations?

**Known.** `edrawings.md` §3.12 decodes `0x10` poly-polylines and other 2D primitives inside drawing sheet `view<M>` and `borderview<M>` subtrees into CADIR drawing curves and texts. Geometry and image records in reopened segments outside drawing sheets remain reported as `edrawings/annotation.not-transferred`.

**Need.** We must define the mapping for 3D annotations and markups outside drawing sheets.

### EDR-19. Bodies that stay sheets
**Question.** Which sheet bodies of a stream are surface bodies of the source, and which are solids whose display mesh is incomplete?

**Known.** Every object of the stream belongs to a library body, so the decoder loses no shell. A library body is one body of the source: in a stream whose source also exists as an exchange file with a surface model, the open shells of the model and the sheet bodies correspond one to one, and the faces and the open edges have the same counts. Seen: sheet bodies that hold one face; two sheet bodies of one part whose boundary circles have the same centre and radius (the halves of a lens); flat pads of two coincident faces without thickness; bodies whose display mesh lacks one planar face (the boundary is one planar circle and no other body of the part closes it); one body whose triangulation has long fans of triangles with collinear vertices that the repair joins into more than two triangles at an edge. The decoder keeps every one of them a sheet. Display meshes of bodies that measure a few tens of micrometres have edges shorter than the weld distance of 1 micrometre; the first build welds them into degenerate triangles, and only the second build of a body that is not a solid uses a finer weld.

**Need.** We must know whether the source of a body with a missing planar face has the face. We must know whether a viewer joins the sheet bodies of one part that share their boundary. We must know a rule that keeps the geometry of micrometre-sized bodies without a separate weld per body.

### EDR-20. Unmapped node user options and `configname` text slot

**Question.** What do the `mbd_comp_name`, `showbits0`, `componentdescription`, and `defaulttransmission` user-option fields and the `configname` text slot of an instance node control?

**Known.** `edrawings.md` §3.9.1 and §3.11 document these fields on tree nodes in `edrawings:hsf-18-00` and `edrawings:hsf-19-00`. The scene builder reads only `name`, `defaultvisibility`, and `defaultcolor` from node user options and ignores all other keys and the `configname` slot.

**Need.** Save assemblies with a changed component description, a changed transparency/transmission, a non-default configuration name, and changed `showbits0` or MBD component-name settings, one change per save. Compare the node user-option records and `configname` text slots.

### EDR-21. Unobserved surface mesh encodings

**Question.** Which eDrawings writers or versions emit quantized shell points, connectivity-compressed shell streams, signed face lists (fans or holes), polygons with more than three corners, or vertex normal compression schemes other than raw `f32` triples (scheme 0) and quantized polar `(theta, phi)` pairs (scheme 7)?

**Known.** `edrawings.md` §3.6 defines raw `f32` points, unsigned 8-, 16-, and 32-bit triangle-strip face lists, raw `f32` normals (scheme 0), and quantized polar normals (scheme 7). The decoder refuses quantized points and connectivity streams with `record.undecoded` errors that name the form. When a shell has an unsupported normal encoding or a malformed normal array, the decoder keeps its points and triangles, discards stored normals for the body, and reports a loss.

**Need.** Save a part or assembly with a writer that emits one of those encodings, and inspect the shell header flags, point compression fields, face-list encoding, and normal attribute header.

### EDR-5200. Drawing sheet `fit width`/`fit height` swap and sheet scale
**Question.** Do all writers store sheet X width in `fit height` and sheet Y height in `fit width`, and where is a sheet-level scale stored when present?

**Known.** `edrawings.md` §3.12 swaps `fit height` (width) and `fit width` (height) and charges `edrawings/drawings.sheet-size-assumed` because fewer than three sample groups carry those options. No sheet-level scale option was observed; view scale comes from each view's `2dmodel` matrix.

**Need.** Confirm the axis order on sheets from three or more independent sample groups and check whether any writer records a sheet-level scale option.

### EDR-5201. Drawing text alignment byte `0xa5` and font `size_units = 6`
**Question.** Does alignment byte `0xa5` always mean left-baseline, and is font `size_units = 6` always sheet metres even when a view has a non-unit scale?

**Known.** `edrawings.md` §3.12 maps `0xa5` to left-baseline and treats `size_units = 0` and `6` as object-space metres scaled to sheet millimetres.

**Need.** Verify `0xa5`, `0xa9`, and `size_units = 6` on authored rotated and multi-scale drawing sheets across writers.

### EDR-5202. Conjugate-axis ellipses and trimmed NURBS curves in drawings
**Question.** Do drawing streams store non-orthogonal conjugate axes in `E`/`e` or parameter sub-ranges (`options & 0x0c`) in `N`?

**Known.** `edrawings.md` §3.12 decodes orthogonal ellipses and untrimmed polynomial/rational `N` curves and drops conjugate-axis ellipses and trimmed NURBS curves with `edrawings/drawings.item-dropped`.

**Need.** Save drawings with rotated/sheared ellipses and trimmed splines to verify the exact conversion rules.

### EDR-5203. Per-view shaded texture pixel payload
**Question.** Where are the pixel bytes referenced by `textures/perview/view<M>` placeholder grids and `viewtexture*` names stored?

**Known.** The placeholder segments hold a 2x2 raw `Grid` and a `Texture` referencing a `viewtexture*` name with no corresponding image record in the model stream or archive members; the decoder charges `edrawings/drawings.bitmap-missing`.

**Need.** Determine whether a package variant embeds those bitmaps in another member or generates them only in the viewer.

### EDR-5204. Drawing curve style fields and non-rectangular clips
**Question.** How should CADIR drawings carry curve colour, weight, pattern, layer, and non-rectangular clip contours without loss codes?

**Known.** `edrawings.md` §3.12 stores curve styles in `edrawings.curve_style` source attributes (charging `edrawings/drawings.style-dropped`) and approximates non-rectangular `O` clips with bounding boxes (charging `edrawings/drawings.clip-approximated`).

**Need.** Decide whether to add typed style fields and polygon clip contours to CADIR drawings.
