# FreeCAD `.FCStd`

Record offsets, field widths, and endianness are also maintained as a machine-checked table in [`docs/layouts/freecad.md`](../layouts/freecad.md), generated from `docs/layouts/freecad.toml`. That table is the canonical source for the numbers; the prose below carries the semantics. `cargo test -p cadmpeg-layout-tables` proves the two agree.

## 1. Support envelope

The primary write envelope is a ZIP archive containing `Document.xml` with document
`SchemaVersion=4` and `FileVersion=1`. The decode envelope accepts document schemas 2, 3, and 4.
The application graph may contain core App, Part, PartDesign, Sketcher,
Spreadsheet, Assembly, TechDraw, and GUI persistence records. Exact shapes may use text or binary
B-rep side entries. GUI state, thumbnails, persistent element maps, and string-hasher tables are
independently optional. Each archive entry is one part. A Geometry property needs the side entry
that holds its payload. An exact shape whose direct `Part` carrier names an entry the archive lacks
keeps its property XML, decodes no shape, and is one loss naming the entry; the other shapes decode.

Outside the XLink properties, a non-empty `file` or `File` value attribute names one side entry,
and an empty one names none.

Source-less construction declares application objects, runtime types, ordered dependencies,
recursive typed property values, and named side entries. New object declarations carry
`Touched="1"` so ordinary native recomputation executes their construction. It materializes the
same native graph used by decoded documents before encoding. This permits general extension-object retention and
parametric core objects without requiring a source archive; unsupported semantics must be supplied
as named records or rejected, never silently approximated.

Schema 2 has one `Features` declaration section and one `FeatureData` value section. Schema 3 and
schema 4 have one `Objects` declaration section and one `ObjectData` value section. The section and
record names are part of the schema grammar and are not interchangeable. The root attributes use
the canonical spellings `SchemaVersion`, `FileVersion`, and `ProgramVersion`; lowercase aliases and
duplicate section elements are invalid.

Recovery directories, unpacked project trees, backups, and unrelated ZIP archives are not FCStd
documents.

## 2. Container identity

An FCStd document is identified by ZIP framing plus a root `Document.xml` entry whose XML document
element and version attributes identify the persistence document. A ZIP signature alone is not an
FCStd identity marker.

Entry names are unique, relative paths. Absolute paths, parent traversal, and
names whose normalized form aliases another entry are invalid. Encryption and unsupported compression prevent a member from supplying an interpreted payload, without changing its bounded stored extent. Logical entry size, total expanded
size, entry count, nesting depth, and expansion ratio are bounded before allocation or
decompression.

A ZIP tool can add an entry for a folder: its name ends in one `/`, the path before that `/` obeys
the rules above, and its uncompressed size is zero. Such an entry holds no payload. A name that ends
in `/` with content is invalid.

`Document.xml` is the authoritative application object and property graph. `GuiDocument.xml` is a
presentation graph. Both XML roots use the canonical `SchemaVersion` spelling; the lowercase
`schemaVersion` alias is invalid. Other entries acquire meaning only from typed references in
either graph; unreferenced entries remain named archive records.

Each side-entry reference names one ZIP member. The member's complete uncompressed byte sequence
is one payload, and the ZIP member boundary is the only generic side-entry framing. A property
runtime type may define an internal grammar for that payload. A runtime type outside the registered
property grammar does not define a generic internal framing or field model; its complete payload
remains one named opaque record.
There is no application-wide header outside the exact typed property or persistence writer; the
member bytes are exactly the payload emitted for that request.
The producer allocates one archive member for each typed side-entry request. A repeated requested
name receives a unique suffixed name, and the returned name is the XML reference. Two properties
requesting the same source payload therefore receive separate archive members; a producer-created
typed side entry has one requesting property or payload owner.

Side-entry restoration is a forward-only request stream, not a lookup by entry name. Parsing
`Document.xml` registers requests in restore order: the document string hasher, document
properties, then object values and their property-owned payloads. Schema 2 uses `FeatureData`;
schemas 3 and 4 use `ObjectData`. A shape registers its B-rep before its saved string hasher and
element map. Each encountered ZIP member is matched only against the unconsumed suffix of the
request stream. A match consumes that request and every earlier unconsumed request. An
unregistered member is skipped. A member that registers a local XML reader consumes that reader's
side-entry stream recursively before the parent resumes. Physical local-member order determines
this stream; central-directory order does not.

`GuiDocument.xml` is registered after the application document's requests. Its view-provider
payloads belong to its local reader and follow it. Independent named records can be skipped
without advancing the request stream. A retained archive keeps these physical order relations,
including records whose internal request grammar is opaque. An identity-sorted native record
arena does not define member order; local-header positions in the physical ledger do.

A source-less document uses its emitted property order as its request order. Named payloads for
these requests precede `GuiDocument.xml`; its payloads follow it in GUI request order. Unreferenced
named payloads retain their supplied order after the registered streams. A source-less request
must name an available payload. Distinct restoration requests require distinct member names,
even when their payload bytes are equal: one member cannot satisfy two positions in the request
stream. External document links do not register side-entry requests. A dependency reference to a
shared string hasher uses its hasher index; it does not repeat a request for its member.

`GuiDocument.xml` has at most one `ViewProviderData` container. `ViewProvider` names are unique.
Each provider has one direct `Properties` container, and direct property names are unique within
that container. Registered GUI property types define the cardinality of their value elements;
unregistered properties retain their ordered values without semantic dispatch.

An `Expand` element in `GuiDocument.xml` records the saved expansion of the document tree. Each
child `Expand` element names one expanded tree item by object name in its `name` attribute and
nests the expanded items beneath that item. An empty `Expand` element records that no item is
expanded. A `ViewProvider` may also
carry its own `expanded` attribute.

Each `ObjectData` object has at most one direct `Extensions` container and at most one direct
`Properties` container. When both are present, `Extensions` precedes `Properties`. An extension
container's `Count` equals its `Extension` records. Extension names and runtime types are unique
per owning object. A nested `Properties` container belongs to its enclosing `Extension` record;
ownership is not selected by extension name. Duplicate direct containers, extension names, and
extension runtime types are malformed.

In schema 2, `Features.Count` equals the number of `Feature` declarations. Each declaration has a
unique `name` and a `type`. `FeatureData.Count` equals the number of `Feature` value records. Each
value record has a unique `name`. Declaration and value-record name sets are equal. Declaration
order is object order.

In schemas 3 and 4, `Objects.Count` equals the number of `Object` declarations. Each declaration
has a unique `name` and a `type`. `ObjectData.Count` equals the number of `Object` value records.
Each value record has a unique `name`. Declaration and value-record name sets are equal.
Declaration order is object order. Redundant declaration, value-record, dependency, extension, property, and transient counts do not delimit XML elements. Element boundaries and unique names own their populations.

In schemas 3 and 4, an object declaration's nonzero integer `Touched` attribute retains pending
recomputation across document restoration. A changed input property with a retained cached shape
requires this declaration state so ordinary recomputation updates the shape and its dependents.
A property-value edit with no value change leaves the state unchanged. Document properties and
object labels do not request object recomputation. Output status bits 7 and 27 and the static
no-recompute status bit 23 exempt the property from requesting recomputation. Runtime status bit
11 alone does not exempt it. Schema-2 feature declarations have no restored `Touched` state.

The presence of the `Objects` section's `Dependencies` attribute enables dependency records. An
enabled section contains exactly `Objects.Count` `ObjectDeps` elements before the object
declarations, in the same order and with the same names. Each `ObjectDeps.Count` equals its number
of `Dep` children. `ObjectDeps` names are unique. An optional `AllowPartial` is a positive integer
and remains attached to its object. A section without `Dependencies` contains no `ObjectDeps`
elements. Dependency records preserve directed edges; the native envelope does not require the
dependency graph to be acyclic.

## 3. Version dispatch

`SchemaVersion` alone selects the object envelope. `ProgramVersion` selects legacy
transparency conversion and feature-value migrations, including chamfer direction
and hole-cut enumeration. An absent `FileVersion` has value zero.
`FileVersion` does not select the object or property-container
envelope. It selects versioned side-entry details such as string tables and complex geometry.
Property runtime type and value tag select a property-value grammar.

The decoder retains an unparseable `FileVersion` without numeric interpretation.
Nonempty version-dependent inline legacy element maps remain source-only; independently
framed B-rep and side-entry data still decode. Canonical version attributes control
interpretation when a lowercase alias conflicts, with a diagnostic for the conflict.

Document properties and object properties use the same `Properties` container in schemas 2, 3,
and 4. The document root has at most one direct `Properties` container; duplicate root
containers are invalid. `Properties.Count` equals the number of `Property` records. An optional
`TransientCount` equals the number of `_Property` records. Each record has a `name` and `type`.
Property names are unique across both record kinds within one container. A property family is
selected by an exact registered runtime type. An unregistered runtime type does not select a family
from a substring of its name.
A missing unrelated file attachment does not supply admitted side-entry data. A Geometry property needs only the side entry that holds its payload; for an exact shape, that is the entry its direct `Part` carrier names. A malformed payload of a link property or of an `App::PropertyEnumeration` has source-only XML and no admitted values or links; no empty link or replacement scalar is inferred, and each reader sees the property as absent. It has the loss `metadata.persistence-payload-unresolved`.

An `App::PropertyEnumeration` has exactly one direct leaf `Integer` with the zero-based index of the
selected entry in `value`; a negative index selects nothing. When the `Integer` has
`CustomEnum="true"`, it is followed by exactly one `CustomEnumList`; its `count` equals the number of
direct `Enum` children, and each `Enum` has a `value` attribute and no child elements. Without that
marker, `CustomEnumList` is absent. The index selects from this list when it has entries, and from the
built-in list of the property otherwise. An index past a list that has entries is malformed. GUI
enumeration properties have the same grammar.

A `Property` contains its runtime-type-specific value XML. A `_Property` has no persisted value.
A transient `Placement` restores the rigid root location of the object's stored `Shape`, or the
identity when the object has no `Shape`; a stored `LinkPlacement` or `Placement` alias supplies a
link's placement. The rule covers only the object's own placement. A transient `AttachmentOffset`,
and a transient placement or offset of a joint, has no known value.
Status and dynamic-property metadata are optional record attributes. Property container dispatch
does not depend on `SchemaVersion`, `FileVersion`, or `ProgramVersion`.

`PropertyIntegerConstraint` and `PropertyPercent` use one `Integer` root. The root has a required
`value` and may carry numeric `min`, `max`, and `step` attributes. `PropertyFloatConstraint`,
`PropertyPrecision`, `PropertyQuantityConstraint`, and the `PropertyAngle`, `PropertyArea`,
`PropertyLength`, and `PropertyVolume` subtypes use the same form with a `Float` root and finite
floating-point attributes. The plain scalar and quantity writers serialize only the `value`
attribute.
When a dynamic constraint is written, the producer emits all three constraint attributes; restore
accepts each independently, defaulting missing bounds and step. The format does not add a
min/max/step ordering rule beyond numeric parsing.

Link properties use a closed runtime-type and value-tag grammar. All runtime types in this
grammar have the `App::` prefix. `PropertyLink` and its
`Child`, `Global`, and `Hidden` variants contain one `Link` with a `value` object name.
`PropertyLinkList` and its three variants contain one `LinkList`; `count` equals the number of
`Link` children, and each child has a `value` object name. `PropertyLinkSub` and its three variants
contain one `LinkSub` with a `value` object name and a `count` of `Sub` children. Each `Sub` has a
`value` subelement name. `PropertyLinkSubList` and its three variants contain one `LinkSubList`;
`count` equals the number of `Link` children, and each child has an `obj` object name and a `sub`
subelement name. A `Link` root, a `Link` child, or a `Sub` child in these local carriers has no
element children. `PropertyPlacementLink` uses the `PropertyLink` grammar.

`PropertyXLink`, `PropertyXLinkSub`, and `PropertyXLinkSubHidden` contain one `XLink`. Its `name`
is the object name. An optional `file` is the external document path; an absent or empty `file`
selects the current document. Zero subelements use no `sub` or `count` attribute. One subelement
uses the `sub` attribute. Multiple subelements use `count` and the same number of `Sub` children,
each with a `value` attribute. `PropertyXLinkSubList` and `PropertyXLinkList` contain one
`XLinkSubList`; its `count` equals the number of child `XLink` values. A `shadowed` attribute on a
subelement carrier supplies the restored subelement value; the primary `sub` or `value` remains
the compatibility name. These counts and child rules apply to direct element children. An `XLink`
has no other element children, and each direct `Sub` is a leaf. Other carrier names and simultaneous
`sub` and `count` carriers are invalid. A property type outside this registry retains its XML but
does not infer link targets from nested tag names.

## 4. Identity and retention

Every document object has a stable identity composed from the document identity and its persisted
object identity. Every property identity includes its owner and persisted property name. Source
order is significant for declarations, properties, links, and side-entry requests.

Unknown object and property types retain their type name, owner, persisted name, status and dynamic
metadata, links decoded by a registered grammar, raw XML span, referenced entry bytes, and source
order. Unknown application records remain named records rather than being merged into one
document-wide payload.

A decode at `DecodeDepth::Geometry` keeps of the `fcstd` native records only the `document`
record, the `objects` arena, and the `entries` records that a model asset names; a report note
states this. Its native validation checks object identity and dependencies and the digests of the
kept entries.

A `Design` decode whose caller reads no `fcstd` records keeps the same records, and each `properties`
record that the model or the stub of a given-up part names. A decode that keeps no
`physical_ledger` names the `document` record as the container of an archive entry that it gives up.

Serialized Python and extension payloads are inert bytes. Reading, inspecting, validating,
diffing, and exporting never executes or imports them.

## 5. Measurement semantics

Native scalar text and native quantity values are retained exactly. Neutral model-space lengths
are millimetres. Angles retain whether the native value is radians or degrees. Parameter domains,
placements, orientation, tolerance values, and display-unit settings are distinct fields; display
units do not rescale model geometry.

## 6. Byte accounting

The physical archive and every decompressed logical entry each have an independent byte ledger.
Ledger spans are ordered, non-overlapping, and cover the complete stream.

Physical ZIP spans classify local headers, names, extra fields, compressed payloads, data
descriptors, central-directory records, end records, archive comments, and legal padding.
Compressed bytes and the corresponding logical entry bytes belong to different ledgers.

Logical XML spans classify declarations, delimiters, comments, whitespace, and escaping as
structural bytes. Typed values own their exact lexical spans. A retained record owns one named
opaque span with its declared length and digest. No byte may be both typed and opaque.

The `entries` arena holds one record per readable archive entry. `byte_len` and `sha256` state the
length and SHA-256 of the logical entry bytes. Where the archive stores the entry with compression
method 8, `data` holds the stored raw DEFLATE stream and `encoding` is `deflate`; otherwise
`encoding` is absent and `data` holds the logical bytes. A reader of a `deflate` record inflates
the stream and requires exactly `byte_len` output bytes, the end of the stream at the end of
`data`, and the stated SHA-256.

## 7. Exact shapes

The exact-shape runtime type is `Part::PropertyPartShape`. Other runtime types do not select
exact-shape or persistent element-map parsing. Part shape properties reference text or binary
B-rep entries. Shape records retain native table
indices, locations, geometry carriers, topology, tolerances, flags, parameter ranges, and pcurves.
A B-rep payload states each table, pole, knot, node, and triangle count before the records it
counts, so each record of a count follows it in the payload. The knot multiplicities of a 3D
curve or a surface sum to at most its pole count plus its degree plus one. A parameter curve may
store a longer knot vector; the decoder reads one of up to 2,000,000 knots in a text or binary
payload as stored, and the transfer refuses the pcurve.
A knot multiplicity is at most the degree plus one in both text and binary payloads.
The direct `Part` carrier is the only exact-shape side-entry admission point. A non-empty `Part
file` attribute names that property's one text or binary B-rep entry; an inline `brep` or `binary`
carrier has no side entry. An exact-shape property has at most one `Part` carrier and at most one
`ElementMap2` carrier. Each direct carrier belongs to its enclosing property. Duplicate direct
`Part` carriers are malformed. A missing direct `Part` carrier, or a file attribute on another
descendant, retains the exact property without selecting a side entry. An archive extension, entry
role, or payload signature does not admit a second B-rep payload.
When element-map metadata is present, one property owns one direct compatibility `ElementMap`
marker and one direct `ElementMap2` carrier. In the new write layout, an empty map is represented
by direct `ElementMap` alone. A non-empty new-layout map uses one direct `ElementMap new="1"`
marker followed immediately by one direct `ElementMap2`; a non-empty `ElementMap2 file` names that
property's side entry, otherwise its inline bytes are the map payload. FreeCAD restore searches
forward for `ElementMap2` after a marker with `new` set, so intervening or nested XML does not stop
that carrier from being read. An `ElementMap2` without an `ElementMap` marker is not an independent
carrier: restore's marker search reaches the end of the XML and raises an XML parse error, and a
subsequent save writes an empty marker without the map payload.

A compatibility `ElementMap` marker without `new` is itself the legacy carrier. If it has a
non-empty `file` attribute, that side entry is consumed before the marker `count`: a
`BeginElementMap v1` header selects the element-map stream described below; otherwise the side
entry begins with a decimal record count and carries that many records of indexed name, mapped
name, decimal string-id count, and decimal string ids. Without `file`, `count="0"` is empty. A
positive count in a document with `FileVersion` above one carries the same records inline as
whitespace-delimited text; a positive count in an older document carries exactly that many direct
`Element` children, with `value` as the indexed name, `key` as the mapped name, and optional
decimal `sid` values. The indexed-name type is ASCII letters or underscore followed by an optional
decimal index. A legacy record occupies that type's indexed position; empty positions remain in
the group. The side-entry v1 map retains child-map descriptors and persistent-name chains; its
root size is the sum of root mapped names and root child spans.

CADIR decision: neutral element-map admission requires one direct `Part`, one direct
`ElementMap new="1"` marker after it, and that marker's immediate direct `ElementMap2` successor.
Nested, duplicate, missing, or non-successor new-layout carriers are decode refusals and do not
assign persistent names to neutral topology. A direct marker without `new` is admitted as the
legacy carrier described above; its side entry, inline records, or direct `Element` children form
one map owned by that property. Multiple exact-shape properties emit independent `Part` and
element-map carriers and independent side-entry requests; no carrier is shared across properties.
An OCCT parabola edge parameter `u` maps to the STEP parabola parameter `t = u / (2f)`, where `f`
is the focal distance. A two-dimensional parabola pcurve retains the OCCT parameter `u`.
A STEP replica of a two-dimensional pcurve uses the seven-parameter
`CARTESIAN_TRANSFORMATION_OPERATOR_2D` sequence defined in the [STEP specification](step.md).
AP203 edition 1 uses `CARTESIAN_TRANSFORMATION_OPERATOR` with the same sequence.
Its inherited representation-item name, transformation name, and transformation
description precede the two axes, local origin, and scale. A 3D replica adds the
third axis after scale. A chart reflection retains the curve parameter and reverses
the chart handedness; it does not reverse the curve parameter.
For a bounded circle or ellipse edge, the neutral start parameter is wrapped into `[0, 2π)` and
the serialized sweep is preserved. A full-period edge retains its serialized phase.
A non-periodic B-spline's evaluable domain is bounded by its degree-th and pole-count-th expanded
knots. A 3D edge endpoint outside that domain by at most `1e-12 * max(1, abs(boundary_knot))`
normalizes to the boundary knot. Each normalization neighborhood is limited to one quarter of
the domain width. Interior endpoints and larger excursions retain their values. Native edge
ranges and knot values remain independently retained.

A periodic B-spline pcurve's period is the positive width of its evaluable knot domain. Its
coedge range retains the unwrapped phase and may cross the knot-domain seam. Point and derivative
evaluation reduce the parameter by whole periods into that domain. A use spans at most one
period in either direction; an explicit trimmed carrier keeps its own bounded interval.
Transient table indices do not constitute persistent element identity. Persistent element names
exist only when an element-map record supplies them.

Text shape sets accept the complete declared header band V1 through V3. Binary shape sets accept
V1 through V4. The version controls checked-flag restoration, cached curve-on-surface UV endpoints,
point-representation framing, and triangulation normals. Headers outside those closed ranges are
rejected before table parsing.

Every text shape set has exactly one supported topology header and exactly one marker for each
`Locations`, `Curve2ds`, `Curves`, `Polygon3D`, `PolygonOnTriangulations`, `Surfaces`,
`Triangulations`, and `TShapes` table. The markers occur in that order. Duplicate or missing
markers are invalid.

Polygon carriers are also transferred as bounded neutral geometry. An edge without an exact 3D
curve uses its stored 3D polygon or polygon-on-triangulation nodes as a polyline, retaining explicit
parameters when present and scaling the chordal deflection with the carrier location. A face
without an analytic or spline surface uses its linked triangulation as a polygonal surface. The
same transformed vertices and zero-based triangle indices remain available as occurrence-owned
tessellation; no analytic carrier is inferred from sampled data.

A shape value optionally carries an element-map version and a zero-based document string-table
index. When the document has `StringHasher="1"`, its direct `StringHasher` value is table index
zero; in the new layout its direct `StringHasher2` successor carries that table inline or by side
entry. A shape-owned distinct hasher is emitted once as a direct `StringHasher` value after the
owning shape property's direct `Part`; other shape properties share it through `Part HasherIndex`.
A newly encoded string table uses a legacy marker whose immediately following direct XML element is
`StringHasher2`; it either contains the table stream or names a side entry. A legacy marker without
`new` is itself the table carrier. Nested or duplicate `StringHasher` values, an orphan
`StringHasher2`, and a non-successor `StringHasher2` are malformed. Side-entry streams begin with
`StringTableStart v1` and a decimal record count. Each record begins with a hexadecimal string id,
a hexadecimal flag word, and zero or more dotted hexadecimal string-id references. A leading
minus on an id encodes a positive delta from the preceding id. Dotted references are deltas from
the corresponding preceding references; references beyond that preceding vector are encoded as a
subtraction from the current id. Non-postfixed payloads use a decimal newline count followed by a
colon and exact text. Postfixed payload fields are whitespace-delimited according to their flag
bits. XML and stream counts must agree.

A newly encoded element map likewise uses a compatibility marker followed by a second XML element,
inline or side-entry. A side entry begins with `BeginElementMap v1`. The stream then carries a map
id, an ordered postfix dictionary, a positive map-node count, and contiguous one-based map nodes.
The optional XML count is retained as native metadata and does not frame the map stream. The
stream's map, child, and name counts delimit its records.
Each node contains ordered indexed-name groups. A group contains child-map descriptors followed by
one persistent-name chain per transient indexed element. Each child-map descriptor has seven
whitespace-delimited fields: child index, offset, count, tag, map index, postfix, and string-id list.
Child index, offset, count, and map index are signed 32-bit decimal integers. Child index and offset
are nonnegative. The tag is a signed decimal integer. Map index zero states no child map; a positive
map index names a preceding node and is less than the current node's one-based index. The string-id
list starts with `0` and appends decimal string ids separated by periods.
Chains terminate with `0`; each name
encodes a literal or dictionary-derived base, a postfix-dictionary index, and persistent string-id
references. The final node owns the shape. Group order and name position establish `Face1`,
`Edge1`, `Vertex1`, and the corresponding other topology-kind indices. Name position zero is
reserved; the transient element with one-based index N uses name position N. Each placed root
repeats the same one-based position sequence. For each topology kind, the producer assigns
one-based positions from a `TopTools::IndexedMapOfShape` populated by `TopExp::MapShapes`.
`MapShapes` considers the supplied root before its children. A root or descendant whose kind is the
requested kind occupies the next position and is terminal for that map; its direct children are not
examined for that requested kind. A non-matching node is traversed in pre-order depth-first order
through direct `TopoDS_Iterator` children, and the indexed map assigns the next position at first
encounter. Its `TopTools_ShapeMapHasher` key uses `TopoDS_Shape::IsSame`: equal `TShape` and
composed location share one position regardless of orientation; a copied `TShape` or a different
location receives a new position. `TopLoc_Location::IsEqual` defines location equality by the same
elementary datum sequence and powers, with no numeric tolerance. `TopLoc_Location::IsIdentity`
selects only the exact identity location. Element-map names bind to these producer positions. The
decoder carries that source position with each transferred neutral occurrence. It does not derive
the position from neutral arena order. These transient positions are connected to persistent names
and to placed neutral occurrences; they are never exposed as persistent identity by themselves. Counts,
indices, dictionary references, string references, property ownership, and neutral topology links
are validated without synthesizing missing names.
A repeated use of one OCCT shape identity at one composed location, including a reversed use,
occupies the first indexed position. A distinct copied shape at that location and a shape at a
different location occupy separate indexed positions. A nested compound root therefore occupies
one `Compound` position; its nested and later sibling compounds are not visited for that map.

Location zero is the empty datum chain. Each elementary location record introduces a distinct
identity, including an elementary record whose matrix is the identity matrix. Compound factors
refer to earlier location records and multiply on the left in serialized order. Signed powers
expand a referenced chain; negative powers reverse its order and negate its powers. Adjacent
powers of the same elementary datum combine, and a zero sum removes that datum pair. Nonadjacent
datums do not commute. This reduced chain determines location identity independently of matrix
arithmetic. An empty compound record has the empty chain.

The native location chain is applied exactly once at the owning topology level. Display
tessellation is presentation data and does not replace an available exact shape. Each root shape
use is a distinct neutral occurrence. Repeated root uses of the same shape at the same placement
retain their serialized root order as an occurrence discriminator; they do not share body,
region, shell, face, loop, coedge, edge, vertex, or point identity.
CADIR decision: below the root, a region, shell, face, loop, or coedge is keyed by its shape and
location identity, so a compound or a shell that lists one shape twice at one location identity
lists one element twice. A face listed again at one location identity under another shell, or
with the other sense, is another face, as the two sides of a face that two solids share: its key
appends `~use<n>` (escaped `%7Euse<n>` in the id), where `n` numbers the face's distinct uses in
listing order from 2, and its loops and coedges take their keys from it. The element name binds the first use. Otherwise the
first listing is the element (CADIR §2.2), as edges, vertices, and points already are. Each
record a later listing restates with the same content is read and not stated, and is charged one
`fcstd/topology.record-repeated` loss that names the payload and the record's id. A region or a
shell restated with other content, as a shell that two solids list, is emitted as read, and the
decode wrapper's rule for a repeated id applies (CADIR §2.8). Body kind and shell closure count
every listing.
A body's kind is its topology's dimension. An edge occurrence in a shell is an edge shape at the
location identity of its composed face, wire, and edge use locations, so one edge shape at two
location identities is two occurrences. Each boundary use of an edge occurrence by a face's wire is
forward or reversed by the composed orientation of its face, wire, and edge uses. A shell is
closed when each non-degenerate boundary edge occurrence has as many forward as
reversed uses, and at least one of each. The closed flag (the fifth of the `free,
modified, checked, orientable, closed, infinite, convex` flags) does not determine closure. A
`Solid` whose children are all closed shells is a solid body. A `Solid` whose children are all
shells, with at least one open shell, is a sheet body. A `Solid` with no child or with a child
that is not a shell is a general body. A `Shell` or `Face` is a sheet and a `Wire`, `Edge`, or
`Vertex` a wire. A `Compound` or `CompSolid` has the kind its member shapes share, so a compound that holds
one closed solid is a solid body; members of different kinds make it a general body.

`Forward` and `Reversed` wire and edge uses supply the face boundary incidence.
An `Internal` or `External` use supplies non-boundary topology. A wire can contain both
boundary and non-boundary edge uses. A seam can use the same edge twice with opposite orientations.
CADIR decision: non-boundary edges transfer as shell wire geometry. An edge that also has boundary
uses retains its boundary ownership. Repeated non-boundary uses share one shell wire edge. Their
face incidence and native orientation remain in the native shape record, with
`fcstd/topology.non-boundary-incidence-retained`.
Across shells of one shape payload, boundary incidence has precedence over wire membership.
An edge with no boundary incidence has its first listed shell as its neutral wire owner.
Additional wire memberships remain in the native shape record with
`fcstd/topology.wire-ownership-retained`.
A face with no boundary wire on a plane, cylinder, or cone states no boundary; its neutral face is
partial (CADIR §5.6), with `fcstd/topology.face-boundary-unstated`.
A face with no surface and no triangulation has no carrier. The decoder does not state it: its shell
is `unstated: members` (CADIR §5.6), with `fcstd/topology.face-surface-unstated`. A shell of which no
face has a carrier stays, and the other bodies of the shape are kept.
A face whose every boundary wire uses one seam edge forward and reversed, where the edge's two
parameter-space curves on the face surface are equal records, encloses no (u, v) area. The
reader keeps that face with its loop and coedges as stored, with
`fcstd/topology.zero-area-seam-face`. A seam whose two curves differ charges no loss.

A vertex occurrence has the identity of its vertex TShape and composed location chain within
its body root. A direct compound child can name the same occurrence as an edge endpoint.
CADIR decision: edge endpoint incidence takes precedence over an additional free-vertex use
of that occurrence. The additional use remains in the native shape record, with
`fcstd/topology.free-vertex-incidence-retained`. A shell or region that contains only that
additional use supplies no neutral container. Vertex and point geometry remain present.
Different vertex TShapes or different location identities remain distinct, including vertices
with equal coordinates or equal placement matrices.

An edge endpoint accessor visits the edge's direct child uses in serialized order. Its endpoint
incidence has exactly one `Forward` vertex use and exactly one `Reversed` vertex use: `Forward`
supplies the start vertex and `Reversed` supplies the end vertex. A closed or degenerated edge
can use the same vertex identity in those two oriented uses. A degenerated edge remains valid
without an exact 3D curve representation. `Internal` and `External` child uses are additional
non-endpoint uses and do not supply endpoint incidence. A second `Forward` or `Reversed` use, or
the absence of either required orientation, is malformed.
CADIR decision: endpoint incidence admits only one `Forward` and one `Reversed` use; it ignores
`Internal` and `External` uses for endpoint selection and refuses duplicate or missing endpoint
orientations.

Edge geometry access follows serialized representation order. Repeated 3D-curve representations
are equivalent only when their referenced curve records, composed carrier locations, and parameter
ranges are equal. Equivalent repeats select the first representation for the exact neutral
carrier and parameter range. A repeat with different curve geometry, carrier location, or
parameter range is malformed. Only when no 3D curve exists can the first stored polygon
representation supply an approximate carrier; a second fallback polygon is malformed. Polygon
carriers that coexist with an exact 3D curve do not compete for the neutral carrier.

Pcurve restoration processes representations in serialized order. A later single or paired
pcurve replaces the preceding representation for the same surface identity and native location.
The replacement supplies its own curve references and parameter range. A native location has an
ordered chain of elementary-location identities and integer powers; equal affine matrices do not
establish equal native locations. A surface and location with no later replacement keep their
representation. When no representation matches the face's native location chain and exactly one
representation for that surface has an equal matrix and a reduced chain equal to the face's after
removing exact-identity elementary locations, that representation supplies the pcurve references
and range. Face access selects the restored representation on its surface and relative native
location. A closed-surface representation supplies its second pcurve when the edge use is
reversed. A primary and secondary pcurve in one closed-surface representation are one paired edge
representation, not duplicate matching pcurves for one face use. Polygon carriers are separate
representation families and are not implied by pcurve multiplicity. The
parameter range of a representation runs in the direction of the edge. A reversed edge use
states it from its end to its start. A degenerated edge has no 3D curve; the parameter
range of its pcurve states which part of the collapsed side of the face it covers.
A 3D-curve range whose first parameter is the larger one is malformed. A pcurve range of that
form gives no interval on the face, and the pcurve and the edge stay valid.

The neutral analytic-surface frame uses the cross product of its axis and reference direction.
If the persisted plane frame has the opposite V direction, the pcurve V parameter is negated. If a persisted cylinder, cone, sphere, or torus frame has the
opposite circumferential direction, the pcurve U parameter is negated. Either reversal also turns
the neutral surface normal against the persisted one, so the face's sense against its neutral
surface is the persisted face orientation reversed; its wires keep their orientation. A trimmed or
offset surface takes the reversal of its basis. A cone pcurve V parameter
is also multiplied by the cosine of the cone half-angle to convert persisted slant distance to
neutral axial distance. A surface of revolution uses U as its rotation angle and V as its directrix
parameter. A rectangular-trimmed surface retains its basis parameterization. Its bounds describe
the declared rectangle; point and derivative evaluation delegate to the basis, including outside
that rectangle. Face pcurves on a rectangular-trimmed surface use the basis coordinates.

The serialized edge child uses provide endpoint incidence but no radial-neighbor relation. The
coedges of one edge form one `radial_next` ring in the order in which the shape set lists the faces,
their wires, and the edge uses of each wire. The only coedge of an edge is self-radial. The ring
of an edge with three or more uses holds every use of that edge and states no angular order: the
format has no field that states one, and each wire serializes its ordered edge uses independently.

The serialized order of the edge uses in a face wire is not a traversal order. The composed
orientation of an edge use is the face use, wire use, and edge use orientations composed. An edge
use with a `Forward` composed orientation runs from the edge's start vertex to its end vertex; a
`Reversed` use runs from the end vertex to the start vertex. The traversal of a face wire is the
closed chain of its oriented edge uses in which each use ends at the vertex where the next use
starts. The neutral loop lists its coedges in this traversal. The traversal starts at the first
serialized edge use, or at the last one when the face use and wire use orientations compose to
`Reversed`. A serialized order that is already continuous is the traversal.
CADIR decision: a face wire whose oriented edge uses form no closed chain, or more than one, or
whose traversal search examines more than `MAX_LOOP_ORDER_STEPS` candidate edge uses, keeps its
serialized order, reversed when the face use and wire use orientations compose to `Reversed`.

## 8. Design-history transfer

Construction objects retain source order and native identity independently of their cached shape.
Planar sketch geometry is transferred in persisted entity order. The one-based position of each
`Geometry` element in `GeometryList` is its numeric persisted entity position. Non-construction
line, circular-arc, and elliptical-arc entities retain their persisted entity positions. The format
has no profile-chain or profile-seed record. Points, lines, circles, ellipses, hyperbolas, parabolas,
their bounded arc forms, and rational or
non-rational B-splines retain
canonical millimetre/radian values and parameter bounds. Both start/end-angle and legacy
first/last-parameter bound names identify the same conic interval. A persisted placement supplies
the sketch origin, normal, and in-plane axis by applying
its normalized quaternion to the canonical sketch basis. Attachment support and mapping mode remain
linked source state when their complete support-frame composition is not resolved.
When a persisted `Placement` or `AttachmentOffset` carrier is present, its runtime type is
`App::PropertyPlacement` and it has exactly one `PropertyPlacement` value. That value has finite
`Px`, `Py`, and `Pz` plus either finite `Q0` through `Q3` or finite `A`, `Ox`, `Oy`, and `Oz`
components. When `A` is present, its finite axis-angle components are authoritative; a zero-length
axis uses the positive Z fallback and a nonzero axis is normalized. When `A` is absent, finite
quaternion components are authoritative, their Euclidean norm must be finite and positive, and the
components are normalized. A zero quaternion or non-finite quaternion norm is not a sketch frame.
CADIR decision: this placement admission rule is shared by product, attachment, joint, and sketch
carriers. A sketch whose `Placement`, or `AttachmentOffset` where it stores no `Placement`, is
malformed keeps its geometry in its own frame; its plane frame is unresolved, and so is the profile
normal that the frame supplies. The product layer gives up the malformed `Placement`, and the
attachment record gives up the malformed `AttachmentOffset`. A sketch that stores neither carrier
lies in the identity frame.
Sketch geometry dispatch uses exact runtime names. `Part::GeomLine` and `Part::GeomLineSegment`
select lines; `Part::GeomCircle` selects circles; `Part::GeomArcOfCircle` selects bounded arcs;
`Part::GeomEllipse` and `Part::GeomArcOfEllipse` select ellipses; `Part::GeomHyperbola` and
`Part::GeomArcOfHyperbola` select hyperbolas; `Part::GeomParabola` and
`Part::GeomArcOfParabola` select parabolas; `Part::GeomPoint` selects points; and
`Part::GeomBSplineCurve` selects NURBS. A `Geometry` record with an unknown runtime name or with
zero or multiple eligible carrier children remains a native sketch entity. The registered runtime
names require these carrier tags: `GeomLine`, `LineSegment`, `Circle`, `ArcOfCircle`, `Ellipse`,
`ArcOfEllipse`, `Hyperbola`, `ArcOfHyperbola`, `Parabola`, `ArcOfParabola`, `GeomPoint`, and
`BSplineCurve`, respectively. The producer-defined `Part::GeomPoint` carrier is `GeomPoint` with
`X`, `Y`, and `Z` attributes. A registered runtime name paired with another carrier tag is
malformed. Metadata children `Construction`, `GeoExtensions`, and `UID` do not count as geometry
carriers.
An `ExternalGeo` `GeometryList` begins with exactly two reserved direct `Geometry` records. The
first has persisted geometry id `-1` and is the horizontal sketch axis; the second has id `-2` and
is the vertical sketch axis. Both reserved records have an empty external reference. Every later
record is a cached external carrier. Its external key is the `Ref` attribute of its direct
`Sketcher::ExternalGeometryExtension`; the legacy `Geometry` attributes `ref` and `flags` carry
the same reference and flag bits when the extension is not present, and a current record mirrors
them in lowercase `ref` and `flags`. If both spellings are present, they are equal. The key for a
local `ExternalGeometry` link is its persisted object name, a dot, and its subelement name, such
as `Source.Edge1`. Each `LinkSubList` child has one `obj` and one `sub` string; selecting several
subelements of one object requires repeated children with that object and one selector each.
A selector can be empty to denote the object. The restored `shadowed` selector, when present,
replaces `sub`; `shadow` alone does not replace the live selector. A cache reference can use the
mapped name carried by `shadowed` or `shadow`. In a dotted selector, a mapped segment starts with
`;`; a final dotted legacy element name after that segment is excluded from the mapped cache key.
The mapped key is the current cache identity; the old spelling is a historical alias. Distinct
current keys can share an old spelling. Current identity takes precedence over historical aliases.
A cache record's `RefIndex` on the geometry extension, mirrored by `refIndex` on `Geometry`, is a
zero-based position in the ordered `ExternalGeometry` link list. It restores reference identity
when export or import changes object names. A nonnegative index takes precedence over the text
key. Absence or `-1` denotes no ordinal reference. Both index spellings, when present, are equal.
Reserved axis records have no nonnegative reference index. One link may own zero, one, or multiple
cached carriers. Carrier order remains `ExternalGeo` order; each associated carrier belongs to
that link's single selector. CADIR decision: where the flags set a bit other than bits 0, 1, and 3, the
source setting `external_geometry_flags` of the entity keeps the stored number. The `Missing` flag
marks a carrier whose referenced source is
unavailable. A cached carrier can outlive its live link; its solved geometry remains distinct
from reference resolution. An empty key with no nonnegative reference index is detached and has
no link. A short prefix, wrong reserved id, duplicate current link match, or any `GeometryList`
count/direct-child mismatch is malformed. Constraints address entity, endpoint, and center loci
independently of cached coordinates.

