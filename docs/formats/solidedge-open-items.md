# Solid Edge open items

### DR-1010. Active partition stream and framing

**Question.** How does the document select active partition indices and apply paired delta streams?

**Known.** Primary partitions use `PARASOLID/STREAM<n>.P_B`. Paired `.D_B` streams contain Parasolid delta transmit data.

**Need.** Establish the site-to-partition reference and the saved delta-state selector.

### DR-1011. Governing versions and length units

**Question.** Which outer version fields govern document streams, and which field declares document display units?

**Known.** The root contains `Versions`, `DocVersion2`, and `BuildVersions`. The embedded kernel token selects the Parasolid grammar. Kernel geometry uses metres, which the reader converts to CADIR millimetres.

**Need.** Establish the outer version record fields, version admission rules, and display-unit declaration.

### DR-1013. Intersection direction without a chart

**Question.** Which native rule fixes intersection-curve parameter direction when the chart supplies no usable direction?

**Known.** An intersection record references two support surfaces and a chart, and carries a sense byte. A chart carries base-parameter, scale, and point fields.

**Need.** Establish chart-null semantics, the effects of support order and support sense, and the native parameter gauge.

### DR-1053. Swept surface with a stated scale

**Question.** What does a stated `scale` of a swept surface (type 67) do to the sweep parameter?

**Known.** A swept surface stores a `section` curve, a unit `sweep` direction, and `scale`. With a null `scale` the sweep parameter is the distance along the direction.

**Need.** A part whose swept face stores a non-null `scale`, with its edge or pcurve parameters along the sweep.

### DR-1015. Feature suppression, rollback and folders

**Question.** Which fields store a feature's suppressed state, the feature-tree rollback position, and the features a folder holds?

**Known.** The feature navigator object lists the features in order (§4.1). A folder is a `CLSID_JMFeatureGroup` entry of the navigator list. In documents without suppressed features and without a rollback, the navigator flag word is `0x08000003` or `0x08800013`.

**Need.** A document saved with one feature suppressed, one saved with the rollback position moved, and a no-edit resave of each.

### DR-1097. Body role values and the position of body records

**Question.** Which role numbers other than 86 and 96 occur, which role number does a design sheet body or a design wire body carry, which field locates the first body record in a `CLSID_JMPartOwner` object, and what do the other bits of the flag word of a body entry state?

**Known.** The role numbers 86 and 96 are stated in §12.1. Body records and body entries are stated in §12.2 and §12.3. The position of the first body record differs between objects of different content.

**Need.** A part with a design sheet body and a part with a design wire body, and parts with a body in each state that changes bits of the flag word other than `0x0800`.

**Note.** A design sheet body and a design wire body cannot be created through the producer's automation interface: converting an open construction surface to a design body produces no model.

### DR-1021. Thin wall faces after the first

**Question.** Where does a thin wall with several open faces store the faces after the first?

**Known.** A thin wall stores a proxy of 881 bytes 152 bytes after the end of its function name, whatever number of faces the thin wall opens.

**Need.** A thin wall whose volume shows two open faces, saved from the Solid Edge user interface.

**Note.** The automation interface opens only the first face of a face array, so it cannot build the document.

### DR-1022. Tapped hole thread data

**Question.** At which offset does a tapped hole's `CLSID_JMHolePropData` object store its thread diameters and designation?

**Known.** A tapped hole's property data holds two `f64` diameters in millimetres, then a `u32` character count and the UTF-16LE thread designation. The block's offset varies with the object length. A tapped M6 hole with a 12.7 mm by 12.7 mm counterbore stores a tap drill diameter of 5 mm, and its solid removes about 200 mm³ more than a 5 mm bore with that counterbore.

**Need.** Tapped holes of two thread sizes, with and without a counterbore.

### DR-1025. Round set kinds

**Question.** What do the blend shape and the setback of a round set store?

**Known.** Set kind `1` is a constant radius and set kind `2` is a variable radius (§7.3). A corner round with unequal radii holds one set of kind `1` for each edge.

