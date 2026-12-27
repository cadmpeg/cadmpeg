# Onshape offline bundle

## 1. Envelope and schema

The `.onshape-bundle` extension identifies a ZIP archive with a local file
header at byte zero. ZIP framing follows [ZIP](zip.md). The archive uses
one disk and a complete central directory. Members use stored or DEFLATE
compression. JSON members carry UTF-8 text. Each member name is unique. A name uses
forward slashes between nonempty components. Components exclude `.`, `..`,
colons and backslashes. Every member names a file.

The root member `manifest.json` is a JSON object. The `schema` strings
`dutchman.onshape-bundle/1` and `onshape-bundle/1` both select schema version 1.
The integer after `/` selects the bundle schema.
A schema selects the manifest and member semantics together.

The optional `consistent` field is Boolean. `true` identifies a pinned
snapshot; `false` identifies mixed snapshots. Omission selects the version 1
legacy consistency convention. A consistent bundle has one document
microversion across all responses that declare a microversion.

A root manifest that states `"consistent": false` charges `record.malformed`.
The decoder decodes the bundle. Each response is admitted against the pin of
the manifest that owns it, and a member whose `sourceMicroversion` or
`microversionId` differs from that pin is given up with `member.unreadable`. A
`consistent` value that is not Boolean makes the manifest malformed.

The decoder refuses an intact bundle that it does not decode as an
unsupported dialect, not as a malformed container. These refusals are a
`schema` other than `dutchman.onshape-bundle/1` or `onshape-bundle/1`
(dialect `onshape:unknown`), an archive over its directory bound, a
manifest over its admission bound or with an unsupported compression method,
and a root Part Studio with no feature history and no `export.step` (dialect
`onshape:bundle-1`). Each refusal identifies its dialect with the admission
`Refused` and, when the decoder read the manifest, the declared `schema`. Bytes
that break the bundle form stay malformed: a ZIP directory that does not
read, a missing `manifest.json`, or a manifest that is not JSON.

## 2. Manifest and members

`document.microversion` is a nonblank string. `elements` is an array of
element records. Each record has a `type` and a nonblank `id`. `PARTSTUDIO`
identifies a Part Studio. `ASSEMBLY` identifies an assembly. A Part Studio
bundle selects its sole element. A bundle whose elements are all `PARTSTUDIO`
selects the element whose `id` equals the string `root_element`; a repeated
element ID in such a bundle is invalid. A nonempty array of elements of which
one is not `PARTSTUDIO` is not a Part Studio bundle. For assembly selection,
`root_element` accepts an element-ID string or an object with a string `id`.
Omission and `null` select the first `ASSEMBLY` element in source order. In an
assembly bundle, an element ID declared more than once selects its first
declaration. Each later declaration charges `assembly.record-repeated`
(Warning). The ID consists of ASCII letters, digits, underscores and hyphens.
A Part Studio ID forms the member prefix `partstudios/<id>`. An assembly ID
forms `assemblies/<id>`. In an assembly bundle, the decoder gives up a
`PARTSTUDIO` element without a nonblank `id`, and the give-up reason names
`assembly.reference-unresolved`. It gives up a Part Studio element whose ID
has another character, and the reason names `assembly.record-unsupported`. It
gives up a Part Studio element that does not decode, and the reason names
`assembly.reference-unresolved`; when the decode stops at a resource bound,
the element charges `assembly.reference-unresolved` without a give-up.
An empty external `versionId` is absent. Such an entry selects its stated
microversion. An unresolved occurrence reports whether its Part Studio was
captured and whether its requested part id is among the final bodies. A linked
reference also names the identity fields that differ. A part table entry alone
does not supply a final body.

Each `external` entry stores `documentId`, `elementId`, optional
`microversionId` and `versionId` for a reference into another document. One
entry selects each distinct (document, element, version or microversion,
configuration) state.

The optional integer `external_format` selects external member semantics.
Value 1 adds optional string `configuration` and member prefix `fetched`.
The prefix is `external/<n>`, where zero-based `n` counts all entries in
manifest order, including entries without `fetched`. A fetched prefix contains
`features.json`, final `bodydetails.json` and `export.step`.

A configuration is a map from parameter ID to value string. Its stored string
is padded or unpadded base64 of URL-encoded `id=value` pairs joined by `;`.
Omission, the empty string and `default` select the empty map. Map equality ignores pair order
and compares value strings directly, with no unit conversion.

An assembly instance or `parts` record binds to a fetched entry when its
`documentId`, `elementId` and configuration map equal the entry's values.
Its `documentVersion` equals the entry's `versionId`; when the entry has no
version, its `documentMicroversion` equals the entry's `microversionId`.
When both records state a microversion, these values must also match.
The record's `partId` selects a final body under that prefix. External member
admission uses the bounds in section 5. A missing member charges
`external.member-missing`, and an identity mismatch charges
`external.reference-mismatch`; each retains the unresolved reference. Entries
without `fetched` retain a reference without geometry. Readers without format
1 retain the prior bundle interpretation. Derived `importDerived` references
resolve through nested `references/` bundles.

| Member | Value |
| --- | --- |
| `manifest.json` | Bundle identity and pinned document snapshot |
| `assemblies/<id>/definition.json` | Assembly definition response |
| `assemblies/<id>/features.json` | Assembly feature response |
| `partstudios/<id>/features.json` | Ordered Part Studio feature response |
| `partstudios/<id>/bodydetails/index.json` | Rollback ordinals with body responses |
| `partstudios/<id>/bodydetails/<ordinal>.json` | Input topology at that rollback |
| `partstudios/<id>/export.step` | Final geometry in STEP Part 21 UTF-8 text |
| `partstudios/<id>/configuration.json` | Configuration response |
| `partstudios/<id>/variables.json` | Part Studio variable table response |
| `variablestudios/<id>/variables.json` | Same-document Variable Studio response |
| `references/<doc>/<ver>/<id>/...` | Version-pinned external studio snapshot responses |
| `external/<n>/features.json` | Referenced Part Studio feature response |
| `external/<n>/bodydetails.json` | Referenced Part Studio final body response |
| `external/<n>/export.step` | Referenced Part Studio final geometry |

The STEP member can be absent for a nonempty feature list composed of
sketches, variable assignments and suppressed features. Other feature lists
require the STEP member. An absent STEP member charges `step.unreadable` when
a feature other than `newSketch` or `assignVariable` has suppression other
than `true`. An absent `features.json` member charges `history.not-supported`,
and the Part Studio has no feature history. These two charges do not apply to
a member that the decoder gave up (section 5). Configuration and variable
response members are optional. Additional members carry opaque data.

Each member stays an asset under its stored member name. The root definition
of a Part Studio bundle stores the root element ID in `storage.document.object`.
The asset named `partstudios/<object>/export.step` is the root STEP asset.
The decoder does not rename it.

The decoder decodes `export.step` from its bytes. When the bytes are not UTF-8
text, the decoder keeps the final geometry and charges
`step.source-text-unavailable` (Warning): the source STEP text is not
available as text. The asset keeps the stored bytes.

The optional manifest field `root_element` is a nonblank element ID. A manifest
with several elements has a `root_element`. When `root_element` is present it
equals the `id` of one element, also in a manifest with one element; any other
value makes the manifest not a Part Studio bundle.

The manifest can carry document identity, names, fetch time, API version,
fetcher identity, request counts, member path labels and configuration
selection text. The canonical member paths above bind the Part Studio.

### FeatureScript snapshot

The manifest label `files.featurescript` selects the optional Part Studio snapshot
response. The canonical member is `partstudios/<id>/featurescript.json`. The
response retains the POST FeatureScript REST envelope. Its `result` is a typed
Map. Typed values have `typeName` and `value`. A Map value is an array of typed
`key` and `value` pairs. An Array value is an array of typed values. Other types
carry their payload in `value`.

The result Map has `schemaVersion` equal to 1, `entityIds`, `entities`,
`featureCreations`, `variables` and `sketchPlanes`. Each entity has `ids` and
`entityType` (`BODY`, `FACE`, `EDGE` or `VERTEX`). Optional fields carry `box`,
`point`, `plane`, `surface`, `curve` and the body `name`. Coordinates use metres.
`featureCreations` maps feature identities to final entity identities from the
created-by query. A snapshot without `featureCreations` uses the earlier table
name `createdBy` for the same map. `variables` maps variable names to values. `sketchPlanes`
maps feature identities to owner sketch planes, with origin, normal and x axis
in metres. A row that carries `sketchMatrix` instead states the plane as the
sketch attachment matrix of the legacy sketches response, and reads by the same
rule.
The snapshot describes final topology. The rollback index continues to identify
captured input states for consumed selections. The reader uses snapshot topology
when the input rollback response is absent, created-by identities for producer
resolution, variable values for stored quantities and owner planes for sketch
placement. A snapshot that does not read charges `snapshot.unreadable` and
the reader uses the legacy responses. Snapshot topology that does not read
charges `snapshot.unreadable`, and the legacy rollback responses supply the
topology; variable values and owner planes still come from the snapshot. An
owner plane that does not state three coordinates for its origin, normal and x
direction charges `snapshot.unreadable`. The sketch takes its legacy
attachment plane; without one, the reader reads each omitted coordinate as 0.
Any other owner plane that does not read charges `snapshot.unreadable`, and the
sketch takes its legacy attachment plane or, without one, the frame of its
support face. When the rollback response for a feature's input state is
absent and a body feature at or after that index exists, the reader reads the
input state as the final snapshot topology and charges
`snapshot.input-state-assumed` once for that feature. A snapshot does not state
which body holds a face, an edge or a vertex. A sketch constraint on a model
vertex or edge names the feature that made all bodies of the snapshot, and no
producing feature where several features made them.

### Legacy symmetric extrusion bound

`endBound = SYMMETRIC` uses the same symmetric span as `BLIND` with
`symmetric = true`. `depth` is the total distance between the two caps,
half on each side of the sketch plane. Without confirming topology immediately
after the feature, this reading charges `history.symmetric-depth-assumed`
once per feature (ONSHAPE-044). For `operationType` NEW, exactly two stored planes parallel
to the sketch plane are the caps: caps at half of `depth` on each side of the
sketch plane remove the assumption loss, and other caps cause a named refusal. Other
operations keep the loss, because the planes can belong to the input body. A
surface extrude has no caps and keeps the loss for each operation. Active
`hasSecondDirection` and `hasOffset` cause named refusals. Direction flags
are read and accounted for; they have no effect on the symmetric span.

### Extrusion draft and end offset

`hasDraft` enables `draftAngle` and `draftPullDirection`; the names that start
with `secondDirection` do so for the second direction. `hasOffset` enables
`offsetDistance` and `offsetOppositeDirection` for an end at a face or a body.
No field states a side. The decoder reads `draftPullDirection: true` as a
section that narrows away from the sketch plane and charges
`history.draft-side-assumed` once for the feature. It reads
`offsetOppositeDirection: false` as an end before the face and charges
`history.limit-offset-side-assumed` (ONSHAPE-047).

## 3. Features and consistency

The feature response has a `features` array in timeline order and can have
a `defaultFeatures` array. Each feature has a unique nonblank `featureId`.
`featureType` selects the operation. `name` carries its display label; a blank or
absent `name` leaves the `featureId` as the label.
A feature that repeats an earlier feature with the same `featureId` and the same
content charges `record.malformed`; the earlier feature stands. The decoder
gives up a feature whose `featureId` repeats with other content and a feature
without a nonblank `featureId`; the give-up reason names `record.malformed`.
`parameters` is an array with unique `parameterId` keys; `btType` names each
REST record class. `suppressed` and `parentSuppressed` are Boolean fields
that mark inactive features. Either can be absent; a feature with neither
does not state its suppression. `rollbackIndex` is the number of features before the
rollback bar, from zero to the length of `features`. The bar stands before
the feature at that position, or after the last feature at the length.
An absent `rollbackIndex` in a nonempty feature list, or a value that is not
such a position, charges `history.rollback-unread`; the decoder puts the bar
after the last feature.

A declared `sourceMicroversion` equals `document.microversion`. A
microversion declaration is either the string or an object with string
`theId`. The same rule applies to `microversionId` in rollback responses
and to both declaration fields in configuration and variable responses.
Every response declaration uses the pinned snapshot.

The rollback index is an array, or an object with that array in `indices`.
An entry is a nonnegative integer or a decimal filename `<ordinal>.json`.
Ordinal values are unique across both forms. Each ordinal identifies the topology before the
feature at that position. Ordinal `n + 1` identifies the state after feature
`n`. An indexed response contains a `bodies` array. Body, face, edge and
vertex IDs bind selections within that state. Body properties can carry a
part name. A creator owns the body IDs added between adjacent rollback states. These IDs
select the final rollback names that bind unique STEP bodies. A unique name
claim supplies the fallback when the final rollback has no matching ID.

