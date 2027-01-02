# Solid Edge open items

### DR-1010. Active partition stream and framing

**Question.** How does the document select active partition indices and apply paired delta streams?

**Known.** Primary partitions use `PARASOLID/STREAM<n>.P_B`. Paired `.D_B` streams contain Parasolid delta transmit data. For a complete base-13006 paired delta stream, the decoder checks that all `PMARK` entries form one rooted ordered tree via `preceding`, `first_following`, `next_sibling`, and `prev_sibling`, that the main line from `current_pmark` to the initial mark has complete backward deltas and an empty initial delta, and that `current_pmark` has `delta_is_forward = 0` with null `first_following`, `next_sibling`, and `prev_sibling`; when all hold, it omits `partition.primary-state-assumed`. When a stream uses an unestablished base, is absent or unreadable, or carries a following or sibling branch at `current_pmark` (such as a forward delta child attached after the current mark), it retains `partition.primary-state-assumed`.

**Need.** Establish the site-to-partition reference and the saved delta-state selector.

### DR-1011. Governing versions

**Question.** Which outer version fields govern document streams?

**Known.** The root contains `Versions`, `DocVersion2`, and `BuildVersions`. The decoder does not read those streams; only the embedded kernel token selects the Parasolid grammar.

**Need.** Save a part after a change to the document version setting. Compare the outer version record fields and the document stream forms to establish version admission rules.

### DR-1013. Intersection direction without a chart

**Question.** Which native rule fixes intersection-curve parameter direction when the chart supplies no usable direction?

**Known.** An intersection record references two support surfaces and a chart, and carries a sense byte. A chart carries base-parameter, scale, and point fields.

**Need.** Establish chart-null semantics, the effects of support order and support sense, and the native parameter gauge.

### DR-1053. Swept surface with a stated scale

**Question.** What does a stated `scale` of a swept surface (type 67) do to the sweep parameter?

**Known.** A swept surface stores a `section` curve, a unit `sweep` direction, and `scale`. With a null `scale` the sweep parameter is the distance along the direction. Under [`parasolid.md`](parasolid.md) §6.1 and open item "SWEPT_SURF scale samples" in [`parasolid-open-items.md`](parasolid-open-items.md), a finite `scale` is the least curvature radius of the section and does not scale the sweep. The Solid Edge decoder does not compare the two values, and charges `surface.swept-scale-assumed`.

**Need.** A Solid Edge part whose swept face stores a non-null `scale`, with its edge or pcurve parameters along the sweep.

**Note.** A sweep whose section scales along a straight path, by the sweep scale option or by a straight or arc guide curve, stores its side faces as planes or B-surfaces, and a section that becomes non-circular under a body scale gives swept surfaces with a null `scale`.

### DR-1017. Group feature kind and feature operands

**Question.** Which field separates a mirror copy from a pattern in a `CLSID_JMGroup` feature, where do functions outside §5.3 and `CLSID_JMGroup` features store their profiles, and where do swept, lofted, hole, round, chamfer and thin-wall features store their operands?

**Known.** A `CLSID_JMGroup` object has a different layout from a `CLSID_JMPart` object after its frame. A `CLSID_JMPart` object stores its function name at the position in §4.2. The profile positions for the nine functions in §5.3 are settled. Extruded and revolved features store their parameters in the slots of §6.1. Swept and lofted features store their first profile at the §5.3 position. The profile object stores its own frame and a plane identifier. The plane class and equality of its origin, `A` and `B` with the profile frame are unverified. A navigator profile can use the frame and profile-2d list of §5.1 directly. The decoder assumes standalone sketch ownership. Fields after the stated profile prefix remain opaque. Section 6.6 states the name-relative reference slots of a part copy. The decoder assumes a linked stored body and x, y and z scale factors, with `feature.part-copy-assumed`. It keeps readable numeric slots as native options and states a readable site link as an external product definition. Equal positive scale factors also state uniform scale. Source picks, associativity and link state remain unread; the mirror slot states identity or reflection when scale order has no effect (§6.6); `feature.part-copy-unread` names them and the feature is unstated. Section 6.6 resolves an unchanged saved body from its part-copy record, and retains a changed final body in `result_body`. When the records state no unchanged body, it resolves the result when the copy is the only feature that can change body state and the document has one design body. The body before a later feature changed it remains unread. A first source slot of another class keeps the operation native. An unread document path or placement is absent from the link. A unique part-copy record that lists a later Boolean feature or hole states its native input target under `feature.boolean-target-assumed`; multi-body targeting remains an assumption.

**Need.** Save a fast mirror with only the seed changed, then with only the plane changed. Compare group slots 106 and 337 and the function slot at name end + 68. Confirm that these operands state one mirror of the seed. Save a base part with one standalone profile. Save separate copies with only the profile geometry changed, only its plane changed, and only its visibility changed. Save another copy that consumes that profile in an extrusion. Compare the navigator entries and profile references to establish ownership and state. Save mirror and pattern documents with one parameter changed. Save features with functions outside §5.3 with only the profile changed. Save documents of each other feature kind that differ in one parameter. Compare the feature operands. Save a profile on a moved or rotated plane and compare the profile frame with the referenced plane record. For a part copy, establish the source selection, placement, mirror controls, link state and result-body association: start with one asymmetric source body and a destination with one linked part copy at its default placement. Save the source and destination, then save the unchanged destination again. Make each variant from the first destination, with exactly one change: translate along one axis; rotate about one axis; change uniform scale; enable each mirror control separately; disable the source link; replace the source with a second document; select a different source body. Export the destination result for each variant. Also edit one source parameter and rebuild the linked destination. Compare the feature, referenced objects, document-link streams and result-body association. Use the unchanged second save to exclude save noise.

A protrusion or cutout of extent kind `72` names a `CLSID_JMKeyPointExtent` object
at name-end + 184. The object names a vertex topology proxy at offset 200
and a reference plane at offset 228; its finite depth is at offset 280 and
its direction is at offset 288. The decoder reads the vertex position and
keeps a point limit with a native proxy pick (§6.2). Need the persistent
reference from that proxy to the upstream vertex under parameter edits
and feature suppression, and the role of the plane reference.
An external limiting object stores a point and three counted texts (§6.2).
The decoder keeps the point with `feature.external-vertex-assumed`.
The persistent reference to the source vertex and its update rule remain open.
Save a linked limit, change the source vertex, then suppress its owner.
Compare the link objects and rebuilt limits to establish the vertex selector
and update rule.
Extent kind `15` uses a start reference plane at +268 and an end reference
plane at +296, or zero at +296 and an end-face topology proxy at +240.
The side slot holds `1` or `2`, or names no object. The end reference plane
can be tilted. The decoder charges `feature.limit-planes-assumed` (§6.2) where
the final body does not confirm both planes (directly or via a later draft
whose cached planar witness matches the limit plane and whose resulting face
passes through the hinge line at the draft angle). A later feature can remove
or modify the face that lay on a limit plane.
The meaning of the side for two planes that cross inside the profile is open;
the decoder keeps the stored order with `feature.limit-order-assumed`. The
result for two planes that cross in the region of an open profile, but not on
its curves, is also open; the decoder keeps the order of the curves with the
same loss (§6.2). Save a cutout with one open line and a tilted end plane that
crosses the start plane inside the body, on the removed side, and compare the
walls. Save one
extent between crossing planes with side `1` and with side `2`, and compare the
walls. The part of a picked body that ends the extent is open; the decoder
charges `feature.limit-body-assumed`. Save an extent that ends at a
construction surface which the profile sweep meets twice, with both sides.
The body record of §12.3 names the feature that created a picked body; the
decoder does not state it on the pick.
Need the persistent reference from the end-face proxy to its upstream face
under parameter edits and feature suppression.
Hole extent kind `14` uses the §6.2 next-face reading with
`feature.hole-extent-assumed` where the final body does not confirm it (§7.2).
Other unlisted kinds require their limiting
operands. To locate them, save a base part with one finite hole and copies
that change only its extent to next face, between two faces, and to a key
point. Repeat for one protrusion and one cutout. For each limiting selection,
save one further copy that changes only the selected face or point. Supply
STEP exports and verify the selections after reopen. Keep all other feature
parameters fixed.

### DR-1097. Body role values and the position of body records

**Question.** Which role number does a design sheet body or a design wire body carry, what does bit `0x0040` of the flag word of a body entry state, what does the entry ordinal of §12.2 count, what is the layout of a body record whose marker is outside §12.3, what does the second number in a part-copy creator text mean, does the feature list of a body record name the target bodies of a hole, protrusion or revolved cutout in a part with two design bodies, what does that list state after bodies merge, what do the two words of value 1 in an older design body record state, and does an older owner state the number of its body records?

**Known.** Role numbers 86 and 96 designate design and construction bodies; a sheet-metal body and a design body added after the first carry 86. §12.3 states the field that locates the first body record and the record layout, including the variable tail. Flag bit `0x0800` tracks display state; bit `0x00100000` is clear when all features of the body are suppressed. The entry ordinal of a part with one body changes across feature edits, suppression, and rollback. A design body that a part copy made can state its creator by text (§12.3). In a part with one design body, the record lists its Boolean features. With two design bodies, the lists name each extruded cutout that changes the body, for open and closed profiles and with or without explicit body picks (§12.2). The single-profile cutout target slot is settled (§6.1). The decoder assumes the shifted slot for several profiles, selected unchanged bodies, and the list meaning for other Boolean kinds and holes, with `feature.boolean-target-assumed`. §12.3 states the older record form. An older owner without body records states no features of its body; the decoder then assumes that each protrusion and pattern joined the one design body (§12.2).

**Need.** An older part with two separate protrusions that a third protrusion joins, saved after each of the three steps, once as a part and once as a sheet-metal part. A part with a design sheet body and a part with a design wire body, a part whose body entry sets bit `0x0040` with a stated cause, and a part with a converted construction body together with the same part before the conversion. Start from a metric part template with one 100 mm x 100 mm x 20 mm extruded protrusion. Use Add Body and make a second 100 mm x 100 mm x 20 mm protrusion 50 mm from the first. Save one copy for each of these changes: a 10 mm hole in the second body; a protrusion that joins the second body; a revolved cutout in the second body; a cutout with two profiles that selects the second body; a cutout that selects both bodies but meets only the first; a cutout followed by a union of the bodies. Save a further copy of the first state with a pattern of a protrusion whose instances do not touch the seed. Export STEP of each copy. Compare the body records, their feature lists and the cutout and hole objects.

**Note.** A design sheet body and a design wire body cannot be created through the producer's automation interface: converting an open construction surface to a design body produces no model.

### DR-1259. Navigator final state word

**Question.** How does the final word encode saved feature state, and what do
the optional 8-byte, 12-byte and 32-byte tails store?

**Known.** The final word follows the counted navigator entry pairs. The proposed reading uses a baseline of non-folder item count plus one, adds following items for suppression, subtracts recompute failures, and retains increments after unsuppression. Its relation to rollback and repeated saves needs confirmation. An 8-byte tail stores two equal non-zero `CLSID_JProfileSet` object identifiers; a 12-byte tail appends one further `u32` word after that pair.

**Need.** Establish the fields of the optional tails with controlled saves.
Save a document with one feature suppressed, move the rollback position, then save each without an edit. Compare the final words before and after unsuppression, repeated suppression, SaveAs and save in place.

### DR-1258. Type declaration relation word

**Question.** Which class relationship does the finite declaration relation word select?

**Known.** The declaration has a sequential index, marker `1`, and a relation word (`u16` at offset 22) that is `0xFFFF` or finite. Both forms have the same name and trailing-text boundaries. Compact links retain their declaration-index reading, and the class rule (§3.3) does not use the relation word. The decoder reads declarations with a finite relation word and charges `feature.type-relation-unread`. Older-release documents can store finite relation words on some declarations. In assembly documents the word is `0x000E` on the `JAsmRefPlane` and `ReferencePlaneObject` declarations once the document holds a user reference plane (including an assembly without a layout or mirror), and `0xFFFF` before; a second plane, a distance change, another template, or an added face style leaves it unchanged. Its value there equals the index of the `Style Manager` declaration. That declaration has the same index in documents from every assembly and weldment template of one release, so the saves do not separate a declaration index from a fixed code.

**Need.** A document from another release whose `Style Manager` declaration has another index, with and without a user reference plane. Compare the relation word with that index. Save an assembly with a user reference plane, delete that plane, and save again; compare both declaration words and compact records with a fresh base-plane assembly. Add a plane by a second construction method and compare the same fields.

### DR-1261. Topology proxy creating feature

**Question.** Does the `CLSID_JMPart` feature identifier in a topology proxy name the feature that created the selected edge?

**Known.** The geometry records of straight-edge, spline-edge, planar-face, vertex and circular-edge proxies are in §7.6. The 13 bytes after the knots of a spline edge, and its rational form, are not read. A 559-byte proxy selects one straight edge. It holds `16`, `0x80000000` and the identifier of a `CLSID_JMPart` feature at object offset 360. Where that feature is the only feature before the selecting feature, whether it is the feature that created the edge is not established. A byte at object offset 70 differs between edges of one feature. An 827-byte proxy selects the reference face of a chamfer.

**Need.** A chamfer on an edge that a cut created.

### DR-1025. Round set kinds

**Question.** What do the blend shape and the setback of a round set store?

**Known.** Set kind `1` is a constant radius and set kind `2` is a variable radius (§7.3). A corner round with unequal radii holds one set of kind `1` for each edge.

The short dimension forms in §7.1 supply constant radii and finite
extrusion depths. A radius slot can name a `Double Value Object`. The decoder
reads its value as the radius with `feature.round-radius-assumed` (§7.3).

**Need.** A round with a conic or G2 blend shape and a round with a setback, each with a copy that differs in one value, saved from the Solid Edge user interface. A round whose radius slot names a `Double Value Object`, with a copy that differs in the radius only.

### DR-5238. Edges that a round continues along

**Question.** Along which tangent edges does a round continue?

**Known.** The table of §7.3 agrees with rounds next to one arc or one spline edge. A round of the middle one of three tangent arcs changes all three arcs and the straight edges next to them. In a run of a straight edge, three arcs of the radii `r`, `3r` and `r` and a straight edge, a round of the first arc also changes the first straight edge and the second arc, but not the third arc. The face of the round on the second arc does not leave the body there. The proxies of a straight edge and of an arc store the carrier and the ends of the edge. No read field states the side of the body.

**Need.** Save the round of the first arc with other ratios of the radii and with other round radii, and compare where it ends.

### DR-1281. Side value 6

**Question.** How does the side value `6` differ from the side value `3`?

