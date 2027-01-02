# Alibre Design part (`.AD_PRT`, `.AD_SMP`): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

---

An Alibre Design part file is a Microsoft Compound File (CFB). A sheet-metal part (`.AD_SMP`) has the same streams as a part (`.AD_PRT`); the decoder detects both by the streams and not by the file extension. The part body is an ACIS binary stream in the stream `SAB_DATA`. The decoder reads the part geometry from that stream through the shared ASM/ACIS decoders described in [`asm.md`](asm.md). Unknown fields are in [`alibre-open-items.md`](alibre-open-items.md).

## 1. Container

The file is a CFB version 3 file with the signature `D0 CF 11 E0 A1 B1 1A E1`. The directory has a flat root: every entry is a stream, and no storage entry exists below the root. The streams carry no OLE property set.

| Stream | Content |
| --- | --- |
| `SAB_DATA` | The part body as an ACIS binary stream (§2). |
| `STEP_DATA` | The Alibre feature model as STEP Part 21 text (§4). |
| `PROP_DATA` | Document properties. |
| `VERSION` | An XML element with the repository identity, followed by a path and identifiers. |
| `AUTOGRAPH_DATA` | Length-prefixed text records that name the faces of the body and the topology signatures of the history (§4.7). |
| `DESIGN_PARAMETER_DATA` | The names, unit codes, and values of the parameters (§4.4.2). |
| `HOLE_OPERATIONS_DATA` | A short binary record. |
| `EXTERNAL_THREAD_OPERATIONS_DATA` | A short binary record. |
| `CUSTOM_ITEM_PROP_DATA` | A short binary record. |
| `STANDARD_DESIGN_PROP_DATA` | A short binary record. |
| `GLOBAL_PARAMETER_DATA_CACHE` | A short binary record. |
| `LIGHT_CONFIGURATION_DATA` | A short binary record. |

A part holds the streams `SAB_DATA` and `STEP_DATA`. An assembly file holds `STEP_DATA` and a `CONSTITUENTS` stream and holds no `SAB_DATA` stream. The decoder detects a part from the two stream names and reads `SAB_DATA` for the body and `STEP_DATA` for the feature history.

### 1.1 Auxiliary stream content

`DESIGN_PARAMETER_DATA` stores a parameter-name and type table followed by configuration data and parameter values. The parameter names identify the parameters in `STEP_DATA`. The scalar types include length, angle, integer, and unitless real values. The parameter list can be empty.

`HOLE_OPERATIONS_DATA` has an empty form and a populated form associated with `HOLEOPERATION` in `STEP_DATA`. The populated form contains more than a presence flag: changing a hole dimension changes its payload.

`LIGHT_CONFIGURATION_DATA` contains configuration names. Its payload changes when a configuration is added. Configuration names and the configuration list are also stored in `STEP_DATA`.

`GLOBAL_PARAMETER_DATA_CACHE` has a zero-filled empty form. `CUSTOM_ITEM_PROP_DATA` and `STANDARD_DESIGN_PROP_DATA` share an empty form. `EXTERNAL_THREAD_OPERATIONS_DATA` has a separate empty form. These forms do not supply additional feature or parameter content to the IR. The fields that remain uninterpreted are listed in ALB-03.

### 1.2 Empty forms

Five streams hold one constant byte string when they state no content. Every corpus part carries `CUSTOM_ITEM_PROP_DATA`, `STANDARD_DESIGN_PROP_DATA`, `EXTERNAL_THREAD_OPERATIONS_DATA`, and `HOLE_OPERATIONS_DATA`, and every corpus part and assembly carries `GLOBAL_PARAMETER_DATA_CACHE`.

| Stream | Empty form |
| --- | --- |
| `GLOBAL_PARAMETER_DATA_CACHE` | 20 zero bytes. |
| `CUSTOM_ITEM_PROP_DATA` | 12 bytes: `01`, then 11 zero bytes. |
| `STANDARD_DESIGN_PROP_DATA` | 12 bytes: `01`, then 11 zero bytes. |
| `EXTERNAL_THREAD_OPERATIONS_DATA` | 12 bytes: `01 56`, then 10 zero bytes. |
| `HOLE_OPERATIONS_DATA` | 20 bytes: `00 56`, then 18 zero bytes. |

The decoder treats a stream with exactly this form as known, with no model content, and does not list it. Any other length or byte lists the stream. Every corpus file carries these four property and thread forms and the cache form unchanged. `HOLE_OPERATIONS_DATA` holds the 20-byte form in every part without a `HOLEOPERATION`. The two parts with a `HOLEOPERATION` (`box_hole.AD_PRT`, `P03a.AD_PRT`) hold the populated form of §1.3.

### 1.3 Auxiliary stream layouts and streams that remain unread

Four auxiliary streams carry verified document metadata or mirrors of `STEP_DATA`:

- **`PROP_DATA`** is a sequence of records with no header and no count. Each record holds a big-endian 16-bit UTF-8 key, three little-endian 32-bit integers (`flags`, type code, and value count), and that many values: little-endian `i32` for type `10`, big-endian 16-bit length and UTF-8 bytes for type `20`, little-endian `f64` for type `30`, and an empty list for type `-1` with count `0`. Entries with `flags = 1` mirror `STEP_DATA` `PROFILE` pairs (and `HATCHPATTERN` attribute 1 for `Hatch Pattern Name`). `__ConstituentMinorVersions` (`flags = -111`) mirrors the `STEP_DATA` `__ConstituentMinorVersions\…` pairs. Entries with `flags = 0` hold document provenance metadata (`Creation_Time`, `Last_Modification_Time`, `Last_Accessed_Time`, `Creation_Author`, `Last_Modification_Author`, `Last_Accessed_Author`, `Version_Comment`) and equal ASCII byte-count bookkeeping (`TotalSize`, `TransferSize`). The decoder projects the provenance metadata, `__MinorVersionNumber`, and (for parts) `stepFileVersion` into `SourceMeta` attributes, verifies every mirrored entry against `STEP_DATA`, and drops the stream from `alibre/source.streams-undecoded` only when every byte and entry is accounted for.
- **`VERSION`** holds the big-endian 16-bit framed text of §5.3. The decoder projects the document GUID into the root `ProductDefinition`'s `ExternalDocument` (`document_id`) and verifies that the repository GUID is nil, `V3Name` is empty, `Type` is `File`, `<kind>` agrees with the document kind (1 for a plain part, 7 for a sheet-metal part, 2 for an assembly), and the last integer is 1 (ALB-10). The local drive and filesystem path are not projected into the neutral root document. Any other form stays in `alibre/source.streams-undecoded`.
- **`LIGHT_CONFIGURATION_DATA`** begins with a little-endian `u32` equal to attribute 1 of the active configuration, followed by one block per configuration in `STEP_DATA` order: a little-endian `u32` kind (1 for a part, 2 for an assembly), a big-endian 16-bit length-prefixed UTF-8 name, a little-endian `u32` index (attribute 1), a byte flag (1 when configuration attribute 5 is 1, 0 when it is 2), two 4-byte RGBA colour values (matching attribute 11 indices 0 and 2 of `DESIGNPARTCONFIGURATION` in parts, zero in assemblies), and 16 zero bytes. When every entry agrees with `STEP_DATA` and the trailing 16 bytes are zero, the stream adds nothing beyond `STEP_DATA` and is not listed in `alibre/source.streams-undecoded`.
- **`HOLE_OPERATIONS_DATA`** has one known populated form, for a part with one `HOLEOPERATION` whose `SIMPLEHOLE` has no head and a `THROUGHALLENDCONDITION`. The stream is a constant head, 35 little-endian doubles, and a constant tail, 362 bytes in total. Lengths are in centimetres.

  | Part | Content |
  | --- | --- |
  | Head, 41 bytes | `00 56 00 00`; the `u32` values 1, 2, 0, 0, 1, 0; the bytes `01 01 00 00 00`; the `u32` values 2 and 0. |
  | Doubles 0 to 11 | The rows of the identity matrix, then three zeros. |
  | Doubles 12 to 14 | The origin of the `PLANE` of the hole sketch. |
  | Doubles 15 to 17 | The normal of that plane. |
  | Doubles 18 to 20 | The x axis of that plane. |
  | Doubles 21 to 34 | The diameter parameter at doubles 25 and 28, −1 at doubles 24 and 34, and zero in each other place. |
  | Tail, 41 bytes | The `u32` values 1, 0, 2, 2, then 25 zero bytes. |

  The roles of the constants are open (ALB-03). The decoder compares each byte of the head and the tail, and each double with `STEP_DATA` to 1e-12. A stream that agrees adds nothing beyond `STEP_DATA` and is not listed. A stream with another value, or a part with another hole form or a second hole, stays in `alibre/source.streams-undecoded`.

Each stream below stays in `alibre/source.streams-undecoded` when it holds unverified bytes. The decoder assigns no meaning to unread bytes (ALB-03, ALB-10, ALB-21).

| Stream | What the corpus shows | The save that settles it |
| --- | --- | --- |
| `HOLE_OPERATIONS_DATA` (another form than the one above) | The two corpus files hold one through-all hole on a plane with the axes of the part. | Save parts with a counterbored hole, a hole of a stated depth, and two holes, one change at a time, and compare the streams. |
| `PROP_DATA` (unknown keys or mismatches) | Committed `corpus/alibre` files decode and verify cleanly against `STEP_DATA`. | Save one part with a custom document property or a property that differs from `STEP_DATA` (ALB-03). |
| `VERSION` (non-default repository or last integer) | Committed `corpus/alibre` files carry the nil repository GUID, `Type="File"`, empty `V3Name`, matching kind, and last integer 1. | Save a part with a non-nil repository or a second document revision (ALB-10). |
| `LIGHT_CONFIGURATION_DATA` (non-zero tail or colour mismatch) | Committed `corpus/alibre` files mirror `STEP_DATA` configurations with a zero 16-byte tail. | Save a part with two configurations and distinct colours, and compare with `DESIGNPARTCONFIGURATION` (ALB-03). |
| `DESIGN_PARAMETER_DATA` | Read when it matches the parameters of `STEP_DATA` (§4.4.2). | A part with two configurations (ALB-21). |

## 2. The `SAB_DATA` stream

The stream is an ACIS binary stream as [`asm.md`](asm.md) §1 defines for the `ACIS BinaryFile` magic. The four header words are the save-format version (`3300` for ACIS 33.0), the record count, the entity count, and the flags. The three header strings are the product family, the product version string, and the save date. The three header doubles are `scale`, `resabs`, and `resnor`.

### 2.1 Length unit

The model unit is the centimetre: the header `scale` is `10.0` millimetres per unit, and a part's STEP export states the same unit as `SI_UNIT(.CENTI.,.METRE.)`. The shared ACIS binary reader reads every model-space length as centimetres and multiplies it by 10 to obtain millimetres; the decoder does not take the factor from the header. A header that states any other scale is charged as `alibre/header.scale-unverified` (blocking), because the lengths would then be off by the ratio. The resolved tolerance `resabs` is multiplied by 10 in the same way.

### 2.2 Key string

A true flag (`0x0a`) and one short string (`0x07`, one length byte, the bytes) follow the three header doubles. The string is an opaque key. The record stream starts after it.

### 2.3 Identifier table

An identifier in a record name chain or in a payload carries a table suffix. The first use of a name is `name%<u32>`: the name, the byte `0x25`, and a little-endian `u32` that is the table index. A later use is `%<u32>` with an empty name and the index of the first use. The suffix is part of the identifier length byte. The four index bytes can have any value, and they need not be valid UTF-8 (the index 128 is the bytes `80 00 00 00`). Only the name before the `%` must be UTF-8. The decoder resolves every identifier to its name before it frames the record.

A payload string can end with `%<digits>` as ASCII text. The decoder keeps such a string unchanged.

### 2.4 Entity base

Every topology and geometry record starts with four fields: the attribute reference, the entity id integer, one further integer, and the pattern reference. The decoder removes the further integer, which gives the three-field base of [`asm.md`](asm.md) §5.1 and §5.2, and reads the class fields that follow at the offsets of that section. A `body` record stores one integer between the pattern reference and the first-lump reference, and the decoder removes that integer too. The decoder does not change an attribute record, which is a record whose name ends in `attrib` (`name_attrib-gen-attrib`, `TimeStamp-Alibre-attrib`, `StateID-Alibre-attrib`, `Autograph-Alibre-attrib`, `tag-sys-attrib`); it keeps its stored form. The decoder does not interpret the further integer and the `body` integer. In every record of every part of the corpus, the further integer is `-1` and the `body` integer is `0`. The further integer is `-1` in every class (`body`, `lump`, `shell`, `face`, `loop`, `coedge`, `edge`, `vertex`, `point`, `plane`, `cone`, `torus`, `straight`, `ellipse`, `intcurve`, `pcurve`, `spline`), and it equals the entity id integer of its record. Because the values are constant, removing them loses no information, and the decoder does not report it. When a record stores another value, the decoder removes it and reports `alibre/source.record-extensions-unprojected` once for the stream, with the number of records of each kind that deviate.

The `coedge` record stores no integer between the loop reference and the pcurve reference, and the `vertex` record stores no endpoint-index integer. These two forms are the forms of [`asm.md`](asm.md) §7.4, which the decoders of `coedge_pcurve_ref` and `vertex_point_ref` accept.

### 2.5 Records

The stream holds the records `body`, `lump`, `shell`, `face`, `loop`, `coedge`, `edge`, `vertex`, `point`, and the surface and curve classes `plane`, `cone`, `torus`, `straight`, `ellipse`, `intcurve`, `pcurve`, and `spline` with its subtypes. Attribute records of the classes `name_attrib`, `TimeStamp`, `StateID`, `Autograph`, and `tag-sys` hang from entities through the attribute reference. The name chains of these records are `name_attrib-gen-attrib`, `TimeStamp-Alibre-attrib`, `StateID-Alibre-attrib`, `Autograph-Alibre-attrib`, and `tag-sys-attrib`. The `name_attrib-gen-attrib` record of the body holds the string `alibrePartClosedBody%5`. This string is a payload string and not an identifier, so it keeps its `%5` ending (§2.3).