**Need.** A round with a conic or G2 blend shape and a round with a setback, each with a copy that differs in one value, saved from the Solid Edge user interface.

### DR-1023. Swept, lofted and thin-wall operands

**Question.** Where do swept, lofted and thin-wall features store their paths, sections, thicknesses and open faces?

**Known.** Swept and lofted features store their first profile at the §5.3 position. Extruded, revolved, hole, round, chamfer, pattern and mirror features store their parameters as §6 to §8 state.

**Need.** Documents of each of these feature kinds that differ in one parameter.

### DR-1024. Circular pattern sense and mirrors of several seeds

**Question.** Which sense does a circular pattern turn about its axis, and where does a mirror of more than one seed store its plane?

**Known.** Every read circular pattern fills a full turn. Every read mirror has one seed and stores its plane at object offset 329 (§8.2).

**Need.** A circular pattern of three instances 30 degrees apart, and a mirror of two features.

### DR-1098. Relation pick objects

**Question.** Which fields identify cylinder face and edge selections, and which fields link a plane pick to persistent topology?

**Known.** A plane pick has marker `0x4B02280C` at offset 8, byte `14` at offset 22, a local point of three `f64` values at offset 23 in metres, and a local outward unit normal at offset 47. Occurrence placement preserves these fields. A `CLSID_JRelationElemList` lists the picks and companion `CLSID_JMembassy` objects. A companion holds a 16-byte identifier that also occurs in the referenced document cluster.

**Need.** Cylinder face and circular edge selection pairs that change one operand at a time, with independent repeats and occurrence translation and rotation controls. Compare the picks and companion objects with the referenced document topology.

**Note.** The construction API rejected the boss extrusion with a type mismatch. Later retries failed at the shared part save. Cylinder and edge relations were not saved.

### DR-1099. Axial normal sense and driven dimensions

**Question.** Which field states axial normal sense, and which dimension field states driving or driven status?

**Known.** The axial flags include `0x80003000`. Bit `0x8` locks rotation. Placement relation state `0x80000200` states suppression. Planar flag bit `0x4` states a free offset. Angular operand direction bytes are `2` and `3` for original and reversed directions.

**Need.** Save a dimension with each constraint state, reopen it, and read its constraint state. Save axial relations with opposed and aligned axes and read the solved axes. Compare the dimension and operand records.

### DR-1065. Further relation layouts and controls

**Question.** Which non-state fields control rigid sets, coordinate-system alignment and centre planes, which layouts store cam and path relations, and which fields select gear modes and point relation states?

**Known.** A point connect relation has class `CLSID_JAsmPointConstraint`, length 62, operand groups at offsets 8 and 17, and flags at offset 30. Each group holds a `u32` occurrence identifier, a `u32` pick identifier and a selector byte. A change of only the first key point from start to end changes only the selector byte at offset 16. A range limit on a point relation changes byte 33, the high byte of the flags, in the relation object. With the range on, one `CLSID_JDim` object grows from 466 to 486 bytes and bytes 105, 412, 414 and 426 through 434 of its first 466 bytes change. A change of only one range limit changes bytes 426 through 432 of the 486-byte `CLSID_JDim` object and no byte of the relation object. Two saves with identical inputs and a range limit differ in byte 57 of the relation object and in no `CLSID_JDim` byte. The decoder reads a nonzero byte 33 as a range limit with a loss note. A gear relation has class `CLSID_JAsmGearConstraint`, length 41, occurrence identifiers at offsets 8 and 12, pick identifiers at 16 and 20, ratio value references at 24 and 28, `u32` `1` at 32, flags at 36 and a mode byte at 40. Each ratio reference names a `CLSID_JDoubleValue` with a dimensionless `f64` at offset 8. For each of the three gear modes, a change of only the sense changes only byte 36, and a change of only one ratio changes only bytes of the `f64` of one ratio value object. The three modes store three different values at byte 40. Rigid sets use `CLSID_SEAssemblyRigidSetConstraint`, length 28; coordinate-system alignment uses `CLSID_JAsmCoordinateSystemConstraint`, length 180; centre planes use `CLSID_SECenterPlaneConstraint`, length 52. An axial relation stores its parallel-axis offset as an `f64` in metres at offset 40. Rigid sets have two occurrence references at offsets 20 and 24. Coordinate-system records have three groups at offsets 8, 60 and 124; each holds two occurrence references followed by two pick identifiers. Centre-plane records have four occurrence references at offsets 8 through 20 and four pick identifiers at offsets 24 through 36. The association between pick slots and reference slots is read in stored order with a loss note. Two saves with identical inputs differ in coordinate-system bytes 36 through 39 in one pair and in no relation byte in the other pairs. A change of only the suppression state changes bytes 0, 1 and 3 of the `u32` at offset 8 of a rigid set and of the `u32` at offset 24 of a coordinate-system record, and no other byte of either record. These are the bytes in which the §9.7 relation state values differ; the decoder reads both words as relation states. A replacement of one coordinate-system pick with a coincident coordinate system changes no byte of the relation record; for each of two replaced picks it changes three `CLSID_JMembassy` objects at the same offsets. Centre-plane suppression changes only bytes 40, 41 and 43 of the relation record; its state word starts at offset 40. Saves with the relation active store `1` in this word, and saves with the relation suppressed store `0x80000200`; these are the §9.7 relation state values.

