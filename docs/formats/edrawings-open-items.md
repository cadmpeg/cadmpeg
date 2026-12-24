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
**Question.** What do these fields mean: the constant byte after the `S` opcode of a shell, the first mask byte of the `~` record, the flag byte of the `&` record, the `u32` of the `0` record, the `0xff` flag of the `-` and `0x0d` records, the symbol code of the `@` record, and the content of the header block, the camera, and the texture matrix?

**Known.** `edrawings.md` §3.3 gives the length of each record. The decoder checks the length and ignores the values. The symbol code 9 occurs in `star` segments and the code 7 in `plus` segments. The conditional form of the `{` record and the `0x00` pad record are not in any sample.

**Need.** We must know whether a value other than the observed one changes how we read the geometry or the colour.

### EDR-04. Other stream versions

**Question.** Which stream versions other than `18.00`, `19.00`, `19.10`, and `20.90` occur, and do they change the wrapper or the model stream?

**Known.** `edrawings.md` §2.2 maps `18.00`, `19.00`, `19.10`, and `20.90` to dialects. Versions `7.00`, `8.05`, `10.02`, `12.00`, `12.15`, `13.05`, `14.50`, `16.10`, `17.85`, `21.00`, and `21.15` have not been verified here and remain on `edrawings:unknown`, read with the rules of `19.10` and reported as `edrawings/source.dialect-unverified`.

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
### EDR-07. Attribute masks
**Question.** What do the bits of the mask words of the `H` and `R` records mean, and how many extra bytes does each bit add? What do the other forms of the `V` record hold?

**Known.** `edrawings.md` §3.4 and §3.11 give the admitted lists and forms: five `H` mask lists, seven `R` mask lists, the `R` run form `0x00100000`, three fixed `V` templates plus the `40 00 74` texture definition for `19.10`, and two fixed `V` templates (including `ff 00 ff ff 00 00 03 00`) plus `40 00` for `18.00` and `19.00`. The reader refuses any other list or form. The `R` record with mask `0x00100000` holds 16 bytes and a run of the pairs `ff 01` or of the bytes `ff` of unknown meaning. The `R` list `0x80010000 0x80000000 0x00000002` has one extra byte of unknown meaning. The `H` records with masks `0x0002` and `0x0004` and the `V` record with the bytes `40 00` have unknown meaning.

**Need.** The decoder gives up the `eModel` member of a file with another list with `record.undecoded`. We must know the rule to read such a file.

### EDR-08. Exact geometry and annotations
**Question.** Does any file carry exact surfaces, curves, edges, 2D drawing content, or annotations in the model stream?

**Known.** The model bodies hold display meshes only. The decoder rebuilds planar faces and reports `edrawings/geometry.reconstructed-from-mesh`. Hole marker segments (`star`, `plus`, `axisNN`) occur in the 2D branch of SolidWorks streams (`edrawings.md` §3.9.1, §3.12); geometry and image side objects are parsed and reported as `edrawings/annotation.not-transferred`.

**Need.** We must transfer exact geometry when a file holds it. Surface fitting on the meshes is a different work item.

### EDR-09. Sub-assembly matrices and display configurations
**Question.** Can a sub-assembly node carry a matrix, and how do the matrices of the instances below it combine with it? How do configurations other than the current display state change the tree?

**Known.** `edrawings.md` §3.8 gives the rule that the observed files follow. No sub-assembly of any sample carries a matrix. If a sub-assembly had a matrix, it would apply after the matrices of its children. The decoder takes a matrix of a sub-assembly as the transform of the sub-assembly occurrence and reports it as `edrawings/structure.subassembly-placement-assumed`. The decoder applies only the current display state, or the default state when the stream names no current state, and reports the other states as `edrawings/structure.display-states-dropped`.

**Need.** We must place the instances of a file with such a matrix, and show the visibility of every state.

### EDR-10. Writer and version
**Question.** Does a stream that SolidWorks wrote with version `19.10`, or a stream that the eDrawings viewer wrote with version `18.00`, follow the rules of `19.10` or those of `18.00`?

