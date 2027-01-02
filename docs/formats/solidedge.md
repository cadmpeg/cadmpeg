# Solid Edge compound documents

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

## 1. Container

Solid Edge `.par`, `.psm`, and `.asm` documents use Microsoft Compound File
Binary. The compound directory stores UTF-16LE entry names and the storage
hierarchy. A stream entry identifies its logical byte length and allocation
chain. Regular streams use the FAT. Small streams use the mini FAT and the
root storage's mini stream.

The last DIFAT sector links to ENDOFCHAIN, and a stream chain ends with
ENDOFCHAIN after the sectors its size requires. The reader admits a DIFAT
chain that ends with FREESECT, reads a stream whose chain is not terminated
from the sectors its size requires, and opens every other stream when one
stream's chain cannot be followed. Each such deviation charges
`solidedge/container.noncanonical`, which carries strict floor Warning
(CADIR §3.2). No other Solid Edge code carries a strict floor.

### 1.1 Document identity

A part, sheet-metal, or assembly document has the root entries `JSitesList`
and `PSMroots`. A family-of-assemblies document has the root entries
`FamilyInfo` and `FOAPublishData`. Entry names compare without regard to ASCII
case. A document of the first form has the root storage CLSID of a part, sheet-metal,
or assembly document, and a document of the second form has the family CLSID.
The root storage CLSID distinguishes the document kind:

| Kind | Extension | Root CLSID |
|---|---|---|
| Part | `.par` | `23c52e80-4698-11ce-b307-0800363a1e02` |
| Sheet metal | `.psm` | `dd8522e0-2375-11d0-ac05-080036fd1802` |
| Assembly | `.asm` | `00c6bf00-483b-11ce-951a-08003601be52` |
| Family of assemblies | `.asm` | `04d613a0-a322-40b5-a2a4-36ca0de6f5d9` |

The CLSID is written in the canonical GUID form; the directory stores its
first three fields little-endian.

## 2. Document settings

`PSMcluster0` stores the document settings in typed property sets. A part,
sheet-metal, or assembly document has one such stream at the root.

### 2.1 Property sets

A property set starts with a 16-byte header. All header fields are
little-endian.

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | `u32` zero word | `0` |
| 4 | `u16` set tag | `0x5151` |
| 6 | `u16` set form | |
| 8 | `u32` set index | |
| 12 | `u32` record count `N` | |

The set form does not change the record grammar.

`N` records follow the header without padding. A record has this layout.
All integer fields are little-endian.

| Offset | Field |
| ---: | --- |
| 0 | `u32` name byte count `n` |
| 4 | name: `n` bytes of UTF-16LE, filled with NUL code units |
| 4 + `n` | `u32` record identifier |
| 8 + `n` | `u32` flag |
| 12 + `n` | `u32` value type |
| 16 + `n` | value |

`n` is even. The name ends before the first NUL code unit, and every code unit
from there to the end of the field is NUL. A field has at least one NUL code
unit and can have more. The value type sets the value
width:

| Type | Value |
| ---: | --- |
| 1 | `u32` |
| 2 | `u32` |
| 4 | IEEE 754 binary64 |
| 5 | `u32` byte count `m`, then `m` bytes of UTF-16LE text filled with NUL code units |
| 6 | `u32` flag (`0`, `1`, or `2`) |

For type `5`, `m` is even; the text ends before the first NUL code unit, and
every code unit from there to the end of the field is NUL. An `m` of `0`
encodes an empty text.

The next record starts immediately after the value. The set ends after its
`N`th record. The stream contains other object data between and after the
property sets, and that data can contain the zero word and set-tag bytes. A header is a
property set only when all `N` records parse to the end of the set.

### 2.2 Document units

The property set with index `2` stores the document unit settings as type-2
records. The record names identify the settings; the record order and the
record identifiers do not.

| Record name | Setting |
| --- | --- |
| `DefaultDistancePrimary` | Length unit code |
| `DefaultDistanceSecondary` | Second length unit code of a compound display |
| `DefaultDistanceTertiary` | Third length unit code of a compound display |
| `DefaultDistancePrecision` | Displayed decimal places of a length |
| `DefaultAnglePrimary` | Angle unit code |
| `DefaultAngleSecondary` | Second angle unit code of a compound display |
| `DefaultAngleTertiary` | Third angle unit code of a compound display |
| `DefaultAnglePrecision` | Displayed decimal places of an angle |

Outer version fields remain open in
[DR-1011](solidedge-open-items.md#dr-1011-governing-versions).

The primary code is the document unit. A secondary or tertiary code of
`345` selects no unit.

The decoder states the two precision values as attributes of the root product
definition, with the record name and the stored value. It charges
`settings.not-transferred` for a secondary or tertiary code other than `345`,
for a setting that is not a type-2 record, and for a setting that two sets with
index `2` store with different values.

The length unit codes are below. An option that has abbreviated and full
display forms has one code for each form.

| Code | Unit |
| ---: | --- |
| 59 | metre |
| 60 | nanometre |
| 61 | millimetre |
| 62 | centimetre |
| 63 | kilometre |
| 64 | inch |
| 65 | foot |
| 66 | yard |
| 67 | mile |
| 68 | tenth of an inch |
| 69 | hundredth of an inch |
| 70 | thousandth of an inch |
| 71 | rod |
| 72 | pole |
| 74 | chain |
| 76 | furlong |
| 360 | foot, abbreviated |
| 361 | inch, abbreviated |

The angle unit codes are:

| Code | Unit |
| ---: | --- |
| 77 | radian |
| 78 | degree |
| 79 | minute of arc |
| 80 | second of arc |
| 81 | gradian |
| 357 | degree, abbreviated |
| 358 | minute of arc, abbreviated |
| 359 | second of arc, abbreviated |

A compound display adds smaller units to the primary unit. The
foot-and-inch display stores the foot code as primary and the inch code as
secondary, each in the same display form. The degree-minute-second display
stores the degree code as primary, the minute code as secondary, and the
second code as tertiary.

The document units are display settings. They do not change Parasolid
coordinates, which are in metres for every unit setting.

`PSMcluster0` also stores the five style labels `ANSI (mm)`, `ANSI (cm)`,
`ANSI (m)`, `ANSI (in)`, and `ANSI (ft)` in every document. Each label is a
little-endian `u32` UTF-16 code-unit count followed by that many UTF-16LE
code units. The labels list the available styles and do not select the
document units.

### 2.3 Material

The root stream whose name is the code unit `0x0005` followed by
`K4teagxwOttdbfkuIaamtae3Ie` holds the material of a part or sheet-metal
document as an OLE property set (MS-OLEPS). All integers are little-endian.
The stream starts with a 48-byte header.

| Offset | Field |
| ---: | --- |
| 0 | `u16` byte-order mark `0xFFFE` |
| 28 | GUID format identifier of the first section |
| 44 | `u32` offset of the first section in the stream |

The format identifier is `cc024fca-6eb5-11ce-8aa2-08003601e988`.
The section starts with an 8-byte header: its `u32` byte length and a `u32`
property count. One 8-byte entry for each property follows: the `u32` property identifier
and the `u32` offset of its value from the start of the section. A value starts with a `u32`
type. Type `31` is a text: a `u32` count of UTF-16LE code units, which includes
the final NUL code unit, and the code units. Type `5` is an `f64`.

| Property | Name in the property dictionary | Type |
| ---: | --- | --- |
| 3 | `Material` | text |
| 20 | `Face Style` | text |
| 21 | `Fill Style` | text |
| 22 | `Virtual Style` | text |
| 24 | `Coef. of Thermal Exp` | `f64` |
| 25 | `Thermal Conductivity` | `f64` |
| 26 | `Specific Heat` | `f64` |
| 27 | `Modulus of Elasticity` | `f64` |
| 28 | `Poisson's Ratio` | `f64` |
| 29 | `Yield Stress` | `f64` |
| 30 | `Ultimate Stress` | `f64` |
| 31 | `Elongation` | `f64` |

Property 3 is the material name. An empty name selects no material. A document
can store property 3 only. The dictionary can omit the names of properties 20
to 31; the identifiers do not change. The property set stores no density.

The density of the part is key id `1` in group `2` of the variable table (§15.1), in kilograms
per cubic metre. The value `0` states no density. An older document has no
variable table and states no density.

`PartsLiteData` (§12.2) can store the mass and the volume of the part as named
variables. A variable record is a `u32` zero word, a `u32` identifier, a `u32`
name count `n`, a name of `n` UTF-16LE code units without a NUL code unit, a
`u32` unit type and an `f64` value. The variable `Mass` has the unit type `3`
and is in kilograms. The variable `Volume` has the unit type `56` and is in
cubic metres. The mass divided by the volume is the density.

The decoder states the material and the density on each design body of the
document (§12.1), and on the root product definition when no body has the
design role. Properties 20 to 31 stay attributes of the material with their
stored values, and `material.property-untyped` names those that are not empty
or zero. Property 20 names a face style of the style library (§16.2). When each
design body is bound to the library style with that name, the appearance states
property 20 and the loss does not name it. The units of properties 24 to 31 are open in
[DR-4420](solidedge-open-items.md#dr-4420-units-of-the-material-properties).

When the document stores one mass and one volume and their quotient differs
from the density of the variable table by more than one part in 10^6, the
decoder states the density of the variable table and charges
`material.density-disagrees`. This reading assumes that the mass and the volume
are out of date. A named material without a positive density, or a variable
table that does not read, charges `material.density-unread`. A property set
that does not read charges `material.record-unread`. A property 20 to 31 that
does not read, or one that has a value in a document that names no material,
charges `material.property-unread`.

## 3. PSM object storage

### 3.1 Objects, clusters and space maps

The `PSM` streams store the document's object graph. An object identifier is
a little-endian `u32`. Its bits 13 and above select the cluster, and its low
13 bits are the serial in that cluster. Cluster 0 is the stream
`PSMcluster0`. The space map of cluster `K` is the stream
`PSMspacemap/0x%08x` named by `K << 13`, so cluster 0 has
`PSMspacemap/0x00000000`.

A space map starts with a 12-byte header. All fields are little-endian.

| Offset | Field |
| ---: | --- |
| 0 | ASCII `sseg` |
| 4 | `u16` item count `A` |
| 6 | `u16` count of items without a body |
| 8 | `u16` next free serial |
| 10 | `u16` free-list count `F` |

`F` `u16` free serials follow the header. `A` items follow them in
ascending identifier order and end at the stream end. An item is a `u16`
length `L` and `L` bytes:

| Item offset | Field |
| ---: | --- |
| 0 | `u16` length `L` |
| 2 | `u32` object offset in the cluster stream |
| 6 | `u32` object identifier |
| 10 | `u16` form word; bits 6 and above are the object's form |
| 12 | `u16` |
| 14 | `u16` |
| 16 | `u16` flags; bit `0x2000` selects the class rule in §3.3 |

An item with `L` = 16 has no body. A longer item carries a body of `L` − 16
bytes after the flags.

A cluster stream starts with the `u32` value `0x6C90F544` and a `u32` object
count equal to the sum of the item counts across the space maps assigned to
that cluster stream in `PSMclustertable`. When one space map supplies the
stream, the count equals that space map's item count. The objects follow,
ordered by offset. An object starts at its item's offset and ends at the next
item's offset, or at the stream end for the last item. An object starts with an
8-byte frame:

| Offset | Field |
| ---: | --- |
| 0 | `u16` `0x5151` |
| 2 | `u16` form, equal to the item's form word shifted right by 6 |
| 4 | `u32` object identifier, equal to the item's identifier |

Cluster loading rejects duplicate object identifiers across the assigned space
maps and reads an object only when its frame matches its item, including the
repeated identifier. It does not reject a cluster solely because an item
identifier carries other upper cluster bits.

`PSMclustertable` assigns cluster identifiers to cluster streams. It starts
with a 12-byte header. All integer fields are little-endian.

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | ASCII `clst` | `clst` |
| 4 | `u32` entry count `E` | |
| 8 | `u32` marker | `16` |

`E` entries follow back to back and end at the stream end. Each entry starts
with an 11-byte fixed prefix:

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | `u32` stream-name byte length `n` | even, at least `2` |
| 4 | `u8` entry flag | `1` |
| 5 | `u16` entry index | `0` through `E` − 1 |
| 7 | `u32` cluster count `C` | |

`C` `u32` cluster identifiers follow the prefix, and `n` bytes of UTF-16LE
stream name ending with one NUL code unit follow the identifiers. Each cluster
identifier `K` names the space map `PSMspacemap/0x%08x` for `K << 13`. When a
cluster fills its 13-bit serial space, additional cluster identifiers assigned
to `PSMcluster0` store their objects in `PSMcluster0` alongside cluster `0`.
When `PSMclustertable` is absent, cannot be read, or does not parse, the
decoder assumes cluster `0` uses `PSMspacemap/0x00000000`, still checks the
cluster header object count against that space map, and charges
`container.cluster-table-assumed` once for the document. When
`PSMclustertable` parses and names a missing or unreadable space map, the
cluster does not load.

### 3.2 Type table

`PSMtypetable` contains two consecutive sections. Each section has a 20-byte
header that starts with ASCII `ePyT`. The `u16` values at header offsets 10
and 14 are equal and give the section's record count.

The first section holds `N` named declarations, starting at stream offset 20.
A declaration has this layout:

| Offset | Field |
| ---: | --- |
| 0 | 16-byte class GUID |
| 16 | `u32` declaration index, from `0` through `N` − 1 |
| 20 | `u16` `1` |
| 22 | `u16` relation word |
| 24 | `u32` metadata word |
| 28 | `u16` class-name byte count `n` |
| 30 | ASCII class name of `n` bytes, ending with one zero byte |
| 30 + `n` | `u16` byte count `m` of a second text field |
| 32 + `n` | second text field of `m` bytes |

In an assembly with user reference planes, the declarations
`JAsmRefPlane` and `ReferencePlaneObject` carry `0x000E` at offset 22.
This value stays constant when the user plane count or plane distance changes.
An assembly with only its base planes carries `0xFFFF` in both declarations.
The declaration GUIDs and text fields stay constant across these forms.

The relation word is `0xFFFF` or a finite code. It has the same suffix
boundaries in both forms. The meaning of a finite code is open (DR-1258);
the decoder reads the declaration and charges `feature.type-relation-unread`.

The next declaration starts at offset 32 + `n` + `m`. The second section
starts after the last declaration. It holds `K` compact records of 26 bytes,
starting 20 bytes after its header: a 16-byte GUID and ten bytes, with a
`u16` value `V` at record offset 18. The second section ends at the stream
end.

### 3.3 Object class

The class of an object is a named declaration. Let `f` be the object's form
and `Q` the flags of its space-map item. The class is declaration `f` when
`Q` has bit `0x2000` set, when `f` ≥ `K`, or when compact record `f` has
`V` = `0xFFFF`. Otherwise the class is declaration `V` of compact record
`f`. Form numbers differ between documents; class names identify classes.

The legacy class names `PartObject` and `JMPartOwner` identify feature
storage. `Feature Navigator View` identifies the legacy navigator view.

### 3.4 Dynamic attribute clusters

`PSMclustertable` (§3.1) can assign additional cluster streams alongside
`PSMcluster0`. Each uses the same cluster header, object frame, and
`PSMspacemap/0x%08x` framing:

- `Dynamic Attributes Metadata` stores schema objects:
  - `TypeLibLocater`: after the 8-byte object frame, a `u32` UTF-16LE
    code-unit count `n` followed by `2n` bytes ending with one NUL code unit.
  - `AttrSetTable`: a `u16` entry count `c` followed by `c` 20-byte entries,
    each holding a 16-byte set GUID and a `u32` `AttrSetDef` object identifier.
  - `AttrSetDef`: a `u32` set index, `u16` `0`, `u32` version `2`, a `u32`
    field count `F`, and `F` 5-byte descriptors whose first byte is the field
    tag (`0x03` and `0x13` are 4-byte scalars, `0x10` is NUL-terminated ASCII,
    `0x12` is NUL-terminated UTF-16LE).
- `Unclustered Dynamic Attributes`, `JAsmRefAttr`, and
  `JAsmPhysicalPropertiesAttr` store value objects whose 18-byte prefix is the
  8-byte frame, a `u32` owner object identifier, a `u16` set index, and a
  `u32` payload byte length `L`:
  - `AttrSetValues` payloads begin with `F` little-endian `u16` field
    offsets into the `L`-byte payload (where `0` marks an absent field), in
    non-decreasing order within `[2F, L]`.
  - `CLSID_FreeFormAttrSet` uses set index `0xFFFF`. Its payload begins with
    a `u16` entry count and the low 16 bits of `L`, followed by entries of
    `(u16 type, u16 length, length - 4 bytes)` ending at offset `L`.

Five canonical set GUIDs occur across part, sheet-metal, and assembly files:

| GUID | Fields | Meaning |
| --- | ---: | --- |
| `42d31160-e2a9-11ce-951b-080036892c02` | 4 | ASCII object name (field 0) and metadata |
| `79d23e30-2bc4-4fac-b8f1-86f194e53422` | 4 | UTF-16LE object name (field 0) and metadata |
| `0452b1ef-80c5-4b77-a419-3bbb7a47716e` | 7 | Assembly reference label (`JAsmRefAttr`, field 4 UTF-16LE) |
| `1df20990-c109-11ce-addf-08003601ec0e` | 14 | Assembly physical properties (`JAsmPhysicalPropertiesAttr`) |
| `c7ccb2b0-9696-11ce-9946-0800368f1702` | 13 | Part mass properties (`CLSID_JMPhyProps`) |

In the 13-field part mass-properties set (`c7ccb2b0-...`), fields 0..12 store
volume (m³), center of volume (m), surface area (m²), origin inertia tensor
(3×3 `f64`), principal moments about center of mass (3 `f64`), principal axes
(3×3 `f64`), accuracy, radii of gyration (3 `f64`), computed flag (`u32`, `1`
when valid), density (kg/m³), mass (kg), center of mass (m), and accuracy.
When `computed == 1` and `volume * density` agrees with `mass` (and any
existing variable-table density) within `1e-6`, the decoder fills missing
`mass` and `center_of_mass` on the sole design body's `MassProperties`.
Missing feature, sketch (including sole-member `CLSID_JProfileSet`), and
occurrence names are filled from the corresponding name sets without
overwriting existing names; where a sketch is owned by a sketch feature, the
name goes on the owning feature instead of the sketch. An object that the name
sets give two different names gets neither. An assembly
physical-properties stream is
accounted for only when all value fields are zero and fields 6..8 equal the
identity frame. Any cluster whose schema or objects fail strict validation
remains unaccounted for in `container.streams-undecoded`.

## 4. Feature order

### 4.1 Feature navigator object

One cluster-0 object holds the ordered feature list. Its frame is followed by
a `u32` flag word and the GUID `{44F66D50-4DD1-11CE-BF4E-08003601C72A}` at
object offset 12. The rest of the object has this sequence. All integers are
little-endian `u32` values.

| Field | Content |
| --- | --- |
| first list | count `a`, then `a` object identifiers |
| second list | count `b`, then `b` object identifiers |
| constant block | 147 bytes |
| navigator name | `31`, then ASCII `JMFeatureNavigatorPartModified` and one zero byte |
| solver record | optional: 115 bytes, `20`, then ASCII `SEPartSolveFunction` and one zero byte |
| constant block | 68 bytes |
| two words | `0`, `0` |
| section count | `1`, `2` or `3` |
| sections | the counted sections |
| final word | |

A section has this layout:

| Field | Content |
| --- | --- |
| kind | `0` flat pattern, `1` ordered, `2` synchronous |
| owner | identifier of the `CLSID_JMPartOwner` object of the section, or `0` in a document without features |
| last feature | identifier of the last feature that the rollback position builds (§4.3) |
| entry count | `M` |
| entries | `M` pairs of a link word and an object identifier |

The final word is a `u32` state value. Its relation to saved feature state is unresolved (DR-1259). The reader does not use it.

One more `u32`, a duplicated non-zero `CLSID_JProfileSet` identifier with or
without one more `u32`, or an opaque 32-byte block can follow the final word.
The reader does not interpret the 8-byte, 12-byte or 32-byte block and charges
`feature.navigator-tail-unread`. The object then ends.

The link word is `0` for a feature-tree item. In a document with multiple
sections, the link word `1` marks the `JMSimplifiedBaseFeatureAssocCFunction`
part that gives a section the result of another section as its input, or a
`CLSID_SERegionProfile`, `SEDirectEditFeatureAssocFunc` or base
`ReferencePlaneObject` entry; the reader skips every entry with link word `1`
outside the first three base-plane positions. In a document with one section,
the link word `1` marks either a `CLSID_SERegionProfile` entry or a
`CLSID_JMPart` entry with function `SEDirectEditFeatureAssocFunc`. A
`CLSID_SERegionProfile` entry is a derived sketch region and not a feature-tree
item; the reader skips it and positions rollback before the next feature-tree
item when the section's last feature names it. A `SEDirectEditFeatureAssocFunc`
entry stays in the feature list as a native operation.

No two sections have the same kind. The build order is the synchronous
section, then the ordered section. The
stored order of the sections does not state the build order. The first three
entries in build order are the three base reference planes, of class
`ReferencePlaneObject`. The other entries with the link word `0` are the
feature-tree items in order. The rollback position is the last feature of the
ordered section, or of the synchronous section when the ordered section
states `0`. When that identifier names an entry that is not a feature-tree
item, the items before that entry in build order are built.

The flat-pattern section holds the features of the flat pattern. The decoder
does not state them and charges `feature.flat-section-unread`.

The feature of a synchronous section has the function
`SEDirectEditFeatureAssocFunc`. The `u32` at object offset 33 of the section
owner is its body entry count (§12.3). When the count is `0`, the decoder
reads the synchronous section as empty, does not state this feature and
charges `feature.synchronous-empty-assumed`. When the count is not `0`, the
feature is a native operation. See DR-4065A.

When the sections list an object more than one time, the decoder keeps the first
entry and charges `feature.storage-unread` for each other entry.

A `CLSID_JMPart` or `CLSID_JMGroup` object can be absent from all sections.
The carrier part of a listed group (§4.2, §8.1) and the results of a listed
mirror or smart-pattern group (§8.3) belong to that group. A listed multi-hole
`JMUserDefinedPatternFunction` group expands into a folder over its chained
child `JMHoleFunction` parts (§8.3). In a feature order that uses the
predecessor chain, the parts that a
mirror group replaces, and the group that lists them (§4.2), belong to the
mirror group. A part that the section view owner holds is a section view and
not a feature. A `CLSID_JMPartOwner` object with the name `PROCEDURE` holds
procedural objects outside the feature navigator; the decoder charges
`feature.unlisted` for each such absent object and states that a `PROCEDURE`
owner holds it. The decoder charges `feature.unlisted` for each other absent
object and names its function. When the document stores a body without the
construction role (§12.1) and no active listed feature can change a body, the
decoder charges `feature.body-source-unread`.

The section view owner is the `CLSID_JMPartOwner` object with the name
`SECTIONVIEWMANAGER`:

| Offset | Field |
| ---: | --- |
| 12 | `u32` `19`, the byte count of the name with its zero byte |
| 16 | ASCII `SECTIONVIEWMANAGER` and one zero byte |
| 44 | `u32` count `N` of section views |

`ceil(N / 8)` bytes follow the count. `N` entries of 16 bytes with the layout
of §12.3 follow. Each entry names one `CLSID_JMPart` object, which has no
function name.

The procedural owner is the `CLSID_JMPartOwner` object with the name
`PROCEDURE`:

| Offset | Field |
| ---: | --- |
| 12 | `u32` `10`, the byte count of the name with its zero byte |
| 16 | ASCII `PROCEDURE` and one zero byte |
| 58 | `u8` `3` |
| 59 | `u32` count `N` of procedural entries |

`ceil(N / 8)` bytes follow the count. `N` entries of 16 bytes with the layout
of §12.3 follow. Each entry names a `CLSID_JMPart` or `CLSID_JMGroup` object
absent from the feature navigator.

A feature is an object of class `CLSID_JMPart` or
`CLSID_JMGroup`. A feature-tree folder is an object of class
`CLSID_JMFeatureGroup`.

### 4.2 Feature kind

Older type declarations use `PartObject`, `GrouFeatureObject`,
`JMPartOwner` and `JMPartReference Object` for `CLSID_JMPart`,
`CLSID_JMGroup`, `CLSID_JMPartOwner` and `CLSID_JMPartReference`.
`ReferencePlaneObject` keeps its name.
`Pattern Profile Object`, `JDim Object`, `Hole Data Holder`,
`TopologyProxyObject`, `Construction object` and
`linear key-point extent Object` use `CLSID_JPatternProfile`,
`CLSID_JDim`, `CLSID_JMHolePropData`, `CLSID_JMTopologyProxy`,
`CLSID_JMConstruction` and `CLSID_JMKeyPointExtent` layouts under
`feature.legacy-operands-assumed`.
`ProfileSet Object`, `Profile Object`, `Profile2d Object`, `Line Object`, `Circle Object`,
`Arc Object`, `Hole2d Object`, `Point Object`, `BspCurve Object`,
`ReferenceAxisObject` and `Rectangular Pattern Object` use `CLSID_JProfileSet`, `CLSID_JProfile`, `CLSID_JProfile2d`,
`CLSID_JLine2d`, `CLSID_JCircle2d`, `CLSID_JArc2d`,
`CLSID_JHole2d`, `CLSID_JPoint2d`, `CLSID_JBspCurve2d`, `CLSID_JMRefAxis` and
`CLSID_JPattern2d` layouts under
that assumption. The decoder charges the code when an object of one of
these classes is in the features, assembly patterns or drawing dimensions
that it reads, with or without a `PartObject` declaration.
The older base-tab profile, thickness and side slots are four bytes before
the corresponding slots in §5.3 and §15.2. The decoder applies this shift
under the same assumption code.

The little-endian `u32` at function-name end + 40 is the predecessor
object identifier. Zero starts the chain. When the document has no part
navigator, or when its navigator does not parse and its parts have the older
class `PartObject`, the decoder uses this chain under `feature.chain-assumed`.
Another navigator that does not parse charges `feature.storage-unread` and
states no order. Each part must
occur once in one chain, with one root and no missing target, branch or
cycle. An invalid chain charges `feature.storage-unread` and states no
order. For older feature storage, the loss identifies an absent predecessor
target, a missing or repeated root, a branch, a disconnected cycle, or an
ambiguous carrier. The owner
list does not state tree order. The rollback position comes
from the `CLSID_JMPartOwner` object (§4.3). When that object does not state it,
the decoder charges `feature.rollback-unread`. The decoder reads the
suppressed state of an older object at the offsets of §4.3 under
`feature.legacy-operands-assumed`.

A predecessor can be a construction object (§12.1). The object stores a
`u32` byte count, then an ASCII function name that starts with `JM` and ends
with one zero byte. Its predecessor identifier is at the same offset,
function-name end + 40. The object is a member of the chain and has its own
place in the feature order. The decoder adds each construction object that a
predecessor link reaches, and applies the chain rules to parts and
construction objects together. A construction object that does not have
exactly one such name, or that ends before the slot, starts the chain. The
decoder names these assumptions in the text of `feature.chain-assumed`. Two
features with one construction object as predecessor are a branch.
A document with construction objects and no part uses the same predecessor
rules for its construction objects. A lofted construction surface with a zero
predecessor and a part slot that names the last feature follows that feature.
This reading requires one such surface and charges `feature.chain-assumed`.

Groups and construction objects that have no place in the chain are not
stated; the loss text gives their number.

A group replaces its carrier part in the chain. In the navigator form,
the carrier identifier is at group offset 106 (§8.1). Older group forms
use offset 107 for a fast pattern and offset 125 for a fast mirror.
Other part references occur at 98, 111, 261, 289, 349 and 377, or at
104, 120, 288, 320, 340 and 368. These references do not select a carrier. A slot
must name a part with a mirror or pattern function:
`JMMirrorCopyFunction`, `JMUserDefinedPatternFunction`, `JMFastPatternFunction`,
`JMBodyPatternFunction`, `JMSmartPatternFunction`, `JMFastMirrorFunction` or
`JMGroupDummyFastPatternFunction`. The decoder assumes the unique matching
carrier under `feature.chain-assumed`. Conflicting carriers leave the chain
unread. References to groups in predecessor slots resolve through their carriers.

A pattern group can store the function name `JMUserDefinedPatternFunction` in
its own object, as a `u32` byte count and the ASCII name with one zero byte.
Such a group names no carrier. It stores these fields after the end of its
function name, including the zero byte:

| Bytes after the name | Field |
| ---: | --- |
| 32 | `u32` `0x80000010` |
| 36 | `u32` member count `c` |
| 40 | `u32` `0x80000000` |
| 44 + 20·`k` | `u32` identifier of member `k`, from 0 to `c` − 1 |
| 52 + 20·`c` | `u32` identifier of the item before the group |

The members are parts of the chain, in chain order. Each member keeps its own
operands and its own predecessor slot. The item before the group is the part
or the group that precedes the first member. When it is a group, the last
member of that group is the predecessor of the first member. The decoder
states the group as a folder over its members, immediately before the first
member. The decoder names this assumption in the text of
`feature.chain-assumed`. An identifier `0` states no item before the group. A
group does not get a place when its members are not one run of the chain, when
its predecessor disagrees with the chain, or when another group lists one of
its members. A rollback position that names such a group is the position after
its last member.

A mirror group can store the function name `JMMirrorCopyFunction` in its own
object in the same form. It names no carrier and stores these fields after the
end of its function name:

| Bytes after the name | Field |
| ---: | --- |
| 40 | `u32` identifier of the part before the first created part |
| 68 | `u32` identifier of the mirror plane |
| 88 | `u32` `0x80000010` |
| 92 | `u32` seed count `s` |
| 96 | `u32` `0x80000000` |
| 100 + 20·`k` | `u32` identifier of seed `k`, from 0 to `s` − 1 |

A seed is a part or a group. A pattern group as a seed stands for its members.
The mirror group lists its results before the function name: one part, or one
group that stores no function name. That second group lists the created parts
in its own object. A result list is a `u32` count and that many `u32`
identifiers. In one form the first identifier is 5 bytes after the start of the
count and the identifiers are 13 bytes apart. In the other form both distances
are 16 bytes. The position of the list in the object varies.

The created parts are one run of the chain, directly after the part that the
mirror group names at 40. The list order can differ from the chain order. The
mirror group replaces the created parts in the feature order and reads as a
mirror of its seeds (§8.2) under `feature.mirror-layout-assumed`. A mirror
group does not get a place when its plane does not read, when no result list
or more than one run agrees with the chain, when another mirror group lists one
of its parts, or when a seed is not in the feature order before it. Its created
parts then stay in the order. A rollback position that names a created part of a
placed mirror group is the position of that group. DR-4389 lists the fields of
these groups that are not read.

A `JMPartCopyFunction` reads as a linked stored body under the assumption in §6.6. Unread operands mark the feature unstated. See DR-1017.

`SEDirectEditFeatureAssocFunc` and `JMBodyFeatureAssocFunc` read as stored base
geometry (`StoredOrigin::Base`). The decoder links each feature to the body
identifier whose `CLSID_JMPartOwner` body record (§12.3) names the
feature object as creator. It retains the record kind and body key in
`solidedge:body-kind` and `solidedge:body-key`, and the function name in
`solidedge:body-function`. When no owner record matches,
when the owner record lists additional features besides the creator (so the
stored body holds the state after those features rather than after this
feature), or when the body key is not decoded in the primary partition,
`bodies` stays absent, the feature members are marked unstated, and
`feature.stored-body-unread` is charged. A `CLSID_JMConstruction` object with
function `JMBodyFeatureAssocFunc` reads as a stored base body with
`feature.stored-body-assumed`.

The `u32` at object offset 8 of a `CLSID_JMPart` object is its state word.
Bit `0x10` set states that the feature is suppressed. Bit `0x08` set marks a
feature that Solid Edge keeps in the feature list but does not apply, for
example a chamfer that it cannot make. The stored body does not show such a
feature. When bit `0x08` is set and bit `0x10` is clear, the decoder states the
feature as suppressed and charges `feature.not-applied-assumed`.

A `CLSID_JMPart` object stores its function name. The `u32` at object offset
132 is a byte count `L`, and `L` bytes follow it. A `u32` byte count `s`
follows them, then `s` bytes of ASCII function name ending with one zero
byte. The function names are:

| Function name | Feature |
| --- | --- |
| `JMProtrusionFunction` | extruded protrusion |
| `JMCutoutFunction` | extruded cutout |
| `JMSheetMetalCutoutFunction` | extruded cutout of a sheet-metal part |
| `JMRevolvedProtrusionFunction` | revolved protrusion |
| `JMRevolvedCutoutFunction` | revolved cutout |
| `JMMultiSweepProtrusionFunction` | swept protrusion |
| `JMMultiSweepCutoutFunction` | swept cutout |
| `JMHelixProtrusionFunction` | helical protrusion |
| `JMHelixCutoutFunction` | helical cutout |
| `JMLoftedProtrusionFunction` | lofted protrusion |
| `JMLoftedCutoutFunction` | lofted cutout |
| `JMHoleFunction` | hole |
| `JMThreadFunction` | thread |
| `JMAddDraftAssocFuntionEx` | draft |
| `SEMoveFaceAssocFunction` | move face |
| `JMRoundFunction` | round |
| `JMChamferFunction` | chamfer |
| `JMThinwallAssocFunctionNew` | thin wall |
| `JMBaseTabFunction` | sheet-metal base tab |
| `JMTabFunction` | sheet-metal tab |
| `JMInsertBendFunction` | sheet-metal inserted bend |
| `JMBaseContourFlangeFunction` | sheet-metal base contour flange |
| `JMFlangeFunction` | sheet-metal flange |
| `JMMultiFlangeFunction` | sheet-metal flange |
| `JMLoftedFlangeAssocFunc` | sheet-metal lofted flange |
| `JMHemAssocFunction` | sheet-metal hem |
| `JMUnfoldFunction` | sheet-metal unfold |
| `JMRefoldFunction` | sheet-metal refold |
| `JMCloseCornerAssocFunction` | sheet-metal closed corner |
| `JMScaleBodyFunction` | body scale |
| `JMMultibodyBooleanFunction` | multibody Boolean (`Combine`) |
| `JMRibAssocFunction` | rib |
| `JMPartCopyFunction` | linked part copy |
| `JMBodyStateToggleAssocFunction` | conversion of a construction body to a design body |
| `SEDirectEditFeatureAssocFunc` | synchronous base body without history |
| `JMBodyFeatureAssocFunc` | stored base body |

Construction objects (`CLSID_JMConstruction`) store a single counted ASCII
`JM` or `SE` function name; `SEFaceOffsetAssocFunction`,
`JMCopySurfaceAssocFunc`, and `SEDerivedCurveAssocFunction` classify into
`Offset`, `Extract`, and `Curve` families respectively. A `CLSID_JMPartOwner`
named `SYNC_COORSYS` or `SECTIONVIEWMANAGER` holds no part features and does
not trigger `feature.navigator-absent`.

A `CLSID_JMGroup` feature is a mirror copy or a pattern.

### 4.3 Feature state and folders

The `u32` at object offset 12 of a `CLSID_JMGroup` object is its suppressed
state. The value `1` states that the feature is suppressed and the value `0`
states that it is not. `CLSID_JProfile` stores zero at offset 8 with no `JM*`
header marker or `0x0500xxxx` state word and carries an unexplained `u32` flags
word at offset 22. The suppression bit for `CLSID_JProfile`,
`CLSID_JMCoordinateSystem` and `ReferencePlaneObject`
is unconfirmed; those classes leave `suppressed` absent and charge
`feature.suppression-unread` (DR-4530).

The last-feature identifier of the navigator (§4.1) is the rollback
position. The features up to and including that feature are built. The
listed features after it are rolled back. When the identifier is the last
listed feature, no feature is rolled back. The navigator order gives this
position even when the referenced object is unreadable: decoded features
after that entry are rolled back. When the identifier names no entry of the
navigator, the decoder charges `feature.rollback-unread` and states no
rollback: the stored bodies are the state after the timeline, at a rollback
that is not stated (cadir-v11.md §5.3). The `CLSID_JMPartOwner` object
stores the same position: after the ASCII text
`JMTransmigrateAssocFunction` and its zero byte, the `u32` values at offsets
60, 64 and 68 are `16`, `0x80000000` and the identifier of the last built
feature, or `0` when no feature is rolled back.

A `CLSID_JMFeatureGroup` object lists the features of one folder. The `u32`
at object offset 8 is the member count `c`. `c` pairs follow it, each the
`u32` value `1` and a member object identifier, in feature-tree order. The
navigator lists the folder entry immediately before its first member, and
lists each member as an entry of its own.

The stream `PartsLiteData` stores the name of each feature-tree item. A name
record is a `u32` count `n`, then `n` UTF-16LE code units whose last unit is
zero, then the `u32` identifier of the object that the name belongs to. The
name of a folder is the name of the record that carries the identifier of its
`CLSID_JMFeatureGroup` object. A folder that has not been renamed stores its default name.

## 5. Sketches

### 5.1 Profile objects

A profile is a group of cluster-0 objects with consecutive identifiers: a
`CLSID_JProfileSet` object `S`, the `CLSID_JProfile` object `S` + 1, and
the `CLSID_JProfile2d` object `S` + 2. A profile can be consumed by a feature or listed directly in the navigator. All lengths are metres and all angles are radians.
In some documents the `CLSID_JProfile2d` object has another identifier; the
identifier at offset 127 of the `CLSID_JProfile` object names it.

A `CLSID_JProfileSet` object groups one or more `CLSID_JProfile` objects that
share a sketch frame. It stores two counted lists of profile identifiers
followed by the trailing marker of a `CLSID_JProfile2d` object:

| Offset | Field |
| ---: | --- |
| 8 | `u8` `1` |
| 9 | the class identifier `{44F66D50-4DD1-11CE-BF4E-08003601C72A}` |
| 25 | `u32` entry count `a` of the first profile list |
| 29 | `a` `u32` `CLSID_JProfile` identifiers |

A second counted list follows immediately after the first list: a `u32` entry
count `b` and `b` `u32` `CLSID_JProfile` identifiers. An optional `u32` `0`,
then `u32` `1` and the 16-byte class identifier
`40 11 7d ba 44 76 1b 10 ac 07 08 00 36 01 b1 4e`, end the lists. A
`CLSID_JProfile` belongs to at most one profile set with no duplicate entries.
`CLSID_JPatternProfile` objects belong to no profile set.

All profiles of a multi-profile `CLSID_JProfileSet` store the same origin,
plane normal and local x axis. When a profile set lists multiple readable
profiles whose stored frames are equal, the decoder emits one sketch for the
profile set holding all curves and relations of its member profiles in stored
order (first list, then second list). Its identifier is that of the first
standalone navigator profile in the set, or otherwise the profile claimed
earliest in feature order. Its native options `solidedge:profile-set-object`
and `solidedge:profile-set-profiles` record the profile set identifier and the
member profile identifiers in stored order. When a feature attaches its own
plane or source-profile option to member profile `k` (counted from 1 in group
order, for `k` from 2), the option name carries the suffix `-k`. When readable
profiles of a set have different frames, the decoder emits one sketch per
profile. An absent or unreadable profile in a set charges `sketch.unread`, and
the remaining readable profiles stay stated. When a feature consumes every
profile contributing matching entities to the sketch, it selects the whole
sketch; when it consumes only a subset of those profiles (such as holes that
share one profile set), it selects only the entities of the profiles it names.
Duplicate curve or relation member identifiers within one profile set are
stated once in the merged sketch. Each constraint keeps the source profile
identifier of the profile member list that held it. When a merged profile set
contains no standalone navigator profile and either more than one feature uses
profiles from the set or a non-empty profile in the set is unclaimed, the
profile set object owns the sketch as a `Sketch` feature placed before the
first feature that uses it. When a hole selects point entities instead of a
whole sketch, `centers` is omitted.

A navigator entry of class `CLSID_JProfile` names the profile directly. When its header stores profile kind `0`, marker `1`, and a non-zero curve count, the decoder reads it as a standalone sketch without `sketch.standalone-assumed`. Otherwise the decoder reads it as a standalone sketch with `sketch.standalone-assumed`. The profile owns the sketch once. A feature that uses the profile names this sketch and does not state a second one. A member list of another class leaves the operation unresolved. A curve member that does not read charges `sketch.unread`, and the sketch states its other curves. The stored frame supplies placement. `sketch.relations-unread` counts the constraints, dimensions and other members that are not transferred. Trailing profile fields are not read.

A `CLSID_JProfile` object stores the sketch frame:

| Offset | Field |
| ---: | --- |
| 12 | `u8` profile kind: `0` sketch profile (standalone, profile-set, or shared by a feature), `1` open or reference profile, `2` closed feature profile |
| 13 | `u8` `1` |
| 14 | `u16` stored curve count (`0` on empty, unattached, or `CLSID_JProfileSet` profiles) |
| 26 | three `f64`: origin in model space |
| 50 | three `f64`: vector `A`, the plane normal |
| 74 | three `f64`: vector `B`, the local x axis |
| 127 | `u32` identifier of the `CLSID_JProfile2d` object |
| 292 | `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane |

An extended profile has the same frame fields and these references:

| Offset | Field |
| ---: | --- |
| 148 | `u32` identifier of the `CLSID_JProfile2d` object |
| 300 | `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane |

The decoder uses the reference at 127 when it names a profile-2d object.
Otherwise it uses the extended reference when both plane markers match
and the reference at 148 names a profile-2d object. It also uses the
reference at 148 when the `u32` at 126 is `18` and bytes `130..148` hold
UTF-16LE `Profile2d`, without reading offset `300` as a plane reference. It
charges `feature.legacy-operands-assumed`. For the marker form, the extended
plane identifier is retained as the integer native option
`solidedge:profile-plane-object`. Sketch placement uses the stored frame
without a dependency on that plane. The loss names the feature, profile and
plane reference.

The local y axis is `A` × `B`. A point (x, y) of the profile is the model
point origin + x·`B` + y·(`A` × `B`).

A `CLSID_JProfile2d` object lists the profile members. It stores two paired
member tables followed by a third counted list. The `u32` at object offset 8 is
the member count `n` of the first table, and `n` `u32` member identifiers
follow it.

A second member table follows the first member table and holds the current
member list of the profile. It starts at the end of the first one:

| Offset | Field |
| ---: | --- |
| 0 | `u8` `1` |
| 1 | the class identifier `{44F66D50-4DD1-11CE-BF4E-08003601C72A}` |
| 17 | `u32` entry count `c` |
| 21 | `c` `u32` member identifiers |

The first member table holds the origin record paired by index with each entry
of the second member table: the same identifier when the member is unchanged, a
source curve identifier from another sketch (or a seed or parent curve before
copy, split or pattern placement), an absent, deleted or reused identifier from
an earlier edit, or a role sentinel (`0xFFFFFFFD` for construction geometry,
`0xFFFFFFFE` for a reference line, `0xFFFFFFFF` for a revolution axis or
model proxy). It can repeat an identifier when one parent curve splits or
patterns into several current curves.

The decoder reads the second member table as the member list of the profile.
When the second member table is absent, its first 17 bytes do not match, or its
entries do not fit in the object, the decoder reads the first member table as
the member list with no source-curve pairing, skips the sentinels `0xFFFFFFFD`,
`0xFFFFFFFE`, and `0xFFFFFFFF`, applies the rules below to any other absent
identifier, and charges `sketch.current-member-assumed`. In the
second member table, `0xFFFFFFFF` is skipped; an identifier with the same
cluster number as the first held item, absent from the cluster, and listed in
the free list of the space map (§3.1) is read as a deleted member with
`sketch.deleted-member-assumed`; any other absent identifier is an unread
curve with `sketch.unread`.

Detached dimension entries follow the second member table in a third counted
list immediately after the second table:

| Offset | Field |
| ---: | --- |
| 0 | `u32` entry count `d` |
| 4 | `d` `u32` detached dimension identifiers |

The third list ends at an optional `u32` `0` followed by `u32` `1` and the
16-byte class identifier `40 11 7d ba 44 76 1b 10 ac 07 08 00 36 01 b1 4e`.
When `c` is less than `n`, the `n - c` detached dimension entries appear here.
The decoder reads the third list only when that trailer matches, and appends
any non-curve member not already listed to the profile's relation candidates.

The two tables pair by index where the first table has an entry at that index.
When the paired first-table entry is `0xFFFFFFFD`, the curve is construction
geometry. When the paired first-table entry is `0xFFFFFFFE` or `0xFFFFFFFF`
and the member is a line, the line is a reference or revolution-axis line:
`0xFFFFFFFF` sets the centerline flag. If a curve carries the trailing role
word `0x80000016` or `0x80000018` (§5.2), that word decides construction (and
centerline for `0x80000018`, plus `centerline` when `0x80000016` is paired
with `0xFFFFFFFF` on a line) without a loss. If a line paired with
`0xFFFFFFFE` or `0xFFFFFFFF` lacks that trailing word, the decoder marks it as
construction only when it does not join two free ends of the boundary curves
(and is not identical to a boundary line), and charges
`sketch.current-member-assumed`. Construction and centerline curves stay in the
sketch so relations can refer to them, and profile-side walks skip construction
curves.

Several profiles can list the same curve object, or a profile's first member
table can pair a copied, split or patterned curve of its second table with the
source curve object of another sketch. A feature that takes its profile from a
sketch of the navigator can have its own `CLSID_JProfile` object. One feature
can take different curves of a sketch through several profiles.

The decoder states a curve once in each stated sketch that lists it in its
current member list. The identity key of a curve that one stated
`CLSID_JProfile` object lists is the identifier of the curve object. The key
of a curve that several stated `CLSID_JProfile` objects list is the
identifier of the profile object, `-` and the identifier of the curve object.
A pattern profile (§5.4) does not count here, and its curves always have a key
of the second form.

Each sketch states its own curve, and the link to a shared or first-table
source curve is not transferred. The decoder charges
`sketch.shared-curve-link-not-transferred` once, with the number of distinct
source curve objects that several stated `CLSID_JProfile` objects list or
that a stated profile pairs in its first member table with a different curve
of its second member table.

### 5.2 Profile curves

A member of class `CLSID_JLine2d` is a line segment. The four `f64` at
object offsets 10, 18, 26 and 34 are x0, y0, x1 and y1 in the profile
frame: the segment runs from (x0, y0) to (x1, y1). When the object has 46
bytes, the trailing `u32` at offset 42 stores its curve role flags.

A member of class `CLSID_JCircle2d` is a full circle. The `f64` at object
offsets 10 and 18 are the centre x and y in the profile frame, and the
`f64` at offset 26 is the radius. When the object has 55 bytes, the trailing
`u32` at offset 51 stores its curve role flags. Bytes 34 through 50 are not
interpreted.

A member of class `CLSID_JArc2d` is a circular arc. The length of the object
selects its layout. The older class name `Arc Object` (§4.2) occurs with the
55-byte and 63-byte lengths, and the class name does not select the layout. The table gives the
object offset of each field:

| Length | Centre x, centre y, radius (`f64`) | Direction (`u8`) | Start angle (`f64`) | End angle (`f64`) | Role flags (`u32`) |
| ---: | --- | ---: | ---: | ---: | ---: |
| 51 | 10, 18, 26 | 34 | 35 | 43 | none |
| 55 | 10, 18, 26 | 34 | 35 | 43 | 51 |
| 63 | 10, 18, 26 | 42 | 43 | 51 | 59 |

The 51-byte object ends before the role flags and states no curve role.
The two angles are measured from the local x axis towards the local y axis.
The direction byte is the direction in which the arc runs from the start angle
to the end angle: `1` from the local x axis towards the local y axis, `0` in
the opposite sense. Any other value is read as `1` with
`sketch.arc-direction-assumed`.
In the 63-byte object, the `f64` at offset 34 lies between the radius and the direction.
Its value is zero in the records seen, and its meaning is not known. The
decoder assumes that another value does not change the arc and charges
`sketch.arc-field-assumed` (DR-3807). An arc object of another length has no
known layout: the member is unread with `sketch.unread`, and a circular pattern
feature that references the arc is unread with `feature.pattern-unread` (§8.1).
The design arc runs counterclockwise. An arc with direction `0` states the
stored end angle as its start angle and the stored start angle as its end
angle. When the end angle is then below the start angle, the start angle is
less by whole turns, so that it is below the end angle.

For `CLSID_JLine2d`, `CLSID_JCircle2d` and `CLSID_JArc2d`, the role word
`0x80000016` marks construction geometry and `0x80000018` marks a construction
centerline. Any other role word marks neither.

A member of class `Elliptical Arc Object` or `CLSID_JEllipArc2d` is an arc of
an ellipse, in an object of 71 bytes. Lengths are in the profile frame:

| Offset | Field |
| ---: | --- |
| 10 | two `f64`: centre x and y |
| 26 | two `f64`: x and y of the axis vector |
| 42 | `f64` ratio of the other radius to the length of the axis vector |
| 50 | `u8` direction, with the values of an arc |
| 51 | `f64` start angle |
| 59 | `f64` end angle |

The length of the axis vector is one radius. An angle `t` gives the point
centre + cos `t` · `a` + ratio · sin `t` · `b`, where `a` is the axis vector
and `b` is `a` turned by 90 degrees from the local x axis towards the local y
axis. The end angle agrees with this rule. The decoder reads the start angle
with the same rule and charges `sketch.elliptical-arc-assumed` (DR-3807). When
the ratio is more than `1`, the sketch states the other radius as the major
one and turns both angles by 90 degrees. The two angles are in the order that
an arc states them. A zero axis vector or a ratio that is
not positive makes the member unread with `sketch.unread`.

A member of class `CLSID_JPoint2d` is a sketch point in an object of 30 bytes.
Lengths are in the profile frame:

| Offset | Field |
| ---: | --- |
| 10 | `f64` x |
| 18 | `f64` y |
| 26 | `u32` flags |

A member of class `CLSID_JBspCurve2d` is a spline curve.
The spline body starts at object offset 10. The embedded spline of a topology
proxy has the same body (§5.5). These offsets are relative to the start of the
body:

| Offset | Field |
| ---: | --- |
| 0 | `u32` `1` or `2`, not part of the curve |
| 4 | `u32` flag word, not part of the curve |
| 8 | `u32` pole count `n` |
| 16 | `n` pairs of `f64` x and y in the profile frame |

One byte follows the last pole. Then come a `u32` count `m` of distinct
knots, `m` `u32` multiplicities, and `m` `f64` knot values in increasing
order. The first multiplicity is the order of the curve, and the
multiplicities sum to `n` plus the order. A curve that does not meet this
is unread with `sketch.unread`; the sketch states its other curves.
If a curve member does not read, the owning feature has unstated members.
Unread constraints do not set this field.
No weight field is known. Each readable spline is read as polynomial with
`sketch.polynomial-assumed`. The projection of an embedded spline adds no second
charge to that of its sketch spline.

A member of class `CLSID_JKeyPoint2d` joins two curves and stores no
coordinate (§5.5). Members of other classes are constraints, dimensions and
other profile items.

### 5.3 Feature profile

A `CLSID_JMPart` feature with function `JMProtrusionFunction`,
`JMCutoutFunction`, `JMRevolvedProtrusionFunction`, `JMRevolvedCutoutFunction` or
`JMBaseTabFunction` stores the identifier of its profile as the `u32` 72
bytes after the end of its function name (§4.2). A feature with function
`JMHoleFunction`, `JMFlangeFunction`, `JMBaseContourFlangeFunction` or
`JMFastPatternFunction` stores it 68 bytes after the end of its function
name. A feature with function `JMHelixProtrusionFunction` stores it 128 bytes
after the end of its function name. The identifier names a
`CLSID_JProfile` object, or a `CLSID_JPatternProfile` object for a pattern
profile. At most one feature names a profile.

A protrusion or cutout stores a run of profile identifiers. The first is
72 bytes after the end of its function name; each later identifier is 20
bytes after the preceding identifier. The run ends at the first entry that
does not name a `CLSID_JProfile` object or a pattern profile with inline
members (§5.4). Each profile has its own frame and member list (§5.1). A
repeated profile identifier is invalid. The decoder leaves out a profile that
does not read and keeps the others with the extent offsets of the full run (§6). It marks the feature members unstated and charges
`feature.extent-unread`. A run without a profile that reads leaves the feature
unresolved.

The profiles of a run bound one set of regions together. Profile order does
not change the regions. A `JMCutoutFunction` combines profiles of one sketch
(§5.1), each with one closed loop of lines, arcs and circles, as follows:

- Nested loops alternate: remove the outer area, keep the second area as an
  island, and remove the third area inside that island.
- Loops beside each other each remove their area.
- Two loops that cross at two points remove the union of their areas. The
  common area counts once.

The decoder applies the same region reading to other runs and charges
`feature.profile-combination-assumed` (DR-1283): protrusions, sheet-metal
cutouts, more than three nested levels, loops that touch or share curves,
loops that cross at more than two points, three or more profiles with a
crossing, profiles with several loops, chains that close only together,
profiles with splines or ellipses, and profiles in separate sketches, on the
same plane or on different planes. These runs keep their readable curves and extent.

When the profiles belong to one `CLSID_JProfileSet` with equal frames (§5.1),
one sketch holds all of their curves and relations. When they belong to separate sketches (such as
pattern profiles, or a profile set whose frames differ), the feature selects
each sketch in stored order. When a feature names only some profiles of a
multi-profile sketch, it selects only the non-construction curve entities of
the profiles it names.

A feature with function `JMLoftedProtrusionFunction` or
`JMLoftedCutoutFunction` stores the identifiers of its section profiles in
loft order. The first is the `u32` 72 bytes after the end of its function
name. Each later one is 20 bytes after the one before it, and each entry is a
`u32` identifier followed by 16 bytes. The list ends at the first entry whose
identifier names neither a `CLSID_JProfile` object, a pattern profile with
inline members (§5.4), nor a `CLSID_JMTopologyProxy` holding readable edge
records (§7.6). Each profile section lies on the frame of its profile (§5.1),
and its curves are in that frame (§5.2). A `CLSID_JMTopologyProxy` section
reads as its stored edge records without linking to a creating feature and
charges `feature.loft-proxy-section-assumed`. A `JMLoftedCutoutFunction` reads
with a cut boolean and charges `feature.loft-cutout-assumed`.

The section count `n` is the `u32` 64 bytes after the end of the function
name. The `u32` `0x80000010` is 60 bytes after that end, and the `u32`
`0x80000000` is 68 bytes after it. After the section list a loft stores 12
bytes of reference words and the identifier of a `CLSID_JMVertexMap` object at
84 + 20·`n` bytes after the end of the function name.

The guide count `g` is the `u32` 440 + 20·`n` bytes after the end of the
function name. The `u32` `0x80000010` is 4 bytes before it and the `u32`
`0x80000000` is 4 bytes after it. The identifiers of the guide curves follow
in the same entry form as the sections: the first is 8 bytes after the count,
and each later one is 20 bytes after the one before it. Each names a
`CLSID_JProfile` object or a pattern profile with inline members (§5.4). A loft
with no guide curve stores `0`. A guide
profile lies on its own frame (§5.1), and its curves are in that frame
(§5.2).

A loft of an older document can end its operands before the guide count. The
`u32` 436 + 20·`n` bytes after the end of the function name is then not
`0x80000010`, and the `u32` at the guide-count position is not a count. In
this form, operand slots and operand lists follow the section list without a
gap, from 72 + 20·`n` bytes after the end of the function name.

An operand slot has 28 bytes. Its first `u32` is `0x00000010`, and the `u32`
identifier of its object is 8 bytes after its start. The 16-byte class
identifier of the object follows. An empty slot has the same size.

An operand list starts with the `u32` `0x80000010` and the `u32` entry count.
An empty list ends there and has 8 bytes. A list with entries continues with
the `u32` `0x80000000` and entries of 20 bytes in the form of the sections.

The operands end at the first word that starts neither a slot nor a list. The
`u32` 4 bytes after the start of that word is `1`. A loft without a profile in
an operand list has no guide curve. When all entries of an operand list name
profiles, the decoder reads them as guide curves and charges
`feature.loft-guides-assumed`. A list that names a profile and an object of
another class, or operands without the end marker, leave out the guides that do
not read. The loft states its sections and its other guides, the decoder adds
`feature.extent-unread`, and the members of the loft are marked as unstated.

Two `Double Value Object` identifiers are 140 + 20·`n` and 224 + 20·`n` bytes
after the end of the function name. Both store `44` for an open loft and both
store `47` for a closed loft. A closed loft has one periodic face through the
sections. Extent objects that hold another value, or that disagree, add
`feature.extent-unread` and mark the feature as incomplete.

A feature with function `JMMultiSweepProtrusionFunction` or
`JMMultiSweepCutoutFunction` stores two lists of profiles. The first list holds
the trace curves and the second holds the section profiles. A cutout uses the
same operand layout with a cut boolean. A list starts with a 12-byte header:
the `u32` `0x80000010`, the `u32` entry count `n`, and the `u32` `0x80000000`. The header of the
first list starts 60 bytes after the end of the function name. `n` entries
follow the header. An entry has 20 bytes: the `u32` identifier of a
`CLSID_JProfile` object or of a pattern profile with inline members (§5.4), and
the 16-byte class identifier of that object. The
header of the second list follows the last entry of the first list.

The first trace curve is the sweep path. Each further trace curve is a guide
curve of the sweep. A sweep with a single trace curve and a single section has
the section identifier 104 bytes after the end of the function name. The
decoder states each listed profile as a sketch of the feature. It states one
section as a sweep along the first trace curve. It states two or more sections
as a loft through the sections in list order with the first trace curve as its
spine. The further trace curves are the guides in both cases. A list that does not fit in the feature block adds
`sketch.unread`; a profile that is not a stated sketch adds
`feature.extent-unread`.

A trace identifier can name a topology proxy in place of a profile. A proxy
that holds the counted ASCII name `JMGetSmoothEdgeSeq` selects a sequence of
edges of the curve that a construction object made. The `u32` identifier at 6
bytes after that name, which includes its zero byte, names that construction
object. The geometry records of the proxy (§7.6) hold the edges. When the
object is an earlier intersection curve (§12.1), the decoder reads the trace as
these edges in the result of that curve and charges
`feature.sweep-curve-path-assumed`. A record that does not read charges
`feature.selection-unread` and marks the feature as incomplete. A proxy that
holds one or more counted ASCII occurrences of `SEGetSmoothEdgeSeq` or
`JMConnectedEdgeSeqBindFunc` without naming an intersection curve reads its
stored edge records (§7.6) directly as the trace and charges
`feature.sweep-curve-path-assumed`. A proxy that does not name such a curve,
or that holds no readable edge, leaves the sweep unresolved and charges
`feature.extent-unread`.

The sweep scale pair consists of two `Double Value Object` references.
Relative to the end of the section list, the start reference is at byte 600
and the end reference is at byte 628. Each value is a dimensionless scale.
The decoder states a linear scale law from the path start to the path end.
A pair of 1.0 states no scaling. An unread or non-finite pair adds
`feature.sweep-scale-unread` and marks the feature as incomplete; the sweep
retains its profiles and guides.

### 5.4 Pattern profile

A `CLSID_JPatternProfile` object places curves of other profiles on a frame
of its own. A pattern profile with inline members starts with these fields:

| Offset | Field |
| ---: | --- |
| 12 | `u32` member count `n` |
| 16 | `n` `u32` member identifiers |
| 16 + 4·`n` | `u32` member count `n`, repeated |
| 20 + 4·`n` | two bytes |

The members are curve and hole-position objects (§5.2, §7.2). A
`CLSID_JProfile` object lists the same objects, or takes them from its second
member table (§5.1), and more than one pattern profile can list them. `n` curve entries follow the two bytes, one for each
member in member order. The first byte of an entry is its tag, and the tag
gives the entry size:

| Tag | Member | Entry bytes, tag included |
| --- | --- | ---: |
| `0x67` | line | 49 |
| `0x74` | arc | 58 |
| `0x73` | hole position | 42 |

The frame follows the last entry: three `f64` origin, three `f64` plane
normal and three `f64` local x axis, with the meaning of §5.1. This frame can
differ from the frame of the profile that lists the same curves. The member
coordinates are read in the frame of the pattern profile.

The decoder states a pattern profile as a sketch of the feature that names it
and charges `sketch.pattern-profile-assumed`. The sketch holds a copy of each
curve. An edit of the listing profile does not change the copy, so the
decoder names each listing profile with
`sketch.pattern-link-not-transferred`. When only one profile lists members of
the pattern profile, its identifier is the integer native option
`solidedge:pattern-source-profile-object`. An entry with another tag, or a
frame that does not read, adds `sketch.unread`. The two bytes before the
entries, the values in the entries and the fields after the frame are not
read.

### 5.5 Profile constraints and dimensions

A profile member list holds curve objects alongside keypoint, constraint and
dimension objects. Each keypoint selector names a point of a curve in its
stored coordinates: `0x1` selects the stored start, `0x2` selects the stored
end, `0x4` selects the centre (or the point itself for `CLSID_JHole2d`),
`0x20` selects the midpoint of a line, arc or bounded elliptical arc, and
`0x40` selects a `CLSID_JPoint2d` itself. The selector `0x100` on an arc or a
circle is read as an extreme point by the assumption below. For a
clockwise arc or elliptical arc (direction `0`, §5.2), `0x1` maps to the
canonical counterclockwise end and `0x2` maps to the canonical start.

A `CLSID_JKeyPoint2d` object has 46 bytes:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the second curve |
| 34 | `u32` keypoint selector on the first curve |
| 42 | `u32` keypoint selector on the second curve |

The selector `0x100` on an arc or a circle names an extreme point (quadrant) of
the curve. This is an assumption (DR-4524). In a `CLSID_JKeyPoint2d` object of
46 bytes, the extreme point is in the x direction: it is at the x of the centre
plus or minus the radius, and it has the y of the centre. The object does not
store which of the two points it names. The decoder uses the one that is at the
other point of the relation in the saved geometry. CADIR has no keypoint kind for
an extreme point, so the decoder states two constraints: the other point is on
the curve, and the other point is horizontally aligned with the centre. It
charges `sketch.extreme-point-assumed`. The relation stays unread when neither or
both extreme points are at the other point, when the extreme point is not on the
arc, and when the other point is not a point of a curve of the same sketch. The
selector `0x100` on a spline has no known meaning and stays unread.

A `CLSID_JPointOn2d` object has 34 bytes:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the curve whose keypoint lies on the other curve |
| 12 | `u32` identifier of the host curve |
| 30 | `u32` keypoint selector on the curve at offset 8 |

A `CLSID_JAlignHz2d` or `CLSID_JAlignVt2d` object has 74 bytes and aligns two
keypoints along the sketch x or y direction:

| Offset | Field |
| ---: | --- |
| 8 | `u32` `0` |
| 12 | `u32` identifier of the first curve |
| 16 | `u32` identifier of the second curve |
| 46 | `u32` keypoint selector on the first curve |
| 54 | `u32` keypoint selector on the second curve |
| 58 | `f64` reference direction x |
| 66 | `f64` reference direction y |

When the reference direction is a unit vector parallel to the sketch x axis,
`CLSID_JAlignHz2d` states horizontal alignment of the two keypoints and
`CLSID_JAlignVt2d` states vertical alignment.

In `CLSID_JKeyPoint2d`, `CLSID_JAlignHz2d` and `CLSID_JAlignVt2d`, one operand
can name a `CLSID_JMTopologyProxy` representing the sketch frame origin instead
of a sketch curve. In the tags below, `vv` is the variant byte of §7.6:

- A proxy carrying the five-byte tag `0xC8 0x06 0xvv 0xC0 0x02` at offset 16
  with selector `0x40` and equal source object identifiers at offsets 384 and
  412 naming a `CLSID_JMCoordinateSystem` whose 13-`f64` world transform (at
  111 bytes before the end of the coordinate-system object) projects onto
  `(0, 0)` of the sketch frame.
- A proxy carrying the five-byte tag `0xC8 0x06 0xvv 0xC0 0x02` at offset 16
  (or offset 20 when bit `0x80000000` is set in the offset-8 flags word) with
  selector `0x40`, a `CLSID_JProfileSet` identifier immediately after the
  five-byte tag, equal `CLSID_JProfile` identifiers in duplicated
  `0x10 0x80000000` typed slots near the end of the proxy, and a unique
  embedded 2D point marker (with no embedded line, circle or arc marker). It
  projects as `Operand::Model` with a point witness in the sketch plane when
  geometrically confirmed.
- A proxy carrying the five-byte tag `0xC8 0x04 0xvv 0x48 0x00` at offset 16
  (or offset 20 when bit `0x80000000` is set in the offset-8 flags word) with
  selector `0x20` and equal source object identifiers either at offsets 368
  and 396 (non-extended header) or in duplicated `0x10 0x80000000` typed
  slots near the end of the proxy, naming a
  `ReferencePlaneObject` perpendicular to the sketch plane whose stored origin
  projects onto `(0, 0)` of the sketch frame.
- A proxy carrying the five-byte tag `0xC8 0x02 0xvv 0x43 0x02` at offset 16
  (or offset 20 when bit `0x80000000` is set in the offset-8 flags word) with
  selector `0x1` and equal source object identifiers in duplicated
  `0x10 0x80000000` typed slots near the end of the proxy, matching the `u32`
  immediately after the five-byte tag, naming a
  `CLSID_JMCoordinateSystem`. When the coordinate-system origin projects onto
  `(0, 0)` of the sketch frame, the proxy projects as
  `Operand::Frame(PrincipalEntity::Origin)`. When the coordinate system is
  unlisted and lies at the world origin `(0, 0, 0)`, it projects as
  `Operand::Model` selecting `PickTarget::Principal` with
  `PrincipalEntity::Origin`, verified against the projected origin coordinates
  in the sketch frame.

When the other operand's keypoint satisfies the coincidence or alignment
relation against the projected origin in sketch coordinates, the proxy
projects as that operand.

A `CLSID_JIntersect2d` object has 38 bytes and places a keypoint at the
intersection of two curves:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the curve that holds the keypoint |
| 12 | `u32` identifier of the first intersecting curve |
| 16 | `u32` identifier of the second intersecting curve |
| 34 | `u32` keypoint selector on the curve at offset 8 |

A `CLSID_JHoriz2d` or `CLSID_JVert2d` object has 38 bytes:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the line |
| 12 | `u32` reference entity identifier (`0` for the sketch axes) |
| 22 | `f64` reference direction x |
| 30 | `f64` reference direction y |

When the reference entity is `0` and the reference direction is a unit vector
parallel to the sketch x axis, `CLSID_JHoriz2d` states a horizontal line and
`CLSID_JVert2d` states a vertical line.

`CLSID_JPerpendicular2d`, `CLSID_JTangent2d`, `CLSID_JEqual2d`,
`CLSID_JConcentric2d`, `CLSID_JParallel2d` and `CLSID_JColinear2d` share a
22-byte layout:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the second curve |

`CLSID_JPerpendicular2d` relates two lines or a line radial to a circular arc
or circle. `CLSID_JColinear2d` relates two lines.

A 22-byte `CLSID_JPerpendicular2d` object can also relate a `CLSID_JHole2d` and
a line, in each order. The line passes through the centre of the hole, as it
does for a circle. The sketch states a hole position as a point. Thus the
decoder states that this point and the line coincide. The line is the embedded
line of a topology proxy, as stated below, or a line of the sketch. A centre that
is not on the line or its extension is counted in `sketch.relation-disagrees`.
The relation stays unread between a hole and another curve, and in the 18-byte
record. A `CLSID_JTangent2d` object can relate a hole and a projected line that
passes through the centre of the hole. A tangent line does not do that, and the
relation stays unread (DR-4523).

A `CLSID_JFix2d` object has 30 bytes:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the fixed curve |
| 12 | `u32` point number |
| 16 | six zero bytes |
| 22 | `u32` point number, repeated |
| 26 | `u32` selector of the fixed part |

A relation that fixes the whole curve stores `0xFFFFFFFF` in both point number
fields and the selector `0x00004000`. A relation that fixes one point of the
curve stores the number of the point in both fields. Its selector is the
keypoint selector of the same point:

| Curve | Point number | Selector | Point |
| --- | ---: | ---: | --- |
| line | `0` | `0x1` | start |
| line | `1` | `0x2` | end |
| line | `2` | `0x20` | midpoint |
| circle or hole position | `0` | `0x4` | centre |
| arc | `0` | `0x4` | centre |
| arc | `1` | `0x1` | stored start |
| arc | `2` | `0x2` | stored end |

The stored start and end of a clockwise arc map to the canonical points as for
the other keypoint selectors. The point number of a hole position is an
assumption from the point indices of the dimension operands below. The decoder
also assumes these point numbers:

- `0` with `0x4` or `0x40` for a `CLSID_JPoint2d` member
- the numbers of a circular arc for an elliptical arc
- `0` with `0x1` for the start and `1` with `0x2` for the end of a spline

Each assumed point number charges `sketch.fixed-point-assumed` (DR-4523). The
decoder states the fixed point as a fixed keypoint of the curve. The relation
stays unread when the two point numbers differ, when the selector does not agree
with the point number, or when the curve is of another type.

A `CLSID_JSymmetric2d` object has 26 bytes and states reflection symmetry of
two operands about an axis line:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the symmetry axis |
| 12 | `u32` identifier of the first operand |
| 16 | `u32` identifier of the second operand |
| 22 | `u32` operand selector (`0x0` for lines, `0x4` for centered curves) |

Bytes 20 and 21 are zero. When the axis is a line in the sketch and both
operands are distinct sketch curves matching the selector, the decoder emits a
symmetric relation after verifying reflection of line ends, circle centres
and radii, arc centres, radii, ends and midpoints, ellipse centres, radii,
major axis directions, and arc ends and midpoints when bounded, or point
coordinates. The axis can also be the projected line of a topology proxy, as
stated below.

Older named constraint classes (`KeyPoint Constraint`, `OnElement Constraint`,
`AlignHorizontal Constraint`, `AlignVertical Constraint`,
`Horizontal Constraint`, `Vertical Constraint`, `Concentric Constraint`,
`Equal Constraint`, `Parallel Constraint`, `Perpendicular Constraint` and
`Tangent Constraint`) share the layouts of `CLSID_JKeyPoint2d`,
`CLSID_JPointOn2d`, `CLSID_JAlignHz2d`, `CLSID_JAlignVt2d`, `CLSID_JHoriz2d`,
`CLSID_JVert2d`, `CLSID_JConcentric2d`, `CLSID_JEqual2d`, `CLSID_JParallel2d`,
`CLSID_JPerpendicular2d` and `CLSID_JTangent2d` when stored at the same record
lengths. The decoder reads them under those assumed layouts with
`feature.legacy-operands-assumed` (§4.2).

Older saves store some of these relations in shorter records, under the older
or the current class name. A shorter record names a point of a curve by a point
number and not by a selector. The number gives this selector:

| Curve | `0` | `1` | `2` |
| --- | --- | --- | --- |
| line | start (`0x1`) | end (`0x2`) | midpoint (`0x20`) |
| arc | centre (`0x4`) | stored start (`0x1`) | stored end (`0x2`) |
| circle, `CLSID_JHole2d` | centre (`0x4`) | | |
| `CLSID_JPoint2d` | the point (`0x40`) | | |

A shared-point or alignment record of 26 or 30 bytes stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the second curve |
| 16 | `u32` point number on the first curve |
| 20 | `u32` point number on the second curve |
| 24 | zero bytes to the end |

An alignment record of 46 bytes stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the second curve |
| 16 | `u32` point number on the first curve |
| 20 | `u32` point number on the second curve |
| 30 | `u32` point number on the first curve, again |
| 34 | `u32` keypoint selector on the first curve |
| 38 | `u32` point number on the second curve, again |
| 42 | `u32` keypoint selector on the second curve |

A point-on-curve record of 22 or 26 bytes stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the curve whose keypoint lies on the other curve |
| 12 | `u32` identifier of the host curve |
| 16 | `u32` point number on the curve at offset 8 |
| 20 | zero bytes to the end |

An orientation record of 14 or 18 bytes stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the line |
| 12 | two zero bytes |
| 14 | `u32` `0` or `4`, in the 18-byte record only |

The 38-byte orientation record can store the same value `4` at offset 18. The
meaning of the value is not known, and the decoder does not use it. The decoder
also does not use bytes 24 through 29 of a 46-byte alignment record.

A pair record of 18 bytes stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the second curve |
| 16 | two zero bytes |

The 18-byte pair record occurs for the equal, tangent, perpendicular and
parallel relations. The shorter orientation and alignment records state no
reference direction. Their relation is to the sketch axes.

The decoder states the relation of a shorter record only when the saved
geometry has it within the tolerances of the longer records. A relation that
the saved geometry does not have is reported in `sketch.relation-disagrees`.
For a shorter record, the decoder also makes these tests:

- A point on an ellipse or a spline is on that curve. An elliptical arc counts
  with its whole ellipse.
- A line that is perpendicular to an arc or a circle passes through the centre.
- Two curves whose tangency their circles, lines and ellipses do not decide
  have parallel tangents at an end that they share. The ends of the line of a
  reference plane are not compared, because they have no meaning.

A shorter record stays unread in `sketch.relations-unread` when the saved
geometry does not decide the relation, when the table gives no point for the
number on that curve, when the point number and the selector of a 46-byte
record do not agree, or when a zero byte is not zero. One of the two operands of
a shorter shared-point, alignment, point-on-curve or pair record can be a
topology proxy, whose embedded curve then takes the place of the sketch curve as
stated below. A record with another operand that is not a curve of the sketch
stays unread, and so does a shorter orientation record that does not name a line
of the sketch.

A `CLSID_JFilletCns2d` object has 62 bytes linking two curves through one
tangent arc:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first curve |
| 12 | `u32` identifier of the fillet arc |
| 16 | `u32` identifier of the second curve |

`FilletCns` is the older name of this class. Its object has the same length and
the same fields, and the decoder reads it in the same way.

A `CLSID_JOffsetCns2d` object holds `N` pairs of curves:

| Offset | Field |
| ---: | --- |
| 8 | `u32` pair count `N` |
| 12 | `f64` signed offset distance |
| 32 | `u32` source kind |

`N` entries of 12 bytes follow; each entry
holds a source curve identifier, a result curve identifier and a zero word.
The object has one of three lengths, and the length states the offset of the
first entry:

| Length | First entry at |
| ---: | ---: |
| `42 + 12 * N` | 40 |
| `40 + 12 * N` | 40 |
| `36 + 12 * N` | 36 |

The source kind is `1` for a pair from a projected curve and `0` for an offset
between two sketch curves. The decoder assumes that the distance is in metres,
as the other lengths of a profile are, and uses it only to find a zero distance.
For parallel lines, the signed offset is measured along the source line's left
normal. For concentric circles or arcs, the signed offset is the source radius
minus the result radius. Pairs of sketch curves with the same distance on
opposite sides state one offset relation for each side.

When every source identifier in a `CLSID_JOffsetCns2d` record names a
`CLSID_JMTopologyProxy` carrying tag `0xC8 0x02 vv 0x42 0x02`,
`0xC8 0x02 vv 0x43 0x02`, `0xC8 0x02 vv 0x47 0x02`, `0xC8 0x04 vv 0x49 0x02`,
`0xC8 0x04 vv 0x41 0x06`, `0xC8 0x02 vv 0x46 0x02`, `0xC8 0x02 vv 0x42 0x00`,
`0xC8 0x02 vv 0x42 0xFF`, `0xC8 0x04 vv 0x49 0x00`, `0xC8 0x04 vv 0x48 0x00` to
`0xC8 0x04 vv 0x48 0x03`, `0xC8 0x0B vv 0x07 0x00`, `0xC8 0x0B vv 0x03 0x00`,
`0xC8 0x0B vv 0x05 0x00` or `0xC8 0x0B vv 0x09 0x00` at offset 16 (or 20 when flags bit `0x80000000` is
set, with bit `0x80` of `vv` set) and one unique embedded 2D marker of a spline (below) or of a line,
circle or arc (`0x02 0xC0 0x13 0x4E 0x2D ...`, `0x02 0x80 0xD2 0x2A 0x90 ...` or `0x02 0x00 0x0A 0x65 0x9D
...` followed by centre `f64` pair, radius `f64`, direction byte `0`/`1`, and
start/end angle `f64` pair), the decoder compares each destination sketch curve
with its projected curve. When every pair matches its destination curve within tolerance
at zero offset, the derivation mode is `Project`. When every pair has the same
non-zero distance along its projected source normal, on either side, the
derivation mode is `Offset` with the signed distance of each pair. Mixed source
classes, conflicting derivations on one curve and non-matching geometry stay
unread or disagree.

With source kind `1` and a zero distance, the sketch curve lies on the line or
the circle of its projected curve, and its ends can be others, because a curve
can be trimmed or extended after the projection. A derived entity is the whole
projected curve. Thus a sketch curve with the ends of its projected curve has
the derivation mode `Project`. A sketch curve with other ends stays a free
entity. It states a collinear relation, or a concentric and an equal relation,
to an `Operand::Model` with a native pick that carries the projected curve as a
witness. The missing derivation charges `sketch.projection-ends-differ`. A
sketch curve on another line or circle is counted in
`sketch.relation-disagrees`, and so is a sketch curve with other ends on its
projected curve when the record states a distance other than zero. With another
source kind, a proxy pair at distance zero with other ends stays unread.

The marker of an embedded spline is
`02 00 43 83 94 E1 D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00`.
The spline body of §5.2 follows this marker. Its poles are in sketch
coordinates, in metres. The first `u32` of an embedded body is `1`. The projected
spline and the sketch spline have the same poles and knots within the length
tolerance. The decoder compares them in the same direction and in the reversed
direction, in which the poles have the opposite order and the knot intervals
too. An equal sketch spline has the derivation mode `Project`. With source
kind `1` and a zero distance, or in a link:

- A sketch spline with the same knots and another pole is counted in
  `sketch.relation-disagrees`.
- A sketch spline with other knots stays unread with its own reason. A trimmed
  spline has other knots, and the decoder does not compare the parts of two
  splines.

An offset record of another kind or distance states nothing for a sketch spline
that is not equal to its projected spline. A comparison of the ends of two
splines (below) does not prove that one is the offset of the other.

A sketch in the context of an assembly can include an edge of another part. The
source identifier of the pair then names a `CLSID_JExtRefObject` (§6.2), and the
result is a line, a circle or an arc of the sketch. The record has source kind
`1` and the distance zero, and holds one or more pairs. This states that each
result curve is the projection of its source. The external object holds none of
the embedded 2D markers above. The meaning of its stored geometry is not known
(DR-6416).

The decoder states each result curve as a derived curve with the mode `Project`
and keeps the saved curve. The source is a native pick for the element of the
other document. The text name of the pick is the class name
`CLSID_JExtRefObject`, one space and the decimal object identifier. The pick has
no witness. The saved curve is not compared with its source, and the decoder
charges `sketch.external-projection-unchecked` with the count of these curves.
The decoder does not read the document or the occurrence of the source.

A record with an external source stays unread when its source kind is not `1`,
when its distance is not zero, when another source of the record is a sketch
curve, a proxy or an absent object, or when a result is absent from the sketch
or is not a line, a circle or an arc. A record of source kind `1` whose source
objects are all absent stays unread also. The first record that states a
derivation of a curve applies, and a later record for the same curve stays
unread.

A `LinkCns` or `CLSID_JLinkCns2d` object has 26 or 30 bytes and links one
projected curve to one sketch curve at distance zero:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the source proxy |
| 12 | `u32` identifier of the linked sketch curve |
| 16 | `u32` linked curve kind |
| 20 | six zero bytes |
| 26 | `u32` `0` or `4`, only in the 30-byte form |

| Value | Linked curve kind |
| ---: | --- |
| 1 | line |
| 4 | arc |
| 5 | elliptical arc |

The source proxy has one of the tags above and one embedded 2D marker. The
source proxy of a link or of an offset pair can also have a variant byte of an
older save, with one of the tags of the relation operands below. Such a record
charges `sketch.proxy-tag-assumed`. The decoder states the link as it states a
pair of source kind `1` with a zero distance. The decoder assumes that a full
circle can have kind `4`. The kind of a linked spline is not known. When the
sketch curve and the embedded curve are splines, the decoder assumes that a kind
outside the table is the kind of a spline, and charges
`sketch.projected-operand-assumed` when it states the link (DR-4523). No embedded
marker of an ellipse is known, so a link from such a source stays unread. Another
kind, another length and another value after offset 20 stay unread.

The `0xC8 0x04 vv 0x41 0x06` projected-profile-curve
proxy also supplies projected points and lines for `CLSID_JKeyPoint2d`,
`CLSID_JAlignHz2d` and `CLSID_JAlignVt2d` operands.

A `CLSID_JDim` profile member stores its dimension kind byte at offset 8, its
linear orientation flags at offset 11, its radial-difference flag at offset 12,
and its state flags at offset 15:

| Offset | Field |
| ---: | --- |
| 8 | `u8` dimension kind |
| 11 | `u8` linear orientation flags (bits `0x05`: `0x00` horizontal, `0x04` vertical, `0x01` aligned; bit `0x80`: concentric radial difference when byte 12 is `1`); in an angle with one operand, bit `0x04` selects the sketch axis |
| 12 | `u8` radial-difference flag (`1` for concentric radial difference when bit `0x80` of byte 11 is set) |
| 15 | `u8` state flags; bit `0x01` is set for a driving dimension |
| 17 | `u8` legacy measure flags; bit `0x01` selects an axis distance |

| Value | Dimension kind |
| ---: | --- |
| 1 | linear distance |
| 2 | radius |
| 3 | angle between two lines, or between one line and a sketch axis |
| 4 | diameter |
| 5 | diameter, single-operand extended form |
| 9 | distance from a reference line |

Its operand count `n` is a `u32` at header offset `b` (`144`, `140`, `136`,
`124`, `120` or `104`). `n` operand entries of 38 bytes follow at `b + 4`:

| Entry offset | Field |
| ---: | --- |
| 0 | `u32` identifier of the referenced curve |
| 26 | `u32` keypoint selector on the curve (`0` for a whole curve) |

Sixteen bytes separate the last operand entry from the stored `f64` value at
`b + 20 + 38 * n`, in metres for linear, radius and diameter dimensions, and in
radians for angular dimensions. For diameter kinds `4` and `5`, bit `0x01` of
offset 15 tells whether that field holds the radius or the diameter; the
trailing `f64` immediately before the `0x01 0x00 <kind> <flags>` marker holds
the diameter in metres when present. Bit `0x01` of the state flags is clear for
a driven dimension. The value after the operands is the measured value. A
driving diameter dimension stores the radius there and a driven one the
diameter. This agrees with the trailing value in the records of kind `4` that
store one; few of these records have the bit clear. For kind `5` and for a
record without a trailing value, this use of the bit is inferred. Without a
trailing value, a circle whose radius or diameter equals the header value
decides the reading, and the bit decides only without such a circle. The
trailing set value of a driven dimension can be zero and then states no
diameter. Another trailing value that is not positive keeps the dimension
unread.

A diameter dimension with one operand can name a hole position (§7.2). The
header value is then the radius of the hole position, and its bore diameter
takes the place of the diameter of the circle in the rules above. The sketch
states a hole position as a point, which has no diameter. The hole step that
uses the hole position states the size as its bore diameter. A formula record that
gives the dimension its value repeats the variable that the hole diameter slot
of the step names. The decoder adds no constraint and no loss for the dimension
when all these conditions hold:

- A listed `JMHoleFunction` step uses a profile that holds the hole position. The
  dimension can be in another profile: one profile of an older save can hold the
  dimensions of the hole positions of several steps.
- The step states a bore diameter, as a literal or as a parameter with a value.
- The diameter of the dimension agrees with that bore diameter and with the bore
  diameter of the hole position, within 1e-6 m.

In all other cases the dimension stays unread in `sketch.relations-unread`. The
reason tells that no hole step uses the hole position, that the step states no bore
diameter, or that the values do not agree. A driven dimension can keep an old
value that agrees with no field of the hole position. It stays unread for the
last reason. The record form of the dimension does not change this rule, and
the dimension does not charge `sketch.dimension-driving-assumed`.

A record of an older save stores `n` at one of these offsets:

| `b` | Entry length `e` | Point of the curve |
| ---: | ---: | --- |
| `112` | 38 | keypoint selector at entry offset 26, or point index at entry offset 18 |
| `100` | 38 | keypoint selector at entry offset 26 |
| `92` | 30 | keypoint selector at entry offset 26 |
| `88` | 22 | point index at entry offset 18 |

The entries start at `b + 4`. Each entry starts with the `u32` curve identifier.
An entry of 30 bytes stores the keypoint selector at entry offset 26. An entry
of 22 bytes stores a point index and no keypoint selector. The value starts 16 bytes after the last
operand, at `b + 20 + e * n`. The kind and the orientation flags have the same
offsets in all forms.

A two-operand record with the count at `112` stores a point index at entry offset 18.
Index `0` selects a line start, circle centre, arc centre or point; index `1`
selects a line end or arc start; index `2` selects a line midpoint or arc end.
Arc indices refer to the stored direction. In this reading, bit `0x01` at
offset 17 selects an axis distance; bit `0x04` at offset 11 selects the y axis,
otherwise the x axis. With bit `0x01` clear, the distance is aligned. If the
point indices do not give the stored value, the decoder reads the keypoint
selectors at entry offset 26 and the orientation flags at offset 11. The order
of these two readings is an assumption (DR-5496). If both readings give the
stored value at different points, the decoder uses the point indices and charges
`sketch.dimension-points-assumed`. In this comparison, a selector that names an
extreme point stands for the centre of its curve, because the decoder states the
distance to the centre.

A two-operand record with the count at `88` stores a point index at entry offset 18.
The index has the meaning that it has in the form with the count at `112`. Bit
`0x01` at offset 17 has no known meaning in this form: the orientation flags at
offset 11 select the axis as they do with a keypoint selector. The indices `0`
and `1` occur, on lines and hole positions. The meaning of index `2` in this form
is an assumption (DR-5496): the decoder states a distance to that point only when
the saved geometry gives the value, and charges
`sketch.dimension-points-assumed`. If it does not give the value, the dimension
stays unread. An index that names no point of its curve leaves the dimension
unread, unless the value is a distance of whole lines.

At the count offsets `144`, `124`, `112`, `100`, `92` and `88`, the `u32` eight
bytes after the last operand names a reference line, or is zero. With a reference
line, the value is the perpendicular distance from that line to the selected
point of the other operand. The orientation flags do not give that distance. A
nonzero reference must name one of the two operands.

In an angle with one operand, the word is zero, or its meaning is not known. The
rule for that angle follows below.

In a dimension of kind `1` between two sketch curves at the count offsets `144`,
`124` and `100`, this use of the word is an assumption (DR-5496). The decoder first
reads the parallel lines and the two selected points. Only if neither gives the
stored value, and the word names a line of which the selected point of the other
operand has that distance, the decoder states that distance and charges
`sketch.dimension-reference-assumed`. Without that distance, the refusal of the
two selected points stays.

A dimension of kind `9` with a reference word occurs between a reference plane
seen edge-on and a sketch line. The word names the plane, and the value is the
perpendicular distance from the plane to the selected point of the sketch line.
The orientation byte is then `0x06` or `0x0E`. With a zero reference word, the
orientation byte is `0x04` or `0x08`, and the value is the distance of the two
selected points along the axis of the orientation flags. The decoder reads kind
`9` as this distance of kind `1` when the saved geometry has it, and states the
doubled distance: the trailing value of the record is twice the header value. An
older record has no trailing value. That its kind `9` also states the doubled
distance is an assumption (DR-6415), and the decoder charges
`sketch.dimension-kind-assumed`.

A linear dimension with one operand states the length of the line. In an older
record it can also state the extent of the line along x or y, which the
orientation flags select. The decoder states the extent only if the value
agrees with it and does not agree with the length.

A two-operand linear record with 22-byte entries states a dimension only if the value
is the distance between two parallel lines, or if both entries name one line
and the value is its length or its extent, or if the value is the distance of the
points that the indices select. The decoder tests the whole parallel lines before
the reference line and the points. If the selected points do not give the value,
the decoder counts the dimension in `sketch.relation-disagrees`. An angle of kind
`3` in this form stays unread.

That bit `0x01` at offset 15 is the driving state in the forms with the count at
`92` and `88` is an assumption (DR-5496). The decoder charges
`sketch.dimension-driving-assumed` for each dimension that it states from these
two forms.

The decoder selects a form only if `n` is from 1 to 4, each identifier names an
object, each object is a curve of the sketch, and the value is a finite number
inside the record. A dimension of kind `1`, `3` or `9` with two operands can name
one topology proxy. The decoder first tests the offsets `144`, `140`, `136`, `124`, `120`
and `104` in this order. The first of these forms that fits is the only
reading. If none fits, the decoder tests the offsets `112`, `92`, `88` and
`100` in this order. It uses the first form whose value agrees with the saved geometry. If no value agrees, the first form
that fits supplies the reason for the refusal.

For linear dimensions of kind `1` between two keypoints, when byte 12 is `0`
and bit `0x80` of byte 11 is clear, bits `0x05` of byte 11 select horizontal
(`0x00`), vertical (`0x04`) or aligned (`0x01`) distance.

A dimension of kind `1` with byte 12 equal to `1` and bit `0x80` of byte 11 set
measures between two concentric arcs. The value is the absolute difference of
the two radii. The record has the count at `144`, `124` or `112`, and both
operands have the keypoint selector `0x1` or both have `0x4`. Two circles follow
the same rule by the same geometry. CADIR gives no measure for a distance
between two circles, so the decoder states no relation, and the dimension stays
unread (DR-4524). A record of kind `1` with bit `0x80` of byte 11 set and byte
12 equal to `0`, or with byte 12 equal to `1` and bit `0x80` clear, has no known
meaning and stays unread, also when an operand is a topology proxy.

A dimension of kind `3` with two operands is the angle between two lines. With
one operand, it is the angle between that sketch line and an axis of the sketch.
Bit `0x04` of byte 11 selects the axis: set for the local y axis, clear for the
local x axis. This applies at the count offsets `144`, `124`, `112`, `100`, `92`
and `88` when the reference word is zero. The value is in radians. Let `h` be
the direction of the line from its start to its end, measured counterclockwise
from the axis. The value is `h`, `2π - h`, `π - h` or `π + h`. Two lines have
the same four sectors. The bits `0x08`, `0x10` and `0x20` of byte 11 differ
between these records, and their meaning is not known (DR-4524).

The decoder states the axis as `Operand::Frame(XAxis / YAxis)` and first, then
the line, without a sector. It compares the value with the axis of the bit only.
A value that no sector of that axis gives is counted in
`sketch.relation-disagrees`, also when the other axis gives it. A dimension with
one operand stays unread in `sketch.relations-unread` in these cases:

- The reference word is not zero. The value then agrees with neither axis, and
  its meaning is not known.
- The count is at offset `140`, `136`, `120` or `104`. The axis bit and the
  reference word are not known in these forms.
- The operand is not a line.

An angle of zero or less, or of `2π` or more, stays unread for one operand and
for two.

In a linear dimension, the keypoint selector `0x100` on an arc or a circle is
also read as an extreme point (DR-4524). For a vertical distance it is an extreme
point in the x direction, which has the y of the centre. For a horizontal distance
it is an extreme point in the y direction, which has the x of the centre. In these
two cases, the distance to the centre is the same constraint. When the saved
geometry gives the value, the decoder states the distance to the centre and
charges `sketch.extreme-point-assumed`. A distance from a line must also run along
the x or the y axis: the line is parallel to the other axis. If the reference word
names that line, its direction gives the axis; if not, the axis must be that of
the orientation flags. An aligned distance, and a value that is not the distance to
the centre, stay unread. The second group contains each distance along the axis in
which the extreme point and the centre differ by the radius.

An operand of a relation can name a `CLSID_JMTopologyProxy` in place of a
sketch curve. The proxy then stands for a model edge, a reference plane seen
edge-on, or a curve of another profile. It holds the geometry of the operand in
sketch coordinates, in metres, as one embedded 2D line, circle, arc or spline
after the 19-byte marker of its class. The proxies with these tags hold such a curve. The
tag is at offset 16, or at offset 20 when bit `0x80000000` of the flags word at
offset 8 is set, and `vv` is the variant byte of §7.6:

| Tag | Fifth byte in older saves |
| --- | --- |
| `C8 02 vv 42 02` | `FF` |
| `C8 02 vv 43 02` | |
| `C8 02 vv 46 02` | `FF` |
| `C8 02 vv 47 02` | |
| `C8 02 vv 4E 02` | |
| `C8 04 vv 41 06` | |
| `C8 04 vv 48 00` | `01`, `02`, `03` |
| `C8 04 vv 49 02` | `01` |
| `C8 04 vv 49 00` | `01` |
| `C8 0B vv 07 00` | `FF` |
| `C8 0B vv 03 00` | |
| `C8 0B vv 05 00` | |
| `C8 0B vv 09 00` | |

The fifth byte belongs to the tag in newer saves only. In older saves it takes
the values of the second column, and the proxy holds the same content. That the
fifth byte has no effect on the embedded curve in these saves is an assumption
(DR-5922). The decoder reads such a proxy only when it holds one valid embedded
marker, and charges `sketch.proxy-tag-assumed`.

Older saves also store a variant byte below `0x80`: `00` in the tags with the
kinds `04` and `0B`, and `01` in the tags with the kind `02`. The shorter
relation records name proxies with these variants. The current relation records
and the `LinkCns` and offset records can name them too. The embedded marker and
its values have the same layout as with a variant of `0x80` or more. The decoder
reads the embedded curve of a proxy with any variant below `0x80` when the tag is
one of the table, with a fifth byte of either column, and the proxy holds exactly
one valid embedded marker. It charges `sketch.proxy-tag-assumed` for each
relation, dimension, link or offset that uses such a proxy. The moniker nodes and the source
slots of these variants are not known. Thus the relation states a reference plane
or a coordinate system with an older variant as its embedded curve and not as the
resolved source (DR-5922). A dimension to such a proxy reads in the same way.

The relations use the embedded curve in this way:

- `CLSID_JPointOn2d`: the keypoint of the curve at offset 8 lies on the
  embedded curve of the proxy at offset 12, or on its extension.
- `CLSID_JKeyPoint2d`, `CLSID_JAlignHz2d` and `CLSID_JAlignVt2d`: the selector
  of the proxy operand names a point of the embedded curve. On a line, `0x1` is
  the first point, `0x2` is the second point and `0x20` is the middle. The
  selectors of a circle and an arc are those of a sketch curve. In a shorter
  record, the point number names the point of the embedded line by the table of
  the shorter records: `0` is the first point, `1` is the second point and `2` is
  the middle. This applies also to a reference plane seen edge-on. On a spline,
  `0x1` is the start and `0x2` is the end, as on a sketch spline. Its middle point
  and its point numbers in a shorter record stay unread.
- `CLSID_JParallel2d`, `CLSID_JPerpendicular2d` and `CLSID_JTangent2d`: the
  relation holds between the sketch curve and the embedded curve. A line that
  is perpendicular to a circle passes through its centre. An embedded line that
  is perpendicular to a `CLSID_JHole2d` passes through the centre of the hole.
- `CLSID_JSymmetric2d`: the axis at offset 8 is the embedded line, and the
  sketch curves at offsets 12 and 16 are mirror images in it.
- `CLSID_JDim`: the operand entry has the same layout for a proxy as for a
  sketch curve. An angle of kind `3` is between the sketch line and the embedded
  line. The rules for a distance follow below.

These uses of the embedded curve are an assumption (DR-4523):

- `CLSID_JDim`: the selected point is of an embedded circle or arc, or a record
  without a reference line gives the distance from the sketch line to the
  selected point of the embedded line.
- `CLSID_JColinear2d`, `CLSID_JConcentric2d` and `CLSID_JEqual2d`: the relation
  holds between the sketch curve and the embedded curve. Equal lines have the
  same length and equal circles or arcs have the same radius. An equal relation
  to a reference plane stays unread, because the ends of its line have no
  meaning.
- `CLSID_JPointOn2d`: the proxy is the curve at offset 8, and the selector names
  a point of its embedded curve that lies on the sketch curve at offset 12. In a
  shorter record, the point number at offset 16 names that point.
- A point number of a shorter record on an embedded arc or circle: it names the
  point that it names on a sketch arc or circle.
- `CLSID_JIntersect2d`: one or both intersecting curves are embedded curves. The
  keypoint lies on both curves.
- `CLSID_JPointOn2d` and `CLSID_JIntersect2d` with an embedded spline: the
  keypoint lies on the spline. The extension of a spline is not known. Thus a
  keypoint that is not on the spline leaves a current record unread. In a shorter
  record, it is a disagreement, as on a sketch spline.
- `CLSID_JSymmetric2d`: one or both mirrored curves are embedded curves. A
  relation that has a reference plane as a mirrored curve stays unread.
- `CLSID_JFilletCns2d`: the fillet arc is a sketch curve, and one or both curves
  that it links are embedded curves. The tangent relation to an embedded curve
  states no contact point.

The decoder states such a relation only when the saved geometry has it, and
charges `sketch.projected-operand-assumed`.

A `CLSID_JDim` that names a proxy can have each tag of the table. The decoder
states the distance between a sketch curve and the embedded curve by the first
of these rules that gives the stored value:

1. The sketch line and the embedded line are parallel at that distance.
2. The selected point of the sketch curve is at that distance from the embedded
   line. This rule does not apply when the reference word names the sketch line
   in a dimension of kind `9`, or in an older record that also selects a point of
   the embedded curve.
3. The reference word names the sketch line, and the selected point of the
   embedded curve is at that distance from it.
4. The record names no reference line, and the two selected points have that
   distance along the axis of the orientation flags.
5. The record names no reference line, and the selected point of the embedded
   curve is at that distance from the sketch line.

The keypoint selector of the proxy entry names a point of the embedded curve as
it does for `CLSID_JKeyPoint2d`. A point index of a record with the count at
`112` or `88` names a point of the embedded curve by the same table as a point of a
sketch curve. For a record with a proxy operand that stores both, the decoder tries the keypoint
selectors before the point indices. This order is an assumption (DR-5496), with
`sketch.dimension-points-assumed` when both give the value at different points.

The ends of the embedded line of a reference plane are the extents of its
display and have no lasting meaning. The decoder states no distance to such an
end: a dimension whose value only that end gives stays unread. A selector
`0x100` on an arc or a circle, of the sketch or embedded, has the meaning that it
has between two sketch curves. A
dimension with a readable proxy whose value no rule gives is counted in
`sketch.relation-disagrees`.

A proxy with the tag `C8 04 vv 48` is of a reference plane, with each fifth byte
of the table, also when the plane does not resolve or the embedded line is not
on it. The relation states the proxy as that plane when the plane resolves and
the embedded line lies on it. It states another proxy as `Operand::Model` with a
native pick that carries the curve as a 3D witness. A relation that the saved
geometry does not have is counted in `sketch.relation-disagrees`. A proxy
without an embedded marker, with more than one, with a marker of another class,
or with a value that is not finite stays unread. A relation that needs more of an
embedded spline than its points, its ends and its end tangents stays unread, such
as a mirrored spline. A relation that uses an embedded spline charges
`sketch.polynomial-assumed` (§5.2). All embedded
markers start with `02` and end with the thirteen bytes
`D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00`.

A member list can name the proxy itself. The proxy is an operand and not a
relation. It is counted as an unread member only when no relation or dimension
of the sketch and no axis of a read revolve or helix (§6.4, §6.5) names it.

Each unread profile member is counted by class and reason in
`sketch.relations-unread`. Because all profiles of a `CLSID_JProfileSet` with
equal frames share one sketch (§5.1), relations between sibling profiles of
one set project as ordinary constraints in that sketch. A
`CLSID_JMTopologyProxy` referencing a `ReferencePlaneObject` stores header
`C8 04 vv 48 00` at offset `16` (or offset `20` when bit 31 of the `u32` flags
at offset `8` is set) and duplicated `0x10 0x80000000` source-plane slot
headers. The first starts 176, 172, 164 or 160 bytes before the end of the
proxy, and the second starts 28 bytes after the first. A coordinate-system
proxy with typed slots stores them in the same places. When the referenced
plane is a principal plane or an earlier listed datum plane perpendicular to the sketch
plane, its intersection line resolves to `Operand::Frame(XAxis / YAxis)` when
coincident with a sketch axis and to `Operand::Model` otherwise, projecting
geometrically verified `CLSID_JColinear2d`, `CLSID_JPointOn2d`,
`CLSID_JTangent2d`, and `CLSID_JDim` relations. A `CLSID_JMTopologyProxy`
with header `C8 02 vv 42 02` (at offset `16`, or `20` when flag bit 31 is set)
can also embed a projected 2D curve in sketch coordinates (metres) after a
unique 19-byte marker ending in `00 00`: marker
`02 C0 13 4E 2D D1 D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00` precedes four `f64`
endpoints `(u0, v0, u1, v1)` of a line, and marker
`02 80 D2 2A 90 E1 D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00` precedes three `f64`
values `(cu, cv, r)` of a circle. A pierce-point `CLSID_JMTopologyProxy` with
header `C8 0E vv 20 00` embeds a unique 19-byte marker
`02 10 BC F8 98 E1 D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00` preceding two `f64`
coordinates `(u, v)` in metres. When the referenced curve matches the stored
constraint geometry, `CLSID_JKeyPoint2d` (using selectors `0x1`, `0x2`, `0x20`
on a line, `0x4` on a circle, or `0x40` on a pierce point) and `CLSID_JDim`
(by the rules above) emit an
`Operand::Model` with a native pick carrying a 3D witness in the sketch frame. Any other member whose
operand is not a stated curve of the same sketch (including the topology proxy
operands that no rule of this section reads, and relations across separate
sketches), or whose selector,
axis mode or reference direction is outside the settled values, stays unread.
A member whose layout and operands parse but whose stored value or geometry
disagrees with the saved sketch state is reported by class and reason in
`sketch.relation-disagrees`.

A `CLSID_JFix2d` object on a line can hold point number `0` or `1` at offset
12 with the whole-curve values at offsets 22 and 26. The decoder assumes that
such an object fixes the start (`0`) or the end (`1`) of the line, with
`sketch.fixed-point-assumed` (DR-4523). Each
generated keypoint has the construction role of its curve.

A dimension has a design parameter when it has a name, is driven, has a
readable formula or external formula link, or is an input of a stated formula.
A dimension parameter belongs to the feature that owns the sketch. A direct
formula alias to an existing parameter uses that parameter when its quantity
and stored value agree with the measured dimension. A mismatch keeps the
literal dimension and charges `parameters.expression-unread`. A stored named value
that disagrees with the measured dimension keeps both values, leaves the
dimension literal and charges `parameters.link-mismatch`. A driving dimension
refers to this parameter and both measured operands. A parameter edit changes
the dimension value. A driven dimension refers to a parameter with a driven
definition and the measured value. Angle parameters use radians. An unnamed
driving dimension with no formula link keeps a literal value.

The formula and variable records have the forms in §17. The decoder resolves
formula inputs through named variables and stated sketch dimensions. A formula
that cannot be transferred keeps the stored value and charges
`sketch.dimension-formula-unread`. A readable native formula keeps its text
and references when it has no neutral expression.

The saved curves decide these relations: a horizontal or vertical line, two
parallel, perpendicular, tangent, equal, concentric or collinear curves, two
points that coincide or align, a point on a line or on a circle, and the centre
of a hole on a line that is perpendicular to the hole. A line
and a circle that are perpendicular are compared only when one of them is a
projected curve. An offset
of two lines must be the same at both ends of the line. Two offset arcs must
have a common centre and a common angle. Two offset partial ellipses or
clamped splines are compared at the point and the tangent of their two ends.

## 6. Feature extents

### 6.1 Parameter slots

A `CLSID_JMPart` feature with function `JMProtrusionFunction`,
`JMCutoutFunction`, `JMRevolvedProtrusionFunction`, or
`JMRevolvedCutoutFunction` stores its parameters
as `u32` object identifiers after the end of its function name (§4.2):

| Bytes after the name | Object |
| ---: | --- |
| 72 | the profile (§5.3) |
| 100 | the extent kind |
| 128 | the side |
| 156 | the profile side |
| 184 | the depth of an extruded feature, or the axis of a revolved feature |
| 212 | the sweep angle of a revolved feature |
| 352 | the second extent kind of an extruded feature |
| 380 | the second side |
| 408 | the second depth |

For a protrusion or cutout with `n` profiles (§5.3), add 20·(`n` − 1)
to the extent-kind, side, profile-side, depth and second-extent offsets in the
table.

An identifier `0` names no object. A `Double Value Object` stores its value
as the `f64` at object offset 8. A `CLSID_JDim` stores its value as §7.1
states. Lengths are metres and angles are radians.

A feature with function `JMSheetMetalCutoutFunction` stores its profiles,
extent kind, side and profile side at the offsets of a cutout. The `u32` 352
bytes after the end of its function name, plus the shift for several profiles,
names the cut option, a `Double Value Object`. A `CLSID_JMPart` feature with
function `JMCutoutFunction` and one extent stores `0` in this slot. A plain
cutout of the older class `PartObject` (§4.2) can store other data there.

The decoder assumes that cut option `181` selects walls that are square to the
sheet. It states the profile and the extent of a cutout and the CADIR sheet cut
`both`: the cut goes through the thickness as if the sheet were flat. This
reading applies only when a sheet-metal feature that is not suppressed comes
before the cut. In all other cases the decoder assumes a cut along the profile
normal. A cut option value that the decoder does not state as a sheet cut stays
as the real native option `solidedge:sheet-cutout-option`. Each sheet-metal
cutout that the decoder reads charges `feature.sheet-cutout-assumed`, and the
loss text names the assumption (DR-4541).

A protrusion adds material to a design body. A cutout removes material from
one or more design bodies. A protrusion that is the first
function or pattern feature in the feature order (§4) creates the part body.
A suppressed feature makes no body, so the first protrusion that is not
suppressed also creates it when all earlier features of these kinds are
suppressed.

A `JMCutoutFunction` feature with one profile stores its target slot 468 bytes
after the end of its function name. For `n` profiles, the decoder adds
20·(`n` − 1) by analogy with the extent slots and charges
`feature.boolean-target-assumed` when it states a target from this slot.
The slot names a `CLSID_JMTopologyProxy` that selects whole bodies (§7.6).
Their selection order does not change the result. A zero identifier selects
no body explicitly. The cutout then changes the active body, even when the
profile also crosses another body. Section 12.2 states the target rules.

### 6.2 Extent kind and side

The extent kind is a `Double Value Object`. Value `13` is a finite extent,
value `14` ends at the next face, value `15` runs between two limiting
planes, or from a start plane to an end face or an end body, and value `16` is
an extent through all material. For kind `15`, slot +268 names the start
`ReferencePlaneObject` (§8.2); this can be the profile plane. Slot +296 names
an end reference plane, which can be tilted to the profile plane. Otherwise,
+296 is zero and +240 names an end-face `CLSID_JMTopologyProxy`. That proxy can
pick a whole body, which includes a construction body (§7.6). Slot +128 holds
side `1` or `2`, or names no object. All these
offsets count from the function-name end, before the multiple-profile shift.

Extent kind `17` is a full turn of a revolved feature (§6.4).

An extruded feature can store an extent for each direction from the profile
plane. The second kind, side and depth slots are +352, +380 and +408 after
the function name, with the multiple-profile shift of §6.1. The second side
is opposite to the first. Each finite depth counts from the profile plane.
The decoder reads a second kind `13`, `14` or `16` as the start limit of the
span, against the first direction. A protrusion uses this reading with
`feature.second-extent-assumed` (DR-5493). A recognized second kind `15` or
`72`, an invalid opposite side, or an unread finite depth keeps the first
extent, marks the feature members unstated and charges `feature.extent-unread`.
A nonzero second kind slot that follows a slot header, but names no recognized
extent kind, has the same result. Other slots that name no recognized extent
kind supply no second extent.
A sheet-metal cutout uses +352 as its cut option (§6.1).

A missing slot, another side value, a zero start reference, a reference
outside the cluster, or a limiting plane or end face of another class leaves
the feature unresolved with `feature.extent-unread`. The decoder requires
exactly one end operand. For two planes, it compares intersection heights along
the profile normal over the sketch curves that read. A spline counts with its
poles, because it lies in their convex hull. The lower plane starts the span. Planes that touch at the edge of the profile keep this order.
This comparison is complete for a closed profile only: the difference of the
two heights is linear, so its values in the region lie between its values on
the boundary.
The side does not order two planes: with side `2` the end plane can be the
lower one, and the side can be empty. When the planes cross inside the
profile or among the poles of a spline, or no curve establishes the order, the
decoder assumes that the span runs from the stored start plane to the stored
end plane and charges `feature.limit-order-assumed`.

The region of an open profile reaches past the sketch curves. It is the stated
side of the chain and of the extensions of its two ends, and the body limits
it. The file states no bound of the body before the feature. Parallel planes
keep one order in the whole region. Planes that are not parallel cross on one
line of the profile plane, and their order is opposite in the half-plane past
that line. The order of the curves is certain for the region when all these
conditions are true for each open chain:

- The two ends of the chain are lines. A line extends along itself. The
  extension of an arc, an elliptical arc or a spline is not settled (DR-4247).
- Neither extension meets the chain or the other extension.
- Neither extension enters the half-plane.
- The half-plane is not on the side of the chain that the feature uses. A side
  that does not read, or that charges
  `feature.open-profile-side-assumed`, counts as both sides.

Each chain uses the line in its own profile plane. Planes whose height
difference does not change in that plane do not cross in it.

When a condition is false, the decoder keeps the order of the curves as an
assumption and charges `feature.limit-order-assumed`.

A plane perpendicular to the profile plane, or limits that coincide over the
profile, leave the feature unresolved with `feature.extent-unread`.

For an end face or an end body, there is no plane comparison. Side `2` keeps
the start plane first; side `1` reverses the limits. An empty side leaves the
feature unresolved with `feature.extent-unread`. An end face keeps a native
pick with the proxy identifier and the surface of its first geometry record.
When that record does not state a surface, or the proxy holds several records,
the feature charges `feature.selection-unread`. An end body keeps a native pick
with its body identifier. The pick refers to the state that enters the feature.
The file does not store that state, so the pick does not state a resolved body.
The decoder assumes that the extent ends where the profile sweep meets the
body and charges `feature.limit-body-assumed`. An identifier without a stored
body charges `feature.selection-unread`. All forms charge
`feature.limit-planes-assumed` for the limit reading and the native pick, except
for two limit planes that the final body confirms. The final body confirms a
limit plane when it holds a planar face that names the feature as its producer
(§12.1) and either lies on that plane, or also names a later draft feature
(§7.8) whose cached planar pick witness lies on that limit plane while the
resulting face contains the hinge line (the intersection of the witness plane
and the draft neutral plane) and tilts from the witness plane by the draft
angle.

The side is a `Double Value Object`. Value `2` extends the feature along the
profile normal `A` (§5.1), value `1` extends it against the normal, and
value `3` extends it to both sides of the profile plane. For a revolved
feature, value `2` sweeps towards the profile normal and value `1` away
from it. Value `6` extends a cutout of kind `14` or `16` to both sides of the
profile plane.

The profile side is a `Double Value Object` of an extruded or revolved feature. Value `1`
is the left side of the profile and value `2` is the right side. The slot
names no object in the first feature of a document. For a closed profile, the
profile side does not change the extent, the side or the geometry of the
feature.

A profile is open when a curve end does not meet another curve end. Points,
full circles and closed loops that touch do not make a profile open. Profiles
of one sketch that close a loop together are closed. These
rules give the side of an open profile:

- The chain member that comes first in the member list (§5.1) sets the chain
  walk. If another member joins its stored start, the walk goes towards that
  start. Otherwise the walk goes towards its stored end. The object
  identifiers of the members do not change the walk. When other members join
  both ends of the first member, its walk is an assumption, and the decoder
  charges `feature.open-profile-side-assumed` (DR-4247).
- Value `1` selects the left of this walk, with the profile normal towards the
  viewer. Value `2` selects the right.
- The selected side is the material that a cutout removes and that a protrusion
  adds.
- The same walk applies to lines, arcs, elliptical arcs and clamped splines. An
  arc travels from its stored start angle to its stored end angle in its stored
  direction. A clamped spline travels from its first pole to its last pole.

The decoder states `solidedge:open-profile-side` as native text `left` or
`right` relative to the first curve of the chain in the sketch, in the
direction that the sketch states for it. The sketch states its curves in the
text order of their identities, which can differ from the member order. When
the first curve in the sketch runs against the walk, the decoder states the
opposite side. A sketch arc runs counterclockwise, so a clockwise stored arc
reverses the statement. Reversed directions and unordered members are
permitted.
The decoder determines the side of each separate chain independently and
states a side only when all open chains give the same result.

Each open chain of a cutout removes its side along the extension of the chain,
also where the extensions of two chains cross. The cutout removes the union of
these sides. When one profile holds all the chains, the stored value selects
the side of each chain. When several profiles are open, each one removes the
left of its walk, for both stored values.

Several open chains of a protrusion are read with the stored value. For them
the decoder charges `feature.open-profile-side-assumed`, because their material
region is an assumption (DR-4247).

A revolved protrusion or cutout with an open profile uses the same slot, walk,
material rule and statement. The open ends do not have to lie on the revolution
axis. The selected side is a side of the chain in the profile plane, and the
revolution sweeps it. The decoder adds no closing line for the side. Several
open chains of a revolved cutout or protrusion are read as those of an extruded
cutout in one profile, and the decoder charges
`feature.open-profile-side-assumed`, because their material region is an
assumption (DR-4247).

For an open profile, a branch in an open chain, an unread member, an unclamped
spline end, conflicting chain sides, an unread slot or a value other than `1`
or `2` gets `feature.open-profile-side-unread`, with the reason. A closed
profile states no open-profile side and gets no loss for that side.

For a feature with several profiles, a null profile-side reference applies no
profile side when all profiles read completely without assumed-empty members,
hold at least one non-point curve, have known curve endpoints, and form closed
loops; no loss is charged. When any profile is open, empty, incomplete, has an
assumed-empty member, or contains a curve without known endpoints, a null
profile-side reference is read as no profile-side selection with
`feature.profile-side-assumed`. A nonzero reference must name a readable
`Double Value Object`. If it does not read, the decoder keeps the profiles and
extent, marks the feature members unstated and charges `feature.extent-unread`.

For an exact full turn, either rotation direction sweeps the same points.
When a profile has points on both sides of the axis, the decoder assumes
positive rotation for side `2` and negative rotation for side `1`, and charges
`feature.revolve-sense-assumed`. A partial turn with such a profile stays
unresolved. An edit from a full turn to a partial turn requires a side choice.
A spline with poles on both sides of the axis can lie on one side of it. The
decoder then reads the side from the other curves of the profile and charges
`feature.revolve-sense-assumed`. Where no other curve lies off the axis, the
rules for a profile on both sides apply.

Extent kind `72` ends at a key point. Its slot at name-end + 184 names a
`CLSID_JMKeyPointExtent` object of 360, 368 or 376 bytes. The object stores:

| Offset | Field |
| ---: | --- |
| 200 | `u32` identifier of the limiting `CLSID_JMTopologyProxy` |
| 228 | `u32` identifier of a `ReferencePlaneObject` |
| 280 | `f64` finite depth in metres |
| 288 | three `f64` direction components |

The limiting object can also have class `CLSID_JExtRefObject` or
`CLSID_JMembassy` with the vertex geometry class of §7.6. The same point
record applies. An external link also stores the point record below when
its geometry class is different from the vertex class.

A `CLSID_JExtRefObject` links to an object of another document. Its `u32`
at offset 16 names a `CLSID_JReverseSite` object that stores the assembly
path. The stored point is in the receiving part frame. The record starts
after the geometry class identifier, whose last ten bytes have the form
in §7.6:

| Offset in external point record | Field |
| ---: | --- |
| 0 | three `f64` point components in metres |
| 24 | 8 bytes |

Three counted text entries follow the 32-byte record and end at the object
end. Each entry has this form:

| Offset in external text entry | Field |
| ---: | --- |
| 0 | `u32` |
| 4 | `u32` count of UTF-16LE code units |
| 8 | code units, without a zero unit |

The texts state the source document path, its occurrence name in the
assembly, and the receiving part occurrence name, in that order. An occurrence
name consists of a document name, a colon and a number. The decoder keeps
the texts as `key-point-source-document`, `key-point-source-occurrence` and
`key-point-own-occurrence` native options. The decoder assumes that the
stored point is the linked vertex position and charges
`feature.external-vertex-assumed`. An edit of the source document does not
move this limit. Texts that do not fit the object, have invalid UTF-16LE,
are blank, or leave trailing bytes give no text option. The same loss note
states that the texts are unread; the finite point stays. An object that
holds more than one point record states no point.

The finite depth of a key-point extent is the distance from the profile
plane to the point. Its direction runs from that plane to the point. This
depth is for one side, including side `3`.

The topology proxy has the vertex geometry class of §7.6. Its geometry
record stores the model point in metres. The key-point object does not
store a second model point. The feature keeps its side value at name-end
+ 128. The decoder uses `Limit::ToPoint`, with the stored model position
and a native vertex pick that names the proxy object. It charges
`feature.key-point-pick-assumed` because the proxy identifier is used as
the pick name and its portable persistent topology reference is unresolved.
With side `3` the object names one point and the feature names no second
limit. The decoder reads a symmetric extent whose limit is that point and
charges `feature.key-point-sides-assumed`: side `3` extends every other
extruded extent equally to both sides.
A missing extent or vertex slot, a zero reference, or a reference outside
the cluster leaves the feature unresolved with `feature.extent-unread`.
The retained finite depth does not replace the point limit. A wrong extent
or proxy class, an unread point record, or a non-finite point leaves the
feature unresolved with `feature.extent-unread`. A topology proxy or embassy
with a different geometry class also leaves the feature unresolved.

### 6.3 Depth

The depth of a finite extruded feature is a `CLSID_JDim` or a
`Double Value Object`. A one-sided feature extends by the depth from the
profile plane. A feature extended to both sides extends by half the depth to
each side. A finite hole uses its depth on each side (§7.2). A feature of kind
`14` or `16` keeps the depth object of its last finite state; the extent does
not use it.

### 6.4 Revolve axis and angle

The axis of a revolved feature is a `CLSID_JMRefAxis` object. Its byte at
object offset 12 is `3`. The three `f64` at offset 13 are a point on the
axis in model space, and the three `f64` at offset 37 are the unit axis
direction. When present, the `f64` at offset 69 is the finite axis length in
metres. The sweep angle is a `Double Value Object` or a `CLSID_JDim`.

The full form of the axis object holds one source block of 48 bytes, which
names the object that the axis follows. The start of the block varies with the
length of the object: `244` in an object of about 560 bytes, and `253` in one of
660 to 680 bytes. Find it by its class identifier and the other fixed fields. The
class identifier occurs again later in the object, at `464` or `557`. The `u32`
values `0` and `1` follow it there. That block is no source block, and its use is
not known.

| Offset in the block | Field |
| ---: | --- |
| 0 | class identifier `D0 81 00 D6 01 12 CE 11 8E 3B 08 00 36 01 EC 31` |
| 16 | `u32` `16` |
| 20 | `u32` `0x80000000` |
| 24 | `u32` identifier of the source object |
| 28 | identifier `C0 FD 6A A1 C5 AE CD 11 8B A4 08 00 36 24 FC 01` |
| 44 | `u32` `16` |

The short form of 183, 187 or 203 bytes has no source block and names no
source. The source is one of these objects:

- A `CLSID_JLine2d` of the sketch of the step. The axis follows that line.
- A `CLSID_JMTopologyProxy` that holds one line in the coordinates of the sketch
  (§5.5). The axis follows the axis of the sketch or the reference plane that
  the relation rules of §5.5 give. An axis on a reference plane is the line
  where that plane and the plane of the sketch meet. For a model edge, and for a
  plane that does not resolve, the axis follows a native pick that carries the
  line as a 3D witness.

The stored direction can be opposite to the source line. The turn uses the
stored direction. The decoder then states the input as reversed.

The decoder states the source only when both ends of its line are within
`1e-4` mm of the stored axis and the sine of the angle between them is not more
than `1e-6`. The same limits apply to an axis of the sketch that a proxy gives,
and a reference plane must be within `1e-4` mm of both ends. These cases keep
only the stored point and direction and charge `feature.axis-source-unread`: a
line, a sketch axis or a reference plane that is not on the axis, a line that is
not in the sketch of the step, a source of another class, a source object that is
absent, a proxy without exactly one line, an incomplete source block, and more
than one source block. The use of a proxy with the tag of an older save charges
`sketch.proxy-tag-assumed`.

A revolved feature of extent kind `13` turns by the stored angle, which can be
a full turn. A feature of extent kind `17` stores the same side, axis and angle
slots, and its angle is `2π`. If the angle of kind `17` is smaller, the decoder
keeps the stored angle and charges `feature.revolve-angle-assumed`.

### 6.5 Helical protrusion

A `CLSID_JMPart` feature with function `JMHelixProtrusionFunction` or
`JMHelixCutoutFunction` stores these object identifiers after the end of its
function name (§4.2). A cutout uses a cut boolean and charges
`feature.helix-cutout-assumed`. When stored height is zero and the axis at
offset 68 stores a positive finite length at offset 69 (§6.4), that length
supplies the height and derives whichever of start pitch or turns is zero from
the height relation of the pitch law that the end pitch and the pitch increment
select. The
thin-wall slots at offsets 636 to 716 are read only when offset 624 holds the
list header `0x80000010`, count `5`, and `0x80000000`.

| Bytes after the name | Object |
| ---: | --- |
| 68 | `CLSID_JMRefAxis` helix axis (§6.4) |
| 96 | `Double Value Object` start-end |
| 128 | the profile (§5.3) |
| 156 | `Double Value Object` extent kind |
| 184 | `Double Value Object` height |
| 212 | `Double Value Object` pitch |
| 240 | `Double Value Object` revolution count |
| 268 | `Double Value Object` hand |
| 296 | `ReferencePlaneObject` first limit |
| 324 | `ReferencePlaneObject` second limit |
| 352 | `Double Value Object` taper angle |
| 380 | `Double Value Object` taper side |
| 408 | `Double Value Object` end pitch |
| 436 | `Double Value Object` pitch increment |
| 464 | `Double Value Object` start radius |
| 492 | `Double Value Object` end radius |
| 520 | `Double Value Object`, `1` |
| 636 | thin-wall enabled object |
| 656 | thin-wall end-cap object |
| 676 | thin-wall remove-inside object |
| 696 | thin-wall thickness object |
| 716 | thin-wall side object |

The axis can name its source, as the axis of a revolved feature does (§6.4).
The z axis of the helix frame follows that source, under the same conditions and
with the same loss. A helix that runs from the end of its axis has a z axis
opposite to the stored direction, and the input is reversed where that z axis is
opposite to the source line.

Taper side `4` and an absent side apply the angle inward. Side `5`
applies the angle outward. A positive inward angle decreases the radius
along the advance direction. A negative inward angle increases it.
A radius taper uses its radii for either side `4` or `5`.
The angle is in radians. At axial distance `z`, the radius decreases by
`z*tan(angle)`. A radius taper stores its start and end radii in
metres and varies the radius linearly along the advance. A radius taper can start or end
at radius zero. Two zero radii select the angle taper; a zero angle gives a constant radius. The end pitch is a length in metres. The pitch increment is the
`DeltaPitch` argument of `Models.AddFiniteBaseHelix`.
For axial distance `z` and turns `t`, end pitch selects
`z(t) = p*t + (e-p)*t²/(2*N)`, where `p` is start pitch,
`e` is end pitch and `N` is the revolution count. Zero end pitch
selects `e = p`. The total height is `(p+e)*N/2`, or `p*N/(1-r*N/2)` with the
DeltaPitch ratio `r`.
The native law retains the expression and the stored height remains
`stored_height`. DeltaPitch is a dimensionless pitch ratio per turn. Its axial law is quadratic in turns: `z(t) = p*t + a*t²/2`.
`a = p*r/(1-r*N/2)`, where `r` is the stored ratio and `N` is the
stored revolution count. The ratio is valid when `r*N/2 < 1`.
Start pitch is `p`, mean pitch is `p/(1-r*N/2)`, and end pitch is
`p*(1+r*N/2)/(1-r*N/2)`. Nonzero end pitch with nonzero DeltaPitch selects
constant start pitch; the height is start pitch times revolution count.

The source API exposes the thin-wall thickness dimension. Pitch, turns,
height, taper and DeltaPitch field meanings follow the body controls.

The `HelixProtrusions` add-method arguments write these slots:
`TaperAngle` the object at 352, `TaperSide` the object at 380, `EndPitch`
the object at 408, `PitchRatio` the object at 436, `TaperStartRadius` the
object at 464 and `TaperEndRadius` the object at 492. The taper side is a
`Double Value Object` whose value is the `TaperSide` argument, with or
without a taper. Identifier `0` at 380 names no object and states no taper
side. A save with a `TaperSide` argument also names new objects in the
slots from 408 to 520.

Identifier `0` in a field from 352 to 716 names no object and states nothing.
When the feature record ends at or before an optional field from 352 to 492,
the field names no object. A field that begins and is cut off does not read.
A taper angle, end pitch, pitch increment or radius object that does not read
leaves the feature unresolved. A taper-side, thin-wall or offset 520 object
that does not read marks the feature as incomplete. A taper-side object adds
`feature.helix-taper-side-unread` and each other object adds
`feature.extent-unread`.

The extent kind is `13` for a finite helix and `15` for a helix limited
by two planes. A reverse-side parallel plane gives a body; a normal-side
parallel plane gives no body. The pitch stays fixed and the turn count follows
the extent (for example, `turn_count = extent / pitch`). The limiting objects are 1012 bytes long. Each slot names
the plane object directly. The first limit is the `FromPlane` argument of
`AddFromTo` and the second limit is its `ToPlane` argument. The first limit
object stores the `f64` at offset 21, the offset distance of the plane in
metres, negated. Offset 21 is the second coordinate of the plane point that
§8.2 states. A displaced plane also changes its object in five runs at a
24-byte stride in `[102, 221)`. Both limit objects change at 924,
`[926, 928)` and 966 also when only the first plane moves.

The thin-wall enabled, end-cap and remove-inside objects store scalar flags:
`0` clears the control and `1` sets it. The thickness object is a `CLSID_JDim`
with a length in metres when enabled, and a zero `Double Value Object` when
disabled. The side object stores `1` or `2` for the thickness side; the disabled
value is `4`. Side `2` and remove-inside `1` give the same body as side `1`
and remove-inside `0` for the rectangular section. The side codes retain the
source selection. Thin wall changes the profile length from 790 to 796 bytes.
For the rectangular section, the solid has volume 3015.42 mm³ and six faces.
Thickness 0.5 mm gives 1510.59 mm³ and ten faces; end caps give 1516.38 mm³
and twelve faces. Thickness 1 mm gives 2516.13 mm³.

The helix starts at the profile and turns about the axis. The profile
frame stores the start rotation through its plane normal (§5.1). The
radial direction from the axis to the profile centre sets the helix
frame x axis. The profile centre is the mean point of the profile curves by
length. The scalar at 520 is `1` in a 52-byte object.
The scalar remains `1` for either hand, either start-end value,
and changes to height, pitch, revolution count, end pitch, radius taper
and thin-wall controls. Height writes the scalar at 184, pitch at 212,
revolution count at 240, end pitch at 408, and radius taper at 464 and 492. `ProfileSide` leaves the option
scalars unchanged and has no geometric effect for own profiles, profiles
offset on either side of the axis plane, and YZ profiles. The native value
remains retained without a geometry loss. An open-line thin wall gives no body. The profile is
the swept section. The start-end value `29` advances the helix along the axis
direction and `30` advances it against the axis direction. Hand `2` turns by
the right-hand rule along the advance direction (`Hand::Right`). Hand `1` is
assumed to turn opposite to that rule (`Hand::Left`) and charges
`feature.helix-hand-assumed` (DR-4538). The height is the
advance along the axis. For constant pitch it equals pitch times revolution count. The
file stores all three values and does not state which two the user entered.
The initial helix radius is the distance from the axis to the section.

### 6.6 Part copy

Let `p` be the offset after the counted function name, including its zero byte (§4.2). Each slot below is a little-endian `u32` object identifier at `p` plus the stated offset.

| Offset from `p` | Referenced class | Reading |
| ---: | --- | --- |
| 68 | `CLSID_JMPartReference` | Source reference; required class gate |
| 96 | `Double Value Object` | Assumed x scale |
| 124 | `Double Value Object` | Assumed y scale |
| 152 | `Double Value Object` | Assumed z scale |
| 180 | `ReferencePlaneObject` | Mirror plane; `0` keeps the source coordinates |
| 208 | `Double Value Object` | Native numeric option |
| 264 | `ReferencePlaneObject` | Additional plane |
| 516 | `CLSID_JMPartReference` | Second source reference |

A `CLSID_JMPartReference` names a `CLSID_JSite` with the `u32` at object offset 28. An older document declares these classes as `JMPartReference Object` (§4.2) and `JSite` (§9.2), with the same layout. The site's `JSite<N>/\x01Ole` stream uses the document-link reader of §9.3. A readable document path states an external product definition, and `Link.document` names that definition. Do not print this path in diagnostics.

Read the double objects as in §6.1. Read the first three as x, y and z scale factors under `feature.part-copy-assumed`. Keep each readable factor as a native option. Equal positive factors also state `Link.scale`; unequal factors have no uniform scale. Keep the fourth double as `copy_double_4`, with no semantic assumption.

The mirror slot at 180 states placement under `feature.part-copy-assumed`. A zero slot states the identity in `Link.transform`. A readable plane with point `P` and unit normal `n` (§8.2) states the reflection `q - 2((q - P)·n)n` of a source point `q`. The reading assumes that no other slot moves the copy. `Link.transform` applies after `Link.scale`. The order of scale and reflection is unread. A plane through the origin gives the same placement in either order. A plane off the origin states placement only at uniform scale 1. An unread plane or scale leaves placement unread. `Link.transform` is then absent, and the decoder charges `feature.part-copy-unread` with the missing placement.

If the first slot names a `CLSID_JMPartReference`, state `FeatureOperation::Stored` with `StoredOrigin::Linked`. Otherwise keep the native operation. The linked source picks, associativity and link state are unread. Mark the feature `unstated`. The document stores each body in its final state only. Charge `feature.part-copy-unread` for an unresolved result body and for the absent operands, including an unread document path or numeric slot. Omit a value that does not read. DR-1017 lists the saves needed to resolve these operands.

A design body record with marker `0x9c` names the part copy that made the body (§12.3). State its saved body in `bodies` when the copy is active, no feature is rolled back, and both conditions hold:

- The record lists only the part copy and suppressed listed features.
- Each later listed feature has no effect on design bodies, or the records prove that it made or changed another body. A part copy meets this condition when a design record names it as creator. A protrusion, base tab, base contour flange, cutout, hole, round or chamfer meets it when a design record lists it.

This reading assumes that a record lists each later feature of these kinds that changed its body. It charges `feature.part-copy-assumed`. A group, thin wall, split or other feature with an unproved body association leaves the result unresolved. For an active copy with no rollback, keep each body identifier and its saved body in the native selection `result_body`, at the current state, when the record names the copy but the unchanged-body conditions fail. An identifier without a saved body stays as a native pick in that selection. The selection states the final body, and `bodies` stays unstated. A later hole takes the input body under §12.2. When this record alone lists a later Boolean feature or hole whose target §12.2 does not state, its body identifier states that feature's native input target, with `feature.boolean-target-assumed`. The saved final body does not resolve an input-state pick.

When no record states an unchanged saved body, state the body in `bodies` when all of these conditions hold: the part copy is active, it is the only unsuppressed feature that can change body state, no feature is rolled back, and the root product definition has one body with the design role (§12.1). `result_body` is then absent. A part-copy record with an unread creator states no `result_body`.

### 6.7 Stored result of an older feature

An object of the older class `PartObject` (§4.2) can list faces with the
geometry class identifiers and geometry records of §7.6. The `u32` count of
these records is 9 bytes before the first geometry class identifier. The list
states the faces that the feature created. Its count must equal the number of
geometry records, and each record must have a face geometry class.

For an active protrusion or revolved protrusion with a stated open-profile
side (§6.2), the decoder compares the face count with the number of selected
profile curves plus the number of ends. Points and construction curves do not
add a face. A finite extrusion and a partial turn have two ends. A full turn
has none. When the counts agree, the decoder assumes that faces of the earlier
body close the profile on its stated side. It states the native text
`solidedge:open-profile-closure` with the value `earlier-faces` and charges
`feature.open-profile-closure-assumed` (DR-5494). The specific earlier faces
remain unresolved. A different count, an unread face list or an extent without
a finite amount leaves the closure unresolved. The decoder keeps the profile,
side and extent and reports the reason with
`feature.open-profile-closure-unread`.

An object of the older class `PartObject` (§4.2) can end with a box whose sides
are parallel to the model axes. The box has two forms. The long form has 84 bytes.
The short form has 64 bytes. Each form ends at the end of the object. Offsets
count from the start of the form:

| Offset | Field |
| ---: | --- |
| 0 | 12 bytes that differ between the two forms |
| 12 | three `f64`: least x, y and z in metres |
| 36 | three `f64`: greatest x, y and z in metres |
| 60 | zero bytes to the end of the object |

In the long form, the 12 bytes `00 00 00 00 88 00 00 0b 00 00 00 00` come
before the box, and 24 zero bytes follow the box. In the short form,
12 zero bytes come before the box and four zero bytes follow it. Each corner
must be finite in metres and in millimetres. The greatest coordinate must
exceed the least coordinate along each axis.

For an active protrusion or revolved protrusion with a stated open-profile
side, the decoder assumes that this box encloses the body after the feature
and charges `feature.body-box-assumed` (DR-5494). The native points
`solidedge:body-box-min` and `solidedge:body-box-max` hold the corners in
millimetres. The box is read independently of the face list. An unread box
leaves these native points absent and keeps a readable closure.

### 6.8 Multibody Boolean

Let `p` be the offset after the counted function name
`JMMultibodyBooleanFunction`, including its zero byte (§4.2). Each list header
has the three `u32` words `(0x80000010, count, 0x80000000)`.

| Offset from `p` | Content |
| ---: | --- |
| 60 | Target list header (`count = 1`) |
| 72 | `u32` target `CLSID_JMTopologyProxy` whole-body pick (§7.6) |
| 92 | Tool list header (`count = 2 * n`, `n >= 1`) |
| 104 + 40·`k` | `u32` tool `k` `CLSID_JMTopologyProxy` whole-body pick (§7.6) |
| 124 + 40·`k` | `u32` tool `k` `Double Value Object` flag |

Three `0x10 0x80000000` typed single slots follow the tool list at
`b = p + 104 + 40 * n`, `b + 28` and `b + 56`, each naming a
`Double Value Object`:

- `b` stores the Boolean operation code: `130` for subtraction (`Cut`), `131`
  for union (`Join`) and `132` for intersection (`Intersect`).
- `b + 28` and `b + 56` hold unread real flags retained as native options
  `solidedge:boolean_option_1` and `solidedge:boolean_option_2`.

The per-tool flag scalar is retained as `solidedge:boolean_tool_flag` when
uniform across all tools, or as `solidedge:boolean_tool_flag_<k>` otherwise.
Tool disposition (`tools_after`) remains unstated. Target and tool picks keep
their body identifiers as native picks anchored at `Input` (§12.1), because
intermediate bodies may be consumed before the saved final state.

## 7. Holes, rounds, chamfers and thin walls

### 7.1 Dimension values

A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of
the object it dimensions at offset `p`, then a `u32` type code. The `u32` at
`p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in
the 459-byte and 466-byte layouts and 144 in the 455-byte layout.
Older layouts hold the same fields at an earlier offset: `p` is 128 in the
434-byte layout, 124 in the 423-byte layout, and 116 in the 395-byte and
402-byte layouts.

The 450-byte dimension form stores marker `1` at offset 136, target `T` at
140, repeated target `T` at 190, and the `f64` value at 194.
The 410-byte dimension form stores marker `1` at offset 116, target `T` at
120, repeated target `T` at 170, and the `f64` value at 174.
The 358-byte dimension form stores marker `1` at offset 104, target `T` at
108, repeated target `T` at 158, and the `f64` value at 162.
The 348-byte dimension form stores marker `1` at offset 100, target `T` at
104, repeated target `T` at 154, and the `f64` value at 158. The 341-byte and
263-byte forms use the same offsets.
The 317-byte dimension form stores marker `1` at offset 92, target `T` at
96, repeated target `T` at 130, and the `f64` value at 134. A 317-byte object
can also hold the fields of the 402-byte layout; the decoder tries those
offsets first.
The 325-byte dimension form stores marker `1` at offset 92, target `T`
at 96, repeated target `T` at 138, and the `f64` value at 142.
The 289-byte form stores marker `1` at 88, target `T` at 92, repeated
target `T` at 126, and the `f64` value at 130. The target must be nonzero.
The decoder reads a 332-byte object with the offsets of the 325-byte form,
and a 296-byte object with the offsets of the 289-byte form. These forms
require one of the stated object lengths. Their values supply round radii
and finite extrusion depths in metres. The older operand class mapping
reports `feature.legacy-operands-assumed`.

### 7.2 Holes

A `CLSID_JMPart` feature with function `JMHoleFunction` stores these object
identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the profile (§5) |
| 96 | the `CLSID_JMHolePropData` object |
| 124 | the counterbore depth, a `CLSID_JDim` or `Double Value Object`, or `0` |
| 152 | the countersink angle, a `CLSID_JDim`, or `0` |
| 208 | the extent kind (§6.2) |
| 236 | the side (§6.2) |
| 264 | the depth of a finite hole, a `CLSID_JDim` or `Double Value Object`, or `0` |
| 292 | the first plane of a hole between two planes |
| 320 | the second plane of a hole between two planes |
| 460 | the thread depth, a `Double Value Object`, or `0` |
| 488 | the hole diameter, a `Double Value Object`, or `0` |
| 516 | the counterbore or countersink diameter, a `Double Value Object`, or `0` |

The decoder reads hole extent kind `14` as `Limit::Next`, with
`feature.hole-extent-assumed`. This reading applies the extent enumeration
in §6.2 to the hole slot at name-end + 208. A hole of kind `14` stores `0` in
the slot at name-end + 264. Offset 72 of its `CLSID_JMHolePropData` object can
keep a depth that is not the depth of the hole, and the decoder does not use it.
With another unlisted extent kind, the hole states no extent. A hole whose
diameter, head size, extent or side does not read states its positions and its
other operands. The decoder adds `feature.dressup-unread` for each operand that
does not read and marks the members of the hole as unstated.

The final body can confirm kind `14`, and the decoder then omits
`feature.hole-extent-assumed`. The faces that name the hole as their producer
(§12.1) supply its walls: the cylinders and cones about the axis through a hole
position. The body confirms the extent when these conditions hold at each
position:

- Each edge between a wall and another face is a circle about the axis.
- The walls start on the profile plane and end at one greater depth in the
  drilling direction. At both ends, the edge joins a wall to a face that the
  hole did not make.
- Each other edge is between the two ends and joins two faces of the hole.

A hole with a floor, and a hole that continues through a second wall, do not
meet these conditions.

Side `3` drills to both sides of the profile plane. For a finite hole with
a plain head, the stored depth applies to each side. The decoder places each
start point one depth along the profile normal, sets the direction against
the normal and states twice the depth. Each hole with side `3` retains the
native text option `solidedge:hole-side` as `both`.
For kind `14` or `16`, or a hole with a counterbore or countersink, the decoder
keeps the stored extent against the normal, marks the members unstated and
charges `feature.hole-side-assumed`. The headed side-3 reading remains an
assumption (DR-5493).

A hole of kind `15` uses `ReferencePlaneObject` limits (§8.2). A plain hole
runs from the first plane to the second. The first plane supplies its start
positions and the second supplies `Limit::ToPlane`. A start away from the
profile plane uses the position constructions below.
The order of the planes sets the direction; the side and retained finite
depth do not set it. A counterbore or countersink starts on the profile plane,
has its head there and runs to the second plane. Its first plane does not
change the solid. A tapped hole with a counterbore uses this reading with
`feature.hole-extent-assumed`. Each plane used by the reading must be parallel
to the profile plane. An unread plane, coincident plain-hole limits or a
headed end plane on the profile plane leaves the hole without an extent or
direction. The hole keeps its other operands, marks its members unstated and
charges `feature.dressup-unread`.

Each `CLSID_JHole2d` member of the profile is one hole position. Its `f64`
values at object offsets 8 and 16 are the position x and y in the profile
frame (§5.1). When present, the `f64` at object offset 40 is the bore diameter
cut in the solid, in metres, and the `f64` at object offset 66 is the radius of
that bore. A diameter dimension of a hole position repeats the bore diameter
(§5.5).

For a start away from the profile plane, each position construction keeps its
sketch point in stored order with a `Whole` `Projection` input. A second input
states `Whole` `Offset` from the sketch's XY plane with the signed start
distance. The distance is positive along the profile normal. For a finite
plain hole with side `3`, the start distance and the length of twice the depth
both stay literal when the depth slot names a parameter, because a dimension
cannot state twice a parameter. The resolved point
keeps its model coordinates. These symbolic picks use the input anchor and
state no resolved pick without stored input-state geometry. If any position
has no unique stated sketch point, the hole keeps resolved position values,
charges `feature.hole-positions-resolved`, and retains the source profile in
the native ordered selection `solidedge:hole-profile`.

A `CLSID_JMHolePropData` object stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` hole type: `0` simple, `1` countersink, `2` counterbore, `3` tapped |
| 12 | `f64` hole diameter in metres, even in inch documents; the tap drill or nominal thread diameter of a tapped hole |
| 20 | `f64` counterbore or countersink diameter in metres, even in inch documents |
| 28 | `f64` counterbore depth in metres, even in inch documents |
| 36 | `f64` countersink angle, in degrees |
| 72 | `f64` hole depth in metres, even in inch documents |
| 80 | `u32` threaded flag: `1` for a tapped hole, `0` otherwise |
| 92 | `f64` thread depth: in millimetres for fixed-offset threads, and in the thread standard's unit (`mm` for `DIN Metric`, `in` for `ANSI Inch`) for inline threaded holes |
| 1045 | `f64` nominal thread diameter, in millimetres |
| 1053 | `f64` thread minor diameter, in millimetres |
| 1061 | `f64` thread major diameter, in millimetres |
| 1069 | `u32` thread designation length `k`, in UTF-16 code units |
| 1073 | `k` UTF-16LE code units: the thread designation |

When the threaded flag at offset 80 is `1` and hole type is not `3`, the
thread specification follows the last counted `JMHoleDataToHole2dUpdateFunc`
or `JMDimToHoleDataUpdateFunc` name and its counted reference slots: a `u32`
thread-kind word (`0` internal, `1` external), three `f64` diameters (major,
internal minor `D1`, external minor `d3`), a counted UTF-16LE designation, and
an optional standard name (`DIN Metric` in millimetres, `ANSI Inch` in inches).
The decoder states the `CLSID_JHole2d` offset-40 bore diameter as the hole
diameter when all members agree on a positive finite value. It requires kind
`0` (internal) on a tapped hole and states the thread in `Hole.thread` with
`D1` as `minor_diameter`.

A hole of type `3` can store a counterbore diameter and depth at offsets 20
and 28, together with the thread depth at offset 92.

A hole of type `3` is threaded with the stored thread. With offset-80 flag
`0`, a type-0 hole with a designation and an offset-12 diameter equal to the
nominal diameter at +1045 is assumed threaded. The decoder charges
`feature.hole-thread-assumed`. Its major diameter is the nominal diameter.
Three counted UTF-16LE names follow the designation. The first starts 98 bytes
after the designation end; the third repeats the designation. The tap drill
`f64`, in millimetres, starts 64 bytes after the third name end. The drill must
be positive and less than the nominal diameter. The profile bore diameter
takes precedence; otherwise an unread drill leaves the bore diameter and
thread unstated with `feature.dressup-unread` and `feature.thread-unread`.
The hole keeps its positions, head, extent and direction, and marks its
members unstated. Other holes with flag `0` keep their shape without these
retained thread values. Flag `1` uses the inline thread reading above.

Thread depth counts from the profile plane. A plain hole between planes adds
the distance from its start to that plane to the blind thread length. If this
length is not positive, the native length option `solidedge:thread-depth`
retains the stored depth. For side `3`, the thread is assumed to lie half on
each side of the profile plane. The decoder omits the thread length from the
hole start, retains that option and charges `feature.thread-depth-assumed`.
The thread depth at offset 92 is stored for every hole type. It does not change
the solid. The field that stores the thread depth method is not known
(DR-1027). The decoder states the depth as a blind thread length and reports
`feature.thread-depth-assumed`.

A hole of type `0` can store a counterbore diameter and depth at offsets 20
and 28. They do not apply, and the hole removes a bore only.

A hole of type `2` removes a bore of the diameter at offset 12 and a
counterbore of the diameter at offset 20. The depth of the counterbore is the
dimension of slot 124, or the `f64` at offset 28 when the slot is `0`. Both
start at the profile plane. The depth of the hole is measured from the
profile plane and includes the counterbore depth. A tapped hole with no
selected thread has the type of its hole shape, `2` with a counterbore and `0`
without one, and it stores `-1` at offsets 1053 and 1061.

A `CLSID_JMPart` feature with function `JMThreadFunction` stores these
references after the end of its function name (and its `u32` slot count):

| Bytes after the name | Slot | Object |
| ---: | --- | --- |
| 60 | single | the `CLSID_JMHolePropData` object with type `5` |
| 88 | list of 1 | the `CLSID_JMTopologyProxy` that selects the cylindrical face |
| 120 | list of 1 | a `Double Value Object` direction code |
| 152 | list of 1 | the start `CLSID_JMTopologyProxy` (edge or vertex) |
| 184 | single | a `Double Value Object` blind depth in metres, or `0` for full length |

In a `CLSID_JMHolePropData` object of type `5`, offset `88` is `0` for a blind
thread and `1` for a full-length thread. After the counted ASCII name
`JMThreadParamsToHoleDataUpdateFunc\0`, a `u32` count of `5` precedes five typed
reference slots (28 bytes for a single slot, 8 bytes for an empty list,
12 + 20·`n` bytes for a list of `n` items), followed by a `u32` thread-kind
word (`0` internal, `1` external), three `f64` diameters (major, internal
minor `D1`, and external minor `d3`), and a `u32`-counted UTF-16LE designation
with no terminator. After the designation, when the constants `1`, `2`, `1`,
three `f64`, `1`, 28 zero bytes, a counted UTF-16LE prefix, `0`, `3`, `2`, and
12 bytes follow, the next counted UTF-16LE string is the standard name (or
empty). Diameters are scaled by `25.4` when the standard name contains `Inch`,
and read in millimetres otherwise. The decoder chooses `minor_diameter` from
the kind word in one shared parser: `D1` for internal threads (`0`) and `d3`
for external threads (`1`). It rejects other kind words. The decoder emits
`FeatureOperation::Thread` with the face proxy, edge start proxy (retaining
non-edge start object ids in `solidedge:thread-start-object`), `D1` in
`solidedge:thread-internal-minor-diameter`, `d3` in
`solidedge:thread-external-minor-diameter`, and direction code in
`solidedge:thread-direction`. It charges `feature.thread-assumed` because
pitch, hand, modeled flag, and the direction code remain unread (DR-4527).

### 7.3 Rounds

A `CLSID_JMPart` feature with function `JMRoundFunction` holds `n` edge sets.
Its object identifiers after the end of its function name are:

| Bytes after the name | Object |
| ---: | --- |
| 72 + 20·k | the `CLSID_JMTopologyProxy` that selects the edges of set `k` |
| 84 + 20·n + 20·k | the kind of set `k`, a `Double Value Object` |
| 96 + 40·n + 20·k | the radius of set `k`, a `CLSID_JDim` |

`k` runs from `0` to `n` − 1. Set kind `1` is a constant radius. The count
`n` is the number of consecutive `CLSID_JMTopologyProxy` identifiers from
72 bytes after the name. A round of the three edges that meet at one corner
holds three sets of kind `1`, one for each edge, each with its own radius.

The face that a round makes continues past the end of a stored edge. Where it
leaves the body, the round ends. Where it does not leave the body, the round
changes the next tangent edge too, except in one save (DR-5238). For an arc and
the straight edges that are tangent to it, the saves show:

| Corner | Stored edge | Tangent edge | Changed |
| --- | --- | --- | --- |
| convex | straight | arc | no |
| convex | arc | straight | yes |
| concave | straight | arc | yes |
| concave | arc | straight | no |

The proxies do not store the changed edges, and they do not state on which side
of an edge the body is. When every stored edge reads and each end of every
curved edge of the round meets another stored edge, the decoder states the
stored edges as a selection with propagation off. When a straight edge of this
selection has an end that meets no other stored edge, the decoder assumes that
no concave corner follows and charges `feature.edge-stop-assumed`. In all other
cases it does not state the propagation.

A radius slot can name a `Double Value Object` in place of a `CLSID_JDim`. The
decoder reads its value (§6.1) as the constant radius of the set in metres and
charges `feature.round-radius-assumed`. A set whose kind or radius does not read
keeps its edges and states no radius. The decoder adds `feature.dressup-unread`
for it and marks the members of the round as unstated.

Set kind `2` is a variable radius. In a round of one set of kind `2`, the
radius slot of the set holds `0`. The vertex proxies follow: `m` consecutive
`CLSID_JMTopologyProxy` identifiers, 20 bytes apart, start 168 bytes after the
name. The `m` radii follow: `m` `CLSID_JDim` identifiers, 20 bytes apart, start
12 bytes after the last vertex proxy. Vertex `j` and radius `j` form one
station. A vertex proxy (§7.6) holds an end point of the edge of the set. The
station is at the start of the edge when the vertex is the start point of the
edge, and at its end when the vertex is the end point. The stored vertex
order does not follow the direction of the edge.

### 7.4 Chamfers

A `CLSID_JMPart` feature with function `JMChamferFunction` stores these
object identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the chamfer type, a `Double Value Object` |
| 96 | the `CLSID_JMTopologyProxy` of the reference face, or `0` |
| 128 | the `CLSID_JMTopologyProxy` of the edges |
| 156 | the first setback, a `CLSID_JDim` |
| 184 | the second setback or the angle, a `CLSID_JDim`, or `0` |

The table gives the offsets of a chamfer with one edge set. A chamfer of type
`41` can hold `n` edge sets, which all have the one setback. The `n`
`CLSID_JMTopologyProxy` identifiers of the edges are 20 bytes apart from
offset 128, and the first setback is at offset 136 + 20·n. The count `n` is
the number of consecutive proxy identifiers. A chamfer of another type with
several edge sets stays unresolved (DR-5237).

The face of a chamfer continues past the end of a stored edge, but a chamfer
does not change a tangent edge that is not stored. Solid Edge refuses a chamfer
of only an arc of a convex corner between straight edges, and also a chamfer of
the arc and one of the two straight edges. When every stored edge of a chamfer
reads, the decoder states its edges as a selection with propagation off, except
that the edges of a `SEGetSmoothEdgeSeq` selector keep the tangent-connected
selection of §7.6. When a stored edge does not read, the selection states no
propagation.

Chamfer type `41` has one setback on both faces. Type `43` has two setbacks;
the first setback is on the reference face. Type `42` has a setback on the
reference face and an angle from it.

In a chamfer of type `43`, the reference slot selects the planar face on which
the first setback is measured. The second setback is measured on the other face
at the edge. The slot selects the same face when the two setbacks exchange
values.

### 7.5 Thin walls

A `CLSID_JMPart` feature with function `JMThinwallAssocFunctionNew` stores
these object identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the thin-wall type, a `Double Value Object` |
| 96 | the wall thickness, a `CLSID_JDim` |
| 124 | the `CLSID_JMTopologyProxy` of the open faces |

Type `4` hollows the body inward by the thickness, with the open faces
removed.

The proxy of the open faces holds one face record (§7.6) for each open face.
Its stated record count is the number of open faces. A thin wall reads each
record as one face pick with the stored surface, named by the object
identifier of the proxy and the zero-based index of the record. As §7.6
states, a face record that does not state a surface is a pick without a
surface, and a record of an edge or a vertex leaves the selection unread. The
selection is not complete if a record states no surface or the number of
records differs from the stated count.

### 7.6 Topology proxies

A `CLSID_JMTopologyProxy` object holds the geometry of the entity it selects,
in the part frame and in metres. A geometry class identifier is a
16-byte sequence in the object whose last ten bytes are `CE 11 9A 5E 08 00 36
9B 41 02`. A geometry record starts at the byte after it. The first six
bytes of the identifier give the geometry class:

| First six bytes | Selected entity | Geometry record |
| --- | --- | --- |
| `74 0C 54 25 15 3A` | straight edge | `u8` `3`, `f64` start point (3), `f64` unit direction (3), `f64` `0`, `f64` length |
| `76 E3 FE 7C 16 3A` | planar face | `u8` `14`, `f64` point (3), `f64` unit normal (3), `f64` unit vector (3) |
| `72 C7 D4 1D 15 3A` | vertex | `f64` point (3) |
| `92 DA 66 66 16 3A` | circular edge | `u8` `15`, `f64` center (3), `f64` unit axis (3), `f64` start vector (3), `f64` `1`, `u32` `0` |
| `BE DA BE 91 16 3A` | cylindrical face | `u8` `23`, `f64` point on the axis (3), `f64` unit axis (3), `f64` radius vector (3) |
| `16 66 43 6B 16 3A` | circular arc | `u8` `16`, `f64` center (3), `f64` unit axis (3), `f64` start vector (3), `f64` `1`, `f64` start angle, `f64` end angle |
| `2E 54 C8 71 16 3A` | spline edge | the spline edge record, which starts with `u8` `27` |
| `A0 09 1D 96 16 3A` | face with another surface | `u8` `24`, then for a spline surface the spline record |

A proxy starts with these fields:

| Object offset | Field |
| ---: | --- |
| 16 | `u8` `0xC8` |
| 17 | `u8` entity kind: `1` one face, `2` one edge, `6` vertex, `8` several whole bodies, `10` several faces, `15` whole body |
| 21 | `u32` body identifier (§12.1) for entity kind `15` |
| 30 | `u32` count of named faces, `0` for entity kind `15` |

A proxy of entity kind `15` holds no geometry record. When bit `0x80000000` is
set in the offset-8 flags word, the `0xC8` header, entity kind, body
identifier and face-name count shift forward by four bytes (to offsets 20, 21,
25 and 34). The `u32` count of
geometry records is 9 bytes before the first geometry class identifier.

A proxy of entity kind `8` selects several whole bodies and holds no geometry
record. It stores a `u32` body count at object offset 25. From offset 29, it
stores one entry of 17 bytes for each body:

| Entry offset | Field |
| ---: | --- |
| 0 | `u8` entity kind `15` |
| 4 | `u32` body identifier (§12.1) |

A zero count, a repeated identifier, an entry of another kind, or an entry
that does not fit leaves the selection unread. The remaining entry bytes
have no stated meaning.

The spline record holds a tensor-product surface. Its offsets are relative to
the kind byte:

| Record offset | Field |
| ---: | --- |
| 0 | `u8` `24` |
| 1 | `u32` pole count `nu` in the u direction |
| 5 | `u32` pole count `nv` in the v direction |
| 9 | `nu` × `nv` poles of three `f64`, with the u index running fastest |

The `u32` rational flag follows the poles. Flag `1` puts `nu` × `nv` `f64`
weights after it, in pole order; flag `0` stores no weight. The poles are not
multiplied by their weights. The u knot vector and then the v knot vector
follow. Each is a `u32` knot count and that number of `f64` knots, with every
repeated knot written out. The degree of a direction is its knot count less its
pole count less one. A record with another flag, a non-finite value, a weight
that is not positive, or knots that do not form a knot vector does not state a
surface.

The spline edge record holds a curve. Its offsets are relative to the kind
byte:

| Record offset | Field |
| ---: | --- |
| 0 | `u8` `27` |
| 1 | `u32` pole count `n` |
| 5 | `n` poles of three `f64` |

The `u32` rational flag follows the poles and is `0`. The knot vector follows
as a `u32` knot count and that number of `f64` knots, with every repeated knot
written out. The degree is the knot count less `n` less one. The knots do not
have to start at `0`: they keep the values of the part of the curve that the
edge covers. The first and the last knot have the multiplicity of the degree
plus one, so the edge starts at the first pole and ends at the last pole. The
decoder does not read the 13 bytes after the last knot. A record with another
flag, a non-finite value, or knots that do not form a knot vector does not
state an edge. A curve without that end multiplicity, or with equal first and
last poles, states no end points.

A proxy that selects several faces holds one geometry class identifier and one
geometry record for each face. Two records can state the same cylinder, because
two faces can lie on one cylinder. The decoder states one pick for each record,
named by the object identifier of the proxy and the zero-based index of the
record. A record that does not state a surface is a pick without geometry. A
record of an edge or a vertex leaves the face selection unread. A face
selection is complete when every record states a surface and the number of
records equals the stored count.

A proxy that selects several edges holds one geometry class identifier and one
geometry record for each edge, one after the other. Each record is one selected
edge. A record that repeats an earlier record states its edge once. When some
records do not read, the decoder states the edges that read. Each other record
is a pick without geometry, named by the object identifier of the proxy and the
zero-based index of the record, and the feature charges
`feature.selection-unread`. A flange or a hem charges
`sheet-metal.flange-field-unread` or `sheet-metal.hem-field-unread` instead.
A value that needs one edge or one vertex reads only from a proxy that states
one record and holds one record.

The fields at record offsets 1, 25 and 49 have the same positions as
the center, normal and radius vector of the arc record in §15.6. The arc
start angle is at record offset 81 and the arc end angle is at record
offset 89. A circular edge record holds 85 bytes and ends with a `u32` `0`
at record offset 81; bytes from offset 85 onward do not belong to the
record. These offsets are relative to the kind byte.

The start vector of a circle or an arc is perpendicular to the axis, and its
length is the radius. The point of the arc at angle `t` is the center plus the
start vector turned by `t` radians about the axis in the right-handed sense.
The arc starts at the start angle and ends at the end angle.

For an arc record (`16`), the `f64` at record offset 73 is the ratio `r` of the
minor radius to the major radius. When `r` equals `1`, the record is a circular
arc with radius equal to the length of the start vector. When `0 < r < 1`, the
record is an elliptic arc with major direction along the start vector, major
radius equal to its length, and minor radius `r` times that length; the point at
angle `t` is the center plus `cos(t)` times the start vector plus `sin(t) * r`
times the cross product of the unit axis and the start vector. Records with a
non-finite ratio, a ratio outside `(0, 1]`, or a full-circle record (`15`) with
a ratio other than `1` do not read.

Before the first geometry record, a proxy header starts right after its PSM
object frame (`51 51`, form, object identifier, flags, an extra `u32` when
bit 31 of the flags word is set, and payload length) with `0xC8`, followed by
a moniker tree and a 30-byte footer (`0xFF`, 16-byte GUID,
`u32` `1`, `u32` stored geometry record count, `u32` `0` or `1`, and `0x02`).
The second byte of each node, written `vv`, is a variant byte. The variants
`0x80` through `0x93` share the node forms below, and one tree can mix them.
The decoder reads a node of any variant with bit `0x80` set by these forms:

| Prefix | Form |
| --- | --- |
| `01 vv 00 00` | `u32` count followed by that many child nodes |
| `07 vv 20 00` | `u32` name length, name bytes, two flag bytes, and a child node |
| `08 vv 20 00` | one or more consecutive `01 vv 00 00` list nodes |
| `0E vv 20 00` | `u32` `1`, `u32` name length, name bytes, `u8` `0`, 16-byte GUID, `u32` `1`, two flag bytes, and a child node |
| `02 vv 42 02` | edge moniker: `u32`, `0xFFFFFFFF`, `0x02`, nonzero `u32` GUID count `g`, `g` 16-byte mixed-endian binary GUIDs (`u32` little-endian, `u16` little-endian, `u16` little-endian, eight bytes in stored order), and two nonzero `(u32 guid_index, u32 face_index)` pair lists with `guid_index < g` |
| `02 vv 43 02` | three-list edge moniker: the same header and GUID array followed by three pair lists |
| `02 vv 46 02` | compound edge moniker: the same header and GUID array, two pair lists, two `u32` counts `k1` and `k2`, and `k1 + k2` pair lists |
| `01 vv 42 02` | face moniker: the same header and GUID array followed by one nonzero pair list |
| `01 vv 46 02` | compound face moniker: the same header and GUID array, one pair list, `u32` `k`, and `k` pair lists |
| `04 vv 49 02` / `04 vv 41 06` | other moniker: two `u32` words, `0x02`, nonzero `u32` `g`, `g` 16-byte GUIDs, and one pair list |

Each GUID resolves through the owning body's `MONIKER/GUID_TABLE_ATTRIB`
attribute in the Parasolid partition or transmit stream (§12.1), and each
`(guid_index, face_index)` pair matches the `MONIKER/MONIKER_DATA_ATTRIB`
attributes on surviving faces. When the header frames sequentially to the
30-byte footer, every leaf record is `0x02 vv 42 02`, the leaf count equals
both the geometry record count and the stored count, and the footer count
matches that count, the decoder keeps each record's bytes in the pick's
native name. When an edge pick of any feature resolves both adjacent faces through
`SolidEdge/MNKR_ATTR_CID` to distinct structured face names from features
strictly before the selecting feature, the pick uses `TopoName::Bounded` over
those two face names and keeps its native moniker bytes; when either face
name lacks uniqueness (more than one matching face or more than one surviving
edge between the pair), the decoder also charges
`feature.pick-name-ambiguous`. When both sides resolve to the same
undifferentiated feature name, the pick stays native with its moniker bytes
and charges `feature.pick-name-ambiguous`. When only one side or neither side
survives, the pick stays native with its moniker bytes and charges
`feature.pick-face-missing`. When a round or chamfer proxy header frames sequentially to the 30-byte footer,
every leaf is a `0x02 vv 42 02` edge moniker wrapped directly by a
`0x07 vv 20 00` node named `SEGetSmoothEdgeSeq\0` with flag bytes `01 01`, and
the leaf count differs from the geometry record count, the decoder emits
`Picks::Rule` with one `SelectionRule::Explicit` term holding the distinct
start-edge monikers and `Propagation::Connected` with `Continuity::G1`, and
retains every decoded geometry witness in `resolved`. `SEGetRoundableEdgeSeq`
can turn sharp corners, and `JMGetRoundableEdgesOfFace2` wraps one
`0x01 vv 42 02` face moniker while omitting non-roundable edges of that face,
so those selectors stay `Picks::Named` with their witnesses. Similarly, the face
picks of every feature preserve `0x01 vv 42 02` bytes when the header frames
cleanly and resolve surviving earlier faces to their structured names. A face
that does not survive charges `feature.pick-face-missing`, except where the
feature removes the faces it selects: a thin wall, a face deletion and a face
replacement. Moniker records with another tag (`0x43`, `0x46`, or `0x04`) or a
mismatched count leave the native name unset (for edges) or fall back to the
proxy object identifier and record index (for faces).

The end point of a straight edge is the start point plus the length times the
direction. The unit normal of a planar face points out of the material.

A proxy of 559 bytes that selects a straight edge holds the geometry class
identifier at object offset 104, so that its geometry record starts at offset
120 and the edge start point, the unit direction and the length are at object
offsets 121, 145 and 177.

The 559-byte straight-edge proxy stores this feature reference:

| Object offset | Field |
| ---: | --- |
| 360 | `u32` `16` |
| 364 | `u32` `0x80000000` |
| 368 | `u32` identifier of a `CLSID_JMPart` feature |

The reference does not name the feature that created the selected edge. Where
an older feature supplies the edge, the reference names a later feature,
commonly the one directly before the selecting feature. The byte at object
offset 70 differs between edges of one feature.

A proxy of another size holds the geometry class identifier at another
offset, and its geometry record follows it as above. The geometry record of a
straight-edge proxy of size `S` starts at offset `S` - 439. A proxy of 563
bytes stores an 8-byte header extension. A proxy of 575 bytes stores two more
`(u32 0, u32 n << 16)` pairs in its name list.

### 7.7 Scale Body

`JMScaleBodyFunction` scales one body about a vertex in the part frame.
The parameter offsets are relative to the end of the function name.
The body reference is at +72 and the origin reference is at +100.
The x, y and z factors are Double Value Object references at +160, +180
and +200. Each factor slot occupies 20 bytes. The two reserved value slots
at +220 and +240 hold zero. The factors apply independently along the
part axes. The body proxy stores its body key as a `u32` at object offset
21. This key is the body role identifier (§12.1) and the PartsLiteData
body identifier (§12.2). The vertex proxy stores three `f64` coordinates
in metres at object offset 136. The decoder retains each readable operand
when another operand is unread. An unread factor or origin marks the feature
as incomplete.

### 7.8 Draft and move face

A `CLSID_JMPart` feature with function `JMAddDraftAssocFuntionEx` (without
`c`) stores these references after the end of its function name:

| Bytes after the name | Slot | Object |
| ---: | --- | --- |
| 60 | list of 1 | a `CLSID_JDim` draft angle in radians |
| 92 | list of 1 | the drafted `CLSID_JMTopologyProxy` faces |
| 124 | single | a `Double Value Object` mode code |
| 152 | single | the neutral `ReferencePlaneObject` (§8.2) |

The decoder emits `FeatureOperation::Draft` with the drafted faces, neutral
plane, and angle, retains the mode code in `solidedge:draft-mode`, and charges
`feature.draft-assumed` because the pull direction, angle sign, and mode code
are unconfirmed (DR-4529).

A `CLSID_JMPart` feature with function `SEMoveFaceAssocFunction` stores these
references after the end of its function name:

| Bytes after the name | Slot | Object |
| ---: | --- | --- |
| 60 | single | the moved `CLSID_JMTopologyProxy` face or faces |
| 88, 116, 144 | single | optional reference `CLSID_JMTopologyProxy` objects |
| 172 | single | a `CLSID_JDim` or `Double Value Object` distance in metres |
| 200, 228, 256, 340, 368, 396 | single | `Double Value Object` mode codes |

The decoder emits `FeatureOperation::MoveFaces` and retains the distance,
optional reference identifiers, and mode codes in native options. Because the
translation sign along the face normal is not determined by the distance slot
alone, it emits `TransformStep::Native` with unstated members and charges
`feature.move-face-assumed` (DR-4529).

## 8. Patterns and mirrors

### 8.1 Pattern features

A pattern is a `CLSID_JMGroup` entry of the navigator (§4.1). A wrapper group
stores the counted ASCII function name `JMGroupDummyFastPatternFunction` with
its zero byte after a variable-length ASCII occurrence name. Because that
occurrence name holds the decimal object identifier of the carrier part, fixed
offsets after it shift with the digit count. Relative to the end of
`JMGroupDummyFastPatternFunction` including its zero byte, the wrapper group
stores two reference triples `(0x10, 0x80000000, id)`:

| Bytes after the name | Field |
| ---: | --- |
| 32 | `u32` `0x10` |
| 36 | `u32` `0x80000000` |
| 40 | `u32` identifier of the carrier `CLSID_JMPart` (`JMFastPatternFunction`, `JMFastMirrorFunction`, or `JMBodyPatternFunction`) |
| 60 | `u32` `0x10` |
| 64 | `u32` `0x80000000` |
| 68 | `u32` identifier of the seed feature |

When no counted `JMGroupDummyFastPatternFunction` name is present, the group
object stores:

| Offset | Field |
| ---: | --- |
| 106 | `u32` identifier of the `CLSID_JMPart` object with function `JMFastPatternFunction` |
| 337 | `u32` identifier of the seed feature |

An older group form stores both identifiers later. The decoder uses it when
offset 107, and not offset 106, names the pattern part (§4.2):

| Offset | Field |
| ---: | --- |
| 107 | `u32` identifier of the pattern part |
| 339 | `u32` identifier of the seed feature |

The profile of the `JMFastPatternFunction` or `JMBodyPatternFunction` object
(§5.3) has one `CLSID_JPattern2d` member. For a `JMBodyPatternFunction`
carrier, the decoder reads the seed and profile as a pattern of the seed and
charges `feature.body-pattern-assumed`. See DR-4526.

A `CLSID_JPattern2d` object holds the pattern parameters after the last
occurrence of the GUID `{0145EEC0-1602-11CE-B7EE-08003601E53B}` in it. With
`E` the offset after that GUID:

| Offset | Field |
| ---: | --- |
| `E` + 14 | `u32` pattern kind: `1` rectangular, `2` circular |
| `E` + 26 | `u32` first count |
| `E` + 30 | `u32` second count |
| `E` + 34 | `f64` first spacing, or the angle between instances |
| `E` + 42 | `f64` second spacing |
| `E` + 74 | `u32` occurrence count `n` |
| `E` + 78 | `n` occurrence entries |

An entry of the occurrence table has 12 bytes:

| Entry offset | Field |
| ---: | --- |
| 0 | `u16` index along the first direction, from 0 |
| 2 | `u16` index along the second direction, from 0 |
| 4 | `u32` suppression state: `0` active, `1` suppressed |
| 8 | `u32` suppression state, repeated |

The table includes the seed at `(0, 0)`. A rectangular pattern has first count
times second count entries. A circular pattern has first count entries with
second index zero. The second index changes first. The stored indices give the
position of each entry. A suppressed occurrence adds no geometry. The other
occurrences keep their positions. The decoder states suppressed occurrences as
skipped instances. A count mismatch, a repeated or out-of-range index, a
suppressed seed, an unknown state, unequal state words, or a truncated table
charges `feature.pattern-occurrences-unread`. A fast pattern then states every
occurrence as active. A smart pattern can use its group entries (§8.3).

An older object of class `Rectangular Pattern Object` can store each of these
fields 8 bytes earlier: the kind at `E` + 6, the counts at `E` + 18 and
`E` + 22, and the spacings at `E` + 26 and `E` + 34. The decoder uses this form
only when the word at `E` + 14 is not a pattern kind and the word at `E` + 6 is
`2`. This class name does not state the kind: a circular pattern uses it too.
The rectangular kind of the earlier form is not read. `feature.legacy-operands-assumed` applies.

The `CLSID_JPattern2d` object references its sketch geometry by
`u32` triples of `0x10`, `0x80000000` and an object identifier. A
rectangular pattern references four `CLSID_JLine2d` objects that run round
the rectangle from the first instance to the last. The first line runs from
the seed position along the first direction. The second line runs along the
second direction. The first count and spacing apply along the first
direction, and the second count and spacing along the second direction.
A second count of `1` with a second spacing of zero states one row: the
pattern has no second run, and a copy of it (§9.14) has the second index `0`.

A circular pattern references one `CLSID_JArc2d` object. Its centre is on
the pattern axis, which is normal to the profile plane. The first count is
the number of instances, and the angle between instances is the
`f64` at `E` + 34. The instances follow the seed counter-clockwise about
the profile normal `A` (§5.1). For a `JMSmartPatternFunction` circular pattern
(§8.3), the `CLSID_JArc2d` direction byte (§5.2) gives the
result-group order: `1` steps counter-clockwise so result group `r` (counted
from `0`) is instance `[r + 1]`, and `0` steps clockwise so, for a full-turn
pattern, result group `r` is instance `[count - (r + 1)]` in the
counter-clockwise frame convention. Skipped indices use the same conversion
for a full-turn clockwise arc. For a partial circular pattern (count above
`1` and `count` times the step more than `1e-4` rad from a full turn) whose
`CLSID_JArc2d` direction byte is `0`, the turning direction of the pattern
layout is not confirmed for `JMFastPatternFunction`, `JMBodyPatternFunction`,
or `JMSmartPatternFunction`. The decoder keeps counter-clockwise turns about
the profile normal `A` and charges `feature.pattern-sense-assumed` (DR-4539).

A `JMFastPatternFunction` or `JMBodyPatternFunction` carrier part names no
per-copy instance identifier or seed face in the face attributes, so faces
referencing that carrier link to `TopoName::Generated` for the group feature.
A `JMFastMirrorFunction` carrier part stores a variable-length seed list
after the end of its function name: header `0x80000010` at offset 88, `u32`
seed count at 92, mark `0x80000000` (or `0x10` when the count is zero) at 96,
then `count` entries at stride 20 starting 100 bytes after the
name end, with the `u32` seed identifier first in each entry and a 16-byte
type identifier following it. A `JMFastPatternFunction` carrier part stores
the same variable-length seed list 28 bytes later: header `0x80000010` at
offset 116, `u32` seed count at 120, mark `0x80000000` or `0x10` at 124, and
entries at stride 20 starting 128 bytes after the name end. For both carriers,
the decoder reads all listed seed identifiers in stored order in preference to
the wrapper seed slot. An empty or malformed carrier seed list, or a listed
seed that does not resolve to a readable feature listed before the group,
leaves the group unresolved with `feature.pattern-unread`. When a
`JMFastMirrorFunction` list holds exactly one seed and it resolves to a solid
or group feature, faces referencing the carrier link to `TopoName::Instance`
with index `[1]` over that seed; when the list is absent, empty, or names
several seeds, faces link to `TopoName::Generated` for the mirror feature
instead. Multi-seed `JMFastMirrorFunction` carriers and
`JMFastPatternFunction` carriers store no per-face seed or copy identifier on
the carrier, wrapper group, or face attributes.

All values are in profile coordinates, metres and radians.

### 8.2 Mirror features

A mirror is a `CLSID_JMGroup` entry of the navigator whose group object
stores:

| Offset | Field |
| ---: | --- |
| 92 | `u32` seed count `c` |
| 96 | `c` `u32` seed feature identifiers |
| 106 + 4·`c` | `u32` identifier of the copy list |
| 325 + 4·`c` | `u32` identifier of the mirror plane |

A fast-mirror group is a `JMGroupDummyFastPatternFunction` wrapper group
(§8.1) whose carrier part has function `JMFastMirrorFunction`, or a group
without that name storing its `JMFastMirrorFunction` part identifier at object
offset 106 and its seed feature identifier at offset 337. The part stores the
`ReferencePlaneObject` identifier 68 bytes after the end of its function name,
including its zero byte. When the carrier stores a seed list (§8.1), the
decoder reads all listed seeds in stored order in preference to the wrapper
slot; an empty or malformed carrier seed list leaves the group unresolved with
`feature.pattern-unread` instead of falling back to the wrapper slot. For a
wrapper group, the decoder reads the seeds and
plane directly with no loss. For a group without the wrapper name, the reader
assumes these operands state a mirror of the seeds and reports
`feature.mirror-layout-assumed`. An unread seed or plane slot leaves the group
unresolved. A wrapper group whose reference triples do not read leaves the
group unresolved instead of falling back to fixed offsets.

The copy list is a `CLSID_JMGroup` object that the navigator does not list. It
follows the result-group grammar of §8.3: the `u32` count `c` at offset 40,
the header words `[1, 1, 1]` at offset 44, `c` counted ASCII entry names
`OccFor<seed_id>\0` separated by `[1, 1]` words (ending with `[1, 1]` or `[1]`
as in §8.3), and a form-3 list of `c` unlisted `CLSID_JMPart` or
`CLSID_JMConstruction` objects. Each entry is the copy of the seed named by its
`OccFor<seed_id>\0` entry, matches the seed list in order and class, and for
`CLSID_JMPart` copies has the function of that seed. When the header,
entry names, or part count do not match, or the paired seed and copy functions
disagree, the copy-list face links are not inferred.

The seeds of each pattern and mirror form (§4.2, §8.1, §8.3) resolve by one
rule. A seed must name a listed feature, a folder, or a copy that an earlier
listed mirror or smart pattern made (§8.3). A folder stands for its members. A
copy stands for the group that made it, because the navigator lists no feature
for the copy. All copies of one mirror or smart pattern give one seed. When
only some copies of a group are seeds, the later feature stays unresolved. A
repeated seed counts once, at its first position. Any other seed outside
the feature list leaves the feature unresolved, and the loss names the class of
the seed. Links to several parts do not establish which part result the mirror
uses.

A mirror of a smart pattern names all active result parts as its seeds. The
smart group stands for these copies and excludes its original seeds.

A mirror can name the carrier part of an earlier listed fast pattern as a
seed. Its copy list pairs that carrier with a `JMFastPatternFunction` copy.
The copied carrier's seed list selects the reading:

- If every seed names a part in the mirror copy list, the mirror makes a mirror
  image of the pattern occurrences. The pattern and any other mirror seeds each
  occur once in the seed selection.
- If the mirror names only one fast pattern and the copied seed list equals the
  original seed list, the mirror makes a second pattern of the original seeds.
  Each linear run direction is reflected about the mirror plane. A circular
  pattern keeps its axis and reverses its angular pitch. Counts, spacing
  magnitudes, and skipped indices stay the same.

The second reading requires a mirror plane that contains the profile normal
within `1e-6`. A circular pattern also requires the axis origin on the plane
within `1e-3` mm. Other planes, other mixed seed selections, unread copy lists,
and unequal original seed lists leave the mirror unresolved with
`feature.pattern-unread`. A mirror-image reading of a circular fast pattern or
of a pattern whose profile normal is outside the plane reports
`feature.mirror-layout-assumed`. See DR-5495.

The mirror plane is a `ReferencePlaneObject`, the plane about which the seed
is mirrored. Its object stores three `f64` at offset 13, a point on the plane,
and three `f64` at offset 37, the unit plane normal. The point is in metres.
When the navigator lists the plane before the mirror group, the mirror states
that datum plane as its reference beside the stored point and normal.

A pattern or mirror whose seed identifier does not name a readable feature that
the navigator lists before the group stays unresolved and reports
`feature.pattern-unread`.

A reference plane stores a `Double Value Object` identifier at offset 438.
The referenced scalar is the construction selector.
Object identifiers at offsets 466, 494
and 522 select construction parents. Optional dimension or
`Double Value Object` parameter, side, and mode scalar slots lie at offsets
550, 578, and 606. A parent can be a reference plane or
a topology proxy. Those offsets apply when the slot header `(0x10, 0x80000000)`
lies at offset 430 (older releases). When the slot header lies at offset 433,
the selector is at offset 441, the three parent slots are at offsets 469, 497
and 525, the dimension or `Double Value Object` parameter is at offset 553,
and optional side and mode scalar slots lie at offsets 581 and 609.

A constructed reference plane stores the counted ASCII function name
`JMCreateReferencePlane` with its zero byte. The count includes the zero byte.
The function-name position can vary. The operand offsets below are relative
to the end of the name, including its zero byte. Each operand slot has a
`u32` identifier, with the typed single-object header (§6.1) eight bytes before
it. Identifier `0` states an empty operand.

| Offset after name | Field |
| ---: | --- |
| 40 | identifier of a `Double Value Object`, the construction type |
| 68 | first parent |
| 96 | second parent |
| 124 | edge or third point |
| 152 | distance or angle scalar, or curve-end scalar |
| 180 | identifier of a `Double Value Object`, the side |
| 208 | identifier of a `Double Value Object`, the edge sense |
| 264 | key point |

Type `11` states a plane parallel to its first parent, which is a reference
plane or a planar-face topology proxy (§7.6). Its normal is the stored normal
of the parent, or the outward normal of the face. With a distance scalar,
side `2` measures along that normal and side `1` measures against it. With
an empty distance slot and a vertex proxy in the key-point slot, the plane
contains that point. With both slots empty, it coincides with the parent.
A straight edge in slot +124 directs the x axis: edge sense `3` uses the
edge direction and `4` reverses it. A second parent in slot +96 supplies
an alternative direction: the first parent normal crossed with the second
parent normal. The decoder states it as the axis where the two parents meet.

Type `12` states an angled plane. With an empty edge slot, two reference
planes supply the axis at their intersection, directed by the first normal
crossed with the second. Side `2` and edge sense `3` turn the first normal
about this axis by the stored angle in the right-handed sense. With an edge
in slot +124 and an empty second-parent slot, the first parent is a planar
face that contains that straight edge. Side `2` puts the stored point on the
outward side of the face, and side `1` puts it on the inward side. The angle
is greater than zero and less than pi. The stored point and normal select
the rotation sense. Edge sense `3` or `4` directs the x axis as for type `11`.

Type `18` states a plane through three vertex proxies in slots +68, +96
and +124, with side `2`. The first point is the origin. The direction from
the first point to the second is the x axis. The normal is the unit vector
of (second minus first) crossed with (third minus first).

Type `13`, with the same profile in slots +68 and +124 and its reference
plane in slot +96, states a plane normal to the profile curve at an end.
The scalar in slot +152 is `14` or `15`. The stored origin selects the
endpoint when the scalar-to-end mapping is ambiguous. For a single stated
arc, the normal points away from the arc at that end. The construction uses
the sketch entity and a normalized parameter of `0` at the start or `1` at
the end. The endpoint assumption is reported with
`feature.plane-origin-assumed`.

The decoder states these parent relations when the calculated normal agrees
with the stored normal within `1e-6` and the stored point lies on the
calculated plane within `1e-4` mm. A directed x axis must also agree within
`1e-6`. Type `18` additionally requires its calculated origin to agree within
`1e-4` mm. A reference-plane parent must be a principal plane or an earlier
listed datum. A profile must be an earlier stated sketch with one arc.
Coincident points, collinear triples and parallel intersection planes do
not define the required construction. Unread operands, unsupported controls,
and disagreement with the stored frame keep the stored placement and report
`feature.plane-construction-assumed`, with the reason. Readable native values
remain in native options. An object without one readable function name uses
the fixed slot offsets below. A parallel offset from a reference plane uses the distance tolerance
and normal-flip rule below for both operand layouts. It does not require a
typed key-point slot; a key point that is present excludes it. Unread construction
slots keep the stored frame. For types `11` and `12`, the origin within the
plane and any undirected x axis use the stored frame. For type `13`, the x
axis uses its stored direction. These assumptions report
`feature.plane-origin-assumed`. Type `18` states the full frame.

A reference plane also stores a unit local X-axis vector as three `f64` at
offset 61, and a five-point closed coplanar orthogonal display rectangle at
offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). The decoder
uses the stored X-axis when it is finite, unit length, and orthogonal to the
normal within `1e-6`, and records the display width and height in millimetres
as `solidedge:plane-width` and `solidedge:plane-height` in `source_settings`.

In both layouts, selector `11` with a first parent, no second parent,
no third parent, a finite offset parameter, and side `1` or `2` records
`parallel-offset` in `solidedge:plane-construction-method`; selector `12` with
a first parent, no third parent, and a finite angle parameter (modulo
half-turn) records `angle`. The parameter, side, and mode scalars stay in
`solidedge:plane-construction-value`, `solidedge:plane-construction-side`, and
`solidedge:plane-construction-option`. For selector `11`, when the first parent
is an unlisted principal coordinate plane or an earlier listed
`ReferencePlaneObject` datum feature, the child normal is parallel to the
parent normal within `1e-6`, and the signed distance from the parent plane
along the parent normal equals `+value` (side `2`) or `-value` (side `1`)
within `1e-3` mm, the decoder emits a typed `Relation::Offset` construction
input (adding `PostStep::Flip` when the stored child normal opposes the
neutral reference normal) and omits `feature.plane-construction-assumed`.

A listed `CLSID_JMCoordinateSystem` object stores the counted ASCII name
`JMCoordinateSystemAssocFunction\0` at offset 204 (ending at 236). Relative to
that name end, typed single-object slots (header `(0x10, 0x80000000)` at
offset `-8`) place target identifiers at +68, +96, and +124 for the world
Euler rotation angles (`Rz(az) * Ry(ay) * Rx(ax)`), at +152, +180, and +208
for the world origin coordinates in metres, at +236 for the mode scalar, and at
+516 for the parent object. At
offset 1727 the object stores a 13-`f64` world transform: nine row-major
direction cosines (rows for the X, Y, and Z axes), three origin coordinates in
metres at offset 1799, and `1.0` at offset 1823. The decoder emits
`DatumElement::Frame` in millimetres when the rotation is right-handed
orthonormal within `1e-6` and the trailing word equals `1.0`. It retains the
parent, scalars, and mode in native options and charges
`feature.csys-construction-assumed` (DR-4528). An absent or invalid transform
keeps the feature native with `feature.csys-unread`.

A navigator entry of this class has a stored placement when the point is
finite and the normal has unit length within `1e-6`. The construction method,
parent identifiers, parameter value, side and option stay in native options.
When no parent construction reads, `feature.plane-construction-assumed` states
that the datum uses this stored placement and gives the refusal reason.
A missing point or normal, a non-finite point, or a normal outside this tolerance leaves the entry native with `feature.plane-unread`;
the diagnostic names the unread slot. A missing construction slot header at
offset 433 or 430, a selector or parent slot that lies outside the object, or
a selector object with no finite value keeps the datum and adds
`feature.plane-unread` that names each unread slot. Mirrors use the same
placement reader.

### 8.3 Results of a group

A mirror group (§8.2) stores its function name in its own object. With `c`
seeds, it stores after them:

| Offset | Field |
| ---: | --- |
| 232 + 4·`c` | `u32` `21`, the byte count of the function name with its zero byte |
| 236 + 4·`c` | the function name `JMMirrorCopyFunction` |

A fast-pattern group (§8.1) and a fast-mirror group (§8.2) do not store this name.
They store other fields at these offsets and at offset 92, so the decoder reads
no copy list from them.

The copy list of a mirror (§8.2) is not in a navigator section. Each copy is
a result of the mirror. Its predecessor slot (§4.2) names the last seed or
another result. The next listed feature names the last result as its
predecessor. The results are not feature-tree items.

A smart pattern group is a `CLSID_JMGroup` entry of the navigator. It stores the
counted function name `JMSmartPatternFunction` in its own object, and it names
no carrier part. It stores two counts and one entry for each occurrence,
the seed included:

| Offset | Field |
| ---: | --- |
| 40 | `u32` first count |
| 44 | `u32` second count, `1` for a circular pattern |
| 48 | occurrence entries, first count times second count |

An occurrence entry has these fields:

| Entry offset | Field |
| ---: | --- |
| 0 | `u32` made state: `1` for a copy, `0` for the seed or a suppressed occurrence |
| 4 | `u32` `1` |
| 8 | `u32` name byte count, with its zero byte |
| 12 | ASCII occurrence name and one zero byte |

The second index changes first. The first entry is the seed and stores made
state `0`. Each later entry with made state `0` is suppressed. The product of
the counts is at least two. With `P` the offset after the last name:

| Offset | Field |
| ---: | --- |
| `P` | `u32` `0` |
| `P` + 4 | `u32` seed count `m` (`m >= 1`) |
| `P` + 8 | `m` `u32` seed identifiers |
| `P` + 8 + 4·`m` | `u32` `1` |
| `P` + 12 + 4·`m` | result list |

The result list has the grammar of form 3 in §9.1: the form byte `3`, the `u32`
count of active non-seed occurrences, the bitmap bytes, then the entries. Each
entry names one `CLSID_JMGroup` object that the navigator does not list. That result group
lists the `m` parts of one copy occurrence:

| Offset | Field |
| ---: | --- |
| 40 | `u32` entry count `m` |
| 44 | three `u32` header words: `1`, `1`, `1` |
| 56 | `m` counted ASCII name entries |

Each name entry before the last is followed by two `u32` words equal to `1`,
and the last entry is followed by one `u32` word equal to `1`. A form-3 part
list of `m` `CLSID_JMPart` identifiers follows immediately.

Relative to the end of `JMSmartPatternFunction` including its zero byte, the
group stores its pattern driver identifier 68 bytes after the name end:

| Bytes after the name | Field |
| ---: | --- |
| 68 | `u32` identifier of the pattern driver (`CLSID_JProfile` or `CLSID_JMPattern3dCurve`) |

When the driver is a `CLSID_JProfile` holding a single `CLSID_JPattern2d`, the
decoder reads the layout as in §8.1, verifies that the layout instance count
equals the product of the group counts, and resolves the `m` seed identifiers
as in §8.2.

When the driver is a `CLSID_JMPattern3dCurve` carrying the counted function
name `JMPattern3dCurveAssocFunc`, the object stores a `u32` instance count `n`
at offset 36, a first station at offset 50 (three `f64` point coordinates in
metres and three `f64` unit tangent components), and `n - 1` subsequent
58-byte stations starting at offset 98 (`u16` tag `0x0022`, `f64` cumulative
arc length in metres, three `f64` point coordinates, and three `f64` unit
tangent components). Relative to the end of `JMPattern3dCurveAssocFunc`
including its zero byte, reference triples `(0x10, 0x80000000, id)` store the
drive-curve `CLSID_JMTopologyProxy` at +116, the `Double Value Object` count
at +228, and the `Double Value Object` arc-length pitch in metres at +256.
When `n >= 2`, the group counts equal `[n, 1]`, the scalar count agrees with
`n`, the pitch is finite and positive, every subsequent station matches
`k * pitch` with a unit tangent, and the drive-curve proxy yields at least one
readable edge (§7.6), the decoder emits `PatternLayout::Path` with
`Spacing::Pitch` and `orientation` unstated, preserves skipped occurrences
from the group table, assigns copy-indexed instance links to result groups, and
charges `feature.pattern-curve-assumed` for the unconfirmed orientation mode,
anchor point, and secondary curve slots. When any check fails, the group stays
unresolved with `feature.pattern-unread`. See DR-4525.

The group can store the fast-pattern seed list (§8.1) after its function name.
When present, this list holds the same distinct seeds as the earlier list,
though its stored order can differ; the earlier group-entry list matches the
result-group order. For an empty, malformed, or different seed set, the decoder
assumes the earlier list and charges `feature.pattern-seeds-assumed`. The decoder takes
suppression from the pattern-2d occurrence table. When that table does not read,
it uses the group entries when both run counts agree. A different distribution
of the same total count keeps the layout and reports
`feature.pattern-occurrences-unread`. When both read and differ, the table
prevails and the decoder charges `feature.pattern-occurrences-unread`. An unread result list
keeps the layout, gives no result-part ownership or instance links, and charges
`feature.pattern-occurrences-unread`. Result parts keep the feature order of §4.2 and are not separate feature-tree items.

A listed `CLSID_JMGroup` storing the counted function name
`JMUserDefinedPatternFunction` with the same `m`-entry header (`u32` count `m`
at offset 40, three `u32` words `1`, `1`, `1` at offset 44, `m` name entries
starting at offset 56, then a form-3 list of `m` `JMHoleFunction` parts) is a
multi-hole group. When all `m` child parts are distinct, unlisted, and reachable
along the predecessor chain (§4.2), the decoder expands the group into a folder
over those `m` child hole features (each reading as a `JMHoleFunction` per §7.2);
if the group is suppressed, each child inherits suppression. Otherwise the group
stays unresolved with `feature.pattern-unread`, and its unchained children are
charged under `feature.unlisted`.

Each listed result part of a mirror copy list or a smart pattern result group
follows a listed feature, a wrapper group carrier, or another result part in
the predecessor chain (§4.2). A result part of one mirror or smart pattern can
follow the last result part of an earlier mirror or smart pattern. The decoder
resolves the chain across all listed groups to a fixed point. For a smart
pattern, all listed parts must reach the chain before the decoder excludes the
group's parts and result groups from `feature.unlisted`.

## 9. Assembly occurrences

### 9.1 Occurrence list

The cluster-0 object of class `References Collection Object` lists the
occurrences of an assembly document. The `u32` at object offset 16 is the
occurrence count `n`. Each entry holds the `u32` identifier of a
`CLSID_JAsmReference` or `JAsmReference` object, and can hold the name of that
occurrence. The `u8` at object offset 15 is the form, which selects the entry
grammar:

- Form 3 stores `ceil(n / 8)` bitmap bytes at offset 20, then the entries. Bit
  `i mod 8` of bitmap byte `i / 8` belongs to entry `i`. An entry is the
  identifier. Where the bit is clear, a `u8` count byte and the name follow.
  The count byte is four times the byte count of the name with its terminal
  zero byte; `0` states no name. Where the bit is set, the entry stores no
  count byte and no name.
- Form 1 stores the entries at offset 20. An entry is a `u32` byte count, the
  name in that number of bytes with its terminal zero byte, then the
  identifier. A count of `0` states no name.
- Form 2 is an empty list. It stores no occurrence count: the bytes at offset
  16 are not part of the list.

The decoder reads another form as form 3 and charges
`assembly.collection-form-assumed`. A count byte with bit `0x1` or `0x2` set
does not read. The order of the entries is the order of the occurrences. A name
that is not ASCII is not transferred and charges
`assembly.occurrence-name-unread`. An occurrence object that two entries list is
one occurrence with the name of the first entry. The second entry charges
`assembly.occurrence-unread`.

If the count exceeds the entries that read or any identifier does not
resolve to a reference-class object, the occurrence list consists of every
reference-class object in object-table order. The decoder charges
`assembly.occurrence-order-assumed` for this reading. An object that an entry
names keeps the name of that entry. Per-identifier losses apply when the
collection supplies the occurrence list.

### 9.2 Occurrence object

A `CLSID_JAsmReference` or `JAsmReference` object stores:

| Offset | Field |
| ---: | --- |
| 14 | `u8` pattern role: `0x20` for the seed of an assembly pattern, `0x40` for a copy of one, `0` otherwise |
| 16 | `u32` state word: `2` for a grounded occurrence, `1` or `4` for an occurrence that is not grounded |
| 113 | `u32` identifier of the `CLSID_JSite` or `JSite` object of the referenced document |
| 125 | nine `f64`: the rotation `R`, row-major |
| 197 | three `f64`: the translation `t`, in metres |
| 221 | `f64` `1` |

Two earlier tails hold the same fields. The middle tail starts at offset 109.
Its site identifier, rotation, translation, and unit value are at offsets
109, 121, 193, and 217.
The earlier tail starts at offset 101. Its site identifier, rotation,
translation, and unit value are at offsets 101, 113, 185, and 209.
The state word stays at offset 16. Read the tail at offset 113 first.
If its identifier does not name a site-class object, read the middle tail and
then the earlier tail.
Accept one of these two tails only if its identifier names a site-class object,
its values are finite, its rotation is orthonormal with determinant +1,
and its unit value is 1. This selection charges
`assembly.reference-tail-shifted`.

Row `i` of `R` is the direction of the referenced document's axis `i` in the
assembly. A point `p` of the referenced document, as a row vector, is at
`p` `R` + `t` in the assembly. Occurrences of one document name one
`CLSID_JSite` object.

An occurrence object that does not read is left out. The root definition and its
design scope then state `unstated: members`. An occurrence whose state word is
unknown, and that no ground relation grounds, marks only the scope.

### 9.3 Referenced document

A `CLSID_JSite` object with identifier `N` has its link data in the stream
`JSite<N>/\x01Ole`, where `<N>` is `N` in decimal. The stream has a 12-byte
header, then a file moniker at offset 12:

| Offset | Field |
| ---: | --- |
| 0 | the file moniker CLSID `{00000303-0000-0000-C000-000000000046}` |
| 16 | `u16` up-level count, `0` |
| 18 | `u32` byte count `n` |
| 22 | `n` bytes of ASCII drive-absolute path, ending with one zero byte |
| 22 + `n` | `u16` `0xFFFF` |
| 24 + `n` | `u16` `0xDEAD` |

The ANSI path is the short (8.3) form of the path where a component of the
long path exceeds eight characters. A Unicode extension follows the word
`0xDEAD`:

| Offset | Field |
| ---: | --- |
| 0 | 20 reserved bytes |
| 20 | `u32` size `s` of the remaining extension, `0` when the moniker stores no Unicode path |
| 24 | `u32` byte count `m` of the Unicode path; `s` is `m` + 6 |
| 28 | `u16` key value |
| 30 | `m` bytes of UTF-16LE path |

The offsets count from the first byte after `0xDEAD`. The Unicode path is the
long form of the ANSI path. Its last character may be a zero code unit. A
reader states the Unicode path when the extension is present and the ANSI path
otherwise.

A second file moniker of the same layout follows in the stream. Its up-level
count is at least `1` and its path is relative to the folder of the assembly
document. It carries the Unicode extension by the same rule. For a UNC path, the `u16` word after the ANSI path holds a byte offset smaller
than the ANSI path byte count instead of `0xFFFF`. The ANSI path can carry
non-ASCII code-page bytes; when a valid UTF-16LE Unicode extension follows
`0xDEAD`, a reader uses the Unicode path. When a `0xDEAD` extension is
truncated before its size word completes, or its size word is nonzero and the
extension does not parse as a valid UTF-16LE path, a reader keeps a valid ASCII
ANSI path with its end directly after the end word and charges
`assembly.reference-unread` noting that the path may be the short form. Callers that continue reading fixed fields
after the moniker in `Attachments` reject such a fallback because its end stops
at `0xDEAD`. A non-ASCII ANSI path without a valid Unicode extension is still
refused.

An assembly document also stores a root stream `Attachments`. Its header
starts with the 16-byte identifier `b09dd8deb645ce11b3070800363a1e02`, a `u32`
version (`5` up to release 220, `7` from release 221), and four `u32` counts:
the site record count, the direct occurrence count, the total referenced
document count, and the total occurrence count. When the site record count is
`0`, the stream is 72 bytes long for version `5` and 76 bytes long for version
`7`. When the site record count is nonzero, the header is 48 bytes long and
precedes one record per site. Each site record stores:

- an absolute file moniker and a `u32` `1`
- a relative file moniker
- three `u32` words: the occurrence count for the site, `8`, and the site
  object identifier
- a `u32` flags word
- sixteen `f64` values: a 4×4 row-major homogeneous placement matrix matching
  the site's occurrence convention (`p` `R` + `t`, translation in metres in
  row 3, `1` in the last entry)
- six `f64` values: the axis-aligned bounding box (`min`, then `max`) in
  metres
- a `u32` outer length, a `u32` byte length, and the UTF-16LE occurrence name
- a `u32` `2`, a `u32` byte length, and the UTF-16LE text `References`,
  followed by per-occurrence reference data

When the Unicode extension size word is `0`, the extension ends immediately
after that size word. A reader can take a site's document path from
`Attachments` when the site's `JSite<N>/\x01Ole` stream is absent or
unreadable. The decoder does this for each site object that an assembly, a
drawing view or a part copy names.

A site states one external product definition. Where its link does not read,
the definition has no path and states `unstated: members`.

### 9.4 Occurrence structure list

The stream `Preview/Structure/IOT` lists the occurrences that take part in
the assembly. A 20-byte header holds a `u32` item count `n` at offset 16. `n`
items follow and end at the stream end. An item is an entry or a node. An
occurrence of a subassembly is a node. An item starts with a 12-byte head:

| Offset | Field |
| ---: | --- |
| 0 | `u32` flags |
| 4 | `u32` detail |
| 8 | `u32` identifier of the `CLSID_JAsmReference` object (§9.2) |

These flags are settled:

| Flag | Meaning |
| ---: | --- |
| `0x80000000` | the item is a node; clear for an entry |
| `0x00000002` | the occurrence is hidden |
| `0x00008000` | on an entry, a placement block is present |
| `0x00080000` | on an entry, one more `u32` is present |

The other flags do not change the length of an item. After the head, an entry
stores these fields in this order, each only on its condition:

1. two `u32` where detail bit `0x400000` is set;
2. one `u32` where flag `0x00080000` is set;
3. a placement block where flag `0x00008000` is set;
4. a property list where detail bit `0x10000` is set.

A structure placement block has 160 bytes: two `u32` of value `1`, five `u32`,
sixteen `f64` and one `u32`. It states no visibility. A block with other first
words does not read.

A property list is a `u32` count `p` and `p` pairs of two `u32`.
The second value of a pair is `0`.

After the head, a node stores the property list on the same condition and a
`u32` member count `m`. `m` items follow, each an entry or a node. The members
state objects of the referenced document.

An occurrence that the references collection (§9.1) lists and the stream
does not list among its `n` items is suppressed. Its `CLSID_JAsmReference`
object and the references collection are the same as for an active
occurrence. A hidden occurrence keeps its item.

### 9.5 Relation list

The cluster-0 object of class `Constraints Collection Object` lists the
relations of an assembly document. The `u32` at object offset 16 is the
relation count `n`. The collection form byte selects the entry grammar.
Form 2 is an empty list without a relation count, as in §9.1.
Form 3 has the entries of form 3 of the occurrence list (§9.1), with a relation
identifier in the place of the occurrence identifier. An entry that states no
name is five bytes long: the identifier and a zero count byte. The decoder
charges `assembly.relation-unread` when fewer than `n` entries read. Form 1 uses
a four-byte control after the count and eight-byte entries.
Each eight-byte entry stores a relation identifier and an entry control word.
The control word takes values 0 and 1. The decoder reads a list with another
form byte as form 3 and charges `assembly.old-list-assumed`.
The old collection header stores a marker, a self reference, a document reference,
a tag, a type word, and the form byte. See the old collection layout table.
A `JAsmRefPlane` pick identifies an assembly reference plane. In a planar,
axial, tangent or gear relation, a zero occurrence reference with this pick
selects the assembly frame. The decoder retains the
pick identifier. An unreadable plane frame charges
`assembly.ref-plane-pick-assumed`.

Every relation object of the document has an entry. The class of a relation
object selects its layout:

| Class | Relation | Section |
| --- | --- | --- |
| `CLSID_JAsmGroundConstraint` or `JAsmGroundConstraint` | ground | 9.6 |
| `CLSID_JAsmPlanarConstraint` or `JAsmPlanarConstraint` | planar | 9.7 |
| `CLSID_JAsmAxialConstraint` or `JAsmAxialConstraint` | axial | 9.7 |
| `CLSID_JAsmTangentConstraint` or `JAsmTangentConstraint` | tangent | 9.7 |
| `CLSID_JAsmAngularConstraint` or `JAsmAngularConstraint` | angular | 9.8 |
| `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` | point connect | 9.9 |
| `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` | gear | 9.10 |

The rigid set, coordinate-system and centre-plane relation classes,
`JMembassy` and `JDoubleValue` are read with or without the `CLSID_` prefix.

### 9.6 Ground relation

An object of class `CLSID_JAsmGroundConstraint` or `JAsmGroundConstraint` stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the grounded `CLSID_JAsmReference` object (§9.2) |
| 12 | nine `f64`: the rotation of the occurrence, row-major |
| 84 | three `f64`: the translation of the occurrence, in metres |
| 108 | `f64` `1` |

The values at offsets 12, 84 and 108 equal the placement words of the
grounded occurrence (§9.2). An occurrence has a ground relation if and only
if its state word is `2`, except for an occurrence created by a decoded
`CLSID_JAssemblyCopyFeature` mirror (§9.16), which stores state word `2`
without a separate `CLSID_JAsmGroundConstraint` while it remains locked to
its mirror feature. An assembly can ground several occurrences.

A ground relation is the grounding of its occurrence and no joint. Where the
relation and the state word disagree for an occurrence not created by a decoded
assembly mirror, the state word holds and the decode adds
`assembly.ground-disagrees`. An occurrence whose state word is none of `1`, `2`
and `4` is grounded where it has a ground relation, and an occurrence whose
placement words do not read takes the placement of its ground relation.

### 9.7 Placement relations

A planar, axial or tangent relation object starts with four `u32` values:

| Offset | Field |
| ---: | --- |
| 8 | identifier of the first operand `CLSID_JAsmReference` object (§9.2) |
| 12 | identifier of the second operand `CLSID_JAsmReference` object |
| 16 | identifier of the `CLSID_JMembassy` pick object of the first operand |
| 20 | identifier of the `CLSID_JMembassy` pick object of the second operand |

A short planar relation has length 40. A short axial relation has length 32 or 52.
These forms use the four operand and pick slots above. The decoder assumes
this shared prefix and keeps the remaining control bytes in `unread_controls`.

A pick object selects the entity of the referenced document that the
relation constrains on its operand.

A plane pick uses the `CLSID_JMembassy` form with `u16` marker
`0x280C` at offset 8 and byte `14` at offset 22. Its plane prefix
is 71 bytes long. All multi-byte fields are little-endian.

| Offset | Field |
| ---: | --- |
| 8 | `u16` pick marker `0x280C` |
| 22 | byte `14` |
| 23 | three `f64` coordinates of a point on the plane, in metres |
| 47 | three `f64` components of the outward unit normal |

The point and normal use the local coordinates of the referenced document.
The occurrence placement transforms them into assembly coordinates. Each
operand has its own plane pick. A change of the selected face changes that
operand's point and normal. A change of occurrence placement preserves
these local fields.

An axis pick is a `CLSID_JMembassy` object with `u16` marker `0x280C` at
offset 8 and byte `3` or `23` at offset 22. It is at least 71 bytes long and
stores three `f64` coordinates of a point on the axis at offset 23, in metres,
and three `f64` components of the unit axis direction at offset 47. The point
and direction use the local coordinates of the referenced document. The sign
of the stored direction does not state whether the two placed axes of a
relation are aligned or opposed.

A `JAsmRefPlane` pick starts with this prefix:

| Offset | Field |
| ---: | --- |
| 8 | Reference-plane control word. |
| 12 | UTF-16LE code-unit count of the plane name. |

Both fields are `u32`. The name follows at offset 16 and has no NUL
terminator. Its count must be at most 256 code units and fit within the
object. The frame starts immediately after the counted name:

| Offset | Field |
| ---: | --- |
| 0 | Plane geometry header. |
| 8 | Point on the plane, in metres. |
| 32 | Unit plane normal. |
| 56 | Orthogonal unit local X-axis. |

These offsets are relative to the frame. The header is the eight bytes
`01 19 00 07 00 00 00 0E`. Each vector has three `f64` components. Both axes
must be unit vectors and perpendicular within `1e-4`. The control words
`0x4101`, `0x4001` and `0x4000` use this structure and add no loss. The meaning
of their differing bits is not settled. The decoder selects the structure by
the count, header and axes. Assumption: another control word with the complete
structure uses the same plane fields. This reading charges
`assembly.ref-plane-word-assumed`. A pick whose plane structure does not read
charges `assembly.ref-plane-pick-assumed`.

When the occurrence reference is zero, the plane lies in the assembly frame.
Principal planes resolve to `PickTarget::Principal`, with `PostStep::Flip`
when the stored normal opposes the neutral principal normal.

A 52-byte planar relation can select an assembly line on either operand.
That operand has occurrence reference `0` and a `CLSID_JMTopologyProxy` pick.
The proxy stores the straight edge geometry of §7.6: kind byte `3`, a start
point, a unit direction, zero and a length, in metres. The geometry class
identifier locates the record. The coordinates use the assembly frame. The
native operand retains its reference, pick identifier and readable line start,
direction and length; native lengths are in millimetres. An unreadable line
keeps the operand reference and pick identifier.

For this plane-on-line form, an active relation with fixed zero offset emits
a `Coincident` joint when the placed plane normal is perpendicular to the line
direction and the signed distance from the line start to the placed plane
equals the stored offset. The absolute normal-direction dot product must be
at most `1.414178206592083e-2`. The distance tolerance is `1e-3` mm and the
zero-offset tolerance is `1e-6` mm. The connectors are a plane in its occurrence
context and an axis in the assembly frame with a native pick. Connector order
is operand order. The joint has no alignment sense. A nonzero offset, free
offset, suppressed relation, unreadable pick, other geometry kind or failed
proof keeps the native relation and charges `assembly.relation-not-typed`.
The sign of a nonzero offset in this form is not settled.

For an active planar relation where at least one operand is a placed
occurrence and any zero-reference operand carries a readable `JAsmRefPlane`,
and the transformed planes are parallel with normal sense matching flag bit
`0x2`: when free-offset flag bit `0x4` is set, the decoder emits a `Parallel`
joint with `Alignment::Opposed` or `Alignment::Aligned`; when bit `0x4` is
clear and their signed distance `(p2 - p1) · n1` along the first plane's
normal equals the stored offset, the decoder emits a `Coincident` joint with
`Alignment::Opposed` or `Alignment::Aligned` and `offset` set when the offset
is non-zero. For an active 56-byte or 64-byte axial relation
between two placed occurrences, the transformed axes are parallel: a zero
offset with collinear axes emits a `Concentric` joint without an alignment
sense, and a positive parallel-axis offset matching the perpendicular distance
between the placed axes emits a `Distance` joint. Each typed joint retains its
native `assembly_relations` record. The relation list states no history, so the
joints are the members of one unordered group. Each joint states that it is not
suppressed.

An object of class `CLSID_JAsmPlanarConstraint` or `JAsmPlanarConstraint` is 52 bytes long and continues:

| Offset | Field |
| ---: | --- |
| 32 | `f64` offset between the two planes, in metres |
| 40 | `u32` relation state |
| 44 | `u32` flags: bit `0x2` is set when the plane normals oppose and clear when they point the same way |
| 48 | `u32` identifier of the `CLSID_JDim` object of the offset |

An object of class `CLSID_JAsmAxialConstraint` or `JAsmAxialConstraint` is 64 bytes long and continues:

| Offset | Field |
| ---: | --- |
| 32 | `u32` relation state |
| 36 | `u32` flags |
| 40 | `f64` parallel-axis offset, in metres |
| 52 | `u32` `1` |

A compact form of `CLSID_JAsmAxialConstraint` or `JAsmAxialConstraint` is 56 bytes long.
It has the same fields through offset 52 and ends after the `u32` at offset 52.
The word at offset 52 takes the values `0`, `1` and `3`.

An object of class `CLSID_JAsmTangentConstraint` or `JAsmTangentConstraint` is 60 bytes long and continues:

| Offset | Field |
| ---: | --- |
| 24 | `f64` offset between the tangent surfaces, in metres |
| 32 | `u32` relation state |
| 36 | `u32` flags |
| 40 | `u32` identifier of the `CLSID_JDim` object of the relation |
| 52 | `u32` `4` |

A cylinder pick is a `CLSID_JMembassy` object with `u16` marker `0x280C` at
offset 8 and byte `23` at offset 22 that is at least 95 bytes long; in addition
to the axis point (offset 23) and unit axis direction (offset 47), offset 71
stores a perpendicular radius vector in metres whose norm is the cylinder
radius. For an active zero-offset tangent relation between two placed
occurrences with cylinder picks whose transformed axes are parallel, a
perpendicular axis distance matching `r1 + r2` emits a `Tangent` joint with
`TangentContact::Outside`, and a distance matching `|r1 - r2|` (for unequal
radii) emits `TangentContact::Inside`; each connector is a native entity pick
carrying the cylinder surface witness. Non-zero-offset tangent relations remain
native records because `JointKind::Tangent` carries no offset field.

The relation state is `1` for an active relation and `0x80000200` for a
suppressed relation. A suppressed relation remains in the relation list.
The planar flag bit `0x4` states a free offset when set and a fixed offset
when clear. The axial flag bit `0x8` locks rotation when set. The tangent
flag bit `0x40` selects the positive half-space when set and the negative
half-space when clear.

The bytes of these objects that no table states are zero.

### 9.8 Angular relation

An object of class `CLSID_JAsmAngularConstraint` or `JAsmAngularConstraint`
stores an angular relation. The repeated-reference form is 54 bytes long.
It starts with two
operand groups of 13 bytes, at offsets 8 and 21. A group is the `u32`
identifier of an operand `CLSID_JAsmReference` object, the `u32` identifier of
its `CLSID_JMembassy` pick object, a direction byte, and the operand identifier
again. The direction byte is `2` for the original direction and `3` for
the reversed direction. The groups are followed by:

| Offset | Field |
| ---: | --- |
| 34 | `f64` angle between the two picked entities, in radians |
| 42 | `u32` relation state |
| 46 | `u32` flags |
| 50 | `u32` identifier of the `CLSID_JDim` object of the angle |

The three-pick form is 50 or 54 bytes long. It stores:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the first operand `CLSID_JAsmReference` object |
| 12 | `u32` identifier of the first operand pick |
| 16 | `u8` first control byte; value `2`, meaning unsettled |
| 17 | `u32` word with value `0` |
| 21 | `u32` identifier of the second operand `CLSID_JAsmReference` object |
| 25 | `u32` identifier of the second operand pick |
| 29 | `u8` second control byte; value `0x12`, meaning unsettled |
| 30 | `u32` third pick identifier; role unsettled |
| 34 | `f64` angle between the two picked entities, in radians |
| 42 | `u32` relation state |
| 46 | `u32` flags |
| 50 | `u32` identifier of the `CLSID_JDim` object of the angle; 54-byte form only |

Select the repeated-reference form when both operand groups repeat their
occurrence identifiers and each direction byte is `2` or `3`. This reading
has priority when both forms fit. Otherwise, read the three-pick form.
Each form must have one of its stated lengths.

Assumption: the third pick supplies the reference about or against which
the angle is measured. Its exact role and the meanings of the two control
bytes are unsettled. The native `assembly_relations` record keeps bytes
16 through 33 in `unread_controls`, including the third pick and both
control bytes. It keeps each operand reference and pick identifier, the
angle, the state, the flags and the dimension identifier where stored.
It leaves operand direction unstated in this form and adds
`assembly.angular-third-pick-assumed`. See DR-5861 in the open items.

An operand pick that does not read adds `assembly.relation-unread` and
keeps the relation and the pick identifier in either form. An unknown
state value also adds `assembly.relation-unread` and leaves suppression
unstated. In the three-pick form, a nonzero word at offset 17 or a control
byte with another value adds `assembly.relation-unread` and keeps the
relation. Angular relations stay native and add the aggregate note
`assembly.relation-not-typed`; their constraints have no typed projection.

The relation state has the same values as in §9.7. Angular flag bits
`0x100` and `0x200` select the positive measure-to and measure-from sides,
respectively, when set. Each bit selects the negative side when clear.
Bit `0x400` selects counterclockwise measurement when set and clockwise
measurement when clear.

### 9.9 Point connect relation

An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. Two operand groups
start at offsets 8 and 17. Each group holds a `u32` occurrence identifier,
a `u32` pick identifier and one key-point selector byte. The selector belongs
to the operand; a change of target geometry can retain its value. Point,
plane and axis targets use this class. The `u32` at offset 26 holds the
relation state of §9.7. The `u32` at offset 30 holds flags.
A shorter form is 34 bytes long. It holds the same fields at the same offsets
and ends after the flags. Its state word can also hold `0x80000002`. The
meaning of this value is not stated.
A change of only the key point of the first operand, from the start point
to the end point of an edge, changes only the selector byte at offset 16.

A range limit on a point relation changes byte 33, the high byte of the
flags. The limit values are in a `CLSID_JDim` object of the same cluster, not
in the relation object. Two saves of the same relation with a range limit can
differ in byte 57.

| Change | Changed bytes |
| --- | --- |
| Range on | byte 33 of the relation object; one `CLSID_JDim` object grows from 466 to 486 bytes, and in its first 466 bytes, bytes 105, 412, 414 and 426 through 434 change; bytes 49 through 64 of one `CLSID_JMembassy` object |
| One range limit only | bytes 426 through 432 of the 486-byte `CLSID_JDim` object; no byte of the relation object |

The bit of byte 33 and the encoding of the limit are not stated.

### 9.10 Gear relation

An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. Its occurrence and pick
identifiers use the four-word layout of §9.7. The `u32` values at offsets 24
and 28 identify the first and second ratio value objects. Each value object
has class `CLSID_JDoubleValue` and stores its dimensionless `f64` value at
offset 8. The `u32` at offset 32 is `1`; the `u32` at offset 36 holds flags.
The byte at offset 40 holds the gear mode. The rotary/rotary, rotary/linear
and linear/linear modes store three different values in it.

| Change | Changed bytes |
| --- | --- |
| Sense only | the byte at offset 36, the low byte of the flags |
| One ratio only | bytes of the `f64` of one ratio value object; no byte of the gear relation object |
| Mode only | the byte at offset 40 of the gear relation object |

Each row holds for each of the three modes. The values of the mode byte and
the flag bit of the sense are not stated.

### 9.11 Rigid set, coordinate-system and centre-plane operands

A `CLSID_SEAssemblyRigidSetConstraint` object is 28 bytes long.
The `u32` at offset 8 holds the relation state.
Its two `u32` occurrence references are at offsets 20 and 24.

A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long.
It holds three groups of two occurrence references and two pick identifiers.
The groups start at offsets 8, 60 and 124. In each group, the two
`u32` occurrence references precede the two `u32` pick identifiers.
Two reference slots can name the same occurrence. The `u32` at offset 24
holds the relation state.

A change of only the suppression state changes bytes 0, 1 and 3 of the
relation state word of a rigid set or a coordinate-system relation, and no
other byte of the relation object. These are the bytes in which the
§9.7 values `1` and `0x80000200` differ.

A replacement of one coordinate-system pick with a coincident coordinate
system changes no byte of the coordinate-system relation object. It
changes three `CLSID_JMembassy` objects of 73, 80 and 232 bytes, at the
same offsets for each of two replaced picks, and `CLSID_JAuspice` bytes.

A `CLSID_SECenterPlaneConstraint` object is 52 bytes long.
Four `u32` occurrence references start at offset 8. Four `u32` pick
identifiers start at offset 24. Repeated references occupy separate slots.
Occurrence references name `CLSID_JAsmReference` objects. Pick identifiers
name `CLSID_JMembassy` objects.
The `u32` at offset 40 holds the relation state. A change of only the
suppression state changes bytes 0, 1 and 3 of this word.

### 9.12 Occurrence visibility

The stream `IOT/Default` of an assembly states display states of occurrences.
The stream is a `u32` form word and one root node. The members of the root node
are the records of this document. A record is an entry or a node, and a node is
the record of a subassembly occurrence. The members of a nested node are
objects of the referenced document.

A form 2 record starts with this head:

| Offset | Field |
| ---: | --- |
| 0 | `u32` flags |
| 4 | `u32` `0` |
| 8 | `u32` object identifier |

A form 1 record has an 8-byte head: the `u32` flags and the `u32` object
identifier. The object identifier of the root node is `0`; the identifier of
each other member of the root node is a `CLSID_JAsmReference` or
`JAsmReference` object (§9.2). These flags are settled:

| Flag | Meaning |
| ---: | --- |
| `0x80000000` | the record is a node; clear for an entry |
| `0x00000002` | the occurrence is hidden |
| `0x00000001`, `0x00080000` | on an entry, each flag adds one `u32` after the head |
| `0x00008000` | on an entry, a placement block follows the head and those words |

A placement block has 140 bytes: two `u32` of value `1`, a `u32` identifier and
sixteen `f64`. It states no visibility. A block with other first words does not
read.

After the head of a node, form 2 stores a `u32` count `p` and
`p` property records of 12 bytes, which state no visibility. Form 1 stores no
property table. In both forms a `u32` member count `m` and `m` records follow.

An occurrence is hidden if and only if a member of the root node names its
object with the flag `0x00000002`. A record without this flag names a shown
occurrence. An occurrence that no record names is shown. The records are in the
order of the occurrence list (§9.1). Hiding an occurrence leaves its
`CLSID_JAsmReference` object, `JAsmRefAttr`, `JSitesList` and `PSMroots`
unchanged. The stream `JVisibleData` states no visibility.

The hidden flag of form 1 has the meaning of form 2 by analogy. The decoder
reads another form as form 2. For each form but 2 it charges
`assembly.visibility-form-assumed`. A root node that does not fit in the stream
states no visibility. Bytes after the root node are not read.

### 9.13 Family of assemblies

A family-of-assemblies document has none of the ordinary root streams.
Its root holds the streams `FamilyInfo`, `FamilyPropertyFlags` and
`FOAPublishData`, a master storage named `Master` followed by U+0001, and one
storage per family member. A member storage is named by the member name. The
master storage and each member storage hold the streams of an ordinary
document (`JSitesList`, `PSMroots`, `PSMcluster0`, `PSMtypetable`,
`PSMspacemap/...`, `JSite<N>/\x01Ole` and the others); every stream path of
this specification is relative to the storage of the selected member.

A name is a `u32` count of UTF-16LE units that includes the terminating zero
unit, followed by the units. `FamilyInfo` holds the name of a member. The
document is read from the member storage with that name. Activating another
member leaves `FamilyInfo` unchanged.

`FOAPublishData` lists the members as records of the identifier `0xa000 + k`
(`k` from 1) and the member name.

The stream `Family of Assemblies Members` of the master storage holds the
member table. It starts with a header, then one record per member. A record
starts with the bytes `51 51 51 00`, the `u32` member identifier and the member
name, followed by:

| Field | Size |
| --- | ---: |
| `u32` count `c` | 4 |
| `c` entries, each a `u32` object identifier | 4 `c` |
| `u32` replacement count `r` | 4 |
| `r` replacement entries, each three `u32` words | 12 `r` |
| two `u32` zero words | 8 |
| two blocks, each a `u32` `1`, a 16-byte class identifier and a `u32` `0` | 48 |
| `u32` count `n` | 4 |
| `n` entries | 111 `n` |
| further bytes to the end of the record | |

An entry of the second list is the `u32` identifier of a `CLSID_JAsmReference`
object, the 13 `f64` words of the placement of §9.2 (rotation, translation and
the word `1`) and 3 bytes. A record ends before the next record tag or at the
end of the stream. The last `u32` of a record is its state word.

The first list of a record names the occurrences that the member excludes; it
is empty for a member that excludes none. Where a record and its member storage
agree, the second list names every occurrence of the family, and the references
collection (§9.1) of the member storage lists the `CLSID_JAsmReference` objects
of the same occurrences. The two can disagree: a storage can omit an occurrence
that the record lists, and a storage can hold an occurrence that the record does
not list. What each disagreement states is not settled (DR-1102). The placement of an occurrence is equal
in every member storage that holds its object.

A replacement entry starts with an occurrence identifier, followed by two
`u32` words. The occurrence list follows the replacement entries and
the two zero words. The member storage supplies the reference objects for
that member.

For state words 1 and 3, the first record has state 3 while the first
member is active and state 1 while another member is active. The other
records have state 3. In a family of two members the active member is therefore the
first member when bit 1 (`2`) of the state word of the first record is set and
the second member otherwise. For three or more members, a cleared bit states
that the first member is inactive; the other records can all have state 3.
This state identifies the group of later members. Selection within that group
requires another selector.
The state word can also be 5. The data after the occurrence list has a variable
length; the state word remains the last word of the record.

The state word of the first record determines the active member. The decoder
applies the record of the member that `FamilyInfo` names, and reports
`family.member-unread`, in three cases: the first record does not read, bit 1 is
clear and the table does not hold two records, or bit 1 is set and `FamilyInfo`
names another member. Where the record that the decoder applies does not read, it
keeps every occurrence of the member storage, excludes none and reports the
same code.

The active member places the occurrences of its record's second list, taken
from the references collection of the storage that `FamilyInfo` names. An
occurrence in the first list of the active member's record is excluded. Where
the member storage holds its object, it keeps its object and placement and is
suppressed in the active state. The decoder transfers the occurrences that both
the record and the storage list, and reports each other occurrence with
`family.occurrence-mismatch`.

### 9.14 Assembly patterns

A pattern of an occurrence along a layout sketch is a `CLSID_JAsmPattern`
object. Its copies are `CLSID_JAsmReference` objects of the same document
(§9.2) that the references collection (§9.1) lists with the seed. A pattern
object stores:

| Offset | Field |
| ---: | --- |
| 16 | `u32` identifier of the seed `CLSID_JAsmReference` object |
| 20 | `u32` identifier of the `CLSID_JPattern2d` object of the layout sketch |

The `CLSID_JPattern2d` object states the counts, the spacings and the sketch
geometry as for a part pattern (§8.1), with `E` the offset 84 bytes after the
zero byte that ends the ASCII text `JPattern2dGeomsFunction` in the object.
The profile that lists the object as a member states the layout frame. The
component pattern of a circular layout states the count and the angle and no
field of the arc, so the arc can have any length (§5.2). The pattern object
ends with the copy list:
a `u32` count `m`, one byte, `m` items and 12 bytes. An item is the `u32`
identifier of a `CLSID_JAsmPatternOcc` object, the byte `0x10`, the
identifier in decimal ASCII and a zero byte.

A `CLSID_JAsmPatternOcc` object stores:

| Offset | Field |
| ---: | --- |
| 12 | `u32` index of the copy along the second run |
| 16 | `u32` index of the copy along the first run; for a circular pattern, the index of the copy |
| 24 | `u32` identifier of the seed `CLSID_JAsmReference` object |
| 36 | `u32` identifier of the `CLSID_JAsmReference` object of the copy |

The copy object stores the placement of the copy as an occurrence does
(§9.2). The seed has index `0` in every run. A pattern can list a copy whose
indices repeat those of an earlier copy of the pattern, and the document can
hold a `CLSID_JAsmReference` object with role `0x40` that no
`CLSID_JAsmPatternOcc` object of a pattern names. Each such object that the
references collection (§9.1) lists is an occurrence, also when its placement
equals the placement of another copy. The decoder transfers it as an
occurrence. A copy that repeats an index is not an instance of the component
pattern, and the decoder reports it with `assembly.pattern-unread`.

### 9.15 Mirrored occurrences

A mirrored component is an occurrence (§9.2) whose rotation has determinant
`+1`; the stored placement is not a reflection. A `CLSID_JAsmGroup` object
stores the identifier of that occurrence as a `u32` at object offset 17.
A rotated copy names the seed document site. A mirrored part names a different
document site (§9.16). Its placement stores the
proper rotation and translation of the copy independently of the seed.
A change of mirror plane changes the copy placement. The group link
continues to name the copy occurrence.

### 9.16 Assembly copy definitions

`CLSID_JAssemblyCopyFeature` stores an assembly copy definition independently
of the part feature navigator. Its header has this layout:

| Offset | Field |
| ---: | --- |
| 0 | 8-byte object frame |
| 8 | 4 bytes |
| 12 | `u32` name code-unit count `n` |
| 16 | `n` UTF-16LE code units, without a terminator |

Let `T` = 16 + 2 × `n`. The `u32` at `T` + 0 is the copy kind (`3` for an
assembly mirror). The `u32` at `T` + 4 names a `CLSID_JAssemblyCopyReference`
or `0`. For a mirror copy, the `u32` at `T` + 8 names the mirror plane
(`JAsmRefPlane` or `ReferencePlaneObject`). A plane change changes this link.
The name length determines both link positions.

The local mirror form has kind `3`. Kind `2` names seeds in the document
linked by its `CLSID_JAssemblyCopyReference`. A mirror plane can be a
`ReferencePlaneObject` (§5.1) or a `JAsmRefPlane` (§9.7). After the plane
identifier, 16 zero bytes precede a counted list of 36-byte reference values
at `T` + 28. It names the excluded seeds. Each reference value has `u32 2`,
`u32 20`, UTF-16LE `"References"`, `u32 4` and a `u32` object identifier.
An excluded seed has no result. The list is followed by a counted list of
80-byte mirror entries. Each entry holds a reference value naming the seed
`CLSID_JAsmReference`, a `u32` result `CLSID_JAsmReference` identifier, a
`u32` `CLSID_JExtRefObject` identifier, and a reference value that repeats the
result identifier. In kind `2`, a seed identifier belongs to the linked
document and a result identifier belongs to the assembly.

The `JAsmRefPlane` header has `u32 0x4101` at offset 8 and a `u32` UTF-16LE
name code-unit count at offset 12. At the end of the name, its 80-byte plane
frame has this layout:

| Offset after name | Field |
| ---: | --- |
| 0 | header bytes `01 19 00 07 00 00 00 0E` |
| 8 | three `f64`: a point on the assembly plane, in metres |
| 32 | three `f64`: the unit normal of the assembly plane |
| 56 | three `f64`: an orthogonal unit X-axis of the assembly plane |

The `CLSID_JExtRefObject` object of an item states how the copy makes the result:

| Offset | Field |
| ---: | --- |
| 56 | `u32` flags; bit `0x4` is set for a rotated part and clear for a mirrored part |
| 68 | nine `f64`: the rotation of the seed, row-major as in §9.2 |
| 140 | three `f64`: the translation of the seed, in metres |
| 164 | `f64` `1` |
| 172 | copy-mode byte `1` |
| 175 | `u32` kind of the part plane |
| 179 | three `f64`: a point on the part plane, in metres |
| 203 | three `f64`: the unit normal of the part plane |
| 227 | three `f64`: a unit direction of the part plane |

Flags `5` state a rotated copy that uses the seed document. Flags `1` state
a mirrored part that uses a different document. Other flag bits retain their
stored values. The part plane is in the part frame. Kind `0` names the XY
plane, `1` the YZ plane, and `2` the XZ plane. Kinds `3` and `4` can have a
plane away from the part origin. The plane point and normal determine the
reflection. A point of the result document goes to the assembly through a
reflection in the part plane, the seed placement, and a reflection in the
mirror plane. The two reflections give a proper rotation.

The decoder checks the result position and rotation against this construction
and the mode against the document sites for local seeds. It retains the excluded seed
identifiers, flags, mode, plane kind, plane point and plane normal in native
options. It states the rotated result with `SeedAxes` and the mirrored result
with `None` orientation. A plane away from the part origin leaves the pivot
unstated and charges `assembly.copy-operands-pending`. An absent or truncated
external reference uses the seed and result placements to infer the reversed
axis and charges `assembly.copy-assumed`. The pivot is the part origin when
that reversal gives the result position. Otherwise a displacement along the
reversed axis leaves the pivot unstated. An invalid complete reference leaves
its result native. A result that disagrees with a readable
external reference keeps its stored placement and native result identifier.
The other readable results of the definition keep their typed seed-to-result
pairs. The feature states unstated members and charges
`assembly.copy-operands-pending`. Mirror features follow seed
dependency order. Each placed occurrence stays placed once. Linked seeds keep their native
identifiers and charge `assembly.copy-operands-pending`. Their external
references supply the seed placements and result modes.

### 9.17 Embedded document of the assembly features

An assembly can embed one more document in the storage of a site. The storage
`JSite<N>` of that site holds the object store and the other streams of a
document (`PSMroots`, `PSMcluster0`, `PSMtypetable`, `PARASOLID/STREAM<n>.P_B`
and others), and no `\x01Ole` stream. No occurrence names the site. A
`CLSID_JReferenceEngine` object of the assembly names it:

| Offset | Field |
| ---: | --- |
| 8 | `u32` identifier of the `CLSID_JSite` object of the embedded document |

The embedded document holds copies of the bodies of occurrences, on which the
assembly features operate. It can hold no body; it then has no primary
partition. Object identifiers of the assembly and of the embedded document are
separate spaces.

A `CLSID_JMPart` object of the embedded document with the counted ASCII
function name `JMWeldMPartAssocFunction` creates one body copy. Its object
identifier is the body identifier of the copy (§12.1). The count includes the
terminal zero byte. The external reference is at this offset after the name:

| Offset after name | Field |
| ---: | --- |
| 40 | `u32` identifier of the `CLSID_JExtRefObject` object |

A `CLSID_JExtRefObject` object that such a part names stores:

| Offset | Field |
| ---: | --- |
| 20 | `u32` identifier of the `CLSID_JInterPartNode` object of the assembly |
| 56 | nine `f64`: the rotation of the occurrence, row-major |
| 128 | three `f64`: the translation of the occurrence, in metres |
| 152 | `f64` `1` |

The rotation and translation have the convention of §9.2. The node object of
the assembly stores:

| Offset | Field |
| ---: | --- |
| 20 | `u32` identifier of the `CLSID_JAsmReference` object |
| 24 | `u32` identifier of the `CLSID_JExtRefObject` object of the embedded document |
| 68 | `u32` identifier of the `CLSID_JAsmReference` object again |

The external reference and the node name each other. A body copy is in the
coordinates of the assembly. The inverse of the placement in the external
reference moves it to the coordinates of the referenced document.

The decoder states a body copy as an instance body of its occurrence, with
that inverse placement as the body transform. It assumes that the occurrence
shows the copy in place of the body of the referenced document, and charges
`assembly.instance-body-assumed` (DR-1286). A body of the embedded document
whose links do not read, or whose occurrence is not transferred, belongs to
an embedded definition that no occurrence places, and charges
`assembly.embedded-body-unlinked`. The decoder does not read the features of
the embedded document.

## 10. Kernel stream map

The `PARASOLID` storage contains binary kernel streams. A primary partition
has the path `PARASOLID/STREAM<n>.P_B`, where `<n>` is a stream index of one or
more ASCII decimal digits. Its paired delta stream has the path
`PARASOLID/STREAM<n>.D_B`. Path components compare without regard to ASCII
case. No other path is a primary partition: a stream below a deeper storage,
a leaf with a non-digit in the index, and a leaf with another extension are
not. Each stream has its own transmit header and node-index space.

A primary body state can also be stored as a plain Parasolid transmit stream
at the path `PARASOLID/STREAM<n>.X_B`, where `<n>` is one or more ASCII
decimal digits and path components compare without regard to ASCII case. The
stream carries the same text header framing (§11), node-index space, body-role
attributes (§12.1), `PartsLiteData` body identifiers (§12.2), and linear
resolution fields as a primary partition. When a document or an embedded
document (§9.17) stores both `STREAM<n>.P_B` and `STREAM<n>.X_B` for one
`(content, index)`, the decoder admits the `.P_B` partition regardless of
directory order, reports only the `.X_B` transmit stream with
`partition.other-unread`, and charges `partition.primary-state-assumed` stating
that the partition is assumed to hold the current body state. Two streams of
the same kind for one `(content, index)` are rejected as duplicate compound
paths by the container layer. `partition.primary-state-assumed`
applies to a primary partition that has no paired `STREAM<n>.D_B` stream, to a
primary transmit stream that unexpectedly has a paired `STREAM<n>.D_B` stream
(which the decoder does not open), and to a primary partition whose paired
`STREAM<n>.D_B` stream cannot be opened, does not frame completely under base
13006, has an invalid main line or inconsistent `PMARK` links (`preceding`,
`first_following`, `next_sibling`, `prev_sibling`), or has a `current_pmark`
with `delta_is_forward = 1`, a non-null `first_following`, or a non-null
`next_sibling` or `prev_sibling`. When a complete base-13006 paired delta
stream has a consistent `PMARK` tree and main line whose `current_pmark` has
`delta_is_forward = 0` and null `first_following`, `next_sibling`, and
`prev_sibling`, no successor or sibling state of `current_pmark` exists in the
stream and the decoder omits `partition.primary-state-assumed`.

A partition with the path `PARASOLID/CNSTRCT<n>.P_B` has the same envelope and
node grammar and holds construction bodies (§12.1) apart from the design
bodies. A document can store it without a primary partition. The decoder
transfers its bodies as construction bodies. It charges `body.construction` one
time for each body of such a partition, with or without the construction role.
The note names the node of the body and the position of the partition stream in
the compound directory, because each partition has its own node-index space. The
body identity holds that position in the upper 32 bits of its key and the node
in the lower 32 bits. These bodies do not enter the count of design bodies that
§12.2 uses.

Other `.P_B` and `.X_B` streams of the storage are kernel streams of another
role:

- `SKETCH.P_B` is a wire or general-body cache of the document's sketch curves
  with no faces or surfaces. The decoder does not parse this partition to
  compare curves at each decode; it uses the sketch-completeness losses as the
  coverage test. When the document emits at least one sketch and charges none
  of `sketch.unread` or `feature.unlisted`, the
  decoder omits `SKETCH.P_B` from `partition.other-unread`. Otherwise it
  reports `SKETCH.P_B` as an unread sketch-curve cache.
- `DESIGNREGIONS.P_B` carries `Type96` sheet bodies marked with
  `SolidEdge/NONLOCATABLEENTITY_ATTR` that cache planar regions derived from
  sketches and primary body faces. The decoder uses the same loss-based test
  rather than parsing this partition at each decode. When the document emits at
  least one sketch and charges none of `sketch.unread`,
  `feature.pattern-unread`, `feature.unlisted`,
  or `feature.extent-unread`, the decoder omits `DESIGNREGIONS.P_B` from
  `partition.other-unread`. Otherwise it reports `DESIGNREGIONS.P_B` as an
  unread planar region cache.
- `STREAM<n>S<m>.P_B` holds a `Type93` simplified body state,
  `STREAM<n>FLAT<m>.P_B` holds a `Type87` flat-pattern body state,
  `REFERENCE.P_B` holds a `Type96` reference body, and `SVSKETCH.P_B` holds a
  section-view sketch wire body. The decoder does not transfer their geometry
  and names them with their roles in `partition.other-unread`.

The bodies of these streams also state body identifiers (§12.1). A display cache
(§16.3) can name one of them as its owner. The decoder reads the identifiers
only to find such an owner.

An assembly stores the bodies of its occurrences in the referenced documents
(§9.3). Its own `PARASOLID` storage then holds no primary partition. An
assembly that states an occurrence and has no primary partition thus reports
no missing body. Another document without a primary partition, without a
primary transmit stream, and without a construction partition reports
`body.decode-pending`, states that no saved body geometry is available, and
names its other partition streams and the numbers of its body entries (§12.2)
and document sites. The absence of these streams does not prove that the
design has no features. The storage of a site can hold the partitions of an
embedded document (§9.17).

`JSitesList` also names document sites. Site storages use the name pattern
`JSite<n>`. Assembly sites carry reference and physical-property streams,
including `JAsmRefAttr` and `JAsmPhysicalPropertiesAttr`.

## 11. Transmit envelope

A kernel stream starts with the Parasolid text header. Header lines end with
LF. Named text fields use `KEY=VALUE;`. The header has `**PART1;`, `**PART2;`,
and `**PART3;` sections. The final line starts with `**END_OF_HEADER` and has
star padding. The binary transmit payload starts immediately after that
line's LF. The text header has variable length.

The `FORMAT` declaration is `binary`. The primary partition's `GUISE` is
`transmit_partition`; the primary transmit stream's `GUISE` is `transmit`; the
delta stream's `GUISE` is `transmit_deltas`.
`KEY` names the stream index as `STREAM<n>`, and `FILE` names the stream leaf.
`SCH` declares the kernel schema. `USFLD_SIZE` declares the user-field size.

The binary payload starts with `PS`. The description and schema token are
length-prefixed byte strings. Each length is an unsigned big-endian `u32`.
The description identifies `(partition)`, `(deltas)`, or a created transmit
file (`: TRANSMIT FILE created `) and carries a modeller version declaration.
The schema token selects the Parasolid field grammar.
The binary header and node grammar are specified in
[`parasolid.md`](parasolid.md). An embedded-schema token names its base schema
and is followed by the maximum node type and the user-field size.

The decoder gives up a primary partition (CADIR §3.3) whose stream does not
open, whose text header or binary signature is absent, or whose node framing
does not read, with `record.unreadable`. It gives up a partition whose header
names a schema version that it does not read, or whose projected topology does
not validate, with `record.undecoded`. A direct schema token whose schema has
no established field lists frames with the field lists that open item "Field
lists of a direct schema without established lists" in
[`parasolid-open-items.md`](parasolid-open-items.md) states, and the partition
charges `kernel.schema-fields-assumed`.

## 12. Geometry

Primary partition node indices identify bodies, regions, shells, faces,
loops, fins, edges, vertices, and their carriers. References are local to
the partition. Topology ownership and carrier fields use the Parasolid
schema named in the binary header. Kernel model-space lengths are in metres.
Direction vectors are dimensionless.

After topology is complete, a spindle torus receives a
`DegenerateTorus` construction when the boundary vertices and interior
edge samples of every face select the same sheet. Existing constructions
are retained. A sample outside its tolerance of both sheets selects the
nearer sheet when the other sheet is at least ten times farther, and
charges `surface.torus-sheet-assumed`. Faces on different sheets, a face
with samples on both sheets, a boundary only at the poles, or an
out-of-tolerance sample without a clearly nearer sheet leave the plain torus and charge `surface.torus-sheet-unresolved` with the
reason. Ring tori are unchanged. Parasolid can store a negative major
radius. The shared Parasolid reader maps it to a positive radius; sheet
selection uses geometry and does not use the stored sign.

A line's distance
parameter has the model-space length unit. A body's `res_linear` field is
its positive linear resolution in metres. The part's linear and angular
tolerances follow [`parasolid.md`](parasolid.md) §8 over
the bodies of every primary partition.

A REGION node has a `type` character, `S` for a solid region or `V` for a
void region, a `body` pointer, and a `shell` pointer that heads the region's
shells, chained through `SHELL.next`. A SHELL names its `region`, and its
`face` pointer heads its faces, chained through `FACE.next`. Its `edge` and
`vertex` pointers head free edges and free vertices, chained through `next`.
When the vertex that `SHELL.vertex` names has `owner` equal to the shell, its
`next` chain can continue through the enclosing body's vertex list into
vertices owned by another shell or by the body. Only vertices in that chain
whose `owner` is the shell transfer as free vertices of that shell.
These transfer as shell members, with edge carriers, endpoint vertices, and
vertex points in millimetres. A broken chain or unread member leaves the shell
partial and charges the corresponding topology or record loss. A void region that
owns no face has its boundary in the shell of the neighbouring region, and it
transfers no neutral region when its body also has a solid region or a region
that owns a face. A void region that owns a face transfers as its own region,
which holds those faces. A body that has no region records its shells through
the BODY `shell` pointer, which heads the chain of the body's shells. A BODY's
`ref_instance` is null in a primary partition: the partition holds the body in
its own coordinates. A body of type 2 whose shell holds only edges
transfers as a wire body.

An edge's `halfedge` names one fin of the edge's radial ring, which the fins
link through `other`. The named fin can lie outside every loop, with null
`backward`, `forward`, and `loop`. The fins of the ring that lie in a loop
carry the edge's topology.

The decoder inverts each edge endpoint on its carrier. The admitted residual
is the largest of the document linear resolution, the edge tolerance, that
endpoint's vertex tolerance, and the carrier chart fit tolerance. A successful
inverse gives the edge range in carrier parameter units. If either inverse
fails or both parameters are equal on a nonperiodic carrier, the edge keeps
its carrier without a range and charges `edge.trim-unresolved`.

A vertexless edge on a TRIMMED_CURVE of a CIRCLE, ELLIPSE or B_CURVE takes its
vertex at the low limit of the trim. The limits must traverse the closed basis
once ([`parasolid.md`](parasolid.md) §5.3); an edge with another interval does
not read and charges `record.unreadable`. A body whose `body_type` states no
kind takes the kind of its edge uses ([`parasolid.md`](parasolid.md) §5.3).

A FACE whose `loop` pointer is null on a plane, cylinder, or cone states no
boundary. The face is stated partial with the loss
`topology.face-boundary-unstated`.

The decoder gives up a face that states no orientation, and a face whose loop
chain names a node that does not resolve or repeats a loop. The loss of the
face lists as dropped its loops and their fins. The decoder gives up a loop
that it cannot read, such as a loop whose fins do not form a ring or a loop
that uses an edge that it cannot read. The loss of the loop lists as dropped
its fins, its face, and the other loops of that face with their fins. These
give-ups charge `record.unreadable`. A loop that uses a vertexless edge with a
null `curve` whose fins state no SP-curve, and a vertexless edge whose
SP-curve does not sample to a model-space carrier, give up with
`record.undecoded`. When the node framing of the partition stops before its
terminator, a face or loop give-up whose defect is a reference to a node that
does not resolve charges `record.undecoded`: the node can lie past the stop.

A tolerant edge also samples its SP-curve through a decoded construction
support: a sweep, a revolution, or an offset of one or of a solved surface. The shared Parasolid parameter
map converts serialized parameters to model parameters before evaluation.
Both polyline ends must reach the edge vertices, in either direction, within
the edge or vertex tolerance, sampled fit tolerance, or document linear
precision. An unknown support, a failed evaluation, or an endpoint mismatch
keeps the existing unsampled-carrier loss.

On a blend, the SP_CURVE states the spine parameter and the section
parameter. Where the spine is a chart, the decoder
gives the chart points their accumulated chords as parameters and not the
native ones ([`parasolid.md`](parasolid.md) §6.3), and the stored spine
parameter departs from them by up to 3 % of the parameter travelled from
`base_parameter`. The decoder gives each end of a non-rational SP_CURVE the
spine parameter whose blend point is nearest to its edge vertex within that
bound, lets the departure vary linearly between the ends, and charges
`curve.blend-parameter-assumed`. Such a curve depends on the vertices, so each
edge has its own, also when two edges name one SP_CURVE. The section parameter runs from the support
that the spine direction selects; the decoder reads the direction that reaches
the vertices. A blend with another spine keeps the unsampled-carrier loss.

A fin whose `curve` is an SP_CURVE, or a TRIMMED_CURVE of one, on the surface
of its face states the parameter curve of its coedge. The shared parameter map
gives the curve in model parameters, and `parm_1` to `parm_2` of a trim is the
interval along the fin. The curve must reach the ends of the edge within the
tolerance of the edge or of its vertices, or the document linear resolution. A
fin whose curve lies on another surface or misses the ends of the edge states no
parameter curve, nor does a fin on a surface without a parameter map, such as a
blend. The loss `edge.pcurve-unattached` counts these fins. Each check has a work
limit of its own. The loss `edge.pcurve-unchecked` counts the fins whose check
reaches the limit.

The reader transfers analytic planes, cylinders, cones, spheres and tori,
and B-surfaces through the shared Parasolid geometry reader. It also transfers
constant-radius circular BLEND_SURF (56) and OFFSET_SURF (60) constructions
when their dependencies resolve and their carriers evaluate. BLEND_BOUND (59)
references resolve to the owning blend surface; they create no surface.
An OFFSET_SURF distance follows the sense-oriented normal of its support. The
B-surface carrier does not encode the B_SURFACE header sense, so where the
offset chain ends at a B_SURFACE, a sense `-` reverses the distance.
Support sides compose the signed range, thumb weight and support node sense.
The construction lists its supports in rail order, so that its normal points
away from the ball centre ([`parasolid.md`](parasolid.md) §6.5).
A subtype R record whose two ranges are zero is the zero-radius canal of the
edge between its supports; its spine is that edge. The canal has no surface
points of its own, so the decoder admits it without the evaluation check that
other constructions pass; a blend that rolls on it evaluates its contact on
the edge. A record with one zero
range, or a subtype E record with zero ranges, is refused.
Subtype E uses the shared constant circular canal reading
([`parasolid.md`](parasolid.md) §6.5). Where no support of it is the
zero-radius canal of an edge, the decoder charges
`surface.blend-subtype-assumed`, as the shared Parasolid driver does. Other
blend subtypes and support pairs
retain an unknown carrier and charge `surface.unsupported`. Failed
construction attempts retain no new dependency records or assumption losses.
Swept (67) and spun (68) supports resolve recursively before the dependent
blend or offset, whatever their order in the stream; they follow the rules
below.

A spun surface (type 68) revolves its `profile` curve about the axis through
`base`, under the shared Parasolid reading ([`parasolid.md`](parasolid.md)
§6.1). The decoder emits an axis-revolution construction and adds the profile
curve if no edge has added it. The profile parameter and the revolution angle
are the construction parameters. Base coordinates convert from metres to
millimetres. An unreadable profile or axis, or a construction that fails
admission, keeps an unknown carrier with `surface.spun-unsupported`.
A SPUN_SURF whose `start`, `end`, `start_param` or `end_param` limit is not
null states a partial revolution. The decoder transfers it as the full
revolution about its profile, as the shared reading does, and charges
`surface.spun-limits-assumed`. The faces on the surface keep their own
boundaries.
The construction parameters transpose the serialized parameters, which
reverses the model normal. The sense of a FACE on a spun surface, or on a
chain of offsets over one, reverses once for it.
Other surface node types retain an unknown carrier with `surface.unsupported`.
Type 56 requires subtype `R` or `E`, finite equal nonzero radius magnitudes,
readable thumb weights, readable supports and a readable spine. The carrier
must evaluate at the middle stored point of its spine or at the middle of the
spine domain. A spine stored as a coarse chart departs from the exact spine
between its points.
Type 59 is refused when its owning blend is refused. Type 60 is refused when
its support or offset cannot be read or its construction cannot evaluate.

A swept surface (type 67) is the linear extrusion of its `section` curve
along its unit `sweep` direction. The surface does not store the extent along
the sweep; the face loops bound it. A null `scale` makes the sweep parameter
the distance along the direction. When `scale` is finite and non-null, the
decoder reads the same linear extrusion along `sweep` and charges
`surface.swept-scale-assumed` (DR-1053; [`parasolid.md`](parasolid.md) §6.1).
A swept surface with a non-finite or unreadable `scale` keeps an unknown
carrier with `surface.swept-scale-unsupported`; one with a missing,
unresolved, or unsupported `section` curve keeps an unknown carrier with
`surface.swept-section-unsupported`; one with an unreadable, non-unit, or
degenerate `sweep` vector keeps an unknown carrier with
`surface.swept-vector-unsupported`.

An intersection record references two support surfaces, a chart, and start
and end limits. A chart carries a counted array of model-space points, a
base parameter, a nonzero parameter scale, and a repeated point count.
The parameter increment between successive points is their distance in
metres times the scale. `chordal_error` is a model-space length; the null
real denotes an unstated fit bound. The chart polyline approximates the
exact intersection of the two supports, which is the edge carrier. The
polyline can depart from the supports by more than the body's linear
resolution. Each vertex of an edge lies on that intersection within the
stated tolerances of the vertex and the edge, and so can lie off the polyline
by the polyline's departure. The chart may stop short of a vertex or run past
it.

Where a support is a BLEND_SURF or its BLEND_BOUND, the intersection has one of
two forms. If the other support is a surface on which the ball rolls, the two
surfaces are tangent along the edge, and the edge is the path of the ball's
contact with that surface (a rail). Each point of a rail is the point of the
support closest to a ball centre, and that centre is one blend radius from both
supports of the blend. If the other support is another surface, the edge is the
section of the ball's envelope with it. The other support of a rail can be a
surface node that is not the support node of the blend but states the same
surface. Thus the decoder finds a rail from the geometry: the contact lies on
the other support and the two normals are parallel.

The decoder moves a chart onto its supports and adds points to its chords. The
supports are analytic surfaces, B-surfaces, swept surfaces, offsets of swept
surfaces, and constant-radius blends. Where a support is a swept surface, an
offset of one, or a blend, these rules apply:

- The end points of the chart stay as stored. With a blend, all stored points
  stay. The stated departure includes the distance of these points from the
  intersection.
- A chart that stops short of an edge vertex continues to that vertex. If the
  vertex is further from the intersection than both the stated fit bound and the
  departure of the stored chart, the chart ends on the intersection beside it.
- The chart stays as stored if one of its points does not reach both supports,
  if a moved chord advances by less than a tenth of the stored chord, or if the
  result departs further from the intersection than the stored chart.
- A blend that rolls on another blend of nonzero radius, or between parallel
  supports, has no refined chart.

Limit records carry a type character and a counted
point array. Types `L`, `H`, `T`, and `B` place their terminal point first in
that array.

A finite NURBS section of the supports is an edge carrier only if both
edge vertices invert on it within the document, edge, or vertex tolerance.
This test applies through a TRIMMED_CURVE chain. A section that fails this
test does not prevent chart refinement and continuation; it stays the carrier
only when no other reading gives one. The same holds for a support isoline
that fails this test. A carrier kept this way charges the assumption losses of
its reading. A clamped support boundary can lie in the section plane without
containing the edge vertices.

A support surface can be a surface that no face uses. The decoder states such
an analytic or NURBS surface only where the stated curve keeps its
intersection construction. Where the two supports solve to an analytic or
NURBS curve, or the curve stays unknown, the surface is left out and adds
`curve.intersection-support-dropped`. A procedural support, such as a swept
surface, stays with its construction.

### 12.1 Body role

A BODY owns one ATTRIBUTE whose definition is named `MONIKER/BODY_ID_ATTRIB`.
The `identifier` pointer of the ATTRIB_DEF node names a KEY node, and the
characters of that KEY node are the definition name. A CHAR_VALUES node in the
`fields` list of the ATTRIBUTE holds the role string. The role string is ASCII
`SE `, a build number, one space, `Type`, and a decimal role number. Role
number 86 marks a design body. Role number 96 marks a construction body.
Role number 94 marks a copy of an occurrence body in an embedded document
(§9.17). In another document the decoder reads this number as such a copy and
charges `body.role-assumed`. A body that stores no role string (and has no
matching older `PartsLiteData` entry kind) also charges `body.role-assumed`.
When the partition holds only that body, the decoder counts it as design
geometry for sole-body checks, while `DefaultStyles` fallback treats it as
construction. When the partition holds more than one body, the decoder treats
it as a construction body.

The role number does not depend on the body type. A construction body is a
solid body (type 1) when its faces enclose a volume, a sheet body (type 3)
when they do not, and a wire body (type 2) when it holds only edges. Converting
a closed construction body to a design body changes the role number from 96 to
86 and leaves the body type 1.

The `fields` list of the attribute holds one REAL_VALUES node of two values.
The first value is a whole number, the body identifier. The second value is
the entry ordinal of §12.2.

In primary Parasolid partitions and transmit streams, these attributes record
persistent topology names and producing features:

- `MONIKER/GUID_TABLE_ATTRIB` on a `BODY` stores three fields: a `CHAR_VALUES`
  ASCII GUID string (with optional braces and trailing NUL bytes), a
  `CHAR_VALUES` tag equal to `SE`, and a single-element `INT_VALUES`
  `guid_index`.
- `MONIKER/MONIKER_DATA_ATTRIB` on a `FACE`, `EDGE`, or `VERTEX` stores three
  fields: a single-element `INT_VALUES` `guid_index` into the owning body's
  GUID table, a single-element `INT_VALUES` entity index, and a null third
  field. A merged face can carry several attributes.
- `SolidEdge/MNKR_ATTR_CID` on a `FACE` stores a single-element `INT_VALUES`
  PSM object identifier of a producing feature, a `CLSID_JMPart` member of a
  `CLSID_JMGroup`, or a `CLSID_JFaceSet` object owned by `CLSID_JFaceSetOwner`.
  A merged face carries one attribute per contributing identifier. When the
  ordered timeline is built to its end and holds a single body-changing feature
  that is a base stored body with an established body owner, `CLSID_JFaceSet`
  attributes on faces of that body link to `TopoName::Generated` for that
  feature; faces carrying any other unresolved identifier remain unlinked.
- `SDL/TYSA_BLEND_ID` on a `PLANE`, `CONE`, or `B_SURFACE` surface node stores
  a six-character `CHAR_VALUES` marker (such as `BAOAAB`, `BAAAAB`, `EAAAAB`,
  `BAMAAB`, `EAOAAB`, `GAOAAB`, `HAOAAB`, `IAAAAB`, or `IAOAIB`) and a
  `REAL_VALUES` array of blend or chamfer parameters. It does not store a
  feature object identifier.

The decoder records resolved `guid:index` native names in `Design.names` for
surviving faces, edges, and vertices. For non-embedded documents, the decoder
maps each `SolidEdge/MNKR_ATTR_CID` identifier on a surviving face either
directly to a feature in the ordered timeline or through a listed
`CLSID_JMGroup` (§8.1–§8.3):

- `JMFastPatternFunction`, `JMBodyPatternFunction`, unresolved
  `CLSID_JMGroup` features, and multi-run or partial-clockwise smart patterns
  emit `TopoName::Generated` (with `NameKind::Face` and no role) for the group
  feature.
- `JMFastMirrorFunction` and `JMMirrorCopyFunction` copy parts emit
  `TopoName::Instance` with index `[1]` over the seed name (recursively
  resolving nested copies) when the mirror layout resolves, copy and seed
  function names align, and the seed resolves to a feature or copy.
- One-run linear and circular `JMSmartPatternFunction` result parts emit
  `TopoName::Instance` with the occurrence coordinate from §8.1 over the
  paired seed name (recursively resolving nested copies).
- Fillet and chamfer features emit `TopoName::Blend` (with empty `between`);
  other timeline features emit `TopoName::Generated` (with `NameKind::Face`
  and no role).
- A face carrying more than one distinct contributor emits `TopoName::Merged`
  (with no merger feature).

Every feature mentioned by the resulting name must lie in the ordered timeline
before the rollback position. Child `JMHoleFunction` parts of expanded
`JMUserDefinedPatternFunction` multi-hole groups (§8.3) are timeline features
and link directly. Surviving faces that carry no resolved producer (such as
unlinked `CLSID_JFaceSet` objects without a sole base stored-body owner at
`Rollback::End`, unlisted features outside the navigator, or faces under an
unread rollback) charge one `face.producer-unlinked` summary note per
document. When surviving faces carry `TopoName::Generated` for a pattern or
mirror feature (directly, inside `TopoName::Merged`, or inside a nested
`TopoName::Instance`), those names record only the feature and not the copy
or seed; the decoder charges one `face.pattern-copy-unstated` summary note
per document.

The feature that creates a construction body is an object of class
`CLSID_JMConstruction`. The object stays in the document when the body is
converted to a design body, and a `JMBodyStateToggleAssocFunction` feature is
added. The class of the object does not state the role of the body.

A `CLSID_JMConstruction` stores one word more than a `CLSID_JMPart`
before its state word. The subsequent fields have the order in §4.2:

| Offset in construction object | Field |
| ---: | --- |
| 12 | `u32` state word |
| 136 | `u32` byte count `L`; `L` bytes, a `u32` byte count and the function name follow |

The decoder reads bit `0x10` as the suppressed state and charges
`feature.construction-state-assumed`. It assumes the same bit meaning as
for `CLSID_JMPart` (§4.3, DR-4530). A clear bit states an active construction. A
truncated state word leaves suppression unstated with
`feature.suppression-unread`. An unread construction function stays native
with `feature.kind-unknown`.

A construction object with the counted ASCII function name
`JMOffsetSurfaceAssocFunc` stores an offset surface. The count includes the
terminal zero byte. After the name, these slots hold object identifiers:

| Offset after name | Field |
| ---: | --- |
| 40 | source feature |
| 68 | face topology proxy |
| 96 | side `Double Value Object` |
| 124 | distance dimension |

The source must have class `CLSID_JMPart` or `CLSID_JMConstruction`.
The face reference must have class `CLSID_JMTopologyProxy`. The distance
reference must resolve to a finite dimension or scalar through the measure
reader. A missing or invalid source, face or distance operand leaves the
operation unresolved and charges `feature.construction-offset-unread`. The
feature has unstated members when one of these operands is unresolved or the
face selection is incomplete (§7.6). An incomplete face selection charges
`feature.selection-unread`. The reader retains the source and proxy as a native
selection. It reads the dimension in metres as the offset distance and the
operation as a copy offset.

On the faces of a solid body, side `1` offsets against the outward normals and
side `2` along them: a planar face moves by the distance, and a cylindrical
face keeps its axis and changes its radius by the distance. A distance of zero
copies the faces in place, and the side then has no effect. The decoder reads
the sides of a construction surface in the same way. A missing or invalid side
does not leave the operation unresolved: the decoder states the offset along
the outward normals. Each offset charges `feature.construction-offset-assumed`,
which names the assumed direction and the output closure, and also face
membership when the face selection is incomplete.

A construction body record (§12.3) names its creator. When the creator is an
active offset and no feature is rolled back, the decoder states the body in the
`result_body` option of the offset. A body without a stored shape keeps its
native identifier only. When a record states no creator identifier, the decoder
assumes that an offset in its feature list made the body, and charges
`feature.construction-offset-assumed`.

A construction object with the counted ASCII function name
`SEFaceOffsetAssocFunction` stores an in-place face offset on an existing body.
After the name (including its terminal zero byte), these slots hold object
identifiers:

| Offset after name | Field |
| ---: | --- |
| 40 | source feature (`CLSID_JMPart` or `CLSID_JMConstruction`) |
| 68 | face topology proxy (`CLSID_JMTopologyProxy`) |
| 124 | mode `Double Value Object` (retained as `face_offset_mode`) |
| 152 | distance dimension or scalar |
| 208 | option `Double Value Object` (retained as `face_offset_option_1`) |
| 236 | option `Double Value Object` (retained as `face_offset_option_2`) |
| 264 | option `Double Value Object` (retained as `face_offset_option_3`) |
| 336 | side `Double Value Object` |

The decoder reads `SEFaceOffsetAssocFunction` as an in-place face offset
(`OffsetResult::Move`), assumes the same side convention as
`JMOffsetSurfaceAssocFunc`, retains readable mode and option doubles in
`native_options`, and charges `feature.construction-offset-assumed` (plus
`feature.selection-unread` when the face selection is incomplete). Because it
modifies an existing body rather than creating one, `result_body` is not
attached from owner body records.

A construction object with the counted ASCII function name
`JMExtrudedSurfaceAssocFunc` stores an extruded surface. These slots hold
object identifiers of the surface:

| Offset after name | Field |
| ---: | --- |
| 72 | surface profile (§5.3) |
| 100 | surface extent kind `Double Value Object` |
| 128 | surface side `Double Value Object` |
| 156 | surface depth dimension or key-point extent |
| 352 | second direction: extent kind |
| 380 | second direction: side |
| 408 | second direction: depth dimension or key-point extent |

The depth slot is not the depth slot of a protrusion (§6.1). The extent kind
of a surface is `13` or `72`. For kind `13` the depth slot names a
`CLSID_JDim` or a `Double Value Object`, and the depth is in metres. For kind
`72` it names a `CLSID_JMKeyPointExtent` (§6.2). Side `1` extends against the
profile plane normal and side `2` along it. With side `3`, a finite surface
states the total depth of both sides, half to each side.

A surface with one direction ends before the second slots or stores `0` in
those slots. A second slot exists only behind the slot header
`(0x10, 0x80000000)`, which lies 8 bytes before the identifier. In older
releases the object ends its slots before them and stores other data there; the
surface then has one direction. A surface with two directions states side `1`
or `2` in the first slots and the other of the two in the second slots. Each
direction has its own extent kind and its own depth or key point, and extends
from the profile plane.

The decoder reads the operation as an extrusion of the profile into a sheet
body of its own, with no draft and with open ends, and charges
`feature.construction-extrude-assumed` for the draft and the ends. A key
point charges `feature.key-point-pick-assumed`. With side `3` and a key point,
the decoder reads a symmetric extent whose limit is that point and charges
`feature.key-point-sides-assumed`. An external key point is read as in §6.2; the
native options of the second direction have the names
`second-key-point-source-document`, `second-key-point-source-occurrence` and
`second-key-point-own-occurrence`. The decoder does not read an extent through
all, to the next face, or between planes. A second direction with such an
operand, with a slot that does not read, or with a side that is not opposite to
the first side is not stated: the operation keeps the first direction. Another
unread operand leaves the operation unresolved. Each of these cases marks the
feature members unstated and charges `feature.construction-extrude-unread`.

A construction object with the counted ASCII function name
`JMIntersectionCurveAssocFunc` stores the curve where the faces of two
features meet. These slots hold object identifiers of topology proxies:

| Offset after name | Field |
| ---: | --- |
| 68 | first face set proxy |
| 96 | second face set proxy |

Each proxy holds the counted ASCII name `JMGetAllFacesOfFeature`. The `u32`
identifier at 22 bytes after that name, which includes its zero byte, names the
feature whose faces the proxy selects. The decoder reads the operation as the
intersection of the results of the two features and charges
`feature.construction-intersection-assumed`. The two features are different
steps before the curve. A proxy that does not state this leaves the operation
unresolved, marks the feature members unstated and charges
`feature.construction-intersection-unread`.

A construction object with the counted ASCII function name
`JMSketch3DFeatureRecompute` stores a single-slot header at name end + 88 and a
`CLSID_JMSketch3D` identifier at + 96. The `CLSID_JMSketch3D` object holds the
member count `n` (`u32`) at offset 20, a `ceil(n / 8)`-byte bitmap at offset
24, and `n` `u32` member identifiers after the bitmap. A `CLSID_JLine` member
holds kind byte `3` at offset 8, start point (`f64[3]`, metres) at 9, unit
direction (`f64[3]`) at 33, start parameter (`f64`, metres) at 57, and positive
length (`f64`, metres) at 65. The decoder states a spatial sketch with its
readable line members, marks any other members unstated, and charges
`feature.spatial-sketch-assumed`.

A construction object with the counted ASCII function name
`JMCurveByTableFeatureAssocFunc` stores a single-slot `CLSID_JPointSet`
identifier at name end + 68 and a single-slot `CLSID_JMCoordinateSystem`
identifier at + 96. The `CLSID_JPointSet` object stores the point count `n`
(`u32`) at offset 408 and `n` model-space `f64[3]` points in metres from offset
412. The decoder states `CurveDefinition::Spline` through those points, closes
the spline and drops the repeated final point when the endpoints lie within
`1e-6` mm, keeps the coordinate-system identifier as a native option, and
charges `feature.curve-by-table-assumed`.

A construction object with the counted ASCII function name
`JMLoftedSurfaceAssocFunc` stores a lofted surface. Its section list has the
form of a lofted protrusion (§5.3): the section count `n` is the `u32` 64 bytes
after the end of the function name, and the first profile identifier is 72
bytes after it. The operand slots and lists after the sections have the older
form of §5.3, and a list with one vertex map identifier comes first. These
slots hold object identifiers:

| Offset after name | Field |
| ---: | --- |
| 112 + 20·`n` | end kind at the first section, a `Double Value Object` |
| 140 + 20·`n` | end kind at the last section, a `Double Value Object` |
| 168 + 20·`n` | value for the first section, a `Double Value Object` |
| 236 + 20·`n` | value for the last section, a `Double Value Object` |
| 416 + 20·`n` | a `CLSID_JMPart` object, or `0` |

After the slot of each of the two values, there is an operand list and then a
list with one entry. The first of them is empty where its count is `0`. The
entry names another `Double Value Object`. The first entry is 208 + 20·`n` bytes
and the second entry is 276 + 20·`n` bytes after the end of the function name,
when the lists before them are empty.

The decoder reads the operation as a loft through the section sketches, in
stored order, into a sheet body of its own. The section sketches can belong to
an earlier feature. The decoder assumes that the two end kinds have the values
of a lofted protrusion: `44` states an open loft and `47` a closed loft. The two
values are the native options `solidedge:loft_first_end_value` and
`solidedge:loft_last_end_value`. The meaning of these values and of the
lists after them is not known (DR-5492). These readings charge
`feature.construction-loft-assumed`. End kinds that hold another value or that
disagree, and a value that does not read, mark the feature members unstated and
charge `feature.construction-loft-unread`. A surface with fewer than two
sections that are stated sketches stays unresolved with the same code.

An extruded surface, a lofted surface and an intersection curve add no design
body and change none.

### 12.2 Body entries of PartsLiteData

The root stream `PartsLiteData` holds entries. An entry starts with the ASCII
bytes `QQQQ` and a `u32` value. All integers are little-endian. A body entry
with the value 8 has this layout.

| Offset | Field |
| ---: | --- |
| 0 | ASCII `QQQQ` |
| 4 | `u32` `8` |
| 8 | `u32` flag word |
| 12 | `u32` |
| 16 | `u32` entry kind: `1` first design body, `2` construction body, `15` design body added after the first |
| 20 | `u32` body identifier |
| 24 | `u32` entry ordinal |
| 28 | `u32` feature name count `n` |
| 32 | feature name: `n` UTF-16LE code units, ending with one NUL code unit |

The feature name is an internal name of the feature that created the body. The
entry continues after the feature name. Offsets below count from the end of
the feature name, `32 + 2n`.

| Offset | Field |
| ---: | --- |
| 76 | `u32` body name count `k` |
| 80 | body name: `k` UTF-16LE code units, without a NUL code unit |

The body name changes when the body is renamed; the feature name does not.

An entry with the kind `4` states a copy of an occurrence body in an embedded
document (§9.17). Its body identifier is at offset 20, and the fields after
the feature name have other offsets. The decoder does not read it.

The entry kind agrees with the role number of §12.1: kinds 1 and 15 for role
number 86 and kind 2 for role number 96. A sheet-metal body is a design
body. The body identifier equals the first value
of the REAL_VALUES node of the body's role attribute. The entry ordinal equals
the second value of that node. An entry of another kind, and an entry whose
feature name does not fit in the stream, is not a body entry.

Bit `0x0800` of the flag word is set while the body is displayed and clear
while it is hidden. Bit `0x00100000` is clear in the entry of a body whose
features are all suppressed; that entry has no ordinal field, its name count
is at offset 24, and it is not read as a body entry. No other bit of the flag word changes with the display
state. The state is the same for a construction body and for a design body.

A body entry with the value 4 is an older body entry:

| Offset | Field |
| ---: | --- |
| 0 | ASCII `QQQQ`, older entry |
| 4 | `u32` `4` |
| 8 | `u32` flag word of the older entry |
| 12 | `u32` older entry kind: `1` design body, `2` construction body |
| 16 | `u32` body identifier of the older entry |
| 20 | `u32` older feature name count `n` |
| 24 | feature name: `n` UTF-16LE code units, ending with one NUL code unit |

The body identifier equals the first value of the REAL_VALUES node of the
body's role attribute. A role string without the `Type` suffix states no role
number (§12.1). The role of such a body is the kind of its older entry; this
reading charges `body.role-assumed`, and a construction body also charges
`body.construction`. The decoder reads bit `0x0800` of the older flag word as
the display state, by analogy with the current entry, and charges
`body.display-assumed`. Bit `0x00100000` is not a condition for an older
entry. No body name is read from an older entry. An older entry whose kind is
neither `1` nor `2`, or whose feature name does not fit in the stream or does
not end with NUL, is not a body entry. The target rules below apply to older
entries in the same way as to current entries.

The target of a Boolean feature or a hole is all bodies in the input state
when that state has one design body.
The decoder states this target when no feature is rolled back and one of these
conditions holds:

- The stream has one body entry and its kind is 1.
- The stream has no body entry, and the primary partitions (§10) store one
  body, in one region, without the construction role.

The creator is the first active listed feature that can change a body. It is a
protrusion, base tab, base contour flange or part copy (§6.6). The number of
bodies that a part copy makes is unread. A step after a part copy has one input
body only when that step and each later feature keep the body count up to the
final state. The feature name of a body entry
is not the item name of a listed feature (§4.3) and does not find the creator.
A design body can have disconnected regions and has one body entry, so a cut
that divides a body does not add a design body. A cut, hole, thin wall, round
or chamfer thus keeps the number of design bodies. The effect of a later
protrusion or pattern on that number is not proved: the step after it has one
input body only when each following feature keeps the number, up to the final
state. A feature with an unread effect on bodies has the same result. A suppressed feature does not
change the count, and its target is the design body at its position.

One design body record (§12.3) also states a target. An active Boolean feature
or hole that the record lists takes that body when all of these conditions hold:

- The first listed feature that can change a body is a protrusion, base tab,
  base contour flange or part copy, and it is the creator of the record.
- Each later listed feature has a known effect on bodies.

This reading assumes that no earlier pattern, protrusion or part copy made a second body at
the position of the feature. It charges `feature.boolean-target-assumed`.

An older document can store no body record (§12.3). When no feature is rolled
back and its stored bodies meet one of the two conditions above for one design
body, an active Boolean feature or hole takes that body when all of these
conditions hold:

- The first listed feature that can change a body is a protrusion, base tab or
  base contour flange, and it is before the feature.
- No listed feature has an unread effect on bodies.

This reading assumes that each earlier protrusion and pattern joined that body.
It charges `feature.boolean-target-assumed`.

When the stored bodies do not establish one design body, the decoder reads
the body records (§12.3). Each record lists the extruded cutouts that change
its body, for closed and open profiles. A cutout that changes two bodies is
in both lists. A design body record whose creator is an active protrusion,
base tab or base contour flange states that the creator makes a new body.

When no feature is rolled back, targets read as follows:

- A readable cutout slot (§6.1) selects the bodies it names. Each selected body
  has one design body record. At least one record lists the cutout, and each
  record that lists it belongs to a selected body.
- A zero target slot selects the bodies whose records list the cutout. No
  later active feature has an unread effect on bodies.
- Each selected body's creator is an active body-creating feature before the
  cutout. Each target is the result of that creator, with the stored body
  identifier as its native name.

The second rule also applies to a hole or another Boolean feature whose
operand position has no stated reading. This assumes that its record lists
targets in the same way as an extruded cutout. A later pattern or a later
protrusion without its own body record also makes that reading an assumption:
it can merge bodies. A selected body whose record does not list the cutout
is assumed to remain a target. Each such reading charges
`feature.boolean-target-assumed`.

An unreadable cutout slot or selected-body proxy leaves the target unread.
Conflicting records, a selected body without a record, an absent listing,
a selected body whose record states no creator object,
or a target whose creator is not active before the feature have the same
result. The decoder charges `feature.boolean-target-unread`. It also charges
this loss when a cutout has no readable body record set. The cutout keeps
its readable profiles, extent and cut operation. One-body target proofs
above keep their stated reading.

### 12.3 Body records of CLSID_JMPartOwner

A `CLSID_JMPartOwner` object that owns bodies holds a `u32` count `N` at
offset 33. For `N` greater than 0, `E` is `59 + ceil(N / 8)`.

From offset `E`, `N` blocks of 16 bytes follow. Each of the first `N - 1`
blocks is an entry: a feature object identifier, four bytes, the owner object
identifier, and the feature object identifier again. The four bytes
are `2c 04 04 01` for a `CLSID_JMGroup` object and `2c 04 02 01` for another
object. The last block is the GUID `{92DD9660-37B4-11CE-AB4F-08003601C6EB}`. The
`u32` body record count `c` is at offset `E + 16N + 399`, and the first body
record starts at offset `E + 16N + 403`. The records follow one another; the
`u32` value 15 follows the last record. Synchronous owner objects can also end
with the `u32` value 31. A record set with another record header, flag, or end
value does not read.

A record starts with this header. All integers are little-endian.

| Offset | Field |
| ---: | --- |
| 0 | `u8` flags: bit `0x01` set while the body is displayed |
| 1 | `u8` `0` |
| 2 | `u8` kind: `1` design body, `2` construction body |
| 3 | `u8` marker: `0x84` and the optional bits `0x02`, `0x08` and `0x10` |
| 4 | `u32` record form |

When bit 31 of the record form is set, 8 zero bytes follow the header. When it
is clear, they are absent. The record tail follows. Offsets count from the
start of the tail.

| Offset | Field |
| ---: | --- |
| 0 | `u32` body identifier |
| 4 | `u32` style: `0`, or bit 31 set and the style index in the low bits |
| 8 | `u8` `1` |
| 9 | `u32` identifier of the feature object |
| 13 | `u32` feature count `m` |
| 17 | `m` `u32` feature object identifiers |

The bytes from tail offset 8 have two other forms. In a construction record or
a design record with marker `0x9c`, byte 8 can be `2`. A `u32` byte count and
that many ASCII bytes then replace the identifier at offset 9. Byte 8 can also
be `7`. The `u32` at offset 9 is then the identifier of the source body of this
body, and not of a feature object.

A design record with marker `0x9c` describes a body that a part copy made. Its
creator text can be two unsigned decimal `u32` numbers separated by `+`.
The decoder assumes that the first number is the creator feature identifier,
only when the feature list of the record holds that identifier. The second
number has no stated meaning. A result body or saved-body selection that uses
this reading charges `feature.part-copy-assumed`. A Boolean target that uses
it charges `feature.boolean-target-assumed`. Other creator texts state no
creator identifier.

The bits of the marker and of the record form add these fields:

1. When marker bit `0x02` is set, a `u32` count and that many `u32` body
   identifiers come before the feature count. These are the bodies that the
   features of this body absorbed.
2. The feature count and the feature object identifiers follow.
3. When marker bit `0x08` is set, a `u32` byte count and that many ASCII bytes
   follow. They are the name of an identifier function.
4. When bit 0 of the record form is set, a `u32` count and that many UTF-16LE
   code units without a NUL follow. They are the body name.
5. The `u32` body ordinal follows.
6. When marker bit `0x02` is set, a `u32` group count follows. Each group is a
   `u32` feature object identifier, a `u32` count and that many `u32` body
   identifiers. The feature of a group absorbed the bodies of the group.

The bodies of all groups are the bodies of field 1. A record with a difference
between the two does not read. Marker bit `0x10` adds no field.

The feature object identifiers name the features of the body. In a document
with one design body, the list of that body holds its protrusions, cutouts,
holes, rounds and chamfers. It does not hold a `CLSID_JMGroup` object. With
two design bodies, each cutout is listed only by the bodies that it changes
(§12.2).

The low byte of the record form is `0x0c` for the first design body and for a
closed construction body, `0x0d` for a design body added after the first,
`0x14` for an open construction body, and `0x10` for the record of the base
coordinate system.

Bit `0x20` of the flags byte is set in the first record of a document with
two or more design bodies. The display bit and bit `0x0800` of the flag word
of the §12.2 entry with the same body identifier hold the same state. The
feature object is the object that created the body: of class
`CLSID_JMConstruction` for kind 2 and of class `CLSID_JMPart` for kind 1. A
document with `k` construction bodies holds `k` such objects. A sheet-metal
body is a design body. The body ordinal equals the number in the default
name of the body: `Design Body_<ordinal>` for kind 1 and `Curve Body_<ordinal>`
for kind 2. A record can store the ordinal without a name.

A document with the older class `PartObject` (§4.2) has another form of the
owner object. When an older owner stores body records, `N` and `E` are as above.
The first body record of an older owner starts at offset `E + 16N + 410`. The 11
bytes before it are `01 00 01` and eight zero bytes. The records follow one
another, and the `u32` value 15 follows the last record. Other data follows the
value 15. The position of a record count is not known.

An older body record starts with these fields:

| Offset | Field |
| ---: | --- |
| 0 | `u8` flags |
| 1 | `u8` value `0` |
| 2 | `u8` body kind: `1` design body, `2` construction body |
| 3 | `u8` marker: `0x06` for a design body, `0x05` for a construction body |
| 4 | `u32` identifier of the creator object |
| 8 | `u32` style of the body |
| 12 | `u8` value `1` |
| 13 | `u32` identifier of the creator object again |

The creator object is the feature object that created the body. In the record of
a design body, two `u32` words of value 1 follow. In each record, a `u32` feature
count `m` and `m` `u32` feature object identifiers come last. The list of a design
body also names the feature objects that a mirror or a pattern created. The
decoder does not read the records of an older owner when a field with a stated
value has another value.

An older owner can also store no body record. Its last counted function name is
then `JMPartOwnerTransFunction` with one zero byte. The object ends 68 bytes after
that zero byte. The first four of these bytes are the `u32` value 2. An older owner
that stores body records continues after these 68 bytes.

## 13. Document version declarations

The root streams `Versions`, `DocVersion2`, and `BuildVersions` carry document
version declarations. These declarations and the kernel schema token occupy
separate streams. The kernel token declares the embedded node grammar.

A navigator that lists items without feature data reports `feature.storage-unread`. Unknown or absent body roles retain design geometry and report `body.role-assumed`. A present, empty, or unreadable `PartsLiteData` stream reports `body.display-unread`. Each §12.2 entry stores an internal feature name and a separate body name; the body name changes when the body is renamed, while the feature name does not (§12.2). The decoder assigns the `PartsLiteData` body name. It reports `body.name-assumed` (DR-4065C) unless the body record of §12.3 states the same name, as text or as the ordinal of a default name.

## 14. Drawings

### 14.1 Drawing document

A `.dft` drawing uses the compound container of §1 and the PSM storage of §3.
The directory entries `JSitesList`, `PSMroots`, and
`JDraftViewerInfo/JDraftDocumentInfo` identify a drawing by content.
Its drawing classes include `JSheets Object`, `JSheet Object`, `SheetView`,
`CLSID_JSheetGroup`, `CLSID_JBackgroundSheetWrapper`, `CLSID_JDrawingView3d`,
`CLSID_ViewTable`, and `View Set Object`.

### 14.2 Sheets

A `JSheet Object` stores sheet data. Its object references include drawing
content: background wrappers, drawing views, lines, text boxes, and balloons.
Sheet objects also represent backgrounds, the 2D model, and view sections.

The sheet dimension pair stores height followed by width as little-endian
`f64` values in metres. The pair occupies 16 bytes. Relative to the start of
the dimension pair, the fields are:

| Offset | Field |
| ---: | --- |
| 0 | `f64` height in metres |
| 8 | `f64` width in metres |

The dimension pair has a variable position in the sheet object. In a working
sheet, the initial sequence of four-byte object references starts at object
offset 8. It includes the background wrapper and drawing content. If `E` is
the offset immediately after this sequence, the dimension pair starts at
`E + 110`.

A sheet name has a four-byte little-endian `u32` count immediately before
its UTF-16LE text. The count gives the number of UTF-16 code units. Relative
to the start of the name frame, the count is at offset 0 and the text starts
at offset 4. The name frame has a variable position relative to the dimension
pair. Name frames occur in working, background, 2D model, and view-section
sheet objects. The count delimits the text; a trailing NUL is optional.

The reference sequence ends with a zero `u32` at `E`. A value of
`0xffffffff` inside the sequence is an empty reference slot. The word at
`E + 4` selects the prefix form: zero has dimensions at `E + 20`; one has
dimensions at `E + 110`. The zero form holds the 2D model sheet. The one
form holds working, background, and view-section sheets. The bytes between
this selector and the dimensions contain an opaque property block.

Let `D` be the dimension-pair offset. A byte at `D + 48` selects the
name prefix. Zero puts the name count at `D + 57`. One inserts an
18-byte extension and puts the name count at `D + 75`. This selector
is independent of sheet kind. The same working-sheet group can contain
both forms. A rename changes the counted text. The fields after the text
move by twice the change in code-unit count.

The fixed layouts are in [the layout table](../layouts/solidedge.md#sheet_dimension_pair)
and [the name header table](../layouts/solidedge.md#sheet_name_header).

### 14.3 Sheet list and order

`JSheets Object` stores a background-sheet list followed by a view-section
sheet list. Each list has a little-endian `u32` count followed by that many
four-byte sheet references. The background count is at object offset 12;
its four references start at offset 16. The view-section count is at offset 32;
its references start at offset 36. The view-section list has one entry per
view-section sheet. A sheet collection also stores sheet references at a
five-byte stride, in collection order. Each entry has a little-endian
`u32` sheet reference at offset 0 and a zero byte at offset 4. The zero
byte is shared by working, background, 2D model, and view-section sheets.
The counted background and view-section lists identify those sheet kinds.
The later model singleton identifies the 2D model sheet. Removing a drawing
view removes its view-section sheet and its entries in both collection lists;
the view-section count can be zero.

`CLSID_JSheetGroup` stores working sheets in tab order. Its little-endian
`u32` count is at object offset 8. The four-byte sheet references start at
offset 12. Each reference position gives the one-based sheet number.
Collection order and tab order are separate orders.

`View Set Object` has its own object identity at offset 4 in the PSM frame,
a sheet reference at offset 8, a zero word at offset 12, a word with value
1 at offset 16, and a `SheetView` reference at offset 20. Each word is a
little-endian `u32`.

The fixed prefix is in [the layout table](../layouts/solidedge.md#sheet_collection_prefix).

### 14.4 Drawing views

The drawing view class is `CLSID_JDrawingView3d`.
A working sheet owns each view that its initial object-reference list names.
Exactly one working sheet list names each owned view. Repeated references
in one list name one owner. The view position uses that sheet's coordinate
frame. The decoder charges `drawing.view-owner-unread` when no working
sheet list or more than one working sheet list names the view; the note
states which condition applies.

The unshifted view prefix stores identity diagonal values at body offsets
50, 82 and 114. These values select the most likely unshifted reading;
the shifted prefixes use counted UTF-16LE strings.
The unshifted view body stores little-endian `f64` sheet x and y positions
in metres at body offsets 122 and 130. The scale factor at body offset 146
is drawing size divided by model size. The later numeric fields at body
offsets 267, 275 and 283 have unresolved meanings and can differ from the
position and scale fields.
These offsets exclude the eight-byte PSM frame. Sheet positions use the
sheet coordinate frame. The scale factor is dimensionless.

The view header stores a kind byte at body offset 1 and a related kind
word at offset 9. Ordinary and auxiliary views use kind 1 or 2 and word 0.
Detail views use kind 5 and word 7; section views use kind 4 and word 6.
The byte at offset 29 varies with the view and does not select the shift.
A little-endian u32 at offset 30 counts label bytes, including the UTF-16LE
terminator. The label starts at offset 34. Its byte count is 0 for the
unshifted prefix. The label is a counted UTF-16LE string. A second u32 follows
the label and counts the scale-text bytes, including the terminator.
Both byte counts are even. The scale text is a counted UTF-16LE string.
The numeric base follows the scale text and four unresolved bytes.
It is at 42 plus the label byte count plus the scale-text byte count.
Relative to this base, the identity diagonal is at 0, 32 and 64, sheet x
and y are at 72 and 80, and scale is at 96. The identity diagonal confirms
the assumed numeric reading. The unshifted form has a scale-text byte count
of 8. The kind fields describe the view kind independently of string lengths.

The shifted numeric fields have the same units as the unshifted fields.
The prefix body length does not select the label or the numeric offsets.

The unshifted view stores its sheet rotation as a little-endian `f64` at
body offset 365, in radians. Positive angles turn counterclockwise.
This angle belongs to the sheet placement;
it does not give the model-axis frame. The decoder reads the angle when
the numeric base is at body offset 50. It leaves rotation absent for other
prefixes, truncated angle fields and non-finite angles, and charges
`drawing.view-rotation-unread` when the numeric prefix is readable.
The principal-view code and the model-axis frame remain unresolved.
The projection-angle control has no established field.
Model document text occurs in `CLSID_JModelOccurrence`. A text match does
not establish a persistent view-to-model reference. The decoder keeps
`drawing.view-model-unread` until the reference chain is established.

The `JPrefPersist` property `JDV_ThirdAngleProjectionOnOff` stores the
projection-angle preference. Its record starts with a `u32` name byte count,
a UTF-16LE name and zero padding to that count. The name includes its
terminator. The following value suffix has this layout:

| Offset | Field |
|---:|---|
| 0 | `u32` property identifier |
| 4 | `u32` property flag |
| 8 | `u32` value type, `6` for the projection preference |
| 12 | `u32` value, `0` for first angle and `1` for third angle |

The decoder applies the document preference to working sheets and charges
`drawing.view-projection-assumed`. A conflicting or invalid preference leaves
the sheet projection unstated and charges `drawing.view-projection-unread`.

A `CLSID_JDraftTypedRelation` connects a model occurrence to a view through
class-qualified object references. Its body has this layout:

| Offset | Field |
|---:|---|
| 0 | 16 unresolved bytes |
| 16 | `u32` source object reference |
| 20 | `u32` target object reference |
| 24 | 4 unresolved bytes |

A source of class `CLSID_JModelOccurrence` and a target of class
`CLSID_JDrawingView3d` bind that view to the model occurrence. Repeated
relations to the same occurrence name one model. Distinct model occurrences
for one view leave its model binding unresolved.

The `CLSID_JModelOccurrence` body starts with 16 bytes followed by a `u32`
`JSite` reference at offset 16. The site stream `JSite<ID>/\x01Ole` stores
the referenced document moniker with the grammar in §9.3. The drawing view
shows the external product definition for this site. The decoder preserves
a model binding whose moniker is unread and charges
`drawing.view-model-unread` for the absent document path.
### 14.5 Drawing dimensions

`CLSID_JDim` stores a little-endian u16 type selector at body offset 0.
Selectors 257, 258, 259 and 261 select linear, radius, angular and diameter
values. Aligned distances use the linear selector. The radius body has a
four-byte shorter prefix.

The dimension numeric base is 156 plus 38 times the u32 reference count
at body offset 136. Subtract four from both fixed offsets for radius.
The shortened linear prefix stores the reference count at body offset 116,
the member reference at 120, and the reference entries from 136. Each entry
has the same 38-byte size. Its numeric base is 136 plus 38 times the count.
The decoder selects this prefix when the current prefix count exceeds the
remaining reference capacity and the shortened prefix has a nonzero bounded
count and a positive finite measured value. This selection charges
`drawing.dimension-assumed`. The shortened prefix text-offset locations
remain unresolved. Its second definition point is an f64 pair at numeric
base plus 101 and 109. The first definition point uses the anchor pair.
The decoder retains the second point as native options
`dimension-end-x` and `dimension-end-y`, in sheet metres.

The measured f64 is at the numeric base. Lengths use metres; angles use
radians. The secondary f64 is at base plus 89 for linear and angular
records, and base plus 65 for radius and diameter records. Linear secondary
values store the display length; radius secondary values store the radius;
diameter secondary values store the radius. Angular secondary semantics
remain unresolved. The decoder retains the secondary value in source units.
The measured value supplies the PMI nominal with
`drawing.dimension-assumed`. This assumption also marks unread
presentation fields. A unique sheet reference-list owner supplies a drawing
placement with absent position and rotation. This sheet attachment does not
select an owning view. Missing or multiple owners
charge `drawing.dimension-owner-unread`. Unread fields charge
`drawing.dimension-unread`.

Anchor coordinates are two f64 fields at numeric base plus 16 and
24. Linear anchors store the first picked endpoint in absolute sheet metres.
Angular anchors store an endpoint of the first line. Radius and diameter
anchors store the circle centre in the same frame. A view
translation changes these coordinates; a text translation leaves them fixed.
The decoder retains them as `solidedge:dimension-anchor-x` and
`solidedge:dimension-anchor-y` native real options in source units.

Key points are sheet coordinates. A view translation moves the picked
endpoint by the view displacement. No f32 or f64 field in the body stores
the text centre or the dimension-line position. Solid Edge computes them
from the picked geometry and the text style.

The text offset is two f32 fields at body offset 63 and 67. They store the
text translation from the computed text position along the sheet x and y
axes, in metres. A translation along x changes only offset 63 and sets bit
3 of body byte 5. The y field position follows from the x field and is not
confirmed by a y translation. The decoder retains the fields as
`solidedge:dimension-text-offset-x` and `solidedge:dimension-text-offset-y`
native real options in source units and charges
`drawing.dimension-text-offset-assumed`. The radius prefix shift position is
unresolved, so the radius text offset is unread and charges
`drawing.dimension-unread`. The absolute text position remains unread.

The dimension member reference is a u32 at body offset 140, or 136 for
radius. It names a `CLSID_JMembassy` object in the same cluster. A reference
entry can name a second member association at entry offset 22. Angular
records name the member association of the second line there. The decoder
reads the header member first, then the entry members in entry order.

The member association list has a form byte 1 at body offset 5, a u32 entry
count at offset 6, and 9-byte entries from offset 11. Each member entry
stores a u32 member, the tag byte 0x10, and a u32 target. The view member
association is the `CLSID_JMembassy` object with an entry whose member is
the dimension member association. The target of that entry is a
`CLSID_EdgeBroker`. A drawing view stores the same entry grammar at its
numeric base plus 244: form byte 3, a u32 count, one unresolved byte, then
entries from base plus 250. Form 2 stores no list. Each view entry names a
view member association and a `CLSID_ViewTable`. The drawing view that lists
the view member association owns the dimension.
An invalid member-entry tag skips that entry. A truncated list retains its
complete entries. Both cases charge `drawing.member-list-unread`. An unread
list header charges the same loss.

The edge broker stores a u32 model occurrence reference at offset 73, a u32
identifier count at offset 78, and the u32 model identifiers from offset 82.
The model identifier equals the model identifier of the view-table record
that draws the attached curve. It names the attached model edge.

The decoder sets the dimension measuring view to the owning view. It adds
one view-element target per model identifier, in member order. A
class-qualified direct view-table reference selects the curve table for
attachment. Match the primary record model identifier to the edge broker
identifier within the owning view.
Count decoded curves, including each segment of a segmented conic, from
zero in primary record order. A single matching curve supplies the PMI
view-element curve index. Multiple matching curves, an unread primary
sequence or an absent direct table reference retain the model identifier
as a native integer name and charge `drawing.dimension-target-assumed`.
A member association that no unique view member
association names, a target that is not an edge broker, or a broker without
identifiers charges `drawing.dimension-target-unread`. A view member
association that no unique drawing view lists, or members in different
views, charge `drawing.dimension-view-unread`.

### 14.6. View curve tables

The view curve table stores a counted list of curve groups in
`CLSID_ViewTable`. The layout tables define the counts and record fields.
The prefix stores three model-box half-extents in model axes, then two
three-component vectors in model axes: direction from the model toward the
viewer and view X direction. Each vector has unit length and the vectors
are orthogonal. The decoder accepts length error and absolute dot product
up to 1e-9. It transfers both vectors to the drawing view. An absent,
truncated or invalid block charges `drawing.view-direction-unread` and
`drawing.view-x-direction-unread`.

After the vectors, 10 unresolved bytes precede the `u32` count of prefix entries.
Each prefix entry has 33 bytes. Its fields remain unresolved.
The curve group list follows the prefix entries: one unresolved byte and the
`u32` group count. A part view has one group. An assembly view can have one
group for each part occurrence.

A curve group starts with an unresolved `u32` group reference, an all-ones
`u32` marker and the `u32` primary record count. The primary records follow,
then the `u32` secondary record count and the secondary records.
Two zero words and a pair count follow, then eight bytes for each pair and one
zero word. The next group starts at the next byte. The zero words and the pairs
remain unresolved. A nonzero value in one of these words before the last group
ends the readable sequence.

Each primary record ends with its u32 model identifier.
A line record has kind `0x67`, origin coordinates, unit direction, start and
end parameters, one flag byte and a model identifier. Its endpoints are the
origin plus the unit direction times each parameter. The unsegmented line record has a fixed length. A secondary counted
sequence follows the primary sequence. Each secondary entry has a curve
record and two selector bytes. These bytes can resemble extra line scalars
when the count and entry boundaries are ignored. The model identifier can name a face for a silhouette.

Kind `0x73` stores an ellipse: centre, major radius, major-axis rotation in
radians, ratio of the second radius to the first, and flags. Ratio 1 selects a
circle. A ratio above 1 makes the second axis the major axis. Its byte
42 is the final curve selector. Selector 6 selects one arc for each interval,
and each other value selects a complete curve. Full conic parameters start at
zero and end at one turn.
Kind `0x74` stores the same conic fields, a flag, start and end parameters,
a flag and a model identifier. The conic-header flag selects clockwise
travel for zero and counterclockwise travel for one. An end parameter across
the zero-angle boundary is unwrapped in that direction. The intermediate
parameter selects the circular arc sweep.

Kind `0x7f` stores a pole count, pairs of pole coordinates, a `u32` weight
word, the weights, a knot count and expanded double knots. A zero weight word
selects a polynomial spline without weights. Weight word 1 precedes one
positive double weight for each pole. The decoder reads another nonzero word
in the same way and charges `drawing.curve-assumed`. The tail stores an auxiliary double,
flags, order, polynomial selector, closed selector and model identifier.
Degree is order minus one. The tail selector `polynomial` is 1 in both weight
forms. Another selector value remains unread. The closed selector selects the periodic
NURBS admission route with an assumption loss.
Coordinates and lengths use view-local metres before placement and scale.
IR drawing curves use millimetres.

A `CLSID_JDraftTypedRelation` (§14.4) with a source of class
`CLSID_ViewTable` and a target of class `CLSID_JDrawingView3d` selects the
curve table of that view. When no unique relation names the view, a
class-qualified direct reference from the drawing view can select the table,
and the decoder charges an ownership assumption. If both are absent and
document counts match, the decoder pairs tables and drawing views in
object-index order. This route charges `drawing.curve-owner-assumed`. The view
takes its direction and X direction from the same table. Unequal counts leave
the curves unattached and charge `drawing.curve-owner-unread`.

Curves attach also when the view position or scale is unread. The view fields
charge their own loss codes.

A record of unknown kind or invalid content does not state a usable length. The
decoder skips it when
an offset in the following 4096 bytes starts the other declared records of the
group and the group then reads to its end. A record or a group header must
follow the offset: a further record of the same list, a secondary record after
the primary list, or the next group header with its marker and a primary count
that fits the remaining bytes. Zero words alone are not sufficient.
`drawing.curve-unread` counts the skipped records. When no such offset exists, that record ends the readable
sequence.
The remaining declared entries are counted as skipped. Auxiliary fields and selector semantics charge an assumption loss. Model edge identifiers have no IR drawing curve
identity field and produce a separate loss.

The final curve selector precedes the model identifier. It has the same values
in primary and secondary records:

| Selector | Display |
|---:|---|
| 1 | drawn, visible edge |
| 2, 3 | drawn, hidden edge |
| 4, 10, 11 | not drawn |
| 6 | one selector for each interval |

The difference between 2 and 3 and the reasons for 4, 10 and 11 remain
unresolved. The decoder charges `drawing.curve-assumed`. Selector 6 replaces
the identifier with a segment count, one display byte for each interval,
internal parameter boundaries and the identifier. The count is at least two. A
display byte has the values of the table, or zero for an interval that is not
drawn. A line uses its stored start and end parameters. An arc uses its angular limits.
A spline uses its active knot interval. An undrawn curve or interval keeps its
geometry with an undrawn state.
Spline intervals use knot insertion at both boundaries and retain their
polynomial geometry.

When display segments are unread and the base curve record is readable,
the decoder retains that geometry and record boundary. This fallback charges
`drawing.curve-segments-unread`.

### 14.7 Drawing annotation text

Offsets in this section are object offsets.

A `CLSID_JTextBox` object is a text box.
Two `f64` at object offsets 8 and 16 are the x and y of the text box
in the frame of its sheet, in metres.
The `u32` at offset 24 is the count of UTF-16LE code units
of the text, which starts at offset 28 with no terminal NUL. Let `E` be the
end of the text. The `f64` at `E + 5` and `E + 13` are the width and the
height of the box in metres.

A `CLSID_JBalloon` object is a balloon.
The `u16` at offset 65 is its count of UTF-16LE code units
in the form that has one; the text starts at offset 67, and the count
includes a terminal NUL. No field that names this form is known. The decoder
applies offsets 65 and 67 to every balloon and reads a text only when the
counted units end at a NUL and hold no other NUL. It charges
`drawing.annotation-assumed` for the form. A balloon whose units do not end
in this way is not stated, and `drawing.balloon-unread` counts it.

A working sheet names its text boxes and balloons in its reference sequence
(section 14.2). The decoder states each of them as a note or a balloon on that
sheet, with the position of a text box. `drawing.annotation-assumed` marks the
reading of the text and the position. The rotation, text height and leader are
not read, nor is the position of a balloon.

Text boxes and balloons that reach no working sheet are not stated.
`drawing.note-unread` and `drawing.balloon-unread` count them, and also report
a text that does not read.

A background wrapper stores its sheet reference at object offset 8.
A working sheet can name a `CLSID_JBackgroundSheetWrapper` in its initial
reference sequence. Its target must be a `JSheet Object`. The decoder adds
the target sheet's annotation references to those of the working sheet.
The wrapper prefix supplies no numeric transform. The decoder assumes that
the background preserves the working sheet frame and charges
`drawing.annotation-assumed`. An annotation of a background sheet is stated
once on each working sheet that shows the background. An annotation that more
than one working sheet lists directly stays counted and is not placed. A layer
membership list states no sheet ownership.

Property text remains unread as a displayed string. A property expression
must not be substituted for its evaluated display value. Balloon positions
and leader endpoints remain unresolved; a pair of finite numbers alone does
not establish a sheet point.


## 15. Sheet metal

### 15.1 Variable table

The stream `CustomPropertyVariableInfo` lists the document variables that
the software defines. It starts with a `u32` record count `n` and a `u32`
version `1`. `n` records of 24 bytes follow:

| Offset | Field |
| ---: | --- |
| 0 | `u32` key |
| 4 | `u32` index |
| 8 | `u32` identifier of the cluster-0 `Double Value Object` that holds the variable |
| 12 | `u16` unit type: `1` length in metres, `16` density, `58` unitless |
| 14 | `u16` zero |
| 16 | `f64` value, equal to the value of the referenced object |

The key is `(id << 24) | group`, where `group` is `2` for physical-property
records (`id` `1` density, `2` accuracy, `3` weld-bead density) and `0` for
sheet-metal rule records (`id` `4` to `13`). The `index` field stores the
table row index, which is independent of the key. A part document (`.par`)
lists the density and accuracy records. A sheet-metal document (`.psm`) lists
those records together with the sheet-metal rule records (`4` to `10` or `4`
to `13`). Group `0` records with identifiers `1` or `14` to `255` are validated
for record layout and finite value and then ignored by the sheet-metal rule and
density readers. A record with an unknown key, unit type, object or value, and
the second record of a known key, are left out alone, and
`sheet-metal.rule-unread` names them. The decoder states no density when the
density record does not read. An assembly
document lists no record or only the weld-bead density record. The key
identifiers are:

| Key id | Group | Variable |
| ---: | ---: | --- |
| 1 | 2 | density in kilograms per cubic metre (§2.3) |
| 2 | 2 | accuracy |
| 3 | 2 | weld-bead density |
| 4 | 0 | material thickness |
| 5 | 0 | bend radius |
| 6 | 0 | relief width |
| 7 | 0 | relief length |
| 8 | 0 | neutral factor |
| 9 | 0 | minimum arc length |
| 10 | 0 | deviational tolerance |
| 11 | 0 | bend deduction |
| 12 | 0 | bend allowance |
| 13 | 0 | bend method: `0` neutral factor, `1` bend deduction, `2` bend allowance |

The referenced object of a variable also stores the variable name as
UTF-16 text. The neutral factor is the K-factor: the distance of the neutral
surface from the inside of a bend, as a fraction of the thickness.

The decoder states a positive relief width as the relief width of the rule and
a positive relief length as its relief depth, because the relief length is the
extent of the notch across the edge (§15.3). A relief width or a relief length
of zero has no field in the relief of the IR. The decoder keeps it as a native
option of the rule and adds `sheet-metal.relief-unstated`.

The bend method selects the variable that sets the flat length of a bend:
method `0` the neutral factor, method `1` the bend deduction and method `2`
the bend allowance. In neutral-factor-only tables that store records `4` to
`10` without bend deduction (`11`), bend allowance (`12`), or bend method
(`13`), the neutral factor (`8`) supplies the rule's `KFactor` bend allowance.
The three variables keep their values under every
method. The bend method and the three values do not depend on a flange angle
or the material thickness. The referenced object of the bend method stores the
UTF-16 text `0=Neutral Factor; 1=Bend Deduction; 2=Bend Allowance`.

A bend of inside radius `r` in material of thickness `t` and bend sweep
angle `theta` (radians) has the outside setback `ossb = (r + t) * tan(theta / 2)`.
The bend sweep angle is 180 degrees minus the flange angle, the angle between
the flange and the tab. Let `a` and `b` be the lengths of the two faces that
meet at the bend, each measured on the outer surface to the intersection of the
two outer surfaces. The flat length `L` along the bend direction is
`a + b - 2 * ossb + B`, where the flat length `B` of the bend zone is:

| Method | `B` |
| ---: | --- |
| 0 | `theta * (r + K * t)`, with `K` the neutral factor |
| 1 | `2 * (r + t) - D`, with `D` the bend deduction |
| 2 | the bend allowance |

The decoder states method `0` as the `KFactor` allowance of the rule, and
methods `1` and `2` as an equation of the flat length `B` over every bend sweep
angle. When the table lists no value of the selected method, the rule states no
allowance and `sheet-metal.bend-method-unread` reports it.

### 15.2 Base tab

A `CLSID_JMPart` feature with function `JMBaseTabFunction` stores its
profile at the §5.3 position, the identifier of the material-thickness
variable object (§15.1) 100 bytes after the end of its function name, and a
side `Double Value Object` 128 bytes after the end of its function name. When
name end + 60 holds a list header (`0x80000010`, count `n`, `0x80000000`), `n`
profiles lie at `72 + 20 * k`, thickness lies at `100 + 20 * (n - 1)`, and side
lies at `128 + 20 * (n - 1)`. When name end + 60 holds a single-slot header
(`0x10`, `0x80000000`), the profile lies at `68`, thickness at `96`, and side
at `124`.
The base tab is a flat sheet of the material thickness over the region of
its profile. Side `2` puts the material along the profile normal `A`
(§5.1) and side `1` against it.

A `CLSID_JMPart` feature with function `JMTabFunction` uses the same counted
profile list header at name end + 60, with a side scalar at `100 + 20 * (n - 1)`
and a thickness `Double Value Object` at `128 + 20 * (n - 1)` (swapped relative
to `JMBaseTabFunction`). The side meaning is not settled: the decoder states
`SheetMetalKind::Wall` with `side` unstated, retains the side scalar as native
option `solidedge:tab_side_code`, and charges `sheet-metal.tab-assumed`.

A `CLSID_JMPart` feature with function `JMInsertBendFunction` stores a
single-slot profile containing one `CLSID_JLine2d` at name end + 68, thickness
at + 96, option codes at + 124, + 152, and + 180, inside radius at + 208,
deflection angle (`CLSID_JDim`) at + 236, neutral factor at + 264, and an
unread scalar at + 284. The decoder states `SheetMetalKind::Bend` with
`RadiusSide::Inside` and charges `sheet-metal.insert-bend-assumed`.

### 15.3 Flange

A `CLSID_JMPart` feature with function `JMMultiFlangeFunction` stores these
object identifiers after the end of its function name (§4.2):

| Bytes after the name | Object |
| ---: | --- |
| 40 | the `CLSID_JMPart` feature that precedes this flange in the part |
| 72 | the `CLSID_JMTopologyProxy` edge selection (§7.6) |
| 100 | `CLSID_JDim` flange length |
| 128 | `CLSID_JDim` entered angle |
| 156 | `Double Value Object` material thickness, the document variable of §15.1 index 4 |
| 184 | `Double Value Object` extent kind |
| 212 | `Double Value Object` material side |
| 240 | `Double Value Object` side |
| 268 | `Double Value Object` dimension side |
| 296 | `Double Value Object` inside bend radius |
| 324 | `Double Value Object` neutral factor |
| 380 | `Double Value Object` relief width |
| 408 | `Double Value Object` relief length |
| 440 | `Double Value Object` relief-extension kind |
| 460 | `Double Value Object` option mask |
| 492 | `CLSID_JDim` partial width where the extent kind is `135`; offset where the extent kind is `138` or `139`; setback from the start of the edge where the extent kind is `140` |
| 496 | `Double Value Object` relief type, where the extent kind is `134` |
| 524 | `Double Value Object` corner-relief kind, where the extent kind is `134` |
| 512 | `CLSID_JDim` width where the extent kind is `138` or `139`; setback from the end of the edge where the extent kind is `140` |
| 520 | `Double Value Object` relief type, where the extent kind is `135` |
| 540 | `Double Value Object` relief type, where the extent kind is `138`, `139` or `140` |
| 832 | `Double Value Object` bend method, the document variable of §15.1 index 13 |
| 860 | `Double Value Object` bend deduction, the document variable of §15.1 index 11 |
| 888 | `Double Value Object` bend allowance, the document variable of §15.1 index 12 |

The slots from offset 492 on are 24 bytes later where the extent kind is
`135` than where it is `134`, and 44 bytes later where the extent kind is
`138`, `139` or `140`. The slots at offsets 832, 860 and 888 are
those of the extent kind `134` layout; where the extent kind is `138`, `139`
or `140` the bend method, bend deduction and bend allowance slots lie at
offsets 876, 904 and 932, and where it is `135` at offsets 856, 884 and 912.
When `end + 60` holds a counted list header (`0x80000010`, count `m` ≥ 2,
`0x80000000`), `m` edge proxy identifiers lie at `72 + 20 * k` for `k` from
`0` through `m - 1`, and every slot from offset `100` onward shifts by
`20 * (m - 1)`. When all three bend-method, bend-deduction and bend-allowance
slots are zero (`0`), the flange stores only its neutral-factor slot at offset
`324` (plus any edge shift) and follows the document rule when bound to the
document neutral-factor variable. A flange that follows another flange in the
part names that flange at offset 40.

The relief-extension kind uses `44` for no extension, `51` for rectangular
bend relief, `52` for fillet bend relief, `53` for rip bend relief, `54` for
bend-only corner relief, `55` for bend-and-face corner relief, `56` for rip
corner relief, `142` for chained corner relief, `157` for extended bend
relief, `190` for system-relief deletion, `232` for miter treatment, `251`
for spherical automatic relief, `252` for linear automatic relief, `253`
for automatic end-plate trim and `254` for no automatic trim.

The option mask uses bit `1` to include relief in the flange width, bit `2`
to apply miter and bit `4` to apply automatic trim. The corner-relief kind
uses `54` for bend-only relief, `55` for bend-and-face relief, `56` for rip
relief and `142` for chained relief.

The dimension side is `97` for the inner sharp and `98` for the outer sharp.
Each sharp is the intersection of the corresponding base and flange faces.

The extent kind is `134` for the full length of the edge and `135` for a
width centred on the edge. The partial width is the stored whole-edge proxy
and a `CLSID_JDim` at offset 492; the file stores no offset from either end
of the edge. The side value `2` turns the flange towards the normal of the
base face and the side value `1` turns it against that normal. The material
side is `1` for material inside, `2` for material outside and `9` for bend
outside. The flange stores no thickness side. The relief type is `53` for no
relief, `51` for a square relief and `52` for a round relief.

The extent kind `140` is the part of the edge that remains after a setback
from each end. The `CLSID_JDim` at offset 492 stores the setback from the
start of the edge and the `CLSID_JDim` at offset 512 stores the setback from
the end of the edge. The start of the edge is the end that the edge proxy
(§7.6) names as its start point. The flange spans the edge length less both
setbacks. A setback is not negative. The stored edge proxy is the whole edge.

The extent kinds `138` and `139` are a width along the edge that starts at an
offset from one end of the edge. The `CLSID_JDim` at offset 492 stores the
offset and the `CLSID_JDim` at offset 512 stores the width. The stored edge
proxy is the whole edge. The offset of the extent kind `138` counts from the
start of the edge (§7.6) and the width runs towards the end of the edge. The
offset of the extent kind `139` counts from the end of the edge and the width
runs towards the start of the edge. The offset and the width are independent
of the edge length: the setback from the other end is the edge length less the
offset and the width.

The relief width and the relief length dimension the notch that the relief
cuts in the base at each end of the flange width. The notch lies outside the
flange width along the edge and cuts the full thickness. The relief width is
the extent of the notch along the edge, from the end of the flange width away
from the flange. The relief length is the extent of the notch across the edge,
from the line where the bend meets the base face, away from the edge, to the
far line of the notch. The notch also removes the bend and the base between
that line and the edge. A relief length of zero ends the notch at that line.
A square relief ends the notch at the far line. A round relief adds to the
notch a half-round end of diameter equal to the relief width, centred on the
far line and lying beyond it.

A relief width or a relief length of zero has no field in the relief of the IR.
The decoder keeps it as a native option and reports
`sheet-metal.flange-field-unread`. The feature is marked as incomplete where it
holds the field in no form.

The length `CLSID_JDim` stores the flange length. The length runs from the
sharp selected by the dimension side
to the top of the flange. The angle `CLSID_JDim` stores the entered angle
`a`; the flange turns through the angle pi - `a` from the plane of the face
that bounds the edge.

The values at offsets 296, 324, 380, 408, 832, 860 and 888 are variable
objects of the flange, each a `Double Value Object` that holds the value of the
flange. A flange variable follows the document variable of the same name
(§15.1) when the two are related by one `Assoc subsystem Standard
Relation implementation` object of 161 bytes. The `u32` at object offset 99
is the identifier of the flange object. The `u32` at object offset 127 is
the identifier of the document variable object (§15.1). A variable that has a
relation follows the document variable and holds its value. A variable that
has no relation is set on the flange and holds its own number. The `u16` at
object offset 18 of the objects at offsets 296, 324, 380 and 408 is `149`
where a relation binds the object and `157` where none does.

The bend-method object at offset 832 stores the same UTF-16 text as the
document bend-method object (§15.1). A flange with its own bend method has no
relation object for its bend-method variable and none for the variable of that
method (neutral factor, bend deduction or bend allowance); the relation
objects of its other variables remain. Its variable of the selected method
holds the value of the flange, and the document variable keeps its own value.
The decoder states that method and value as the allowance of the flange (§15.1),
and keeps them as native options.

A `JMBendTable` object stores 362 bytes and one 93-byte record per bend. In
record `k`, the `f64` at object offset 374 + 93`k` is the inside bend radius
and the `f64` at object offset 382 + 93`k` is the bend angle pi - `a`.

Unread stored operands of hems, contour flanges, unfolds, refolds and close
corners mark the feature incomplete (`Unstated::Members`) and charge the
operation-specific unread-field or unread-operand loss. Readable sibling
operands remain stated. A hem side code that does not read charges
`sheet-metal.hem-field-unread`; an unread form does not discard the readable
inner radius, straight length or side code.

### 15.4 Hem

A `CLSID_JMPart` feature with function `JMHemAssocFunction` stores these
object identifiers after the end of its function name (§4.2):

| Bytes after the name | Object |
| ---: | --- |
| 68 | the `CLSID_JMTopologyProxy` edge selection (§7.6) |
| 96 | `Double Value Object` form code |
| 124 | `Double Value Object` bend side code |
| 208 | `Double Value Object` inner bend radius |
| 236 | `Double Value Object` length of the straight part |
| 264 | `Double Value Object`, second bend radius; half the sheet thickness for forms `207` to `210` and `212` |
| 292 | `Double Value Object`, second flange length; four times the sheet thickness for forms `207` to `210` and `212` |
| 320 | `Double Value Object` sweep angle for forms `211` and `213` |
| 376 | `Double Value Object`, the sheet thickness |
| 404 | `Double Value Object`, the sheet thickness |

The form code is `207` for a closed hem, `208` for an open hem, `209` for an
S-flange, `210` for a curl, `211` for an open loop, `212` for a closed loop
and `213` for a centered loop. For forms `211` and `213`, offsets 208,
236, 264 and 292 store the first
bend radius, first flange length, second bend radius and second flange
length. These parameters remain stored when they do not change the shape.
Offset 320 stores the sweep angle in radians. For the other forms, offset 208 stores the inner bend radius and offset 236
stores the straight length. The inner bend radius is half the gap between the hem and the face. The
straight length is measured from the plane through the fold axis to the free
end. The entered hem length is the straight length plus the inner bend radius
plus the sheet thickness. Lengths are metres.

The bend side code at offset 124 is `1` when the bend lies on the material
outside, `2` when it lies on the material inside and `9` when it lies on the
bend outside. The slots at offsets 152 and 180 hold `44` in every form and
side. The value at offset 432 is `0.44`. The values at offsets 348 and 488
are zero. Offset 320 is zero for forms
`207` to `210` and `212`.

The edge proxy selects the free edge of the wall on the picked face of the
sheet. The side code does not change the edge proxy.

### 15.5 Base contour flange

A `CLSID_JMPart` feature with function `JMBaseContourFlangeFunction` stores
these object identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the `CLSID_JProfile` open profile (§5.3) |
| 96 | `Double Value Object` sheet thickness |
| 124 | `Double Value Object` thickness side |
| 152 | `Double Value Object` extent kind, `13` for a finite extent (§6.2) |
| 180 | `Double Value Object` projection side |
| 208 | `CLSID_JDim` extent distance along the profile normal |
| 236 | `Double Value Object` inside bend radius |
| 264 | `Double Value Object` neutral factor |
| 292 | `Double Value Object` first code; `57` is stored |
| 320 | `Double Value Object` miter position code |
| 348 | `Double Value Object` first miter type code |
| 376 | `Double Value Object` second miter type code |
| 404 | `Double Value Object` first miter side code |
| 432 | `Double Value Object` second miter side code |
| 460 | `Double Value Object` kind code of the first miter angle |
| 488 | `Double Value Object` kind code of the second miter angle |
| 516 | `Double Value Object` first miter angle |
| 544 | `Double Value Object` second miter angle |
| 572 | `Double Value Object` miter cut type code |
| 628 | `Double Value Object` bend method |
| 656 | `Double Value Object` bend deduction |
| 684 | `Double Value Object` bend allowance |

The projection side at offset 180 is the side value of §6.2: `1` extends the
flange against the profile normal, `2` along it, and `3` to both sides of the
profile plane. An inside bend radius of `0` is a sharp bend, here and in a
flange (§15.3). The extent distance is the distance from the profile plane for
a one-sided extent and the total extent for the symmetric extent `3`.

The thickness side at offset 124 is `1` or `2`. It selects the side of the open
profile on which the thickness lies.

The decoder resolves the stored profile identifier to a sketch owned by the
feature or to a listed standalone sketch. It states a readable profile, inside
bend radius and finite extent as a typed contour flange. The extent amount is
always positive. Projection side `1` puts it at the start of the span, against
the profile normal, side `2` at the end, along the normal, and side `3` gives a
symmetric total amount.

The decoder states a one-sided thickness, with the side relative to the
direction of the first curve of the sketch. The value is the sheet thickness at
offset 96.

The decoder assumes that the member list of the profile (§5.1) gives the
direction of a walk along the open chain of lines, arcs and elliptical arcs,
and that value `1` is the left of the walk, with the profile normal towards the viewer, and value
`2` the right (DR-4247). It assumes that the projection side does not change the
thickness side. The start of the walk is read in this way:

- The walk starts at the free end of the first listed member and goes towards
  the other members.
- When the profile has one member, the walk follows its stored direction.
- When the first listed member has a neighbour at each end, the walk goes
  towards the stored start of that member, matching §6.2.

The decoder charges `sheet-metal.contour-thickness-assumed` for each stated
thickness side. It charges the code also when the slot at offset 96 does not
read and the value is the thickness of the sheet-metal rule (§15.1). Without a
rule, the value stays unstated with `sheet-metal.contour-flange-unread`.

A closed or branched profile, separate chains, an unread member or a curve that
is not a line, an arc or an elliptical arc leaves the side unstated with
`sheet-metal.contour-flange-unread`.

The miter position is `44` for no miter, `29` for the start, `30` for the
end and `6` for both ends. For projection side `1`, the start lies on the
profile plane and the end lies at the extent distance. Two sets of type,
side, angle kind and angle fields describe the ends. Miter type `77` is
normal to the thickness and `76` is parallel to it. The side codes are `1`
and `2`. Angle kinds `78` and `79` both store radians. Cut types are `80`,
`81` for a manufacturing cut, `77` normal to the thickness and `76` parallel
to it. A feature without a miter also stores the inactive end fields.

The base contour flange stores no bend-relief slots or corner-relief kind.
It starts a body. Each bend has the full extent distance as its width.
Slots 292 through 572 have the order of attached-contour slots 320 through
712, with the four relief slots at 348 through 432 omitted. The meaning of
code `57` at base offset 292 is not established (DR-1056).

The bend method has the values of §15.1: `0` selects the neutral factor,
`1` the bend deduction and `2` the bend allowance. The three values retain
their numbers under each method. The method and selected value follow the
document only when standard relations (§15.3) bind both feature variable
objects to their corresponding document variable objects. The feature then
names the rule. A feature-specific method or value is the bend allowance of
the feature, read as in a flange (§15.3), and stays a native option. The neutral factor remains a native
option under every method. An unread or unknown method, or an unread selected
value, charges `sheet-metal.contour-flange-unread` and marks the feature
incomplete. A document without a method variable permits an absent method
slot. Its neutral-factor-only rule keeps the K-factor reading of §15.1.

CADIR has no miter field on a contour flange. Active type, side, angle kind,
angle and cut fields stay native options. A miter marks the feature incomplete
with `sheet-metal.contour-flange-unread`. An unknown code stays native and
adds that loss. An unknown angle kind leaves its angle unstated. With position
`44`, the type, side, angle and cut-type slots are inactive; the angle-kind
codes are checked and the cut-type code is retained as a native option. A base feature with no end-control block keeps its readable
profile and scalar fields and charges `sheet-metal.contour-flange-unread`.
When that feature also has no method slot, it keeps the document rule link.

### 15.6 Unfold and refold

A `CLSID_JMPart` feature with function `JMUnfoldFunction` stores a
`CLSID_JMTopologyProxy` face selection at 68 bytes after the end of its
function name and a second one at 96 bytes. A feature with function
`JMRefoldFunction` stores one `CLSID_JMTopologyProxy` at 68 bytes. The
selections are not the 559-byte edge selections of §7.6.

The name list of each proxy holds the name of the function that produced the
selection:

| Feature | Offset | Name | Selection |
| --- | ---: | --- | --- |
| unfold | 68 | `JMGetSMFaceLayerFaces` | the stationary face |
| unfold | 96 | `JMGetSMBendLayerFaces` | the bends |
| refold | 68 | `JMGetSMBendLayerFaces` | the bends |

The proxy of a selected face stores the boundary edges of the two layer faces
of the selected sheet face, one layer face on each side of the sheet, as two
groups of edge records. A group starts with `u32` `1`, `u32` `k` and `u16`
`2`, with `k` the number of edge records of the group. The edge records
follow. An edge record starts with a kind byte:

| Kind | Edge | Record bytes | Fields after the kind byte |
| ---: | --- | ---: | --- |
| `3` | straight edge | 65 | `f64` start point (3), `f64` unit direction (3), `f64` `0`, `f64` length |
| `16` | circular arc | 97 | `f64` center (3), `f64` unit normal (3), `f64` radius vector (3), `f64` `1`, `f64` start angle, `f64` end angle |

The radius vector is perpendicular to the normal and its length is the radius.
Angles are in radians. Lengths and points are metres in the part frame of the
model state before the feature, so an earlier unfold of the same part moves the
edges that a later feature selects.

The stationary face proxy of an unfold stores `k` straight edges in each group.
The first group starts at proxy offset 213, the second group starts at offset
213 + 65 `k` + 109, and the proxy has `712` + 130 `k` bytes. A proxy of 1232
bytes has `k` = 4 and a proxy of 2012 bytes has `k` = 10.

The bends proxy of an unfold selects one bend that is not flat. It has 1410
bytes. Its two groups are the two layer faces of the bend and each has `k` = 4
edge records in the order arc, straight edge, arc, straight edge. The first
group starts at proxy offset 237 and the second group at offset 695. The two
arcs of a group have the same radius and the two straight edges of a group have
the same length, the bend width. The two groups have the two radii of the bend:
the inside radius and the inside radius plus the sheet thickness, in either
order. The end angle of each arc minus its start angle is the bend angle: the
angle through which the sheet turns, in radians. It is the same for the four
arcs of the proxy and can be less or more than pi / 2.

A topology proxy of an unfold or refold holds the document identifier at
proxy offset 66, 16 bytes, and a `u32` at offset 90. The document identifier
is the same in every proxy of one document and in every save of it. Two
documents that were built with the same feature calls have different
identifiers.

In a bends proxy the `u32` at offset 90 is the number of the selected bend. A
bend has the same number in every unfold of one model state, in every
document, and for every bend angle, sheet thickness and radius. The numbers of
the bends of one model state are different from each other. An unfold of
another bend of the part before the feature can change the number of a bend
that the feature selects, and a bend that a later feature adds does not
change the number of an earlier bend.

The flat length of a bend is (r + K t) a, with r the inside radius, t the sheet
thickness, K the neutral factor of the feature that created the bend and a the
bend angle. The outside setback of a bend is (r + t) tan(a / 2). A flat part
of two faces joined by one bend has the developed length L1 + L2 - 2 (r + t)
tan(a / 2) + (r + K t) a, with L1 and L2 the lengths of the two faces measured
to the virtual sharp of the outside surfaces.

The geometry record of a bends proxy of 1410 bytes starts at object offset 140
and holds the cylindrical face of the first group. The geometry class
identifier starts with `BE DA BE 91 16 3A` and the kind byte is `23` (§7.6).

The bends proxy of a refold selects one bend that is flat. It has 1232 bytes
and `k` = 4 as the stationary face proxy of an unfold has, with straight edge
records only. The four edges of a group form a rectangle: two edges have the
bend width and two edges have the same length across the bend. The two groups
store the same lengths.

The decoder states the face selection of each proxy as the stationary face or
the bends of the operation. A selection that is absent or does not read in full
adds `sheet-metal.bend-operand-unread`.

An unfold feature selects one bend. The unfold of three bends about one
stationary face is three consecutive unfold features. The unfold features of
two stationary faces store the same edge values for a bend that has the same
model state before the feature.

### 15.7 Close corner

A `CLSID_JMPart` feature with function `JMCloseCornerAssocFunction` stores
these object identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the `CLSID_JMTopologyProxy` selection of the corner |
| 124 | `Double Value Object` closure code |
| 152 | `Double Value Object` treatment code |
| 180 | `Double Value Object` relief size |
| 244 | `CLSID_JDim` corner gap |
| 272 | `Double Value Object` overlap ratio |
| 364 | `Double Value Object` relief offset |
| 392 | `Double Value Object` cut angle |
| 420 | `Double Value Object` square side |

The overlap ratio at offset 272 is dimensionless. Closure `103` stores zero;
closure `104` stores the overlap ratio.

The closure code is `103` for closed faces and `104` for overlapped faces.
The treatment code is `105` for no treatment, `106` for intersect, `107` for
a circular cutout, `220` for a U cutout, `221` for a V cutout, `222` for a
square cutout and `232` for a miter. The slots at offsets 300 and 336 hold
`2` and `1`.

The parameter slots and their values are independent of the bend angles of
the adjacent flanges. Equal acute bends and equal obtuse bends use the same
close-corner parameter layout as right-angle bends. The selected topology
states the corner geometry.

When the selection names two edges and the closure code reads, the decoder
states a `CornerSeam` between these edges. Closure `104` is the overlap seam
with the stored gap. Closure `103` stays a native seam form, because no known
field tells a butt seam from an open one. Treatment `105` is an absent relief.
For treatment `107`, the decoder reads offset 180 as the full diameter of a
round hole. For treatment `222`, it reads offset 420 as the full side of a
square hole. These dimension roles are assumptions. The decoder assumes
that each hole is centred where the centre lines of the two developed bend
zones meet. For a square, it also assumes that its sides are parallel to
those lines.

The decoder reads offset 364 as the distance along the square's bisector
from its near corner to the corner point. This reading is an assumption.
The square is centred when this distance equals its side divided by the
square root of two, within `0.000001` mm. A positive side and a positive
offset that give a different centre keep the square relief native, with its
size. An offset of zero leaves the square relief stated without a width,
under the assumption that zero does not displace it. Its side stays native. An unread offset leaves the square kind and its readable width stated
under the centre assumption. The value at offset 392 is read as the cut
angle in radians; this reading is an assumption. The offset and angle also
stay native. `sheet-metal.corner-assumed` reports each applied assumption.

A positive finite diameter or side states a length in millimetres. Its
dimension links to the named variable of the size object when the variable's
quantity and value agree, as for other feature dimensions (§17.1). A missing,
zero, negative or non-finite active size leaves the round or square size
unstated and adds `sheet-metal.corner-field-unread`. The relief kind and the
corner stay stated. Each other treatment is a native relief with its readable
sizes.
With another selection the feature stays a native operation and adds
`feature.kind-unknown`.

The codes, the relief size, the gap, the overlap ratio, the relief offset,
the cut angle and the square side are also native options. Each one that
does not read adds `sheet-metal.corner-field-unread`. Readable zero lengths
stay native. An unread field keeps the other readable fields and the feature.
Each corner seam adds `sheet-metal.corner-unstated`, which names what the design
does not state.

Lengths are metres.

### 15.8 Lofted flange

A `CLSID_JMPart` feature with function `JMLoftedFlangeAssocFunc` stores its
open section profiles in loft order, in the section list form of a lofted
protrusion (§5.3). The section count `n` is the `u32` 64 bytes after the end of
the function name, and the first profile identifier is 72 bytes after it. A
list with one vertex map identifier follows the sections, as in a lofted
protrusion. The feature stores these object identifiers after the end of its
function name:

| Bytes after the name | Object |
| ---: | --- |
| 112 + 20·`n` | `Double Value Object`, read as the sheet thickness |
| 140 + 20·`n` | `Double Value Object`, read as the thickness side |
| 168 + 20·`n` | `Double Value Object`, read as the inside bend radius |
| 196 + 20·`n` | `Double Value Object`, read as the neutral factor |
| 224 + 20·`n` | `Double Value Object`, read as the option code |

Lengths are metres.

The decoder states a loft through the section sketches with a thin wall. The
wall has the thickness on one side of the profiles. Its corners are round with
the inside bend radius on the concave side, and with the sum of the radius and
the thickness on the convex side. The reading of
the five slots is an assumption (DR-5491). The decoder also assumes that the
section profiles lie on one surface of the sheet, and that side `1` is the left and side `2` the right of the walk of each
section profile, which starts as the walk of a base contour flange does
(§15.5). It charges `sheet-metal.lofted-flange-assumed` for these readings.

The side is relative to the first curve of each section sketch. When these
curves give different sides, the decoder states no side. When a section is not
one open chain of lines, the bend radius stays the native option
`solidedge:inside_bend_radius` and the corners are not stated. These cases, and
a slot other than the thickness that does not read, mark the feature members
unstated and charge `sheet-metal.lofted-flange-unread`.

A feature with fewer than two sections that are stated sketches, or without a
positive thickness, stays unresolved with `sheet-metal.lofted-flange-unread`.

A loft has no field for the neutral factor and the option code. They are the
native options `solidedge:neutral_factor` and
`solidedge:lofted_flange_option_code`, and the decoder charges
`sheet-metal.lofted-flange-not-transferred`.

### 15.9 Attached contour flange

A `CLSID_JMPart` feature with function `JMContourFlangeFunction` stores these
object identifiers after the end of its function name:

| Bytes after the name | Object |
| ---: | --- |
| 68 | the `CLSID_JProfile` open profile (§5.3) |
| 96 | the `CLSID_JMTopologyProxy` first edge (§7.6) |
| 124 | `Double Value Object` thickness side |
| 152 | `Double Value Object` sheet thickness |
| 180 | `Double Value Object` extent kind |
| 208 | `Double Value Object` projection side |
| 236 | `CLSID_JDim` extent distance |
| 264 | `Double Value Object` inside bend radius |
| 292 | `Double Value Object` neutral factor |
| 348 | `Double Value Object` relief type |
| 376 | `Double Value Object` relief width |
| 404 | `Double Value Object` relief length |
| 432 | `Double Value Object` corner relief kind |
| 460 | `Double Value Object` miter position code |
| 488 | `Double Value Object` first miter type code |
| 516 | `Double Value Object` second miter type code |
| 544 | `Double Value Object` first miter side code |
| 572 | `Double Value Object` second miter side code |
| 656 | `Double Value Object` first miter angle |
| 684 | `Double Value Object` second miter angle |
| 740 | the `CLSID_JMTopologyProxy` further edges (§7.6) |
| 828 | `Double Value Object` corner treatment code |
| 884 | `Double Value Object` corner gap |
| 912 | `Double Value Object` bend method |
| 940 | `Double Value Object` bend deduction |
| 968 | `Double Value Object` bend allowance |

The profile starts at an end of the first selected edge, in a plane normal
to the edge. Offset 740 names further edges or an edge chain. It is zero when
no further edge is selected. Extent `14` runs along the full selected edge.
The decoder assumes full width when a straight first edge is parallel to the
profile normal and one of its ends lies on the profile plane. An unread
first edge leaves the operation unresolved. An unread further edge marks
the operation incomplete and retains readable edge selections.

A feature without an edge has finite extent `13`. Its distance at offset
236 is positive. Projection side `1` runs against the profile normal, `2`
along it and `3` to both sides with the stored distance as the total extent.
The decoder assumes these projection-side meanings. An invalid distance or
projection side leaves that operation unresolved. Thickness side `1` is read
as the left of the walk along the profile and `2` as the right, with the walk
of §15.5. This reading is assumed. Other side codes stay native and leave the thickness side unstated.
`sheet-metal.contour-flange-attachment-assumed` states these assumptions.

Relief type `53` applies no bend relief. Its dimensions are inactive. Type
`51` applies a square relief and `52` a round relief. The width is the notch
extent along the edge. The length is its depth from the start of the bend.
The round relief adds a half-circle of diameter equal to the width beyond
that depth. Each dimension follows the document only when a standard relation
binds its feature variable object to the corresponding document variable
object: key id `6` for width and `7` for length (§15.1). A relation to another
object leaves the feature value in effect. A document-bound dimension is
left to the named rule. An explicit zero stays a native length with
`sheet-metal.contour-flange-unread`; it does not mark the feature incomplete.
A negative or unread explicit dimension leaves that field unstated and marks
the feature incomplete. Readable sibling dimensions remain stated.

The corner-relief kinds are `54` for bend only, `55` for bend and face, `56`
for no corner relief and `142` for chained relief. The kind stays native.
A kind that can cut a corner charges
`sheet-metal.contour-flange-attachment-assumed` unless the feature is the
only bent feature and has at most one edge. An unknown kind marks the feature
incomplete with `sheet-metal.contour-flange-unread`.

The miter position, type, side and angle fields have the meanings of §15.5.
The bend-method fields also follow §15.5, with the offsets in this table. An
absent method slot follows a document without a method variable, as there. An
inside bend radius of `0` is a sharp bend.
Corner treatment `175` applies none, `176` opens the corner and `177` closes
it. The gap is in metres. An open corner ends each wall one gap short of the
inner face of the other wall. A closed corner ends each wall at that face
and puts the gap between the end faces. These fields stay native; CADIR has
no corner-treatment field on a contour flange. An active miter or corner
treatment marks the feature incomplete and charges
`sheet-metal.contour-flange-unread`. An absent treatment object is read as
no treatment with `sheet-metal.contour-flange-attachment-assumed`. Unknown
codes and unread fields keep readable siblings and charge
`sheet-metal.contour-flange-unread`.


## 16. Display streams

### 16.1 Packed streams

Packed display streams store repeated blocks followed by a closing trailer.
Each block has a little-endian `u32` uncompressed byte count (at most
`0x10000`), a little-endian `u32` compressed byte count, and a zlib member of
that compressed length. Two zero `u32` words and four `0xED` bytes close the
stream. When extra bytes follow those four `0xED` bytes, the decoder ignores
them and adds `display.packed-trailer-extra`.

### 16.2 Style library and default styles

`Display/Styles/Library<n>` is a packed stream (§16.1) of sequential style
records. Each record starts with a 20-byte header (`display_style_record_header`):
magic `07 00`, `u8 version`, `u8 form` (`1` or `2`), `u32 5`, `u32 kind`,
`u32 key`, and a little-endian `u32` UTF-16 code-unit count followed by that
many UTF-16LE code units. Next follow 16 opaque bytes, five RGBA colours as
four `f32` values each (ambient, diffuse, specular, secondary, and emission),
four `f32` scalars (shininess, transparency where `0.0` is opaque,
reflectivity, and refraction), and one `u32` word.

When `form` is `2`, four texture slots follow: tag `24` plus 24 bytes, tag `0`
(when `version` is `0`), or tag `1` or `2` plus 72 bytes, a `u32` UTF-16
code-unit count, that path in UTF-16LE, and 4 bytes. When `version` is `0`, the
fourth slot can be absent before a counted block of length `16` or `20`.
Counted blocks (`u32` length plus that many bytes) follow until the common
header `(u32 a, u32 b, f32 1.0, f32 1.0, u16 1, u16 0xf0f0)`; some records
omit `a` before `b`. When `form` is `1`, zero or one texture slot (including
tag `0`) precedes the common header.

Face and body styles (`kind` `5`, `6`, or `10`) hold 96 bytes from the start
of the common header, then zero or more counted blocks, then closing byte
`0xED`. View styles (`kind` `3`) hold 80 bytes from the start of the common
header, then either a 36-byte colour block (`u32 1`, `f32 1.0`, ...) or a
background texture slot, an optional `u32 0`, and (when `version >= 2`) an
optional environment-map flag (`u32 0`, or `u32 1` followed by 8 bytes, 72
bytes, a `u32` UTF-16 code-unit count, that path in UTF-16LE, and 56 bytes),
then zero or more counted blocks, then closing byte `0xED`. A word other than
`0` or `1` after the background slot begins the trailing counted blocks.

The decoder emits a face or body style as a neutral appearance only when a
body, face, triangle-group, or `DefaultStyles` fallback binding uses it. Each
emitted appearance carries its name, its diffuse RGB colour and opacity
`1.0 - transparency`, the four scalar properties (`shininess`, `transparency`,
`reflectivity`, `refraction`), and the remaining RGBA channels (`ambient.*`,
`specular.*`, `secondary.*`, `emission.*`, each with `.r`, `.g`, `.b`, `.a`).
View styles are not emitted as surface appearances. A diffuse component or a
transparency that is not from `0` to `1` is left out alone: the colour is opaque
when only the transparency is wrong. The image paths of the texture slots are
not transferred. For each used style, `display.style-field-unread` names the
fields and the images that are left out.

A library reads up to the first record that does not parse. The decoder keeps
the records before it and adds `display.stream-unread`. When two face styles with
one key differ, the key binds no appearance and `display.stream-unread` names it.

`Display/Styles/DefaultStyles` is 12 bytes (`default_styles`): little-endian
`u32 1`, `u32` model style key, and `u32` construction style key. When a body
record of `CLSID_JMPartOwner` (§12.3) carries a non-zero style key that
resolves in the library, the decoder binds that appearance to the body.
Otherwise it binds the model or construction style from `DefaultStyles`. It adds
`display.body-style-assumed` unless all of these conditions hold:

- The body record of the body holds the style `0`.
- A display cache of the body (§16.3) reads, and none of its faces states an
  inherited body style key.
- For a design body, the material (§2.3) names no face style, or it names the
  style that the decoder binds.

A document that places occurrences, leaves
a body without a style binding, or has no bodies and no style bindings retains
`attributes.decode-pending`.

`Display/DFAColors` holds 20 bytes (five 4-byte colour words). Its meaning is
not established and the decoder does not read it.

### 16.3 Display caches and triangle strips

`Display/Cache<n>` is either a nested compound file stream (whose last regular
sector can be cut short) or a compound storage. When a nested compound stream
ends mid-sector, the decoder pads the final sector with zero bytes in memory
before opening it so mini-stream reads do not cross the shortened sector edge.

An `Info` stream inside a cache is a packed stream (§16.1) with an 8-byte
header (`display_cache_info_header`): magic `05 00`, `u8 version`, `u8 flag`
(`1` or `2`), and `u32 size` (`81` or `85`), followed by six `f64`
bounding-box coordinates in metres (`min_x`, `min_y`, `min_z`, `max_x`,
`max_y`, `max_z`), two `f64` values, two `f64` values, an optional `u32` when
`size` is `85`, and closing byte `0xED`.

Level streams are named `L<k>-T1` (packed; the smallest `k` is the finest
level). The decoder transfers the finest level that reads and adds
`display.stream-unread` for each finer one. `L<k>-T0` streams are not decoded. A level starts with a 4-byte header
(`display_cache_level_header`): magic `04 00`, `u8 version`, and `u8 flag`
(`1` or `2`), holds repeated face records, and ends with `0xED`.

Each face record starts with an 8-byte header (`display_cache_face_header`):
magic `03 00`, `u8 version`, `u8 flag` (`1` or `2`), and little-endian
`u32 hdr_size` (`57`, `61`, `65`, or `69`). The `hdr_size - 1` header bytes
hold `u32 0x46`, `u32 face_num`, and then:

| `hdr_size` | Fields after `face_num` |
| ---: | --- |
| `57` | six `f64` box coordinates (metres) |
| `61` | `u32 owner_id`, six `f64` box coordinates |
| `65` | `u32 style_word`, `u32 owner_id`, six `f64` box coordinates |
| `69` | `u32` inherited body style key (or `0` when absent), `u32 style_word`, `u32 owner_id`, six `f64` box coordinates |

A mesh record follows immediately with no separating `0xED`, starting with a
20-byte header (`display_cache_mesh_header`): magic `02 00`, `u8 version`
(`mv`), `u8 flag` (`1` or `2`), `u32 mesh_size`, `u32 vertex_count`,
`u32 strip_ends`, and four flag bytes `[f0, f1, f2, f3]`. Per-vertex lanes, an
optional tail, closing byte `0xED` for the mesh, and closing byte `0xED` for
the face follow.

- When `f0` is `0x52`, each vertex stores three `f64` position coordinates
  (metres), three `f32` normal components, two `f32` texture coordinates, and
  one flag byte (`45` bytes).
- When `f0` is `0x92`, each vertex stores three `f64` position coordinates
  (metres), three `f32` normal components, one unread `u32` colour word, and
  one flag byte (`41` bytes). The decoder adds
  `display.mesh-vertex-color-unread`.
- When `mv` is `3` and `(f1 & 0x02) != 0`, an extra `u32` lane of length
  `vertex_count` follows.
- The tail is `51` bytes when `mv` is `3` and `0` bytes when `mv` is `0` or
  `1`.
- When `mv` is `1` and `(f1 & 0x02) != 0`, `mesh_size` can exceed the stored
  mesh record length by `4 * vertex_count`. The decoder accepts that record
  and adds `display.mesh-size-overstated`.

A vertex whose `x` coordinate equals `f64::MAX` ends a triangle strip. Strips
with at least three vertices alternate winding starting counter-clockwise from
outside. Positions are scaled from metres to millimetres. A vertex whose stored
normal has no direction takes the normal of a triangle of its strip, and the
decoder adds `display.stream-unread`.

A face record that does not read leaves out only its own triangles when its
stated sizes lead to its two closing bytes and to the next record. Otherwise the
level reads up to that record. Both cases add `display.stream-unread`.

When every face of a cache states one `owner_id` that matches a decoded body
identifier from `MONIKER/BODY_ID_ATTRIB` (§12.1), the cache is emitted as a
body tessellation (`Meshed::Body`). Inside that body, each `face_num` binds to
the transferred face whose Parasolid `FACE.node_id` equals `face_num`.
Otherwise the cache is emitted as a display tessellation (`Meshed::Display`).

The `owner_id` of a cache can be the identifier of a body in a partition that
the decoder does not transfer (§10): a planar region of `DESIGNREGIONS.P_B`, or
the flat pattern of `STREAM<n>FLAT<m>.P_B`. When exactly one body of these
partitions has the identifier, the decoder states the owner on the display
tessellation with the attributes `owner-partition`, the stream path, and
`owner-body-key`, the identifier. In all other cases it adds
`display.mesh-face-unbound`. A document without a
transferred B-rep body still emits its stored caches as display tessellations.

A `style_word` of `0` carries no own face style and binds no appearance. A
non-zero `style_word` with top byte `0x80` selects a library style key and
binds to the face (or to the triangle group when the face is unbound). A
`style_word` with upper half `0x4006` encodes a 4-bit OBGR colour and opacity
in its low 16 bits: bits `12..15` are opacity (`1.0 - transparency = o / 15`),
bits `8..11` are blue, bits `4..7` are green, and bits `0..3` are red. When
that key is present in the style library, the decoder emits the library record
without loss. When it is absent from the library, the decoder divides each
4-bit nibble by `15.0` and adds `display.face-style-assumed` for the
quantization choice. A `0x80xxxxxx` key absent from the library or a non-zero
`style_word` with another prefix adds `display.stream-unread`. When a cache
contains no valid triangle strips or omits per-vertex texture coordinates
because not every face supplies valid UVs, the decoder adds
`display.stream-unread`.

## 17. Document variables and formulas

### 17.1 Name table

Cluster 0 stores the document variable table in a `Name Manager object`
(or `CLSID_JNameMgr`), distinct from the view-name manager
(`CLSID_JNameManager`). After its 8-byte object frame it holds a `u32` entry
count `N` at object offset `8`, followed by `N` entries starting at object
offset `12` with no padding:

| Field | Type |
| --- | --- |
| object identifier | `u32` |
| name code-unit count `c` | `u32` |
| variable name | `c` UTF-16LE code units |
| owner tag | `u32` (`0`, `1`, `2`, `3`, or `5`) |
| owner payload | depends on owner tag |

The owner payload layout is:

| Owner tag | Layout |
| ---: | --- |
| 0 | `u8` flag |
| 1 | `u32` group, `u32` slot, `u8` flag |
| 2 | `u32` ref count `r`, `r` × `u32` owner ids, `u32` `x`, `u32` `y`, `u8` flag |
| 3 | `u32` ref count `r1`, `r1` × `u32` owner ids, `u32` sub count `r2`, `r2` × `u32` sub ids, `u32` `z`, `u8` flag |
| 5 | `u32` ref count `r`, `r` × `u32` owner ids, eight unread `u32` words, `u8` flag |

An older table has the same header, and its entries end after the variable
name: they hold no owner tag and no owner payload. No field states which form a
table has. The decoder reads the form with owners first. If that form does not
end at the end of the object and the form without owners does, the decoder uses
the form without owners. If neither form ends there, the decoder transfers the
entries before the first unread entry and charges `parameters.unread`.

Owner-tag `1` groups are: `2` (flat-pattern cut sizes), `3`
(physical-property density and accuracy), `4` (sheet-metal rule variables),
`5` (weld-bead density), `7` (mass and inertia properties), and `8`
(material thermal and mechanical properties). Owner tags `2`, `3`, and `5` name
the owning feature object in `refs[0]`.

When a feature's input slot names an emitted variable object and both
canonical values agree within tolerance, the decoder links that feature field
to the parameter (`Dimension::Parameter`, or `Dimension::Negated` for a
negative revolved sweep angle):

| Feature function | Slot offset after function name | Linked input |
| --- | --- | --- |
| `JMProtrusionFunction`, `JMCutoutFunction`, `JMSheetMetalCutoutFunction` | `184 + 20 * (profiles - 1)` (§6.1) | extrude finite depth |
| `JMExtrudedSurfaceAssocFunc` | `156` (§12.1) | surface extrude finite depth |
| `JMRevolvedProtrusionFunction`, `JMRevolvedCutoutFunction` | `212` (§6.1) | revolve sweep angle |
| `JMHelixProtrusionFunction`, `JMHelixCutoutFunction` | `212` (§6.5) | helix pitch (skipped when the stored parameter is `0`) |
| `JMRoundFunction` | `96 + 40 * n + 20 * k` (§7.3) | constant-radius set `k` |
| `JMHoleFunction` | `124`, `152`, `264`, `460`, `488`, `516` (§7.2) | counterbore depth, countersink angle, finite depth, thread depth, bore diameter, head diameter |
| `JMChamferFunction` | `136 + 20 * n`, and `184` when `n` is `1` (§7.4) | first setback of all `n` edge sets, second setback or angle |
| `JMThinwallAssocFunctionNew` | `96` (§7.5) | wall thickness |
| `JMBaseTabFunction` | `100`, `100 + 20 * (n - 1)`, or `96` (§15.2) | wall thickness |
| `JMTabFunction` | `128 + 20 * (n - 1)` or `124` (§15.2) | wall thickness |
| `JMInsertBendFunction` | `208`, `236` (§15.2) | inside bend radius, bend angle |
| `JMBaseContourFlangeFunction` | `96`, `208`, `236` (§15.5) | sheet thickness, extent distance, inside bend radius |
| `JMScaleBodyFunction` | `160`, `180`, `200` (§7.7) | x, y, and z scale factors |

If the slot names an emitted variable object with a different quantity, value,
or domain, the decoder keeps the literal value and charges
`parameters.link-mismatch`. On an inline tapped hole, slot `488` matches
`CLSID_JMHolePropData` offset `12`, which holds either the nominal thread
diameter or an unrounded tap-drill diameter and does not consistently equal
`CLSID_JHole2d` offset `40` or `thread.major_diameter`; the link stays on
`bore.diameter` and charges `parameters.link-mismatch` when the values differ.
When the slot holds `0` or an unnamed value object, the feature keeps its
literal value with no loss.

Parameters carry no declared per-parameter unit (`unit` is omitted), because
value objects store a quantity code and SI value rather than a display unit.
Neutral literals use the document authoring unit (§2.2) for length and angle
when present (else `m` and `rad`), and storage units `kg`, `m²`, and `m³` for
mass, area, and volume. The number of a literal is the shortest decimal whose
canonical value equals the stored value to 15 significant digits. Cached
parameter values remain in canonical units.

### 17.2 Variable value objects

A named variable entry points to a `Double Value Object`
(`CLSID_JDoubleValue`) or a `CLSID_JDim` (`JDim Object`).

A `Double Value Object` stores a 20-byte fixed prefix: an `f64` value in SI
units at object offset `8`, a `u16` unit code at offset `16`, and a `u16`
flag word at offset `18`.
Unit codes are `1` length (m), `2` angle (rad), `3` mass (kg), `13` area
(m²), `15` thermal expansion coefficient, `16` density (kg/m³), `27`
pressure/stress, `30` specific heat, `43` moment of inertia, `53` thermal
conductivity, `56` volume (m³), and `58` dimensionless. Flag bit `0x0100`
marks an underscore-suffixed shadow copy when listed under owner tag `0`;
flag bit `0x0200` marks a numeric sheet-metal quantity inside owner group
`4`.

A `CLSID_JDim` object stores a `u8` dimension kind at object offset `8` (a
9-byte fixed prefix including the object frame):
`1` (linear), `2` (radius), `4` (radial/diameter), and `5` (circle diameter)
are lengths in metres, as is `9` (doubled distance); `3` and `7` are angles in
radians. When a §7.1
header value is absent, the trailing record stores the `f64` value
immediately before `0x01 0x00 <kind: 0x01|0x0F> <string_flags>`, followed by
counted UTF-16LE strings for each set bit in order `0x10`, `0x04`, `0x02`,
`0x01`, `0x08` (bit `0x10` is a comment string) and a zero-filled tail
starting with a `u32` word in `0..=3`. When both header and tail carry a
value, the §7.1 header value is authoritative, except for kinds `4`, `5` and
`9`. A variable of kind `9` has the trailing value, or twice the header value
without one (§5.5). The second case is an assumption (DR-6415):
`parameters.doubled-distance-assumed` names the variables. For kinds `4` and
`5` the trailing value is the diameter, and the header value is the radius or
the diameter (§5.5). Without a trailing value, the variable has the diameter
that the sketch dimension of the same object states. Without such a dimension,
the driving state of the header decides, which is an inference for these
records (DR-4524): `parameters.diameter-assumed` names the variables.

### 17.3 Relation formulas

An `Assoc subsystem Standard Relation implementation` object encodes a
directed relation between cluster-0 objects. It starts with a 74-byte header
holding the 8-byte object frame, 62 fixed header bytes, and a `u32` ASCII
port-signature byte count at object offset `70`. The ASCII port signature
starts at object offset `74` with `%>` (for example `%>i%<i%<i\0`). Immediately
after the signature sit a `u32` word, a `u16` word, a `u32` port count `P`,
`P` port records of 28 bytes, and a `u32` UTF-16LE code-unit count followed
by the formula text. Each 28-byte port record stores a `u16` port flag at
record offset `6` (`0x4000` for output port `0`, `0x8000` for input ports
`1..`) and a `u32` object identifier at record offset `8`.

Formula texts prefixed with `0E` are variable expressions whose `$1`, `$2`,
... tokens refer to input ports `1`, `2`, ... (an optional `=` follows
`0E`). Texts prefixed with `0M` link a `CLSID_JMembassy` object (holding a
UTF-16LE numeric text value or an inter-part link with a cached `f64` value in
metres, source variable name, and source document path) to a `CLSID_JDim` or
`Double Value Object` output, including named variables in the `Name Manager
object`. When a named variable is driven by a `0M` relation, the decoder keeps
its cached value as a literal expression and adds
`parameters.expression-unread`.

The decoder emits named entries from the `Name Manager object` and omits
owner-tag `1` groups `3`, `5`, `7`, and `8`, owner-tag `0` `Double Value
Object` shadow copies (flag `0x0100`), group-`4` dimensionless option codes
without flag `0x0200`, and unnamed `Double Value Object` records. Relation
formulas whose outputs are omitted `Name Manager object` entries or unnamed
copies of omitted group-`4` option codes are omitted with no loss. In a table
without owners, the decoder omits `PhysicalProperties_Density`,
`PhysicalProperties_Accuracy`, their `_` copies, and each entry whose name is
the name of another entry followed by `_` and whose value and unit are equal to
those of that entry.

A relation whose output is an emitted sketch dimension follows §5.5:

- An unnamed sketch dimension that is an input of a relation gets a parameter,
  unless it is itself a direct alias.
- A direct alias is a `0E` relation that holds only one port token, for
  example `0E$1` (with optional `=` and spaces). When its output is an unnamed
  driving dimension and its input is a named variable that the decoder keeps,
  the dimension refers to the parameter of the input and gets no parameter of
  its own. The quantities must be equal and the values must agree within `1e-9`
  (relative above a magnitude of 1). If they do not, the dimension keeps its
  literal value and `parameters.expression-unread` is added.
- Any other relation gives a driving output dimension its own parameter, and
  the dimension refers to it. A `0E` arithmetic formula becomes a neutral
  expression with no loss when all its inputs have parameters and the quantity
  of its result is that of the dimension. An example is an alias of an unnamed
  sketch dimension of the same quantity. A number in a formula text has no
  unit, so its quantity is a real number.
- A `1E` relation, and a `0E` relation without a neutral expression, keeps its
  text and references as a native expression when all inputs have parameters.
  For a length or angle dimension, this includes a constant such as `0E10`, and
  `0E$1+1` and `0E$1*$1` when `$1` is a length or an angle.
  A relation with an input that has no parameter, and a `0M` relation, keeps
  the stored value as a literal expression. Each of these cases keeps the
  stored value of the parameter and adds `sketch.dimension-formula-unread`.
- A relation record that does not parse adds `parameters.expression-unread`, and
  also `sketch.dimension-formula-unread` when its output is a sketch dimension.