A `LinkSubList` child with no matching `ExternalGeo` entry still carries an external geometry
link. When the linked object is in the same coordinate container and stores a decoded `Shape`, the
decoder projects the selected `VertexN` or analytic `EdgeN` (straight line, circle, or circular arc
whose plane is parallel to the sketch plane) orthogonally onto the sketch plane as the entity's
solved planar curve. A line perpendicular to the sketch plane projects to a point. A subelement
whose shape is absent, in another coordinate container, or not of these analytic kinds leaves the
solved curve absent.

A `Construction` child with a `value` other than `0` marks construction geometry. FreeCAD 0.21 writes no
`Construction` child. There the `geometryModeFlags` of the `Sketcher::SketchGeometryExtension` states it:
the attribute is a bit set written most significant bit first, and the second bit from the end is set for
construction geometry. A stored `Construction` child takes precedence over the flags.

Sketch persistence has separate ordered `GeometryList` and `ConstraintList` values. The geometry
list carries source entity order and the constraint list carries append order and geometry-position
operands. The format has no profile chain, profile seed entity, endpoint-junction tolerance, or
junction tie-break field. `ArcFitTolerance` is a separate precision property
for fitting arcs of projected external geometry; it is not an endpoint-junction tolerance.
Coincident endpoint constraints state relations between geometry loci. They do not serialize wire
membership, edge-use direction, or a starting entity. Equal endpoint coordinates do not carry a
constraint. The cached sketch `Shape` has its own edge and wire topology; those wire uses are
separate from the geometry and constraint lists. A profile operand selects a sketch or shape
subelement and does not add a profile-chain record to `GeometryList`.

Sketch constraints retain their append-only native family code and ordered geometry-position
operands. Each `Constrain` has a required integer `Type` attribute. Code `0` is an explicit
disabled family; absence or a non-integer value is malformed and does not select code `0`.
Coincident, horizontal, vertical, parallel, tangent, perpendicular, equal, block,
distance, horizontal/vertical distance, angle, radius, and diameter relations transfer to neutral
constraints when every operand resolves. Point-on-object, symmetry, internal alignment, optical
refraction, B-spline weight, geometry group, and text relations retain their typed operands and
family-specific data. Dimensional relations create canonical parameters linked to the source
constraint property and retain whether the value is driving. A dimension parameter uses its
one-based constraint index as its neutral name. Its persisted label remains source metadata and is
an expression alias only when that label is unique in the sketch. A one-entity angle measures that
entity from the horizontal sketch axis. In a two-operand angle, negative geometry indices identify
the horizontal or vertical sketch axis independently of their position field. A one-locus
horizontal or vertical distance measures the
locus from the sketch root point. The persisted endpoint-one selector of an isolated point resolves
to the point entity, not to a nonexistent curve endpoint. Negative indices resolve through the
ordered external-reference entities. Invalid indices, unresolved operands, and future family codes
remain explicit native relations rather than being guessed.
A perpendicular constraint whose two operands each name an end of a curve makes the two ends one point
and the curves perpendicular there. In `corpus/freecad_fcstd/fixtures/cam/cam-1.1.4.FCStd`, sketch
`Sketch003`, constraint index 16 relates the start of an arc to the end of a line; no other constraint
joins these ends, the stored ends coincide, and the line passes through the arc center. CADIR decision:
for two lines, or a line and a circular arc, this constraint is a `Perpendicular` relation of the curves
and a `Coincident` relation of the ends, whose id is the id of the first with `:ends`. The stored `Value`
angle is the source option `value` of the first. At other points or on other curves the constraint stays
native. Loss `design.sketch-relation-native` names the fact that a native constraint lacks.
CADIR decision: a constraint is a typed relation only where its operands have the shapes that the
relation needs. An equality of other than two lines or two circles or arcs, a radius or a diameter of
other than a circle or an arc, an angle between curves that are not lines, an orientation of other than
one line or two points, and a tangency of a point or at the center of a curve stay native with their
operands and their parameter. A tangency at the center position of a parabola is one at its vertex. It is
typed where the other operand is a whole curve, and stays native where that is a point too, because a vertex does
not bound its curve.
CADIR decision: a missing or malformed `Type` is retained as a native constraint with kind
`missing_type` or `malformed_type`; a numeric code outside the known family range is retained as
`unknown_future_constraint`. None of these cases is projected as `Disabled`.
`ElementIds` and `ElementPositions`, when present, are complete comma- or whitespace-separated
integer lists with equal lengths. Legacy `First`/`Second`/`Third` fields require their matching
`*Pos` field, and each supplied value must be an integer. Malformed or incomplete operand fields
are invalid rather than partially decoded.

A sketch constraint expression target is the `Expression` attribute `path` in the sketch's
`ExpressionEngine`. `Constraints[i]` selects the zero-based constraint index `i`, written in
decimal without leading zeros except for `0`. `.Constraints.name` selects the constraint whose
nonempty `Name` equals `name`.
The name form has exactly one leading dot; the index form has none. Path matching is exact and
case-sensitive. An absent or empty `Name` supplies no name path. A repeated name selects the
first constraint in list order that stores it. An expression can refer to a named constraint with
`object.Constraints.name`, where `object` is the sketch object's persisted name.

CADIR decision: an index binding and a name binding of one constraint with the same expression text are
one binding. Where the texts differ, they emit `sketch.constraint-binding-conflict`, and neither binding
enters the neutral parameter. Exact expression records remain native.

An expression binding is retained independently from its target property's cached scalar. The
neutral parameter carries the exact decoded expression, evaluated canonical value, scalar-property
identity, expression-engine identity, and dependencies on other decoded parameters when qualified or
same-owner identifiers resolve unambiguously. Unresolved symbols remain expression text and do not
create fabricated parameter identities. A path of a bound expression that names no object and
property also emits `parameter.dependency-dropped`. The loss names each reference that has no
parameter and why: a property that no parameter holds, another document or a sub-object, an indexed
value, no single property of the document, no cell, or the interior cells of a range.

A formula is a neutral expression where each of its constructs has the neutral form of [CADIR
§5.13](../cadir-v11.md) for the quantities of its operands: `+`, `-`, `*`, `/`, `^`, signs,
parentheses, comparisons, `? :`, constants, unit words, `<<…>>` strings without an escape, `href`,
and the functions `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `sinh`, `cosh`, `tanh`,
`exp`, `log`, `log10`, `sqrt`, `cbrt`, `pow`, `abs`, `round`, `trunc`, `ceil`, `floor`, `hypot`,
`cath`, `min`, `max`, `sum`, `average`, `and`, `or`, and `not`. A Boolean operand of arithmetic is 1
or 0. The formula stays the source's text with `%`, `mod`, a range, `count`, `stddev`, a text
function or a text sum, a vector, a comparison of two different quantities, or a neutral text of
more than 65536 bytes. An `atan` of a quotient of two lengths can bind the
`.AttachmentOffset.Rotation.Angle` of a sketch, and the stored angle is the arctangent in radians.

An `App::PropertyBool` target of a design object takes a number as the Boolean rule below states: a
`LeftHanded` bound to a cell stores `false` for the cell value `0` and `true` for `1`.

CADIR decision: the decoder evaluates each neutral expression that an `ExpressionEngine` binds, with
the stored values of the parameters that it reads and the formulas of the cells that it reads. The
result agrees with the stored value within the document's linear tolerance for a length, within its
angular tolerance for an angle, within 1e-9 of the larger magnitude for another number (1e-9
absolute where both magnitudes are at most 1), and exactly for a Boolean and a text.
`AttachmentOffset.Rotation.Angle` agrees modulo whole turns. Where the values disagree, or where the
expression has no value, the parameter keeps its stored value, states the source's text as its
expression, and emits `parameter.expression-disagrees`. An expression that reads a parameter without
a value is not tested, and neither is a yaw, pitch, or roll of an `AttachmentOffset`, because the
file stores the rotation as an axis and an angle.

A parameter holds a binding when the binding's path names a scalar property of a design feature, a
`Placement.Base` or `AttachmentOffset` component, an `App::PropertyBool` of a design object, a
dimensional sketch constraint, or a length or angle property of a joint. The `AttachmentOffset`
components of any attached design object, such as
a datum plane or a sketch, have parameters: `Base.x`, `.y`, and `.z`, and `Rotation.Yaw`, `.Pitch`,
`.Roll`, and `.Angle`. The offset step of a component names its parameter. An `.Angle` has a step
only where no expression binds another rotation component and the property stores an axis and an
angle. About X, Y, or Z the step is one rotation, with the negated
parameter where the stored axis is the opposite direction. CADIR decision: about another axis the
steps are a fixed rotation of Z onto the axis, the rotation about Z that names the parameter, and
the inverse of the fixed rotation ([CADIR §5.9](../cadir-v11.md)). In `turned_offsets.FCStd`
FreeCAD 1.1.4 stores a bound angle of 30°, -30°, or 200° as it is, with the axis (`Ox`, `Oy`, `Oz`)
that the offset had before, also where that axis is not of length 1. A
component with no binding has no parameter, and its step holds the stored number. CADIR decision:
each other binding, such as the placement of an `App::Part` or a component of a vector property,
stays in the native record, and its object emits `parameter.binding-unheld` with each such path and
expression. Joint entries and a sketch's `AttachmentOffset` entries have their own loss codes. A CAM
object that the process records read does not emit this loss: a process field or a process parameter
holds each of its bindings, or `process.operand-not-transferred` names the binding. A job or step
that they do not read emits it.

CADIR decision: an operation reads the parameter of an `App::PropertyBool` where its field takes a
binding. A `Flip` step takes `Reversed` of a helix, a draft, a linear or polar pattern, and a hole,
and `MapReversed` of an attachment, and it is present also where the property stores false. A hole
drills against the profile's normal unless `Reversed` is true, so its step takes the complement. The
sense of an extrusion along its profile normal takes `Reversed` or its complement, and `suppressed`
takes `Suppressed`. Where the parameter has no place in the operation, such as `Midplane` of a Pad,
the feature keeps the stored value and emits `feature.operand-not-transferred` with the property,
its expression, and the parameter.

A formula can name, or an expression can bind, a stored value that has no parameter of its own.
CADIR decision: an `App::PropertyBool` of an object that the design reads as a feature (a Body
member or a clone included), a dynamic scalar property (`App::PropertyLength`,
`App::PropertyDistance`, `App::PropertyAngle`, `App::PropertyArea`, `App::PropertyVolume`,
`App::PropertyFloat`, `App::PropertyFloatConstraint`, `App::PropertyPrecision`,
`App::PropertyInteger`, `App::PropertyIntegerConstraint`, `App::PropertyPercent`, or
`App::PropertyString`) of such an object, a bound `App::PropertyString` of such an object, an
`x`, `y`, or `z` component of its `App::PropertyVectorDistance`, `App::PropertyPosition`, or
`App::PropertyVector`, a `Base` component of its `Placement` or `AttachmentOffset`, and a
`Rotation` component of its `AttachmentOffset` then becomes a parameter. A `Label` or `Label2`
(`App::PropertyString`) of an object reached through a local single-object link property
(`App::PropertyLink`, `App::PropertyLinkChild`, `App::PropertyLinkGlobal`,
`App::PropertyLinkHidden`, or `App::PropertyXLink` without subelements) referenced by a formula
projects as a scope-level `Text` parameter (`owner` unset, named `<Object>.Label` or
`<Object>.Label2`) when the target is not a design feature. A legacy `Draft` `_Array`
(`Part::FeaturePython`, `Proxy` `module="Draft"`, `class="_Array"`) that stores a `Shape` side
entry and a single local `Base` link to a design feature projects as a design `Pattern` feature
with `WholeShape` seed (`join` from `Fuse`): `ArrayType` 0 (`ortho`) projects one or two active
(`Number* > 1`) runs along normalized `IntervalX`, `IntervalY`, or `IntervalZ` with `Pitch`
spacing and `NumberX`/`NumberY`/`NumberZ` count parameters; `ArrayType` 1 (`polar`) projects a
`Circular` layout about `Center` and normalized `Axis` with `Fit` spacing for a full `360°` turn
or `Span` spacing for a positive partial angle, and `NumberPolar` count parameter. Bound dynamic
scalar properties of a legacy `Draft` `_Array` without a stored `Shape` project as scope-level
parameters (`owner` unset, named `<Object>.<Property>`).
Its expression is the binding, or the stored value where nothing binds it. A dynamic Boolean
property is a user parameter rather than an unread operation flag. An enumeration property's
`.String` attribute has kind `Text` in formula kind inference.

An `App::VarSet` object holds user parameters as dynamic properties (`group` attribute present).
Each dynamic scalar property of an `App::VarSet` (`App::PropertyLength`, `App::PropertyDistance`,
`App::PropertyAngle`, `App::PropertyArea`, `App::PropertyVolume`, `App::PropertyFloat`,
`App::PropertyFloatConstraint`, `App::PropertyPrecision`, `App::PropertyInteger`,
`App::PropertyIntegerConstraint`, `App::PropertyPercent`, `App::PropertyBool`, or
`App::PropertyString`) projects as a scope-level design parameter (`owner` unset, named
`<Object>.<Property>`) in its stored unit, holding its `ExpressionEngine` binding when bound or
its stored value otherwise. Formulas in feature properties, spreadsheet cells, and `App::VarSet`
expressions resolve `VarSet.<Property>` and `<<Label>>.<Property>` to that parameter.

A binding whose expression text is empty or blank
emits `parameter.expression-empty`; the v11 parameter states the target property's stored value as
its expression.

A CAM property bag is an `App::FeaturePython` object whose `Proxy`, an
`App::PropertyPythonObject`, names class `PropertyBag` of module `Path.Base.PropertyBag`. A
property bag in a Body membership list has a feature. Each property of that bag that stores a
`group` attribute (a dynamic property), has type `App::PropertyLength`, `App::PropertyDistance`, or
`App::PropertyAngle`, and stores a finite value is a parameter of the bag's feature with that value:
a length in millimetres, or an angle stored in degrees. A property whose name already gives the
feature a parameter keeps that parameter. An expression path `<<label>>.property` names the object
whose label is `label` when exactly one object has that label. A path `name.property` names the
object named `name`, or else the object whose label is `name` when exactly one object has that label.
Where that object has no property `property` and the owning object has a property `name`, the path is
one of that property: `Length.Value` in a formula of a box is the box's own length although an object
`Length` exists. A member or alias name after `.` may spell an alphabetic unit symbol or constant
word (such as `H`, `m`, `e`, or `pi`).

CADIR decision: a native CAM property bag states `geometry: None` when its full property list
has no shape, geometry, object-link, unknown-type, or unreadable property. A shape-list property
also prevents this statement, and so does a geometry property whose archive member does not open. A
native object with a `Part::PropertyPartShape` property whose payload is missing, does not open, or
is unread states `geometry: Unread`. A decoded shape leaves the field absent.
Object labels and the object type alone establish neither value.

`Placement.Base.x`, `.y`, and `.z` identify the translation components of a
`PropertyPlacement`; each component is a length in millimetres. An expression target
`.Placement.Base.<axis>` binds the matching component of the owning object. A reference
`object.Placement.Base.<axis>` identifies the component of the object that `object` names, by name
or by label. A path whose component is a link property goes on at the linked object: where `Next` of
`Vars` links to `Pad`, `Vars.Next.Length` is `Pad.Length`. A path that ends in `.Value` is the number
of a quantity in the unit in which FreeCAD stores it: `mm`, `kg`, `deg`, `s`, and their powers.

A property takes a number without a unit in the stored unit of its quantity. An integer property
takes the result rounded to an integer, and a Boolean property is true where that integer is not 0.
CADIR decision: the neutral expression states each of these conversions (`$0 * 1[mm]`, `$0 / 1[mm]`,
`round($0 / 3[mm])`, `round($0) != 0`). A formula whose neutral form does not agree with the kind of
its parameter or of one of its operands stays the source's text, and so does a formula of an integer
property whose stored value no double holds. CADIR decision: the reader parses a formula of at most
1024 tokens and 64 nesting levels. A longer or deeper formula of a property stays the source's text
without references, and its parameter emits `parameter.dependency-dropped`.

Spreadsheet sheets are equation-tree nodes. Every persisted used cell becomes an ordered design
parameter whose identity includes its sheet and address. Address and alias remain separate;
content, display unit, alignment, style, colors, and spans are retained independently. Cell content
that starts with `=` is a formula, and content that starts with `'` is the text after the mark.
Other content is a value where, after its surrounding white space, it is a number, a number with a
single unit word or symbol, or a division of a numeric value by a numeric value or a unit word or
symbol. A numeric operand can carry a compound unit. Parentheses can enclose the divisor.
The constants `pi` and `e` can be divisors. A number is unsigned and takes a `.` or `,` decimal mark
and an exponent. Content that is one signed number in the C library's form is also a value.
Other content is text, including `3 bolts`, `2*3`, `-5 mm`, and `2 mm^2`.
A text cell's value is its text. A value cell's value
is a length in millimetres, an angle in radians, or a dimensionless real; a value of another
quantity has no legacy value. A formula states its own value where it is a number with an optional
sign and an optional unit of length or angle. Other formula content remains an expression without a
value.
Content without a leading `=` references nothing.
Same-sheet aliases and qualified `Sheet.alias` references connect spreadsheet and feature
parameters without evaluating arbitrary formulas in the decoder. Cell counts are bounded and must
match their declared framing. Parameter ordinals use stable dependency order and persisted cell
order as the tie-break rule. A neutral sheet record binds those cell identities to the owning
feature and retains ordered non-default column widths, row heights, and inclusive merged ranges.
The sheet object is a `Spreadsheet` design feature that names this record. The feature owns each
cell parameter. A cell alias names its parameter; a cell without an alias has an unnamed parameter.
A text cell is a `Text` parameter whose value and neutral expression are its text. A value cell's
kind is its quantity and its value is in canonical units. Its expression is the neutral literal
where each unit word has a symbol (`12[mm]`, `1 / 2`, `1[m] / 1[s]`), and the source's text where
a word has none (`3 dm`). A value whose unit has a dimension other than length, mass, angle, and
time (`5 mA`) has the `Native` kind named by its unit as written, its number as written as its
value, and the source's text as its expression. A formula is a neutral expression where it
translates. An expression names a cell by its alias or its address, unqualified within its sheet
and as `Sheet.name` elsewhere. A stored alias can contain non-ASCII letters. A range argument of an
aggregate names its endpoints by address or alias. Its expression binds those endpoints that have
cell parameters. The range syntax stays in the source expression. An unavailable endpoint alias or
an interior cell without a token emits `parameter.dependency-dropped`.
A reference to an object property that is no parameter stays the
source's text in the expression, and the parameter emits `parameter.dependency-dropped`. A formula
that `FreeCAD`'s expression grammar does not read is a text cell whose value is its content. A
value cell whose number is not finite has no value and emits `parameter.value-non-finite`. A
formula cell stores no value. Its value kind is the kind of its result under `FreeCAD`'s unit
rules, with the cells it references read first in dependency order:

- A `<<…>>` string, `str()`, `address()`, the sum of two strings, a string `%` a value, and the
  product of a string and a Python `int` or `bool`, which repeats the string, are text.
- A dimensionless number that `FreeCAD` hands to an operator is a Python `int` where its value is
  whole and a `float` otherwise: a number with no unit, a unitless value cell, a dimensionless
  `sum`, `min`, `max`, `average`, `stddev`, `count`, `and`, or `or`, and a formula cell whose result
  is a dimensionless number. A Boolean, an `App::PropertyInteger`, `IntegerConstraint`, or
  `Percent` property, a sum, a difference, a product, or a remainder of `int` values, `x ^ n` of
  `int` values with a constant `n` of zero or more, and `href` of an `int` are `int` values. An
  `App::PropertyFloat`, `FloatConstraint`, or `Precision` property, a placement's axis component,
  yaw, pitch, or roll, `pi`, `e`, a quotient, and a sum, a difference, or a product with a `float`
  are `float` values. Every other function returns a quantity object. Where the product of a
  string and a dimensionless number has a number of unstated value, such as a formula cell whose
  result is not a constant or an aggregate of numbers that are not all `int` values or constants,
  the number is an `int`, the result is text, and the parameter emits
  `parameter.integer-assumed`. A parameter whose expression references that parameter takes its
  text and emits no `parameter.integer-assumed` of its own. A `sum`, `min`, `max`, or `average` of
  constants is its value.
- `True`, `False`, `true`, `false`, a comparison, and a reference to an `App::PropertyBool` property
  or to a Boolean cell are Boolean. A numeric or Boolean constant followed by a unit has that
  unit's quantity. `==` and `!=` compare any two values that `FreeCAD` evaluates and
  admits as operands. Refused operands are `None` (a link that stores no target), a tuple (an
  `App::PropertyLinkSub` value, a link that stores a sub-name, a color, `tuple()`), a set (an
  `App::PropertyIntegerSet` value), an `App::PropertyPythonObject` value, a conditional with a
  refused branch, and an operand that raises. An operand raises where it is an operator with a
  refused operand, or where it is `cos`, `sin`, `tan`, `acos`, `asin`, `atan`, `exp`, `log`,
  `log10`, `sinh`, `tanh`, `cosh`, `round`, `trunc`, `ceil`, `floor`, `abs`, `sqrt`, `cbrt`,
  `atan2`, `mod`, `pow`, `hypot`, `cath`, or `not` with an argument that is text or refused or whose
  unit the function does not take. `<`, `<=`, `>`, and `>=` compare
  two strings, two values of one quantity, a Boolean and a number, and a quantity and a
  dimensionless `int` or `float`. In arithmetic and in a function argument, a Boolean is a
  dimensionless number.
- A reference to a cell, by alias, address, or `.address`, takes that cell's kind. A reference to a
  typed property of an object, or a placement or vector component, takes the property's quantity;
  a string, enumeration, or file property is text. `Label` and `Label2` of the object that a link
  property names are text, where the link stores no sub-name.
  A path through scalar local links to a stored property takes that property's kind.
- Addition and subtraction of equal quantities keep the quantity; a
  product and a quotient add and subtract the exponents of the units; the remainder of a quantity
  keeps its quantity, and the remainder of a plain number by a quantity raises;
  `x ^ n` and `pow(x, n)` multiply each exponent by the constant `n` where each product is an
  integer.
- `mod(a, b)` divides the unit of `a` by the unit of `b`, as a quotient does, and its number is the
  remainder of the two numbers in internal units, with the sign of `a`.
- `abs`, `round`, `trunc`, `ceil`, `floor`, `hypot`, `cath`, `href`, `sum`, `min`, `max`,
  `average`, and `stddev` keep the quantity of their values, and an aggregate passes over an
  argument that is no number (text, `None`, a tuple, a set) and stops at a text, Boolean, or `None`
  cell of a range and at an argument that raises; `sqrt` and `cbrt` divide its
  exponents; `cos`, `sin`, `tan`, `exp`, `log`, `log10`, `sinh`, `cosh`, `tanh`, `not`, `and`, `or`,
  `count`, and `vdot` give a real; `acos`, `asin`, `atan`, `atan2`, and `vangle` give an angle; and
  `vlinedist` and `vplanedist` give a length.

Where the file does not determine the result's kind, as for a reference to another document, to a
property with no stated quantity, or to a cell of a reference cycle, the product of a string and
a `float` or a quantity, `Label` of a link that stores a sub-name, an ordering of a string and a
number, of two different quantities, or of a quantity and a function result, and a comparison with
a refused operand, the cell parameter has no `kind` and no `value`, it emits `parameter.kind-unread`,
and its expression and an expression that references it are source text. A display unit whose
quantity is the cell's and whose words each have a symbol is the parameter's `unit`. Another display unit of a quantity cell is the native option
`fcstd:displayUnit` (Text, Rule N case (a)). Alignment, style, foreground and background colors, and the display unit of a
text cell are source settings of the cell parameter (Rule N case (b)): `fcstd:alignment`,
`fcstd:style`, `fcstd:foregroundColor`, `fcstd:backgroundColor`, and `fcstd:displayUnit`, each as
Text.
Only positive row and column spans define a neutral merged range. Nonpositive span attributes remain
native cell metadata and do not create a neutral range.
Dimension counts must match their records; names, addresses, ownership, merged anchors, duplicate
cells, and overlapping merged ranges are validated.
`Spreadsheet::Sheet` owns one `cells` property of runtime type `Spreadsheet::PropertySheet`, one
`columnWidths` property of runtime type `Spreadsheet::PropertyColumnWidths`, and one `rowHeights`
property of runtime type `Spreadsheet::PropertyRowHeights`. The cells property has exactly one
`Cells` value root, and the column and row properties have exactly one `ColumnInfo` or `RowInfo`
value root. Each value root is an immediate child of its property element; a nested value root is
not a carrier. Each root's `Count` equals its direct records. Duplicate matching properties or
value roots are malformed. A vendor-qualified runtime type or another property name does not
select a spreadsheet carrier.

### Attachment roles

An attached sketch or datum has one construction input for each fact that its map mode gives. The
resolved frame is the stored `Placement`. The attached frame is `Placement × AttachmentOffset⁻¹`,
with its normal negated where `MapReversed` is true; `MapReversed` and `AttachmentOffset` are later
steps of the construction. For the modes below the decoder states a role only where the attached
frame agrees with the stored geometry of the references, within the document tolerances. Edge, face,
and vertex are placed by the `Placement` of the object that stores the shape.

| Mode | References | Roles, of the whole plane unless another subject is named |
|---|---|---|
| `TwoPointLine` (index 29) | one whole origin axis, one whole datum line, or one straight edge; alternatively two vertices in stored order | of a whole datum line, or of the Z axis of another attached frame: `Coincident` with the line, or one `Coincident` input for each vertex |
| `NormalToEdge` | one edge on a line, a circle, an ellipse, a parabola, a hyperbola, or a B-spline | `AtParameter` the edge, with ratio `MapPathParameter`; `Perpendicular` to the edge |
| `TangentPlane` | a cylindrical face, then a vertex on the face | `Tangent` to the face; `Coincident` with the vertex |
| `InertialCS` (index 45) | one whole object whose stored shape holds only straight edges and no faces | of the frame's `Origin`: `Centroid` of the reference |

FreeCAD's public user documentation for Part EditAttachment defines `TwoPointLine` as a line
through two vertices or along one straight edge. A stored link to a whole origin axis has an empty
subelement.

For `TwoPointLine`, the attached frame's Z axis must lie on the reference line within the document's
linear and angular tolerances. For two vertices, the vertices must define a line within the linear
tolerance, and the inputs keep their stored order. A whole datum line supplies the Z axis of its
stored `Placement`. A whole origin axis supplies its principal axis in its owner's frame. The
comparison places each reference and the attached frame through its owning Body's `Placement`.
The line is normal to the XY plane of an attached sketch or primitive, so the role names its Z axis
and not the whole. A datum plane has no such subject and states no role in this mode.
An unreadable owner placement, a curved edge, another reference count or kind, a missing reference,
or a frame that does not agree gives one input with no role and the loss described below. Other
attachment modes of datum lines and points keep their existing role limits.

A datum whose sole input would be `Coincident` on a principal axis, plane, or origin point, with no
post-step, keeps that input without a role. The loss names the zero-offset principal restatement.
The subject of the input makes no difference, so the rule applies to the Z axis of a
`PartDesign::CoordinateSystem` in `TwoPointLine` as it does to a datum line there, to a datum plane in
`FlatFace`, and to a datum in `Translate`. It prevents the datum from restating
the principal entity while a sketch still picks that principal entity. A sketch or a primitive can
state the role; a datum with attachment post-steps can also state it.

`F16h`, saved by FreeCAD 0.21.2, 1.0.2, and 1.1.4, shows `NormalToEdge`. `Edge5` of its `Pad` is the
line from (10, 15, 0) to (10, 15, 10), `MapPathParameter` is 0.5, and the plane has origin
(10, 15, 5) and normal (0, 0, −1). `normal_planes.FCStd`, saved by FreeCAD 1.1.4, has planes at 0.3
and 0.6 on an arc of a circle, of an ellipse, of a parabola, and of a hyperbola, and on a B-spline,
and at 0.3 on two edges of a box, one of which is reversed. Each plane is at the point of the curve
at the parameter `first + MapPathParameter × (last − first)`, where `first` and `last` are the
parameter range of the edge. `MapPathParameter` is thus a fraction of the parameter range, always
from the start of the curve and whatever the orientation of the edge. The value is a `Ratio` on a
line or a circle, where the parameter is proportional to the arc length, and a `ParameterRatio` on
the other curves. The normal of the attached frame is against the direction of the curve there, so
the `Perpendicular` input is reversed; the decoder reads this sense from each stored frame.

`F16f`, saved by the same versions, shows `TangentPlane`. `Face1` of its `Pad` is a cylinder of radius
10 about Z, the vertex is at (0, −10, 0), and the plane has that origin and normal (0, −1, 0). The
normal is along the outward normal of the face, so the `Tangent` input is not reversed. The object
that owns the vertex comes after the plane in the `Group` of the Body. The input picks the vertex by
its name within that object, as each element of a reference.

For `InertialCS`, the decoder reads a single whole reference whose stored shape contains only
straight edges (no faces, and at least one edge of finite positive length). It computes the exact
length-weighted centroid and the analytical inertia tensor of those segments in the reference's
placed frame, and states `Origin` `Centroid` only when the attached frame's origin agrees with the
centroid within the linear tolerance and its normal is a principal axis of inertia (residual within
the angular tolerance times the trace of the inertia tensor). Shapes with faces, curved edges,
ambiguous occurrences, or disagreeing frames keep the single unread input with the loss below.

Where the frame does not agree, or a reference is of another kind, the support is one input with no
role. The loss `feature.operand-not-transferred`, or `design.sketch-support-unread` for a sketch,
gives the reason. A decode without stored states reads no shape of an earlier feature and has the same
result. Open item EX-4065B lists what no stored file shows.

For `ObjectXY`, `ObjectXZ`, and `ObjectYZ`, an identity-placed origin entity (such as an origin
axis) or an identity-placed Body member shares its container's origin frame. On a coordinate-system
datum (`PartDesign::CoordinateSystem`), `ObjectXY` against such a reference states a `Whole`
`Coincident` input on that container's principal `Frame` (guarded against duplicate zero-offset
principal restatements in one container); `ObjectXZ` and `ObjectYZ` on a sketch or with attachment
post-steps state the container's principal `XzPlane` and `YzPlane`. A non-sketch, non-datum
feature in the same scope whose single local `Profile` link names a sketch with an equal stored
`Placement` matrix (within `1e-9` componentwise) shares that sketch's frame; `ObjectXY`,
`ObjectXZ`, and `ObjectYZ` against that feature state a `Whole` `Coincident` input on that
sketch's `Frame`, `XyPlane`, `XzPlane`, or `YzPlane`.

### Sheet-metal walls

A `PartDesign::FeaturePython` or `Part::FeaturePython` object whose `App::PropertyPythonObject`
`Proxy` has `module` `SheetMetalCmd` and `class` `SMBendWall` is a wall that the SheetMetal add-on
bends up from edges of a plate. It is a `SheetMetal` operation of kind `Flange`. `baseObject`
(`App::PropertyLinkSub`) links the plate and names one or more of its `Edge` subelements; they are
the flange's `edges`, in stored order. The thickness of the plate is not a property of the wall: it
is the depth of the plate at the edge.

An enumeration of a wall stores its labels beside its index, and the decoder reads the label.
`length`, `angle`, `radius`, `gap1`, `gap2`, `reliefw`, `reliefd`, `kfactor`, `minGap`, and
`maxExtendDist` are parameters of the feature.
In this table `r` is `radius`, `t` the thickness, and `s` the distance from the edge back to the
line on which the bend starts.

| Property | Meaning | Neutral field |
|---|---|---|
| `length` | length of the wall from the line that `LengthSpec` names | `height` |
| `LengthSpec` = `Outer Sharp` | the intersection of the outer faces of plate and wall | `height_datum` `OuterSharp` |
| `LengthSpec` = `Inner Sharp` | the intersection of their inner faces | `height_datum` `InnerSharp` |
| `angle` | the angle the wall turns through from the plane of the plate | `angle` |
| `radius` | inside bend radius | `bend.radius`, side `Inside` |
| `BendType` = `Material Outside` | `s = 0` | `position` `AtEdge` |
| `BendType` = `Material Inside` | `s = r + t`, at each angle | `position` `MaterialInside` at 90 degrees, `TangentToSide` above, `OuterRadiusInside` below |
| `gap1`, `gap2` | setbacks of the wall from the two ends of the edge | `width` `FromEnds`; `Full` where both are zero |
| `reliefType` | `Rectangle` or `Round` | `bend.relief.shape`, native `fcstd:Rectangle` or `fcstd:Round` |
| `reliefw` | width of the relief along the edge, outside the wall | `bend.relief.width` |
| `reliefd` | depth of the relief from the start line of the bend | `bend.relief.depth` |

The stored walls are `PartDesign::FeaturePython` objects with angles of 60 and 90 degrees; at other
angles the table is tested on each wall (open item SM-01).

The wall turns towards the side of the plate that the edge lies on. A relief is cut only at an end
with a gap.

`kfactor` is the bend allowance of the feature, a K-factor: the neutral line of the bend is
`kfactor t` from its inside face, and a bend of angle `a` has the flat length `a (r + kfactor t)`. The
recipes `1.1.4-S02a` and `1.1.4-S11a` store the same wall folded and unfolded, with `r = 1`, `t = 2`,
`kfactor = 0.44`, and a turn of 90 degrees. The folded wall is 17 mm long beyond the bend. The
unfolded sheet ends at `y = 76.953097`, which is the start of the bend at 57, plus
`π/2 (1 + 0.44 × 2) = 2.953097`, plus 17. A `kfactor` below 0 or above 1 puts the neutral line outside
the sheet. No stored wall has one, and it stays the native option `fcstd:kfactor` with
`feature.operand-not-transferred` (open item SM-06).

Where two edges of a wall meet, `AutoMiter` ends the walls at the common corner so that neither
extends past the other. Each wall ends in one plane square to its edge, parallel to the inner face of
the other wall and `minGap` short of the plane of that face. In `1.1.4-S03a` the inner faces are at
`x = 98` and `y = 58`, and the walls end at `x = 97.5` and `y = 57.5` with `minGap` 0.5; in
`1.1.4-S03e` they end at `x = 97.2` and `y = 57.2` with `minGap` 0.8. The decoder compares these planes
at each common corner within `1e-6` mm. Where they agree, the flange has the corner form `Open` with
`minGap` as its gap. Elsewhere `AutoMiter` and `minGap` are native options and the miter charges
`feature.operand-not-transferred`. In both cases `maxExtendDist` is the native option
`fcstd:maxExtendDist`, and its effect charges the same loss (open item SM-06).