A body-details rollback index that the decoder cannot read charges
`record.malformed`; features that need rollback topology keep the final STEP
geometry. The decoder samples `LINE`, `CIRCLE` and `ELLIPSE` edges. A line takes its
stored direction as the tangent. A circle takes the tangent from its axis and
the edge midpoint, oriented along the stored edge traversal (`startPoint`,
`midPoint`, `endPoint` for an open arc, or `geometry.startVector` when present
for a closed circle). An ellipse needs `origin`, `normal`, `majorAxis`,
`majorRadius` and `minorRadius`, with positive radii. In the frame of
`majorAxis` and `normal × majorAxis`, the tangent at the midpoint `(x, y)` is
`-a·y/b` along the major axis plus `b·x/a` along the other axis, times the
traversal sense. The sense is positive when, from the stored start point, the
parameter angle reaches the midpoint before the end point, and negative
otherwise. The tangent therefore follows the stored edge traversal for either
sign of `normal`. A closed ellipse edge, whose start and end points coincide,
uses its stored `geometry.startVector` to select traversal when that vector
is tangent to the ellipse at the start point. Without that vector it stays
unsampled. A contradictory vector also leaves it unsampled. An edge whose
geometry the decoder cannot sample charges `topology.edge-geometry-unsampled`,
and the decoder omits that sample. An `ICURVE` edge can instead take its
tangent from the cross product of the normals of its two adjacent faces.
Both faces must state plane or cylinder carriers. The stored start tangent
must agree with that intersection and selects its traversal sense.
The note names the missing field, or for a
curve type without a tangent rule lists the stored curve fields. When a
Part Studio has more than one final body and at least one active `NEW` creator
of type `extrude`, `revolve` or `sweep`, incomplete body bindings charge
`history.part-not-matched`. The unbound parts keep no part identity or colour.
With an active `importDerived` feature, a mapped active `NEW` extrusion or
revolution that creates one named rollback body charges
`history.intermediate-part-name-untransferred` when that body is absent from
the final rollback state and has no final body binding.

Final STEP topology describes final geometry. Historical selections use
the rollback response for their consuming feature. A deterministic ID must
resolve uniquely in that response. For an absent edge ID, the unresolved
operation note distinguishes an ID in the feature result, a later captured
state, earlier captured states only, a stored sketch entity, or no captured
state. Result and later states take precedence over earlier states. A sketch
entity match requires the exact stored entity ID. These cases do not prove
an input edge identity; the native selection remains stored. Synthetic unit
tests in `reader/topology/tests.rs` cover the five classifications.
A plain `sketchEntityQuery(makeId(...), EntityType.EDGE, ...)` names the
sketch feature and entity directly. The decoder resolves that line in the
solved sketch, even when its deterministic ID is absent from body topology.
The revolve axis keeps its sketch-entity input. A single `DUMMY` face query
that names a resolved datum plane can supply an extrude bound or start
reference. The design states that bound or start as a plane coincident with the
whole `Datum`. An end bound with an offset keeps a native reference to the plane
feature, because the bundle does not state the sign of the offset relative to the
plane normal. Other operands pick the plane as a whole `Datum`. Neither route
selects an arbitrary edge or face from a neighbouring state.
Tangent chains follow the response's
vertex connectivity and edge tangents. A next-face termination requires a
common first intersection across the complete selected profile.

A face selection that names a face of the consuming feature's rollback
response carries the face surface as a witness. The surface `origin` in
metres is the witness point in millimetres. A `PLANE` surface gives its unit
`normal` as the witness direction. For a `CYLINDER` surface, the decoder assumes that `axis` gives the
witness direction, normalizes it, and charges
`topology.cylinder-axis-assumed`. A
plane has no stored in-plane axis and a cylinder has no stored reference
direction, so the witness holds no frame and no surface. A face with another
surface type, a missing or non-finite origin or direction, or an id that is
absent from the response has no witness. A cylinder surface with no `axis`
charges `topology.cylinder-axis-missing`. Other omitted witnesses have no loss.

A feature with a nonblank `namespace` is a custom feature. Its stored
parameters do not state the operation it performs. The decoder states it as
`Native` of kind `onshape:<featureType>`, or as `Unresolved` of the family that
a reused built-in `featureType` names, with every stored parameter, and charges
`history.not-supported`. A custom feature that is not suppressed, and whose
rollback response after it (`bodydetails/<n + 1>.json`) holds solid bodies,
also keeps that response as the text option `onshape:bodydetails` of the same
operation.

A failed feature mapping keeps the final STEP geometry, or the supported
sketch geometry when final STEP geometry is absent. A failed thin `extrude`
mapping charges `extrude.thin-not-supported` when the region recovery budget is
not exhausted. A failed `sweep` mapping charges `sweep.not-supported` when its
suppression and record are valid and the refusal is not a path budget refusal. A `cPlane` whose `cplaneType` is
outside `OFFSET`, `PLANE_POINT`, `LINE_POINT`, `CURVE_POINT`, `THREE_POINT`
and `MID_PLANE`, whose `flipNormal` or `flipAlignment` is `true`
(ONSHAPE-008), or whose form the decoder refuses, charges
`plane.not-supported`. A `true` `oppositeDirection` negates the offset
distance. A `shell` record that holds only the parameters that section 4 lists, and
that the decoder refuses, charges `shell.not-supported`. When the region recovery budget is exhausted, a
failed thin extrusion mapping charges `history.not-supported`. Other
failed mappings, including a custom feature, charge `history.not-supported`
before design projection.

### 3.1 Referenced Part Studios

An `importDerived` or legacy `derived` feature inserts the bodies of another
Part Studio. Its `partStudio` parameter is a `BTMParameterReferencePartStudio`
record with `documentId`, `versionId` and `elementId`, each 24 hexadecimal
digits. The record also has `partQuery` (a query list), `partIdentity`,
`configuration` (an array), `namespace`, `standardContentParametersId` and
`elementLibraryData`. The default of `partIdentity` and `elementLibraryData` is
null, of `namespace` and `standardContentParametersId` the empty string, and of
`configuration` and of the queries of `partQuery` the empty array.

A nonempty reference namespace of the form `e<element>::m<microversion>`
pins two 24-digit hexadecimal identifiers. It does not state a document ID
or a document version. The decoder does not use it as a document/version
identity. A unique captured manifest can supply the document and version
identity when its element and microversion match the namespace. Its pinned
version folder and manifest must agree. Ambiguous matches are refused.
When explicit document/version/element fields select a captured
studio, its element and microversion must also match the namespace.

When the linked studio is absent, a valid pinned namespace permits
an imported rollback boundary. The decoder keeps only solid bodies added
by this step and requires all prior bodies to remain unchanged. The stored
operation carries their bodydetails under `onshape:bodydetails`. The
`onshape/history.derived-link-severed` loss names the namespace and the
reason. Configuration and placement are frozen in host coordinates; they
are not editable source links. Later features retain the inserted body
producer identities. This path does not reconstruct missing source history.

The other parameters of the feature are `newUI` (Boolean, default true),
`preserveActiveSheetMetal` (Boolean, default false), `location` (query list),
`placement` (enumeration `AT_ORIGIN` or `AT_MATE_CONNECTOR`, default
`AT_ORIGIN`), `mateConnectorIndex` and `mateConnectorIndexInFeature` (default
-1), `mateConnectorId` (default 0), `includeMateConnectors` and
`includeProperties` (Boolean, default true), `parts` (query list) and
`buildFunction`. The members `parts` and `buildFunction` are hidden when `newUI`
is true. An absent parameter has its default. The bodies insert at their source
placement when every parameter has its default, except that `partQuery` can
list part identities. A non-default `configuration`, `placement`, `location`,
mate connector value or other parameter configures or places the insert.

The captured studio is a nested bundle in the folder
`references/<documentId>/<versionId>/<elementId>/`. The folder holds a
`manifest.json` and the `partstudios/<id>` members of section 2. Its manifest
states the same `documentId` as `document.id`, the same `versionId` as
`document.wvid`, `workspace_or_version` equal to `v`, and `root_element`
equal to `elementId`. A captured studio can reference further studios in its
own `references` folder, to a depth of seven.

A captured manifest has its own `document.microversion`. Every response
under that folder declares that microversion, not the host microversion.

The bodies of a derived feature are the solid bodies present in the rollback
state after the feature and absent from the state before it. Bodies of the
state before the feature are unchanged. These bodies match the bodies of the
captured studio one to one by name. The name of a captured final body is the
STEP product name or, for a sole unnamed solid, the name of the single solid
in the final rollback state of the captured studio; the captured neutral design
then carries that name. The `partQuery` of the
`partStudio` parameter lists deterministic body IDs. It selects the whole
captured studio when it lists every solid of the final rollback state, or
when it lists none.

When a derived feature resolves its captured studio, the decoder retains that
studio as a `File` product definition under `<documentId>/<versionId>/<elementId>`
with its `export.step` asset path, its source metadata, its final bodies, and its
design scope, timeline, sketches, and parameters qualified by
`<documentId>/<versionId>/<elementId>@`. The linked `Stored` operation names
that definition in `document` and `source` (with `resolved` body references)
and stores the host-to-reference body pairs in `source_settings` under
`onshape:body_bindings` (Rule N case (b)), each entry pairing the host
deterministic body ID text with a selection of the referenced body. When the
derived feature is suppressed or refused, its product definition stays
`External` with no retained design or bodies.

A `booleanBodies` feature has `operationType`, `tools`, `targets` and
`keepTools` parameters. `operationType` is `UNION`, `SUBTRACTION` or
`INTERSECTION`, default `UNION`. `keepTools` is Boolean, default false. `tools` and
`targets` are query lists of deterministic body IDs. `targets` is operative
for `SUBTRACTION` only; for `UNION` and `INTERSECTION` the operative bodies are
the `tools`, which combine as peers, and a stored `targets` value is stale. The
parameters `offset`, `offsetAll`, `entitiesToOffset`, `offsetDistance`,
`oppositeDirection` and `reFillet` apply to `SUBTRACTION` with `offset` true. A
`SUBTRACTION` with the default `offset` has one target body and one or more
disjoint tool bodies, each present in the rollback state before the feature.
Each body resolves to the single feature that made it in the rollback history.
`asVersion` names the FeatureScript version of the feature and does not change
the operation. A `tools` query that stores a `queryString` together with
deterministic IDs selects the bodies of those IDs.

### 3.2 Design projection

The decoder projects the retained feature sources into the design layer. A
refused design projection stores the parameters in an unresolved operation
when the feature type has a family. Otherwise it stores them in a native
operation. A parameter refusal charges `history.design-operation-unresolved`.
A stored-geometry feature with no typed design projection charges
`history.design-operation-native`. A form refusal of a solid feature in
section "Solid feature parameter forms" charges the code of that feature
instead. A legacy refusal that covers the design refusal suppresses the design
refusal code.

For a projected noncustom feature or a noncustom variable assignment, each
stored parameter that is not fully accounted for charges
`history.parameter-not-projected`. A design parameter whose expression has no
neutral translation keeps the Onshape source text and charges
`parameter.expression-text`. A `chamfer` with two setbacks, or with a setback
and an angle, puts the first setback on the face whose loop runs along the
edge direction; a `true` `oppositeDirection` exchanges the faces. This chamfer
charges `history.chamfer-side-assumed` (ONSHAPE-013).

## 4. Sketches, quantities and selections

Sketch entity coordinates and body-detail coordinates use metres. Angles use
radians. Quantity expressions carry their own unit suffixes. A line uses an
origin, direction and source parameter interval. Circular and elliptical
curves use their centre, axes and angular interval. Spline records carry their
degree, controls and knot data. Omitted coordinate fields have value zero.
Omitted constraint and optional entity arrays have value empty. Present fields
keep their declared JSON types. A sketch entity whose geometry the decoder
cannot read or admit charges `sketch.geometry-not-supported`; the entity keeps
a native geometry record with the refusal reason.

A `BTMSketchTextEntity-1761` stores `text`, `fontName`, `baselineStartX`,
`baselineStartY`, `baselineDirectionX`, `baselineDirectionY` and `ascent`.
`text` and `fontName` can be direct string fields or string-valued
`parameters` rows selected by `parameterId`. A direct field takes precedence.
A `fontName` that is not a nonblank string states no font, and an `ascent` that
is not a positive number states no height. The text stays, and each of the two
charges `history.parameter-not-projected`.
The decoder maps `text` to sketch text content, `fontName` to the font,
the baseline start to an anchor point, and the baseline vector to rotation
from the sketch x axis. It reads `ascent` in metres as cap height and charges
`sketch.text-assumed` for the height, direction and font readings
(ONSHAPE-043). `entityId` supplies the entity identity; `isConstruction`
supplies its construction state. Nonempty `parameters` and `controlBoxIds`
charge `history.parameter-not-projected`. Missing or blank `text` keeps a
native entity with `sketch.geometry-not-supported`; other sketch entities
remain decoded.