**Known.** Both values extend a feature to both sides of the profile plane (§6.2). Cutouts of kind `14` and `16` store value `6`. A finite hole with a plain head and side `3` uses its depth on each side (§7.2).

**Need.** One cutout through all material to both sides, saved with each of the side options that the Solid Edge user interface gives.

### DR-1027. Tapped hole with counterbore

**Question.** What does a hole of type `3` that has a counterbore remove, and which field stores the thread depth method?

**Known.** A hole of type `3` stores the counterbore dimensions and numeric thread depth at the §7.2 offsets. A selected thread with a counterbore removes more material than the tap drill bore with that counterbore. The hole-property object can remain byte-identical when the requested thread depth method changes. The property object has no changed `u32` that directly stores the requested method. A persisted method that distinguishes identical property objects must reside outside that object, in the feature record, a referenced object, or another stream. Its location and encoding remain unresolved.

**Need.** Reopen a selected-thread hole with a counterbore and a copy with another counterbore depth. Compare their removed volumes with the bore, counterbore and drill-tip dimensions held fixed except for the counterbore depth. For the method, save copies of one document with two distinct methods selected in the user interface and the same numeric thread depth. Verify both methods after reopen. Compare the hole function record, its referenced objects and the other changed streams when the property objects match. Use a second independent pair to confirm the field.

**Note.** The automation method selector uses a shared feature-property enum. Successful setters and save events alone do not establish that a method survives reopen.

### DR-1028. Lofted feature operands

**Question.** Where does a lofted feature store its centreline and its ruled option, and which operand list of the older form (§5.3) holds the guide curves?

**Known.** A lofted feature stores its sections, guide curves and closed option at the §5.3 positions. The slot 112 + 20·`n` bytes after the end of the function name names a `Double Value Object` of value `1`, and the slots 168 + 20·`n` and 196 + 20·`n` name no object, in an open loft, a closed loft and a guided loft. In the older form without a guide list, the operands hold two empty lists. The decoder reads each operand list whose entries are all profiles as guide curves with `feature.loft-guides-assumed`.

**Need.** An older loft without a guide curve and a copy with one guide curve. A loft with a centreline, and a ruled loft, each with a copy that changes the option.

**Note.** The Solid Edge automation interface has no argument or member for a ruled loft or a centreline, so a copy cannot be saved from it.

### DR-1098. Relation pick objects

**Question.** Which fields identify cylinder face and circular edge selections, and which fields link a plane pick to persistent topology?

**Known.** A plane pick has `u16` marker `0x280C` at offset 8 (bytes 10 and 11 vary per pick), byte `14` at offset 22, a local point of three `f64` values at offset 23 in metres, and a local outward unit normal at offset 47. An axis pick has the same `u16` marker `0x280C` at offset 8, byte `3` or `23` at offset 22, a local point at offset 23 in metres, and a local unit direction at offset 47. Occurrence placement preserves these fields. A `CLSID_JRelationElemList` lists the picks and companion `CLSID_JMembassy` objects. A companion holds a 16-byte identifier that also occurs in the referenced document cluster. A 52-byte planar relation can select an assembly straight line with a zero occurrence reference and a `CLSID_JMTopologyProxy` pick. The proxy geometry class identifier locates its kind `3` line record. The start point, unit direction and length use the assembly frame and metre units.

**Need.** Cylinder face and circular edge selection pairs that change one operand at a time, with independent repeats and occurrence translation and rotation controls. Compare the picks and companion objects with the referenced document topology.

**Note.** The construction API rejected the boss extrusion with a type mismatch. Later retries failed at the shared part save. Cylinder and edge relations were not saved.

### DR-5862. Assembly reference-plane control bits and plane-on-line offset sign

**Question.** What do the differing bits of the `JAsmRefPlane` control word
select? Which normal and operand order set the sign of a plane-on-line offset?

**Known.** A `JAsmRefPlane` stores a `u32` control word at offset 8 with values
`0x4101`, `0x4001` and `0x4000`. A `u32` UTF-16LE code-unit count at offset 12
precedes the name. The name is followed by header `01 19 00 07 00 00 00 0E`,
a point in metres, a unit normal and an orthogonal unit X-axis. Each vector
has three `f64` components. Assumption: another control word with this complete
structure uses the same plane fields; the decoder charges
`assembly.ref-plane-word-assumed`. A 52-byte planar relation can pair a placed
plane with a zero-reference `CLSID_JMTopologyProxy` operand. The proxy line has
kind byte `3`, a start point, a unit direction, zero and a length in metres.
Its coordinates use the assembly frame. A fixed zero offset states that the
placed plane contains the line. The native relation retains a nonzero offset;
this form has no typed joint for it.

**Need.** Save a plane-to-reference-plane relation. Change only the reference
plane orientation, then its construction method, in separate saves. Compare
the control word and frame. Save a plane-on-line relation with a positive
offset and then a negative offset of the same magnitude. Reverse the plane
normal and exchange operand order in separate saves. Compare the relation
offset and flags with the placed plane and assembly line.

### DR-1099. Axial normal sense and driven dimensions

**Question.** Which field states axial normal sense?

**Known.** The axial flags include `0x80003000`. Bit `0x8` locks rotation. Placement relation state `0x80000200` states suppression. Planar flag bit `0x4` states a free offset. In the repeated-reference angular form, operand direction bytes are `2` and `3` for original and reversed directions. The placed directions of the two axis picks of a solved axial relation (§9.7) are aligned or opposed. In the 52-byte axial form, the `u32` at offset 36 holds `0x3000`, `0x80003000` or `0x80003008`. With bit `0x80000000` clear, the two axes can be parallel and not coincident. In the 56-byte axial form, the `u32` at offset 52 takes the values `0`, `1` and `3`. No flag bit of the relation gives the solved sense. No bit at one position in the axis picks with byte `3` or `23` at offset 22 gives it.

**Need.** Save one axial relation with aligned axes and again with opposed axes, with no other change, in the 52-byte and 64-byte forms. Compare the relation objects, the pick objects and the other objects that change.

### DR-5861. Angular third pick and control bytes

**Question.** What role does the third pick of the three-pick angular relation have, and what do its two control bytes select?

**Known.** The `CLSID_JAsmAngularConstraint` or `JAsmAngularConstraint` three-pick form is 50 or 54 bytes long. The first occurrence reference and pick are `u32` fields at offsets 8 and 12. A byte at offset 16 has value `2`, followed by a zero `u32` at offset 17. The second occurrence reference and pick are `u32` fields at offsets 21 and 25. A byte at offset 29 has value `0x12`. A third `u32` pick identifier is at offset 30. The `f64` angle at offset 34 is in radians. The `u32` state at offset 42 uses the placement-relation state codes. Flags are at offset 46. The 54-byte form appends a dimension identifier at offset 50. Assumption: the third pick supplies the reference about or against which the angle is measured. The decoder retains bytes 16 through 33 as native controls and adds `assembly.angular-third-pick-assumed`. The repeated-reference form instead stores each operand reference again at offsets 17 and 30 and uses direction bytes `2` and `3`; that form has priority when both structures fit.

**Need.** Save an angular relation with an explicit measurement reference. Change only that reference, then change only each operand direction and each measurement-side control in separate saves. Compare the three pick identifiers, the two control bytes, the flags and the angle. Repeat with a reversed reference direction and a suppressed relation.

### DR-1065. Further relation layouts and controls

**Question.** Which non-state fields control rigid sets, coordinate-system alignment and centre planes, which layouts store cam and path relations, and which fields select gear modes and point relation states?

**Known.** A point connect relation has class `CLSID_JAsmPointConstraint`, length 62, operand groups at offsets 8 and 17, the relation state at offset 26, and flags at offset 30. A 34-byte form ends after the flags; its state word can also hold `0x80000002`, which is read as an unknown state with a loss note. Each group holds a `u32` occurrence identifier, a `u32` pick identifier and a selector byte. A change of only the first key point from start to end changes only the selector byte at offset 16. A range limit on a point relation changes byte 33, the high byte of the flags, in the relation object. With the range on, one `CLSID_JDim` object grows from 466 to 486 bytes and bytes 105, 412, 414 and 426 through 434 of its first 466 bytes change. A change of only one range limit changes bytes 426 through 432 of the 486-byte `CLSID_JDim` object and no byte of the relation object. Two saves with identical inputs and a range limit differ in byte 57 of the relation object and in no `CLSID_JDim` byte. The decoder reads a nonzero byte 33 as a range limit with a loss note. A gear relation has class `CLSID_JAsmGearConstraint`, length 41, occurrence identifiers at offsets 8 and 12, pick identifiers at 16 and 20, ratio value references at 24 and 28, `u32` `1` at 32, flags at 36 and a mode byte at 40. Each ratio reference names a `CLSID_JDoubleValue` with a dimensionless `f64` at offset 8. For each of the three gear modes, a change of only the sense changes only byte 36, and a change of only one ratio changes only bytes of the `f64` of one ratio value object. The three modes store three different values at byte 40. Rigid sets use `CLSID_SEAssemblyRigidSetConstraint`, length 28; coordinate-system alignment uses `CLSID_JAsmCoordinateSystemConstraint`, length 180; centre planes use `CLSID_SECenterPlaneConstraint`, length 52. An axial relation stores its parallel-axis offset as an `f64` in metres at offset 40. Rigid sets have two occurrence references at offsets 20 and 24. Coordinate-system records have three groups at offsets 8, 60 and 124; each holds two occurrence references followed by two pick identifiers. Centre-plane records have four occurrence references at offsets 8 through 20 and four pick identifiers at offsets 24 through 36. The association between pick slots and reference slots is read in stored order with a loss note. Two saves with identical inputs differ in coordinate-system bytes 36 through 39 in one pair and in no relation byte in the other pairs. A change of only the suppression state changes bytes 0, 1 and 3 of the `u32` at offset 8 of a rigid set and of the `u32` at offset 24 of a coordinate-system record, and no other byte of either record. These are the bytes in which the §9.7 relation state values differ; the decoder reads both words as relation states. A replacement of one coordinate-system pick with a coincident coordinate system changes no byte of the relation record; for each of two replaced picks it changes three `CLSID_JMembassy` objects at the same offsets. Centre-plane suppression changes only bytes 40, 41 and 43 of the relation record; its state word starts at offset 40. Saves with the relation active store `1` in this word, and saves with the relation suppressed store `0x80000200`; these are the §9.7 relation state values.

**Need.** The meaning of state `0x80000002` of a 34-byte point relation. The stored values of the gear mode byte for each mode, the flag bit of the gear sense, and the ratio reference slot whose value object changes. The stored state values of rigid sets and coordinate-system relations. For rigid sets and coordinate-system relations, paired saves with one changed non-state control and unchanged operands. For centre planes, repeat each placement-order and target-order change with assembly-plane targets and with a second independent face pair; compare the relation and linked pick and occurrence records. Repeat the face-to-assembly-plane target change with a second independent pair. Change one pick at a time to establish the association between reference slots and pick slots; name the pick identifiers of the `CLSID_JMembassy` objects that a pick replacement changes. The bit of byte 33 that a range limit sets and its value without a range. The field that links a point relation to its `CLSID_JDim` object. The layout of the 486-byte `CLSID_JDim` form: the value `p` of §7.1, whether bytes 426 through 433 are one `f64` limit, and the place of the other limit. A point connect pair with a changed lower limit and a pair that changes the key point of the second operand. Valid cam and path relations with a changed operand.

**Note.** The automation interface rejects the cam and path operand combinations used for these controls. It accepts rotary/linear and linear/linear gear relations on straight edges. A coordinate-origin point target saves with missing geometry; plane and axis targets solve. The interface has no separate fixed, parallel, perpendicular or distance creation methods.

### DR-1280. Old collection entry controls

**Question.** What do the old collection control and entry controls select? Are
they the name counts of a references collection?

**Known.** Collection form 1 stores a four-byte control after the count and
entries with an identifier and a control word. Entry controls take values 0 and 1.
Collection form 3 stores a byte bitmap and five-byte entries with a zero mark.
A references collection stores its entries with the same two form bytes. There,
the word before each identifier of form 1 is the byte count of a name, and the
byte after each identifier of form 3 is the count byte of a name. An empty name
gives the relation entries of both forms.

**Need.** Save an assembly with one relation enabled, then suppressed. Compare
the collection controls and the relation state.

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

### DR-1100. Associative assembly mirror seed and reversal

**Question.** Which objects store the seed selection and local reversal of an associative assembly mirror, and does an assembly mirror use the assembly copy definition?

**Known.** A mirrored occurrence stores a proper rotation and translation.
Its group names the result at offset 17 (§9.15). The assembly copy definition
stores excluded seed references before its seed-to-result entries (§9.16).
Each entry names an external reference. Its flags at offset 56 state rotated
or mirrored mode through bit `0x4`. Its point at offset 179 and unit normal at
203 state the part plane. Reflection in that plane, the seed placement and
reflection in the mirror plane give the stored result position and rotation.
Kinds `0`, `1` and `2` name the XY, YZ and XZ planes. Kinds `3` and `4` can
place the plane away from the part origin. Definitions with readable
`ReferencePlaneObject` and `JAsmRefPlane` planes are decoded. Linked seeds
keep their native identifiers and charge `assembly.copy-operands-pending`.

**Need.** Save an associative assembly mirror and change only the seed
selection, then only the reversal control. Compare the definition with an
assembly mirror copy. Save each part-plane control separately, including
kinds `3` and `4`, and compare the plane point, normal and kind. Save one
copy with only flag bit `0x2` changed and one with only bit `0x8` changed.
Save the definition suppressed, and save a plain copy without a mirror plane.
Save a result moved after the copy, and compare its stored placement with the
placement that the definition gives.

### DR-1034. Flange constants and options

**Question.** Which controls set the remaining flange constants, the zero dimension and the edge-proxy header extension?

**Known.** For a full-edge flange, the `Double Value Object` at offset 352 after the function name holds `57`. The objects at offsets 552, 580, 608, 636, 664 and 720 hold `175`, `0.00254`, `0`, `0.001`, `44` and `44`. The dimension side, relief-extension kind, corner-relief kind and option mask are defined in §15.3. The zero-valued `CLSID_JDim` after the relief fields and the selector for the 8-byte header extension of a 563-byte edge proxy remain unresolved.

**Need.** A flange with an active offset and a changed offset value; a flange of each alternate Flange-command kind; and an edge selection with a changed proxy header extension. Compare the remaining constants and zero dimension against equal-construction controls.

**Note.** The automation interface requires additional selections for alternate flange kinds. The attempted legacy creation route fails before saving.

### DR-1056. Base contour flange corner relief

**Question.** Which slot of §15.5 states the corner relief of a base contour flange?