An `edge` record stores the continuity string `unknown` or `tangent`. A `straight` record stores its root point and its direction, and an explicit parameter scale may follow the direction ([`asm.md`](asm.md) §6.3): the parameter of an edge on the line is a multiple of the direction times the explicit scale, or of the direction alone where no explicit scale is stored. A record of a box stores a unit direction and the explicit scale 1. A variable-radius fillet is one `cone` face. Its two boundary edges on the side faces of the box are `straight` curves with `tangent` continuity, whose scale is the length of the generator of the cone for one unit of height (1.019804 for a radius that changes by 2 mm over 10 mm), and whose edge parameters run from 0 to 1 for the height of the box. The two boundary edges on the top and bottom faces are `ellipse` curves. The decoder multiplies the edge parameters of a `straight` curve by the direction length and the scale, so the end points of the curve lie on the vertices of the edge. A side face of a lofted solid rests on a `spline` surface whose subtype is `skinsur`; the record ends with a solved `nubs` surface block and its fit tolerance, which the decoder reads as the face carrier. The cache-fit tolerance bounds this approximation and is separate from the header `resabs`. The two cap faces of the loft rest on `plane` surfaces. A seam edge between two lofted faces has an `intcurve` curve whose subtype `parcur` is in the summary form of [`asm.md`](asm.md) §6.3 and whose first parameter curve is a straight `exppc` pcurve across the support domain. The curve is the isoline of the support at that pcurve. A coedge pcurve selector names the corresponding support slot of the summary `parcur` construction. The edges between a lofted face and a cap face also have `intcurve` curves, and the coedges of a lofted solid reference `pcurve` records. An inline `exppc` pcurve stores a solved two-dimensional B-spline, its parameter-space fit tolerance, and its support surface. A pcurve can also name its construction by a subtype-table reference in the compact `{N}` form. The decoder carries the solved curve as a pcurve entity and the inline fit tolerance as pcurve metadata. For a `helix_int_cur` record that stores the zero vector as its axis, the decoder states the axis of [`asm-open-items.md`](asm-open-items.md) GC-49 and reports `alibre/geometry.helix-axis-assumed` with the count.

The two-section `skinsur` body starts with an integer, three booleans, and the section count 2. Each section starts with four doubles of `-1` and a section parameter, 0 or 1. A `straight` descriptor follows as a position, a vector, and a scalar; an `ellipse` descriptor follows as a position, two vectors, and a scalar. The descriptor scalar is 1. Both forms continue with two optional parameter bounds, a vector, a support surface, a scalar, a law name, and a pcurve slot. The support is `null_surface`, the next scalar is 0, the law name is `null_law`, and the pcurve slot is `null_pcurve`. An integer 0 and an enum 0 precede the solved `nubs` block. Its fit tolerance and six zero array counts close the construction.

The three booleans are false, true, and false. The curve bounds of a descriptor give the start and the end of the section: a `straight` section is the position plus the parameter times the vector, and an `ellipse` section of ratio 1 is the position plus the second vector turned about the first by the parameter, where the first vector listed is the normal and the second is the radius. The solved surface of the loft is linear in `v`, which has the domain 0 to 1: the row of poles at `v` = 0 is the first section and the row at `v` = 1 is the second. The record states no parameterization of the sections. The decoder states a ruled surface between these two rows, with the solved surface as its cache, when the rows of the solved surface are polynomial, the poles between them are on the straight lines between them within the fit tolerance, and each row ends on the section that the record states. Each face of `loft.AD_PRT` passes this test. A `skinsur` record that fails it keeps the solved surface, and the construction stays untyped.

A spring curve (`blndsprngcur`) stores after its solved curve and fit tolerance two supports and two parameter curves. A support can be a `spline` that names a surface of the stream by its subtype-table index. The parameter curve of that support is stated in the parameters of that surface, also when the surface has no decoded carrier. The decoder carries it on the coedge that selects it. In `varfillet_revolve.AD_PRT` the two spring curves of the variable fillet face state the parameter curves `u` = 0 and `u` = 1 with `v` equal to the curve parameter, and these curves lie on the edges of the fillet face of the STEP export.

## 3. Decode

The decoder reports the primary dialect `alibre:cfb-acis-binary`. The kernel dialect follows the save-format word of the `SAB_DATA` header ([`asm.md`](asm.md) §1). Save format major 33 is admitted as `acis:save-format-33`, as the other rows select by major. Only the Alibre host admits this row: every other host reads major 33 as `acis:save-format-binary-other`, unverified. An Alibre save format inside the verified Spatial ACIS bands (217 and 218) is admitted as that band's row, as on any host. Every other Alibre save format, outside those bands, and a header without a readable save-format word, takes the nearest verified Spatial ACIS grammar, is unverified, and decode reports `alibre/source.kernel-dialect-unverified`. Version 33.0 is the only save format that a committed Alibre file declares. No other major is admitted on this evidence. `alibre/source.streams-undecoded` lists every stream other than `SAB_DATA`, `STEP_DATA`, an `AUTOGRAPH_DATA` stream whose records all read (§4.7), a `DESIGN_PARAMETER_DATA` stream that states nothing beyond the decoded parameters (§4.4.2), a verified `PROP_DATA`, `VERSION`, or `LIGHT_CONFIGURATION_DATA` stream (§1.3), and a stream that holds the empty form of §1.2.

Evidence for 33.0. Each of the 28 parts in `corpus/alibre` (`P01a`, `P03a`, `P04d`, `P04e`, `P10a`, `P10b`, `P16a`, `T01a` to `T05c`, `asm_box`, `asm_cylinder`, `box`, `box_hole`, `cone`, `cylinder`, `cylinder_fillet`, `loft`, `smp_box`, `varfillet_forward`, `varfillet_reversed`, and `varfillet_revolve`) declares word `3300`, and each of the 16 assemblies in that directory reads only parts of that save format. For every part:

- The record stream frames to the `End-of-ACIS-data` terminator with no record withheld.
- Every shell is closed: each edge is used twice with opposite senses.
- A part with a STEP twin (`*.stp` of the same stem) has the face count, edge count, surface histogram, volume, and box of its twin (`step_twins.rs`). Twins exist for 23 of the 28 parts; `asm_box`, `asm_cylinder`, `P01a`, `P03a`, and `P16a` have none.
- `box`, `asm_box`, `P01a`, `cylinder`, and `asm_cylinder` have the volume and area that their design values give by arithmetic.

The four skinned side faces of `loft` are ruled surfaces between their two sections (§2.5), and its STEP twin agrees on every count and on the volume. The one surface-to-surface blend face of `varfillet_revolve` is a blend of its two supports with a linear radius law ([`asm.md`](asm.md) §6.3), and its STEP twin agrees on every count and on the volume. No part keeps a surface record verbatim. `P03a` and `P16a` have no twin and rest on framing and closed shells; `asm_box` and `asm_cylinder` have the shape and the arithmetic of `box` and `cylinder`.

What would settle each save format that stays unverified: a part saved by Alibre at that format, committed with its STEP export, whose record stream frames to the terminator, closes every shell, and agrees with the export. A format that no corpus file declares has no such evidence, and the decoder reads it with the nearest verified grammar.

A `SAB_DATA` stream without the ACIS binary magic classifies as `alibre:unknown`, and decode refuses it as an unsupported dialect. A stream with the magic whose header gives no record-stream boundary is given up as a part: decode delivers the design history without the B-rep.

## 4. The `STEP_DATA` stream

The stream is STEP Part 21 text with the schema names `ALIBRE_SCHEMA` and `CONFIG_CONTROL_DESIGN`. It describes the feature model and holds no faces. The `DATA` section holds simple entity instances `#n=NAME(arguments);` and complex entity instances. A parameter is `$` (null), `*` (omitted), an integer, a real, a quoted string, an enumeration or logical `.X.`, a reference `#n`, a parenthesized list, or a typed parameter `NAME(arguments)`. Attribute positions below count from 0. The model unit is the centimetre, and an angle is in radians.

A string states a character outside ASCII by an escape of ISO 10303-21: `\X\B0` is the degree sign, and `\X2\2205\X0\` is the diameter symbol. `''` is one apostrophe, and `\\` is one reverse solidus. A control character in a string or in another token, such as a line end, is not a part of it. The decoder reads names and paths in this form. A string in which a reverse solidus starts no escape is the text of its stored characters. The `DATA` section starts at the keyword `DATA`, not at the same letters in a comment or a string of the header.

A statement that does not read is left out, and the other records are read. `alibre/history.record-unread` names the statements of a part, and `alibre/assembly.record-unreadable` those of an assembly. When two statements state one instance number, the first that reads stands, and each later statement is named with its byte span. A header that does not read is searched for the letters `FILE_SCHEMA` and `DATA;`. The stream is refused when it has no `DATA` section. When the section has no `ENDSEC`, or a string or a comment is not closed, the statements before the break are read and the same loss names the break. An integer outside 64 bits reads as the nearest real number, and `alibre/history.integer-rounded` names the instance when that number is not the stored integer.

A complex entity instance is the external mapping of ISO 10303-21: `#n=(` then the partial records, each `NAME(arguments)`, and `);`. The partial records follow one another with white space between them and no comma. A partial record can have no argument, as in `BOUNDED_CURVE()`. The decoder reads the partial records of a complex instance in stream order. A complex instance has no entity name, so no lookup of a simple entity by name finds it. The parameter count and the nesting limit of a simple instance also apply to a complex instance, and the count covers all of its partial records together. An instance whose parenthesis is not closed, a partial record with no argument list, a comma between the partial records, and an instance with no partial record do not read.

A statement whose lists nest deeper than 16 levels (`MAX_DEPTH`), with more than 65,536 parameters or partial records (`MAX_INSTANCE_PARAMETERS`), or with a string of more than 32,767 octets (`MAX_STRING_OCTETS`) does not read either.

A reference to an instance number that no statement states, or only one that does not read, leaves the other records as they are. `alibre/history.reference-missing` gives the number of such instance numbers and names the first eight, each with an instance that refers to it. A record that needs the instance is reported under its own loss.

The entity families are:

- Product structure: `PRODUCT`, `PRODUCT_DEFINITION`, `DESIGNPARTCONFIGURATION`, `DESIGNWORKSPACE`, `DESIGNPART`.
- Feature history: `DESIGNSTATE`, `DESIGNPARTSTATECONTEXT`, the operation entities of §4.2, and the end-condition entities of §4.5.
- Sketches: `DESIGNSKETCH`, `BLOCKDEFINITION`, `BLOCKPRIMITIVE`, `LINE`, `CIRCLE`, `NODEUV`, `REFERENCEPOINTUV`, `REFERENCEAXISUV`, `REFERENCECIRCLEUV`, `REFERENCEDEPENDENTUV`, `CONSTRAINTPAIRUV`, `CONSTRAINTCONTEXTUV`.
- Parameters and dimensions: `DOUBLEPARAMETER`, `INTEGERPARAMETER`, `ANGLEPARAMETER`, `ANGLEUV`, `PARAMETERTABLE`, `MEASUREMENT`, `LINEARDIMENSION`, `DESIGNDIMENSION`, `DIMENSIONANNOTATION`.
- Document profile: `PROFILE` with `INTEGERVALUEPAIR`, `REALVALUEPAIR`, `STRINGVALUEPAIR`, `BOOLEANVALUEPAIR`, `MEASUREMENTFORMATPAIR`, `FONTDESCRIPTIONPAIR`, and `HATCHPATTERNPAIR` entities.

### 4.1 Geometry entities

| Entity | Attributes |
|---|---|
| `CARTESIAN_POINT` | 1: list of 2 or 3 coordinates. |
| `DIRECTION` | 1: list of 2 or 3 components. |
| `VECTOR` | 1: `DIRECTION`; 2: length. |
| `AXIS1_PLACEMENT` | 1: `CARTESIAN_POINT` origin; 2: `DIRECTION` axis. |
| `AXIS2_PLACEMENT_3D` | 1: origin; 2: `DIRECTION` of the z axis; 3: `DIRECTION` of the x axis. |
| `AXIS2_PLACEMENT_2D` | 1: 2D origin. |
| `PLANE` | 1: `AXIS2_PLACEMENT_3D`. |
| `LINE` | 1: 2D start point; 2: `VECTOR` whose direction is a 2D unit direction. |
| `CIRCLE` | 1: `AXIS2_PLACEMENT_2D` of the centre; 2: radius. |
| `NODEUV` | 1: 2D point of a free sketch point. |
| complex instance of `BOUNDED_CURVE`, `B_SPLINE_CURVE`, `B_SPLINE_CURVE_WITH_KNOTS`, `CURVE`, `GEOMETRIC_REPRESENTATION_ITEM`, `RATIONAL_B_SPLINE_CURVE`, and `REPRESENTATION_ITEM` | A circular arc of a sketch (below). |

