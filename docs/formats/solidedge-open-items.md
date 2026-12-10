# Solid Edge open items

### DR-1010. Active partition stream and framing

**Question.** How does the document select active partition indices and apply paired delta streams?

**Known.** Primary partitions use `PARASOLID/STREAM<n>.P_B`. Paired `.D_B` streams contain Parasolid delta transmit data.

**Need.** Establish the site-to-partition reference and the saved delta-state selector.

### DR-1011. Governing versions

**Question.** Which outer version fields govern document streams?

**Known.** The root contains `Versions`, `DocVersion2`, and `BuildVersions`. The embedded kernel token selects the Parasolid grammar.

**Need.** Save a part after a change to the document version setting. Compare the outer version record fields and the document stream forms to establish version admission rules.

### DR-1013. Intersection direction without a chart

**Question.** Which native rule fixes intersection-curve parameter direction when the chart supplies no usable direction?

**Known.** An intersection record references two support surfaces and a chart, and carries a sense byte. A chart carries base-parameter, scale, and point fields.

**Need.** Establish chart-null semantics, the effects of support order and support sense, and the native parameter gauge.

### DR-1053. Swept surface with a stated scale

**Question.** What does a stated `scale` of a swept surface (type 67) do to the sweep parameter?

**Known.** A swept surface stores a `section` curve, a unit `sweep` direction, and `scale`. With a null `scale` the sweep parameter is the distance along the direction.

**Need.** A part whose swept face stores a non-null `scale`, with its edge or pcurve parameters along the sweep.

### DR-1017. Group feature kind and feature operands

**Question.** Which field separates a mirror copy from a pattern in a `CLSID_JMGroup` feature, where do functions outside §5.3 and `CLSID_JMGroup` features store their profiles, and where do swept, lofted, hole, round, chamfer and thin-wall features store their operands?

**Known.** A `CLSID_JMGroup` object has a different layout from a `CLSID_JMPart` object after its frame. A `CLSID_JMPart` object stores its function name at the position in §4.2. The profile positions for the nine functions in §5.3 are settled. Extruded and revolved features store their parameters in the slots of §6.1. Swept and lofted features store their first profile at the §5.3 position. The profile object stores its own frame and a plane identifier. The plane class and equality of its origin, `A` and `B` with the profile frame are unverified.

**Need.** Save mirror and pattern documents with one parameter changed. Save features with functions outside §5.3 with only the profile changed. Save documents of each other feature kind that differ in one parameter. Compare the feature operands. Save a profile on a moved or rotated plane and compare the profile frame with the referenced plane record.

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

**Question.** Which layouts store rigid sets, coordinate-system alignment, centre planes, cam and path relations, and which fields select gear modes and point relation states?

**Known.** A point connect relation has class `CLSID_JAsmPointConstraint`, length 62, operand groups at offsets 8 and 17, and flags at offset 30. Each group holds a `u32` occurrence identifier, a `u32` pick identifier and a selector byte. A gear relation has class `CLSID_JAsmGearConstraint`, length 41, occurrence identifiers at offsets 8 and 12, pick identifiers at 16 and 20, ratio value references at 24 and 28, `u32` `1` at 32 and flags at 36. Each ratio reference names a `CLSID_JDoubleValue` with a dimensionless `f64` at offset 8. Rigid sets use `CLSID_SEAssemblyRigidSetConstraint`; coordinate-system alignment uses `CLSID_JAsmCoordinateSystemConstraint`; centre planes use `CLSID_SECenterPlaneConstraint`.

**Need.** For each rigid set, coordinate-system and centre-plane relation, two saves with different operands. For each gear mode, two saves with a changed ratio or sense. A point connect pair with one changed key point and a pair with one changed range limit. Valid cam, path and axial parallel-offset relations with a changed operand or offset.

**Note.** The automation interface rejects the cam, path, axial parallel-offset and non-rotary gear operand combinations used for these controls. A coordinate-origin point target saves with missing geometry; plane and axis targets solve. The interface has no separate fixed, parallel, perpendicular or distance creation methods.

### DR-1258. Type declaration relation word

**Question.** Which class relationship does the finite declaration relation word select?

**Known.** The declaration has a sequential index, marker `1`, and a relation word that is `0xFFFF` or finite. Both forms have the same name and trailing-text boundaries. Compact links retain their declaration-index reading. Older-release documents store finite relation words in about one declaration in twenty-three. In assembly documents the word is finite on the `JAsmRefPlane` and `ReferencePlaneObject` declarations once the document holds a user reference plane, and `0xFFFF` before; a second plane, another template or an added face style leaves it unchanged. Its value there equals the index of the `Style Manager` declaration. That declaration has the same index in documents from every assembly and weldment template of one release, so the saves do not separate a declaration index from a fixed code.

**Need.** A document from another release whose `Style Manager` declaration has another index, with and without a user reference plane. Compare the relation word with that index.
