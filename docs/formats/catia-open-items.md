# CATIA V5 `.CATPart`: Open Items

This document lists the parts of the CATIA V5 `.CATPart` format that we do not know. The specification `catia.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 2. Design intent

### DI-01. Compact schema-program semantics

**Question.** Which productions give each byte of a compact schema program?

**Known.** `catia.md` §7.1 "A legacy schema catalog opens with" defines the program's outer boundary. The program starts with the object records and the display properties of the run (`catia.md` §7.1). A value of an object record stores no length, so more than one reading can close a record. Some runs have an object record that closes with no reading of the grammar. The decoder keeps the records before it, and it reads no display property of such a run. The bytes after the display properties have no assigned meaning. The native identifier candidates do not establish records.

**Need.** The value form that stops an object record: find the value length with which the next records close and agree with their type tokens. A rule that gives the length of each value from the value alone.

**Note.** The catalog opener and the footer tags `4E` and `4D` occur in stored files. The program span is the bytes after `FE FE FE` through the byte before the first complete footer. A plain `CATCatalogManager` string does not establish the opener. Constructed `Foo` fixtures test retention and identifier detection only.

### DI-04. Opaque inline values and unread head bits

**Question.** What roles do the values in opaque childless `7C09` bodies have, and which slots do the lead bits `20` and `80` of a `7C09` head add?

**Known.** `catia.md` §7.3 defines the complete inline self, anchor, and optional value incidences separately from ordinary head roles. It also defines opaque childless-body admission through exact paired entity/object cardinality. Opaque retention does not assign roles to the enclosed values. A resolved anchor field's own owner, class, and root slots remain separate from the inline incidence. The head grammar of §7.3 gives each slot of a lead whose bits are `01`, `02`, `04`, `08`, `10`, and `40`. A head whose lead has bit `20` or `80` assigns no role.

**Need.** An independent schema or behavior check must assign each opaque value's namespace before those values can supply typed fields or neutral dependencies. For the head bits, a save that has a lead with bit `20` or `80`, and a second save in which only the owner of that object changes.

**Note.** Repeated values, adjacent values, and a coincident catalog name do not establish a role for an opaque inline value.

### DI-05. Compact inline schema selectors

**Question.** Which schema entries do the compact inline tokens `F2`, `F0`, `F1`, `69`, and `6A` select?

**Known.** `catia.md` §7.3 "The wide schema tuple is twelve bytes" defines the catalog-resolved wide path. Strict compact object bodies contain the exact tuples `82 F2 F0 82` and `82 69 6A 82`. For the `F2 F0` form, paired inline entity bodies contain `F0 F1` before identity and `F2 F0` after the fixed bridge. These ordered byte equalities do not supply a token-to-name mapping. The associated catalog contains the three wide-path names at different ordinals.

**Need.** We must establish each compact token's selection through an independent schema codebook or a CATIA-authored differential specimen. Name presence and alignment with the wide production do not resolve the compact tokens.

### DI-13. Binding of design-table columns

**Question.** Which forms can the header cells and the value cells of a design table have, and which row is in force where a part has several active tables?

**Known.** `catia.md` §7.3.5 defines the relation, its row number, the layout of its sheet, and the association of its columns. The layout and the bounds of the row number agree in every stored sheet, including the sheets of the hole-standards tables. The headers `<name> (<unit>)`, the decimal comma, and the equality of the row in force and the bound parameters come from one table design. The rows transfer as configurations and `design.table-rows-assumed` counts them. Other tables that bind parameters keep their cells in an external document.

**Need.** We must have parts from other designs, each saved with a copy of the sheet in the part: one table with a header without a unit for a length and an angle, one table with a text column and a Boolean column, and one part with two active tables.

### DI-17. `PRTSketch` and `Sketch` payload roles

**Question.** Which contextual productions assign roles to the remaining atoms and standalone reference vectors in `PRTSketch` and `Sketch` fields?

**Known.** A `Sketch` or `PRTSketch` field class alone does not establish a sketch instance. A compact entity definition that selects `PRTSketch` and then `Sketch` is a sketch instance, and so is an early `Sketch` record that selects its support. Its native record is the entity's design object, or the paired object record when the graph holds none, and the `_FtrList` list of the paired object record is the roster. `2DPoint`, `2DCstPoint`, `2DLine`, `2DCircle`, `2DEllipse`, and `2DPolyline` members of that roster transfer sketch-coordinate curves, and a `2DSplineCurve` transfers through its control points. A roster can also hold `2DFrozenSpline`, `2DConnectCurve`, `2DOffsetCurve`, `2DParabola`, `2DCstPoint_Tangent`, `2DUnspec`, `2DDatum`, and `2DOutput` members. Those classes stay native. A `2DPoint`, `2DLine`, or `2DCircle` member without the property `DataBloc` stores no coordinates; it occurs in the sketch of a pattern copy, which does not transfer (`catia.md` §7.3.3). A `2DDatum` member selects a record of another document. The elements of a set of projected elements transfer as derived curves, except those of the `DataType` 24 and 31, which hold three reals. Standalone runs retain separate native incidences, including count-coherent runs and targets repeated from the roster. A class name or count-complete list alone does not assign sketch identity or geometry.

**Need.** We must identify complete contextual productions before assigning neutral roles to the remaining atoms, standalone vectors, and unread roster curve classes.

### DI-18. Bounds and tolerance of a parameter

**Question.** Which neutral dimension or constraint does the `Tolerance` property of a parameter qualify?

**Known.** `catia.md` §7.3 "Two properties (§7.3.3) of a lead-`2` parameter bound its value" defines the `Tolerance` and `Range` lists of a parameter. The `Tolerance` list of a parameter is empty, `[0.0, 0.0]`, or holds a lower and an upper deviation in the parameter's stored unit. A parameter with deviations can be the value of a `ConstraintDYS` dimension or a scalar of a feature. The property does not name a drawing or a product-manufacturing-information object. The decoder transfers `Range` as native domain options (`catia:minimum`, `catia:maximum`, `catia:minimum_excluded`, `catia:maximum_excluded`, or `catia:range` when its length is not four) under `history.parameter-domains-native`. The decoder transfers a finite `Tolerance` pair `[lower, upper]` with `lower < upper` on a quantity parameter as neutral `Tolerance::Deviations` in canonical units (converting stored degrees to radians for `ANGLE`), leaves a reversed or equal nonzero pair of that kind native under `catia:lower_deviation` and `catia:upper_deviation`, and leaves any other nonempty `Tolerance` (such as non-finite, unread, or non-quantity values) native under `catia:tolerance`, each with `history.parameter-tolerance-native`.

**Need.** We must save a part with one toleranced sketch dimension and one toleranced feature dimension, and then a second save in which both have an annotation with the same tolerance, to confirm whether any annotation duplicates parameter deviations and to explain reversed or equal nonzero `Tolerance` pairs.

### DI-20. Marks of sketch points and conditions of sketch splines

**Question.** What does the `MngFlgs` property of a sketch point state, and what do `MngFlgs` bits outside `01`, `02`, `08`, and `40` (such as bit `10`) state on a sketch curve without bit `01` or bit `02`? Which fields state the end conditions of a sketch spline, and the curve of a spline that ends inside its control points?

**Known.** `catia.md` §7.3 gives the construction (`02`) and axis (`01`) marks of a curve, notes that bits `08` and `40` also occur on curves of a profile, and leaves the curves without a mark as the profile. Projected curves can carry `MngFlgs` with bit `10` alongside bit `02`, where bit `02` already marks them as construction; projected `Imported3DGeometry` lines also occur with `MngFlgs` octet `18` (bit `10` and bit `08`, without bit `02` or bit `40`) and generate no face in the naming report. No verified save shows whether bit `10` excludes a curve without bit `02`, so the decoder keeps the curve unmarked and reports `design.profile-marks-unread` on a feature that selects the whole sketch directly. The same octet on a `2DPoint` record does not separate an end point from a construction point, but bit `02` goes with the line type and the thickness that construction curves display. A spline packet bounds the chord-length parameter of its control points. The degree of a spline is five. A natural cubic with that parameter does not always give the stored curve, so the end conditions are necessary. No named field and no property of a spline record states an end condition. A spline payload can also reference `2DLine` records that start at a control point; these references do not state a condition value.

**Need.** A sketch with one standard point and one construction point, then a second save that swaps the two roles. Saves from independent parts and releases that hold a curve with bit `10` (or another bit outside `01`, `02`, `08`, and `40`) and without bit `02`, together with the naming report of the feature that selects the sketch. A sketch with one spline through three points, then a second save that sets a tangent direction at its first point.

### DI-22. Sketch constraints

**Question.** What are the operand and value fields of each remaining dimensional and non-dimensional sketch constraint?

**Known.** `catia.md` §7.3 states the named fields of a compact `ConstraintDYS` payload, both stored-identity forms of `ftype` (the entity name and the `09 DC 64 11 00 00 01 1E 35 DC 47 A9` prefixed name whose number is three greater than the constraint type), the owner of the record, its operands and value, the `mode_integer` property (`1` for driving and `2` for driven), the `CstAttr_Orientation` and `CstAttr_Side` sector attributes of type 38, the `CstAttr_Crv1Param` and `CstAttr_Crv2Param` edge-parameter attributes of type 33 with circular operands, and the relations of types 32 through 38, 40, 42, 44, 45, 46, and 49 through 53. A compact payload can also hold `mode` and `Activity` fields and an `activity_boolean` property.

**Need.** We must identify:

- The relations of compact type 90, of types 34 `(ellipse, ellipse)`, 35 `(circle, ellipse)`, 40 and 42 `(ellipse, line)`, and 45 `(ellipse, ellipse, line)`.
- The constraint types of two prefixed names of `ConstraintDYS.ftype` outside the standard sequence: document `B9 7F 45 76 00 00 1B B0 4E CA 68 E1 00 00 00 03` with prefix `B9 7F 45 76 00 00 09 C4 4E CA 6C 37` and number `517`; and document `B9 7F 45 76 00 00 1B B0 4E CA 68 E1 00 00 00 03` with prefix `9D F1 C8 A2 00 00 2C E8 58 6C D1 AF` and number `49`. (Document `09 DC 64 11 00 00 01 1E 35 DC 47 A1 00 00 00 01` with prefix `AC 96 17 E5 00 00 00 DB 38 3B E9 D3` and number `20` transfers as an un-doubled radial distance to a sketch centerline where the value matches the distance.)
- The relations of constraints with a spline or imported three-dimensional operand that is no point, line, circle, or ellipse, other than type 32 and a type 34 constraint with a point, and the role of `CstAttr_Crv1Param` and `CstAttr_Crv2Param` on type 36.
- A neutral representation for a type 33 distance to the far side of a circle (the format stores `CstAttr_Crv1Param` and `CstAttr_Crv2Param`, and the neutral distance relation has no side field). A distance equal to the shortest distance transfers.
- A second native statement (such as a differential save pair) confirming that type 32 locks its operand, so `design.sketch-fixed-assumed` can clear.
- The values of the `mode` and `Activity` fields and the `activity_boolean` property that state an active or inactive constraint (note that `Activity` stores `0` and `activity_boolean` stores `1`, unlike the `Boolean` convention in `catia.md` §7.3).

Each assignment requires exact source identities and independently calibrated values.

### DI-23. Operands of compact features that stay unread

**Question.** Which fields state the operands that `catia.md` §7.3.3 does not read?

**Known.** `catia.md` §7.3.3 gives the operands of each compact feature class by field name. These operands stay unread:

- The variants of a `GSMSweep`, a `GSMCircle`, a `GSMTranslate`, a `GSMRotate`, and a `GSMFillet` that §7.3.3 does not name.
- The activity of a feature. `NewActivity` does not agree with the stored result. On a solid feature where `Activity` selects a `Boolean` record with value false and `ResultOUT` is `FD <self> ResultIN`, the feature passes its input through and the decoder states `Feature.suppressed` as true with `design.suppression-assumed`. `ResultOUT` pass-through without a false `Activity` record also occurs on sheet-metal holes whose bore remains in the solid, and a false `Activity` record without pass-through does not remove the feature.

The `ResultIN` field of a feature selects a member that the same body lists before it. An operation-named field class of a separator-form record does not establish a feature.

**Need.** One saved part with one feature of each unnamed variant and one inactive feature of a class other than `Pad` from a different design and release. Compare the named fields and the properties of each record.

### DI-28. Camera, capture, and annotation relations

**Question.** Which native incidences assign annotation-set ownership, capture membership, and active TPS-view state? What geometry does a constructed component of a shape aspect have?

**Known.** Cameras, TPS views, annotation sets, and captures have separate relations. An annotation set owns annotation, capture, and TPS-view collections. A capture owns a set reference and visually manages annotations and TPS views. Its current state governs future TPS membership; its active-view and viewpoint states govern display behavior. These states do not define a parametric model variant. Native `CATCameraFeat` catalogs and ordered camera programs retain camera data. View and capture field-class names can pair with tolerance, circle, and model-schema values; the class name alone does not identify an instance or membership relation. Range-only `DiameterThread` and `FeatureRSUR` dimensions are separate from the two-selector constraint-range production. Their retained values do not identify an annotation set, capture, view, or geometric target. `catia.md` §7.3.1 transfers the characteristic, magnitude, datum frame, displayed modifiers, and composite lower segment of a tolerance record, and the current geometry of its shape aspects. A `CATMmrRGE` component with an empty `AgregatedGeom` field is a constructed element. Its `ReferencedGeom` field selects a record such as `TPSCGCylinder`, whose field `RepresentedTTRS` selects another aspect. The geometry of that aspect is not the geometry of the component: a component can be the element midway between the elements of the represented aspect. The component stays an unresolved target. A surface-profile record can also have `Seg3TolNumValue` and `Seg3TolTabValue` fields that store a millimetre value, for example `0.03`, and an activation role separate from the `TolWiDRF` declaration.

**Need.** We must identify complete native set-owner, ordered collection, capture-membership, and active-view incidences. Validate each relation independently against producer collections and properties. A named camera, shared structural ancestry, numeric equality, or a display state cannot supply a missing relation. Document design configurations require their own model-variant production. A constructed component needs the rule that derives its axis, plane, or point from the represented aspect, and the `Seg3` segment needs its tolerance role. A tolerance without a linked `DftGDT` record needs another source of its displayed modifiers. The first `TolBloc` scalar `10` of a `CATTPSToleranceWithDRF` and `15` of a `CATTPSToleranceWithoutDRF` need their characteristic. A `TolWiDRF` key that zero or several distinct field members carry, or a key in a field with a member that fails to resolve, needs its owner relation: the secondary value transfers with `attributes.pmi-field-key-unresolved`, and the key stays native.

### DI-29. Sheet topology roots

**Question.** Which native records own sheet bodies and their surface representations?

**Known.** A part can store its solid in one FBB group and one-face sheets outside it: the FBB face rows cover the faces of the solid, and `SurfacicReps` supplies analytic carriers for a subset of those faces. A Fill feature's Boundary field selects the sketch by both entity reference and persistent key. Native line programs of that sketch can form closed directed components in the sketch chart, for example two triangles from six lines. The source endpoint references select the shared point records. The chart lifts each component to the vertices of one sheet in the STEP export of the same model, with line-to-point residuals at or below `0.000000942 mm` and sheet areas that agree within `0.00000001 mm²`. A further line in the same sketch can extend beyond the components and has a different management-flag field. The decoder transfers independent closed components as sheet bodies and reports `topology.sheet-components-inferred` for member exclusion and result grouping.

**Need.** Establish the management-flag and construction-state meanings and the Fill result grouping. Transfer the source-selected chart and directed boundary uses with their identity encoding.

### DI-31. Non-semantic feature control frame content

**Question.** Which fields of a `CATTPSNonSemanticGDT` annotation and its drafting object graph give the tolerance characteristic, the magnitude with its unit, and the datum references?

**Known.** A general-note frame such as `profile .06 | A | B | C` has one `CATTPSNonSemanticGDT` entity and no `CATTPSToleranceWithDRF`, `CATTPSToleranceWithoutDRF`, or `TolBloc` production; the typed tolerances and their secondary values account for every other tolerance of the STEP export. No source field stores the magnitude as binary64 in either unit (`0.06` in or `1.524` mm) or as binary32 `0.06`; binary32 `1.524` occurrences lie outside every entity record. The drafting catalog stores the frame as consecutive entries `DftGDT`, `ToleranceType`, `BoxNumber`, `UpperText`, `StringList`, and RTF cells whose texts are the magnitude and datum labels of the frame (`.06`, `A`, `B`, and `C`). The properties `BoxNumber` and `StringList` of a `DftGDT` record hold the cells (`catia.md` §7.3.1). The unit is stated only as general-note text, for example `UNITS: INCHES`.

**Need.** A typed characteristic, a numeric magnitude with a typed unit, and an owner relation from the annotation to its `DftGDT` record transfer the frame as a semantic tolerance. Without them the frame stays native, and its tolerance is absent from the transferred tolerances.

### DI-33. Evaluation order of `and` and `or`

**Question.** Does CATIA evaluate the right operand of `and` when the left operand is false, and the right operand of `or` when the left operand is true?

**Known.** The decoder reads both operators as evaluating both operands, and CADIR v11 §5.13 translates them as themselves. A formula whose left operand decides the result and whose right operand fails at the stored inputs then has no value: the output keeps its stored value, and `history.formulas-untransferred` counts the formula.

**Need.** A saved part whose formula has an `and` or `or` with a left operand that decides the result and a right operand that fails at the saved inputs, for example a division by an input whose saved value is zero. A stored result equal to the decided value shows that the operator skips its right operand.

### DI-34. Ordered and plain geometrical sets

**Question.** Which stored field tells an ordered geometrical set from a geometrical set?

**Known.** `catia.md` §7.3.2 defines the compact `GSMTool` record and its `_FtrList` member list. Its compact prefix has lead `00` and flags `08`, and its second field selects the catalog entry `Open_body`. A `GSMTool` payload stores one `_FtrList` segment or stores no segment. The property table of the record holds display, name, material, and member-list properties, and none of them tells the kind of the set. A `HybridBody` record that `MainTool` selects is the main body, and a `HybridBody` record whose `_FtrList` lists a solid feature is a body. Another `HybridBody` record has the same prefix form and second entry. The design layer states each `GSMTool` record and each other `HybridBody` record as an unordered geometrical set holding its members, and names it in the loss `design.set-kind-unread`.

**Need.** Saves of one part that differ in one control: a geometrical set saved as an ordered geometrical set, then saved as a plain geometrical set. Compare the compact prefix, the second-tag entry, and the payload segments of the two `GSMTool` records.

### DI-36. Members of a user feature

**Question.** Which records that `UdfComponents` and `UdfOutputs` select are the members of the instance, in which order do they build the solid, and is each selected `Assemble` the one that combines the instance's body into the body that lists the instance?

**Known.** `catia.md` §7.3.3 gives the name, the inputs, the parameters, and the expanded component members of a `UdfFeature`. `UdfOutputs` selects the `Assemble` record or the result of the instance, and `UdfComponents` selects its component records. Unplaced non-set modeling, datum, and sketch records of `UdfComponents` become the instance's members in `ResultIN`/`ResultOUT` order where chained, and otherwise in `UdfComponents` order; `UdfFeatureSet` holds user-feature records listed in `UdfElts` as an unordered group. A part with an `Assemble`-based instance has an `Assemble` record outside the member lists of its bodies and sets. The `_FtrList` of that record gives its result record followed by its tool body. CADIR v11 §6 `TemplateInstance` holds the template body's features and an `Assemble` that unions that body into the body before the instance. The decoder keeps `UdfComponents`, `UdfOutputs`, and `UdfShapeIn` as options. When a `UdfFeature` inside a body expands an `Assemble` whose tool body differs from that body, the tool body is held by that Boolean and no longer reports `design.sets-unlisted`. An unlisted tool body whose `Assemble` is not placed in an ordered body still reports `design.sets-unlisted`.

**Need.** Saves of one part that differ in one control: a part with one user feature instance in its main body, then the same part with a second instance of the same template. Compare the segments of each `UdfFeature` payload with the entity token of each `Assemble` record whose tool is that instance's body.

### DI-4565A. Senses of compact feature operands

**Question.** Which sense do the turn of a revolve, the angle of a rotation, the distance of a translation, the directions of a pattern without named copies, and the sides of a wall thickness have?

**Known.** `catia.md` §7.3.3 gives the magnitudes. A turn is measured about the stored axis line, and the sense of that line is not settled. The angle of a `GSMRotate` is measured about its stored axis in the same way. The distance of a `GSMTranslate` runs along an axis of a settled `AxisSystem` without `RefAxisSystem`, along a principal part-frame axis, or along the explicit part-frame vector (`DirType` one without `RefAxis`); the sense of a stored line, of a plane normal, of an unplaced or `RefAxisSystem`-relative axis system, and of a component vector in a `RefAxis` frame are not settled. The `Sens1` and `Sens2` properties store 0, 1, and 255. The copies of a rectangular pattern can state its directions, but no law gives the direction from `Sens1` or `Sens2` and the selected element. The sense of a circular pattern that is not a full turn is not settled. The side of an `ExtOffset` that is not zero is not verified. `TopOffset`, `BotOffset`, and `Thickness` agree with wall distances, but the side of each is not verified. A stiffener stores one thickness and no side. A thin wall has the thickness `ThickThin2` outside a closed profile. For an open profile the side of each thickness is not verified. The direction of an extrude along the normal of a settled plane with `Rev` has the sense of that normal; the outward normal of a face is not told from the normal of its surface. The decoder charges `design.operand-sense-assumed` and `design.thickness-side-assumed`.

**Need.** One saved part with a shaft of 90 degrees, a rectangular pattern, a circular pattern of a partial turn, a shell with two unequal offsets, and a stiffener on one side of its profile, then a second save that reverses each of them. Compare the two solids with the stored values.

### DI-4565B. Values of a hole recess

**Question.** Which values does a `HoleCounterDrilledType` record store across designs and releases? Which other classes can the record of a recess have?

**Known.** `catia.md` §7.3.3 gives the values. A `HoleCounterBoredType` record's `Diameter` and `Depth`, a `HoleTaperedType` record's included `Angle` with bore `Diameter` at the bottom, and countersink modes zero, one, and two transfer without `design.hole-recess-assumed`. A `HoleCounterDrilledType` record is not settled across designs and releases. A `HoleCounterDrilledType` record, and a `HoleCounterSunkType` record without `Mode` or with another value of `Mode`, charge `design.hole-recess-assumed`. A recess of another class charges `design.hole-recess-unread`.

**Need.** Saved parts from several designs and releases with a counterdrilled hole. Compare the stored values with the section sketch and the solid.

### DI-4565C. Units of area, volume, mass, and density values

**Question.** In which unit does a named value of the type `AREA`, `VOLUME`, `MASS`, or `DENSITY` store its number, and which other quantity types do named values have?

**Known.** `catia.md` §7.3 gives square metres, cubic metres, kilograms, and kilograms per cubic metre. A formula that relates such a value to a `LENGTH` or to another of these types reproduces its stored result with these units. `history.parameter-unit-assumed` counts the parameters that the decoder reads this way. A `LENGTH` stores millimetres, so the unit of one type does not follow from the unit of another. A formula that gives a `LENGTH` to an `ANGLE` output reproduces its stored result when the length is its number of metres, taken as radians. The decoder does not apply this conversion, and such a formula stays native. Other quantity types, such as `FORCE`, occur, and the decoder does not read their values.

**Need.** A saved part with one user parameter of each quantity type, each with a value that the save states in a known unit.

### DI-4565D. Limits of a selected edge or face

**Question.** Which part of an edge do the lists `_Limits`, `_BeginLimits`, and `_EndLimits` select, and which part of a face of an earlier state does `_Limits` select?

**Known.** `catia.md` §7.7 gives the lists. They hold faces in the label form. Most of these faces touch one of the two faces beside the edge, but many of them do not touch the edge itself. The `_Limits` list of a `BrpRsur` record selects the piece of a divided current face that touches a face of each limit. For a selection that a feature reads, the decoder states the selection without the limits and charges `design.pick-limits-unread`.

**Need.** One saved part with a pad whose top edge a slot cuts in two, and a fillet on one of the two parts, then a second save with the fillet on the other part. Compare the two lists.

### DI-4565E. Name nodes without a reading

**Question.** What do these nodes of a name mean: a `T` node with more than one child, the keys `1` and `2` of a sheet-metal feature other than `CATSmd_Wall`, a `T` node whose child `E` already carries a key, an integer key of a feature without a stored result, a numbered key of a feature other than a pad, a pocket, a wall, or a pattern, a `UserPattern` key whose first number is not in `InstanceNumberList` or whose second number is not zero, and the null identity in the first group of a record tree? Do the assumed forms of `catia.md` §7.7 have the elements that the table gives? Which child of a node with several children generates the entity? Which element of a sketch does a node of the sketch without a key name when its child is a set with more than one element or a `2DDatum`?

**Known.** `catia.md` §7.7 gives the nodes that the decoder reads. A `T` node wraps a `CATSHM_FeatForTopoStorage` node with keys `0`, `1`, or `2` and consumes no `_SpecList` entry. On `CATSmd_Wall`, key `1` selects the profile-plane face and key `2` selects the offset face regardless of `Wall_MaterialDir`; on other sheet-metal features, keys `1` and `2` stay `catia:key:1` and `catia:key:2`. A `CATSm_ExtrudedHolePunch` owned by a `CATSmd_Stamp` whose `Stamp_Punch` selects it resolves to that stamp. A `MechanicalShapeFeature` with second name `InternalPattern` owned by a stated pattern (`RectPattern`, `CircPattern`, or `UserPattern`) resolves to that pattern (including through an owned `Solid` or `SurfaceSolid`). An empty-key `CATSmd_Wall` or `CATSmCutOut` node with one sketch element names a face generated from that element; an empty-key `CATSmCutOut` node with one unassumed face and one sketch element names a partial face generated from that element. Empty-key sheet-metal nodes with two or more faces merge those faces. A `Rib` or `Slot` node with key `0`, one unique profile sketch element (selected by `Profile` or `ExtendedProfile` when both sources are sketch elements or when multiple path sources are present), and one or more unassumed path curves or elements from another sketch names a partial side face with role `catia:key:0`. An empty-key `GSMLoft` node with two or more sketch elements or unassumed edge or face entities (at least one decoded sketch element) names a partial face generated by the loft (the section, guide, and support generators are omitted). A single-source naming-report member of a transform, join, split, trim, extract, boundary, extrapolation, or near result with no own kind inherits the kind of its entity source. A `UserPattern` key `n-0` selects the 1-based position of `n` in `InstanceNumberList` (matching `VertexList`, where `InstanceNumberList.len() == VertexList.len()` and `n >= 1` appears once); the seed sits at the omitted number in that list. An empty-key sketch node with one projected, intersected, silhouette, or offset set child resolves to the unique decoded element of that set. A three-part `RectPattern` face key `r-i-j` whose child is an unindexed `Skt2DWire` owned by the pattern's unique stated `Hole` seed resolves to step `(i, j)` of the `Hole` face with role `catia:key:<r>`. A feature copy inside a `GenerativeTool` of a `Mirror` or one-dimensional `RectPattern` (with seed as first instance and exact copy count agreement with `Nb1 - 1`) resolves through its same-graph persistent head identity to the seed entity under that pattern, and sketches owned by such copies (or directly by a `RectPattern`'s `GenerativeTool` with a listed seed sketch) resolve keyed elements through their seed sketch. A numbered key without a known role transfers with the role `catia:key:<number>`. A name with an assumed form, or with a part left out, transfers and charges `design.name-form-assumed`. A `RectPattern` or `CircPattern` whose seed is not its first instance has no reading, because the origin of its step numbers is not settled. The decoder keeps the native name for the other nodes and charges `design.names-unstated`.

**Need.** One saved part with a rib along a path of two lines, a pad of a sketch with two projected edges, a wall on an edge, a bend, a flange, a user pattern of three points, a rectangular pattern whose seed is its second instance, and a shell. Compare the naming report with the faces of the solid.

### DI-4565F. Definitions of datums and lines

**Question.** Do the definitions of planes, points, and lines other than a `GSMPlaneOffset` from a plane or from a face of a body, `GSMPlaneOffsetPt`, `GSMPlaneEquation` with `RefPoint`, `GSMPlane2Lines`, `GSMPlaneNormal` at `RefPoint`, `GSMLinePtPt` without extensions, `GSMLinePtDir` along three components, `GSMExtremum` along three components, `GSMPointCoord`, `GSMPointCenter`, a `GSMPlaneBetween` or a `GSMPointBetween` at the fraction one half, a `GSMPointOnCurve` at a length of zero from `RefPoint` or at the real ratio one half without `RefPoint` or a nonzero `OnCurveType`, a `GSMAxisLine` of a face, and a `GSMPointOnPlane` with `Position` and without `RefPoint` have the meaning that `catia.md` §7.3.3 gives? Which side does the angle of a `GSMPlaneAngle` have? Which side does the distance of a `GSMPlaneOffset` from another surface have? What do the direction and the length of a `GSMPointOnSurface` measure, and which value of `OnCurveType` selects each measure of a `GSMPointOnCurve`? Where does a `GSMPointBetween` lie with the value one of `Orientation` or with a `Support` curve? Which point do `Direction2` and `Direction3` of a `GSMExtremum` select, and does the value negative one of `ExtremumType` state the minimum? Which sense has a direction that a face or an edge gives to a `GSMLinePtDir`? What does `RefAxisSystem` define in an `AxisSystem`? Which of the points of a `GSMPointTangent` with more than one does the element select? What is the parameter of a vertex on a spline in a tagged group? Which value tells that the normal of a sketch with `SupportElts` is opposite to that of its plane?

**Known.** `catia.md` §7.3.3 gives the fields. The coordinates of a `GSMPointBetween` with the fraction one half give the displayed position. That fraction does not tell the end that it starts at. The magnitude of the angle of a `GSMPlaneAngle` agrees with the placement of a sketch on the plane. The stored geometry (§7.7) gives the position of an element, also under an assumed definition. The stored line of a `GSMLinePtDir` runs along `Direction` also when its first length is greater than the second. A sketch with `SupportElts` lies on its plane, and its normal can have either sense. The stored plane of a `GSMPlaneTangent` can pass through the axis of a cylinder or a cone that `Support` selects. That plane is not tangent to the surface. The decoder charges `design.datum-definition-assumed`.

**Need.** One saved part with one element of each definition, all shown, whose references are other elements of the part, then a second save with each `Orientation` reversed, and a point on a spline at each of its ends. Compare the symbols and the stored geometry with the definitions.

### DI-4565G. Sides of split, trimmed, offset, and parallel elements

**Question.** Which side does the `Orientation` property of a `GSMSplit`, a `GSMOffset`, and a `GSMCurvePar`, the `SplitType` property of a `Split`, and each number of the `OrientationPrevious` and `OrientationNext` properties of a `GSMTrim` state?

**Known.** `catia.md` §7.3.3 gives the reading. The value one of a `GSMSplit` with a plane tool keeps the side of the plane's normal, and the value one of a `GSMOffset` of a sphere makes the larger sphere. The sense of a tool that is a surface or a curve is the sense of its stored result, and the reading is not verified for it. A split with more than one tool stores one number for each piece that its tools meet, and the numbers can differ. The value zero of a `Split` keeps the side of the normal of a settled plane tool (and one keeps the other side), and keeps the side of the normal of an extruded surface, which is the cross product of the direction of its line and the direction of the extrude. The numbers of a `GSMTrim` are read with the values of a `GSMSplit`, and the reading is not verified. For a `Split` or `GSMSplit` with a non-plane tool, multiple tools, or a plane whose normal is assumed, and for the other features above, the decoder charges `design.surface-side-assumed`.

**Need.** One saved part with an extruded surface that a plane, a second surface, and two tools split, an offset of that surface, a parallel curve on it, a trim of three surfaces, and a solid that a plane splits, then a second save that reverses each side. Compare the results.

### DI-4565H. Element roles and mode numbers of surface, wireframe, and transform features

**Question.** Which role does each element of a surface, wireframe, or transform feature have, what does each stored mode number state, and does a transform of a solid replace that solid?

**Known.** `catia.md` §7.3.3 gives the readings. The field names give the roles of the elements, and the stored results do not verify each role. The naming report confirms the elements of a join, of an intersection, and of a fill without supports. It lists the sections, the guides, and the supports of a loft together and does not tell them apart. The section curves of most lofts and the direction of most extrudes along the normal of their profile agree with the stored results. The height of a helix agrees with its stored result. A scaling about a plane agrees with its stored result. A `BooleanOperation` of three occurs with an input solid, and a loft with the value two can have none. The continuity, coupling, and sweep mode numbers have no check against stored geometry. A transform of a body's own solid can store no result that separates the moved solid from a copy. The blend of a `FaceFillet` has the stored radius, and the side of each face is not verified. A `UserPattern` without `VertexList` has one instance at each point of the sketch that `ListSpec` selects, and the order of these instances is not verified. The reading of a `GSMNear`, a `GSMInverse`, a `St3DCurveFeature`, a `StFillFeature`, and a `UdfFeature` comes from its field names. The decoder charges `design.surface-reading-assumed`.

**Need.** One saved part with a blend and a fill of each continuity, a loft of each coupling, a swept line and a swept circle of each mode, a curve through points with a tangent, and a translation of the solid of its own body. Compare each stored number with the option of its dialog, and compare the solid before and after the translation. The part also needs a face fillet with a hold curve, a user pattern without an anchor, a nearest piece whose reference element lies near a second piece, and a user feature with two inputs of one kind.

### DI-4565I. Law of a variable ribbon

**Question.** Which law does the property `Variation` of a `VarEdgeRibbon` record give to the radius between two points?

**Known.** `catia.md` §7.3.3 gives the points and their radii. The value payload of the record also names the properties `FilletType`, `Variation`, and `RibbonSpine`. The decoder states each radius at its point without a law and charges `design.blend-size-unread`.

**Need.** One saved part with one variable fillet that has a radius of 2 mm at one end of an edge and of 5 mm at the other end, then a second save with the other variation. Compare the two blend faces at the middle of the edge.

### DI-4565J. Propagation of an extract or a boundary

**Question.** Which continuity do the values 1 and 2 of `ExtractType` in a `GSMExtract` record and of `TypeExtrapol` in a `GSMBoundary` record add to the selected element, and what does the value 0 of `TypeExtrapol` select?

**Known.** `catia.md` §7.3.3 gives the fields. The value 3 selects the element alone, and the value 4 of `TypeExtrapol` selects the whole border of the surface. The faces of an extract with the value 1 agree with a chain of faces that touch, and those with the value 2 with a chain of tangent faces. A saved result does not tell where a chain of the value 1 stops when all its faces are also tangent. The decoder states point continuity for 1 and tangent continuity for 2 and charges `design.propagation-assumed`. It states the value 0 as a native propagation.

**Need.** One saved part with a surface of three strips, of which the second is tangent to the first and the third meets the second at an angle, and one extract of the first strip and one boundary of its edge for each value. Compare the results.

### DI-4565K. Geometry of a stored result

**Question.** Which record holds the geometry of a `GSMMonoDim`, a `GSMZeroDim`, or a `Solid` record that a later feature changes? Which record joins a solid to a `Solid` record where no naming report lists its faces? What do the integers after the first in a tuple key of integers of a `GSMBiDim` or `GSMMonoDim` report member identify?

**Known.** `catia.md` §7.7 joins a body to its result by the tags of its faces. The naming report has a result for each stored result, also for a curve and a point, and the members of that result have kernel tags. The tags of a curve and of a point name no transferred body; wire bodies carry `cgm-edge-support:` and `cgm-vertex:` tags and are not joined. In `GSMBiDim` and `GSMMonoDim` results, tuple keys appear on edges and vertices rather than faces; the second integer does not consistently match an internal integer-keyed face of the same result, so the decoder does not retain the tuple values or emit a neutral edge name. A solid that later features change is stored only in its last state. The decoder charges `design.stored-result-unlinked` for a stored result without a body, and `design.stored-result-assumed` where the count of solids alone gives the body.

**Need.** One saved part with an isolated curve, an isolated point, a multi-face imported surface body whose border edges are split, and an imported solid that a pocket changes, then a second save with the pocket deleted. Compare the tags and tuple keys of the report with the records of the geometry streams.

### DI-4565L. Sense of a thread

**Question.** Which sense does each nonzero value of the property `SensThread` state?

**Known.** `catia.md` §7.3.3 gives the diameters, the pitch, the depth, and the start face `FaceLimit`. The decoder reads the value zero as a right-hand thread and keeps any other value as an option. No left-hand thread is verified against stored values, so the decoder charges `design.thread-reading-assumed`.

**Need.** One saved part with one right-hand and one left-hand thread, each shorter than its cylinder. Compare the values of `SensThread`.

### DI-4565M. Mode numbers and values of sheet-metal features

**Question.** What does each number of `NewWallOnEdge_LengthCotation`, `PredefinedFlange_LengthType`, `NewWallOnEdge_Type`, `Flange_Type`, `Wall_Position`, and `ChamferType` state? Which width do nonzero `NewWallOnEdge_WidthOffset1` and `NewWallOnEdge_WidthOffset2` give? Which side do `CATSmCutOutOrientation`, `CATSmCutOutSide`, `Punch_Orientation`, and the orientations of a `CATSmd_Bend` and a `CATSm_FlatBend` select? Which record gives the relief at the end of a bend, and which one places a bridge?

**Known.** `catia.md` §7.3.3 gives the fields and the readings. The stored faces have the bend radii, with the thickness added on the outer face, and the turn of each bend is the supplement of the stored angle. The faces of a wall and the ends of an extruded sheet agree with the stored directions. The number zero of `PredefinedFlange_LengthType` is the length of the flat part, for which CADIR has no datum. The heights, the lengths, and the angles of the stamps have no check against stored faces. The numbers of `BendExtremity_Type` select the form of a relief, and the form of each number is not known. The decoder charges `design.sheet-metal-reading-assumed`.

**Need.** One saved sheet-metal part with one wall on an edge for each measure of its length, one wall with two unequal width offsets, one flange of each type and of each measure, one bend with each relief, and one stamp of each kind at a skew position. Compare each stored number with the option of its dialog and with the faces of the solid.

## 3. Standard nested `V5_CFV2`

### SN-02. Rolling-ball scalar-jet semantics and tail control

**Question.** What does the explicit A-family rolling-ball scalar jet parameterize, which incidence identifies its target, and what does the tail control `03` or `05` mean?

**Known.** `catia.md` §6.2 "The rolling-ball tail starts after the knot lane" defines the complete 79-byte, 87-byte, 89-byte, `87 + 24*K`-byte, and `89 + 24*K`-byte productions. The scalar jet contains no curve identity. Its sampled values fit class-`15` parameter domains and include exact source knots. Several source curves can have overlapping domains, so containment cannot select a target. The absent-jet branch supplies no map. Both raw controls remain separate from neutral orientation.

**Need.** Establish the scalar jet's meaning and target through an independent construction incidence. Establish tail-control semantics through an independently identified field in another encoding or a controlled producer change. Preserve these fields without assigning a target or sign until those relations are proven.

### SN-03. Width-coded class-`0x5e` header token

**Question.** What generic object metadata does the compact header integer of a `b2`, `b3`, or `b4 03 5e` record represent?

**Known.** `catia.md` §6 "Header width and flag are independent" defines the canonical compact integer and its independent retention. The integer does not select an edge payload grammar or supply an object identity. Different values can occupy the same boundary-cycle role. The retained allocation-owner graph does not determine the integer.

**Need.** Establish the metadata meaning through a controlled producer save that measures the exact streamed objects. Do not derive it from partial allocation ownership or assign a link-count meaning from distribution alone.

**Note.** The canonical A5 class-`32` header does not select a rolling-ball variant. Its generic meaning also remains unknown. A controlled producer save that measures the exact streamed object must establish the meaning before a fresh writer can derive the header value. A class-`5b` frame candidate has a four-byte compact header and a count-one reference to the following class-`61` roster. Its suffix reference interpretations select unrelated record classes across peer frames; suffix semantics and allocation continuity remain unresolved.

### SN-04. Class-`0x5e` terminal byte

**Question.** What does the terminal byte of a `b2`, `b3`, or `b4 03 5e` record control?

**Known.** The width-coded terminal is a single-byte `allocation_ref` with the seven admitted value/form pairs `(0,backward_distance)`, `(0,selector2)`, `(8,backward_distance)`, `(8,selector2)`, `(9,backward_distance)`, `(10,backward_distance)`, and `(10,selector2)`, encoded as `01`, `02`, `21`, `22`, `25`, `29`, and `2a`. The object-stream record additionally admits `(9,selector2)`, encoded as `26`. The raw byte and decoded value/form are retained independently of the endpoint identities. The terminal exhausts the payload after either four or five complete references. The separate four-reference native record retains its complete source frame without assigning operand roles or neutral topology.

**Need.** We must determine what the decoded value means, whether it has any writer-level relation to a successor definition or carrier construction, and whether the four-reference width-coded variant has the same role. Do not use the local successor-layout correlation as a universal endpoint-orientation rule.

**Note.** The four-reference grammar is established separately in `catia.md`
§6.3 "A separate width-coded class-`5e` production". Its four operand roles and
terminal meaning remain unresolved. Exact framing does not supply those roles.

### SN-05. Implicit-axis class-`0x18` line direction

**Question.** Which signed unit direction do controls `48` and `88` imply, and what are the fields of the separate control-`80` descriptor grammar?

**Known.** `catia.md` §6.4 defines the finite scalar counts, constant-axis tuples, zero elision, explicit unit direction, and owner-chart midpoint and half-span relations. The implicit controls identify the varying axis. A control-`80` descriptor can precede class `25` and carries a different four-scalar lane. An unbounded bitmask plane of §6.4 stores header `08 <mask> <frame>`. Both signed implicit-axis intervals can lie on that infinite chart.

**Need.** Bind implicit-axis parameters to directed endpoints or derivatives to determine the sign. Bind the control-`80` descriptor to its following definition before assigning the four scalar roles. Save a sheet whose rings use implicit-axis lines on an unbounded plane. Compare the signed line direction with the stored face vertices.

### SN-06. Reversed class-`0x23` parameter slots

**Question.** Which directed parameter mapping applies to reversed `(2,1)` slots in a non-identity class-`0x23` map?

**Known.** `catia.md` §6.3 defines the eight-scalar affine map, local slots, fixed operand, and adjacent circle binding. The reversed identity form has identical source and target intervals, unit scale, and zero offset; either direction gives the same map.

**Need.** Bind both parameter representations of a reversed non-identity map independently to determine its direction.

### SN-07. Class-`0x24` operand namespaces

**Question.** Which source-local parameter representations do scalar class-`0x24` operands reference?

**Known.** `catia.md` §6.3 "A scalar class-`24` domain relation begins" defines the complete selector grammar, source relation, target sites, and signed accuracy closure. Compact class-`24` operands close the two adjacent edge-use vectors. Scalar operands retain their source index and logical offset without a carrier binding.

**Need.** Resolve scalar operands through an independently bound source-local owner before applying the parameter relation to a carrier. Obtain a complete witness before admitting any selector outside the listed grammar, including `0986`.

### SN-39. Scalar parameter-map fit-tolerance units

**Question.** Does the scalar class-`25` fit tolerance bound Cartesian displacement, a representation parameter, or a scaled error measure?

**Known.** `catia.md` §6.3 "Every scalar is finite. Lead `0a` appends" defines a finite nonnegative fit-tolerance field distinct from signed accuracy. The operands select parameter representations. For corroborated planar shared edges the decoder interprets that tolerance as a model-space bound in mm and reports `geometry.parameter-map-accuracy-inferred`.

**Need.** Author controlled changes to geometric scale and parameter scale independently. Determine which scale changes the tolerance before assigning it a physical unit in the format model.

**Conflict.** The decoder's planar repair uses a model-space interpretation while the format model leaves the field's unit unresolved.


### SN-08. Class-`0x25` remaining allocation forms

**Question.** Which allocation identities do the remaining scalar class-`0x25` operand forms select, and what do the separate multi-operand productions encode?

**Known.** `catia.md` §6.3 "A B-family scalar class-`25` parameter map" defines the complete affine and sampled maps, allocation addressing forms, sites, fit tolerance, and adjacent class-`06` use-pair framing. The same section defines the target and source representation order and the width-coded allocation addresses. B-family class `25` and A8 class `25` have separate headers and payloads. Two-operand scalar maps retain exact sample pairing and source positions. The separate A8 sampled parameter map is defined in §6.7. An A-family scalar sampled map can carry more than twelve site pairs. Its operands select the same representations as its class-`62` owner occurrences.

**Need.** Transfer the wider A-family sampled map and its selected representations. Establish the address semantics for the remaining operand forms through independent owner and carrier relations. Resolve the multi-operand payloads beginning `83` or `84`, as well as the `82 <ref1> <ref2> 0a 05 00` dual-carrier extrusion directrix selector (`0x0005`) and field roles, separately. Obtain a complete witness before admitting an unlisted scalar selector.

**Conflict.** A record-distance reading and a weighted-address reading can select different wrappers for a backward-distance operand. Their parameter ranges do not distinguish the alternatives when the selected wrappers have no evaluable domain.

Treating consecutive operand values as one parameter representation can join two consecutive source operands whose stored source intervals differ, for example approximately `[-58.658, 58.658]` and `[0, 0.901]`. The adjacent use-pair framing supplies no parameter transform between those operands. Two candidate map-to-side matches can have matching source intervals and adjacent face carriers, with chart-side operands `2` and `6` and map source operands that differ by 9. The chart-side-to-source offsets of the two matches then differ by 5, so a single additive offset cannot hold both matches. The chart-side frames and the distinct source-scoped records selected by resolved edge endpoint references form disjoint sets.

### SN-40. Overlapping three-reference endpoint station tags

**Question.** Which layout applies to an 18-byte lead-`80` incidence tail when both the first scalar's tag position and the final tag position hold a compact code?

**Known.** `catia.md` §6.4 "The following incidence tails preserve separate parameter gauges" defines the first-tag and final-tag layouts when each has a unique tag position. Both guards match the tail `80 <0.5:f64le> 05 <f64le bits 3d00000000000000>`. The decoder keeps a valid first-tag reading, otherwise takes a valid final-tag reading, and reports `topology.endpoint-station-reading-inferred` with the selected reading and parameter.

**Need.** Obtain a real-file witness with an independently established endpoint station that distinguishes the two valid readings. Determine whether an owner relation or an additional selector identifies the layout.


### SN-09. A8 parameter-map interpolation and additional operand productions

**Question.** Which interpolation rule does `81 15` select between stored parameter pairs, and what do A8 class-`25` payloads beginning `84` encode?

**Known.** `catia.md` §6.7 defines the complete `82` two-operand sampled map, positional count, separate paired arrays, either co-curve orientation, nonnegative fit tolerance, active reference interval, and direct or class-`24` wrapper operands. A curve can be evaluated through its first pcurve and support without interpolating the map. The pair table contains no Cartesian poles.

**Need.** Resolve the interpolation selector before mapping arbitrary stations into the co-curve gauge. Parse the `84` operand production independently before admitting it as a two-operand map.

### SN-12. Serialized geometry-factory context and remaining support relations

**Question.** Which serialized relation identifies a consolidated pcurve's geometry factory and binds its remaining persistent support tags to identity-bearing records?

**Known.** `catia.md` §6.3 "When the `op1` support identity equals" defines the exact unique class-`0x19` binding, the unique cylinder compact-header operand binding, and the unique standard `00 33` carrier binding. Before the standard-carrier lookup, §7.5 outer alias rows canonicalize a raw `op1` tag only when exactly one retained alias row supplies one canonical surface-roster tag. Direct surface-support rows preserve their tag; grouped non-surface rows require one direct row in the same exact group. Duplicate raw tags, duplicate group targets, missing group targets, unknown geometry, and failed endpoint lifts remain unresolved. B5 object-stream references and allocation operands remain separate namespaces.

`catia.md` §6.3 "The compact tag is separate" defines factory-local tag scope and the separate addressing forms. Complete consolidated analytic and freeform carrier payloads without their own persistent surface tag supply geometry through independent construction or geometric witnesses.

**Need.** Identify the serialized factory context and any additional typed identity relation for support tags outside the admitted circle, cylinder-header, standard-carrier, and canonical-alias relations. Require a source-closed relation and its chart and endpoint invariants.

**Conflict.** A unique class-`19` record and a pcurve whose `op1` equals that record's tag can occupy the same source extent while their U intervals differ and the pcurve is not constant in V. Two distinct tags can lift to the same five-site geometric locus through different cylinder charts. Same-source containment, numeric uniqueness, and geometric coincidence do not identify the owning factory or object.

**Note.** Class-`5f` and class-`62` owner references can bind two class-`20` jets to consecutive spherical edge uses. Each jet interval equals its class-`25` source interval. The class-`06` compressed station controls need an independent decoding.

### SN-15. Additional standard-conic branch relations

**Question.** Which native incidence or chart relation selects a standard conic's edge interval when the row has no decisive display samples and the other witnesses in `catia.md` §5.8 leave the branch unresolved?

**Known.** `catia.md` §5.8 ranks the display samples of the edge-table row before every other witness. A row has no decisive samples when no visualization-point table applies to it, when the tables that apply disagree, or when a row without interior samples joins endpoints more than a quarter turn apart. For those rows the cylinder and torus witness point is the trimmed-face AABB center, and a branch is defined when one candidate's exact extrema fit all available incident-face boxes. The same bounds block exists on plane, cone, and sphere records. A box center is a spatial bound, independent of an edge's angular interval.

**Note.** The bounds-excess inference in §5.8 selects the same arc as the display samples on the ellipse rows that have both witnesses. The inference keeps its loss on a row without decisive samples.

**Need.** Establish a source-bound parameter or boundary incidence for a conic row without decisive display samples.

**Conflict.** A cylinder face's AABB-center azimuth can lie about `1.38e-7` radians beyond an edge endpoint. Strict angular containment then selects the complementary arc, whose extrema exceed the face box by more than 3 mm. The native face box and the short arc of the STEP export of the same model select the other interval.

### SN-17. Unbound fixed-nine carrier context

**Question.** Which source-closed relation supplies carrier context for a fixed-nine parameter rectangle when the seven-record owner chart is absent?

**Known.** `catia.md` §6.4 "A fixed-nine numeric tail stores" defines the inline parameter rectangle and its separate carrier context. Tagged alternating and width-coded numeric tails also store a conservative Cartesian envelope of the limited surface section. The local backward-reference walk resolves topology allocations; it does not select an identity-free carrier. The admitted seven-record chart provides an exact carrier relation, independently of the reference dialect.

**Need.** Identify another source-closed carrier relation before evaluating an unbound rectangle as owned geometry. Preserve the parameter and Cartesian lanes independently of whether that relation resolves.

**Conflict.** Each tagged packet admits at least one A5 geometry candidate under domain, corner, and 25-by-25 interior checks, and a packet can admit several candidates. Candidate uniqueness supplies no serialized identity. An alternative carrier can pass the corner-box test but fail at interior sites. Its U domain can also end 0.0010119222600337707 parameter units below the stored rectangle; the interior comparison uses the common domain. Neither numeric proximity nor envelope containment assigns a carrier.

**Note.** The all-compact face-boundary predicate remains separate. Tagged alternating and width-coded envelopes do not bind a standard face by its AABB or by source position.

### SN-18. Eight-reference construction identities

**Question.** Which objects do the last three references of an eight-reference class-`37` construction select, and which source relation proves their geometric roles?

**Known.** `catia.md` §6.4 "An eight-reference B-family" defines the complete reference program, both control tuples, zero lane, terminal, and source-local rolling-ball carrier relation. Ordinary local owner/node joins use the checked successor relation; closed four-edge preludes use the separate ninth-identity-plus-ten relation. Neither local relation supplies a standard face ordinal. Standard face order belongs to the independent surface roster, whose complete rows contain no owner or node identity field.

**Need.** Resolve the referenced objects in their actual allocation or factory namespace and verify their geometry against the rolling-ball center and limiting loci before assigning those roles. Preserve every unassigned reference and addressing form.

**Conflict.** The public generic-fillet description lists center points, first limit, and second limit. The serialized jet stores first limit, second limit, and center instead. Public constructor descriptions therefore do not establish bridge wire order. Three references of one construction can follow the numeric pattern `[base+3,base,base+2]` and have no retained outer alias-row target; that pattern alone supplies no locus identity.

**Note.** Joint adjacency refinement of independent standard and STEP topology can assign every face of a part uniquely. A face graph with indistinguishable face pairs admits an exact graph isomorphism without a unique face assignment. Those geometric/topological associations do not turn a local owner integer into a standard ordinal.

### SN-23. Class-`0x61` roster controls and member identities

**Question.** Which owning contexts select roster controls `3` and `8`, and which native relation selects the current result from multiple valid body roots?

**Known.** `catia.md` §6.4 "Member bits retain serialized occurrence order" defines the reference forms, packed control, occurrence bits, and closure. Source-closed class-`65`/`60`/`61` chains with a one-child class-`60` owner use control `1`. A one-child allocation list does not by itself identify the owning domain. The wide control-`1` roster binds its members through the allocation widths in the frame headers. Control `3` identifies the sheet-group roster form in §6.4, with the member orientation relative to the carrier chart normal. The owning domain of control `8` remains open.

`catia.md` §3.1 "A `CATSeeBodyCont` visible-body list" defines the visible result-body selection through absolute allocation ends in the declared `CGMGeom` stream. Those ends are compact running sums, signed header-delta addresses, or width-4 identity tokens. A resolved list omits every other class-`5b` flag-`13` frame on the same source, including a body root or a backward root. The decoder counts each omitted valid body root in a consolidated stream and each omitted closed class-`5b` group in an object stream and charges `topology.unselected-bodies-retained`, stating the assumption that each omitted group is an earlier state or a hidden body; the native records stay retained.

For a sheet group named by a resolved visible-body list, the decoder assumes one means forward and zero means reversed. It turns the loops with the face and reports `topology.owned-patch-sense-inferred` for every such face, including planes and rolling-ball carriers. A contrary display vote reports `topology.boundary-direction-assumed` and leaves the selected sheet direction unchanged.

**Need.** Check the member bit against an independently oriented surface before and after selection of the same sheet, including a display mesh that shows the other side. Resolve a visible-body list whose allocation ends are absent from the declared `CGMGeom` journals and identity tokens, and result selection in other container forms. Verify the chart parity of the offset, ruled, and extrusion carriers, whose sheets charge `topology.owned-patch-sense-inferred`. Establish a selector oracle for control `8`. Save a part with a hidden body, and find the record that tells the group of that body from the earlier states that a non-empty list does not name.

**Conflict.** A source-local roster and the current shell can have different cardinalities, for example 53 members and 700 faces. Descending numeric reference order agrees with independent face-orientation sequences, but numeric order alone does not supply an allocation-to-standard identity relation. A counted class-`61` roster can store `80+n`, `n` allocation references, packed control bytes, and terminal `03` with no zero byte between the last reference and the packed word. `catia.md` §6.4 "**Counted `b2/b3/b4 03 61` roster:**" and the sheet-roster sentence in the same section admit that optional zero. Member references of the no-zero form resolve to flag-`03` class-`5f` faces on some rosters and leave other rosters unresolved.

### SN-25. Local boundary-domain location and final identity

**Question.** Which controls select the location of a local boundary domain, and which source-closed relation attaches it to final topology?

**Known.** `catia.md` §6.4 "**Adjacent `5f,62` relation:**" defines the local face-to-boundary-domain incidence, paired counted lane, fixed-nine dialect, scoped adjacency, and occurrence identity. A local domain may be open or repeated. The class-`5f` terminal and counted tail do not assign outer, inner, or immersed location. Carrier-chart and simple-cycle evidence are independent refinements.

**Need.** Resolve location and complete member identities before forming a neutral loop. Establish a separate unique geometry or topology relation before attaching that loop to a final face. Preserve unresolved and repeated local domains.

### SN-37. Owner boundary allocation and control meanings

**Question.** Which allocation-scoped relation maps a closed owner boundary to the standard face and edge-support records?

**Known.** `catia.md` §6.4 "A fixed-nine packet has a closed owner-boundary cycle" defines the typed cycle and its endpoint closure. The fixed-nine and counted-owner grammars preserve distinct reference forms and tails. The counted numeric-tail and adjacent A5 chart production constrain a standard face carrier through its stored bounds and vertices. The class-`5b` interval prefix and class-`5c` parallel reference/item lane have bounded structure; neither assigns a standard support identity. A contiguous ten-record boundary block closes under the five-reference edge grammar or uses the separate four-reference edge production. A closed four-edge graph with nine allocation references has a five-byte or a 62-byte tail. A graph with a 62-byte tail is retained by the fixed-nine native route or uses the counted allocation-reference grammar. These populations have different admission rules.

**Need.** Establish a source-closed allocation bridge to standard support identities. Assign the class-`5b` interval frame and suffix, class-`5c` item and terminal meanings, and the remaining owner-tail controls from an independent semantic relation. Broader counted-packet cycle projection requires its own complete endpoint and source-closure rules.

**Conflict.** The proposed universal face-node offset `target − final_owner_reference = m + 1` for a second owned-child operand `m ≥ 2` has source counterexamples: `m=2` with difference `0`, and `m=6` with difference `−7`. The bounded `27 03`/`27 05` prelude with difference `+10` remains a separate admitted relation. Numerical overlap across source namespaces does not establish an identity join.

**Note.** Existing native retention of copied control frames and copied owner frames passes full model checking. The existing typed boundary cycles match independently reconstructed source endpoints. Unassigned meanings remain open; no cross-source geometry binding follows from these structural results.

### SN-38. Two-edge sheet face orientation

**Question.** Which native relation assigns the absolute face sense of a closed two-edge sheet relative to its surface chart?

**Known.** The class-`62` complement relation determines the endpoint pairing of isolated closed two-edge faces. In the CATIA STEP export, a curved face of this form has forward sense and a selector-`d8` planar face has reversed sense. Planar face boundaries and areas agree with native pcurve lifts independently of their sense. The last singleton class-`61` record before the boundary owner has occurrence bit one on the curved face and bit zero on a selector-`d8` planar face; a tilted planar face has bit one.

**Need.** Prove the last singleton class-`61` to selected-face identity beyond an isolated one-face source and establish its chart-parity rule for additional surface carriers. A tilted planar face can also use carrier and pcurve productions outside the currently decoded variants.

### SN-41. Trimmed-face box extent

**Question.** Which construction produces the stored trimmed-face AABB of a curved face, and what bounds its distance from the exact face extent?

**Known.** `catia.md` §5.8 "A standard circle without an admitted native edge support" retains a witnessed ellipse interval whose extrema exceed a face box beyond the `2e-3` mm allowance when its complement exceeds that box by more, and charges `geometry.conic-branch-bounds-inferred`. The box of a standard face can exceed the exact face extent by more than binary32 rounding, and it can lie inside the extent by more than `2e-3` mm. The following readings are falsified:

- The box is the exact trimmed extent: cylinder faces can fall short by more than `2e-3` mm.
- The box covers only the boundary vertices: half-cylinder faces whose four vertices lie in one axial plane reach `11.1091` mm from that plane at radius `11.1125` mm.
- The box is a control-net or conservative bound: it never exceeds the exact extent.
- The shortfall is binary32 rounding: `3.4e-3` mm is several hundred ulps at the coordinate scale.
- The shortfall follows a fixed angular step: under one tolerance, a face of radius `2.197` mm falls short by `7.3e-3` mm and a face of radius `11.1125` mm by `3.4e-3` mm.
- The shortfall is bounded by `0.01` mm: the per-document peaks fall in two groups, `0.0034`–`0.0100` mm and `0.020`–`0.26` mm.
- The bound scales with part size: in the first group the peak stays at or below `0.0100` mm for part sizes from `4.8` to `780` mm.
- The saving release selects the bound: documents saved by the same release fall in both groups.

The two groups match a tessellation chord tolerance that differs between documents. The trim mesh stores handles without coordinates, so a mesh-vertex box has no direct check.

**Need.** A stored or derived per-file tolerance replaces the smaller-excess rule with a containment test, and removes the loss that rule records.

### SN-4565D. Owned-patch extrusion directrix range forms

**Question.** Which range lead and pcurve support does a class-`24`/`25` owned-patch extrusion directrix store?

**Known.** `catia.md` §6.5 "**`b2 03 24/25`**" admits the 16-byte lo/hi range, the `0x84` lo/hi range, and the `0x85` hi range. A class-`24` wrapper can store range lead `0x86` and one binary64 upper bound. A class-`20` jet on an owned-patch extrusion chain can name a class-`2e` alias of an `a8 03 34` tensor. A class-`21` pcurve on such a chain can store compact kind `ad`. §6.4 lists class-`21` prefixes `1a`, `1e`, `16`, `3a`, `3e`, and `7e`.

**Need.** Save a sheet whose extrusion directrix uses the `0x84`, `0x85`, or `0x86` range. Compare the lifted extrusion chart with the stored face vertices.

## 4. Object stream

### OS-02. Class-`0x5f` terminal controls

**Question.** What is the semantic difference between terminal controls `03` and `05` in a `b5 03 5f` face?

**Known.** `catia.md` §6.7 "`b5 03 5f` (per-face node)" defines both terminal forms and retains them independently of loop location and face orientation. On outer loops with complete line-only pcurves, the terminal can contradict a direct terminal-to-winding assignment, and the exterior loop control agrees with every measured winding. The terminal value can also differ from a referenced loop's primary control. These are different control fields.

**Need.** Establish the terminal's writer-level meaning and selection rule through an independent source relation. Shared byte encodings alone do not assign allocation-addressing semantics.

**Conflict.** A retained quote of a face frame can name face and loop identities that are each 4 less than the identities in the source frame. The terminal is `05` in both descriptions. The source bytes govern the identity witness.

### OS-04. Body dimension of a closed sheet group

**Question.** Is a consolidated sheet group with closed edges a volume when it references its class-`61` roster with no class-`65` record between them?

**Known.** `catia.md` §6.7 "The chain states the kind of the body" gives the rule of an object stream: a class-`65` record is a volume, and a group without that record is a sheet, also when its edges close. A consolidated stream has the same record classes. The decoder reads a consolidated group with closed edges and a non-zero enclosed volume as a solid and charges `topology.closed-shell-solid-inferred`. An object stream without a resolved visible-body list has no selected group, and its body kind comes from edge closure.

**Need.** Save a part with one solid and one closed surface as a consolidated stream, and compare the class-`5b`, class-`65`, and class-`61` records of the two bodies.

### OS-06. Object-stream edge terminal controls

**Question.** What is the semantic difference among edge terminal controls `01`, `02`, `21`, `22`, `25`, `26`, `29`, and `2a`?

**Known.** `catia.md` §6.7 "`b5 03 5e` (edge node):" defines the common edge record and its topology incidences. The eight terminals have exact single-byte allocation-reference decompositions. Distinct edge objects with identical five ordered references can use different terminals, as specified in `catia.md` §6.7 "Distinct edge objects can have identical ordered curve".

**Need.** We must determine the terminal's selection rule and the allocation context that selects its value and form. Equal edge geometry and endpoint incidences do not supply that rule. A fresh native writer needs evidence for the terminal; existing records retain their exact byte.

### OS-4565. Remaining object-stream surface classes

**Question.** Which directrix or profile does a `b5 03 2c` or `b5 03 2d` record name in the forms below, and which chart does it have?

**Known.** The directrix of a `b5 03 2c` payload with two `u32le` arc numbers can be a class-`23` record of two class-`18` or class-`20` references followed by `81 03` and binary64 values, or a class-`24` record that stores `00 00` after `81` and four zero bytes after its three binary64 values. Those forms are not the admitted directrix. A `b5 03 2d` record with a class-`24` profile over an `a8 03 15` space curve is not an admitted revolution. An owned-patch class-`2d` revolution can name a class-`24` wrapper whose curve is class `0x1b`. `catia.md` §6.7 does not describe that curve. A `b5 03 2d` payload can store the profile controls `01 11`, a scalar other than one after the angular scale, and the byte `09` before the angular middle. The product of the angular range and that scalar, divided by the angular scale, is then one full turn. The decoder does not admit that payload. A `b5 03 19` circle on an `a8 03 34` surface can store two compact values other than `05 05` after its center. They are consistent with the numbers of the knot intervals that the two center coordinates count from, and those circles are not read. A consolidated run can store class-`5f` faces, class-`62` loops, and class-`5e` edges that are not the reference-plane complex of §3.2, including class-`28` cylinders. The owned-patch sheet reader does not assemble that run.

**Need.** Save a solid whose class-`2c` record has a class-`23` or extended class-`24` directrix, and compare the chart with the stored vertices of that solid. Save a solid whose class-`2d` record stores `09` before the angular middle, and compare that byte with the profile and with the stored vertices. Save a solid with a circular edge on a freeform surface, and compare the two values after the center with the knots of that surface. Save a solid whose consolidated class-`5f` run is not the reference-plane complex and compare its faces with that run.

## 6. E5 `0D 03`

### E5-05. Higher-topology root signs

**Question.** Which higher-topology relation does `H_root` encode, and how does a root with `H_root=−1` or `S_root=+1` compose orientation?

**Known.** The lane is `H_root, R_face[0..face_count], S_root`. The face-aligned word starts at index one. A root named by a class-`0x01` body stores `H_root=+1` and `S_root=−1`. A root that names class-`0x00` faces and is named by no class-`0x01` body stores `H_root=+3` and `S_root=−1`. Both productions give `g_loop=q_loop×F_face×R_face×S_root`; `H_root` does not enter that product.

**Need.** A save whose class-`0x08` root stores `H_root=−1` or `S_root=+1`. Compare that sign tape with the face roster and with the stored display mesh of the same save.

### E5-07. Sampled correspondence interpolation

**Question.** What interpolation and derivative rules apply between mode-5 correspondence sites?

**Known.** The complete mode-5 layout, facet order, sample pairing, independent parameter directions, accuracy and fit fields are specified in `catia.md` §9. The samples define corresponding sites. Two sites alone do not prove an affine map between different curve parameterizations.

**Need.** Determine the interpolation rule from the producer's equivalent-parameter implementation or an independent interior-parameter witness.

### E5-11. Active extrapolation continuation

**Question.** What scalar roles and control values define an active E5 NURBS extrapolation branch?

**Known.** `catia.md` §9 "The E5 `0xaa` current-limit program" defines the limit and affine fields. Class `0xaa` has one extrapolation control. The E7 surface program has three flags, eight continuation scalars and six suffix controls. Zero controls disable extrapolation. The knots and poles of an E7 record with active extrapolation include the extrapolated arcs: the lifts of shared edges on such a surface agree with the adjacent facet in the stored knot parameters. The decoder uses them as stored and reports `geometry.e5-nurbs-form-assumed`. Sheet-owned tensor suffixes retain two compact descriptors and optional counts. Unapplied descriptors, flags, and continuation scalars are reported with `geometry.surface-extrapolation-not-transferred`.

**Need.** We must identify an active branch before interpreting its continuation fields. Establish the knot remap, reversal, and restriction for descending or changed active limits before admitting new chart-changing forms.

### E5-4565. Tied feature-stage face rosters

**Question.** When two or more class-`0x01` bodies have face rosters of equal maximum length and no stored coordinates select one, which body is the result body?

**Known.** `catia.md` §9 selects the result bodies by the counted `05 08 01` vertex tables, or by the compact face meshes when the file stores no table. Longest rosters that store one result are that result. The tie remains when the file stores no counted table and no compact face mesh, when the vertices of a tied roster do not lift, or when the stored coordinates admit two rosters with different shapes. The decoder then transfers the last longest roster in stream order and reports `topology.e5-stage-tie`. A stored selection can name another roster than the last one. A compact face mesh does not count its vertices, so it does not separate two rosters on the same positions. The decoder then takes the roster with the most faces and reports the same loss.

**Need.** A save whose tied rosters have different shapes and that stores a display mesh, a face color list, or a mass property of the visible body. Compare each roster with that stored state.

### E5-4565A. Class-`0xd4` surface references

**Question.** Does a result face whose surface is a class-`0xd4` record lie on the class-`0xe7` surface that record names?

**Known.** `catia.md` §9 reads a class-`0xd4` payload as `81` and one reference to a class-`0xe7` surface with no offset. The result-body walk uses that named surface and reports `geometry.e5-referenced-nurbs`. Stored coordinate rows of transferred faces agree with the named surface. The stored display mesh of each transferred face lies on that named surface within the stored sag.

**Need.** Saves of a part whose class-`0xd4` faces have stored vertices or a stored display mesh. Compare the face vertices and mesh with the named class-`0xe7` surface.

### E5-4565B. Curve-support correspondence programs that match no production

**Question.** What parameter correspondence does a curve support state when its mode-`3` or `5` program fails a numeric check, or when it has more than one co-facet?

**Known.** `catia.md` §9 gives the mode-`1`, `2`, `3`, and `5` productions and their bit-exact and 32-ULP checks. Such a support keeps its facet references, and a transferred result that reaches it reports `geometry.e5-support-program-unread`. The unread forms are: a mode-`5` program whose outer co-facet sites differ from the useful co-facet limits in the last bits; a mode-`5` or mode-`3` program whose fit tolerance is not a copy of map accuracy; and a mode-`5` program with a site outside its limits. A support with three references and two mode-`3` programs stores the count `82` and, for each program, `mode:u8 00`, the reference limits, map accuracy, the co-facet limits, scale, and offset; the active reference limits, the fit tolerance, and a zero `u32le` close the record. The transferred edge does not use the correspondence.

**Need.** A save of a body whose edge stores such a support, with a point feature on that edge at a stated ratio of its length. Compare the point parameter on both facet pcurves with the stored limits, sites, scale, and offset of the support.

### E5-4565C. Edge and face record tails

**Question.** What do the flags, the word, and the attribute of a class-`0xff` edge tail state, and what does the byte `01` at the end of a class-`0x00` face state when a body names that face?

**Known.** `catia.md` §9 gives the packed and wide edge tails and their sense. The word is `0` or `2`. An attribute with flag `0x08` stores two references, a `u32le` of value `2`, and one `f64le`. An attribute with flag `0x04` has type `0x02a4` and starts with two references. The face byte is `00` or `01`. A face with the byte `01` that no body names is a datum face. A transferred result that stores an attribute, a nonzero word, or a face byte `01` reports `topology.e5-record-tail-unread`.

**Need.** Saves of one body that differ in one edge or face property, such as a tangent-edge tolerance or an edge color. Compare the tails of the changed records.

### E5-4565D. Rare surface and pcurve record forms

**Question.** What do the E5 surface and pcurve forms that report `geometry.e5-form-assumed` state, and what do the unread forms state?

**Known.** `catia.md` §9 gives the class-`0xd2` extrusion (including a class-`0x6e` parallel offset profile and a fitted profile on a decoded non-planar carrier), the class-`0xd3` revolution, the class-`0xd7` offset surface over a class-`0xe7` surface, the class-`0xf3` ruled surface, the class-`0xf2` plane wrapper, the class-`0xf1` wrapper with six or seven references, the class-`0xd6` offset result (kinds `0`, `1`, `3`, `5`, `6`, and `8`), and the class-`0x98` and class-`0x9b` pcurves. Edge ends on these faces agree with the shared edges and with stored coordinate rows. A transferred result that uses one of these forms reports `geometry.e5-form-assumed`; a class-`0xd6` result that is a plane does not report it. The readings for class `0xd7` and class `0x6e` are unconfirmed by independent saves. These forms leave a face without its surface: a class-`0xf1` payload with eight references, a class-`0xd6` tail kind other than `0`, `1`, `3`, `5`, `6`, and `8`, a class-`0xd7` record whose base is not a decoded class-`0xe7` surface (such as class `0xd8`), and a class-`0xd3` revolution whose reference facet lies on a surface that is not a plane. A class-`0x9b` pair of functions that states no conic and no plane section leaves the face unread. Class `0xfb` is unread when a face names it. A face on a class-`0xd8` record whose maximal section limits are wider than the current ones can use the section past the limiting points, to a total opening that can exceed π. The neutral rolling-ball jet states a section only between its two limiting points and an opening below π. The pcurves of a face on a class-`0xd8` record can also run past the last knot. The record does not store the surface there.

**Need.** For a reported form, a save whose stored vertices or display mesh lie on a face of that form. For an unread form, a save whose stored vertices or display mesh lie on the face. Compare the lifted edge ends and the display mesh with the face.

### E5-4565E. Early geometry records of the first generation

**Question.** What are the payload fields of the classes `0c`, `a0`, `c0`, `c1`, and `d3` in the oldest big-endian geometry stream, whose header text starts with `CGA-V2R1`?

**Known.** `catia.md` §9.1 gives the stream header, the wide record frame, and the payload fields of the later streams. The frames of the oldest stream tile in the same way, and its other classes have the same fields. The payloads of these classes have other lengths: the big-endian `c0` payloads of 50 bytes (`>IIIdIddIIH`) and 80 bytes (`>IIIIdIddIIddIIHH`), and the `c1` payload of 92 bytes (`>IIIHHII2d2I2dd2d2H`), are observed, and topology records in that stream use sub-class `2` layouts that differ from the sub-class `0` layouts of `e5 0d 03`. A big-endian record of class `69`, `78`, `aa`, `d2`, or `e7` is also unread, because its numbers after the first references have no confirmed layout in that byte order. The decode reports `geometry.e5-early-record-unread`. The meaning of the identities and of the scalars after `0.001` in the stream trailer is not known.

**Need.** A second save of that generation, and one later save of the same model, to align the fields of each record.

## 7. Container and route selection

### CN-01. CATProduct, CATShape, and CGR decode path

**Question.** Which detection and variant productions admit `.CATProduct`, `.CATShape`, and `.cgr` documents, and which production transfers their assembly or tessellated structure?

**Known.** `looks_like_catia` admits any `V5_CFV2` prefix regardless of the document kind, and detection scores that admission `High`. `catia.md` §3.1 and `classify_v5_with_outer` classify a declared `CATPrtCont` as a part, a declared `CATProdCont` or `CATMechProdCont` as a product even when `CGMGeom` or `CATSeeBodyCont` is also declared, a declared `CATDrwCont` as a drawing even when `CGMGeom` or `CATSeeBodyCont` is also declared, and otherwise a geometry class as a part and a shape class as a shape. `ContainerSummary` reports the classified kind. `identify_variant` still runs for every `V5_CFV2` container, and `variant.rs` names only `CATPart` storage families; a product or drawing with container declarations and no 3D body store classifies as `NoGeometryStore`, and any other layout scores `Unknown`. `catia.md` §3.7 gives the product structure of a document that stores an object graph or a legacy run: definitions, instances, components, and placements. `catia.md` §3.8 gives the drawing structure of a `.CATDrawing` `CATDrwCont` object graph: drawing set, sheets, paper formats, and placed views. A product or drawing container without such a structure, and every shape and graphical-representation container, charge `source.non-part-document-kind`. The block whose tail is `3b 10` and sixteen zero bytes is the document's own save-time name (`document_name`, root `source_name`); it is not an instance path. `container.rs` (`external_references`) retains a `.catpart`, `.catproduct`, `.catdrawing`, `.catshape`, or `.cgr` target as an external-document reference when the `CATStorageProperty` block names another document. An instance without a stored position stands at the frame of its assembly. For an object graph, the constraints and the joints of such instances confirm this. For a legacy run, the decoder charges `assembly.instance-placement-assumed`.

**Need.** CATShape and CGR still need an admission decision for tessellation. The assumed placement of a legacy instance has no direct check: save a product with one such instance and a constraint between it and a second, moved instance, and compare the stored connectors at the frame of the assembly. A product container that declares neither `CATProdCont` nor `CATMechProdCont` and whose `Data` stream does not identify a product still transfers no structure.

### CN-4565B. Connections of a product that do not transfer

**Question.** What do the connections state that `assembly.constraints-not-transferred` counts, and which stored value marks a constraint that is not updated or that is broken?

**Known.** `catia.md` §3.7.6 to §3.7.9. These connections do not transfer: a constraint of type 14; an active fix constraint with the reference 1; and a `ConstraintASM` record without an `ftype` field. `assembly.feature-inputs-not-transferred` counts the connections of an assembly pattern, symmetry, split, or Boolean operation, which name no constraint record. `assembly.connector-geometry-unread` counts the elements whose carrier is an edge, a cylinder, a cone, a sphere, or another surface. An `__UpdateError` attribute is always null, also on constraints whose stored geometry does not satisfy the relation. The integers `mode` 0 and 1 transfer as the option `catia:mode`. The orientation 0 occurs on constraints whose planes have equal normals and transfers as a native alignment.

**Need.** A product with one fix constraint relative to the assembly and one constraint of type 14, saved again after a component is moved without an update and after one element of a constraint is deleted. Compare the constraint records, their value records, and their attributes between the saves.

### CN-4565G. Relation of the constraint types 6, 9, 15, and 17

**Question.** Is type 6 a coincidence of two curved faces, is type 9 a tangency at a point, is type 15 a perpendicularity, and is type 17 a tangency along a circle?

**Known.** `catia.md` §3.7.7. The stored positions satisfy these relations for type 6 between cones and for the types 9 and 15. Few designs store these types. Some type-6 constraints between cylinders are not satisfied by the stored positions, and no constraint of type 17 has two elements with a readable position. The decoder charges `assembly.constraint-kind-assumed`.

**Need.** A product with one updated constraint of each of the four types, and a type-6 constraint between two cylinders of equal radius and one between two cylinders of different radii.

### CN-4565C. Rank of the color of a component

**Question.** Does the color of a component override the colors inside it where the mask of its `VPAsm` value names the color, and yield to them where the mask does not?

**Known.** `catia.md` §7.4. The last byte of a `VPAsm` value with bit `20` names only attributes that the value stores. The stored records do not state which color the application displays. The decoder charges `assembly.component-color-rank-assumed`.

**Need.** A product that places one colored part two times, with a color on each instance and the inheritance of that color set on one instance only. Compare the mask of the two records with the displayed colors of the two instances.

### CN-4565D. Frame of the position of a nested instance

**Question.** Is the `_Position` of a nested instance a position in the frame of the component that directly holds the instance, or in the frame of the root product?

**Known.** `catia.md` §3.7.4. The position differs from the position that the component gives the instance, and the constraints between components agree with it. Where the outer instances stand at the frame of the root product, the two frames are equal. The decoder reads the frame of the component and charges `assembly.nested-placement-assumed`.

**Need.** A product with a flexible sub-assembly that is moved and turned, with one component of the sub-assembly moved and constrained to a component of the root product. Compare the two connectors in the frame of the root product under each reading.

### CN-4565E. Parameters of another document

**Question.** Which component of a product holds the parameter that an input or output with a descriptor names in a formula or another relation?

**Known.** `catia.md` §7.3 and §3.7.2. The descriptor of the operand stores a document identity, a time, and an entity. Its document identity names a container of the other document and does not equal the document identity in a document link of an instance (§3.7.3). A value record with a `RefRefLink` field, and a member of an `ExternalParameterSet`, stores the value of such a parameter. The decoder charges `history.external-parameter-unlinked` for the formulas, for the relations of §7.3.5, and for these values in the parameter sets and in the user properties of definitions and instances.

**Need.** A product and its component documents where a formula of the product drives a parameter of a part. Find the record of the product or of the part that relates the identity of the container to the identity of the document.

### CN-4565F. Activation states of zero

**Question.** Does the number 0 in `_ComponentActivationState` leave an instance out of the product, and does the number 0 in `_ActivateBOM` leave it out of the bill of materials?

**Known.** `catia.md` §3.7.2. The number is 0 or 1. An instance with an activation state of 0 can have the show state shown, so the state is not a visibility. The decoder charges `assembly.activation-assumed`, also for a nested instance with an activation state of 0.

**Need.** A product with two instances of one part, saved again after one instance is deactivated, and saved a third time after the other is removed from the bill of materials. Compare the two attributes.

### CN-4565. `CATDocumentProperty` part number, nomenclature, and revision

**Question.** Which bytes of the `CATDocumentProperty` stream store `PartNumber`, `Nomenclature`, and `Revision`?

**Known.** `catia.md` §3.3. Those three names are not framed ASCII or UTF-16 text in the stream. The specification-tree tokens `_PartNumber`, `_Nomenclature`, and `_Revision` belong to another record.

**Need.** The octet-array layout that stores the three values, checked against the document's own save-time name.

### CN-02. FBB-only and E5 coexistence route golden

**Question.** Which frozen fixture pins route selection when a partial FBB-only spine coexists with a coherent E5 walk?

**Known.** `catia.md` §1 and `families/scan.rs` (`identify_variant`) state the precedence: a coherent E5 walk supersedes a partial FBB-only spine but not a complete standard spine. Every dialect-registry witness fixture selects one variant at a time: `fbb_only_fallthrough.catpart` witnesses `catia:fbb-only` and `e5_circle.catpart` witnesses `catia:e5-stream`. A fixture with both a partial spine and a coherent walk is still missing.

**Need.** A frozen coexistence fixture must pin the E5 route selection and its golden snapshots before the precedence rule counts as covered. The documented precedence and the single-variant witnesses leave the coexistence branch uncovered.

### CN-4565A. Geometry with no selectable store and no coherent E5 walk

**Question.** Which form does the geometry have in a file that matches no family?

**Known.** `catia.md` §1 separates the file that stores no geometry from the file of an unknown layout. The nested stream store (§3.2) and the early geometry streams (§9.1) follow the logical order of the outer streams. A nested store with an FBB face run that no edge-table grammar admits takes the object stream as its topology. A file that is still `Unknown` has no nested store and no coherent E5 walk, and it holds a boundary-representation marker or declares no container. The decoder then reports `source.dialect-unverified` and `geometry.brep-not-transferred`.

**Need.** The grammar of the edge tables of those stores.

## 8. Appearance

### AP-01. `SelectingFeatureForColorUuid` presentation target

**Question.** Which presentation object does `SelectingFeatureForColorUuid` select?

**Known.** `catia.md` §7.4 "A `FeatureForColor` schema selection can carry" defines the color, selector atom, and UUID-named entry as distinct source values. Their framing does not assign a B-rep face. Governing FBB rows independently supply effective face colors for each transferred standard face population.

**Need.** An independent presentation-object incidence must establish the selector's target namespace. A face-selector rule must identify a native face independently before binding its appearance.

**Note.** A `FeatureForColor` group can carry a black-alpha-127 asset, selector atom `1`, and UUID-named atom `12` while all its governing FBB rows store a pale-blue face color. In the AP242 export of the same model, the black style reaches annotation-curve and tessellated-annotation occurrences and zero advanced faces. These groups supply no face-selector witness.

### RW-01. Extended rational weight-row controls

**Question.** Which non-palindromic A5 weight-row controls select reflected columns and leading repeats?

**Known.** Controls `0003` and `0007` in command `01` expand a complete symmetric row. Additional command-`01` controls and command `05` admit finite row programs under a reflected-column mask and leading-repeat reading. The decoder reports `geometry.surface-weights-inferred` when it emits that reading.

**Need.** Independently authored rational surfaces that distinguish each mask bit, leading-repeat count, and consumed scalar count.

**Conflict.** The extended controls previously failed the row-prefix gate. No decoded rational NURBS surface validates these extended readings.

**Note.** The legacy symmetric and flat-grid forms retain their established readings.

### CT-01. Operand-only cylinder trim bounds

**Question.** Which record supplies the V endpoints of a cylinder-side
class-`18` line with operand-only control `1d`, and which relation assigns
the lower transverse trim's V coordinate?

**Known.** A class-`18` control below `20` omits fields through bits
`04`, `08`, and `10`. Control `1d` omits all three scalar fields and carries
an empty scalar lane. Control `12` stores two U endpoints with V equal to
zero. A cylinder support separately stores ordered V limits. These support
limits do not establish the endpoint parameters of an operand-only side.
Scalar controls `0d` and `0e` store only the constant coordinate. On a bounded
plane or cylinder, the decoder uses the carrier limits as the varying
interval and reports `topology.trim-interval-from-carrier-bounds` with the
record position and substituted limits. The loop joints restrict the
resulting trim interval; the carrier limits remain an inferred search domain.

**Need.** Save a bounded plane and a trimmed cylinder with a nonzero lower
V limit and axial sides. Change the lower trim, save again, and compare the side operands,
endpoint selectors, support limits and ring records to identify the
stored endpoint relation.

### SN-42. `b2 03 27` extended bitmasks

**Question.** Which additional `layout`/`frame` bits can occur on `b2 03 27` bitmask planes?

**Known.** `catia.md` §6.5 defines `b2 03 27` bitmask planes for `(layout & 0x8f) == 0x84` and `08 <mask> <frame>` with `frame` in `0x18..=0x1f`.

**Need.** Author bitmask planes across tilted axes and compare the layout masks.

### SN-43. Zero-thickness standard plane normal sign and antipodal semicircle fallback

**Question.** Which stored record field resolves the normal sign of an axis-aligned zero-thickness standard plane lacking a trim frame or `b2 03 27` carrier, and which witness resolves antipodal semicircle pairs lacking differing opposite face centers?

**Known.** The decoder assigns the zero-thickness plane normal sign relative to the part AABB center with `geometry.plane-normal-inferred` and assigns ambiguous antipodal semicircles from loop ordering with `geometry.antipodal-semicircle-inferred`.

**Need.** Compare standard plane pocket floors and antipodal cylindrical bosses across opposing body orientations to establish any remaining unparsed orientation field.

### SN-4565. Indexed visualization attribute words

**Question.** What do the finite binary32 words in an indexed visualization attribute prefix represent?

**Known.** `catia.md` §5.4.2 defines the prefix `01 00 01 k` for `k` of 1 or 2, then `entry_count * k` finite binary32 words and the coordinate mode byte. The prefix occurs with both coordinate modes. The decoder requires the words to be finite and does not read them as coordinates. Endpoint binding still uses the reconstructed table rows.

**Need.** A stored use of those words that is stable across releases, checked against a coordinate or a scalar already decoded from the same table.

### SN-4565A. Vertex-pool handles without an edge table

**Question.** Which rank maps a facet handle to a vertex-pool row when the store has no edge table?

**Known.** `catia.md` §5.2 does not admit a topology spine without edge rows. On a regular-motif body that has an edge table, first-occurrence order allocates the vertex rows, and lexicographic row order does not bind endpoints.

**Need.** One handle-to-row map must reproduce the stored trim frame on every in-pool chain and must close each face boundary before those handles select vertex coordinates.

### SN-4565B. Inline point runs after an FBB group

**Question.** Which boundary and which curves does a counted table of `03 <n> 01` inline point runs describe when its store does not state them?

**Known.** `catia.md` §5.2 reads the point-run tables, binds each row to two faces by the directed boundaries of the display triangles, and pairs the face run with the surface population. `catia.md` §5.5 reads the `52` row that states the curve of each edge row. The boundary segments of the display triangles state the same two faces as the stored face references where a store holds handle rows and `60` rows. A `60` row stores two face references and a `52` row stores none. A cone record whose last parameter is not less than `π/2` stores a point on the axis, the axis, and no half-angle. The decoder takes the radius and the half-angle from the display vertices of the face and charges `geometry.point-run-cone-fitted`. A spline `52` row names a curve object by its tag and stores no curve. The object can be in another stream of the file.

**Need.** A save whose point-run store has no display triangles, or whose triangles do not bind every row. A save in which the tag of a spline `52` row names a stored curve, compared with the samples of its edge row. A save whose freeform core names a carrier that no stored face or alias resolves. A save of a cone of known half-angle, to find the field that states it in such a record.

### SN-4565E. Runs of a standard display boundary that no edge row states

**Question.** Which edge row does a run of a display boundary use when no row stores its points, and how do the rows of a face join when two of its boundaries meet at one position?

**Known.** `catia.md` §5.4 divides each trim cycle into runs and gives each run the row with the same positions and the same table entries. A run can hold other entries than the only row between its positions; the decoder then takes that row and charges `topology.boundary-run-row-inferred`. A row that repeats one owner face states one of its two faces. The free run through the entries of the row, against its first use, gives the other face. When no free run goes through those entries, the decoder selects the one free run between the same positions and charges `topology.repeated-owner-slot-inferred`. Several vertices at one coordinate take one vertex fan each, and the decoder charges `topology.coincident-vertex-fan-inferred`. A packet without handles is read as a face without display triangles, and the decoder charges `topology.empty-trim-packet-assumed`. When the display boundary of a face passes by a stored vertex, the rows of the face close its boundary only when one row or run starts at each position. A face whose rows meet twice at one position, and a face with a free run between positions that no row joins, stay without a loop under `topology.stored-boundary-open`. A face that its rows close can have no run and no use that directs it. The decoder then takes the direction of its first row and charges `topology.boundary-direction-assumed`.

**Need.** Save a part with a face whose boundary touches itself at a vertex that its display mesh does not reach, and compare the rows of the face with its two boundaries. Save a part with two rows between the same two vertices whose display points differ from both rows. Save a part with two adjacent faces that are too small to tessellate, and compare the directions of their boundaries with the surface normals. Save further designs whose repeated-owner rows have a second run with other entries, whose bodies touch at a point, and whose faces are too small to tessellate, and compare the selected uses with the stored visualization mesh.

### SN-4565F. Weighted lift of a class-`5e` incidence span

**Question.** Does the standard weighted lift of a class-`5e` edge use the start and end incidence stations as the 3D cache interval?

**Known.** `catia.md` §6.7 "The class-`5e` start and end parameter references" states that the ordered incidence span is the edge interval and that the full knot domain applies only when no valid incidence span exists. A class-`23` or class-`25` map stores the representation active interval. A lift that keeps that full interval can place a cache endpoint off the stored vertex.

**Need.** A save whose class-`5e` edge has an incidence span narrower than its map's active interval and a stored vertex at each end. Compare the lifted endpoints of both intervals with those vertices.

### SN-4565G. Section between surface records and support rows

**Question.** What does the section between the last surface record and the first `0x60` row store when the `SurfacicReps` header states a face count?

**Known.** `catia.md` §5.8. Byte 13 of the header is then the face count, and exactly that many surface records start at byte 14. The section starts with `<u8> 10 04 04 fc ff` and zero bytes, and binary32 coordinates follow. The one contiguous support chain after it has the edge count of the run. The decoder charges `topology.surface-roster-sequential-assumed` for the roster and does not read the section.

**Need.** Save one part in the form with this section and in the form without it, and compare the coordinates in the section with the stored edge polylines and the curve records.

### SN-4565H. Remaining profiles and rails of standard freeform faces

**Question.** Which curve of a class-`25` sampled map is the profile of a swept surface when the two curves have different parameters? What is the parameter of a class-`10` curve? How far does the section of a class-`32` rolling ball continue past its rails?

**Known.** `catia.md` §6.5 "**Swept-profile limits:**" takes the target curve of the map and reports `geometry.sampled-map-profile-assumed`. A class-`10` payload is fifteen `f64le` values: a centre, two unit directions at right angles, two lengths, two limits, the value one, and a last scalar. The limits of a class-`2c` surface over that curve lie inside the curve limits. A loop of a face on a class-`32` rolling ball can pass a rail. Its vertices then lie on the same circular sections past the rail. The neutral surface ends at the rail, and the face reports `geometry.face-loop-off-surface`.

**Need.** Save a revolution of a rounded edge whose two adjacent faces give different parameters to the edge, and compare the surface with the stored vertices. Save the extrusion of an ellipse arc with known semi-axes, and compare the limits with the stored vertices. Save a rolling ball with a loop past one rail, and compare the V limits of the class-`62` loop with the angle of the stored vertices.

### SN-4565C. Surfacic-rep face mesh

**Question.** Which records state the triangle vertices and indices of an inner-body-without-directory surfacic-rep face mesh, and which bytes complete a declared trim chain that does not close?

**Known.** A standard face run states its display triangles in the trim chain of §5.3. Coordinates come from the indexed visualization-point table of §5.4.2. When the standard and FBB walks do not close, §5.4.2 also admits one display walk on delimiter `10 14 04 ff ff 00 00 00` and charges `geometry.display-mesh-delimiter-assumed`. A compact face-mesh node of §5.4.3 stores the see-body coordinates and the upfront `50` and `51` face records, including a one-byte count, color `b0`, and a `51` record that omits the color header. Those three forms charge `geometry.display-mesh-compact-form-assumed`. A declared trim chain is §5.4.4: a closed `count()` visualization-point table, the marker `00 <form> 02 0a`, a `count()` of §5.3 trim packets, and handles that index that table. Every store layout uses it, and §5.4.2 gives the chain of a face run. An E5 part reads the same production from the file image when exactly one trim chain has as many packets as transferred faces, or when the file stores one closed table and one following one-packet trim chain for each transferred face, and charges `geometry.display-mesh-surfacic-form-assumed`. An inner-body-without-directory store catalogues `SceneGraph` and `MainDataStream`. That `MainDataStream` holds no closed §5.4.2 table and no `00 <form> 02 0a` trim chain. It holds no compact face-mesh node whose count after `ff ff 02 00` is a positive multiple of 3, and no `02 00 33 32` face record. A `ff ff 02 00 01` token whose walk does not close is ordinary data. Display coordinates, when present, occupy counted XYZ polyline records headed `ff 03 01 00 01 52`, or line records that store sag, angle, `a5 d4 68 53`, kind `01`, and `02 00 33 36` followed by two XYZ endpoints. Those records store no triangle index block. A declared trim chain that does not close at the declared packet count, a mesh that fails the topology check of §5.4.4, and a mesh that leaves the surface of a transferred face it covers, emit no tessellation. A chain can fail to close because a strip packet stores fewer primitive lengths than it declares, or because a frame vector leaves the unit gate of §5.3. When a stored `05 08 01` vertex misses the complete reading, the decode keeps no surfacic tessellation. When a face run or an earlier walk emits a tessellation, a declared chain that is not on that run stays unread. FBB face runs of §5.1 belong to the standard nested spine. A part whose face run is not inside the stream the display walk reads, and a part that stores a body and no visualization table, no compact face-mesh node, and no point-run table, keep no display mesh. An inner-body part without a nested directory stores no `SurfacicReps` stream. Its declared outer `CGMGeom` stream can hold uncompressed class-`5b` sheet groups whose faces are the three principal planes through the origin, bounded by a thin stored box or unbounded, and sometimes further planes. Those sheets are reference planes, not the part body. The same complex occurs as one `b5 03` run of class-`27` planes, class-`5f` faces, class-`62` loops, and class-`5e` edges. The freeform route transfers that run only when another admitted carrier keeps the route active. The planes remain reference planes. A consolidated class-`5f` run that is not this complex stays unassembled (OS-4565).

**Need.** Save an inner-body-without-directory part whose display stores triangle indices, and compare the coordinate block and the following index records with the displayed triangles. Save a part whose declared trim chain does not close, and compare the packet at the stop with the displayed face.

### CN-03. `BagRep` and `3DRep` header reserved bytes

**Question.** Which roles do the 21-byte (`+7..+28`) and 3-byte (`+35..+38`) regions in `mds_bagrep_header` and `mds_rep_allocation_header` carry?

**Known.** `catia.md` §3.6 defines the `BagRep` header (`04 FD FF`, `has_sphere` at `+3`, `entity_id` at `+28`, `kind` at `+32`, `vis_byte` at `+34`, `reserved_b` at `+35`) and 32-byte `3DRep` header (`cgm_allocation_end` at `+28`). `reserved_b` starting with `00` keeps the 42-byte form and `child_count` at `+38`. `reserved_b` starting with `01` selects a longer header whose payload ends at `01 00 FF` or `02 00 FF`, with `child_count` after that terminator. The decoder admits any stored `has_sphere`. The decoder skips `reserved_a` and the remaining `reserved_b` bytes.

**Need.** Save nested `PartBody`, `HybridBody`, and `Geometrical Set` containers with bounding spheres enabled and disabled to settle the reserved header fields.

### CN-04. Display properties without a role

**Question.** Which pattern does each line type, which width does each thickness number, and which mark does each point symbol display? Which attribute does bit `20` of an attribute set hold outside `VPAsm`, which attributes do the other bits of `VPGlobal` hold, and which do the properties under other keys hold?

**Known.** `catia.md` §7.4 gives the property groups, the length of each value form, the attributes of an attribute set, the show state of `VPGlobal`, and the values that a user did not change. The line type 3 goes with construction curves and 4 with axes. The bits `02` and `20` of `VPGlobal` are always equal. The decoder counts the other values in `attributes.visualization-unbound`.

**Need.** Change the line type, the thickness, the point symbol, and the rendering style of one body at a time, and compare the property values of its record.

### EX-01. Sheet offset-extrusion parameter correspondence

**Question.** Which relation maps the result U coordinate of a sheet-owned
class-`2c` extrusion onto its class-`14` source directrix, and which bounds
control continuation beyond the declared base surface chart?

**Known.** The class-`14` record stores a source interval, signed offset,
unit normal, and result interval. Its source reference can select a
class-`23` identity map between two class-`20` pcurves. A containing
class-`30` kind-`21` record stores the extrusion result bounds. Source and
result intervals can have different endpoints. The source pcurve retains
its knot domain separately from the result and face-ring bounds. The retained
extrusion chart uses the per-axis union of its stated bounds and the face-ring
rectangle. This union can extend the extrusion axis even when the source and
result directrix intervals agree. This ring contribution charges
`geometry.parameter-map-accuracy-inferred`.

The result-to-source affine reading and the identity continuation reading
retain the two native intervals separately. When the affine lift leaves the
base surface, identity continuation can remain inside the stored directrix
knot domain and base surface chart. The selected reading and any use of the
extended base chart charge `geometry.parameter-map-accuracy-inferred`.

**Need.** Save an extrusion of a curved offset directrix with shifted and
rescaled parameter intervals, then change its trim bounds. Compare the
class-`14` intervals, source pcurve, base surface limits, ring curves and
model-space vertices to identify the map and permitted continuation.

### RU-01. Ruled offset result-window continuation

**Question.** Which native incidence permits a ruled offset face trim without a stated outer-loop rectangle to extend beyond the result V window confirmed by its outer class-`30` reference?

**Known.** A class-`31` offset cache can name an A-family class-`39` guide. The outer class-`30` reference confirms the cached result U and V intervals. Ruled V measures distance along the unit ruling. The outer-loop numeric tail can state a separate face parameter rectangle and model-space bounds. That face rectangle supplies a window beyond the cached result when its U interval remains within the guide knot interval and the shared shell boundary fits the chart and model bounds. Without this confirmation, the numeric continuation allowance remains 0.005 mm for both V overrun and measured model-space displacement, sampled at 65 stations per trim. An emitted face reports `geometry.ruled-sheet-extended` with its source offset, stored and selected V windows, largest extension, and whether the outer-loop rectangle supplied the window. The stored intervals remain native data.

**Need.** Save a ruled offset face with a trim at each V limit, move one trim beyond its limit, and compare the class-`30` intervals, class-`31` cache and trim incidences to establish the continuation relation.

### AR-01. Governing sheet geometry-reference addressing

**Question.** Which serialized field selects slot-start or allocation-end addressing for nested geometry references in a governing forward sheet roster whose member supports precede the group?

**Known.** A forward owned-child or tagged reference supplies a slot offset from the first slot after the referencing frame. Slot-start addressing selects a frame that starts at that slot. Allocation-end addressing selects a frame whose last slot equals it. A multi-slot frame can have a valid start reading and no end reading, or a valid end reading and no start reading. A one-slot frame has the same target under both readings. The decoder prefers allocation ends for governing forward groups whose member supports precede the group, retaining a valid slot-start reading when no end target exists. It reports `source.allocation-reference-reading-inferred` for each distinct record, operand and pair of disagreeing readings, naming the logical source and both targets.

**Need.** Save a governing sheet with a support before the group and a nested multi-slot geometry frame, change the frame allocation width, and compare the roster, nested reference operands and frame ends to identify the addressing selector.

### RC-01. Reference-closed rolling construction controls

**Question.** What do the two control bytes and the seven non-carrier references of the reference-closed eight-reference rolling construction select?

**Known.** The class-`37` payload is `88 <allocation_ref[8]> <tail:14B>`. The tail is `11 09 <control0:u8> <control1:u8> <zero:bytes[8]> 01 05`. Each control is `03` or `05`, independently. Reference zero names an A-family class-`32` extended rolling carrier with equal explicit and chart V ends. The next seven resolved target types are `B:30|B:37`, `A:34`, `A:20|B:20`, `A:20|B:20`, `A:15`, `B:48`, and `A:48`. Target types establish reference closure. The references and control bytes remain native fields. The selected rolling-chart reading charges `geometry.rolling-construction-reading-inferred`.

**Need.** Save an extended rolling construction, change each construction orientation control separately, and compare the two control bytes, target identities, and resulting chart directions.

### RO-01. Normal parity across nested rolling offsets

**Question.** Which native incidence supplies normal parity between successive rolling-offset support layers?

**Known.** A class-`30` offset record names its result and support, stores a signed binary64 distance, kind `19`, and four chart limits. Its result is an A-family class-`32` rolling jet with center and rail values. A support can be another kind-`19` offset. Each result jet supplies the local rail geometry for that layer. When whole-chain distance propagation does not admit the final result, the rail-confirmed reading selects each intermediate radius from the two signed-distance candidates and reports `geometry.rolling-offset-reading-inferred`. The native distances and result jets remain retained.

**Need.** Save two nested rolling offsets, reverse each support's orientation separately while keeping the resulting radii fixed, and compare the distance signs, support incidences, controls, and result rail values.

### PT-01. Padded pcurve terminal control

**Question.** What does terminal control 2 select in the padded pcurve forms `7a` and `7e`?

**Known.** `catia.md` §6.3 gives the compact class-`21` pcurve. Forms `7a` and `7e` store a terminal control after the count of trailing spans. The control is 1 in the ordinary form. A form with leading or trailing spans can carry control 2. The stored knots and poles define its curve. The selected reading reports `geometry.pcurve-terminal-reading-inferred`; the control remains native and unassigned.

**Need.** Save a quintic pcurve with one active span, vary the leading and trailing continuation spans and endpoint orientation separately, and compare the terminal control, knot lane, poles, and active interval.

### SS-01. Reflected sphere split stations

**Question.** Which incidence or parameter-map relation distinguishes a split vertex from an indirect endpoint of the complete reflected-circle interval?

**Known.** Section 6.7 of `catia.md` defines the reflected expression and its intrinsic-to-chart map. A non-primary station can name an interval endpoint even when neighboring native faces establish a split inside the same circle. The decoder can select that split only when its lifted point agrees with an independently established body-local vertex within 0.001 mm. Explicit primary stations remain mandatory. The complete circle expression and station records remain native data. An emitted face reports `geometry.spherical-station-reading-inferred` and the largest displacement from an indirect station.

**Need.** Establish the serialized split-selector relation independently before replacing the geometric witness requirement or extending this reading to other station kinds.

### SJ-01. Primary stations beside mapped spline endpoints

**Question.** Which native relation selects the common vertex when a primary spline station and a neighboring mapped full-domain endpoint have distinct lifts?

**Known.** The decoder retains both lifts. It can form their midpoint only when the neighboring non-primary station equals an endpoint of both its full spline interval and its mapped interval, and each lifted endpoint is within 0.001 mm of the midpoint. Interior stations, contradictory primary stations, and larger gaps remain unresolved. An emitted face reports `geometry.spline-endpoint-reading-inferred`. The native intervals and station records remain unchanged.

**Need.** Establish the incidence semantics independently before admitting other station combinations or choosing one lift as exact.

### DF-4565. Fitted non-exact directrix, profile, and lift curves

**Question.** Which exact neutral curve form or parameterization represents a circle or curved-support pcurve directrix of a `b2 03 2c` extrusion, a non-`0f` curved-support or circular profile of a `b2 03 2d` revolution, a pcurve profile of an E5 class-`d2` extrusion on a curved carrier, or a non-linear pcurve lift on a `b5 03` NURBS surface?

**Known.** When no exact neutral curve form applies, the decoder fits a degree-5 NURBS curve over the active parameter interval, measures the maximum deviation across 65 samples, and reports `geometry.directrix-curve-fitted` with that deviation and support kind. For `b2 03 2c` and `b2 03 2d`, exact `0x15` and `0x16` curves and planar `0x18`, `0x20`, and `0x21` curves bypass fitting.

**Need.** Derive an exact neutral form or prove the native tolerance contract for each fitted case so the loss can be removed where exact transfer is possible.