A text baseline reference has the entity identity followed by
`.sketch_text.baseline`. Its start is the text baseline start. Its end is
the start plus the baseline direction vector, in metres. A referenced
baseline projects as a construction line and accepts line constraints.
`sketch.text-baseline-unlinked` reports the severed link between this line
and the text anchor and direction. A zero-radius circle keeps native
geometry and `sketch.geometry-not-supported`; radial constraints on that
native geometry keep `sketch.constraint-not-supported`.

Sketch plane queries can name built-in planes, created geometry or a
historical face. A built-in plane has a conventional frame. A selected
region carries connected, closed, directed boundary loops. A hole lies
inside its outer loop. Boundary interiors are disjoint. Directed sides
select the material side of each boundary.
Region selections can restrict the parameter interval of an exact curve.
A boundary edge of a line carries two `INTERSECT` vertices in its own
`TOPOLOGY` disambiguation, each with the sides `-1` and `1`. Each vertex names
the line and one other sketch line. A vertex that does not name the line
exactly once retains the native operation. The other line crosses the stored segment
of the line inside its own stored segment. The boundary keeps the part of the
line between the two crossings, as fractions of the stored segment from its
start to its end. A crossing at an end of the segment is that end.
A compressed region query whose expanded form is a `UNION` of `FACE`
`IMPRINT` queries selects each face as one region. It stores one
deterministic id for each face, and the expanded faces name the sketch
operations that the extrude depends on.
A stored query string can state the same query object in plain text. The
text holds `var` bindings and a last statement `query = <expression>;`, in
braces or not. An expression is `sketchEntityQuery(id + "<operation>",
EntityType.<type>, "<entity>")`, `makeQuery(id + "<operation>", "<query type>",
EntityType.<type>, {<fields>})`, `topologyDisambiguation([[<query>, <side>],
...])`, `dummyQuery(id + "<operation>", EntityType.<type>)` with an optional
number as third argument, `makeId("<operation>")`, a bound name, a string, a
number, `true`, `false`, or an array or map of these. `makeId("<operation>")`
states the same operation id as `id + "<operation>"` and can stand in its
place. The
reader gives the plain form the same reading as the compressed form of that
object, and a whole number such as `1.0` reads as the integer `1`. An unbound
name, a call outside these calls, a repeated field, a field that repeats one
that the call sets, or text after the last statement leaves the query unread.
A plain query that the reader cannot state remains a selection by its
deterministic ids. A feature parameter can hold several region queries of one
sketch, each with its own deterministic id. Queries that share an id agree
when their resolved boundaries agree and refuse when they differ; queries with
different ids and the same boundary refuse.
Loop closure follows stored curve endpoints and parameter intervals. Analytic
intersection and containment of closed boundaries establish hole nesting.
Directed carrier turns establish loop sense.
Two arcs of different circle or ellipse carriers meet only where the carrier
equations hold at once inside both parameter intervals. A parameter interval
of a curved boundary arc is positive and at most one turn. A `TANGENT`
constraint between two sketch entities states one contact point of their
carriers, at the single position where the carriers touch.
A constraint that the decoder does not type charges
`sketch.constraint-not-supported`, and the solved sketch geometry stays. A
constraint that the design states only as a native relation also charges
`sketch.constraint-not-supported`.

A sketch `DISTANCE` constraint stores its quantity in a `distance` row, or in
`length` when the `distance` row is absent. The
`direction` enum selects `MINIMUM`, `HORIZONTAL` or `VERTICAL` separation.
`alignment` stores `ALIGNED` or `ANTI_ALIGNED` for coordinate separation.
A sketch `RADIUS` constraint stores its quantity in a `radius` row, or in
`length` when the `radius` row is absent.
A `MIDPOINT` constraint with `localMidpoint` binds that point to the midpoint
of `localEntity1` and `localEntity2`. With two operands, `localEntity1` and
`localEntity2` identify a point and a line. A `HORIZONTAL` or `VERTICAL`
constraint states one line, two points, or one point and a sketch-origin
operand in `externalSecond`. An external origin operand of a
`COINCIDENT` constraint can occupy either operand position.
An external operand of a `COINCIDENT` constraint that is not the origin names
one vertex of the state before the sketch by its deterministic id. The local
point lies on the projection of that vertex along the sketch normal.
An external operand of a `MIDPOINT` constraint occupies `externalEntity1` or
`externalEntity2`; the local operand occupies the other position. When the
external operand is the origin, the local operand is a line whose middle lies
on the origin. Otherwise the external operand names one straight edge of the
state before the sketch, and the local point lies on the projection of the
middle of that edge.
A `MIRROR` constraint states that `localFirst` and `localSecond` mirror each
other about the line `localMirror`.
`MAJOR_DIAMETER` and `MINOR_DIAMETER` store an ellipse diameter in `length`.

A `BTMIndividualSketchRegionQuery-140` whose `queryString` is
`query = qSketchRegion(id + "<featureId>", <filterInnerLoops>);` selects
the regions of that sketch named by the query string; its
`deterministicIds` do not restrict that selection. With `filterInnerLoops`
equal to `false` the selection is every region of the sketch. With `true`
it excludes each region fully contained in another region. A selected region retains the loops directly inside it as hole
boundaries.

A `BTMIndividualQuery-138` whose `queryString` is exactly
`query = qSketchRegion(id + "<featureId>", <true or false>);` selects as the
`BTMIndividualSketchRegionQuery-140` of that feature with that
`filterInnerLoops` value; white space between tokens is free. Any other string
of a `BTMIndividualQuery-138` that carries deterministic ids stays a refused
region subset. A plain `sketchEntityQuery` selects a sketch entity as the
compressed `SKETCH_ENTITY` query does, for hole locations, revolve axes and
other sketch entity picks.

A sketch's optional `plane` object stores its attachment frame and is the
frame of that sketch whenever it is present. `origin` uses
metres; `normal` and `x` store its normal and x axis. The axes are orthogonal.
A referenced planar face and the stored attachment frame are coplanar. The
stored origin retains tangential translation. The stored x axis retains
in-plane rotation. The normal carries the attachment sense.
If the face has no resolved producing feature, a stated snapshot sketch plane
keeps the sketch at its stored placement. The reader accepts `sketchMatrix`
or a FeatureScript plane with origin, normal and x axis. It leaves the face
dependency unresolved and charges `onshape/history.sketch-face-producer-unresolved`
once for the sketch. This placement does not follow edits of the support face.
Without a stated plane, the reader keeps the existing refusal.
A sketch without a `plane` object on a created datum plane takes its frame
from its `sketchMatrix` row, which is coplanar with that datum plane.
When that row is absent or does not give a frame on the datum plane, the decoder
takes the in-plane frame of the datum plane and charges `sketch.plane-assumed`.
A sketch feature that the decoder does not map does not keep this charge.
`features.json` states the sketch geometry of the last edit of the sketch.
A later change of a variable or of an earlier feature solves the sketch again
and changes only `sketches.json`, so the two can state other positions, radii
and angles. The decoder reads the geometry of the solved sketch. Entity ids,
roles, constraints and construction state come from `features.json`.
Each sketch row lists its solved `entities` by `sketchEntityId`, in metres and
radians. An `skPoint` states `position2d`; an `skLineSegment` states
`position2d`, `direction2d`, `startParameter` and `endParameter`; an `skCircle`
states `center2d` and `radius`; an `skText` states `lowerLeftCornerPosition2d`,
`baselineDirection2d` and `height`. An `skArc` states `center2d`, `radius` and
`clockWise`; its parameters count from an axis that the row does not state, so
the decoder takes its angles from the solved points that `startPointId` and
`endPointId` name. An `skEllipticalArc` states no radii, and an
`skSplineSegment` states no control points. The decoder keeps the listed radii
when the solved end points lie at their solved parameters on the ellipse with
these radii, and charges `sketch.solution-unread` when an end point does not
depend on one of them, as on a half ellipse. It keeps the listed control points
of a spline and charges the same loss, because equal end points do not state
the curve between them. A solved entity that is missing, has another form, or
does not agree keeps the geometry of `features.json` and charges the same
loss. A `sketches.json` whose
`sketches` table is empty or unreadable, or whose row lists no `entities`,
charges the same loss for each sketch that it leaves unsolved. A suppressed
sketch without a solved row charges no loss.

The top-level `sketches` array in `sketches.json` contains sketch rows.
Each row identifies its sketch through `featureId`.
Its `sketchMatrix` stores a row-major homogeneous 4 by 4 transform.
The first three columns are the sketch x axis, y axis and normal.
The fourth column stores the origin in metres; the last row is `[0, 0, 0, 1]`.
The rotation is right-handed and orthonormal.
A sketch placed on a planar face stores its attachment frame in the same
`sketchMatrix` when the feature has no `plane` object. The matrix origin lies
on the face surface plane and the matrix normal is collinear with the surface
normal; the matrix stores the sign of the normal. The reader applies the stored sign for each face `orientation` value. The origin retains
tangential translation, the x axis retains in-plane rotation and the normal
carries the attachment sense.

A `cPlane` feature with `cplaneType` equal to `OFFSET` selects its support
through `entities`. A single default plane or created datum plane defines
the resolved support. `offset` is a length quantity. With
`oppositeDirection`, `flipNormal` and `flipAlignment` equal to `false`,
for support origin `o`, unit normal `n`
and offset `d`, the constructed plane contains `o + d * n` and retains
normal `n`.
The support frame and signed distance define the datum offset plane.
A sketch-plane creation query with operation suffix `.planeOp` selects the
created datum plane. A `sketchPlane` query of the form
`dummyQuery(id+"<feature>.planeOp",EntityType.FACE)` names the same plane
feature, with `Front`, `Top` or `Right` for a default plane, as does
`qCreatedBy(makeId("<plane>"),EntityType.FACE)` for a default plane. The prefix
`query=` is optional in both forms. Every parameter that selects one plane reads
these forms. Its
`deterministicIds` entry is a face id of a plane sheet that body details of
no rollback index list; the reader resolves the plane through the feature name
and does not look the id up in body details. The sketch's stored attachment
frame remains coplanar with that datum plane.

When the support of an `OFFSET` plane is a planar face, the stored attachment
of a sketch on the plane proves the support origin and normal. The attachment
normal is the support normal, and the signed offset along that normal from the
face surface plane, with `oppositeDirection` applied, equals the distance from
the face to the attachment origin. The stored attachment x axis retains the
sketch's in-plane rotation, so it does not prove the in-plane axis of the
plane. The decoder takes that x axis as the in-plane axis of the support and
charges `plane.in-plane-axis-assumed` (ONSHAPE-009). When the signed offset
along the stored normal differs, or no sketch on the plane stores an
attachment, the feature stays Native with `plane.not-supported`.

Construction-plane parameter `cplaneType` also takes `PLANE_POINT`,
`LINE_ANGLE`, `LINE_POINT`, `THREE_POINT`, `MID_PLANE`, `CURVE_POINT`,
and `TANGENT_PLANE`. The common `entities` query list stores the
construction references. `PLANE_POINT` defines a plane parallel to the
selected plane through the selected point. `LINE_POINT` defines a plane
perpendicular to the selected line through the selected point.
`THREE_POINT` defines incidence with three selected points.
`MID_PLANE` defines the plane midway between two selected planes.
`CURVE_POINT` defines a plane perpendicular to a selected curve at a
selected point. When the curve and the end vertex (`dummyParameter` `1`) are
the `opHelix` edge and vertex of an earlier helix, the decoder states the plane
as a datum whose inputs are the perpendicular edge and the coincident vertex.
It states the plane value only when a sketch on the plane stores an attachment
frame that contains the computed helix end point, with a normal along the
computed end tangent. The helix curve is a fitted spline, so the normal agrees
with the analytic tangent within a cosine deficit of `1e-6` and the origin lies
in the plane within `1e-3` mm. The in-plane axis is the stored sketch x axis.
The stored attachment does not prove that axis is the datum plane's own
in-plane axis, so the decoder charges `onshape/plane.in-plane-axis-assumed`.
Otherwise the datum has no resolved plane value. `angle` is an angle quantity; its default is zero degrees.
`flipNormal` and `flipAlignment` default to false.
`width`, `height` and `size` are display length quantities; `width` and `height`
default to 0.15 metres. They size the displayed plane and do not change its
geometry. The datum keeps each stored display quantity as a source setting
named by the parameter, and no loss is charged for it.