**Known.** `edrawings.md` §3.11 and §3.12 give the rules of the files with versions `18.00` and `19.00`. SolidWorks wrote these files. The codec selects the rules from the declared version. In the `18.00` file, every `assempart` of the tree is a leaf, no `subassem` occurs, each `part` holds an absolute matrix, and the include paths have the form `/include library/shared/bodyN`.

**Need.** We must know whether the version or the writer selects the rules. The decoder can give up the `eModel` member of a file in the other combination, or read it with wrong rules.

### EDR-11. Header length accounting and opaque fields

**Question.** Why does the declared length `L` of the `[` `0xBE` header block fall short by `1` byte when the include path is non-empty, `2` bytes when it is empty, and `3` additional bytes on some flagged headers? What do the opaque byte blocks and 48-byte tail hold?

**Known.** `edrawings.md` §3.2 gives the field walk and length accounting. The `revision` `u32` in the header matches the trailer code (`0x2c` for 44, `0x2d` for 45, `0x33` for 51) when the trailer carries the plain revision envelope. Longer terminal envelopes carry configuration bitmaps.

**Need.** We must know the meaning of the opaque header fields and the source of the length deficit to accept future header variants without a heuristic adjustment.

### EDR-12. Material extra bytes
**Question.** What do the seven extra bytes of a material with flags `01 09` hold, and which other flag values occur?

**Known.** `edrawings.md` §3.11 gives the rule: bit 3 of the second flag byte adds seven bytes. Two records show the bytes: a colour triple, a zero byte, and a second triple. The decoder takes no colour from such a record.

**Need.** We must know whether the first triple is a diffuse colour that overrides the colour of a sub-segment or of a part.

### EDR-13. Colour precedence and face colours
**Question.** Which colour wins when a part, a sub-segment, and a body each hold a material? Which faces does a sub-segment colour cover?

**Known.** `edrawings.md` §3.11 gives the three levels. The decoder uses the body material. It reports the sub-segment colours that differ as `edrawings/appearance.face-colour-reduced` and the part-level and display-state overrides as `edrawings/appearance.override-dropped`.

**Need.** We must give the faces and the occurrences their colours.

### EDR-14. Visibility inheritance
**Question.** Does a part below a sub-assembly with `vis=off` stay hidden when a state lists the part with `vis=on`? Does a sub-assembly with `vis=on` show a part with `defaultvisibility=off` that no state lists?

**Known.** The decoder reads the visibility of a part in `edrawings:hsf-18-00` and `edrawings:hsf-19-00` in this order: the listing of the part in the applied state (the `current=` state, else the `default=` state) decides; if the state does not list the part, `defaultvisibility=off` hides it; otherwise the nearest listed ancestor decides, and a state that lists a sub-assembly with `vis=off` hides its unlisted parts; a part below no listed ancestor and without the option is not hidden. A sub-assembly shows only its own listing. The decoder reports a value from `defaultvisibility` or from an ancestor, and a listing that a listed ancestor with the other value contests, as `edrawings/structure.visibility-inferred`. The observed file has no case that separates the readings.

**Need.** We must show the visibility of every part as the source application shows it.

### EDR-15. Text object long length in SolidWorks streams
**Question.** Does a text object with the length byte `0xfe` occur in a SolidWorks stream?

**Known.** `edrawings.md` §3.9 gives the long text object layout (`0xfe` followed by a `u16` byte length). The face-list width rule for shells is settled in `edrawings.md` §3.6.

**Need.** Save a file with a text object longer than 253 bytes in a SolidWorks stream, and inspect the length prefix bytes of the `x` side object record.

### EDR-16. Range block meaning
**Question.** What do the fields of the range block of a shell mean: the byte `02`, the pairs `u0 v0 u1 v1`, and the K bytes?

**Known.** `edrawings.md` §3.6.1 gives the layout. The values `u0` and `u1` are 0, `v0` is less than `v1`, and the difference is the extent of the shell along one coordinate axis. K is twice the vertex count, and its bytes are `00` or `ff`. The decoder discards the block.

