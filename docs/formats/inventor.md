# Autodesk Inventor IPT/IAM/IDW/IPN

This specification defines the byte semantics of the supported Autodesk Inventor document envelope. Multi-byte integers are little-endian unless a section states otherwise.

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/inventor.md`](../layouts/inventor.md), generated from `docs/layouts/inventor.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Compound container

An IPT, IAM, IDW, or IPN document is a Compound File Binary container. The container follows the CFB sector, FAT, DIFAT, mini-FAT, directory, and sibling-tree rules. Standard Inventor documents contain the `RSeStorage` storage. A positive format identification requires `RSeStorage` corroborated by a structurally reached `RSeStorage/RSeSegInfo`, `RSeStorage/RSeDbRevisionInfo`, or `RSeStorage/V<n>/RSeDb` stream (where `<n>` is one or more decimal digits), an Autodesk Inventor root CLSID (`{4D29B490-49B2-11D0-93C3-7E0706000000}` part, `{E60F81E1-49B3-11D0-93C3-7E0706000000}` assembly, `{BBF9FDF1-52DC-11D0-8C04-0800090BE8EC}` drawing, or `{76283A80-50DD-11D3-A7E3-00C04F79D7BC}` presentation), or Inventor-specific property-set or companion drawing/presentation stream markers (`UFRxDoc`, `Design Tracking Properties`, `Inventor Document Summary Information`, `DLDoc`/`Drawing`/`Presentation`/`IPN` streams). Minimal companion `.idw` or `.ipn` containers without `RSeStorage` are also recognized when the root CLSID is the drawing or presentation CLSID and at least one corroborating Inventor property-set or companion stream is present.

The last DIFAT sector's next-sector link is ENDOFCHAIN (`0xfffffffe`). Some Inventor documents store FREESECT (`0xffffffff`) in that link instead. That link is a chain terminator only when the header DIFAT count equals `ceil((fat_count - 109) / (sector_size / 4 - 1))`, the walk visits exactly that many DIFAT sectors, and the walk collects exactly `fat_count` FAT sector identifiers. Such a document decodes and reports `inventor/container.noncanonical` ("CFB DIFAT chain ended with FREESECT instead of ENDOFCHAIN"). A FREESECT link under any other count, an empty DIFAT whose start is not ENDOFCHAIN, and a FREESECT terminator on any FAT chain are malformed.

The database storage-band number `<n>` and the database schema are independent values. A segment stream is a direct child of `RSeStorage` or a child of an `RSeStorage/V<n>` band storage. An `M<token>` metadata stream and a `B<token>` bulk stream are one segment pair only when both are children of the same storage and their nonempty `<token>` suffixes are byte-equal. A database of schema 26 keeps its segment streams and its `RSeDbRevisionInfo` stream in the band storage that holds its `RSeDb` stream. Schemas 29, 30, and 31 keep them as direct children of `RSeStorage`. A stream in a band storage whose `RSeDb` stream does not declare schema 26 is not a segment stream. The reader gives up a metadata or bulk stream without a partner as an `rse-metadata` or `rse-bulk` part over the whole stream.

## 2. RSe database and indexes

An `RSeDb` stream starts with a 16-byte database identifier, a u32 schema, an 8-byte creation-version tuple, a u64 creation FILETIME, an 8-byte save-version tuple, a u64 save FILETIME, and a u32-counted UTF-16LE note. A version tuple contains `revision`, `minor`, `major`, and five state bytes. The schema selects the registry grammar. In schemas 29, 30, and 31, the stream ends after the note.

In schema 26, the band extension follows the note and the stream ends after it:

```text
first_version    version tuple
first_value      u64
second_version   version tuple
second_filetime  u64
revision_id      bytes[16]
state            u16
values           u32[2]
label            u32-counted UTF-16LE
label_state      u64
path             u32-counted UTF-16LE
path_state       u32[2] = [1, 0]
references       reference entries
end_index        u32 = 0
closing_value    u32 = 0
registry         segment registry
```

`label` is a decimal number, and `path` is the path of the document. The reference table lists the external databases that the document references. Each reference entry is:

```text
index            u32
database_id      bytes[16]
path             u32-counted UTF-16LE
label            u32-counted UTF-16LE
state            bytes[16]
name             u32-counted UTF-16LE
values           u32[3]
```

`index` is not zero. The entries store the indexes 1 through n in order, and `end_index` ends the table. Both `values` of the extension header equal n + 1. `database_id` is the 16-byte identifier at the start of the `RSeDb` stream of the referenced document, `path` is the path of that document, `label` is a decimal number, and `name` is the file name of that document. A part stores no reference entry. The registry in the extension has the registry grammar below. A schema-26 document has no `RSeStorage/RSeSegInfo` stream.

`RSeStorage/RSeSegInfo` contains the segment registry of schemas 29, 30, and 31. The registry starts with a u32 segment count. Each registry entry contains counted UTF-16LE display and type names, segment and revision identifiers, state words, an 8-byte version tuple, object records, and node records. The last object record's u32 node count stores the number of node records plus one; a stored zero, like an entry without object records, is followed by no node records. A node record contains a u32 index, two i16 segment-list indexes, `value_count` u16 values, and a u16 number. `value_count` is 4 in schemas 26 and 29 and 6 in schemas 30 and 31. Two u16 registry state values follow the entries. Two key lists follow the state values. Each list is a u32 count and that many keys. A key is a u32-counted UTF-16LE class name in schemas 26, 29, and 30 and a 16-byte identifier in schema 31. The registry ends after the second list. A segment metadata identifier resolves to exactly one registry entry. The registry type name selects the segment family.

`RSeStorage/RSeDbRevisionInfo` starts with u32 version 3 and a u32 record count. Each record contains a 16-byte identifier, u32 flags, and a u16 kind. Kind `0xffff` is followed by a one-byte selector and an 8-byte value when the selector is nonzero or a 16-byte value when it is zero. Other kinds have no value payload. The stream ends after the declared records.

## 3. RSe metadata stream

An `M<token>` stream starts with a u32 byte count and that many UTF-8 marker bytes. The markers are `RSe Meta Stream Version 5`, `RSe Meta Stream Version 6`, `RSe Meta Stream Version 7`, and `RSe Meta Stream Version 8`. The marker is followed by a u16 version equal to the marker digit, eight u16 header values, a u32-counted UTF-16LE display name, a 16-byte segment identifier, three u32 state words, two u32-counted UTF-8 timestamp strings, and a one-byte body form. In versions 5 and 6, a u32 value precedes each timestamp string. Header values 4 through 7 contain the version tuple of the segment's registry entry. The body form selects compression: method 1 is zlib and method 2 is Zstandard. Other methods are invalid. The compressed body occupies the remainder of the stream. Method 1 contains one complete zlib member with no trailing bytes. Method 2 contains one complete Zstandard frame with no trailing bytes. Concatenated frames and skippable frames are invalid. Truncated frames are invalid.

The inflated body starts with seven u16 values and contains 11 sections plus a terminal 16-byte identifier. Sections 1 through 4 use a forward counted frame:

```text
count u32
items[count]
span u32
```

`span` equals `4 + count * item_size`. Section 1 items are 4-byte block descriptors. Bit 31 states that the corresponding bulk block is stored; bits 0 through 30 give its payload length. Section 2 items are 10 bytes. Section 3 items are 28 bytes. Section 4 items are 28-byte type descriptors. A type descriptor contains a 16-byte type identifier and two `(u16, u32)` field pairs. The section 4 count is not limited to 256; a record selector addresses descriptors at index 256 and later through its page ([§4](#4-rse-bulk-stream-and-records)).

Sections 5 through 11 use backward framing. The eight bytes before a section payload contain a u32 span to the previous payload and a u32 discriminator. The section chain joins the section 4 footer exactly. The reverse-section header stores `previous_span:u32` followed by `discriminator:u32`. Layout: [metadata reverse header](../layouts/inventor.md#meta_reverse_header). The previous span includes the preceding discriminator and payload. Section 11 has a 72-byte payload. The 16-byte terminal identifier follows section 11.

Section 5 stores little-endian u16 indexes into the section 4 type table of the same segment. Each index is less than the type count. The indexes exhaust the payload. Every index from 0 through one less than the type count occurs at least once. The discriminator is one little-endian u32. Its low 16 bits and its high 16 bits are indexes into that type table. The discriminator is not a count of indexes. Which two indexes it stores, and what a repeated index represents, remain open (RS-02). A section 5 payload that is not this sequence keeps its exact bytes.

Section 6 stores discriminator 1 and a bounded payload. Its item boundaries remain open (RS-02). The reader keeps the exact payload bytes.

Section 9 is a counted sequence of tagged reference entries. Each entry starts with `key:u16` and `tag:u8`. Tags 1 and 2 carry a 16-byte identifier. Tag 3 carries two u32 values. Entries have no padding, and the sequence exhausts the section payload. A section-9 payload that is not a complete tagged sequence, and whose length is the count times 19 bytes, keeps its entries untyped.

In segment major version 10, the long section-7 form stores the discriminator's number of variable-length entries. Each entry starts with a 48-byte prefix of three 16-byte identifiers in stored order. A u32-counted UTF-16LE path follows the prefix, then two u32 state values, a u32-counted UTF-16LE name, and three u32 values. An empty string has a zero count. The entries exhaust the section payload.

## 4. RSe bulk stream and records

A `B<token>` stream starts with a 16-byte prefix and a u16 form. The low byte at offset 16 is the envelope value. The high byte at offset 17 is the compression method: 1 is zlib and 2 is Zstandard. Other methods are invalid. The compressed body starts at offset 18 and occupies the remainder. Its compression framing follows section 3. The prefix and full u16 form are retained as envelope values; they do not select a segment by themselves.

Each stored section-1 block descriptor frames one record in block order. A record contains:

```text
selector u32
payload bytes[block.payload_len]
trailing_payload_len u32
versioned_trailer bytes[]
```

Selector bits 8 through 15 are a page from 1, and bits 16 through 31 are zero. The type index in the section 4 type table is `(page - 1) * 256` plus the selector low byte, so page 1 selects descriptors 0 through 255 and page 2 selects descriptors from 256. `trailing_payload_len` is zero or equals `block.payload_len`. Segment major versions above 18 have an extended trailer. Its presence byte selects an empty trailer or a typed property and reference list. After all records, the expanded stream has a u32 `0xffffffff` marker and a retained trailer. The stream is exhausted exactly.

A record reference selects a record in the same segment. Bit 31 is a reference qualifier, and bits 0 through 30 are a one-based record index. Qualified and unqualified references use the same index arithmetic. Index 0 is null. In segment major versions 15 and below, the index counts the stored records of the segment in block order: index `n` selects the `n`-th record whose block descriptor has the stored bit. A block without the stored bit has no index, and an index above the stored-record count selects no record. In segment major versions 16 and later, the index minus one is the block ordinal of the record. The two rules select the same record when every block of the segment is stored. The segment major version is the major version of the segment's registry entry.

In PmDc and PmBRep segments of major versions 16, 17, 22, 25, and 28, records with type identifier `a5c245062846bbe61da9eda12072ce35` start with this payload prefix:

```text
header_value u32
header_id u16
word_a u32 = 5
word_b u32 = 0x30000002
word_c u32 = 0
zero_values u32[5] = [0, 0, 0, 0, 0]
word_d u32
zero_value u32 = 0
list_marker u16 = 2
list_signature u16 = 0x3000
list_count u32 >= 1
```

Two u32 metadata values and `list_count` ordered pairs `(source_index:u32, name_value:i32)` follow. The last `name_value` is −1. A trailing payload ends the record. Section 13.11 gives the role of these records as name records.

## 5. Active part kernel carrier

The active part kernel carrier is the sole record with type identifier `5c5945f6d5113313100060a6bba647b5` in the sole `PmBRep` segment. The same record type also appears in the `PmDc` segment of a part (a profile kernel carrier) and in the assembly segments of an assembly. The record payload starts with one of two heads, selected by the segment major version of the segment that holds the record.

In segment major versions 10, 11, 12, and 13, the versions whose records store class-offset words (section 12), the carrier head is the class-offset head. Its fields are `header_state:u32`, `header_kind:u16`, `first_class_offset:u32`, `header_value:u32`, `second_class_offset:u32`, and `schema:u32`, in that order. Each class-offset word equals its own payload offset: the first word is 6 and the second word is 14. The kernel bytes start at payload offset 22. The carrier schema is 17 in segment major version 10, 20 in version 11, 24 in version 12, and 30 in version 13. The 16-byte footer contains u32 kernel end, u32 selected key, i32 delta state, and u32 history reference. The kernel end is the payload offset of the footer. The footer has no Boolean byte and no terminator, and it ends at the record boundary. Class-offset carriers keep their class-offset words.

At segment major versions 15 and later the carrier head is the plain head. The record payload starts with u32 header state, u16 header kind, u32 header value, and u32 schema, and the kernel bytes start at payload offset 14. Segment major versions 15 through 22 use a 17-byte footer. Segment major versions 23 and later use an 18-byte footer with one additional zero byte. The footer contains a u32 selected key, a Boolean byte, an i32 delta state, the optional zero byte, a u32 history reference, and u32 `0xffffffff`. The footer ends at the record boundary.

Kernel bytes beginning with `ASM BinaryFile4` or `ASM BinaryFile8` use the ASM header and SAB grammar in [asm.md](asm.md). Kernel bytes beginning with `ACIS BinaryFile` use the 32-bit ACIS header and SAB grammar in [asm.md](asm.md) at every save format. A tolerant coedge in that grammar stores its extension fields after the parameter interval: save formats 218 to 224 end those fields at the record boundary, and save format 225 and later ends them with a terminating LONG zero. Save-format majors 217 and 218 are the verified bands. The `NamingMatching` attribute records of a save-format 21100 kernel can contain the untagged naming block of [asm.md §2.5](asm.md#25-untagged-naming-block). A kernel signature validates the already typed record. It is not a record locator.

The reader gives up a carrier that it cannot read. When the record envelope does not parse, the part is an `rse-record` part over the record payload. When the kernel header or the kernel stream does not decode, the part is a `kernel-carrier` part over the kernel bytes. Each part is in the expanded bulk stream of its segment, and its stub links to the RSe record that frames the carrier. The give-up is the one loss of the carrier's geometry. The loss `geometry.kernel-carrier-not-transferred` records a part whose geometry is not transferred and whose carrier is not given up.

After kernel topology transfer (including assembly changed solids), a spindle torus (minor radius greater than the magnitude of the major radius) receives a `DegenerateTorus` construction when the boundary vertices and interior edge samples of every face on it select the same sheet. Existing constructions are retained. A sample outside its tolerance of both sheets selects the nearer sheet when the other sheet is at least ten times farther, and charges `surface.torus-sheet-assumed`. Faces on different sheets, a face with samples on both sheets, a boundary only at the poles, or an out-of-tolerance sample without a clearly nearer sheet leave the plain torus and charge `surface.torus-sheet-unresolved` with the reason. Ring tori are unchanged. ASM can store a negative major radius, which decodes at its magnitude with a turned parameter chart; sheet selection uses the face boundary geometry rather than the stored sign. The decoded history states (section 13.10) follow the same rule. A state and the current model that hold the same torus and the same sheet state the same construction identity, and a loss that the current model charges is not charged again for a state.

### 5.1 Which stored bodies are the part

The `PmBRep` segment of the active carrier holds one kernel-entity link record (section 13) for each stored body that has a descriptor. The link's `body_reference` selects the carrier record, its `entity_id` is the ASM body key of the body (§13.4, "A body key is scoped to its carrier"), and its `state` byte is the body's kind:

| Kind | Meaning |
| --- | --- |
| 0 | A body of the part's final solid |
| 3 | A stored body that is not part of the final solid: a surface body, a closed mould or construction body, or a source body of a stored-body composite (section 13.9) |

The solid bodies of the part are the kind-0 bodies. A body with a stated kind 0 is closed. A kind-3 body is open, or closed: the geometry states no role that separates a closed kind-3 body from the solid bodies of the part. A body whose record states another kind, a body whose ASM body record states no key, and a body that no such record names have no stated kind.

The neutral model states no role for a body, so the reader keeps every stored body as a body of the model. A kind-3 body that the geometry states as a closed solid charges `topology.body-outside-final-solid`, because no neutral field separates it from the solid bodies of the part.

The reader reads the kind for segment major versions 15 through 31. Segment major versions 10 and 13 store the 27-byte descriptor of KE-06, which the reader does not read, so the parts of those versions state no kind.

## 6. OLE properties and preview

A stream that holds a property set self-identifies through its byte-order mark, section list, and FMTID (see [OLE property sets](property_set.md)). The name of an OLE property-set stream starts with U+0005. The document's summary fields, named properties, and display-unit codes come from a root stream whose name starts with U+0005. A property set stored in another storage stays on its property records and does not supply those fields or those codes. The storage `FBx` holds such a copy of the model-information set: its time-unit property holds an angle code, and its angle-unit property does not hold the document's angle code. Each value retains its type code. A clipboard preview is emitted only when its payload has a recognized image signature.

A dictionary fills each name with zero bytes to a multiple of four, also under
a code page other than 1200. The Windows Summary Information section (FMTID
`F29F85E0-4FF9-1068-AB91-08002B27B3D9`) and the Windows Document Summary
Information section (FMTID `D5CDD502-2E9C-101B-9397-08002B2CF9AE`) do not fill
the names when the section code page is 1252, so the next entry starts on the
byte after the name. A nonzero padding byte leaves the property set unread.

The model-information property set (FMTID `906958bb3eafd31195a900a0c9b6e37a`, stored name `_Private Model Information`) states the document's display units outside the design segment. Its property 8, Length Units, and property 9, Angle Units, hold signed integer codes. The length codes state the centimetre (11268), the millimetre (11269), and the inch (11272); the angle codes state the radian (11278) and the degree (11279). A code no rule maps states no display unit, and the centimetre code is not settled. When multiple sections or properties state conflicting codes for the same unit, the decoder keeps the first code and reports `parameter.display-unit-conflict`. A parameter or expression literal displays in the document's stated unit for its dimension as section 11 states. Properties 10 and 11 hold time and mass unit codes and properties 12 and 13 the length and angle display precisions; the decoder retains them uninterpreted.

The segment registry states the document kind. A summary field takes its text from one FMTID and property id. Inventor Summary Information (FMTID `39de383d8805144cbb3718f4d5dd31c7`) property 2 states the title and property 4 states the author. Design Tracking Properties (FMTID `0f3f85324434d1119e930060b03c1ca6`) property 5 states the part number and property 29 states the description. Inventor Document Summary Information (FMTID `0080f58c66dae64a8ff07b58406fb049`) property 2 states the category, the only property that the root definition holds as the BOM property `Category`. The field takes that text when every nonempty value of the FMTID and id is the same text. When different nonempty values appear, the decoder keeps the first value and counts the disagreement once in `metadata.property-unmapped`. Designer is Design Tracking Properties property 41, Comments is Inventor Summary Information property 6, and Document Type is Design Tracking Properties property 32. Each of those is a named property, also when its name is the name of a summary field, and leaves the summary field unchanged.

Every other nonempty scalar with a dictionary name, or with the built-in name of its FMTID and id, is a source attribute of the root definition under that exact name, with the number, the Boolean, or the text that the property stores. Each different value under one name is one attribute. Material is Design Tracking Properties property 20 and appearance is property 72. Those values, and the other named summary, document-summary, design-tracking, and user-defined values, have no separate product field. A document that is not a part or an assembly has no root definition: the document holds these attributes, and its category counts in `metadata.property-unmapped`. Design Tracking Properties properties 63, 64, and 65 are the flat-pattern width, length, and area as floating-point values in internal centimetres and square centimetres, under the names Flat Pattern Extents Width, Flat Pattern Extents Length, and Flat Pattern Extents Area. Properties 68, 69, and 70 are those extents as text, under the names Flat Pattern Width, Flat Pattern Length, and Flat Pattern Area. When the floating-point values are present and the document states the millimetre or the inch, the text equals those values converted into that display unit, and the area uses the square of that unit.

Property 1 is the code page of its section, property 255 is the property-set name, and property `0x80000000` is the locale. Design Tracking Control (FMTID `30fb61d83631d1119e920060b03c1ca6`) properties 18 and 21 are 16-byte identifiers. Each of these values stays on its property record. A nonempty scalar with no dictionary name and no built-in name counts in `metadata.property-unmapped` when its FMTID and id are outside the section properties and the two identifiers above.

## 7. Protein package

The root `Protein` stream starts with a u32 payload length. Zero length is the complete four-byte empty form. A nonzero length equals the exact remaining byte count, and the remaining bytes are one ZIP archive. ZIP entry names are unique and do not contain absolute, parent, current-directory, empty, NUL, or backslash path components.

The ZIP package, `InstanceProperties.bin` page framing, schemas, and typed property records are specified in [`protein.md`](protein.md). Asset definitions form a catalog. A topology assignment requires a separate typed assignment record.

A schema or instance member that does not read gives up its own `protein-member` part. Other members supply their schema and instance records independently.

## 8. External references

`UFRxDoc` schemas 11 through 15 start with a u16 schema and a u16 section-version count. Schema 9 has the same grammar as schemas 11 through 14, except where this section states a schema-9 form. The section-version table governs optional header fields. When section-version entry 2 is 17, or in the extended form of a schema-15 assembly with original file-name state `0x0100`, each entry of the u32-counted level-of-detail table adds a u16 state and a counted UTF-16LE model-state identifier after its two-byte state, and the header-pair table and the u16 active level-of-detail state are absent. With that state, an assembly with section-version entry 2 equal to 16 stores the extended form. With entry 2 equal to 15 the table can have either form. The u32 model-state count at the end of the header equals the number of table entries, and the reader takes the form that the count agrees with. A count of 0 does not select the extended form. When the count agrees with both forms or with neither, also when both have no entries and the count is 0, or when the stream after the header does not fit the extended form that it agrees with, the reader takes the form with header pairs if the header fits it and the extended form otherwise, and charges `assembly.lod-table-form-assumed`. The exception is a table of one entry whose second state is 0 and whose identifier is empty, with a model-state count of 1: it has the same bytes in both forms, without header pairs and with active state 0, and the reader takes it as the extended form without this loss. The schema-15 representation branch follows the header-pair table with a u16 state, a u16 design-view count, and a u16 representation prefix. Parts and assemblies then store that many design-view entries. Each entry is a counted UTF-16LE name and a counted UTF-16LE kind, and the entries keep the order of the design-view list. Both document kinds continue with a two-u16 secondary LOD state, a counted UTF-16LE active design-view name, and a two-u16 state pair; they omit the older header-version-flags field. The active design-view name selects one entry of the list. Schemas 9 and 11 through 14 store that name at the same position without a design-view list, and it selects a representation record by name as it does for schema 15. Schema 15 then stores a u32 and a u16 header state, one more u32 when section-version entry 2 is 16 or later or when a save from 2023 onward has entry 2 equal to 15, and the u16 invariant 1. A 2022 save with entry 2 equal to 15 omits that u32, though some 2022 saves with entry 2 equal to 15 store a zero u16 between the u16 header state and invariant 1. The model-state table precedes the external-reference table. Each model-state record contains a u8 prefix, counted UTF-16LE name, two-u16 state pair, u32 prefix count, u32 parameter count, the counted parameter records, and a suffix. The suffix starts with a 10-byte head and ends with a 67-byte tail, except that a schema-15 section-version-15 part record whose suffix head starts with little-endian u32 `0x80` stores an 11-byte suffix without the trailing 64-byte version/FILETIME block and two tail bytes. An assembly with section-version entry 2 of 17 or later stores the occurrence-pattern table between them; every other suffix has 77 bytes, except the 11-byte schema-15 section-version-15 `0x80` part suffix noted above. Each parameter record contains a counted UTF-16LE name, u8 tag, u16 kind, u16 state, counted UTF-16LE value, and u16 trailer. In these two extended-table forms, the u32 model-state count includes every model state, and only the first model state has a record. At section-version entry 2 values 16 through 18, a parameter with tag 1 has no value field. The reader expects the field at every other value (open item AS-03).

The occurrence-pattern table starts with a count, and that many patterns follow. A table without patterns is the zero count, and the suffix then has 81 bytes.

```text
pattern_count u32
```

Each pattern starts with these fields, and `source_count` sources follow:

```text
pattern_number u32
extents u32[2]
source_count u32
```

Each source starts with these fields, and `copy_count` copies follow:

```text
source_occurrence_id u32
copy_count u32
```

Each copy is:

```text
state u32
position u32[2]
copy_occurrence_id u32
```

`source_occurrence_id` and `copy_occurrence_id` are `occurrence_id` values of the occurrence table: the pattern repeats the source, and the copy is one of the repeated occurrences, so both instantiate one external reference. The decoder keeps an id that the read occurrence table does not have exactly once, and the loss `assembly.occurrence-pattern-id-unlinked` counts the different ids of this kind. The entry of the document itself and a record of kind 1 are no occurrences here. The decoder also keeps a pattern in which a source and its copies instantiate more than one external reference, and counts it in the loss `assembly.occurrence-pattern-prototype-mismatch`. `position` is the zero-based position of the copy in the grid that `extents` states. A pattern has a source, the source is at position (0, 0) and has one copy at each other position, and a pattern names an occurrence once. The decoder keeps a pattern that does not agree with this, and counts it in the loss `assembly.occurrence-pattern-grid-unmatched`. A copy with a `state` other than 1 is kept and counted in the loss `assembly.occurrence-pattern-state-unattributed`. The counts frame the table. When `pattern_count` is not zero, the decoder also reads the suffix as 81 bytes without a table. It takes that reading when it is the only one, or has more occurrences, or as many and more external references, or when both numbers are equal and the patterns name no occurrence. It then charges `assembly.occurrence-pattern-count-assumed`. A pattern does not change the transfer of the occurrences that it names. The decoder keeps the patterns in the native model-state record as stored, states no component pattern, and counts them in the loss `assembly.occurrence-pattern-native` (open item AS-03). The layout of a pattern is established at section-version entry 2 of 17. The decoder applies it to later values, and counts the patterns that it reads there in the loss `assembly.occurrence-pattern-version-assumed`.

Schemas before 15 store level-of-detail records at the same position, after the u32 LOD count. Each record contains a u8 prefix, counted UTF-16LE name, two-u16 state pair, u32 member count, and the members. A member contains a counted UTF-16LE occurrence key and a u8 kind. Kind 1 has no payload. Kind 2 appends a two-u16 state pair and a counted UTF-16LE level-of-detail name of the referenced subassembly. Other kinds are not implemented. Schemas 9 and 12 through 14 store a zero byte after each member and a zero byte after each record. Schema 11 omits both bytes. The member keys are the decimal form of the occurrence key described below.

The external-reference table contains counted UTF-16LE paths and names, state groups, 16-byte document and database identifiers, a u32 reference identifier, u32 occurrence count, u32 version, and u32 flags. An entry whose `flags` carry bit `0x20` names a member of a part or assembly family, and a counted UTF-16LE family-table row and `member_value u32` follow it: the `reference_id` of the entry of the factory (section 9). The count includes its entry. Section-version entry 4 values of 2 or later add a zero-byte table terminator. Persisted paths remain unresolved. The codec does not open them.

The embedded-reference table follows the external-reference table. It starts with a u32 record count. Each record contains a u32 value, u64 FILETIME, u32 value, an additional u32 value when section-version entry 15 is 7 or later, another u32 value, counted UTF-16LE path, i32 library identifier, counted UTF-16LE library name, u16 state, counted UTF-16LE display name, and eight state bytes. Section-version entry 15 values of 6 or later add a zero-byte table terminator.

The occurrence table follows the embedded-reference table. It starts with a u32 count, and the records follow. A record that does not match the known layout ends the table read, the occurrences before it are kept, the unparsed tail starts at that record, and the decoder reports the loss `assembly.occurrence-record-unread`. Each record starts with:

```text
kind u32
reference_id u32
occurrence_id u32
occurrence_key u32
header_value u32
title_count u32
```

`kind` is 0 or 1, and another value ends the table read. A record of kind 1 stands for a document and not for a component, and has no `AmDc` occurrence record. With a `reference_id` other than 0 it stands for the factory document of an assembly family, in the file of one member of that family; with `reference_id` 0 it stands for the document that stores the table. Such a record has the layout of any other record that stores property sections, followed by a counted UTF-16LE name and a 16-byte identifier. The name of a factory record is the name of the family member and is not empty. The name of the other record can be empty. A name with a control character, an empty member name, or a record of kind 1 without property sections ends the table read. Before section version 28 a record with `reference_id` 0 has none, so kind 1 is not read there with `reference_id` 0. A record of kind 1 that has an `AmDc` occurrence record is read as an occurrence, and counted in the loss `assembly.occurrence-kind-conflict`.

`reference_id` equals the `reference_id` of the external reference that the occurrence instantiates. A `reference_id` of 0 selects no reference by identifier: the occurrence then instantiates the one external reference whose document identifier equals the first-section document identifier of the occurrence, and the external-reference occurrence count includes it. An occurrence with `reference_id` 0 that stores no document identifier instantiates no external reference. A record of kind 0 of this form that is the only entry of its table and has no `AmDc` occurrence record is the entry of the document in an assembly without occurrences. Every other record of kind 0 of this form is an entry whose component the table does not name: no external reference counts it, no component is stated for it, and the loss `assembly.occurrence-without-reference` counts these entries, with or without an `AmDc` occurrence record. `occurrence_id` is the identifier of the occurrence's `AmDc` and `AmGraphics` records. `occurrence_key` is a dense per-document key that level-of-detail members name. `header_value` is the occurrence's instance number among the occurrences of the same component. For every occurrence section version, `title_count` is the code-unit count of the UTF-16LE title that follows, and 0 stores no title. Before section version 28 the header then contains a zero u32 and a u8 marker `0x01`. Section version 20 or later adds a u8 flag whose value is 0 or 1. Section version 21 or later adds one more zero byte. At version 28 or later the header then contains at most eight zero u16 values, u16 marker `0x2080`, and three u32 state words. The first is 0, except that bit 1 of it can be set in a record of kind 1 with `reference_id` 0, and in any record in saves from 2026 onward. The third is 0. The second is 1 or 0. A second word of 1 ends the extended header. A second word of 0 is followed by a no-section trailer, and the record ends there. The trailer contains a u32 member, a zero u16, a u32 marker `0xffffffff`, a counted UTF-16LE text, and a zero u8. That record has no property sections, no settings, and no export section. The member and the text have no settled role.

A property section starts with a u32 section value and a u32 property count. A property contains a Boolean presence byte, a u8 type tag, a u32 value, the repeated type tag, the tag-selected value, and a u32 trailer. In the first property section, tag `0x03` holds the 16-byte document identifier of the component the occurrence instantiates, and tag `0x05` holds the component file name without its directory and extension. In either property section, tag `0x2e` holds a 16-byte identifier.

Before section version 28, the two property sections are present only when `reference_id` is not 0. A link list follows, in the settings layout: a u32 count, then that many records of a counted UTF-16LE name, a 16-byte identifier, and a counted UTF-8 value. A zero u32, a u32 member, and a zero tail follow the list. The tail is two bytes before section version 20 and three bytes from section version 20. The member has no settled role. The record has no export section.

At section version 28 or later, two property sections follow the header of a record that did not end at a no-section trailer. Settings follow as counted UTF-16LE name, 16-byte identifier, and counted UTF-8 value records. The export section contains ten state bytes, version-selected padding, and either an empty count, a `0x00ffffff` or `0xffffffff` sentinel followed by zero u32, or a bounded typed export table. Saves from 2022 onward store no padding after the ten state bytes; they end the export section with a padding byte. Each export entry contains a counted UTF-16LE name, the typed item list, eight state bytes, a u32 linked-name count, that many counted UTF-16LE names of other export entries, and, for saves from 2015 onward, one padding byte. In schema 9, an export entry ends after its eight state bytes: the linked-name count and the linked names are absent. Export item tag `0x1a` carries a 16-byte identifier. Each occurrence record is bounded by exhaustion of these nested counts.

## 9. Assembly records

An `AmDc` record with type identifier `604d8790d011f8d10008cabc0663dc09` stores one assembly occurrence identity. Its payload contains:

```text
header_value u32
header_id u16
next_reference u32
flags u32
flags_extension u32 = 0  from segment major version 28
owner_reference u32
node_index u32
state i32[2]
relation_marker u32 = 0x30000002
relation_count u32 = 0
ordinal_key u32
related_marker u32 = 0x30000002
related_count u32
related_header u32[2] when related_count is nonzero
related_references u32[related_count]
child_reference u32
identity_mode u16 = 0x0200
occurrence_id u32
label counted UTF-16LE = "DCx"
trailer u16 = 1
```

The record ends after the trailer. Identity mode `0x0202` stores `occurrence_id` and one u32 record reference whose high bit is set, and then the record ends. That form stores no label, no trailer, and no version word. The reference is not a stored field. From segment major version 15 to segment major version 27 the fields from header_value through related_count occupy 50 bytes. From segment major version 28 the flags_extension field makes them occupy 54 bytes. Occurrence identifiers are document-local values and are not required to be dense.

Before segment major version 15, assembly records contain u32 version words between their field groups. The version words have fixed values. An occurrence record of these versions contains:

```text
header_value u32
header_id u16
version_word u32 = 6
next_reference u32
flags u32
version_word u32 = 18
owner_reference u32
node_index u32
version_word u32 = 30
state_0 i32
version_words u32[2] = [38, 42]
state_1 i32
relation_marker u32 = 0x30000002
relation_count u32 = 0
version_word u32 = 58
ordinal_key u32
related_marker u32 = 0x30000002
related_count u32
related_header u32[2] when related_count is nonzero
related_references u32[related_count]
child_reference u32
identity_mode u16 = 0x0200
occurrence_id u32
label counted UTF-16LE = "DCx"
trailer u16 = 1
version_word u32 = 18
```

The record ends after the last version word. `state_0` and `state_1` are the two `state` values of the later form.

An `AmGraphics` record with type identifier `a26371cad011b2d30008bfbb21eddc09` or `07d0d0b9d4112d5f6000f8830e73fcb0` stores an assembly placement. Its common payload prefix contains u32 header value, u16 header identifier, u32 owner reference, u32 attribute reference, u8 state, and a compact 4-by-4 transform. The transform can start with optional u32 `0x00000203`, followed by a u16 set mask and a u16 zero mask. The 16 matrix elements use row-major bit positions. A clear zero-mask bit stores an f64 when the set-mask bit is clear and represents `1` when the set-mask bit is set. A set zero-mask bit represents `0` when the set-mask bit is clear and `-1` when the set-mask bit is set. Stored f64 values are finite.

The active placement branch continues with u8 branch, u8 graphics state, u32 occurrence identifier, counted UTF-16LE label `"GRx"`, u16 invariant 1, u32 graphics index, u32 object reference, and the occurrence identifier again. Both occurrence-identifier fields are equal. When the u32 after the first occurrence identifier has its high bit set, that word is a record reference in place of the label and the invariant. The graphics index follows it. That form stores no version word and no graphics offset between the reference and the graphics index. The reference is not a stored field. The remaining branch-specific suffix is retained. A placement joins an occurrence through the exact occurrence identifier.

Before segment major version 15, a placement record adds three version words and a graphics offset. The u32 version word 6 follows the header identifier. The u32 version word 19 follows the u8 state and precedes the transform. After the u16 invariant 1, the active branch stores the u32 version word 18 and a u32 graphics offset before the graphics index. The graphics offset equals the payload offset of the graphics offset field.

The related references of an `AmDc` occurrence are record references (section 4). They select occurrence state records of type `614d8790d011f8d10008cabc0663dc09` in the same segment. A state record starts with:

```text
header_value u32
header_id u16
next_reference u32
flags u32
```

Before segment major version 15, the u32 version word 6 follows `header_id`, and the u32 version word 18 follows `flags`. The remaining bytes of a state record are retained. Flag bit `0x02000000` marks the occurrence as grounded. An occurrence is grounded when a state record that its related references select has this bit set.

The `DesignViewSegment` stores one representation record of type `41a2c29dd211cc99a0002aa976d456c9` for each design-view representation. Its payload starts with:

```text
header_value u32
kind u16
name counted UTF-16LE
list_marker u16 = 2
list_signature u16 = 0x3000
member_count u32
member_metadata u32[2] when member_count is nonzero
member_references u32[member_count]
```

Before segment major version 15, the u32 version word 6 follows `kind`. The remaining bytes of a representation record are retained. The member references are record references (section 4) to records of the same segment. The active representation of an assembly is the one representation record whose name equals the active design-view name of the `UFRxDoc` header. When no representation record or more than one representation record has that name, no representation is active and no occurrence is stated as hidden. The reader then counts the visibility-off records that store the hidden value in the loss `assembly.design-view-unmatched`. Each representation lists its own members, so a visibility-off record that the user makes in one representation is a member of that representation only.

A visibility-off record has type `2123c271d21187a9a0002ea976d456c9`. Its payload starts with:

```text
header_value u32
kind u16
version_word u32 = 6  before segment major version 15
```

A segment that stores the key list inline continues with:

```text
list_marker u16 = 2
list_signature u16 = 0x3000
key_count u32 >= 1
key_metadata u32[2]
occurrence_keys u32[key_count]
```

A segment that stores no key list inline continues with `path_reference u32` instead. `path_reference` is a record reference (section 4) to an occurrence-path record of the same segment. Both forms end with `value u8`. The value 0 hides the occurrence in the view and the value 1 shows it. The remaining bytes of a visibility-off record are retained. A visibility-off record hides an occurrence when the active representation lists it as a member and its value is 0. A key path of one key names the root occurrence whose `occurrence_id` equals that key. A key path of two keys names an occurrence inside an assembly that a root occurrence instantiates: the first key is the `occurrence_id` of the root occurrence, and the second key is an occurrence id of that assembly. A key that names no occurrence of the document hides nothing. A representation that lists no such record leaves the occurrence visible.

An occurrence-path record has type `553a6b21d31123656000f587346bfbb0` and uses the header of a visibility-off record, the inline key list above, and a retained trailer. A segment that stores occurrence-path records keeps no key list in its visibility-off records, and the visibility-off records of every representation that hides a path select that path's record.

A schema-26 assembly has no `UFRxDoc` stream and no `AmDc` occurrence record of type `604d8790d011f8d10008cabc0663dc09`. Its external references are the reference entries of the `RSeDb` band extension (section 2), and its occurrence table is the set of component instance records in the `AmRxSegment` segment. In segment major version 10, an `AmRx` record of type `b712783b6e489f621f97889291c22243` is a component reference record:

```text
header_value u32 = 0
header_id u16
version_word u32 = 6
reference_index u32
state u8
value u32
```

The record ends after `value`. `reference_index` selects the database reference entry with the same `index`. An `AmRx` record of type `bc922723b04480c82c6d528fa117de79` is a component instance record:

```text
header_value u32 = 0
header_id u16
version_word u32 = 6
component u32
state u32 = 0
transform compact 4-by-4 transform
state_bytes bytes[101]
value u32
occurrence_id u32
occurrence_key u32
state_0 u32 = 0
instance_number u32
state_1 u32
state_2 u32 = 0
```

The record ends after `state_2`. `component` is a record reference (section 4) to a component reference record in the same segment. The component instance instantiates the database reference that the selected component reference record names. `occurrence_id` is unique in the document. The `occurrence_key` values of the document are the integers 1 through the instance count. `instance_number` is unique among the instances of one database reference. The compact transform has the form of the `AmGraphics` placement transform and stores the same matrix as the placement of the occurrence. When the document stores no `AmGraphics` placement for a component instance, or several, the reader places the instance by the transform of its own record. The state record joins through the placement, so the suppression and the grounding of such an instance are not known, and the reader counts it in the loss `assembly.instance-state-unlinked`. A placement whose transform is not a finite affine placement also yields to the transform of the instance record.

In segment major version 10, the active branch of an `AmGraphics` placement stores no branch byte, no label, and no repeated occurrence identifier. After the transform, the placement contains:

```text
graphics_index u32
graphics_values u32[2]
object_reference u32
occurrence_id u32
suffix u32
```

The version words of the earlier placement form, 6 after the header identifier and 19 before the transform, are present. A placement joins a component instance through the exact `occurrence_id`. Each component instance of a schema-26 assembly is a root placement of the document that its database reference names. A referenced assembly remains an unresolved external prototype. No `UFRxDoc` header names an active design view, so no component instance is hidden. The visibility-off records of segment major version 10 have a different payload form and are not read; the reader counts them in the loss `assembly.visibility-unread`.

In segment major version 10, the state-record suffix starts with `state_value u32` and `placement_key u32`. The remaining suffix bytes are retained. The `placement_key` equals the `suffix u32` of the occurrence placement. One state record with that key selects the placement. Flag bit `0x02000000` of the selected state record marks its component instance as grounded. Flag bit `0x00000100` marks it as suppressed, with the meaning and the loss of the occurrence state record. Repeated state keys or placement keys select no state.

A `UFRxDoc` occurrence joins the `AmDc` and `AmGraphics` records through `occurrence_id`. It joins its external prototype through `reference_id`: the one external reference with the same `reference_id` is the prototype. Copies of one file keep its document identifier, so the document identifier alone does not select a copy. When the occurrence stores a first-section document identifier, the prototype must store the same document identifier. Otherwise, and when no reference or several references have the `reference_id`, the occurrence is unresolved. The external-reference occurrence count equals the number of joined `UFRxDoc` occurrences plus the number of member references that name the reference as their factory. A member reference names it in `member_value`, the u32 after its family-table row: the value is the `reference_id` of the factory. Bit `0x10` of `flags` is set on the references that a member reference names, and on no other. A member reference whose value names no reference, more than one reference, or another member reference counts for no reference. The reader charges the loss `assembly.family-member-unlinked` for such a member, and for a reference whose bit `0x10` does not agree with the members that name it. That bit does not decide the count: a member also counts for a reference without it, and the loss only names the disagreement. When a record ended the table read, the counts can exceed this sum. The excess, summed over the references, is at most the number of unread table entries. After such an end, the number of `AmDc` occurrences can also be lower than the number that the counts call for, by the excess of the references that allow an occurrence without an `AmDc` record. An assembly stores an `AmDc` occurrence for each `UFRxDoc` occurrence whose external reference is no factory and does not set state bit `0x2000`. An occurrence identity record that no `UFRxDoc` occurrence names has no prototype, no placement, and no hidden state: it stays in the native records and counts in the loss `assembly.occurrence-without-block`. Each occurrence in the current document is a root placement. A referenced assembly remains an unresolved external prototype; its internal occurrences are not inserted into the current document.

A document can list an occurrence that it does not place. No `AmGraphics` placement names such a `UFRxDoc` occurrence, and its `AmDc` occurrence is absent or has an empty related-reference list, so no state record belongs to it. Its external reference is the factory of a member reference, or its first state word has bit `0x2000`. Neither alone identifies such an occurrence, because an occurrence with a placement can join such a reference. In an assembly family, the factory part of a placed member part has no `AmDc` occurrence in the factory document. The decoder does not transfer such an occurrence. When every `AmDc` occurrence and placement record was read, the loss states that no record places it. The factory document in a member document is no such occurrence: its record has kind 1, and no loss is charged for it (section 8).

Inventor placement translations use centimetres. Neutral occurrence translations use millimetres, so the first three elements in matrix column 3 are multiplied by 10. The remaining matrix coefficients are unchanged. Occurrence state record flag bit `0x00000100` marks the occurrence as suppressed. The reader selects the state records of an occurrence through the record references that its occurrence identity record stores, and it states suppression separately from visibility. No stored state of the document confirms the flag against a shape, so the reader charges the loss `assembly.suppression-assumed` for the occurrences it reads as suppressed. A suppressed occurrence without a graphics placement has no neutral transform. An occurrence that the active design-view representation hides has `visible = false`. A grounded occurrence states `grounded = true` in its design record, whether or not it has a placement. An active `UFRxDoc` occurrence without a finite affine graphics placement is not transferred and produces an assembly-placement loss. The reader gives up each occurrence that it does not transfer once, by its occurrence id. An occurrence id that another `UFRxDoc` occurrence transfers is not given up. A later occurrence that repeats the id of an earlier one is counted in the loss `assembly.placement-not-transferred`, because the earlier occurrence transfers that id. An occurrence whose graphics placement records are all given up is dropped with the first of them.

### The assembly's own design records

An `AmDc` record with type identifier `464d8790d011f8d10008cabc0663dc09` is the browser root node of the segment. The decoder reads the browser tree of a segment that has exactly one browser root node and whose root owns exactly one feature label (the label form of section 13.1). The participants of that label are the top level of the assembly's browser tree, in browser order: the origin items, the occurrences, the constraints, the user work geometry, the feature items, and the end marker.

A participant of the root label that is a work-plane, work-axis, or work-point record of the section 13.1 types is the assembly's own work geometry. The decoder emits each as a datum history feature the way section 13.1 states for a part: the stored value in the assembly's coordinates, converted from centimetres to millimetres, with no construction inputs, and the name its label states. A work-geometry record that no label lists — among them the geometry copy a constraint side stores — is not a history node and stays native. The decoder keeps every work-geometry record of the segment, listed or not, in the `am_dc_work_planes`, `am_dc_work_axes`, and `am_dc_work_points` arenas, and a datum's native reference names its record. The first seven work-geometry participants are the origin items when they are, in order, the YZ, XZ, and XY planes through the origin with normals +x, +y, and +z, the X, Y, and Z axes through the origin along +x, +y, and +z, each storing its origin at −1 along its direction with a span of length 2, and the origin point at the origin; their datums carry the native option `inventor:origin_folder`. Every other listed work-geometry record is a user item. A participant after the end-marker record, type `c9961cae4a48b566351280aed197a3d9`, is below the end marker.

A sketch record of the section 12 sketch type `114d8790d011f8d10008cabc0663dc09` in the `AmDc` segment is a sketch of the assembly. The decoder reads it with the part grammars of section 12 at the segment's registry major version, with its entity, constraint, transform, and direction records of the same section 12 types in the same segment, and emits it as a sketch history feature of the assembly with its entities and constraints; the sketch's frame lies in the assembly's coordinates. Each sketch also has a browser-tree node of type `38dcc332d5118db3100010bd891e89b5` in the assembly's label tree; the decoder does not read that node. A face-placement record, type `234d8790d011f8d10008cabc0663dc09`, stores the state content header, a u32, a nullable reference, a reference to the transform record of the sketch it places on a face of a body, a reference to a direction geometry copy, a u16, a reference to a point geometry copy, a u32 zero, a reference to a record of type `56b956d6864c7166ecca48a6c8d59974` whose type-2 list is empty, a further type-2 list, the u32 `0xffffffff`, and a byte. The copies are of the types the assembly constraints paragraph states and store no context reference, so their values lie in the assembly's coordinates: the direction copy's vector is one of the transform's in-plane axes, and the point copy's position is the transform's origin. The record states no occurrence path and no face reference, and the decoder uses only the transform reference; the leading u32, the nullable reference, the u16, the numbers of the further list, and the record of type `56b956d6864c7166ecca48a6c8d59974` are not read. The transform states the sketch's frame in the assembly's coordinates whether or not a face-placement record names it, so the decoder emits a face-placed sketch at its own frame like any other. It does not check that frame against the face, and it charges the loss `assembly.sketch-face-native` for each such sketch: the join from the face to a transferred occurrence is not established, so the face and its occurrence stay in the native records. A face-placement record whose transform reference names no transform of a sketch record of its segment places no known sketch; the loss `assembly.sketch-face-unresolved` counts it. A projection link of the section 12 type whose source edge does not resolve leaves its curve projecting as free geometry under the loss `sketch.projection-source-unresolved` when the sketch is emitted. An `AmDc` segment of major versions 10 through 13 is not read.

A feature item, type `d9c0196bd5116acd10001d97994909b5`, is a browser-tree record whose payload is the state content header, a u32 `0xffffffff`, a reference to a list node, a reference to its holder node of type `634d8790d011f8d10008cabc0663dc09`, a u32 number, and a type-2 reference list of participant records. The holder node owns one feature node of the part feature type per occurrence the feature is applied to, with an application record that references the feature node, a context record whose text is the occurrence-id path, and a body list. A participant body record, type `4ee19b65d51140f310002597994909b5`, parses as the state content header, a u32 `0xffffffff`, a list-node reference, two u32 words with values 0 and 1, a type-2 reference list, a context reference, and a type-6 body list. A type-6 list entry is a leading u32 word and a body node reference; only an entry whose leading word is 2, the participant entry form, joins. The context record is of type `e5ae5e37d111e6f46000e5b1f1bc87b0`, and its text is the occurrence-id path, whose ids are joined by `:`. A body node, type `474d8790d011f8d10008cabc0663dc09`, parses as the state content header, and its header `source_index` equals the selection source of a body descriptor of the `AmBRep` segment. The descriptor is a kernel entity link of section 13 and names the changed solid in the kernel stream by its entity id. The changed solid lies in the coordinates of the occurrence's part. The decoder transfers the changed solids as instance bodies of the root definition only when every stored solid of the document joins: each path is one occurrence id long and names an occurrence the document transfers, each body list entry takes the participant entry form, each body descriptor is named, the `AmBRep` kernel carrier decodes without withheld records, and the decoded bodies are exactly the bodies the joined descriptors and weld beads name, each carrying a body descriptor. A face of the stream that no shell owns belongs to no body, so it does not prevent the transfer, and the decoder gives it up as one `record.undecoded` part. A document that fails any of these conditions keeps its changed solids and weld bead bodies in the native records with the loss `assembly.changed-solid-native`. The decoder parses each feature item with this grammar. The item's holder reference selects its holder node, and a feature node joins its holder through the context reference of its state content header. The feature node parses with the part feature grammar of section 13 at the segment's registry major version, and its kind follows from the record types of the property records its property list names: a hole record states a hole; a part-operation record with a direction record states an extrusion, and with a work-axis record a revolution; a fillet edge-sets or fillet record states a fillet; a chamfer record states a chamfer; any other set of property records states no kind. A participant record, type `1247617fd51127c710001797994909b5`, names one occurrence the features change and is shared by the features that change it; the type-2 list of a participant body record names the participant records it joins to its path. An item projects as a history feature of the root assembly's scope when its holder reference selects a holder node, its feature nodes parse and classify to one kind, and every participant record joins a participant body whose path is one occurrence id that names an occurrence the document transfers. The projected feature's operation states the kind's family unresolved and keeps the item's flags and number as native options; its participants are the named occurrences under the instances effect of `assembly.participants`. The feature's construction inputs stay in the native records with the loss `assembly.feature-operands-native`: the property records resolve to kernel entity links of the kernel carrier the `AmDc` segment embeds and to geometry of the referenced parts, which the decoder does not read, and no stored solid of the document states a participant's body before the feature, so the operation's effect is not checked. The decoder keeps each parsed item record in the `am_dc_feature_items` arena, and the projected feature's native reference names it. An item that fails a gate stays in the native records with the loss `assembly.feature-native`. Open item [AS-05](inventor-open-items.md#as-05-the-assemblys-own-design-records) states what remains open.

A weldment assembly stores a weldment record of type `d005d7585a452344f41f5885404b6ce8` in its `AmDc` segment. Among the qualified record references of the record, the one that selects a body node whose header `source_index` is 1 names the weld beads, and the one whose `source_index` is 2 names the cosmetic welds; a word that is no qualified reference, that selects no record, or that selects a record of another type names nothing. The body descriptor of the `AmBRep` segment whose selection source is 1 has state 0 and names the weld beads as one body in the kernel stream, in the coordinates of the weldment. The occurrence of the weldment that has no document places at the origin with the identity transform, so these are the coordinates of the root definition, and the decoder transfers the weld bead body as a body of the root definition under the gate of the changed solids; an entity id named both as a changed solid and as the weld beads keeps the stream native. The body descriptor whose selection source is 2 has state 4 and names no solid: the cosmetic welds store wire geometry, which stays in the native records with the loss `assembly.cosmetic-weld-native` when the rest of the stream transfers. A weldment whose welds are cosmetic alone stores no body descriptor at selection source 1. A body descriptor at selection source 1 can name an entity id that no body of the kernel stream carries; the gate of the changed solids retains such a document.

### Assembly constraints and joints

An `AmDc` record of type `47f0864ed111c36c00085cbb0feddc09`, `4bf0864ed111c36c00085cbb0feddc09`, or `0f29d4b2d311a51260001a9bf1bc87b0` stores one assembly constraint or joint node. Its payload contains:

```text
header_value u32
header_id u16
label_reference u32
flags u32
header_extension u32  when the kind byte offset is 34
owner_reference u32   selects a record of type 634d8790d011f8d10008cabc0663dc09
index u32
invariant u32
group_reference u32   selects a record of type 7cbc2d57d111be6c00085cbb0feddc09
kind u8
sides list
holders list
status u8
number u32
bits u32
suffix retained
```

A list is `list_marker u16 = 2`, `list_signature u16 = 0x3000`, `count u32`, `metadata u32[2]` when the count is nonzero, and `references u32[count]`. The references are record references (section 4) of the same segment. The kind byte states the constraint kind: 1 mate, 2 flush, 3 angle, 4 tangent, 5 insert, 6 and 7 motion, 9 transitional, 11 projected reference, 12 add-in association, 14 through 19 the joints rotational, slider, rigid, ball, cylindrical, and planar, 20 symmetry. Flag bit `0x00000100` marks the node suppressed, `0x00400000` turns side 1, `0x00800000` turns side 2, `0x01000000` states an opposed insert or an undirected angle, and `0x02000000` states an angle with an explicit reference side. A turned side uses the negated normal or direction of its copy.

The field offsets of the node header, of a geometry copy, and of a parameter record depend on the major version of the save that wrote the document, the `saved_by` major of its database record (section 2):

| save major | copy context offset | node kind offset | parameter name offset | copy trailing words |
| --- | --- | --- | --- | --- |
| 15 to 22 | 26 | 30 | 22 | 1 through 21, 2 from 22 |
| 23 to 24 | 30 | 30 | 26 | 2 |
| 25 to 27 | 34 | 30 | 30 | 2 |
| 28 to 31 | 38 | 34 | 34 | 2 |

A document whose save major version is outside 15 through 31 keeps its constraint records unread. The copy data offset is the copy context offset plus 4 plus 4 times the copy trailing words. A copy whose geometry the reader takes from the last bytes of the record (plane, direction, circle, cylinder) stores that tail at or after the copy data offset; a shorter record overlaps its header words with its geometry and is refused.

A side record has type `52ce1fb9514f5091de31edb420f04d7f` (18 bytes), `b861c7f2fd4979186a13dc91f4bc3124` (22 bytes, the sides of tangent and transitional constraints), or `09fcae1ce64010d04d85b8aefb05d6f1` (34 bytes, the sides of constraints made from iMates). Its payload contains:

```text
header_value u32
header_id u16
occurrence_reference u32
copy_reference u32
state_word u32
suffix retained
```

`occurrence_reference` selects an occurrence state record of type `614d8790d011f8d10008cabc0663dc09`; zero states that the side names no occurrence. `copy_reference` selects the geometry copy record of the side.

A geometry copy stores its geometry in the coordinates of the document that owns the copy, in centimetres. The u32 at the copy context offset selects a context record of type `e5ae5e37d111e6f46000e5b1f1bc87b0`; zero states the assembly's own geometry. A context record stores a counted UTF-16LE label `"DCx"` and the counted UTF-16LE path text that follows it. The path text joins the occurrence identifiers of the path with `:`. The bytes after the path text are a tail: `u16 = 1`, three u32 words of which the third is zero, then a list with the marker and signature of the reference list above whose entries are inline compact matrices rather than record references. When the count is nonzero, two metadata u32 words precede the matrices. One trailer byte, 0 or 1, ends the record. The matrix count equals the number of path steps after the first. A path of one step may instead store a single identity matrix, which the reader does not apply. A tail that does not match leaves the path text and no level matrices. The copy types and their geometry, all little-endian f64 values, are:

- Plane, type `42df52ced011d0d20008ccbc0663dc09`: the last 72 bytes are the origin, the u axis, and the v axis. The normal is the cross product of u and v.
- Line, type `896cf08ed1113c0460007cb801f31bb0`: at the copy data offset, one list, then the point and the direction, then one trailer byte. The record ends after the trailer byte.
- Direction, type `40df52ced011d0d20008ccbc0663dc09`: the last 24 bytes are the direction.
- Point, type `3edf52ced011d0d20008ccbc0663dc09`: at the copy data offset, the point, then two lists. The record ends after the second list.
- Circle, type `6a71439ed211a50f600084b7b035c3b0`: the last 100 bytes are the centre, the normal, the major direction, the radius, the start angle, the end angle, and a state word. The start and end angles span one full turn.
- Cylinder, type `9eda1641d11197bf6000b2b801f31bb0`: the last 128 bytes start with the radius, a point on the axis, and the axis.
- Frame, type `239bce550b4e7d046d6d9495b2048822`: at the copy data offset, one compact matrix and no trailer byte. The record ends at the end of the matrix. Column 3 is the origin in centimetres; the three columns of the linear part are the x, y, and z axes. The bottom row is `0 0 0 1`. A matrix that does not fill the record, or whose bottom row is not that, stays unread.

A copy of any other type stays unread. Copy types `5f35cf76d511881c10000697994909b5`, `0b9476f0d41115f210000097994909b5`, and `0a9476f0d41115f210000097994909b5` are projected-reference copies and stay unread.

A parameter holder record has type `e1c68e253d4f5330cc0627af509ee444` and 16 bytes: `header_value u32`, `header_id u16`, `role u16`, `parameter_reference u32`, `state_word u32`. The role high byte states the value (0), the lower limit (1), or the upper limit (2). The role low byte states the unit: 3 length, 4 angle, 5 ratio. `parameter_reference` selects a parameter record of type `264d8790d011f8d10008cabc0663dc09`. At the parameter name offset, a parameter record stores a counted UTF-16LE name, then `value u32 = 0`, `unit_reference u32`, which selects a record of type `fd79a7f8d2118f09c0005a9a2378d04f`, `formula_reference u32`, `nominal f64`, and `value f64`. A length value is in centimetres and an angle value in radians.

The decoder projects a constraint into a neutral joint when its kind is mate, flush, angle, insert, rotational, rigid, or cylindrical, its sides name decoded copies, it stores no limit parameters, and the rule of its kind holds on the sides placed in the assembly. A path of one step uses the transform of the occurrence it names. An empty path names the assembly's own geometry: the placement is the identity and the connector's pick is a definition pick of the root. A longer path places the first identifier's occurrence and then each later step's compact matrix, after that matrix's translation is converted from centimetres to millimetres, composed on the right of the occurrence transform. The later identifiers stay native steps of the pick; the decoder does not insert occurrences of a referenced document. A path whose first occurrence is not placed, whose level-matrix count is not one per later step, or whose matrices do not compose, stays native. A mate plane pair has opposed normals, a flush plane pair aligned normals, an insert circle pair collinear axes with the sense of its opposed flag, an angle direction pair the stored angle, or its supplement when the opposed-or-undirected flag states an undirected angle, each within the stated value. An ordinary angle uses that rule on a path of any length. An ordinary angle whose absolute value exceeds one half turn stays native: `assembly.constraint-operands-native` when every path has one step, and `assembly.constraint-path-native` on any other path length. The reader normalizes the axes of a copy; a zero or non-finite axis, and a rule check that meets a zero or non-finite placed vector or value, leave the constraint unsatisfied. A mate line pair with a zero offset projects as concentric. With neither turn bit the joint states no alignment. With only the side-1 turn bit the raw directions agree, and with both turn bits they oppose; the connectors state the turned directions and the joint states opposed alignment. That projection requires status byte 0. An empty path and a longer path place the lines the same way, and the placed directions oppose. A nonzero offset, only the side-2 turn bit, or a nonzero status byte stays native. A mate of a line and a plane whose paths are empty or one step projects as a coincident joint: the plane connector is first, the line is an axis, the offset is the stored length along the plane's turned normal, and the joint states no alignment. The placed line is parallel to the plane, and the signed distance of its point equals that length. A longer path on that mate stays native. A projected mate or flush on two planes states a coincident joint with the stored offset and the opposed or aligned sense; a projected insert states an insert joint; a projected angle states an angle joint with the unsigned stored angle. A turned side uses the negated normal or direction of its copy, and its connector states that turned value as its resolved value. Rotational (kind 14), rigid (kind 16), and cylindrical (kind 18) each take two frame copies. Bit `0x200` of the node bits states that the frames' z axes are opposed; otherwise they are aligned. Rotational and rigid state a length value, role `0x0003`, equal to the first frame's origin measured from the second along the second frame's z axis, in centimetres. The projected joint states that separation in the first frame: its x and y are zero, and its z is the separation negated when the z axes are aligned and the separation itself when they are opposed. Rotational motion is about z and its turn is free. Rigid motion states no turn. Cylindrical motion is about and along z; it states no separation and no turn. A length value on a cylindrical joint is not that separation and stays unread. A rotational or rigid joint that stores no length value, or a rotational, rigid, or cylindrical joint whose copy is not a unit right-handed frame, charges `assembly.constraint-kind-native`. A pair whose placed frames do not hold the rule charges `assembly.constraint-not-satisfied`. An empty path or a path longer than one step whose copy is not decoded, or whose sides are not a pair its kind maps, charges `assembly.constraint-path-native`. A path of one step keeps `assembly.constraint-operands-native` or `assembly.constraint-geometry-native`. An angle with the explicit-reference flag and three direction sides, each on a path of one step, projects as an angle joint of the first two directions. The stored value is the signed angle from the first direction to the second about the third direction, measured between the first two directions projected into the plane normal to the third, and the joint states the absolute value. A direction parallel to the third has no such angle, and the constraint is not satisfied. A longer path on that angle charges `assembly.constraint-path-native`. An empty path, a turned side, the opposed-or-undirected flag, another side count, or an angle outside one half turn charges `assembly.constraint-operands-native`. A side count other than two, when the node has no explicit reference, charges `assembly.constraint-operands-native`. A suppressed constraint projects with its picks and no resolved values, because its placement rule need not hold. On a path of one step, a copy that is not a unit right-handed frame still charges `assembly.constraint-kind-native`. A constraint that fails a gate keeps its native record in the `am_dc_constraints` arena and charges `assembly.constraint-kind-native`, `assembly.constraint-operands-native`, `assembly.constraint-path-native`, `assembly.constraint-geometry-native`, `assembly.constraint-limits-native`, or `assembly.constraint-not-satisfied`. Kind 11, a projected reference, stores two sides and no parameter. Its copies are not a decoded placement geometry, and the node does not state a placement joint; it charges `assembly.constraint-projection-native`. The remaining kinds and limit parameters stay native (AS-13).

## 10. Part appearance assignments

A `PmApp` record with type identifier `cdecfb11d1116b250008ebbb21eddc09` stores the document-default style references. For segment major versions above 19, its 55-byte payload contains:

```text
header_value u32
header_id u16
material_reference u32
rendering_style_reference u32
related_references u32[7]
state u8
terminal_reference u32
padding bytes[8] = 0
```

Segment major versions 11 and below use a 51-byte compact payload:

```text
header_value u32
header_id u16
legacy_value u32
material_reference u32
rendering_style_reference u32
related_references u32[7]
state u8
terminal_reference u32
```

Segment major versions 12 through 14 store the compact fields and a u32 record reference `state_reference` between `state` and `terminal_reference`. The payload is then 55 bytes.

Segment major version 15 stores no `legacy_value` word and stores the `state_reference` between `state` and `terminal_reference`. Its 51-byte payload contains:

```text
header_value u32
header_id u16
material_reference u32
rendering_style_reference u32
related_references u32[7]
state u8
state_reference u32
terminal_reference u32
```

The `PmApp` record references are record references (section 4).

A `PmApp` record with type identifier `6fd85967d2113878600094b70b02ecb0` stores one rendering style. For segment major versions above 23, its fixed prefix contains:

```text
header_value u32
header_id u16
state u8
flags u16
padding u16 = 0
values u16[2]
default_state u32
value u32
name_reference u32
```

The prefix is followed by a u32-counted UTF-16LE name and a u32-counted UTF-16LE long name. Segment major versions above 16 then store a u16 style state, four u32-counted UTF-16LE strings, two u16 style values, and a 16-byte mixed-endian GUID. The four strings are the style label, Protein asset GUID, Protein material identifier, and Protein asset-library identifier. Rendering-style UTF-16LE strings may be padded with trailing NUL code units, which the decoder strips; other Inventor counted UTF-16LE strings retain the code units named by their count. The remaining rendering fields are a retained suffix. For segment major versions 16 and above, the suffix opens with four RGBA binary32 vectors — the ambient, diffuse, specular, and emissive channels, in that order — followed by a binary32 shininess value; the diffuse vector's alpha is the opacity. A suffix too short to hold the four vectors, or holding a non-finite component, states no readable colors.

The document-default rendering style is the rendering-style record selected by the default-style record's one-based reference in the same `PmApp` segment. Its Protein asset GUID and asset-library identifier resolve one unique appearance catalog entry, and that appearance is the document default for every transferred part body. The base colour and the opacity of a catalog entry follow [`protein.md`](protein.md) §10. When the join finds no entry — the style states no asset GUID, or its GUID is absent from the catalog — the style's own readable diffuse vector supplies the default appearance instead. An ambiguous join, a missing, null, or cross-carrier reference, or a style without readable colors does not produce an appearance binding.

A `PmGraphics` record reference is a record reference (section 4). Bit 31 is retained as the reference qualifier. Every non-null reference resolves within the same `PmGraphics` segment.

A current `PmGraphics` list starts with u16 values `2, 0x3000` and a u32 item count. A nonempty list then contains two u32 metadata values followed by the counted items. A node-reference list stores one u32 record reference per item. An empty list ends after the count and has no metadata values.

A `PmGraphics` record with type identifier `a3e99451d2119b2860006ab72c39cdb0` stores one graphics face. For segment major versions above 14, its payload contains:

```text
header_value u32
header_id u16
flags u32
styles_reference u32
surface_reference u32
parent_reference u32
state u32
edge_references node-reference-list
visibility_state u8
bounds f64[6]
key u32
values u32[2]
```

Segment major versions 13 and 14 add 4-byte values to this payload: one u32 after `header_id`, one u32 after `state`, two u32 values after `visibility_state`, and one u32 after `bounds`. Segment major versions 12 and below add the same 4-byte values and store one u32 value after `key` in place of `values`.

The `key` is the graphics face's Design-join key. It joins the face to the unique transferred ASM face whose `face.chunk[1]` has the same nonnegative value. Graphics face records with keys absent from the transferred B-rep do not bind active topology. Several graphics faces can have one key. When exactly one of them has a non-null `surface_reference`, and every other one has a null `styles_reference` and the same `bounds`, that one displays the face and the others are its outlines. Otherwise the key selects no graphics face.

A `PmGraphics` record with type identifier `0786eb48d2110c076000f99ac5361ab0` stores an object-style collection as one node-reference list. In segment major versions 14 and below, a u32 value precedes the list. A graphics face's non-null `styles_reference` selects this record by its one-based reference in the same segment. An empty node-reference list stores a collection with no style member. The face appearance is the document-default appearance.

A `PmGraphics` record with type identifier `0f5648afd411c78d1000d58dc04a0ab5` stores a primary-color style. For segment major versions above 14, its 94-byte payload contains:

```text
header_value u32
controls u16[7]
color_header u8[2]
colors f32[4][4]
color_tail u16[2]
state u8
values u16[2]
terminal_state u8
```

The four colors are the ambient, diffuse, specular, and emissive RGBA vectors, in that order; the diffuse vector's alpha is the opacity. A style collection can contain a primary-color reference and references to other style families. Each member uses the same segment-local reference arithmetic. A face binding has precedence over the document-default body binding for that face.

For segment major versions above 14, a `PmGraphics` record with type identifier `d98f4d82d41167801000d18dc04a0ab5` stores a cosmetic-thread overlay wrapper whose 32-byte payload contains `header_value:u32` (1), a paired node-reference list of two unqualified `0786eb48d2110c076000f99ac5361ab0` style-collection references (`primary_collection`, `overlay_collection`), and `tail_value:u32` (1). When `primary_collection` is empty and `overlay_collection` lists in order one `6df83373d411c37d1000d18dc04a0ab5` thread-texture record (37 bytes: version `u32` 100, mode `u32` 1, resource id `u32` 43001, flag `u8` 1, style tag `u32` `0x7bdc8420`, two finite `f64` texture scale values, tail `u32` 0), one `0886eb48d2110c076000f99ac5361ab0` overlay-material record (89 bytes: version `u32` 100, 21 finite `f32` values, state `u8` 0), two `aef62bb3d211f4096000f99ac5361ab0` cap-frame records (80 bytes each: version `u32` 100, state `u32` 0, nine finite `f64` values), and one `a5f62bb3d211f4096000f99ac5361ab0` overlay-flag record (6 bytes: version `u32` 100, state `u16` 1), the face carries a cosmetic-thread texture overlay with no primary-color override and does not report `appearance.face-override-unresolved`. Any other wrapper form, non-empty primary collection, or wrapper accompanied by further style references stays unresolved.

## 11. Part parameters

A `PmDc` record with type identifier `264d8790d011f8d10008cabc0663dc09` stores one numeric design parameter. In segment major versions 15 through 22 its payload contains:

```text
header_value u32
header_id u16
next_reference u32
flags u32
context_reference u32
source_index u32
name counted UTF-16LE
name_value u32
unit_reference u32
formula_reference u32
nominal_value f64
model_value f64
tolerance u16
terminal_value i16
```

The payload ends after `terminal_value`. The first six fields are the content header of section 12; later segment major versions extend it as that section states. PmDc references store a one-based record index in bits 0 through 30. Bit 31 is retained as a qualifier and does not change the index arithmetic. Every non-null parameter, expression, or unit reference resolves within the same PmDc segment. Surface-body references use the address spaces in section 13.4.

A numeric expression record starts with `header_value:u32`, `header_id:u16`, and `unit_reference:u32`. Type `047aa7f8d2118f09c0005a9a2378d04f` continues with `value:f64`, `value_type:u16`, and a current-version `value_state:u32`. Type `057aa7f8d2118f09c0005a9a2378d04f` continues with one parameter reference. Types `0c7aa7f8d2118f09c0005a9a2378d04f` and `0d7aa7f8d2118f09c0005a9a2378d04f` continue with one child expression reference and encode unary minus and an explicit parenthesized group. A group's value is its child's value, and its text is the child's text in parentheses. Type `037aa7f8d2118f09c0005a9a2378d04f` encodes a function call. After the unit reference it stores a type-2 reference list of argument expressions and `function:u32`. Functions 1, 2, and 3 are the cosine, sine, and tangent of their one angle argument, written `cos(…)`, `sin(…)`, and `tan(…)`. Types `067aa7f8`, `077aa7f8`, `087aa7f8`, `097aa7f8`, `0a7aa7f8`, and `0b7aa7f8` with the same remaining 12 identifier bytes continue with two ordered child expression references and encode addition, subtraction, multiplication, division, modulo, and power respectively.

A unit definition record with type identifier `fd79a7f8d2118f09c0005a9a2378d04f` starts with `header_value:u32` and `header_id:u16`. It then stores numerator and denominator reference arrays, a Boolean visibility byte, and a derived-unit reference. Each reference array starts with u16 values `3, 0x3000` and a u32 count. A nonempty array then stores two u16 metadata values and the counted record references. An empty array ends after the count.

One base-unit record selected by a unit definition's sole numerator supplies the dimension of the values that name it and, for the record types that state one, their display unit. Base-unit records contain `header_value:u32`, `header_id:u16`, `magnitude:f64`, and `factor:f64`. The millimetre type (`bc204162d2119b0b60006ab760fec3b0`) supplies the length dimension, the degree type `f0cd305cd2113f0d60006ab760fec3b0` the angle dimension, and the dimensionless (`23009d5fd2118e09c0005a9a2378d04f`) and unitless (`22009d5fd2118e09c0005a9a2378d04f`) types the dimensionless dimension; these records state no display unit, and the same millimetre and degree types name the parameters of documents that state different display units. The metre type `f579a7f8d2118f09c0005a9a2378d04f` states a display unit in `magnitude` as metres: 0.001 states the millimetre, 0.01 the centimetre, and 1 the metre. The inch (`f679a7f8d2118f09c0005a9a2378d04f`), foot (`f779a7f8d2118f09c0005a9a2378d04f`), radian (`f2cd305cd2113f0d60006ab760fec3b0`), and second degree (`f6cd305cd2113f0d60006ab760fec3b0`) types state the inch, foot, radian, and degree display units and divide by 2.54, 30.48, 1, and `pi/180`. A metre-type record whose `magnitude` is none of these three states no display unit, so it is not a base unit of this section and the unit definition that names it does not resolve. Unitless values are dimensionless and their record reads the symbol `ul`. The kilogram type (`f179a7f8d2118f09c0005a9a2378d04f`, magnitude 1000, factor 1) supplies mass, the second type (`25009d5fd2118e09c0005a9a2378d04f`, magnitude 1, factor 1) supplies time, and the force-alias types (`a1ebaf40d211720f60006ab760fec3b0` and `a3ebaf40d211720f60006ab760fec3b0`, magnitude 1, factor 1) supply force with internal unit `kg*cm/s^2` and expression unit `kg*m/s^2` (scale 100 internal units per `kg*m/s^2`). A compound unit definition whose two numerators are one kilogram base unit and one metre base unit (magnitude 1, factor 1), whose two denominators are second base units, and whose derived-unit reference selects a single-numerator definition of one force-alias base unit also resolves as force; neutral force values multiply by 10 to obtain canonical `kg*mm/s^2`. Mass and time base units do not resolve as standalone scalar parameter units. A transferable scalar unit has one numerator, no denominator, and no derived-unit reference, except for the compound force definition above. A base-unit record of type `705efe5d424e6e12692a3eb419b88a89` has the same fields with magnitude 1 and factor 1; its dimension and display scale are not defined. A record that a unit definition names as its numerator, whose type is none of the parameter, expression, parameter-table, model-root, unit-definition, and listed base-unit types of this section, and whose payload has these fields and values, has the base-unit layout; its dimension and display scale are not defined, and it is read as a base unit by layout only. The layout reading does not depend on any rule outside this section, so a record of a type that another section defines, such as a Boolean property, has the layout reading when a unit definition names it and its bytes match. A value expression stores its value in internal units whatever its unit record, so the value is exact when the unit is unknown; only the displayed literal text depends on the unit.

Length expression values and parameter model values use internal centimetres. Neutral evaluated lengths multiply the parameter model value by 10 to obtain millimetres. Angular model values use radians. Dimensionless values are unchanged. A parameter displays in the display unit the document states for its dimension. A literal whose unit record states a display unit displays in that unit. A literal whose unit record does not state a display unit displays in the document's unit for its dimension (section 6). A displayed literal divides its internal value by the display unit's scale in internal units per displayed unit: 0.1 for millimetres, 1 for centimetres, 100 for metres, 2.54 for inches, 30.48 for feet, `pi/180` for degrees, and 1 for radians. When the document states no settled display unit for the dimension, a parameter and a literal whose unit record does not state a display unit display in the unit the record reads, and the reader reports `parameter.display-unit-assumed`. A literal whose unit record states a display unit displays in that unit and the reader does not report an assumed unit. When the document states a settled display unit and a parameter's unit record states a different display unit, the parameter displays in the document's unit and the reader reports `parameter.display-unit-conflict`. A literal whose unit record states a different display unit displays in the record's unit, and the reader does not report a conflict for that literal. A displayed literal states its value in the display unit as the shortest decimal, of at most 17 significant digits, whose value under that scale agrees with the stored value to 15 significant digits. A value without such a decimal states its quotient.

A neutral parameter transfers with its expression text only when its unit definition, its base unit, and each node of its expression graph resolve uniquely in the same segment. A parameter-reference node resolves when the segment holds one record of the parameter that it names. The reader works out the expression graph in internal units — centimetres, radians, and plain numbers; the display unit states the displayed text only — and keeps the expression text only when the worked-out value reproduces the parameter's stored model value: a length within the document's linear tolerance, an angle within its angular tolerance, and a plain number within 1e-9 (relative above a magnitude of 1). When the worked-out value does not reproduce the stored value, the parameter transfers with its stored value as a one-literal expression in its display unit, with no dependency identities, and the reader reports `parameter.formula-value-mismatch`. There is one exception to this check. A parameter owned by a delegated empty-name secondary document parameter table whose content-header flag bit `0x10000` is clear and whose root expression is a single value expression with `value_type = 0xffff` stores no formula; its expression record is an untyped placeholder whose cached `value` need not track `model_value`, so it transfers directly with its stored model value as a one-literal expression in its display unit and does not report `parameter.formula-value-mismatch`. A parameter whose unit resolves and whose expression graph does not close, contains a cycle of expression nodes, or passes a reading limit transfers its model value with no expression text. The reader reports an open or cyclic graph as `parameter.graph-open`, and a graph past the limit for text length or depth as `parameter.expression-bounded`. One form of open graph has its own report. Its formula is one value expression whose unit definition has one numerator, no denominator, and no derived unit, and that numerator is a base-unit record of type `705efe5d424e6e12692a3eb419b88a89`, or a record of another type that has the layout reading above. For such a parameter the loss depends on the type of the unit record of the root literal, not on the type of the parameter record. When that unit record has type `705efe5d424e6e12692a3eb419b88a89`, the reader reports the parameter as `parameter.expression-native`. When it has any other layout-matched type, the reader reports `parameter.unit-layout-assumed`, which names each unit record type once with its count and states that the base-unit reading rests on the record layout only. A record without the base-unit layout is an open graph. Parameter-reference expression nodes supply ordered dependency identities, and in the worked-out value each stands for the stored model value of the parameter that it names. The parameters of a reference cycle and the parameters that read them therefore transfer by the same rules. A null, cross-segment, or ambiguous expression reference and a compound or unresolved unit in the expression graph leave the graph open. A parameter whose own unit is null, compound, ambiguous, or unresolved remains native. A parameter whose expression names a parameter that remains native keeps its expression text, and the reader reports `parameter.graph-open` with the identity of each absent parameter.

A parameter's `context_reference` selects the parameter table that owns it. A parameter table is a PmDc record with type identifier `634d8790d011f8d10008cabc0663dc09`. Its payload contains:

```text
header_value u32
header_id u16
next_reference u32
flags u32
flags_extension u32      from segment major version 28
context_reference u32
members type-2 reference list
names type-6 name map
suffix bytes[]
```

A type-6 name map starts with u16 values `6, 0x3000` and a u32 count. A nonempty map then stores two u32 metadata values. Each entry is a counted UTF-16LE parameter name followed by one PmDc reference. In a primary parameter table, the member list and the name map contain the table's parameters; a document model root may also own a secondary parameter table whose name map is empty and whose members are named in the primary table's name map. The suffix is retained.

The table's `context_reference` selects the model root that owns the table. A null table context selects no model. A model root is a PmDc record with type identifier `164d8790d011f8d10008cabc0663dc09`. Its payload contains:

```text
header_value u32
header_id u16
next_reference u32
flags u32
flags_extension u32      from segment major version 28
identifier bytes[16]
name counted UTF-16LE
members type-2 reference list
values u32[15]
brep_segment counted UTF-16LE
scale f64
terminal_value u32
```

The payload ends after `terminal_value`. Value 3 is the PmDc reference to the root's parameter table. Value 9 is null or the same reference. `brep_segment` is the display name of the segment that stores the model's body. The document model root names the `PmBrepSegmentType` segment. The flat-pattern model root names the `MbBrepSegmentType` segment; the flat-pattern model and its `MbBrepSegmentType` and `MbGRxSegmentType` segments are present only when the part has a flat pattern.

Parameter ownership requires exactly one document model root in the segment, exactly one segment with the display name the root names, and a name-map entry that references the parameter record under the parameter's own name. Parameters in a table whose context is the document model root are document parameters. When a document model root also owns a secondary parameter table whose context is that root and whose name map is empty, a parameter listed in that secondary table's member list is a document parameter when it does not appear in the root's primary parameter table's member list, no other empty-name secondary table of that root lists it, and the primary parameter table's name map uniquely references that parameter record under the parameter's own name. Parameters in the parameter table of a flat-pattern model root belong to that flat-pattern model, which is one sheet-metal flat-pattern operation after every document feature. The flat-pattern table repeats the names of the document sheet-metal parameters. Parameters in a table with a null context, or in a table whose model root does not resolve, have no established owner and remain native.

In `PmDc` segment major versions 25 and 28, a parameter table with `flags` `0x20`, a null `context`, a null `next` reference, a nonempty name map that pairs one-to-one with its distinct member list, and the 52-byte suffix `[0, 0, 0, count + 1, 1, 0x30000006, 0, 0x30000006, 0, 0, 0x30000002, 0, 0]` (where `count` is the name-map entry count) is a detached annotation-layout parameter table when these conditions hold across the segment: at least one `b038b999d211c35b6000b3856c2387b0` record of length 222 bytes (version 25) or 226 bytes (version 28) with null `next`, `flags` `0x200`, zero `flags_extension` (version 28), and null `context` holds a qualified reference to a parameter of the table at offset 194 (version 25) or 198 (version 28); no other qualified reference outside the table's own parameter, unit, expression, and base-unit records targets the table or its parameters; every such `b038b999` record has exactly one qualified referrer, a layout record of type `23d0d3e1d2117b5d600014882826efb0`, `303e4a7fd211d65e6000b3856c2387b0`, or `921f10aed211025f6000b3856c2387b0` at offset 34 (version 25) or 38 (version 28); and no qualified reference targets any of those layout records. Such parameters are not document parameters and stay native without charging `parameter.scope-unresolved`. Any null-context table that fails any of these checks remains native and charges `parameter.scope-unresolved`.

An assembly stores its own design records in its `AmDc` segment under the type identifiers and payload forms of this section, and the decoder reads the parameter, expression, and unit records of an `AmDc` segment with the grammars above at the segment's registry major version. The class-offset words of segment major versions 10 through 13 are removed from `PmDc` records only, so the decoder reads no record of an `AmDc` segment of those versions. An `AmDc` segment stores no model-root record. Its parameter-table nodes are records of the table type above, read with the table grammar above, whose context reference names the segment's browser root node (section 9), not a model root. A parameter whose table node names the browser root and whose name-map entry references the parameter record under the parameter's own name is a document parameter of the assembly, the same ownership rule as a part parameter whose table names the document model root. A parameter in any other table node has no established owner: it remains native, and the decoder reports the loss `parameter.scope-unresolved` for it.

## 12. Sketches

PmDc records follow the grammar of this section and sections 11, 13, and 14 in segment major versions 15 through 31. Segment major version 24 uses the content header of version 23 and the sketch point tail of version 25. Segment major versions 26 and 27 use the content header and record forms of version 25. In segment major versions 10, 11, 12, and 13, the record types in the class-offset table below follow the segment-major-15 grammar after their class-offset words are removed. A PmDc segment of any other segment major version has no record grammar. The decoder keeps its records as stored bytes and reports `rse.pmdc-version-unread` with the segment token and the version. In segment major versions 15 through 22, PmDc content records start with this 22-byte header:

```text
header_value u32
header_id u16
next_reference u32
flags u32
context_reference u32
source_index u32
```

Later segment major versions extend the header. From version 23, i32 stamps follow `source_index`: one in versions 23 and 24 and two from version 25. From segment major version 28, PmDc content records start with this 26-byte header, and the stamps follow it:

```text
header_value u32
header_id u16
next_reference u32
flags u32
flags_extension u32 = 0
context_reference u32
source_index u32
```

Records whose body starts with a state value store no stamps: planar sketches, sketch constraints, features, pattern features, and end-of-features records. A stamp is −1 or a nonnegative value. Model roots and parameter tables, which have no context and source fields, store `flags_extension` after `flags` from version 28.

In PmDc and PmBRep segment major versions 10, 11, 12, and 13, each class layer of a record stores one u32 class-offset word. The value of a class-offset word is its own byte offset in the record payload. The words of a record type occupy fixed positions. A position counts from the payload start, or it is a distance from the payload end to the start of the word. A record without its class-offset words has the segment-major-15 layout of its type. The reference rule of section 4 for segment major versions 15 and below applies.

| Record type | Versions | Word offsets from the start | Distances from the end |
|---|---|---|---|
| `914d8790d011f8d10008cabc0663dc09` feature | 10, 11, 12, 13 | 6, 18, 30, 38, 42 | 8 |
| `2ba4482bd2115864600074b79b49ebb0` feature label | 10, 11, 12, 13 | 6, 18, 34 | |
| `24fd418fd211ac6e00082aab32a3dc09` end of features | 10, 11, 12, 13 | 6, 18, 30, 38, 42 | |
| `28be9a72d111440900084eba32a3dc09`, `297d6392d1113cb9000831bd0663dc09`, `117ccd43d2119658a00021803603c8c9`, `3200aa7dd2112b836000f3a89dccefb0`, `7339fdce7a4e4011bee343897908ba92`, `4a374949d211001d00083bab1b14dc09` enumerations | 10, 12, 13 | 6, 18, 30, 34, 38, 46 | |
| `2788f278c54dd7be4313b3986039b52e` fillet form | 12, 13 | 6, 18, 30, 34, 38, 46 | |
| `474d8790d011f8d10008cabc0663dc09` body reference | 10, 11, 12, 13 | 6, 18, 30, 34 | |
| `42df52ced011d0d20008ccbc0663dc09` work plane | 10, 11, 12, 13 | 6, 18, 30, 34, 38, 46, 58, 62 | |
| `896cf08ed1113c0460007cb801f31bb0` work axis | 10, 11, 12, 13 | 6, 18, 30, 34, 38, 46, 58, 70 | |
| `3edf52ced011d0d20008ccbc0663dc09` work point | 10, 11, 12, 13 | 6, 18, 30, 34, 38, 46, 58 | |
| `1641d6aad211db2c00083eab1b14dc09` fillet edge set | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `dae9481bd211dc2c00083eab1b14dc09`, `82695c37d111516b0008a1ba32a3dc09`, `ccb59f50d1114f6b0008a1ba32a3dc09` fillet edge sets, edge item, face item | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `21750fccd1112780e38619962259017a` kernel-entity link | 10, 11, 12, 13 | 6 | |
| `bc204162d2119b0b60006ab760fec3b0`, `f0cd305cd2113f0d60006ab760fec3b0`, `f6cd305cd2113f0d60006ab760fec3b0` base units | 10, 12, 13 | 6, 10, 30, 34 | |
| `f679a7f8d2118f09c0005a9a2378d04f` inch base unit | 10, 13 | 6, 10, 30, 34 | |
| `23009d5fd2118e09c0005a9a2378d04f` dimensionless base unit | 10, 12 | 6, 10, 30, 34 | |
| `22009d5fd2118e09c0005a9a2378d04f` unitless base unit | 10, 12 | 6, 10, 30 | |
| `fd79a7f8d2118f09c0005a9a2378d04f` unit definition | 10, 12, 13 | 6, 10 | |
| `164d8790d011f8d10008cabc0663dc09` model root | 13 | 6, 18 | 106, 94, 74, 50 |
| `164d8790d011f8d10008cabc0663dc09` model root | 10 | 6, 18 | 170, 162, 142, 50 |
| `164d8790d011f8d10008cabc0663dc09` model root | 11, 12 | 6, 18 | 170, 162, 142, 54 |
| `114d8790d011f8d10008cabc0663dc09` planar sketch | 10, 12, 13 | 6, 18, 30, 38, 42, 46 | 20 |
| `184d8790d011f8d10008cabc0663dc09` sketch transform | 10, 12, 13 | 6, 18, 30, 34 | |
| `35df52ced011d0d20008ccbc0663dc09` planar point | 10, 12, 13 | 6, 18, 30, 34, 38, 46, 54 | |
| `3adf52ced011d0d20008ccbc0663dc09` planar line | 10, 12, 13 | 6, 18, 30, 34, 38, 46, 54 | 36 |
| `3bdf52ced011d0d20008ccbc0663dc09` planar circle | 10, 12, 13 | 6, 18, 30, 34, 38, 46, 54 | 17 |
| `154d8790d011f8d10008cabc0663dc09` entity-style link | 10, 12, 13 | 6, 18, 34 | |
| `3b2477a4d1118f96000826bd0663dc09` profile selection | 10, 12, 13 | 6, 18, 30, 34, 42 | 4 |
| `514d8790d011f8d10008cabc0663dc09` edge collection | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `b1226593d2115359a00021803603c8c9` hole center-point selection | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `2c9256724d4d6d709427fd964d84df16` hole placement | 10 | 6, 18, 30, 34 | |
| `634d8790d011f8d10008cabc0663dc09` parameter table | 10, 11, 12, 13 | 6, 18 | |
| `264d8790d011f8d10008cabc0663dc09` parameter | 10, 12, 13 | 6, 18, 30, 34, 38 | 32 |
| `284d8790d011f8d10008cabc0663dc09` Boolean | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `9f8f2a40d21120e66000aaabc8433cb0` Boolean | 10 | 6, 18, 30, 34, 38 | 4 |
| `91739422d11107cf000835bd0663dc09` boundary patch | 10, 12, 13 | 6, 18, 30, 34, 38 | |
| `71f23ed8d2115094a00049803603c8c9` feature dimensions | 10, 12, 13 | 6, 18, 30, 34 | |
| `b1377779d2116794a00049803603c8c9` feature parameter dimension | 10, 12, 13 | 6 | |
| `40df52ced011d0d20008ccbc0663dc09` direction | 10, 12, 13 | 6, 18, 30, 34, 38, 46 | 28 |
| `dfd51dbbd1116e72000817bd0663dc09` RDx variable | 10, 11, 12, 13 | 6, 18, 30, 34, 38 | 12 |
| `047aa7f8d2118f09c0005a9a2378d04f` value expression | 10, 12, 13 | 6, 14 | |
| `057aa7f8d2118f09c0005a9a2378d04f` parameter-reference expression | 10, 12 | 6, 14 | |
| `0c7aa7f8d2118f09c0005a9a2378d04f` unary-minus expression | 10, 12 | 6, 14, 22 | |
| `087aa7f8d2118f09c0005a9a2378d04f`, `097aa7f8d2118f09c0005a9a2378d04f` multiplication and division expressions | 10, 12 | 6, 14, 22, 30 | |
| `384853529f445255e1e1dab410eb06c4` polygon | 10, 12 | 6, 18, 30, 34, 38, 46, 54 | |
| `944d8790d011f8d10008cabc0663dc09`, `954d8790d011f8d10008cabc0663dc09`, `964d8790d011f8d10008cabc0663dc09`, `974d8790d011f8d10008cabc0663dc09`, `984d8790d011f8d10008cabc0663dc09`, `994d8790d011f8d10008cabc0663dc09` coincident, parallel, perpendicular, tangent, horizontal, and vertical constraints | 10, 12, 13 | 6, 18, 30, 38, 46, 50 | |
| `008c10e1d11102e680006db1e13554c7`, `d07d2c44d11189e680006fb1e13554c7`, `00b71b67d11168e0800066b1e13554c7`, `e096df74d11169e0800066b1e13554c7`, `bf70e821d011d0d20008ccbc0663dc09`, `100a0d59d111cae680006fb1e13554c7` circle-center, equal-radius, radius, diameter, midpoint, and angle constraints | 10, 12, 13 | 6, 18, 30, 38, 46, 50 | |
| `b07b170fd11196e680006fb1e13554c7`, `e0c281c6d11110e680006eb1e13554c7`, `1f89dbfbd84778b6b0967285c7ec8bb9` fix, equal-length, and polygon-relation constraints | 10, 12 | 6, 18, 30, 38, 46, 50 | |
| `107cdd0dd1119ce680006fb1e13554c7`, `bc144b4ed211fea4600010b38932edb0` symmetric and equal-distance constraints | 10 | 6, 18, 30, 38, 46, 50 | |
| `00c0ac00d1115fe0800066b1e13554c7` horizontal-distance constraint | 10 | 6, 18, 30, 38, 46, 50 | 24 |
| `40ff8336d1115fe0800066b1e13554c7` vertical-distance constraint | 10, 12, 13 | 6, 18, 30, 38, 46, 50 | 24 |
| `58850511d211e39560000cb38932edb0` distance dimension | 10, 12, 13 | 6, 18, 30, 38, 46, 50 | 36 |

In a content record, the first two class-offset words follow `header_id` and `flags`. In a parameter and an RDx variable, the word at the distance from the end follows `name`. In a direction, it precedes the vector. In a planar sketch, one word precedes `state`, three words follow it, and the word at distance 20 precedes the transform reference. In a planar point, line, or circle, three words precede `entity_flags`, one word precedes the sketch reference, and one word follows it. In a line, the word at distance 36 precedes the carrier vectors; in a circle, the word at distance 17 precedes the center reference. In a profile selection, the word at offset 42 precedes the value byte, and the word at distance 4 follows it. In a `9f8f2a40d21120e66000aaabc8433cb0` Boolean, the word at offset 38 precedes the value byte, and the word at distance 4 follows it. In a feature parameter dimension, the word follows `header_id`. In a base unit, the words at offsets 6 and 10 follow `header_id`, and the words at offsets 30 and 34 follow `factor`; a unitless base unit stores only the word at offset 30 after `factor`. In a sketch constraint, one word precedes `state`, one precedes the group reference, and two precede the parameter reference. In a horizontal-distance or vertical-distance constraint, the word at distance 24 precedes the parameter reference of the distance. In a distance dimension, the word at distance 36 follows the second of the six values. In an entity-style link, the words follow `header_id`, `values`, and `next_reference`. In an expression, the words follow `header_id`, `unit_reference`, and each operand reference of a unary or binary expression.

Some fields of the segment-major-15 layout are not present in these versions. A parameter has no `name_value` field; its name value is 0. An RDx variable has no name value; its two u32 values after `name` are the nominal value and the model value, and its name value is 0. A value expression has no `value_state` field; its state is 0. A Boolean of type `284d8790d011f8d10008cabc0663dc09` or `9f8f2a40d21120e66000aaabc8433cb0` stores no name and no name value: the value byte follows the content header, and the Boolean has an empty name and name value 0. In segment major version 10, a fillet edge set stores the edge-collection, radius, and selection-mode references and no continuity reference. In segment major version 10, a planar sketch stores `count_value` as a u16, and an entity-style link stores `value` and `associative_id` as u16 values. A planar sketch of these versions stores no trailing type-2 list. An extent enumeration stores type value 10. In segment major version 10, a hole-form enumeration stores type value 2. The enumeration values have the segment-major-15 meanings.

In segment major version 10, the model root stores 11 u32 values after its member list, then four 16-byte identifiers, then five u32 values. The segment name, the scale, and the terminal value follow as in the segment-major-15 layout. Value 4 is the parameter-table reference, and value 9 is null or repeats it. In segment major versions 11 and 12, the model root stores 11 u32 values after its member list, then four 16-byte identifiers, then four u32 values. The segment name, the scale, and the terminal value follow, then one further u32 whose role is not established (DE-05). Value 4 is the parameter-table reference, and value 9 is null or repeats it.

In these versions, a reference counts the stored records of its segment (section 4). A PmDc record of a type or version that the table does not list, or whose listed positions do not hold their own offsets, has no grammar in this specification. Its stored bytes are retained, and a reference to it selects no typed record. A PmBRep record of these versions is read through the same word removal; of its types, only the `21750fccd1112780e38619962259017a` kernel-entity link has a table row, and its other records keep their stored bytes. In a feature record, the three words after the content header surround `state`, and the word at distance 8 precedes the final u32 value. An extrusion property vector has 26 slots in segment major version 13 and 25 slots in segment major versions 10 and 12. Slots 0 through 23 have the roles of the segment-major-15 extrusion slots, and slot 14 selects a `474d8790d011f8d10008cabc0663dc09` body-reference record.

In these versions a feature property vector stores no result object collection, and the vector ends before the result slot of section 13. The slot that is null in later versions selects a `474d8790d011f8d10008cabc0663dc09` body-reference record instead. That record is the result of the feature. Every feature of a part selects the same body-reference record.

| Feature class | Slots in version 10 | Slots in version 13 | Body-reference slot | Later result slot |
|---|---|---|---|---|
| Extrusion | 25 | 26 | 14 | 26 |
| Hole | 22 | 24 | 18 | 24 |
| Edge fillet | 10 | 15 | 6 | 15 |
| Chamfer | 11 | 11 | 7 | 11 |
| Revolve | 13 | | 6 | 17 |

The other slots of these classes have the roles of section 13 up to the length of the vector. A segment-major-10 edge fillet stores no fillet-form slot: slots 0 through 9 have the roles of section 13, and slot 9 is null. Its edge sets have no continuity reference. Each edge set is a constant-radius edge set, and each blend face of the fillet has the radius of its edge set. A segment-major-10 revolve stores slots 0 through 12 with the roles of section 13, except slot 5 and slot 6. Slot 5 selects a `9f8f2a40d21120e66000aaabc8433cb0` Boolean in place of the control enumeration. Slot 6 selects the body-reference record. Slot 8 is null. With extent value 3 the revolve is a full revolution, and the slot-5 Boolean does not change it. A profile selection of these versions selects a kernel-entity link.

In segment major version 13, feature label class `07bf96d3344d4745cb00a48531198cd7` selects a ten-slot property vector. Slot 0 selects a boundary patch. Slots 1 and 2 select parameters. Slot 3 is null. Slots 4 through 7 select Booleans. Slot 8 selects a body-reference record. Slot 9 selects feature dimensions.

Type `114d8790d011f8d10008cabc0663dc09` is a planar sketch. The content header is followed by `state:i32`, `count_value:u32`, a type-8 entity-reference array, transform and direction references, and two u32 values. A trailing type-2 reference list is optional. The entity-reference array contains geometric entities, constraints, and helper records.

PmDc references store a one-based record index in bits 0 through 30 and a qualifier in bit 31. The qualifier does not change the selected record. A zero index is null.

A type-8 reference array starts with u16 values `8, 0x3000` and a u32 count. A nonempty array then stores two u16 metadata values and the counted PmDc references. A type-2 reference list starts with u16 values `2, 0x3000` and a u32 count. A nonempty list then stores two u32 metadata values and the counted references.

Planar sketch entities add `entity_flags:u32` and `sketch_reference:u32` after the content header. The sketch reference identifies the owning planar sketch. Entity-flag bit `0x8000` of a line marks an axis line for distance dimensions. Entity-flag bits `0x40`, `0x1000`, and `0x40000` do not mark construction geometry. Bit `0x100` of a line, circle, ellipse, or planar member curve does not mark construction geometry; curves with it bound profile regions. Bit `0x200` of a line or circle, bit `0x8000` of a line, and bit `0x4` of a spline entity do not mark construction geometry. Bit `0x80000` marks construction geometry on every curve kind, and bit `0x200000` marks it on a line: a construction curve bounds no profile loop. A curve that has a bit that marks construction geometry is construction geometry whatever its other bits are. Bit `0x800` marks construction geometry on a line or circle: no curve with it bounds a profile region that a feature used, and no relation references the curve. Bit `0x8000000` does not mark construction geometry on a line or circle; curves with it bound profile regions that features used. A full circle that carries bits `0x80000` and `0x40` together is construction geometry under bit `0x80000`, including when bit `0x800` is clear. No such circle bounds a profile region that a feature used. The reader projects the circle as construction geometry and keeps it out of the profile tables. A line stores a carrier (`origin` and `direction`) and two endpoint point references. The carrier and the endpoint positions agree when the endpoint span is parallel to the direction and the endpoints lie on the carrier. The span is parallel when the absolute value of its sine with the direction is at most `1e-10`. An endpoint lies on the carrier when its perpendicular distance from the carrier is at most `1e-6` internal centimetres and less than the endpoint span. The line also agrees with its carrier, without that bound, when its span is parallel and the first endpoint's distance is at most `1e-10` of the endpoint span; the second endpoint is then not measured, so on a span longer than `1e4` internal centimetres both endpoints can lie more than `1e-6` from the carrier. A construction line whose carrier and endpoint positions disagree has no neutral geometry: the reader keeps the record native, projects no line from either the carrier or the endpoints, and keeps every relation that names the line native. It reports the lines with the loss `sketch.construction-carrier-conflict`. Because a construction line bounds no profile, the rest of the sketch projects and closes. A line without a construction bit whose carrier and endpoint positions disagree has no neutral projection and leaves its sketch open. A line whose endpoint span is zero by the same one-position rule, or whose direction is zero, is not a carrier conflict.

A line whose two endpoint references resolve to one position stores no segment, whatever its carrier. It bounds no profile loop. The reader keeps the record native, projects no line, keeps every relation that names the line native, and reports the lines with the loss `sketch.degenerate-line-native`. The rest of the sketch projects and closes. A profile ring that passed through the line is open without it and forms no profile.

Types `013cbb1fd2114d68a0009e9a3c3aa076`, `7f341025ae4a79961d9047869d5f4e48`, and `0ead987ab9495ceefc186787a2a20643` are text member records of a planar sketch. The first stores a text; the second binds a text to a sketch point; the third groups the box points and lines of a text. None stores a curve. The points and lines that they name are ordinary planar entity records, and the box lines carry bit `0x80000` (or `0` when the frame bounds a text). In segment major versions 25 and 28, the three records frame as follows:

- Text (`013cbb1fd2114d68a0009e9a3c3aa076`): content header with stamps, anchor position (`f64[3]`), rotation in radians (`f64`), `u32` zero, UTF-16LE code-unit count (`u32`), `u32` value `1`, binary32 font scale, 17 zero bytes, `f64` style height, counted UTF-16LE text, `u32[4]` values `[1, 3, 0, 0]`, two empty list headers (`0x30000002`, `0`), unrotated bounding minimum and maximum corners (`f64[3]` each), `u32` style flags, `u16`, zero byte, sketch reference, empty list header (`0x30000002`, `0`), repeated counted UTF-16LE text equal to the first copy, `u32` zero, `u16` style tail, and 19 zero bytes.
- Anchor (`7f341025ae4a79961d9047869d5f4e48`): content header with one stamp, point reference, text reference, and `u32[2]` zeros.
- Group (`0ead987ab9495ceefc186787a2a20643`): content header with one stamp, owner reference, two empty list headers (`0x30000006`, `0`), `u32` flags (`0` in version 25, `0x10` in version 28), eight entity references (four box lines and four corner points), zero byte, and `f64` scale `1.0`.

Only text records listed by a sketch are read under this grammar; annotation leader text records share type `013cbb1fd2114d68a0009e9a3c3aa076` and use their own leader text grammar (section 13.11). When a text, anchor, and group listed by one sketch pass framing and agree on the sketch reference, anchor point position, and rotated bounding corners within the kernel linear tolerance of `1e-6` internal centimetres, the trio projects as a neutral `SketchText` entity with the stored text verbatim, the rotation angle, a `Frame` layout naming the four box lines, and an `Anchor` role on the anchor point; the reader reports `sketch.text-style-native` because inline style codes, font, and cap height remain native. A sketch that lists a text member record that does not meet those checks is not open because of it: the record stays native, the named entities project as sketch entities, no text outline enters a profile, and the reader reports `sketch.text-member-native`.

Types `08db93dcc149f26ff229ecb1804d9784` and `5f33ec8f6c4fb6be9fcc71963ad1b9df` are the box frame and the box group of a planar sketch. In segment major version 19, a box frame stores these fields after the 22-byte content header:

```text
sketch_reference u32     non-null
width f64                positive
height f64               positive
corner_x f64
corner_y f64
value u32
value_mask u16           compact 4-by-4 placement matrix,
zero_mask u16            with the encoding of the sketch transform
explicit f64[]           one value for each cell with both mask bits clear
tail_value u32
tail_flags u16
tail_scale f64
tail_state u8
```

The fields from `sketch_reference` through `zero_mask` occupy 44 bytes, and the four tail fields occupy 15 bytes. The sketch reference selects the owning sketch: it names the sketch that lists the frame. A box group stores `value:u32` and seven references after the content header, 32 bytes in all. The references select the corner point, the four box lines, the box frame, and the corner point again. References 1 and 7 name one point of the sketch that lists the group. References 2 to 5 name lines of that sketch, and the box lines carry bit `0x80000`. Reference 6 names a box frame of the same segment. The reader keeps a record that breaks one of these roles admitted and reports it with the loss `sketch.box-role-mismatch`, which names the role. Neither record stores a curve. A sketch that lists a box frame or a box group is not open because of it: the record stays native, the named entities project as sketch entities, and no box outline enters a profile. A record that does not match its layout to the last byte stays an unresolved sketch member. The reader reports the admitted records with the loss `sketch.box-member-native`.

Type `9d858c5d534666ea4bf6daa182a838f2` is a member group of a planar sketch. It uses the state content header. The body stores `state:i32` −1, one reference, the scalar map and the reference map of a relation, and a type-2 reference list that ends the record. Neither map is stored at segment major version 16 or below. The list names planar point records, planar line records, and one spline record of the sketch that lists the group, and the point count is one above the line count. The record stores no curve. A sketch that lists a group whose payload matches this layout to the last byte is not open because of it: the record stays native, the named entities project as sketch entities, and no group outline enters a profile. The reader reports the admitted records with the loss `sketch.group-member-native`. A record that does not match its layout to the last byte stays an unresolved sketch member.

The planar entity types are:

- `35df52ced011d0d20008ccbc0663dc09`: point. It stores a two-f64 position, endpoint-of and center-of type-2 lists, and an optional association tail.
- `3adf52ced011d0d20008ccbc0663dc09`: line. It stores a type-2 endpoint list, versioned auxiliary type-2 lists, and two-f64 origin and direction vectors.
- `3bdf52ced011d0d20008ccbc0663dc09`: circle. It stores a type-2 point list, versioned auxiliary type-2 lists, a center-point reference, a positive f64 radius, and a u8 state.
- `60d40745d111bee680006fb1e13554c7`: ellipse. It stores a type-2 point list, versioned auxiliary type-2 lists, a center-point reference, a two-f64 major-axis direction, positive f64 major and minor radii, and a u8 state.

A point tail is absent or starts with `state:u32`. From segment major version 24, state 2 selects the paired association form. This form is:

```text
state u32 = 2
scalar_marker u16[2] = [2, 0x3000]
scalar_count u32 = 2
scalar_metadata u32[2]
scalar_values f64[2]
operand_marker u16[2] = [2, 0x3000]
operand_count u32 = 2
operand_metadata u32[2]
first_auxiliary_marker u16[2] = [2, 0x3000]
first_auxiliary_count u32 = 0
first_operand u32
second_auxiliary_marker u16[2] = [2, 0x3000]
second_auxiliary_count u32 = 0
second_operand u32
```

The metadata words are opaque u32 values. The scalar values are finite and have no interval restriction. The two operands are packed PmDc entity references with the index and qualifier fields of section 11. The paired association tail ends the point record. Before segment major version 24, each state value precedes a type-2 association-reference list that ends the record. From version 24, state values other than 2 precede a type-2 association-reference list and a type-2 link-reference list. The stored position defines the solved point coordinates.

Where both operands select curves of the same sketch, the pair is two lines or one line and one circle, both curves project, and the stored point lies on both curves within the kernel linear tolerance of `1e-6` internal centimetres, the point is coincident with each operand curve. A line operand is the bounded span of its two endpoints. A circle of state 1 is the full circle. A circle of state 0 is the arc from its start point to its end point, running counterclockwise. The reader states two coincident constraints, the point first and the curve second, and leaves the point a free point at its stored position. The scalar stored with a line operand is the point's normalized parameter along that endpoint span. It is not a driving dimension: the stored position is the solved point. The scalar stored with a circle operand is not applied. A pair of circles, a spline, an ellipse, a member curve, an operand the point does not lie on, and an operand that does not project stay native. The reader reports those points with the loss `sketch.paired-association-unprojected`.

The auxiliary lists of a line, circle, or ellipse are one type-2 list, or a u32 gate pair followed by its lists. Gate `1, 0` precedes one or two type-2 lists. Gate `0, 0` stores no list.

Sketch coordinates and radii use internal centimetres. Neutral planar coordinates and lengths multiply these values by 10 to obtain millimetres. The first two members of a line's endpoint list are its start and end point references and define its bounded direction. In a line, circle, or ellipse point list, each member after the second is a point record that lies on the curve.

The point list of a circle or ellipse starts with two members. Two null references mark a closed curve. Two point references mark a bounded curve: the first is its start point and the second its end point. A circle with state 1 is a full circle and has two null leading members. A circle with state 0 is an arc and has two leading point references. A closed ellipse has state 1 and two leading point references whose packed values are zero. An ellipse piece has state 0 and two leading point references. An arc runs counterclockwise about the sketch normal from its start point to its end point, on the circle of the stored center and radius. Its end points lie on that circle within the kernel linear tolerance, `1e-6` internal centimetres. An ellipse piece runs counterclockwise from its start point to its end point on the stored ellipse: its point at parameter `t` is the center plus the first radius times `cos t` along the stored half-axis direction plus the second radius times `sin t` along that direction turned a quarter counterclockwise. Its end points lie on that ellipse within the same tolerance relative to its size, and the reader states the piece as an ellipse with the parameter range from its start point to its end point.

A full circle, a closed ellipse, or a closed periodic polynomial spline forms a closed profile by itself. Line, arc, ellipse piece, and open spline records form profile loops by their end point records. The reader first leaves out each curve with an end point that no other curve has, until no such curve is left. A connected component of the other curves is a profile loop when each of its end points has degree two. Two lines between the same two points bound no area and form no loop.

Type `d42f37f9d11115d3000847b00524dc09` stores a planar spline. After the planar-entity prefix it stores a type-2 point-reference list, a curve tail, seven handle words, a type-2 u32 list, `state:u32`, a primary spline curve, `curve_state:u8`, two type-2 auxiliary reference lists, three u32 values, `secondary_prefix:u8`, `secondary_present:u32`, `secondary_state:u8`, a secondary spline curve, and nine terminal u32 values. The curve tail is one type-2 reference list, empty in every record read, or a gate pair `n, 0` whose gate `1, 0` stores two type-2 reference lists, the first empty in every record read; the form is read from the bytes, since a list starts with the type-2 marker word and a gate with its count word. The seven handle words follow the tail.

A form-1 spline curve has this fixed prefix:

```text
form u32 = 1
degree u32
tolerance f64
knot_count u32
knot_value u32
scalar_width u32 = 8
```

This prefix is followed by `knot_count` f64 knots, `weight_count:u32`, `weight_value:u32`, `scalar_width:u32 = 8`, `weight_count` f64 weights, `pole_count:u32`, `pole_value:u32`, and `scalar_width:u32 = 8`. It then stores `pole_count` two-f64 poles. Its fixed tail is:

```text
pole_tolerance f64
values u32[2]
interval f64[2]
terminal_value f64
scalar_width u32 = 8
```

The poles use internal centimetres. The degree is positive. The knot vector is the full nondecreasing vector, with `knot_count = pole_count + degree + 1`. `curve_state = 2`, curve values `1, 1`, equal primary and secondary curves, equal first and last poles, and clamped endpoint knots define a closed periodic polynomial spline. Each endpoint knot has multiplicity `degree + 1`. Its interval is the knot domain from knot `degree` through knot `pole_count`, with a lower first value than last value. The listed points are not the spline's control polygon or its two boundary endpoints. In this closed branch, the curve tail is the gate pair `0, 0`; the seven handle words, the three auxiliary values, both secondary one-byte values, the spline state, the weight count, the weight value, and the curve terminal value are zero. The nine terminal u32 values are `2, 0, 0, 0, 0, 0, 0, 0, 0`; `pole_value` equals `pole_count`.

The endpoint-bound open cubic form has segment major version 23 and `entity_flags = 0x40`. Its two point references select distinct point records in the owning sketch. The point list and the u32 point-value list have type 2 and metadata `2, 0`. The point-value list is `0, 1`. The first point position equals the first primary pole, and the second point position equals the last primary pole. The first and last poles differ. Increasing knot parameter runs from the first point to the second.

This open form has equal primary and secondary arrays. It uses the spline curve prefix, knot lane, pole lane, and tail above with these controls:

| Field | Value |
| --- | --- |
| Curve tail | One empty type-2 reference list |
| Handle words | Seven zero u32 values |
| Spline state | `0` |
| Curve state | `2` |
| Auxiliary lists | Two empty type-2 lists |
| Auxiliary values | `0, 0, 0` |
| Secondary prefix, presence, and state | `0`, `1`, `0` |
| Nine terminal values | `2, 0, 0, 0, 0, 0, 0, 0, 0` |
| Array form and degree | `0`, `3` |
| Array tolerance | `1e-9` |
| Knot value | `knot_count` |
| Weight count and weight value | `0, 0` |
| Pole value | `8` |
| Pole tolerance | `1e-12` |
| Curve values | `1, 1` |
| Curve terminal value | `0` |

The open cubic knot vector has `knot_count = pole_count + 4`. Each endpoint knot has multiplicity four. Its interval is the full nonempty knot domain from knot 3 through knot `pole_count`. The curve is polynomial and nonperiodic.

The u32 list after the handle words orders the listed points along the curve. Its entries are indices into the point-reference list, and its first and last entries select the curve's end points. Outside the two forms above, the reader projects the primary spline curve when all of these hold: the primary and secondary curves are equal; the primary curve is a clamped polynomial B-spline over its whole knot domain, that is, `knot_count = pole_count + degree + 1` nondecreasing knots with each end knot repeated `degree + 1` times and the interval equal to the domain from knot `degree` through knot `pole_count`; the order list holds at least two entries, each a valid index into the point-reference list; and the two selected end points are point records of the owning sketch, of the same save version, whose positions equal the first and last poles within the kernel linear tolerance. A point order that starts and ends on the same point reference requires equal first and last poles. A point order that selects two point records admits equal and unequal end poles. The projected curve is periodic when its first and last poles are equal and nonperiodic otherwise. This reading uses the stored arrays and point order independently of `curve_state`; the state remains in the native record. A record whose interval trims the knot domain, whose primary and secondary curves differ, or whose selected end points do not resolve stays native and is reported with the loss `sketch.spline-curve-native`.

Type `46737b31d3117c7a60001cb3d1c1fbb0` stores a planar curve member. After the planar-entity prefix it stores a type-2 point-reference list. In segment major version 16, a reference member omits the auxiliary lists and stores `state:u32 = 1`, `tag:u8 = 0`, and `value:u32` and ends the record; the curve is not stored in the record. Otherwise the point-reference list is followed by the auxiliary lists, `body_kind:u32`, `state:u32`, and a body. The auxiliary lists use the line encoding: one type-2 list, or a u32 gate pair. Gate `0, 0` stores no list. Gate `1, 0` stores one or two type-2 lists. Body kind 5 stores `value:u32` and ends the record; the curve is not stored in the record. The segment that holds the member also holds one record of type `5c5945f6d5113313100060a6bba647b5` whose payload is a short prefix followed by an ASM BinaryFile stream. The `value` of a body-kind-5 member or a reference member is the entity key of one `intcurve-curve` record in that stream: the LONG at token 1 of the record. Body kind 4 stores one curve:

| Field | Type |
| --- | --- |
| `form`, `degree` | u32 each |
| Tolerance | f64 |
| `knot_count`, knot value, scalar width `8` | u32 each |
| Knots | `knot_count` f64 values |
| `weight_count`, weight value, scalar width `8` | u32 each |
| Weights | `weight_count` f64 values |
| `pole_count`, pole value, scalar width `8` | u32 each |
| Poles | `pole_count` two-f64 poles |
| Pole tolerance | f64 |
| Curve values | u32[2] |
| Interval | f64[2] |
| Terminal value | f64 |
| Scalar width `8` | u32 |

The curve body ends the record. `weight_count` and `pole_count` bound separate lanes. Each lane must fit inside the record boundary. An empty weight lane permits the polynomial reading. A nonempty weight lane with one weight per pole permits the rational reading. Other weight counts leave the weight association unresolved. Poles use internal centimetres. The record grammar preserves the state, form, lane control values, curve values, interval, terminal value, and the order of every lane. The point list and auxiliary lists precede either body kind. The scalar width of each lane and the final scalar width are `8`.

A body-kind-4 member curve projects as a planar NURBS curve when `state = 0`, `form = 1`, `curve values = 1, 1`, `terminal_value = 0`, the weight lane is empty (`weight_count = 0`, `weight_value = 0`), the knot vector is a clamped nondecreasing vector of `pole_count + degree + 1` knots over the full interval from knot `degree` through knot `pole_count`, and the two point references in `points` resolve to point records of the same sketch and save version whose positions equal the first and last poles within the kernel linear tolerance (`1e-6` internal centimetres). When the first and last poles are equal, the projected curve is periodic and forms a closed profile by itself; otherwise the two point references must be distinct and supply the curve's end points. The curve of a body-kind-5 member or a reference member is the spline curve of the `intcurve-curve` record that its `value` names. When the record sense is true, the curve is reversed and its parameter is negated. The two bounds that end the record then select the part of the curve that is the member. The kernel curve is in model space. The inverse of the transform of the owning sketch gives its position in the sketch plane, and each pole must be at most `1e-6` internal centimetres from that plane. The reader directs the curve from the first point reference in `points` to the second, and reverses it when its ends agree with the two points in the opposite order. Its ends must agree with these points within the larger of `1e-6` internal centimetres and the fit tolerance that the spline curve stores. When only the fit tolerance makes the ends agree, the reader states the kernel curve and charges `sketch.member-curve-fitted`. When the two point references are equal, the first and last poles must be equal within `1e-6` internal centimetres, and the curve is periodic. The reader uses this rule only when the segment holds exactly one such kernel record and exactly one `intcurve-curve` record in its stream has the key. Any other member curve stays native with `sketch.member-curve-native` (or `sketch.member-curve-weights-native` when `weight_count` is nonzero and differs from `pole_count`).

Type `f316de64d111a8f1000838b1d2dddc09` stores a projection link from a sketch curve to the model edge the curve was projected from. It starts with the state content header without stamps. After the header it stores `value:u32`, a curve reference, a transform reference, an edge-item reference, and `kind:u16`, in that order, and ends there. The curve reference selects a curve entity of the same segment, the transform reference selects a transform record of the same segment, and the edge-item reference selects a type `82695c37d111516b0008a1ba32a3dc09` edge item of the same segment. The kind code names the curve's record type: 23 a line, 11 a circle, 17 an ellipse, 54 a planar curve member. The `value` word holds 2, 3, or `0xffffffff`; its role is not established, and the reader retains it.

A projection link states the curve as an entity derived from model geometry when all of these hold: the kind code names the record type of the curve the curve reference selects; the edge item is explicit, that is, its index-reference list holds one source index, its index-reference value is −1, and its final value is 0; and a type `534d8790d011f8d10008cabc0663dc09` edge naming selector of the same segment stores that source index in its content header. The neutral form is then a derivation that projects the source edge, the source selection names the selector by its source index as the edge picks of feature operations name their selectors, and the solved curve is the stored curve. A link that fails any of these conditions leaves the curve free geometry and reports the loss `sketch.projection-source-unresolved`.

Type `9e146d7cd1115bd5000847b00524dc09` stores a spline-point relation. After the constraint header it stores a spline reference and a point reference, in that order. When both operands resolve, the constraint maps are empty, and the stored point lies on the stored polynomial spline within the kernel linear tolerance of `1e-6` internal centimetres, the relation is coincident. The record stores no driving dimension. A nonempty map keeps the relation native and reports `sketch.constraint-map-native`. The loss `sketch.spline-point-native` counts a relation that remains only where both operands resolve and the point does not lie on the polynomial curve. A relation that a later step drops, because its sketch stays open, does not add to that count. A relation whose spline does not resolve to a polynomial curve, whose point has no stored position, or whose point does not lie on the curve stays native. Its curve parameter stays unresolved.

Type `184d8790d011f8d10008cabc0663dc09` stores a compressed 4-by-4 sketch transform after the content header. An optional u32 value `0x203` precedes two u16 masks. For matrix element bit `b`, a clear zero-mask bit and clear value-mask bit select one following f64. A clear zero-mask bit and set value-mask bit select positive one. A set zero-mask bit and clear value-mask bit select zero. Both bits set select negative one. Explicit values occur in row-major order. Translation values use internal centimetres.

Type `40df52ced011d0d20008ccbc0663dc09` stores a sketch direction. It adds `entity_flags:u32`, `parameter:f64`, an optional u32 extension, and a three-f64 direction vector after the content header. The transform's first column is the sketch u-axis. Its third column and the direction vector are the same oriented plane normal. The last matrix row is `[0, 0, 0, 1]`.

A planar constraint starts with the content header, `state:i32`, and a group reference. Segment major versions 15 and 16 store the parameter reference immediately after the group reference. Segment major versions 17 through 22 store two type-6 maps before the parameter reference. A type-6 map starts with u16 values `6, 0x3000` and a u32 count. A nonempty map then stores two u32 metadata values. The first map stores reference/f64 pairs. The second map stores reference/reference pairs. The parameter word is a parameter reference only when its top bit is set; an unqualified word is a plain number and names no parameter. A dimension constraint stores a qualified reference to the parameter record that drives the dimension, and the record's stored value equals the dimension measured on the solved geometry. A geometric relation stores the unqualified word 16 or the null word 0, and the record at the ordinal an unqualified word 16 would select is not a parameter record.

Coincident, tangent, perpendicular, distance, circle-center, and midpoint relations can store a solver hint in the two constraint maps: in each map, at most one entry for each of the relation's two operands. A scalar entry keyed by a line operand is a normalized line parameter, a scalar entry keyed by a circle or arc operand is an unwrapped angle in radians about the circle center, and a scalar entry keyed by a polynomial spline operand is a curve parameter in the spline's knot domain. A reference-map value is null, except in a tangent, perpendicular, or spline-point coincident relation, where it is the unqualified end-hint code `0`, `1`, or `2`. For a line operand of a tangent relation, 1 and 2 state that the tangency is at the start or the end of the line, and 0 that it is between them. For a coincident relation between a resolved polynomial spline and a point, the reader admits the end-hint code `1` or `2` keyed by the spline operand when the scalar map entry keyed by the spline operand lies in the spline's knot domain and evaluates on the polynomial spline within the kernel linear tolerance of the point operand. The hint does not change the relation.

A relation whose nonempty maps hold no solver hint of these forms transfers as a native relation when every operand reference selects a transferred entity of one sketch. The native relation states the kind as `inventor:<kind>`, the operand references, and the state, flag, and orientation words of the record. A dimension relation whose parameter reference selects no transferred parameter record transfers the same way and states no parameter binding; when only its maps stay unresolved, a resolved parameter binding is kept. The reader reports these transfers with the losses `sketch.constraint-map-native` and `sketch.dimension-parameter-native`. Circle parameters, block groups, and polygon control relations do not transfer under this rule. A polygon relation transfers as an equal-length constraint when the regular-polygon rule below holds, and otherwise stays native. A relation whose operand references do not select transferred entities of one sketch stays an unresolved sketch member.

Constraint types `944d8790`, `954d8790`, `964d8790`, `974d8790`, `984d8790`, and `994d8790` with the same remaining 12 identifier bytes as the planar-sketch type encode coincident, parallel, perpendicular, tangent, horizontal, and vertical relations. Coincident stores two entity references. Parallel and perpendicular store two entity references and a u16 orientation. Tangent stores two entity references and an optional u32 extension. Horizontal and vertical store one entity reference and a u8 state.

Types `00c0ac00d1115fe0800066b1e13554c7` and `40ff8336d1115fe0800066b1e13554c7` encode horizontal and vertical distance dimensions. Each stores two entity references, a replacement parameter reference, and four u32 values after the constraint header. Type `00b71b67d11168e0800066b1e13554c7` encodes a radius dimension and stores one u32 state, an entity reference, and four u32 values. Type `e096df74d11169e0800066b1e13554c7` encodes a diameter dimension and stores an auxiliary word, an entity reference, and four u32 values; the auxiliary word is the unqualified word 16 or the null word 0 in the records read. The constraint-header parameter drives radius and diameter. The replacement parameter drives horizontal and vertical distance.

Type `6d37c743b54853fb86f913920029b0d0` is a circle parameter. It uses the layout of the radius dimension: after the constraint header it stores one u32 state, an entity reference, and four u32 values, and it ends there. The header maps are empty and the header parameter reference is non-null. The entity reference selects a circle record of the sketch that lists the constraint. The record stores a parameter reference and a circle reference, and the circle record keeps the geometry of the circle. The reader keeps the record native and reports it with the loss `sketch.circle-parameter-native`. A sketch that lists a circle parameter stays closed when it is the only sketch of the segment that lists the record, it lists the record once, and the entity reference selects a circle record whose sketch reference names that sketch. Any other form keeps the record an unresolved sketch member.

Type `008c10e1d11102e680006db1e13554c7` binds a circle, an arc, or an ellipse to its center-point entity, which the curve's own center reference also selects, or binds two circular entities (circles or arcs) as concentric when both centers agree within the kernel linear tolerance (`1e-6` internal centimetres). Type `d07d2c44d11189e680006fb1e13554c7` gives two circular entities equal radii. Type `e0c281c6d11110e680006eb1e13554c7` gives two lines equal lengths. Each stores its two ordered entity references after the constraint header.

Type `58850511d211e39560000cb38932edb0` encodes a distance dimension. After the constraint header it stores `value:u32`, two entity references, and six f64 values. The constraint-header parameter drives the Euclidean distance between the two entities: between two points, from a point to a line's carrier, or between two parallel line carriers. When an operand is a line whose entity flags include bit `0x8000`, the parameter value is twice that distance.

Type `100a0d59d111cae680006fb1e13554c7` encodes an angle dimension between two lines. After the constraint header it stores `value:u32`, two line references, two f64 values, and `flags:u16`. The constraint-header parameter, in radians, is the angle swept from the first line's direction to the second's on the solved geometry: the second direction is reversed where exactly one of bits `0x2` and `0x8` of `flags` is set, and the sweep runs clockwise about the sketch normal where an odd number of bits `0x2`, `0x8`, and `0x10` are set. The reader states the ordered line operands and parameter as a neutral angle dimension and states the sector as a directed sector where the swept angle equals the parameter's stored value; otherwise the sector selector remains native as `inventor:angle-flags:<flags>` and carries the loss `sketch.design-constraint-native`.

Types `bf70e821d011d0d20008ccbc0663dc09`, `b07b170fd11196e680006fb1e13554c7`, `c0a3558fd1115ee0800066b1e13554c7`, `5052da64d1115ee0800066b1e13554c7`, `e07b9a5ad1115de0800066b1e13554c7`, and `107cdd0dd1119ce680006fb1e13554c7` encode midpoint, fix, horizontal-alignment, vertical-alignment, collinear, and symmetric relations. A midpoint relation stores the unqualified word 16 or the null word 0 in the parameter field and transfers as the neutral midpoint relation with no parameter. After the constraint header:

- midpoint stores a line or arc reference and a point reference, followed from save version 20 by `value:u32`; in the neutral midpoint form the value is 0 and the point is the midpoint of the curve;
- fix stores one entity reference;
- horizontal alignment stores two point references; the points have the same v coordinate;
- vertical alignment stores two point references; the points have the same u coordinate;
- collinear stores two line references and `state:u16`; the lines lie on one infinite line;
- symmetric stores two entity references and an axis line reference; the axis line's carrier reflects the first entity onto the second.

Type `384853529f445255e1e1dab410eb06c4` is a regular-polygon record. It starts with the planar-entity prefix and then stores a reference-entity reference and `value:u32`. The reference entity is the polygon's center point, or a line. Separate line entities define the polygon's edges. Type `1f89dbfbd84778b6b0967285c7ec8bb9` is a polygon relation. After the constraint header it stores two entity references, the polygon's reference entity, the polygon-record reference twice, and two u32 values. The two entities are consecutive polygon edges or consecutive polygon vertices. Type `845c3bbfd2112ae960004bb38932edb0` is a polygon control relation. After the constraint header, which ends with a parameter reference, it stores `value:u32`, the polygon's reference entity reference, two vertex-point references, the position of a vertex point as two f64 values, and three bytes. The two vertex-point references repeat one polygon vertex point in the records that show the pattern; the format does not state this as an invariant. The reader keeps both references and does not treat a record whose references differ as malformed. It reports such a record with the loss `sketch.polygon-control-vertices-differ` and retains it without the repeated-vertex reading. Both references must resolve. Separate planar entity records store every vertex point and every vertex curve or edge of the polygon; the control relation defines none of them, so it does not affect whether the sketch closes. When the polygon reference selects a point, every polygon relation that names the polygon record uses that same point as its reference, the point operands of those relations are the vertices of one regular polygon centered on that point, and the sketch stores one line on each side of that polygon, those lines are the polygon edges. A polygon relation whose two entities are lines of those edges transfers as an equal-length constraint. A polygon relation whose two entities are vertices of that polygon names vertices that the edges already join, and the relation adds no constraint. That polygon record reports no `sketch.curve-native` loss. The polygon record's `value` word is not a vertex count. The equal-length reading takes neither that word nor the relation's two trailing u32 values as operands: the regular-polygon test checks the stored geometry, and the words stay in the native records with their role unresolved (DE-03). A polygon record that fails this test stays native with the loss `sketch.curve-native`, and its relations stay native. The polygon control relation's reference selects a point. The control relation's `value` word and three flag bytes stay unresolved (DE-03). The loss `sketch.graph-open` counts sketch records that do not transfer. Its sketch count is the number of those records. A native entity or constraint does not charge this loss when every sketch record transfers.

Type `bc144b4ed211fea4600010b38932edb0` encodes an equal-distance relation. After the constraint header, whose parameter is null, it stores two pairs of line references. The lines of each pair are parallel, and the two pairs have the same separation.

Type `637dc972644f10ae9bfa398be861dd47` is a rectangular sketch pattern. No member array lists it. After the state content header it stores:

```text
state i32                       -1
members                         map of (member reference, instance reference) pairs
sketch reference                sketch that lists the members
list                            type-2 list, empty in the defined form
flags u8[3]                     0, 0, 1 in the defined form
value u32                       1 in the defined form
instance_count u32
instances reference[]           instance_count values, the seed instance first
direction reference             line of the sketch
second_direction reference      null in a pattern of one direction
sense i32                       1 or -1
second_sense i32                1 in a pattern of one direction
spacing_parameter reference
second_spacing_parameter reference
anchor reference                record of type 384853529f445255e1e1dab410eb06c4
direction_state u8[6]           all 0 for sense 1; 0, 0, 0, 0, 1, 0 for sense -1
count_parameter reference
second_count_parameter reference
spacing f64                     internal centimetres
second_spacing f64
```

The keys of the member map are the points and curves of the pattern, and each value is the instance that holds the key. The anchor is an entity of the sketch with the grammar of the regular-polygon record: its reference entity is the direction line, and its `value` is the qualified reference of the pattern. A polygon relation that names the anchor pairs a member with its source. Its first reference is a member of instance `n`, its second reference is the matching member of instance `n - 1`, its reference entity is the direction line, and its two u32 values are 1 and the qualified reference of the pattern. The member of instance `n`, counted from 0 at the seed, is the seed member moved by `n * spacing` along the stored direction of the line, or against it when `sense` is -1.

The reader transfers a pattern of one direction as a linear sketch pattern. It takes the instance count from the instance list and the pitch from the spacing parameter. The transfer needs all of these conditions:

- the stored spacing equals the value of the spacing parameter;
- each member of each copy has one polygon relation to a member of the instance before it;
- no other relation names the anchor;
- each copy is at its position within `1e-5` millimetres.

The pattern then states the anchor and its polygon relations, and the reader reports no `sketch.curve-native` loss for the anchor. When a pattern fails one of these conditions, has a second direction, or stores another control value, the anchor and the relations stay native.

Sketch blocks use these record types. Type `4c12f14c1d4f0fb4d3f80f8244528fcb` is a block instance. It starts with the planar-entity prefix and then stores a block-definition reference, a block-group reference, u16 value and zero masks, the explicit values of a 3-by-3 placement matrix, and `value:u32`. The masks select the matrix cells in row-major order with the rule of the sketch transform record; mask bits above bit 8 are clear. Type `7e71a918ee49612a268c549c6584f7fe` is a block member link. It starts with the planar-entity prefix and then stores a type-2 list of the block instance and the reference of one sketch point or line that the instance contains. Type `cf8d56f2324a27ddb666f1894a9d1617` is a block group. It stores the constraint header without its parameter reference, followed by a type-2 list of the block instance and its member links.

A block instance places the curves of its block definition in the sketch that lists the instance. The sketch reference of each definition entity is the block definition. The placement matrix maps the definition point `(x, y, 1)` to the sketch point in internal centimetres, and its upper-left 2-by-2 part is orthonormal. A placed arc runs counterclockwise in the sketch, so a matrix with negative determinant exchanges the arc's start and end points. The instance gives the curves it places associative identifiers that no entity-style link stores. The base identifier is the maximum of the instance's associative identifier and all entity-style associative identifiers in the sketch, and the first placed curve takes the base identifier plus 1. The full circles of the definition take one identifier each, ordered by the associative identifier of the definition curve's entity-style link (with unlinked curves last) and then by record order. Then each other curve of the definition, in the same order, takes one identifier, followed by one identifier for each of its two end points that has no identifier yet. The identifiers that an ellipse, a spline, or a member curve takes are not established, so the reader names no placed curve of a definition that holds one by its identifier.

Type `c4aaa4865f4a916625d4ae83c3122a26` is a block definition. After the state content header it stores:

```text
state i32
count_value u32
entities                        type-8 list of the entities and relations of the block
transform reference             as in a planar sketch
direction reference             as in a planar sketch
values u32[2]
auxiliary                       type-2 list
instances                       type-2 list of the block instances
insertion reference             point of the definition
identifier u8[16]
trailing u32
```

A record of type `d5260222234b0c07c328159fff503432` is the block folder of a part. The participants of its feature label are the block definitions of the part. The feature label of a block definition states the name of the block.

The reader transfers a block definition of a PmDc segment as a block sketch. The feature of that sketch has the name of the block and is a member of an unordered group that has the name of the folder. The definition transfers only when exactly one folder label lists it and when each record of its `entities` list projects as an entity or as a typed relation, with no record listed twice.

An instance of a transferred definition is a block-instance entity with the placement matrix of the record. Each curve that it places states the instance and the definition curve that it shows. The instance transfers only when its `value` is 1, each curve of the definition is placed, and its block group lists the instance, each member link of the instance, and no other record. A relation of the host sketch that names a member link has the placed curve of the linked definition curve as its operand. The reader states a member link in full when each relation that names it is a typed relation. An instance or a member link that fails its rule stays native with the loss `sketch.curve-native`, and the placed curves stay curves of the host sketch.

In segment major versions 15 through 31, type `dad8e93ad4113a2cc000ad967a14684f` is a spatial sketch. Its state content header is followed by `state:i32`, `count_value:u32`, a type-8 entity-reference array, `values:u32[2]`, `lower:f64[3]`, and `upper:f64[3]`. The record ends after `upper`. The two triples are the lower and upper corners of the sketch bounds in model-space internal centimetres. The entity array contains geometric entities, constraints, and helper records. A record that this grammar does not consume exactly stays unread.

A spatial point uses type `3edf52ced011d0d20008ccbc0663dc09` and the work-point grammar in section 13. A spatial line uses type `896cf08ed1113c0460007cb801f31bb0` and the work-axis grammar in section 13. In both forms the record stores two u32 values after `entity_flags` — 0 and the packed spatial-sketch reference — and segment major versions above 21 add a third u32 value, 0. The spatial sketch's entity array contains the point or line reference. A spatial line has two point references in its type-2 list, an absent `0x203` marker, and state 1. The origin equals the first point, and origin plus span equals the second point, within kernel tolerance. The reader transfers the two listed points as the start and end roles of the line only where each point is a transferred entity of the sketch and its position agrees with the corresponding line end within the linear tolerance. The points, origins, and spans use the model coordinate frame. A curve entity-style link names the spatial line through its owner reference and associative identifier.

A spatial arc or circle uses type `6a71439ed211a50f600084b7b035c3b0`, the type an annotation reads as an edge item; a spatial sketch tells the two readings by its entity array. After the content header the record stores `entity_flags:u32`, the same u32 values as a spatial point (the second is the packed spatial-sketch reference), a type-2 list of its two end points, `center:f64[3]`, `normal:f64[3]`, `direction:f64[3]`, `radius:f64`, `start:f64`, and `end:f64` (radians), and a reference to the center point, and ends there. The normal and the direction are unit vectors and square to each other. The arc runs counter-clockwise about the normal from the start angle to the end angle: the point at angle `t` is the center plus `radius` times (`cos t` along the direction plus `sin t` along the normal crossed with the direction). The two listed points lie at the start and the end angle. The reader transfers the listed points as the start, end, and center roles of the arc only where each point is a transferred entity of the sketch and its position agrees with the arc within the linear tolerance. The reader transfers the arc as a bounded circle carrier with the angle interval; a record whose frame is not orthonormal, whose radius is not positive, or whose end angle is not above its start angle stays native with the loss `sketch.spatial-member-native`.

A spatial spline uses type `deab447cd2117a2560008cb7b035c3b0`. After the content header the record stores `entity_flags:u32`, the same u32 values as a spatial point (the second is the packed spatial-sketch reference), a type-2 list of points, `state:u32`, a stored curve block, and a retained tail whose fields are not resolved (DE-06). The first two listed points are the curve's end points. The curve block stores `form:u32`, `degree:u32`, `tolerance:f64`, `knot_count:u32`, `knot_value:u32`, `width:u32`, `knots:f64[knot_count]`, `weight_count:u32`, `weight_value:u32`, `width:u32`, `weights:f64[weight_count]`, `pole_count:u32`, `pole_value:u32`, `width:u32`, the poles as three f64 values each, `pole_tolerance:f64`, `values:u32[2]`, `interval:f64[2]`, and `terminal_value:f64`. Every width is 8. The records read have form 0, an empty weight lane, values (1, 1), `knot_value` equal to `knot_count`, and `pole_value` equal to `pole_count`. The knots are clamped: `knot_count` is `pole_count + degree + 1`, the first `degree + 1` knots are equal, the last `degree + 1` knots are equal, and `interval` equals `knots[degree]` and `knots[pole_count]`. The first pole equals the first listed point and the last pole equals the second listed point, within kernel tolerance. The reader transfers the spline as a bounded polynomial NURBS carrier with the interval as its range and the first two listed points as its start and end roles, only where all these conditions hold and each listed end point agrees with its end pole within the linear tolerance; any other spline stays native with the loss `sketch.spatial-member-native`.

A spatial route line uses type `985da4c137478803bf8dee8b5f1a5dc9` and the work-axis grammar of section 13, with three point references in its type-2 list. The first point equals the origin, the second point equals the origin plus the span, and the third point equals the origin plus half the span, within kernel tolerance. The reader transfers the route line as a bounded line with the first two listed points as its start and end roles, only where all three listed points agree with the stored origin and span within the linear tolerance; any other route line stays native with the loss `sketch.spatial-member-native`.

A spatial ellipse arc uses type `6b71439ed211a50f600084b7b035c3b0`. After the content header the record stores `entity_flags:u32`, the same u32 values as a spatial point, a type-2 list of its two end points, `center:f64[3]`, `major_direction:f64[3]`, `minor_direction:f64[3]`, `major_radius:f64`, `minor_radius:f64`, `start:f64`, and `end:f64` (radians), and ends there. The two directions are unit vectors and square to each other, the major radius is at least the minor radius, and the end angle is above the start angle. The point at angle `t` is the center plus `major_radius` times `cos t` along the major direction plus `minor_radius` times `sin t` along the minor direction. The two listed points lie at the start and the end angle. The reader transfers the ellipse arc as a bounded ellipse carrier whose axis is the major direction crossed with the minor direction, with the angle interval as its range and the listed points as its start and end roles, only where the frame is orthonormal, both radii are positive and ordered, the end angle is above the start angle, and each listed point agrees with the curve within the linear tolerance; any other ellipse arc stays native with the loss `sketch.spatial-member-native`.

A spatial copied curve uses type `43ad860b1c42694ae0e0deaab16e7154`. After the content header the record stores `entity_flags:u32`, the same u32 values as a spatial point, a type-2 list of end points, `value:u32`, and a retained tail whose fields are not resolved (DE-06). The record stores no curve geometry of its own, and the record it copies is not resolved. The reader retains the copied curve natively with the loss `sketch.spatial-member-native`.

A spatial relation uses the plain envelope: the state content header, `state:i32` (−1), a reference, a type-2 list of the relation's entities, a `u8` tag, the packed reference to the spatial sketch, two type-6 lists, and, on a point-on-curve record from segment major version 21, a trailing `u32` word. The reader tries the envelope with the trailing word and, where that read does not consume the record exactly, without it; the two reads differ in length, so at most one consumes the record. Type `318953c5d611980b45442da800425453` is a point-on-curve relation: its two entities are a point and a curve the point lies on. Type `1c0e244fd945b8fab23ad5af63db21a5` is a fixed relation: its one entity is locked in place. Type `05c57425394568b83ef5d1b50c90881b` is a center-point relation: its two entities are a point and a spatial arc or ellipse arc whose center coincides with the point. The reader transfers a point-on-curve relation as a coincident relation and a fixed relation as a fixed relation, each only where its operands resolve to transferred entities of the same sketch and, for a point on a curve, the transferred geometry agrees within the linear tolerance; any other relation stays native with the loss `sketch.spatial-constraint-native`. For a center-point relation, where the first entity is a transferred point and the second is a transferred spatial arc or ellipse arc of the same sketch whose center lies within the linear tolerance of the point, the point carries the center defining role of that curve without adding a duplicate constraint; any other center-point relation stays native with `sketch.spatial-constraint-native`. The reader reads the first entity reference as the point and the second as the curve; whether the record always stores them in that order is not settled (DE-60). For a bounded line, arc, or ellipse arc, the point agrees where it lies on the bounded interval within the linear tolerance. For a spline, the reader does not evaluate the curve: the point agrees only where it lies within the linear tolerance of a stored end pole, and any other point-on-spline relation stays native with the loss `sketch.spatial-constraint-curve-unevaluated`. Relation types without a read grammar stay native with the loss `sketch.spatial-member-native`.

## 13. Feature records

PmDc type `914d8790d011f8d10008cabc0663dc09` stores one feature record. Its fixed prefix contains the 22-byte content header, `state:i32`, `outline_value:u32`, and a type-2 property-reference list prefix. The ordered property references follow the list metadata. A final u32 value follows the reference list and ends the record.

PmDc type `24fd418fd211ac6e00082aab32a3dc09` stores an end-of-features record. Its 26-byte payload contains the 22-byte content header followed by `state:i32`. Section 12 states the header extensions of later segment major versions.

Feature property records use the same 22-byte content header. The following enumeration records add `type_value:i16` and `value:u16` and then end:

- `28be9a72d111440900084eba32a3dc09`: part operation;
- `297d6392d1113cb9000831bd0663dc09`: extent;
- `117ccd43d2119658a00021803603c8c9`: hole form;
- `2788f278c54dd7be4313b3986039b52e`: fillet form;
- `7339fdce7a4e4011bee343897908ba92`: auxiliary feature enumeration;
- `fb7982ef3347f24f718133968efffa3f`: face-motion mode.

Types `1990e1b8d311467bc000e39545df724f` and `1790e1b8d311467bc000e39545df724f` use the same enumeration grammar. Their type values are 3 and 4 respectively. Both use the versioned content header of section 12, including its stamps.

Type `3200aa7dd2112b836000f3a89dccefb0` stores the chamfer form. It adds the same `type_value:i16` and `value:u16` fields, followed by a zero u32 terminal value.

The part-operation, hole-form, fillet-form, and chamfer-form records use type values 5, 3, 2, and 2 respectively. Extent records use type value 11 from segment major version 15 through 21 and type value 12 from segment major version 22. Section 12 gives the type values of segment major versions 10, 12, and 13. The face-motion mode uses type value 2.

Type `284d8790d011f8d10008cabc0663dc09` adds a counted UTF-16LE name, `name_value:u32`, and a Boolean byte. The Boolean byte is 0 or 1. Types `91739422d11107cf000835bd0663dc09`, `71f23ed8d2115094a00049803603c8c9`, `ae70680ed14a1e86d76248b03c2a96e1`, and `dae9481bd211dc2c00083eab1b14dc09` add one type-2 reference list. They identify a boundary patch, feature dimensions, an object collection, and constant-radius fillet edge sets respectively.

Type `f1b2bc24d01121dd0008d0bc0663dc09` stores a face collection. After the content header it stores one type-2 reference list and ends. Each member names a distinct face-selection item of type `ccb59f50d1114f6b0008a1ba32a3dc09` in the same PmDc segment. The face collection and its items define a native selection independent of the current kernel topology.

Type `ccb59f50d1114f6b0008a1ba32a3dc09` stores a face item. After the content header it stores a type-2 `u32` index-reference list. An empty list selects no face and ends the record without a trailer. A nonempty list is followed by `terminal_value:i32 = -1`, then the record ends. The index values are native topology selectors, not one-based PmDc record references.

Type `7a25f2efd11105af000847b00524dc09` stores a selection list. After the content header it stores one type-2 reference list and ends. Each non-null member selects a record in the same PmDc segment.

Type `9f8f2a40d21120e66000aaabc8433cb0` stores a Boolean with an empty name. It starts with the versioned content header of section 12, including its stamps. The header is followed by `name_count:u32 = 0`, `name_value:u32 = 0`, and `value:u8`. The value is 0 or 1 and ends the record.

Type `dfd51dbbd1116e72000817bd0663dc09` adds a counted UTF-16LE name and three u32 values: the name value, nominal value, and model value. Type `474d8790d011f8d10008cabc0663dc09` adds one body reference. Type `3b2477a4d1118f96000826bd0663dc09` adds an entity-link reference and one u8 value. Type `2c9256724d4d6d709427fd964d84df16` adds transform, point, and value references.

Before segment major version 28, a feature label record with type `2ba4482bd2115864600074b79b49ebb0` starts with this 26-byte linked-element header:

```text
header_value u32
header_id u16
values u32[2]
owner_reference u32
parent_reference u32
next_reference u32
```

From segment major version 28, the record starts with this 30-byte linked-element header:

```text
header_value u32
header_id u16
values u32[2]
flags_extension u32 = 0
owner_reference u32
parent_reference u32
next_reference u32
```

The header is followed by `index:u32`, a type-2 participant-reference list, a counted UTF-16LE label, and a 16-byte class identifier. The label's code units can include unpaired surrogates. The owner reference identifies the labeled record. Each participant is a one-based record reference in the same PmDc segment. Other records with the same type identifier use different payload forms and do not satisfy the label grammar.

In PmDc segment major versions 25 and 28, a feature-label owner of type `751ade16744fe94fc498a8a8e89f29dd` has the state content header. Its `next` reference selects the label, whose owner reference selects this record. The body after the header contains:

```text
state i32 = -1
first_reference u32
work_plane u32
value u32
empty_list_marker u32 = 0x30000002  in version 28
empty_list_count u32 = 0            in version 28
references u32[5]
```

The first reference is null or selects type `1f96e5bede4c9ce1cfa35a9bdfda0947`. The work-plane reference selects type `42df52ced011d0d20008ccbc0663dc09`. The five references select types `303e4a7fd211d65e6000b3856c2387b0`, `1f02e78b324548a6bd6d4c90711db6d0`, `b431796169449384e3ad409bdebf7e05`, and `ae38b999d211c35b6000b3856c2387b0` twice, in order. Each non-null reference is qualified. The record ends after the references.

In PmDc segment major versions 25 and 28, type `c6b25a40954bd1c3e7ca9ca365917af4` has a state content header with a null `next` reference and a context that selects a parameter table. Its body after the header contains:

```text
state i32
sketch u32
second_reference u32
third_reference u32
```

The state is −1 or 0. The three references are qualified. The sketch reference selects type `114d8790d011f8d10008cabc0663dc09`. The second reference selects type `e096df74d11169e0800066b1e13554c7` or `58850511d211e39560000cb38932edb0`. The third reference selects type `751ade16744fe94fc498a8a8e89f29dd` or `e1c36665d24968ac24cea9b3cc6055cd`. The record ends after the third reference.

Type `154d8790d011f8d10008cabc0663dc09` is an entity-style link and also starts with the linked-element header. It then stores `value:u32`, `associative_id:u32`, and `entity_type:u32`. An entity-style link whose owner is a planar sketch entity gives that entity its associative identifier within the sketch. Entity type 1 marks a point, entity type 2 marks a curve, and entity type `0x08000000` marks a sketch block instance. A profile-selection record selects an entity-style link or a kernel-entity link through its entity-link reference.

Type `21750fccd1112780e38619962259017a` is a kernel-entity link. Its payload contains:

```text
header_value u32
header_id u16
selection_source u32
state u8
body_reference u32
entity_id u32
entity_type u32
```

The body reference selects a kernel-body record in the link's segment, of type `5c5945f6d5113313100060a6bba647b5`. The entity identifier selects one entity of that body. In the state-0 scalar-selection form, `selection_source` equals the content-header source index of the selection record that references the link. A PmBRep kernel-entity link uses the same payload grammar. Its body reference selects the active part kernel carrier. Its entity identifier is the nonnegative ASM body key of the stored body the link describes, and its state byte is the kind of that stored body (section 5.1). The kernel entity type is retained; its numeric value does not select the body.

A PmDc kernel-body record uses the record envelope and footer of the active part kernel carrier (§5). Its footer selected key is the record's own qualified reference. Its kernel bytes hold ASM profile bodies. A profile body contains wires or planar faces. The kernel-entity link of a profile selection selects the body whose ASM body key equals the link's entity identifier. Each closed wire or face boundary loop of that body is a profile boundary ring. An open wire is an edge chain with two distinct boundary vertices. Face loops store their edges through the ordered coedge references. Model-space lengths in these bodies use internal centimetres.

In PmDc segment major versions 10 and 13, an edge naming attribute of type `NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib` stores four integers after its five attribute-header values: 0, `associative_id`, 0, 2. Its naming type is the profile carrier schema. The selecting kernel-entity link has that schema as its `entity_type`. The associative identifier names the curve through its entity-style link in the consumed sketch.

A closed profile selection holds one or more closed loops for each selected key. Each of its edges carries one ASM naming attribute. The class chain `NMx_Generated_Brep_tag-NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib` stores five common attribute fields, followed by the integers `naming_type`, 0, `associative_id`, 0, and 2. The class chain `ATTRIB_CUSTOM-attrib` stores the same five common fields, the string `INV_NMX_GEN_TAG`, integer 1, and the same five naming integers. The value 2 marks an edge name. `naming_type` equals the entity type of the kernel-entity link. `associative_id` equals the associative identifier of the sketch curve that the edge comes from, in the sketch that the extrusion consumes: the identifier of the curve's curve-type entity-style link, or the identifier that a block instance gives a curve it places. The end points of each edge lie on that curve in the sketch plane, and the edge runs along the part of the curve between them. On a full circle, the point at the middle of the edge's parameter interval selects which of the two arcs between the end points the edge runs along. An edge whose end points lie at the end points of its curve runs along the whole curve. A full circle can run through more than one edge. Each of these edges carries the name of the circle, and the circle is then the only curve of the wire. Consecutive edges of a wire share an end point, and the last edge ends where the first one starts.

Type `1641d6aad211db2c00083eab1b14dc09` stores one constant-radius fillet edge set. The content header is followed by edge-collection, radius, selection-mode, and continuity references. The continuity reference is null or selects a Boolean record. From segment major version 23 a fifth reference follows; it is null or a `284d8790d011f8d10008cabc0663dc09` Boolean record. Type `514d8790d011f8d10008cabc0663dc09` stores an edge collection as a type-2 reference list after the content header. The members identify type `82695c37d111516b0008a1ba32a3dc09` edge-item records. An edge item stores a type-2 `u32` index-reference list after the content header, an `i32` when the list is not empty, and a final `u32`.

Type `4a374949d211001d00083bab1b14dc09` stores a fillet edge-selection enumeration. It adds `type_value:u32` and `value:u32` after the content header. Type value 4 and value 0 select explicitly listed edges. Type value `0x00020004` with value 0 is a second selection descriptor. The edge set, not its edge collection alone, identifies the native selection for this descriptor.

Types `b0e57031c44d11b78752d3b1418a889c`, `0c01850b8c40c86bc6333fbe4e0ec5d7`, and `65821c1ac94b1959b29e37b61b7e5407` have the same fields as type `4a374949d211001d00083bab1b14dc09`. The low half of the `type_value` word is the type value of the enumeration, and the high half is its value. The `value` word is 0. The type values are 3, 4, and 2 respectively. Section 13.15 gives the roles of the enumerations.

A single closed periodic polynomial spline is a whole profile ring when its named wire has one edge, the edge's spline degree and full knot vector equal those of the named sketch spline, its ordered poles map to the sketch poles in the sketch plane within the kernel linear tolerance, its parameter interval is the full knot domain, and both edge vertices equal the spline seam within that tolerance. The carrier and sketch curve have no rational weights. This join uses the edge's naming attribute and the consumed sketch's curve-type entity-style link.

Feature-label class identifiers `3111a90cd0118b83000819b00524dc09`, `dc15f7f1d1114205000830b00524dc09`, `3f7100f9d2118b6f6000f0a89dccefb0`, and `1a7d751fd2119c54a00020803603c8c9` identify extrusion, fillet, chamfer, and hole records respectively. Feature-label class identifier `b54dd6f6d311c4966000f2b21d6eefb0` identifies a sheet-metal corner round. Its feature record uses the constant-radius edge-fillet slots and rounds the selected edges. Feature-label class identifier `8598cc98d311eba86000f4b21d6eefb0` identifies a sheet-metal corner chamfer. Its feature record uses the chamfer slots and chamfers the selected edges. Type `08dcddc3d311d0976000a7a99dccefb0` is a sheet-metal flange record. After the content header it stores `state:i32`, a type-2 reference list, and a u32 value. The list names the plate, bend, and corner feature records that form the flange, in that order. Type `b07438a0d4113812600018aa9dccefb0` is a contour-flange record with the same envelope and child order; section 13.5 defines it. Type `904bc1c4d311ff2860004da99dccefb0` is a sheet-metal face record with the same envelope. The one-plate form names one plate feature record; its label lists the planar sketch and that plate. The plate-and-bend form names the plate and bend feature records in that order; its label lists the planar sketch, plate, and bend. The flange label's participants are its planar sketch, plate, bend, and corner, in that order. The flange and face state headers have no content-header stamps.

The segment-major-29 one-plate face suffix occupies 28 bytes after the state content header. It stores `state:i32 = -1`, `marker:u16 = 2`, `signature:u16 = 0x3000`, `count:u32 = 1`, `metadata:u32[2] = [1, 16]`, one qualified plate reference, and `value:u32 = 0`. The segment-major-19 plate-and-bend face suffix occupies 32 bytes after the state content header. It stores `state:i32 = -1`, `marker:u16 = 2`, `signature:u16 = 0x3000`, `count:u32 = 2`, `metadata:u32[2] = [2, 0]`, qualified plate and bend references in that order, and `value:u32 = 0`. Each suffix ends after `value`.

A feature label with class identifier `c65f5855d311730c60003aa99dccefb0` labels a sheet-metal plate. A plate uses property slots 0 through 3 for its profile selection, direction, thickness-side control, and thickness parameter, slot 7 for an edge collection, and slot 8 for its feature dimensions. Type `473f20fcd11101cf000835bd0663dc09` is the plate profile selection and has the profile-selection layout. For a plate owned by the one-plate form of a `904bc1c4d311ff2860004da99dccefb0` face record, the direction is the normal of the face sketch. A Boolean thickness-side control selects thickness along this normal when false and against it when true. Type `69b9505efb4bbaa925c3dfa870817810` is a thickness-side enumeration. Its versioned content header, including stamps, is followed by `type_value:i16` and `value:u16`, then the record ends. Type value 2 selects thickness along the normal for value 0 and against it for value 1.

A plate with a surface-body reference in slot 6 has that body as its result. The result-collection plate form has 17 properties, null slot 6, a result object collection in slot 15, and a part-operation enumeration in slot 16. Part-operation value 1 creates a new body. With no bend operands, the plate is the closed profile region of its face sketch, thickened from the sketch plane by its thickness parameter on the selected side. A plate that names a record in slot 4 or in slots 9 through 13 is joined to an existing face by a bend.

An extrusion uses property slots 0 through 7 for part operation, boundary patch, direction, reverse direction, forward length, taper angle, extent, and symmetric extent. When the property list contains slot 23, that slot is null or it stores the same boundary-patch reference as slot 1. A null slot 23 names the boundary patch in slot 1 and adds no operand. A nonzero slot 23 that names a different record leaves the extrusion unread. A property list that ends before slot 23 leaves the extrusion unread. Slot 26 identifies the result object collection, and the 20-slot sheet-metal Cut stores the same collection in slot 19. That collection names the bodies the extrusion acts on: a new body names the body it makes, a cut, join, or intersection names the bodies it changes, and every body it does not name keeps the faces it had, also where the extruded material reaches it. The result collection names the targets of a cut, join, or intersection independently of the current body count. The direction vector supplies the travel direction. A true slot-3 Boolean negates it, except that an extent-7 extrusion that ends at a plane takes its side from the plane position, as the extent-7 target rule states. With zero direction controls (entity flags and parameter zero, extension absent or zero), the direction record stores no entity reference. If the resolved travel vector is parallel to the consumed sketch plane normal within the analytic frame tolerance, the reader states a profile-normal direction. Its reversal is true when travel is against that normal. Otherwise, or if the sketch plane does not resolve, the reader retains the resolved vector as a constructed direction. This rule also applies to surface extrusions. Part-operation enumeration values 1, 2, 3, and 4 mean new body, cut, join, and intersection. Extent values 1, 2, 4, 5, 6, 7, and 12 mean fixed dimension, symmetric fixed dimension, to next, through all, from-to, to, and a length from a start plane. A fixed dimension uses the slot-4 length. On a solid of extent 1 from the profile plane, with that length and no opposite side, negating the slot-5 taper gives the angle that narrows the outer profile along the travel. The profile cross-section lies in the profile plane. The reader states that angle as the end draft, states no start draft, and names the profile plane as the neutral plane. A drafted extrusion of any other extent, origin, or body form stays native (DE-25). To next stores no length. The first side of extent 4 stores its terminator in slot 24, a body-selection list with one reference to a surface-body record; slot 24 is null for extents 1 and 5. The travel ends on the first face of the terminator body that the profile meets along the travel direction. The terminator is the body the feature acts on when its reference is in the slot-26 result collection. Whether a terminator outside that collection is that body or another body is open (DR-1072), as is the terminator slot of a second side of extent 4. Extent 2 occurs only with a true symmetric-extent Boolean, and its length is the total travel split evenly around the profile plane. A true symmetric-extent Boolean with extent 5 extends through all material on both sides of the profile plane. Other extents with a true symmetric-extent Boolean are outside the supported branch.

The zero-control extrusion form has these operand values:

| Operand | Value |
| --- | --- |
| Slot-2 direction `entity_flags` | 0 |
| Slot-2 direction `parameter` | 0 |
| Slot-2 direction `extension` | Absent or 0 |
| Type `3b2477a4d1118f96000826bd0663dc09` profile-selection `value` | 0 |

A boundary patch contains profile-selection references. Its ordered selections identify the stored profile. Each selection's entity-link reference identifies its selected profile. A curve entity-style link of entity type 2 selects its owner curve. When that owner belongs to the consumed sketch and is its sole non-construction curve, a full circle, a closed ellipse, or a closed periodic polynomial spline states the outer loop of one region without holes. Point entities do not add a profile candidate. An open curve, multiple candidate curves, or an owner in another sketch keeps the native selection. The other entities and constraints of the consumed sketch have separate record identities. The feature label's sole participant identifies the owning planar sketch. Each profile selection is one or more closed rings of whole curves or parts of curves of that sketch. When a multi-edge wire carries an associative name that joins a different entity of the same consumed sketch or does not match that entity geometrically, each mismatched edge joins the unique non-construction curve of that sketch whose geometry matches the edge. A profile-selection record whose content-header flag bit 31 (`0x80000000`) is set starts a region, and its ring is the outer ring of that region. When the entity link of such a record matches several wires, a ring inside an odd number of the other rings of that record is an inner loop, and each other ring is an outer ring. A profile-selection record without the bit is an inner loop. Its ring is a hole of the innermost region selection whose ring contains it. A region selection whose ring lies inside the ring of another region selection is a region of its own: its ring is also a hole of the enclosing region, so the two regions cover the enclosing ring without overlap. One loop that a selection without the bit and a selection with the bit both select is one region. When the first selection of a boundary patch lacks the bit, or an inner-loop selection has no enclosing region selection, the rings of the patch bound the extruded region by containment: a selected ring that lies inside an odd number of other selected rings bounds a hole in the region of the innermost selected ring that contains it. A sketch loop that no selection selects and that lies inside that region is covered by the region: the region is the area inside its exterior ring minus the area inside each of its hole rings. A consumed sketch that has no closed neutral graph still carries each member that projects as a curve of that sketch, and its sketch feature stays unstated. A zero-value boundary patch whose selected rings join those curves states those rings as the solid profile. The same profile rule applies to a sheet-metal Cut whose operands the extrusion reading admits. A patch whose ring does not join a projected curve keeps the native boundary-patch selection, and the reader reports `feature.extrusion-profile-native`.

The extent-7 target is the work plane in slot 11, the model face recorded by a termination flag in slot 13 with a surface in slot 18, the model face recorded by a value-0 termination flag in slot 13 with a face item in slot 12, or the work point in slot 25. Exactly one of the four forms is present: a nonzero slot 11 occurs with null slots 12, 13, 18, and 25; the surface face form occurs with null slots 11, 12, and 25; the face-item form occurs with null slots 11, 18, and 25; the work-point form occurs with null slots 11, 12, 13, and 18. The work-plane form and a form-25 face surface define the terminating plane. The form-25 origin and the normal from its stored u and v axes are that plane's origin and normal in part coordinates. The end face of the solid after the feature lies in that plane. The reader states this plane as the extent and does not charge `feature.extrusion-target-face-native` for it. The surface record names no body face; that identity remains open (DE-12). A form-29 or form-73 face surface stores no frame, and its record does not identify the selected face. The reader charges `feature.extrusion-target-face-native` once for that surface. A face item stores one nonzero index value that names a face selector by source index. The selector pair joins a face revision as specified below. Solid extrusion targets join the naming form when the item ordinal agrees and the selector has state 0, or state 2 with exactly one owner. The joined face must supply a plane or circular-cylinder sample. The reader states the selector source pick, native item, and surface witness, and charges the face-join assumption losses, including `feature.face-join-state-assumed` for state 2. Without a joined sampled face, the item remains native with `feature.extrusion-target-face-native`. An extrusion of extent 7 travels towards the plane it ends on, whichever side of the profile plane that plane lies on; the slot-3 Boolean does not decide that side. A terminating plane that the travel from every profile point meets on one side of the profile plane states the side: one that lies ahead of the profile plane along the travel keeps the resolved travel, and one that lies behind it reverses the resolved travel. The decoder states that side from the plane position. It reports `feature.extrusion-plane-side-assumed` and keeps the stored slot-3 Boolean where the travel does not cross the terminating plane, where the profile meets it on both sides of the profile plane or in the profile plane, where the plane is not perpendicular to the travel and neither the curves of the consumed sketch nor the resolved curves of the selected profile bound the profile on one side, or where the consumed sketch plane does not resolve. When the travel direction is perpendicular to the profile plane and the point lies strictly ahead of that plane along the travel direction, the zero-control work-point form ends at a plane through the point. Its normal is the profile-plane normal oriented along the travel direction. Its u axis is the profile-plane u axis. The extent-6 extrusion starts at the work plane in slot 8, or at the face recorded by the termination flag in slot 10 and the surface in slot 17, and ends at the extent-7 target. The extent-12 extrusion starts at the work plane in slot 8, or at the model face recorded by the termination flag in slot 10 and the surface in slot 17, and runs the slot-4 length along the travel direction. Its start plane lies on either side of the profile plane, and the travel direction does not come from the start plane. The start plane and the plane at the recorded distance along the travel direction are planes of faces of the stored solid. The start work plane's frame is the frame of its work-plane record. A start record that is not a work plane or a form-25 plane surface leaves the extent unread (DE-53). Slot 30 holds a Boolean on extent-12 records only; its construction meaning is not established (DE-53), and the reader charges `feature.extrusion-start-control-unread` once for it. To next, through all, to, and from-to leave slots 8, 10, and 17 null. A second side of extent 12 runs the slot-27 length the other way from the same start plane. The start target has the same work-plane and form-25 face-surface forms. A form-25 start surface is the plane the extrusion starts on. The start face of the solid after the feature lies in that plane. The reader states that plane as the extent and does not charge `feature.extrusion-target-face-native` for it. An extent-6 termination can also select a zero-control form-29 or form-73 surface; the start plane and terminating surface are independent operands. A two-sided extrusion has an extent enumeration in slot 29. Slots 27, 28, and 29 hold the length, taper angle, and extent of the side opposite the extrusion direction.

Type `3edf52ced011d0d20008ccbc0663dc09` is a work point. After the content header it stores `entity_flags:u32` and two u32 values; segment major versions above 21 add one u32 value. Three f64 values follow: the point in internal centimetres. Two type-2 reference lists end the record. In segment major version 19, the work-point body before its two reference lists occupies 36 bytes. The zero-control work-point form has zero entity flags, zero u32 values, and two empty reference lists. The upper half of `entity_flags` is `0x02` on an origin-folder work point and on no other work point.

Type `fd24893dd211fa99000840ab0663dc09` is a termination flag. It adds one `value:u8` after the content header. An extrusion face target of the surface form requires value 1, and one of the face-item form requires value 0 and no surface in slot 18.

Type `f0801215d4119e8eef90a8ac7f9ac3ff` is a surface record. After the content header it stores three record references, `state:u8`, `form:u32`, and `value:u32`; segment major versions above 21 add one u32 extension value after the three references. Form 25 is a plane: nine f64 values follow and end the record. They are the origin, the u axis, and the v axis in internal centimetres. The plane normal is the cross product of the u and v axes. The zero-control extrusion face-surface form has three packed references equal to 0, state 1, form 25, value 0, and an absent extension through segment major version 21 or a zero extension from version 22. In segment major versions 15 through 21, the fixed face-surface fields of form 25 after the versioned content header occupy 93 bytes. From segment major version 22, the fixed face-surface fields of form 25 occupy 97 bytes, with the extension after the three references. The stored origin and axes define the selected face's planar carrier. Form 29 and form 73 are parametric surfaces. After `form`, they store `value:u32` and then class parameters of fixed length: 116 bytes for form 29 and 156 bytes for form 73, in every segment major version. A zero-control parametric surface has three null references, state 1, `value` 1, and an absent extension through segment major version 21 or a zero extension from version 22. The class parameters do not define the selected face. An extent-7 target whose termination flag has value 1 and whose slot 18 is a zero-control parametric surface selects a model face. The stored record does not identify that face. A surface record of any other form selects no termination.

Type `42df52ced011d0d20008ccbc0663dc09` is a work plane. After the content header it stores `entity_flags:u32` and two u32 values. Segment major versions above 21 add one u32 value. An optional u32 `0x203` and one u32 value follow. The record ends with nine f64 values: the origin, the u axis, and the v axis in internal centimetres. The plane normal is the cross product of the u and v axes. A work plane that owns a feature label is a browser node. A browser work plane whose u and v axes are orthonormal is a datum plane with that origin, u axis, and normal. A browser work plane with other axes stays a native work-plane feature with the loss `feature.work-plane-frame-native`. The upper half of `entity_flags` is `0x42` or `0x02` on an origin-folder work plane and on no other work plane.

Feature-label class `0009faf4d1110b2e60008eb801f31bb0` identifies a Face Draft (section 13.15). Feature-label class `8fbf948a9a407bc5f53dceaeadac7b53` identifies a Boundary Patch (section 13.14).

The extrusion construction rules above describe feature-label class `3111a90cd0118b83000819b00524dc09`. Feature-label class `f0a497e5d411d8841000faa5bba647b5` identifies a surface extrusion. Its form stores 30 property slots, or 31 slots whose slot 30 is null. It stores a part-operation enumeration with type value 5 and value 5 in slot 0. Slots 1 and 23 select the same boundary patch. Slot 16 selects a surface-body record of type `474d8790d011f8d10008cabc0663dc09`; slot 26 is null. The boundary patch selects a kernel profile body through its profile-selection and kernel-entity-link records. The selected body contains an open or closed wire.

The surface extrusion uses the direction, extent, termination-target, and dimension slots of the extrusion form above. Boolean slot 3 has the solid-extrusion polarity: true reverses the stored direction and false keeps it. Extent value 2 with a true symmetric Boolean is a symmetric distance about the profile plane. Every other extent is one-sided from the profile plane: a fixed distance (value 1) that runs the slot-4 length along the travel direction from the profile plane, through-all (value 5), or to a plane face (value 7, with the termination flag and plane surface of the extrusion face target). A fixed-distance form whose slot-5 taper angle is nonzero stays native. The stored sheet body of a fixed-distance form spans the slot-4 length along the travel direction from the profile plane. The face-to-face from-to extent (value 6) starts at the face that the termination flag in slot 10 and the plane surface in slot 17 record, and ends at the face that the termination flag in slot 13 and the plane surface in slot 18 record; both flags have value 1. The face planes need not be perpendicular to the travel direction. The travel direction crosses both planes. The travel line through every profile point meets the start plane before the end plane, and the sheet spans from the start plane to the end plane along the travel direction. The reader states each form-25 plane of that span as the extent and does not charge `feature.extrusion-target-face-native` for it. Slots 8, 9, 12, and 26 are null, and slots 10 and 17 are null in every other extent. Slot 14 is null, or it selects the surface-body wrapper that an earlier new-body solid extrusion stores in its result collection; that wrapper differs from the slot-16 wrapper. The form with a non-null slot 14 has the through-all extent. With a null slot 14, the feature has no input body. With a non-null slot 14, the through-all extent ends at the far side of the selected solid body, measured from the profile plane along the travel direction, with the solid body as it stands at the history position of the feature. In both forms the surface body in slot 16 is a new sheet body, and it is the result of the feature. Each profile selection of the boundary patch has value 0. The profile is the selection of the boundary patch in the consumed sketch; it does not state whether a closed ring is filled. A boundary patch with one profile selection can select a kernel wire that is an open path. When each edge of that path covers one whole curve of the consumed sketch, those curves are the profile, in path order. The reader states them. In every other case it states the selection when the consumed sketch has a neutral graph. It reports `feature.extrusion-profile-native` when the sketch has no neutral graph.

A rectangular pattern of a surface extrusion stores one generated instance for each copy that is not the seed. The instance is a generic feature record. Its label has the surface-extrusion class and an empty participant list, and the rectangular-pattern label lists the instance. The record has value 0, outline value 3, 4, or 9, and content-header flags `0x6200` or `0x6604`. Its property list has marker 2 and metadata `[4, 0]` or `[4, 16]`, and four qualified references. Slots 0, 1, and 2 are integer variables of type `dfd51dbbd1116e72000817bd0663dc09` with `name_value` 0 and equal nominal and model words. Slot 1 equals the content-header source index of one seed that the pattern record's participant list names. Slot 2 equals the content-header source index of the pattern. Slot 3 selects a surface-body wrapper of type `474d8790d011f8d10008cabc0663dc09` whose body reference is nonzero and unqualified. An instance with no browser history placement is not a separate history feature: the pattern states the operation. Slot 0, the extra bits of flag word `0x6604`, and the geometry of the copy have no further reading. An instance listed by a mirror, and an instance that the browser places as its own feature, stay native.

A constant-radius edge fillet has form value 0 in slot 11, null slots 1 and 10, a nonempty ordered edge-set collection in slot 0, and a result object collection in slot 15. Fillet form value 0 is an edge fillet. Each edge set supplies its own positive radius and edge collection. Selection type 4 with value 0 lists the exact edge items. The continuity Boolean of each edge set is false. A sheet-metal corner round can have a null continuity reference; this supplies no additional continuity condition. The fifth edge-set reference is absent, null, or a false Boolean. An edge item that stores an empty index-reference list selects no edge and has no blend face. The selector that selects such an item through its edge-item reference has no matching attribute in the construction-history archive. An edge collection selects the edges of its listed items and can also hold empty items. An edge set whose edge items all store an empty list selects no edge. A fillet whose edge items all store an empty list selects no edge. Section 12 states the segment-major-10 edge fillet, which has no form slot.

The qualified explicit-edge fillet control tuples are:

| Feature class | Slot 2 | Slot 3 | Slot 4 | Slot 5 | Slot 8 |
| --- | --- | --- | --- | --- | --- |
| Corner round | false | true | true | false | false |
| Edge fillet | true | true | true | false | false |
| Edge fillet | true | true | true | true | false |

Each of these slots is a qualified reference to a Boolean property.


Type `534d8790d011f8d10008cabc0663dc09` stores an edge naming selector. An edge item's index-reference values name selector `source_index` values in the same PmDc segment. They are not record ordinals or ASM entity indexes.

The fixed selector prefix after the content header contains `state:i32`, `enabled:u8`, `form:u8`, a body reference, `topology:u32`, `qualifier:u32`, and `naming_form:u32`. The direct edge form stores −1, 1, 5, a surface-body reference, the topology word, 0, and the naming-form word. The `topology` and `naming_form` words are equal, and each equals the `source_index` of the record that the body reference selects. In PmDc segment major versions 16, 17, 19, 20, and 21 the selector has no `qualifier` word. A type-8 integer array follows. Its one or more distinct nonzero values are generating features' content-header `source_index` values; the decoder reads up to 32 entries. The next type-8 integer array stores secondary names. A zero byte, an edge-item reference, a context reference, and `key:u32` end the selector.

The selector's edge-item reference selects its owning edge-item record in the same PmDc segment. An edge item with an empty index-reference list can be the target of this reference. The body, edge-item, and context references of the qualified direct form are qualified non-null references. Their target types are `474d8790d011f8d10008cabc0663dc09`, `82695c37d111516b0008a1ba32a3dc09`, and `4220e9ccd111c5710008a7ba32a3dc09`, respectively. An explicit edge item has a nonempty index-reference list, index-reference value −1, and final value 0. Each selected source index identifies a selector whose edge-item reference selects that item.

In a schema-44 ASM carrier, an `ATTRIB_CUSTOM-attrib` record has five common attribute fields followed by a family string and family values. The common fields are an attribute reference, a signed integer, two attribute-chain references, and the owning entity reference. The carrier schema and the stored schema of a matching attribute are equal. Family `INV_NMX_MATCHED_ATTRIB` stores the integers 1, 44, 1, `selector_source_index`, −1, `key`, and `qualifier`. The decoder does not read the qualifier when it joins a selector. An edge join reads the matching attributes whose owner is an edge record whatever the qualifier value and ignores the attributes of owners of another kind. A face join reads the matching attributes of face owners whatever the qualifier value and selects nothing when a matched owner is not a face record. The usual value is 0 on an edge owner and 1 on a face owner and on a vertex owner. A join through a value other than the usual value of the owner kind is charged `feature.edge-match-qualifier-assumed` or `feature.face-match-qualifier-assumed`. The pair (`selector_source_index`, `key`) joins the direct edge selector to its matching attribute. The owner reference identifies the edge record in the ASM entity-revision namespace. The attribute and edge can be in the construction-history archive rather than the active body. The first record of the archive snapshot is wrapped by the name chain `End-of-ASM-History-Section` ([asm.md §3.2](asm.md#32-delta_state-records)). The wrapped record can be any entity record, including a topology, geometry, or attribute record. An ACIS-branch carrier (`ACIS BinaryFile` signature) has the same archive grammar with the record names `Begin-of-ACIS-History-Data`, `End-of-ACIS-History-Section`, and `End-of-ACIS-data` ([asm.md §3](asm.md#3-history-partition)). The stored history preamble selects the record names, not the kernel signature. An `ACIS BinaryFile` carrier of save-format major 218 can store `Begin-of-ASM-History-Data`; its archive then uses `End-of-ASM-History-Section` and `End-of-ASM-data`. The section and end records have the names of the preamble branch. Its solved records and its archive records use one index sequence, as in an ASM-branch carrier. A schema-38 ACIS-branch carrier stores the class-chain naming attributes of schema 38, and its matching attributes join direct edge and face selectors by the rules of this section.

In a schema-44 carrier, generated naming families `INV_NMX_GEN_TAG`, `INV_NMX_SWEEPGENERATED_TAG`, `INV_NMX_BLEND_TAG`, `INV_NMX_FLANGE_TAG`, and `INV_NMX_BEND_TAG` have the same five common attribute fields. Families `INV_NMX_FEATURE_TAG`, `INV_NMX_SPLIT_VERTEX_TAG`, `INV_NMX_SPLIT_EDGE_TAG`, and `INV_NMX_SPLIT_FACE_TAG` have the same common fields. The family values of these families start with 1, 44, a positive source-name count, and that many ordered `(feature_source_index, name_value)` integer pairs. A count of 1 with name value −1 is the common form. The family-specific tail follows the pairs and can hold values that are not integers. The count bounds the pair vector. A count that is not positive or that is larger than the stored vector, a pair value that is not an integer, or a source index outside the unsigned 32-bit range makes the generated-name set incomplete. The source index names the generating feature, including a plate, bend, or corner. The owning entity reference names the attributed face, edge, or vertex. The remaining integers are part of the generated name. A generated source index identifies a naming contribution; it does not identify a browser history position or a body revision.

Family `INV_NMX_FEATURE_DEPENDENCY_ATTRIB` stores the integers 1, 44, 1, and `feature_source_index`. It and `INV_NMX_MATCHED_ATTRIB` store no source-name pair vector and are not generated names.

Family `INV_NMX_DUP` stores the integers 1 and 44, then four opaque integer key values. It has no feature-source field. Its owner also has a separate generated-name attribute, which supplies the feature source. The four key values form an ordered opaque tuple, separate from that source name.

In schema-38, schema-40, schema-41, schema-42, and schema-43 carriers, class `NMx_Matched_Entity-NamingMatching-attrib` has five common attribute fields followed by the integers `schema`, 1, `selector_source_index`, −1, `key`, and `qualifier`, where `schema` is the carrier schema. It joins the direct edge selector as family `INV_NMX_MATCHED_ATTRIB` does in a schema-44 carrier. In schema-38, schema-40, schema-41, schema-42, and schema-43 carriers, the class chains `NMx_Generated_Brep_tag`, `NMx_Sweep_Generated_Brep_tag`, `NMx_flange_tag`, `NMx_blend_tag`, `NMx_bend_tag`, and `NMx_Hole_Brep_tag` continue with `NMx_Brep_Name_tag-NMx_Brep_tag-NamingMatching-attrib`. After the five common attribute fields they store a schema value, a positive source-name count, that many ordered `(feature_source_index, name_value)` integer pairs, and a family-specific integer tail. Every other class whose chain ends in `NMx_Brep_tag-NamingMatching-attrib` has the same layout up to the pairs, including `NMx_Brep_Feature_tag`, `NMx_body_split_tag`, `NMx_move_face_tag`, `NMx_Ext_Bool_Tag`, `NMx_Loft_Surface_Brep_tag`, `NMx_BPatch_Tag`, `NMx_stitch_tag`, `NMx_mod_face_tag`, `NMx_shell_face_tag`, `NMx_Thicken_face_tag`, and `NMx_tweak_reblend_tag`. The classes `NMx_Matched_Entity`, `NMx_feature_dependency_attrib`, `NMx_Feature_Orientation`, `NMx_FFColor_Entity`, and `NMx_GenTag_Disambiguation_Attrib` end in `NamingMatching-attrib` without `NMx_Brep_tag`; they store no `(feature_source_index, name_value)` pair vector. The tail lengths are 3, 10, 7, 7, 8, and 2 respectively, in the class order stated above; the sweep generated tail holds further trailing integers beyond the usual ten, as section 13 states for the family `INV_NMX_SWEEPGENERATED_TAG`. A source index in any pair names a feature in that generated entity name. `name_value` is a signed naming value. Its value can be −1. The source-name count bounds the pair vector; the tail is not part of that vector.

In a schema-41 carrier, the generated naming record family selects its grammar. A class-chain naming attribute stores the carrier schema as its stored schema. An `ATTRIB_CUSTOM-attrib` generated name uses the family prefix and integer grammar defined for schema 44, including its stored 44 word. The matched attribute uses the class-chain grammar with stored schema 41.


A generated name on that same owning edge identifies the edge in the generating feature's result. Family `INV_NMX_GEN_TAG` stores 1, 44, 1, `feature_source_index`, −1, `associative_id`, 0, and `role`. Edge roles are 2, 10, and 18. Family `INV_NMX_SWEEPGENERATED_TAG` stores the same first seven integers followed by `role` and a trailing integer tail. The tail is seven zero integers in the usual case; a frequent variant stores eight trailing integers with nonzero values, among them 1 and 4096 on the far side of a symmetric extrusion, and other lengths occur. Edge roles 10 and 18 are distinct names, and role 4106 names the far-cap edge of a symmetric extrusion. The decoder admits the roles 10, 18, and 4106 whatever the tail, and charges `feature.edge-sweep-tail-assumed` for a name whose role or tail differs from the usual form of roles 10 and 18 with seven zero integers. `feature_source_index` equals the generator value in the selector. The associative identifier names an entity-style link in the sketch consumed by that feature. Role 18 uses a point link; roles 2 and 10 use a curve link. The family, associative identifier, qualifier, and role together form a feature-local persistent name. The name is scoped to the generating feature's result. The matching attribute selects the stored owning edge revision. The revision identity is scoped to the archive; the selector body reference identifies a surface-body wrapper. The edge's start and end vertex references select the stored point revisions; its curve reference and parameter endpoints select its carrier interval. A straight carrier uses its stored origin and direction, with the edge sense applied to the parameters. The midpoint of the interval supplies an interior point, and the signed carrier direction supplies its unit tangent. These references identify geometry at the selected history input independently of the active body's edge records. The construction-history record framing and entity-revision namespace follow [asm.md §3.2](asm.md#32-delta_state-records).

A direct selector's source-index and key pair identifies its matched owning edge revisions in schema-38, schema-40, schema-41, schema-42, schema-43, and schema-44 naming attributes. The secondary-name array is empty or lists nonzero source indexes. Each secondary source index differs from the other secondary and generator source indexes, and names a feature, a pattern feature, or a derived component record (`93ebb5bfd411e843c0001c85e89c6b4f`) of the same PmDc segment. A derived component record stores the unstamped state content header of section 12, two u32 state/value words, a non-empty type-2 reference list, a zero u32 prefix, a non-empty counted UTF-16LE component name, a tail reference, and a zero u32 trailer. The secondary names preserve the source-index and key join. The selected edge's stored vertex, point, curve, sense, and parameter records define its historical geometry. The curve is straight, an `ellipse`, or an `intcurve` with an exact or fitted cache; a periodic `intcurve` is read when both signed edge parameters lie in its stored knot domain and span less than one period. Each parameter endpoint evaluated on the signed carrier equals its corresponding stored vertex within the kernel linear tolerance. For a `tvertex` whose last tolerance slot is set, the tolerance is the larger of the kernel linear tolerance and that slot. All items of an explicit edge group select distinct edge revisions.

A fillet, a chamfer, or a Face Draft with fixed edges selects edges of the state before its own step (section 13.10). Each matching attribute of the pair that is live in that state names the named edge of the pair, and each distinct live owner is a piece of that edge; a named edge with several pieces was cut by an earlier feature. A piece is an input edge of the treatment when the treatment's step removes it or stores it at another revision. A piece that the step leaves at the same revision is not an input edge. The piece with the lowest entity index supplies the stored geometry of the selector, and the selector selects that piece. The reader reports `feature.edge-input-state-pieces` for each feature whose named edge has several pieces. A carrier without a history state, and a pair with no live matching attribute in the state before the feature, keep the record-wide join of the matching attributes, and the revision that join selects is the input edge of the treatment.

Type `2c81aa03d211ff2600081fbb32a3dc09` stores a face naming selector. A face item's index-reference values name selector `source_index` values in the same PmDc segment. They are not record ordinals or ASM entity indexes. After the content header the selector stores `state:i32`, `enabled:u8 = 1`, `form:u8 = 5`, a surface-body reference, `topology:u32`, `qualifier:u32 = 0` in every segment major version except 16, 17, 19, 20, and 21, and `naming_form:u32`. The `topology` and `naming_form` words are equal, and each equals the `source_index` of the record that the body reference selects. Two type-8 integer arrays follow. The generator array lists one or more nonzero feature source indexes; its values need not be distinct. The secondary array lists nonzero source indexes. A zero byte, a context reference, `key:u32`, `entity_count:u32`, `entity_count` pairs, and a face-item reference end the selector. `key` is nonzero. Each pair stores a reference equal to the context reference and a nonzero u32 source index. The body, context, and face-item references are qualified. Their target types are `474d8790d011f8d10008cabc0663dc09`, `4220e9ccd111c5710008a7ba32a3dc09`, and `ccb59f50d1114f6b0008a1ba32a3dc09`, respectively. The face-item reference selects the owning face item, which lists the selector's source index. The `source_index` of each selector is unique among the face selectors of its segment. A feature operand stores `state` 0 or 2. A face of a tolerance feature stores `state` 1 or 2; section 13.11 gives its join.

Type `554d8790d011f8d10008cabc0663dc09` stores a direct face selector. After the content header it has the fields of the direct edge selector in the same order: `state:i32 = -1`, `enabled:u8 = 1`, `form:u8 = 5`, a surface-body reference, `topology:u32`, `qualifier:u32 = 0` in every segment major version except 16, 17, 19, 20, and 21, and `naming_form:u32`. The `topology` and `naming_form` words are equal, and each equals the `source_index` of the record that the body reference selects. Two type-8 integer arrays follow. The generator array lists one to four distinct nonzero feature source indexes. The secondary array lists nonzero source indexes that differ from each other and from the generators. A zero byte, a face-item reference, a context reference, and `key:u32` end the selector. The body, face-item, and context references are qualified, with the target types of the face naming selector. The face-item reference selects the owning face item, which lists the selector's source index. The `source_index` of each face selector, of either type, is unique among the face selectors of its segment. The pair (`source_index`, `key`) of a direct face selector joins attributes, and selects face revisions, by the rules of the face naming selector.

The pair (`selector_source_index`, `key`) of a face selector joins the matching attributes of the pair whose owner is a face record, whatever the qualifier value; a join through a qualifier other than 1 is charged `feature.face-match-qualifier-assumed`, and a matched owner that is not a face record selects nothing. The attribute grammar is the one defined above for the edge selector; its owner is a face record in the ASM entity-revision namespace, in the active body or in the construction-history archive. The generated-name families defined above also attribute faces. A face join does not read the source indexes of families `INV_NMX_FEATURE_TAG`, `INV_NMX_SPLIT_VERTEX_TAG`, `INV_NMX_SPLIT_EDGE_TAG`, and `INV_NMX_SPLIT_FACE_TAG`. In schema-38, schema-40, schema-41, schema-42, schema-43, and schema-44 carriers, a face selector selects one face revision when every matched owner is a `face` record or a history snapshot of a face record, and the generator array of the selector shares a feature source index with a generated-name family on each owner; an owner without a generated name satisfies the last condition. A pair with one owner selects that owner. A pair with several owners selects the owner with the lowest entity index when all owners store a surface record with identical fields and the same face sense. A pair with several owners of different surfaces or of an unstored surface, an owner of another record kind, or an owner whose generated names share no feature source index with the generator array selects nothing. A face item with an empty index-reference list selects no face; a face collection selects the faces of its nonempty items. Two selector operands of one selection that match the same owner select nothing.

The face operands of a Move Face, Shell, Face Draft, Thread, and Thicken feature join through this rule. A Move Face, Shell, Face Draft, or Thread selection is one face collection. The selection list of a Thicken feature names selection wrappers, and each wrapper names one face collection; the operands of all wrappers form one ordered selection. A Thicken feature in the face-offset form of section 13 joins its operands through the same rule. A Shell, Face Draft, or Thicken feature, in either form, with an operand that does not join keeps its native selection; only a Move Face feature keeps a partly joined collection. A Thread annotation selects exactly one face. The face is a cone surface. A finite axis ratio is within 1e-9 of one. A cone whose half-angle sine is within 1e-9 of zero is a cylinder; twice its radius, the length of the stored major axis, is within 1e-6 mm of the stated nominal diameter, with archive lengths in centimetres. A cone with a larger half-angle sine has no size check. A Thread face on another surface, or on a cylinder of another radius than the stated diameter, selects nothing. A feature-operand face naming selector with `state:i32` other than 0 and 2 selects nothing. A state-2 selector joins a matching attribute by the same rule as a state-0 selector. A state-2 selector in a Shell operand or extrusion face-item target selects its owner when the pair has exactly one owner, and the join is charged `feature.face-join-state-assumed`. A face of a Shell operand (a removed face or a face with its own wall thickness) or of an extrusion face-item target keeps its stored surface as the witness of the pick when that surface is a plane, or a cone with a half-angle sine of zero and an axis ratio of one (a circular cylinder); the plane normal points out of the body. The join with any selector state keeps this witness. A state-2 selector in a schema-42 Move Face operand or a Thicken operand, including the face-offset form, selects its owner when the pair has exactly one owner, one matching attribute, and the owner carries an `NMx_Brep_Feature_tag` or `NMx_tweak_reblend_tag` attribute whose pair vector holds the `source_index` of the selecting feature.

An `ellipse` carrier has five common fields, `center`, a unit `normal`, a `major` axis vector, `ratio`, and either no further value or two optional range endpoints. An optional range endpoint is a false Boolean, or a true Boolean followed by a double. The stored endpoints are the lower and upper bounds of the carrier parameter `u`, and the lower bound does not exceed the upper bound. The `major` vector is orthogonal to `normal` and is not zero. `ratio` is finite and not zero; it is negative for a flipped minor direction. The carrier point at parameter `u` is `center + major * cos(u) + ratio * (normal x major) * sin(u)`. The edge sense negates the stored edge parameters: the carrier parameter is `u = -t` for a reversed edge and `u = t` otherwise. The stored parameter interval increases and spans at most one turn. The carrier parameters `u` of the interval lie within the stored bounds. The midpoint of the interval supplies the interior point. The unit tangent is the sense times the carrier derivative at the midpoint. A closed edge on a reversed ellipse carrier resolves by the same rule; its vertices do not distinguish the parameter direction, which the edge sense fixes. An `intcurve` carrier stores a B-spline cache: a polynomial (`nubs`) or rational (`nurbs`) cache, followed by a fit tolerance. An `exact_int_cur` construction stores fit tolerance zero; its cache is the carrier. Another construction stores a fitted approximation of its carrier with a positive finite fit tolerance. A construction without a stored fit tolerance does not resolve, because its absence does not establish the distance of the cache from the carrier. The carrier sense is the Boolean before the construction scope. The carrier point at edge parameter `t` is the cache evaluated at `u = s * t`, where `s` is -1 when exactly one of the carrier sense and the edge sense is reversed and 1 otherwise. The stored parameter interval increases, and `u` at both interval ends lies in the knot domain of the cache. For a periodic cache, the stored parameter interval spans strictly less than one period of the knot domain. The midpoint of the interval supplies the interior point. The unit tangent is `s` times the cache derivative at `u` of the midpoint. Each end point of the cache equals its vertex within the vertex tolerance, or within the fit tolerance of a fitted approximation when that is larger. The interior point and tangent of a fitted approximation are points of the approximation, not of the carrier; the reader reports `feature.edge-sample-fitted` for each feature that selects such an edge. An edge whose two vertices coincide has no vertex proof of its parameter direction and does not resolve. An `exact_int_cur` with a nonzero fit tolerance, another construction with a zero, negative, or non-finite fit tolerance, a periodic cache spanning at least one period, or no cache does not resolve. A carrier of another family does not resolve.

In a schema-38, schema-40, schema-41, or schema-42 carrier, an `NMx_Generated_Brep_tag` or `NMx_Sweep_Generated_Brep_tag` edge name with source-name count 1 and name value −1 stores `associative_id`, 0, and `role` as its first three tail integers, as `INV_NMX_GEN_TAG` does; the sweep tail continues with the trailing integers of `INV_NMX_SWEEPGENERATED_TAG`, seven zeros in the usual case. The `feature_source_index` of that name is the generator of the selector.

An equal-distance edge chamfer uses slot 0 for its edge collection, slot 2 for its length, slot 4 for the chamfer form, slot 5 for direction reversal, and slot 11 for the result object collection. The slot-5 direction Boolean is true. In the qualified explicit-edge control form, slot 6 is a qualified reference to a true Boolean property; slot 9 is a qualified reference to a false or true Boolean property. Chamfer values 0, 1, and 2 mean equal distance, distance and angle, and two distances. The equal-distance branch does not consume an oriented support face.

In chamfer forms 1 and 2, slot 1 selects the support-face collection. Slot 2 is a length parameter; slot 3 is a second length parameter; slot 10 is an angle parameter in radians. Form 1 uses the slot-2 distance and slot-10 angle. The distance is positive and the angle is strictly between zero and pi. Form 2 uses the two positive lengths in slots 2 and 3. Equal values in those two slots define equal setbacks on both support sides, independent of side order. The native oriented selection consists of the feature record, its slot-0 edge collection, its slot-1 support-face collection, and its slot-5 direction reversal. An edge revision names its first coedge at edge slot 7. The partner references at coedge slot 5 form a ring from that coedge. A ring of exactly two coedges, each naming the edge at coedge slot 6 and a loop at coedge slot 8, gives the faces of the edge: the face at loop slot 5 of each loop. The two faces are distinct `face` records.

A form-1 chamfer, and a form-2 chamfer whose slot-2 and slot-3 lengths differ, has a support side when its slot-0 collection holds one or more edge items, each with one edge selector that selects an edge revision with one matched owner, its slot-1 collection holds one face item with one face selector of one or two generators that selects face revisions and has no generated-name family that shares no generator, and its slot-5, slot-6, and slot-9 controls have the forms defined above. A repeated matching attribute on a matched owner does not refuse the join. Each edge revision has two faces. For each edge, exactly one matched owner of the face selector is one of those two faces. That owner is the support face of the edge. The check uses the two faces of the record-wide edge revision. In form 2, the slot-2 distance is measured from the edge on the support face and the slot-3 distance from the edge on the other face of the edge. In form 1, the slot-2 distance is measured from the edge on the support face, and the slot-10 angle is the angle between the outward normals of the support face and the cut face. A chamfer whose edges do not all join this way keeps its native selection and its orientation note.

A revolve has 20 property slots; section 12 states the 13-slot segment-major-10 form. A closed-profile solid revolve has these slot roles and control values:

| Slot | Property or value |
| --- | --- |
| 0 | Part operation, with values 1 through 4 as for an extrusion |
| 1 | Boundary patch |
| 2 | Work axis |
| 3 | Extent enumeration |
| 4 | Angular parameter, in radians |
| 5 | Enumeration `c26aa0c728412312abf0728f9d598bc9`, with type value 3 |
| 6, 8, 13, 14, 15, 18, 19 | Null references |
| 7 | Feature-dimension list with one dimension of the slot-4 parameter |
| 9 | Auxiliary enumeration with type value 4 and value 0 |
| 10 | Boolean true |
| 11 | Null or repeated slot-1 reference |
| 12 | Boolean false |
| 16 | Boolean control of type `284d8790d011f8d10008cabc0663dc09`, with value 0 or 1 |
| 17 | Result object collection |

The feature label's sole participant identifies the owning planar sketch. The boundary patch selects its profile as for an extrusion. Slot 1 selects the stored profile when slot 11 is null. A non-null slot 11 repeats the same boundary-patch record, including every member of a multi-member patch. It supplies no additional profile selection. Extent value 1 is a fixed angular travel given by slot 4. With slot-5 value 0, the travel is positive rotation about the work-axis span. With value 1, the most likely reading is that the work-axis span reverses and the travel is positive about the reversed span. At segment major version 16 this reading is settled. At other segment major versions the decoder applies it and charges `feature.revolve-direction-assumed`. With value 2, the most likely reading is that the travel is symmetric about the profile plane: slot 4 gives the total angle, with half on each side. The decoder applies this reading and charges `feature.revolve-direction-assumed`. A full turn charges no code. The angle is greater than zero. Extent value 3 is a full revolution. Its stored slot-4 angle is inactive. The profile lies on one side of the work axis; profile points on the axis belong to neither side. The slot-5 enumeration uses the versioned content header, followed by `type_value:i16` and `value:u16`, and ends there. A full revolution has slot-5 value 0 or 1. Both values specify a full turn. Slot-5 value 2 occurs only with extent value 1. A fixed-angle extent whose slot-4 angle is one full turn has slot-5 value 0, 1 or 2, and each value specifies the same full turn: values 0 and 1 a full turn about the work-axis span, value 2 a full turn split equally about the profile plane.

Type `b1377779d2116794a00049803603c8c9` is a feature parameter dimension. It starts with `header_value:u32`, `header_id:u16`, and a type-2 annotation list. The annotation list prefix contains `marker:u32 = 0x30000002` and `item_count:u32`. A nonzero count adds two u32 metadata words and annotation data bytes. A zero count has no metadata or data. The annotation data fills the record up to the nine-byte terminal tail. Its tail contains five annotation bytes and a parameter reference. The terminal parameter reference identifies the parameter that the dimension annotates. The dimension header has no content-header stamps or flags extension.

Type `896cf08ed1113c0460007cb801f31bb0` is a work axis. After the content header it stores `entity_flags:u32` and two u32 values; segment major versions above 21 add one u32 value. A type-2 reference list follows, then an optional u32 `0x203`, two f64 triples, and `state:u8`. The first triple is a point on the axis and the second is the span from that point to the other end of the axis segment, both in internal centimetres. The axis direction is the span direction. Origin work axes span from −1 to 1 along their direction. The upper half of `entity_flags` is `0x42` or `0x02` on an origin-folder work axis and on no other work axis.

The revolve work-axis form has zero entity flags, zero u32 values, an empty reference list, no `0x203` marker, state 0 or 1, and a nonzero span.

A hole uses slots 0 through 6 for hole form, diameter, depth, entry diameter, entry depth, entry angle, and drill-point angle. Slots 7, 8, 9, 16, 17, 21, and 24 identify its center-point selection, transform, extent, direction, Boolean, placement, and result object collection. Slots 26 and 27 optionally select Boolean properties. Hole-form values 0, 1, 2, and 3 mean drilled, countersink, counterbore, and spotface. The bore diameter is positive. A counterbore or spotface has a cylindrical entry recess with the slot-3 diameter and slot-4 depth. The recess diameter exceeds the bore diameter, and its depth is positive. For a drilled hole, counterbore, or spotface, the slot-6 drill-point angle defines the bottom: zero gives a flat bottom; a nonzero value is an included angle strictly between zero and pi. A countersink uses the slot-3 entry diameter and slot-5 included angle. The entry diameter exceeds the bore diameter, and the included angle is strictly between zero and pi. A hole feature can own a thread definition (the thread-definition grammar below); the note states the hole's internal thread, and the bore diameter is the note's minor diameter.

Type `b1226593d2115359a00021803603c8c9` stores a hole center-point selection. The content header is followed by a type-2 reference list and the record ends. When slot 21 is null, the center-point list is nonempty and the hole label has one participant, which identifies the owning planar sketch. Each center reference selects a distinct point in that sketch's entity list. The point's sketch reference selects that sketch. The sketch's transform and direction references equal hole slots 8 and 16. A selected point `(u, v)` gives the model-space position `M * (u, v, 0, 1)`, where `M` is the slot-8 transform. Positions and transform translations use internal centimetres. The direction record is the sketch-plane normal. With a false slot-17 Boolean, the hole drills along the negated normal, into the material below the sketch plane. With a true slot-17 Boolean, the hole drills along the normal. A non-null slot-21 placement repeats the slot-8 transform reference and has non-null point and value references. Its position is the transform translation.

Hole extent values 1, 4, 5, and 7 mean fixed depth, a next extent, through all, and to. Which end a hole of extent 4 has is open (DR-1192). A fixed-depth hole uses the positive slot-2 depth. A to hole has a slot-15 termination flag. Exactly one of slots 13 and 14 is non-null. Flag value 1 selects the slot-13 work plane with the plane-frame grammar above. Flag value 0 selects the slot-14 native face-selection record of type `ccb59f50d1114f6b0008a1ba32a3dc09`. The face-item grammar above applies. One nonzero full u32 index selects one terminating face in the native face-selection graph. The work-plane target carries a plane frame; the face target carries a face selection. Neither target adds an offset.

Feature-label class `0619aa28d411c77a6000c4a4cae1fbb0` identifies a Thread annotation on selected cylindrical faces. Its generic feature record has nine property slots. Slot 0 is the face collection; it contains at least one face item. Slots 1, 2, and 6 are Boolean properties. Slots 3 and 4 are numeric parameter references. Slot 5 is an edge collection, and slot 8 is the feature-dimension collection. Slot 7 is a native property reference. A Thread annotation has no result object collection.

In segment major versions 15 and later, type `1f7e08a4d4115f956000c6a4cae1fbb0` is a thread definition when its payload consumes exactly under this grammar; a record that does not consume exactly stays native and reports `feature.thread-definition-layout-native`. Its linked-element header occupies 26 bytes before segment major version 28 and 30 bytes from it, where a zero flags-extension word follows the two values words. The first counted UTF-16LE string starts with its u32 code-unit count at byte 26 before segment major version 28 and at byte 30 from it. The body contains, in order, counted UTF-16LE nominal-size, designation, and standard strings, four u32 controls, a counted UTF-16LE control text, one u32 control, a counted UTF-16LE class string, and eight counted UTF-16LE table strings. The eighth table string is the pitch field. The last string ends the record. The qualified owner reference selects the generic feature in the same segment. The parent reference and the feature-label owner reference are qualified. A Thread annotation has one thread definition, and its definition and feature label share that owner. A hole feature (feature-label class `1a7d751fd2119c54a00020803603c8c9`) can own one thread definition instead, and no property references it. The note that a hole owns states the hole's internal thread: the standard, designation, and class strings transfer as the thread's catalog entry, the sixth table string is the minor diameter and equals the hole's diameter parameter (converted at 25.4 millimetres to the inch for Unified designations), and the eighth table string is the pitch field: it equals the pitch of a metric designation or the threads-per-inch value of a Unified designation, and the transferred pitch converts a threads-per-inch value at 25.4 millimetres to the inch. Decimal texts accept a point or a comma as the decimal separator. A blank standard, designation, or class, or a minor-diameter or pitch reading that fails its check, stays native and reports `feature.hole-thread-partial`. The decoder reads the numeric sizing forms below only in segment major versions 19 and 21. The standard, designation, and class strings identify their catalog entries independently of the numeric sizing form. The parent and next references link the definition to adjacent linked elements.

The following sizing forms have leading controls `[0, form, 0, 0]`, an empty control text, trailing control `0`, and the stated designation pattern:

| Segment major version | Standard string | `form` | Designation pattern | Nominal-size unit | Pitch-field unit |
|---|---|---|---|---|---|
| 19 | `ANSI Metric M Profile` | `0x00ca`, `0x10ca`, `0x10ce`, `0x10ea`, `0x10ee` | `M<diameter>x<pitch>` | millimetres | millimetres |
| 19 | `ISO Metric profile` | `0x00ca`, `0x10ee` | `M<diameter>x<pitch>` | millimetres | millimetres |
| 19 | `ANSI Unified Screw Threads` | `0x18f2` | `<size>-<count> <series>` | inches | threads per inch |
| 21 | `ANSI Metric M Profile` | `0x10ea`, `0x10ee` | `M<diameter>x<pitch>` | millimetres | millimetres |

In these forms, the nominal-size and pitch fields are positive finite decimals with ASCII digits and an optional decimal separator, which is a point or a comma. The metric designation has two decimal values equal to the nominal-size and pitch fields. In the Unified designation, size is a positive decimal or a fraction of two positive decimals, count is the positive decimal threads-per-inch value, and series is `UNC` or `UNF`. Its size equals the nominal-size field, and its count equals the pitch field. One inch equals 25.4 millimetres. The Unified axial pitch in millimetres is 25.4 divided by the threads-per-inch value.

Feature-label class identifier `ecf481729c4d5f925f2192b4a83096ac` identifies Thicken. Its 18-slot property vector has these roles:

| Slot | Property |
| --- | --- |
| 0 | Selection list `7a25f2efd11105af000847b00524dc09` |
| 1 | Part-operation enumeration |
| 2, 3, 4, 7, 10, 16, 17 | Boolean controls |
| 5, 8, 11 | Null references |
| 6 | Thickness length parameter |
| 9 | Feature-dimension reference list |
| 12 | Dimensionless numeric parameter |
| 13 | Control record `4c40b0a3ac4b9504e719b28a70e0e818` |
| 14 | Control record `c11c7b63ea4d840b68b76e8c67bcbc48` |
| 15 | Result object collection |

A selection-list member of type `68888bbfd11105af000847b00524dc09` contains the versioned content header, a face-collection reference, and a parameter reference, then ends. The two references form the eight-byte Thicken selection tail. Control records in slots 13 and 14 use the feature-enumeration grammar.

In segment major version 20, slot 6 is null. Slot 0 contains one selection wrapper whose face collection supplies all selected faces. The wrapper parameter equals the parameter of the sole feature dimension in slot 9. This length parameter supplies the distance and its expression binding. Slot 2 selects the negative direction when true and the positive direction when false. Slot 3 selects symmetric thickness when true; the distance is the total thickness, split equally on both sides. Slot 16 selects automatic blending. Part-operation values 1, 2, and 3 select new body, cut, and join respectively. The result collection is in slot 15.

Feature-label class identifier `9ef02ca8e047869baa2223823f5506d2` identifies the surface-output form of Thicken. Part-operation value 5 selects surface output as a new sheet body. Slot 11 supplies the result surface-body wrapper and slot 15 is null. The wrapper parameter supplies the signed face offset, with direction from slot 2.

In the other admitted forms, slot 6 supplies the thickness length in internal centimetres. Slot 12 supplies a dimensionless value. Both parameters use the ownership rules of section 11. Part-operation value 3 selects a solid join, and value 2 selects a cut. Slot 0 supplies the selected support geometry through a selection list. Each non-null selection reference resolves in the same PmDc segment and identifies a native selection-property record.

In segment major versions 19 and 25, the following control tuple defines an in-place forward face offset:

| Operand | Value |
| --- | --- |
| Slot 1 | Part-operation type 5, value 3 |
| Slots 2, 3, 4, 7, 10, and 17 | False |
| Slot 16 | True |
| Slots 5, 8, and 11 | Null |
| Slot 6 | Positive length parameter |
| Slot 12 | Dimensionless parameter with value 10 |
| Slot 13 | Enumeration type 3, value 3 |
| Slot 14 | Enumeration type 1, value 0 |

Slot 0 contains one selection wrapper. Its face collection contains one or more distinct face-item references. Each face item has a marker-2 integer list, metadata words `(1, 0x10000000)`, and one nonzero index. The indices are distinct within the collection. The wrapper's parameter reference identifies the parameter of the sole dimension in slot 9. That positive length parameter supplies the full displacement along the oriented input-face normal, in internal centimetres. Slot 15 contains one surface-body wrapper and identifies the offset result of the existing body.

Feature-label class identifier `12963cb8d1118a2860008bb801f31bb0` identifies a Shell operation. Its property vector has these roles:

| Slot | Property |
| --- | --- |
| 0 | Shell direction enumeration |
| 1 | Removed-face collection |
| 2 | Unequal-thickness selection list |
| 3 | Wall-thickness length parameter, with units and parameter ownership as defined in section 11 |
| 4 | Reference |
| 9 | Result object collection |
| 10 | Extension reference, in the eleven-property form only; its role is open (DE-01) |

The Shell property vector has ten or eleven properties. Both forms use the roles in the table. Slot 4 must be null. A Shell whose slot 10 is not null keeps its other operands, and the reader charges `feature.shell-extension-native`. An input-face identity requires a bound historical input state.

Shell direction uses enumeration type 2. The most likely reading is that value 0 selects inside, value 1 selects outside, and value 2 selects both sides with a wall thickness that is total for both sides, so that each side receives half of this thickness. The decoder applies this reading and reports `feature.shell-direction-assumed`. Slot 2 contains one selection wrapper per unequal-thickness face set. Each wrapper contains a face-collection reference and a length-parameter reference in that order, with the selection grammar used by Thicken. Each override uses the default Shell side. The active selection list defines the overrides. The wall parameter and each override parameter use the expression bindings in section 11.

An empty removed-face collection removes no face. Collection members are non-null and distinct by record index. The removed-face operands use the face-selection join defined above. The result object collection identifies the output bodies.

A result object collection contains one or more distinct surface-body references in the same PmDc segment. This ordered surface-body list is the feature's native result-body identity. On a feature that cuts, joins, or intersects an existing body, the list also names the bodies the feature changes, so a body outside the list keeps its faces.

Feature-label class identifiers `dea6a68f4c4b529188ca31b5630198c8`, `e99f832b7a4295a1d9763383bea17cce`, and `e6da3f26924b5dab8e1bc5a93fead7de` identify Move, MoveBody, and Rotate respectively. The class identifier, not the display name, identifies the operation.

Each class has a three-slot body-motion form. Slot 0 is an object collection of the selected surface-body wrappers. The collection members are distinct wrappers in the same PmDc segment. Slot 1 is a transform list of type `29fe0008d511dd3510003697ab9f0ab5`. Slot 2 contains feature dimensions. A transform-list record contains the versioned content header and one type-2 reference list, then ends. In the single-transform form the list has one member, a transform of type `184d8790d011f8d10008cabc0663dc09`. It applies to every selected body. The matrix maps a model-space point `p` to `R*p + t`, with column vectors. The linear part is a proper orthogonal rotation; the last row is `0, 0, 0, 1`. The rotation `R` turns the point about the model-space origin first; the translation `t` then moves the rotated point. A motion with both parts is therefore the rotation followed by the translation. Translation values use internal centimetres. The selected bodies keep their identities; this form creates no copies.

The first feature in history order whose result list contains a surface-body wrapper is the producer of that wrapper. Later cut, join, and intersection features can retain the same wrapper. A body selection denotes the whole result of its producer when the producer precedes the selection, is active, creates a new body, and lists exactly that wrapper. A producer is active when it is not suppressed and is before the end-of-part marker. A result list with several wrappers requires an individual body identity from a stored state. The native wrapper remains the selection evidence. Three forms create a body: a feature with a new-body part operation, the surface-output form of Thicken, and a Stitch Surface. An in-place face offset does not create a body. A wrapper stays native when the result lists of more than one such feature before the consumer contain it, or when one feature lists it twice. This rule applies to Boolean body targets, Combine targets and tools, the targets and surface tools of a body Split or body trim, body transforms, Shell bodies, and the operand bodies of a Stitch Surface with two or more operands. A sole Stitch Surface operand stays native. Face selections keep their face meaning. Surface-trim kept-side controls and the solid-split Boolean keep their stored reading.

Type `83aadad54f4375dacd1003b260a8a422` is an ordered body selection. It contains the versioned content header and one type-2 reference list, then ends. Each non-null member names a distinct surface-body wrapper in the same PmDc segment. A null member selects no body. The wrapper identity is the persistent body selection. Combine slot 0, Split slot 7, and the 13-slot Move form's slot 8 use this selection.

Move also has a 13-slot face-motion form. Slot 0 is a face collection of type `f1b2bc24d01121dd0008d0bc0663dc09`. Slot 1 is the face-motion mode. Slot 8 is the selection of affected bodies. Slot 9 contains feature dimensions. Slot 11 is a Boolean. Slot 12 is the model-space motion transform. Each face item of slot 0 lists face-selector source indexes, and a face selector joins a stored face revision as defined for face naming selectors above. Face-motion mode 2 with null slots 2 through 7 and 10, a true slot-11 Boolean, and an identity linear part translates the selected faces by the transform translation. The body identities in slot 8 persist after this motion.

A feature with label class `336723c07e40eacb2eff669e9add87f8` is Combine. Its property list has four entries. Slot 0 is a body selector with exactly one target-body wrapper. Slot 1 is an object collection with one or more tool-body wrappers, in order. Slot 2 is a part-operation enumeration with type value 5: values 2, 3, and 4 mean cut, join, and intersection. Slot 3 is the keep-tools Boolean: true retains the tool bodies and false consumes them. Target and tool wrapper identities are distinct, and each tool occurs once. The result retains the target wrapper identity. The slot-0 selector names this result identity. The slot-1 collection supplies operands, not result identities. A target or tool wrapper without a complete current-body join selects a persistent body of the input state when each such wrapper is a result member of an earlier, unsuppressed feature in history order.

Types `44326720d211c51d60002aab01f31bb0` and `b5a9d9fad211053360002cab01f31bb0` store rectangular-pattern and mirror feature records. Both start with the generic 30-byte feature prefix through `outline_value`, followed by a type-2 property-reference list, `value:u32`, a type-2 participant-reference list, six property references, and `control:u8`.

For segment major versions 15 through 20, the rectangular-pattern suffix contains 20 more property references. From segment major version 21, it contains 26 more property references. From segment major version 29, eight u32 extension values follow the first 12 of these references, and from version 30 six more u32 extension values end the suffix. The mirror suffix contains five more property references, six u32 extension values from segment major version 21, and two final property references. From segment major version 29, eight u32 extension values separate the two final property references. The record ends after the applicable suffix.

A feature label with class identifier `a326c2b6d211263660002cab01f31bb0` identifies a mirror. The 13 property slots have the same indices in each suffix form. Extension values do not take slot indices. The identity-frame, zero-option mirror with false slot 7 and null slot 8 has these operands:

| Slot | Record | Value or role |
| --- | --- | --- |
| 0 | `184d8790d011f8d10008cabc0663dc09` | Identity operand placement matrix. |
| 1 | `bef06e8d354cc7aad7c88db7ea9b0ffb` | Selection control `0x30000004`, value 0. |
| 2 | `dfd51dbbd1116e72000817bd0663dc09` | Nominal and model values 0. |
| 3 | Null | No auxiliary operand. |
| 4 | `5a4a6899d2117fec6000b0abc8433cb0` | Nine zero option bytes. |
| 5 | `71f23ed8d2115094a00049803603c8c9` | Empty feature-dimension list. |
| 6 | `284d8790d011f8d10008cabc0663dc09` | False selects feature mode; true selects body mode. |
| 7 | `284d8790d011f8d10008cabc0663dc09` | False. |
| 8 | Null | No generated-instance map. |
| 9 | Object collection in feature mode, or null when every seed is a fillet; null in body mode | Affected result surface-body records. |
| 10 | Null in feature mode; object collection in body mode | Source surface-body records. |
| 11 | Null or `284d8790d011f8d10008cabc0663dc09` | Null or false. |
| 12 | `42df52ced011d0d20008ccbc0663dc09` | Reflection plane in part coordinates. |

Mirror auxiliary payloads follow the versioned content header and stamps. In the empty-selection form, type `bef06e8d354cc7aad7c88db7ea9b0ffb` has an 8-byte payload: `control:u32` at offset 0 and `value:u32` at offset 4. In the zero-option form, type `5a4a6899d2117fec6000b0abc8433cb0` has nine zero bytes at offset 0. Offsets are relative to the end of the header and stamps. Each record ends after this payload.

In segment major versions 19 and 25, the single-entry Mirror instance map has type `54ff261a4a425767649295abae7c3db8`. Its state content header, without stamps, precedes the fixed single-entry suffix in the layout table. The suffix identifies the source operand, the generated node, and the owning Mirror, in order. In version 19, the three values are distinct non-null qualified references, and the source operand is a member of the slot-10 body collection. In version 25, the source value is the nonzero content-header source index of a pattern participant, and the other two values are distinct non-null qualified references. The generated node is the sole participant of the Mirror label. The suffix has state -1, map marker 6 with signature `0x3000`, map count 1, map value 0, source tag `0x30000002`, result marker 2 with signature `0x3000`, result count 1, result metadata `[1, 0]`, terminal value 2, and owner count 1.

Boolean operands and the slot-2 variable have `name_value` 0. The pattern's property list is empty, `value` is 0, and `control` is 0. Through segment major version 20, no extension values occur. From version 21, extension value 0 references a false Boolean property, and extension values 1 through 5 are zero. From version 29, extension values 6 through 13 are `[0, 0, 0, 0, 0, 2, 0, 0]`.

The slot-12 plane has zero entity flags, three zero u32 values through segment major version 21 or four thereafter, and no frame marker. Its u and v axes are perpendicular unit vectors. With plane origin `o` and unit normal `n = normalize(u × v)`, reflection is `p' = p - 2 n dot(n, p - o)`. Its linear part is `I - 2 n nᵀ`, and its translation is `2 n dot(n, o)`. The plane origin uses internal centimetres. The slot-0 matrix places the operands; it does not store the reflection.

In segment major version 19, a plane-reference record of type `61b8480cd2110541600093b7b035c3b0` names the entity that supplied the slot-12 plane. After the content header it stores `state:i32`, `owner:u32`, the bytes `0x01` and `0x05`, `target:u32`, and `role:u32`. The state is -1. The owner and target are qualified, nonzero record references. The owner selects the slot-12 plane. A target of type `42df52ced011d0d20008ccbc0663dc09` is a work plane, and the supplied plane is that work plane when its origin and u and v axes give the same plane as the slot-12 plane. A supplying work plane that precedes the Mirror in the browser is a history node, and the Mirror consumes it as a dependency in place of a plane reference. For any other target, the Mirror keeps the stored plane record as its plane reference.

In feature mode, the nonempty pattern participant list gives distinct ordered seeds. Each seed is a generic feature or pattern feature that precedes the mirror under the same model root. A participant that is a sheet-metal flange, contour-flange, or face record (section 13.5) stands for the generic feature records in its reference list, in list order; each of those records is a seed, and no record is a seed more than once, directly or through a parent. Slot 9 gives a nonempty ordered collection of distinct result surface-body records. Slot 9 is null when every seed is a feature of the fillet label class `dc15f7f1d1114205000830b00524dc09`. The Mirror then reflects those fillets about the slot-12 plane and names no result body. A null slot 9 with a seed of another class keeps the Mirror native.

In segment major version 25, a feature-mode Mirror can have one work plane among its participants. Slot 8 then has the single-entry instance map, and slot 11 is null or false. The source index of the map is the source index of that work plane. The generated node of the map is a work plane of type `42df52ced011d0d20008ccbc0663dc09`, and it is the sole participant of the Mirror label. The generated plane is the reflection of the participant plane about the slot-12 plane. The participant plane precedes the Mirror under the same model root. It is a seed, in its position in the participant list. A map that does not satisfy these conditions keeps the Mirror native.

In body mode, the pattern participant list is empty. Slot 10 gives a nonempty ordered collection of distinct source surface-body records. With a null slot 8, the source and result use the same surface-body identities. The source is the ordered set of those surface-body records. Each record that has a current-model body join in section 13.4 selects that body, and the source selects the ordered bodies only when every record has the join. With a null slot 8, the mirror label's participant list is empty.

In segment major version 19, the body-replacement Mirror form with content-header flags `0x6200` has true slots 6 and 7, false slot 11, null slots 8 and 9, and one source wrapper in the slot-10 collection. The other operands have the zero-option values above. Its participant list and label participant list are empty. Each non-null property reference is qualified; each null property reference is unqualified. The collection has content-header flags zero and type-2 metadata `[1, 0]`. The source wrapper has content-header flags `0x03004200` and a nonzero unqualified external body reference. The Mirror, collection, and wrapper have no header flag extension or stamps. The selected body is reflected about the slot-12 plane and retains its body identity. Body count, face count, and the other bodies remain unchanged. The source wrapper's body join in section 13.4, when it exists, selects the reflected body in the current model.

In segment major version 19, the body-copy Mirror form with generated-node content-header flags `0x6200` has true slot 6, false slot 7, true slot 11, a single-entry instance map in slot 8, a null slot 9, and one source surface-body wrapper in the slot-10 collection. The other operands have the zero-option values above. Each non-null property reference is qualified; each null property reference is unqualified. The source collection and the Mirror label's one-member participant list have type-2 metadata `[1, 0]`. The map's source selects the collection member, its generated node selects the label participant, and its owner selects the Mirror.

The generated body node has label class `5bb87e87ac4a0f14d314ef89ad8b5a7f`. It has the fixed generated-body feature layout in the layout table. It is a generic feature with outline value 3, 9, or 15, value 0, and four qualified property references with type-2 metadata `[4, 0]`. Its label has an empty type-2 participant list. Slots 0 through 2 are RDx variables with `name_value` 0. Slot 0 has nominal and model values 2. Slot 1 has nominal and model values equal to the source wrapper's content-header source index. Slot 2 has nominal and model values equal to the owning Mirror's content-header source index. Both source indexes are nonzero. Slot 3 selects the result surface-body wrapper. The source and result wrappers have distinct identities and distinct nonzero unqualified body references. The body-copy Mirror retains the source body and creates one body reflected about the slot-12 plane. The source wrapper's body join in section 13.4, when it exists, selects the retained source body in the current model.

Feature-label class `da1419b4d211dad0600012a99dccefb0` identifies Coil. Its owner uses the generic feature record grammar of this section. In segment major version 19, its type-2 property vector has 20 slots. The slots select these property records:

| Slot | Property record and role |
| --- | --- |
| 0 | Part-operation enumeration: 1 new body, 2 cut, 3 join, 4 intersect |
| 1 | Boundary patch; its profile selection resolves through the entity link |
| 2 | Work axis; origin and span define the axis line in centimetres |
| 3 | Boolean axis-direction control |
| 4 | Rotation Boolean of type `9f8f2a40d21120e66000aaabc8433cb0`: true counterclockwise, false clockwise |
| 5 | Coil extent selector |
| 6 | Pitch parameter in centimetres |
| 7 | Height parameter in centimetres |
| 8 | Revolution parameter, dimensionless |
| 9 | Taper-angle parameter in radians |
| 10 | Flat-start Boolean |
| 11, 12 | Start angular-span parameters in radians |
| 13 | Flat-end Boolean |
| 14, 15 | End angular-span parameters in radians |
| 16, 17 | Null |
| 18 | Feature dimensions |
| 19 | Object collection of result-body wrappers |

The rotation Boolean uses the Boolean grammar. The Coil extent selector has type `b80cb14fd21158d6600013a99dccefb0`. After the content header it stores `type_value:i16 = 3`, `value:u16`, and `terminal:u32 = 0`. The selector values are 0 for pitch and revolutions, 1 for revolutions and height, 2 for pitch and height, and 3 for spiral. The active parameters are slots 6 and 8, 7 and 8, 6 and 7, and 6 and 8 respectively. Inactive parameters remain stored. A numeric parameter retains its unit and formula references through section 11.

### 13.1 Feature history

A model root (§11) also owns the browser feature tree of its model. The root label of a model root is the feature label whose owner reference selects the model root. The tree of the document model root is the part modeling history. The tree of a flat-pattern model root is the flat-pattern history. A segment has a history only when it has exactly one document model root.

The participant list of a root label is the ordered top level of the browser tree. Each participant is one tree member:

- A feature, pattern-feature, planar-sketch, work-plane, work-axis, or work-point record is a history node. A user-coordinate-system record is a history node whose label lists its work geometry.
- The end-of-features record is the end-of-part marker. Top-level members after the marker are below the end of part.
- Another record that owns a feature label is a group. The participants of its label are its nested members, in order. The origin folder, type `0913242bd211cc7260007bb79b49ebb0`, is a group whose participants are the part's own three work planes, three work axes, and one work point.

The root label and the label that the end-of-features record owns store no display name; both are empty by design, and the decoder charges no loss for them. Any other feature label that stores no display name keeps its exact native record, and the decoder reports it with the loss `feature.label-unusable`.

The participants of a feature label that are planar-sketch records are the sketches that the feature consumes. The participants of a work-plane, work-axis, work-point, or user-coordinate-system label that are work-plane, work-axis, or work-point records are the work geometry that the item is built from. A work item that only such a label lists takes its position immediately before the item that lists it. History order is the post-order of the tree: the consumed sketches of a feature precede it, and the nested members of a group take the position of the group. A record has one position; a repeated reference does not move it. The model history precedes the flat-pattern history. The flat-pattern model root states CADIR's sheet-metal `FlatPattern` operation at its existing member position in `inventor:document:timeline#flat-pattern`. The decoded model-root references establish the flat state but do not identify a fixed face. The operation leaves `fixed` unset and reports `feature.flat-pattern-fixed-face-unstated`. It supplies no face from the folded body or browser order. The folded timeline, current body state, and other flat-pattern members keep their positions and statements.

The origin items are the identity of the part: each origin plane passes through the origin with its normal along +x, +y, or +z, each origin axis lies on a coordinate direction through the origin, and the origin point is the origin. Whatever the origin folder holds is an origin item wherever else a label lists it. A user coordinate system, type `4d20ca4a7b403e439a1b1c824647eec9`, is a root-label participant whose label lists three work planes, three work axes, and one work point, in that order. The work point gives the frame origin, which equals the origin of all three planes. The three work-axis directions, in label order, are the x, y, and z axes of the frame and form a right-handed orthonormal frame; each stores its origin at −1 along its direction with a span of length 2. Whatever a user coordinate system holds is its item wherever else a label lists it. A work-axis or work-point record that no label lists is not a history node: feature operands and spatial-sketch entities use the same record types.

A browser work axis with a nonzero span has an exact datum-axis value: the line through its stored origin along its span direction, converted from internal centimetres to millimetres. A work axis with a zero span stays native with `feature.work-axis-span-native`. A browser work point has an exact datum-point value at its stored origin; an origin outside the finite model space stays native with `feature.work-point-origin-native`. A user coordinate system whose three work-axis directions form a right-handed orthonormal frame has an exact datum-frame value: the position of its work point and the axis directions in label order as x, y, and z. One whose axes admit no such frame stays native with `feature.work-frame-axes-native`. The datum of an origin item carries the native option `inventor:origin_folder`, and the datum of an item that a user coordinate system holds carries `inventor:coordinate_system`. The datum of a work plane, work axis, or work point carries the native option `inventor:work_item_shown` with the shown state read from content-header flag bit `0x4000` of its record. A work item that the origin folder or a user coordinate system does not hold states each work-geometry record its label lists as a construction input of its datum, a pick on the input's datum feature with no determined role, and keeps the stored value as its resolved value. The definition of a work item beyond these inputs, its offset, angle, edge, or vertex, is not read (DE-55); the decoder states the stored value. An assembly's own work geometry follows these rules from the browser tree of its `AmDc` segment (section 9): the work-geometry participants of the browser root label are the assembly's datum history features, and its origin items are the first seven of them at their identity values. An assembly work item states no construction inputs and no `inventor:work_item_shown` option: flag bit `0x4000` does not follow the part reading on assembly work items.

The participants of a pattern-feature record are its seed features.

Content-header flag bit 2 (`0x4`) marks a suppressed feature, pattern-feature, or sketch record. Flag bit 19 (`0x80000`) marks a feature, pattern-feature, or sketch record below the end-of-part marker.

Variable edge fillets use slot 1 instead of slot 0. Slot 1 names a
`50a87acad211522d00083eab1b14dc09` type-2 reference collection. Each member
is a `b2e999b7d211522d00083eab1b14dc09` set. After the content header, the
set stores three references in order: edge collection, station list, and
Boolean control. The decoder admits a false set control with the
constant edge-fillet continuity reading. The property vector has at least
16 slots, or 15 where the constant edge fillet stores 15; slots 0 and 10 are
null. Slot 11 has Fillet enumeration type 2, value 0. Slots 2, 3, 4, 5, and 8
use the explicit-selection Boolean reading of the constant edge fillet. Other
Boolean meanings and interpolation are charged as
`feature.variable-fillet-controls-assumed`; the stored Boolean values remain
in source options.

The station list has type `12316ebad211de2c00083eab1b14dc09`. Its content
header precedes two type-2 reference lists. The first has at least two
members and metadata `[count, 16]`, where count equals its member count.
The second is empty. Each `2c9ab991d211de2c00083eab1b14dc09` station stores
three references after its content header: work point, radius parameter,
and edge item. The work point uses internal centimetres. The radius is zero
or a positive length, at least one station of a set has a positive radius, and
each radius keeps its parameter binding. The set edge collection has one edge
item, which lists one selector, and the station edge item must equal it. A set
with several edges is refused because chain order is not proved. One station,
an invalid list count, and unresolved operands also retain the feature
natively with the operand refusal reason.

The edge selector joins its stored edge revision in the input state, as the
selector of a constant edge fillet does. A generated edge name alone does not
state the edge ends, so it does not replace this join. Each station is a CADIR
point. A point that is at an end of the joined input edge, within 1e-5 mm,
agrees with the edge. For another point, and for an edge that does not join,
the most likely reading is that the work point is on the edge of the station
record; the reader charges `feature.variable-fillet-station-assumed`. An edge
that does not join keeps its native selection. CADIR stations leave
interpolation and chain start unspecified.

### 13.2 Loft and sweep operands

Feature-label classes `e0ef542fd111340900084eba32a3dc09`, `808b00afd41140881000fca5bba647b5`, and `05daba90d111386100080bbd0663dc09` identify solid loft, surface loft, and sweep respectively. Operand references select records in the feature's PmDc segment.

Type `509e2f31d1110344000881ba32a3dc09` stores an ordered loft-selection list. The content header is followed by one type-2 reference list and the record ends. Each member is a non-null reference to a type `e850314bd111d641000880ba32a3dc09` loft-section selection. A loft-section selection with an empty type-7 map contains:

```text
content_header
entity_link_reference u32
value u8
condition_reference u32
parameter_references u32[2]
map_value u32 = 0
map_marker u32 = 0x30000007
map_count u32 = 0
source_value u32
option_reference u32
```

The record ends after `option_reference`. Section 12 defines the content-header extensions and stamps. `entity_link_reference` selects a kernel-entity link. The link's `selection_source` equals the section's content-header `source_index`, and its non-null body reference selects a kernel-body record. `condition_reference` selects type `6c1c6c3c9a43e3947318e2bbd0c39ff8`. Both parameter references select numeric parameter records of type `264d8790d011f8d10008cabc0663dc09`. The option reference is null or selects a Boolean record. `value` and `source_value` are unsigned scalar fields, not references. All their bit patterns are valid. The sketch sections of a solid or surface loft store `source_value` 1. A face-loop section of a solid or surface loft stores its own content-header source index. When a section has content-header source index 1, both forms store `source_value` 1 and cannot be told apart, so that form is not admitted.

Types `6c1c6c3c9a43e3947318e2bbd0c39ff8`, `02e2e3e0d111480900084eba32a3dc09`, `b7849ca26d4811e38b95b3a06051b440`, `ed2ef031904b9b04d79918b91f1619c8`, and `e211b05c3e46583e928a0cbf3a085834` use the content-header enumeration grammar, with `type_value:i16` and `value:u16`. They identify the loft section condition, loft construction control, sweep construction control, sweep orientation control, and sweep scaling control. The record ends after `value`. Both scalar fields admit all bit patterns.

A non-null property reference in a table slot selects one of the stated record types. A null reference selects no record. The two loft classes use the same slot types.

Loft property slots are:

| Slot | Operand | Record type |
| ---: | --- | --- |
| 0 | Ordered section list | `509e2f31d1110344000881ba32a3dc09` |
| 1 | Part operation | `28be9a72d111440900084eba32a3dc09` |
| 2 | Boolean construction control | `284d8790d011f8d10008cabc0663dc09` |
| 6 | Surface-loft result body wrapper | `474d8790d011f8d10008cabc0663dc09` |
| 7 | Auxiliary loft-selection list | `509e2f31d1110344000881ba32a3dc09` |
| 9 | Boolean construction control | `284d8790d011f8d10008cabc0663dc09` |
| 10 | Loft construction enumeration | `02e2e3e0d111480900084eba32a3dc09` |
| 13 | Solid-loft result object collection | `ae70680ed14a1e86d76248b03c2a96e1` |

The positional two-section solid-loft form has 14 property slots in a type-2 reference list. Slots 3, 4, 5, 6, 7, 8, 11, and 12 are null. Slot 1 selects a part-operation enumeration with type 5. Value 1 creates a new body and value 3 joins the loft to an existing body. Slots 2 and 9 select false Boolean records. Slot 10 selects an enumeration with type 2 and value 0. The list at slot 0 has two distinct section references. The collection at slot 13 has one result-body reference.

In the two-sketch form, each section has `value = 0`, `map_value = 0`, and `source_value = 1`. A solid loft can instead pair one sketch-wire section (`source_value = 1`) and one face-loop section (`source_value = source_index`, participant type `7ca882b3f445b9fffe4a7486104813a4`, keyed wire edges with associative names 1 to n) in either order, retaining the face-loop section record natively with `feature.loft-face-loop-native`. In either solid form, each section condition has enumeration type 2 and value 0, its option is null or false, the first numeric parameter is dimensionless with nominal and model values 0, and the second numeric parameter is angular with nominal and model values π/2 radians.

A surface loft uses the same 14-slot vector. Slot 1 selects a part-operation enumeration with type 5 and value 5. Slots 2 and 9 select false Boolean records. Slot 6 selects the result surface-body wrapper, and slot 13 is null. Slot 10 selects an enumeration with type 2 and value 0. The list at slot 0 has two distinct section references. Each section has `value = 0`, `map_value = 0`, a condition with enumeration type 2 and value 0, an option that is null or false, a dimensionless first parameter with nominal and model values 0, and an angular second parameter with nominal and model values π/2 radians. The two sections differ in `source_value` and keyed wire as follows. One section selects a keyed wire whose edges are the curves of a consumed planar sketch; its `source_value` is 1. The other section selects a face loop: its `source_value` equals its own content-header `source_index`, and its keyed wire has edges with associative names 1 to n. The names are the local edge numbers of the loop. A face-loop section has a participant of type `7ca882b3f445b9fffe4a7486104813a4` in the feature label. That participant starts with the stamped content header of section 12 (two `i32` stamps), followed by a `face_item` reference of type `ccb59f50d1114f6b0008a1ba32a3dc09`, a non-empty type-2 reference list of `edge_item` records of type `82695c37d111516b0008a1ba32a3dc09`, a `group` reference, and a `u32` value. In a loft face-loop section, the value is 1 and `group` names a record of type `b57049dacb41e69bd669c1ab1ec89af8`, which starts with the unstamped state content header of section 12 and `state:i32 = −1`, followed by a type-2 reference list that equals `[face_item, ...edge_items]` in order, and an `owner` reference back to the participant. Outside loft face-loop sections, the same participant record appears with value 0 and a `group` reference of type `532079eed44e16b50af219a35416354f`, which remains opaque. Either section can be first. The result is a sheet body whose side faces carry `NMx_Loft_Surface_Brep_tag` attributes.

Sweep property slots are:

| Slot | Operand | Record type |
| ---: | --- | --- |
| 0 | Boundary patch | `91739422d11107cf000835bd0663dc09` |
| 1 | Path selection | `3b2477a4d1118f96000826bd0663dc09` or `473f20fcd11101cf000835bd0663dc09` |
| 2 | Part operation | `28be9a72d111440900084eba32a3dc09` |
| 3 | Angular parameter | `264d8790d011f8d10008cabc0663dc09` |
| 4 | Extent enumeration | `297d6392d1113cb9000831bd0663dc09` |
| 7 | Feature dimensions | `71f23ed8d2115094a00049803603c8c9` |
| 8 | Sweep construction enumeration | `b7849ca26d4811e38b95b3a06051b440` |
| 9 | Sweep orientation enumeration | `ed2ef031904b9b04d79918b91f1619c8` |
| 10 | Sweep scaling enumeration | `e211b05c3e46583e928a0cbf3a085834` |
| 15 | Result object collection | `ae70680ed14a1e86d76248b03c2a96e1` |

The zero-control solid sweep form uses a type-2 property vector with at least 16 slots. Slots 5, 6, 11, 12, 13, and 14, and all slots after 15, are null. Slot 2 has enumeration type 5 and value 1, 2, or 3, for a new body, a cut, or a join. Slot 4 has the versioned extent type from section 13 and value 3. Slot 3 is angular with nominal and model values 0, and slots 8 and 10 have the type/value pairs `(3, 0)` and `(2, 0)`. Slot 9 is the orientation enumeration with value 0, which turns the section with the path: the decoder states the `follow_path` orientation. Its type is 1 at segment majors 19, 23, and 28 and 2 at segment majors 25 and 29 through 31. A non-null slot 7 selects a feature-dimension list with one member; that member's parameter reference selects the slot-3 parameter record. Slot 15 contains one non-null result-body reference.

Slot 0 contains one profile selection with value 0 and a non-null kernel-entity link. Its selected boundary is one closed chain of edges in one consumed planar sketch, and each edge lies on a line, arc, or circle of that sketch and carries the associative name of that sketch curve. An edge can be a part of its sketch curve, which other curves split. The edges of one name lie on one sketch curve, and each sketch curve has one name. Slot 1 is a profile selection with value 0 and a non-null kernel-entity link. When the section is a closed chain of lines and arcs, its selected path is one complete ordered open wire of whole lines and arcs whose consecutive edges are tangent at their shared point. The path starts at an end that lies in the plane of the section. The section turns with the path: at the start of a path span it lies where the preceding spans carry it, a line translating it along the line and an arc turning it about the arc axis. The result side faces are the role-20 faces of the generating sweep. Each names one section curve and one path span, and it is the surface that the section curve, at the start of the span, generates along the span. A line along a line spans a plane. A line along an arc spans a plane normal to the arc axis when the line is perpendicular to the axis, a cylinder about the axis when the line is parallel to it, and a cone about the axis when the line lies in one plane with the axis and is neither perpendicular nor parallel to it. An arc along a line spans a cylinder of the arc radius about the line direction through the arc center. An arc along an arc spans the torus about the path arc axis whose minor radius is the section arc radius and whose major radius is the distance of the section arc center from that axis. A new body owns one side face for every pair of section curve and path span and two planar caps, roles 4 and 12, which hold the section at the two path ends, and its body has no other face. A cap holds the section when its plane is the plane of the section at that path end. In the single-circle form the section is one complete circle of radius r in one consumed planar sketch and its selected path is one complete ordered open wire, which can have corners and can keep a native path. The result consists of two planar circular caps at the path endpoints and one cylindrical or toroidal side face for each named path span. Each cap boundary is a circle of radius r, each cylinder radius and torus minor radius equals r, and the cap centers are the path endpoints. All these faces belong to the generating sweep and to one solid body. A join keeps this form, and a cut does not: the join result body also holds faces of the bodies it works on, which the generating sweep does not name, and the two caps and one side face for each named path span are still faces of the generating sweep.

In a carrier with the `NMx_*` class chains of section 13, a sweep side face or cap carries class `NMx_Sweep_Generated_Brep_tag` with the legacy naming-attribute prefix of section 13: five common fields, the carrier schema, a source-name count, and that many `(feature_source_index, name_value)` pairs. The tail is `section`, `span`, `role`, and a trailing integer tail as in the family `INV_NMX_SWEEPGENERATED_TAG`, seven zero integers in the usual case, and it belongs to the first source name. The generating sweep owns the face when the first name has its content-header source index and name value −1. A later name in the list belongs to another feature.

Schema-44 generated-face attributes use type `ATTRIB_CUSTOM-attrib`. Five common attribute fields precede a family string and the integers 1, 44, 1, `generator`, and −1. `generator` is the generating feature's content-header source index. The target of the attribute is the generated face.

Family `INV_NMX_SWEEPGENERATED_TAG` then stores `section`, `span`, `role`, and a trailing integer tail: seven zero integers in the usual case, eight trailing integers with nonzero values, among them 1 and 4096, on the far side of a symmetric extrusion, and other lengths and values occur. Role 20 identifies a side face; `section` and `span` identify the associative names of its section curve and path curve. Roles 4 and 12 identify the two terminal cap faces and have zero `section` and `span` values; role 4108 identifies the far cap face of a symmetric extrusion.

Family `INV_NMX_GEN_TAG` with the trailing integers 0, `section`, 260 identifies a loft cap. Family `INV_NMX_ORDERED_GEN_TAG` with the trailing integer 2 and two section groups identifies a loft side face. Each group is a curve name, a section, 258, and two tail integers. The first group names `curve` and `first_section`, and the second group names `last_curve` and `last_section`. A loft with more than two sections stores the group count of its section count, with one group per section in loft order, and a cap tag of such a loft names its first or last section. A procedural loft side face has the tail 0, 0 on one group and the tail 4, `member` on the other group, and its surface stores an unconstrained procedural loft surface whose ordered profile members impose neither support continuity nor a direction constraint. An analytic circular cone side face (`ratio = 1`) instead has the tail 0, 0 on both groups, and all sample points of the first-section curve and last-section curve lie on that cone at distinct constant axial heights. The cap `section` and the side `first_section` and `last_section` are source indices of the section sketches or face-loop sections. `member` is the one-based side-face member index. In the positional form, `curve` is the associative name of a curve in the selected first-section boundary. `last_curve` is the associative name of a curve in the selected last-section boundary. Procedural and analytic cone side faces do not mix in one loft. The cap and side attributes refer to the same generating feature.

In a carrier with the `NMx_*` class chains of section 13, a loft cap carries class `NMx_Generated_Brep_tag` and a loft side face carries class `NMx_Loft_Surface_Brep_tag`, both with the legacy naming-attribute prefix of section 13: five common fields, the carrier schema, a source-name count, and that many `(feature_source_index, name_value)` pairs. A name that the loft generates has count 1 and `feature_source_index` equal to the loft content-header source index, with `name_value` −1. The cap tail is 0, `section`, 260, as in the family `INV_NMX_GEN_TAG`. The side tail is the group count `n` followed by `n` groups `curve`, `section`, 258, 0, 0. It carries no member index, and every group ends with 0, 0. `section` is the source index of the first or last section sketch or face-loop section, and `curve` is the associative name of a curve in the selected boundary of that section. The count is 2, with one group of the first section and one group of the last section, or 3, with two groups of the first section followed by one group of the last section. A loft with more than two sections stores the group count of its section count, with one group per section in loft order, and a cap tag of such a loft names its first or last section. The positional two-section loft names two planar caps, one for each section, and side faces that name every curve of the first section boundary and of the last section boundary. The side faces are distinct, a curve name occurs in one group of one side face only, and the curve names of the side faces equal the complete curve names of the two boundaries. Each side face stores either a plane or a circular cone (`ratio = 1`, count 2) whose named curve sample points lie on that cone at distinct constant axial heights; planar and cone side faces do not mix in one loft. Features after the loft can add other faces to the body.

A solid loft whose part has a closed history chain with a naming-tag state that lists it has its result faces in the state after the feature: the oldest state whose naming tag lists the loft (section 13.10). A loft with part-operation value 1 creates its body, so in both naming forms each face of the result body in that state names the loft; a state whose result body holds a face of another feature does not prove the loft. Later features can remove, split, or copy its cap and side faces in the active body. A remaining cap or side face of the active body whose sole source-name pair is `(generator, -1)` and that names another section or another boundary curve contradicts that state; the loft keeps the reading of the state, and the decoder reports `feature.loft-final-model-contradicts`.

A solid loft with part-operation value 3 has the same sections and controls as one with value 1. The state after the loft holds its caps and side faces in one solid body together with faces that the loft does not name. Those faces belong to a body of the state before the loft, which is the next older state, and the loft result is that body with the loft merged into it. The state before the loft holds one solid body with at least as many faces as the result body holds foreign faces. The join merges faces of the loft into faces of the joined body. In both the legacy and schema-44 forms, the state after the loft can therefore name no cap face of a joined face-loop section, keeping at least one named cap face overall. In the legacy naming form, planar side lofts can also name several cap faces of one section and leave one curve of each section boundary without a side face; cone side lofts require every curve of both section boundaries to have a cone side face. In the schema-44 form, procedural and cone side lofts require all side members or curves to be named, and a join relaxes the equality between the face count of the result body and the number of named faces. Part-operation values other than 1 and 3 keep the loft native.

A sweep path selection uses the profile-selection grammar. Its kernel-entity link selects one keyed wire through the join of the body reference and entity identifier in section 13. The wire's ordered edges are the complete selected chain. A path wire can be open. Its edge naming attributes use the same naming-type and associative-name grammar as section boundaries. An edge name selects the sketch curve whose curve entity-style link has that associative name. When no edge name of the wire selects a curve link of a consumed planar sketch, an edge name names the generated sweep faces. In that case each edge selects the unique non-construction curve of that sketch that the edge runs along in full. When an edge joins to a sketch curve, a side face of the sweep with the edge name as its `span` is a cylinder along that line, or a torus about the center and radius of that arc.

In the whole-line spatial form, the path edge names identify generated sweep spans. Each edge runs along one complete spatial line of a consumed spatial sketch of section 12. The line has that sketch as its owner, and the sketch lists the line among its members. The complete line is unique within that sketch by its carrier and endpoint pair. The two edge endpoints equal the two line endpoints in either carrier direction. The wire member order is the chain order.

A partial loft states solid output when one feature label owned by its source record has class `e0ef542fd111340900084eba32a3dc09`. The admitted partial operand form requires the slot-13 result collection. Section closure does not establish body form. A missing or duplicate owned label leaves body form unstated. The surface-loft label class alone does not admit the solid partial operand form.

Sweep slot 15 and loft slot 13 name result collections. A result collection does not by itself establish the bodies of the input state that a cut or join changes. Those targets remain unread until a stored join establishes their input-state identity and producer. Section-condition enumeration value 0 states no condition. For an interior section (neither the first nor the last entry of the section list), value 1 is read as free interpolation with no explicit section condition. This reading charges `feature.loft-interior-condition-free-assumed` (DE-54). The weight and angle parameters remain in native options, including non-default values; they do not establish a direction or support operand. End-section values 1 and 2 and interior value 2 remain native because their continuity and support operands are not established. Section order, including on a closed loft, determines which entries are interior; the first and last entries keep their existing reading.

The decoder also retains a solid loft whose controls differ from the positional form as a partial loft operation, with loss `feature.loft-definition-partial`. The partial form admits a section list of two or more distinct sections in list order, part-operation values 1 to 4, a true slot-9 Boolean, a non-null slot 7, a non-null slot 8, and section conditions with enumeration values 1 and 2. A section whose record states a sketch wire (`source_value` 1 under a content-header source index other than 1) resolves through its kernel-entity link to the keyed wire and then, under the profile-selection join of the boundary patch in section 13, to the sketch region the wire bounds in one consumed planar sketch; a section in any other form, or whose wire no consumed sketch resolves or two resolve, is retained as an unread profile selection that names its section record. Except for interior value 1 as specified above, a section condition with a value other than 0 is retained as a native section condition with loss `feature.loft-section-condition-native`. A true slot-9 Boolean is read as a closed loop that joins the last section to the first, with loss `feature.loft-closed-loop-assumed`. A non-null slot 7 with slot-10 value 0 is read as guide rails, and with slot-10 value 1 as one centre-line entry; an entry whose record states a sketch wire resolves to the whole sketch curves its keyed wire runs along in one consumed sketch, and an entry that joins no sketch curve is retained as an unread guide or spine path with losses `feature.loft-guide-rails-native` and `feature.loft-centerline-native`. A resolved rail or centre line keeps its effect on the lofted surface unresolved, with losses `feature.loft-guide-rails-effect-unresolved` and `feature.loft-centerline-effect-unresolved`. A non-null slot 8 selects a mapped-point list of type `f0fcb104d611ef62d3973aad7f7bbf66`: the content header, then one type-2 reference list, then the record ends. Each member is a mapped-point record of type `c08ef7cdd6116889bef147ad7f458282`: the content header, one reference to a sketch curve record, and one `endpoint:f64` selector, 0 for the curve start and 1 for the curve end, then the record ends. The decoder reads both records and retains each member as its native record, which the member option names and which holds the curve reference, and states the endpoint selector as a native option; how the members pair across the sections is unresolved, with loss `feature.loft-point-map-pairing-unresolved`. A slot-8 record in any other form — a member that resolves to no record, is not a mapped-point record, or whose selector is not 0 or 1 — keeps the operand native with loss `feature.loft-point-map-native`, and no point map is presented. The open construction controls of these forms are listed in DE-54. Slot-10 value 2 and a non-null slot 3, 4, 5, 6, 11, or 12 keep the loft native.

The decoder also retains a sweep whose path form or controls differ from the zero-control form as a partial sweep operation, with loss `feature.sweep-definition-partial`. The partial form admits the sweep property vector with part-operation values 1 to 4, any construction, orientation, and scaling enumeration values, and a non-null slot 11. The section resolves to the sketch region its keyed wire bounds in one consumed planar sketch, and the path resolves to the whole sketch curves its keyed wire runs along in one consumed sketch, or to its stored straight wire edges with loss `feature.sweep-path-wire-assumed`; a selection whose wire joins nothing is retained as an unread selection that names its profile-selection record. A non-null slot 11 is read as a guide rail: it resolves to the whole sketch curves its keyed wire runs along where that join holds and keeps the rail effect on the section unresolved with loss `feature.sweep-guide-rail-effect-unresolved`, and it is retained as an unread guide path with loss `feature.sweep-guide-rail-native` where the join does not hold. A non-null slot outside slots 0 to 4, 7 to 11, and 15 keeps the sweep native.

### 13.3 Split property references

Feature-label class `baa87183d311347bc000e39545df724f` identifies a split feature. For each non-null property reference, the zero-based slot determines the record type:

Slot | Record type
--- | ---
0 | `1990e1b8d311467bc000e39545df724f` enumeration
1 | `284d8790d011f8d10008cabc0663dc09` Boolean
2 | `f1b2bc24d01121dd0008d0bc0663dc09` face collection
3 | `1790e1b8d311467bc000e39545df724f` enumeration
4 | `91739422d11107cf000835bd0663dc09` boundary patch
5 | `42df52ced011d0d20008ccbc0663dc09` work plane
6 | `9f8f2a40d21120e66000aaabc8433cb0` Boolean
7 | `83aadad54f4375dacd1003b260a8a422` body selector
8 | `474d8790d011f8d10008cabc0663dc09` surface-body wrapper
9 | `ae70680ed14a1e86d76248b03c2a96e1` object collection

The slot-3 enumeration selects the tool reference. Value 1 selects the sketch-curve profile selection list in slot 4. Value 2 selects the work plane in slot 5. Value 3 selects the surface-body wrapper in slot 8. The unused tool reference is null. The work-plane frame follows the grammar and units in section 13.

The slot-0 enumeration has type value 3. Value 3 is a solid split: the slot-1 Boolean is false, slot 2 is null, the slot-4 boundary-patch list is empty for a work-plane or surface tool, the slot-7 selection has one surface-body wrapper, and the slot-9 collection has two or more distinct surface-body wrappers. The slot-7 wrapper is the body that the tool partitions. The slot-9 wrappers are the result bodies, one for each piece. For more than two wrappers the decoder applies this reading and charges `feature.split-result-count-assumed`. A work-plane tool is a work-plane browser node (section 13.1), and the split extends its plane through the body. A surface tool is a surface-body wrapper distinct from the slot-7 wrapper, and the split extends its faces through the body.

In segment major version 19, the selected-face split has a type-2 property list with ten slots and slot-0 type/value `(3, 2)`. Slot 1 is false. Slot 2 is a face collection of distinct face items. Each face item has a type-2 index list with exactly one nonzero u32 selector, and the selectors differ between items. For more than one face item, the most likely reading is that each item selects a face; the decoder applies it and charges `feature.split-face-count-assumed`. A record with an item that lists no selector or several selectors stays native. Slot 3 has type/value `(4, 2)` for a work-plane tool or `(4, 1)` for a sketch-curve tool. With `(4, 2)`, slot 4 is an empty boundary-patch list, and slot 5 is a qualified reference to the work plane; the plane partitions the selected faces. With `(4, 1)`, slot 4 is a nonempty type-2 boundary-patch list of distinct qualified `profile_selection` records with value 0, slot 5 is an unqualified null reference, and the feature label lists the consumed sketch record as its sole participant. Each `profile_selection` links to a wire in a PmDc profile body whose named edges each run along the full length of one non-construction line, arc, or circle of that sketch (or whose edges trace one full circle of that sketch); the sketch curves project along the sketch normal onto the selected faces. The slot-2, slot-4, and slot-7 reference lists have type 2. Slot 6 is false or true; both values retain every resulting face region. The Booleans in slots 1 and 6 have an empty name and a zero name-value word. Slot 7 is a body selection with one surface-body wrapper. Slots 8 and 9 are unqualified null references. Slots 0 through 4, 6, and 7 and the face-collection, boundary-patch, and body-selection members are qualified references. The selected body keeps its wrapper identity, volume, and surface area. The slot-7 wrapper is also the result-body identity. The selected-face operand grammar is independent of the segment major version. Outside segment major version 19, the decoder applies the same face-control reading, retains every resulting face region, and charges `feature.split-face-controls-assumed`.

In segment major version 19, the surface-tool body trim has a type-2 property list with ten slots and slot-0 type/value `(3, 1)`. Slot 1 is false. Slots 2, 5, and 9 are unqualified null references. Slot 3 has type/value `(4, 3)`. Slot 4 is an empty type-2 boundary-patch list. Slot 6 is false or true. Both Booleans have an empty name and a zero name-value word. Slot 7 is a type-2 body selection with one qualified surface-body member. Slot 8 is a distinct surface-body wrapper that supplies the trimming surface. Both wrappers have non-null unqualified body references. Slots 0, 1, 3, 4, 6, 7, and 8 are qualified references. The surface trims the selected body, and the slot-7 wrapper identifies the modified result body. The most likely reading of slot 6 is that of the work-plane trim: true retains the side that the oriented normal of the surface points into, and false retains the other side. The decoder applies it and charges `feature.split-trim-side-assumed`. A record of this shape in another segment major version has the same reading, and the decoder charges `feature.split-trim-version-assumed`.

In segment major versions 19 and 23, the work-plane body trim has a type-2 property list with ten slots and slot-0 type/value `(3, 1)`. Slot 1 is false. Slots 2, 8, and 9 are unqualified null references. Slot 3 has type/value `(4, 2)`. Slot 4 is an empty type-2 boundary-patch list. Slot 5 is a qualified reference to the work plane that the trim uses. Both Booleans have an empty name and a zero name-value word. Slot 7 is a type-2 body selection with one qualified surface-body wrapper that has a non-null unqualified body reference. Slots 0, 1, 3, 4, 5, 6, and 7 are qualified references. The plane trims the selected body, and the slot-7 wrapper identifies the modified result body. The slot-6 Boolean selects the retained side. The plane normal is the normal of the work-plane frame (section 13).

In segment major version 16, the work-plane body trim has the segment-major-19 work-plane form with false slots 1 and 6.

The work-plane body-trim operand grammar is independent of the segment major version. A true slot 6 retains the side that the plane normal points into. A false slot 6 retains the side opposite the plane normal. The rule is the same in every segment major version.

For a solid split or a body-trim form, a qualified slot-7 reference with one qualified surface-body member whose body reference is non-null and unqualified selects a persistent body of the input state when the wrapper has no complete current-body join and is a result member of an earlier, unsuppressed feature in history order.

A solid split or a body trim with slot-3 value 1 has a sketch-curve tool. Slot 4 and the feature label have the form of the selected-face split with `(4, 1)`, and slots 5 and 8 are unqualified null references. The most likely reading is that the selected sketch curves cut the body along the sketch normal; the decoder applies it and charges `feature.split-sketch-tool-assumed`. The other slots have the solid-split form or the work-plane body-trim form. A set of sketch curves states no oriented normal, so the retained side of a sketch-curve body trim stays native with `feature.split-trim-side-native`.

### 13.4 Stored-body base features

Feature-label class `2d11a90cd0118b83000819b00524dc09` identifies a stored-body base feature. Its property vector has three slots. Slots 0 and 1 select surface-body wrappers of type `474d8790d011f8d10008cabc0663dc09`; slot 2 is null. Slot 0 is the stored source body. Its body reference is null or a qualified reference to a kernel-entity link in the same PmDc segment. The link selects a stored kernel-body record in that segment. Its entity identifier selects the unique body with that nonnegative ASM body key in the stored carrier. Slot 1 is the result-body identity. Its body reference is a non-null unqualified external reference. The two wrappers have distinct record identities. Their kernel-entity links have state 0 and `selection_source` equal to the referencing wrapper's `source_index`.

An unqualified surface-body reference is a one-based index in its PmDc metadata section 10. A qualified surface-body reference is a one-based record index in its own segment. The packed word 0 is null. A qualified reference with index 0 does not select a body.

In the surface-body reference form, metadata section 7 has a segment-pair form with 32-byte entries: `segment_id:bytes[16]`, `revision_id:bytes[16]`. Its discriminator is its entry count. Section 8 contains 20-byte revision entries: `revision_id:bytes[16]`, `segment_pair_index:u16`, `reference_count:u16`. The segment-pair index is zero-based into section 7. The revision identifier identifies the referenced revision; it need not equal the segment pair's revision identifier. Section 10 contains 8-byte external entries: `revision_index:u32`, `key_extension:u16`, `header_id:u16`. The revision index is zero-based into section 8. Each section's payload length equals its entry count times its entry width. A revision entry's reference count equals the number of section-10 entries that select it.

The zero-extension external form has `key_extension = 0` and selects the unique kernel-entity link whose `header_value` is 0 and whose `header_id` equals the external entry's header identifier, in the unique segment whose identifier equals the selected section-7 segment identifier. The current-model Base result form selects a kernel-entity link in the document model root's named PmBRep segment. The link's qualified body reference and the carrier footer's selected key select the same active carrier record. The link's entity identifier joins the unique body with that ASM body key in this carrier. A body key is scoped to its carrier. A result identity can survive later changes to that body; it does not state that the current body is the Base source shape. A result whose body is absent from the current model has no current-body join. A Base feature with that result is bound to a history state (section 13.10) when the key of its result wrapper is the key of a body record live in `state_after` and of none in `state_before`; the result body is then the body of that state with the key, and the final model need not contain it. A derived stored-body feature (below) with a result wrapper of a body absent from the current model follows the same rule.

This current-model join applies to every surface-body wrapper. A nonzero unqualified wrapper body reference addresses metadata section 10 in the wrapper's segment. Its zero-extension entry, revision entry, and segment-pair entry select the PmBRep kernel-entity link. The document model root names that PmBRep segment. The link's selection source equals the wrapper's source index, and its qualified carrier reference equals the active carrier footer key. State 0 names a body of the final solid. State 3 names the same current body when the entity identifier equals the unique ASM body key of one body of this carrier. A state-3 link whose key is absent from the current model names no current body and does not name a history body. The carrier identity and entity identifier select one ASM body key and thus one current body. Null references, stored-carrier references, and body keys absent from the active carrier have no current-body identity.

A feature result collection lists persistent surface-body wrapper identities in member order. Each wrapper with a current-body join identifies the produced or modified current body. Combine retains its target wrapper in its result. Move, MoveBody, and Rotate retain the selected wrapper identities. A solid Split names its result wrappers separately from its target wrapper. A selected-face Split or a body trim retains its slot-7 body wrapper. A selection has a complete current-body join only when each selected wrapper names one current body and those body identities are distinct.

An extrusion with part operation 1 (new body) generates the body of its result wrapper. The result collection of such an extrusion holds one wrapper, and a current-body join of that wrapper gives the generated body. The reader names that body in the current name table as generated by the extrusion, with the body role, when the current state holds the body, the extrusion is at or before the current position, no name entry of the body exists, and no other new-body extrusion has a result wrapper that joins the same body. The result collection of an extrusion with part operation 2, 3, or 4 (cut, join, intersection) names the wrappers of the bodies that the operation changes. The operation generates no body, so the reader names no body for it. A result body of such an extrusion that no design state identifies as its result charges `feature.output-not-stated`. The result collections of holes, fillets, and patterns state no part operation in this specification, so the reader names no body for them either, and a result body that no design state identifies as their result charges the same loss. A bound history state identifies that current body when its `result_key` is the body's only ASM body key.

A result wrapper that has no current-body join contributes no current body to its feature's outputs. A solid Split consumes its target wrapper, so the earlier results that name that wrapper have no current body after the Split.

For Combine operands and Split body targets, the slot-1 result wrapper of an earlier, placed, unsuppressed Base or derived stored-body feature is a persistent body of the input state.

A wrapper record owns one feature label, the label in the wrapper's segment whose owner reference selects the wrapper record. The label's counted string is the stored name of the body that the wrapper identifies. A current body has this name only when exactly one wrapper joins the body, exactly one label owns that wrapper, and the string is non-blank and holds no unpaired surrogate. A body with no wrapper join, with several joined wrappers, or with zero or several owning labels has no stored name. One label names one wrapper, so one stored name applies to at most one body.

The derived stored-body form has feature-label class `eecb298e2c45650820104eb55d062c80`. In segment major versions 18 through 31 its three property slots select the stored source-body wrapper, the result-body wrapper, and a source property of type `3cc048210042420ba62103b20b7f4891`, respectively. All three references are non-null and qualified. The label participant list is empty. The source-body wrapper has a non-null qualified body reference. The two body wrappers have the stored-source and current-result identity rules above. The source property in segment major versions 18 through 31 contains the content header followed by one component reference, then ends. The component reference is a non-null qualified reference or the word 0. The source header includes no stamp in versions 18 through 22, one stamp in versions 23 and 24, and two stamps in versions 25 through 31. From segment major version 28, the content headers of the source property and of the derived component include `flags_extension`.

In segment major version 16, the derived source property has the same content header as versions 18 through 22 and one non-null qualified component reference. It ends after that reference. The derived component has a variable-length body.

In segment major versions 18 through 31, a derived component has type `a034363fd31191b5c0000385e89c6b4f` and a state content header with no stamps. Its 32-byte body contains:

```text
state i32 = -1
references u32[4]
marker u32 = 0x30000004
count u32 = 0
terminal u32
```

Versions 18 through 20 end after `terminal`. In segment major versions 21 through 31, the component has a four-byte suffix, `suffix_state:u32 = 0`, after `terminal`, then ends. The first, third, and fourth references are non-null qualified references in the same segment. The second reference and the terminal reference are both non-null qualified references in the same segment, or both the word 0. The target types of the five references, in order, are `9f34363fd31191b5c0000385e89c6b4f`, `604d8790d011f8d10008cabc0663dc09`, `184d8790d011f8d10008cabc0663dc09`, `d77e5d25d311f2b5c0000385e89c6b4f`, and `a7fbcb1db64f16cfe979019eae94a4df`. The third reference selects a transform record. The result-body wrapper selects the current-model body independently of that reference. The word 0 in place of the component reference of the source property, or in place of the second and terminal references of the component, leaves the operands of the derived feature unresolved: the feature stays native, and `feature.derived-source-native` counts it. Where the reader examines the result body, `feature.derived-result-native` names it too.

The feature label names the external source document when its text, or the text after the last `::`, equals the final component of exactly one external-reference path, ignoring ASCII case. The reader records that external-reference entry with the result body and does not read the referenced document. A label that names no such entry, or more than one, keeps external document selection native with `feature.derived-source-native`. The same loss covers a derived feature whose result body is not stated, a component reference that leaves the segment, a component of another type, and the segment-major-16 variable component. Source revision and update dependencies remain open (DE-11).

### 13.5 Attached plates and bend properties

A Corner Seam feature has a 20-slot property list. The Corner Seam slots are:

| Slot | Operand |
| ---: | --- |
| 0 | Seam and gap-measure enumeration, type 8 |
| 1 | Reverse overlap Boolean |
| 2 | Thickness parameter |
| 3 | Gap length parameter |
| 4 | Auxiliary length parameter |
| 5 | Edge collection |
| 12 | Relief size length parameter |
| 13 | Relief shape enumeration |
| 18 | Overlap ratio parameter |
| 19 | Result body collection |

The slot-0 enumeration combines seam option and gap measurement. Its readings are no overlap with maximum gap, no overlap with face/edge distance, and overlap. Slot 1 reverses the overlap side. Slot 18 stores the overlap ratio as a scalar parameter. Slot 13 selects round, square, tear, trim to bend, linear weld, or arc weld relief. Slot 12 stores the relief size independently of the selected shape.

The reader states the seam as `CornerSeam` when all of these conditions hold:

- The property list has 20 slots.
- Slot 5 resolves to exactly two distinct generated edges of features that precede the seam in the history. One edge item can list both selectors, or two edge items can list one each.
- Slot 0 is `(8, 0)`, `(8, 3)`, or `(8, 6)`.
- Slot 3 is a stored nonnegative length.
- Slot 13 is a relief enumeration of type 304 or 501. For values 100 and 101, slot 12 is a stored positive length.

Otherwise the seam keeps its native sheet-metal kind, and `feature.corner-seam-native` names a condition that fails.

Seam values `(8, 0)` and `(8, 3)` read as a butt seam with the slot-3 gap. Seam value `(8, 6)` reads as an overlap seam with that gap. Relief value 100 reads as a round relief with the slot-12 diameter, 101 as a square relief with the slot-12 width, 102 as a tear, and 103 as trim to bend. The reader takes the two edges as the two walls of one corner and charges `feature.corner-seam-pairing-assumed`. An overlap, and a stated seam with the face/edge measure `(8, 0)`, charge `feature.corner-seam-gap-measure-assumed`. Every Corner Seam charges `feature.corner-seam-controls-assumed`. That loss also names the overlapping wall of an overlap seam and each other relief value, which the seam leaves unstated.

The options of the sheet-metal operation retain the seam option, overlap side and ratio, gap and gap measurement, relief shape and size, and the selected edges. Length and ratio operands retain their parameter bindings. The auxiliary length and the remaining Boolean controls retain their source slot roles.

The flange corner control below configures a child corner. A separate Corner Seam stores its controls in its own property slots.

The 17-property attached-plate form has these slots:

| Slot | Operand |
| ---: | --- |
| 0 | Construction-wire profile selection |
| 1 | Direction reference |
| 2 | Thickness-side control |
| 3 | Thickness length parameter |
| 4 | Attachment control `92596ba9d311efa86000b3a99dccefb0` |
| 5, 6 | Null |
| 7 | Edge collection |
| 8 | Feature dimensions |
| 9 | Corner control `83ce7786a946cde11ebd99b4fe02afb2` |
| 10 | Bend relief `64880596d3119a76600081a99dccefb0` |
| 11 | Transition `e9345026d5114c081000e596c28b7ab5` |
| 12 | Attachment selection list `ce2d9b29ad43d8802f132c9a40c9ba90` |
| 13 | Plate scalar control `051772e5a74f641a01386e8f3cc02218` |
| 14 | Null |
| 15 | Result object collection |
| 16 | Part operation; value 3 joins the existing body |

The 15-property attached-plate form has the operands of slots 0 through 14 above, except that slot 6 holds a surface-body property. That body is the result of the plate. The form has no slot 15 and no slot 16.

One flange control form has the following values and reference relations. Direction comparisons use normalized vectors. Parallel directions have dot product at least `1 - 1e-10`; antiparallel directions have dot product at most `-1 + 1e-10`; perpendicular directions have absolute dot product at most `1e-10`.

| Operand | Value or relation |
| --- | --- |
| Plate property count | 17, or 15 with a surface-body property in slot 6 |
| Plate slots 5, 14 | Null |
| Plate slot 6 | Null in the 17-property form; surface-body property in the 15-property form |
| Plate slot 0 | Type `473f20fcd11101cf000835bd0663dc09`, profile selection, value 0 |
| Plate slot 1 | Antiparallel to the first attachment direction |
| Plate slot 2 | Boolean false or enumeration `(2, 0)` places thickness along the consumed sketch normal |
| Plate slot 3 | Positive thickness length |
| Plate slot 7 | Empty edge collection |
| Plate slot 8 | Feature-dimension reference list |
| Plate slot 9 | Corner control with the fields below |
| Plate slot 13 | Scalar 0 |
| Plate slot 16 | Part-operation enumeration `(5, 3)` in the 17-property form |
| Attachment control, first option, second option | Boolean false |
| Attachment first mode, second mode | Enumeration `(9, 1)` |
| Attachment states | `[1, 1, 1]` |
| Attachment first direction | Parallel or antiparallel to the consumed sketch U axis; its sign does not change thickness side |
| Attachment second direction | Perpendicular to the first direction, with a positive component along the consumed sketch V axis, `normal × U`; or antiparallel to V when the first direction is antiparallel to U. Neither sign nor the angle to V changes the thickness side |
| Attachment thickness | Same reference as plate slot 3 |
| Attachment extension | Absent, or state 10 with repeated thickness, radius, attachment, relief width, minimum remnant, and option references |
| Relief control | Boolean |
| Relief form | Same enumeration type as the document-style bend-relief form. A different value reads as the document style and charges `feature.sheet-metal-relief-style-assumed` |
| Relief width | Same reference as the attachment relief-width operand. That operand can name the relief seam gap instead; the relief record then gives the width and the reader charges `feature.sheet-metal-relief-width-assumed` |
| Relief minimum remnant | Same reference as the attachment operand |
| Relief width, depth | Positive lengths |
| Relief minimum remnant, seam gap | Nonnegative lengths |
| Transition control | Boolean |
| Transition form | Same enumeration type and value as the document-style transition form |
| Transition radius | Nonnegative length |
| Corner control, option | Boolean |
| Corner relief, corner, and secondary forms | Enumerations |
| Corner raw value | 0 |
| Corner gap, size, Jacobi radius | Nonnegative lengths |
| Bend property count | 11 with the 17-property plate; 9 with the 15-property plate |
| Bend slot 5 | Null in the 11-property form; same reference as plate slot 6 in the 9-property form |
| Bend slot 6 | Feature-dimension reference list |
| Bend slot 8 | Scalar 6, state 1 in the 11-property form; scalar 0 without a state in the 9-property form. In save-version major 20, the 11-property form can store scalar 0 without a state |
| Bend slot 10 | Boolean true in the 11-property form |
| Bend slots 0, 2, 3, 4, 7 | Same references as plate slots 7, 3, 4, 10, 11 respectively |
| Bend slot 9 | Same reference as plate slot 15 in the 11-property form |
| Bend slot 1 | Same positive radius-length reference as the attachment radius |
| Document style | Same segment and save-version major as the plate |

A plate that fails one of these checks and has a readable profile, thickness, and result projects as a wall with an unread attachment. The reader charges `feature.sheet-metal-wall-attachment-refused`, which names the first check that failed.

The corner-control values configure the flange's corner child feature. The plate and bend do not consume them.

The attachment selection list contains a type-2 reference list after the versioned content header and stamps. Each member selects a selection wrapper of type `799c7cfa5a4ef5b2597b6494fc798db5`. A wrapper contains the versioned content header and stamps followed by `edges:u32`, then ends. `edges` references an edge collection. Its edge-item indexes name edge-selector source indexes as defined in section 13. This path selects edges on the input sheet. It does not name the new plate's profile edges. The plate and bend edge collection can be empty while the attachment selection list is nonempty.

The plate of a plate-and-bend face record joins the existing sheet at one edge. The 17-property form can store the joined edge in slot 5: slot 5 is an edge collection with one edge item, and slots 9 through 14 are null. The item's index reference is an edge-selector source index as defined in section 13. The archived edge revision of the existing sheet that carries an `INV_NMX_MATCHED_ATTRIB` with qualifier 0 and that source index is the joined edge. The slot-7 edge collection is shared with the bend and can be nonempty. A plate with null slots 5 and 12 stores no attachment selection, in the 15-property form and in the 17-property form: no record of the plate, the bend, or the face record names the joined edge. The 15-property form has the attachment control in slot 4 and null slots 9 through 14. A plate whose slots 4 and 9 through 13 are null has no attachment control; it is not an attached plate.

The matching attributes of one selector source index and key can lie on several edge revisions of different geometry in the construction history. The edge that an attached plate selects is the revision of the matching owner that is live in the state before the plate, as section 13.10 defines the state before a feature. The selection resolves when exactly one owner is live in that state.

The generator array of the selector of a joined edge lists source indexes of the records that produced the edge revision. Each value is the `source_index` of exactly one feature record or one pattern feature record of the plate's segment, and the record precedes the plate in the browser history. Plate, bend, extrusion, mirror, and rectangular pattern records occur as generators. A bend record generates edges of its plate, so a plate that joins an edge of an earlier bend follows the plate-and-bend pair of that bend. The joined edge has no producer when a generator value names no record, names more than one record, or names a record that is not part of the neutral history.

Feature-label class `f258f74cd3114f24600047a99dccefb0` identifies a bend. Its 11-property form has these slots:

| Slot | Operand |
| ---: | --- |
| 0 | Edge collection shared with plate slot 7 |
| 1 | Inside-radius length parameter |
| 2 | Thickness length parameter shared with plate slot 3 |
| 3 | Attachment control shared with plate slot 4 |
| 4 | Bend relief shared with plate slot 10 |
| 5 | Null |
| 6 | Feature dimensions |
| 7 | Transition shared with plate slot 11 |
| 8 | Bend scalar control `3441b690d511d8026000a28d4aa6fbb0` |
| 9 | Result object collection shared with plate slot 15 |
| 10 | Boolean control |

The 9-property bend form has slots 0 through 8 of that table. Its slot 5 holds the surface-body property shared with plate slot 6, and it has no slot 9 and no slot 10.

The bend of a 15-property plate with null slots 9 through 14 shares plate slots 7, 3, 4, and 6 at bend slots 0, 2, 3, and 5, and slot 0 is an empty edge collection. Its slots 4 and 7 hold relief and transition records of the bend itself, because plate slots 10 and 11 are null. A bend of this form names no attachment: the plate stores none, and no bend slot selects an edge.

The bend of a 17-property plate with null slots 5, 6, and 9 through 14 shares plate slots 7, 3, 4, and 15 at bend slots 0, 2, 3, and 9, and slot 0 is an empty edge collection. Its slots 4 and 7 also hold records of the bend itself. In both forms, the shared attachment control and result identify the plate whose wall the bend joins to the sheet, and exactly one such plate precedes the bend. The width and minimum remnant of the bend's own relief repeat the references of the attachment control. A relief form that differs from the document style, and an attachment relief width that names the seam gap, charge the assumptions of the relief table. No record of the pair names the joined edge.

The generated names of the archive decide the operation of such a pair. This rule applies when the names of every history state are read. When the names list the plate's source index on a face and do not list the bend's source index, the plate made a wall and the bend made no face. The plate is then a wall with no attached edge: its region, thickness, and side define it completely. The bend leaves the body unchanged and keeps its stored inside radius, relief, and transition values as source options. When one of these conditions fails, the plate keeps an unread attachment and the bend line is unread.

The history states prove that a bend takes the whole joined edge. The proof applies to an attached plate and its bend when the pair selects one edge and the plate profile is one region with one boundary of `n` whole lines and no hole. Compare the faces of the state before the plate with the faces of the state after the bend. An unchanged face keeps its record slot and its surface. The step must have all of these properties:

- It removes one face, a plane. This face is the end face of the sheet at the joined edge.
- It adds two coaxial cylinders. The radii are the inside radius, and the inside radius plus the thickness. The axis is parallel to the plate and to the removed plane.
- It adds two planes parallel to the plate. The distance between them is the thickness.
- It adds `n + 1` planes perpendicular to the plate: one for each profile line other than the joined line, and the two end faces of the bend. At least two of these planes are perpendicular to the cylinder axis.
- It adds no other face.

A bend that ends inside the joined edge leaves a part of the removed end face, or adds the faces of a relief or of a transition. Thus a step with these properties cuts no relief and makes no transition, and no second bend meets the bend at a corner. The attachment, relief, transition, and corner values of that plate, bend, and corner then have no effect on the body. They remain source options.

Type `08dcddc3d311d0976000a7a99dccefb0` stores the flange parent. It contains the state content header without stamps, `state:i32`, a type-2 reference list, and `value:u32`, then ends. The reference list selects the plate, bend, and corner generic-feature records in that order. The parent's feature label has four ordered participants: the consumed planar sketch, that plate, that bend, and that corner. The consumed sketch defines the plate's planar profile. The attached-plate slot-0 kernel selection stores its construction wire; that wire is not the closed boundary of the consumed sketch.

For a plate owned by a `08dcddc3d311d0976000a7a99dccefb0` flange record, slot 1 is antiparallel to the first attachment direction. Slot 1 is in the sketch plane. It does not define the thickness direction. Slot 2 Boolean false or enumeration `(2, 0)` places the plate between the sketch plane and its positive-normal offset by the thickness. Reversing the first attachment direction does not reverse this offset.

Type `b07438a0d4113812600018aa9dccefb0` stores the contour-flange parent. Its payload has the flange-parent layout: the state content header without stamps, `state:i32`, a type-2 reference list, and `value:u32`, then ends. The reference list selects the plate, bend, and corner generic-feature records in that order. The parent's feature label carries the contour-flange name and the four ordered participants of a flange label: the consumed planar sketch, that plate, that bend, and that corner.

The contour plate has the 17-property form with these slot roles. The scalar values in the table describe the standalone form:

| Slot | Operand |
| ---: | --- |
| 0 | Plate profile selection, value 0; its kernel wire is the open profile path |
| 1 | Travel direction along the consumed sketch normal |
| 2 | Plate-side enumeration `(2, 0)` |
| 3 | Travel length parameter |
| 4 | Contour attachment control `40b45504d4115612600018aa9dccefb0` |
| 5, 6, 14 | Null |
| 7 | Empty edge collection |
| 8 | Feature dimensions |
| 9 | Corner control |
| 10 | Bend relief |
| 11 | Transition |
| 12 | Null for a standalone contour; attachment selection list `ce2d9b29ad43d8802f132c9a40c9ba90` for an edge-attached contour |
| 13 | Plate scalar control 0 |
| 15 | Result object collection |
| 16 | Part operation; `(5, 1)` makes a new body in the standalone form |

The slot-3 parameter is a length parameter, or a parameter with a dimensionless base unit whose value is the travel length in internal centimetres. The edge-attached contour uses the attachment selection list and wrappers defined above. The attachment order follows the list-member order, then each wrapper's edge-collection member order, then each edge item's source-index order. The selectors join the B-rep edge revisions of the input sheet before the contour flange by the source-index and key rule of section 13. The selected edge is the free boundary of the input sheet before the bend setback.

The contour attachment control contains the attachment control fields followed by these fields, then ends:

```text
extension u32   absent in some documents
value u8
```

When the record has one byte left after `second_option`, `extension` is absent and that byte is `value`. A contour flange whose attachment control has no extension keeps the same attachment checks except the extension relation, which has no record to test. The type check of its references then covers the 11 references of the plain attachment form.

In the standalone form, `thickness` is the sheet thickness and `radius` is the inside bend radius. The first direction is the same reference as plate slot 1. The second direction references a stored direction record; the contour flange does not consume its vector. `control`, `first_option`, and `second_option` are Boolean false. `first_mode` is enumeration `(9, 1)` and `second_mode` is enumeration `(9, 4)`. `states` is `[1, 1, 1]` and `value` is 0. `extension` references a state-10 attachment-state record whose `attachment` is the contour attachment control and whose other references repeat the thickness, radius, relief width, minimum remnant, and option references. The relief and transition satisfy the relief and transition relations of the flange control form. The two relief assumptions of that form apply: a relief form value that differs from the document style charges `feature.sheet-metal-relief-style-assumed`, and an attachment relief width that names the seam gap charges `feature.sheet-metal-relief-width-assumed`. The transition form equals the document-style form.

The contour bend has the 11-property form. Slots 0, 3, 4, 7, and 9 are the same references as plate slots 7, 4, 10, 11, and 15. Slot 1 is the attachment radius reference and slot 2 is the attachment thickness reference. Slot 5 is null, slot 6 is a feature-dimension list, slot 8 is bend scalar 6 with state 1, and slot 10 is Boolean true. In save-version major 20, slot 8 can be bend scalar 0 without a state. The contour corner has the seven-property form. Its slots 0, 3, 4, and 6 are the same references as plate slots 9, 12, 0, and 15; slots 1 and 5 are null; slot 2 is a feature-dimension list.

For plate-side enumeration `(2, 0)` and contour attachment modes `(9, 1)` and `(9, 4)`, the thickness extends opposite the consumed sketch plane normal crossed with the tangent of the first selected profile curve in its stored direction. The profile curves follow the slot-0 wire order. Plate-side enumeration `(2, 1)` reads as the other side and charges `feature.sheet-metal-contour-side-assumed`. Another value keeps the contour flange native.

A standalone contour flange makes one sheet. The open profile is the ordered chain of curves of the consumed sketch named by the slot-0 wire edges. Because the slot-0 construction wire can be offset from the sketch curves with unnamed interior bend arcs between named edges, the decoder requires the first and last wire edges to be named, skips unnamed interior edges, collapses consecutive repeated naming identifiers, and verifies that the resolved distinct non-construction sketch curves form an open chain without testing geometric coincidence (`Piece::new`). Whether a partial or trimmed named edge can occur in stored files is not settled here. The sheet travels from the profile plane along slot 1 by the slot-3 length. Its thickness is the attachment thickness, and the bends at the profile vertices have the attachment radius as inside radius. The bend and corner children store the bend and corner operands of that one sheet. They make no separate body: the plate, bend, and corner refer to one result collection.

The bend radius in slot 1 repeats the radius reference of the attachment control. The flange record owns ordered plate, bend, and corner children. Each child is a separate generic feature with its own source index, label owner, state, and history position. Sharing an attachment control identifies the plate and bend pair. The reader finds the pair from unique plate and bend feature labels in the same segment and the repeated plate/bend operand references in the table. A flange parent with a corner child is not required for this join. More than one matching plate leaves the bend unpaired. The bend must occur after the plate in neutral history. The inside radius, the relief width, depth, minimum remnant, and seam gap, and the transition radius are length parameters; the bend names each through its slot 1, relief, and transition records. An attachment refusal on a partial wall reports the first failed attached-plate check as well as the retained attachment loss. The bend is not a property sub-record of the plate. The plate and bend refer to a common result-body wrapper; result identity alone does not select a history revision. Neither the attachment control nor the bend's property vector contains an angle parameter.

Feature-label classes `7f588068b74378a0559515946f7a1c12`, `852f6bb0d411db6f60004daa9dccefb0`, and `aaf21093d344209a04cc799656cd7e09` identify a corner, a hem, and a flat-pattern definition respectively. The decoded browser owner and participant references establish the flat-pattern definition's history position. They do not establish that this record is settings for the model-root operation or a separate derivation of the flat state. The definition reads as a flat-pattern operation in its existing position and charges `feature.flat-pattern-definition-assumed`. Neither reading changes the folded part. Its stored values keep their native records and take no operand role. The corner has six or seven properties. Its slots are:

| Slot | Operand |
| ---: | --- |
| 0 | Corner control shared with plate slot 9 |
| 1 | Surface-body property shared with plate slot 6 in the six-property form; null in the seven-property form |
| 2 | Feature dimensions |
| 3 | Attachment selection list shared with plate slot 12 |
| 4 | Plate profile selection shared with plate slot 0 |
| 5 | Null |
| 6 | Result object collection; absent in the six-property form |

Each attachment selection wrapper selects an edge collection. Each edge item in that collection stores its ordered edge-selector source indexes. One wrapper can select several edges. The reader keeps this order for an attached plate and its paired bend. Several wrappers and several selectors in one edge item are permitted. Each selector must be distinct. When no generated name or stored input revision resolves the selection, a direct stored selector and its sampled edge geometry retain a native integer pick with a witness. The pick does not assert a resolved topology identity. A stored native pick does not require its selector generators to resolve to preceding neutral features. The selector and witness remain available when a generator stays native. The direct selector must name the selected edge item, and the stored selectors must name the same body reference and body source index. A missing selector, repeated selector, mismatched item, or different body refuses this form with the attachment-edge-name reason. A missing resolved identity alone does not make the plate a plain wall. When the local relief enumeration has the document-style domain but a different value, the reader assumes `style_default`, keeps the stored relief dimensions, and charges `feature.sheet-metal-relief-style-assumed`. The loss names the local and document-style enumeration pairs. It does not assign an established geometric meaning to the local form. A different enumeration domain still refuses the relief. The paired bend names the plate and repeats its ordered attachment picks; it keeps the stored inside radius, relief, and transition. The flange owns one bend feature independently of the number of selected edges. The corner control and selections are shared operands, not references to the parent flange. The corner result collection has a distinct identity or repeats the plate result collection. Distinct collections can contain the same surface-body member. The ordered flange children and label participants identify the owning plate, bend, and corner.

The unchanged corner form has one or more selected attachment edges and the shared plate/bend/corner operands above. Each edge selector selects an edge of the preceding sheet: one persistent generated edge through the naming join in section 13, or one stored edge revision through the matching attribute of the selector in section 13. The six-property form repeats plate slot 6 as its result-body property. The seven-property form repeats plate slot 15 as its result collection. Its corner form is type 8 value 3, its option is true, and its raw word is 0. The unchanged body is settled for these control and relief enumerations:

| Control | Relief form | Secondary form |
| --- | --- | --- |
| true | 304:103 | 304:303 |
| true | 501:103 | 501:303 |
| false | 501:100 | 501:303 |

Each other control, relief, and secondary combination, and corner form type 8 value 5 with any combination, also reads as unchanged. For these the unchanged body is the most likely reading. The reader applies it and charges `feature.corner-treatment-assumed` for each corner, because the construction that these forms select is open (DE-08). All other conditions of the form apply to them. Another corner form keeps the corner native.

The plate, bend, and corner occupy active positions in the document model history. The corner source index occurs in no generated-name attribute in the current carrier or its stored construction-history revisions. The record framing covers the carrier and archive, and each generated name uses a source-name prefix defined in this section or section 13. The corner leaves the input body geometry and topology unchanged. Its gap, size, Jacobi radius, and other control operands remain stored values. The paired bend must select the same number of resolved attachment edges as the corner operands. Empty and unresolved attachments do not supply this proof. Complete absence of the corner source from generated names covers all selected attachments, not only the first. For one edge this absence settles the forms of the table above. For more than one edge the unchanged body is the most likely reading: the reader applies it and charges `feature.corner-unchanged-edges-assumed`, because the pairing of each edge with a bend region is open (DE-08). A generated face or edge name for the corner prevents this reading. The number of generic bend children alone does not identify this form. A corner between two walls requires stored selections for both walls and a stored seam form, gap, relief, and overlap side before it can become `CornerSeam`; the attachment-edge count alone does not identify a seam.

The ten-property hem form uses slots 0 through 9 for plate-profile selection, direction, thickness parameter, control `e5b810b3d411a37a600050aa9dccefb0`, edge collection, bend relief, body selector `83aadad54f4375dacd1003b260a8a422`, feature dimensions, transition, and bend scalar control. The hem is a separate labeled generic feature.

All property layouts below start after the versioned content header and stamps. All named references use the packed PmDc record-reference grammar of section 12. Length parameters use internal centimetres. Their formula graph preserves the distinction between a literal value and a reference to a sheet-metal style parameter.

Attachment control fields are:

```text
control u32
thickness u32
first_mode u32
directions u32[2]
radius u32
second_mode u32
relief_width u32
minimum_remnant u32
first_option u32
states u8[3]
second_option u32
```

`control`, `first_option`, and `second_option` reference Boolean properties. `thickness`, `radius`, `relief_width`, and `minimum_remnant` reference length parameters. `directions` reference two direction records. `first_mode` and `second_mode` reference enumeration type `7267cc3bd31104a96000b3a99dccefb0`. The extended attachment form adds one terminal `extension:u32` reference to type `93596ba9d311efa86000b3a99dccefb0`. The record ends after `second_option` or `extension`.

Type `93596ba9d311efa86000b3a99dccefb0` is an attachment-state record. It uses the state content header without stamps, followed by these fields:

```text
state i32
thickness u32
radius u32
attachment u32
relief_width u32
minimum_remnant u32
options u32[2]
```

`attachment` references the attachment control or a hem control of type `e5b810b3d411a37a600050aa9dccefb0`. The remaining references repeat its length-parameter and Boolean operands. The record ends after `options`.

Bend relief fields are:

```text
control u32
width u32
depth u32
form u32
minimum_remnant u32
seam_gap u32
```

`control` references a Boolean. `width`, `depth`, `minimum_remnant`, and `seam_gap` reference length parameters. `form` references enumeration type `720c3e2bd311976060007aa99dccefb0`. The width and minimum-remnant references repeat those of the attachment control. The record ends after `seam_gap`.

Transition fields are:

```text
form u32
control u32
radius u32
```

`form` references enumeration type `07a66130d4118895600053aa9dccefb0`, `control` references a Boolean, and `radius` references a transition-radius length parameter. The record ends after `radius`.

Corner control fields are:

```text
control u32
gap u32
size u32
relief_form u32
corner_form u32
secondary_form u32
jacobi_radius u32
value u32
option u32
```

`control` and `option` reference Booleans. `gap`, `size`, and `jacobi_radius` reference length parameters. `relief_form` and `secondary_form` reference type `720c3e2bd311976060007aa99dccefb0`; `corner_form` references type `e0a8d8afd3117d5a0008928f8b1f0f69`. `value` is a raw u32 word. The record ends after `option`.

Types `7267cc3bd31104a96000b3a99dccefb0`, `720c3e2bd311976060007aa99dccefb0`, `e0a8d8afd3117d5a0008928f8b1f0f69`, and `07a66130d4118895600053aa9dccefb0` contain the versioned content header and stamps, followed by `type_value:i16` and `value:u16`, then end. Their type values are 9, 304 or 501, 8, and 4 respectively. An enumeration value is a scalar, not a record reference.

The sheet-metal style record has type identifier `13234560d3117a0d6000ecb21d6eefb0`. For PmDc segment major versions 28, 29, 30, and 31, its operand prefix contains:

```text
prefix bytes[30]
thickness u32
bend_radius u32
bend_relief_form u32
bend_relief_width u32
bend_relief_depth u32
corner_relief_form u32
corner_relief_size u32
seam_gap u32
minimum_remnant u32
option u32
values u32[3]
transition_form u32
transition_radius u32
```

For PmDc segment major versions 20, 21, 23, 25, 26, and 27, the same operand sequence has `prefix bytes[26]` in place of `prefix bytes[30]`. For PmDc segment major versions 17, 18, and 19, the same operand sequence has `prefix bytes[26]` in place of `prefix bytes[30]` and `values u32[8]` in place of `values u32[3]`. The operand prefix ends after `transition_radius`; the record continues with a suffix. A segment major version other than 17 through 21, 23, and 25 through 31 has no style operand layout.

The length operands reference the parameters `Thickness`, `BendRadius`, `BendReliefWidth`, `BendReliefDepth`, `CornerReliefSize`, `SeamGap`, `MinimumRemnant`, and `TransitionRadius`. The relief-form references select type `720c3e2bd311976060007aa99dccefb0`. The transition-form reference selects type `07a66130d4118895600053aa9dccefb0`. The option references a Boolean. Enumeration identity includes both `type_value` and `value`; equal values in distinct types do not identify equal forms. The sheet-metal rule retains `corner_relief_form`, `corner_relief_size`, `seam_gap`, `minimum_remnant`, `transition_form`, and `transition_radius` in its `source_settings` alongside the active unfold rule, binding length settings to their projected parameters when available. A length formula that consists of a parameter-reference expression to the style operand uses that style parameter. A literal expression is an explicit length operand, including when its evaluated value equals the style parameter.

A `PmApp` record with type identifier `3e0b6bdaf5417a648da91fbd093fe213` stores one unfold rule. For `PmApp` segment major versions above 23, its payload contains:

```text
header_value u32
header_id u16
state u8
flags u16
padding u16 = 0
values u16[2]
default_state u32
value u32
name_reference u32
name utf16
long_name utf16
style_state u16
key utf16
form u32
expression utf16
display utf16
```

For `PmApp` segment major versions 17 through 23, the payload has the same fields without `padding`. Each `utf16` field is a u32 code-unit count followed by that many UTF-16LE code units. A suffix follows the fields. `expression` is the K-factor expression text. When the text is a decimal number of ASCII digits with at most one decimal point and at least one digit, optionally followed by the unitless suffix ` ul`, the K-factor is the value of that decimal number.

A `PmApp` record with type identifier `20d0a6fdd2118f936000a1b70b02ecb0` stores one style category. Its payload contains:

```text
header_value u32
header_id u16
category_len u32
category bytes[category_len]
value u32
reference u32
form u32
entry_count u32
entry_values u32[2]
entries (name utf16, rule u32)[entry_count]
```

`category` is ASCII. `entry_values` is present only when `entry_count` is above zero. Each entry `rule` is a one-based record index in the same `PmApp` segment, with the reference qualifier in bit 31. A suffix follows the fields. The category `SheetMetalUnfold` selects the active unfold rule. The active unfold rule exists when the document has exactly one `SheetMetalUnfold` category record, the record has exactly one entry, the entry `rule` selects an unfold-rule record, and the entry `name` equals the rule `name`.

The plate scalar control contains `value:u32` after its versioned content header and stamps. The base bend scalar control contains `value:u32` after that header and stamps. The extended bend scalar control contains `value:u32` and `state:u8`. Each record ends after its last stated field.

Feature-label classes `1a4066115a4744b315a62ab003a988a7` and `e9a3cc35a84fd15b179fa499ab579fa5` identify an Unfold and a Refold. An Unfold flattens bends of a sheet-metal body, and a Refold restores flattened bends. Each is a separate labeled generic feature with eight properties:

| Slot | Operand |
| ---: | --- |
| 0 | Body selection `83aadad54f4375dacd1003b260a8a422` of the sheet-metal body |
| 1 | Face item of the stationary face |
| 2 | Face collection of the bend faces |
| 3 | Boolean |
| 4 | Fold list `39aa157e5441b3cb7ceab7875194c38a` |
| 5 | Null |
| 6 | Null |
| 7 | Fold enumeration: type `a3eb88462242225c481151b12ef4b063` in an Unfold, type `6e3db2eb4149fe4f20fb6c811f2110b4` in a Refold |

The body selection names one body. The stationary face item selects one face. The bend face collection contains one face item for each selected bend face. A bend that a cut divides contributes the faces of each remaining part. The fold list contains the versioned content header and stamps, followed by a type-2 reference list, then ends. Each fold enumeration contains the versioned content header and stamps, followed by `type_value:i16` and `value:u16`, then ends; the type value is 5. The Refold record and its operands contain no reference to an Unfold.

In the projected form, slot 3 is Boolean true, the fold list is empty, and the fold enumeration is `(5, 1)`. The Unfold keeps the slot-1 face item as its stationary face and the slot-2 face collection as its bend faces. The Refold has no source Unfold.

Feature-label class `55dbdf16d3118c9b6000f2b21d6eefb0` identifies a sheet-metal Cut with 20 or 34 property slots. Slot 0 references the part-operation enumeration `(5, 2)`. Slot 6 references an extent enumeration of type 11 before segment major version 22 and type 12 from version 22. The feature label has one sketch participant.

The 20-property Cut has a boundary patch in slot 1, a direction in slot 2, parameters in slots 4 and 5, Booleans in slots 3, 7, 16, and 18, feature dimensions in slot 15, and a result object collection in slot 19. Slot 4 references the distance parameter. Slot 5 references the taper parameter. Extent value 1 selects distance and value 5 selects through-all. Slot 16 is the cut-across-bends Boolean. A cut across bends terminates through all material. Slot 18 is the cut-normal-to-flat Boolean.

The 34-property Cut has slots 0 through 7 and slot 15 in the roles of the 20-property Cut. Slot 26 is its result object collection. Slots 31 and 33 are Booleans. Slots 8 through 14, 16 through 25, 27 through 30, and 32 are null. The decoder reads a 34-property Cut only when these slots are null; otherwise the Cut stays native with `feature.extrusion-operands-native`. Slot 23 is null, so the 34-property Cut does not store the extrusion's copy of the slot-1 boundary patch. The decoder reads slot 31 as the cut-across-bends Boolean and slot 33 as the cut-normal-to-flat Boolean, in the order of slots 16 and 18, and charges the Cut layout assumption.

### 13.6 Patterns

Feature-label class `dac27a76d2110d2e60002aab01f31bb0` identifies a rectangular pattern. In feature mode, the participant list of the pattern record gives the seed feature records in seed order. Each seed is a distinct feature or pattern-feature record in the same segment and precedes the pattern in the same model history.

The suffix property slots are numbered from zero, including the six references before `control`. Slot 0 is the pattern placement transform. Slot 1 is the instance-suppression record. Slot 2 is the computation-mode integer variable. Slot 4 is the auxiliary selection-control record. Slot 5 is the feature-dimension collection. Slot 6 selects the seed mode: false selects features from the participant list; true selects bodies from the object collection in slot 10 and has an empty participant list. Feature mode uses slot 9 for the result object collection and has a null slot 10. The fixed-spacing body branch has a null slot 9. Its slot-10 collection identifies both the selected bodies and their result identities: each selected body retains its surface-body wrapper as its instances are added. The collection members use the surface-body identity rule stated above.

The direction-slot base is 12 in segment major versions 15 through 20, and 18 from version 21. For direction index `i` equal to 0 or 1, the slots are:

| Slot | Meaning |
| --- | --- |
| `base + i` | Instance count, including the seed, in the integer variable's equal nominal and model values |
| `base + 2 + i` | Spacing parameter, in internal centimetres |
| `base + 4 + i` | Direction selection |
| `base + 6 + i` | Direction control 0 Boolean |
| `base + 8 + i` | Direction control 1 Boolean |
| `base + 10 + i` | Direction control 2 Boolean |
| `base + 12 + i` | Direction control 3 Boolean |

A null second count selects one direction and requires null second spacing, direction, and control slots. A present second count selects two directions and requires its spacing, direction, and control records. Counts are positive u32 values. Their product is at least 2 and fits u32. The slot-2 integer variable stores the computation mode in equal nominal and model words. The fixed-spacing feature and body branches have an identity placement transform. Slot 2 stores the Compute option: 0 Identical, 1 Adjust, 2 Optimized. Identical places each instance as a translated copy of the seed result. Adjust recomputes the feature extents of each instance at its position, so an instance whose seed extent ends at a model face can differ from the translated seed. Optimized copies the seed result; where a translated copy does not fit the model, the application drops that instance and flags the feature. Each branch has an empty prefix property-reference list and a zero `control` byte. Its extension values are zero except extension value 5, which equals the product of the direction counts, with an absent second direction counted as 1. From segment major version 21, slots 12 through 17 are null in both branches. Feature mode has a false slot-6 Boolean. Both branches have a false slot-11 Boolean and false values for controls 1, 2, and 3 of each present direction, whose selections open item DE-50 states. The spacing is positive. Control 0 of a direction selects how its spacing parameter reads: false, the spacing is the distance from one instance to the next; true, the spacing is the distance from the first instance to the last, and the step between neighbours is that distance divided by one less than the count, which is then at least 2. The displacement of instance `(u, v)` is `u * step_0 * direction_0 + v * step_1 * direction_1`, with zero-based coordinates below the corresponding counts. A direction is normalized before its spacing is applied. The seed is at `(0, 0)`. The direction counts retain their nominal grid sizes.

Type `bef06e8d354cc7aad7c88db7ea9b0ffb` stores instance suppressions. After the content header, it stores the u16 pair `4, 0x3000` and a u32 count. A nonzero count adds two zero u32 metadata values, then that many pairs of u32 coordinates. A pair `(i, j)` holds the place along direction 2 in `i` and the place along direction 1 in `j`. The places are one-based direction indices, including the seed, so the second coordinate is at most the first count and the first coordinate is at most the second count, which is 1 where the second count is null. The pair omits the instance at zero-based grid position `(j - 1, i - 1)`. Each pair is unique and is not `(1, 1)`. An empty list ends after its count. Feature suppression in the content-header flags is independent of these individual instance suppressions.

Type `14e8b317d2114d68600034ab01f31bb0` binds an instance count to a parameter. Its content header stores no stamps. Then `marker:u32 = 0xFFFFFFFF`, a reference to a parameter of type `264d8790d011f8d10008cabc0663dc09`, and a reference to the integer variable `dfd51dbbd1116e72000817bd0663dc09` that parameter drives end the record. The parameter is dimensionless and its model value equals the model value of that integer variable. A direction count of a rectangular pattern, or the count of a circular pattern, whose integer variable a binding record references is driven by that parameter. A count with no binding record is a constant. The driving parameter is an integer parameter, and the count is that parameter.

Type `5a4a6899d2117fec6000b0abc8433cb0` stores auxiliary selection controls. After the content header it stores two record references and one u8 control. The fixed-spacing feature and body branches have zero references and a zero control in this record and null slots 3, 7, and 8.

A direct direction selection names a direction record of type `40df52ced011d0d20008ccbc0663dc09`. This record has entity flags 0, parameter 0, and an absent or zero extension in the fixed-spacing branches. A work-axis geometry reference in a cached selection uses the work-axis grammar above, including its versioned content-header stamps. The fixed-spacing work-axis form has zero entity flags and u32 values, an empty reference list, no `0x203` marker, state 0 or 1, and a nonzero span.

Types `7b4544a2ab4d9e16850c48a21edf9e3a` and `aa7b97a57045795897b51396ffc5d631` store cached line selections. Their content headers have no stamps. The single-line branch has selection form 1 and curve form 23. The header is followed by `state:i32`, a reversal-Boolean reference, a geometry reference, `selection_form:u32`, u16 value 0, and `curve_form:u32`. Selection form 1 with curve form 23 stores three finite f64 triples: a line origin, a nonzero line span, and a selection point. A u8 value 1 follows. Type `7b4544a2ab4d9e16850c48a21edf9e3a` ends with two source references; type `aa7b97a57045795897b51396ffc5d631` ends with one. Type `7b4544a2ab4d9e16850c48a21edf9e3a` also stores selection form 1 with curve form 11 for a circular-arc edge selection (151 bytes after the content header): after `curve_form`, it stores `center:f64[3]`, unit `axis:f64[3]`, unit orthogonal `ref_dir:f64[3]`, positive `radius:f64`, distinct finite `start_angle:f64` and `end_angle:f64`, a `pick:f64[3]` lying on the circle in the arc plane, a u8 value 1, and two source references. The decoder retains this circular-arc edge selection as a typed native operand rather than projecting it as a linear or rotated circular run, because a rectangular pattern along an arc translates instances with identical orientation rather than rotating them about the arc axis. The fixed-spacing branches have state 1 or 2 for type `7b4544a2ab4d9e16850c48a21edf9e3a`, state −1 for type `aa7b97a57045795897b51396ffc5d631`, and non-null geometry and source references that resolve in the same segment. The span supplies the direction. A geometry reference to a work axis has the same normalized span as that work axis. The referenced reversal Boolean negates the direction before the spacing is applied. Type `aa7b97a57045795897b51396ffc5d631` also stores selection form `n` with curve form 23, for `n` at least 2. The body after the content header is `45 + 54 * n` bytes. After the geometry reference come `selection_form:u32` and `n` entries. Each entry holds `zero:u16 = 0`, `curve_form:u32 = 23`, `origin:f64[3]` and `span:f64[3]`; the `zero` and `curve_form` of the first entry are the fields that follow `selection_form` in the single-line branch. A selection point, a u8 value 1 and one source reference end the body. The entries form a straight chain when each entry starts at the end of the previous one and each span is parallel to the previous span with a positive dot product. The join distance `|origin + span - next origin|` is at most 1e-9 internal centimetres, and the sine of the angle between consecutive spans is at most 1e-9. The first span of a straight chain supplies the direction, and the chain has the state, reference and reversal rules of the single-line branch. A chain with a gap, a bend, a reversal or a zero span supplies no direction.

A circular-pattern record has type `31719706d211323260002cab01f31bb0`, and feature-label class `9426c2b6d211263660002cab01f31bb0` identifies it. The record has the generic 30-byte feature prefix through `outline_value`, then a type-2 property-reference list, `value:u32`, a type-2 participant-reference list, six property references, `control:u8`, and a tail of property references that ends the record. The tail holds a whole number of references, and no byte follows the last reference. The six references before `control` are the placement transform of type `184d8790d011f8d10008cabc0663dc09`, the instance-suppression record, a whole-number variable, a Boolean, the auxiliary selection-control record, and the feature-dimension collection. The prefix property-reference list is empty, and `control` is 0 in this form. The participant list gives the seed records, and each seed is a distinct feature or pattern-feature record that precedes the pattern in the same model history.

The tail states its fields in a release-dependent order and with a release-dependent number of null references, so a reader locates each field by the type of the record that its reference names. The tail holds one whole-number variable of type `dfd51dbbd1116e72000817bd0663dc09` with equal nominal and model words, which is the instance count including the seed; one angle parameter; one work-axis record of type `896cf08ed1113c0460007cb801f31bb0`, which is the axis of the run; one mode enumeration of type `2ee62b8bd211dcdb6000a6abc8433cb0`; one object collection of the result surface-body wrappers, which is not empty; and Booleans. A qualified tail word is a record reference. An unqualified tail word is not a record reference, which is an exception to the rule of section 4. A nonzero unqualified tail word is read as a redundant instance count, which must equal the count variable. This reading charges `feature.circular-pattern-count-copy-assumed`. A mismatch keeps the pattern native. Every other word of the tail is null. The count is at least 2, and the angle is positive. The object collection states the result surface-body wrappers of the pattern. Where section 13.10 does not identify a wrapper as the result of the pattern, the decoder reports `feature.output-not-stated`.

The lead Boolean states the meaning of the angle. A false Boolean makes the angle the whole angle of the run. An angle of one full turn spreads `count` instances evenly about the axis, at a step of `2π / count`. A smaller angle places a copy at both ends of the run, at a step of `angle / (count − 1)`. A true Boolean makes the angle the step from one instance to the next. The run turns right-handed about the axis direction. The axis point and direction use internal centimetres. The instances of the run include the seed.

The mode enumeration of type `2ee62b8bd211dcdb6000a6abc8433cb0` stores `type_value:i16` at offset 0, `value:u16` at offset 2, and from zero to three u32 values after offset 4, with offsets relative to the end of the versioned content header. `type_value` is 3. `value` is 2 or 3. The neutral projection states no meaning for `value` (DE-49).

The instance-suppression record of a circular pattern has the layout and the record type of the rectangular-pattern record. A pair `(i, j)` of a circular pattern has `j` = 1 and omits the instance at zero-based place `i − 1` along the ring.

A projected circular pattern states its axis, its instance count, and its angle. The decoder keeps a circular pattern native when a tail reference names a record outside the fields above, when the count is below 2, when the angle is not positive, when a tail Boolean is true, or when its `control` byte is not 0, and reports `feature.circular-pattern-operands-native`. The native-operand note identifies a true tail Boolean or the absence of a resolved tail work axis when that guard applies. The decoder does not read a selected edge or face as the axis. It reports `feature.circular-pattern-mode-unread` for a projected pattern whose mode `value` it cannot interpret, `feature.circular-pattern-angle-step-assumed` for the step form, and `feature.circular-pattern-omissions-assumed` for a pattern that lists left-out copies.

### 13.7 DeleteFace property vector

Feature-label class `686e16d3334f637161a6a19bdd3d2be8` identifies DeleteFace. Its four-slot form stores a type-2 property-reference list with these slots:

| Slot | Record type | Property |
| ---: | --- | --- |
| 0 | `f1b2bc24d01121dd0008d0bc0663dc09` | Face collection |
| 1 | `284d8790d011f8d10008cabc0663dc09` | Boolean |
| 2 | `284d8790d011f8d10008cabc0663dc09` | Boolean |
| 3 | `83aadad54f4375dacd1003b260a8a422` | Ordered body selection |

The face collection references face-item records of type `ccb59f50d1114f6b0008a1ba32a3dc09`. Each face item stores its type-2 u32 index-reference list with the grammar in section 13. The ordered body selection references surface-body wrappers of type `474d8790d011f8d10008cabc0663dc09`. Property references, face-collection member references, and body-selection member references select records in the feature's PmDc segment.

The feature deletes the faces that slot 0 lists. Each member of the collection is a distinct face item, and each non-null member of the body selection is a distinct surface-body wrapper. The decoder states a face deletion with these faces and no heal mode. It retains the Booleans of slots 1 and 2 as native options and reports `feature.delete-face-heal-unread` (DE-28). A feature whose slots differ from the table stays native.

### 13.8 Tagging selections

Feature-label class `e899dbdfd31165afc0000185e89c6b4f` identifies Tagging. In segment major versions 16, 19, 23, and 31, its owner uses the generic feature grammar of section 13. The property vector uses the type-2 reference-list grammar of section 12 and has one slot:

| Slot | Property |
| --- | --- |
| 0 | Non-null qualified reference to an object collection of type `ae70680ed14a1e86d76248b03c2a96e1` |

The collection contains a type-2 reference list. Each member is a non-null qualified reference to a surface-body wrapper of type `474d8790d011f8d10008cabc0663dc09` in the same PmDc segment. Each wrapper has a non-null unqualified body reference, with the external-reference grammar of section 13.4. The Tagging label has an empty participant list.

A PmDc segment that holds one derived stored-body feature (section 13.4) and one Tagging feature has the Tagging feature next after the derived feature in the feature order, with no other feature between them. The slot-0 collection of that Tagging feature has one member, and that member is the result-body wrapper (slot 1) of the derived feature. The wrapper has a kernel-entity link, as section 13.4 states. The Tagging feature has no result-body wrapper of its own, so it creates no body identity.

When the history step of that Tagging feature is `no-part-solid-touched` (section 13.10), the operation graph is closed for the record. The reader keeps the record native. `feature.derived-tagging-native` states the topology-naming effect of the selection.

### 13.9 Stored-body composites

Feature-label class `0843c7c2244c2dee62b95ab01118d108` identifies a stored-body composite. In segment major versions 19, 23, and 25, its owner uses the generic feature grammar of section 13. Its type-2 property vector has three non-null qualified references:

| Slot | Record type | Role |
| ---: | --- | --- |
| 0 | `1f4102caa041e9f2ffd878825538b1fe` | Stored source-body set |
| 1 | `1f4102caa041e9f2ffd878825538b1fe` | Result-body set |
| 2 | `284d8790d011f8d10008cabc0663dc09` | Boolean control |

The label participant list is empty. The Boolean has an empty name, `name_value = 0`, and a value of false or true.

A body-set record of type `1f4102caa041e9f2ffd878825538b1fe` uses the versioned content header and stamps of section 12. Its zero-value form then contains this body-set prefix:

```text
value u32 = 0
```

A type-2 reference list follows the prefix and ends the record. The source-body set contains qualified references to kernel-entity links in the same PmDc segment. Each link has state 3 and selects a stored kernel carrier of type `5c5945f6d5113313100060a6bba647b5` in that segment. The result-body set contains unqualified external references with the metadata address spaces of section 13.4. A zero-extension entry selects the kernel-entity link by segment identity and header identifier. That link has state 3. A result link joins one current body when its qualified body reference selects the active PmBRep carrier and its entity identifier equals that body's carrier-scoped ASM body key.

Within one composite, each body set has distinct kernel-link `selection_source` values. The source and result sets have the same ordered `selection_source` sequence. Equal values pair one stored source selection with its result selection. The result set gives the stored result bodies of the feature, in member order.

### 13.10 Feature history states

The active carrier stores its construction history as the `delta_state` chain of [asm.md §3.2](asm.md#32-delta_state-records). Both `ASM BinaryFile` and `ACIS BinaryFile` active carriers use this chain framing and naming-tag join, with the stored history preamble selecting the section and end record names (section 13). The chain framing uses the reference width of the carrier header. Each state has a record table. The head state has the active record table. The entity-version map of each older state follows from the changes of the newer states. The oldest state holds record 0 alone. A chain has states only when it frames, its archived records agree with its states, and its entity-version walk visits every state and ends at the map that selects record 0 for slot 0. States are numbered from the oldest state, starting at 0, and a state has the identifier of its `delta_state` header. A chain without a `delta_state` record has no states.

A record is live in a state when the entity-version map of the state selects its revision. A live `body` record has the body key at payload position 1. A live record is a naming tag when it has one of these forms, each with five common attribute fields before the form:

| Carrier | Record class | Payload after the common fields |
| --- | --- | --- |
| Schema 38, 40, 41, 42, or 43 | A class chain that starts with `NMx_` and ends in `NMx_Brep_tag-NamingMatching-attrib` | `schema`, `count`, then `count` pairs `(source_index, name_value)` |
| Schema 41 or 44 | `ATTRIB_CUSTOM-attrib` with a string `INV_NMX_GEN_TAG`, `INV_NMX_BASE_TAG`, `INV_NMX_IMPORT_TAG`, `INV_NMX_SWEEPGENERATED_TAG`, `INV_NMX_FLANGE_TAG`, `INV_NMX_BEND_TAG`, `INV_NMX_BLEND_TAG`, or `INV_NMX_FEATURE_TAG` | 1, 44, `count`, then `count` pairs `(source_index, name_value)` |

`count` is positive and every `source_index` is non-negative. A record with other values, a short pair vector, or a non-integer pair member is not a naming tag. A naming tag lists the source index of each of its pairs. The first record of a history snapshot can carry the history-section name chain before its own ([asm.md](asm.md)); its embedded name chain selects the form.

A feature record has the `source_index` of its content header. The state after the feature, `state_after`, is the oldest state in which a live naming tag lists that source index. The state before the feature, `state_before`, is the next older state. The oldest state has no state before it. A feature whose source index no naming tag lists has no state after it. A naming tag can list several source indices, one pair per maker of the generated name; the state after the feature is the oldest state that lists its source index whether the tag lists the index alone or with other makers.

A matching attribute of a direct edge selector (section 13) is live in `state_before` of the feature that its pair selects. The edge record that the attribute names is live in that state, and the revision that the state selects for that record is the edge revision that the attribute selects. `state_after` gives the revision of each such edge after the feature's step, which decides whether the feature worked on the edge.

A body key of a surface-body wrapper is the entity identifier of the kernel-entity link that the wrapper selects through the current-model join of section 13.4. A wrapper without that join has no body key.

A Split with a solid target is bound only when its target body key leaves between the two states. The target wrapper is the slot-7 surface-body wrapper of the Split (section 13.3). The key is the key of a body record live in `state_before` and of no body record live in `state_after`. A Base feature or a derived stored-body feature (`derived_part`, class `eecb298e…`; section 13.4) is bound only when the body key of its result wrapper, the slot-1 wrapper of the feature (section 13.4), is the key of a body record live in `state_after` and of none in `state_before`. The two checks refuse a feature whose key does not resolve, whose state before is absent, or whose key does not change as stated. The disappearance or appearance of a body key without a naming tag that lists the source index does not bind a feature. Features of other kinds are bound by the naming tag alone.

A bound feature that projects to a neutral feature has a history body when it selects a body by one of the rules below and the state that holds that body materializes to a closed solid or a closed sheet. A Split or Base feature selects the body of its checked body key. The state is `state_before` for a Split and `state_after` for a Base. The record table of a state has, for each slot of the entity-version map of the state, the record of the revision that the map selects. The record index is the slot, and each non-negative reference names the slot of the revision it referred to. The table exists when every reference names a slot of the map. A named `{ref N}` scope or a compact `0x0F` LONG `N` `0x10` scope in a record of the state indexes definition `N` of the subtype table of the carrier stream: the subtype definitions of the active records, followed by the subtype definitions of the archived revisions, in byte order. The body of the feature is the `body` record with the checked body key, and the records it reaches through references. The body is closed when it is a solid body or a sheet body with at least one face and each edge that has a carrier obeys one of these rules. The edge joins exactly two coedges. The edge joins one coedge that is its own radial partner, and the edge is collapsed to a point. The edge joins one coedge, and the body is a sheet: the edge is a border of the sheet. The edge joins more than two coedges, the body is a solid, and the number of forward coedges is equal to the number of reversed coedges: the solid touches itself along the edge. An edge collapses to a point when its start and end vertices are the same vertex and its carrier curve is null or a degenerate curve. That edge is a point loop at a cone apex or a sphere pole. A self-linked coedge on a full-circle edge has a circle or ellipse carrier, so the edge is not collapsed to a point and the coedge does not close a solid body. The loops, the radial rings, the shells, and the edge ends of a closed body also obey the rules of CADIR for a closed topology. If raw admission rejects a candidate body only on vertex-tolerance gaps that CADIR's vertex-tolerance widening pass closes, the reader admits the body because the document-level widening pass applies the same rule to resolved evaluation states. A carrier that a procedural construction produces has a solved form when it has a solved cache. A carrier without a solved form gives no history body. The history body of a Split is consumed by the Split feature. The history body of a Base is produced by the Base feature. A bound derived feature has no history body. A bound feature whose record names result surface-body wrappers states one result key when every wrapper joins through the current-model join of section 13.4 to one distinct body key and `state_after` holds that key. The reader records the key as the `result_key` of the feature history state. A bound feature whose result collection names one surface-body wrapper also records the kernel-entity link key of that wrapper as its `body_key`, whether or not `state_after` holds it. A live body key selects that body in `state_after`, including when the state holds other bodies. When the stored body key is absent from the state and exactly one body is live, the reader assumes that sole body as the result and charges `feature.result-body-assumed`; the loss message then says that the stored result key is absent from the state. An absent body key in a state with zero bodies or two or more bodies selects no body. A feature that states a `result_key` has a history body, that body in `state_after`, when the key selects it by one of these rules. The reader reads that history body as the result of the feature without a loss, because the record names the body as the result. The current body whose only ASM body key equals that `result_key` is the same result, so a result wrapper that joins it does not charge `feature.output-not-stated`. A feature that states a `result_key` without a single-wrapper body key has no history body when `state_after` also holds other body keys. A bound feature whose record states no live key and whose `state_after` holds exactly one body has a history body: that body, in `state_after`. The reader reads it as the result of the feature. When the history step of the feature changes a part solid (the class `changes-solid`), the body is the solid that the step changed, and the reader charges no loss. When `state_before` does not hold the body, the step made the body, and the reader charges no loss. For any other step the reader charges `feature.result-body-assumed`, because no record names the body as the result. A state with no body or with more than one body gives such a feature no history body. A feature that records no `result_key` states its result when the part has one part solid and the current body's only ASM body key equals that part solid's key. The part solids are the bodies whose kernel-entity link states kind 0 for the active carrier (section 5.1). The reader does not charge `feature.output-not-stated` for that body. The rule adds no history body and does not charge `feature.result-body-assumed`. The bound Split and Base features of a part that have a body key and the state that holds the body are numbered from zero in record order, They are followed, in record order, by each other bound feature whose stored body key selects a live body in `state_after` or whose `state_after` holds exactly one body. The history body of feature `n` is `inventor:history-body:nest#h<n>`, with `n` in four decimal digits. The reader gives up a history body by that id when the carrier header or the state does not read, a carrier has no solved form, the body is not closed, the feature does not project, or the body passes the cap of history bodies of the part. The reader does not give up the body of a Base feature that passes a resource cap when the active record table holds the same body: the one active `body` record with the checked body key and every record that it leads to, through references other than the attribute reference, have in `state_after` the content that they have in the active record table. The current body is then the result that the Base feature names, and no history body is missing. A decoded state without a body record that has a checked Split or Base body key gives no history body. A history body that the operation of its feature does not name, or whose state identifier no record holds, is a loss.

The reader classifies the effect of a bound feature's step on the part solids from the records the step touched, and states the class on a feature that stays native as the native option `inventor:step_effect`. The part solids are the bodies whose kernel-entity link states kind 0 for the active carrier (section 5.1). The step is the transition from `state_before` to `state_after`; its changes are the bulletin-board entries of the `state_after` state, read forward. A record of a part solid is a record the `body` record of a part solid leads to through references other than the first field, in the state that holds it. The reader asks the classes in this order and states the first that applies:

| Class | Rule |
| --- | --- |
| `attributes-only` | Every record the step inserted or deleted is an attribute record, whose last name component is `attrib`. Every record the step updated is an attribute record in both revisions, or equals its earlier revision in name and in all payload fields but the first, the attribute reference. |
| `makes-or-removes-part-solid` | The step inserted or deleted a `body` record whose key is a part-solid key. |
| `no-part-solid-touched` | No record the step made or changed lies in the records a part solid reaches after the step, and no record the step deleted lies in the records a part solid reached before it. |
| `changes-solid` | Any other step. The reader runs no outline test, so a step that only divides faces is not separated from a step that changes the shape (DE-58). |

A feature that stays native whose step the reader does not classify carries no `inventor:step_effect` option. It reports no loss, except `feature.input-state-bounded` when the classification passes its work cap. The reader does not classify the step when the part's history chain is not read, the feature has no history state row or its row is not bound, no kernel-entity link states a part-solid key, its state after is the oldest state, the record archive does not read, a state holds no part-solid body record, or the classification passes its work cap. Features that project to a neutral operation are not stated.

When the carrier has a `delta_state` record and the chain has no states, or the state scan passes its work limit, the reader gives up the chain as a `history-chain` part. The part starts at the first `delta_state` record and ends at the end of the kernel bytes. The features then have no history states. When the reader retains the whole carrier, the part keeps only its length and digest.

The readers of the input edges of a fillet, a chamfer, a Face Draft, a sheet-metal plate, or a contour flange each have a work limit for the states that they visit. A reader starts at the newest state. When it reaches its limit, it reports `feature.input-state-bounded` with the count of features whose state it did not read. A fillet, a chamfer, or a Face Draft without a read input state keeps the record-wide join.

### 13.11 Part annotations

A part-model annotation is a PmDc feature label whose owner reference selects an annotation owner. The owner type gives the dimension kind:

| Owner type | Dimension | Value-record measure |
| --- | --- | --- |
| `e1c36665d24968ac24cea9b3cc6055cd` | linear (location) | 0 |
| `4f02d69e384425082ea733b6a1070a20` | angular | 0 |
| `751ade16744fe94fc498a8a8e89f29dd` | diameter | 1 |
| `3ceb8cbe02446907d3b548a3bfc87b32` | radius | 2 |
| `0c0074958f4a8f367f67fe821329cdbd` | hole-note diameter | 1 |

The decoder reads these annotation records in segment major versions 25 and 28. An annotation header is the state content header of section 12 followed by `state:i32 = −1`. The diameter owner has the grammar of section 13: its five references are the layout, the value record, one intent, and two styles. The other dimension owners have the same fields up to the references, and a variable reference list:

```text
annotation header
first_reference u32
work_plane reference       42df52ced011d0d20008ccbc0663dc09
value u32
empty type-2 list          version 28
layout reference
value_record reference     1f02e78b324548a6bd6d4c90711db6d0
intents reference[]        b431796169449384e3ad409bdebf7e05
styles reference[]         ae38b999d211c35b6000b3856c2387b0
```

The intents and styles fill the rest of the payload, and every intent precedes every style. A hole-note owner stores two further references, a hole definition and a hole feature, before the layout reference. Its value-record reference selects a hole value record of type `1c0ecfdd56421a02b314569215e830b1`, and a retained tail follows its styles.

A value record has the content header of section 12, with stamps. Its body contains:

```text
prefix u32[3]
measure u32
tolerance_form u32
controls u32[6]
display u32
display_controls u32[2]
upper f64
lower f64
tolerance_controls u32[2]
hole_fit counted UTF-16LE
shaft_fit counted UTF-16LE
value block bytes[76]
nominal_parameter reference   264d8790d011f8d10008cabc0663dc09
reference_parameter reference 264d8790d011f8d10008cabc0663dc09
```

A retained tail follows. `measure` equals the measure of the owner type. The nominal value is the model value of the nominal parameter. `upper` and `lower` use the internal units of section 11: centimetres for lengths and radians for angles. `tolerance_form` selects the tolerance:

| Code | Tolerance |
| --- | --- |
| 0 | none |
| 2 | ISO 286 class: the one nonempty fit text, with deviations `lower` and `upper` |
| 3 | limits: nominal + `lower` and nominal + `upper` |
| 4 | single limit: the nominal is the maximum |
| 6 | equal bilateral: ±`abs(upper)` |
| 7 | deviations `lower` and `upper` |

An uppercase fit text is a hole class and a lowercase fit text is a shaft class; its letters are the fundamental deviation and its digits the grade. `display` 1 marks a basic (theoretical) dimension and 2 a reference (auxiliary) dimension. A limits tolerance whose lower limit exceeds its upper limit transfers without its tolerance, and its two values stay native. Two equal deviations state no tolerance and stay native, as these do under `inventor:lower_deviation` and `inventor:upper_deviation`; so do the deviations of an ISO 286 class whose `lower` exceeds its `upper`. A basic dimension whose tolerance does not transfer is not stated as basic, and keeps its `display`. One whose tolerance transfers is marked theoretically exact beside it.

A hole value record has the value-record grammar with `tolerance_form` 0. Its four hole parameters are consecutive parameter references after the reference parameter. In the structured plain hole note prefix, the bytes between the reference parameter and the four hole parameters contain `u32[6]`, a qualified reference, a counted UTF-16LE text, `u32[2]`, a zero byte, a type-2 reference list, `u32`, five finite `f32` values, version 28 only a `u32` and a type-2 reference list, `hole_kind:u32`, `u32[3]`, and a zero byte. `hole_kind` 1 is a countersink hole and 2 is a counterbore hole. When this prefix ends directly at four qualified parameter references followed by the plain hole flags below, the reader takes those four hole parameters without assumption; otherwise open item DE-15 gives the fallback reading rule. A plain hole note continues with:

```text
hole flags word_a u32 = 1
hole flags word_b u32 = 0
hole flags word_c u32 = 0x01000000
hole flags word_d u32 = 0
text counted UTF-16LE
hole_tolerance_forms u32[4]
deviations (upper f64, lower f64)[4]
```

The four tolerance forms and the four deviation pairs belong, in order, to the hole diameter, the recess diameter, the hole or thread depth, and the recess depth or angle. A form 0 is the untoleranced form, 3 is equal bilateral ±`abs(upper)`, and 4 is the deviations `lower` and `upper`, in internal centimetres. The four hole parameters are, in order, the hole depth, the recess diameter, the recess depth or countersink angle, and the thread depth.

A text with the field `<HDIA>` displays the hole diameter, whose nominal value is the nominal parameter of the record. Without that field, a text with `<CBDIA>` in a note of hole kind 2 displays the counterbore diameter, and a text with `<CSDIA>` in a note of hole kind 1 displays the countersink diameter. The nominal value is then the recess-diameter parameter and the tolerance is the second form and deviation pair. The hole diameter and the counterbore depth or the countersink angle stand beside the dimension as native options. A recess field that disagrees with the hole kind, or a recess note without the structured prefix, is outside the grammar.

In a thread hole note, two counted UTF-16LE texts precede the first run of four hole parameters, and the thread fields follow it:

```text
size counted UTF-16LE
designation counted UTF-16LE
hole parameters reference[4]   264d8790d011f8d10008cabc0663dc09
bytes[3]
tap_drill counted UTF-16LE
class counted UTF-16LE
byte u8
value u32
text counted UTF-16LE
hole_tolerance_forms u32[4]
deviations (upper f64, lower f64)[4]
```

Its text shows `<THDCD>`. The forms, the deviations, and the hole parameters are those of a plain hole note, and the nominal parameter of the record is the diameter of the hole. When the designation is an ISO metric designation `M<d>x<p>`, the dimension is a diameter of `d` millimetres. The basic minor diameter of that thread is `d - (5 * sqrt(3) / 8) * p`. The reading is exact when the hole diameter equals that minor diameter to the thousandth of a millimetre that thread tables state, the first tolerance form is 0, and the first deviation pair is 0. Otherwise open item DE-15 applies. The designation, class, tap-drill text, hole diameter, hole depth, and thread depth stand beside the dimension as native options.

A leader annotation has owner type `a7d4b06f6d472bf657d38bab5ce59050`. Its feature label selects that owner. The leader owner starts with the annotation header, an optional qualified reference to an attached annotation owner (null for a standalone leader), a work-plane reference (`42df52ced011d0d20008ccbc0663dc09`), `value:u32`, an optional intent reference (`b431796169449384e3ad409bdebf7e05`), and a reference to a leader box of type `35db1273d4118cf81000cdab7dd247b5`, followed by a retained layout tail. The leader box stores the content header, 95 retained layout and style bytes, a qualified reference to a text record of type `013cbb1fd2114d68a0009e9a3c3aa076`, and one trailing `u32`. The text record stores the content header, 73 text-style bytes, and a counted UTF-16LE text string. The decoder projects a leader whose text is non-blank as a leader presentation (`form: leader` with an empty path, LF-normalized text, and no placement), linking `semantics` to the attached annotation when that owner was emitted, and resolving targets from its intent relation or owning tolerance feature when present. Any leader outside this grammar or with blank text stays native with `pmi.leader-native`.

A feature control frame owner of type `37e2b7caf54eea9d7f984ba83f1c1ab1` and a datum identifier owner of type `47596f34434bd3ef768f599a02d0efab` start with the annotation header, `first_reference:u32`, a work-plane reference, `value:u32`, and an intent reference, which can be null. A frame owner continues to the end of the record with:

```text
layout reference
callouts type-2 list
placement bytes            76 bytes in version 25, 80 bytes in version 28
rows type-2 list           unqualified references to frame rows
```

The row list holds one or more distinct frame rows, from top to bottom. Each entry of the list selects its frame row of type `261b9fa9bc4dafc38f0570970a8313ce`. Each row is one geometric tolerance with its own datums, and all rows share the targets of the owner. The row has 82 bytes in version 25 and 102 bytes in version 28:

```text
frame header_value u32
frame header_id u16
characteristic u32
magnitude u32              parameter reference
zone_modifiers u32[3]
second_value u32           parameter reference
third_value u32            parameter reference
datums u32[3]              datum-feature references, null when absent
datum_modifiers u32[3]
common_datums u32[3]       second datum-feature references, null when absent
common_datum_modifiers u32[3]
frame identifier u8[16]    version 28
frame_reference u32        version 28, null or a datum reference frame
```

The magnitude is the model value of its parameter, in internal centimetres. `characteristic` selects the tolerance: 1 straightness, 2 flatness, 3 circularity, 5 surface profile, 6 angularity, 7 perpendicularity, 8 parallelism, 9 position, 10 concentricity, 11 circular runout, 12 symmetry, and 13 total runout.

The three `zone_modifiers` words encode:

- word 0 (zone form): `0` none, `23` cylindrical or circular (`⌀`), `42` spherical (`S⌀`);
- word 1 (material condition): `0` none, `15` least material requirement (`Ⓛ`), `16` maximum material requirement (`Ⓜ`);
- word 2 (extra modifiers): `0` none, `32` all over, `4` statistical tolerance (`<ST>`), `8` projected tolerance zone (`Ⓟ`, whose positive length is the model value of `second_value` in internal centimetres).

When word 2 is `0`, `4`, or `32`, `second_value` must have model value 0; `third_value` must have model value 0 in every supported row. An all-over row applies to the whole part, so its targets are the active bodies. It is a surface profile whose owner has no intent and stands in no tolerance feature. An all-over row outside that form, and a row with any other word value, stays native with `pmi.frame-native`.

In version 25, `datums` holds the datum-feature references of the primary, secondary, and tertiary compartments in order, and `datum_modifiers` stores their material-condition codes: `0` none, `15` least material requirement (`Ⓛ`), and `16` maximum material requirement (`Ⓜ`). `common_datums` and `common_datum_modifiers` store the second datum of each compartment in the same way. A compartment with two datums is a common datum (`A-B`): both references have the precedence of the compartment, each with its own material condition. Rows with non-contiguous compartments, a second datum without a first, or a nonzero material condition on an absent datum stay native with `pmi.frame-native`.

In version 28, a row with a non-null `frame_reference` names a datum reference frame of type `1184705be740b0fa1b2fceb7098af87d`. That record stores the annotation header, `index:u32`, a counted UTF-16LE identifier, and three qualified references to datum-frame entries of type `7ed84d535d451a94bf0807a41d7d9666`, followed by a retained tail. Each entry is 22 bytes: `header_value:u32`, `header_id:u16`, an optional qualified reference to a datum definition (`7a8f42a5df4cacbda0fbb5922a57cec5`), `prefix:u32 = 0`, `material_condition:u32`, and `suffix:u32 = 0`. A null entry has `material_condition = 0`; a non-null entry precedes any null slot and has `material_condition` `1` (none / RFS) or `2` (maximum material requirement, `Ⓜ`). A datum definition stores the annotation header, an optional qualified owner reference, one qualified reference to its datum feature (`7b023e033049cd9ef91b87a259829c67`), and two zero `u32` words. When the datum reference frame and every referenced datum feature resolve, the decoder emits the ordered datum system with each slot's modifier. Otherwise—when the datum reference frame is unparseable, carries an unknown modifier or nonzero reserved word, or names a datum feature that did not transfer—the tolerance transfers without a datum system, states `unstated: members`, and reports `pmi.datum-system-unresolved`.

A datum feature of type `7b023e033049cd9ef91b87a259829c67` has the content header of section 12 with stamps. Its body contains:

```text
owners type-2 list         one datum identifier owner
members type-2 list        version 25
style reference
definition reference
label counted UTF-16LE
members type-2 list        version 28
```

The record ends after the last field.

In PmDc segment major versions 25 and 28, a tolerance feature of type `cf2b17de9c46a894e06459a70546aa94` has a state content header with flags `0x200`. Its `next` reference is a qualified reference to a feature label, and its context is a qualified reference to a parameter table. Its body contains:

```text
tolerance state i32 = -1
members type-2 list        member tolerance features and attachment records
values u32[2]
identifier counted UTF-16LE
face_collection reference  null or f1b2bc24d01121dd0008d0bc0663dc09
definition reference       null or 7a8f42a5…
controls u32[2]
```

A member is a tolerance feature or an attachment record of type `1f96e5bede4c9ce1cfa35a9bdfda0947`. A member tolerance feature lists zero attachment records. A tolerance feature that no tolerance feature lists as a member lists one or more attachment records. A participant that the labels of two tolerance features list is an unresolved owner. A frame or datum owner without a resolved intent takes the faces of the tolerance feature whose label lists the owner as a participant. Those faces are the faces of the face items of its face collection, together with those of its member tolerance features. A face item lists face naming selectors by `source_index` (section 13). An item gives the face that each of its listed selectors selects. An item with a malformed listed selector is an unresolved item.

A relation joins an intent to selection items. A relation has the annotation header, `link:u32 = 0`, the intent reference, and further references. The relation types are `3c31133b474a986bd1ea9ba730c7e57c`, `c4f81a38294bd8ee18e90eb91df9b376`, and `8e92d96f62489db9a2b24da66e312298`. Its further references to records of type `6a71439ed211a50f600084b7b035c3b0` or to work axes (`896cf08ed1113c0460007cb801f31bb0`, section 13) are its selection items, in order. A geometry link of type `9711327c5a4b08dd9a4421b65200c25e` has the annotation header and three references: stored geometry (`a4260cf13b48840aa3af85aaadaff65d`), a work plane, and a selection item. It ends the record. It joins the selection item to the stored geometry that a face selector names.

The face selector `6805ba23324611faf6725ebb87bdfd05` has the grammar of the face naming selector of section 13, with `state` 1 or 2. Its face-item reference names stored geometry, and its context reference names a naming table. Its `entities` list holds the keys of the edges and vertices that bounded the face when it was selected. The edge selector `022da96cd2117c10600084b7b035c3b0` contains:

```text
state header
state i32 = -1
enabled u8 = 1
form u8 = 5
body reference             474d8790d011f8d10008cabc0663dc09
topology u32
qualifier u32 = 0
naming_form u32            equal to topology
generators type-8 array
secondary type-8 array
separator u8 = 0
item reference             6a71439e… or a work axis
context reference          naming table
key u32
flag u8                    0 or 1
```

The `topology` and `naming_form` words of this edge selector each equal the `source_index` of the record that the body reference selects.

The axis selector `b901e98eee4cfae96fef1484ba2c2857` has the grammar of the edge selector without the last flag, and its item is a work axis. Its key names the face that gave the axis. It selects that face when the face lies on a cylinder about the origin and span of the work axis.

A naming table of type `4220e9ccd111c5710008a7ba32a3dc09` contains:

```text
table header_value u32
table header_id u16
next u32
last_identifier u32
count u32
entries (identifier u32, record reference)[count]
```

The identifiers are distinct. A selector key is a table identifier, and its entry selects a name record. A generated name record has the prefix of section 4 with `word_a = 5` and at least one pair. An edge name record has the same prefix with `word_a = 1`. The record type of a generated name gives the attribute families that the name matches and the tail values that the attribute repeats:

| Name record type | Attribute families | Record tail | Attribute tail |
| --- | --- | --- | --- |
| `a5c245062846bbe61da9eda12072ce35`, `205fa956d111af49000887ba32a3dc09` | `NMx_Generated_Brep_tag`, `NMx_Sweep_Generated_Brep_tag`, `INV_NMX_GEN_TAG`, `INV_NMX_SWEEPGENERATED_TAG` | u32 0, `second:u32`, `associative_id:u32`, `role:u32` | `associative_id`, `second`, `role` |
| `7a260eaed211715d60007eb71269f1b0` | `NMx_Hole_Brep_tag`, `INV_NMX_HOLE_TAG` | u32 0, `first:u32`, `role:u16` | `first`, `role` |
| `98415d8ec341c7a5adc5f990460579a4` | `NMx_blend_tag`, `INV_NMX_BLEND_TAG` | u32 0, `first:u8`, `second:u8`, 3 bytes, `third:u32` | `first`, `second`, `third` |
| `341b896fc649bafd4aaecf8eec120897` | `NMx_flange_tag` | u32 0, `parts:u8[3]`, `id:u32`, `fifth:u32`, `sixth:u32`, `word:u32` | `parts`, `id`, `sixth`, `fifth`, `word` |
| `b818701657497c265ef127a0f977a471` | `NMx_BPatch_Tag`, `INV_NMX_BPATCH_TAG` | 21 zero bytes | six zero values |
| `9c667d35d111b049000887ba32a3dc09` | `NMx_Loft_Surface_Brep_tag`, `INV_NMX_ORDERED_GEN_TAG` | u32 0, type-2 list of sections (`first`, `second`, three further u32) | section count, then `second`, `first`, and the three further values of each section |

The attribute tail follows the pair vector of the generated-name attribute of section 13. A face selector with `state` 1 or 2 selects the face of the active body that carries an attribute of a listed family with the same pairs and tail. Several faces carry one when a later feature split the named face. The `entities` list of the selector then gives the face: each of its keys that selects an edge name record names the edges between the faces of its two face names. The selected face is the only candidate that every such nonempty edge set bounds. A selector whose list names no edge of the active body, or that leaves several candidates or none, selects no face. The annotation join reads face selectors with `state` 1 or 2.

An edge name record of type `a6e032bfd111464a000888ba32a3dc09` has the prefix of section 4 with `word_a = 1`, two `(context, key)` pairs, a u8 flag, a type-2 list of maker pairs, a count `m` with `m` near entries of `(context, key, role:u8)`, a count `n`, and `n` `(context, key)` pairs. The decoder reads the form with `n = 2`. The two keys are face names of the faces the edge ran between, and the edge selector selects the one edge of the active body that bounds a face of the first name and another face of the second name. A record with another `n` selects no edge.

An edge sketch name record of type `1c28b49b02482ca8278b5098fed72ea8` or `180d36f4d111424a000888ba32a3dc09` has the same prefix with `word_a = 1`, two `(context, key)` pairs, a u8 flag, a type-2 list of maker pairs, a count `m` with `m` near entries of `(context, key, role:u8)`, a second type-2 pair list, a `(context, word)` pair, a zero word, the sketch entity `entity:u32`, and the kind `kind:u32`. The record of type `1c28b49b…` retains further bytes after the kind; the record of type `180d36f4…` ends at the kind. The record names an edge by the sketch entity that made it: the maker pairs with the tail `entity`, 0, `kind` form a generated name of the families `NMx_Generated_Brep_tag` and `INV_NMX_GEN_TAG`, and the kind is the role of that name. An edge selector whose key selects this record selects the one edge of the active body that carries a generated-name attribute with those pairs and that tail. The kind values are the edge roles of section 13, and kind 4106 names the far-cap edge of a symmetric extrusion.

A name record of type `e096dc0bd111b149000887ba32a3dc09` has the prefix of section 4 with `word_a = 5`, a type-2 list of maker pairs, a count `s`, `s` pairs of u32 values, and a `key:u32` that selects an edge name record. No selector reads this record; the decoder retains it.

Each selection item of an intent gives one target. An item gives the target that all of its selectors select, when they agree. An unresolved item has a selector without a selected entity, a malformed selector, or two selectors that select different entities.

The reader gives up an annotation owner, value record, frame row, datum feature, datum owner, relation, geometry link, face selector, edge selector, axis selector, naming table, or tolerance feature outside its grammar as an `rse-record` part. The reader also gives up a tolerance feature whose attachment records disagree with its membership: a member tolerance feature lists zero attachment records, and any other tolerance feature lists one or more. A relation, geometry link, face selector, edge selector, axis selector, naming table, or tolerance feature record that it gives up removes targets of the annotation and keeps the annotation. An annotation is dropped with the record that it needs: the owner record, when the owner is outside its grammar, its value reference selects no value record, or its row list holds no distinct frame rows; the value record, when the value is outside its grammar or measures another owner kind; the nominal parameter record, when the reader gives up that parameter record; the magnitude or secondary-value parameter record of a frame row, when the reader gives up that parameter record, with the datum system of the frame; the datum feature record, when its label is empty and no other datum feature of the same owner gives the datum; and the frame row record, when the row is outside its grammar. A datum feature whose owner reference selects no datum owner is given up with no annotation.

### 13.12 Stitch Surface

Feature-label class `608ba39ed6117473279943ad7fbe0b63` identifies a Stitch Surface. Its feature record has six property slots and property-list metadata `[6, 0]`:

| Slot | Property |
| --- | --- |
| 0 | Object collection of the operand surface-body wrappers |
| 1 | Null |
| 2 | Surface-body wrapper of the result |
| 3 | Boolean property |
| 4 | Parameter record with a positive model value |
| 5 | Boolean property |

The operand collection is nonempty, and its members are distinct surface-body wrappers. The outline value of the record is 4 or 2.

Exactly one body key is live in `state_after` and in no body record live in `state_before` (section 13.10), and no body key is live in `state_before` and in no body record live in `state_after`.

### 13.13 Solid Bend Part

Feature-label class `07bf96d3344d4745cb00a48531198cd7` identifies the solid Bend Part feature. In segment major version 14 and later, its type-2 property vector has ten slots:

| Slot | Operand | Record type |
| ---: | --- | --- |
| 0 | Bend-line boundary patch | `91739422d11107cf000835bd0663dc09` |
| 1 | Radius length parameter | `264d8790d011f8d10008cabc0663dc09` |
| 2 | Angle parameter; null in arc-length mode | `264d8790d011f8d10008cabc0663dc09` |
| 3 | Arc-length parameter; null in angle mode | `264d8790d011f8d10008cabc0663dc09` |
| 4, 6, 7 | Boolean controls | `284d8790d011f8d10008cabc0663dc09` |
| 5 | Side: false positive, true negative | `284d8790d011f8d10008cabc0663dc09` |
| 8 | Ordered body selection | `83aadad54f4375dacd1003b260a8a422` |
| 9 | Feature dimensions | `71f23ed8d2115094a00049803603c8c9` |

The size-mode selector is the null pattern of slots 2 and 3: angle mode has only slot 2; arc-length mode has only slot 3. Slots 4 and 6 store false, and slot 7 stores true. Their control semantics are open in DR-1244.

Length parameters store centimetres; angle parameters store radians. The boundary patch uses the profile-selection grammar of section 13. The body selection uses the ordered wrapper references of section 13.

These roles do not hold for segment major versions 10 and 13, where slot 3 is null and slot 8 selects a body-reference record. A vector with another marker, another slot count, or an earlier segment major version keeps no slot role; the decoder retains the feature natively without option records.

### 13.14 Boundary Patch

Feature-label class `8fbf948a9a407bc5f53dceaeadac7b53` identifies a Boundary Patch. The feature makes a new sheet body. Its feature record has six property slots.

In the sketch-profile form, two slots are set and the other slots are null:

| Slot | Property |
| ---: | --- |
| 0 | Boundary patch `91739422d11107cf000835bd0663dc09` with the profile selections |
| 4 | Surface-body wrapper of the result |

The feature label's sole participant identifies the owning planar sketch. The profile selections resolve as for an extrusion. The sheet fills the selected region in the sketch plane. Where the boundary patch is the sole new-body claimant of its result body in the current state, that body is named as generated by the boundary patch.

In the single-sketch edge-loop form, slots 1, 3, and 4 are set and slots 0, 2, and 5 are null:

| Slot | Property |
| ---: | --- |
| 1 | Loop-set record `968d2b8b0e4e9010a6bbde8faddd9097` |
| 3 | Parameter record with zero nominal and model values |
| 4 | Surface-body wrapper of the result |

The loop-set record carries a versioned content header and a type-2 reference list of one `9a2745f1d647c2f80d3a4190ff831c3f` condition-group record, which carries a versioned content header, a type-2 reference list of one `35520ed3464749451d450688bcb404fb` loop record, and a trailing reference. The loop record carries a versioned content header, two zero `u32` words, and a type-2 reference list of at least two `bf584c32f944000f52aa82aeed0b154c` edge-holder records, each carrying a versioned content header and one profile-selection reference. In the same segment, each profile-selection reference must be claimed uniquely by a `d7b74e42d11144b500082fbd0663dc09` selector-holder record (a state content header followed by one `i32` stamp at least `-1`, a type-2 reference list of one `697827a3d1119096000826bd0663dc09` wrapper, two empty type-2 reference lists, `u32` 1, `u32` 0, a sketch reference, and the selection back-reference). The wrapper stores `header_value:u32`, `header_id:u16`, `next`, `flags:u32`, optional `flags_extension:u32`, a type-2 reference list of one `134d8790d011f8d10008cabc0663dc09` edge selector, `u32` 0, and a context word. The edge selector stores `header_value:u32`, `header_id:u16`, `next`, `flags:u32`, optional `flags_extension:u32`, `u32` 0, `associative_id:u32`, `entity_type:u32` (2 for a sketch curve), `u32` 0, `start_vertex:u32`, `u32` 1, `u32` 0, `end_vertex:u32`, `u32` 1, `u8` 1, and a sketch reference matching both the selector holder and the feature label's sole participant. When the ordered edges form one simple closed cycle and each `associative_id` resolves uniquely to a distinct non-construction curve of that sketch, the feature transfers as a boundary-loop `Patch` operation with no edge conditions.

A record in another form stays native, and the decoder reports `feature.boundary-patch-operands-native` (DR-4852A).

### 13.15 Face Draft

Feature-label class `0009faf4d1110b2e60008eb801f31bb0` identifies a Face Draft. Its feature record has 21 property slots and property-list marker 2:

| Slot | Property |
| ---: | --- |
| 0 | Direction `40df52ced011d0d20008ccbc0663dc09`: the pull direction |
| 1 | Face collection of the drafted faces |
| 2 | Edge collection of the fixed edges, or null |
| 3 | Draft-angle parameter in radians |
| 4 | Body selection `83aadad54f4375dacd1003b260a8a422` with one surface-body wrapper: the drafted body |
| 5 | Feature dimensions |
| 6 | Enumeration `b0e57031c44d11b78752d3b1418a889c` |
| 7, 17 | Boolean false |
| 8, 12, 13, 19 | Null |
| 9 | Enumeration `0c01850b8c40c86bc6333fbe4e0ec5d7` |
| 10 | Face item of the held model face, or null |
| 11 | Work plane `42df52ced011d0d20008ccbc0663dc09`: the fixed plane, or null |
| 14, 18, 20 | Boolean true |
| 15 | Mode enumeration `1790e1b8d311467bc000e39545df724f` |
| 16 | Enumeration `65821c1ac94b1959b29e37b61b7e5407` with value 0 |

The enumerations in slots 6, 9, and 15 agree on the geometry that the draft holds, and only the slot of that geometry is set:

| Slot 6 | Slot 9 | Slot 15 | Held geometry |
| ---: | ---: | ---: | --- |
| 0 | 0 | 0 | The edges in slot 2 |
| 1 | 1 | 2 | The work plane in slot 11 |
| 1 | 2 | 3 | The model face in slot 10 |

The members of the face collection and of the edge collection are distinct and not null. The face collection, and the edge collection when it is set, are not empty.

A drafted planar face turns about its fixed edge, or about its line in the fixed plane. For an outward face normal `n`, a unit pull direction `d`, and a draft angle `a`, the drafted face has `n · d = sin(a)`. A positive angle thus removes material on the side of the held geometry toward the pull direction.

The role of a held model face is open (DR-4852). The decoder states such a draft with its faces, pull direction, and angle. It keeps the mode and the face item as the options `inventor:draft_mode` and `inventor:held_face`.

A record with another value in a listed slot is stated as an unresolved draft operation, and the decoder reports `feature.face-draft-operands-native`. The same loss names a draft whose face or edge selection does not join stored topology.

## 14. Document kind

`Pm*` segment families identify a part document. `Am*` segment families identify an assembly document. A document that contains both families has the distinct `mixed_part_assembly` kind. When neither `Pm*` nor `Am*` segments are present, `Dl*` drawing segments (excluding standalone `AppSegmentType`) identify a `drawing` document (`.idw`, dialect `inventor:idw`), and presentation segments (`Dx*`, `Ipn*`, `Presentation*`) identify a `presentation` document (`.ipn`, dialect `inventor:ipn`). When segment-family evidence does not identify the kind, the decoder checks the CFB root CLSID (`{BBF9FDF1-52DC-11D0-8C04-0800090BE8EC}` drawing, `{76283A80-50DD-11D3-A7E3-00C04F79D7BC}` presentation), then `Design Tracking Properties` property 31 (`Document Subtype`) and property 32 (`Document Type`), and finally companion stream/storage path markers (`DLDoc`/`Drawing` versus `Presentation`/`IPN`).

## 15. Drawing documents

An IDW drawing uses the CFB and RSe envelope of sections 1 through 4. The segment registry identifies these drawing families:

| Registry type | Segment family |
| --- | --- |
| `DlDocDcSegmentType` | Drawing document |
| `DlBRxSegmentType` | Drawing browser |
| `DlDirectorySegmentType` | Drawing directory |
| `AppSegmentType` | Drawing application |
| `DlSheetDcSegmentType` | Sheet definition |
| `DlSheetSmSegmentType` | Sheet cache |
| `DlSheetDlSegmentType` | Sheet display |

A segment's registry type, segment identifier, and registry version govern its record family. A display name does not select a drawing family.

The following drawing record forms use segment major version 19. Other segment versions keep these records untyped.

| Segment | Type identifier | Record |
| --- | --- | --- |
| `DlSheetDcSegmentType` | `cd907cd3d01116fa60000dbd861c3cb0` | Sheet |
| `DlSheetDcSegmentType` | `5942cb22d111c557600037bd861c3cb0` | Drawing view |
| `DlSheetDcSegmentType` | `c1965962d4114e8e600095873fa6fbb0` | Alternate drawing view |
| `DlBRxSegmentType` | `69a56f6bd2112c3d6000b58d3125c3b0` | Modeled-document browser reference |
| `DlSheetSmSegmentType` | `81136d8ad111566b600038bd861c3cb0` | Cached view |

The sheet prefix contains `header:bytes[14]` and `identifier:bytes[16]`. A u32-counted UTF-16LE label follows the prefix. A type-2 property-reference list follows the label. The sheet property-list prefix contains `marker:u16 = 2`, `signature:u16 = 0x3000`, `count:u32 = 6`, and `metadata:u32[2]`. Its six packed references follow. The six property references are qualified local references to type `754d8790d011f8d10008cabc0663dc09`. The first two auxiliary lists contain qualified local references to type `b2206557d11196a460001b8aeb49cdb0`. The view lists contain non-null qualified local references. The sheet controls contain `controls:bytes[24]`. A type-2 view-reference list follows the controls, then the sheet tail. The view-reference list names drawing-view records of type `5942cb22d111c557600037bd861c3cb0` in the same sheet segment. The sheet tail prefix contains `prefix:bytes[14]`. Three type-2 auxiliary reference lists follow. The third list names alternate-drawing-view records of type `c1965962d4114e8e600095873fa6fbb0`. The sheet terminal contains `terminal:bytes[8]` and ends the record.

The view prefix contains `header:bytes[22]` and `values:u32[2]`. The view operand-list prefix contains `marker:u16 = 2`, `signature:u16 = 0x3000`, `count:u32 = 19`, and `metadata:u32[2]`. Its nineteen ordered packed references follow. The operand references are non-null qualified references in the same sheet segment. Their target classes are:

| Slot | Target type identifier |
| --- | --- |
| 0 | `2e187506d2111f5e6000b3856c2387b0` |
| 1 | `9ff49f1dd11101e96000a8ade3bc87b0` |
| 2 | `3edf52ced011d0d20008ccbc0663dc09` |
| 3 | `3edf52ced011d0d20008ccbc0663dc09` |
| 4 | `4debf5fad41120726000bebead9287b0` |
| 5 | `35df52ced011d0d20008ccbc0663dc09` |
| 6 | `474dd06b2047478c9da481bcfae149d5` |
| 7 | `229630f7d111a466600027a5602d6bb0` |
| 8 | `5c42cb22d111c557600037bd861c3cb0` |
| 9 | `284d8790d011f8d10008cabc0663dc09` |
| 10 | `284d8790d011f8d10008cabc0663dc09` |
| 11 | `ebf44026d111e457600037bd861c3cb0` |
| 12 | `264d8790d011f8d10008cabc0663dc09` |
| 13 | `264d8790d011f8d10008cabc0663dc09` |
| 14 | `e9ee786bd11195a460009dade3bc87b0` |
| 15 | `e9ee786bd11195a460009dade3bc87b0` |
| 16 | `2e187506d2111f5e6000b3856c2387b0` |
| 17 | `9ff49f1dd11101e96000a8ade3bc87b0` |
| 18 | `35df52ced011d0d20008ccbc0663dc09` |

The list is followed by `word:u16`, `values:u32[2]`, a u32 extension in the alternate-view form, and u32-counted UTF-16LE text. The opaque tail follows the text. The counted text length is a u32 immediately before its UTF-16LE code units. The view header contains `header_value:u32`, `header_id:u16`, and `remainder:bytes[16]`.

A type-2 list with zero items contains only its marker, signature, and u32 count. A nonempty type-2 list also contains two u32 metadata values and one packed u32 reference per item. A packed local reference uses bits 0 through 30 as a one-based record index. Bit 31 is the qualifier. A zero index selects no record.

The modeled-document browser prefix contains `prefix:bytes[49]`. A u32-counted UTF-16LE path follows. Its suffix is `.ipt` or `.iam` in any letter case. The opaque tail follows the path.

The cached-view prefix contains `prefix:bytes[28]` and `view_reference:u32`. The view reference is non-null and unqualified. It is a one-based index in metadata section 10. In the zero-high-word, zero-key-extension form, the first u32 of the section-10 entry is a zero-based index in section 8. The selected revision entry gives a zero-based segment-pair index in section 7. It selects one drawing-view record of type `5942cb22d111c557600037bd861c3cb0` in the selected sheet segment by `header_value = 0` and equal `header_id`. A cached view whose reference selects any other record keeps its record untyped. The opaque tail follows the reference.

Drawing metadata section 7 has 32-byte segment-pair entries. Section 8 has 20-byte revision entries. Section 10 has 8-byte entries containing a u32 reference word and two u16 values. The section-8 count field is `reference_count:u16`. Section 9 has the tagged entries of section 3.

A typed drawing record that does not parse is an `rse-record` part over its payload. Each failed reference table in metadata sections 7, 8, and 10 gives up a `meta-section` part. The other tables keep their entries and payloads. A cached view that needs a failed table is dropped with that section. When the section-9 entries of a segment do not read, the reader gives up section 9 as a `meta-section` part. A record whose operand references do not select their target types is an `rse-record` part over its payload, which drops the record. A sheet whose view list names a given-up record is dropped with that record. Any other sheet or cached view whose links do not resolve is an `rse-record` part over its payload, which drops the record.

`RSeEmbeddings/ThirdPartyStorages/_DWFSnapshot` contains opaque file bytes.

For a classified `.idw` drawing document (`inventor:idw`), the decoder extracts the CFB container summary, OLE2 summary/design-tracking metadata (`title`, `author`, `revision`, `description`, `part_number`, `project`, `creating_application`, `last_updated_with`, `build_version`), RSe creation/save version tuples, and deduplicated external model references (from `UFRxDoc`, `RSeDb` extension references, `DlBRxSegmentType` browser records, and the reference streams) as external `ProductDefinition` records. Because 2D views, sheets, dimensions, annotations, and title blocks are not projected into neutral CADIR geometry, the decoder emits `inventor/drawing.views-not-transferred` (and `inventor/drawing.models-external` when external models are referenced) instead of a blocking part-carrier error.

The reference streams of a drawing or a presentation are the streams below `RSeStorage/RefdFiles`, and each stream named `RefdFiles`, `ModelReferences`, or `References`. Their record layouts are not known (open item EN-6546).

A part document can store `RefdFile_<n>` streams with binary records. A text in these records is a u16 or a u32 count of UTF-16 code units and that many UTF-16LE code units. A text has no terminator, and the next value or the next text can follow it directly. A text such as `<file name>:<n>` is an occurrence label and not a file name. It is inferred, and not established, that a drawing and a presentation store a text in the same way (EN-6546).

The decoder reads no record of these streams. It searches them for runs of the ASCII letters and digits, the space, and `_-./\:()`, in UTF-16LE text at both byte alignments and in 8-bit text. A run that ends in `.ipt`, `.iam`, `.ipn`, or `.idw` in any letter case, after at least one other character, is a model file name without its outer spaces. Each such name is an external model. A letter outside ASCII, or another character such as `&`, ends a run: `Gehäuse.ipt` gives `use.ipt`. A count of 32 or more can itself be a character of the run, and the name then starts with its count.

The decoder states a name without a loss if the bytes show no other start or end of it. It assumes the name and charges `inventor/reference.name-assumed`, which lists the name, in these two cases:

- A path can hold the code unit directly before or after the run. These are all units except the values below 32 and `"`, `*`, `<`, `>`, `?`, and `|`. A binary value beside a complete name can be such a unit.
- The value of a character of the name equals the number of units after it in the run. Spaces after the name and one NUL after the run can be in this number. The character can then be the count of the text after it. More than one character of a name can have such a value, and the bytes do not show which of them is a count. The loss gives the name between double quotes and, for each such character, the number of first characters to leave out. The name without them is the text after that character, without its first spaces. The external model keeps the whole name.

A name that another source of the document states, or that a reference stream also holds without such a unit or count, is not assumed. The decoder charges `inventor/reference.name-unread` for an extension that gives no name, in these two cases:

- The run starts with the extension, a path can hold the unit before it, and no number of an occurrence label is directly after it, as in `Gehäuseä.ipt`.
- A search character is directly after the extension, it does not start the number of an occurrence label, and the extension is not at the start of the run. This is a value or a count that reads as such a character, as in `part.ipt` before the u32 value 50, or more text, as in `part.ipt.bak`. If the run also ends in an extension, the whole run is a name, and the loss is charged for the extension inside it. A `:` and a digit directly after the extension start the number of an occurrence label. A label gives no name and no loss.

The bytes do not show each error. Four kinds stay without a loss:

- Search characters directly before a name without a count become part of the name. They can be text, as in `Part1part.ipt`, or a binary value: the value 65 before `part.ipt` gives `Apart.ipt`.
- A name with a `:` and a digit directly after it gives no name, because it reads as an occurrence label. The value 58 is `:`, and can be the count of a next text that starts with a digit.
- A cut name that equals a stated name is not assumed. `Gehäuse.ipt` gives `use.ipt`. If the document also states `use.ipt`, the document has one external model for the two names.
- In 8-bit text of a double-byte code page, the second byte of a letter can be 7C, which reads as `|`. The name then starts after that byte, or there is no name. In code page 932, `ポ` is the bytes 83 7C: `ポart.ipt` gives `art.ipt`, and `ポ.ipt` gives no name. No known layout stores a name as 8-bit text.

## 16. Given-up parts and strict floors

The decoder gives up a part or a record (CADIR §3.3) in these cases:

| Part kind or record | Given up when | Cause |
|---|---|---|
| `rse-database` | The database declaration or the body of a schema-31 stream breaks its framing. | `record.unreadable` |
| `rse-database` | The stream declares a different schema and its body is outside the schema-31 grammar. | `record.undecoded` |
| `rse-database-extension` | The schema-26 band extension after the note breaks its framing (§2). The database keeps its header fields and has no extension. | `record.unreadable` |
| `rse-table` | `RSeStorage/RSeSegInfo` or `RSeStorage/RSeDbRevisionInfo` does not parse. | `record.unreadable` |
| `rse-metadata` | An RSe metadata stream does not parse under the version-8 grammar (§3). | `record.undecoded` |
| `rse-metadata`, `rse-bulk` | An RSe metadata or bulk stream has no partner (§1). | `record.unreadable` |
| `rse-metadata`, `rse-bulk` | An RSe metadata or bulk stream has the token of a stream of the same kind in an earlier storage (§1). The earlier stream is the segment stream. | `record.unreadable` |
| `rse-bulk` | The bulk envelope or its compressed member breaks its framing (§4). | `record.unreadable` |
| `rse-bulk-records` | A stored block in the expanded bulk data breaks the record framing (§4). | `record.unreadable` |
| `rse-bulk-trailer` | The marker after the last framed record is absent or differs from `0xffffffff`. The preceding records remain readable (§4). | `record.unreadable` |
| `rse-record` | A typed assembly, presentation, design, sketch, or feature record does not parse. A pattern feature whose suppression operand does not pass its check is kept. | `record.undecoded` |
| `rse-record` | The record envelope of the active kernel carrier does not parse (§5). | `record.unreadable` |
| `rse-record` | An annotation record is outside its grammar, or a tolerance feature lists attachment records that disagree with its membership (§13.11). | `record.undecoded` |
| `kernel-carrier` | The kernel header does not parse, the carrier has no record stream, or the SAB records do not frame (§5). | `record.unreadable` |
| `kernel-carrier` | The kernel decode does not read the framed records, or the decode passes a resource limit. | `record.undecoded` |
| `face`, `loop`, `coedge`, `edge`, `vertex`, `point`, `region` | The kernel decode reads the topology record and leaves it out, because a reference that the record needs is null or names no record of its kind (§5). | `record.unreadable` |
| `face`, `loop`, `coedge`, `edge`, `vertex`, `point`, `region` | The kernel decode reads the topology record and leaves it out, because a reference names a record that the decode does not hold (§5). | `record.undecoded` |
| `history-chain` | The `delta_state` chain does not close (§13.10). | `record.unreadable` |
| `history-chain` | The state scan passes its work limit (§13.10). | `record.undecoded` |
| History body | The carrier header or the state does not read, a carrier has no solved form, the body is not closed, the feature does not project, or the body passes the cap of history bodies of the part (§13.10). The body is given up by its id. | `record.undecoded` |
| Feature step effect | The stored history does not classify the effect of a native feature's step on the part solids (§13.10). | `record.undecoded` |
| `protein-member` | A Protein ZIP member has damaged framing, an unsafe name, or an invalid payload in a selected schema or instance member. | `record.unreadable` |
| `protein-member` | A selected Protein ZIP member has an unsupported encoding or exceeds an individual read or expansion limit. | `record.undecoded` |
| `protein-directory` | The Protein ZIP directory cannot be read and local member frames supply the directory. | `record.unreadable` |
| `property-set` | An OLE property-set stream breaks its framing or grammar, or a root stream whose name starts with U+0005 does not open (§6). | `record.unreadable` |
| `property-set` | A complete named OLE property-set stream exceeds the 2 MiB read limit. | `record.undecoded` |
| `property-section` | The section extent or a property value breaks its framing or grammar (§6). | `record.unreadable` |
| `property-section` | A section uses an unsupported code page or exceeds the 65536-entry decoder limit on a property or dictionary count (§6). | `record.undecoded` |
| `protein-stream` | The `Protein` stream does not read as a package (§7). | `record.unreadable` |
| Protein record | A Protein native record or asset record does not admit. The record is given up by its id. | `record.undecoded` |
| `ufrx-stream` | A `UFRxDoc` stream of schema 9 or 11 through 15 breaks its framing or a value that §8 states. | `record.unreadable` |
| `ufrx-stream` | The `UFRxDoc` stream declares a schema other than 9 and 11 through 15 whose bytes the grammar of §8 does not read, holds a form of §8 that the decoder does not read, or holds a count above the decoder's bound for that count (§8). | `record.undecoded` |
| `UFRxDoc` record | A model state, external reference, embedded reference, or occurrence does not admit. The record is given up by its id. | `record.undecoded` |
| Occurrence | The placement transform of an occurrence is not affine after unit conversion (§9). | `record.unreadable` |
| Occurrence | The external reference, `AmDc` occurrence, or `AmGraphics` placement of an occurrence is missing or ambiguous (§9). | `record.undecoded` |
| Occurrence | The document lists an occurrence and does not place it (§9). | `record.undecoded` |
| Occurrence | The database reference or the `AmGraphics` placement of a schema-26 component instance is missing or ambiguous (§9). | `record.undecoded` |
| `rse-record` | A typed drawing record does not parse (§15). | `record.undecoded` |
| `meta-section` | Metadata section 7, 8, or 10 of an RSe segment has extra bytes after its entry count times the entry width of the surface-body reference form (§13.4, §15). | `record.undecoded` |
| `meta-section` | Metadata section 7, 8, or 10 of an RSe segment is shorter than its entry count times the entry width of the surface-body reference form (§13.4, §15). | `record.unreadable` |
| `meta-section` | Metadata section 7, 8, or 10 of an RSe segment breaks its framing in another way (§15). | `record.unreadable` |
| `meta-section` | The tagged entries of metadata section 9 or the fixed-width entries of section 11 break their framing (§15). | `record.unreadable` |
| `meta-section` | A bounded metadata section reaches the decoder's entry limit, or a drawing section 9 uses the fixed identifier form outside the tagged-entry reader (§15). | `record.undecoded` |
| `rse-record` | The operand references or links of a drawing record do not select their targets (§15). | `record.undecoded` |

A stream with a broken chain or a short physical extent is `record.unreadable`. Its digest covers the accessible bytes in chain order. A fragmented stream whose joined copy exceeds the remaining retained-byte budget is `record.undecoded`. An individual frame past its expansion limit is `record.undecoded`. A session-wide resource refusal stops the decode.

An OLE section is addressed in its compound stream. Each separately framed section remains available when a peer fails. A Protein member uses offsets from the start of the embedded ZIP and links to its native entry declaration. ZIP member and page framing precede schema-dependent instance interpretation.

`inventor/container.noncanonical` carries strict floor Warning (CADIR §3.2). It reports a compound-file deviation such as a DIFAT chain that ends with FREESECT (§1) or a stream chain without an ENDOFCHAIN terminator. A stream give-up charges its broken chain. Stream inventory includes the physical extent check. Other Inventor diagnostics use their default severity without a strict floor.

## 17. Presentation documents

An IPN presentation document (`inventor:ipn`) uses the CFB and RSe envelope of sections 1 through 4. It is classified from presentation RSe segment registry types (`DxDocDcSegmentType`, `DxDcSegmentType`, `DxBRxSegmentType`, `DxGRxSegmentType`, `DxAppSegmentType`, `DxViewSegmentType`, `IpnDocSegmentType`, `IpnStoryboardSegmentType`, `PresentationDocSegmentType`), the presentation root CLSID `{76283A80-50DD-11D3-A7E3-00C04F79D7BC}`, `Design Tracking Properties` subtype/type metadata, or `Presentation`/`IPN` container stream markers.

The decoder extracts the CFB container summary, RSe segment inventory, OLE2 summary/design-tracking metadata, RSe creation/save version tuples, and deduplicated external model references (from `UFRxDoc`, `RSeDb` extension references, and the reference streams of section 15) as external `ProductDefinition` records. Because exploded-view tweaks, tweak trails, camera paths, and storyboard timelines are not decoded into CADIR (open item EN-02), the decoder emits `inventor/presentation.tweaks-not-transferred` (and `inventor/presentation.models-external` when external models are referenced) instead of a blocking part-carrier error.