A `sweep` feature stores solid cross-section selections in `profiles` and
trajectory selections in `path`. `bodyType: "SOLID"` selects a solid result.
`operationType: "NEW"` creates a body; `ADD` joins the swept volume to the
merge scope. `profileControl` has values `NONE`, `KEEP_ORIENTATION`,
`LOCK_FACES`, and `LOCK_DIRECTION`. `lockFaces` and `lockDirectionQuery` store
query lists. `hasTwist` and `hasScale` enable twist and scale controls.
`turns`, `angle`, and `pitch` store twist quantities; `scaleFactor` stores the
scale quantity. `trimEnds` stores a Boolean end-trim control.
`pathOppositeDirection` reverses path travel; `extendToFullPath` extends
travel to the full path. `keepProfileOrientation` stores a Boolean; `false`
adds no control, and `true` retains the native form. `asVersion` names the
FeatureScript version and has no geometric effect. A typed design sweep with a scale control states the
scale as a linear ramp from unity to the stored end scale, and charges
`sweep.scale-interpolation-assumed`. A sketch-edge path query has `queryType:
"SKETCH_ENTITY"`, `historyType: "CREATION"`, `entityType: "EDGE"`, one
`operationId` with the suffix `.wireOp`, and a `sketchEntityId`. The operation
prefix identifies the source sketch. A `UNION` query stores its ordered
operands in `subqueries`; nested unions preserve operand order.

### Sweep path sketch frames

A sweep resolves its profile and path independently. Each selected path edge
retains its source sketch identity. Path connectivity uses endpoints in model
coordinates from each source sketch frame. Connected edges form one open or
closed chain. Repeated edges, construction curves, branches, and disconnected
chains keep the operation native. The path runs the way in which more of its
curves run from their stored start to their stored end. Where the path is
closed, or one of its curves runs the other way, the stored curves do not state
where it starts and which way it runs, and the decoder charges
`sweep.path-direction-assumed` (ONSHAPE-010). Each source sketch precedes the sweep.

Thin extrusions select curves through `wallShape` in the `MODEL` domain.
Explicit `midplane`, `flipWall` and `oppositeDirection` fields establish wall
placement. `midplane` selects a symmetric `thickness`. Otherwise,
`thickness1` lies on the directed curve's right and `thickness2` on its left;
`flipWall` exchanges the sides. A line with an increasing parameter interval
is directed along its stored direction. The direction of a line with
`endParam < startParam` is open (ONSHAPE-007). A one-sided thin wall on such a
line takes its side from the stored line direction and charges
`extrude.thin-not-supported`. A closed circular or elliptical carrier's
`clockwise` field establishes its sense. The `MODEL` domain binds the
feature to its Part Studio model. A thin extrusion whose design feature the
projection refuses, or which is in a Part Studio without a design layer, also
charges `extrude.thin-not-supported`.

`UP_TO_NEXT` ends on the first stored planar face that every ray of the profile
meets. The Boolean operation does not select the face. The profile is a closed
convex line boundary or one full circle. A profile of one region of a sketch
uses the curves of the region boundary over their stored intervals; a region
with a hole does not qualify. The rollback state lists the faces of every body before
the feature. Each body stores a `type` and a `consumedByComposite` flag. A live
body is a body that no composite consumes. Candidate faces and blocking faces
belong to live bodies of every type. Each face stores a plane, line carriers,
endpoints and loops with an outer or hole role. A face whose surface is not a
plane, or whose loops are not closed chains of line edges, prevents the target
wherever it lies in the rollback state. A ray meets a face where its positive
plane intersection lies inside the outer loop and outside every hole. The
target covers the complete profile. A face whose boundary overlaps the profile
and whose plane meets a ray of the profile at a smaller positive distance than
the target prevents the target; the position of that intersection inside the
face boundary does not matter. A plane parallel to the travel direction that
crosses the profile prevents the target.

A `UP_TO_NEXT` extrude with a nonempty `booleanScope` list has no settled target (ONSHAPE-003).

A present `booleanScope` or `scope` parameter has a `queries` array. A nonempty
scope list identifies target bodies at the consuming rollback. An empty
list retains the implicit scope. A scope that names several bodies is typed when
every deterministic id is distinct and names a body of the bodydetails state at
the feature's rollback index. The decoder projects the bodies as
`targets.selected` picks and the producing features as dependencies. A scope
that is empty, repeats an id, or names an id absent from that state refuses the
feature to the history loss `onshape/history.not-supported`. `endStyle` selects
the bore termination. `isTappedThrough` selects thread termination: `true` uses the bore depth;
`false` uses the finite `tappedDepth` quantity.

The `standardTappedOrClearance` value is a lookup path. Its `standard`,
`type`, `size`, `pitch` and `engagement` fields identify the table entry.
Explicit `hand`, `modeled` and `cosmetic` fields state thread construction and
presentation. `tipAngle` states the blind drill-point angle; `tipAngleStyle`
can select `FLAT`, `DEGREE118` or `DEGREE135` instead. Boolean `depthToTip`
selects the tip rather than the shoulder as the depth reference. A stored
thread `pitch` that cannot be read as a finite positive millimetre pitch
charges `record.malformed`; the thread stays without a pitch.

A standard value that omits `hand`, `modeled` or `cosmetic` states no value
for it. A `Clearance` entry needs no hand. A `Tapped` entry without `hand`
reads as right-handed, and an omitted `modeled` or `cosmetic` field reads as
`false`. A blind hole whose record holds none of `tipAngleStyle`, `tipAngle`
and `tipAngleV2` reads as the Onshape default drill point of 118 degrees with
the depth measured to the shoulder. A drill point other than flat without
`depthToTip` also reads the depth to the shoulder. The stored
body details of holes without a drill-point row show their reading: the hole adds a cylinder that
ends at the stated depth and a cone with half-angle 59 degrees whose apex lies
`radius / tan(59 degrees)` beyond that depth. When the stated depth passes
through the body, the hole adds no cone. A blind hole without `tappedDepth`
reads as a thread over the whole hole depth. Each of these readings charges
`history.hole-default-assumed` (ONSHAPE-005). A `hand` value other than `left`
or `right` and a `CUSTOM` `tipAngleStyle` without `tipAngle` still refuse the
construction.

### Versioned hole rows

A hole uses `SIMPLE`, `C_BORE`, or `C_SINK` style and a `BLIND`, `THROUGH`, or
`THROUGH_ALL` end style. V2 rows use the `V2` suffix on style, end style,
diameter, counterbore, countersink, depth, and drill-tip controls. An explicit
V2 row takes precedence over the corresponding legacy row. Depth-to-tip
selects the drill tip as the depth reference; otherwise the drill shoulder is
used.

A resolved tapped table stores its standard, size, and pitch. The dimension rows
store tap drill diameter, major diameter, and tapped depth. The
`isTappedThrough` control selects a full thread in a through hole. The
`standardTappedOrClearance` or `isoHoleTableEx` parameter carries the resolved
table entry.

A hole can carry more than one lookup row whose id starts with `standard`, for
example `standardTappedOrClearance` and `standardBlindInLast`. The reader resolves
the hole from `standardTappedOrClearance` when it holds a value, and otherwise from
the first other such row. The reader builds no hole table. It keeps the standard,
size, and pitch as native text and takes diameters and depths from the stated
dimension rows. Another lookup row whose standard, size, type, or pitch differs from
the row in use charges `record.malformed`. A missing dimension row that the hole
needs, or one whose value is zero or less, leaves the operation unresolved with
`history.design-operation-unresolved`.

A V3 marker with V2 rows uses the V2 dimensions. A V3 dimension row leaves the
operation unresolved with `hole.version-unsupported`.

With `historyType: "CREATION"`, explicit feature and operation provenance
refers to the creating feature. A later body feature can produce the selected
geometry revision. The operand depends on both features. Other history
queries with an explicit history type name the selected revision producer.
A query without `historyType` can name an earlier creator. When it names a body
feature that precedes the rollback producer, the operand depends on both
features and the reader charges `history.producer-assumed`; a named feature
that does not precede the producer, or is not a body feature, contradicts the
stored topology and the operation stays native. Rollback transitions establish
that revision's producer interval. The final consumed selection includes edges reached by
tangent propagation. Compact fields and outer fields describe the same
operand; outer deterministic IDs remain part of that operand.

A query can carry explicit deterministic IDs or a literal
`query=qCompressed(1.0,<JSON string>,id);`. `%` starts the compact value
stream. `&<hex length>$<base64>` carries a zlib-compressed compact stream;
the length counts expanded UTF-8 bytes. The stream uses lowercase hexadecimal integer
fields and uppercase tags. A signed field can start with `-`.

| Tag | Payload | Meaning |
| --- | --- | --- |
| `S` | `<size>[.<size>]*$<bytes>` | One string or up to 16 dotted fragments |
| `D` | Signed hexadecimal integer | Integer value |
| `T`, `F` | Empty | Boolean value |
| `A` | Count followed by values | Ordered array |
| `M` | Count followed by key/value pairs | Map with unique string keys |
| `B` | Encoded type-name string, then value | Typed value and interned type name |
| `C` | Type-name dictionary index, then value | Typed value with a reused name |
| `R` | Value dictionary index | Reused completed value |

For a string fragment, a nonnegative size counts literal UTF-8 bytes after
`$`. A negative size references the string dictionary at the size's
absolute value. Several sizes select fragments, joined with `.`; a string
joins at most 16. Each literal fragment enters the string dictionary in stream
order. A dotted result also enters that dictionary, once, after its last
fragment. Type names share the string dictionary. Admitted type
names are `Query`, `QueryType`, `EntityType` and `Id`.
A completed value enters the value dictionary for `R`, except a Boolean
value. `T` and `F` take no index in that dictionary.

Each completed scalar, array or map enters the value dictionary after its
children. A reference reuses that stored value and charges its expanded
size. Typed wrappers preserve the enclosed value. The complete stream
contains one value. Query text can omit the `query=` prefix and can end
with semicolons.

Quantity expressions support bounded arithmetic, parentheses, unit suffixes
and references to earlier variable assignments. Variable dependencies name the
bindings in scope at the consuming feature. Expressions represent literal
computation. A numeric quantity with a supported explicit `units` string uses
that unit. A feature dependency identifies a consumed earlier feature in
source operand order. Feature ordinals give timeline order. The
evaluated-variable check selects parameter expressions that contain `#`. For
an active mapped feature other than a sketch or variable assignment, a
selected expression without a driving design parameter charges
`history.variable-evaluated` unless the control makes it unused. The decoder
keeps the evaluated value. A quantity preparation failure for a noncustom
feature with valid suppression charges `record.malformed`. A failure in the
evaluated-variable check also charges `record.malformed`.

A `shell` feature stores `entities`, the faces to remove, as deterministic
IDs in the consuming rollback state, `thickness` as a quantity, and
`oppositeDirection` as a Boolean. `isHollow` and `parts` select the hollow
form, which has no removed faces; an empty `parts` beside a false `isHollow`
has no effect. A `false` `oppositeDirection` grows the
wall into the input body and keeps its original outer boundary. A `true` value
grows the wall outward and keeps the original boundary as the inner boundary.
A removed face leaves an opening in either direction. A hollow shell whose
`parts` names no body charges `shell.not-supported`.

Removed-face picks use the `Input` anchor and retain their deterministic IDs
and stored surface witnesses. When the input rollback evaluation is decoded,
each pick whose native name identifies one face in that state carries that
face in `resolved`. A missing or unreadable rollback evaluation supplies no
resolved face. The decoder does not use final topology to fill this cache.

An unresolved feature retains its operation family and its stored parameters
as native options. Parameter `items` retain their stored order. Each item's
`parameters` retain value order within that item. Query lists retain their
stored order. Quantity expressions remain text when no typed quantity is
projected. A loft with unresolved section references, guide references or
end conditions retains these parameters with `loft.not-supported`.
An unresolved `cPlane` definition reports its `cplaneType` value with
`plane.not-supported`.

## 5. Admission bounds

| Resource | Bound |
| --- | ---: |
| ZIP members | 4,096 |
| Central directory and ZIP64 end-record declared size | 16 MiB |
| One JSON member | 32 MiB |
| Sum of expanded member bytes | 256 MiB |
| Feature and topology array length; query node count | 10,000 |
| Query text and expanded query text | 1 MiB |
| Query cached values and strings | 4 MiB |
| Query and expression nesting | 64 |
| Expanded assembly instances; mate and parameter visits | 10,000 |
| Assembly path depth | 64 |
| Mate diagnostics per expanded assembly level | 16 |
| Mate diagnostics per bundle, plus aggregate and work-limit notes | 256 |
| Expression text | 65,536 bytes |
| Region recovery work | 1,000,000 |
| Region boundary output | 20,000 |
| Serialized region boundaries | 8 MiB |

Each bound applies before the corresponding unbounded operation. A compact
reference also charges its expanded value size and depth.