**Need.** The stored values of the gear mode byte for each mode, the flag bit of the gear sense, and the ratio reference slot whose value object changes. The stored state values of rigid sets and coordinate-system relations. For rigid sets and coordinate-system relations, paired saves with one changed non-state control and unchanged operands. For centre planes, repeat each placement-order and target-order change with assembly-plane targets and with a second independent face pair; compare the relation and linked pick and occurrence records. Repeat the face-to-assembly-plane target change with a second independent pair. Change one pick at a time to establish the association between reference slots and pick slots; name the pick identifiers of the `CLSID_JMembassy` objects that a pick replacement changes. The bit of byte 33 that a range limit sets and its value without a range. The field that links a point relation to its `CLSID_JDim` object. The layout of the 486-byte `CLSID_JDim` form: the value `p` of §7.1, whether bytes 426 through 433 are one `f64` limit, and the place of the other limit. A point connect pair with a changed lower limit and a pair that changes the key point of the second operand. Valid cam and path relations with a changed operand.

**Note.** The automation interface rejects the cam and path operand combinations used for these controls. It accepts rotary/linear and linear/linear gear relations on straight edges. A coordinate-origin point target saves with missing geometry; plane and axis targets solve. The interface has no separate fixed, parallel, perpendicular or distance creation methods.

### DR-1198. Older references collection layout

**Question.** How does the older `References Collection Object` store occurrence identifiers?

**Known.** Older type tables name the classes `JAsmReference` and `JSite`; newer type tables name them `CLSID_JAsmReference` and `CLSID_JSite`. Four older assembly documents contain four references collections, 17 reference objects and 12 site objects, with root `JSite<N>` storages and an `Attach` stream. At the current collection identifier offset, three of 17 identifiers resolve to reference objects. No single identifier offset from 0 through 16 resolves all identifiers. In eight newer assembly documents, every listed identifier resolves at the current offset, and all 158 reference site fields name site-class objects.

**Need.** Save an assembly with two occurrences, then add one occurrence while keeping the first two unchanged. Compare the references collection bytes, type table and object table to establish the count, identifier framing and order.

### DR-1247. Drawing active sheet and property blocks

**Question.** Does the later collection reference select the active sheet?
What fields do the opaque sheet property blocks store, and what frames the
five-byte collection list?

**Known.** The sheet reference run ends at a zero word; empty slots use
`0xffffffff`. Its following selector gives a 20-byte or 110-byte prefix
through the start of the dimensions. The byte 48 bytes after the dimensions
selects a name count 57 or 75 bytes after the dimensions. The longer form
adds 18 bytes before the count. A same-length rename changes only text;
a longer rename moves the suffix by twice the code-unit count change.
The collection has counted background and view-section lists, then five-byte
sheet entries whose fifth byte is zero. The working-sheet group stores tab
order. In the three-working-sheet form, the collection reference at offset
173 and the view-set reference at offset 8 change together from the third
working sheet to the first when tab order changes. Active selection has not
been isolated. The five-byte list starts at 43 with no view sections, 47
with one, and 56 with three and three working sheets.

