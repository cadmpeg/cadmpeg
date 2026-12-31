# IronCAD open items

### DR-5236. Slots of the sweep definition without a known meaning

**Question.** What do the slots `3`, `4`, `11`, `13`, `14`, `16`, `38`, `42`, `54`, `62`, `75`, and `78` of table 13 store?

**Known.** Table 13 of a sweep holds the lengths and the draft angle of an extrusion, the angle of a revolution, and `1` in slot `1` where the shape removes material (`ironcad.md` §6.2). Slots `3`, `11`, `13`, `14`, `16`, `38`, `42`, and `54` have a value in shapes whose kernel record holds two ACIS SAT streams in place of one, and have no value in other shapes. In those two-stream records, the first stream is an outer solid and the second stream is an inner solid offset inward by slot `14` (in metres); slot `13` takes small integer values (`1`, `2`, `3`), slot `16` shifts the inner solid along its axis, and slot `54` offsets a conical surface of the inner solid. Slots `62`, `75`, and `78` of a modern table hold the integers `3`, `1`, and `2`. When table `13` holds `slot 13` in `1..=3` and a positive wall thickness in `slot 14` and both streams of the two-stream record meet the part result with opposite senses, the decoder verifies and retains both solids on an unresolved extrusion or revolution with `ironcad:removes` and `ironcad:thickness` rather than projecting a parametric operand. A shape with a value in one of the other slots without a matching two-stream record stays an extrusion or a revolution without operands, and its kernel record stays retained with `ironcad/body.feature-shape-retained`.

**Need.** Save one extruded block, then save it again after a blend of the start face, after a chamfer of the end face, and after a shell. Compare table 13 and the kernel record of the shape after each change.

### DR-5236A. Edges and form of an edge treatment

**Question.** Which record of an edge treatment names the edges that it changes, and which value selects a blend of one radius, a blend of two radii, or a chamfer?

**Known.** Item 13 of an edge treatment stores table 17. Slot `1` holds `3` for a blend and `4` for a chamfer, or no value. Where slot `1` has no value, slot `5` can hold `2`. Slots `3` and `4` hold two lengths (`ironcad.md` §6.2). Slots `6` and `7` can hold length arrays whose stored `count` is smaller than the declared `elements` capacity. An edge treatment has no kernel record. The decoder states the sizes and no edge.

**Need.** Save a block with a blend on one edge, then on two edges, then with two radii, then with a chamfer in its place. Compare table 17 and the items of the edge treatment with the edges of the part result.

### DR-5236C. Shapes whose stored definition does not give their kernel record

**Question.** Which item gives the face where a sweep end of the kind `2` ends, what do the items of kind `30` and `32` store, and does a nested part that is not the first shape add or remove material?

**Known.** After table 13, a sweep stores the kind of each end (`ironcad.md` §6.2). With the kind `2`, the kernel record ends at a face of the part (a tilted plane or a curved cylinder) and not at the stored length. After the two end kinds, each end stores a `u32` count followed by that many `u32` identifiers (`0` when the end kind is `0`, `1` with an identifier when the end kind is `2`); one such identifier matches a `bodyfaceidentifier-eye-attrib` identifier in the part result, while others do not appear in the final result when later features modify or replace the face. In legacy scenes, item `32` of a shell starts with `(1, 1, offset)` and contains parameter table `50` with `slot 1 = 1` and wall thickness in metres in slot `57`, and its kernel record holds the inner cavity solid (`ironcad.md` §6.2). Item `30` of a loft starts with `(1, 1, offset)` and contains parameter table `14` with `slot 1 = 1` when removing material (unset when adding). A nested part stores its placement and no word for the boolean. The decoder types none of these shapes into parametric operands. The decoder verifies and retains the tool solids of legacy lofts, shells, two-stream hollow sweeps, and up-to-face extrusions (`end_kind == 2` with recognized table `13` slots) as unresolved operations when their parameter table is recognized and their kernel record(s) meet the part result; other sweeps, lofts, and shells stay retained with `ironcad/body.feature-shape-retained`.

**Need.** Save a block with a hole up to an inclined face, then move that face. Save a block, then the block after a shell. Save a loft between two squares. Save a part in a part that cuts it, then the same part after the sense is changed. Compare the items of each shape with its kernel record.

### DR-5236D. Shapes of a version `0x11` scene

**Question.** Where does a version `0x11` scene store the solid of a shape?

**Known.** `Shape Contents` of version `0x88` lists the shapes of a part with the item kinds of `ironcad.md` §6.2, and their parameter tables have the marker `-2` and store lengths in centimetres. The part item embeds the ACIS SAT stream of the part result. No item of a shape holds a SAT stream or an offset of one, so no stored solid confirms the sweep. The decoder does not read these shapes.

