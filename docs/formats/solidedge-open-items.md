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

**Known.** A swept surface stores a `section` curve, a unit `sweep` direction, and `scale`. With a null `scale` the sweep parameter is the distance along the direction. Under [`parasolid.md`](parasolid.md) §6.1 and open item "SWEPT_SURF scale" in [`parasolid-open-items.md`](parasolid-open-items.md), a finite `scale` reads as a linear sweep along `sweep` at unit parameter speed; the Solid Edge decoder applies that reading and charges `surface.swept-scale-assumed`.

**Need.** A Solid Edge part whose swept face stores a non-null `scale`, with its edge or pcurve parameters along the sweep.

**Note.** In the documents read, a sweep whose section scales along a straight path, by the sweep scale option or by a straight or arc guide curve, stores its side faces as planes or B-surfaces, and a section that becomes non-circular under a body scale gives swept surfaces with a null `scale`. None of these documents has a swept surface with a stated `scale`.

### DR-1017. Group feature kind and feature operands

**Question.** Which field separates a mirror copy from a pattern in a `CLSID_JMGroup` feature, where do functions outside §5.3 and `CLSID_JMGroup` features store their profiles, and where do swept, lofted, hole, round, chamfer and thin-wall features store their operands?

**Known.** A `CLSID_JMGroup` object has a different layout from a `CLSID_JMPart` object after its frame. A `CLSID_JMPart` object stores its function name at the position in §4.2. The profile positions for the nine functions in §5.3 are settled. Extruded and revolved features store their parameters in the slots of §6.1. Swept and lofted features store their first profile at the §5.3 position. The profile object stores its own frame and a plane identifier. The plane class and equality of its origin, `A` and `B` with the profile frame are unverified.

**Need.** Save mirror and pattern documents with one parameter changed. Save features with functions outside §5.3 with only the profile changed. Save documents of each other feature kind that differ in one parameter. Compare the feature operands. Save a profile on a moved or rotated plane and compare the profile frame with the referenced plane record.

### DR-1097. Body role values and the position of body records

**Question.** Which role number does a design sheet body or a design wire body carry, what does bit `0x0040` of the flag word of a body entry state, what does the entry ordinal of §13.2 count, and what is the layout of a body record whose byte 3 is not `0x84`?

**Known.** Only the role numbers 86 and 96 occur in the documents read; a sheet-metal body and a design body added after the first carry 86. §13.3 states the field that locates the first body record and the record layout, including the variable tail. In the documents read, the only bit of the flag word that changes with display, style, name, active body, or body type is `0x0800`; bit `0x00100000` is clear when all features of the body are suppressed. The entry ordinal of a part with one body takes the values 1 to 5 as features are added, suppressed, or rolled back. A converted construction body adds a record whose byte 3 is not `0x84`.

**Need.** A part with a design sheet body and a part with a design wire body, a part whose body entry sets bit `0x0040` with a stated cause, and a part with a converted construction body together with the same part before the conversion.

**Note.** A design sheet body and a design wire body cannot be created through the producer's automation interface: converting an open construction surface to a design body produces no model.

### DR-1259. Navigator final state word

**Question.** How does the final word encode saved feature state?

**Known.** The final word follows the counted navigator entry pairs. The proposed reading uses a baseline of non-folder item count plus one, adds following items for suppression, subtracts recompute failures, and retains increments after unsuppression. Its relation to rollback and repeated saves needs confirmation.

**Need.** Save a document with one feature suppressed, move the rollback position, then save each without an edit. Compare the final words before and after unsuppression, repeated suppression, SaveAs and save in place.

### DR-1258. Type declaration relation word

**Question.** Which class relationship does the finite declaration relation word select?

**Known.** The declaration has a sequential index, marker `1`, and a relation word that is `0xFFFF` or finite. Both forms have the same name and trailing-text boundaries. Compact links retain their declaration-index reading. Older-release documents store finite relation words in about one declaration in twenty-three. In assembly documents the word is finite on the `JAsmRefPlane` and `ReferencePlaneObject` declarations once the document holds a user reference plane, and `0xFFFF` before; a second plane, another template or an added face style leaves it unchanged. Its value there equals the index of the `Style Manager` declaration. That declaration has the same index in documents from every assembly and weldment template of one release, so the saves do not separate a declaration index from a fixed code.

**Need.** A document from another release whose `Style Manager` declaration has another index, with and without a user reference plane. Compare the relation word with that index.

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

### DR-1281. Side value 6

**Question.** How does the side value `6` differ from the side value `3`?