A decoder gives up each member that it rejects as an `archive-entry` part over
the stored bytes of the member, and omits the member. A rejected member has an
invalid name, encryption, an unsupported method, a failed open, JSON that does
not parse, or a microversion that differs from the document microversion. The
part keeps the stored bytes of the member. When the member is over a size
bound, or the parse of its JSON stops at a resource bound, the part keeps only
the digest of the stored bytes. Two directory records that name one stored
span are one part with one give-up. A later member with the name of an earlier
member adds no record when its method and stored bytes are equal to those of
the earlier member; it charges `member.unreadable`. The decoder gives up each
other later member with a repeated name. For a member other than
`manifest.json`, the give-up reason names `member.unreadable` for an invalid
name, a conflicting repeated name, encryption, an unsupported method, a failed
open other than the STEP case below, JSON that does not parse, or a
microversion that differs. For a failed open of an `export.step` member, the
reason names `step.unreadable`. A member of a referenced studio whose captured
manifest has no microversion is given up, and the reason names
`member.unreadable`. A member size bound or a part resource bound during
member opening gives up the member with no Onshape code.

A member that the decoder reads stays an asset with its note. A member with no
bytes stays no asset and charges `container.empty-member`. The decoder also
gives up such a member as an `archive-entry` part over its stored bytes when
the `features` array of a feature history is absent, is not an array, or is
longer than its bound, when the topology rows of a body details table are over
their bound, or when the nested decode of `export.step` fails. The decoder then
reads no feature history, topology table, or final geometry from the member.
When the member is stored without compression, the part keeps only the digest
of the stored bytes, because the asset holds the same bytes. The reason of a `features.json`
give-up for its `features` array names `history.not-supported`, and the reason
of a give-up for a failed nested decode of `export.step` names
`step.unreadable`.
When a part studio
has no feature history and its `export.step` fails, the part studio fails.
The give-up of a member is the one loss for the feature history, final
geometry, or assembly definition that the member holds.

The decoder also gives up a record of a JSON response, such as a feature with a
repeated identity or an assembly record that breaks the response form, by the
record identity, and a part studio that an assembly instance names and that
does not decode. Each give-up has one cause (CADIR §3.3):

| Record | Case | Cause |
|---|---|---|
| `archive-entry` | Invalid name, or a repeated name with another method or other stored bytes | `record.unreadable` |
| `archive-entry` | Encryption or an unsupported method | `record.undecoded` |
| `archive-entry` | Over a size bound or a part resource bound | `record.undecoded` |
| `archive-entry` | Open stops at malformed or truncated stored data | `record.unreadable` |
| `archive-entry` | Open fails for another reason | `record.undecoded` |
| `archive-entry` | JSON that does not parse | `record.unreadable` |
| `archive-entry` | JSON parse that stops at a resource bound | `record.undecoded` |
| `archive-entry` | Microversion that differs from the document microversion | `record.unreadable` |
| `archive-entry` | `features` absent or not an array | `record.unreadable` |
| `archive-entry` | `features` longer than its bound | `record.undecoded` |
| `archive-entry` | Topology rows over their bound | `record.undecoded` |
| `archive-entry` | Nested `export.step` decode finds no STEP text, or stops at malformed or truncated text | `record.unreadable` |
| `archive-entry` | Nested `export.step` decode fails for another reason | `record.undecoded` |
| Response record | Fields that break the response form | `record.unreadable` |
| Feature | The feature row that the decoder builds does not deserialize into its typed feature | `record.undecoded` |
| Instanced part studio | Decode finds data of another format, or stops at malformed or truncated data | `record.unreadable` |
| Instanced part studio | Decode fails for another reason | `record.undecoded` |

No Onshape code carries a strict floor (CADIR §3.2).

## Assembly definitions

An assembly definition stores `rootAssembly`, `subAssemblies`, and `parts`.
`rootAssembly.instances` lists direct instances. Each instance stores `id`
and `type`. Its reference fields are `documentId`, `elementId`,
`documentMicroversion`, and `configuration`. Optional `name` and `suppressed`
fields state the instance name and suppression state.
A `Part` instance also stores `partId`. An `Assembly` instance refers to a
subassembly definition by document, element, microversion, and configuration. A
reference to another document that has no microversion names its state by
`documentVersion`.
`subAssemblies` holds the corresponding definition records and their direct
`instances`. `parts` holds part identities and names.

Assembly Part Studio geometry uses the `partstudios/<id>/features.json`,
`bodydetails/index.json`, indexed body-detail responses, and `export.step`
members from section 2. A Part instance selects that prefix with its
`elementId`; its `partId` selects a part within that studio.

An assembly whose parts all belong to other documents has no `partstudios`
member. `manifest.json` with an `assemblies/<id>/definition.json` member
identifies it as an Onshape bundle.

`rootAssembly.occurrences` stores placements. `path` is the ordered array of
instance IDs from the root. `transform` holds 16 row-major coefficients. The
matrix maps prototype coordinates to root assembly coordinates. Translation
uses metres. The bottom row is `[0, 0, 0, 1]`. `fixed` grounds the occurrence.
Nested placement is the inverse parent transform multiplied by the child
transform. An unresolved ancestor placement leaves descendant local transforms
unstated. `suppressed` holds an instance and its descendants out of the assembly.
Occurrence `hidden` is the inverse of its visibility state.

An evaluated assembly feature stores `id`, `featureType`, `suppressed`, and
`featureData`. `featureType: "mate"` selects a mate. Its `featureData` stores
`mateType` and two `matedEntities`. Each mated
entity stores `matedOccurrence`, an instance path relative to its assembly,
and `matedCS`, a connector frame. A direct part path gives the frame in the
part coordinates. `matedCS` stores
three-component `origin`, `xAxis`, `yAxis`, and `zAxis` arrays. The origin uses
metres. The axes are the columns of the connector rotation matrix.
The evaluated `matedCS` frames include the effect of the mate's
`flipPrimaryAxis`, `flipSecondaryAxis`, and `secondaryAxisAlignment`
settings, so the solved connector frames carry those settings.

| `mateType` | Joint family |
| --- | --- |
| `FASTENED` | Fixed |
| `REVOLUTE` | Revolute |
| `SLIDER` | Slider |
| `CYLINDRICAL` | Cylindrical |
| `PLANAR` | Plane coincidence |
| `PIN_SLOT` | Pin-slot |
| `BALL` | Ball |

The solved connector world frame is the occurrence transform multiplied by
the connector frame. The sign of the dot product of the two world z axes
gives aligned or opposed sense. A zero dot product leaves the sense unstated.

CADIR decision: a decoder names each assembly record that it gives up by its
source address, the definition member path and the JSON pointer of the record
(`assemblies/<id>/definition.json#/rootAssembly/instances/1`). It gives up an
instance without an `id` and an instance that it cannot map; the give-up
reason names `assembly.record-unsupported`. It gives up an instance whose `id`
repeats at its level with different content; the reason names
`assembly.record-repeated`. An instance whose `id` repeats with the same
content drops nothing and charges `assembly.record-repeated`; the first
instance stands. An occurrence whose `path` repeats with the same complete
record charges `assembly.record-repeated`. The decoder gives up an occurrence
whose `path` repeats with different record content, and the reason names
`assembly.record-repeated`; the first record stands. It gives up an occurrence
that it cannot read, and the reason names `assembly.record-unsupported`; an
occurrence `path` longer than the assembly path depth bound charges
`assembly.record-unsupported` without a give-up. A mate whose connector path
passes through a given-up instance drops with that instance; the give-up names
the joint that the mate maps to. A mate whose `id` repeats at its level with
different content is given up, and the reason names
`assembly.record-repeated`; the first joint stands. A mate whose `id` repeats
with the same content charges `assembly.mate-unsupported`. An `instances`,
`features`, `occurrences`, `subAssemblies`, or `parts` field that holds no
array is given up as one record. The reason names `assembly.mate-unsupported`
for `features` and `assembly.record-unsupported` for each other field. A field
that holds more rows than the row limit is a bound, and the rows are not read;
the field charges the same code.

A `subAssemblies` record without an `instances` field decodes as an empty
subassembly and charges `assembly.instances-missing`. The decoder gives up a
nonnull `root_element` that is not a string or an object with a string `id`, a
root assembly ID with a character outside the ID set, a subassembly record
without a valid element ID, and a definition without a readable
`rootAssembly`; each give-up reason names `assembly.record-unsupported`. An
absent definition member that the decoder did not give up charges
`assembly.record-unsupported`. Each of these conditions charges
`assembly.record-unsupported` without a give-up: expanded instances over their
bound, subassembly expansion at the assembly path depth bound, an occurrence
without a resolved `transform`, and an unresolved ancestor placement. In the
last two cases the local placement stays unstated.

An assembly feature whose `featureType` is not `mate` keeps its native
response and charges `assembly.feature-unsupported`. A mate charges
`assembly.mate-unsupported` and keeps its native response when it has no
`featureData`, does not have two evaluated connectors, has a connector path or
`mateType` that the decoder cannot read, or has a `mateType` outside the
table. A `BALL` mate has no axis sense: its alignment stays unstated without a loss. A `PLANAR` mate with an unstated sense charges
`assembly.mate-frame-unresolved` and keeps its native response. Each other
mapped mate with an unstated sense charges `assembly.mate-frame-unresolved`. A
connector frame whose axes are not orthonormal within the document tolerance
states no resolved frame and charges `assembly.mate-frame-unresolved`. A
mapped mate whose connector path passes through a subassembly reads `matedCS`
in the coordinates of the placed part and charges
`assembly.mate-frame-assumed` (ONSHAPE-011). An empty `mateLimits` object states no limits. `mateConnectorsQuery` is a
connector selection, not a quantity. Neither charges a limit loss.
`limitsEnabled` controls all limit rows. When false, stored bounds have no
effect. `mateOffsetEnabled` controls the offset distances. Nullable quantity
rows use `isNull` for absent bounds, with `expression`, `value`, and `units`
for quantities. Revolute mates read `limitAxialZMin/Max`; slider mates read
`limitZMin/Max`; cylindrical mates read both. Planar mates read `limitXMin/Max`,
`limitYMin/Max`, and `limitAxialZMin/Max`. Pin-slot mates read `limitXMin/Max`
and `limitAxialZMin/Max`. Rows hidden for the mate type have no effect.
Each bound binds a CADIR parameter with its stored expression and number.
A minimum above its maximum states no range: the decoder gives up both bounds of
that axis and names them in `assembly.mate-limits-unresolved`.
The sign is interpreted from the first connector toward the second; this
reading is unproven and charges `assembly.mate-limits-assumed` (ONSHAPE-011).
Unsupported visible limits retain their names in `assembly.mate-limits-unresolved`.
 A mapped mate with parameter
values that remain after classification keeps those values in its native
response and charges `assembly.mate-limits-unresolved`. A mapped mate whose
`parameters` value cannot be read as an array within the row bound charges
`assembly.record-unsupported`.

The mate diagnostics bounds of section 5 apply to notes sent through the mate
diagnostic counter. The decoder counts the notes that the bounds omit and
charges one `assembly.mate-diagnostics-aggregated` with that count. When the
expanded mate and parameter work reaches the row limit, the decoder charges
`assembly.mate-work-limited` once and reads no further mates; the remaining
feature responses stay assets.

### Part identity and final geometry

A part binds to final Part Studio geometry when its document is local, its
microversion matches the pinned document microversion or is omitted, and its
configuration is omitted, empty, or `default`. A `documentId` that is omitted
or empty names the bundle's own document, and is local. An empty
`documentMicroversion` is an omitted one. Part and body names establish
a binding when the name is unique in both the Part Studio's part list and
its final bodies. A Part Studio with one part and one final body establishes
a binding independently of the name. A microversion equal to the pinned
document microversion names the same reference as an omitted or empty
microversion, a `default` configuration names the same reference as an omitted
or empty configuration, and an omitted `documentId` names the same reference
as the bundle's own `documentId`. Two instances of the same part place the same
product definition. An `Assembly` instance resolves against the `subAssemblies`
record with the same reference. External reference entries supply an omitted
`documentMicroversion` through their `microversionId` when the document and
element identify one microversion. An entry with another `versionId` than the
reference's `documentVersion` supplies none. A reference to another document
without a stated or supplied microversion names the state `documentVersion`:
two instances that state two versions place two product definitions, and each
external document states its version. A `parts` or `subAssemblies` record
without both fields is the record of each version. A reference to another
document that names no state resolves against the one record that differs from
it in the state alone, and against none where several do.

A part that binds no final body charges `assembly.reference-unresolved`, and
its definition leaves its members unstated. For a part of the bundle's own
document, the loss states whether a final body carries the name of the part
record, and which condition of the binding failed. An instance whose product
reference does not resolve, or a `Part` instance whose part record the decoder
cannot read, charges `assembly.reference-unresolved`; the instance keeps the
reference.

When a Part Studio has no design scope, a part definition lists the final bodies
its instances bind, and the Part Studio definition lists the bodies that no part
instance binds. When a Part Studio retains a design scope, the Part Studio
definition retains its final bodies and design scope; each bound instance
places that Part Studio definition, with a named representation listing its
body when the Part Studio holds more than one final body. Unresolved part
references retain unstated part definitions without studio history. A body
belongs to one definition. When a Part Studio scope spans several embedded
definitions, each feature states its owning definition in `Feature.component`.