**Need.** We must know whether the block carries texture coordinates that a texture transfer needs. We must know whether the byte `02` is a `u8` or the low byte of a `u32`.

### EDR-17. Shells with a range block
**Question.** Which shells carry a range block and which shells carry a face tag?

**Known.** `edrawings.md` §3.6.1 gives the layout. The range block occurs on shells of textured sub-segments, and not every textured shell has it. The face tag `swfaceid` occurs on most shells of a stream and is absent from the others.

**Need.** We must know the rule to predict the optional parts, and we must know whether the face identifier links a shell to an exact face.

### EDR-18. Geometry object details
**Question.** What order do the `x`, `z`, and `y` arrays of a polyline set have, what do the two bytes `00 0c` mean, and how many items can one geometry object hold?

**Known.** `edrawings.md` §3.9.1 gives the layout. The reader accepts a run of any length of each item. The decoder skips the items.

**Need.** We must know them to transfer the 2D annotation of a file.

### EDR-19. Bodies that stay sheets
**Question.** Which sheet bodies of a stream are surface bodies of the source, and which are solids whose display mesh is incomplete?

**Known.** Every object of the stream belongs to a library body, so the decoder loses no shell. A library body is one body of the source: in a stream whose source also exists as an exchange file with a surface model, the open shells of the model and the sheet bodies correspond one to one, and the faces and the open edges have the same counts. Seen: sheet bodies that hold one face; two sheet bodies of one part whose boundary circles have the same centre and radius (the halves of a lens); flat pads of two coincident faces without thickness; bodies whose display mesh lacks one planar face (the boundary is one planar circle and no other body of the part closes it); one body whose triangulation has long fans of triangles with collinear vertices that the repair joins into more than two triangles at an edge. The decoder keeps every one of them a sheet. Display meshes of bodies that measure a few tens of micrometres have edges shorter than the weld distance of 1 micrometre; the first build welds them into degenerate triangles, and only the second build of a body that is not a solid uses a finer weld.

**Need.** We must know whether the source of a body with a missing planar face has the face. We must know whether a viewer joins the sheet bodies of one part that share their boundary. We must know a rule that keeps the geometry of micrometre-sized bodies without a separate weld per body.

### EDR-4065. Unmapped node user options and `configname` text slot

**Question.** What do the `mbd_comp_name`, `showbits0`, `componentdescription`, and `defaulttransmission` user-option fields and the `configname` text slot of an instance node control?

**Known.** `edrawings.md` §3.9.2 and §3.12 document these fields on tree nodes in `edrawings:hsf-18-00` and `edrawings:hsf-19-00`. The scene builder reads only `name`, `defaultvisibility`, and `defaultcolor` from node user options and ignores all other keys and the `configname` slot.

**Need.** Save assemblies with a changed component description, a changed transparency/transmission, a non-default configuration name, and changed `showbits0` or MBD component-name settings, one change per save. Compare the node user-option records and `configname` text slots.

### EDR-4901. Unobserved surface mesh encodings

**Question.** Which eDrawings writers or versions emit quantized shell points, connectivity-compressed shell streams, signed face lists (fans or holes), polygons with more than three corners, or vertex normal compression schemes other than raw `f32` triples (scheme 0) and quantized polar `(theta, phi)` pairs (scheme 7)?

**Known.** `edrawings.md` §3.6 defines raw `f32` points, unsigned 8-, 16-, and 32-bit triangle-strip face lists, raw `f32` normals (scheme 0), and quantized polar normals (scheme 7). The decoder refuses quantized points and connectivity streams with `record.undecoded` errors that name the form. When a shell has an unsupported normal encoding or a malformed normal array, the decoder keeps its points and triangles, discards stored normals for the body, and reports a loss.

**Need.** Save a part or assembly with a writer that emits one of those encodings, and inspect the shell header flags, point compression fields, face-list encoding, and normal attribute header.
