# IronCAD open items

### DR-1063. Kernel record roles in the record tree

**Question.** Which part, feature, or result body does each kernel record of `Brep Data` hold, and how does `Shape Data` refer to it?

**Known.** The `Brep Data` payload is a tree of length-prefixed nodes and kernel records (`ironcad.md` §3). The root node holds a sequence of pairs, each a child node followed by a record, then twelve empty nodes. The child node of a pair holds one or more groups of a 16-byte node (which holds one empty node) and a record; a child node with several groups ends with one empty node. A pair can also be a node that holds further pairs and no trailing empty nodes. The record inside a child node and the record that follows the child node hold different Parasolid or ACIS streams of the same kernel. A scene with one block part holds one pair.

The two ACIS streams of a one-block pair hold the same closed body. The body of the record inside the child node has box corners `(0, 0, 0)` and `(10, 5, 2)` cm and no transform. The body of the record that follows the child node has vertices from `(-5, -2.5, 1.2424559257230936e-27)` to `(5, 2.5, 2)` cm and an identity transform. A one-cylinder pair stores the same relation: corners `(0, 0, 0)` and `(5, 5, 5)` cm inside the child node, and corners `(-2.5, -2.5, 0)` and `(2.5, 2.5, 5)` cm after it. A part whose child node holds three groups is followed by one record. An assembly is a node that holds two pairs. A one-box Parasolid pair stores the same relation: corners `(0, 0, 0)` and `(0.05, 0.04, 0.025)` m inside the child node, and corners `(-0.025, -0.02, 0)` and `(0.025, 0.02, 0.025)` m after it. In a part whose child node holds three groups, the three inner records hold a 50 × 40 × 25 mm block, a cylinder of height 50 mm, and a cylinder of diameter 24 mm and height 40 mm. The record after that node holds one body of ten faces: seven planes, two cylinders, and one torus. `Shape Data` stores one matrix for each feature (`ironcad.md` §5). Its translation is the offset from the body of the feature record to the part frame: a 50 × 40 × 25 mm block feature whose body spans `(0, 0, 0)` to `(0.05, 0.04, 0.025)` m stores the identity rotation and the translation `(-0.025, -0.02, 0)` m, and a hole feature stores the rows `(1, 0, 0)`, `(0, 0, -1)`, and `(0, 1, 0)`. The decoder reads the record that follows a child node as the part result in the part frame and transfers its body. It reads each record inside a child node as a feature shape of that part, retains the kernel record, and charges `ironcad/body.feature-shape-retained`.

**Need.** Save a part with one block feature, then the same part after a second block is added, then after a hole is added. Compare the record trees and the `Shape Data` object graph to bind each record to a feature or to the part result.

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

- Record `0x01CC` of `VBA Project Data` holds a `u32` that differs between scenes. Several scenes with different project identifiers, names, and paths hold the same value.
- `Host Project Items` holds the record `0x01F4` = `1` and then seven records, each after a 10-byte prefix: a `u16`, the `u32` `1`, and a `u32`. The records are `0x0208` (the UTF-16LE name `ThisDocument`), `0x021C` (`u32` `1`), `0x021E` (the class `{3DE05005-922D-11CF-AC2E-00A024581E5C}`), `0x0220` (the class `{3DE03008-922D-11CF-AC2E-00A024581E5C}`), `0x0222` (`u16` `3`), `0x0224` (`u16` `0`), and `0x0226` (`u32` `0`). The first word of a prefix has one value for each record. The last word differs between scenes and between records, and is a multiple of 16.

Each stream that is not empty and not read is reported as `ironcad/scene.decode-pending`.

**Need.** Save a legacy scene with display facets only, and compare the payloads of `Facet Data` and `Contents`. Save one legacy scene without a macro, with one macro module, with a signed project, and with a control on the scene, and compare the host streams of `apc/The VBA Project`. Save the same scene twice in one session and once in a new session, and compare record `0x01CC` and the prefixes in `Host Project Items`.
