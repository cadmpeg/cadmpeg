# STEP Part 21 clear-text format

Part 21 is a clear-text exchange grammar. [`docs/layouts/step.md`](../layouts/step.md)
records the binary literal's fixed nibble rule. The source table is
[`docs/layouts/step.toml`](../layouts/step.toml). STEP `inspect` runs the
semantic decode path; the concluded disposition is
[step-inspect.md](step-inspect.md).

## 1. Envelope

A Part 21 exchange structure uses `FILE_SCHEMA` to identify the EXPRESS
schemas that specify its DATA entity instances. AP203, AP214, and AP242 are
supported CADIR application-protocol targets. CADIR decision: the inspect
report derives a known AP242 edition only from the first identifier; later
identifiers remain metadata and do not override that report. AP203, AP214, and
AP242 documents carry exchanged product shape and product structure. Product
occurrence relationships carry identity and placement.

Draft clear-text exchanges open with `STEP;` and close with `ENDSTEP;`.
Their header records include `FILE_IDENTIFICATION`, `FILE_DESCRIPTION`, and
`IMP_LEVEL`; they need not contain `FILE_SCHEMA`, and those draft header
entities do not produce Part 21 unsupported-header diagnostics. Draft comments
use `!*` and `*!` delimiters. A draft entity assignment uses `@n` or `#n`, and
`#n` references that entity. Draft parameter lists admit empty omitted
positions and multi-parameter inline entity values. The draft attribute layouts
do not imply a standard EXPRESS schema, so Part 21 named-carrier name checks do
not apply to draft instances.

Part 28 XML, Part 26 binary, AP242 BO-Model XML, and AP242 Domain Model XML are
separate encodings. A GZIP stream or a ZIP archive can hold a Part 21 exchange.