**Need.** Save a version `0x11` scene with one block, then with a second block that overlaps the first one and changes its faces. Compare the items of the two shapes with the faces of the part result.

### DR-1262. Other forms of the `Preview` bitmap

**Question.** Which other bitmap forms can the `Preview` stream hold?

**Known.** `ironcad.md` §1.3 gives the form that every corpus scene stores: a 40-byte information header, 8 or 24 bits per pixel, no compression, rows stored bottom-up, `colours_used` `0`, and `image_size` equal to the byte length of the pixel rows. The decoder states a `Preview` of this form as a model asset. A `Preview` of another form stays undecoded with `ironcad/scene.decode-pending`.

**Need.** Scenes whose `Preview` has another bit count, a compressed or top-down bitmap, a larger information header, a nonzero `colours_used`, or a zero `image_size`. Save one scene from each IronCAD release that writes a different `Preview`, and compare the headers.

### DR-1263. Other document properties and the meaning of the user-defined properties

**Question.** Which other properties can the property-set streams of a scene store? What do the user-defined properties that `ironcad.md` §1.4 lists mean, and in which time base does IronCAD write the two dates?

**Known.** `ironcad.md` §1.4 gives the layout of the two property-set streams and the properties that the decoder states as source attributes. Each section of a corpus scene states code page `1200`, and the locale `1053`. The user-defined set holds the properties that §1.4 lists, and no others. `Last Saved In` starts with `IRONCAD 27.0 (Build 19811)`. `File Name` holds a file name that ends in `.ics`, and `File Name With Full Path` holds a path that ends in the same file name. `DocumentVersion`, `ShapeVersion`, and `TreeShapeVersion` hold decimal integers. MS-OLEPS defines a `VT_FILETIME` as a count of 100-nanosecond intervals since 1601-01-01; the decoder states the stored count without a conversion. The decoder charges `ironcad/property.unread` for each other property.

**Need.** Save a scene with a title, subject, keywords, and comments in the document properties, and a scene with a user-defined property of each type that IronCAD offers. Save a scene under another file name and folder, and compare `File Name` and `File Name With Full Path`. Save one scene from two IronCAD releases, and save a scene before and after a change to its shape tree, then compare the three version strings. Save a scene at a recorded time in a time zone other than UTC, and compare the two dates with that time.

### DR-1064. Native binary Parasolid transmit lead byte

**Question.** What does the lead byte `0x41` of a native binary transmit mean, and is the description length always a `u16`?

**Known.** A native binary transmit starts with `0x41`, a little-endian `u16` description length, the description, a little-endian `u32` schema-token length, and the token (`parasolid.md` §9). The neutral-binary header of `parasolid.md` §1 starts with `PS` and a big-endian `u32` description length. Each Parasolid kernel record of `Brep Data` stores a native binary transmit whose description is 51 bytes long.

**Need.** Save a scene whose kernel transmit has a description longer than 255 bytes, or a scene from another IronCAD release, and compare the leading bytes.

### DR-1066. Kernel record header words

**Question.** What do the record `marker`, the three `words`, and the `reserved` word of a kernel record header encode?

**Known.** The low byte of the marker is `0x01` (`ironcad.md` §3). The marker takes the values `0x00077c01`, `0x00086801`, `0x00087801`, `0x00088001`, `0x00088801`, `0x0008e801`, `0x00094c01`, and `0x0009b401`; one payload can hold records with different values. In the Parasolid records, a higher marker comes with an equal or later modeller version in the transmit description: `0x00077c01` with modeller version 2601178, `0x00086801` with 3101244, `0x00087801`, `0x00088001`, and `0x00088801` with 3400200, and `0x0008e801`, `0x00094c01`, and `0x0009b401` with 3401176. ACIS records store `0x0009b401`. The three words are each `1`. The reserved word is `0`, `1`, or `2`. The decoder charges `ironcad/record.header-unrecognized` for a record whose marker low byte differs from `0x01` or whose words differ from `1, 1, 1, 0`.

**Need.** Save the same part from two IronCAD releases and compare the markers. Save a part with several bodies, and a part whose reserved word is nonzero, then compare the record headers with the scene browser.

### DR-1067. Copy paths and visibility flags in `Public Access` and `Shape Contents`

**Question.** What do the copy paths after the first one in a copy record name, and which field marks a hidden or suppressed scene object that a STEP export omits?