The decoder states the flange only where the stored shape agrees with this table (Rule H1). In the
section across the edge, `m` points out of the side face of the plate and `n` out of the face the
wall turns towards, both from the edge. With turn angle `a`, the bend starts at `(-s, 0)` and
`(-s, -t)`, its axis is `(-s, r)`, and it ends at the axis plus `r (sin a, -cos a)` and
`(r + t) (sin a, -cos a)`. The outer sharp is `(-s + (r + t) tan(a/2), -t)` and the inner sharp
`(-s + r tan(a/2), 0)`; the wall ends at `length` from its datum along `(cos a, sin a)`. Each of these
six corners, at each end of the wall, is a vertex of the wall's `Shape` within `1e-6` mm. A cut
relief has four vertices at `m = -(s + reliefd)`: at the end of the wall and `reliefw` beyond it, on
each face of the plate. Each other vertex of the shape is a vertex of the plate or lies on the sides
of a relief. At a mitred corner the six corners are compared as lines along the edge. The two faces
at the edge are planar and perpendicular, and exactly one assignment of them to `m` and `n` agrees.
`gap1` is at the start or at the end of the edge as the shape has it; both assignments agreeing is no
agreement.

A wall that this rule does not cover stays a native operation with blocking loss
`feature.sheet-metal-wall-not-transferred`, which names the object and the reason:
`invert`, `Perforate`, `UseReliefFactor`, or `SupplAngleRef` is set; `Sketch`, `AngleFaceReference`,
or `OffsetFaceReference` links an object; `extend1`, `extend2`, `miterangle1`, or `miterangle2` is not
zero; `LengthSpec` is `Leg` or `Tangential`; `BendType` is `Offset` or `Thickness Outside`; a round relief is cut; edges meet with a gap or without `AutoMiter`; the
shape of the wall or of the plate is not decoded, which includes a decode without stored states; or
the shape does not agree.

`Sketch` links a sketch that shapes the wall. In the stored example its normal is along the edge, so it
is a section across the edge, and the neutral `outline`, which lies in the plane of the wall, does not
state it. The stored shape does not follow the section either (open item SM-02): a second line that points
away from the plate gives a second leg that lies over the plate, so the section is not the profile of a
contour flange. `bendAList` holds one bend angle in degrees for each line, there 90 and −90, and
`LengthList` one length for each line, there the length of the line less `r + t`. The loss names the
section where each edge of the wall is normal to the sketch plane, and only the sketch elsewhere.

#### Walls stored in their unfolded state

Where `unfold` is `true`, the `Shape` of the wall is flat. The properties still give the folded wall,
and the features after it in the Body take the flat shape. The decoder states two members in the place
of the object: the `Flange`, which keeps the identity of the object's feature, and after it an
`Unfold` with `bends` `All`. No object stores the unfold. The decoder derives it from `unfold` and
the flat shape, marks it `derived`, gives it the native option `fcstd:unfold`, and charges
`feature.sheet-metal-unfold-derived` with the two lengths below. The evaluation of the stored shape is
that of the state after the unfold. A selection or a sketch that links the object names the unfold.
`fixed` is the face of the plate that the wall turns towards, in the state after the plate.

The decoder states both members only where the stored shape agrees within `1e-6` mm. The bend is
`a (r + kfactor t)` long, so `kfactor` is measured from the inside face, and the wall beyond it is as
long as that of the folded wall. The section has vertices at `m = -s`, at `-s + a (r + kfactor t)`,
and at that value plus the length of the wall beyond the bend, each at `n = 0` and `n = -t`, at both
ends of the edge. The other vertices are those of the plate with `m < -s`. With `a` 90 degrees, `r` 1,
`t` 2, `kfactor` 0.44, `Material Inside`, and `length` 20 from the outer sharp on a plate 60 mm wide,
the bend starts at 57 mm and is 2.9530971 mm long, the wall beyond it is 17 mm long, and the flat sheet
ends at 76.9530971 mm.

Such a wall stays native, with the loss of the other walls and its own reason, where its edges are more
than one, it has a gap, `kfactor` is not a number, no Body holds it, the plate has a curved face that is
not the wall of a hole through the sheet, or the flat shape does not agree (open item SM-07). It also
stays native where `baseObject` does not link the last member before it that can change the Body: the
unfold states the flat shape of that state.

### Sheet metal base walls and folds

A `PartDesign::FeaturePython` or `Part::FeaturePython` object whose `App::PropertyPythonObject`
`Proxy` names module `SheetMetalBaseCmd` and class `SMBaseBend` is a base wall. `BendSketch` links the
profile sketch as a whole. `Thickness`, `Radius`, and `Length` are positive lengths. `Length` is the
extent along the sketch normal, against it where `Reverse` is `true`, and the total extent about the
sketch plane where `MidPlane` is `true`. The operation is a sheet metal contour flange with no attached
edge. The stored base walls have `Reverse` and `MidPlane` `false` and `BendSide` `Outside`; the decoder
states another value only where the stored body has that extent and side (Rule H1, open item SM-03).

A `Proxy` that names module `SheetMetalFoldCmd` and class `SMFoldWall` is a fold. `BendLine` links a sketch
with one line, `angle` is the deflection in degrees, more than 0 and at most 180, `radius` is the inner
bend radius, `kfactor` is a number without a unit, and `unfold` shows the sheet flat. The operation is a sheet
metal bend. `kfactor` is its bend allowance, a K-factor. The bend takes the length
`angle × (radius + kfactor × thickness)` of the flat sheet.

`Thickness`, `angle`, `radius`, and `kfactor` are parameters of the feature, as are `Length` and `Radius`.

The properties do not state these facts, and the decoder reads them from the body that the object
stores, within 1e-5 mm for a position and 1e-6 for the sine of an angle:

- **Side of a base wall.** Let `n` be the sketch normal and `d` the direction of the first profile
  curve, which is a line. Flat faces at 0 and `Thickness` along `n × d` give the left side, at 0 and
  −`Thickness` the right side, and at ±`Thickness`/2 a symmetric thickness.
- **Radius of a base wall.** A cylinder of `Radius` along `n` whose axis is `Radius` from the nearer of
  those two faces states the inner radius, and `Radius` from the farther one the outer radius. A
  profile of one line has no bend: the radius side is absent, and the decoder charges
  `feature.operand-not-transferred`.
- **Fixed side of a fold.** A flat face in the sketch plane lies on one side of the line. That side
  stays put. `invertbend` does not state it: files with opposite values hold the same solid.
- **Line face of a fold.** With `m` the outward normal of that flat face, a cylinder of `radius` along the
  line has its axis at `radius` along `m` where the line lies on the inner face, and at `radius` plus the
  thickness against `m` where it lies on the outer face. The sheet has a flat face that is the line's
  face turned by `angle` about that axis.
- **Position of a fold.** The axis lies 0, half, or all of the flat length of the bend from the line,
  toward the fixed side. The bend zone is then on the moving side, centered, or on the fixed side.

The object keeps its native operation, and the decoder charges the blocking loss
`feature.sheet-metal-not-transferred` with the cause, where the stored body does not show one of these facts or contradicts a property. The
same applies to a base wall that has a `BaseFeature`, whose profile is not one open chain of lines and
arcs, or whose first curve is no line; to a fold that is unfolded, is no Body member, or whose sketch does not
hold exactly one line; to an object with a `Placement` other than the identity; and to a decode that does
not read the stored body.

#### Folds that fold a wall back

A fold whose line is on the bend of an unfolded wall before it in the Body is a `Refold` with `bends`
`All`, and not a `Bend`: it makes no new bend. The decoder states it only where all of these agree:

- The line runs along the bend on a face of the flat sheet, at the start, the middle, or the end of the
  bend zone.
- `angle`, `radius`, and `kfactor` are those of the wall, and one wall is unfolded.
- `baseObject` links the wall or a member between the wall and the fold, and no member after that one
  and before the fold can change the Body. A sketch, a datum, a binder, and a flat pattern cannot.
- The stored shape has cylinders of radius `r` and `r + t` on the axis of the wall's bend.
- The vertices of the stored shape are, within `1e-6` mm, those of the flat sheet folded back. A
  point at `m` from the start of the bend and `n` from the inner face stays in place for `m <= 0`. In the
  zone of length `z` it turns by `a m / z` about the axis at distance `r - n`. Beyond the zone it
  turns by `a` and moves `m - z` along the wall. Where a straight edge of the flat sheet crosses a limit of
  the zone, the folded shape has a vertex. The comparison takes the same rule for a circular arc, of
  which no stored file has one. A fold of a sheet whose other curves have their ends on both
  sides of a limit stays native.

With the bend above, a rectangular pocket from 7 mm before the start of the zone to 9 mm after it
gives a refolded shape with 32 vertices, the 16 of the flat sheet and 16 at the limits of the zone. The
pocket ends 9.0469029 mm above the outer face of the plate, which is `r + t + 9 - z`.

`kfactor` of a refold is its bend allowance. `BendLine`, `angle`, and `radius` are the native options
`fcstd:BendLine`, `fcstd:angle`, and `fcstd:radius`, and each charges
`feature.operand-not-transferred`. A fold whose line is on the bend of an unfolded wall and that fails
another of these tests stays native, with the failed test as the cause.

### Sheet-metal corner reliefs

An object of the same two runtime types whose `Proxy` has `module` `SheetMetalCornerReliefCmd` and
`class` `SMCornerRelief` cuts the sheet where two bends meet. It is a `SheetMetal` operation of kind
`CornerRelief` with one corner. `baseObject` links the sheet and names two `Edge` subelements, the
lines where one planar face meets the two bends; each is one of the corner's selections.

The centre of the relief is the corner point: in the flat state, where the centre lines of the two
bend zones cross. A zone is `z = a (r + kfactor t)` long, with `kfactor` of the relief object. The
property `ReliefSketch` selects the outline, and `Size` is the distance from its centre to its
farthest point:

| `ReliefSketch` | Outline | Neutral field |
|---|---|---|
| `Circle` | a circle of radius `Size` | `Round`, `diameter` `2 Size` |
| `Square` | a square with half diagonal `Size`, sides parallel to the bend lines | `Square`, `width` `sqrt(2) Size` |

`Size` is a parameter of the feature. The neutral measure is a multiple of it, so it is a literal and
the native option `fcstd:Size` names the parameter. `kfactor` is the bend allowance of the feature, a
K-factor. An expression that drives `Size` charges `feature.operand-not-transferred`.

The decoder states the relief only where the stored shape agrees (Rule H1). Each named edge joins a
plane and a cylinder tangent to it, and a second cylinder on the axis gives the thickness. The two
lines have a common end `P`, and each bend leaves the plane opposite to the other line, which holds
at a convex corner of 90 degrees. The stored reliefs are at two bends of 90 degrees; at other bend
angles the comparison with the shape tests this rule. With `h = sqrt(Size^2 - (z/2)^2)` for a circle and
`h = Size / sqrt(2)` for a square, the outline crosses each line at `h - z/2` from `P`. The shape
has a vertex there, on both faces of the sheet and at the start and the end of the bend. A square has
one more vertex on each face, at `h - z/2` from `P` along both lines. `P` and the point through the
sheet from it are no vertices of the shape. Each distance is compared within `1e-6` mm.

Each other corner relief stays native with blocking loss
`feature.sheet-metal-corner-relief-not-transferred`, which names the object and the reason:
`ReliefSketch` has another label; `XOffset` or `YOffset` is not zero; the edges are not at such a
corner of the stored sheet; the outline does not reach the face between the bends; or the shape does
not agree.

### Sheet-metal flat patterns

An object of the same two runtime types whose `Proxy` has `module` `SheetMetalUnfoldCmd` and `class`
`SMUnfold` is the flat pattern of a sheet. It is a `SheetMetal` operation of kind `FlatPattern`.
`baseObject` links the folded feature and names one `Face`, which stays in place and is `fixed`.
`KFactor` is the bend allowance of the feature, a K-factor. The sketches of the flat pattern, where
`GenerateSketch` is set, charge `feature.operand-not-transferred`.

A Body lists the flat pattern in its `Group` after the feature that it unfolds, and its `Tip` stays
that feature. The flat pattern is therefore a result beside the folded history. The decoder puts it
in a root `Timeline` of its own, not in the container of the Body, and `fixed` is anchored after the
folded feature. Its stored shape is the evaluation of its state and is no part of the current model.

The decoder states the flat pattern only where the stored shape agrees (Rule H1), within `1e-6` mm.
The fixed face is planar, and each of its vertices that is on no curved face is a vertex of the flat
shape; the vertices on a bend line go when the flat state joins the planes. Each vertex of the flat
shape lies in the plane of the fixed face or at one depth from it. The decoder follows each chain of
bends from the fixed face. At each bend, that depth is the thickness, and each vertex of the wall
beyond the bend that is on no curved face is in the flat shape: a vertex at height `d` above the end
of the bend is at `a (r + KFactor t) + d` from the start line of the bend in the flat state, with its
position along the line kept. A wall between two bends can have no such vertex; the walls beyond it
are compared. `sheet-chains.FCStd` has two strips with two such bends in a row. With `KFactor` 0.44,
`r` 1 and `t` 2, straight lengths of 50, 10 and 20 mm give a flat length of 85.9061942 mm.

Each other flat pattern stays a native member of its Body with blocking loss
`feature.sheet-metal-flat-pattern-not-transferred`, which names the object and the reason:
`GenerateBendCuts` is set; `MaterialSheet` is not `_manual`; `KFactorStandard` is not `ansi`; no Body
holds it, it is the `Tip`, or it unfolds no feature of its Body; another feature of its Body names it
in `BaseFeature` or `baseObject`, so it is a step of the folded history; a surface other than a plane
or a cylinder joins the fixed face; a bend of a chain is not read; or the shape does not agree.

## 9. Product structure

The native `product_nodes` arena retains groups, parts, link groups, and placed link objects exactly
as application records. Product dispatch uses the exact runtime registry: `Assembly::AssemblyObject`,
`Assembly::AssemblyLink`, and `App::Part` are parts, `App::DocumentObjectGroup` is a group,
`App::LinkGroup` is a link group, and `App::Link` and `App::LinkElement` are occurrences. A `Draft`
array and a mirrored product are arrays (kind `array`) where the file proves their copies. Other
runtime types remain native and do not enter the product arena. CADIR components separate reusable definitions from occurrences.
Ordered container membership resolves to component or occurrence ids, and each link-array element
becomes its own occurrence with a stable array index, scale, local transform, and transform
resolved through its containing components exactly once. An assembly's members include its
`Assembly::JointGroup` and its joint objects; those constrain the components and are neither
components nor occurrences. A component gets its own occurrence when it is a product container, a
container member, or an object a joint names directly. A link prototype whose geometry is in its
own frame (definition bodies, instance bodies, or a mesh of its own) and that stores a placement,
and that is not itself a link, also gets an occurrence at its own placement, unless
it is in the `ElementList` of the object that a link's `LinkCopyOnChangeGroup` names; such a
prototype is a definition placed only by its links. Each `PartDesign::Body` has an embedded
product definition and an occurrence at its own placement. These model records are present
at geometry depth and design depth. Local links to the Body use that definition. An object that a `PartDesign::Body` holds has
no occurrence of its own: a container, joint, or link that lists or names it does not place it, and
an `App::LinkGroup` that lists it shows it at the link group's placement. An
`App::LinkGroup` applies its placement to each object of its `ElementList`. The bodies of a
definition come only from the `Shape` property of its object. Other shape payloads, such as
`AddSubShape` and `InternalShape`, are not definition bodies. The name of a design feature is
the `Label` of its object, the name the user sees, and a feature whose object stores no `Label`
states no name; the object's `name` attribute is its identity. A datum (`PartDesign::Plane`,
`Line`, `Point`, or `CoordinateSystem`) is a feature: a container that lists it holds it as a
member, and its `Shape` is its display shape, kept in its side entry. When `Shape` holds a
non-null shape whose root location is a rigid transform, that transform is the restored
`Placement` of the object
and replaces the persisted `Placement` value. Otherwise the persisted `Placement` value applies. The
bodies of a definition that an occurrence uses are in the frame of their object, and the occurrence
carries its placement. A root location that is not rigid, or that differs between the bodies, is not
the placement: each body keeps the part of its root location that the placement does not hold. The
bodies of a definition that no occurrence uses keep their root location.
Local prototypes resolve to component ids; cross-document links keep the document token and target
object without attempting to open the document. Missing local targets, invalid array counts,
non-finite transforms, and container cycles are validation errors; external targets remain
intentionally unresolved. The native graph retains every direct container membership. FreeCAD holds
an object in one coordinate-system group: an `App::Part`, `Assembly::AssemblyObject`,
`Assembly::AssemblyLink`, or `PartDesign::Body`. A member that a later group in document order also
lists stays in the first, and the later group's list property is given up as `record.unreadable`;
the later group places none of the objects the first holds. A `PartDesign::Body` lists as its
features only the objects it holds. A `Tip` that names an object outside the Body leaves its
rollback unspecified and states the current state after the Body container. An `App::LinkGroup`
lists objects that a coordinate-system group also holds. Each
object it lists has its own occurrence under the link group, beside its occurrence in the group
that holds it. The occurrence under the first container that lists an object keeps the object's
occurrence identity; the identity of each further occurrence adds that container's object key. The
object that a link's `LinkCopyOnChangeGroup` names is a hidden `App::LinkGroup` that holds the
link's copies and places none of them; it places a member only where no other container lists it.
The primitive frames of the design layer and the product occurrences read this one parent
relation.
Product record identities are unique by object identity; duplicate records are invalid.

Product metadata uses exact `App::PropertyString` properties. Each selected property has exactly one
direct `String` value with a required `value` attribute and no nested element. `Label` may carry the
additional `restore` attribute; it does not replace the `value` attribute. `App::Part`,
`Assembly::AssemblyObject`, and `Assembly::AssemblyLink` carry the built-in `Id` string for the item's
part number. The assembly runtimes inherit this property with the same empty-string default. Their
own `Id` value belongs to that object; a linked assembly does not replace it with the target's `Id`.
`PartNumber` is a distinct, user-defined property. Its presence or contents do not override `Id`, and
an empty or absent `Id` does not select `PartNumber`. Other product runtimes have no built-in part
number semantics for a same-named `Id` property. Product object identity, user-visible labels, and BOM
column selection are distinct from the part-number value. Both properties retain their own type and
value, including empty strings. A wrong runtime type, wrong root tag, missing or extra direct value,
nested value, or missing `value` retains the property natively. FreeCAD restores the `_Property`
elements of an owner and then its `Property` elements, each into the property of its name. Repeated
values of the same runtime type restore into that property in order. The decoder keeps the last
element of a repeated name and emits `metadata.persistence-property-repeated`.

Named product carriers use the producer runtime type and value grammar. `Group` and `ElementList`
are `App::PropertyLinkList` properties with one `LinkList` root; its `count` equals the number of
ordered `Link` children. `LinkedObject` also accepts `App::PropertyLink` with one `Link`
target. `LinkedObject` and `LinkCopyOnChangeSource` are `App::PropertyXLink`
properties with one `XLink` target. `LinkCopyOnChangeGroup` is an `App::PropertyLink` with one
`Link` target. `ShowElement`, `LinkTransform`, `LinkClaimChild`, and `LinkCopyOnChangeTouched` are
`App::PropertyBool` properties with one `Bool` value. `ElementCount` is an
`App::PropertyIntegerConstraint` with one `Integer` value. `Scale` is an `App::PropertyFloat`
with one `Float` value, and `ScaleVector` is an `App::PropertyVector` with one `PropertyVector`
value carrying `valueX`, `valueY`, and `valueZ`. Link restoration keeps a nonuniform `ScaleVector`
authoritative. A uniform `ScaleVector` takes the scalar `Scale` value on all axes; an absent `Scale`
has the built-in default one. Both original carriers remain independently persisted properties.
`VisibilityList` is an `App::PropertyBoolList` with one `BoolList` root and a `value` bit string.
Its characters are ordered most-significant bit first: for a string of length
`n`, character `n - 1 - i` is `1` when `ElementList` element `i` is visible and `0` when it is
hidden. The typed native property record retains the complete bit string. For an array, the decoder
sets `Occurrence.visible` to false for each hidden element. A missing bit leaves the field unset.
The element object's GUI visibility does not replace the array bit. `PlacementList` and
`ScaleList` are respectively `App::PropertyPlacementList` and `App::PropertyVectorList`, each
with one `PlacementList` or `VectorList` root and at most one named side entry. For an array
with hidden element objects, each list contributes a matrix only at indices it stores.
Persisted `LinkPlacement`, `Placement`, and the inherited component placement are
`App::PropertyPlacement` properties with
one `PropertyPlacement` value. A named carrier with another runtime type, root tag, value count,
or link count is malformed and cannot populate a neutral field. The built-in `LinkCopyOnChange`
carrier is an `App::PropertyEnumeration` with one selected `Integer` value; its persisted index is
retained when it has no neutral policy name. An `ElementCount` that is negative or above 1000000 is
malformed.

Each malformed named carrier is given up as a `record.unreadable` that names the property, and the
rest of the document is kept. A container whose `Group` or `ElementList` is malformed keeps its
product record, its placement, and its occurrence, and lists no member; the give-up states that the
objects it lists are placed without its placement; it names at most eight of them and counts the
rest. A malformed `Group` or `ElementList` of a link states its elements, so the link's product
record is dropped with it, together with the record of each `App::LinkElement` the link holds: each
that its `ElementList` names and each whose `_LinkOwner` is the link's persisted `id`, unless another
array link lists it. The link's design feature is a `Place` whose operation is unresolved, at the
placement the link stores. An occurrence that uses a dropped link or element as its prototype
places an unresolved definition and follows the stored `LinkTransform` policy. With the policy
enabled, the occurrence has no transform.
The link and its elements have no occurrence, and a container that lists the link does not place
it. A link with a malformed `LinkedObject` keeps its product record with no prototype: each of its
occurrences places an unresolved definition, and with `LinkTransform` true it has no transform. A
malformed `LinkCopyOnChangeSource` or `LinkCopyOnChangeGroup` is given up with the link's
copy-on-change state; the link keeps its product record. A malformed placement,
`Scale`, `ScaleVector`, `PlacementList`, or `ScaleList` leaves each occurrence of the object, and
each link occurrence that composes after its placement, with no transform; its give-up names those
occurrences. A chain of links that follow their linked objects and return to a link they hold gives
up each link of the cycle as `record.unreadable`, whatever the placements on the chain hold; each
link occurrence that composes after the cycle has no transform. Any other malformed carrier is
absent from the product record. A malformed `ShowElement` reads as true where the link lists
element objects, which FreeCAD keeps only while it shows them, and as false otherwise. A link
copy-on-change payload with no readable `LinkCopyOnChange` policy is given up with it. An object
whose `Placement` is malformed and whose shape root location is rigid takes that location as its
placement. The attachment record of an object omits a malformed `Placement`, and omits a malformed
`AttachmentOffset`, which is given up as `record.unreadable`.

The exact source attribute distinguishes an external file path from a document identity. Neutral
references keep that path or identity separately from the target object and mark resolution as
`unresolved`; decoding never guesses that an external file was loaded. A structurally present but
empty reference is a distinct `missing_reference` state.

Components retain their own local and hierarchy-resolved placements as well as explicit parentage.
Neutral validation recomposes every component and occurrence world matrix from its direct parent
and local matrix and rejects any mismatch, including finite but stale or double-applied transforms.
An occurrence has at most one `LinkedObject` target. Its scalar target is not selected from a link
list by source order. An object that stores `LinkPlacement` is placed at it, whatever
`LinkTransform` holds; `Placement` is its alias. `LinkTransform` states only whether the linked
object's own placement composes after the link's. FreeCAD holds one value in both carriers, so
where one is malformed the other supplies the placement. Where both carry different values, the
`Placement` value is stale, and the reading emits `assembly.placement-alias-noncanonical`. Each named
`LinkedObject`, `LinkPlacement`, `Placement`, and `LinkTransform` carrier occurs at most once in a
product record. Each placement carrier has at most one `App::PropertyPlacement` property with at
most one `PropertyPlacement` value. A value carries finite
`Px`, `Py`, and `Pz`. When `A` is present, finite axis-angle components `Ox`, `Oy`, `Oz`, and
`A` are authoritative; the quaternion attributes are ignored. When `A` is absent, finite
quaternion components `Q0` through `Q3` are required and authoritative; axis-angle attributes
are ignored. FreeCAD writes both representations, so `A` is the representation discriminator.
A finite zero-length axis is valid. FreeCAD substitutes the positive Z axis for that axis; a zero
angle is the identity and a nonzero angle rotates about Z. A nonzero finite axis is normalized.
Missing or non-finite components in the selected representation, duplicate values, invalid
rotation norms, and zero quaternions are malformed.
A nested scalar link selects the first linked object with its own shape or container content;
its content chain also supplies each enabled placement and each scale, in link order. With
`LinkTransform` false, a link leaves out the placement of its immediate linked object only. The
scale of that object, the placement and scale of each array element, and the placements further
along the chain still apply. A link in the
chain that has its own shape supplies the root location of that shape as its placement, and the
chain ends there. CADIR decision: the content of an array link is a definition with one occurrence
per element. A link to that array places the definition once, with the array's scale, and with the
array's placement when the link follows it. In `corpus/freecad_fcstd/fixtures/link_arrays.FCStd`,
`ArrayLists` has placement (10, 0, 0) and scale 2, its third element has placement (7, 6, 0) and
scale 3, and the prototype has placement (5, 0, 0). FreeCAD 1.1.4 places that element at (54, 12, 0)
in the array, at (54, 32, 0) in `FollowsLists`, and at (44, 32, 0) in `OverridesLists`, whose
`LinkTransform` is false. `ArrayObjects` states the same elements as objects. CADIR decision: a link
to numbered subelements uses a definition that holds the selected shape only. The numbering is
recorded in [AP-5233A](freecad_fcstd-open-items.md#ap-5233a-numbered-link-subelements).
For nested links, `prototype_transform` records the linked placement chain selected by
`LinkTransform`; the evaluated occurrence is container × local × prototype, each exactly once.
The chain resolves each local product target through its unique product record. A local target with
no product record contributes its persisted `LinkPlacement` matrix or its restored `Placement`
matrix directly.
Prototype cycles are invalid in both the native and neutral product graphs. The native validator
omits the followed prototype edges of a cycle the decoder gives up, then checks the remaining
graph for cycles.

CADIR decision: a scalar link whose `LinkTransform` is true and whose linked object has no own
occurrence in the document's scope emits `feature.link-placement-unresolved`; its v11 `Place`
states no placement. The occurrence's transform holds the link's placement and scale composed
after the linked object's placement where the document holds that object, and the link's
placement and scale alone where the object is in a document that was not read. A scalar link whose
`LinkTransform` is false emits the same loss, and its `Place` states no placement, when the scale or
the content placement of the link it targets is part of the occurrence's transform.

Component identity keeps the stable source object name separately from its user-visible label,
description, part number, and additional named BOM fields. Generated BOM spreadsheets remain
spreadsheet objects; they are not treated as the authoritative identity of their source component.

Link semantics remain distinct from placement. Prototype subelement paths, tree-child claiming,
base and per-element scale, and explicit element objects are retained on neutral occurrences.
`LinkCopyOnChange` is valid for neutral transfer only when its exact runtime
type is `App::PropertyEnumeration`; a same-named property of another runtime type remains native
and does not alter occurrence semantics. Copy-on-change is typed as disabled, enabled, owned,
tracking, or an explicit future native policy, with its source, ownership group, and touched state
resolved independently.
`ShowElement` selects expanded element objects or a collapsed array. Its default is true. With
`ShowElement=true`, restoration sets the count to the length of `ElementList`, including zero. This
rule applies to absent, zero, and positive persisted `ElementCount` values. The ordered element
objects supply their own placements and scale vectors; parent `PlacementList` and `ScaleList`
carriers are inactive. With `ShowElement=false`, `ElementCount` supplies the count and defaults to
zero when absent. `ElementList`, `PlacementList`, `ScaleList`, and `VisibilityList` do not establish
this count. Zero denotes a scalar link, not an array of one element. Scalar links do not apply
per-element placement or scale carriers.

The count and array-valued carriers persist independently. Their lengths need not agree. For a
collapsed array, element `i` uses `PlacementList[i]` and `ScaleList[i]` when each is present. An absent
placement is the identity relative to the scalar link placement; an absent scale is `(1, 1, 1)`.
Entries beyond the active count do not create occurrences. Inactive carriers remain document data.
Visibility bits do not determine array cardinality. A missing visibility bit means visible; a scalar
link does not apply the per-element visibility list. During restoration, a listed `App::LinkElement`
with an absent or zero `_LinkOwner` acquires the containing link's persistent object ID. A nonzero
different `_LinkOwner` leaves that owner in place and skips synchronization of the element's
`LinkedObject` and `LinkTransform` properties. Membership in an `App::Link.ElementList` identifies a
`LinkElement` as a member of that link, independently of `_LinkOwner`. An unlisted `LinkElement`
is an independent object, including when `_LinkOwner` identifies an existing object. Each `App::Link`
uses its own ordered `ElementList` when expanding an array. If several lists contain one `LinkElement`, its
singular group accessor returns the first containing link in incoming-link order. An `ElementList`
entry with another runtime type remains an independent object; an ordinary `App::Link` entry remains
an occurrence. For an active array, the transform order is
scalar placement, scalar scale, element placement, element scale, and the linked prototype placement
when `LinkTransform` enables it. A scalar link applies scalar placement and scalar scale before the
linked prototype placement. Nonuniform scale does not commute with rotation or translation.

A `Draft` array is a `Part::FeaturePython` whose `App::PropertyPythonObject` `Proxy` names class
`Array` of module `draftobjects.array`, class `PointArray` of module `draftobjects.pointarray`, or
class `PathArray` of module `draftobjects.patharray`.
`Base` is an `App::PropertyLink` to the copied object (or `App::PropertyLinkGlobal` on a
`PathArray`), and `Count` is an `App::PropertyInteger`,
the number of copies. The array states its copies in one of two carriers:

- An array that links its base stores no `Shape`. `PlacementList[i]` is the full placement of copy
  `i` in the frame of the array. It replaces the placement of the base: the first entry of a new
  array is equal to that placement. `ScaleList`, `VisibilityList`, and `LinkTransform` have their
  link-array meaning.
- An array that copies the shape of its base stores it in `Shape`. Its `PlacementList` is empty,
  or holds the full placement of each copy of the `Shape`, in the same order, as in
  `corpus/freecad_fcstd/fixtures/polar_arrays.FCStd`. A list that places other copies than the
  `Shape` leaves the copies unstated. The `Shape`
  is a forward compound whose children are uses of one shape with the same root orientation as
  the base shape (forward when the base stores no shape). The location of each child
  is a factor chain that starts with the placement of the base and the inverse of that placement,
  and the remaining factors move the copy. The chain proves that the shape is in the frame of the
  base, and the composed location is the full placement of the copy. For a base at the identity, a
  child location needs no such pair. The root location of the compound is the placement of the
  array.

The product definition of an array has kind `link_group` and no bodies. It places each copy as an
occurrence of the definition of the base, and an occurrence at the placement of the array places
the definition. An array of an array places the definition of the inner array. The stored `Shape`
repeats the copies and is not transferred. The GUI visibility of the array applies to the
occurrence of the array and not to the copies. The design states a `ComponentPattern` where
the numbers of the array give its copies, as below, else a `PlaceSet` of the copies, or a `Place`
for one copy.

`ArrayType` is an `App::PropertyEnumeration`: 0 is an ortho array and 1 a polar array. Copy `i` is a
motion composed before the placement of copy 0:

- An ortho array has the counts `NumberX`, `NumberY`, and `NumberZ` and the vectors `IntervalX`,
  `IntervalY`, and `IntervalZ`. The copy at step (x, y, z) is moved by
  x · `IntervalX` + y · `IntervalY` + z · `IntervalZ`. Z varies fastest in the order of the copies,
  then Y, then X. Stored lists of arrays with two directions above one copy settle this order for
  each pair of directions.
- A polar array has the count `NumberPolar`, `Angle` in degrees, `Axis`, and `Center`. The copy at
  step i is turned about the line through `Center` along `Axis` by i · `Angle` / d, positive by the
  right-hand rule. For an `Angle` of 360 the divisor d is `NumberPolar`, so the steps are equal. For
  any other `Angle`, -360 included, d is `NumberPolar` − 1, so the last copy stands `Angle` from the
  first. The arrays of `corpus/freecad_fcstd/fixtures/polar_arrays.FCStd` show both divisors and the
  sense: four copies at 360 stand at 0, 90, 180, and 270 degrees, three at 360 at 0, 120, and 240,
  four at -360 at 0, -120, -240, and -360, and four at 180 at 0, 60, 120, and 180.

An array is a `ComponentPattern` only where these motions give the stored placement of each copy, in
order: the positions stand within 1e-7 mm of each other, and the image of each axis within 1e-9.
Copy 0 is the seed. It is an occurrence of the
definition of the array that no feature creates, as `Base` stays an object of its own. The other
copies are the instances, and the feature names the definition of the array as its `component`, so
that the layout is in the frame of the copies. Each ortho direction with more than one copy, or with
a count that an expression binds, is a run in the order X, Y, Z. Two runs are a linear layout, and a
third is a second linear stage. A polar layout is a circular layout with a `Span`. A `Span` of a
full turn has equal steps (CADIR §6.5), so an array with an `Angle` of -360, whose last copy stands
on its first, is not a `ComponentPattern`: its copies stay placed, and one loss names the reason.

An expression that binds a count, an angle, a component of an interval, or a component of the axis or
the center is a parameter of the feature, and the layout names it. A pitch follows the component of an
interval along one axis. A bound number that the layout does not name emits
`feature.operand-not-transferred`.

An array of two or more copies that is no such pattern emits `feature.array-layout-unstated`, which
names the reason: its `ArrayType` is absent or another type, as for a point array or a path array
outside the line-path rule below; a number does not
read; an interval, the axis, or the angle is zero; `AxisReference` names an object; `IntervalAxis` is
not zero; its copies are scaled; or its numbers do not give a stored placement.

A `PathArray` without `ArrayType` is a `PatternLayout::Path` `ComponentPattern` when
`PathObject` is a local link to a `Sketcher::SketchObject` holding one non-construction
`Part::GeomLineSegment`, `PathSubelements` is empty or names only `Edge1` of `PathObject`, `Align`
is absent or false, `Count` is at
least 2, and `StartOffset` and `EndOffset` are nonnegative lengths leaving a positive span
`length − StartOffset − EndOffset`. The sketch's `Placement` (identity when absent with no
attachment support link, `AttachmentSupport` or legacy `Support`) rotates the segment vector into the array frame. Each copy must agree with
copy 0 translated by `i · (span / (Count − 1))` along that direction within the same position and
axis tolerances. The layout names the path sketch, `Spacing::Span` with `Count` and the net span,
and `InstanceOrientation::Fixed`. Any other `PathArray` keeps its placed copies and emits
`feature.array-layout-unstated` with the reason.

When another object takes a `PathArray`'s stored `Shape` as an operand (such as a `Part::Cut`
tool), it is not stated as a `ComponentPattern`. Instead, where `Shape` holds a
readable compound of copies agreeing with the line-path rule above (with `Count` at least 1,
`ExpandArray` absent or false, `Fuse` readable, and a single local `Base` link to a design
object), it projects as a design `Pattern` feature with `WholeShape` seed (`join` from `Fuse`),
`PatternLayout::Path`, `Spacing::Span` (`Count` bound when driven by an expression; span `0`
when `Count` is `1`, and `length − StartOffset − EndOffset` when `Count` is at least `2`), and
`InstanceOrientation::Fixed`, without emitting `feature.array-copies-unstated`. When any of
those checks fails, the array continues to emit `feature.array-copies-unstated`.

An array whose copies the file does not prove emits `feature.array-copies-unstated`, which names
the reason. Its stored shape stays where it has one. The reasons are: `Fuse` or `ExpandArray` is
true; `Base` is absent, in another document, a link, a datum, or a member of a `PartDesign::Body`;
`Count` is absent or different from the number of placements; the array stores neither carrier, or a
`PlacementList` and a `Shape` that place different copies; a value does not read; the stored compound
does not have the form above; another object takes the stored shape as an operand (entries in
`Group`, `ElementList`, `LinkedObject`, and the `App::PropertyLinkList` `Objects` selection of an
`App::FeaturePython` with `Proxy` `ArchSectionPlane._SectionPlane` are excluded); the chain of
bases returns to the array; or the base is such an array and stores no shape.