**Known.** The slots from offset 292 on hold the code `57`, whose meaning is not known, and the miter and bend-method fields of §15.5. The attached contour flange (§15.8) stores its bend-relief and corner-relief fields between these; the base contour flange stores no such slots.

**Need.** A base contour flange with a different corner relief. The interface that creates a base contour flange has no relief argument.

### DR-1102. Member record fields and activation in larger families

**Question.** What do the two words after the occurrence identifier of a replacement entry, the class identifiers of the two blocks, the bytes after the second list before the state word, and the last 3 bytes of a second-list entry state (§9.13)? What selects a later active member when the first record lacks state bit 1 and all later records have state 3? What do the other state bits state? What does a member storage state when it holds an occurrence object that the record of its member does not list, or omits one that the record lists?

**Known.** A member storage can omit the object of an occurrence that its record excludes, and a storage can also keep the object and the placement of an excluded occurrence. A storage can hold an occurrence object that the second list of its record does not name. The decoder transfers the occurrences that both list and reports the others. After the exclusion list a count precedes replacement triples and two zero words. Each block starts with `u32` `1` and ends with `u32` `0`. The last 3 bytes of an occurrence entry are zero. The state of each record after the first can be 3 with different members active. State 5 accompanies variable-length data after the occurrence list. `FamilyInfo` and the member table header can retain the first member name across activation changes.

**Need.** Two independent saves with component replacement in different members to check the replacement triples and resolve the two remaining words. Save a family with `FamilyInfo` naming a member other than the first. Vary member population and update controls separately, and compare the trailing data and state bits. Exclude an occurrence in one member, add an occurrence while another member is active, and compare the references of each member storage with the lists of its record after each save. Read the active member both before closing and after reopening.

**Conflict.** Activation before save and activation after reopen can differ while `FamilyInfo` retains the first name. The first record's bit 1 alone does not select a unique member in a larger family.

### DR-1260. Drawing view frame and document reference

**Question.** Which fields store the rotation angle, principal-view code,
view-specific projection controls and model occurrence placement?

**Known.** The view table prefix stores the model-axis direction and X
direction. The X vector specifies rotation in the view plane.
The drawing view prefix stores two byte-counted UTF-16LE strings, sheet
position and scale. Kind pairs 5/7 and 4/6 select detail and section
derivations. Parent references, detail circles and section planes remain
unresolved. The document preference names first or third angle. A typed
relation binds a model occurrence to a view through class-qualified
references at body offsets 16 and 20. The occurrence names its document
site at body offset 16. View-specific projection overrides and the model
occurrence placement remain unresolved.

**Need.** Save views with separate changes to rotation angle, principal
view, projection angle and model occurrence placement. Compare the drawing
view, document preference, view table and relation fields to identify each
selector and the scope of the projection preference.

### DR-1254. Dimension display and attachment

**Question.** Which fields select the angular display sector, aligned direction, display override, the text anchor in sheet coordinates and graphic members other than edges?

**Known.** The shortened linear prefix has a nonzero reference count at body offset 116, a member reference at 120 and 38-byte entries from 136. The numeric base follows the entries. Its measured value and first definition point use numeric offsets 0 and 16/24; the second definition point uses 101/109. Its text-offset fields and the omitted prefix region remain unresolved. `CLSID_JDim` stores a type selector, a counted reference region and a measured f64. Linear and angular records have a secondary f64 at numeric base plus 89; radial records have one at base plus 65. Diameter secondary values store radius. The measured angle can differ from the displayed supplementary angle. Radius and diameter anchors store the centre; angular anchors store one line endpoint. The diameter definition points, the remaining angular line endpoints and the radius circumference point have no settled field mapping. Absolute text centres remain unresolved for all three kinds. An edge broker identifier selects a primary decoded curve when it has one match in the owning view's directly referenced curve table. Repeated identifiers and segmented conics keep a native identifier target. Aligned display text can round the measured distance. The owning view, the attached model edges, the text offset and the sheet frame of key points are settled in section 14.5. The text offset is an f32 pair at body offset 63 and 67. A translation along x changes offset 63 and sets bit 3 of body byte 5. No translation along y was compared. The radius prefix is four bytes shorter; the shift position is between offset 31 and offset 132, so the radius text offset position is unresolved. No f32 or f64 in the body equals the text centre or the dimension-line position. Every member association in the compared records targets a `CLSID_EdgeBroker` with one model identifier. A diameter and a radius record on the same circle name the same member association.

**Need.** Keep the definition points fixed and move only the text in separate sheet x and y translations. Compare the dimension body, referenced coordinate systems and text-style records. Test a text anchor derived from the definition points, dimension-line distance, text offset and style metrics against the exported text midpoint. Save linear dimensions with separate nonzero x and y text offsets in both prefix forms. Compare the shortened prefix and the current prefix to locate the omitted region and each text-offset field. Save paired drawings that change only the angular sector, aligned direction or display override. Compare the dimension selector, reference region and secondary value. Move only the text along the sheet y axis by a known distance and compare offsets 63 and 67. Repeat the x and y moves on a radius dimension and read each f32 in the prefix. Attach dimensions to a view vertex, a silhouette line and a sketch line drawn on the sheet. Read the member association target class and, for an edge broker, the identifier count and identifiers. Compare a repeated primary edge identifier with its picked segment to select one decoded curve.

**Note.** In the compared radius and diameter records on one circle, radius bytes 31 to 131 and diameter bytes 31 to 135 are zero, so every shift position in that range aligns the two prefixes. For the radius shift, give both records nonzero text offsets, compare the 152-byte radius prefix with the 156-byte diameter prefix byte by byte, and report the first offset after which the radius bytes equal the diameter bytes four positions later.

### DR-1255. Drawing curve selectors and table ownership

**Question.** Which nonzero values can the spline weight word have, which fields
store closed spline forms, and what separates selectors 2 and 3 and the undrawn
values 0, 4, 10 and 11?

**Known.** Primary tables store lines, full and segmented conics, circular arcs
and polynomial splines. A secondary counted list stores silhouette curves,
model face identifiers and trailing selectors. A typed relation from the view
table to the drawing view selects the owner. The word 1 after the poles of a
spline precedes one weight for each pole. Selector 1 selects visible edges
and selectors 2 and 3 select hidden edges. Selectors 4, 10 and 11 select
undrawn curves. Selector 6 stores one display byte for each interval, with the
same values, and the interval limits. Display byte 0 selects an undrawn
interval; another drawn curve can lie on it. The trailing secondary selectors
remain unresolved.
The final selector is the whole-curve display candidate: `drawing_curve_line.flag`,
`drawing_arc.flag`, `drawing_curve_circle.flag2` and
`drawing_spline_tail.flag3` in the layout table. For spline candidates, `drawing_spline_tail.flag`,
`polynomial`, `flag2`, and `closed` do not distinguish selector `4` from the
displayed selectors.

**Need.** Keep geometry fixed and change hidden-edge display, whole-curve
suppression, line style and width separately. Compare the final selector
with the display controls independently of the curve geometry. Add an occluder across the middle of a line and compare
the interval limits, display bytes and later visibility records. Read the complete primary and secondary sequences, their
selector bytes, and the referenced style objects across all clusters. Change
only spline closure, then rational weights, and compare pole, knot and tail
fields. Use separate views with repeated geometry to compare ownership routes.

### DR-1272. View-table prefix boundaries

**Question.** What do the prefix entries, the group reference and the lists after each curve group of a view table store?

**Known.** Ten unresolved bytes follow the two orientation vectors. A `u32` count and entries of 33 bytes follow, then one unresolved byte and the `u32` group count. Each curve group stores a `u32` reference, an all-ones marker, the primary records, the secondary records, two zero words, a counted list of `u32` pairs and a zero word. The group reference is a small ordinal or all ones. A counted list of unresolved records follows the last group.

**Need.** Use an assembly drawing with two parts. Keep the view orientation fixed. Change the view display mode, hide one part and add one part in separate saves. Compare the prefix entries, the group references and the pairs with the part occurrences and the model edge identifiers.

### DR-3812. Drawing annotation placement and background text

**Question.** Which point of a text box does its stored position name, which fields store the position and the leader of a balloon, and how does a working sheet show the text of its background sheet?

**Known.** Section 14.7 states the position, size and text of a text box and the text of one balloon form. No field that names the balloon form is known; the decoder reads a balloon text only when its counted units end at a terminal NUL. The position of each text box that a working sheet names lies inside that sheet. A working sheet can reach background annotations through a background wrapper and its sheet reference. The decoder assumes that this route preserves the sheet frame. An annotation of a shared background is stated once on each working sheet that shows it; one that two working sheets list directly stays counted. Layer membership alone does not establish sheet ownership. Two `f64` at balloon offsets 30 and 38 do not lie inside the sheet. `CLSID_JPropText` holds a property expression; its displayed value is not known.

**Need.** Save a drawing with one note. Save one variant per change: the text, the sheet x, the sheet y, the rotation, the text height and the anchor corner. Repeat for a callout with a leader and for a balloon, and move only the leader tip in x and in y. Save one drawing with its background hidden and shown. Change only the property that a title-block text shows. Export each save and compare the text position.

### DR-1283. Extrusion profile combination rule

**Question.** How does a protrusion or cutout combine consecutive profiles and the loops within each profile?

**Known.** A protrusion or cutout stores profile identifiers at name-end + 72 + 20·`k` for `k` from zero through `n` − 1. The run ends at the first identifier that does not name a profile object. The extent-kind, side, profile-side and depth references move by 20·(`n` − 1) from their single-profile positions. The feature prefix, 20-byte profile entry metadata, and trailing words carry no combination selector field. Profiles of a multi-profile `CLSID_JProfileSet` share one frame and are emitted as one sketch (§5.1). Section 5.3 states the cutout rule for profiles of one sketch with one closed loop each: up to three nested levels alternate, loops beside each other each remove their area, and two loops that cross at two points remove their union. The decoder applies the same region reading to other runs and charges `feature.profile-combination-assumed`. These runs include protrusions, sheet-metal cutouts, more than three nested levels, loops that touch or share curves, more than two crossing points, three or more profiles with crossings, several loops in one profile, chains that close only together, splines, ellipses, and profiles in separate sketches, on the same plane or on different planes. When the run spans separate sketches (such as pattern profiles or differing frames), CADIR v11 states each sketch as a pick in one extrusion operation. When a feature names only some profiles of a multi-profile sketch, it selects only the entities of those profiles. A profile of the run that does not read is left out, with the feature members unstated and `feature.extent-unread`. A repeated profile or an unresolved required slot leaves the operation unresolved with `feature.extent-unread`.

**Need.** Save a protrusion and a sheet-metal cutout with two nested profiles, two profiles beside each other, and two crossing profiles. Save one plain cutout for each other unresolved form: four nested loops, four crossings, a shared corner, a shared side, chains that close only together, several loops in one profile, a spline, an ellipse, two nested profiles from two sketches on the same plane, and parallel profile planes. Reopen each save and compare the profile references, shifted slots and removed volume with each possible region rule.

### DR-1286. Result of an assembly feature

**Question.** Which bodies does an occurrence show after an assembly feature operates on it?

**Known.** Section 9.17 states the embedded document, its body copies and the links from a copy to its occurrence. Each copy has a cutout feature after it in the embedded document. A saved copy can have the same vertices as the body of the referenced document. The decoder reads the copy as the body that the occurrence shows and charges `assembly.instance-body-assumed`. It does not read the assembly feature, its participants or its saved status.

**Need.** Save an assembly of two occurrences with one cutout through both parts, then a copy with the cutout suppressed and a copy with only one part selected. Save each again after one part file changes. Export each save, and compare the exported solids with the primary partition of the embedded document, its delta stream and the status fields of the assembly feature.

### DR-3806. Reference-plane parent constraints

**Question.** Which constraints does the reference-plane construction selector apply to its parents?

**Known.** Section 8.2 states the resolved frame, display rectangle, fixed
construction slots and function-name-relative operand slots. Types `11`,
`12`, `18` and the single-arc profile form of type `13` state parent
relations when the calculated plane agrees with the stored plane. The
parallel-offset form from a reference plane uses a `1e-3` mm distance
tolerance and the normal flip for both operand layouts. The other parent
constructions use `1e-4` mm. The origin within the plane and an undirected x axis remain stored values for types
`11` and `12`. Type `13` retains its x axis and uses the stored endpoint to
resolve scalar values `14` and `15`, with `feature.plane-origin-assumed`.
Type `13` with topology-proxy operands, type `12` without an angle scalar,
other side and edge-sense combinations for two-plane angles, and types
`21`, `22`, `25` and `26` keep their stored frame with
`feature.plane-construction-assumed`. The transform operand at name end
+236 remains unread. Native scalar and parent values remain available.

**Need.** Save each plane construction with one parent moved, one construction
parameter changed, and one parent suppressed, in separate saves. Reopen and
rebuild each variant. For an arc-normal plane, select each endpoint with
both curve directions and compare the end scalar, profile and stored frame.
For two-plane angles, change only the side, then only the edge sense.
Compare the construction operands and resolved frame. Establish the operands
that control the origin within the plane and the undirected x axis.

### DR-3807. Absent sketch members and the remaining spline fields

**Question.** Which absent profile member identifiers state an empty entry, what do the spline fields outside the poles and knots state, what does the `f64` at offset 34 of a 63-byte arc state, and does the start angle of an elliptical arc follow the rule of its end angle?

**Known.** Section 5.2 states the poles and knots of `CLSID_JBspCurve2d`. The `u32` at offset 10 is `1` or `2`, and it is `1` in the embedded spline of a topology proxy (§5.5). This word and the `u32` flag word at offset 14 can differ between an embedded spline and its sketch spline, so they are no part of the curve. Their meaning is not known. The bytes after the last knot are not read. No field that states weights is known, so each spline is read as polynomial with `sketch.polynomial-assumed`. A direction byte of `CLSID_JArc2d` other than `0` or `1` is read as `1` with `sketch.arc-direction-assumed`. Section 5.2 states the layouts of a `CLSID_JArc2d` object of 51, 55 and 63 bytes. The `f64` at offset 34 of the 63-byte object is zero in the records seen; another value is assumed not to change the arc, with `sketch.arc-field-assumed`. Section 5.2 states the fields of an `Elliptical Arc Object` and `CLSID_JEllipArc2d`; its start angle is read with the rule of its end angle, and the four bytes after the end angle are not read. Section 5.1 states the second member table (the current member list) and the trailing third list of detached dimensions. Bytes 34 through 50 of 55-byte `CLSID_JCircle2d` records are not read. Role word `0x80000016` marks construction geometry and `0x80000018` marks a construction centerline. Role words `0x00000000` to `0x00000004` and `0x8000003C`, and `CLSID_JPoint2d` flag `0x80000019` versus `0x80000001`, remain unverified. When a line paired with first-table sentinel `0xFFFFFFFE` or `0xFFFFFFFF` lacks role word `0x80000016` or `0x80000018`, its construction or boundary role is inferred from endpoint connectivity with `sketch.current-member-assumed`. An absent serial of the second or third table in the free list is read as a deleted member with `sketch.deleted-member-assumed`.