A `subAssemblies` or `parts` record whose reference equals an earlier record's
defines nothing new. The later record is the same definition when its fields
outside the reference fields equal the earlier record's; otherwise the later
record is ignored and the earlier record defines the reference, and the
later record charges `assembly.record-repeated` (Warning). A repeated
record does not change the count of parts in a Part Studio or the count of
parts with one name.

An `assignVariable` feature with `mode` `ASSIGNED` stores its identifier in
`name`. `variableType` selects `lengthValue` for `LENGTH`, `angleValue` for
`ANGLE`, `numberValue` for `NUMBER`, and `anyValue` for `ANY`. Each selected
quantity stores an `expression`; a numeric cache uses `value` and `units`.
`ANY` can state a scalar, a length, an angle, or a value of another type.
Each assignment keeps a separate design parameter. A `#name` term reads the
last preceding assignment of that name, including in a reassignment expression. Arithmetic
operators `+`, `-`, `*`, and `/` and parentheses compose quantity expressions.
When `mode` is explicitly `ASSIGNED`, measurement selectors, operands, and
results have no effect. They do not charge a parameter loss. A `value` row
with the same expression, stored value, and units as the selected quantity
is an alias of that quantity.

### Face edit controls

`moveFace` stores `outputType` (`MOVE`, default; `CREATE`) and
`moveFaceType` (`OFFSET`, default; `TRANSLATE`; `ROTATE`). `moveFaces` is
the face query list for `MOVE`. `surfacesAndFaces` is the face or sheet-body
query list for `CREATE`. Both query lists default to empty.

`limitType` is `BLIND` (default) or `UP_TO_ENTITY` for offset and
translation. `translationDistance` and `offsetDistance` are length
quantities with defaults of 0.005 meter. `angle` is an angle quantity with a default of zero degree.
`oppositeDirection` defaults to false and reverses the signed amount.
`direction` is a single query for translation; `axis` is a single query
for rotation. Their defaults are empty query lists. Direction references
include lines, circular geometry, surfaces of revolution, mate connectors,
and planes. Axis references exclude planes.

`limitEntity` selects a plane or vertex for translation to an entity.
`limitQuery` selects the offset limit. `hasOffset` defaults to false;
`offset` defaults to zero meter; `oppositeOffsetDirection` defaults to true.
`reFillet` defaults to true for `MOVE`.

`modifyFillet` stores the face query list `faces`, initially empty, and
`modifyFilletType` (`CHANGE_RADIUS`, default; `REMOVE_FILLET`).
`CHANGE_RADIUS` uses the length quantity `radius`, default 0.005 meter,
and the boolean `reFillet`, default true. The selected faces are modifiable,
non-planar faces outside sketches and construction geometry.

### Loft parameters

A `loft` stores solid sections in `sheetProfilesArray.items`, with each item's
`parameters` containing `sheetProfileEntities`. Surface and thin sections use
`wireProfilesArray` and `wireProfileEntities`. Array order defines section
order, and each section resolves its own sketch and plane. Two or more sections
form a loft design operation; unsupported section controls record a loss
naming the control. `bodyType` selects `SOLID`, `SURFACE` or `THIN`. Solid `operationType` selects
`NEW`, `ADD`, `REMOVE` or `INTERSECT`; `surfaceOperationType` selects `NEW` or
`ADD`. `makePeriodic` closes the loft. `trimEnds` ends it at its end sections.

`startCondition` and `endCondition` select `DEFAULT`, `NORMAL_TO_PROFILE`,
`TANGENT_TO_PROFILE`, `MATCH_TANGENT`, `MATCH_CURVATURE`, `NORMAL_DIRECTION` or
`TANGENT_DIRECTION`. `startMagnitude` and `endMagnitude` store scalar derivative
magnitudes. `addGuides` enables `guidesArray.items`; each item contains
`guideEntities`, `guideDerivativeType` and `guideDerivativeMagnitude`.
`trimGuidesByProfiles` trims guides at the profiles.

The `cplaneType` values are `OFFSET`, `PLANE_POINT`, `LINE_ANGLE`, `LINE_POINT`,
`THREE_POINT`, `MID_PLANE`, `CURVE_POINT` and `TANGENT_PLANE`. `entities` stores
the construction selections. `offset` stores a length and `angle` stores an
angle. `oppositeDirection` reverses the offset distance.

### Pattern parameters

`linearPattern` and `circularPattern` use `patternType` values `PART`,
`FEATURE`, and `FACE`. `entities` selects part seeds. Face seeds use
`faces` or `entities`. `instanceFunction.featureIds` lists feature seeds in order.
`reapplyFeatures` selects regeneration of feature instances.
For linear and circular feature patterns, `fullFeaturePattern: true` selects the whole
feature. `fullFeaturePattern: false` selects only its new geometry; the reader
decodes whole-feature copies and charges `history.parameter-not-projected` for
the parameter. Feature seeds select results of preceding timeline features.

An unresolved linear pattern seed names its feature id. An unresolved linear
pattern direction names its parameter.

A linear pattern stores `directionOne`, `distance`, and `instanceCount`.
Older stored features use `direction` for the first direction.
When both parameters are present, `directionOne` selects the first direction.
`hasSecondDir` enables `directionTwo`, `distanceTwo`, and `instanceCountTwo`.
`oppositeDirection` and `isCentered` control the first run.
`oppositeDirectionTwo` and `isCenteredTwo` control the second run.
A first or second direction that selects a default plane or an earlier plane
feature uses the normal of that plane.
The normals of `Top`, `Front`, and `Right` are +Z, -Y, and +X.
The direction retains its selection. A true opposite-direction flag reverses the
selected direction; the reader states a `Flip` step and the reversed value.
A circular pattern stores `axis`, `angle`, and `instanceCount`.
`equalSpace: true` makes `angle` the total angular extent, a `Span`;
a full turn distributes the instances around the axis without a repeated
endpoint. With `equalSpace` false, `angle` is the increment between instances, a
`Pitch`. `oppositeDirection` reverses the angular sense, a `Flip` step of the axis.
A pattern or revolve `axis` query that selects one cylindrical face takes the
axis of that face's cylinder: the stored surface `origin` and `axis` in the
rollback state before the feature. A revolve that takes its axis from a face
depends on the rollback producer of that face. A linear or circular `PART` pattern with
`operationType` `ADD`, a stored `defaultScope` row with the value false and an
empty `booleanScope` merges into no body, so its instances stay new bodies, as
with `NEW`. Without a stored `defaultScope` row, the default scope applies and
the pattern stays unresolved.

Part patterns store `operationType` values `NEW`, `ADD`, `REMOVE`, and
`INTERSECT`. `defaultScope` and `booleanScope` select the merge scope.

### Split and face deletion parameters

For `split` and `splitPart`, `splitType` selects the target class. `PART` cuts bodies selected
by `targets` with the `tool` query. `keepTools` retains the tool, and
`extendToCompletion` extends the tool through the targets. An absent
`keepTools` means false. With false retention, sheet and wire body tools are
consumed. Plane and sketch tools remain because they are construction entities.
Face and edge tools select subentities; their owning bodies remain.
Without a tool-class hint, the decoder accepts two tool forms: every `tool` ID
resolves to a face, or every `tool` query selects the `SWEPT_BODY` `BODY` of
an earlier `NEW` surface extrude. Face IDs and every `targets` ID must resolve
at the feature input. A sheet ID that no rollback state lists, also not the
state directly after its surface extrude, does not show that the sheet was
consumed: the decoder reads the sheet as present and charges
`history.split-tool-state-assumed`. It does so only when that extrude is typed
and not suppressed. A sheet that the state after its extrude lists and the
feature input omits stays refused. Other selections remain unresolved and name
`tool` or `targets`. A solid tool, or any other unclassified tool, requires
`keepTools` true. An absent `keepBothSides` keeps
both sides. `keepBothSides` false keeps the front side when `keepFront` is true
and the opposite side when it is false; an absent `keepFront` is then read as
false. The decoder reads the front side as the side the tool's oriented
normal points to and charges `history.split-side-assumed` for each one-side
split (ONSHAPE-042).
A single construction-plane creation query names the plane feature as the tool.
The plane must precede the split, be unsuppressed, and have a resolved frame.
Default planes use the same rule. A plane tool for `PART` still requires every
target body to resolve at the feature input.
`FACE` cuts `faceTargets` with
`faceTools`. A plane tool uses intersection. A stored `projectionType`,
`directionQuery` or `useSketchPlaneDirection` has no effect on a plane tool.
The front side of the default plane `Front` is the side of its normal `-Y`.
Other tools with no `projectionType` remain unresolved. `projectionType` selects `NORMAL_TO_TARGET` or `DIRECTION`.
`DIRECTION` uses the sketch normal when `useSketchPlaneDirection` is true;
otherwise `directionQuery` supplies the direction. Active `useTrimmed` and
`keepToolSurfaces` controls require an unresolved operation. Unread parameters
receive `history.parameter-not-projected` losses.

For `deleteFace`, `entities` selects the faces. `deleteFaceType` selects gap
closure: `HEAL` extends adjacent faces, `CAP` adds a closing face, and
`LEAVE_OPEN` leaves an open sheet. `includeFillet` expands the selection to
adjacent fillets.

### Surface feature parameters

`offsetSurface` stores the query list `surfacesAndFaces`, the length `offset`,
and the Boolean `oppositeDirection`. The operation creates a sheet copy. The
signed offset follows the oriented face normal; `oppositeDirection` reverses
its sign.

`extendSurface` stores `entities` and `tangentPropagation`. `endCondition`
selects the extension bound. `BLIND` uses `extendDistance` and
`oppositeDirection`. Target bounds use `targetPart`, `targetFace`, or
`targetVertex`; `hasOffset`, `offset`, and `offsetOppositeDirection` state a
target offset. `maintainCurvature` selects the continuation control.

`fill` stores an `edges` array. Each item has `entities`, `continuity`, and
`adjacentFaces`. `addGuides` enables `guideEntities`. `constraintMode` and
`sampleSize` control the fit. `boundarySurface` stores `uProfilesArray` and
`vProfilesArray`; each item holds profile entities, an end condition, a
magnitude, a reference, and a direction. `ruledSurface` stores `edges`,
`ruledType`, direction and angle controls, `distance`, `referenceFaces`, and
`vertexOverrides`. Overrides carry a vertex, direction, angle, boundary, and
distance controls. `cornerType` selects the corner treatment.
The design projection (section 3.2) does not type these three features and
keeps their stored parameters. A `fill` charges
`surface.fill-boundary-unresolved`, because its edge groups do not state the
boundary traversal and the support-side conditions. A `boundarySurface` charges
`surface.boundary-network-unsupported`, because its two profile arrays have no
admitted CADIR surface network form. A `ruledSurface` charges
`surface.ruled-frame-unsupported`, because its station frames, corner treatment
and vertex overrides have no admitted line-section form.

Surface extrusion and revolution use `bodyType: SURFACE` and
`surfaceEntities`. `surfaceOperationType` selects `NEW` or `ADD`;
`defaultSurfaceScope` and `booleanSurfaceScope` state the merge scope. With
`NEW`, the operation creates a sheet body and the scope is inactive. With `ADD`,
the sheet is sewn into the sheets of the scope. This also applies to a surface
loft. An extrusion with no `surfaceOperationType` creates a sheet body; a
revolution or a loft without it stays unresolved.

A surface extrusion takes `SKETCH_ENTITY` `EDGE` queries in `surfaceEntities`
as its profile curves. The curves belong to one sketch and form an open chain or
a closed curve. A `BLIND` bound with `symmetric` true takes `depth` as the total
distance, centered on the sketch plane; with `symmetric` false, the sheet starts
at the sketch plane. A selected sketch point and a deterministic ID without a
sketch query stay unresolved.

### Solid feature parameter forms

`fillet` stores its edge query in `entities`, with `filletType` `EDGE`,
`crossSection` `CIRCULAR`, `blendControlType` `RADIUS` or `WIDTH`, and the
default `radius`. With `isVariable` false, `radius` is the constant radius of
the edge set. A constant-radius fillet that states no `crossSection` takes
`CIRCULAR`, the default of the enumeration, and charges
`history.fillet-cross-section-assumed`; a variable fillet states it.