**Known.** Modern `Public Access` streams store a recursive `0xffe1`-tagged node tree (`ironcad.md` §5) whose root (`id = 0`) and branch nodes carry explicit `u32` child counts and part/assembly flags; each container node's own record follows its children in post-order, giving every non-copy part and assembly its exact root-to-node identifier path for deterministic structural binding to `Shape Contents` (§6) and `Brep Data` (§3). The bytes `ff ff ff ff e1 ff` seen in linear scans occur only where a sibling `0xffe1` node immediately follows a preceding node's `0xffffffff` trailer, which is why the first child of an assembly lacked that 6-byte prefix. Copy records can still hold up to four copy paths before their name; the first names the object whose body the copy places, and a later path can end in the identifier of a feature of that object. The records of the members of an assembly copy repeat the records of the source assembly, with the source identifiers. `Shape Contents` can list a part, after its feature records, whose body `Brep Data` stores and that a STEP export of the scene omits. When a stream has no complete `0xffe1` tree or contains copy records, the decoder falls back to identity/name binding and charges `ironcad/placement.bound-by-identity` (and `ironcad/placement.copy-path-unmatched` when a copy path matches no result record). When `Shape Contents` is absent, its frame cannot be read, or it holds no object, the decoder binds by rank and charges `ironcad/placement.bound-by-order`.

**Need.** Save a scene with a part copy, an assembly copy, a hidden part, and a suppressed part, and compare the `0xffe1` node headers and `Shape Contents` items with a visible uncopied part.

### DR-1068. Role of the second length entry of `Document Data`

**Question.** What does the second length entry of `Document Data` select?

**Known.** `Document Data` stores a length entry, an angle entry, a second length entry, and a mass entry (`ironcad.md` §4). The first length entry is the scene length unit. The second length entry stores `Centimeters` with scale `1.0` or `1000.0`, or `Inches` with scale `2540.0` (consistent with `1000 × cm/unit`). ACIS kernel lengths are centimetres (`ironcad.md` §3.2).

**Need.** Change each length unit setting of the scene that does not change the first entry, save after each change, and compare the second length entry of `Document Data`.

### DR-1069. Bytes before the scene record matrix

**Question.** What selects the short or the long form of the bytes between the `ModelGUID` text and the record matrix, and what do those bytes encode (`ironcad.md` §5)?

**Known.** The 32 bytes after the `ModelGUID` text are `00 00 02 00 00 00 00 00 00 0e 00 00 d8 13 00 00 d8 13 00 00` and three `u32` words `1`. In the short form, the flag byte `1` follows them and the matrix starts at offset 33. In the long form, the `u32` words `0` and `1` follow them, then the flag, and the matrix starts at offset 41. All part and assembly records of one `Public Access` payload that place the matrix at a fixed offset use the same form. In a version `3` part record, the `u32` words `0` and `1` follow the 32 bytes, then a property set of class `0x3de50020` whose properties `MassDensity`, `PartMass`, `PartName`, and `PartVolume` store strings, then the 17 bytes `00 02 00 00 00 00 00 00 0e 00 00 d8 13 00 00 d8 13`, 18 zero bytes, and the flag. The `PartName` of that set is `Body<n>`. The decoder names the body of a part that has one body by that `PartName` and charges `ironcad.property.unread` for the other properties of the set. In a version `2` part copy record, the part property set comes after the 32 bytes or after the 32 bytes and the words `0` and `1`, and the flag follows it. The decoder reads the matrix of the short and the long form at its fixed offset. For any other form, it reads the first rigid matrix after a flag byte as the record matrix and charges `ironcad/placement.matrix-searched`.

**Need.** Save the same one-part scene from two IronCAD releases, then save it again after a change of the part material, and compare the bytes between the `ModelGUID` text and the matrix.

### DR-4065. Legacy `0x10000`-block stream frame high-water `payload_length`

**Question.** Under what save operations does IronCAD leave an older `payload_length` high-water mark and stale trailing records in legacy `0x10000`-block streams and unframed `Public Access` streams?

**Known.** `ironcad.md` §2 and §6.1 document the `0x10000`-block frame, unframed `Public Access` (`0xfffb`/`0xfffd`), and legacy `Shape Contents` (`0x88`, `0x9c`, `0x9d`) layouts. When a legacy scene is re-saved after objects are deleted, the stream can end cleanly on a `0x10000` block boundary before `payload_length`, while the active `Public Access` tree, `Shape Contents` objects, and active part B-rep records lie within the written blocks. The decoder inflates all present blocks and binds active parts through `Public Access`, `Shape Contents`, and `Shape Data`.

**Need.** Save a multi-part legacy scene, delete all but one part, and re-save to confirm whether any other stream flags record the active end offset.

### DR-4065C. Unread legacy streams and VBA host values

**Question.** What do the `Facet Data` and `Contents` streams store when they are not empty? What do the unknown host values of the VBA project mean, and which values do the host records take in a project with macros, a signature, or controls?