**Need.** Save a sketch with one spline and a closing line. Save one variant per change: the pole count, the closure, one fit point, and a curve projected from a model edge. Save a sketch with a line that joins both ends of an elliptical arc, and a copy with the arc in the opposite direction. Save the same sketch with one curve deleted, with that curve restored, and with that curve changed to construction geometry. Save an arc in a version that writes the 63-byte object, with variants of its radius, its ends and its relations, until the `f64` at offset 34 is not zero. Reopen each save and compare the member list, the spline bytes, the arc bytes and the STEP region.

### DR-3808. Construction offset direction and face membership

**Question.** How does the side of an offset follow the normal of a construction surface face, which fields complete the face membership, and which field selects output closure?

**Known.** Section 12.1 states the counted offset function, its source, topology proxy, side and distance slots, and the direction of both sides on the faces of a solid body. On a cylindrical face of an extruded arc surface, side `2` offsets away from the axis and side `1` towards it; the relation to the normal of that face is not established. The decoder reads the sides of a construction surface as on a solid body and charges `feature.construction-offset-assumed`. The slot 152 bytes after the function name identifies a `Double Value Object` that holds `109`; it is not read. The proxy holds one geometry record for each selected face, and a selection whose record count differs from the stored count is incomplete (§7.6). The output closure is not read.

**Need.** Save an offset to each side of a planar construction surface and of two extruded arc surfaces whose profiles run in opposite senses. Save the offset of a face that has a hole with closure enabled and with closure disabled. Save one variant that selects a different face and one that selects a conical, a toroidal and a spline face. Reopen and rebuild each variant. Compare the function slots, the proxy payloads and the faces of the construction body.

### DR-3809. Revolve sense for a profile across the axis

**Question.** Which operand selects rotation direction when the profile has points on both sides of the axis?

**Known.** An exact full turn sweeps the same points in either direction. The decoder reads it with `feature.revolve-sense-assumed` (§6.2). A partial turn stays unresolved. Consecutive extrusion profiles shift the extent slots by 20 bytes per added profile (§6.1); the block displaced by 20 bytes is covered by that rule.

**Need.** Save a base full-turn revolve with a profile across the axis. Save one copy with only its angle changed to a partial turn and another with only its side changed. Save STEP exports for each state. Compare the direction operand and swept points.

### DR-3810. Mirror seed objects outside the feature list

**Question.** Which relation identifies a listed feature or body for a mirror seed outside the feature list?

**Known.** An unlisted `CLSID_JMPart` named by the copy list of an earlier mirror or by the result groups of an earlier smart pattern is a copy that this group made (§8.2, §8.3). The decoder states the earlier group as the seed when all of its copies are seeds. CADIR has no pick for one copy of an implicit pattern or mirror with several seeds, so a seed list with only some of the copies stays unresolved. A `JMSmartPatternFunction` group stores its occurrence name separator `1` at offset 92 and the first occurrence name length `8` at offset 96, so offset 96 can coincide with an unrelated `NameServer` object when read as a mirror seed slot. Other unlisted seed classes remain unresolved and name the seed class in the loss.

**Need.** Save a base document with two listed protrusions. Save a mirror of only the first feature, then a copy with only its seed changed to the second feature. Save a separate copy with only the seed selection changed to a body, and a copy that mirrors only one copy of an earlier multi-seed mirror. Compare the seed class, direct links, and feature-list membership after each edit.

### DR-4389. Lists of pattern and mirror groups without a carrier

**Question.** Where do a pattern group and a mirror group with no carrier store the positions of their result lists, and what do the fields between their member and seed identifiers hold?

**Known.** Section 4.2 states the member, seed and predecessor slots relative to the function name. A result list has one of two forms and no fixed position. The decoder searches the object for each list whose identifiers are all parts, or all members of one group, and accepts one run of the chain.

**Need.** Save an older document with a user-defined pattern of two features, then a copy with a third feature in the pattern. Save a mirror of one feature, then a copy that mirrors two features, and a copy with only the mirror plane changed. Compare the group objects.

### DR-4389B. Procedural features under a `PROCEDURE` part owner

**Question.** Which objects held by a `CLSID_JMPartOwner` named `PROCEDURE` represent independent model features that belong in the design timeline?

**Known.** Section 4.1 states the `PROCEDURE` owner entry layout. Objects absent from the feature navigator can belong to this owner, including `JMThreadFunction`, `JMDMSectionAssocFunction`, `JMSTSMMaterialThicknessAssocFunction`, `JMMirrorCopyFunction`, `JMSmartPatternFunction`, and `JMUserDefinedPatternFunction` groups together with their carrier parts, result groups, and child holes. A `CLSID_JMPatternDefinition` with `SEPatternDefRectCircAssocFunc` can appear alongside a procedural `JMSmartPatternFunction`. The decoder charges `feature.unlisted` and states the `PROCEDURE` owner count.

**Need.** Save a sheet-metal part with a material thickness from the gage table and a part with a synchronous mirror, a synchronous smart pattern, and a procedural thread. Compare the `PROCEDURE` owner entries, navigator sections, and exported geometry after changing one parameter of each.

### DR-4525. Curve-driven smart pattern (`CLSID_JMPattern3dCurve`)

**Question.** Which fields of `CLSID_JMPattern3dCurve` state the orientation mode, anchor point, and secondary curve or alignment options of a curve-driven smart pattern?

**Known.** A `JMSmartPatternFunction` group can name a `CLSID_JMPattern3dCurve` object in its driver slot at function-name end + 68 (§8.3). The object stores the instance count at offset 36, the station table starting at offset 50 (`pt`, unit `tan`) and continuing at offset 98 with 58-byte records (`u16` tag `0x0022`, arc length `s`, `pt`, unit `tan`), and the counted function name `JMPattern3dCurveAssocFunc`. Relative to the function-name end, reference triples hold the drive-curve `CLSID_JMTopologyProxy` at +116, the `Double Value Object` count at +228, and the `Double Value Object` arc-length pitch in metres at +256. The decoder emits `PatternLayout::Path` with `Spacing::Pitch` and `orientation` unstated, charging `feature.pattern-curve-assumed`. The remaining `Double Value Object` slots (such as +144, +172, +200, +320 through +460, +504, and +532), the vector at offset 12, and the word at offset 40 remain unmapped.

**Need.** Save a part with a protrusion and a 3D curve pattern along one edge. Save copies changing only the alignment mode, only the anchor point, only the spacing rule (fit vs. pitch), and adding a secondary curve or staggered offset. Compare the `CLSID_JMPattern3dCurve` triples and scalar objects.

### DR-4526. Body pattern carrier (`JMBodyPatternFunction`)

**Question.** Does `JMBodyPatternFunction` always share the `JMFastPatternFunction` profile layout and seed semantics for whole-body patterns?

**Known.** A `JMGroupDummyFastPatternFunction` wrapper group can name a `CLSID_JMPart` with function `JMBodyPatternFunction` at name end + 40 and a `JMPartCopyFunction` seed at name end + 68 (§8.1). The carrier stores a `CLSID_JProfile` with a `CLSID_JPattern2d` at function-name end + 68. The decoder reads it as a pattern of the seed under `feature.body-pattern-assumed`.

**Need.** Save parts with rectangular and circular body patterns of a body copy and of a protrusion body, with copies changing only count, only spacing, and only join/copy mode. Compare the carrier slots and `CLSID_JPattern2d` parameters.

### DR-3811. Empty profile-side selection with several profiles

**Question.** Does a null profile-side slot on an open or incomplete multi-profile run select no profile side?

**Known.** The side and extent operands remain present when the profile-side slot is null. When every profile of a multi-profile run reads completely without assumed-empty members, holds at least one non-point curve, has known curve endpoints, and forms closed loops, the profile side does not affect the feature geometry (§6.2), and the decoder omits `feature.profile-side-assumed`. For an open, empty, or incomplete multi-profile run, or one with an assumed-empty member or a curve without known endpoints, a null profile-side slot is assumed to select no profile side and charges `feature.profile-side-assumed`. A nonzero slot still requires a readable scalar object.

**Need.** Save a base protrusion with two open profiles and a null profile-side slot, and one copy with only the profile-side selection changed. Compare the profile-side reference and exported geometry.

### DR-4065. Unsupported recursive `BLEND_SURF` and `BLEND_BOUND` carriers

**Question.** How should the decoder project a `BLEND_SURF` (node type `56`, `blend_type` `'R'`) whose support list references another `BLEND_SURF`, and its wrapping `BLEND_BOUND` (node type `59`)?

**Known.** Constant-radius `BLEND_SURF` nodes with `blend_type` `'R'` or `'E'`, finite equal radii magnitudes (or zero-radius canal `'R'`), and resolved supports and `INTERSECTION` (type `38`) spines are admitted. Saved parts carry chains of `BLEND_SURF` nodes (`blend_type` `'R'`, nonzero `range`) where one support is a `PLANE` (`50`) or `CYLINDER` (`51`) and the second support is another `BLEND_SURF` (`56`), paired with `BLEND_BOUND` (`59`) wrappers. These nodes fail dependency resolution and drop with `surface.unsupported`.

**Need.** Save a part with a blend that overlaps a prior fillet on two planar/cylindrical faces, then a copy with a variable-radius blend and a copy with `blend_type` `'E'`. Compare the `BLEND_SURF` `blend_type`, `range`, `thumb_weight`, `surface`, and `spine` fields and the referencing `BLEND_BOUND` nodes.

### DR-4065A. Synchronous navigator section and further entry forms

**Question.** Does a body entry count of `0` in the owner of the synchronous section prove that the section has no body? Which navigator entry layouts are not one of the forms of §4.1?

**Known.** `solidedge.md` §4.1 states the solver record, the counted sections and their kinds, the link word, and the optional 0-, 4-, or 32-byte tail. The decoder reads a synchronous section whose owner has the body entry count `0` as empty and charges `feature.synchronous-empty-assumed`. Another entry form leaves the feature timeline undecoded with `feature.storage-unread` ("unsupported entry form"). `SEDirectEditFeatureAssocFunc` and `JMBodyFeatureAssocFunc` now read as stored base bodies linked by their `CLSID_JMPartOwner` creator record (§4.2, §12.3), charging `feature.stored-body-unread` when no record matches or when the body stream is not decoded, and `feature.stored-body-assumed` for `CLSID_JMConstruction` body features. Multi-section direct-edit entries, owner records with tail flag `6`, and the content of the flat-pattern section remain unread.

**Note.** Section 4.2 defines a predecessor chain for documents without a readable navigator. The decoder rejects branches, cycles, missing targets and multiple roots. Older operand classes use the corresponding layouts under `feature.legacy-operands-assumed`. The same code covers the suppressed-state bit of older objects.

**Need.** Save an empty synchronous part. Save a copy with one synchronous protrusion, and a copy with one ordered protrusion after it. Compare the owner entry count, the section entries and the link words. Then save a part with one feature of each non-basic kind (folder, assembly copy, sheet-metal rule, or body-level command) per copy, and compare the bytes at the navigator entry boundary.

### DR-4065B. Intersection-curve chart reduction and tolerant-edge carrier widening

**Question.** What do the angular and parameter error fields of an `INTERSECTION` chart store, and when does a tolerant edge widen its tolerance past the document tolerance?

**Known.** `solidedge.md` retains `INTERSECTION` constructions and moves their chart caches onto their support surfaces, charging `curve.intersection-chart-reduced` because the chart's angular and parameter error fields have no neutral mapping. A chart on a constant-radius blend keeps its stored points and gets new points between them. Tolerant edges whose model-space carrier is sampled through a support surface charge `curve.edge-carrier-sampled`, and edges whose carrier departs from its support surfaces or curve by more than the document tolerance widen their stated edge tolerance with `edge.tolerance-widened`.

**Need.** Save a part with a high-curvature free-form intersection edge at two different model tolerances. Compare the chart error fields, edge tolerance, and sampled carrier deviation against exported reference geometry.

### DR-4065C. `PartsLiteData` body naming and construction bodies

**Question.** Which field in `PartsLiteData` separates a body's internal name from its display name, how is a construction body distinguished in neutral output, and where are assembly or occurrence style overrides stored?

**Known.** Body names are read from `PartsLiteData` entries, where the body name follows renames while the feature name does not (§12.2). The body record of §12.3 confirms a name that it stores as text, and a default name with the ordinal that it stores; other names charge `body.name-assumed`. Whether a renamed body always stores its name in the body record is open; kind-2 entries classify as construction bodies, and every body of a construction partition is classified as one (`body.construction`). `solidedge.md` §12.2 documents the entry flags `0x0800` (displayed) and `0x00100000` (full entry). The older body entry states its kind and body identifier. Its display bit is read by analogy (`body.display-assumed`), and its body name and its other flag bits are not read. Part and sheet-metal body and face styles are decoded from `Display/Styles/Library<n>`, `DefaultStyles`, `CLSID_JMPartOwner` (§12.3), and `Display/Cache<n>` (§16). Assemblies, parts with unstyled bodies, and documents with no style bindings retain `attributes.decode-pending`.

**Need.** Save a part with one design body and one construction body, then save copies changing only the body's display name and confirming whether a zero owner style always uses `DefaultStyles` when the material names another face style or the body has no display cache. In a document that writes the older body entry, save one copy with a design body hidden and one copy with a body renamed. Save an assembly with an occurrence colour override and diff the assembly streams.

### DR-4065D. Unread sheet-metal rule, bend, flange, hem, contour-flange, and corner fields

**Question.** Which stored fields carry the unread sheet-metal rule parameters, bend methods, relief controls, and secondary flange/hem/contour-flange/corner operands?

