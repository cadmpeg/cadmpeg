# Autodesk Fusion 360 `.f3d`: Open Items

This document lists the parts of the F3D format that we do not know. The specification `f3d.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

A reference to the specification gives the section number and the start of the paragraph. An example is `f3d.md` §3.1 "**The ACT segment.**". Do not use line numbers. Line numbers become incorrect when the specification changes. The `scripts/check-doc-anchors.py` command makes sure that each reference finds exactly one paragraph.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 1. Container, header, and design records

### DR-3806. Current member pose of a rigid group with disagreeing members

**Question.** Which field states the current pose of a rigid-group member when the stored member poses disagree with the group frame?

**Known.** A linked holder can keep an occurrence pose that the group frame contradicts while the other members agree with that frame. The decoder assumes that the frame shared by the most members is current and charges `assembly.rigid-group-majority-assumed`.

**Need.** Build a rigid group of three members, one of them a linked design whose contained occurrence has a pose other than the identity. Save it, move one member, save again, and save after a rebuild. Export each state to STEP. Compare the stored occurrence, operation and locator frames with the exported world poses.

### DR-1197. Target option of a two-sided through-all Extrude

**Question.** Does target option `1` of a two-sided through-all Extrude keep the through-all termination and the independent side taper laws when a side control word is not `2`, and in the typed-reference spelling?

**Known.** `f3d.md` §3.1 "The two-sided tapered through-all tail" gives the reading of target option `1` with control word `2` on both sides in the plain reference spelling. Each control word of a through-all side can store `0` or `2`.

**Need.** Saves of a two-sided through-all Extrude with target option `1`, two different taper angles, and a control word `0` on one side or on both, and one with typed references, each with the side faces of the result.

**Conflict.** None.

**Note.** The decoder reads both sides as through all with their own taper angles, keeps the target option as the native option `f3d:through_all_target_option`, and charges `feature.extrude-through-all-controls-assumed` for the open forms.

### DR-1244. Pose frame of typed local occurrence paths

**Question.** Which occurrence instance and coordinate frame does a typed operation-table path select? Is a component-path record with a superseded occurrence chain older than the present container where a containing occurrence moved into a new component, or where the chain states references? Is an operation table whose path omits outer containing occurrences older than the present container?

**Known.** An operation table starts with a counted three-digit class tag, a u64 record identity, a counted ASCII name, a zero run, and counted dependency references. Its occurrence path stores counted references. A local reference stores presence byte `01`, a u64 target, an optional counted 36-byte ASCII type GUID, and two zero bytes. The entry run stores flag pairs, operation references, and identity flags or explicit 4-by-4 matrices. A local component path stores a counted element run with a u32 discriminator after each reference. Its component reference can carry type `E03784ED-5E19-4E14-B9F2-3B07017018CD`; its occurrence reference can carry type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`. A zero terminator precedes the placement and closing reference runs. The initial path, closing references, and occurrence envelope supply separate identity relations. `f3d.md` §1.4 "**Local component paths of any length.**" defines the superseded occurrence chain, and "**Direct operation-table poses.**" gives a record with the present chain precedence over the operation table. A three-element record of an occurrence inside a containing occurrence stores the current world pose of the inner occurrence. That pose includes moves of the inner and of the containing occurrence that are not captured, and the operation tables have no entry for these moves. Where a record with a superseded chain and a record with the present chain name one occurrence, the second one gives the pose of the occurrence. Where a record with a superseded chain is the only one, the closing matrix of the occurrence carrier equals the operation table of the present chain, and the pose of the record can differ from both. Where the chain states numbers and the target alone moved into another component, such a record states the pose from before that move. For every other superseded chain, the decoder assumes that the record is older than the present container. `assembly.local-occurrence-path-pose-superseded` reports both cases, and its message names the assumption. Where a chain has a reference or a number that names no local component-occurrence carrier, or does not end at the target of the element list, the decoder does not compare it with the component structure: the element list selects the instance, and the record counts as one whose chain is not superseded. A number that several ACT instance records store names no carrier. `assembly.local-occurrence-path-chain-unresolved` reports this reading. An operation table of the present chain has precedence over such a record where only the any-length form reads it: the carrier is the first element, the matrix has determinant `-1`, two or more records name one carrier, or the path has more than two elements. The final entry of an operation table whose path omits outer containing occurrences has the first flag byte `00`, and its pose can equal that of the component-path record with the same chain. Where every table that names an occurrence has such a path, the decoder applies none of them and reports `assembly.operation-table-pose-superseded`.

**Need.** Build a second design with a local component below a translated and rotated parent, two sibling occurrences, and a nested occurrence. Save an initial state and a state after moving one occurrence. Save both reference spellings. Preserve the operation tables, component paths, occurrence envelopes, root-instance records, and scene override rows. Compare each table's final matrix with an independently bound pose of the same instance. Compare the component-path matrix with the complete parent composition and its closing occurrence chain. Vary the active operation separately from the occurrence position to determine pose precedence. Each typed path instance must have one independently bound pose before its form can select a placement. For a superseded chain: a design that moves an occurrence, then moves the component that contains it into a new component and moves that component, and a design with a superseded chain that states references, with the occurrence poses that Fusion states. For an operation table: a design that captures the position of an occurrence, then moves the occurrence into a new component away from identity, with no later captured position.

**Note.** Where an operation table differs from the record of an occurrence with several expanded instances, the decoder drops the table and keeps the local placement of each instance. A table that moves a containing occurrence then moves the instance away from its record; `assembly.operation-table-pose-native` names this case. An occurrence that stands at its record and takes no pose from an operation table moves with its nearest containing occurrence that has one in the same way, and the same code names it. DR-1253 covers empty and multi-reference operation-table paths. DR-153 covers component-path discriminators.
### DR-1195. Locator prefix fields and inserted-source member paths

**Question.** What field boundaries and semantics occupy bytes 39 through 55 of the version-four null-construction locator, and is there a stored alias for an old unmatched insertion key after a link is broken?

**Known.** Version-four admission checks ten zero bytes at 11 through 20 and a zero byte at 21; bytes 22 through 55 remain unconstrained. The matrix at 58 remains the operand frame. A prefix outside the version-five values charges `assembly.locator-prefix-frame-assumed`; its semantics remain open. A 215-byte locator of registered type `2E3AC990-483D-4A55-8662-C064B976A957`, version 4, can match the null-construction suffix from offset 56 without matching the specified prefix. In the unmatched prefix, bytes 39 through 45 and 49 through 55 are zero; bytes 46 through 48 are not zero. The u32 at 39 is zero, not 2 or 3. Neither offset 39 nor 43 starts a plain or typed local reference. Candidate eight-byte readings at 39, 40, 41, 43, 47 and 48 are finite, nonzero and not unit magnitude. These flags do not identify a scalar field or its alignment. Planar-face-centre and sketch-line-start As-built revolute connectors can both use registered version-five locators with prefix word 3 and zero bytes 43 through 55. Thus bytes 46 through 48 remain zero for both geometry selections in that version. The face-centre form has two 225-byte explicit-frame locators. The line-start form can have one 97-byte identity locator and one 225-byte explicit-frame locator. With different connector origins, this span difference does not isolate a geometry-type or key-point-type field. The null reference, explicit rigid matrix, scope backlink, wrapper, discriminator and zero tail match the specified suffix. The registered version-one wrapper has type `FF415D89-A1DB-44AC-B824-E9A772B86ED4` and selects registered version-four occurrence paths of type `96CBEA21-17E0-4BCB-BA77-04EA87B47934`. The 273-byte empty-table scope already admits a 225-byte explicit-frame locator and a 97-byte identity locator. Its unresolved explicit-frame member has two wrapper paths and eight identity GUIDs. The first occurrence key matches both `component_insert_construction.occurrence_key` and `xref_references.placement_source.occurrence_guid`. In a target-only decode, the second key can match retained scope path fields without a concrete native occurrence-carrier or model-path match. The other member has a unique complete model path. A path-field match alone does not establish a source occurrence.

**Need.** For the locator prefix, first reproduce registered locator version 4; verify that registration before making a geometry comparison. Then compare an As-built revolute joint about Z with a planar-face-centre connector against the same joint with a sketch-line-start connector. Put the line start at the face centre and direct the line along Z, so origin and axes agree. Keep component placements, owner nesting, limits, rest settings and capture settings fixed. The construction-axis API input is unavailable; do not request it as the alternate connector. A version-five locator with zero bytes 46 through 48 cannot settle the nonzero version-four fields. The comparison must identify whether bytes 46 through 48 belong to an identity, scalar or enum field and where that field starts and ends; finite candidate readings are insufficient. The linked source-member join and repeated-insertion selection are now specified and decoded: the first occurrence key selects the target insertion, while the next key and source asset select the source child. Recreating a group after breaking a link produces a one-record, two-key local path whose first key names the copied parent occurrence and whose second key names its child; both resolve under the existing grammar. An old group can retain a leading key with no occurrence match, even when its terminal child is local. Determine whether a stored old-to-new occurrence alias exists for that old group. Without such an alias, retain its existing unjoined-member loss; do not discard the leading key.

**Conflict.** The version-five wide-locator grammar requires prefix word 2 or 3 and thirteen zero bytes at 43. The unmatched version-four prefix violates both checks. The current insertion key resolves recreated local groups and distinguishes repeated linked insertions. A persisted old group can still have an unmatched leading key even though its terminal child is local. Dropping that key would assert an unproved alias.

**Note.** The explicit-construction identity locator is already specified as a 97-byte frame. Its span is not an admission gap. The 810-byte version-four Assemble grammar with connector GUIDs is specified and admitted; it is outside this item. The prefix question and source-member question are independent and require separate evidence.

### DR-1078. Island in the profile of an Intersect Extrude

**Question.** Does the counted region selection of an Intersect Extrude ever name a face that encloses an island?

**Known.** `f3d.md` states the faces of the profile of an Intersect from the planes parallel to the Sketch and the named curves. The boundary of a face that encloses an island lists only its outer ring, so the named curves of such a face do not show whether the island belongs to the profile. A kept face that encloses an island leaves the selection native; whether the island lies in the profile is not established.

**Need.** An Intersect Extrude whose profile face encloses a closed curve, saved once with the island in the profile and once with the island excluded, with the counted member lists of each.

**Conflict.** None.

**Note.** The decoder leaves such a selection native.

### DR-1063. MetaStream type of the `DesignConfigurationRoot` record

**Question.** Which MetaStream type row registers the `DesignConfigurationRoot` record: its type GUID, base-type GUID, type version, and add-in name?

**Known.** The record is an indexed Design record in a Design `BulkStream`, and `f3d.md` §1.2 gives its layout. Its three-digit class tag is the dynamic class tag `256 + k` of the type row at ordinal `k` whose entity list holds the record index, and the primary record index gives its extent. The key `DesignConfigurationRoot` identifies the record without its type row. The table id and row id name a row of a `DesignConfigurationTable` JSON document. The serializer trigger records of the configuration-table and configuration-rule documents register under type version `0`, add-in `Fusion`, and one shared base type (`f3d.md` §3.1, "Records of a sketch-and-extrude design").

**Need.** A save of a design that has a configuration table with two rows, saved once with each row active. Compare the Design `MetaStream` type rows and find the row whose entity list holds the index of the record with the key `DesignConfigurationRoot`.

**Note.** The writer registers the record under a type GUID it generates, the version-8 UUID `deterministic_guid("type", "DesignConfigurationRoot")` that `ROOT_TYPE` in `writer/generate/configuration_root.rs` holds, with the base type, type version and add-in of the serializer trigger records, and charges `export:record.residual-unavailable` naming the configuration whose row the record names, or the configuration table document whose stated row it names.

### DR-1069. Members of a configuration table, column, or test-row entry that a save adds

**Question.** When a save adds the first table to a `DesignConfigurationTable` document whose payload is the empty object `{}`, which table id, `tableName`, `tableType`, document and table asset `id` and `revisionId`, `cachedRevIds` and `testRowData` does the document store? When a save adds a column to a table, which `testRowData` entry does it add, in which member order, and in which unit does a `ParameterDoubleValue` entry store `Value`? When the added column is the first `configuredProperty-1.0.0` column of its table, which `id` does its `object` store? When a save names another row active, which members of each `testRowData` entry change, and in which member order does the entry store them?

**Known.** A table document holds an `asset` of type `configuration-1.0.0` with a `tableVersion` component, a `tables` array, `cachedRevIds` and `testRowData` (`f3d.md` §1.2). Each table holds an `asset` of type `configurationTable-1.1.0` whose attribute `pim:configuration:tableId` equals the `id` of its `tableDefinition` component, a `rows` array, and a `tableView` whose `columnOrder` and `rowOrder` list the column and row ids. A document that holds no table is stored as `{}`. A `DesignConfigurationRoot` record names a row by table id and row id. Each `testRowData` string is a JSON object with the members `DataType` and `ColumnUniqueID` and the value members of its data type. Its parameter and feature values are the values of the active row. A row cell of a parameter column stores its value in database units. A `configuredProperty-1.0.0` object stores `id`, `propertyKey`, `propertySet` and `type` `Property`.

**Need.** A save of a design with no configuration, then the same design saved after the first configuration is added. Compare the table document of the two saves: the table id, the `tableName` and `tableType` of the `tableDefinition`, the asset ids and revision ids, `cachedRevIds`, and `testRowData`. Then add a length parameter column and a Part Number column to a table that has no property column, and save again. Compare the `testRowData` strings of the two new columns, byte for byte, and the `id` of the new `configuredProperty-1.0.0` object with the ids that the document and its Design stream store. Then make another row active, save again, and compare the `testRowData` strings of the last two saves byte for byte.

**Note.** The writer creates the table with the `tableName` and `tableType` `Configurations`, a table id and asset ids it generates as version-8 UUIDs from the entry name, `tableVersion` `1`, empty `cachedRevIds` and `testRowData`, and charges `export:record.residual-unavailable` naming the table document. When the writer adds a column, it adds one `testRowData` entry with the value of the active row, members in key order and a `ParameterDoubleValue` `Value` in database units, and charges `export:record.residual-unavailable` naming the table document. A property column that the writer adds takes the `object` `id` of the first property column of its table; in a table with no property column, it takes a version-8 UUID that the writer generates from the entry name, and the writer charges `export:record.residual-unavailable` naming the property. The writer updates `testRowData` when the active row changes, a column takes another value in that row, or a parameter of the column takes another expression or value in the Design stream. The writer uses the active row to update the known members of each affected entry. It adds a missing entry when it adds the column, rewrites the Design parameter, or changes an entry for a table that already has an active row. It writes entry members in key order and charges `export:record.residual-unavailable` naming the table document. A stored entry whose column has no value in the active row keeps its members. The writer charges `export:value.unwritable` naming each column whose entry remains different from the active row or cannot be written.

### DR-4237. Body-presentation records whose browser node names another body

**Question.** Does the body that the browser-node GUID of a body-presentation record names show the appearance of that record, when the GUID resolves to an entity suffix other than the index of the record?

**Known.** The visual token of such a record equals, with few exceptions, the token of the record of the body that the GUID names. The entity suffix that the GUID names can also have no record. The appearance entry with which a record ends gives the appearance of the body with the index of the record (`f3d.md` §3.1 "The named-owner form uses"). With the appearance library id after its visual token, the decoder binds the appearance to the body that the GUID names, and charges `material.body-appearance-owner-assumed` unless the record of that body gives the same appearance. With the physical-material library id, the decoder binds no appearance from such a record to the body that the GUID names. A solved body that then states no appearance charges `material.body-appearance-unread`. With the appearance library id, such a record whose visual token no decoded appearance has charges the same loss for the body that the GUID names, also when that body keeps another appearance. The token of the material assignment of that body makes no such charge.

**Need.** A design saved before and after a body is copied, with the browser-node GUIDs and visual tokens of both body-presentation records and the appearance of each body.

### DR-4237A. Body appearance and default face colour in body-presentation records of the other type versions

**Question.** In a body-presentation record of a type version other than `15`, `16`, `18`, and `19`, does the last visual token name the appearance that the body shows when the record does not end with the appearance entry of the body? In the same other type versions, does the colour `(0, 0, 0, 1)` of a face entry with form `1` state no colour? When the physical-material library id follows the last visual token, which member states whether the appearance is that of the material or set on the body?

**Known.** `f3d.md` §3.1 "The named-owner form uses" gives the pair and its meaning, and `f3d.md` §3.2 "Legacy per-face appearance assignments live" gives the face entry. `f3d.md` §3.1 also gives the appearance entry with which a record of type version `10`, `12`, or `15` to `19` ends. Such a record charges no loss for its own appearance. The decoder reads the other records of the other versions in the same way and charges `material.body-presentation-version-assumed`. An appearance of the physical-material library that is set on a body can have the library preset of the material and another colour, so the preset does not separate the two cases. The decoder binds the appearance to the body in both cases.

**Need.** The appearance of each body and each painted face, as Fusion shows them, for a design with a body-presentation record of type version `13` or `14`, and a painted face with form `1` and the default colour in a record of type version `17`. Two saves of a body in a current version, one with the appearance of its material and one with an appearance of the physical-material library set on it.

### DR-4237B. Visual tokens of user libraries

**Question.** Which appearance does a body-presentation record that does not end with the appearance entry of its body select when its last visual token has a library id other than the appearance library id, the physical-material library id, and the pair `08861000-1D69-CF2A-C082-CBD98E7E5D7F`, `005E1000-55CE-AFB6-81A1-36E3EF077C5F`, and is it set on the body or that of the material?

**Known.** `f3d.md` §3.1 "The named-owner form uses" gives the members, and the meaning of such a library id in the appearance entry with which a record ends. The library id can be a GUID or a path. The decoder binds no appearance from such a token outside that entry. A solved body that then states no appearance charges `material.body-appearance-unread`.

**Need.** A record without that ending whose last visual token has the library id of a user library, with the appearance of its body and its source as Fusion shows them.

### DR-4237C. Body-presentation owners without a body-map pair

**Question.** Which record states the BREP blob and the body selector of a body-presentation owner whose entity suffix no body-map pair stores, or does such an owner have no stored body?

**Known.** `f3d.md` §3.1 "The named-owner form uses" gives the record. The record joins to a body only through a body-map pair with its entity suffix. Such an owner stores a complete material envelope. The browser node that names its entity suffix stores hidden flag `1`, and the `BodiesRoot` list names the owner. No Body container lists the owner, also not the container that the owner references. The snapshot body map (`f3d.md` §3.1 "The sibling snapshot body-map family") can name a `BREP.<uuid>.smb` blob and store no pair for the owner. The decoder binds no appearance, physical material, or display name, and charges `design.body-presentation-owner-unresolved`.

**Need.** A save of a design with two bodies, and a save after a later `Extrude` joins the second body to the first one, with the body-map pairs, the `BodiesRoot` list, and the browser node of the second body in each save.

### DR-4237D. Display name in a body-presentation record with unread material members

**Question.** Is the text after the scene-node reference of a body-presentation record always the display name of the body?

**Known.** `f3d.md` §3.1 "The named-owner form uses" gives the material members and the display name that follows the scene-node reference. A record of type version `19` can store the reference to the B-rep container, the derive slot, the scene-node reference, and a text while its other material members are in no form of that section, for example with a material of a user library. The derive slot can name a record of another type. A record can also have no browser node and a scene node with another index than `E + 1`. The decoder gives the text to the body in the current model as its display name, unless another record names that body, and charges `design.body-display-name-assumed`. Two different texts in one record state no name and charge `design.body-display-name-ambiguous`. The decoder reads no display name from a record of a type version below `19`.

**Need.** A save of a renamed body with a material of a user library, and a save of a renamed body in a record of a type version below `19`, each with the name that Fusion shows.

### DR-4320. Face entries with an inline type GUID, a shader family with an unexpected colour, or another library

**Question.** Which appearance and which colour does Fusion show on a face whose entry has one of these forms?

1. An inline-typed reference in a record of type version `15`, `16`, or `17`, and a stored colour other than `(0, 0, 0, 1)`.
2. An inline-typed reference and the colour `(0, 0, 0, 1)`, in a record of type version `17`, or in one of type version `15` with a shader-family name.
3. A plain reference, selector-name form `0`, a shader-family name, and a stored colour other than `(0, 0, 0, 1)`.
4. A library id other than the appearance library id `BA5EE55E-9982-449B-9D66-9F036540E140` with selector-name form `1` or with a stored colour other than `(0, 0, 0, 1)`, or a selector name of the appearance library that its form does not have.
5. A face GUID with entries that differ in the visual token or in the stored colour, in the records of several bodies that share the GUID or in one record.
6. A face GUID with an entry in the record of another body, and none in that of its own body.

**Known.** `f3d.md` §3.2 "Legacy per-face appearance assignments live" gives the entry. In form 1, Fusion shows an appearance of its own on each face that carries the GUID of an entry, and the stored colour is the base colour of the appearance that the visual token names. Fusion gives one name and one colour to the different appearances with selector `PrismOpaque` in such a design, also where it shows them on bodies. The decoder reads forms 1 to 3 as the other entries and charges `material.body-presentation-version-assumed`. In these forms, an entry whose colour differs from the base colour of its appearance is not read. The decoder does not read form 4, nor an inline-typed reference in a record of another type version, nor an entry with another member that `f3d.md` §3.2 does not give. A face with an entry that is not read charges `material.face-appearance-unread`, also when it takes the appearance of another entry. In form 5, the decoder takes the appearance and the colour from the entry in the record of the body that holds the face. When that record has no entry, several that name different appearances, or one that stores the default colour and a visual token that selects no decoded appearance (DR-4246A) while another entry has a colour or a decoded appearance, the decoder takes the entries of all records that have a plain reference, the selector name of their form, and a visual token of at most 256 code units, or all entries when none is of this form. It binds the appearance that these entries agree on, and states the colour that they agree on. In form 6, it reads the entry of the other body. An entry that stores the default colour takes the stored colour of another entry with the same visual token when the appearance has no base colour. Visual tokens that differ in letter case alone differ in form 5 when their selections differ (DR-4246A). Forms 5 and 6 charge `material.face-appearance-ambiguous`.

**Need.** The display colour of the faces of a design of form 1, seen in the viewport. The appearance and its colour, as Fusion shows them, for painted faces with an entry of form 2, of form 3, and with each library and selector of form 4. A design with a painted body and a copy of it, with another appearance on one painted face of the copy, and the appearance of that face on both bodies. The same design with the paint of one face removed from the copy.

### DR-4246. Occurrence-appearance records of other forms, and bodies whose own appearance is not certain

**Question.** Does a body directly in the root component show the appearance set on that component? Does an appearance set on an occurrence or on a body hold over the one set on the root component? Which body instances show a record that names another component and no occurrence? Do records of a type version other than `2` have the members of version `2`? What does the library id of such a record select when it is not the appearance library id? What do the occurrences mean that a record lists among its members and not in its path, other than the root instance? Does a body show the appearance of an occurrence above it when its visual token has a library id other than the appearance library id and the physical-material library id, such as the pair `08861000-1D69-CF2A-C082-CBD98E7E5D7F`, `005E1000-55CE-AFB6-81A1-36E3EF077C5F`, or when a body-presentation record names it through the browser-node GUID and has the index of another body? Which appearance does a body show inside an occurrence with an appearance when its own visual token has the physical-material library id?

**Known.** `f3d.md` §3.2 "An occurrence-appearance record has type GUID" gives the record, and the paragraph after it gives the appearance of a body instance for a record with an occurrence path. The decoder binds no appearance for a record that names another component than the root component and no occurrence, or for a user library, and charges `appearance.occurrence-appearance-native`. A record with a user library states no appearance for the bodies inside, also when an occurrence above it has one. The same loss counts an appearance on an occurrence that holds a component of another document or an occurrence without a native record. The same loss counts an appearance of the root component when the occurrences of the design are records of another Design stream. The decoder makes seven assumptions and charges `appearance.occurrence-appearance-assumed` for each: the appearance of the root component applies to the bodies directly in it; an appearance set on an occurrence or on a body holds over that of the root component; a record of another type version has the members of version `2`; the physical-material library id sets no appearance on the occurrence; the stored path alone names the occurrence when the members hold other occurrences; a body in one of the cases of the last question but one, or with an appearance of another physical material, keeps an appearance of its own; and every other body whose visual token has the physical-material library id shows the appearance of the occurrence, because the token can also be an appearance set on the body (DR-4237A). A record can store occurrence numbers (byte `3`) in place of path references. A body with a user library outside the appearance entry with which its record ends binds no appearance and charges `material.body-appearance-unread`.

**Need.** Two saves of a design whose root component holds one body directly and one body in a child component: one with an appearance set on the root component, and one with an appearance set on the child component in place of its occurrence, each with the appearance that Fusion shows on each body. A design with one appearance set on the root component, a second on one occurrence, and a third on one body, with the appearance of each body. A record of a type version other than `2`, with the appearance of each body. A save of a body with the library pair, and one of a body with an appearance of a user library, each inside an occurrence with an appearance. A save with an appearance of a user library set on an occurrence. A save of a body with an appearance of the physical-material library set on it, inside an occurrence with an appearance. A save whose record names the physical-material library or lists an occurrence outside its path other than the root instance, with the appearance of each body.

### DR-4246A. Visual tokens and presets that several appearances have

**Question.** Which appearance does a complete visual token select when the asset GUIDs of several appearances equal it without regard to ASCII letter case? Which one does the preset of a material assignment select when no appearance has its visual token and several have the preset?

**Known.** `f3d.md` §3.1 "The bare-owner form stores" and the paragraph after it give the join from a body-presentation record to an appearance, and `f3d.md` §3.2 gives the visual tokens of face entries and of occurrence-appearance records. For each of them the decoder takes the one appearance whose GUID has the letter case of the token. When none or several have it, the decoder takes the first of these appearances when they have the same schema, preset, library, colour, properties, and textures. It takes the first of several appearances with the preset of an assignment under the same condition. Each choice charges `appearance.visual-token-assumed`. When the appearances differ, the token selects none. A body then keeps the appearance that another of its records gives, or states none, and charges `material.body-appearance-unread`. A material assignment whose preset selects none states an appearance with the name of the preset alone, and charges the same loss. A component or occurrence charges `appearance.occurrence-appearance-native`, and the bodies inside show no appearance of an occurrence above it. A face charges `material.face-appearance-unresolved`. Two entries of one face GUID whose visual tokens differ in letter case alone are two candidates when their selections differ, and charge `material.face-appearance-ambiguous`.

**Need.** A design with two appearance assets whose GUIDs differ in letter case alone and whose colours differ, one body with each, one face with each, and one occurrence with each, with the appearance that Fusion shows on them. A design whose material assignment has a visual token without an asset, beside two assets with its preset and different colours, with the appearance of the body.

### DR-1014. Order of a body-override appearance and the body's material assignment

**Question.** When a body has a material assignment that names one appearance and a body-override record that names a different appearance, which appearance does Fusion show on the body?

**Known.** The material assignment of a body is its named-owner body-presentation record. `f3d.md` §3.1 "The named-owner form uses" gives what its visual token names. The decoder reads the material appearance of a record of a type version below `19` when its browser-node GUID names its own body. The decoder reads two forms as a body-override record: a bare-owner body-presentation record of the same body (`f3d.md` §3.1 "The bare-owner form stores"), and a visual token in a body-presentation record, followed by the appearance library id `BA5EE55E-9982-449B-9D66-9F036540E140`, whose preceding strings in that record, from three strings before the latest physical-material library id, name one body through a browser-node GUID. The named-owner record of a body with an appearance set on it has the second form, and both readings of that record name one appearance. A body whose records name one appearance shows that appearance.

**Need.** A design whose body has a bare-owner record, saved after the appearance set on the body is changed to one other than the visual token of that bare-owner record, with the visual tokens of the named-owner and bare-owner records of the body and the appearance that Fusion shows on the body.

**Note.** The decoder binds the override's appearance, replaces the binding of the material assignment, and charges `appearance.body-override-precedence-assumed`.

### DR-1006. Coordinate System construction inputs and frame ownership

**Question.** Which part of a `JointOrigin` or `CoordinateSystem` frame does each of its inputs set, and which space contains a `JointOrigin` frame?

**Known.** `f3d.md` §3.1 "A `JointOrigin` scope owns one coordinate frame" defines admitted scope matrices and assembly operand frames. The separate placement-carrier grammar follows §3.1 "A version-2 `JointOrigin` scope can store its solved frame". `f3d.md` §3.1 "A version-2 `JointOrigin` scope can also name one placement carrier" gives the frame of the other carriers of versions 4 through 8. The carrier translation can lie outside the model-space z extent of the body: translation (172.435358383, 15.303201895, 38.907575495) millimetres occurs with body end planes at z = 0 and 14 millimetres. A `JointOrigin` scope that no rule gives a frame stays native with `feature.coordinate-system-frame-unresolved`. `f3d.md` §3.1 "A `CoordinateSystem` scope stores its solved frame" gives the frame of a scope whose input is a vertex or a planar face with base axes along the component axes. The decoder reads a `CoordinateSystem` carrier with three or four inputs by the layout of the carriers with one and two inputs, and charges `feature.coordinate-system-input-count-assumed`. The decoder reads a `CoordinateSystem` carrier with the identity marker `1` at offset 68 by an inferred layout: the carrier stores no matrix, the input count `C` is at offset 179, the `C` marked input references start at offset 183, the carrier length is 271 + 11·C, and the solved frame is the identity. No source shows a joint scope that stores another matrix for a `JointOrigin` whose carrier stores the identity marker `1`. For such an origin the decoder does not apply the marker: the frame is the one that the `Assemble` scopes give when they agree on the matrix and on the construction reference, or it stays unresolved. One matrix in another record of the scope references also has priority over the marker. When the resulting frame is not the identity, or there is none, the decoder charges `assembly.joint-origin-identity-marker-discarded`. Admitted solved frames transfer to v11 datum frames. `f3d.md` §3.1 "**Inputs of a datum.**" gives the entity that each input reference of a version-16 carrier names. Each of these references is one projected input without a role. The decoder compares a face with the stored geometry of a frame by the infinite plane of the face, in the space of its component. For an occurrence that a placement moves within that plane, the input names the face of the component and states no occurrence. The frame of another carrier has one unread input: the construction record that the carrier stores is the `definerCreator` member, which holds no selection. The scope references are the native options `f3d:reference:N`, and the parameters are the parameters that the feature owns. Each admitted frame charges `feature.coordinate-system-construction-native`.

**Need.** Saves of a Coordinate System at the component origin, on an inclined face, on an edge, with picked axes, and with three and four inputs, with the API origin and axes of each. A save of a joint on a Joint Origin at the component origin, with the stored operand matrix. A save of a Joint Origin on a face of an occurrence that is moved within the plane of that face. Bind the carrier frame, occurrence space, input roles, offset signs, and axis flags of a `JointOrigin` to final geometry.

### DR-502. Compact profile holes and coincident region boundaries

**Question.** Which replacement curve closes a compact profile hole after a curve edit, and which regions of a compact group form the selected material when parts of its rings run along coincident curves?

**Known.** A compact Extrude selection can have an exterior of eleven line members and four hole rings of one circle member each. One hole member names an indexed record that carries a persistent primary curve identity, and its curve is absent from both the native curve-identity arena and the projected Sketch. The current Sketch holds a circle outside the member list with radius 1.675 millimetres and centre `(53.5, 2.5)` millimetres; its persistent curve link names a BREP coedge. This compact selection retains its native operand. A compact group can have one initial exterior with ten entries and five further regions. Their outer/hole entry counts are 5/0, 12/1, 5/0, 1/0, and 1/1. Every named curve of this group resolves. The initial loop repeats two curves with fragment ordinals one, two, and three. Two short lines have opposing uses on coincident portions of those two curves. A second compact group on the same Sketch has a member with two initial five-entry exteriors, and the same two repeated curves each carry fragment ordinal two of three. `f3d.md` §3.1 "The stored rings of a planar Extrude profile state the picked area by themselves" gives the area of a ring with a part along coincident curves when the pieces that its entries name, with the other pieces of their edges, close it.

**Need.** A stored replacement or feature-time revision join for the absent hole circle (DR-4328). A rule that binds the piece ordinals of a ring to directed curve intervals where two curves of the ring coincide, and that states which of the two curves bounds each region there.

### DR-4294. Area of a stored profile ring that its Sketch no longer closes

**Question.** Which area does an Extrude take when its stored profile rings name a curve that its Sketch no longer holds and that no tracked curve replaces, or a piece count that the curves of the ring no longer give? Which area does it take when the further regions of a region group do not name every curve of the group's first region?

**Known.** `f3d.md` §3.1 "The stored rings of a planar Extrude profile state the picked area by themselves" gives the area of rings that their own curves close with the stored pieces. `f3d.md` §3.1 "A profile selection of an Extrude can name primary curve identities that no curve of its Sketch has" gives the area of rings whose absent curves the Extrude tracks. An Extrude can also have an area when every listed curve is present and the piece counts of its rings differ from the stored counts. When the transition shows regions that no such ring contradicts, the decoder takes them and charges `feature.profile-transition-region-assumed`. This comparison takes a listed curve that is construction geometry now, or that no longer meets its ring, for an absent curve. An exterior ring that lost a curve can hold an arc of a circle in the direction that has the picked area outside the circle, while the transition shows the whole disc. When another curve of the exterior rings has the shown regions on the side of its traversal flag, the decoder takes the disc too. When every exterior curve that the Sketch holds was drawn again in the other direction, the shown regions are on the other side of all of them, and the decoder keeps the native profile.

**Need.** An Extrude whose listed curve becomes construction geometry after the pick, with and without another curve in its place, and an Extrude whose listed curve is moved away from its ring. Extrudes of one part, and of several parts, of a divided profile after one dividing curve is deleted, where the remaining curves close more than one candidate area. Extrudes whose listed curves are moved or trimmed after the pick until a curve has another number of pieces. An Extrude whose region group has a curve of its first region that no further region names. An Extrude of the parts between a circle and the lines around it, after one of these lines is deleted. An Extrude of two parts, after the curve between them is moved so that it leaves the area, crosses the outline, or meets other curves. An Extrude whose listed line is lengthened past a corner of its ring, where the other end of the line was free at the pick, and where the new part crosses other curves of the ring.

**Note.** A list that names curves of exactly one closed Sketch loop selects the complete loop, also when it names a part of the loop or stores another piece count; a nested profile-region selection with an incidence word greater than `2`, or with a list that is around a part of a loop that crosses or touches itself, does not. When the list names a part of the loop, or stores another piece count, and the loop holds a Sketch loop that the selection does not list, the decoder takes every region inside the loop and charges `feature.profile-region-division-assumed`. The readings that match a ring in the arrangement of the Sketch compare its curves and traversal directions, and compare its piece counts only for a ring with joined or coincident parts. The reading of the stored rings by themselves runs after them and compares every piece count. It states no area for a ring with a missing curve, a curve that is construction geometry now, or another piece count, or for a region group whose further regions do not name every curve of its first region. It also states none when a named piece ends between two cuts of the complete Sketch. With a curve other than a line, an arc, or a circle in a ring, it also needs an entry for every piece on the ring, one loop for each hole ring, and an area that no ring curve divides. When a ring of a further region states no area, and each curve that the first region does not name lies between further regions, the decoder takes the rings of the first region after the readings of the transition and the caps and charges `feature.profile-parts-outline-assumed`. When a line has one piece more than its entries count and exactly one free end, or two pieces more and two free ends, the decoder takes the end pieces at the free ends as a later extension of the line. It then reads the rings without them, after the readings of the transition, the caps, and the outline of picked parts, and charges `feature.profile-lengthened-line-assumed`. An Extrude that no reading resolves keeps its native profile. DR-4328 covers the curves that replace the absent ones.

### DR-1076. Unnamed boundary curves of a counted region

**Question.** Does a boundary curve of a selected face that no member of its counted list names show that the Sketch gained the curve after the feature stored the list?

**Known.** A counted list can match no arrangement walk because the face boundary holds a curve with tail marker `0` that no member names. A Revolve selection can name the outline of a face except for a curve whose persistent identity is above every named identity. The face has no island, and each neighbouring face across that curve has no named curve. Higher-identity curves can also divide the named region into two faces. Named curves, higher-identity curves, and tail marker `1` curves bound those faces. Each face has no island.

**Need.** Save a Sketch and a Revolve that selects its closed region. Add a curve that divides the region after the Revolve. Save again, then edit the Revolve and select both resulting faces. Compare the counted member lists and persistent curve identities across the three saves.

**Note.** The arc-bridge reading precedes the later-curve boundary reading. A counted list that closes a face once the curves with an identity above every named identity are dropped from the walk takes that face on the assumed-boundary path under the strict assumption gate; the axis tie-break restricts to full-turn Revolves, and the order of curve records against the profile record does not decide. A Revolve whose counted list matches no walk, and which no certificate settles, takes the one atomic face that holds every named curve, when every other boundary curve has an identity above every named identity or has tail marker `1`, at least one such curve has the higher identity, and the face has no island. A neighbouring face across a higher-identity curve that holds a named curve joins the selection as a further region when named curves, higher-identity curves and tail marker `1` curves bound it and it has no island; any other such neighbour leaves the selection native. The reading carries `feature.profile-later-curve-boundary-assumed`. A ring can also take a face that only its curves bound, when another selected face holds a higher-identity curve. When faces that mirror one another about the axis of a Revolve with a full turn hold the same named curves, the selection takes one face of each ring on one side of the axis. A neighbour across a higher-identity curve on the other side of the axis joins no face. The full turn of a face and of its mirror image is one body. The left of the axis is taken when both sides fit, and the Revolve stores no word for the side. A selection that no side of the axis satisfies, and a Revolve with a partial turn, stay native. This tie-break carries `feature.profile-revolve-axis-side-assumed`.

### DR-500. Counted profile incidence ordinals and curve partitions

**Question.** Which curve partition does the second incidence word select, and what does the third incidence word count?

**Known.** Each counted member carries a traversal flag and two positive incidence words. A Revolve can select one curve with `(1,2)` and a second curve with `(2,2)`; its directed arrangement boundary uses the first interval of the first curve and the second interval of the second curve. A Revolve can select a curve with `(2,3)`. The complete intersection partition of that curve has four pieces, and the stored last word is three. Its selected-member graph excludes one Sketch curve and has three pieces; the second piece equals the directed arrangement interval. A Revolve can repeat one curve with `(1,2)` and `(2,2)` in one exterior loop. A curve can carry `(3,3)` while its full selected-member curve graph has four pieces at the intersections with three other curves. The construction-path grammar in §3.1 supplies fragment ordinals and counts from a serialized primary/related tracking graph. The existing arrangement resolver derives exact parameter ranges and directions from unique directed boundary walks. A symmetric intersect Extrude can have counted members that each join uniquely to a Sketch curve while other Sketch curves with tail marker zero divide its boundary. The member-ring resolver accepts one atomic arrangement boundary with the complete named-curve ring and traversal directions. It also accepts a boundary whose fragments of one curve meet only at nodes of curves outside the ring, when each member is piece `k` of the `n` pieces into which the other curves of its member list cut its curve; this reading carries `feature.profile-piece-partition-assumed`. Stored members agree with the member-list partition in these cases: pieces are numbered along the curve's parameter direction for both traversal flags; the pieces of a full circle start at angle zero and continue counterclockwise; each of two overlapping lines has its own member, each is cut at the ends of the other, and the part of a line beyond a corner counts as a piece; arc pieces are numbered along the arc; curves outside the member list that end on, cross, or touch a member curve add no cut; the relation holds for curves added to the Sketch after the feature. A member list can name two circles with the same center and radius; each circle has a member, and the two members carry the same words. In one form the count equals the nodes that the other member curves put on the circle, the second circle adds no node, and piece 1 holds angle zero. In another form the count is one greater than those nodes; the ordinals of that form match the partition with one more node at angle π. Two parallel lines that touch a circle put two nodes on it, also when one node is near angle zero, and the entries of the outline and of the part between the lines count two pieces. The ring of the disc alone lists the circle with one piece. A ring of two such lines and two circles that they touch can also list each circle with one piece and each line with piece two of three; its region group has no further region. The transition certificate accepts one-sided blind Cut, Join, and NewBody, and Intersect over one-sided, two-sided, and symmetric blind extents and over an offset start. The selection retains its native identity with `feature.design-operand-native`.

**Need.** The join from each counted member to its native primary/related tracking graph, the partition domain and circle phase, the treatment of line extensions, clipped members and coincident curves, the cause and node of the extra piece of a coincident circle pair, what decides whether the entries on an edge of several pieces name every piece or one piece of each curve, the piece that an entry names in the second form, the cause of a count of one for a circle that two other ring lines touch, and the relation to feature-time sketch revisions. These rules must determine both incidence words and the selected interval in independent designs.

**Note.** The decoder reads the two incidence words as the piece ordinal and count in the member list's own partition. Other member curves cut the curve, and pieces follow its stored direction. The first piece of a circle contains angle zero. The decoder joins consecutive fragments of one curve and direction at nodes shared only with curves outside the list. It selects a joined ring when every member names a distinct piece in that partition and every fragment has one curve. It reports `feature.profile-piece-partition-assumed`. When a circle's count exceeds its nodes by one and a coincident circle has a member with the same words, the decoder adds a node at angle π, reads a piece that this node does not bound, and reports `feature.profile-coincident-circle-piece-assumed`. For coincident rings, it also cancels the assumed π node when every piece bounded by that node pairs with the adjacent piece on the same twin circle before checking mutual interval coverage.

### DR-501. Profile members after sketch boundary edits

**Question.** How does the live profile tracking carrier resolve a boundary selection after Sketch curve edits?

**Known.** A Revolve operand can have one region with 17 members. Every member resolves to a projected curve. The current sketch has zero stored profiles. An arc outside the member list joins two selected lines, and two tangent relations join this arc to those lines. A Revolve operand can have one region with 21 members and an arc outside the list that closes the gap between two selected lines. A Revolve operand can have six members and a line outside the list that closes the gap between two selected lines. In each of these forms the selected curves alone have open ends. Each affected profile group has a trailing identity wrapper followed by EntityTracking type `50AEE8B4-9456-4DD7-847D-6F6C909BBB9D`, version zero; the group names the wrapper and the carrier. In the 17-member form, a tracking carrier names the joining arc as its primary identity and the two selected lines as related identities through an axis group. In the 17-member and the 21-member forms, the unlisted arc closes the region under the reading of `f3d.md` §3.1 "A counted member list of a Revolve Sketch-region selection can omit one arc", which reports `feature.profile-arc-bridge-assumed`. In the six-member form the unlisted curve is a line, so the operand retains its native identity and resolved Sketch carrier.

**Need.** The boundary program and source/history join of carrier type `50AEE8B4-9456-4DD7-847D-6F6C909BBB9D`, and a stored replacement or revision join that establishes the membership of the added line in the six-member form and the feature-time parameter intervals of its adjacent members. This join must distinguish a boundary edit from an additional unselected region.

**Note.** `design/profile_select/region_members.rs` `resolve_arc_bridges` reads the 17-member and the 21-member regions from the curve geometry, and not from the tracking carrier. The Revolve profile binder reports `feature.profile-arc-bridge-assumed` for them. The decoder reads the six-member form as native, because the unlisted curve is a line.

### DR-523. Rolled-back flag of an item before a built item, and items without the flag

**Question.** Which state does the rolled-back flag `s1 = 1` record on an item that built items follow in its timeline? On which side of the marker does an `UnfoldRefoldGroupMode` item stand that follows the last item with `s1 = 0` and precedes no item with a stored `s1`, or that directly precedes the first of the rolled-back items that end the timeline?

**Known.** `f3d.md` §3.1 "In every form, the state bytes" places the marker after the last item with `s1 = 0`. A `Sketch` item can store `s0 = 1`, `s1 = 1`, state bytes `00 00 00` and null history-state identities while built items follow it. The current identity of the last built item is then the last item state of its history, so the marker stands after that item. An `UnfoldRefoldGroupMode` record ends with no item tail and stores no `s1`.

**Need.** Roll a timeline back before a sketch, reorder items, insert a component that brings its own timeline items, and roll forward by each command that moves the marker. Save after each step and compare `s1` of the sketch with the marker that Fusion reports. A sheet-metal design with an Unfold and a Refold, saved with the marker directly before and directly after the group of the two.

**Note.** The decoder states the marker after the last built item and charges `history.rollback-unread`. For an item that stores no `s1` it takes the item to stand before the marker, with `history.rollback-unread` where no rolled-back item ends the timeline and `history.rollback-bound-unread` where one does. It treats an item without a parameter scope in the same way when the item tail of its record has typed 51-byte references or fits more than one form of the tail (`f3d.md` §3.1 "**Feature item tail.**").

### DR-1032. Feature item tail state bytes and the no-result flag

**Question.** Which of state bytes 0 and 1 does a feature store when several features whose results it references become suppressed before and after its own suppression, and when it has `s1 = 1`? What does state byte 2 of a feature item tail record, what does a state byte above `1` record, which other states set the no-result flag `s0`, and which result-body records does a rolled-back feature that makes a body and holds no state store?

**Known.** `f3d.md` §3.1 "In every form, the state bytes" reads a feature with state byte 0 or state byte 1 set as suppressed. Every tail with state byte 0 or 1 set stores `s0 = 1`. A suppressed `Fillet` after the marker stores `1` at state byte 1 when the `Combine` before it is active, and at state byte 0 when that `Combine` is suppressed. A `Sketch` that is the only item of its timeline can store `s0 = 1`, `s1 = 0`, state bytes `00 00 00` and null history-state identities; the saved preview draws its curves. A `Sketch` item stores null identities also when its `s0` is `0`. A `Form` scope with the 196-byte tail can store `s0 = 1`, `s1 = 0`, state bytes `00 00 00` and null history-state identities in a design whose T-spline bodies have no BREP member. A rolled-back feature whose inputs changed after its computation stores `s0 = 1`, state bytes `00 00 00` and identities that name no state of the bound ASM history. The tail bytes do not separate this state from the other states that store `s0 = 1` and state bytes 0 and 1 clear. The decoder reads every feature with `s0 = 1` and state bytes 0 and 1 clear as active with no current result, this state included. It charges `feature.unevaluated-state-assumed` when state byte 2 is set, and `feature.no-result-active-assumed` when state byte 2 is clear and `s1 = 0`, unless the feature is a `Sketch` or a `Form` with null history-state identities. The decoder reads a tail with `s0 = 1`, `s1 = 1` and state bytes 0 and 1 clear as active with no charge. That reading assumes that the states this item lists are all the states that set `s0`. The decoder reads a state byte that is not zero as set and charges `feature.state-byte-above-one` for a state byte above `1`. `f3d.md` §3.1 "This subsection gives the records of an `Extrude` item that stands after the saved rollback marker" gives the records of a rolled-back `Extrude` that was computed. `f3d.md` §3.1 "In every form, the state bytes" gives the tail of a rolled-back feature that holds no state: null history-state identities, state bytes `00 00 00`, `s0 = 1` and `s1 = 1`. The writer writes a rolled-back sketch-driven `Extrude` or `Revolve` that has no history state in that tail state, with the records of a computed item and a result body whose Scene records store the empty box, and charges `record.residual-unavailable` for each such item.

**Need.** Saves of a `Combine` whose target and tool come from two `Extrude` features, with the `Combine` and each `Extrude` suppressed in each order, and the same saves with the `Combine` after the marker, with the state bytes of each compared. A save that sets state byte 2, with the application state that causes it. Saves of a sole `Sketch` and of a `Form` before and after a compute, with their `s0` compared. A save with the timeline marker moved before a new body-making feature that was never computed, with the result-body records of that feature compared with those of the same feature after a compute.

### DR-4567. Occurrences of suppressed Component Insert, component pattern, body-to-component and PCB items

**Question.** Does a suppressed Component Insert or component pattern take the occurrences that it creates out of the product? Which occurrences does a circular or path component pattern, a body-to-component item or a PCB item create? How does a configuration table name a new-component item? Which state does a `CopyPaste`, `DerivedInstance` or component pattern take in a row that has no cell for it and changes the item that creates its source? Which of several inserts of one role does an axial joint operand name?

**Known.** `f3d.md` §3.1 "**Occurrences of a suppressed item.**" gives the rule for a new-component group, a `CopyPaste` scope and a `DerivedInstance` scope. A body-to-component object (type `56225BC7-69B7-446A-9AEA-6AA25BC7806E`) and the new-component group of the component that it creates store one LP-UTF16 GUID that is not null, and no timeline item names that group. While the object is suppressed, its source body stays in the body map of the source component, and the body map of the created component holds no pair. The component naming space (type `904F885E-D859-4755-A7EF-6EBED8732FAD`, version `1`) stores a u32 count at offset 37 and that many plain references to occurrence placements before its reference to the component. The run omits an occurrence of the component whose creating item is suppressed or rolled back, and the occurrence of a suppressed body-to-component object. The suppression of an item also suppresses the later items that copy its occurrence, each in its own tail, and a configuration table lists only the features that it toggles (§1.2).

**Need.** Designs with a suppressed Component Insert, a suppressed rectangular, circular and path component pattern and a suppressed PCB item. A configuration table whose rows suppress and compute a new-component item, a paste and an insert. A table with a column for an insert and none for the paste of its occurrence, with the state of the paste in each row. A 705- or 772-byte joint scope on one of two inserts of one design, with each insert suppressed in turn. Naming spaces of components with removed, moved and external occurrences, and of the container generation whose references carry inline type GUIDs, to establish whether the run lists every occurrence in the product.

**Note.** The decoder states the occurrences of a suppressed Component Insert or rectangular component pattern as suppressed. An occurrence that the decoder does not join to its suppressed or rolled-back creating item stays in the product: that of a body-to-component or PCB item, of a new-component item whose group is not read, and of a `CopyPaste`, `DerivedInstance` or Component Insert scope that names no read placement. A Component Insert scope whose prologue is read and whose relation is not has an occurrence at its own placement, which takes the suppression of the item; the occurrence that the container places for the insert stays in the product. So does the occurrence of a container reference without a carrier, where the carrier of the insert names no occurrence. The feature of an insert names one occurrence: where its carrier has several references, the item tails suppress all of them, and a row that is not active changes the named one alone. For a pattern whose instances are not read, the charge needs a repeated occurrence that no item is joined to. A row that is not active states the suppression of an occurrence from the features that name it. An occurrence keeps the state of the active row where the row changes a feature that does not name it, or where no feature names it. The scope tail and the item tail give the occurrence state; an occurrence whose creating feature takes another suppression from the active row (§1.2) keeps the state of the tails in every row. Each of these cases charges `feature.occurrence-suppression-assumed`. Where several inserts carry the role of an axial operand of a 705- or 772-byte joint scope, the operand takes the one that is neither suppressed nor rolled back and charges `assembly.connector-operands-assumed`. A cell of a new-component item has no neutral target and charges `configuration.override-unstated`; the occurrence of the item keeps the state of the active row. Where a row changes a feature that places an occurrence, has no cell for a later `CopyPaste`, `DerivedInstance` or rectangular pattern that copies the component, and both have one state in the active row, the row states the copy as present and charges the same loss. A row that changes a circular or path pattern leaves its occurrences in the state of the active row without a charge of its own.

### DR-1005. Live flags of duplicate scope envelopes

**Question.** Same-index scope envelopes can differ only in their tail state bytes or in the suppression flags of their Thread companion or reciprocal Hole tails, with no envelope bound to an ASM transition or with every bound envelope bound to the same ASM transition and no single envelope at a primary record frame, or only in their tail state bytes and their no-result and rolled-back flags, with no envelope bound to an ASM transition and no single envelope at a primary record frame. Which envelope's tail state is live?

**Known.** `f3d.md` §3.1 "Same-index scope envelopes with the same logical payload" selects the authoritative envelope by a unique ASM transition, by equivalence of all logical payloads, or by a unique primary record frame. The decoder keeps the later envelope in stream order, also over a unique primary record frame when only the state bytes or the suppression flags of a Thread companion or reciprocal Hole tail differ. Where that envelope stores flags, it keeps them. Where it stores none, it keeps the feature item tail flags of the latest earlier envelope that stores them, with their byte offsets in that envelope. For each such record it charges one `feature.scope-envelope-superseded` note that names the scope, the envelope that supplied the kept flags and their values, and the byte offset and flags of each other envelope whose flags differ from the kept flags.

**Need.** A field or an order rule that selects the live envelope. The state bytes decide whether the feature is suppressed and the rolled-back flag decides where the timeline marker stands, so the selection changes the evaluated design.

### DR-1253. Operation tables with an empty path, path ordinals, or an unsettled version two or three form

**Question.** How does an operation table with an empty occurrence path select an occurrence, its final pose, and the saved operation state? What do the path-ordinal values select? Which pose does the final entry of a version-three direct table give, and that of a version-two table with four or more references, one entry, or the final flag pair `00 00`? In which frame does a table that names containing occurrences give its pose, for versions zero and three, for a version-four table without path ordinals or without a reference to another segment after them, with three references and more than one entry, or with four or more references, for version one with three or more references, for version two with four or more, and for every version with one entry or the final flag pair `00 00`? Which captured position does the table of an occurrence state when a containing occurrence stands at a component-path record that no usable direct table of the containing occurrence confirms?

**Known.** `f3d.md` §1.4 "**Direct operation-table poses.**" defines the direct table, whose path has one or more references, for versions zero through four, and the pose of its final entry for versions zero, one, and four and for the settled version-two forms. For the settled forms of versions one, two, and four it also defines the frame of a pose whose table names containing occurrences: the root component frame. The decoder reads every other form in the same frame. Where, in these forms, a containing occurrence stands away from identity and the inner occurrence's stored placement differs from the local placement that this frame gives, the decoder applies the pose and reports `assembly.operation-table-frame-assumed`. Version-two and version-three direct tables have the version-one grammar. The decoder applies the final entry of a version-three table, and of a version-two table outside the settled forms, as the occurrence pose of a version-one table and reports `assembly.operation-table-version-assumed`. A version-four table can store path count `0`, then byte `03`, a u32 count of `0`, `1`, or `2`, and that many u32 path ordinals, outermost first, before its references. A table with count `0` has entry cursor `FF FF FF FF` and an empty entry run. A table with another count has one or more entries, and its entry cursor is the index of the last entry whose operation stands before the timeline marker, or `FF FF FF FF` where no entry does. In a table with count `1` and one entry, the matrix of the entry equals the matrix of one local occurrence-placement record of the same Design stream, and the values `1` and `2` occur in a Design with two component occurrences. Every reference of such a table names the root component or an operation record. Version-two and version-three tables with an empty path store the component reference directly after the path count. A version-four table with a two-reference path stores the outer occurrence-placement reference first and three u32 values after byte `02`. The decoder reads the path-ordinal value of a one- or two-reference path, applies the table to the occurrence that the path names, and reports `assembly.operation-table-path-ordinal-assumed`. It retains every table with byte `03`, every other empty-path table that has entries, and every table with a path and no entries, with `assembly.operation-table-pose-native`. A containing occurrence at a component-path record can have a usable direct table (`f3d.md` §1.4) with another pose, or none. The decoder assumes that the tables of the two occurrences state one captured position, and that a containing occurrence without a usable direct table stands at its captured pose. It reports `assembly.operation-table-frame-assumed` where the stored placement of the inner occurrence does not confirm the result. In the empty-path form of version four, a captured move of the containing occurrence adds one entry with the same operation reference to the tables of both occurrences, a captured move of the inner occurrence adds an entry to its own table alone, and a move that is not captured adds no entry. The inner occurrence then stands at `R * inverse(T) * P`, with the names of `f3d.md` §1.4, until it moves itself. The decoder does not compare the operation references of the two tables.

**Need.** The record that the u32 values after byte `02` or `03` index, and the meaning of the references between the `03` field and the entry cursor. Compare designs with one, two, and nested local occurrences, each saved before and after one position change. Vary suppression and the timeline position separately for the saved-state selector. A design with a version-three direct table, saved before and after one position change of the occurrence that the path names. The occurrence poses that Fusion states for a design with a table of an unsettled form that names a moved containing occurrence. A design with direct tables whose path has one or more references that moves an inner occurrence and captures the position, then moves the containing occurrence without a capture, with the poses of both occurrences.

**Conflict.** A version-four table can reference the Assemble scope that precedes the final timeline item. The occurrence envelope carries a separate matrix. Their occurrence identity and pose precedence require a typed join.

**Note.** DR-113 covers pose precedence and saved-state selection across other path forms.

### DR-463. Members of the sketch-curve base type without a stated meaning

**Question.** What does construction value `2` of a sketch curve mark? What do the members `G`, `Z`, `A`, and `I`, the two counted reference lists, and the four zero bytes that can follow the second count encode?

**Known.** `f3d.md` §3.1 "Every sketch-curve class derives from the sketch-curve base type" gives the layout of the members for base-type versions `7`, `8`, and `9`. A line with construction value `2` can bound a profile region that a Revolve selects and also be the axis of that Revolve. The decoder reads it as profile geometry and emits `sketch.curve-tail-construction-assumed`. A curve with `G` `1` stores construction value `0`. `A` mostly equals flag byte 4 of the curve's end points. `I` is `0` in some lines of the types `F279874A-17AB-43DA-BF8E-80259802D06E` and `58751243-FEA8-41E6-BBC9-37960EB8164B`, which then store construction value `1`; it is `1` in other curves. The first reference list is empty in most curves, and other curves store one or two references. A curve whose colour is `(0.78, 0.35, 0.0)`, `(1.0, 0.8, 0.1)`, or `(1.0, 1.0, 1.0)` stores construction value `1`. A line of type `AE42BAB6-643F-4169-A33C-529C8E0A4D84` can store an inline-typed reference before its payload; the decoder reads neither the geometry nor the base members of that form.

**Need.** Saves of one sketch line as normal, construction, and centreline geometry, and after each edit that changes one of these members, with the records that the reference lists name.

### DR-319. WorkAxis point-and-direction construction rules

**Question.** How do nonzero point parameters, `refType` values, and carrier inputs determine the authored axis construction? How do the marked references of a legacy two-point carrier relate to the scope members? Which payload follows a nonzero carrier leading-block byte, and which registered type identities select the legacy fixed carrier and support layouts? Which entity does a datum input select when several entities carry the names of its recipe and agree with the stored geometry of the datum?

**Known.** `f3d.md` §3.1 describes the legacy and version 1 and 4 carrier layouts. In the corroborated legacy pattern, the marked carrier references name the scope members at indices 2 and 4 in that order. The corroborated `refType` 12 pattern has zero point parameters and two inputs that resolve to point-data records in endpoint order. In both patterns, the first endpoint agrees with the stored origin and the second agrees with the origin plus the displacement. For `refType` 18, the decoder states the first input `Whole` `Perpendicular` and the second `Whole` `Coincident` when the run holds exactly two inputs read in full, an inline input class matches its slot, the first input stores no point, and a point that the second input stores lies at the stored origin. Otherwise the roles stay unknown. `f3d.md` §3.1 "The solved datum proves its face inputs" gives the check of the face, and "An input selection of type" the sketch-point form of the second input. The roles are assumed, so the decoder charges `feature.work-axis-normal-at-point-roles-assumed`. `f3d.md` §3.1 gives the `refType` 19 rule, whose one input is the face, and the point parameters of that rule on a planar face of a solid body whose sense agrees with its surface, a `forward_v` plane with a unit `u_vec`. On a `refType` 8 axis whose edge has the sense of its curve, the stored `direction` points from the start of the edge to its end. Readable stored line components project independently into a checked datum axis. Counted property and reference runs retain their readable prefixes and declared arity. Unknown input roles remain absent. Literal parameter expressions and source options remain source facts. Detached parameter owners retain their source definitions without a canonical scope binding.

**Need.** Controlled designs that vary each construction rule other than `refType` 6, 8, 12, 16, and 19, each nonzero point parameter, operand path, property lane and leading-block payload independently, with independently measured solved axes. A `refType` 19 axis on a non-planar face, on a planar face of a surface body, on a planar face whose sense is opposite to its surface, and on a plane with a non-unit `u_vec` or with `reverse_v`. Registered legacy carrier and support type identities for each fixed layout. A `refType` 8 axis on an edge whose sense is opposite to the sense of its curve. A `refType` 16 axis with the XY or YZ origin plane, with an origin plane as the first input, and with a `WorkPlane` as an input. A datum on each of several faces in one plane, and on each of several edges on one line, that an earlier feature splits. A `WorkPoint` on a vertex of a body that has a copy in the same place, after a feature that changes a third body.

**Conflict.** In a two-point reading, carrier inputs can fail to resolve as points, and resolved points can disagree with the separately stored line. In either case, readable points retain unknown roles and a named assumption identifies use of the stored line. Independently eligible legacy and registered sibling carriers remain separate readings. Competition leaves the neutral construction unresolved.

**Note.** Nonzero point parameters retain a named stored-line assumption and unknown rules retain `feature.work-axis-rule-unassigned`. `refType` 16 states both inputs `Whole` `Coincident`, `refType` 8 its input `Whole` `Coincident`, `refType` 6 its input `Whole` `AxisOf`, and `refType` 19 its input `Whole` `Perpendicular`, when the carrier states its stored line with zero point parameters (with any point parameters for `refType` 19), a zero leading-block byte, and no damaged member, and its complete run holds that many distinct same-segment inputs read in full, each without an inline class other than the recipe selection and none naming a point-data record of the carrier. These charge `feature.work-axis-input-roles-unchecked` when an input names no entity, or several, that agree with the stored line: an input without an inline class is assumed to be a recipe selection. The authored construction semantics of the other rules remain unassigned. `feature.work-axis-leading-block-layout-assumed` retains the prior bounded one-byte leading-block reading. `feature.work-axis-unsupported-version-legacy-layout-assumed` distinguishes an unsupported modern revision from an unregistered legacy carrier. `feature.work-axis-legacy-layout-assumed` identifies fixed-layout admission independently of dynamic class spellings. The binding of WorkAxis inputs through entering states charges `feature.datum-referenced-face-assumed` or `feature.datum-recipe-assumed` when the solved line does not prove the face, and `feature.datum-element-unresolved` when an input stays native. An input stays native when the entering state holds both a named face of a body and the same face of its copy. The vertices of a `WorkPoint` and of a three-point `WorkPlane` follow another rule: the state of the nearest earlier feature decides, and where its vertices do not agree with the solved point or plane, the latest last state of another body history that agrees decides. The decoder reports `feature.datum-recipe-assumed` when several of these other states agree, because nothing in the records shows that the latest one is the authored one. Partial carriers retain actual unreadable-part records and source images; endpoint tolerance is an explicitly reported hypothesis.

### DR-284. Compact sketch-profile tail flags

**Question.** What do the two compact sketch-profile tail flags encode, and how do they affect profile selection?

**Known.** `f3d.md` §3.1 "A sketch-driven `Extrude` scope" gives the position and admitted values of the flags. The construction-operand group tail in `f3d.md` §3.1 "Every `Extrude`, `Extrusion`, `Fillet`" ends its flag block with `variant` and the closing flag, and these two bytes also immediately precede the reference to `N+1`.

**Need.** Controlled designs that vary each flag and establish the selected profile for each value.

**Conflict.** None.

**Note.** The decoder retains the flags with the sketch-profile operand, binds the profile as for flags `[0, 0]`, and emits `feature.sketch-profile-flags-assumed` when a flag is `1`.

### DR-285. Compact sketch-profile tail word and final reference

**Question.** What does the nonzero u32 of a compact sketch-profile tail encode, and which record does the final marked reference of a sketch-profile tail name?

**Known.** `f3d.md` §3.1 "A sketch-driven `Extrude` scope" gives the 83-, 89-, and 93-byte tails, the nonzero u32, and the marked references to `N+2`, `N+1`, and a third record.

**Need.** Controlled designs that vary the profile and its owning scope, with the record that carries the index of the final reference.

**Conflict.** None.

**Note.** The decoder checks that the u32 is nonzero, that the 93-byte tail repeats it, and that the final marked reference is present.

### DR-106. Hole tap-type words above 3

**Question.** Which hole settings do Hole tap-type words other than `0`, `1`, `2`, and `3` encode?

**Known.** `f3d.md` §3.1 "A `Hole` scope starts after its indexed header with eight zero bytes" gives the settled tap-type values. A Hole can store a tap-type word that reads as ASCII text; the words `35 5F 50 6F` and `6F 6E 2F 78` occur. The other bytes of such an extent block have the layout of standard flag `0`, and the B-rep bore of the Hole has the stored `HoleDiameter`. The decoder retains any other value in the extent's `leading_word` and the `hole:extent_leading_word` source property, and reports `feature.hole-extent-leading-word-assumed` for the reading that the stored scalar geometry remains independent of it.

**Need.** The Fusion version or operation that writes a text word in the tap-type position.

**Conflict.** None.

### DR-220. Hole carrier placement forms

**Question.** Which placement does a Hole carrier state when its `refType` is not `13`, `14`, or `19`? On an edge that is not straight, does the place that a `refType` `11` point-data record stores between `0` and `1` measure the arc length or the curve parameter?

**Known.** `f3d.md` §3.1 "The carrier `refType` states how" defines the three admitted forms. The point-data record `refType` values `5`, `6`, and `11` occur on carrier `refType` `19` and do not change its placement. The stored place of the midpoint of an edge is `0.5`; on a straight edge it is a fraction of the length. A `refType` `17` record that names a reconstructed plane is the case of §3.1 "A point-data record with `refType` `17`".

**Need.** A file with a Hole carrier of any further `refType`. A Hole at the midpoint of a spline edge whose curve parameter is not proportional to its length.

**Conflict.** None.

**Note.** Such a Hole retains its native placement and reports `feature.design-operand-omitted`. The decoder reads a place between `0` and `1` as a fraction of the length of the edge, and reports `feature.hole-edge-fraction-assumed` where the point is not at that fraction of the segment between the ends of the edge. It compares the places `0` and `1` with the ends that it knows. A point at the place from the other end states the place from the end of the edge, with the same report.

### DR-221. Primary identity of a Hole carrier selection

**Question.** What does the primary persistent identity of the direct selection on a Hole carrier name?

**Known.** `f3d.md` §3.1 "The direct support-face selection has type GUID" gives the frame. On a carrier with `refType` `13` the identity can match a loop in a state after the Hole, so it does not name the support face there. The transition states the support face in `f3d.md` §3.1 "The transition that drills a Hole".

**Need.** Paired Holes that vary the sketch point, the sketch, and the sketch plane while the support face stays fixed.

**Conflict.** None.

**Note.** When the primary identity names a planar Sketch with no secondary identity, the Hole starts on that Sketch frame plane without a loss. Otherwise, identity proofs for the state before the Hole name the start face when they all give one face of that state. When they bind no face or miss the input state, the decoder falls back to the placement plane face (the one plane face of its input state that holds its positions, faces against its drilling direction, and is updated by the transition that drills the Hole, or else is replaced by it: deleted, with an inserted plane face that holds the positions on the same surface slot). It charges `feature.hole-start-face-assumed` when the transition does not prove that face, and for each replaced face. The question remains open for a carrier whose identity matches only a loop in a state after the Hole.

### DR-09A. Sheet-metal settings compatibility and override encoding

**Question.** Which form does the Hem form word `5` store, does a Hem store the form word `0`, which operation frame does a Hem before version 7 store, what do the compatibility values `1` and `4` of a Hem encode, what does the version-3 rule-reference suffix encode, which rule control does each single bit of the masks `240` and `1792` select, what do the optional slots and the mask bits without a role in `f3d.md` select, how do the override bundle tails map to independent rule controls, and does a version-3 settings frame store its mask before its optional references?

**Known.** `f3d.md` §3.1 "The common Hem controls start" defines the bend-position codes, Flip `0`/`1`, the two null references and the compatibility values. The form words `1`, `2`, `3`, `4` and `6` name an open, a rolled, a double, a teardrop and a flat hem. An open Hem whose gap equals the sheet thickness `t`, and a flat Hem, insert two coaxial cylinders parallel to the selected edge with radii `r0` and `r0 + t`; `2r0` is `t` in that open Hem and smaller than `t` in the flat Hem. "The common sheet-metal settings carrier" defines the versioned optional-reference runs, typed rule and presentation links, feature owner, paired header, and context. The slot table there gives the record type and the mask of slots 0, 1, 2 and 8. Mask `4` with slot 1 reaches BendRadius; mask `240` with slot 2 reaches BendWidth, BendDepth, and BendRemnant; mask `1792` accompanies slot 8. The version-3 rule-reference suffix is `00 00` or `01 00 00`; its byte form remains native. Those joins do not assign each bit of a mask a meaning or define the suffix control, the remaining slots, and the bundle tails.

**Need.** A rope Hem must show its form word and its owners. A Hem saved before version 7 must show the bytes after its form word, and a save with the form word `0` its form. One-control-at-a-time rule overrides must separate the compatibility lanes, individual mask bits, and the slots without a role. Paired controls must distinguish the two version-3 rule-reference suffix forms. A complete bundle grammar must account for each byte after the verified owner prefixes before a writer generates those bundles. A version-3 settings frame with a nonzero mask before its references confirms the assumed order.

**Note.** The decoder reads a Hem before version 7 in the layout of the reference-framed `EdgeFlange` of those versions, without the control code after the f64. A frame that does not close in the grammar of its version is read at the places of that earlier layout with one result record, when it runs `494 + S` bytes to the paired header with a gap and a length or a radius and an angle, or `515 + S` bytes with a gap, a length and a radius. Its other bytes stay unread. Both readings report `feature.hem-earlier-frame-assumed`. For the form word `0`, and in such an assumed frame for a form word that names no form of the owners, it takes a rolled or a teardrop form from the owners. It takes a Hem that owns a gap and a length alone as open when `2r0 = t` and as flat when `2r0 < t`. It reports `feature.hem-form-assumed`. A settings record whose slots, record types and mask differ from the slot table decodes with `feature.sheet-metal-settings-slot-role-assumed`; mask bit `4` or slot 1 then still overrides the bend radius. A version-3 frame that closes only with its mask first decodes with `feature.sheet-metal-settings-mask-order-assumed`.

### DR-12. Placement `refType` values

**Question.** What construction does each `refType` value of the placement class select, how does a nonzero `extraOffset` alter that construction, and what does the version-16 `periodicFaceMode` select?

**Known.** `f3d.md` §3.1 "A `Sketch` scope joined" gives the member order, the version gates, the identity-marked matrix, and the unmarked version-4 matrix. The independent `extraOffset` reference reaches a scalar owner linked to an `ExtraOffset` length parameter. `refType` is a u32 whose value does not change the member sequence. The scalar-role table defines the ordered `values` names and direct-reference shapes. Owner-scope references remain independent of the direct geometry slots, and the solved matrix does not select the construction rule. Code `15` has a `RotateAngle` scalar and two face-selection lineages; those operands do not distinguish the exact plane-construction subtype. `f3d.md` §3.1 "**WorkPlane scope frame.**" maps each `refType` of a `WorkPlane` placement to the scope's construction word, and "**Plane entity.**" gives the offset plane of `refType` `2` from its parent plane and `AlongDistance` value. The same section gives `refType` `5` as the plane midway between two faces and `refType` `8` as the plane that holds two edges. The decoder states the two inputs of `refType` `5` as one `Whole` `Midway` input and each input of `refType` `8` as `Whole` `Coincident` when the placement is in its checked solved form with the stated zero counts, the scope frame names no reference record, the reference table has the stated members, each input has one registered type, the recipe-selection type, every `ExtraOffset` parameter of the plane is an evaluated zero, and the placement's `extraOffset` is absent or null, or for `refType` `8` names the `ExtraOffset` owner of the reference table. It takes these rules for every generation, and it charges `work-plane.input-roles-unchecked`, because it does not resolve the inputs to check the roles against the solved frame. For `refType` `2` and `3` the decoder records, in the optional native field `work_plane_input_selections`, the primary identity of each reference-table member that the stream registers only as an entity selection of version `1`, whose fourth record it registers only as a tracked identity of version `0`. That identity record must store one identity, and the fifth record must follow it. For `refType` `3` it states the axis input as `Whole` `Coincident` and the plane input as `Whole` `Angle` with the `RotateAngle` parameter, each a pick of that origin entity, when all of these conditions are true: the placement is in its checked solved form with plane-reference and edge-reference count `0` and one value that names the `RotateAngle` owner; the scope frame names no reference record; the reference table is the `RotateAngle` owner, the placement, two distinct inputs, and an `ExtraOffset` owner; the owner holds an evaluated `RotateAngle` angle parameter; each input has one registered type, the entity-selection type of version `1` with the selection base type, and one recorded selection; one input names an origin axis and the other an origin plane that holds that axis; every `ExtraOffset` parameter of the plane is an evaluated zero; and the placement's `extraOffset` is absent, null, or names the `ExtraOffset` owner of the table. For the four origin pairs whose turn `f3d.md` §3.1 states, it compares the solved frame with that turn within the document tolerances. When the frame passes through the design origin and has the turned normal, it states the roles with no loss. Otherwise it states the roles and charges the same loss, with a note that names how the frame meets them: another normal than the turn, or a frame that does not hold the axis at the `RotateAngle` value or its supplement to the origin plane. For the X axis with the XZ plane and the Z axis with the YZ plane it does not compare the normal with a turn, and it states the roles with the same loss for every frame. The neutral `Angle` relation does not state the sign or the side, and the IR `Angle` check accepts the angle and its supplement. The decoder also reads a plane with a recipe-selection input. Each input then has one registered type, the recipe-selection type of version `2` or `3` with the selection base type, or meets the entity-selection conditions above; at least one input has the recipe-selection type; and the other conditions of the origin form hold, the scope frame naming no reference record among them. An origin-axis input is `Whole` `Coincident` and an origin-plane input is `Whole` `Angle` with the `RotateAngle` parameter, each a pick of its origin entity. A recipe input is a pick of its record and takes the role that the other input's origin entity leaves; of two recipe inputs, the first is `Coincident` and the second `Angle`. In the stored tables of this form, the linear input comes before the planar input. A compact three-member `refType` `3` angle table `[RotateAngle owner, persistent selection, placement]` omits the parent-plane selection and projects with `work-plane.input-roles-unchecked`. Its selection names an origin axis or a sketch curve by `f3d.md` §3.1 "An input selection of type". For `refType` `4` the decoder states the selection as `Whole` `Coincident`, and for `refType` `10` it states the selection as `Whole` `Tangent`. In each of these two forms it then states a `Whole` `Angle` input with the `RotateAngle` parameter and an unread reference. It does so when the placement is in its checked solved form with the counts and the `extraOffset` that `f3d.md` §3.1 gives, the scope frame names no reference record, every `ExtraOffset` parameter of the plane is an evaluated zero, the `RotateAngle` parameter is evaluated, and the selection has one registered type, the entity-selection type for `refType` `4` and the recipe-selection type, of any recipe kind, for `refType` `10`. It charges `work-plane.input-roles-unchecked`, because it does not check the angle against the solved frame. For `refType` `4` the decoder records, in the field `work_plane_input_selections`, the selection of the line in either of two forms: the entity selection that `f3d.md` §3.1 gives for `refType` `3`, or the same selection with a sketch-curve identity of type `E2CEFD18-D755-4E09-8E7F-953A2F6D43F8` version `0` as its fourth record. When that selection names an origin axis, a construction axis, or a planar sketch line of an earlier sketch, and the solved plane holds the line within the document tolerances, the coincident input is a pick of that axis or sketch line. Otherwise it is a pick of the selection record. The note of the loss states whether the solved plane holds the line, does not hold it, or the line is not resolved. For a `refType` that no rule reads, `work-plane.construction-unread` names the `refType`. A `refType` `5` reference table can hold the placement, one recipe selection, and one entity selection whose tracked identity names a sketch entity container. WorkPlane recipe-input binding through entering states charges `feature.datum-referenced-face-assumed` or `feature.datum-recipe-assumed` when the solved plane does not prove the face, and `feature.datum-element-unresolved` when an input stays native: a face operand can name no slot, or only slots that are not in the entering state, or several faces of which more than one pair agrees with a midway plane. The decoder charges `work-plane.input-roles-unchecked`, because it does not resolve the recipe inputs to check the roles against the solved frame. For an edge as the linear input and a planar face as the planar input, the solved frame holds the edge, and its normal is the face normal turned by the signed `RotateAngle` value about the edge direction that the API reports, by the right-hand rule. For `refType` `11` the decoder records, in the same field, each reference-table member that the stream registers only as a recipe selection of version `2` or `3`, with the nested record types of the recipe envelope, whose paired record, N+1, N+2, and recipe record N+3 are the next indexed records, whose envelope ends at or before the header of the next reference-table member, and whose recipe record holds the one recipe of its envelope, of the face kind or of the vertex kind, with that recipe. Under the placement, table, and `ExtraOffset` conditions of `refType` `8`, when one input holds a face recipe and the other a vertex recipe, it states the face input as `Whole` `Tangent` and the vertex input as `Whole` `Coincident`, and charges `work-plane.input-roles-unchecked`, because it does not resolve the face and the point to check the solved frame. An input whose envelope holds no face or vertex recipe that the decoder reads, such as a sketch point, a construction point, or a recipe of another family, keeps the unread construction. A `refType` `12` placement whose `extraOffset` names the zero `ExtraOffset` owner of a three-point `WorkPlane` gives that scope its three-point construction under the conditions of `f3d.md` §3.1. When the scope has no checked resolution of its three vertices, or no solved frame of its placement holds the construction, the decoder withholds the construction, charges `work-plane.three-point-unchecked` with the reason, and states the solved frame with `work-plane.construction-unread`, as for a scope that has no three-point construction.

**Need.** We must know which references a given `refType` requires to write a placement that Fusion re-solves rather than accepts as stored. A controlled nonzero `ExtraOffset` must establish its direction and effect for each supported construction. Nonzero `isZFlip` and `axisFlipped` bytes, `bUseUDirection` values above one, and version-16 periodic-face modes require a solved-frame orientation rule. A `refType` `3` plane about the X axis from the XZ plane or about the Z axis from the YZ plane needs controlled saves that show its turn before the decoder checks it or a writer states that construction. A `refType` `3` plane with a recipe input needs the stored direction of its edge input, compared with the API edge direction, before the decoder checks its turn. A `refType` `11` plane whose point is a sketch point or a construction point needs controlled saves that give the stored form of that point selection. For `refType` `4` and `10`, we need the reference from which `RotateAngle` is measured. A set of saves with one line and different nonzero angles, and a set with one angle and lines of different directions, separate the zero direction from the sign of the turn. For `refType` `4` we need saves that show which fourth record the line selection has for an edge. For `refType` `15` we need the relation of the plane to each of its two face selections and the reference of its `RotateAngle` value, from saves whose two faces are not parallel or perpendicular. For the `refType` `5` table of one recipe selection and one entity selection, we need the plane that the entity selection stands for, and a second construction of the same kind with another such plane.

### DR-1004. Offset WorkPlane forms outside the documented item

**Question.** What do the following encode: the `WorkPlane` scope flag byte before the zero GUID, the plane kind word of a plane entity for a `refType` other than `2`, the plane entity's flag byte after its display name, and the display corners? What selects whether a constructed plane entity stores no property block, an empty property block, or the property `EntityGenesis`? How does an offset from a planar face or a sketch profile orient its plane? Which point does a sketch with a 305-, 325-, or 329-byte scope placement frame take as its coordinate origin when its column 3 is neither the foot of the perpendicular from the design origin to the plane nor the solved origin of a `WorkPlane` placement with the same normal, and which point does a sketch placement take as origin on a face? In which order does the construction collection list its entities? Which face-parent items does the Browser segment show? What does the byte after the zero word of a construction collection with property-block presence byte `1` select, and what does a second run that differs from the first run list?

**Known.** `f3d.md` §3.1 "This subsection gives the records of one `WorkPlane`" gives the offset item with a construction-plane parent for the generation words `1234`, `8`, `36`. In that form the scope flag byte is `1` and the plane kind word is `1`. Streams with the generation words `1234`, `8`, `23` store two other forms. Both store property-block presence byte `1` and u32 `0` in the scope. The first has the `ExtraOffset` owner, flag byte `1`, and plane kind word `1`. The second has a null `ExtraOffset` reference in the scope prefix and in the placement, no `ExtraOffset` owner, flag byte `0`, an ordered reference table of three records, and plane kind word `0`. Over the other placement `refType` values, the plane kind word is `0`, or `2` for `3`, `4`, and `21`, `3` for `10`, `6` for `12`, and `8` for `13`. The display name is empty or a name, and the flag byte is `0` or `1` with either. The constructed plane entities store the property `EntityGenesis` in streams with the generation words `1234`, `8`, `36` and `1234`, `8`, `17`, presence byte `0` in streams with the generation words `1234`, `8`, `53`, and all three property-block forms in streams with the generation words `1234`, `8`, `23`. The display corners are `(a, a)` and `(b, b)` with `b = 29a`, `(-x, -y)` and `(x, y)`, or a rectangle of neither form; the origin planes store `(0.25, 0.25)` and `(2, 2)`. An offset from a planar face holds a record of type `5662F619-2281-4AD9-93DC-1FCFDA1062E7`, version `3`, in place of the placement path in its ordered reference table, and an offset from a sketch profile holds a profile selection of type `4BD53E5A-0B3E-45E5-AE8B-02044306485A`. The decoder states a plane whose placement has `refType` `2` as `Whole` `Offset` with the `AlongDistance` parameter as its length, when the placement is in its checked solved form, its one value names the owner of an evaluated `AlongDistance` parameter of the plane, every `ExtraOffset` parameter of the plane evaluates to `0`, and its `extraOffset` is absent, null, or names the owner of one of them. When its ordered reference table is the `AlongDistance` owner, the placement path, the placement, and an `ExtraOffset` owner that a non-null placement `extraOffset` names, the placement path is its one bound entity selection and a persistent entity selection of an origin plane, and the solved frame has that origin plane's normal and its origin at the `AlongDistance` value along that normal within the document tolerances, the decoder names that origin plane as the parent and charges no note. Otherwise, for this offset it takes the "**Plane entity.**" relation of the documented item, `O + d·n`, for every generation and parent: for a planar-face parent it assumes that a positive offset points along the face's outward normal, and for a sketch-profile parent along the normal of the profile's sketch plane. The parent selection carries a plane witness: the plane parallel to the solved plane at the evaluated `AlongDistance` against its normal, and the decoder charges `work-plane.offset-parent-inferred`. When that witness does not form a finite plane, the parent stays unread and the decoder charges `work-plane.offset-parent-unread`. Any other plane with `refType` `2` keeps an unread construction and charges `work-plane.construction-unread` with the reason. The placement origin of a sketch on a construction plane is the plane entity's origin or another point of the plane. `f3d.md` §3.1 "Each parameter-owning Sketch scope" gives the two cases in which a sketch measures its coordinates from the foot of the perpendicular from the design origin to its plane. A sketch with the 329-byte explicit placement frame whose column 3 is off that foot and is no `WorkPlane` origin measures from column 3 on some oblique construction planes and from the foot on some offset construction planes. For a 329-byte or older scope placement frame whose translation is neither the foot of the design origin nor the origin of a `WorkPlane` placement with the same normal, the decoder takes column 3, states no `origin` kind for it, and charges `sketch.origin-assumed`. The construction collection lists its entities in timeline order, except in a stream whose timeline lists one plane before its collection position. The collection's `WorkPlane` counter can be greater than the context counter. `f3d.md` §3.1 gives the byte for a collection with property-block presence byte `0`. A collection with presence byte `1` stores the byte `1`, or `0` in a stream with the generation words `1234`, `8`, `36` that stores one entity and the counters `0`, `1`, `0`. A 110-byte Browser record and a pair of the browser root's entry map show the plane entity of a face-parent item, or the item has no Browser record. Both cases occur with the generation words `1234`, `8`, `36`. In a stream with the generation words `1234`, `8`, `23`, the second run can have the count of the first run and hold other references: in a five-reference second run, four of the references occur in the first run.

**Need.** A writer that reproduces a face-parent or profile-parent offset needs the selection record and the normal direction. A reader that re-derives a sketch origin needs the origin rule. The meanings of the flag bytes, the plane kind word, and the display corners decide whether a writer can store values other than the documented ones. A writer that adds a construction entity to a collection with presence byte `1` or with two different runs needs the meaning of that byte and of the second run. A writer for another generation needs the rule that selects the property-block form of a plane entity.

### DR-14. `SurfacePatch` boundary-side ordinal mapping

**Question.** Which `PatchFlip` ordinal selects each continuity-direction Boolean and incident face?

**Known.** `f3d.md` §3.1 assigns `PatchFlip` to the per-boundary u32 at `R + 26` and defines `PatchScale` as the continuity weight. Raw side ordinals `0` and `2` remain distinct. The version-7 scope's whole-surface normal Flip is independent of this ordinal.

**Need.** One supported edge with two distinct incident faces must be authored with each continuity-direction Boolean while continuity, edge order, and weight remain fixed. The saved ordinals and the API's first co-edge face must identify the side mapping.

### DR-317. `SurfacePatch` interior groups

**Question.** What geometric condition does each interior group of a `SurfacePatch` scope impose on the patch? What do role-`0x0000002100000000` groups of the scope that the interior list does not name select?

**Known.** `f3d.md` §3.1 "A `SurfacePatch` scope in the interior-group form" gives the interior list, the group role, and the member runs. The role-`0x0000000400000000` boundary groups form the complete closed boundary without the interior groups. Interior members are edge recipes, sketch-curve entity selections, and point entity selections, and a group can mix curve and point members. An interior group has no settings record. A scope reference table can also hold role-`0x0000002100000000` groups with the same frame and member grammar that the interior list does not name. The decoder projects each interior group as one `FilledSurface.interior_constraints` path, in interior-reference order, and reports `feature.surface-patch-interior-constraint-assumed`. It treats unnamed groups as inactive and reports `feature.surface-patch-unnamed-groups-assumed-inactive`.

**Need.** A controlled design must add one interior curve and then one interior point to a fixed boundary, save each state, and compare the patch face geometry with each interior selection. A second design must remove an interior selection and save again, to show whether an unnamed group is a retained former selection.

**Conflict.** The bytes identify selections but do not establish their geometric condition.

**Note.** The decoder charges a loss for the projected interpretation.

### DR-318. `SurfacePatch` selection-prefix words

**Question.** What do the u32 `1` at selection-prefix offset 4 and the zero bytes before the interior count and before the tool-body reference encode?

**Known.** `f3d.md` §3.1 "A `SurfacePatch` scope of type version 5, 6, or 7" gives the positions. Versions 6 and 7 have four more zero bytes in each of the two zero runs than version 5. The decoder reads the interior and tool-body references only when the u32 is `1` and each zero run is zero.

**Need.** Designs that vary the patch type, the boundary selection mode, and the interior selection kind must show which option writes a nonzero value in each position.

**Conflict.** The field values do not identify their meanings.

**Note.** The decoder validates these values before it reads the references.

### DR-19. Construction-group fields

**Question.** What do the construction-group scalar fields hold? What does the ordinary variant byte control? What allocates the ordinal? What does compact relative-placement `false` mean, and what distinguishes the two dual-transform slots?

**Known.** `f3d.md` §3.1 defines the feature-specific roles, the Sketch retained-input role `0x81 << 32`, and the pattern path-carried seed role `0x100 << 32`. The group holds a nonzero u32 `ordinal`, a nonnegative finite f64 `scalar`, and a second copy of `ordinal` that one container generation omits. The ordinary `variant` is zero or one; the class-gated legacy body-tail pairs have separate grammars. `ordinal` does not encode the timeline feature ordinal, and Sketch groups can have different ordinals in one scope. Its allocation event and the unit of `scalar` remain unsettled. The two auxiliary references retain ordered paths. A single matrix stores their relative placement when both rigid path placements are defined; compact `true` represents identity placement. A missing path pair supplies no placement equation. A dual carrier retains two matrices in order. The full-round Fillet form supplies its center-face selection independently of the relative-placement carrier.

**Need.** Controlled evaluation and save pairs must distinguish the scalar unit, ordinal allocation event, and ordinary variant meaning. A compact-`false` control must separate invalid, default, identity, and inactive interpretations. Independent occurrence and local-geometry edits must distinguish the dual slots. Auxiliary-path forms without an admitted rigid placement need complete typed grammar before they define a relative-placement equation. Preserve these fields and forms until those distinctions are established.

### DR-261. Different construction-group ordinals in one SurfaceOffset scope

**Question.** What do different construction-group ordinals mean when the support groups of one grouped `SurfaceOffset` scope carry them?

**Known.** `f3d.md` §3.1 gives the construction-group payload and its `ordinal`, and the grouped support form of `SurfaceOffset`. The groups of one feature scope usually share one ordinal; the group ordinals of a grouped `SurfaceOffset` scope take values such as 252 and 260. DR-19 records that the ordinal's allocation event is unsettled. The decoder reads groups with different ordinals as one support-face selection and reports `feature.surface-offset-group-ordinals-assumed`.

**Need.** A save of one `SurfaceOffset` whose support faces come from two selections made at different times, with the face set that Fusion shows for it.

**Conflict.** None.

### DR-273. Scale frame whose payload length matches no form

**Question.** Which form does a legacy uniform `Scale` scope store when its payload length falls outside the documented forms?

**Known.** The legacy uniform prefix has five-reference payloads of 297, 298, and 299 bytes and six-reference payloads of 308 bytes or 310 bytes with a named tail. The payload count excludes the kind and label code units. The decoder also reads a 307- or 309-byte frame with five references or a 318-byte frame with six according to the form that has that length under the English spelling. In a 309-byte frame it checks the null GUID, reference table, and tail at the English offsets of the 299-byte payload form. It reports `feature.scale-frame-length-form-assumed`.

**Need.** A legacy uniform `Scale` scope outside the documented payload forms, with its factor and center checked against the result volume.

**Conflict.** None.

### DR-25. Base Feature six-byte fields

**Question.** What do the six-byte fields after the Base Feature body suffixes and after the Base Feature record references hold?

**Known.** `f3d.md` §3.1 "**References.**" resolves the six bytes that follow an eleven-byte element: they are the target entity ID's high half and the two reference flags. A fifteen-byte element already carries the full entity ID, so its six bytes are instead the two flags and a further u32 member of the element. The `u16 0` then `u32 1` form is that member holding `1`: the flags are both clear, and a cross-segment reference would put `1` in the second flag byte rather than in the u32. The value is uniform across a scope's body-entity run.

The class-360 primary paired with class-258 and the class-409 primary paired with class-262 use the same six-byte fields on their body, repeated passive-reference, and result-record entries as the ordinary Base Feature form. Their non-empty frame length is `262 + 52N`; their non-empty shared metadata field is two bytes, and the class-409 zero-body frame is 258 bytes with a six-byte shared metadata field. The class-444 primary paired with class-263 uses the same six-byte fields on its body, repeated passive-reference, and result-record entries; its passive count field has repeat marker `0`, its non-empty shared metadata field is two bytes, and its zero-body form has fourteen zero bytes after the shared metadata record. This fixes the class-keyed envelopes but does not assign a meaning to the six-byte fields.

The class-377 primary paired with class-259 is a separate direct body-reference envelope. Its body entity suffix is a u32 at primary-relative offset 40 with a ten-byte zero tail; it does not use the six-byte result-body element runs.

The class-290 primary paired with class-261 uses the same six-byte fields on its body, repeated passive-reference, and result-record entries. Its non-empty frame length is `261 + 52N`, its count field has six zero bytes before `u32 N`, and its shared metadata field is two bytes.

**Need.** We must know what the per-element u32 selects to write a Base Feature from a neutral model. It takes the values `1` and `0`, and it does not track the body count, so we cannot say what selects it.

### DR-4190. Body of a Base Feature suffix without a body-map pair

**Question.** Which record names the BREP body of a `Base Feature` body entity suffix that no body-map pair stores?

**Known.** `f3d.md` §3.1 "The design BulkStream BREP body map" gives the pairs that select the result bodies of a `Base Feature`. After a body-to-component item moves the only result body, the body maps can store no pair with its suffix. Where the state directly after the feature adds as many bodies that no pair names as there are such suffixes, the decoder reads these bodies as the results, and reports `feature.base-feature-state-body-assumed`. For several such suffixes, the set of the bodies is known, and the body of each suffix is not. The decoder lists these bodies in the order of their identities. A feature whose state adds another number of bodies stays native.

**Need.** A save of a `Base Feature` with two result bodies of different size, where a later body-to-component item moves both, with the body that Fusion shows for each suffix.

### DR-259. Owner of a scope that several timeline objects name

**Question.** Which object owns a `Base Feature` scope that two or more paste or body-to-component objects name, and which fields bind an object without a later same-index header?

**Known.** `f3d.md` §3.1 "A paste or body-to-component timeline object owns" gives the owner fields; each object stores its reference to the owned scope after its counted body references. The owned scope takes its owner's timeline position. The decoder gives the scope to the object with the lowest record index whose owned runs read and reads no copy sources for it. For an unpaired object, it reads the count and references as the owned scope and leaves the copy form unread.

**Need.** A save in which two objects name one scope, with the timeline position and the body set that Fusion shows for that scope.

**Conflict.** None.

**Note.** The decoder reports `feature.timeline-owner-competing` or `feature.timeline-owner-unpaired` for the respective cases.

### DR-4777. Body with a null key in a head with keyed bodies

**Question.** Which record states that a body of a history head is a working body of the modeling kernel and no body of the Design?

**Known.** `f3d.md` "**States of a document.**" gives the reading: a body that stores a null ASM body key, that the current geometry omits, and that no body-map pair names, beside a body that stores a key. A timeline item can add such a body to its state, and no later item removes it.

**Need.** Designs with such a body from direct modeling, from mesh items, from sheet bodies, and in a history with the bodies of several components, with the bodies that Fusion lists after each timeline item. A design in which a body stores a key in one state and a null key in the head.

**Conflict.** None.

**Note.** The decoder reads the key in the head. The states omit the body, and the decoder reports `history.kernel-working-body-omitted`, or `history.state-body-omitted` where an earlier state stores a key for the body. A body with a null key that an earlier state holds and the head does not hold stays in the states.

### DR-4490. Timeline item of a consuming scope without one owner

**Question.** Which timeline item consumes a body when each consuming scope that selects the body is no timeline item and no one known timeline item owns it?

**Known.** `f3d.md` §3.1 "The paired untyped Body-container membership" defines the consuming scopes. It gives an unlisted `RemoveBody` scope to the one item whose primary record names the scope by a same-segment reference. The rule selects no item where no such record, or more than one, names the scope. A PCB item owns the consuming scopes of the components it creates that no timeline lists, the linked-scope table links to no timeline item, and no other item owns. The timeline item to which that table links a scope of such a component owns the scope. A body that a timeline item also consumes leaves the states at that item.

**Need.** A save with an unlisted consuming scope that no item or several items name, with the bodies that Fusion lists after each timeline item.

**Conflict.** None.

**Note.** The decoder keeps the bodies whose owner is known in each state of their history that stores their records, and reports `history.state-body-consumer-unresolved` with the bodies and the scopes. Where no evaluated state holds a body, or the owner of the body is not known, the decoder reports `history.state-body-omitted`. For a body that a timeline item also consumes, the decoder reports no loss for the scope without an owner. A PCB item ends the bodies that the scopes it owns consume also where the decoder takes no state of their component (DR-1071).

### DR-260. Placement of a pasted copy

**Question.** Where does a pasted copy sit relative to its source body?

**Known.** `f3d.md` §3.1 "In the scope that a paste object owns" gives the copy form. The object and scope frames store the copy bodies, their parameter-body records and the source GUID pairs. In the copy saves whose sources survive, each copy has its source's bounding box and volume. The decoder projects a paste whose sources and copies lie in one component as `MoveBody` with zero translation and no rotation. A paste whose copies lie in one component that holds none of its sources projects as `InsertBodies`, with the copies as its outputs, which their stored geometry places.

**Need.** A paste that places a copy at an offset or a rotation from its source, and the bytes that hold that placement.

**Conflict.** None.

**Note.** `design` states the copies without a placement.

### DR-26. Sketch-text fields

**Question.** What do the residual `txt_tag` style bits and four-byte style payload, its second post-height Boolean, the eight-byte lane after its anchor, the f64 and the two Boolean bytes after the control points of a class-version-2 outline curve, and the second and third flag bytes after the horizontal alignment of a `textex_tag` record select?

**Known.** `f3d.md` §3.1 "In a `txt_tag` record the twenty-nine bytes" defines the bold bit, horizontal-flip Boolean, anchor coordinates, and versioned pre-string lane. "The `txt_tag` leading block names four frame lines" defines the leading and post-string references. "A `textex_tag` record's class tail opens" defines the cached natural width and its independence from frame width. "The legacy text presentation suffix" defines the default presentation payload and separates it from glyph colour. "A `textex_tag` record writes two optional parameter-reference members" defines its horizontal and vertical flip bytes. Its second and third flag bytes are zero with each combination of the two flips. Alignment enums vary independently. The second `txt_tag` Boolean can be set with the first clear; its glyph-axis meaning remains unresolved. The eight-byte lane after the anchor is zero or `00 00 00 00 00 00 30 39` at class versions 2, 3, and 4. An outline curve stores the f64 `1e-12` and the Boolean bytes `01 01`. The numeric font weight does not assign a meaning to an auxiliary flag.

**Need.** A `txt_tag` text with a vertical flip alone must show what its second Boolean selects. An authoring control that changes the serialized style payload must identify each residual style bit or field. API text-style enum values alone do not assign serialized italic or underline bits.

### DR-1241. Final byte of a sketch relation

**Question.** What does value `1` in the final u8 of an offset relation, and of a relation of the shared relation class outside the tangent, parallel, and polygon relations that a sketch fillet, slot, or polygon creates, select?

**Known.** `f3d.md` §3.1 "A sketch relation is the leading-block presence byte" places the u8 after the return run. An offset-class relation (`D3BD153B-EB8A-405E-9D29-69EE0C3D227C`, version `0`) with eight members stores `1`; the other offset relations and the relations of every other class except the shared relation class store `0`. Offsets of one rectangle, outward with topology matching on and off, inward, through the earlier offset call, and followed by an Extrude of the outer profile, store `0`, and so does an offset of one circle. Six further offsets made through the API (a two-point rectangle, its input curves rotated, reversed, one line, four joined lines without rectangle constraints, and a dimension added afterwards) store `0`; in each of the six the first input curve has member role `3`. No API offset call has produced role `2`. The eight-member relation that stores `1` has two members of role `2` and none of role `3`. `f3d.md` §3.1 gives the value in the tangent, parallel, and polygon relations of a sketch fillet, a slot, and a polygon. The application lists those relations as it lists the relations that the user adds. The decoder does not identify the operation that created a relation: it reads the members, mask, and return run of every relation with value `1` as for `0` and emits `sketch.relation-final-byte-assumed`.

**Need.** An offset whose members store role `2`, as the relation that stores `1` does, and saves of the other relation kinds, each recording the final byte.

### DR-27. Remaining sketch-pattern state

**Question.** What do the third rectangular-pattern flag and the positive circular closing flag select, and how are rectangular map keys assigned with two active directions?

**Known.** `f3d.md` §3.1 "The tangency subclass flags refer" defines the bounded endpoint choices and tangent-direction sign in semantic return order. "The rectangular-pattern reference run" defines the optional line-direction slots, the explicit extent flag, and direction-one symmetry. The reference count does not choose distance form. "The pattern map is an optional instance-identity cache" defines persistent curve identities, repeated groups, stale entries, circular keys, and one-row triangular rectangular keys. "The u32 run after the pattern map" defines suppression ordinals. "The text-frame class's first reference" defines its optional center point. The circular closing byte is Boolean; zero accompanies the one-direction partial-angle distribution. The format model assigns no positive-state meaning from public API property order alone.

**Need.** A positive direction-two symmetry control must bind the third rectangular flag to its serialized state. A circular pattern with a positive closing flag and a partial angular extent must distinguish symmetric from one-direction distribution. A non-empty two-direction rectangular map must identify its general instance-to-key rule. Empty maps remain valid and do not require that rule.

### DR-31. Pipe path parameterization and point-selection section frame

**Question.** Where does the section frame of a `Pipe` with a point-selection pair sit? What sets the origin and orientation of a partially consumed `Pipe` path, and which part of its path group does a `Pipe` with a point-selection pair sweep? How do Pipe path selections determine the neutral path-tangent and linearize controls?

**Known.** `f3d.md` defines the compact and legacy operation prefixes, the independent `isHollow` Boolean, the four canonical scalar owners, the settings record, the complete construction groups, the optional point-selection pair, the section frame and its section shape, and the outside-size and inward-thickness conventions. The two bytes after the operation are opaque. Forward and reverse path fractions remain exact native values. The point-selection pair does not establish a path origin. The features arena reads a `Pipe` with a new-body, join, or cut result operation as a circular section swept along its whole path group when its forward and reverse fractions both equal one, or one equals one and the other zero. A `Pipe` whose section frame stores the circular shape needs no further section test. Without a read shape, the decoder tests the result bodies of a new-body `Pipe` that has result bodies when no later feature names one of those bodies and every later body-changing feature names its own result bodies. The test passes when the result bodies are solids whose every face lies on a plane, on a cylinder whose radius is the outside radius or, for a hollow section, the inner radius, or on a torus whose minor radius is one of those radii, and the faces include at least one curved face of each radius. `f3d.md` settles the whole-path extent of a `Pipe` without a point-selection pair whose fractions are one and one, one and zero, or zero and one. Every other `Pipe` with a readable fraction reports `feature.pipe-path-parameterization-assumed`.

**Need.** A `Pipe` with a point-selection pair, saved with each section shape, shows where its section frame sits. Partial-path reconstruction needs the native path parameter origin and orientation. A `Pipe` with a point-selection pair inside its path, saved with its result body, shows which part of the path it sweeps. Controlled tangent-chain selections and curved paths must bind the neutral path-tangent and linearize controls.

**Conflict.** None.

**Note.** Remaining Pipes project as Sweeps. An explicit circular shape and valid dimensions supply a generated circular section independently of path and extent readiness. Other section constructions report `feature.design-operand-omitted`. Source properties retain decoded shape labels, raw shape values, dimensions, hollow state, point selections, and parameter expressions. Available operation and path references remain independent of section readiness. Bounded forward and reverse fractions become neutral along and against fractions with `feature.pipe-path-parameterization-assumed`, except in a `Pipe` without a point-selection pair whose sweep covers the whole path group. A point that places the section, the target bodies, and each other operand that the decoder does not read report `feature.design-operand-omitted`.

### DR-61. Cross-document selection stamp and evaluation scalar

**Question.** How does the producer allocate or derive the selection-payload stamp, and what unit and evaluation event does the scalar represent?

**Known.** `f3d.md` §3.1 "A tool body-selection record with primary index `N`" defines a u64 stamp, a u32 evaluation epoch, and a finite nonnegative f64 scalar. The scalar is not an integer identity, and the epoch is not a fixed selector constant. Selectors with the same asset, context, external body, segment, property, and version can have different stamps. Different occurrences can share a stamp. A zero stamp can occur with a valid nonzero occurrence and external-body reference, so it does not establish an absent selection or a general default. The complete native selector remains the preservation unit.

**Need.** Controlled producer saves must separate selection creation, occurrence choice, selected entity, reevaluation, source version, and relink operations. A producer trace or documented evaluator contract must establish the scalar unit and event. A stamp derivation must reproduce the known cases and predict held-out saves, or identify the allocation event and persistence boundary if the value is allocated state.

### DR-62. Producer point-property mapping

**Question.** Which producer properties or creation operations select the opaque point flags and closure state, and what is the exact producer meaning of lanes 5 and 7?

**Known.** `f3d.md` §3.1 defines the versioned point tails, companion incidence, and ownership joins. Closure `(2,1)` permits a line incidence and is not an isolated-point predicate. Lane 5 requires lane 3 and positive-zero coordinates, but zero coordinates do not imply lane 5. Lane 7 identifies a point at its single incident circular curve's center. For a point with the record form that `f3d.md` §3.1 gives for a fixed point, lane 3 is the only lane that differs between the free and the fixed state: `0` when free and `1` when fixed. Two controlled pairs of one point off the plane of a spatial sketch, every other lane `0` and no relation on the point, free and fixed with the fixed state read back, show the same single difference. An origin point can store `1` in lanes 3, 4, and 5. These constraints do not establish a producer API Boolean name for the other lanes. Neither closure nor flags select neutral construction or replace the explicit curve graph for profile admission.

**Need.** A producer trace or independently controlled saves must isolate point creation, origin creation, constraint changes, linked and reference state, visibility, and circular-center construction. The producer property mapping must predict held-out nondefault states before a writer can derive these bytes from neutral roles. Fixed and free points of other closures, of class versions 8 and 10, of other `EntityGenesis` values, of the derived, padded, inline-typed, and present-zero forms, of spatial sketches with another lane set or with a relation on the point, and with lane 4 or 5 set, with the fixed state read back, would settle whether lane 3 alone marks a fixed point.

**Note.** The decoder reads a point with the form that `f3d.md` §3.1 gives for a fixed point as a fixed point. `f3d.md` §3.1 gives that form for a fixed point and does not state that only a fixed point stores it. When the point projects to a planar sketch entity, or to a point of a spatial sketch that sets no other lane, that no relation names, and that no stated relation or dimension uses, the decoder states a Fixed relation of that entity and emits `sketch.fixed-point-assumed`; otherwise it emits `sketch.fixed-point-unprojected` and states no Fixed relation. A point that stores `1` in lane 3 and `0` in lane 5 without that form states no Fixed relation. It emits `sketch.fixed-lane-unassigned` unless it ends one or more curves and each of them is a fixed curve.

### DR-67. Base Face result choice

**Question.** Which producer fields select New Body and New Component for a sheet-metal Base Face or Base Flange, and what do the opaque carrier suffix and repeated-u32/f64 lane mean?

**Known.** `f3d.md` §3.1 defines the stable Base Face scope, ordered source-profile pairs, persistent region identities, the material-side bytes, and separate sheet-metal settings. The one-identity carrier is valid; the enclosing scope is a different record. The repeated discriminator differs between Forward results and is not a constant Forward or feature-family code. The complete carrier suffix remains opaque and has not been shown to omit result choice. Family-2 profile clauses, nonconstant loop markers, and secondary loop programs also require preservation; a family-3-only primary-loop decoder does not cover every source recipe.

**Need.** Controlled saves must vary the result choice independently while holding the sketch, regions, thickness, rule, and side fixed. Compare the carrier, settings, and profile programs and confirm each change against exact result topology. Resolve the ordered region identities to the corresponding sketch regions, including secondary loops.

**Note.** A Base Flange with an unread operation frame keeps its readable profile and governing thickness. Its selected region program remains native with `feature.design-operand-omitted`. A scope whose frame stores no admitted side pair leaves its side native with `feature.design-operand-omitted`; with a read operation frame the decoder assumes Forward and charges `feature.base-flange-side-assumed`.

### DR-74. Lost-edge runs shorter than the operand list

**Question.** Which operands of a counted edge group do the records of a
shorter unresolved run name?

**Known.** `f3d.md` §3.1 "An unresolved edge-selection record consists of"
gives the record layout, the run chaining through following headers, and the
group that a run terminates at. A run with the group's operand count carries
one record per operand. A ten-operand group with a one-record run occurs.

**Need.** A decoder must assign each unresolved record to its operand before
it can bind a shorter run. The decoder binds only a run whose cardinality
equals the operand count. The records of any other run stay unrepaired lost
edge references.

### DR-1193. Source placement of compact CutPaste locators

**Question.** Which frame and history state do the source matrices of the compact and typed CutPaste locator forms represent?

**Known.** The first locator of the 97-byte identity or 225-byte matrix wide form with prefix word `3` and discriminator `0` stores the occurrence's world placement before the transfer. Its second locator stores the destination owner's world frame. The scope matrix stores the target placement relative to that owner. An uncaptured move after the transfer can change the active world pose while these historical operands remain unchanged. Compact source locators have 62-byte identity or 190-byte matrix frames. Their matrices can equal the target scope matrix when the containing frame is identity. The frame of those compact matrices and of typed locator forms is not established by that equality.

**Need.** Save a transfer with distinct rotated and translated source and destination owners in generations that write compact or typed source locators. Compare the locator matrices and occurrence paths with the source world pose, the source owner-local pose and the target pose. Repeat after an uncaptured move.

**Note.** The decoder retains a recognized wide source world placement as `f3d:source_world_transform_cm`. The earlier-placement omission remains for the other forms.

### DR-472. CopyPaste source occurrence identity

**Question.** Which persistent identity selects the source occurrence of a CopyPaste scope whose occurrence key is the null GUID?

**Known.** `f3d.md` §3.1 "A CopyPaste scope whose occurrence relation has an owner collection" gives the target occurrence relation and the source and target local placements. Identity flags can omit either placement matrix. A component definition can have several occurrences with equal local placements.

**Need.** Join the source placement to one occurrence and its containing component through a persistent source reference.

**Note.** The transfer retains its source placement and target operands. The neutral `Place` names the copied occurrence. The source occurrence stays unstated. A `CopyPaste` whose copied occurrence does not join stays native and charges `feature.native-value-omitted`.

### DR-75. Local occurrence carrier GUID

**Question.** What does the LP-UTF16 carrier GUID at offset 44 of a local
component-occurrence carrier identify?

**Known.** `f3d.md` §3.1 "The component-record reference names the component
definition record." gives the component-definition join through the
component-record reference and the naming-space binding. Two carriers that
name one component definition record can store different carrier GUIDs. The
legacy `CopyPaste` and `R-Pattern` joins select carriers by equal carrier GUID.
The compact `CopyPaste` projection compares carriers by their component-record
reference.

**Need.** A writer must emit this GUID for each new occurrence.

**Conflict.** When a component definition record stores no naming-space
binding, the decoder keys the neutral component definition by the carrier GUID.
Two carriers of one definition then project as two definitions.

**Note.** DerivedInstance projection keys a definition without naming-space metadata
by its stream and component record. It retains explicit body bindings to that
record and reports `feature.derived-instance-definition-unresolved`. Other legacy
GUID fallbacks retain the conflict above.

### DR-77. Operation placements of identity-frame carriers

**Question.** Does the `CopyPaste` source placement or the `R-Pattern` first
instance transform equal the placement of the carrier it names?

**Known.** `f3d.md` §3.1 "A local component occurrence uses the
one-element path grammar of §1.4." gives the identity frame and its identity
placement. `f3d.md` §3.1 "Legacy `CopyPaste` is a local component-occurrence
operation." and `f3d.md` §3.1 "When a one-direction `R-Pattern` repeats a local
component occurrence" give the scope transforms for the source and the seed.

**Need.** A reader must select one placement for each occurrence.

**Conflict.** When the source or seed carrier is an identity frame and the scope
transform is not the identity, the two placements disagree. The decoder uses
the scope transform where no component-path record or direct operation table
(`f3d.md` §1.4) gives the pose of the occurrence.

### DR-78. Symmetric Extrude distance measurement without a measurement word

**Question.** Which field states whether the distance of a symmetric distance
`Extrude` is the travel on each side or the whole travel in a layout that
stores no measurement word? Which reading applies when the indexed parameter
and the fixed lane store the same distance?

**Known.** `f3d.md` §3.1 "In the current reference-aware layout, a one-sided
direction" gives the measurement word of the current reference-aware layout, and
"A symmetric distance form of the shifted and compact legacy Extrude layouts"
gives that of the legacy layouts.
A symmetric `Extrude` without indexed parameters can store lane zero as `1.2`
cm while its operation history holds planes `12` mm on each side of its Sketch
plane, for example at `x = 138.5` mm and `x = 162.5` mm for a Sketch in the
plane `x = 150.5` mm. Its prologue stores travel direction `3`, face-extend
option `2`, and side extents `[1, 0]`.

**Need.** Controlled symmetric Extrudes with a fixed lane or an indexed distance must establish the measurement when the word is absent.

**Conflict.** None in the current decoder. Historical fixed-lane reads used the distance on each side and single-lane indexed-parameter reads used the whole travel.

**Note.** The decoder leaves `measure` unset (`None`) and emits `feature.extrude-symmetric-measure-unstated` when no explicit measurement word is stored, then resolves the measure from input/after cap planes when available, clearing the loss and marking `Exactness::Derived` on proof.

### DR-79. Typed-reference Design record grammars

**Question.** What are the dimension-locus, construction-recipe, feature-prologue, and other fixed scope-tail grammars in the container generation that writes typed references?

**Known.** `f3d.md` §3.1 "The typed compact parameter form is the compact parameter form" gives the parameter form, and `f3d.md` §3.1 "In the container generation that writes typed references" gives the parameter-owner frames. In that generation every local reference carries its LP-ASCII 36 target type GUID, so each reference is 51 bytes instead of eleven. Sketch and feature records also store typed references. `f3d.md` §3.1 "A typed-reference parameter scope" gives the 196-byte scope tail and the typed reference table, and `f3d.md` §3.1 "A typed-reference sketch member-run record" gives the sketch container member run and the explicit head record. `f3d.md` §3.1 "A typed-reference companion prefix" gives the companion prefix, `f3d.md` §3.1 "A typed-reference Extrude scope" gives the typed and shifted typed Extrude prologues, `f3d.md` §3.1 "A typed-reference Extrude selection group" gives the selection group, and `f3d.md` §3.1 "The class-409 zero-body form has" gives the zero-body Base Feature. `f3d.md` §3.1 "A dimension frame of the container generation that writes typed references" gives the sketch dimension frame in the owned payload of a parameter companion. Typed dimension locus frames, construction recipes, and the other feature-specific fixed scope tails of this generation have no specified grammar.

**Need.** Sketch constraints and complete feature definitions in documents of this generation stay native until each fixed-offset grammar reads references by their encoded width.

### DR-89. Typed profile-identity entry fields and other profile forms

**Question.** What do the twelve bytes after the secondary identity in a typed profile-identity entry mean, what separates the two loop lists, and which form do the typed Extrude profile groups without a typed profile selection use?

**Known.** `f3d.md` §3.1 "A typed-reference profile selection is a construction-operand group member" gives the record grammar and the exact join. The twelve bytes are three u32 values; observed values are small, and the first is `0` or `1`. Some typed Extrude profile groups name members that are not typed profile selections.

**Need.** Controlled saves must vary one selected region to two selected regions, then add a hole and a nonempty second list while keeping the Sketch and feature operation fixed. Compare the zero region terminators with both counted-list boundaries. Vary each entry operand independently and compare the selected outer and inner boundaries and curve orientation. The other member form remains native until its complete grammar resolves.

### DR-80. Parameter collection fields

**Question.** What do the u32 before the marked reference, that marked reference, the final marked reference, and the type-version-4 prefix of a parameter collection store?

**Known.** `f3d.md` §3.1 "The twelve-byte parameter tail is" defines the collection and its counted parameter run. The u32 can equal the parameter count, can exceed it, and can be zero. The first marked reference names the record with the next index. Type version 4 also registers 61-byte records that no parameter tail names.

**Need.** A writer must emit these fields to build a parameter collection for a new Design stream.

### DR-81. Other typed compact parameter trailers

**Question.** What do the typed compact parameter frames with other expression trailers or a null owner on a feature input encode?

**Known.** `f3d.md` §3.1 "The typed compact parameter form is the compact parameter form" gives the owned and document forms. Some typed frames store the null owner reference with a feature-input or dimension `source_kind` (for example `HoleDepth` or `TaperAngle`) and the expression trailer `00 00 00 01 00`. Some owned frames store the expression trailer `00 01 00 00 00`. A null owner also occurs in the wide discriminator-`0` form with the document trailer and `source_kind` `Paramètre utilisateur`. The decoder gives up these frames as `parameter-frame` parts with `record.undecoded`.

**Need.** An ownerless feature input has no owner binding in the current parameter model, and the meaning of the set trailer bytes is unknown. A rule must bind the document trailer to a localized `User Parameter` source kind before such a frame forms a document parameter.

### DR-85. Flagged mesh-collection words

**Question.** What do the flag byte at offset 20 and the u32 at offset 25 of a flagged mesh collection store, and what does the u32 of each flagged body entry store?

**Known.** `f3d.md` §3.1 "The mesh-collection class" gives the flagged layout. The u32 at offset 25 is `1` in an empty flagged collection. A nonempty flagged collection can store its body count in this word, or store 6 or 4 with two bodies and 3 with one body. Every counted body entry stores `1`. A flagged collection can terminate its nested body-reference run with a direct owner reference.

**Need.** The value can count mesh bodies removed from the feature. A design in which mesh bodies are inserted and removed one at a time, saved after each step, establishes the meanings of these fields.

**Note.** The decoder retains the uninterpreted flagged word and entries and reports `mesh.collection-words-native`.

### DR-292. Mesh Design record words

**Question.** What do the mesh-GUID bytes at offsets 21 through 31, the prefix words of a flagged or version-6 mesh body, and the remaining mesh-operation member fields store?

**Known.** The mesh-GUID record carries eleven bytes. `f3d.md` §3.1 gives the meaning of the prefix word of a version-7 body without the flag byte. A version-6 body carries one prefix word; a flagged mesh body carries two. The operation member references a mesh body. The operation scope frame can also store marked same-segment references to the mesh-GUID records of geometry states, the state that the operation makes before the states that it takes, at frame positions that vary. The decoder lists every reference in the scope frame that names a mesh-GUID record with a reciprocal entry name among the inputs of the operation. The decoder retains the words and the operation source records and reports `mesh.guid-bytes-uninterpreted`, `mesh.body-words-native`, and `mesh.operation-records-native`.

**Need.** A design saved after individual body insert, move, and scale operations establishes the meanings of these fields. A controlled mesh operation establishes the remaining member fields.

**Conflict.** None.

### DR-293. Mesh face-group registry value

**Question.** What does the mesh face-group registry value state?

**Known.** `f3d.md` §1.1.2 "Registry field 9 is a u32 value" gives its value, `1`, which is not the number of groups. A face-group channel lists key and GUID entries. The decoder retains field 9 and all entries and uses the triangle selectors. It reports `mesh.face-groups-assumed` for another value and for a group without triangles.

**Need.** A container whose field 9 has another value.

**Conflict.** None.

### DR-115. Mesh container decode-failure taxonomy

**Question.** Which container failures are malformed input and which are an unsupported container generation, and does the retained error identify the failing stage?

**Known.** `f3d.md` §1.1.2 "When a referenced `.paramesh` container" defines the omission: a `.paramesh` container that fails the container grammar transfers no tessellation. The decoder gives up its entry as an `archive-entry` part, and the loss carries the decode error. B-rep evaluation then proceeds. A container that declares a version other than 2, or a stream whose descriptor is outside the version-2 descriptor grammar, gives up with `record.undecoded`: these are the generation stages. A failure at every other stage gives up with `record.unreadable`. The specification gives the container layout; the taxonomy of the other stages awaits definition.

**Need.** Containers that fail at each stage (magic, version, reserved run, protobuf framing, name-table order, descriptor grammar, stream encoding, declared counts) must show which of the other failures break the format and which are a later container generation, and whether the retained error text identifies the failing stage. Each stage found to be a generation stage gives up with `record.undecoded`.

**Note.** A resource-limit failure returns an error through the error path.

### DR-86. Linked component-binding entity

**Question.** What is the entity that a linked component context binding names between the component reference and the context UUID?

**Known.** `f3d.md` §3.1 "A Design component naming-space type" gives the linked form. In a Design stream that uses the linked form, every component except the root component binds in this form, and several components can name the same entity. The entity can be registered to type GUID `8ACBA2E5-5A4C-4438-8351-276DE96E6982`, add-in name `Fusion`, base-type GUID `046D6232-EDAB-414D-9CB0-A2E3F115AE1C`, and type version `4`. In other streams, the components name one entity that the MetaStream registers to no type and whose record it does not index.

**Need.** A writer must emit the entity to produce the linked form. The shared entity can group components by their parent component or source document.

### DR-87. Parameter-owner flag byte

**Question.** What does the flag byte after the `variant` byte of a parameter owner store?

**Known.** `f3d.md` §3.1 "A dimension or feature-input parameter without the null owner stores `owner_record_index`" gives the byte. It is zero in almost every owner. It is one only in scalar owners whose `variant` is one, and a scalar owner can also store variant one with flag zero. The owner of a driven dimension stores variant zero and flag zero. When the same dimension is saved driving and then driven, the 104-byte owner frames of the two saves differ in one byte, the last digit of the class tag, for example `361` in the driving save and `363` in the driven save. Each tag is `256` plus the type-table index of type `D91D429C-1BB5-4640-B49F-69AF14F463E9` in its save, and every parameter owner of a save carries the tag of that save.

**Need.** The flag can mark a suppressed parameter. A design that suppresses the feature of one scalar owner, saved in each state, and a save that creates a scalar owner with `variant` one.

### DR-88. Secondary asset-folder run

**Question.** What separates the assets of the secondary asset-folder run of the top-level manifest from the assets of the first run?

**Known.** `f3d.md` §1.3 "The asset-folder tail is the unique suffix" gives both runs. The secondary run is empty in most documents. In documents that also store a toolpath, animation, or simulation asset, it lists the `Simulation Model` folder, and the first run lists the Design, toolpath, and animation folders.

**Need.** A writer must place each asset in the correct run. A document with two simulation studies, or with a simulation asset and no toolpath, shows which asset kinds the secondary run holds.

### DR-92. Current revision of a component definition

**Question.** When a component definition is stored as revisions, each binding its own context UUID, which revision is current?

**Known.** An assembly can store a component definition as two record pairs that repeat one record index. Both pairs carry the component's name and each binds its own context UUID, and neither UUID occurs elsewhere in the design. The later pair is longer and carries typed references.

**Need.** A design whose persistent identities use one of the two UUIDs, or whose component properties differ between the revisions, must show which revision Fusion treats as current.

**Conflict.** Treating either revision as the only binding discards a naming space a persistent identity could select.

**Note.** The decoder selects the earliest record as defining the component, lets every bound UUID select its naming space, and reports `assembly.component-definition-revised`.

### DR-93. Sheet-metal rule words and version-0 entries

**Question.** What do the first entry and the three u32 words after the leading word of a sheet-metal rule state, and do the leading word, the second to sixth entries and the gap entry of a version-0 rule, its byte after the first entry, the f64 before the material name of a version-0 rule or of an inline version-1 tail, the entry before the thickness entry of that tail, and the entries of a rule of a version above 1 have the meaning of the version-1 values?

**Known.** `f3d.md` §3.1 defines the second to sixth entries, the leading word, the gap entry, the thickness entry and the K factor of a version-1 rule. Its remaining values are the bend-relief shape, the shape and the placement of the two-bend corner relief, and the radius of the three-bend corner relief. The first entry stores the expression `Thickness`, which is also the expression of the three-bend relief radius of the rule. The u32 before the sixth entry stores `0` or `3`, which is also the two-bend relief shape of the rule. A rule that stores `0` there can differ from one that stores `3` in the expression of its sixth entry too. The word after the fourth entry is `0` or `2`. The first word after the fifth entry, behind the UUIDs of a version-1 rule, is `0` in version 1 and `6` in version 0. A rule whose bend-relief shape and corner placement are both `0` stores `0` in both. A version-0 rule stores six entries at the same places among the words, and its f64 before the material name is `0.44`, the default K factor. The inline tail of a version-1 rule stores `0.44` at the same place. The byte after the first entry of a version-0 rule is `0` or `1`.

**Need.** Rules that each change one value: the bend-relief shape, the two-bend relief shape alone, the two-bend relief placement, and the three-bend relief radius. A version-0 rule whose bend radius and K factor differ from their defaults confirms the version-0 places, and a version-1 rule with an inline tail and another K factor confirms the inline place.

**Conflict.** None.

**Note.** The decoder reads the second entry of a version-0 rule as its inside bend radius and the f64 before its material name as its K factor, with `feature.sheet-metal-rule-values-assumed`. It reads the leading word, the third to sixth entries and the gap entry of that rule as in version 1, with the same loss. It reads the first entry as the radius of the three-bend relief, the word after the fourth entry as the shape of the bend relief, the first word after the fifth entry as the placement and the second as the shape of the two-bend relief, and the entry before the thickness entry of an inline tail as the gap, with `feature.sheet-metal-rule-relief-assumed`. It leaves the f64 of an inline version-1 tail in the source record. It reads a first entry named `Thickness` as the sheet thickness of a rule of a version above 1, with the same loss. It keeps the gap, the bend-relief remnant and the corner reliefs as native options and reports `feature.sheet-metal-rule-controls-native`, which also names each value that stays in the source record.

### DR-94. Freedom entry word `1`

**Question.** What does the u32 word `1` before a freedom code state, in place of `2` or `3`?

**Known.** `f3d.md` "**Joint freedoms.**" gives the entry and the words `2` and `3`. An entry with word `1` stores an empty expression and a value. The value of a translation lies in its enabled range. The value of a rotation can be `2π` in an entry whose enabled range does not hold that angle. The first f64 of the entry can differ from the maximum of the freedom's lane in the joint record. The word occurs in motion records of versions `2` and `3`.

**Need.** Saves of one joint that is moved by a drag, by a drive command, and by a contact, compared at the word.

**Note.** Where the two maxima of a rotation differ, the decoder states the range of the lane for a joint with several freedoms and charges `assembly.joint-limits-assumed`. For a revolute joint whose first motion record stores the other maximum, it keeps both limits as native options and charges `assembly.joint-angular-limits-native`. Where only the motion record of another occurrence stores the other maximum, it states the range of the lane and charges `assembly.joint-limits-assumed`. An occurrence whose first f64 is π does not count as a second maximum.

### DR-95. Rectangular-pattern direction selection kind `16` and the reference at offset 138

**Question.** What does selection kind `16` select in a rectangular-pattern direction record, what do its origin and displacement mean, and which objects do the auxiliary selection references name?

**Known.** `f3d.md` §3.1 "A rectangular-pattern direction record has a 220-byte, 221-byte, 195-byte, 196-byte, 215-byte, 216-byte, or 395-byte form" gives the frame, the U-then-V order, and the direction as the normalized displacement. Kind `8` selects a linear edge, with the edge start point and the edge vector, or an origin axis (`f3d.md` §3.1 "The selection operand of a direction record with selection kind `8`"). In the committed designs, each kind-`8` record whose selection names an origin axis stores origin `0.175` cm and displacement `2.075` cm along that axis, which end at the values `0.175` and `2.25` of the origin axis record. A kind-`16` record stores a unit displacement and an origin on the selected entity. The reference at offset 138 names a record outside the scope reference table. The 215-byte extent form and the 216-byte spacing form have two further marked references after its selection reference; these links remain native. The 241-byte circular-pattern axis frame has two marked links at offsets 133 and 144 after its selection reference. Its axis origin and displacement read; the two links remain native with `feature.circular-pattern-axis-links-native`.

**Need.** A writer must emit the selection kind, the origin, and the reference at offset 138 for a direction that does not come from a linear edge, and a reader must know whether a kind-`16` origin is a point of a planar face, an axis, or another entity. Save circular and rectangular patterns with only the selected axis or direction changed. Compare the two further links and their target records to bind them to their source objects.

**Note.** A kind-`16` direction record can store displacement `(0, 0, 1)` and U distance `-1.5` cm while a payload record supplies V displacement `(1, 0, 0)`, with both counts two and V distance `1.5` cm. The decoder transfers the two directions and their 15 mm spacings. The linked forms retain their two further selection links with `feature.rectangular-pattern-direction-links-native`.

### DR-654. Stored profile loop curves off the selected material boundary

**Question.** Which sketch curves does a typed profile loop list when two coincident curves share one boundary interval, which piece of a line that ends inside the selected material does it list, and in which of the regions that the line enters does a loop list it?

**Known.** `f3d.md` "When the loops of a typed or compact profile group join the Sketch exactly" gives the transition reading. Each stored entry has a decoded piece on a selected atomic boundary, a line or circle with a shared boundary interval under `feature.profile-coincident-boundary-assumed`, or a piece in the interior of a selected region, which the loop traverses as a slit under `feature.profile-partial-entry-assumed`. For such a line, the second and third entry fields can equal the ordinal and count of the line piece inside the region when the other curves of that region divide the line. Two coincident lines listed as separate entries resolve under the transition reading: the alias line takes its certified boundary interval and charges `feature.profile-coincident-boundary-assumed`, and an entry with several pieces, or a piece with no identity use in the selected boundary, also charges `feature.profile-partial-entry-assumed`. A Cut whose stored transition inserts, deletes, and updates no face has no changed plane and no certificate, so its selection stays native.

**Need.** Controlled Extrudes of one region with a line that ends inside it, at several positions and across several regions, with the stored loops and the resulting end caps, to state which piece a loop lists for such a line and when a region lists it.

**Conflict.** None.

### DR-98. Persistent selection long-tail fields

**Question.** What do the u32 and u64 fields in the fourteen-byte persistent selection tail select?

**Known.** The 204-byte member retains the complete local, asset, and context identity and a present optional slot. Its extra bytes are `00`, u32 `2`, u64 `1`, and `00`. A following Design header or the stream-end boundary terminates the tail. The frame extent distinguishes this form from the 190-byte member without a new identity field. A further member form follows the context identity with u32 `2`, eleven zero bytes, and a run of u32 `255` values up to the next Design header; its owning Extrude selection group then has no admitted member.

**Need.** Independently varied tail fields and an unchanged selected entity must establish each field's meaning before the grammar admits other values.

**Conflict.** The tail values alone do not assign a new selected entity or an additional member.

### DR-1243. Fields of a conic sketch curve

**Question.** What do the marked reference after `rho`, the bytes `01 00`, the f64 and the two Boolean bytes after the control points, and the three marked references after the curve block of a conic sketch curve encode?

**Known.** `f3d.md` §3.1 "Type GUID `111A78C2-801B-4D1D-B92D-05E2B34D991F`" gives the conic payload. In one conic, the weights are `1`, `rho / (1 - rho)`, and `1`, the first reference names a record of type `D91D429C`, the f64 is `1e-12`, both Boolean bytes are `1`, and the three trailing references name the apex, end, and start points in that order. Conics with `rho` `0.6` and `0.3`, and conics set to construction geometry, store the same values in these fields. In each pair of a profile conic and a construction conic, the construction value of the base members that end the conic frame is the only difference after class tags, timestamps, and identifiers; `f3d.md` §3.1 gives that flag. The decoder reads the shape ratio, the curve block, and that flag, and leaves these fields unread.

**Need.** A conic whose shape ratio a parameter drives, and a conic edited after its creation, would name the reference and the Boolean bytes.

### DR-99. Sketch ordinal collection frame tail

**Question.** What fields follow the counted sketch-member run in a Geometry ordinal collection frame?

**Known.** `f3d.md` §3.1 "The current sketch entity container" defines the collection prefix, property block, counted local-reference run, and reciprocal sketch membership. The counted run does not consume the frame. The remaining bytes include nonzero values.

**Need.** A complete field grammar must identify the tail boundaries and reference roles before a writer can construct the full collection frame.

### DR-891. Fixed Chamfer face groups

**Question.** Does the fixed specification of a Chamfer scope apply to each role-`0x0000001000000000` face group beside the scope's one role-`0x0000000800000000` edge group, and in a two-distance scope, which distance applies to each side of a chamfer face that the transition inserts along a face-group edge?

**Known.** In a scope without a set list, groups and the fixed scalars store no assignment cross-reference. The decoder applies the fixed specification of the edge-role group to each face-role group of the scope that no set names, and charges `feature.chamfer-fixed-face-group-assumed` for this assumption. A fixed two-distance Chamfer with distances 0.5 mm and 0.5 mm, one edge-role group, and one face-role group puts every chamfer face along a face-group edge 0.500 mm from that edge, which is the stored setback. Equal distances give the same face for both orientations.

**Need.** A fixed two-distance Chamfer with unequal distances, one edge-role group, and one face-role group shows which distance applies to each side of a face-group chamfer face.

### DR-101. Fixed typed occurrence path discriminator

**Question.** What binding does the path discriminator of a fixed typed local component occurrence select?

**Known.** The u32 path discriminator follows the typed definition reference at offset 75. The path terminator at offset 79 and the occurrence ordinal at offset 80 follow it. The definition references, owner, and stored placement identify the local occurrence independently of a neutral interpretation of this word.

**Need.** The discriminator's target domain and binding rule are needed to retain its meaning in a component path.

**Conflict.** An occurrence ordinal does not state a path-discriminator binding.

**Note.** The fixed native occurrence record retains the discriminator value without a component-path binding.

### DR-282. Legacy body-group flag blocks

**Question.** Do the primary and paired class tags determine the frame and flag block of a legacy body group?

**Known.** Legacy body groups with primary/paired classes 257/262, 323/262, and 338/261 have flag block `01 01`; classes 328/263, 282/262, and 302/258 have flag block `00 01`. The group parser accepts both Boolean values for the variant and closing flag and closes the frame by record index.

**Need.** Controlled files that vary each flag for each class pair.

**Conflict.** None.

**Note.** The flag block is retained in the native group frame.

### DR-130. Construction-operand group closing flag

**Question.** What does closing flag `1` in the tail flag block of a construction-operand group select?

**Known.** `f3d.md` §3.1 "Every `Extrude`, `Extrusion`, `Fillet`" defines the group tail. The flag block ends with the closing flag after `variant`. The closing flag is `0` or `1` in the two-byte and three-byte blocks. The role, members, and references of the group are the same for both values. The decoder reads both values with the same group semantics, keeps the flag in the native group frame, and reports `feature.construction-closing-flag-assumed` for each group with closing flag `1`.

**Need.** A writer that generates a group must choose the closing flag, and a reader must know whether value `1` changes the group's operation semantics.

**Conflict.** None.

**Note.** Every legacy body group in DR-282 has closing flag `1` in the two-byte block.

### DR-104. ACT component-link root selection

**Question.** Can an ACT segment contain only non-root component links, or does another reference identify its document-root link?

**Known.** `f3d.md` §3.1 "An **ACT component link** payload" defines the complete component-link frame. The tracked-entity field is a record reference. A link can close under this frame without its tracked-entity reference having value `3`. Exact frame closure does not establish the link's document-root role. An ACT stream can hold one link that tracks a component-type entity other than `3` while the Design component type has many entities and no entity `3`.

**Need.** A join between the ACT references and the Design root component must name the root among several component-type entities when a stream holds more than one link and the component type has no entity `3`.

**Conflict.** No complete root-selection rule is defined.

### DR-145. Extrude selection member scope tail

**Question.** What do the f64, the u32 with value `0x104`, and the two chain references in the 50-byte scope tail of an Extrude selection member mean?

**Known.** The tail follows the 190-byte member frame when the optional slot is absent. The u32 has value `0x104`. The two chain references name indexed records of the same segment that follow the member. The closing marked reference names the owning Extrude scope.

**Need.** Files that vary the Extrude options and the selected profile, to find which option writes the tail and what the chain records carry.

**Conflict.** None.

### DR-154. Extended Extrude selection member tail

**Question.** What do the bytes between the 190-byte frame of an Extrude selection member and the next indexed record header carry when the tail is neither the fourteen-byte nor the fifty-byte form?

**Known.** A tail that a following header ends is 1 to 1024 bytes long. When no header follows, the tail runs to the stream end. Stored tails include five zero bytes; a UTF-16 fragment of a UUID followed by fourteen bytes; zero bytes followed by u32 values and marked references of the same segment; a second length-prefixed UUID; an unlengthed indexed record; and a run of zero bytes to the stream end. The member ends at the next indexed record header, or at the stream end when no header follows.

**Need.** Files that vary the Extrude options and selected profile, to find which option writes each tail and what its fields name.

**Conflict.** None.

### DR-165. Composition of multiple Sketch-profile operands

**Question.** How does one Extrude profile group combine Sketch-profile operands from different Sketches when their nested selections use region and bounded-face forms?

**Known.** Each member uses the Sketch-profile frame in `f3d.md` §3.1. Each frame stores an asset UUID and a decimal Sketch entity suffix. Its nested selection can carry counted profile regions or a bounded-face recipe. The construction group preserves member order.

**Need.** A rule that combines the member selections and their Sketch frames into the complete extrusion profile.

**Conflict.** None.

**Note.** The decoder retains each profile operand in the native scope. When all operands of an Extrude group name the same planar Sketch and each carries a region selection, the decoder composes them as the union of their selected regions under `feature.extrude-profile-group-union-assumed`. Every other multi-operand group stays native and emits `feature.extrude-profile-group-native`. A same-sketch group whose composition cannot run (including on a spatial Sketch) stays native and emits `feature.profile-region-unresolved`.

### DR-257. Entity-selection serialization form

**Question.** What does the u32 serialization form after `u32 2` in a nested entity-selection member encode?

**Known.** `f3d.md` §3.1 "A nested entity-selection member has primary indexed record `N`." states that the field is `0` or `1`. The field layout after it is the same for both values. Every member in one Design stream stores the same value. Value `1` occurs in documents whose product version is an ASM 231 or 232 Windows build; documents from the same builds also store value `0`. Members of both values resolve their identities to Sketch curves that close Extrude profile regions and to Revolve axis lines.

**Need.** A pair of documents that differ only in the form value, and the Fusion setting or document generation that produces each value.

### DR-4274. Numbering of a selection with one identity

**Question.** Does an entity-selection member with a sole identity, whose identity record has no registration of type `90055C05-546C-4EE7-B3C9-3DD922AD0C9C` version `0`, state whether that identity names a Design object (a Sketch curve, a `WorkPlane`, a `WorkPoint` or an origin entity) or an entity of the shape history?

**Known.** `f3d.md` §3.1 gives edge selections whose sole identity resolves through history to one edge of the preceding topology. A sole identity can also name a Sketch curve by its record index, a `WorkPlane` or a `WorkPoint` by the record index before its scope, or an origin entity. The Design stream and the shape history have separate numberings, so one number can name an object of each. An identity record of that type names a record of the Design stream.

**Need.** A save whose identity record of a sole identity has another type, with a member that selects a Design object and a member that selects an edge.

**Conflict.** None.

**Note.** The decoder reads such a number as the Design object and reports `feature.selection-sketch-or-body-assumed`. The pick of a Sketch curve keeps the geometry of the history entity as its witness. The number of the parent of an offset plane can name an origin plane of the root component. The solved frames of the two planes confirm that reading, and it carries no report.

### DR-258. Second marked reference of the 87-byte scope tail

**Question.** What record does the marked reference at tail byte 30 of an 87-byte parameter-scope tail name, and does it change the operation of its scope?

**Known.** `f3d.md` §3.1 "A parameter scope is one logical indexed record" states that tail byte 30 of the 87-byte tail is `0x01` when it begins a second marked reference, and that the preceding history-state identity is then at tail offset 41. In `SplitFace` scopes the reference names a record index that no indexed header in the stream carries. These `SplitFace` scopes have the same splitting-tool and target groups as the 77- and 78-byte forms, and the projection does not read the reference.

**Need.** Controlled saves of one `SplitFace` before and after an edit that creates the reference, with the record that carries the referenced index.

### DR-263. Sketch Geometry member byte 34

**Question.** What sketch state does byte 34 of the sketch container's Geometry member encode?

**Known.** `f3d.md` §3.1 "The current sketch entity container has type GUID" gives the member layout. Byte 34 is `0` or `1` and lies between the u32 ordinal at member offset 30 and the visibility flag at offset 35. Its value is independent of the visibility flag, the ordinal collection, the placement orientation, and the planar or spatial form of the sketch geometry. Member type version 3 stores the same `0`/`1` byte between its ordinal and its visibility flag.

**Need.** Saves of one sketch that change one per-sketch setting at a time (Slice, 3D Sketch, Show Profile, Show Points, Show Dimensions, Show Constraints, Show Projected Geometries), each recording the value of byte 34.

**Note.** The decoder stores byte 34 in the native sketch visibility field `sketch_flag` and emits `sketch.geometry-flag-unprojected` when it is `1`.

### DR-264. Sketch geometry group fields

**Question.** What do byte `01` at offset 49 and the f32 values at offsets 62 and 66 of a sketch geometry group store, and which operations write a group?

**Known.** `f3d.md` §3.1 "A sketch geometry group has type GUID" gives the layout and the ownership joins. Every group stores `01` at offset 49 and f32 `1.0` at offsets 62 and 66. The sketch that owns a group is named by the reference table of a `MeshSection` scope. Fusion 2706.1.17 writes one group for `Create Mesh Section Sketch` on a mesh body in a `Base Feature` with the XY construction plane. The group has the `86 + 11N` form, `01` at offset 49, f32 `1.0` at offsets 62 and 66, ordinal `1`, and 25 member references.

**Need.** Groups written by another operation, or groups with other values in these fields.

### DR-280. Body-recipe serialization form above one

**Question.** What tail layout does a body-recipe serialization form above `1` select?

**Known.** `f3d.md` §3.1 "A class-365 whole-body member starts after its indexed header" states that forms `0` and `1` store the standard tail layout. The decoder reads the standard tail layout for every form value, keeps the form bytes in the native operand, and emits `body-recipe.serialization-form-assumed` for each operand with a form above `1`.

**Need.** A document that stores a body-recipe operand with a form above `1`, and the tail layout of that operand.

**Conflict.** None.

**Note.** DR-257 records the serialization form of nested entity-selection members.

### DR-288. Sketch geometry group ordinal

**Question.** Does the u32 ordinal at offset 21 of a sketch geometry group equal the u32 ordinal at member offset 30 of its owning sketch container's Geometry member?

**Known.** `f3d.md` §3.1 "A sketch geometry group has type GUID" gives the group layout. The final reference of the group names its owning sketch container. `f3d.md` §3.1 "The current sketch entity container has type GUID" gives the positive ordinal at member offset 30 of that container's Geometry member.

**Need.** A group whose ordinal differs from the member ordinal of its owning sketch, or saves that renumber the sketches of one ordinal collection and record both values.

**Conflict.** None.

**Note.** The decoder keeps the group for each ordinal value and stores the ordinal in the `ordinal` field of the native `sketch_geometry_groups` record.

### DR-289. Sketch geometry group membership

**Question.** Which records does the member run of a sketch geometry group list, and does the counted member run of the owning sketch container name the group?

**Known.** `f3d.md` §3.1 "A sketch geometry group has type GUID" gives the counted member run in strictly increasing record-index order and the final owning-sketch reference. `f3d.md` §3.1 "When the final eleven bytes of a sketch point or curve primary record" assigns a point or curve whose direct owner backlink names a group to the sketch container that the group names.

**Need.** A group whose member run omits a record that backlinks to it, a group that lists a record with another backlink or a record of another type, and a sketch container whose counted member run omits its group.

**Conflict.** None.

**Note.** The decoder assigns a point or curve whose backlink names a group to the sketch that the group names, stores the group record index in `geometry_group`, and emits `sketch.geometry-group-member-unlisted` when the member run omits the record. The native `sketch_geometry_groups` record keeps the member run in `members` and the owning sketch reference in `sketch_reference`. A member reference that names a record without a decoded backlink to the group assigns no owner, and the decoder emits `sketch.geometry-group-member-unbacklinked`.

### DR-302. Word before the body-group reference of a Reverse Normal scope

**Question.** What does the u32 before the marked body-group reference of a `Reverse Normal` scope encode when it is not `1`?

**Known.** `f3d.md` §3.1 "A `Reverse Normal` scope reverses" gives u32 `1` at offset 21 of the compact prefix and offset 25 of the shifted prefix, for any number of body-group members and for the linked scopes of a Reverse Normal of several components. One marked reference to the body group follows it. The decoder keeps a scope with another value as a native feature.

**Need.** A `Reverse Normal` scope with a value other than `1`, and the selected bodies as the application shows them.

**Conflict.** None.

### DR-303. Link GUID shared by several Reverse Normal timeline items

**Question.** Can one non-null link GUID occur in the linked scopes of more than one `Reverse Normal` timeline item, and how does a reader then assign the linked scopes that are not timeline items?

**Known.** `f3d.md` §3.1 "A `Reverse Normal` scope reverses" gives one shared non-null link GUID for the linked scopes of one item, with the scopes that the timeline does not name taking the positions directly after the named scope.

**Need.** A save with two Reverse Normal items of several components each, and the link GUIDs of their linked scopes.

**Conflict.** None.

**Note.** When several timeline items carry one link GUID, the decoder leaves the linked scopes that are not timeline items without a timeline position and reports `feature.reverse-normal-link-shared` for each. A linked scope whose link GUID no timeline item carries takes no position and is reported as `feature.reverse-normal-link-unplaced`.

### DR-1250. Rib and Web wall finish and side

**Question.** What do wall-control bytes 0, 2, and 4 of a `Rib` or `Web` scope select, what does the flag byte of a curve entry select, how does a nonzero draft angle or root fillet radius change the wall, on which side of the curves does a one-side wall lie, and what prefix does a `Rib` of type version `4` store?

**Known.** `f3d.md` §3.1 "A `Rib` or `Web` scope grows a wall" gives the prefix. §3.1 gives the wall of a zero draft angle and a zero root fillet radius. Symmetry byte `0` puts the whole thickness on one side of the curves. With neither a draft angle nor a root fillet, bytes 0, 2, and 4 store `0` for every combination of flip, symmetry, extent, and extension. The remaining wall settings of Fusion are the thickness location and the draft direction. Byte 4 can be `1` alone or together with byte 2 on a wall with a zero draft angle; the side faces are then parallel planes that lie the stored thickness apart. When byte 0, 2, or 4 stores `1`, the decoder keeps it in the native options and reads the wall as if the byte were `0`. It reads the curves of the wall from the profile groups, also when a curve entry stores flag `0`. Both readings charge `feature.rib-wall-control-assumed`. The decoder keeps the flag of each curve entry in the native record. It states no side for a one-side wall. It keeps the draft angle and the root fillet radius in the native options and charges `feature.rib-wall-finish-native` for each, except a value whose owner record stores `0` and whose parameter, if any, is the literal `0`. For that zero value, the native options keep only its parameter. Any other value leaves the draft or the root fillet unstated. A `Rib` of type version `4` stores a 370-byte or 392-byte frame, and the decoder keeps it as a native feature.

**Need.** Saves that each change one of the thickness location without a draft angle, the draft direction without a draft angle, the drawing direction of one profile curve, a nonzero draft angle, a nonzero root fillet radius, and the flip of a one-side wall, with the faces of each result, and saves of one `Rib` of type version `4` that each change one control.

### DR-1264. Rib and Web head property block

**Question.** Which producer state writes the `Rib` and `Web` scope head with property-block presence byte `0`, and which writes presence byte `1` with its empty block?

**Known.** `f3d.md` §3.1 "A `Rib` or `Web` scope grows a wall" gives both head forms and the presence byte at offset 20 that selects them. The decoder reads both forms.

**Need.** One model saved to the cloud and exported, and the same model exported unsaved, on one Fusion build.

### DR-1282. Body-map selectors read as ordinals

**Question.** When does Fusion write a Design body map whose selectors are body ordinals in a blob whose body records carry nonnegative ASM body keys?

**Known.** `f3d.md` §3.1 gives the body-map pair `(u64 body_selector, u64 entity_suffix)` and the key-first selector reading. A body map of `n` pairs can store the selectors `0` to `n - 1` in pair order for a blob of `n` body records, where some selectors equal the key of another body record. The key-first reading then names one body record by two selectors; the ordinal reading names each body record once. No file under `corpus/` stores such a map. The decoder decides the reading once for each blob, from the blob's body records that are not sketch regions, before it keeps only the bodies that the maps select. When the selectors of every Design body map that names the blob are exactly the ordinals of those body records, and the key-first reading of the selectors that are not history-only resolves each of them and names one body record twice, the decoder reads every selector of those maps as a zero-based ordinal. It records the reading on each body binding and on the state head of the blob, and reports `geometry.body-map-selectors-ordinal-assumed` once for the blob. Body records that carry no key do not change the rule. The encoder refuses a body-key edit in such a blob.

**Need.** A save in which a body-map selector equals the ASM body key of a body record other than the one at that ordinal, with the Fusion version and the edit that wrote the map.

**Conflict.** None.

**Note.** Without the ordinal reading, the decoder refuses a blob whose kept selectors name one body record twice.

### DR-308. Canvas flag byte before the second boundary

**Question.** In the layouts other than the legacy and the modern layout, what does the flag byte before the second boundary segment of a Canvas geometry record select, and does a zero value change the image placement or display?

**Known.** `f3d.md` §3.1 "Canvas geometry has eight fixed prefix layouts." gives the byte position in each layout, and the meaning of the byte in the modern layout: the display-through option. The byte is zero in the legacy layout and zero or one in the other layouts.

**Need.** Saves of one Canvas in each of the other layouts, with display-through on and off, compared byte for byte.

**Conflict.** None.

**Note.** The decoder places a Canvas with a zero byte in one of these layouts by its boundary segments and payload frame, keeps the byte in the native `second_boundary_flag` field, and reports `appearance.reference-image-flag-assumed`.

### DR-881. Tracked-entry record variants

**Question.** What selects the 37-byte or the 33-byte form of a side-face entry and the token-string form of a body entry (type `335CC7BD-BBE5-40AA-9E8C-5EC99D427A3A`), what does the reference that other body entries (type `ABA79BE7-D8D2-4C17-B59B-C2035E111F77`) store in place of the null reference name, and what do the two operands after the sense word of a curve-record entry (type `2DEE34BE-FA70-4D54-979C-164D86FDA786`) encode?

**Known.** `f3d.md` §3.1 "**Tracked entries of an `Extrude`.**" gives the three records and the key of a side-face entry. Streams with serializer magic `1234` store both side-face forms. A body entry can also store each side token as its own LP-ASCII string, with no offset list, and other body-entry prefixes occur. One curve record of a side-face entry stores one counted curve list in place of two. The GUID of a body entry is the browser-node GUID of the result body. The side-face entries of an `Extrude` in a design whose timeline lists `Sketch` items and one `Extrude` are in the 37-byte form, and `f3d.md` §3.1 "**Tracked results of a circle profile.**" gives the curve record of a circle profile. In other designs, the tracked-results table of one `Extrude` holds side-face entries of the 37-byte form, of the 33-byte form, or of both forms. Entries with the same sense word in their curve entry and the same scope byte at offset 27 occur in both forms.

**Need.** A writer must choose the side-face form and fill the body entry's reference and the curve entries' operands.

### DR-882. Timeline-context counters and context value

**Question.** What do the `Dc<Family>MetaType` counters and the u64 context value of the timeline context record count?

**Known.** `f3d.md` §3.1 "**Timeline context.**" gives the record layout. A design with one `Sketch` and one `Extrude` stores the counters `1` and `1` and the context value `2`. In a stream with serializer magic `1234`, each counter is at least the largest family ordinal of the timeline items of its family, and it can exceed it. Counters can name families that have no item in the timeline. The context value can equal the number of timeline items, be `0`, or exceed both the number of items and the sum of the counters. A design whose timeline holds one `Base Feature` item stores the counter `DcBaseFeatureMetaType = 1` and the context value `0`. `f3d.md` §3.1 "**Design records of Sketch items.**" gives the counter of `Sketch` items and the context value of a design whose timeline holds only `Sketch` items, or only `Sketch` and `Extrude` items, and whose parameters keep their `d<n>` names. In a design whose timeline also holds items of other families, `DcSketchMetaType` can exceed the number of `Sketch` items, and the timeline context can omit it. A design whose parameters were renamed can store a context value below the largest `n` of its remaining `d<n>` names. A design whose timeline lists `Sketch`, `Extrude`, and `Sketch` stores the context value `2` or `3`; `Sketch`, `Extrude`, `Sketch`, `Sketch` stores `4`; and `Sketch`, `Extrude`, `Sketch`, `Extrude` stores `4`. In each, `DcSketchMetaType` and `DcExtrudeFeatureMetaType` are the numbers of items of their families. The timeline context of a design whose timeline lists `Sketch` items and one `Extrude` references one browser-node member, the result body's.

**Need.** A writer must write correct values for designs with other item sets. The counters against the ordinals of deleted items, and the context value against the rolled-back position and the deleted items, would settle it. A design whose timeline lists two or more `Sketch` items before its first `Extrude` would give the value for that case.

### DR-883. Extrude side-face walk outside one-sided loops of lines

**Question.** Which curve takes the lowest side token of a loop that holds an arc? In which order do the regions of a profile of several regions take their side-token ranges? Which curve starts the walk, and in which direction, for a reversed-direction, two-sided, or symmetric `Extrude`, and a stream whose serializer magic is not `1234`? In which order does the identity record store the hole loops of a region and the entries of a loop? For a loop that is a hole of one region and the exterior loop of another, which side faces are tracked, and which sense do their curve records store? Which sense does an exterior loop's curve record store in a profile of several regions?

**Known.** `f3d.md` §3.1 "**Side-face walk.**" gives the ring of each loop of lines and arcs of a one-sided join, new-body, or cut `Extrude` with reversed-direction byte `0` in a stream with serializer magic `1234`, its orientation, the contiguous token range of the loop and its direction, and "**Walk of a loop of lines.**" gives the curve that takes the lowest token of an exterior or hole loop of lines. In streams with serializer magic `1234`, the loops that hold arcs belong to two-sided, symmetric, or reversed-direction `Extrude` features or to profiles of several regions, and the only such loops of a one-sided `Extrude` with reversed-direction byte `0` are hole loops of arcs only. The range and the direction that "**Side-face walk.**" gives for an exterior loop that holds an arc are those of the exterior loops of lines and of the loops with arcs in streams with other serializer magic. In streams with other serializer magic, the lowest token of a loop that holds an arc goes to the curve that the walk of a loop of lines names when `C` is the loop curve of the largest record index on some loops and to another curve on others; the largest or smallest record index or primary identity of the loop's curves, of its lines, of its arcs, or of its sketch points each give the start on some loops only. In streams with other serializer magic, the walk of a loop of lines names the side faces of most loops of lines. On the others, the tracked side-face keys run in the walk's direction from a start one line away, and the stored body has no side face for one loop line or for any loop line. With reversed-direction byte `1`, the side tokens of a loop of lines run against the ring. A new-body `Extrude` whose profile was selected again can store the side tokens of its one loop of lines from `7`; its tracked-results table then keeps side entries with the keys `3` to `6` whose curves are no longer in the loop. The side face of a whole-curve loop entry can be split into two tracked side entries, whose curve records store the operands `1` and `3`, and `3` and `3`. The entries of a loop stand in ring or reverse ring order in some loops; ascending or descending primary identity, record index, or side token each give the stored order of few loops. `f3d.md` §3.1 "**Profile with circular holes.**" gives the records and side tokens of a region whose hole loops are circles, and the ranges of a region with one hole loop. In streams with serializer magic `1234`, the exterior loop is the first loop of every region whose hole loops are circles; in regions with hole loops of other kinds and in streams with other serializer magic, it is the first loop of most regions and stands at another position in some. Its side faces take the tokens from `3` at every position in each region with hole loops of streams with serializer magic `1234`, and in most such regions of other streams. In a region with two or more hole loops, the exterior loop takes the range from `3`, and the hole ranges follow the stored order of the hole loops in some regions and another order in others. In such regions whose cap faces hold every hole loop, all in streams with other serializer magic, the order of the hole loops on the cap face is the order of their ranges. The stored order of two or more one-entry hole loops is ascending in their primary identities in some regions, descending in others, and neither ascending nor descending in others; in streams with serializer magic `1234` it is neither in most regions. The record order of their sketch curves, the coordinates of the circle centres, the radii, and the distance and the angle of the centres about an exterior circle's centre each give the stored order in some regions only. The side face of a one-sided or two-sided `Extrude` whose profile is one loop of one entry has side token `3`. A symmetric `Extrude` of such a profile can carry side token `5` without side token `3`. A loop whose curves form a hole of one region and the exterior loop of another region of the same profile has no single stored form: a one-circle loop of that kind can have no tracked side entry, a side entry whose curve record stores sense `1`, or one that stores all ones, and a loop of several whole-curve entries can have side entries with sense `1` or none.

**Need.** A one-sided reversal-`0` `Extrude` of a stream with serializer magic `1234` whose profile loop holds an arc: it gives the curve that takes the lowest token of such a loop and shows the range and its direction for an exterior loop that holds an arc. The stored order of the hole loops of a region with two or more holes and the order of their side-token ranges, which a writer of such a region must choose. The region order of multi-region profiles against the stored region order and the region geometry. The `AlongDistance` values of reversed-direction `Extrude` features against their token direction. A two-sided or symmetric `Extrude` of a loop of several lines. An `Extrude` whose stored profile normal is opposite its Sketch's normal, to tell whether the `AlongDistance` sign or the extrusion direction against the Sketch normal orders the tokens. The records of a split side face. A writer names side faces by the walk and stores the entries of a loop in ring order.

### DR-1040. Side entries and side tokens of a sketch-driven Revolve

**Question.** Which profile loop entries of a sketch-driven `Revolve` take side entries in its tracked-results table, in which order do their side tokens follow the loop, and when does the table hold no body entry or more than one?

**Known.** `f3d.md` §3.1 "**Revolve tracked results.**" gives the table: consecutive keys from `3`, side entries of type `335CC7BD-BBE5-40AA-9E8C-5EC99D427A3A` and body entries of type `ABA79BE7-D8D2-4C17-B59B-C2035E111F77`, and the key after the last key. For a profile of one region with one loop, a table holds one of four runs: side entries from key `3` and then one body entry; side entries only; two runs of side entries that each end with a body entry; or side entries, one body entry, and a second run of side entries that ends the table. In a table of the first form the side entries can name the loop curves other than the axis line, one entry for each curve. In other tables a side entry names a curve that the stored loop does not hold, or a loop curve other than the axis line has no side entry. The side tokens of consecutive keys name curves that meet at a common end in some loops and curves that do not meet in others. The faces of a partial turn can carry the cap tokens `1` and `2` beside the side tokens. DR-883 gives the corresponding questions for the `Extrude`.

**Need.** A one-sided full-turn new-body `Revolve` of a one-region profile of lines and arcs, saved in a stream with serializer magic `1234`, once with a profile line as the axis and once with a construction line beside the profile as the axis: the side entries and the side tokens of each, compared with the ring of "**Side-face walk.**". The same `Revolve` saved again after its profile is selected again following a sketch edit, with its table compared.

### DR-1041. Prologue forms of the Revolve axis curve identity, carrier links, and side entry

**Question.** What selects the 49-byte form of a `Revolve` axis curve identity over the 45-byte form, the 37-byte and the 157-byte forms of a carrier link over the 33-byte form, and the 33-byte form of a `Revolve` side entry over the 37-byte form?

**Known.** `f3d.md` §3.1 "**Axis curve identity.**" gives the two forms of record `A + 3`: after the indexed header, ten zero bytes, or nine zero bytes, the byte `1`, and u32 `0`; then eight zero bytes and the two u64 identities. In the 49-byte form, the byte `1` and u32 `0` stand where the 157-byte carrier link stores its property-block presence byte and its property count. Record `C + 2` of the axis tracking carrier stores the same identities in the 45-byte form, also when record `A + 3` has the 49-byte form. "**Axis tracking carrier.**" gives the three forms of a carrier link of type `CB4F4CC2-9D6F-48BA-9B1F-20C1992C9C9C`: 33 bytes, with ten zero bytes before the reference to the next record; 37 bytes, with nine zero bytes, the byte `1`, and u32 `0` before it; and the 157-byte record `C + 1` with a property block. In a stream with serializer magic `1234`, record `C + 1` of an axis tracking carrier is a 33-byte, 37-byte, or 157-byte link, and records `C + 3` and `C + 5` are 33-byte links or 37-byte links; 37-byte records `C + 3` and `C + 5` occur with a 157-byte record `C + 1`. "**Revolve tracked results.**" gives the 37-byte side entry, whose reference follows nine zero bytes, the byte `1`, and u32 `0`, and the 33-byte side entry, whose reference follows ten zero bytes. One tracked-results table can hold side entries of both forms.

**Need.** `Revolve` features with a sketch-line axis saved in a stream with serializer magic `1234`, before and after an edit of the axis selection and of the profile, with the form of each record compared.

### DR-1042. The 76-byte item tail of a Revolve and the Assemble tail slot

**Question.** What selects the 76-byte item tail of a `Revolve` over the 77-byte item tail in a plain-reference stream, what selects the omitted slot of a version-3 `Assemble` tail, and what selects the null slot of a version-5 `Assemble` tail?

**Known.** `f3d.md` §3.1 "**Revolve item tail.**" gives the forms. The 76-byte tail stores the family ordinal at tail offset 0, the custom-label count at 8, the state bytes at 16, the tracked-results table at 19, the preceding history-state identity at 30, the evaluation epoch at 34, the evaluation duration at 38, the second evaluation epoch at 46, the item-tail companion at 50, the no-result flag at 61, the rolled-back flag at 62, the record-timestamp table at 63, and two zero bytes at 74. A plain-reference stream stores the 76-byte tail for its `Sketch`, `Extrude`, and `Revolve` items when its MetaStream header stores a serializer magic from `134223405` to `134223991`, and the 77-byte or the 87-byte tail when it stores serializer magic `134224396` or a larger value.

The version-3 `Assemble` scope (`f3d.md` §3.1, version-3 `Assemble` tail) has the same three forms of the slot after its first tail reference: the null slot (`S = 1`, 109-byte short closing tail), the omitted slot (`S = 0`, 108 bytes), and a reference to a record of type `074F9459-89C2-4B7D-8AB4-DCE67AE944FE`, type version `1` (119 bytes). The omitted slot occurs with plain and with typed references. The extended version-3 tail occurs with a positive additional-owner count `K` and with `K = 0`.

The version-5 `Assemble` tail stores a reference or a null slot after its first tail reference. The null slot is one zero byte, so its scope is ten bytes shorter than the span formula of `f3d.md` "Assembly operands" states. It occurs with the flag bytes `00 00` and with `01 01`. The decoder keeps a version-5 scope with a null slot native.

**Need.** One design of a `Sketch`, an `Extrude`, and a `Revolve`, saved by builds that write the serializer magic values between `134223991` and `134224396`: the item tail of each scope compared. For `Assemble`: one design with a rigid joint between two components, saved by builds on each side of the serializer magic `134224396`, with the slot form of each version-3 `Assemble` scope and the stream's serializer magic compared. For version 5: one design whose `Assemble` scope stores a null slot and one that stores a reference, with the serializer magic and the target of the reference compared.

### DR-1043. Scope frame of a one-sided Revolve with serializer magic 1234

**Question.** What is the scope frame of a one-sided version-2 sketch-driven `Revolve` in a stream with serializer magic `1234`?

**Known.** `f3d.md` §3.1 "**Revolve scope frame.**" gives the one-sided version-2 frame of a plain-reference stream ([`sketch_revolve_scope_frame`](../layouts/f3d.md#sketch_revolve_scope_frame)), which the 77-byte item tail follows. In a stream with serializer magic `1234`, a two-sided version-2 `Revolve` scope stores the fields of that frame with these differences: the byte `0` at offset 35; the Two Sides flag `1` at offset 37; a marked reference to the `AgainstAngle` owner in the opposite-angle slot at offset 38, so that each later field stands ten bytes later; the zero u32 at offset 99; the ordered-reference count `7` at offset 205, with the ordered references in ascending record index; and the 78-byte item tail.

**Need.** A one-sided full-turn new-body `Revolve` of a Sketch profile about a line of the same Sketch, saved in a stream with serializer magic `1234`: its scope frame compared field by field with `sketch_revolve_scope_frame`.

### DR-1044. Body-presentation owner and Body owner of a Revolve result body

**Question.** What is the layout of the body-presentation owner of a sketch-driven `Revolve`'s result body, which form of the `Body` owner does that result body store, and what selects it?

**Known.** `f3d.md` §3.1 "**Revolve result body.**" gives the browser-node member and the body-presentation owner, which references one `Body` owner of type `CD57BC48-50EC-47DC-975A-FB6DEA72F4DA`, type version `4`, twice. That `Body` owner has no paired header. After the indexed header it stores nine zero bytes, the byte `1`, and u32 `0`, and it references the snapshot body-map companion (type `E55D0457-898F-4A8E-B1A5-C85BDBA8794F`), the body map (type `74CA4562-59F8-4C97-8AD1-F8297C21F9AA`), a record of type `372234A0-2A6C-4122-8047-E74DBA04F326`, and the component aggregate. Its length is 89, 107, 151, or 1163 bytes in a plain-reference stream and 415 bytes in a stream with serializer magic `1234`; the 107-, 151-, 1163- and 415-byte forms also reference body-presentation owners. "Records of a sketch-driven Extrude" gives the 103-byte form of the `Body` owner of an `Extrude`. The body-presentation owner of type version `18` stores, after the indexed header, ten zero bytes, or nine zero bytes, the byte `1`, and u32 `0`, and then u32 `2`. The body-presentation owner of type version `19` starts with the prefix `sketch_extrude_body_presentation_owner_prefix` and the LP-UTF16 name `0_` followed by its own decimal record index.

**Need.** A design of one Sketch and one one-sided new-body `Revolve`, saved in a stream with serializer magic `1234`: the `Body` owner of its result body compared with the 103-byte form.

### DR-4387. Body group whose first value is not the length of its Design id

**Question.** Does a body group of a generic-tag attribute link the Design entity of its Design id when its first value is not the length of the Design id text?

**Known.** `f3d.md` §3.1 "After the `generic_tag_attrib_def` family name" gives the fields of a body group. A writer that stores the constant `3` as the first value makes such a group for each Design id of another length than three digits.

**Need.** A Fusion save with a body group whose first value is not the length of its Design id.

**Conflict.** None.

**Note.** The group is read as a link and reports `geometry.body-link-length-assumed`.

### DR-4387A. First value of a face or edge group in a form-three clause

**Question.** Which field of a face or edge tag group does a form-three clause of a `Combine` body recipe compare with the recipe selector?

**Known.** `f3d.md` §3.1 "A form-three body-recipe reference" compares the recipe selector with the first value of the group. That value is the length of the token text. The Design reference of the clause names the feature that made the face.

**Need.** `Combine` saves with form-three clauses whose recipe selector differs from the token length of the faces of the selected body.

**Conflict.** The recipe selector of a face or edge recipe is not compared with the first value of a tag group (`f3d.md` §3.1 "A face or edge recipe reference").

**Note.** The comparison can leave a clause without a candidate face.

### DR-4206. Body operand whose design link and face clauses name two bodies

**Question.** Which body does a body-recipe member select when its design link names one body of the preceding state and its persistent-face clauses agree on another one?

**Known.** `f3d.md` §3.1 "The ordered persistent-face clauses of a body-recipe member identify its body" gives both identities and their order. A body browser node of the member names the linked body when the recipe stores the Design id of the last clause. When the recipe stores the id of an earlier clause, the browser node names the linked body in some members and the body of the clauses in others.

**Need.** A design with two bodies and a feature that selects one of them, saved before and after an earlier feature changes its operation from Join to New Body.

**Conflict.** None.

**Note.** A selection between two different bodies, with no browser node that names the selected one, reports `feature.body-design-link-assumed`.

### DR-1045. Clauses and body recipe of a body that other features changed

**Question.** When the clause identities of the whole-body member of a join or cut name scopes of families other than `Extrude`, which clauses, forms, and recipe entries does the member store, and what do the further items of its body recipe hold?

**Known.** `f3d.md` §3.1 "**Whole-body member.**" and "**Body recipe.**" give the whole-body member and the body recipe, and "**A body that `Extrude` items made.**" gives the clauses and entries of a body that only `Extrude` items made. The clause forms include `2`, `3`, `4`, `8`, `9`, `32`, `33`, `64`, `65`, `128`, and `129`, and a whole-body member that a `Split` owns can store one clause of form `7` that names a new-body `Extrude` scope. By form, a clause identity can name a scope of these families: `2` a `Loft`, `Mirror`, or `SurfaceOffset` scope; `3` a `Base Feature` scope; `4` an `Extrude` or `Sweep` scope; `8` and `9` a cut `Extrude` or a `Combine` scope; `32` a new-body `Extrude`, `Pipe`, `SurfaceStitch`, or `Thicken` scope; `33` an `Extrude` scope; `64` and `65` a `Split` scope; `128` a `Mirror` scope; `129` a `Mirror` or `Loft` scope. A clause identity of form `4`, `33`, or `65` can name no scope of the persistent-id table. The entries of the recipe can name an identity that no clause of the member stores, and they can differ from the body groups of each body of the preceding state. A recipe whose member stores one clause of form `3` can store the further-item count `1` and one 24-byte item (u32 `1`, u64 `0`, u32 `1`, a u32 persistent identity of the Design stream, u32 `0`), then u32 `16`, the family name, and eight zero bytes.

**Need.** A body made by a new-body `Extrude`, then split by a `Split`, mirrored by a `Mirror`, or combined by a `Combine`, then selected by a join `Extrude`: the clauses and the recipe entries of the join's whole-body member compared with the body groups of the selected body in the preceding state.

**Note.** Where the stream stores no record `N+4`, the decoder reads a whole-body member whose recipe has further items only when one entry of the recipe has the bytes of an indexed header.

### DR-1046. Body entries of a cut, and of a join with several bodies

**Question.** Which cuts store body entries, and what do the body entries and their body recipes hold for a cut and for a join whose body-operand group has several members or whose tracked-results table holds several body entries?

**Known.** `f3d.md` §3.1 "**Tracked results of a join or cut.**" gives the body entry of a join and the two forms of the table of a cut. The table of a cut whose result-body list is empty can hold one body entry in the form of the body entry of a join. The table of a cut whose result-body list names browser-node members can hold several body entries whose run counts are greater than `1`, some of them with a reference in the slot at offset 21. The table of a join can hold several body entries, each in the form of the body entry of a join.

**Need.** A cut that splits one body into two bodies, a cut that removes material from one body and leaves one body, and a join of two bodies: their tracked-results tables, body entries, and body recipes compared.

### DR-1047. Groups of the faces that a join or cut inserts

**Question.** Which groups does a face carry when the transition of a join or cut inserts its `generic_tag_attrib_def` attribute?

**Known.** `f3d.md` §3.1 "**Faces that a join or cut changes.**" gives the faces whose attribute the transition updates. An attribute that the transition inserts holds face groups. Each group names identities of the item only, or identities of earlier items only, and a group names one or more identities.

**Need.** A cut through one face of a box `Extrude`, and a join whose start cap lies on a face of the box: the groups of each face in the preceding state and in the current state compared, with each inserted face paired with the faces that the transition deletes.

### DR-1048. Dependency entries of a join or cut after other items, and selection identities

**Question.** When items that store a current identity stand between the creating `Extrude` and a join or cut, which records do the scope (flag `0x400`) and the whole-body member read, and with which flags? How are the local identities of the persistent selection identities numbered across the items of a timeline?

**Known.** `f3d.md` §3.1 "**Owner collection, `B65B5682` record, and dependency table.**" gives the input entries of a join or cut with no such item between. The scope reads records of earlier timeline items with flag `0x400`, and each of them is a record that the whole-body member or the profile selection reads. The whole-body member reads records with the flags `1`, `2`, and `0x10`, and a record that it reads with flag `2` belongs to an earlier timeline item. The start record and the profile selection of one item each name a persistent selection identity (type `C46D3EEB-40E1-43FA-83DC-9CB204335417`) with a u64 local identity at offset 21; the two local identities of one item differ by one or by more than one.

**Need.** A new-body `Extrude`, a `Fillet` of one of its edges, and then a cut `Extrude` of the body: the dependency entries of the cut scope and of its whole-body member, and the local identities of the selection identities of both `Extrude` items, compared with the same design without the `Fillet`.

### DR-1050. Record-timestamp tables of the body-operand group and the whole-body member

**Question.** Which records do record `G + 1` of the body-operand group and record `M + 1` of a whole-body member list, which record does each name as its owner, and in which form does record `M + 1` store them?

**Known.** `f3d.md` §3.1 "**Body-operand group.**" gives record `G + 1` as the record-timestamp table of the group, and "**Whole-body member.**" gives record `M + 1`, which the member references as its record-timestamp table, as a record of type `6CCF41D5-40BE-48ED-A834-18F3EAED6C57`. `f3d.md` §3.1 gives the record-timestamp table: the prefix with `01 01` and a u32 entry count, entries of `01 + u32 record_index + six zero bytes + u64 timestamp`, an owner entry in the same form, and eight zero bytes. DR-916 gives the records that the tables of the records of a new-body `Extrude` list in a design of `Sketch` items and one `Extrude`.

**Need.** A Sketch, a new-body `Extrude`, and a join `Extrude` of its body, saved, then a second join `Extrude` of the same body added and saved: the entries and the owner entry of records `G + 1` and `M + 1` of each join compared with the records of the scopes that the clauses of its whole-body member name.

### DR-1052. GUID and tokens of the body entry of a join

**Question.** Which GUID does the body entry of a join store, and which side keys of the join's tracked-results table do its tokens list?

**Known.** `f3d.md` §3.1 "**Tracked results of a join or cut.**" gives the body entry of a join: the LP-UTF16 GUID of 36 code units at offset 22, u32 `0` at offset 98, the run count `1` at offset 102, the tokens, and the u64 first persistent identity of the join scope. The GUID of the body entry of a new-body `Extrude` is the browser-node GUID of its result body (DR-881), and its tokens are the side tokens `3` to `k + 2` ("**Tracked-results table.**"). In the fixed frame of a join, the result-body node count is `0` ("**Join or cut scope frame.**").

**Need.** A Sketch, a new-body `Extrude` of a box, and a join `Extrude` whose profile lies on a face of the box, saved once with every side face of the join outside the box and once with some of its side faces inside the box: the GUID of the join's body entry compared with the GUIDs of the browser nodes and of the body entry of the creating `Extrude`, and the tokens compared with the keys of the side entries of the join's table.

### DR-1070. The history of an item state that several histories store

**Question.** Where several `.smbh` histories of a document store a state whose identity is the current history-state identity of a timeline item, and the item's parameter scope stores no body-map entity suffix, whole-body recipe, or edge-selection recipe that selects one of them, or selects one that the parameter scope of another item selects for the same identity, and the persistent identities of the scope select none (`f3d.md` "**Persistent-id table.**"), which history holds the state after the item?

**Known.** `f3d.md` §3.1 "**States of a document.**" gives the state after a timeline item: the stored state with the item's current identity, in the one history that stores it, or in the history that the item's parameter scope selects. Each history numbers its states on a counter of its own, and two histories of one document store states with equal identities. The current identities of the items that commit a state can decrease from one item to a later one when the later item lies in another history: a timeline stores the current identities `3` and `4` for two items and `3` for a later item, in a document whose two histories store the states `2`, `3`, `4` and `2`, `3`.

**Need.** A design with two components, each with a Sketch and a new-body `Extrude`, and a `Move` of the body of the second component whose parameter scope stores no body-map entity suffix, saved once. For the `Move` item, its current identity compared with the `delta_state` chain of each history, and the history whose state changes the moved body. A design with one component whose body a `Base Feature` makes, copied and pasted as two new components, saved once. For each pasted `Base Feature` item, its current and preceding identities, the history whose `delta_state` chain inserts the body of its component, and the history that its body-map entity suffix selects.

**Note.** A compatible history reaches the item's current identity or a higher identity in the walk. Its state before the item is at or above the state of the nearest earlier item bound to that history, when there is one. The decoder prefers a unique compatible history at the item's current identity. Without an exact match, it takes a unique compatible history across a forward gap. Either assignment charges `history.state-inferred`. Without a unique compatible history, an item whose selection does not hold keeps that selection where the selected history is compatible at the item's current identity, or across a forward gap where no compatible history stands at that identity, and charges `history.state-inferred`. Otherwise the decoder takes the item to commit no state and charges `history.state-unread` for its missing evaluation before the current position.

### DR-1071. History states that no timeline item stores

**Question.** A `.smbh` history can store states whose identities are above the current history-state identity of the last timeline item that commits a state to it, and states whose identities lie above the current identity of an item and up to the preceding identity of the next later item of that history. Which timeline position, if any, holds each such state, and does the current geometry of the blob equal the last of them or the state of the last item? Where the state of a history before its first item holds a body, which timeline item makes that body?

**Known.** `f3d.md` §3.1 "**States of a document.**" gives the state after a timeline item: the stored state whose identity is the item's current history-state identity, and the tiling of a history's chain by the states of its items. The `delta_state` chain of a history numbers its states on a counter of its own. Its head is the state with the largest identity, or the state of identity `0` that the links put after that state. A history stores the states `2` to `7`, and its last item stores the current identity `6`. An item stores the current identity `4`, and the next later item of its history stores the preceding identity `9`. The linked-scope table (`f3d.md` "**Linked-scope table.**") joins to a timeline item the other scopes of the item. The states of the scopes of another kind than the item are states of the item, and each scope of the kind of the item is a feature with a state of its own. The component that a component-mirror item creates can own later scopes that no timeline item names and that commit further states to its history. Each state after the root state has one bulletin board (DR-1054). The current geometry of the blob holds the records that its head state holds.

**Need.** A Sketch and a new-body `Extrude`, then a `Fillet` of one edge, saved once with the timeline marker at the end and once after a `Move` of the body that stores no history-state identity: for each save, the identity of the head compared with the current identity of the last item, the bulletin boards of the states above that identity, and the records of each such state compared with the current geometry. A design in which the state before the first item of a history holds a model body, with the bodies of the design at each earlier position of the timeline marker.

**Note.** The decoder takes each history that no item selects at its head in every state. Where the history of a component that a PCB or component-mirror item creates is not known, does not read, or stores no state without a body before the state of the item, or where a scope of that component that can make a body stores no history-state identity, the item takes no state of that component, and the decoder charges `history.state-unread` for the item. The same holds for each state of a component that lies in a history stopped by a contradiction of the stored states, or in a history that shares a body with a stopped one, directly or through others. The history of such a component follows the other items that store its states, and it stays at its head in every state, also before the item, where there are none. The decoder charges that loss also where a scope that can belong to such an item changes a history, or can make a body and stores no history-state identity, and the record that names its item does not read. Where the linked-scope table links a scope of such a component to another item, and the state of that scope is not placed or that item is suppressed, the decoder gives the state to no item and charges that loss for the linking item. The decoder charges `history.derived-base-history-assumed` where several histories store the state pair of a `Derived Base Feature` scope, the persistent identities of the scope select none of them, and the Design body map does not name the BREP blob of one of them for each saved result body, and where one history stores the pair and the body map names another blob for one of these bodies. Where these states would leave out a state that the scope tails of the items of a document give, or leave too little of the resource limits for the rest of the decode, or where four readings do not settle which of them the decoder leaves out, the decoder gives none of the PCB and component-mirror items of that document the states of its components, and charges the same loss for each. The states before such an item take the current occurrences, and the decoder charges `history.state-poses-assumed`. The evaluation of an item with the states of several components names no native state, because an evaluation names one. Where exactly one timeline item after the last item of the history stores no scope tail, the decoder takes that item to store the head state, or the state before a head of identity `0`, with the state of the last item before it, and charges `history.state-inferred`. The decoder does the same for the one item with no scope tail between two items of a history whose stored states do not meet. The decoder counts the `Remove` of a component and the context of a derive as items with no scope tail there. Where several items with no scope tail lie in one gap, none of them takes its state, and the decoder charges `history.state-unread` for each `Remove` and derive context among them. A `Remove`, or a derive context that links no scope, that lies in no gap holds the state of each history, and the decoder charges `history.state-held`. The decoder queues the one `RemoveBody` item whose scope tail stores no state id only into its deleted-body history (`tailless[entry.deleted_in]`). Stateless assembly items emit `history.state-held` or `history.state-poses-assumed` and remain counted in `open_after`. Where no later item that stores no state, no scope tail, or an unplaced state follows the last item of the history, and the head of the history equals the current geometry, the decoder takes the head to be the state after that item and charges no loss. The decoder also charges no loss where the states after the last item change no geometry. Elsewhere the decoder takes the current state to hold the change of the states after the last item, states the item's evaluation from the state with its current identity, and charges `history.state-tail-assumed`. Between two items of a history whose stored states do not meet, where no single item with no scope tail lies between them, it states the evaluations of the two items from their own states, takes the state before the later item as the state of that history after each item between them, and charges `history.state-inferred`. Where the evaluations before the first item of a history hold a body of that history, the decoder charges `history.state-inferred` for each evaluation that holds one if the state after the nearest earlier item that changes a state is read. If it is unread, the evaluations before the unread item can hold a body that the unread item makes, and the decoder charges `history.state-unread`, which names the history.

### DR-1054. Bulletin board of a state that changes an earlier body

**Question.** Which entity slots does the bulletin board of a history state keep as updates, and which does it delete and insert, when the item of the state changes a body of the state before it?

**Known.** `f3d.md` §3.1 "**History chain.**" gives the `delta_state` chain of the `.smbh` history: one bulletin board for each state after the root state, with owner reference equal to the node index of the state and number `2`. The board of a state whose item makes a new body holds only insertions. The board of a state whose item changes a body of the state before it, such as a join or cut `Extrude`, a fillet, a chamfer or a pattern, holds insertions, deletions and updates (`asm.md` §3.2). The rule that selects, for each record of the changed body, an update of its slot or a deletion of its slot with an insertion of a new slot is open.

**Need.** A Sketch, a new-body `Extrude` of a box, and a join `Extrude` whose profile lies on a face of the box, saved once; the same design with a cut `Extrude` in place of the join, saved once. For each save, the board of the last state compared slot by slot with the records of the box in the state before it: which faces, loops, coedges, edges, vertices, points and carriers keep their slots, and which the board deletes.

### DR-884. Sketch placement without a tracked identity

**Question.** What does a sketch placement path name when it references no tracked entity identity?

**Known.** `f3d.md` §3.1 "**Sketch placement.**" and "**Placement path.**" give the path of a sketch on an origin plane or a construction plane, of type `5A1BF548-241F-46FD-9FB5-E4B05126EB9D`. A placement can also reference a path of type `5662F619-2281-4AD9-93DC-1FCFDA1062E7`.

**Need.** The placement of a sketch on a body face.

### DR-886. Item-tail companion word

**Question.** What does the u32 at offset 29 of the item-tail companion (type `5FBE538E-139B-46D4-BCAF-CC796D1E1F78`) encode?

**Known.** `f3d.md` §3.1 "**Item-tail companion.**" gives the record. The word is `0`, `2`, or `3`. A `Sketch` or `Extrude` item with `s0` and `s1` equal to `0` can store `0` or `2`. Most `Sketch` items store `0`. The placement and the placement path of a `Sketch` item each reference an item-tail companion too. A `Base Feature` item stores `0`. In a design whose timeline lists `Sketch` items and one `Extrude`, the start record, profile group, and profile selection of the `Extrude` each reference their own companion, which stores `0`.

**Need.** A writer must choose the word for each item it writes.

### DR-887. Face tokens of later Base Feature bodies

**Question.** At which token does the face-token run of the second and each later result body of a `Base Feature` start?

**Known.** `f3d.md` §3.1 "**Names in the B-rep of a Base Feature.**" gives the face tokens in each body and the start of the first body. In a design whose timeline holds only one `Base Feature` item and which has several result bodies, the first face token of a later body is the first face token of the body before it, plus that body's face count and edge count, plus `1`. Where a design's bodies carry a `Base Feature` identity but its timeline holds other items, the gap between one body's run and the next is mostly `0`, sometimes `1`, and sometimes neither, so no rule is established. Body ordinals and first face tokens increase in the order of the bodies in the B-rep stream. Some designs also tag edges and vertices of a result body.

**Need.** A writer of several result bodies must number the faces of each body. The edge and vertex tags of the earlier bodies against the start of the next run would settle it.

### DR-901. Sketch item bytes outside the stated rules

**Question.** What do the varying flags, words, names, and record forms of the records of a `Sketch` item encode, how does Fusion assign dimension suffixes, relation ordinals, and point and curve identities, and what does a persistent-id table store for `Sketch` items followed by a `Base Feature`?

**Known.** `f3d.md` §3.1 "**Sketch container.**" and the paragraphs around it give the records of a `Sketch` item with their fixed bytes. These fields vary across sketches whose other fields agree: the scope's property-block presence byte `P` and flag `F`; the container's u32 after its dimension-frame run (`0` or `1`) and its sketch word (`6` or `7` in the `EntityGenesis` form); the container's u8 after its sketch word; the point flag bytes 1, 4, and 6 and the point state byte; the curve flag `A`; the `EntityGenesis` value of a relation (absent, `0`, `2`, `4`, `32`, `128`, or `1024`), of a point (`0`, `2`, `8`, `258`, `4096`, or `4098`), and of a line or circular curve (`0`, `2`, `4`, `8`, `128`, `130`, `256`, `258`, `512`, or `4096`); the point selector (`0`, `1`, `2`, or `4`); the three bytes of the placement tracking flag; and the dimension owner's u64 parameter number, which equals the `n` of the parameter name `d<n>` in most owners. Most `Sketch` scopes store the family name `Sketch`, and other scopes store a localized family name. Most container entity names are `0_` followed by the decimal record index of the container, and other names start with `1_`. Most placement tracking flags store `01 01 00`. Most points store no four zero bytes before the sketch container reference. Most circular curves store the normal `(0, 0, 1)`, and another circular curve stores another normal. The base members and the second count of a line take 42 bytes in the common form; 11 more bytes hold one reference of the first list, and in another form four zero bytes follow the second count (DR-463). The settled `EntityGenesis` origin bits (`0x2`, `0x4`, `0x8`, `0x80`, `0x100`, `0x200`) are recorded in `f3d.md` §3.1. The first run of a container also lists relations of types other than `60403D47-0C49-49B0-BDE8-1679608164A2` and `24DB790E-3DCD-4336-AFA3-6F119EF2239B`. Curve flag `A` mostly equals flag byte 4 of the curve's end points. Most origin points store the flags `00 00 00 01 01 01 00 00` and state `0`; other origin points store other flags or another state, and some of them keep state `0` and clear flag byte 4. A dimension's four records are either frame, parameter, owner, companion or frame, owner, parameter, companion, and one sketch can use both arrangements. Their record indices are mostly consecutive. In most sketches the source-kind suffix of the `j`-th dimension of one kind in prefix order is `j + 1`, so the first linear dimension is `Linear Dimension-2`; other sketches store other suffixes. A member's relation ordinal is mostly the number of relations and dimension frames with a smaller record index that name the member; other ordinals are larger, and an ordinal can be smaller. In most sketch collections, the `pt_tag` of the points and the `crv_primary_id` of the curves are distinct, start at `100`, and give the origin point of the first sketch identity `100`. In most sketch collections, `crv_tag_id_idx` is one more than the largest identity of the sketches it lists, and in the others it is larger. A design whose timeline holds only `Sketch` items lists its `Sketch` identities in the pairs and none in the forward run; a design with one `Base Feature` lists it in both.

**Need.** A writer must choose each of these bytes, suffixes, ordinals, and identities, and must write the persistent-id table of `Sketch` items before a `Base Feature`. The flags against the sketch's solved state and the constraints that hold each entity, the owner's parameter number against the creation order of the design's parameters, the suffixes, ordinals, and identities against the deleted dimensions, relations, points, and curves of the sketch, and a design whose timeline holds `Sketch` items and a `Base Feature` would settle them. The fixed state that Fusion reports for a line or circular curve with the fixed byte `1` and a display colour other than `(0.0, 0.4, 0.0)` would settle that form.

**Note.** The decoder reads the fixed byte of every sketch curve. When the byte is `1` in a line that stores a unit auxiliary normal and projects to a planar sketch entity, the decoder reads the line as a fixed line and states a Fixed relation of that entity. When the byte is `1` in a circular curve that projects to a planar sketch entity, the decoder reads the curve as a fixed curve and states a Fixed relation of that entity. When the display colour of such a line or circular curve is not that of a fixed curve, the decoder also emits `sketch.fixed-line-assumed` or `sketch.fixed-arc-assumed`. When the byte is `1` in another curve, in a line that stores no unit auxiliary normal, or in a line or circular curve that projects to no planar sketch entity, the decoder emits `sketch.fixed-line-unprojected` and states no Fixed relation.

### DR-910. Cross-segment references in the records of a Sketch item

**Question.** Which reference fields of the records of a `Sketch` item can name a record of another segment, which segment does each such reference name, and when does Fusion write the fifteen-byte form?

**Known.** `f3d.md` §3.1 "This subsection gives the records of one `Sketch` timeline item" gives the record sizes and offsets of a record whose references are all same-segment references or null references, and a fifteen-byte reference moves every later offset of its record by four bytes. Scopes, placements, placement paths, sketch containers, points, relations, dimension frames, and dimension owners of `Sketch` items store fifteen-byte references.

**Need.** A writer must choose the form of each reference it writes. The field that holds each fifteen-byte reference, and the segment it names against the segments of the design, would settle it.

### DR-917. Variable fields of a sketch dimension frame

**Question.** What selects the relation ordinal of a dimension frame's null locus, the fourth point of a linear measurement, the origin and the axis signs of the text frame, the byte before the text frame, the style values of a frame with style byte `0`, the two f64 values of the linear kind block, the flag byte of a diameter measurement, the second quadrant word of an angular measurement, the order of the two point positions of each line of an angular measurement, the number of decimals and the unit of a driven dimension's text, and the family discriminator of a dimension's parameter? Which boundary combination does a linear dimension between two circular curves measure, which end of the measured semi-axis does the second anchor `A2` of an ellipse-radius frame store, which positions do its dimension-line ends and its fourth point store, and which dimension does the kind mask `0x800000000` name?

**Known.** `f3d.md` §3.1 "**Sketch dimensions.**" gives the frame grammar. In most sketches, the null-locus ordinal of the `j`-th frame of the container's dimension-frame run, from `0`, is `c + j` with one constant `c` for the sketch. `c` is `3` in most sketches and another value in others, and `c` can increase between two frames of one sketch. The fourth point of a linear measurement is the first anchor `A1`, the text-frame origin, or another point. The text-frame origin is `(0, 0, 0)`, the fourth point of a linear measurement, the centre of a radial or diameter measurement, a point position of an angular measurement, the common centre of the two circular curves of a linear measurement, or another point. The byte before the text frame is `1`, and `0` in some offset and radial frames. The style values of a frame with style byte `0` are `(0, 0, 0, 1)` in most frames and other values in others. The two f64 values of the linear kind block are `(0, 1)` in most frames, and `(1, 0)`, `(1, 1)`, `(0, 0)`, or `(0, -1)` in others. The flag byte of a diameter measurement is `0` in most frames, and `1` or another byte value in others. The second quadrant word equals the first in most angular frames, and the first word selects the angle. Most angular frames store each line's end point before its start point, and some store the start point first. The text of a driven dimension has 2, 3, 6, or 7 decimals, and its unit name is `mm` or `deg`, the unit of its parameter's literal. The parameter of a sketch dimension is in the discriminated form with an owner reference; its family discriminator is `6`, `0`, `4`, `5`, or `3`, one value in most Design segments. A linear dimension between two circular curves with centre distance `d` and radii `r1` and `r2` measures `d + r1 - r2` or `d - r1 + r2`. The mask `0x800000000` occurs in linear frames that measure one elliptical curve of type `FF23079A-D99C-47AB-940E-2F4E18F022AB`. An ellipse-radius frame stores the 129-byte linear measurement with one measured member. Its first anchor is the centre of the ellipse and its second anchor is an end of the measured semi-axis; which end that is, the dimension-line ends, and the fourth point have no settled reading. In some linear frames between two lines, `A1` lies on the second measured line and `A2` on the first. In segments whose type table registers a single `AssetSettings` record not typed as sketch geometry, the null locus of each dimension frame stores that record's index; the reader takes that index as the null locus (`f3d.md` §3.1).

**Need.** A writer must choose each of these values. The null-locus ordinals against the deleted frames and relations of the sketch, the text-frame fields and the fourth point against the text placement of the dimension and the normal of the sketch, and the style, flag, and kind-block values and the decimals and unit of a driven text against the display settings of the dimension and the document would settle them. For the ellipse-radius frame: major and minor radius dimensions of a rotated ellipse with its centre away from the sketch origin, each with a known text position.

### DR-1257. One-operand offset annotation frame

**Question.** Is a `Linear Dimension*` annotation frame with one non-null curve operand and no null locus the single-source offset form?

**Known.** `f3d.md` §3.1 "An annotated `Linear Dimension*` offset frame" gives the single-source form: one null locus and one source curve. Another annotated dimension frame stores `operand_count` `1`: one curve entry of role `1`, `2`, or `6`, no null locus, and a one-entry return run that names that curve. The curve stores a null secondary persistent identity. The same Sketch holds a line parallel to that curve or an arc concentric with it, and the magnitude of its signed offset equals the converted parameter. Two such frames on one curve can store parameters of opposite sign, one for each side. No parameter of this form equals the length, chord, or radius of its curve. The parameter of such a frame can also govern a native offset locus group.

**Need.** A document that stores the one-operand form, with the API type and curves of the dimension that governs each frame's parameter. Then a save of that document after an edit of each offset, with the new frame of each offset compared with the old frame.

**Conflict.** None.

**Note.** The decoder reads the one-operand form of a `Linear Dimension*` parameter as the single-source form under the checks of that form: a source curve with a null secondary identity, and a unique same-Sketch result with a non-null secondary identity whose nonzero offset agrees with the converted parameter magnitude within `max(T, 1e-9 * (1 + max(|s|, |m|)))`. The parameter factor is `1` for a positive stored value or `-1` for a negative stored value. It also requires an operand role of `1`, `2`, or `6`, a parameter that equals no length, chord, or radius of the source and whose locus groups do not project as an offset, and a projection for each candidate result. A frame with the linear-diameter kind mask is not read in this form. Each offset read in this form charges `sketch.offset-one-operand-assumed`. A frame that fails a check keeps its native dimension.

### DR-1259. `refType` `13` WorkPlane on another path

**Question.** Where does a `refType` `13` `WorkPlane` lie when its path is neither one line edge nor one sketch arc, and from which point of a closed edge does `PathDistance` measure?

**Known.** `f3d.md` §3.1 "A `WorkPlane` whose placement has `refType` `13`" gives the stored form and the plane on one line edge. The plane passes through the point at the `PathDistance` fraction of the length from the start of the edge, and its normal points along the edge direction. `PathDistance` is a dimensionless parameter in that form. On one closed circle edge with `PathDistance` `0.25`, the edge runs counterclockwise about the circle axis and its one vertex is at angle π from the circle reference direction. The stored plane passes through the circle point at angle π/2, and its normal is the edge tangent there, along the edge direction. That point is at fraction `0.25` of the circle from its reference direction and at fraction `0.75` along the edge from its vertex.

**Need.** Controlled saves of a `refType` `13` plane on circle edges whose vertex and reference direction differ by other angles, on a circular arc edge, on a B-spline edge, on a chain of two or more edges, on a sketch spline, and with a physical distance in place of a fraction. Each save needs the API origin and normal of the plane, to compare with the stored frame.

**Conflict.** None.

**Note.** The decoder states a `refType` `13` plane under the checks of the stored form, with an evaluated `PathDistance` value from 0 to 1, as `Whole` `AtParameter` on its path at the `PathDistance` `Ratio` and `Whole` `Perpendicular` to the path. That reading measures from the start of the path, which the closed circle edge of Known contradicts. The decoder does not resolve the path and charges `work-plane.input-roles-unchecked` for every path.

### DR-918. Varying bytes of the serializer-trigger, Scene and settings records of a Base Feature design

**Question.** Which bytes of roster records 185 (`49B2AA69`, configuration-table serializer trigger) and 186 (`3185B924`, configuration-rule serializer trigger), and of the roster's Scene and settings records, differ between one-body `Base Feature` designs, and what selects each value?

**Known.** `f3d.md` §3.1 "**Record roster.**" gives the type, version and length of each of these records. Apart from record indices, class tags, GUIDs and names, they differ between one-body designs at offsets not yet located.

**Need.** The offsets at which they differ and what each value holds, so that a writer states them instead of taking the bytes of one design.

### DR-912. Count before the parameter-collection companion

**Question.** What does the u32 `c` at offset 30 of the parameter collection (type `B0556F58-EE09-46A7-B18F-E296F48E5B13`, type version `4`) count, and what is the layout of a collection that stores nonzero bytes in the run that the layout gives as zero?

**Known.** `f3d.md` §3.1 "**Component records.**" gives the layout. `c` is at least the parameter count `n` and often equal to it. A version-4 collection can store nonzero bytes in the zero run after its indexed header; such a collection is longer than `61 + 11n` bytes.

**Need.** A writer stores `c = n` and the zero run. Collections with `c > n` against their deleted or unused parameters would settle the meaning, and the parameters of a collection with a nonzero run against its bytes would settle its layout.

### DR-899. Appearance entries of a body-reference record

**Question.** What do the appearance entries of a body-reference record (type `D3937028-C20C-4E65-B010-94AD418A5C20`, type version `19`) select, and what is the layout of an entry?

**Known.** `f3d.md` §3.1 "**Body-reference records.**" gives the record with entry count `k = 0`. A design and a parameter body-reference record of one body store `k = 2`. Each of their entries is 294 bytes and is the legacy per-face appearance assignment entry of `f3d.md` (the paragraph that begins "Legacy per-face appearance assignments"): an LP-UTF16 GUID of 36 code units, four f32 colour components with alpha `1.0`, bytes `01 01`, nine zero bytes, u8 selector-name form `1`, an LP-UTF16 visual token, the library `BA5EE55E-9982-449B-9D66-9F036540E140`, u32 `0`, the selector `PrismOpaque`, f32 `0`, and f32 `1.0`. The entries follow the u8 at offset 292 and the u32 `k` at 293. The two entries store different GUIDs and colours. The fields after the entries are the fields of the `k = 0` form that follow the count.

**Need.** A writer of a body with more than one appearance must write the entries. Bodies whose faces carry appearances against their entry GUIDs and colours would settle what an entry selects.

### DR-913. Evaluation duration and epoch of an item tail

**Question.** What unit does the evaluation duration of a feature item tail use, and what selects the evaluation epoch?

**Known.** `f3d.md` §3.1 "**Record timestamps and evaluation values.**" gives epoch `252` for every item of a stream with MetaStream generation words `1234, 8, 36`, and a positive duration for a `Base Feature` item. Streams with other generation words store other epochs. The streams with generation words `1234, 8, 20`, `1234, 8, 23`, and `1234, 8, 27` each store more than one epoch value.

**Need.** A writer must choose both values. The relation between the epoch and the generation words in the other streams.

### DR-896. Form and fitted extents of the named-view cameras

**Question.** What selects the default or the fitted form of each named-view camera and of the `AssetSettings` view blocks and scene, can one design store default and fitted cameras together, what rule gives the view extents `w0`, `w1` of the fitted cameras and the scene radius of the fitted `AssetSettings` form (offset 426 in the 494-byte form, field `scene_radius` of layout record `base_feature_asset_settings`, and offset 447 in the 515-byte form, field `scene_radius` of layout record `asset_settings_v18`), and what centre does the camera use in a design with more than one result body?

**Known.** `f3d.md` §3.1 "**Named views.**" and "**`AssetSettings`.**" give the camera layout, the target, the view direction `(1, -1, 1)` in a Z-up document and `(1, 1, 1)` in a Y-up document, the up direction `(0, 0, 1)` or `(0, 1, 0)` respectively, the field of view `2 atan(0.2)`, and the eye distance `2.5 max(w0, w1)`. The default form of the `AssetSettings` record stores the view block of the default `HOME` camera (extents `17.744145180927614` and `15.366880495122542`, target `(0, 0, 0)`), the scene centre `(0, 0, 0)`, and the scene radius `0`. No examined design stores default and fitted cameras together. The fitted cameras occur with the default `AssetSettings` form. The default cameras occur with a result body whose box centre is not the origin. For a body box from `(-1, -1, 0)` to `(1, 1, 2)` cm, the fitted cameras have the target `(0, 0, 1)`, `TOP`, `FRONT`, and `RIGHT` extents `2.1753782858376445`, and `HOME` extents `3.552377865221708` and `3.0764494751235323`. In the fitted form, `w0` is between 1.08 and 1.11 times the height, and `w1` between 1.07 and 1.09 times the width, of the body's bounding box projected on the view plane. The scene radius of the fitted form is between 1.0002 and 1.0044 times half the diagonal of that box. In the fitted form of a design with two result bodies, the target can lie `0.0005` cm from the centre of the union of the body boxes, and in the fitted form of a design with three result bodies, the target is not that centre.

**Need.** A writer must store the extents, the radius, and the target. Saves of one body before and after a fit of the `HOME` view, compared at record 0 and at the `HOME` camera, would settle what selects the form and whether one design can store both forms. The displayed tessellation of the body, projected on the view plane, against the extents would settle the rule.

### DR-1163. `AssetSettings` slot separator

**Question.** What does the flag byte between the named-view slot and the lighting slot of the `AssetSettings` record state, which fields form the five zero bytes after it in the 494-byte form, and what do the two records that the long run references encode?

**Known.** `f3d.md` §3.1 "**`AssetSettings` forms.**" gives the list, reference, slot, and separator forms. The flag byte is `0` or `1`. The decoder selects the forms by closure: one choice of unit-system reference, slot, and separator forms puts the three values `1.8` at the scene scale. Where that choice gives no two agreeing pairs of a stored form, it reads the offsets of the 494-byte form and keeps two agreeing pairs of a stored form. The long run closes in the same way.

**Need.** Saves that differ in one view or display setting, compared at the separator and at the two records that the long run references.

### DR-1265. `AssetSettings` record without a single registration

**Question.** Which record is the `AssetSettings` record of a Design stream whose `MetaStream` type table has no row of type `23FD63FB-4EBE-4c85-A42B-5D9809AA3499`, more than one such row, or a row that lists no entity or more than one entity? What do the up axis and the display length unit of a stream come from when its registered record holds no readable direction pair or names no unit system whose display length unit the decoder reads?

**Known.** `f3d.md` §3.1 "**`AssetSettings` record index.**" gives the registered record. In a stream without a single registration, the decoder reads record 0 when it is the first indexed record or holds the `AssetSettings` key. When the registered record is missing or unreadable and record 0 stores a Z-up or Y-up pair, the decoder states that axis and charges `settings.up-axis-record-zero-assumed`. The decoder reads the display length unit from the plain unit-system reference, or the typed reference of type `21086CE0-C398-4b1b-9CD6-86F092429833`, of the registered record and then of record 0; each record must hold the `AssetSettings` key. It checks the ten zero bytes of each referenced unit-system record, of the `ModelingLength` entry and of the `UnitSystems` collection records, except for the key of a preset unit-system record that a plain reference in record 0 names: that key gives the unit also when the ten bytes are not zero, and the decoder then charges `settings.length-unit-prefix-assumed`; a collection record whose key follows its indexed header gives no unit. The unit comes from the first Design stream that gives one, as for the up axis: a preset system gives its fixed name, and the `Custom` system gives the value of its entry whose property is `modelingLengthName`. When the registered record names no system that gives a unit and record 0 names one, the decoder states the unit of record 0 and charges `settings.length-unit-record-zero-assumed`. When no `AssetSettings` record that the decoder reads, the registered record and then record 0, names such a system, the decoder states the `modelingLengthName` of the `Custom` system of the `UnitSystems` collection and charges `settings.length-unit-custom-assumed`. An unknown system key, and a `Custom` system without a readable `ModelingLength` entry, give no unit from that record.

**Need.** Streams whose type table lists the `AssetSettings` type with no entity or with more than one entity, streams whose registered record holds no direction pair, and streams whose `AssetSettings` record names no unit system, compared with the up axis and the display length unit that the producer reports.

### DR-1278. `AssetSettings` direction pairs that differ

**Question.** Which `AssetSettings` direction pair gives the document up axis when both pairs are recognised and differ, and what state does the other pair hold?

**Known.** `f3d.md` §3.1 "**`AssetSettings`.**" gives the two direction pairs, after the view blocks and after the scene radius, and their two recognised forms, `(0, 0, -1)`/`(0, 1, 0)` and `(0, 1, 0)`/`(0, 0, 1)`. A record can store either form in either pair. The decoder reads the first recognised pair, or the second pair when only the second is recognised, and charges `settings.up-axis-copy-assumed`. The same rule applies to record 0 when the registered record is missing or unreadable.

**Need.** One document saved with Y up, then saved again after a change to Z up, with both direction pairs compared to the document setting and to the `FRONT` camera; and the same comparison after a change to the `FRONT` camera only.

### DR-914. Layout of the OGS display scene

**Question.** What is the layout of the members of `OGS.BlobFolder/OGS/DefaultScene/` (`world`, `stream_mesh_<n>`, `Fusion_mesh_<n>`), and what selects the numbers `<n>` in their names?

**Known.** `f3d.md` §3.1 "**Archive members of a Base Feature design.**" lists the members. `world` is a serialized scene graph of UTF-16 type names (`ARenderList`, `GroupNode`, `GeometryNode`, `OgsSimpleMesh`, `VertexFormat`, `AIndexBuffer`, and the attribute types) with origin, edge, face, and body nodes; it stores pointer-like hexadecimal node names and the Protein instance GUIDs of the body. `stream_mesh_<n>` is 860 bytes with the same bytes in every one-body solid design. `Fusion_mesh_<n>` members store f32 vertex data.

**Need.** A writer must decide whether to store the display scene and, if so, its bytes.

### DR-915. Records and snapshot stream of a design with several or sheet result bodies

**Question.** How does a `Base Feature` design with several result bodies, or with a sheet result body, allocate the record indices of its roster, and what values do its snapshot body-map companions list? How does the snapshot stream of a design with several result bodies differ from the solved part of its history stream? What sets the first value of the design snapshot body-map companion of a sheet body?

**Known.** `f3d.md` §3.1 "**Record roster.**" gives the ten records that each further solid body adds. In a design with three solid bodies, the further design body-reference records and their Scene records follow record 192, the further parameter body-reference records and Scene records follow record 222 with unused indices between them, and the further tracking entries and browser-node members follow. Its snapshot stream has the same topology counts as the history stream, and geometry records of the two streams differ. In a design with one sheet body, whose faces, edges, and vertices carry generic-tag attributes, the design companion's values start 4 above the parameter companion's next value.

Record indices below are the indices of the roster of a design with one solid result body. In a design with one sheet body, the alternate `Body` owner is record 193 and every later record moves up one index. Records 194 and 196 are records 195 and 197, with the same bytes apart from their indexed headers. The bodies root names records 187 and 216. Browser record 16, and the browser root's entry-map pair for it, name the parameter `Body` owner, record 194.

In a design with three solid bodies, records 193 to 200 are the further design body-reference records and their Scene records, and records 193 to 222 move up eight indices. Records 194 and 196 are records 202 and 204, with the same bytes apart from their indexed headers. The bodies root is 116 bytes and names records 187, 193, 197, 223, 231, and 238. Browser record 16, and the browser root's entry-map pair for it, name the parameter `Body` owner, record 201. The parameter companion lists one run of `F + E` consecutive values for each body, in body order, from `0`, with one unused value after each run; its next value is the value after the last unused value. The design companion lists the `n` values that follow, from that next value.

**Need.** A writer of several bodies or of a sheet body must allocate the indices, list the companion values, and write the snapshot stream. Designs with two and with more than three result bodies, and with several sheet bodies, would settle the allocation, the companion runs, and the geometry difference.

### DR-900. Alternate forms of Base Feature roster records

**Question.** What selects the alternate forms of the design `Body` owner and the root instance, and what sets the next value of the parameter snapshot body-map companion?

**Known.** `f3d.md` §3.1 "**`Body` owners.**", "**Root instance.**", and "**Snapshot body-map companions.**" give the common forms. A design `Body` owner can store byte `1` after its ten zero bytes, followed by u32 `0`; its later fields then start four bytes later, and in a design with a sheet result body its first reference run names the alternate `Body` owner. A root instance can store a property list of count `3` with the properties `GatedByParent` (`IntrinsicMetaTypebool`), `ResolutionTime` (`IntrinsicMetaTypeHString`), and `SelfGated` (`IntrinsicMetaTypebool`), each an LP-ASCII name, an LP-ASCII value type, and the value; that form is 384 bytes. The parameter companion's next value is `n + 1`, `n`, or `n + 3` for `n` listed values.

**Need.** A writer stores the common forms and the next value `n + 1`. The save conditions that produce each form would settle the selection.

### DR-888. Nonzero one-byte ordinal prefix of an attributed local occurrence

**Question.** What does a one-byte ordinal prefix with value `1` state in an attributed local component occurrence or a compact legacy external placement, in place of value `0`?

**Known.** `f3d.md` §3.1 "A version-two attributed local occurrence also permits a one-byte zero ordinal prefix." defines both prefix values and the shared frame layout. `f3d.md` §1.4 "A compact legacy external placement can store a one-byte ordinal prefix" gives the prefix of an external placement. The two-byte prefix form stores `isGroundToParent` as its first byte, and the one-byte prefix can be the same member. A class-`416` carrier in an inserted document stores prefix byte `1` and u32 ordinal `1`, followed by the carrier GUID and the occurrence key. The rest of its frame has the zero-prefix layout: a null identity reference, the repeated component reference, identity flag `1`, nine zero bytes, and the root owner entity. The carrier instances a body-owning component definition that no other carrier instances.

**Need.** Saves that change only this prefix byte while the occurrence and its placement stay fixed, or a writer-side definition of the byte.

**Conflict.** None.

**Note.** Each carrier GUID, occurrence key, owner entity, and component reference of the frame resolves. The prefix value is the single field outside the zero-prefix value set. The decoder reads an external placement with value `1` by the rules of value `0` and reports `xref.placement-ordinal-prefix-one-assumed`.

### DR-911. Fields of a sketch-driven Extrude without an established rule

**Question.** For a sketch-driven `Extrude`, what does the byte at offset 27 of the scope frame encode, and what selects the family discriminator of its parameter records, the body key of its body map, the order of its five scope references, and the 107-byte form of its `Body` owner?

**Known.** `f3d.md` §3.1 "**Sketch-driven Extrude scope frame.**", "**Extrude parameter owners.**", and "**Result body.**" give the records. The table `sketch_extrude_scope_frame` in `docs/layouts/f3d.toml` records the byte at offset 27 as a gap. The byte is `0` or `1`, and one design can store both values. The value `1` occurs with positive and with negative `AlongDistance` values. The two parameter records of one `Extrude` store the same family discriminator, and the values `6`, `4`, and `0` occur. The parameter records of a Design stream whose first component naming-space record is record `6` store family discriminator `6`, document parameters included. In a stream whose first naming-space record is record `3` or `4`, the values `0`, `3`, `4`, `5`, and `6` occur, one stream can hold several of them, and its document parameters store a value that its owned parameters also store. The body key is `0` or `6`. The five scope references occur in the order of the list in `f3d.md` and in the order `AlongDistance` owner, `TaperAngle` owner, start record, profile group, profile selection. The `Body` owner also has a 107-byte form, with a different zero run and different words at offsets 22, 41, and 64.

**Need.** A writer must fill each field and choose each form. A design that stores both values of the scope byte, compared item by item against its edit history, would settle the first.

### DR-919. Member order of the owner collection and dependency table of a sketch-driven Extrude

**Question.** In a design whose timeline lists one `Sketch` and then an `Extrude`, in what order do the owner collection, the record of type `B65B5682-9355-44C7-8AFC-823058C4A36B`, and the dependency table (type `B13113CC-031E-4F93-8240-C4C10728869F`) list their records, and what adds a record of type `BFB592FE-03DD-4DAA-A4AC-14D02ABB672A` to them?

**Known.** `f3d.md` §3.1 "This subsection gives the records of an `Extrude` item that creates a new solid body" gives the records. The three lists each name the same ten records. In the common form, the owner collection lists ten members in this order: the record of type `5D15E992-1E93-4D79-A553-10D2624148AE`, the `Sketch` scope, the placement path, the sketch placement, the profile group, the profile selection, the `AlongDistance` owner, the `TaperAngle` owner, the start record, and the `Extrude` scope. The `B65B5682` record lists them in this order: the `5D15E992` record, the placement path, the sketch placement, the `Sketch` scope, the profile selection, the profile group, the `AlongDistance` owner, the `TaperAngle` owner, the start record, and the `Extrude` scope. The input map of the dependency table stores these entries in this order, each with the records it reads and their flags: the `Sketch` scope reads the `5D15E992` record (`0x1000`) and the sketch placement (`1`); the sketch placement reads the placement path (`1`); the `Extrude` scope reads the `5D15E992` record (`0x1000`) and the start record (`1`); the profile group reads the profile selection (`1`); the profile selection reads the `Sketch` scope (`4`); and the start record reads the profile group (`1`), the `AlongDistance` owner (`1`), and the `TaperAngle` owner (`1`). The dependent map stores the same edges by the record read, in this order of read records: the `5D15E992` record, the `Sketch` scope, the placement path, the sketch placement, the profile group, the start record, the profile selection, the `AlongDistance` owner, and the `TaperAngle` owner. The three lists of some designs also hold one record of type `BFB592FE-03DD-4DAA-A4AC-14D02ABB672A`.

**Need.** A writer must write the three lists. The position of the `BFB592FE` record in each list, against the edit history of the designs that hold it, would settle the question.

### DR-916. Records of a sketch-driven Extrude in a design with further items

**Question.** In a design whose timeline holds items other than `Sketch` items and one `Extrude`, which records do the record-timestamp tables of a sketch-driven `Extrude`'s records list, which presentation records does its result body hold, which coedges carry a `sketch_attrib_def` attribute, and which persistent identity does a later `Sketch` scope own?

**Known.** `f3d.md` §3.1 "This subsection gives the records of an `Extrude` item that creates a new solid body" gives the records. In a design whose timeline lists `Sketch` items and one `Extrude`:

- The record-timestamp table of the `Extrude` scope lists the record of type `5D15E992-1E93-4D79-A553-10D2624148AE`, the `Extrude` scope, and the start record. The table of the start record lists the profile group, the `AlongDistance` owner, and the `TaperAngle` owner. The table of the profile group lists the profile selection. The table of the profile selection lists the `Sketch` scope.
- The body-presentation owner is the only presentation record of the result body.
- `f3d.md` §3.1 "**Sketch links of the start cap.**" gives the `sketch_attrib_def` attributes on the edges of the start cap and of the end cap. The other coedges of the side faces carry no `sketch_attrib_def` attribute.
- When further `Sketch` items follow the `Extrude`, each later `Sketch` scope owns the next persistent identity after `302`.

**Need.** A writer of a design with further items must fill these tables, presentation records, attributes, and identities. Designs whose timeline holds several `Extrude` items or other features, compared record by record with these lists, would settle it.

### DR-4065. Sketch derivation records with unresolved model sources or unbound results

**Question.** Which body does a recipe selection of a sketch derivation name when its record has type version `1`, when its body-node run does not name one node, or when the history of the named body holds no single match of the recipe? What does the flag byte before the nested reference of a recipe selection state, and does it change which body the body-node run names? Which relation joins a derivation result entry that names no decoded sketch point or curve record? What do the two bytes after the item-tail separator byte `01` mean?

**Known.** A derivation record of type `F1451EC8-11A4-4952-84ED-5AB7C13E2E83` references a result map (`CA72DD8E-2861-4DDD-9721-03039B5FB113`), a `Sketch` scope (`8DA771B7-52ED-42FC-94E2-2353FE141373`), and a source selection (`2CA5A1CD-C99B-4C9B-91AF-57989148E841`). The result map closes with `[1, 0, 0, 0, 0, 0, 0, 0]`. Some derivation records do not close the grammar, some result entries name no decoded sketch point or curve record, and some recipes of a source selection name no single model entity in the state before the sketch (DR-4369). `f3d.md` §3.1 "A recipe selection of type" gives the body-node run of type versions `2` and `3`, and the history and the state in which the recipe is matched. With the flag byte `1`, the stored result can be the exact projection of the matched edge, and it can also be a curve that no projection of that edge gives, such as a spline for a straight edge.

**Need.** A recipe selection of type version `1` with its body named by Fusion, a selection whose body-node run names several nodes or none, a selection whose recipe has no match in the history of its body, and two selections that differ in the flag byte. The derivation and result-map frames of the records that do not close.

**Note.** A source that is matched outside the history and state of the named body, or without a named body, reports `design.sketch-derivation-history-assumed` in a design with several histories. A source whose selection stores the flag byte `1` reports it also, unless the stored results are the exact projection of the matched edge (`f3d.md` §3.1 "A recipe selection of type"). The decoder does not test a result that is not in a Sketch plane, as in a spatial Sketch, or an edge that is not straight or circular, and keeps the loss for them. Unresolved source selections report `design.sketch-derivation-source-native`. Undecoded derivation records and result entries without a decoded sketch entity report `sketch.derivation-undecoded` and keep the sketch records as free entities.

### DR-4065A. One-clause edge recipe whose selected edge is open or has a face outside its references

**Question.** Which edge does a one-clause edge recipe select when its clause does not bind the one transition-deleted edge that both named faces bound?

**Known.** `f3d.md` §3.1 "The fields of an edge-recipe program after the sentinel" gives the binding of a one-clause recipe to a closed edge. A one-clause recipe can store the fan `[0, 1]` while the one transition-deleted edge between the two named faces has two distinct end vertices, and a third face meets both of them. A recipe with the counted prelude `[0, -1, 2, 1, -1, 2, -1]` can store the one clause `[1, 2]`. Prefix reference zero then names the edge and no face, the closed edge that the transition deletes bounds the face of reference two, and its other face is not a face of reference one.

**Need.** Saves of a constant-radius Fillet on one closed edge, before and after an edit upstream that splits the edge at a second vertex, and a save whose edge recipe stores the counted prelude, with the face tags of the preceding state compared with the prefix references.

**Note.** The decoder keeps the edge that both named faces bound and reports `feature.edge-recipe-one-side-zero-based-assumed`.

### DR-4065B. Construction state of a spatial sketch surface

**Question.** Does the record of a spatial sketch surface store a construction flag, and which byte stores it?

**Known.** `f3d.md` §3.1 "A spatial-sketch surface record has `property_count=2`" gives the record to its second control count. Its type `9D2F94E6-034B-447D-8337-F1087C092825` derives from `EE7AE727-682A-41A9-8780-C407B6D722DC`, not from the sketch-curve base type, so the layouts of the sketch-curve base members do not apply. After the second control count the record stores twelve bytes, of which the first and the fifth can be `1`, then a zero u32, and then the same display fields and container reference as a sketch curve. The decoder reads the surface as non-construction geometry and emits `sketch.spatial-construction-assumed`.

**Need.** Saves of a 3D sketch that holds one surface, before and after an edit that changes its construction state, with the twelve bytes compared.

### DR-4065C. Rows and step flags of a `NewComponent` group

**Question.** Is the `u32` before the step reference of a new-component group a row count? What do the rows encode, and is each row a path locator and an optional matrix? Are the two bytes after the scope-member byte of the creation step the no-result and rolled-back flags that the item tail of the group stores, and does a set flag change the occurrence that the step names? Does an inline type GUID in a reference of the group or the step only move the rest of the record? What does a byte of value 1 after the carrier reference encode where the type table of the segment does not have version `2` as its one row of the scope-member type, and why does a step omit that byte where the table does not have version `0` or `1` as that row?

**Known.** `f3d.md` §3.1 "The new-component group has type GUID" gives the group and the step. The decoder reads that `u32` as the row count, and a row as a local reference to an operand-path locator of type `2E3AC990-483D-4A55-8662-C064B976A957` and a byte: `1` for no matrix, or `0` and a matrix of sixteen `f64`. It keeps each row as the record index of its path locator and its matrix, in stored order, and does not project the rows. It keeps the two bytes of the step as its no-result and rolled-back flags and binds the component to the occurrence of the carrier reference; the suppression and the rollback position of the item come from the item tail of the group, which is read only where its references are plain. It reads an inline type GUID in a reference as an addition to the plain reference. The length of the step selects the form with or without the scope-member byte. The files under `corpus/` have only groups with zero in that `u32`, steps with the scope-member byte and with both flags zero, and references without an inline type GUID, in segments that register version `2` of the scope-member type.

**Need.** A design in which components are moved without a captured position before a new component is created, with the row matrices and the paths of the row locators compared with the occurrence poses that Fusion states. Saves with a new component suppressed, and with the timeline marker before it. A new component in a design whose references store inline type GUIDs. Paired saves that create a new internal component once in the root component and once below a nested component, with activation, grounding, and visibility at creation time varied, and the creation-step records compared. A step with a byte of value 1 after the carrier reference in a segment whose type table does not have version `2` as its one row of the scope-member type, and a step without that byte in a segment whose one row has version `2`.

**Note.** A group with rows, and a group or a step with an inline type GUID, report `history.new-component-form-assumed`. A step with a set flag, or a step whose form with or without the byte of value 1 after the carrier reference is not the form that the one row of the scope-member type states, reports `history.new-component-step-flag-assumed`. A group whose rows or references the resource budget refuses reports `history.new-component-unread`.

### DR-4065D. Unresolved `Extrude` start-face and span-end limit picks

**Question.** Which bounded-face or body recipe rule binds an `Extrude` start-face or span-end limit pick when no unique preceding-state face or body resolves?

**Known.** The decoder resolves `Extrude` start-face and extent-limit operands against the preceding history state as face-or-body picks. When a bounded-face operand leaves no unique face or body candidate, the pick keeps its native identity.

**Need.** Controlled saves of `Extrude` with `From Object` and `To Object` terminations against a planar face, a cylindrical face, and a split face whose target is changed later in the timeline, recording the bounded-face operand and preceding history state.

**Note.** Unresolved start-face and limit picks report `feature.extrude-limit-face-unresolved`.

### DR-4065E. Hole inclusion and concentric circle-ring rules for unresolved `Extrude` profiles

**Question.** Which stored field indicates whether an inserted region's interior holes belong to an `Extrude` profile selection, and which field selects a concentric sketch-circle ring covering a cap bounded by a preceding body cylinder?

**Known.** Some `Extrude` profile selections do not close uniquely in the sketch arrangement and keep their native pick. When an inserted region encloses holes, the decoder assumes the holes belong to the profile. When a cap is bounded by a preceding body cylinder, the decoder selects the smallest concentric sketch-circle ring set covering that cap.

**Need.** Controlled saves of an `Extrude` on a sketch with concentric circles and interior islands, saved once with each island included and once excluded, and once starting on a cylindrical body cap, comparing the stored profile-selection groups.

**Note.** Unresolved profile picks report `feature.profile-region-unresolved`; the assumed readings report `feature.profile-region-hole-inferred` and `feature.profile-body-circle-rings-assumed`.

### DR-4065F. History disambiguation for state pairs shared by several `.smbh` histories

**Question.** Which Design field binds a body-recipe operand or an edge-recipe scope to its `.smbh` history when its `(previous, current)` state-identity pair exists in more than one history and the persistent identities of the scope select none of them?

**Known.** Two or more `.smbh` histories in one design can reuse the same numeric state-identity pair. `f3d.md` "**Persistent-id table.**" gives the history of a scope whose persistent identities occur in the tags of one of these histories, and the decoder binds a body-recipe operand of such a scope to that history. A scope that makes no face or edge, such as a move or a removal, has no identity in the tags. For a body-recipe operand, the decoder picks the history whose BREP holds every candidate face of the operand. `f3d.md` §3.1 "A form-three body-recipe reference" gives the body link that proves this history. For an edge-recipe scope, the decoder picks the history whose BREP agrees with every qualified edge-recipe face candidate, or the only remaining candidate history not held by another scope sharing that state pair.

**Need.** Controlled saves of a multi-component design with at least two separate `.smbh` histories whose state-identity counters overlap, tracing any explicit history-blob reference on the scope or operand records.

**Note.** Inferred bindings report `history.body-recipe-history-inferred` and `history.edge-recipe-history-inferred`.

### DR-4387B. Body slot of an operand without a state pair of one history

**Question.** Which history holds the body of a body-recipe operand whose scope stores no history state, or whose state pair occurs in several histories without a candidate face that selects one, where the Design reference and selector of its recipe do not name one body link of one history?

**Known.** A body slot is local to one history. Operands with one recipe identity (`f3d.md` §3.1 "A form-three body-recipe reference") select one body when their scopes enter states of one history. The same section gives the body where one body link of one history has the Design id and Design reference of the recipe over all states. DR-4065F asks for the field that selects the history of a shared state pair.

**Need.** A design with bodies in two histories and a `RemoveBody` without a history state that removes the body of one of them, after another feature selects the same body.

**Conflict.** None.

**Note.** The operand takes the slot on which the operands with its recipe identity agree, and reports `history.body-recipe-history-inferred` with the histories of these operands.

### DR-4065G. `SplitFace` surface intersection with a curve of a spatial Sketch

**Question.** Along which direction does a `SplitFace` scope with the surface-intersection method sweep a curve of a spatial Sketch?

**Known.** `f3d.md` §3.1 "A `SplitFace` scope stores its u32 ordered-reference count" gives the cut of a curve of a planar Sketch, which is the sweep along its own Sketch normal. An included line that is inclined to its stored Sketch plane cuts a target face that is parallel to that plane along the projection of the line in the direction of the common normal. The most likely reading is the sweep along the normal of the stored Sketch plane.

**Need.** A save of `SplitFace` with the surface-intersection method, without tool extension, with an included 3D line as the tool, a target face that is inclined to the stored Sketch plane, and the edges of the resulting faces.

**Note.** The decoder states the projection along the normal of the stored Sketch plane and reports `feature.split-sketch-normal-assumed`. When that plane is unread, it reports `feature.split-tool-face-unresolved`.

### DR-4065H. `CoilPrimitive` placement selection off its origin plane

**Question.** What does a `CoilPrimitive` placement selection name when its sole persistent identity is a registered origin plane but the solved frame does not lie on that plane?

**Known.** `f3d.md` §3.1 "A support selection with one persistent identity can name" gives the agreement between the named origin plane and the solved frame.

**Need.** A save of a `CoilPrimitive` whose placement selection names an origin plane and whose solved frame is off that plane.

**Note.** The decoder reads the origin plane for such a selection and reports `feature.coil-support-selection-assumed`.

### DR-4065I. Member ordering of constant-radius `Fillet` edges read from output-state blends

**Question.** Which stored field tells apart the members of a constant-radius `Fillet` construction-operand group whose recipes bind the same edges?

**Known.** `f3d.md` §3.1 "For a constant-radius Fillet group whose output-state blends" assigns the edges when the endpoint clauses of the member recipes allow one assignment. The persistent names of one prefix reference can bind several faces, such as the faces of each pattern instance. Several members then bind the same set of edges. Two such members can store identical recipe programs. Members whose clauses have opposite cyclic order bind mirror-image edges, by the clause direction of `f3d.md` §3.1 "A clause of a two-clause edge recipe lists the faces". The clause of the start vertex of the edge usually comes first. A recipe can also store the clause of the end vertex first, so the clause order does not prove the edge.

**Need.** Saves of a constant-radius `Fillet` on one edge of each instance of a pattern, in two pick orders, and a save before and after an upstream edit that reverses an edge. Compare the clause order and topology entries of each member with the edge that it treats.

**Note.** Assumed slot-order assignments report `feature.fillet-member-edge-order-assumed`.

### DR-4065J. Trailing unindexed record headers in a `BulkStream.dat` segment

**Question.** What do record headers stored after the last indexed record of a `BulkStream.dat` segment represent, and why does their record index restart?

**Known.** A `BulkStream.dat` segment can contain one or more record headers in bytes trailing its last `MetaStream`-indexed record, restarting at a lower record index. The decoder does not parse these headers and retains their bytes natively.

**Need.** Paired saves of a design before and after deleting, rolling back, or purging features, comparing the trailing bytes after the last primary-indexed record against the `MetaStream` index table.

**Note.** Trailing unindexed runs report `source.unindexed-records-retained`.

### DR-4065K. `Sketch` owner scope tails storing no history state

**Question.** Which field orders a `Sketch` owner scope in history order when its scope tail stores no state identity of a timeline item and no result owner of one timeline item lists the Sketch?

**Known.** `f3d.md` "**Result owner.**" gives the reference run that lists the Sketches that a timeline item stores as results, and such a Sketch stands directly before that item. A `Sketch` owner with neither a timeline-item state identity nor such an item has no known position. The decoder places it at index `0` (the start of the history order).

**Need.** Controlled saves containing a `Sketch` with no history-state tail created before a feature, between two features, and after a feature, comparing the scope timeline links and owner order.

**Note.** Owners placed by fallback report `history.sketch-owner-assumed`.

### DR-4065R. Occurrence poses and membership before a later item

**Question.** Which records give the pose of each occurrence, and the set of occurrences, after each timeline item that precedes an item that moves, removes, or re-owns occurrences?

**Known.** `f3d.md` "**States of a document.**" gives the states before an item that only creates the occurrences that it places. An operation table (`f3d.md` §1.4 "**Direct operation-table poses.**") names one operation reference for each entry, in timeline order, and stores one matrix for each entry. In a table whose final entry has the flag pair `01 01`, the operation of that entry removes the occurrence. The matrix of an entry differs from the matrix of the entry before it only where the operation is a Position scope or an Assemble scope. A cut-and-paste item gives an occurrence another owner, and a body-to-component item moves a body into a new component. A cut-and-paste closes the table of the old occurrence path with an entry of its `RemoveInstance` record, whose first flag byte is `0`, and opens a table of the new path with an entry of the `CutPaste` scope. The path of each table gives the owner before and after the item. The tables do not state the membership of the body before a body-to-component item.

**Need.** The meaning of the first and the second flag byte of an entry. Saves of a design with one nested occurrence that a joint moves and that a later item removes, before and after each of the two items: the entries of the operation table of the occurrence and of its containing occurrence, and the poses that the design shows at each timeline position.

**Conflict.** None.

**Note.** The decoder reads only the final entry of an operation table. The states before such an item take the current poses and occurrence membership, and the decoder reports `history.state-poses-assumed`. DR-1253 holds the table forms with an empty path and their versions.

### DR-4065L. `Extrude` face operands binding several complete counted boundaries

**Question.** Which rule selects the single intended preceding-state face when an `Extrude` face operand binds several complete counted boundaries?

**Known.** When an `Extrude` face operand matches multiple complete counted boundaries in the preceding state, the decoder selects the face whose nodes bind faces carrying every persistent name of their prefix operands.

**Need.** Controlled saves of an `Extrude` selecting a face that shares identical counted boundary curves with an adjacent or mirrored face, recording the prefix operand persistent names and selected face slot.

**Note.** Selections made by the every-name rule report `feature.extrude-face-recipe-every-name-assumed`. The source face of a sketch derivation follows the same rule and reports `design.sketch-derivation-source-assumed`.

### DR-4065M. `Optimized` Compute option of a pattern

**Question.** By which rule does the `Optimized` Compute option build an instance, and which stored field shows that an instance differs from its `Adjust` form?

**Known.** `f3d.md` §3.1 "A rectangular-pattern scope can store an indexed pattern payload" gives the option word and one cut for which `Optimized`, `Adjust`, and `Identical` give three different results. For most seeds, `Optimized` and `Adjust` give the same bodies. A path pattern stores the same three options in its controls (`f3d.md` §3.1 "The path-pattern controls follow the counted references of the settings record"). The neutral pattern has an `Identical` and an `Adjust` method and no method for `Optimized`.

**Need.** Saves of rectangular and circular patterns with the three options over seeds that end on a slanted face, on a curved face, and at a next face, with the output instance faces.

**Conflict.** None.

**Note.** The decoder reads `Optimized` as `Adjust` and reports `feature.pattern-optimized-compute-assumed`.

### DR-4065N. Unreadable or unrecognized `AssetSettings` direction pairs

**Question.** Which record layouts store the document up axis when record `0` or the registered `AssetSettings` record holds no readable direction pairs, or holds unrecognized pair values?

**Known.** The decoder reads the up axis from direction pairs in record `0` or in the record registered as `AssetSettings` in the type table. When that record is missing, holds no readable direction pairs, or holds unrecognized pair values, the document states no up axis.

**Need.** Controlled saves across Y-up and Z-up defaults in older and current Fusion versions whose `AssetSettings` records differ from the settled direction-pair layout, comparing the full `AssetSettings` payload bytes.

**Note.** Unreadable and unrecognized records report `settings.up-axis-record-unreadable` and `settings.up-axis-unrecognized`.

## 2. External references

### DR-1077. Record that closes as a legacy typed and as a compact legacy external placement

**Question.** Is a record that closes under both the legacy typed envelope and the compact legacy external envelope the legacy typed placement or the compact legacy external placement?

**Known.** `f3d.md` §1.4 "A legacy typed occurrence placement uses" gives the typed envelope and its closing bytes `u8 0`, `u8 1`, `u8 4`, `u8[9] zero`. These bytes have the form of a zero byte and an eleven-byte untyped local reference to record `4`. `f3d.md` §1.4 "A compact legacy external placement uses" closes with a zero byte and an untyped local owner reference with a nonzero target. With root-component targets, the typed fields `u32 1`, `u8 0`, `u32 1` after the path discriminator have the form of the compact present-empty property block and a member ordinal of `1`. Both grammars then close the same record, at 403 bytes for identity and 531 bytes for a matrix. Record `4` of the Design stream is then the occurrence-owner record, type `904F885E-D859-4755-A7EF-6EBED8732FAD`, of the component that holds the placement.

**Need.** A record that closes under both envelopes and whose current pose differs between the two readings.

**Note.** The decoder reads a record that closes both grammars as the legacy typed placement, with no owner and no source occurrence key.

### DR-4515. Object reference of the prelude of a legacy external placement

**Question.** What does the cross-segment object reference that begins the object prelude of a compact legacy external placement name, and what does the flag `1` after the property names state?

**Known.** `f3d.md` §1.4 "After the present-empty property block, a placement with an ordinal prefix can store an object prelude" gives the frame. The object prelude of an attributed local component occurrence (§3.1) stores a zero byte at both places. The reference has a nonzero target and its segment index.

**Need.** The record that the reference names in its segment, for saves of one inserted design with and without the object properties.

**Conflict.** None.

**Note.** The decoder keeps the complete frame native and reports `xref.placement-metadata-native`. The placement members after the prelude decode by the rules of a frame without it.

### DR-111. Component-path poses of nested occurrences

**Question.** How does a component-path record with more than two path elements join to a nested occurrence, and does its world pose supersede that occurrence's own placement?

**Known.** A two-element path of a cross-document element and a local element naming an occurrence-placement record stores a world pose of that placed occurrence, and its closing run names the instance. A two-element path of a Component record and a local occurrence carrier of that component stores the current pose of a local occurrence in the root component, unless its occurrence chain is superseded. Longer paths continue through further cross-document and local elements, each with an instance discriminator, and also store a world transform. A path of a referenced design's root component and occurrence placement, then this document's placement of the external occurrence and some of its local owners, stores the world pose of the inner occurrence; when the records of one instance that list the most owners agree, they place it. A path of a referenced design's root component, then this document's placement of an external occurrence and one or more of its local owners, stores that external occurrence's world pose; it places an instance that no contained record places. An inline-qualified own path places its insertion independently of the contained carriers that identify child instances. A full-owner nested carrier can store origin `(75, -124.5, 450)` mm while its own-root carrier stores `(80, -125, 450)` mm, and its same-role contained-body carrier stores `(221.330802, -259.941433, 443.85)` mm. The class-301 pathless placement binds the nested carrier to its target and stores a local translation of `(0, 0, -0.5)` mm.

The first closing reference run identifies a direct contained child by its local insertion placement and cross-document target, in that order. Nested-design carriers can share their insertions with ordinary contained carriers and name distinct external child instances by this chain. The contained carriers of an inserted design can equal the product of the stored insertion placement and the direct source child pose while their insertion's own current carrier states another insertion frame. The source composition preserves the child local pose under that current frame.

**Need.** Why an own record whose closing chain is the placement alone can state another pose than the final entry of the operation table whose path is the placement alone, and which of the two is current; why a contained record that lists fewer owners can keep an earlier pose while the records that list more owners give another; whether an own record that omits an outer owner states the pose from before or after a rigid group places that owner; the join from each later path element to the placement record of the nested occurrence in its placed design, and the relation between that world pose and the nested occurrence's own placement and joints, and whether a two-local-element pose of an occurrence below another component is local to its container or in the world. The saved-state selector that relates a full-owner nested path to the own-root and same-role contained paths.

**Conflict.** None.

**Note.** The contained and own forms above place occurrences (`f3d.md` §1.4). Other longer component-path records do not place occurrences; their bytes stay in the source stream.

### DR-113. Solved placement without a bound assembly operand

**Question.** Which native relation, if any, selects the current solved pose of an inserted occurrence when no assembly operand path binds to it?

**Known.** `f3d.md` §1.4 defines stored occurrence placement and component-path pose precedence. Assembly operand paths can select occurrences whose solved poses differ from their stored transforms. Operation-table type `549FBB80-B890-473E-A5C0-415D3D9BF4E6` has version-0 and version-1 forms. A typed one-element path identifies the affected occurrence. A parent descendant-path table can equal a child table's final Position matrix while the child's stored matrix equals its insertion entry. The direct table's final entry is a property of the occurrence inside its component definition, common to every instance. Component-path world poses constrain the containing instance. An instance-specific edit of the shared child violates this relation. The direct version-0 and version-1 grammar and precedence are in `f3d.md` §1.4.

**Need.** Bind each operation-associated transform to its typed occurrence path, coordinate frame, and saved state. Identify the saved-state selector that establishes whether a displayed world pose or an operation-associated transform is the active joint solution. Establish its precedence relative to occurrence-placement and component-path transforms. Distinguish a contained placement change from a containing placement change. Identify the operation suppression state and saved timeline marker before selecting an entry. Independently authored saves must change one placement or one suppression or timeline state and retain the complete occurrence, operation, and constraint carriers.

**Conflict.** A stored placement can disagree with the checked assembly while no projected joint selects the occurrence. This does not distinguish an unbound constraint, an unread placement carrier, and a different saved assembly state.

**Note.** `f3d.md` §1.1.4 "The prefix is followed by a counted pointer string" defines both uniformly tagged and untagged display paths. A complete display-path binding identifies the occurrence and its displayed world frame. The root, local, contained, and owned component-path forms in `f3d.md` §1.4 keep their precedence. The remaining Need applies to other path forms, incompatible constraints, and saved-state selectors (DR-111). Direct one-element tables do not select suppression or an active timeline marker. A definition with incompatible component-path and table constraints keeps its stored pose for every instance; the operation table stays native. Other path forms and saved-state selectors remain unresolved.

### DR-109. Legacy external placement control and extended envelopes

**Question.** Which native objects do the auxiliary placement UUID and cross-segment metadata reference identify? What does the second byte of the control word store, and how do change-category lists delimit the placement?

**Known.** `f3d.md` §1.4 defines the compact and attributed placement envelopes, their occurrence roles, their local owners, and the first byte of the control word. A change-category envelope contains the ordered names `Appearance`, `Geometry`, `PhysicalMaterial`, `Properties`, `StructureChange`, and `Transform`, local references, and a local occurrence name before further placement members.

**Need.** A typed join through the metadata reference's segment namespace, the auxiliary UUID's relation to that target, a save whose second control byte is nonzero, and the complete grammar of the change-category envelope.

**Conflict.** None.

**Note.** Auxiliary metadata remains in the complete source frame with `xref.placement-metadata-native`. Extended control and change-category envelopes remain `xref.placement-undecoded` losses.

### DR-1256. Leading elements of an attributed placement path

**Question.** What does an attributed legacy occurrence placement path name with the elements that precede its target: a null element with discriminator `0xFFFFFFFF`, or a repeat of the target with an ordinary discriminator?

**Known.** `f3d.md` §1.4 "An attributed legacy occurrence placement can store a path count greater than one" gives the element forms. A null leading element stores discriminator `0xFFFFFFFF`. The decoder reads the placement of the last element and keeps the complete frame, with its leading elements, in the source frame. Frames of this form close under the attributed grammar after the leading elements, and each stores a closing owner, a role GUID, and an identity or matrix placement.

**Need.** Saves of an inserted design that a second inserted design contains, and saves that move such an insert, each compared with the single-element frame of the same occurrence.

**Conflict.** None.

**Note.** The leading elements stay in the source frame with `xref.placement-metadata-native`. A null leading element with a discriminator other than `0xFFFFFFFF` keeps the placement and charges `xref.placement-leading-null-discriminator-assumed`. A leading target whose entity, source occurrence identity, or type GUID differs from the last target keeps the last element's placement and charges `xref.placement-leading-target-differs-assumed` (`f3d.md` §1.4).

### DR-100. Rigid-group operand forms

**Question.** What does the payload of the two- or three-byte field before the final ordinary-tail reference mean? Is there a separate selector for the optional tail reference?

**Known.** The typed root operand path stores a zero count, the zero root key, a zero word, u64 value 1, two ordered identity GUIDs, u32 value 2, and an eight-byte zero tail. The complete frame is 277 bytes. `f3d.md` "Assembly operands" defines every member locator form, null or nonnull, for versions 2, 3 and 5. A separate 181-byte version-2 pathless locator has a nonzero construction reference and discriminator 0; it is not a member locator. The ordinary-tail field has the byte sequences `00 00`, `01 01`, `01 00 00`, and `01 01 01`. Tag 0 starts a two-byte field; tag 1 starts a two-byte or a three-byte field. The optional reference slot is absent, a null reference of one zero byte, or an eleven-byte local reference, independently of the field width. The reader selects the slot form and the field width by unique exact closure. The ordinary-prologue byte at offset 20 is property-block presence. The canonical form stores 0 and no count; the alternate form stores 1 and a zero u32 property count at offset 21. The alternate block is present and empty. A zero separator follows it. The alternate form has its pathless reference at offset 26, its member count at offset 41, and its first member reference at offset 45; later fields shift by four bytes. Both prologues use the same ordinary tail grammar.

**Need.** The meaning of the variable-width field payload, and a separate optional-reference selector if one exists.

**Conflict.** None.

**Note.** The zero-count path selects the component that owns the scope. The native record keeps its identity GUIDs.

### DR-4317. Placement of the component origin in a rigid group

**Question.** In which occurrence does the origin of the component that owns a rigid group stand, where several occurrences place the component and no single one of them holds other members of the group?

**Known.** The zero-count path of the origin names no occurrence. The decoder assumes the first occurrence with the identity world pose. Without such an occurrence, it assumes the first occurrence, and the origin gives the other members no pose. In a member design of an archive, the origin gives the other members no pose in either case. The decoder charges `assembly.rigid-group-origin-unplaced` in both cases.

**Need.** A rigid group of a component that connects its origin and a part, with the part then moved out of the component and the component placed a second time. Compare the pose of the part with the two placements.

**Conflict.** None.

**Note.** None.

### DR-4277. Kind codes of an as-built joint record without freedoms

**Question.** Is the kind code `0` a joint in a version-3 joint record? What do kind codes other than `0` and `11` mean in a joint record without freedoms?

**Known.** `f3d.md` "Assembly operands" gives the place of the kind code in joint records of versions 3 to 6, the code `11` of a rigid group for all of them, and the code `0` of a joint for versions 4 to 6. The decoder reads the code `0` of a two-member version-3 record as a rigid joint and charges `assembly.rigid-joint-assumed`. It reads a two-member scope with another code, or with a joint record outside that grammar, as a rigid group and charges `assembly.rigid-group-assumed`. It charges the same loss for a scope of more than two members with a kind code other than `11`, and keeps the code in the native record.

**Need.** A save with a version-3 joint record of one rigid as-built joint. A save with an `As-built` scope without freedoms whose joint record stores another code.

### DR-4329. Owner of a feature whose component has no context binding

**Question.** In a Design stream that registers a component whose naming space has no context binding, does the root definition stand for the one bound component, and does the stored-frame group hold the bodies of the component without a binding?

**Known.** `f3d.md` "Owner of a scope" gives the reference and the owner that it names for every scope kind. A component definition record can bind no component naming space, and its component can have no product definition.

**Need.** A design whose stream registers a component without a context binding, with the root component and the parent component of each feature and body.

**Conflict.** None.

**Note.** A scope whose owner collection has no context directly before it takes the last component stored before it, the component of the scope that creates the body of its history, or the component that owns the bodies that it makes or changes, and charges `scope.owner-position-assumed`. A `CutPaste`, and a Base Feature whose result bodies no one component holds, name no component there and charge `scope.owner-unresolved`. A scope that names a component other than the root without a product definition takes the stored-frame group that holds every output body of the features of that component, and charges `scope.owner-unresolved`. A feature of the one bound component takes the root definition where the root instance names no other component, and `assembly.component-naming-space-unbound` names that assumption.

### DR-110. Version-4 rigid-group member locators

**Question.** What is the version-4 member-locator grammar, including construction-reference presence, transform form, and path-wrapper reference width?

**Known.** Rigid-group member references name records of type `2E3AC990-483D-4A55-8662-C064B976A957` with type version 4. The version-2, version-3, and version-5 member layouts are defined in `f3d.md` "Assembly operands".

**Need.** Exact envelope boundaries, reference widths, construction-null and identity/matrix selectors, backlinks, and counted-path closure for version 4.

**Conflict.** None.

**Note.** Unresolved member operands retain `assembly.joint-unprojected`. The group-scope prologue is defined in `f3d.md` "Assembly operands".

### DR-102. Repeated-target metadata and unresolved class-294/299 identities

**Question.** Which native identity does the first metadata UUID of a repeated-target placement name, and which namespace does the first identity GUID of an operand path admitted by class 294/299 name when its root occurrence key does not resolve?

**Known.** The placement stores two ordered LP-UTF16 UUIDs after its positive stored word. The second UUID is the occurrence key used by assembly operand paths in the source Design stream.

**Need.** An explicit join from the first metadata UUID to its native identity and containing namespace, and a document-identity join for unresolved class-294/299 paths.

**Conflict.** The second UUID's occurrence binding does not establish an identity domain for the first metadata UUID or the first class-294/299 identity GUID.

**Note.** UUID equality alone does not identify a namespace. An unresolved path admitted by class 294/299 remains native and its joint is refused with `assembly.joint-unprojected`. An ambiguous local occurrence key also refuses the joint with that loss; it does not state an external document.

### DR-103. Rigid-group member keys without occurrence carriers

**Question.** Which native relation selects the occurrence and liveness of a positive-count null-construction rigid-group member path whose root key has no local carrier or repeated-target placement carrier?

**Known.** Versions 2 and 3 admit null construction references with stored matrices or identity flags. The member locator has discriminator 2 and a complete counted path wrapper. A positive-count typed path retains its root occurrence key and identity suffix. A null construction reference also occurs with a concrete occurrence binding.

**Need.** A native relation must distinguish a current instance, an archived instance and an unresolved external instance. Controlled saves that delete, suppress and restore a grouped occurrence must establish that relation and the carrier join for a current instance.

**Conflict.** A null construction reference alone does not establish that a member is deleted or suppressed. A document identity does not select one repeated occurrence.

**Note.** The complete locator frame and ordered path remain native. A positive-count null-construction member path projects only with a concrete local occurrence carrier or placement carrier join. A member without that join contributes to `AssemblyJointUnprojected`.

### DR-82. Separate limit flags and the `SlideRest` owner

**Question.** Which of the two joint-record limit flag bytes enables the minimum and which the maximum, and does the 444-byte `As-built` form's `SlideRest` owner hold the joint-record rest value?

**Known.** `f3d.md` "**Joint freedoms.**" gives the slots, the codes, and the lanes. Both flags are `1` on a joint with a minimum and a maximum, and both are `0` on a joint without limits. A joint that is given only a minimum, or only a maximum, also stores both flags as `1` and the value `0` for the other limit, and both of its limits are enabled. A lane can store the flags `1 0`. The decoder states no range for a lane whose flags differ and keeps its flags and values as native options. The 444-byte `As-built` form adds `SlideMinimum`, `SlideMaximum`, and `SlideRest` owners at local ordinals four, five, and six. Where both a `SlideRest` owner and a joint-record rest value are stored, both are `0.0`, so the stored values do not show whether the owner holds the rest value.

**Need.** A save of a joint whose lane stores flags that differ, with the state of its minimum and of its maximum. An `As-built` slider with a nonzero rest value.

### DR-4242. Pin on an occurrence of a linked design

**Question.** Is an occurrence inside a linked design that a pin of the host design fixes also fixed in the linked design?

**Known.** `f3d.md` §3.1 "**Occurrence pins.**" gives the pin record and the occurrence it names. A pin whose path continues inside a linked design states its target on the pin feature and leaves the grounding that the linked design states, and `assembly.occurrence-pin-native` names the pin.

**Need.** A save of a host design with a pin on an occurrence of a linked design, with the application's grounding of every occurrence.

### DR-83. Attributed occurrence members

**Question.** What does the second byte before the occurrence ordinal of an attributed or a leading-flag local component occurrence store, and what does the marked record reference after the occurrence key of the attributed form store?

**Known.** `f3d.md` §3.1 "An attributed local component occurrence carries a counted attribute run and an occurrence key." gives the attributed frame, and "A leading-flag local component occurrence stores its identity flag before its GUIDs." gives the other form. In both forms the first byte before the ordinal is `isGroundToParent`, and the second byte is `0`. The reference of each attributed frame names a different record, and the named records increase in the order of the frames.

**Need.** A save whose second byte is nonzero. A controlled attributed occurrence must identify the marked source reference when its target has no type registration.

**Conflict.** None.

**Note.** The decoder reads an unregistered source as a component occurrence and reports `assembly.local-occurrence-source-unregistered`.

### DR-84. Occurrence identity lists of a typed path

**Question.** What do the occurrence identity lists after a typed occurrence path's identity GUIDs name?

**Known.** `f3d.md` "Assembly operands" gives the lists. The paths of several joints of one assembly can carry the same single list of two keys: a decimal occurrence key and an occurrence GUID that name two different local occurrences. The two occurrences differ from the joint's own operand pair. The paths of other joints of that assembly, and a path continuation, carry no lists. A list can also hold three or four occurrence GUIDs, and the leading keys of a list can equal the leading occurrence GUIDs of the path that stores it.

**Need.** A writer must know when to emit a list and which occurrences it names.

### XR-01. `neutronData` with a different GUID

**Question.** What does `neutronData` mean when its GUID is different from the `neutronRole` GUID?

**Known.** `f3d.md` §1.4 `RedirectionsStream.dat` states that `neutronData` is an independent property. It does not need to equal `neutronRole`. The decoder keeps the value as a note string.

**Need.** We must know the meaning to build the external reference in a neutral model.

### XR-02. Non-empty `ComponentReferenceData.json`

**Question.** Which member names occur in a non-empty `ComponentReferenceData.json` object? What does each member control?

**Known.** `f3d.md` §1.4 `ComponentReferenceData.json` states that the object is an open document. It keeps member names and values without a closed schema. The decoder checks the envelope and makes no neutral projection.

**Need.** We must know the member names and their meanings to build component references in a neutral model.

### XR-04. Additional typed occurrence-placement generations

**Question.** Does a type-admitted Component occurrence placement use the component-path, matrix and closing-reference envelope carried by CommonData, or a tagged-u32 closing run?

**Known.** `f3d.md` §1.4 "**Placement.**" requires primary-index type admission. The component-path carrier has its own CommonData type; it does not establish a Component placement envelope. The legacy placement's duplicate target references, source occurrence identity, metadata UUID and five-GUID tracking join are defined. The inline `GatedByParent` field belongs to a counted typed-property block.

**Need.** A primary indexed record registered to `CE2913AA-CFE0-4F04-9102-24424ED3BCFA` must close under either proposed additional envelope before that envelope can define a placement or a tagged field.

### DR-114. Body-container Fusion owners

**Question.** Does the component definition of the owner roster own the bodies of a Body container that names an owner record of type `074F9459-89C2-4B7D-8AB4-DCE67AE944FE`?

**Known.** `f3d.md` §3.1 "A paired or single untyped membership can name a Body-container owner record" gives the records and their references. A single membership and a paired membership can name such an owner. Each 126-byte owner record names its own Body container, sketch collection, and construction collection. The roles of its five control bytes and its two tracking references are not known. The roster and the component definition name each other. A document with no such container stores a roster that lists only the 67-byte record.

**Need.** A document that stores a body in such a container and has at least two component definitions, with the Fusion browser tree that shows the component of that body.

**Conflict.** None.

**Note.** Under the conditions that `f3d.md` §3.1 gives, the decoder gives the bodies to the component definition and charges `assembly.component-body-owner-roster-assumed`. A stream where such a container lists a body does not meet the condition that every registered container has a membership with registered targets, so a body-map pair that no list names stays in the current model.

### DR-116. Joint-placed identity occurrences of inserted designs

**Question.** Which native relation binds a joint to an inserted-design occurrence that stores the identity and has no component-path carrier that states its pose, and in which frame does that joint define the solved pose?

**Known.** `f3d.md` §1.4 "The matrix is a proper rigid motion." defines stored identity placement and the component-path world-pose carriers. A joint names an occurrence directly through an occurrence container, or names an inserted design through an external operand container, leaving the neutral tie unresolved; each distinct external document then accounts for at most one unnamed identity occurrence. The decoder counts these occurrences, reports `assembly.joint-placed-occurrence-unsolved`, and places them at the identity with the joint unsolved, except where an active rigid group's agreed frame (or majority frame under `assembly.rigid-group-majority-assumed`) derives `Occurrence.transform` from the member's stored locator and releases that loss. The decoder places root occurrences that have carriers of a nested design from those carriers, also when they store the identity placement, and removes them from the count. The root `As-built` scopes with a root operand path can name none of these occurrence identities. An identity occurrence can have no carrier; the occurrences inside it then keep one world pose in its insertion scope and in every captured position. A root display scene can store the solved pose of such an occurrence: for a fixed joint whose first operand path names an inserted identity occurrence and a child inside it, the scene's world matrices of all child occurrences equal the pose that the Assemble connector equation gives, with the operand frame in the child's space. The negated angle gives no match.

**Need.** An inserted design whose occurrence stores the identity, has no component-path carrier, and is placed by a joint, with the solved pose known, must name the binding relation (direct occurrence reference or external-document container) and the frame of the solved pose, before the decoder can place these occurrences from their joints.

**Note.** DR-113 covers solved placement without a bound assembly operand generally; this joint-to-occurrence binding is a separate question.

### DR-119. Entity-cluster component-ownership fallback

**Question.** When no admitted Body-container membership names a solved body, which entity cluster selects its component owner, and when does that selection disagree with the authored ownership?

**Known.** `f3d.md` §3.1 "The paired untyped Body-container membership" defines the admitted membership join. A solved body binding in the current model that no Body-container membership names, and to which no Body-presentation back reference gives an owner, takes entity-cluster component ownership, and the decoder reports `assembly.component-body-owner-fallback`. Owner-graph cycles and expansion-limit drops leave occurrences unplaced under `assembly.local-occurrence-owner-cycle` and `assembly.local-occurrence-expansion-limit`.

**Need.** Controlled saves that delete or omit Body-container memberships while holding entity clusters fixed must show which cluster the fallback selects and whether the selected owner matches the authored component.

**Note.** DR-75 defines the local occurrence carrier GUID; the validity of this fallback is a separate question.

### XR-05. F3Z member cycle, absence, and decode-failure paths

**Question.** Do the cycle, absence, and decode-failure losses exhaust the unresolvable member states of a multi-document merge?

**Known.** `f3d.md` §1.5 "XREF reference resolution is member-local and recursive." defines member-local recursive resolution. A member path that recurs in the active chain reports `xref.cycle` and stays unresolved. A member absent from the archive reports `xref.member-missing`. A present member that is not an F3D document member, that cannot be scanned, or that fails to decode is given up as an `archive-entry` part, and that give-up is the one report entry for every reference to the member. A member that cannot be scanned and whose entry the scan cannot give up reports `xref.member-undecoded` once, at scan time. The merge skips each reference to a given-up or unscannable member. Resource-limit failures return an error.

**Need.** A merge that must continue past each unresolvable member needs each such state mapped to its loss, so the mapping covers every unresolvable state and every skipped resolvable member.

**Note.** The occurrence keeps its placement while its member stays unresolved; the merge continues with the remaining members.


### DR-4065O. Joint scopes binding no motion record alongside unbound freedom entries

**Question.** Which link binds an unbound freedom-entry record to its joint scope when the scope binds no motion record through its adjacent joint record, or when two or more motion records bind to one scope?

**Known.** A Design stream can hold joint scopes that bind no motion record through the standard adjacent-index or self-reference rules while freedom-entry records exist in the same stream without a bound joint record. Separately, two or more motion records can bind to one joint scope. In both cases the decoder treats the joint as rigid (or keeps the motion of its joint kind).

**Need.** Controlled assembly saves with multiple non-rigid joints of different types and a save containing reordered or edited joints, comparing every joint scope reference, joint record index, and freedom-entry record backlink.

**Note.** Both fallback cases report `assembly.joint-motion-assumed-rigid`.

### DR-4684. Zero and sense of the motion values of a displaced joint

**Question.** From which position of the two connector frames, and in which sense, are the limits, the rest and the driven value of a joint measured?

**Known.** `f3d.md` "Assembly operands" gives the mate equation `C0 = C1 * T(X, Y, Z) * Rz(angle) * F`. For opposed frames without an offset, a driven rotation turns the second frame by its value, right-handed about the z axis of the first. An opposed slider whose range starts at zero can rest at its Z offset, outside the range measured from coincident frames, so its range is measured from the offset position. In the equation, a motion value that adds to the offset moves aligned frames in the opposite sense.

**Need.** A slider and a revolute joint with aligned frames, a nonzero offset on the free axis, two unequal limits and a driven value, saved with the parts at the driven position. A revolute joint with an X offset, saved at two angles, shows through which of the two origins its axis goes.

**Note.** The decoder states the limits and the rest as stored, without the offset and without a change of sign.

## 3. Material assets

### MA-04. Texture map-channel values

**Question.** Which integer namespaces do the map-channel and advanced UVW-source properties use, and which source values enable a numbered UV set?

**Known.** The texture schema defaults are `texture_MapChannel = 1`, `texture_MapChannel_ID_Advanced = 1`, and `texture_MapChannel_UVWSource_Advanced = 0`. The physical pair does not identify a unique logical assignment under MA-08. The 3ds Max `Texmap` API defines a source enum and a numbered channel contract for that API; it does not identify the serialized namespace of these F3D properties. Matching property names and defaults do not establish that identity.

**Need.** Producer documentation, a serializer trace, or a direct property-to-wire mapping must establish the F3D or Inventor namespace and its active-source rule. Controlled saves must vary the advanced channel and coordinate source separately, verify their values after reopen, and resolve the MA-08 member assignment before a neutral UV-set binding is asserted.

### MA-08. Omitted texture map-channel member

**Question.** Which member does a `TextureMap2dSchema` closure omit from its value block?

**Known.** `f3d.md` §3.2 "An `InstanceProperties` record opens with" defines four exact omission branches: `swatch`, `texture_MapChannel`, `texture_MapChannel_ID_Advanced`, and `texture_MapChannel_UVWSource_Advanced`. Each can retain the same physical pair and the same later boundaries. Only two preserve every schema default. A default mismatch does not exclude a physical layout. A terminal `version` omission can also consume a Bump Map record exactly, but changes the later property alignment and does not define a common suffix-preserving branch.

**Need.** Controlled producer saves must vary the advanced channel ID and UVW source, preserve and verify their logical values after reopen, and identify the serialized member through a writer trace or equivalent invariant. A nonempty `swatch` control must separate its length from the adjacent link flag. Changed bytes alone can reflect mirrored or private backing values. A writer must establish the logical-to-physical assignment before it changes the ambiguous region.

**Note.** The compatibility decoder selects advanced-ID omission. This selection is not proof of the physical omitted member. Neutral map-channel interpretation remains subject to MA-04.

### DR-904. Protein stream header words

**Question.** What do the two i32 words and the u32 word at bytes 4 through 15 of a Protein stream header record?

**Known.** `protein.md` §2 "`InstanceProperties.bin` and `DefinitionIteratorProperties.bin` start with" gives the values `-1`, `-1`, and `0`. Every stream holds consecutive records with no page outside a record (`protein.md` §3).

**Need.** A stream whose pages include a page outside every record, or a stream that a producer extended in place, to relate the words to page allocation.

### DR-905. Text of the Protein schema documents

**Question.** Which text do the nine schema documents of a Fusion Protein package hold, and does a reader take the property declarations from the package or from its own library schema of the same identifier and `SchemaVersion`?

**Known.** `protein.md` §8 "A schema document declares one schema" gives the schemas, their bases, `type` values, and `SchemaVersion` values. `protein.md` §9 "The tables below give each instance record's value block" gives every serialized property with its declaring schema and carrier. A schema document also declares non-serialized properties, labels, bounds, user-interface and implementation members. The text of a schema document is the same in every package that has its identifier and `SchemaVersion`.

**Need.** The declarations that a writer must emit beyond the serialized properties, so that a package with generated schema documents reads the same as one with library schema documents.

### DR-906. Second form of the appearance of a Base Feature body

**Question.** What selects the second form of the body's appearance and its twin in the Protein package of a Base Feature design?

**Known.** `protein.md` §9 "The Protein package of a Fusion Base Feature design" gives the common form: the twin has base asset identifier `PrismOpaque` and the definition `Opaque(R,G,B)`, and the appearance has the colour `(246, 246, 243)`. In the second form, the twin is a copy of the appearance aspect: base asset identifier `PrismMaterial-022_physmat_aspects:Prism-374`, `AssetLibID` `C1EEA57C-3F56-45FC-B8CB-A9EC46A9994C`, the aspect's values, and a definition record equal to the aspect's definition. The appearance then has `generic_diffuse` equal to the aspect's `opaque_albedo`, `generic_glossiness` `0.7015873193740845`, and `generic_reflectivity_at_0deg` `0.0529`. The other values of the body's appearance and twin, and the records of the physical material and its aspects, equal the common form. The packages of the second form share the physical-material identifier and the body-appearance identifier. `protein.md` §9 "An appearance and its twin carry one colour" gives the appearance pairs that a per-face assignment adds to a package of the second form: each pair has the common form with the colour of its face.

**Need.** The source property, for example a material or appearance setting of the design or of its template, that selects one form. A package of the common form with a per-face assignment, to show whether the form of an added pair follows the form of the body's appearance.

### DR-907. Join from an instance record to its definition record

**Question.** Which rule joins an instance record to its definition record when the definition's asset identifier differs from the instance's base asset identifier?

**Known.** `protein.md` §6 "`AssetData/AssetTableOfContents.bin` lists the instance records" pairs each instance record with one definition record by page index. In the package of `protein.md` §9 "The Protein package of a Fusion Base Feature design", the structural aspect has base asset identifier `PrismMaterial-022_physmat_aspects_1:StructuralPlastic-004` and definition asset identifier `StructuralPlastic-004`, the appearance aspect has base asset identifier `PrismMaterial-022_physmat_aspects:Prism-374` and definition asset identifier `Prism-374`, and the twin has base asset identifier `PrismOpaque` and definition asset identifier `Opaque(R,G,B)`. The physical material and the appearance have a base asset identifier equal to the definition asset identifier. The decoder (`crates/cadmpeg-codec-f3d/src/materials.rs`) joins an instance record to a definition through an asset identifier equal to the instance's base asset identifier. A schema-bearing instance joins through the pair `(asset identifier, schema identifier)` of `protein.md` §5 "A definition stream can repeat one asset identifier", and a schema-less instance joins when its asset identifier has one catalog schema. The joined definition supplies the schema identifier and the category, and repeats with differing categories supply no category.

**Conflict.** The equal-identifier join finds no definition for the two aspects and the twin, and the table of contents finds one for each.

**Need.** A decision whether the decoder joins through the table of contents when the package has one.

### DR-908. Members of other Fusion Protein packages

**Question.** Which rule gives the members of the Protein package of a Fusion design whose package differs from the package of a Base Feature design?

**Known.** `protein.md` §8 "The `.protein` member of a Fusion Base Feature design" gives the members of the package of a Base Feature design, in ZIP order. Other Fusion packages hold other member lists. Their `Schemas` folder adds schema documents, for example `PrismMetalSchema`, `PrismTransparentSchema`, `PrismLayeredSchema`, `StructuralMetalSchema`, `StructuralGenericSchema`, `ThermalCommonSchema`, `ThermalSolidSchema`, `BumpMapSchema`, `TextureMap2dSchema`, and `UnifiedBitmapSchema`, and can omit schema documents of the nine in §8. Some packages name the stream version member `AssetData/StreamVersionTable.inf`. Some packages add a `Resources` folder with `cnx.xml` and `core.xml`, and in it one folder per name of the form `{GUID}_Post2015`, with the suffix once or more, that holds `cnx.xml`, `core.xml`, and a `thumbnail` folder.

**Need.** The rule that selects the schema documents, the name of the stream version member, and the `Resources` members of a package, and the ZIP entry fields, text, and order of those members, so that a writer can emit the package of a design with other materials or appearances.

### DR-909. Separator of the `PrismMaterial-022` preview path

**Question.** What selects the separator `<s>` in the preview path of the `PrismMaterial-022` definition record?

**Known.** `protein.md` §9 "The table-of-contents entry of each instance names one definition record" gives the preview path `Mats<s>PrismOpaque<s>Presets<s>t_Prism-374.png`. The separator is `\` or `/`. Packages of the common form store either value. The packages of the second form (DR-906) store `\`.

**Need.** The producer state, for example the Fusion version or the material library that saved the design, that selects the separator.

### DR-1095. Order and sense of the Protein texture mapping

**Question.** In which order does Protein apply `UOffset`, `VOffset`, `UScale`, `VScale`, and `WAngle`, does `WAngle` turn the texture coordinates or the image, and in which sense?

**Known.** A bitmap record (`UnifiedBitmapSchema` or `BumpMapSchema`) can store the five values, with `WAngle` in degrees. `cadir-v11.md` §8 gives the formula of `TextureMap2d`: a scale of the coordinates, a counterclockwise rotation of them, and an offset.

**Need.** A bitmap with a nonzero offset, a scale that differs along the two axes, and an angle off the axes, with the displayed image.

**Note.** The decoder copies the values and marks each copy `inferred` (`crates/cadmpeg-protein/src/appearance.rs`). A mapping states only the properties that the record holds.


### DR-4065P. Precedence among multiple differing body-override appearance records

**Question.** When two or more body-override appearance records name the same body with different appearances, which stored field determines which override wins?

**Known.** `DR-1014` covers precedence between a body's material assignment and a single body-override appearance. When several body-override appearance records name one body with differing appearances, no stored priority or timestamp order is established. The decoder assumes the first override in decode order binds and skips later differing overrides.

**Need.** Controlled saves that assign one body-level appearance override, replace it with a second appearance, and toggle visibility or reassign material between overrides, comparing all body-override records for that body with the displayed appearance.

**Note.** Skipped differing overrides report `appearance.body-override-superseded`.

## 4. T-splines

### TS-05. Form selection-group scalar and flags

**Question.** What unit does the compact selection-group scalar use, what allocates its ordinal, what does the flag variant mean, and what selects the two- or three-byte flag block?

**Known.** `f3d.md` §3.1 "A compact counted selection envelope" defines the complete member run, repeated u32 ordinal, finite nonnegative f64 scalar, independent first tail reference, flag block, next-record reference, and owning-scope reference. The Form members are typed tracking records, as defined in §1.1.1. Counts alone do not identify cages.

**Need.** Controlled exports that vary evaluation time, operation order, and the relevant Boolean state must separate the scalar unit, ordinal allocation rule, flag meaning, and flag-width selector. A neutral Form writer also needs an explicit tracking-member-to-cage identity join.

### DR-645. Legacy sole-scope serializer membership and order

**Question.** Which native relations establish complete cage membership and order in the sole-scope legacy Form envelope?

**Known.** `f3d.md` §1.1.1 defines the legacy scope, cage group, metadata group, and serializer frames. An active serializer entry establishes its cage identity. The decoder assigns the active serializer set to the sole Form with `feature.form-legacy-serializer-membership-assumed` and reads serializer frame order with `feature.form-legacy-serializer-order-assumed`. Present resources without neutral cages retain incomplete membership.

**Need.** Controlled saves that vary session membership and cage order while retaining stale serializer records.

**Conflict.** None.

**Note.** Membership certainty and order certainty remain independent.

### DR-658. Conflicting and foreign Form reference joins

**Question.** Which Form cage belongs to a source slot when its body, serializer, tracking group or owned list carries conflicting type, owner, position or namespace evidence? What frames a sparse tracking run after an unreadable member?

**Known.** Form reference runs retain local, segment and document targets, inline and separate type claims, qualified asset text, foreign link data, nulls and source positions. A body surface joins a serializer through a compatible local target. Distinct source counts or positions can describe incompatible membership claims. An unreadable variable-width tracking member leaves subsequent slots unvisited. A matching fixed-slot envelope permits an independently retained alternative.

**Need.** Controlled saves that introduce a foreign component and vary each Form selection, body owner and serializer independently, with the producer's resolved cage membership and reference namespace recorded.

**Conflict.** A retained inline type can differ from the registered type of its local target. Separate source records can establish different positions or counts for a Form.

**Note.** `feature.form-reference-type-conflict`, `feature.form-foreign-reference-unresolved`, `feature.form-tracking-owner-conflict`, `feature.form-serializer-reference-unresolved` and `feature.form-membership-conflict` record the unresolved joins and membership claims. `feature.form-tracking-fixed-slots-assumed` records the alternative fixed-slot reading. `feature.form-tracking-run-unresolved` retains the decoded owner when the member count is unavailable or exceeds the frame. Compatible local sibling facts remain available.

### DR-325. Empty Form selection group

**Question.** What does a zero member count in a Form selection group mean for the cages committed by its scope?

**Known.** A Form scope can have version-0 Form selection groups whose owner reference names the scope and whose member count is `0`, with a 52- or 53-byte frame tail after the count, while no Form body record names the scope as owner and the scope has no cage list. Such a scope also references one Form result-owner record of type `493A89BA-E146-498D-9033-2783FE727AF4` at type version 1 or 2. In that form, the Design asset folder can hold one or more `.tsm` entries under `TSplines.BlobParts/`, each the archive entry of a Form serializer record that names the cage surface of a Form body record whose owner reference names another Form scope. The Design stream then names no cage for the scope. In a Form selection group whose owner reference stores an inline type, the u32 at the member-count position stores `0` independent of the number of Form body records that name the scope. An explicitly counted owned cage list establishes an empty cage sequence.

**Need.** Controlled saves of an edited Form session, in which a T-spline body is added and then deleted, that record the producer's list of the Form's bodies and compare it with the selection group, body records, and committed cages.

**Conflict.** None.

**Note.** The decoder applies the Form body-record cage join of the specification to a Form scope that no Form body record names. It reads the scope as owning no cage, with assumed certainty, and charges `feature.form-empty-membership-assumed` when all of these conditions are true:

1. Each Form body type registration has a supported version, module, and base type, and record indices that fit in a u32. Each Form body record has a reference run that is not null. No Form body record names the scope. Each non-null reference run of a Form body record has a local owner reference.
2. Each Form body record of another owner is registered only under the Form body type and has one non-null reference run. Its owner is a Form scope of the same stream with no more than one type registration, and the owner reference has no inline type that contradicts that registration. The run names a registered cage surface with no contradicting inline type. No two of these body records name the same surface.
3. The decoder reads no cage list or cage table of the scope through its reference table, and the scope has no more than one type registration.
4. Each Form serializer registration has type version 0 and a record index that fits in a u32.
5. Each Form serializer frame with a `TSpline.*.tsm` entry name that the decoder reads, through the registration of its record or through its class tag, is well formed and names a local record. Its record has no indexed header other than its primary header and the paired header that immediately follows it. No Form serializer record has more than one such frame, and each registered Form serializer record has one.
6. Each Form serializer frame of condition 5 names the registered cage surface in the reference run of a Form body record of another owner.
7. The scope references one or more Form selection groups and one other record. Each selection group is registered only under the Form selection-group type, at type version 0. The other record is registered only under the Form result-owner type `493A89BA-E146-498D-9033-2783FE727AF4`, at type version 1 or 2.
8. Each of these selection groups has one indexed frame. The frame stores ten zero bytes, an owner reference that has no inline type and names the scope, and a member run that declares zero members and leaves a 52- or 53-byte frame tail.
9. The container has a Design asset folder with one or more `.tsm` entries under its `TSplines.BlobParts/` folder. Each of these entries is the archive entry of exactly one Form serializer frame of condition 5. Its record is registered only under the Form serializer type, and the frame names a registered cage surface, with no contradicting inline type, in the reference run of a Form body record of another owner. No two of these entries name the same surface.
10. Each cage object of each cage list that the reference table of a Form scope in the same stream names reaches a class-457 cage surface record, and the owner reference of that record names another scope.

A Form scope that fails a condition keeps the membership that the other cage rules give.

### TS-06. Radial deleted-slot indices and nondefault sweep

**Question.** Does a radial operand address a raw program slot or a compact live-element index when its domain contains a deleted slot, and how does a nondefault sweep change the rotation?

**Known.** `f3d.md` §1.1.1 "In a domain with no deleted slots" defines the same-numbered neutral binding and selector-specific element domains. Raw-slot and compact-index predictions agree on all-live topology. An out-of-range operand supplies no discriminator. A raw pair remains retained when the predictions disagree. At sweep `1`, the forward and reverse rotation steps are `+2*pi/N` and `-2*pi/N`; the native sweep scalar remains separate.

**Need.** A producer-generated radial TSM must retain a deleted domain slot at `p` and map a live element with raw slot `q > p`. The raw-slot prediction is `q`; the compact-index prediction after one deletion is `q-1`. Saving must preserve the deleted slot to separate these predictions. A controlled radial export with a nondefault sweep must establish the sweep-to-angle rule.

**Note.** Pairs without a neutral correspondence report `tspline.radial-map-unresolved`.

### SM-02. Unfold controls and Refold association

**Question.** Which values of the Unfold control beside `0` exist, and does `1` unfold all bends? Which authored controls establish the settings-reference layout and the Refold source association?

**Known.** `f3d.md` §3.1 "The first group of an `Unfold` selects its bends" defines the two groups and control `0`. The projection reads control `1` as all bends with `feature.unfold-all-bends-flag-assumed`, and keeps another value as the native option `f3d:unfold_all_bends` with `feature.design-operand-omitted`. A settings primary can contain present input references before the rule. The rule index of the decoded settings record, whose owner reference names this Unfold, supplies the rule link. A unique registered rule target inside the bounded settings frame, whose closing local owner reference names this Unfold, supplies the rule link with `feature.unfold-settings-rule-reference-assumed` when no decoded settings record exists. The K factor of the owning settings rule supplies the neutral-axis factor; in a version-0 rule it carries `feature.unfold-material-scalar-factor-assumed`. The unique preceding typed Unfold in the same ordered GroupMode supplies the Refold source. A resolved source must be emitted earlier in the same stream. Missing or ambiguous source links, rule factors, prefixes, selections and control values retain neutral partial constructions with their specific unresolved or native-selection losses.

**Need.** Controlled edits of the all-bends setting and settings input presence, plus a group containing several Unfold operations, must establish these associations.

### SM-01. Bend stationary role and bend-line control bytes

**Question.** Which group of a Bend scope selects its stationary region, and what do the two control bytes of a bend-line record state?

**Known.** The control bytes of a bend-line record are `01 00`. The scope's ordered reference table contains construction groups, their members, and `BendAngle` owners. A role-`0x10` group carries a face selection. `BendRadius` parameters carry explicit radius overrides. The projection interprets the role-`0x10` group as the stationary face. `feature.bend-stationary-role-assumed` identifies the stationary reading. Missing angular definitions and unresolved rule radii carry `feature.design-operand-omitted`. Multiple explicit radii carry `feature.design-operand-omitted`. A `BendAngle` definition with an absent owner frame binds through its owner backlink and the preceding singleton role-`0x21` group/member pair. A scoped cached owner following that pair supplies radians when its definition is absent with `feature.design-operand-omitted`.

**Need.** A controlled Bend with a changed stationary region and a document-rule radius change, and one with its bend relief off.

**Note.** The decoder takes the angle of each line from its bend-line record. Where a scope has no bend-line records that read, or they disagree with the reference table, it takes the angle from the owner that follows the line group in the table and reports `feature.bend-line-owner-order-assumed`. The native record keeps the control bytes and the position of each line. The position is the `zone` of the neutral Bend; a Bend whose lines store different positions or a position above 2, or whose bend-line records do not read, has no zone and reports `feature.design-operand-omitted`.

### DR-4156. ConvertToSheetMetal faces, body and rule

**Question.** Is the second face of a `ConvertToSheetMetal` scope the one opposite the face that stays in place, at the sheet thickness? Which stored link names the body and the sheet-metal rule of the conversion? Which face stays in place when the point pick and the first face group select different faces?

**Known.** `f3d.md` §3.1 "A `ConvertToSheetMetal` scope turns a solid" gives the ordered references and the rule that a conversion makes. Optional slot 0 of the settings record of a later sheet-metal feature names the conversion scope. That settings record names the rule of the later feature, which can be a rule that the design took after the conversion.

**Need.** One design with two conversions of bodies of different thickness, with the second face and the rule of each body. One design whose sheet-metal rule changes between a conversion and a later flange, with the rule of the conversion after the change.

**Note.** The decoder keeps the second face in the source setting `f3d:convert_second_face` and leaves the body unread. It takes the face of the first group as the face that stays in place, and reports `feature.convert-face-order-assumed` when the point pick does not repeat its recipe. It takes the one rule whose name ends in `(Convert)` as the rule of the one conversion, states the thickness of that rule as the thickness of the conversion, and reports `feature.convert-rule-assumed`. Where the design holds several conversions or several such rules, the name of a rule does not read, or a settings record that names the conversion names another rule, it leaves the rule and the thickness unstated and reports `feature.design-operand-omitted`.

### DR-4618. Rip along an edge, and the closure types and alignments of a Corner Closure

**Question.** Which frame does a `Rip` scope of mode `2` store? Which closure types beside `1` does a `Corner Closure` scope store, where does it name the owner of an overlap, and what do the first word of its operation and the two bytes after its settings reference select? Which corner reliefs do shapes `0` and above `3` select, and what does the u32 before the shape state?

**Known.** `f3d.md` §3.1 "A `Rip` scope has type GUID" and "A `Corner Closure` scope closes the corner" define both frames for modes `1` and `3` and for closure type `1` with the default alignment. The word before the shape of a corner relief is `0`.

**Need.** One rip along an edge. Corner closures that differ from one another in the closure type, the overlap, the flip of the overlap, the alignment or the width alignment alone. Corner reliefs of a round shape and of no relief, and two that differ in their placement alone.

**Note.** A frame outside the two definitions stays a native feature. Other alignment controls report `feature.design-operand-omitted`. Another relief shape is the native relief `f3d:corner_relief` with its shape word and its size as native options.

### DR-160. EdgeFlange corner controls

**Question.** Which fields select corner relief and the corner gap for adjacent flange edges, and which field selects the miter in a scope before version 7?

**Known.** The two-edge distance form names two edge wrappers, two edge groups, two aggregate operands, and one settings record. The settings input mask can be zero. The operation contains one height and angle owner pair. `f3d.md` §3.1 defines the miter flag of version 7.

**Need.** Controlled changes to the corner relief and the corner gap with the same selected edges, and a scope before version 7 with and without mitered corners.

**Conflict.** None.

**Note.** The fixed edge list does not identify an independent field for the relief or the gap. `feature.design-operand-omitted` names the miter of a reference-framed scope of two or more edges that has no read miter flag.

### DR-161. Sheet-metal scope scalar before version 7

**Question.** What does the positive f64 at the `thickness_copy` layout slot of an `EdgeFlange` or `Hem` scope before version 7 represent?

**Known.** In a version-7 scope the slot copies the sheet thickness: it keeps `2 mm` under a rule of that thickness whose bend radius is `5 mm`, and the bend is built with `5 mm`. Before version 7 the slot is known with the value that both the thickness and the bend radius of its rule have.

**Need.** A scope before version 7 under a rule whose bend radius differs from its thickness.

**Conflict.** None.

**Note.** The decoder reads the slot as the thickness copy in every version, and reports `feature.sheet-metal-scope-scalar-not-thickness` where the value differs from the thickness of the rule. A Hem states the value as `f3d:hem_scope_scalar` where no rule thickness equals it, and a flange as `f3d:flange_scope_scalar` where neither a rule thickness nor its own bend radius states it. A version-7 `ContourFlange` that stores another value than its rule takes the thickness of the rule and keeps the copy as `f3d:contour_flange_thickness`. A flange that has no `BendRadius` parameter, no `BendRadius` override in its settings and no rule with a readable bend radius takes the slot as its radius with `feature.edge-flange-stored-radius-inside-assumed`.

### DR-117. Current mixed face and distance extent payload

**Question.** Which reference assignments and orientation fields define a first-side face termination with a second-side distance, and what do target options zero and two select?

**Known.** The current seven-slot prologue can carry direction two, first-side extent two, and a payload second-side extent one. Target option zero also occurs with a payload second-side extent one or two. Target option two occurs with a payload second-side extent two. The final zero word before the scope reference count does not identify the second-side termination. A solid new-body form with profile-plane start, target option zero, and extent pair `[2, 2]` can name the first and second role-`0x0000000500000000` groups in zero-based slots six and four. The groups each have one member and occur in side order in the scope table. The offset references in the payload name `Side1Offset` and `Side2Offset` owners. The decoder reads target options zero and two with the side terminations of target option one and reports `feature.extrude-target-option-assumed`.

**Need.** Controlled face-then-distance changes with both direction states and independent side tapers.

**Conflict.** None.

**Note.** The scope and ordered references remain native.

### DR-878. Split face-tool groups with alternative face recipes

**Question.** Which splitting surfaces do a role-`0x0000000900000000` group with multiple `[0, −1]` recipes and a single-member group with a `[0, 0]` recipe select?

**Known.** Each group member has a complete face-recipe frame and occupies its ordered scope-reference position. The decoder reads these members as splitting surfaces and reports `feature.split-body-face-tool-group-assumed`. A complete unique preceding-face reading projects the tool as a historical face selection. Other readings retain the native group.

**Need.** Controlled Split Body saves that distinguish the single-member terminal words and vary the number of splitting surfaces.

### DR-1075. Split tool group whose member selects a Sketch curve

**Question.** Which surface does a `Split` scope cut with when its role-`0x0000002100000000` tool group has one member that selects a Sketch curve?

**Known.** `f3d.md` §3.1 "A `Split` scope has two nonempty counted construction groups that partition its ordered references" gives the member form: the primary identity names one planar Sketch and the secondary identity names a curve in that Sketch. The member selects a Sketch entity. The projection direction has no separately decoded control. The most likely reading projects the curve along its Sketch normal and charges `feature.split-sketch-normal-assumed`.

**Need.** Saves of one Split Body whose tool is a Sketch line, an open Sketch spline, and a closed Sketch profile, each with the stored result bodies and the extension Boolean on and off.

**Conflict.** None.

**Note.** None.

### DR-118. Split tool face without a tool group

**Question.** Which tool does a `Split` scope select when reference zero is a direct face operand record instead of a counted tool group?

**Known.** The face operand has a complete `face_recipe_data` frame and an exact scope reference at reference zero.

**Need.** Controlled Split changes that select a face as the tool, with one and with several target bodies.

**Conflict.** None.

**Note.** The face operand record is validated as a frame. The Split operation keeps its existing projection rules.

### TS-08. T-spline sharp lists outside the settled form

**Question.** Does `100edges` list creases in a cage whose `end-conditions` value is not `SUBD_CREASES`? What does the limit surface do at a `100verts` vertex with zero or one crease edge?

**Known.** `f3d.md` §1.1.1 "Topology uses zero-based indices in record order" defines both lists under `SUBD_CREASES`. A `MULTIPLE_KNOTS` cage states sharp edges as zero knot intervals. The decoder reads each edge of `100edges` as a crease and each vertex of `100verts` as a corner in both forms.

**Need.** A `MULTIPLE_KNOTS` cage with a creased interior edge, with its stored limit B-rep. A `SUBD_CREASES` cage whose interior vertex is creased alone, with its stored limit B-rep.

**Note.** `tspline.sharp-list-assumed` reports the edges and vertices that take this reading.

### TS-07. T-spline cage decode-failure taxonomy

**Question.** Which cage program failures are malformed cages, and which are unsupported program generations?

**Known.** `f3d.md` §1.1.1 "A `TSplines.BlobParts/*.tsm` entry is a UTF-8" defines the cage program. A cage entry that fails to parse transfers no surface. The decoder gives up the entry as an `archive-entry` part with `record.undecoded`, and the loss carries the error. Untyped records and unresolved radial pairs have their own losses and remain outside this item.

**Need.** Cage entries that fail at each program stage must show which failures break the program grammar.

**Note.** This item is minor: the B-rep stream retains the committed face geometry of an undecoded cage.

### DR-121. Emboss controls and extended selections

**Question.** What do the Emboss control words and native pairs select for profile direction, tangent chaining, auxiliary selections, and contour membership? How do the placement values map to the neutral Emboss operation?

**Known.** The prefix has one or two control words, a counted run of native pairs, four scalar-owner links, two selection-group links, an auxiliary-group link, and the common ordered reference table. The table indices are in increasing order; prefix references bind by record identity. A sketch entity link identifies a Sketch but does not identify its selected contours. The native tool maps positive Depth to emboss and negative Depth to deboss ([Emboss reference](https://help.autodesk.com/cloudhelp/ENU/Fusion-Model/files/SLD-REF-EMBOSS.htm)).

**Need.** Controlled exports that change profile direction, tangent chaining, auxiliary selection, contour membership, and each placement value independently; complete operand frames for the extended reference table.

**Conflict.** None.

**Note.** Project a neutral Emboss from each independently decoded scope. CADIR v11 carries ordered profile picks and a face set. Resolve profile regions and face members through the shared selection reader. An entity link alone leaves contour membership unresolved. CADIR v11 Emboss has mapping and direction fields but has no placement transform for horizontal distance, vertical distance, and rotation. Prefer the parameter bound to the named scalar owner, also when its source kind names another role, charging `feature.emboss-scalar-owner-assumed` for the conflicting label. A unique parameter with the corresponding source kind that no other scalar owner holds remains an independent reading when that association is unresolved, charging `feature.emboss-scalar-owner-assumed`. Report a role with more than one such parameter as unstated, without a binding. Map a nonzero signed Depth to Emboss or Deboss (`EmbossEffect::Engrave` when negative) by sign, charging `feature.emboss-depth-sign-assumed` while control fields remain unassigned. A scope with an admitted prefix charges `feature.emboss-controls-native`, and one without charges `feature.emboss-prefix-unparsed`. A projected Emboss counts in `feature.scope-payload-uninterpreted` unless it states its profile, its face, and a signed Depth. An Emboss scope without a timeline position counts there too, and a positioned scope without a projected feature counts in `feature.scope-unprojected`. Keep zero, missing, ambiguous, and invalid Depth values in an unresolved material mode. Retain unresolved profile and target links in native selections. Retain horizontal, vertical, and rotation parameters as native source properties and neutral parameters while their placement mapping remains unresolved.

### DR-120. Align operand roles and motion

**Question.** Does a form-four Align constructor matrix state the complete relative motion of its selected body group? What do its leading scalar, nullable reference slots, unsigned codes, auxiliary scope references, and omitted-matrix marker control? Which alignment geometry do the role-`0x0000000500000000` construction groups of the scope select? What do the codes and marked words of the eight-word constructor control?

**Known.** The Align prefix contains two references, an unsigned code, and a zero GUID. The references join to the ordered scope table. The compact and extended forms differ by one u32 word of value 1. The first reference selects the constructor. A version-two or version-three rigid-transform constructor stores source form four, a leading scalar, six nullable references, two unsigned codes, and a matrix-presence marker (`f3d.md` §3.1). Its row-major matrix has an orthonormal basis, a homogeneous final row, and translation in centimetres. The second prefix reference names the role-`0x0000000400000000` whole-body construction group at scope-reference ordinal zero. A one matrix-presence marker omits sixteen scalars and retains the common tail. The eight-word constructor form retains its marked words, codes, matrix scalars, separate scalar, and two scope back-references.

**Need.** Controlled Align exports that change object selection, source and target frames, reversal, and angle independently. An Align save that aligns one body to another supplies a body-alignment recipe.

**Conflict.** The stored matrix can describe a solved frame or a relative motion.

**Note.** Apply the form-four matrix to the selected body group with `feature.align-motion-assumed`. Treat an omitted matrix as identity with `feature.align-identity-assumed`. A scope with zero or several matching body groups projects an unresolved body selection with `feature.align-operands-unresolved`. Preserve the constructor fields and scope references natively. An unsupported motion reports `feature.native-value-omitted`.

### DR-144. Flag bytes of the discriminated parameter expression trailers

**Question.** What do the first three of the five flag bytes in the nine-byte and ten-byte expression trailers of a discriminated parameter frame state, and which of them is the driven flag? What does the first flag byte of the wide expression trailer state? What does the detached flag of a parameter with a registered owner record state?

**Known.** `f3d.md` §3.1 "The form of an indexed parameter record follows the version of its type" gives both trailers. Each ends with five flag bytes, each `0` or `1`; the fourth is the detached flag, and the last is the document flag. The five flag bytes correspond position by position to the five-byte expression trailers of the version-5 compact forms: at each flag byte that a nine-byte or ten-byte trailer sets, parameters of the same source kinds set the same byte of the version-5 trailer. The first flag byte is set on some `TangencyWeight` feature inputs and on no other parameter. The first byte of the version-5 trailer, the opaque flag of the compact owned trailer, is set on some `TangencyWeight` parameters and on some driving dimension parameters. The second byte of the version-5 trailer is the driven flag of the compact owned trailer, and it is set exactly on the parameters of dimensions whose frame stores style byte `1`. The reading of this item is that the second flag byte is the driven flag. No nine-byte or ten-byte trailer sets the second or the third flag byte, and no Design stream with these trailers holds a dimension frame with style byte `1`. In the nine-byte trailer the first four flag bytes are zero, and every parameter with a null owner reference sets its document flag. The null-owner dimension parameters of the ten-byte trailer clear it. The wide expression trailer stores a flag byte before its driven flag. It is set on `TangencyWeight` and other feature inputs that have an owner, and on no dimension parameter. This is the first flag byte of the shorter trailers by the parameters that set it, with the driven flag directly after it in the wide trailer. Every frame with a set flag byte has the same remaining grammar as a frame with zero flag bytes. The decoder reads the second flag byte of a parameter that is not a document parameter as its driven flag and reports `parameter.driven-flag-assumed` for each stream with a decoded parameter that sets it. It keeps the first and the third flag byte, also those of the wide trailer, unprojected and reports `parameter.trailer-flag-uninterpreted` for each stream with a decoded parameter that sets one of them, or that sets the detached flag and has a registered owner record.

**Need.** A writer of a driven dimension's parameter in either trailer must set the driven flag. The parameter of a dimension frame with style byte `1`, in a stream whose parameters use the nine-byte or ten-byte trailer, would settle its position.

**Conflict.** The comment expression trailer is the driven flag, a zero byte, the favorite flag, a zero byte, and the document flag, and the last five bytes of the wide expression trailer are the driven flag, a zero byte, the favorite flag, the detached flag, and the document flag. If the five flag bytes align with them, the first flag byte is the driven flag and the third is the favorite flag. Under that alignment the `TangencyWeight` feature inputs that set the first flag byte are driven, but the wide trailer stores the flag byte of these parameters before its driven flag.

### DR-1007. Header flag of a discriminated parameter record

**Question.** What does the header flag state in a parameter that no sheet-metal rule record names, and what sets the byte at the same offset of a compact document parameter?

**Known.** `f3d.md` §3.1 "The form of an indexed parameter record follows the version of its type" places the flag in the discriminated form and gives its meaning in a parameter that a rule names. A parameter that sets it is a `Thickness` parameter with the null owner, a ten-byte or a wide expression trailer of zero bytes, and an empty text value. A sheet-metal rule record, type `B42ED662-8999-4C1B-A744-759D1D446D55`, references each parameter that sets the flag and no parameter that clears it. A `Thickness` parameter that a timeline item owns clears the flag. The compact forms store a byte at the same offset, the eleventh of their fifteen zero bytes. It is `1` in each `Thickness` parameter that a rule record references. It is also `1` in some document parameters that an occurrence-source record of type `8ACBA2E5-5A4C-4438-8351-276DE96E6982` references, and `0` in other document parameters that such a record references. A frame that sets the byte closes the grammar of its form with the byte read as `0`.

**Need.** A discriminated parameter that sets the flag in a stream with no rule record that references it, or the stored property that separates the compact document parameters that set the byte from those that clear it.

**Note.** The decoder reads the flag in the discriminated form, keeps it unprojected, and reports `parameter.header-flag-uninterpreted` for each Design stream with a decoded parameter that sets it and that no rule record names.

### DR-4772. Tag after an operand ordinal of a face recipe

**Question.** What does the tag after a prefix-operand ordinal of a face-recipe node select, and does it restrict the faces that the operand names?

**Known.** `f3d.md` §3.1 "One tag follows each prefix-operand ordinal that names a face in a face node" gives the positions of the tag and its values `-1`, `0`, and `1`. In one recipe, each use of an operand has the same tag. An operand with the tag `0` or `1` has a name with a negative Design reference.

**Need.** Saves of one face pick, before and after a feature that splits, trims or copies the picked face and each neighbour face, with the tag of each operand and the face tags of the input state.

**Conflict.** None.

**Note.** The decoder reads the same operand faces for each tag.

### DR-222. `MoveFace` and `OffsetFaces` member recipes that resolve no face

**Question.** Which face does a `MoveFace` or `OffsetFaces` bounded-face member select when the `DeleteFace` bounded-face rule resolves no unique face for its recipe?

**Known.** A member selects the face that its bounded-face recipe resolves in the input state (`f3d.md`, "The members of a `MoveFace` or `OffsetFaces` group also state the selection"). A face that the operation leaves unchanged while it changes other faces is not the selection. The rule resolves nothing for a member with a node whose structure matches no recipe-structure form, a positive program header that differs from the node count, or node ordinals beyond the prefix operands.

**Need.** The grammar of these node forms.

**Conflict.** None.

**Note.** Keep the group as the native selection.

### DR-223. `Shell` removed faces that the transition leaves open

**Question.** Which faces does a `Shell` removed-face group select when its bounded-face decoding is incomplete and the transition has cone, sphere, torus or spline faces, competing wall correspondences, or unequal or skin walls?

**Known.** A complete counted bounded-face program selects the unique input face with a boundary loop that matches every node. The recipe faces are the removed faces. For a group whose recipes do not resolve, the wall comparison selects the changed faces without a wall when their count equals the distinct member count and every changed face has a row to compare. Cone, sphere, torus and spline faces require other carrier comparisons. A kept face whose wall merges with another face and a removed face with an unrelated face at the wall offset can change the wall-derived membership while preserving its count.

**Need.** The remaining bounded-face node forms and wall comparisons for the other surface families.

**Conflict.** None.

**Note.** `feature.shell-removed-faces-assumed` names differing recipe and wall-derived face sets and retains the recipe faces. Keep a group native when both its recipes and wall comparison are unresolved. Unequal inside and outside offsets project as a neutral Shell with `BothSides` and absent total thickness. The design states both offsets.

### DR-3805. `Shell` scopes with several removed-face groups

**Question.** Does a `Shell` scope store more than one role-`0x0000001000000000` construction group that has members, and which faces does the shell remove when it does?

**Known.** A `Shell` scope with one role-`0x0000001000000000` group that has members removes the faces of that group. A `Shell` scope with a role-`0x0000000400000000` group and no role-`0x0000001000000000` group that has members removes no face. A `Shell` that removes two faces with no common edge stores both faces in one role-`0x0000001000000000` group. The decoder leaves the removed faces of a scope with several such groups unread and charges `feature.design-operand-omitted`.

**Need.** A save whose `Shell` scope stores more than one role-`0x0000001000000000` group, read back with its removed faces.

**Conflict.** None.

**Note.** Keep the empty removed-face selection for the closed shell only.

### DR-126. Auxiliary references of a Move scope

**Question.** How do the ordered references beyond the body group, its members, and the transform record affect the motion of a `Move` scope?

**Known.** `f3d.md` §3.1 defines the marked transform in the marker-zero, marker-one, and inline-typed prologues. The decoder applies the stored matrix to the group's whole bodies. `f3d.md` §3.1 identifies the translation-distance owners of a form-0 scope and the angle owner of a form-1 scope. The decoder identifies these owners among the scope's reference members by scope and local ordinal and classifies them when their values agree with the matrix. With no prefix or code words `0, 0`, each distance equals its translation component. With code words `0, 1`, the distance vector has the length of the translation. Other code words leave the owners unclassified. The angle owner agrees when its angle modulo a full turn equals the matrix rotation angle or the full turn minus that angle. It records `feature.move-scope-references-assumed` with the remaining auxiliary reference indices and names identified owners whose values disagree with the matrix. A form-2 transform also records `feature.move-transform-references-assumed` for its four construction references (DR-375).

**Need.** Controlled saves that change the rotation axis, the point-to-point source and target constructions, and other auxiliary selections independently while preserving the stored matrix.

**Conflict.** None.

**Note.** The auxiliary references are assumed to leave the stored motion unchanged.

### DR-306. Marked Move transform records outside the rigid-transform rules

**Question.** What do the leading scalar, nullable reference slots, unsigned prefix codes other than the form-0 `Move` code words `0, 1`, source forms four and six, and omitted-matrix marker of a rigid-transform record control, and what does a transform record that the marked reference of a `Move`, `Modify`, or `MoveFace` scope selects store when its class type is not the rigid-transform type, its frame is not a length of its type version, or its form word is not the form word of its frame length?

**Known.** `f3d.md` §3.1 "`Move` scopes with a fixed transform frame" gives the rigid-transform type, the form word of each frame length of type versions 2 and 3, and the marked reference that selects the transform record. A marked reference selects a 256-byte record with form word `5`, the zero run, and a rigid matrix at offset 48. The decoder keeps the matrix of each marked record with a finite leading scalar, six nullable reference slots, two unsigned code words, and source form `0`, `1`, `2`, `4`, `5`, or `6`. When several frames of the marked record hold a readable matrix, the decoder takes the one frame that keeps the rigid-transform rules, then the one frame of a rigid-transform class, and reports `feature.move-transform-assumed` for this choice; two frames of the same standing leave the scope without a motion. Zero leading scalar and first two null slots reduce this prefix to the four-slot form. A form-2 `Move` with null reference slots retains its matrix and option words when its scope prologue has the marked transform reference and body-group reference, charging `feature.move-transform-prefix-assumed`; `MoveFace`, `Modify`, and unmarked searches still require all four slots (`f3d.md` §3.1). `Move` and `Modify` scopes record `feature.move-transform-assumed` with each fixed-frame rule that the record breaks, and `MoveFace` scopes with each frame-length or form-word rule. A nonzero leading scalar, present leading references, partially populated remaining reference run, or nonzero code words other than the form-0 `Move` code words `0, 1` of `f3d.md` §3.1 project with `feature.move-transform-prefix-assumed`. Forms four and six project with `feature.move-transform-mode-assumed`. These fields are assumed to leave the stored matrix motion unchanged. The native operation retains the scalar, references, inline type GUIDs, code words, and matrix-omission flag. A one matrix-presence marker omits 128 matrix bytes and preserves the common tail. Form four, and form five with zero scalar, null references and zero codes, admit identity from a 77-, 78-, or 80-byte tail with `feature.move-transform-identity-assumed`; §3.1 gives the 128-byte version-3 omitted-matrix frame of the 80-byte tail.

**Need.** `Move` saves that set a nonzero leading scalar or a code word other than the form-0 `0, 1`, each recording the frame length and the bytes from offset 11 to the matrix.

**Conflict.** None.

### DR-400. Plane-frame record of a plane selection

**Question.** Which fields of the record that an entity-selection member's trailing reference names state the selected plane's frame, and does every plane selection store one? Which record binds the primary identity of a Revolve plane target to its `WorkPlane` scope, and which record binds the identity of an Extrude or a Hole plane when the record of that identity does not reference the scope?

**Known.** The trailing reference of an entity-selection member that selects a plane names a record with type GUID `CC54ECAD-6DE8-4DE1-803D-BBE0E751975B`. The record stores the plane origin in centimetres and the unit u and v axes, each as three f64 values. A selection of the XY, XZ, or YZ origin plane stores the canonical origin-plane frame, and a `WorkPlane` selection stores the columns of the `WorkPlane` matrix. `f3d.md` §3.1 "A one-member `Extrude` termination group" gives the constructed plane entity that binds the identity `p` of an Extrude or a Hole target to the `WorkPlane` scope at record `p + 1`. When the record `p` does not reference that scope, the decoder reads the `WorkPlane` scope at record `p + 1` with `feature.revolve-plane-work-plane-assumed`. It does the same for a version-`1` plane entity whose collection reference follows the upper display corner directly, without a Design entity ID; the ordinal, the five zero bytes, and the reference of record `p + 1` follow that collection reference. The decoder takes an origin plane's frame from the canonical table by ordinal and does not read or compare the record. It states the frame of a Draft origin plane, and of a Revolve origin-plane or `WorkPlane` target, only when the scope's Design stream binds one component. It states the frame of a Mirror origin plane also for an origin of another component: through the relative placement of the plane group (`f3d.md` §3.1 "A Design Mirror scope"), and without one in the frame of the Mirror's own component, with `feature.mirror-origin-plane-frame-assumed`. It reads a Mirror `WorkPlane` in the same way, with `feature.mirror-work-plane-frame-assumed` where the plane group names two locators and no readable placement. A Revolve target with no face-recipe member and one primary identity `p` that the Design type table rules out as an origin entity, and with exactly one `WorkPlane` scope at record `p + 1`, is read as that plane with `feature.revolve-plane-work-plane-assumed`.

**Need.** Saves with an angled `WorkPlane`, a `WorkPlane` moved after the selecting feature, and an origin plane of a non-root component, to type the remaining bytes of the record and its refresh rule.

**Conflict.** None.

**Note.** Draft and Revolve plane targets use the same selection member.

### DR-401. MoveFace matrix interpretation and unclassified references

**Question.** How do unclassified references and prefix fields affect the marked MoveFace matrix, and which transform families occur when registration is unavailable?

**Known.** `f3d.md` §3.1 defines the marked references and counted table. The decoder prefers a unique frame registered as rigid-transform GUID `84E6245F-1CDC-4FB8-8048-163A85FAD3F0`, version `2`. With no version-2 frame, it takes a unique version-3 frame and prefers a frame that keeps the version-3 frame-length and form-word rules. A version-3 frame without the rigid-transform grammar reports `feature.move-face-type-conflict` when no other frame is admitted. It excludes positively conflicting registrations and reports `feature.move-face-type-conflict` when they leave the marked record without an admitted candidate. With no admitted registered frame, a unique framed candidate whose registration is unavailable keeps its motion with `feature.move-face-type-assumed`. Two admitted candidates within the preferred category remain ambiguous. Nonzero scope prefix fields keep marked motion with `feature.move-face-prologue-assumed`. The decoder reads the row-major matrix as stated in `f3d.md` §3.1, with its translation converted from centimetres to millimetres, and reports `feature.move-face-matrix-assumed` with each projected matrix. A linear block equal to the identity states a translation by the translation column. A linear block that is a proper rotation with a translation orthogonal to its axis states a rotation about the axis line through the one point the transform leaves fixed. Any other orientation-preserving matrix states one affine motion. A matrix that reverses orientation states no motion and leaves the design-layer motion unread. The design layer states the motion as one transformation step with the composed matrix. The complete ordered table, transform coefficients, prefix references and source prologue remain retained. References outside a bound group/member run and the transform remain unclassified; an unresolved selection leaves the entire table unclassified. Each unresolved table and each bound table with surplus references carries `feature.move-face-scope-references-assumed`. Form-two construction references retain the separate assumption in DR-375, and other transform-prefix fields retain DR-306.

**Need.** Controlled native saves that vary one pivot, construction point, selection, occurrence frame or move definition, joined through registered target identities, matrix coefficients and before/after geometry.

**Conflict.** Public move API semantics permit arbitrary translation and orientation and use centimetres for database lengths. These facts leave the reference roles unresolved.

**Note.** The most likely reading treats the matrix as evaluated face motion and the unclassified references as its construction history. Missing source and definition records preserve each decoded motion under the named assumptions. Historical face binding compares changed plane and cylinder rows under the complete projected motion, including small linear components retained by the transform law.

### DR-402. MoveFace motion with an unresolved face group

**Question.** Which face selection does a MoveFace scope name when its marked group cannot bind one complete ordered face-member run?

**Known.** The decoder retains the marked motion with a scope-native face selection when the group mark, role, identity, ordinal or member run is unresolved, or the transform is missing or repeated in the ordered table. It reports `feature.design-operand-omitted`. Repeated table values name one transform record. A bound group retains its native identity for the historical face-recipe rule in DR-222. A bound group whose transitions and member recipes select no face keeps its native selection and reports `feature.move-face-selection-unbound` with the counts of updated, moved, cone, unchanged-cylinder and deleted faces. Matrix interpretation and unclassified-reference assumptions in DR-401 also apply when the selection is unresolved.

**Need.** A group grammar and membership proof for each unresolved native selection form.

**Conflict.** None.

**Note.** A table inconsistency leaves the independently decoded transform intact.

### DR-375. References of a form-2 rigid-transform record

**Question.** What do the four marked references of a 293-byte form-2 rigid-transform record name, and do they change the motion that its matrix stores?

**Known.** `f3d.md` §3.1 "`Move` scopes with a fixed transform frame" gives the 293-byte frame: four marked references, form word `2`, and a rigid matrix at offset 88. The inline-typed spelling has four 51-byte references and its matrix at offset 248. The decoder projects the matrix as the motion of the `Move`, `Modify`, or `MoveFace` scope that selects the record, recording `feature.move-transform-references-assumed` when all four references are present and `feature.move-transform-prefix-assumed` for a partial form-2 `Move` (`f3d.md` §3.1).

**Need.** Controlled saves of one `Move` that use point-to-point and other reference-based motion types, each recording the records that the four references name.

**Conflict.** None.

### DR-374. `Modify` body groups that the prologue does not name

**Question.** What do the first `N` body groups of a `Modify` scope's ordered reference table select, and how do they differ from the `N` groups that the prologue names?

**Known.** `f3d.md` §3.1 "A `Modify` scope moves whole bodies by one rigid transform" gives the prologue, the `2N` single-member body groups, and the last `N` groups that the prologue names. The decoder projects a `MoveBody` of the bodies of the named groups with the motion of the transform record, and records `feature.modify-unlisted-groups-assumed` with the unnamed groups. It records `feature.modify-table-assumed` with each table position of the `2N`-group run that is not a single-member body group followed by its member, and `feature.modify-state-assumed` when the scope commits a current history state. A `Modify` scope that has no complete named body group stays native.

**Need.** Controlled saves of one `Modify` that move one body and then two bodies, and a save that selects a different body after the first selection, each recording the member records of all `2N` groups.

**Conflict.** None.

### DR-224. `Fillet` edges that the transition leaves open

**Question.** Which edges does a constant-radius `Fillet` group select when its transition inserts a blend without a cylinder or torus row, a blend with no replaced edge or with two, two groups with one radius, or more replaced edges than the group has distinct members? Can a rounded edge keep its slot?

**Known.** The specification states the edges from the blend faces of the transition when every new carrier is a cylinder or torus blend. A sphere, spline, or variable blend has no spine row. A tangent chain rounds more edges than the group has members. A historical partial selection can name an edge that the transition keeps. The covering rule takes every other shared edge that the transition deletes as consumed by the blend. When a fillet between planes passes a parallel edge 1.5 mm from the rounded corner, the supports share both edges, the rounded edge covers the extent, and the consumed edge covers half of it.

**Need.** Controls that fillet a corner of three rounded edges and an edge between curved faces, controls that show whether a selected edge can keep its slot, and controls whose blend consumes a parallel edge between curved supports or along the whole blend.

**Conflict.** None.

**Note.** Keep the operand proofs for these groups.

### DR-1182. `Fillet` and `Chamfer` scopes whose transition changes no face

**Question.** Which edges does a `Fillet` or `Chamfer` scope select when its bound history transition inserts no face and deletes no edge?

**Known.** A scope without a history state, and a scope whose state equals its preceding state, has no transition. A scope can bind a transition that updates one edge and inserts no face. No edge recipe of such a scope has a deleted edge to select. Most prefix references of those recipes name no face of the preceding topology.

**Need.** A controlled save of a `Fillet` that fails to compute after an upstream edit removes a selected edge, saved with the failed feature unsuppressed. Its scope tail flags and history state compared with those of a computed `Fillet`, and the timeline health state of the failed feature.

**Conflict.** None.

**Note.** The decoder leaves the picks of such a scope without edge witnesses.

### DR-653. `Chamfer` edges on bevel faces without a plane carrier

**Question.** Which edges does a `Chamfer` group select when its transition inserts a bevel face on a carrier without a plane row, such as the bevel of an edge between a plane and a cylinder?

**Known.** The specification states the edges from the bevel faces of the transition when every new carrier is a plane and both supports of each bevel are planes. A chamfer along a chain that crosses a cylinder inserts bevel faces whose carriers have no plane row. The history rows of a cone carrier state an axis line and no half-angle.

**Need.** The history rows of a controlled chamfer on the edge between a plane and a cylinder with two distances, and the row that states the half-angle or the apex of the bevel cone.

**Conflict.** None.

**Note.** Keep the operand proofs for these groups.

Bounded-face Chamfer members are tracked in DR-481.

### DR-390. Fillet set flag of the compact form and compact flag run

**Question.** Does the flag byte of the compact fillet set form encode tangent chain, does that form store curvature continuity, and what do the flag byte after the zero byte of the current flag run and the compact flag-run form encode?

**Known.** `f3d.md` §3.1 "A parameter-owned `Fillet` scope names its fillet sets in a prefix" gives their positions and admitted values. The decoder stores the flag of the compact form as the set's `tangent_chain`, reads no curvature continuity in that form, and stores `rolling_ball_corner = true` for the compact flag run, whose first byte is `01`. The decoder admits the compact run `01 01`; a compact frame can store `01 00` in its place. The byte after the compact run's `01 01` is zero. The byte after the flag byte of the current flag run is also zero. The decoder does not read a nonzero value there and reports `feature.fillet-padding-assumed`. The flag byte of the current flag run is `0` or `1`, and sets with tangent chain on and off occur with `1`. The decoder reads the same list for both values and reports `feature.fillet-run-flag-unread` for `0`.

**Need.** Compact Fillet saves with tangent chain off, with curvature continuity, and with setback corners. Two saves of one Fillet that differ only in the flag byte of the current flag run.

**Conflict.** None.

### DR-4212. Fillet sets of faces, rules, and full rounds

**Question.** Which stored relation names the faces of a Fillet set with a null edge-group reference, and what do the fields of the rule and full-round set records store?

**Known.** `f3d.md` §3.1 "A parameter-owned `Fillet` scope names its fillet sets in a prefix" gives the prefix, the group count, and the current set form with its nullable edge-group reference. A constant set of selected faces is the 87-byte current form: the constant-radius flag at offset 23, the tangent-chain flag at offset 26, a null edge-group reference at offset 29, the `Radius` owner reference at offset 53, the set ordinal at offset 68, and the `TangencyWeight` owner reference at offset 72. A list of one edge set and one face set has group count `1`. A rule Fillet has compatibility word `1` and one 87-byte set record: the byte at offset 27 is `1`, marked references start at offsets 52 and 63, the u32 at offset 74 is `1` for a rule between two face selections and `2` for the other rules, and the u32 at offset 83 is `1` for fillets, `2` for rounds, and `3` for both. A full round has compatibility word `2` and one 77-byte set record, whose marked reference at offset 51 names its group. The other bytes of these records are zero.

**Need.** A Fillet of one selected face, with the record that names the face. A rule Fillet with tangent chain and with curvature continuity, and a full round with each of its settings changed.

**Note.** The decoder admits a set list only when each set names an edge group and has one of the forms of `f3d.md`. Another list stays native with `feature.fillet-set-list-native`, and the design layer pairs the parameters with the groups by order.

### DR-4212A. Curvature-continuity flag of a two-offset Fillet set

**Question.** Which value of the curvature-continuity byte of a two-offset set states curvature continuity, and which section does each value give?

**Known.** `f3d.md` §3.1 "The current set form stores ten zero bytes" gives the byte at offset 25. Two-offset sets store `0` or `1` there. Sets that differ only in this byte give the same solid. The Fusion API returns curvature continuity for `1` and tangent continuity for `0`. A set created through the API with curvature continuity stores `0`, and one created with tangent continuity stores `1`.

**Need.** The continuity that the Fillet dialog shows for a two-offset set with each value, and a two-offset set whose section is curvature continuous.

**Note.** The decoder states no section profile for a two-offset set and charges `feature.fillet-set-flag-assumed` for each value. The native record keeps the byte.

### DR-460. Chamfer set flag of class version 0, entry run, and auxiliary record

**Question.** Does the one flag byte of a chamfer set of class version 0 encode tangent chain or distance reversal? What does the entry run of a chamfer set count when a set has fewer entries than its edge group has members? What do the entry keys identify, and what do the flag byte before the entry count, the zero byte that ends each entry, and the auxiliary record encode? When does a scope store no entries, and when does a set of such a scope store its position as its set number? Which layout does another version of the scope class, the set class, or the item base type have, or another combination of these versions? Does the rolled-back flag of a set, or the no-result flag of a set with entries, change the set? Which records do the sets of a scope with fixed scalar lanes name as owners? Which specification has a group that no set names, or a group whose set names a record that is no scalar of the scope? Which group does a set name whose edge-group reference is null and whose other group has no face role? Is the `u8 1` after the specification kind of a version-0 scope a flag, such as the tangent chain or the distance reversal?

**Known.** `f3d.md` §3.1 "A parameter-owned `Chamfer` scope names its chamfer sets in a prefix" gives the prefix, the set frame, and the parts that the versions of the three types select. The files under `corpus/` have scope class version 3, set class version 2, and item base version 2. When the selected edges of a set have no tangent neighbour, its entries count the selected edges. The decoder stores the flag byte of the prefix as the list's `flag`, the auxiliary record index as the set's `auxiliary_record_index`, the entries per set as the set's `entry_count`, and the entry keys in stored order as the list's `entry_keys`. The decoder reads the one flag byte of a set of class version 0 as tangent chain. Such a set reports `feature.chamfer-tangent-chain-assumed`, and so does a set whose edge group has fewer members than the set has entries. A list whose three versions do not select a known layout that fits it is read when one form fits the prefix and one form fits each set. Such a list, and a list with one of the other assumed parts that `f3d.md` names report `feature.chamfer-set-layout-assumed`. So does a group that takes the specification that it has without the set list, because its set does not name each scalar in the scope or because no set names the group. So does a face group that takes the specification of the only set although that set names another face group or the scope has several edge groups, and so does a set with a null edge-group reference whose other group has no face role. The files under `corpus/` have an equal-distance set with a null edge-group reference and a face-group reference that names a face-role group. The files under `corpus/` have sets with the no-result flag set only in lists without entries. The keys are positive and increase strictly, and they can skip values. The entry count of a set with a face group can differ from the member count of its edge group. The decoder reads a version-0 scope only with the byte `1` after the kind and states its set as not reversed under `feature.chamfer-reference-face-assumed`.

**Need.** A chamfer set list in a segment with another version of one of the three types, or with scope class version 3 and set class version 0. A set that is rolled back, and a set with entries and with the no-result flag set, each with the feature that uses it. A scope with a group that no set names. A list with the flag byte before the entry count zero. A scope with a set list and fixed scalar lanes. A chamfer set of class version 0 with tangent chain on, and one with the distance reversed. Saves of a chamfer before and after an earlier feature splits one of its edges, with the entries and the edge-group members compared. For the keys, equal-distance chamfers on a box that select one top edge, one top face, and the top face plus one side edge; compare the keys and entry counts with the edges of each selection. For the byte of a version-0 scope, a save with another value, with its tangent neighbours and both setbacks.

**Conflict.** None.

**Note.** Projection through explicit set references retains the flags and corner type in feature properties. A miter or blend corner reports `feature.design-operand-omitted`.

### DR-1125. Face-group forms of two-distance and distance-angle chamfer sets

**Question.** What record form does a two-distance or distance-angle chamfer set take when its selection includes edges and faces?

**Known.** `f3d.md` §3.1 "A chamfer set is one indexed record" gives the parts of a set frame. An equal-distance set stores its face-group reference after its edge-group reference. A two-distance or distance-angle set on faces only stores its face group in the second slot, as an equal-distance set does. The decoder reads a two-distance or distance-angle set with an edge group and a face group in the same order and reports `feature.chamfer-set-layout-assumed`.

**Need.** A box with three Chamfers, each on one top edge plus one side face: equal distance 1 mm, two distances 1 mm and 2 mm, and distance 1 mm with angle 30 degrees. Compare the set record lengths and the offsets of the second group reference, spec kind, and set number with the face-free forms.

**Conflict.** None.

### DR-467. Face that a Hole's `bounded_face` operands name

**Question.** Which face do the `bounded_face` operands of a Hole scope name?

**Known.** `f3d.md` §3.1 "A `Hole` scope starts after its indexed header with eight zero bytes" calls these operands start-face operands and admits the Through All form by their recipe kinds and scope-reference order. In an Extents To Hole on a plate, their candidate lanes name the bottom face of the plate, and the hole starts on the top face. The face operand that immediately follows the whole-body member of a Through All Hole's role-`0x0000000500000000` group has a `bounded_face` recipe without references, or with names that select nothing. `f3d.md` §3.1 "A Through All `Hole` can also store" gives the form whose face lanes and support contexts are empty. In a second form, the role-`0x0000000400000000` group has one whole-body member, each reference of that member has preceding candidate faces, each of these faces has a numeric slot, and together they are two or more faces. The operand's candidate, unreferenced candidate and preceding candidate lanes each hold exactly these faces, and its changed lane and the active, preceding and changed preceding slots of its support contexts hold only these faces. These lanes do not identify one face. The decoder reads the operand of the second form as no start face and no extent face and reports `feature.hole-through-all-body-face-assumed`. An operand with other face lanes keeps every face operand in the start-face test. A sketch-placed Hole starts on the plane of its named Sketch without a loss; when face candidates miss the input state, the decoder reads the placement plane face, with `feature.hole-start-face-assumed` where the drilling transition does not prove it (DR-221).

**Need.** A Hole whose start face, end face, and body bottom face are three different faces. A Through All Hole where that operand's lanes hold only some faces of the body, so that they identify the face that the operand names.

**Conflict.** None.

### DR-4207. Body group of a Hole with role 0x8

**Question.** Which condition selects role `0x0000000800000000` instead of role `0x0000000400000000` for the participant-body group of a `Hole`?

**Known.** `f3d.md` §3.1 "The participant bodies of a `Hole`" gives both roles, the position of each group, and its members. A `Hole` that is made with two chosen participant bodies stores role `0x0000000400000000`. When a third body is then added to the participant bodies of that `Hole`, the scope stores role `0x0000000800000000` with the three bodies. The scope record keeps its record index, and the group and its members are new records with indices above those of the parameter owners. The scope references ascend by record index in both forms. The property-block presence byte of the scope is `0` in the first form, and `1` with property count `0` in the second. A role-`0x0000000800000000` group can also hold one member, at scope-reference ordinal four through eight. Where that member resolves, it names one body of the input state, and the Hole transition revises the record of that body. The input state can hold one body, or other bodies that the group omits.

**Need.** Saves of one design with two stacked bodies and one body apart from them, and a `Hole` without chosen participants whose group has role `0x0000000800000000`. Saves of that design before and after an edit of the `Hole` that changes the depth alone, and before and after an edit that sets the same participant bodies again. Compare the role, the record indices of the group, and the property block of the scope.

**Conflict.** None.

**Note.** The decoder reads the members of a group of either role as the participant bodies.

### DR-470. Independent parameters of a partial Hole

**Question.** Which Hole parameters remain active when the extent controls, parameter associations, or entry-treatment dimensions leave the complete construction unresolved, and which standard sizing controls define a neutral clearance or thread specification?

**Known.** Extent control `1` can coexist with a `HoleDepth` owner and an absent saved-depth property; `f3d.md` §3.1 "A `Hole` scope starts after its indexed header with eight zero bytes" reads that retained depth as no bound of a Through All hole. The parameter owners retain the diameter, tip, treatment and reference-distance expressions and evaluated values. A saved-depth control-`1` Hole without `HoleDepth` keeps a sole face member of its role-`0x0000000500000000` group as `ToGeometry`. A Through All Hole that stores the saved-depth property has control `1` and a whole body as the sole member of that group. In the Hole type versions that store an extent control, a Distance Hole and an Extents To Hole have control `0`, and the group of an Extents To Hole names a face or a plane. The decoder reads a control-`1` Hole with a sole whole-body recipe member and with face operands outside the known start-face sets as Through All with `feature.hole-through-all-assumed` when the Hole stores exactly one of the saved-depth property and a `HoleDepth`. Other group shapes remain unread with `feature.hole-termination-unresolved`. An extent whose fields and operands establish no termination stays unread with `feature.hole-termination-unresolved`. The sizing block retains four ordered names for standard, fit, size and fastener, followed by the entry-type word for simple, counterbore or countersink form. The standard, size and fit names of a clearance hole fill its neutral clearance specification; that specification's modeled, cosmetic, hand and depth fields take fixed values.

**Need.** Controlled non-distance Holes that vary the stored depth independently of the target, a Through All Hole that keeps a `HoleDepth` and stores no saved-depth property, partial and competing treatment parameter sets, and standard sizing controls that establish modeled, cosmetic, handedness and depth settings.

**Conflict.** None.

**Note.** The decoder retains independently admitted dimensions, parameter expressions and extent metadata on a neutral Hole. A readable entry-type word selects the active form; unmatched treatment parameters remain attached. An unresolved extent, entry-type or parameter association reports `feature.hole-parameters-independent-assumed`; an incomplete or conflicting shape reports `feature.design-operand-omitted`. The four sizing names remain source properties. A sizing block that gives no clearance specification reports `feature.hole-standard-sizing-assumed`. When face candidates miss the input state, the decoder reads the placement plane with `feature.hole-start-face-assumed`.

### DR-471. Hole drilling direction with an unavailable control

**Question.** Which drilling direction applies when a Hole retains its carrier and entry points while its direction control is unavailable?

**Known.** The carrier stores a model-space normal, and its admitted point forms give the entry positions. Direction controls `0` and `1` orient the drill against and along that normal respectively. Legacy extent forms can retain these placements while omitting the direction control.

**Need.** Controlled legacy Holes with opposite drill directions at the same entry points and support plane.

**Conflict.** None.

**Note.** The decoder retains each entry position and carrier normal as an unoriented Hole axis and reports `feature.design-operand-omitted`.

### DR-124. Partial-curve operands in profile selections

**Question.** What does the traversal flag of the entries of a group's first region that is the union of its further regions select, what does the kind `0` or `2` of a typed entry and the kind `0`, `2`, or `3` of a counted profile member select, how do the piece ordinal and piece count of the entries of other typed profile loops and the two nonzero incidence words of a counted profile member select a partial curve, which curve's direction sets the direction flag of the members of a coincident edge, and what sets the flag of a line entry that runs against its ring?

**Known.** The identity record stores region groups. Each region has counted boundary loops with exterior flags. Each curve entry stores a kind, a primary identity, a secondary identity, and three u32 operands. Typed entries of kind `0` and of kind `2` have one layout, and the decoder reads both alike. It keeps the kind `0` and reports `feature.profile-entry-kind-assumed`. Counted profile members store a kind `0`, `2`, or `3`, a primary curve identity, a direction flag, and two nonzero incidence words. Members of the three kinds have one layout, which a member of kind `0` can end before its two last zero words, and the decoder reads them alike. It keeps the kind `0` and reports the same loss. When the rings of members with a kind `0` state no region, the decoder takes the regions that the caps of a Join or New Body certify and charges `feature.profile-transition-region-assumed`. `f3d.md` §3.1 "**Side-face walk.**" states the traversal flag of the entries of a one-loop profile of whole lines in a stream with serializer magic `1234`. A complete neutral loop match, a unique atomic arrangement boundary program, or unique directed boundary rings resolve the selected region. The decoder builds the member-ring arrangement from lines, circles, circular arcs, bounded ellipses, and nonperiodic NURBS. A bounded ellipse leaves the arrangement undefined, because its edges have no certified pieces. The nodes are the end points of these curves and the intersection points of every two lines, circular arcs, or circles that are not collinear line segments. A node splits a line, circular arc, or circle that passes through it; a NURBS splits only at its end points. Edges leave a node in the counterclockwise order of their departure tangents, each turned by half its exact curvature over the linear tolerance. The tangents are exact for lines, circular arcs, and clamped NURBS ends with positive weights. Equal tangents order by signed curvature. A clamped NURBS end has only the sign of its curvature, so two equal signs leave the arrangement undefined, as do two equal exact curvatures. Another edge leaves along the first chord of its polyline, and a node with such a departure and more than two edges leaves the arrangement undefined. The selection stays native with `feature.design-operand-native` when two edges meet away from their common nodes, as where a NURBS crosses another curve, or when one curve runs twice along one edge or in both directions along one fragment. The exact lines and circular arcs and the certified NURBS tubes of a face boundary, each in the direction of its walk, decide whether a point lies inside the face. A face holds a component when it holds the first node of the component that lies farther than the linear tolerance from every boundary piece. An island lies in each face that holds its component, and the innermost of these faces holds it; one face lies inside another when the other face holds its component. When no node of the component clears the pieces of a face, or no face that holds the island is the innermost, that face and the faces that hold the island have unknown islands. When the island has no unique outer walk, the innermost face and the island's own faces have unknown islands. A selection of a face with unknown islands stays native. A projected point within the linear tolerance of a NURBS tube of a face boundary takes the side of the face polyline, and the selection reports `feature.profile-polyline-side-assumed`. For member lists, projected points, curve programs, and self-crossing loops in the arrangement of every non-construction curve, a non-construction full ellipse or periodic NURBS without a negative weight has a box that holds it: the exact axis-aligned box of the ellipse, or the box of the control points of the NURBS. The box of a face holds its lines and circular arcs exactly and its NURBS edges within their certified tube bounds. The curve lies outside a face when its box misses the face box by more than the linear tolerance, or when its box, widened by the linear tolerance, meets and holds no boundary piece of the face and the box centre lies outside the face. When the widened box meets and holds no boundary piece of any face, the curve lies in the region of the smallest face that holds the box centre, and that face then bounds no arrangement region. For every other face that holds or can hold such a curve, and for every face and every other non-construction curve outside these families, the decoder takes the face without an island of that curve and reports `feature.profile-island-absence-assumed`. A selection whose profile takes no sketch regions reports neither loss. For a walk with an edge of coincident curves, the decoder accepts the edge when one distinct member that names one of its curves has that curve's traversal direction, and it checks no flag of the edge's other members. This filter can choose one of several walks with the list's curve identities and multiplicities, and it can reject the only such walk. The decoder reports `feature.profile-coincident-direction-assumed` for each bound selection in which a walk with such an edge has a list's curve identities and multiplicities. The member-ring search charges the arrangement work budget, and an exhausted budget leaves the selection native with `feature.profile-arrangement-capped`. The decoder matches a boundary program against the arrangement of the curves of the Sketch's profile loops, or of every non-construction curve when the Sketch has no profile loop. A typed region whose loops match no curve program is read through the same directed rings: each stored loop is a ring, its exterior flag makes it the outer ring or a hole, and the first operand of each entry is read as its traversal flag, with `1` against the curve's direction. Such a selection reports `feature.profile-loop-flags-assumed`. That reading does not read the other two operands. A counted selection of eight members in a Sketch that has zero neutral profiles and contains partially overlapping lines can carry incidence values `(2, 3)` on its first member. A counted selection of six members in a Sketch with two complete neutral profiles can carry `(2, 3)` on its second and fifth members, which are short lines, and `(3, 5)` on its third and sixth members, which are long lines. Each short line runs opposite the coincident part of the long line that follows it in the list, and both members have direction flag one; the two pairs lie on opposite boundaries. A side of a rectangle can have two more lines along it, of which the one created last runs in the other direction. On each stretch the entries of all lines have one flag. Where the reversed line runs, this flag is right for the reversed line and wrong for the others. The decoder retains these feature selections. `f3d.md` §3.1 states the piece ordinal and piece count of the entries of a group's first region in the arrangement of that region's own curves, and the decoder enforces them for a first region that is the union of further regions. The decoder does not read the traversal flag of those entries. Coincident counted members also resolve without synthetic circle seams and with twin-circle π cancellation under `feature.profile-coincident-circle-piece-assumed` (`f3d.md` §3.1, DR-500); later-curve boundary and axis-side tie-breaks report `feature.profile-later-curve-boundary-assumed` and `feature.profile-revolve-axis-side-assumed` (DR-1076); crossing loops report `feature.profile-crossing-loop-assumed`. The entry of a line in a ring of an Extrude can have the flag against the ring while the other entries of the ring run with it. In one form, a line that the ring does not list runs along this line in the other direction. In another form, no other Sketch curve runs along it. In both forms the named pieces close the ring, and the body after the Extrude has the area of the ring.

**Need.** Controlled selections of adjacent regions with one shared curve, and of intersecting curves with distinct selected regions, to bind each operand to curve orientation and trim bounds. Selections with the same curve-identity multiset must vary the selected portions independently. Controlled selections of one region whose boundary edge is two coincident curves drawn in opposite directions, with each curve created first in turn, bind the direction flag of a coincident edge. An Extrude of a region with a line that an unlisted line runs along in the other direction, and an Extrude of a region of which one line is deleted after the pick and drawn again in the other direction, bind the flag of a line that runs against its ring.

**Conflict.** None.

**Note.** A complete neutral-loop match requires distinct identities. Revolve profiles resolve through stored loops or directed member rings. An ambiguous match or a match that requires an interpretation assumption retains the native selection with `feature.design-operand-native`. A partial Revolve with an unresolved region states its axis line and an assumed axis direction, and reports `feature.revolve-axis-sense-assumed`.

### DR-125. Counted face-target recipe without a unique historical face

**Question.** Which face does a counted bounded-face recipe of a one-sided termination select when prefix operand zero names several faces of the preceding state and no stored cap agrees with one of them, or when a stored cap agrees with a face that operand zero does not name?

**Known.** A termination group identifies the face operand. The operand retains its counted recipe nodes, ordered prefix references, and state-local support contexts. A unique preceding face or convergent support context supplies a historical selection. `f3d.md` §3.1 "**Own face of a bounded-face recipe.**" gives the operand that names the face, and "For a one-sided face termination, the named faces of the recipe" gives the order of the readings. A split of the target gives its fragments one name, and the nodes can name faces around the target that the preceding state does not hold.

**Need.** Controlled face-target selections of one fragment of a face that an earlier feature splits, for each fragment, and of a face whose boundary changes after the selection. The body topology and the other prefix references remain fixed.

**Conflict.** None.

**Note.** Candidate membership, planar support, and absence of changed faces do not by themselves identify a selected face. A one-sided termination without a stored cap in agreement takes the own face, else the named face that the most nodes bind an edge of, and reports `feature.face-recipe-own-name-assumed`. Where such faces are equal and have no common plane, it takes the face of the candidate rules and reports `feature.extrude-target-candidate-assumed`. A two-sided termination takes the own face without a comparison with the stored caps. DR-335 tracks the choice between named faces for the other members.

A compact Sketch-point termination of an Extrude is tracked in DR-480.

### DR-122. Derived Base Feature source and frame

**Question.** Which field of a `Derived Base Feature` scope outside the source-pair form identifies the derived source body, and which field stores the scope's local frame or mirror plane? How does each result entity of an `ExternalDerived` record pair with its source element?

**Known.** The `ExternalDerived` record of the deriving document lists the result entities and the source elements, and names the derive scope; the source document joins through its Design asset GUID (see §1.5). The record stores no matrix. The source-pair form stores source and result body entity references that join the Design body map in the same stream. The 711-byte frame stores nine typed-reference elements, a zero GUID, the kind, the ordinal, and an f64 of unknown meaning. The second body element of the 711-byte frame stores the Design body entity suffix of the result body. Every reference in the scope is a Design record of the same stream. The frame stores no matrix. The `DerivedBaseFeature` forms (707 and 491 bytes) store the same elements and roles, a part with a mirror label places its occurrence with an identity rotation, and no field in either form stores a plane or a matrix. The 761-byte frame has one additional typed-reference element with a role GUID that no 711-byte frame stores. Its record index is lower than the scope record index.

**Need.** A small design with two derived scopes and two source documents. Each source document must contain two geometrically equal bodies. Save one pair that changes one scope's source document. Save another pair that selects the other source body. Reverse the dependency creation order in a third pair. Keep result body identities and geometry fixed in these pairs. Save separate translation, rotation, and mirror changes. Keep the source body identity and local geometry fixed for these frame changes. Include a source component with one Sketch and zero bodies, then add one body while keeping its component identity. Include the deriving archive and both source documents at each save. Trace each scope through its local references and GUID fields to one DERIVED row, source body, and stored frame. Compare the f64 and the additional 761-byte element across these controls.

**Conflict.** None.

**Note.** The F3Z reader reads each followed source member as a definition that no occurrence places, and links the stored feature of a derive scope to it and removes the source omission from `feature.design-operand-omitted` for it. A frame omission remains until its frame is resolved. A derive scope whose feature does not project as a stored feature stays native and keeps the loss. The decoder projects the derived base scopes that name one owner as one feature at the owner's timeline position when the owner is a timeline item that no scope occupies and no other feature claims, no scope of the group holds its own timeline position, the scopes' history states chain, and no derived base scope without an owner reference continues or precedes the chain. The feature lists the group's record indices in its `derived_base_scopes` source property. Of several source-pair scopes of one owner, the one scope whose result body only the history holds takes the owner's timeline position, with the states of the other scopes, and `feature.design-operand-omitted` names the bodies of the other components. A one-body source-pair scope that takes its owner's timeline position projects as a Base Feature over the body that its history states make, current or consumed, and reports `feature.design-operand-omitted` for the source and the frame. Its local frame and mirror plane remain unresolved. Unresolved derived base operations remain native or retain a stored result snapshot with `feature.design-operand-omitted`. Component context bindings identify the result owners of such scopes. The source-body and source-frame joins require the derivation references independently of those owner bindings.

### DR-552. Sphere and torus frame assumptions and unresolved placement references

**Question.** Which typed prefix applies when its leading padding byte is absent, how do unresolved local-frame markers and placement flags change a sphere centre or a torus frame, and which support frame applies when its reference is unresolved? Which circle does the major diameter of a torus measure at a position greater than two?

**Known.** Reference-placed spheres retain a diameter owner, result operation, and placement reference. Placement constructions carry a solved matrix or an identity marker. Sphere axis rotation preserves its shape. A torus stores the same placement reference and marked local frame, and position values zero to two are defined.

**Need.** Controlled saves with one-byte-short typed prefixes, nonzero placement flags and a changed sphere centre or torus frame, a reference-placed sphere with a resolvable external placement, and a torus with a position greater than two.

**Conflict.** None.

**Note.** The decoder reads a one-byte-short typed prefix with `feature.sphere-prefix-framing-assumed`. It uses the stored solved frame with `feature.sphere-placement-flags-assumed` when its flags are unresolved. It applies an identity support frame with `feature.sphere-placement-frame-assumed` when the referenced frame has no unique usable local definition. It preserves a rigid local matrix with `feature.sphere-local-matrix-framing-assumed` when its marker is unresolved, and applies identity with `feature.sphere-local-frame-assumed` when the local pose is unusable. A torus charges `feature.torus-placement-flags-assumed`, `feature.torus-placement-frame-assumed`, and `feature.torus-local-frame-assumed` for the same three readings of its placement flags, placement reference, and local-frame marker. A torus whose local matrix is not rigid stays native. A position greater than two is read as zero with `feature.torus-position-assumed`, and the native option `f3d:torus_position` holds its value.

### DR-551. Sphere diameter references with incomplete ownership

**Question.** Which diameter applies when the referenced scalar has incomplete scope ownership or parameter-source binding?

**Known.** The sphere prefix identifies a diameter-owner record. Its evaluated scalar supplies the diameter in centimetres, and the owner names its scope and parameter source.

**Need.** Controlled saves that distinguish a stale evaluated diameter from a live value after an ownership or source-reference failure.

**Conflict.** None.

**Note.** The decoder uses a unique positive referenced scalar with `feature.sphere-diameter-owner-assumed` when ownership is unresolved, and retains the evaluated diameter with `feature.sphere-diameter-source-assumed` when its parameter source has no unique local definition.

### DR-123. BoxPrimitive support frame and planar offset composition

**Question.** How does a nonzero `OffsetDistanceX` or `OffsetDistanceY` owner combine with the stored frame in the typed-reference and marked-reference `BoxPrimitive` forms, and how do inferred-axis and flip fields change the support placement?

**Known.** Both forms store the result operation, a rigid box-local frame, five parameter owners, and a reference to the support placement construction. The support placement composes on the left of the box-local frame. The 1295-byte form stores one further typed reference at offset 517 outside its table.

**Need.** A scope in each form with a nonzero offset owner and a changed placement. Controlled support placements with inferred-axis or flip fields set.

**Conflict.** None.

**Note.** The decoder applies nonzero planar offsets along the box-local frame's x and y axes and charges `feature.box-offset-frame-assumed`. A stored rigid support frame with unresolved placement flags transfers with `feature.box-support-flags-assumed`. An absent, ambiguous, or unusable support placement uses an identity support frame with `feature.box-support-frame-assumed`. Dimensions and Boolean operation transfer with these assumed placements.

### DR-147. Region extent of a tracking-path Extrude selection

**Question.** Which Sketch region does an Extrude selection select when its member follows a tracking path?

**Known.** The path stores the primary curve, a one-based fragment ordinal, the fragment count, and the two curves bounding the fragment. The carrier lane is `2` or `3`. The selected fragment can border two bounded Sketch faces.

**Need.** Controlled selections of one region, of two adjacent regions, and of a region with an enclosed island, each in a Sketch whose curves cross, to bind the path to the selected side and to the filled island. Selections of each region of two crossing circles, and of the union of two of these regions, give such controls.

**Conflict.** None.

**Note.** A path selection retains its native selection and loss. The selected region can be the union of several atomic arrangement faces, which no single face proves.

### DR-142. Thread construction option bytes

**Question.** Which controls state side and hand outside the extended prefix for a Thread without helical result faces? Does the final byte of the extended compact trailer state hand in the direct and word-prefixed compact forms, which store `1` there? Which table identity and revision, with the thread type, designation, and class, determine the exact groove section, including crest and root truncation and radii? Which end of its cylindrical face is the high end of a Thread? In the forms without the extended prefix, does the second marker byte state the end that the thread is measured from? In the forms other than the extended standard form and the extended compact form of an internal thread, what do the first marker byte and the zero bytes before the trailer `01` select? In a form without the extended prefix, which field separates a cosmetic thread from a modeled thread whose scope has a null current history-state identity?

**Known.** `f3d.md` §3.1 "The three LP-UTF16 fields are the designation, nominal-size text, and profile name" defines the thread type string and four physical scalars. Every admitted Thread prefix carries the thread class. The extended prefix also carries side; its extended standard and extended compact trailers carry hand. The direct and owner-marked prefixes store side byte `1` with the standard form and side byte `0` with the compact form. The helical result faces of a modeled Thread state its hand in every form. The native construction retains these values and the flank angle. The construction marker first byte is `0` or `1` and its second byte is `1` or `2`. In the extended standard form and in the extended compact form of an internal thread, the first marker byte is the full-length flag. In the extended standard form, the second marker byte states the end that the thread is measured from. A thread from the high end can start at the end of the face that the axis direction of its cylinder points to. The extended compact form of a `Hole` thread stores `2`. The other admitted forms fix each combination they accept. In the standard-prefix compact-marker form, the run before the trailer `01` is two or three zero bytes. Every byte in that run is zero in each Thread scope that carries it. A form without the extended prefix stores modeled flag `0` for both a cosmetic thread and a modeled thread whose scope has a null current history-state identity; in a scope with a null current history-state identity the decoder reads `0` as a cosmetic thread and reports `feature.thread-modeled-flag-assumed`.

**Need.** Raw final ASM face and cylinder orientation records for a modeled Thread with side flag `0` and class `6H`, compared with its selected historical face and its thread side flag. External and internal compact and compact owned Thread counterparts that separate the prefix zero lanes from the side control. Thread table identities and revisions tied to measured groove sections for each type, designation, class, and side. Final helical faces with opposite hands and final cylindrical carriers with opposite material sides. Thread scopes of the direct, owner-marked, and extended compact forms saved with one dialog option changed at a time. A direct and a word-prefixed compact Thread, each saved right-handed and left-handed, and each saved with the full length and with a set length. An external Thread of the extended compact form, saved with the full length and with a set length. A cosmetic thread and a modeled thread of one form without the extended prefix, each saved with a null current history-state identity. Modeled threads of a set length from each end, on faces with both axis directions. A thread of a set length in each form without the extended prefix, with its stored end.

**Conflict.** A modeled Thread can store side flag `0` and class `6H` while its decoded final minor cylinder has radius `2.117` mm and a forward declared normal. The measurement of that face has an undetermined loop normal because its procedural boundary curves lack a derivative evaluator. The declared normal and the internal-side reading require reconciliation.

**Note.** `feature.thread-detail-native` records that a Thread scope outside the extended prefix states neither its side nor its hand. The designation, class, profile name, pitch, diameters, and modeled flag enter the thread specification, and the flank angle enters the `f3d:flank_angle` native option; the scope stores no further groove table. A scope whose marker combination no admitted form accepts stays an unresolved Thread operation, and `feature.thread-construction-unresolved` names the refused stage. The decoder reads first marker byte `1` of the word-prefixed compact form, and of the extended compact form of an external thread, as the full-length flag and reports `feature.thread-full-length-assumed`. For a thread of a set length without the extended prefix, it reads the second marker byte as the end that the thread is measured from and reports `feature.thread-end-assumed`.

### DR-152. Mirror selection run with role 0x10

**Question.** What do the members of a Mirror scope's role-`0x10` group select?

**Known.** `f3d.md` §3.1 "A Design Mirror scope" lists the seed and plane groups. A Mirror scope can also store a counted role-`0x10` group whose members are class-256 persistent selection records. Such a scope stores a role-`0x5` plane group with one bounded-face recipe member. When a Mirror scope has no non-empty role-`0x4` or role-`0x8` group, the decoder uses the role-`0x10` group at scope-reference ordinal one as the seed group of the mirror construction. The members of that group supply face seeds when each decodes as a bounded-face operand. A plane entity selection can have a 29-byte compact identity record whose primary identity is not an origin entity. When the type table does not list that identity under the construction-plane type, the scope has no plane reference, and the face candidates of the primary and persistent identities give no plane, the decoder reads the plane from the scope in the same stream at the compact identity plus one. That scope must be a WorkPlane with a finite frame. Each candidate face must be absent from the preceding history state, or lie on one surface with an analytic non-plane definition in that state. A candidate face that gives a plane, a candidate face that does not meet these conditions, or a history that holds the identity and supplies no candidate face voids this reading. The design names the plane selection record with `feature.design-operand-native`.

**Need.** Mirror features with controlled changes to the selected objects, to find which seed kind the group carries and how it relates to the seed group. A compact plane selection whose identity the type table does not list under the construction-plane type, to show what that identity names.

**Conflict.** None.

### DR-153. Instance discriminator of a component path

**Question.** How does the u32 instance discriminator of a local component path select one expanded instance when several instances of the target have the listed containing carriers?

**Known.** No two component-path records of a Design stream share a record and a discriminator. A path that lists the full chain of containing carriers names one instance. The initial element list can name several instances below its listed carriers. The first closing reference run carries the full ordered occurrence chain defined in `f3d.md` §1.4. An initial element list can also reach no instance. A target with 16 expanded instances and 16 component-path records can store target discriminators 0 to 15 once each, and the order of the target discriminators equals the order of the Component element discriminators. No tested order of the expanded instances reproduces the target discriminators: ordering by the records from the outermost carrier inward matches for some targets and differs for others.

**Need.** Designs with a repeated holder of known instance order, made by copy and by pattern, with the component-path records before and after reordering the instances.

**Conflict.** None.

**Note.** A path whose initial elements and local closing occurrence chain name one instance supplies its stored world pose. A path that still names more than one instance is placed only when the layout-consistency inference (summarized in `docs/format-support.md`) selects exactly one assignment; it is then reported as `assembly.local-occurrence-path-pose-inferred`. Otherwise it is reported as `assembly.local-occurrence-path-pose-unresolved`.

### DR-150. History namespace of copied feature scopes

**Question.** Which native relation binds a parameter scope to its ASM history when several histories contain the same endpoint pair and the scope has no unique body-map or whole-body recipe binding?

**Known.** Current and preceding state identities are local to one ASM history. Independent history graphs can contain the same endpoint pair and complete predecessor chain. A result body-map carrier, whole-body recipe candidate faces, or agreement of all qualified face candidates from the scope's own edge recipes can bind a scope to one BREP basename. Copied feature groups can retain the same endpoint pairs in separate histories. Each component's bodies live in their own BREP blob, and a history's id names its blob. The decoder first uses the scope-history binding map. For a scope without a map entry, it uses the unique history with the state pair, with direct transitions before intervals. When the preceding state is unavailable, it uses the unique history with the result state. If the output interval remains unbound, the decoder reads the feature's history properties and output transition interval from the one history of the BREP blob that holds every body the feature outputs, or that a Base Feature resolves, when exactly one history of that blob holds the pair,.

**Need.** The native reference chain from each copied scope to its history or BREP basename. Files that change the copied scope's source component while they retain its endpoint pair.

**Conflict.** None.

**Note.** An ambiguous interval retains its native scope, ordered references, state identities, and candidate histories with `feature.output-state-chain-unbound`.

### DR-1008. Generated-body selections with an unresolved history

**Question.** Which native relation selects the history of a body-pattern seed or `RemoveBody` operand when scope-history bindings and state identities leave several candidate histories?

**Known.** Generated-body selections use the scope-history map and state tests in DR-150. When every selected slot is absent from the live bodies and the selecting history stays unresolved, the decoder takes, for each slot, the one state of any history that inserts it and the one same-stream scope with that state as the producer in the features arena. `design` keeps the body selection in the terms of the records and reports `feature.design-operand-native`.

**Need.** Controlled designs with repeated endpoint pairs and one omitted seed body, with the native reference chain from the selecting scope to its history.

**Conflict.** None.

**Note.** The producer rule is in `f3d.md` §3.1.

### DR-151. Result ownership of copied feature scopes

**Question.** How does a copied feature scope relate its construction component to the product definition of its result bodies?

**Known.** A scope has a component owner. Its ASM transition interval identifies affected body slots in one BREP namespace. An affected active body can belong to a different product definition from the scope's component owner.

**Need.** A two-component design with a copied feature whose history interval touches bodies owned by both components. Use equal geometry on the two bodies. Save one pair that changes the copied feature's component and preserves its construction references, body identities, local body geometry, and component placements. Save separate pairs that change one body's component while the feature component and construction references stay fixed. Start with identity component placements. Then translate and rotate one component in separate saves while local body geometry and ownership stay fixed. Trace the scope owner, active body-map pairs, and local frame of each result body through each pair.

**Conflict.** None.

**Note.** Result body links outside the scope's product definition carry `scope.output-owner-mismatch`. They stay outputs where the scope names its owner collection, and remain native where it does not. A body with changes after its last feature receives `feature.body-history-incomplete`; no feature states those changes. A last feature without a readable history state, a history without a state order, and a body whose slot is unread receive it too, and the note names an unread state. A body that no single decoded history holds receives no interval; it receives `feature.body-history-unread`, and the note states that changes after its last feature are not checked. A last feature that places the final state does not cover an earlier interval between two states that features of the body place when an unplaced transition changes the body. That interval, from the earlier state to the changing state, receives `feature.body-history-incomplete` after the earlier feature. When exactly one product definition lists the body, the note names it. Zero or several such definitions give `feature.body-history-owner-unresolved`, which states no owner or several owners. A tail made of geometry-unchanged transitions preserves the linked history. An interval to the bound head with unresolved body incidence or transition links receives the note. Intermediate body insertions and writes attribute to the unique feature interval holding that state (excluding the input endpoint and histories bound to another scope); an exact result-state owner takes priority and the last writer is searched before the consuming interval.

### DR-162. Component paths with two nested occurrence placements

**Question.** What pose does a component-path record state when its path holds a root component, a cross-document occurrence placement of the same role, this document's occurrence placement, and a second cross-document occurrence placement of the external occurrence's role?

**Known.** Such records store a rigid matrix after the path, like the records `f3d.md` §1.4 defines. The local element can state the occurrence-placement type inline. The decoder reads none of these records.

**Need.** Records of a design that nests a design two levels deep with one occurrence moved at each level, to find whether the matrix is the world pose of the innermost occurrence or of the middle one.

**Conflict.** None.

### DR-164. Primary edge-recipe references with several face fragments

**Question.** Which rule selects the edge of a `Fillet` or `Chamfer` recipe whose endpoint clauses bind no edge? Are the first-side values of the recipes of feature kinds other than `Fillet`, `Chamfer`, `EdgeFlange` and `Hem` one-based ordinals or endpoint-clause ordinals? Which selector rule selects the edge when the primary-reference lane unions, distinct-support-face constraint, and recipe-boundary constraint leave zero or several edges? Which face does a lane select when its persistent names bind to disjoint face sets? Does the singleton deletion proof apply to a one-side Chamfer recipe?

**Known.** `f3d.md` §3.1 "The fields of an edge-recipe program after the sentinel" gives the zero-based endpoint-clause reading, which applies first to `Fillet`, `Chamfer`, `EdgeFlange` and `Hem` recipes. The rules here apply to a recipe whose clauses bind no edge. In this reading, the first side carries one-based prefix-reference ordinals. A prefix reference can bind to several preceding faces through persistent token and Design-reference tags. Each first-side reference lane contributes the union of its live face-fragment loop edges. The lane intersection requires distinct supporting faces. The recipe-boundary constraint selects a unique edge. A standard two-side Chamfer or Fillet recipe has transition proof for a singleton lane intersection when the owning transition deletes that edge and the persistent names within each lane have a common face. Chamfer and Fillet operands, including fragment-lane operands, can make singleton selections outside the candidate-face boundaries. In each such selection the owning transition deletes the selected edge and changes its supporting faces. Stored recipe programs, face-loop boundaries, edge revisions, and state transitions prove the same reading in independent designs. A one-side Chamfer operand has a 37-word program. Its side header is `0`, its scalars are `[1, 2, 1]`, and its two topology entries have boundary counts `2` and `7`. Its first side names two faces whose common edge a later history state deletes, and that state changes both faces. The recipe candidate face is a third face. This one-side reading retains `history.edge-selection-inferred`. A disjoint-name lane still uses a deleted-edge restriction as an assumption. A recipe with the endpoint clause count zero has no clause that confirms the faces of a lane whose Design references join different faces.

A Fillet group of the same form can have two paired members that each retain the same two edges, and the transition deletes both edges.

The same two-edge ambiguity can remain after the candidate-boundary, deletion, and radius constraints: two operands of one scope each keep a different pair of remaining edges. Such standard two-side recipes have compact payload prefixes, zero topology entries, and four populated preceding face lanes. Each operand's first side includes a face-fragment lane.

**Need.** The selector rule for several remaining edges and for first-side lanes with disjoint edge sets, the face-binding rule for disjoint persistent names, and an independent one-side Chamfer design that distinguishes the selected edge from collateral deletion. Controlled recipe changes that preserve the prefix references and vary the selected fragment must distinguish the candidate rules. For paired members with the same two remaining edges, identify the fragment selector. Confirm the roles of the third and fourth prefix lanes in independent designs that distinguish selected-edge identity from neighboring-face context.

**Conflict.** The zero-based and one-based readings of the first side give the same two faces when the first clause is any order of `[0, 1, 2]`, because its one-based nonzero ordinals are one and two. A first clause that names two faces, such as `[1, 0]`, or that names reference three, such as `[0, 1, 3]`, gives different faces. In a `Fillet`, `Chamfer`, `EdgeFlange` or `Hem` recipe, the edge of the one-based reading then has a face or an end that the clauses do not state.

**Note.** An unresolved member retains the native group. A singleton without the deletion proof, a disjoint-name reading, and an edge that a recipe with the endpoint clause count zero binds through a face that not all joining Design references of its lane join report `history.edge-selection-inferred`. A non-unique or incomplete reference proof reports `feature.design-operand-native`. A Chamfer operand can have two common preceding edges of which the transition deletes one, or deletes both. A Fillet operand can name three faces whose edge-set intersection in the preceding state is empty. These cases require the recipe selector proof. A deletion filter changes the cardinality of an ambiguous intersection. On two-sided primary-side edge recipes, the decoder also resolves a unique transition-deleted changed edge slot shared by the primary side, optionally narrowed by selector incidence or clause-triplet edges.

### DR-4676. Edge recipe whose own reference names several edges

**Question.** Which edge does a `Loft` or `Sweep` edge recipe select when several edges carry a Design reference of the name that the recipe gives the edge, and the edge tags and the adjacent edges leave several or disagree?

**Known.** `f3d.md` §3.1 "Several edges of the feature-input topology can carry a name" gives the rules that prove the edge and the order of the assumed reading. Two tags can hold every Design reference of the name, one of them with a further reference. The decoder then takes the tag without it. Where the tags and the adjacent edges name different edges, it takes the edge of the tag. A negative Design reference marks what a feature changed, and an edge that such references alone mark is taken.

**Need.** Saves of a Sweep along one free edge of a sheet, before and after an upstream edit that divides this edge, with each part selected in turn, and a save whose edge has a name with two Design references. Compare the names and the clause fields of the recipes with the edge tags of the input state.

**Note.** The decoder reports `history.edge-first-name-assumed`.

### DR-1060. Chamfer members whose first side names three face references

**Question.** Which edge does a standard Chamfer recipe select when its endpoint clauses bind no edge and its first side carries three non-null face references, and how does a group with several members that keep the same two candidate edges select its edge set?

**Known.** A member whose first side names two face references selects an edge that both reference lanes hold among the changed edges of the owning transition. The edges that the transition deletes include every selected edge. A member whose first side names three references has an empty intersection of the three lanes' changed-edge sets. Such a member can occur in a group together with members that resolve by two references; the group then keeps its resolved edges as a partial selection. Members that keep the same two candidate edges are interchangeable, and the pair of edges they cover is the same under both assignments. The local topology references of a three-reference member start with its three first-side reference numbers in first-side order. The first side stores the third reference number in its header value, ahead of the other two numbers in its scalars. That third face can be the fragment across a split edge from the second face, and the split edge ends at an end vertex of the selected edge. Two of its three faces share one transition-deleted edge, and the third face shares one transition-deleted edge with one of the other two. When shared edge slots have no pairwise overlap, the decoder falls back to changed-reference edge slots (at least two non-empty lanes, no triple overlap, all raw pairs deleted). In a group of two-reference and three-reference members, fixed-point singleton peeling and unique bipartite assignment select distinct edges and charge `history.edge-selection-first-side-pair-assumed`. In the assigned instances, the selected edge is the edge that the faces of the first two prefix references share. A recipe's selector contexts can exclude the edge that the first-side lane intersection proves, so they do not corroborate the lane intersection for these members.

**Need.** A controlled Chamfer whose selected edge has split fragments at both end vertices, so that the third first-side reference can name either neighbour. Compare the stored third reference number with the fragments at each end. Fusion rejects a Fillet or Chamfer on an edge fragment that Split Face makes (`ASM_BL_END_TOO_CMPLX`), so the fragments must come from another construction.

**Conflict.** None.

**Note.** A group with more than one assignment retains its resolved edges and the unresolved member identities as a partial selection, and the feature reports `feature.design-operand-native`.

### DR-4220. First prefix operand of a SurfaceDeleteFace recipe

**Question.** Does the first prefix operand of a `SurfaceDeleteFace` member's recipe always name the selected face?

**Known.** `f3d.md` §3.1 "For a `SurfaceDeleteFace` bounded-face member" gives the rules that select a face. On an open sheet whose deleted face has boundary edges with one incident face, the first prefix operand names the deleted face.

**Need.** Saves that delete one face of an open sheet, for faces with one, two, and three shared edges, and a save that deletes two faces of one sheet: the first prefix operand of each member compared with the face that Fusion deletes.

**Conflict.** None.

**Note.** A selection by this operand reports `feature.surface-delete-face-first-operand-assumed`.

### DR-4704. Several changed faces of a simple face recipe in an OffsetFaces group

**Question.** Which faces does an `OffsetFaces` member with a `face_recipe_data` recipe select when the operation changes several fully named faces, or when no face of the preceding state is fully named?

**Known.** `f3d.md` §3.1 "**Simple face recipe of a removed or offset face.**" gives the rules that select one face. A split of the selected face leaves fragments with equal names. The transitions also update a neighbour face whose boundary the operation trims.

**Need.** Saves that offset one of two fragments of a split face, both fragments, and a face that a later edit of an earlier feature splits, each with the member recipe and the changed faces recorded.

**Conflict.** None.

**Note.** The motion of a group with one member gives its selection. In a larger group, the decoder keeps the changed faces that the motion of the group selects, or each changed face of the set where the motion selects none of them. It reports `feature.offset-faces-candidates-assumed` where this leaves several faces or a face that no motion of the group selects.

### DR-4704A. Extrude limit face outside the input state

**Question.** Which component and which state hold the face that an `Extrude` geometry limit names when the history of the `Extrude` holds a face with a part of its names and the input state omits that face?

**Known.** A second history can hold a face with every Design reference of prefix operand zero of the recipe. The history of the `Extrude` then holds a copy of the body whose faces carry fewer of these references. The surface of the copied face is not the surface that ends the `Extrude`.

**Need.** Saves of a component whose `Extrude` ends at a face of a body in a second component, with the second component placed at the identity, at a translation, and at a rotation, and with the body copied into the first component before and after a change of the selected face.

**Conflict.** None.

**Note.** The pick stays native without a witness and reports `feature.extrude-limit-face-unresolved`. The direction-reversal byte gives the direction of the `Extrude` under `feature.extrude-target-direction-assumed`. The outward normal of the copied face gives the side of a nonzero target offset under `feature.extrude-target-offset-assumed`. DR-326 holds the same question for a start face.

### DR-170. Unresolved DeleteFace operand bindings

**Question.** When the transition deletes more faces than the group has members, which deleted faces does the group select? When it deletes as many faces as the group has members, does each member select a face of its own, and which one? Which native rules bind DeleteFace operands with an empty live prefix-face lane, repeated edge-incidence matches, or a prefix-fragment face fan that fails the live topology match?

**Known.** `f3d.md` §3.1 "The scope's preceding and current state identities delimit" reads a group whose member count equals the deleted-face count. The decoder assumes that each member selects a face of its own: two members that name one face, with a neighbour face that healing deletes, give the same count. It gives a member without a recipe face one of the deleted faces that its recipe leaves as candidates, and the other members the remaining deleted faces in member order and increasing face-slot order, under `feature.delete-face-transition-faces-assumed`. Healing can delete a further face, so a larger deleted set does not separate selected faces from healed faces. The members of such a group resolve only through their recipes (`f3d.md` §3.1). The transition of a one-member group can delete four faces. The member's recipe then binds one face through an endpoint fan at a vertex where one edge has four face uses (`f3d.md` §3.1), and the transition's three other deletions are healing. Some operands have a referenced prefix ordinal with an empty face lane in the preceding topology. Some have multiple boundary-edge matches after incident-pair and cyclic endpoint-fan matching. Some have prefix lanes that repeat a face fragment while the boundary endpoint fans require another face.

**Need.** The role of a segment that opens with `[-1, -1, 1]`; the binding of an empty prefix lane to a preceding face; the directional or topology-entry rule that distinguishes repeated edge matches; and the ordinal and fragment rule for the mismatched prefix fan. Independent selections that vary these controls must distinguish the possible bindings.

**Note.** The decoder tries `resolve_every_name` before falling back to surface delete-face history sets and bounded face-history candidates. A member that these rules leave without a face, or whose complete boundary is that of a face that the transition keeps, takes the own face of its recipe when the transition deletes that face (`f3d.md` §3.1 "**Own face of a bounded-face recipe.**"). The transition then gives the remaining members of a group their faces when its count of deleted faces equals the member count and no recipe of the group names a kept face. Any other member stays native when no complete face boundary in the preceding topology binds its recipe uniquely: a node has no parsed clause structure, a node's root or other-face lane holds no face with a complete boundary, a node matches several edges of one boundary, an endpoint clause matches no fan or corner walk at its vertex, or two faces bind every node. The group then retains its native identity and reports `feature.design-operand-native`.

### DR-262. Faces of transition-inferred Extrude face profiles

**Question.** Which preceding faces does an Extrude face profile with unresolved members select, and which of them does each unresolved member select?

**Known.** The unresolved members have a node with no parsed clause structure, a node that binds no unique boundary edge of one candidate face, or positive prefix references whose face lane is empty in the preceding topology (DR-170). The decoder reads an Extrude whose native profile is the scope's one profile-role construction group in the scope's stream, whose members each have no historical face slot or one and no active face, whose resolved slots are distinct, and which has at least one unresolved member. It infers the faces from the scope's direct transition when the Extrude is one-sided and blind along the profile normal or its reverse, starts on the profile plane, and has no draft. A preceding or inserted face with several surface bindings, a surface with several plane rows, or no surface binding, and an inserted face on a surface without geometry rows, keep the root native. A preceding face on a surface without geometry rows lies on each plane that holds all its vertices, or on every plane when its loops cannot be read, and counts there as a face that cannot be read. The inserted planar faces parallel to a plane at the blind distance from it are taken as end caps that repeat the swept profile. A preceding face can be the profile when it is a resolved face, when the transition deletes or updates it, or when the Extrude makes a new body. On each such plane and side whose preceding faces can be the profile, the preceding planar faces whose interior sample points lie inside the caps are the root's faces when they can be the profile, number one per root member, include every resolved face, cover the caps' area, and have a union outline that lies on the cap boundaries and passes through every cap vertex. Each cap and selected face edge is a line on a straight carrier or a circle where the face meets a cylinder about an axis parallel to the plane normal. A loop has no readable outline when a vertex has several point bindings or positions, a coedge several rows, or an edge several vertex rows, curve bindings, axis rows or samples, or when a neighbouring loop of a circle edge has no single owner face or that face no single surface binding. The root stays native when an inserted planar face has no unit normal, when a selection that can be the profile fails these conditions, when two such selections differ, when a cap over a plane with such a face cannot be read, or when a face whose edges or sample point cannot be read reaches into a cap and either that face or the selection on its plane can be the profile. Such a face is drawn by its outline points, or by its vertices when its edges cannot be read. It reaches into a cap when its loops cannot be read, when a point is not finite, when none of its loops has three points, when one of its points lies inside the cap away from the cap boundary, when a cap vertex lies inside the face away from its loops, or when the mean of its largest loop's points or a point of a grid that divides its bounds into 24 parts on each axis lies inside both the face and the cap, away from their boundaries. Two bodies that meet at the profile plane each have a face at the place of the profile, with opposite outward normals. When the faces inside the caps fail these conditions, the decoder takes the ones whose outward normal is the profile normal: it points toward the caps when the travel follows the profile normal, and away from them when the travel is reversed. These faces must meet the same conditions, and one of them must be able to be the profile. `f3d.md` §3.1 "Within an `Extrude` scope, `AlongDistance` is the signed first-side extent" gives this side for a solid Extrude with direction-reversal flag `0` and the operation field at scope offset 26, 27, or 28 for a Join or Cut or at 28 for a New Body. For a New Body with the field at 26 or 27, an Intersect, a sheet Extrude, another prologue form, or flag `1`, the choice reports `feature.extrude-profile-face-side-assumed` with the faces that it passes over. The decoder takes the travel from the flag and the sign of the distance, and does not read the unit profile normal of the prologue. With flag `1`, that stored vector may be the travel direction instead of the profile normal: a Cut with flag `1` stores `-Z`. The end-cap reading reports `feature.extrude-profile-cap-faces-inferred` with the faces at the blind length outside the caps, the unreadable faces clear of the caps, and the number of planes and sides whose faces no member resolves and the transition neither deletes nor updates. When no cap selects such a face set and at least one member is resolved, the transition's deleted faces are the root's faces when they are as many unique preceding planar faces as root members, include every resolved face, and lie on the plane of the resolved faces. A Cut can also delete coplanar faces outside the selection; this reading reports `feature.extrude-profile-deleted-faces-inferred` with the coplanar faces that the transition updates and keeps and the candidates that the end-cap search passes over. When both readings give a face set and the sets differ, the root stays native. Each resolved member keeps its face at its member position, and the remaining faces take the unresolved positions in increasing stable face-slot order; a profile with two or more unresolved members reports `feature.extrude-profile-face-order-assumed`.

**Need.** The node grammar and the empty-lane binding of DR-170, so that each member's recipe selects its face. Extrudes of a body face whose outward normal is known, with the travel, for each of: direction-reversal flag `1`, a New Body with the operation field at scope offset 26 or 27, an Intersect, sheet geometry, and an operation field at another scope offset.

**Conflict.** None.

**Note.** On a plane whose preceding faces can be the profile, a search past a local cap of 256 faces or 256 caps on the plane, 4096 outline points, or 4096 edges on one face keeps the root native and reports `feature.extrude-profile-face-search-capped`. A root that stays native for a contradicting or unreadable face set, or for inferred faces that fill no member order or historical selection, reports `feature.extrude-profile-face-set-disputed` with the reason. Where the own faces of the recipes then give each member a face, the root takes these faces with `feature.face-recipe-own-name-assumed` in place of both reports. `feature.extrude-profile-face-set-disputed` stays when the end caps and the deleted faces state different face sets, when two cap selections differ, or when the inferred faces do not fill the members.

### DR-304. Fallback faces of Extrude bounded-face operands

**Question.** Which faces does an `Extrude` bounded-face operand select when its recipe nodes have no unique topology binding?

**Known.** The nodes of a bounded-face recipe name, by prefix-operand ordinal, faces around the boundary of the recipe's face. The own face of a start or termination recipe (`f3d.md` §3.1 "**Own face of a bounded-face recipe.**") replaces a fallback face. Without a unique binding and without an own face, the decoder selects faces with the candidate and support rules of `f3d.md` §3.1 that follow the alternate-selector proof, and tests the selection unless the grouped Design-reference intersection holds a face or the operand has alternate-selector candidates. The test takes the prefix operands that the nodes with a parsed clause structure name, by root, first prelude value and fan values, or every prefix operand when no node has a parsed structure, as naming faces around the selected face's boundary; a node without a parsed structure, or one that names an ordinal outside the operands, names none. Such an operand supplies the preceding-topology faces that its references with a nonnegative Design reference name; it contradicts nothing when a negative reference of it names a face, when another reference names no face, when a named face lies outside the preceding topology, or when a named face has no rebuilt boundary. The selection fails when every selected face has a rebuilt boundary and the selection shares no boundary vertex with the faces of one operand. A failing selection is withdrawn. The legacy start and termination candidate rule then gives the operand only a face that is not withdrawn and shares a boundary vertex with every such operand. The profile-group carrier rule pairs each member with the face of the same position in increasing stable face-slot order; it takes no face set that holds a face withdrawn from one of its members, or that pairs a withdrawn member with a face that does not share a boundary vertex with every such operand of that member. Each refused face or face set reports `feature.face-operand-fallback-contradicted`. The sketch-plane start and termination rules of the same scope can still select any candidate face, the withdrawn one included.

**Need.** The node grammar and the empty-lane binding of DR-170, so that each recipe binds its own face.

**Conflict.** `f3d.md` §3.1 resolves such an operand to the sole preceding candidate, or to the sole candidate that the transition chain changes. In a cut of two split top faces, that candidate is a side face that shares no boundary vertex with the faces of the recipe's prefix operands.

**Note.** A withdrawn selection reports `feature.face-operand-fallback-contradicted` with the faces of the operand that it does not touch.

### DR-171. Sketch support identity

**Question.** Which placement references join a Sketch to its supporting plane or historical face and the feature that produces that support?

**Known.** A Sketch scope references a paired placement record. Placement construction records carry a solved matrix, direct geometry references, and a base-level payload with additional record references. The 329-byte Sketch placement frame stores its origin in centimetres. The neutral Sketch frame origin is in millimetres.

**Need.** Controlled Sketch supports that independently vary the producing feature, selected face, and offset plane. The support identity must follow changes to the producing feature's parameters.

**Conflict.** None.

**Note.** DR-12 tracks placement construction types. Sketch support identity remains in the native placement construction record.

### DR-200. Fields of the class-387 and class-329 Combine prologues

**Question.** Do the class-387 and class-329 `Combine` prologues store the fields of the operand-list prologue?

**Known.** `f3d.md` §3.1 reads the operation at offset 21 with values one through three and keep-tools at offset 25 in the class-387 form, and reads keep-tools at offset 30 and the operation at offset 31 in the class-329 form. The operand-list form stores a zero-based operation at offset 21, keep-tools at offset 29, and the operation-entry count at offset 31.

**Need.** Controlled class-387 and class-329 frames, or a type-table rule that separates them from the operand-list form, with stored operations proved by result volumes.

**Conflict.** A class-387 frame with zero at offset 25 and bytes `01 00` at offsets 29 and 30 also satisfies the operand-list fixed fields. The two readings give different operation and keep-tools values. The rule that resolves a stored `Join` with kept tools to `Cut` applies only to the older forms and can follow from this difference.

**Note.** Class tags are local to a stream, so a class value does not identify a frame layout.

### DR-4238. Body display members outside type version `19`, and the opacity of coloured faces and transparent appearances

**Question.** Do the display flag and the opacity of a body-presentation record of a type version other than `19` have the meaning that they have in version `19`? Does the opacity of a body apply to the faces that have an appearance of their own? How does the opacity combine with an appearance that is transparent itself?

**Known.** `f3d.md` §3.1 "A body-presentation record of type" gives the members and their meaning in version `19`. Records of versions `13` to `18` store members of the same form at the same place, with a flag of `0` or `1` and an opacity from `0` to `1`. Records of version `10` store the flag in the same form and u32 `0` in the place of the opacity. The decoder applies the version `19` meaning from version `13` on and leaves the members of lower versions unread. It multiplies the opacity into the alpha of the display colours of the body and of its painted faces. It charges `appearance.body-display-assumed` for a body that a record of a version other than `19` hides or makes translucent, for painted faces of a translucent body, and for a transparent colour of a translucent body or of its faces. A visibility edit of a body with a record of a version other than `19` writes the hidden flag of the browser node and the display flag, and charges `writer.body-display-assumed` when the display flag changes. The native body-visibility record keeps the flag, the opacity, and the record version.

**Need.** A design with a hidden body and a translucent body, saved by a Fusion version that writes a body-presentation record of versions `13` to `18`, with the display state of each body. The same design with a record of a version above `19`. A design with a painted face on a body of opacity `0.5`, and a design with a transparent appearance on a body of opacity `0.5`, each with the display that Fusion shows.

### DR-201. Byte after the hidden flag of a Combine browser node

**Question.** What does the byte after the hidden flag of a browser node named by an operand-list `Combine` state?

**Known.** The byte is zero or one. It is zero when the tool body was hidden before the `Combine` and the feature consumes the tool. It is one in the other observed frames, including a consumed tool that was visible before the `Combine` and a kept tool that was hidden before it.

**Need.** Controlled bodies that vary visibility before and after the `Combine`, with keep-tools varied independently.

**Conflict.** None.

**Note.** The body-visibility join in `f3d.md` admits only the `0x01 0x01` member form.

### DR-271. Combine prologue under another base-type version

**Question.** Which lists does an operand-list `Combine` prologue store between the tool list and the target list when the version of its base type is neither `1` nor `2`?

**Known.** `f3d.md` §3.1 gives the lists that base-type versions `1` and `2` store.

**Need.** A save whose type table states another version of the base type, together with the created bodies and the consumed tools of its `Combine`.

**Conflict.** None.

**Note.** Without a known version the decoder tries three lists, then two. A two-list form without a companion reads the lists as the created-body and consumed-body lists and reports `feature.combine-middle-list-omitted-assumed`. DR-561 tracks the destination of a new-component request.

### DR-272. Prologue of a Combine frame whose byte 20 is one

**Question.** Which prologue does a `Combine` frame store when byte 20 is one, its fixed fields match both the standard and the operand-list prologue, and its lists do not complete the operand-list prologue?

**Known.** `f3d.md` §3.1 gives the standard and operand-list prologues. A standard join and an operand-list prologue with an empty property block both store `01 00 00 00 00` at offsets 20 through 24. An operand-list prologue without a companion can also store zero at offsets 26 through 32. In this overlap the standard reading gives a join whose keep-tools Boolean is the operand-list operation byte, so an operand-list cut reads as a join that keeps its tools. A complete list reading checks the ordered operation identities, the list rules, the counted GUID and the exact reference-table boundary, and §3.1 selects the operand-list prologue for a frame without an expanded named tail that it reads. A `Combine` cut with Keep Tools off whose tool splits the target into two bodies can store a frame in the overlap, and the operand-list reading gives that cut. A list reading needs one operation entry or more. A frame in the overlap whose lists do not complete the operand-list prologue is read in the standard prologue and reports `feature.combine-prologue-assumed`. DR-560 covers the expanded named tail. A frame whose lists match its operands but contradict other required list fields reports `feature.combine-operand-list-refused` when no prologue reads it.

**Need.** A frame of this kind with its operation and keep-tools state shown by result volumes or by a Fusion readback.

**Conflict.** None.

**Note.** For a non-operand-list Combine stored as Join with kept tools, a history transition that deletes no solid body states Cut and reports `feature.combine-kept-tools-cut-assumed`. A transition that deletes a solid body states Join. When the transition cannot be read, the stored Join is retained with `feature.combine-kept-tools-join-assumed`.

### DR-921. Tools of an operand-list Combine whose body recipes name model bodies

**Question.** When the browser-node slots of an operand-list `Combine` bind its tools and the body recipes of the scope name model bodies for the tools, which bodies does the `Combine` use as its tools?

**Known.** `f3d.md` §3.1 gives the slot rule and the body-recipe rules. The slots name bodies of the preceding history state, and the recipes name model bodies. The decoder takes the model bodies. The model bodies are distinct from the target.

**Need.** A Fusion readback of the tool bodies of such a `Combine`, compared with both bindings.

**Conflict.** None.

### DR-561. Destination of a Combine new-component result

**Question.** How does a Combine's new-component request identify the product definition and placement that contain its result?

**Known.** The operand-list prologue stores a new-component Boolean. With that Boolean one, the created-body list of the three-middle-list form names the browser node of each result body in the new component. A two-middle-list request can omit these nodes. The named tail can carry a distinct middle reference; it is separate from that browser node and remains located in the native scope. The Boolean operation and ordered target and tool selections remain readable.

**Need.** A complete identity join from the result browser node and named-tail references to the component and placement, including a request whose middle lists omit the node.

**Note.** The neutral Combine retains the new-component request, and the native operation retains the first created-body node as its destination browser node and the complete created-body list. The decoder reports `feature.combine-component-destination-assumed` for the unresolved destination placement and assumes the input component frame.

### DR-924. Body slot of a pattern copy that a Combine keeps

**Question.** Which body slot of its creating state does the browser node of a body-pattern copy name when that state inserts several bodies and the body is not history-only?

**Known.** `f3d.md` §3.1 binds an operand-list `Combine` tool through the single body that its creating state inserts, or through the history-only body-map pair of its body entity. A consumed pattern copy has a history-only pair and binds as the generated body of the pattern feature. A three-element body pattern makes two copies. When a later `Combine` keeps these copies as tools, the creating state of the copies inserts one body slot for each copy, and the body-map pair of each copy entity is not history-only. The selector of each pair is a key that selects one BREP body record. The index of that record is equal to the slot that the creating state inserts for the same copy.

**Need.** Body patterns whose copies a later feature changes before a keep-tools `Combine`, with the readback of each copy body, to show whether the body record index of the pair selector names the inserted slot in every history.

**Note.** When the consuming state is unavailable or creates a new component, the decoder falls back to the body browser node after the source creator in the bound history and charges `feature.body-tail-slot-assumed`. Otherwise, the design states the tools of such a `Combine` in the terms of the source alone, and the decoder reports `feature.design-operand-native`.

### DR-4445. Owner of an operand slot that the input state omits

**Question.** Which body owns a slot that an operand selects beside other slots, when the input state omits the slot and the stored topology gives it no single owning body?

**Known.** `f3d.md` "**Faces of a consumed body.**" gives the owner of a slot whose edge, loop, face, shell, and region records end at one body. The operand selects its slots in the ASM state before the feature, so that state holds the slot. The input state of the document is that ASM state without the bodies that earlier items consumed. It holds each slot of a kept body, so a consumed body is the likelier owner of a slot that it omits.

**Need.** An operand with slots of a kept body and of a consumed body, where the records of the consumed body change their owning body between two stored states.

**Conflict.** None.

**Note.** When a consumed body is one of the owners that the stored topology gives, or a consumed body of the same BREP is in every stored state that holds the slot, the decoder leaves the slot out of the pick and reports `feature.consumed-body-slot-assumed`.

### DR-560. Prologue of a Combine with an expanded named tail

**Question.** Does an expanded named tail select the complete operand-list prologue whenever its fixed prefix also matches the standard prologue?

**Known.** The expanded tail retains references outside the operand table. The complete operand-list reading supplies independent operation, keep-tools and new-component fields. `f3d.md` §3.1 selects the complete operand-list reading of a frame without an expanded named tail when the standard prologue also reads its fixed fields. The standard prefix can match only the initial bytes and give different control values. A component Join can store zero-based operation zero, keep-tools one and new-component one.

**Need.** Independent saves with expanded named tails across Boolean operations and tool-retention modes, including a frame whose complete operand lists contradict the standard-prefix reading.

**Note.** The decoder uses the complete operand-list reading for the expanded named tail and reports `feature.combine-named-tail-prologue-assumed`. The synthetic control test preserves the independent destination node and tail reference while requiring the Join, keep-tools and component-request values.

### DR-202. Fields of the older Shell frames

**Question.** Do the fixed-length `Shell` frames with a Boolean at offset 21 store the fields of the wall-slot form?

**Known.** `f3d.md` §3.1 reads offset 21 as the outward convention in the class-369/261 frame, and the decoder reads the same offset that way in the other fixed-length frames. The wall-slot form stores the tangent-chain Boolean at offset 21 and states the wall direction by which slot is present.

**Need.** Controlled frames of the fixed-length forms that vary the wall direction and the tangent chain independently, with result volumes.

**Conflict.** One byte offset has two meanings across the forms. The two meanings give different wall directions for a tangent-chain selection if the older frames store the newer field.

**Note.** No authored file has a fixed-length frame.

### DR-204. Row default flag and revision members of configuration tables

**Question.** What do a row `default` value `true`, a column `isCustom` value `true`, a nonempty `cachedRevIds` object, and the row `configRevisionId` state in a configuration table?

**Known.** Each row of a populated configuration table stores `default` `false` and a `configRevisionId` UUID that differs from the row id. Every column stores `isCustom` `false`, and `cachedRevIds` is `{}`. These values stay the same when the active row, one parameter cell, one suppression cell, one row name, one row copy, or one column target changes.

**Need.** A saved design with a row marked as the default, a design with a customized column, and a design saved again after changes to configured rows.

**Conflict.** None.

**Note.** The decoder retains these members in the native table document. A `default` or `isCustom` value `true` and each member of `cachedRevIds` emit `configuration.member-unassigned`.

### DR-4343. Empty part-number cell of a configuration row

**Question.** Does an empty `Part Number` cell of a configuration row state that the part number of the row is the row name?

**Known.** `f3d.md` §3.1 "**Component property groups.**" gives the stored part number of the root component. With an empty `Part Number` cell in the active row, the root component stores the name of that row, also when another row becomes active. The decoder reads an empty cell of a row that is not active as the row name.

**Need.** A saved table with two rows that have empty `Part Number` cells. Rename one row, then save the design once with each row active. Compare the stored part number of the root component with the old name and the new name of the active row.

**Conflict.** None.

**Note.** The decoder reports `configuration.part-number-name-assumed` for each empty `Part Number` cell of a row that is not active. An empty cell of the active row with a stored part number other than the row name reports `configuration.property-unprojected`.

### DR-4343A. Component property sets with a name

**Question.** What do the properties of a component property group with a nonempty set name state, and what do the properties of the empty set name other than `Part Number` and `Description` state?

**Known.** `f3d.md` §3.1 "**Component property groups.**" gives the form of a group and assigns `Part Number` and `Description` of the empty set name. A group with a nonempty set name has the same form.

**Need.** A saved component with one custom property in a named set and one more built-in property. Record each set name, property name, and value, and compare them with the stored groups.

**Conflict.** None.

**Note.** The decoder reports `assembly.component-property-unassigned` for each property of a named set, and for each property of the empty set name other than `Part Number` and `Description`.

### DR-4343B. Text in the head of a component aggregate

**Question.** What does the LP-UTF16 text in the head of a component aggregate of type version `20` or `21` state?

**Known.** `f3d.md` §3.1 "**Component property groups.**" gives the position of the text, after the property block and before the byte that is `0` or `1`. The text is two decimal numbers joined by an underscore. Other type versions store no text at this position.

**Need.** Two designs saved by a build that writes type version `20` or `21`, which differ in one component setting. Compare the text of the two saves.

**Conflict.** None.

**Note.** The decoder moves past the text and does not report it.

### DR-205. Entries of a modeled extended Thread prefix

**Question.** What do the two u64 values of each 16-byte entry after the entry count of an extended Thread prefix state?

**Known.** A modeled extended Thread stores one entry for each selected face, and a cosmetic extended Thread stores count `0` and no entry. The first u64 values of one thread are `1` on one face, `1` and `6` on two faces, and `1`, `6`, and `7` on three faces. The second u64 values of one thread are consecutive, and they increase through the modeled threads of a design in timeline order. The Design stream has no indexed record with a second value.

**Need.** Modeled threads on four or more faces, and the entity that carries a second value as its identity.

**Conflict.** An extended standard Thread scope with modeled flag `1`, a result state, and helical result faces can store entry count `0`.

**Note.** The decoder admits an entry count of `0` or one entry for each face-selection pair. It reads an extended standard Thread with modeled flag `1` and entry count `0` as modeled and charges `feature.thread-modeled-entries-absent`. It reads the thread class after the entries and keeps the entry bytes only in the retained source image.

### DR-897. Diameter of a fractional Thread nominal size

**Question.** Which diameter does a fractional Thread nominal size state?

**Known.** `f3d.md` §3.1 "The three LP-UTF16 fields are the designation, nominal-size text, and profile name" gives the fraction grammar and states the size in the units of the profile. A pipe thread with nominal size `1/8` stores major diameter `0.9728` cm; the fraction in inches is `0.3175` cm.

**Need.** Pipe threads of several fractional sizes and profiles, compared against the diameter the source application reports for each.

**Conflict.** None.

**Note.** The decoder projects the stored major diameter as the thread diameter.

### DR-206. Span of a two-sided to-object Revolve

**Question.** Which span between its two targets does a two-sided to-object `Revolve` keep, and which neutral extent states that span?

**Known.** `f3d.md` §3.1 "A to-object `Revolve` scope stores extent kind `1`" gives the side-one and side-two target groups. A scope whose two targets are exchanged stores the exchanged groups and produces the same body. For a New Body or Join profile on the XY origin plane revolved about the Y origin axis, the body of a scope with two different targets is a span of the revolution between the two targets, and the profile position lies outside that span. One rule gives the span for plane, face, and body targets: the travel leaves the profile toward the negative-normal side of the sketch plane, the span starts where the travel first reaches the target that it reaches second, and the span ends where the travel next reaches the other target. In that construction, a scope with one plane through the axis as the target of both sides produces the span from the profile position to that plane.

**Need.** Two-sided to-object scopes on another sketch plane or about a reversed axis, scopes with one face or one body as the target of both sides, and Cut or Intersect scopes, each with the resulting body geometry. A neutral extent for a span that starts away from the profile position: the neutral two-sided extent runs from the profile position to one termination on each side of the profile plane.

**Conflict.** None.

**Note.** The decoder states both targets as native options and projects a two-sided extent whose two terminations are unread.

### DR-172. Paired-locus dimension owner binding

**Question.** How does a paired-locus frame assign its dimension when its explicit owner reference names a later dimension and its paired header is followed by a parameter record?

**Known.** A dimension companion can contain a three-locus frame with a null locus of role `6` and two point loci of roles `0` and `1`. Its return run repeats the two point references in reverse order. The explicit owner reference names the owner of a later dimension whose expression is the name of the companion's dimension. The paired header is followed by the later dimension's parameter record and then its owner. The decoder retains the companion as a native dimension operand. The two distance constraints of the later dimension have neutral operands.

**Need.** Controlled linear dimensions with and without a dependent dimension must establish the relation between the containing companion, the explicit owner reference, and the following parameter and owner records.

**Conflict.** None.

### DR-4322. Companion of the records after a parameter with the null owner

**Question.** To which parameter companion do the locus groups, the construction recipes and the other records between a dimension or feature-input parameter with the null owner and the next owned parameter belong?

**Known.** A parameter with the null owner has no owner record and no companion. The locus groups after it name their Sketch and their loci, and no companion, owner or parameter. The owner role of a group with state mask `0` and a nonzero owner role states an auxiliary relation, which carries no dimensional parameter. A group with state mask `0x20` can carry the parameter of a linear dimension. An annotated dimension frame after it names the owner of its dimension. The order of the records is the same in the wide form and in the shorter forms. After a parameter of a shorter form, the decoder ends the payload of the companion before it. It reads the groups as sketch relations and each annotated frame without a containing companion, and it reads no locus pair there. After a parameter with the null owner, the wide expression trailer and document flag `0`, the payload of the companion before it continues to the next record that ends a payload. The groups, the locus pairs, the annotated frames and the recipes there belong to that companion. The decoder reports `parameter.companion-payload-assumed` for each stream with such a payload.

**Need.** A stored reference from a companion to the records of its payload, or a design in which a record after a parameter with the null owner carries the value of the dimension before it.

**Conflict.** The two readings differ in the containing companion of records with the same order.

### DR-240. Presentation frame whose label states another value

**Question.** Which dimension does a direct presentation frame govern when its label states a value that differs from the first following dimension owner's parameter?

**Known.** The opaque presentation bytes of a direct frame hold an LP-UTF16 label that states the governed parameter's expression. Under the first-following-owner rule, one parameter owner can receive two frames, and a frame can receive an owner whose parameter differs from its label. When one owner has several frames, the frame whose operand measurement equals the parameter governs it.

**Need.** Files with the direct two-operand frame form that create a dimension, delete or replace it, and save the document after each change.

**Conflict.** None.

**Note.** A frame can state `91.675 mm` with its two points 91.675 mm apart while its first following owner is a 5.175 mm parameter that a second frame also selects.

### DR-241. Flag byte of the Base Feature marked null reference

**Question.** What does the flag byte of the marked null reference in a `Base Feature` result-body envelope state?

**Known.** `f3d.md` §3.1 "A `Base Feature` scope records a result-body snapshot" gives the marked null reference of the ordinary form. Ordinary frames written by earlier releases store `0`. A 318-byte class-348/257 ordinary frame can store `1` and repeat its passive reference. One-body 331-byte ordinary frames from the current Fusion release, whose body is built in place, store `1` and repeat their body entity suffix. A 316-byte class-368/258 suffix result-body frame, whose body is a copy of a body in a referenced design, stores `1`. The count field of the inline-typed ordinary form stores a flag byte `0` or `1` before its count. A one-body inline-typed frame can store `1` and repeat its first run. The decoder reads the result runs of a flagged ordinary, inline-typed or suffix result-body frame as the ordinary result set and reports `feature.base-feature-null-flag-assumed`. Layout record `base_feature_wide_zero_body` in [the layout tables](../layouts/f3d.md) defines offsets 21 through 35 of the 262-byte wide zero-body form as zero; offsets 20 through 30 there have the layout of a marked null reference. A 262-byte wide zero-body frame can store `1` at offset 29 with equal current and preceding history states, or `0`. A 275-byte wide zero-body frame that holds a mesh body stores `1` at offset 29. The decoder keeps the wide zero-body frames with flag `1` as unbound stored-body scopes.

**Need.** Saves of one design that differ only in this byte, for example across Fusion releases or design options.

**Conflict.** None.

**Note.** DR-483 tracks a marked null reference whose byte after the flag byte is `1`. Unbound result references leave a Base Feature without its bodies, and the feature reports `feature.design-operand-omitted`.

### DR-1018. Flag byte before the Base Feature metadata record

**Question.** What does the flag byte before the shared metadata record of an ordinary `Base Feature` result-body frame state, and does flag `1` with empty modern body maps always identify the snapshot body as the model body?

**Known.** `f3d.md` §3.1 "A `Base Feature` scope records a result-body snapshot" places the byte after the repeated run. A `Base Feature` as created can store `0` there. A save after an Edit Feature on that `Base Feature` can store `1` and have no history-bearing BREP, empty modern body maps, and a snapshot body map whose one pair names the body entity suffix of the frame. The decoder selects the snapshot `.smb` set as the model body set in a stream whose modern maps all have zero pairs and empty basenames, that holds a `Base Feature` ordinary result-body frame with flag byte `1`, and whose snapshot maps hold at least one pair with every pair naming a body entity suffix of such a frame. A flagged frame with populated modern body maps keeps its modern selection.

**Need.** Further saves of designs whose `Base Feature` was edited after creation, with their modern and snapshot body maps, and saves of designs with a flagged frame and a populated modern body map.

**Conflict.** None.

**Note.** The decoder reports this selection with `design.flagged-base-feature-body-selected`. The `Base Feature` of such a design has no history partition, so its output state chain stays unbound and the decoder reports `feature.output-state-chain-unbound`.

### DR-1080. Two-sided distance Extrude with distances of opposite sign, with a draft or a wall thickness

**Question.** Where does a two-sided distance Extrude with distances of opposite sign put its solid when a side has a draft, and when it has a wall thickness?

**Known.** `f3d.md` §3.1 states that the two distances place the solid's ends at `AlongDistance` and at the negated `AgainstDistance` on the profile normal, with the solid between them. A controlled save confirms this for solid Extrudes with every sign pair (+20/−5, −20/+5, −20/−5 and +20/+5 mm give final bodies spanning 5…20, −20…−5, −20…5 and −5…20 mm), and two Extrudes of another design agree. The decoder reads distances of opposite sign as a one-sided Extrude from an offset profile plane at the nearer end. In the same save, an Extrude of −20/+5 mm with a 5° draft on side one spans −20…0 mm: the solid reaches the profile plane. Wall-thickness Extrudes of open chains of +20/−5 and −20/+5 mm span 5…20 and −20…−5 mm, but a wall-thickness Extrude of a closed profile of 50/−2 mm in another design records a body centre 25 mm above its profile plane. Recorded body centres are bounding-box centres in the controlled save, so that body spans 0…50 mm, not 2…50 mm; its parameter roles and extent form equal those of the open-chain Extrudes. The decoder keeps both forms native. A closed circle of radius 4 mm extruded +6/−2 mm with a 5° draft on side one and none on side two gives the side-one frustum from 0 to 6 mm without the cylinder of radius 4 mm from 0 to 2 mm. The same circle with a wall thickness of 1 mm at the same location on both sides spans 2…6 mm. In these forms the solid of the shorter side is removed from the solid of the longer side.

**Need.** Saves of drafted Extrudes with distances of opposite sign, with the draft on either side and with several drafts, and wall-thickness Extrudes with distances of opposite sign of a closed profile and of an open chain, with each wall location.

**Conflict.** None.

### DR-4564. Taper and wall of an Extrude to two planes on one side of its start

**Question.** Which solid does a two-sided Extrude to two planes on one side of its start plane make when a side has a taper, and when the two sides have different walls? Does the result reach the start plane?

**Known.** `f3d.md` §3.1 "Each side of a two-sided Extrude to two planes parallel to the profile plane ends at its own target plane" gives the span without a taper. Each side stores its own taper angle, wall thickness and wall location. The decoder gives the end of the neutral span the taper and the wall of the side with the farther target, and the start of the span those of the other side. Both tapers run from the start plane. It reports `feature.extrude-same-side-shape-assumed`.

**Need.** Saves of an Extrude to two planes on one side of its start, with the farther plane on the first side and on the second side, each with a taper on one side, with two different tapers, and with two different wall thicknesses, and the faces of each result body.

**Conflict.** None.

**Note.** DR-1080 asks the same for two distances that end on one side of the profile plane.

### DR-4240. Taper of the inner loops of a cut and of an intersection

**Question.** Does an inner loop of the profile of a drafted cut taper toward the material side, as in an Extrude that adds material, and does an intersection taper as an Extrude that adds material?

**Known.** `f3d.md` §3.1 "Within an `Extrude` scope, `AlongDistance` is the signed first-side extent" gives the sign for the outer loop of a new body, a join and a cut. An Extrude that adds material narrows its holes where its outer loop widens.

**Need.** A cut of an annular profile and an intersection, each with a taper of 5 degrees and with a wall thickness, and the radii of the walls that they leave.

**Conflict.** None.

**Note.** The decoder reads the taper of these Extrudes as the taper of added material and reports `feature.extrude-tool-taper-assumed`. A cut of sketch regions that one loop each bounds, without a wall thickness, carries no such loss.

### DR-1081. Assemble scopes with associated references

**Question.** What selects the `Assemble` scope tail that stores two associated references (the scope and its second connector's construction) and a closing self-reference?

**Known.** `f3d.md` §3.1 gives the tail grammar with associated-reference count `A` and closing flag `C`. Some `Assemble` scopes store `A = 2` and `C = 1`; others store `A = 0` and `C = 0`. The motion of a joint whose record stores freedom lanes is in §3.1 (Assembly operands); it is independent of `A` and `C`. Version-3 `Assemble` scopes with `A = 2` and `C = 1` occur with geometry-stream ASM versions 224.4 through 228.2. No file under `corpus/` stores a version-3 `Assemble` scope. The decoder admits an unlabeled `Assemble` tail with plain references, `A = 2`, `S = 1` and `C = 1` when the scope has type GUID `8DFDD543-F823-43AA-BDAF-C638E023F0A0` and the first associated reference and the closing reference name the scope; the version-3 grammar then reads the joint only when the second associated reference names the second connector's construction record. A version-3 tail with `A = 2` and `C = 1` keeps no scope when it stores `S = 0`, typed references, or a reference in place of the zero separator.

**Need.** Saves that differ only in the joint's motion type (cylindrical, pin-slot, planar, ball, and a slider along the y axis), with and without limits; saves that make the same joint from the joint tool and from the as-built joint tool; saves whose `Assemble` scopes differ only in what sets `A` and `C`; and version-3 saves with `A = 2` and `C = 1` that store `S = 0`, typed references, or a reference in place of the zero separator.

**Conflict.** None.

### DR-646. Entry order of a multi-body suffix result-body frame

**Question.** How does a `Base Feature` suffix result-body frame with more than one body order its body, repeated, and result entries?

**Known.** `f3d.md` §3.1 "A `Base Feature` scope records a result-body snapshot" gives the one-body suffix result-body form. The ordinary form stores each entry kind as one consecutive run. The decoder reads a frame with u32 `N` greater than `1` at offset 20 and its kind at offset `169 + 37N` as `N` body entries, the marked null reference, u32 `N`, `N` repeated entries, one zero byte, the metadata record, u32 `N`, and `N` result entries, and reports `feature.base-feature-suffix-run-order-assumed`.

**Need.** A controlled save whose Base Feature copies two bodies from a referenced design.

**Conflict.** None.

### DR-251. Compact parameter ownership and expression trailer flags

**Question.** Does the null owner of a compact null-owner dimension parameter mean that the parameter has no owner or that the frame does not store it, when the detached flag of its trailer is `0`? What does byte 0 of the ordinary compact owned trailer state?

**Known.** The specification states the compact null-owner parameter form and the class-`287` form, which both admit the trailers `00 00 00 00 00` and `00 00 00 01 00`. Linear Dimension, Diameter Dimension, and feature-input parameters in the compact null-owner form can store `00 00 00 01 00`; a run of five such parameters chains its expressions (`6.35 mm`, then each names the previous one). Byte 3 is the detached flag, which states that no record holds the parameter. The frames of this form store the null owner `u8 0` at offset 30 while their source kind names a dimension or a feature input. The decoder reads them without an owner binding and reports `parameter.owner-unstored` for each stream with such a parameter whose detached flag is `0`. Ordinary compact owned `Side1Offset`, `TangencyWeight`, `Linear Dimension`, and `Diameter Dimension` parameters can set byte 0 with the driven flag clear. The decoder retains each of these parameters under every source kind, reads the driven flag from byte 1, and reports `parameter.trailer-flag-uninterpreted`.

**Need.** A design with a compact null-owner parameter whose detached flag is `0`, with the owner that Fusion states for it. A controlled owned parameter save must identify the setting that changes byte 0.

**Conflict.** None.

### DR-1164. Third flag of the compact owned expression trailer

**Question.** What does the third flag of the compact owned expression trailer state?

**Known.** A dimension parameter in the ordinary compact owned form can store the trailer `00 00 01 00 00` or `00 00 01 01 00`. The fourth byte is the detached flag. The driven flag at byte 1 aligns with byte 6 of the wide expression trailer; under that alignment, the third flag is at the position of a wide zero byte. The decoder retains each of these parameters with its owner and reports `parameter.trailer-flag-uninterpreted` for each stream with such a parameter.

**Need.** A controlled save of an ordinary compact owned parameter that changes the third flag.

**Conflict.** None.

### DR-175. Ownerless fixed Fillet lanes across several operand groups

**Question.** How do ownerless fixed scalar lanes assign radius laws to several role-`0x0000000800000000` Fillet groups?

**Known.** The scalar records name the owning scope and have consecutive owner-local ordinals. Their scope reference table interleaves the scalar records with several counted operand groups. A scalar run can contain two values with two groups, or three values with three groups. The fixed single-group grammar reads these runs as a tangency weight and constant radius, or a tangency weight and two endpoint radii.

**Need.** A record discriminator or explicit assignment that separates per-group radii from a shared tangency weight and a multi-value radius law.

### DR-166. Pathless occurrence-placement control word

**Question.** What does the u32 after the empty path and separator in a pathless occurrence placement select?

**Known.** A pathless placement can store value `1` in the 25-byte prefix. Its two metadata UUIDs can equal the UUIDs of the corresponding repeated-target placement in another assembly. Its typed target, role, rigid matrix, and local owner close the placement frame. The decoder admits control value `1` and retains the complete frame.

**Need.** Pathless placements with another control value and an independently established placement relation.

**Conflict.** None.

**Note.** The empty-path control remains native. The target role binds the external placement independently of this control's meaning.

### DR-174. Ellipse-extrusion support chart and solved cache

**Question.** How does the neutral model retain an ellipse-extrusion support and its solved surface cache when each has a different U parameterization?

**Known.** `asm.md` §6.4 "A pcurve in a procedural support slot" and `asm.md` §6.6 "The compact layout above" define the native ellipse-angle U coordinate and the rational surface-cache parameterization. A support pcurve uses the construction chart. The decoder retains that native pcurve and the owning curve's solved 3D carrier. It leaves the support surface unbound and reports `geometry.procedural-support-chart-unresolved`.

**Need.** A neutral representation that retains both parameterizations and the cache fit contract, or an exact map from the construction chart to the cache chart.

**Conflict.** `cad-ir.md` applies a procedural carrier's solved cache at the construction parameters. Rational conic arcs agree with the analytic ellipse in position and use different parameters between arc endpoints.

**Note.** ASM GC-40 records the corresponding neutral-model question for a revolved conic.

### DR-176. Saved current-body state outside consumer selections

**Question.** Which saved state determines current body membership when the Body container, Design browser visibility, and terminal ASM state retain a body that the producer omits from its current view and STEP export?

**Known.** `f3d.md` §3.1 defines the Body-container membership and the consuming-scope join through whole-body selections and browser nodes. The separate browser segment carries body-entry state bytes. A state byte can distinguish body groups whose Design browser hidden flags agree. The byte's relation to body activity, display visibility, and timeline rollback requires a controlled comparison.

**Need.** Save a small design with several Base Feature bodies and a later new body. Save it before and after one multi-select Remove of several Base Feature bodies, then after a second Remove with another selected set. Record the visible and exported body counts at each save. Make separate save pairs that change one body's visibility, suppress and restore a Remove, and move the timeline marker before and after each Remove and to the timeline end. Keep geometry fixed within each pair. At each save, track each body's Design entity suffix, BREP basename, ASM body key, Body-container membership, consumer selection, browser state byte, and bound feature outputs. Compare complete Design and browser entries, selection reference runs, saved scene visibility, and ASM state membership. Establish which byte changes with removal independently of visibility and rollback, and verify its identity join on an independent design before using it to omit a body.

**Conflict.** The Body container and terminal ASM state can retain ten bodies in addition to the five bodies of the producer's current view and STEP export. Every record of the registered whole-body selection family in such a stream decodes, and its two Remove selections name two distinct browser nodes that the consuming-scope rule already covers.

**Note.** Preserve bodies while the browser-entry state and timeline endpoint remain unresolved. Creator family and container order supply comparison groups for the controlled saves.

### DR-4445A. Item that ends a hidden body that every read consumed run omits

**Question.** Which timeline item ends a hidden body that a `Combine`, `SurfaceStitch`, or join `Extrude` selects, when the consumed run of that scope omits the body, no companion `RemoveBody` scope of it names the body, and no other timeline item is known to consume it?

**Known.** `f3d.md` §3.1 "The paired untyped Body-container membership" gives the consumed runs of the `Extrude`, `Combine`, `SurfaceStitch`, solid primitive, `CoilPrimitive`, and `Pipe` scopes and the conditions that put the body outside the current model. A consumed run omits a body that its scope keeps. A `SurfaceStitch` keeps no input surface: its consumed run or a companion `RemoveBody` scope names each one. A `Loft`, `Revolve`, or `DeleteFace` scope can store a consumed run, and the decoder does not read it.

**Need.** The consumed runs of the other scope families, and a design whose hidden body is omitted by every one of these runs, with the bodies that Fusion shows after each item.

**Conflict.** The hidden flag and the Body containers put the body outside the current model, and the consumed run of the scope that selects it omits the body.

**Note.** The decoder ends the body at the first scope in timeline order that selects it and whose run omits it, and reports `design.consumed-body-end-assumed`. A scope that a PCB item owns stands at that item.

### DR-242. Thread face continuation through later topology rewrites

**Question.** Which stored relation carries a Thread selection from its result face to the selected region after a later operation rewrites that face?

**Known.** The ASM transition chain preserves stable entity slots across record updates. A later transition can retain the threaded cylinder's slot, axis, and radius while it updates that face, deletes another face, and inserts a replacement face. The Thread selection names its preceding topology. When every following transition keeps the selected face slot, its surface binding, and the bound surface record and its surface rows, the selected slot identifies the active face in the same BREP member (`f3d.md` §3.1 "A Thread input-face identity uses the stable entity slot").

**Need.** Controlled Thread designs followed by a split of the threaded face onto a new carrier, deletion of the threaded face, and motion of the threaded face, with the selected threaded regions identified before and after each operation.

**Conflict.** None.

**Note.** A following transition that drops the slot, rebinds its surface, or changes the bound surface record or its rows leaves the face unresolved with `feature.design-operand-native`.

### DR-244. Treatment edge proof without a transition

**Question.** Which stored relation selects a constant-radius treatment edge
when the operation transition carries no candidate for the group members?

**Known.** `f3d.md` §3.1 "The transition of a constant-radius `Fillet` feature states its edges" gives the transition proof. `f3d.md` §3.1 "A recipe-backed constant-radius group resolves by a chain proof" gives the radius-qualified chain and the single-member subset rule. `f3d.md` §3.1 "An edge operand whose program does not decode as the standard structured tail has six fallback candidate proofs" gives the operand-level proofs over changed reference-edge sets.

**Need.** Controlled constant-radius treatments whose transitions carry no candidates, varying member count and deleted-edge neighborhoods, with the selected edges identified before and after each operation.

**Conflict.** None.

**Note.** Operand-level selector, reference, and boundary-count proofs operate on changed reference-edge sets; the missing proof is a group-level assignment from those sets to deleted edges without transition evidence. A multi-member group without that assignment keeps its native selection.

DR-481 tracks a Chamfer group with two bounded-face members and a nonempty transition candidate set.

### DR-247. Top-level manifest lineage suffix semantics

**Question.** What meaning do the code units in the fixed terminal lineage suffix carry?

**Known.** `f3d.md` §1.3 defines the exact suffix bytes and their position after the terminal lineage URN. The suffix decodes as five UTF-16LE code units `HAAHA`.

**Need.** Documents with controlled metadata changes and the same terminal form.

**Conflict.** The byte sequence permits several scalar partitions.

**Note.** The reader preserves the complete manifest in the native archive payload.

### DR-249. Saved assembly state and joint activation

**Question.** Which saved assembly state selects the occurrence poses for an Assemble joint relation? Does the second flag byte of a version-4 or version-5 `Assemble` scope tail mark a joint after the saved rollback marker, as that of a version-3 scope does? Is an `Assemble` scope with the state bytes `01 00 00`, and one of version 5 with `00 01 00`, that of a suppressed timeline item? Which bytes does a version-4 `Assemble` scope of a suppressed timeline item store? Does a version-5 `Assemble` tail with `0` in place of the byte `1` before its two flag bytes store the flags at the same places? Do the occurrence paths of a version-5 scope with `s0 = 1`, `s1 = 0` and no suppression state byte name the operands of its connectors? Do those of a version-3 scope with the flag bytes `00 01`, `01 01`, or, without a suppression state byte, `01 00` name them?

**Known.** The version-three connector equation uses scope frames, four referenced angle and XYZ lanes, and facing. Ordered occurrence keys select the innermost child within one insertion, including inserted documents. A projected joint instance can keep a consumer-pose residual above 0.1 mm, or exceed that threshold under current carriers. An incomplete binding can be an open relation or a closing relation. The first flag byte of the scope tail is the no-result flag `s0` of the feature item tail. `f3d.md` "Assembly operands" gives the second flag byte of a version-3 scope. In versions 4 and 5 that byte is at the position of the rolled-back flag `s1`; the value `1` as the mark of a rolled-back joint follows there from version 3 and from the rule of the other feature item tails. A version-5 scope of a suppressed joint before the rollback marker stores `0`. A scope can store both flag bytes as `1`, or only the second; the relations of such scopes can close. The suppression, lock, and light bulb of a joint or a rigid group leave the joint record and its `Assemble` or `As-built` scope unchanged; `f3d.md` §3.1 "Each freedom entry stores the lock byte" places them in the motion record. Projection takes a joint or a rigid group without a read suppression byte as active and charges `assembly.joint-activation-assumed`, except where the active configuration or the tail state bytes of its scope state it suppressed. The decoder reads the state of version-2 and version-3 motion records, and reads none where the motion records of one joint store different states. The decoder states the connector operands without their occurrence paths and charges `assembly.connector-operands-assumed` where the two flag bytes are not `00 00` and the scope is neither a suppressed one with `01 00`, nor a version-5 one with `01 00`, nor a version-3 one that `f3d.md` reads with both the version-3 grammar and a fixed layout. This loss names no rollback. That version-3 scope keeps its occurrence paths, and the decoder charges `assembly.no-result-paths-assumed`. For a version-5 scope with `01 00` and no suppression state byte, the decoder states the occurrence paths and charges `assembly.no-result-paths-assumed`. A version-5 tail stores the byte `1` before its two flag bytes; the decoder reads a tail with `0` there and three zero state bytes with the flags at the same places, and charges `assembly.tail-marker-assumed`. `f3d.md` "Assembly operands" gives the state bytes and flags of a suppressed version-3 or version-5 scope. The form `00 01 00` with `s0 = 1` and `s1 = 0` is that of a version-3 joint of an inserted component, which the application shows with the suppressed health state. A version-5 scope can also store the state bytes `01 00 00` with `s0 = 1` and `s1 = 0`. The decoder reads a version-3 or version-5 scope with state byte 0 or 1 set in another form than those of `f3d.md` as suppressed, by the rule of the other feature item tails, and charges `assembly.joint-suppression-assumed`. It keeps a scope native that stores a state byte with `s0 = 0`, state byte 2 with state byte 0 or 1, or, in version 4, state byte 0 or 1. The feature of a joint or a rigid group whose read state holds a lock or a light bulb that is off states them as native options and charges `assembly.joint-state-native`.

**Need.** A byte-level saved-state selector with links from joints to occurrence-pose carriers. An `Assemble` scope of version 3 and one of version 5 with the state bytes `01 00 00`, and one of version 5 with `00 01 00`, with the suppression that the application shows. A version-4 and a version-5 `Assemble` scope of a joint after the saved rollback marker, with the rollback state that the application shows for its timeline item. A save of a version-4 `Assemble` scope whose timeline item is suppressed. A version-5 `Assemble` scope with `0` before its two flag bytes, and one with `s0 = 1`, `s1 = 0` and no suppression state byte, with the operands and the state that the application shows. A version-3 `Assemble` scope with the flag bytes `00 01`, one with `01 01`, and one with `01 00` and no suppression state byte, with the operands that the application shows.

**Conflict.** The full-path audit retains consumer-pose residuals of 17.8801954, 42.9906967, 40.0011250, 373.6835274, and 373.6835274 mm on joint relations. A relation can have a 6.50691939 mm current-carrier residual and a consumer residual below 0.0001 mm. Two relations whose scopes store `s0 = 1` and `s1 = 1` have residuals of 40 mm and 18.35 mm. An admitted relation has a current-carrier residual of 0.0405289814 mm.

**Note.** Scope-level closure counts describe selected carrier pairs. Emitted-joint closure uses the actual neutral occurrence containers and complete insertion paths. Nonzero tail states preserve the decoded alignment in a projected relation with assumed operand contexts. Admission uses byte grammar and binding evidence independently of pose closure. A relation whose inserted occurrence stores the identity can have a 1472.38643012 mm current-carrier residual; DR-116 covers it. DR-113 and DR-116 cover their separate placement questions.

### DR-4590. Senses of the motions of a motion link

**Question.** In which sense does each joint of a motion link move when the direction byte is `0`, relative to its connector axes? Does the byte at offset 101 of the 166-byte form of the relation record hold the direction, as the byte at offset 97 of the 202-byte form does?

**Known.** `f3d.md` "Assembly operands" gives the relation record of a motion link, its two freedom codes and its two values. The 202-byte form stores the direction byte at offset 97, with the values `0` and `1`. The known 166-byte form links two rotations in the same sense and stores `0` at offset 101. Each field of the 166-byte form from the first repeated joint reference to the second value stands four bytes later than in the 202-byte form, which places the direction byte at offset 101. The decoder applies this reading: it accepts `0` and `1` at offset 101 and reads `1` as opposite senses. The decoder reads the positive sense of each motion as the sense of its joint's own axis, with a positive ratio for direction byte `0` and a negative ratio for `1`. `assembly.motion-link-direction-assumed` counts the links.

**Need.** Saves of a motion link between two revolute joints and between a revolute joint and a slider, with each direction byte, whose first joint is driven to a nonzero value, with the application's placement of every occurrence. One of the saves has connector axes of opposite sense. A save of the 166-byte form whose link the application reads back as reversed.

### DR-4637. Active configuration row and the suppression byte of a joint

**Question.** Is a joint or a rigid group suppressed when the active configuration row states its feature active and the suppression byte of its motion record is `1`?

**Known.** `f3d.md` §3.1 "Each freedom entry stores the lock byte" gives the suppression byte and the suppression of the timeline item; a feature without a configuration cell is suppressed when either is set. The decoder keeps the state of the active row and charges `assembly.joint-suppression-conflict`.

**Need.** A configured design whose active row states a joint active and whose motion record stores the suppression byte `1`, with the suppression that the application shows.

### DR-4637A. Light-bulb byte 0 of a rigid group

**Question.** What does the light-bulb byte `0` in the motion record of a rigid group state?

**Known.** The motion records of a joint and of a rigid group have one type and one layout. A shown and a hidden rigid group store the byte `1`. The decoder reads the byte `0` as the light bulb of the group, states `f3d:joint_light_bulb` as `false`, and charges `assembly.rigid-group-light-bulb-assumed`.

**Need.** A rigid group whose motion record stores the light-bulb byte `0`, with the visibility that the application shows.

### DR-4637B. Motion record of a joint in another document

**Question.** What do the limits, the freedom values and the state of a motion record that names a joint of another document state for that joint in the design that inserts it?

**Known.** `f3d.md` "Assembly operands" gives the record and its references to the joint. The joint has a motion record in its own document. A freedom entry of the other record can store the word `1` with a value (DR-94).

**Need.** A design that inserts a design with a sliding joint, with the joint moved in the inserting design, and one with the joint locked or suppressed there.

**Conflict.** None.

**Note.** The decoder does not apply the values of the other record. It charges `assembly.joint-motion-record-unbound` where that record stores a limit, a freedom value, a lock, a suppression, a light bulb that is off, or another suppression or light-bulb byte than `0` and `1`.

### DR-250. Motion of a joint record that an Assemble scope does not bind

**Question.** When several version-3 `Assemble` scopes reference one joint record, which scope does its motion record bind, and do the other scopes take the same freedoms, limits, and rest state? Which operands and which motion does a version-3 scope take when it alone references a joint record at another index than the one before it, and the occurrence lists of that joint record are not those of its operand paths?

**Known.** An adjacent joint record has an index one less than its scope's, and its motion binds that scope. `f3d.md` "Assembly operands" gives the conditions under which a joint record at another index binds the one scope that references it. Several scopes can reference one earlier joint record in a design whose Design streams store no freedom entry, so the shared joint record shows no motion. A scope that alone references a joint record can store an operand path that does not read, and a second path that names the occurrence of the first connector of the joint record.

**Need.** A design whose shared joint record has a motion record with freedom entries, with the moving scope identified. A design with one scope whose operand paths and joint record name different occurrences, or the same ones in the other order, with the operands and the motion that the application shows.

**Conflict.** None.

**Note.** Scopes with decoded connector frames project a neutral relation that preserves their facing, angle, and offsets. Without a joint record that binds, the motion of an adjacent joint record supplies the motion when there is one; the relation is otherwise fixed. `assembly.connector-operands-assumed` and `assembly.motion-binding-assumed` record these assumptions. A scope that `f3d.md` reads with both the version-3 grammar and a fixed layout keeps its occurrence paths, and `assembly.motion-binding-assumed` alone records the assumption.

### DR-1187. Forms of a GeometricRelationship scope other than a planar or cylindrical mate

**Question.** What do relation code 6, the center relation record, the tangent relation record, the angular relation record that names a reference face, flip words 1 and 2 on normal alignment (`Aligned` vs `Opposed`), and relation code 3 with a non-zero `Offset` state about their operands?

**Known.** `f3d.md` "Assembly operands" gives the planar and cylindrical mate with relation codes 5 and 3, and gives the record counts of the center, tangent, and angle scopes. Relation code 6 occurs only with point-data records of reference type 5. Its relation record has type `019B95B1-BD83-4A94-9490-F43DD0E6B624`, version 0, and length 170 bytes. The most likely reading treats its owner’s `Offset` parameter as a linear distance in centimetres. The scope decoder reports this assumption, and reports a code/reference-type mismatch for codes 3 and 5 with a type other than 11 or code 6 with a type other than 5, as `assembly.geometric-linear-assumed`. Single-constraint scopes project to `Joint` (`Coincident` with `alignment: None` and `assembly.geometric-alignment-native` for planar code 5; `Concentric` with `assembly.geometric-alignment-native` for literal zero `Offset` and `Native("f3d:geometric_cylindrical_offset")` with `assembly.design-joint-unprojected` otherwise for cylindrical code 3; `Native("f3d:geometric_linear_6")` with `assembly.design-joint-unprojected` for code 6; and `Angle` for angular), while multi-constraint and unread scopes stay `Unresolved` with `Role::Assembly`. The center and tangent scopes store no owner and no parameter. The angle scope that names a reference face stores a reference-entity record.

**Need.** Saves of a mate between circular edges, a center constraint with a different number of selected faces, a tangent constraint with the all-faces option on, an angle constraint with the reference face changed and with a flip, a cylindrical mate with a non-zero `Offset` (comparing face normal sense and radial or axial offset), and a planar mate with both flip words (comparing outward face normals in the solved pose), each with the relation record and the pose of the moved occurrence.

**Conflict.** None.

### DR-1188. Displayed poses that disagree with the entry of the last scope

**Question.** Which state makes the displayed pose of an inserted component differ from the entry of its last `GeometricRelationship` scope, and where does a file store the suppression of such a constraint?

**Known.** `f3d.md` "Assembly operands" gives the entry as the solved world pose. A `Move` feature, a rigid joint, and suppression of the constraint leave the entry unchanged. One design stores a displayed pose for each of its 10 moved inserted components, at scene path `[3, insert record index - 3]`. For 5 of them it equals the entry within the stored float precision. For the other 5 the translation differs by less than 1 mm or by more than 1 mm, and the rotation by up to 1e-2. Those 5 include scopes with one constraint and scopes whose other operand a scope also moved. The other design stores no displayed pose for its moved operands. A save of a suppressed constraint stores zero in both tail suppression bytes.

**Need.** Saves of inserted components that store the scene displayed poses, with a chain of two constraints on inserted components, a constraint after a hand move, and a suppressed constraint, each with the entry, the displayed pose, and the timeline record that differs between the suppressed and unsuppressed save.

**Conflict.** None.

### DR-248. Legacy closing references and six-name placement bindings

**Question.** How does the closing reference of a 531-byte legacy placement select an owner other than target `4`, and how do the instance key and metadata UUIDs bind the six-name envelope?

**Known.** `f3d.md` §1.4 "The source-placement generation inserts a source-placement flag" defines independent source and local placements in the attributed envelope. "A leading-flag local component occurrence" defines the corresponding local owner carrier. In a pair of saves of a construction that places two inserted parts 10 mm along each owner's local X axis, Owner B is nested inside Owner A. Owner B's CommonData path and display row agree on its world frame. Capturing Owner A's translation changes its closing local matrix and moves both inserted parts by `(20, 30, 50)` mm. The inserted-part source and local matrices stay equal across this pair. A role-matched 531-byte matrix carrier can have a non-null closing target other than `4`. A root can contain plain version-2 placement carriers with an extra byte before the metadata count, and version-2 six-name matrix carriers. The six names are `Appearance`, `Geometry`, `PhysicalMaterial`, `Properties`, `StructureChange`, and `Transform`.

**Need.** Close each complete plain or six-name indexed span through its registered type, occurrence role, and local owner. Vary the inserted child's local placement and selected captured state separately, with an independent scene or joint frame. Bind the six-name instance key and both metadata UUIDs through controlled repeated insertions, tracked-channel changes, and joint operand paths. A 531-byte legacy carrier with a closing target other than `4` requires an independent owner-relative pose.

**Conflict.** None.

**Note.** Equal source and local matrices establish the child frame of this nested construction. The event represented by a differing inserted-part source frame remains open.

### DR-252. Saved scene framing and state selection

**Question.** How do enclosing node and attribute frames delimit the saved world stream, which saved state do displayed overrides represent when their poses differ from Design carriers, which scene paths descend beyond the neutral occurrence tree, and what does the tagged path suffix name?

**Known.** Transform rows close through their complete local grammar in `f3d.md` §1.1.4. A world stores transform rows in its root scene and in member scenes. A world can also store `OverrideInActivatedVisibilityAttribute` with a path of five elements. `FOverrideProteinEffectAttribute` names can occur in the same Component serializer region as transform rows. Nested world objects contain `WorldSerializerEndMark` strings. Override paths can store a tagged pair suffix of up to 14 elements. The low indices of these pairs match no carrier of a neutral occurrence under the untagged prefix.

**Need.** Controlled saves that vary one node attribute, the active captured position, or one occurrence depth at a time. Pair each stored scene with its Design carriers and complete serializer boundaries.

**Conflict.** Displayed matrices and stored Design world poses can differ.

**Note.** The native source image retains enclosing node frames, visibility attributes, and material override attributes. Member scenes retain their separate saved state.

### DR-253. Typed occurrence path identity-pair words

**Question.** What does the u32 pair word after each u32 `2` in a positive-count typed occurrence path state, and how does it affect binding?

**Known.** `f3d.md` "Assembly operands" gives the two pair words of a typed path record. Each word is `0` or `1`, and the records of one continued path store the same pair. Live version-4 paths of type `96CBEA21-17E0-4BCB-BA77-04EA87B47934` can store `(1, 1)` (encoded as `0x0000000100000002` between the two GUID pairs and u32 `1` after the second `u32 2`); other typed paths store `(0, 0)`. Each path has one or two occurrence keys and four identity GUIDs. Each 425-byte path is bounded by its indexed wrapper. The `(1, 1)` paths belong to 806-byte Assemble scopes whose occurrence keys resolve and whose connector frames at current occurrence poses satisfy the joint relation in "Assembly operands". The decoder reads the occurrence and identity GUIDs of a path with word `1` as it reads them with word `0`, projects the joint, and charges `assembly.operand-path-word-assumed`.

**Need.** Make controlled saves of one joint between two fixed component occurrences. Give each occurrence an identity-transform child with a coincident connector. In separate saves, change the first operand from its root connector to its child connector, then change the second operand in the same way. Hold both connector matrices fixed. In further independent saves, update only the first component revision, only the second component revision, and only the joint suppression state. Create two component configuration rows with equal geometry and equal connector matrices; switch each operand between those rows independently. Compare both pair words and all five GUID fields with the baseline. Obtain both `(0, 0)` and `(1, 1)` and establish which controlled changes affect each word so a writer knows when to emit word `1`.

**Conflict.** None.

**Note.** The decoder projects joints backed by paths with word `1` and charges `assembly.operand-path-word-assumed`.

### DR-255. Decal target selected by a face-recipe entity selection

**Question.** What does a Decal target group carry when a member is a persistent entity selection whose identity record holds a face recipe instead of a whole-body recipe envelope, and which faces does it select?

**Known.** `f3d.md` §3.1 "A `Decal` scope is a presentation timeline object" gives the scope prefix layouts and a target group with role `0x0000000400000000` whose whole-body recipe envelope members identify faces. A target group can have a member `N` of another form. The records `N` through `N + 3` follow the entity-selection frame: a prefix with an asset GUID and a context GUID, the paired header `N`, and the nested records `N + 1` and `N + 2`. The identity record `N + 3` is 90 bytes long and contains a `face_recipe_data` program. Record `N + 4` stores the same asset and context GUIDs. The entity-selection frame grammar admits 29-byte and 45-byte identity records and the 49-byte class-338 sketch-curve identity with a class-361 identity record, so this member decodes as neither an entity-selection operand nor a body-recipe operand.

**Need.** Make controlled saves of one Decal on one planar face and on one cylindrical face. Compare the target member records with the whole-body recipe form. Establish the grammar of the 90-byte identity record and of record `N + 4`, and how the face recipe resolves to faces.

**Note.** For a Decal with no decoded placement record, the decoder projects the Decal with its image and a native face selection and records `feature.design-operand-native`. DR-484 covers a Decal with a decoded placement record.

### DR-484. Decal placement record fields and the scope code

**Question.** What do the Decal scope code, the three bytes after `V`, and the unnamed placement-record fields select? Do the second and third of the three bytes reverse the image width and height? Does the direction of `N` against `U x V` state a mirrored image? Does `N` point out of the target faces when the covered triangles do not prove it? Do type versions `5` and `6` of the placement record store the members of version `7` without one or both of its separate zero bytes, and which placement records store other counts of zero bytes before the f32 value, between the trailing references, or before `N`? What is the placement-record layout of a typed Decal?

**Known.** `f3d.md` §3.1 "The image-asset record index also names a Decal placement record" gives the placement record. The scope code between the image-asset reference and the target-group reference stays `0x01` while the decal moves, rotates, flips, changes scale, and changes from a planar face to a cylindrical face. Decal scopes also store the codes `0x00`, `0x60`, `0x7D`, and `0xE2`. Reversing the decal x axis negates `U` and leaves the three bytes after `V` at `01 00 00`. The decoder keeps the three bytes in the native `flag_bytes` field. `N` has the direction of `U x V` on the default, moved, scaled, and cylindrical placements and the opposite direction when the decal x axis is reversed. The decoder keeps a placement record whose `N` is at an angle to `U x V` and reports `appearance.decal-placement-normal-assumed`. The two f64 values after the first trailing reference are the in-plane coordinates of `O` on a planar face and `(0.25, 0)` on a cylindrical face; the f32 value is `1.0` at opacity `1.0`. The decoder assumes that type versions `5` and `6` store the members of version `7` in the same order, without the zero byte before the f32 value, and version `5` also without the zero byte before the last reference. It does not select the counts by the type version. It reads the counts of zero bytes before the f32 value, before the last reference, and before `N` as one of `1, 1, 4`, `0, 1, 4`, `0, 0, 4`, `1, 0, 4`, `1, 1, 5`, and `1, 0, 5`: the first of these with which each reference reads, each number other than the `(u, v)` pairs is finite, `N` is a unit vector, and the record ends at the image-asset record. It reads a placement only when exactly one record has the image-asset index and the placement prefix. It reads each reference in the form of the references of the Decal scope: eleven-byte marked, or 51-byte typed with the type of its role. In a record with typed references, the decoder reads a 51-byte reference at offset 21 and the vertex count at offset 72. It finds the record by its image-asset index. It reports `appearance.decal-placement-layout-assumed` for a record that the type table does not register with that type and type version `7`, for a record with typed references, and for counts other than `1, 1, 4`. It does not compare the scope reference with the Decal scope, or the target of a marked reference with the type of its role. The turn of the covered triangles proves that `N` points out of the target faces (`f3d.md` §3.1 "The image-asset record index also names a Decal placement record"). The `(u, v)` pairs put `v` against `V`. When a covered triangle has a vertex outside the decal, no area, or the other turn, the decoder reads `N` as the outward face normal and reports `appearance.decal-placement-orientation-assumed`. The decoder reads a second or third byte of `1` as a reversed width or height, and reports the same loss for that reading. The decoder keeps the frame of a decoded placement record in the native `placement` field, and states a Decal with its image asset, its resolved target faces, and that placement. A Decal with no decoded placement record has no stated placement.

**Need.** Controlled saves of one Decal with the dialog flip controls, an opacity other than `1.0`, and face chaining, one save with a placement record of type version `5` and one of version `6`, and one save from a file generation that writes typed references. Compare the scope code, the three bytes after `V`, the unnamed fields, the zero runs before the f32 value, before the last reference, and before `N`, and the rendered image orientation across the saves.

**Conflict.** None.

**Note.** The decoder reads the pixel size of the image from its PNG or JPEG header. It states a mirrored image where an odd number of these hold: the second byte after `V` is set, the third byte is set, `N` is opposite to `U x V`. It keeps the scope code and the first byte as the Decal options `f3d:decal_scope_code` and `f3d:decal_flag`.

### DR-294. Flag bytes of the three-flag Loft prefixes

**Question.** Which Loft settings do the three flag bytes at offsets 21 through 23 of the three-flag compact `Loft` prefix and at offsets 25 through 27 of the three-flag standard `Loft` prefix select?

**Known.** `f3d.md` §3.1 "The compact fixed-prefix `Loft` scope has ten zero bytes" gives the flag positions. The three-flag compact form stores `01 01` and a byte `0` or `1`. The decoder records `feature.loft-settings-assumed` with the three flag bytes for each scope in either form and projects the Loft with closed false, ruled false, and linearize false.

**Need.** Saves of one three-flag `Loft` that change closed, solid, ruled, and linearize one at a time, each recording the three flag bytes.

**Conflict.** None.

**Note.** None.

### DR-331. Fields of the Loft scope body

**Question.** Which Loft settings do the first three of the four prefix flag bytes, the fourth of them and a stored end condition in a scope type version other than `9`, the head words of an end condition, the condition values above `5`, the reference after the six bytes, the last four of the six bytes between the rail list and that reference of the `Loft` scope body, and the first two of those bytes in the three-flag forms select, and what does the section record `N` of a section-list entry store?

**Known.** `f3d.md` §3.1 "The `Loft` scope body starts after the result-operation u32" gives the field order, the end conditions, and six condition values. The four standard-prefix flag bytes at offsets 25 through 28 can all be `01` in a new-body Loft whose output body is a sheet body. The first head word is `-1`, `0`, or `1`. The third head word is `0` in a Loft with the default edge alignment and `2` in a Loft whose start alignment is Align Edges. The container generation that omits the condition stores no other condition. Its scope type version `8` has the compact form with four flag bytes, and version `7` has three flag bytes. The decoder leaves a condition of another value, a point condition of a profile section, a profile condition of a point section, an omitted condition, or the condition of an end whose owner reference the scope does not list unstated with `feature.design-operand-omitted`, and it reports a third head word other than `0`, and the merge setting of the three-flag forms, with the same code. A section record `N` stores an indexed header, 18 zero bytes, a reference to the scope, a reference to group `N+1`, and a u32 word. The decoder reads the rail list and the section list (emitting `feature.loft-lists-unresolved` when the section records are empty), takes construction-operand group `N+1` as the section group of section-list entry `N`, projects `ROLE_0X21` point sections as `start`/`end`, keeps the other fields in the scope bytes, and projects the Loft with ruled false and linearize false. In the standard and compact forms it states closed from the closed flag and the body form from the solid flag of `f3d.md` §3.1. In the three-flag forms the result bodies give the body form. When the solid flag stores another value, or an output body or the result operation contradicts it, the design states the body form of the result bodies and reports `feature.sweep-result-mode-inferred` with that flag. It reports the same code when no result body is resolved and a non-new-body operation requires solid bodies. A closed flag of another value leaves closed unstated.

**Need.** A save of a version-`8` `Loft` scope without the tangent-edge merge, saves of one `Loft` from a body edge that set each edge alignment at each end, saves that change one guide setting, ruled, and linearize one at a time, and saves of a three-flag `Loft` that change closed, each recording the scope body.

**Conflict.** None.

### DR-332. Role `0x7` of a Loft rail group

**Question.** What does role `0x0000000700000000` of a Loft rail-list group state that role `0x0000000500000000` does not?

**Known.** `f3d.md` §3.1 "A `Loft` has at least two sections" gives the rail list and the centerline reference. A centerline group and a rail group with one sketch curve or one model edge have role `0x0000000500000000`. A rail list with two or more entries can hold role-`0x0000000700000000` groups, and those groups are rails. The decoder reads a sole rail-list entry of role `0x0000000700000000` as a rail and records `feature.loft-rail-role-assumed`.

**Need.** A save of a `Loft` with a role-`0x0000000700000000` rail group. Candidates are a rail that is a chain of several edges or curves, and a rail picked before the sections. Each save records the rail list, the reference at offset 33, and the group roles.

**Conflict.** None.

### DR-313. Corner type of a Thicken without a corner byte

**Question.** Are the corners of a `Thicken` whose scope has no corner byte sharp or rounded?

**Known.** `f3d.md` §3.1 "A `Thicken` scope primary frame stores nine zero bytes" gives the corner byte and its two values. Scopes of type version `0` have no corner byte, and scopes of type version `1` have one. For a scope without the byte, the decoder leaves the corner law of the `Thicken` absent.

**Need.** A `Thicken` without a corner byte whose selected faces meet at an edge that is convex on the thickened side, with its result body.

**Conflict.** None.

### DR-314. Optional u32 zero of the Thicken scope frame

**Question.** What does the u32 zero that can follow the marked scalar reference of a `Thicken` scope encode, and which scopes store it?

**Known.** `f3d.md` §3.1 "A `Thicken` scope primary frame stores nine zero bytes" gives the field and the three counted reference runs that follow it. The decoder reads scopes with and without the field and keeps no value from it.

**Need.** `Thicken` scopes that store a nonzero value in the field, or saves of one `Thicken` from application versions whose frames differ in the field.

**Conflict.** None.

### DR-503. Thicken identity runs and incomplete construction references

**Question.** Which entities do the first counted prefix run and unmatched Thicken prefixes identify, and how do incomplete group definitions select their operands?

**Known.** Result words `1` through `4` select join, cut, intersect and new-body construction. The third counted run selects a Boolean body group. The first run retains its reference indices on the native Thicken record. The decoder projects an unmatched prefix with `feature.thicken-frame-assumed`. Missing or ambiguous scalar definitions retain the result, flags and groups with `feature.thicken-thickness-unresolved`. Incomplete input and target groups retain their scope expressions with `feature.design-operand-omitted`. Zero or overflowing converted thickness retains its source scalar with `feature.design-operand-omitted`.

**Need.** Controlled saves that change the first-run identities and reference definitions independently, plus additional closed prefix forms.

**Conflict.** None.

**Note.** A retained group can bind to an earlier body recipe. A retained scope expression keeps the decoded construction available when that binding remains unresolved.

### DR-269. Marker-one Revolve frames of other lengths

**Question.** Which field layout does a `Revolve` scope use when it has the marker-one prologue and a token-independent frame length other than 345, 355, 367, 351, 373, 384, or 388? Does extent kind `1` state a turn to an object in a scope that has no target group?

**Known.** `f3d.md` §3.1 gives the marker-one form a 345-, 355-, or 367-byte token-independent frame, and the referenced-angle form, which shares the marker-one prologue through offset 32, a 351-, 361-, 373-, or 384-byte (9-reference boolean) frame; `350`, `361`, `372`, `379`, and `383` are handled as referenced-angle or unmarked-revolve constructions. The 388-byte frame is that of a Symmetric scope. The decoder reads a frame of another length with the marker-one field offsets and records `feature.revolve-layout-assumed`. It leaves two frames unread and charges `feature.revolve-frame-unmatched`: a 346-byte frame of type version `2` with six ordered references, which has the referenced-angle prologue, and a 377-byte frame of type version `1` with eight ordered references, which stores extent kind `1`, an angle owner of `2π`, and no target group.

**Need.** A Design stream with a marker-one `Revolve` scope of another token-independent length and the feature's parameters as the application shows them. A version-1 Boolean scope with extent kind `1` and its extent setting.

**Note.** None.

### DR-4613. Two Sides Revolve angles without a positive sum

**Question.** Which span does a Two Sides `Revolve` scope store when the travel of side one is negative, or when the sum of the two travels is zero or negative?

**Known.** `f3d.md` §3.1 "A marked Symmetric or Two Sides fixed-angle `Revolve` scope" gives the two angle owners and a negative opposite travel. The decoder reads a scope whose side-one travel and sum are positive, and records `feature.revolve-frame-unmatched` for the other scopes.

**Need.** A Two Sides `Revolve` with a negative side-one angle, and one whose negative side-two angle is larger in magnitude than the side-one angle, each with the resulting body geometry.

**Note.** None.

### DR-657. Referenced-angle Revolve direction kind 1 and second tail reference

**Question.** What does direction kind `1` at offset 33 of a referenced-angle `Revolve` scope select? What does the second marked reference of the 88-byte tail of a 361-, 379-, or 383-byte referenced-angle frame name? Which frame does an unmarked Symmetric `Revolve` scope have when its fixed tail stores a null byte in place of the second reference, and which frame does an unmarked Two Sides scope have?

**Known.** `f3d.md` §3.1 gives the referenced-angle form direction kind `0` or `1`, and the 361-, 379-, and 383-byte frames the 88-byte fixed tail. Direction kind `1` occurs with a full turn, where the swept solid is the same for each direction. The decoder reads direction kind `1` only for a full turn and leaves a partial-turn scope with direction kind `1` unresolved. The second tail reference names a record index of the same Design stream that is not an ordered scope reference. The decoder reads the 361-byte frame with the 351-byte fields, the 379-byte frame with the unmarked-revolve 369-byte fields (not the referenced-angle layout, although the loss message names referenced-angle), the 383-byte frame with the 373-byte fields, and shorter 350- and 372-byte referenced-angle frames, recording `feature.revolve-layout-assumed` with the target. `f3d.md` §3.1 gives the 400-byte frame of an unmarked Symmetric scope. The null byte is ten bytes shorter than the reference, and the decoder reads a 390-byte frame with nine ordered references at the offsets of the 400-byte frame and records `feature.revolve-layout-assumed`. An unmarked scope with the Two Sides flag stays undecoded with `feature.revolve-frame-unmatched`.

**Need.** One referenced-angle `Revolve` saved with a partial turn in each direction, once with direction kind `0` and once with direction kind `1`, and 361-, 379-, and 383-byte referenced-angle scopes with the records that their second tail references name. One Symmetric and one Two Sides `Revolve` that cut a body, each with its profile and its axis in the component of the `Revolve`.

**Conflict.** None.

### DR-270. Curve order of a self-crossing stored profile loop

**Question.** Does the listed curve order of a self-crossing stored profile loop identify which atomic sketch regions the loop selects?

**Known.** No source file has been checked against this relation. The decoder takes as its hypothesis that a stored loop that matches no single arrangement face lists a curve identity for each boundary use of every selected region. When exactly one set of atomic faces uses only the listed curves, each as many times as the loop lists it, the decoder selects that set and does not read the order. A face that encloses an island is assumed not to be selected and is no candidate; at least two candidates are required. Two sets with equal counts and a curve that is not a line or circular arc leave the loop unresolved. The count rule does not distinguish selections whose faces share all curves.

**Need.** Make controlled saves of a square sketch with both diagonals. In separate saves, one through-cut Extrude selects all four triangles, one selects two opposite triangles, and one selects two adjacent triangles. Compare the stored loop entry order and counts of each save with the face boundaries.

**Conflict.** None.

**Note.** The decoder reports `feature.profile-crossing-loop-assumed` for each selection that takes regions from this rule. When an Extrude selection resolves to whole stored profile loops, alone or as regions of an outer loop with hole loops, the decoder also compares the faces its transition changed on planes parallel to the Sketch. It selects each atomic region bounded only by the loops' curves whose interior point a face on such a plane held before the transition and no face holds after it, and reports `feature.profile-cut-regions-assumed`. When no such selection exists and the Extrude is a Cut, it also takes the removed atomic regions of every non-construction Sketch curve, provided at least one taken region uses a curve outside the stored loops. A region that a plane gains refuses the reading. A region that one plane holds on both sides while another removes it refuses the reading. A region that planes hold on both sides and none removes stays unselected, and so does a region that no face on such a plane holds before or after the transition. This selection also reports `feature.profile-cut-regions-assumed`.

### DR-372. Flagged mesh scope prefix

**Question.** What does the u32 in the flagged mesh feature scope prefix mean?

**Known.** The flagged scope stores a u32 before its body count. The decoder retains the u32.

**Need.** Controlled saves that vary the flagged prefix and establish the u32 meaning.

**Conflict.** None.

**Note.** The decoder reports `mesh.scope-prefix-uninterpreted`.

### DR-4169. Frame, currency, and empty form of a mesh stored in the Design stream

**Question.** Which bytes of the mesh record of a `Mesh` scope place its vertices in the design, what do the constant words of its topology block state, which record states whether its mesh is in the current model, and where does a record with coordinate count `0` store its mesh?

**Known.** `f3d.md` §3.1 "A `Mesh` scope stores one triangle mesh in its Design stream" gives the record. The stored box equals the extent of the stored vertices. The decoder reads the vertices in the design frame and charges `mesh.inline-frame-assumed`. Two records besides the scope reference the mesh record: one of type `F9CB8717` of add-in `CommonData`, and one of type `878C70A7` version `3` of add-in `Fusion`. The decoder states every mesh of this form as a mesh of the current model, also where its scope is suppressed or rolled back or a later item changes or removes the mesh, and charges `mesh.inline-current-assumed`. It keeps a scope whose record stores coordinate count `0` as a native feature.

**Need.** One design with a moved mesh of this form, with its position before and after the move, one design each with the `Mesh` item suppressed and with the mesh removed by a later item, with the displayed meshes, and one design whose mesh record stores coordinate count `0`, with the displayed mesh.

### DR-478. Empty mesh-import source lists

**Question.** Does an empty body-reference run identify an import whose source was removed, or an import that introduced no body?

**Known.** A Base Mesh Feature can store body count zero while its operation scope remains in the timeline. Its scope identity identifies the retained import source.

**Need.** Controlled saves of a newly created empty import and an import whose last body was removed, with their operation scopes compared.

**Conflict.** None.

**Note.** An import without a joined tessellation keeps its native operation, and the decoder reports `feature.native-value-omitted`.

### DR-473. Copied mesh state under an older import

**Question.** Did the mesh operation change a mesh body that names the state that the operation makes, where the body is newer than the operation scope and its import scope is older?

**Known.** `f3d.md` §3.1 "The current mesh body count is the sum of the body counts in the mesh collections" gives the body that an operation changes and the later copy, whose feature scope is newer too. In the remaining case, the import states the mesh and the decoder reports `feature.mesh-import-state-assumed`.

**Need.** A save in which a mesh body of an import is copied after a mesh operation changed the original.

**Conflict.** None.

### DR-474. Zero byte of a mesh reduction

**Question.** What does the zero byte at offset 36 of a `MeshReduce` scope store?

**Known.** `f3d.md` §3.1 "A `MeshReduce` scope stores the tolerance owner reference at offset 21" gives the fields around the byte, which follows the distribution selector. In a `MeshRemesh` scope, the preserve-boundaries Boolean follows the shape-preservation owner. The decoder states the reduction and reports another value of the byte as a nonstandard scope field with `feature.design-operand-omitted`.

**Need.** Reductions of a mesh with an open boundary that change one dialog option at a time.

**Conflict.** None.

### DR-475. Section curves of a mesh section

**Question.** Which records of the referenced `Sketch` scope store the section curves of a `MeshSection`?

**Known.** The `MeshSection` scope references the `Sketch` scope that receives the section curves. The decoder no longer emits a neutral `MeshSection`; it reports the omitted section group and sketch reference slots with `feature.native-value-omitted` and keeps the feature native.

**Need.** A mesh section sketch with a known section polyline, with its sketch records compared against a sketch without section curves.

**Conflict.** None.

**Note.** The design feature keeps its native operation, and the decoder reports `feature.native-value-omitted`.

### DR-504. Mesh operation member selection tails

**Question.** Which source member tail fields select face groups or subsets of a mesh body?

**Known.** A source member contains a body reference followed by a marked reference, a u32 word, two GUID texts, a second u32 word, and further bytes. A member that takes a whole body stores the words `1` and `2`. The decoder keeps both words. It reads a member with the words `1` and `2` as its whole mesh body and reports `feature.mesh-source-whole-body-assumed`. For a member with another tail, it keeps the feature native and reports `feature.design-operand-omitted`.

**Need.** Controlled saves with whole-body and face-group selections changed independently.

**Conflict.** None.

**Note.** `f3d.md` §3.1 gives the member through its body reference.

### DR-505. Mesh shell construction controls

**Question.** Which mesh shell fields encode the wall direction, offset construction, corner continuation, and intersection settings?

**Known.** The mesh shell scope names its thickness owner and source mesh. The decoder states a mesh operation of the native kind `f3d:MeshShell` with the source mesh and the thickness.

**Need.** Controlled saves that change each shell construction control independently.

**Conflict.** None.

**Note.** The decoder reports the native kind with `feature.design-operand-native`.

### MC-01. Mesh conversion controls

**Question.** Which conversion control selects the organic method, and which construction settings do the wrapper control fields select?

**Known.** Conversion control `1` selects the prismatic method and `3` selects the faceted method. An output wrapper stores a control byte before its body reference. The decoder states the faceted method, keeps another conversion control as the native option `f3d:mesh_convert_method`, and reports the output wrapper controls with `feature.native-value-omitted`.

**Need.** Controlled saves with faceted, prismatic, and organic conversion methods and construction settings changed independently.

**Conflict.** None.

### MC-02. Mesh conversion output envelope

**Question.** Which format discriminator selects the optional four-byte control before the output count?

**Known.** The two output-list forms contain two or six control bytes after the fixed u32. The output list is followed by eight zero bytes and the counted scope GUID. The decoder reads the unique envelope with this following prefix during scope validation and reports the optional envelope word as omitted with `feature.native-value-omitted`.

**Need.** Controlled saves across the producing application versions and operation settings that select each envelope.

**Conflict.** None.

### MC-03. Mesh conversion geometry identities

**Question.** Which historical tessellation and neutral result body does each conversion wrapper identify?

**Known.** Each input wrapper names one mesh operation group. Each output wrapper stores a body GUID and body-record reference. The decoder states the source mesh bodies that the input wrappers name; it reports the output wrapper GUIDs, controls, and body references as omitted with `feature.native-value-omitted`.

**Need.** A controlled conversion with known input tessellations and output body identities, joined through the wrapper records and historical geometry states.

**Conflict.** None.

**Note.** DR-504 tracks input member-tail selections.

### MC-05. Mesh combination destination

**Question.** Which fields select the component that receives the result of a mesh combination?

**Known.** The control byte of a version-2 scope states whether the tool bodies are kept. A combine into a new component stores equal output-geometry and input-geometry references. The decoder reports a combine with equal references with `feature.design-operand-omitted`.

**Need.** One combine into the target component and one into a new component, with the records that name the result body compared.

**Conflict.** None.

### MS-02. Mesh separation face-group scope

**Question.** Which Separate fields select all groups or an ordered subset of groups?

**Known.** Separation type `1` makes a body of each face group. The decoder keeps the type as the native option `f3d:mesh_separate_type`.

**Need.** Matched All and Selected saves with known, independently varied group identities and historical triangle assignments.

**Conflict.** An independent scope field or member-tail selection could carry the selection category.

**Note.** DR-504 tracks general member-tail selection semantics.

### MS-05. Flagged Separate prefix applicability

**Question.** Does Separate flag 1 insert the common mesh-family u32 prefix word?

**Known.** Separate scopes establish flag 0 framing. The decoder parses flag 1 through the mesh-family insertion rule, keeps the word as the native option `f3d:mesh_prefix_word`, and reports it with `feature.design-operand-native`.

**Need.** A Separate save with flag 1 and checked scope, count and tail bounds.

**Conflict.** A Separate-specific flag meaning could move the later fields differently.

**Note.** DR-372 tracks the inserted word's meaning.

### MS-06. Separate reference roles and neutral identities

**Question.** Which native references identify produced bodies, whole-mesh inputs and common-table associations?

**Known.** Counted body records reference the Separate scope; source-group members reference different mesh bodies. The common table repeats the source group and a member. The decoder states the mesh bodies of the source group as the source and reports the counted body references with `feature.native-value-omitted`.

**Need.** Controlled source and result membership changes with independent body-identity and history joins.

**Conflict.** Stored reference runs can describe cached or intermediate states. Native record identities and counts alone do not establish neutral result ownership.

### MS-07. Separate group and member auxiliary fields

**Question.** What do the Separate auxiliary references, group role, two native identifiers and member words encode?

**Known.** The group carries an auxiliary reference and a u64 role. A member carries an auxiliary reference, a word, two UTF-16 identifiers and two further words. The final word varies independently between source members. The decoder reports these auxiliary fields as omitted with `feature.native-value-omitted`.

**Need.** Matched saves changing whole-mesh selection, selected groups, controls and serialization generation independently.

**Conflict.** State, selection detail and serialization generation can each explain the varying word. Body references and these identifiers do not yet establish selected face-group names.

**Note.** DR-504 tracks selection-tail semantics across mesh operations.

### MS-08. Separate historical source geometry

**Question.** How do Separate source-member bodies bind to historical tessellations and face-group assignments?

**Known.** The decoder names each source mesh body by its record. A Separate scope stores null geometry references.

**Need.** A history-aware join from source member records to geometry states and triangle-group identities.

**Conflict.** Current displayed geometry can differ from the operation's input state.

### MC-06. Legacy mesh combination Boolean selectors

**Question.** Which operations do version-1 mesh combination selectors `0`, `1`, and `2` select?

**Known.** Both scope versions store an operation selector and a control byte. The decoder reads those of version `1` with the values of version `2` and reports `feature.mesh-combine-version-assumed`.

**Need.** Version-1 saves with independently selected join, cut, and intersection operations.

**Conflict.** None.

### MC-07. Plane-cut matrix

**Question.** What does the matrix of a plane cut move, and which convention, length unit, and coordinate space does it use?

**Known.** The scope stores a counted run of sixteen f64 components, and its construction group selects the cutting plane. An identity matrix leaves the selected plane in its place, also in a component whose occurrence is translated. For another matrix, the decoder states no cutting plane, keeps the matrix and the selected plane as the native options `f3d:plane_cut_matrix` and `f3d:plane_cut_plane`, and reports `feature.design-operand-omitted`.

**Need.** Cuts whose plane is moved and turned in the cut dialog, and one in a component whose occurrence is rotated.

**Conflict.** None.

### MC-10. Kept side of a cut at a face or an origin plane

**Question.** Which side does a plane-cut trim keep where its cutting plane is a planar face or an origin plane?

**Known.** With control byte `0`, a trim at a work plane keeps the piece on the side that the normal of the work plane points to, and with `1` the other piece. The decoder reads other cutting planes in the same way and reports `feature.mesh-cut-side-assumed`.

**Need.** Trims at a planar face and at each origin plane with Flip off.

**Conflict.** None.

### DR-373. Mesh body and collection-owner payload fields

**Question.** What do the further mesh-body reference slot, the remaining fields of a version-6 or flagged mesh body, the mesh-wrapper payload, and the u32 before the component colour of a collection owner mean? Which form have the collection owners of the versions before `23`?

**Known.** A version-6 body stores placement matrices, graph references, a display name, and additional bytes. `f3d.md` §3.1 gives the complete frame of a version-7 body without the flag byte and of a version-23 collection owner. A body can store a zero byte in its feature-scope slot and a reference in its further reference slot. The decoder reads a zero byte in the further slot and rejects other bodies. A mesh wrapper can continue after its fixed prefix. The decoder retains the frames of these records.

**Need.** Controlled saves that vary one body or collection-owner property at a time and identify the remaining fields.

**Conflict.** None.

**Note.** The decoder reports `mesh.body-bytes-uninterpreted`, `mesh.wrapper-bytes-uninterpreted`, and `mesh.owner-bytes-uninterpreted`.

### DR-305. Inferred-axis bytes of a WorkPlane placement

**Question.** What do the `isInferredXAxis` and `isInferredZAxis` bytes of a placement construction state, and does a nonzero value change the plane that the stored matrix of a `WorkPlane` placement gives?

**Known.** `f3d.md` §3.1 "A `Sketch` scope joined" gives the member positions and the solved plane of a `WorkPlane` placement whose two bytes are zero. Each byte holds a value from 0 through 255, and the two bytes vary independently. The class-pair `WorkPlane` placement frames of §3.1 hold the two bytes at offsets 45 and 46, or at offsets 62 and 63 in the direct forms. The opaque little-endian u16 of a frame stores both bytes, the class-290/262 frame stores 1 and 1, and the class-364/264 321-byte frames store 0 and 1, or `0xcc` and `0xcd`. The decoder takes the stored matrix or identity marker of a registered `WorkPlane` placement, and the matrix of a class-pair frame, as the solved frame for every value of the two bytes. It reports `work-plane.inferred-axis-assumed` when either byte is nonzero.

**Need.** Saves of one `WorkPlane` that change one construction input at a time, each recording both bytes and the plane position that the application reports.

**Conflict.** None.

### DR-286. Sketch folder flag byte, tail zero run, and closing reference

**Question.** What do the flag byte at sketch folder record offset 26 and the length of the zero run between the parent collection reference and the closing reference select, and which record does the closing reference name?

**Known.** The flag byte is `0` or `1`. Folders with either value carry sketch runs and a parent collection reference of the same form. The zero run is four bytes in a folder with an empty name and eight bytes in named folders. The closing reference is a non-null marked reference that ends the folder frame. The decoder reads the run as zero bytes of any length that ends at the closing reference, reads the closing reference target, and reports the target in `sketch.folder-closing-reference`.

**Need.** Two saves of one folder that differ only in a folder property, folders that differ only in the zero-run length, the record type of the closing reference target, and saves of one design that change the component or the folder set of a sketch folder.

**Conflict.** None.

### DR-287. Sketches omitted from their collection run

**Question.** Which stored value selects the sketches whose Geometry member names an ordinal collection that does not list them?

**Known.** Such sketches carry unique ordinals in the collection namespace, a Sketch feature scope, and a Sketch browser node. Their Sketch features follow every Sketch feature of a listed sketch in the timeline. The 960-byte timeline record does not distinguish them.

**Need.** The record that stores the timeline end position.

**Conflict.** None.

### DR-290. Instance placement of a path pattern with a start point

**Question.** Is the first placement distance the step between all instances of a path pattern whose start fraction is not zero when a flipped or symmetric pattern has distance type `1` or a curved path, or when distance type `1` occurs on a curved path? How does a closed path continue at its start point, and does an open curved path continue along its tangent after its end as it does before its start? What does the u32 at offset 66 of the path-start record state?

**Known.** `f3d.md` §3.1 "The path-pattern scope prefix names its settings record" gives the record and the reading. The first placement distance is the step between all instances in these forms: distance type `0` along one line, also for a flipped and for a symmetric pattern; distance type `1` along one line for a one-sided pattern that is not flipped; and distance type `0` for such a pattern along an arc or a chain of a line and an arc, with every instance before the path end. The decoder states its magnitude as the pitch and its sign as the side of the seed. It takes the picked lines and arcs of one planar sketch as the whole path when the path distance, the first placement distance, and the start fraction give the sum of their lengths. For another path or form it applies the same reading and reports `feature.path-pattern-start-placement-assumed`. A path layout does not hold the start point that turns the displacement of the instances on a curved path, so `feature.design-operand-omitted` reports the start point where the path is not known to be one line. The u32 at offset 66 is `11` for a line path and for a chain of a line and an arc, and `2` or `11` for a circular-arc path; the decoder does not read it.

**Need.** Path patterns of four or more instances with a start fraction other than zero: a flipped one and a symmetric one along an arc, a flipped one and a symmetric one with distance type `1`, one with distance type `1` along an arc, one along a closed path, and one that runs over the end of an arc, each with its instance positions. Path-start records of arc paths with both values at offset 66.

**Conflict.** None.

### DR-1030. Circular-pattern spacing control

**Question.** Which spacing does a symmetric circular pattern over a full turn use, on which side does a symmetric pattern over a negative angle put its unpaired instance, and which bytes store the spacing and symmetric controls of a circular pattern whose payload does not read?

**Known.** `f3d.md` §3.1 "A Design circular-pattern scope stores one seed operand group" gives the payload, its symmetric byte and Compute option, and the equal spacing of a one-sided run and of a symmetric partial turn whose payload reads. A symmetric pattern of five over a quarter turn places its instances at 22.5 degree steps from −45 to +45 degrees. A symmetric pattern of four over a quarter turn places them at 30 degree steps from −60 to +30 degrees about the stored axis direction. A symmetric pattern over a negative total angle assumes that the sign exchanges the two sides of the seed, and reports `feature.circular-pattern-controls-assumed`. A symmetric full turn, a partial turn whose 130-byte axis record has the separator byte, a full turn whose 130-byte axis record has the separator byte and whose payload suppresses an instance, a pattern whose total angle is above a full turn, and every pattern whose payload does not read assume equal spacing (a partial turn: total angle divided by count minus one, the last instance at the total angle) and report `feature.circular-pattern-controls-assumed`. The note names equal spacing and, on a partial turn or a suppressed full turn with a 130-byte axis record, the separator byte, which is assumed not to reverse the direction of travel (DR-327): the suppressed keys name positions along that direction. A partial turn with an unread symmetric byte reports `feature.design-operand-omitted` for its distribution.

**Need.** Saves of symmetric full turns with even and odd counts, a symmetric partial turn of an even count over a negative angle, with the stored result bodies, and saves of the patterns whose payload does not read, with the symmetric control and the instance angles changed separately.

**Note.** The raw distribution controls of an unread payload stay in the native payload.

### DR-818. Targets of rectangular-pattern body references

**Question.** Which body does the entity suffix of the body browser node that a rectangular-pattern body reference names select, and which record does the marked reference after that suffix name?

**Known.** `f3d.md` §3.1 "A rectangular-pattern scope can store an indexed pattern payload" gives the body references of the distribution block. A feature seed stores the references, and each one names a body browser node. The entity suffix names a body that the pattern acts on, and the marked reference after the suffix names the feature scope that made that body. The decoder checks the node type and counts the references.

**Need.** A rectangular pattern of features whose target body is a body that a scope other than the seed's scope made, with its body references, to tell whether the entity suffix selects the target body or the seed's body.

### DR-925. Suppressed-instance keys of a symmetric circular pattern

**Question.** Which instance does each suppressed-instance key name in a symmetric circular pattern?

**Known.** `f3d.md` §3.1 "A Design circular-pattern scope stores one seed operand group" gives the key `k + 1` of instance `k` of a one-sided pattern. A one-sided pattern of four instances over a quarter turn with instance two suppressed stores the single key `3`, and its result body lacks the instance at two steps from the seed. In a symmetric pattern of five instances over a partial turn, key `2` names the instance one step from the seed in the negative sense, and key `5` names the instance two steps in the positive sense. On a partial turn the decoder reads the keys in alternation between the two sides of the seed, the even keys in the negative sense, and charges `feature.circular-pattern-controls-assumed`. It projects a symmetric full turn with suppressed instances (and any pattern with a 130-byte axis separator byte) with all its instances and charges `feature.design-operand-omitted`.

**Need.** Symmetric patterns with other counts, over a partial and a full turn, with suppressed instances on both sides of the seed, one of them with key `3` or `4`.

### DR-644. Atomic regions with holes

**Question.** How does a nested profile-region selection store an atomic region that has a hole?

**Known.** `f3d.md` §3.1 gives the atomic-region list of a selected region. Every observed atomic region has one loop. A selected region with a hole and zero atomic regions stores its outer loop with exterior byte `1` and the hole loop with exterior byte `0`.

**Need.** A save that selects two adjacent regions, one of which has a hole.

**Conflict.** None.

### DR-298. SurfaceTrim cell tables with repeated entry values

**Question.** When does the entry of an intersection repeat the value of an earlier entry of a `SurfaceTrim` cell table, and what does the trailing value count?

**Known.** `f3d.md` §3.1 "A `SurfaceTrim` scope has two nonempty counted construction-operand groups" gives the table layout and the meaning of an entry value. The entries of a tool precede the entries of the intersections. A Work Plane has the value `1`, a Sketch circle has the values `1` for the curve and `2` for its swept surface, and a tool surface has no entry. A Work Plane that crosses one target face gives the values `1, 1` with trailing value `2`; the intersection repeats the value of the plane. A Work Plane that crosses two target faces, of one body or of two, gives the values `1, 2, 3` with trailing value `4`. A Sketch circle with one closed intersection gives the values `1, 2, 3` with trailing value `3`, and with two intersections the values `1, 2, 3, 4` with trailing value `5`. A tool surface with one intersection gives the value `1` with trailing value `1`. A table can store the values `1, 2, 3, 3` with trailing value `4`.

**Need.** The records and the values of the entries of trims by an open Sketch line and by a tool surface, each across one target face and then two.

**Conflict.** None.

**Note.** The decoder keeps the entries in the native carrier.

### DR-299. SurfaceTrim scope lanes between the tool-group reference and the ordered reference table

**Question.** What do the lanes of a `SurfaceTrim` scope between the reference to the tool group and the ordered reference table encode?

**Known.** `f3d.md` §3.1 "A `SurfaceTrim` scope starts with the" gives the lanes before the reference to the tool group. A lane of 8, 12, or 23 bytes follows; the 23-byte lane holds a zero u32, u32 `1`, a marked record reference, and a zero u32. Then u32 `1`, a marked reference to the target group, and an LP-UTF16 null GUID follow. Three bytes separate the GUID from the reference count.

**Need.** Controlled saves that change one trim option at a time, with the length and the bytes of the lane after the tool-group reference of each save.

**Conflict.** None.

**Note.** The decoder projects the scope from its ordered reference table and keeps these lanes in the native scope bytes.

### DR-316. Auxiliary references of a Shell scope

**Question.** What do the counted auxiliary references after the wall slots of a `Shell` scope name, and do they change the walls?

**Known.** `f3d.md` §3.1 "In scope version 3, four zero bytes follow the slots" defines the count and the marked references, which are outside the ordered reference table. Each record that they name stores a 36-code-unit LP-UTF16 GUID, a marked reference, and a marked reference to the owning `Shell` scope. The decoder keeps their record indices in `auxiliary_references`, projects the `Shell` from its wall slot and face group, and reports `feature.shell-auxiliary-references-native`.

**Need.** Controlled saves of one `Shell` with zero, one, and two auxiliary references, with the result bodies and the referenced records, that show the user action which adds each reference.

**Conflict.** None.

### DR-330. Shell table references outside the body and removed-face groups and the walls

**Question.** What does an ordered reference of a `Shell` scope name when it is neither the body group, a removed-face group, a member of one of these groups, nor a wall scalar?

**Known.** `f3d.md` §3.1 "A u32 group count, that many marked group references" states that the ordered references are the groups, their members, and the wall scalars. The decoder projects a `Shell` whose table differs from its body and removed-face groups, their members, and its wall scalars from those groups and its wall slots, and reports `feature.shell-table-members-assumed` with the references that differ. A group that does not close in the group grammar and a group of another role are among them. An empty removed-face selection stays where the frame names a body group that closes.


**Need.** A `Shell` scope with an ordered reference outside its body and removed-face groups, their members, and its wall scalars, with the result body that shows whether those references change the walls.

**Conflict.** None.

### DR-600. SurfaceUntrim retained groups and prefix variants

**Question.** How do stored manual-loop groups affect a nonmanual loop choice, which selection does an incomplete group definition denote, and what does a nonnull trailing identifier select?

**Known.** `f3d.md` §3.1 "A `SurfaceUntrim` scope removes trim loops" defines the loop choices and the ordered face and loop-group references. A nonmanual choice can retain loop-group references. The primary prefix closes at the ordered-reference count.

**Need.** Saves that change the loop choice while retaining selected loops, complete definitions for each referenced group, a save with the unpadded closed prefix, and a save with a nonnull trailing identifier.

**Note.** `feature.surface-untrim-stored-loop-groups-assumed` reads stored groups alongside a nonmanual choice as inactive selections. `feature.design-operand-omitted` reports missing, ambiguous or inconsistent groups. `feature.surface-untrim-padding-assumed` admits uniquely closed unpadded runs. `feature.surface-untrim-frame-assumed` projects the operation with unresolved settings when its prefix has no closed reading. `feature.surface-untrim-trailing-identity-assumed` retains a nonnull identifier as auxiliary metadata while applying the decoded loop and extension settings.

### DR-601. SurfaceUntrim signed extension and missing scalar definitions

**Question.** Does a negative evaluated extension contract the exterior boundary, and which scalar definition applies when a referenced owner is incomplete or duplicated?

**Known.** The extension reference names a numeric owner of local ordinal zero in the same scope. Its evaluated scalar is finite and expressed in centimetres. Extension applies when an exterior boundary is removed.

**Need.** A save with negative extension and its resulting boundary, and complete owner definitions for ambiguous extension references.

**Note.** `feature.surface-untrim-negative-extension-assumed` retains a negative scalar as signed neutral extension. `feature.surface-untrim-extension-unresolved` preserves the parsed frame when its scalar owner does not resolve uniquely. `feature.design-operand-omitted` reports a value whose millimetre conversion overflows.

### DR-625. Zero runs of a version-2 Shell scope

**Question.** What selects one or three zero bytes after the counted GUID of a `Shell` scope with typed references, and what selects the four zero bytes between the wall slots and the auxiliary-reference count of a version-2 scope? Can a version-3 scope store one zero byte after the counted GUID?

**Known.** `f3d.md` §3.1 "Offsets are relative to the primary indexed header. Offsets 11 through 19 of a `Shell` scope" gives the property block, the options, and the wall slots of both scope versions. The decoder accepts both lengths of each run where the other fields of the scope agree.

**Need.** Saves of one version-2 `Shell` with each run length, with the result bodies.

**Conflict.** None.

**Note.** A version-3 scope with one zero byte after the counted GUID stays native.

### DR-4386. Selected faces of a stored tangent chain

**Question.** Which members of the face group of a `Shell` or `Thicken` scope are the faces that the user selected when the tangent-chain Boolean is on, and which members does the feature use when the members are no longer tangent?

**Known.** `f3d.md` §3.1 "With the tangent-chain Boolean on" gives the faces that the group stores. Two `Shell` scopes with the same three-face chain and different selected end faces store the same members in the same order. In `Thicken` scopes with a three-face chain and one selected end face, the selected face is the last member. When the fillet between two members is suppressed, Fusion also suppresses the `Shell` or the `Thicken`, and the fillet returns with the feature.

**Need.** A `Thicken` with the middle face of a chain selected, and one with two selected faces. A `Shell` and a `Thicken` whose chain loses its tangency through an edit that does not suppress the feature, with the result bodies.

**Conflict.** None.

**Note.** The decoder states the stored members as the resolved set. For more than one member it states no seed, and it keeps the tangent chain as the native option `f3d:tangent_chain`.

### DR-626. Simultaneous Shell face and body groups

**Question.** How do the removed-face group and the target-body group jointly select a Shell operation when its prefix names both groups?

**Known.** A scope can name both a removed-face group with role `0x0000001000000000` and a body group with role `0x0000000400000000`. Each group retains its own members. The wall scalar and both options remain independently readable.

**Need.** Controlled saves changing the face selection and body selection separately, with the corresponding input and output bodies.

**Conflict.** None.

**Note.** Partial Shell projection retains both selections and reports `feature.shell-group-roles-assumed`. The wall-selection solver uses the admitted complete construction; partial wall assumptions remain separate from its geometry proof.

### DR-311. Trailing reference of a surface boundary carrier

**Question.** Which records can the trailing reference of a `SurfaceExtend` or boundary-carrier `SurfaceOffset` group name, and what does the boolean of a compact flag record state?

**Known.** `f3d.md` §3.1 "A `SurfaceExtend` scope has at least three ordered references" defines the distance owner, the boundary carrier, and the fixed and short scope prologues with the extension method. The boundary carrier is a counted construction-operand group with role `0x0000000800000000`, `trailing_count` 1, and one trailing reference. A compact flag record has an indexed header followed by ten zero bytes, marker byte `01`, a boolean byte, and terminator byte `00`. The boolean is `1` for each extension method with edge chaining on.

**Need.** Two saves of one extension that differ only in the edge-chaining option, compared byte for byte. Controlled saves and record comparisons that establish the trailing reference target forms and their effect on the operation.

**Conflict.** None.

**Note.** The decoder reads the extension method from the fixed or the short scope prologue. With a positive distance, a scope whose prologue has neither form or whose method code is above `2` projects with `SurfaceExtension::Unresolved` and reports `feature.surface-extend-method-unresolved`. The decoder selects input-state faces for the boundary when each boundary edge has one edge-recipe operand, all operands name one input state, and each operand has one candidate face in that state with a boundary edge that the feature changes. The edge choice stays native. Another boundary keeps its native reference. The decoder retains each boundary operation and reports `feature.surface-boundary-flag-record-assumed` when its trailing reference does not name a compact flag record.

### DR-4209. SurfaceRuled header without a property block

**Question.** What does a property-block presence byte of a `SurfaceRuled` scope that is not `1` state, where do the controls start after it, what does the GUID after its reference runs name when it is not the null GUID, what does a selection input add that is neither the repeated first ruled edge nor the point-direction record of a selected direction, what does a selection-input run without the repeated first ruled edge state, what does a boundary group with another role or with a member that is no edge-recipe operand select, and what do the auxiliary references name?

**Known.** `f3d.md` "Assembly operands" gives the header with presence byte `1`, the place of the GUID, the edge groups, and the two selection inputs. The auxiliary-reference run can name the browser nodes of the created bodies. The scope reference table can hold each edge group immediately followed by its members, and then the point-direction record and its input. In the property blocks of other scopes, presence byte `0` omits the block, and the next field follows the byte.

**Need.** A `SurfaceRuled` scope with presence byte `0` and one with a value above `1`, each with its settings, one whose GUID is not the null GUID, one with another selection input, one without the repeated first ruled edge, one with a boundary group that is no edge group, and one whose auxiliary references name another record than a browser node.

**Note.** The decoder reads the controls at offset 25 after any presence byte and a zero u32. After presence byte `0` it also reads controls that start at offset 21. It charges `feature.surface-ruled-header-assumed` for each presence byte other than `1`, and takes the ruled type from the controls. It keeps a GUID that is not the null GUID as the native option `f3d:entity_guid`. It reads another selection input as one that adds nothing, takes the ruled edges from the boundary-edge groups alone where no input repeats the first of them, and charges `feature.surface-ruled-input-assumed` for both. It charges the same code for a boundary group that is no edge group and takes the members of that group as ruled edges. A point-direction record of another version than 4, or one that is not the last input, is another selection input; without a version-4 record in the last place the surface states no solved direction. The native record keeps the auxiliary references.

### DR-312. Zero SurfaceExtend distance

**Question.** What does a `SurfaceExtend` operation with a zero distance store and build?

**Known.** `f3d.md` §3.1 "A `SurfaceExtend` scope has at least three ordered references" defines the distance owner as a finite signed value in centimetres, the failure of a natural extension with a negative distance, and the opposite-side extension of a perpendicular or tangent extension with a negative distance. The neutral `ExtendLimit::Distance` is positive.

**Need.** Saves, or the API refusal, of one perpendicular, one natural, and one tangent extension at distance zero, with the feature health and result body of each.

**Conflict.** None.

**Note.** The design projection keeps a nonpositive distance in the native option `f3d:extend_distance`, marks the limit unstated, and reports `feature.design-operand-omitted` for the distance. A zero distance, and a negative distance with a natural or unresolved method, report `feature.surface-extend-distance-nonpositive`.

### DR-323. Suppression columns that name no feature

**Question.** Which feature does a suppression column of a configuration table name when its target resolves to no neutral feature?

**Known.** `f3d.md` §3.1 gives the table's rows and columns. The design states each feature's current suppression from its own record. A configuration row omits a suppression column whose target does not resolve to a feature and reports `configuration.override-unstated`.

**Need.** Saves of one design with a suppression column on a feature kind that has no neutral feature, in each active row, with the column target and the feature state recorded.

**Conflict.** None.

**Note.** None.

### DR-320. Repeated sketch ordinals in one collection

**Question.** What does a sketch Geometry-member ordinal denote when two sketches of one ordinal collection store the same value?

**Known.** `f3d.md` §3.1 gives the ordinal at Geometry-member offset 30 and the collection reference at offset 37. The counted run of the collection lists both sketches, and each sketch names the collection in return. Entity suffix order and collection reference order do not follow ordinal order, and the sequence skips values. Both sketches of a repeated pair are complete sketches with their own entity header, placement, and Sketch scope. The decoder retains the ordinal and uses it for no neutral field. The structural check admits a repeated ordinal.

**Need.** Controlled saves that create, delete, copy, and reorder sketches in one component, each recording the ordinal of every sketch in the collection.

**Conflict.** None.

**Note.** None.

### DR-321. Fillet scope without a stored radius

**Question.** Where does a `Fillet` scope store its radius when it has no parameter owner and no fixed scalar lane?

**Known.** The scopes that store radii use these forms. In a scope that names its fillet sets, each set record names its group, the owner of its radius and the owner of its tangency weight (`f3d.md` §3.1 "A fillet set is one indexed record"). These references define both pairings, also where the owner-local order differs from the order of the groups; the decoder reports that difference as `feature.fillet-set-conflict`. In a scope that names no fillet set, construction-operand groups in scope-reference order pair one-to-one with `Radius` parameters in increasing owner-local order. `TangencyWeight` parameters, when present, pair with the same groups in increasing owner-local order. Each radius applies to the ordered edge operands of its paired group. In such a scope with constant-radius sets, the position of each group and owner in the scope reference table pairs the groups with the radii and tangency weights (`f3d.md` §3.1). `f3d.md` §3.1 gives the fixed `Fillet` scalar lanes in the scope reference table. A `Fillet` scope exists whose reference table holds one role-`0x0000001000000000` construction-operand group and the eight members of that group, with no other reference. The members are compact persistent-identity frames retained in the edge-identity arena. The scope has no indexed parameter owner, no fixed scalar lane, and no radius, chord length, or tangency weight record. The frame of the scope is 22 bytes shorter than the frame of a `Fillet` scope with owners and nine references. Its opaque scalar stored after the feature name is independent of the radii of the `Fillet` scopes that have owners.

**Need.** The same selection saved as a `Fillet` with a known radius, and as a suppressed `Fillet` after the radius is deleted or the feature is suppressed, each with the scope frame, the reference table, and the timeline suppression state recorded.

**Conflict.** None.

**Note.** A scope without a decoded radius carrier projects as a neutral Fillet with an unresolved radius law and dimension. `feature.design-operand-omitted` identifies both that uncertainty and the unclassified references. Decoded source records and ordered references remain in `fillet:source` and the scope reference properties. A full-round projection requires the documented group structure and a matching bounded-face operand; a native or partial center selection carries `feature.design-operand-omitted`. A missing bounded-face definition does not establish full-round semantics.

### DR-322. Selected-face Extrude start without a start group

**Question.** What does start-support byte `2` mean for an `Extrude` scope that stores no start-face group?

**Known.** `f3d.md` §3.1 gives start-support byte `2` as a selected-face start that stores a `ProfileOffset` and a profile-from-entity reference. A selected-face start adds one role-`0x0000001100000000` start group; a role-`0x0000000500000000` group is a start-face group only when the start support is selected face. A new-body `Extrude` scope exists with start-support byte `2`, one-sided distance extent, and a `ProfileOffset` owner, whose reference table holds three fixed scalar lanes, the start record, the profile group, and its profile. It stores no start group of any role. An `Extrude` scope with a profile-plane start also stores the start record. Its reference slots and frame length are those of an offset-profile-plane new-body scope with the same reference count. The stored result agrees with a start at the offset profile plane. When the profile group is the only group of the scope and every group closes, the decoder reads the start as the offset profile plane and reports `feature.extrude-start-face-absent-assumed`. Selected-face start scopes of other operations store the start group. A one-sided to-face `Extrude` scope with start-support byte `2` stores one role-`0x0000001100000000` face group, which its seventh reference slot names, and a `ProfileOffset` reference in its first slot. When the seventh reference slot names the single face group, the decoder reads that group as the termination and the start as the offset profile plane, and reports `feature.extrude-start-face-absent-assumed`. A one-sided through-all Cut scope with start-support byte `2` and a `ProfileOffset` of zero can store one role-`0x0000000500000000` group, whose members are body-recipe operands and which its seventh slot names. The decoder reads that group as the bodies of the side and the start as the offset profile plane, with the same loss. The stored result agrees with a start at the profile plane. The decoder reads the seventh-slot group as the bodies of a through-all side also where it cannot read a member, and as the start group where the group has role `0x0000001100000000` or a member is a face-recipe or entity-selection operand. A single face group that the seventh slot does not name is the start group.

**Need.** Saves of a new-body `Extrude` that start from a selected face, from an offset plane, and from a selected face that is later deleted, each with the start-support byte and the scope reference table recorded.

**Conflict.** None.

**Note.** A one-sided distance Join, Cut, or Intersect scope with a `ProfileOffset` and no start group projects with an unresolved start face, and so does a New Body scope with a group other than its profile group or with a group that does not close. The neutral feature retains the stored start offset along the travel direction and the blind distance. The decoder reports `feature.design-operand-omitted` and, for a nonzero start offset, `feature.extrude-start-offset-direction-assumed`.

### DR-1085. Start offset from a curved start face or a turned construction plane

**Question.** Which neutral start states a selected-face `Extrude` start whose start face is curved and whose `ProfileOffset` is not zero? Along which direction does the `ProfileOffset` run from a construction plane inclined to the travel direction, and from a planar start face whose surface normal is opposite to its outward normal?

**Known.** `f3d.md` §3.1 "The reference-aware `Extrude` or `Extrusion` prologue" gives the start offset from a planar face and from a construction plane. With a `ProfileOffset` of 2 mm, an outer cylinder of radius 10 mm gives the coaxial start cylinder of radius 12 mm, and the wall of a hole of radius 5 mm gives radius 3 mm. The neutral start offset is a distance along the travel direction, which gives a translated face. The decoder uses the outward normal of a planar start face also where the surface normal is opposite to it.

**Need.** A neutral start offset along the face normals. Saves of a one-sided distance `Extrude` with a nonzero start offset From Object on a construction plane inclined to the travel, and on a planar face whose surface normal is opposite to its outward normal, each with the extent of the result body.

**Conflict.** None.

**Note.** The decoder states the stored distance along the travel direction for a start face that it does not read as a plane that crosses the travel, and moves a construction plane along its normal. It charges `feature.extrude-start-offset-direction-assumed` for the first reading, for the second where the plane is inclined to the travel, for an offset from a start face where it states no travel direction, and for each offset from a start that does not have the frame of the Sketch of the profile.

### DR-326. Extrude start face on another component's body

**Question.** Which identity in a role-`0x0000001100000000` start group names the selected face when that face belongs to a body of another component, and in which ASM history and state is it resolved?

**Known.** The group uses the 143-byte direct construction-group frame of `f3d.md` §3.1. Its sole member is a bounded-face recipe operand, and its two auxiliary records each carry one u64 entity identity. The recipe's references resolve no face in the input state of the Extrude's own history. The two auxiliary identities also occur in a second history, as a surface and a pcurve. The surface carries one planar face, and the coedge of the pcurve lies on a different face. In the Extrude's own history, both identities occur as coedges, first inserted after the Extrude's state. Each auxiliary identity occurs in both histories. No single history holds both identities on one face. Both auxiliary records use the compact placement form with variant byte `1`; neither carries a rigid transform. The decoder keeps the start face native.

The group also uses a 144-byte counted frame with one bounded-face member. Recipes of 12, 14, and 72 prefix references occur in this form; every prefix reference has an empty face lane in the preceding state that the owning scope names. Several start groups of one design can share an auxiliary identity: three groups store the ordered pairs `(a, b)`, `(c, a)`, and `(d, b)`. Each auxiliary path has compact placement with variant `1`.

The Design type table registers each auxiliary identity as an entity of Fusion type `549FBB80-B890-473E-A5C0-415D3D9BF4E6`, version `4`. The 72-byte component-context record in `f3d.md` §3.1, "Records the timeline context names," has this type and version.

For a termination group, `f3d.md` §3.1 "**Extrude targets in another component.**" gives the components that the two auxiliary records name, their placements, and the history and state of the recipe.

The bounded-face programs of these groups have 13, 23, and 12 nodes. The first two programs each have five one-clause nodes. The third program has twelve two-clause nodes. DR-335 covers the one-clause binding.

**Need.** Evidence that a start group uses the reading of a termination group. Designs with two components, A placed once in B. B's first `Extrude` starts from a planar face of a body in A and extends a sketch profile 5 mm. Save one design per selected face of A: the top face, a side face, and a face that a later feature of A changes. Save a further design where A is placed twice and the face of one occurrence is selected. Each save needs the start group frame, its auxiliary records, the ASM histories of both components, and the occurrence transforms of A in B.

**Conflict.** `f3d.md` §3.1 names the sole member of a 143-byte direct construction-group frame a persistent entity-selection operand. In this group it is a bounded-face recipe operand, and the decoder reads it as a face operand.

**Note.** None.

### DR-327. Separator byte and wrapper identity of a 130-byte circular-pattern axis record

**Question.** Does the `u8 1` that a 130-byte two-wrapper circular-pattern axis record stores between its references to the axis-record indexes plus two and plus one encode the direction of travel? Which topology does the persistent identity of its wrappers name?

**Known.** The 129-byte two-wrapper form stores two zero bytes there, and the 130-byte form stores `u8 1` and two zero bytes, with every later field one byte later. The 220-byte rectangular-pattern direction record stores the same `u8 1` and two zero bytes between the same two references. The decoder does not yet resolve the historical axis edge of the 130-byte form, so a pattern whose axis comes from that form keeps its native transform. A full turn would project once the edge resolves, because its instance set is independent of travel direction. Both wrappers of one 130-byte record carry one persistent identity. The Design type table lists that identity under the body-visibility browser-node member type `D26351F0-5940-4D23-AA20-2C35475A6D9E`. The wrapper identity stays native. A 220-byte inline carrier of the same pattern supplies the pattern axis independently.

**Need.** Saves of one circular pattern of a body about an edge axis, with a total angle of 90 degrees and three instances, once in each direction of travel, plus the same pattern as a full turn. Save the full-turn pattern once about a linear edge, once about a circular edge, and once about a construction axis. Each save needs the axis record frame, its wrapper records, the parameter owners, and the ASM history. A resolution of the wrappers' persistent identity to the historical axis edge would supply the resolved axis that the circular-pattern projection takes for this form.

**Conflict.** None.

### DR-328. Extrude auxiliary and surface selections

**Question.** What geometry and ordering does a role-`0x0000004300000000` group select in a surface Extrude, and what does a role-`0x0000000500000000` group select in a distance Extrude?

**Known.** A surface Extrude scope can reference one such group with multiple members. The decoder retains the group and reads it as the profile with `feature.extrude-surface-profile-assumed`. A distance scope can carry a role-`0x0000000500000000` group; its selection stays native with `feature.extrude-auxiliary-selection-native`. A through-all cut uses whole-body groups of this role as its participant selection. A role-`0x0000000500000000` group of a through-all Join, Intersect or New Body is not read and stays native with `feature.extrude-auxiliary-selection-native`.

**Need.** Controlled surface Extrudes that vary the selected curves and their ordering, and distance Extrudes that vary the auxiliary selection. Through-all Join, Intersect and New Body saves that vary the auxiliary selection; compare the groups and their member records.

**Conflict.** None.

**Note.** The group and its member references remain in the native model.

### DR-329. Extrude second-side face control

**Question.** What does the byte after the second-side extent of a distance-to-face Extrude control? Which place of the target does the target word `0` select, and does the word have the meaning of the first side with a face target on the second side, for a body target, and in the typed-reference and shifted spellings? Does face-extend option `2` end an Extrude at the selected face alone, or also at the faces that adjoin it?

**Known.** A two-sided distance-to-face extent stores byte `0` or `1` after its second-side extent. The decoder retains the byte in the native extent, reads byte `1` with the face termination of byte `0`, and reports `feature.extrude-face-control-assumed`. In the plain current spelling, target word `1` ends the first side at the nearest place where the profile meets a face target, and `2` at the farthest. The decoder reads both words of the second side, and of a body target, in the same way. The shifted reference-aware form stores `0` in both target words. The decoder reads word `0`, and each other value than `2`, as the nearest place. It reads `1` and `2` in the typed-reference and legacy shifted spellings as in the plain spelling. It reports `feature.extrude-target-word-assumed` for these readings where the target is not one plane face. A target side whose extent has no known offset reference after it leaves the place unstated. With face-extend option `2`, the decoder keeps a target face whose plane is parallel to the travel.

**Need.** Distance-to-face Extrudes that differ only in the second-side control. Extrudes with target word `0`, or in a typed-reference or shifted spelling, to a curved face that the profile meets twice, with the body that they make. Two-sided Extrudes whose second side ends at such a face, one at the nearest place and one at the farthest. An Extrude to a body and one through the same body. Two Extrudes to one face that differ only in the face-extend option, with a profile that passes the bounds of the face.

**Conflict.** None.

### DR-333. Edge recipes whose prefix record index names no tagged face

**Question.** Which faces does a standard Fillet or Chamfer edge recipe select as candidate faces when the i32 record index at `name−16` of its prefix frame is `1`?

**Known.** An edge operand's candidate faces are the faces of the bound ASM history whose persistent subentity tags name the recipe's prefix record index. An edge operand can store record index `1`. The bound history then holds no persistent subentity tag that names design reference `1`, so the operand has no candidate faces. Such an operand stores either no prefix references or prefix references that resolve to between 4 and 44 faces. An operand with another record index can have candidate faces, but no fixed relation joins those faces to the faces of the prefix references: the candidate faces can be equal to neither the union of the reference faces nor the union of the faces tagged by the positive references, and not a subset of the reference faces. The decoder keeps the edges of an operand with record index `1` native.

**Need.** A single-body part whose `Fillet` rounds one edge of a box, saved once. Then the same `Fillet` with a second edge added, and the same `Fillet` after an earlier feature that changes one face next to the edge. Save each design in the top-level component and once in a component placed in another design. Each save needs the edge-recipe operand records, the parameter scope, and the ASM history.

**Conflict.** None.

### DR-336. Placement-owner As-built scope with an 87-byte tail

**Question.** How does a placement-owner As-built scope with an 87-byte tail bind its connector frames, motion, and limits?

**Known.** A placement-owner `As-built` scope with an 87-byte tail has class pair 371/263, type `AA8B3D40-B67D-4AF1-B3CF-E1E00279B5F0` version 1, a 421-byte frame, and an eleven-entry reference table. The owners at positions five through eight supply three zero offsets and a zero angle. The owners at positions nine and ten supply −π/6 and zero radians. The prefix names two locators, each of type `2E3AC990-483D-4A55-8662-C064B976A957` version 3. Both locators store a null construction reference and a matrix. The entry at position zero is a construction of type `7B6C3C2D-4096-4E6D-B225-699E8C2D9355` version 8 that stores a decoded placement matrix. A motion record references two occurrence records and the joint record `J` whose next record `J + 1` is the scope. It stores freedom code 2. The motion decoder binds it to the occurrence record that its reference at offset 24 names. With the decoded placements of the two occurrences, both locator matrices compose to the same frame in the occurrences' shared parent within a maximum matrix-cell difference of 2.5e-14 after translation-unit conversion.

**Need.** Define the roles of the motion record's ordered references and the admission rule that distinguishes the placement-owner layout from the direct-construction layout. Establish the motion and limit association for this layout.

**Conflict.** The direct-construction 421-byte layout places scalar owners at reference positions four through seven and its solved frame at position eight. This scope places scalar owners at positions five through eight and stores a selection record at position four. Frame length selects two distinct layouts.

**Note.** The decoder retains the scope and its six parameter values. Neutral projection requires the placement-owner layout and its motion binding together.

### DR-338. Extended circular-pattern axis controls and selection runs

**Question.** Which entities do extended circular-pattern axis selection runs select, and how do the 216-, 220-, and 241-byte forms determine their directed axes?

**Known.** The decoder admits the 195-, 215-, and 395-byte inline axis frames, the 220- and 221-byte frames with selection kind `8` as inline axes, the 221-byte frame also with entity kind `6` for a face, `9` for a circular edge, and `11` for a sketch circle or arc, and the 118-, 129-, and 130-byte identity forms. For an axis that no 220- or 221-byte frame stores, it assumes that a positive total angle turns counterclockwise about the stored displacement or about the direction of the historical carrier, and reports `feature.circular-pattern-controls-assumed` where the reversed sense places other instances: a pattern with a suppressed instance, or a partial turn that neither closes a full turn with one more step nor lies evenly on both sides of the seed, or a component pattern with a copy that does not lie half a turn from the seed. It retains the 195-byte and 221-byte precedence, gives a 215-byte or 395-byte frame the precedence of a 195-byte frame, and uses a 220-byte frame when those forms are absent. A 220-byte frame with control `7`, origin `(0, 0.175, 0)` cm and displacement `(0, 2.075, 0)` cm occurs in a pattern of count 20 over one turn and in patterns of count 2 over a quarter turn. The two bodies of such a quarter-turn pattern have centroids approximately `(4.3174141013582314, 14.75, 0)` mm and `(0, 14.75, -4.3174141013582314)` mm, a positive quarter turn about the stored axis. An extended frame carries an origin and displacement in the same positions as the rectangular-pattern direction frame. `f3d.md` §3.1 "A Design circular-pattern scope stores one seed operand group" gives the selection operands of entity kinds `6` through `11`. For another entity kind the decoder reads the operand by the same record forms, states no role of the axis, and reports `feature.design-operand-native` where the operand resolves to no entity. Where the own axis of a selected entity does not read, the decoder assumes under the same condition that it points along the stored displacement, and reports `feature.circular-pattern-controls-assumed`. A work axis or a sketch curve whose own axis is another line than the stored one always reports it. Three body instances over a quarter turn about a 221-byte frame with a Z displacement lie at 0, 45, and 90 degrees counterclockwise about that displacement. A 221-byte component-pattern frame can carry a unit X displacement and an origin at Z = 1.92 cm. The saved occurrence transforms of its pattern are positive quarter turns about that line. A 220-byte feature-pattern frame carries a Z displacement. Its seed holes occur in symmetric pairs, so positive and negative quarter turns yield the same saved hole set. A 241-byte body-pattern frame carries an X displacement and three consecutive selection references. Its total-angle owner stores a full turn. A 216-byte frame stores control `7` at offset 89 and three consecutive marked references at offsets 97, 108, and 119. The count of its pattern is two and the total angle is a quarter turn. A 215-byte frame stores the same three references and a unit displacement. Most vertices that a pattern of count three over a full turn adds repeat at thirds of a turn about the axis of its 215-byte frame, and none repeat at halves or quarters.

**Need.** Bind the selection runs of the 216-byte and 241-byte forms to their selected entities. Compare the controls of the 216-, 220-, and 241-byte forms for three instances over a partial turn in each travel direction, with asymmetric seeds. Compare the travel sense of a partial turn about a 195-, 215-, 241-, or 395-byte frame and about the historical carrier of an identity form. Bind each instance to its saved BREP geometry.

**Conflict.** None.

**Note.** DR-327 tracks the separator of the earlier two-wrapper form.

### DR-341. Chamfer reference side of chains, concave edges, split and curved faces, and face selections

**Question.** On which support face does the first distance of a two-distance chamfer, or the distance of a distance-angle chamfer, lie for a set that treats several edges, for a concave edge, for an edge of a face that an earlier operation split or in whose plane another face lies, also a flat spline face, for an edge of a curved face or of a plane face with a curved boundary, for an edge of a sheet body, for the edges that a selected face adds, for a set whose parameters have the source kinds `leftDistance`, `rightDistance`, `Angle`, or `rotateAngle`, and in a scope without a set list?

**Known.** `f3d.md` §3.1 "The scope reference names the Chamfer scope" gives the side for a set that has the source kinds `Distance`, `Distance 1`, `Distance 2`, or `Rotate Angle` and treats one convex edge of a closed shell between two plane faces, where only planes that cross the plane of a face bound it and no other face of the state before the feature lies in its plane. A cut through a block divides its top into two faces of two bodies, which lie in one plane on two surface records and do not touch. A set stores one reversal byte for all of its edges, and the edges of one tangent chain can run against each other.

**Need.** A two-distance chamfer of 1 mm and 2 mm on each of: a tangent chain whose edges run against each other, the inner edge of an L-shaped block, an edge of a face that a Split Face divided, an edge of a face that a cut divided into faces of two bodies, an edge of a face in whose plane a flat spline face lies, an edge between a plane and a cylinder, and a selected face of a box. Also a chamfer with `leftDistance` and `rightDistance`, and one with `leftDistance` and `rotateAngle`, on one edge of a box. Each case needs the setback on every support face, with the reversal off and on.

**Conflict.** None.

**Note.** The decoder applies the rule of the single convex edge to these sets and reports `feature.chamfer-reference-face-assumed`. It reports the same code where the state before the feature does not show the two faces of the edge, where another face of any body lies in the plane of a support face, where a support face reaches past the plane of the other or has a boundary edge that no crossing plane makes, where the surface of any face of that state is not read, where the shell is open, and where the edge of the set is itself an assumption.

### DR-342. Chamfer recipes with conflicting transition selections

**Question.** Which stored context selects the input edges when a standard chamfer recipe and the exact ASM treatment transition supply different edge candidates?

**Known.** A standard edge recipe can retain several primary-reference boundary candidates or an empty intersection. The same scope can carry a compact persistent identity with a nonempty treatment-transition chain. A chain describes the complete operation transition. The projector retains independently resolved recipe edges in a partial historical selection and retains the unresolved operand identities.

**Need.** A rule for the recipe's evaluation context and selected edge run that accounts for every operand and every edge of the treatment transition. A multi-member group also needs the assignment between members and selected edges when the recipe carries distinct selections.

**Conflict.** None.

**Note.** DR-333 tracks the candidate-face meaning of prefix record index `1`.

### DR-343. Chamfer angle of source kind `rotateAngle` or `Angle`

**Question.** How does an angle of source kind `rotateAngle` or `Angle` determine the second setback of a chamfer?

**Known.** `f3d.md` §3.1 "The scope reference names the Chamfer scope" gives the rule for source kind `Rotate Angle`. An operation with a 0.4 mm `leftDistance` and a 30-degree `rotateAngle` has input plane normals `(0, 0, 1)` and `(0.8660254037844384, 0, 0.5000000000000004)`. Its result treatment plane has normal `(0.6265218814381287, 0, 0.779403831193578)`. The stored distance is the setback on the second input plane. The other setback is approximately 0.230940108 mm, the distance multiplied by the tangent of the angle.

**Need.** Chamfers with a `rotateAngle` parameter on edges whose faces meet at acute, right, and obtuse angles, with both setbacks.

**Conflict.** The result plane of that operation forms an angle of approximately 21.2 degrees with the second input plane and 38.8 degrees with the first. The rule for `Rotate Angle` gives 30 degrees.

**Note.** The decoder reads each source kind as the angle at the reference face. It reports `feature.chamfer-angle-reference-assumed` for a source kind other than `Rotate Angle`, and for a set whose reference side is open (DR-341).

### DR-640. Chamfer parameter recovery from incomplete definitions

**Question.** Which value and role remain authoritative when a Chamfer set's parameter definition, owner backlink, source kind, or unit token is incomplete or inconsistent, and when can an owner's evaluated scalar be stale?

**Known.** A set's kind word identifies its distance and angle slots. The set references their owners. A parameter owner carries an evaluated scalar and a parameter reference; the parameter carries an owner backlink, source kind, and optional unit token. Fixed scalar records retain their record identities and values independently of a set list.

**Need.** Controlled saves that distinguish current parameter values from stale owner values, parameter namespaces that share an owner, and incomplete reference graphs with independent dimensions for each set.

**Conflict.** None.

**Note.** The decoder uses a unique parameter backlink when its owner is absent. It uses a stored owner or fixed scalar when the parameter definition is absent, with `feature.chamfer-parameter-value-assumed`. Explicit slots select the most likely role and canonical unit, with `feature.chamfer-parameter-unit-assumed` for a unit discrepancy. Ambiguous definitions retain the identified form and raw parameters with `feature.design-operand-omitted`. Explicit set references survive an owner-order conflict with `feature.chamfer-set-conflict`.

### DR-4208. Control fields of a through-all Extrude side

**Question.** What does control word `2` of a through-all `Extrude` side select in addition to the extent? Does the side extend through all with control word `2` in a symmetric form, beside a side that ends at a face, before a distance second side, and in the typed-reference and legacy shifted spellings, and with control prefix `1`? Does a thin-wall block with thin flag `1` keep its place behind a nonzero control field of the second side?

**Known.** `f3d.md` §3.1 "The extent form is carried by two further u32 values" gives the position of the fields and settles the extent for control word `0`, and for control word `2` in the plain reference spelling when the Extrude is one-sided, goes through all on both sides of a two-sided form, or has a distance first side and a through-all second side. In these forms control word `2` stands on each through-all side, for each travel direction, with a start offset, and with a taper. The wall block of the two-sided forms has thin flag `0` and stands behind the control fields. A one-sided cut that separates its body into two bodies can store control word `0`. A two-sided distance and through-all Extrude with target option `0` can store control prefix `1` and control word `0`.

**Need.** Two through-all cuts of one body that each leave one body and store control words `0` and `2`, with the option that differs between them. A two-sided distance and through-all Extrude that stores control prefix `1`, with its evaluated extent. Typed-reference and legacy shifted through-all Extrudes that store control word `2`, with their evaluated extents. A symmetric through-all Extrude, and one that ends at a face on its second side, with control word `2`. A thin two-sided through-all Extrude with control word `2`. A through-all Join.

**Conflict.** One-sided through-all Extrudes store control word `0` or `2` in the same extent form, and the other fields of the extent form do not separate the two.

**Note.** The decoder keeps each nonzero field in the native scope record and as a native option of the feature. It reads control prefix `1`, and control word `2` with other side extents or in the typed-reference and legacy shifted spellings, as through all, and charges `feature.extrude-side-control-assumed`. It charges the same loss for a block with thin flag `1` behind a nonzero control field of the second side. A field with a value outside `f3d.md` §3.1 leaves a reference-aware prologue unread on the first side, and on the second side with target option `1`. On the second side with target option `0` or in a typed-reference scope, and on the first side of a legacy shifted prologue, the decoder keeps the value and charges the same loss.

### DR-4586. Prefix byte before the operation of an Extrude

**Question.** What does the second prefix byte of an `Extrude` scope of type version `8` encode? Does the value `1` change the meaning of the operation fields that follow it?

**Known.** `f3d.md` §3.1 "An `Extrude` scope of type version `5` through `8` stores" gives the two prefix bytes of type version `8`. The second one is `0` or `1` and stands immediately before the operation. With an absent property block and an absent construction-group reference it is at scope offset 23 and the operation is at offset 24. With an eleven-byte construction-group reference behind an empty property block it is at offset 37, where `f3d.md` §3.1 calls it a marker byte, and the operation is at offset 38. The operation, direction, face-extend, start, and extent fields have the same places and value ranges behind both values.

**Need.** Two saves of one `Extrude` that differ in this byte, with the Extrude setting that differs between them.

**Conflict.** None.

**Note.** The decoder reads the fields behind the byte `1` with the meaning that they have behind the byte `0`. It charges `feature.extrude-prefix-byte-assumed` for an operation at offset 24, and keeps the marker byte at offset 37 in the native scope record.

### DR-4683. Target option and second extent word of a legacy Extrude

**Question.** What does a nonzero target option of a through-next or through-all side encode in the shifted and compact legacy `Extrude` layouts? What does a nonzero word 13 bytes after the first-side extent of a one-sided form encode, and a word greater than `1` there in a symmetric distance form?

**Known.** `f3d.md` §3.1 "A symmetric distance form of the shifted and compact legacy Extrude layouts" gives the places of both fields and their stated values. In the current reference-aware layout the word 13 bytes after the first-side extent is the second-side extent, and a one-sided form stores `0` in it.

**Need.** One-sided legacy `Extrude` scopes that store a nonzero value in each field, with their evaluated extents.

**Conflict.** None.

**Note.** The decoder reads the travel direction and the first-side extent, and keeps the value of the field in the native scope record and as a native option of the feature, with `feature.extrude-side-control-assumed`. It charges a target option other than `0` and `1` of a distance side in the same way where the distance tail does not read. Where the second-side extent lane is at offset 130 or 140, a word greater than `255` at offset 129 or 139 leaves the prologue unread, with `feature.extrude-prologue-unparsed`.

### DR-4208A. Shape target at scope-reference ordinal 4

**Question.** Does an `Extrude` to a body store a scope-reference ordinal before its first-side value `2`, and can that ordinal be `4`?

**Known.** The ordinal `4`, its zero byte, and the first-side value `2` of the shape-target form are equal to the through-all extent value `4`, its zero byte, and control word `2`. In the direct form, first-side value `2` stands directly after the seventh slot, and the marked offset reference follows it. An Extrude to a body, whose seventh slot names a target group at ordinal `2`, stores the direct form. The bytes of the ordinal form occur only with ordinal `4`, and only in through-all Extrudes. A through-all cut whose affected-body group stands at ordinal `4` stores them; the same cut with a taper has the group at ordinal `5` and stores the same extent value and control word. After these nine bytes a through-all side stores target option `0` or `1`, where the target payload of a shape target starts with a marked reference.

**Need.** An `Extrude` to a body that stores the ordinal form, with its scope frame.

**Conflict.** None.

**Note.** The decoder reads the bytes as a through-all side. Where the seventh slot names the group at ordinal `4`, it keeps the shape-target reading in the native scope record and charges `feature.extrude-shape-target-ordinal-assumed`.

### DR-360. One-sided face-target Extrude without a termination group

**Question.** Which stored relation supplies the termination face of a one-sided face-target Extrude whose operand roster has no termination group?

**Known.** A one-sided face target (direction `1`, first-side extent `2`) stores one role-`0x0000001100000000` termination group, distinct from its start group. A selected-face start adds one start group before it in scope-reference order. A shape target replaces the termination group with one role-`0x0000000500000000` target group.

**Need.** The termination face of such a scope, or the stored state that makes the extent end without one.

**Conflict.** A one-sided Cut scope can store a selected-face start, one start face group, a `Side1Offset` owner, no termination group, and no shape-target group.

**Note.** The Conflict scope has the DR-322 form: its seventh reference slot names its single face group.

### DR-361. Treated edges in executed treatment transitions

**Question.** Does an executed `Fillet` or `Chamfer` transition delete every treated edge?

**Known.** The two-face group rule assumes that the transition deletes every treated edge and that the treated edge set equals the transition-deleted set. The rule checks that the deleted-set size equals the member count, each member has two distinct preceding faces, each member's shared changed-edge candidates are nonempty and belong to the deleted set, the candidates cover that set, a perfect assignment pairs each member with a distinct candidate, and each resolved member edge belongs to the deleted set. A group selected by this rule charges `history.edge-selection-deleted-set-assumed`.

**Need.** A treatment whose treated edge survives the transition, or proof that every treated edge is deleted.

**Conflict.** None.

### DR-1096. Face members whose first recipe reference joins several preceding faces

**Question.** Which preceding face does a bounded-face member of an edge-treatment face group name when its first recipe reference joins several preceding faces?

**Known.** A constant-radius `Fillet` scope can store a role-`0x0000000800000000` edge group and a role-`0x0000001000000000` face group whose radius assignments name the same radius parameter and the same tangency-weight parameter. Each member of the face group is a full-layout edge identity whose local identity names its own bounded-face recipe record. The member has no edge recipe. The first recipe reference of the member joins two or three preceding faces. The transition changes exactly one of them, and the loop edges of that face are in the transition edge set. The transition keeps each other joined face, and none of its loop edges is in the transition edge set. The decoder takes the changed face as the named face, selects its loop edges in the transition edge set, and charges `history.edge-face-member-changed-face-assumed`. In a scope whose face group stays native without this reading, the leftover partition of DR-1068 gives the face group the same edges. In a scope with a one-member face group, the loop edges of the changed face and the edges that the first-side reference lanes of the edge-group members share are disjoint, and together they are the transition edge set. In a scope whose face-group faces bound one another, the union of the face group's edges equals the edges of the edge group.

**Need.** A Fusion save of a `Fillet` with one edge set and one face set at one radius, where the face set holds fewer faces than the solid and the first recipe reference of a face member joins several preceding faces. Compare the faces that each reference joins with the faces that the transition changes, with the faces of the face set, and with the treated edges in the input topology.

**Conflict.** The face operand of a member can resolve, by its Design-reference rules, to a preceding face other than the changed face that its first recipe reference joins. In the scope whose face-group faces bound one another, every member resolves to another face of the same face set, so the group selects the same edges under both readings. In the scope with a one-member face group, the member resolves to the changed face.

**Note.** None.

### DR-1082. Bounded-face members with several support contexts

**Question.** Which edges does a bounded-face edge-identity member of a `Fillet` group select when its recipe keeps several historical support contexts, and does a face member select edges that an edge group of the same scope also selects?

**Known.** A constant-radius `Fillet` scope stores a role-`0x0000000800000000` group with one recipe member and a role-`0x0000001000000000` group with three full-layout bounded-face identities. Both groups name the same radius parameter. Every identity of the scope carries the same two-edge transition set, and both edges blend at the group radius. The recipe member resolves to one of the two edges. The decoder resolves the same face for all three bounded-face members, and the first prefix reference of each recipe names a different face. Two members keep one support context, that face; the bounded-face rule gives each of them both transition edges. The third member keeps three support contexts, that face and the two other faces its references name. The decoder selects no edge for the third member and keeps the group native. A whole-face full-layout member whose first recipe reference names one preceding face selects every coedge edge of every loop of that face in the transition set, including the edges that an edge group of the same scope selects. A member whose face has an inner loop or an outer loop of more than four edges stores one further recipe reference for each added boundary face, and keeps one support context. A face set of three mutually bounding faces beside a one-edge set treats the union of the loop edges of the three faces, with the edge-set edge in both groups.

**Need.** A Fusion save of a `Fillet` whose face set holds three faces that bound one another, with one edge set at the same radius, so that one bounded-face member keeps several support contexts. Compare the first recipe reference and the support contexts of each member with the treated edges in the input topology.

**Conflict.** None.

### DR-1068. Edges of a native group in a shared treatment transition

**Question.** Does the one native group of a constant-radius `Fillet` scope take exactly the transition edges that the other groups of the scope do not take, and which of those edges does each member name?

**Known.** The scope stores two or more groups with the same constant radius. The native group has role `0x0000001000000000`. Each of its members is a full-layout class-313 edge identity whose local identity names the member's own bounded-face recipe record. Each recipe stores the same historical support contexts as the other members: every preceding face that the transition changes, each with its full boundary. The recipe references of a member start with one or two design references that differ between members and end with the same design references for every member. Every identity of every group in the scope carries the same transition edge set and the same radius candidates; each candidate has the group radius. Each transition edge lies on one support face and on one other preceding face. The other faces of the leftover edges are as many as the native group's members, and each holds two leftover edges. The edges that the sibling groups take lie between two support faces. A sibling one-member group with role `0x0000000800000000` has a recipe whose deleted and changed boundary sets equal the transition set; its member can be a lost reference. The decoder gives the native group the leftover set in increasing stable-slot order and charges `history.edge-selection-leftover-assumed`. A whole-face member selects every coedge edge of every loop of the preceding face that its first recipe reference names, in the transition edge set. This selection includes edges that an edge group of the same scope selects. The decoder resolves such a member from the named face and gives its group the full selection. A `Fillet` face group can store several byte-identical members for one face, so its member count can exceed its face count. The first recipe reference of each member joins two or three preceding faces, of which the transition changes one; under DR-1096 the member names that face, the bounded-face rule resolves the group, and the scope keeps no native group for the leftover partition. When every member names a whole face by its first recipe reference, the transition set equals the union of the loop edges of those faces and the edges of the edge groups.

**Need.** A Fusion save of the form above in which every member stores the same support contexts: a `Fillet` with one edge set and a face set at one radius, where the faces share corners with the edge-set edge and each holds two leftover edges. Compare the first recipe reference of each member, the loop edges of the face it names, and the treated edges in the input topology.

**Conflict.** None.

### DR-358. Compact complete-loop region identity across sketch arrangements

**Question.** Which area does a compact complete-loop group select when its stored rings state none by the rule of `f3d.md` §3.1 "The stored rings of a planar Extrude profile state the picked area by themselves", and the transition gives no complete certificate? The transition can have an updated far end cap, another start-cap outline, several bounded member regions, partial end sections of a two-sided Join, an empty face delta, an unbound history state, or a selected-face start.

**Known.** The compact group lists exterior and hole loops through persistent curve identities. An exact neutral loop join identifies each boundary. A one-sided blind Cut from the profile plane can certify its candidate set through the changed ASM planar regions and analytic lateral carriers. When this certificate is incomplete, the decoder takes the area that the stored rings state (`f3d.md` §3.1 "The stored rings of a planar Extrude profile state the picked area by themselves"), and retains the native selection when the rings state none. An inserted analytic end-cap union can certify a complete initial boundary for a one-sided blind Join or NewBody when its directed intervals agree and every inserted lateral face stays on the boundary within the sweep or continues a deleted lateral face on the same carrier. A two-sided blind Join or NewBody can certify its selection through equal gained region sets at both signed end heights, exact changed parallel sections, and bounded inserted, updated, and deleted lateral faces. An updated rectangular start cap aligned with the Sketch axes certifies a single exterior line group when its member graph has one bounded region and the complete changed-face envelope agrees with the rectangular sweep. A scope can have an updated far end cap, an empty face delta, or an unbound history state.

**Need.** Compact groups of these transition forms whose rings do not close by their own curves with the stored pieces, with the area that the Extrude takes, including intersecting and nested loops.

**Conflict.** None.

**Note.** This item covers groups whose further-region counts are zero.

### DR-335. Extrude bounded-face programs across boundary changes

**Question.** Which face does a bounded-face recipe of an earlier boundary select when several preceding faces carry the names of its own face, or when no face of the history that the recipe names carries them?

**Known.** `f3d.md` §3.1 "**Own face of a bounded-face recipe.**" gives the reading of a recipe that covers an earlier boundary, by the names of prefix operand zero, for `Extrude` profile, start, and termination members and for `DeleteFace` members. The decoder assumes that a face keeps these names across a boundary change, and that the named face which agrees with more nodes and complete names than each other named face is the selected face. Where the nodes of an `Extrude` start or termination recipe bind the complete boundary of a different face, the decoder selects the named face when the stored states support it alone, and else the bound face. `feature.extrude-face-recipe-bound-face-assumed` reports a bound face that the states do not support alone. For the profile of a Join or a Cut that starts at the profile plane it assumes that, of the pieces of a split face, the one piece that the transition deletes is the selected face when the transition keeps the piece that agrees with more nodes. For every other `Extrude`, the transition does not show the piece. Two named faces can bind the same nodes, or one can bind a node that the other does not while the other repeats a name in full. The target of an `Extrude` can be a face of another component ("**Extrude targets in another component.**"). The decoder reads its recipe in the state of the history of that component before the `Extrude`. It assumes the named face where no stored cap agrees with it. A target stays native where the BREP stream or the state of its component does not read, or where no face of that state carries the names.

A two-sided termination stores two bounded-face recipes with the same Design reference. One program has five nodes, of which four have a parsed two-clause structure. The other has four parsed two-clause nodes; its first prefix operand names a face slot whose preceding loop has eight edges. Its aggregate candidate lane contains four side faces. A further termination program has eight parsed nodes and two empty prefix-face lanes. Two further programs have five nodes each, including a node with one side clause, which binds a closed boundary edge (`f3d.md` §3.1). Their remaining candidates include several preceding faces.

A start group with one bounded-face member can have a recipe of two one-clause nodes and three prefix operands. The middle operand names a face through a positive Design reference and token `6`. The first and third operands have negative Design references and empty face lanes. The selected-face candidate and historical support lanes are empty.

A start group with one bounded-face member and a 123-byte primary frame has zero auxiliary path records. Each row below gives the counts of one such member, each counted in the preceding state of its scope.

| Nodes | One-clause nodes | Preceding candidates | Historical support contexts |
| --- | --- | --- | --- |
| 7 | 1 | 12 | 15 |
| 20 | 1 | 152 | 152 |
| 9 | 1 | 104 | 104 |
| 13 | 1 | 43 | 43 |
| 33 | 2 | 2 | 2 |
| 62 | 5 | 0 | 0 |

The 13-node member has one empty prefix-face lane. The 62-node member has 63 prefix operands, each with a nonempty face lane, and its selected-face candidate lane is empty.

The selected historical slots of an extent group can have zero or several model face identities in the BREP source of the bound ASM history. The decoder keeps the native identity and the historical witness of bounded-face extent picks and selected-face start picks, and resolves each pick only against the stored evaluation at its anchor. It selects no model face from a historical slot. The relation between these slots and model faces requires a state-qualified identity proof.

**Need.** An `Extrude` that starts at one of two faces with the same names, saved before and after an earlier item changes the boundary of each face, with the names of operand zero and the tags of both faces. An `Extrude` to a face of another component that a later item of that component changes, saved before and after a new pick of the face. The binding of empty prefix-face lanes (DR-170).

**Conflict.** None.

**Note.** A selection by the names of operand zero reports `feature.face-recipe-own-name-assumed`. The other start and termination groups retain their native identities when the candidate, support, complete-loop, and plane proofs remain unresolved.

A compact Sketch-point termination of an Extrude is tracked in DR-480.

### DR-4719. Context of a profile whose component did not move

**Question.** Which context does a profile pick of an `Extrude`, or a profile or axis pick of a `Revolve`, state when its Sketch lies in another component than the feature and both components stand as at the pick?

**Known.** `f3d.md` §3.1 "**Extrude profiles in another component.**" and "**Operands of a Revolve in another component.**" give the locators of both components. The decoder states no context and no loss for such a pick.

**Need.** The context of the component of the Sketch in each such pick, together with readers that take a profile pick with a context.

**Conflict.** `cadir-v11.md` §5.8 resolves a pick without a context in the component of the feature. The locators place the Sketch in its own component, which can stand away from the component of the feature.

**Note.** None.

### DR-4719A. Operands of a Sweep, a Loft or a sheet-metal feature in another component

**Question.** Do the locators in the operand groups of a `Sweep`, a `Loft`, a `BaseFlange` and a `ContourFlange` place the profile, the sections, the path and the rails at the pick, and can the groups of one feature name different components?

**Known.** `f3d.md` §3.1 "**Operands of a Revolve in another component.**" gives the locators of a `Revolve`. The decoder reads the same two locators in the operand groups of these features and keeps them on the native scope. A component that does not stand as its locators store it reports `feature.design-operand-omitted`.

**Need.** A `Sweep`, a `Loft`, a `BaseFlange` and a `ContourFlange` in one component that take their operands from Sketches of the root component, saved after a captured position moves the component. A `Sweep` whose profile and path lie in Sketches of two components.

**Conflict.** None.

**Note.** None.

### DR-359. Region selections with curve identities absent from their Sketch

**Question.** When a counted region selection names a curve identity that its Sketch no longer owns, do the atomic regions that the stored Cut transition removes equal the selected regions?

**Known.** A later Sketch edit can remove a curve identity that a region selection names. The reading takes the atomic arrangement regions that lose material on a changed plane parallel to the Sketch. The candidate set must pass the compact Cut certificate, its region count must equal the stored region count, and every stored member identity that the Sketch still owns must bound the corresponding region. A feature read this way charges `feature.profile-region-identities-stale`.

**Need.** A Cut whose stored transition removes a region outside its selection.

**Conflict.** None.

**Note.** DR-358 covers compact selections whose curve identities all resolve. DR-4328 covers the curves that replace the absent ones.

### DR-4328. Replaced curves of a stored profile without one tracked list

**Question.** Which area does an Extrude take when its stored profile names absent curves and its tracked-results table gives no single list of curves in their place?

**Known.** `f3d.md` §3.1 "A profile selection of an Extrude can name primary curve identities that no curve of its Sketch has" gives the reading of an exterior loop whose absent curves stand between two held curves, and charges it for a typed profile group, for a selection of several regions, for a region group with further regions, for a loop with two separate runs, for a run that starts and ends at one curve, and for a run whose replacing curves or held neighbours share a primary identity with another curve of the Sketch. A table can also name several held lists between the same two curves, or a held curve whose neighbours are curves of a later computation that the stored loop does not name. All curves of a stored loop can be absent, as for a circle, whose curve record names no neighbour. The curve record of an absent curve can hold several coincident curves, and the table can lack the absent curve. A stored loop of four curves can lose one curve that no held tracked curve replaces; the Extrude then takes the area that the three held curves enclose. The curve record of a curve of a hole loop names the curves that meet it along the hole, and does not state the traversal flag of the curve. An entry can name a primary identity that the Sketch holds and a secondary identity that no curve with this primary identity has; the table is not read for such an entry. The curve record of an exterior loop states sense `1` in a profile of one region; DR-883 asks for its sense in a profile of several regions. A profile that is the whole Sketch, with its curves in a profile group, can name an absent curve that the table replaces. The decoder does not use the table for this form, which includes the compact profile-loop selection.

**Need.** Fusion saves of an Extrude that takes a circle, a complete outline, and a profile with a hole from projected geometry, with the body behind the projection replaced so that every projected curve gets a new identity. The selected area of each Extrude after the change, also with an outline that has more curves than before. The same for an Extrude of two adjacent areas and for a loop that loses two curves apart from each other.

**Note.** The decoder takes such a selection from the certified transition and charges `feature.profile-region-identities-stale`. Regions that the transition shows without a certificate are taken when they meet the conditions of `f3d.md` §3.1 "The transition of an `Extrude` shows the parts of the profile", and charge `feature.profile-transition-region-assumed`. An Extrude whose profile is the whole Sketch, with its curves in a profile group, takes the regions of the transition under the same two charges, keeps the whole Sketch and charges `feature.profile-region-identities-stale`, or keeps a native selection. Another selection stays native.

### DR-357. Compact owned Thread option semantics

**Question.** What property does the prefix word encode, and what construction option does the byte `C` encode beyond its owner-reference order?

**Known.** The version-four class-`326/263` compact owned frame has a zero u32 at primary-relative offset 33. The compact marker starts at offset 37, the `6H` token at offset 42, and the designation at offset 46. Construction marker `00 01 00 00 00` has leading offset and length owners; marker `00 02 00 00 00` has trailing offset and length owners. Both trailers repeat the length and offset owner references. The selected internal cylinders have the stored minor diameters. The decoder retains these forms and their owner order.

**Need.** Controlled changes to the prefix word and construction option, with complete scope bytes, face orientation, and resulting geometry.

**Conflict.** None.

**Note.** DR-142 covers construction options and the reading of `C` as the end that the thread is measured from. DR-205 covers modeled extended-prefix entries.

### DR-334. Persistent tag token integer meaning

**Question.** What does the u32 integer after a Design recipe-prefix token and between a B-rep generic-tag token and its reference count mean? What does the u32 discriminator after the Design references of either state? Which faces does a join by a Design reference alone take from an attribute that holds a nonzero discriminator?

**Known.** The token, the token integer and the discriminator identify the persistent tag group. The faces of one flange can carry one token and the same Design references under the discriminators `0` and `0x04000200`, and a recipe prefix names each of them with its own discriminator. The decoder retains the integer in generic-tag groups and both standard-prefix token frames. A name joins a tag with the same token, token integer, discriminator and Design reference. A join by a Design reference alone takes the faces that `f3d.md` states after "A recipe also joins faces by a Design reference alone". Most groups store integer `0`. Edge-recipe prefix fields can store a nonzero integer, with values such as `4012`, `6798`, and `12173` after tokens `3273`, `726`, and `3666`. A nonzero recipe field can have a live generic-tag group with the same pair. The compared body-map suffixes, history-state identities, reference counts, and byte lengths differ from the integer. Edge-recipe occurrences of `4012` can equal an indexed record index and a Design type-table entity ID of the same Design stream, or differ from both. An Extrude prefix can store `(5, 82902527, -300)` and `(5, 1773368033, -300)`, and an input face of that Extrude carries the same groups. The latter operand is unframed. A later Extrude prefix of the same Design stream stores token `10` with integers `1437049394` and `1888070796`, each with references `-300`, `328`, `329`, `-372`, and `-373`; one input face carries both groups. These complete prefixes resolve to those two input faces. Main selected a different cylindrical face for each prefix after rejecting the prefixes and the nonzero tag groups. The intermediate reader retained the tag groups and rejected the unframed nonzero prefix operands, leaving both selections native. For token `10` with references `328` and `329`, equal-integer matching selects the input face that carries both groups; token/reference matching adds four faces whose groups store integer zero. All other references in the two prefixes have the same live candidates under both joins. The disjoint counted-name operands in DR-462 use integer zero in every name.

**Need.** Controlled edits of one flange that change one discriminator at a time must assign its bits. A Fillet, a body selection and an Extrude profile on a body whose faces carry both zero and nonzero discriminators must show whether their recipes mean the faces with a nonzero one. Determine whether equality of the retained integer is an identity invariant across revisions and how to frame an unframed token when several token lengths give valid integer/count/reference fields. Compare paired saves with the same persistent edge selection before and after an operation that gives a tag group a nonzero integer, for example a Fillet on an edge of a body that a Combine or a Split later changes. Each save needs the recipe prefix and the generic-tag groups of the BREP history. Resolve the counted-name candidate composition in DR-462 independently of integer equality.

**Conflict.** None.

**Note.** Zero and nonzero integers use the same pair comparison.

### DR-462. Counted persistent-name candidate composition

**Question.** How do the persistent names of one counted recipe operand constrain the selected face fragments when their live candidate sets overlap or are disjoint?

**Known.** Fillet and Chamfer members can carry counted operands with several persistent names. Intersecting the live name sets of a 29-member Fillet and a 12-member Chamfer resolves one edge per member; the transition of each feature deletes every resolved edge. Name union admits extra face fragments through `(2, 0, -420)`, `(2, 0, -421)`, `(1, 0, 328)`, and `(1, 0, 329)`, which makes singleton edge intersections ambiguous. A Fillet member can have a counted operand with `(1, 0, 530)` on two faces and `(7, 0, 375)` on a third face. Its other primary-side operand names a fourth face through `(6, 0, 375)`. The first operand's name sets are disjoint. Their union and the other operand share the edge between the third and fourth faces; the Fillet transition deletes that edge. A Chamfer transition can preserve main's selected edge and delete all fourteen edges selected with the common-name constraint. A Chamfer can have ten counted operands whose names each carry two Design references, one of which is common to six fragments of token `1`. The faces that carry every reference of each name select the ten edges of one face loop; the Chamfer transition deletes all ten and adds ten faces. The union of the references selected four edges outside that loop, two of which the transition keeps.

**Need.** Determine the relation between name order, historical name validity, and face fragmentation. Compare paired saves with the same selected edge before and after a topology change that makes the live name sets disjoint. Retain the counted prefix, the input and result generic-tag groups, and the complete edge transition.

**Conflict.** The common-name constraint removes aliases in the first case of the Known and a transition-deleted edge in the second. A Fillet member can name token `6` with two consecutive Design references. The faces common to both references select no edge; the union selects an edge on a face whose tag carries only the first reference, and the Fillet transition deletes that edge. Two further members show the same pattern, each for one edge.

**Note.** Within one name of a Fillet or Chamfer edge recipe whose first side names at least two reference ordinals, the decoder first uses the faces common to all Design references. It uses their union when no face is common or the common faces select no transition-deleted edge. The decoder uses the nonempty name intersection. For disjoint live name sets it retains their union and requires a unique transition-deleted common boundary edge for the fragment fallback. The inferred-selection loss records this assumption.

### DR-362. Non-outer loops in Loft section selections

**Question.** What do the non-outer loops of a Loft section's stored region selection select?

**Known.** A Loft scope can have two section groups on two Sketches. The first section group lists its Sketch's six-curve outer loop and its nested ten-curve non-outer loop. The second section group lists outer loop A and nested non-outer loop B of its Sketch. The stored body after the Loft has one lofted side face and two filled planar caps. Each cap has one loop. The lower cap follows the complete outer loop A of the second Sketch; the upper cap follows the six-curve outer loop of the first Sketch. Native section groups and counted spatial-profile member lists remain selection-coverage limits.

**Need.** A Loft whose stored body has a hole in a section cap, or a Loft whose stored section lists only an outer loop while that loop contains another loop of the same Sketch. Compare the stored selection flags with the cap topology.

**Conflict.** The Extrude reading of the same record form uses the exterior flag to select the exterior loop and the other loops to select holes. That reading selects rings for both sections of that Loft, while the stored caps have filled areas.

**Note.** The Loft section binder retains selections with non-outer loops as native profiles and records `feature.design-operand-native`.

### DR-461. Offset from a turned construction plane or a curved target, and direction to a target behind the start

**Question.** Which vector defines the signed target offset of a side that ends at a construction plane whose normal is not the profile normal? Which sign states the offset from a curved target face in the neutral limit? Which direction does a one-sided Extrude take to a target that is not a plane and that the profile meets on one side of the start plane, to an inclined target plane that crosses the profile in the start plane, or to a target plane that its offset moves across the start plane? Which direction does a two-sided Extrude take when its one target, with a distance or a through-all extent on the other side, does not lie on its own side of the start plane? What does direction reversal `1` select in a two-sided Extrude to two planes? How does the component of the Sketch of the profile lie in the component of the bodies when the two have different owners and the relative-placement carrier of the profile group states no placement?

**Known.** `f3d.md` §3.1 "`Side1Offset` and `Side2Offset` move the plane" gives the offset from a planar target face and from a construction plane. A `Side1Offset` of 2 mm from an outer cylinder of radius 10 mm ends the Extrude on the coaxial cylinder of radius 12 mm. The neutral limit counts an offset positive along the direction of its side, and the outward normal of a curved face has no single sense along that direction. `f3d.md` §3.1 "A one-sided Extrude whose start and target" gives the direction to a plane.

**Need.** A save of an Extrude with a nonzero offset to a construction plane whose normal is opposite to the profile normal, and one to a construction plane inclined to it, each with the end plane of the result. A rule that takes the sense of a curved face at the region that the Extrude reaches. An Extrude to a plane whose offset is larger than, and opposite to, the distance from the start plane to that plane. An Extrude to a curved face, a body and a vertex behind its start plane, with each direction-reversal value. A two-sided Extrude to two planes with direction reversal `1`. An Extrude with a target plane on one side and a distance or a through-all extent on the other, whose target plane lies on the side of the other extent. A save of an Extrude to a face with an offset whose profile group has a relative-placement carrier that states neither a matrix nor the identity.

**Conflict.** None.

**Note.** Without a stated placement of the Sketch, the decoder reads the Sketch normal as not turned against the bodies and charges the offset. The offset from a construction plane moves the plane along its normal, and charges `feature.extrude-target-offset-assumed` where that normal is not the profile normal or the plane does not have the frame of the Sketch. The offset from a target that is not a construction plane or a planar face that crosses the profile normal is the native option `f3d:Side1Offset` or `f3d:Side2Offset`. The decoder takes the direction to a plane from the place of that plane with its offset: `f3d.md` §3.1 "In the following cases the direction is open" lists the forms that charge `feature.extrude-target-direction-assumed`. The decoder does not read the extent of a curved target face. It takes the direction-reversal byte for such a target and charges the code, also where the profile meets the face on both sides of the start plane. A sketch of another component than the Extrude stores its placement in the frame of that component, and the target face lies in the frame of the component of the Extrude. The component of a sketch without a known scope is known in a document of one component. The sign of a neutral offset from a target face is relative to the direction of its side, and the decoder charges `feature.extrude-target-offset-assumed` for a nonzero one where that direction is open.

### DR-4697. Extrude caps against the z axis of the Sketch

**Question.** Which stored field states that an `Extrude` with a positive `AlongDistance` runs against the z axis of the stored Sketch placement?

**Known.** `f3d.md` §3.1 "**Normal of a redefined Sketch.**" gives the reading. An `Extrude` scope can store a unit profile normal opposite to the z axis of the Sketch, a positive `AlongDistance`, direction reversal `0` and the byte `1` at offset 27, while the sketch container stores the identity component placement and the caps lie on the side of the stored normal. A Sketch that was redefined onto the opposite plane gives the same pair of opposite vectors with the byte `0` at offset 27, and the caps lie on the side of the z axis of the Sketch.

**Need.** An `Extrude` with the byte `1` at offset 27 whose Sketch is redefined onto the opposite plane without a new pick, by a positive and by a negative distance, with the caps of each. The same with a start offset, with a target, with a through-all extent, and with two distances.

**Conflict.** None.

**Note.** The decoder takes the direction of a one-sided distance from the caps and reports `feature.extrude-direction-by-caps-assumed` where they lie against the signed distance. Other extents without a target, a target with a nonzero `ProfileOffset` from the profile plane, a start at a face, a distance whose caps decide no side, and a Sketch that is not known to belong to the component of the `Extrude` keep the z axis of the Sketch and report `feature.extrude-opposed-normal-assumed`, where the direction changes the result. A start offset runs along the z axis of the Sketch in both cases. The search for the profile regions uses the direction along the z axis of the Sketch.

### DR-465. Matrix Scale prologue word

**Question.** What does a nonzero matrix Scale prologue word control?

**Known.** The matrix supplies positive axis factors and translation consistent with its point-data center.

**Need.** Paired saves that change the word and preserve the factors and center.

**Note.** The decoder applies the stored matrix and records `feature.scale-matrix-word-assumed` for a nonzero word.

### DR-464. Matrix Scale body groups outside the prologue

**Question.** How do owned body groups absent from the matrix prologue contribute to the operation?

**Known.** The prologue lists the body groups for the stored transform. A scope can own additional body groups with the same body-selection role.

**Need.** Paired saves that vary the listed and additional selections independently.

**Note.** The decoder selects the listed groups and assumes that the additional groups select the same bodies. It records `feature.scale-unlisted-groups-assumed`.

### DR-469. DerivedInstance sources without a local occurrence join

**Question.** How does a `DerivedInstance` scope identify its inserted components when its ordered references do not give a unique local relation and occurrence carrier?

**Known.** The canonical scope kind identifies the derivation family. Its ordered reference run retains the source record indices. A local three-reference relation links an occurrence carrier to its owning scope. Source membership and placement can remain unresolved when this join fails.

**Need.** Identify the construction fields and definition references of the other scope generations and of references whose target records are absent.

**Conflict.** None.

**Note.** An unresolved construction prefix keeps a native component selection inside a neutral component insertion and reports `feature.derived-instance-component-insert-assumed`. A decoded prefix whose source relation or occurrence is missing keeps its known selection members and reports `feature.derived-instance-sources-unresolved`. Its native scope reference and ordered reference properties remain present.

### DR-466. Standalone joint source operand binding

**Question.** Which document identity namespace and occurrence context do qualified source paths select when their keys do not match admitted occurrence carriers?

**Known.** The qualified assembly scope carries connector frames and alignment values. Its occurrence path carries the source document identity, occurrence key, and ordered descendant keys. These fields describe a readable joint independently of availability of the referenced document.

**Need.** Document bundles with independently identified source documents and repeated component instances that bind each source path identity to its document and occurrence context.

**Note.** A standalone timeline feature names its decoded neutral joint while source operands remain unresolved. The decoder preserves their identities and charges `assembly.joint-source-binding-assumed`.

### DR-486. DerivedInstance source placement authority

**Question.** Which placement has authority when a derived source matrix differs from its joined occurrence carrier, or a nonempty source placement run omits that relation?

**Known.** The source placement table stores marked relation references followed by an identity selector or sixteen finite scalars. A joined occurrence carrier independently stores its placement. Both representations remain in the native construction.

**Need.** Paired saves that independently change the derived source placement and its occurrence carrier, including a nonempty source placement run that omits one relation.

**Conflict.** Source and carrier matrices can differ.

**Note.** Where no component-path record or direct operation table (`f3d.md` §1.4) gives the pose of the occurrence, a unique affine source placement supplies the neutral occurrence pose. Disagreement reports `feature.derived-instance-scope-placement-assumed`. In a nonempty run, an absent, conflicting or unusable source placement uses the carrier pose and reports `feature.derived-instance-carrier-placement-assumed`. A placement that exceeds finite millimetre coordinates remains native and reports `feature.derived-instance-placement-unrepresentable`. Both placement losses remain where a direct operation table, or a component-path record that only the any-length form reads, then replaces the pose. An independently bound finite current pose can supply its occurrence; unresolved occurrence membership remains in the neutral insertion.

### DR-487. DerivedInstance context transform and auxiliary fields

**Question.** In a `DerivedInstance` scope whose prologue reference names no component-mirror item, what are the roles of the prologue reference, the transform after the primary relation and the trailing GUID, and how do the auxiliary operand-path locators qualify the derivation source?

**Known.** The counted prefix has an ordered source placement run, an auxiliary pair run and an independently ordered repeated run of the pairs' relation references. A primary relation follows four zero bytes. A one-byte marker, an independent identity selector or sixteen-scalar matrix, an LP-UTF16 GUID and three zero bytes close the prefix. Auxiliary targets occupy eight bytes and can exceed a 32-bit record index. Typed references retain their inline GUIDs; typed auxiliary references identify operand-path locators. `f3d.md` §3.1 "**Component mirror.**" gives these fields for a step of a component-mirror item.

**Need.** Paired saves without a component mirror that vary the derivation context and each auxiliary target independently.

**Conflict.** None.

**Note.** All fields remain native. The second matrix is not composed into the neutral source occurrence pose; an explicit matrix reports `feature.derived-instance-context-transform-assumed`, except in a step of a component-mirror item.

### DR-620. Partial Sweep sections and controls

**Question.** What assigns section semantics to the role-`0x43` group, and what distinguishes a profile carrier from its separate selection group? Which source control encodes linearization?

**Known.** Sweep scopes carry a role-`0x43` group before a path group, or a profile carrier with a path and guide-face group without a separate selection group. Complete homogeneous output bindings establish the result family of a two-lane Sweep, of a six-lane Sweep of another prologue or of other bytes after its result operation, and of a short six-lane Sweep whose lead flag is `0` or whose references carry a type GUID. A six-lane Sweep whose solid flag stores another value or that an output body or the result operation contradicts, and a Sweep without a solid flag and without a resolved result body, takes its result family by inference with `feature.sweep-result-mode-inferred`, which preserves a known Boolean operation.

**Need.** Controlled changes of the section representation, region membership and linearization, with the remaining selections and scalar values held fixed.

**Note.** Remaining native definitions project as partial Sweeps. The path group stores the expanded selection and no record stores a tangent setting. The design states no operation for a Sweep without a decoded construction, with `feature.native-value-omitted`. A missing section, path or target of a decoded construction carries `feature.design-operand-omitted`. The decoder does not read guide faces from a role-`0x0000000500000000` group: the design states such a group as a guide rail, and reports the orientation and the profile scaling with `feature.design-operand-omitted`.

### DR-4231. Turn of a Sweep section with a guide rail

**Question.** Does the section of a `Sweep` with a guide rail turn about the path so that it keeps its direction to the rail?

**Known.** `f3d.md` §3.1 "A Sweep scope body stores the section orientation" gives the rail reference, the profile scaling and the orientation values `3` and `4`. The section stays perpendicular to the path. A rail in one plane with a straight path gives the same body with and without the turn, and a circular section hides it.

**Need.** A `Sweep` of a rectangular section whose guide rail winds about its path, saved without profile scaling, shows whether the section turns.

**Conflict.** None.

**Note.** The design operation states the stored orientation without a turn toward the rail, with `feature.sweep-rail-turn-assumed`, also for orientations `1` and `2` of a scope that lists a second path group.

### DR-621. Zero marker in the compact Sweep prefix

**Question.** What does the compact Sweep marker distinguish when it is zero?

**Known.** The ten-zero prefix and preceding word `1` occur with either marker value. The zero-marker form retains the six scalar-owner lanes and an existing-body group. The complete native parser requires marker `1`.

**Need.** A controlled change that toggles this marker while retaining the operation, selections and scalar controls.

**Note.** The design states no operation for such a Sweep, with `feature.native-value-omitted`. This reading does not depend on successful joins of unrelated scalars or selections. The marker and bounded source record fragments remain in `sweep:source`; complete native admission is unchanged.

### DR-485. Missing Decal image definitions

**Question.** Which source image and target does a Decal scope select when its image definition is absent or has an unparsed frame?

**Known.** The Decal scope identifies a presentation operation. Its prefix stores the image-asset reference, scope code, and target-group reference. The referenced image definition supplies the image basename.

**Need.** A save that preserves the selected image and target while its definition uses another framing form.

**Note.** The decoder retains the scope identity as an external image source and records `appearance.decal-definition-unresolved`. It preserves parsed prefix values in source properties and uses the target-group reference to select faces. Missing target bindings produce `feature.design-operand-native`. The missing placement of such a Decal carries `feature.design-operand-omitted`.

### DR-476. Controls of the wider SurfaceDeleteFace prologue

**Question.** Which settings do the controls before the ordered-reference count of the wide surface-delete prologue encode?

**Known.** `f3d.md` §3.1 "Unhealed surface-face removal" defines the ordered-reference partition. The scope names one role-`0x10` face group followed by its ordered members. Its fixed tail uses the common parameter-scope grammar. The wider prologue precedes the same reference partition.

**Need.** Saves that change one face-deletion setting at a time and identify the corresponding prologue control.

**Note.** The decoder reads the group as an unhealed face deletion and records `feature.surface-delete-face-wide-prologue-assumed`.

### DR-477. Additional face-deletion controls and incomplete group definitions

**Question.** Which controls in further face-deletion frames change the selected group or removal mode, and which face selections do incomplete group definitions name?

**Known.** `f3d.md` §3.1 "A `DeleteFace` scope has at least two ordered references" defines the face group and healing mode. The `SurfaceDeleteFace` family removes faces without healing. The scope retains its ordered references and source identity when its group cannot be bound.

**Need.** Controlled saves that vary further frame controls and complete native definitions for the referenced face groups.

**Note.** The decoder preserves the neutral deletion family. It records `feature.delete-face-frame-controls-assumed` for unfamiliar frames and `feature.design-operand-omitted` for missing or inconsistent face groups.

### DR-489. UnStitch prologue flag and reference runs

**Question.** Which setting does the selection flag of the compact and marked UnStitch prologues encode, and which records do their identity and source runs name? How many source references does an UnStitch store when its selection spans two or more bodies?

**Known.** `f3d.md` §3.1 "An `UnStitch` scope separates selected faces" defines the three prologue forms, the three counted reference runs, the face group, and the flag and runs of the extended prologue. The extended prologue stores a source run of zero or one reference for a selection in one body. For the extended prologue, the decoder assumes that chain selection adds every face of the body of a selected face to the face group and that `B` is `1` only when the operation separates every face of the body. It does not compare the members of the face group with the faces of the body.

**Need.** Saves that store the compact or the marked prologue with chain selection on and off. An UnStitch that separates every face of two bodies. A decoder reading of the faces of the consumed body, to check that the face group holds each of them.

**Conflict.** None.

**Note.** The decoder separates the member faces of the face group and states the chain-selection flag of each extended prologue that it reads. It records `feature.unstitch-prologue-controls-assumed` when it reads no extended prologue, when the scope has no single face group with members, when the ordered-reference table holds a record other than the group and its members, when a group member repeats or is no face operand, as in a body selection, and when the extended prologue names another face group, a separated-body count other than the member count, a separated body that repeats, a separated or consumed body that another part names, more than one source reference, or chain selection with an empty source run. It also records that loss when the extended prologue passes these checks and names one consumed body: the note states the chain-selection flag and assumes that the members are every face of that body.

### DR-488. UnStitch frames outside the three prologue forms and incomplete face groups

**Question.** Which controls do further UnStitch frames carry, and which faces does an incomplete face-group definition select?

**Known.** `f3d.md` §3.1 "An `UnStitch` scope separates selected faces" defines the ordered-reference table and its face group. The scope retains its ordered references in every frame.

**Need.** Controlled saves with further prologue forms and complete native definitions for the referenced face groups.

**Note.** The decoder keeps the neutral face separation. It records `feature.unstitch-frame-assumed` for a frame outside the three forms and `feature.design-operand-omitted` for a missing or inconsistent face group, and retains the scope references as the native face selection.

### DR-480. Extrude termination through a compact Sketch-point identity

**Question.** How does an Extrude termination group use a compact Sketch-point selection to set its travel, including an offset and a two-sided extent?

**Known.** An Extrude scope can own a termination group whose member `N` has a 37-byte identity record `N+3`. The identity record stores ten zero bytes after its indexed header, then two u64 values at offsets 21 and 29. This is the compact Sketch-point layout in `f3d.md` §3.1. The first u64 is the record index of a Sketch, and the second is the persistent identity of a point record that this Sketch owns. The point's stored coordinates are `(-0.125, -0.13, 0)` cm. A placement record maps this point to `(0, -1.25, -1.3)` mm. The profile Sketch has an identity placement. The final floor at the termination uses one plane surface at `z = -1.3` mm. The Extrude input topology has ten faces. The final topology splits the floor into six faces on that surface. Entity-selection decoding admits this compact identity for Loft point groups; Extrude termination projection consumes face operands and WorkPlane selections.

**Need.** A second independent design with this termination form and known point selection, plus paired point-height, offset, and sidedness changes. Establish the travel plane and the relation that preserves the selected Sketch point when its adjacent faces change.

**Conflict.** The termination group role also carries face targets. A point at the floor height and several coplanar final faces permit different face assignments.

**Note.** The decoder keeps the termination group native and reports `feature.design-operand-native`. DR-125 and DR-335 track counted face recipes.

### DR-481. Chamfer edge selection carried by bounded-face recipes

**Question.** Which edges do two bounded-face members of a Chamfer edge group select, and how do their boundary nodes assign the transition edges to each member?

**Known.** A Chamfer edge group with role `0x0000001000000000` can name two members. The compact identity prefix of each member names a local record. Each local record carries `bounded_face_recipe_data`, followed by a counted program with twenty parsed nodes. Both operands retain the same four preceding candidate faces. Their prefix references also name eleven further faces. References with two of the Design values have empty candidate lanes. The input topology has fifteen faces and thirty-eight edges. Each compact identity retains the same twenty-two transition edge candidates, in five runs of consecutive edge slots of five, three, six, three, and five slots, with one slot between adjacent runs. Each selected-face candidate has a four-edge preceding loop. The group has a 0.4 mm equal-distance Chamfer specification. A Chamfer can also store a role-`0x0000001000000000` group of nine full-layout bounded-face identities beside a role-`0x0000000800000000` edge group of thirty-two recipe members, both groups in one Chamfer set. The first prefix reference of each bounded-face recipe has a one-face candidate lane, and the nine named faces are distinct. One member names a face bounded by the other eight faces; its support contexts are those nine faces. Each of the other eight members names a face bounded by that first face, two of the eight faces, and three further faces; its support contexts exclude its named face. Every transition-deleted boundary edge of the nine named faces is an edge of the sibling edge group. A whole-face full-layout member of a Chamfer group selects every coedge edge of every loop of the preceding face that its first recipe reference names, in the transition edge set, except each loop edge at which the face meets its neighbour with tangent continuity. When the continuity of a loop edge is undetermined, the decoder keeps the edge and charges `history.edge-continuity-assumed-sharp`. Two members that name two adjacent faces together select every edge of both faces, and each member keeps the edge that the two faces share. A member whose face has a boundary edge split before the operation stores the face of each fragment and an edge reference to the split edge, and selects both fragments. A face group beside an edge group of the same Chamfer keeps the edge that both groups select. The first-reference rule holds for a selected face with a protruding boss and a through hole: the member treats every edge of every loop of that face.

**Need.** A Chamfer save of the compact twenty-node form above, to test the first-reference rule on compact identities. A save with a recipe reference whose candidate lane is empty. Fusion rejects a Chamfer on one fragment of a face that Split Face divides, so the save needs another construction that leaves such a lane.

**Conflict.** A complete twenty-node program, four face candidates, and a shared transition set permit several member assignments. Selecting every transition candidate assumes a group-level rule.

**Note.** The decoder retains the bounded-face operands and compact identity candidates. DR-224 tracks Fillet transition ambiguities; DR-244 tracks treatment groups whose transitions supply no candidate set. The same form also occurs as a Chamfer group with two bounded-face members and 13 transition candidates. A Chamfer can also retain one unresolved bounded-face group beside a resolved edge group.

### DR-482. Source binding of timeline-owned Base Feature results

**Question.** Which records bind the source bodies and placement of a timeline-owned `Base Feature` when its stored body runs have a complete result binding?

**Known.** A recipe-absent scope can have a timeline owner. The owner has paste type `BA3059E4-4B23-4D02-9D18-E7BB95C991F3` or body-to-component type `56225BC7-69B7-446A-9AEA-6AA25BC7806E`. A paste-owned scope can have a 324-byte frame whose owner frame carries a null removal GUID. Such a scope contains parameter-body and result-body runs followed by a counted passive-reference run, shared metadata, and a result-record run. Such a scope stores no source GUID pairs. `f3d.md` §3.1 "The counted references of a paste object name body groups" gives the source of each pasted body for it. A paste-owned scope can also have a 485-byte frame. Each of these paste-owned and body-to-component scopes retains a resolved stored-body definition. An object that moves its bodies stores their sources and the map between the component frames (`f3d.md` §3.1 "A paste object that moves its bodies").

**Need.** A save of a paste of two or more bodies without source GUID pairs, which confirms that its body groups follow the order of its body runs, and a source and destination component join for the body-to-component form. A cut and paste of two bodies of different size in one operation, with the order of the entries, the source GUID pairs and the results. Check the joins on two independent designs and compare the source and result topology, placement, and history transition. A consumed source requires its preceding-state identity.

**Conflict.** None.

**Note.** DR-260 tracks placement of a pasted copy. The result binding establishes the captured bodies. `design` states each of these features as the contribution of its stored bodies.

### DR-483. Terminal marker in an ordinary Base Feature count field

**Question.** What does the terminal byte of the marked null field mean when it is `1` before the repeated-reference count in a Base Feature envelope?

**Known.** A Base Feature scope record can have class pair `329/264`, frame length `318`, and a history transition. Its first two marked fifteen-byte entries name two records. Both targets have Body presentation-owner type `D3937028-C20C-4E65-B010-94AD418A5C20`. The eleven-byte field after those entries is a marked null reference with flag byte `0` and terminal byte `1`. A u32 count `1` follows, then a marked reference to the target of the first entry, a shared metadata record, and a result record. The decoder reads the ordinary result-body envelope when the terminal byte is `0`, and leaves this frame's payload uninterpreted. The history transition binds one body and supplies the resolved Base Feature result set.

**Need.** A rule for the terminal marker and the roles of the two initial reference runs. Compare a controlled capture, paste, and body-to-component operation with equal geometry, including their referenced Body records and preceding ASM state. Confirm the role rule in a second independent design before selecting a source or construction operation.

**Conflict.** None.

**Note.** The specialized scope payload stays uninterpreted. The result bodies remain available as a contribution of stored bodies.

### DR-492. Mesh face-group method, tolerance and selection semantics

**Question.** How do the method code, dimensioned boundary tolerance, two mesh-GUID references, leading Combine UUID and ordered UUID run define the historical face-group edit?

**Known.** `f3d.md` §3.1 "The mesh face-group parameter scopes" defines the registrations and prefix sequence. The method carrier stores `0` and `1`. Boundary tolerance has a length unit. The second mesh-GUID reference precedes the counted UUID run. Combine's leading UUID can also occur in that run. The construction member references a mesh body whose owning scope can precede the edit.

**Need.** Independent saves that vary method, mesh scale, selected-group order and cardinality, including edits to an existing subset and saves with absent inactive settings. Bind each UUID to a historical triangle group through its mesh-GUID state.

**Conflict.** The user-facing tolerance is described as a proportion of mesh extent; the native parameter is dimensioned as length.

**Note.** The decoder states a `GenerateFaceGroups` as a mesh operation of the native kind `f3d:GenerateFaceGroups` with the source mesh body, the method and the bounds, and reports `feature.design-operand-native`. For listed groups, a null first mesh reference and a bound whose parameter is not read, it reports `feature.design-operand-omitted`. It states no operation for a `CombineFaceGroups` and reports `feature.native-value-omitted`. The native records keep the method, the tolerance, the owner references of the bounds, the mesh references, the settings and the UUID run. A mesh import states the current mesh of a body whose GUID record a face-group scope names, also where an operation made an earlier state of that mesh, and reports `feature.mesh-import-state-assumed`. Where a mesh operation scope of `f3d.md` §3.1 made the current state itself, the import leaves that mesh to the operation. A mesh operation scope of another type version has the effect of a face-group scope on the import.

### DR-493. Partial PathPattern seed and placement semantics

**Question.** Which native evidence distinguishes a feature index from a coincident topology identity in a role-`0x4` PathPattern seed? Does a settings record whose owners stand before the seed group place the instances by the same fields as the other records? On which side of the start point does a symmetric path pattern of an even count put its unpaired instance, and does a symmetric extent measure one side or both? Where are the controls of a settings record whose lists do not end at the next indexed header?

**Known.** Role-`0x4` seed members carry a 29-byte compact identity. When this identity is the record index of the scope of an earlier feature, the decoder states that feature as the seed; otherwise the seed keeps its native identity with `feature.design-operand-native`. Both readings report `feature.path-pattern-feature-seed-assumed`. Reordered references place count and distance owners before the seed group. The decoder reads such a record by the same fields and reports `feature.path-pattern-reordered-settings-assumed`. A record of 267 bytes, or a reordered one of 298 bytes, can have lists that do not end at the next indexed header or owner references that do not agree with the scope reference table. The decoder reads its controls at offset 136 and reports `feature.path-pattern-settings-frame-assumed`. A marked path reference survives an unclosed group join with `feature.design-operand-omitted`. An unavailable start parameter reports `feature.design-operand-omitted`.

**Need.** Independent feature and face seeds with colliding identity values, controlled edits that vary instance count and distribution in the reordered settings form, and symmetric path patterns with an even count, with the extent distance type, and with the flip flag.

**Conflict.** A compact identity can also match a topology identity in the captured history.

**Note.** DR-290 tracks the placement from a start point that is not the start of the path. A symmetric pattern states its count as the total of both sides. Its extent stays `None`, the flip flag of a symmetric pattern stays the native option `f3d:path_flipped`, and `feature.design-operand-omitted` reports an even count and an extent. Unavailable placement controls report `feature.design-operand-omitted`.

### DR-550. Captured component-position semantics and frame

**Question.** Do Position row matrices represent captured occurrence poses in each occurrence's assembly context? Does marker 1 select identity? How do nested contexts and occurrence identity lists affect the frame?

**Known.** `f3d.md` §3.1 "A Position scope has type GUID" defines the counted rows, matrix omission marker, suffix, and typed locator backlinks. [Capture Position](https://help.autodesk.com/view/fusion360/ENU/?contextId=ASM-CAPTURE-POSITION) captures the positions of moved or rotated components. [Snapshots](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Snapshots.htm) creates snapshots when transforms are pending. [Occurrence.transform2](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Occurrence_transform2.htm) gives orientation and position in the occurrence's assembly context. The design states a Position that the timeline lists as a native operation and reports `feature.native-value-omitted`. The native operation states the record number and the matrix of each row, and the native records keep the locator paths. Final assembly placement remains the stored placement.

**Need.** Controlled saves with one translated occurrence, one rotated occurrence, two independent poses, nested occurrences, a repeated selector, and a return to identity. Compare the row matrices with API snapshots and `transform2` values at each timeline state. Vary an occurrence identity list independently.

**Conflict.** None.

**Note.** Native rows retain the source coefficients and selector references. Neutral rows retain source order, repeated selectors, and unresolved occurrences.

### DR-4471. Assumed frame parts, joint list and flags of a captured Position

**Question.** Which records do the rows and the joints of a scope name whose targets have another type than the operand-path locator or the joint record? Does a set flag byte of a row change the row? Does an inline type GUID in a row reference of version 6 only move the rest of the row? Can one scope have row references with and without an inline type GUID? Can a reference of a joint or of a freedom name a record of a different segment or of a different document, and can it store an inline type GUID? Which u32 before the rows is the joint count of version 6, and which field order does a version-6 joint have? Does version 1 of the operation base type always end the suffix with one zero byte? Which record has the version-4 row at offset 99 without a joint list before it? What do the flag byte of the prefix, the flag byte of a row, and the values of a listed joint state? Do the records after a Position scope without ordered references belong to the parameter companion before that scope when a construction recipe or a typed dimension frame is among them? Can an annotated dimension frame follow a parameter and such a scope, or stand before such a scope and a parameter owner without a scope? Can such a scope lie between the records of an edge selection? Which place has such a scope in a stream without a timeline? Can such a scope store a history state? Which envelope is live when a record has envelopes with and without ordered references?

**Known.** The decoder takes one reading for each of these frame parts, which `f3d.md` §3.1 "A Position scope has type GUID" gives. It keeps the reading only when the parts that it reads end at the reference count, and reports `feature.position-frame-assumed` for the parts that §3.1 lists. For version 6 it takes the second of the two u32 before the rows as the joint count, and the joint order of version 5. For a version-4 scope of 319 bytes before its reference count whose prefix it does not read, it keeps the row at offset 99 and leaves the prefix unread. The decoder does not end the payload of a parameter companion at a Position scope with an empty ordered-reference table when a construction recipe or a typed dimension frame follows the scope before the next record that ends a payload: the payload continues to that record. It reports `parameter.companion-payload-assumed` for each stream with such a payload. It passes the scope in the same way when it looks for an annotated dimension frame after a parameter or before a parameter owner without a scope, and reports `dimension.frame-interval-assumed` where such a scope stands between the frame and each record that gives it an interval, and when it searches for the edge recipe of the last member of a construction group, and reports `feature.edge-operand-interval-assumed`. In a stream without a timeline it gives such a scope no place and reports `feature.position-order-assumed`. It does not read an empty table in a scope that stores a history state; the record reports `feature.position-envelope-unparsed`. Of envelopes of one record it keeps those with ordered references and reports `feature.scope-envelope-superseded`. A scope that has row references with and without an inline type GUID stays unread and reports `feature.position-envelope-unparsed`. The files under `corpus/` have only version-6 records with both flag bytes 0, an empty ordered-reference table, without joints, and with references without an inline type GUID. The native records keep each value of a prefix that is read. The design operation states the record index and the matrix of each row, not the flags or the joints, and reports `feature.native-value-omitted`.

**Need.** A version-6 capture whose references store an inline type GUID. A capture with a set row flag in version 6. Controlled captures after one driven joint of each motion type, with the joint value set to a known number, in scopes of class versions 4, 5, and 6. A capture with a set prefix flag in each version. A capture in a segment whose operation base type has version 1. A version-4 record of 319 bytes before its reference count whose prefix is not a joint list with its rows. Compare the freedom code and the last f64 with the motion type and the driven value. Capture once with a joint limit set and once with a locked joint. Compare the flag bytes of a capture that the user makes with one that a joint edit makes. A sketch dimension that Fusion writes after a capture, with the parameter that it governs. A capture that Fusion writes between the records of an edge selection.

**Conflict.** None.

### DR-490. Operand containers of unqualified Assemble connectors

**Question.** Which occurrence or document contains a connector when its scope retains the connector reference and frame but its operand qualifier does not decode, or its path has a skipped wrapper index and does not select an occurrence completely?

**Known.** The Assemble connector grammar in §3.1 of `f3d.md` retains two native references, their operand-local frames, alignment scalars, and facing. Each reference identifies a source record within the Design stream.

**Need.** Controlled assemblies that identify both selected components and vary the operand paths independently of the connector frames and alignment values.

**Note.** The neutral joint uses the native scope identity as its operand object and the stored construction reference as its native element path, with a missing document container. `assembly.connector-operands-assumed` names this operand-context assumption. `assembly.motion-binding-assumed` records the adjacent-motion or fixed-relation reading from DR-250. The timeline feature names the retained joint before archive operand descent. A missing document identity supplies no implied occurrence placement.

### DR-491. Source membership and container of an unbound Component Insert

**Question.** Which source occurrence and containing component does a Component Insert scope select when its relation carrier or authored placement path remains unresolved?

**Known.** The shared identity and matrix scope forms in §3.1 of `f3d.md` retain an occurrence identity, one relation reference, and a scope-local placement. This includes the 256-, 257-, 261-, 267-, 271- and 275-byte identity scopes and the 385-, 389- and 399-byte matrix scopes with legacy tails (the scope validator also admits 272-, 276-, 400- and 404-byte lengths). The carrier contributes the source occurrence role used by external-reference binding. The scope occurrence identity can repeat across scopes. A 400-byte matrix scope whose relation names an attributed carrier that stores the scope's insertion matrix followed by a different matrix binds that carrier's external occurrence, and the carrier's matrix is the current pose (`f3d.md` §3.1, `corpus/f3d/component_insert_moved_by_joint.f3z`).

**Need.** Controlled assemblies with independently varied source occurrences, containing components, and placement matrices, including a retained relation with an unresolved source document.

**Note.** A scope whose exact relation names the placement carrier of one external reference joins the occurrence of that reference (`f3d.md` §3.1) and incurs neither loss below. Each other authored insertion scope with a decoded placement that binds no carrier can produce one unresolved-prototype occurrence at the document root. The per-scope membership reading is assumed. `assembly.component-insert-container-assumed` records that container-frame reading. A feature with unresolved source membership uses its native selection in a neutral component insertion and reports `feature.component-insert-membership-assumed`. The native scope retains the relation reference, occurrence identity, and decoded placement.

### DR-506. Motion roles of additional Assemble owners

**Question.** How do additional rotation, translation, yaw, and roll owners select enabled motion axes, limits, and rest positions when the joint motion is unresolved or has multiple freedom lanes?

**Known.** The counted owner run in §3.1 of `f3d.md` names additional owners in local order. Parameter source kinds identify rotation and translation minimum, maximum, and rest values, and yaw and roll values. A two-reference run can contain a minimum and a rest value. Angular evaluated values use radians and linear evaluated values use centimetres. A scope can retain these owners when its joint motion remains unresolved.

**Need.** Controlled saves that vary one enabled axis, one limit, or one rest position at a time and retain all joint and motion lanes. Distinguish the authored owner values from enabled solver limits for combined freedoms.

**Note.** The neutral relation uses the decoded adjacent joint motion with a fixed relation fallback. `assembly.additional-owner-motion-assumed` names the assumption that the added owner-to-motion interpretation remains native. The feature retains each source parameter expression under `parameter:NAME` in its source properties. The native scope retains the counted references, owners, and evaluated values.

### DR-553. Treatment recipe references with empty preceding face lanes

**Question.** Which historical face does a treatment recipe reference select when its persistent names bind to an empty face lane in the feature-input state?

**Known.** The first-side reference ordinals select preceding face-boundary lanes. A Fillet recipe operand can have a first lane that names one face of the input state and an empty second lane. The decoder retains the recipe programs, persistent names, and transition candidates.

**Need.** The reference-to-face binding across the preceding topology revisions, with the selected faces and edges identified in independent designs.

**Conflict.** None.

**Note.** The unresolved members retain their native identities and report `feature.design-operand-native`. DR-164 tracks selectors over populated lanes; DR-224 tracks incomplete transition proofs.

### DR-570. Additional SplitFace method controls

**Question.** Which splitting methods do SplitFace method-control tuples outside the documented surface-intersection, closest-point, and along-vector forms select?

**Known.** The method control stores a u32 family, a u8 projection, and a u8 extension after the nullable direction reference. The recognized tuples are recorded in `f3d.md` §3.1. Other tuples remain available as raw controls.

**Need.** Controlled saves that change one splitting method setting at a time and identify the resulting tuple.

**Conflict.** None.

**Note.** The decoder keeps the SplitFace operation with an `Unresolved` method and records `feature.design-operand-omitted`.

### DR-571. Along-vector source binding

**Question.** How do several ordered input references of an along-vector carrier, or an input in another document, identify a neutral direction source?

**Known.** The carrier stores a finite three-component vector and ordered input references. The vector can be retained when the source feature or its definition is unavailable. `f3d.md` §3.1 "The selector of a direction" gives the binding of one input.

**Need.** Saves of a Split Face along a vector whose direction has several inputs, with the selected entities in order, and one whose direction is in another document.

**Conflict.** None.

**Note.** The decoder retains the vector, complete reference qualifiers, and the readable prefix of an incomplete input run in a typed along-vector method. The native payload distinguishes a complete run from an unavailable or truncated run. External targets do not select same-numbered local records. `feature.design-operand-omitted` records the unavailable neutral source; an incomplete local reference partition also records DR-572.

### DR-4642. Frame of a solved direction outside the settled locator forms

**Question.** Which frame has the solved vector of a point-direction record in these forms?

- An along-vector `SplitFace` whose first locator names an operation table.
- A `SilhouetteSplit` or a `SurfaceRuled` whose first locator has a null construction reference.
- A record with one null reference and one locator.
- A record with a locator that is not a wide version-5 locator, with a null-construction matrix locator, or with the 77-byte null-construction identity locator.
- A record of type version 1 or 2 that does not store two null references after its input run.

**Known.** `f3d.md` §3.1 "After the counted input run, a version-4 point-direction record stores two nullable references" gives the frame for the other forms.

**Need.** A Split Face along an axis of the root component and along an edge of a turned sibling component, made in the dialog in a turned component, with the resulting edges. A Ruled Surface and a Silhouette Split in a component whose occurrence transform is not available to the feature. Version-1 and version-2 records in a turned component.

**Conflict.** None.

**Note.** Where both locators give a pose, the decoder turns the vector by the two poses, and it charges `feature.direction-frame-assumed` when this changes the vector. This applies to the first form, to a locator of version 2, 3, or 4, to the null-construction matrix locator, and to the locators of a version-1 or version-2 record. In the other cases it states the stored vector in the frame of the component that owns the scope and charges the same code. A record without bytes after its input run is not charged in a design with one component.

### DR-572. Incomplete SplitFace reference partitions

**Question.** How do additional ordered references outside the tool group, target group, and decoded along-vector references affect a SplitFace operation?

**Known.** The tool group precedes the target group and their members appear contiguously. An along-vector scope can carry a direction carrier and its input selections after the group members.

**Need.** Controlled scopes with additional reference members whose records and roles identify their relation to the SplitFace operation.

**Conflict.** None.

**Note.** The decoder projects the readable method and selections and records `feature.split-face-groups-unresolved` while the full ordered partition is unproved.

### DR-573. Unresolved SplitFace tool selections

**Question.** Which role-`0x0000002100000000` selections identify splitting geometry beyond resolved paths, WorkPlanes, and historical face selections?

**Known.** The role can carry path, plane, or face selections. Its ordered native selection remains available when a unique neutral geometry cannot be established.

**Need.** Controlled selections that vary the native entity type and record path independently.

**Conflict.** None.

**Note.** The decoder projects the SplitFace operation with its readable method and records `feature.design-operand-native` or `feature.design-operand-omitted` for unresolved tools or targets.

### DR-574. SplitFace face projection failures

**Question.** Which face selections require additional projection rules?

**Known.** A face-selection projection can fail while decoding a SplitFace group.

**Need.** A face selection and its complete registered operand frame for each unsupported projection.

**Conflict.** None.

**Note.** The decoder retains the native group.

### DR-554. Interior null timeline items

**Question.** Does a null item before a non-null reference occupy a timeline position?

**Known.** A counted feature-timeline run can contain a one-byte null before another local reference. The local references retain their serialized order.

**Need.** Controlled saves with a removed or suppressed timeline item and a visible timeline, including a save with a null between two readable references.

**Conflict.** None.

**Note.** The decoder assumes the null names no item and reports `feature.timeline-null-slot-assumed`.

### DR-530. Placement of object-prelude occurrences that no component path names

**Question.** What gives the local placement of an object-prelude occurrence, whose carrier GUID follows the ordinal directly, when no component-path record names it as its target?

**Known.** An occurrence carrier can have an object property prelude, a one-byte ordinal prefix with value `0` or `1`, and one closing placement. Its carrier GUID follows the ordinal directly. The closing component reference precedes the placement flag. A component-path record that names such an occurrence as its target stores a world pose that differs from the closing matrix. In a stream with a component-path record, where every record is read as a local path form and names one unique expanded occurrence, the closing matrices of the object-prelude occurrences that no record names place their solved bodies coaxially with the bodies they mate with. In a stream with no component-path record, the closing matrices of the object-prelude occurrences of parts on a board place the bodies of the parts inside the board outline and on its top or bottom face, also where the stored body frame of the part lies off the board. A single such carrier in a stream with no component-path record rotates the X axis of a solved body to Z; the mating body has axis X. A carrier with a two-byte prefix and a source marker is placed from its closing matrix under the assumption that the matrix is in the component frame. The leading-source and closing-local placements in the F30 generation are separate fields in another complete envelope.

In the leading-flag form, a placement set when the occurrence is created is its closing matrix, and the stream stores no component-path record. A move after creation, pending or captured, adds a component-path record of the component and the occurrence, which stores the new pose, and the carrier keeps its creation frame. An occurrence that is added while another occurrence of its component has a pending move stores in both matrices the product of the inverse pose of that other occurrence and its own pose; its component-path record stores its own pose.

**Need.** A controlled object-prelude save with a moved component, with and without a component-path record for it, its original and solved BREP frames, and an independent current placement. Determine the reference frame of the closing matrix and the body-frame correction of the single carrier above.

**Conflict.** Treating the closing matrix of an object-prelude carrier whose GUID follows the ordinal directly as a solved-body local placement, in a stream with no component-path record, gives the incorrect mating placement of the single carrier above.

**Note.** The decoder retains the native carrier. It assumes the closing matrix is the local placement in the component frame of the owner when the carrier's Design stream reads every component-path record it stores as a local path form, every one names one unique expanded occurrence (a pose chosen among several instances does not), and none names the carrier as its target. A record with a superseded occurrence chain (`f3d.md` §1.4) does not count as one that names the carrier: a carrier that such records alone name takes its closing matrix under `assembly.local-occurrence-path-pose-superseded`. It records `assembly.local-occurrence-object-prelude-assumed` when the stream stores a component-path record and `assembly.local-occurrence-pathless-prelude-assumed` when it stores none. Otherwise the matrix-bearing occurrence keeps its stored body frames and the existing `assembly.local-occurrence-unplaced` loss. The condition applies to each Design stream separately. Identity frames retain their definition frame. Ancestor placement must also resolve. A carrier whose one-byte prefix has value `1` takes the same rules as value `0` and also records `assembly.local-occurrence-ordinal-prefix-one-assumed`; the meaning of that value is not known. An object-prelude occurrence whose two-byte prefix carries a source marker (flag 0 or 1) is placed from its closing matrix without that proof, with the assumption loss `assembly.local-occurrence-marked-prelude-assumed`. A carrier that an assembly alignment operand path names, with no frame sense, is placed from its closing matrix and carries the same assumption loss; an occurrence that an assembly operation places from an operation matrix does not.

### SM-03. ContourFlange travel and thickness side

**Question.** Which operation words select a body or a component result of a ContourFlange, and what does the unit vector of its scope state? In a scope of version 3, 4 or 6, which controls select sidedness and thickness orientation, and is a ContourFlange without a `BendRadius` parameter built with the bend radius of its rule?

**Known.** `f3d.md` §3.1 "A version-7 `ContourFlange` scope stores" defines the extent and the side of a version-7 scope, and its travel where the vector is zero: Side One lies to the right of the first picked curve, in its drawn direction, and a positive `AlongDistance` runs along the normal of the sketch. The scopes of version 3, 4 and 6 state no extent and no side in the projection. The registered ContourFlange prefix carries a vector before the AlongDistance owner, an operation word, an unassigned control before the source carrier and an inline thickness copy. Signed distances and the linked rule's inside bend radius, K factor and thickness decode independently. The projection reads a unit vector as travel direction with `feature.contour-owner-vector-direction-assumed` and states the operation word as stored. The explicit BendRadius parameter takes precedence over the bend radius of the rule. Where the settings or the scope name a record that overrides the bend radius and no BendRadius parameter reads, the bend radius is unstated. A version-7 scope without that parameter is built with the radius of the rule. For versions 3, 4 and 6 the projection states the radius of the rule with `feature.contour-rule-radius-assumed`. The K factor of a version-0 rule carries `feature.contour-material-scalar-factor-assumed`. A missing rule uses the inline thickness copy with a separate assumption loss. A bounded unique rule reference before the exact settings owner tail is loss-coded when the versioned optional-slot grammar does not match. Missing definitions use a matching scoped owner's cached database-centimetre scalar with a named loss. When both owner and definition frames are absent, a unique registered parameter-owner reference following the vector supplies the AlongDistance role through a separate assumption loss. Missing carrier or settings links preserve independently decoded travel. Source-region selections retain the complete native profile program.

**Need.** Controlled saves must vary the result choice, and must store a unit vector in a version-7 scope, with the stored controls and resulting topology compared. Saves of version 3, 4 or 6 must also vary extent and thickness side. A ContourFlange scope before version 7, without a `BendRadius` parameter and under a rule whose bend radius differs from its thickness, must be compared with its bend faces.

**Note.** The API's SideOne default and per-side symmetric distance are described in [ContourFlange orientation](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_ContourFlangeInput_orientation.htm) and [Sheet Metal Features](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/SheetMetalFeatures_UM.htm).

### DR-562. Occurrence of a cross-component Combine tool body

**Question.** Which occurrence of its component supplies the body that a cross-component `Combine` tool names?

**Known.** The browser node of a tool names the body entity suffix and the creating scope. The history-only body-map pair of that suffix names the BREP blob and body selector. The operand-list body-selection record stores an occurrence list before the body-node list. The context GUID of a body-selection record names the component definition that holds the body (`f3d.md` §3.1 "**Body context.**"). It is the same GUID for each occurrence of that component. A tool that this GUID binds selects a body slot in the `.smbh` stream of the component, and the slot is the same for each occurrence.

**Need.** A design that places one component more than once and combines the body of one placement, with the occurrence-list entries of the tool decoded against the component instance records.

**Conflict.** None.

**Note.** A generated tool identifies its generating feature and body-map pair only. A tool that its context GUID binds identifies its body slot and BREP stream only. When the design places the component of the tool several times, `feature.occurrence-path-unresolved` reports the occurrence.

### DR-4332. Combine tool whose context GUID names no known component

**Question.** Which component holds the body of a `Combine` tool when its context GUID differs from that of the target and one of the two GUIDs names no known component?

**Known.** The context GUID of a body-selection record of a `Combine` is the body context of the component that holds the body (`f3d.md` §3.1 "**Body context.**"). A component definition that stores several such references gives no body context. A body-selection record of a `CopyPasteBodies` scope can store a context GUID that no component definition stores.

**Need.** A `Combine` with a tool of another component whose context GUID no component definition stores as its body context.

**Conflict.** Two different context GUIDs indicate two components, and the tool is read as a body of the component of the target.

**Note.** A tool that keeps a body slot of the target's history by this reading reports `history.body-recipe-history-inferred`.

### DR-564. Reference-framed EdgeFlange width and boundary programs

**Question.** How do wrapper members and boundary programs select the flange width law across reference-framed operation variants?

**Known.** The operation prologue and closing group run have equal edge counts. Their wrapper and main-group slots pair by ordinal. `f3d.md` §3.1 defines the full-edge wrapper. A five-member wrapper carries a main-group reference, two boundary-group references and two owners named `EdgeOffset_1` and `EdgeOffset_2`. The signed owners retain zero and negative lengths. The boundary references retain independent source programs.

**Need.** Controlled saves that vary each boundary object and each signed offset independently, and a symmetric and a two-sided width in a version-7 scope, with the main-edge order unchanged.

**Note.** `feature.edge-flange-signed-offsets-assumed` records the wrapper-linked offset association. `feature.design-operand-native` names the decoded boundary programs. `feature.design-operand-omitted` reports the width where a reference-framed edge has no full-edge wrapper or the scope owns an `EdgeWidth`, `EdgeWidth_1` or `EdgeWidth_2` parameter. A missing construction reports `feature.design-operand-omitted` for its fields.

### DR-565. Independent EdgeFlange parameter recovery

**Question.** Which saved parameter value is authoritative when an EdgeFlange owner or definition is unresolved?

**Known.** The operation names height and angle owners. A parameter definition can retain its owner backlink, and a parameter owner stores an independent finite cached scalar. Length values use database centimetres and angular values use radians. The display-unit token is stored separately.

**Need.** Controlled saves with a changed definition, changed owner cache or unresolved display-unit token while the other parameter fields remain fixed.

**Note.** `feature.edge-flange-cached-parameter-assumed` permits a cached scalar when its definition is absent. `feature.edge-flange-parameter-unit-assumed` permits the database unit convention when the display-unit token is unresolved. A missing value reports `feature.design-operand-omitted` and preserves other inputs.

### DR-566. Unresolved EdgeFlange height targets

**Question.** Which neutral construction does a retained to-object height selection identify when its source target is unresolved?

**Known.** A to-object height carries a target group, target selection and signed offset owner. Each input has an independent source identity. A local WorkPlane or WorkPoint target has its own construction scope.

**Need.** Controlled to-object flanges whose selected construction remains external or unresolved while the signed offset is retained.

**Note.** `feature.design-operand-native` names the decoded target selection program. `feature.design-operand-omitted` reports a target selection that is unresolved. The target and signed offset remain independent neutral construction inputs.

### DR-655. Profile loop entries without a sketch-curve record

**Question.** Which record carries the curve of a profile loop entry when no sketch-curve record of the owning Sketch has the entry's primary identity?

**Known.** A typed-reference profile selection can store one loop of seven entries under a Sketch owner. The Sketch holds a line record for the primary identity of every entry except the fifth, and one further line record whose identity no entry names. Without the fifth entry, the six remaining lines form one closed boundary once the lines of the fourth and seventh entries end at the line of the first entry. No uint64 property in the stream holds the primary identity of the fifth entry outside the selection and ASM history records. A loop can have one entry under a Sketch that holds twenty circle records whose primary identities increase in steps of two. The entry names the next value in that step, and no circle record carries it. A selection can list fifteen entries with consecutive even primary identities under an owner that no Sketch placement, curve record, or point record names. The seventh, ninth, tenth, fourteenth, and fifteenth of these identities are carried by curve records of another Sketch, which has its own placement and selection. A typed-reference profile selection can have a sketchless chain record (`f3d.md` §3.1). Its asset GUID is not the asset GUID of the containing Design, and no archive member of its project has it as a document or asset GUID. Its decimal owner text names no entity suffix of the Design stream, so the owning Sketch belongs to another design, and its seven primary identities match no sketch-curve record of the Design. Four other records of the Design store the same asset GUID followed by one further GUID, the same in each record. The Extrude of this selection is the first timeline feature, and no Sketch precedes it. A compact sketchless profile selection can have an asset GUID other than that of the containing Design and a GUID as its owner text.

**Need.** A stored carrier or a derivation rule for absent curves whose surviving members fail the complete directed-boundary and transition certificate in `f3d.md` §3.1. The Sketch that a typed-reference owner text names when no Sketch placement, sketch-curve record, or sketch-point record of the Design stream carries that owner. The document that owns the asset GUID of a sketchless chain record's selection when no archive member carries that GUID as a document or asset GUID.

**Note.** A selection whose surviving members pass the stale-identity certificate in `f3d.md` §3.1 binds its certified regions with `feature.profile-region-identities-stale`. Each other selection stays native with `feature.design-operand-native`. A compact sketchless profile selection also reports `feature.extrude-profile-sketch-absent`.

### DR-670. Carrier state of a Hole on a reconstructed plane

**Question.** What do the carrier position and the carrier point parameters of a face-point Hole store when its point record names a reconstructed plane at another position?

**Known.** The carrier has `refType` `19`. The point record has `refType` `17` and its position lies on the reconstructed plane. The carrier position differs from the point-record position, and the carrier point parameters share their first value with the point-record parameters. The drilled cylinder lies on the point-record position.

**Need.** A second Hole whose carrier and point record disagree, with the Hole saved before and after the plane is moved.

**Note.** The entry point is the point-record position. The carrier position is retained in the native carrier record.

### DR-671. Second direct selection of a Hole on a reconstructed plane

**Question.** What does the second direct support-face selection of the same Hole select, and how does it relate to the carrier input?

**Known.** The Hole scope references two direct support-face selections after its point-data records. The first is the sole input of the point record. The carrier input names the second. The second selection owns a record with a sketch name and a sketch frame in place of a reconstructed plane record.

**Need.** A second Hole whose carrier input names a sketch selection, and a save that moves the sketch.

**Note.** The sketch frame is not used for placement.

### DR-760. Structured Chamfer recipes on faces with several deleted boundary edges

**Question.** Which input edge does a member of a counted Chamfer group select when its standard edge recipe has a two-sided structure, complete counted-prefix operand ordinals, and primary-reference face boundaries with several transition-deleted edges?

**Known.** The scope binds to one ASM history through the BREP of its edge-recipe faces, as DR-150 records. Each counted operand keeps one program ordinal across its names and their Design-reference lists. The member recipe resolves against the input state of that history. Each side lists boundary-edge counts and topology triplets of incident edges and vertices. Two groups of one scope can have twenty members each and the same input state. Their transition deletes 34 edges. Each group resolves the same six edge slots. Fourteen members retain multiple candidate edges or unresolved reference contexts. Their primary-reference face boundaries hold eight or more transition-deleted edges. The projector retains the six resolved edges and fourteen operand identities in a partial historical selection.

**Need.** A rule that maps the side entries and topology triplets, with complete prefix-operand grouping, to one input edge, or a group assignment that distinguishes selected edges from the other transition-deleted edges.

**Conflict.** None.

**Note.** DR-342 tracks chamfer recipes whose transition selections conflict.

### DR-705. Cut Extrude whose removed planes disagree with the sampled regions

**Question.** Which rule selects the atomic regions of a Cut `Extrude` whose counted selection matches no arrangement face when the planes that the Cut changed select more regions than its transition certifies?

**Known.** A Cut `Extrude` can have a Sketch of three profiles and an arrangement of 14 atomic regions. The Cut changes three planes parallel to the Sketch. The regions whose interior points a changed plane held before the Cut and not after it do not pass the exact transition certificate. Its counted selection lists four rings of four, four, one, and four curves, and one ring has incidence words greater than two. No ring matches an arrangement face.

**Need.** The rule that relates the incidence words greater than two to the removed regions, or a certificate that selects the removed regions without the sampled points.

**Note.** The selection stays native with `feature.design-operand-native`.

### DR-706. Cut Extrude with atomic regions that have no sample point

**Question.** How are the atomic regions of a Cut `Extrude` found when the arrangement has a region with no point more than one model tolerance from its boundary?

**Known.** A Cut `Extrude` can have a Sketch of 54 profiles and a counted selection of eight rings of three curves. The arrangement has 72 faces. The sampler rule of the cap certificate (`f3d.md`) reads a narrow region through a grid point or a row midpoint. A region narrower than two tolerances has no sample, and no removed-region candidate forms for it. The rings come in pairs of the same three curves in opposite order.

**Need.** A certificate that does not sample regions narrower than two tolerances.

**Note.** The selection stays native with `feature.design-operand-native`.

### DR-575. SplitFace direction carrier type disagreement

**Question.** What does an inline target type that disagrees with the registered type of a SplitFace direction carrier mean?

**Known.** The inline GUID names the target record type. The primary index and type registration identify the point-direction carrier and its bounded member frame.

**Need.** Controlled files that independently identify the carrier when its inline qualifier and registration differ.

**Conflict.** The reference qualifier and the registered carrier type make different type claims.

**Note.** The decoder retains the uniquely registered point-direction carrier and its readable vector as the most likely interpretation, preserves the original qualifier, and records `feature.split-face-carrier-type-assumed`.

### DR-780. Sketch-profile frames without a nested region selection

**Question.** Which profiles does an Extrude sketch-profile frame on a spatial Sketch select when the frame stores no nested region selection? What does a selection record `N+3` that is neither a region selection nor a text selection select on a planar Sketch, and which profiles does a frame without a region selection select when its curve selections resolve to no region?

**Known.** `f3d.md` §3.1 "A sketch-profile record `N` can carry a nested profile-region selection" gives the two known forms of the selection record. An Extrude frame on a spatial Sketch can store a nested region selection. Their selected regions include hole loops, loops of projected curves with nonzero secondary identities that bound no spatial profile and loops of two coincident full circles.

**Need.** A frame on a spatial Sketch without a nested selection, and the stored body of its Extrude transition. A frame on a planar Sketch of several profiles whose selection record has another form, and the stored body of its feature.

**Note.** On a planar Sketch, the decoder takes the complete Sketch for both cases and reports `feature.profile-whole-sketch-assumed`. On a Sketch with more than one profile, the decoder selects every distinct profile of such a frame only when the far caps of the Extrude transition certify their union; otherwise the frame stays a native spatial-Sketch selection with `feature.design-operand-native` and `feature.profile-region-unresolved`. On a Sketch with one profile, and for one profile that the selection groups or a nested region selection name, the decoder states the profile when the far caps do not certify it, with `feature.spatial-profile-transition-assumed`. A selection of several profiles stays a native pick with `feature.profile-region-unresolved`.

### DR-4750. Start of an Extrude of a spatial Sketch

**Question.** Does an Extrude that starts at its profile plane start at the plane of the selected curves of a spatial Sketch or at the Sketch plane, when the two planes are parallel and apart?

**Known.** The curves of a spatial Sketch have their own positions, and the placement of the Sketch stores its plane. The Extrude stores a start at the profile plane or an offset from it.

**Need.** A one-sided distance Extrude of a closed loop that is parallel to the plane of its spatial Sketch and apart from it, with the stored body of its transition.

**Conflict.** None.

**Note.** The decoder starts the Extrude at the plane of the curves and reports `feature.extrude-spatial-profile-start-assumed`. The side of a target face is computed from the Sketch plane.

### DR-781. Planar Sketch selections with secondary curve identities

**Question.** Does a nested profile-region selection of a planar Sketch frame whose members store nonzero secondary identities name planar profile loops the same way as one whose members store zero?

**Known.** Planar Sketch frames can store such selections. In a spatial Sketch frame, a member's primary and secondary values match a curve record's persistent identity pair.

**Need.** Planar frames with nonzero secondary members whose selected regions are proven against the stored Extrude bodies.

**Note.** The decoder reads a planar frame's member with a nonzero secondary identity as naming the curve of the Sketch with that primary and secondary pair, as in a spatial frame. When no curve of the Sketch holds that pair and two or more curves of the Sketch with the member's primary identity lie on one line or circle carrier, the member names those curves, the split pieces of the carrier. Otherwise a member whose pair no curve of the Sketch holds leaves the selection unresolved. Curves that one sketch command makes together, such as an offset, carry nonzero secondary identities.

### DR-810. ReplaceFace control and partial support selections

**Question.** Which selection applies when a referenced support definition is incomplete, what does the flagged-prefix word mean, and what does the trailing identifier select?

**Known.** `f3d.md` §3.1 "A `ReplaceFace` scope replaces" gives the prologue, the tangent chain of its Boolean control, and the construction-plane support. A flag-01 prologue can store word `0` and the null trailing identifier with a surface-body or a construction-plane replacement.

**Need.** Saves that each change the flagged-prefix word or the trailing identifier, with complete definitions for each selected group.

**Note.** `feature.replace-face-flagged-prefix-word-assumed` retains the word as auxiliary metadata while applying the selections. `feature.replace-face-frame-assumed` uses owned group roles when the prefix is unresolved. `feature.design-operand-omitted` reports incomplete or ambiguous definitions. `feature.design-operand-native` names the native selectors. `feature.replace-face-identity-assumed` retains a nonnull identifier as auxiliary metadata.

### DR-1251. Sheet-metal flange form under a localized kind spelling

**Question.** Which stored field tells a base flange, an edge flange, and a contour flange apart among the scopes of type `7AFA0A65-B53C-472C-ACA4-5C7C0A65001C` when the kind spelling is in another language?

**Known.** `f3d.md` §3.1 "A `ContourFlange` scope uses type GUID" separates these forms by the stored scope kind. The three forms share type version `7`, and a design saved in another language stores a localized kind spelling for each of them. The decoder then keeps the scope as a native feature.

**Need.** Saves of each flange form in two languages, with the bytes that differ between the forms outside the kind spelling.

### DR-665. Planar face of an Extrude profile selection with an unbound member identity

**Question.** Which planar face does an Extrude profile selection member select when its local identity is bound to no ASM entity of the history?

**Known.** In a profile that names no Sketch curves, the member's local identity is read as an entity slot of the preceding state. This read can name a loop or coedge of a cylinder wall. A profile face is planar, so the cylinder wall is not the selected face.

**Need.** A save in which a bound and an unbound member select the same planar face, or a save that stores the planar face's own identity beside the unbound member.

**Note.** A selection whose one face has a cylinder, axis, or radius carrier row and no plane row stays native and reports `feature.extrude-profile-face-curved` with the profile group ID and face slot.

### DR-790. Design role of saved free edges

**Question.** Which Design meaning does a saved free edge of an ASM BREP blob have: visible model geometry of the component, or an edge that the kernel keeps for a timeline feature?

**Known.** A saved free edge is an `edge` record in the saved top-level range of the ASM stream with a null owner coedge (`asm.md` §5.2 "**Edge (98 B):**"). No coedge, loop, or face uses it. A design can store from 4 to 912 saved free edges. The decoder emits each one as one wire body, and the count per design equals the count of null-owner-coedge `edge` records in the selected BREP blob. No Design body binding, body member, or body visibility record names a saved free edge. The `affected_saved_edges` property of Extrude, Fillet, Chamfer, and Thread transitions lists them. A saved free edge can have the same end positions as an edge of a body with faces in the same design, and it can be a closed edge.

**Need.** A Design record that names a saved free edge, or a rule that relates a saved free edge to the feature that creates it, and the visibility of that edge in the component.

**Note.** `f3d.md` §3.1 "A local occurrence is a child of each occurrence" excludes saved free-edge bodies from component body coverage. A saved free-edge body without a product-definition owner is reported as `assembly.saved-free-edge-body-unowned`.

### DR-812. Draft parting controls

**Question.** On which side of a fixed parting line, and with which sign, does each angle of a flipped Draft with two angles or a symmetric angle act? Which side of a moving parting line takes the angle when the Draft is flipped? Which mode does a moving parting line store, and what do the auxiliary scalars, the boundary flag, and the u32 one before the fixed-edge marker of the later form control?

**Known.** `f3d.md` §3.1 "Draft anchor kinds `2` and `3` have a parting prefix" gives the prefix, the two kinds, the direction of a moving parting line, and the modes of a fixed one. The prefix names the angle owners, drafted-face group, pull group, tool group, and an optional fixed-edge group. The file-backed legacy layout has anchor kind `2`, mode `1`, a zero second angle, and an absent fixed-edge reference.

**Need.** A flipped Draft about a fixed parting line with two unequal angles and a flipped Draft about a moving parting line, whose sides are identified by the angles of the resulting faces, a Draft about a moving parting line with fixed edges, and controlled changes of the auxiliary scalars and the boundary flag.

**Note.** The decoder reads both explicit parting-control anchor kinds (`2` and `3`) and the legacy two-anchor-group layout as parting-line Drafts and reports `feature.draft-parting-controls-partial`. It transfers the drafted-face selection, native tool selection, and resolved pull. For a fixed parting line it transfers the angle or angles of the mode, and for a moving one the first angle. The second angle of a symmetric Draft stays the native option `f3d:draft_opposite_angle`. The native construction retains both angles, all control values, and the fixed-edge reference.

### DR-811. Partial Draft anchor construction

**Question.** Which anchor selection applies when a Draft's pull construction, scalar lanes, or referenced groups are incomplete or ambiguous?

**Known.** The owning scope and complete same-stream groups retain native selector identities. A unique referenced owner at local ordinal zero retains the signed first angle in radians.

**Need.** Complete anchor definitions and unique selector bindings for these forms.

**Note.** `f3d.md` §3.1 "A `Draft` scope whose prologue names both angle lanes" gives the neutral plane of an anchor group with one plane face. For another anchor group, the decoder retains a partial neutral-plane Draft with native anchor and face selectors and any recovered angle, and reports `feature.draft-neutral-anchor-assumed`. A finite angle outside the neutral slope domain remains native and reports `feature.design-operand-omitted`.

### DR-792. Pose of an unresolved legacy insertion

**Question.** Which current occurrence pose accompanies a legacy insertion whose source carrier or operation table remains unresolved?

**Known.** The insertion scope stores an identity or rigid insertion frame. A separate occurrence carrier or operation table can store the current pose. The scope retains its occurrence identity and relation reference independently of those records.

**Need.** Controlled assemblies that move an inserted occurrence while retaining the insertion scope and independently varying its source carrier and operation table.

**Note.** `assembly.legacy-insert-frame-assumed` names the assumption that an unresolved occurrence uses its scope-local insertion frame as its current frame. `feature.component-insert-membership-assumed` separately names unresolved source membership. A decoded source binding takes precedence over this fallback. The public API separates [initial position](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Occurrence_initialTransform.htm) from [assembly-context position and orientation](https://help.autodesk.com/cloudhelp/ENU/Fusion-360-API/files/fusion_Occurrence_transform2.htm).

### DR-800. Short compact Coil controls

**Question.** Which options do the two control bytes of the 454-byte ten-reference Coil scope encode?

**Known.** The scope stores `1,1` in the control pair and uses the compact operation, extent, left-hand, section-position, and section-shape lanes. The parameter owners identify the driving dimensions. The reference table names a body-target group, its member, a persistent support selection, and a solved placement construction.

**Need.** Fusion-authored paired saves that vary each control independently while retaining the extent, section, placement, and Boolean result.

**Conflict.** None.

**Note.** The decoder applies the compact discriminator meanings and reports `feature.coil-short-controls-assumed`. It retains signed driving dimensions and the checked solved placement. An unbound placement remains native. A missing or ambiguous target group retains the Coil with an unresolved Boolean selection and reports `feature.design-operand-omitted`.

### DR-813. Compact Cylinder base frame and inferred-axis bytes of a support

**Question.** Does the compact extended Cylinder form place its base at the origin of the support frame, and what do nonzero inferred-x and inferred-z bytes of a Cylinder or Coil support placement state?

**Known.** The compact form stores byte `0x01` in place of the zero byte before the matrix, and no matrix. A placement construction uses the same marker for an identity matrix. The inferred-axis bytes of a support placement hold values from 0 through 255. The support frame composed on the left of the local matrix agrees with the cylinder that the stored BREP history holds, in axis, both end centres, and radius, for nonzero values of either byte. The solved frame of a version-4 Coil support placement with both bytes `1` agrees with the Coil body that the stored BREP history holds, in axis, start point, and radial direction.

**Need.** A cylinder that stores the compact form, with its base centre and axis read back. Two saves of one cylinder whose support placements store different inferred-axis bytes.

**Conflict.** None.

**Note.** The decoder uses the support frame as the base frame of the compact form, and it uses the stored support frame for every value of the two bytes. It reports `feature.cylinder-local-frame-assumed` for the compact form and for a nonzero inferred-axis byte. For a Coil with a version-4 support placement it uses the stored frame for every value of the two bytes, and reports `feature.coil-inferred-axis-assumed` for a nonzero byte. A Coil with a support placement of another version keeps its native placement where one of the bytes is nonzero.

### DR-596. BoundaryFill cell on recompute

**Question.** By which rule does a recompute choose the cell that it keeps? What do the first u32 and the side byte of the record state?

**Known.** `f3d.md` §3.1 gives the record, which describes the selected cell. With two overlapping solid tools `A` and `B`, a record of `A` ∩ `B` and a record of `A` − `B` each occur with the result body `A` ∩ `B` and with the result body `A` − `B`. The lists, the first u32, and the face names of the record are equal in both cases. A design whose record and result body are both `A` − `B` can recompute to `A` ∩ `B`. The first u32 has the values `1` and `2`. For a plane whose normal is `+Z`, side `0` is the cell above the plane and side `1` is the cell below it.

**Need.** The stored value that differs between two saves with equal records and different result bodies, or evidence that no stored value does, and a save with a cell on each side of a plane with a reversed normal.

**Note.** The decoder states each cell as the number of its selected-cell record and reports `feature.design-operand-native`. An unread cell list reports `feature.design-operand-omitted`.

### DR-597. BoundaryFill tool bindings

**Question.** Which tools does a `BoundaryFill` scope name when its operand lists do not read? What does a group state that neither list names? Which tools and cells do the groups of the 413-byte scope select? Which body does a body group name when its member stores an empty persistent-reference table?

**Known.** Every group that the two lists name is a tool. The scope prefix starts with the operation word; the body-group list, the plane-tool list, the settings reference and the cell list follow it, and the removal form puts two more lists and a removal byte in front of the body-group list.

A 413-byte `BoundaryFill` scope has eight ordered references. Reference zero is a group with role `0x0000000400000000` that counts two members, the body-recipe records of references one and two in that order. References three and five are groups with role `0x0000000500000000`; each counts one member, the body-recipe record of references four and six respectively. Reference seven is the settings record. The fill has two solid result bodies.

A role-`0x4` group at the start of the ordered-reference table can thus hold body-recipe members, where a plane group of the plane-tool list holds one direct selection. A role-`0x5` group holds one body-recipe member in the 413-byte scope and in a scope whose lists read. The member stores a persistent-reference table, and its candidate faces select a body of the state before the fill. In a scope whose lists read, that body is a tool. The sole body-recipe member of a body group whose two optional references are present can store an empty persistent-reference table. Such a member names no face that identifies its body.

**Conflict.** The 413-byte scope has as many role-`0x5` groups as result bodies, which pairs each group with one kept cell. The role-`0x5` groups of a scope whose lists read are body tools, and its cells are selected-cell records outside the ordered-reference table.

**Need.** A save of the 413-byte form with two kept cells, and a second save that keeps one of the two cells with the same tools: compare the role-`0x5` groups and their members. The operand-list layout of the scopes that do not read, the use of a group outside the lists, and the body that each `body_recipe_data` identity of a member with an empty table names.

**Note.** The decoder reads the members of every group that no read list names as tools and reports `feature.boundary-fill-tools-assumed`. For unread lists, it does not state whether cells that touch merge. A null list entry reports `feature.design-operand-omitted`, and a tool without a neutral selection reports `feature.design-operand-native`.

### DR-598. BoundaryFill Boolean targets and control words

**Question.** Which bodies receive the selected cell volumes for Join, Cut, and Intersect? What effects do additional operation words specify?

**Known.** Operation words 1 through 4 specify Join, Cut, Intersect, and New Body respectively.

**Need.** A stored target relationship for the three Boolean operations and controlled saves for any additional operation words.

**Note.** The effects project with `feature.design-operand-omitted` when they require existing bodies. An unassigned operation word reports `feature.design-operand-omitted`.

### DR-599. BoundaryFill auxiliary references

**Question.** What roles do the settings fields, remaining prefix bytes, and named-tail references carry?

**Known.** The selected-cell prefix contains a version-zero settings reference. The removal form contains two counted lists. The named scope tail supports associated references and optional middle and closing references.

**Need.** Controlled saves that vary the auxiliary references and settings while keeping the selected cells and tools fixed.

### DR-819. Opaque word in a distance Extrude

**Question.** What does a nonzero opaque distance word of a one-sided or two-sided distance form encode? What does a nonzero word at the end of the distance tail of a one-sided or two-sided distance form encode? Does a thin-wall block with thin flag `1` keep its place behind the word in a one-sided or two-sided form with eleven-byte references?

**Known.** Scopes with this word store a solid operation, a profile-plane start, and fixed distance and taper carriers. The reading of the legacy shifted layouts takes the word with every start. `f3d.md` §3.1 settles the word of a symmetric distance form. The word also occurs in one-sided distance forms. A two-sided distance form with face-extend option `2` stores `2` in this field and `2` in the place of its measurement word. The same form with face-extend option `0` stores `0` in both. A typed one-sided distance form stores `0` or `2` in the place of its measurement word, also with target option `0`. In a typed one-sided or two-sided form, the word is nonzero only when the word that ends the distance tail is nonzero. A Join transition inserts an end cap at the stored distance. A Cut transition opens the material between the start plane and the existing end cap within the stored travel.

**Need.** Paired saves that vary this word and identify the Extrude setting or record that supplies it. A two-sided save for each face-extend option. A thin one-sided Extrude with this word in a scope with eleven-byte references.

**Note.** The decoder retains the word and its offset. It also reads a typed one-sided or two-sided distance form that stores target option `0` and a nonzero last word, and retains the last word when the side-two taper slot is absent or names a scope member. Another taper slot leaves the last word unread and uncharged. Neutral projection uses the stored distances and reports `feature.extrude-opaque-distance-word-assumed` for a one-sided or two-sided form. In a scope of a type version after `6` with eleven-byte references, the decoder reads the thin-wall block in its usual place behind the word. A block with thin flag `1` of a one-sided or two-sided form charges the same loss again, and a block that does not read charges `feature.extrude-wall-block-unparsed`.

### DR-880. Typed timeline-owned Base Feature body pairing

**Question.** How do the typed body records' passive-reference properties bind the parameter-body and result-body runs when their targets differ from the run positions?

**Known.** A one-body typed frame has a `BASEFEAT_PM_BODY_REF` property on the first body record that names the second body record and a `BASEFEAT_DM_BODY_REF` property on the second record that names the first. The reader pairs the two counted runs by position and uses the first entry's width for both runs.

**Need.** Paired saves with different property targets or entry widths, and the corresponding final body geometry.

**Note.** The decoder retains positional pairing with `feature.owned-body-pairing-assumed` for the typed body runs; on typed paste frames whose source GUID pairs are missing or unresolved, it also reports `feature.paste-sources-unresolved`.

### DR-820. Region member lists across a crossing curve that leaves the arrangement

**Question.** Which stored relation selects one member per fragment or one member per curve run at an interior crossing whose other curve leaves the arrangement?

**Known.** A counted list in a planar Extrude can name five curves once each. A non-construction line crosses one listed curve inside the selected face. Both arms of the crossing line leave the cycle graph. The final B-rep agrees with the face bounded by the five named curves. The decoder retains exact fragment matches and reads a unique boundary run across a pruned transverse interior crossing with `feature.profile-crossing-runs-assumed`. `f3d.md` §3.1 "The member list of a counted region names a neutral profile" makes every point where two curves meet a node, and a walk counts a curve once for each fragment. A line that ends on a rectangle side splits that side into two fragments, and the member list names the side twice. In the arrangement of the five-curve list, a non-construction line crosses one of these curves inside the selected face; both parts of the crossing line leave the arrangement. The walk of the face holds the crossed curve as two fragments, so the list matches no walk. The final B-rep of the Extrude matches the face that the five curves bound.

**Need.** Paired saves with the same profile and a changed crossing-curve endpoint, tangent, or cycle connection, with the corresponding counted member lists.

**Conflict.** None.

**Note.** Endpoint splits retain their fragment multiplicities.

### DR-895. Only direction record of a rectangular pattern without a payload assignment

**Question.** Which direction owns the only direction record of a rectangular-pattern scope whose direction one is not active, when no pattern payload names the record as the direction-two record or carries a V displacement?

**Known.** `f3d.md` §3.1 "A rectangular-pattern scope can store an indexed pattern payload" gives the owner of the record when one payload is linked to the scope: offset 122 names the direction-one record, the first reference of the distribution block names the direction-two record, and the V displacement gives direction two when no direction-two record is stored.

**Need.** A save with count one or zero distance in direction one, one direction record, and no linked payload or a payload with a zero V displacement, with its instance positions.

**Note.** The decoder reads the record as that of direction two and charges `feature.rectangular-pattern-direction-two-record-assumed`.

### DR-892. Packed-direction split component flag `Z`

**Question.** What does the `Z: true` key in the descriptor of a packed-direction stream or split component encode?

**Known.** The flagged components inflate to their declared byte counts, the two components have equal lengths divisible by four, and every value read as f32 is finite and lies in [-1, 1]. A flagged corner-normal stream decoded with the `{T: 3}` layout matches the triangle face normals with mean dot product 0.997; the mirror component order gives -0.997. An unsplit stream can store the flag in its own descriptor, `{D: 3, T: 3, U: true, Z: true}`. Its payload has the length and the value range of the unflagged layout, and its decoded corner normals match the triangle face normals.

**Need.** Paired containers of one mesh saved with and without the flag.

**Note.** The decoder reads the flagged payload with the `{T: 3}` layout, retains the flag on the native split-stream record, and reports `mesh.component-flag-uninterpreted`.

### DR-889. Extrude selection members in sketch text

**Question.** Which glyph region of a sketch text does each Extrude selection member name?

**Known.** `f3d.md` "An Extrude selection resolves to neutral sketch-loop indices" defines the member resolution through Sketch points, curves, and history states. Each member of one selection group names a distinct profile region of the selected Sketch. The local identity of a member that picks a glyph region matches no Sketch point or curve identity, a class-version-2 `txt_tag` record stores a glyph outline that carries no Sketch point or curve identity, and the `textex_tag` record stores none. A group can hold more members than the regions that the Sketch curves bound.

**Need.** Saves that pick a subset of the glyphs of one text, and saves that pick a glyph counter, with the local identities of each member.

**Note.** When the distinct members of the one selection group of an Extrude match no Sketch point, Sketch curve, or history binding and outnumber the atomic regions of the line, arc, and circle curves of a Sketch with non-construction text, the decoder takes the excess members as glyph picks. When the member count equals the count of non-whitespace characters of the Sketch text, the profile names the text entities and the decoder reports `feature.profile-text-glyphs-assumed`. Otherwise a Sketch with one profile loop selects that loop, any other Sketch keeps the group as a native selection within the Sketch, and the decoder reports `feature.profile-text-glyphs-native`. A Sketch with text and exactly one profile loop resolves to that loop when the distinct members are at most its atomic regions.

### DR-920. Scene node of a tessellated mesh body

**Question.** Which Scene node displays the mesh body that a `MeshTessellate` produces?

**Known.** The Scene slot of the body names a Scene state of its own (`f3d.md` §3.1), and the body joins its mesh without a Scene node. A design with a `MeshTessellate` has as many Scene nodes of type `702B9CD2-537C-429E-8CC4-22BEEEB98C37` as source bodies.

**Need.** A stored reference between a Scene node and a produced body, or a design in which one produced body is hidden and the others are shown.

### DR-1074. Visible bodies named by Remove Body scopes

**Question.** Why does a solved body that a `RemoveBody` scope names stay visible in the BREP blob of the design?

**Known.** A `RemoveBody` scope stores no history state. The second reference run of the reference tail of its body group names body browser nodes, and the body-map pair of each node entity suffix has a solved body. In one design with 41 such nodes, 24 solved bodies have a body-visibility record that hides them and 17 have no visibility record. The records do not settle which body a node names when the transition into the state of its creating scope inserts several bodies and its body-map pair is history-only, nor which body a node with a solved pair names when the transition inserts one body of another number that does not survive in the preceding or creating state.

**Need.** A saved design in which a `RemoveBody` removes a body that no later feature restores, with the final BREP and its body-visibility records, and a design in which the removed body is absent from the final BREP.

**Note.** The decoder binds the node of a history-only pair of a `RemoveBody` scope with no history state when the transition into the state of its creating scope inserts exactly one body, and reports `feature.body-tail-slot-assumed`. Every node that binds no body keeps a native pick and reports `feature.body-tail-unbound`.

### DR-1084. Numbered stock-box origin selectors

**Question.** Which stock-box point does each numbered `wcs_origin_boxPoint` selector identify?

**Known.** A setup object has `strategy="setup"` and a `Parameters` collection. Its `wcs_origin_mode` parameter stores `stockPoint`; its `wcs_origin_boxPoint` parameter stores a numbered selector. `job_stockMode` selects the stock rule, and `job_stockOffsetSides`, `job_stockOffsetTop`, and `job_stockOffsetBottom` store relative box offsets. The stock rule and model bounds determine the box extents.

**Need.** Save a box-shaped model with a relative stock box. Select each stock-box point as the WCS origin in successive saves. Compare `wcs_origin_boxPoint`, stock parameters, and resolved setup frames.

### DR-1189. Manifest reference to a changed member version

**Question.** Which archive member does a manifest reference name when the member's design object states the reference's lineage URN and a different version URN?

**Known.** `f3d.md` §1.5 resolves a reference without `RedirectionsStream.dat` only to the one member that states both the reference's `LineageUrn` and its `URL`. A reference whose pair has no such member, or has more than one, keeps its target path.

**Need.** A bundle whose referencing member stores an earlier version URN than the version URN that the design object of the referenced member states, with the `RedirectionsStream.dat` of a Fusion-written archive of the same designs for comparison.

**Conflict.** None.

### DR-1094. Default names in the language of the session

**Question.** Which words does the timeline show in the default name of a construction feature, a joint origin, a coordinate system, a joint, a rigid group, a motion link, a constraint set, and an inserted or pasted occurrence in a session of another language than English, and where does a motion link store a name that the user gives it?

**Known.** `f3d.md` "**Names of timeline items.**" gives the stored ordinals and the English words. The scope of a construction feature stores its kind spelling, which is `WorkAxis`, `WorkPoint`, or a spelling in the authoring language such as `Plan de construction` or `Axe de construction`. A French application session shows `Plan1`, `Axe1`, and `Point1` for scopes of ordinal 1 with the spellings `Plan de construction`, `Axe de construction`, and `WorkPoint`, and `Axe1` for a scope of ordinal 1 that stores `WorkAxis`. Joint kind codes `3`, `5`, `9`, and `10` have no known word.

**Need.** Open one design with each of these items under its default name in an English and in a French session, and read the timeline names in both. Rename one motion link, save, and compare its relation record with the save before the change.

**Conflict.** None.

**Note.** The decoder composes the name with the English word. A joint whose kind code has no known word, and any of these items whose record does not follow its grammar, takes the kind spelling directly followed by the feature ordinal. Every composed name of these items charges `feature.construction-name-composed`.

### DR-1194. Straight edge parameter retention after vertex changes

**Question.** Which writer operation retains a straight edge's stored parameters when an endpoint vertex moves along its carrier?

**Known.** A straight edge stores ordered start and end vertex references, one explicit double parameter for each end, a curve reference, and a sense Boolean. A vertex stores a point reference. The straight carrier stores a base position and an unnormalized direction. The vertex projection bounds the neutral edge when its stored parameter disagrees and its point lies on the line within the tolerance in force.

**Need.** Create a line-bounded body, split it, and move a split vertex along the same line. Save before and after each operation. Compare the edge parameters, vertex point references, point positions, and carrier directions across the state revisions.
### DR-1196. Hole and Thread suppression flags that disagree

**Question.** Which suppression state is live when a two-member reciprocal Hole tail and its Thread member disagree, and which form is a `01 00 00` Thread companion flag run that the reciprocal Hole tails do not resolve?

**Known.** `f3d.md` §3.1 "A Hole scope can have a reciprocal tail" gives the two-member tail. Its first suppression flag is the Hole state and its second suppression flag is the Thread state. The 88-byte Thread companion tail stores its own suppression flag. The two Thread flags store the same value when both records are consistent. The flag run `01 00 00` of a Thread companion tail is either the first form, a suppressed Thread with its flag at tail offset 62, or the marked form, an active Thread with its flag at tail offset 63. The companion tail names a Hole record. When one or more reciprocal Hole tails name the Thread as their Thread member and each of them is a marked reciprocal tail of that Hole and stores second suppression flag `0`, the Hole tails state a live Thread, which agrees with the marked form. Two disagreements have no settled reading: a first flag `1` with a second flag `0`, which states a suppressed Hole with a live Thread on it, and a second Hole flag that differs from the suppression state of the Thread scope it names.

**Need.** Save a Hole with a Thread, then suppress only the Hole, then suppress only the Thread, and compare both flags of the Hole tail and the Thread companion flag in each save. Open a design whose Thread companion tail stores `01 00 00` under a marked reciprocal Hole tail, and one under an unmarked reciprocal Hole tail, suppress the Thread in the timeline, save, and compare the flag run of both saves.

**Conflict.** None.

**Note.** The decoder reads the Hole as suppressed for first flag `1` with second flag `0` and charges `feature.hole-suppression-conflict`. It reads a Thread scope that stores its own suppression state by that state and charges `feature.thread-suppression-conflict` when the Hole tail stores a different Thread flag. A Thread scope with no stored state takes the second Hole flag. A second flag whose Thread member names no decoded Thread scope is charged `feature.thread-suppression-unbound`. A Thread companion tail that stores `01 00 00` under the marked Hole tails of the Known form is read in the marked form, as an active Thread, and charged `feature.thread-flag-marked-form-assumed`. Other `01 00 00` tails are read in the first form, as a suppressed Thread, and charged `feature.thread-flag-form-assumed`.

### DR-1100. Role of the instance name of a local occurrence frame

**Question.** Is the nonempty instance name of a local component-occurrence frame the name that the browser shows for the occurrence?

**Known.** `f3d.md` §3.1 "A local component occurrence uses the one-element path grammar" gives the instance name that follows the flag or the matrix. A nonempty name is the name of the occurrence's component definition, a colon, and a short reference designator, for example `Resistor_0603:R4` or `Regulator:U$2` for a definition named `Resistor_0603`. An occurrence with a leading-flag frame, which stores no instance name, has the browser name of its definition name, a colon, and its occurrence ordinal. A rename of such a component changes the name in its component definition record and no field of its leading-flag frames, and the browser name of each occurrence follows the new definition name.

**Need.** Insert an electronics board as a mechanical model, save the design, and record the browser name of each placed part whose frame stores a nonempty instance name. Then change the reference designator of one part on the board, save again, and compare the instance names and browser names of the two saves.

**Conflict.** None.

**Note.** The decoder gives the name to the occurrence and charges `assembly.local-occurrence-instance-name-assumed`.

### DR-1170. ExternalDerived result and source pairing

**Question.** Which source element does each result entity of an `ExternalDerived` record derive from, and what do the result flags and the bytes between the result run and the source asset GUID encode?

**Known.** The result run lists bodies, a sketch, a root component and an occurrence placement in the deriving document. The source elements list source bodies, sketches, a root component and occurrence placements of the source document with the source record index and a document key. The flag is one for body and root-component results and zero for sketch and occurrence results. The gap before the asset GUID is one byte for a single result and five bytes for six results.

**Need.** Saves with two derived bodies selected in reverse order, and with the derived bodies of one source document split over two derives, each with the source bodies reordered.

**Conflict.** None.

**Note.** The F3Z reader follows the derive to the source member. In a single document the reader follows it to the document of the derived reference with the same Design asset GUID; where several documents have this GUID, the derive keeps no source. The link names the source bodies and sketches of the record. It does not pair them with results.

### DR-1181. Derive update state

**Question.** Where does a deriving document that was saved before its source changed record that it is out of date?

**Known.** An archive packs the source member at the version the deriving document derived from, and its design description and Redirections table state that version for both members. The derived reference in the `Manifest.dat` of a single document can name a later version of the source than the version that the stored result bodies come from. The record bytes of a derive saved before and after an update differ only in record indices, name digits and document keys.

**Need.** A save of a deriving document made while its source has a newer version, exported in an archive that packs the newer source version.

**Conflict.** None.

**Note.** The reader reports no link state for a derive. For a single document it gives the external source document the version that the derived reference names, and charges `feature.derive-source-version-assumed`.

### DR-1252. Body-map pair of a pasted copy

**Question.** Which pasted copies of a `CopyPasteBodies` operation have a pair in the Design body map, and does a copy that a later feature consumes keep one?

**Known.** `f3d.md` §3.1 "`CopyPasteBodies` uses the same scope framing" gives the relation record and its ordered source/copy body-entity-suffix pairs. A copied suffix names a `BodiesRoot` member or a body binding of the stream that has a solved body or a history-only pair. A copied suffix can be a `BodiesRoot` member with no pair in any body map of the design.

**Need.** Copy and paste one body, save, then consume the pasted copy with a `Combine` and save again. Compare the `BodiesRoot` members and the body-map pairs of the copied suffix in the two saves.

**Conflict.** None.

**Note.** The decoder joins a copied suffix that the active Design body map pairs to its neutral body, and a copied suffix with no pair to no neutral body.

### DR-1252A. Source body of a paste whose body-map pair changes after the paste

**Question.** Does the body-map pair of a paste's source suffix name the body that the suffix had in the state before the paste, when a later feature changes the bodies of the design?

**Known.** `f3d.md` §3.1 "A source suffix of a body paste names the source body" gives the join through the body map, which stores the pairs of the saved design. A body keeps its ASM entity in the states that hold it.

**Need.** A design with two bodies in which one body is copied and pasted, saved before and after a later `Combine` joins the source with the other body, once with the source as the target and once as a tool. Compare the pairs of the source suffix in the saves.

**Conflict.** None.

**Note.** The decoder reads the body of the pair in every stored input state and reports `feature.body-design-link-assumed`. A source whose body another suffix of the Design stream also names keeps its native operand.

### DR-1266. Flag bytes of a timeline group

**Question.** What does the first flag byte after the member references of a timeline group record?

**Known.** `f3d.md` §3.1 "A timeline group has type GUID" gives the group record, the expanded flag, and the suppressed flag of version `2`. After the `N` member references, version `1` stores one flag byte and version `2` stores two, each `0` or `1`. The first flag byte is `0` in an expanded, a collapsed, and a suppressed version-`2` group.

**Need.** A save of version `1` and one of version `2` whose group stores `1` at the first flag byte, with the state of the group in the application.

**Conflict.** None.

**Note.** The decoder reads no flag byte of a timeline group.

### DR-1279. Support face of each offset of a two-offset Fillet set without a reversal byte

**Question.** Does a two-offset Fillet set without a tangency weight exchange the support faces of its two offsets, and which field states it?

**Known.** `f3d.md` §3.1 "A two-offset set gives one offset to each support face" gives the side rule and the reversal byte of the current set form. The 97-byte asymmetric form names an `EdgeOffset1` owner and an `EdgeOffset2` owner and stores no reversal byte. It stores u32 `1` at offset 27, u32 `2` at offset 84, and u32 `3` at offset 93.

**Need.** A pair of saves in the 97-byte form that differ only in the reversal control, with the setback on each support face.

**Conflict.** None.

**Note.** The decoder reads such a set, and a set that only the order of its parameter owners gives, as unreversed. It reports `feature.fillet-offset-side-assumed`.

### DR-3813. Face recipes of a `Loft` section whose Design references name no tag

**Question.** How does a `Loft` section that selects a face by a counted bounded-face recipe bind that face when none of the Design references of the recipe occurs in the persistent-subentity tags of the preceding topology?

**Known.** `f3d.md` §3.1 gives the counted bounded-face recipe and its binding to one complete face boundary. A `Loft` section face operand can carry a recipe whose prefix references all hold positive Design references that no persistent-subentity tag of the preceding topology holds. The persistent tokens of those references occur on several live faces of that topology, so each reference selects several faces without its Design reference. Reading the tokens without the Design reference and binding the counted nodes then gives several complete face boundaries, not one. The preceding state chain of the scope changes no face, so the transition cannot select among them. A recipe can also carry prefix tokens that no live face tag holds, and a recipe can state zero prefix references with four nodes. A recipe whose program is not counted stores no nodes.

**Need.** Loft between two faces of an existing body and save. Edit the earlier feature that created those faces so its Design reference changes, add a feature that moves one of the faces, and save again. Compare the recipe references of the section operand with the persistent-subentity tags of the preceding state in both saves.

**Conflict.** None.

**Note.** The decoder binds a `Loft` section face when its recipe binds one complete boundary under the ordinary reading. Other section faces stay native.

### DR-1284. Paired flag byte of a typed-reference dimension frame

**Question.** What does the byte after the f32 `1.0` of the paired part of a typed-reference dimension frame record?

**Known.** `f3d.md` §3.1 "A dimension frame of the container generation that writes typed references" gives the frame. Segments whose `MetaStream` serializer magic is from `134220853` to `134223247` store such frames, and the B-rep blobs of their documents carry ASM builds 222 to 224. The paired part stores the paired indexed header, eight zero bytes, a typed sketch container reference, twelve zero bytes, the f32 `1.0`, the flag byte, a zero byte, and the same typed sketch container reference. The flag byte is `0` or `1`. The eleven-byte form stores two zero bytes at that position. The owner reference of each such frame names the next parameter owner after its paired part, and the frame occurs in the owned payload of the companion of the previous dimension; the decoder keeps that companion a dimension payload. Frames of both values store linear, angular, diameter, and radial measurements, and their operands, owners, and paired references have the same form. The decoder reads frames of both values and keeps the byte in the frame record. It reads a frame whose flag byte is `1` as a frame whose flag byte is `0`, and charges one `f3d/dimension.paired-flag-assumed` loss for each such frame, with the frame identity, for at most 16 frames, and one loss that counts the remaining frames. A frame with another value keeps the native dimension. The decoder reads such frames only in the owned payloads of the companions of dimension parameters, and admits a frame by its references, its two or three operands, its return members, its frame type, and its fixed values. The paired part ends in the owned payload of the companion that holds the frame. The source kind of the governed parameter is the kind of the frame type, a hyphen, and decimal digits. As in the eleven-byte form, a frame whose property block has the count `0` is read only with three operands; a frame of two operands with that block keeps the native dimension. It does not check the serializer magic, the ascending record-index order of the measured operands, the measurement, the text frame, the kind block, the member count and member geometry of each frame type, that the owner is the next parameter owner, or that the companion that holds the frame is the companion of the previous dimension. The sketch relation code states a relation only where the stored members measure the parameter value. DR-1285 gives how the dimension projection uses the frame.

**Need.** A document saved by a Fusion build that writes typed references, with one sketch dimension: save it, change the display of that dimension (driven, text position, then visibility), and save after each change. Compare the paired flag byte of the dimension frame in each save.

**Conflict.** None.

### DR-1285. Members of a typed-reference dimension frame against the companion reading

**Question.** Where a typed-reference dimension frame states a relation other than the relation that the companion reading gives its parameter, which members does the dimension measure?

**Known.** The typed frame stores its measured members and its return members by typed reference (DR-1284). The companion reading resolves the parameter from the owned payload of its companion and from the solved geometry. Both readings check that the members measure the parameter value. The dimension projection first runs as in a document whose typed frames are not read. A typed frame then adds its relation only for a parameter that has no relation there other than native constraints and repeated measures, and its relation replaces those constraints. A repeated measure is a planar repeated length, parallel-line-set distance, or repeated distance. The companion reading or the construction recipes find its members by a search of the solved geometry for the parameter value, and the members of the typed frame can be outside that list. An offset that a typed frame with one named curve gives after a search for the second curve does not replace a repeated measure by itself. Where another typed frame of the parameter gives a different relation, the repeated measure stays; where another typed frame gives the same offset and names both of its curves, the offset replaces it. A relation in another sketch than the repeated measure, and a relation of a frame that names a member of a sketch other than its container, do not replace it by themselves. A typed relation replaces no repeated measure of a sketch that also gives a spatial sketch, because the decoder states no planar dimension of such a sketch. A repeated radius and a repeated diameter are not repeated measures here, and they stay on the companion reading. The neutral form states each of them as a dimension of its first member with the parameter and an equal relation of all members, so a replacement would remove relations that the parameter controls. A repeated measure has no neutral form with a parameter, so a replacement removes no such relation. The decoder charges one `f3d/dimension.frame-relation-assumed` loss for each typed frame whose relation replaces a repeated measure, with the frame identity and the identity and member count of each replaced constraint, for at most 16 frames, and one loss that counts the remaining frames. A typed frame adds no relation when its members give no relation, when its sketch, parameter, or definition does not resolve, when its parameter already has another relation, when another typed frame gives a different relation of the same parameter, or when its parameter has a repeated measure that no typed frame can replace by itself. Such a frame leaves the companion and recipe resolution of its dimension as in a document whose typed frames are not read. In the projection that reads every frame and in the `f3d/dimension.unprojected` count, a typed frame counts as the governor of the companion that it names and not as containment of the companion that holds it. In the `f3d/dimension.companion-untyped` count, a typed frame counts as governor only when the decoder states its relation. Where typed frames count as containment, a holder whose governing frame the reader does not admit becomes a container and loses the companion relation of its own parameter, which the decoder states when it reads no typed frame. It still gives its parameter the stored driven style and measured value, and a kept relation of that parameter with no driving state takes that driven style. A typed frame binds no member to a sketch container. Where the relation of a typed frame differs from the kept relation of its parameter, the decoder keeps the relation of the companion reading and charges one `f3d/dimension.companion-relation-assumed` loss for each such frame, with the frame identity, for at most 16 frames, and one loss that counts the remaining frames. In such documents the companion reading can give two diameter parameters the same circle, and it can give an equal relation of one parameter over several curves with no stored equal relation; the typed frames of the same parameters name a different circle for each parameter. No document with known design intent shows which reading is correct. For a parameter whose only relations are repeated measures and native constraints, the decoder takes the relation of the typed frame under the conditions above. For a repeated measure that these conditions do not release, and for each other relation that is not a native constraint, it keeps the reading that it applies to documents whose typed frames it does not read.

**Need.** A document of the serializer generation that writes typed references (DR-1284), with known design intent: three circles of one diameter, each with its own diameter dimension; one circle with a diameter dimension and two circles Equal to it; two lines of equal length with a length dimension on one of them and no Equal relation; and horizontal, vertical, and aligned dimensions between corner pairs of equal length. A reader that admits every typed-reference frame of a chain, or such a document, also settles whether a holder with no read governing frame is only a container.

**Conflict.** None.

### DR-4346. Owner of the placement parameters of a joint operand

**Question.** Does Fusion give the `OffsetX`, `OffsetY`, `OffsetZ`, and `AngleZ` parameters of a `JointOrigin` scope with no timeline position to the joint that uses it when the creation times do not show that one operation created both, and to which operand of the joint does each group belong?

**Known.** `f3d.md` §3.1 "A `JointOrigin` scope with no timeline position can be an operand of a joint" gives the rule and the evidence of the creation times. An `Assemble` scope can list placement groups of the same four source kinds before or after its alignment parameters, and the `JointOrigin` scope that its operand frame names can list one more such group. The construction reference of the first or the second operand frame of an `Assemble` scope names the `JointOrigin` scope. A parameter with a zero value does not show whether the operand frame includes it.

**Need.** A document that stores such parameters, with a nonzero offset and a nonzero rotation on one operand of a joint, and the Fusion parameter list of that document with the creating feature of each parameter.

**Conflict.** None.

**Note.** The decoder gives the parameters to the joint, without a position, and charges one `parameter.joint-origin-owner-assumed` loss that names those without that evidence. A joint scope with no decoded operand frame and no datum envelope can name the same `JointOrigin` scope; the decoder does not compare it. When another joint scope also names a `JointOrigin` scope with no timeline position, or another parameter of the stream has the name, the design omits the parameter. The source setting `f3d:role` keeps the source kind of each parameter. The neutral joint does not state the operand to which a group belongs.

### DR-4352. Two-clause edge recipes outside one shared edge of one shared face

**Question.** Which edge does a `SurfacePatch` or `SurfaceExtend` operand with the two-clause recipe tail select when its clauses share no edge ordinal or several face ordinals, when the shared edge does not bound the shared face, or when the shared face name has several faces? Do the clause ordinals count prefix operands or Design references, where an operand has several Design references? When the words of the tail also match the standard two-side grammar and the two rules select different edges, which edge is the selected one? Which edge does the operand select when the recipe prologue does not name exactly the shared edge and the one shared face? When a scope has no history state and the stream has several histories, which history does the operand of the tail name?

**Known.** `f3d.md` §3.1 "An edge operand of a `SurfacePatch` or `SurfaceExtend` scope can use an alternate recipe tail" gives the tail and the rule for one shared edge and one shared face. The two grammars read the same ordinals differently: the clause ordinals are zero-based, and the first-side values are one-based. The counted-name standard prefix of §3.1 gives all names and Design references of one operand one recipe-program ordinal. The fields of a face-recipe node in the standard program (`f3d.md` §3.1 "The fields of an edge-recipe program after the sentinel") count prefix operands; no file shows that the clause ordinals of this tail count in the same way.

**Need.** A `SurfaceExtend` and a `SurfacePatch` that each select one edge of a face with two or more faces around an end vertex of the edge, saved with the picked edge known; the same pick after an edit that splits the supporting face; the same pick after an edit that gives one name a second Design reference; an operand whose clauses share no edge ordinal, with the picked edge known; an operand whose words match both grammars where the two rules select different edges, with the picked edge known; an operand whose prologue does not name exactly the shared edge and the one shared face, with the picked edge known; and a `SurfaceExtend` scope without a history state in a design with two histories, with the picked edge known.

**Conflict.** The rule for the historical edge of one operand counts Design references. The rule for a member of a `SurfacePatch` boundary path counts prefix operands. They read one ordinal as two different references when an earlier operand of the prefix has several Design references.

**Note.** The two counts of a `SurfacePatch` stay as they are, and a `SurfacePatch` takes the edge of the tail without a test of the prologue. A `SurfaceExtend` operand takes no edge from the tail when the prefix has another form than the standard one, when an operand of the prefix has several names or Design references, when the shared face reference has several faces, or when the prologue does not name exactly the shared edge and the one shared face, and it keeps the edge of the standard rules when these rules select one. Its edge then has the losses of the standard rules. An edge that the operand takes from the tail charges `history.edge-selection-two-clause-tail-assumed`. In a scope without a preceding history state and with several terminal histories, the decoder assumes the one history in which the tail selects an edge, and the loss names this assumption. In a scope without a preceding history state, a `SurfaceExtend` operand also takes no edge from the tail when the tail selects an edge in several terminal states, when the standard rules take the terminal candidates from another state, when they select another edge in the state of the tail, or when the terminal states of two histories have the number of the state.

### DR-4360. Component Insert frames outside the generation map

**Question.** Does the scope tail of a `Component Insert` frame change the relation, the carrier or the placement of the insert, and which other frames outside the generation map does a document store?

**Known.** `f3d.md` §3.1 gives the `Component Insert` generation map, the prologues of its frames and the scope tail of each frame. Plain-reference frames also occur whose prologue is the prologue of a frame of the map and whose scope tail has another length that the parameter-scope framing allows; the 78-byte tail is the tail of no frame of the map. The decoder reads four of them as the frame of the map with the same prologue: the 403-byte marked-shifted matrix frame (87-byte tail) as the 393-byte frame, the 394-byte marked-shifted matrix frame (78-byte tail) as the 404-byte frame, the 384-byte ten-zero matrix frame (76-byte tail) as the 395-byte frame, and the 266-byte marked-shifted identity frame (78-byte tail) as the 276-byte frame. Their sole reference names a relation of the length of the frame they are read as: 57 bytes for the 76-, 77- and 87-byte tails, 58 bytes for the 78- and 88-byte tails. The relation names the scope by its last reference, and its first reference names a carrier of type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA`. In the 76-byte tail, the reference at tail offset 19 is followed by the preceding history-state identity at tail offset 30; the 77- and 78-byte tails store a zero byte at offset 30 and the identity at offset 31; the 87- and 88-byte tails store a second marked reference at offset 30. The readings take no field of the scope tail. Other forms occur and stay unread: the 388-byte marked matrix frame (76-byte tail), the 389-byte fourteen-zero matrix frame (77-byte tail), the 260- and 271-byte marked identity frames (76- and 87-byte tails) and the 265-byte marked-shifted identity frame (77-byte tail). Other combinations of a prologue of the map with an allowed tail length are possible, for example the ten-zero 258-, 268-, 386- and 396-byte, the marked 262- and 390-byte, the fourteen-zero 388-, 390-, 260- and 262-byte, and the marked-shifted 392- and 264-byte frames; no stored instance of these is known, and this list is not complete.

**Need.** For each of the four plain forms that the decoder reads, a document that inserts one external component at a translated position, saved before and after the item that the scope tail names changes (the second marked reference of the 87-byte tail, the preceding history state of the 76- and 78-byte tails), to show that the relation, the carrier role, the carrier matrix and the occurrence pose do not depend on the tail. For each unread form, a document that stores it, with the inserted component and its pose known, to show the frame of the map whose relation and carrier the form names.

**Conflict.** None.

### DR-4360A. Prologue variants of the typed Component Insert frame

**Question.** Do the marked head and the identity placement of a typed `Component Insert` prologue keep the fields of the 584-byte typed frame?

**Known.** `f3d.md` §3.1 gives the 584-byte typed frame: ten zero bytes, the occurrence identity at offset 21, a typed relation reference at offset 33, `01 00` at offset 84, the transform at offset 86 and the null GUID at offset 214, followed by the 196-byte typed tail. Typed frames with the same tail also occur with nine zero bytes and `01 00 00 00 00` before the identity, with `01 01` and the null GUID in place of `01 00` and the transform, and with both. A typed frame with `01 01` whose carrier stores flag `0` and a matrix has no construction in this reading. In the plain-reference frames of the map, the same head moves each later field four bytes later, and `01 01` stands in place of the matrix with no transform. In these typed frames, the relation reference names a 177-byte typed relation whose first reference names a carrier of type `CE2913AA-CFE0-4F04-9102-24424ED3BCFA` and whose third reference names the scope with the `Component Insert` type GUID. The decoder reads such a frame as the 584-byte typed frame with these field positions and charges `feature.component-insert-frame-form-assumed`.

**Need.** A document of the serializer generation that writes typed references, with one external component inserted at the origin and one inserted at a translated position, saved once with each insert as the first feature of its component and once after a later feature. Compare the head, the placement bytes, the relation and the carrier of each insert.

**Conflict.** None.

### DR-4065Q. T-spline symmetry with several isolated pairs

**Question.** How does a T-spline cage state several isolated face pairs, and what does `105isolate` hold in a radial symmetry block (`105sym 1`)?

**Known.** `f3d.md` §1.1.1 "A `105sym 0` record starts one cage-symmetry block" gives the record of one isolated face pair in a correspondence block. A cage whose symmetry is cleared has no `105` record.

**Need.** A Form save of a T-spline body with a mirror symmetry and Isolate Symmetry on two face pairs, and one with a circular symmetry and Isolate Symmetry on one face, each compared with the save before the change.

**Note.** The decoder retains `105isolate` as an untyped record and reports `tspline.record-untyped`.

### DR-4625. Frame and selection of a component-mirror plane

**Question.** Which component holds the axes of the plane frame of a component-mirror item whose seed is not directly in the root component, along which own axis is the definition of the copy reversed for each direction of the plane, and what does the placement path name when the user selects a planar face?

**Known.** `f3d.md` §3.1 "**Component mirror.**" gives the item, the plane frame and the placements of the seed and the copy. When the root contains the seed, the frame is in the axes of the root. For a plane normal to the x axis and a seed without a rotation, the definition of the copy is reversed along its own z axis. The placement path names an origin plane or a `WorkPlane` by its tracked entity identity.

**Need.** Component mirrors inside a subcomponent that is rotated about its origin; mirrors of a rotated component; mirrors across the XY and the XZ plane; and a mirror across a planar face.

**Conflict.** None.

**Note.** The decoder reads the frame in the component that contains the seed. It reports `feature.mirror-plane-frame-assumed` where the axes of the seed and the copy do not confirm the plane. A plane whose identity does not resolve keeps a native pick with the point and the normal of the frame.

### DR-4369. Source of a projection whose recipe names no single model entity

**Question.** Which stored field states the picked face or edge of a projected sketch curve when the selection recipe names several entities or none in the model state before the sketch?

**Known.** `f3d.md` §3.1 "**Sketch derivation record.**" gives the derivation record, its result map, and its source selection. A recipe member of the selection (type `5662F619-2281-4AD9-93DC-1FCFDA1062E7`) names its entity by references to faces and edges and by a program over them. The references and the program can leave more than one face or edge, and a reference can name no live face. The result map then still names the solved curves of the projection. No stored field that states the picked entity is known.

The decoder assumes that the source is the one face or edge that the recipe admits and that agrees with the solved curves. It uses this reading under these conditions:

- The projection flag is `1` and the kind is `1` or `3`. Each result is a point, a line, an arc, or a circle of the sketch that owns the derivation, and at least one result is a curve. An entry of the result map that names no result takes no part.
- The recipe names no single entity in any history. An entity that a recipe names comes first, and entities that it names in several histories stay candidates.
- One derivation uses the selection. The selection has no auxiliary locator, or each locator names one occurrence, and each occurrence is in place without a transform and owns the model state that is compared.
- One history gives one entity, and no other history gives an entity or leaves the comparison open. A history whose state before the sketch is not read leaves it open, and so does a recipe whose search stops at its work limit.

The comparison projects the start, the end, and the middle of the parameter range of a model edge onto the sketch plane, with the unit tangent at that middle. Points agree within `1e-3` mm, and directions agree within a sine of `1e-3`. An edge agrees with a line when the ends agree in either direction, the middle is on the line, and the tangent projects along the line. It agrees with an arc when the ends and the middles agree, and with a circle when its ends are one point and its start and its middle are two points on the circle. For an arc or a circle, the tangent is also in the sketch plane and normal to the radius.

- An edge recipe with one result curve gives the edge that agrees with it. The edge is in the boundaries of two named live faces, in a face of each reference that names live faces, and among the edges of each reference that names live edges. Two or more references must name live faces.
- A face recipe with two or more result curves gives the named live face whose boundary agrees with them. Each boundary edge agrees with a result curve or projects to a point, and each result curve agrees with an edge.

The comparison is open when a second edge that the recipe admits, or a second live face, named or not, can also give the result curves. It is also open when the points agree and a direction does not, when the boundary of a compared face is not read, and when a compared edge has no position. An open comparison gives no source. The decoder marks the assumed source as inferred and reports `design.sketch-derivation-source-assumed`.

A locator can name a path of several occurrences, for a component inside a component. The decoder does not compare the solved curves there and assumes no source.

**Need.** Controlled saves with a known picked entity: a projection of one of two parallel faces with the same outline, and of one of two edges with the same projection, each before and after an edit of the source body that splits the picked face. The comparison must show whether a field of the member, of the recipe, or of the entity-tracking record of the result separates the two picks. A candidate rule for a path of several occurrences remains open. It needs a projection of a known face of a component inside a component, with each occurrence in place, and then with the outer occurrence moved.

**Note.** The projection does not separate two edges that a recipe admits, or two live faces, that have the same projection. Those stay native and report `design.sketch-derivation-source-native`. The decoder does not use this reading when it merges the documents of an archive. The source stays native there too.
