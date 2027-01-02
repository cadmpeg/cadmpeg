### 3.1 Design metadata: Assembly operands

#### Assembly operands

A 297-byte `MotionLink` scope of type `29098FE8-08FC-4FD8-9D31-42CF164F73EB`
version 3 stores a marked relation reference at scope offset 43. With the
78-byte feature item tail the scope has 298 bytes. The reference names the
preceding indexed record: the relation index is the scope index minus one.
The relation type is `3A218162-55F3-492E-93A4-390F8A56FBEA` version 2.

The 166-byte relation stores u32 parent count 2 at offset 20
and two 15-byte parent entries at offsets 24 and 39. Each parent entry is
an eleven-byte marked reference and a u32. The reference names a
Joint record of version 5 or 6. A zero byte and the u32 ordinal of the link
follow the parent entries. Marked references at offsets 63 and 74 repeat
the two joint identities in parent order. The u32 freedom codes at offsets 85 and 89
name the linked motion of each joint: 2 for rotation about connector Z, and 8
for translation along connector Z. The form stores f64 zero at
offset 93, a zero byte at offset 101 and five zero bytes at offset
102. Evaluated f64 values at offsets 107 and 115 correspond
to the two repeated references in order. A value is positive. It is in
radians for a rotation and in centimetres for a translation. The second
value divided by the first gives the second joint's change per unit of
first-joint change. The 202-byte form of the
relation has the same fields. Each of its fields from the first repeated
joint reference on stands four bytes earlier, and its tail is longer.
The byte at offset 97 of the 202-byte form is a direction byte: 0 links the
motions in the same sense and 1 in opposite senses. The values are positive
for both direction bytes. The value 1 at offset 101 of the 166-byte form is
open (DR-4590).

A `MotionLink` item changes no body and no pose. The version 11 design
layer states a link that reads as a `Joint` whose kind is a `Coupling`
of the features of its two joints, with the two parameters of the link as Rule
N(a) native options under their names. Two rotations are a `Gear`, whose ratio
is the second value divided by the first. A rotation and a translation are a
`RackPinion` that names the revolute joint first, whose ratio is the angle
divided by the length in millimetres. The ratio is negative for direction byte
1. The positive sense of each motion is read as the sense of its joint's own
axis, which is open (DR-4590), and `assembly.motion-link-direction-assumed`
counts the links. A link of two translations, one of another form, and one whose
joints do not project are the native operation `f3d:MotionLink`.

A `GeometricRelationship` scope has type GUID `D0F69AAA-7BA0-4C9C-8A6D-7D01ADB39593`, base-type GUID `1DD16F52-2005-43DE-937E-070C5CAB03E3`, version 1, and add-in name `Fusion`. Its stored family name is `GeometricRelationship`. It stores `N` constraints between two component operands, with `N` equal to 1, 2, or 3. Its ordered reference table holds `10N` references. The ten references of one constraint are consecutive, and their order within the run is not fixed. They name two construction groups, four face-recipe selections, two point-data records, one scalar-parameter owner, and one relation record. The relation record names the other nine records. The scope stores no connector frame, alignment lane, or freedom entry. The value of a constraint is the parameter of its owner. The scope prologue before the reference table stores a u32 count of `N` at offset 25 and the `N` relation references, then the u32 count 2 and the two operand locator references, a reference to the constraint-set record of type `B28DF3D0-D15C-42DE-A8BF-5D41200CDC00`, and the nil GUID as an LP-UTF16 string.

The constraint-set record of type version 1 stores, after its indexed header, eight zero bytes, the parent run and the property block of a joint record, a u32 count and that many references to its constraint records, a reference to the scope, and the u32 ordinal of the set in its component. A set of one constraint stores the ordinal `0xffffffff`. The record ends as a joint record does: with an LP-UTF16 name, a zero byte, and a reference to the joint list of the component or a null reference. A set of one constraint stores the name of that constraint, for example `Constraint 1`.

A relation record has base-type GUID `A2D4EE52-1B04-42D2-836A-2219A0972213` and type version 0. A linear relation record has type GUID `019B95B1-BD83-4A94-9490-F43DD0E6B624` and is 170 bytes. Its relation code is the u8 at offset 22. The code is 3, 5, or 6. The scalar-parameter owner is the marked reference at offset 28, and the u32 flip word at offset 39 is 1 for a flipped constraint and 2 otherwise. An angular relation record has type GUID `D24DAEB6-3BD6-4E98-9AA6-44AC73FED8E1` and is 171 bytes. Its scalar-parameter owner is the marked reference at offset 21. Both forms name, in order, the first point-data record, the first operand locator, a component record of type `239CEEDA-7044-4EFB-9014-D8C643BC0E9B` and version 7, the first construction group, the second construction group, the second point-data record, and the second operand locator. Each is an eleven-byte marked reference. The linear form places them at offsets 47, 62, 73, 88, 103, 118, and 133, and the angular form at offsets 48, 63, 74, 89, 104, 119, and 134. A u32 one precedes each of these references except the component reference. A marked reference to a record-timestamp table of type `6CCF41D5-40BE-48ED-A834-18F3EAED6C57` follows at offset 147 in the linear form and at offset 148 in the angular form. The scope backlink is the last eleven bytes of the record. The owner of a relation with code 3 or 5 stores a parameter of source kind `Offset`. The owner of an angular relation stores a parameter of source kind `Angle`. Relation code 5 relates two planar faces, and relation code 3 relates two cylindrical faces. Both occur with point-data records of reference type 11. Relation code 6 occurs only with point-data records of reference type 5. The value of a constraint with code 3 or 5 is its Offset parameter in centimetres. For a decoded scope of one constraint with code 3 whose parameter is a length, the decoder states a concentric joint only when that parameter is not driven, its value is zero, and its expression names no other parameter that the decoder binds. In all other cases the joint has the native kind `f3d:geometric_cylindrical_offset`, keeps the parameter as its native option `f3d:offset`, and charges `assembly.design-joint-unprojected` (DR-1187). The value of an angular constraint is its Angle parameter in radians. The u32 sense word of an angular relation at offset 40 is 2 for a constraint that at angle zero holds the outward normals of its two planar faces opposed. The decoder states such a constraint as an angle joint with opposed alignment. It assumes the same zero pose for each other angle of sense word 2 and for each other kind of operand. Reference type 11 names planar and cylindrical faces alike, and the zero pose of an angular relation on a cylindrical face is open, so the decoder reports `assembly.geometric-angle-sense-assumed` for every angle of sense word 2 (DR-1187). For another sense word it leaves the alignment unset and reports `assembly.geometric-alignment-native` (DR-1187). A connector of the joint names its face by the record index of the group's selection and by the point3d. The decoder reports this native face reference with `feature.design-operand-native`. A constraint set keeps its constraints as native options. If an owner has no unique scalar parameter of the required quantity, `assembly.design-joint-unprojected` names the owner record whose value the options omit.

A construction group of a constraint has type GUID `2CA5A1CD-C99B-4C9B-91AF-57989148E841`, base-type GUID `F8CD0BB3-2CE6-4236-8C1B-6D0638BF215F`, and version 1. It is 144 bytes. Its u32 member count at offset 21 is 1. Its marked member reference at offset 25 names a face-recipe selection of type `5662F619-2281-4AD9-93DC-1FCFDA1062E7`, version 3. The marked references at offsets 36 and 47 name the group's two operand locators. A point-data record of a constraint has type GUID `69EE2FA7-BCC7-449E-9CA9-976CEFDFED44`, version 3, and is 217 bytes. Its point3d in centimetres is three f64 values at offset 42. Its u32 reference type at offset 66 is 5 or 11. Three f64 values of -1.0 follow at offset 70. Its u32 selection count at offset 94 is 1, and the marked selection reference is at offset 98. The marked references at offsets 109 and 120 name the point's two operand locators. A selection of a group and the selection of the point of the same operand store the same asset UUID and the same context UUID. The two operands store different pairs. Each selection stores a u32 36 at offset 38, the asset UUID as 36 UTF-16 code units, a u32 36, and the context UUID as 36 UTF-16 code units.

An operand locator that a constraint scope or its relation record names is a 97-byte version-5 wide operand-path locator with identity flag 1. It has no paired indexed header: it ends at the indexed header of its first path record. Its marked reference at offset 56 names the operation table of the occurrence that the locator selects, and it has this form at every pose of that occurrence. The second locator of a group and of a point-data record states the pose of the operand before the scope, in the frame of the root component: it is the 97-byte form for the identity pose, and otherwise the 225-byte form with identity flag 0 and a row-major matrix at offset 68 with centimetre translation. This pose equals the matrix of the entry before that of the scope in the operation table of the operand. Where the table gives another pose, the decoder assumes that the operand is the occurrence of the table and reports `assembly.geometric-operand-pose-assumed` (DR-1188). The first locator of every group and of every point-data record names the operation table of the root component instance. The second names the operation table of the operand. The two locators of a relation record name the operation tables of the first and the second operand. These tables have type GUID `549FBB80-B890-473E-A5C0-415D3D9BF4E6` and version 4. The path of a table, by references or by occurrence numbers (§1.4 "**Occurrence poses through the timeline.**"), names the occurrence of the operand. The table of at most one operand stores an entry with a new pose for the scope: a marked reference to the scope, and either one byte 0 and a rigid row-major 4×4 matrix of 16 f64 values with centimetre translation, or one byte 1 for the identity pose. That operand is the moved operand. It is the first operand or the second operand. The table of the other operand stores no entry with a new pose for the scope. An entry that equals the entry before it states no new pose. A scope whose constraints hold at the poses before it moves neither operand, and neither table stores a new pose for it. The table of a moved operand stores one such entry for each `GeometricRelationship` scope that moves the occurrence. The matrix is the world pose of the moved occurrence that the scope solves, with the translation in centimetres. A later move of the occurrence by hand changes neither the entry nor the relation. A scope of several constraints stores one entry, the pose after all of its constraints. Two scopes on one occurrence store two entries, each the pose after its scope. The point3d of a point-data record is in the local frame of its operand, in centimetres: a point of the planar face, or a point on the axis of the cylindrical face. With flip word 2, the entry maps the point3d of the moved operand to the world position of the point3d of the other operand plus the Offset along the world outward normal of the face of the other operand. The world pose of the other operand is the entry that its own table stores for the latest earlier scope that moves it, or its placement when its table stores none. The entry is absolute, not relative to the other operand: with the other operand at a nonidentity pose, and with the other operand moved by an earlier scope, the entry composes with that world pose and no other. With flip word 1 the entry turns the occurrence a half turn about an in-plane axis of the face, and the Offset applies in the opposite direction. The operand order is the pick order of the constraint and does not select the moved operand. A `Move` feature on the moved occurrence after the scope, a rigid joint between a third occurrence and the moved occurrence, and the suppression and unsuppression of the constraint leave the entry unchanged. The occurrence placement of an occurrence made in the design equals the entry of its last scope in these cases, and the placement of an occurrence that only the rigid joint moves equals the joint's solved pose. The scope tail suppression bytes stay zero when the constraint is suppressed.

A tangent scope stores 9 references: two construction groups, four face-recipe selections, two point-data records, and a relation record of type `DDA7AA57-4065-45D1-99BF-7C50BCE992EC`, version 0, base-type GUID `A2D4EE52-1B04-42D2-836A-2219A0972213`, and 156 bytes. It stores no owner and no parameter. A center scope stores 13 references: three construction groups, three point-data records, six face-recipe selections, and a relation record of type `70E7FDEC-6434-433F-BB02-B8059512B02B`, version 0, with the same base-type GUID and 178 bytes. It stores no owner and no parameter. An angle scope that names a reference face stores 12 references: two construction groups, two point-data records, five face-recipe selections, a reference-entity record of type `F2A7590D-6654-4674-B393-A2AEF4FEC48A`, version 4, a scalar-parameter owner, and an angular relation record of 181 bytes.

The four direct-construction 421-byte `As-built` generations use one exact class and offset map:

| Scope primary / paired class | Scalar owner primary / paired class | Operand-carrier classes in reference order | Solved frame primary / paired class | Frame span; marker, matrix, and paired-header offsets | Limit source order and domain |
| --- | --- | --- | --- | --- | --- |
| `364 / 272` | `293 / 272` | `351 / 307`, `350 / 307` | `376 / 272` | 389 bytes; marker `+45..48 = 01 01 00 00`, matrix `+49`, pair `+389` | `AngleMinimum`, `AngleMaximum`; angular |
| `420 / 262` | `378 / 262` | `426 / 273`, `400 / 273` | `327 / 262` | 390 bytes; marker `+46..49 = 01 01 00 00`, matrix `+50`, pair `+390` | `DistanceMaximum`, `DistanceMinimum`; linear, reverse source order |
| `417 / 263` | `318 / 263` | `432 / 263`, `332 / 263`, `312 / 263`, `332 / 263` | `448 / 263` | 390 bytes; marker `+46..49 = 01 01 00 00`, matrix `+50`, pair `+390` | `DistanceMaximum`, `DistanceMinimum`; linear, reverse source order |
| `457 / 258` | `418 / 258` | `296 / 258`, `264 / 258`, `363 / 258`, `264 / 258` | `297 / 258` | 385 bytes; marker `+45..48 = 01 01 00 00`, matrix `+49`, pair `+385` | `DistanceMinimum`, `DistanceMaximum`; linear |

The two limit owners store evaluated values in the units of the placement owners: an angular limit in radians and a linear limit in centimetres.

The class-430/262 `Assemble` generation uses class-313 parameter-owner
records with 103-byte owner frames. Its 744-byte scope uses the compact
operand-frame form: operand references at offsets 24 and 164, transforms at
offsets 36 and 176, and the two operand-path locators at offsets 362 and 373
after the count at offset 358. Its 748-byte scope uses the standard form:
operand references at offsets 28 and 168, transforms at offsets 40 and 180,
and the two operand-path locators at offsets 366 and 377 after the count at
offset 362. Both forms have eight owners. Owner ordinals 0 through 3 are
placement lanes; ordinals 4 through 7 are angle, X, Y, and Z alignment lanes.
The class pair is part of the admission key because the same frame lengths
occur in other scope families.

The version-3 `Assemble` scope has type GUID
`8DFDD543-F823-43AA-BDAF-C638E023F0A0`. Its version-three prefix contains the
eleven-byte indexed header, nine zero bytes, and an expansion byte `E`.
`E = 0` selects the compact prologue; `E = 1` adds four zero bytes. A facing
byte and two zero bytes follow. Each of two connectors contains a nonnull
local construction reference, an identity byte, and a row-major rigid 4×4
matrix when the identity byte is `0`. Identity byte `1` supplies the identity
matrix. All nonnull references in the scope have width `W`: eleven bytes for
plain local references or 51 bytes for typed local references. A typed
reference's inline GUID equals its target's registered type GUID.