**Known.** The contour-flange bend-method and miter slots are stated in §15.5 and §15.9. Exact document-variable relations select the rule values. Unresolved sheet-metal fields include native miter and corner treatments, sheet-metal rule operands, bend operands, base-tab operands, flange options and hem options (`sheet-metal.rule-unread`, `bend-method-unread`, `bend-operand-unread`, `bend-value-unstated`, `relief-unstated`, `base-tab-unread`, `flange-field-unread`, `hem-field-unread`, `contour-flange-unread`, and `corner-field-unread`). A close corner states a `CornerSeam` when its selection names two edges (§15.7). Its object identifiers at offsets 180, 364, 392 and 420 after the function name select the relief size, relief offset, cut angle and square side. The decoder assumes a full diameter at 180, a full square side at 420, and a bisector distance from the square's near corner to the corner point at 364. It assumes that the corner point is where the developed bend centre lines meet and that square sides are parallel to those lines (`sheet-metal.corner-assumed`). The length roles, the centre, the square orientation the cut-angle reading and the centre of a square with an offset of zero need confirmation. Also open are which seam form closure `103` is, which wall overlaps with closure `104`, and which entities the selection of the corner names in general.

**Need.** Save a baseline sheet-metal part with one base tab, flange, hem, contour flange, and corner treatment, then save one variant per changed rule or feature option (bend method, bend allowance/deduction, relief type, flange width/offset, hem style, corner break). Compare the changed slots in the sheet-metal rule and function objects. For a close corner, change the round size, square side, square offset and cut angle separately. Compare each stored length with the full hole diameter or side and compare the relief centre with the developed bend centre lines. Change one adjacent bend angle to check the square orientation and the bisector reading.

### DR-5497. Contour flange end controls

**Question.** Which directions do the miter side codes of a contour flange select, and what do its unread slots hold?

**Known.** The miter side codes are `1` and `2`; the type and angle fields of each end state the two end controls (§15.5, §15.8). An attached contour flange stores a scalar at offset 856 and codes at offsets 320, 600, 628, 712 and 772 that are not read.

**Need.** Save a contour flange with the miter side of one end changed, then with its cut type changed. Compare the end fields.

### DR-4065E. Unread secondary and tertiary unit settings

**Question.** Which values of `DefaultDistancePrecision` and `DefaultAnglePrecision` encode each precision selection? Which neutral fields can state the secondary, tertiary, and precision settings?

**Known.** The property set with index `2` stores all six settings by name beside the primary unit codes (section 2.2 of [solidedge.md](solidedge.md)). The secondary and tertiary settings use the codes of the primary settings, and code `345` selects no unit. They add smaller units to a compound display. The decoder transfers the primary units, and states the two precision values as attributes with their stored values. It reports a selected secondary or tertiary unit as `settings.not-transferred`. Where no complete set with index `2` stores the length unit code, the decoder states no unit system and `units.unread` names what is absent. When only sets with other indexes store the code, the loss names those indexes; whether such a code is the document unit is open.

**Need.** Save a part template and change only one of the six settings per copy. Save the template again in an earlier program version. Compare the settings stream and neutral document metadata to confirm the enum values and whether secondary/tertiary settings affect stored numeric values.

### DR-4541. Cut option of a sheet-metal cutout

**Question.** Which cut option values does a sheet-metal cutout store, and what does each one select? On which face of the sheet does the outline of the profile lie?

**Known.** §6.1 states the slot of the cut option. In the documents read, each sheet-metal cutout stores value `181`. In the stored bodies of these documents, the straight corner edges of the cut walls through the thickness are square to the sheet, also where the sheet is tilted to the profile plane. One end of such an edge is on the profile outline along the profile normal. This end can be on either face of the sheet, also in one cut. The decoder states the sheet cut `both` and charges `feature.sheet-cutout-assumed`. No document read shows a second value, so the relation between the value and the walls is assumed.

**Need.** Save a base tab with one flange at 45 degrees. Make one rectangular cutout through the flange and its bend with the profile on the plane of the base tab. Save one copy for each cutout command and each cut option that the Solid Edge user interface gives, and export STEP of each copy. Compare the cut option, the direction of the wall edges and the face that holds the outline.

### DR-4247. Material side of an open profile

**Question.** Which way does the walk of an open chain go when other members
join both ends of the first listed member? With several open chains of a
protrusion or of a revolved feature, which material region does the side
select? How does a chain extend past an end that is an arc, an elliptical arc
or a spline? What does an empty profile-side reference select for an open
protrusion? Does the thickness side of a base
contour flange (§15.5) use the same walk, with value `1` on its left?

**Known.** Section 6.2 states the slot, its values and the walk of a chain whose
first listed member has a free end. The following cases agree with the walk:

- Cutouts with one chain of three lines, with both side values, three drawing
  orders and ends on and outside the body. Value `1` removes the left of the
  walk in the order of the member list, and value `2` the right.
- Cutouts with one arc and with one spline, each in both directions.
- Cutouts with two separate lines in the same and in opposite directions. The
  removed material is the union of the two sides.
- Protrusions with one line in both directions, with a chain of three lines in
  both orders, and with a line and an arc in both orders. The added material is
  on the stated side.
- Revolved cutouts with one line, with both side values and in both directions,
  and with a line and an arc, with both side values. Revolved protrusions with
  two lines in both orders, and with a line and an arc. Full turns and quarter
  turns give the same side.

The decoder reads the other cases by the same rules and charges
`feature.open-profile-side-assumed`. It states no side for chains that disagree.
For the thickness side of a base contour flange it uses the same walk (§15.5)
and charges `sheet-metal.contour-thickness-assumed`.
It does not assume an extension of a curved end: for limit planes that are not
parallel it charges `feature.limit-order-assumed` (§6.2).

**Need.** Save a cutout with one arc, and one with one spline, whose ends lie
inside the body, and compare the walls past the two ends. Save a cutout whose first listed member lies inside the chain, and
compare the trimmed walls with the walk. Save a protrusion with two open
profiles in matching and in opposing directions, and one with two open chains
in one profile, and compare the added material regions. Repeat with a revolved
cutout and a revolved protrusion with two open chains. Save an open protrusion
with an empty side reference and a copy with an explicit side. Compare the side
reference, dependent records and trimmed walls. Save a base contour flange with an open
profile of three lines and a copy with only the thickness side changed. Repeat
both with the profile members listed in the reverse order. Compare the side of
the thickness with the walk.

### DR-4390. Thin wall second proxy

**Question.** What does the second topology proxy of a thin wall select?

**Known.** The proxy of the open faces holds one face record for each open face (section 7.5). A thin wall also stores a proxy 152 bytes after the end of its function name, whatever number of faces the thin wall opens. That proxy holds one face record. The selected face can keep its wall, so the proxy does not select an open face.

**Need.** Two thin walls of one body, saved from the Solid Edge user interface, that differ only in the face that is selected first or in a face with its own thickness.

### DR-4388. Extruded surface and curve construction operands

**Question.** What do the other slots and forms of an extruded surface, an
intersection curve and a smooth edge sequence proxy state?

**Known.** §12.1 states the profile, kind, side and depth slots of an extruded
surface for extent kind `13`, and the two face set proxies of an intersection
curve. §5.3 states the construction identifier of a smooth edge sequence
proxy. A sweep path is read as the edges that the proxy holds. Whether the
sequence always covers the whole curve is not established.

**Need.** Save an extruded surface with each extent kind and side, and one
with a draft angle. Save an intersection curve between selected faces of two
surfaces in place of all their faces, and one whose intersection has two
separate runs. Sweep a protrusion along one run and along part of a run.
Compare the slots, the proxy records and the construction bodies.

### DR-4420. Units of the material properties

**Question.** In which units does the material property set store the thermal
and mechanical properties, and which appearance does the face style select?

**Known.** §2.3 gives the identifiers, names and types of the properties.
Properties 24 to 31 are `f64` values without a unit type. A document can store
the value zero in all of them for a named material. The decoder keeps the
values as attributes of the material and charges `material.property-untyped`.
Stored values can agree with the published values of a standard material in SI
units: 1/K, W/(m·K), J/(kg·K) and Pa. This does not establish the unit of each
property. No neutral field
holds these properties. Property 20 is the name of a face style in the style
library. The decoder does not bind that name to a body; it compares the name with
the style that the body shows (§2.3).

**Need.** Save one part with a material whose thermal conductivity, specific
heat, modulus of elasticity, yield stress, ultimate stress and elongation are
known in stated units, and copies with one property changed. Save a part whose
material has a face style with a known colour, and a copy with another face
style. Compare the property set with the style records.

### DR-4516. Roles of `STREAM<n>S<m>.P_B`, `STREAM<n>FLAT<m>.P_B`, and duplicate body streams

**Question.** What body states do `PARASOLID/STREAM<n>S<m>.P_B` (with role
number `93`) and `PARASOLID/STREAM<n>FLAT<m>.P_B` (with role number `87`)
store, and when both `STREAM<n>.P_B` and `STREAM<n>.X_B` share one
`(content, index)`, which holds the current body state?

**Known.** A document with `PARASOLID/STREAM<n>.P_B` can also store
`PARASOLID/STREAM<n>S<m>.P_B` (with a paired `.D_B`) carrying a body whose
`MONIKER/BODY_ID_ATTRIB` role string ends with `Type93`, or
`PARASOLID/STREAM<n>FLAT<m>.P_B` (with a paired `.D_B`) carrying a body whose
role string ends with `Type87`. `PARASOLID/REFERENCE.P_B` (`Type96`) and
`PARASOLID/SVSKETCH.P_B` (wire body) also remain unread under
`partition.other-unread`. `PARASOLID/SKETCH.P_B` and
`PARASOLID/DESIGNREGIONS.P_B` are handled as caches under §10. A display cache
can name a body of `STREAM<n>FLAT<m>.P_B` or `DESIGNREGIONS.P_B` as its owner
(§16.3). A body record (§12.3) with the tail byte `7` names the source body of a
flat pattern. When both
`STREAM<n>.P_B` and `STREAM<n>.X_B` share one `(content, index)`, the decoder
admits `.P_B` regardless of directory order, reports only `.X_B` with
`partition.other-unread`, and charges `partition.primary-state-assumed` stating
that the partition is assumed to hold the current body state. Two streams of
the same kind for one `(content, index)` are rejected as duplicate compound
paths by the container layer.

**Need.** Save a part with a simplified body state and a sheet-metal part with
a flattened state, each with one geometry edit between saves, and export both
folded and flattened states.

### DR-4517. Remaining moniker tags, `CLSID_JFaceSet` producers, and delta replay

**Question.** What do the third pair list and non-body GUIDs of `0x02 vv 43 02`, the extra pair lists of `0x46`, the value of the variant byte `vv`, and the `0x0C vv 20 00` / `0x01 09 vv 20 00` face wrappers represent; can `CLSID_JFaceSet` objects link to a feature; and how do `STREAM<n>.D_B` deltas supply `Anchor::Input` evaluations?

**Known.** Section 7.6 defines the sequential proxy header grammar, which the variants `0x80` through `0x93` share, the 30-byte footer, how `0x02 vv 42 02` and `0x01 vv 42 02` monikers resolve against `MONIKER/GUID_TABLE_ATTRIB`, `MONIKER/MONIKER_DATA_ATTRIB`, and `SolidEdge/MNKR_ATTR_CID` (§12.1), and how `SEGetSmoothEdgeSeq` wrappers over `0x02 vv 42 02` start edges emit `Picks::Rule` with G1 propagation and `resolved` witnesses. Section 12.1 defines how `CLSID_JMGroup` carrier and copy `CLSID_JMPart` identifiers map to `TopoName::Generated` and `TopoName::Instance`. `SDL/TYSA_BLEND_ID` sits on surface nodes and carries a six-character marker and blend or chamfer parameters rather than feature identifiers. `0x02 vv 43 02` frames three pair lists whose GUIDs do not appear in body GUID tables. `0x02 vv 46 02` frames two pair lists, two `u32` counts `k1` and `k2`, and `k1 + k2` pair lists; `0x01 vv 46 02` frames one pair list, `u32 k`, and `k` pair lists. Headers with the variant bytes `0x00` and `0x02` use other node forms and stay unread. `0x0C vv 20 00` with `0x01 09 vv 20 00` wraps region-face selections. Every `SolidEdge/MNKR_ATTR_CID` identifier resolves in `PSMcluster0` through `PSMclustertable`; remaining faces without a structured `TopoName` carry a `CLSID_JFaceSet` owned by `CLSID_JFaceSetOwner` under `Part Graphic Support Object` in documents without a single established base stored-body owner at `Rollback::End`, an unlisted feature outside the navigator, a feature under an unread rollback, or no attribute, and charge `face.producer-unlinked`. Because `SolidEdge/MNKR_ATTR_CID` carries no per-face role or generator, picks whose sides share a feature name stay native with `feature.pick-name-ambiguous`, and ambiguous two-sided `TopoName::Bounded` picks also charge `feature.pick-name-ambiguous`. Because `STREAM<n>.D_B` delta replay is not implemented, `Anchor::Input` picks carry no `resolved` entities.

**Need.** Save a part with a round on a chain of tangent arcs and spline edges, a chamfer whose edge removes an entire adjacent face, a reference-geometry edge pick, a region-face binding, and a later cut that splits a surviving face, then compare the proxy `0x42`/`0x43`/`0x46`/`0x0C` records, the `MONIKER/*` and `SolidEdge/MNKR_ATTR_CID` attributes on every face, and the `STREAM<n>.D_B` delta stream.

### DR-4518. Quantization and scaling of `0x4006OBGR` style library diffuse colours

**Question.** Why do some `0x4006OBGR` library style records store diffuse components as `n * 17 / 255` (`n / 15`), others as `n * 16 / 255`, and others as `0.75 * n * 16 / 255`?

**Known.** `solidedge.md` §16.3 settles the `OBGR` channel order and opacity nibble (`1.0 - transparency = o / 15`) from matching library records. When a `0x4006OBGR` face style word resolves in the style library, the library record supplies the diffuse colour and scalars without loss. When it is absent from the library, the decoder divides each 4-bit nibble by `15.0` and charges `display.face-style-assumed`.

**Need.** Save a part with face colour overrides written as `0x4006OBGR` across several colour and transparency settings and compare the stored diffuse RGB values against the rendered colours.

### DR-4519. Per-vertex `u32` colour lane in `f0 = 0x92` display meshes

**Question.** What channel order and alpha meaning does the per-vertex `u32` lane of a `0x92` mesh record use?

**Known.** `solidedge.md` §16.3 parses `0x92` mesh records (`41` bytes per vertex) and charges `display.mesh-vertex-color-unread` instead of emitting vertex colours.

**Need.** Save a mesh body with distinct red, green, and blue vertex colours and compare the `u32` lane values.

### DR-4520. Unread `Display/DFAColors`, `L<k>-T0` streams, and style metadata blocks

**Question.** What do the 20 bytes in `Display/DFAColors`, the `L<k>-T0` cache streams, whether the `u32` inherited style key in `hdr_size = 69` face headers can hold a feature-level style override in addition to the body style, and the trailing counted blocks, texture descriptors, light blocks, and secondary colour slot in `Display/Styles/Library<n>` store?