ISO 10303-28:2007 defines an XML representation of EXPRESS schemas and data
using XML Schema. It does not define one fixed AP203, AP214, or AP242 element
vocabulary. A Part 28 XML grammar is the combination of the Part 28 document
mapping, a configuration, and the XML Schema generated from the selected AP
EXPRESS schema and edition. The [ISO 10303-28 standard
listing](https://www.iso.org/standard/40646.html) identifies the current 2007
edition. The [public Part 28 configuration and
example](https://www.steptools.com/docs/roselib/read_write.html) shows the
configuration and generated AP238 XML together. The configuration selects the
XML namespace, target namespace, serialized unit-of-serialization element, and
mapping options such as attribute-content and tagless encoding. The generated
schema selects entity element names, attribute names, types, cardinalities,
OPTIONAL values, SELECT values, aggregate representation, and reference
attributes.

The Part 28 conformance rule requires the UOS data to conform to one governing
EXPRESS schema and its XML infoset to be valid against the XML Schema derived
from that schema. A configuration with no directives or only default
directives produces the default XML Schema binding. A configuration with any
non-default directive produces the configured XML Schema binding. The
[NAVSEA Part 28 schema summary](https://www.navsea.navy.mil/Home/Warfare-Centers/NSWC-Carderock/Resources/Technical-Information-Systems/Navy-XML-SGML-Repository/DTDs-Schemas/ISO-10303-Ship-Product-Model-Data-Schema-Suite/)
records this default/configured distinction and the derived-schema requirement.

In the terse configuration, the UOS element is commonly
`iso_10303_28_terse`. The AP namespace identifies the EXPRESS schema mapping;
the Part 28 namespace carries configuration elements such as `exp:header`;
and the `schema` attribute carries the EXPRESS schema name. An entity instance
is an XML element with an XML `id`; an entity reference is an IDREF-valued
attribute or content value defined by the generated schema. The XML `id` is
local to this population and is not a Part 21 `#` identifier. The XML graph
therefore maps one EXPRESS entity instance to one graph node and one reference
value to one graph edge. EXPRESS SET, LIST, ARRAY, BAG, and aggregation bounds
remain the governing cardinality and ordering rules; XML serialization order
does not add order to a SET or BAG. The configuration and generated schema
also govern complex entity encoding and unset OPTIONAL attributes.

The Part 28 common XML Schema declares `Entity.id` as `xs:ID`, `Entity.ref`
and `Entity.proxy` as `xs:IDREF`, and `Seq-IDREF` as `xs:IDREFS`. Its aggregate
metadata uses `itemType`, `cType`, and `arraySize`; a derived AP schema adds
the entity-specific declarations and `key`/`keyref` constraints. The [OASIS
AP239 schema index](https://docs.oasis-open.org/plcs/dexlib/R2/dexlib/sys/dexlib_ap239_summary.htm)
identifies the EXPRESS source and the XML Schemas derived from it under
ISO 10303-28 edition 2. These declarations make duplicate IDs, unresolved
references, wrong reference types, and invalid aggregate cardinalities schema
errors. The `id` and reference values are scoped to the XML resource. They do
not bind to Part 21 occurrence names.

For a configured `attribute-content`/`tagless` binding, the generated schema
maps simple EXPRESS values to the declared XML Schema simple type, entity
attributes to the configured XML attribute or content form, and an aggregate
to the configured sequence or aggregate representation. A `LIST` or `ARRAY`
preserves member position and bounds. A `SET` or `BAG` preserves membership
and bounds but not member order. A SELECT value uses the generated schema's
choice or type marker; a lexical value alone does not select between EXPRESS
alternatives with the same XML value space. The [ISO 10303-28:2007
preview](https://webstore.ansi.org/preview-pages/ISO/preview_ISO%2B10303-28-2007.pdf)
defines the default and configured binding rules for entity attributes,
references, SELECT values, and aggregate values.

An XML parser accepts only XML well-formedness. The selected derived XML Schema
must then accept the element names, XML types, identifiers, references,
aggregate bounds, SELECT alternative, and OPTIONAL representation. The
governing EXPRESS schema must also accept the mapped data. A missing target ID,
duplicate ID, invalid lexical value, invalid bound, or unselected SELECT
alternative is a mapping error. Missing or conflicting binding inputs make the
value unbound; the caller does not infer a schema from a prefix, local name,
filename, namespace, or `xsi:schemaLocation`.

ISO 10303-28:2003 is withdrawn. The current Part 28 edition is ISO
10303-28:2007, edition 1. AP242 BO-Model XML uses ISO/TS 10303-3001 schemas,
not the Part 28 mapping, and is a separate encoding.

AP203, AP214, and AP242 do not have one interchangeable Part 28 XML grammar.
Each exchange binds the exact AP edition's EXPRESS schema, Part 28 binding
edition, configuration, derived XML Schema, target namespace, and imported
schemas. A namespace identifies a target namespace. `xsi:schemaLocation`
identifies a schema location. Neither value supplies the missing schema or
configuration, and a file suffix does not select them. The [published EXPRESS
schema catalog](https://www.mbx-if.org/home/mbx/resources/express-schemas/)
lists AP203 Edition 2 as `{ 1 0 10303 403 2 1 2 }`, AP214 Edition 3 as
`{ 1 0 10303 214 1 1 1 1 }`, AP242 Edition 1 as
`{ 1 0 10303 442 1 1 4 }`, AP242 Edition 2 as
`{ 1 0 10303 442 3 1 4 }`, AP242 Edition 3 as
`{ 1 0 10303 442 4 1 4 }`, and AP242 Edition 4 as
`{ 1 0 10303 442 7 1 4 }`. These EXPRESS schemas are inputs to Part 28
derivation; they are not generated XML Schemas.

CADIR decision: the STEP codec admits Part 21 clear text and its GZIP and ZIP
packages only. It supports AP203, AP214, and AP242 through these. By default,
`StepCodec::decode` and `StepCodec::inspect` select no Part 28 configuration or
generated XML Schema: they classify a Part 28 document marker, or a root that
declares a published Part 28 common namespace, as a medium-confidence alternate
encoding and refuse it with `NotImplemented("STEP Part 28 XML encoding")`
(reported as `UnsupportedDialect` for `step:part28-xml`) before Part 21
parsing. The marker is recognition evidence only; it is not XML validation.
The default path does not infer an AP schema or edition from an XML prefix,
filename, UOS-local name, namespace, `schema` attribute, or
`xsi:schemaLocation`, and does not join XML data to a Part 21 file by filename
or identifier.

Separately versioned opt-in profile adapter (`decode_part28_xml` /
`write_part28_xml` with `Part28XmlProfile` and `Part28XmlLimits`): callers that
hold explicit binding inputs may opt in to a named AP242 profile starting with
`Part28XmlProfile::ap242_ed3()` (or `Part28XmlProfile::for_ap242_edition` for
AP242 editions 1–3). The required admission inputs are:

- AP242 edition (`StepSchema::Ap242Edition1..=3`),
- governing EXPRESS schema name and OID arcs
  (`AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF`),
- ISO 10303-28 mapping edition (`ISO-10303-28:ed-2`),
- mapping configuration identifier (`default`),
- generated XML Schema identifier
  (`urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:ap242:<ed>`),
- common namespace (`urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:common`) and
  bound AP242 schema namespace (`urn:oid:1.0.10303.442.<rev>.1.4`),
- explicit resource and expansion limits (`max_bytes`, `max_entities`,
  `max_aggregate_len`, `max_nesting_depth`, `max_xml_nodes`, `max_ref_depth`).

Evidence is separated across three layers:

1. **Recognition** (`StepCodec::detect` / `classify_dialects`): identifies
   `step:part28-xml` markers (including `ce03_part28_ap242.xml`) and refuses
   un-opted decoding.
2. **Validated reading** (`decode_part28_xml`): rejects DTD and XML entity
   expansion, routes away BO-Model/Domain Model XML (`Uos`), validates all
   binding attributes and namespaces, enforces duplicate-ID uniqueness, resolves
   every `ref`/`href` reference against the resource-local scope, enforces
   resource and reference-chain depth limits, and decodes through the shared
   AP242 reader pipeline.
3. **Writing** (`write_part28_xml`): deterministically exports a `CadIr`
   document under the explicit profile binding, producing output that remains
   refused by default un-opted `StepCodec::decode` and round-trips through
   `decode_part28_xml`. A text that holds a character without an XML 1.0 form
   refuses the write.

ISO/TS 10303-26:2011 defines a binary representation of EXPRESS-driven data
using HDF5 version 5. The [ISO/TS 10303-26 standard
listing](https://www.iso.org/standard/50029.html) identifies edition 1 and
confirms it as current. The [public Part 26 clause-equivalent
text](https://normadocs.ru/gost_r_iso%21ts_10303-26-2015) defines the mapping.

A Part 26 file conforms when it is an HDF5 file, is based on a valid EXPRESS
schema, and represents the EXPRESS data by this mapping. The mapping does not
represent EXPRESS `RULE` declarations, entity and type domain rules, `UNIQUE`
rules, `SUPERTYPE` declarations, `FUNCTION` declarations, `PROCEDURE`
declarations, ordinary `CONSTANT` declarations, or EXPRESS interface
specifications. It defines no required compound member for a derived or
inverse attribute. An implementation may store derived or inverse values, or
the EXPRESS expression that computes a derived value, but that storage is
outside this mapping and does not replace evaluation by the governing schema.
The mapping does not represent the constraints or application programming
interface of an EXPRESS schema. The governing EXPRESS schema is required to
evaluate those constraints.

The HDF5 signature is `89 48 44 46 0d 0a 1a 0a`. The [HDF5 file-format
specification](https://support.hdfgroup.org/documentation/hdf5/latest/_f_m_t11.html)
permits the signature at offset zero or at offset 512 and successive offsets
obtained by doubling the previous offset. A signature identifies an HDF5 file.
It does not identify Part 26, an AP203, AP214, or AP242 edition, or an EXPRESS
schema. Part 26 has no Part 21 `FILE_SCHEMA` header. An AP203, AP214, or AP242
population is bound by its exact EXPRESS schema and edition supplied with the
Part 26 mapping.

The schema group is directly below the HDF5 root. Its name is
`<schema_name>_encoding`, and it has the HDF5 string attribute
`iso_10303_26_schema` with value `<schema_id>`. The optional
`iso_10303_26_express_text` attribute carries EXPRESS text. The schema group
contains the named HDF5 types used by its populations. One schema group can be
shared by several populations, and one file can contain several schema groups.

Each EXPRESS population is an HDF5 group with the HDF5 string attribute
`iso_10303-26_data` containing the schema identifier and the array attribute
`iso_10303_26_data_set_names`. The array contains the entity dataset names
used by instance-reference handles; the Part 26 naming rules resolve each
name to its object group and instance dataset. Optional population attributes
such as description, timestamp, author, organization, originating system,
preprocessor version, context, and language do not change the instance graph.

For each EXPRESS entity, the schema group contains a named HDF5 compound type
whose relative name is `<schema_group_name>/<entity_id>`. A complex entity
uses the leaf entity IDs in alphabetical order separated by `+`. The first
compound member is the HDF5 integer `set_unset_bitmap`. Its bits carry the
present or absent state of the remaining members, except the mandatory second
member. Bit zero is the first EXPRESS attribute in that member sequence. The
second member is the HDF5 integer `Entity-Instance-Identifier`; it is unique
within the complete population for that entity type and remains stable for
the instance. Every explicit attribute, including inherited explicit
attributes, is a compound member. Attribute member names are uppercase
EXPRESS names. A redeclared inherited attribute uses the Part 26 qualified
member name. Derived and inverse attributes are not compound members.

The simple type mapping permits the following encodings. `INTEGER` uses an
8-, 16-, 32-, or 64-bit signed HDF5 integer in either byte order. `REAL` and
`NUMBER` use 32- or 64-bit IEEE HDF5 floating point in either byte order.
`BOOLEAN` and `LOGICAL` use HDF5 enumerations; `LOGICAL` has true, false, and
unknown values. `STRING` uses variable-length HDF5 string. `BINARY` uses fixed
or variable-length HDF5 opaque data according to its declaration.
`ENUMERATION` uses an HDF5 enumeration whose symbolic names contain the schema
group, enumeration, and literal names. A population may select a permitted
primitive encoding through the corresponding
`iso_10303_26_<data_type>_encoding` attribute; the EXPRESS schema and the HDF5
type remain the type authority. The default encoding is 32-bit signed
little-endian HDF5 integer for `INTEGER`, 64-bit little-endian IEEE floating
point for `REAL` and `NUMBER`, and integer values 1, 2, and 3 for enumeration
literals.

An entity population uses the group `<entity_id>_objects` and the dataset
`<entity_id>_objects/<entity_id>_instances`. The dataset uses the entity's
compound type and has one row per entity instance. A `CONSTANT` object uses
the same instance mapping but is not the target of an ordinary instance
reference. An entity reference is a compound member named for the EXPRESS
attribute and typed as `_HDF_INSTANCE_REFERENCE_HANDLE_`. Its
`_HDF5_dataset_index_` selects an entry in the parent population's
`iso_10303_26_data_set_names`; its `_HDF5_instance_index_` selects the row in
the resolved target dataset. The pair identifies an HDF5 population row, not
a Part 21 numeric `#` occurrence.

An `ARRAY` uses an HDF5 array with its schema rank and dimensions. `LIST`,
`SET`, and `BAG` use HDF5 variable-length values whose rank and dimensions
come from the data. An aggregate may be stored inline in the entity compound
or in a separate dataset. The size threshold is an implementation choice. A
separate aggregate dataset has the relative name
`<schema_group_name>/<entity_id>_objects/Aggr_<attribute_id>_<aggr_unique_id>`.
Dynamic aggregate storage uses a compound descriptor with
`obj_ref_or_vlen`, `object_reference`, and `vlen_array`: the object reference
selects the separate aggregate dataset when the flag is zero, and the VLEN
value is inline when the flag is one. Array elements that can be unset use a
two-member compound with `set_unset_array_element` and `value`. `SET` and
`BAG` member order has no meaning. `LIST` and `ARRAY` order and bounds are
preserved.

A SELECT containing only entity types maps to the selected entity reference.
A SELECT containing different value domains uses a compound type with one
field for each possible underlying value. Its first field is `select_bitmap`;
an ambiguous value path uses the VLEN string field `type_path`. A selected
value has exactly one active field.

CADIR decision: by default, the STEP codec classifies an HDF5 signature at an
allowed offset as a medium-confidence alternate encoding. With explicit STEP
selection, `StepCodec::decode` and `StepCodec::inspect` refuse the input as
`UnsupportedDialect` for `step:part26-hdf5`
(`"STEP Part 26 binary/HDF5 encoding"`) before Part 21 parsing. The default
path does not validate HDF5, infer an AP schema or Part 26 edition, read schema
groups, populations, named types, datasets, row identifiers, aggregates, or
reference handles, or compose a Part 26 graph with a Part 21 file.

Separately versioned opt-in profile adapter (`decode_part26_hdf5` /
`write_part26_hdf5` with `Part26Hdf5Profile` and `Part26Hdf5Limits`): uses
clean-room pure-Rust HDF5 Version 2 binary framing (8-byte signature
`89 48 44 46 0d 0a 1a 0a`, superblock v2 and `OHDR` v2 headers protected by
Jenkins `lookup3` checksums, `<schema>_encoding` and `population` groups, and
`<entity>_objects/<entity>_instances` contiguous datasets). The required
admission inputs are:

- AP242 edition (`StepSchema::Ap242Edition1..=3`),
- governing EXPRESS schema identifier (`iso_10303_26_schema` and
  `iso_10303-26_data`),
- ISO/TS 10303-26 mapping edition (`ISO/TS 10303-26:2011 ed-1`),
- explicit resource and expansion limits (`max_bytes`, `max_datasets`,
  `max_instances`, `max_aggregate_len`, `max_ref_depth`).

Evidence is separated across three layers:

1. **Recognition** (`StepCodec::detect` / `classify_dialects`): detects the
   HDF5 signature at allowed offsets and refuses un-opted decoding.
2. **Validated reading** (`decode_part26_hdf5`): verifies superblock/OHDR
   checksums, schema and mapping-edition attributes, `Entity-Instance-Identifier`
   uniqueness, `set_unset_bitmap` agreement for optional/unset values, typed
   `_HDF_INSTANCE_REFERENCE_HANDLE_` `(dataset_index, instance_index)` targets,
   ordered aggregate bounds, and acyclic reference-chain depth before decoding
   through the shared AP242 reader pipeline.
3. **Writing** (`write_part26_hdf5`): deterministically emits a pure-Rust HDF5
   Version 2 population bound to the explicit profile; output remains refused by
   default un-opted `StepCodec::decode` and round-trips through
   `decode_part26_hdf5`.

The default refusal contract in `docs/format-support.md` and
`crates/cadmpeg-registry/docs/dialect-support.toml` remains unchanged for both
`step:part28-xml` and `step:part26-hdf5`.

The Part 26 caller validates the HDF5 file structure, selects the exact Part
26 mapping edition and governing EXPRESS schema, and then validates the
mapping. Mapping validation checks the schema-group and population attributes,
the schema-defined named HDF5 types, the dataset-name table, one-dimensional
entity instance datasets, compound member order and presence bitmap, row
identifier uniqueness, primitive and aggregate types, SELECT choice state,
aggregate dataset descriptors, and reference bounds and target type. It
resolves an instance reference by using its dataset index in the population's
dataset-name table and its instance index in the resolved target dataset. The
mapping result retains the resource-local identity `(resource, population,
entity dataset, row)` and resource-local reference edges; these are not Part
21 numeric `#` identifiers. An HDF5 parse error, a mapping metadata or type
error, an out-of-range reference, or an invalid aggregate is rejected without
salvaging a partial graph. A missing or mismatched schema or mapping edition
is unbound and is not admitted as Part 26. EXPRESS rules and schema
constraints remain caller validation because Part 26 does not encode them.
The caller operand is `(HDF5 resource, mapping edition, governing EXPRESS
schema and edition, HDF5 validation result, Part 26 mapping validation result,
resource-local population and reference graph)`. Composition with a Part 21
resource is a separate CADIR decision.

ISO/TS 10303-26:2011 Annex B.3 permits an HDF5 file to be part of an exchange
data set referenced by a representation that uses another ISO 10303
implementation method. It describes the HDF5 data as a table and gives
`externally_defined_item` from ISO 10303-41 as one possible EXPRESS wrapper.
The [public ISO 10303-41:2021 schema listing](https://ap238.org/SMRL_v8_final/data/resource_docs/fundamentals_of_product_description_and_support/sys/14_schema.htm)
§§14.2 and 14.4.1–14.4.5 define an external source and an external item, but
assign the role and meaning of their relationships to an annotated schema or
an agreement between exchange partners. The
`references` list of `externally_defined_item_with_multiple_references` is a
path within the named external source. These clauses do not define a
universal Part 26 row to Part 21 `#`-instance identity map.

CADIR decision: Part 26 and Part 21 are separate resource graphs. A resource
identity is the caller's resolver-qualified resource binding: its encoding,
exact URI when present, retrieved representation, admission result, and
verified digest when supplied. A Part 26 row identity is
`(Part 26 resource, population, dataset name, entity type, row,
Entity-Instance-Identifier)`; a Part 21 identity is its resource-local
occurrence or anchor. A Part 26 row identifier is not a Part 21 numeric `#`
identifier, and equal URIs, filenames, schema names, timestamps, or numeric
identifiers do not create a binding.

The caller composition operand is `(Part 26 resource identity, Part 21
resource identity, selected Part 26 mapping edition, exact governing EXPRESS
schemas and editions, Part 26 population/dataset/entity/row map or reference
handle path, Part 21 occurrence or anchor, explicit identity map, source unit
and coordinate-context agreement or explicit conversions, both validation
results, and conflict policy)`. The caller admits the binding only when both
resource graphs validate, the explicit map resolves the exact source row and
target occurrence, and the selected schemas, units, and coordinate contexts
agree or the recorded conversions apply. Part 26 context metadata does not by
itself establish compatibility with a Part 21 context.

The composed result retains both source graphs, source-local identifiers,
resource identities, and the explicit binding edge. It does not merge or
renumber either DATA namespace. Equal mapped values may receive an explicitly
projected neutral value. A missing operand, unresolved row or occurrence,
schema/unit/context mismatch without a conversion, or failed validation leaves
the resources unbound. Different mapped values retain both source values and
the binding conflict and produce no neutral value; neither resource has
default precedence. The STEP codec refuses Part 26 before Part 21 parsing and
performs none of this composition.

An AP242 BO-Model XML exchange uses the XML Schema for its selected AP242 BO
Model edition. AP242 Edition 1 (2014) uses the ISO/TS 10303-3001 edition-1
schema; its 2016 technical corrigendum uses the edition-2 schema. The
published AP242 Edition 2 and later XML material is the AP242 Domain Model,
not the BO Model, and has a different schema and namespace. An AP242 edition
number and an XML-schema edition number are not interchangeable.

For the AP242 BO Model edition-2 schema, the document element is `Uos` in the
namespace
`http://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model`.
The namespace URI, not the prefix, identifies the schema. The common schema
defines `Uos` as an ordered sequence of one `Header` followed by one or more
`DataContainer` elements. `Header` has these optional children in this order:
`Name`, `TimeStamp`, `Author`, `Organization`, `PreprocessorVersion`,
`OriginatingSystem`, `Authorization`, and `Documentation`. The AP242 schema
provides the concrete `AP242DataContainer` type, selected with `xsi:type`.
The corresponding edition-1 schema uses its edition-1 namespace and its own
schema document. A supplied `xsi:schemaLocation` names the namespace and the
schema document; it does not replace namespace identity. The `.stpx` and
`.stpxZ` suffixes are CAx-IF recommended filename conventions, not XML
grammar tokens. The [edition-2 BO-Model schema](https://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model/bom.xsd)
and [common schema](https://standards.iso.org/iso/ts/10303/-3000/-ed-2/tech/xml-schema/common/common.xsd)
are the governing declarations.

An AP242 Domain Model XML exchange uses an XML Schema of ISO/TS 10303-4442. The
document element is `Uos`, as in the BO Model. Each edition of the schema has
one of these target namespaces:

| ISO/TS 10303-4442 edition | Target namespace |
| --- | --- |
| 1 and 2 | `http://standards.iso.org/iso/ts/10303/-4442/-ed-1/tech/xml-schema/domain_model` |
| 3 | `http://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model` |
| 4 | `https://standards.iso.org/iso/ts/10303/-4442/ed-4/tech/xml-schema/domain_model` |
| 5 | `https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model` |

The [edition-5 schema](https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model/DomainModel.xsd)
is the governing declaration of that edition.

CADIR decision: detection accepts a BO-Model or Domain Model marker only when
the XML document element has local name `Uos` and its root start tag binds one
of the published namespace URIs of that model with an `xmlns` attribute. The
namespace URI is compared as an exact value. A prefix spelling,
`xsi:schemaLocation`, filename, XML declaration, text, comment, attribute
value, or namespace declaration on a child element does not identify either
exchange. The codec decodes a BO-Model document as `step:ap242-bo-model-xml`
and a Domain Model document as `step:ap242-domain-model-xml` for header
metadata, product definitions, assembly occurrences, placement transforms, and
external part references (`Storage::External`). Unsupported root elements and
relationship types record `step/decode.opaque-record-preserved`. Full XML Schema
validation remains outside this bounded reader.

The BO-Model XML identity system is local to each XML document. In the common
schema, `uid` has XML Schema type `ID` and `uidRef` has type `IDREF`; they
identify XML elements and references in that document. `Id.id` and
`Identifier.id` are BO-Model business identifier strings with the role and
context fields defined by the BO Model. They are not Part 21 occurrence names.
A Part 21 `#` or `@` occurrence is local to its exchange structure. Equal
numeric values, text values, filenames, or business identifiers do not
establish one object across the encodings.

Part 21 does not define a sidecar filename, a same-stem pairing, an XML root,
or an association from `FILE_NAME` to a BO-Model XML document. The AP242
BO-Model XML Assembly Structure recommended practices define basic references
to a named file and nested references to another BO-Model XML file. A
`DigitalFile` carries `ExternalItem.Id` as the target filename and may carry
`ExternalItem.Source` as the path or location. An
`ExternalGeometricModel.ExternalFile` is a `cmn:Reference` to an XML `File`.
These fields bind a BO-Model object to a file. They do not import that file's
Part 21 graph into the XML `Uos` or identify a Part 21 `#` occurrence. Nested
BO-Model references can carry target `Part.id`, `PartVersion.id`, and
`PartView.id` values for navigation inside the BO-Model exchange. The
[CAx-IF BO-Model XML Assembly Structure recommended practices](https://www.mbx-if.org/home/wp-content/uploads/2024/05/rec_prac_ap242xml_assy_struct_v2.1.pdf)
§§9.1 and 9.3 define these file-level rules and exclude External Element
References from that practice.

An element-level relation to a Part 21 file requires the separate CAx-IF
External (Element) Reference mechanism. It requires an explicit external
source, a target `EXTERNAL_ANCHOR`, and a source item identifier. The [CAx-IF
External (Element) References recommended practices](https://www.mbx-if.org/home/wp-content/uploads/2024/05/rec_prac_ext_ref_v31.pdf)
§§2 and 7.3–7.4 state that EER extends the basic file reference and provides
navigation in an existing assembly; it does not create or replace the target
assembly. The practice's Part 28 XML EER scope exclusion also means that an
ordinary BO-Model `uid`/`uidRef` reference is not an EER.

CADIR decision: the STEP codec classifies and decodes a BO-Model or Domain
Model XML document independently by its published namespace, recording
`xml_schema_model` (`bo_model` or `domain_model`), `xml_schema_version`
(`10303-3001-ed-1`, `10303-3001-ed-2`, `10303-4442-ed-1`, `10303-4442-ed-3`,
`10303-4442-ed-4`, or `10303-4442-ed-5`), and `xml_root_namespace` separately
from any AP edition. It reads
`Uos/Header` metadata, `Part`/`PartVersion`/`PartView` definitions,
`NextAssemblyOccurrenceUsage` and `PromissoryUsage` assembly edges,
`CartesianTransformation` and `AxisPlacement` placement transforms scaled by
`ExchangeContext.DefaultUnit`, and external file links from
`ExternalGeometricModel`, `DigitalFile`, `FileLocations`, and
`DocumentAssignment`. When the XML arrives in a ZIP package (`.stpxZ` or
`.stpA`), external Part 21 references are resolved strictly from supplied
archive members relative to the root XML member's directory, rejecting URI
schemes, absolute paths, NUL bytes, queries/fragments, directory escapes
(including backslash and percent-encoded traversal), and self-references. Each
referenced Part 21 member is opened under the session archive limits, decoded
once with a distinct identity scope, and attached to its referencing
`ProductDefinition` as `Storage::File { document, source: Some(...) }` without
duplicating bodies. Host filesystem paths are never read. Missing, unsafe,
non-Part-21, or standalone unresolved external references keep the assembly
structure (`Storage::External`) and report `step/container.reference-unresolved`
naming the unresolved resource. For AP242 Domain Model XML semantic PMI
(ISO/TS 10303-4442, separate from Part 21 AP242 edition 4), the reader also
decodes `DiameterSize` (nominal and plus/minus or range limits scaled to
millimetres, with optional dimension modifiers), `Datum` / `DatumFeature`
(retaining datum letter identifications), `DatumSystem` / `DatumReferenceFrame`
(preserving exact primary/secondary/tertiary datum precedence order and datum
modifiers, both referenced and inline), and `PositionTolerance` (zone magnitude
scaled to millimetres, cylindrical/spherical zone form, datum-system reference,
and tolerance modifiers). Cross-file PMI targets expressed through
`ShapeElement`, `DatumFeature`, `ExternalElementReference`, or
`ExternalGeometricModel` resolve against already-opened linked Part 21 archive
members by Part 21 entity label (`#id`), `ANCHOR` name, or unique face name
into the member's rescoped `FaceId` or `SurfaceId` (or `ProductDefinitionId`
for part-level references). Unresolved, missing, unsafe, or ambiguous
cross-file targets remain `PmiTarget::External` or `PmiTarget::Unresolved` and
report `step/container.reference-unresolved` without guessing a face; an
explicit file qualifier that fails to resolve never falls back to searching
other loaded members, and an ambiguous match in one member is never discarded
when searching unqualified targets across members. Unrecognized tolerance or
size subtypes report `step/decode.opaque-record-preserved`, malformed or
negative magnitudes (as well as incomplete diameter deviation pairs or range
limits where one bound is supplied and its partner is absent, without
inventing zero or symmetry) report `step/pmi.tolerance-magnitude-unread`,
duplicate XML `uid` definitions within the same document scope refuse to
select any candidate and report `step/container.reference-unresolved` naming
the conflicting `uid` and affected references while leaving targets unresolved,
unresolved datum systems (including invalid explicit precedence ranks rather than falling
back to document order) report `step/pmi.datum-system-unresolved`, and
unresolved or non-length explicit unit references (without falling back to an
enclosing unit or document default) report `step/pmi.length-unit-unresolved`.
For `AxisPlacement` placement pairs, a genuinely omitted `<RefDirection>`
keeps the deterministic orthogonal basis, while a present but damaged
`<Position>`, `<Axis>`, or `<RefDirection>` (empty, malformed, non-finite,
zero/degenerate, or parallel to `<Axis>`) is never collapsed to absence or
replaced with a silent fallback orientation; it leaves the occurrence placement
unresolved and reports `step/product.nauo-placement-unresolved` naming the
occurrence, placement `uid`, and field without altering sibling occurrences.
The codec does not discover a same-stem XML
file or infer an association from `FILE_NAME`, filename suffix, XML prefix,
`Uos`, XML `uid`, XML `Id`, text value, or serialization order. A caller that
composes separate documents outside a package must provide the explicit
resource binding, the declared XML schema edition, an identity map for the
domain fields it chooses to connect, and a conflict policy.

CADIR decision (writer): `StepCodec` also exposes two separate AP242 XML
write targets — `step:ap242-bo-model-xml` (ISO/TS 10303-3001 BO-Model XML)
and `step:ap242-domain-model-xml` (ISO/TS 10303-4442 Domain Model XML) —
configured through `StepWriteOptions::xml` (`StepXmlWriteOptions`). By default
each target writes a deterministic ZIP package containing `stpa.ini` (declaring
the root XML member under `[root files] Names`), the root `<Uos>` XML document
(`Header` elements in schema sequence order followed by
`DataContainer xsi:type="n0:AP242DataContainer"`), and one linked Part 21 `.stp`
member per shared leaf part definition that carries geometry bodies. Setting
`standalone_xml` returns only the root XML bytes and reports
`step/container.reference-unresolved` for each unbundled external Part 21
member. XML 1.0 has no form for most control characters. The root XML omits them
and the writer reports `step/metadata.text-characters-omitted`.

The XML schema version (`Ap242XmlSchemaVersion`, defaulting to
`10303-3001-ed-2` for BO-Model and `10303-4442-ed-5` for Domain Model, or
preserving a matching source `xml_schema_version`), the application protocol
edition (`application_protocol_edition`), and the linked Part 21 member schema
edition (`part21_schema`, preserving each part's writable source Part 21 dialect
or defaulting to `step:ap242-e3`) are kept strictly independent; requesting an
XML schema version from the opposite model family is rejected. In BO-Model XML,
`DigitalFile` links use `Locations/ExternalItem` and Domain Model semantic PMI
is omitted with an explicit `step/pmi.annotation-not-written` loss per
annotation. In Domain Model XML, `DigitalFile` links use
`FileLocations/FileLocationIdentification`, and the selected semantic PMI
subset (`DiameterSize`, `PositionTolerance`, `Datum` / `DatumFeature`, and
`DatumSystem` with ordered precedence ranks) is anchored to the exact emitted
Part 21 `#id` entity label via an explicit file-qualified
`ExternalElementReference` (`<ExternalFile uidRef="..."/>` plus
`<EntityLabel>`). Unsupported PMI definitions, missing targets, or reduced
fields/modifiers report `step/pmi.annotation-not-written`,
`step/pmi.annotation-reduced`, or `step/container.reference-unresolved`.
Because every cross-file reference carries an explicit file qualifier, removing
a linked Part 21 member keeps the assembly placements and reports an unresolved
link without ever falling back to a different member sharing the same local
face identifier.

CADIR decision: a source holds one Part 21 exchange in one of three forms. The
first form that the source has applies:

1. The clear text of the exchange (§2).
2. A GZIP stream ([RFC 1952](https://www.rfc-editor.org/rfc/rfc1952)), which
   expands to the exchange. Concatenated members expand to one text.
3. A ZIP archive. One member is the root exchange.

An alternate encoding in the place of the exchange is refused by its own
identity. The document of an exchange is the same in each form, except for the
source attributes: `container_kind` is `iso-10303-21-gzip` for a GZIP stream and
`iso-10303-21-zip` for a ZIP archive, and `archive_root` names the root member
of an archive. Each expansion is charged to the decompression limits of the
session. A truncated GZIP stream, a checksum or length that does not match, and
bytes after the last GZIP member are errors.

The [CAx-IF recommended practices for STEP file
compression](https://www.mbx-if.org/home/wp-content/uploads/2024/05/rec_prac_file_compression_v13.pdf)
(§§3.1–3.4) name these files. A `.stpZ` file holds one Part 21 file. A `.stpxZ`
file holds one Domain Model XML file. The file is compressed as ZIP or as GZIP,
and a ZIP member keeps its own file name in place of `ISO-10303.p21`. A `.stpA`
file is a ZIP archive of STEP files, other files, and folders. Its root folder
has the INI file `stpa.ini`, whose section `[root files]` names the root files
in the key `Names`. Each name is a quoted path in the archive:

```ini
; root file of the STEP archive
[root files]
Names = "root_assy.stp"
```

Several quoted names on the line are several root files. A line that starts with
`;` is a comment. Other sections do not name root files. The practice excludes
encryption and Unicode file names.

CADIR decision: the root exchange of a ZIP archive is the first of these that
the archive has:

1. The member `ISO-10303.p21` at the archive root.
2. The one file that `stpa.ini` at the archive root names. The case of the names
   of the index, its section, and its key does not matter. An index that names
   no file, or a file that the archive does not have, is an error.
3. The only member whose first bytes are the start of a Part 21 exchange. An
   encrypted or unreadable member counts by its suffix `.p21`, `.step`, or
   `.stp`.

An index that names several files, and an archive with several Part 21 members
and neither of the first two roots, are refused with the names of those files.
An archive with no root is not a STEP package. An encrypted root is refused.

Callers that need to inspect or choose among declared roots use
`StepCodec::list_archive_roots`, `StepCodec::inspect_root`, and
`StepCodec::decode_root`. `list_archive_roots` returns an `ArchiveRoots` value
whose `source` identifies whether the source is a single stream, an Annex A.4
archive (`ISO-10303.p21`), a `stpa.ini` index, or a scanned archive. For ZIP
archives, it reads only the archive directory, `stpa.ini` when present, and
bounded leading prefixes of the declared roots under `InspectOptions::limits`,
classifying each member as Part 21, AP242 BO-Model XML, AP242 Domain Model XML,
recognized-but-unsupported Part 28 XML or Part 26 HDF5, unrecognized, missing,
or unreadable. Repeated root names in `stpa.ini` are separated into
`ArchiveRoots::duplicates`.

Without a selected root, `inspect` and `decode` keep the ambiguity refusal for
multi-root archives (`NotImplemented`), while refusing repeated names in
`stpa.ini` as malformed and missing sole roots as malformed. With a selected
root name, `inspect_root` and `decode_root` enforce the same archive safety
and resource limits, resolve relative `REFERENCE` and `ANCHOR` URIs from the
selected root's directory, keep unselected roots out of the selected product
tree, and report each excluded declared root with `step/container.root-excluded`
(naming both the excluded and selected roots). Requesting an unsafe path, a
name not declared as a root, a declared root absent from the archive, or a root
from an archive whose `stpa.ini` repeats names returns `Malformed`; requesting
a recognized but unsupported encoding returns `UnsupportedDialect`; calling
`inspect_root` or `decode_root` on a bare or GZIP stream returns `WrongFormat`.

A Part 21 ZIP container uses PKZIP 2.04g compression. It admits stored and
Deflate entries. PKZIP 2.04g excludes encryption, Unicode filename support,
and Deflate64. The archive may contain multiple exchange files, directories,
nested ZIP archives, and ancillary data. ISO 10303-21:2016 Annex A.4 names its
root member exactly `ISO-10303.p21`, at the archive root. Every other member is
a subsidiary. The root member contains the Part 21 exchange structure. It is the
only member that a URI from outside the archive may address. A root
`REFERENCE` entry or a root `ANCHOR` forwarding a resource may address a
subsidiary. An internal relative address is resolved from the directory of its
referencing member and cannot address a file outside the archive. Archive
member paths use `/`. The Part 21 ZIP profile uses stored or Deflate compression and excludes Unicode filename support.

CADIR decision: the default recovery route rejects unsafe paths and duplicate names, and requires a readable root with matching size and CRC. Ancillary Unicode names, unsupported compression, encryption, and damaged local frames do not prevent that root from being decoded. A safely readable root with nonprofile compression is also recoverable. Each such recovery carries `step/container.member-noncanonical` and retains the exact central declaration as a source record. That code has strict floor Warning (CADIR §3.2), so a full strict decode rejects the archive. When the central directory does not read, the decoder reads the members from their local headers and charges `step/container.directory-recovered`, with the same strict floor. Container metadata records central names, compression, CRC, sizes and offsets; an unreadable local frame has no admitted payload offset.

CADIR decision: the STEP detector uses a bounded prefix. The start of a Part 21
exchange has high confidence. A GZIP stream has medium confidence when its first
expanded bytes are the start of a Part 21 exchange. A ZIP archive has medium
confidence when its central directory has the entry `ISO-10303.p21` or `stpa.ini`
at the archive root. A generic ZIP local-file signature is only a low-confidence
container signal. A byte sequence in an archive comment or an unrelated entry
name does not establish a STEP root. When the central directory lies outside the
prefix of a seekable input, the directory read from the end of the input
supplies the same names without a read of member payloads.

When the prefix and the directory of a seekable input give no format more than
low confidence, a member that starts as a Part 21 exchange gives medium
confidence. Thus an archive that another format names keeps that format, also
with a STEP file inside it. A non-seekable input keeps the low-confidence
container signal. Explicit STEP selection runs the full archive validation. The
[PKWARE ZIP application
note](https://www.pkware.com/documents/APPNOTE/APPNOTE-6.3.3.TXT) defines the
local-file header and central-directory entry records used to read it.

## 2. Byte repertoire and exchange framing

A clear-text exchange structure uses this outer grammar:

```text
exchange = "ISO-10303-21;" header anchor? reference? data*
           "END-ISO-10303-21;" signature*
header   = "HEADER;" header_entity* "ENDSEC;"
anchor   = "ANCHOR;" anchor_entry* "ENDSEC;"
reference= "REFERENCE;" reference_entry* "ENDSEC;"
data     = "DATA" data_parameters? ";" entity_instance* "ENDSEC;"
data_parameters = "(" string "," "(" string ")" ")"
signature= "SIGNATURE;" base64 "ENDSEC;"
anchor_entry    = anchor_name "=" anchor_item anchor_tag* ";"
anchor_item     = omitted | integer | real | enumeration | string | binary
                  | rhs_occurrence_name | resource | anchor_item_list
anchor_item_list = "(" anchor_item* ")"
rhs_occurrence_name = entity_instance_name | value_instance_name
                      | constant_entity_name | constant_value_name
anchor_tag      = "{" tag_name ":" anchor_item "}"
reference_entry = (entity_instance_name | value_instance_name) "=" resource ";"
anchor_name     = "<" uri_fragment_identifier ">"
```

The edition of Part 21 fixes the direct character encoding; the
`implementation_level` value identifies that edition and its syntactical
conformance class. ISO 10303-21:2002 §5.2 defines the older basic alphabet as
ISO 8859-1 positions `G(02/00)` through `G(07/14)`, represented by octets
`0x20..=0x7e`. Characters outside that alphabet use the string control
directives below. ISO 10303-21:2016 §§4.3 and 5.2 define the edition-3 basic
alphabet as Unicode code points `U+0020..U+007E` and `U+0080..U+10FFFF`,
represented by UTF-8. Thus a legacy level does not authorize direct high
octets, and a level-4 file does not select an ISO 8859 code page.

Edition 3 uses implementation levels `4;1`, `4;2`, and `4;3`. Class 1
(`4;1`) forbids ANCHOR, REFERENCE, SCHEMA_POPULATION, and SIGNATURE sections.
Class 2 (`4;2`) permits those sections but forbids value instances and
EXPRESS constants. Class 3 (`4;3`) permits all edition-3 occurrence forms.
Historical levels `1`, `2`, `2;1`, and `2;2` require one unparameterized DATA
section and no FILE_POPULATION, SECTION_LANGUAGE, or SECTION_CONTEXT header
entity. Levels `3;1` and `3;2` require at least one DATA section and forbid
ANCHOR, REFERENCE, SCHEMA_POPULATION, and SIGNATURE sections, value instances,
EXPRESS constants, and resource values. ISO 10303-21:2016 §8.2.2 permits
`3;1` and `2;1` as compatibility declarations only under the listed legacy
restrictions, including use of `\X2\` and `\X4\` for non-ASCII string
characters. Every UTF-8 sequence uses the shortest form, encodes one Unicode
scalar value, and excludes surrogate code points.

Space, the explicit `\N\` and `\F\` print-control directives, and comments
separate tokens. The `/*` delimiter starts a comment, and `*/` ends it.
Comment delimiters form non-nesting pairs. ASCII control octets are ignored
when processing the exchange structure, including when they occur inside a
token. Detection skips leading ASCII control octets, spaces, print-control
directives, and complete comments, then matches the opening
`ISO-10303-21;` token while ignoring ASCII control octets inside that token.
An incomplete leading comment or a leading byte-order mark does not identify
an exchange structure; a byte-order mark is not Part 21 whitespace and is
invalid. The print-control directives are ignored in effective string and
binary contents and are forbidden in resources, ANCHOR sections, and
REFERENCE sections. String and binary literals retain the other source bytes
needed for escape decoding.

Byte accounting assigns each consumed byte to structural syntax, whitespace,
comments, a typed record, or an opaque record. An unclassified byte raises a
parse error.

## 3. Tokens

```text
entity_instance_name = "#" digit+
value_instance_name  = "@" digit+
constant_entity_name = "#" upper (upper | digit)*
constant_value_name  = "@" upper (upper | digit)*
standard_name = letter (letter | digit | "_" | "-")*
user_name     = "!" standard_name
resource      = "<" resource_character* ">"
integer       = sign? digit+
real          = sign? ((digit+ "." digit* exponent?)
                       | ("." digit+ exponent?)
                       | (digit+ exponent ".")
                       | (digit+ exponent))
exponent      = ("E" | "e" | "D" | "d") sign? digit+
enumeration   = "." (letter | "_") (letter | digit | "_")* "."
string        = "'" string_item* "'"
binary        = '"' indicator hex_digit* '"'
indicator     = "0" | "1" | "2" | "3"
omitted       = "$"
derived       = "*"
sign          = "+" | "-"
tag_name      = (letter | "_") (letter | digit | "_")*
```

CADIR decision: where the input ends after readable DATA records and before
the exchange terminator (`END-ISO-10303-21;`, or `ENDSTEP;` in a draft
exchange) or before the semicolon of that terminator, the reader keeps the
records and reports `step/parse.envelope-incomplete` at the end of the input.
That code has strict floor Warning (CADIR §3.2), so a full strict decode
rejects the exchange.

Keywords and entity names use ASCII letters, digits, underscore, and hyphen.
User-defined names begin with `!` where the grammar admits them. Canonical
keyword spelling uses uppercase. CADIR decision: the reader matches keywords
and the opening token without ASCII case, as a recovery tolerance. Anchor tag
names preserve source case and use letters, digits, and underscore; a tag name
cannot begin with a digit.

Enumeration names begin with an ASCII letter or underscore and continue with
ASCII letters, digits, or underscore. The reader converts ASCII lowercase to
uppercase. A hyphen is not an enumeration character.

Numeric `#` and `@` occurrences require at least one nonzero digit. Leading
zeroes are accepted and removed from the stored integer. Entity and value
occurrence integers share one namespace: an integer used by one prefix cannot
be used by the other prefix in the same exchange. Named occurrences begin with
an ASCII letter or underscore, use only ASCII letters, digits, and underscore,
and are canonicalized to uppercase. A numeric `#` occurrence is a DATA entity
reference. A numeric `@` occurrence is a value reference declared by a
`REFERENCE` entry. Named occurrences are EXPRESS entity or value constants
from the first schema in `FILE_SCHEMA`. An anchor name is a nonempty URI
fragment identifier with at least one non-digit character. A reference
left-hand side is a numeric entity or value occurrence name.

`1.`, `0.E+000`, exponent-form values without a decimal point, exponent-form
values with a trailing decimal point such as `6E-16.`, and Fortran `D`
exponents are real values. A binary literal starts with one indicator nibble
and continues with hexadecimal payload digits.
The indicator gives the number of unused low-order bits in the final payload
digit. Its value is `0..=3`, and each unused bit is zero. Payload digits pack
most-significant nibble first. The decoded bit length is four times the payload
digit count minus the indicator. The empty bit sequence is written `"0"`.

Comma, equals sign, parentheses, braces, colon, and semicolon are individual
punctuation tokens. A resource token contains a UTF-8 byte sequence between
`<` and `>`. The sequence excludes `>` and print-control directives.

## 4. Strings

Two consecutive apostrophes encode one apostrophe. Two consecutive reverse
solidus bytes encode one reverse solidus. Direct bytes in `0x20..=0x7e`, with
apostrophe and reverse solidus handled by the preceding rules, encode
themselves in every edition. In the 1994 and 2002 editions, this is the full
direct string repertoire. In the 2016 edition, direct bytes above `0x7e` are
the UTF-8 encoding of Unicode code points.

The escape `\S\c` adds 128 to the seven-bit code of `c`. Selectors `\PA\`
through `\PI\` choose the ISO 8859 part used by later `\S\` escapes. A
selector contains its letter directly between the two reverse solidus bytes.

The escape `\X\hh` encodes one byte with two hexadecimal digits. The form
`\X2\hhhh...\X0\` encodes four-hex-digit UTF-16 code units. A valid surrogate
pair combines into one scalar value. An isolated surrogate is invalid. The
form `\X4\hhhhhhhh...\X0\` encodes eight-hex-digit Unicode scalar values.
Hexadecimal digits ignore case. Direct ASCII, `\X2\`, and `\X4\` forms denote
the same scalar values where their repertoires overlap.
The print-control directives `\N\` and `\F\` do not contribute to effective
string contents. A string occupies at most 32,769 source octets, including
its opening and closing apostrophes. ISO 10303-21:2016 §6.4.3 retains the
`\S\`, `\P\`, `\X2\`, and `\X4\` directives for compatibility with older
editions; they do not change the direct encoding selected by the edition.
CADIR decision: when a legacy-level source contains a direct octet above
`0x7e`, the reader decodes that malformed source byte as an ISO-8859-1 scalar
to salvage metadata and entity strings. This recovery does not make the
source syntactically conforming. Edition-3 direct bytes that are not a valid
UTF-8 sequence are rejected by header validation; in a semantic field the
reader omits the affected value and records the applicable
`metadata.string-invalid` or `attribute.string-invalid` loss.

## 5. Values and records

A parameter is an entity reference, value reference, named entity constant,
named value constant, integer, real, enumeration, string, binary literal,
resource, omitted value, derived value, list, or typed parameter. A list is a
parenthesized comma-separated sequence. A typed parameter is a name followed
by one parenthesized parameter. ISO 10303-21:2016 §5.5 Table 3 defines
`TYPED_PARAMETER` as `KEYWORD ( PARAMETER )`; §7.1 permits it wherever a
parameter occurs to represent a select value. Section §6.3 defines a keyword
beginning with `!` as a user-defined keyword for a named entity or defined
type, with its meaning agreed between the exchange partners. The wrapper and
its wrapped parameter therefore have no universal value semantics from the
`!` name alone. Empty lists are valid. Numeric value references
and named constants are values, not local DATA entity identifiers.

CADIR decision: the parser retains a user-defined typed parameter as its exact
`!` name and recursively retained parameter value. Opaque-record retention
recursively collects references inside lists and typed parameters. The reader
does not promote a user-defined wrapper or its wrapped value to a neutral or
typed native value without the agreed schema semantics.

A simple entity instance is:

```text
#id = ENTITY_NAME(parameter, ...);
```

A complex entity instance is:

```text
#id = (LEAF_A(...) LEAF_B(...) ...);
```

Complex-instance partial records appear in ascending entity-name order. Each
partial record supplies the attributes introduced by its leaf in external
mapping. `*` marks an inherited attribute supplied by a sibling leaf. The
merged instance retains every leaf name and parameter sequence. Schema
accessors resolve inherited attributes against that representation.

A complex instance whose partial records are not in ascending entity-name order
does not conform to Part 21. CADIR salvage retains the observed partial order,
resolves attributes by partial name, and reports `step/parse.noncanonical-syntax`
with the containing record's byte offset. That code has strict floor Warning
(CADIR §3.2), so a full strict decode rejects the record.

Part 21 simple-entity mapping supplies one parameter for each explicit
attribute, in declaration order. Internal complex mapping supplies inherited
explicit attributes before the attributes introduced by the leaf. External
complex mapping supplies every partial's explicit attributes. `$` represents
an absent OPTIONAL explicit attribute; no mapping removes an inherited
attribute from its required position. A record that shifts a leaf parameter
into an omitted inherited `name` position is invalid Part 21 source. Recovery of a missing leading name requires one fewer parameter than the carrier's declared arity. A present value at canonical arity retains its position even when it is not an admissible name. Closed, bounded descriptive literals retain their source bytes when their values cannot be interpreted; this does not relax required schema selection, DATA geometry values, or delimiter framing. A retained literal that breaks the Part 21 token grammar, or a typed parameter with other than one value, is charged `step/parse.noncanonical-syntax`. A retained literal that is a valid token with an integer outside the signed 64-bit range or a real outside binary64 is charged `step/parse.presentation-literal-unrepresentable`.

Entity instance names share one namespace across all DATA sections. Forward
and backward references resolve after all DATA sections are read. A reference
to an absent local instance is a structural reference error. An entity or
value occurrence declared by a REFERENCE entry is external and is not required
in the local DATA graph. A value occurrence cannot resolve to a DATA entity
instance. An unknown standard or user-defined entity name produces a named
opaque record that retains its complete token span, byte span, and links to
resolved source records.

An entity instance can name its entity by the short name that the schema
assigns to it, for example `CRTPNT` for `CARTESIAN_POINT`. The reader resolves
each short name in a simple or complex instance to its standard entity name
before it reads the parameters.

ISO 10303-21:2016 §11.2 defines a user-defined entity instance as an entity
that is not part of the EXPRESS schema named by the header. It uses the same
entity-instance syntax as a schema entity, with `USER_DEFINED_KEYWORD` in its
simple record. The meaning of the instance, including the number, data types,
and meanings of its attributes, is an agreement between the exchange partners.
Part 21 recommends defining an EXPRESS schema for such information and
encoding it in a separate DATA section when a shared schema is available.
CADIR decision: a `!` entity name and its attributes select no neutral or
source-native semantics without that agreement. The reader retains the full
record as a named opaque record, preserves links to every resolved referenced
source record, and does not create a neutral or typed native entity from the
name alone.

## 6. Header

The header contains `FILE_DESCRIPTION`, `FILE_NAME`, and `FILE_SCHEMA` in that
order. `FILE_DESCRIPTION` supplies description strings and implementation
level. `implementation_level` identifies the Part 21 edition and the
syntactical conformance class; it is not a free-standing character-set
selector. The edition-1 and edition-2 compatibility levels use the historical
direct ASCII range and escape directives. The edition-3 levels `4;1`, `4;2`,
and `4;3` use direct UTF-8 for high Unicode code points. The reader uses the
legacy ISO-8859-1 interpretation only for the malformed-source salvage
decision in §4.
`FILE_NAME` supplies name, timestamp, authors, organizations,
preprocessor version, originating system, and authorization. `FILE_SCHEMA`
supplies one or more unique schema identifier strings. The first schema is the
governing schema for schema-population conformance, EXPRESS constant entity
names, and EXPRESS constant value names. Each parameterized DATA section can
name any schema in the list.

CADIR decision: the reader locates header records by name. Missing, duplicate,
reordered, or invalid descriptive metadata produces a
`step/parse.header-metadata-noncanonical` loss and does not prevent DATA
admission. That code has strict floor Warning (CADIR §3.2), so a full strict
decode rejects the exchange. In Part 21, a unique `FILE_SCHEMA` record must contain at least one
usable identifier. Invalid entries supply no schema identity, and repeated
identifiers supply the same identity once. Schema selection uses the first
usable identifier. An unverified implementation-level declaration uses the
edition-3 class-3 grammar
and reports that choice. A header metadata loss, an unverified implementation
level, or an out-of-range schema object identifier retains every header record
as exact source-fidelity bytes under `step:file:header#<byte-offset>`.

CADIR decision: the first `FILE_DESCRIPTION`, `FILE_NAME`, and `FILE_SCHEMA`
records supply source attributes. A key names the record and its EXPRESS
attribute:

| Key                                      | Header attribute                        |
| ---------------------------------------- | --------------------------------------- |
| `file_description.description.<n>`      | `FILE_DESCRIPTION.description[n]`       |
| `file_description.implementation_level`  | `FILE_DESCRIPTION.implementation_level` |
| `file_name.name`                         | `FILE_NAME.name`                        |
| `file_name.time_stamp`                   | `FILE_NAME.time_stamp`                  |
| `file_name.author.<n>`                   | `FILE_NAME.author[n]`                   |
| `file_name.organization.<n>`             | `FILE_NAME.organization[n]`             |
| `file_name.preprocessor_version`         | `FILE_NAME.preprocessor_version`        |
| `file_name.originating_system`           | `FILE_NAME.originating_system`          |
| `file_name.authorization`                | `FILE_NAME.authorization`               |
| `file_schema.schema_identifiers.<n>`     | `FILE_SCHEMA.schema_identifiers[n]`     |

`<n>` is the zero-based position in the source list, and every list member
holding a non-blank decodable string supplies an attribute. A value is the
whole string after §4 escape decoding, with control characters left out. A
value that leaves out a control character is charged
`step/metadata.header-controls-omitted`. A
string longer than its effective length below keeps every character. A string
that is omitted, does not decode, or holds no non-whitespace character
supplies no attribute.

`FILE_DESCRIPTION` strings and every `FILE_NAME` string attribute have an
effective length of at most 256 characters. A non-empty `FILE_NAME` timestamp
uses the complete extended calendar-date and time-of-day form
`YYYY-MM-DDTHH:MM:SS`, with an optional fractional second and an optional `Z`
or signed `HH:MM` time-zone offset. A second is `00` through `59`. Hour `24`
is valid only when the minute and the second are `00`, and a fractional
second on that hour is valid only when every fraction digit is `0`. Each `FILE_SCHEMA` identifier has an
effective length of at most 1024 characters. Its schema name is an EXPRESS
`simple_id`: an ASCII letter followed by ASCII letters, digits, or underscores.
ASCII lowercase schema-name letters are converted to uppercase for schema
identity. Its optional object identifier is an ISO/IEC 8824-1 object identifier
enclosed in braces with at least two space-delimited components. A component is
a non-negative decimal number, an ASN.1 identifier, or an identifier followed
by parentheses containing a non-negative decimal number or identifier. A
numeric component has no leading zero. An ASN.1 identifier starts with a
lowercase ASCII letter, uses ASCII letters, digits, and hyphens, and has no
trailing or consecutive hyphens. A root number is `0`, `1`, or `2`. The root
component states a root number when its text is that number, or when its text
is a registered root identifier. The registered root identifiers are `itu-t`
and `ccitt` for root `0`, `iso` for root `1`, and `joint-iso-itu-t` and
`joint-iso-ccitt` for root `2`. The comparison with a registered root
identifier is exact. An ASN.1 identifier that differs from each registered root
identifier in spelling or in case states no root number. An uppercase spelling
such as `ISO` is not an ASN.1 identifier, so it has no component form. A
component in the parentheses form states the number in its parentheses, so
`iso(1)` states root `1` and `iso(standard)` states no number. When the root
number is `0` or `1`, a numeric second component is in `0..=39`. A root
component that states no root number constrains no second component. CADIR
decision: leading and trailing whitespace around an identifier is ignored for
validation, matching, and uniqueness.
CADIR decision: an object identifier component outside the range that its
position permits is a recoverable defect. A root component that states no root
number is out of range, whether its text is a number or an ASN.1 identifier.
The other out-of-range components are a negative number in any position and a
second component number above `39` under root `0` or `1`. The header parse
continues, and the header uses the schema name as it uses the name of a valid
identifier. The object identifier is not admitted: it stays invalid for a DATA
section schema name, for a `FILE_POPULATION` governing schema, and for the
AP242 edition report. The decode reports one
`metadata.schema-object-identifier-out-of-range` warning for each such
identifier. The warning names the schema and the first component in source
order that is out of range. Strict decode does not refuse this warning, because
the decode transfers the source identifier text and reports the defect.
An identifier that does not parse supplies no usable schema identity. The
unparseable forms are an invalid schema name, an unbalanced brace, fewer than
two components, a numeric component with a leading zero, and a component that
does not have one of the component forms. Duplicate identifiers define one
schema identity after string decoding, whitespace trimming, and case normalization.
The schema name in a parameterized DATA section compares with the
identifier's schema-name portion when the identifier has an object identifier.
The writer's supported schema identifiers are:

| Identifier                                                                                                   | Protocol and edition |
| ------------------------------------------------------------------------------------------------------------ | -------------------- |
| `CONFIG_CONTROL_DESIGN`                                                                                      | AP203 edition 1      |
| `AP203_CONFIGURATION_CONTROLLED_3D_DESIGN_OF_MECHANICAL_PARTS_AND_ASSEMBLIES_MIM_LF { 1 0 10303 403 2 1 2 }` | AP203 edition 2      |
| `AUTOMOTIVE_DESIGN` or `AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }`                                         | AP214                |
| `AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }`                                    | AP242 edition 1      |
| `AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }`                                    | AP242 edition 2      |
| `AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }`                                    | AP242 edition 3      |

The reader also recognizes the AP242 edition 4 identifier
`AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }` as
the read-only dialect row `step:ap242-e4`. No write target exists for edition 4
yet. The reader uses the shared Part 21 grammar and AP242 entity vocabulary;
entities introduced in edition 4 (such as tessellated B-rep shells, hybrid
B-rep representations, UUID attributes, and edition-4 PMI entities) are not yet
decoded and remain named opaque records reported with
`decode.opaque-record-preserved`. The nearest-strategy fallback for
`step:unknown` remains AP242 edition 3.

`AUTOMOTIVE_DESIGN_CC2` is the schema name of the AP214 committee draft. Its
schema identity is AP214, with or without an object identifier. The object
identifier of the committee draft is `{ 1 2 10303 214 -1 1 5 4 }`. The fifth
component is the version of the part: `-1` for the committee draft, `0` for the
draft international standard, and `1` for the first edition. CADIR decision:
the committee draft name with exactly these components is a valid schema
identifier, although `-1` is outside the range of an ISO/IEC 8824-1 component.
The name compares without case. The name with other components, and another name
with these components, follow the general component rule.

`{ 1 0 10303 442 2 1 4 }` identifies ISO/TS 10303-442:2018, the AP242 module
edition between the Edition 1 module (`442 1`) and the Edition 2 module
(`442 3`).

For the CADIR AP242 edition report, the first identifier must have the exact
long-form name and one of the exact numeric object identifiers in the table,
the edition 4 identifier `{ 1 0 10303 442 7 1 4 }`, or the ISO/TS
10303-442:2018 identifier `{ 1 0 10303 442 2 1 4 }`, which reports Edition 2.
An AP242 identifier with no object identifier, an ASN.1 named object
identifier, or another numeric object identifier reports an unspecified
edition. ASCII case differences compare equal. Later identifiers do not
override the first identifier's report.

After `FILE_SCHEMA`, the header may contain at most one `SCHEMA_POPULATION`,
zero or more `FILE_POPULATION` entities, and `SECTION_LANGUAGE` and
`SECTION_CONTEXT` entities with unique section selectors. A
`SCHEMA_POPULATION` contains one or more triples of address string, optional
timestamp string, and optional non-empty Base64 digest string. A timestamp in
this triple uses the same complete timestamp form as `FILE_NAME`. A
`FILE_POPULATION`
contains a governing schema name, a determination-method string, and either
`$` or a nonempty set of DATA section names. `SECTION_LANGUAGE` contains an
optional DATA section name and a three-letter language code. `SECTION_CONTEXT`
contains an optional DATA section name and a nonempty list of context strings.
Built-in header entities precede user-defined `!` header entities. Named
section selectors identify DATA sections. Implementation level `2;1` forbids
FILE_POPULATION, SECTION_LANGUAGE, and SECTION_CONTEXT; level `3;1` forbids
SCHEMA_POPULATION.

In a `SCHEMA_POPULATION` triple, the address is the URI of the external
exchange structure, the timestamp records when the resource was last visited,
and the digest validates the referenced file's bytes. If present, the
timestamp can establish that the referenced file has not changed relative to
its `FILE_NAME` timestamp. A digest is permitted only when the referenced
exchange structure has a signature section. These fields provide freshness and
integrity assertions; Part 21 does not define URI normalization, cache keys,
content negotiation, validators, or representation equivalence. ISO
10303-21:2016 §8.2.5 and Annex F.4.3 define these meanings. The [Part 21
edition-3 text](https://www.steptools.com/stds/step/IS_final_p21e3.html)
§§6.5.1-6.5.2 define a resource as an IETF URI and §10.2 defines the required
anchor result. For a UUID-only URI, §10.2.2 assigns the processing system the
task of finding a service that identifies the exchange structure. These rules
define the resource token and resolution result; they do not define a
transport, authentication, redirect, certificate, authorization, or freshness
procedure. Section 8.2.5 states that a later last-visited timestamp is a
freshness assertion and that a digest validates the referenced bytes; it does
not define a cache key or representation-equivalence test.

The Part 21 schema population is separate from the decoded instance graph. It
contains every entity in the local DATA sections. If `SCHEMA_POPULATION` is
present, it also contains the schema population of every listed exchange
structure. A `REFERENCE` section adds the schema populations of its referenced
exchange structures. The inclusion is transitive, and an entity occurs at most
once. A resource that does not resolve to an exchange structure contributes no
entities. This population is the conformance population; it does not import a
referenced file's numeric DATA names into the local exchange. The [Part 21
edition-3 text](https://www.steptools.com/stds/step/IS_final_p21e3.html)
§§8.2.5, 10.2, 11.2, and Annex J define this population and the distributed
exchange meaning. Annex J states that distribution changes the location of
content, not its meaning.

## 7. Edition 3 sections

ANCHOR entries bind a resource name to an in-file parameter value and may carry
ordered `{tag:value}` metadata tags. Anchor and tag values retain their source
values after resource references resolve. Anchor names are unique. Resource
values that name anchors resolve recursively before schema decoding and before
omitted inherited `name` attributes are repaired. ISO 10303-21:2016 clause 10.2
makes a circular reference invalid and gives it the value `$`. A reference in
an anchor value is circular when the anchor that it names leads back to the
anchor that holds it; each such reference is `$`, and the other parts of the
values stay. Resource references in tag values use the same recursive resolution
rules as anchor values.

CADIR decision: an ANCHOR name on a DATA entity is an external persistent
identifier. CADIR has no member for a set of these identifiers with their
scheme. The reader reports `step/metadata.anchor-name-not-transferred` once
per target entity kind, with the number of names and the first five names in
ANCHOR order. Separate names on the same entity count separately. A complex
entity has one kind formed from its partial entity names. The rule applies to
typed and opaque targets; each anchor name counts once. Resource forwarding
and literal-valued anchors keep their reference and value treatment. A STEP
to STEP conversion carries this loss in its decode report. `UUID_ATTRIBUTE`,
`V4_UUID_ATTRIBUTE`, `V5_UUID_ATTRIBUTE`, and `ID_ATTRIBUTE` keep their named
opaque record treatment.

CADIR decision: after ANCHOR values and local REFERENCE occurrences resolve,
the reader salvages a single-partial record only when its entity name is in the
reader's named-carrier set and it has no first parameter or its first resolved
parameter is neither a string nor `$`. It inserts an empty string at parameter
position zero. It does not shift complex records, non-carrier entities, or
records whose first parameter is already a string or `$`. The reader reports
this source repair as
`step/parse.noncanonical-syntax` with the containing record's byte offset; salvage
decode retains the recovered record and a full strict decode rejects the loss.

REFERENCE entries bind an external entity or value occurrence name to a resource URI. Resource names and URIs are delimited by `<` and `>`; external names use `#id` or `@id`.
Entity and value occurrence integers are unique across both prefixes, and
neither may collide with a local DATA entity instance. A URI without a
fragment resolves to `$`. A fragment-only URI whose fragment is not a UUID
resolves to the same-named local ANCHOR; a missing local anchor resolves to
`$`. A fragment-only UUID requires a resource locator or registry. A URI with
a resource path is resolved against that resource; its fragment must identify
an ANCHOR that supplies an entity for a `#id` occurrence or a value for an
`@id` occurrence. If an ANCHOR forwards another URI, resolution repeats, and a
failed or cyclic resolution produces `$`. A resource path or UUID that cannot
be obtained remains an external dependency until the caller supplies resource
access. External occurrence names do not create local DATA entity identities.
ISO 10303-21:2016 §6.5.2 requires the resource token to contain an IETF URI;
§10.2.1 makes a URI without a fragment resolve to `$`, and §§10.2.2–10.2.7
define UUID, local-anchor, and legacy numeric-fragment handling.

For a resolved external resource, the referenced `ANCHOR_ITEM` supplies one
entity or value at the local occurrence. URI forwarding repeats this lookup.
It does not copy the resource's DATA records, numeric instance names, schema
sections, units, or other records into the local exchange. Numeric instance
names are local to their exchange structure. The URI fragment and anchor name
identify the cross-resource target, and the target must satisfy the entity or
value requirement for the current `FILE_SCHEMA`. A target that is not such an
entity or value, or that cannot be resolved, has the format result `$`. The
[Part 21 edition-3 text](https://www.steptools.com/stds/step/IS_final_p21e3.html)
§§10.2.5–10.2.7 and Annex J define this single-target substitution across
distributed exchange structures.

The Part 21 distributed-exchange example uses one root `REFERENCE` occurrence
for an entity anchored in a subsidiary and allows the subsidiary to reference
an anchor in the root. The two occurrences keep their local DATA numbers; the
resource URI and anchor name carry the cross-resource identity. A composition
operation therefore resolves the URI, follows URI-valued anchors, checks the
entity or value kind, and checks that the target belongs to the selected
schema. It does not replace a target's resource-local number with the root
occurrence number.

CADIR decision: a composition graph uses three identities. A local DATA node
is `(root-resource, occurrence-kind, numeric-id)`. An external target is
`(resource-binding, occurrence-kind, anchor-name)`, where `resource-binding`
is the caller's resolver-qualified binding and carries the exact URI,
retrieved representation, and admission result. The numeric DATA id behind an
anchor is local to that resource and is not part of the target identity. A
root external occurrence is an explicit binding from its local occurrence name
to that target. Two resources that reuse a numeric id or anchor name therefore
remain different targets. Reuse of one target requires the caller to provide
the same resource binding; URI spelling, file name, numeric id, anchor name,
or byte equality alone does not unify resources.

CADIR decision: a standalone clear-text input has no implicit transport base
URI. The codec does not derive one from `FILE_NAME.name`, any other header
field, an application `DOCUMENT_REFERENCE` or `EXTERNAL_SOURCE` string, or
the process working directory. A fragment-only non-UUID is resolved against
the current exchange's ANCHOR table. A URI with a nonempty path, query, or
scheme is retained as the exact external dependency until an external resource
resolver supplies it; the codec does not open a local path or normalize that
URI against the host filesystem. Application document-reference source fields
are schema strings and remain source metadata, not Part 21 resource tokens.

For a ZIP container, Annex A.4 of the [Part 21 edition-3
text](https://www.steptools.com/stds/step/IS_final_p21e3.html) requires the
archive to contain the root member `ISO-10303.p21` and permits other members as
subsidiaries. The other package forms of §1 have the root that §1 selects. Only
the root is addressed from outside the archive; a root `ANCHOR` forwards an
external reference to an entity or value in a subsidiary. Relative addresses are
interpreted against the directory of the referencing member and cannot leave the
archive root. The codec normalizes `.` components, processes `..` only while a
parent member remains, rejects an absolute path, an empty path component, or
traversal above the root, and treats a URI scheme or network-path reference as
external. It replaces each `%XX` escape of the resulting path by its byte and
checks the member name against the archive central directory. When no member has
that name, it checks the path as written. Root ANCHOR forwarding is resolved
before this member check. A resolved URI must name an anchor with the same
fragment; the anchor item is the referenced entity or value, and a URI-valued
anchor forwards the resolution again. If the target does not meet these rules,
the Part 21 result is `$`. The root exchange decodes, and
`step/container.reference-unresolved` names each root reference whose URI
resolves to no archive member. Subsidiary members remain resources and are not
read into the root graph by the codec.

CADIR decision: ZIP composition uses the operand
`(root-occurrence, archive-binding, subsidiary-member, anchor-name,
target-exchange, target-schema, target-units, target-coordinate-context)`.
The caller first requires the exact central-directory member named by the
root-forwarded URI, then parses that member and applies its ANCHOR table. A
member-presence result is not a target result. The caller admits the operand
only when the member anchor resolves to the required entity or value and the
schema, units, and coordinate context pass the general composition checks
above. The member's numeric DATA identity remains local to the subsidiary.

CADIR decision: external resource access is an admission boundary outside the
STEP codec. The caller resolver interface is
`resolve(uri, origin, occurrence, policy) -> retrieved | unresolved | refused`.
`uri` is the exact source URI, `origin` identifies the containing exchange or
archive member, `occurrence` is the external `#id` or `@id`, and `policy`
contains the caller's scheme allowlist, redirect, size, time, authentication,
TLS, certificate, authorization, digest, and signature rules. `retrieved`
returns resource bytes and the exact URI-to-resource binding only after the
policy checks pass. `unresolved` means that lookup or UUID service discovery
did not produce bytes. `refused` means that the caller policy rejected the
request or the supplied bytes. Both failure results retain the external
dependency and supply no bytes to composition.

CADIR decision: the caller composition operand is
`(local-occurrence, exact-resource-binding, occurrence-kind, anchor-name,
target-exchange, target-schema, target-units, target-coordinate-context)`.
The caller admits the operand only after the resolver returns the exact target
resource, the target anchor resolves to the required entity or value, the
selected schema accepts that target, and the target units and coordinate
context either match the local context or have an explicit recorded
conversion. A missing anchor, wrong occurrence kind, schema mismatch, unit or
coordinate conflict without a conversion, failed trust or integrity check, or
unresolved target leaves the local occurrence external. The operand never
renumbers or imports the target exchange's DATA namespace.

The codec performs no network, filesystem, archive-download, or registry
request for an `http`, `https`, `file`, `urn`, or UUID-only URI. It retains the
exact URI and external occurrence and reports the dependency. No resolver
result enters the decoded STEP graph implicitly; a caller composition step
must validate the supplied resource and bind it explicitly.
For an edition-3 ZIP, the root exchange has the schema-population and
REFERENCE rules above. A root ANCHOR whose value is a URI can forward a root
reference to an entity or value in a subsidiary member. A caller composition
step must parse the addressed member and apply that member's ANCHOR table; a
subsidiary numeric instance name is never a root numeric identity.

CADIR decision: the STEP codec admits only the root exchange graph. It keeps
each external occurrence bound to its exact resource URI and anchor fragment;
it does not assign a subsidiary numeric instance to a root identity and does
not merge subsidiary DATA, schemas, units, or coordinate contexts. A caller
that chooses composition must provide a resolver-qualified resource binding,
verify the supplied target and its schema, and apply its trust, digest or
signature, unit, and coordinate-context policies before connecting that target
to a local occurrence. The target's schema, units, and coordinate context
remain resource-scoped; the caller must prove compatibility or apply an
explicit conversion and retain that decision. The codec has no implicit
cross-resource composition step. A missing, refused, or unverified target
remains an external dependency.

CADIR decision: the STEP codec has no external-resource cache and does not
canonicalize URI spellings. A caller cache key is
`(exact-uri-before-fragment, representation-policy, request-policy)`. The
exact URI includes its scheme, authority, path, query, and spelling; the
fragment selects an anchor after retrieval and is part of the composed target
identity, not the fetched-byte key. A caller evaluates the schema-population
timestamp as `freshness-asserted` only when it is later than the referenced
exchange's `FILE_NAME` timestamp; otherwise it is `freshness-unknown`, not a
claim that the bytes changed. A digest is `integrity-verified` only when the
referenced exchange has a signature and the supplied digest matches the bytes
using the first signature's hash algorithm. Missing or unchecked evidence is
`integrity-unknown`; a mismatch is `integrity-conflict` and refuses the
binding. A validated digest may permit byte reuse across cache keys, but the
caller retains each URI binding and target identity. URI normalization,
timestamp equality, content negotiation, or byte equality without a validated
digest does not establish representation equivalence. Different validated
digests for one cache key are a conflict, not a merge. No cache result or
retrieved bytes enter the decoded STEP graph implicitly.

ISO 10303-21:2016 §14.1 in the [Part 21 edition-3
text](https://www.steptools.com/stds/step/IS_final_p21e3.html) defines each
signature as CMS for external content and requires the CMS structure to be
encoded as Base64. [RFC 5652](https://www.rfc-editor.org/rfc/rfc5652) §§5.4–5.6
defines the digest input, signed-attribute input, signature comparison, and
recipient public-key input. [RFC 5280](https://www.rfc-editor.org/rfc/rfc5280)
§§6.1 and 6.3 define certificate-path and revocation inputs. The digest and
signature algorithm identifiers and their parameters are CMS fields; Part 21
supplies no separate method or parameter field. CADIR decision: the parser
checks the CMS envelope, detached-content form, algorithm-identifier shape,
signer identifier, signer-info field order, and signature-value shape, then
retains the decoded bytes. It does not execute the RFC digest, signed-attribute,
signature, key, certificate-path, validity-time, revocation, or authorization
checks and does not infer an algorithm or verification parameter from Part 21
delimiters or Base64 text.

CADIR decision: the STEP codec admits only the root member's exchange graph
into CADIR. It checks that each root REFERENCE binding that resolves to an
internal member, including a binding forwarded through a root ANCHOR, names an
archive member. It records the binding as an external dependency and
decode-report note. It does not open subsidiary members or merge their DATA
namespaces, schemas, units, or identities into the root graph. Subsidiary bytes
remain archive resources.
Each SIGNATURE section follows the exchange terminator. Its content is a
detached CMS `SignedData` object as defined by RFC 5652, encoded as one RFC
4648 Base64 token. RFC 5652 encodes CMS values with BER; signed attributes,
when present, use DER even when the surrounding CMS value uses BER. The
detached `SignedData.encapContentInfo` carries its content-type identifier and
omits `eContent`. `SignerInfo.signature` is an OCTET STRING; signer identity,
algorithm identifiers and parameters, signed or unsigned attributes, and
optional certificates and revocation information are CMS fields. They are not
additional Part 21 fields. The section has one `SIGNATURE;` token, one
Base64 content token, and one `ENDSEC;` token. Space, print-control directives,
and comments may separate these tokens. ASCII control octets are ignored,
including inside the Base64 token. The section boundary is the first
token-boundary `ENDSEC;` after its `SIGNATURE;` token. `ENDSEC;` text inside a
comment or inside the Base64 token is content, not a section boundary.
Multiple sections are retained in source order and may be adjacent. ISO
10303-21:2016 §14.1 defines the CMS message-digest input as the source
characters in Table 1's alphabet. The signed byte range starts at the `I` in
`ISO-10303-21;` and ends immediately before the `S` in that section's
`SIGNATURE;` token. ASCII control octets are omitted from the range because
§5.2 requires them to be ignored; spaces, comments, and print-control
directives remain because their graphic characters are in the Table 1
alphabet. A later section therefore also authenticates every earlier complete
signature section and the alphabet bytes between it and the later
`SIGNATURE;` token. The reader retains both the complete source span and the
decoded CMS payload.

At the CADIR boundary, one verifier input is the tuple
`(cms_der, detached_content, signature_policy)`. `cms_der` is the decoded CMS
payload. `detached_content` is the exact Table 1 alphabet projection of the
`signed` source range. `signature_policy` supplies signer selection, trust
anchors, certificate-path rules, key-usage and authorization rules, validation
time, and revocation evidence. The verifier interface returns exactly one of
`valid`, `invalid`, or `indeterminate`; structural parser refusal is not a
verification result.

For one signer, a verifier returns `valid` only after it computes the digest
over `detached_content`; when `SignerInfo.signedAttrs` is present, verifies the
DER signed-attribute input, the `messageDigest` attribute against that content
digest, and the `content-type` attribute against
`encapContentInfo.eContentType`; verifies the CMS `signature` OCTET STRING with
the `signatureAlgorithm` identifier and the selected signer public key; and
applies `signature_policy`. It returns `invalid` when a cryptographic check or
an explicitly required policy check fails. It returns `indeterminate` when the
CMS is structurally admitted but required content, key, certificate,
certificate-path, trust anchor, validation time, revocation evidence, or
authorization evidence is unavailable. RFC 5652 §5.6 leaves public-key
selection, certification-path validation, and other external context to the
recipient; RFC 5280 §6 makes the trust anchor, validation time, and revocation
inputs caller inputs. The absence of a caller verifier or required policy is
therefore `indeterminate`, never `valid`.

The verification result is caller-owned metadata keyed by the retained
`step:file:signature#n` identity. It is not a neutral CADIR field and the STEP
codec does not invent or select it. The caller retains the result with the
policy and evidence that produced it; the codec retains the complete source
signature and decoded CMS for every result, including `invalid` and
`indeterminate`.

A CMS `SignedData` may contain several `SignerInfo` values. CADIR decision: the
signature policy must name the required signer set. A policy that requires all
listed signers returns `invalid` when any required signer fails and
`indeterminate` when any required signer lacks evidence; it returns `valid`
only when every required signer passes. A policy that accepts one signer may
return `valid` when one accepted signer passes, but an unselected signer does
not silently become a CADIR assertion. The STEP codec does not select or
aggregate signers.

CADIR decision: the STEP codec performs structural admission only, retains the
source span and decoded CMS during parsing, carries the complete SIGNATURE
section as the opaque `step:file:signature#n` source-fidelity record, and emits
no cryptographic result. A downstream verifier obtains the tuple above from
the retained source and original exchange bytes and reports one result per
SIGNATURE section.

DATA sections are optional in edition 3. One unnamed DATA section requires one
FILE_SCHEMA identifier. If a DATA section has parameters, they contain a
decoded unique section name and one governing schema name listed in
FILE_SCHEMA. Multiple DATA sections require parameters on every section. All
DATA sections share the entity-instance namespace.

## 8. Entity-layer invariants

### Entity identity, references, and given-up records

All STEP aggregate indices are one-based. Entity references preserve identity,
and CADIR keeps one carrier for each referenced entity. `$` denotes an omitted
optional value. `*` denotes a derived attribute. An empty aggregate uses an
empty list. Select and typed-parameter wrappers remain available to schema
accessors.

A DATA statement ends at a semicolon outside a quoted literal, resource token,
or comment. DATA instance names are nonzero and unique across all DATA
sections. A reference denotes a DATA instance or a REFERENCE binding.
An open literal or comment provides no continuation boundary.

CADIR decision: the first statement of a repeated instance name, in file
order across all DATA sections, is the instance, and every reference by the
name resolves to it (CADIR §2.2). Each later statement of the name is read
and not stated. A copy that states the same entity names and parameters as a
first statement that stands drops nothing, and its exact source is retained.
It is charged one `step/parse.record-omitted` loss that names the instance
name and gives the copy's byte span. That code has strict floor Warning
(CADIR §3.2), so a full strict decode rejects the exchange. Each other copy is given up as a
`data_record` part over its exact source with `record.unreadable` (CADIR
§3.3), and the give-up names the instance name and gives the copy's byte
span.
Where the first statement is unreadable, it is given up as its own part, and
the records that need it drop with it. No later statement of the name stands
in its place: each later readable statement is given up as its own part. A
later unreadable statement is given up as its own part, and the first
statement stands. The repetition gives up neither the file nor the DATA
section.

CADIR decision: a DATA statement with a reference that names no instance and
no REFERENCE binding, or with a resource value that names no anchor outside
its name attribute, is given up as a `data_record` part over its exact
source with `record.unreadable`. Each entry of an ANCHOR or REFERENCE section
is a part of its own, up to its semicolon: an entry that breaks the grammar,
and an anchor that names no stated instance or value, are given up as an
`anchor_record` or `reference_record` part with `record.unreadable`. The
first entry of a repeated anchor name or reference integer stands, and a copy
of it is left out or given up as a repeated DATA statement is. A REFERENCE
entry whose integer names a DATA instance is given up, and the instance
stands. A value instance, an EXPRESS constant, and an ANCHOR, REFERENCE, or
SIGNATURE section at an implementation level that forbids it are read as in
`4;3`, and each kind charges one `step/parse.implementation-level-unverified`
loss. An ANCHOR or DATA item whose expansion
exceeds its bound is given up as an `anchor_record` or `data_record` part
with `record.undecoded`. An item that names an omitted
anchor drops with the part of that anchor.
An anchor or record that needs a given-up statement drops with that part, and
its exact source is retained as an omitted statement. The part names each
dropped statement by the id of its omitted statement
(`step:file:omitted#<offset>`). A record that names a given-up statement only as an entry
of an unordered aggregate loses that entry. A DATA instance that the reader
cannot decode is given up as a `data_record` part over its statement. The
part keeps the digest only where the document keeps the exact source of the
instance as an opaque record. A record that the reader drops only because it
needs a given-up or dropped instance drops with that instance. An instance
that is a value of no record, such as a `VECTOR` or a placement, keeps its
exact source as an opaque record, and the give-up names no record for it.

CADIR decision: each give-up charges one loss (CADIR §3.3), and the reader
charges no `step/` loss for the lost record. A statement that breaks the
Part 21 grammar, and a record that holds a value its type forbids, give up
with `record.unreadable`. An integer outside the signed 64-bit range, a real
outside the finite binary64 range, and an instance name outside the unsigned
64-bit range are valid Part 21 tokens that the reader holds no value for:
their statement gives up with `record.undecoded`. A statement that passes a
resource ceiling of the caller (`ResourceLimit` with `scope: Part`) gives up
with `record.undecoded`. A record of a form that the reader holds no reading
for, and a record whose cause the reader cannot identify, give up with
`record.undecoded`. A curve or a surface that no decoded pcurve holds and that
references a two-dimensional point, direction, vector, or placement is such a
form. A record that drops because it needs an instance that the
decode holds as no record gives up with `record.undecoded`.

When the reader gives up a topology root, the base shell of each shell of the
root and each face of that base shell drop with the root. The give-up names
each by the id that the root mints for it: the shell id
(`step:data:shell#N`, or `step:data:shell#N-root-R` where the document has
more than one distinct root) and the face id with its shell and root scope.
An oriented shell mints no record of its own. A shell that another root
builds, and a face that another root holds, stay in the document. A carrier
that keeps the face instance as its source object stays in the document. A
`STYLED_ITEM` binding whose target drops with the root drops with that
target. When the reader gives up an
`EDGE_BASED_WIREFRAME_MODEL` or a `SHELL_BASED_WIREFRAME_MODEL` because none
of its members commits, each member drops with the model. The give-up names
each member by the shell id that the model mints for it. A root or a model
that commits a body keeps it. A connected edge set or a shell that it omits
gives up alone where no other model or root builds it. The give-up text names
the carrier that does not resolve or the reason the commit refuses the
member. A topology root, a wireframe model, and their members give up with
`record.undecoded`. A topology root that commits no body drops with the
record its first failing member needs, and has no charge of its own (CADIR
§3.3), where that record is a given-up or dropped instance and the commit
rejects none of the root's shells.

### Units, uncertainty, and representation context

Length values convert to millimetres. Plane-angle values convert to radians.
`PLANE_ANGLE_MEASURE_WITH_UNIT` requires a `PLANE_ANGLE_UNIT`, and all
dimensional exponents of `PLANE_ANGLE_UNIT` are zero. An `SI_UNIT` has an
optional `prefix`; the prefix is the ratio to its `name`, and omitted prefix
has ratio one. A plane-angle SI unit names `RADIAN`. A
`CONVERSION_BASED_UNIT` multiplies its conversion-factor value by the
recursively resolved unit component, so a plane-angle conversion chain ends
at the radian SI unit and includes its SI prefix and every conversion factor.
Conversion-based units form an acyclic chain that ends in a dimensional base
unit.

The `DIMENSIONAL_EXPONENTS` that a `NAMED_UNIT` references states the exponents
of length, mass, time, electric current, thermodynamic temperature, amount of
substance and luminous intensity, in this order. The kind of the unit fixes
them: a length unit has 1 for length and a plane angle unit has only zeros. The
record is read when its exponents are those of the kind of every unit that
references it. It stays an opaque record when it differs from one of them or
when the unit has no kind with known exponents.

CADIR decision: a plane-angle `CONVERSION_BASED_UNIT` whose name is `degree`,
compared after trimming and without case, is exactly π/180 radian, and every
angle of the exchange reads it so. A stated factor that differs from π/180 by
more than 5·10⁻¹¹ radian produces one `geometry.angle-unit-factor-corrected`
loss for the unit record, with the stated factor and π/180. The bound is half
a unit in the ninth significant digit of π/180, so π/180 rounded to nine or
more digits, such as `0.0174532925`, agrees with π/180. The bound lies far
below the error of the `1/57.3` approximation, about 1.3·10⁻⁶ radian.

An ISO 10303-227 plant item states its end-to-end length as a
`MEASURE_WITH_UNIT` item named `end to end length` of a
`SHAPE_DIMENSION_REPRESENTATION`. A `DIMENSIONAL_CHARACTERISTIC_REPRESENTATION`
relates that representation to a `DIMENSIONAL_LOCATION` between two
`PLANT_ITEM_CONNECTOR`s. A `PROPERTY_DEFINITION` of each connector carries a
representation whose `CARTESIAN_POINT` named `connect point` is the connector's
point. The connector's `of_shape` is the plant item's
`PRODUCT_DEFINITION_SHAPE`, and the shape representation of that shape states
the geometry context in whose length unit the connect points lie.

CADIR decision: for each such length with one connect point at each
connector, the reader takes the ratio of the length, in millimetres by its own
unit, to the connect-point distance, in millimetres by the geometry context's
declared unit. When the median ratio of a context lies beyond a factor of 1.1
from one, and at least three quarters of the context's ratios lie within 10⁻⁶
of the median, relative to it, the decode reports one
`geometry.length-unit-contradicted` loss for the context. The loss names the
context, its declared length unit and scale, the implied scale (the declared
scale times the median ratio), and the count of agreeing lengths out of the
compared lengths. The decode keeps the declared unit. The factor 1.1 lies far
below the 2.54 between the closest common length units, and the 10⁻⁶ bound
lies far above the single-precision step of plant coordinates.

ISO 10303-43
defines uncertainty at three scopes. `GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT`
applies to representations that share its context,
`UNCERTAINTY_ASSIGNED_REPRESENTATION` applies to the items collected by one
representation, and `qualified_representation_item` from ISO 10303-45 applies
to one item. The precedence is item uncertainty, then representation
uncertainty, then global-context uncertainty. An
`UNCERTAINTY_MEASURE_WITH_UNIT` applies only to items using the measure type
of its value component, and its numeric value is positive. Representation
uncertainty is a linear tolerance measured in the representation's length
unit. Each representation's `GLOBAL_UNIT_ASSIGNED_CONTEXT` supplies the
length and plane-angle scales for that representation and its reachable
representation-item closure. ISO 10303-43 associates a representation context
with each direct item root and every indirectly referenced `representation_item`
or `founded_item` in its graph. A generic `REPRESENTATION_RELATIONSHIP`
relates representations but does not make one representation part of the
other. `REPRESENTATION_MAP` and `MAPPED_ITEM` make the mapped representation
part of the containing representation: source items retain the mapped
representation's context, while the mapped item and its mapping target graph
use the containing representation's context. A
`PARAMETRIC_REPRESENTATION_CONTEXT` makes length units dimensionless; pcurve
definition values use that parametric context, and surface-chart conversion
uses the support surface's parameterization. ISO 10303-41
defines `GLOBAL_UNIT_ASSIGNED_CONTEXT` as a `representation_context`; its
`units` apply in that context, and each unit in its SET is a different kind.
ISO 10303-41 defines `SHAPE_DEFINITION_REPRESENTATION` as the association of a
shape representation with a `PRODUCT_DEFINITION_SHAPE`. Its
`SHAPE_REPRESENTATION_RELATIONSHIP` is a shape-qualified subtype of
`REPRESENTATION_RELATIONSHIP`; its endpoints identify the two related
representations. A plain `REPRESENTATION_RELATIONSHIP` does not make one
representation part of the other.
ISO 10303-42 requires every `geometric_representation_item` to be founded in
a `geometric_representation_context` and assigns length and plane-angle units
globally within that context. ISO 10303-43 requires a
`value_representation_item` to be used in a representation whose context is a
`GLOBAL_UNIT_ASSIGNED_CONTEXT`; a value item used in multiple representations
must receive the same unit. The format defines no document-wide unit
occurrence or precedence between independent contexts.

CADIR decision: a unit-owning representation reaches geometry through the
`item` of `STYLED_ITEM`, `OVER_RIDING_STYLED_ITEM`, and
`CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM`. This includes a
`DRAUGHTING_MODEL` with a `REPRESENTATION` partial. Presentation representation
types contribute styles; unit candidates come from the unit-owning
representations that reach the geometry. When the exchange contains at least one
unit-owning representation context, contexts referenced only by presentation or
style representations are excluded from document length-unit, plane-angle-unit,
and linear-uncertainty resolution.

CADIR decision: a carrier used by several representation contexts receives a
per-carrier scale only when all length or plane-angle scales for that carrier
agree. A conflict does not select a context or source occurrence; the carrier
uses the document fallback scale and produces a geometry loss. A value without
a usable representation unit context receives a fallback only when every
global unit context containing that dimension resolves to one equal scale,
with all dimension-unit occurrences in each such context agreeing. If no
context supplies the dimension, every unit record for that dimension must
resolve to the same scale. This fallback is salvage for an unscoped value,
not STEP unit ownership. It does not identify or select a unit occurrence,
and entity-id or source order never selects the scale. When the exchange states no
`LENGTH_UNIT` in any context or unscoped record, unscoped coordinates remain
unscaled with an assumed `millimeter` default (`factor_to_mm: 1.0`), and the
reader reports a `geometry.document-length-unit-assumed` warning. When the
exchange states no `PLANE_ANGLE_UNIT` in any context or unscoped record, angles
remain unscaled with an assumed radian default, and the reader reports a
`geometry.document-angle-unit-assumed` warning. An exchange whose DATA sections
hold no instance states no length and no angle, so the reader reports neither
warning nor `geometry.document-angle-unit-unresolved` for it. When at least
one declared or unscoped `LENGTH_UNIT` fails to resolve or contexts state
conflicting length scales, unscoped values remain unscaled (`millimeter`
default, `factor_to_mm: 1.0`) and the reader reports a
`geometry.document-length-unit-unresolved` error with source provenance when a
single unit or context record identifies the failure.

When native retention is enabled, the `step` native `length_units` arena
holds `step:file:length-unit#document`, which states `status` (`declared`,
`unspecified`, `unresolved`, or `conflicting`), `factor_to_mm`, `assumed_default`
(`millimeter` when unscaled), `declared` (for SI `unit` and optional `prefix`,
or for conversion-based `name`, `conversion_factor`, `reference_unit`, and
effective `factor_to_mm`), per-context `contexts`, and any `unscoped_units`.
When every shape representation of an explicit `PRODUCT_DEFINITION` resolves to
one neutral length unit symbol, that `ProductDefinition.units` states the
length symbol and any agreeing plane-angle symbol. On export, the STEP writer
always writes `SI_UNIT(.MILLI.,.METRE.)`, so it marks `step/length_units` as
`Regenerated` when the retained record is a declared SI millimetre unit and
drops any other length-unit record.
ISO 10303-43 scopes each uncertainty measure to the representation context that
assigns it. It defines no document-wide uncertainty aggregate.
CADIR decision: `Tolerances.linear` is the document projection of the
per-context linear uncertainties. Each `GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT`
contributes candidates from its own measures. The measure whose `name` is
`distance_accuracy_value` (case-insensitive) is the only contribution of that
context when exactly one such measure exists; otherwise the context contributes
each of its resolvable length measures. This name is a CADIR convention, not a
STEP precedence rule. Only resolvable positive length measures are candidates.
Angular measures do not compete with length measures. The optional description
does not participate in name selection, and source order never selects a
candidate. The projection removes duplicate candidates by exact numeric
equality, and no tolerance window applies to that comparison. One distinct
value becomes `Tolerances.linear`; equal values from different contexts agree
and are not ambiguous. More than one distinct value keeps the default linear
tolerance. No candidate with an unresolved measure produces
`geometry.uncertainty-length-unresolved`. An empty candidate set leaves the
default without a selection.
CADIR decision: the uncertainty of a context is the largest of its candidates.
A body belongs to a context when a representation in that context lists the
body's topology root as an item, or is itself that root. Each face, edge, and
vertex of the body takes the uncertainty of that context as its `tolerance`;
an entity of bodies in several contexts takes the largest. An entity keeps a
larger `tolerance` it already carries. A `tolerance` equal to
`Tolerances.linear` is omitted, and a context without a resolvable candidate
gives its entities no `tolerance`. When more than one distinct value exists, a
value is carried when it is the value some body keeps; a value that a body
under several contexts gives up for a larger one is not carried. One
`geometry.uncertainty-length-ambiguous` note follows when a value is not
carried or a measure is unresolved. That note names each distinct candidate
value, the kept default, and each value that is not carried.
Representation-scoped and qualified-item uncertainties remain retained as
source-native records because one document baseline cannot encode their scopes;
they do not replace `Tolerances.linear`.
Geometric-consistency checks use the selected document tolerance as their
baseline. Entity and solved-carrier tolerances can widen that baseline.

### Surfaces, curves, and placements

ISO 10303-42 defines `CONICAL_SURFACE` with a nonnegative `radius`, so zero
reference radius at the placement origin is in the domain. Its `WR2` holds
`semi_angle` in the open interval between zero and `pi/2`.

CADIR decision: the reader admits any finite half-angle and converts it from
the representation's plane-angle unit to radians. The half-angle keeps its
value and sign: `abs(semi_angle)` names a different surface, because the
cross-section radius at axial distance `v` is `radius + v tan(semi_angle)`,
and `(abs(semi_angle), -axis)` holds the same locus under the parameter change
`(u, v) -> (-u, -v)`, which moves the chart that pcurves are written against.

CADIR export decision: a zero half-angle cone is the cylinder over its
cross-section, which `WR2` keeps out of `CONICAL_SURFACE`. The writer emits a
circular section as `CYLINDRICAL_SURFACE` and an elliptical section as a
`SURFACE_OF_LINEAR_EXTRUSION` of an `ELLIPSE` on the cone's placement, swept by
a unit `VECTOR` along the axis. Both keep the cone's `(u, v)` chart. The
section radius `radius + v tan(half_angle)` repeats with period `pi` in the
half-angle, so a half-angle `θ` states the same surface as `θ - k pi` in
`[-pi/2, pi/2]`, in the same chart. A half-angle in `(pi/2, pi)` is written as
the `CONICAL_SURFACE` with semi-angle `pi - θ` over the reversed axis, at
`(-u, -v)`; the faces keep their edges, and their pcurves are written in that
chart. A reduced half-angle of `0` is the zero half-angle cone above. A zero
half-angle cone whose section has a zero semi-axis, and a cone whose reduced
half-angle magnitude is `pi/2`, have no STEP surface: each face on the cone is
left out with `geometry.unknown-surface-face-omitted`, the cone with
`geometry.carrier-not-written`, and the rest of the file is written.

A cone whose half-angle is not zero and whose section ratio is not one is an
elliptical cone, and `CONICAL_SURFACE` states a circular section. The writer
emits the exact surface as a rational `B_SPLINE_SURFACE_WITH_KNOTS`. The
closed `u` direction is four quarter arcs of the section ellipse: nine
control points at the section angle of the first pole and at each half
quarter turn from it, every second one the corner beyond the ellipse at
`sqrt(2)` times the section radius with weight `sqrt(1/2)`, and the full knot
vector in radians: the section angle `start` of the first pole three times,
then `start + π/2`, `start + π`, and `start + 3π/2` twice each, and
`start + 2π` three times.
The `v` direction is one span of degree one from the lowest to the highest
height over the axis. Every control point is a section at one of the two
heights, and the section radius is affine in the height, so the net is the
surface exactly as a point set. `v` stays the height over the axis. The `u`
parameter runs over the four quarter arcs and is not the section angle, so
the pcurves a face stores in the cone's chart are not written for a net
surface or for a surface written over the net: the writer omits them with
`pcurve.on-elliptical-cone-net`, and the face boundary stays exact through the
3D edge curves. A `RECTANGULAR_TRIMMED_SURFACE` over the net states the `u`
parameters of its two section angles, and its heights end where the net ends.
The net is a B-spline, over which ISO 10303-42 admits only a trim whose values
run in the direction that `usense` states, so the net starts outside every part
that such a trim keeps. Where parts of one cone leave no such start, the writer
states the net without the trim that passes over its start and reports
`geometry.procedural-reduced-to-carrier`.
The heights cover the vertices, sample points and spline poles of each edge of
every face on the cone and on a surface constructed over it. The writer takes
the points of a face on a replica back through the transformation, and widens
the heights by the distance of an offset. A part of the cone without edges gives
its own range of heights. Each end is widened by a quarter of the span and by a
thousandth of the section radius, and stopped halfway between its face and the
apex, or at the apex itself when the face reaches it. The first pole
keeps clear of the ellipse's axes and of the face vertices. The written
normal of the net is `du x dv`; it opposes the cone's normal on a span that
lies beyond the apex.

A cone under a placement, and a span that crosses the apex where the section
radius changes sign, state no net: the writer emits the circular
`CONICAL_SURFACE` with `geometry.elliptical-cone-reduced`.

ISO 10303-42 admits one or two members in the `associated_geometry` of a
`SURFACE_CURVE`. Where three or more pcurves belong to one edge record, as at an
edge of three faces of a sheet, the writer states the first two and reports the
others with `pcurve.beyond-two`.

A carrier that only constructs other geometry is not a shape loss when the file
holds that geometry. The writer charges
`geometry.construction-carrier-not-written` at Info, in place of
`geometry.carrier-not-written`, for a carrier that is not written and that is
named only by procedural curves, by procedural surfaces, or as the local curve
of coedges, in any combination. Each such coedge has its edge written on the
edge's curve. Each such procedural curve or surface has one owning carrier, and
that owner is one of these:

- a written curve, except one that has no STEP-supported solved carrier and is
  written as a fit of its construction;
- a surface written as a STEP construction or from its solved carrier, which a
  written face or geometric set uses, directly or as the support of a written
  construction;
- a carrier that the file does not hold and that is construction-only by this
  rule.

A surface or curve written as a fit of its construction does not make its
inputs construction-only. A carrier that a face, an edge, a vertex, a pcurve or
a composite curve names keeps `geometry.carrier-not-written`, as does a carrier
that the source states as independent geometry.

A NURBS `closed` or `periodic` field uses the STEP LOGICAL domain.
TRUE and FALSE encode the property state. UNKNOWN is a valid LOGICAL value.
A `POLYLINE` with `n` points is the degree-one NURBS with those points as
control points and a clamped piecewise-linear knot vector. `UNIFORM_CURVE`,
`QUASI_UNIFORM_CURVE`, `BEZIER_CURVE`, and the corresponding surface entities
use default knot vectors with `control_count + degree + 1` entries in each
parameter direction. Uniform values are consecutive integers starting at
`-degree`, with multiplicity one. Quasi-uniform values start at zero, repeat
each endpoint `degree + 1` times, and repeat each interior value once. Bezier
values have endpoint multiplicity `degree + 1`, interior multiplicity `degree`,
and a control count that forms an integral number of degree-sized spans.
ISO 10303-42 admits a multiplicity of `degree + 1` at the two end knots only and
of at most `degree` at an interior knot. The writer states an interior join of
multiplicity `degree + 1` between two poles at one place, or between two such
rows or columns of poles, as the first pole and the multiplicity `degree`. Poles
are at one place within 0.01 mm, and within `1e-9` in a parameter plane. Two
such poles with weights in one ratio scale the weights of all poles after the
join by that ratio. At an end knot the writer leaves out the poles that belong to
no span. Weights that depart from one ratio
by a share count as a distance of twice that share of the extent of the poles. A
curve, a surface or a pcurve with an interior join of poles further apart, or
with a weight that is not positive, has no STEP record: the writer leaves the
carrier out and reports it. Such a join parts the carrier in pieces, and each
piece has a record. An edge, a face or a pcurve use that lies on one piece is
written over that piece, with the parameters of the carrier. The writer finds
the piece of a face from the pcurves of its bounds, or else from points of its
edges. An edge or a face that passes over the join is left out.
Complex `B_SPLINE_CURVE` and `B_SPLINE_SURFACE` records use the same defaults
when one of these subtype leaves is present. Rational weight aggregates have
the same shape as their control-point aggregates.

ISO 10303-42:2021 §§4.5.72 and 4.5.73 define a B-spline surface as a tensor
product. `control_points_list` is a non-empty outer LIST of non-empty inner
LISTs. `u_upper` is the outer-list size minus one, `v_upper` is the first
inner-list size minus one, and the derived control-point array has one point
for every `(u,v)` pair. The full knot array in each direction has
`control_count + degree + 1` values and is non-decreasing. A
`RATIONAL_B_SPLINE_SURFACE` has a weight grid with the same two dimensions as
the control-point grid; each weight is positive. The STEP surface population
therefore cannot represent a missing pole, an extra pole, a ragged row, or a
weight grid with another shape.

CADIR decision: a `NurbsSurface` stores its rectangular control grid in
u-major order, with exactly `u_count * v_count` finite points. Its optional
weights have the same cardinality and contain finite positive values. The two
knot vectors have `count + degree + 1` finite non-decreasing values, and each
count is greater than its degree. The STEP writer emits the grid as the
u-major nested `control_points_list` and emits every pole and weight directly;
it never substitutes a point or weight for a missing vector element. An
invalid surface carrier is omitted and reports
`geometry.carrier-not-written`; strict export rejects that loss before writing
the header. This is a CADIR export-admission rule for malformed neutral input;
it does not assign a STEP meaning to a missing pole.

The AP203 edition 2, AP214, and AP242 simple-instance parameter sequence for
`CARTESIAN_TRANSFORMATION_OPERATOR_2D` is `representation_item.name`,
`functionally_defined_transformation.name`,
`functionally_defined_transformation.description`, `axis1`, `axis2`,
`local_origin`, and `scale`. The first two attributes are labels; description
is optional text. `CARTESIAN_TRANSFORMATION_OPERATOR_3D` adds `axis3` after
`scale`. The simple instances therefore have seven and eight parameters,
respectively. The two inherited name attributes occupy separate positions.
AP203 edition 1 has no `CARTESIAN_TRANSFORMATION_OPERATOR_2D` subtype. Its
non-abstract `CARTESIAN_TRANSFORMATION_OPERATOR` carries the same seven
parameters and supplies a two-dimensional replica transform when its origin
and axes are two-dimensional. Its inherited transformation description is
required text; an empty string is valid.

`CARTESIAN_TRANSFORMATION_OPERATOR_3D` stores a required local origin and
optional axis1, axis2, axis3, and scale attributes. Its transformation matrix
columns are normalized and orthogonal: axis3 defaults to +Z, axis1 is projected
onto the plane normal to axis3, and axis2 determines the sense of the projected
second axis. The 2D operator derives a perpendicular second axis from axis1 and
uses axis2 only to select its sense. Omitted scale is 1.

ISO 10303-42 `build_axes` forms the normalized placement axes from the axis and
reference direction. The axis defaults to +Z. `first_proj_axis` projects the
reference direction onto the plane normal to that axis. If the reference
direction is omitted, the projected direction is +X, except that an axis equal
to +X or -X selects +Y before projection. The second placement axis is the
normalized cross product of the placement axis and the projected reference.
The same rule applies to the default axis1 of
`CARTESIAN_TRANSFORMATION_OPERATOR_3D`. A supplied reference direction that
is parallel or anti-parallel to the placement axis violates `WR4`; it is not a
valid default case.

CADIR decision: the STEP reader classifies a normalized axis with
`abs(axis.x) >= 1 - 1e-12` as the +X/-X default case. This tolerance handles
numeric direction records and applies only to STEP placement and transformation
construction. If a supplied reference is non-parallel, the reader projects
that reference without applying the default-axis tolerance. If a supplied
reference is parallel or anti-parallel, the reader reports
`step/geometry.placement-reference-inferred` and uses the projected default
reference. That code has strict floor Warning (CADIR §3.2), so a full strict
decode rejects the record. This STEP-local salvage does not change neutral
transform or chart semantics.

ISO 10303-42 defines `ELLIPSE` with positive `semi_axis_1` and
`semi_axis_2`. `semi_axis_1` lies in placement `p[1]` and `semi_axis_2` lies
in placement `p[2]`. Its source parameter is
`λ(u) = C + R1 cos(u) p[1] + R2 sin(u) p[2]`, where `R1` and `R2` are the
two stored semiaxes. The format does not require `R1 >= R2`; the parameter is
an angular parameter in the active plane-angle unit.

CADIR decision: the IR stores the longer semiaxis as `major_radius` and its
direction as `major_direction`. If `R1 >= R2`, `major_direction` is `p[1]`
and the canonical parameter is `v = u`. If `R1 < R2`, `major_direction` is
`p[2] = axis × p[1]`, `minor_radius` is `R1`, and the canonical parameter is
`v = u - π/2`. Numeric `TRIMMED_CURVE` selectors apply this phase after
angular-unit conversion. Cartesian selectors invert the canonical carrier and
therefore apply no phase. Curve replicas and spatial offsets inherit the
phase; the source STEP record is unchanged. A trimmed ellipse runs on its local
parameter, so a trim nested on it applies no phase.

ISO 10303-42 defines the point of an `OFFSET_CURVE_3D` as
`C(t) + d (V × T) / |V × T|`, where `C(t)` is the basis curve, `T` its tangent,
`V` the `ref_direction` and `d` the signed `distance`. The offset curve has the
parameter of its basis curve.

CADIR decision: the offset of a line is a line, and the offset of a circle about
`V` is a circle about the same axis whose radius is smaller by `d` where `V`
points along the axis and larger by `d` where it points against it. An offset by
zero is its basis curve. The IR stores that carrier.

CADIR decision: the offset of any other basis keeps its rule, and has as solved
carrier a cubic B-spline with the parameter of the basis, fitted within a share
of the linear tolerance of the document. The construction states the distance
that the fit reached. The fit follows the full turn of an ellipse and the knot
domain of a spline, and divides each span of the spline until it meets the
tolerance. There is no solved carrier when the basis has no bounded domain (a
parabola or a hyperbola), when the offset jumps at a corner of the basis, or when
the work for the fits of the file is spent, which adds a `step/decode.warning`
loss. The offset is then evaluated through its basis curve, and a
`CURVE_REPLICA` or a `TRIMMED_CURVE` of it is too. A trim of it takes its
parameter selects, because a Cartesian select needs a solved carrier.

ISO 10303-42 defines `TRIMMED_CURVE` as a selected portion of an unchanged
basis curve. Trim selects are parameter values, Cartesian points, or both.
`master_representation` has the type `trimming_preference`, which states the
preferred way of trimming where the trimming is multiply defined. A trim that
states one form is therefore defined by that form under each value of the
attribute. Only `.CARTESIAN.` prefers a Cartesian select; `.PARAMETER.`,
`.UNSPECIFIED.`, and an absent value prefer a parameter select. CADIR decision: `decode.warning` names a stated preference for an
absent form. A preferred form that gives no parameter of the basis leaves the
trim to the other form, and an absent `master_representation` is read as
`UNSPECIFIED`; `geometry.trim-selector-assumed` reports both. A trimmed curve in a
parameter space follows the same rules, and its Cartesian selects are read on a
line, a circle or an ellipse.
Cartesian selects on lines, circles, and ellipses resolve through the basis
curve's parameterization. Its local parameter domain is the directed trim
interval measured from the first select. For basis parameter `t` and trim
parameters `t1` and `t2`, the local parameter is `s = t - t1` for a TRUE sense
and `s = t1 - t` for a FALSE sense. On a cyclic basis, the forward directed
branch increases the second select by one period when it is below the first;
the reversed directed branch increases the first select by one period when it
is below the second. The domain is `0..abs(t2-t1)` after that branch
adjustment. A `TRIMMED_CURVE` whose basis is a `TRIMMED_CURVE` states its
parameter selects on the local parameter `s` of that basis. The stored sense
maps local parameters in the increasing or decreasing parent direction. These
rules hold for the two-dimensional curve of a `PCURVE` too. A trimmed pcurve in
CADIR keeps the parameter of its own basis, so the reader and the writer add the
first select of each trim that its basis passes through. The selects are in the
active plane-angle unit where that chain ends in a circle or an ellipse. A
`CURVE_REPLICA` retains the complete parent relation, including a trim, and
inherits the parent's parameter range and parameterization; its transformation
changes model-space location and dimensions only. Deferred curve dependencies
resolve by graph fixpoint, including forward and nested replicas. Composite-
curve segments retain order, same-sense, transition continuity, and carrier
identity. A curve construction that references a `SURFACE_CURVE` uses its
3D `curve_3d` carrier for geometry and parameterization.

The endpoint vertices of an `EDGE_CURVE` trim its curve carrier. A
non-periodic carrier has an increasing parameter interval from the start
vertex witness to the end vertex witness. Its domain endpoints select the
first and last branches when the same model-space point occurs at more than
one parameter. A periodic carrier normalizes the start parameter into its
fundamental domain and stores the positive directed sweep to the end witness.
The sweep is not greater than one period. An edge has no parameter interval
when either endpoint cannot be inverted on the carrier or the witnesses do not
define such an interval.
CADIR decision: an endpoint vertex can lie off a line or conic carrier by more
than the largest of `Tolerances.linear`, the tolerances of the edge and its
vertices, and the fit tolerance of the carrier. The vertex keeps its position,
and the edge takes the interval between the carrier parameters of its two
vertices. A vertex on the axis of a circle or an ellipse has no such parameter,
and its edge has no interval. The `tolerance` of the edge becomes the sum of
`Tolerances.linear` and the largest distance of a vertex from the carrier, and
`geometry.edge-vertex-off-carrier` reports the distance. This `tolerance` has
`derived` exactness, because the file does not state it. A larger uncertainty
of the representation context replaces it, and the replacement has no mark.

Bounded-surface boundaries use `BOUNDARY_CURVE` or a degenerate pcurve. A
`BOUNDARY_CURVE` is a closed composite curve on its bounded surface. Its
segments resolve to bounded surface curves, bounded pcurves, or nested
composite curves on that surface. A plain three-dimensional composite curve
has a general curve role.

ISO 10303-42 defines `OFFSET_SURFACE` by a basis surface, a signed
normal distance in the active length unit, and a `self_intersect` logical.
The surface retains the basis parameterization. Its point is the basis point
plus the distance times the oriented unit normal of the basis. The logical
can be TRUE, FALSE, or UNKNOWN.

ISO 10303-42 defines `RECTANGULAR_TRIMMED_SURFACE` by applying the
`TRIMMED_CURVE` interval construction independently to its U and V boundary
parameters. It retains its basis surface, both parameter endpoint pairs, and
both parameter-direction senses as a surface subset. Its local U and V
domains are `0..abs(u2-u1)` and `0..abs(v2-v1)` after the directed cyclic
branch adjustment. A local parameter maps to `u1 + s` or `u1 - s`, and to
`v1 + t` or `v1 - t`, according to the stored senses. On a cyclic basis axis,
the forward branch increases the second endpoint by one period when it is
below the first; the reversed branch increases the first endpoint by one
period when it is below the second. A trimmed or offset surface whose
construction is not valid, such as a trim with a zero parameter range, stays
in the document as one unknown carrier that keeps its source record. The
reader stores the opaque record that an unknown curve or surface carrier
names, also when it reads the same instance for another use. A
`SURFACE_REPLICA` retains the complete parent relation,
including a rectangular or curve-bounded surface; its transformation changes
model-space location and dimensions while preserving the parent parameter
domain. Deferred surface dependencies resolve by graph fixpoint, including
forward and nested replicas. Its native entity is emitted again when those
values are available.

CADIR export decision: the writer applies a carrier's placement chain to the
carrier itself when the placed carrier keeps the parameterization of the
replica: an analytic curve or surface under a proper rigid motion, and a NURBS
carrier, a polyline or a point under any placement the writer admits. In
parameter space, a line or NURBS pcurve is placed under any affine map and a
conic pcurve under a similarity that keeps the sense of a turn. A trimmed
pcurve is placed with its basis. A conic record states its first axis
alone, and its second axis is a quarter turn counterclockwise. A conic pcurve
that has other points at its parameters, such as one that runs clockwise, one
under another placement, one with skew axes, or a parabola without a trim that
has another parameter than `C + F(u^2 x + 2u y)`, is written as the exact
quadratic `B_SPLINE_CURVE_WITH_KNOTS` over the parameter range of the use, a
circle or an ellipse with at most a quarter turn in a span. Every other
similarity is written as a `CURVE_REPLICA` or `SURFACE_REPLICA` over the
written basis. The half-turn
of a reversed cone chart is a proper rigid motion and follows the same rule.
`CARTESIAN_TRANSFORMATION_OPERATOR_3D` states a similarity only. A procedural
replica under another transform is written as its solved carrier, charged
`geometry.procedural-reduced-to-carrier`, or as a sampled B-spline, charged
`geometry.procedural-sampled-to-bspline`. A solved surface under another
placement, and a replica surface with neither form, have no STEP record: each
face on the surface is left out with `geometry.unknown-surface-face-omitted`,
and the surface with `geometry.carrier-not-written`.

CADIR export decision: an extrusion construction that states no source
directrix interval, position or serializer form is written as
`SURFACE_OF_LINEAR_EXTRUSION` of its directrix and extrusion vector. A source
extrusion is written this way when it has no solved carrier and its directrix is
a nonperiodic B-spline with no construction of its own, not parallel to the
extrusion vector, and the stated directrix interval lies inside the knot domain
of that spline. An extrusion that states an interval outside the knot domain is
not written as this construction. The written directrix is in the chart the model evaluates: its
knots are mapped affinely where the model maps the record U bounds onto the
directrix interval, and reversed for a reversed directrix. This applies to the extrusions
of every source format, F3D, ASM, CATIA and Creo among them. Another source
extrusion with a solved carrier is written as that carrier, which has its own
chart.

ISO 10303-42 defines each surface as `σ(u,v)` with independent parameters. For
`SURFACE_OF_LINEAR_EXTRUSION`, if the directrix is `λ(u)` and the extrusion axis
is `V`, the surface is `σ(u,v) = λ(u) + v V`; U follows the directrix
parameterization and V is unbounded. The extrusion-vector magnitude defines the
surface parameterization. For `SURFACE_OF_REVOLUTION`, if `C` is the axis
origin, `V` is its direction, and the directrix is `λ(v)`, the surface is
`σ(u,v) = C + (λ(v)-C) cos(u) + ((λ(v)-C)·V)V(1-cos(u)) + V × (λ(v)-C) sin(u)`;
U is the rotation angle in the current plane-angle unit and V follows the
directrix parameterization. A pcurve on either surface uses this U/V
parameterization. Its population supplies curve values in the established
chart; it does not establish a surface-wide scale or direction. A non-linear
directrix keeps its native parameterization.

Endpoint-derived calibration is not a STEP operation. The decoder evaluates a
pcurve in the chart supplied by its `basis_surface` and never adds an affine
chart variant from edge endpoints. If the native pcurve does not provide the
required endpoint or locus fit, the optional coedge pcurve relation is omitted
and the source pcurve remains immutable.

ISO 10303-42:2021 §4.5.57 defines every surface parameter as an independent
dimensionless value. The neutral chart conversion preserves the
parameterization of each defining equation while converting those values into
the IR carrier coordinates. A linear-extrusion U coordinate uses the directrix
scale. For a `LINE` directrix, §4.5.24 makes the `VECTOR` magnitude part of the
line parameterization, so that scale is the directrix vector magnitude times
its length-unit conversion. `CIRCLE` and `ELLIPSE` directrices use the
plane-angle conversion from §§4.5.26–4.5.27. `PARABOLA` and `HYPERBOLA` use
the dimensionless parameters in their trigonometric and hyperbolic equations;
`POLYLINE` uses its integer segment parameter from §4.5.33; and the B-spline
family uses its stored knot parameters. These directrix scales are one for
those non-linear and piecewise parameterizations. A `CURVE_REPLICA` takes its
parameterization from its parent, a `TRIMMED_CURVE` translates or reverses
the parent parameter without changing its scale, and an `OFFSET_CURVE_3D`
takes its parameterization from its basis curve. A `SURFACE_CURVE` uses its
`curve_3d` parameterization.

A linear-extrusion V coordinate is dimensionless because §4.5.67 makes the
extrusion vector's magnitude part of the vector already stored in document
length units; its scale is one. A revolution U coordinate uses the current
plane-angle conversion from §4.5.68 and its V coordinate uses the directrix
scale. The reader supports the line, circle, ellipse, parabola, hyperbola,
polyline, B-spline, and parameter-inheriting carrier forms above. A composite
directrix has the accumulated, piecewise parameterization of §4.5.44 rather
than one affine scale; CADIR therefore leaves it opaque for typed pcurve
conversion. An unsupported analytic or procedural directrix likewise remains
opaque and never receives an assumed unit scale.

ISO 10303-42:2021 §4.5.47 defines `PCURVE` as the composition `g(f(t))`,
where `f(t)` is the referenced two-dimensional curve in the parameter space of
`basis_surface` and `g(u,v)` is the surface parameterization. The
two-dimensional curve is not in the basis surface's representation context;
its coordinates are the surface parameters `u,v`, not Cartesian coordinates
or a separate plane-angle measure, and the curve is defined only within the
surface parameter range. A pcurve has no separate angular-unit override. The
reader does not choose a degree or radian interpretation from endpoint fit; an
angular-looking coordinate that fails the owning surface chart remains an
unusable pcurve carrier.

### Shells, topology roots, and orientation

Orientation composes at each topology relation through face-bound orientation,
oriented-edge orientation, edge-curve `same_sense`, face `same_sense`, and
oriented-shell orientation. Reversing a relation reverses the occurrence
direction while the shared entity keeps its identity. A shell-based wireframe
creates an occurrence-specific edge whose endpoints follow the composed curve
direction. The edge occurrence carries the wireframe use. A committed body
graph has complete ownership and valid referenced indices. Recoverable
non-manifold incidence remains attached and is reported.

ISO 10303-42 derives the `cfs_faces` of an `ORIENTED_OPEN_SHELL` or an
`ORIENTED_CLOSED_SHELL` as `conditional_reverse(orientation,
shell_element.cfs_faces)`. With `orientation = FALSE`, each face of the base
shell is used through `face_reversed`, the `ORIENTED_FACE` of that face with
the opposite orientation. An `ORIENTED_FACE` derives its
`bounds` as `conditional_reverse(orientation, face_element.bounds)`, so a
reversed face also reverses every face bound, and a reversed face bound
reverses the loop traversal. A reversed face use therefore reverses the
oriented normal and the traversal of every bound together. Oriented-shell and
oriented-face orientations compose by exclusive or over the chain from the
shell occurrence to the base face.

CADIR decision: the decoder applies the composed face reversal to the face
`sense` and to the traversal of every loop of the face. The loop winding and
the face `sense` then state the same oriented normal. A void of a
`BREP_WITH_VOIDS` is an `ORIENTED_CLOSED_SHELL` with `orientation = FALSE`, so
the CADIR void faces are the reverse of the base closed-shell faces.

CADIR decision: a simple `ORIENTED_OPEN_SHELL` or `ORIENTED_CLOSED_SHELL`
record that omits the derived `cfs_faces` slot does not conform to Part 21.
The reader reads the shell element from positional slot 1 and reports
`step/topology.oriented-shell-omits-cfs-faces`. That code has strict floor
Warning (CADIR §3.2), so a full strict decode rejects the record.

Connected face sets join through common edges or common vertices. Edge-based
and shell-based wireframe models preserve their connected edge and vertex
ownership. Each independent connected edge set or wire shell receives
owner-scoped neutral edge and vertex identities. Faceted B-reps materialize
polygon-loop straight edges and vertices as topology carriers. Oriented faces,
subfaces, seam edges, subedges, connected-edge subsets, and connected-face sets
resolve inherited attributes before topology is committed. A connected-edge or
connected-face subset resolves its own member list. Its parent reference must
resolve to the matching parent set type for the subset record to be typed;
parent lineage remains in the source records.

ISO 10303-42:2021 §6.4.2 states that a `MANIFOLD_SOLID_BREP` graph is
labelled, so every edge and vertex entity in that graph has a unique identity;
its edge boundaries may be shared by at most one other face and its B-rep is
represented by disjoint closed shells. Section 6.4.44 defines
`SHELL_BASED_SURFACE_MODEL` as a geometric representation item with a
nonempty SET of open or closed shells. A complete face may be shared by two
shells, coincident portions of shells shall reference the same source faces,
edges, and vertices, and a shell may exist independently of the model.
`FACE_BASED_SURFACE_MODEL` has a nonempty SET of connected face sets, with the
same common-face, common-edge, or common-vertex reference semantics for
connected sets. `OPEN_SHELL` and `CLOSED_SHELL` are subtypes of
`CONNECTED_FACE_SET`, so either can be a member of that SET.
`MANIFOLD_SOLID_BREP` is a `solid_model` with one
`outer : CLOSED_SHELL`; the outer shell normal points away from the solid
interior. `BREP_WITH_VOIDS` is a
`MANIFOLD_SOLID_BREP` with a nonempty SET of oriented closed-shell voids. Each
void is disjoint from and enclosed by the outer shell, is not the outer shell,
and has its normal directed into the void (`orientation = FALSE`). `voids` is
a SET, so its source order has no format meaning. `FACETED_BREP` is a
`MANIFOLD_SOLID_BREP` whose faces are planar and whose edges are straight.
These source roots define model meaning and topology constraints. Reusing one
source edge or vertex reference preserves that source identity wherever the
referencing graph permits sharing; the Part 42 model definitions do not assign
that source entity to a CADIR body across distinct root instances.

CADIR decision: a topology root is identified by its most-specific source root
type and its resolved root carriers. For shell-based surface models and solid
roots, each carrier key is the base shell instance plus its resolved forward
orientation; an oriented-shell chain resolves to its base shell and composes
the orientation. For face-based surface models, each carrier key is the
connected-face-set instance with forward orientation. Carrier SET order is not
part of the key. A `BREP_WITH_VOIDS` key includes the outer shell and every
void shell, with each resolved orientation.

Roots with one identical key are aliases and reuse the body committed for the
lowest STEP instance number in that key. Physical record order does not select
the body. A different root type, carrier instance, or resolved shell
orientation creates a distinct root even when the roots share source shell,
edge, vertex, or face records. A distinct root is an ownership boundary. When
one distinct root exists, source edge and vertex identities remain shared
within that root. When multiple distinct roots exist, every root scopes its
shell, edge, and vertex identities by root instance; a root with multiple shell
owners also scopes carriers by shell. Solid roots are `Solid` bodies and
surface roots are `Sheet` bodies. A nonempty `REPRESENTATION_ITEM.name` of a
root is the name of its body; the body of alias roots takes the first nonempty
name in instance order. This preserves independent roots without
claiming one global CADIR identity.

Sheet and wire representations commit each independently resolvable shell or
connected set. A failed member produces a decode loss. Solid roots, including
every shell in `BREP_WITH_VOIDS`, commit atomically. A mandatory member failure
rejects the solid root. The outer shell of `BREP_WITH_VOIDS` must decode to one
connected IR shell; a split outer shell rejects the root because the IR stores
the outer role by position. One STEP face shared by several shell occurrences
maps to one owner-scoped CADIR face per occurrence. Boundary edges and
vertices remain shared when their owner scope is unambiguous.

CADIR decision: `Region.shells[0]` is the outer shell. The remaining entries
are void shells sorted by resolved base shell instance, forward orientation,
and source shell instance as a tie-break. The source `voids` SET order does
not select a neutral shell slot. The outer shell is not repeated in the void
suffix.

### CSG primitives, swept-area solids, and Boolean trees

ISO 10303-42:2021 §6.4.6 to §6.4.19 define the CSG primitives, and §6.4.37
to §6.4.39 define the swept-area solids. Each primitive lies in the frame of
its `position`:

- `BLOCK(position, x, y, z)` is the rectangular parallelepiped with one
  vertex at `position.location` and its edges along the positive placement
  axes, of lengths `x`, `y`, and `z` (§6.4.8).
- `RIGHT_ANGULAR_WEDGE(position, x, y, z, ltx)` is the trapezoid with the
  corners `(0, 0)`, `(x, 0)`, `(ltx, y)`, and `(0, y)` in the placement xy
  plane, extruded by `z` along the placement z axis. WR1 requires
  `0 ≤ ltx < x`. With `ltx = 0` the trapezoid is a triangle and the wedge has
  five faces (§6.4.9).
- `RIGHT_CIRCULAR_CYLINDER(position, height, radius)` has one planar circular
  face centred at `position.location`. The centre of the second face lies at
  the distance `height` along `position.axis` (§6.4.16).
- `RIGHT_CIRCULAR_CONE(position, height, radius, semi_angle)` has its
  truncated face of radius `radius` centred at `position.location`, or its
  apex there when `radius` is zero. `position.axis` points out of the solid
  from that face or apex. The base lies at the distance `height` against the
  axis, with the radius `radius + height · tan(semi_angle)`, so the cone
  widens toward its base. WR1 requires `radius ≥ 0`. IP1 requires
  `semi_angle` between 0 and 90 degrees (§6.4.15).
- `SPHERE(radius, centre)` is the ball of `radius` about `centre` (§6.4.14).
- `TORUS(position, major_radius, minor_radius)` sweeps the disc of radius
  `minor_radius` about the directrix circle of radius `major_radius`, centred
  at `position.location` in the plane normal to `position.axis`. WR1 requires
  `major_radius > minor_radius` (§6.4.18).
- `ELLIPSOID(position, semi_axis_1, semi_axis_2, semi_axis_3)` is centred at
  `position.location`, with its semi-axes along `position.p[1]`,
  `position.p[2]`, and `position.p[3]` (§6.4.19).
- `EXTRUDED_AREA_SOLID(swept_area, extruded_direction, depth)` translates the
  area by `depth` along `extruded_direction`. WR1 requires a direction out of
  the plane of the area (§6.4.38).
- `REVOLVED_AREA_SOLID(swept_area, axis, angle)` turns the area about `axis`
  through `angle`. A point `p` of the area leaves in the direction
  `axis.z × (p − axis.location)`, so the turn is right-handed about the axis
  direction. IP3 requires `0 < angle ≤ 360` degrees (§6.4.39).

The `swept_area` of a swept-area solid is a `CURVE_BOUNDED_SURFACE` whose
basis surface is a `PLANE` (§6.4.37, WR1). Each of its boundaries is a
`BOUNDARY_CURVE`, which is closed (§4.5.82, WR1). The segments of a boundary
meet with the continuity that their `transition` states (§4.5.45). A
`BOOLEAN_RESULT` applies a regularised union, intersection, or difference to
its two operands. The difference removes the second operand from the first
(§6.4.7). A `CSG_SOLID` names the root of one tree of Boolean results and
primitives; a single primitive is a tree (§6.4.6). A Boolean operand that is
a `CSG_SOLID` denotes the root of its tree. The operand graph of Boolean
results is acyclic (§6.4.6). Length attributes convert to millimetres and
angle attributes to radians by the units of the item's representation
context.

CADIR decision: each Boolean result on an operand cycle gives up with
`record.unreadable`, and the give-up names the cycle. A Boolean result whose
operand tree reaches one drops with the operand that it needs. Neither has a
feature. Their other operands keep their features and have no derived body.

CADIR decision: a revolution angle within 10⁻⁹ of one turn of its
plane-angle unit, relative to the turn, is exactly one turn, and a larger
angle violates IP3.

CADIR decision: in an ISO 10303-227 `PLANT_CSG_SHAPE_REPRESENTATION`, the
`AXIS2_PLACEMENT_3D` item named `plant item orientation` is the frame in which
the representation's CSG items state their own placements. The reader composes
the frame into each item and into the operands of its Boolean tree, so the
derived body lies in model coordinates. A primitive feature's frame is the
composed placement. A swept-area feature keeps its profile, direction, and
axis as stated, and its `Feature.placement` is the orientation frame. A
representation that lists two or more such placements composes no frame, and
the decode reports `csg.plant-orientation-ambiguous`. A placement named
`plant item orientation` that does not resolve composes no frame either, and
the decode reports `csg.plant-orientation-unresolved`. An item listed by two
representations with different frames keeps its own placement, and the decode
reports `csg.plant-orientation-ambiguous`.

CADIR decision: every CSG primitive, swept-area solid, and Boolean result is
one design feature (CADIR v11 §6.3 and §6.5). The features of a product
definition are the members of one unordered `Group` container, the root of
the design scope of that definition. A shape representation that lists an
item, or a `CSG_SOLID` of it, files the item and the operands of its tree
under the definition that the representation's
`SHAPE_DEFINITION_REPRESENTATION` names.

| STEP item | Feature operation |
|---|---|
| `BLOCK` | `Primitive` `Box`, `size` `[x, y, z]`, frame `position` |
| `RIGHT_ANGULAR_WEDGE` | `Primitive` `Wedge`, `y` `[0, y]`, `base` `[0, x, 0, z]`, `top` `[0, ltx, 0, z]`, frame `position` |
| `RIGHT_CIRCULAR_CYLINDER` | `Primitive` `Cylinder`, frame `position` with x from its derived reference direction |
| `RIGHT_CIRCULAR_CONE` | `Primitive` `Cone`, `radii` `[base, radius]`, frame `position` then a translation by `-height` along z |
| `SPHERE` | `Primitive` `Sphere`, frame at `centre` with the model axes |
| `TORUS` | `Primitive` `Torus`, `radii` `[major_radius, minor_radius]`, frame `position` |
| `ELLIPSOID` | `Primitive` `Ellipsoid`, `radii` `[semi_axis_1, semi_axis_2, semi_axis_3]`, frame `position` |
| `EXTRUDED_AREA_SOLID` | `Extrude` `Along` the direction, span from the profile plane to `depth`, lengths along the direction |
| `REVOLVED_AREA_SOLID` | `Revolve` about the axis, span from the profile to `angle` |
| `BOOLEAN_RESULT` | `Combine`, target the first operand's result, tool the second's, `Join`, `Intersect`, or `Cut` |

Each construction holds its source placement as a `Fixed` step with the
resolved value as its cache. Each primitive and swept-area solid makes a new
solid body. The profile of a swept-area solid is a native pick of its
`CURVE_BOUNDED_SURFACE` record that resolves to the surface decoded from it.
A combine consumes its operands.

An item outside every Boolean tree also has a solid body derived from it. Every record of the derived body has `derived` exactness. The body is
a representation item of each representation that lists the item or a
`CSG_SOLID` of it, so product ownership and occurrence placement treat it as
any other representation item. The current state after the item's feature
holds the body. A Boolean tree has features and no derived body, since its
evaluation needs a solid modelling kernel (`csg.boolean-unevaluated`). An
ellipsoid has a feature and no derived body, since CADIR has no ellipsoidal
surface (`csg.solid-unsynthesized`). Other bodies of a definition with a
design scope belong to one `Stored` feature with `Base` origin.

The derived boundary is one closed shell. A block and a wedge extrude their
base polygon, and a cylinder extrudes its base disc. A cone, a sphere, and a
torus revolve their meridian section a full turn about the frame's z axis. A
straight side segment sweeps a plane; an arc sweeps a cylinder when
extruded along its axis, and a sphere or a torus when revolved. A revolved
straight segment sweeps a plane, a cylinder, or a cone. A full-turn
revolution and an extruded circle keep the profile segment, or the profile
vertex, as the seam of the closed side face. A profile segment on the
revolution axis bounds no side face. Face rings run counterclockwise about
the outward normal.

CADIR decision: the closing tolerance of a profile is the larger of the
linear uncertainty and 10⁻⁷ of the diagonal of the box that holds the
profile's segments. A profile whose junction gap exceeds the closing
tolerance has no derived body (`csg.solid-unsynthesized`); its feature
remains. A junction between a straight segment, or an arc trimmed by
Cartesian points, and an arc trimmed by parameters takes the straight
segment's end. Two parameter-trimmed arcs meet at the midpoint of their ends.
Each arc then runs on its circle through its junction points. A boundary of
one arc segment whose ends meet within the closing tolerance is its full
circle. The decode reports the largest closed gap above the linear
uncertainty (`csg.profile-gap-closed`).

An extruded profile is projected onto the plane of its `PLANE`. Every point
of a revolved profile lies within the closing tolerance of the half-plane
that the axis bounds and the profile's farthest point names; a profile
outside it has no derived body (`csg.solid-unsynthesized`). The profile is
projected onto that half-plane. Two of its distances from the axis, or two of
its heights along the axis, within the closing tolerance of each other are
one value, and a distance within it of zero lies on the axis. Each arc centre
then moves along the axis, when it lies on the axis, or else along the arc's
chord, to the point equidistant from the arc's ends. A revolved face whose
boundary meets the axis records the axis vertex as a pole occurrence of its
loop.

### Face boundaries, pcurves, and edge association

A face boundary uses an `EDGE_LOOP` coedge ring, a `POLY_LOOP` point ring, or
a `VERTEX_LOOP` vertex at a surface singularity. A vertex loop emits a
vertex-only boundary. ISO 10303-42:2021 §5.5.16 defines `POLY_LOOP` as an
ordered coplanar collection of points with implicit straight segments. Section
§5.5.19 states that a face may have an implicit surface when its faces are
defined by `POLY_LOOP`; that surface is the plane containing the points of all
the poly-loops. The same section defines the topological normal by the
cross-product rule toward the face interior and requires all poly-loop
orientations of one face to produce the same normal. Section §5.5.17 gives
`FACE_BOUND.orientation` the meaning of retaining or reversing the loop sense.
The `FACE_OUTER_BOUND` subtype identifies the outer topological role; it does
not select an implicit plane carrier. A `FACE` with an implicit surface must
not mix loop types: if any bound is a `POLY_LOOP`, every bound is a
`POLY_LOOP`.

CADIR decision: each segment of a `POLY_LOOP` is an edge whose carrier is a
`LINE` from the segment's first point to its second point, bounded on
`[0, segment length]`.

CADIR decision: for a face without an explicit `FACE_SURFACE` geometry, the
decoder applies `FACE_BOUND.orientation` to every bound and derives one plane
from the complete set of `POLY_LOOP` points. No bound order, outer-bound
marker, or single-loop choice selects the plane. The arithmetic centroid of
all points is the plane origin. Every oriented loop must have a non-degenerate
area and its unit area normal must agree with the selected normal to within
`1e-10` in dot product. Every point must be within
`max(0.01, 1e-12 * ring_scale)` of that plane, where `ring_scale` is the
largest displacement from the all-point centroid. The u-axis is the projection
of the first global coordinate axis whose projection has the greatest length;
ties keep x, then y, then z. A loop whose signed area is at most
`1e-12 * ring_scale^2`, a mixed loop type, an `EDGE_LOOP`, a missing point, or a
point residual outside that bound does not produce an implicit plane. The
containing topology root is rejected and the source face, bounds, loops, and
enclosing records remain on the opaque retention path. `EDGE_LOOP` supplies an
implicit plane never; it is admitted only when an explicit `FACE_SURFACE`
provides the surface carrier. An `ORIENTED_FACE` keeps the base plane carrier
orientation and composes its reversal through face sense and boundary
traversal.

CADIR decision: a topology member that requires a `VERTEX_POINT` with an
absent point carrier is mandatory and unrepresentable. Sheet and wire
representations omit only the failed independent member and retain complete
members. A solid-root transaction rejects the root. CADIR has no tolerant-point
or partial-solid carrier and does not infer coordinates. ISO 10303-42
`vertex_point.vertex_geometry` is a point. A `VERTEX_POINT` with no point
reference, or whose reference names a direction, a vector, a placement, a
curve, or a surface, is given up with `record.unreadable`. A `VERTEX_POINT`
whose point is a given-up or dropped instance drops with that instance. A
geometric set with
surface members forms a sheet carrier. Each surface member is a face in its own
shell of the one sheet region. A member that is a plane, a cylinder, or a cone
states no boundary on a surface whose domain is unbounded, so its face is
partial with no loop, and the loss `topology.face-boundary-unstated` names it.
A `CURVE_BOUNDED_SURFACE` member with a boundary that does not resolve to a
closed loop is partial with no loop on any support, and the same loss names
that boundary. Curve-only and point-only sets remain
standalone geometry. The writer states a region of a body that is not a
solid and has no wire topology (a sheet or a general body) as a `GEOMETRIC_SET` of its faces' surfaces in a
`GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION` when every face of the
region has the normal of the surface that is written for it, because a set
member states no sense, and either has no loops and a surface that carries
no procedural construction and has a solved NURBS geometry, has no loops and
a rectangular parameter subset surface (written as a
`RECTANGULAR_TRIMMED_SURFACE`), or has a curve-bounded surface whose outer
boundary its loops state and whose boundary curves pair one to one with its
loops, each loop holding one coedge per segment
of its boundary, on that segment's curve, in the segments' order or its
reverse, with no face name and no coedge pcurve (a set member writes neither),
and that no PMI annotation targets, through the face, an edge of its
loops, a vertex of those edges, or the point of such a vertex. A set member
states its own boundaries and no edge or vertex, and each member reads back
in its own shell, with an edge for each boundary segment and a vertex for
each segment's start, so a region takes the `OPEN_SHELL` path, which keeps
the shared edge or vertex and the shell, when an edge is used twice, by one
loop or by two; when two loops, of one face or of two, share a vertex; when
a loop passes through a vertex twice, that is when more than two of its
edge ends name the vertex; or when two faces share the curve of an edge. The
writer states a curve-bounded face as a `CURVE_BOUNDED_SURFACE` on its support,
with each boundary composite curve of the construction as a member of its
boundary list. A boundary that shares a segment curve with the face's outer
loop is an `OUTER_BOUNDARY_CURVE`; each other boundary is a
`BOUNDARY_CURVE`. A face with no loops on a NURBS surface that is not periodic
takes the `OPEN_SHELL` path where the set does not qualify, with the sides of
the knot domain as its `FACE_OUTER_BOUND`. A face with no loops for which the
writer has no bound stays a set member, and where the member has the opposite
normal the loss `topology.face-normal-not-written` names the face. Other
procedural surfaces, among them an exact NURBS whose retained ranges can make
the written spline wider than the face and a sub-surface, which the writer
states by its solved carrier rather than a trim to its ranges, take the
`OPEN_SHELL` path. For an unplaced body a `SHAPE_REPRESENTATION_RELATIONSHIP`
links the bounded-surface representation to the product's shape
representation. For a placed body the bounded-surface representation is the
mapped representation of the body's `REPRESENTATION_MAP`, so no empty
body-local representation is written, and the body's `MAPPED_ITEM` is an item
of the product's shape representation.

The reader states the name of a representation item that is a free curve,
surface or point, not one that topology owns, as the carrier's `name` source
attribute. The writer writes a free curve, surface or point as a member of
the one `GEOMETRIC_SET` or `GEOMETRIC_CURVE_SET` of free geometry. That
member, the carrier or the trim around it, takes as its name the value of
the carrier's `name` attribute when the carrier has exactly one, of the
carrier in its definition's current geometry, and it holds one non-empty
string. A `CARTESIAN_POINT` that an instance written before it already uses
stays unnamed, and the named member is a copy of it. A carrier without such
an attribute keeps the empty name. Each other source attribute, among them
the name of a carrier that the writer does not write as a member, is counted
in `attribute.source-record-not-written`.

CADIR decision: a `CURVE_BOUNDED_SURFACE` member has one ring loop for each
boundary composite curve and one edge for each composite segment. A trimmed
segment curve bounds its edge on `[0, span]`, a B-spline segment on its knot
domain, and a circle or ellipse segment on one turn. Consecutive segments
share the vertex where one ends and the next starts. The
`OUTER_BOUNDARY_CURVE` boundary is the outer loop. With no outer boundary curve
and `implicit_outer` false, a sole boundary is the outer loop. Of several such
boundaries, the boundary that encloses the largest area in the support
parameter plane is the outer loop when the area of each boundary resolves in
that plane (by closed-form inversion on analytic supports, or by surface-foot
inversion within tolerance on bounded procedural supports such as rectangular
subsets of revolved surfaces). When an area does not resolve, the loops are
unclassified and the decoder emits `decode.warning`. Placement items
(`AXIS2_PLACEMENT_3D` and `AXIS2_PLACEMENT_2D`) in a
`GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION` are valid frame members
and are skipped without warning. In the parameter plane of an
analytic support, the outer loop runs counterclockwise and each other loop
clockwise.

ISO 10303-42:2021 §5.5.18 defines `FACE_OUTER_BOUND` as a `FACE_BOUND` carrying
the outer-boundary semantics and states that no more than one boundary of a
face may have this type. Section §5.5.19 defines `FACE.bounds` as
`SET[1:?] OF FACE_BOUND`; its WR2 permits at most one `FACE_OUTER_BOUND`, and
the outer role is optional. Other face bounds are not outer bounds.

Section §5.5.19 defines the face domain as an oriented, connected, finite
2-manifold, and the topological normal `n` such that each bound runs
counterclockwise around the face when `n` points up: the face interior lies
to the left of every oriented bound. Section §5.5.20 states in
`FACE_SURFACE.same_sense` whether the surface normal agrees with `n`. A
face with no `FACE_OUTER_BOUND` follows the same rule, and a single
`FACE_BOUND` is not an outer bound. On an unbounded surface such as a
`PLANE`, the region to the left of one bound that runs clockwise about `n` is
not finite, so that bound set is not a face.

CADIR decision: the frame of a `SPHERICAL_SURFACE` states the parameters of
the sphere and not its points. The writer places a sphere that one face uses,
and no construction, on the axis of the circle of the face's first bound, when
each bound lies on one circle of latitude of some axis through the center, no
bound has a pcurve, and none of the circles has the sphere's axis. A bound then
goes round the sphere, and its direction states which side of the circle the
face covers.

CADIR decision: a circle revolved about its diameter is written as a
`SPHERICAL_SURFACE`. Its axis is the axis of the first bound that is one full
circle. Where no bound is one, the axis passes through an opening of the face:
one bound at least goes round it once, and no bound meets it. A bound at one
vertex states no opening. A face for which neither gives an axis keeps the
revolution, with a loss. A pcurve of such a face uses the revolution's chart:
the writer omits it with `pcurve.on-revolved-sphere`, and the face boundary
stays exact through the 3D edge curves.

An `ADVANCED_FACE` in an advanced BREP retains the nonempty `FACE.bounds`
cardinality. A whole spherical face can have a `VERTEX_LOOP` at a pole.
A ring whose edges all collapse to one vertex on a whole sphere or spindle-torus
sheet states the same point boundary as a `VERTEX_LOOP`, including where the
coedges have pcurves. On a whole ring torus, such a ring adds no boundary to
the seams. A whole ring-torus face can have one seam loop: two closed edges meet at one
vertex, and the loop uses each edge once in each direction. Each seam curve
has two pcurves on the face surface, one at each end of the corresponding
periodic parameter interval. A `SEAM_EDGE` selects the pcurve of its use.
The same topology applies to a doubly periodic B-spline surface, with exact
B-spline isolines as the seam curves. A periodic B-spline surface whose two
remaining domain sides collapse to poles has vertex boundaries at those
poles. A closed shell over one such whole face has zero open edge uses.

A `DEGENERATE_TOROIDAL_SURFACE` has positive major radius `R`, tube radius
`r > R`, and a boolean `select_outer`. Its parameterization is
`P(u,v) = C + (R + r cos v)(cos u X + sin u Y) + r sin v Z`.
For `a = acos(-R/r)`, the outer sheet has `v` in `[-a,a]`; the inner sheet
has `v` in `[a,2π-a]`. Each sheet has full angular range `u` in `[0,2π]`
and poles at `C ± sqrt(r²-R²) Z`. The natural normal points outward on
the outer sheet and inward on the inner sheet. A whole sheet has two
`VERTEX_LOOP` bounds and a seam loop. The seam loop uses one exact circular
meridian edge twice in opposite directions. Its two pcurves have constant
`u` values zero and `2π`. The meridian and both pcurves are trimmed to
the selected profile interval. Each `SEAM_EDGE` selects its corresponding pcurve. The resulting
face is a closed two-dimensional manifold with singular surface parameters
at its poles.

CADIR decision: a face on a `TOROIDAL_SURFACE` with `0 < R < |r|` (a spindle
torus) lies on one sheet. In the surface frame, a point at distance `ρ ≥ 0`
from the axis and height `z` lies on the outer sheet when
`(ρ − R)² + z² = r²` and on the inner sheet when `(ρ + R)² + z² = r²`. The
poles lie on both sheets. The decoder samples each face on the surface at its
boundary vertices and at the parameters 1/4, 1/2 and 3/4 of each bounding
edge's range on the edge carrier. The tolerance of a sample is the largest of
the representation linear uncertainty and the tolerances that the face, the
edge and the vertex carry. A sample within its tolerance of both sheets is a
pole. A sample within its tolerance of one sheet selects that sheet. A
sample outside its tolerance of both sheets selects the nearer sheet when its
distance from the other sheet is at least ten times larger, and the decoder
reports `geometry.torus-sheet-assumed` once for the surface. When
every face on the surface selects the same sheet, the decoder attaches a
degenerate-torus record with that `select_outer` value to the surface. When a
sample lies outside its tolerance of both sheets at comparable distances from
them, when the samples of one face
select both sheets, when a face has only pole samples, or when two faces select
different sheets, the surface carries no selection and the decoder reports
`geometry.torus-sheet-unresolved` once for the surface. A surface that already
carries a degenerate-torus record keeps it.

CADIR decision: a `TOROIDAL_SURFACE` with a negative major radius `-R` is the
torus of major radius `R` with its normal reversed: its point at `(u, v)` is
the point of that torus at `(u + π, π - v)`. The decoder reads the torus of
radius `R`, reverses the sense of each face on it, and gives it the inner
sheet of a `DEGENERATE_TOROIDAL_SURFACE` when `R < r`.

Section §5.5.17 defines the inherited `FACE_BOUND` attributes `bound` and
`orientation`. Section §5.5.18 declares `FACE_OUTER_BOUND` as a subtype with
no additional explicit attributes. Therefore, in a complex instance, the
`FACE_BOUND` partial supplies the boundary parameters and the empty
`FACE_OUTER_BOUND` partial supplies only the outer-boundary classification.

CADIR decision: subtype classification checks for the presence of the
`FACE_OUTER_BOUND` partial, while attribute lookup selects the partial that
carries the three `FACE_BOUND` parameters. This remains true when the two
partials are serialized in the opposite order. The latter order is
noncanonical Part 21 source; CADIR retains it and reports the source-order
loss, then applies the same attribute rule. An empty partial that supplies no
boundary parameters cannot create a loop or an implicit surface.

CADIR decision: when input declares more than one outer bound, the decoder
keeps every bound loop. The face domain is connected and finite (§5.5.19), so on
a plane one loop encloses the others. Where the surface is a plane, every loop
has straight edges, and one loop has the largest area and encloses every other
loop, that loop is the outer loop and the others are inner loops. The areas
and enclosure tests use the vertices of straight edges. Intersecting loops and
loops outside the surface plane stay unclassified. Elsewhere the loops stay in
serialized source order, no loop has the outer role, and the face carries
`FaceLoops::Unspecified`. Loop, edge, coedge, surface, and shell admission
follow the normal path, and the enclosing root is retained. The
`topology.face-multiple-outer-bounds` warning identifies the face and the
count. ISO 10303-42 `face` admits at most one `FACE_OUTER_BOUND` (`WR1`), so
that code has strict floor Warning (CADIR §3.2), and a full strict decode
rejects the face. This result is independent of the serialized order of the
`bounds` SET.
The original face and bound records remain exact source records with their
reference links. Unclassified loops state no outer role. A `FACE` may carry
only `FACE_BOUND` records; its `FACE_OUTER_BOUND` count need not be positive.

`AXIS2_PLACEMENT_2D` defines the origin and positive-u axis of a parameter-space
conic. Its positive-v axis is the counterclockwise perpendicular. A
two-dimensional `PARABOLA` with focal distance `F` has the point
`C + F (t² x + 2 t y)` at `t`. A CADIR parabola pcurve has the point
`C + t² / (4 F) X + t Y`, so the reader gives it the axes `X = 4 F² x` and
`Y = 2 F y`, and a trim keeps its parameters. The writer states the vertex,
axis and focal distance of the shape and maps the parameters of a trim to those
of the record. ISO
10303-42:2021 §4.5.47 requires a pcurve's definitional representation to have
exactly one item, that item to be a `CURVE`, and its dimensionality to be two.
Sections §4.5.56 and §4.6.2 require a `CURVE_REPLICA` transformation to have
the parent's dimension and require the replica graph to be acyclic.

CADIR decision: the reader admits one exact 2D line, circle, ellipse,
parabola, hyperbola, polyline, NURBS, trimmed curve, offset curve, or curve
replica from the definitional representation. A 2D `CURVE_REPLICA` retains its
parent parameterization and its 2D affine operator maps the parent coordinates
to the replica coordinates. After the one carrier is admitted, the reader
applies the owning surface chart scale once; it does not reinterpret the
coordinates as Cartesian values or apply a second document angle scale. An
active-record cycle or a graph at depth 256 or greater remains opaque, and the
recursion guard releases its active record on every return path. An
unrecognized composite 2D carrier remains opaque rather than becoming an
approximate pcurve. An unsupported 2D representation stays opaque and remains
detached from the coedge. ISO 10303-42:2021 §5.5.7 defines `SEAM_EDGE` as an
`ORIENTED_EDGE` with a `pcurve_reference`; its WR1 requires an `EDGE_CURVE`
whose geometry is a `SEAM_CURVE`, and its WR2 requires the reference to be one
of that seam curve's `associated_geometry` pcurves. The inherited edge
orientation refers
to the edge element, not to the pcurve sense. Sections §4.5.47 and §4.5.49
define the pcurve basis surface and require a seam curve's two pcurves to lie
on the same surface. Section §5.2.2.1 and function §5.6.4 define the pcurve
set associated with an edge curve: match a candidate's basis surface to the
face surface, and when multiple candidates share that surface, check their
connectivity in parameter space. Section §5.2.2 states that every parametric
space curve for one edge use describes the same model-space point set, and
§4.5.49 requires each associated pcurve to have the same sense as `curve_3d`.
A plain `ORIENTED_EDGE` has no source field that selects one of multiple
candidates.

A seam edge bounds its face on two sides, so one loop uses the edge once in
each direction, and each use has one of the two pcurves. The pcurves are two
images of one curve, and one displacement in parameter space separates them.
The loop is connected in parameter space: the uses between the end of the first
seam use and the start of the second carry the loop from one image to the
other. The sum of their displacements is therefore the displacement between the
images, and its sign states which use has which image. For a cylinder whose
loop runs along the bottom circle in the direction of increasing `u`, up the
seam, back along the top circle, and down the seam, the upward use has the
image at `u = 2π` and the downward use has the image at `u = 0`.

CADIR decision: the reader selects the pcurve of a plain `ORIENTED_EDGE` in
this way when the edge curve has exactly two pcurves on the face surface and
the loop uses the edge exactly twice, in opposite directions. The reader
follows each use between the two along its `curve_3d` from vertex to vertex in
16 steps, and takes the displacement of the pcurve. An edge that closes has the
displacement of its full turn. The sum must be within one quarter of one
displacement between the images, in either direction. The loop has two sides
between the seam uses. One side is sufficient, and two sides must agree. A side
states nothing when a use on it has no pcurve that follows its curve, or when
two successive uses on it do not meet at one vertex. It also states nothing
when a joint on it is a singular point of the surface, such as a pole or an
apex, where the surface keeps one point along the displacement. The selected
pcurve must then pass the same witness as a sole candidate. The order of
`associated_geometry` has no effect.

CADIR decision: a typed `SEAM_EDGE` uses its explicit pcurve only when the
reference is decoded, is a member of the edge's `SEAM_CURVE` associated
geometry, and has the coedge face surface as its basis. An invalid reference
does not fall back to another pcurve; the coedge remains without a pcurve and
reports a loss. For another edge use with exactly one same-surface candidate,
the reader performs two directed model-space checks. First, a finite declared
trim is evaluated at its directed endpoints. If that fails, a bounded
one-dimensional search evaluates the pcurve from the finite seed set. A
finite search starts with zero. A finite pcurve domain contributes its
endpoints, midpoint, 64 equal subdivisions, NURBS and trim breakpoints, and
the midpoint of every resulting interval. Angular carriers contribute the
three quarter-turn seeds. A line contributes seeds from each available
surface period and surface-domain boundary. Every seed gets at most 32 Newton
steps, with at most 12 half-step backtracks per step. The search retains the
lowest evaluated endpoint residual from those finite results. The pcurve
direction is compared with the `curve_3d` direction: the edge's `same_sense`
selects whether its start-to-end or end-to-start vertex order is the directed
curve order.

After the directed endpoint witness succeeds, the reader samples 23 equally
spaced parameters, including both endpoints, over the selected pcurve
interval and adds every pcurve NURBS or trim break fraction. At each sample it
maps the pcurve through the face surface, inverts the model-space `curve_3d`
near the interpolated directed endpoint parameters, and evaluates that curve
again. Every evaluated separation must be finite and at most
`max(STEP coincidence tolerance, document linear tolerance)`. This finite
model-space locus and direction witness is the CADIR admission rule.
Successful admission transfers the optional relation.

The carriers of some admitted relations also prove the ISO invariants. A pcurve
line or constant-parameter NURBS curve along which `u` or `v` is constant maps
to a line or a conic on a cylinder, a cone, a sphere, or a torus, to a circle
of latitude on an axis-revolved surface, or to an exact 3D NURBS isoline on a
NURBS surface; and a pcurve line, circle, or NURBS curve on a plane maps to a
line, a circle, or a lifted 3D NURBS curve. The relation is proved when the
mapped carrier and `curve_3d` agree globally within the witness bound and run
in the same sense:
- for two lines, the endpoint witness bounds the separation of the whole edge;
- for a planar NURBS pcurve on a line, every lifted control point lies within
  the bound of the line and the rational derivative numerator stays
  non-negative along the line direction;
- for two circles, the sum of the distance between the centers, the difference
  of the radii, and the radius times the distance between the unit axes is at
  most the witness bound;
- for a planar NURBS pcurve on a circle, every lifted control point lies within
  the circle plane, the exact degree-`2d` Bernstein bound on the radial squared
  error combined with the out-of-plane error is at most the witness bound on
  each Bezier span, and the exact degree-`(2d-1)` angular velocity numerator
  stays non-negative in the circle frame;
- for a planar NURBS pcurve or a NURBS-surface isoline against a 3D NURBS
  curve, the lifted or extracted isoline (or its restriction to the edge
  parameter interval) matches `curve_3d` in degree, knots up to affine scale,
  weights, sense, and control points within the witness bound.
A proved relation needs no warning.

The document reports one warning `topology.pcurve-global-fidelity-unproved` for
all admitted relations that their carriers do not prove.
The warning gives the count of these relations, then names the first 8
relations in decode order by their curve, their surface, and their coedge use,
then gives the number of relations that it does not name. The warning
counts a relation only when the decode commits the body that holds it: a
discarded body transfers no relation. A failure note for a pcurve relation
stays in the report when the decode discards the body, because that note gives
the reason for the discard. The report
means that the finite witness did not establish the ISO global point-set and
same-direction invariants. CADIR does not claim global pcurve fidelity for
these relations.
Strict decode does not refuse this warning, because the relation transfers the
source data with its verification status. A finite sample set can miss a
divergent interval or a lower-residual basin. A stale finite trim therefore
keeps a recovered interval only on the coedge use, and an unbounded candidate
uses the same witness rule. The coedge use also states the recovered interval
of an untrimmed carrier when the ends of the carrier's knot domain, in the
`curve_3d` direction, miss the vertices by more than that bound. A stated
interval ends at the parameters nearest to the two vertices. It runs in the
direction of the coedge use, from the start of the use to its end, so a use
against `curve_3d` states the interval of the edge from its second value to its
first. When both ends of the domain have one model point, an endpoint there
takes the end of the domain for which the interval passes the middle of the
edge. An edge that runs across that point states no interval.

Endpoint search failure or an endpoint residual outside the bound omits the
optional relation and reports `topology.pcurve-endpoints-discontinuous`.
Locus or directed-witness failure omits it and reports
`topology.pcurve-locus-discontinuous`. The source pcurve remains unchanged.
When two or more same-surface candidates exist and the loop does not select one,
CADIR leaves every optional relation detached and reports
`topology.pcurve-association-ambiguous`; it does not compare mapped loci, choose
a STEP identity, or use list order. An unowned candidate and its
dependency closure follow the opaque-retention rule.

ISO 10303-42 defines `SURFACE_CURVE.associated_geometry` as a list of one or
two `PCURVE` or surface references. A selected pcurve identifies its basis
surface and its 2D parameter curve. `SURFACE_CURVE` takes its parameterization
from `master_representation`; each associated pcurve has the same sense as
`curve_3d`. The entity graph may reference one `PCURVE` from multiple surface
curves. ISO 10303-21:2016 §11.2 states that entity instances need not be
ordered and that an instance name may be referenced before its definition.
CADIR decision: association lookup uses instance identity and references,
never DATA serialization order. The source pcurve carrier is immutable. The
reader does not create a use-scoped chart variant from one coedge's endpoint
fit; a coedge that cannot use the native chart remains without an optional
pcurve relation and reports the endpoint or association loss.

A topology-referenced curve or surface whose geometry fails transfer retains
its STEP identity as an unknown carrier linked to its opaque record. The body
topology keeps the relation. An optional pcurve that fails transfer leaves the
coedge usable and produces a loss. An unowned pcurve and its unshared 2D
dependency closure stay named opaque records. A shared dependency remains
typed when another retained carrier owns it. Failure of a mandatory topology
relation rejects the complete solid root. Records owned only by that root stay
opaque, and product bindings omit the body. Sheet and wire members use the
independent-member salvage rule. A `SURFACE_CURVE` with a star or non-reference
basis keeps its edge occurrence without a CADIR curve and produces a loss; the
decoder does not fabricate a curve carrier. A plane pcurve uses the document
length scale for both parameter axes and all length-valued 2D geometry. A
cylinder or cone uses plane-angle scale for `u` and length scale for `v`. A
sphere or torus uses plane-angle scale for both axes. NURBS surface parameter
axes are dimensionless. A pcurve carrier that cannot preserve its native
parameterization under an anisotropic surface-unit map remains opaque.
A surface-curve carrier and its pcurve represent the same point set but may
use different parameterizations; its edge vertices determine the occurrence
interval when no explicit trim is present. The carrier's own NURBS domain is
not an edge trim.

The writer records each omitted shell, face, loop, and edge relation as a
topology-transfer loss. Omitted outer shells, void shells, and outer bounds
are errors. Other omitted topology relations are warnings. The strict
unsupported policy rejects output when any topology-transfer loss exists.

CADIR export decision: a solid region that states one shell is written as one
solid. For a region that states more shells, the signed volume of each closed
shell gives its role: a positive volume bounds material, and a negative volume
bounds a cavity. Each positive shell is the `outer` shell of its own solid. Each
negative shell is a void of the positive shell whose axis-aligned box contains
its box. Where several do, it is a void of the one with the smallest box, and
the writer reports `topology.region-void-owner-assumed`. A volume gives a role
only where its magnitude exceeds its numeric error plus its model uncertainty.
A positive shell whose box lies in the box of another positive shell has no
certain role unless the box of a negative shell lies between the two boxes: it
can be a cavity whose faces are stated outward. A single closed shell with a
measured box and a face without a measured volume contribution is the outer
shell where the region has other shells, each is negative, and each lies in its
box. Where a shell gives no role, no
shell is positive, or a negative shell has no single container, the writer
keeps the stated order, writes the first shell as `outer` and each later shell
as a void, and reports
`topology.region-shell-order-assumed`.

CADIR export decision: a face whose every loop is one edge used forward and
reversed, where the two coedges carry equal pcurves over one parameter interval,
each in its own direction, encloses no (u, v) area. An `ADVANCED_FACE` with that
bound is not a valid face, so the writer omits the face with
`topology.face-zero-area-omitted`, and a shell whose every face is such a face
with it. Neither counts as lost shell or region topology.
The face stays in the IR. A seam loop whose two pcurves differ, such as a
full turn of a cylinder, keeps its face.

### Product structure, assemblies, and validation properties

`APPLICATION_PROTOCOL_DEFINITION` has four attributes: `status`,
`application_interpreted_model_schema_name`, `application_protocol_year`, and
`application`. The first two attributes are strings, the year is an integer,
and `application` references an `APPLICATION_CONTEXT` with one application
string. Each declaration retains its own identity and context reference.
CADIR stores these fields as source attributes under
`application_protocol_definition.<instance-name>.`, including the referenced
context's application string as `application_context.application`. A string
field leaves out control characters and is then charged
`step/metadata.header-controls-omitted`; a string without another
character keeps its field with an empty value. The header `FILE_SCHEMA` remains the schema selection operand. An unreadable declaration
or context remains a native record with `decode.opaque-record-preserved`;
readable declaration fields still transfer to source attributes.


ISO 10303-41 defines a `PRODUCT_DEFINITION` as one aspect or view of a
product for an identified life-cycle stage. Different
`PRODUCT_DEFINITION` instances for one `PRODUCT_DEFINITION_FORMATION` are
different views. `PRODUCT_DEFINITION_FORMATION.of_product` associates a
formation with its `PRODUCT`, and the formation identifier is unique within
the formations of that product. The standard permits a product to have
multiple definition groups. The product-definition function resolves these
associations as a `SET`; `PRESENTATION_LAYER_ASSIGNMENT.assigned_items` is also
a `SET`, so neither relationship supplies a view order.
ISO 10303-41 types `PRODUCT_DEFINITION_RELATIONSHIP.relating_product_definition`
and `related_product_definition` as `product_definition`, so an entity that
fills either attribute is a subtype of `product_definition`. In ISO 10303-227
these subtypes are `DUCTING_SYSTEM`, `INSTRUMENTATION_AND_CONTROL_SYSTEM`,
`PIPING_COMPONENT_DEFINITION`, `PIPING_SYSTEM`, `PLANT_LINE_DEFINITION`,
`PLANT_LINE_SEGMENT_DEFINITION`, and `STRUCTURAL_SYSTEM`. Each holds the
`product_definition` attributes `id`, `description`, `formation`, and
`frame_of_reference` in its first four places. A plain
`PRODUCT_DEFINITION_RELATIONSHIP` relates two definitions; it places no
occurrence.
ISO 10303-44 names the relating product definition of an assembly component
usage the assembly. CADIR decision: a definition that a
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` relates as the parent has the kind `Assembly`,
and each other definition has the kind `Part`.

The CAx-IF Recommended Practices for Composite Materials 4.4, section 3, state
the layup of a composite part with product records. A laminate table is a
`PRODUCT_DEFINITION` subtype that shares the `PRODUCT_DEFINITION_FORMATION` of
the composite part:

| Records | Role |
| --- | --- |
| `LAMINATE_TABLE`, `PART_LAMINATE_TABLE`, `PLY_LAMINATE_TABLE`, `COMPOSITE_ASSEMBLY_TABLE` | laminate table of the part |
| `ZONE_STRUCTURAL_MAKEUP`, `THICKNESS_LAMINATE_TABLE`, `PERCENTAGE_LAMINATE_TABLE`, `SMEARED_MATERIAL_DEFINITION` | laminate table of a zone |
| `PLY_LAMINATE_SEQUENCE_DEFINITION`, `COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION` | one layer of the part |
| `PERCENTAGE_PLY_DEFINITION` | constituent of a percentage laminate table |

`NEXT_ASSEMBLY_USAGE_OCCURRENCE` relates the table to the first sequence, each
sequence to the next one, and each sequence to its constituents. A thickness
laminate table relates to its first constituent, and each constituent to the
next one. The constituents are products. The name of a
`PRODUCT_RELATED_PRODUCT_CATEGORY` gives their type: `ply`, `processed_core`,
`filament_laminate`, `ply_laminate`, or `composite_assembly`. The practice also
writes these names with a space in place of the underscore. A constituent can
have the category `part` as well. The composite part itself has the category
`ply_laminate` or `composite_assembly` and the category `part`.
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` relates a ply to its ply pieces, and
`MAKE_FROM_USAGE_OPTION` relates a constituent to its stock material and a
composite part to its laminate table.

CADIR decision: the layup is not product structure. The decoder transfers none
of these records:

- a product in the category `ply`, `processed_core`, or `filament_laminate`,
  and the product of a percentage ply;
- a product in the category `ply_laminate` or `composite_assembly` that a
  laminate table or a sequence uses;
- a ply piece, a stock material, or another product that a constituent uses;
- a laminate table, a sequence, and each usage that has one of the records of
  this list as an end.

The use of a product by the definition of a part or an assembly overrides the
second and the third item: that product is a component. The product name has no
effect. A laminate table is the product definition of its part when the part
has no other definition or when an assembly uses the table.

The shape of a constituent is not a body of the model. The decoder transfers
no representation that only constituents have, no item that only such
representations hold, and no mapped item that maps such a representation. An
item that another representation also holds stays, and so does the shape of a
laminate table. All records that the decoder leaves out stay opaque. One
`product.composite-omitted` warning for the exchange gives the number of plies,
other constituents and stock materials, laminate tables, and sequences.

CADIR decision: each linked `PRODUCT_DEFINITION`, or linked instance of one of
the ISO 10303-227 subtypes, is one product-definition view. A subtype instance whose
`formation` is unset links to no product and is no view. A product with one definition uses identity
`step:product:product#<product>`. When one `PRODUCT` has multiple definitions,
each view receives a distinct identity suffixed by its definition instance.
Shape bodies and definition descriptions bind to their own view and are not
merged. Each definition that is not a usage child receives one root occurrence.
Every usage occurrence references the specific child definition view. When a
presentation layer references a `PRODUCT`, CADIR expands all of that
product's definition views in `PRODUCT_DEFINITION` DATA record order; this is
deterministic projection order, not a STEP view-order rule. The resulting
`PresentationLayer.items` sequence has no CADIR semantic order: it preserves
the deterministic projection for reproducible output, while layer membership,
view identity, visibility, and all other consumers treat the sequence as a
set of assigned items.
Product shape binds through `PRODUCT_DEFINITION_SHAPE` and
`SHAPE_DEFINITION_REPRESENTATION`.
CADIR decision: a body absent from every product definition's body list belongs
to the model in model coordinates. Its shape items occur once in a body
representation linked to the root product's shape representation by
`SHAPE_REPRESENTATION_RELATIONSHIP`, without an occurrence transformation.
Solid items without body placements use
`ADVANCED_BREP_SHAPE_REPRESENTATION`; other items use `SHAPE_REPRESENTATION`
and retain their body placements. Claimed bodies retain their product ownership
and occurrence structure. One local root product owns the unclaimed bodies;
a sole product definition is the root when the occurrence list is empty.
Without a unique local root, a separate model product owns these bodies.
Every body-producing representation,
including `ADVANCED_BREP_REPRESENTATION` and
`GEOMETRICALLY_BOUNDED_SURFACE_SHAPE_REPRESENTATION`, uses the same
source-root-to-body map. An `ADVANCED_BREP_REPRESENTATION` is typed when its
items resolve directly or through a mapped representation to committed
topology roots. Occurrence
transforms compose once from the
product-definition relationship into model space. Mapped representations and
context-dependent relationships that identify one placement apply that
placement once. A mapped occurrence uses a
`PRODUCT_DEFINITION_SHAPE` whose definition is the
`NEXT_ASSEMBLY_USAGE_OCCURRENCE`; its
`SHAPE_DEFINITION_REPRESENTATION` contains the mapped item that identifies the
child representation and its target placement. A mapped item target may be an
`AXIS2_PLACEMENT_3D` or a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`; the mapped
transform is the target transform composed with the inverse mapping-origin
transform. Reused source topology roots of the same root type and shell
orientation reuse their committed body identity. Distinct topology roots
retain their governing root type, even when they share shell carriers.
ISO 10303-44 defines each `NEXT_ASSEMBLY_USAGE_OCCURRENCE` as one individual
constituent occurrence. A second use of the same child is a distinct
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` when position or orientation is assigned.
CADIR decision: a `NEXT_ASSEMBLY_USAGE_OCCURRENCE` relates two product
definitions, so every use of a parent definition has the same children. An
instance at an occurrence path that shows its own bodies
(`ProductDefinition.instance_bodies`) or its own nested placement
(`NestedOverride.transform`) is written as an occurrence of a further
`PRODUCT_DEFINITION` of its prototype's `PRODUCT_DEFINITION_FORMATION`. That
definition holds the instance's bodies, or else its prototype's bodies, and a
copy of each occurrence of its prototype. A copy carries the nested placement
that the instance states for it, and the next step of the path places a further
definition of the same form. The writer records
`product.instance-definition-split` for each definition it adds this way,
naming the path of the instance that definition places. A definition of the
document whose every occurrence now places such a further definition is not
written, nor are the occurrences it owns, so the file has no root that the
document lacks. The first further definition then states the `PRODUCT` and
carries the identifier the prototype would have carried. Bodies of such a
definition that no written definition holds are not written, and the writer
records `product.instance-prototype-bodies-omitted` for that definition. A
path whose steps do not each name an occurrence of the previous step's
prototype is `product.instance-path-unresolved`, and the writer applies
none of it.
ISO 10303-43 defines `representation.items` as `SET[1:?]` and
`representation_map.map_usage` as `SET[1:?]`. A representation may contain
several mapped items, and one representation map may be used by several mapped
items. Each `MAPPED_ITEM` independently maps the source representation from
its mapping origin to its mapping target. Neither multiplicity nor SET member
order selects one mapped item. The mapped-item assembly pattern binds one
occurrence through a separate `SHAPE_REPRESENTATION` containing its mapped
item, with `SHAPE_DEFINITION_REPRESENTATION` and
`PRODUCT_DEFINITION_SHAPE` identifying that occurrence. The
context-dependent pattern binds the occurrence through
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`; its shape relationship uses the child
representation as `rep_1`, the parent representation as `rep_2`, and an
`ITEM_DEFINED_TRANSFORMATION` whose `transform_item_1` is in the child context
and whose `transform_item_2` is in the parent context. The relationship's
`transformation_operator` may instead be a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`
in `rep_2`; it maps from `rep_1` to `rep_2`, and when the relationship endpoints
reverse child and parent (`rep_1` is the parent representation and `rep_2` is
the child representation), the decoder inverts the operator. On schemas that
support 3D transformation operators (all targets except AP203 edition 1), the
writer emits `CARTESIAN_TRANSFORMATION_OPERATOR_3D` attached to the parent's
`SHAPE_REPRESENTATION` for similarity occurrence placements that are not proper
rigid, and charges `occurrence.placement-not-rigid` when AP203 edition 1 or a
non-similarity transform prevents emission.

CADIR export decision: Open CASCADE builds a right-handed frame from the axes
of a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`, so it turns a body that the
operator reflects. It also ignores the operator's `scale` or applies its
inverse to the body and to the local origin. The writer therefore states a body
or an occurrence under a similarity that is not a proper rigid motion without
that operator, in every schema:

- **Bodies:** points, curves, surfaces and pcurves are placed, the parameters
  of a line and of each parameter range take the scale, a reflection reverses
  each loop, and the body has no `MAPPED_ITEM`. A procedural carrier with a
  solved form is written as its placed solved carrier, charged
  `geometry.procedural-reduced-to-carrier`. A procedural surface without a
  solved form whose construction has an exact similarity image (`linear_sweep`,
  `extrusion`, `axis_revolution`, `revolution`, `offset`, `parallel_offset`,
  and `subset`) places its construction directly: its directrix or support
  carrier is placed, its sweep direction and axis transform (negating the
  revolved axis under a reflection to keep rotation angles unchanged), and an
  offset distance scales and flips sign when a reflection reverses the placed
  support normal.
- **Occurrences:** each occurrence whose similarity transform `T` is not proper
  rigid factors as `T = R * S`, where `R` is proper rigid and `S` is
  `diag(s, s, s)` or `diag(s, s, -s)` (reflection across the prototype's XY
  plane). The occurrence is written as a rigid `ITEM_DEFINED_TRANSFORMATION`
  for `R` referencing a variant `PRODUCT_DEFINITION` whose cloned bodies carry
  the placed image under `S` (deduplicated across occurrences of the same
  prototype that share the same `(s, reflected)` factor). `S` propagates
  recursively to nested child occurrences so every assembly level uses rigid
  placements, and prototype definitions left unreferenced after splitting are
  pruned. Appearance bindings, presentation layers, source attributes, and
  compatible PMI targets are remapped onto the variant's cloned entities.
  Occurrences carrying nested transform overrides, external storage, or cyclic
  references remain unsplit.

A body with a carrier that has no exact image (such as a subdivision surface or
an opaque procedural surface without a solved form), or an unsplit similarity
occurrence, keeps `CARTESIAN_TRANSFORMATION_OPERATOR_3D` where the schema
supports it and charges `placement.transformation-operator` at Info.

ISO 10303-41 §23.4.4 defines `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` as the
association of a shape-representation relationship with a product-definition
relationship. Its generic entity declaration has no uniqueness proposition for
`represented_product_relation`. The AP214 `coordinated_assembly_and_shape`
rule requires a qualifying context-dependent relationship for each
`NEXT_ASSEMBLY_USAGE_OCCURRENCE`, but does not define precedence between
multiple qualifying relationships. ISO 10303-44 §4.4.8 defines each
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` as one individual constituent occurrence;
distinct uses receive distinct occurrence instances.
ISO/TS 10303-1345:2014-02 §F.2.1 defines the mapped-item and
representation-relationship-with-transformation assembly shapes as two
alternatives and states that mixed combinations are valid. §F.2.2 defines the
mapped-item link through an occurrence-owned `SHAPE_REPRESENTATION`,
`SHAPE_DEFINITION_REPRESENTATION`, and `PRODUCT_DEFINITION_SHAPE`.
§F.2.3 defines the context-dependent link through
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` and the
`representation_relationship_with_transformation` between the child and
parent representations. The standard gives neither alternative precedence.
CADIR decision: the placement of a usage follows the
[order of the placement statements](#order-of-the-placement-statements). The
two alternatives share its first rank. If more than one resolved statement of
that rank names the same usage, the placement is ambiguous even when the
transforms are equal: several relationships between the products' own
representations, several occurrence-owned mapped items, or one of each. The
decoder admits no neutral occurrence for that usage, and retains the
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` and every
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` and occurrence-owned
`SHAPE_DEFINITION_REPRESENTATION` that competes for it as named opaque source
records. The usage gives up with `record.undecoded`, and the give-up names each
of them. The decoder never substitutes an identity transform or selects a
statement from Part 21 record order or numeric entity identifiers.
ISO 10303-43 §4.4.18 defines `representation_map.mapped_representation` as
the representation mapped by a `MAPPED_ITEM`. ISO 10303-41 §23.4.7 defines
`SHAPE_DEFINITION_REPRESENTATION` as the association of a shape representation
with a `PRODUCT_DEFINITION_SHAPE`. CADIR uses the child definition reached by
that representation association as the source identity for an implicit
parent-representation placement. A parent representation's mapped items do
not bind repeated uses of one child definition to individual occurrences.
CADIR admits an implicit placement only when the mapped item's source
representation resolves to exactly one child definition, that child
definition occurs once among the parent's usages, and exactly one distinct
transform is found for it in the parent representation's mapped items. This
binding does not use `representation.items` member order, parent usage record
order, or numeric entity identifiers. If the source identity is not unique or
the qualifying transforms are not unique, no placement is admitted. Repeated
child definitions therefore have no occurrence transform and report
`product.nauo-placement-unresolved` without an occurrence-owned mapped
representation or a context-dependent placement.
ISO/TS 10303-1345 defines the mapped-item assembly link through an additional
separate `SHAPE_REPRESENTATION` with only the `MAPPED_ITEM`; a
`SHAPE_DEFINITION_REPRESENTATION` and a `PRODUCT_DEFINITION_SHAPE` link that
representation to the specific occurrence. ISO 10303-43 requires the mapping
origin to be in the mapped representation context and the mapping target to be
in the context of the representation that directly contains the mapped item. A
`REPRESENTATION_RELATIONSHIP` alone does not make one representation part of
the other. CADIR decision: an occurrence-owned placement candidate is valid
only when its `MAPPED_ITEM` is directly listed by a representation linked to
the occurrence's `PRODUCT_DEFINITION_SHAPE`, whose definition is the
`NEXT_ASSEMBLY_USAGE_OCCURRENCE`. A mapped item listed by an unrelated
representation does not place the occurrence and produces an
assembly-placement loss.
For the implicit parent-representation salvage path, CADIR considers only a
mapped item directly listed by a representation linked to the parent
definition. This salvage rule is not a STEP occurrence association.
CADIR decision: an occurrence placed by this path keeps the inferred
transform, and the decode reports one `product.occurrence-placement-inferred`
note that names every `NEXT_ASSEMBLY_USAGE_OCCURRENCE` so placed.
CADIR decision: for standalone mapped items that resolve to one body, an
identical transform is assigned once to that body's `transform`. Distinct
transforms cannot be represented by one body transform, so CADIR leaves the
body transform unset and reports `AssemblyPlacementsNotTransferred`.
Occurrence-owned mappings retain their occurrence transforms and do not enter
this body-level decision.
Repeated child uses without an
occurrence-specific shape representation remain ambiguous and report the
unresolved placement. A mapping whose origin and target are both 2D placement
or 2D transformation records is presentation geometry and does not change a
body placement. A mapped item directly owned by a drawing graph, or contained
in its geometric or tessellated item sets, is presentation geometry and does
not infer a product body placement.

A user-defined attribute is a `PROPERTY_DEFINITION` whose name is the
attribute name, whose definition is the owner, and that
`GENERAL_PROPERTY_ASSOCIATION`s relate to `GENERAL_PROPERTY`s of the same
name. The owner of a part attribute is a product definition or its
`PRODUCT_DEFINITION_SHAPE`. The owner of an occurrence attribute is a
`NEXT_ASSEMBLY_USAGE_OCCURRENCE` or its `PRODUCT_DEFINITION_SHAPE`. The owner
of a face, edge or body attribute is a `SHAPE_ASPECT` that identifies the
item. A
`PROPERTY_DEFINITION_REPRESENTATION` links it to a representation with one
item, which holds the value. A `DESCRIPTIVE_REPRESENTATION_ITEM` states text
in its description, and a `VALUE_REPRESENTATION_ITEM` a typed value, in their
own attribute after the inherited name. An `INTEGER_REPRESENTATION_ITEM`, a
`REAL_REPRESENTATION_ITEM` and a `BOOLEAN_REPRESENTATION_ITEM` state an
integer, a real and a boolean: after the name in a simple instance, and in a
complex one in the item's own partial or in its `INT_LITERAL`,
`REAL_LITERAL`, `LITERAL_NUMBER` or `BOOLEAN_LITERAL` partial. A
`MEASURE_REPRESENTATION_ITEM` states a number and its unit after the name, or
in its `MEASURE_WITH_UNIT` partial. A property named `semantic text` is a PMI note
(see the notes below). An `attribute validation property` of the product definition states,
in an `INTEGER_REPRESENTATION_ITEM` or `VALUE_REPRESENTATION_ITEM` named
`part user attributes`, the number of the part's user-defined attributes.

The decoder reads each such attribute with a name that is not blank, other
than a note, as a source attribute with the property name and its one
value. Its target is the product definition or the occurrence, or each entity
that the aspect identifies: one source attribute for each, in the order of the
aspect's items (see the shape aspects below). A
`COUNT_MEASURE` value is an integer, or a real where it has a fraction; a
`NUMERIC_MEASURE`, `RATIO_MEASURE` or `POSITIVE_RATIO_MEASURE` value is a
real; a `DESCRIPTIVE_MEASURE`, `LABEL` or `TEXT` value is text.

CADIR decision: the unit of a measure gives its quantity, and the measure type
does not, because a density or an inertia has a `POSITIVE_RATIO_MEASURE` or a
`NUMERIC_MEASURE` with a `DERIVED_UNIT`. The value is in the canonical unit of
that quantity, and the source unit is not kept. A measure whose quantity has no
dimension is a real. The decoder reads an `SI_UNIT` metre, gram, radian,
second, hertz, newton, pascal, joule or watt with any prefix, a
`CONVERSION_BASED_UNIT` of a unit that it reads, a `DERIVED_UNIT` of such units
with integer exponents, and a `RATIO_UNIT`. A unit whose `LENGTH_UNIT`,
`MASS_UNIT`, `PLANE_ANGLE_UNIT`, `TIME_UNIT`, `AREA_UNIT`, `VOLUME_UNIT` or
`RATIO_UNIT` partial disagrees with its quantity is not read. A
`VALUE_REPRESENTATION_ITEM` with another measure type has the one unit of that
kind that the context of its representation assigns.

The decoder reports an attribute that it does not read, whatever its owner,
with `user-attribute.unread` and the attribute name: a name that is
not valid text, a general property of another name, no single linked
representation, a representation without a single item, a measure without a
unit, a unit that it does not read, which the loss names, an item of another
type, an item without a value of its type, or an owner that is not a decoded
part, occurrence or shape aspect. Where some items of an aspect do not decode,
the attribute is on the others and the loss names those items. It compares the
part count of the attribute validation property with the attributes it finds
on the part, read or reported, and reports a difference with
`user-attribute.count-differs`; the counts of each value kind are not
compared, and a count that does not read, or part counts that differ between
properties, with `user-attribute.count-unread`.

The ISO 10303-41 management resources assign categories, contexts, security
classifications, approvals, dates, and persons to products. The decoder reads
them as source attributes of the product definition. An item that is a
`PRODUCT`, a `PRODUCT_DEFINITION_FORMATION`, or a `PRODUCT_DEFINITION` stands
for each product definition of that product, formation, or definition. The
values have a fixed order, and an omitted value stays omitted:

| Source attribute | Record | Values |
| --- | --- | --- |
| `product_category` | `PRODUCT_RELATED_PRODUCT_CATEGORY`, `PRODUCT_TYPE` | name, description |
| `product_category_relationship` | `PRODUCT_CATEGORY_RELATIONSHIP` whose sub-category is such a category | name and description of the parent `PRODUCT_CATEGORY`, name and description of the relationship |
| `mechanical_context` | `MECHANICAL_CONTEXT` of a product | name, discipline type |
| `design_context` | `DESIGN_CONTEXT` of a product definition | name, life cycle stage |
| `security_classification` | `SECURITY_CLASSIFICATION` | level, name, purpose |
| `approval` | `APPROVAL` | status, level |
| `approval_date_time` | `APPROVAL_DATE_TIME` | date |
| `approval_person_organization` | `APPROVAL_PERSON_ORGANIZATION` | role, person and organization |
| `date_and_time_assignment` | date and time assignment | role, date |
| `person_and_organization_assignment` | person and organization assignment | role, person and organization |

An assignment is the `CC_DESIGN_` entity of the AP203 configuration-control
schema or the `APPLIED_` entity of the later application protocols. The two
forms state the assigned record first and the items last. A person and
organization gives the person identifier, last name, and first name, then the
organization identifier, name, and description. The middle names, prefix titles,
and suffix titles that a person states are attributes of their own, whose names
add `.middle_names`, `.prefix_titles`, and `.suffix_titles`. An assignment whose
item is a `SECURITY_CLASSIFICATION` applies to the product definitions of that
classification, and its attribute name has the prefix
`security_classification.`.

A `CALENDAR_DATE` states the year, then the day, then the month: the year is the
attribute that it inherits from `DATE`. A `LOCAL_TIME` states the hour, the
optional minute, the optional second, and a
`COORDINATED_UNIVERSAL_TIME_OFFSET`, whose sense `.AHEAD.` is a positive offset.
A date value is text in the extended format of ISO 8601, such as
`1999-02-28T09:05:07.5-01:00`.

CADIR decision: a management record is read only as a whole. An assignment stays
an opaque record when one of its items is no product record, when a text value
does not decode, or when a date or time component is outside its range. An item
that belongs to a composite layup does not count: the record is read for its
other items, and stays opaque when it has no other item. The records that only
it references stay opaque with it.

The [CAx-IF Recommended Practices for External References
3.1](https://www.mbx-if.org/home/wp-content/uploads/2024/05/rec_prac_ext_ref_v31.pdf)
state a document with these records:

| Record | Fact |
| --- | --- |
| `DOCUMENT_FILE` | identifier, name, and description of a file |
| `DOCUMENT` | identifier, name, and description of a document that is no file |
| `DOCUMENT_TYPE` | type, such as `geometry` |
| `DOCUMENT_REPRESENTATION_TYPE` | `digital` or `physical` |
| `APPLIED_EXTERNAL_IDENTIFICATION_ASSIGNMENT` with the role `external document id and location` | file name, and an `EXTERNAL_SOURCE` with the folder |
| `APPLIED_IDENTIFICATION_ASSIGNMENT` with the role `version` | version |

Three routes link a document to a product definition:

1. A `PROPERTY_DEFINITION` with the name `external definition` has the file as
   its definition, and a `PROPERTY_DEFINITION_REPRESENTATION` relates it to the
   shape representation of the part.
2. An `APPLIED_DOCUMENT_REFERENCE` has the document first and the product
   definition in its items. A `ROLE_ASSOCIATION` gives it the `OBJECT_ROLE`
   `mandatory` or `informative`.
3. An `APPLIED_DOCUMENT_REFERENCE` has a `DOCUMENT` that a
   `DOCUMENT_PRODUCT_EQUIVALENCE` relates to a document product. A
   `PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS` of that product lists the
   files, and its `PRODUCT_DEFINITION_FORMATION` identifies the version.

CADIR decision: a part whose shape is in another file has the storage
`External`. The first route in the list above that applies gives the file, and
the lowest record number decides between links of one route. Routes 2 and 3 apply
only where the reference lists the `PRODUCT_DEFINITION` itself, the role is not
`informative`, the document is a `DOCUMENT_FILE` that is not `physical`, and its
type names no drawing and no specification. The path is the folder and the file
name. A blank file name leaves the source as the path, and a file with neither
has its identifier as the path. A folder that already ends in the file name is
the whole path, and an absolute file name does not take the folder. `/NULL`
states no value. The identifier is the document identifier only where it is not
the path or the file name. The decoder does not open the file.

A definition with a body, a mesh, or a design keeps the storage `Embedded`. A
definition with components keeps them, and `product.external-link-beside-components`
names the file. A part that is the only definition of the exchange becomes a
component of a root definition for the document, with one occurrence at the
identity.

Each link that the storage does not state in full is a source attribute
`document_reference` of the product definition. This applies to a second file, a
drawing, an informative document, and a link with a name, a description, a
source, or a role, type, or representation other than `mandatory`, `geometry`,
and `digital`. The values are, in order: identifier, name, description, type,
representation, location, version, source of the reference, and role.

A reference to an item that is no decoded product definition, and an
`EXTERNALLY_DEFINED_ITEM`, is reported with `document.link-not-represented`. A
document record whose facts no storage and no attribute states stays an opaque
record.

The writer writes an `External` definition as a product with a shape
representation that has only the placement, its occurrences with their
transforms, and the link by routes 1 and 2. It writes the folder with its last
separator as the `EXTERNAL_SOURCE`. A document that has only an identifier has it
as its file name. `product.external-document-reduced` names that change, and a
stamp or an object name, which these records do not state. AP203 edition 1 has no
record for an external file: the writer keeps the product and its occurrences and
reports the link with `occurrence.external-product`, as it does for a link that
names no file. The occurrences of an `External` definition that identifies no
document are not written and report `occurrence.no-writable-product`.

A `MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION` collects styled
items. It is read when its name is blank and its context and each of its items
are read, because it then states nothing more. Otherwise it stays an opaque
record.

Product definitions and product-definition formations use the inherited base
attribute prefix. A direct subtype carries that prefix in its own parameter
list. A multiple-inheritance complex instance uses the parameters of its
`PRODUCT_DEFINITION` or `PRODUCT_DEFINITION_FORMATION` partial. Product
records use the parameters of their `PRODUCT` partial. A presentation layer
item that references a `PRODUCT` expands to every CADIR product-definition
view derived from that product, in source-definition order. This order is a
deterministic projection only; it does not rank the views. A
`PRESENTATION_LAYER_ASSIGNMENT` is the carrier for layer membership and layer
visibility. Its `name` is a `label` and may be empty. A valid assignment has
at least one assigned item. `INVISIBILITY` targeting that assignment sets the
layer's `visible=false`; it does not hide the assigned model or presentation
items.
The writer emits one assignment and a layer-targeted `INVISIBILITY` for each
emitted hidden layer on schemas that support visibility. A target schema that
does not support `INVISIBILITY` reports
`presentation.hidden-layer-visibility-unsupported`, and a hidden layer with no
emitted assignment reports `presentation.hidden-layer-omitted`.
CADIR decision: the mesh of a body has no visibility of its own. The writer names
the mesh of a hidden body in the `INVISIBILITY` that hides the body. The reader
accepts such a target where the body is hidden too, and charges `decode.warning`
where it is not.
An `INVISIBILITY` targeting a `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM` whose
single-element `style_context` names an occurrence's
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` (or the unique
`REPRESENTATION_RELATIONSHIP` of that `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`)
sets that occurrence's `visible=false`. On schemas that support visibility (all
targets except AP203 edition 1), the writer emits a `NULL_STYLE`-assigned
`STYLED_ITEM` on the child's origin placement, a
`CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM` whose `style_context` names the
occurrence's `CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`, a
`MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION` holding those styled
items, and an `INVISIBILITY` targeting the
`CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM`; it charges
`occurrence.metadata-omitted` when the schema does not support visibility or the
occurrence's relationship is not emitted.
STEP has no layer hierarchy. The writer writes a sublayer as a top-level
layer, hidden where it or a layer above it is hidden, and reports
`layer.hierarchy-flattened`.

The writer writes each declared measure whose basis is a validation value as
a geometric validation property, in the form the reader reads, to every
target schema except AP203 edition 1: one `PROPERTY_DEFINITION` named
`geometric validation property` whose description is the measure's label,
or unset without one, linked by a `PROPERTY_DEFINITION_REPRESENTATION` to a
`REPRESENTATION` in the model context that holds the one item. A volume is a
`MEASURE_REPRESENTATION_ITEM` named `volume measure` with a `VOLUME_MEASURE`
in a `DERIVED_UNIT` of the model's length unit cubed; the solid, wetted and
sheet areas are `surface area measure`, `wetted area measure` and
`independent surface area measure` with an `AREA_MEASURE` in that unit
squared; the solid and sheet centroids are `CARTESIAN_POINT`s named
`centre point` and `surface centre point` in the context's length unit. The
property's definition is the `PRODUCT_DEFINITION_SHAPE` of a written product
definition for a measure of that definition, and of the document's product
definition for a measure of the one product definition of a document that
states no product structure. For a measure of bodies it is a `SHAPE_ASPECT`
of the shape of the one written product definition that owns them all, or of
the document's product definition where the document states no product
structure. The aspect identifies the items of the bodies in each
representation that holds them: the shape representation of the definition
or a representation related to it. In AP242, one item of a representation
is identified by a `GEOMETRIC_ITEM_SPECIFIC_USAGE`, and several by one
`ITEM_IDENTIFIED_REPRESENTATION_USAGE` whose identified item is a
`SET_REPRESENTATION_ITEM` of them, since ISO 10303-43 admits one usage of an
aspect in a representation. In AP203 edition 2 and AP214, which the writer
gives no `SET_REPRESENTATION_ITEM`, each item has its own
`GEOMETRIC_ITEM_SPECIFIC_USAGE`. Points and wires that
stand for lost region topology are not identified. The bodies are written
without a placement. The writer reports each other measure with
`validation.declared-measure-not-written`: the target schema AP203 edition 1,
a basis that is not a validation value, a state target, a target that names
no bodies or does not resolve, a product definition that is not written,
bodies that are not all bodies of one product definition, or a target body
that is not written, is written in a placement or as its image under a scale
or a reflection, since a measure of bodies holds in their own coordinates, or
whose items are outside the definition's shape representations. It reports the precision of a written
measure with `validation.declared-measure-precision-omitted`.

A shape representation contains at least one representation item. In a
complex instance, its name, item list, and context use the populated
`REPRESENTATION` partial; an empty inherited subtype partial does not replace
those attributes. The two items of an `ITEM_DEFINED_TRANSFORMATION` belong to
the two representations connected by its representation relationship. An
ISO 10303-43 representation relationship with an
`ITEM_DEFINED_TRANSFORMATION` binds `transform_item_1` to `rep_1` and
`transform_item_2` to `rep_2`. ISO/TS 10303-1345 defines the occurrence
convention as child in `rep_1` and parent in `rep_2`: `transform_item_1` is in
the child frame and `transform_item_2` is in the parent frame.
CADIR decision: for a child-to-parent occurrence relationship, the placement
is `transform_item_2` composed with the inverse of `transform_item_1`. If the
relationship endpoints are parent-to-child, CADIR swaps the two items before
computing that same child-to-parent transform. Neither endpoint order nor
item order is ignored; an endpoint pairing that is absent or ambiguous leaves
the placement unresolved, except for a usage that relates a product definition
to itself, as stated below.
Rule WR2 of ISO 10303-43 `representation_relationship_with_transformation`
requires `rep_1` to use `transform_item_1` and `rep_2` to use
`transform_item_2`. The items are crossed where `rep_2` alone lists
`transform_item_1` and `rep_1` alone lists `transform_item_2`. CADIR decision:
where the items are crossed and exactly one of them equals the identity
transform, the other item is taken as the pose of the component in the assembly
(open item PS-6545). Identity is compared exactly, with omitted axes at the
defaults of ISO 10303-42, so a small displacement or rotation counts as a pose
and not as the identity. This charges `product.occurrence-placement-inferred`,
naming the item that was taken as the pose and stating that this is assumed.
Where both items differ from the identity, the endpoint order is kept and,
where the opposite order gives another placement,
`product.occurrence-placement-inferred` states that the placement is not
decided. Where both items equal the identity, no loss is charged. A relation
whose items are not crossed follows the endpoint order without this rule, also
where one item equals the identity. This rule applies before placement
statements are compared, so it affects agreement and contradiction checks
between statements of one usage. Both the product tree and the
configuration-control record take the same placement.
An occurrence placement belongs to its defining relationship and representation
context. The endpoints of the `SHAPE_REPRESENTATION_RELATIONSHIP` that a
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` names are `rep_1`, the shape
representation of the related product definition (the component), and `rep_2`,
the shape representation of the relating product definition (the assembly). An
empty inherited subtype partial has no endpoints and creates no edge. In a
complex instance, endpoint attributes come from the inherited
`REPRESENTATION_RELATIONSHIP` partial when the subtype partial has no
parameters. For an occurrence relationship, the transform maps the child
representation to the parent representation.

An endpoint can be a representation that no `SHAPE_DEFINITION_REPRESENTATION`
names, and that an untransformed `SHAPE_REPRESENTATION_RELATIONSHIP` joins to
the representation of the product definition. ISO 10303-43 §4.2 relates the
elements of different representations that have the same context, and the
[CAx-IF Recommended Practices for Alternative Shapes
1.0](https://www.mbx-if.org/home/wp-content/uploads/2025/10/rec_prac_alt_shapes_v1.pdf)
§5.1 states that shape representations in one geometric context are positioned
in the same way. §5.2 relates separate contexts by a
`REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION` with a unit transformation.
CADIR decision: such an endpoint stands for the one definition representation
that it reaches, and the usage that the
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` names still has to have that
definition as its component or its assembly. The endpoint's group is every
representation that untransformed `SHAPE_REPRESENTATION_RELATIONSHIP` records
join to it, in either direction:

- **One context:** where the endpoint and the definition representation name
  the same context instance, the placement is stated.
- **Two contexts:** the relation of the two frames is not stated. CADIR takes
  them as equal and charges `product.occurrence-placement-inferred`.
- **Cycle:** a group with more than one path between two of its members leaves
  the endpoint unresolved. Several untransformed records between the same two
  representations are one link.
- **Several definitions:** a group with more than one representation that a
  `SHAPE_DEFINITION_REPRESENTATION` names leaves the endpoint unresolved. This
  covers a path through another product, and a child and a parent in one group.
- **Transformation:** a `REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION` that
  joins two members of the group, directly or over other representations, states
  a second relation of their frames beside the untransformed links, and leaves
  the endpoint unresolved. One that joins the child and the parent beside the
  occurrence relationship does the same. The reader does not compare the
  transformation with the links, so a unit transformation, which agrees with
  them, has the same result. The relationship of a usage places a component,
  and counts as such a transformation only where it joins two members of one
  group. A group does not extend over a transformation or over a plain
  `REPRESENTATION_RELATIONSHIP`.

If neither order of the endpoints identifies the child and parent
representations, the relationship states no placement. The same holds where both
orders do, except for a usage that relates a product definition to itself: there
CADIR takes `rep_1` as the component, as ISO/TS 10303-1345 does, and charges
`product.occurrence-placement-inferred` where the opposite order gives another
placement.

An `ADVANCED_BREP_SHAPE_REPRESENTATION` contains at least one
`MANIFOLD_SOLID_BREP` or `MAPPED_ITEM`. Manifold solid B-reps, mapped items,
and `AXIS2_PLACEMENT_3D` records form its item set. Its solid shells contain
`ADVANCED_FACE` records. A mapped item in this representation maps another
`ADVANCED_BREP_SHAPE_REPRESENTATION`. A placement-only representation does
not satisfy the required solid-or-mapped-item member. Solid and non-solid geometry can
belong to separate representations joined by a
`SHAPE_REPRESENTATION_RELATIONSHIP`.

### Order of the placement statements

Several records can state a placement for one
`NEXT_ASSEMBLY_USAGE_OCCURRENCE`. CADIR decision: the strongest rank that states
one placement places the usage.

| Rank | Statement | Loss that the rank charges when it places the usage |
| --- | --- | --- |
| 1 | Relationship between the two products' own representations, or a `MAPPED_ITEM` in the representation of the usage | none |
| 2 | Relationship through a linked representation, in one context | none |
| 3 | Relationship through a linked representation, in two contexts | `product.occurrence-placement-inferred` |
| 4 | `MAPPED_ITEM` in the representation of the assembly | `product.occurrence-placement-inferred` |

- **Several statements of one rank:** at rank 1 the usage is ambiguous, also
  when the statements are equal, and no lower rank places it. At rank 2 or
  rank 3, statements that all equal the first one in record order count as one
  statement and no record of that group gets a contradiction loss; otherwise
  the rank states nothing, and the next rank decides. At rank 4, equal mapped
  items of the assembly count as one statement; otherwise the rank states
  nothing.
- **Another placement:** each statement of another rank that differs from the
  placement charges `product.occurrence-placement-contradicted`, which names it.
  A `MAPPED_ITEM` of the assembly names no usage, so its difference from rank 1
  charges nothing. Two placements are equal where their translations agree
  within 0.001 mm and the images of the axes within 4e-6. Two placements each
  compose two written directions; with six decimals each direction can be off
  by at most 0.87e-6, which gives about 3.5e-6. The distance limit does not grow
  with distance, because the same comparison decides whether two statements
  count as one, and a growing limit could join two distinct placements. A file
  with six decimals and items far from the origin can therefore get
  `product.occurrence-placement-contradicted`; that loss is true there, because
  the file states two different numbers.
- **No placement of its own:** a record that names the usage and for which no
  placement resolves states nothing. Where another statement places the usage,
  it charges `product.occurrence-placement-unread`, which names the record.
- **No statement:** the occurrence has no placement and charges
  `product.nauo-placement-unresolved`, which names the records that state none.

The document and the configuration-control record take the same answer. A usage
that has no occurrence, because its definition is its own component or no root
definition reaches it, keeps its placement in the record.

### Tessellated representations

Exact and tessellated representations of one product remain linked when their
source item has one exact body owner. A tessellated solid, shell, or shape
representation may list a supported triangulated item directly or through a
tessellated geometric set. A product-linked shape representation supplies a
declaration. CADIR seeds the product-linked representation set from
`SHAPE_DEFINITION_REPRESENTATION` whose definition is a
`PRODUCT_DEFINITION_SHAPE`, then follows the undirected endpoint graph of untransformed
`SHAPE_REPRESENTATION_RELATIONSHIP` records (`REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION`
links are excluded, consistent with product ownership resolution). A plain
`REPRESENTATION_RELATIONSHIP` does not extend this set. This remains true when
its endpoints are shape representations, because the generic relationship
does not assign product ownership. A complex typed instance uses the endpoint
parameters inherited from its `REPRESENTATION_RELATIONSHIP` partial.
An exact body link or typed shape-representation relationship supplies the
body owner to every supported leaf in the item graph. An isolated shape
representation is also admitted when its supported item identities are listed
by a product-linked shape representation. A shape representation without a
product link, shared product-linked items, or a typed shape-representation
link remains a detached source association. A missing or ambiguous owner
detaches the tessellation, retains its source item association, and records a
`ReferenceGraphNotClosed` loss.
`TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS` uses the inherited
representation name, item set, and context for the same ownership rules. Its
accuracy-specific record remains source-native while the supported tessellated
items transfer.
`SHAPE_REPRESENTATION_WITH_PARAMETERS` uses the inherited representation name,
item set, and context. Its item set contains descriptive representation items,
directions, measure representation items, and placements. The reader applies
its context to reachable item units and uses its item set for inherited
representation membership, including validation properties. Unsupported item
semantics remain source-native.
ISO 10303-42 §6.4.64 defines `COMPLEX_TRIANGULATED_FACE` and §6.4.71 defines
`COMPLEX_TRIANGULATED_SURFACE_SET` as tessellated geometry arranged in triangle
strips and triangle fans. `triangle_strips` and `triangle_fans` are lists of
integer-index lists; each sublist supplies the vertex order through the
`COORDINATES_LIST` or `pnindex` table, and each sublist has at least three
indices. The point order shown in Figure 32 expands a strip row
`v[0]...v[n]` into `[v[i], v[i+1], v[i+2]]` for even `i` and
`[v[i+1], v[i], v[i+2]]` for odd `i`. A fan row expands into
`[v[0], v[i], v[i+1]]` for `i` from 1 through `n - 2`. Tessellated indices are
one-based. PNINDEX maps local points to shared coordinates. Triangle and fan
indices address local points in listed order. A normal aggregate of length one
applies to every local point; other normal aggregates align with the local
point table.

CADIR decision: a strip or fan row with fewer than three indices, or with a
value that is no index, is invalid and is skipped, and
`tessellation.row-invalid` reports it. Valid rows in the same complex
triangulated entity still transfer; the decoder does not invent a triangle from
an invalid row.
`TESSELLATED_CURVE_SET` uses its `COORDINATES_LIST` and one-based `line_strips`
indices to transfer each strip as a separate polyline carrier. The reader does
not join strips or invent source parameters or a chordal bound.

`TESSELLATED_ANNOTATION_OCCURRENCE` carries a tessellated geometric set;
supported triangulated descendants transfer as detached tessellations. ISO
10303-42 §6.4.54 defines `REPOSITIONED_TESSELLATED_ITEM.location` as a
required `AXIS2_PLACEMENT_3D` and defines that placement as the origin and axis
system for the referenced point coordinates. A valid repositioned item applies
that placement, including nested repositioning, to a detached leaf. Detached
annotation leaves do not require an exact body owner and do not produce a
body-association loss. The placement applies in the same way to the line strips
of a `TESSELLATED_CURVE_SET`. Unsupported annotation wrappers and unsupported
descendants remain native records. If one detached leaf is reached through
multiple distinct placement transforms, no transform is selected, source
coordinates remain, and `tessellation.placement-ambiguous` is recorded. An
occurrence that draws a curve set directly places it at the identity. A curve
set in that state belongs to no presentation.

CADIR placement admission requires the location reference to resolve to an
`AXIS2_PLACEMENT_3D` whose location is a valid three-dimensional point. A
missing slot, wrong entity type, or invalid placement location is unresolved.
In that case, the leaf remains in its inherited or source coordinate frame
(an unresolved inner repositioning does not apply an outer placement alone; a
valid inner placement remains valid for its own occurrence), the repositioned
wrapper remains native data, and `tessellation.placement-unresolved` is
recorded. The decoder never substitutes
an identity placement or selects a placement by source order. A Part 21
reference to an absent local instance is a structural reference error and does
not reach this decoder decision.

### Styles, colors, and visibility

Styles resolve from a styled item through presentation assignments to color.
A style on a `GEOMETRIC_SET` or `GEOMETRIC_CURVE_SET` applies to each member,
and its style domain derives from those members; a point-only set uses
point-style semantics. Empty and NULL style assignments leave appearance
unchanged. Independent effective styles on one face or body retain every
appearance binding. `SURFACE_STYLE_TRANSPARENT` in a
`SURFACE_STYLE_RENDERING_WITH_PROPERTIES` sets the neutral alpha to
`1 - transparency`; zero is opaque and one is fully transparent. The first
binding on a face or body gives its color. Styles with conflicting colors
produce a metadata loss. A direct `STYLED_ITEM` or
`OVER_RIDING_STYLED_ITEM` still owns its curve, point, or surface target when
the assignment has no resolvable colour. `INVISIBILITY` targeting a styled item
sets `visible=false` on every appearance binding for that styled-item identity;
targeting a base styled item also hides bindings emitted for its overriding
styled items.

ISO 10303-46 makes `presentation_style_assignment.styles` a SET. Its WR1
forbids repeating a style type except `EXTERNALLY_DEFINED_STYLE` and
`SURFACE_STYLE_USAGE`; WR2 permits at most two `SURFACE_STYLE_USAGE` values;
WR3 requires two such values to apply to opposite surface sides.
`surface_side_style.styles` contains at most one value of each style type, and
ISO 10303-46 §6.4.62 defines
`surface_style_rendering_with_properties.properties` as `SET[1:2] OF
rendering_properties_select`; WR1 requires all property values to have
different types. Section 6.4.65 defines `SURFACE_STYLE_TRANSPARENT` and
restricts `transparency` to `0.0..1.0`. A valid rendering therefore has at most
one transparency property, and no transparency precedence is defined for a
second value. Distinct surface sides are handled by the CADIR side projection
above. The format does not define a color or transparency precedence for other
applicable style characteristics.

CADIR decision: if a malformed rendering record contains multiple
`SURFACE_STYLE_TRANSPARENT` values in `0.0..1.0`, or none in that range and
multiple finite values outside it, the decoder retains the resolved color,
omits transparency for that rendering, and records
`presentation.surface-transparency-conflict`. It never selects a value from
the SET serialization order. A sole value inside the range is the transparency
of the rendering, also beside values outside the range. A sole finite value
outside the range, with none inside it, is read as the nearer end of the range:
0 for a negative value and 1 for a value above 1.
`presentation.surface-transparency-out-of-range` names each value outside the
range where a transparency transfers. The standard gives no meaning to such a
value (open item AP-15).

ISO 10303-46 lists the members of `surface_style_element_select`; a
transparency enters a surface side style as a `rendering_properties_select`
value of a `SURFACE_STYLE_RENDERING_WITH_PROPERTIES`. CADIR decision: a
`SURFACE_STYLE_TRANSPARENT` listed directly in `surface_side_style.styles`
leaves the resolved color opaque, and the decoder records
`presentation.surface-transparency-misplaced`.

ISO 10303-46 §6.3.35 defines `surface_side` as `.POSITIVE.`, `.NEGATIVE.`,
and `.BOTH.`. `.POSITIVE.` is the side in the surface-normal direction,
`.NEGATIVE.` is the opposite side, and `.BOTH.` is both sides. Section 6.4.66
defines `SURFACE_STYLE_USAGE` as applying its `surface_side_style` to the
positive side, negative side, or both sides. Section 6.4.46 defines the
assignment's `styles` as a SET; WR2 permits at most two
`SURFACE_STYLE_USAGE` instances and WR3 requires two instances to specify
opposite sides. These rules define side applicability. They do not provide an
aggregate-order or neutral-IR colour precedence.

CADIR decision: one neutral surface color cannot represent separate positive
and negative appearances. The scalar projection therefore ranks
`SURFACE_STYLE_USAGE` as `.BOTH.` before `.POSITIVE.` before `.NEGATIVE.`.
It applies this projection independently of SET serialization order. The
ranking is a CADIR projection, not a STEP precedence rule.

The Part 46 `surface_side` enumeration has no value other than `.POSITIVE.`,
`.NEGATIVE.`, or `.BOTH.`. CADIR treats a `SURFACE_STYLE_USAGE` with a missing,
non-enumeration, or other enumeration value as an invalid style branch. The
decoder records `presentation.surface-side-invalid`, does not use that branch
for neutral color or appearance bindings, and retains the usage and its
untyped style descendants as native STEP records. A valid sibling usage in the
same style assignment remains eligible for the CADIR side projection. This is
a CADIR admission decision for invalid source data; it is not a fourth side
meaning.

ISO 10303-46 §6.2 states that it does not define the effect of a style
conflict, including the case where one `representation_item` is used by
several independent `STYLED_ITEM` instances. The `styles` attributes of
`presentation_style_assignment` and `STYLED_ITEM` are SET aggregates. The
`STYLED_ITEM` WR1 permits one style assignment, or more than one only when all
assignments are `PRESENTATION_STYLE_BY_CONTEXT` instances. No aggregate
position therefore selects one independent unscoped style over another.
`PRESENTATION_STYLE_BY_CONTEXT` applies only in its `style_context`.
`OVER_RIDING_STYLED_ITEM` is the explicit precedence relation: its style takes
precedence over its `over_ridden_style` when both are included in one
presentation.

CADIR decision: the scalar surface projection ranks the side policy before
color. Independent effective styled items without an override relation have
equal scalar rank. The projection does not use source instance order or alpha
to choose between different RGB colors. Equal-rank candidates with different
RGB colors retain every source style through its appearance binding, and
produce `presentation.conflicting-scalar-colors`.
Where one `STYLED_ITEM` holds equal-rank candidates with different RGB
colors, that styled item gives up with `record.undecoded`.
When equal-rank candidates have the same RGB color, the projection retains the
lower alpha so a rendering transparency property is not lost beside an opaque
fill color. The display color of the face or body states it where the first
binding does not. Independent effective styled items retain separate appearance
bindings.

CADIR export decision: the STEP writer gives each face the colour that
`CadIr::effective_display_color` resolves for it outside a placed instance: the
statement on the face, else that on its body, else that on the definition that
owns the body. On one of them the display colour stands before a binding, and
the first binding stands before the later ones. The `COLOUR_RGB` name is that of
the appearance with this colour. A binding with another base colour or another
name is not written, and `appearance.binding-target-conflict` names it with its
target.

On every target schema that defines presentation overrides (AP203 edition 2,
AP214, and AP242 editions 1, 2, and 3), the writer emits a binding with an
occurrence `path` and no `state` or step `configuration` as a
`CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM` whose `style_context` is the
root-to-leaf list of `REPRESENTATION_RELATIONSHIP` entities from the
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` records along the path, overriding the
target's base `STYLED_ITEM` (or a `NULL_STYLE` base `STYLED_ITEM` when the
target has no unscoped style). When a body has an occurrence-scoped override,
the writer places the body's base `STYLED_ITEM` on the body item itself rather
than copying it onto uncoloured faces, so face colours keep precedence on every
occurrence and the override applies to the body in that occurrence alone. A
conflicting second override on the same target and path reports
`appearance.binding-target-conflict`. On AP203 edition 1, or when a binding
has a `state` or step `configuration`, a dangling or discontinuous path, or a
path whose final prototype does not own the targeted entity, the writer fails
closed rather than styling the shared definition, and
`appearance.binding-instance-omitted` names it. Configuration-specific styles
remain separate from occurrence-specific overrides. A styled item is hidden
where any binding on its face or on the body hides it.

For presentation layers, when a layer item names an occurrence `path` and no
`state` or step `configuration` on a schema that supports
`CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM`, and the paths for that item do not
cover every emitted direct occurrence of its owning definition, the writer
emits a `NULL_STYLE` `CONTEXT_DEPENDENT_OVER_RIDING_STYLED_ITEM` scoped to
that path and assigns it to `PRESENTATION_LAYER_ASSIGNMENT` so both layer
membership and `INVISIBILITY` remain restricted to that occurrence without
creating a colour binding. Where all direct occurrences of a definition share
the item, where the target schema is AP203 edition 1, or where a path cannot
be resolved strictly, the writer assigns the definition's item and reports
`layer.item-instance-widened` naming the affected item and path.

Visibility remains binding-level and does not change visibility on a shared
geometry carrier. The writer emits binding-specific `INVISIBILITY` records for
emitted hidden styled items on schemas that support visibility; unsupported
schemas report `presentation.hidden-appearance-visibility-unsupported`. ISO
10303-46 assigns a `PRESENTATION_STYLE_BY_CONTEXT` to a representation item
and applies it only in its `style_context`. `style_context` can be a `group`,
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION`, `PRESENTATION_LAYER_ASSIGNMENT`,
`PRESENTATION_SET`, `REPRESENTATION`, `REPRESENTATION_ITEM`, or
`REPRESENTATION_RELATIONSHIP`. A `STYLED_ITEM` with more than one style uses
only context-qualified styles. ISO 10303-43 relates an item to a
representation context when the item is directly in a representation for that
context or is reached through any number of intervening representation or
founded items. The `style_context` reference is the branch discriminator;
direct membership in a representation does not select a context-qualified
style branch. Distinct contexts have no format-defined precedence.

CADIR decision: an `OVER_RIDING_STYLED_ITEM` suppresses its `over_ridden_style`
only when it transfers and both its context and its styled target cover the
overridden style's context and target. An override that does not transfer,
restricts an unscoped style to a placed occurrence, or targets a sub-item such
as one face of a styled solid keeps the overridden style in place for uncovered
targets and contexts.

When `PRESENTATION_STYLE_BY_CONTEXT.style_context` is a
`CONTEXT_DEPENDENT_SHAPE_REPRESENTATION` whose `PRODUCT_DEFINITION_SHAPE` names
an admitted occurrence (`NEXT_ASSEMBLY_USAGE_OCCURRENCE`,
`SPECIFIED_HIGHER_USAGE_OCCURRENCE`, or `MULTI_LEVEL_REFERENCE_DESIGNATOR`), no
presentation context choice is required because the neutral `InstanceTarget`
states the occurrence path directly. For nested components, the path starts at
the definition that holds the occurrence and descends to the target's owning
definition when the context names an enclosing subassembly. Bindings on bodies
and tessellations with an occurrence path carry `Nearest` precedence so a face
colour keeps precedence under an occurrence colour.

The STEP decoder has no requested presentation context for the remaining members
of `style_context_select` (`GROUP`, `PRESENTATION_LAYER_ASSIGNMENT`,
`PRESENTATION_SET`, `REPRESENTATION`, `REPRESENTATION_ITEM`, and
`REPRESENTATION_RELATIONSHIP`) or for an unresolved occurrence context. It
retains those context-qualified style branches and their owning styled items as
named opaque source data, and the styled item gives up with `record.undecoded`.
The give-up names each unsupported context-qualified style and its context. The
decoder emits no neutral appearance for an unavailable or unselected context and
does not infer a selection from direct membership. An unscoped sibling style may
transfer independently. An `ANNOTATION_PLANE` owns each referenced surface
carrier. A native presentation carrier without a neutral geometry arena retains
its carrier identity as the style target.

### Shape aspects, datums, and semantic PMI

A `SHAPE_ASPECT` identifies geometric items by
`GEOMETRIC_ITEM_SPECIFIC_USAGE` or `ITEM_IDENTIFIED_REPRESENTATION_USAGE`
records whose `definition` is the aspect. Their `identified_item` is one item, a
list, a set, or a `SET_REPRESENTATION_ITEM`.
`item_identified_representation_usage` UR1 and UR2 permit one record for each
pair of `used_representation` and `definition`.
An aspect consists of other aspects by `SHAPE_ASPECT_RELATIONSHIP`, the whole as
`relating_shape_aspect`. `COMPOSITE_SHAPE_ASPECT` and its subtypes consist of
their members. A `DATUM` is established by the `DATUM_FEATURE` that a
relationship relates to it, or by its `DATUM_TARGET` records where it has no
feature. A `DERIVED_SHAPE_ASPECT` is computed from its related aspects and does
not consist of them. A `COMPONENT_PATH_SHAPE_ASPECT` is its
`component_shape_aspect` in the occurrence that its `location` names. The
`location` is one `NEXT_ASSEMBLY_USAGE_OCCURRENCE` or a
`MULTI_LEVEL_REFERENCE_DESIGNATOR` with a list of them from the root.

CADIR decision: the targets of an annotation are the items of the aspect that
its attribute names, in the order of the usage records, each once in each
component that the aspects name. An item that is a `GEOMETRIC_SET` or a
`GEOMETRIC_CURVE_SET` stands for its members, and it does not decode when a
member does not. The items of
a plain aspect with no usage of its own are those of the aspects it relates to.
Where the direction of the relationships gives an aspect no part, its parts are
the aspects with usages of their own that relate to it, and
`pmi.aspect-direction-assumed` reports it. A datum is not a part of the feature
that establishes it. A datum feature with no usage and no part of its own takes
the items that the usages of its datum identify when it names exactly one datum
as related, no other datum relates to it, and each item of each usage of that
datum decodes. `pmi.datum-feature-items-assumed` reports it (open item AP-19).
A datum target is not a part of the feature on which it
lies, and a member of a composite takes no part in this way.
An aspect, or a part of one, that identifies no decoded item is one unresolved
target that names it and reports `pmi.aspect-unresolved`. An item that does not
decode as topology, a carrier or a mesh reports the same code, and its usage remains
a named opaque record.

A note is a `PROPERTY_DEFINITION` named `semantic text` (CAx-IF AP242 PMI
Recommended Practices 4.1 §7.4). Its definition is what the note applies to: a
`SHAPE_ASPECT`, or a `PRODUCT_DEFINITION_SHAPE` for a note on the part. A
`PROPERTY_DEFINITION_REPRESENTATION` links it to a representation whose
`DESCRIPTIVE_REPRESENTATION_ITEM`s each state a line, or several lines with line
feeds, and a `GENERAL_PROPERTY_ASSOCIATION` relates it to a `GENERAL_PROPERTY`
of the same name. An older form has no property name, and its definition is a
`SHAPE_ASPECT` with the description `NOTE`. A source also writes the parts of a
dimension in this form, with the name of the dimension, such as
`Oriented Linear Dimension.1`, as the name of each item.

CADIR decision: a note is a `Note` annotation. Its text is the items in the order
of the file with a line feed between them, and symbols such as `#{diameter}` and
private-use characters stay as they are stated. `REPRESENTATION.items` is a set,
so `pmi.note-line-order-assumed` reports the order of a note with several items
(open item AP-20).
The name of the annotation is the one name that all the items have. Items with
different names give no name and remain named opaque records. The targets are
those of the aspect, or the product definition, or the occurrence whose
`PRODUCT_DEFINITION_SHAPE` the property names. A definition that is none of these
is one unresolved target and reports `pmi.aspect-unresolved`. Items named as a
dimension are not a note: the records remain named opaque records, and
`pmi.dimension-text-unread` reports the dimension. A property with no single
representation, with an item of another type, or with no text reports
`pmi.note-unread`.

ISO 10303-47 defines `DATUM` as a `SHAPE_ASPECT` subtype with the
explicit `identification` attribute. A simple `DATUM` instance lists the
inherited `name`, `description`, `of_shape`, and `product_definitional`
attributes and then `identification` as its fifth attribute. In external
mapping, the `DATUM` partial supplies `identification`; the inherited
`SHAPE_ASPECT` partial supplies `name`, `description`, `of_shape`, and
`product_definitional`. A datum requires
an empty `name` and `product_definitional = .F.`. CADIR reads these fields by
partial name and does not use the first complex partial as an attribute source. A complex datum
therefore retains its `identification` even when a recoverable noncanonical
partial order places `DATUM` after another partial.
A dimension is an instance of `DIMENSIONAL_SIZE`, `DIMENSIONAL_LOCATION`,
`ANGULAR_SIZE`, `ANGULAR_LOCATION`, `DIRECTED_DIMENSIONAL_LOCATION`, or an entity
whose name begins with `DIMENSIONAL_SIZE_`, `DIMENSIONAL_LOCATION_`,
`ANGULAR_SIZE_`, or `ANGULAR_LOCATION_`, such as `DIMENSIONAL_SIZE_WITH_PATH` or
`DIMENSIONAL_LOCATION_WITH_DATUM_FEATURE`. A record named `DIAMETER_SIZE` or
`RADIUS_SIZE` is a diameter or radius size dimension. A
`DIRECTED_DIMENSIONAL_LOCATION` is a location dimension directed from its
`relating_shape_aspect` to its `related_shape_aspect`.

`DIMENSIONAL_SIZE.applies_to` names the one aspect of a size.
`DIMENSIONAL_LOCATION` is a `SHAPE_ASPECT_RELATIONSHIP` whose two aspects are
the sides of the location; `dimensional_location` WR1 requires two different
aspects. A simple instance of a `_WITH_DATUM_FEATURE` subtype lists the four
`SHAPE_ASPECT` attributes before those of the dimension. The `path` of
`DIMENSIONAL_SIZE_WITH_PATH` and `DIMENSIONAL_LOCATION_WITH_PATH` is an aspect
along which the dimension measures. `ANGULAR_SIZE.angle_selection` and
`ANGULAR_LOCATION.angle_selection` are `EQUAL`, `LARGE` or `SMALL`.

CADIR decision: the targets of a location are those of its relating aspect,
then those of its related aspect, and the number of the first is `first_side`.
A location whose two attributes name one aspect states no `first_side` and
reports `pmi.location-sides-unstated`. A dimension with an attribute that names
no shape aspect reports it too, and states `unstated: members`. A dimension with a path is a curve
length along the items of that path. A path, an angle selection or a side that
the kind of the dimension does not admit is reported.

A complex dimension uses its dimensional partial for its kind and all inherited
partials for its name, targets, and characteristic value. Dimensions of CADIR kind size,
location, diameter, radius, spherical diameter, and spherical radius carry
length measures, and dimensions of CADIR kind angular carry plane-angle
measures. When the nominal or limits of a dimension disagree with its kind or
with each other, CADIR keeps the first of these readings that is valid: the
kind `other`, named by the dimensional entity in lower case, with the limits;
the dimension's kind without the limits; the kind `other` without the limits.
ISO 10303-47 defines `DIMENSIONAL_CHARACTERISTIC_REPRESENTATION` as the
association of a dimension with its explicit representation. Its
`SHAPE_DIMENSION_REPRESENTATION.items` attribute is a `SET[1:?]` of
`shape_dimension_representation_item`; the item alternatives include
`MEASURE_REPRESENTATION_ITEM` and `COMPOUND_REPRESENTATION_ITEM`, so the
serialized aggregate order has no meaning. CAx-IF AP242 PMI Recommended
Practices 4.1 §5.2.1 identifies a nominal value by a
`MEASURE_REPRESENTATION_ITEM` whose inherited `REPRESENTATION_ITEM.name` is
`nominal value`, and requires that value even when no range is present. For a
value range, §5.2.4 identifies the items by `nominal value`, `upper limit`, and
`lower limit`.
The item names are case-insensitive. One item named `nominal value` supplies
an explicit nominal. One `lower limit` item and one `upper limit` item supply
absolute lower and upper limits, in compatible measure units. The lower limit
is at most the upper limit. Limit values are not signed deviations from a
nominal. CADIR decision: the deviation of a limit is the shortest decimal that
gives the limit when it is added to the nominal. Equal limits state no tolerance
and stay native. The bounds are independent of the nominal. Multiple items with the
same role are ambiguous. An incomplete pair does not define limits. An unnamed
measure supplies a nominal only when it is the sole measure outside the limit
items. Aggregate order and entity identity do not assign measure roles.
Complex measure records referenced by a characteristic representation are
typed measure carriers.
The name of a `DIMENSIONAL_SIZE` distinguishes `diameter`, `radius`,
`spherical diameter`, `spherical radius`, and `curve length`. Each has a length
quantity. CADIR decision: such a name is the kind of the dimension, and the
annotation has no name.
A `DESCRIPTIVE_REPRESENTATION_ITEM` named `dimensional note` supplies a
dimension modifier through its `description`. `theoretical` denotes a basic
dimension and `auxiliary` denotes a reference dimension. Other modifiers
include `statistical` and `controlled radius`. CADIR decision: `theoretical` on a
dimension that states no other tolerance is the tolerance `Basic`, and on one that
states another it is the modifier `TheoreticallyExact`. Where the dimension does
not hold the other tolerance, for example limits with no nominal, one limit
without the other, or a `PLUS_MINUS_TOLERANCE` that is not transferred, it is a
`Native` modifier. The qualifiers `maximum` and `minimum` are another tolerance. A
`COMPOUND_REPRESENTATION_ITEM` groups secondary modifiers. The modifier
belongs to the dimensional characteristic whose representation contains the
item. Numeric measure selection does not consume a modifier as a nominal.
An `AXIS2_PLACEMENT_3D` named `orientation` among the items of the
`SHAPE_DIMENSION_REPRESENTATION` states the direction of measurement by its x
axis (CAx-IF AP242 PMI Recommended Practices 4.1 §5.1.4), which is the reference
direction where that is perpendicular to the z axis. Older files state it
in a `REPRESENTATION` that a `PROPERTY_DEFINITION` of the dimension carries.
A measure that is also a `QUALIFIED_REPRESENTATION_ITEM` holds qualifiers. A
`TYPE_QUALIFIER` states a qualifier of the dimension, such as `maximum`,
`minimum` or `average`. A `VALUE_FORMAT_TYPE_QUALIFIER` states the format of
the number: `NR2 x.y` is `x` digits before the decimal mark and `y` after it.
A `MEASURE_QUALIFICATION` gives the same qualifiers to the measure that its
`qualified_measure` names (ISO 10303-45). It can name any `MEASURE_WITH_UNIT`,
so it also qualifies the magnitude of a geometric tolerance and the bounds of a
`TOLERANCE_VALUE`.
The name of the `SHAPE_DIMENSION_REPRESENTATION` is `independency` or
`envelope requirement` where it states a tolerance principle.

CADIR decision: the qualifiers of the nominal are those of the dimension. A
`maximum` of the upper limit or a `minimum` of the lower limit restates the
limit, and any other qualifier of a limit remains a named opaque record.
`maximum` and `minimum` are single limits of a dimension with a
nominal and no other tolerance, also none of a `PLUS_MINUS_TOLERANCE`. Any other type qualifier and a tolerance
principle are modifiers of the dimension. The format of the nominal is the
number format of the one dimension presentation that depicts the dimension, and
`step:value_format` of the dimension where there is none or several. `NR2..x.y`
shows no zeros at the ends and states `trim_zeros`; `NR2 x.y` adds them and states
it false. Neither states a prefix or a suffix. The format and the type qualifier
of a tolerance magnitude are `step:value_format` and `step:type_qualifier` of
the tolerance. Those of the bounds of a `TOLERANCE_VALUE` are
`step:tolerance_value_format` and `step:tolerance_type_qualifier` of the
dimension, where the bounds agree. Orientations or formats that disagree transfer none
and report `pmi.orientation-ambiguous` or `pmi.value-format-disagreed`.

On AP242 Edition 2 and Edition 3 targets, a product definition's general
tolerance rule is written as a `PROPERTY_DEFINITION` named `general tolerance`
attached to that definition's `PRODUCT_DEFINITION_SHAPE`, associated with a
matching `GENERAL_PROPERTY` and represented by `COMPOUND_REPRESENTATION_ITEM`
entries (`linear uniform`, `linear iso 2768`, `linear by decimals`,
`angular uniform`, and `angular by decimals`). A dimension that inherits the
rule carries a `DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','general tolerance')`
in its `SHAPE_DIMENSION_REPRESENTATION` (and, for `by_decimals` rules, a
`PROPERTY_DEFINITION` named `general tolerance decimals` holding its lookup
key), keeping inherited, explicit local-override, and unspecified dimensions
distinct. On AP242 Edition 1 targets, resolvable general-tolerance dimensions
are flattened to `PLUS_MINUS_TOLERANCE` with `TOLERANCE_VALUE` and the loss of
inheritance is reported as `export:general_tolerance.dropped` naming the
dimension and product definition. Missing tables, unsupported nominal ranges,
and ambiguous or conflicting definitions fail closed without inventing a
default.

`GEOMETRIC_TOLERANCE.toleranced_shape_aspect` identifies the tolerance's
target. An `ALL_AROUND_SHAPE_ASPECT` target specifies all-around scope and
inherits the four explicit `SHAPE_ASPECT` attributes. This scope is separate
from the geometric-tolerance modifier enumeration. Its component
relationships have the enclosing aspect as `relating_shape_aspect` and each
member as `related_shape_aspect`. A composite aspect has at least two such
relationships. Composite membership can nest; a member belongs to its enclosing
aspects without inheriting a sibling member's tolerance association.
`toleranced_shape_aspect` can also name a dimension or a
`PRODUCT_DEFINITION_SHAPE`. A dimension is an `Annotation` target, or, where it
is also a shape aspect, the items of that aspect. A dimension that is no
annotation gives its targets, reported as `pmi.tolerance-on-dimension`. A
product definition
shape is the product definition it defines. The targets of any other record are
one unresolved target, reported as `pmi.product-target-unresolved`.

A `GEOMETRIC_TOLERANCE_RELATIONSHIP` named `composite` joins two segments of a
composite tolerance. Its `relating_geometric_tolerance` is the upper segment
and its `related_geometric_tolerance` is the lower one. CADIR decision: the
lower segment names the upper as `composite_of`. A relationship of another
name, between tolerances of two characteristics, or in a cycle remains a named
opaque record and reports `pmi.tolerance-relationship-unmapped`.

`DATUM_TARGET` and `PLACED_DATUM_TARGET_FEATURE` are typed datum-target
definitions with their target form and identification. Standard placed-target
forms are point, line, rectangle, circle, and circular curve; another source
description is retained as an `Other` form. The geometric items that a
`DATUM_TARGET` identifies are the region of contact (CAx-IF AP242 PMI
Recommended Practices 4.1 §6.6.2). The `relating_shape_aspect` of a
`FEATURE_FOR_DATUM_TARGET_RELATIONSHIP` is the feature on which the target lies
(§6.6.3); a target is in at most one such relationship. CADIR decision: the
items of the target are its `basis` and those of the feature are its targets.
A target with two features has none.
A `SHAPE_ASPECT_RELATIONSHIP` relates a target to its one datum (§6.6). A
`PLACED_DATUM_TARGET_FEATURE` has a property definition represented by a
`SHAPE_REPRESENTATION_WITH_PARAMETERS`, whose items state the target by name
(§6.6.1, table 10, and §6.6.4): the `AXIS2_PLACEMENT_3D` `orientation`, the
measures `target diameter`, `target length` and `target width`, and the
`DIRECTION` `movable direction`. CADIR decision: these are `datum`, `placement`,
the size of the form, and `movable` with its direction. The placement and the
direction are stated where the target has one context definition (CADIR §8) and
it is that of the `of_shape` of the target. The placement is stated only if each
item of the target and of its feature agrees with it: the center is the point or
the center of the circle, or is on the line, the plane or the cylinder, x is
along the line, and z is along the normal of the circle, the plane or the
cylinder. The axes of a point are not compared. A placement or a direction that is not stated, a size that the form does not have,
an item of another name, and a target with several datums report
`pmi.datum-target-parameter-unread`. A datum that only datum targets establish
has no targets; another annotation on it has those of the datum targets. Identified Cartesian points transfer as
typed PMI targets.

A geometric validation property is a `PROPERTY_DEFINITION` named
`geometric validation property` (case-insensitive), linked to a representation by
`PROPERTY_DEFINITION_REPRESENTATION`. Its definition is either a
`PRODUCT_DEFINITION_SHAPE` for a part or a `SHAPE_ASPECT` for geometric items.
When a `SHAPE_ASPECT` resolves to one or more decoded bodies for a transferred
validation measure, the aspect and its linking `PROPERTY_DEFINITION`,
`SHAPE_DEFINITION_REPRESENTATION`, or item usage records are typed.
At part level the scope contains visible solid bodies for solid properties and
visible independent sheet bodies for surface properties. Geometry-level scope
uses the items associated with the shape aspect by
`SHAPE_DEFINITION_REPRESENTATION` through a property definition, or by
`GEOMETRIC_ITEM_SPECIFIC_USAGE` or `ITEM_IDENTIFIED_REPRESENTATION_USAGE`,
whose identified item is one item, a list of items, or a typed aggregate of
them such as a `SET_REPRESENTATION_ITEM`. A placement item does not add geometry to
that scope. A face or shell scope is
not interchangeable with the whole body that contains it.

The measure item names distinguish the quantities:

| Item name | Value | Geometry class |
| --- | --- | --- |
| `volume measure` | `VOLUME_MEASURE` | Solid volume |
| `surface area measure` | `AREA_MEASURE` | Solid area, including void faces |
| `wetted area measure` | `AREA_MEASURE` | Solid area, excluding void faces |
| `centre point` | `CARTESIAN_POINT` | Volume centroid of solids |
| `independent surface area measure` | `AREA_MEASURE` | Independent surface area |
| `surface centre point` | `CARTESIAN_POINT` | Area centroid of independent surfaces |

Names are case-insensitive. Area and volume values use their explicit measure
units; point coordinates use the representation context's length unit. Derived
unit factors have total length exponents two for area and three for volume.
A validation area or volume measure whose explicit or derived unit does not
resolve is given up (`decode.opaque-record-preserved`) and the quantity is not
compared.
For `VOLUME_MEASURE` and `AREA_MEASURE`, `DeclaredMeasure.precision` is half a
unit in the last stored decimal digit of the real literal token (scaled by the
measure unit). For `CARTESIAN_POINT` centroids, `DeclaredMeasure.precision` is
a single per-axis bound, so the reader states it only when all coordinate
literals share the same decimal precision (scaled by the length unit) and leaves
it `None` when they differ, because taking the coarsest literal would loosen
higher-precision axes while taking the finest would overstate coarser ones.
Precision literals are read from Part 21 lexer tokens so quoted labels,
whitespace before `(`, and comments cannot interfere.
Simple instances list inherited attributes in schema order. Complex
instances place each attribute in its declaring partial. `REPRESENTATION`
carries items and context; `REPRESENTATION_ITEM` carries the item name;
`MEASURE_WITH_UNIT` carries the value and unit; `CARTESIAN_POINT` carries only
its coordinate list. In a complex `GEOMETRIC_ITEM_SPECIFIC_USAGE`,
`ITEM_IDENTIFIED_REPRESENTATION_USAGE` carries the definition, used
representation, and identified items. In a complex
`SHAPE_DEFINITION_REPRESENTATION`, `PROPERTY_DEFINITION_REPRESENTATION`
carries the definition and used representation.

`representation.items` is a `SET[1:?]`. One representation can combine
validation properties with the same property name and definition. Its name is
empty, and each quantity occurs at most once for a model element. A repeated
reference to one item is one set member. Item order does not select a value.
A validation point belongs to the property; it is also model geometry only
when another geometric record references it.

Control counts use an `INTEGER_REPRESENTATION_ITEM` in the representation of a
validation property. The item name selects the count. A nonnegative whole
value can use an integer token or a real token with zero fractional part.
Names are trimmed and compared without case sensitivity. The target is a
product definition or its `PRODUCT_DEFINITION_SHAPE`.

| Property name | Item name | Count scope |
| --- | --- | --- |
| `geometric validation property` or `assembly validation property` | `number of children` | Direct occurrences owned by the assembly definition |
| `pmi validation property` | `number of annotations` | Presentation annotations of the part |
| `pmi validation property` | `number of dimensional locations` | Semantic location dimensions of the part |
| `pmi validation property` | `number of dimensional sizes` | Semantic size dimensions of the part |
| `pmi validation property` | `number of geometric tolerances` | Semantic tolerance records, including composite segments |
| `pmi validation property` | `number of composite tolerances` | Distinct upper segments with decoded lower segments |
| `pmi validation property` | `number of datums` or `number of datum features` | Distinct datums established by datum features |
| `pmi validation property` | `number of datum targets` | Semantic datum targets of the part |

A datum established only by datum targets is not in the datum count; its
targets are in the datum-target count. `number of semantic pmi elements` has
no single scope: exporters differ in whether they include notes and in how they
count a composite tolerance. It stays opaque and is not compared. Representation membership, annotation planes, representation maps,
and the mechanical-design and draughting relationship associate presentation
annotations with the part. A repeated reference to one item is one set member.
Each stated count is a separate assertion, including contradictory assertions.

Reader capability: after product structure and PMI decoding, each supported
count is compared with the records decoded for its target definition. An equal
count is consumed. A `number of children` difference emits
`assembly.child-count-differs` with error severity and records a
`DeclaredQuantity::Count` validation measure so `check` fails, naming the
definition and both numbers. A PMI count difference emits `pmi.count-differs`
with warning severity. A saved-view `number of views` difference emits
`drawing.view-count-differs` with warning severity and records a
`DeclaredQuantity::Count` validation measure so `check` warns without failing.
An unresolved target or an unreadable, negative, or fractional count keeps the
existing opaque record loss.

Writer capability: schemas that support validation properties receive
`number of children` for each emitted assembly definition, including an empty
assembly, `pmi validation property` counts computed from emitted PMI records
(counting datum features only, excluding datums established solely by datum
targets), and `number of views` computed from emitted saved views. Source count
assertions are never copied verbatim to the output. AP203 edition 1 omits these
properties, as it does geometric validation measures.

AP242 Edition 4 quality-report controls (`reader::validation::quality_reports`)
resolve `GAP_IN_TRIANGULATED_FACE` criteria,
`TSDQ_POSITIVE_LENGTH_MEASURE_FOR_GAP_IN_TRIANGULATED_FACE` offset-radius
parameters (kept separate from the Boolean inspection judgement),
`TSDQ_LOCATION_OF_EXTREME_VALUE` face/edge-set bindings,
missing-presentation finding provenance (`AuthorSupplied` vs `LocalRecheck`)
across graphic-link moves, and criterion/instance summaries with or without
`A3M_DETAILED_REPORT_REQUEST`. A summary alone establishes no affected edge or
annotation. Older target schemas report the exact unsupported quality-report
scope and retain independently usable geometry.

A material property is a `PROPERTY_DEFINITION` named `material property`
whose definition is a product definition or a `PRODUCT_DEFINITION_SHAPE`.
Its description names the quantity: `material name`, `density of part`,
`mass of part` (`mass`), `centre of mass` (`center of mass`),
`moments of inertia` (`principal moments of inertia`), or `thermal expansion`
(`coefficient of thermal expansion`, with optional `;source=<key>;basis=<basis>`). A
`PROPERTY_DEFINITION_REPRESENTATION` links it to a representation.
For `material name` the representation holds one `DESCRIPTIVE_REPRESENTATION_ITEM`;
its description, the text that ISO 10303-41 gives such an item, is the name
of the part's material. For `density of part` and `mass of part` it holds one
`MEASURE_REPRESENTATION_ITEM` whose value is the quantity in its unit
(mass over length cubed, or mass). Either item may be a complex instance. The name is the last attribute
of the `DESCRIPTIVE_REPRESENTATION_ITEM` partial in either form. The value and
unit follow the item name in the `MEASURE_REPRESENTATION_ITEM` partial, and
where that partial holds none, they are those of the `MEASURE_WITH_UNIT`
partial. For `centre of mass` the representation holds a single
`CARTESIAN_POINT` scaled by the representation's length unit; multiple points
stay unread. For `moments of inertia` it holds three
`MEASURE_REPRESENTATION_ITEM`s in a `mass * length^2` derived unit (normalized
to `kg.mm2`) and an optional `AXIS2_PLACEMENT_3D` naming the principal axes
frame. For `thermal expansion` it holds three
`MEASURE_REPRESENTATION_ITEM`s in reciprocal kelvin (`K^-1`) and a linked
`REPRESENTATION_RELATIONSHIP` named `applicability interval` carrying kelvin
(or Celsius) temperature bounds. Missing units, missing environment conditions,
or incomplete tensors stay unread with `material.property-unread`; absent
components are never substituted with zero. Distinct material designations
sharing the same label on separate product definitions keep separate
`PhysicalMaterial` identities and owners. AP242 editions 1–3 write and read
all six quantities; AP203 edition 2 and AP214 write `material name` and
`density of part` and report missing mass, centre-of-mass, inertia/frame, and
thermal-expansion/condition records with `material.property-not-written`;
AP203 edition 1 reports missing material property, unit, frame, condition, and
owner records. The property name
`material property` and the quantity descriptions are case-insensitive;
material names compare exactly.

The decoder reads a material property of a product definition whose shape the
product structure reads, or of such a shape. It reads a density whose unit is
a mass over the cube of a length, by the rules for the unit of a user-defined
attribute. The material name becomes a
physical material, and the mass properties of the product definition carry
the density and refer to the material. Properties of one quantity on one
product definition read once when they state the same name, or densities of
which every two lie within a relative difference of `1e-12`. The decoder reports each property
that it does not read with `material.property-unread` and its reason: a
description that names neither quantity, a definition that is not a read
product definition or shape, no single linked representation, a
representation whose item set is not one item record, an item of another
type, an empty description of a name item, a density without a number and
unit, a density unit of another form, or a density that is not positive. The
properties read beside unread properties of their quantity on the same
product definition are named in one more `material.property-unread`. Properties of one
quantity on one product definition that state different values are not read,
and one `material.property-unread` names them.

ISO 10303-47 §6.2 defines the first compartment of a tolerance frame with one
specific characteristic entity: `ANGULARITY_TOLERANCE`,
`CIRCULAR_RUNOUT_TOLERANCE`, `COAXIALITY_TOLERANCE`,
`CONCENTRICITY_TOLERANCE`, `CYLINDRICITY_TOLERANCE`, `FLATNESS_TOLERANCE`,
`LINE_PROFILE_TOLERANCE`, `PARALLELISM_TOLERANCE`,
`PERPENDICULARITY_TOLERANCE`, `POSITION_TOLERANCE`, `ROUNDNESS_TOLERANCE`,
`STRAIGHTNESS_TOLERANCE`, `SURFACE_PROFILE_TOLERANCE`, `SYMMETRY_TOLERANCE`,
or `TOTAL_RUNOUT_TOLERANCE`. ISO 10303-47 §6.4.9 declares
`GEOMETRIC_TOLERANCE` an abstract supertype, and §6.6.1 requires exactly one
of those characteristic subtypes for each geometric tolerance. A Part 21
complex instance uses the `GEOMETRIC_TOLERANCE` partial for inherited `name`,
`description`, `magnitude`, and `toleranced_shape_aspect`; its exact
characteristic leaf partial supplies the kind. `magnitude` is optional, and no
measure of another partial stands for it: a tolerance with none transfers
without a magnitude. A measure whose type names no quantity, such as a
`CONTEXT_DEPENDENT_MEASURE`, has the quantity of its length or plane angle unit.
A magnitude that is stated and is not a measure of at least
0 does not transfer, and `pmi.tolerance-magnitude-unread` reports it. CAx-IF AP242 PMI Recommended
Practices 4.1 §6.9.3 shows the same complex form with
`GEOMETRIC_TOLERANCE_WITH_MODIFIERS` and `POSITION_TOLERANCE` partials.
`GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE` supplies the datum-system link and
does not add a shape-aspect target. Its subtypes are `ANGULARITY_TOLERANCE`,
`CIRCULAR_RUNOUT_TOLERANCE`, `COAXIALITY_TOLERANCE`,
`CONCENTRICITY_TOLERANCE`, `PARALLELISM_TOLERANCE`,
`PERPENDICULARITY_TOLERANCE`, `SYMMETRY_TOLERANCE`, and
`TOTAL_RUNOUT_TOLERANCE`. A simple instance of one of these subtypes lists the
four inherited `GEOMETRIC_TOLERANCE` attributes and then `datum_system` as its
fifth attribute. Another tolerance kind references a datum system only through
a `GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE` partial in a complex instance. CADIR
decision: a `DATUM_SYSTEM` with a compartment whose datum does not transfer is
given up. The attribute `datum_system` also takes a set of `DATUM_REFERENCE`
instances (ISO 10303-47 §4.4.12). Each states the precedence of one datum, and
its subtype `REFERENCED_MODIFIED_DATUM` adds a `limit_condition`: maximum
material, least material, or regardless of feature size, which is no modifier. A
reference to a `COMMON_DATUM` references the datums that the common datum relates
to. CADIR decision: such a set is the datum system of its tolerance, with the
stated precedences. The set does not read when one of its references or datums
does not, or when two references have one precedence, which ISO 10303-47 gives no
meaning. A `MODIFIED_GEOMETRIC_TOLERANCE` partial states a `limit_condition` of
the tolerance itself. A tolerance that names datums and has no datum system that reads
transfers without one, states `unstated: members`, and reports
`pmi.datum-system-unresolved`. The defined-unit and defined-area-unit
partials state their unit sizes and area shape, and a modifier aggregate its
enumerators. CADIR decision: an enumerator of AP242 is the arm of its name, in
any letter case, and another one is a `Native` name.
A `DATUM_REFERENCE_MODIFIER_WITH_VALUE` states a diameter, a distance or a length
by its type. CADIR decision: a typed length measure in the place of the
`LENGTH_MEASURE_WITH_UNIT` states no unit. It is read in the length unit of the
document and reports `pmi.length-unit-unresolved`. In the Part 21 reader, a
`LENGTH_MEASURE_WITH_UNIT` or `PLANE_ANGLE_MEASURE_WITH_UNIT` whose unit
reference is absent or does not resolve keeps the value in the document's length
or plane-angle unit and reports `pmi.length-unit-unresolved` or
`pmi.angle-unit-unresolved`, naming whether the unit reference was absent or
unresolved. (Unit-failure policies by caller: PMI measures fall back to the
document unit with a loss; geometric validation area/volume measures skip the
comparison when their explicit or derived unit does not resolve; material
densities refuse the property with `material.property-unread` when the unit is
not mass over length cubed.) A value of another quantity, or one that is not positive where the
arm requires it, transfers no modifier and reports `pmi.datum-modifier-unread`,
as does a type that AP242 does not name, which is a `Native` modifier without its
value, and a modifier that is neither an enumerator nor such a record.
`UNEQUALLY_DISPOSED_GEOMETRIC_TOLERANCE.displacement` is a signed length.
`GEOMETRIC_TOLERANCE_WITH_MAXIMUM_TOLERANCE.maximum_upper_tolerance` is a
positive length greater than the tolerance magnitude and requires a maximum-
or least-material modifier. These attributes follow the inherited attributes
in a simple instance and occupy their declaring partials in a complex one.
`TOLERANCE_ZONE.defining_tolerance` associates each zone with its tolerances.
`TOLERANCE_ZONE_FORM.name` states the zone form, including `cylindrical or
circular` and `spherical`. `PROJECTED_ZONE_DEFINITION` adds a boundary set,
projection-end shape aspect, and positive projected length to a zone.
`PROJECTED_ZONE_DEFINITION_WITH_OFFSET` adds a signed offset. A zone can have
more than one projected definition. CADIR decision: the end is every item of its aspect. Zone references supply ownership;
aggregate order does not. A length that names a `LENGTH_MEASURE_WITH_UNIT` uses
the unit of that measure.
ISO 10303-47 `tolerance_zone_target` admits a geometric tolerance, a
dimensional location, a dimensional size, and a general datum reference as a
defining tolerance. `PLUS_MINUS_TOLERANCE` is of another type.
CADIR decision: a zone whose defining tolerance is a given-up or dropped
instance is a value of that instance. It drops with that instance and has no
charge of its own (CADIR §3.3), and each projected definition of the zone
drops with the zone. A zone that does not transfer for another reason is
given up as a `data_record` part over its statement, and each projected
definition of the zone drops with it. The give-up is `record.unreadable`
where the zone has no defining tolerance set, the set is empty, or the
defining tolerance is of a type that `tolerance_zone_target` excludes. It is
`record.unreadable` where the zone form is absent, is a record without a
`TOLERANCE_ZONE_FORM` partial, or has a name that is not a string or does not
decode under §4. It is `record.undecoded` where the set holds more than one
tolerance, where the defining tolerance is of a `tolerance_zone_target` type
that the reader does not transfer, and where the zone form name is blank. A
complex instance with a partial whose name begins with `GEOMETRIC_TOLERANCE`
or ends in `_TOLERANCE`, other than `PLUS_MINUS_TOLERANCE`, is a geometric
tolerance for this rule.
CADIR decision: a projected definition whose zone, boundary set, projection
end, or projected length is absent or of the wrong kind, whose boundary or
projection end names a record that is not a shape aspect, or whose length is
not positive, is given up with `record.unreadable`. A projected definition
whose length or offset is a value that the reader does not read as a length
measure is given up with `record.undecoded`. A projected definition that
references a given-up or dropped instance drops with that instance.
CADIR decision: the reader recognizes only the exact characteristic leaf
names above. An unrecognized direct entity name ending in `_TOLERANCE`,
including the abstract `GEOMETRIC_TOLERANCE` name, is not a kind and remains a
named opaque source record. An unrecognized partial inside a complex instance
does not override an exact leaf. Partial order does not select the kind. The
writer emits each supported IR kind with its corresponding characteristic
leaf entity.

### Annotation presentation and draughting models

A presentation is a `DRAUGHTING_CALLOUT` or a subtype with its contents, or one
annotation occurrence that is in no callout. ISO 10303-46 §5.4.13 defines
`ANNOTATION_TEXT_OCCURRENCE.item` as a SELECT of `TEXT_LITERAL`,
`ANNOTATION_TEXT`, `ANNOTATION_TEXT_CHARACTER`, `DEFINED_CHARACTER_GLYPH`, and
`COMPOSITE_TEXT`. Its recursive text graph uses
`TEXT_STRING_REPRESENTATION.items : SET[1:?]` (§5.4.46) and
`COMPOSITE_TEXT.collected_text : SET[2:?]` (§5.4.18); §5.2 describes these
entities as recursive collections. Aggregate order therefore has no text
composition meaning. A `TEXT_LITERAL` is a representation item: a simple
instance lists `name`, `literal`, `placement`, `alignment`, `path`, and `font`.
A `TEXT_LITERAL` with the five attributes after `name` states no name. A
`PRE_DEFINED_TEXT_FONT` or an `EXTERNALLY_DEFINED_TEXT_FONT` with a blank name
states no font.

The text of an occurrence is placed by `TEXT_LITERAL.placement` (§5.4.41),
which its subtypes inherit, or by `DEFINED_CHARACTER_GLYPH.placement` (§5.4.23).
`ANNOTATION_TEXT.mapping_target` (§5.4.11) and
`ANNOTATION_TEXT_CHARACTER.mapping_target` (§5.4.12) place the mapped text: they
move the origin of the representation map to the target. In a complex instance
the `MAPPED_ITEM` partial carries the map and the target.
`ANNOTATION_SYMBOL.mapping_target` and `DEFINED_SYMBOL.target` supply a
`SYMBOL_TARGET`, whose `placement` (§5.4.34) places the symbol. §5.4.18 gives
composite text no placement. A placement on an associated curve or another
geometric item locates that item and not the annotation. A `TERMINATOR_SYMBOL`
locates the end of its curve. The text in the map of a symbol is a text of the
occurrence, and the symbol places it.

The item of an `ANNOTATION_PLANE` is a `PLANE` or a `PLANAR_BOX`, and its
`elements` are the callouts and occurrences it lists. The annotation lies
parallel to the plane and need not lie in it.

CADIR decision: the reader follows these attributes and no others. A text
carrier in an occurrence with several carriers has no order, so the text stays
absent, `pmi.presentation-annotation-text-unordered` reports it, and the
carriers remain named opaque data. A callout whose occurrences hold several
texts is one presentation for each text and one for the rest, reported as
`pmi.callout-text-apart`. A presentation in one annotation plane lies in that
plane, moved along its normal to the text, and the text is a point of it. Where
the x axes differ, the angle of the text's x axis from the plane's is the
rotation of the placement. A text or placeholder whose normal is not that of the
plane lies in the plane of its own placement. The name of an annotation plane has no CADIR field. A plane
with another normal, or with a name that is not the name of a presentation it lists,
remains a named opaque record and reports `pmi.presentation-element-omitted`. Planes or placements that
differ state no placement and report
`pmi.presentation-annotation-placement-ambiguous`. A two-dimensional text is
placed on the one sheet or view that lists its presentation, from the corner of
the `PRESENTATION_SIZE` box of a sheet or the origin of a view. The point and the
rotation in a view are along the axes of the sheet: the rotation of the view's
mapping turns them. With no such drawing, no such origin, or mappings of the view
at different rotations, `pmi.drawing-frame-unstated` reports it. A text
alignment of the words `top`, `middle`, `baseline`, or `bottom` and `left`, `centre`
or `center`, or `right` is the presentation's anchor, and an empty one states
none. Another alignment, or a path other than `RIGHT`, reports
`pmi.presentation-element-omitted`.

The curves of a presentation are those that an `ANNOTATION_CURVE_OCCURRENCE`,
a `LEADER_CURVE`, a `DIMENSION_CURVE` or a `PROJECTION_CURVE` draws, itself or
as elements of a `GEOMETRIC_CURVE_SET`, the boundaries of the
`ANNOTATION_FILL_AREA` of an `ANNOTATION_FILL_AREA_OCCURRENCE`, and the line
strips of a `TESSELLATED_CURVE_SET` that a `TESSELLATED_ANNOTATION_OCCURRENCE`
draws through its `TESSELLATED_GEOMETRIC_SET` and
`REPOSITIONED_TESSELLATED_ITEM`. The meshes are the faceted items of that
occurrence. The practices (CAx-IF AP242 PMI Recommended Practices 4.1 §8.4) give
a geometric set the type of the presented PMI as its name. CADIR decision: a
`LEADER_DIRECTED_CALLOUT`, or a callout with a `LEADER_CURVE`, has the leader
form. One leader that is a polyline of the plane of the presentation is its
path, from the end at which a terminator of it stands. Any other leader remains
a drawn curve and reports `pmi.leader-path-unplaced`. A dimension callout has
the dimension form. These have no CADIR field and remain named opaque data, each
reported by `pmi.presentation-element-omitted`: an element of a curve set that
is not a curve, the fill of a fill area, a terminator symbol, a curve in a
representation map, the name of a set, and the name of an occurrence that is not
the name of its presentation.

`INVISIBILITY` of a callout, or of all its contents, hides the presentation; it
does not change visibility on a shared geometry or tessellation carrier. Where
it hides some of the contents, `pmi.callout-visibility-mixed` reports it.
Annotation placeholder occurrences are occurrences of the same model. They draw
nothing: the visibility of a callout is that of its other contents.

CADIR export decision: when a written presentation depicts a written semantic
dimension, the writer checks whether explicit text agrees with the resolved
semantic nominal without inferring any value from strokes or meshes. The
`DRAUGHTING_MODEL_ITEM_ASSOCIATION` is retained in every case:

- **Consistent explicit text:** If the presentation writes a single numeric
  `TEXT_LITERAL` whose value (after canonical unit conversion for `mm`, `cm`,
  `m`, `in`/`"`, `°`/`deg`, or `rad`, with optional compatible `Ø`, `⌀`, `∅`,
  `R`, `SØ`, `S⌀`, `S∅`, or `SR` prefix) matches the semantic nominal within
  relative tolerance `1e-9`, no verification loss is reported. Camera,
  saved-view, and annotation-plane changes leave consistent text clean.
- **Conflicting explicit text:** If explicit text parses as a single value in a
  compatible unit and prefix that disagrees with the semantic nominal, the
  writer never silently blesses it and reports `pmi.presentation-text-conflict`
  naming both the presentation ID and the dimension ID.
- **Unchecked presentation:** If the presentation carries no explicit text
  (stroke-only or mesh-only geometry), if its explicit text was not written for
  lack of placement, if the dimension states no nominal, if the display is
  marked negated, or if the text is empty, multi-line, multi-number, non-numeric,
  carries a mismatched prefix, or uses an unknown or incompatible unit, the
  writer fails closed and reports `pmi.presentation-unchecked` naming both the
  presentation ID and the dimension ID without assuming whether the source was
  edited.

CADIR export decision: the writer writes PMI to the AP242 editions. It writes
what a document states, so that the file reads back to equal annotations. An
annotation with no STEP spelling is not written and reports
`pmi.annotation-not-written`. A part of a written annotation that has none, or a
value that STEP requires and the document does not state, reports
`pmi.annotation-reduced`: `angle_selection`, the name of a size that states a
category, the deviations of a dimension whose quantity is not stated, a target
with no item in the file, a direction that a movable datum target does not
state, the `unstated` mark, and the visibility of a semantic annotation are
examples, and any `native_options` entry that the writer has no attribute for. A
dimension whose characteristic is only the nearest one reports
`pmi.dimension-kind-assumed`. Each report names the annotations.

An annotation is written to one product definition: the one that its targets
name, which for a surface is that of its faces. A datum whose targets name none
is of the definition of the datum targets that name it, and the zone of a
tolerance is of that of its aspect. An assembly-level requirement whose targets
lie in different component definitions, or in distinct occurrences of one
definition, is owned by the assembly `PRODUCT_DEFINITION_SHAPE` when every
target is occurrence-qualified from that assembly; each target is emitted as a
`COMPONENT_PATH_SHAPE_ASPECT` (or through a `MULTI_LEVEL_REFERENCE_DESIGNATOR`
for nested paths) referencing the prototype's `SHAPE_ASPECT`, and no component
definition acquires a local copy of the requirement. Occurrence binding follows
the referenced `NEXT_ASSEMBLY_USAGE_OCCURRENCE` identity rather than declaration
order, so reordering component declarations does not shift a target to another
instance. A cross-component geometric tolerance whose datum system refers to
datums in components requires those datums and the toleranced feature to share
the assembly `PRODUCT_DEFINITION_SHAPE` (occurrence-qualified datums and
feature); a tolerance whose datum system belongs to a different product
definition is not written and `pmi.annotation-not-written` reports the
requirement, target endpoints, and datum-system scope. An annotation whose
targets directly name several definitions without common occurrence
qualification is not written and `pmi.annotation-not-written` reports the
requirement and each conflicting endpoint and definition. When a target
occurrence is missing or disconnected from the assembly, the writer retains the
known scope and omits the requirement (or side) with
`pmi.annotation-not-written` naming the requirement, scope, missing side, and
missing endpoint/occurrence—never rebinding to a sibling occurrence or
duplicating the requirement. On read, deleting a referenced occurrence record
causes the parser to omit the dependent `COMPONENT_PATH_SHAPE_ASPECT` and
requirement with `record.unreadable` naming the unresolved reference; when the
usage record is present but not decoded, the reader preserves the unresolved
occurrence reference as a native path step and reports `pmi.aspect-unresolved`
naming the aspect, requirement, and missing occurrence. In a schema without
semantic PMI (AP203, AP214), each cross-component requirement is reported with
`pmi.annotation-not-written` naming the requirement and each lost endpoint
without duplicating or rebinding it. In a document with several definitions, an
annotation whose targets name none is written to the only one with bodies, or
else to the root, and is reported; a datum target that names none is of the
definition of its datum. A target with a
path is an item only where the occurrence places the definition that holds the
element. An annotation with targets is not written where none of them has an
item, or a side of a dimension or its path has none. An annotation that states
no target is on an aspect of its own.

A note is written in the form that the reader reads, with one item for each line
and the name of the annotation as the name of each item. A note whose targets are
only a product definition is on the shape of that definition. A note that states
no target is on the part, and a name that is that of a dimension is not written.
`pmi.annotation-reduced` reports both. A schema other than an AP242 edition has
no semantic text, and `pmi.annotation-not-written` reports each note.

The records satisfy these rules of the long form. The entities of angularity,
circular and total runout, coaxiality, concentricity, parallelism,
perpendicularity and symmetry require a datum system, and a tolerance of those
kinds that states none is not written. A unit area is written with the sizes of
`geometric_tolerance_with_defined_area_unit` WR1 to WR4. A tolerance or a datum
system is not written with a modifier or a unit area that AP242 has no enumerator
for. A `Native` name that is text is written where the attribute takes any text: a
dimensional note, the description of a datum target, the name of a zone form, and
the source of a fit. It is reported instead where it is not text, or where another
codec's text is a word that STEP reads as an arm. A `theoretical` note beside a
tolerance that is not written is reported too, because alone it states `Basic`. A modifier of a datum
reference is a typed `SIMPLE_DATUM_REFERENCE_MODIFIER`. A
`PLACED_DATUM_TARGET_FEATURE` has an orientation and each size of its form
(`valid_datum_target_parameters`); any other datum target is a `DATUM_TARGET`,
whose parameters are written and reported. A measure item is also a
`LENGTH_MEASURE_WITH_UNIT` or a `PLANE_ANGLE_MEASURE_WITH_UNIT`. A datum system
has at most three compartments, and its name is unique in a definition. The
lower bound of a `TOLERANCE_VALUE` is the lower deviation.

One shape aspect identifies all the targets of a side, in one item usage. Items
of one instance of a component are in a `COMPONENT_PATH_SHAPE_ASPECT`, and an
aspect with items in several places is a `COMPOSITE_SHAPE_ASPECT`. Annotations
with equal targets share the aspect. The features of a datum are a
`DATUM_FEATURE`, which other semantic annotations of its targets share and
presentations do not. A location is written between the two sides that
`first_side` states and never on one aspect. A fit takes the one
`PLUS_MINUS_TOLERANCE` of its dimension, and its deviations are the limits of
the nominal.

`ITEM_IDENTIFIED_REPRESENTATION_USAGE` UR1 and UR2 admit an item and a
definition once in a representation, so a repeated item is in a further
`SHAPE_REPRESENTATION` or `DRAUGHTING_MODEL`. The items of one representation
are in one space (ISO 10303-43). The presentations of each product definition
are in draughting models of their own, which a
`MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP` ties to the representation of
the definition: that of the targets, or else that of the annotations that a
presentation depicts. The first of these models lists every presentation and
plane of the definition. A presentation with no one definition is in a model
with no relationship and is reported.

A value format is the one that the source states, or `NR2 x.y` with the digits
of the written nominal as `x` and the decimals of the one presentation that
depicts the dimension as `y`. The text of the source is not written where a
presentation states other decimals. An angle has no value format: its decimals
are those of the shown degrees, and the nominal is in radians. The dimension
reports the format.

A presentation with one part is an annotation occurrence, and any other is a
`DRAUGHTING_CALLOUT`. A leader with a path is a `LEADER_DIRECTED_CALLOUT`, and a
dimension form is a `DIMENSION_CALLOUT`, which admits any contents. A text is a
`TEXT_LITERAL` at its point of the plane, with the axes of the plane turned by
its rotation. Its alignment is the anchor in the words that are read, or empty,
and its font is the stated family in an `EXTERNALLY_DEFINED_TEXT_FONT` or a `PRE_DEFINED_TEXT_FONT` with no name. An
occurrence has a `NULL_STYLE`. A leader curve has no terminator; it begins at
its tip. A curve or a mesh that only presentations draw is
in no representation of the shape.

`PLUS_MINUS_TOLERANCE` carries
numeric lower and upper
deviations, or the form variance, zone variance, grade, and source fields of
`LIMITS_AND_FITS`. A `TOLERANCE_VALUE` whose `lower_bound` exceeds its
`upper_bound` holds the upper deviation in `lower_bound` and the lower
deviation in `upper_bound`. CADIR decision: two equal deviations state no
tolerance and stay native. ISO 10303-47 `plus_minus_tolerance` UR1 makes
`toleranced_dimension` unique.
CADIR decision: the reader reads `PLUS_MINUS_TOLERANCE` records in instance
order. A tolerance that the dimension cannot hold beside the tolerance it
already holds is given up as a `data_record` part over its statement. The
give-up is `record.unreadable` where an earlier `PLUS_MINUS_TOLERANCE`
tolerances the same dimension, and `record.undecoded` where the dimension
holds a tolerance from its own representation. The give-up is
`record.unreadable` also where the two deviations measure different
quantities, or a quantity other than that of the dimension. The dimension
stays without that tolerance.

An `APLL_POINT` or `APLL_POINT_WITH_SURFACE` referenced by an annotation
placeholder, annotation-to-annotation, annotation-to-model, or auxiliary
leader line transfers its three-dimensional coordinates to a neutral point
with the APLL source identity. The APLL and leader-line records remain named
opaque records because the neutral model has no fields for `symbol_applied`,
`associated_surface`, or ordered leader-line semantics.

### Drawings, sheets, and views

Drawing structure is a linked object graph. `DRAWING_DEFINITION(drawing_number,
drawing_type)` identifies a drawing, and `DRAWING_REVISION(revision_identifier,
drawing_identifier, intended_scale)` one revision of it.
`DRAWING_SHEET_REVISION(name, items, context, revision_identifier)` is one
sheet, and `DRAWING_SHEET_REVISION_USAGE(sheet, drawing_revision, sheet_number)`
puts it in a drawing revision. `PRESENTATION_VIEW(name, items, context)` is one
view. In a complex instance `name`, `items`, and `context` of a sheet or a view
come from the inherited `REPRESENTATION` partial, and the sheet's own partial
holds `revision_identifier` alone. The aggregates are SETs; their serialization
order has no drawing meaning, so a list read from one is in identity order.

Each drawing revision transfers as a set with the number and type of its
definition, its own identifier, its intended scale as text, and its sheets with
their numbers. A definition with no revision transfers as a set that states
none. A sheet states its own `revision_identifier`, whatever sets use it.

`PRESENTATION_SIZE(unit, size)` assigns a `PLANAR_BOX` to a sheet revision or to
one usage of it. Its extents, in the length unit of the sheet's context, are the
sheet's size where every assignment agrees and the box's axes are the sheet's,
up to rounding. Its placement is the sheet's lower-left corner, from which
positions on the sheet are stated. A sheet with no size assigned takes its own
origin as the corner; one whose assigned size gives no corner states no
position. A size assigned to a view has no member, and `drawing.fact-unstated`
names it.

A sheet places a view by a `MAPPED_ITEM` whose `REPRESENTATION_MAP` maps the
`PRESENTATION_VIEW`. The map's origin and the item's target are
`AXIS2_PLACEMENT_2D`, the origin in the view's units and the target in the
sheet's. The view's own origin under the mapping is the position of the view on
the sheet, and the turn from the origin's x axis to the target's is its
rotation. A view that the item set names without a mapping, or that a
`REPRESENTATION_RELATIONSHIP(name, description, sheet, view)` with no
transformation relates to the sheet, has no position. The relationship lists the
view only where no item of the sheet does, and stays opaque where it has a name
or a description. A
mapping by a `CARTESIAN_TRANSFORMATION_OPERATOR_2D` states no position, and its
`MAPPED_ITEM` stays opaque. The box that gives the size of a sheet, as an item of
the sheet, the origin of a view's own map, and an `AXIS2_PLACEMENT_2D` at the
origin of a view with the axes of the view, as items of the view, state no more
than that.

A view's one `CAMERA_IMAGE(name, usage, box)`, or its `CAMERA_IMAGE_2D_WITH_SCALE`
or `CAMERA_IMAGE_3D_WITH_SCALE` subtype, states its projection. The
`CAMERA_USAGE` names the camera and the shape representation it maps. What the
view shows is the product whose `SHAPE_DEFINITION_REPRESENTATION` uses that
representation, or one joined to it by `SHAPE_REPRESENTATION_RELATIONSHIP`
without a transformation. The view's scale is the image box over the view
window, each in its own context's length unit, where width and height agree. A
`CAMERA_MODEL_D2` states the scale alone. An image or a camera can be a complex
instance: the image then takes `usage` and `box` from its `MAPPED_ITEM` partial,
and the camera its system and volume from its `CAMERA_MODEL_D3` partial.

A `CAMERA_MODEL_D3` states the direction of view. `projection_point` and
`view_plane_distance` are in its `view_reference_system`, whose y axis is up.
The recommended practice puts the projection point at the origin and the plane
at a positive distance, so the z axis points from the camera to the target: then
the direction to the viewer is against the z axis and the horizontal axis of the
view against the x axis. Where the projection point has the greater z, they are
the z and the x axis. Where the two are equal or either is unread, the view
states neither. The window's centre lies under the image's centre, so the view's
origin lies over the model point that the two boxes, the scale, and the view
plane fix. Where either box is turned against its axes, the view states neither
the horizontal axis nor that point. A `.CENTRAL.` `VIEW_VOLUME` whose
projection point lies over the window's centre, with the image's centre at the
view's origin, is a perspective. Its distance is that from the projection point
to the view plane, in model space. Any other central projection states no
perspective, and `drawing.fact-unstated` names the projection point; so it does
for a parallel one whose projection point is not over the window's centre. CADIR
decision: the name `origin assumed` of a `CAMERA_MODEL_D3` says that its writer
made up the model point under the view's origin, and the view states none.

`CAMERA_MODEL_D3_WITH_HLHSR` with `.T.` draws no hidden edge; with `.F.` it
states nothing. `CAMERA_MODEL_D3_MULTI_CLIPPING` makes the view a section, with
the plane where it is clipped by exactly one `PLANE`. The clipping keeps the
half space the plane's axis points to and removes the other, so the section's
normal is against the axis. Several cameras state no projection. The camera
records stay opaque beside the facts read from them: the extents of the window
and of the image, and the front and back planes of the view volume, have no
neutral member.

An `ANNOTATION_CURVE_OCCURRENCE` in a view whose item, or the one member of the
`GEOMETRIC_CURVE_SET` that is its item, is a `CIRCLE`, an
`ELLIPSE`, a `POLYLINE`, a B-spline curve, or a `TRIMMED_CURVE` of a `LINE`, a
`CIRCLE`, or an `ELLIPSE` transfers as a curve of the view; so does a
`TRIMMED_CURVE` whose parameters take in the whole of a B-spline curve. Its
points are in the view's length unit and divided by the view's scale. A
`TRIMMED_CURVE` of a circle or an ellipse whose two trims are at one point of
it is the complete curve. An
ellipse whose second semi-axis is the longer has its major axis a quarter turn
on. A view with no camera draws at scale one. Any other curve stays opaque. CADIR
decision: an occurrence that transfers as a curve of a view is no presentation
of its own. Where it also has a name, a link, a layer or a visibility of its
own, it is a presentation whose targets name the curve.

An item of a sheet or a view that none of these rules reads leaves the record
marked, and `drawing.fact-unstated` names the item. Its own record transfers or
stays opaque as elsewhere. A sheet or a view whose item set is no list is a
native drawing record and stays opaque. `INVISIBILITY` on a sheet or a view
sets its `visible=false`; it does not change the visibility of what the record
lists.

CADIR export decision: the writer exports drawings to AP242 only because earlier editions lack compatible drawing support:

- **AP203 edition 1:** defines no drawing entities.
- **AP203 edition 2:** lacks PMI entities for drawing text and links, and `camera_model_d3` WR1 requires the view-window z-axis in camera coordinates to have dot product `1` with the camera z-axis in model coordinates (forcing cameras to look only along the model z-axis).
- **AP214 (DIS 2007):** `restrict_drawing` contradicts sheet sizing rules.

An omitted drawing record reports `presentation.drawing-records-omitted`, and any part of a written drawing record that cannot be placed reports `presentation.drawing-reduced`, each naming the affected records.

- **Sheets and sets:** A sheet exports as a `DRAWING_SHEET_REVISION` whose lower-left corner sits at the origin of a plane context in millimetres and radians. Because `presentation_area` WR1 requires an explicit size, a sheet that neither defines a size nor inherits one from its template is omitted, with its size box placed as an item in the sheet context. A drawing set exports as a `DRAWING_REVISION` of its `DRAWING_DEFINITION`; sets sharing one number and type become revisions of the same definition when their identifiers differ. To satisfy `drawing_sheet_revision_usage` UR1 (unique sheet numbers per set), the first sheet in a set without a number takes the blank number, and any further unnumbered sheet receives a generated number and reports the adjustment.
- **Views, groups, clips, and templates:** A view exports as a `PRESENTATION_VIEW`. A positioned listing becomes a `MAPPED_ITEM` of the view's map, whereas an unpositioned listing becomes a `REPRESENTATION_RELATIONSHIP` from the sheet to the view. Because STEP has no group, clip, or template entities, views inside a group or clip are placed directly on the sheet at the sum of their listings, and template curves and texts become items of the sheet.
- **View cameras and curves:** A view records its scale, direction, and shown geometry via a `CAMERA_IMAGE_3D_WITH_SCALE` referencing the `SHAPE_REPRESENTATION` of the product whose coordinates it uses. When that product contains bodies outside the view, the image references an unlinked `SHAPE_REPRESENTATION` containing only the shown bodies so importers do not duplicate the bodies. Views referencing occurrences or paths that contribute no shown items have no camera. The camera z-axis points toward the viewer, the view plane lies at the origin, and both window and image center on the view-frame origin. Because STEP requires a window, front plane, and model point under the view origin, the writer computes a window enclosing the view's shown geometry using untrimmed face and edge carriers; when no model point is provided, it uses the center of the bounding box of the vertices, edge sample points, and any full-face spheres and tori (or the circle box for a detail view), names the camera `origin assumed`, and reports `presentation.drawing-camera-assumed`. A view missing axes, scale, extent, or written shape—or a section view without a plane—is exported without a camera (reporting the omission) and places its curves in sheet units at scale `1`. Views hiding all four hidden-line classes use `CAMERA_MODEL_D3_WITH_HLHSR`, section views with a plane use `CAMERA_MODEL_D3_MULTI_CLIPPING`, and views requiring both use a complex instance; cameras are collected in one `DRAUGHTING_MODEL`. Each curve exports as the sole member of a `GEOMETRIC_CURVE_SET` because `styled_curve` WR1 requires a curve style and documents supply none.
- **Saved views:** A view that no drawing record lists exports to AP242 as a camera in its own `DRAUGHTING_MODEL`, named by a `MODEL_GEOMETRIC_VIEW`. Draughting-model names are unique; view records retain the source name. The draughting model of an unnamed view has a made-up name, which reads back as the name of the view; `presentation.drawing-reduced` reports it. A default view uses `DEFAULT_MODEL_GEOMETRIC_VIEW` for one product shape; a further default for that shape reports `presentation.drawing-reduced`. Supported targets become mapped shapes or dimension presentations. Unsupported or unwritten targets, source settings, scales, and curves report `presentation.drawing-reduced` for the view. The camera carries parallel or perspective projection, one section plane, and hidden-line removal. View visibility uses `INVISIBILITY`. Computed windows and clipping planes, and absent origins, report `presentation.drawing-camera-assumed`. Views without usable axes or extents, views whose computed camera lengths do not define a finite valid volume, and all views for AP203 or AP214 report `presentation.drawing-records-omitted` with their identities.
- **Text presentations:** A text presentation on a sheet, view, group, or clip exports as an occurrence placed with an `AXIS2_PLACEMENT_2D` inside that sheet or view, linked via a `DRAUGHTING_MODEL_ITEM_ASSOCIATION` naming the sheet or view; offset presentations use the sum of the two points. Presentations placed at multiple sheet locations or lacking text are omitted. Because `item_identified_representation_usage` UR1 and UR2 forbid duplicate links from one sheet or view to the same item or definition, any second link is omitted and reports `pmi.annotation-reduced`.

`DRAUGHTING_MODEL` carries a presentation model with its set of items and context;
in a complex instance, these attributes come from its inherited
`REPRESENTATION` partial.
`DRAUGHTING_MODEL_ITEM_ASSOCIATION` links model items to their semantic
definition. Its `definition` SELECT includes `PRODUCT_DEFINITION_SHAPE`. When
that property's `definition` resolves to a `PRODUCT_DEFINITION`, it identifies
that one product-definition view.
`DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER` carries the
same definition, draughting model, and callout links plus its annotation
placeholder occurrence. Complex association instances read these attributes
from their inherited `ITEM_IDENTIFIED_REPRESENTATION_USAGE` partial.
`DRAUGHTING_CALLOUT` carries a set of callout contents. CADIR decision: an
association with a dimension, a tolerance, a datum, a datum target, a datum
system or the property of a note is a semantic link of the presentation of each identified item, one with
a `DATUM_FEATURE` is a link to the datum it establishes, and one with another
shape aspect or with a product is a set of targets of it. An association with a
record that states neither leaves the members of the presentation unstated and
remains a named opaque record. A callout is no drawing record, and a draughting
model is one only where it states a saved view.
Unsupported drawing graphics retain their source entity and references without
becoming geometric carriers.

### Saved views

A saved view is a named view of the model that no sheet lists. It transfers as a
drawing record of the kind view with no scale. `MODEL_GEOMETRIC_VIEW(name,
description, item, rep)` states one: `item` is its camera and `rep` is its
`DRAUGHTING_MODEL`. A draughting model that no such record names, and that lists a
camera that no `CAMERA_USAGE` names, states one too. The cameras of a
`CAMERA_USAGE` belong to the views of sheets. A complex instance states the name
and the description in its `CHARACTERIZED_OBJECT` partial and the item and the
representation in its `CHARACTERIZED_ITEM_WITHIN_REPRESENTATION` partial.

- **Name:** The name is that of the `MODEL_GEOMETRIC_VIEW`, else that of the camera, else that of the draughting model. A name of blanks is no name. CADIR decision: the camera name `origin assumed` is made up by the writer and names no view.
- **Camera:** The camera states the direction, the horizontal axis, the origin, the perspective and the section as it does for a view on a sheet. The origin is the model point under the centre of the view window, because no image box moves it. A camera that the `MODEL_GEOMETRIC_VIEW` names is that of the view where the draughting model lists it or lists no camera; each further listed camera that is of no other view is named in `drawing.fact-unstated`. Where the two records name different cameras, or where the view has no camera or several and none is named, the view keeps its name and what it shows, states no projection, and `drawing.fact-unstated` names the cameras. An origin or an eye distance that is not finite is absent and named in the same loss.
- **Section:** A camera clipped by one `PLANE` states the plane. A camera clipped by several states a section with no plane, because a CADIR section holds one plane; `drawing.fact-unstated` names each clipping record.
- **Shown shape:** A `MAPPED_ITEM` of the draughting model that maps a shape representation onto itself shows its product. One that maps it elsewhere shows the one occurrence of that product with this placement. A representation of no product shows its bodies, and so does a body, or a `STYLED_ITEM` of a body, that is an item. Where the map origin is a camera, the target is the placement. Any other item is named in `drawing.fact-unstated`.
- **Shown annotations:** The annotations of a view are the callouts and annotation occurrences that the draughting model lists, directly or as elements of an `ANNOTATION_PLANE`. An occurrence of a callout counts as the callout. A CADIR view names an annotation only where it is a dimension. A view thus names each dimension that a listed presentation depicts. An annotation that is not the one presentation of exactly one dimension is not named, and `drawing.view-annotations-unnamed` gives the number of them, once for each view.
- **Default view:** A `DEFAULT_MODEL_GEOMETRIC_VIEW` states the default view. A CADIR view has no member for it: the source setting `step:default_view` holds it, and `drawing.default-view-unstated` reports it.
- **Order:** The order of instances in the exchange structure has no meaning, and no record that this reader reads states an order of saved views. The views have no order.
- **Visibility:** `INVISIBILITY` on the draughting model sets `visible=false` on the view.
- **Number of views:** The validation property `number of views` is compared with the number of saved views. Properties of different definitions add up. `drawing.view-count-differs` reports a difference, or two different numbers for one definition.

The draughting model and the camera stay opaque where no other rule reads them,
as the camera of a view on a sheet does.

### Locally refined splines (AP242 E2–E4)

The STEP codec decodes `LOCAL_B_SPLINE`, `LOCALLY_REFINED_SPLINE_CURVE`,
`LOCALLY_REFINED_SPLINE_SURFACE`, `LOCALLY_REFINED_SPLINE_VOLUME`, and their
`RATIONAL_LOCALLY_REFINED_SPLINE_*` subtypes (both long names and Part 21 short
names `LCBSP`, `LRSC`, `LRSS`, `LRSV`, `RLRSC`, `RLRSS`, `RLRSV`, in simple or
complex instances) into the `step` native `locally_refined_splines` arena.

- Basis scaling factors (`constraints_scaling`: finite, `0 < s <= 1`) and
  rational weights (`weights_positive`: finite, `w > 0`) are stored, validated,
  and exported independently alongside 1-based local knot indices,
  multiplicities (`sum == degree + 2`), parameter domains, spline type,
  linearity/closed flags, and face/PMI associations.
- Valid curves and surfaces register neutral carrier identities in
  `geometry.curves` and `geometry.surfaces` (using an exact tensor-product
  `NurbsCurve` or `NurbsSurface` when equivalent with uniform basis scaling, or
  `Unknown` otherwise so non-tensor-product patches keep their true basis
  structure). Volumes retain all three parameter axes `(u, v, w)` in the native
  record.
- Invalid entities or entries (such as a missing scaling factor, a scaling
  factor outside `(0, 1]`, a non-positive rational weight, or a broken knot
  reference) are isolated with their entity identifier and field/item position
  via `geometry.locally-refined-spline-invalid`, leaving valid siblings intact.
- AP242 Edition 2 and Edition 3 exports regenerate local spline entities from
  `native.step.locally_refined_splines` with fresh entity numbers. AP242
  Edition 1, AP203, and AP214 lack these entities: exports emit
  `geometry.locally-refined-spline-editability-lost` separately from
  `geometry.locally-refined-spline-shape-deviation`, report
  `geometry.locally-refined-spline-volume-omitted` for volumes, and refuse
  export when `StepWriteOptions::refuse_lossy_local_splines` is set.
- Standalone AP242 validation (`locally_refined_spline_constraints`) checks
  received Part 21 bytes directly against the declared edition (rejecting local
  spline entities on Edition 1 and validating constraints independently on
  Editions 2, 3, and 4 without requiring a source sidecar).

### Manufacturing operation links and task-method graphs

The reader decodes executed/directed manufacturing actions (`ACTION`,
`EXECUTED_ACTION`, `DIRECTED_ACTION`, `ACTION_ACTUAL`, `ACTION_HAPPENING`),
explicitly-roled `ACTION_RELATIONSHIP` links, work-instruction documents and
revisions (`DOCUMENT`, `DOCUMENT_FILE`, `APPLIED_IDENTIFICATION_ASSIGNMENT`
with role `version`, `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS`,
`ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS_CONSTRAINED`,
`APPLIED_DOCUMENT_REFERENCE`), target and responsibility assignments
(`APPLIED_ACTION_ASSIGNMENT`, `APPLIED_ORGANIZATION_ASSIGNMENT`,
`APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT`), and inspection observations
(`ACTION_PROPERTY`, `ACTION_PROPERTY_REPRESENTATION`) into the `step` native
`manufacturing_operations` arena.

- Every collection is sorted canonically by logical identity rather than Part
  21 physical record order. Only relationships with explicit precedence or
  sequence roles participate in precedence cycle detection; rework, inspection,
  reference, trace, and generic roles do not imply ordering.
- Observation identities are scoped by part scope, operation key, and local
  observation key so identical operation labels or local identifiers in two
  parts remain distinct.
- Missing or dangling document references are retained as unresolved stubs and
  reported via `manufacturing.operation-document-unresolved` identifying the
  affected operation(s). Cycles in declared precedence edges are reported via
  `manufacturing.operation-precedence-cycle`.
- Per-operation document overrides allow updating the document revision for one
  operation without mutating the shared `ACTION_METHOD` or sibling operations;
  export emits distinct `ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS` records when
  effective document sets diverge so reopening without source preserves each
  binding independently.
- AP242 Edition 4 task-method graphs (`TASK_METHOD`, `TASK_METHOD_VERSION`,
  `TASK_INVOCATION`, `TASK_ELEMENT`, `TASK_ELEMENT_SEQUENCE`, `DECISION_POINT`,
  `LOOPING_ELEMENT`, `EXIT_LOOP`, `CONCURRENT_TASK_ELEMENT`,
  `SIMULTANEOUS_TASK_ELEMENT`, and explicit element/version relationships) are
  stored separately in the `step` native `task_method_graphs` arena. Legal
  loops never create precedence cycles or extra invocations, concurrent element
  members acquire no precedence edges, and incomplete links (missing
  `EXIT_LOOP` or missing/unresolved `TASK_METHOD_VERSION`) are reported via
  `manufacturing.task-method-link-incomplete`.
- On target bindings lacking these associations or Edition 4 task-method
  entities, the exporter distinguishes a retained opaque method from a usable
  graph, reports `manufacturing.operation-association-unavailable`,
  `manufacturing.task-method-graph-unavailable`, and
  `manufacturing.task-method-flattened`, and refuses export when
  `StepWriteOptions::manufacturing_links_policy` is set to
  `ManufacturingLinksExportPolicy::RefuseLossy`.
- Standalone AP242 validation registers `manufacturing_operation_links` and
  `task_method_graph_constraints` to validate received Part 21 bytes directly
  against the declared edition without a source sidecar.

### Design recipes separate from evaluated shapes

The reader decodes authored AP242 design recipes (`PROCEDURAL_SHAPE_REPRESENTATION`,
`PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE`, `VARIATIONAL_REPRESENTATION`,
`VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP`,
`EXPLICIT_PROCEDURAL_SHAPE_REPRESENTATION_RELATIONSHIP`, `EXPLICIT_CONSTRAINT`
and its geometric subtypes, `MEASURE_REPRESENTATION_ITEM` parameters with units,
`DESCRIPTIVE_REPRESENTATION_ITEM` recipe metadata and expressions, and linked
PMI targets) into the `step` native `design_recipes` arena.

- Authored recipe steps, parameters, expressions, and constraint roles
  (`constrained_elements` versus `reference_elements`) remain separate from
  evaluated or baked shape representations.
- Logical operation sequence order comes from
  `PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE.elements` rather than Part 21
  physical record order. Collections sort canonically by logical identity.
- Expressions use a pure unit-aware arithmetic subset. Unsupported expressions
  stay inert with their verbatim source text and report
  `design-recipe.unsupported-expression-inert`. Dependency cycles report
  `design-recipe.expression-cycle` and missing parameter or element
  dependencies report `design-recipe.missing-dependency`.
- Editing a driving parameter bumps the recipe revision, re-evaluates
  dependent safe expressions independently, and marks any mismatched current
  evaluated shape as stale (`design-recipe.stale-evaluated-shape`) until a
  matching caller-supplied replacement shape is paired.
- Missing or removed operation references report
  `design-recipe.missing-operation-ref`, and any PMI tolerance attached to a
  removed operation reports `design-recipe.broken-pmi-attachment`. Retained
  evaluated shapes do not suppress these losses.
- Retained opaque records remain separate from editable recipe data and report
  `design-recipe.opaque-recovery`. Alternate results, linked feature
  definitions, suppression states, occurrence scopes, and cross-part scopes are
  preserved across round trip.
- On target schemas that lack these AP242 entities (`AP203` and `AP214`), the
  writer omits illegal entities and reports `design-recipe.schema-unavailable`.
  Decoding design-recipe entities declared under a schema that lacks them
  reports `design-recipe.schema-mismatch`.
  `StepWriteOptions::design_recipe_policy` set to
  `DesignRecipeExportPolicy::RefuseLossy` refuses export when any design-recipe
  loss would occur.
- Standalone AP242 validation registers `design_recipe_separation` to validate
  received Part 21 bytes directly against the declared edition without a source
  sidecar.

### Configuration control, effectivity, and governance links

The reader decodes AP242 product revisions, configuration items/designs,
serial-numbered effectivities, occurrence transforms, revision-scoped bore
tolerances, document and executed-inspection bindings, scoped security
classifications, delivery manifests and `SIGNATURE;` byte ranges, interface
connector version graphs, person qualification assignments, scoped approvals,
and risk consequences into the `step` native `configuration_control` arena.

- Product, version, view, configuration, occurrence, and physical item
  identities remain strictly distinct. Supplied release statuses are carried
  verbatim without fabricating approvals.
- Explicit serial-number resolution picks a single revision when exactly one
  effectivity interval matches, preserves every definition when no selection is
  made, and reports `configuration.effectivity-ambiguous` or
  `configuration.missing-target` on overlapping intervals, removed effectivity
  references, or unknown revision targets without silently choosing the latest
  revision.
- The placement of a managed occurrence is the placement that the
  [order of the placement statements](#order-of-the-placement-statements) gives
  the same `NEXT_ASSEMBLY_USAGE_OCCURRENCE`, also where the document has no
  occurrence of it. An ambiguous usage and one without a placement state none.
  The writer relates the shape representation of the component view, as `rep_1`,
  to the one of the assembly view, as `rep_2`. It writes no placement for an
  occurrence without one, and none for a placement that is not a proper rigid
  motion, which it charges `occurrence.placement-not-rigid`.
- Occurrence-scoped edits update only the target occurrence transform without
  moving siblings or reassigning revision-bound documents, inspections, or
  approvals.
- Security classifications preserve occurrence-specific versus product-wide
  scopes and keep omitted responsible roles visible via
  `configuration.missing-responsible-role` (and scope narrowing via
  `configuration.scope-lost`).
- Delivery package verification checks only caller-supplied member bytes,
  retains expected digests when files change or go missing
  (`configuration.delivery-unverified`), preserves source `SIGNATURE;` byte
  ranges, and keeps caller trust verdicts `indeterminate` rather than marking
  edited derivatives verified.
- Interface connector `design`, `planned`, and `realized` versions validate
  directed links and the same-product constraint even under identical port
  labels and positions (`configuration.interface-product-mismatch`).
- E4 qualification assignments stay separate from signers and report exchanged
  or dangling person links (`configuration.qualification-changed`,
  `configuration.missing-target`) without matching by display label.
- Approval assignments preserve role, decision, actor, date, and exact target
  action, flagging `ACTION_METHOD` substituted for `EXECUTED_ACTION` via
  `configuration.approval-wrong-target-type`.
- Risk consequences preserve formation-specific versus product-wide scopes,
  keep derived dispositions `pending`, and never widen scope when an owner is
  dropped (`configuration.risk-scope-violation`,
  `configuration.missing-responsible-role`).
- Exporting earlier targets that lack applied configuration assignments or E4
  governance links emits `configuration.schema-unavailable`, decoding them
  under an earlier declared schema emits `configuration.schema-mismatch`, and
  `StepWriteOptions::configuration_control_policy` set to
  `ConfigurationControlExportPolicy::RefuseLossy` refuses lossy export.
- Standalone AP242 validation registers
  `configuration_control_and_effectivity` to validate received Part 21 bytes
  directly against the declared edition without a source sidecar.

### Assembly constraints, kinematic joint frames, and motion

The reader decodes AP242 assembly mating constraints
(`ASSEMBLY_GEOMETRIC_CONSTRAINT`,
`SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION`,
`PARALLEL_ASSEMBLY_CONSTRAINT`, `PERPENDICULAR_ASSEMBLY_CONSTRAINT`,
`COAXIAL_ASSEMBLY_CONSTRAINT`, `INCIDENCE_ASSEMBLY_CONSTRAINT`,
`ANGLE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION`,
`FIXED_CONSTITUENT_ASSEMBLY_CONSTRAINT`), kinematic structures and links
(`KINEMATIC_LINK`, `KINEMATIC_JOINT`, `REVOLUTE_PAIR*`, `PRISMATIC_PAIR*`,
`CYLINDRICAL_PAIR*`, `SPHERICAL_PAIR*`, `PLANAR_PAIR*`, `UNIVERSAL_PAIR*`,
`SCREW_PAIR*`, `GEAR_PAIR*`, `RACK_AND_PINION_PAIR*`,
`LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING`, `HIGH_ORDER_KINEMATIC_PAIR`,
`FULLY_CONSTRAINED_PAIR`, `KINEMATIC_LOOP`), named/sampled poses
(`MECHANISM_STATE_REPRESENTATION`), and time-indexed motion trajectories
(`LINK_MOTION_RELATIONSHIP`, `INTERPOLATED_CONFIGURATION_SEQUENCE`) into the
`step` native `kinematics` arena (populated only when material kinematic,
constraint, pose, motion, or actuation entities are present).

- Every collection is sorted canonically by logical identity rather than Part
  21 or XML physical record order. No general constraint solver is required.
- Joint attachment frames (`pair_placement_in_first_link`,
  `pair_placement_in_second_link`), positive sense, explicit units (degrees,
  radians, mm, m, inches), travel limits, couplings, contact geometry, and
  closed loops are preserved alongside reference configuration values kept
  strictly separate from sampled/named poses.
- Editing an occurrence placement preserves joint definitions and sampled poses
  separately. Missing joint endpoints (`kinematics.missing-endpoint`), unknown
  or incompatible units (`kinematics.unknown-unit`), and unsupported couplings
  (`kinematics.unsupported-coupling`) report the exact affected path and
  restriction while keeping unambiguous static occurrence placements usable.
- ISO 10303-4442 Domain Model XML actuation validation distinguishes
  `Dm1To2` (`Name` optional on `ActuatedPair`), `Dm3To4` (`Name` required
  before axis elements), and `Dm5` (`ActuatedDirection` with
  `ActuationAlongOrAroundAxis`, `Direction`, `Name`), rejects invalid axes such
  as `Ux` in all families, keeps `Absent` distinct from explicit `unactuated`,
  never infers axes from record order, and flags rotation/translation swaps via
  `kinematics.actuation-semantic-mismatch` even when XML schema validation
  passes.
- Additional loss codes cover `kinematics.unsupported-actuation`,
  `kinematics.motion-unrepresentable`, `kinematics.loop-unresolved`,
  `kinematics.constraint-incomplete`, `kinematics.schema-unavailable`, and
  `kinematics.schema-mismatch`.
- Exporting kinematics to older targets lacking AP242 kinematics (`AP203`,
  `AP214`) emits `kinematics.schema-unavailable` naming every unrepresentable
  link; `StepWriteOptions::kinematics_policy` set to
  `KinematicsExportPolicy::RefuseLossy` refuses any lossy export.
- Standalone AP242 validation registers `kinematic_and_assembly_constraints` to
  validate received Part 21 bytes directly against declared AP242 editions
  without a source sidecar.

### Electrical wire harness exchange

The reader decodes AP242 electrical wire harness structures (reused connector
definitions and placed occurrences with local frames and occurrence paths,
per-occurrence contact/pin instances, physical route nodes and segments such as
shared trunks and straight branches, ordered wire route sequences, separately
stored supplied cut lengths, and groupings for bundles, harness assemblies,
sleeves, protections, clamps, and clips) into the `step` native `harness` arena
(populated only when explicit harness entities or `cadmpeg.harness.v1:`
metadata items are present).

- Every collection is sorted canonically by logical identity while preserving
  each wire's ordered `route_segment_ids` traversal sequence and duplicate
  contact local IDs so ambiguity can be diagnosed explicitly.
- Reordering connector occurrences leaves all wire endpoint associations and
  canonical decode results intact.
- Moving a wire branch endpoint along its last straight segment updates the
  segment geometry and computed geometric route length while preserving the
  separately stored supplied cut length (`supplied_cut_length_mm`) without
  overwriting or conflating the two values. Valid positive slack is preserved;
  a supplied cut length shorter than the computed route length emits
  `harness.route-cut-length-diverged`.
- Missing contact/pin endpoints emit `harness.unresolved-pin` and duplicate
  contact local IDs emit `harness.duplicate-pin-id`, naming the exact affected
  wire and endpoint while leaving unaffected wires resolved and usable.
- Additional loss codes cover `harness.segment-missing`,
  `harness.grouping-unrepresentable`, `harness.mapping-unsupported`,
  `harness.schema-unavailable`, and `harness.schema-mismatch`.
- Physical geometry, wire list, connectivity, and grouping are compared
  independently so changes in one dimension do not mask equality or edits in
  another.
- A standalone AP242 Domain Model XML harness profile (`harness_xml.rs`)
  explicitly declares and validates the ISO/TS 10303-4442 schema version
  independently of the Part 21 profile.
- Exporting harness records to older targets lacking AP242 harness support
  (`AP203`, `AP214`) emits `harness.schema-unavailable` and
  `harness.mapping-unsupported` notes naming every affected wire and route
  segment; `StepWriteOptions::harness_policy` set to
  `HarnessExportPolicy::RefuseLossy` refuses any lossy export.
- Standalone AP242 validation registers `electrical_wire_harness` to validate
  received Part 21 bytes directly against declared AP242 editions without a
  source sidecar.

### Additive manufacturing build layout exchange

The reader decodes AP242 Edition 3/4 additive manufacturing build layouts
(design product definitions with distinct exact B-rep and tessellated shape
carriers, build platforms and support structures typed explicitly as
`process_resource`, build placements carrying build-space transforms, explicit
orientations, and source revisions, and separate process metadata) into the
`step` native `additive_manufacturing` arena (populated only when explicit
`ADDITIVE_MANUFACTURING_*` entities or `cadmpeg.additive.v1:` metadata items
are present).

- Every collection is sorted canonically by logical identity while preserving
  duplicate placement, support, and product identifiers so ambiguity is
  diagnosed explicitly.
- Build platforms and support structures are strictly separated from the
  delivered product assembly and counted separately from product instances.
  The downstream delivered-product BOM never includes a build plate or support
  structure as a purchased or delivered component, even when a placement target
  is removed or a support reference becomes ambiguous.
- Moving a build placement updates only that placement's build-space transform
  while preserving its explicit orientation, source revision, support
  association, sibling placements, and shared product definition.
- Design links, process metadata, exact shape carriers, and tessellated shape
  carriers remain distinct across round-trip; conflating exact and tessellated
  carriers emits `additive.shape-role-conflated`.
- Missing placement targets emit `additive.missing-placement-target` and
  missing, ambiguous, or duplicate support references emit
  `additive.ambiguous-support-target`, naming the exact affected build object
  (for example `placement:B` or `support:S1`).
- AP242 Edition 3 and Edition 4 legally carry `ADDITIVE_MANUFACTURING_SETUP`,
  `ADDITIVE_MANUFACTURING_SETUP_RELATIONSHIP`,
  `ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP`,
  `ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP`,
  `ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP`, and
  `ADDITIVE_MANUFACTURING_FEATURE`. Earlier declared schemas (`AP203`, `AP214`,
  `AP242-E1`, `AP242-E2`) do not define those entities and emit
  `additive.schema-mismatch` on read.
- Exporting additive build layouts to targets lacking AP242 Edition 3/4
  additive setup support emits `additive.schema-unavailable` and
  `additive.setup-reduced` notes naming the reduced build setup objects;
  `StepWriteOptions::additive_manufacturing_policy` set to
  `AdditiveManufacturingExportPolicy::RefuseLossy` refuses any lossy export.
- Standalone AP242 validation registers `additive_manufacturing_build_setup`
  to validate received Part 21 bytes directly across AP242 `E1`..`E4` editions
  without a source sidecar.

### Composite laminate stack and E4 instructions

Alongside the `product.composite-omitted` withholding that keeps plies, cores,
stock definitions, laminate tables, and sequences out of assembly
`ProductDefinition` and `Occurrence` counts (while preserving any real
mechanical part named `ply`), the reader decodes structured laminate definitions
into the `step` native `laminate` arena when composite layup entities, AP242
Edition 4 composite instructions, or `cadmpeg.laminate.v1:` metadata items are
present.

- Every collection is canonicalized by explicit sequence order and logical
  identity rather than Part 21 `#id` numbering so reordering source records has
  no effect.
- Swapping middle plies preserves total nominal thickness and keeps the signed
  orientation sequence and local material orientation frame distinct across
  export and re-read without the original STEP source.
- Drop-off zones record active and dropped plies, nominal thickness, boundary,
  stack direction, material, and support surface links. Missing material or
  local frame declarations emit `laminate.missing-material` or
  `laminate.missing-frame` naming the exact affected ply/layer.
- Processed cores, ply pieces, applied area, material usage, and declared
  validation properties are checked independently against computed stack totals;
  disagreements emit `laminate.validation-mismatch`.
- AP242 Edition 4 distinguishes point (`POINT_ZONE_GIVEN_BY_POINT` /
  `core_sample`), line (`GUIDE_CURVE`), and area
  (`FIBRE_ORIENTATION_TOLERANCE_REGION`) composite instructions with separate
  specification IDs, shapes, assignments, scopes, revisions, and measured
  extents, transformed cleanly into fixed assembly coordinates under rotated
  occurrences.
- Deleting a ply never reassigns or widens its instructions to overlapping plies
  or the whole panel; missing targets emit `laminate.unresolved-instruction` and
  missing occurrence placements emit `laminate.unsupported-placement`.
- Native AP242 Edition 4 composite instruction entities appearing under earlier
  declared schemas (`AP203`, `AP214`, `AP242-E1`..`E3`) emit
  `laminate.schema-mismatch`.
- Exporting laminate stacks or E4 composite instructions to targets that lack
  native support emits `laminate.schema-unavailable`,
  `laminate.property-reduced`, and `laminate.instruction-reduced` notes naming
  every reduced item before any widening; `StepWriteOptions::laminate_policy`
  set to `LaminateExportPolicy::RefuseLossy` refuses any lossy export.
- Standalone AP242 validation registers `laminate_stack_and_instructions` to
  validate received Part 21 bytes directly across AP242 `E1`..`E4` editions
  without a source sidecar.