A sketch arc is a complex instance with these partial records. `B_SPLINE_CURVE` holds the degree 2, the list of three `CARTESIAN_POINT` control points, the form `.CIRCULAR_ARC.`, and two logicals `.F.`. `B_SPLINE_CURVE_WITH_KNOTS` holds the multiplicities `(3,3)`, the knots `(0.,1.)`, and the form `.PIECEWISE_BEZIER_KNOTS.`. `RATIONAL_B_SPLINE_CURVE` holds the list of three weights `(1.,w,1.)`. The curve is one rational quadratic Bezier span. For a circular arc of half angle *a*, the middle weight *w* is cos *a*, and the middle control point is the intersection of the tangents at the end points. Let *h* be the half length of the chord between the first and the last control point, and *d* the distance from the middle control point to the middle of that chord. Then *w*² is *h*²/(*h*²+*d*²), the radius is *h*·√(*h*²+*d*²)/*d*, and the centre lies on the line from the middle control point through the middle of the chord, at the distance (*h*²+*d*²)/*d* from the middle control point. The arc runs from the first to the last control point. P10a stores the control points (3, 0), (4, 0), and (4, 1) cm with the weights 1, 0.707106781186548, and 1: the arc has its centre at (3, 1) cm, the radius 1 cm, and a quarter turn. A record that is no single span, has other weights or another form, or whose end points do not lie on the circle of the weights is not read as an arc.

The y axis of a placement is the cross product of the z axis and the x axis. A `LINE` ends at its start point plus the direction scaled by the vector length. Sketch coordinates are in the frame of the sketch plane.

### 4.2 States and operations

`DESIGNPARTSTATECONTEXT` attribute 0 lists the `DESIGNSTATE` entities in feature order, and attribute 1 references the last state. A `DESIGNSTATE` holds nine attributes: the name (0), the index (1), the operation entity (2), a logical (3), and attributes 4 to 8, whose meaning ALB-06 records as unknown. The decoder reads the name (0), the index (1), and the operation (2). The index is 0 for the states of the origin, the principal axes, the principal planes, and planar sketches. A state of a modeling feature or a user datum holds its 1-based position among such states. The decoder checks the index against that rule, counting the states of modeling features and user datums in list order, and reports `alibre/history.state-index-mismatch` for each state that disagrees. The feature order is the order of the state list in every case; the index does not reorder it.

| Operation entity | Attributes |
|---|---|
| `DESIGNPOINTOPERATION` | 1: `DESIGNPRIMARYPOINT` (name 1, `CARTESIAN_POINT` 2). |
| `DESIGNAXISOPERATION` | 1: `DESIGNPRIMARYAXIS` (name 1, `AXIS1_PLACEMENT` 2). |
| `DESIGNPLANEOPERATION` | 1: `DESIGNPRIMARYPLANE` (name 1, `PLANE` 2) or `DESIGNASSOCIATEDPLANE` (name 1, `PLANE` 2, `OFFSETPLANEPRODUCER` 3). |
| `DEFINESKETCHOPERATION` | 1: `DESIGNSKETCH`. |
| `EXTRUDESKETCHOPERATION` | 1: boolean selector (0 adds material, 1 removes material); 0: list of `DESIGNDIMENSION`; 2: `DESIGNSKETCH`; 3: end condition (§4.5). |
| `REVOLVESKETCHOPERATION` | 0: list of `DESIGNDIMENSION`; 2: `DESIGNSKETCH`; 3: `OPERATIONTARGETPROXY` of a `DESIGNPRIMARYAXIS`; 7: `AXIS1_PLACEMENT` of the revolution axis; 8: `BLINDANGLEENDCONDITION`. |
| `FILLETOPERATION` | 1: list of `OPERATIONTARGETPROXY`; 2: radius `DOUBLEPARAMETER`, or `$` for a variable fillet; 3: for a variable fillet, a list of one `DOUBLEPARAMETER`, the radius at the start of the edge; 4: for a variable fillet, a list of one `DOUBLEPARAMETER`, the radius at the end of the edge; 5 and 6: two logicals, `.F.` in every specimen. A constant fillet has `$` at attributes 3 and 4. |
| `CHAMFERDDOPERATION` | 1: list of edge `OPERATIONTARGETPROXY`; 2: first distance `DOUBLEPARAMETER`; 3: second distance `DOUBLEPARAMETER` or null; 4: angle `ANGLEPARAMETER` or null; 5 and 6: logical controls; 7: integer control. |
| `HOLEOPERATION` | 2: `DESIGNSKETCH` whose point primitives are the hole centres; 3: `SIMPLEHOLE`. |
| `LOFTOPERATION` | 2: ordered list of the `DESIGNSKETCH` entities of the sections. |
| `SWEEPSKETCHOPERATION` | 2: `DESIGNSKETCH` of the profile; 3: list of the `DESIGNSKETCH` entities of the path. |

`DESIGNDIMENSION` attribute 1 references its presentation, attribute 2 references its `PLANE`, and attribute 3 references its parameter. A `LINEARDIMENSION` presentation repeats that parameter at attribute 2. Attribute 3 references `DIMENSIONANNOTATION`. Attributes 16 and 17 reference two planar `CARTESIAN_POINT` records; attribute 21 references a third planar point. Attribute 18 references `OWNEDAXISUV`, whose attribute 0 references `AXIS1_PLACEMENT`. These are annotation coordinates in the dimension plane. They do not name sketch entities. The points of attributes 16 and 17 are the feet of the dimension: they lie the value of the parameter apart along the axis of attribute 18, at one height *h* over it. The point of attribute 21 lies over the middle of the feet at the height 2*h* (`box`: (0, 1), (1, 1), and (0.5, 2) for the depth of 1). The axis runs along x of the dimension plane, and x runs along the extrusion: the sketch normal, or its reverse where attribute 2 of the end condition is true (`T04a`, `T05a`). The origin of the plane lies on the sketch plane. `DIMENSIONANNOTATION` references a `POINTHOLDERXYZ`, a `COMPOSITEMEASUREMENT`, and two `TEXTBUNDLE` records. The composite measurement (attribute 12 of the annotation) lists one `MEASUREMENT` at attribute 0, which references its `TOLERANCE` (0) and its `MEASUREMENTFORMAT` (1) and holds the measured value in centimetres (2). The measured value equals the value of the parameter in each of the 34 dimensions of the committed files, and each `TOLERANCE` holds only zeros and empty texts.

The first foot lies on a curve of the profile sketch, in the sketch plane, and the second foot lies the depth of the extrusion away along the sketch normal, in each of these 34 dimensions. The feet are thus the points of the body from which the extension lines start. The point of attribute 21 is the only stored point off the line of the feet. The decoder reads it as a point of the dimension line. Whether that point also places the text is open (ALB-26).

The decoder states each linear dimension as two annotations of the IR:

- `alibre:step:dimension#<n>`, where `n` is the record number of the `DESIGNDIMENSION`, is a linear dimension of the feature that lists it. Its nominal value is the parameter, and its direction is the axis of attribute 18 in model space.
- `alibre:step:dimension-presentation#<n>` is the drawing of that dimension in the dimension plane, in millimetres. The feet are its anchors, and the point of attribute 21 is the point of its line. Its font family is the one that both `TEXTBUNDLE` records name. The roles of the other fields of the dimension, annotation, measurement, tolerance, format, text, and font records are not known. The native record of the document settings keeps these records (§4.9).

The decoder reports `alibre/history.dimension-annotation-unmapped` where a dimension record does not read, or where one of these conditions does not hold to 1e-5 mm. The annotations then keep the stored values.

- The feet lie the value of the parameter apart along the axis.
- The third point lies over the middle of the feet.
- The first foot lies on a curve of the profile, in the sketch plane, and the second foot lies over it along the sketch normal. The decoder does not compare the dimension of a revolution, so it reports each one.
- The measured value equals the parameter.
- The `TOLERANCE` holds only zeros and empty texts.
- The dimension plane is a right-handed frame. If it is not, the decoder states the dimension without its drawing.

`SWEEPSKETCHOPERATION` has the attributes `(dimensions, 0, profile, (path), $, $, $, .F., 2, condition, .F.)` in P10a and P10b. The two specimens differ only in the radius of the profile circle, and the sweep record is the same in both. The profile and the path are the only attributes that the records show to name a sketch. Attribute 9 references a `SWEEPENTIREPATHCONDITION` record with no attribute. The meaning of the integers 0 and 2 and the logicals, and of the condition record, is not known (ALB-02). The decoder keeps the attributes under `alibre:step-data-attributes` and the class of the condition record under `alibre:path-condition` in the native options of the sweep.

`LOFTOPERATION` has the attributes `((), 0, (sections), (), 2048, (1.,1.), (0.1,0.1), (0.,0.), (.F.,.F.), 4, .F.)` in `loft`. The meaning of the attributes after the section list is not known (ALB-08). The decoder keeps the attributes under `alibre:step-data-attributes` in the native options of the loft.

The decoder states solid output by exclusion for these exact unread attribute shapes. No thin specimen has been read. A thin form must store wall thickness. A different arity, value, null, or reference leaves the body form unset and reports `alibre/history.body-form-unresolved`. Boolean handling is separate.

| Entity | Arity | Required unread attributes |
|---|---|---|
| `SWEEPSKETCHOPERATION` | 11 | 0 = empty list; 1 = 0; 4, 5, 6 = null; 7 = false; 8 = 2; 9 = an empty simple `SWEEPENTIREPATHCONDITION`; 10 = false |
| `EXTRUDESKETCHOPERATION` | 10 | 1 = 0 or 1; 4, 5, 6, 8 = null; 7 = 2; 9 = false |
| `REVOLVESKETCHOPERATION` | 10 | 1 = 0; 4, 5 = null; 6 = 2; 9 = false |

The reader already reads attribute 0 of extrusion and revolution for dimension annotations, 2 and 3 for extrusion, 2, 3, 7 and 8 for revolution, and 2 and 3 for sweep. Sweep attribute 0 must be an empty list. An extrusion, revolution, loft, or sweep preceded only by datum, sketch, and 3D sketch states creates a new body. When a state before it does not read (`alibre/history.state-unread`), the decoder states no Boolean for it. A chamfer with no second distance or angle uses equal distances. A second distance gives two setbacks. An angle gives a distance-angle chamfer. The chamfer retains all operation attributes as native options and reports `alibre/history.chamfer-settings-unmapped` for its unresolved side and controls.

`OFFSETPLANEPRODUCER` holds an `OPERATIONTARGETPROXY` of the base plane (0) and the offset `DOUBLEPARAMETER` (1). The plane of an associated plane lies at the offset along the normal of the base plane. `OPERATIONTARGETPROXY` attribute 1 references the target: a `DESIGNPRIMARYPLANE`, a `DESIGNASSOCIATEDPLANE`, a `DESIGNPRIMARYAXIS`, or a `TOPOLOGYSIGNATURE`.

### 4.3 Sketches

`DESIGNSKETCH` holds the name (0), the `OPERATIONTARGETPROXY` of the support (1), the `BLOCKDEFINITION` (2), and the `PLANE` of the sketch frame (3). A support that references a plane datum places the sketch on that plane. A support that references a `TOPOLOGYSIGNATURE` places the sketch on a face of the body.

`BLOCKDEFINITION` holds the `BLOCKPRIMITIVE` list (1), the `CONSTRAINTCONTEXTUV` (8), the x axis reference (9), and the y axis reference (10), each a `REFERENCEAXISUV` with the first logical true. `BLOCKPRIMITIVE` holds the list of reference entities of the primitive (0), the geometry entity (1), and the ordinal (3). The sketch entities follow the order of the `BLOCKPRIMITIVE` list. The ordinal is the number by which a lateral face record names the curve that swept its face (§4.7); the decoder takes it where it equals the position of the record in the list, counted from 1, as it does in every committed file.

The reference entities of a primitive are:

- `REFERENCEPOINTUV`: logical (0) true for the sketch origin; point (2); list of `REFERENCEDEPENDENTUV` (3).
- `REFERENCEAXISUV`: logical (0) true for a sketch axis; point (2); `VECTOR` (3). A sketch axis starts at the unit point of the axis and ends at the origin.
- `REFERENCECIRCLEUV`: logical (0); `CIRCLE` (2); list of `REFERENCEDEPENDENTUV` (3).

`REFERENCEDEPENDENTUV` holds a geometry entity (0) and an index (1). Index 0 of a `LINE` is its start point, index 1 is its end point, and index 0 of a `CIRCLE` is its centre. For an arc, index 0 is the centre, index 1 is the `REFERENCECIRCLEUV` of its circle, index 2 is the first control point, and index 3 is the last control point. A `REFERENCEPOINTUV` that depends on a `LINE`, `CIRCLE`, or arc bounds that primitive with the role of the index.

`CONSTRAINTPAIRUV` holds a pair of reference entities (0), the context (1), and a kind (2). The kinds are:

| Kind | Pair | Meaning |
|---|---|---|
| 6 | two `REFERENCEPOINTUV` | The two points coincide. |
| 6 | `REFERENCEAXISUV` of a line, `REFERENCEPOINTUV` of an end point of that line | The point is an end point of the line. |
| 6 | `REFERENCECIRCLEUV` of an arc, `REFERENCEPOINTUV` of an end point of that arc | The point is an end point of the arc. |
| 2 | `REFERENCECIRCLEUV`, `REFERENCEPOINTUV` of its centre | The point is the centre of the circle. |
| 4 | sketch axis, `REFERENCEAXISUV` of a line | The line is parallel to the sketch axis. |

The stored geometry holds each constraint: the points coincide, the line runs along the axis, and the point of kind 2 or 6 lies at the centre or the end of its own curve. The decoder maps a pair only where this is true within 1e-5 mm, the linear tolerance of the body header. A rectangle holds 16 pairs: its four lines store two end points of kind 6 and one axis of kind 4 each, and its corners four pairs of points (`box`).

A pair that the geometry does not hold, a pair of another kind or of other operands, and a constraint entity other than `CONSTRAINTPAIRUV` charge `alibre/history.sketch-constraint-unmapped` with the reason. The sketch and the operations that use it remain readable.

`CONSTRAINTDISTANCEUV` attribute 0 holds two point references. Attribute 2 holds their aligned distance in centimetres. The decoder maps the distance when both points have sketch entities and their separation agrees within 1e-6 mm. An unmapped constraint loss states the record class, pair-kind code, and reader reason.

#### 4.3.1 Spatial sketches

A spatial sketch state has a position in the modeling feature index sequence (§4.2). `DEFINESKETCHXYZOPERATION` attribute 1 references `DESIGNSKETCHXYZ`. The design sketch holds its name at attribute 0 and a `SKETCHXYZ` at attribute 1. `SKETCHXYZ` holds its ordered `FIGUREPRIMITIVEXYZ` list at attribute 1 and a `CONSTRAINTCONTEXTXYZ` at attribute 4. A figure primitive holds its `REFERENCEPOINTXYZ` list at attribute 1 and its geometry at attribute 2. `REFERENCEPOINTXYZ` attribute 2 references a three-coordinate `CARTESIAN_POINT`.

`LINEXYZ` holds its start `CARTESIAN_POINT` at attribute 1 and its `VECTOR` at attribute 2. The vector holds its `DIRECTION` at attribute 1 and its length at attribute 2. The end is the start plus the direction times the length. Coordinates and lengths are in centimetres. Spatial sketch coordinates use the definition frame. The decoder projects the lines and reference points into a spatial sketch in millimetres. The owning feature carries the state name; the native option `alibre:sketch-name` preserves the design-sketch name. Other geometry records charge `alibre/history.spatial-sketch-geometry-unmapped` with their record class. The constraint context holds its constraint list at attribute 0; each constraint charges `alibre/history.spatial-sketch-constraint-unmapped` with its record class.

### 4.4 Parameters

`DOUBLEPARAMETER` holds the name (0), the equation text or the empty string (1), a GUID or null (2), the unit code (5), and the value (11). The unit code is 0 for a length, and the value is in centimetres; the unit code 3 is a unitless real, and its value is unscaled. `INTEGERPARAMETER` holds the same attributes, with the unit code 2 and an integer value (11). `ANGLEPARAMETER` holds the name (0), a GUID or null (2), the unit code 1 (5), and the `ANGLEUV` of the value (11), whose attribute 0 is the angle in radians. `PARAMETERTABLE` attribute 0 lists the parameters of the part. A parameter name starts with `D` for a distance, `R` for a radius, and `A` for an angle.

An equation is the name of another parameter, optionally followed by `/` and a positive number. `smp_box` stores both forms: `AD_Thickness` and `AD_Thickness/2`. The number has no unit. The value (11) is the evaluated equation, and attribute 6 repeats the text of attribute 1.

The decoder translates an equation into an expression over the parameters when the expression, evaluated over the stored values, gives the stored value: a length within the document's linear tolerance, an angle within its angular tolerance, and another number within 1e-9 (relative above a magnitude of 1). It reads `+`, `-`, `*`, `/`, a leading sign, and parentheses as ordinary arithmetic: `*` and `/` bind before `+` and `-`, and operators of one rank evaluate from the left. A text that holds more than either of the two forms above charges `alibre/history.parameter-equation-assumed`. A parameter whose attributes 1 and 6 hold different texts charges the same code, and attribute 1 is read. A parameter with a text at attribute 6 alone charges `alibre/history.parameter-equation-unmapped`.

Every other equation keeps its text, with each operand that names one parameter as a reference, and the stored value. A name that a `(` follows, and a name joined to a number or to a mark that is no operator, parenthesis, or comma (`2mm`, `Part.A`), is no operand. `alibre/history.parameter-equation-unmapped` gives the text and the reason: a function call, a mark or unit that is not read, a name that no parameter or two parameters hold, a text that is not one expression of at most 64 levels, operands that differ in quantity, a value that differs from the stored value, or an equation that depends on its own parameter. The last form states no reference.

### 4.4.1 Sheet-metal parameters

A sheet-metal part (`.AD_SMP`) holds its sheet-metal settings as parameters of the `PARAMETERTABLE`, in the part's own `STEP_DATA`:

| Parameter | Entity | Meaning |
|---|---|---|
| `AD_Thickness` | `DOUBLEPARAMETER` | The sheet thickness. |
| `AD_GlobalBendRadius` | `DOUBLEPARAMETER` | The default bend radius; the equation is `AD_Thickness/2` by default. A radius of 0 is a sharp bend. |
| `AD_MinimumBendRadius` | `DOUBLEPARAMETER` | The least bend radius; the equation is `AD_Thickness/2` by default. |
| `AD_BendReliefDepth` | `DOUBLEPARAMETER` | The bend relief depth; the equation is `AD_Thickness` by default. |
| `AD_BendReliefWidth` | `DOUBLEPARAMETER` | The bend relief width; the equation is `AD_Thickness/2` by default. |
| `AD_MINIMUM_RIP_WIDTH` | `DOUBLEPARAMETER` | The least rip width. |
| `AD_KFactor` | `DOUBLEPARAMETER` with unit code 3 | The unitless K-factor of the bend allowance. |
| `AD_BendReliefType` | `INTEGERPARAMETER` | The bend relief type code. |

A part with a parameter named `AD_Thickness` is a sheet-metal part, and a part without one is not.

### 4.4.2 The `DESIGN_PARAMETER_DATA` stream

The stream repeats the parameters of the `PARAMETERTABLE`. All integers and doubles are little-endian.

| Field | Content |
| --- | --- |
| `u32` | The parameter count *n*. |
| *n* entries | A zero byte, a `u8` name length, the name, and a `u32` unit code. |
| `u32` | 1 (ALB-21). |
| `u32` | 0 (ALB-21). |
| *n* values | One for each entry, in entry order. The unit code gives the type. |

| Unit code | Value |
| --- | --- |
| 0 | A length: a double in centimetres. |
| 1 | An angle: a double in radians. |
| 2 | An integer: a 32-bit integer. |
| 3 | A unitless real: a double. |

A name is the parameter name in upper case: `T04a` states `DEPTH5` for the parameter `Depth5`. The unit code of an entry is attribute 5 of the parameter record (§4.4). The entry order is not the record order of `STEP_DATA`: `varfillet_revolve` lists `D2`, `D1`, `A1` here and `A1` first there. A part without parameters stores the count 0 and the two integers, 12 bytes (`P10a`, `P10b`). The stream holds the full double, and `STEP_DATA` writes 15 significant digits of it. The stream states no equation and no GUID. `box` states the length `D1` of 1 cm. `varfillet_revolve` states the angle `A1` of π/2. `smp_box` states the integer `AD_BENDRELIEFTYPE` of 1 and the unitless `AD_KFACTOR` of 0.33.

The parameters, their expressions, and the feature dimensions that they drive come from `STEP_DATA` (§4.4). The decoder reads this stream only to compare it. When each entry names one decoded parameter, without regard to ASCII case, with the same unit and a value within a relative 1e-12, the stream adds nothing to the model. In all other cases, `alibre/source.streams-undecoded` lists it.

### 4.5 End conditions and holes

| Entity | Attributes |
|---|---|
| `BLINDENDCONDITION` | 2: logical, false for the sketch normal and true for its reverse; 3: depth `DOUBLEPARAMETER`. |
| `BLINDANGLEENDCONDITION` | 1: angle `ANGLEPARAMETER`. |
| `THROUGHALLENDCONDITION` | The feature continues through the body. 2: logical, not proven (ALB-06). |
| `SIMPLEHOLE` | 1: list with the diameter `DOUBLEPARAMETER`; 2: end condition. |

An extrusion starts on the sketch plane and ends at the depth along the sketch normal. For an extrusion with a `THROUGHALLENDCONDITION`, the decoder reads attribute 2 as the direction flag of a `BLINDENDCONDITION`, or as false where it is no logical, and reports `alibre/history.direction-flag-assumed` (ALB-06). A revolution turns the sketch about the revolution axis through the angle. A loft joins its sections in list order. A fillet applies the radius to the edges that its targets name. A variable fillet gives the radius at the start of the edge and the radius at the end of the edge, and no attribute read states how the radius changes between them ("Variable fillet radius law", below). Attribute 3 is the radius at the end of the edge at the sketch plane: exchanging the two radius parameters between attribute 3 and attribute 4 exchanges the radii at the two ends of the edge.

`COUNTERBOREDHOLE` attribute 1 holds three parameter references. Attribute 2 references the end condition. The decoder reads the parameters as bore diameter, recess diameter, and recess depth, and keeps each reference in its IR dimension. It reports `alibre/history.hole-shape-assumed` for this order (ALB-15).

### 4.6 Decode

The decoder reads one feature for each state in state order and maps it to the design layer of the IR: the origin, axes, and planes to datums, an associated plane to an offset plane, a sketch to a placed sketch with its line, circle, and point entities, and the extrusion, revolution, fillet, hole, loft, and sweep to their operations. A sketch arc is a planar arc entity, counterclockwise from its start angle to its end angle about its centre. A clockwise stored arc has its end points swapped, and the roles of its two end points follow. A sketch geometry record that is not a line, circle, point, or single-span circular arc is reported by `alibre/history.sketch-geometry-unmapped` with the record number and the names of its partial records. The same code reports a circle whose radius is not positive; the sketch keeps its other entities. `alibre/history.sweep-sketch-unresolved` names the role, record number, and record class of each sweep profile or path whose sketch state does not read. A `DESIGNSKETCHXYZ` path whose primitives all hold `LINEXYZ` geometry selects the spatial line entities in primitive order. A path with another geometry class retains this loss. A sweep is a design sweep with the sketch of the profile as its section and the path sketches, in list order, as its path; it has no guide. The operation records of a loft and a sweep state no control that the decoder reads, so the decoder keeps their attributes as native options and states the controls that the stored faces prove (see below). `alibre/history.loft-settings-unmapped` and `alibre/history.sweep-settings-unmapped` report the attributes that the history does not map, together with what the faces show. A variable fillet has a variable radius with a station at the start of its edge chain and a station at the end, each bound to its parameter; a variable fillet with a list at attribute 3 or 4 that does not hold exactly one parameter is kept as a native feature and reported by `alibre/history.operation-unmapped`. A parameter is a design parameter in millimetres, radians, or unitless, or an integer parameter, and an operation refers to it by dimension. A parameter whose equation gives the stored value has a neutral expression with a reference to each named parameter; the value is the cached value. Any other equation keeps its text and is reported by `alibre/history.parameter-equation-unmapped` (§4.4), and the parameter keeps its value. The decoder converts centimetres to millimetres. A hole takes every point primitive of its sketch as a centre, and a hole whose sketch has no point is reported by `alibre/history.hole-position-unresolved` with the feature name. A parameter GUID is the source setting `alibre:guid` of the design parameter. A part with an `AD_Thickness` parameter has one sheet-metal rule in its design: the rule's scope is the root product definition, its id is `alibre:step:sheet-metal-rule#` and the record number of `AD_Thickness`, and its thickness, bend radius (`AD_GlobalBendRadius`), relief width and depth, and K-factor allowance are bound to the design parameters of those names. The minimum bend radius, the minimum rip width, and the relief type are the native options `alibre:minimum-bend-radius`, `alibre:minimum-rip-width`, and `alibre:bend-relief-type` of the rule, bound to their parameters. The relief type code has no mapped relief shape, and `alibre/history.sheet-metal-settings-unmapped` reports it; the same code reports a sheet-metal parameter that is not of its expected kind: a length that is no positive length, an `AD_KFactor` that is not unitless, an `AD_BendReliefType` that is no integer, or a minimum bend radius or rip width that is no length. Such a setting is not projected. A part without an `AD_Thickness` parameter has no rule. The decode reports `alibre/history.edge-selection-unresolved` for a fillet whose topology signatures do not all resolve to an edge between two named faces (§4.7), `alibre/history.face-selection-unresolved` for a sketch on a face whose signature does not resolve to a face of the body in the plane of the sketch, `alibre/history.dimension-annotation-unmapped` for unresolved dimension annotation presentation or an unread dimension record, `alibre/history.variable-fillet-direction-assumed` for a variable fillet whose start vertex does not resolve, `alibre/history.variable-fillet-law-unproven` for a variable fillet whose blend does not prove how the radius runs between its ends, and the other `alibre/history.*` codes for records that no feature maps. The `subType` pair of the document profile sets the kind of the root product definition (§4.9). The other entities of the document profile are in `alibre/history.presentation-unmapped`. A record that a `PARAMETERTABLE` lists and that does not read as a parameter is reported by `alibre/history.record-unread`, and the other parameters are kept. A state that does not read is reported by one `alibre/history.state-unread` with the count and the first examples, and the features that read are kept. The decoder keeps no parameter that only an unread state names, and no other loss of that state except `alibre/history.sweep-sketch-unresolved`; the features that depend on an unread state are unread too. A `STEP_DATA` stream that does not read as Part 21, whose state list does not read, or whose history does not project, leaves the body intact and reports `alibre/history.stream-unread`; a resource limit still refuses the decode.

#### Loft and sweep settings that the faces prove

The decoder compares the stored faces with the sections of a loft and with the profile and the path of a sweep. It states a setting only when the faces prove it, and marks each such field as derived. The comparison applies when the loft or the sweep is the only feature of the part that makes or changes a body, every state reads, and the part stores one body. Two lengths agree within the resolution of the file plus the fit tolerance of the face. When the comparison does not apply or does not agree, the settings stay unset and the loss states the reason.

**Loft.** The decoder compares a loft of two planar sections. The body must have one flat face on the plane of each section, and spline side faces whose borders lie on the curves of the sections and which close round the sections. A side face is a B-spline surface with one row of poles for each pole along the section. The derivative across the border on a section is a B-spline along that section, and its coefficients are the differences of the first two poles of the rows times a constant. If all these differences have one property, for example the direction of the section normal, the derivative has it along the whole section.

| Side faces | Stated |
|---|---|
| Each row of poles is a straight line with evenly spaced parameters, and the lines have different directions. | The loft is ruled, and both sections have a free condition. |
| The same, and all lines have one direction. | The loft is ruled. An end condition along that direction gives the same faces, so no section condition is stated. |
| Not straight, and the derivative is normal to the plane of a section along the whole section. | The loft is not ruled, and that section has a normal condition with an angle of zero and no weight. The loss gives the least and the greatest length of the derivative in millimetres, for a loft parameter from 0 to 1, and as multiples of the distance between the planes of the sections, where they are parallel, and of the length of the curves of the section. |
| Not straight, and the derivative has one direction that is not normal to the plane. | The loft is not ruled. Two equal sections with no condition at that end give the same direction, so no condition is stated for that section. |
| Not straight, and the direction of the derivative changes along the section. | The loft is not ruled, and no condition is stated for that section. |

A loft that is not straight also has the native style `alibre:not-straight`, so a writer cannot replace it with a plain loft. The points where the edges between the side faces meet the two sections are the native option `alibre:loft-joints`: one list of two points, in millimetres, for each edge. The loft has the native coupling mode `alibre:loft-joints` when one of these points is no end of a curve of its section, or when an edge goes to a curve end of the last section that is not the nearest one, with the two sections centred on each other. The end of a full circle is its point at angle 0 of the sketch.

In `loft.AD_PRT` every row of poles is straight, and the lines have different directions. The derivative at each section is thus the vector to the matching point of the other section. It is not normal to a section plane, and no end condition shapes the faces. The corner (10, 10) of the square goes to the point (8, 0) of the circle, where the circle starts. The other three corners go to the nearest points of the circle, at 135, 225, and 315 degrees. Between these points the side of the square and the arc of the circle progress in equal ratio. The matching sets the volume: the exact ruled solid with the stored matching has 5833.99 mm³, with every corner at its nearest point 5927.75 mm³, and with the corners at 0, 90, 180, and 270 degrees 5365.20 mm³. The STEP export has 5834.04 mm³.

**Sweep.** The decoder carries points of each profile curve along the path as a section that keeps its angle to the path, does not twist, and does not change its size. At a sharp corner it turns the section onto the next curve about the line through the corner normal to both curves. Each profile curve on each path curve must lie on one stored face, and a flat face must hold the section at each end of an open path. Each stored face must serve once. A path must have a free end on the plane of the profile, or close there, and must not branch or start along that plane. On a closed path the section must come back to its start, and the body has no end faces. A full circle starts at the point nearest to the profile of the two where it meets that plane. No specimen has a closed path. A plane, sphere, torus, or circular or elliptic cylinder or cone is compared.

| Path and profile | Stated |
|---|---|
| All sweeps that agree | A taper of zero, and an extent of the whole path along its direction. |
| The path turns. | The section follows the path. On a straight path a section with a fixed orientation gives the same faces, so no orientation is stated. |
| The profile has a curve that is not a circle or an arc centred on the path, or its plane is not normal to the path. | A twist of zero. Circles and arcs that are centred on the path and normal to it stay on the same surfaces when the section turns, so they do not show a twist. |
| The path has a sharp corner. | A mitred corner, because the faces of the two path curves meet with no face between them. No specimen has a sharp corner. |

In P10a and P10b the faces are a cylinder on each line, a torus on the arc, and a flat cap normal to the path at each end, all with the radius of the profile circle. The section keeps its angle to the path and its size, and the sweep uses the whole path. The circle is centred on the path, so the faces do not show a twist. The path is smooth, so the faces do not show how a corner is made.

### 4.7 Topology signatures

An `OPERATIONTARGETPROXY` of a fillet or of a sketch on a face references a `TOPOLOGYSIGNATURE` whose attribute 0 is a text `#<n>`. The number is the number of a signature record of the `AUTOGRAPH_DATA` stream.

The stream is a sequence of records, each a 32-bit little-endian length followed by that many bytes of text, with no header. A record is a face record `#<n>{512,0,<s>,0,<k>,<code>[,<d>...]}`, a fillet-face record `#<n>{512,<i>,<s>,0,7,F[{513,0,0[#<a>][#<b>]}]}`, a piece record `#<p>{512,0,<s>,0,1[#<w>]}`, or a signature record `#<n>[<target>]`. The face, fillet-face, and piece records number their records together, and the signature records number theirs separately. In a face record, `s` is the state of the feature that made the face, `k` is the kind of that feature (a face record of a constraint, §5.2.1, is compared with `k` as stated), and `code` is `LF`, `FF`, or `BF`; each number `d` that follows is the source's discriminator among the faces of equal code. The one number of an `LF` record of an extrusion or a revolution is the ordinal of the `BLOCKPRIMITIVE` (§4.3) of the profile sketch whose curve swept the face. The list of text numbers at attribute 8 of `DESIGNSKETCH` holds the same numbers in another order, and a position in that list does not name the curve: in `box.AD_PRT` the list is `('4','1','3','2')`, and the face of `LF,1` lies on the curve of ordinal 1. The kind `k` is 3 for an extrusion, a cut, and a hole, 5 for a revolution, 7 for a fillet, 9 for a loft, and 1 for a piece record. An extrusion's `FF` record names the cap on the plane of the sketch and its `BF` record the cap at the far end of its span, whichever way the extrusion runs: a reversed extrusion stores its `FF` record on the sketch plane and its `BF` record on the far side of that plane. An extrusion that starts on a face of the body stores no `FF` record, because its first cap joins that face. A partial revolution stores `FF` on its angle-zero cap and `BF` on its end-angle cap. A loft stores `FF` on its first section cap and `BF` on its last section cap. In a fillet-face record, `i` is the position of the edge among the edges of the fillet, counted from 0, and a fillet of several edges stores one fillet-face record and one signature record for each edge. The target of a signature record is a face record `#<f>`, or an edge `{513,0,0[#<a>][#<b>]}` between the face records `a` and `b`.

A face of `SAB_DATA` names its face record by its `Autograph-Alibre-attrib` attribute, whose last value is the text `[#<n>]`, and holds its state in the last value of its `StateID-Alibre-attrib` attribute. The state is the index that the `DESIGNSTATE` of the feature stores (§4.2). An extrusion stores `LF` records for the faces swept from the sketch, and the `FF` and `BF` records; a hole adds `LF` records of its own state.

A face record resolves to a face of the body where exactly one face carries it, the state of the record equals the state of that face, the state is the index of a feature of the history, the record holds at most one discriminator, and no later feature split the face (below). The face has the name `Generated` of that feature. For an `LF` record of an extrusion or a revolution whose number is the ordinal of a line or a circle of the profile sketch, the name states that sketch entity as its generator and no index. Every other record states its discriminator as the index of the name, and no generator: the record of a hole wall, whose number such as 65537 is no ordinal, and the record of a face whose curve is an arc, for which no committed file shows the relation (ALB-07). The role is `Start` for the `FF` record, `End` for the `BF` record, and `Side` for an `LF` record of an extrusion (a record of kind 3 whose feature is an extrusion), `Start` for the `FF` record and `End` for the `BF` record of a revolution (kind 5) or a loft (kind 9), and `alibre:LF`, `alibre:FF`, or `alibre:BF` for the remaining records. The name table of the design states the name of the face with the record as its native name. Two records that state one name name no face. A face that a later feature only trims is still one face with its record, and resolves.

A face that a later feature splits into several faces stores `[#<n>#<p>]` as its `Autograph-Alibre-attrib`: the face record it was split from, then the piece record of the split. The face keeps its state. The piece record `#<p>{512,0,<s>,0,1[#<w>]}` has the state `s` of the feature that split the face, and `w` is the face record of that feature which bounds the piece, whose state is also `s`. A face split twice stores both piece records in order. The name of a piece is `Split` of the name of the record it was split from, by the feature of the piece record's state, with the discriminator of the face record `w` as the piece, and the name table states it with the records as its native name. A face record that has pieces names no single face in the finished body. For a sketch or edge selection anchored at `Anchor::Input` of a feature strictly between the feature that created the face and the earliest feature that split any of its surviving pieces, where every surviving piece carries the same creating state, has valid piece records, and (for a sketch) lies in the sketch plane, the signature resolves to the unsplit `Generated` face name. At or after the earliest split, a signature whose target is that record does not resolve, whether it selects the face of a sketch or a side of a fillet edge.

A signature whose target is a face resolves a sketch on a face. The pick is the name of the face, which the name table of the design gives to the face of the body (or the unsplit `Generated` face name when every split occurred strictly after the sketch), and the sketch placement lies on that face: the face must be planar, hold the origin of the sketch, and have the normal of the sketch along its own. A hole whose sketch lies on a face starts at the same face.

A signature whose target is an edge resolves a fillet edge. The fillet replaces the edge it rounds with its own face, so the edge is not an edge of the finished body. The pick is the name of an edge `Bounded` by the names of the two faces beside it, and it names no entity of the body. A fillet-face record states the same edge. It resolves to a face of the body where exactly one face carries it, its state equals the state of that face, that state is the index of a feature of the history, and no later feature split the face. The face is the blend that the feature made in the place of the edge.

A signature that does not resolve keeps its text as the native selection of an unread selection, and the decode reports `alibre/history.edge-selection-unresolved` or `alibre/history.face-selection-unresolved` for that selection alone; for a sketch on a face that a later feature split, the report states the number of faces the face was split into.

### 4.8 Display units

`MEASUREMENTFORMATPAIR` attribute 0 names a format role; attribute 1 references a `MEASUREMENTFORMAT`. The role `Distance Format` selects the primary length display. `MEASUREMENTFORMAT` attribute 0 lists its `MEASUREMENTSEGMENTFORMAT` records. The role `Angle Format` selects the angle display. A single segment states its unit by the suffix at attribute 6 and the scale at attribute 10, which is the unit in millimetres or radians:

| Suffix | Scale | Unit |
|---|---|---|
| `"` | 25.4 | inch |
| `mm` | 1.0 | millimetre |
| `\X\B0`, the ISO 10303-21 escape of the degree sign | 0.0174532925199433 | degree |

Each committed part and assembly, for example `box` and `M01a`, holds the inch segment as `Distance Format`, the millimetre segment as `Dual Distance Format`, and the degree segment as `Angle Format`. Attribute 0 is 10 for a length and 1 for an angle. `MEASUREMENT` attribute 1 references the format used by a dimension. The display units are independent of the storage units, the centimetre and the radian.

The display units are the authoring units of the definition. No record states a unit for one parameter. A parameter without an equation has the literal of its value in the display unit, else in the storage unit, with the shortest decimal that gives the 15 stored digits: the angle `A1` of `varfillet_revolve` is `90[deg]`. A unitless real, an integer, and a number in an equation have no unit. A `DOUBLEPARAMETER` with a unit code other than 0 and 3 is read as a length in centimetres, and `alibre/history.parameter-unit-assumed` names it.

The other fields of the measurement formats stay in the native record of the document settings (§4.9).

### 4.9 Document profile

`PROFILE` lists value pairs, each named by its first attribute. `INTEGERVALUEPAIR`, `REALVALUEPAIR`, `STRINGVALUEPAIR`, and `BOOLEANVALUEPAIR` hold one value. `MEASUREMENTFORMATPAIR`, `FONTDESCRIPTIONPAIR`, and `HATCHPATTERNPAIR` refer to a `MEASUREMENTFORMAT`, `FONTDESCRIPTION`, or `HATCHPATTERN`. An assembly lists its pairs in more than one `PROFILE`.

The 44 committed files give these results.

- `subType` has a value that the corpus ties to the document kind. It is 1 in every `.AD_PRT` file, 2 in every `.AD_ASM` file, and 4 in `smp_box.AD_SMP`. A `subType` of 1 or 4 gives the root definition the kind part, and a `subType` of 2 gives it the kind assembly. The decoder sets the kind only when the definition has none. Another value gives no kind.
- `name` holds a different value in each file. In 41 files it equals the file name without its extension, and in each committed file it equals attribute 1 of `PRODUCT`. The decoder sets `source_name` on the root definition from `PRODUCT` attribute 1, and projects non-empty `description` and `number` pairs into `description` and `part_number`.
- Each assembly lists pairs named `constituents\…` and `__ConstituentMinorVersions\…`, one for each repository entry. They differ in each assembly. §5.3 gives the component references.
- `Density`, `Density Distance Units`, `Density Mass Units`, and `Use Density Material` are in the 27 `.AD_PRT` files and `smp_box.AD_SMP`, and have the same value in each.
- `M05a.AD_ASM` is the only file with the drawing pairs (`Annotation …`, `Broken View …`, `Datum Target Arrow Style`, `Detail View Font`, `Hatching Start Offset`, `Hole Callout X Format`, `Intersection Decorator …`, `Linear Pattern Centers ID`, `PCD …`, `Rotate Linear Pattern Centers`, `Section View Font`, `Show Linear Pattern Centers`, `Show Pitch Circle Diameters`, `Show Tangent Center Marks`, `View Scale Note …`) and `snapshot_outdated`. Each has one value.
- Every other pair is in all 44 files and has the same value in each file. The corpus does not show what each of them controls. The decoder maps only the display units (§4.8) and `Face Color` (below):
  - Distance and angle: `Distance Units` 3, `Angle Units` 0, `Mass Units` 0, `Distance Precision` 3, `Angle Precision` 2, `Dual Distance Units` 0, `Dual Distance Precision` 3, `Dual Angle Untis` 3, `Dual Angle Precision` 2, `Dual Placement` 1, `Distance Increment V7` 0.254, `Angle Increments` 0.0174532925199433, `Auto Explode Distance` 0.1, `Segments Per Circle` 60, `Segment Format` 0. `Default Units` is `cm`; the decoder reads it for the workspace of an assembly only.
  - Measurement format: `Distance Format`, `Volume Format`, `Angle Format`, and `Dual Distance Format`, each with one `MEASUREMENTFORMAT`. §4.8 maps the display unit of `Distance Format` and `Angle Format`; the other controls stay unmapped.
  - Dimension display: the booleans `Text Size In Points`, `Show Dimension Units`, `Show Leading Zero`, `Trailing Zeros Status`, `Show Dual Dimensions`, `Dual Show Leading Zero`, `Dual Trailing Zeros Status`, `Show Negative Ordinate Values`, `Enable Circular Center Line Dimension`, `Show Circular Center Line Dimension As Diametric`, `Dimension Show Parenthesis`, and `Tolerance Hide Sign on Zero Values`; the sizes `Text Size`, `Arrow Length`, `Arrow Width`, `Arrow Second Length`, `Arrow Second Width`, `Dimension Line Overshoot`, `Extention Gap`, `Extention Overshoot`, `Shoulder Length`, and `Text Gap`; the codes `Arrow Style`, `Arrow Second Style`, `Dimension Annotation Placement`, `Dimension Line Placement`, `Diametric Dimension Option`, `Chamfer Dimension Format Key`, `Chamfer Dimension Separator Key`, `Chamfer Dimension Annotation Placement Key`, `Default Dimension Style Id`, and `Default Dimension Style Name`; the symbols `Diameter Symbol`, `Radius Symbol`, `THRU Symbol`, `MIN Symbol`, and `MAX Symbol`.
  - Tolerance: `Tolerance Type`, `Fit Tolerance Display`, `Tolerance Lower Value`, `Tolerance Upper Value`, `Tolerance Lower Angle Value`, `Tolerance Upper Angle Value`, and the four `Fit Tolerance … Value` strings.
  - Font: `Dimension Text Font` and `Tolerance Font`, each with one `FONTDESCRIPTION`.
  - Hatch: `Hatch Pattern` with one `HATCHPATTERN`, `Hatch Category`, `Hatching Scale`, `Hatching Angle`, `Hatching Color`, and `Hatching Line Weight`.
  - Appearance and display: `Face Color`, `Edge Color`, `Face Reflectivity`, `Use Adaptive Meshing`, `Design Cosmetic Thread Display`, and `RealTimeFeaturePreview`.
  - Document: `secureObjectType`, `Locale ID`, `Country Code`, `codepage`, `__MinorVersionNumber`, `description`, `number`, `Version_Comment`, and `stepFileVersion`.

A pair that is constant in the corpus can have another value in a file that the corpus does not hold.

The decoder keeps the document settings in one native record, `alibre:model:document-settings#root` of the arena `document_settings`. Its field `records` holds the text of one entity for each record number. The entities are each `PROFILE`, `DESIGNPARTCONFIGURATION`, and `PRODUCTVERSION`, each entity that these reach through references, and the entities of each dimension that hold no geometry (§4.2). The record leaves out the pairs named `constituents\…` and `__ConstituentMinorVersions\…`: they repeat the component references of §5.3 with the path on the drive of the author. CADIR has no neutral field for a style table or an application setting, so the settings have no other form. An export that leaves the record out reports it.

`Face Color` is a signed 32-bit integer with the bytes alpha, red, green, and blue from the high end. It is −1973791 (`FF E1 E1 E1`) in each file. In a part, attribute 11 of the active `DESIGNPARTCONFIGURATION` repeats it at index 0. The STEP export beside a committed part styles its solid with the same colour, 225/255 in each channel. The decoder states an opaque colour that both records hold as the appearance of the root definition of the part. No evidence shows what the `Face Color` of an assembly colours, or what `Edge Color` (index 2 of attribute 11) colours, and these stay in the native record (ALB-22).

The decoder reports `alibre/history.presentation-unmapped` in these cases:

- A `PROFILE` lists an entry that is no named pair, or states two values for one name.
- The `Face Color` pair of a part differs from the colour of its active configuration, or is not an opaque colour of four bytes. The part then has no appearance.
- A part has more than one configuration. Only the active one decodes.
- An attribute of a `DESIGNPARTCONFIGURATION` after index 7, other than the colours at index 11, holds content. Each such attribute is an empty text, an empty list, or a list of null in the committed files.

## 5. Assemblies (`.AD_ASM`)

An Alibre assembly is a compound file of the same kind as a part. It holds no `SAB_DATA` stream and no geometry: it places component files, each a part or another assembly, and the components hold the bodies.

### 5.1 Streams

| Stream | Content |
| --- | --- |
| `STEP_DATA` | The assembly as STEP Part 21 text in the Alibre schema (§5.2). |
| `CONSTITUENTS` | The component references as framed text records (§5.3). |
| `PROP_DATA` | Document properties. |
| `VERSION` | An XML element with the repository identity, followed by a path and identifiers. |
| `GLOBAL_PARAMETER_DATA_CACHE` | 20 bytes of zero (§1.2). |
| `LIGHT_CONFIGURATION_DATA` | Configuration names and auxiliary fields (§1.1). |

The decoder detects an assembly from the streams `CONSTITUENTS` and `STEP_DATA` and the absence of `SAB_DATA`, and reports the dialect `alibre:cfb-assembly`, admitted, with no kernel layer.

### 5.2 Assembly entities in `STEP_DATA`

The stream follows §4. Lengths are in centimetres, the API unit of Alibre; the decoder multiplies them by 10 and states millimetres. Attribute positions count from 0.

| Entity | Attributes |
| --- | --- |
| `DESIGNASSEMBLY` | 1: the origin datums; 18: `PRODUCT`; 20: the list of `DESIGNINCLUSION`, one for each placed occurrence, in placement order; 21: the list of `DESIGNMATING`, one for each constraint (§5.2.1); 22 and 23: lists that no specimen fills; 25: the list of `DESIGNASSEMBLYCONFIGURATION`; 26: the active configuration. |
| `PRODUCT` | 1: the product name. |
| `DESIGNINCLUSION` | 1: the list of `DESIGNMEMBER`; 2: the component path with forward slashes and no extension; 3: `REPOSITORYVERSIONREFERENCE`; 5: `CARTESIAN_TRANSFORMATION_OPERATOR_3D`; 7: a logical that is true for an anchored occurrence; 9: the occurrence GUID, distinct for every inclusion; 11: a `PROFILE` that lists nothing; 10: a logical that is true for a flexible subassembly and false for a rigid one (§5.2.2); 14: the name of the component configuration that the occurrence uses. Attribute 0 holds the empty list; attributes 4, 6, 8, and 13 hold null; attribute 12 holds 0. |
| `REPOSITORYVERSIONREFERENCE` | 0: 1; 1: the drive letter; 2: the path without the drive and the extension; 3: the GUID of the component document; 4 and 5: the empty string; 6: 1 for a part and 2 for an assembly; 7: 1; 8: null (§5.3). |
| `DESIGNMEMBER` | 3: a logical that is true for a hidden member; 5: the member GUID; 6: the GUID of the member of the subassembly that this member names, or null for a member of the inclusion itself. |
| `CARTESIAN_TRANSFORMATION_OPERATOR_3D` | 3: `DIRECTION` of the image of the x axis; 4: `DIRECTION` of the image of the y axis; 5: `CARTESIAN_POINT` of the local origin; 6: the scale; 7: `DIRECTION` of the image of the z axis. Attributes 0 to 2 are null. |
| `DESIGNASSEMBLYCONFIGURATION` | 0: the configuration name; 1: the position of the configuration in the list at attribute 25 of `DESIGNASSEMBLY`, from 0; 8: the list of suppressed `DESIGNINCLUSION`; 9: the list of hidden `DESIGNMEMBER`; 27: the list of flexible `DESIGNINCLUSION` (§5.2.2). The entity has 29 attributes. |

The operator maps a point `p` of the component to `origin + s * (p.x * a1 + p.y * a2 + p.z * a3)`, where `s` is attribute 6 (the scale, as ISO 10303-42 defines it for this entity), `a1` is attribute 3 (the image of the local x axis), `a2` is attribute 4 (the image of the local y axis), and `a3` is attribute 7 (the image of the local z axis). The three images are the columns of the rotation that acts on a column vector. The row-major matrix that the Alibre API returns from `WorldTransform.Array()` acts on a row vector (`point' = point * M`) and holds the translation in its last row, so its row `i` is the image of local axis `i`. A +90 degree turn about +Z at (40, 0, 0) mm stores `a1` = (0, 1, 0), `a2` = (-1, 0, 0), and `a3` = (0, 0, 1): the local x axis goes to world +y. A +90 degree turn about +Y stores `a1` = (0, 0, -1) and `a3` = (1, 0, 0): the local z axis goes to world +x. A +30 degree turn about +X stores `a2` = (0, 0.866025, 0.5) and `a3` = (0, -0.5, 0.866025). A unit-length image carries a rounding error of about 1e-16, as in `6.12303176911189E-17` for cos 90 degrees.

The decoder states a placement when the three images are orthogonal and equally long, to 1e-6. A mirrored operator, whose `a3` is opposite to the cross product of `a1` and `a2`, and a scaled operator are such placements. The rounding of a rigid operator is removed. Images that are not orthogonal or not equally long, or a value that is not finite, give an occurrence with no transform and the loss `assembly.placement-unreadable`. The occurrence name that Alibre shows, `<component><n>`, follows from the component name and the order of the inclusions of that component.

The configuration name `Config<1>` of an inclusion names a configuration of the component, not of the assembly (§5.2.3).

The assembly and each of its parts list their origin datums at attribute 1 of `DESIGNASSEMBLY` or `DESIGNPART`, and the GUID of each datum at the same position of the list at attribute 2. A datum is a `DESIGNPRIMARYAXIS` (attribute 2: `AXIS1_PLACEMENT`, whose attributes 1 and 2 are the `CARTESIAN_POINT` and the `DIRECTION` of the axis), a `DESIGNPRIMARYPLANE` (attribute 2: `PLANE`, whose attribute 1 is an `AXIS2_PLACEMENT_3D` with the point at attribute 1, the normal at attribute 2, and the reference direction at attribute 3), or a `DESIGNPRIMARYPOINT` (attribute 2: `CARTESIAN_POINT`). A part lists seven: the origin, the X, Y, and Z axes, and the XY, YZ, and ZX planes, in an order that differs between files. In the specimens `P03a` and `P16a`, the fifth GUID names the Z axis, `AXIS1_PLACEMENT` at the origin with direction (0, 0, 1).

#### 5.2.1 Constraints

The list at attribute 21 of `DESIGNASSEMBLY` holds one `DESIGNMATING` for each constraint, in list order.

| Entity | Attributes |
| --- | --- |
| `DESIGNMATING` | 0: the name of the constraint, as the author gave it (`Mate`, `AxisAlign`, `Angle`, `InsertMate`, `InsertAxis` in the specimens); 1: the mate operation. |
| `COINCIDENTMATEOPERATION` | 1: the first `OPERATIONTARGETPROXY`; 2: a list of one `OPERATIONTARGETPROXY`; 3 to 6 and 8: logicals; 7: the integer 1. Attribute 0 holds the empty list. |
| `CONCENTRICMATEOPERATION` | The attributes of `COINCIDENTMATEOPERATION`, with the integer 4 at attribute 7. |
| `DISTANCEMATEOPERATION` | The attributes of `COINCIDENTMATEOPERATION`, with the integer 2 at attribute 7, and 9: a `DOUBLEPARAMETER` whose attribute 11 is the distance in centimetres; 10: a logical; 11: the integer 2; 12: a second `DOUBLEPARAMETER`, named `D2`, whose attribute 11 is 0. |
| `ANGLEMATEOPERATION` | The attributes of `COINCIDENTMATEOPERATION`, with the integer 8 at attribute 7, and 9: an `ANGLEPARAMETER` whose attribute 11 is an `ANGLEUV`, the angle in radians; 10: a `VECTOR` of length 1 along the x axis; 11: the integer 2; 12: null. |
| `OPERATIONTARGETPROXY` | 0: the `DESIGNMEMBER` of the inclusion whose component holds the referenced element; 1: a `TOPOLOGYSIGNATURE`; 2 to 5: the integers 0, 0, 3, and 0. |
| `TOPOLOGYSIGNATURE` | 0: a string that names the element. |

The logicals at attributes 3 to 6 and 8 are `F, T, F, F, F` in a coincident and a distance mate, `T, T, T, F, T` in a concentric mate, and `T, T, F, F, F` in an angle mate, in every specimen. The plane normals are opposed in the solved placements of every coincident and distance mate, where attribute 3 is false. The concentric mates of `M02a` and `M02b` state the same five logicals; the two datum axes of `M02a` have one sense and the two cylinder axes of `M02b` have opposite senses, so no logical states the sense of the axes. The specimens hold no aligned coincident mate, so the decoder reads no meaning into the logicals, and the alignment of a joint comes from the solved placements. A constraint that states another value than the one of its class here or in the table above is reported by `alibre/assembly.constraint-field-unmapped`.

The next table compares each constraint of the public assemblies with the solved placements. The normals are outward normals in the frame of the assembly. The separation is `(origin2 - origin1) . n1`, positive along the first normal.

| File and constraint | Operand 1 | Operand 2 | Logicals 3 to 6, 8 | Sense | Separation (mm) | Angle between the directions | Stored value |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `M01a` coincident | `FF` of the second `P01a`, normal -z | `BF` of the first `P01a`, normal +z | `F, T, F, F, F` | opposed | 0 | 180 degrees | none |
| `M02a` concentric | datum Z axis of `P16a`, +z | datum Z axis of `P03a`, +z | `T, T, T, F, T` | aligned | axes coincide | 0 degrees | none |
| `M02b` coincident | `FF` of `P16a`, normal -z | `BF` of `P03a`, normal +z | `F, T, F, F, F` | opposed | 0 | 180 degrees | none |
| `M02b` concentric | `LF,1` of `P16a`, axis +z | `LF,65537` of `P03a`, axis -z | `T, T, T, F, T` | opposed | axes coincide | 180 degrees | none |
| `M03a` distance | `FF` of the second `P01a`, normal -z | `BF` of the first `P01a`, normal +z | `F, T, F, F, F` | opposed | 7.5 | 180 degrees | 0.75 cm |
| `M03b` distance | `FF` of the second `P01a`, normal -z | `BF` of the first `P01a`, normal +z | `F, T, F, F, F` | opposed | 20 | 180 degrees | 2 cm |
| `M04a` angle | `BF` of the first `P01a`, normal +z | `BF` of the second `P01a`, turned about +x | `T, T, F, F, F` | neither | free | 30 degrees | 0.523598775598299 rad |
| `M04b` angle | `BF` of the first `P01a`, normal +z | `BF` of the second `P01a`, turned about +x | `T, T, F, F, F` | neither | free | 60 degrees | 1.0471975511966 rad |
| `M05a` coincident | `FF` of the second `P01a`, normal -z | `BF` of the first `P01a`, normal +z | `F, T, F, F, F` | opposed | 0 | 180 degrees | none |

The files settle the integer at attribute 7, which differs between the four classes, and the values of a distance and an angle mate, which the placements hold. In both angle mates, the vector at attribute 10 has the direction `n1 x n2`, but a default of +x gives the same vector. The files leave open the logicals at attributes 3 to 6 and 8, the vector, and attributes 10 to 12 of a distance mate and 11 and 12 of an angle mate: each states one value in every constraint of its class.

A `TOPOLOGYSIGNATURE` is one of two forms. A string of a GUID names an origin datum of the component of the member: the GUID is in the datum list of the component file (§5.2). A string in square brackets, `[{512,0,<s>,0,<k>,<code>[,<d>...]}]`, names a face of the component of the member. The text between the brackets is a face record of the `AUTOGRAPH_DATA` stream of the component file, written as the stream writes it (§4.7): `s` is the state of the feature that made the face, `code` is `LF`, `FF`, or `BF`, and each number `d` is the discriminator among the faces of equal code. For an extrusion of a sketch on the XY plane, `FF` is the face on the sketch plane and `BF` the face at the end, and `LF,<d>` a face swept from the sketch; a hole adds `LF` records of its own state, such as `LF,65537` for the wall of a round hole.

An operand resolves to a face where one face record of the component file equals the text of the signature in `s`, `k`, `code`, and the discriminators, and the part names the face of that record (§4.7). The signature is compared as text and carries no position in the stream.

The 18 operands of the public assemblies name these elements:

| Element | Signature | Operands | File |
| --- | --- | --- | --- |
| Planar face | face record with `FF` or `BF` | 14 | `M01a`, `M02b`, `M03a`, `M03b`, `M04a`, `M04b`, `M05a` |
| Cylindrical face | face record with `LF` | 2 | `M02b` |
| Origin axis | GUID | 2 | `M02a` |

No public assembly names an origin plane, an origin point, an edge, a face of a cone, a sphere, or a torus, a fillet face, a piece of a split face, or a component of a subassembly. The decoder states no joint for a signature in the form of an edge record, a fillet-face record, or a piece record (§4.7), nor for a face of a surface other than a plane or a cylinder, and the loss names the element. The decoder reads the kind of an origin datum from the component file, so an origin plane is a connector of the kind plane.

The connector that a resolved face offers follows its surface. A planar face offers the plane through its origin whose normal is the outward normal of the face: the normal of the surface, reversed where the sense of the face is reversed. For an extrusion of the XY plane along +z, `FF` is the plane at z = 0 with outward normal (0, 0, -1) and `BF` the plane at the extent with outward normal (0, 0, 1). A cylindrical face offers its axis, the origin of the surface and its axis direction; the sense of the face does not matter. A face of another surface offers no connector.

The operands of an Insert are two constraints in the list, not one: a coincident mate named `InsertMate` between two face records (`FF` of the inserted part, `BF` of the receiving part), and a concentric mate named `InsertAxis` between two face records with `LF` tails (the lateral face of the inserted part, the wall of the hole). The names are chosen by the author, so the decoder does not tell the two as an Insert.

No attribute of known meaning states the freedom that the constraints leave to a part. The next table derives it from the constraints and the solved placements: the degrees of freedom of the second part, with the first part anchored (attribute 7 of its `DESIGNINCLUSION` is true). The decoder states the grounding of an anchored occurrence and the joints, and it states no freedom.

| Files | Constraints | Freedom left |
| --- | --- | --- |
| `M01a`, `M03a`, `M03b`, `M05a` | one coincident or distance mate of two planes | 3: two shifts in the plane, a turn about its normal |
| `M02a` | one concentric mate | 2: the shift along the axis, the turn about it |
| `M02b` | a coincident and a concentric mate on one direction | 1: the turn about the axis |
| `M04a`, `M04b` | one angle mate | 5 |

The two constraints of `M02b` state 7 conditions, of which 5 are independent: both hold the direction of the pin. In `asm_two` and `asm_rotated`, which hold no constraint, the anchored `asm_box` has no freedom and each other part has 6. In `asm_repeat` and `asm_nested` no inclusion is anchored and no constraint holds a part.

A distance of 7.5 mm (`M03a`) stores 0.75 and one of 20 mm (`M03b`) stores 2. An angle of 30 degrees (`M04a`) stores 0.523598775598299 and one of 60 degrees (`M04b`) stores 1.0471975511966.

The `PARAMETERTABLE` of an assembly lists the parameter at attribute 9 of a distance and an angle mate, and not the parameter `D2` at attribute 12 (`M03a`, `M04a`). The parameter has the name of the constraint. An assembly holds no `DESIGN_PARAMETER_DATA` stream. Its display units are the ones of §4.8.

#### 5.2.2 Flexible subassemblies and nested members

Attribute 10 of a `DESIGNINCLUSION` is true when the subassembly that the inclusion places is flexible, and false when it is rigid. Attribute 27 of a `DESIGNASSEMBLYCONFIGURATION` lists the flexible inclusions of that configuration: the list holds the inclusion that has attribute 10 true, and it is empty when every inclusion is rigid. In a file of two instances of one subassembly, the rigid instance stores false and the flexible instance stores true, and the list names only the flexible instance.

An inclusion of a subassembly lists one `DESIGNMEMBER` for each component of the subassembly. Attribute 6 of each member is the GUID of the member that the subassembly stores for that component, which is attribute 5 of the `DESIGNMEMBER` of the matching inclusion in the file of the subassembly. When the top assembly hides one component of a subassembly, the member of that component stores true at attribute 3, and the list at attribute 9 of the active configuration names that member. The file of the subassembly does not change.

`asm_nested.AD_ASM` shows the member of a component two files down: it lists two members on the inclusion of `asm_two`, and attribute 6 of each is attribute 5 of a member in `asm_two.AD_ASM`. The GUID at attribute 5 of those two members is a third GUID, which a file that places `asm_nested` can name in turn. No public file places an assembly that itself places an assembly with such members, so the chain of two GUIDs is a consequence of the two records and not an observed file.

An inclusion of a subassembly stores one placement, its own. No public file stores a placement for a component below a subassembly, for a flexible inclusion too: `top_flex` and the flexible second instance of `top_two_subs` hold the same fields as a rigid inclusion apart from the flag and the list. The STEP exports of `top_flex`, `top_nested_hidden`, and `top_two_subs` place each component at the placement of the subassembly file, moved by the placement of the inclusion, and the decoder does the same.

#### 5.2.3 Configurations

A component file lists its own configurations: a part at attribute 26 of `DESIGNPART`, as `DESIGNPARTCONFIGURATION` entities with the name at attribute 0, and an assembly at attribute 25 of `DESIGNASSEMBLY`. The attribute after the list names the active one. Every public part and every public assembly but `M05a` holds the one configuration `Config<1>`, and every public inclusion names it. `M05a` holds `Config<1>`, the active one, and `Alt`.

A `DESIGNASSEMBLYCONFIGURATION` states these attributes beside the mapped ones in the public assemblies: 2: 0; 3: 2; 4: 3326; 5: 1 in the eight assemblies without a constraint and 2 in the eight with one or two; 6 and 7: -1; 22: the empty string; 28: null. Each other list is empty. The configurations `Config<1>` and `Alt` of `M05a` differ in the name and in attribute 1 only.

No attribute of a configuration states a placement, and an inclusion states one. Whether a configuration can move an occurrence, and where the file states it, is open (ALB-11).

### 5.3 The `CONSTITUENTS` stream

The stream is a sequence of records, with no header and no count, one for each distinct component. A record is a big-endian 16-bit length and that many bytes of text. `M01a.AD_ASM` holds one record in 342 bytes: `01 54`, which is 340, and 340 bytes of text. `asm_nested.AD_ASM` holds two, of 346 and 336 bytes of text, in 686 bytes. The order of the records can differ from the order of the inclusions: `M02a.AD_ASM` places `P03a` first and lists `P16a` first.

The text states one reference twice, with `:?/` between the two:

- `<Repository Guid="<R>" Name="<drive>" V3Name="" Type="File"/>:<path>|<GUID>||<kind>|<n>`
- `<Repository Guid="<R>" Name="<drive>" V3Name="" Type="File"/>:<path>|<GUID>||<kind>||||<n>`

`<path>` is the component path without the drive and the extension, `<GUID>` the document GUID of the component, `<kind>` 1 for a part and 2 for an assembly, and `<n>` 1. The `VERSION` stream of every public file, parts included, is one such length and the first form of the text, which names the file itself; there, `<kind>` is 7 in the sheet-metal part `smp_box.AD_SMP`. `<R>` is the repository GUID, one in each assembly, and the `VERSION` stream of the assembly states the same one.

In all 16 public assemblies, the set of the records equals the set of the `REPOSITORYVERSIONREFERENCE` entities that the inclusions reference, in the drive (attribute 1), the path (2), the document GUID (3), `<kind>` (6), and `<n>` (7). `<kind>` and `<n>` of each reference equal those that the `VERSION` stream of the component file states. No public file shows another `<n>`, so its meaning is open (ALB-10).

The decoder reads the stream and compares it with the references. It follows the references, and reports a difference as `assembly.reference-mismatch`. A record that does not read is left out, and the decoder reports the count: `assembly.record-unreadable` for an assembly, `drawing.stream-unread` for a drawing. A cut frame ends the stream. A damaged record may state a reference that no whole record states, so the decoder then does not report the references that the stream lacks. A stream with such a record, or with another repository GUID than the `VERSION` stream, stays in `source.streams-undecoded`.

### 5.4 Decode

The decoder reads one occurrence for each `DESIGNINCLUSION`, in list order:

- The occurrence places the product definition of the component. Within one assembly, the inclusions of one component file and one document GUID place one definition, and the decoder reads the file once for that assembly. A file that an assembly places at two nesting levels is decoded once for each level.
- The transform is the rotation and translation of the operator, in millimetres (§5.2).
- The occurrence is suppressed when the active configuration lists its inclusion. It is not visible when one of its own members is hidden by the member flag or by the active configuration. An inclusion with no member of its own gives the occurrence no visibility value.
- A flexible inclusion makes the occurrence flexible: the design scope of the root definition states `flexible` on it. A rigid inclusion states nothing. A configuration that lists another flexible state for an inclusion (attribute 27) than the occurrence states holds an occurrence override with the `flexible` value. When the flag at attribute 10 and the list at attribute 27 of the active configuration disagree for an inclusion, both records read; the occurrence states the flag and the decode reports the disagreement as `assembly.record-unreadable`.
- A hidden member that names a member of a subassembly (attribute 6) hides one nested occurrence: the member GUID is the GUID at attribute 5 of a member of an inclusion of the subassembly file, and that inclusion is the nested occurrence. Where the member of the subassembly file names a member of a further subassembly itself, the decoder follows its attribute 6 in the same way. The occurrence of the subassembly holds a nested override with the path of the occurrences below it, outermost first, and `visible` false. A configuration whose hidden list differs from the active configuration for a nested member holds a nested override with the differing `visible` value. A hidden member that names no occurrence of a decoded subassembly (the subassembly file is not available, or it holds no such member) states nothing and is counted in `assembly.nested-member-state-unread`. A member that is not hidden and that the decoded component file does not hold is reported as `assembly.reference-mismatch`. When the subassembly file hides a component and the member that names it states false, the decoder assumes that the component stays hidden, and `assembly.nested-member-state-unread` reports it; no public file shows the case (ALB-12).
- An anchored inclusion grounds the occurrence: the design scope of the root definition states `grounded` on its occurrence. The bodies of the definitions that the scope spans are its unproduced bodies. A subassembly keeps the grounding of its own inclusions in its own design scope. Component design records and current geometry names take the same identity scope as the component model. Each distinct component has one design shared by its occurrences.
- A constraint becomes a `Joint` feature of the root scope when both operands name an element that the decode reads, and the elements have the kind that the mate needs. The joint features are the members of one unordered group, the root container of the scope, and each has the number of the `DESIGNMATING` in its id and its name. An operand is an origin datum of its component by GUID, or a face of its component by face record (§5.2.1). The component is the one that the inclusion of the member places, or, for a member that names a member of a subassembly (attribute 6), the component that this member reaches; its frame in the assembly is the product of the placements on the path. A concentric mate between two axes (a datum axis or a cylindrical face) is a `Concentric` joint. A coincident mate between two planes (a datum plane or a planar face) is a `Coincident` joint, a distance mate between two planes is a `Coincident` joint with an offset, and an angle mate between two planes is an `Angle` joint. An operand that is a datum is a connector built on a pick of its GUID in the occurrence (the native name is the GUID), an axis or a plane by the kind of the datum, whose resolved value is the datum in the frame of the component: the origin, the z axis (the normal of a plane) and, for a plane, the reference direction as the x axis, or, where it states none, the world x axis projected onto the plane normal to z (the world y axis where z has an x component of 0.9 or more in magnitude). An operand that is a face is an axis or a plane built on a pick of the name that the part states for the face (§4.7), with the face record as the native name. Its resolved value is the value of the face (§5.2.1) in the frame of the component. Each pick has the path of its occurrences as its context. The alignment of a coincident joint is the sign of the dot product of the two world z axes (`aligned` for 1, `opposed` for -1), and its offset the signed separation `(origin1 - origin0) . z0` of the two world frames, with the placements of the file. A distance mate states an offset only when the magnitude of the separation is the stated distance to 1e-6 mm, and a coincident mate only when the separation is 0 to 1e-6 mm. An angle mate states the angle between the two world z axes, which is the angle of the mate to 1e-6 rad; the placements of the file are the check, and a mate whose placements hold another angle states no joint. A concentric mate states a joint only when the two axes coincide in the placements of the file. A mate of two faces that touch places the face of one occurrence on the face of the other with opposed normals.
- The design scope of the root definition states the active configuration where the assembly has more than one configuration and an active one, and the group of the joint features where a constraint states a joint. An assembly with more than one configuration and an active one has a design configuration for each configuration, named as the configuration and positioned by its attribute 1; a configuration whose attribute 1 is no non-negative integer has no position. The occurrences carry the state of the active configuration. Each other configuration holds, for each inclusion whose suppressed, visible, or flexible state, or the visible state of one of whose nested members, differs from the active configuration, an occurrence override or a nested override with the differing state, as the bullets above state. A configuration that differs in nothing holds no override. The unproduced bodies of the scope are the bodies of the definitions that the root definition spans. An assembly with one configuration, no anchored inclusion, no flexible inclusion, no occurrence that states a configuration of its component, no joint, and no parameter has no design scope.
- A component decodes in its active configuration. An occurrence whose inclusion names that configuration states none. An occurrence whose inclusion names another configuration of a subassembly states that design configuration. An occurrence of a component that did not decode states a name other than `Config<1>` as it is stored. In each other case the occurrence states no configuration, and the decode reports `assembly.configuration-unmapped`: a part, whose configurations are no design configurations, or a name that the component does not hold.
- The parameters of the assembly are the ones of its `PARAMETERTABLE` and of attribute 9 of each distance and angle mate. Each is a parameter of the root scope, with its equation or its literal as in §4.4, and the joint of its constraint owns it. The offset of a distance mate is the parameter, or the negated parameter where the second plane lies against the normal of the first. The angle of an angle mate is the parameter. A parameter of another quantity than the constraint drives no joint, and the joint has the literal value. Two parameters without a joint can have one name: the second has its record number after the name, and the setting `alibre:parameter-name` keeps the stored name.
- The root definition has the display units of the assembly (§4.8). The other profile and format records are in the native record of the document settings (§4.9).
- The decoder reads the `Default Units` string of the workspace (`DESIGNWORKSPACE` attribute 0, a `PROFILE` of `STRINGVALUEPAIR` entities; the decoder accepts `cm`) and the origin datums (`DESIGNASSEMBLY` attribute 1): each point that they reach must be the origin. Occurrences are placed in the frame of the assembly, whose datums are that origin.
- An assembly stores no `SAB_DATA` header, and thus no tolerance of its own. Its document tolerances are the largest linear and the largest angular tolerance that a component with geometry states ([`cadir-v11.md`](../cadir-v11.md) §2.3), and the decoder reports each component that states a tighter value. An assembly with no such component has the document default. `asm_two.AD_ASM` states 1e-5 mm, the `resabs` of `asm_box.AD_PRT` and `asm_cylinder.AD_PRT`.
- The `inclusions` arena of the `alibre` native namespace stores one record for each inclusion with a GUID (attribute 9). Its `guid` field stores the GUID. Its `members` list preserves member order. Each entry stores the member record number in `record`, its attribute 5 GUID in `guid`, and its attribute 6 target GUID in `target`; an absent GUID is null. The occurrence references this record through its native reference, `alibre:model:inclusion#<GUID>` (`alibre:<key>@model:inclusion#<GUID>` in a subassembly whose file has the definition key `<key>`). An inclusion that states none, an attribute 11 that is not a `PROFILE` or is a `PROFILE` with content, and every other attribute that the occurrence does not carry are `assembly.inclusion-field-unmapped`. The GUIDs of a member are retained in the native inclusion record. An inclusion without a GUID has no referenced native record; `assembly.member-guid-unmapped` counts its omitted member GUIDs once for the assembly. A member whose attribute 6 is neither null nor a GUID is unreadable.
- The occurrence name is the file name of the path, an index starting at 1 for each component, in angle brackets.

The decoder resolves a component by the file name of its path, in the directory of the assembly, through the companion file source of the decode context. It tries the extensions `AD_PRT`, `AD_ASM`, `ad_prt`, `ad_asm`, `AD_SMP`, and `ad_smp`, in that order, but first the extension of the kind that the reference states (§5.3): `AD_PRT` for 1, `AD_ASM` for 2, and `AD_SMP` for 7, in upper and in lower case. A file of the name that is another document does not end the search. No public assembly places a sheet-metal part; the kind 7 and the extension are those of `smp_box.AD_SMP`. The drive and the directories of the stored path are not read. The file name must be a bare name: a name that is empty, `.` or `..`, longer than 255 octets, or that holds `%`, `:`, a control character, or a separator, is not looked up, because a companion file source can read `%XX` as an escape and a drive or a separator as a path that leaves the directory of the assembly. The inclusion is then external with `assembly.member-unavailable`. This loss states a lookup failure, not proof that a file is absent from a package. A missing companion source or a source refusal also gives this loss. An opened file that does not decode gives `assembly.member-undecoded`; a component of which each file that opens has another document GUID gives `assembly.member-document-mismatch`, which names the first of them. When no extension opens, the loss gives the reason of the attempt that says most (a refusal before a plain not-found), and names the extensions tried and the document GUID that the inclusion references. The decoder does not search for a renamed file; the GUID identifies it. A file whose document GUID is the referenced one and whose kind or last integer (§5.3) is another is placed as it is, with `assembly.reference-mismatch`. The decoder compares the document GUID of the inclusion (§5.2) with the GUID that follows the first bar in the `VERSION` stream of the file it opened. A file that states no document GUID is placed, with `assembly.member-document-unchecked`. A file of another document stays unmerged: the inclusion is external with `assembly.member-document-mismatch`. The decoder keeps one definition for each file name and document GUID, so two inclusions of one name that reference two documents place two definitions. A file that holds the same bytes as the assembly being decoded, or that is already being decoded, is not placed, and the search goes on with the next extension, because an assembly and a part can have one name; when no other file of the name opens, the component is a cycle, `assembly.member-cycle`. A part decodes as §3 states, and a subassembly decodes by this section, recursively. Each component file has a definition key: `m<n>` for the n-th file, counted from 0, that an assembly merges, and `<placing key>/m<n>` for a file that only a subassembly with the key `<placing key>` places, so two files of the decode have two different keys. The `File` definition of a component that the assembly being decoded places is `alibre:xref:product-definition#<key>`; that of a component that only a subassembly places is a record of the subassembly, `alibre:<placing key>@xref:product-definition#<key>`. Each other record of a component file has the id that it has when the file is decoded alone, with `<key>@` at the head of its scope, and each source stream of the file has the name `alibre:<key>@<stream>`, so two files do not share an identity. A component that is not available, does not decode, lies past the nesting limit, or is a file that is already being decoded stays an external product definition with the path and the document GUID of the inclusion.

A decode reports these losses, each with the code `alibre/<code>`:

| Code | Meaning |
| --- | --- |
| `geometry.procedural-surface-fields-unprojected` | A revision-0 blend construction decodes without its native integer and double, calibrated enum, side support kinds, locations and bounds, subtype bounds, fit tolerances, discontinuity arrays, and trailing curve slot and Booleans. One loss counts these constructions. |
| `geometry.procedural-curve-undecoded` | The curve record of an edge holds no curve that the decoder reads. The edge keeps its vertices and its parameter range and has no curve. One loss counts these edges. |
| `geometry.procedural-curve-approximated` | An edge whose construction stores no curve has a curve that the decoder fits to the intersection of the two surfaces of the edge. One loss counts these edges. |
| `geometry.intersection-way-assumed` | An edge whose construction stores no curve lies on a closed intersection, and the file does not state which way round it the edge runs. The edge has the shorter way; an edge over a whole turn has an assumed direction. One loss counts these curves. |
| `geometry.support-chart-unresolved` | A side of an intersection construction keeps its native parameter curve, and the document has no surface in the chart of that curve. One loss names the curve and the side. |
| `geometry.use-curve-interval-invalid` | The parameter interval of a coedge on its own curve is not a valid interval. The coedge has no curve of its own. One loss counts these coedges. |
| `assembly.member-unavailable` | No component extension opens through the companion source, the source is absent or refuses access, or the stored file name is not a bare name. |
| `assembly.member-document-mismatch` | The file beside the assembly is a different document than the inclusion references. |
| `assembly.member-document-unchecked` | A component file states no document GUID, so the reference of the inclusion is not checked against it. |
| `assembly.reference-mismatch` | The `CONSTITUENTS` stream lists other references than the inclusions; the component file states another kind or last integer than the reference; a nested member of an inclusion names no member of the component file; or a `REPOSITORYVERSIONREFERENCE` states another value at attribute 0, 4, 5, or 8 than every public file. |
| `assembly.member-undecoded` | A component file is available and does not decode. |
| `assembly.member-cycle` | A component file contains the assembly that places it, and no other file of the name opens. |
| `assembly.expansion-truncated` | A subassembly lies past the nesting limit, or occurrences lie past the occurrence limit. |
| `assembly.placement-unreadable` | An inclusion has no readable rigid placement. One loss counts all inclusions and lists the first 16 with the reason. |
| `assembly.unit-unverified` | The `Default Units` of the workspace profile are not `cm`, or are not stated. The decoder still reads lengths in centimetres. |
| `assembly.datums-unread` | The origin datums at attribute 1 of `DESIGNASSEMBLY` are absent, reach no point, or reach a point off the origin. |
| `assembly.member-tolerance-unmerged` | A component states a tighter document tolerance than another component. The assembly states the largest. |
| `assembly.member-guid-unmapped` | An inclusion without a GUID has members with GUIDs (attribute 5 or 6 of `DESIGNMEMBER`) and no referenced native record. One loss counts the inclusions, the members, and the GUIDs. |
| `assembly.inclusion-field-unmapped` | An inclusion states an attribute that the occurrence does not carry (no GUID at attribute 9, an attribute 11 that is no empty `PROFILE`, or another non-default value), or an attribute past the fifteen of the schema. One loss counts all inclusions. |
| `assembly.nested-member-state-unread` | An inclusion hides a component below its subassembly, and no occurrence of a decoded subassembly answers the member, with one loss for all inclusions; or the file of a subassembly hides a component that the inclusion does not, with one loss for all inclusions. |
| `assembly.record-unreadable` | A statement of the `STEP_DATA` stream does not read (§4), or an inclusion, a member, a configuration, or a constraint does not read as its entity, the list of configurations is absent, or the active configuration is not one of the configurations that read, or the flexible flag of an inclusion disagrees with the flexible list of the active configuration. The decode leaves a record that does not read out and goes on; where the flag and the list disagree, both read and the occurrence states the flag; such a constraint is not counted among the constraints of `assembly.constraint-unresolved`. |
| `assembly.configuration-unmapped` | An inclusion names a configuration that its component does not decode in and that is no design configuration of the component; the assembly holds configurations and its active configuration is not one of them; or a configuration states an attribute that the decode does not map (§5.2.3), or lists a record that is no inclusion or no member. One loss counts each of the three cases. |
| `assembly.member-dialect-unverified` | A component file declares an ACIS save format major other than 33 and outside the verified Spatial ACIS bands, as `alibre/source.kernel-dialect-unverified` states for a part. The assembly has no kernel layer of its own. |
| `assembly.entities-unread` | The stream holds an entity name that the reader does not know, or the lists at attributes 22 and 23 of the assembly are not empty. |
| `assembly.constraint-unresolved` | A constraint states no joint: an operand is an edge, a fillet face, a piece of a split face, or a signature of an unknown form, a GUID that is no datum of its component, a face record that no face of its component states, that the part does not name, or whose face a later feature split into pieces (§4.7), a face of a surface other than a plane or a cylinder, a connector of another kind than the mate needs, a member that belongs to no inclusion or names a component that no occurrence of a decoded subassembly answers, or a component that is not decoded; the placements put two planes at another distance than the mate states, put two normals at another angle, or put two axes apart; or the planes are not parallel. One loss counts all constraints and lists the first 16 with the reason for each operand. |
| `assembly.constraint-field-unmapped` | A constraint states a field with another value than every specimen states for its class: a logical at attributes 3 to 6 or 8, an integer at attributes 2 to 5 of an operand, or attribute 10, 11, or 12 of a distance or angle mate. One loss counts these constraints and names the fields. Mapped joints retain the five logicals in order as the boolean list `alibre:mate-logicals` in native options; their semantics are unknown. |
| `source.streams-undecoded` | A stream outside the read streams, the verified streams of §1.3 and §4.4.2, and the empty forms of §1.2 carries unverified content. §1.3 states what settles each. |

The decoder does not resolve the edges that a constraint names, the logicals of a mate operation (ALB-09), the configuration of a part that an inclusion uses, where it is not the active one (ALB-11), or the suppressed state of a nested component and the placement of a component of a flexible subassembly (ALB-12).

### Strict floors

`alibre/container.noncanonical` carries strict floor Warning (CADIR §3.2). Other Alibre diagnostics use their default severity without a strict floor.

### Output body form

`LOFTOPERATION` produces a solid. The record stores the section list and loft controls, with no thickness parameter. The decoder sets the loft output body form to `Solid`. §4.2 gives the rule for the extrusion, revolution, and sweep output body form.

### Variable fillet chain origin

For a single edge between two lateral faces of one extrusion, attribute 3 applies at the sketch-plane end. The decoder sets `Stations.chain_start` to the vertex where those two faces meet with the same extrusion's `FF` cap, anchored at the fillet's input state: the fillet consumes that corner, so it is a vertex of the input body, not of the finished body. All three faces must have unique names and must not be split. The selection refers to generated faces, so the target can rebuild the endpoint after a parameter edit. It does not refer to a vertex of the finished fillet.

The proxy integers `0,0,3,0` do not supply an endpoint discriminator. The sketch-plane origin rule covers a single edge between two lateral faces of one extrusion. The blend gives the start of an edge of a revolution where it proves the radius law ("Variable fillet radius law", below). Multiple-edge chains and split faces retain `alibre/history.variable-fillet-direction-assumed`.

### Variable fillet radius law

`FILLETOPERATION` states a radius at each end of the edge and no law between them that the decoder can read. The blend proves a law where all of these conditions hold:

- The fillet has one target, whose signature selects an edge between two faces that have one section along the whole edge. The faces are two planes, a plane and a cylinder along its axis, or two parallel cylinders for a straight edge. They are planes across one axis and cylinders, cones, spheres, or tori about that axis for an arc.
- One fillet-face record of the state of the fillet states the same edge and resolves to one face (§4.7). This face is the blend.
- The blend meets the two faces beside the edge and two planar faces, which are its ends. A feature before the fillet made each end face, and no later feature split it. An end face of a later feature shows that this feature cut the blend back.

The edge is the intersection of the two faces beside it, near the blend, from one end plane to the other. The blend is the envelope of a ball that touches both faces, and each border of the blend is the track of one contact. The normals of both faces lie in the section across the edge, so the centre of the ball and both contacts lie in one section. Each point of a border thus gives the radius there by itself. With `u` the unit normal at the contact `p` toward the ball, and `s` equal to 1 or -1 for the side of the other face that the ball lies on:

- The other face is a line in the section, with the unit normal `m`, and `g` is the signed distance of `p` from it: `r = g / (s - u·m)`.
- The other face is a circle in the section, with the centre `k` and the radius `R`, and `w = p - k`: `r = (w² - R²) / (2 (s R - w·u))`.

Between two lines the distance of the border from the edge is the radius times one factor, and the proof compares that distance. The position along an arc is the arc length on the edge. The decoder states a law, as a derived field, where the values from both borders are one function of the position along the whole edge to the linear tolerance of the document, and change by 100 times that tolerance or more. The function is a line, or the cubic `3t² - 2t³` of the fraction `t` of the edge, which is level at both ends. The cubic is stated only where the line does not fit; no file read has such a blend. The radii of the blend at the two ends must also be the two stored radii.

The blend then shows which end has which stored radius. The decoder sets `Stations.chain_start` to the corner of the input body with the radius at attribute 3, by the names of the three faces that meet there. The field is derived where the rule of the sketch plane ("Variable fillet chain origin") does not give the same corner.

`alibre/history.variable-fillet-law-unproven` reports every other variable fillet, with the reason. A closed edge has no end and states no law. A fillet of more than one target states no law, because no file read shows how the targets form a chain.

In `P04d.AD_PRT`, `P04e.AD_PRT`, `varfillet_forward.AD_PRT`, and `varfillet_reversed.AD_PRT` the blend is a cone whose two borders on the side faces of the box are straight lines over the whole height, and the law is linear. In `varfillet_revolve.AD_PRT` the edge is straight, between the cylinder `#2` of the radius 20 mm and the cap `#4`, whose plane holds the axis of the cylinder. A border point on the plane at the distance `x` from the axis gives `r = (400 - x²) / 40`, and a border point on the cylinder at the distance `c` from the plane gives `r = 20 c / (20 + c)`. Both give a line from 2 mm at the height 0 to 1 mm at the height 10 mm. On each border, 17 points at even parameters lie within 7e-9 mm of that line, and up to 0.095 mm from the cubic. Attribute 3 is 1 mm, so the start is the corner at the height 10 mm, at the face `#1`.

## 6. Drawings (`.AD_DRW`)

An Alibre Design 2D drawing (`.AD_DRW`) uses the same Microsoft Compound File (CFB v3) outer container as `.AD_PRT`, `.AD_SMP`, and `.AD_ASM`, without a `SAB_DATA` ACIS body stream.

### 6.1 Detection and classification

The decoder classifies a compound file without `SAB_DATA` as an Alibre drawing (`alibre:ad-drw`, admitted, with no kernel layer) when it carries positive Alibre drawing workspace evidence:

- A dedicated Alibre drawing stream (`DRAWING_DATA`, `DRAWING_SHEET_DATA`, `DRAWING_SHEETS_DATA`, `SHEETS_DATA`, `DRAWING_VIEW_DATA`, `DRAWING_WORKSPACE_DATA`, or `DRAWING_TEMPLATE_DATA`) paired with at least one Alibre companion stream (`STEP_DATA`, `VERSION`, `PROP_DATA`, or `CONSTITUENTS`).
- A `VERSION` stream (§5.3) stating document kind `3` paired with `STEP_DATA`, `PROP_DATA`, or `CONSTITUENTS`.
- A `STEP_DATA` stream carrying `ALIBRE_SCHEMA` / ISO 10303-21 drawing workspace entities (`DESIGNDRAWING`, `DRAWINGWORKSPACE`, `DESIGNDRAWINGWORKSPACE`, `DRAWINGSTATECONTEXT`, `DESIGNDRAWINGSTATECONTEXT`, `DRAWINGSHEET`, `DESIGNDRAWINGSHEET`, `DRAWINGVIEW`, `DRAWINGTEMPLATE`, `STANDARDVIEW`, `SECTIONVIEW`, `DETAILVIEW`, or `AUXILIARYVIEW`) and no `DESIGNPART` or `DESIGNASSEMBLY` entity.
- A `PROP_DATA` stream (§1.3) stating `subType = 3` paired with `STEP_DATA`, `VERSION`, or `CONSTITUENTS`.

Parts (`SAB_DATA` + `STEP_DATA`) continue to classify as `alibre:cfb-acis-binary`, and assemblies (`CONSTITUENTS` + `STEP_DATA` without `SAB_DATA` or drawing evidence) continue to classify as `alibre:cfb-assembly`. Compound containers belonging to other CAD families (SolidWorks, Autodesk Inventor, IronCAD, Solid Edge, or generic CFB files) carry none of these Alibre stream combinations and are rejected.

### 6.2 Decode and losses

For an `.AD_DRW` document, the decoder extracts:

- **Container summary:** CFB version, stream inventory (with dedicated drawing streams classified under role `document`), and summary notes reporting detected sheet, view, and referenced-model counts.
- **Document metadata:** provenance timestamps, authors, version comments, `stepFileVersion`, `__MinorVersionNumber`, product/schema version, title, drawing number, description, revision, and display units into `SourceMeta.attributes` and the root `ProductDefinition` (carrying the `VERSION` document GUID when present).
- **Drawing structure:** `DrawingDefinition::Template`, `DrawingDefinition::Sheet` (marked `unstated = Members` and omitting sheet `size` when referencing a sized template), and `DrawingDefinition::Set` when sheet/template entities appear in `STEP_DATA`.
- **External model references:** deduplicated `Storage::External` `ProductDefinition` records for referenced 3D `.AD_PRT`, `.AD_ASM`, and `.AD_SMP` models listed in `CONSTITUENTS` and `STEP_DATA` `REPOSITORYVERSIONREFERENCE` records.

Because 2D drawing graphics, view projections, dimensions, and annotations are not yet modeled into neutral 2D geometry (ALB-27), every full `.AD_DRW` decode emits explicit typed losses:

| Code | Meaning |
| --- | --- |
| `drawing.sheets-not-transferred` | 2D sheet geometry, borders, and title-block graphics are not transferred. |
| `drawing.views-not-transferred` | 2D orthographic, projected, section, detail, and auxiliary views are not transferred. |
| `drawing.dimensions-not-transferred` | 2D drawing dimensions and tolerances are not transferred. |
| `drawing.annotations-not-transferred` | 2D notes, callouts, balloons, symbols, hatches, and tables are not transferred. |
| `drawing.models-external` | Referenced 3D `.AD_PRT`/`.AD_ASM`/`.AD_SMP` models remain external definitions and are not expanded (severity Info). |
| `drawing.stream-unread` | A `STEP_DATA` stream or statement in a drawing could not be parsed. |
| `source.streams-undecoded` | Dedicated binary drawing streams or unverified auxiliary streams remain unread. |