With `isVariable` true, `vertexSettings` is an array whose items state
`vertex` (a query that names one edge end vertex) and `vertexRadius`, and can
state `vertexOtherRadius`, `variableMagnitude`, `variableRho`, and
`vertexFlipAsymmetric`. The reader decodes the circular variable form: `RADIUS`
control, `smoothTransition`, `tangentPropagation`, `isAsymmetric`, and
`vertexFlipAsymmetric` false, empty `pointOnEdgeSettings`, and a literal
`vertexRadius` in each item. `vertexOtherRadius`, `variableMagnitude`, and
`variableRho` act only on asymmetric or conic sections; the reader does not read
them in this form. A stored edge states its start and end vertex ids, in the
direction of the edge. Each selected edge makes one set. An item gives its
`vertexRadius` to every end of a selected edge that the item's vertex names.
A false `smoothTransition` states a linear radius between the two ends. An edge
with no end that an item names keeps the constant `radius`. An end that no item
names, on an edge whose other end an item names, takes `radius` and charges
`history.fillet-end-radius-assumed`. The reader refuses a vertex that is not an
end of a selected edge, two items that name one vertex, an edge without two
distinct end vertex ids, a `vertexRadius` formula, and an item parameter outside
this form. A feature parameter outside this form charges
`history.parameter-not-projected`.

`deleteBodies` stores its body query in `entities`. The
`compositePartOption` value `DELETE` removes the selected bodies;
`DISSOLVE` is a distinct composite-part operation. `nonCompositeEntities`
is a separate query list. A `compositePartOption` other than `DELETE` charges
`delete-bodies.form-unsupported`.

`transform` stores its body query in `entities` and its mode in
`transformType`. `TRANSLATION_3D` stores the three length components in
`dx`, `dy`, and `dz`. `ROTATION` stores the axis query in
`transformAxis` and the angle in `angle`; `oppositeDirection` reverses
the angle. `makeCopy` leaves the selected bodies and adds one transformed
copy. A `transformType` other than `TRANSLATION_3D` or `ROTATION` charges
`transform.form-unsupported`.

`mirror` stores `patternType` as `PART`, `FACE`, or `FEATURE`. The seed query is
`entities` for parts and `faces` for faces. `mirrorPlane` selects the
reflection plane. The reader resolves default planes, earlier active mapped
`cPlane` frames, and planar faces in rollback body details. Face origins use
model millimetres. An in-plane axis is selected perpendicular to the surface
normal; rotation about this normal does not change the reflection. Queries
with readable picks and no resolved frame retain the typed mirror
and charge `mirror.plane-unresolved` with the query kind. A query with no
source reference charges `mirror.form-unsupported`.
A part mirror with `operationType=NEW` creates separate
bodies. FEATURE mirrors select preceding typed, unsuppressed features through
`instanceFunction` and create one reflected instance about `mirrorPlane`.
The feature seeds use the identical pattern method. `reapplyFeatures=true`
requires an instance evaluation order and remains unresolved. A `patternType`
other than `PART`, `FACE` or `FEATURE`, or a part or feature mirror with
another `operationType`, charges `mirror.form-unsupported`.

`thicken` stores its surface query in `entities`. With `midplane=true`,
`thickness` is the total symmetric thickness. Otherwise `thickness1`
and `thickness2` are the normal and opposite-normal offsets;
`oppositeDirection` exchanges their sides. `keepTools` retains the source
sheets. `operationType`, `defaultScope`, and `booleanScope` specify the
result Boolean. A `true` `keepTools` has no typed thicken disposition and
charges `thicken.form-unsupported`.

`chamfer` stores `chamferType` as `EQUAL_OFFSETS`, `TWO_OFFSETS`, or
`OFFSET_ANGLE`, default `EQUAL_OFFSETS`; the edge query in `entities`; and
`tangentPropagation`, default false. `EQUAL_OFFSETS` stores `width` and
measures it on both faces of each edge. `TWO_OFFSETS` stores `width1` and
`width2`, one on each face of the edge. `OFFSET_ANGLE` stores `width` and
`angle`; `width` is measured on one face and the chamfer leaves that
offset edge at `angle`. For the two sided types, `oppositeDirection`
(default false) exchanges the two faces: `width1` and `width` move to
the other face and `width2` moves to the first face. `oppositeDirection`
has no effect on `EQUAL_OFFSETS`.

`draft` stores `draftFeatureType`, `neutralPlane`, `draftFaces`,
`pullDirectionEntity`, `partingEdges`, `angle`, and pull-side flags.
`rib` stores `profiles`, `parts`, `thickness`,
`ribExtrusionDirection`, `oppositeDirection`, `hasDraft`,
`draftAngle`, `draftOpposite`, `extendProfilesUpToPart`, and `mergeRibs`.
`enclose` stores its boundary query in `entities`, its result Boolean in
`operationType`, `defaultScope`, and `booleanScope`, and tool retention
in `keepTools`.

The design projection (section 3.2) does not type `draft`, `rib` or `enclose`. A
`draft` charges `draft.form-unsupported`, because the sign of the draft angle
and the pull-side convention are unresolved. A `rib` charges
`rib.form-unsupported`, because the rib merge scope and the wall-side
convention are unresolved. An `enclose` charges `enclose.cells-unresolved`,
because the enclosed cells have no containing-point selections.

A `helix` feature uses `axisType=AXIS` and `startType=START_POINT` to
select an axis line and a start point. The axis direction sets the advance
direction. `oppositeDirection` reverses that direction. The start point
sets the radius and the axial origin. `pathType=TURNS_PITCH` stores
`revolutions` and `helicalPitch`; their product gives the height.
`TURNS` with `endType=HEIGHT` stores turns and height; height divided by
turns gives pitch. `PITCH` with `endType=HEIGHT` stores pitch and height;
height divided by pitch gives turns. `handedness=CW` turns clockwise when
viewed from the start along the advance axis; it maps to IR `Hand::Right`.
`CCW` maps to `Hand::Left`. The right-hand rule fixes the IR turn as the
helix advances along its placement z axis.
A `helix` feature is a curve feature with a helix definition, which holds the
two driven quantities. A following solid sweep can select the edge of the helix
as its whole path. The design states it as a sweep whose path is the result of
the helix feature, with the profile controls of any other sweep path.
Surface and circle axis types, angle starts, endpoint limits, radius changes,
and round-up flags retain native forms.

A `helix` record with no `axisType` and an `entities` query list selects a
cylindrical face as its axis. `helixType=TURNS` stores `revolutions`;
`helicalPitch` is also stored and states no value of the helix. The helix
radius is the face radius, and its height is the axial extent of the face
boundary edges. The helix starts at the end of that extent that lies lowest
along the advance direction and advances along the stored face axis;
`oppositeDirection` reverses the advance direction and moves the start to the
other end. `startAngle` must equal zero; the zero-angle direction is the cross
product of the world axis with the lowest axis component (the first on a tie)
and the stored face axis. `handedness` keeps the meaning that is stated above.
The decoder stores the height as a literal and charges
`history.helix-face-frame-assumed`, because the stored data does not state the
advance direction or the zero-angle direction. Other `helixType` values and a
`startAngle` other than zero retain native forms.

The path of a helix sweep is the helix edge. A path query
`dummyQuery(id+"<helix>.opHelix",EntityType.EDGE)` selects it, as does the
`CREATED_BY` form with operation `<helix>.wireOp`. A plain `dummyQuery` has an
optional third numeric argument, which the reader keeps as `dummyParameter`;
the vertex at the end of a helix has the value `1`.

## Sheet-metal controls

`sheetMetalStart` selects its construction with `process`. `THICKEN` uses
`regions`, `thickness`, and `oppositeDirection`. `EXTRUDE` uses `sketchCurves`
and the extrusion bounds. `CONVERT` selects existing parts. `radius`,
`kFactor`, and `minimalClearance` carry shared sheet-metal settings.
The radius is the inside bend radius. The K-factor sets the neutral layer
within the thickness. The minimal clearance supplies the gap for hems that
select a minimal-gap control. `kFactor` sets the bend allowance only when
`bendCalculationType` is absent or `K_FACTOR`. With another value the rule
states no allowance, and `kFactor` charges `history.parameter-not-projected`.

`sheetMetalFlange` selects `edges`. `limitType = BLIND` uses `distance`.
`angleControlType = BEND_ANGLE` uses `bendAngle` and `oppositeDirection`.
`flangeAlignment` takes `INNER`, `OUTER`, `MIDDLE`, or `BEND`.
The decoder reads `OUTER` as the outer face of the flange on the selected edge,
so the material lies inside it, and `INNER` as the inner face there, so the
flange adds its thickness outside the edge. `MIDDLE` places the bend tangent to
the side face. At a right angle, the decoder reads `distance` from the
intersection of the outer faces. It states no height datum for another angle.
Each of the `OUTER`, `INNER` and right-angle readings charges
`sheet-metal.flange-placement-assumed` (ONSHAPE-4440).
`useDefaultRadius` selects the shared radius; otherwise `bendRadius` is active.
An absent `isPartialFlange` is read as a full-edge flange and charges
`sheet-metal.controls-assumed`. Partial flanges with bounding entities stay
native because the flange width fields cannot state those bounds.

`sheetMetalHem` selects `edges`. `hemType = STRAIGHT` uses `length` and
`useMinimalGapForStraight`; an explicit inner radius gives half the gap.
`ROLLED` uses `innerRadius` and `angle`. `TEAR_DROP` uses `innerRadius`,
`length`, and `tipGap` when `useMinimalGapForTipGap` is false.
`useMinimalGapForStraight` and `useMinimalGapForTipGap` select
`minimalClearance` as the gap.
`hemAlignment` places the fold: `OUTER` starts the fold at the selected edge,
and `IN_PLACE` keeps the fold tangent to the edge's side face. The reading of
`OUTER` is assumed and charges `sheet-metal.hem-placement-assumed`. The decoder
refuses a hem with no `hemAlignment` or another value as a native form.
`oppositeDirection` controls the fold direction.

A `sheetMetalStart` extrusion takes its travel and its two ends from the same
rows as an extrude. `oppositeExtrudeDirection` turns the travel against the
profile normal. `secondDirectionOppositeDirection` is relative to the profile
normal and not to the travel: when it is false, the second end lies against the
normal. A CADIR contour flange has no direction and measures its span along the
profile normal, so the decoder exchanges the two ends of a turned travel.

`sheetMetalCornerBreak` selects corners with `entities`. `allowEdgeOverflow`
must be false; `keepEdges` is then inactive. `blendType = FILLET` with
`crossSection = CIRCULAR`, `blendControlType = RADIUS`, and `isAsymmetric`
false breaks each corner with a round of `radius`. `blendType = CHAMFER` with
`chamferType = EQUAL_OFFSETS` and `chamferMethod = FACE_OFFSET` cuts each
corner with equal legs of `width`. The parameters of the other blend form are
inactive. The decoder refuses conic or curvature sections, width control,
asymmetric rounds, edge overflow, `TWO_OFFSETS`, `OFFSET_ANGLE`, and
`APEX_RANGE` as native forms. An absent `crossSection`, `blendControlType`,
or `isAsymmetric` is read as a circular symmetric radius form and charges
`sheet-metal.controls-assumed`.

Sheet-metal geometry replay is unresolved independently of design operation
projection. Its report states that distinction. Shared `OBROUND` bend relief
states its shape; scale controls stay native because their length basis is
unresolved. Any other `defaultBendReliefStyle` stays a native option and
charges `history.parameter-not-projected`.

`sheetMetalUnfold` with `unfoldAll = true` flattens every bend about the face
that `holdEntity` selects. The IR unfold has no part field, so `partToUnfold`
stays a native option and is reported as not projected. The decoder refuses
`unfoldAll = false`, an absent `unfoldAll`, and an empty `holdEntity`, because
no stored parameter names the bends or the fixed face.

`sheetMetalRefold` folds back the bends that `toRefold` selects. The decoder
refuses an empty selection.
### Query contradiction checks and dependency identities

Dependency queries expand `qCompressed` payloads recursively through `UNION`
`subqueries`. Contradictory fields between an outer query record and a resolved
inner record, or across nested `UNION` parents and leaves, refuse the query
with a named loss reason. Queries that carry explicit `featureId` or
`operationId` identities retain them separately from geometric operation picks
in the operation or sketch `source_settings` (`onshape:dependency_feature_ids`
and `onshape:dependency_operation_ids`), while geometric selections keep
`Anchor::Input`, `PickTarget::Native { within }`, and native operand IDs
resolved at the consumer feature's input state. A later topology-changing
feature never alters an earlier consumer's face selection or input evaluation
anchor.

### Fillet overflow controls

Circular edge fillets inspect `allowEdgeOverflow`. Omitted and `true` values
emit `BlendControls.overflow = Some(Overflow::Default)` without reporting an
unprojected parameter loss. Explicit `false` emits
`BlendControls.overflow = Some(Overflow::KeepEdge)` and projects non-empty
`keepEdges` queries into `BlendControls.keep`.

### Directed trimmed sketch regions

Region recovery trims line, circle, arc, and ellipse boundary edges against
solving line and conic intersections using scale-aware tolerances, tangency
constraints, `INTERSECT` side tags, `clockwise` direction reversal, and
circle angle-seam crossings. Construction curves are rejected as physical
region boundaries and cannot supply trimming intersections; degenerate or
ambiguous intersections and overlapping interiors are refused. Repeated region
deterministic IDs deduplicate when their resolved boundary loops agree and
refuse when they conflict. Canonical circle-angle `ORDER` crossing selection
records `sketch.region-crossing-order-assumed`.