**Need.** Keep three working sheets and their tab order fixed. Save once
with each sheet active. Compare all changed bytes and resolve candidate
references to sheet rank and tab position. Compare the collection header
across view-section counts. Change each sheet property separately to assign
the opaque prefix and name-extension fields.

### DR-1252. Drawing view frame and document reference

**Question.** Which fields store view scale, sheet position, direction,
x direction, projection angle, derivation and model reference?

**Known.** `CLSID_JDrawingView3d` bodies have lengths 623, 619, 595 and
593 bytes. The unshifted form stores sheet position and scale. Later numeric fields
can differ from these values. The scale values are 1, 0.5 and 0.2. The sheet x displacement is
0.05 metres. Nine consecutive doubles starting at body offset
50 form an identity matrix, including in projected and isometric views.
The 595-byte form has identity diagonal values at offsets 66, 98 and 130;
the 593-byte form has them at 64, 96 and 128. A scale of 2 occurs at offset
160 in the 593-byte form. `CLSID_ViewDefinitionRelation` and
`CLSID_ViewTable` are companion classes. Their counts need not equal the
view count. Local object-reference candidates do not establish the document
link. GUID matches to reference streams have count zero.
`CLSID_ViewDefinitionRelation` has a 16-byte body. `CLSID_ViewTable`
has body lengths 442, 690 and 960. The projection-angle pair has four
relation records and four table records; the relation bodies stay equal
while table bytes change. These changes do not select a projection-angle
flag or a model-axis frame. Cross-cluster candidates do not establish a
unique view-to-model relation. The prefix contains two byte-counted UTF-16LE strings: the label and
scale text. The unshifted label byte count is zero. The numeric base is
42 plus both byte counts. Identity diagonal values at relative offsets
0, 32 and 64 confirm the numeric reading; sheet position is at 72 and 80,
and scale is at 96. Kind pairs 5/7 and 4/6 select detail and section
derivations. Parent references, detail circles and section planes remain
unresolved. Direction and model reference remain unresolved.
The initial sheet reference list settles view ownership: 12 of 12 views
have exactly one owner, with zero views named by two sheet lists.
Per-sheet view counts are 1 + 1 and 3 + 3 for two-sheet groups, and
1 and 3 for one-sheet groups.

**Need.** Save a front view with explicit model axes, add top, right and isometric views, then switch
only the projection angle. Read numeric fields in all object classes,
partitioned by object. Compare the occurrence and view-table frames with the
view frames. Resolve view references across clusters with explicit ambiguity
counts. Compare all object classes for the projection-angle change. Save an
oblique view with known model axes if all candidate matrices remain identity.

### DR-1254. Dimension display and attachment

**Question.** Which fields select the angular display sector, aligned direction, display override, owning view, text position and graphic members?

**Known.** `CLSID_JDim` stores a type selector, a counted reference region and a measured f64. Linear and angular records have a secondary f64 at numeric base plus 89; radial records have one at base plus 65. Diameter secondary values store radius. Sheet reference lists can name dimension objects. The measured angle can differ from the displayed supplementary angle. Aligned display text can round the measured distance. The decoder retains measured quantities and secondary source values.

**Need.** Save paired drawings that change only the angular sector, aligned direction or display override. Compare the dimension selector, reference region and secondary value. For view ownership, keep two views on one sheet and move one dimension between them. Read the dimension references and the sheet and view member lists across all clusters; resolve each reference with its cluster scope and target class. For text position, keep the dimension and geometry fixed and move only the text along each sheet axis by a known distance. Repeat with only the owning view position changed, then with only its scale changed. Compare both candidate coordinate pairs against the decoded view position and scale. For graphic members, change only one picked line, arc or circle. Read each counted entry and its target class across all clusters, then compare the target with the selected graphic member. Retain the reference scope and entry boundaries in each read.