A `Part::Mirroring` whose `Source` is an `App::Part`, an assembly, or an array of its own container
is a mirrored product where `MirrorPlane` selects nothing, `Placement` is the identity, and no
object takes its shape as an operand. Its definition places one occurrence of the source, whose
transform is the reflection across the plane of `Base` and `Normal` composed with the placement of
the source. The native record states the reflection as a half turn about the normal and a scale of
minus one on each axis. The stored `Shape` repeats that occurrence and is not transferred.

The native namespace extends occurrences with ordered link-array element placements and
scale vectors. Each side entry begins with a little-endian element count followed by either all
single-precision or all double-precision components; exact entry length selects the precision.
Placement records carry position plus quaternion, while scale records carry three components.
Zero quaternions, non-finite values, and malformed side-entry lengths are invalid.

The native namespace holds ordered assembly-joint records. Grounded constraints retain their
object and grounding frame. Other joints retain the persisted enumeration family, two connector
targets with each target's ordered subelement path, and both connector-local frames. Angular,
linear, limit-enable, detach, and suppression values remain independently named parameters. Nested
`Sub` elements belong to their enclosing cross-link and are not separate object references. Joint
Python proxy payloads remain inert native properties; decoding never imports their module. A joint
has exactly one kind carrier: `ObjectToGround` or `JointType`. Both carriers are invalid. The
canonical `ObjectToGround` runtime type is `App::PropertyLinkGlobal`. Legacy `App::PropertyLink`
and `App::PropertyLinkSub` carriers are accepted only with one object target and no nonempty
subelement; all other runtime types are invalid. `JointType` is exactly
`App::PropertyEnumeration`. The entry that it selects is the joint family; an index with no entry is
the numeric native family.
`Reference1` and `Reference2` use `App::PropertyXLinkSub`; the migration form
`App::PropertyXLinkSubHidden` is accepted for older Assembly-rooted records. Each connector
property has exactly one direct `XLink` target. That target may have zero, one, or multiple ordered
direct `Sub` values; a zero-sub target has neither `sub` nor `count`, one sub uses `sub`, and
multiple subs use `count` with exactly that many direct leaf `Sub` elements. An empty `name` is an
explicit null target occupying the connector slot, and a missing connector property is a null
target. Nested or extra value roots, a link-list carrier,
or multiple targets are malformed. `Angle`, `AngleMin`, and `AngleMax` are
`App::PropertyAngle` or `App::PropertyFloat` properties with one `Float` value in degrees.
`Distance`, `Distance2`, `LengthMin`, and `LengthMax` are `App::PropertyLength` or
`App::PropertyFloat` properties with one `Float` value. Their values are in millimetres, except
that an `Angle` joint's `Distance` of type `App::PropertyFloat` is the joint angle in degrees: that
is the form that precedes the `Angle` property, which `FreeCAD` migrates by the property type.
Where both limits of a pair are enabled and the minimum is greater than the maximum, `FreeCAD`
swaps the two values. The decoder states the smaller value as the minimum, over the parameter
that holds it.
`EnableAngleMin`,
`EnableAngleMax`, `EnableLengthMin`, `EnableLengthMax`, `Detach1`, `Detach2`, `Suppressed`, and
`Activated` are `App::PropertyBool` properties with one `Bool` value. `Activated` is the form that
precedes `Suppressed`, and `FreeCAD`'s migration sets `Suppressed` to its negation. Wrong runtime
types, root value tags, missing values, duplicate values, and invalid value text are malformed. A malformed property of a
joint is given up as `record.unreadable`, and the joint keeps its other properties; a joint whose
`JointType` is malformed is given up alone. `Activated` is an exception: an `Activated` property of another form stays in its native property, the joint's
suppression comes from `Suppressed`, and the joint emits `feature.joint-flag-unread`.
Each connector-frame and connector-offset carrier is an `App::PropertyPlacement` property with at
most one `PropertyPlacement` value and the same representation discriminator, null-axis fallback,
and finite position and rotation-component rules as product placements.

A paired joint is stated once, as a design `Joint`. A grounded object is the occurrence's
`grounded` flag. The solver moves a component with all that it holds. The component is the first
object on the path of a reference that is no group, no `App::LinkGroup`, and no
`Assembly::AssemblyLink` whose `Rigid` is false. Where a reference names an object inside that
component, the `flexible` flag of the component's occurrence is false. The decode does not fill an assembly-joint list.

Each paired joint is a design `Joint` feature whose identity is minted from the joint object. The
`Assembly` that lists the joint, directly or in its `JointGroup`, is the feature's component, and
connector paths start at its definition. A connector is a frame construction on the elements of
`Reference1` or `Reference2`: the reference object and each leading sub-name segment that names an
object placed in the prototype reached give the occurrence path, and the rest of the sub-name is the
element's native name. A reference with no element names the whole occurrence.
A reference names one element of a link array by its `App::LinkElement`, or by the array and a
sub-name segment that is the name or the index of the element.
`Offset1` or `Offset2` is the construction's fixed step where it is not the identity, and
`Placement1` or `Placement2` is its resolved frame. A connector whose `Detach1` or `Detach2` is true
is detached: `FreeCAD` holds its placement fixed in the referenced part and applies no offset. It
is a `Component` pick of the occurrence that the reference object and its first sub-name reach,
with `Placement1` or `Placement2` as its fixed step and its resolved frame. A detached
reference to an unread external document uses a native pick naming the document and object.
Each of its stored
sub-names is the native option `fcstd:Reference1.sub<i>` or `fcstd:Reference2.sub<i>` (Text, `i`
counting from zero in stored order), and an offset that is not the identity is the native options
`fcstd:Offset1.<c>` or `fcstd:Offset2.<c>` (Real) for `c` in `px`, `py`, `pz`, `qx`, `qy`, `qz`,
and `qw`, the stored position and quaternion (Rule N case (a)). Fixed, revolute, cylindrical, slider, and ball joints
are motions about the connector frame's z axis, with their enabled limits: angle limits on
revolute and cylindrical joints, and length limits on cylindrical and slider joints. Where both
limits of a pair are enabled and the minimum is above the maximum, `FreeCAD` exchanges the two
before it solves, and the joint states the range between them. Parallel,
perpendicular, and angle joints are relations of those kinds. An angle joint's angle is the
magnitude of `Angle`, or of a float `Distance`, reflected into a half turn: the solver holds the
cosine of the angle between the z axes. An angle joint is parallel when the remainder of its absolute angle modulo one turn is less
than `1e-7` radians. The solver holds the z axes of fixed,
revolute, cylindrical, slider, and parallel joints, of planar and concentric distance joints, and
of distance joints between parallel axes, in either sense. The pre-solve of fixed, revolute,
cylindrical, and slider joints, and the solver's iteration from the stored placements for the
others, keep the nearer sense: these joints have the alignment `nearest`. Rack-pinion, screw, gears, and belt
joints are couplings whose pitch radius,
pitch, or radii are `Distance` and `Distance2`. The solver drops a screw or rack-pinion joint where
no slider joint shares a moving part with it along a parallel z axis; the joint states its stored
coupling. A coupling turns or moves each part about or along the z axis of its own connector,
whatever the sense of the joint that holds the part, and it has no effect where one of its parts
holds the other. For a turn of the first part, gears turn the second part by
`-Distance / Distance2` of it and a belt by `Distance / Distance2`, a rack moves by `Distance` per
radian of the pinion, and a nut moves by `-Distance` per turn of the screw. A negative value
reverses the motion. `corpus/freecad_fcstd/fixtures/couplings.FCStd` stores the four couplings.
Another family is a native kind with its source
label. The joint's suppression is the feature's suppression. Each other stored joint value is a
source setting under its property name, `fcstd:<name>` (Rule N case (b)): a value the kind does not use, a limit
whose enable flag is false and that flag, an angle outside zero to a half turn whose reflection is
the joint angle, and
`Detach1` and `Detach2`. An angle is an `Angle` option in radians, a length a `Length` option in
millimetres, and a flag a `Bool` option. A native kind keeps these values as native options (Rule N case (a)).
A joint's `App::PropertyLength` or `App::PropertyAngle` property that an `ExpressionEngine` entry
of the joint names by its exact path is a parameter that the joint feature owns, with the
identity, value, and expression of a PartDesign feature's minted parameter. The joint value,
limit, source setting, or native option that states the stored value is that parameter. A value
that the joint derives from the stored one is a literal, and the stored value is the source
setting under its property name, stated as the parameter: the reflected angle of an angle joint,
a parallel joint, and a distance joint value other than `d`. Where an entry drives a joint
property that states no parameter, as a derived value, a flag, a placement, an offset, a
reference, or a float `Distance`, and where an entry drives a property that the joint does not
state, such as `Label` or `Visibility`, the joint emits `feature.joint-value-unbound`. A
`JointGroup` is an unordered `Group` of its joints; the document's `Group` holds each other joint.
A grounded object is grounded occurrence state. A joint that names no object for a connector, that
stores a blank joint type, that has an object name that is no feature id, or that grounds an
object with no occurrence in the scope emits `feature.joint-unresolved` and stays in its native
record.

A distance joint has the form that `FreeCAD`'s assembly solver gives the element types of its two
references. The element of a reference is the last `.`-separated segment of its first sub-name,
and the element type is the letters of that segment: `Face`, `Edge`, or `Vertex`. The element's
object is the reference object where the sub-name has one segment. Otherwise the leading segments
walk from the reference object through groups, parts, assemblies, and link groups to the first
shape object, a Body's sketch, datum, or coordinate-system child, or a link to a Body or a shape
object. A link resolves to its `LinkedObject`. A face's surface and an edge's curve are those of
the decoded topology of the object's `Shape` property; the elements of an object with no `Shape`
property have no surface or curve type. The solver orders the two references by element type: a
face before an edge, an edge before a vertex, a plane, cylinder, cone, torus, and sphere in that
order, and a line before a circle. Where it reverses the order, it swaps `Reference1` with
`Reference2` and `Placement1` with `Placement2`; `Offset1`, `Offset2`, `Detach1`, and `Detach2`
stay with their connector slots, and each connector is built from its slot's swapped reference and
placement. A swapped placement holds the offset of the other slot: an attached connector's resolved
frame is that placement with the other slot's offset removed and its own offset applied. The
solver writes the exchanged references and placements to the joint's own `Reference1`,
`Reference2`, `Placement1`, and `Placement2` at each solve: a document saved after a solve stores
the references in the solver's order, and the order then exchanges nothing. An exchange of all
four slot values that moves an unconnected reference to the second slot is stored, and the stored
slot values already hold it.
With `d` the stored `Distance` (zero where it is absent), and `r1` and `r2` the radii of the first
and second ordered elements (the radius of a cylinder, a sphere, or a circle, and zero for other
types), the joint is:

| Ordered element types | Joint |
| --- | --- |
| point and plane, point and a curve other than a line | Coincidence of the second connector's point with the first connector's plane, offset `d` |
| plane and sphere | The same, offset `d + r2` |
| line and plane | Coincidence of the second connector's axis with the first connector's plane, offset `d` |
| plane and cylinder | The same, offset `d + r2` |
| line and line, line and circle, circle and circle, cylinder and cylinder, cylinder and torus | With `v` equal to the magnitude of `d`, `d + r2`, `d + r1 + r2`, `d + r1 + r2`, and `d + r1`: for `v` greater than zero, distance `v` between the connectors' axes and the native option `fcstd:parallelAxes` (Bool `true`) for the parallel axes; for `v` equal to zero, a concentric joint |
| cylinder and sphere, torus and sphere, point and cylinder, point and line | Point on axis: the second element's point at distance equal to the magnitude of `d + r1 + r2`, `d + r2`, `d + r1`, and `d` from the first element's axis; the point is the joint's first connector and the axis its second |
| sphere and sphere, point and sphere | Distance `d + r1 + r2` and `d + r1` between the connectors' points |
| vertex and vertex | Coincidence of the connectors' points for `d` less than `1e-7`, and distance `d` between them for other `d` |
| each other pair | Planar motion along the first connector frame's z axis with z offset `d` |

A point connector is the origin of the connector frame, an axis connector its origin and z axis,
and a plane connector its origin, z axis as normal, and x axis.

An element is unread where its object is in another document, or where a face or edge that the
order reads has no decoded surface or curve. An assembly of linked files stores three facts about
such an element, and no shape: `recipes/1.0.2-A02a.FCStd`, `recipes/1.0.2-A02b.FCStd`,
`recipes/1.1.4-A02a.FCStd`, `recipes/1.1.4-A02b.FCStd`, `recipes/1.1.4-A03b.FCStd`,
`recipes/1.0.2-A06a.FCStd`, `recipes/1.0.2-A06b.FCStd`, and `recipes/1.1.4-A06b.FCStd` are examples.

- The sub-name gives the element type and index, such as `Pad.Face6`.
- The `shadow` attribute of the `Sub` or `XLink` gives the mapped name of the element, such as
  `Pad.;#14:1;:G0;XTR;:Hdf7:8,F.Face6`.
- `Placement1` and `Placement2` give the connector frames in the referenced occurrences, and the
  occurrence placements put both frames in the assembly.

A mapped name whose operation is `:G0;XTR` or `FAC`, followed only by object tags (`:H`, a
hexadecimal id, an optional `:` and hexadecimal length, and `,F`), names an end face of an
extrusion: the extruded face, or the face that the face maker made. Each face with such a name in
the element maps of `recipe_1.0.2_N04a.FCStd`, `recipe_1.1.4_N04a.FCStd`,
`named_constraint_1.0.2_N10a.FCStd`, `named_constraint_1.1.4_N10a.FCStd`,
`recipes/1.0.2-S02f.FCStd`, `recipes/1.1.4-S02a.FCStd`, and `design_history.FCStd` lies on a plane.
The side faces in the N04a files do not. The decoder reads such an unread face as
a plane.

A mapped name whose operation is `:G;XTR`, followed only by object tags, names a side face of an
extrusion: the face that an edge sweeps along a line. In `design_history.FCStd` these faces are
planes and a cylinder, and in the N04a files they are extruded surfaces. No edge that moves along a
line sweeps a cone, a sphere, or a torus. The decoder reads such an unread face as a plane, a
cylinder, or another surface.

The decoder gives each other unread face and edge every type in turn, with any radius greater than
`1e-7` mm for a cylinder, a sphere, or a circle, and compares the joint of each pair with the
saved frames. A joint is ruled out where the frames miss its distance by more than `1e-5` mm, or its
axis direction by more than `1e-5` as the sine of the angle. The joint is the one that is left where:

- exactly one is left, and it holds within `1e-7`;
- it adds no unread radius, because such a radius fits any larger gap, with the exception below;
- it does not need an exchange of the references that only an unread type implies.

A plane and an unread cylinder are the exception. The joint is stated where the saved axis directions
alone rule out the joint of each other pair of types, the plane is the first element, and the gap
between the plane and the axis is larger than `d` by more than `1e-5` mm. The offset `d + r2` is then
the saved gap. No stored value confirms the radius, so the joint depends on solved positions. In
`recipes/1.0.2-A06a.FCStd` and `recipes/1.1.4-A06b.FCStd` the first face is an end face, the second is
a side face, the z axes are perpendicular, `Distance` is zero, and the saved gap is 2.5 mm. In
`recipes/1.0.2-A06b.FCStd` the mapped name of the second face, `;#c:1;:H359,F`, has no operation. A
sphere also fits, and the joint is unresolved.

Two planar joints that differ only in the order of the references are one joint where both slots
have the same detach flag, and the same offset or detached connectors. The decoder reads the pair
as solved: a joint stated this way emits `feature.joint-distance-form-assumed`. In the A02a and
A02b files the pad face is an end face, the z axes are parallel, and the second origin is at the
stored distance along the first z axis. A cylinder against that plane needs a perpendicular axis,
and a sphere needs a radius of zero, so the joint is planar. Without the mapped name, two cylinders
whose radii add up to the gap between the axes also fit, and the joint is unresolved.

Otherwise the joint is a distance joint with no distance, `Distance` is the native option
`fcstd:Distance` (Length, Rule N case (a)), and the joint emits
`feature.joint-distance-unresolved`. This includes a joint whose saved frames contradict the
distance. The loss states whether no form holds, more than one form fits, or the saved
positions are not read. The joint is the same where a distance and radii have no finite sum. The solver squares a separation from an
axis and holds the length of a separation of two points. A distance less than zero between the
points of a sphere and sphere or a point and sphere has no solution: the joint is a distance joint with no distance, keeps `fcstd:Distance`, and emits
`feature.joint-distance-unsatisfiable`.

## 10. Drawing graph

The native namespace holds a `drawings` arena for every TechDraw page, template, view,
dimension, and annotation subtype. Pages retain ordered view membership and template identity.
Views and dimensions retain ordered local or external source objects with their subelement paths.
Position, scale, projection, direction, rotation, caption, format, measurement, and lock fields keep
their exact value XML by property name. Template and drawing side entries remain linked assets.
Validation rejects missing local page, template, view, source, or side-entry targets while leaving
unknown TechDraw subclasses available through their complete native object/property records.

Pad, pocket, and linear-extrusion records resolve linked neutral sketches when their profile link
targets an earlier decoded sketch. Their literal and evaluated length values remain linked to the
owning native property, and the operation records distinguish additive, subtractive, and
independent-body semantics. A profile uses one scalar `PropertyLink` or `PropertyLinkSub` carrier
from the `Profile`, `Sketch`, `Base`, or `Source` compatibility names. A link-list carrier,
multiple targets, or more than one populated compatibility name is not resolved by source order;
a linkless profile remains the native profile property. Object dependency links establish
construction dependencies. A feature's `Shape` property holds its result shape. PartDesign body
containers are structural history nodes: the current `Group` or legacy `Model` is one `App::PropertyLinkList` membership
carrier, and both aliases are malformed. Its scalar `App::PropertyLink` `Tip` has at most one
local target. A link-list runtime type or multiple targets retains the body natively.
An empty `Tip`, a `Link` with an empty `value`, is the form of a Body with no active
member: rollback is before the first member, or at the end of an empty Body, and the current
state is at the start of the Body container. A `Tip` that names an object with no feature, or an
object outside the Body, leaves rollback unspecified and states the current state after the Body
container. The decoder charges `feature.native-value-omitted` and names the Tip value. A valid tip identifies one owned
member as the active result. Body membership gives each feature its product component.
A Body listing in `Group` or `Model` takes precedence over operation use.
For an unlisted sketch, local links from Body members select candidate Bodies.
Operand carriers include `Profile`, `Sketch`, `Base`, `Source`, `Sections`, `Spine`,
`Path`, and `AuxiliarySpine`. Other property links, including `ExternalGeometry`
and `Support`, and object dependencies select candidates as a fallback, including
when an operand payload is unreadable. Exactly one candidate gives the sketch
that component. Zero or several candidates leave the component unset.
`design.component-unstated` names the sketch, candidate Bodies, and operand or
fallback links for each inferred component or component withheld between several
candidates. Listed sketches keep their membership component without this loss.
Suppressed, active,
frozen, invalid, touched, mapping, support, and visibility properties remain individually named
state rather than being collapsed into one enabled flag. Validation rejects duplicate members,
inconsistent parentage, missing members, and an active tip outside the body's ordered membership.
Every object in the Body membership list has a feature. The features are in list order, except a
sketch or a datum (`PartDesign::Plane`, `Line`, `Point`, or `CoordinateSystem`) that the list puts
after a member that depends on it. FreeCAD recomputes objects in dependency order, not in list
order: a pad that ends at a datum plane is built after that plane, also where the list puts the
plane last. Such a sketch or datum is before the first member that depends on it, together with each
later sketch and datum that it depends on. It keeps its list position where it is the `Tip`, and
where it depends on the result of the Body or on a solid member that is not built before that
place; a selection of it by an earlier member is then unread. Solid members keep their list order.
An unread class, including
`PartDesign::FeaturePython`, has a native operation whose kind is the FreeCAD runtime type.
The decoder charges `feature.native-kind-retained` with the object identity and runtime type.
The Python Proxy `class` and `module` attributes, when present, are native options
`fcstd:Proxy.class` and `fcstd:Proxy.module`. When a `Proxy` also carries a non-empty `value`
other than `bnVsbA==` (JSON `null`), the stored `value` and optional `encoded` attributes are
retained verbatim as `fcstd:Proxy.value` and `fcstd:Proxy.encoded`. An empty `App::PropertyMap`
(`count="0"` with no `Item` children) is retained as an empty list native option, and a valid
side-entry `App::PropertyVectorList` on a native operation or native-parameter sketch is retained
as a list of vector native options. The decoder does not execute the Proxy.
A base wall or a fold of the sheet metal add-on (§8, "Sheet metal base walls and folds") whose
properties are read has a sheet metal operation, or `feature.sheet-metal-not-transferred` in place of
`feature.native-kind-retained`.
The sheet-metal wall, corner relief, and flat pattern are the exceptions: §8 gives their neutral
operations. A flat pattern that the decoder states is not a member of its Body.

A Draft clone is a `Part::FeaturePython` or `Part::Part2DObjectPython` whose Proxy is class `Clone`
of module `draftobjects.clone`.
`Objects` links the objects it copies, `Scale` is a factor for each axis, and `Shape` holds the
shape of the one source with the clone's `Placement` in place of the source's. A clone whose
`Objects` list is empty and that stores a `Shape` projects as a `Stored` feature. A clone with a
`PathResource` is a resource of a CAM job (§11, CAM objects) and no design feature. Any other clone
is a stored feature with a link to its source; the transform of the link is the clone's placement
after the inverse of the source's. The decoder states the link only where `Objects` links one
design object, each factor of `Scale` is 1, `Fuse` and `ForceCompound` are false, and the stored
shape has the face count of the source and its moved vertices. Otherwise the clone is a native
operation, and `feature.clone-not-transferred` names the cause.

A Draft text outline is a `Part::Part2DObjectPython` object whose `Proxy` property is an
`App::PropertyPythonObject` with `module` `draftobjects.shapestring` and `class` `ShapeString`.
The object stores the text in `String`, `FontFile`, `Size`, and `Tracking`, and the filled faces
of the outline in `Shape`. The faces are in the XY plane of the object `Placement`, which is also
the root location of the shape. A face can have its own location under the root location; the
decoder applies it to the surface and the curves of the face.

CADIR decision: a text that a PartDesign extrusion or revolution takes whole as its `Profile`,
and that precedes that feature in the same Body, is a `Sketch` feature. So is a filled text outside
a Body that a `Part::Extrusion` takes whole as its `Base`, or a `Part::Revolution` as its `Source`,
where both are outside a Body. The sketch frame is the
`Placement` of the text. The sketch states each edge of the stored faces as a line, a circle, an arc, or a B-spline,
each face loop as an entry of `loops`, and each face as one `SketchLoopRegion` with its holes. The
regions are the profile of the feature. The names `H_Axis`, `V_Axis`, and `N_Axis` in a link to
the text select the X, Y, and Z axes of the sketch frame. The decoder does not read the font file.
The stored values of the text that the sketch does not state, such as `String`, `FontFile`, `Size`,
and `Tracking`, and the Proxy `class` and `module` are native options `fcstd:<name>` of the sketch,
as they are of a native operation; `Size` names its design parameter. A value that an option cannot
hold emits `feature.native-value-omitted` with its name. The sketch states the `Placement`, and an
attachment with a support states or reports the support and the `AttachmentOffset`. A `MapMode` with
no support is the source setting `fcstd:MapMode` of the sketch, as for any other sketch, and not
also a native option. `design.text-outline-as-curves` reports that the text is not editable as text.

The stored shape makes a sketch when these conditions are true:

- The shape contains only filled faces, and each face is planar.
- Each vertex and each pole is in the plane of its face and in the XY plane of the text, and each
  loop is closed. The tolerance is the largest of the stored tolerances that apply.
- Each edge is a bounded line, a whole circle, an arc of a circle shorter than a full turn, or a
  B-spline used from its first pole to its last, and ends on its vertices. An arc whose stored axis
  is against the Z axis of the sketch is stated counterclockwise, and its use in the loop changes
  sense.
- No edge is in two loops. In a face with more than one loop, exactly one loop can contain all
  others.
- The root location of the shape puts the vertices at the same points as the `Placement`.
- The text has at most 4096 faces and 65536 edges.

If a condition is false, the text keeps its native kind, and `design.text-outline-unstated` names
the condition. A text that such a feature takes whole as its `Profile` without preceding it in one
Body also keeps its native kind and emits `design.text-outline-unstated`. A text that no extrusion
or revolution takes as its `Profile` keeps its native kind without this loss.

CADIR decision: any other `Part::Part2DObjectPython` or `Part::FeaturePython` (a Draft wire and a
Draft B-spline are of the second class) whose Proxy module is in the package `draftobjects`, and whose stored shape has a face, is a `Sketch` feature by the same rules
(`draft_profiles.FCStd`). The curves are those of the stored shape, so they include the corners that
`FilletRadius` makes. The stored values, such as `Length` and `Radius`, are native options of the
sketch, and `design.draft-outline-as-curves` reports that the curves do not follow them. Where the
stored shape makes no such sketch, for example of a closed Draft B-spline, which is periodic, the
object keeps its native kind and `design.draft-outline-unstated` names the condition.

A `Part::Part2DObjectPython` whose Proxy module is `SprocketFeature` and class is `Sprocket`, whose
stored shape consists only of closed planar wire loops in the XY plane of its `Placement` (no faces,
free vertices, or subdivision cages, with every vertex of degree 2 and every edge meeting the curve
and placement rules above), and that precedes a `PartDesign::` extrusion or revolution in one Body
taking it as `Profile`, is likewise stated as a `Sketch` feature of its stored curves. With more
than one loop in a shape, exactly one loop must contain all others. Its stored scalar properties
and Proxy class/module are native options of the sketch, and `design.sprocket-outline-as-curves`
reports that the curves do not follow them; where any condition fails, the object keeps its native
kind and `design.sprocket-outline-unstated` names the condition.

A `Part::FeaturePython` or a `Part::Part2DObjectPython` that stores a `Shape`, and whose Proxy
module is in the package `draftobjects`, or a `Part::FeaturePython` with a stored `Shape` whose
Proxy module starts with `Arch`, is a feature outside a Body also where the decoder does not
read its class. It has a native operation with the options
`fcstd:Proxy.class` and `fcstd:Proxy.module` and its scalar properties, its shape is its result, and
the decoder charges `feature.native-kind-retained`. An operation that links the object picks that
result. An extrusion or a revolution picks that result as its profile only where the shape has no
face; the rules above state the profile of a filled outline. A Draft array (§9) and a resource of a CAM job are no such feature.

The other Draft classes with a stored shape have these properties, in the frame of `Placement`
(`draft_objects.FCStd`). Each angle is from the X axis toward the Y axis. A curve with `MakeFace`
true and a closed outline stores a face, and otherwise edges.

- `draftobjects.wire` `Wire`: straight edges through `Points` in order, and with `Closed` true one
  from the last point to the first.
- `draftobjects.rectangle` `Rectangle`: the corners (0, 0), (`Length`, 0), (`Length`, `Height`), and
  (0, `Height`).
- `draftobjects.circle` `Circle`: the circle of `Radius` about the origin. With `FirstAngle` equal to
  `LastAngle` it is whole, and otherwise the arc from `FirstAngle` to `LastAngle`.
- `draftobjects.polygon` `Polygon`: `FacesNumber` corners at equal angles about the origin, the
  first on the X axis. `DrawMode` `inscribed` puts the corners at `Radius`, and `circumscribed` the
  middles of the sides.
- `draftobjects.bspline` `BSpline`: one B-spline through `Points`, which starts at the first point
  and, with `Closed` false, ends at the last.
- `draftobjects.point` `Point`: one vertex at `Placement`, whose position is also `X`, `Y`, and `Z`.