An `INTERSECT` vertex of a line boundary edge can name more than two sketch
curves, as at a point where a mirrored copy and its source meet. The edge
curve must appear once among the names. Every other named line must cross the
edge at one common parameter; a named line parallel to the edge must touch the
edge at that point. A mixed vertex with a conic keeps the `ORDER` rule over the
points that all named curves share. Curves that share no point refuse.

A region query can list only part of the region boundary. After the listed
edges chain, the walk can leave exactly one open end and one open start. The
vertices there name the sketch curves through them. The boundary closes along
one line that both vertices name, along the two named lines that meet between
the vertices, or along the two named lines and one further sketch line that
crosses both. The closure applies only when exactly one such choice exists and
no non-construction sketch curve crosses the interior of a closing segment. The
reader records `sketch.region-boundary-inferred`. More than one gap, no choice,
several choices and a crossing curve refuse. Regions from more than one sketch
stay unsupported.

A region query can list one whole, untrimmed edge of a closed source loop. When
the directed side of the edge lies inside the loop, the region is that loop
with the loops directly inside it as holes, and the reader records
`sketch.region-boundary-inferred`. An open curve that touches no other sketch
curve does not partition the face. A directed side outside the loop, loops
nested more than one level inside it, another loop that crosses it or meets it
from inside, and an open curve that touches another curve refuse, except as the
conic rule below states. A loop that only touches it from outside does not
change the region.

A region query that stores no deterministic id, and resolves to one face
description, selected no face when the bundle was captured. It adds no region,
and the reader records `sketch.region-query-empty`. When several queries store
the same id, the id names one face. A description that the reader cannot state
does not refuse the selection when another description of the same id decodes;
the reader records `sketch.region-alternate-unread` and does not check the
undecoded description against the decoded region. The feature dependency of
such a description is the producer that the decoded description of the same
ids names. A description of an id that no description decodes refuses.

A conic boundary edge that lists one `INTERSECT` vertex without order data
names one arc of a conic that other curves meet. The reader reads the face on
the stated side of the whole source loop of that conic, by the rule above. An
open curve that touches no other sketch curve is clear. An open line that does
not enter that face is clear: it meets the loop only at its own ends and lies
outside it, or it lies inside a hole. Any other open curve refuses. A vertex that stores order data keeps the trimming
refusal.

A boundary that lists lines closes by a walk when the listed intervals chain
to one open end and one open start and the whole-loop-edge rule above names
no face. The walk also applies when the source loops tie or a listed edge
stores trimming vertices. Stored trimming intervals stay unchanged.
Non-construction source lines split at line
crossings, endpoints on a line, and listed interval endpoints. This subdivision
supplies the graph for the closing walk and the interior-component check.
An interior tree attachment does not split an emitted listed boundary use.
A listed use that covers its whole source interval stays one whole use,
including at such attachments. Stored trimmed uses keep their stated intervals.
The region lies on the side of the directed listed edges. At each vertex the walk takes
the line piece that turns furthest toward that side. Pieces that retrace the
incoming direction are excluded, including subdivisions of the incoming line.
Repeated pieces through
the same two vertices count once. No two pieces may tie for that turn. The
walk must reach the open start, and no sketch curve may cross a walked piece.
A chosen piece of a listed line, an arc, or a dead end leaves the boundary open.
An unused listed continuation that does not win the turn does not refuse it.

Interior line pieces do not partition the face when each connected component
is a tree with at most one attachment to the boundary. The sketch keeps those
lines; the boundary does not use them. An interior cycle or a component with
two boundary attachments refuses. An arc, a circle, or an ellipse that runs
through the inside of the walked face also refuses, where its contacts with the
boundary are boundary vertices too. A curve that only touches the boundary from
outside does not refuse. The reader records
`sketch.region-arrangement-assumed` for this reading of a walked face and
`sketch.region-boundary-inferred` for the added boundary. A boundary that the
walk cannot close keeps its precise refusal.

A solid extrude can select planar faces of an earlier body. `makeQuery`
scripts with `CAP_FACE`, `SWEPT_FACE`, or `SPLIT` select the stored
`deterministicIds` in the rollback state before the extrude. Each face pick
keeps the rollback producer as its dependency. The positive direction is the
oriented face normal, not the sketch normal. `oppositeDirection` reverses it.
The decoder assumes that face-level `orientation: true` keeps the surface
normal and `false` reverses it. It records `extrude.face-orientation-assumed`;
the sign relation remains open in ONSHAPE-040. The native face profile keeps
this orientation under rebuild. Missing ids, non-planar faces, and faces
outside one plane refuse with `extrude.body-face-unsupported`. A face without
its stored face orientation also refuses. `UP_TO_NEXT` from a body face still refuses.
When `hasExtrudeDirection` is true, the direction stays unresolved and the
reader records a parameter loss. Thin extrudes use `wallShape`; an empty
inactive `entities` query list does not select a body-face profile.
Other scripts outside the stated query forms refuse with their own reason.

A non-construction curve with a free end is in no source loop, and neither is
a curve whose end is free when such curves are left out. Source loops can tie:
more than two of the other curves end at one vertex, as where rectangles share
a corner and overlap along a line. The curves then form no separate rings. A query `qSketchRegion(sketch, true)` that
stores deterministic ids reads such a sketch as follows. The non-construction
curves split where another curve crosses, meets or overlaps them. Each piece
must bound a face, so no curve end may lie free. A piece that bounds no face
can join an inner loop to an outer loop. No face may lie inside another,
because the filter removes the inner one. The query selects the whole sketch
when the count of stored ids equals the count of bounded faces. A different
count, a curve that is not solved, a piece that bounds no face, a face inside
another, or no stored ids keep the feature native. The count is the only check of
the reading, so the decoder charges `sketch.region-tied-loops-assumed`. The
decoder does not map a single id to a face.

A revolve axis can be any solved sketch line, including a line a sketch mirror
produced; a construction flag is not required.

A revolve ends at `angle` from the profile. With `hasStartBound` and a `BLIND`
`startBound`, it starts at `angleBack`. The decoder measures both angles in the
direction of the turn, as the public `opRevolve` documentation does for its two
angles. A start at or past the end lies one turn earlier: `angle` 90 degrees with
`angleBack` 330 degrees turns 120 degrees. The reading charges
`history.parameter-not-projected` (ONSHAPE-4441).

### Captured variable tables and references

Captured `variables.json` tables and `variableStudioReference` timeline features
project typed `DesignParameter` records (`name`, `kind`, `definition`, `value`)
before dependent features. Empty `documentId`, `versionId`, or `referenceId`
fields resolve as local or same-document references; external references
require a pinned version and captured snapshot (`history.variable-table-mismatch`
or `history.variable-table-missing`), projecting `RefTarget::External` against a
`Storage::External` product definition and reference metadata in
`source_settings`. A row whose value is not a length, an angle or a number, a row
of another type, and a row without a name charge `record.malformed`; the other
rows project. A variable that a reference names and its table does not list
charges `history.variable-table-missing`. A name that charges either loss has no
readable binding until a later feature binds it. A reference whose
`entireVariableStudio` is false selects the names in `variableNames`. Without
that list it selects no variable, and the absent list and each entry that is
not a name charge `record.malformed`. A reference that binds none of its variables
charges the loss for the feature too. Duplicate or cross-source ambiguous variable names record
`history.variable-ambiguous` and block downstream binding. Final snapshots in
`variables.json` and `featurescript.json` never satisfy an earlier unavailable
forward reference.

The Part Studio table lists the variables that `assignVariable` features
assign and the variables that no feature assigns. `position` of a variable
with no owner is its row in that table. An assigned variable that the table
does not list, or that two features assign, has no `position`. Without a
captured table, `position` of an assigned variable is the position of its
feature in the history.

A quantity row with an `expression` stores `value` `0.0` as a placeholder. The
decoder does not read that zero as the evaluated value. A variable that one
unsuppressed feature assigns takes its evaluated value from its row in the Part
Studio table. The table states the last value only, so a name that two
unsuppressed features assign takes no value from it. An assignment whose `mode`
is not `ASSIGNED` counts, because the table then can hold its result. A
suppressed assignment does not count and takes no value from the table.

### Malformed history records

A `booleanScope` whose `queries` value is not a list stays native and charges
`onshape/history.scope-malformed`. The reader does not select a default body
scope for it.

### Part Studio rollback evaluations

For each captured rollback index before a decoded feature, the reader adds a
`design.evaluations` state after the last earlier feature that can change the
state, or at the timeline start when no such feature precedes it. A rollback
index whose position an earlier index already gave, or whose position is a
current state of the Part Studio, adds no state. A rollback response stores
each state in full. The first state has an empty base. Each later state has the
state before it as its base, as `docs/cadir-v11.md` states for a format that
stores each state in full. Onshape gives each body, face, edge, and vertex a
persistent id, and a record keeps that id in every state. A record whose id and
content the base holds is shared and not stored again. The delta stores each
new or changed record, lists each record of the base that the state does not
hold in `removed`, and sets the owner of each new body. Each body, face, and edge
of a state, and each retained vertex, has a name entry whose
native name is its Onshape id, so a consumer that looks up an Onshape id finds
the record in the state. A vertex taken from an edge's stated end points has no
name entry. The delta stores each new or changed entry, and removes the entry
of each record that the state does not hold. An empty response gives
a stored state that holds no bodies. Evaluation ids use the Part Studio path and
rollback index.

Body records use a general region and shell to retain face and edge ownership.
A vertex with no retained edge is a free vertex of its body shell. In a body
that is not a `POINT` body, it also charges
`onshape/history.evaluation-vertex-unowned`, with its native id as the subject.
Each retained edge that no retained face loop uses is a wire member of its
body shell. Each retained face
names that shell. These ownership rules also apply to stored rollback states.
Each stored vertex keeps its point in millimetres, and an edge keeps the end
vertices that its record lists. An edge that lists no end vertices takes the
`startPoint` and `endPoint` of its `geometry` as two vertices whose ids are the
edge id with `/start` and `/end`; a closed circle whose two points are equal
keeps no vertex. An edge on an open carrier that states neither is left out of
the state. Stored face loops retain coedge order, repeated uses of an edge,
and outer-loop roles. A loop with a missing edge or orientation stays out of
that face's boundary; the other loops remain. The face is partial in that case,
or when it has no nonempty stored loop. Boundary losses name each affected
face or omitted edge and state the fields the exporter must store. Each body
has a separate boundary loss for its general region and shell grouping;
that loss does not mark retained face loops or edge endpoints incomplete.
A loss with the same subject and text in several states is reported once.

Coedges take `orientation` false as reversed and true as forward relative to
the edge carrier. Uses of each edge form a radial ring in stored occurrence
order. These readings charge `onshape/history.evaluation-coedge-sense-assumed`.
Plane and cylinder surfaces and line, circle and ellipse curves retain their
analytic carriers in
millimetres. Three readings are assumed. Each one charges its loss once per
decode, with the subject `Part Studio rollback states`, when a state uses it:

- A face takes the reversed sense where its `orientation` is `false`, and the
  forward sense otherwise. The relation of `orientation` to the surface normal
  is open in ONSHAPE-040. Loss: `onshape/history.evaluation-face-sense-assumed`.
- A plane stores no in-plane axis, and a cylinder or circle stores no reference
  direction. The reader takes the axis crossed with the x axis, or with the y
  axis where the absolute x component of the axis is 0.9 or more. Loss:
  `onshape/history.evaluation-reference-direction-assumed`.
- A cylinder takes its stored `axis` as the cylinder axis, as a sampled
  cylinder does. Loss: `onshape/history.evaluation-cylinder-axis-assumed`.

An unreadable state reports
`onshape/history.evaluation-unresolved`. The existing response row limits apply.

### Suppressed selections

A suppressed feature keeps its typed operation, its parameters and its
suppression flag. Its selections refer to the state before the feature, which
is found as for an active feature: the rollback response at its index, or the
final snapshot topology with `onshape/snapshot.input-state-assumed`.
A deterministic id that names an entity of that state carries the witness of
that entity. An id that names none stays a native pick without a witness.

In the selections of a fillet, chamfer, shell, sheet-metal feature or surface
feature, in the `scope` of a hole and in the `booleanScope` of a Boolean, a
query with an expression and no deterministic id is a native pick named by the
stored query text; the decoder does not select an entity for it. Another
selection with such a query is unresolved, as it is for an active feature: a
split, a face deletion and a construction plane stay native operations.

A suppressed feature makes no result, so a control or a selection that the
history replay cannot resolve is not a failed step. Where the operation is
typed, the loss is `onshape/history.parameter-not-projected`, and it names the
unresolved id or the parameter. A parameter that the operation needs and the
feature does not store charges the same loss. Later features read the body without a change
from the suppressed feature, and no entity has it as its producer.