**Known.** `solidedge.md` §16 parses all of those records strictly to EOF so the reader stays aligned, but does not transfer their semantic payloads. `Info` extra `f64`/`u32` fields after the bounding box are likewise unread.

**Need.** Vary lighting, background gradient, textures, wireframe/edge display tolerance, and design-for-assembly flags one at a time and diff the corresponding streams.

### DR-4521. Packed stream trailing bytes, overstated mesh sizes, and cache ownership edge cases

**Question.** Why do some packed streams carry bytes after their four closing `0xED` bytes, why do some `mv = 1` records with `(f1 & 0x02) != 0` overstate `mesh_size` by `4 * vertex_count`, and which body owns a cache whose `owner_id` differs from its cache number or is absent (`hdr_size = 57`)?

**Known.** `solidedge.md` §16 stops reading at the four `0xED` bytes and charges `display.packed-trailer-extra`, accepts overstated `mv = 1` lengths and charges `display.mesh-size-overstated`, and leaves a cache that matches no transferred body as `Meshed::Display`. A cache whose `owner_id` is the identifier of one body in a partition that is not transferred states that owner. Other unmatched caches charge `display.mesh-face-unbound`.

**Need.** Inspect files that write `hdr_size = 57` or overstated `mv = 1` sizes, and files whose packed streams retain trailing bytes after the closing trailer.

### DR-4522. Older variable-table layout, remaining dimension encodings, and feature parameter bindings

**Question.** What do the eight words after the owner ids of owner tag `5` in a
`Name Manager object` state? What do the
remaining `CLSID_JDim` kind bytes, non-zero tail words,
and diameter-vs-radius indicators encode? What does a `1E`-prefixed relation
formula mean?

**Known.** Section 17 of [solidedge.md](solidedge.md) describes the
`Name Manager object` (owner tags `0` to `3` and `5`, and the older entries
without owners), `Double Value Object` units
and flags, `CLSID_JDim` tail layout, and `Assoc subsystem Standard Relation
implementation` (`0E` expressions and `0M` links from `CLSID_JMembassy`
objects). The payload layout and target resolution of `CLSID_JMembassy` objects
referenced by `0M` relations remain unread; named variables driven by `0M`
relations keep their cached literal value and emit
`parameters.expression-unread`. The owner tag `5` belongs to the distances and
curve fractions of profile planes, and its eight words are not read. An older
table does not state which of its dimensionless values are option codes, so the
decoder transfers them all. Further `CLSID_JDim` forms hold kind byte `9`, a
non-zero `f64` inside the 52-byte tail word-`2` block, a 28-byte zero tail, or an older body without
the `0x01 0x00` tail marker. A `1E`-prefixed relation text with no input
ports (`%>i`) carries no neutral translation. It emits
`parameters.expression-unread` for a named variable and
`sketch.dimension-formula-unread` for a sketch dimension, which refers to a
parameter with the stored value (section 17.3). Section 17.1 lists the feature input slots
that link emitted parameters to typed feature fields. Two-sided asymmetric
cutout second-direction depth (`tag == 2, (2, 342)`), disabled thin-wall
thickness options on solid protrusions and revolutions (`tag == 3, z = 6`),
part-copy scale factors (`JMPartCopyFunction`), reference-plane offset
distances (`ReferencePlaneObject`), `CLSID_JPattern2d` count and spacing
inputs driven by `0M` relations, and contour-flange neutral factor,
deduction, allowance, and start/end angles remain unlinked. Section 5.5 states
the driving state of the sketch dimension forms and the parameters of
formula inputs that are readable sketch dimensions. The points of 22-byte
operands remain open in DR-5496.

**Need.** Change the profile plane distance of one extrusion and compare the
tag `5` words. Save a part with a radial/diameter dimension and change only
diameter vs radius display. Save a part with a
constant `1E`-prefixed relation, a revolve angle, a scale-body factor, and a
two-sided asymmetric finite cutout bound to named variables, and compare the
`Name Manager object`, `CLSID_JDim` header and tail bytes, and relation texts.

### DR-4523. Sketch constraint selector bits and unread profile member classes

**Question.** Which points do keypoint selector bits `0x8`, `0x40`, `0x80` and
`0x200` select, what do non-zero reference entities and rotated reference
directions in `CLSID_JHoriz2d` and `CLSID_JVert2d` mean, how do sketch
relations use the proxy operands that section 5.5 does not read, and how are
`CLSID_JEllipse2d`, `CLSID_JChamferCns2d`, `CLSID_JSlotCns2d`,
`CLSID_JPattern2d` and `CLSID_JPatternCns2d` structured? In the shorter
relation records, which point of a spline or an elliptical arc does a point
number name, which point does it name on the embedded arc or circle of a topology proxy, can a proxy own the point of a
shorter point-on-curve record, and what does the value `4` of an orientation
record state? Which linked curve kind does a link record store for a spline?

**Known.** Section 5.5 defines selector bits `0x1`, `0x2`, `0x4` and `0x20` for
`CLSID_JKeyPoint2d` (46 bytes), `CLSID_JPointOn2d` (34 bytes),
`CLSID_JAlignHz2d` (74 bytes), `CLSID_JAlignVt2d` (74 bytes) and
`CLSID_JIntersect2d` (38 bytes), and for one fixed point of a line, circle, arc
or hole position in `CLSID_JFix2d` (30 bytes). The point number of a hole
position, a sketch point, an elliptical arc or a spline end, and a point number
with the whole-curve selector, are assumptions that charge
`sketch.fixed-point-assumed`. A fixed point with another number or selector
stays unread. Section 5.5 also defines
`CLSID_JColinear2d` (22 bytes) and
`CLSID_JSymmetric2d` (26 bytes, selector `0x0` for lines and `0x4` for
centered curves; selector `0x6` stays unread). Section 5.5 also
states the older named constraint classes at the current record lengths and the
shorter records of older saves, with the point numbers of lines, arcs, circles,
holes and sketch points. A shorter record with another point number, or with a
point number on a spline or an elliptical arc, stays unread. A point number on
the embedded line of a topology proxy has the meaning that it has on a sketch
line. A point number on an embedded arc or circle, and a proxy as the owner of the
point, are assumptions that charge `sketch.projected-operand-assumed`. An 18-byte
orientation record stores `0` or `4` at offset 14 and a 38-byte record can store
`4` at offset 18; the decoder does not use the value. A 46-byte alignment record
has six bytes at offset 24 without a known field. Selector bit `0x200` occurs on
`CLSID_JBspCurve2d` paired with an index word at offset 30. Selector bit `0x40`
selects a `CLSID_JPoint2d` itself. It also occurs with `CLSID_JMTopologyProxy`,
and `0x80` occurs with circular arcs and circles. Selector bit `0x8` occurs on circular entities,
ellipses and holes in alignment records. `CLSID_JEllipse2d` stores 55 bytes
with centre, axis vector and ratio at offsets 10 through 42 and direction at
offset 50, matching `CLSID_JEllipArc2d` without angles, but has not met the
evidence threshold across designs. `CLSID_JMTopologyProxy` operands in sketch
relations carry `0x02 vv 42 02`, `0x02 vv 43 02`, `0x04 vv 41 06`,
`0x04 vv 48 00` (reference planes), `0x04 vv 49 02` (profile curves), `0x06 vv C0 02` (coordinate systems and
profile points), and `0x0e vv 20 00` headers. `CLSID_JOffsetCns2d` records whose
source entries are all `CLSID_JMTopologyProxy` objects carrying one unique
embedded 2D line, circle, arc or spline marker under headers `0x02 vv 42 02`,
`0x02 vv 43 02`, `0x02 vv 47 02`, `0x04 vv 49 02`, `0x04 vv 41 06` or one of the
further headers of section 5.5 resolve to derived sketch
entities (`Project` at zero offset or `Offset` at one uniform non-zero distance, on
either side) when geometrically confirmed; mixed or conflicting records stay unread.
Records whose source entries are all `CLSID_JExtRefObject` objects, with source
kind `1` and the distance zero, resolve to `Project` without this confirmation,
with `sketch.external-projection-unchecked` (section 5.5).
Section 5.5 states the three record lengths, and the `LinkCns` and
`CLSID_JLinkCns2d` records, which link one projected curve to one sketch curve.
A sketch curve with other ends than its projected curve states the shared line
or circle with `sketch.projection-ends-differ`. A sketch spline states the
projection only when its poles and knots are those of the embedded spline; a
trimmed spline has other knots and stays unread. The linked curve kind of a
spline is not known, and the decoder assumes it with
`sketch.projected-operand-assumed` when both curves are splines. The embedded
marker of an elliptical arc is not known, and the value `4` at offset 26 of a
30-byte link has no stated meaning. Coordinate-system proxies (`0x06 vv C0 02`, selector `0x40`), slotted
coordinate-system proxies (`0x02 vv 43 02`, selector `0x1`, header at offset
`16` or `20` with duplicated source slots near its end
matching the identifier after the tag), and perpendicular reference-plane
proxies (`0x04 vv 48 00`, selector `0x20`, legacy offsets `368`/`396` or
slotted header at offset `16` or `20`) whose origins project onto `(0, 0)` of
the sketch frame resolve to `Operand::Frame(PrincipalEntity::Origin)` in
`CLSID_JKeyPoint2d`, `CLSID_JAlignHz2d`, and `CLSID_JAlignVt2d` when
geometrically confirmed; an unlisted slotted `0x02 vv 43 02` coordinate system
at the world origin projects as `Operand::Model(PrincipalEntity::Origin)` when
off the sketch frame origin. Perpendicular reference-plane proxies (`C8 04 vv 48 00`
at offset `16` or `20` with duplicated source-plane slots near
its end) referencing a principal plane or earlier listed datum plane also
resolve to `Operand::Frame(XAxis / YAxis)` or `Operand::Model` in
`CLSID_JColinear2d`, `CLSID_JPointOn2d`, `CLSID_JTangent2d`, and
`CLSID_JDim` when geometrically confirmed. Projected profile-set point proxies
(`0x06 vv C0 02`, selector `0x40`, standard offset `16` or extended offset
`20`, naming a `CLSID_JProfileSet` after the tag and duplicated
`CLSID_JProfile` typed slots near the end, with a unique embedded 2D point
marker) resolve to `Operand::Model` with a point witness in the sketch plane.
Section 5.5 also states the proxies that hold one embedded 2D line, circle, arc
or spline, and how `CLSID_JPointOn2d`, `CLSID_JKeyPoint2d`, `CLSID_JAlignHz2d`,
`CLSID_JAlignVt2d`, `CLSID_JParallel2d`, `CLSID_JPerpendicular2d`,
`CLSID_JTangent2d`, `CLSID_JDim` and the axis of `CLSID_JSymmetric2d` use that
curve. The
neutral IR `Operand::Model` carries no endpoint or keypoint selector, so the
witness point of the pick states the selected point. Edge monikers carry no
structured `TopoName`. The decoder also uses an embedded curve in
`CLSID_JColinear2d`, `CLSID_JConcentric2d`, `CLSID_JEqual2d`,
`CLSID_JIntersect2d` and `CLSID_JFilletCns2d`, as the curve that holds the keypoint of
`CLSID_JPointOn2d`, as a mirrored operand of `CLSID_JSymmetric2d`, as an arc or
a circle with a selected point in `CLSID_JDim`, and as the curve whose selected
point has a distance from a sketch line in a `CLSID_JDim` without a reference
line. These
uses are assumptions with `sketch.projected-operand-assumed`. These proxy
operands stay unread: an embedded spline, except for a keypoint at one of its
ends or on the spline and a tangent at an end that the two curves share; a proxy
without exactly one embedded marker; an embedded curve as the arc of
`CLSID_JFilletCns2d`; a reference plane in `CLSID_JEqual2d` or as a mirrored
operand; a drawn end of a reference plane in `CLSID_JDim`; a hole position in
`CLSID_JTangent2d`; and a relation without a sketch curve. The projected line of
such a tangent relation passes through the centre of the hole, which is not what
tangency states. Its meaning is not known. A perpendicular relation between a
hole and a line has the rule of section 5.5. DR-4524 holds the selector `0x100`
on an arc or a circle. A `CLSID_JKeyPoint2d` that joins this selector to a point
of a proxy, or that has it on a proxy, stays unread. Relations
with a null (`0`) operand also stay unread. A shorter relation record uses the
embedded curve of a proxy operand by the same rules. `CLSID_JChamferCns2d` (54 bytes) stores three
curve identifiers at offsets 8, 12 and 16 and two `f64` distances at offsets 32
and 40.

**Need.** Save a base sketch with one spline, one circle, one arc, one full
ellipse, two lines and a mirror axis. Save one variant per change: attach a
line end to a spline interior point; attach a line end to a circle quadrant
point; rotate the sketch coordinate system and place a horizontal constraint;
place a collinear constraint on a model edge, a concentric constraint on a
circular model edge, and a point constraint on a spline model edge; project a
spline model edge, then trim the sketch spline and link another one; place a
chamfer constraint between two lines; fix the centre of a hole, the end of a
spline and the end of an elliptical arc. Compare the changed selector words,
reference direction vectors, proxy headers and operand identifiers. In an
older save with the shorter relation records, attach a line end to each end of
a spline and of an elliptical arc, and make a line horizontal by each available
command. Compare the point numbers and the value at offset 14. Extend the
neutral IR if a selected model-edge keypoint must be stated apart from the
witness of its pick.

### DR-6416. Stored geometry of an external sketch source

**Question.** Which geometry does a `CLSID_JExtRefObject` store when it is the
source of a projected sketch curve, in which coordinates, and where does it state
the document and the occurrence of the source?

**Known.** A `CLSID_JOffsetCns2d` record with source kind `1` and the distance
zero names the object as the source of a line, a circle or an arc of the sketch
(§5.5). The `u32` at offset 16 of the object names a `CLSID_JReverseSite`
object. The older form of the link names a `CLSID_JInterPartNode` object with
the `u32` at offset 20. The object holds no embedded 2D line, circle or arc
marker of §5.5. An object of this class that limits a key-point extent holds one
point record and three texts for the source document and two occurrences (§6.2).
The decoder states the sketch curve as a projection and charges
`sketch.external-projection-unchecked`. It does not read the geometry or the
texts of the object.

**Need.** In an assembly, edit one part in place and include a straight edge of
another part in a sketch. Save variants with a circular edge, an arc edge and an
edge trimmed after the inclusion, and with the other part moved by a known
distance. Compare the bytes after the link fields with the edge in the
coordinates of the sketch, of each part and of the assembly, and compare the
texts at the end of the object with the document and occurrence names.