Four zero bytes precede four nonnull alignment-owner references in angle,
Z-offset, X-offset, Y-offset order. Two zero bytes and a u32 additional-owner
count `K` follow. A positive count supplies `K` nonnull owner references and
selects the extended tail below. A zero count does not exclude it. These
owners follow the four alignment owners in local-ordinal order and occur in
the scope reference table.
The zero-count form occupies six zero bytes. U32 locator count `2`, two
nonnull locator references, and a nonnull joint reference follow. The joint
reference selects a version-3, version-4, or version-5 record of type GUID
`7F5A0426-1D2A-4DC4-9F06-58631F69D2F5`, including a joint shared by several
scopes. A length-prefixed UTF-16 GUID with 36 code units and three zero bytes
precede the counted scope-reference table. The table contains `R` nonnull
references. The four alignment-owner targets occur in this table. The current history word, the length-prefixed UTF-16 stored feature-family name, and
feature ordinal follow the table. The tail contains eight zero bytes, a u32
associated-reference count `A`, `A` nonnull references, the three state bytes of
the feature item tail, each `0` or `1`, a
nonnull reference, an optional zero separator of length `S` (`0` or `1`), the
previous history word, a u32 word, a finite f64, an independent u32 word, a
nonnull reference, two flag bytes, a nonnull reference, and either two zero
bytes or a closing reference to the scope itself and one zero byte (`C = 1`).
The first flag byte is the no-result flag `s0` of the feature item tail. In
scope version 3, the second flag byte is the rolled-back flag `s1` of that tail:
`1` marks a joint after the saved rollback marker, with the first flag byte `0`
or `1`. In scope versions 4 and 5, the second flag byte is at the same position
of the tail; its meaning is open (DR-249). Each flag byte is `0` or `1`. In
scope versions 3 and 5, a scope of a suppressed joint can store the state bytes
`01 01 00` with the flag bytes `01 00`. In scope version 3, it can also store
the state bytes `00 01 00` with the same flag bytes. It keeps its connectors, locators and alignment owners.
Most scopes store `A = 0` and `C = 0`. Others store `A = 2`, naming the
scope itself and the second connector's construction record, together with
`C = 1`; what selects this form is open (DR-1081). With plain references,
`A = 2`, `S = 1` and `C = 1`, the tail from the feature ordinal to the paired
header is 109 bytes. The u32 `A` at tail offset 12 tells it from the 109-byte
tail with `A = 1` and an added reference. The zero byte at tail offset 52 tells
it from the 109-byte tail with `A = 2`, an added reference and `C = 0`, which
stores the added reference at that offset. With `A = 2`, `S = 0` and `C = 1`, the
tail is 108 bytes, and the previous history word is at tail offset 52; what
selects `S = 0` is open (DR-1042). With `A = 2`, `C = 1` and the added
reference of the extended tail below, the tail is 119 bytes, and the previous
history word is at tail offset 63. The 108-, 109- and 119-byte tails store no
byte `1` before the two flag bytes. A tail is read only when exactly one of
these readings ends at the paired header. Only the version-3 grammar
checks the type of the slot reference. When it does not read a 119-byte tail of
the registered `Assemble` type, the decoder keeps the scope without the slot
reference and reports `assembly.tail-slot-unverified`. The paired indexed
header closes the scope with the same record identity. The span from primary to paired header is
`190 + (R + 12 + A) * W + 128 * M + 4 * E + S + (W - 1) * C`, where `M` is the
number of explicit connector matrices. The span formulas of this section count
a stored feature-family name of eight UTF-16 code units. A name of `n` code
units adds `2 * (n - 8)` bytes to the span. Owner references select alignment lanes
independently of owner ordinals and owner count. Locator type GUID
`2E3AC990-483D-4A55-8662-C064B976A957` and its registered version select the
locator envelope. Its counted wrapper joins consecutive version-4 occurrence
paths of type GUID `96CBEA21-17E0-4BCB-BA77-04EA87B47934`. A path over
records `N+1` through `N+n` after the locator at index `N` has its wrapper at
index `N+n+1`. When `n` is greater than one, each of these records is a
version-4 typed path record with four identity GUIDs. In scope version 3, a
path of one such record with two or more keys can have its version-1 wrapper at
index `N+3`: the type table registers no record at index `N+2`, and the wrapper
directly follows the path record. This form has locator version 2 or 3. A
scope with such a path is read with this grammar also when it has one of the
fixed spans below or one of the class pairs 283/264 and 347/260. A joint with
such a path names its operands only when the keys of each connector select a
projected occurrence or the component that owns the scope completely. In each other case the operand containers are open (DR-490): the joint keeps
native operands, and `assembly.connector-operands-assumed` and
`assembly.motion-binding-assumed` are reported. The ordered
occurrence GUIDs traverse child occurrences within the selected insertion,
including child occurrences that insert another document. The scope
connector belongs to the innermost occurrence in that path.

