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

**Known.** The role numbers 86 and 96 are stated in §9.1. Body records and body entries are stated in §9.2 and §9.3. The position of the first body record differs between objects of different content.

**Need.** A part with a design sheet body and a part with a design wire body, and parts with a body in each state that changes bits of the flag word other than `0x0800`.

**Note.** A design sheet body and a design wire body cannot be created through the producer's automation interface: converting an open construction surface to a design body produces no model.

### DR-1258. Type declaration relation word

**Question.** Which class relationship does the finite declaration relation word select?

**Known.** The declaration has a sequential index, marker `1`, and a relation word that is `0xFFFF` or finite. Both forms have the same name and trailing-text boundaries. Compact links retain their declaration-index reading. Older-release documents store finite relation words in about one declaration in twenty-three. In assembly documents the word is finite on the `JAsmRefPlane` and `ReferencePlaneObject` declarations once the document holds a user reference plane, and `0xFFFF` before; a second plane, another template or an added face style leaves it unchanged. Its value there equals the index of the `Style Manager` declaration. That declaration has the same index in documents from every assembly and weldment template of one release, so the saves do not separate a declaration index from a fixed code.

**Need.** A document from another release whose `Style Manager` declaration has another index, with and without a user reference plane. Compare the relation word with that index.