### DR-5922. Fifth byte of a topology proxy tag in older saves

**Question.** What does the fifth byte of a topology proxy tag state in older
saves, and from which save version does it belong to the tag? Which moniker nodes
and which source slots does a proxy with a variant byte below `0x80` have?

**Known.** The tag of a `CLSID_JMTopologyProxy` is `C8`, a kind byte, a variant
byte and two more bytes (§5.5, §7.6). Newer saves store one fifth byte for each
tag, except that `C8 04 vv 49` has `02` or `00`. Older saves store `FF` after
`C8 02 vv 42`, `C8 02 vv 46` and `C8 0B vv 07`, one of `01`, `02` and `03` after
`C8 04 vv 48`, and `01` after `C8 04 vv 49`. These proxies hold one embedded 2D
curve in sketch coordinates in the same form as the newer ones. Sketch relations
and dimensions name them. The decoder
reads the curve with `sketch.proxy-tag-assumed`. It does not read the byte.
Older saves also store the variant byte `00` with the kinds `04` and `0B`, and `01`
with the kind `02`. The embedded curve has the same form there, and the decoder
reads it with the same loss code. It does not read the nodes and the source slots
of these variants, so a plane or a coordinate system stays unresolved.

**Need.** Save one sketch with a point on a projected model edge, on a reference
plane and on a curve of another sketch in an older version, and save it again in
a newer version. Then change only the selected plane, and only the selected
edge, in the older version. Compare the five tag bytes and the embedded curves.

### DR-4524. Sketch dimension angle sectors and remaining dimension kinds

**Question.** Which field encodes the angular sector of a sketch `CLSID_JDim`
dimension of kind `3`, what does a nonzero reference word mean in such a
dimension with one operand, does its axis bit apply at the count offsets `140`,
`136`, `120` and `104`, what do linear
orientation bits `0x05` equal to `0x05` in byte 11 mean, does the keypoint
selector `0x100` on an arc or a circle always name an extreme point, which field
tells the side of that point, what does `0x100` select on a spline, does byte 15 state
the driving state of a diameter in kind `5` and without a trailing value, what does
each of bit `0x80` of byte 11 and byte 12 equal to `1` mean without the other, and how should
concentric radial differences, and hole diameters that no hole step states, be
represented in the neutral IR?

**Known.** Section 5.5 defines the operand list, axis flags and value offsets
for kinds `1`, `2`, `3`, `4` and `5`. Kind `3` stores the displayed angle in
radians, which can equal the minor, supplementary or reflex angle between the
two lines; byte 11 varies across those cases without a settled bit assignment.
With one operand, the angle is between a sketch line and a sketch axis, and bit
`0x04` of byte 11 selects the axis: set for y, clear for x (section 5.5). This
is settled at the count offsets `144`, `124`, `112`, `100`, `92` and `88` with a
zero reference word. The bits `0x08`, `0x10` and `0x20` of byte 11 differ
between records with one operand, and no sector rule for them is known. With a
nonzero reference word, the value agrees with neither axis. That dimension stays
unread, as does each dimension with one operand at the other count offsets.
Kinds `4` and `5` on `CLSID_JHole2d` (99 bytes) store the hole radius at offset
66 of the hole object as the header value, and twice that radius in the trailing
value block. The bore diameter of the hole step states this size, and the
dimension then adds no constraint and no loss (section 5.5). The dimension stays
unread when no hole step uses the hole position, when the step states no bore
diameter, or when the values do not agree. The neutral IR
`SketchRelation::Radial` refuses a `Point` entity, so the sketch cannot state
such a diameter. A radial difference (offset 12 equal to `1` and bit
`0x80` of offset 11 set) measures `|r1 - r2|` of two concentric arcs (section
5.5). The neutral IR accepts a `Distance` between two circles, but it defines no
measure for it, and the check of a solved sketch does not compare its value. The
dimension stays unread until the neutral IR defines that measure. A record with
bit `0x80` set and offset 12 equal to `0`, or with offset 12 equal to `1` and bit
`0x80` clear, also stays unread, because the meaning of its value is not known. DR-6415 holds kind `9`. Bit `0x01` of byte
15 tells whether the header value of a diameter is the radius. This agrees with the trailing value of kind
`4`, where few records have the bit clear. It is inferred for kind `5` and for
records without a trailing value (`parameters.diameter-assumed`). The keypoint
selector `0x100` occurs on an arc in a vertical dimension whose value is the
distance to the height of the arc centre, and in a `CLSID_JKeyPoint2d` object
whose other point is at the centre x plus or minus the radius. The decoder reads
it as an extreme point of the arc or the circle with
`sketch.extreme-point-assumed` (section 5.5). A shared point at an extreme point in
the y direction and a horizontal dimension to such a point have not been seen. A
named `Name Manager object` entry links to a profile `CLSID_JDim` by its object
identifier, and the decoder binds matching sketch dimension constraints to
those parameters.

**Need.** Save a base sketch with two intersecting lines and one circle. Save
one variant for each angular sector placement (minor, supplementary and reflex)
without moving the lines. Save the same variants for the angle between one line
and each sketch axis. Save a copy with a hole diameter dimension and a
diagonal linear dimension whose orientation bits are `0x05`. Save a copy with a
line start on each of the four quadrants of a circle, and one with a horizontal and
a vertical dimension to a quadrant. Save a copy with a
dimension between an arc and a projected curve that sets bit `0x80`. Save a copy
with a radius and a diameter display of the circle in kind `5`. Compare the header
bytes, operand entries and trailing value block.

### DR-6415. Meaning of sketch dimension kind `9`

**Question.** Does a sketch `CLSID_JDim` of kind `9` without a trailing value
state the doubled distance?

**Known.** Kind `9` occurs between a reference plane seen edge-on and a sketch
line. The word eight bytes after the last operand names the plane, and the value
is the perpendicular distance from the plane to the selected point of the sketch
line. The orientation byte is `0x06` or `0x0E`. The trailing value is twice the
header value, so the record states a doubled distance (§5.5). An older record
has no trailing value; the decoder reads it in the same way, with
`sketch.dimension-kind-assumed` for the sketch dimension and
`parameters.doubled-distance-assumed` for its variable (§17.2). A record with a zero reference word has the
orientation byte `0x04` or `0x08` and measures between the two selected points
along that axis.

**Need.** Save a sketch with a linear dimension from a reference plane to a line
end. Save variants with the same operands and a symmetric diameter dimension,
and with the half and the full display of that dimension. Compare the kind byte,
the orientation byte, the reference word and the trailing value.

### DR-4527. Thread feature pitch, hand, modeled state, and direction code

**Question.** Where does a `JMThreadFunction` store thread pitch, hand, modeled flag, and the meaning of its direction `Double Value Object`?

**Known.** Section 7.2 states the face, start, depth, and `CLSID_JMHolePropData` (type `5`) slots of `JMThreadFunction`, including the `u32` thread-kind word (`0` internal, `1` external) that selects `D1` or `d3` as `minor_diameter`, major, internal minor, and external minor diameters, designation, optional standard name, and blind/full mode word at offset `88`. The decoder emits `FeatureOperation::Thread` and charges `feature.thread-assumed`. Stored direction objects carry `29.0`, and pitch has no single fixed offset across thread objects.

**Need.** Save paired parts changing only thread pitch, left/right hand, physical vs cosmetic thread, and thread direction. Compare the `JMThreadFunction` slots and `CLSID_JMHolePropData` tail.

### DR-4528. User coordinate system construction constraints

**Question.** Which rules apply the world rotation, translation, mode, and parent slots of a listed `CLSID_JMCoordinateSystem`?

**Known.** Section 8.2 states the stored right-handed orthonormal world transform at offset 1727 and the typed scalar and parent target slots after `JMCoordinateSystemAssocFunction\0`. The Euler angles (`Rz(az) * Ry(ay) * Rx(ax)`) and origin coordinates match the stored world transform even when the parent is a rotated or translated coordinate system. The decoder states `DatumElement::Frame` at the stored world frame, retains the parent, angles, offsets, and mode as native options, and charges `feature.csys-construction-assumed`.

**Need.** Save user coordinate systems parented to a base plane, a rotated coordinate system, and a model feature, changing one angle, translation, or mode value per copy. Compare the transform and scalar slots against the parent placement.

### DR-4529. Draft and move-face pull direction, sign, and mode codes

**Question.** Which fields select the pull direction and angle sign of `JMAddDraftAssocFuntionEx`, and the translation sign, reference role, and mode codes of `SEMoveFaceAssocFunction`?

**Known.** Section 7.8 states the face, angle, mode, and neutral-plane slots of `JMAddDraftAssocFuntionEx` and the face, reference, distance, and mode slots of `SEMoveFaceAssocFunction`. Nonzero move-face distances agree with both `+normal` and `-normal` depending on the feature (`mode-4` differs between the two signs, but the sign rule is not yet settled). The decoder emits `Draft` with `feature.draft-assumed` and `MoveFaces` with `TransformStep::Native`, unstated members, and `feature.move-face-assumed`.

**Need.** Save paired parts changing only draft pull direction, draft angle sign, draft mode, move-face distance sign, move-face pivot/target reference, and live-rule/mode options. Compare the function slots and resulting face geometry.

### DR-4530. Suppression bit for sketch, construction, coordinate-system, and plane objects

**Question.** Which state-word bit marks a listed `CLSID_JProfile`, `CLSID_JMConstruction`, `CLSID_JMCoordinateSystem`, or `ReferencePlaneObject` as suppressed?

**Known.** Section 4.2 defines bit `0x10` of the offset-8 state word on `CLSID_JMPart`. The offset-12 word on `CLSID_JMConstruction`, `CLSID_JMCoordinateSystem`, and `CLSID_SERegionProfile` shares the `0x0500xxxx` shape, but no object sets bit `0x10`. The decoder reads that bit of a construction as its suppressed state with `feature.construction-state-assumed` (§12.1). Listed `ReferencePlaneObject` entries never set bit `0x10` at offset 8; an unlisted plane referenced by the local plane owner and a sketch sets `0x10` inconclusively. For `CLSID_JProfile`, comparing listed profiles with suppressed `CLSID_JMPart` features finds no suppression flag in the feature navigator (pre-name lists hold owner objects; entry link words are `0` for both suppressed parts and listed profiles), `CLSID_JMPartOwner`, `PartsLiteData`, `Part Graphic Support Object`, `Name Manager object`, or `CLSID_JProfileSet`. `CLSID_JProfile` stores zero at offset 8 with no `JM*` header marker or `0x0500xxxx` state word, and carries an unexplained `u32` flags word at offset 22 (varying bits include `0x1`, `0x20`, and `0x200000`), so its suppression state remains unconfirmed and it keeps `feature.suppression-unread`.

**Need.** Save paired documents toggling suppression (where supported) and visibility on a listed sketch, a listed construction surface, a listed user coordinate system, and a listed reference plane. Compare the offset-8 and offset-12 state words, `CLSID_JProfile` offset 22, and `CLSID_JProfileSet` against the baseline.

### DR-4531. Lofted cutout options and proxy section references

**Question.** Which cutout-specific options does `JMLoftedCutoutFunction` store beyond the protrusion layout of §5.3, and how does a loft section `CLSID_JMTopologyProxy` reference the feature that created its edges?

**Known.** `JMLoftedCutoutFunction` shares the section list header, section entry stride, extent slots, and guide list of `JMLoftedProtrusionFunction`. The decoder reads it with a cut boolean and charges `feature.loft-cutout-assumed`. A loft section slot can name a `CLSID_JMTopologyProxy` holding stored edge geometry (§7.6); the decoder reads those edge records without linking to a creating feature and charges `feature.loft-proxy-section-assumed`.

**Need.** Save paired parts with lofted protrusions and cutouts toggling guide curves, tangency, open/closed extents, and section order, plus a loft built from edges of an earlier feature after modifying that parent feature.

### DR-4532. Helical cutout options and axis-length fallback

**Question.** Which cutout-specific options does `JMHelixCutoutFunction` store beyond `JMHelixProtrusionFunction` (§6.5), and which parameter combinations store zero in the height slot while writing the span to `CLSID_JMRefAxis` offset 69?

**Known.** `JMHelixCutoutFunction` shares the slots of `JMHelixProtrusionFunction` and reads with a cut boolean under `feature.helix-cutout-assumed`. When stored height is zero, `CLSID_JMRefAxis` offset 69 stores a positive finite length in metres that supplies the missing height. The thin-wall slots at offsets 636 to 716 are preceded by the 5-entry list header `(0x80000010, 5, 0x80000000)` at offset 624.

**Need.** Save paired parts with helical cutouts varying start end, hand, pitch, turns, taper, and thin-wall controls, plus helical protrusions defined by pitch and axis length or turns and axis length.

### DR-4533. Sheet-metal tab attachment and side codes

**Question.** Which additional slots does `JMTabFunction` store for attachment edges, side codes, and multi-profile tabs?

**Known.** `JMTabFunction` uses a counted profile list header at name end + 60, a side `Double Value Object` at `100 + 20 * (n - 1)`, and a thickness `Double Value Object` at `128 + 20 * (n - 1)` (swapped relative to `JMBaseTabFunction`). Both stored side values `1` and `2` occur on walls whose material lies against the profile normal, so the side mapping is not settled. The decoder states `SheetMetalKind::Wall` with `side` unstated, retains the raw side scalar as native option `solidedge:tab_side_code`, and charges `sheet-metal.tab-assumed`.

**Need.** Save a sheet-metal part with separate tabs flipping normal side, changing thickness, and using multiple profiles in one tab. Compare the slots after the profile list.

### DR-4534. Inserted bend zone, fixed side, line face, and option codes

**Question.** What do the `Double Value Object` codes at name end + 124, + 152, + 180, and + 284 of `JMInsertBendFunction` encode, and which fields store fixed side, bend zone, and bend line face?

**Known.** `JMInsertBendFunction` stores a single-slot profile with one `CLSID_JLine2d` at +68, thickness at +96, inside radius at +208, deflection angle (`CLSID_JDim`) at +236, neutral factor at +264, and an unread scalar at +284. The decoder states `SheetMetalKind::Bend` with `RadiusSide::Inside`, retains the remaining read scalars as native options, and charges `sheet-metal.insert-bend-assumed`.

**Need.** Save paired sheet-metal parts with inserted bends toggling bend side, fixed side, material inside/outside, bend angle, bend radius, and neutral factor. Compare the scalar slots at +124, +152, +180, +264, and +284.

### DR-4535. 3D sketch member types and constraints

