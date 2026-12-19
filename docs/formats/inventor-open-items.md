# Autodesk Inventor IPT/IAM/IDW: Open Items

This document lists unknown Inventor byte semantics. [inventor.md](inventor.md) contains the settled format model.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

Each item has an identifier. Use the identifier in commit messages and in code comments.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 1. RSe selection and metadata

### RS-01. Multiple coherent databases

**Question.** Which typed field selects one database when several `V<n>/RSeDb` streams have schema 31 but differ in identity or save state?

**Known.** The storage-band number and database schema are independent. The decoder parses all database candidates and requires one coherent registry grammar.

**Need.** We must select one database without using path order or a save-version string.

**Note.** The name `coherent_schema` resolves to nothing in the crate. `RseInventory::build` parses every V-band `RSeDb` with the schema-31 grammar, leaving each parsed, unframed, or unreadable, and `DialectRecovery::classify` admits the document only when every declared schema is 31 and every body framed. Which parsed database supplies identity and save state when several differ remains unselected.

### RS-02. Metadata sections 5 and 6

**Question.** What item grammar and discriminator semantics apply to metadata sections 5 and 6?

**Known.** Each section has a backward-span header, an opaque discriminator, and a bounded payload. The chain joins the section 4 footer. The discriminator has no established count semantics. Exact payload bytes remain available in the native section record.

**Need.** Save a document before and after one metadata reference changes. Compare the section discriminators and payloads with the section 4 type table and the block table. Establish item boundaries and reference domains for each section.

### RS-03. Section 7 long item form

**Question.** What roles do the three identifiers and five scalar values of a long section-7 entry have, and how does section 8 select its segment and revision?

**Known.** The segment-major-10 long form starts each entry with three 16-byte identifiers, then stores a counted UTF-16LE path, two u32 state values, a counted UTF-16LE name, and three u32 values. The section discriminator counts entries. The entries exhaust the section payload. Section 8 retains its 20-byte revision entries. The long entry retains all three identifiers; a choice of two identifiers as the short segment-pair form requires a join rule.

**Need.** Save a part and an assembly, change the document path without changing geometry, then change one referenced revision without changing its path. Change reference inclusion and resolution state separately, and repeat the saves across supported database schemas. Compare the three identifiers, scalar values, section-8 indices, and referenced segment identities.

### RS-04. Revision and record-trailer variants

**Question.** Which revision-table versions, extended record-trailer property types, and trailer list forms govern RSe database variants outside the supported branch?

**Known.** The current envelope parses revision-table version 3 and the implemented trailer property and reference-list forms. Unsupported revision versions and trailer property types are refused after their owning record boundary is established.

**Need.** Each revision and trailer variant requires an exact field grammar, range rule, and native retention policy before semantic decode.

**Note.** `parse_revisions` treats every nonzero `kind == u16::MAX` payload selector as the short form and zero as the long form. It does not establish whether other selector values are valid or whether the selector has this polarity.

### RS-05. Registry object and node-count ownership

**Question.** Which registry object owns the count of node records that follow an entry, and what consistency rule applies when an entry contains more than one object?

**Known.** Each registry object stores a `node_count`. The current grammar uses the last object's value minus one as the entry's following node-record count. It does not require the object values to agree or identify the count-owning object.

**Need.** The count owner, bias, and multi-object consistency rule must be exact before the value can frame the following node records.

### RS-06. Database schemas 27 and 28

**Question.** Which registry location, node width, key-list form, and metadata header form do database schemas 27 and 28 use?

**Known.** Schema 26 stores the registry in the `RSeDb` band extension, uses 4-value node records and name key lists, and pairs with metadata version 5. Schema 29 stores the registry in `RSeStorage/RSeSegInfo`, uses 4-value node records and name key lists, keeps its segment streams as direct children of `RSeStorage`, ends its `RSeDb` stream after the note, and pairs with metadata version 6, whose header stores a u32 value before each timestamp string and whose body frames under the version-8 table grammar. Schema 30 stores the registry in `RSeStorage/RSeSegInfo`, uses 6-value node records and name key lists, and pairs with metadata version 7. Schema 31 uses identifier key lists and metadata version 8. The decoder reads every schema other than 26, 29, 30, and 31 with the schema-31 rules: the registry in `RSeStorage/RSeSegInfo`, segment streams as direct children of `RSeStorage`, 6-value node records, and identifier key lists.

**Need.** A document of schema 27 or 28 requires direct framing evidence before the band rules apply to it.

### RS-07. Record selectors without a paged type index

**Question.** Which type descriptor does a record selector select when its page is 0, when bits 16 through 31 are nonzero, or when its paged index is at or past the section 4 type count?

**Known.** A record selector stores a page in bits 8 through 15 and a low byte in bits 0 through 7. The paged index `(page - 1) * 256` plus the low byte selects a descriptor of the section 4 type table. The decoder reads the low byte as the type index of a selector with page 0, with nonzero bits 16 through 31, or with a paged index at or past the type count, with `rse.record-selector-assumed`.

**Need.** A segment whose stored selectors have page 0, nonzero high bits, or a paged index past its type table, with record payloads whose grammar identifies their type.

## 2. Kernel ownership

### KE-01. Multiple part carriers

**Question.** Which typed ownership and history references select the active model when a part contains more than one `PmBRep` segment or kernel-carrier record?

**Known.** The supported envelope has one `PmBRep` segment and one typed kernel-carrier record. Carrier signatures do not establish ownership.

**Need.** We must select active and historical carriers without appending all geometry.

### KE-02. ACIS save-format and carrier-footer bands

**Question.** Which ACIS save-format bands outside 217/218 and which segment-version carrier footers use a compatible SAB grammar and active-carrier semantic contract?

**Known.** ACIS 217 and 218 are the verified bands of the 32-bit header and SAB decoder. Other ACIS save-format bands take the same framing and record decode, with the untagged naming block of save format 21100 (KE-05), carry an `Admission::Unverified` kernel layer with a `source.dialect-unverified` charge, and retain the carrier bytes when they read no geometry. The carrier footer is 17 bytes through segment major version 22 and 18 bytes from version 23. Segment versions below 15 read with the 17-byte footer as nearest-footer recovery. A carrier without ASM or ACIS signature bytes, or with an unframed footer, is malformed.

**Need.** Each additional ACIS or footer band requires direct-carrier framing, geometry, validation, and wrapper-parity evidence before activation.

**Note.** The 217/218 ACIS band branch was added with a shared implementation and synthetic 217/218 fixtures. It leaves the grammar for other ACIS bands and the remaining carrier-footer variants open. The item stays open with the narrower scope above.

### KE-04. Carrier schemas 31 through 36

**Question.** Which header and footer layout do kernel-carrier records of carrier schemas 31 through 36 use?

**Known.** The carrier head is selected by the segment major version of the segment that holds the record. In segment major versions 10, 11, 12, and 13, the versions whose records store class-offset words, the carrier head is the 22-byte class-offset head of section 5: `header_state:u32`, `header_kind:u16`, a class-offset word at offset 6 that equals 6, `header_value:u32` at offset 10, a class-offset word at offset 14 that equals 14, and `schema:u32` at offset 18, after which the kernel bytes start at offset 22. The carrier schema is the u32 at offset 18: 17 in version 10, 20 in version 11, 24 in version 12, and 30 in version 13. The u32 at offset 10 is the header value, not the schema; it stores 29 in the B-rep segments of versions 11 and 12 and in the assembly B-rep segment of version 13, 93 in the part B-rep segment of version 13, and 87 in the design segments. Every one of these carriers ends with the 16-byte footer that states the kernel end. At other segment major versions the carrier head is the plain head of section 5: the schema is the u32 at offset 10 and the kernel bytes start at offset 14. Carrier schema 37 (segment major version 15) and schema 38 (version 18) use the plain head and the flagged 17-byte footer.

**Need.** A carrier of each intermediate schema 31 through 36 requires its exact header and footer layout before its geometry transfers.

### KE-05. Untagged naming block in save-format 21100 kernels

**Question.** What does the untagged naming block of a save-format 21100 `NamingMatching` attribute denote, and what do the integers that follow it in the record denote?

**Known.** `asm.md` §2.5 "An ACIS-branch stream of save format 21100" gives the 20-byte block and its position. The block is a zero `u32` and one fixed 16-byte class identifier. It occurs only in `NamingMatching` attribute records, after the integer `-1` that ends the name-integer list. In an `NMx_Matched_Entity-NamingMatching-attrib` record, three integers follow the block. In an `NMx_edge_blend_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib` record, two integers follow the block. Save formats 21400 and 21700 do not store the block, and their records of these classes store fewer integers after the `-1`.

**Need.** The naming joins of `inventor.md` §13 read the integers of these attribute records by position. A join at save format 21100 requires the meaning of the integers after the block.

### KE-06. Stored body descriptors of segment major versions 10 and 13

**Question.** Which fields does the 27-byte stored-body descriptor of segment major versions 10 and 13 hold, and which body of its carrier does each descriptor name?

**Known.** `inventor.md` §5.1 reads the kind of each stored body from the 23-byte kernel-entity link of the carrier's `PmBRep` segment, for segment major versions 15 through 23 and 25 through 31. A `PmBRep` segment of segment major version 10 or 13 is not read, so its parts state no body kind. `PmDc` records of those versions carry a class-offset word before a field of the record, and each word equals its own payload offset (section 5). The descriptor of those versions is 27 bytes long, four bytes longer than the 23-byte form.

**Need.** Each descriptor requires its field order, the body it names, and the kind it states, checked against the stored solid of the same part. The reader then states the kind of the stored bodies of those releases, and their solid bodies become the kind-0 set.

### KE-07. Tolerant-coedge extension fields of save formats 21300 and 21500

**Question.** Which extension fields follow the parameter interval of a `tcoedge` record in kernel streams of save formats 21300 and 21500?

**Known.** `asm.md` §5.2 settles the extension fields of save formats 21400 through 21900 except 21500: save formats 21400, 21600, and 21700 end the record after the parameters and one nullable reference, and save formats 21800 and 21900 store a nullable reference and a LONG selector whose fields end at the record boundary. The `coedge` records of save formats 21300 and 21400 carry no reserved integer, so a `tcoedge` record of those save formats places its parameters at chunks 10 and 11. The extension fields of save formats 21300 and 21500 are unverified; the decoder reads no extension fields at save format 21300 and one nullable reference at chunk 13 at save format 21500.

**Need.** A part of save format 21300 or 21500 whose stored solid holds a tolerant coedge. Its record bytes settle whether the record ends after the parameters, after one reference, or after a selector, and the decoder then reads those fields.

## 3. Product structure

### AS-01. Local prototypes and parent records

**Question.** Which record families define embedded local prototypes and parent-child placement inside one document?

**Known.** A `UFRxDoc` occurrence joins its external reference through its `reference_id`, checked against its first-section document identifier, and joins `AmDc` and `AmGraphics` through the exact occurrence identifier. Current-document external occurrences are root placements. A referenced assembly remains one unresolved external prototype because the codec does not load it. An occurrence is suppressed when a state record that its identity record selects carries flag bit `0x00000100` (section 9 of [inventor.md](inventor.md)). External-reference state bit `0x2000` is not a suppression state; it is set on the entries that follow family-member entries in most such lists, and no field of the document states its role.

A family-member entry of the external-reference table carries its family-table row and one u32, which the decoder reads (section 8 of [inventor.md](inventor.md)). Before that reading, such an entry misframed the whole list.

The schema-15 representation/model-state branch and its occurrence table are framed exactly. Unsupported property and export tags stop semantic transfer without inventing a record boundary.

**Need.** We must establish local component definitions and parent links from typed records before emitting non-root or local-prototype occurrences.

### AS-03. UFRx schema and occurrence-tag branches

**Question.** Which UFRxDoc schemas other than 9 and 11 through 15 and which occurrence property/export tags have stable field grammars and semantic roles?

**Known.** Schemas 9 and 11 through 15 and the supported occurrence/export tag sets are framed. Other schemas and tags are refused as unsupported semantic branches; their containing UFRx records remain bounded and are reported without inventing fields.

Pre-schema-15 level-of-detail records are framed, but their member semantics are not transferred: kind 1 members and the kind 2 subassembly level-of-detail selection are retained natively. Which members a level of detail suppresses, and how the active level of detail is chosen, is unproven.

The role of the text in an occurrence name block (inventor.md section 8) is unknown; it is retained in the native occurrence record and charged as `inventor/assembly.occurrence-name-block-unattributed`. Schema 15 stores extended LOD table entries at header version 16 when original file-name state is `0x0100`. Their state words and model-state identifiers have no neutral interpretation and incur `inventor/assembly.lod-table-unattributed`. At header version 17, a primary model-state suffix can contain eight zero bytes, byte 4, and a variable sequence of little-endian words before its version and FILETIME fields. The sequence has no proven count grammar or state semantics. The fixed suffix read does not frame that form; the containing `UFRxDoc` remains unread. A nonzero external-reference terminator also leaves the containing `UFRxDoc` unread; its meaning is unknown. The u16 state before the design-view count and the u16 pair after the active design-view name have no known meaning.

The meaning of the eight export-entry state bytes, of the export padding byte, and of first-section tag `0x1e` (a second name that usually equals the component name) is unknown.

**Need.** Each additional schema or tag requires exact field widths, repeated-tag rules, identity joins, and loss behavior before semantic transfer.

**Note.** `parse_occurrence_export` chooses export branches from the first two u32 values and numeric thresholds (`count`, `next`, and `0xffff`) rather than a typed discriminator. A valid single-entry or future export form in the same numeric range can be consumed as the empty or alternate form.

### AS-02. Transform units and exceptional branches

**Question.** What semantics apply to non-active placement branches, scale, mirrored state, and singular matrices?

**Known.** The active `AmGraphics` branch stores a compact finite 4-by-4 transform and joins it to an `AmDc` occurrence by exact identifier. Placement translations use centimetres and are converted to neutral millimetres. No field in the external-reference prefix supplies an active placement.

**Need.** We must type the exceptional branches before transferring their scale, reflection, or singular-transform semantics.

### AS-04. Occurrence state outside root visibility and grounding

**Question.** Which fields give the visibility of an occurrence more than one level below a root occurrence? Where is a hide stored when the subassembly's own design view sets it? What do the occurrence property tags `0x0f` and `0x10`, the `AmDc` occurrence flag bits `0x00400000` and `0x00800000`, and the state records of types `2133049bd21187a9a0002ea976d456c9` and `553a6b21d31123656000f587346bfbb0` encode?

