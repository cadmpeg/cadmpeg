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

### DR-1067. Correspondence of `Public Access` records to `Shape Contents` objects

**Question.** Which field ties a `Public Access` record to its `Shape Contents` object (`ironcad.md` §§5, 6)? Which object does an object marker open when the first member of an assembly follows it? What do the copy paths after the first one in a copy record name, and which field marks a scene object that a STEP export omits?

**Known.** The `end` of a `Shape Contents` object binds the object to its part result record or assembly node of `Brep Data` (`ironcad.md` §6). The bytes `ff ff ff ff e1 ff` and a `u32` identifier come before the records of a scene object. The first marker after a part or assembly record carries the identifier of the next object, or of the assembly whose first member follows; the first member of an assembly has no marker of its own. A record with an empty name and a version `2` part copy header can be the first member of an assembly. Identifiers repeat between objects of different parents. A copy record holds up to four copy paths before its name; the first names the object whose body the copy places, and a later path can end in the identifier of a feature of that object. The records of the members of an assembly copy repeat the records of the source assembly, with the source identifiers. `Shape Contents` can list a part, after its feature records, whose body `Brep Data` stores and that a STEP export of the scene omits. The decoder binds each record to an unused object of its name and identifier, and of the kind that its role prefers; it binds by name alone when no object of that kind, name, and identifier exists, takes the first candidate after the last bound object, and reads a record whose objects are all bound as a repeat. It charges `ironcad/placement.bound-by-identity`. A record with an empty name and no candidate of its identifier takes the next unused object. When the assembly identifiers of a copy path match no result record of the source identifier, the decoder places a source of the copy's name, else the first source, and charges `ironcad/placement.copy-path-unmatched`. When `Shape Contents` is absent, its frame cannot be read, or it holds no object, the decoder binds the records by rank and charges `ironcad/placement.bound-by-order`.

**Need.** Save a scene with two assemblies whose first members carry the same identifier, then an assembly copy, then a hidden part and a suppressed part. Compare the object markers of `Public Access` with the `Shape Contents` objects, and the hidden and suppressed parts with a visible part.

### DR-1068. Role of the second length entry of `Document Data`

**Question.** What does the second length entry of `Document Data` select?

**Known.** `Document Data` stores a length entry, an angle entry, a second length entry, and a mass entry (`ironcad.md` §4). The first length entry is the scene length unit. The second length entry stores the f64 `1.0` and the name `Centimeters` in a millimetre scene and in an inch scene; the SI scale of a centimetre is `0.01`. ACIS kernel lengths are centimetres (`ironcad.md` §3.2).

**Need.** Change each length unit setting of the scene that does not change the first entry, save after each change, and compare the second length entry of `Document Data`.

### DR-1069. Bytes before the scene record matrix

**Question.** What selects the short or the long form of the bytes between the `ModelGUID` text and the record matrix, and what do those bytes encode (`ironcad.md` §5)?

**Known.** The 32 bytes after the `ModelGUID` text are `00 00 02 00 00 00 00 00 00 0e 00 00 d8 13 00 00 d8 13 00 00` and three `u32` words `1`. In the short form, the flag byte `1` follows them and the matrix starts at offset 33. In the long form, the `u32` words `0` and `1` follow them, then the flag, and the matrix starts at offset 41. All part and assembly records of one `Public Access` payload that place the matrix at a fixed offset use the same form. In a version `3` part record, the `u32` words `0` and `1` follow the 32 bytes, then a property set of class `0x3de50020` whose properties `MassDensity`, `PartMass`, `PartName`, and `PartVolume` store strings, then the 17 bytes `00 02 00 00 00 00 00 00 0e 00 00 d8 13 00 00 d8 13`, 18 zero bytes, and the flag. The `PartName` of that set is `Body<n>`. The decoder names the body of a part that has one body by that `PartName` and charges `ironcad.property.unread` for the other properties of the set. In a version `2` part copy record, the part property set comes after the 32 bytes or after the 32 bytes and the words `0` and `1`, and the flag follows it. The decoder reads the matrix of the short and the long form at its fixed offset. For any other form, it reads the first rigid matrix after a flag byte as the record matrix and charges `ironcad/placement.matrix-searched`.

**Need.** Save the same one-part scene from two IronCAD releases, then save it again after a change of the part material, and compare the bytes between the `ModelGUID` text and the matrix.

### DR-4065. Legacy `0x10000`-block stream frame and unframed scene streams

**Question.** What framing rules govern older compressed `Brep Data` and `Shape Contents` streams whose header declares `block_size` `0x10000`, and how are unframed `Public Access` and `Shape Contents` streams laid out?