### DR-1255. Stored drawing curve bodies and view membership

**Question.** Which object body fields store view curves, and which references
select each curve's owning view and coordinate frame?

**Known.** The drawing view stores a sheet position and dimensionless scale.
Sheet member lists can name line objects. A curve in the drawing IR requires
view-local coordinates before view scale and rotation. A sheet member reference
alone does not assign that curve to a view.

The endpoint-pair coverage counts are below. Each count requires both
endpoint pairs in one object, in disjoint byte spans. The raw test uses DXF
coordinates directly. Each translated test subtracts one decoded view position.
The divided and multiplied tests then divide or multiply by that view's scale.
Counts are distinct entities within each frame; counts across views can overlap.

| Drawing | DXF block LINE count | Raw block matches | Translated matches per candidate view | Divided matches per candidate view | Multiplied matches per candidate view | Raw sheet matches / sheet LINE count |
| --- | ---: | ---: | --- | --- | --- | --- |
| 1 | 155 | 0 | 40, 12, 12, 10, 10, 20, 20, 2, 1 | 40, 12, 12, 10, 10, 20, 20, 2, 1 | 40, 12, 12, 10, 10, 20, 20, 2, 1 | 0 / 0 |
| 2 | 615 | 0 | 485 | 485 | 485 | 0 / 0 |
| 3 | 1056 | 4 | 216, 396 | 216, 396 | 216, 396 | 27 / 27 |

Translated block matches occur in `CLSID_ViewTable` bodies. Their endpoint
pairs occupy variable byte positions. A fixed start/end offset pair matches
at most one entity per candidate frame in each of the first two drawings and
three in the third. The sheet matches use consecutive endpoint pairs in
`Line Object` bodies. The third drawing also has endpoint-pair candidates in
`CLSID_JDim` bodies. These matches do not define a repeated line record grammar.

Candidate ownership routes include a direct view reference to `CLSID_ViewTable`
and a route through another `CLSID_ViewTable`. Byte-scanned references require
record-boundary validation. The ownership output omits 12796 rows at its output
cap. The failure output omits 7262 rows. All 23258 retained failure rows are
`owner-fan-in-cap` notices; no other failure kind occurs in the retained rows.
Coverage output omits no rows. Equal counts for the three transformed frames
leave the scale operation unresolved. Raw block-local coordinates do not explain
most lines. The stored frame and the mapping to the sheet remain unresolved.

The position-only and scale-only controls retain identical `CLSID_ViewTable`
bodies. The retained complete-component matches select that class and the
view-metre frame. These counts support a local metric carrier. They do not
establish curve entry boundaries, kinds or ownership. The complete-component
test accepts one occurrence for more than one component and accepts overlapping
spans. Its count is a candidate count, not a decoded curve count.

The control probe retains 11077 match rows and omits 283411 match rows at its
output cap. All 160 retained complete-component rows name `CLSID_ViewTable`.
The reference table has zero result rows and omits zero rows. The failure table
contains 635 double-scan-cap notices. The work budget is shared across elements
and views. A zero candidate count can therefore result from an incomplete scan.
Two candidate objects can contain equal component values without containing
two distinct curve records. Neither count establishes the projected-edge
mapping. The circle and later-view match locators are absent from the retained
complete-component rows.

**Need.** Repeat the control read with aggregate output reserved for complete
records and ownership. Give each element an independent bounded scan; report
examined and skipped bytes by object and frame. Require distinct, disjoint
coordinate spans and retain ordered endpoint pairs. Read the table entry
count, entry boundaries, kind fields and edge references. Compare the same
entry across the position-only and scale-only controls. Retain the circle
centre and radius locators. Resolve direct view references and table references
at parsed field boundaries, including references outside counted member lists.
Use the second view to distinguish repeated coordinates from shared model
edges. Confirm that the complete scan accounts for every projected element.
Then change one arc, polyline and spline at a time to determine their entry
kinds and fields.