**Known.** Section 9 of [inventor.md](inventor.md) states the hidden state of a root occurrence and of an occurrence one level below a root occurrence, in the active design-view representation, and the grounded state of an occurrence: an occurrence is grounded when a related state record carries flag bit `0x02000000` (commit `b9e57711aa`, #496). The decoder keeps a key path of more than one key natively and hides no root occurrence.

When a part inside a subassembly is hidden from the top assembly, the editor can either store the hide in the top assembly or write it into the design view of the subassembly. In the first case the top assembly stores a visibility-off record that holds the key path of the subassembly occurrence and the counted name `Default` of the design view that the occurrence follows. A representation record also grows by 12 bytes. Those 12 bytes are unassigned. The second case stays native.

Tag `0x0f` and tag `0x10` of the first `UFRxDoc` occurrence property section change on one occurrence while all other occurrence, `AmDc`, and `AmGraphics` fields stay the same. Neither tag stores the hidden or the grounded state: the `UFRxDoc` occurrence record is the same when either state changes. Tag `0x0f` stores values other than 0 and 1, for example `0x2a`, `0x37`, `0xd3`, and `0xff`. `AmDc` occurrence flag bits `0x00400000` and `0x00800000` change with no proven role. Bit `0x10` occurs only together with one of them.

Records of type `553a6b21d31123656000f587346bfbb0` in the `DesignViewSegment` segment hold the key list that the visibility-off records of that segment select, and the decoder reads them (section 9 of [inventor.md](inventor.md)). Records of this type in the `AmDc` segment are not examined. Records of type `2133049bd21187a9a0002ea976d456c9` store small state values. Their join to a representation and the meaning of their values are unknown.

**Need.** Build an assembly with a nested assembly and change only the active design-view hide at each depth. Compare assembly documents, representation member references, ordered key paths, and suffixes. Keep the other occurrence properties fixed. We must find the field for each state, and prove each value with two documents that differ only in that state, before we set `visible` for an occurrence two or more levels below the root, or for a hide that the subassembly's design view stores.

### AS-05. The assembly's own design records

**Question.** Which records of an assembly's `AmDc` and `AmBRep` segments state its own history — its parameters and their owners, its features with the occurrences they change, its sketches, and its work planes, axes, and points — and which solids its features changed?

**Known.** An assembly stores its own design records in its `AmDc` segment under the type identifiers and payload forms of the part segment. The decoder reads the parameter, expression, and unit records of the segment with the grammars of section 11 of [inventor.md](inventor.md) at the segment's registry major version, and reads no record of an `AmDc` segment of major versions 10 through 13, whose class-offset words are removed from `PmDc` records only. No model-root record of the part type appears in an `AmDc` segment. The decoder reads the feature labels, the browser root node, the end marker, and the work plane, work axis, and work point records of the segment with the part grammars, and emits the work geometry that the browser root label lists as datum history features under the rules of section 9 of [inventor.md](inventor.md); the geometry copies a constraint side stores are not listed and stay native. The decoder reads the parameter-table nodes of the segment with the table grammar of section 11; a parameter whose table node's context names the browser root and whose name-map entry references it under its own name is a document parameter of the assembly, and a parameter in any other table node remains native under the loss `parameter.scope-unresolved`. A feature item parses as the state content header, a u32 `0xffffffff`, a list-node reference, a holder reference, a number, and a participant list; its holder node of the table type owns one feature node per applied occurrence with an application record that names the feature node, a context record whose text is the occurrence-id path, and a body list, and a participant body names the same context and a body node whose trailing index value matches a field of a body descriptor of the `AmBRep` segment. The decoder counts the feature items and retains their records native under the loss `assembly.feature-native`. The assembly's sketches are records of the part sketch type `114d8790d011f8d10008cabc0663dc09` with the part payload form, which the decoder reads with the grammars of section 12 at the segment's registry major version; each sketch also has a browser-tree node of type `38dcc332d5118db3100010bd891e89b5` in the assembly's label tree, which the decoder does not read. The decoder emits a sketch that no face-placement record names as an assembly sketch history feature with its entities and constraints, its frame in the assembly's coordinates, and retains a sketch that a face-placement record of type `234d8790d011f8d10008cabc0663dc09` names, with its entities and constraints, as native records under the loss `assembly.sketch-face-native`, because the join from the face to a transferred occurrence is not established. A projection link whose source edge does not resolve leaves its curve projecting as free geometry under the loss `sketch.projection-source-unresolved` when the sketch is emitted; the link of a retained face-placed sketch stays native with that sketch. The `AmBRep` segment carries the record layout of the part's `PmBRep` segment, and the decoder selects a stored-solid carrier only for part documents.

**Need.** The changed solids of the `AmBRep` segment require two joins before the decoder selects a stored-solid carrier for an assembly document and transfers a changed solid: the join from a context record's occurrence-id path text to a transferred occurrence, and the statement of the coordinates in which the changed solid lies. A face-placed sketch requires the join from its face-placement record to the transferred occurrence whose face it names and the statement of the coordinates its transform stores; save an assembly with a sketch on an occurrence face and compare the face placement, the transform, and the placed occurrence. The label-tree position that lists the browser-tree sketch node, below the root label or below a feature item, and the node's payload beyond its reference to the sketch record are not read. Save an assembly with an assembly feature that changes an occurrence inside a sub-assembly, and compare the context path, the participant body, the body descriptor, and the stored solid with the placed occurrence.

### AS-12. Assembly records of segment major versions 11, 12, 14, and 15

**Question.** Which version words and active-branch forms do the assembly records of segment major versions 11, 12, 14, and 15 contain, and does a visibility-off record of a segment major version from 11 through 15 contain version words?

**Known.** Section 9 of [inventor.md](inventor.md) gives the version words of the occurrence, placement, occurrence state, and representation records of segment major version 13, the unlabelled placement form and the component records of segment major version 10, and the forms without version words from segment major version 16. The decoder applies the version-word grammar to each segment major version from 1 through 15, the unlabelled placement form and the component records through segment major version 10, and the labelled placement form from segment major version 11. A placement record of type `07d0d0b9d4112d5f6000f8830e73fcb0` of a segment major version before 16 has not been examined, and the decoder reads it with the version-word grammar of section 9. A visibility-off record of segment major versions 11 through 15 is read with the version word and an occurrence-path reference (section 9 of [inventor.md](inventor.md)); only segment major versions 16 and later were checked on files.

**Need.** Each of these segment major versions requires its record grammar before its occurrences, placements, grounding, and hidden state are transferred.

### AS-11. Hidden state of schema-26 component instances

**Question.** Which field selects the active schema-26 design view, and which trailer-byte value of a visibility record of type `2123c271d21187a9a0002ea976d456c9` hides its component instance in segment major version 10?

**Known.** A schema-26 assembly stores one `614d8790d011f8d10008cabc0663dc09` state record for each component instance. The state record has the version-word prefix of section 9, and flag bit `0x02000000` is set in some of these records. A u32 value in the state record suffix equals the `suffix` value of one `AmGraphics` placement. A segment-major-10 visibility-off record stores the u32 version word 6 after its kind, a u32 value 10, a record reference, a u32 value 18, and a trailer byte with value 0 or 1; it has no key-list marker. The reference selects a component instance through the stored-record index of the component segment. The trailer-byte meaning and the active representation selector are unknown. The decoder joins grounding through the placement key and states no hidden state for a component instance. It does not read these visibility-off records.

**Need.** Save a schema-26 assembly with two named design views. Hide a different component instance in each view. Save after each hide and after each active-view change. Compare the visibility trailer bytes and the document and component-segment headers. Repeat with a second assembly.

### AS-13. Constraint kinds, joint frames, and nested paths

**Question.** What grammars do the constraint nodes of the tangent, transitional, motion, projected-reference, add-in, symmetry, and joint kinds store, what do the frame copies of the joint kinds contain, how does a constraint path through a sub-assembly join the occurrences of the referenced document, and what do the limit parameters of a constrained constraint drive?

**Known.** Section 9 of [inventor.md](inventor.md) states the node, side, copy, context, holder, and parameter records of the assembly constraints and the save-major offsets of their fields. The decoder reads these records for save major versions 15 through 31 and projects the mate, flush, angle, and insert kinds whose sides name decoded copies on one-step paths. The kind byte values 4, 6, 7, 9, 11, 12, 14 through 19, and 20 have no neutral joint mapping yet; their nodes keep their native records and charge `inventor/assembly.constraint-kind-native`. A side whose copy context stores a path of more than one occurrence identifier stays native with `inventor/assembly.constraint-path-native`, because the occurrences inside a referenced assembly are not inserted into the current document. A node that stores limit parameters stays native with `inventor/assembly.constraint-limits-native`. Copy types other than plane, line, direction, point, circle, and cylinder, among them the frame copies that the joint kinds select, stay unread. The field offsets are keyed on the save major version of the document; a keying on the segment major version of the `AmDc` segment is not proven. The suffix of a node record, the extra words of the tangent and iMate side forms, the label record that a node references, and the formula reference of a parameter are retained but not decoded.

**Need.** For each remaining kind, save assemblies that differ only in that kind and compare the node, side, copy, and holder records. Establish the frame copy grammar of the joint kinds, the join of a nested path to the occurrences of the referenced document, and the role of the limit parameters before their transfer.

## 4. Properties, materials, and design intent

### PR-01. OLE property variants and code pages

**Question.** Which additional OLE code pages, property value types, section-directory variants, and preview payloads occur in Inventor documents, and what are their exact mappings?

**Known.** The current parser handles the supported little-endian property-set header, section ranges, scalar/vector/FILETIME/BLOB/clipboard forms, UTF-16, and the admitted `encoding_rs` code-page set. Unknown typed values retain their type code and raw range digest. An unsupported code page stops the affected section. Unrecognized clipboard data retains its format and raw range digest.

**Need.** Additional code pages, typed variants, and preview encodings require exact decoding, range validation, and neutral/native mapping rules before transfer.

**Note.** When a property section has no code-page property, LPSTR and dictionary strings are decoded as Windows-1252. This reading is an assumption reported by `property-set.code-page-assumed`; the stored form does not select a default code page.

### PR-02. Metadata property identity and conflict precedence

**Question.** Which OLE property-set identity and precedence rule select title, author, description, part number, and document kind when multiple sections expose matching names or built-in IDs?

**Known.** `MetadataProjection` accepts normalized names across property sets. It keeps the first nonempty title, author, description, or part number, but replaces the document kind whenever another parseable value is encountered. The traversal order is the only selection rule.

**Need.** A canonical FMTID/property identity and conflict rule are required before metadata can select document semantics or overwrite a neutral value.

### MA-01. Additional face appearance styles

**Question.** Which `PmGraphics` or `FBAttribute` style families bind a Protein appearance asset, texture, or non-diffuse presentation channel to a face?

**Known.** The `PmApp` document-default record selects one rendering-style record by a carrier-local one-based record reference. The rendering style stores the Protein asset GUID and asset-library identifier. Their unique catalog join supplies the default appearance for every part body. A PmGraphics face joins a transferred ASM face through the shared nonnegative Design key. Its object-style collection can select one primary-color style whose second RGBA vector is a direct diffuse face override. The face override has precedence over the body default.

**Need.** Save a part with one face override. Change only the diffuse color, then only each remaining presentation channel, then only the appearance asset. Compare the face collection members, primary-color vectors and controls, rendering-style asset identities, and attribute owner references. Repeat with the body default changed and the face override held fixed. This establishes the channel roles, asset owner path, and precedence.

**Note.** The decoder preserves the direct override by selecting `PmGraphicsPrimaryColorStyle.colors[1]` as diffuse and reports `appearance.diffuse-slot-assumed` for transferred face bindings. The slot discriminator remains unknown. A transferred direct override whose collection also selects other style records reports `appearance.additional-style-native`; the native collection retains those references. A collection without a unique primary-color target still reports `appearance.face-override-unresolved`. Additional style channels and asset joins remain open.

### MA-02. Protein material-property identity and precedence

**Question.** Which schema-qualified Protein property owns each material scalar, bitmap URI, bitmap URN, base-color channel, and texture-mapping value, and what value does each schema define when a property is absent?

**Known.** Material projection scans matching property IDs and accepts the first match for texture mapping values, bitmap paths, bitmap URNs, and normalized color candidates. It also maps `generic_refraction_index` and `transparent_refraction_index` to one neutral key, so a later map insertion replaces the earlier value.

**Need.** Schema declarations must establish property ownership, channel precedence, ambiguity behavior, and omission semantics before material values can be transferred.

**Note.** A texture mapping states only the properties that the asset holds. The decoder copies `UOffset`, `VOffset`, `UScale`, `VScale`, and `WAngle` and marks each copy `inferred`: that Protein applies them in the order and sense of `TextureMap2d` is open (DR-1095 in [`f3d-open-items.md`](f3d-open-items.md)).

### MA-09. Presentation records at segment major versions 11, 12, 14, and 15

**Question.** Which `PmApp` default-style, `PmGraphics` graphics-face, and object-style collection forms, and which record-reference rule, do segment major versions 11, 12, 14, and 15 use? Does a reference at segment major version 16 and later count stored records or section-1 blocks when a segment has a block that is not stored?

**Known.** Segment major version 10 uses the compact default style, the one-value graphics face, and stored-record references. Segment major version 13 adds the default-style `state_reference` and the second graphics-face value, and uses stored-record references. When every section-1 block of a segment is stored, the two reference rules select the same records. The decoder reads versions 11 through 14 with the version-13 forms, reads version 15 with stored-record references, and reads versions 16 and later with ordinal references. Assembly record references use the same version rule. The decoder takes the segment major version from the joined registry entry. The native validator takes it from the low byte of metadata header value 5 of a segment whose metadata joins one registry entry. A segment without that join uses ordinal references.

**Need.** A segment of each other version requires direct framing and reference-resolution evidence before its records bind faces or styles. A version-16 or later segment with a block that is not stored is necessary to select its reference rule.

### DE-01. Feature and history record graph

**Question.** Which typed records define history order, feature operands, suppression, and result-body transitions?

**Known.** The segment-major-20 Thicken form uses the selection-wrapper parameter as its distance, slot 2 as negative direction, slot 3 as symmetric total thickness, slot 16 as automatic blending, and slot 1 as the Boolean or surface-output operation. Slots 4, 7, 10, and 17 and numeric slot 12 and enumeration slots 13 and 14 retain unresolved construction meanings. Section 13.8 defines the Tagging property vector in segment major versions 16, 19, 23, and 31 and its surface-body selection. Section 13.8 defines the derived result wrapper that a Tagging feature selects. Model roots, root labels, and group labels define the browser history order, the end-of-part position, and the flat-pattern history. Content-header flag bits define suppression and the below-end-of-part state. Feature labels identify consumed sketches, and pattern-feature participants identify seed features. Numeric PmDc parameters, planar sketches, generic feature records, rectangular-pattern records, mirror records, and end-of-features records have stable carrier-qualified identities. Combine has exact target and tool selections, a Boolean operation, keep-tools state, and a retained target result identity. Generic, rectangular-pattern, and mirror records supply ordered property-reference vectors. Pattern records also supply ordered participant references. Rectangular patterns have fixed-spacing feature seeds and same-body seeds, one or two directions, count and spacing joins, cached line selections, and a separate instance-suppression list. Stored-body Base features identify their stored source and result surface-body wrappers. Surface-body wrappers with nonzero unqualified references have the current-model body join in section 13.4 through metadata external references, the active carrier, and its body key. Typed feature properties identify part-operation, extent, hole, fillet, chamfer, Boolean, boundary-patch, feature-dimension, object-collection, fillet-edge-set, edge-collection, face-collection, selection-list, edge-item, body, profile-selection, and placement records. Closed one-sided, symmetric, two-sided, to, and from-to extrusion, with to extents that end at a work plane, a plane face, or a work point, drilled/countersink/counterbore/spotface holes with fixed-depth, through-next, through-all, work-plane, and native face targets, constant-radius edge-fillet, equal-distance edge-chamfer, distance-angle and unequal two-distance edge-chamfers with joined edges and one joined support face, and ten-slot shell branches have exact dimensions, native selections, placements, and native result-body identities. Full revolutions and one-sided and symmetric fixed-angle revolutions about work axes have exact operands with the controls specified in section 13. A null revolve slot 11 adds no profile operand; slot 1 selects the stored profile. Identity-frame, zero-option mirrors have the complete 13-slot operands and extension controls specified in section 13. A segment-major-19 plane-reference record joins the stored plane to a work-plane target with the same plane. The segment-major-19 body-replacement form with parent flags `0x6200`, true slots 6 and 7, false slot 11, and one slot-10 source reflects the selected body in place. Feature mode has ordered earlier seed features and result bodies; body mode with no instance map uses one collection for source and result body identities. The segment-major-19 body-copy branch has one source-body mapping and a generated result node as specified in section 13. Feature-label records supply an owner, a label, a class identifier, and ordered participant references. Entity-style links retain associative entity identifiers and entity types. Planar point, line, circle, ellipse, placement, geometric-constraint, and dimensional-constraint graphs have exact record references and neutral identities. Single-transform Move, MoveBody, and Rotate body motions and the translation branch of Move face motion have exact selections, rigid transforms, and persistent result-body identities. Exact RSe frames provide type identifiers and record ranges for the remaining design records. Thread annotations have nine typed property slots, a native face selection, and a thread-definition record in segment major versions 19 and 21 with nominal size, designation, standard, class, and pitch fields. Section 13 defines the exact metric and Unified sizing forms. The meanings of Boolean slots 1, 2, and 6, numeric slots 3 and 4, the slot-5 edge selection, slot 7, the remaining thread-definition controls and table strings, and additional sizing forms remain unknown. Section 13 defines the face-item selector join of Move Face, Shell, Thread, and Thicken operands; the stored body state of a matched face revision remains unresolved. Section 13 defines the Thicken selection-wrapper and control-record grammars. The face collection holds one or more face items, and each face item holds one index value with the qualifier `0x10000000`. Outside the segment-major-20 form, Thicken slots 3, 4, 7, 10, and 17 are false, and the slot-12 parameter has the value 10. The combinations of the slot-1 value, slot 2, and slot 16 are 3 with both true, 3 with slot 2 false and slot 16 true, 3 with both false, and 2 with slot 2 true and slot 16 false. Loft section lists define ordered native section selections. Section records link to a kernel entity, a condition, two numeric parameters, and an optional Boolean. A positional solid loft admits either two sketch-wire sections or one sketch-wire section paired with one face-loop section in either order (`feature.loft-face-loop-native`), and validates procedural loft side faces, legacy planar side faces, and circular cone side faces (`[0, 0]` tails in both section groups with all section curve points on the cone at distinct constant axial heights). Loft and sweep records have typed control enumerations and result references. Sweep slots 3, 8, and 10 take the values of the form that section 13.2 defines: slot 3 angular with nominal and model values 0, and slots 8 and 10 with the type/value pairs `(3, 0)` and `(2, 0)`. Split properties have two typed enumerations and two Boolean records. The Split tool enumeration selects a sketch profile-selection list in slot 4 for a selected-face split, a work-plane reference in slot 5, or a surface-body wrapper in slot 8. Work-plane browser nodes have history positions. A browser work plane with orthonormal u and v axes has an exact datum-plane frame; one with other axes stays native with `feature.work-plane-frame-native`. A solid split has one input body, a work-plane or surface tool, and two result bodies. Section 13.3 defines the version-19 selected-face split with one nonempty face item, a work-plane tool, and the persistent slot-7 result body. It also defines the version-19 surface-tool body trim with a persistent slot-7 result body and a separate surface-body tool. It defines the work-plane body trim of segment major versions 19 and 23 with a persistent slot-7 result body and a retained side that the slot-6 Boolean selects. A surface extrusion reports `feature.surface-extrusion-polarity-assumed` when the Boolean slot 3 polarity of the solid extrusion form supplies its travel, in which true reverses the stored direction and false keeps it; a to-plane extent whose terminating plane states its side takes the travel from the plane and reports no polarity assumption. In the to-face form, the stored face plane then lies ahead of the profile plane along the travel direction. A positional surface loft is typed as a new-body sheet loft with a sketch section and a native face-loop section reference; the face-loop participant is checked by record type only. The typed form reports `feature.surface-loft-operation-assumed` and `feature.surface-loft-face-loop-native`. A surface loft stays native, with the operation note, when an earlier feature names its slot-6 wrapper, and when a section has content-header source index 1. In the from-to form, the travel line through every profile point then meets the stored start-face plane before the stored end-face plane.

In segment major version 16, derived label class `eecb298e2c45650820104eb55d062c80` has three qualified property references. Its source property of type `3cc048210042420ba62103b20b7f4891` has a content header with no stamps and one qualified component reference. The component of type `a034363fd31191b5c0000385e89c6b4f` has a state content header, state −1, four qualified references, an empty type-4 list, a null terminal reference, and further byte and list fields. Its body has variable length. The source property ends after its component reference.

The segment-major-16 derived source property ends after its qualified component reference. Its component has a variable body with lists after the fixed state and reference prefix and a null terminal reference.

**Need.** Revolve slots 6, 8, 13, 14, 15, 18, and 19 require their non-null meanings. Slot 9 requires values other than the type-4 value 0. Slots 10 and 12 require their non-default meanings. Slot 16 requires its control meaning. Slot 4 requires the symmetric total-angle convention and the second-side parameter join. Outside segment major version 16, slot 5 requires the fixed-angle meaning of value 1. Other values require their sidedness map. Other revolve extents require their exact angular termination and second-side operands. The work-axis entity flags, two or three u32 values, reference list, optional `0x203` marker, and state byte require their meanings. The work-plane entity flags, u32 values, and optional `0x203` marker require their meanings. The parameter-dimension header fields, annotation item grammar, list metadata, and five annotation bytes require their meanings. Outside segment major version 20 and the forward-offset tuple in section 13, Thicken requires its direction, distance-parameter, Boolean, and result joins. Slots 4, 7, 10, and 17 require one-control changes that establish their construction roles. Slot 12 and enumerations 13 and 14 require independent changes of approximation mode, tolerance, and optimization. Automatic blending requires a neutral representation. Their selected input-face revisions, oriented normals, and named result faces require exact joins. Nonzero external-key extensions, section-7 forms other than segment pairs, Base source-shape construction for results without a current-carrier join and without a bound history state, body-level evaluation dependencies, rectangular-pattern computation modes above 2 (DE-36), nonzero rectangular-pattern direction controls, true rectangular-pattern slot-11 values, non-null rectangular-pattern slots 3, 7, and 8, nonpositive rectangular-pattern spacing operands, unequal nominal and model words in rectangular-pattern integer variables, nonzero auxiliary selection controls and non-null auxiliary selection-control references, rectangular-pattern work-axis controls outside section 13.6, nonzero direct-direction flags, parameters, and extensions, cached direction states outside section 13.6, cached spans that disagree with their referenced work-axis spans, nonzero rectangular-pattern extension values outside section 13.6, nonidentity rectangular-pattern placements, non-line rectangular-pattern selections, cached-selection forms other than selection form 1 and straight chains and curve forms other than 23 (chains that are not straight are the DE-27 question), rectangular-pattern slots 12 through 17 from segment major version 21, rectangular-pattern body selections without a complete current-model join, non-identity mirror placement, nonempty mirror selection records and selection controls other than `0x30000004`, nonzero mirror options and variables, mirror dimension lists, mirror property lists, values, and control bytes outside section 13, mirror extension values outside section 13, mirror instance-map forms beyond the segment-major-19 single-entry branch, generated-body node flags beyond `0x6200`, and mirror slot-7 and slot-11 Boolean combinations outside the body-copy and body-replacement branches, body-replacement parent flags outside `0x6200`, the construction and result joins for mirrors of work-plane and other participant records outside earlier generic or pattern features under one model root, mirror work-plane controls outside section 13, the role value of a mirror plane-reference record, and mirror plane-reference records whose target is not a work plane, extrusion boundary-patch operands outside the repeated-patch form, extrusion targets other than work planes, plane faces, and the work-point form in section 13, extrusion extent-7 targets with a null termination flag and no work-plane or work-point target, extrusion extent-7 targets with termination value 0, extrusion work points with entity flags other than 0, nonzero u32 values, or nonempty reference lists, work-point extrusion targets with oblique travel or points behind or on the profile plane, the termination flag outside the extrusion and hole target forms, the hole Booleans in slots 26 and 27, native hole face-index joins, non-default fillet laws, fillet slot-1 and slot-10 operands, true fifth edge-set controls, fillet selection type `0x00010004`, false chamfer direction controls, face-fillet and full-round construction operands, several support-face selectors, support selectors that do not join, support selectors with three or four generators, a support selector whose owners include both faces of the edge, an edge with several matched owners, an edge without a two-coedge ring, and support selectors with a repeated matching attribute or an unshared generated-name family, Shell slots 6, 7, and 8, non-null Shell slot 4, the Shell slot-10 extension, and the remaining operation families require exact record joins before transfer. Shell face references require a join to historical faces and input bodies. Saved outside and both-direction Shell variants require the direction polarity of values 0 and 1 and whether the both-direction value 2 is a total or a per-side thickness (`feature.shell-direction-assumed`). Shell corner joins and intersections require construction rules. Nonempty section type-7 maps need an entry grammar. The edge expansion of fillet selection type `0x00020004` with value 0 and the meaning of null continuity outside sheet-metal corner rounds and true fillet continuity need rules before transfer. Loft construction flags, nonzero section conditions, section scalar roles, and auxiliary selections require exact rules outside the complete generator-owned result forms. Save a part with a solid loft whose property vector differs from the positional two-section form. Save controlled variants with one section condition changed, a rail added, and a centerline added. Compare the ordered property references, section lists, condition enumerations, scalar parameters, auxiliary selections, and result-body references between saves. Compare the generating-face names and the body topology in the states before and after the loft to establish the per-feature result join. Sweep slots 5, 6, 11, 12, 13, and 14 require their non-null operand roles. Sweep slots 3, 8, and 10 require the meaning of values other than those of that form. Sweep slot 9 at the segment majors other than 19, 23, 25, and 31 requires its type value. Sweep slot 2 requires the values 4 and 5, and the input-body selection and result-revision joins for cut, join, intersect, and surface operations. Slots 8 and 10 require construction and scaling rules outside their `(3, 0)` and `(2, 0)` type/value pairs. Slot 9 requires the type boundary between segment majors 23 and 25, the orientation rule for value 1, other forms outside value 0 at those types, and null controls. Slot 3 requires its taper or twist role, sign, unit, and path-parameter convention for nonzero values. Slot 4 requires the path extent map, termination operands, and travel direction outside its versioned type with value 3. Slot 7 requires the roles of additional dimensions and their parameter joins. Slot 15 requires historical result-body joins and complete generator-owned result partitions outside the closed line and arc solid form. Nonzero or unknown section conditions require a neutral representation. Closed lofts, ruled spans, simplified results, partial paths, variable scaling, and historical results require their own construction and topology joins. A role-20 sweep face whose legacy tail has eleven integers, `section`, `span`, 20, 0, 0, 1, 28, and four zeros, requires its generator rule. Multi-loop sweep sections require exact section frames, loop orientation, side-face correspondence, and inner-loop result joins. A sweep path with a corner requires the section frame at the corner. Other ordered generated-face naming forms require exact member identities and partition rules. Surface-loft part-operation value 5 requires its surface-body creation or combination rule. Surface-loft face-loop sections require the join from their face-item selector and edge-item selectors to input topology, and a neutral loop-section form. Section `source_value` requires its role outside the sketch-profile and face-loop forms in section 13.2. The `NMx_Loft_Surface_Brep_tag` generated names of surface lofts require their group order, tail, and side-face partition rules. A zero enumeration value or a false unnamed Boolean alone does not identify a construction rule. The retained-side rule of work-plane trims outside the settled version and Boolean pairs in section 13.3, surface-tool trims outside section 13.3, mode-2 forms outside section 13.3, the slot-6 Boolean of surface-tool trims and solid splits, the slot-1 Boolean outside the false-control forms, face-selection joins, and the correspondence of each solid-split result body to a side of the tool require exact rules. Surface-tool trims require their tool-body revision joins and input-body revision joins outside the producer-backed selection in section 13.3. Face-item selectors require their complete input-face revision and resulting face-region joins. Retained and removed sides of surface-tool trims require an oriented tool and an exact Boolean-to-side map. These fields must resolve before the score advances to L4. Multiple-transform body-motion lists require their transform-to-body correspondence. Other face-motion branches require their operands and axes. Surface-extrusion operation value 5 with a non-null slot 14 outside the through-all form requires its body-combination rule. Boolean slots 3, 7, 20, and 22 require their construction roles and polarity. Open and trimmed selected wires require an exact curve-selection construction, and a closed selected ring requires a rule for the cap face. The slot-16 surface-body reference requires its result-revision join. Surface extrusions with extents other than through-all, to-face, and face-to-face from-to require their operands. Direction and side rules require a join from the selected profile and termination operands to that result.

A loft face-loop section requires the record grammars of its participant types `7ca882b3f445b9fffe4a7486104813a4` and `b57049dacb41e69bd669c1ab1ec89af8`, the join of its face item and edge items to one face loop of the input topology, and a result check of surface-loft sheet bodies and `NMx_Loft_Surface_Brep_tag` sheet side faces. These joins remain open (solid lofts prove the loop wire from numbered edges and cone/procedural result evidence while retaining the face-loop section record natively).

A sketch section whose own content-header source index is 1 stores `source_value` 1, which equals that index, so it matches the face-loop value; a rule that separates the two forms for a section with source index 1 is needed.

A loft result with the `NMx_*` class chains or `INV_NMX_ORDERED_GEN_TAG` requires a result check for an analytic side face other than a plane or verified circular cone (for example a cylinder, torus, or general NURBS without procedural construction), and for a consumed or split cap or side where the part has no closed history chain with a naming-tag state that lists the loft (a non-ASM carrier, or an absent or unread chain).

A line whose stored endpoints differ, with each coordinate difference at most four times the machine epsilon of binary64 times the larger coordinate magnitude of the pair, is read as one position and reports `sketch.line-endpoints-rounding-assumed`. Such a difference requires a rule that proves it is rounding.

The segment-major-16 derived component requires the roles and bounds of its variable lists, the source-body selection, and the placement rule. Save two derived parts from different source-body topologies, change only the source body inclusion and placement controls, and compare the component lists and result wrappers.

Tagging slot 0 requires its input and result body revisions, its topology-naming effect, and its geometry-effect rule before a neutral construction or a non-modeling history node can represent it. Save a derived part before and after a source-body topology change, then compare the Tagging collection, body revisions, and naming tags. Multiple slot-0 collection members require their body-order and naming rules. The Tagging state, outline value, property-list metadata, collection-list metadata, and other segment versions require their meanings.

### DE-02. Compound parameter units and function expressions

**Question.** Which PmDc unit graphs define compound dimensions, derived units, and offsets, and which functions do function-call codes other than 1, 2, and 3 name?

**Known.** A scalar parameter unit with one supported numerator, no denominator, and no derived-unit reference transfers with exact length, angle, or dimensionless semantics. Literal, parameter-reference, unary, and binary arithmetic expression records form a closed ordered graph. Function-call codes 1, 2, and 3 are cosine, sine, and tangent. Function-call codes 6, 10, and 19 also occur; a parameter whose graph holds one remains native with `parameter.graph-open`. Where a graph resolves, each arithmetic operator, unary operator, and known function reproduces its parameter's stored model value; the graphs that do not reproduce it are single literals whose value differs from the stored model value, and they transfer as the stored literal with `parameter.formula-value-mismatch`. The degree has two base-unit types and a number of either converts back to a whole degree under `pi/180` and not under `pi/200`; the type `f0cd305cd2113f0d60006ab760fec3b0` supplies the angle dimension of parameter records and the type `f6cd305cd2113f0d60006ab760fec3b0` states the degree display unit of literal records. A document states its length and angle display units in the model-information property set outside the design segment (section 6), property 8 Length Units and property 9 Angle Units. The length codes state the centimetre (11268, not settled), the millimetre (11269), and the inch (11272); the angle codes state the radian (11278) and the degree (11279). The millimetre and degree base-unit types name the parameters of documents that state different display units, so a parameter's unit record supplies its dimension and not its display unit; the decoder takes the display unit from the document, reports `parameter.display-unit-assumed` where the document states no settled unit for the dimension, and reports `parameter.display-unit-conflict` where a unit record states a different display unit than the document. A unit record that states a display unit agrees with the document's code in most documents and disagrees in some, in both directions; which unit Inventor shows in a disagreement is not settled. The two dimensionless base-unit types have the same scale and differ only in the display symbol of the value, and a parameter of either type projects with no unit and no suffix on its literal. The display scales of the foot and radian base-unit types are not established.

**Need.** Save a part with a parameter that uses a product unit and a quotient unit; change only the unit display scale between saves. Compare the unit-definition numerator and denominator arrays, base-unit magnitude and factor fields, and parameter and literal unit references. Save a part with a derived unit and an offset unit; change only the unit definition between saves. Compare the derived-unit references, base-unit fields, and literal expression records to establish scale composition and offset application. Save a part with each function outside cosine, sine, and tangent; change only the function between saves while keeping its arguments fixed. Compare the function-call code, ordered argument references, argument and result unit graphs, and stored formula text to establish each function name, arity, and dimensional rule. Which unit Inventor shows when a unit record states a display unit that differs from the document's code requires a save that changes only the document's length and angle display units with the parameter and literal unit records unchanged. The centimetre code 11268 requires two further designs that state it before it is settled. A length code no rule maps (11270 occurs) requires a document whose parameters state its unit. Code `11278` requires a nonzero angle value to confirm the radian by roundness rather than by unit-record agreement. Which dimensionless type displays the suffix `ul` requires a save that changes only that suffix on a value of the same magnitude. The foot and radian display scales require a nonzero number of each type.

### DE-03. Additional sketch geometry and relations

**Question.** What does the planar-sketch `count_value` count, what locus semantics do nonempty constraint maps encode outside the coincident, tangent, perpendicular, distance, circle-center, and midpoint solver hints, and which PmDc record forms define spline branches outside the closed clamped polynomial and endpoint-bound open cubic forms, offset curves, projected geometry without a projection link, text, and pattern relations, what the `entity_flags` bits `0x20` and `0x800`, bit `0x100` of an ellipse, spline, or planar curve member, and the bits outside the resolved line, circle, ellipse, and spline sets mark, which operands define a circular arc when its endpoint points and stored radius disagree, which of the stored carrier and the endpoint positions of a line is authoritative when they disagree, what the stored carrier of a line with coincident endpoint positions states, what entity-flag bit `0x8000` of a line states beyond the doubled distance of its dimensions, whether the unqualified midpoint constraint-header parameter word 16 names no parameter and what role qualified or other non-null midpoint parameter references have, what midpoint locus applies to ellipse, spline, and helper operands, what the regular-polygon record's `value:u32`, the polygon relation's two trailing u32 values, and the polygon control relation's `value:u32` and three trailing bytes encode, what the tangent hint codes 1 and 2 state for a circular-arc operand, what the perpendicular hint codes state, and which angle-dimension `flags` value selects the supplement of the line angle?

**Known.** Angle dimensions store sector flags 10, 18, and 26. Their ordered line operands and radian parameter define an angle dimension; the sector selector remains native. Circular-arc records can reference endpoint points whose distance from the center differs from the stored radius. Lines with construction bit `0x80000` can store a carrier direction that is not parallel to the span of their endpoints. Midpoint records also carry non-null constraint-header parameter references. Synthetic tests encode a line or circular-arc midpoint with the unqualified header parameter word 16 and, from save version 20, trailing `value:u32` 0. The reader assumes that word 16 names no parameter, transfers the neutral midpoint relation, and charges `sketch.midpoint-parameter-assumed` once per relation. Planar-sketch member arrays reference type `46737b31d3117c7a60001cb3d1c1fbb0`, the text member types of the specification, and the box member types of the specification. Their RSe frames give exact payload boundaries. A closed ellipse has state 1 and two unqualified null leading point references. The `count_value` is the u32 field between sketch state and the type-8 reference array. Point, bounded-line, circle, circular-arc, closed-ellipse, and closed clamped periodic polynomial-spline and endpoint-bound open cubic entities form closed planar sketch graphs. A spline record outside those two forms projects its primary curve when the primary and secondary curves are equal, the primary block is a clamped polynomial B-spline over its whole knot domain, and the point-order list selects end points that equal the end poles; the order list's entries index the point-reference list, and its first and last entries select the end points. The spline curve tail is one reference list or a gate pair whose gate `1, 0` stores two reference lists, the first empty in the records read. The segment that holds a planar curve member with body kind 5 also holds one record of type `5c5945f6d5113313100060a6bba647b5` whose payload is a prefix followed by an ASM BinaryFile stream. Spline-point relations store ordered spline and point operands. An ellipse record with two leading point references is bounded. Profile wire bodies use curves whose `entity_flags` hold bits `0x40`, `0x1000`, and `0x40000`. Profile wires also use circles with bits `0x80000` and `0x200`, lines with bits `0x200` and `0x8000`, and splines with bit `0x4`. No profile wire uses a line with bit `0x80000` or `0x200000`. Bit `0x200000` occurs only on lines. Bits `0x20` and `0x800` occur only on curves that no profile wire uses; bit `0x20` occurs only on lines that have no neutral projection, and bit `0x800` occurs on curves that carry no constraint. One curve with bit `0x100` is a profile wire curve; other curves with bit `0x100` are not. Bit `0x100` of a line or circle does not mark construction geometry: lines and circles with it bound profile regions that features used. Bit `0x80000` marks construction geometry on every curve kind: curves with it bound no profile region that a feature used, except one full circle that also carries bit `0x40`. The reader projects that full circle as geometry, keeps it out of the profile tables, and reports it with the loss `sketch.construction-unresolved`. An ellipse piece has state 0 and two leading point references; its end points lie on the stored ellipse within the kernel linear tolerance of its size, and the piece runs counterclockwise from the first point to the second. A projection link of type `f316de64d111a8f1000838b1d2dddc09` names a curve entity, a transform record, and an edge item of the same segment; the edge item lists the source indexes of edge naming selectors of type `534d8790d011f8d10008cabc0663dc09`, and each listed source index selects a selector in the same segment. A link whose kind code names the record type of its curve, whose edge item is explicit, and whose listed source index selects a selector states the curve as derived from the model edge the selector names. Coincident, parallel, perpendicular, tangent, horizontal, vertical, circle-center, equal-radius, equal-length, midpoint, fix, horizontal-alignment, vertical-alignment, collinear, symmetric, polygon, equal-distance, sketch-block, radius, diameter, distance, angle, horizontal-distance, and vertical-distance relations with empty constraint maps have exact operands. A tangent hint code keyed by a circular-arc operand does not change the tangent relation. Code 1 keyed by an arc occurs where the tangency is at the arc start; code 2 occurs where it is at the arc end and where it is inside the arc. A perpendicular hint code keyed by a line operand occurs as 0 and as 2 where the scalar entry of the line is 1.

**Need.** The planar curve member requires the roles of `state`, `form`, the lane values, and the curve values, which hold 0, 0, 8, and `1, 1` with a nondecreasing knot vector of `pole_count + degree + 1` knots in the known records, the referent of its body-kind-5 value inside the segment's ASM BinaryFile stream, and the exact curve rule of its body kind 4, including the knot, weight, and pole semantics, the association of a nonempty weight lane whose count differs from the pole count, and the referents of its u32 values, before it transfers as neutral geometry. A circular arc with inconsistent endpoint and radius operands requires an exact authoritative curve rule. A line whose carrier and endpoint positions disagree requires the rule that selects the carrier or the endpoints as its geometry before it transfers as a neutral line. A line with coincident endpoint positions requires the role of its stored carrier before it transfers as a neutral line. The text member classes require their complete record grammars, including the text content, anchor operands, and group members, before they transfer as neutral annotations. The box frame tail values and the box frame value require their roles. The box frame width, height, and corner require their relation to the lengths of the box lines and the position of the corner point, including the placement matrix, before a box transfers as geometry. Other member classes require their complete record grammars and curve or relation operands. The count requires an exact referent before validation uses it. Nonempty constraint maps outside the coincident, tangent, perpendicular, distance, circle-center, and midpoint solver hints require exact locus semantics before neutral transfer. A tangent hint code 1 or 2 keyed by a circular-arc operand requires its exact meaning before the hint can place the tangency. A perpendicular hint code requires its exact meaning before the hint can place the perpendicularity. The polygon record value, the polygon relation values, and the polygon control value and trailing bytes require exact referents before a polygon transfers as more than its edges and relations. A polygon control relation whose two vertex-point references differ requires the meaning of each reference. Save a line midpoint and a circular-arc midpoint; change only the midpoint parameter control between saves. Compare the constraint-header parameter word, its qualification, its referent, and the trailing value to establish whether the unqualified word 16 names no parameter and the parameter and locus roles of qualified or other non-null references. Midpoint relations outside line and circular-arc operands require their exact locus semantics. The spline-point relation requires its exact locus and parameter semantics. Outside the two defined polynomial forms and the order-list reading, `knot_value`, `pole_value`, the handle words, the curve-tail lists, and the remaining control values require exact referents. Unequal primary and secondary arrays, rational poles, which the spline curve grammar refuses at a nonempty weight lane, intervals that trim the knot domain, and mixed or trimmed spline profile rings require their exact rules. Each additional entity and relation requires its complete solved geometry, ordered operands, parameter role, and profile-boundary semantics. Bits `0x20` and `0x800`, bit `0x100` of an ellipse, spline, or planar curve member, bit `0x200` of an ellipse, spline, or planar curve member, bit `0x8000` of a circle, ellipse, or spline, and bit `0x200000` of a circle, ellipse, or spline require their exact construction meaning before the curves transfer as profile or construction geometry. The one full circle with bits `0x80000` and `0x40` that bounds a used profile region requires the rule that separates it from construction curves. The `value` word of a projection link requires its exact referent. A reference curve with bit `0x40` and no projection link requires the record that names its source before it transfers as derived geometry. A scalar entry keyed by a spline operand requires its meaning. A circle parameter record requires the quantity that its parameter drives, and the relation of its parameter value to the radius of the circle that it names, before it is a neutral dimension.

### DE-04. Parameter tables without a model owner

**Question.** Which record owns a PmDc parameter table whose context reference is null, and what scope applies to its parameters?

**Known.** These tables have flags `0x20` and two-entry member lists. No record references the table. Their parameters are referenced by records of type `b038b999d211c35b6000b3856c2387b0`. Their parameters remain native with a parameter-scope loss.

**Need.** The owning record and its feature or sketch identity must be exact before these parameters can enter a neutral scope.

### DE-05. Model-root and parameter-table fields

**Question.** What do the model-root flags, the model-root values other than values 3 and 9, the model-root `scale` and `terminal_value`, the further u32 that the segment-major-12 model root stores after `terminal_value`, the parameter-table member list, and the parameter-table suffix encode?

**Known.** Value 3 references the root's parameter table and value 9 is null or repeats it. In segment major versions 10 and 12, value 4 references the root's parameter table and value 9 is null or repeats it. Value 12 is 1 in document model roots and 7 in flat-pattern model roots. The segment-major-12 model root stores 11 values, four 16-byte identifiers, and four values between its member list and its segment name, then the segment name, the scale, the terminal value, and one further u32 that selects a record of its segment. The member list and the name map contain every parameter of the table and also other records. The suffix is retained by length.

**Need.** The model graph, the flat-pattern definition operands, and the table membership rule must be exact before the flat-pattern model can transfer more than its parameter scope. The further u32 of the segment-major-12 model root requires the role of the record it selects.

### DE-06. Profile-selection controls and geometry

**Question.** What do these profile selections select: a selection with a nonzero `value`; a selection whose entity link is an entity-style link; a wire edge whose naming attribute has another integer layout; a wire edge whose associative identifier names no curve of the consumed sketch; an extrusion wire whose edges do not form one closed ring; and one ring selected twice in one boundary patch? Which fields define spatial-entity construction state and join a sweep path to model edges in the preceding body state? Which fields select the first endpoint, each curve's travel direction, and the section frame through a path corner?

**Known.** A closed selection whose wire body edges each run along a whole curve or a part of a curve of the consumed sketch is one closed ring of that sketch. Some wire bodies name associative identifiers that the consumed sketch gives to points. In some wire bodies an edge names one curve of the consumed sketch and lies on another curve of that sketch. Some naming attributes store three integers after the five leading fields. Section 12 defines the spatial-sketch record in segment major versions 15 through 31, its member array, the spatial point, line, arc, spline, route-line, ellipse-arc, and copied-curve forms, their model-space coordinates, the line endpoint references, and the plain point-on-curve and fixed relations. The spline's stored curve block has clamped knots whose interval is the clamped domain and end poles at the first two listed points; the route line repeats the work-axis grammar with a third listed point at half span; the ellipse arc stores its center, two square unit axis directions, two ordered radii, and two angles whose curve points are the listed end points; the copied curve stores no geometry. The bytes after the spline's terminal value and after the copied curve's value word are retained by length and digest. Section 13.2 defines the sweep path profile selection, its kernel-body reference, its keyed wire, and its planar curve-name join. `ProfileIndex::selected_path` resolves whole curves of consumed planar sketches by name or unique geometry. The v11 selection projection preserves resolved curve order and retains a native path as an unread input selection. The decode reports `feature.sweep-path-native` for retained native sweep paths and `feature.sweep-path-wire-assumed` for straight wire picks that assume chain order and travel direction from the stored first edge and use chord directions as tangents. A circular section of a join or new body types the sweep along a native path when the result faces prove the section circle, each named span, and the two caps; A path wire that joins no sketch curve and has only straight edges keeps each stored edge, from the first end of the path, as a witnessed pick with its end points, midpoint, and tangent; the path of a spatial sketch of whole lines is such a wire, because the sweep path projection does not join a wire to the spatial sketch entities the design carries. Any other such wire stays a native reference. Direct model-edge selections have a separate historical selector and stored-revision join in `feature/edge_selection/historical.rs`. A sweep whose path form or controls are not admitted keeps the partial form of section 13.2 with `feature.sweep-definition-partial`: its section resolves to the sketch region its keyed wire bounds in one consumed planar sketch, its path resolves to the whole sketch curves its wire runs along or to its stored straight wire edges with `feature.sweep-path-wire-assumed`, and a selection that joins nothing stays an unread selection; a guide-rail path of slot 11 resolves to sketch curves where the join holds and keeps the rail effect unresolved with `feature.sweep-guide-rail-effect-unresolved`, and stays an unread guide with `feature.sweep-guide-rail-native` where it does not.

**Need.** Each form requires its exact sketch curves or region rule before the extrusion profile can transfer. Outside the complete keyed-wire circular form, side-face shapes of spans that join to no sketch curve, closed sketch line and arc path chains, open sketch line and arc path chains whose consecutive spans meet at a non-tangent corner, spline path chains, spatial sketch path chains, and selected topology edges require complete curve intervals, chain order, travel direction, and frame transport through corners and closed paths. A spatial sweep path requires the construction-state map, the first-endpoint rule, directed line uses, and partial line intervals, and the section frame through each corner. The spatial-sketch state, `count_value`, and two u32 values require their control roles. The retained tail of the spatial spline, the retained tail of the copied curve and the record it copies, and relation types other than the point-on-curve and fixed forms require their field grammars and roles. A model-edge path also requires the selected input body revision and its ordered edge uses. Path corners require the orientation and transition control map and a join to the resulting side-face trims.

**Note.** A circular cap fixes its normal plane. Rotation about that normal leaves the cap unchanged. The in-plane frame requires a stored basis or an asymmetric section.

### DE-07. Other PmDc segment versions

**Question.** What do content-header stamps encode, and what roles do the scalar pair and the operand references of a state-2 point have?

**Known.** PmDc record decode admits segment major versions 10, 11, 12, 13, and 15 through 31. Segment major versions 10, 11, 12, and 13 read through the class-offset word removal of section 12. The table rows that version-12 segments store are admitted for version 12; the inch base unit, hole placement, split Boolean, and symmetric, equal-distance, and horizontal-distance constraint rows remain version 10 only, for lack of version-12 evidence. The version-11 and version-12 model root stores four values after its identifiers and one further u32 after its terminal value (DE-05). The class-offset rows that version-11 segments store are admitted for version 11; the remaining rows keep their listed versions, for lack of version-11 evidence across three designs. Segments of segment major version 14 and of versions above 31 have no record grammar, and their records stay stored bytes. Version-11 documents declare database schema 29 and metadata stream version 6, whose registry and header grammars the decoder reads (section 2 and section 3). A stamp is −1 or a nonnegative value; nonnegative stamps include values whose hundreds equal the segment major version. A state-2 point has two finite scalars and two entity references. The point position gives its solved coordinates. The two operands are curve entities of the same sketch, and the point lies on both operand curves; the scalars do not reproduce the point's parameter on either operand curve under the normalized-endpoint reading.

**Need.** A stamp requires an exact referent before it can affect transfer. The scalar roles require exact semantics before this association can define a neutral relation; the operand reading alone does not state why the point follows two curves. The rows that remain version 10 only require version-12 segments that store them. The class-offset rows that remain unadmitted for version 11 require version-11 segments of three designs that store them. Version 14 requires documents that store it.

### DE-08. Sheet-metal construction controls

**Question.** Which construction roles do the relief and transition Booleans select? What are the construction rules outside the control form specified in section 13.5, and what shapes do the style relief and transition enumerations select? Which historical body revisions and output naming rules complete these operations?

**Known.** Section 13.5 defines every slot of the 17-property attached plate and the 11-property bend, the shared attachment, relief, transition, corner, and result references, their fixed property layouts, and the input-edge selection path. The document style stores separate default bend-relief and transition-form enumerations and the named length parameters listed in section 13.5. Form equality compares the enumeration type and value, independently of the length expression. The attachment contains thickness, radius, relief width, and minimum remnant. The relief contains width, depth, minimum remnant, and seam gap. The transition contains its radius. The corner control contains gap, size, and Jacobi radius. Six- and seven-property corners share the plate corner control, profile, and attachment selectors. Slot 1 of the six-property form repeats the surface-body property in plate slot 6; slot 1 is null in the seven-property form. The seven-property form has a result collection whose identity is distinct or shared with the plate; distinct collections can have the same member references. Each selection wrapper can contain several edge operands. The active single-edge branch in section 13.5 has an unchanged body when its corner source has no generated names across the completely framed carrier and archive. Each is a length parameter with an exact unit and formula graph. The flange owns separate ordered plate, bend, and corner generic-feature children. The bend shares the plate's attachment; it is not nested inside that property. Neither the bend property vector nor its attachment contains an angle parameter. The extended attachment ends with a reference to type `93596ba9d311efa86000b3a99dccefb0`. The input attachment selects an existing sheet edge through a wrapper, edge collection, edge item, and naming selector. Sheet-metal style parameters identify literal versus style-derived dimensions. The style supplies parameters named `Thickness`, `BendRadius`, `BendReliefWidth`, `BendReliefDepth`, `CornerReliefSize`, `MinimumRemnant`, `TransitionRadius`, `JacobiRadiusSize`, `GapSize`, `SeamGap`, and `KFactor`. `KFactor` is a unitless parameter in the parameter table of the style segment; no style operand or suffix word references it. A bend-free new-body plate has complete planar base-flange operands, including its profile, direction, thickness, Boolean sides, enumeration side 0, direct result body, and result-collection form. A false relief control occurs with and without plate-source `INV_NMX_BEND_TAG` faces. These face names do not identify the relief width and depth. Absence of a cut at a free bend end does not establish a disabled relief. The transition role of the flange and bend face-naming integers is unresolved. A stored relief or transition form equal to the document-style form selects that form with either Boolean value. Equality of local and style forms does not identify the Boolean role. In attached plates with a resolved frame and first direction, the first attachment direction is parallel or antiparallel to the sketch U axis or V axis. When it follows the V axis, the second attachment direction has a positive component along `normal × first_direction`.

**Need.** Nonempty plate slot-7 edge collections require their selected-edge role. The attachment controls outside section 13.5 require their construction map or an exact join to a document-style operand. Equality with an unrelated style Boolean is insufficient. Relief and transition forms that differ from their document-style forms require a byte-to-construction map. Relief and transition Boolean polarity requires a construction rule when the stored form differs from the document-style form. Style-default relief and transition forms require their byte-to-shape maps; form equality alone supplies no neutral document rule. The attachment-state scalar requires its construction meaning. The version-19 style needs the transition-form and transition-radius operand positions. Slot-2 Boolean true requires a flange-specific thickness-side rule. A first attachment direction that is not parallel or antiparallel to the consumed sketch U or V axis requires its construction rule and a result-face join. A second attachment direction outside the admitted orthogonal or oblique `U`-based and `V`-based frame orientations requires its construction rule and a named result-face join. The relation between an angular parameter named by the plate dimensions or auxiliary construction record and the bend angle requires its sign, supplement, and fold rules. Shared result-body wrappers require a revision-selection rule. Additional thickness-side values require their distribution about the sketch plane. Corner forms require their seam and relief construction map and their selected bend-region or plate-boundary pairing. A single owning bend feature can contain several selected edge operands. Outside the single-edge unchanged branch of section 13.5, absent corner names do not resolve the geometric effect. Multi-edge corners require exact bend-region pairing and the corner-form construction map. Their history positions require joins to body revisions before and after evaluation. A shared result-collection reference alone does not identify those revisions. The hem control requires form, position, fold-direction, dimension, and selection rules. Flat-pattern definitions require their construction operands.

### DE-09. Additional edge naming forms

**Question.** Which secondary naming arrays, additional selector forms, and naming families resolve edge items, and what does an empty edge-item index-reference list select in a chamfer?

**Known.** An edge-item index reference names a selector by its PmDc source index. A direct selector and an ASM matching attribute share a source index and an edge key. A generated attribute on the same edge supplies its generating feature and associative name. The archive can contain this edge after a later operation removes it from the active body. A selector's trailing edge-item reference selects its owning item, including an item whose index-reference list is empty. Section 13 defines the qualified direct selector with one to five generator indexes, a secondary array of feature source indexes, a reciprocal explicit edge-item reference, one matched edge revision, and straight, elliptical, exact-spline, or fitted-spline historical geometry. A fitted spline is the stored B-spline approximation of a procedural `intcurve` with a positive fit tolerance. Its witness interior point and tangent are points of the approximation, and the reader reports `feature.edge-sample-fitted`. The decoder compares matched owners at the start, end, interval midpoint, and unit tangent at the midpoint. Point distances use the kernel linear tolerance; tangent components use `1e-6`. When these samples agree, the decoder selects the lowest-index owner and reports `feature.edge-owner-identical-geometry`. This assumes that the curves between the samples identify the same edge. The input state of a matched edge is the state before the feature's own step (section 13.10). Every matching attribute of the pair that is live in that state names the same named edge, so several live owners are pieces of an edge that an earlier feature cut. The reader selects the piece with the lowest entity index, takes only the pieces that the feature's step removes or changes, and reports `feature.edge-input-state-pieces` when a named edge has several pieces. A carrier without a history state, and a pair with no live matching attribute in the state before the feature, keep the record-wide join, and the revision that join selects is the input edge of the treatment. A face selector of section 13 joins one stored face revision through a matching attribute on a face owner. The decoder does not read the qualifier of a matching attribute when it joins a selector: an edge join reads the matching attributes of edge owners and ignores the attributes of owners of another kind, and a face join reads those of face owners whatever the value and selects nothing when a matched owner is not a face record. A join through a value other than the usual value of the owner kind (0 on an edge owner, 1 on a face owner and on a vertex owner) is charged `feature.edge-match-qualifier-assumed` or `feature.face-match-qualifier-assumed`. A face selector whose pair has no matching attribute in the carrier, or several matched owners of different surfaces, selects no revision. Several matched owners of identical surface fields and face sense select the owner with the lowest entity index. A pair can repeat its matching attribute on one owner, and an owner can carry a generated-name family that shares no feature source index with the generator array when another of its families does. The reader selects the owner in these forms and reports `feature.face-join-identical-owners`, `feature.face-join-repeated-attribute`, `feature.face-join-unshared-family`, or `feature.face-match-qualifier-assumed` when a matched attribute carries a qualifier other than one. The join does not establish the stored body state of a matched face revision. The reader places the revision in the input state of the feature and reports `feature.face-join-input-revision-assumed`. A Thread face that differs from a unit axis ratio, a zero cylinder sine, or the stated diameter within the tolerances of section 13 reports `feature.face-join-thread-tolerance-assumed`; whether the difference is rounding is unresolved. A Thread face on a cone whose stored axis ratio is not a finite number is selected and reports `feature.face-join-thread-ratio-nonfinite`; such a value requires a meaning. In the known non-offset Thicken operands that name state-2 selectors, each face that carries both the `NMx_Brep_Feature_tag` and the `NMx_tweak_reblend_tag` attribute with the Thicken's `source_index` is a face of the selection, and each face of the selection carries both. In a chamfer whose edge collection holds listed and empty edge items, no generated face of the chamfer carries the key of the selector that selects an empty item. Chamfers whose edge items all store nonempty lists generate one face for each listed item. In a schema-41 carrier: the class-chain matched attribute stores schema 41. The class-chain generated name stores the carrier schema. The custom generated-name grammar has a family string followed by 1, 44, a source-name count, source-name pairs, and a family tail. Other prefixes retain the native selection through the unresolved naming-join loss. The naming table of section 13.11 also stores name records that name an edge without the history join. An edge name record of type `a6e032bfd111464a000888ba32a3dc09` stores, after its prefix, two `(context, key)` pairs, a flag byte, the maker pairs, a count of near entries of `(context, key, role)`, and the faces the edge ran between; the decoder reads the form whose face count is two. Edge sketch name records of types `1c28b49b02482ca8278b5098fed72ea8` and `180d36f4d111424a000888ba32a3dc09` store the maker pairs, the sketch entity, and the kind after the same leading fields; the maker pairs with the tail `entity`, 0, `kind` form a generated name, and an edge selector whose key selects such a record selects the one edge of the active body that carries a generated-name attribute with those pairs and that tail. A name record of type `e096dc0bd111b149000887ba32a3dc09` stores the maker pairs, a count with that many u32 pairs, and a key that selects an edge name record. The sweep generated tail is seven zero integers in the usual case and holds eight trailing integers with nonzero values, among them 1 and 4096, on the far side of a symmetric extrusion, in the custom family of a schema-44 carrier and in the class-chain family of schema-38 through schema-43 carriers, on edge and face owners; the edge join admits the roles 10, 18, and 4106 whatever the tail and charges `feature.edge-sweep-tail-assumed` outside the usual form of roles 10 and 18 with seven zero integers.

**Need.** Additional selector forms, the naming role of the secondary arrays, generated roles, input revisions on periodic spline carriers, naming families, and Boolean control tuples outside section 13 require exact operands and joins before neutral edge resolution. A nonempty secondary array preserves its feature source indexes and the matched-edge join. The second fillet selection descriptor (type value `0x00020004`) lists edge items that name selectors in the same grammar. Whether the listed edges are the complete blended set or seed a propagation along tangent-continuous edges is unresolved, so the edge set keeps a native selection. The reverse edge-item relation gives an item with an empty index-reference list its naming selector, but that selector has no matching edge attribute in the archive, so no input-edge revision is joined to it. Such an item in a chamfer requires an edge revision source other than the matched attribute before neutral resolution. The number of selectors that name the empty items of one treatment can exceed the number of faces that carry the treatment's generated names. Face selectors with several matched owners of different surfaces require the stored body state of each owner. A repeated matching attribute on one owner, and a generated-name family that shares no feature source index with the selector, require their meanings. A face selector without a matching attribute requires the construction rule that names its face. The roles of the secondary array and of the entity pairs of a face selector are unresolved. The meaning of `state:i32` 2 is unresolved. State-2 Move Face selectors in carrier schemas other than 42 and state-2 selectors whose owner lacks a feature tag for the selecting Move Face or Thicken require their selected-input revision rules. State-2 selectors in Shell, Thread, and chamfer support-face operands require their operation-specific owner relation. Result-face names require an exact selected-input-edge join, an input-body revision, and edge-set ownership. Suppressed features require their stored selection independently of evaluated result faces. A generated source-name contribution alone does not supply these relations. A selector whose generator array holds six or more values stays refused and requires a rule that selects its matched edge revision because a selector with six generators can select an edge that is not adjacent to the blend faces of its feature. The exact carrier points of a fitted-spline revision require the evaluation of its procedural construction. Direct face selectors in face collections other than the support-face collection of a chamfer require their join. For schema-41 custom generated names, the additional stored schema words: save one generated edge with the class-chain naming form and with the custom naming form. Compare the stored schema words, source-name pairs, and matched owner references. A Thread operand in PmDc segment major version 16 stores a face naming selector with `state:i32` −1; the join rule of this state is unresolved. The two leading `(context, key)` pairs and the near entries of an edge name record, the retained bytes that follow the kind of the type `1c28b49b…` record, and the name record type `b619c605d1114c4a000888ba32a3dc09` are undecoded. A generated name record whose count is positive or whose second word is not zero is still refused, and a blend name record with more than one key reads only its first key. The legacy class-chain reader requires exactly ten sweep tail integers in schema-38 through schema-43 carriers, but longer sweep tails occur there; a refused record skips the face generator cross-check and marks the corner sources incomplete. No consumer reads the name record of type `e096dc0bd111b149000887ba32a3dc09`, and the feature joins do not yet read the name-table entries.

**Conflict.** A chamfer whose edge collection holds listed and empty items generates either exactly one face for each listed item, keyed by that item's selector, or one face more than it has listed items. The key of the additional face matches the selector of no item, listed or empty, and the face lies between the generated faces of listed items. Whether an empty item can select an edge by a route other than its selector key, or the chamfer propagates along a tangent-continuous edge, is unresolved.

### DE-10. Sheet-metal generated names

**Question.** Which complete names identify the edges and faces created by an attached plate, its bend, and its corner treatment?

**Known.** `INV_NMX_FLANGE_TAG` and `INV_NMX_BEND_TAG` attributes name faces with the source indexes of plate, bend, or corner features. Their schema-44 prefix identifies the generating source index and owning entity. The schema-38/40/42 class-chain forms contain ordered source-name pairs and fixed-length family tails. The pair naming values, remaining tail integers, and the four-value INV_NMX_DUP key require their separate roles. The duplicate qualifier has no feature-source field; its owner has a separate generated source name. Existing-sheet input-edge selectors join ordinary generated names independently of the attached plate's result names. Section 13 defines those direct selector and generated-edge joins. A flange label has the consumed planar sketch, plate, bend, and corner as its four ordered participants. The parent flange has those same three generic-feature children.

**Need.** The complete flange and bend naming tuples, their integer roles, and the rule for an edge named through its adjacent faces must be exact before generated `local_id` values can be assigned. A new neutral feature must not assign an edge role from geometric proximity or from record order.

### DE-11. Derived-part source construction

**Question.** Which fields select the external source document and revision and define source update dependencies? Which component fields extend the version-19, 23, 25, and 31 forms?

**Known.** Section 13.4 defines the version-19, 23, 25, and 31 derived stored-body forms, their source and result wrappers, their component references, and their transform reference. The stored-body Base family includes this derived form. Its result uses the current-model body join independently of the component transform. A derived result wrapper in a part that later features modify can select a kernel entity that precedes the entity of the current model body. That wrapper has no current-body join. A derived feature whose result key a history state introduces, and whose state decodes to a body with that key within the work cap, is typed from that state. The feature stays native when no state introduces the key, when the state fails to decode, or when the state views pass the work cap.

**Need.** Component references outside the transform require complete record grammars and source-document joins. Source revision selection and update dependencies require exact operands before external construction can replay. The additional component fields in other segment versions, and nonempty component lists, require their construction roles. The join between an earlier body entity and the later body states that replace it requires the entity chain of the history.

### DE-12. Extrusion termination face identity

**Question.** Which records join an extrusion's stored planar termination surface to its selected input-body face and history revision? What roles do the other surface reference, state, and value forms have?

**Known.** The zero-control face-surface form in section 13 stores three null references and a complete plane frame. The target source distinguishes this stored face surface from a work plane or work point. Its body-face identity stays native with `feature.extrusion-target-face-native`, once per face-surface start or termination. A zero-control parametric surface of form 29 or 73 in the termination slot terminates an extent-7 or extent-6 extrusion at a native face selection of the surface record. Extent 6 retains its independent stored start plane. A face item stores one nonzero index value and no carrier; the record that joins that value to the selected face is not decoded. A value-0 termination flag with a face item in slot 12 and no surface terminates an extent-7 extrusion at a native face selection of that item, and its body-face identity stays native with `feature.extrusion-target-face-native` as well.

**Need.** A face identity for the stored termination surface requires its selector and the input-body revision of the selected face. A parametric termination surface requires the record that identifies its face; its class parameters do not. Other surface controls require their selection, frame, and polarity roles.

### DE-48. Coil direction and end-condition spans

**Question.** What are the axis-direction Boolean polarity and the individual roles of each end-condition angular span? How can the neutral operation state flat ends?

**Known.** The type-2 Coil property vector has 20 slots. Slot 3 is a Boolean axis-direction control. Slot 4 states rotation sense. Slot 5 selects the helix law. Slots 10 and 13 enable flat start and end conditions. Slots 11 and 12 are start angular spans; slots 14 and 15 are end angular spans. The decoder reads slot 3 as axis reversal and charges `feature.coil-axis-assumed`. It reads the first angular span of each pair as transition and the second as flat span, and charges `feature.coil-end-spans-assumed` for flat ends. The neutral HelicalSweep states the helix law and has native options for the end-condition values. It has no neutral flat-end fields. The decoder charges `feature.coil-ends-dropped` when either flat condition is enabled.

**Need.** Save a Coil with reversed axis direction. Save separate flat-start and flat-end changes with unequal transition and flat angles. Compare the Boolean and angular parameters. Define neutral end conditions and their relation to the driven turns and height.

### DE-14. Base-unit type `705efe5d424e6e12692a3eb419b88a89`

**Question.** Which dimension and display scale does base-unit type `705efe5d424e6e12692a3eb419b88a89` define?

**Known.** The record has the 22-byte base-unit layout with magnitude 1 and factor 1. Unit definitions name it as their sole numerator, and value expressions that use those definitions store internal-centimetre values.

**Need.** A stored scale, a stored symbol, or a displayed-text form of a literal in this unit. Other record types with the same layout need their dimension and scale.

### DE-15. Part annotations other than dimensions

**Question.** Which fields of thread and counterbore hole notes, feature-control-frame modifiers, version-28 datum references, and leader texts give their semantic values?

**Known.** Section 13.11 gives dimensions and plain hole notes. Section 13.11 gives the thread hole note form. When its designation is an ISO metric designation `M<d>x<p>`, with `d` and `p` positive numbers written as decimal digits with at most one decimal point between digits, and its size text states the same `d`, the decoder states a diameter dimension of nominal `d` millimetres with tolerance form 0 and the display rules of section 13.11, and reports `pmi.thread-diameter-assumed`. It reads the size and the designation only when exactly one unit count of at most 64 frames each text, and it does not read the record's nominal parameter. Any other thread note stays native. The bytes, the byte, and the u32 of that form, the tolerance slots after its text (one form stores ±0.025 there with no tolerance on the diameter), the nominal parameter of a thread note, and the designations of other thread standards have no known meaning. A counterbore or countersink note shows `<CBDIA>` or `<CSDIA>`; its hole tolerance form can be 3 with zero deviations. In one plain hole note form, f32 values (one value, then −1.0 four times) and zero bytes stand between the reference parameter and the hole parameters. Read at an offset that is not a multiple of 4 from the hole parameters, those bytes give four qualified parameter references. The decoder takes the first run of four qualified parameter references. When a later run is directly followed by the plain hole flags and every earlier run starts at an offset that is not a multiple of 4 before it, the decoder takes that later run and reports `pmi.hole-parameters-assumed`. Otherwise it keeps the first run, and a note whose first run the plain hole flags do not follow stays native. Section 13.11 gives feature control frames without modifiers and datum identifiers. Nonzero `zone_modifiers` occur with diameter zones and material conditions, for example `23, 16, 0` with a datum modifier word 16. A version-28 frame row stores null inline datums and ends with a 16-byte identifier and a reference to a datum reference frame (`1184705be740b0fa1b2fceb7098af87d`); that record names three entries of type `7ed84d53`, each with a reference to the datum definition record (`7a8f42a5…`) of a datum feature and the u32 values `0, 1, 0`. A leader text has owner type `a7d4b06f6d472bf657d38bab5ce59050`. The FBAttribute segment stores `GDTA-Data` with `Toleranced Size` and `Geometric Tolerance` entries and Base64 reference keys.

**Need.** The meaning and length of the bytes between the reference parameter and the hole parameters of a hole note. The depth and tolerance fields of a thread note, its fields for a thread standard other than ISO metric, and the tolerance owner of a counterbore or countersink note. The meaning of each zone-modifier and datum-modifier value. The datum order and modifiers that a version-28 datum reference frame entry stores. The text and target fields of a leader text. Save a part with one leader, change only its text, then change only its selected face. Compare the owner and its referenced records. For hole notes, change thread class, depth, and recess form separately, and save one thread note with a unified inch thread and one with a metric fine thread whose size has a decimal. For frame rows, change one zone or datum modifier at a time; reorder datum entries in a separate save.

**Note.** These hypotheses were tested on part dimensions against the STEP PMI of the same model and rejected. (1) Two diameter dimensions whose value records store limits form 3 with ±0.02 cm are the unilateral `⌀35` dimensions of the STEP PMI: their targets are the cylinders of two other STEP PMI dimensions. (2) The parameter `tolerance` field stores the tolerance: it is 0 for every annotation parameter. (3) Annotation selectors have matching attributes: no attribute names their selector source indexes. (4) The FBAttribute matrix selector or descriptor selects the owner: descriptors can select absent matrices. (5) The `1f02…` payload f64 pair is a target center: it repeats the text position. (6) The kernel-entity link identifiers equal target face keys: the identifier sets are disjoint. (7) A selector key alone identifies a face: equal keys occur with different pair lists. (8) Name-record pairs alone select a face: up to 26 faces can share one pair list `(source_index, −1)`; the record tail separates them. (9) Face selectors with state 0 resolve through name records: some select the pattern source face, where the matching attribute selects the pattern instance. (10) The value after a hole-note text counts the u32 values before the deviation pair: with three u32 values the pair reads as symmetric deviations that equal the deviations of the STEP PMI, so the value is a tolerance form.

### DE-16. Features without a history state

**Question.** Which records date an unbound Split, Base, or derived stored-body feature?

**Known.** Section 13.10 defines `state_after` as the oldest state in which a live naming tag lists the feature's source index, and `state_before` as the next older state. Split, Base, and derived stored-body features need a body key that leaves or appears between those states. A feature without a tag, a feature whose tag appears in the oldest state, and a feature whose key does not change stay unbound. A bound Split or Base feature whose body is a closed solid in its state has a history body (section 13.10); a bound derived feature has none. Sketches, work planes, and other features without generated names have no naming tag. The stored `schema` of a naming tag is expected to equal the carrier schema. A naming tag whose stored `schema` differs from the carrier schema still lists its source indices. A feature that retains a state from it reports `source.kernel-history-tag-schema-assumed`, whether the body check binds the feature or leaves it unbound.

**Note.** A fillet or chamfer joins its edges to the state before its own step (section 13). A named edge that the step neither removes nor changes, and a piece of a named edge that carries no matching attribute, stay unresolved: such a feature keeps the record-wide join, and its pieces without an attribute stay outside the selection.

**Need.** The record that dates an unbound Split, Base, or derived feature must be found before a history state can be assigned. A state must not be assigned from a body key that appears or disappears without a tag. A piece of a named edge that carries no matching attribute needs an edge revision source other than the attribute, and a named edge that the step neither removes nor changes needs the rule that states why the treatment did not work on it. The support-face check of an oriented two-distance chamfer compares the matched owners of the face selector with the two faces of the input edge, and the two joins name entity indexes in different namespaces, so that check keeps the record-wide edge until the face selector has its own input-state revision in the namespace of the edge. Build a part with a stored-body feature followed by a fillet or chamfer. Save before and after a change to the stored-body feature. Compare the live naming attributes, owner revisions, and body reachability in each adjacent history state with the selector source-index and key pair, generator sources, and record order.

### DE-17. Sheet-metal style identity and unfold selection

**Question.** Which fields state the PmDc style name and radius side, which join assigns an unfold rule to each style, and which entry is active when a `SheetMetalUnfold` category lists several entries?

**Known.** The style operands reference thickness and bend-radius parameters. The style reader retains its prefix and suffix. The `SheetMetalUnfold` category stores names and one-based references to unfold-rule records in the same PmApp segment. A single entry selects one rule by name and ordinal. The decoder uses that rule's decimal expression as the document K-factor. An unfold rule can also state its bend allowance as an equation or as a bend-table file name; such an expression text is not a decimal number. An active rule whose expression is not decimal gives no K-factor: the sheet-metal rules keep no bend allowance, and the decoder reports `feature.sheet-metal-unfold-factor-native` once per document. In the known sheet-metal parts, each part selects one rule, and the selected rule expressions are decimal: `0.440 ul`, `0.3`, and `0.5`. The style's PmDc segment can hold one `KFactor` parameter, in style versions 19 and 23. Its value equals the active rule K-factor. Styles of versions 19, 20, 29, and 31 can have no `KFactor` parameter; the styles whose rule K-factor differs from `0.440 ul` have none. A `KFactor` value that differs from the active rule K-factor, or that is not a unitless real, leaves that style's sheet-metal rule without a bend allowance and reports `feature.sheet-metal-style-factor-conflict` for each such rule. When no active rule resolves in a part with styles, the decoder reports `feature.sheet-metal-unfold-rule-unresolved` once per document. A style whose segment then holds one unitless `KFactor` value takes that value as its K-factor and reports `feature.sheet-metal-style-factor-assumed`; a style whose `KFactor` value is unresolved keeps no bend allowance and reports `feature.sheet-metal-style-factor-conflict`.

**Need.** The style name and radius-side fields require exact byte semantics. Each style requires its unfold-rule join. A category with several entries requires an active-entry rule. Equation and bend-table expression texts require their grammar and their `form` values before they can state a bend allowance. A style `KFactor` value that differs from the active rule K-factor requires the rule that selects the K-factor Inventor applies. A part without an active rule requires a rule that confirms the style `KFactor` value as the applied K-factor.

### DE-18. Contour-flange thickness side

**Question.** Which thickness distributions do other contour plate-side values and attachment modes select?

**Known.** Section 13.5 defines the Right thickness side for plate-side enumeration `(2, 0)` with attachment modes `(9, 1)` and `(9, 4)`.

**Need.** Thickness-side mappings for other plate-side values and attachment-mode pairs.

### DE-19. Unfold and Refold controls

**Question.** Which Unfold and Refold operands state the all-bends selection, the neutral factor, and the source Unfold of a Refold, and what do slot 3, slot 4, and the slot-7 enumeration select?

**Known.** Section 13.5 defines the eight-property Unfold and Refold form. In the known records, slot 3 is Boolean true, the fold list is empty, the fold enumeration is `(5, 1)`, and the bend face collection selects every bend of the body. The Refold record and its operands contain no reference to an Unfold. The reader states no Refold source and reports `feature.sheet-metal-refold-source-unresolved`. The face selectors of the stationary and bend face items store selector state 3. The face-revision join of section 13 admits states 0 and 2, so the reader keeps both face operands as native face-item references.

**Need.** Unfold and Refold records with slot 3 false, a nonempty fold list, another fold enumeration value, and a partial bend selection. A record or join that names the Unfold whose bends a Refold restores, including for several open Unfolds on one body. The face-revision join of state-3 face selectors.

### DE-20. Contour-flange bend position

**Question.** Which contour-attachment operands set the signed setback from the selected input boundary to the bend tangent line?

**Known.** The slot-12 list selects a free boundary of the input sheet through an edge-selector source index and key. The bend tangent line can lie inside the input face at a setback from that boundary.

**Need.** Identify the positioning control and its signed offset rule in terms of the sheet thickness, bend radius, and attachment directions.

### DE-22. Corner seam and relief fields

**Question.** Which fields of the corner control `83ce7786a946cde11ebd99b4fe02afb2` store the seam option (gap, overlap, or no overlap), the overlap side, the corner relief shape, and the relief size?

**Known.** Section 13.5 defines the corner control layout: `control`, `gap`, `size`, `relief_form`, `corner_form`, `secondary_form`, `jacobi_radius`, `value`, and `option`. `gap`, `size`, and `jacobi_radius` reference length parameters. `relief_form` and `secondary_form` reference enumeration type 304 or 501. `corner_form` references enumeration type 8. The record has no ratio or percentage operand. `corner_form` is `(8, 3)` or `(8, 5)`, `value` is 0, `option` is true, and `secondary_form` has value 303. `relief_form` has value 103 in type 304, and value 100, 101, 102, 103, or 106 in type 501. A corner whose source index occurs in generated names changes the body. The other corners leave the body unchanged.

**Need.** Corner designs that admit laser weld, no replacement, intersection, full round, and round with radius relief. Compare the separate seam properties with the flange child corner control. Change the auxiliary length and the controls outside slots 0, 1, 3, 12, 13, and 18 independently.

**Note.** The separate Corner Seam retains its operation as native sheet metal with `feature.corner-seam-native`. Unresolved controls carry `feature.corner-seam-controls-assumed`. The overlap reading uses maximum-gap measurement with `feature.corner-seam-gap-measure-assumed`. The 2016 builder cannot create laser weld relief or a separate gap seam type. No replacement, intersection, full round, and round with radius relief require a corner where those controls are reachable.

### DE-24. Feature class `55dbdf16d3118c9b6000f2b21d6eefb0`

**Question.** Which extrusion operand roles and sheet-metal controls apply to Cut class `55dbdf16d3118c9b6000f2b21d6eefb0`?

**Known.** A feature of this class has a label with one sketch participant. Its feature record has 20 or 34 property slots, and the slot pattern is similar to the extrusion layout. Slot 0 is the part-operation enumeration `(5, 2)`. Slot 6 is the extent enumeration. The compact form uses slot 4 for distance, slot 5 for taper, slot 16 for cut across bends, and slot 18 for cut normal to flat.

**Need.** Parts with this class from at least three distinct designs, with the stored states before and after the feature. Each operand slot requires its role and valid values. The selected profile, depth rule, direction, and any sheet-normal controls require agreement with the stored result. Controlled changes must separate reversed direction and the 34-slot control layout.

**Note.** The decoder applies the extrusion operand reading with `feature.sheet-metal-cut-layout-assumed`. It retains the cut-across-bends and cut-normal-to-flat Booleans in native options and reports `feature.sheet-metal-cut-controls-native` when either is on. A failed operand read retains the native feature with `feature.extrusion-operands-native`.

### DE-26. Zero-distance extrusion Cuts in sheet-metal parts

**Question.** What depth rule does a fixed-distance Cut with a zero slot-4 value specify in a sheet-metal part?

**Known.** The form occurs in parts with a sheet-metal style record. The feature has extrusion class `3111a90cd0118b83000819b00524dc09`, segment major version 19, and 30 property slots. Slot 0 has part-operation type/value `(5, 2)`. Slots 1 and 23 select the same one-member boundary patch. Slot 2 has a nonzero direction vector, zero entity flags, zero parameter, and an absent extension. Slot 3 is true. Slot 4 has model value zero. Slot 5 has model value zero. Slot 6 has extent type/value `(11, 1)`. Slot 7 is false, and slot 29 is null. The decoder retains these features as native operations.

**Need.** At least three distinct designs with stored states before and after the Cut. The profile, active depth parameter or termination rule, sheet-normal relation, and direction require exact joins that reproduce each stored result. Controlled changes must separate a zero depth, an inactive parameter, and a sheet-thickness termination.

**Note.** The decoder reports `feature.extrusion-operands-native` for this form.

### DE-28. DeleteFace healing controls

**Question.** Which heal mode does each pair of slot-1 and slot-2 Boolean values of a DeleteFace feature select?

**Known.** Section 13.7 defines the four slots. The pair of a true slot 1 and a false slot 2 leaves a solid body closed and changes its face count. The pair of two false Booleans removes exactly the selected faces and can leave a sheet. A true slot 2 occurs with a false slot 1.

**Need.** Whether each pair extends the neighbouring faces or fills the opening with a new face. The deleted faces require agreement with the faces of the input and result bodies. The slot-3 ordered body selection requires its operand-or-result ownership and a body-revision join.

**Conflict.** Within the pair of a true slot 1 and a false slot 2, one form loses faces and one form gains a face.

### DE-27. Rectangular-pattern direction from a chain that is not straight

**Question.** Which line and orientation does a cached line chain that is not straight select as a rectangular-pattern direction, and what roles do its record references and shared selection point have?

**Known.** Segment major versions 19 and 23 store a selection-form-4 operand of type `aa7b97a57045795897b51396ffc5d631` as a 261-byte body after the content header. The body starts with `state:i32 = -1`, a record reference, a work-point reference, and `selection_form:u32 = 4`. It continues with four 54-byte line entries. Each entry contains `zero:u16 = 0`, `curve_form:u32 = 23`, `origin:f64[3]`, and `span:f64[3]`. A shared `selection_point:f64[3]`, `line_state:u8 = 1`, and one source reference end the body. Selection form 6 has the same grammar with six entries and a 369-byte body. A chain of any selection form that is not straight is in this item. Every entry of a chain of form 4 or form 6 starts at the end of the previous one, and the chain spans have several directions. The shared tail state is 1. The work-point reference and the source reference resolve in the same segment. A straight chain has a direction in section 13.6. The decoder retains a chain that is not straight as an unresolved native operand. It keeps the pattern Native with `feature.rectangular-pattern-operands-native`.

**Need.** Join the references and selection point to the selected path and its orientation. Check that the path, the instance counts, and the spacing reproduce the stored state after the pattern in at least three distinct designs.

### DE-36. Rectangular-pattern Adjust and Optimized instances

**Question.** What does an adjusted instance's extent terminate on, and does the file store which Optimized instances the application dropped?

**Known.** Slot 2 of a rectangular-pattern record references an integer variable of type `dfd51dbbd1116e72000817bd0663dc09` whose nominal and model words are equal. The Compute option is 0 Identical, 1 Adjust, or 2 Optimized. Adjust recomputes each instance's extents, so where a seed extent ends at a model face an adjusted instance can differ from the translated seed. Optimized copies the seed result and drops an instance that does not fit, with the feature flagged as failed. The neutral linear pattern is the Identical construction. The decoder reads Adjust and Optimized patterns with it and reports `feature.rectangular-pattern-computation-assumed`.

**Need.** For Adjust, the termination reference of each instance extent and a neutral per-instance extent. For Optimized, the record that marks a dropped instance or the failed state, and a neutral form for an omitted instance that the suppression list does not name.

### DE-49. Circular-pattern mode, control byte, tail flags, and turn direction

**Question.** What does the mode value of a circular pattern change, what does its `control` byte state, which tail reference states the direction of the turn, and which tail flags can a valid record set?

**Known.** The mode enumeration of type `2ee62b8bd211dcdb6000a6abc8433cb0` stores `type_value:i16` = 3, `value:u16` = 2 or 3, and from zero to three u32 values, most of them `0xffffffff`. The stored copies of a pattern do not separate value 2 from value 3, and neither value changes the count, the step, or the axis of the run. `control` is 0 in the decoded form and 1 in a variant whose tail holds fewer Booleans and whose tail references sit at other positions; the tail fields of that variant resolve by type as in the decoded form. A tail Boolean with value true occurs in some records, and its effect on the copies is not established. The copies of a run are evenly spaced about the axis, so the sign of the turn is not visible in their positions.

**Need.** The construction meaning of mode values 2 and 3, the field that `control` = 1 changes, the role of each tail Boolean, and the sign of the turn in a form that survives a rebuild. A record whose mode value is 2 and one whose mode value is 3 in the same part, with the stored copies of each, would separate the two values. A part with a flagged tail whose copies are asymmetric about the seed would settle the flag.

### DE-50. Rectangular-pattern direction controls 1, 2, and 3

**Question.** What do direction controls 1, 2, and 3 of a rectangular-pattern direction select?

**Known.** Section 13.6 states the slot of each control and the meaning of control 0. A pattern whose control 1, 2, or 3 is true does not fit the fixed-spacing construction this decoder states, so it stays native with `feature.rectangular-pattern-operands-native`. Where such a pattern carries one extra copy per place, its stored solid places the copies one stored spacing apart, so the spacing is the step between neighbours in that case.

**Need.** The reference each control selects, and a stored-solid check that the copies follow from it, over at least three distinct designs and two releases.

### DE-51. Parameter-driven instance counts

**Question.** How does a neutral linear pattern bind a count that a parameter drives?

**Known.** Section 13.6 defines the count binding record. A direction count whose integer variable a binding record references is driven by a parameter of type `264d8790d011f8d10008cabc0663dc09`. Such a parameter is dimensionless, its model value equals the count, and its identity is stable. The neutral count dimension binds a parameter of integer kind, and this decoder states every Inventor parameter as a quantity, so the count is stated as its value and the parameter identity is retained as the native option `inventor:count-parameter`.

**Need.** A neutral statement that a count dimension may bind a dimensionless quantity whose value is integral, or a parameter kind that a count admits. Then state the count as that parameter and drop the native option.

### DE-54. Loft construction controls beyond the positional form

**Question.** What do the loft construction controls state: the mapped-point record of slot 8 and how its points pair, the area-loft records of slots 11 and 12 under slot-10 value 2, the section conditions with enumeration values 1 and 2, and the closed-loop Boolean of slot 9 on a solid loft?

**Known.** Section 13.2 defines the partial loft form that retains these controls. Slot 8 selects a mapped-point list of type `f0fcb104d611ef62d3973aad7f7bbf66` whose members are mapped-point records of type `c08ef7cdd6116889bef147ad7f458282`; the decoder reads both records, retains each member with its curve reference and endpoint selector, and charges `feature.loft-point-map-pairing-unresolved` because how the members pair across the sections is unresolved. A slot-8 record in any other form keeps the operand native with `feature.loft-point-map-native`. On a loft with more than two sections, the members can hold one point per section in section order, and those points can lie on one iso-line of the stored side surface; whether the member list always groups into per-section runs in that order is not established. Slot-10 value 1 with one slot-7 entry reads as a centre line, and slot-10 value 0 with a set slot 7 reads as guide rails; an entry whose record states a sketch wire resolves to the whole sketch curves its keyed wire runs along in one consumed sketch, and an entry that joins no sketch curve stays unread with `feature.loft-centerline-native` and `feature.loft-guide-rails-native`. A resolved rail or centre line keeps its effect on the lofted surface unresolved with `feature.loft-guide-rails-effect-unresolved` and `feature.loft-centerline-effect-unresolved`. A true slot-9 Boolean reads as a closed loop that joins the last section to the first, with `feature.loft-closed-loop-assumed`; a generated side surface of such a loft can store a closed layout closure over its whole interval, which supports the reading, but other lofts with the Boolean set store only open closures in the final model, so the loss stays. The full geometric admission still refuses a section list longer than two sections; the side tags of such a loft carry one group per section in loft order under both naming carriers, and a cap tag names an end section, but no admitted form checks them. Section conditions with enumeration values 1 and 2 stay native with `feature.loft-section-condition-native`; value 1 occurs on the middle sections of multi-section lofts and on end sections of two-section join lofts, and value 2 is rare.

**Need.** Save a solid loft with a closed loop, then with one mapped point on each section, then as an area loft, and compare each operand record with the stored solid. Save a loft whose sections take condition 1 and condition 2 separately with the weight and angle held constant, and compare the side faces at those sections. Save a loft with three or more free sections and no other unread control, and extend the result-face proof to check its side tags against the section order.

### DE-37. Feature-label class `0009faf4d1110b2e60008eb801f31bb0` family and operands

**Question.** Which construction does feature-label class `0009faf4d1110b2e60008eb801f31bb0` record, and which of its 21 property slots hold its faces, pull direction, fixed geometry, and draft angle?

**Known.** `inventor.md` §13 defines the class's 21-slot record form. Every feature of the class that this evidence holds carries the default label stem `FaceDraft`. The decoder states a part feature of the class whose record has that form as an unresolved draft operation and reports `feature.class-family-assumed`; a record in another form stays native with `feature.native-class-unrecognized`.

**Need.** A read construction grammar that names the family and assigns the face, direction, fixed-geometry, and angle slots.

### DE-25. Extrusion draft sense and neutral plane

**Question.** Which angle sign narrows the outer boundary, and which plane keeps the profile cross-section for each drafted extent form?

**Known.** Section 13 defines slot 5 as the forward taper angle and slot 28 as the opposite-side taper angle. Both parameters use radians. The v11 operation retains a drafted extrusion as native operands and reports `feature.design-operation-native`.

**Need.** Controlled positive and negative taper settings, with profile and result cross-sections, for profile-plane and from-plane origins and each extent form.

### DE-32. Plate-and-bend face plate without relief, transition, corner, and plate-control records

**Question.** What relief, transition, and corner values does a 17-property attached plate state when its slots 9, 10, 11, and 13 are null and slot 5 holds the joined-edge collection?

**Known.** The form has the attachment control in slot 4, a one-item edge collection in slot 5, a nonempty edge collection in slot 7, an empty feature-dimension list in slot 8, and null slots 6, 9 through 14. Slot 2 holds the plate-side enumeration `(2, 1)`, selecting thickness against the consumed sketch normal. The plate and bend values of section 13.5 take their relief, transition, and corner values from the records of slots 9, 10, and 11, which this form lacks.

**Need.** A design that sets the relief, transition, and corner values of a plate-and-bend face record away from the document-style defaults, with the stored plate and bend records, shows whether null slots select the style values.

### DE-29. Bend with a result collection of its own

**Question.** How does the 11-property bend relate to its plate when slot 9 is not the plate result collection and slot 8 holds the scalar 0 with state 1?

**Known.** The bend has the 11-property layout and slot 10 is a Boolean. Slot 9 is an object collection that differs from plate slot 15, which is also an object collection. Plate slot 16 is an enumeration. Bend slots 0, 2, 3, 4, and 7 are the plate references of section 13.5.

**Need.** A design with such a bend and the stored members of both collections shows which result each collection holds and whether the scalar 0 form changes the bend construction.

### DE-30. Joined edge of a plate without a stored attachment

**Question.** What joins a plate with null slots 5 and 12 to the existing sheet?

**Known.** The plate stores an attachment control in slot 4. The 15-property form stores its result body in slot 6. No record of the plate, its bend, or its face record names the joined edge. The generator array of the selector of a later plate's joined edge can name this plate record.

**Need.** A design whose plate without a stored attachment joins an edge, with the stored records that select that edge.

### DR-1072. Extrusion To Next terminator

**Question.** Does a slot-24 terminator that is not in the feature's slot-26 result collection select the body the feature acts on, or another body, and which slot holds the terminator of a second side of extent 4?

**Known.** Slot 24 of an extrusion of extent 4 holds a body-selection list with one reference to a surface-body record, and slot 24 is null for extents 1 and 5. A wrapper outside the result collection is held by no collection of any feature. Only the wrapper of the current body links to a kernel body, so the wrapper of an earlier history state resolves to no body. The decoder states `ToFirst` when slot 24 is null or its reference is in the result collection, and `Unresolved` for any other terminator and for a second side of extent 4, so the CADIR v11 design layer states an `Extrude` with `Limit::Unread` for that side and one `feature.design-operation-native` loss names the feature. The decoder states the members of the result collection as the bodies a cut, join, or intersection changes. A terminator outside that collection is not stated as a target, because no rule joins it to a body of the input state.

**Need.** The decoder states a first-face end only on the body the feature acts on, and states another body as a target. It needs a rule that joins an earlier-state wrapper to the body it replaced.

### DR-1192. Hole extent 4

**Question.** Does a hole of extent 4 end on the first face along the bore axis, or does it leave the next material region?

**Known.** An extrusion of extent 4 ends on the first face along its travel. A hole stores the same extent code in slot 9. The hole decoder states `ThroughNext`, which has no CADIR v11 limit, so the design layer states a `Hole` with no extent, marked, and one loss names the feature. The hole record has no terminator slot that the decoder reads.

**Need.** A hole of extent 4 needs one end rule before the decoder states `ToFirst` for it.

### DE-31. Stitch Surface operands and controls

**Question.** Which body records of the state before a Stitch Surface (feature-label class `608ba39ed6117473279943ad7fbe0b63`) do the operand wrappers select, and what do the slot-3 Boolean, the slot-5 Boolean, the slot-4 parameter and its unit, and the outline value 2 or 4 control?

**Known.** Section 13.12 gives the six-slot form. The state after the feature has one body key that the state before lacks, and no body key of the state before is absent after it, so the operand wrappers select no body that leaves the model. Slot 3 is true and slot 5 is false when the operand collection has two wrappers. Slot 4 is a parameter record with a positive model value and an unresolved unit.

**Need.** The kernel-entity link of each operand wrapper, joined to a body key of the state before the feature, with the faces of those bodies and of the new body. Features whose slot 3 or slot 5 has the other value, features whose slot-4 value differs from the largest gap that the stitch closes, a Stitch Surface whose slot-4 parameter has a resolved unit, and a pair of features that differ only in their outline value.

### DE-33. Selector qualifier word in PmDc segment versions 15 and 18

**Question.** Do the direct edge selector, the face naming selector, and the direct face selector of PmDc segment major versions 15 and 18 store the `qualifier` word between `topology` and `naming_form`?

**Known.** Segment major versions 16, 17, 19, 20, and 21 store no `qualifier` word. Segment major versions 22, 23, 25, and 28 through 31 store it. The decoder reads the qualifier in versions 15 and 18, so a selector of these versions without the word does not parse and its edge or face selection stays native.

**Need.** Each of these versions requires its selector prefix before its edge and face operands join the construction-history archive.

### DE-34. PmDc record fields of segment major versions 10 and 13

**Question.** Which fields do the PmDc record types outside the class-offset table of section 12 add or omit in segment major versions 10 and 13, after their class-offset words are removed?

**Known.** Section 12 lists the types whose payloads without class-offset words have the segment-major-15 layout, and it states their changed fields: parameters, Booleans, value expressions, RDx variables, base units, planar sketches, entity-style links, fillet edge sets, feature parameter dimensions, the segment-major-10 model root, and the extent and hole-form enumeration type values. The extrusion, hole, edge-fillet, chamfer, and revolve vectors store a body reference in place of the result collection. A segment-major-10 revolve stores a `9f8f2a40d21120e66000aaabc8433cb0` Boolean in slot 5, where later versions store a control enumeration; a full revolution does not depend on it. In segment major version 10, the polygon-control constraint `845c3bbfd2112ae960004bb38932edb0` stores words at offsets 6, 18, 30, 38, 46, and 50. A segment-major-10 planar sketch can name members of types `013cbb1fd2114d68a0009e9a3c3aa076` and `7f341025ae4a79961d9047869d5f4e48`, which have no grammar in this specification. A segment-major-10 solid loft stores ten slots: slot 0 selects a record of a type that has no class-offset row, slot 1 selects the part-operation enumeration, and slot 4 selects the body-reference record. Section 12 states the ten property slots of segment-major-13 feature label class `07bf96d3344d4745cb00a48531198cd7`; the parameter roles, Boolean meanings, and operation remain unresolved.

**Need.** Save a segment-major-10 fixed-angle revolve in each direction with the profile, axis, and angle held constant; compare the slot-5 Boolean and the swept body. Save a regular polygon at segment major versions 10 and 15 with equal vertex counts and constraint controls; compare the polygon-control payload after removal of the class-offset words. Add and remove each sketch member type separately and compare the member list, record references, and sketch geometry. Save a segment-major-10 solid loft with two sections, then change one section and one end condition separately; compare its slot-0 record, section references, controls, and result body. Save a segment-major-13 feature of class `07bf96d3344d4745cb00a48531198cd7`, then change its angle and direction separately; compare the property vector and result surfaces.

### DE-35. Work-plane trim side across segment versions

**Question.** Does the work-plane trim retained-side rule stay the same outside the settled segment-version and Boolean pairs?

**Known.** The ten-slot work-plane trim operand grammar identifies a plane, a persistent target wrapper, and a side Boolean independently of the segment major version. In the settled pairs, true retains the forward side and false retains the reverse side of the plane normal. For other pairs, the decoder applies that rule and reports `feature.split-plane-side-assumed`. The target wrapper also identifies the modified result body.

**Need.** Save a body trimmed by the same oriented work plane with each side selected in each segment version. Compare the work-plane frame, side Boolean, and retained body against the settled pairs.

### DE-47. Selected-face Split controls across segment versions

**Question.** Do the selected-face Split Boolean controls retain every resulting face region outside segment major version 19?

**Known.** Section 13.3 defines the ten-slot selected-face operand grammar, the work-plane or sketch-curve tool, the native face selector, and the persistent result-body wrapper. In segment major version 19, both values of the side control retain every resulting face region. For the same operand grammar in other segment versions, the decoder applies that reading and reports `feature.split-face-controls-assumed`. Historical face selectors remain native with `feature.split-face-selection-native`.

**Need.** Save a body with a work-plane split of one selected face in each segment version. Change each Boolean separately with the face selection and plane held constant. Compare the selected face regions and result-body wrapper.

### DE-52. `value_type` word of a numeric expression record

**Question.** What does the `value_type:u16` word of a numeric expression record state?

**Known.** The word follows `value:f64` and precedes a current-version `value_state:u32`. Values 0, 1, 2, 3, 4, 6, 8, 14, and `0xffff` occur, and 0 is the common value. The word does not state a count of decimals: numbers of the degree base unit carry 1 with a whole-degree value. It changes neither a parameter's model value nor the text of the literal it belongs to.

**Need.** Save a part with one parameter whose formula is one number. Change only the unit the number is typed in between saves, and then only the displayed decimal count of the same value. Compare the word with the number's unit definition and with the text the program shows.

### DE-53. Extent-12 start record that is not a plane, and its slot-30 Boolean

**Question.** How does an extent-12 side start and end when its start record is not a plane, and what does the Boolean in slot 30 state?

**Known.** An extent-12 side starts at the work plane in slot 8 or at the model face of the termination flag in slot 10 and the plane surface in slot 17, and runs the slot-4 length along the travel direction of slot 2 with the slot-3 reversal. The reader resolves a start record only through a work plane or a form-25 plane surface; a start record of another surface form leaves the extent unread. A Boolean in slot 30 occurs on extent-12 records only. Its construction meaning is not established: it is true and false on records that start at a stored face or at a work plane under either slot-3 value, so it states neither the start form nor the polarity. The reader charges `feature.extrusion-start-control-unread` once per extent-12 record.

**Need.** Save an extent-12 side whose start face is a curved face, and the same body with slot 30 set to each value, then compare the walls of the stored solid. The start face of such a side would also show whether its offset follows the sketch normal.

## 5. Adjacent envelopes

### EN-01. Other CFB and RSe versions

**Question.** Which RSe schema, metadata, record-trailer, and carrier variants accompany CFB version 4 or metadata versions other than 8?

**Known.** The compound reader admits valid CFB version 3 and 4 containers, and a DIFAT chain terminated by FREESECT only at its exact FAT-implied count. FREESECT terminators on directory, mini-FAT, and stream chains have not been observed. The Inventor semantic envelope is schema 31 and metadata version 8. Those grammars are applied to every document, whatever it declares; a declaration outside them leaves the document dialect-unverified. Database schemas 26 and 30 with metadata versions 5 and 7 have their own framed registry and metadata forms; RS-06 holds the intermediate schemas.

**Need.** Each governing variant requires a separate finite support envelope.

### EN-02. Presentation documents

**Question.** Which segment families and records define IPN document semantics?

**Known.** Property metadata can name presentation documents.

**Need.** Presentation records require exact layouts and graph joins.

## 6. Drawing documents

### DI-01. Untyped drawing record classes

**Question.** What are the payload layout and drawing role of each drawing record class that has no typed form in section 15?

**Known.** RSe framing supplies each record's type identifier and exact payload boundary. The registry type of the owning segment gives its drawing family. Records of untyped classes are retained as native RSe records.

**Need.** Each class requires its byte grammar, its reference address spaces, and its semantic role.

### DI-02. Sheet paper and drawing-view placement

**Question.** Which fields give the sheet paper size and orientation, and each drawing view's placement, scale, orientation, and label?

**Known.** The sheet record stores a counted label, six property references, `controls:bytes[24]`, and the view-reference lists. The drawing view stores nineteen ordered operand references, `word:u16`, `values:u32[2]`, counted text, and an opaque tail.

**Need.** Each of these values requires its field, unit, and coordinate frame.

### DI-03. Cached drawing-view geometry

**Question.** Which sheet-cache records store the 2D curves of a drawing view, and what are their curve forms and coordinate frame?

**Known.** The cached-view record selects one drawing-view record through metadata sections 10, 8, and 7. The other sheet-cache and sheet-display classes are untyped.

**Need.** Curve records require exact layouts, their owning view, and their frame relative to the sheet.

### DI-04. Drawing dimensions

**Question.** Which records store drawing dimensions, and how do they encode the dimension kind, value, text, and attachment geometry?

**Known.** No dimension record class is typed.

**Need.** Dimension records require exact layouts and joins to the views and curves they annotate.

### DI-05. Title block and border

**Question.** Which records store the sheet border, the title block, and their text?

**Known.** The six sheet property references select one fixed class. Its role is not established.

**Need.** Border and title-block records require exact layouts and their text fields.

### DI-06. Drawing external-reference words

**Question.** How do the nonzero high words in metadata section 10 select their reference address space, and how do the section-9 forms contribute to revision counts?

**Known.** Section 9 has a u16 key, a u8 tag, and a tag-sized payload. Tags 1 and 2 have sixteen-byte payloads. Tag 3 has an eight-byte payload. Section 10 has eight-byte entries. A cached-view reference uses the zero-high-word, zero-key-extension form to select one drawing-view definition.

**Need.** Each additional form requires an exact target and count rule.

### DI-07. Drawing UFRx reference suffix

**Question.** What is the schema-12 drawing suffix grammar, and which identities join its document references to the RSe view definitions?

**Known.** The `UFRxDoc` prefix supplies schema and section versions, counted document text, and representation fields. The drawing view stores counted document-location text. The sheet supplies the main and alternate view-reference lists.

**Need.** The suffix fields require exact boundaries, reference encodings, and identity joins.

## 7. Evidence

### EV-01. Real-carrier golden fixtures

**Question.** Which committed golden input exercises real-carrier byte layouts?

**Known.** The Inventor goldens check two synthetic inputs, `structural` and `primary`, over the inspect and decode branches. The repository holds no `.ipt` or `.iam` fixture. The recorded Inventor evaluation covers 142 real files, whose bytes stay with the evaluator.

**Need.** Golden coverage stays limited to constructed declarations until a committed fixture carries observed real-carrier layouts. Real-carrier behavior needs such a fixture to prove it.

## 8. Solid Bend Part

### DR-1244. Solid Bend Part controls and oriented regions

**Question.** What do Boolean slots 4, 6 and 7 control, and how do the line selection and side define the bend plane and fixed region?

**Known.** The ten-slot solid Bend Part vector has a boundary patch in slot 0, radius in slot 1, angle in slot 2 or arc length in slot 3, side in slot 5, body selection in slot 8, and dimensions in slot 9. Slots 4 and 6 are false; slot 7 is true. Side false selects positive and true selects negative. The boundary patch contains a profile selection of type `3b2477a4d1118f96000826bd0663dc09`. The body selection contains a surface-body wrapper. The size-mode selector is the null pattern of slots 2 and 3.

**Need.** Save a solid bend with each remaining control changed separately. Reverse the sketch line and sketch plane separately. Compare the property vector, profile entity link and fixed material region. Vary the radius reference surface independently.

## 9. Work geometry

### DE-55. Work-item definitions

**Question.** How was a browser work plane, work axis, or work point defined (offset from a plane, angle about an axis, through an edge, on a vertex), and which records state the definition?

**Known.** Section 13.1 defines the history position of a work item, its stored value, and the construction inputs its label lists. A work-item record holds only its resolved value: after the content header it stores entity flags, zero u32 values, an optional `0x203` word, and the geometry, and its reference lists are empty. The upper half of the entity flags marks an origin-folder item and no other work item (section 13). Content-header flag bit `0x4000` is read as the shown state of the item and charged `feature.work-item-shown-assumed`. The definition itself, the offset value, angle, edge, or vertex that the item follows, is not read: no record that states it is identified, and a work item whose label lists no work geometry states no input at all.

**Need.** Save one part with a work plane offset from a plane by a parameter, a work axis through a circular edge, and a work point on a vertex, each defined twice with different inputs. Compare the records of the two saves to identify any record that states the definition and its grammar; the work-item records themselves hold only the resolved value. Then state each item as a construction on its inputs instead of a fixed value.

## 10. Parameter records

### DE-56. Text parameter records

**Question.** Does the record layout read for a text parameter hold in every segment major version, what does the u32 word between the name and the text state, and does a parameter table list a text parameter in its member list and name map?

**Known.** A record of type `25b16783d011f8d10008cabc0663dc09` is read as the content header of section 12, a counted UTF-16LE name, a u32 flag, and a counted UTF-16LE text, and transfers with the kind `text` under the owner its parameter table establishes, the same rule as a numeric parameter. The reading rests on the record layout only and is charged `parameter.text-layout-assumed`. No file the decoder was checked against holds a record of this type, so the layout, the flag word, and the table membership are unconfirmed.

**Need.** A part that holds a text parameter, saved in two releases with only the text changed between saves. Compare the record bytes, the flag word, and the parameter table member list and name map to confirm the layout and the ownership rule.

### DE-57. Parameter kind from use

**Question.** Does a parameter whose unit record is plain take its kind from its use, as an angle where it drives an angle dimension, an extrusion taper, or a revolve angle?

**Known.** Every angle-dimension constraint use the decoder read names a parameter whose unit record already gives the angle dimension, and every distance, radius, and diameter constraint use names a parameter whose unit record gives the length dimension. No constraint use with a plain unit occurred. Feature property uses were not checked.

**Need.** A part with a parameter whose unit record is plain that drives an angle dimension, an extrusion taper (property 5), or a revolve angle (property 4), to settle whether the kind comes from the use.

### DE-58. A step that only divides faces

**Question.** Does a step that changes the records of a part solid without removing a face or point record only divide faces, leaving every surface outline as it was, or does it change the shape?

**Known.** Section 13.10 classifies the step of a joined feature from the records it touched and states the class on a feature that stays native as the option `inventor:step_effect`. A step that touched the records of a part solid without making or removing a part-solid body and without deleting a record of a part solid is stated `changes-solid`: the reader runs no outline test, so a step that only divides faces is not separated from a step that changes the shape. Every such step the decoder was checked against changed the face count, the bounding box, or the surface and curve values of a part solid.

**Need.** A part with a Split that divides faces with a face collection, saved before and after the split. Compare the surface and curve records a part solid reaches before and after the step: a division keeps every surface and curve value and adds only face, loop, coedge, edge, vertex, and point records, so an outline test over those values separates it from a change of shape.