**Known.** `ironcad.md` §2 specifies frame magic `0x3de3de00` with `block_size` `0x40000` and inflated blocks that cover `payload_length` exactly. Older scenes declare `block_size` `0x10000` (65,536 bytes) in `Brep Data` and `Shape Contents`. The compressed zlib blocks consume the stream to its end with zero trailing bytes, while the total inflated byte count can be either greater than or strictly less than `payload_length` (causing `record.unreadable` truncated-input failures). In the same legacy form, `Public Access` carries no `0x3de3de00` frame header and opens with `fb ff 00 00` or `fd ff 00 00`. In files without `Brep Data`, `Shape Contents` is also unframed and opens with `88 00 00 00`.

**Need.** Save minimal scenes from legacy IronCAD versions that write `block_size` `0x10000` and unframed `Public Access` streams, then re-save in a current release. Compare the frame headers, `payload_length` semantics when blocks stop short, and the unframed record headers of `Public Access` and `Shape Contents`.

### DR-4065A. Legacy ACIS SAT kernel records in `Brep Data`

**Question.** What do the header words, optional prefix words, and paired SAT payloads of legacy `Brep Data` kernel records encode?

**Known.** `ironcad.md` §3 documents a 28-byte kernel record header with marker low byte `0x01` and kernel tag `0x80000001` (ACIS) or `0x80000002` (Parasolid). Older `Brep Data` payloads store `u32`-length-prefixed records whose header holds three `u32` words `(1, 1, 1)` or `(1, 1, 2)` (no `0x01` marker byte and no `0x80000001` tag). A `u32` byte length and an ACIS save-format `500` SAT text stream ending at `End-of-ACIS-data #` follow the header; some records hold two consecutive length-prefixed SAT streams inside one record. Another variant precedes the record length with `u32` words `(4, 1)` followed by a `(1, 1, 1)` SAT record. The decoder reports `ironcad/record.header-unrecognized` and `ironcad/record.kernel-unrecognized` (for kernel tag `0x00000001`) or fails with `record.unreadable` (`kernel record at 0 is shorter than its header`), transferring no body.

**Need.** Save one-part and multi-part legacy scenes containing a single block, a cylinder, and a multi-feature part, and compare the record headers, the `(4, 1)` prefix, the third word (`1` versus `2`), and the difference between the two SAT streams inside one record.

### DR-4065B. Legacy `Document Data` header and ASCII unit entries

**Question.** What do the leading `u32` version word, preceding binary fields, and ASCII unit entries of legacy `Document Data` streams encode?

**Known.** `ironcad.md` §4 specifies unit entries using the `ff ff fe <u8> <UTF-16LE>` record-name string encoding. Older `Document Data` streams open with a `u32` version word (`0x11` or `0x14`) followed by binary values and unit entries whose strings use `<u8 length><ASCII bytes>`. Each entry stores an `f64` SI scale followed by a length-prefixed name and abbreviation, and an optional precision string (for example, `Millimeters`, `mm`, precision text, then `Degrees`, `deg`, and `Centimeters`). Because the decoder searches only for `ff ff fe` markers, it reports `ironcad/units.unrecognized` (`the stream holds no unit entry`).

**Need.** Save legacy scenes in millimetres, inches, and centimetres, changing only the length unit and display precision between saves. Compare the version word, header doubles, and ASCII unit entries.

### DR-4065C. Additional compound streams and scenes without `Brep Data`

**Question.** What do the `Facet Data`, `Contents`, `Vba`, and `apc` compound entries store, and how are `.ics` files without a `Brep Data` stream classified and represented?

**Known.** `ironcad.md` §1.1 identifies an IronCAD scene by its root CLSID and the presence of `Brep Data`, `Shape Data`, and `Document Data`, and §1.2 does not list `Facet Data`, `Contents`, `Vba`, or `apc`. Legacy scenes carry empty `Facet Data` and `Contents` streams, a 4-byte `Vba` stream, and an `apc` storage holding a VBA project (`apc/The VBA Project/...`); each unread stream is reported as `ironcad/scene.decode-pending`. Other `.ics` compound files omit `Brep Data` (and `Facet Data`, `Contents`, `Vba`, `apc`) while retaining `Document Data`, `Public Access`, `Shape Contents`, `Shape Data`, `Shared Objects`, `Animation`, `View`, and optional `Image Data`; format detection rejects these files as unrecognized.

**Need.** Save a legacy empty scene, a scene with display facets only or external links, and a scene with a macro project. Compare the root CLSID, presence of `Brep Data`, and payloads of `Facet Data`, `Contents`, `Vba`, and `apc`.