A native member can be the Tip. Intermediate shapes follow the same state and native-payload
rules as other members; a state does not list a body absent from its geometry.
A body displays its active `Tip` result through its own `Shape`, with visibility set by the body's
own GUI view provider. Shapes of members in `Group` or legacy `Model`, including the `Tip`, and
all shape properties other than `Shape` (such as `AddSubShape`) are intermediate topology, held
outside the current geometry. The `Shape` of a member that stores `BaseFeature` holds the
body's state after that member: each such state other than the `Tip`'s is an evaluation of the
state after the member, based on the nearest earlier stored state of the body. Each
state includes the carrier records its topology references, including carriers shared with
another stored shape. The same closure applies to the current state of each
document Group member. Carrier references are closed before full-snapshot matching (§5.4). The `Tip`'s
`Shape` repeats the body's own `Shape`; where the body's own `Shape` holds no shape, the `Tip`'s
holds the body's current state. The body's copy can leave out pcurves and store a curve once for
each edge that the `Tip`'s copy shares it between, so a face or edge of the `Tip`'s shape that
full-snapshot matching leaves unpaired is the face or edge of the body's shape with the same geometry
and the same vertex positions, where each shape has only one. The `AddSubShape` of `Pad`, `Pocket`, `Revolution`, `Groove`,
`Hole`, and every `Additive` and `Subtractive` feature holds the feature's tool body, an
evaluation of its own; a document that names the tool shape by the feature's effect stores it as
`AddShape` or `SubShape`. A `PartDesign::CoordinateSystem` datum has no neutral topology (§6.2)
and stores boundless display planes; its display `Shape` stays in its native property and side
entry without decoding topology or charging boundary losses. Every other intermediate shape (a
sketch's or another datum's shape inside a Body, a binder's copy, a suppressed member's shape, a
dress-up's or a pattern's `AddSubShape`) stays in the side entry of its shape property. An appearance
binding that the GUI document states on a body, face,
edge, or vertex of a shape held as a state names that record in the state: the target carries the
state's `StateRef` and the record's id in that state, and so does a triangulation of the shape. A
binding on any other intermediate record stays in the GUI document and a triangulation of it in the
side entry, and the decoder charges `appearance.state-not-transferred` with the count. A decode below `DecodeDepth::Design` keeps the current geometry
only: it neither parses the payload of an intermediate shape that no product definition lists
nor builds topology or an appearance asset for it, and reports the appearance state of those
shapes as not transferred. A
persistent element name binds a record of the current geometry only. At
`DecodeDepth::Design`, mapped element-map names (including child-map chains)
project as native `fcstd` entries in `Design.names` for current-geometry faces,
edges, and vertices, and in each stored Body evaluation's `delta.names`. An
edge or face selection of a Body dress-up, pipe/sweep spine or auxiliary curve,
sub-element profile, geometry-limited or reference-linked extrude, revolve,
helical sweep, pattern, offset, binder, or sketch/datum/primitive attachment
resolves to the records held by the Body state entering that feature when the
selection names the immediately preceding member and that member's state is
stored (as a state evaluation or as the Body's current state), and resolves
against current geometry for `Anchor::Current` selections whose referenced
sub-elements all exist in the scope's current or unproduced bodies. Reference
links to `App::Origin` entities, `PartDesign::CoordinateSystem` axes or planes,
and sketch frame axes (`H_Axis`, `V_Axis`, `N_Axis`) project as `Principal`,
`Datum` part, and `SketchFrame` picks when dependency order permits. A
`MirrorPlane` that names a whole sketch, its `N_Axis`, or a whole
`PartDesign::CoordinateSystem` projects as the XY plane of that frame. When no
stored state holds a native edge or face pick, the selection keeps its anchor
and carries fallback `Witness` geometry from the referenced shape payload when
available. The witness is in the coordinates of that shape: the locations of the
edge or the face apply to its curve or surface. An unresolved selection keeps its
source property. A free feature
outside a body retains the GUI visibility of its own `Shape`.

An axis link to an `App::Line` resolves to the local X axis of the line's placement, which is the line's base direction (1, 0, 0). The origin lines X_Axis, Y_Axis, and Z_Axis carry the identity placement and the 120-degree rotations about (1, 1, 1) and (1, -1, 1) that carry X onto Y and Z. A `PartDesign::Line` resolves to the local Z axis of its placement. The name of the linked object is not significant: a document with several bodies numbers each origin's lines (`Z_Axis012`), and the link resolves through the placement of the object it names. A sketch link resolves `H_Axis`, `V_Axis`, and `N_Axis` to the X, Y, and Z axes of the sketch placement.

A link can also select a line by number. The files `sketch_axis_*.FCStd`, `edge_axis_*.FCStd`, and `circle_axis_*.FCStd` in `corpus/freecad_fcstd/fixtures` show these rules:

- `AxisN` of a sketch is construction line segment `N` of its `Geometry` list, counted from zero in stored order. Drawn lines and construction circles, arcs, and points are not counted. The axis starts at the stored start of the line, placed by the sketch placement, and points to its stored end. A `MirrorPlane` that selects `AxisN` is the plane through the line and the sketch normal. The files show this for a linear pattern in both directions, a polar pattern, a mirrored feature, a `MultiTransform` stage, a revolution, a groove, and a helix.
- `EdgeN` is edge `N` of the stored `Shape` of the linked object, counted from one. On a straight edge, the axis points along the direction of the stored curve, whatever the orientation of the edge. An edge of a sketch is the drawn sketch line that it lies on.
- On a circle edge, the axis of a polar pattern goes through the centre of the circle along its stored normal. The layout states it as the `AxisOf` the edge; the axis on a straight edge or a sketch line is `Coincident` with it.

The decoder reads an edge only from an object that comes before the feature in the design order and has the same container; a link to the Body itself names a later state. A circle edge of a sketch, a circle edge in another property than the `Axis` of a polar pattern, and a `MirrorPlane` that selects an edge are not read. A revolution, a groove, or a helix that stores `Base` and `Axis` keeps them as its axis, and names the selected line only where the stored axis lies on it. The `PullDirection` of a `PartDesign::Draft` reads a selected straight `EdgeN` or sketch `AxisN` by the same line rule.

A selector that names no line is not read, and the selection keeps its stored name. A linear pattern then charges `feature.operand-not-transferred` for the pattern direction; a mirrored feature and a revolution charge the same code for the axis line selection. A polar pattern stays native.

Revolution and groove operations retain their linked profile, explicit base point and axis,
one-angle or two-angle extent, and additive or subtractive effect. Fillet operations retain a
constant radius, and chamfers distinguish equal-distance, two-distance, and distance-angle laws.
Dress-up dispatch recognizes exactly `Part::Fillet`, `PartDesign::Fillet`, `Part::Chamfer`, and
`PartDesign::Chamfer`. Other runtime names remain native operations.
PartDesign `Fillet` and `Chamfer` carry `UseAllEdges` as an `App::PropertyBool` with absent
value `false`. A direct `Bool=true` selects every edge of the base shape and overrides the
edge selection in `Base`; `false` uses the edge selection in `Base`. PartDesign `Chamfer` also
carries `FlipDirection` as an `App::PropertyBool` with absent value `false`; a direct `Bool=true`
reverses the chamfer direction. Part `Fillet` and `Chamfer` do not use these PartDesign carriers;
their `Base` and `Edges` properties provide the source edge selection and dimensions.
The rows of `Edges` with the same two values are one set of the feature, in the order of their first
row. A `Part::Fillet` row with two different radii is a set by itself: `radius1` is at the start of
the edge's curve and `radius2` at its end, whichever way the faces go along the edge
(`part_edge_sizes.FCStd`). An `Edges` property that repeats an edge, or that has a value that is not
positive, states no sets. The feature is then a stored shape, and the decoder emits
`feature.operand-not-transferred`.
The first size of a chamfer with two sizes, and the distance of one with a distance and an angle, is
on the first face of the edge in the order of the shape, for `Part::Chamfer` and for
`PartDesign::Chamfer` without `FlipDirection`; `FlipDirection` puts it on the other face
(`part_edge_sizes.FCStd`, `chamfer_sides.FCStd`). A neutral chamfer has it on the face whose loop
goes along the edge in the edge's own direction. The edges whose first face goes along them against
that direction are therefore a set of their own, with the opposite `flip`. Where the shape does not
show the first face of each edge, the set has no `flip`, the native option `fcstd:FlipDirection`
holds a true flag, and the decoder emits `feature.operand-not-transferred`.
For a PartDesign chamfer with `ChamferType` index `1` or `2`, a `ProgramVersion` attribute whose
value begins with `0` inverts the stored `FlipDirection` during restore. The stored value is
used directly for index `0`, for `ProgramVersion` values beginning with `1`, and when the
attribute is absent.
Part `Scale` carries `Uniform` as an `App::PropertyBool` with absent value `true`. A direct
`Bool=true` selects `UniformScale`; `false` selects `XScale`, `YScale`, and `ZScale`.
CADIR decision: a present `UseAllEdges`, `FlipDirection`, or `Uniform` carrier with another
runtime type, without exactly one direct `Bool`, or with another value does not select the
affected neutral operation. A dress-up with a cached `Shape` retains that geometry as
`Stored`; without a cached shape it remains native. A malformed `Uniform` carrier
retains `Part::Scale` natively.
PartDesign Boolean `Type` is an `App::PropertyEnumeration` whose indices `0`, `1`, and `2` mean
Fuse, Cut, and Common; these select neutral Join, Cut, and Intersect operations. PartDesign
Revolution `Type` is an `App::PropertyEnumeration` whose indices `0` through `4` mean Angle,
UpToLast, UpToFirst, UpToFace, and TwoAngles. PartDesign Groove uses the same carrier and
indices `0` through `4` for Angle, ThroughAll, UpToFirst, UpToFace, and TwoAngles. Each carrier
has one direct `Integer` value with a decimal signed-integer `value` attribute. An absent Boolean
`Type` uses the constructor default Fuse; an absent Revolution or Groove `Type` uses the
constructor default Angle. CADIR decision: a present `Type` with another runtime type, without
exactly one direct `Integer`, with a non-integer or negative value, or with an unknown family
index does not select a neutral operation; the operation remains native.
PartDesign Pad and Pocket use `SideType`, `Type`, and `Type2` `App::PropertyEnumeration` carriers.
`SideType` indices `0`, `1`, and `2` mean one side, two sides, and symmetric. Pad `Type` and
`Type2` indices `0`, `1`, `2`, `3`, and `5` mean Length, UpToLast, UpToFirst, UpToFace, and
UpToShape. Pocket uses the same indices for Length, ThroughAll, UpToFirst, UpToFace, and
UpToShape. An absent `Type` or `Type2` means Length. An absent `SideType` means one side; for
legacy records, `Midplane=true` means symmetric, while an exact `Type=4` with no `SideType`
means two-sided blind extent with `Length` and `Length2`, and takes precedence over `Midplane`.
Index `4` is the deprecated two-length marker and is not a current termination family when
`SideType` is present. A selected present carrier with another runtime type, without exactly one
direct `Integer`, or with a non-integer, negative, duplicate, nested, or unsupported index does
not select a neutral operation; the affected operation remains native.
An `UpToFace`, `UpToShape`, or revolution `UpToFace` link that picks one whole plane (a datum, datum-frame, or
origin plane) is an end at that plane (`ToPlane`); any other link is an end at geometry. A non-zero
`Offset` or `Offset2` moves the end along the direction of its side, so an end at a plane is an `Offset` from the plane
by the property times the cosine between that direction and the normal of the plane. The property itself is that
distance only where the plane faces along or against the direction; elsewhere the distance is a stated number and a
loss names the property that no longer drives it. A plane that holds the direction gives no such end, and a loss names
its offset. `corpus/freecad_fcstd/fixtures/end_offset.FCStd` stores both properties with planes that face each way and
`Offset` with a plane tilted by 45 degrees.
Pad and Pocket also persist the boolean carriers `Midplane`, `UseCustomVector`, `AlongSketchNormal`, `Reversed`, and
`AllowMultiFace`. Their direct values are `Bool` `false` and `true`, and their absent defaults are respectively
`false`, `false`, `true`, `false`, and `false`. `Midplane=true` selects a symmetric extent and takes precedence over
`SideType`; the absent-`SideType` `Type=4` migration remains higher precedence and selects the two-sided blind form.
`Midplane=false` leaves the `SideType` value in force. `UseCustomVector=true` selects `Direction` for the sweep axis;
false selects the reference axis or profile normal. For a blind `Length` termination, `AlongSketchNormal=true` measures
the stored length along the profile normal and false measures it along the sweep axis. `Reversed=true` reverses the
resolved sweep direction. A Pad sweeps along the profile normal and a Pocket sweeps against it. A custom `Direction` is the stored sweep direction for both, and a Pocket `ReferenceAxis` direction is stored already negated, so only a profile-normal Pocket sweep is the negated profile normal. A symmetric extent has no sweep side to negate. `AllowMultiFace=true` permits a profile with multiple faces. A present carrier with another
runtime type, without exactly one direct `Bool`, or with any other value does not select a neutral Pad or Pocket; the
operation remains native.
Part `Extrusion` `DirMode` is an `App::PropertyEnumeration` whose indices `0`, `1`, and `2` mean
Custom, Edge, and Normal. Custom uses `Dir`, Edge uses `DirLink`, and Normal uses the base-shape
normal, which FreeCAD also stores in `Dir`. Where the base-shape normal is unknown, Normal uses the
stored `Dir`, and with no `Dir` the direction is the profile normal. An absent `DirMode` means
Custom. A selected present `DirMode` carrier with another
runtime type, without exactly one direct `Integer`, or with a non-integer, negative, duplicate,
nested, or unsupported index does not select a neutral extrusion; the operation remains native.
Part `Extrusion` boolean carriers `Solid`, `Reversed`, and `Symmetric` are `App::PropertyBool`
values with absent defaults `false`. `Solid` selects solid construction, `Reversed` reverses the
resolved direction, and `Symmetric` uses `LengthFwd` as the total mirrored extent and ignores
`LengthRev`. `LengthFwd` and `LengthRev` are signed: the body is the prism from `-LengthRev` to
`LengthFwd` along the direction, so a negative length places its end on the other side of the
profile. Two lengths below `1e-7` mm stand for a `LengthFwd` equal to the length of `Dir`, and
lengths whose sum is below `1e-7` mm make no body. `TaperAngle` moves the wires at the `LengthFwd`
end by `tan(TaperAngle) * LengthFwd` and `TaperAngleRev` those at the `LengthRev` end by
`tan(TaperAngleRev) * LengthRev`, each half length in a symmetric extrusion, so a negative length
inverts its taper. With a taper and lengths of opposite signs, the loft does not go through the
profile, and the operation remains native. A present carrier with another runtime type, without exactly one direct `Bool`, or
with any other value does not select a neutral extrusion; the operation remains native.
Part `Revolution` uses `Symmetric` and `Solid`; PartDesign `Revolution` and `Groove` use
`Midplane`, `Reversed`, and `AllowMultiFace`. These are `App::PropertyBool` values with direct
`Bool` values `false` and `true` and absent defaults `false`. `Symmetric` and `Midplane` select a
symmetric angular extent, `Solid` selects solid construction, `Reversed` reverses the resolved
axis, and `AllowMultiFace` permits multiple profile faces. A positive `Angle` of a Part
`Revolution`, PartDesign `Revolution`, or PartDesign `Groove` turns right-handed about the
resolved axis. PartDesign `Reversed=true` turns right-handed about the reversed axis. In
`Type=4`, `Angle2` turns the opposite way about that same axis.
`corpus/freecad_fcstd/fixtures/PartRev.FCStd`,
`corpus/freecad_fcstd/fixtures/GrooveFwdtwo.FCStd`,
`corpus/freecad_fcstd/fixtures/GrooveRevtwo.FCStd`, and
`corpus/freecad_fcstd/fixtures/RevolutionRevtwo.FCStd` store these angular travels.
A present carrier with another runtime type, without exactly one direct `Bool`, or with any
other value does not select a neutral revolution or groove; the operation remains native.
Part and PartDesign thickness and Part offset `Mode` carriers use indices `0`, `1`, and `2` for
Skin, Pipe, and BothSides. `Part::Thickness` and `Part::Offset` `Join` carriers use indices `0`,
`1`, and `2` for Arc, Tangent, and Intersection. `PartDesign::Thickness` uses the same `Mode`
indices, but its `Join` carrier has only indices `0` and `1` for Arc and Intersection. An absent
`Mode` or `Join` uses index `0` for these operations. `Part::Offset2D` uses the inherited `Join`
carrier and labels, but its absent `Mode` uses index `1` (Pipe); selected index `2` (BothSides) is
unsupported and remains native. A selected present `Mode` or `Join` carrier with another runtime
type, without exactly one direct `Integer`, or with a non-integer, negative, duplicate, nested, or
unsupported index does not select a neutral thickness or offset operation; the operation remains
native.
Part `ProjectOnSurface` `Mode` is an `App::PropertyEnumeration` whose indices `0`, `1`, and `2`
mean All, Faces, and Edges. An absent `Mode` means All. A selected present carrier with another
runtime type, without exactly one direct `Integer`, or with a non-integer, negative, duplicate,
nested, or unsupported index does not select a neutral projection; the operation remains native.
PartDesign `LinearPattern` and `PolarPattern` `Mode` carriers are `App::PropertyEnumeration`
values whose indices `0` and `1` mean Extent and Spacing. LinearPattern `Mode2` uses the same
indices for its second direction. Extent divides the total `Length` or `Angle` across the gaps;
Spacing uses each explicit per-gap value, then a repeating multi-value `SpacingPattern`, then
the `Offset` fallback. The suffixed properties provide the same rules for the second linear
direction. A PolarPattern in Extent mode whose `Angle` is 360 degrees divides the turn into
`Occurrences` gaps, so no instance repeats the first. Below 360 degrees the angle is the span
from the first instance to the last, divided into `Occurrences` minus one gaps. Both project as
a `Span` of `Angle`, whose full turn is periodic. An absent `Mode` means Extent. An absent `Mode2` means Extent when `Occurrences2` is
greater than one; a persisted Mode2 has no effect when that occurrence count is one. Linear and
polar `Occurrences` use an `App::PropertyIntegerConstraint` carrier with direct `Integer` values
and absent defaults `2` and `3`, respectively. Their `Reversed` carrier is an
`App::PropertyBool` with absent default `false`; `true` reverses the corresponding pattern axis.
Linear `Occurrences2` uses the same constrained-integer carrier with absent default `1`, and
`Reversed2` is the same Boolean carrier with absent default `false`. `Reversed2` has no effect
when `Occurrences2` is one. Older PartDesign linear and polar files may use a direct
`App::PropertyInteger` carrier for `Occurrences`; that carrier is restored as the same occurrence
value. PartDesign `Scaled` uses a direct `App::PropertyInteger` `Occurrences` carrier with
absent default `2` and has no second-direction occurrence or reversal carriers. CADIR decision:
a present selected Mode, active second-direction Mode2 or Reversed2, occurrence carrier, or
reversal carrier with another runtime type, without exactly one direct scalar value, with an
invalid Boolean, a non-positive occurrence count, a duplicate or nested value, or an unsupported
index does not select a neutral pattern; the operation remains native. An inactive second
direction with `Occurrences2` equal to one ignores its Mode2 and Reversed2 carriers.
A `PartDesign::MultiTransform` lists its stages in `Transformations`. A stage is an object with its
own properties and its own `ExpressionEngine`, also where the Body's `Group` lists it beside the
MultiTransform. In recipe `1.0.2-F05b` the stages `LinearPattern` and `LinearPatternY` each store
`Length`, `Occurrences`, and `Offset`, have an empty `Originals`, and bind `Length` to
`(Occurrences - 1) * 10 mm`, where `Occurrences` is the property of the stage itself. CADIR
decision: a stage is no feature, so its scalar properties are parameters of the MultiTransform.
Each keeps the identity of the stage's property and is named `<stage>.<property>`
(`LinearPatternY.Length`), so two stages with a property of one name have two parameters. The
stage's layout names the parameters that its mode reads. A stage that two MultiTransforms list has
one set of parameters, which the first in document order owns and both layouts name. A `Mirrored`
stage stores no scalar value. An expression of another object that names a value of a stage, such as a
CAM stock bound to `LinearPattern.Length`, names the same parameter. In Extent mode the stored
`Offset` of a linear pattern is the gap that `Length` and
`Occurrences` give: `core_operations.FCStd` stores a `Length` of 24, an `Occurrences` of 4, and an
`Offset` of 8, and its authoring script sets only the first two. A second direction with
`Occurrences2` equal to one stores a `Length2` of 100 and an `Offset2` of 10 there, so an inactive
direction has no such relation. No expression binds `Offset`. CADIR decision: a length that the
selected mode does not read is a parameter whose definition is its stored value, and the layout
does not name it. The layout states the relation itself, as a span over a count or as a pitch.
PartDesign `Hole` enumeration carriers use these indices: `ThreadType` `0` None, `1` ISO metric,
`2` ISO metric fine, `3` UNC, `4` UNF, `5` UNEF, `6` NPT, `7` BSP, `8` BSW, `9` BSF, and `10`
ISO tyre; `HoleCutType` `0` None, `1` Counterbore, `2` Countersink, and `3` Counterdrill;
`DepthType` `0` Dimension and `1` ThroughAll; `DrillPoint` `0` Flat and `1` Angled;
`ThreadDepthType` `0` Hole Depth, `1` Dimension, and `2` Tapped (DIN76); and `ThreadDirection`
`0` Right and `1` Left. Absent carriers use the producer defaults: ThreadType 0, HoleCutType 0,
DepthType 0, DrillPoint 1, ThreadDepthType 0, and ThreadDirection 0. CADIR decision: a present
selected carrier with another runtime type, without exactly one direct `Integer`, or with a
non-integer, negative, duplicate, nested, or unsupported index does not select neutral hole
semantics; the operation remains native.
Thread-size, thread-class, and thread-fit labels are present only when the exact enumeration
carrier has `CustomEnum="true"` on its direct `Integer` and one direct `CustomEnumList`. The list
`count` equals its direct `Enum` child count; each child has a lowercase `value` attribute, no
element children, and its order is the label order. The direct integer selects one label. A
non-custom enumeration has no persisted label. CADIR decision: an absent label property leaves the
optional neutral label unset; a present label property whose custom marker, list, count, leaf, or
index is missing or malformed likewise leaves the corresponding optional neutral label unset while
retaining the complete native property and the otherwise valid typed hole. An out-of-range index
has the same result. A descendant `Enum`, an uppercase `Value`, or the numeric index itself does
not supply a label.
PartDesign `Hole` boolean carriers `Threaded`, `ModelThread`, `DrillForDepth`, `Tapered`,
`UseCustomThreadClearance`, `AllowMultiFace`, and `Reversed` are `App::PropertyBool` values. Their direct
`Bool` values are `false` and `true`; an absent carrier means `false`. `Threaded` selects threaded
versus clearance-hole thread fields, `ModelThread` selects modeled thread geometry,
`DrillForDepth` includes the angled drill tip in a blind depth, `Tapered` enables `TaperedAngle`,
`UseCustomThreadClearance` enables `CustomThreadClearance`, `AllowMultiFace` permits multiple
profile faces, and `Reversed` drills along the profile's normal. Otherwise a hole drills against
the profile's normal, into the support, and the neutral drilling direction is that reversed
normal. A present carrier with another runtime type, without exactly one direct `Bool`, or
with any other value does not select a neutral hole; the operation remains native.
`CosmeticThread`, when present, is an optional `App::PropertyBool` carrier whose direct `Bool`
values select cosmetic thread presentation. CADIR decision: an absent carrier means `false`. A
present carrier with another runtime type, without exactly one direct `Bool`, or with any other
value does not select a neutral hole; the operation remains native.
`BaseProfileType` is an `App::PropertyInteger` bitmask. Bit `1` selects points, bit `2` selects
circles, and bit `4` selects arcs. An absent carrier means `6` (circles and arcs). Only these three
bits affect profile selection; higher bits are ignored. A present carrier with another runtime
type, without exactly one direct `Integer`, or with a non-integer or negative value does not select
a neutral hole. If no profile-selection bit is set, the operation remains native.
These operation dimensions participate in the same literal/evaluated/expression parameter graph.
A face or edge selection of a shell, draft, fillet, or chamfer names indexed subelements (`Face6`,
`Edge5`, or a mapped name ending in one) of each linked object. The index counts that object's
stored `Shape` in its own face or edge order, so a selection whose every subelement names exactly
one transferred face or edge of the linked object's stored shape resolves to those faces or edges,
with its native property kept beside them. `Part::Fillet` and `Part::Chamfer` use the object
linked by `Base` and the ordered `edgeid` values in their `Edges` side entry for this selection.
Any other selection, including one that names an external document, a whole object without indexed
edges, or an index the stored shape does not have, remains the native property.

Decode loss reporting is attributable at the native record boundary. Each design operation or
sketch geometry family that remains only in the native lane produces its own blocking note carrying
the object or property identity and `Document.xml` provenance. Successfully neutralized geometry
does not inherit a format-wide placeholder loss.

## 11. Presentation and application records

The native namespace holds document GUI state in `gui_documents`. A `Camera` element stores its serialized state in its `settings` attribute. A non-empty state is an Inventor `OrthographicCamera` or `PerspectiveCamera` node. It can state `viewportMapping`, `position`, axis-angle `orientation`, `nearDistance`, `farDistance`, `aspectRatio`, `focalDistance`, and `height` or `heightAngle`. An empty `settings` value states no saved camera view. An `Expand` element stores document-tree expansion.

The native namespace holds ordered `gui_view_providers` and `gui_properties` arenas. A provider
retains its name, optional application-object link, expansion state, order, and exact XML. Each GUI
property retains its owner, runtime type, status, ordered value elements, referenced side entries,
exact XML, and byte range. GUI-only providers remain valid named records rather than being attached
to an unrelated application object.

The decoder sets an occurrence's visibility to false when its view provider stores a false
`Visibility`. The object stores a `Visibility` of the same value among its application properties.
Where no view provider states a visibility, as in a document without `GuiDocument.xml`, a false value
of the object hides its occurrences and the bodies of its `Shape`. A hidden container hides its descendants along that occurrence path. A link uses its
own visibility, and a linked container uses its children's visibility. When a hidden object has its
own occurrence and a link occurrence that is not hidden, the body leaves visibility unset and the
object's occurrence states the hidden value. Placed mesh copies carry the visibility of their paths. The decoder leaves
shown occurrences and meshes unset. FreeCAD's [link view implementation](https://github.com/FreeCAD/FreeCAD/blob/1.0.2/src/Gui/ViewProviderLink.cpp)
distinguishes a linked root from child snapshots. The authored `product_assembly.FCStd` fixture
stores link arrays and their visibility lists.

Core GUI properties use the application property grammar. `App::PropertyBool` contains `Bool`.
Enumeration, integer, integer-constraint, and percent properties contain `Integer`. Angle,
distance, float, float-constraint, and length properties contain `Float`. File, font,
persistent-object, and string properties contain `String`. Color, color-list, material,
material-list, vector, bool-list, and Python-object properties contain `PropertyColor`,
`ColorList`, `PropertyMaterial`, `MaterialList`, `PropertyVector`, `BoolList`, and `Python`,
respectively. Each core registered property contains exactly one value root. Scalar values use the
`value` attribute. Vectors use `valueX`, `valueY`, and `valueZ`. Color-list and material-list
values use one `file` attribute. Material values use four packed-color attributes plus finite `shininess` and
`transparency` scalars. Boolean lists contain only `0` and `1`. Numeric values are finite, and
registered tags and attributes are mandatory. The GUI property registry is the same exact runtime
type registry used for application properties; GUI persistence does not introduce a second value
grammar. A registered property family remains typed even when no neutral presentation field uses
it. An unregistered GUI runtime type retains its exact ordered XML values without semantic
dispatch, and its XML span is `named_opaque` in the logical ledger.

The application registry also uses these GUI property forms. `App::PropertyFont` contains
`String`; `App::PropertyStringList` contains `StringList` with a count and ordered `String`
elements; `App::PropertyIntegerList` contains `IntegerList` with a count and ordered `I` elements;
`App::PropertyIntegerSet` contains `IntegerSet` with a count and sorted, unique `I` elements;
`App::PropertyMap` contains `Map` with a count and key-sorted `Item` key/value pairs;
`App::PropertyMatrix` contains `PropertyMatrix` with attributes `a11` through `a44`;
`App::PropertyVectorDistance`, `App::PropertyPosition`, and `App::PropertyDirection` contain
`PropertyVector`; `App::PropertyPrecision` and every registered quantity subtype contain `Float`;
`App::PropertyRotation` contains `PropertyRotation`; and `App::PropertyPlacement` contains
`PropertyPlacement` with finite `Px`, `Py`, and `Pz`. If `A` is present, finite `Ox`, `Oy`, `Oz`,
and `A` are authoritative and a zero-length axis uses the positive Z fallback; if `A` is absent,
finite `Q0` through `Q3` are required and authoritative. The non-selected representation is
ignored. The quantity subtype suffixes are `Acceleration`, `AmountOfSubstance`, `Angle`, `Area`,
`CompressiveStrength`, `CurrentDensity`, `Density`, `DissipationRate`, `Distance`,
`DynamicViscosity`, `ElectricalCapacitance`, `ElectricalConductance`, `ElectricalConductivity`,
`ElectricalInductance`, `ElectricalResistance`, `ElectricCharge`, `SurfaceChargeDensity`,
`VolumeChargeDensity`, `ElectricCurrent`, `ElectricPotential`, `ElectromagneticPotential`,
`Frequency`, `Force`, `HeatFlux`, `InverseArea`, `InverseLength`, `InverseVolume`,
`KinematicViscosity`, `Length`, `LuminousIntensity`, `MagneticFieldStrength`, `MagneticFlux`,
`MagneticFluxDensity`, `Magnetization`, `Mass`, `Moment`, `Pressure`, `Power`, `Quantity`,
`QuantityConstraint`, `ShearModulus`, `SpecificEnergy`, `SpecificHeat`, `Speed`, `Stiffness`,
`StiffnessDensity`, `Stress`, `Temperature`, `ThermalConductivity`, `ThermalExpansionCoefficient`,
`ThermalTransferCoefficient`, `Time`, `UltimateTensileStrength`, `VacuumPermittivity`, `Velocity`,
`Volume`, `VolumeFlowRate`, `VolumetricThermalExpansionCoefficient`, `Work`, `YieldStrength`, and
`YoungsModulus`. Each suffix is prefixed by `App::Property`. `App::PropertyPlacementLink` uses the
link grammar.

`BoolList` is a direct leaf root whose `value` is the ordered string of `0` and `1` values.
`StringList`, `IntegerList`, and `IntegerSet` are direct roots whose `count` equals the number of
direct leaf children: `String` children carry `value`, and `I` children carry `v`. `IntegerSet`
children are strictly increasing by integer value. `Map` is a direct root whose `count` equals the
number of direct leaf `Item` children; each item carries `key` and `value`, and keys are strictly
increasing. Nested elements in these roots or their value records are malformed.

`App::PropertyFloatList`, `App::PropertyVectorList`, and `App::PropertyPlacementList` contain,
respectively, `FloatList`, `VectorList`, and `PlacementList` with one `file` attribute. Their named
side entries begin with a little-endian `u32` count and contain, respectively, `f64` values,
three `f64` values per vector, or position `x y z` followed by quaternion `Q0 Q1 Q2 Q3` as seven
little-endian `f64` values per placement. These side entries have no trailing bytes. A document that
stores its lists in single precision has `f32` values in the same places, and the exact entry length
distinguishes the two widths for every property that uses these lists.
`App::PropertyColorList` uses `ColorList` with the same
direct `file` carrier; its side entry is a little-endian `u32` count followed by that many packed
`u32` colors and no trailing bytes. `App::PropertyMaterialList` uses `MaterialList` with the same
direct `file` carrier and an optional `version` from 0 through 3. Versions 0 through 2 contain a
count followed by four packed `u32` colors and two `f32` scalars per material; version 3 then
contains three length-prefixed UTF-8 strings per material. The material side entry has no trailing
bytes. These five side-entry roots are direct leaves: a non-empty lowercase `file` on the direct
root is their only side-entry reference, an empty `file` names no side entry, and nested elements
or descendant file attributes are malformed. A `PropertyFileIncluded` value is a direct leaf with
exactly one of `file` or `data`: `file` names a side entry, while `data` carries the basename of the
inline binary payload between the root tags. An empty selected name is valid and both attributes or nested
elements are malformed. A Python-object
value is one inert `Python` value with its serialized attributes; decoding never executes it. A
`PropertyExpressionEngine` value is one `ExpressionEngine` root whose `count` equals the ordered
`Expression` children; each child has `path` and `expression` attributes and may have `comment`.
An expression root may also carry the producer's cross-link records. `PropertyPath` uses `Path`
with `value`; `PropertyUUID` uses `Uuid` with `value`; and `PropertyFileIncluded` uses
`FileIncluded` with the direct file/data grammar above. File properties use the string grammar.

GUI `Mesh::PropertyMeshKernel` and `Points::PropertyPointKernel` use the same direct-root and
side-entry ownership rules as their application properties. A `Mesh` root without a non-empty
`file` retains inline XML mesh data natively. A `Points` root may omit `mtrx`, which means identity;
when present, `mtrx` contains sixteen finite row-major scalars.

`TechDraw::PropertyGeomFormatList` uses one direct `GeomFormatList` root. Its `count` equals the
number of direct `GeomFormat` records, and each record has `type="TechDraw::GeomFormat"` and the
direct leaf fields `GeomIndex`, `Style`, `Weight`, `Color`, and `Visible`, each with a `value`
attribute. `GeomIndex` and `Style` are signed integers; `Weight` is a finite floating-point value;
`Color` is `#RRGGBB` as written by the producer, and Restore also accepts `#RRGGBBAA`; `Visible` is
Boolean. A record may end with one `LineNumber` integer, or the legacy `ISOLineNumber` integer; it
may also omit that field. Nested or out-of-order fields, extra records, and count mismatches are
malformed.

`TechDraw::PropertyCosmeticVertexList` uses one direct `CosmeticVertexList` root. Its `count`
equals the number of direct `CosmeticVertex` records, each with
`type="TechDraw::CosmeticVertex"`. A record has the direct fields `Point`, `Extract`, `HLRVisible`,
`Ref3D`, `IsCenter`, `Cosmetic`, `CosmeticLink`, and `CosmeticTag`, followed by `PermaPoint`,
`LinkGeom`, `Color`, `Size`, `Style`, `Visible`, and `Tag`. `Point` and `PermaPoint` carry finite
`X`, `Y`, and `Z` scalars. Integer fields carry `value`; Boolean fields carry Boolean `value`;
`CosmeticTag` carries a string value; `Color` is `#RRGGBB` or `#RRGGBBAA`; `Size` is finite; and
`Tag` is a hyphenated hexadecimal UUID. `Vertex::Restore` also accepts one legacy `VertexTag` UUID
between `CosmeticTag` and `PermaPoint`. The producer writes no `VertexTag`. Nested, out-of-order, or
count-mismatched records are malformed.

`TechDraw::PropertyCosmeticEdgeList` uses one direct `CosmeticEdgeList` root. Its `count` equals the
number of direct `CosmeticEdge` records, each with `type="TechDraw::CosmeticEdge"`. A record has
direct `Style`, `Weight`, `Color`, `Visible`, and `GeometryType` fields, followed by the ten direct
`BaseGeom` fields `GeomType`, `ExtractType`, `EdgeClass`, `HLRVisible`, `Reversed`, `Ref3D`,
`Cosmetic`, `Source`, `SourceIndex`, and `CosmeticTag`. `Style`, the BaseGeom integer fields, and
an optional `LineNumber` are signed integers; `Weight` is finite; `Visible` and the BaseGeom state
fields are Boolean; and `Color` is `#RRGGBB` or `#RRGGBBAA`. `GeometryType` and `GeomType` match:
`1` selects a circle, `2` an arc of a circle, and `7` generic geometry. Circle geometry adds a
direct `Center` with finite `X`, `Y`, and `Z` coordinates and finite `Radius`. Arc geometry adds
direct `Center`, `Start`, `End`, and `Middle` fields with finite `X`, `Y`, and `Z` coordinates,
finite `Radius`, finite `StartAngle` and `EndAngle`, and Boolean `Clockwise` and `Large`. Generic
geometry adds one `Points` element whose `PointsCount` equals its direct finite `Point` coordinate
records. `LineNumber` may be omitted; the legacy `ISOLineNumber` spelling is not a CosmeticEdge
field. Nested or out-of-order fields, unsupported geometry selectors, branch field mismatches,
extra records, and count mismatches are malformed.

`TechDraw::PropertyCenterLineList` uses one direct `CenterLineList` root. Its `count` equals the
number of direct `CenterLine` records, each with `type="TechDraw::CenterLine"`. A record has the
direct fields `Start`, `End`, `Mode`, `HShift`, `VShift`, `Rotate`, `Extend`, `Type`, `Flip`,
`Faces`, `Edges`, `CLPoints`, `Style`, `Weight`, `Color`, `Visible`, and `GeometryType` in that
order. `Start` and `End` carry finite `X`, `Y`, and `Z` coordinates. `Mode` is a signed integer
with `0` vertical, `1` horizontal, or `2` aligned semantics; `Type` is a signed integer with `0`
face, `1` edge, or `2` vertex semantics. `HShift`, `VShift`, `Rotate`, `Extend`, and `Weight` are
finite floating-point values; `Flip` and `Visible` are Boolean; `Style` is a signed integer; and
`Color` is `#RRGGBB` or `#RRGGBBAA`. `Faces`, `Edges`, and `CLPoints` are counted direct leaf
collections with `Face`, `Edge`, and `CLPoint` children carrying `value`.
`GeometryType` and the nested `GeomType` match: `1` selects a circle, `2` an arc of a circle, and
`7` generic geometry. The selected branch uses the same direct `BaseGeom` and geometry fields as
CosmeticEdge. A trailing `LineNumber` or legacy `ISOLineNumber` signed integer is optional. Nested
or out-of-order fields, unsupported selectors, branch mismatches, invalid collection counts, extra
records, and count mismatches are malformed.

The loaded module registry adds `Materials::PropertyMaterial`, whose value is
`PropertyMaterial` with a material `uuid`; `Part::PropertyPartShape`, whose value is `Part` and
may carry `ElementMap` records and one exact-shape side entry; `Part::PropertyGeometryList`, whose
value is `GeometryList` with a count and ordered `Geometry` records; `Part::PropertyFilletEdges`,
whose value is `FilletEdges` with one named side entry containing the little-endian `u32` count and
`i32`, `f64`, `f64` records; `Part::PropertyTopoShapeList`, whose value is `ShapeList` with a
counted ordered set of `TopoShape` records and one named exact-shape side entry per file-backed
record; and `Sketcher::PropertyConstraintList`, whose value is `ConstraintList` with a count and
ordered `Constrain` records. `Part::PropertyShapeHistory` and `Part::PropertyShapeCache` emit no
value element or side entry. The exact runtime type token selects these forms; a same-named value
with another type does not select them.

A Sketcher view-provider `VisualLayerList` property has type token `BadType` and contains one
`VisualLayerList` root with a count and ordered `VisualLayer` records. Each record contains boolean
`visible`, unsigned `linePattern`, and finite `lineWidth` attributes. The records are per-layer
visual representation settings; the format does not replace them with a core scalar or list value
root.

The GUI registry is the producer's exact runtime property registry. It includes the standard, link,
quantity, expression, material, Part, and Sketcher types above plus every module type whose exact
application property grammar is registered. A provider property outside that registry retains its
exact runtime type token, ordered value XML, referenced side-entry names and bytes, and property
span as native data. It has no neutral presentation meaning. This is a CADIR decision: only the
exact presentation carriers named below populate neutral fields; all other registered or
provider-defined properties remain native, even when their producer serializer is known.
The exact forms above are the complete semantic GUI value grammar set; no other runtime type
selects one of them. A provider-defined runtime type remains native opaque data.

GUI link-family properties use the same direct carrier grammar as application link properties.
Their value has one direct carrier, counted children are direct, and local link carriers are leaf
elements. `PropertyPlacementLink` uses the `Link` carrier. Nested, duplicate, or miscounted link
carriers are malformed.

A color-list side entry contains a little-endian `u32` count followed by that many little-endian
packed `u32` colors. A material-list value has a format version from zero through three. Versions
zero and one begin with a signed 32-bit count. A negative value is a provisional-version marker
followed by the unsigned 32-bit count. Version two begins with the unsigned count. Each material
then contains four packed `u32` colors followed by float32 shininess and transparency. Version
three uses the version-two header and material records, followed by three length-prefixed byte
strings for each material in image, image-path, UUID order. Each string has a little-endian `u32`
byte count and UTF-8 bytes. Counts are bounded by the remaining payload. Truncated records,
non-finite scalars, invalid UTF-8, and trailing bytes are invalid. Producing versions before 1.1
store the low color byte with the inverse alpha convention; readers invert that byte before
presentation transfer.

Neutral presentation dispatch requires both the exact property name and runtime type.
`Visibility` is `App::PropertyBool`; `DisplayMode` and `SelectionStyle` are
`App::PropertyEnumeration`; `Transparency` is `App::PropertyPercent`; shape, line, and point colors
are `App::PropertyColor`; shape material is `App::PropertyMaterial`; face, line, and point color
arrays are `App::PropertyColorList`; `ShapeAppearance` is `App::PropertyMaterialList`; and line
width and point size are `App::PropertyFloatConstraint`. A same-named property of another runtime
type remains native and does not populate the neutral field.

The neutral view-provider carrier set is closed. This is a CADIR decision: `ShowInTree` and
`OnTopWhenSelected` remain native because they control the application tree and selection overlay,
not a model-view field. `BoundingBox`, `Selectable`, `Lighting`,
`ShowPlacement`, `TransformOrigin`, and every other registered or provider-defined
view-provider property likewise remain native because their effects are provider-specific renderer,
editing, selection, or visibility-automation state without a corresponding neutral field. Their
exact runtime types, values, XML, side entries, and source order remain retained in the GUI native
arenas. A property with a selected name but another runtime type remains native; a selected
name/runtime pair is projected only through the carrier named above. This decision applies to
standard and module-defined providers alike and does not infer a neutral field from a property name,
value tag, or numeric type alone.

`LineColor` with `LineWidth` and `PointColor` with `PointSize` are the default style of the edges
and of the vertices. A provider can store `LineColor` or `PointColor` without a value and still
store `LineMaterial` or `PointMaterial`. The `diffuseColor` of that material is then the default
color, and its `transparency` gives the opacity. A `transparency` outside [0, 1]
charges `appearance.state-not-transferred`, and the color is taken as opaque. Where a file stores
both properties, they are equal. A width or a size without a color is an appearance
without a base color, so that a one-record color array keeps the width or the size. Width and size
are the stored numbers; the file states no unit. A negative or non-finite one stays native, with
`appearance.primitive-size-not-transferred` and the stored value. A `DrawStyle` other than 0 stays
native, with `appearance.line-style-not-transferred`.

For shape-bearing objects, the view provider's shape color, transparency, visibility, and material
scalars describe the application object's exact-shape property named `Shape`. They produce an
object appearance and explicit bindings only for bodies transferred from that property. Other
exact-shape properties on the same object do not inherit this view-provider state. Packed colors
decode as red, green, blue, and reserved low byte; the independent transparency percentage
determines opacity. The effective body display fields mirror this object-level assignment, except
that intermediate shapes remain hidden under the structural rule above.
`ShapeAppearance` is the current shape material carrier. One material replaces the legacy shape
color assignment, binds to every body transferred from `Shape`, and supplies diffuse color,
transparency, four packed material colors, shininess, and UUID. Its `transparency` scalar gives the
opacity. The low byte of a packed material color does not: opaque materials of one producing version
store it as `00` and as `ff`, and a material of transparency 0.6 stores `99`. An image or an image
path of a material stays native, with `appearance.material-image-not-transferred`. A `ShapeMaterial`
that accompanies `ShapeColor` supplies its packed ambient, specular, and emissive colors, its
shininess, its transparency, and its UUID to the object appearance. Multiple materials correspond in
order to the shape's indexed Face subelements. These indices belong to the saved shape topology;
they do not require persistent element names. An element-map group can name only a subset of the
indexed subelements, or describe ranges through child maps, so its direct name count is not the
shape's subelement count.
A list counts placed subelements: a face record that a shell uses at two locations is two Face
subelements, so the number of stored face records can be less than the list length. When a list has
more than one entry, its length differs from the mapped subelement count, and the mapped subelement
count is nonzero, a uniform list in which every entry is identical applies uniformly to the whole
shape (`ShapeAppearance` to each body of the shape, and `DiffuseColor`, `LineColorArray`, or
`PointColorArray` to each mapped subelement). A list whose entries differ and whose length does not
match, or a list of several entries on a shape with no mapped subelement, stays native with
`appearance.topology-color-count-mismatch`.

Topology-color and multi-material association uses the application property named `Shape` and its
exact-shape payload. Other exact-shape properties on the same object have independent subelement
indices. Per-face `DiffuseColor`, per-edge `LineColorArray`, and per-vertex `PointColorArray` lists
are higher-precedence presentation layers. Each list contains a little-endian count followed by
packed-color records. An empty color list supplies no override. A count of one applies uniformly
to the corresponding subelements. Larger lists use the saved shape's indexed Face, Edge, or Vertex
order. `ShapeAppearance` uses the same Face order for multiple material records, with one material
as the uniform object appearance. Persistent names are independent of these positional lists.
Multiple shape materials address faces, including when the shape contains several solids. A list
length equal to the number of solids does not change the material index domain.

A `PartDesign::Body` can store one material while its `Tip` stores one for each face. With the
Body's `DisplayModeBody` 0 and the `Tip` visible, the decoder reads the `Tip`'s materials as those
of the Body's faces, by face index, and charges `appearance.tip-face-colors-assumed`. In the other
producing versions the Body itself stores the same list. An equal face count does not prove that the
two shapes have the same faces: a Body and its `Tip` can divide the same solid differently. The
decoder therefore compares the shapes. Each pair of faces must have the same corners in the same
order, within the stored vertex tolerances. The root location of the Body's shape, which is the
Body's placement, does not take part. When one pair differs, the list stays native, with
`appearance.state-not-transferred`. A Body with another `DisplayModeBody` keeps its one material, with
the same loss.

An object with a shape can store `ShapeMaterial`, a `Materials::PropertyMaterial`, among its
application properties. It is not the `ShapeMaterial` of the view provider. Its value is only the
`uuid` of a material; the document stores no name, density, or other value of that material. The UUID
is the physical-material token of each shape appearance of the same object, the colors of its single
faces included. On a native feature whose `ShapeMaterial` stores no image or image path, the UUID is
also stated as native option `fcstd:ShapeMaterial`. The faces of a Body that show the materials of its `Tip` have the token of the Body,
not that of the `Tip`. The UUID in a material list belongs to the visual material and can be empty
while the object names a material.

The view provider of an `App::Link` stores `OverrideMaterial` and `ShapeMaterial`. When
`OverrideMaterial` is true, the material holds over everything that the linked object states, for
that link only. It is an outer appearance of each occurrence of the link. When it is false, the
stored material states nothing. A true entry of `OverrideMaterialList` and a stored
`OverrideColorList` address single elements. They stay native, with
`appearance.link-override-not-transferred`. So does a true `OverrideMaterial` of an object that is
not an `App::Link`.

The display of a face is the first of these statements that exists:

1. The material of a link with a true `OverrideMaterial`, along the path of that link. The link
   nearest to the root holds.
2. The face's own record in the list of the shape's object: `ShapeAppearance` with several records,
   or `DiffuseColor`.
3. For a Body with one material, the face's record in the list of its visible `Tip`.
4. The one material of the shape's object: `ShapeAppearance` with one record, or else `ShapeColor`
   with `Transparency` and `ShapeMaterial`.

The color of an earlier feature of a Body belongs to the state after that feature and does not color
the Body. Where the stored `Shape` of a `Draft` array repeats its placed copy occurrences, a uniform
`ShapeAppearance` binds onto each copy occurrence with outer precedence. Where the stored `Shape`
of a Body's `Tip` repeats the Body's current state and its
appearance binding matches a uniform appearance already held on the Body's current geometry for
that entity kind, removing the duplicate `Tip` binding is not counted as an appearance held outside
the current geometry. A face is shown only when each of these statements allows it:

1. No occurrence along its path is hidden, from the outermost container or link inward. A link and
   the linked object have separate visibilities.
2. The body of the shape is not hidden. When a link shows a hidden object, the object's occurrence
   carries the hidden value instead.
3. The shape is not an intermediate result of a Body. This holds over a stored visibility.

Application data without a neutral representation retains its owning object and property,
declared application type, links, source order, XML bytes, referenced side-entry bytes, byte spans,
lengths, and digests.

A side entry has field framing and value semantics only when an exact registered runtime property
type and value tag select that grammar. A file name, extension, value-tag spelling, byte prefix, or
payload signature does not select an application grammar. Without the registered property
discriminator, the complete side entry is one named opaque payload owned by its archive entry and
referenced by the declaring property. This registry boundary is the complete generic codec
contract: the decoder does not infer fields, record boundaries, or neutral values from an
unregistered payload. This rule permits extension properties to remain byte-exact without
confusing coincidental payload bytes with a core mesh, point, shape, list, or asset grammar.
`EntryRecord.referenced_by` retains each distinct referring property, GUI property, or GUI state in
serialized traversal order; the logical span remains single-owner and is never duplicated for
shared references.

The remaining producer side-entry writers use these complete-member forms. A file-included value
and each VRML resource request write the source file bytes without an internal header. A
`Part::PropertyTopoShapeList` request writes one text or binary exact-shape payload; the XML list
index and the `.N.brp` or `.N.bin` member suffix select the element and shape form, and the member
has no list wrapper. `Part::PropertyFilletEdges` writes a little-endian `u32` item count followed
by each item's `i32` value and two `f64` values. `Points::PropertyGreyValueList` and
`Inspection::PropertyDistanceList` write a little-endian `u32` count followed by `f32` values.
`Points::PropertyNormalList` and `Mesh::PropertyNormalList` write a little-endian `u32` count
followed by three `f32` values per item. Their curvature-list variants write a little-endian
`u32` count followed by eight `f32` values per item. `Mesh::PropertyMaterial` writes a little-endian
`u32` binding value, four color arrays each framed by a `u32` count and packed `u32` values, and
two float arrays each framed by a `u32` count and `f32` values.
`Fem::PropertyFemMesh` writes the complete ASCII UNV member. `Fem::PropertyPostDataObject` writes
the complete binary VTK XML member; a multiblock value writes a nested ZIP member containing its
VTK XML tree. `Path::PropertyPath` delegates its side-entry request to the complete ASCII G-code
payload of its toolpath. These payloads have no FCStd-specific wrapper beyond their ZIP member.
The current writer emits no side member for `App::PropertyPythonObject` or
`Part::PropertyShapeHistory`; the `Points::PropertyPointKernel` and `Path::PropertyPath` wrapper
overrides do not add a second payload when their underlying kernel or toolpath has already issued
the request.

The fields in the producer-defined members have these meanings. In a
`Part::PropertyFilletEdges` record, `edgeid` identifies the source `EdgeN` subelement and
`radius1` and `radius2` are the two radii supplied to the fillet or chamfer operation. A
`Points::PropertyGreyValueList` value is the ordered point's grayscale intensity. A
`Points::PropertyNormalList` or `Mesh::PropertyNormalList` value is the normal for the
corresponding point or mesh vertex. A curvature record contains the maximum and minimum principal
curvatures followed by their corresponding principal directions. The derived curvature modes are
mean `(max + min) / 2`, Gaussian `max * min`, maximum, minimum, and the value with the greatest
absolute magnitude. An `Inspection::PropertyDistanceList` value is the signed nearest nominal-
geometry distance for the same-index actual point. When no nominal point lies within the search
radius, the producer stores the positive or negative maximum finite `f32` sentinel according to
the signed result. For `Mesh::PropertyMaterial`, binding values `0`, `1`, and `2` mean overall,
per-vertex, and per-face. The four packed-color arrays are ambient, diffuse, specular, and
emissive channels. The two float arrays are shininess and transparency. Each array has its own
ordered count and values.

UNV, VTK XML, and G-code members are complete delegated external-format payloads. Their XML
carrier selects the external reader or supplies separate transform or center state; no FCStd field
is inserted into the member. File-included and VRML members likewise have no FCStd-defined fields
and consist of source or resource bytes. These producer grammars are documented format semantics
but are not typed CADIR transfer grammars. CADIR therefore retains each member as the complete
named native application payload linked to its owning property. It does not create a neutral mesh,
result, point, material, inspection, or toolpath value from these bytes. The exact runtime
property, XML value, and complete member remain authoritative, and the logical member span remains
`named_opaque`.

A CAM object is a `Path::` or `CAM::` object whose `Proxy` names a Python class. A design-depth
decode of a document with one reads the manufacturing data into `CadIr.process` and holds
`scope.process`. A `Path::Feature` with no proxy is a stored path and stays a native payload. An
enumeration stores an index and, beside it, the list that the index selects from; the list differs
by version and by operation, and the stored list names the item.

A job is one setup and one program. The setup's coordinate system is the document's. The job's
`Model` group holds clones; each is a workpiece that selects the cloned object under the clone's
placement. Its `Operations` group holds the steps in order; a nested group is a folder. `Stop`,
`Comment`, and `Fixture` objects are function steps. Of these only a `Fixture` stores `Active`,
which an expression can drive. A `Fixture` code `G54` to `G59` is work offset 1 to 6, and `G59.1`
to `G59.9` is 7 to 15. `JobType` `2D` states no motion: a new job stores it. `StockFromBase` is a
box of the size of the models' box, extended by signed distances. Its placement is the low corner
before them; it is set when the stock is made, and no edit of a model moves it. `StockCreateBox`
and `StockCreateCylinder` are solids under the stored placement. A stock with none of these classes
is a clone whose `PathResource` is `Stock`, and its placement places the cloned solid's result.

A tool controller is a preset and its `Tool` a tool. A controller whose tool was deleted stores an
empty `Tool` link, and its preset has no tool. `HorizFeed` and `VertFeed` are the cutting and
plunge feeds in millimetres per second, and `SpindleSpeed` is a float in revolutions per minute.
Before 1.1 the spindle turns as the controller's `SpindleDir`, whatever the tool stores. From 1.1 it
turns as the tool's `SpindleDirection`, a probe does not turn, and `SpindleDir` has no effect.
A tool stores `Diameter`, `CuttingEdgeHeight`, `Length`, `ShankDiameter`, and the dimensions of its
shape as properties. Before 1.1 the shape is `ShapeName`, the tool's library entry is `File`, and
`Flutes` is 0 where nothing states it. From 1.1 they are `ShapeType` with `ShapeID`, and
`ToolBitID`.

An operation stores `StartDepth`, `FinalDepth`, `ClearanceHeight`, `SafeHeight`, and, where it
drills, `RetractHeight`, as absolute Z levels. `UseComp`, `Side`, and `Direction` of a profile place
the tool left or right of the contour along the travel. A drilling cycle is `G85` with
`feedRetractEnabled`, `G73` with `PeckEnabled` and `chipBreakEnabled`, `G83` with `PeckEnabled`,
`G82` with `DwellEnabled`, and `G81` otherwise, in this precedence. `PeckDepth` and `DwellTime` (a
float in seconds) apply where their flags are set; the application outputs no hole where a dwell is
set with a peck or with `feedRetractEnabled`. `ExtraOffset` `Drill Tip` takes the cylinder to
the final depth, and `2x Drill Tip` one tip length below that. `Disabled` names holes as
`OBJECT.SUBELEMENT`, and `Locations` is a vector list. A `Custom` is an operation with a tool and a
path whose `Gcode` is what it runs where `Source` is `Text`.

An engraving cuts the whole objects of `BaseShapes` where `Base` is empty, and a V-carving cuts
those and `Base`. A slot with an empty `Base` runs from `CustomPoint1` to `CustomPoint2`.
`LayerMode` `Single-pass` cuts one level at the final depth, whatever `StepDown` is. A profile with
a `Stepover` of 0 makes one pass, whatever `NumPasses` is. `OffsetExtra` of a profile or a helix is
the radial stock left, and `DepthOffset` of a surface or a waterline moves the pass up. A profile on
edges offsets a closed contour as it does a face's, and the model an open one lies on decides its
side.

A `Base` entry that names an axis or a plane of a sketch or of a `PartDesign::CoordinateSystem` is the
typed pick of that part of the frame; another subelement keeps its native name.
A CAM object whose `Base` is a whole-object link takes the path of the operations it links. A ramp's
`Angle` is measured from the tool axis. From 1.1 a lead stores a radius, an angle, and a style for
each end; before 1.1 it stores a length and a style for each end, and an arc's sweep is 90°. A lead's
extension lengthens its straight move. A tag dressup stores `Positions`, and `Disabled` lists the
indices of the positions that make no tag; an entry that is not a whole number leaves the operation
partial with `process.operand-not-transferred`. An array or a copy leaves its base in the operation list.

A value with an expression is bound to the values the expression names. A value that an expression
drives or names is a parameter, and so is each value that no field of its record states. An empty
text, list, or link is no value. A field whose stored value the record cannot state marks the record
unstated and charges a loss. A `Path::PropertyPath` is the content of the operation's toolpath; its
G-code is not read into motions. The toolpath is stale where the object is stored as touched. A
shallower decode reads none of this.

`Mesh::PropertyMeshKernel` contains exactly one direct `Mesh` value root. A duplicate or missing
root is malformed. That root has zero or one non-empty lowercase `file` attribute; a non-empty
attribute identifies the property's only binary side entry. A non-empty file attribute on another
direct or nested value, or a side-entry reference not named by the direct root, is malformed. A
`Mesh` value without a side entry contains inline XML mesh data and remains in the native property
record. The current typed binary record begins with the
32-bit magic `a0b0c0d0`, the 32-bit version `00010000`, and a 256-byte information field. Both
integer byte orders are accepted when the magic and version agree. Two 32-bit counts precede
ordered float32 XYZ points and facets. Each facet contains three zero-based point indices followed
by three stored neighbour indices. Six float32 bounding-box limits close the record. Counts are
bounded, point indices must resolve, coordinates and bounds must be finite, and trailing or
truncated bytes are invalid. Neighbour indices and the complete entry bytes remain native even
when only the indexed triangle mesh is projected neutrally.

Binary mesh coordinates are local to the owning object. Its `Placement` maps those coordinates
to the immediate geometric container. Parent `App::Part` and link-group placements compose from
outermost to innermost, followed by the mesh placement. An ordinary document group does not add
a geometric parent transform. The mesh payload carries no second placement matrix.

A mesh link uses its link placement, scale, array-element placement, and array-element scale in
that order. `LinkTransform=true` then includes the prototype placement; false omits that root
placement. Descendant placements of a linked geometric container remain relative to that
container. Expanded arrays take element placement from their element objects; collapsed arrays
take it from the saved placement list. Each use applies this composition once to the local
vertices. The native mesh payload remains unchanged.

`Points::PropertyPointKernel` contains exactly one direct `Points` value root. A duplicate or
missing root is malformed. Its zero or one non-empty lowercase `file` attribute identifies the
property's only side entry. A non-empty file attribute on another direct or nested value, or a
side-entry reference not named by the direct root, is malformed. The entry contains a little-endian
32-bit point count followed by ordered
float32 XYZ triples. The `Points` value carries the sixteen finite row-major transform scalars.
Neutral points are transformed once into model space and retain the owning application object and
property identity. Missing transforms mean identity; malformed transforms, non-finite
coordinates, excessive counts, truncation, and trailing bytes are rejected.

The native namespace holds an ordered `applications` census covering every declared object
exactly once. Each record retains the exact runtime type, its application-domain prefix, ordered
owned properties, ordered dependencies, and referenced side entries. A record is marked as carrying
an inert payload when it owns a Python-object property. Decoding never imports, instantiates, or
executes serialized application code. Validation derives the census again from the authoritative
object/property graph and rejects missing, duplicate, reordered, or cross-owned records.

Application preservation is independently auditable. Every
application record retains its object-data order, exact `Document.xml` span and bytes, length,
and SHA-256. Every owned property has a nested preservation record containing owner and property
identity, runtime type, typed persistence family, order, links, exact span and bytes, length,
SHA-256, inert-code classification, and complete referenced payload records. Each payload retains
its global entry identity, exact name, complete logical bytes, length, and SHA-256. Validation
reconstructs the complete preservation graph from authoritative object, property, and entry arenas
and rejects any byte, digest, ownership, ordering, link, or payload mismatch.

The native namespace holds one annotation record for each annotation, dimension, balloon, leader,
symbol, and picture object, apart from the drawing records. The record retains ordered visible text,
all model and subelement references grouped by source property, exact parameter records, and
referenced assets. Validation requires exact annotation-object coverage and resolves the annotation
relationships.

The format-neutral drawing arena holds the structure of a drawing: sheets, templates, views,
projection groups, clips, and registered records with no such meaning, which keep their runtime
type. A dimension, annotation, balloon, leader, symbol, or picture is no drawing record: it is a PMI
annotation, placed on the drawing record it lies on. A runtime type outside the registry remains in
the native object and property records and does not enter the drawing arena.

Core drawing dispatch uses exact runtime names. `TechDraw::DrawPage` is a sheet; `DrawTemplate`,
`DrawSVGTemplate`, `DrawDXFTemplate`, and `DrawParametricTemplate` are templates; `DrawProjGroup` is
a projection group; `DrawViewClip` is a clip; `DrawViewPart`, `DrawViewSpreadsheet`,
`DrawViewMulti`, `DrawBrokenView`, `DrawViewArch`, `DrawViewDraft`, `DrawProjGroupItem`,
`DrawViewSection`, `DrawComplexSection`, and `DrawViewDetail` are views. `DrawView`,
`DrawViewCollection`, `DrawHatch`, `DrawGeomHatch`, `DrawTile`, and `DrawTileWeld` are native
drawing records. `DrawViewDimension`, `DrawViewDimExtent`, and `LandmarkDimension` are dimensions;
`DrawViewAnnotation` and `DrawRichAnno` are annotations; `DrawViewBalloon` is a balloon;
`DrawLeaderLine` is a leader; `DrawViewSymbol` and `DrawWeldSymbol` are symbols; and `DrawViewImage`
is an image.
Python variants of the registered classes have the same meaning. Drawing property names and registered
value grammars provide carrier cardinality; projection does not select a carrier by source-order
precedence. A page `Template` property is one `App::PropertyLink` with at most one target. A page
`Views` property is one `App::PropertyLinkList` whose targets retain serialized order. Other runtime
types do not supply page template or page-view carriers.

Each stored property of a drawing object is stated once: by the member whose meaning it has, or
under its own name in `native_options` or `source_settings`. A property that neither can hold (a
picture stored as text, a link to another document, an expression, a Python proxy) is named in the
record's one `drawing.fact-unstated` loss. A page's `Template` is the sheet's template where it
names a template. The `Views` list of a page, a group, or a clip is its `items`, in serialized
order, each record once: views, groups, clips, and native records on a page and in a clip, views and
native records in a group. A page does not list what a group or a clip lists. The lister states the
item's `X` and `Y` as its position and its `Rotation`; a group has no rotation on its page, and a
record that no lister lists keeps the three as options. A link that a record cannot state marks it
`unstated` and is named in its loss: a listed page, a listed annotation whose own placement is not
stated, a template link to another object, an anchor the group does not list. A listed annotation
that states its placement is stated by it.

`Source`, `XSource`, and `Sources` are what a view or a group shows, in that order. A link to another
document is an external object. A local one is the one occurrence that is that object, with the path
of container occurrences that leads to it from the document, since a view draws an object where it
stands; where no occurrence is that object it is the one feature, which stands in the document. A
view draws an `App::Link` by the placement of the link alone, so in a container that the document
moves the link has no path and stands in its container's coordinates. An object that stands in other
coordinates than the rest of the view, and one whose path the records do not give, stay an
unresolved name and are named in `drawing.fact-unstated`. Every other local object is an unresolved
name, and a sub-element selection stays the name `Object.Element`. What an annotation names is its
one occurrence, product definition, or feature, in that order. `Anchor` is the group's anchor, and each other item of the group is projected
from it. `BaseView` is the view a section or a detail is derived from. A section's mark is
`SectionSymbol`, and its plane `SectionOrigin` and `SectionNormal`; a complex section cuts along a
profile and states no plane. A detail's mark is `Reference`, its radius `Radius`, and its centre
`AnchorPoint` in the base view's frame, where that point has Z equal to zero. `ScaleType`
`Page`, `Automatic`, and `Custom` are the scale of the sheet, a fit, and the record's own; a group
item's `ScaleType` is not read and is a source setting. A view or a group states its `Scale` where
that scale is in force. A `Page` scale is the page's, and a group item's the group's: the `Scale`
such a record stores is then a source setting. `XDirection` parallel to `Direction` states no axis,
stays an option, and reports `drawing.view-axis-not-transferred`. `ProjectionType` is the projection angle;
`Default` on a group is the page's. `Perspective` true makes `Focus` over the scale in force the view's
perspective distance, since the application projects the scaled shape from an eye at `Focus`;
without such a scale both properties stay under their own names. The application centres a view on
a point it computes and does not store, so a view states no model point at its origin. `CoarseView` selects the
hidden-line method. `SmoothVisible`, `SeamVisible`, `IsoVisible`, `HardHidden`, `SmoothHidden`,
`SeamHidden`, and `IsoHidden` state the edge classes the view draws, and `IsoCount` the
iso-parameter curves it draws of each face in each direction. The window of a clip is centred on the
clip's `X` and `Y` with `Width` and `Height`.

### Annotations

The PMI arena maps an exact core runtime-type registry. Notes are `App::Annotation`,
`App::AnnotationLabel`, `TechDraw::DrawViewAnnotation`, and `TechDraw::DrawRichAnno`. Dimensions are
`TechDraw::DrawViewDimension`, `TechDraw::DrawViewDimExtent`, and `TechDraw::LandmarkDimension`.
Balloons are `TechDraw::DrawViewBalloon`, leaders `TechDraw::DrawLeaderLine`, symbols
`TechDraw::DrawViewSymbol` and `TechDraw::DrawWeldSymbol`, and pictures `TechDraw::DrawViewImage`.
Python variants of the registered classes have the same meaning. Other runtime types remain
application objects. The core registry has no datum or geometric-tolerance runtime type.

`TechDraw::DrawViewSpreadsheet`, `DrawViewArch`, and `DrawViewDraft` are model views, and
`DrawViewCollection` is a native drawing record; none is an annotation. Datum and
geometric-tolerance application objects remain native application records.

A dimension object is two annotations: the dimension, with what it measures, and the presentation
that depicts it. The dimension has the object's label and the presentation its visibility. Every
other object is one presentation. Each stored property is stated once, by a member, in
`native_options`, or in `source_settings`, and a property that none can hold is named in
`drawing.fact-unstated`, as for a drawing record.

An annotation lies on what one property names: `References2D` of a dimension, `SourceView` of a
balloon, `LeaderParent` of a leader, `AnnoParent` of a rich annotation, `Leader` of a weld symbol,
and `Owner` of the others. The target is a page, a clip, a view, a group, or another annotation. A
first link that names no such target is unresolved: a link to a missing object, to an object in
another document, to a template, or to an object that is neither a drawing record nor a TechDraw
annotation. An unresolved `SourceView`, `LeaderParent`, `AnnoParent`, `Leader`, or `Owner` link
stays in `native_options`. An annotation with no link or with an unresolved link lies on the clip,
else the page, whose `Views` lists it.

A picture, a symbol, a note, or a rich annotation with no link is placed on that page or clip, and
its X/Y are a position in that frame. With an unresolved link, its X/Y were measured from a parent
that the file does not hold, and the decoder reads them in the page or clip frame. A dimension so
listed has its X/Y as its text centre in that page or clip frame, since no view anchors it; this
holds also for a dimension with only `References3D`. X/Y go into the placement position and are not
kept in `native_options`. `drawing.annotation-position-frame-assumed` (taxonomy
`decode_diagnostic`) names the frame assumption once for each such dimension, and for each such
picture, symbol, note, or rich annotation with an unresolved link, that has a position. A balloon,
a leader, or a weld symbol so listed states no position, since its coordinates are not from that
page.

`App::Annotation` and `App::AnnotationLabel` lie on no drawing record; the first is at
the model point `Position`, and the second at `BasePosition` plus `TextPosition`, the base being
where its line starts. An annotation whose parents lead to no drawing record states no placement.

`X` and `Y` are sheet millimetres from the origin of what the annotation lies on, with these
exceptions. The scale and the rotation of a view do not
apply to what lies on it: in `techdraw-distances.FCStd` a note at (10, 7) is drawn 10 mm right of and
7 mm above the centre of a view at scale 2, and of one at scale 0.5 turned by 30 degrees. A balloon's
`X` and `Y`, and a leader's, are multiplied by the view's scale, and a
leader's are also turned by the view's rotation. A weld symbol's are from its leader's attach
point from FreeCAD 1.0 on, and are unused before. They are the position of the centre of a note, a
symbol, a picture, a balloon, or a dimension's text, which is the presentation's `anchor`. What lies
on another annotation is offset along the sheet's axes, whatever that one's `Rotation`; FreeCAD
before 1.0 turns a symbol or a picture with all that lies on it about the centre of the whole, so on
a turned one it states no position. A balloon's `OriginX` and `OriginY` are its `tip` in the view frame, which FreeCAD before 1.0
draws unturned, so in a turned view they state a tip only where `ProgramVersion` is 1.0 or later. A rich annotation whose
`OriginCentered` is false states no position. An annotation on a dimension or a balloon states no
position, since it is not drawn from that label's stored position. `Rotation` turns a note, a
symbol, and a picture; the rotation of the others stays in `native_options`. A drawing object
requires both coordinates when either is present.

A leader's `WayPoints` run from its attach point with y down. `Scalable` multiplies them by the
view's scale, and `RotatesWithParent` turns them with the view. `AutoHorizontal` lays the last
segment along the sheet's x axis with its length kept. The path states the result of the three and
they are then consumed. The path is not stated where the view turns and `AutoHorizontal` is true, or
where the points are pixels: FreeCAD before 1.0 stores pixels and no `RotatesWithParent`, and the
view provider's `UseOldCoords` states them in a later file. The points and the flags then stay in
`native_options`. An annotation's property of a type that its reader does not expect states no
member, and stays an option or is named in `drawing.fact-unstated`.

`References3D` are what a dimension measures, and `References2D` where it has none: the projected
elements of a view, each by the name FreeCAD gives it (`Edge0`, `Vertex2`). An extent dimension that
names no element measures the whole view. A link that names no element and no model entity is named
in `drawing.fact-unstated`, and the dimension is `unstated`. Two references are a side each.
`MeasureType` `True` measures the model and `Projected` the view. An extent's `DirExtent` is an
integer, where 0 is the sheet's x axis and 1 its y axis.

A note's text is its lines joined by line breaks: `LabelText`, `Text`, or `AnnoText`. A line of
`Text` that contains `\x` is Python `unicode_escape` text. `AnnoText` is HTML, and the text is the
characters it shows; where that differs from the stored text, the stored text is a source setting. A
balloon's text is `Text`, and a weld symbol's `TailText`. `Font` is the family of the text style and
`TextSize` its height, the height of a capital letter. FreeCAD before 0.21 draws the text with
`TextSize` as the em, so a file that such a release wrote states no height.
A file that an annotation includes (a picture, the files of a symbol) is an asset, which the
presentation names. A file that a drawing record includes (a template's file, the pattern of a
hatch) is an asset, which the drawing names. A file that the archive does not hold, or that is
inline, is not an asset and stays with its property. A symbol's `Symbol` text
that is an SVG document, as in `techdraw-distances.FCStd`, is an `image/svg+xml` asset without a file
name, which the presentation names. Markup that is no SVG document is named in
`drawing.fact-unstated`. A text without markup, such as
`cc0_template.svg` in `techdraw_annotations.FCStd`, is a native option.

Neither a persisted TechDraw dimension nor its presentation has a scalar measurement property; the
measurement is computed from the references, so decode does not select `Value`, `Measurement`,
`Distance`, or `Angle` by name.
Each registered scalar, vector, position, or format carrier has at most one property with that name
and exactly one root value when present. Duplicate named carriers or duplicate root values are
invalid. Text-list carriers retain all ordered text values; this cardinality rule applies only to
scalar, vector, and format carriers.
Registered annotation carriers use direct value roots. `Float` and `String` are leaf roots with
only the lowercase `value` attribute. `PropertyVector` is a leaf root with only `valueX`, `valueY`,
and `valueZ`. `StringList` has only the `count` attribute and direct `String` children; `count`
equals the number of children, and each child is a leaf with only the lowercase `value` attribute.
Nested elements, unsupported or case-variant attributes, missing required attributes, and
non-whitespace text in these carrier roots are malformed; whitespace used for XML formatting is
ignored. CADIR decision: an absent optional carrier remains absent. A present malformed
registered carrier is given up as `record.unreadable`, and the record keeps its other carriers.
`X` and `Y` use `App::PropertyDistance`; historical
`App::PropertyLength` and `App::PropertyFloat` forms are accepted. `Scale` uses
`App::PropertyFloatConstraint` with the historical `App::PropertyFloat` form, and `Rotation` uses
`App::PropertyAngle` with the historical `App::PropertyFloat` form. Scalar carriers use direct
`Float` roots. The lowercase `value` attribute is mandatory and
supplies the scalar; `X`, `Y`, `Rotation`, and historical plain `App::PropertyFloat` forms have
no other scalar attributes. A `Scale` `App::PropertyFloatConstraint` root may also carry finite
`min`, `max`, and `step` constraint attributes; these do not supply the scalar. Unsupported or
case-variant attributes and a missing or non-finite `value` are malformed. A malformed scalar is given
up as the other carriers are. `Direction` and `XDirection` use
`App::PropertyVector`; captions and format strings use `App::PropertyString`; scale, measure,
dimension, and projection modes use `App::PropertyEnumeration`; and lock or perspective flags use
`App::PropertyBool`. `XSource` uses `App::PropertyXLinkList`; `Sources` uses
`App::PropertyLinkList`; and `References2D`, `References3D`, and `Source3d` use
`App::PropertyLinkSubList`. `Source` uses the registered scalar or list link-family carrier for
its runtime class, including explicit legacy link-family forms. A scalar `Source` carrier has at
most one target. Wrong runtime types and conflicting carriers are invalid. Position and rotation
values are finite, scale is positive, and a direction is finite and nonzero before neutral
transfer.
Records retain source order, exact runtime classification, role-grouped references, subelement
selectors, fallback parameters, and resolved assets. Local drawing targets resolve to neutral
drawing identities; external document/object pairs remain explicit.

Persisted empty drawing and annotation links are explicit. A target whose
native link record is present but names no document object has `is_null: true`; it is distinct
from an absent target and from an unresolved nonempty reference. Local referential validation
therefore accepts only explicitly null empty targets and continues to reject every nonempty
missing object identity.

The native namespace holds a `gui_documents` arena. A GUI archive has exactly one document
record; a headless archive has none. The record retains the GUI schema and root attributes plus
every document-level element outside `ViewProviderData` in source order. These named state records
cover the camera, unrecognized active-view data, clipping or section state, and future GUI state
without treating it as an application-object property. Each retains its exact XML span, ordered
descendant values, and display-asset references.

Logical byte accounting consumes the records emitted by each bounded parser. Exact-shape,
side-entry string-table, and side-entry element-map payloads are wholly typed after successful
framing. `Document.xml` properties and `GuiDocument.xml` state/property spans are typed while the
intervening XML syntax is structural. Each side-entry span is owned by its archive entry record.
The entry's ordered `referenced_by` relation independently retains every application property, GUI
property, or GUI state that references the bytes. Uninterpreted embedded assets remain named
opaque. These claims are sorted and rejected on overlap before the ledger is emitted; validation
then requires every logical entry to close without gaps.

The native namespace holds a deterministic `byte_coverage` report. It records physical
archive length and span count, logical entry length and span count, byte totals by the closed
`structural`, `typed`, and `named_opaque` classes, and the sorted entries containing opaque bytes.
Its `exact` flag is true only when the physical archive and every nonempty logical entry partition
from zero through the declared length with positive, contiguous, nonoverlapping spans. Validation
re-derives the report, rejects missing or unknown logical entries, validates every typed or opaque
span owner, requires structural spans to be ownerless, and rechecks retained entry lengths and
SHA-256 digests. Zero-length entries are represented by an empty partition and still counted.

A zero-byte exact-shape side entry has the typed `empty` payload
form. This is FreeCAD's persisted representation of a null or suppressed `PropertyPartShape`, not
a malformed text B-rep. Only the side entry named by the direct `Part` carrier is parsed as a
shape; element-map, placement-list, scale-list, and other side entries owned by the same property
remain in their own typed or named-opaque carrier.

The native namespace separates side-entry byte ownership from semantic references. A
logical side-entry span has its `EntryRecord` as its single owner. `EntryRecord.referenced_by` is
the ordered many-reference relation and can contain more than one property or GUI record.

The native namespace holds attachment records. Support links retain ordered object and
subelement identity separately from the map mode. The persisted resolved `Placement` and local
`AttachmentOffset` remain distinct matrices. The native `effective_frame` summary contains
`Placement × AttachmentOffset` when both are present, and the sole present matrix otherwise.
The frame of a primitive is the resolved `Placement`.
FreeCAD rejects a pitch outside [-90, 90] degrees, so an expression that gives
`AttachmentOffset.Rotation.Pitch` such a value leaves the stored rotation unchanged.
Validation checks support identity, finite matrices, and the native effective-frame rule. Each named attachment
carrier occurs at most once. `AttachmentSupport` is an `App::PropertyLinkSubList` with one
`LinkSubList` value whose zero or more `Link` children carry `obj` and `sub` attributes in order.
FreeCAD before 1.0 names the property `Support`. An object with `MapMode` can use that name in
place of `AttachmentSupport`, with the same carrier grammar or as an `App::PropertyLinkSub`
with one `LinkSub` value, which is a list of one link. A sketch of an early version has such a
link and no `MapMode`: the link names the flat face of the sketch, and the mode is `FlatFace`. An
object that has both names restores them in file order (`src/App/PropertyContainer.cpp`,
`Restore`; `src/Mod/Part/App/AttachExtension.cpp`, `extensionHandleChangedPropertyName`): a
non-dynamic legacy `Support` of type `PropertyLinkSub` or `PropertyLinkSubList` overwrites
`AttachmentSupport` only when it is non-empty (and a `PropertyLinkSub` form also sets `MapMode`
to `FlatFace`, which a later `MapMode` overwrites). A dynamic `Support` is a user property and
is ignored. When both non-dynamic properties are present and name different links, the decoder
takes the later non-empty one in file order and emits `metadata.persistence-property-repeated`
naming which property was taken and which was dropped. Primitive placement resolution applies
the same rule.
`MapMode` is an
`App::PropertyEnumeration` with one `Integer` value; its zero-based index selects, in order,
`Deactivated`, `Translate`, `ObjectXY`, `ObjectXZ`, `ObjectYZ`, `FlatFace`, `TangentPlane`,
`NormalToEdge`, `FrenetNB`, `FrenetTN`, `FrenetTB`, `Concentric`, `SectionOfRevolution`,
`ThreePointsPlane`, `ThreePointsNormal`, `Folding`, `ObjectX`, `ObjectY`, `ObjectZ`,
`AxisOfCurvature`, `Directrix1`, `Directrix2`, `Asymptote1`, `Asymptote2`, `Tangent`, `Normal`,
`Binormal`, `TangentU`, `TangentV`, `TwoPointLine`, `IntersectionLine`, `ProximityLine`,
`ObjectOrigin`, `Focus1`, `Focus2`, `OnEdge`, `CenterOfCurvature`, `CenterOfMass`,
`IntersectionPoint`, `Vertex`, `ProximityPoint1`, `ProximityPoint2`, `AxisOfInertia1`,
`AxisOfInertia2`, `AxisOfInertia3`, `InertialCS`, `FaceNormal`, `OZX`, `OZY`, `OXY`, `OXZ`,
`OYZ`, `OYX`, `ParallelPlane`, and `MidPoint`. An index outside this list is malformed. A malformed support, map mode, or offset is
given up as `record.unreadable`, and the attachment keeps its other parts.
CADIR decision: no separate neutral map-mode field is introduced. `AttachmentRecord.map_mode` is
a native record field and retains the persisted zero-based index as decimal text; the fixed names
are validation metadata, not a replacement value.
Each placement carrier is an `App::PropertyPlacement` property with at most one
`PropertyPlacement` value. Its finite position components are `Px`, `Py`, and `Pz`. When `A` is
present, finite `Ox`, `Oy`, `Oz`, and `A` are authoritative and a zero-length axis uses the
positive Z fallback; when `A` is absent, finite `Q0` through `Q3` are required and authoritative,
their Euclidean norm must be finite and positive, and the components are normalized before the
rotation matrix is formed. The non-selected representation is ignored. Duplicate carriers or
values, a zero quaternion, or a non-finite quaternion norm are malformed.

The native namespace
keeps no parsed copy of an exact-shape payload: the `entries` record of its side entry holds the
payload bytes, and a reader parses them from there. The `native_ref` of an evaluation that a shape
payload holds names the exact-shape property that references the side entry.

Sketch point, line, circle, circular-arc, ellipse, and elliptical-arc carriers transfer only when
all family-required numeric fields are present and finite. Ellipse orientation may be carried as a
major-axis angle or a two-component major-axis direction. Bounded ellipses additionally require
both parameter bounds.

Each sketch conic (circle, circular arc, ellipse, hyperbola, and parabola, full or bounded) stores
a normal `(NormalX, NormalY, NormalZ)` and `AngleXU`. `AngleXU` turns the conic's X axis about the
normal from the reference X axis that `gp_Ax2` selects for that normal. The conic's Y axis is the
normal crossed with its X axis. The reference X axis is `+X` for normal `+Z` and `-X` for normal
`-Z`. Thus the X axis has sketch angle `AngleXU` for normal `+Z` and `pi - AngleXU` for normal
`-Z`. For normal `-Z` the Y axis is clockwise from the X axis, so parameter `theta` maps to the
counterclockwise sketch parameter `-theta` from the conic's X axis, and the stored interval
`[StartAngle, EndAngle]` maps to the counterclockwise interval `[-EndAngle, -StartAngle]`. For a
circular arc, the sketch angles are `StartAngle + AngleXU` and `EndAngle + AngleXU` for normal
`+Z`, and `[pi - AngleXU - EndAngle, pi - AngleXU - StartAngle]` for normal `-Z`. For a full
circle, normal `+Z` and normal `-Z` give the same circle. The axis angle of an ellipse is
`MajorAngle` when present, else from `AngleXU`, else from the direction `(MajorAxisX, MajorAxisY)`.
The axis angle of a hyperbola is from `AngleXU` when present, else `MajorAngle`; of a parabola,
from `AngleXU` when present, else `AxisAngle`. The `gp_Ax2` reflection for normal `-Z` applies
only to `AngleXU`, the key that `GeomConic::getAngleXU` writes. No file under `corpus/` stores
`MajorAngle`, `AxisAngle`, or a two-component major-axis direction with a normal `-Z`. The decoder
reads these keys as sketch angles or directions, applies the normal only to the parameter
interval, and charges `sketch.conic-normal-assumed` naming the key when the normal is `-Z`. In
`corpus/freecad_fcstd/fixtures/sketch_conics.FCStd` the ends of the arcs of ellipse, hyperbola, and
parabola, from `AngleXU` and the bounds with normal `+Z`, are the vertices of the stored sketch shape.
No sketch under `corpus/` stores a normal `-Z`. Sketch endpoint positions 1 and 2 select the start and end of the
counterclockwise interval. An absent `AngleXU` on a circular arc is zero; an ellipse, hyperbola,
or parabola with no axis angle or direction stays a named native geometry record. An absent
normal component takes its value in the default normal `(0, 0, 1)`. A normal component that is
present and is not a finite number, or a normal that differs from `(0, 0, 1)` or `(0, 0, -1)` by
more than `1e-9` in a component, uses the sense from the sign of a finite `NormalZ`, else
`+Z`. Loss `sketch.conic-normal-assumed` names the attribute, the unreadable or off-axis case,
and the assumed sense. `FirstParameter` and `LastParameter` supply bounds when `StartAngle` and
`EndAngle` are absent. Missing radii, coordinates, orientation, or bounds leave the carrier as a
named native geometry record; the decoder does not synthesize zero coordinates or full-curve
bounds.

`BSplineCurve` stores `Degree`, `IsPeriodic`, `PolesCount`, and `KnotsCount`.
Each ordered `Pole` stores `X`, `Y`, `Z`, and `Weight`. Each ordered `Knot` stores a
distinct `Value` and a positive integer `Mult`. `PolesCount` counts poles;
`KnotsCount` counts distinct knots. Knot values are finite and strictly increase. Weights are positive
and finite. Sketch poles have zero Z. Degree `p` is positive and smaller than pole count `N`.
`IsPeriodic` is `0` for a non-periodic curve and `1` for a periodic curve.

Let `U` repeat each knot value by `Mult`, and let `S` be its length. A non-periodic
curve has `S = N + p + 1`. A clamped curve has endpoint multiplicities `p + 1`.
Its neutral knots, poles, and weights are `U` and the stored poles and weights.
A periodic curve has equal endpoint multiplicities `m`, with `1 <= m <= p`,
and `S = N + m`. Let `a` and `b` be the first and last knots, and `q = p + 1 - m`.
The neutral knot vector prepends the last `q` entries before the final `m` entries of
`U`, each minus `b - a`, and appends the first `q` entries after the initial `m`
entries of `U`, each plus `b - a`. It appends the first `q` poles and weights to
the stored poles and weights. The periodic flag stays set. The neutral domain is
`[a,b]`; the extension preserves the rational basis and its parameter values.
An internal alignment names a pole or a knot by `InternalAlignmentIndex`, from zero. A pole circle has its
center at the pole and the weight of the pole as its radius. The knot index counts the stored `Knot`
records, not their multiplicities: in `corpus/freecad_fcstd/fixtures/sketch_constraints.FCStd` the cubic
of sketch `SplineWeightRelation` stores two knots of multiplicity 4, and the point aligned to knot 1 is at
the end of the curve. The neutral role `Knot(i)` names the first entry of the neutral knot vector with the
value of that knot. CADIR decision: an index past the stored poles or knots, or an
`InternalAlignmentType` that the decoder does not know, leaves the alignment native. The native relation
keeps both numbers as the options `alignment_type` and `alignment_index`. The poles that the periodic
extension appends are not stored poles.
A declared count or multiplicity sum that disagrees with these relations is malformed.
A record with no admitted finite planar neutral representation remains native with a loss.

Constraint transfer distinguishes whole entities from endpoint and center loci. Two-locus distance
constraints remain locus-to-locus measurements rather than being reduced to a duplicate entity
list, and point-on-object retains the point locus separately from its supporting entity.
The third operand of a symmetry relation is either a whole line, which is the mirror axis, or a
vertex, which is the center of point symmetry. A vertex is a start or end position of an open
curve, the mid position of a conic, a point entity, or the root point. A line segment has no
neutral mid locus, so a relation about a line's mid position remains native. A parabola stores its vertex
in `CenterX` and `CenterY`. CADIR decision: a constraint on the mid position of a parabola states a point
at the vertex, whose role is `fcstd:parabola_vertex`, and charges `design.sketch-locus-assumed`. Refraction retains its two curve loci,
interface entity, and dimensionless index ratio. Spline weights remain dimensionless parameters,
and internal-alignment helpers retain their conic or spline family plus control-point or knot index.
Group relations retain their ordered handle and member loci. Text relations additionally decode
their JSON metadata into text, font, and height-versus-width control while retaining the original
metadata string. When a relation addresses the implicit horizontal axis, vertical axis, or root
point, that negative source operand resolves to an exact construction-only reference line or point;
no finite axis segment is synthesized. External-geometry ids begin after those two implicit axes.
They resolve to the corresponding cached external carrier while retaining the ordered object and
subelement link as its source reference. Dimension parameters keep their driving flag
and native identity. Every relation independently retains its name, metadata, solver-active,
visible, virtual-space and driving flags, orientation bits, and finite label placement. Angular
values use radians, geometric distances use model lengths, and spline-weight values are
dimensionless. Any constraint family left in the native variant emits its own attributable
blocking design-loss record.

Primitive dispatch recognizes exactly `Part::Box`, `Part::Cylinder`, `Part::Cone`, `Part::Sphere`,
`Part::Ellipsoid`, `Part::Torus`, `Part::Prism`, and `Part::Wedge`. For each of `Box`, `Cylinder`,
`Cone`, `Sphere`, `Ellipsoid`, `Torus`, `Prism`, and `Wedge`, it also recognizes exactly the
`PartDesign::<Family>`, `PartDesign::Additive<Family>`, and `PartDesign::Subtractive<Family>` names.
These objects transfer as neutral analytic-solid primitives. Lengths are canonical model lengths
and persisted degree-valued angular bounds become radians. A standalone primitive creates a new
body; additive and subtractive families explicitly join or cut. Required dimensions must be finite,
linear sizes must be positive except that one cone end radius may be zero, and latitude bounds must
be ordered. Incomplete or invalid primitive definitions remain attributable native operations.

The neutral primitive placement maps the primitive feature frame into the document model frame.
`Placement` carries the resolved object frame. In attached modes this value includes the support
frame and attachment-local `AttachmentOffset`. The offset is not multiplied into this frame again.
The design operation is typed in each mode. The feature arena admits the persisted resolved frame at
`MapMode` indices 0, 1, 2, 3, 4, and 5 (`Deactivated`, `Translate`, `ObjectXY`, `ObjectXZ`,
`ObjectYZ`, and `FlatFace`); other indices retain its operation natively and emit
`feature.primitive-placement-unresolved`. The native attachment record retains the support links,
mode, placement and offset as distinct fields. The frame of each coordinate-system group that holds
the object in turn premultiplies the member frame. A placement path requires finite rigid
placements and no cycle. Missing frames and cyclic placement paths retain the operation natively in
the feature arena and emit `feature.primitive-placement-unresolved`; no identity frame replaces a
missing placement.

Part cut, fuse, common, multi-fuse, and multi-common objects transfer as neutral Boolean combine
operations. Two-input forms retain distinct `Base` and `Tool` property identities. Multi-input
forms define link zero as the target and the remaining ordered `Shapes` links as tools without
claiming that application-object links are already neutral body ids. Non-hidden link-property
runtime families carry directed object dependencies, including dynamically added properties and
extension-owned properties. An arbitrary property name and object declaration order do not select dependencies.
The `App::PropertyLink`, `PropertyLinkList`, `PropertyLinkSub`, and `PropertyLinkSubList` families
include their child and global variants; their hidden variants retain references without creating
dependency edges. `PropertyXLink`, `PropertyXLinkSub`, `PropertyXLinkList`, and
`PropertyXLinkSubList` follow the same rule, with `PropertyXLinkSubHidden` excluded. Display-hidden
property metadata is distinct from a hidden link runtime. Runtime-owned scope also applies:
`PartDesign::SubShapeBinder` properties `Context` and `_CopiedLink` are hidden references;
`Part::AttachExtension` and `Part::AttachExtensionPython` restore `BaseAttachment` with hidden
scope, including a retained older non-hidden link runtime. Expression-engine object references
supply separate dependencies; quoted string values do not. A declared `ObjectDeps` record remains an explicit directed relation even when no
property carrier names it. Forward links have the same meaning as backward links. PartDesign body
`Group` or legacy `Model` links carry structural membership. Body child lists are not construction
inputs. A native dependency, parent, or expression graph can contain cycles.
The dependency envelope has no neutral cycle ordinal or edge-discard field.
CADIR decision: each object receives an ordinal after those of the objects that it depends on, and a
cycle opens at its first object in persisted object order. The design operation of each is typed,
and an operand of an object in a dependency cycle names its source with no resolved entity. An
object that depends on a cycle and is in none keeps its operands. The
exact ObjectDeps, parent-membership, property-link, and expression records remain
in the native graph, and each feature of an object in a dependency cycle reports blocking loss
`feature.cyclic-history`. The decoder does not choose a source-order cycle break or assign a
producer recompute order.

Design dispatch uses exact runtime names. `PartDesign::Pad`, `PartDesign::Pocket`, and
`Part::Extrusion` are extrusions; `PartDesign::Revolution`, `PartDesign::Groove`, and
`Part::Revolution` are revolutions; `PartDesign::Body` is a body container; and
`Spreadsheet::Sheet` is a spreadsheet. Substrings and vendor-qualified variants do not select
these families. A `PartDesign::Pad` or `PartDesign::Pocket` whose `Profile` names a whole
`Part::Part2DObject` or `Part::Part2DObjectPython` feature derives its extrusion normal from that
profile's `Placement` Z axis. A `Part::Compound` or `Part::Compound2` whose `Links` property is
absent or empty and that stores a `Shape` projects as a `Stored` feature.

Named design values use the exact runtime type and one direct value root owned by the property.
`App::PropertyBool` uses `Bool`; `App::PropertyEnumeration`, `App::PropertyInteger`,
`App::PropertyIntegerConstraint`, and `App::PropertyPercent` use `Integer`; `App::PropertyFloat`,
`App::PropertyFloatConstraint`, `App::PropertyPrecision`, and registered floating quantity types
use `Float`; and `App::PropertyVector`, `App::PropertyVectorDistance`,
`App::PropertyPosition`, and `App::PropertyDirection` use `PropertyVector` with finite
`valueX`, `valueY`, and `valueZ`. `App::PropertyFloatList` and `App::PropertyVectorList` use one
direct `FloatList` or `VectorList` root. A non-empty `file` names exactly one side entry; an empty
`file` names an empty list and no side entry. A named side entry begins with a little-endian `u32`
count followed by that many `f64` values or XYZ triples and has no trailing bytes; the values are
`f32` where the exact entry length matches that width.
`Part::PropertyGeometryList` and
`Sketcher::PropertyConstraintList` use one direct `GeometryList` or `ConstraintList` root; its
`count` equals the number of direct `Geometry` or `Constrain` records, and no nested or other
element records occur in the root. A nested root, duplicate root, wrong runtime type, wrong
record tag, count mismatch, unowned side entry, non-finite number, or trailing side-entry byte is
malformed for neutral design admission. A malformed scalar, vector, or side-entry carrier is not
selected; when that carrier is required, the affected operation remains native. Selector defaults
and post-processing controls have their own admission rules. Malformed sketch list framing refuses
the document.

PartDesign topology post-processing controls are optional and independent. `Refine` is one
`App::PropertyBool` property with one direct `Bool` root; an absent property means false.
`FuzzyTolerance` is one `App::PropertyFloatConstraint` property with one direct `Float` root; an
absent property means the kernel default. A finite value below zero selects automatic tolerance,
zero selects the kernel default, and a positive value selects that explicit tolerance. Repeated
property names follow the document persistence restore order. A duplicate or nested value root,
wrong runtime type, invalid boolean value, or non-finite fuzzy value is malformed for design
admission. The affected feature remains a native feature and reports blocking loss
`feature.native-kind-retained`; the malformed control is never silently discarded. Valid controls
wrap the underlying neutral operation independently, and wrapping an already native operation does
not suppress its native-kind loss.

Part and PartDesign lofts retain ordered section profiles and closed state. Part sweeps and
PartDesign additive or subtractive pipes retain the profile plus the complete native spine/path
property, including its ordered subelement selectors. Standalone sweeps distinguish surface from
solid results through their persisted solid flag; PartDesign pipes are solid and explicitly join
or cut. Cached result shapes remain outputs and do not replace these construction operands.
Profile links identify the sketch or wire feature that supplies a section. A spine link with
ordered `Edge` selectors identifies the corresponding edges of its linked shape in that order.
Face and edge selectors identify subelements of their linked shapes. A mirror source link
identifies the shape to reflect.

Loft `Ruled` and `Closed` are exact `App::PropertyBool` carriers with absent defaults `false`.
Standalone loft `Solid` is an exact `App::PropertyBool` carrier with absent default `true`;
PartDesign lofts are solid and have no selectable `Solid` carrier. PartDesign loft
`AllowMultiFace` is an exact `App::PropertyBool` carrier with absent default `false`; standalone
lofts do not own that carrier. Standalone loft `Linearize` is an exact `App::PropertyBool` carrier
with absent default `false`; `true` simplifies linear edges and planar faces into lines and planes
after loft construction. PartDesign lofts do not own `Linearize`. A present carrier with another
runtime type, without exactly one direct `Bool`, or with another value does not select a neutral
loft. A malformed standalone loft uses its cached `Shape` as `Stored` when that shape is
present; a malformed PartDesign loft remains native when no cached shape is available. When
carried, the interpolation degree limit remains explicit. CADIR decision:
`CheckCompatibility` is not a Loft carrier. A native property with that name remains in the native
property record and does not alter neutral Loft semantics.
Standalone lofts create a new result body without fabricating a Boolean relationship.

Sweeps retain the primary and additional ordered sections, primary path and tangent-edge
extension, corrected-Frenet, fixed, Frenet, auxiliary-path, or fixed-binormal orientation,
transformed, sharp, or rounded corner transition, and constant, multisection, linear, S-shaped, or
smooth-interpolation section transformation. Auxiliary orientation additionally retains its path,
tangent-edge extension, and curvilinear correspondence flag. Standalone sweep linearization and
solid-versus-sheet result remain explicit. Standalone sweep `Solid`, `Frenet`, and `Linearize` are
exact `App::PropertyBool` carriers with absent defaults `true`, `true`, and `false`. PartDesign
pipe `SpineTangent`, `AuxiliarySpineTangent`, `AuxiliaryCurvilinear`, and `AllowMultiFace` are
exact `App::PropertyBool` carriers with absent defaults `false`, `false`, `true`, and `false`;
PartDesign pipes are always solid. A present carrier with another runtime type, without exactly
one direct `Bool`, or with another value does not select a neutral sweep. Invalid enumeration
values, a zero binormal, or a missing auxiliary path leave the operation attributable and native.

PartDesign ShapeBinder and SubShapeBinder operations retain their ordered support links and
subelement selectors. A SubShapeBinder `Context` property is optional and, when present, is one
`App::PropertyXLink` carrier with at most one link target, and an optional path from the target to
the binder. The path names objects and ends in a point (`Binder.`). A duplicate `Context` carrier,
another runtime type, multiple link targets, or a subelement selector that is no such path is
malformed for this operation. An admissible carrier with an unresolved target leaves the binder
attributable and native; the decoder does not select a target by source order. The feature arena
keeps a binder whose context has a path native.

`Placement` moves the copy of a SubShapeBinder, and the design link states it in `transform`. In
two cases it does not move the copy. Below `_Version` 1, a relative binder that a group holds
computes it, and the design does not state it. Where `Relative` is false and the binder copies one
shape, it takes the place of that shape's own location, and the design states it as a native
option. An absent `_Version` is 0.

ShapeBinder `TraceSupport` is an exact `App::PropertyBool` carrier with absent value `false`.
SubShapeBinder `Fuse`, `MakeFace`, `OffsetFill`, `OffsetOpenResult`, `OffsetIntersection`,
`ClaimChildren`, `Relative`, `PartialLoad`, and `Refine` are exact `App::PropertyBool` carriers
with absent values `false`, `true`, `false`, `false`, `false`, `false`, `true`, `false`, and `true`.
`BindMode`, `BindCopyOnChange`, and `OffsetJoinType` are exact `App::PropertyEnumeration` carriers
with one direct `Integer`. `BindMode` indices `0`, `1`, and `2` mean synchronized, frozen, and
detached; `BindCopyOnChange` indices `0`, `1`, and `2` mean disabled, enabled, and mutated; and
`OffsetJoinType` indices `0`, `1`, and `2` mean arcs, tangent, and intersection. Their absent
index is `0`. `Offset` is an exact `App::PropertyFloat` carrier with one direct `Float` and absent
value `0`; a signed nonzero value creates the planar offset and activates its join, fill, open
result, and intersection controls. A zero value omits the offset construction. A present carrier
with another runtime type, without exactly one direct value, with an invalid boolean, an invalid or
non-finite offset, or an unsupported enumeration index leaves the binder attributable and native.
The offset controls are retained even when no offset is active.

The design operations keep these native options and source settings. A key is `fcstd:` and the
source property name. Case (a) is an option whose meaning is not established, and case (b) an
option with no design meaning; a named field is the typed fact a key holds while its carrier has no
place for the stored value.

| Operation | Keys in `native_options` | Keys in `source_settings`, case (b) |
| --- | --- | --- |
| Import | `FileName` (a), `format` (a): the format of its class, `step`, `iges`, or `brep` | |
| Shape binder | `TraceSupport` (a) | |
| Sub-shape binder | `Relative`, `Fuse`, `MakeFace`, `Offset`, `OffsetJoinType`, `OffsetFill`, `OffsetOpenResult`, `OffsetIntersection`, `BindCopyOnChange` (a), `Context` (a), a selection that names the object and the path, `BindMode` (a) where it is detached and has a support, and `Placement` (a) where it takes the place of a location | `ClaimChildren`, `PartialLoad` |
| Extrusion | `FaceMakerClass` (field `loops`), `InnerWireTaper` (field `draft`) | |
| Revolution, groove | `FaceMakerClass` (field `loops`), `FuseOrder` (a) | |
| Loft | `AllowMultiFace` (a) | `Linearize` |
| Pipe, sweep | `SpineTangent` (field `path`), `AllowMultiFace` (a), and where the operation is a loft `Transition` (a) | `Linearize`, `Transformation`, `Sections` |
| Helical sweep | `AllowMultiFace` (a) | `Tolerance` |
| Hole | `TaperedAngle` (field `taper`), `AllowMultiFace` (a), `CosmeticThread` (a), `CustomThreadClearance` (a), `ThreadSize` (field `size`) and `ThreadClass` and `ThreadFit` (field `class`) where the stored text is blank, and for a clearance hole `ModelThread`, `ThreadDirection`, `ThreadDepth`, `ThreadDepthType` (a) | |
| Thickness | | `Mode`, `SelfIntersection` |
| Offset of a solid or a face | `Fill` (a) | `Mode`, `SelfIntersection` |
| Offset in a plane, an unresolved operation | `Source`, `Value`, `Join`, `Intersection`, `Fill`, `Mode`, `SelfIntersection` (the operands of the offset) | |
| Cylinder, prism | `FirstAngle`, `SecondAngle` (a), where the side is not normal to the base | |
| Scale with a reflection, an unresolved operation | `Base`, `XScale`, `YScale`, `ZScale` (the operands of the scale) | |
| Ellipse | `MajorRadius`, `MinorRadius`, `Angle1`, `Angle2` (the operands of the curve) | |
| Polygon | `Nodes`, `Close` (the operands of the curve) | |
| Helix, spiral | `Style` (a), `SegmentLength` (a) | |
| Section | `Approximation` (a) | |
| Projection on a surface | `Mode`, `Height`, `Offset` (a) | |
| Face | `FaceMakerClass` (field `loops`) | |
| Datum | | `Length`, `Width`, `ResizeMode`, `MapMode` where the datum has no support |
| Sketch | | `MapMode` where the sketch has no support |
| Attachment in mode `MidPoint` | | `MapReversed` |
| Sketch constraint | `orientation`, `value`, `metadata`, `alignment`, `alignment_index` (a) | `visible`, `virtual_space`, `label_distance`, `label_position` |
| Parameter of a sketch constraint | `constraint_name` (a), where an earlier constraint of the sketch has the name | |

The other keys of a native operation are `fcstd:<property name>` in `native_options`, one for each
stored property that no field of the feature states and that an option can hold: a flag, a number,
an enumeration index, a text, a vector, a color, a list of integers or texts, and a link, which is
the list of the names of its objects. A null link is an empty list. `feature.native-value-omitted`
names each other stored property, such as a list of reals, vectors or placements, a map, a link to
another document, a placement, the state of a Python proxy, and a property whose payload is
unreadable. It does not name an identity placement, a proxy with no state, a shape, which has its
own states, and the expressions, which `parameter.binding-unheld` names where no parameter holds
them.

Part scale operations retain their source-shape selection and model-origin scale center. Uniform
mode carries one factor; anisotropic mode carries independent x, y, and z factors. Finite nonzero
negative factors remain valid reflections. Missing sources, zero factors, and non-finite factors
remain attributable native operations.

Part and PartDesign thickness operations retain removed-face selection, absolute wall thickness,
offset side, skin, pipe, or both-sides mode, arc, tangent, or intersection corner continuation,
intersection resolution, and self-intersection policy. A signed Part thickness selects its offset
side; the PartDesign reversal flag selects the same neutral meaning. Whole-shape Part offsets
retain their source, signed distance, the same mode and join laws, intersection policies, boundary
fill, and the distinction between three-dimensional and planar offset construction. Planar
both-sides mode and incomplete or zero-distance operations remain attributable and native.

Part compound operations retain the complete ordered source list as one non-Boolean topology
construction; the alternate compound persistence class has the same construction semantics.
Refine operations retain the single source whose redundant splitter boundaries are removed.
Reverse operations retain the single source whose complete topological orientation is inverted.
Part scale and whole-shape offset operations retain one source link. Two-input Part booleans use
one `Base` link and one `Tool` link. A PartDesign Boolean uses one `BaseFeature` link when that
optional carrier is populated. A compound with an empty source list, or any missing, empty, or
multiply valued single-source link, remains an attributable native operation. These operations do
not select a target by link-list order.

Sweep spine and auxiliary-spine carriers each contain one link when the corresponding path is
required. A selected extrusion or revolution face or shape termination contains one link. A
helical PartDesign operation requires its profile carrier; an absent profile remains native.

Part ruled surfaces retain two independently selected curve or wire boundaries and automatic,
forward, or second-boundary-reversed traversal. Part section operations retain their two shape
operands and whether section edges use approximation. Each operand must resolve to exactly one
persisted link; invalid orientation values and incomplete operands remain attributable native
operations.

A Part mirror of a product (§9) is a `MirrorComponents` whose seed is the occurrence of the source,
whose plane is the plane of `Base` and `Normal`, and whose result is the reflected occurrence.
Other standalone Part mirror operations retain their single source shape and the resolved model-space
plane as an origin and unit normal. When present, the native plane, face, or circle selection that
supplied that resolved plane remains attached for attribution and dependency recovery. A missing
source or zero-length normal leaves the operation attributable and native.

Parametric Part helices retain radius, pitch, height-derived revolution count, handedness, conical
angle, curve subdivision, and construction style. `LocalCoord` and `Style` are
`App::PropertyEnumeration` carriers with one direct `Integer`; index `0` means right-handed and
legacy construction, and index `1` means left-handed and corrected construction. An absent
`LocalCoord` or `Style` uses index `0`. `SegmentLength` is an
`App::PropertyQuantityConstraint` carrier with one direct `Float`; an absent Part helix value is
`0`, an absent Part spiral value is `1`, and an explicit zero means no subdivision. A positive
value is the number of turns per subdivision. A present selector with another runtime type,
without exactly one direct value, or with a non-integer or unsupported index leaves the operation
attributable and native. A present subdivision carrier with another runtime type, an invalid
number, or a negative value does the same. Planar Part spirals use the same neutral curve family
with zero axial pitch and retain radius growth per revolution and total rotations. Invalid
dimensions leave the operation attributable and native.

PartDesign additive and subtractive helices retain their profile, resolved axis, independent
pitch/height/turn/growth/angle law, handedness, reversal, tolerance, and multiple-profile-face
policy. `Mode` is an `App::PropertyEnumeration` carrier with one direct `Integer`: indices `0`
through `3` mean pitch-height-angle, pitch-turns-angle, height-turns-angle, and height-turns-growth.
An absent `Mode` means index `0`. `LeftHanded`, `Reversed`, and `AllowMultiFace` are exact
`App::PropertyBool` carriers with absent value `false`. CADIR decision: where an expression binds
`LeftHanded`, the helix takes its hand from the derived text parameter `LeftHanded.hand`, whose
expression is `if($0, "left", "right")` of the `LeftHanded` parameter. `Tolerance` is an exact
`App::PropertyFloatConstraint` carrier with one direct `Float`; its absent value is `0.1`.
`SubtractiveHelix` carries `Outside` as an exact `App::PropertyBool` with absent value `false`;
`false` selects subtraction and `true` selects intersection. Additive helices always select Join,
and their hidden `Outside` property has no operation effect. A present selector with another
runtime type, without exactly one direct value, or with an unsupported value leaves the helix
attributable and native. An absent or unresolved profile also leaves it native.

Each value that the law of a helix states is a parameter: `Pitch` and `Height` of a Part helix,
`Growth` and `Rotations` of a Part spiral, and those that `Mode` selects of `Pitch`, `Height`,
`Turns`, and `Growth` of a PartDesign helix. `Turns` and `Rotations` are plain numbers. A PartDesign
helix value that `Mode` does not select is a parameter only where an expression binds it, and so are
`SegmentLength` and `Tolerance`, which are plain numbers. The radius of a Part helix or spiral and
the cone angle are parameters in each case.

Part projection-on-surface operations retain the complete ordered source-subelement property, one
support face, normalized projection direction, all-shapes, faces-only, or edges-only result mode,
solid extrusion height, and signed surface offset. Empty sources, ambiguous support selections,
invalid modes, and zero directions leave the operation attributable and native.

PartDesign operations that carry topology post-processing retain it compositionally around the
underlying neutral operation. Redundant-boundary refinement remains independently enabled or
disabled, and fuzzy tolerance distinguishes modeling-kernel default, automatic determination, and
an explicit positive tolerance. Wrapping an attributable native operation does not suppress its
design-domain loss report.

Plain Part and PartDesign features are direct stored geometry rather than unknown parametric
operations. Their exact shape payload supplies the feature outputs when present; no replay
construction is fabricated when a stored feature is empty or frozen. A PartDesign base feature is
instead a derived-geometry operation whose input is the earlier linked feature. Its `BaseFeature`
carrier is one `App::PropertyLink` with exactly one target. Another runtime type or multiple targets
leave the feature attributable and native; duplicate named carriers are malformed. The decoder does
not select a target by source order. Application-owned feature subclasses remain in the complete
native object/property graph and are not misclassified as built-in modeling operations solely because
their type derives from a core feature class. Legacy spline, extended-feature, geometry-set, and
planar-feature containers likewise represent direct stored geometry when they carry no replay
construction. STEP, IGES, B-rep, and curve-network
import features instead retain their exact external path and source model format as replayable
import intent; an absent or empty source path leaves the feature attributable and native.

Native document, object, property, payload, ledger, product, drawing, and application identities
use canonical CADIR ids. Persisted names form percent-escaped id keys while the exact unescaped
name remains in its typed record. Child records derive their key from the owning record instead of
embedding a second id delimiter. Neutral topology and carrier ids use the shape-payload key under
their own model arena kind, so persistent references remain globally valid and collision-free.

Part construction geometry transfers as neutral history rather than relying on cached result
shapes. This includes standalone vertices, line segments, circular and elliptic angular arcs,
open or closed ordered polylines, regular polygons, bounded rectangular planes, and faces built
from ordered source shapes with an extensible face-maker class. Invalid dimensions, coincident
line endpoints, undersized point lists, and empty face sources remain attributable and native.

Part and PartDesign revolutions retain the resolved axis together with the native edge, datum, or
sketch-axis selection that supplied it. Standalone Part revolutions additionally retain
solid-versus-sheet result and the face-maker class used for solids. PartDesign revolutions retain
the compatibility ordering used when fusing the new feature with the existing body. Every
profile-based PartDesign operation—extrusion, revolution, loft, pipe, helix, and hole—retains
whether a profile containing multiple faces is accepted as one construction input.
PartDesign holes retain their profile filter, simple, counterbore, countersink, or counterdrill
cut, blind or through-all extent, flat or angled drill point, taper, and optional thread
specification. Thread depth distinguishes hole depth, an explicit blind dimension, and the DIN76
tapped runout law; thread direction distinguishes right- and left-handed construction.

PartDesign linear and polar patterns retain both uniform and explicitly spaced instance
sequences. Explicit sequences are cumulative transforms beginning at the unchanged seed; per-gap
values override defaults, while multi-value spacing patterns repeat cyclically for unspecified
gaps. A second linear direction is an ordered Cartesian-product stage with its own direction,
reversal, mode, occurrence count, and spacing sequence. CADIR decision: a list of gaps has no count,
so where one gap differs and the count has a parameter, the native option `fcstd:Occurrences` or
`fcstd:Occurrences2` of the pattern names it, `fcstd:<stage>.Occurrences` for a stage of a
MultiTransform. A `Spacings` list longer than the gaps is
cut, and a shorter one is padded with the value that selects the default. Invalid counts,
directions, and non-positive intervals leave the operation attributable and native. Axis and plane
references use one scalar `PropertyLink` or `PropertyLinkSub` carrier, including their scalar
runtime variants, with one target and at most one subelement selector. Link-list carriers,
multiple targets, and multiple selectors are not resolved by source order; required references
leave the operation native and optional references remain unresolved.

Part extrusions retain their normalized direction, custom-vector, selected-edge, or profile-normal
direction source, independent forward and reverse lengths and tapers, symmetric construction, and
solid-versus-sheet result. Solid construction additionally retains the extensible face-maker class
and mode and whether inner wires taper with or against outer wires. An absent or zero pair of
explicit lengths uses the persisted direction-vector magnitude. PartDesign pads and pockets distinguish blind,
through-all, first-intersection, last-intersection, face-selected, and shape-selected termination
independently on both sides. Midplane construction mirrors either a length or a non-length
termination, while signed blind lengths preserve the persisted side orientation. Features retain
both taper angles and offsets, whether length follows the profile normal, and whether multiple
profile faces are allowed. Direction provenance distinguishes the profile normal, an explicit
custom vector, and a selected reference axis while also retaining the normalized resolved
direction. A part extrusion with a taper of 90 degrees or more in either sense has no shape, and
neither has a pad or pocket side with a length or through all; such a taper leaves the operation
native. The taper of a pad or pocket side that ends at a face, a shape, the first or the last does
not change the shape, so 90 degrees or more there states no draft. A non-sketch planar profile supplies its profile normal from its persisted placement
frame. Reversal inverts the direction.

A body's `Group` list orders its solid features. Its first solid feature creates a new body
when it adds material and both the body's `BaseFeature` link and the feature's `BaseFeature` link
are empty. A suppressed solid feature passes on the shape of its base, so the next solid feature
has the same input solid: after suppressed first features, the first active one creates the new
body.
An absent `BaseFeature` property also denotes an empty link. Later features add to or remove from
the result of the same body. A body with a `BaseFeature` link starts from that base. These rules
apply to PartDesign pads, revolutions, primitives, lofts, pipes, and helices. Pockets, grooves,
holes, and subtractive primitives, lofts, pipes, and helices remove material. A subtractive first
solid feature with empty body and feature `BaseFeature` links has an empty input solid.

Missing required lengths
or selections and invalid directions remain attributable native operations instead of being
rewritten as zero-length or blind features.

Part and PartDesign revolutions use `Base` as the model-space axis origin and normalize `Axis`
as the axis direction. `AxisLink` or `ReferenceAxis` identifies the native axis selection.
The neutral angular coordinate is zero at the linked profile and increases by the right-hand
rule about the neutral axis direction. PartDesign `Reversed=true` negates that direction.
The positive angular magnitudes do not change sign.

Stored `Angle` and `Angle2` values use degrees. Let `A = Angle*pi/180` and
`B = Angle2*pi/180`. Neutral angular extents and endpoints use radians.
PartDesign `Type=0` uses `A`. With `Midplane=false`, the side starts at zero and ends at `A`.
With `Midplane=true`, the sides start at zero and end at `A/2` and `-A/2`; the symmetric
extent stores the total angle `A`. `Type=4` uses two independent sides: the first starts at
zero and ends at `A`; the second starts at zero and ends at `-B`.
These signed endpoints use the neutral axis after reversal. Part `Symmetric` uses the same
symmetric total-angle convention. Neutral fixed angular magnitudes are strictly positive and
at most one turn. The sum of two fixed side magnitudes is at most one turn.

Revolution `Type=1` selects last-intersection termination; Groove `Type=1` selects through-all
termination. `Type=2` selects first-intersection termination, and `Type=3` selects the face in
`UpToFace`. These terminations have no fixed angular endpoint.
Standalone Part revolutions create a new body, PartDesign revolutions join, and grooves cut,
subject to the first-feature rule of the extrusion section.

Part and PartDesign fillets distinguish an explicit edge selection from the persisted all-edges
mode and require finite positive radii. Chamfers retain equal-distance,
two-distance, and distance-angle dimensions plus the persisted reference-side reversal. Their
linear dimensions must be finite and positive, and their angle must lie strictly between zero and
180 degrees. An absent selection or invalid dimensional law remains an attributable native
operation rather than an unresolved neutral dress-up feature.

## 12. Semantic validation

A restored object graph, a saved geometry cache, and a recomputed design are separate semantic
states. A successful document open does not imply that each property-owned payload restored.
Geometry equivalence preserves each owning object's shape nullness, shape validity, solid, shell,
face, wire, edge, and vertex counts, volume, area, length, bounds, and placement. Mesh equivalence
preserves ordered vertices and facets together with the owning placement. Point equivalence
preserves ordered coordinates and the persisted transform. Object identities, runtime types,
dependencies, and declarative parameter values remain independent of these cached results.

A native recompute returns the number of recomputed objects; zero does not denote an error.
Recompute success also requires the participating objects to have no invalid or error state.
A parameter edit changes the declarative value independently of the saved geometry cache. Full
recomputation evaluates the edited design before a comparison of its resulting geometry. An
unchanged cached-result comparison precedes recomputation so reconstruction does not hide a lost
payload.

Appearance ownership associates each view-provider binding with the exact-shape property of its
source object. Whole-body appearance, per-face overrides, per-edge line styles, and per-vertex
point styles have distinct targets. Each target resolves in its own topology arena; a declared
override also retains its precedence over the whole-object appearance. An appearance asset's
presence alone does not establish that target or precedence association.

### Neutral drawing sheets, curves, and dimensions

A template's `PageResult` property, whose type is `App::PropertyFileIncluded`,
identifies its embedded SVG through a `FileIncluded` file attribute. If
`PageResult` is absent, the `Template` property of that type can identify the
embedded SVG. A property of another type does not. External file paths do not
select archive members.
The SVG root is an `svg` element in the namespace `http://www.w3.org/2000/svg`.
Its `width` and `height` attributes give sheet size. Each attribute has
a positive finite decimal number and an explicit, case-sensitive unit suffix.
Leading and trailing whitespace and whitespace before the suffix are permitted.
The admitted suffixes and millimetre factors are `mm` = 1, `cm` = 10,
`in` = 25.4, `pt` = 25.4/72, `pc` = 25.4/6, and `px` = 25.4/96.
A root in another namespace, a unitless number, a percentage, an unknown suffix,
a nonpositive number, or a nonfinite number has no neutral sheet size.
`viewBox` does not supply physical dimensions.
A `drawing.sheet-not-transferred` loss identifies an SVG carrier without an
admitted size. `EditableTexts`, an `App::PropertyMap`, contains a counted `Map`
of `Item` elements. Each `key` names a title-block field and each `value` gives
its text. Neutral sheet fields retain this order and `value=""` as empty text; names must be
nonblank and unique. An `Item` with no `value` attribute is omitted with a
`drawing.title-block-not-transferred` loss that names the property and the text's name.
A later `Item` of that name with a `value` attribute can supply the field.
A blank or repeated field name has the same loss, and the first admitted field of a name stays.
A sheet obtains its size through its template. A template with no admitted SVG size has
the size its `Width` and `Height` state; where both state one and they differ, the properties are
source settings.

Neutral view curves use a two-dimensional Cartesian frame with origin at the
view origin, positive X to the right, and positive Y up. Coordinates are
millimetres before view scale and rotation. Curve order follows property and
record order. Each curve states its hidden-line class (`visible` or `hidden`) and
its source class (`cosmetic` or `center_line`).
The optional `displayed` flag retains presentation visibility separately.
Neutral geometry admits lines, circles, and circular arcs. An arc has a center,
positive radius, and distinct start, middle, and end points. The middle point
selects the sweep from start to end. Each point must lie on the circle within
relative radial error 1e-9. All curve coordinates must be finite.

`CosmeticEdgeList` records supply cosmetic curves. Neutral transfer admits
`ExtractType` 0, matching `GeometryType` and `GeomType`, `Source` 1, and
`Reversed` false. `HLRVisible` selects the hidden-line class and `Visible`
selects `displayed`. Geometry type 7 supplies a line only when `Points` has
exactly two points. Geometry type 1 supplies a circle from `Center` and a
positive `Radius`. The Y of `Points` and of a circle's `Center` runs down, so
the view frame has its negative. Geometry type 2 supplies an arc from `Center`,
`Radius`, `Start`, `Middle`, and `End`, whose Y runs up. `Middle` selects the sweep.
An arc record has `Source` 0. The coordinates are
before the view's scale, as in `techdraw-cosmetic.FCStd`.
All selected points must have Z equal to zero. Other forms
retain their native records and emit `drawing.cosmetic-edge-not-transferred`.

`CenterLineList` uses source class `center_line` and `Source` 2. Neutral transfer
admits a type-7 line with `Mode` and `Type` each in 0 through 2. The Y of `Start` and
`End` runs up, and they equal the two stored branch points, whose Y runs down.
Other curve gates are the cosmetic-edge gates. The stored line is without its
adjustment, whatever the adjustment fields hold. The drawn line, which is the
neutral curve, has these changes in the view frame:

- It is turned about its middle by `Rotate` degrees, counterclockwise.
- It is moved by `HShift` along X and by `VShift` along Y, before the view's scale.
- Each end moves outward by `Extend`, a length on the sheet: the view frame has
  `Extend` over the scale in force.
- `Flip` swaps the ends of a line through two vertices (`Type` 2), and `Extend` then
  moves each end inward. A line of faces or edges does not depend on `Flip`. FreeCAD
  changes the stored `Flip` of every line when it opens and saves a document.

A line with an `Extend` other than zero where no scale is in force, and a line that its
`Extend` leaves no length, are not transferred. Other forms emit `drawing.center-line-not-transferred`. Cosmetic vertices remain
native and emit `drawing.cosmetic-vertex-not-transferred` per record. Geometry
format overrides remain native and emit `drawing.geometry-format-not-transferred`
per record. Each of these losses names the record by its index in its list. Empty lists emit no
loss.

A view states the fields of these records that no member holds in `native_options`, one list for
each field, under the property name and the field name: `fcstd:CosmeticEdges.Weight` holds the
`Weight` of each `CosmeticEdge`. The entries follow record order. The fields are `Style`, `Weight`,
`Color`, and the line number of each edge, center line, and geometry format; the adjustment fields,
`Mode`, `Type`, and the reference lists of a center line; `GeomIndex` and `Visible` of a geometry
format; and `Point`, `PermaPoint`, `HLRVisible`, `IsCenter`, `LinkGeom`, `Color`, `Size`, `Style`,
`Visible`, and `Tag` of a cosmetic vertex. A record that lacks a field that another record stores has
the empty text there. A value that does not read, a number that is not finite included, is its
stored text. No field that no record stores is listed. The remaining fields stay in the native
record. A model view stores its model references
and view parameters, without projected hidden-line edges. Source B-rep edges and selected dimension caches are not complete projected
visible/hidden edge collections.

A dimension's `Type` property contains an `Integer` selector. A `CustomEnumList`, when present,
supplies ordered `Enum` labels indexed from zero by that selector. Without one, the labels are
`Distance`, `DistanceX`, `DistanceY`, `DistanceZ`, `Radius`, `Diameter`, `Angle`, `Angle3Pt`, and
`Area`, and a dimension that stores no `Type` has the first. `Distance`, `DistanceX`, and
`DistanceY` are linear dimensions; the second and third, measured in a view, are along the sheet's x
and y axes. `Angle` and `Angle3Pt` are angular, and `UseActualArea` true leaves the holes out of an
`Area`. An extent dimension is an `Extent` along the axis `DirExtent` selects. `DistanceZ` and
another selection are `Other`, by the name with the prefix `fcstd:`.

`FormatSpec` is the presentation's number format where its specifier reads, and its text where
`Arbitrary` is true. A specifier of another conversion stays in `native_options`. `ShowUnits` is the
format's `unit_shown`. `Inverted` selects the larger angle of an angular dimension, whose nominal
is then the rest of the turn, and shows the negative of another dimension's value. `AngleOverride` true makes `LineAngle` and `ExtensionAngle`
the line directions.

`TheoreticalExact` true is a basic dimension. `OverTolerance` and `UnderTolerance` are
`App::PropertyQuantityConstraint` properties with direct `Float` values, or
`App::PropertyQuantity` or `App::PropertyFloat` in older releases, in millimetres, or degrees for an angle. They are the tolerance's deviations where `ArbitraryTolerances` and `TheoreticalExact`
are not true and the upper exceeds the lower; a deviation that is not stored is zero. `EqualTolerance`
true makes the lower deviation the negative of `OverTolerance`. Nonzero values that the tolerance
does not state stay in `native_options`, with `FormatSpecOverTolerance` and
`FormatSpecUnderTolerance` where `ArbitraryTolerances` is true.

`SavedGeometry` is a `Part::PropertyTopoShapeList` with ordered `TopoShape` file
references. An empty saved shape with `TShapes 0` and null root `*` supplies no
measurement. A saved shape is a reference cache, not an authoritative measurement. Its
reference geometry must agree with the current source topology before it gives
an exact value. Format text and arbitrary property names do not give measurements.

### Template geometry and positioned text

A template's `geometry` contains physical template geometry. Its coordinates
are sheet millimetres, X right and Y up. A view's `curves` are in the view frame.
Template curves reuse the line, circle, and three-point arc geometry types. They
have no hidden-line or view-source classification. Each template states
its size; pages link to that template.

The normalized SVG viewport has explicit `width` and `height` with the same unit
suffixes as the sheet size, converted to millimetres, and a
`viewBox="0 0 width height"` in those millimetres. A view box within 1e-9 mm of
the converted width and height is that viewport. Coordinates are `(svg_x, height-svg_y)`.
Ordered line segments represent `rect` without corner radii, `line`, `polyline`,
and `polygon`. A closed chain includes its last-to-first segment. `circle`
represents a complete circle. A path contains M/m, L/l, H/h, V/v, Z/z, and
circular A/a segments. Path numbers have whitespace or comma separators;
command letters can touch numbers. Exponent notation is outside this grammar.
Circular arcs have equal positive radii, binary large-arc and sweep flags,
distinct endpoints, and a chord no longer than the diameter. Their middle
point selects the stored sweep after reflection into the page frame.

Groups have no inherited presentation or transform. Root presentation overrides,
transforms, CSS, elliptical arcs, other path commands, and positioned text spans
are outside the normalized grammar. Stylesheets and scripts can change peer
geometry and prevent static normalization of the whole template.

Text has explicit X/Y baseline coordinates. A `font-size` in viewport units gives
the positive em height in millimetres; an absent `font-size` uses the user agent's
medium size. Plain text and unpositioned `tspan` children form one
string. Each `EditableTexts` key replaces the content of a `text` element whose
`freecad:editable` attribute equals that key. The attribute namespace is
`http://www.freecadweb.org/wiki/index.php?title=Svg_Namespace`. Replacement text
keeps its baseline and em height. An editable element requires a matching key. Such a text
names the key as its `field`, so its baseline is the place of that title-block field. A
`drawing.template-not-transferred` loss of an editable text names its key.
Stroke, fill, and remaining font appearance are separate from these primitives.

### Orthographic view placement

For `TechDraw::DrawViewPart`, `Direction` points from the model toward the viewer.
Let `n` be its unit vector. Remove the component of `XDirection` parallel to `n`
and normalize the result to obtain the rightward basis `u`. The upward basis is
`v = n cross u`. For model point `p`, the uncentred projection is
`r = (dot(p,u), dot(p,v))`. Let `c` be the centre of the axis-aligned bounds of the
unrotated projected geometry. With `theta = rotation_degrees`, page position is
`position + scale * R(theta) * (r-c)`, where `R` is a counterclockwise 2D rotation.
Centring precedes rotation. The final rotated bounds need not be centred at
`position`. For a view placed directly on a page, X/Y are page millimetres. Scale is dimensionless. `XDirection`
supplies `View.x_direction`, a finite nonzero model-space vector.

`DrawProjGroup` X/Y is a page origin. A `DrawProjGroupItem` X/Y pair is an offset
from that origin in page millimetres. Add the group position once to obtain the
child page origin. The group's scale is the item's, and the item's stored Scale
repeats it. The group's ordered `Views` relationship identifies
its children. A clip member has coordinates relative to the clip, whose window is
centred on the clip's origin. The group and the clip state these positions.
Section and Detail X/Y pairs placed directly on a page
are page positions independent of BaseView. Perspective and section/detail construction
have additional controls.

### Exact saved reference measurements

An exact reference measurement has `MeasureType=1` (projected) without a custom
enumeration list, and local `References2D` entries that all target one `DrawViewPart` with stored false `Perspective`. Distance, radius, diameter, and
the admitted right angle do not depend on the view's Rotation. Horizontal and vertical distance are
along the axes of the sheet, so the saved vector is turned by Rotation first. Each saved shape has one
root. For an `Edge` reference it is an edge with no degeneration and one located-at-zero 3D curve
representation with its trim interval, and for a `Vertex` reference a vertex. The location of the root
applies to the saved coordinates: in a turned view, `techdraw-distances.FCStd` saves an edge in the
turned frame with the location that turns it back. The root of a radius, a diameter, or an angle must
have the identity location. The reference subelement count equals
the saved curve count.

The current source projection consists of trimmed lines and full circles
parallel to the view plane. Its edges have the same source-object ownership as
the view's local Source targets. Body placements are absent. Curve translations
apply before projection; other curve placements are outside this form. Edge
carriers and the finite projected envelope are complete. Referenced faces are
planar or axial cylinders whose axes are parallel to Direction. Other surfaces
need silhouette bounds. The unrotated projected bounds give the view centre,
with Y negated for the cache frame. Source line endpoints are stored edge vertex
positions. Each saved line's endpoints, or circle's centre and radius, equals a
current projected source primitive exactly. Each saved vertex is an end of a projected line or the
centre of a projected circle. A cache that disagrees with that
source does not establish a current measurement.

One planar line gives distance, absolute X distance, or absolute Y distance
from its trimmed endpoints. A distance with two references measures between two points:

- two vertices are the points;
- a vertex and an edge give the vertex and its foot on the unbounded line of the edge, also where the
  foot is outside the edge;
- two edges give their nearest points, each within its edge. Two edges that touch have distance zero.

`DistanceX` and `DistanceY` are the parts of the same connection along the sheet's axes. The points are
in the order of the references. `techdraw-distances.FCStd` has each case in an upright and in a turned
view. Two edges that cross are outside this form.

One planar circle gives radius or twice radius.
Two perpendicular planar line directions with a positive first-cross-second
component in the saved XY frame give a 90-degree angle. The value is the dimension's nominal, a
derived field.

Saved reference coordinates are centred and unscaled, with Y down. They are the view frame with y
turned over, and the presentation's `anchors` are in that frame: a line's trimmed endpoints, the
centre of a radius and its positive reference-axis point, and the opposite points of a diameter on
that axis. A distance with two references has the two points it measures between. It has no anchors
where the points are one, or where other points of the two edges are as near, as between parallel edges
that face each other. Circular anchors require the full-circle interval `[0,2*pi]`. Angles have no point
anchors. A presentation that is on no view states no anchors. These are reference points, not
dimension-line endpoints.

### Physical annotation text

A TechDraw annotation's `TextSize` has physical millimetre units with the
`App::PropertyLength` carrier. A positive value gives `text_style.height`, the
height of a capital letter, where `ProgramVersion` is not before 0.21.
Its `App::PropertyFont` `Font` string gives `text_style.font_family` with that
height. GUI point and pixel sizes are distinct from the physical height.

## 13. Codec digests

The `SourceFidelity.codec_digests` of a `Full` FCStd decode (CADIR §3.1, Rule B) holds one SHA-256 digest. It covers the records outside the `entries`, `extensions`, `objects`, and `properties` native arenas, whose content the archive entries store directly.

| Key | Records |
| --- | --- |
| `fcstd_uncarried_local_sha256` | Every neutral record, the source metadata, and every native record outside the `entries`, `extensions`, `objects`, and `properties` arenas, without `scope`. |

The digest shows no edit of a record in those four arenas, so a document that agrees with it can still have been edited. Only an unedited document (CADIR §3.1, Rule B) is written as its source file.

A design decode that keeps the native records also retains the framing of the archive as `fcstd:file:archive-framing#0`: the ZIP records, the bytes between them, and each member that no other record holds as the archive stores it, in file order. The stream of that record is `archive-framing`. An `entries` record holds a member that the decoder reads, and the retained record of a given-up part holds the stored bytes of a given-up member. The writer puts the source file together from the framing and these records along the `physical_ledger` spans. It writes that file only where the spans divide it without a gap or an overlap, each member is used once, the framing is used up, and the SHA-256 of the file is `decode_digest`. It patches otherwise.

## 14. Given-up parts and strict floors

The decoder gives up a part (CADIR §3.3) in these cases:

| Part kind | Bytes | Cause |
|---|---|---|
| `archive-entry` | An archive member whose frame or compressed stream breaks the ZIP rules. | `record.unreadable` |
| `archive-entry` | An encrypted archive member, a member of a compression method that the decoder does not read, or a member that a decode limit cuts. | `record.undecoded` |
| `property-element` | The `Document.xml` property XML of a shape property whose element map breaks the element-map grammar of §7 or names a missing record. | `record.unreadable` |
| `property-element` | The `Document.xml` property XML of a shape property whose element map has a count past the decoder's bound, or whose side entry has a `BeginElementMap` version other than `v1`. | `record.undecoded` |
| `archive-entry` | `GuiDocument.xml`, when it is not UTF-8 XML, or when a schema-1 document breaks the GUI grammar of §11. | `record.unreadable` |
| `archive-entry` | `GuiDocument.xml`, when a tag holds more attributes or the text declares more namespace prefixes than the decoder's XML reader admits, when it holds a TechDraw geometry type or a material-list version that the decoder does not read, or when a document of another schema does not read with the schema-1 vocabulary. | `record.undecoded` |

The decoder also gives up one exact shape, and keeps the rest of the document, when its
`Part` carrier or its B-rep payload breaks the grammar or does not transfer: an unsupported
or unsolved curve or surface, or a malformed record. The loss is `record.unreadable`, or
`record.undecoded` for a form that the decoder does not decode, and it names the property.
The shape states no body, curve or surface. Its native property and entry records stay. A
resource limit refuses the document.

These codes carry strict floor Warning (CADIR §3.2). Each records input that breaks a stated
rule, and the decoder reads past it:

- `fcstd/metadata.persistence-count-noncanonical`: a `Document.xml` count that differs from the
  records it counts (§2). An absent optional `TransientCount` is a stated form and records no loss.
- `fcstd/metadata.program-version-noncanonical` and `fcstd/metadata.file-version-noncanonical`: a
  root version attribute that breaks the grammar of §2 and §3.
- `fcstd/metadata.persistence-side-entry-unresolved`: a property names an optional side entry that
  the archive directory does not list. A side entry that the decoder gives up records no such loss;
  its give-up states the loss.
- `fcstd/container.directory-recovered`: the ZIP central directory does not read. The decoder reads
  the members from their local headers.
- `fcstd/element-map.string-reference-dangling`: a shape's `HasherIndex` names no document string
  table, or a mapped name names a persistent string id that its string table does not hold (§7).

No other FreeCAD code carries a strict floor.

## 15. Writer

The schema-4 target constructs a new document when the input has no retained FCStd
archive graph, when a geometry-depth decode holds bodies, or when an input of a schema-4
document has an edit after its decode that the retained-document path does not write
and construction holds the complete input: its design history or, without one, each of its
bodies. Construction uses the
parametric path when the input carries design history that the path admits, and topology
synthesis otherwise. The format of the source has no part in this choice.

Parametric construction compiles a resolved design history into `PartDesign::Body`
objects (each with an `App::Origin`, `Group`, `Tip`, and `<ObjectDeps>`),
`Sketcher::SketchObject` profiles, `PartDesign::Pad` and `PartDesign::Pocket` features,
and a `Spreadsheet::Sheet` (`Parameters`) with `ExpressionEngine` entries for
non-literal parameter references. Admission requires one resolved product definition
and one ordered scope with no occurrences, assemblies, configurations, suppression,
rollback, unstated history, or unproduced bodies; XY-plane sketches with one simple closed loop of
lines or circles and consistent construction geometry; and one-sided, positive, blind, profile-normal
solid `NewBody` pads or single-resolved-target `Cut` pockets. Where one feature is outside
these admission limits, the writer takes the first usable state that the document stores at
or after that feature, provided that the state is one solid body whose face boundaries close in the parameters of their surfaces and that
the features behind it are within the limits. A `Part::Feature` named `StoredGeometry` holds
the shape of the state. The `BaseFeature` of the `PartDesign::Body` links to it, a
`PartDesign::FeatureBase` is the first member of the Body, and the later features build on
that member. `fcstd/writer.history-frozen` names the features that the shape replaces and
the reason. Without such a state, and where the design history as a whole is outside the
limits, topology synthesis writes the bodies and the product structure, and
`fcstd/writer.history-omitted` states that the file holds no history and why.
An edited input with a retained archive graph does not take this fallback.
`export:evaluation.stale` names each stale or failed current state whose bodies are
written. In the B-rep text, an empty line follows the record of a face without a
triangulation, because Open CASCADE reads that line in the search for one. Each `App::Part`
has an `App::Origin`, without which FreeCAD cannot recompute it. Topology synthesis leaves
out each face whose surface, boundary, or edge curve has no B-rep text form, each subdivision cage
of a shell, and each body of which no member remains. A wire edge and a free vertex of a shell
stand in the compound of their body. `fcstd/writer.record-omitted` names the record and the
reason. The region of an omitted face is written as a compound of shells, not as a solid;
`export:face.partial` and `export:solid.partial` name partial topology, which is written in
the same form. A document written with no body charges `export:output.empty`. The write is
refused where the history is malformed, also when it is outside the admission limits: a
repeated identity or container member, or a member, owner, sketch or parameter that a record
names and the document does not hold. For a
single-sketch history whose unread support has an identity frame and no plane
modifiers, the writer assumes the origin XY plane and reports
`fcstd/writer.plane-assumed`. A sketch profile is closed loops of lines, arcs and circles. A
loop inside another one is a hole, and a loop inside a hole is refused. Only a cut takes a
profile of several separate areas. A sketch whose plane states a frame and no input attaches
to the origin XY plane with that frame as its offset. An infinite sketch line becomes a construction line segment
of 100 mm about its stated point, and `fcstd/writer.line-length-assumed` names it.
A sketch relation without a FreeCAD form does not end the admission: the sketch is written without
the relation, and `fcstd/writer.record-omitted` names it with the reason. Such relations are a
distance along a stated direction, a Euclidean distance that is not positive, a relation of an
element with itself, an orientation of a frame axis, an equality of more than two members, and each
relation kind that has no constraint type.
Omitted metadata fields in the represented design arenas
(`scopes`, `containers`, `spreadsheets`, `parameters`, `features`, `sketches`,
`sketch_entities`, and `sketch_constraints`) are reported with
`fcstd/writer.record-omitted`; unrepresented arenas are reported through the export
arena vocabulary, and native records from other formats are reported through native
dispositions.

A parameter becomes one spreadsheet cell with its expression as the formula. Arithmetic,
comparisons, conditions, and every CADIR function have a FreeCAD form. `ln` becomes `log`, and `if`
becomes `?:`. FreeCAD reads a choice as a condition only where it is an operand of a comparison, so
`and`, `or`, `not`, and a Boolean constant become a nested choice of 1 and 0 that is compared with 1.
`sign(x)` becomes `(x > -(x)) ? 1 : ((x < -(x)) ? -1 : 0)`, and `mod(a, b)` becomes
`a - trunc(a / b) * b`, since the `mod` of FreeCAD divides the units; an operand of either whose text
is longer than 4096 bytes has no FreeCAD form. A number keeps its source unit: `grad`, `arcmin`, and
`arcsec` become `gon`, `M`, and `AS`, and a revolution becomes 360 `deg`. The tolerance, the display
override, and the native options of a parameter have no cell form, and `fcstd/writer.record-omitted`
names them.
A parameter whose expression has no FreeCAD form, such as a source expression that is not
translated, becomes a cell with its stored value, and `export:parameter.flattened` names the
parameter and the reason. A driven parameter becomes a cell with its stored value, and the sketch
dimension that states it becomes a reference constraint (`IsDriving="0"`) without an expression.
Of a cycle of references, the parameter that closes it becomes a cell with its stored value, and
`export:dependency.cycle-broken` names it. A parameter with neither a FreeCAD form nor a stored
value, one whose expression has no value of its quantity, and one that is no numeric quantity have
no cell, and `export:parameter.flattened` names them. A formula that reads such a parameter becomes
the stored value of its own parameter. A sketch dimension that takes its value from a parameter
without a cell is left out, and a feature length that does puts the design history outside the
admission limits.

Topology synthesis applies when the input has no design history, or a history that the
parametric path does not admit. Each supported body
becomes a `Part::Feature`. Its `Shape` property requests a text B-rep member. Body
placement is stored in the root shape location and the `Placement` property. Product
definitions become `App::Part` containers. The `App::Part` of a definition stands in the `Group`
of the assembly that holds the first written occurrence of the definition, with the placement of
that occurrence in `Placement`. Each further occurrence becomes an `App::Link` with
`LinkedObject`, and with the transform of the occurrence in both `Placement` and `LinkPlacement`.
FreeCAD draws the link at `Placement` (`Gui/ViewProviderDragger.cpp`, `updateData`) and computes
its shape at `LinkPlacement` (`App/Link.cpp`). It copies one to the other when a user changes one,
but not when it opens a file, so a link that stores only `LinkPlacement` is drawn at the origin of
its assembly. `LinkTransform` is false by default, so that the link does not follow the `Placement`
of the part. The STEP import of FreeCAD also keeps the first use as the object and makes each
further use an `App::Link`, but only with the setting `UseLinkGroup`, which is off by default, and
with `App::LinkGroup` in place of `App::Part` (`Mod/Import/App/ImportOCAF2.cpp`, 26.3). Its default
form is `App::Part` groups that hold a separate feature for each use (`ImportOCAF.cpp`). An
`App::Part` that a link names is an object of the document in its own right, so a part that is
stored apart from the occurrences is one more component at the origin. The part keeps the name of
the definition, and takes the name of the occurrence only where the definition has none. A
definition that no written occurrence places stands at the top of the document, and
`export:definition.placed` names it, unless its document was not read, because its part is then
empty.
Each `App::Part` has its `App::Origin` with the three axes, the three planes and the origin
point, because `FreeCAD` refuses to recompute a part without an origin.
`GuiDocument.xml` stores body RGB color, transparency, and visibility, and the visibility of
each `App::Part` and `App::Link`: FreeCAD 1.0 and 1.1 hide an object that has no view provider in
that member (`Gui/ViewProviderDocumentObject.cpp`, `startRestoring`). RGB channels have eight-bit
precision; transparency is a percentage.

Topology synthesis supports analytic surfaces, circular cones, and NURBS surfaces. A periodic
NURBS surface is written open over one period that starts at the low corner of its face. The
corner is the lowest parameter of the whole boundary, not of its vertices. A boundary longer than one
period leaves out its face. A
surface whose normal is reversed turns the orientation of the face. Edge carriers support lines,
conics, and NURBS curves; every other solved curve is written as its NURBS form over the edge
interval. An edge without a curve takes it from the parameter curves or the surfaces of its faces,
and `fcstd/geometry.edge-pcurve-agreement-sampled` and
`fcstd/geometry.edge-pcurve-sampled-to-bspline` name each edge whose curve rests on samples. Where
the interval of an edge is absent, the writer derives it from the positions of the end vertices. The
edge runs from its start vertex to its end vertex in the parameter direction of the curve. Each
vertex must lie on the curve within the larger of the edge and vertex tolerances. A closed circle or
ellipse without a vertex on it uses a full turn. `fcstd/writer.interval-assumed` names each such
interval. The text writes each real number in the shortest form that reads back to the same value,
with an exponent below magnitude `1e-5`, because the OCCT reader refuses long decimal tokens. An unsupported
carrier omits the affected face with `fcstd/writer.record-omitted`. The same code names unwritten
topology and geometry, product fields, face display fields, and reduced color precision.

OCCT admits no inner knot of a multiplicity above the degree and no end knot of a multiplicity above
`degree + 1`, and one such spline makes the whole shape unreadable. A CADIR spline can join two arcs
with a multiplicity of `degree + 1` or more. When the two poles at the join agree within the
`1e-7` tolerance of a vertex, the writer states multiplicity `degree` and one pole. Two such poles
with weights in one ratio scale the weights of all poles after the join by that ratio. The writer
leaves out the poles that belong to no span. A join between two different poles is a jump.
`fcstd/writer.record-omitted` names the face that a jump, or a weight that is not positive, leaves
out.

A FreeCAD placement is a rotation and a translation, and FreeCAD reads a scaled, mirrored, or sheared
shape location as an invalid shape. The writer applies such a body placement to the geometry of the
body. A body whose geometry has no form under its placement is left out.

The export places each body once for each instance in the current state of the product. An occurrence
that states no placement stands at the origin of its owner, and `fcstd/writer.placement-assumed` names
it. `fcstd/writer.record-omitted` names a part of the current state that does not resolve.

FreeCAD computes no parameter curves when it reads a text B-rep. A curved face whose edges have none
has no area and no closed boundary there. The writer states a parameter curve for each use of an
edge by a curved face: the stated parameter curve of the use or, on a plane, cylinder, cone, sphere,
or torus, the line in the parameters that maps onto the edge. Where no such line stays within the
edge tolerance, the writer traces a cubic parameter curve. Its distance from the edge is at most the
linear tolerance of the document, apart from the distance of the edge from its surface. An edge that
goes through a pole between its ends, or that is more than `0.01` mm from its surface, gets no such
curve. The `v` parameter of a cone is the
distance along its generator in the text form and the distance along its axis in CADIR. A boundary
that goes through a pole gets an edge without length there: a degenerated edge record with one
parameter curve and two equal vertices. A face whose boundary goes around the surface gets a seam
edge between vertices on one meridian, with the two parameter curves of its two uses in one record.
`fcstd/writer.record-omitted` names each face whose boundary does not close in the parameters of its
surface; the face is written with its edges and without parameter curves.

OCCT takes a wire for open where a vertex or an edge is farther from its curves and surfaces than its
tolerance. The writer measures the gap between each vertex and the ends of its edges, between each
vertex or edge and the surfaces of its faces, and between an edge that ends beside a pole and that
pole. A gap above half the linear tolerance and up to `0.01` mm widens a smaller tolerance to 1.5
times the gap plus the linear tolerance. The tolerance of a vertex is no less than that of its edges.
`fcstd/writer.tolerance-widened` names each tolerance of the source that the writer replaces, and
counts the vertices and edges without one. A wider gap keeps its tolerance.

The export arena vocabulary reports omitted features, PMI, materials, drawings, and other
unrepresented arenas. Native records from other formats are reported through native
dispositions.

### 15.1 Design history

A history that the parametric path does not admit, and that has a feature for which that
path has no form (a revolution, hole, pattern, fillet or chamfer), is written by the
synthesis path as an editable `PartDesign` history, whatever the format of the source. It embeds no
kernel: `FreeCAD` builds the solids on recompute. Each written object is
`Touched`. The stored bodies stay as hidden `Part::Feature` objects with the
label suffix ` (stored geometry)`, for comparison. `GuiDocument.xml` shows each written
`PartDesign::Body` and its `Tip`.

The writer walks the first timeline container in member order. A new-body
boolean starts a `PartDesign::Body` when the current body has a solid feature;
join and cut apply to the current body. Each body has its `App::Origin`, and its
`Group` lists its sketches, datum lines and features in history order. Each
solid feature links the previous solid feature as `BaseFeature`; the last one
is the `Tip`.

`AllowMultiFace` of a pad, pocket, revolution or groove is `true` where the loops
of its profile nest alternately or no rule is stated, and `false` where they nest
one level or every level. `Refine` and `FuzzyTolerance` are written where the
source states them. The writer leaves out a feature that is suppressed, whose
suppression reads a parameter, that has a placement of its own, or whose profile
loops are independent regions. `fcstd/writer.feature-not-transferred` names each
of these, and each setting of a written feature that its object does not hold.

A sketch is written when a feature first reads it, in the body of that feature;
the writer writes the remaining sketches in the last body. The sketch attaches
to the body origin's `XY_Plane` with map mode `ObjectXY` and an attachment
offset at its solved frame, so that `FreeCAD` places it on recompute. Without
a solved frame, a sketch on a principal plane takes the frame of that plane:
`xy_plane` has sketch axes +X and +Y, `xz_plane` +X and -Z, and `yz_plane` -Z
and +Y. `fcstd/writer.design-reading-assumed` names this reading. Lines,
circles, arcs, ellipses and bounded parabolas become `Sketcher` geometry, with
construction and centerline entities as construction geometry. Arcs run
counterclockwise from their start angle. A point entity at a start, end or
center locus of the curve its role names becomes that locus; the writer writes
a coincidence for each further role. A point entity with no locus is a
geometry point when a constraint reads it. A point at which a hole stands is always a
geometry point, because `FreeCAD` does not drill at the end of a curve.

Typed relations become `Sketcher` constraints: coincident, concentric,
collinear, parallel, perpendicular, tangent, horizontal, vertical, midpoint,
symmetric, equal, distance (aligned, horizontal and vertical), length, radius,
diameter, and angle between two lines. A driven parameter gives a reference
constraint. The writer admits a driving constraint only when the stored
geometry satisfies it and its equations are independent of the admitted
constraints at the stored geometry, because `FreeCAD` refuses to solve a sketch
with a redundant or conflicting constraint. A line collinear with a sketch axis
takes one point constraint for each end. A distance between two lines takes the
distance of one end and a parallel constraint. The writer leaves out a part that
the admitted constraints imply, and the whole relation where the stored geometry
does not satisfy a part. A constraint value whose sign is opposite to that of
its parameter binds to the negated parameter. A native relation has no specified
constraint and is not written. `fcstd/writer.sketch-constraint-not-transferred`
names each relation that the sketch does not hold.

Each parameter that a written property or constraint reads becomes an aliased
cell of the `Spreadsheet::Sheet` `Parameters`. Column A holds the parameter
name and owner, column B the value, column C the source expression text. A
source literal `<number>[<unit>]` keeps its unit; another value is written in
millimetres or degrees, and a parameter whose expression the cell does not
hold charges `fcstd/writer.parameter-expression-not-transferred`. The alias is
the parameter name and the owner feature name as an identifier; it is never a
`FreeCAD` unit symbol or a cell address. The `ExpressionEngine` of each object
binds the property or `Constraints[<index>]` to `Parameters.<alias>`.

| Operation | `PartDesign` feature |
|---|---|
| extrusion, join or new body | `Pad`: `SideType`, `Type`/`Length`, second side `Type2`/`Length2`, through-all as `UpToLast`, next as `UpToFirst`, `Reversed`, start offset as `StartType` `Offset` |
| extrusion, cut | `Pocket`, with through-all as `ThroughAll` |
| revolution, join or cut | `Revolution` or `Groove`; the axis is a construction line of the profile (`Axis<k>`) or an attached `PartDesign::Line` at the solved axis; two angles as `Type` `TwoAngles` with `Angle` and `Angle2`, a symmetric span as `Midplane` with the total `Angle` |
| hole | `Hole` at the points, circles and arcs of its sketch that the source selects (`BaseProfileType` is the sum of `1`, `2` and `4`): diameter, depth or through-all, depth to the shoulder or to the tip (`DrillForDepth`), `Reversed` where it drills along the profile normal, counterbore, countersink, flat or angled bottom |
| linear or circular pattern | `LinearPattern` or `PolarPattern` on attached `PartDesign::Line` directions, with count and pitch bound to cells |
| mirror | `Mirrored` on an origin plane or an attached `PartDesign::Plane` |
| constant-radius fillet, equal-distance chamfer | `Fillet` or `Chamfer`, suppressed, with no edges |

An extrusion that states no start and owns one more non-driven length than
its extent reads takes that parameter as a start offset; the stored model gives
the side of the offset. A pattern whose seed features are not read patterns the
previous solid feature. A feature whose target bodies are not read acts on the
body that the history builds. Each reading charges
`fcstd/writer.design-reading-assumed`. An extrusion with a draft, a thin wall, a
surface result, a fitted profile, an outside cut or a sheet cut, a revolution
with a thin wall, a surface result or a fitted profile, and a feature that acts
on another body are not written. A hole whose direction is not normal to its
sketch is not written, nor is one whose centers are not all the selected points,
circles or arcs of one written sketch. A hole without a read direction drills
against the profile normal and charges `fcstd/writer.design-reading-assumed`. A
hole is written without its start face, series stages, standard size, thread, wall
taper and chamfers, and each charges `fcstd/writer.feature-not-transferred`. A
plane is a plane of the body origin only where its construction picks that plane
and changes nothing; each other plane takes its solved frame. A dress-up feature needs edge
references that only the target engine can resolve: the writer writes it
suppressed, keeps the source edge picks in its `Label2` description,
and charges `fcstd/writer.edge-references-unresolved`. Each other feature
charges `fcstd/writer.feature-not-transferred`, and the history continues
without it. The design arenas `features`, `sketches`, `sketch_entities`,
`sketch_constraints` and `parameters` are reported; each record outside the
written history charges `fcstd/writer.record-omitted`.

An input with a retained FCStd archive graph uses the retained-document path. That
path preserves its target resolution, archive members, property patching, and
loss accounting. It writes edits of native property values, of archive members, and of design
parameters. An edited parameter is written where the document stores it: the `content` of its
spreadsheet cell, the `Value` of its sketch constraint, the `value` of its scalar property, and the
`expression` of each `ExpressionEngine` entry that binds that value. A constraint angle is in
radians and a scalar angle property in degrees. A reference is written as the address of a cell of
the same sheet, or as the object name with the cell address, the property name, or
`Constraints.` and the constraint name. The object of a changed input gets the recompute mark. A
formula for a property without an entry, and a reference to a constraint without a name, have no
written form. An edit that this path does not write leaves it for construction, and the report
states the declined patch as the synthesis cause. Where construction does not hold the complete
input, or the target is schema 2 or schema 3, this path writes the edits that it holds, keeps each
other changed record as the source stores it, and reports `export:edit.dropped` with the design
record, or with the document for a change outside the design. It writes a `deflate` entry record as a compression-method-8 member that holds
the retained stream unchanged, with the CRC-32 and sizes of the logical bytes. A document decoded
below `DecodeDepth::Design` retains no archive entry set, so the writer constructs it. Schema 2 and schema 3 remain retained-document targets.
