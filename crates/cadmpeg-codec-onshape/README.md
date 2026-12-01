# cadmpeg-codec-onshape

Read `.onshape-bundle` version 1 into CADIR v11. The registry supplies the
STEP decoder. Both decoders share one decode context.

<!-- generated: capability onshape -->

Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#onshape-bundle)).

<!-- /generated: capability onshape -->

The [bundle contract](../../docs/formats/onshape.md) defines the manifest,
canonical paths, consistency rules, units and bounds. Admitted nonempty member bytes
are embedded as assets. Empty members carry `container.empty-member`. Unsupported history carries stable `onshape/*`
loss codes.

Tests build ZIP members from synthetic response shapes in Rust. The six
builders cover plate/fillet, revolve, holes, hole forms, unsupported history,
and compressed default-plane regions. Their response data comes from the
reader's code-authored generators. The STEP member is built from a synthetic
CADIR solid with the cadmpeg STEP encoder. ZIP timestamps use the writer's
fixed default. Tests require an offline process.

A present thread pitch that cannot be admitted carries `onshape/record.malformed`.
The hole keeps its thread specification without pitch.

Each Part Studio states its v11 design layer. The scope is the studio's
root definition, and one ordered timeline holds a design feature for each
model feature, in `features.json` order, with the stored rollback bar. A
design feature has the id of its model feature, and a suppressed feature
keeps its definition beside its suppressed state. Sketches, extrudes of a
whole sketch, its regions, or its entities (blind, through all, symmetric,
up to next, up to a face), thin extrudes, revolves, sweeps, fillets,
chamfers, shells, holes, derived Booleans, and offset datum planes take their
typed operation. A selected face, edge, or Boolean body is a Native pick
named by its deterministic ID. A Boolean body pick names its producer
separately, and an edge pick carries the edge's stored sample as its witness.
Tangent propagation is one Explicit term on the selected edges with
G1 propagation. A chamfer with two setbacks reads the first on the face whose
loop runs along the edge and charges `onshape/history.chamfer-side-assumed`
(ONSHAPE-013). A feature whose record the design cannot state takes its
operation family, or its feature type where that type has no family, with
the stored parameters that have a value as native options. A loss names
the feature. A
design feature with a stored parameter that no field states is marked
`unstated`, and `onshape/history.parameter-not-projected` names the
parameter. A derived Part Studio states a linked stored operation with
the source document, version and element pin. Its captured design stays
in the model row. A sketch whose frame or curves the
design cannot state falls back to its family. Each body that one typed
feature before the rollback bar makes takes a generated name by that
feature. Variables and feature and sketch dimensions are design parameters.
An operation dimension with one literal stays literal. The reader
translates supported expressions into neutral expressions and keeps the
source text. A parameter whose literals state one unit declares it. The
parameter keeps a compatible stored numeric cache when present. The reader
retains unsupported expressions in source syntax with
`onshape/parameter.expression-text`. Sketch constraints are design relations, on point
entities for the curve ends and centres they name, and a curve end takes
the point id Onshape stores as its native name.
A thin extrude keeps a Native model operation, and
`onshape/extrude.thin-model-not-supported` names the gap; a thin design
feature that the projection refuses keeps its family and reports
`onshape/extrude.thin-not-supported`. The root Assembly states its scope: a
Joint feature for each mate, and a grounded entry for each fixed occurrence.
Session resource limits propagate to the caller. Feature annotations use the
first admitted source record for each model feature. Explicit historical
provenance passes the stored rollback producer proof, including tangent-added
edges.

Unreadable members, invalid names, encryption, unsupported compression and repeated
names carry `onshape/member.unreadable`. The first member with each name is
admitted. JSON responses with stale or malformed microversion declarations
are omitted with the same loss. `sketches.json` retains its member bytes when
its JSON or microversion is unreadable. Malformed feature arrays carry
`onshape/history.not-supported` and retain readable final geometry.

Member size, remaining bundle capacity and expansion limits give up the affected
member with `record.undecoded`. Topology row limits give up the affected rollback
table with `record.undecoded`; dependent features use Native construction and
their mapping loss. Unreadable STEP exports retain readable
history with `onshape/step.unreadable` and missing final geometry. Session
expansion, retained-byte and entity budgets remain decode errors. A bundle
with empty history and unreadable final geometry remains a decode error.
Each model decode states one root product definition, including a decode
that retains history after a STEP member failure.

Rollback edges with unsupported curves or incomplete geometric fields retain their
ids and carry `onshape/topology.edge-geometry-unsampled`. The loss names the edge
and the sampling failure. Stored-value proofs that need its geometry refuse.

The design timeline states the stored rollback bar. An absent or invalid
`rollbackIndex` states the bar after the last feature and carries
`onshape/history.rollback-unread`.

Unsupported construction plane forms carry `onshape/plane.not-supported`.
Unresolved plane quantities and supports carry `onshape/history.not-supported`.
A mapped sketch on a created datum plane with an unresolved attachment matrix
uses the support frame and carries `onshape/sketch.plane-assumed`.