**Known.** `ironcad.md` §1.1 identifies scenes both with `Brep Data` and without `Brep Data` (where `Shape Contents` version `0x88` points to ACIS SAT bodies embedded in `Shape Data`). Legacy scenes can also carry empty `Facet Data` and `Contents` streams, and a VBA project (`ironcad.md` §1.8). The decoder reads a project without macro source. It leaves two host parts unread:

- Record `0x01CC` of `VBA Project Data` holds a `u32` that differs between scenes. Several scenes with different project identifiers, names, and paths hold the same value; stored values group by legacy `Shape Contents` version (`0x85f1ee4b` with version `0x9d`, and `0x83f4b303` or `0xb1fc96ca` with version `0x9c`).
- `Host Project Items` holds the record `0x01F4` = `1` and then seven records, each after a 10-byte prefix: a `u16`, the `u32` `1`, and a `u32`. The records are `0x0208` (the UTF-16LE name `ThisDocument`), `0x021C` (`u32` `1`), `0x021E` (the class `{3DE05005-922D-11CF-AC2E-00A024581E5C}`), `0x0220` (the class `{3DE03008-922D-11CF-AC2E-00A024581E5C}`), `0x0222` (`u16` `3`), `0x0224` (`u16` `0`), and `0x0226` (`u32` `0`). The first word of a prefix has one value for each record. The last word differs between scenes and between records, and is a multiple of 16. The decoder validates the fixed tags, counts, and seven records and admits the stream without loss when no extra host item is present, ignoring the 16-byte-aligned prefix words.

Each stream that is not empty and not read is reported as `ironcad/scene.decode-pending`.

**Need.** Save a legacy scene with display facets only, and compare the payloads of `Facet Data` and `Contents`. Save one legacy scene without a macro, with one macro module, with a signed project, and with a control on the scene, and compare the host streams of `apc/The VBA Project`. Save the same scene twice in one session and once in a new session, and compare record `0x01CC` and the prefixes in `Host Project Items`.

### DR-5860. IronCAD 2D drawing (`.icd`) binary stream layouts and root CLSIDs

**Question.** Which exact root storage CLSIDs, stream names, and binary record formats do IronCAD `.icd` 2D drawing files use across releases for sheets, paper sizes, projected views, dimensions, tolerances, annotations, and title-block tables?

**Known.** `ironcad.md` §8 "An IronCAD `.icd` 2D drawing uses Microsoft Compound File Binary" documents the container-level `.icd` classification (`ironcad:icd`), OLE2 summary/document property extraction, preview bitmap and presentation-layer reuse, sheet/view/referenced-scene metadata inspection, and explicit typed losses (`ironcad/drawing.sheets-not-transferred`, `ironcad/drawing.views-not-transferred`, `ironcad/drawing.dimensions-not-transferred`, `ironcad/drawing.annotations-not-transferred`, `ironcad/drawing.referenced-scenes-external`, `ironcad/drawing.decode-pending`). No committed real `.icd` corpus fixtures exist yet, so `ironcad:icd` remains at `detected` and 2D drawing geometry, view projections, dimensions, and annotations are not decoded.

**Need.** Save minimal clean-room `.icd` drawings referencing a simple `.ics` block across IronCAD releases: one single-sheet drawing with a single front view, one multi-sheet drawing with orthographic and isometric views, and one drawing with linear/radial dimensions, text notes, and a title block. Inspect the root CLSID, directory tree, framed stream payloads, and view/dimension records against exported DXF/PDF twins.

### DR-5920. Semantics of `View` stream header words, display-flag bits, and parameters

**Question.** What do `header_word_0`, `header_word_1`, the individual bits of `display_flags`, the five `f64` view parameters, and the `trailer` word in `View` (`ironcad.md` §1.10) encode?

**Known.** The decoder validates the 82-byte legacy (`0x0501`, `0x0601`) and 98-byte modern (`0x0b01`) layouts and states `view_version`, `view_header_words`, `view_display_flags`, `view_parameters`, and `view_trailer` as source attributes without interpreting individual bits or camera parameters.

**Need.** Save one scene with default view settings, then toggle one display option at a time (grid, wireframe/shading, shadows, perspective, field of view, clip planes) and compare the `View` stream bytes after each save.

### DR-5921. Semantics of `MetaInfo` header words

**Question.** What do `word_1`, `flag`, and `word_4` in the 20-byte `MetaInfo` stream `(46, word_1, 2, flag, word_4)` (`ironcad.md` §1.11) represent?

**Known.** The decoder validates the 20-byte length, version `46`, format `2`, and `flag` in `0..=1`, and states all five words as source attributes (`metainfo_version`, `metainfo_word_1`, `metainfo_format`, `metainfo_flag`, `metainfo_word_4`).

**Need.** Save a minimal scene, add one feature or part at a time, and rotate/translate one part, comparing `MetaInfo` after each save to determine whether these words count scene objects, edits, revisions, or flags.