**Question.** What are the layouts of `CLSID_JPointCollection`, `CLSID_JMSketch3DConstraint`, and non-line curve members inside `CLSID_JMSketch3D`?

**Known.** `JMSketch3DFeatureRecompute` stores its `CLSID_JMSketch3D` object at name end + 96 (single-slot header at +88). `CLSID_JMSketch3D` holds member count `n` at offset 20, a `ceil(n / 8)`-byte bitmap at offset 24, and `n` `u32` member identifiers after the bitmap. `CLSID_JLine` stores kind `3` at offset 8, start point at 9, unit direction at 33, start parameter at 57, and positive length at 65. Other members stay unstated with `feature.spatial-sketch-assumed`.

**Need.** Save paired 3D sketches adding one arc, spline, point collection, and constraint at a time, and inspect the member records and bitmap bits.

### DR-4536. Curve-by-table point set parameterization and coordinate frame

**Question.** How does `JMCurveByTableFeatureAssocFunc` encode curve parameterization, end conditions, closure rules, and the transform from its `CLSID_JMCoordinateSystem` slot?

**Known.** `JMCurveByTableFeatureAssocFunc` stores a `CLSID_JPointSet` at name end + 68 and a `CLSID_JMCoordinateSystem` at +96. `CLSID_JPointSet` stores point count `n` at offset 408 and `n` model-space `f64[3]` points in metres from offset 412. The decoder states `CurveDefinition::Spline` through those points, drops a repeated closing point when distance is at most `1e-6` mm, keeps the coordinate-system identifier as a native option, and charges `feature.curve-by-table-assumed`.

**Need.** Save paired table-driven curves changing open vs closed state, periodic end conditions, and a rotated or translated coordinate system. Compare `CLSID_JPointSet` offsets 0 to 407 and the trailing 84 bytes after the point list.

### DR-4537. Threaded hole unit indicator and thread depth convention

**Question.** Which field in `CLSID_JMHolePropData` specifies the length unit of the inline thread diameters and offset-92 thread depth when the threaded flag at offset 80 is `1` and hole type is not `3`?

**Known.** Section 7.2 states that `CLSID_JMHolePropData` offsets `12`, `20`, `28`, and `72` stay in metres even in inch documents, whereas the offset-92 thread depth and inline thread triple (`major`, `internal_minor`, `minor`) follow the thread table unit (`DIN Metric` in millimetres, `ANSI Inch` in inches). The offset-88 mode word differs (`0` vs `1`) across saved parts and does not reliably separate unit conventions on its own. The decoder scales by `25.4` when the standard string contains `Inch` and keeps `1.0` otherwise, and states offset 92 with the same scale as a blind length with `feature.thread-depth-assumed`.

**Need.** Save paired metric and inch parts with tapped holes in both solid and sheet-metal documents, varying thread size, standard, blind vs full thread depth, and cosmetic thread display. Compare offset 80, offset 88, offset 92, and the inline thread block.

### DR-4538. Helix hand value `1`

**Question.** Does helix hand value `1` at name end + `268` produce a left-handed helix (`Hand::Left`) in saved solid bodies?

**Known.** Section 6.5 states that hand value `2` produces a right-handed helix (`Hand::Right`) along the advance direction for both start-end values (`29` and `30`), confirmed against helical edges and surfaces of saved solid bodies. Hand value `1` is unverified against a saved body; the decoder maps it to `Hand::Left` by symmetry and charges `feature.helix-hand-assumed`.

**Need.** Save paired helical protrusion parts with identical axis, profile, start-end, height, pitch, and turns, setting hand to `2` in one copy and `1` in the other. Compare the hand slot and the rotation sense of the solid helical edges.

### DR-4539. Roundable-edge selectors, `0x02 93 46 06` edge monikers, and non-full-turn circular patterns

**Question.** What exact selection rule do `SEGetRoundableEdgeSeq` and `JMGetRoundableEdgesOfFace2` encode, how does `0x02 vv 46 06` frame its pair lists, what turning direction do partial clockwise circular patterns follow, and what occurrence order do two-run linear and partial clockwise circular `JMSmartPatternFunction` groups use for their result groups?

**Known.** Section 7.6 emits `Picks::Rule` with G1 propagation for `SEGetSmoothEdgeSeq` proxies over `0x02 vv 42 02` start edges. `SEGetRoundableEdgeSeq` wraps `0x02 vv 42 02` or `0x02 vv 46 02` start edges with flag bytes `01 01` and can turn sharp corners, so it is not G1 propagation. `JMGetRoundableEdgesOfFace2` wraps one `0x01 vv 42 02` face moniker with flag bytes `01 01` and can omit edges of that face, so it is not `SelectionRule::Of` over all edges of the face. Both keep `Picks::Named` with their geometry witnesses. An edge moniker variant uses prefix `0x02 vv 46 06` instead of `0x02 vv 46 02` and leaves its header unframed. Section 8.1 uses the `CLSID_JArc2d` direction byte (§5.2) to order full-turn circular `JMSmartPatternFunction` result groups; partial clockwise circular and two-run linear `JMSmartPatternFunction` groups emit `TopoName::Generated` for the pattern feature without guessing an instance index. For full-turn circular patterns, the `CLSID_JArc2d` endpoints on `JMFastPatternFunction`, `JMBodyPatternFunction`, and `JMSmartPatternFunction` arcs step a constant small gap along the stored direction (`1` counter-clockwise, `0` clockwise), which does not distinguish turning directions on the resulting solid. Because no partial clockwise circular pattern is confirmed against a solid, the decoder keeps counter-clockwise turns about the profile normal for partial circular patterns with direction byte `0` (`count > 1`, `count * step` more than `1e-4` rad from a full turn) and charges `feature.pattern-sense-assumed` for `JMFastPatternFunction`, `JMBodyPatternFunction`, and `JMSmartPatternFunction`. Assembly circular patterns (§9.14) keep their layout native with explicit per-copy placements.

**Need.** Save a part with a round using `SEGetRoundableEdgeSeq` across a sharp corner and a round using `JMGetRoundableEdgesOfFace2` on a face with both sharp and tangent edges; parts with partial clockwise circular patterns using `JMFastPatternFunction`, `JMBodyPatternFunction`, and `JMSmartPatternFunction`; a part with a two-run linear smart pattern; and a part storing a `0x02 vv 46 06` edge moniker. Compare the proxy headers, `CLSID_JArc2d` direction bytes and endpoints, solid instance positions, result-group occurrence names, and geometry witnesses.

### DR-4540. Empty `JMFastMirrorFunction` seed lists and per-face copy identity in fast patterns and fast mirrors

**Question.** What creates a `JMFastMirrorFunction` carrier whose seed list header carries count `0` and mark `0x10`, and do the bytes following the seed list in `JMFastMirrorFunction` or `JMFastPatternFunction` carriers encode any per-face seed or copy mapping?

**Known.** Section 8.1 states the `JMFastMirrorFunction` seed list at function-name end `+ 88` and the `JMFastPatternFunction` seed list at `+ 116` (header `0x80000010`, `u32` count, mark `0x80000000` or `0x10` when count is zero, entries at stride `20`). When count is `0` with mark `0x10`, the wrapper group slot still names an earlier feature, while the carrier stores no seed and the feature leaves no surviving faces; the decoder refuses the empty list with `feature.pattern-unread`. For multi-seed `JMFastMirrorFunction` and `JMFastPatternFunction` carriers, `SolidEdge/MNKR_ATTR_CID` names only the carrier object and `MONIKER/MONIKER_DATA_ATTRIB` carries only the body GUID index and creation-order face index, so faces emit `TopoName::Generated` and the document charges `face.pattern-copy-unstated` (§12.1).

**Need.** Save a part with a multi-seed fast mirror and a multi-seed fast pattern, then delete the sole mirrored seed in a copy (leaving an empty fast mirror if retained) and compare the carrier seed list, trailing carrier bytes, and `SolidEdge/MNKR_ATTR_CID` and `MONIKER/MONIKER_DATA_ATTRIB` face attributes.

### DR-5494. Stored result of an older feature

**Question.** Which listed faces close an open profile when the protrusion
creates a closing face? Does the box at the end of an older feature object
enclose the body after that feature when the part has several bodies? What
selects the long or short box form? Where do current feature classes store
these results?

**Known.** The older `PartObject` class can hold face geometry records with a
`u32` count 9 bytes before the first geometry class identifier (§6.7). A finite
protrusion can list one face per profile curve and two end faces. A partial
revolution has two ends, and a full revolution has none. Equality with this
count is read as closure by earlier faces, with
`feature.open-profile-closure-assumed`. The object can end with two `f64[3]`
box corners in metres. A long 84-byte form has a 12-byte prefix
`00 00 00 00 88 00 00 0b 00 00 00 00` and a 24-byte zero suffix. A short
64-byte form has a 12-byte zero prefix and a four-byte zero suffix. The box is
read as the body box after the feature, with `feature.body-box-assumed`.

**Need.** Save an open protrusion that ends on the earlier body, then move an
end outside that body so that a new face closes it. Compare the face list and
the stored profile side. Save an older part with two separate bodies and a
suppressed intermediate feature. Compare each feature box with each body at
its rollback position. Save the same open protrusion in older and current
versions and compare the feature records.

### DR-5495. Mirror of a fast pattern about other planes

**Question.** Where does a mirror of only a fast pattern place its occurrences when the mirror plane does not contain the profile normal or the circular pattern axis?

**Known.** Section 8.2 states the two readings selected by the copied carrier seed list. A second pattern of the original seeds has reflected linear directions or reversed circular pitch. This reading requires the plane to contain the profile normal and the circular axis. A mirror image of a circular pattern, or of a pattern whose profile normal is outside the plane, uses `feature.mirror-layout-assumed`.

**Need.** Save a circular fast pattern and a mirror of only the pattern about a plane parallel to its axis at a distance from it. Save a rectangular fast pattern and a mirror about an oblique plane. Save each again with the original seed also selected. Compare the copy seed lists, occurrence positions, and STEP geometry.

### DR-5493. Second protrusion extent and headed hole side

**Question.** Do protrusions use the second extent slots of cutouts, and what
solid does a headed hole with side `3` remove?

**Known.** A cutout stores a second extent kind, opposite side and finite
depth at name-end +352, +380 and +408, with the profile shift of §6.1.
A hole stores its side at name-end +236. The decoder reads a protrusion with
these second-extent slots with `feature.second-extent-assumed`. It keeps the
stored extent of a headed side-3 hole against the normal with
`feature.hole-side-assumed`.

**Need.** Save a protrusion with a finite depth on each side, then change only
the second depth. Compare the three second-extent slots. Save a counterbore
and a countersink with their profile plane inside material and each available
side control. Compare the side slots and the removed material.

### DR-5237. Edge sets of a chamfer with two sizes

**Question.** Where does a chamfer of type `42` or `43` with several edge sets store its reference faces, its second setback and its angle?

**Known.** A chamfer of type `41` stores its edge sets 20 bytes apart and one setback after them (§7.4).

**Need.** Save a chamfer of each of the two types with one edge set, with two and with three, with a different reference face for each set.

### DR-5491. Lofted flange operands

**Question.** Which side and bend options do the five lofted flange slots select?

**Known.** Five object slots follow the section list. They hold two positive
lengths, a side value between the lengths, a finite factor and a whole-number
code. Their order is read as thickness, side, inside bend radius, neutral factor
and option code. Side 1 is read as the left of the open section walk.

**Need.** Save a lofted flange between two open line chains. Use different
thickness and radius values. Change thickness, radius, side, factor and bend
method separately. Compare the slots and the resulting sheet surfaces.

### DR-5492. Lofted construction surface end operands

**Question.** What do the end values and the operand lists after them select?

**Known.** End-kind slots are 112 and 140 bytes after the function name plus
20 bytes per section. Value slots are at 168 and 236 with the same shift.
Each value slot precedes an operand list and a one-entry value list. End kinds
44 and 47 are read as open and closed. End values stay native real options.

**Need.** Save a lofted surface between two section sketches. Change each end
condition and its value separately. Add one guide curve, then close the loft.
Compare the operand lists, values and resulting sheet surfaces.

### DR-5496. State and selectors of shorter sketch dimensions

**Question.** Does the point index `2` of a sketch dimension with 22-byte operands
name a line midpoint and an arc end? When does a record with the count at offset 112 use the point
index at entry offset 18, and when the keypoint selector at entry offset 26?
Does the word eight bytes after the last operand name a reference line in a
dimension of kind `1` between two sketch curves with the count at offset 144,
124 or 100? Does bit `0x01` at header offset 15 state the driving state in the
records with the count at offset 92 or 88?

**Known.** The operand count is a `u32` at offset 92 for 30-byte operands and
at offset 88 for 22-byte operands. Each operand starts with a `u32` curve
identifier. The measured `f64` is 16 bytes after the last operand. In the
records with the count at 92 or 88, bit `0x01` at header offset 15 is read as
the driving state with `sketch.dimension-driving-assumed`. A 30-byte operand
stores the keypoint selector at entry offset 26. A 22-byte operand stores a
point index at entry offset 18 with the meaning of the index at the count offset
112. The indices `0` and `1` occur in this form, on lines and hole positions. The
decoder reads index `2` only when the saved geometry gives the value, with
`sketch.dimension-points-assumed`. For the count at offset 112, the
decoder tries the point indices first and uses the selectors only if the indices
do not give the stored value. If both give it at different points, the decoder
charges `sketch.dimension-points-assumed`. With a projected curve as an operand,
the decoder tries the selectors first. At the count offsets 144, 124 and 100, as
at 112, 92 and 88, the word eight bytes after the last operand names a reference
line. This is known for a dimension to a projected curve and for kind `9`. For
a dimension of kind `1` between two sketch curves with the count at 144, 124 or
100, the decoder uses the word only if no other rule gives the stored value,
with `sketch.dimension-reference-assumed`.

**Need.** Save a sketch with a linear dimension to a line midpoint and one to an
arc end in the 22-byte form. Save a two-point linear dimension
with the count at offset 112, change only the selected point and compare the full
record with an unchanged second save. Save a
point-to-line dimension between two sketch lines with the count at offset 100,
and one with the count at offset 144. Save one driving and one
driven diameter dimension with the count at offset 92, and the same pair with
the count at offset 88.

### DR-5426. `Attachments` stream of a drawing

**Question.** Does a drawing store the root stream `Attachments`, and does it hold the site records of an assembly?

**Known.** An assembly stores the stream (§9.3). The decoder asks for the stream in each document type and accepts its absence, so a drawing view whose link does not read states a definition without a path when the stream is absent.

**Need.** Save a drawing with views of two model documents and compare its root streams with those of an assembly of the same documents.