The extended version-three tail adds a nonnull reference immediately after
the first tail reference and uses `S = 0`. It stands in the null reference
slot after the tracked-results table of each timeline item ("**Feature item
tail.**"). Its target has type GUID
`074F9459-89C2-4B7D-8AB4-DCE67AE944FE`, version 1, and is the record that the
other timeline items of the stream name in the same slot. The reference states
no property of the joint, in its plain and in its typed spelling. Its span is
`190 + (R + K + 13 + A) * W + 128 * M + 4 * E + (W - 1) * C`. The native alignment retains
this additional reference and its marker offset as `additional_tail_reference`.
The plain-reference tail, from the feature ordinal through its final zero
bytes, has the fixed fields in
[the layout table](../../layouts/f3d.md#assembly_version_three_extended_tail).
The typed-reference extended tail has four 51-byte references with inline
type GUIDs. Its previous-history word follows the added reference. Its fixed
fields are in [the typed layout table](../../layouts/f3d.md#assembly_version_three_typed_extended_tail).

A fixed `Assemble` layout below can also read a version-3 scope. The decoder
reads such a scope with the version-3 grammar when all these conditions hold:

- The span is 627, 633, 637, 692, or 732 bytes, and the class pair is not
  283/264 or 347/260.
- `K` is `0`, and both connectors store a matrix.
- The alignment-owner references name the alignment lanes of the fixed layout:
  angle, Z, X, and Y.
- The four alignment owners are the last four entries of the reference table, in
  the order angle, X, Y, and Z. The owners of the scope have the count and the
  local ordinals of the fixed layout.
- Both locator references name typed operand paths.
- The joint reference, the state bytes, and the tail are those of the version-3
  grammar.

The joint then states the facing, and the first key of each path places its
occurrence. A joint reference to a record at another index that does not bind
is open (DR-250), and the decoder reports `assembly.motion-binding-assumed`.
Flag bytes other than `00 00`, and other than `01 00` in a suppressed scope, are
open (DR-249), and the decoder reports `assembly.no-result-paths-assumed`. The
operand paths are assumed to name the operands in both cases. A scope with a
path that skips its wrapper index follows the rule above. When the version-3
grammar and a fixed layout both read another version-3 scope, the decoder uses
the grammar. It uses the fixed layout only when that layout alone gives the
operand paths, or when the grammar does not read the scope. Where that layout
stores no facing byte, the decoder reports `assembly.scope-grammar-unread`: the
joint states no facing, and the joint reference and the flag bytes are not read
for it.

Version 5 uses the same type GUID and field order with these extensions.
Its joint reference selects type version 6.
Nine zero bytes follow the facing byte's two zero bytes. Each connector
stores six zero bytes between its reference and identity byte, and an
LP-UTF16 GUID of 36 code units after its identity byte or explicit matrix.
Two zero bytes follow the angle-owner reference. In the tail with a filled slot,
an additional nonnull reference follows the first tail reference. A null slot,
one zero byte, can stand in its place (DR-1042); the span formula below is that
of the filled slot. This tail uses separator length
`S = 0`. It stores u8 `1` before its two flag bytes, and its last reference
follows them directly. The meaning of `0` in place of that byte is open
(DR-249). Version 5 uses eleven-byte plain local references. Its span is
`377 + (R + K + 12 + A) * 11 + 128 * M + 4 * E + 10 * C`. The four explicit owner references
select angle, Z, X, and Y lanes.
An additional-owner run follows the four explicit alignment references.
It stores two zero bytes, a u32 count `K`, and `K` nonnull plain local
references. These references name the scope's additional parameter owners
in local-ordinal order, starting at ordinal four. Their targets also occur
in the scope reference table. Each additional reference follows the count
or the preceding reference without padding. The four alignment owners
remain separate from this run.
Additional owners carry rotation and translation limits and rest values,
including `RotateMinimum`, `RotateMaximum`, `RotateRest`, `SlideMinimum`,
`SlideMaximum`, `SlideRest`, `YawMinimum`, `YawMaximum`, `YawRest`, and `RollRest`.
The version-five
expanded two-matrix layout with `R = 16` spans 945 bytes; its complete field
table is in [the layout table](../../layouts/f3d.md#assembly_version_five_scope).

The expanded version-four scope with connector GUIDs spans 810 bytes. It has four reference-table entries. It uses the version-four prologue, eight prologue zero bytes, six connector zero bytes and version-four tail. Each explicit connector matrix is followed by an LP-UTF16 GUID, as in version five. The matrices start at 54 and 276, the GUIDs at 182 and 404, the owner references at 484, 495, 506 and 517, the locator references at 538 and 549, the joint reference at 560 and the reference count at 650. The joint type version is 5. The added two GUIDs account for 152 bytes relative to the expanded version-four two-matrix form without GUIDs. Relative to the compact 809-byte version-five form, expansion adds four bytes, the prologue has one fewer zero byte and the angle lane has two fewer zero bytes. The net span difference is one byte; it is not an extra tail field.

A version-four connector without a connector GUID can store five zero bytes instead of six between its plain local reference and identity byte. Its prefix is 17 bytes. The identity byte is at offset 16; an explicit matrix starts at offset 17. Select this prefix only when the complete two-connector scope grammar, owner run, locator references, reference table, and tail match. Try the six-zero prefix first.

Version 4 uses the version-5 extensions with these differences. Its joint
reference selects type version 5. [Eight zero bytes](../../layouts/f3d.md#assembly_version_four_prologue)
follow the facing byte's two zero bytes. Each connector stores a plain local
reference, six zero bytes, an identity byte, and its explicit matrix when
the identity byte is zero. The second connector follows the first connector
frame directly. Four zero bytes follow the second connector frame. No zero
bytes follow the angle-owner reference. Its span is `222 + (R + K + 12 + A) * 11 + 128 * M + 4 * E + 10 * C`.

The span formulas count the eight code units of the stored family name
`Assemble`. A stored family name of `L` UTF-16 code units adds `2 * (L - 8)`
bytes to the span.

Each connector reference identifies a construction in its Design stream.
The operand path supplies the occurrence or document context that contains
that construction. The connector frame and alignment values remain fields
of the scope independently of the referenced occurrence's placement.

A connector reference can name a `JointOrigin` scope of the same stream. The
all-zero occurrence key of a root path names the document root and no
construction. When the path of a connector is the root path and its reference
names exactly one `JointOrigin` scope whose solved frame is read, the connector
stands on that joint origin. Its pick is the `JointOrigin` datum when that scope
has a timeline position, and thus a feature. The connector frame remains the
matrix that the scope stores. When the scope has no timeline position, or the
reference names no such scope or more than one, the connector stands on the
component of the document root. A connector with an occurrence path keeps the
occurrence that the path selects as its pick.

The scope matrices are operand-local connector frames. Let `C0` and `C1` be
these frames after composition with their operand poses. The mate equation
is `C0 = C1 * T(X, Y, Z) * Rz(angle) * F`. Angle is in radians; offsets and
matrix translations are in centimetres. Facing byte `0` selects identity
`F`; byte `1` selects a half-turn about the local X axis. The product order is
translation, rotation, facing. This equation defines the joint
relation. Occurrence transforms retain their stored placement.

CADIR decision: a joint offset places the second frame in the first, so it is
the inverse of this relation: `C1 = C0 * T(x, y, z) * Rz(a) * F`. For aligned
frames, `(x, y, z) = -Rz(-angle) * (X, Y, Z)` and `a = -angle`. For opposed
frames, `(x, y, z) = Rz(angle) * (-X, Y, Z)` and `a = angle`. A scope without a
facing byte takes the sense of its placed frames. Where they do not give it,
the offset is that of aligned frames, and `assembly.joint-offset-assumed` names
the joint.

The limits, the rest and the driven value of a joint freedom count from the
offset position: the value 0 is the pose of the mate equation. For aligned
frames, a translation value adds to the component of the offset along its axis, `x`, `y` or `z` of
`C1`, also when the joint has a rotation. A rotation value about z adds to the
angle, and the axis of a pin-slot or planar joint goes through the origin of
`C0`. A rotation value about x or y of aligned frames, without an angle offset,
is a right-handed turn of `C0` about that axis of `C1`. DR-4684 holds the forms without a settled
reading.

CADIR decision: limits and rest are stated in the coordinate of the joint
offset, with the offset included. For an offset component `o` and a stored value
`v` on one axis, the coordinate is `-(o + v)` for aligned frames. For opposed
frames it is `o + v` on y and z, and `-(o + v)` on x. A change of sign exchanges
the minimum and the maximum. Two kinds of values stay as stored: a translation
of a joint that also turns about another axis, and a value on x or y of a joint
with an angle offset. Their coordinate depends on the turn, and
`assembly.joint-limits-assumed` names the joint. The same loss names a joint
whose frames give no sense, where the coordinate on y or z is that of aligned
frames, and a joint of opposed frames with a limited translation or a limited
rotation about x or y (DR-4684). Native options and source settings keep the stored value.

The expanded two-matrix version-5 `Assemble` scope with sixteen reference-table
entries spans 945 bytes and uses the wide operand-frame form. It stores
`u8 1` at offset 20, four zero bytes, the frame-sense byte at offset 25, and zero
bytes at offsets 26 through 36. Its operand references are at offsets 37 and
259. Seven zero bytes follow each reference, rigid row-major transforms start
at offsets 55 and 277, and an LP-UTF16 GUID follows each transform. Its explicit
owner references select angle, Z, X, and Y alignment lanes. The
operand-path-locator count is at offset 537 and the two marked locator
references are at offsets 541 and 552.

The 806-, 850- and 861-byte `Assemble` scopes use the compact wide
operand-frame form. Bytes 11 through 20 are zero, byte 21 is the frame-sense byte,
bytes 22 through 31 are zero, the operand references are
at offsets 32 and 254, seven zero bytes follow each reference, rigid
row-major transforms start at offsets 50 and 272, and an LP-UTF16 GUID follows
each transform. The four parameter owners are the angle, X, Y, and Z alignment
lanes in owner-local order and are the first four entries of the reference
table. A u32 limit-owner count at offset 526 is `0` in the 806- and 861-byte
scopes. The 850-byte scope stores count `2` and the marked references to its
two limit owners, owner-local ordinals 4 and 5, at offsets 530 and 541; its
six owners are the first six entries of the reference table. The two
operand-path locators are wide operand-path locators; their marked references
are at offsets 534 and 545 in the 806- and 861-byte scopes and at offsets 556
and 567 in the 850-byte scope, after the count 2.

A frame-sense byte uses the facing term of the version-3 mate equation. An operand frame that names an occurrence path is in the space of the path's innermost occurrence. The frame sense is the projected joint's `operands.frame_sense`.

The explicit-frame and identity locator pair does not distinguish an As-built rigid joint from a rigid group. Face, sketch-line and point selection can use the same locator envelopes and prefix. A geometry kind must come from the referenced construction data, not the locator span or prefix word. An owner-filtered path match count of zero does not imply that the complete path is unbound; document and insertion context must be checked separately.

A registered version-four locator of type `2E3AC990-483D-4A55-8662-C064B976A957` and span 215 bytes uses ten zero bytes at offsets 11 through 20 and a zero byte at 21. Bytes 22 through 55 have no admission constraint. The null construction byte is at 56, flag 0 at 57, rigid matrix at 58, zero separator at 186, scope backlink at 187, wrapper reference at 198, discriminator 2 at 209, and two zero tail bytes at 213. Its matrix supplies the As-built operand frame. When the u32 prefix word at 39 is outside 2 or 3, or bytes 43 through 55 contain a nonzero byte, reading this matrix assumes that the unaccounted prefix leaves the frame unchanged.

A wide version-five locator has prefix word 2 or 3. A null construction reference occupies one zero byte at 56. With flag 0 at 57, the rigid matrix starts at 58, the separator is at 186, the scope backlink at 187, the wrapper reference at 198, the discriminator at 209, and the two-byte zero tail at 213. This null-construction matrix locator spans 215 bytes. The span, matrix and scope backlink do not select the locator grammar by themselves. Admission also requires the registered locator type and version, prefix word 2 or 3 at offset 39, and the thirteen zero bytes at offset 43. A different version-five prefix remains uninterpreted even when the null-construction suffix matches. For version-three, version-four and version-five Assemble scopes, the scope connector supplies the operand frame; the locator path supplies its occurrence qualifier.

The null-construction identity variants span 77 bytes with a null wrapper and 87 bytes with a present wrapper. Their flag is 1 at 57, separator at 58, backlink at 59 and wrapper at 70. The discriminator and zero tail start at 71 and 75 for the 77-byte form, and 81 and 85 for the 87-byte form. A qualified operand requires a present wrapper.

A wide operand-path locator is the locator of the 945-, 806-, 850- and 861-byte `Assemble` scopes.
Its record type GUID is `2E3AC990-483D-4A55-8662-C064B976A957`. Its eleven-byte
header is followed by 28 zero bytes, a u32 prefix word at offset 39, 13 zero bytes,
a nonzero marked same-segment reference at offset 56, and an identity flag byte
at offset 67. Flag `0` is followed by a row-major rigid 4×4 transform at offset
68; flag `1` stores no transform. One zero byte follows the flag or the
transform, then a marked backlink to the assembly-operation scope, a marked
reference to its wrapper record (`N+2`, or `N+n+1` when the path continues),
u32 value 2, and two zero bytes. The locator
is 97 bytes with flag `1` and 225 bytes with flag `0`. Its path record and
wrapper follow it as in the common locator, or its typed path continues over
further typed path records `N+2` through `N+n`: the wrapper is then record
`N+n+1`, stores path count `n` at offset 22 and a marked reference to each
path record in order from offset 26, and is `37 + 11(n-1)` bytes. The
continuations' occurrence GUIDs extend the occurrence path in order. Each
record keeps its own four identity GUIDs in record order, so a path over `n`
records has `4n` identity GUIDs; when its root occurrence is not local, the
first record's first identity GUID is the unresolved external-document
identity. In the linked-child-proxy form, this identity equals the linked source document's asset ID. The next path record's occurrence key equals an occurrence GUID in that source document, rather than an occurrence GUID in the target document. Its first identity GUID also identifies the source asset. This relation identifies a source member; it does not supply the target insertion occurrence or import the source document. Separate exports must not be joined by file name or by asset identity alone when more than one insertion is possible. The decoder retains the manifest Design asset GUID in its archive member scan cache. During archive merge, each decoded source insertion is registered under that GUID. An external assembly operand selects matching insertions by its first identity GUID, then descends through its retained source occurrence keys. A direct linked member selects the insertion itself; a child proxy selects its child occurrence. The first occurrence key belongs to the target insertion. It is matched against the insertion's retained occurrence key before source-child descent; the next key belongs to the occurrence in the source document. Repeated insertions of one source can share the asset identity and source-child key while retaining different first keys. A known insertion key that does not match the member is not replaced by an asset-only selection. A rigid group recreated after a link is broken uses a single local path record containing the copied parent occurrence key followed by its child occurrence key. Both keys resolve in the target document; this is the existing local path grammar. An old group with an unmatched leading key is not repaired by dropping that key. The join is applied only when it has one distinct result. Missing source records, ambiguous insertions or an incomplete source-key descent retain the external operand and charge `assembly.linked-member-unjoined`. This operation changes operand bindings only; stored occurrence transforms are unchanged. The unmatched leading key of a link-broken two-key path is not discarded. Each record's occurrence identity lists are kept in record order.

The class-283/264 and class-347/260 `Assemble` generations use class-289
parameter-owner records with 103-byte owner frames. Both use the standard
operand-frame prefix: operand references are at offsets 28 and 168, rigid
row-major transforms start at offsets 40 and 180. In the direct-path subform,
the operand-path-locator count is at offset 362 and the two marked locator
references are at offsets 366 and 377. The second transform ends at offset 308. The variable reference
trailer can start at that offset; there is no fixed zero tail marker. The total
scope span varies with the owner and reference trailers. Owner ordinals 0 through 7 are two placement groups. Owner ordinals
8 through 11 are the signed angle and signed local X, Y, and Z alignment
lanes. Further owners are complete four-lane placement groups, optionally
followed by one two-lane minimum/maximum limit group. The owner count is
therefore `12 + 4n` or `14 + 4n`. The four alignment-owner references occur
once as one contiguous run in the scope reference table; their position is
not fixed because operand and additional-owner references can precede or
follow them.

The class-406/261 `Assemble` scope is a 671-byte standard form. It has six
owners; the final two owners are its alignment lanes. Its two operand
references are at offsets 28 and 168, and their row-major rigid transforms
start at offsets 40 and 180. The operand-path count is at offset 384, with
marked locator references at offsets 388 and 399. The paired class-261 header
starts at offset 671. Each locator uses the fixed 190-byte envelope and the
37-byte wrapper; the path record is class-307 and uses the fixed four-identity
path form.

The class-388/266 `Assemble` scope is a 968-byte legacy form. It has 28 owners.
The class-388 form stores `01 00 00 00 00 01` at offsets 20 through 25.
The two marked operand references are at offsets 28 and 168.
The two row-major rigid operand transforms start at offsets 40 and 180.
The four alignment lanes are owner-local ordinals 4 through 7.
The class-388 form stores u32 value 35 at offset 478.
Thirty-five marked same-segment reference entries occupy offsets 482 through 866.
The first 24 alignment-scope owner references are at scope reference positions 0 through 23; the final four owner references are at positions 30 through 33.
The paired class-266 header starts at offset 968.
The class-388 form stores operand-path locator count 2 at offset 362. The two
marked operand-path locator references occupy offsets 366 and 377. The marked
external component reference follows the operand-path locator run. The
class-388 form stores a 36-code-unit LP-UTF16 component identity at offset 399.
The fixed scope trailer stores four `ff` bytes at offset 867.
The UTF-16LE kind length is 8 at offset 871.
The kind payload is `Assemble`.
The feature ordinal follows the kind payload at offset 891.

The class-383/258 `Assemble` scope is a 1011-byte standard form. Its 20
parameter owners all use the class-284, 103-byte owner frame. Owner ordinals
0 through 7 and 12 through 19 are placement lanes. Owner ordinals 8 through
11 are the signed angle and signed local X, Y, and Z alignment lanes. The
scope reference table has 38 entries. Entries 0 through 11, 20 through 23,
and 33 through 36 are the owners in ordinal order. Entries 12 through 19
and 25 through 32 are two interleaved operand envelope groups. Entries 24
and 37 are the two operand carriers. The operand references are at scope
offsets 28 and 168, and their row-major rigid transforms start at offsets 40
and 180. Bytes 308 through 311 are zero. The paired class-258 header starts
at offset 1011.

Each operand envelope has a leading class-387 frame, an identity class-359
frame, a child class-387 frame, a second identity class-359 frame, two
class-394 face frames, and one class-359 identity frame after each face. The
leading and child class-387 frames are 188 and 199 bytes; each class-394
frame is 215 bytes; every class-359 frame is 282 bytes; and every paired
header is class 258. The leading class-387 frame references its class-359
identity at +70 and the owning scope at +177. The child class-387 frame
references its class-359 identity at +70, its leading class-387 frame at +81,
and the owning scope at +188. Each class-394 frame references its class-359
identity at +97 and the owning scope at +204. A class-359 identity stores
two 36-code-unit LP-UTF16 GUIDs at +37 and +113 and the owning scope
reference at +271. The four identities in one operand envelope contain the
same two GUID values.

Each operand carrier is a 410-byte class-378 frame. Its matrix at +49 equals
the corresponding scope transform. It references the child class-387 frame
at +197, the second class-394 frame at +212, the first class-394 frame at
+223, and the owning scope at +399. Four placement-owner references occupy
+242, +253, +264, and +275. Repeated references to the child, first face,
and second face occur at +290, +301, and +312. The carrier paired class-258
header starts at +410. A scope operand reference resolves only when it names
the carrier at the corresponding reference-table position and every fixed
envelope, identity, matrix, owner, and scope backlink above agrees. The
carrier and identity envelopes are the path locator and wrapper for the
external operand; the leading class-359 identity is also the path record.

An `Assemble` or `As-built` scope stores finite alignment parameter owners.
The serialized frame length and total owner count select the lane layout in
fixed-span generations. The class pair is an additional admission key for the
744- and 748-byte forms and is the primary admission key for the variable-span
class-283/264 and class-347/260 generations.

An ownerless As-built scope of type `AA8B3D40-B67D-4AF1-B3CF-E1E00279B5F0` version 1 spans 334 bytes with the eight-code-unit family name. Ten zero bytes follow its indexed header. Two leading references start at offsets 21 and 32. The additional-owner count at offset 43 is zero. The locator count at offset 47 is two; the member locator references start at offsets 51 and 62. The joint reference at offset 73 names the joint whose index is one less than the scope. An LP-UTF16 GUID starts at offset 84. Three zero bytes precede the reference-table count at offset 163. Five marked references start at offset 167. The scope stores no alignment parameter owners; its alignment angle and offsets are zero. The member locators supply the two operand-local connector frames and the occurrence paths supply their component contexts. These locators use the registered version-5 wide locator grammar. The feature ordinal starts at offset 246 and the scope has an 88-byte tail, the 78-byte feature item tail with a reference in its null reference slot: the state bytes are at tail offset 16, the byte `1` at 72, `s0` at 73, and `s1` at 74. The scope of a joint or a rigid group whose timeline item is suppressed stores the state bytes `00 01 00` with `s0 = 1` and `s1 = 0`. The leading references and the five table members remain native.

Joint connector references state relations and participant identity. They supply no occurrence placement. A root-contained occurrence with a saved current table pose uses that pose even when a newly admitted joint references the occurrence. A qualifier-only placement contributes no component-operation transform during nested expansion. A rigid group with only one resolved distinct member retains its native locators; the neutral RigidGroup requires two distinct members.

Each rigid-group locator `L` is the group frame in its member's frame: `W_a * L_a = W_b * L_b` for the world poses `W`. A group can name a linked design twice: through the contained occurrence, whose locator follows the current pose, and through the holder, whose locator keeps the insertion pose. The decoder does not read the holder's locator when the group also names its contained occurrence.

Where the stored poses of a group disagree, the decoder assumes that the frame shared by the most members is current (DR-3806). At least two members, one of them with a stored pose, must share it, and no other frame can have as many. Each direct member outside that frame takes `W = F * inverse(L)`. A contained occurrence `c` with pose `C` in its linked holder carries the holder: the holder takes `W = F * inverse(C * L_c)`. A direct member whose pose an operation states keeps that pose; a holder that a contained occurrence carries moves also when an operation states its pose, because that pose is the insertion pose. The decoder charges `assembly.rigid-group-majority-assumed`. Without such a frame every member keeps its stored pose. A member whose owners hold each other, or whose pose is not finite or has no inverse, keeps its stored pose and gives the group no frame; the decoder charges `assembly.rigid-group-member-unplaced`.

A rigid-group member whose admitted root path contains the null occurrence GUID and no descent keys names the owning definition itself. Its neutral occurrence path is empty where the paths of the group start at that definition; otherwise it leads to the occurrence that places the definition. Where several occurrences of one document place it, the member stands in the occurrence that holds other members of the group. Where none or more than one of these occurrences holds other members, the occurrence is open (DR-4317): the decoder assumes the first one with the identity world pose. Without one, it assumes the first occurrence, which then gives the other members no pose. It charges `assembly.rigid-group-origin-unplaced` in both cases. The path of the member and the pose that it gives the other members come from the same occurrence. In a member design of an archive, the occurrences are those of the instance that states the group, their world poses are the poses in the coordinates of that design, and the decoder takes no pose for the other members from the origin. Where the paths start at another definition and no occurrence places the owning one, the member is the root of the design, and the decoder charges the same loss. A root member and one concrete child occurrence are two distinct group members. A native root object with an unrecognized object identity remains an unresolved member. The decoder keeps a member that resolves to no occurrence as a native option of the group and reports `assembly.operand-descent-unresolved`. A member without an occurrence path has the index of its referenced record there.

The ownerless As-built form has a counted limit-owner extension. With `K` additional owners it spans `334 + 22K` bytes. The count at offset 43 is `K`; its `K` eleven-byte marked owner references start at offset 47. The locator count, both member references, joint reference, GUID and reference-table count shift by `11K` bytes. The reference table has `5 + K` entries and includes each additional owner exactly once. The scalar alignment remains zero. For two slider limit owners the frame is 378 bytes and the reference table has seven entries; this is distinct from the 378-byte four-alignment-owner form with nine entries. The motion record supplies the active freedom and limit flags and values. An As-built member can use a version-4 or version-5 null-construction locator: its 215-byte matrix form has a null reference at 56, identity flag zero at 57, matrix at 58, separator at 186, scope backlink at 187, wrapper reference at 198, discriminator 2 at 209 and two zero bytes at 213. Its frame belongs to the occurrence named by its path; the null construction reference selects the locator's own frame. This form applies to a joint owned by a nested component as well as a root joint.

A placement-ordered wide As-built scope with a present empty property block stores presence byte 1 at offset 20 and property count zero at offset 21. Fields from the additional-owner count onward shift four bytes. The zero-additional-owner form spans 382 bytes with nine table entries; its locator references are at offsets 55 and 66, and its reference count is at 167. The two-additional-owner form spans 426 bytes with eleven table entries; its locator references are at offsets 77 and 88, and its reference count is at 189. The three-additional-owner form spans 448 bytes with twelve table entries. The additional-owner run and the table cardinality select the layout together with the property block. Each member locator uses its registered locator grammar, including the null-construction matrix form when the selected occurrence supplies the context.

The 381- and 403-byte `As-built` scopes store an empty property block. A presence
byte of one at offset 20 precedes a zero u32 property count at offset 21. The
zero u32 additional-owner count is at offset 47. The u32 locator count is two at
offset 51. The two marked locator references at offsets 55 and 66 precede the
marked joint reference at offset 77. The joint has index one less than the
scope. The u32 reference count at offset 167 is nine in the 381-byte scope
and eleven in the 403-byte scope. The four alignment owners appear once and
contiguously in the reference table in `OffsetX`, `OffsetY`, `OffsetZ`, and
`AngleZ` order.

The 399-byte `As-built` form and the 627-, 633-, 637-, and 692-byte `Assemble`
forms have exactly four owners. All four are alignment lanes in owner-local
order: signed angle, signed local X offset, signed local Y offset, and signed
local Z offset. The 378-, 422-, and 444-byte `As-built` forms are one form
with a counted run of additional owners. It stores the u32 additional-owner count `K` at
offset 43 and `K` marked owner references at offsets `47 + 11k`; its frame is
`378 + 22K` bytes and its reference table has `9 + K` entries. `K` is `0` in
the 378-byte form, `2` in the 422-byte form, and `3` in the 444-byte form. Its
owners are the `OffsetX`, `OffsetY`, `OffsetZ`, and `AngleZ` lanes at
owner-local ordinals zero through three, followed by the `K` additional owners in
the order of their references; its alignment angle is the `AngleZ` value and
its offsets are the other three. The four alignment owners appear once and
contiguously in the reference table, and every additional owner appears in it. The 378-byte form stores nine reference-table entries, with the four alignment owners at zero-based positions five through eight. The reference-table counts are at offsets 163, 185, and 196 in the 378-, 422-, and 444-byte forms, respectively. The 444-byte form's additional owners are the parameters named `SlideMinimum`, `SlideMaximum`, and `SlideRest`, in that order. Its stored owner value and the joint record's rest value are equal in both 444-byte scopes: each stores `0.0` cm, equivalent to `0.0` mm. The 604-byte datum-envelope form, the 732-byte joint form, and
the class-430/262 744- and 748-byte forms have exactly eight owners. Their
four placement owners are at local ordinals zero through three, and their four
alignment owners are at ordinals four through seven in the same angle, X, Y,
and Z order. The class-406/261 671-byte form has exactly six owners: four
placement lanes followed by its two alignment lanes. The 705-byte form has
exactly six owners: one group of `OffsetX`,
`OffsetY`, `OffsetZ`, and `AngleZ` placement lanes followed by `alignAngle`
and `alignOffset`. The 772-byte form has exactly ten owners: two such
placement groups followed by `alignAngle` and `alignOffset`. The final scalar
of each axial form is an alignment offset and maps to local Z. Joint forms store two
operand frames. The 627-, 637-, and 692-byte
forms store marked operand construction references at offsets 28 and 168 and
row-major rigid 4×4 operand-local-to-model transforms at offsets 40 and 180.
The 633- and 732-byte forms store the references at offsets 24 and 164 and the
transforms at offsets 36 and 176. The 705- and 772-byte forms store operand
references at offsets 28 and 167 and transforms at offsets 39 and 178. In the
378-, 399-, 422-, and 444-byte `As-built` forms, the locator records store
the operand construction references and transforms. The 378-, 422-, and
444-byte forms' locators are wide operand-path locators: each operand frame is its wide locator's nonzero
reference and transform, or the identity when the locator's identity flag is 1.

An `As-built` scope of type `AA8B3D40-B67D-4AF1-B3CF-E1E00279B5F0` version 1
with no additional owners can use two version-3 locators. Each locator has
either the compact null-construction layout or the ordinary construction
layout. The owner count at offset 43 is zero and the
locator count at offset 47 is two. The two locator references are followed
by a marked reference to the version-4 or version-5 joint at the scope index
minus one.
The reference-table count at offset 163 is seven or nine. The four alignment
owners occur once and contiguously in the reference table, in local order
`OffsetX`, `OffsetY`, `OffsetZ`, `AngleZ`. The scope tail from the feature
ordinal occupies 87 bytes. With the eight-code-unit name the scope spans
355 or 377 bytes. Each locator supplies one frame and its wrapper
names the typed occurrence paths in operand order.

The wide locator identity frame is 97 bytes. Its zero separator is at offset
68, scope backlink at 69, wrapper reference at 80, discriminator at 91, and
two zero tail bytes at 95. The wide locator matrix frame is 225 bytes. Its
matrix is at offset 68, zero separator at 196, scope backlink at 197, wrapper
reference at 208, discriminator at 219, and two zero tail bytes at 223.

An `As-built` joint of two members without freedoms has the scope layout of a
two-member rigid group. The kind code of the joint record tells them
apart: `11` is a rigid group, and `0` is a joint in type versions 4 to 6. A
joint record stores, after its indexed header, eight zero bytes and the parent
run, the property block, the version fields, and the six freedom slots of
"**Joint freedoms.**". In type
versions 5 and 6 the u32 kind code follows six zero slots. In type versions 3
and 4 the u32 connector count follows the slots. Each connector is an identity
flag byte, a 128-byte row-major matrix where that flag is `0`, a u32 path count,
that many references to occurrences, and a reference to the component where the
path starts. The u32 kind code follows the last connector. An LP-UTF16 name, a
zero byte, and a reference to the joint list of the component, or a null
reference, end the joint record in every version. The name is empty while the
joint has its default name. A scope with more
than two members is a rigid group.

A joint record stores the u32 ordinal of the joint in its component. The
ordinal follows the kind code in version 5. In version 6 one zero byte
separates the two. A zero byte follows the ordinal in versions 4 to 6. The
kind codes are:

| Code | Kind |
| ---: | --- |
| 0 | `Rigid` |
| 1 | `Revolute` |
| 2 | `Slider` |
| 4 | `Cylindrical` |
| 6 | `Pin-Slot` |
| 7 | `Planar` |
| 8 | `Ball` |
| 11 | `Rigid Group` |

Whether `0` in version 3 is a joint is open (DR-4277).

A rigid-group scope has no parameter owners and stores the kind `As-built`.
Its member count `N` is at least two. The ordinary two-member rigid-group
scope has five tail widths: 257/76, 258/77, 259/78, 268/87, and 269/88
bytes (frame/tail).
Its indexed header occupies offsets 0 through 10;
eight zero bytes follow it. The leading-block presence byte at offset 19
and the property-block presence byte at offset 20 are zero. A zero separator
is at offset 21. A marked pathless-locator reference is at offset
22, four zero bytes are at offset 33, the u32 member count is at offset 37,
and the first marked member-locator reference is at offset 41. References are
eleven bytes. The next member reference is at offset 52. For two members,
the joint reference is at offset 63, the LP-UTF16 GUID is at offset 74,
three zero bytes are at offset 150, the empty reference-table u32 count is
at offset 153, the history-state u32 is at offset 157, and the LP-UTF16
`As-built` kind starts at offset 161. Its feature ordinal and scope tail
start at offset 181. For `N` members the joint reference and all later
fields shift by `11(N - 2)` bytes. The paired indexed header starts at
`159 + 11N + T`, where `T` is the tail width.

An alternate ordinary prologue stores nine zero bytes after its indexed
header. The leading-block presence byte at offset 19 is zero. The
property-block presence byte at offset 20 is 1, and the u32 property count
at offset 21 is zero. This is a present, empty property block. The canonical
form has property-block presence 0 and no property count. A zero separator
follows the block at offset 25 in the alternate form and offset 21 in the
canonical form. Both forms have no property entries; a nonempty property
block is outside these fixed layouts.
The alternate form's marked pathless-locator reference is at offset 26.
Four zero bytes at offset 37 precede the member count at offset 41.
Its member references start at offsets 45 and 56. The joint reference and
all later fields are four bytes after the corresponding canonical fields.
The alternate ordinary form uses the same member count, eleven-byte references,
empty reference table, and ordinary tail grammar. Its paired indexed header
starts at `163 + 11N + T`.

The ordinary rigid-group tail starts at the end of the LP-UTF16 kind.
It stores a nonzero u32 feature ordinal, twelve zero bytes, three state bytes, an eleven-byte
local reference at offset 19, an optional reference slot,
the preceding history-state u32, a u32, an f64, a u32, a local reference,
a variable-width field, a final local reference, and two zero bytes.
The optional reference slot is absent, a null reference of one zero byte,
or an eleven-byte local reference.
The variable-width field starts with a tag byte: tag 0 selects two bytes
in total; tag 1 selects two or three bytes in total. Other tags are refused.
The slot form and the field width are independent.

The three state bytes at offset 16 store two suppression flags and the unevaluated flag. Each flag is 0 or 1.
The two bytes before the final local reference store the no-result and rollback flags.

The 76-byte tail has an absent slot and a two-byte field.
The history-state word is at offset 30; the u32, f64, u32, and next local
reference are at offsets 34, 38, 46, and 50. The variable-width field is at
offset 61, the final reference at 63, and the two zero bytes at 74.
A three-byte field moves the final reference and zero tail one byte later and gives a
77-byte tail. The 88-byte tail has an eleven-byte reference in the slot at
offset 30 and a three-byte field. The history-state word is at offset 41; the u32, f64,
u32, and next local reference are at offsets 45, 49, 57, and 61. The field
is at offset 72, the final reference at 75, and the two zero bytes at 86.
A two-byte field moves the final reference and zero tail one byte earlier
and gives an 87-byte tail.

The null slot is one zero byte at offset 30. The history-state word is at
offset 31; the u32, f64, u32, and next local reference are at offsets 35, 39,
47, and 51. The field is at offset 62. A two-byte field gives the
null-slot 77-byte tail: the final reference is at offset 64 and the two zero
bytes are at offset 75. A three-byte field gives a 78-byte tail.

The slot form and the field width are selected by unique exact closure.
Each slot form gives one candidate position for the field tag, and tag 1
gives one candidate for each field width. Each
candidate must have valid local references and zero runs. Exactly one
candidate ends at the paired indexed header. Zero or multiple complete
candidates are refused. The member count and kind end also close the
scope prefix.

The typed two-member rigid-group scope is 537 bytes. Its indexed header and
eleven zero bytes have the same positions. The pathless-locator reference at
offset 22 is a 51-byte typed local reference. Four zero bytes start at offset
73. The u32 member count is at offset 77; the typed member-locator references
start at offsets 81 and 132. The typed joint reference is at offset 183,
the LP-UTF16 GUID is at offset 234, three zero bytes are at offset 310,
the empty reference-table u32 count is at offset 313, the history-state u32
is at offset 317, and the LP-UTF16 `As-built` kind starts at offset 321.
Its feature ordinal and 196-byte typed scope tail start at offset 341.
For `N` members the joint reference and all later fields shift by
`51(N - 2)` bytes. The paired indexed header starts at `435 + 51N`.
The tail form selects the reference width; the stored member count and
paired header must close the complete scope at that width.

The typed rigid-group scope also takes the alternate prologue. Its typed
pathless-locator reference is at offset 26, four zero bytes are at offset 77,
the u32 member count is at offset 81, and the typed member-locator references
start at offset 85. The joint reference and all later fields are four bytes
after the corresponding typed canonical fields. Its paired indexed header
starts at `439 + 51N`.

A rigid-group member locator has type
`2E3AC990-483D-4A55-8662-C064B976A957`. Its registered type version and length
select the frame together. A length that does not match the version is refused.
The type selects a member locator whatever its per-file class tag.
In versions 2 and 3, its indexed header is followed by ten zero bytes and a
construction reference at offset 21. The reference is null or nonzero and local. Version 2 uses a 51-byte typed nonnull reference;
version 3 uses an eleven-byte nonnull reference. A null reference is one zero byte.
The identity flag immediately follows the reference. Flag 0 stores a rigid
matrix immediately after the flag; flag 1 omits the matrix. Version 3 stores
one zero byte after the flag or matrix. Version 2 has no such separator.
The scope backlink, wrapper reference, u32 discriminator and two zero bytes
close the locator. Both closing references use the version's nonnull local
reference width. A member locator has discriminator 2. The separately
referenced pathless locator has discriminator 0 and is not a member locator.
A nonnull construction reference selects the frame carrier. With a null
construction reference, the locator itself is the frame carrier.

A version-3 compact rigid-group locator is 180 bytes with a matrix and
52 bytes with identity. Its construction reference is null at offset 21;
the identity flag is at offset 22. The matrix starts at offset 23. The matrix
form has separator at offset 151, scope backlink at offset 152, wrapper reference at offset 163,
discriminator at offset 174 and zero tail at offset 178. The compact identity
form has separator at offset 23, scope backlink at offset 24, wrapper reference
at offset 35, discriminator at offset 46 and zero tail at offset 50.

A version-3 construction-bearing rigid-group locator is 190 bytes with a
matrix and 62 bytes with identity. Its construction reference starts at
offset 21 and its identity flag is at offset 32. The matrix starts at offset
33. The matrix form has separator at offset 161, scope backlink at offset 162,
wrapper reference at offset 173, discriminator at offset 184 and zero tail at
offset 188. The ordinary identity form has separator at offset 33, scope
backlink at offset 34, wrapper reference at offset 45, discriminator at offset
56 and zero tail at offset 60.

A version-2 typed rigid-group locator with a nonnull construction reference
has its identity flag at offset 72. The matrix form is 309 bytes, with matrix
at offset 73, backlink at offset 201, wrapper reference at offset 252,
discriminator at offset 303 and zero tail at offset 307. The identity form is
181 bytes, with backlink at offset 73, wrapper reference at offset 124,
discriminator at offset 175 and zero tail at offset 179.

A version-2 null-construction rigid-group locator has a null reference at
offset 21 and an identity flag at offset 22. The null-construction matrix form
is 259 bytes, with matrix at offset 23, backlink at offset 151, wrapper
reference at offset 202, discriminator at offset 253 and zero tail at offset
257. The null-construction identity form is 131 bytes, with backlink at offset
23, wrapper reference at offset 74, discriminator at offset 125 and zero tail
at offset 129. Version 5 uses the wide operand-path locator frame: 97 bytes
with identity or 225 bytes with a matrix.

A positive-count null-construction member path projects only through a
concrete local occurrence carrier or placement carrier join. Without that
join, the member remains native and contributes to `AssemblyJointUnprojected`.
A null construction reference does not select deletion or suppression.
A document identity does not select an occurrence.

Each member locator ends exactly at its first path record. The consecutive
path records end at the wrapper. The wrapper stores ten zero bytes after
its indexed header, byte 1 at offset 21, the u32 path-record count at offset
22, and its first path reference at offset 26. Each path has one reference
in that run. The wrapper uses 51-byte typed local references for a version-2
locator and eleven-byte references for versions 3 and 5. Its complete length
is `26 + CW` for path count `C` and reference width `W`. The next indexed
header starts exactly after the wrapper. Locator indices are distinct and
member envelopes do not overlap.

A typed root operand path is a 277-byte frame. Its indexed header has a
u32 tag length of 3, a three-digit ASCII class tag, and a u64 record index.
This fifteen-byte indexed header is followed by six zero bytes, u32 count 0
at offset 21, and the
LP-UTF16 root key `00000000-0000-0000-0000-000000000000` at offset 25.
Offset 101 stores u32 0, offset 105 stores u64 1, and offsets 113 and 189
store the two LP-UTF16 identity GUIDs. Offset 265 stores u32 2; eight zero
bytes at offset 269 close the frame. This path selects the component that
owns the scope ("**Owner of a scope.**") and has no occurrence member. The
first identity GUID is the asset GUID of the Design asset. The second is the
body context of the component that owns the scope ("**Body context.**"). The
decoder reports `assembly.root-path-identities-native` when no component
definition of the stream stores the second GUID as its body context.

The linked rigid-group joint motion has no freedom entry. Each member's
locator transform maps the common group frame into that member's local
space. The member placements compose with these transforms to give the
same frame. All member frames mate aligned.
Matrix translations are in centimetres. Alignment
angles are in radians and alignment offsets are in centimetres. The alignment
owner references are one ordered, contiguous scope-reference run unless an
exact generation layout specifies fixed positions. Each value is the
evaluated scalar duplicated from its parameter record by its parameter owner,
independent of the owner-frame class and width.

In a 421-byte `As-built` scope of the direct-construction generation, the eleven-entry reference table starts with its marked entry at offset 189. Offset 185 stores u32 value 11. Entries 0 and 1 form the first operand-carrier pair, entries 2 and 3 form the second pair, entries 4 through 7 are the placement owners in `OffsetX`, `OffsetY`, `OffsetZ`, and `AngleZ` order, entry 8 is the solved connector-frame carrier, and entries 9 and 10 are the two degree-of-freedom limit owners. Offset 310 stores four `ff` bytes, offset 314 stores u32 value 8, offset 318 stores the UTF-16LE string `As-built`, and offset 334 stores the feature ordinal. The canonical alignment values are the `AngleZ` value followed by the three offsets. Each row in the generation map supplies the carrier pair, solved frame, paired header, and limit interpretation. The frame carrier stores one solved connector-frame matrix; it does not store either operand-local frame. The two operand-carrier pairs are direct construction/selection pairs and do not use the operand-path locator run of the 399-byte form.

The first direct pair is a point construction followed by a face-recipe selection. The second is a point-and-direction Hole construction followed by a face-recipe selection. The primary construction classes and selection classes are the four class pairs listed in the generation table, in reference order. The construction record header is the `byte_offset` named by scope reference 0 or 2; the paired selection header is the `byte_offset` named by scope reference 1 or 3. The point position and Hole position are model-space centimetres. The Hole direction equals the third column of the solved frame's rotation matrix. No construction carrier stores an independent connector orientation.

The two face-recipe selections store their asset UUID, context UUID, recipe record, recipe family, and ordered recipe references. These UUIDs qualify a selection namespace in the current document; the 421-byte form contains no occurrence path, external-object envelope, or external-document identity. The selection record and recipe record indices remain part of the native identity because two selections can share a namespace and recipe family. The first neutral joint operand is the point/face pair and the second is the Hole/face pair, in that order. Both operands have no occurrence and no external-document qualifier. Their object identities are keyed by the selection asset UUID, context UUID, recipe identity, selection record index, and recipe record index.

The neutral connector frame for each pair copies the solved frame's complete rotation basis and replaces its translation with the paired construction position. Its reference record is the point or Hole construction record, its reference offset is the corresponding scope reference entry, and its matrix offset is the solved-frame matrix offset. The solved frame remains a separate native carrier. Alignment offsets and connector-frame translations convert from centimetres to millimetres; rotation bases and the alignment angle remain unchanged.

In a 705- or 772-byte scope, a component operand's frame reference names a paired construction carrier after the scope's paired header. The fixed span from the primary header through the paired header is 391 bytes. The carrier's row-major rigid transform starts at offset 48 and equals the operand-frame transform. Marked same-segment axis-record references start at offsets 192 and 208. The carrier's paired indexed header starts at offset 380 and has the same record index as its primary header. The two axis-record indices are distinct. Each axis record has one primary and one paired indexed header before the construction carrier. For each axis-record index `A`, the scope reference table contains exactly one consecutive `(A, A+3)` pair; `A+3` is the selector-record index.

An axial selector primary record has a 37-byte fixed prefix: its eleven-byte indexed header, eleven zero bytes, a marked same-segment reference to the selector-record index plus three, and u32 value 1. Two LP-UTF16 GUIDs follow in selector-asset and selector-context order. The asset GUID is 36 code units. The context GUID is 36 code units, or 38 code units that enclose the same 36 code units in the braces `{` and `}`. They are followed by u32 values 2, 0, and 1, a nonzero marked same-segment occurrence reference, and u32 value 1. The external-object reference then stores byte 1, a nonzero u64 object reference, byte 1, a u32 segment, an LP-UTF16 asset GUID, one zero byte, a nonempty LP-UTF16 link name, and an optional-tail byte. Optional-tail value 0 ends the reference. Value 1 adds an LP-UTF16 property GUID and a nonempty LP-UTF16 version identity. The external asset GUID equals the selector asset GUID. The selector's paired indexed header has the same record index and follows the external-object reference. The occurrence-role record at selector-record index plus five starts with its eleven-byte indexed header, ten zero bytes, u32 value 1, and the u32 code-unit count of a 36-code-unit LP-UTF16 role GUID; the role GUID payload starts at offset 29.

The two selectors of one construction carrier have the same selector GUIDs, external-object reference, segment, external asset GUID, link name, optional property GUID, version identity, and role GUID. Their axis-specific occurrence references can differ. The common role GUID identifies the `Component Insert` scope whose component construction carries that role. Several inserts of one design can carry one role. Which of them the operand names is open (DR-4567): the decoder takes the one whose relation has clear state flags, where there is exactly one, and reports `assembly.connector-operands-assumed`. It reports the same loss where the one insert that carries the role has a set state flag and the role of another insert is not read. The insertion's projected occurrence qualifies the operand, and the selectors' common external-object identity names its connector. A frame reference can instead equal one `JointOrigin` scope record index while its transform equals that origin's solved frame. This form selects the component that owns the scope: the neutral operand has no occurrence or external-document qualifier, and its object is the `JointOrigin` feature.

The 705- and 772-byte forms store no occurrence paths. Each other two-operand form stores a u32 count of two followed by two marked same-segment operand-path-locator references. The 378- and 399-byte `As-built` forms store the count at scope offset 47 and the references at offsets 51 and 62. The 422- and 444-byte `As-built` forms store them `11K` bytes later, after their `K` additional-owner references: at offsets 69, 73, and 84, and at offsets 80, 84, and 95. The 627-, 637-, and 692-byte forms store the count at scope offset 362 and the references at offsets 366 and 377. The 633- and 732-byte forms store the count at offset 358 and the references at offsets 362 and 373. The class-430/262 744-byte form stores the count at offset 358 and the references at offsets 362 and 373; its 748-byte form uses offset 362 and offsets 366 and 377. Each reference resolves to exactly one locator envelope after the scope's paired indexed header. The locator record indices are distinct, and the two envelopes do not overlap. The first locator reference qualifies the first operand frame and the second locator reference qualifies the second operand frame. For the 378-, 399-, 422- and 444-byte `As-built` forms, each locator's nonzero reference at locator offset 21 is the operand construction reference and its transform at locator offset 33 is the operand frame.

Registered Assemble scope versions 3 through 5 use the registered operand-path locator layout for native link validation. The locator type version and frame length select the backlink and wrapper offsets. The ordinary 190-byte locator offsets do not apply to a registered 180-byte locator.

The direct-path subform of the class-283/264 and class-347/260 generations uses a 180-byte locator envelope. Its rigid transform starts at offset 23, one zero separator is at offset 151, its owning-scope backlink is at offset 152, its path-wrapper reference is at offset 163, u32 value 2 is at offset 174, and two zero tail bytes occupy offsets 178 and 179. One or more consecutive class-330 path records immediately follow the locator. Each contributes its ordered occurrence GUID and four identity GUIDs to one operand path. A class-330 path whose first occurrence GUID is not a current-document occurrence identifies an external operand; its first identity GUID is the external document identity. The class-397 wrapper follows the final path record. Its byte at offset 21 is one, its u32 at offset 22 is the path-record count, and its marked reference at offset 26 names the first path record. Each further path record has one marked reference in an eleven-byte run starting at wrapper offset 37. The wrapper length is therefore `37 + 11(C - 1)` for path-record count `C`.

The class-307 JointOrigin scope is 366 bytes and has a paired class-264 header. It is a pathless operand qualifier for the component that owns the scope of the joint. Marked references occur at +21 and +33. One 36-code-unit identity GUID starts at +44. A three-byte separator starts at +120. A u32 reference count 12 at +123 introduces twelve marked references starting at +127. Four FF bytes follow the reference table. The 11-code-unit `JointOrigin` kind starts at +263, and the feature ordinal is at +289. An operand frame that references this scope uses the scope's solved transform and projects an operand with no occurrence or external-document qualifier. A variable-reference `Assemble` can pair this qualifier with a class-363 occurrence-path qualifier; operand-frame order fixes operand order.

An assembly joint has a joint record and, when the joint has relative motion, a motion record. An adjacent-joint `Assemble` scope references the joint record whose index is one less than its scope's; the parent run of the motion record names the joint record, after the occurrence that places the joint's component when the run names one. The base level of each motion record names the joint record too (§3.1, "The base level of a motion record"). A motion record can have the parent count `0`: the version-3 record of a joint or a rigid group whose timeline item is suppressed, and in version 2 a second record of a joint that another record names by its parent run. A joint inside a component that several occurrences place has one motion record for each occurrence, and these records store the same freedom codes. In the earlier generation, which has no `Assemble` scope, the motion record's index is one more than its joint record's, and the motion record references the joint record. A joint whose motion record has no freedom entry is rigid. A partner record repeats the freedom entries of a motion record. It stores two consecutive marked references to the `Assemble` scope and then a marked reference to the motion record, at offsets that depend on its class, and it binds no joint of its own. Eleven bytes after its marked self-reference, the joint record stores two limit flag bytes, each `0` or `1`. Twenty-three bytes after the self-reference it stores the finite f64 maximum followed by the finite f64 minimum. A rotation's limits are in radians and a translation's are in centimetres. A joint without limits stores flags `0 0`; its maximum and minimum can hold any finite value and have no effect. Thirteen bytes after the self-reference, after the two limit flags, the joint record stores the rest flag byte, `0` or `1`. Thirty-nine bytes after the self-reference, after the minimum, the joint record stores the finite f64 rest value in the same unit. The rest value can be nonzero while the rest flag is `0`. A joint record states its freedoms in lanes, one lane per degree of freedom in record order. A lane is u32 `1` followed by 51 bytes from the marked self-reference through the freedom code: the two limit flags and the rest flag eleven bytes after the self-reference, the maximum, minimum and rest f64 values twenty-three bytes after it, and the u32 freedom code forty-seven bytes after it. These distances count from the first byte of an eleven-byte self-reference. In the 51-byte inline-typed form (§3.1, "References"), every field after the self-reference stands 40 bytes later. The zero counts of empty freedom slots can separate one lane from the next. When no motion record references the joint record and one of its self-references is preceded by u32 `1`, a self-reference that opens no valid lane — one not preceded by u32 `1`, with a flag byte above `1`, a non-finite value, a code above `8`, or running past the record — makes the record malformed: the lanes that read keep their codes, and the joint's motion is not decoded. Where a motion record states the freedoms, a lane that does not read leaves only the limits and the rest value of its freedom unstated. A rigid joint record stores no lane. A lane's flags and values are the limits and the rest value of its freedom.

The records do not state which limit a single set limit flag enables (DR-82). The decoder keeps such limits, and limits whose minimum is above the maximum, as native options and reports `assembly.joint-limits-unread`. It reports the same code for a scope range that fits no freedom of a joint without a range. Where the joint states a range and another source stores another one, the decoder states the range of the joint record, or that of the scope where the joint record gives none, and reports `assembly.joint-limits-assumed`.

A joint or geometric relationship of a component can name an occurrence that only the assembly above the component holds. Its picks then go through that assembly. Where the assembly does not place the component exactly once, the picks do not state the place of the component, and the decoder reports `assembly.operand-descent-unresolved` once for the feature.

**Owner of a scope.** The paired record of a parameter scope of any kind is the paired indexed header, eight zero bytes, and a reference to an owner collection of type version `0`. The context directly before the collection has type version `2` and names the component, of any type version, that owns the feature of the scope, in the 52-byte or the 172-byte context owner tail (§3.1, "An owner collection has Fusion type GUID"). The record index of the scope does not state the owner: a scope of one component can follow the records of another component. An owner collection without a context directly before it names no component. The reference is a member of the operation base type `A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB`: the base-type entries of the type table lead from the type of every parameter scope to that type. The reference therefore has one meaning for every feature kind. The owner of a feature and the component that holds its bodies are two facts: a feature can create or change bodies of another component. A `Sketch` feature belongs to the owner of the sketch collection that lists its sketch, also where the owner collection of its scope names another component; that conflict carries `scope.sketch-owner-mismatch`. A `CutPaste` item after a joint that moves the connected occurrences into another component leaves the owner collection of the joint scope unchanged. Where the definition record of the named component binds no component naming space, the product definition of the record owns the feature. Without such a definition, the root definition owns the feature where the root instance names the record, and any other feature carries `scope.owner-unresolved`. When one stored-frame group (§3.1, "The component-record reference names") holds every output body of the feature, the decoder assumes that the group owns the feature; whether these bodies are those of the named component is open (DR-4329). Every other feature whose scope names the same record then takes that group too, where the output bodies of the features of the record give no second group, except a feature with an output body outside the group and a `Sketch` feature whose sketch a collection lists. The body that an `UnStitch` consumes takes no part, and a joint, an assembly constraint, or a rigid group does not take the group. Without that group, the feature names no component, except that a `Sketch` feature whose sketch a collection lists keeps the owner of that collection. Where the Design stream binds no component naming space, the definition that owns the bodies that the feature makes or changes owns the feature, or else the product definition of the design, and the feature then names no component in a scope of several definitions. In such a stream, a joint, an assembly constraint, or a rigid group has the owner that its scope names where the stream registers several component naming spaces, and belongs to the design where it registers at most one. A connector or a rigid-group member without an occurrence path lies in the coordinates of the owner, also where the design is a member of an archive.

**Joint freedoms.** A joint record of type `7F5A0426-1D2A-4DC4-9F06-58631F69D2F5` and a motion record of type `8C188F11-5D1B-4E1C-8E87-AF7214CA3C83` each store six freedom slots in one order. Each slot is a u32 count, `0` or `1`. An empty slot is the count `0` alone. In a joint record, the count of a filled slot is the leading u32 `1` of its lane, so the self-reference starts four bytes into the slot. In a motion record, one freedom entry follows the count of a filled slot. The two records of one joint fill the same slots with the same codes.

| Slot | Freedom in the joint's local frame | Code | Code in a ball joint |
| ---: | --- | ---: | ---: |
| 0 | rotation about x | 0 | 3 (pitch) |
| 1 | rotation about y | 1 | 4 (yaw) |
| 2 | rotation about z | 2 | 5 (roll) |
| 3 | translation along x | 6 | |
| 4 | translation along y | 7 | |
| 5 | translation along z | 8 | |

One rotation is a revolute joint and one translation a slider. A rotation with a translation is a cylindrical joint when both have one axis, and a pin-slot joint when their axes differ. A rotation with the translations along the two other axes is a planar joint. Codes `3`, `4`, and `5` together are a ball joint; its pitch and yaw directions are settings of the joint.

A joint record stores, in order: the parent run, the property block, the version fields, and the six slots. The parent run is the presence byte `1`, a u32 count, and that many references, each followed by a u32. Version `3` stores the u32 joint ordinal as its version field, version `4` the ordinal and one byte, and versions `5` and `6` none; these store the ordinal after the slots. A motion record stores, in order: the parent run, the property block, the u32 joint ordinal in version `2`, a u32 count and that many references to child records, one for each filled slot, six bytes in version `2` or four in version `3`, and the six slots. A property of type `StrongRefMetaType` has a reference as its value, and a property of another type eight bytes. A reference in these runs can carry a context token: `u8 1`, the u64 target, `u8 1`, the u64 token, `u8 0`, the LP-ASCII 36 type GUID, and `u8 0`.

After the six slots, a version-5 joint record stores the u32 kind code, the u32 joint ordinal, one zero byte, the u32 connector count `2`, and the two connectors. A connector stores an identity flag byte, `0` or `1`, a row-major 4×4 f64 frame when that byte is `0`, a u32 occurrence count, that many references to local occurrence records, and one more reference. The occurrence records of a connector hold the keys of its operand path, one for each key in path order. The list of a root path is empty.

A version-3 `Assemble` scope can reference a joint record at another index than the one before the scope. The scope takes its operand paths, and the motion and limits of that joint record, when all of these conditions hold:

- The joint record has type version 5, and the occurrence lists of its two connectors are those of the two operand paths of the scope, in connector order. At least one list is not empty.
- No other `Assemble` or `As-built` scope names the joint record. An `Assemble` scope whose record the grammar of its version reads names the one joint that the grammar gives. An `As-built` scope names the joint record at the index before it. Without a readable record, an `Assemble` scope names the joint record at the index before it and each joint record to which its bytes can hold a reference.
- The two flag bytes of the scope tail are `00 00`, or `01 00` in a suppressed scope.
- Each path that is not a root path leads through all its keys to a projected occurrence.

When two scopes name the joint record, the decoder also reports `assembly.joint-claimed-twice`. Another scope with a joint record at another index is open (DR-250). Its connectors keep their frames without an occurrence, and the decoder reports `assembly.connector-operands-assumed` and `assembly.motion-binding-assumed`. A scope that a fixed `Assemble` layout also reads follows the rules for these scopes in "Assembly operands".

A freedom entry stores, in order: the lock byte, an LP-UTF16 expression, an f64, a u32 word, the u32 freedom code, and an f64 value. The first f64 is the maximum of a rotation whose limits are enabled, in radians, and π in every other entry. The word is `3` in an entry whose freedom is not driven; the expression is then empty and the value `0`. The word is `2` in an entry whose freedom is driven by the expression, and the value is the driven coordinate in radians or centimetres. The word can also be `1`, with an empty expression and a value (DR-94).

A version-3 motion record of type `8C188F11-5D1B-4E1C-8E87-AF7214CA3C83`
stores its parent count at offset 20 and its first parent reference at
offset 24. Each 15-byte parent entry stores an eleven-byte marked reference
followed by a u32. A parent entry whose
reference carries a context token is 64 bytes, and one with a cross-document
reference is longer. Version 2 uses the same parent run. In the compact
As-built form, the final parent reference
names the joint. Version-2 motion names a version-4 joint. Version-3 motion
names a version-5 joint. The preceding entries, when present, name
occurrence records of type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA` version 2.

Each freedom entry stores the lock byte at entry offset 4: `1` locks the
joint and `0` leaves it free. Entry offsets count from the u32 slot count. Every entry
of one motion record stores the same lock byte. Entry offset 21 stores the u32
freedom code when the expression is empty. A version-3 motion record
stores its state directly after the six slots. State offset 0 stores the
suppression byte, the suppression of the joint or the rigid group itself: `1`
suppresses it and `0` keeps it active. The state bytes of the scope tail store
the suppression of its timeline item. Each of the two suppressions is stored
without regard to the other, and the `Assemble` or `As-built` feature is
suppressed when either is set. A state of the feature in the active
configuration row stands before the suppression byte (DR-4637). Offset 1 stores
the u32 joint ordinal. Offset 5
stores the light-bulb byte: `1` shows the joint and `0` hides it. A rigid joint
and a rigid group store this state after six empty slots, and they store no lock
byte. A hidden rigid group keeps the light-bulb byte `1`; one hidden-occurrence
record for each member (§3.1, "A hidden-occurrence record") hides the members.
A version-2 motion record stores its state between the child references and the
slots: its state offset 0 stores the light-bulb byte, its state offset 1 stores
the suppression byte, and four zero bytes close that state. The bytes have the
version-3 values. A joint that is saved in both versions stores the same ordinal,
the same suppression, and the same light bulb. The motion record of an
`As-built` joint has the same state.

The base level of a motion record ends the record. In version 3 it follows the
state and stores a u32 occurrence count, that many references to occurrence
records of type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`, a kind byte, `2` or `3`,
a u32 count and that many u32 values, a cross-segment reference, a reference to
the component aggregate (type `E03784ED-5E19-4E14-B9F2-3B07017018CD`), a
reference to the joint record, a zero byte, and a nullable reference. In version
2 it follows the six slots and has the same members without the kind byte, the
u32 values, and the cross-segment reference. A version-3 record can leave out
these members too.

A motion record can name a joint of another document: a parent entry or the
base level then refers to the joint record with a context token or by a
cross-document reference. The motion record in the document of the joint gives
its motion. What the values of the other record state for the inserted joint is
open (DR-4637B). The decoder does not apply them, and reports
`assembly.joint-motion-record-unbound` where that record stores a limit, a
freedom value, a lock, a suppression, a light bulb that is off, or another
suppression or light-bulb byte than `0` and `1`.

Where no parent of another motion record is a joint, the decoder takes the joint
from the base level. A record with a joint parent stands for the records without one
that name the same joint. Without such a record, the records of one joint that
store the same freedom codes and the same state give its motion. A record whose
base level names no joint that is read, and records of one joint that differ,
bind no joint, and the decoder reports `assembly.joint-motion-record-unbound`.

The class-363 carrier subform uses the operand-frame reference as its locator.
The class-363 frame is 389 bytes and has a paired class-264 header. Its rigid
transform starts at +49 and equals the operand-frame transform. References at
+197 and +213 name a leading class-360 node and a terminal class-386 node.
Four placement-owner references occupy +232 through +275. The leading and
terminal references repeat at +280 and +291. The owning-scope backlink is at
+378. A class-360 node references its class-388 identity at +70. Its 188-byte
leading form references the scope at +177. Its 199-byte child form references
the leading class-360 node at +81 and the scope at +188. A terminal class-386 node is 215 bytes;
it references its class-388 identity at +97 and the scope at +204. Both have
paired class-264 headers. A class-388 identity stores the occurrence GUID at
+37 and component identity GUID at +113. Its short compact form is 612 bytes
and backlinks to the scope at +601. Its compact form is 614 bytes and
backlinks at +603. Its extended form is 690 bytes and backlinks at +679. All
forms have a paired class-264 header. Two reduced forms are 490 and 501 bytes;
their scope backlinks are at +479 and +490. The two identities of one
carrier contain equal GUIDs. The occurrence GUID qualifies the operand and the
component identity GUID identifies its external component.

In the standard two-operand form, an operand-path locator is a fixed 190-byte indexed record with record index `N`. Its eleven-byte header is followed by ten zero bytes, a nonzero marked same-segment reference at offset 21, one zero byte at offset 32, a row-major rigid 4×4 transform at offset 33, one zero byte at offset 161, a marked backlink to the assembly-operation scope at offset 162, a marked reference to record index `N+2` at offset 173, u32 value 2 at offset 184, and two zero bytes at offset 188. The occurrence-path record starts at locator offset 190 and has record index `N+1`. The next indexed record is its wrapper at record index `N+2`. The wrapper is exactly 37 bytes: its eleven-byte indexed header, ten zero bytes, byte value 0 or 1 at offset 21, u32 value 1 at offset 22, and a marked reference to path record `N+1` at offset 26. The next indexed record starts at wrapper offset 37.

In a compact placement or rigid-group `As-built` scope, a version-3 locator at
index `N` can reference a version-1 wrapper of type
`FF415D89-A1DB-44AC-B824-E9A772B86ED4` at index `N+3`. The version-4
occurrence path at `N+1` stores two consecutive occurrence keys and four
identity GUIDs. The 37-byte wrapper immediately follows the path and names it
as its sole member. The first key names the parent occurrence and the second
names its child. For an external placement, the child belongs to the member
document.

The class-388/266 legacy locator run uses class `451` for each 190-byte locator and class `369` for each wrapper. A class-451 locator keeps the same fixed offsets and backlinks as the common locator. Its wrapper reference names the class-369 record at `N + count + 1`, where `count` is the class-369 path count. A class-369 wrapper stores ten zero bytes, byte value 1 at offset 21, and path count 1 or 2 at offset 22. A class-369 wrapper stores marker 1 and its path count. A class-369 wrapper with path count 1 is 37 bytes. A class-369 wrapper with path count 2 is 48 bytes. Count 1 uses one marked path reference at offset 26 and a 37-byte span. Count 2 adds a marked path reference at offset 37 and has a 48-byte span. A class-369 wrapper stores one marked path reference at offset 26. A class-369 wrapper stores two marked path references at offsets 26 and 37. The referenced class-412 path records have consecutive indexes `N + 1` through `N + count` and each has a 425-byte span. A class-412 path record is 425 bytes in the class-388 legacy envelope. The class-412 path prefix stores ten zero bytes, marker 1 at offset 21, and three zero bytes at offsets 22 through 24. A class-412 path stores one occurrence GUID followed by four identity GUIDs. The class-412 path stores u64 value 2 between its identity pairs. The class-412 path stores u32 value 2 before its zero tail. The wrapper order is the occurrence order. The occurrence GUIDs from all wrapper members form the ordered occurrence path; the four identity GUIDs from the final wrapper member form the identity suffix.

A class-329 path begins with its indexed header, six zero bytes, a positive u32 path count, and exactly that many LP-UTF16 occurrence GUIDs in outermost-to-innermost order. It either ends at the wrapper after the occurrence run or continues with the identity suffix. A class-294 or class-299 path begins with its indexed header, six zero bytes, u32 value 1, three zero bytes, one LP-UTF16 occurrence GUID, two LP-UTF16 identity GUIDs, u64 value 2, two more LP-UTF16 identity GUIDs, u32 value 2, and a zero tail ending at the wrapper. The class-329 identity-qualified form and class-386 and class-390 paths append two LP-UTF16 identity GUIDs, u64 value 2, two more identity GUIDs, u32 value 2, and a zero tail ending at the wrapper after the occurrence run. The first occurrence GUID names the component occurrence containing the selected connector. Remaining occurrence GUIDs are the ordered descent path within that component. A descent key selects the occurrence placed directly below the previous one whose source occurrence key it equals, whether that occurrence is local or an external placement (§1.4); keys after the last selected occurrence remain operand subelements. In a standalone document, a different rule applies to the joint of an `Assemble` scope that has a frame-sense byte and a registered type of version 3, 4, or 5, other than the 945-byte two-matrix scope of a version-4 or version-5 type: when each operand is either the document root with no remaining keys or an occurrence operand whose descent selects no ambiguous child and ends at an occurrence with no keyed child occurrences, the remaining keys of each occurrence operand form the nested occurrence path inside that occurrence's document. A keyed child occurrence is a child whose local occurrence carrier or external placement stores an occurrence key. Below an external placement, a member root occurrence without its own occurrence key consumes no descent key, and the next key selects a child whose local occurrence carrier stores the same occurrence key, without regard to letter case. A member root with its own occurrence key is selected by that key like any other child. A descent key selects an occurrence only when the child match is unique; two matching children make the descent ambiguous. The four identity GUIDs are retained in source order. A class-294 or class-299 path whose root occurrence key resolves in the containing Design stream identifies that occurrence. A placement's source occurrence UUID can supply that key. A class-386 path whose root occurrence is not local uses its first identity GUID as the unresolved external-document identity. A rigid-group member path retains its occurrence keys when a member carrier is absent. The member keys and the construction reference are separate fields. A null construction reference does not select member liveness. The positive-count form of a path record whose type GUID is `96CBEA21-17E0-4BCB-BA77-04EA87B47934` has the identity-qualified form whatever its dynamic class tag: the occurrence run, two identity GUIDs, u32 value 2, a u32 pair word, two more identity GUIDs, u32 value 2, a second u32 pair word, and the zero tail. Each pair word is 0 or 1. In place of the zero tail after its second pair word, such a path can store a positive u32 list count and that many lists; each list is a positive u32 key count followed by that many LP-UTF16 occurrence identities, each a decimal occurrence key or an occurrence GUID. The path ends at the wrapper after the last list. Its root occurrence can be external, and its first identity GUID is then the unresolved external-document identity. Occurrence translations, connector-frame translations, and the three alignment offsets are in centimetres. The alignment angle is in radians.

A Design circular-pattern scope stores one seed operand group with role `0x0000000400000000` or `0x0000000800000000`, one count owner at owner-local ordinal zero, one total-angle owner at owner-local ordinal one, and one axis construction. Role `0x0000000400000000` selects faces through entity-selection operands. Role `0x0000000800000000` selects bodies through whole-body recipe operands. The count is a positive integer including the seed. The total angle is a nonzero signed scalar in radians. A negative total angle turns the instances clockwise about the axis direction. The decoder then states the reversed axis direction with the magnitude of the angle. Both owner values are duplicated from their parameter records and are independent of the owner-frame class and width. The 195-byte axis record stores a three-component origin in centimetres at offset 25 followed by a three-component displacement in centimetres at offset 49; the neutral unit axis direction is the normalized displacement. The displacement is nonzero and finite. Its marked selection reference identifies the persisted axis operand. The 215-byte linked form of this record stores two marked selection links at offsets 108 and 119 in place of the two zero bytes after the selection reference, and each later field is 20 bytes later. The selection links remain native. The 395-byte typed form of this record stores the fields of the 195-byte form in the same order, and each of its five references is a 51-byte typed local reference, as in the typed compact spacing direction form. The typed linked circular-pattern axis frame has 495 bytes. It stores the fields of the 215-byte form in the same order, and each of its seven references is a 51-byte typed local reference. Its selection links start at offsets 148 and 199. A 195-byte, 215-byte, 395-byte, or 495-byte record is a solved axis record. A scope can contain a solved axis record and an earlier axis record. Exactly one solved axis record supplies the axis when it is present. An earlier record supplies the axis only when the scope contains no solved axis record and contains exactly one earlier record. Multiple solved axis records or multiple earlier records without a solved axis record leave the axis unresolved. The earlier axis record begins after the indexed header and ten zero bytes with a u32 count and that many marked wrapper references, then a u32 count of seed-member entries and that many entries, then the marked scope reference. Each seed-member entry stores the marked reference to a seed member of the scope, a u32 count, and that many marked wrapper references. The seed-member count and each entry's wrapper count are positive. The 129-byte and 130-byte two-wrapper forms store one leading wrapper and one entry with one wrapper. The 118-byte compact form stores no leading wrapper and one entry with one wrapper. A scope with two seed members can store two leading wrappers and two entries with one wrapper each, 166 or 167 bytes. The first entry's seed member is the axis selection. All then store a repeated nonzero u32 around a finite f64, marked references to axis-record indexes plus two and one, and a second marked scope reference. Two zero bytes separate the references to the indexes plus two and plus one; a record with a leading wrapper can store `u8 1` and two zero bytes there instead (the 130-byte and 167-byte forms), and each later field is one byte later. Each wrapper stores a nonzero u64 lane, the asset and context GUIDs, a nested two-record chain, and a persistent u64 identity. Every wrapper of one record carries the same persistent identity. A historical edge, coedge, curve, pcurve, vertex, or point identity supplies the unique analytic carrier axis in the feature's preceding history topology. If the scope has no preceding history state, the identity must yield the same model-space axis line in every state containing it. A face identity supplies the axis of its unique analytic surface carrier: a planar carrier uses its normal, and a cylindrical, conical, or toroidal carrier uses its axis; a surface identity supplies the axis of its unique analytic carrier, using a planar normal or a cylindrical, conical, or toroidal axis. An identity that does not resolve directly is a snapshot-local record ordinal only when exactly one archived record occupies that ordinal and the record is an edge; the record's positive revision identity selects the historical edge. A selected historical edge uses the axis of its line, circle, or ellipse carrier. An edge without such a carrier uses the common model-space axis line of its incident cylinder, cone, and torus surface carriers. Missing carrier bindings, multiple bindings for one selected face, or conflicting incident surface axes leave the axis unresolved. A whole-body recipe member selects the unique body in the preceding history topology identified by its persistent recipe. When no preceding history state exists, the recipe's Design id and selector join to one current persistent body link; if candidate faces are present, that body must occur in their body incidence. Without that link, a direct model-body selection resolves only when every reference maps to one common body, displayed bodies take precedence over cache bodies, and group members map to distinct bodies. Pattern face operands name result-face equivalence classes. A selected source face is the unique changed face in the preceding history topology whose procedural surface radius equals the one radius shared by every result face in that equivalence class. Missing radii, unequal result radii, or more than one matching changed face leave the source face unresolved. A circular-pattern axis record has a 220-byte, 221-byte, or 241-byte linked extended form. The 220-byte circular-pattern axis frame has the field offsets and reference framing of the 220-byte rectangular-pattern direction record, with selection kind `8` at offset 21 and u32 control `7` at offset 89. Its paired header starts at offset 220. The 221-byte form has the layout of the rectangular-pattern spacing direction record with selection kind `8`, and it can also store entity kind `6` for the axis of a face, `9` for the axis of a circular edge, or `11` for the axis of a sketch circle or sketch arc. For a sketch circle or arc, the origin is its centre and the displacement is normal to the sketch plane. The 195-byte, 215-byte, 395-byte, and 495-byte records store the entity kind at offset 89 too. Entity kind `7` is an origin axis or a work axis, `8` a linear edge, and `10` a sketch line. The selection reference of the axis record names the operand that supplies the axis. For entity kind `6` it is a face-recipe operand, and for entity kinds `8` and `9` an edge-recipe operand. Both open with four consecutively indexed records `N` through `N+3` and end at indexed record `N+5`. The recipe resolves in the state before the pattern. The endpoint clauses of the edge recipe bind one edge of that state; each prefix reference names the faces that any of its names joins. The line or the axis of the bound edge, or the axis of the selected face of revolution, is the stored line, and a resolved operand with another axis leaves the selection unread (`feature.design-operand-omitted`). For entity kinds `7`, `10`, and `11` it is an entity-selection record. The identity record of entity kind `7` stores one persistent identity. An identity that the type table lists as an axis of an origin names that origin axis; the identity of a work axis names the `WorkAxis` scope whose axis entity it is. The entity can belong to another component than the pattern; where that component reads, the decoder states it and compares the line of the entity where the component now stands. The decoder looks for the one occurrence of that component below the component of the pattern, then below the assembly that holds both. In each of the two, a suppressed occurrence of the component counts only where the component has no other occurrence there. The suppression of the occurrences above it is not read here. A component can move after the pattern was made. Where that line is another line than the stored one, or does not read, and the line in the frame of the component of the entity is the stored line, the decoder takes the latter and reports `feature.pattern-axis-component-assumed`. Where the design has more than one component and that of a work axis or a sketch curve does not read, the decoder assumes the component of the pattern and reports the same code. The decoder reads a work axis or a sketch curve whose feature stores no owner as one of the component of a pattern that stores none. The identity record of entity kinds `10` and `11` stores the secondary identity of the curve, the record index of its Sketch, and the primary identity of the curve. An origin axis of the component of the pattern whose line is not the stored line leaves the selection unread; for a pattern that stores no component as its owner in a design with more than one component origin, the axis stays selected with `feature.circular-pattern-controls-assumed`. Where the axis of the selected entity reads, the decoder states whether it points against the stored displacement. Where it does not read, the decoder assumes that it points along the displacement, and reports `feature.circular-pattern-controls-assumed` where the sense decides a placement (DR-338). A work axis, a sketch curve, or an origin axis of another component, none of whose compared lines is the stored line, stays selected by its identity, the stored line gives the placements, and the decoder reports `feature.circular-pattern-controls-assumed`. A selection operand that resolves to no entity stays native (`feature.design-operand-native`). Both extended forms store the origin at offset 25 and the displacement at offset 49; the axis passes through the origin along the normalized displacement. A 221-byte or 241-byte record supplies the axis when the scope contains no solved axis record, and exactly one such record supplies it; it takes precedence over an earlier axis record. In a 220-byte or 221-byte record, the displacement runs along the own direction of the entity that supplies the axis: the direction of an origin axis or a work axis, the axis of the surface of a face, whatever the sense of the face on that surface, the normal of the circle of an edge, the normal of the Sketch of a sketch circle or arc, and the vector from the start to the end of a linear edge or a sketch line. The instances of a positive total angle turn counterclockwise about the displacement, also in a 395-byte record. About the axis of another record form, this sense is an assumption (DR-338), and with it the sides and the sense that this paragraph states for the instances. The direction of an earlier axis record is that of the carrier that its identity supplies. Where the reversed sense places other instances, the decoder reports `feature.circular-pattern-controls-assumed` for the assumption. A component pattern tells its copies apart, so the reversed sense also places other instances where it moves a copy: at every step that is not half a turn from the seed. A circular-pattern scope can store an indexed circular-pattern payload. After the indexed header and ten zero bytes, payload offset 21 stores the symmetric byte: `1` places the instances on both sides of the seed, and `0` places them on one side. Marked references to the total-angle owner and the axis record start at offsets 22 and 33. A u32 reference count at offset 44 and that many marked references follow. The circular distribution block comes next: eight zero bytes, the u32 Compute option, a u32 seed kind (`0` faces, `1` features, `2` bodies), u32 `0xffffffff`, and byte `1`. The short form of the block stores four zero bytes in place of the eight, as in a rectangular pattern. The Compute option is `0` for Optimized, `1` for Identical, and `2` for Adjust. The decoder states it as it states the option of a rectangular pattern. A seed kind above `2`, or one that differs from the kind of the seeds that the seed group supplies, charges `feature.pattern-payload-seed-unconfirmed`, and the pattern keeps its seeds. A u32 entry count, that many sixteen-byte entries, a u32 instance count equal to the pattern count, and that many marked references to generated-instance records follow. The older circular distribution block stores the u32 Compute option, the u32 seed kind, and byte `1` without a zero run and without a sentinel; the entry count and the fields after it follow in the same order. In a stream with typed references, each reference of a payload with the older block is a 51-byte typed local reference. The entry count is the pattern count minus one; the older block can also store an entry count of zero. Entry `n`, from zero, stores the u64 instance key `n + 2` and a u64 record index. The payload closes with the suffix of the rectangular-pattern payload: marked references to the count owner, the pattern scope, and the seed construction-operand group, then a u32 count of suppressed instances and that many u32 instance keys. Instance `k` of a one-sided circular pattern, `k` steps from the seed in the positive sense about the axis, has key `k + 1`; the seed's key is `1`. The pattern omits each suppressed instance. Each key is distinct and names an instance other than the seed within the count. When the count, the total angle, the axis record, and this payload read, and the payload's symmetric byte is `0`, a run over a full turn steps by the total angle divided by the count. A run with the symmetric byte `0` over less than a full turn steps by the total angle divided by the count minus one, and its last instance lies at the total angle from the seed. With the symmetric byte `1`, a run over less than a full turn steps by the total angle divided by the count minus one, and the total angle runs from the first instance to the last. On such a partial turn, an odd count puts the same number of instances on each side of the seed, and an even count puts one more instance on the clockwise side than on the counterclockwise side. The decoder states the run of an even count about the reversed axis direction, because CADIR puts the unpaired instance on the positive side. The keys of a symmetric run over less than a full turn alternate between the sides: instance `k`, `k` steps from the seed, has key `2k` clockwise and key `2k + 1` counterclockwise. The key order is an assumption (DR-925, `feature.circular-pattern-controls-assumed`). The keys of a symmetric run over a full turn are open (DR-925). A symmetric run over a negative total angle is read with the two sides exchanged (DR-1030, `feature.circular-pattern-controls-assumed`). When the axis record is the 130-byte form and the run covers less than a full turn or the payload suppresses an instance, the positions of the instances and the positions that the keys name depend on whether its separator byte reverses the direction of travel (DR-327, `feature.circular-pattern-controls-assumed`).

The linked circular-pattern axis frame has 241 bytes. It has the 220-byte axis frame fields, with one zero byte before the three negative-one scalars and two marked selection links in place of the two zero bytes after the selection reference. Fields from the negative-one scalars through the selection reference move by one byte. Fields from the auxiliary count through the scope reference move by 21 bytes. The selection links remain native. The origin and displacement define the axis with the same units and normalization rule.

A Design rectangular-pattern scope stores four parameter owners in owner-local order: U instance count, V instance count, U extent, and V extent. Each count is a positive integer including the seed. A direction with count one holds only the seed, and its extent can be nonzero. A direction with count greater than one and a nonzero signed distance is active, and at least one direction is active. A direction with count greater than one and zero distance repeats the seed in place: its instances coincide with the instances of the other direction. Distances are stored in centimetres. A pattern payload with a distribution block states the distance type of both distance owners. In a scope without a readable block, generated instances whose last placement lies at the stated distance from the seed show a seed-to-final-instance extent. Without such instances the distances are read as adjacent spacing, with `feature.rectangular-pattern-distance-form-assumed`. The entity kind of a direction record is `7` for a construction axis, `8` for a model edge, and `10` for a sketch curve; it is independent of the distance type. For an extent, adjacent spacing is the extent divided by count minus one. Each value is the evaluated scalar duplicated by its parameter owner, independent of the owner-frame class and width.

When exactly one rectangular-pattern direction is active and the scope reference table holds no direction record, the scope references the seed record, the four parameter owners, a metadata record, one generated-instance record per non-seed instance, and an aggregate record. The seed and generated-instance records contain a unique common-basis transform run whose translations divide the signed seed-to-final extent into equal intervals. Transform translations are stored in centimetres.

A rectangular-pattern direction record has a 220-byte, 221-byte, 241-byte, 195-byte, 196-byte, 215-byte, 216-byte, 395-byte, or 495-byte form. The 241-byte form has the frame of the linked circular-pattern axis: it is the 221-byte form with two marked references in the place of the two zero bytes after the selection-operand reference. Each form can store each entity kind of a linear direction, `7`, `8`, or `10`, at offset 89. The direction records of one scope can have different forms and different entity kinds. The 220-byte form has its paired header at offset 220. The scope reference table stores direction records in U-then-V order, and the reference after each direction record is its selection operand. The 220-byte form stores one record for each active direction or carries V in the pattern payload. A scope can also store both direction records, direction one first, when one direction has count one; the record of that inactive direction places no instance. When only direction two is active, the scope stores one direction record, and no pattern payload names that record as the direction-two record or carries V, the record gives direction two, with `feature.rectangular-pattern-direction-two-record-assumed` (DR-895). The 221-byte form can store the U record and carry V in that payload. After the indexed header and ten zero bytes, a direction record stores a u32 selection kind `8` or `16` at offset 21, a three-component origin in centimetres at offset 25, and a three-component displacement in centimetres at offset 49. For an edge with selection kind `8`, the origin is the edge start point and the displacement is the edge vector. Sixteen zero bytes follow the displacement. Offset 89 stores the u32 entity kind, and offsets 93, 101, and 109 store f64 `-1.0`. Offset 117 stores u32 `1`, and the marked selection-operand reference starts at offset 121, followed by two zero bytes. Offset 134 stores u32 `1`, and a marked reference starts at offset 138. Offset 149 stores u64 `0x0000000400000000`, followed by ten zero bytes. Offset 167 stores a nonzero u32, offset 171 a finite f64, and offset 179 the same u32. Marked references to the direction record's index plus two and plus one start at offsets 183 and 197; `u8 1` and two zero bytes separate them. One zero byte and the marked scope reference at offset 209 close the frame. The displacement is nonzero and finite; selection kind `16` stores a unit displacement. For both selection kinds the direction of the pattern is the normalized displacement, and a negative extent reverses it. When a scope stores both a direction record and a generated-instance transform run of one active direction, the run states the direction; a record that states another direction charges `feature.rectangular-pattern-direction-record-disagrees`.

The selection operand of a direction record can be a persistent entity selection of type `5A1BF548-241F-46FD-9FB5-E4B05126EB9D`, version `1`, with one paired header, for selection kind `8` and for selection kind `16`. Its nested identity record has one of the forms of "A nested persistent entity-selection identity has a 45-byte expanded form or a 29-byte compact form". For entity kind `7`, the identity record has type `90055C05-546C-4EE7-B3C9-3DD922AD0C9C`, version `0`, and the compact form, and it names an origin axis or a work axis. For entity kind `10`, it has type `E2CEFD18-D755-4E09-8E7F-953A2F6D43F8`, version `0`, and the expanded form, and it names a sketch curve. The identities name these entities as those of a circular-pattern axis do. The decoder compares the direction of the named axis or line with that of the pattern, in either sense. A line of the component of the pattern that is not parallel to the direction, or a sketch curve that is not a line, leaves the selection native with `feature.rectangular-pattern-direction-record-disagrees`. The entity can belong to another component than the pattern; the decoder then states that component. A component can move after the pattern was made, so an entity of another component stays selected where its line does not now lie along the direction, or where its component does not have exactly one place, counted as for a circular pattern; the decoder then reports `feature.pattern-axis-component-assumed` (DR-95). Where the design has more than one component, an entity whose component does not read leaves the selection native; the decoder reads an entity whose feature stores no owner as one of the component of a pattern that stores none. An entity whose line does not read is selected by its identity alone. A work axis that the type table does not list as an axis, and an entity of a feature that does not precede the pattern, leave the selection native.

The 221-byte spacing direction form has the same header, selection kind, origin, displacement, and sixteen zero bytes as the 220-byte form. Offset 93 is a zero byte. Every field from the 220-byte form's offset 93 onward is one byte later. Its paired header starts at offset 221. The direction record's selection reference names the following selection operand.

The compact spacing direction form is a 195-byte frame. Its paired header starts at offset 195. It stores the indexed header, selection kind, origin, displacement, zero runs, and entity kind at the same offsets as the 220-byte form through offset 92. The selection count starts at offset 93. Fields from the 220-byte form's offsets 117 through 193 are 24 bytes earlier. Two zero bytes at offsets 170 and 171 separate the references to the direction record's index plus two and plus one. Fields from the 220-byte form's offset 197 onward are 25 bytes earlier.

The typed compact spacing direction form is a 395-byte frame. It stores the fields of the compact spacing form in the same order, and each of its five references is a 51-byte typed local reference. Its paired header starts at offset 395. The selection reference starts at offset 97, the auxiliary reference at 154, the reference to record index plus two at 239, the reference to record index plus one at 292, and the scope reference at 344.

The linked spacing direction form is a 216-byte frame. Its header, selection kind, origin, displacement, and zero runs have the compact spacing form's offsets through byte 92. The selection count is `1` at offset 93 and its marked selection reference starts at offset 97. Two further marked references start at offsets 108 and 119. They name two operand-path locators ([Cross-component operands and datums](11-cross-component-and-datums.md)). The auxiliary count is `1` at offset 130 and the auxiliary reference starts at offset 134. The role at offset 145 is u64 `0x0000000400000000`, followed by ten zero bytes. The nonzero opaque u32 is at offset 163, its finite f64 at 167, and the repeated u32 at 175. Marked references to the direction record's index plus two and plus one start at offsets 179 and 193; `u8 1` and two zero bytes separate them. One zero byte and the marked scope reference at offset 205 close the frame. Its paired header starts at offset 216. Origin and displacement have the same meaning and sign rule as the other direction forms.

The linked extent direction form is a 215-byte frame. It has the linked spacing form's fields through offset 189. Two zero bytes at offsets 190 and 191 separate the references to the direction record's index plus two and plus one; the latter reference starts at offset 192. A zero byte at offset 203 and the marked scope reference at offset 204 close the frame. The paired header starts at offset 215. Origin, displacement, and the negative-extent sign rule are shared by the direction forms.

The typed linked extent direction form is a 495-byte frame. It stores the fields of the linked extent form in the same order, and each of its seven references is a 51-byte typed local reference. It has the offsets of the typed linked circular-pattern axis frame. Its selection links start at offsets 148 and 199, and its paired header starts at offset 495.

The compact extent direction form is a 196-byte frame. Its paired header starts at offset 196. It is the 220-byte form without the three f64 values at offsets 93 through 116: the indexed header, selection kind, origin, displacement, zero runs, and entity kind have the 220-byte form's offsets through offset 92, the selection count starts at offset 93, and every field from the 220-byte form's offset 117 onward is 24 bytes earlier. A linear pattern direction without an admitted direction record or a generated-instance transform run is unresolved, with `feature.design-operand-omitted`.

A rectangular-pattern scope can store an indexed pattern payload linked to the seed construction-operand group. The payload has a 133-byte prefix and a suffix of at least 37 bytes. The prefix stores the eleven-byte indexed header, eight zero bytes at offset 11, byte `1` at offset 19, u32 `2` at offset 20, the marked U-count-owner reference at offset 24, four zero bytes at offset 35, the marked V-count-owner reference at offset 39, nine zero bytes at offset 50, and u32 `0xffffffff` at offset 59. Three finite f64 components at offset 63 store the V displacement; they are zero when direction two is not active. Marked references at offsets 87, 98, 111, and 122 name the U-distance owner, V-distance owner, V-count owner, and U-direction record. Offset 109 stores the symmetric byte of direction one: `1` places the instances of direction one on both sides of the seed, and `0` places them on one side. The direction-one count includes the seed. A symmetric direction with an even count places half of the count along the direction and the remaining instances other than the seed against it. A symmetric direction with an odd count places an equal number of instances on each side. Offset 110 stores the symmetric byte of direction two, with the same values and the same placement rule. The direction-two count includes the seed. A symmetric byte `1` on a direction that is not active has no effect. The payload has a distribution block after the prefix. The block starts with one byte `0`, or with a marked reference to the V-direction record. When direction one has count one, direction two has a count above one, and the scope stores a direction-two record, the block starts with the marked reference to that record. A scope whose direction two has no picked entity stores only the record that offset 122 names. That record is the direction-one record, also when direction one has count one or zero distance; the block starts with byte `0`, and the V displacement gives direction two with its sense. Next come a u32 body count, that many marked body references, eight zero bytes, the u32 Compute option, the u32 seed kind, and u32 `0xffffffff`. Each body reference names a body browser node of type `D26351F0-5940-4D23-AA20-2C35475A6D9E`. The short form of the block stores four zero bytes in place of the eight, with either leading form and with any body count. Every field after the zero bytes is then four bytes earlier. The position of the u32 `0xffffffff` after the seed kind separates the two forms. The Compute option is `0` for Optimized, `1` for Identical, and `2` for Adjust. A pattern of feature seeds reads Identical as the Identical method and Adjust as the Adjust method. It reads Optimized as the Adjust method and charges `feature.pattern-optimized-compute-assumed` at information severity. The two options can give different bodies. For a cut that ends on a slanted edge of the body, an Optimized instance extends to the edge at its own place, and an Adjust instance keeps the extent of the seed and ends inside the body. The Identical option fails on that cut. A rectangular or circular pattern of bodies keeps its Compute option as the source setting `f3d:compute_option`, because every option copies a whole body unchanged. A rectangular or circular pattern whose payload does not read names the Compute option among the operands that `feature.design-operand-omitted` lists. The seed kind is `0` for a face seed, `1` for a feature seed, and `2` for a body seed. Seed kinds `0` and `2` have zero body references. For face, feature, and body seeds, the seed kind is the kind of the seeds that the seed group supplies. A block with a seed kind above `2`, a seed kind that differs from the kind of those seeds, body references with seed kind `0` or `2`, or a body reference to a record of another type charges `feature.pattern-payload-seed-unconfirmed`, and the pattern keeps its seeds. The next byte is the distance type: `0` makes each distance owner the adjacent spacing, and `1` makes it the seed-to-final-instance extent. In a symmetric direction of count n, the extent runs from the seed to the final instance along the direction, and the spacing is the absolute extent divided by ⌊n / 2⌋. A negative extent reverses the direction, and the ⌊n / 2⌋ instances lie along the reversed direction. A u32 entry count, that many sixteen-byte entries, a u32 instance count, and that many marked references to generated-instance records follow. The instance count is the product of the two counts, or one less when no reference names the instance record of the seed. The entry count is independent of the two counts: entries of positions outside both counts remain in the run. The suffix is three marked references in order: U-count owner, containing pattern scope, and seed construction-operand group, followed by a u32 count of suppressed instances and that many u32 instance keys. The instance at zero-based position `u` in direction one and `v` in direction two has key `(s + 1)(s + 2) / 2 − v` with `s = u + v`; the seed's key is `1`. In a symmetric direction, position `0` is the seed, an odd position `k` lies `(k + 1) / 2` distances along the direction, and an even position `k` lies `k / 2` distances against it. The pattern omits each suppressed instance. Each key is distinct and names a position other than the seed within both counts. The suffix is 37 bytes when no instance is suppressed. The next indexed header ends the payload. A generated-instance record with plain references has 36 bytes: the eleven-byte indexed header, ten zero bytes, the u32 instance key at offset 21, and a marked reference to the pattern payload at offset 25. The seed group is a member of the scope reference table. Exactly one payload with these links supplies V and the distribution block. Its normalized displacement gives V before the V distance sign applies. The seed group supplies feature, face, or body seeds independently of both direction carriers. A class-261 counted group that selects a feature is a seed group and supplies no direction vector.

The older pattern payload form has a 125-byte prefix. Five zero bytes at offset 50 replace the zero run and the u32 `0xffffffff` of the 133-byte prefix, and every field from the V displacement onward is eight bytes earlier. Its distribution block stores the leading byte or V-direction reference, the body count, the body references, the u32 Compute option, the u32 seed kind, and the distance-type byte without a zero run and without a sentinel. The entry count, the entries, the instance references, and the suffix follow as in the current form. In a stream with typed references, each reference of the older form is a 51-byte typed local reference.

When the seed is a Design face or body selection, the scope reference table contains exactly one non-empty seed construction-operand group. Role `0x0000000400000000` selects faces and role `0x0000000800000000` selects a whole body. A role-`0x0000000400000000` seed group whose members are all whole-body recipe operands selects those bodies. Role `0x0000001000000000` selects faces, and a `bounded_face_recipe_data` record follows each member; this face seed group of a rectangular- or circular-pattern scope can stand before or after the parameter owners in the reference table, at any scope-reference ordinal other than zero. In a role-`0x0000000400000000` rectangular- or circular-pattern seed group, an entity-selection member whose identity record is the 29-byte compact form selects a feature instead of faces when its u64 identity is the record index of a feature scope in the same stream that has a history state and that the feature-timeline item run lists before the pattern. An unlisted scope is an internal operation operand, so a member that names it selects no feature. A group whose members all select features in this way supplies those features as the seeds, in member order. A role-`0x0000000800000000` seed group whose members all name such scopes in the compact form selects those features instead of bodies, unless the pattern payload stores seed kind `2`. The copies then repeat the operations of the features: a pattern of an `Extrude` cut and its `Fillet` changes the target body and makes no new body. This seed group is independent of the four scalar-owner records. A component pattern uses the component-occurrence payload in the exact instance sequence as its seed carrier. More than one non-empty group with a seed role does not define a unique seed.

The prologue of a rectangular or circular component-pattern scope can list the occurrences of the pattern. The list is then the seed carrier of the pattern, and the seed group has no members. Eleven zero bytes follow the indexed header, and the u32 step count is at offset 22. In the flagged form, nine zero bytes follow the header, `u8 1` is at offset 20 and five zero bytes follow it, and the u32 step count is at offset 26. One reference to an occurrence step of type `2D6E13A1-BBEF-4FB3-9277-00D99F634136` and one placement follow for each step: byte `1` for the identity placement, or byte `0` and sixteen row-major f64 values with centimetre translations. The steps of the seeds come first, and the steps of the copies follow. The first reference of a step names the carrier of its occurrence.

A u32 entry count and the entries follow the component-pattern steps. A component-pattern entry stores the u64 instance key at offset 0 and a u32 pair count at offset 8. The pair count is the number of seeds. Each pair stores the GUID of a copy and the GUID of its seed as counted UTF-16LE text. The keys are those of the suppressed-instance list of the pattern payload. Key `1` is the seed position, and both GUIDs of its pairs name the seed. A same-segment reference to the pattern payload follows the entries. The entry gives each copy its instance. An entry whose copy no step of the prologue places is left from an earlier state of the pattern and gives no instance. A position that the counts include and that has no copy is a skipped instance. A step whose occurrence no entry names charges `feature.design-operand-omitted`, and so does a suppressed instance that has a copy. In a scope with this list, the seed kind of the pattern payload is `0`.

A rectangular or circular pattern binds each count parameter through the count-owner record that its construction names. The owner-local ordinal does not override this link. The owner must identify one parameter in the same feature scope and stream. A count with no unique parameter link remains a literal.

A Design path-pattern scope stores two counted construction-operand groups. In the seed-first form the seed group is at scope-reference ordinal one, and its members are the ordered references that immediately follow it in the scope reference table. When ordered references one and two name parameter owners of the scope, the seed group is at scope-reference ordinal three. Role `0x0000000800000000` selects bodies through whole-body recipe operands, and role `0x0000001000000000` selects faces through `bounded_face_recipe_data` members. The path group has role `0x0000000500000000` and a later scope-reference ordinal than every seed member. Its members form the pattern path in member order. Each is an entity selection of a sketch curve or an edge-recipe operand, which selects an edge of the preceding history topology as a `Sweep` path edge does. The scope's parameter owners at owner-local ordinals zero and one link to parameters with source kinds `countU` and `PathPatternDelta`. The `countU` parameter is the instance count, a unitless positive integer that includes the seed. The `PathPatternDelta` parameter is the path distance in centimetres.

A path-pattern seed group with role `0x0000000400000000` carries entity-selection members. A compact identity has a 29-byte frame and stores a u64 identity. A decoder reads the identity as the record index of the scope of an earlier feature, which is the seed. This reading is open (DR-493) and carries `feature.path-pattern-feature-seed-assumed`. A reordered path-pattern reference table places the count owner and distance owner at ordinals one and two, followed by the seed group and its members. The path group follows the seed members.

The path-pattern scope prefix names its settings record. In the expanded prefix, scope offsets 11 through 19 are zero, offset 20 stores u32 `1`, offset 24 is zero, and the marked settings reference starts at offset 25. In the compact prefix, scope offsets 11 through 20 are zero and the marked settings reference starts at offset 21. A path-pattern settings record has type GUID `BE1FB171-D98A-4A4D-99C2-3738627CF79C`, version `4`. It stores marked references to the count owner at offset 24 and to the distance owner at offset 39, and both owners are in the scope reference table, the count owner first. It stores the seed reference point as three f64 model coordinates in centimetres at offset 55, u8 `1` at offset 79, the flip flag at offset 80, the orientation flag at offset 81, the symmetric flag at offset 82, a marked reference to the path group at offset 83, the first placement distance as an f64 at offset 94, marked references to the distance owner at offset 102 and to the path-start record at offset 113, the start fraction as an f64 at offset 124, and a u32 reference count at offset 132. That many marked references follow at offset 136. The start fraction is the part of the path length that lies behind the pattern start point in the run direction: with flip flag `0` it is measured from the path start, and with flip flag `1` from the path end. With distance type `0` the first placement distance is, in centimetres, the path distance minus the product of the start fraction and the path length. With distance type `1` it is this difference divided by the count minus one. It is the signed step between the instances: instance `k` lies from the seed at `k` times this distance in the run direction, and against the run direction when the distance is negative. A pattern of one instance consists of the seed: its start point places no instance, and with distance type `1` its first placement distance is a division by zero with no finite value. A symmetric pattern puts the instances of its other side at the negated distances. On a curved path the step is an arc length from the pattern start point, and the seed moves by the vector from the start point to the point of the path at `k` steps; before its start an open path continues along its tangent. With another start fraction than `0`, this reading is open (DR-290) for a flipped or symmetric pattern that has distance type `1` or a curved path, for distance type `1` on a curved path, for a closed path, and for instances past the end of a curved path. An open reading carries `feature.path-pattern-start-placement-assumed`. The picked curves are the whole path when these distances and the start fraction give the sum of their lengths; for other curves the reading carries the same loss. Distance type `0` makes the path distance the spacing between adjacent instances. Distance type `1` makes it the total extent from the path start, in the run direction, to the path position that lies count minus one steps from the pattern start point; with start fraction `0` this is the extent from the seed, and the adjacent spacing is the distance divided by the count minus one. Flip flag `1` runs the instances against the path direction. Orientation flag `1` turns each instance with the path direction; orientation flag `0` keeps the seed orientation. Symmetric flag `1` puts instances on both sides of the pattern start point, and the count then includes the instances of both sides. The scope reference table holds exactly one record of the path-start type. A path-start record in the scope reference table has type GUID `69EE2FA7-BCC7-449E-9CA9-976CEFDFED44`, version `3`, and a 197-byte frame. It stores the path parameter of the pattern start point as an f64 at offset 25, the start point as three f64 model coordinates in centimetres at offset 42, and a u32 at offset 66 with the value `2` or `11`. A line path and a chain of a line and an arc store `11`, and a circular-arc path can store either value. The meaning of this word is open (DR-290). A record of an earlier type version has the members of §3.1 "A direct `WorkPoint` scope references a point-data construction record" that its version stores: the path parameter is the first of the two `param` values, the start point is `point3d`, the u32 is `refType`, and the frame ends at the next indexed header.

The path-pattern controls follow the counted references of the settings record, and their offsets are relative to the end of these references. They store the Compute option as a u32 at offset 8, with value `0` for Optimized, `1` for Identical, and `2` for Adjust, u32 `1` at offset 12, bytes `ff ff ff ff` at offset 16, the distance-type byte at offset 20, and a u32 instance count at offset 21. That many 16-byte instance entries follow at offset 25: the instance ordinal from `1` and a persistent identity, each as a u64. The seed has no entry. A u32 element count and that many marked references follow, then marked references to the count owner, to the scope, and to the seed group. A u32 count of suppressed instances and that many u32 instance keys follow, as in the suffix of a rectangular pattern payload. The next indexed header follows them. The decoder also reads a scope prefix, a settings record, and controls whose references are all 51-byte typed local references; each later field moves by 40 bytes for every reference before it.

A settings record of type version `3` stores no start fraction: its u32 reference count is at offset 124 and its references follow at offset 128. The fields before offset 124 are those of version `4`. Its controls have neither the eight zero bytes nor the bytes `ff ff ff ff`: they store the Compute option as a u32 at offset 0, a u32 at offset 4, the distance-type byte at offset 8, and the u32 instance count at offset 9, and the instance entries follow at offset 13. The lists after the instance entries are those of version `4`. The scope reference table places the count owner and the distance owner at ordinals one and two. The pattern start point is the path start when the first placement distance is the path distance with distance type `0`, and the path distance divided by the count minus one with distance type `1`. Another first placement distance names a start point along the path, and `feature.design-operand-omitted` reports the placement of the instances.

A settings record of version `4` is reordered when the scope reference table places its count owner and distance owner at ordinals one and two. It has the same fields. Its reading by them is open (DR-493) and carries `feature.path-pattern-reordered-settings-assumed`.

A settings record of 267 bytes, or a reordered one of 298 bytes, whose lists do not end at the next indexed header, or whose owner references do not agree with the scope reference table, is read with its controls at offset 136. This reading is open (DR-493) and carries `feature.path-pattern-settings-frame-assumed`.

A Design Mirror scope stores one seed group with role `0x0000000400000000` or `0x0000000800000000` and one mirror-plane group with role `0x0000000500000000`. The seeds of a Mirror can be a body in both roles: a role-`0x0000000400000000` group whose members are all whole-body recipe operands selects those bodies, for example the body that a `SurfaceStitch` makes. A Mirror scope can also store a counted group with role `0x0000001000000000` whose members are class-256 persistent selection records. A Mirror scope that repeats faces instead stores its seed group with role `0x0000001000000000` at scope-reference ordinal one; each member is followed by a `bounded_face_recipe_data` record, as in a `C-Pattern` or `R-Pattern` face seed group. Ordinary forms store a count owner at owner-local ordinal zero; class-441/267 stores the count in the class-426 frame at scope-reference ordinal 3. When a scope has no readable count of two, the decoder keeps its seeds, plane, and tolerance, and reports the count. A stitch-tolerance owner, whose Design parameter has source kind `mirrorStitchTolerance`, is at owner-local ordinal one. The count is exactly two, including the seed. The stitch tolerance is a positive length in centimetres. A Mirror scope without that owner leaves its stitch tolerance unstated. The f64 that follows the evaluation epoch in the tail of a Mirror scope is the evaluation duration of the [feature item tail](15-sketch-and-extrude-design.md#records-of-a-sketch-and-extrude-design). The plane group has one compact feature-reference, entity-selection, or face-recipe member. A face-recipe member's recipe record precedes the indexed header that follows its `N+3` record, so a member that also reads as an entity selection is that entity selection when the face reading's recipe program starts at or after the header that closes the entity-selection frame. A compact feature-reference primary record refers to its record index plus three and is followed by paired, nested, and identity records at consecutive indexes; the identity record stores the referenced index after ten zero bytes. A plane reference names the constructed plane entity of a WorkPlane scope. The WorkPlane frame's translation column is the mirror-plane origin in centimetres and its third basis column is the unit plane normal. A plane in another component is stated in the frame of that component. The two nullable reference slots of the plane group then name two operand-path locators of type `2E3AC990-483D-4A55-8662-C064B976A957`: the first names the component of the Mirror, and the second names the component that holds the plane. The relative-placement carrier of the group, `inverse(A) * B` for the placements `A` and `B` of the two locators, takes the frame of the `WorkPlane` or of the origin plane into the component of the Mirror. The compact carrier with boolean `true` leaves the plane in its place. The placements are those at the pick, and a later move of a component leaves them unchanged. The component that holds a `WorkPlane` is the owner of its scope, and the component that holds an origin plane is the one whose origin registers the primary identity of the plane selection. Where the group names two locators and the decoder reads no placement from its carrier, the decoder reads the frame of a `WorkPlane` in the component of the Mirror and reports `feature.mirror-work-plane-frame-assumed` (DR-400). A plane entity selection whose primary identity is an origin plane in the `MetaStream` type table names that Design Geometry origin plane. A plane entity selection whose primary identity the type table lists as a constructed plane names the `WorkPlane` scope that the plane entity at that record references. Where the record references no `WorkPlane` scope of the design, the selection names the `WorkPlane` scope at the record after it whose plane entity is not read. Neither binding requires a history state pair. State numbers can occur in several ASM histories; that ambiguity does not change a registered origin plane. Historical face and face-recipe selections still require one unique history state pair. A plane entity selection whose primary identity is an origin axis or unclassified binds no plane. A plane entity selection whose primary identity is not an origin entity resolves its primary and auxiliary persistent identities against historical faces in the same ASM history namespace. One auxiliary-identity candidate selects the face. When the auxiliary identity has no historical candidate, one primary-identity candidate selects it. Multiple candidates do not select a plane. A Mirror scope that stores no preceding history state takes it from its history state. When the selected identity exists in the scope's preceding history state, that state supplies the plane. Otherwise every state containing the selected identity must supply the same plane. In each contributing state a loop identity defines the plane through its complete coedge-edge-curve chain: every edge has one axis-bearing analytic curve, and all curve axes are normal to the same plane. Other identity kinds use the selected face, which has exactly one surface carrier with exactly one planar definition. A face-recipe member uses the face-recipe envelope and resolves its preceding candidate faces in the scope's preceding history state. Where one or more of these faces repeat every persistent name of the recipe with its complete reference list, only they are candidates. Every resolved candidate must have exactly one planar surface carrier, and all candidate planes must be coincident; the lowest stable face slot supplies the origin and normal. A missing carrier, a nonplanar candidate, or noncoincident candidate planes binds no plane by name. The faces that the Mirror adds can then select one: a candidate plane is the mirror plane when the reflection in it takes every added plane face onto the plane of a face in the preceding history state, and the plane of no other candidate does so. The added plane faces must include three whose planes meet in one point. The decoder reports `feature.mirror-plane-result-assumed` for such a plane ([DR-5002](../f3d-open-items/4-t-splines/DR-5002.md)). A plane entity selection also names the frame of its plane: a u32 `1` and one local reference follow the serialization form of its prefix, and the reference names a record of type `CC54ECAD-6DE8-4DE1-803D-BBE0E751975B`, version `0`, which has the layout of the [placement transform](../../layouts/f3d.md#sketch_item_placement_transform) of a Sketch. The frame is that of the plane in the component that holds it, and its normal is the cross product of the first and the second axis. An identity record without a selection identity can close such a selection. A Mirror whose plane selection binds no plane takes this frame, moved by the relative placement of the plane group; the decoder reports `feature.mirror-plane-stored-frame-assumed`, because it is open whether the record follows a later change of the plane (DR-400). A Mirror without a plane reports `feature.mirror-plane-unresolved`. The origin and unit normal are in model-space millimetres. This origin and normal are the solved value of the mirror plane, for a face or origin-plane selection as for a WorkPlane. Where the plane group gives no relative placement, an origin plane that is not an origin of the Mirror's own component is read in the frame of that component, and the decoder reports `feature.mirror-origin-plane-frame-assumed` (DR-400). A selected face stores no x axis for the Mirror, so the neutral x axis follows from the normal. Take the model axis of the largest absolute component of the normal; among equal components, X precedes Y, and Y precedes Z. The next model axis in the cycle X, Y, Z, X, projected into the plane and normalized, is the neutral x axis. For an origin plane, this rule gives the stored u axis. A role-`0x0000000800000000` seed group can use the same compact form to name complete preceding feature scopes: a group with one member names one scope, and a group with several members, each of the 29-byte compact form, names one scope with each member, in member order, by the rectangular- and circular-pattern rule. Role-`0x0000000400000000` seed members select faces through entity-selection or historical face-selection operands. In a role-`0x0000000400000000` Mirror seed group, an entity-selection member whose identity record is the 29-byte compact form selects a feature by the rectangular- and circular-pattern rule. Role-`0x0000000800000000` seed members select bodies through whole-body recipe operands. The nested-record reference of a whole-body recipe operand uses the local reference encoding, with an optional ASCII type GUID before its two flag bytes. The asset and context GUID strings follow the reference and the u32 value `1`. The compact body-operand reference prefix has 19 bytes; the typed body-operand reference prefix has 59 bytes. Each prefix contains the local reference, u32 `1`, and the asset GUID string length. The asset GUID code units follow the prefix. A face-recipe operand of a Mirror scope uses a whole-face or bounded-face recipe in the role-`0x0000000500000000` plane group and a whole-face recipe in a role-`0x0000000800000000` seed group. A role-`0x0000000400000000` seed group has no face-recipe operand.

A Mirror scope prefix names its settings record. In the expanded prefix, scope offsets 11 through 19 are zero, offset 20 stores u32 `1`, offset 24 is zero, and the marked settings reference starts at offset 25. In the compact prefix, scope offsets 11 through 20 are zero and the marked settings reference starts at offset 21. A Mirror settings record has type GUID `C444E6AD-33DC-4877-B037-A3A5518856B1` and version `1`. Relative to its indexed header, it stores ten zero bytes at offset 11, the Combine flag at offset 21, a marked reference to the stitch-tolerance owner at offset 22, and a marked reference to the mirror-plane group at offset 33. Each marked reference is byte `01`, a u32 record index, and six zero bytes. With Combine flag `1`, the reflected copy of a seed body merges with its seed. With Combine flag `0`, the copy is a separate body.

In the coordinate frame of the design that defines them, the XY, XZ, and YZ origin planes have origin `(0, 0, 0)`, canonical unit normal `(+z)`, `(+y)`, and `(+x)`, and in-plane u axis `(+x)`, `(+z)`, and `(+y)`, respectively. The v axis completes the right-handed frame, so the normal is `u × v`. A body face selected as a Mirror plane is a face-recipe operand, and historical candidates for an origin-plane identity describe unrelated ASM topology. When the Design type table rules out an origin entity for the primary identity `p` of a compact plane entity selection and lists `p` under the construction-plane type `8D424E29-DE23-4B1F-A3AD-84C52A497D1A` and under no other type, the selection names the `WorkPlane` scope at record `p + 1`, and historical candidates for `p` describe unrelated ASM topology.

A sketch rectangular-pattern direction's evaluated distance is the source distance scalar. A relation with a non-empty counted reference run stores adjacent spacing; a relation with an empty run stores the total seed-to-final-instance span. Count includes the seed. The neutral adjacent spacing is the scalar for the first form and `evaluated_distance / (count - 1)` for the second. A count-one direction has zero generated displacement.

A `Sweep` construction with operation Join, Cut, or Intersect stores one body operand group with role `0x0000000400000000` or `0x0000000800000000`. These roles do not select the result operation; the scope operation field selects it. A NewBody construction has no body group. A construction with one profile group and no guide-face group has one or two path groups. Each body group has a nonempty ordered member run.

A guide-surface `Sweep` has two role-`0x0000004100000000` groups: one carries the persistent profile selection and the other carries the scope's sketch-profile record. Its sole role-`0x0000000500000000` group identifies the path, and one role-`0x0000001100000000` group identifies the guide faces that constrain the section frame. A short six-lane scope can instead store its guide faces in a second role-`0x0000000500000000` group. The guide-face reference of the [short six-lane Sweep controls](../../layouts/f3d.md#short_six_lane_sweep_controls) names that group, and the guide-rail reference is null.

A `SurfaceRuled` scope starts with the [SurfaceRuled scope header](../../layouts/f3d.md#surface_ruled_scope_header): nine zero bytes at offsets 11 through 19 after its indexed header, and a property-block presence byte at offset 20. Presence byte `1` is followed by u32 zero, an empty property block, and the header ends at offset 25. [DR-4209](../f3d-open-items/4-t-splines/DR-4209.md) records the header with another presence byte. The [SurfaceRuled controls](../../layouts/f3d.md#surface_ruled_controls) follow the header, with offsets relative to its end. The alternate-face byte at control offset 0 is `1` when the opposite incident face of the boundary edge gives the angle reference and `0` otherwise. The mitered-corner byte at control offset 1 is `1` for mitered corners and `0` for rounded corners. Control offset 2 stores a zero byte. Marked references at control offsets 3 and 14 name the ruled-angle and ruled-distance parameter owners. The ruled-type u32 at control offset 25 is `0` for a surface normal to the support faces, `1` for a surface tangent to them, and `2` for a surface along a selected direction. The controls are followed by a counted marked-reference run of boundary-edge groups, a zero u32, a counted auxiliary-reference run, a zero u32, and a counted run of selection inputs. The boundary-edge groups give the ruled edges in order. The first selection input is an edge group with one member, whose edge recipe is byte-identical, after the record header, to that of the first boundary edge; it adds no ruled edge. [DR-4209](../f3d-open-items/4-t-splines/DR-4209.md) records other selection inputs and a run that does not start with this edge group. A surface along a selected direction has one more selection input, the last, a version-4 point-direction record with the point-data layout above. Its single local input is the selection that gives the direction, and its nonzero vector is the solved direction in the frame that the rule "After the counted input run, a version-4 point-direction record stores two nullable references" gives. Each edge group is a role-`0x0000000800000000` construction-operand group whose members are edge-recipe operands; DR-4209 also records a boundary group of another form. A 36-code-unit LP-UTF16 GUID and three zero bytes follow the last run and precede the generic scope reference table. That table starts with the distance owner and the angle owner and contains each edge group, each selection input, and the selection that the point-direction record names.

An absent auxiliary identity uses the same primary-candidate fallback as an auxiliary identity that has no historical candidate; the fallback remains subject to unique-candidate and exact-planar-carrier checks.