**Known.** Both values extend a feature to both sides of the profile plane (§6.2). Cutouts of kind `14` and `16` store value `6`.

**Need.** One cutout through all material to both sides, saved with each of the side options that the Solid Edge user interface gives.

### DR-1023. Swept, lofted and thin-wall operands

**Question.** Where do swept, lofted and thin-wall features store their paths, sections, thicknesses and open faces?

**Known.** Swept and lofted features store their first profile at the §5.3 position. Extruded, revolved, hole, round, chamfer, pattern and mirror features store their parameters as §6 to §8 state.

**Need.** Documents of each of these feature kinds that differ in one parameter.

### DR-1024. Circular pattern sense and mirrors of several seeds

**Question.** Which sense does a circular pattern turn about its axis, and where does a mirror of more than one seed store its plane?

**Known.** Every read circular pattern fills a full turn. Every read mirror has one seed and stores its plane at object offset 329 (§8.2).

**Need.** A circular pattern of three instances 30 degrees apart, and a mirror of two features.

### DR-1015. Feature suppression, rollback and folders

**Question.** Which fields store a feature's suppressed state, the feature-tree rollback position, and the features a folder holds?

**Known.** The feature navigator object lists the features in order (§4.1). A folder is a `CLSID_JMFeatureGroup` entry of the navigator list. In documents without suppressed features and without a rollback, the navigator flag word is `0x08000003` or `0x08800013`.

**Need.** A document saved with one feature suppressed, one saved with the rollback position moved, and a no-edit resave of each.

### DR-1027. Tapped hole with counterbore

**Question.** What does a hole of type `3` that has a counterbore remove, and which field stores the thread depth method?

**Known.** A tapped M6 hole of type `3` with a 12.7 mm by 12.7 mm counterbore stores a tap drill diameter of 5 mm and the thread values of §7.2. Its solid removes about 200 mm³ more than a 5 mm bore with that counterbore. A tapping treatment without a selected thread does not change the stored type: a counterbore hole stores `2` and a plain hole stores `0`. Both store the thread depth at offset 92.

**Need.** A hole with a selected thread and a counterbore, and a copy with another counterbore depth, each with its removed volume. A tapped hole with each thread depth method, saved with the same thread depth.

### DR-1028. Lofted feature operands

**Question.** Where does a lofted feature store its centreline and its ruled option?

**Known.** A lofted feature stores its sections, guide curves and closed option at the §5.3 positions. The slot 112 + 20·`n` bytes after the end of the function name names a `Double Value Object` of value `1`, and the slots 168 + 20·`n` and 196 + 20·`n` name no object, in an open loft, a closed loft and a guided loft.

**Need.** A loft with a centreline, and a ruled loft, each with a copy that changes the option.

**Note.** The Solid Edge automation interface has no argument or member for a ruled loft or a centreline, so a copy cannot be saved from it.

### DR-1034. Flange constants and options

**Question.** Which options set the flange object slots that hold the same value in every stored flange, and which values can the offset kind, the dimension side and the corner relief take?

**Known.** The `Double Value Object` slots at offsets 268, 352 and 460 of §10.3, the constants that follow the relief type, and the zero-valued `CLSID_JDim` that follows them hold the same value in every stored flange. The field that selects the 8-byte header extension of a 563-byte edge proxy (§7.6) is not established.

**Need.** A flange with each offset type, the dimension side, the corner relief option, and a flange of each kind created by the Flange command.

### DR-1102. Member record fields and activation in larger families

**Question.** What do the two words after the occurrence identifier of a replacement entry, the class identifiers of the two blocks, the bytes after the second list before the state word, and the last 3 bytes of a second-list entry state (§9.6)? What selects a later active member when the first record lacks state bit 1 and all later records have state 3? What do the other state bits state?

**Known.** After the exclusion list a count precedes replacement triples and two zero words. Each block starts with `u32` `1` and ends with `u32` `0`. The last 3 bytes of an occurrence entry are zero. The state of each record after the first can be 3 with different members active. State 5 accompanies variable-length data after the occurrence list. `FamilyInfo` and the member table header can retain the first member name across activation changes.

**Need.** Two independent saves with component replacement in different members to check the replacement triples and resolve the two remaining words. Save a family with `FamilyInfo` naming a member other than the first. Vary member population and update controls separately, and compare the trailing data and state bits. Read the active member both before closing and after reopening.

**Conflict.** Activation before save and activation after reopen can differ while `FamilyInfo` retains the first name. The first record's bit 1 alone does not select a unique member in a larger family.
