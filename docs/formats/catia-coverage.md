# CATIA V5 `.CATPart` coverage

This document applies the cumulative support ladder to the CATIA V5 reader. It
records implementation coverage and verification gates. Byte semantics belong
in [catia.md](catia.md); unresolved byte meanings belong in
[catia-open-items.md](catia-open-items.md).

## Envelopes

The reader recognizes `V5_CFV2` part documents and classifies their geometry
storage as `standard_nested`, `fbb_only`, `zero_entity`, `e5_stream`,
`float_packed_inner_no_fbb`, `inner_no_directory`, or `unknown`.

The codec score is L1. Geometry on the `standard_nested` layout (a nested
`V5_CFV2` stream with an FBB spine and the standard edge-table delimiter)
shows as extras. `unknown` is an inspection and retention envelope and
does not inherit geometry support.

These envelopes are not closed release bands. Supported CATIA release bounds,
required and optional container segments, and the admitted carrier, topology,
appearance, and feature-family matrices have not been fixed. Scores above the
current levels require those matrices and representative fixtures.

## Cumulative gates

| Level | Required evidence                                                                                                                                             | Current result                                               | Remaining gate                                                                                                                                                                                         |
| ----- | ------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| L0    | `V5_CFV2` detection; part-kind and layout classification; bounded metadata; exact preview extraction when stored                                              | Pass in implementation                                       | Representative release-band fixtures and explicit preview-present/absent coverage                                                                                                                      |
| L1    | Nested-stream, directory, segment, extent, and record navigation; layout dispatch; external-reference and embedded-asset enumeration; named undecoded content | Pass across recognized layouts                               | Close the release/layout envelope and verify every admitted container combination                                                                                                                      |
| L2    | Placed points; analytic curves and surfaces; NURBS; correct units, parameterization, and model-space placement throughout one envelope                        | Pass for `standard_nested`; incomplete for the other layouts | Close every admitted carrier branch, persistent carrier binding, parameter chart, placement, and unit path                                                                                             |
| L3    | Connected bodies through vertices with exact ownership, orientation, trimming, placement, and transforms; structurally valid topology throughout one envelope | Incomplete                                                   | Resolve every admitted face group, endpoint registry, edge incidence, loop orientation, body/shell ownership, and cross-group membership case without topology gauges standing in for source semantics |
| L4    | Ordered feature operations with complete profiles, directions, extents, outputs, dependencies, and solved sketch geometry                                     | Incomplete                                                   | Decode construction order and dependencies, sketch membership and geometry, and complete operands for every admitted operation family                                                                  |
| L5    | Every admitted carrier and topology case; typed mainstream bodies throughout; body and face colors with source ownership and precedence                       | Incomplete                                                   | Close L2/L3 matrices, appearance bindings, and precedence, then demonstrate zero shape-domain loss across the envelope                                                                                 |
| L6    | Complete sketch constraints, dimensions, parameters, expressions, configurations, feature semantics, and re-derivable history                                 | Incomplete                                                   | Complete relation and constraint incidence, parameter values and types, feature families, configuration state, and history replay coherence                                                            |

## Implemented slices above the score

- A standard face with one loop takes that loop as its outer boundary. On a
  plane, cylinder, or cone, several loops take the unique largest chart polygon
  as the outer loop when every other polygon lies strictly inside it and the
  boundaries do not touch or cross. The cylinder and cone chart is unwrapped
  axial angle and height. A full-turn loop, a boundary through the axis, and
  every other multi-loop carrier stay unspecified.
- A complete standard face run emits a display tessellation. A unique complete
  indexed visualization-point table supplies trim handle `h` from table entry
  `h`. Triangle groups keep trim-record order.
  Edge-table handle sequences are feature edges. The run keys its faces to one
  transferred body when exactly one standard face-ordinal group has the run's
  face count. A planar point-run solid emits the same tessellation from its
  width-1 trim chain. That run keys each trim face to the unique transferred
  point-run face whose plane holds every triangle vertex within one binary32
  ulp. Entry, secondary, and scalar counts use `count()`, and a mode-0
  attribute prefix is the same header. A face with a handle outside the
  admitted rows is omitted and reported as `geometry.display-mesh-face-unmapped`.
  Several complete tables that store different points pair to a face run
  by vertex-table containment, then by the nearest preceding table.
  Table starts and the vertex-table position are offsets in the
  reconstructed main data stream.
  Several complete tables that the face runs do not select are
  `geometry.display-mesh-table-unreadable`.
- A compact face-mesh node emits a display tessellation when §5.4.2 emitted
  none. The node count is `count()` after `ff ff 02 00`, or `u32le` after
  `ff ff 00 ff`. Kind `01` stores XYZ rows. Kind `00` reconstructs rows from the 2-bit
  codes of §5.4.2. An upfront `50` or `51` face record supplies triangles,
  strips, and fans. Each admitted face is one triangle group. The stored sag
  is the chordal deflection. A face record that does not close is omitted and
  reported as `geometry.display-mesh-compact-face-unread`. A node that admits
  no oriented triangle, whose mesh leaves the decoded surfaces or the
  stored vertex box beyond the sag plus the binary32 spacing of the
  compared coordinates, or whose vertices lie on no measurable surface, is
  `geometry.display-mesh-compact-unreadable`.

- Consolidated support tags remain separate from carrier offsets, record order,
  and header tokens. The existing circle resolver requires a unique identity
  and a compatible constant-V arc chart; a conflicting identity does not fall
  back to another geometric candidate. Duplicate-identity and conflicting-chart
  regressions exercise that rule. Complete identity-free carriers retain their
  geometry without receiving a persistent support tag.

- Outer-body FINJPL inventory and E5 candidate selection use the header-defined
  `[directory_length,directory_offset)` range. The trailing stream directory
  cannot contribute FINJPL segments, E5 census markers, E5 candidates,
  previews, version metadata, or external references.
- A `CATStorageProperty` block whose tail is `3b 10` and sixteen zero bytes is the
  document's own save-time name. Exactly one nonempty name becomes the root definition's
  `source_name` and the source attribute `document_name`. An external-document
  reference is a different block. The atom `__NULL_POINTER` after the name is neither.
  A project-flags segment that starts before the outer body still stores the block.
- Outer `Data` declarations use tables `0x00030001`, `0x00040001`, and `0x00050001`.
  The `u32le` at `r+36` is `ceil((n1+n2+2)/8)+1`, and the two names occupy
  `8*ceil((n1+n2+2)/8)` bytes. Table `0x00030001` is published from that frame.
  The other two tables are published when the identifier selects one logical stream.
- Stream-directory inspection retains every extent's raw trailing word in logical
  extent order.
- Admitted outer `Data` declarations bind canonical or leading-underscore
  UUID-named streams to their concrete and base model-container classes and
  source ordinals. Inspection exposes these bindings on the selected outer
  stream descriptors. Alias-row ordinals resolve only through the unique object
  graph contained by the declared part stream. Feature and formula authorship
  and unresolved design accounting use that same modeling scope without
  restricting cross-graph reference targets. When the declarations do not
  select one part graph, coverage counts every retained object graph and field
  record outside the unresolved modeling scope. Other application feature
  containers remain independently retained.
- Exact `EB 01 R G B` visualization packets transfer as one opaque appearance
  bound to every decoded face. A singular `EC 03 R G B A` packet transfers as
  one body appearance. A population of `EC` packets transfers positionally to
  standard faces only when its cardinality and every RGBA value equal the
  governing FBB face-row population; that population supersedes an accompanying
  `EB` binding. Each transferred standard face population takes the effective
  colors of its source-ordered FBB face rows when the row count equals that
  population's face count. Appearance assets are deduplicated by RGBA value. A singular
  `EC` packet accompanying an `EB` packet retains its
  color asset and remains an unresolved binding until its presentation-target
  incidence is known. Coverage counts decoded packets, unresolved
  packets, emitted assets, and emitted bindings independently.
- Structurally complete object graphs retain design objects, ordered fields,
  exact field classes, definition-bound values, and inter-object reference
  occurrences. Each graph retains its exact outer `Data` declaration and
  selected stream when one declared stream completely contains the graph, and
  its exact containing FINJPL segment when one completely contains the graph;
  cross-container and cross-segment references remain valid. A literal
  occupying an assigned owner slot remains distinct from both a reference owner
  and a head without an owner role. Payload references distinguish resolved
  fields, the graph's terminal null identity, and other unresolved identities.
  Complete reference-signature packets retain the exact signature and its
  validated source-ordered symbol, decimal, call, comma, hexadecimal qualifier,
  and difference instruction program with payload-relative offsets. Coverage
  partitions the two prefix atoms. Fixed type atoms, the signature-length
  extent, and the `E`-symbol count equation gate the packet. The exact
  consecutive stored
  identity pair with each same-graph entity, class, terminal-null, or unresolved
  incidence state. Records sharing one pair form a source-ordered cohort whose
  members retain exact entity-record identities. A cohort retains the unique
  catalog entry selected after `_SpecList` when every member uses the
  `_SpecList` production and all present second selectors agree.
- Equal-cardinality all-reference lists spanning every field of a design object
  retain their source-ordered columns and ordinal-aligned rows as one parallel
  reference table. Each column retains its source field, list-tag payload
  offset, and source field class as one incidence. The row position retains the
  aligned list-item ordinal, and every cell retains its payload-relative byte
  offset. Resolved cells retain the exact target field class; resolved, terminal-null,
  and unresolved target identities remain distinct. Coverage partitions
  classified and unclassified columns, resolved, terminal-null, and unresolved
  target cells, classified and unclassified target cells, and matched and
  unmatched rows. A row retains its
  matching design object only when every classified column selects a distinct,
  identically classified field in that object. The match does not assert schema
  membership or semantic operand roles.
- Complete non-value entity suffixes retain escaped words and states,
  standalone `81 49` tokens, fixed `FE F6` payloads, and paged-atom state
  values as disjoint typed productions.
- Schema-selected entity suffixes retain the record-suffix-relative marker
  offsets of their outer selector and nested value selector when present.
- Direct, schema-selected, and zero-padded entity-suffix evaluations retain
  their record-suffix-relative effective opcode offsets. Named parameter values
  and constraint ranges retain the same incidence.
- Complete two-definition value chains retain the repeated schema selector,
  second role definition, catalog-resolved selected value, and structural
  ownership. Every typed definition or value role retains its selector offset,
  ordinal, selected catalog entry, and value. Each design object retains its
  chain-value entity identities in field order. Finite and unset evaluations,
  atoms, controls, separators, and nested schema selectors are counted
  independently. A chain with a non-empty first definition, a canonical
  scalar or unset second role, and an evaluation value transfers one typed
  parameter in source order. Its name comes from the first definition and its
  type from the second; exact selector, role, and evaluation-opcode offsets
  remain properties. Unsupported value states, roles, and conflicting
  candidates remain native.
- Relation-expression coverage partitions distinct expressions referenced by
  formulas, compound relation-program instances, either incidence, and neither
  incidence. An expression selected by both incidence forms is counted once in
  the referenced total.
- Legacy typed relations retain their `body` and `param` role selectors and
  exact parameter identities when those selectors close within one identity
  run. Complete `synchrone` fields retain synchronous and asynchronous
  relation-update state independently of unresolved relation-expression
  incidence. Legacy identity runs admit and retain the `81`, `82`, `E5`, and
  `FD` record leads. Vendor-footer- and outer-directory-bounded compact schema
  programs retain their exact bytes, offsets, boundary kinds, and
  inclusive-length identifier packets. Each legacy identity run retains its
  exact outer container binding. Every complete schema role
  selector retains its fixed or paged
  production, containing identity, role representation, and value. Legacy text
  fields retain both `FE`-closed values and values carrying an inline `E3`
  paged-role tail. Field-bound roles retain literal names or exact unresolved
  schema-selector bytes, and every immediately bound role retains its field
  code. Exact `1200` name fields followed by `17C4` evaluation fields bind
  evaluated scalar, string, and integer names without resolving either role
  selector. Consecutive field-bound roles retain the intervening schema-field
  code and exact payload. A literal role whose immediate payload is
  `E6 <finite f64le> FE` or `E7 FE` transfers a document-scoped parameter
  from a run the outer-container rule admits. When the modeling container
  is unresolved, a run bound to `CATPrtCont` or `CATProdCont` admits it
  too. The payload has no unit. A final
  role segment `Diameter`, `CBDiameter`, or `Radius` is a length in
  millimetres; every other literal role is a dimensionless real. `E7 FE`
  is an unset value of that quantity.
  Inclusive-length UTF-8 string packets and inline or wide signed-integer
  packets transfer as typed parameters when their descriptors resolve to the
  matching type. Their packet opcodes supply intrinsic `String` and `Integer`
  types when the exact evaluated-value name production is present and the
  containing identity has no type descriptor. A present contradictory,
  ambiguous, or unresolved descriptor prevents transfer.
  Legacy parameter transfer is restricted to the unique declared part-history
  container; unbound runs remain eligible only in declaration-free fragments.
  When the modeling scope is unresolved and exactly one legacy run is bound to
  `CATPrtCont`, an identity that ends in a class suffix transfers a feature of
  that class when the feature-class table maps the name. The suffix is the
  equal-`B` form, including its page selector, or four `80` words whose first
  word is a nonzero selector. The feature keeps the stored name and leaves
  every operand unresolved. An inline value in that same identity is owned by
  the feature; an inline value in another identity stays at document scope. A
  class the table does not map stays in the run.
- Complete numeric parameters and formula relations transfer when their type,
  owner, evaluation state, expression, and dependency identities resolve
  exactly. Typed unset inputs transfer independently while preventing formula
  evaluation; a complete formula still transfers its typed expression and
  dependencies as an unset result when its output is unset. Each formula
  relation retains typed expression and output
  incidences with their payload-relative byte offsets, stored identities,
  same-graph entities, and entity classes; the output also retains terminal-null
  state. Coverage distinguishes resolved, terminal-null, unresolved, classified,
  and unclassified outputs and classified or unclassified expression
  incidences. Every formula symbol
  occurrence retains its UTF-8 byte offset, exact text, and all same-graph
  parameter binding candidate identities, entities, and classes; coverage
  partitions classified and unclassified candidates. Exactly one candidate
  resolves the dependency. Symbol-shaped string-literal content does not create
  a dependency. Typed signature inputs require canonical `#<digits>_` parameter
  symbols.
  Every transferred numeric
  parameter retains its canonical
  `LENGTH`, `ANGLE`, `Real`, or `Integer` value type independently of whether
  an evaluated value exists. Complete lead-`2` parameters also retain the
  second selector's exact value in `properties["catia_binding"]`, including
  an empty value, without assigning a feature or configuration role.
- Complete native numeric-pair payloads retain their two prefix atoms and two
  source-ordered nullable binary64 slots with exact bits and payload-relative
  offsets. The fixed type, layout, and value atoms and exact two-slot framing
  gate this view. A field class does not assign coordinate or parameter
  semantics to the pair.
  Placeholder-state, Boolean-prefixed parser-version, unprefixed
  parser-version, and opened Boolean parser-version relation-expression
  framings retain their source expressions and typed signatures. Coverage
  partitions the four framings, typed and untyped signatures, and expressions
  referenced or unreferenced by complete formula relations. Parser-version
  expressions remain native when their formula-instance incidence does not
  resolve. Exact compact lead-`12` and separator-form lead-`54` compound
  instance frames retain their program identity,
  independently resolve it within the same graph, and classify selected
  relation-expression programs without assigning unresolved input and output
  roles. Every exact reference occurrence is retained in payload order with
  its payload-relative byte offset, terminal-null state, selected same-graph
  entity, and selected class, including repeated identities. Coverage
  partitions resolved, terminal-null, unresolved, classified, and unclassified
  reference occurrences. It also
  partitions compact lead-`12` and separator-form lead-`54`
  framings, resolved, terminal-null, unresolved, relation-expression, and other
  program instances, partitions the resolved, terminal-null, and unresolved identity
  repeated in the atom/reference slots, partitions classified and unclassified
  program and repeated-identity entities, and counts distinct selected
  expressions. A program instance selecting a complete relation expression
  retains every source-symbol occurrence with its UTF-8 byte offset and exact
  text and all same-graph named parameter
  candidates; coverage partitions uniquely resolved, ambiguous, and other
  unresolved dependencies. When its typed signature and every source occurrence
  uniquely bind all distinct declared inputs, the instance retains complete
  inputs in signature order with declared types and selected entity incidences.
  Coverage partitions typed instances with complete and incomplete input
  bindings, resolved input occurrences, and distinct selected input entity
  identities.
  Each complete input whose selected entity carries a compatible finite or unset
  evaluation transfers as a typed document parameter independently of program
  output binding. Conflicting type assignments prevent transfer.
  Compact-form coverage partitions its resolved,
  terminal-null, and unresolved `ref(h)` context identity and classifies
  selected `paramout`, other named, and unclassified context entities without
  assigning a parameter role. Separator-form coverage also partitions its
  resolved, terminal-null, and unresolved trailing entity identity.
  Parameters remain document-scoped until feature-instance ownership resolves.
  Typed `Boolean` and `String` parameters transfer when their complete
  evaluation production is unset. Binary64 evaluation productions do not
  transfer as values of either type.
  Legacy named scalar packets also transfer with either a finite or unset
  evaluation when a unique acyclic descriptor chain resolves their literal
  numeric type. A uniquely bound local-input legacy relation replaces a finite
  parameter value when its typed evaluation agrees exactly, records its input
  dependencies, and supplies the expression of an unset parameter when its
  result type agrees.
  Arithmetic evaluation retains length and angle exponents through intermediate
  products, quotients, extrema, linear and cubic interpolation, trigonometric
  calls, absolute values, and square roots. Typed comparisons, Boolean literals,
  negation, lazy conjunctions and disjunctions, and equal-dimension numeric or
  equal-type nonnumeric lazy ternaries transfer predicate and conditional
  formulas. Unset-formula type checking retains unknown scalar, Boolean, and string
  values, rejects known invalid domains and non-finite constant arithmetic, and
  preserves runtime lazy-branch semantics.
  String literals, concatenation,
  occurrence removal, equality, replacement, case conversion, signed-integer
  formatting, Unicode-scalar length and extraction, indexed directional
  search, and finite decimal conversion evaluate with typed results. Length
  and angle values support compatible-unit decimal rounding. Length literals normalize
  `micron`, `mm`, `cm`, `m`, `km`,
  `in`, `ft`, `yard`, and `mile` to millimetres; angle literals normalize
  `rad`, `grad`, and `deg` to radians.
  Complete constraint-range productions are counted separately as dimension or
  complex-constraint ranges and finite or unset evaluations. Coverage retains
  complete schema-selected `Range` intervals independently of constraint roles.
  It counts no-slot productions and finite and unset interval slots separately.
  The native interval retains the exact prefix form, nullable lower and upper
  slots, scalar bits, payload-relative offsets, incoming payload references,
  and incoming object-head storage selectors. Coverage partitions payload and
  storage incidences, classified and unclassified source entities, and
  intervals with zero, one, or multiple total incoming incidences.
  Constraint-range coverage retains
  every exact incoming payload-reference occurrence with its source object,
  paired source entity identity and class when present, payload offset, and
  field or list position. Object-head storage selectors targeting the range are
  retained separately with their source object and paired source entity.
  Coverage partitions payload and storage occurrences, classified and
  unclassified source entities, and ranges with zero, one, or multiple total
  incoming occurrences. An incoming occurrence and design-field containment alone do
  not establish constraint identity, ownership, operands, or sketch incidence.
  A complete range transfers as one opaque sketch constraint only when exactly
  one total incoming incidence selects it, the source incidence resolves to the
  same graph's paired entity and object record, and that source object's
  complete owner chain reaches one transferred Sketch before another
  transferred feature. The source object record is retained as one unresolved
  native operand. A paired Range interval with a finite nominal whose bits
  equal the finite CstAttr_Dimension evaluation supplies one neutral
  millimetre length parameter on the constraint; the nominal framing, bits,
  and opcode offset remain parameter properties. The transfer assigns no
  neutral sketch entity, locus, dimensional subtype, driving state, or
  operation role; exact selector, framing, evaluation, and opcode-offset
  properties remain available on the constraint.
  An exact two-selector `Range`/`CstAttr_Dimension` production transfers a
  document PMI dimension when its admitted dimension framing carries a finite
  nominal, the paired constraint evaluation is finite, and the two scalar
  values have identical binary64 bits. The transfer carries the nullable lower
  and upper range slots as millimetre deviations and derives the PMI identity
  from the native entity identity. It assigns the selector name as an opaque
  dimension kind and no target or sketch binding; the exact selector, framing,
  evaluation, and range source remain in the native namespace. A range that
  enters the proven sketch-constraint lane is not duplicated as PMI. Range-only
  intervals and other selector sequences remain native until their semantic
  owner is established.
  Exact schema-configuration `Configuration` records retain the first
  reference's payload-relative byte offset, selected value-schema ordinal,
  entry, and name, and retain the second reference as an independently resolved,
  terminal-null, or unresolved same-graph entity identity with its
  payload-relative byte offset and selected object class when present. Exact
  `configrow` successor links retain their
  class and successor identities and the successor atom's payload-relative byte
  offset.
  Coverage partitions schema references, resolved, terminal-null, and
  unresolved entity references, classified and unclassified referenced
  entities, row classes, and row successors. Complete root-to-terminal chains
  retain ordered link incidences carrying each row identity, successor payload
  offset, successor identity, and every available selected entity class.
  Source-ordered links retain every same-graph entity in their open
  row-to-successor identity intervals. Coverage
  partitions resolved, terminal-null, and unresolved terminals, partitions
  their ordered links from links whose order remains unresolved, and counts
  source-ordered chains, intervening entities, and complete
  schema-configuration `Configuration` records among those entities. These
  records do not count as transferred neutral configurations.
- A separator-form owner declaration with the exact class `Sketch` transfers
  one sketch identity and one unresolved sketch history node. The transfer
  does not assign placement, geometry, profiles, or constraints. A `PRTSketch`
  or `Sketch` field class alone does not establish a sketch instance.
- A compact entity definition that selects `PRTSketch` and then `Sketch`
  transfers one sketch. The sketch's native record is the entity's design
  object, or the paired object record when the graph holds none. The paired
  object record's resolved references, first occurrence of each
  entity in payload order, are the roster. A type-`0x07e0` layout-10 chart
  in a roster `SketchSupport` value does not place the sketch. A unique
  `2DPoint` layout-3 packet, `2DLine` layout-8 packet, or `2DCircle` layout-8
  packet transfers one sketch entity in sketch coordinates. Any other `2D`
  class except an axis, or a point, line, or circle that is not that packet,
  stays native. Construction and profile membership stay unread, and the
  sketch reports `design.sketch-entities-unread`. A compact `ConstraintDYS`
  record of type 49, 50, or 46 transfers one vertical, horizontal, or
  parallel constraint when its geometric operands are the transferred
  lines `catia.md` §7.3 names. Any other compact constraint stays native,
  and the sketch reports `design.sketch-constraints-unstated`. A feature
  reference to `SolveManager` or `PRTSketch` does not select the sketch.
- An exact ordered owner-record reference from a transferred `Sketch` can
  retain one native sketch entity when its selected child owner group resolves
  to one child design object containing exactly one complete `2DPoint` field
  with its paired entity record. The entity keeps the source field identity and
  class as native geometry. Coordinates, placement, construction state,
  profiles, and constraints remain unresolved under DI-17, DI-18, DI-19, DI-20, and DI-22.
- An exact source-closed relation from an admitted `2DPoint` field to a
  complete `ConstraintDYS` field transfers one unresolved native sketch
  constraint when both fields are selected by the same transferred `Sketch`
  owner list and their graph, entity, design-object, class-entry, and owner
  identities agree. The point entity, target field and entity, and every
  source/reference offset remain available. Every outbound target-field
  reference remains in source order with its identity, container, offset,
  resolution state, and resolved target identity/class when available.
  Constraint type, coordinates, parameters, driving or active state, and solver
  semantics remain unresolved; this slice does not raise the CATIA score.
- Lead-2 named parameters remain document-scoped with contiguous source-order
  ordinals and unique neutral names. Changed names retain the original spelling
  in `properties["source_name"]`. A feature's direct parameter collection
  (`catia.md` §7.3) owns the suffix evaluations of the `LENGTH`, `ANGLE`, and
  `Real` members that collection selects. `LENGTH` is millimetres. A `Chamfer`
  `Angle` member is degrees and transfers in radians. A `Shaft` `FirstAngle`
  member and a `Groove` `FirstAngle` member are degrees and transfer in
  radians. A `Hole` `Angle` member, a pattern `AngularStep` member, and a
  `Draft` `Angle` member are degrees and transfer in radians. Any other
  `ANGLE` member is read as degrees and transferred in
  radians, and the part reports `history.feature-angle-unit-assumed`. An `EdgeFillet` with one positive
  `Radius` assigns that member as the rolling-ball radius of its edge set.
  A repeated reference to that same `Radius` is still one radius. The
  assignment stays when a later feature removes the blend face.
  A `Hole` with one positive direct `Diameter` assigns that member as the bore diameter.
  A repeated role keeps the first spelling
  and suffixes each later member with `#` and a decimal. Structural ancestry
  assigns no feature parameter owner.
- Native camera programs and their associated catalogs remain retained native
  records. Camera names and view/capture field-class labels do not create design
  configurations, annotation ownership, capture membership, active TPS-view
  state, or geometric targets. These relations require independent native
  incidences. Range-only size dimensions retain their source values and remain
  targetless until a target relation is established.
- Operation-like schema labels retain native design-object identity, fields,
  definition-bound values, range intervals, and relations. Structural ownership
  and class identity do not establish an operation instance or a neutral
  operation family. A schema label assigns no feature owner. The direct
  parameter collection assigns the owner of its members.
- A transferred feature receives a structural `parent` only when its exact
  `owner_design_object` incidence selects another design object that also
  transfers as a feature. Self-links and owner cycles do not create neutral
  history links. A payload reference from one transferred feature's design
  object to a different transferred feature, or to a target whose complete
  owner-design-object chain reaches that feature, transfers one structural
  dependency when the target feature has an earlier ordinal. Preserve first
  relation order and deduplicate by target. Storage selectors, unresolved
  targets, incomplete or cyclic owner chains, self-links, and forward targets
  do not establish dependencies. This link does not assign an operation role.
- Design objects consisting entirely of one exact empty principal-plane
  declaration class transfer the corresponding built-in reference-plane
  history node with the design object's first-field byte offset as its source
  history ordinal. Schema fields named `PRTSketch` or `Sketch` do not establish
  sketch instances.
- Exact separator-form owner declarations for `GSMPlaneAngle` and
  `GSMPlaneOffset` transfer unresolved constructed-reference-plane family nodes
  with source order, identity, and structural parent linkage. The transfer does
  not assign support, angle, signed offset, normal, in-plane frame, or
  construction dependencies; this slice does not raise the CATIA score.
- Several non-primary envelopes transfer connected topology or exact analytic,
  NURBS, and procedural carrier subsets. These are extras until every
  cumulative gate in one closed envelope passes.
- Every standard topology attempt reports attachment or exactly one failure
  stage. A trim-handle match on a face outside the current owner pair of that
  edge row is omitted from coverage, port collapse, and boundary runs. The
  attempt also reports curve-support and native-endpoint-pair populations and
  partitions the final exact-pruned endpoint domains into empty, singleton, and
  multiple-choice populations with their total choice count. A mesh-quotient
  rejection reports exactly one of input structure, input cardinality,
  face-boundary cardinality, port cardinality, quotient preparation, edge-class
  constraint, or endpoint-incidence rejection. Endpoint-incidence rejection
  distinguishes absence of a complete incidence assignment from failure to
  reconstruct a boundary from complete assignments. Incidence-assignment
  rejection distinguishes input-shape, choice-pruning, fixed-assignment,
  component-domain, and component-composition failure. Coordinate-root closure
  reports distinct complete assignments as topology ambiguity rather than
  topology rejection. Topology ambiguity is partitioned into coordinate-root
  closure, endpoint resolution, and distinct reconstructed topology. Bounded
  search exhaustion is partitioned into quotient preparation, incidence
  enumeration, and endpoint resolution.
- Same-carrier standard cone line rows retain only endpoint pairs whose segment
  is a straight generator through the analytically derived cone apex. The
  existing endpoint surface-membership and trim-incidence checks remain
  independent gates.
- FBB-only groups with one exact native endpoint pair for every edge row can
  close topology directly from their two counted edge tables and counted vertex
  table. This path reuses the existing face-incidence and edge-class quotient,
  does not infer endpoint identities from trim order, and falls through to the
  bounded mesh solver when the direct closure is not complete.
- The standard face spine admits both unflagged `30 04 04 ff` and flagged
  `b0 04 04 ff` rows. Standard edge-table handle width is selected uniquely
  from one, two, or three bytes by landing on the complete counted vertex
  table. A two-handle row is a complete boundary segment; longer rows retain
  flanking endpoint ports around their interior trim handles.
- A single kind-`0x01` table of `03 <n> 01` point runs, closed by the standard
  delimiter and followed by the counted vertex table, is the straight-edge
  table of a planar solid when the surface chain is one plane record per FBB
  face and a width-1 trim chain lands on that run. The planes within one
  binary32 ulp of every point of a row are exactly two. The face plane is the
  trim frame at the plane record's bounding-sphere center when that reading
  closes, and otherwise the plane of the trim record's vertex handles when
  that reading closes. The face loop is the degree-2 cycle of the edges on
  the plane. The count-header kind of a `03 <n> 01` table is `0x01` or `0x02`.
  A two-point row is one straight edge. A longer row stores interior samples
  of one edge. Any other point-run table stays unresolved (SN-46).
- E5 plane carriers store a unit orthogonal frame in the class-`0xc8` record.
  A full-rank endpoint set still solves an orthonormal least-squares frame
  within `2e-3` mm, and a rank-one diameter set still uses the known normal
  supplied by the adjacent analytic carrier. The solved frame is the chart
  when that solve returns one frame; otherwise a face that references the
  plane uses the stored frame. The simultaneous sign gauge requires the first
  nonzero component of the `u_axis` to be positive. When the solve returns no
  frame and the stored axes are missing or not orthonormal, the plane carrier
  stays unresolved. When no governing coordinate run exists, an occurrence
  pcurve on a class-`0xc8` plane lifts through that stored chart, and the
  lift does not refit the chart. A bound that names an occurrence pcurve
  supplies the occurrence parameter at that edge end, including a value
  outside the stored native range. An occurrence whose bound does not name
  its pcurve takes a vertex already fixed by a named bound. A component
  with no fixed vertex stays unresolved.
- Rooted E5 loop traversal uses the complete loop relation and the face-aligned
  root sign at roster position plus one. Every member must yield the same
  nonzero loop-local sign. The admitted root endpoints are `H=+1, S=−1`;
  other endpoint signs abstain. Shared-edge parity checks the resulting
  traversal; a missing body root or conflicting relation abstains.
- Analytic E5 face orientation composes the face and root relations. Plane
  faces use the signed area of their oriented line/circle boundaries in the
  fitted chart. Cylinder, cone, sphere, and torus faces use the signed area
  of their oriented occurrence pcurves in the carrier chart, with periodic
  coordinates unwrapped by nearest period. Outer and inner loops must give
  the same face sense; an unsupported boundary carrier, zero area, a wrapping
  loop, or disagreement abstains.
- E5 edges require five object references followed by exactly one allocation
  terminal. The admitted terminal values are `01`, `02`, `21`, `22`, `25`,
  `29`, and `2a`; value and addressing form remain separate from endpoint
  direction. The five object references also admit the shifted-u16 `30`
  form. Unsupported terminals or incomplete references reject the topology
  graph. Original bytes remain in native records.
- E5 jet and NURBS bounds resolve their one-based distinct span code and
  local scalar to the native knot parameter before selecting occurrence
  direction. NURBS knot repetitions do not count as extra arcs; a nonzero
  first knot remains part of the conversion even for code one. Arc scans
  charge the work budget.
  Unknown arc numbers, missing representations, repeated entries, and
  out-of-span values leave the binding unresolved. A bound that does not
  name the loop occurrence pcurve leaves that occurrence's parameter
  direction unresolved and does not reject the graph. A named bound
  parameter is the occurrence coordinate on that pcurve. One pcurve record
  can bound several loop occurrences, each with its own interval. An entry
  that names a reached pcurve with an unknown arc, a repeated entry, or an
  out-of-span value rejects the graph. Paired analytic line/plane-jet supports use
  the line's full affine UV map and owning carrier chart for the physical
  circle branch; negative slopes and nonzero offsets remain intact.
- E5 curve-support sides admit direct p-curves and finite acyclic chains of
  intersection-support wrappers. Missing sides and wrapper cycles reject the
  graph. When a wrapper side does not resolve directly, the two radial loop
  occurrences supply the ordered support sides only after endpoint and
  parameter-range agreement.
- Zero-entity physical edges, oriented uses, and vertices bind through the
  complete source allocation graph. Endpoint coordinates validate the bound
  vertex owners: every contributing coordinate must agree pairwise within
  `2e-3` mm. Geometric proximity does not establish source identity.
- Compact and object-id class-`3b` records retain typed two-support chamfer
  references, result kind, contact order, support halfspaces, and either two
  setbacks or a setback and acute angle. The exact referenced result carrier
  supplies geometry. Compact contact ownership requires the adjacent result
  kind and two parallel ordered bounds; a further pair must close their
  rectangle. Unrelated following records remain independent.
  Consolidated parameter-space points retain source-local compact operands
  with exact inline or one- through four-byte integer encodings and ordered
  scalar payloads. Controls enforce scalar count, negative centered-domain
  start, and explicit unit direction. Owner charts require complete
  constant-axis tuples or the implicit-line half-span, midpoint, and boundary
  relation.
- A consolidated revolution whose profile interval selects exactly one
  consolidated circle transfers a placed analytic directrix and neutral
  surface-of-revolution construction. A profile circle offset from the
  revolution axis transfers its exact torus carrier, including spindle form.
  Face-local carriers whose complete boundary vertices select exactly one such
  torus receive that geometry. Same-carrier seams transfer as exact meridian
  arcs when their endpoints select one tube-circle center and their sweep
  equals the stored profile sweep. Missing and multiply matching intervals,
  carriers, or seam centers remain unbound atomically.
- Every consolidated line profile transfers its placed signed-distance
  analytic line carrier and stored parameter interval.
- Complete consolidated class-`0x27` carriers retain all selector-specific
  scalar layouts in the native namespace. Direction-bearing `e4` and `c4`
  carriers transfer a plane frame and bind pcurve sides only through unique
  endpoint lifts to object-stream vertices. Directionless `ec` carriers remain
  native-retained until their axis and tail roles resolve.
- Complete `b2 03 16` rational clamped curves, `a5 13 16` degree-five clamped
  curves, and `b2 03 0f` bounded spatial circles transfer as standalone wire
  edges when they are the complete geometric population and no surface graph
  is present. Their exact knot or angular domains supply evaluated endpoint
  vertices and wire-body ownership.
- Consolidated edge-run coverage partitions runs with zero, one, or two
  resolved support bindings and independently counts shared sampled loci and
  endpoint loci. A validated consolidated sphere binds one pcurve side when
  its stored azimuth and latitude lift both endpoints to stored vertices and
  exactly one sphere satisfies that relation. A validated consolidated torus
  applies its major and minor chart scales before the same unique endpoint-lift
  test. Multiple matching carriers leave the side unresolved. A run with one
  resolved support transfers as a parametric
  surface curve; it does not imply that the unresolved partner surface has
  resolved. When its unordered endpoint loci select exactly one standard spline
  edge whose existing surface-intersection construction has no pcurves, that
  construction receives every resolved consolidated support pcurve and the
  parameter interval. A missing support binds to one free-form surface carrier
  only when the paired support pcurves lift to the same endpoint, midpoint, and
  endpoint loci and exactly one carrier satisfies those witnesses. When the
  originally resolved support carrier matches exactly one of the standard
  edge's face carriers, both consolidated pcurves bind to the corresponding
  face coedges. The partner face receives the uniquely selected free-form
  carrier, and the edge construction uses the two face surfaces directly.
  An explicit class-`0x20` support identity that equals one unique standard
  `00 33` carrier tag uses that carrier's stored chart directly. Its pcurve
  endpoint lifts must select the same serialized edge endpoints before the
  edge or face-side binding is admitted; duplicate tags, unknown carriers,
  and failed lifts remain unbound.
  An explicit support identity may first pass through the unique outer alias
  closure: a direct alias preserves its tag, and a grouped alias selects the
  unique direct target in the same group. Duplicate raw alias tags, missing or
  multiply targeted groups, and failed canonicalization do not fall back to
  the raw identity. This closure does not rewrite B5 object-stream or
  allocation namespaces.
  Opposite edge or coedge traversal reverses the corresponding pcurve
  parameterization. A missing or multiply matching edge, support carrier, face
  carrier, or coedge remains unbound.
- A standard circle edge without a face-side branch witness uses its exact
  two-support object-stream pcurves when both lifted endpoint and midpoint
  samples agree, match the physical endpoints, lie on the circle, and preserve
  one oriented support-carrier axis.
- Exact `a5 03 32` rolling-ball limit curves retain every correlated standard
  spline edge candidate whose two physical endpoints have unique curve
  parameters and whose endpoint and midpoint witnesses agree with every
  resolved adjacent face carrier. The solved topology binds a 3D NURBS carrier
  only when its unordered endpoint pair selects one candidate; edge reversal
  reverses the active parameter interval. These candidates seed empty endpoint
  domains but do not narrow independently established domains.
- Same-incidence standard line and spline rows retain a shared complete
  bipartite endpoint relation until exact trim-cycle and endpoint-port
  constraints bind the physical rows. Allocation-rank reduction applies only
  to an otherwise equivalent edge-identity gauge; line and spline rows remain
  separate curve families, and incomplete relations and cardinality mismatches
  remain unresolved.
- Repeated standard edge-row handles that match more than two face occurrences
  retain a deferred face domain. Native edge ownership and complete endpoint-
  closed trim assignment must select the repeated incidence before topology
  transfer.
- A standard binary32 cylinder, cone, sphere, or torus face carrier is refined
  to its complete consolidated binary64 frame when quantization selects exactly
  one same-family record. One exact carrier may refine repeated face carriers;
  missing and multiply matching records leave the standard carrier unchanged.
  A layout-`0x62` cylinder retains the exact redundant origin of its partial
  circumferential interval and rejects a tail that disagrees with the interval
  midpoint and radius.
  Object-stream planes retain both active chart intervals and require their
  complete unit frame and fixed chart scalars. Object-stream cylinders retain
  independent geometric radius and angular gauge, active circumferential and
  axial intervals, and the full-turn chart origin; pcurve lifting uses the
  stored gauge rather than assuming radius-scaled U.
  Object-stream revolution surfaces require their complete reference-width
  dependent payload with its single-reference cardinality, retain the stored
  profile and angular intervals, and validate the right-handed frame, fixed
  controls, positive angular gauge, and exact half-turn relation. Their line
  and arc profiles require complete unit frames, fixed metric controls, ordered
  intervals, and centered periodic arc domains. A revolution transfers only
  when its profile interval equals the referenced profile's complete interval.
  Its exact NURBS cache uses the stored ranges directly rather than deriving a
  patch from available pcurves. Its neutral revolution construction maps the
  stored angular surface-parameter interval affinely to the physical radian
  interval, so the construction and cache share the native chart.
  Consolidated and object-stream tori retain independent active major- and
  minor-angle intervals and their centered full-turn chart domains.
  Object-stream tori additionally require the complete lead, right-handed
  orthonormal frame, and zero tail; malformed frame, tail, or range/domain
  relations reject the complete record.
  Consolidated and object-stream cones retain their active azimuth interval,
  centered full-turn domain and slant interval. Consolidated cones require
  their fixed chart-tail scalars. Object-stream cones require the complete
  lead, signed orthonormal frame and unit parameter coefficient. Their finite
  V shift maps the external chart to local generator length. Neutral geometry
  includes the reference radius and radial-plane generator angle; pcurve and
  isoparametric circle transfer preserve the stored frame handedness.
  Malformed frame or chart relations reject the complete record.
  A consolidated sphere retains active azimuth and latitude intervals and
  validates its repeated radius and redundant centered-domain origin exactly.
  An object-stream sphere retains independent geometric and construction
  radii, active azimuth and latitude intervals, and its stored construction
  chart origin. The chart origin must agree with the construction-scaled
  centered azimuth origin within two binary64 relative epsilon.
- The freeform fallback transfers complete consolidated cylinder, cone, sphere,
  and torus records as placed analytic surface carriers independently of
  unresolved topology ownership.
- Zero-entity surface carriers retain their complete face-local `21xx` support
  tapes. Every occurrence keeps its framed local slot, record family, and
  complete clamped `2118`, `2145`, `2171`, `2172`, `2191`, `2199`, `219f`,
  `21d6`, or `21e8` parameter-space NURBS curve, including rational `2199`
  weights, together with its inline UV endpoint pair. Plane pcurves lift
  affinely to exact model-space NURBS carriers. Constant-coordinate pcurves on
  cylinder, cone, torus, and NURBS surfaces retain their exact analytic or
  contracted NURBS carriers.
  Non-isoparametric affine cone pcurves retain exact conical-helix
  constructions. Other complete pcurves transfer as cacheless one-sided
  parametric surface-curve constructions over their exact active NURBS domain.
  Each exact model carrier retains the two parameters
  corresponding to the stored UV endpoints and the model-space point at the
  midpoint of its bounded pcurve parameter interval. The independent `5e1a`
  edge-stride registry retains its fixed
  tagged-one prefix and closed `[T,X,Y,T−1,T−2]` allocation tuples. The `2569`/`0638`
  positional-use and counted `05xx` vertex-incidence registries retain
  one-based global record ordinals and their exact nonzero allocation lanes.
  Each counted vertex-incidence record binds its immediately following `5d06`
  vertex-owner record. The terminal
  `6142`/`6006`/`6508` hierarchy retains the
  complete descending face-allocation roster and binds it through one shell and
  body; the `6142` logical extent includes its full continuation beyond the
  nominal frame. Supports with inline UV endpoints lift those endpoints through
  their exact plane, cylinder, circular-cone, torus, or NURBS owner carrier into
  model space.
  A complete `5fxx` face roster binds positionally to those support tapes and
  retains each face's counted allocations, ordered loop terminals, and exact
  `03` or `05` terminal control. Decode coverage counts the two controls
  independently.
  Complete `62xx` loop rosters bind to those terminals and retain alternating
  logical-member and backward edge-distance lanes, loop class, and absolute member
  senses. Decode coverage counts each admitted loop class and forward/reversed
  member senses independently. Each loop member binds to the unique face-local support occurrence
  whose slot equals the loop terminal minus that member; the complete
  face-local binding is atomic and retained as support-record ordinals. A loop
  retains its complete sense-oriented model endpoint tape when every support
  lifts directly or exactly one missing pair is bounded by lifted neighbors
  and every cyclic join closes within the format tolerance. Each odd lane selects a
  physical-edge record by backward distance from the loop ordinal. The complete
  allocation graph joins that edge to its `2569` header, ordered `0638` uses,
  face-local supports, `05xx` incidences, and persistent `5d06` vertex owners.
  Native allocation edges retain all six record classes through exact identities.
  Coverage counts complete allocation edges and bound loop-to-edge distances.
  The decoder atomically lowers a complete graph whose endpoint contributions
  agree into neutral faces, loops, coedges, edges, vertices, points, and pcurves.
  Physical edges, side-use coedges, and vertices use their source record ordinals.
  Geometry validates the bindings and supplies derived carriers and coordinates.
  Each alternate face occurrence keeps its oriented use curve and coedge sense.
  A complete terminal ownership root supplies body and shell identities. Without
  that root, the graph uses deterministic derived body, region, and shell identities. Any incomplete, ambiguous, or inadmissible
  relation candidate retains the atomic wire fallback. A direct carrier that
  cannot be evaluated or oriented remains a reachable unknown carrier; the
  topology candidate commits only when the complete graph remains admissible.
  A closed loop transfers as an independent wire body when every member has a
  transferred model-space curve, every member has a lifted model-space endpoint
  pair, and the oriented endpoint tape closes within the format tolerance. The
  wire contains one edge per face-local support occurrence and one vertex at
  each cyclic join. A complete model-carrier parameter pair transfers to the
  edge parameter range in loop direction; an opposite packed sense reverses
  that range through an oriented direct carrier or a reversible helix
  construction. Other procedural carriers without a reversible construction,
  and incomplete or non-finite pairs, leave the range absent without discarding
  the edge. This transfer does not assign source physical-edge
  identity, radial use, endpoint-incidence identity, or source body and shell
  ownership when no complete terminal ownership root covers the transferred
  loops; those native bindings remain unresolved.
  When a complete terminal ownership root covers the aligned support-run roster,
  every transferred closed loop shares one derived wire body, region, and shell
  in the root's face-roster order. This binds the neutral container to the exact
  source body and shell hierarchy without assigning physical-edge identity,
  radial use, endpoint-incidence identity, or face topology.
  In the object stream, full-pcurve endpoint loci are geometric fallback
  candidates only. Conflicting candidates for one edge are discarded locally;
  they do not discard other pcurve records or override the edge's serialized
  vertex identities and parameter incidences.
  Object-stream decoding reconstructs each directory descriptor independently
  and partitions its A8/B5 records at each byte that is neither a frame nor a
  complete owned allocation. Object identities, topology roots, and
  standard-surface evidence do not merge across those run boundaries. A
  topology run can admit one uniquely referenced isolated geometry frame from
  its own logical stream. Decode coverage reports decoded, selected, and
  unselected object-stream run counts.
  Counted object-stream faces require and retain an exact `03` or `05` terminal
  control. Structurally complete face records require a nonempty reference lane
  and retain every ordered reference before target roles resolve; the
  reference-resolved subset assigns the first reference as carrier and remaining
  references as loops only when every target closes under that grammar. Decode
  coverage counts controls and uncounted framing independently for typed and
  reference-resolved faces, including when no topology graph closes. A loop
  named by more than one resolved face invalidates those face bindings; the
  affected faces remain outside the connected graph while independent
  face-loop components may transfer.
  Counted object-stream loops require an exact edge-count lane and complete
  control tail: the loop control, three signed controls per edge, and the
  optional finite binary64/binary32 numeric extension. The resolved graph
  retains both framing controls, every signed edge-occurrence control, and the
  extension's four binary64 fields, odd control, and six binary32 fields.
  Decode coverage counts each framing-control pair and the extended form
  independently for structurally typed and reference-resolved loops, including
  when no topology graph closes. The first and third controls in each edge
  triple supply the source-native edge- and pcurve-occurrence senses; transfer
  requires the oriented edge occurrences to close cyclically and retains
  pcurve direction in each coedge use.
  A transferred face with one closed loop derives `outer`. A planar face with
  multiple loops derives one `outer` and `inner` for the remaining loops only
  when every occurrence has a finite line pcurve whose lifted endpoints agree
  with the serialized edge endpoints, one unique largest polygon strictly
  contains every other polygon, and no boundary is degenerate or touching.
  Curved, non-planar, disjoint, overlapping, nested-hole, and ambiguous
  arrangements retain `unspecified` boundary roles.
  Object-stream edges require exactly five references and one admitted terminal
  control, with no residual bytes. The resolved graph retains the support,
  ordered vertex and parameter-incidence identities, and exact terminal control;
  decode coverage counts all eight structurally typed controls independently,
  including when no topology graph closes.
  Object-stream vertex-incidence links require one roster reference and an
  exact `00` or `04` terminal control, with no residual bytes. The resolved
  graph retains the roster identity and exact control; decode coverage counts
  the two structurally typed controls independently, including when no topology
  graph closes.
  Object-stream parameter incidences retain the count-aligned curve references,
  finite stations, and compact controls independently of curve and edge
  resolution. Decode coverage counts complete incidences and their members,
  including when no topology graph closes.
  Object-stream vertex-incidence rosters retain every count-aligned parameter-
  incidence identity independently of member resolution. Decode coverage counts
  complete rosters and members, including when no topology graph closes.
  Object-stream class-`18` pcurves require one complete finite line production:
  general parametric, constant-U, or constant-V. Object-stream class-`19`
  pcurves require the complete finite arc-length circle grammar. Both transfer
  over their stored parameter intervals.
  Object-stream `b5 03 21` pcurves require the exact single-segment clamped
  Bézier grammar, complete finite suffix, and positive scalar domain. The suffix
  span equals the serialized knot difference exactly. Transfer subtracts the
  native knot origin and checks incidence stations in the zero-based domain;
  a nonzero origin does not change the locus or the occurrence interval.
  Object-stream `a8 03 21` pcurves require the complete degree-5 UV
  position/first-derivative/second-derivative jet, multiplicity grammar, and
  finite tail. Each knot span transfers as an exact quintic Bézier segment.
  The typed pcurve retains the positive suffix scalar. Decode coverage counts
  structurally typed and reference-resolved suffix scalars independently,
  including when no topology graph closes.
  Object-stream class-`1a` pcurves require the exact circular diameter-period
  grammar and transfer as rational quadratic arcs over their stored intervals.
  Object-stream class-`1d` pcurves require the complete sphere great-circle
  grammar, exact redundant chart relations, and a support resolving to the
  exact class-`2a` sphere chart. They transfer as analytic spherical
  great-circle pcurves and exact model-space circles. Their edge class-`06`
  stations bind loop endpoints and vertex-incidence coordinates; chart-bound
  stations are the endpoint fallback when no valid edge span exists.
  Class-`24` support curves and class-`14` fixed-direction curve offsets feed
  class-`2c` extrusion carriers and class-`30` surface offsets. A transferred
  class-`2c` carrier retains its directrix construction and may trim it to a
  contained active parameter interval. A class-`21` jet directrix may translate
  its parameter origin when the wrapper interval, native tail span, and
  extrusion V span agree. Class-`2c` controls `05 11` map four uniform
  class-`21` knot spans onto one V interval by an exact affine
  reparameterization. Controls `05 15` and `05 19` select and reorigin the
  terminal span of a direct class-`20` pcurve having exactly five and six
  spans respectively. Controls `01 09` and `01 15` use the class-`14` result
  interval as V bounds only after bit-exact two-origin limit checks, strict
  flanking-knot checks, and the inclusive two- or five-knot count. At least one
  class-`30` kind-`21` construction must name the carrier, and every such
  construction must match the source directrix identity, source extrusion,
  signed distance, plane-normal direction, and both result-chart bound pairs.
  The class-`14` source and result intervals define an affine parameter map.
  The neutral surface offset retains the defining source extrusion directly.
  Face-local class-`30`
  analytic offsets also resolve from length-closed surface frames when their
  result and source carriers have the same family, kind code, and distance
  magnitude required for planes, cylinders, spheres, and tori,
  without requiring the surrounding topology run to close. Cone kind `11`
  requires matching oriented frames and a signed native-normal distance, with
  the generator translation matching the source/result V-shift difference.
  Its explicit result cone supplies the neutral geometry and translated chart;
  the complete native offset construction remains retained.
  Exact circular-helix constructions retain degree-1 sampled caches whose first
  and last knots are bit-identical to the analytic angular interval, so their
  edge ranges remain inside the canonical cache domain.
  Each transferred standard-nested loop retains an ordered vertex use for every
  boundary edge occurrence. The vertex use points to the boundary traversal
  endpoint and anchors after the corresponding coedge; the endpoint identity is
  the same topology vertex identity used by the emitted edge.
  Each transferred E5 loop retains an ordered vertex use for every oriented
  edge occurrence. The loop solver selects the traversed endpoint from the
  edge's stored vertex identity and member sense, and the use anchors after the
  corresponding coedge.
  Each transferred object-stream loop retains an ordered vertex use for every
  oriented edge occurrence. The vertex use selects the traversed endpoint from
  the solved edge sense and anchors it after the corresponding coedge; the
  endpoint identity is the same topology vertex identity used by the edge.
  Loop-to-oriented-use and oriented-use-to-incidence source relations remain
  unresolved.

## Evidence required to raise a score

1. Declare finite release, layout, carrier, topology, appearance, and design
   matrices for each scored envelope.
2. Manifest redistribution-cleared fixtures for every admitted matrix row,
   including malformed, unsupported, ambiguity, degeneracy, and negative
   cases.
3. Record per-fixture expected physical-byte coverage and geometry, topology,
   appearance, and design-domain losses. A gate passes only when every required
   domain through that level has no blocking loss.
4. Validate semantic fingerprints for units, placements, curve and surface
   evaluation, body ownership, orientation, trimming, feature order,
   dependencies, sketches, constraints, dimensions, expressions,
   configurations, and recomputed model identity as required by the scored
   level.
5. Run deterministic malformed-input, resource-limit, and fuzz gates for every
   admitted parser family.

The current public score is L1. Capabilities above L1, including
standard-nested geometry, are extras until every cumulative gate through
the target level passes for every admitted layout.

Storage-property members in bounded type-`0x8e` FINJPL segments are retained in
`storage_property_members`, separately from `alias_rows`. The native records
preserve direct or nullable state, complete four-byte allocation slots, framed
numbered labels, raw tags, unassigned bytes, and containing segment identities.
Their labels and slot low bytes do not assign history records or face ordinals.

Strict childless inline records retain self, anchor-field, and optional
value-field incidences in `inline_fields`. Each incidence carries its exact
body offset and same-graph entity resolution. The complete wide schema chain
joins the associated catalog entries for `Projected3DGeometrySet`,
`CATEarlySpecBrpLocation`, and `data`. Compact schema tokens remain unnamed.
Opaque childless bodies retain their complete bytes without these roles.

Zero-entity face terminals assign positive (`05`) or negative (`03`)
face-to-surface orientation. Complete loop binding requires the matching outer
class (`41` or `c1`); contradictory orientation retains the native face without
binding its loop roster.

E5 NURBS current-limit programs admit the identity parameterization with disabled extrapolation. AA pcurves use the two tail-defined arc-local limits, including an inset lower limit. E7 surfaces require a current rectangle equal to the complete knot domain. Nonidentity parameterizations, active extrapolation, malformed limits and unadmitted surface subdomains retain native bytes and abstain from this geometry route.

Complete E5 `0x00aa` and `0x00e7` NURBS cores retain their complete current-limit programs in `e5_nurbs_limit_programs`. Each entry keeps its physical offset, frame length, persistent record ID, complete class word and payload-relative trailer offset. Binary64 fields use raw integer bits. Unsupported affine and extrapolation controls remain stored without geometric admission. Equal persistent IDs at distinct physical offsets remain separate records.

E5 curve supports retain complete mode-0, derived mode-1, affine mode-3 and sampled mode-5 programs in `e5_curve_supports`, indexed by physical source offset and persistent record identity. A class-`0xc0` record uses the header range as its useful reference interval. A two-reference class-`0xbf` record uses those class-`0xc0` productions. The header after the counted references is `81 mode 00` or `01 00 00 00 mode 00`. The graph and Native arena share one parser. Unknown modes and malformed tails remain in the original bounded source payload. Accuracy, fit tolerance, fixed limits, active limits and both sampled lanes remain distinct. The reference facet supplies an exact lifted curve or its parametric surface-curve construction. A two-surface neutral context requires normalized line pcurves with independently affine lifts to the same ordered locus; endpoint agreement and sampled correspondence sites do not establish that map. The source co-facet and complete correspondence remain in Native data.

Indexed visualization coordinates bind width-three trim endpoints to counted coordinate rows by exact binary32 coordinate equality. Header counts and the mode-0 scalar count use `count()`. A mode-0 table may follow an attribute prefix of one or two finite binary32 words per entry; those words are not coordinates. Several tokens may occur. The wide header binds when it is unique. Otherwise the decoder binds when every exact table whose terminal handles select every coordinate row selects the same endpoint pairs. Multiple trim handles can bind one logical vertex. Complete admission requires every coordinate row to be selected; coordinate rank does not bind endpoints.

FBB/E5 route precedence follows complete standard and two-table FBB-only walks before the positive-vertex partial-spine fallback. Vertexless spines remain unresolved even with coherent E5 elsewhere. Subordinate width-one/D(1) table pairs and width-two kind-2-only populations retain their nested source bytes; E5 topology comes from the independently bounded E5 graph. That graph is the closure of the selected result faces; a record outside the closure does not withhold the body. A result graph that parses and does not transfer emits no body for its vertex roster. Geometry, topology and Native support inventories share the E5 frame-span reader. A kind-`0x13` frame of class `0xc8`, `0x96`, `0x97`, `0xa0`, or `0xaa` is part of that inventory and uses the kind-`0x03` payload of its class. The route witness still counts only kind-`0x03` frames. At an exact frame end, every other interstitial `13`/`83` payload remains outside geometry inventory and route-witness searches.

Object-stream B5/A8 loops admit the complete 62-byte numeric terminal with six distinct canonical compact controls, four finite binary64 fields and six finite binary32 fields. Terminal admission exhausts the owning frame and keeps member identities, counts and signed occurrence controls independent. Compact construction-domain owners, A9 loops, E5 loops and FBB trim cycles use their own bounded productions.

Object-loop member triples retain the edge occurrence sign, the composite pcurve-to-edge-curve parameter orientation and the pcurve occurrence sign separately. Class-`06` stations retain both the local parameter and compact arc number. Endpoint station selection accepts equal repetitions and rejects conflicting arc numbers even when the local scalars match.

Numeric object-loop terminals retain patch-aware U/V rectangle corners and paired Cartesian bounds. Admission requires nondecreasing patch identifiers, nondecreasing local scalars within one patch, a terminal compact zero, and finite ordered Cartesian low/high pairs. Local resets across patch boundaries remain admitted; stored boxes are retained without regeneration.

A8 freeform surfaces consume their pole and weight grids inside the declared logical frame after descriptor reconstruction. Nonphysical extent order preserves the complete neutral model. Unframed pcurve gaps do not supply pole grids or bridge object-stream namespaces. The fixed terminal-span tail retains local intervals and identity affine pairs independently of the full knot domain.

Vertex-incidence links accept exactly terminal `00` or `04` after one complete object reference and retain the terminal separately from the resolved roster. The two controls use the same incidence resolution. Strict frame closure rejects missing and extra terminal bytes. Class-`5d` dispatch uses the complete payload signature.

## Float-packed native identity fixtures

The frozen plane and cone fixtures contain 18 and 23 complete B5 frames,
respectively, inside nested containers with a one-byte `SurfacicReps` and no
FBB spine. Their vertex rosters contain one vertex-local incidence each;
every adjoining curve station agrees at the vertex. The plane main stream
has 762 bytes and its container has 1,026 bytes. The cone main stream has
1,026 bytes and its container has 1,290 bytes.

End-to-end tests require one body, region, shell, face, loop and surface;
three plane or four cone edges, coedges, vertices and pcurves; complete typed
edge, vertex, roster and parameter-incidence coverage; and zero unresolved
faces or loops. The cone uses a nonzero reference radius and a generator
angle different from π/4. Point coordinates, neutral validation, and every
geometry annotation, including procedural curves and surfaces, are checked.
The sole decode loss is the `topology.b5-gauge-substituted` warning.

The smaller nine-frame coordinate-backed triangle remains a routing fixture.
Its empty edge payloads do not exercise native edge or vertex identity grammar.
Successful fallback transfer does not establish incidence-roster coincidence.

## Native object-loop boundary roles

B5 face transfer uses the second loop control to select the unique outer loop
and each inner loop. Classification applies to analytic, freeform and opaque
carriers and does not require planar pcurves or a containment calculation.
Absent or multiple outer selections leave the loop roles unspecified.
The first loop control is retained independently. Its relation to absolute
face-to-carrier orientation is unresolved; shell orientation and neutral chart
conversion are separate relations.

The current B5 transfer maps the unique outer loop's primary `03` to reversed
sense and `05` to forward sense for native planes, positive-scale cylinders,
tori, direct NURBS carriers whose normal is not reversed, and revolutions with
matching complete profile intervals. Its cone path also composes this control
with chart handedness. This implementation rule does not establish outward
face sense. Raw native faces can have the same primary control and opposite
outward relations to their carriers. All owned loops must repeat the face
carrier, and transfer must preserve native traversal order. The carrier
geometry is unchanged. The unresolved ownership and orientation relation is
tracked in OS-05.

Four fixtures exercise positive and negative cylinder and direct NURBS
faces. Each has one three-edge outer loop. The negative fixtures reverse UV
winding and select primary `03`; the positive fixtures select primary `05`.
Their carrier surfaces are equal across each pair. The NURBS fixture does not
establish complete boundary-length geometry.

Four further fixtures retain line and arc revolution profiles with
positive and negative loop controls. The line pair transfers one four-edge face
and preserves equal carrier and construction payloads across the pair. The arc
pair preserves its existing topology refusal. Revolution measurements retain
procedural-carrier unavailability; the face-sense rule does not establish a
numerical orientation verdict.

The frozen plane-with-hole graph has 34 frames and two three-edge loops.
Its face lists the inner loop first, and its boundaries are degree-one NURBS
pcurves. Transfer selects loop 400 as outer and loop 401 as inner from their
location controls. All six vertex loci and every source annotation are checked.
The plane and cone identity fixtures also check the middle occurrence sign
against their common curve/pcurve stations; each direction product is `+1`.

## Complete object-stream body populations

B5 face-body transfer requires the complete selected source population.
It retains an incomplete graph as native data and publishes no partial face
body. The neutral body-kind gauge uses complete physical-edge incidence: closed
components give solid, open components give sheet, and mixed or non-manifold
incidence gives general. This gauge does not establish the source cell and
domain dimensions. Ownership counts and terminal controls do not assign body
kind. Complete closed-loop wire recovery remains a separate transfer.

The completeness regression starts with two faces sharing all three edges.
It removes one face's pcurve binding and marks the source graph incomplete.
Transfer declines without mutating the neutral document; dropping that face
would produce a sheet from a topology-closed population.

## Single-carrier object-stream faces

A counted face has one carrier and any number of owned loops. Transfer rejects
an extra surface alias in a loop slot. Carrier construction dependencies remain
separate from face ownership.

The 79-file byte check resolves all 32,870 later reference slots of 30,056
complete counted face records as loops repeating the face carrier. One part's
unique 54-loop face matches the sibling STEP file's unique 54-bound face by
plane origin and axes; both faces have one carrier.

## A5 rolling-ball header values

The parser retains every canonical width-1 header value and applies one
degree-5 jet grammar. The regression covers all 64 canonical values with
unchanged site data and rejects all 192 noncanonical bytes.

An independent byte check joins all 183 typed A5 jets in two parts,
NIST CTC-02, and NIST CTC-05 to unique native frames. Every knot
and all 30 value and derivative channels per site match exactly. The nine
header bytes are `05`, `09`, `0d`, `19`, `1d`, `25`, `2d`, `35`, and `3d`.
Source-extent reconstruction closes the second part's frame at offset 809,757.
All sites satisfy equal ball radii and the opening-angle equation within
`1e-9`; the largest relative radius residual is `1.40e-12`, and the largest
angle residual is `7.72e-12` radians.

## A5 rolling-ball tail admission

Admission requires a complete tail after the three geometric jet blocks.
The parser checks exact branch lengths, finite lanes, current and maximal
limit containment, both reference-scalar copies, controls, and map terminals
before it retains site data. Arbitrary frame-bounded continuation bytes no
longer qualify as a complete rolling-ball carrier.

The typed scope resolves absent and explicit scalar jets. All 5,265 quintic samples stay inside their endpoint value range
and retain the stored decreasing direction. Source parameter domains and six
records with exact source knots support the parameter interpretation. All four
NIST maps fit all four candidate source-curve domains, so no target is assigned
from that relation. Raw tail controls retain their source polarity.

Native retention covers single-extent frames with absent and explicit scalar
jets. A continuation that crosses physical extents remains source-only. All
retained continuations preserve the exact scalar words, control, branch,
terminal, current and maximal bounds, and complete source frame. Compact prefix
length follows the encoded integers, including the seven-byte `K=64` prefix.

The direct-limit comparison is a raw-coordinate diagnostic; it does not prove
a common frame or a millimeter unit.

The frozen `standard_a5_rolling_ball` input lacks a tail and remains a rejection
witness. `standard_a5_rolling_ball_complete_tail` adds the complete 79-byte
production. CATIA has 26 frozen inputs and 52 golden files. The golden-file floor is 78.

## Consolidated edge header integers

The existing parser checks canonical compact header widths before it reads the
five-reference edge payload. The header-value regression covers width
transitions and the native values 2,232 and 62,701, with every other node field
unchanged.

Independent byte joins verify 32,712 typed edge frames in 33 of the 77
CLI-checked CATParts. Their 53 logical sources use 105 header values from 1
through 62,701, with widths 1/2/3 in 32,606/84/22 records. All five reference
forms and the complete terminal match the typed native data. The first
31,420-record population has repeated header values in every source and
decreasing values in physical-offset order in 29 sources. The four-edge
cycles of the 134-face and 84-face parts below both use `[2,1,1,1]`, with degree two at every endpoint.

## Gap-search temporary storage

Saved placement copies belong to one recursive gap-search step. The solver
admits them against the live temporary-byte budget and releases that admission
after restoring the placement sequence. The regression checks temporary-byte
refusal, exact assignment equality, and 32 repeated searches under one limit.

This correction lets nist_ftc_10_asme1_ct5315_rb decode under its unchanged
2,207,176,216-byte retained ceiling. Its previous attempt exhausted that
ceiling; 396,932,880 bytes of cumulative charges were saved-placement copies.
The corrected model has 310 faces, 923 edges, and 3,599 native entity records.
The CLI check reports zero errors and zero warnings. Its 1,292 consolidated
edges complete the header census above. This is a structural validation result;
the decode's fidelity report retains its declared losses.

## Four-reference consolidated edge frames

An independent scan of all 79 CATParts finds 131 complete four-reference
class-`5e` frames: 90 in one part and 41 in another. Every frame has one
descriptor owner and closes inside its reconstructed logical source. Exactly
130 frames are immediately followed by another complete width-coded frame.
Terminals `01/02/21/25` occur `32/3/93/3` times. All four reference lanes use
the one-byte backward-distance or owned-child forms. These are source-byte
grammar checks; the four operand roles remain unassigned, and the existing
five-reference parser abstains on this production. A separate native arena
retains every four-reference record with their complete frames, source
coordinates, header tokens, flags, reference values and forms, and terminal
bytes. It adds no fifth operand or neutral edge.

## Object-stream and carrier verification

Cross-file verification covers 79 physical `.CATPart` inputs (78 decoded and checked models; one large part hits the existing 512-operation face-constraint limit and is verified via bounded constructed-container fixtures), plus sibling STEP geometry comparisons (`0.002` mm coordinate gate) and synthetic golden and regression suites.

### Object-stream framing and parameter maps

| Family | Verification scope | Admitted coverage and invariants | Refusals and open items |
| --- | --- | --- | --- |
| B5 edge terminals | 130,884 frames across 79 parts | All eight terminal forms (`01`/`02`/`21`/`22`/`25`/`26`/`29`/`2a`) frame cleanly with payload exhaustion, unique descriptor ownership, and closed logical bounds; regressions preserve edge identity, curve reference, ordered vertices, and parameter incidences across terminal changes. | Structural byte census only; terminal selection rules remain open. |
| Class-`0x18` parameter controls | 26,398 admitted records in 34 parts (`4,507` baseline; `21,891` extended sweep; `477` four-operand runs) | Finite compatible lanes with complete control closure across inline (`4n+1`), `u8`, `u16`, `u24`, and synthetic `u32` operands; nonpositive centered starts absent; explicit direction norm error `<= 4.44e-16`; 45 owner charts close with opposing-side `(1,2)/(3,4)` or consecutive-edge order. | 112 other-control candidates excluded; regressions reject contradictory controls, non-unit explicit directions, and invalid implicit-line scalars. |
| Class-`0x23` affine maps | 454 eight-scalar definitions in 21 parts | Increasing intervals, matching positive tolerances, positive scale, endpoint residual/tolerance ratio `<= 0.7071`; 166 analytic-circle runs in 10 parts agree with target circle ranges (matching sibling FTC-08 STEP center pairs and radii within `1e-8` mm). | 108 reversed-slot definitions are identity maps; reversed non-identity direction remains open. |
| Class-`0x24` scalar relations | 7,141 frames in 31 parts; 5,276 owned compact definitions in 33 parts | All 13 selector forms consume complete lanes (`3,751` explicit and `3,390` elided closures; affine residual `<= 1.86e-9`, identity endpoint diff `<= 1.53e-7`); `consolidated_domain_relations` preserves frames, signed zeros, sites, and closures; node selectors `(1,2)` and `(2,1)` match source proofs. | Unresolved operands emit no neutral geometry; golden covers negative scale, signed zero, and selector `0001`. |
| Class-`0x25` B2/B3/B4 maps | 6,077 two-operand maps in 29 parts (`4,604` affine, `27` target-only, `1,446` sampled) | All nine selectors consume complete frames and retain pairing, allocation forms, sample order, signed accuracy, fit tolerance, and target sites in `consolidated_domain_relations`; 14 non-grammar candidates remain excluded. | Sample arrays remain distinct from interval bounds; operand binding and multi-operand forms remain open; 78 files pass whole-file checking (one large file requires elevated work/collection budgets). |
| A8 class-`0x25` `82` sampled maps | 1,728 maps in 9 parts (12–232 pairs) | `sampled_parameter_maps` retains paired arrays, domains, zero/nonzero fit tolerances, and active subranges; 20 wrapper operands dereference in-source; 11 extrusion directrices lift over active ranges across 363 tensor evaluations within `6.11e-14` mm (`6.28e-16` mm vs `4.97e-14` mm roundoff bound on cylinder witness). | Four `84` records and one out-of-bounds signature remain excluded; interpolation between samples and non-plane/NURBS/cylinder charts remain unadmitted. |

### Standard, consolidated, and rolling-ball verification

| Family | Verification scope | Admitted coverage and invariants | Refusals and open items |
| --- | --- | --- | --- |
| Standard population & sibling STEP twins | 79 parts; 5 STEP twin parts (A–E) + 84-face and 134-face twins | 75 source-closed surface/support populations pair with 75 FBB layouts without bounds-containment failures; parts A–E and the 84/134-face parts match sibling STEP vertex, edge-endpoint, and face-loop multisets within `0.002` mm (`max` residual `7.75e-6` mm). | Two unmatched FBB layouts (parts A and B) route via E5 (`1,137` and `1,217` frames); standard midpoint arithmetic avoids overflow up to `1e308`. |
| CTC05 spline & cylinder checks | 403 standard curves; 5,906 class-20 operand fronts | Standard spline/cylinder frames close cleanly; tag-113 cylinder pcurve endpoints match edge 174 (`6.11e-6` mm residual vs sibling STEP); CAA factory API namespace establishes tag ownership context. | 623 pcurve/circle numeric collisions and 379 cross-file operand collisions prove header tokens do not assign persistent tags; serialized factory relation remains in SN-12. |
| Analytic bounds & branch witnesses | 27,231 analytic parameter lengths; 40,085 support rows across 79 parts | Big-endian lengths at `+3` (analytic) and `+4` (support row) verify; first three trimmed-face bounds values give the AABB center used by admitted cylinder and torus branch rules. | Broader center-azimuth rule conflicts with 75 cone and 38 sphere witnesses (up to 11.5 mm STEP error); remaining branch relations stay in SN-15. |
| Fixed-nine owners & A5 rectangles | 968 fixed-nine packets (`749` all-compact, `112` tagged, `107` width-coded); 765 owner/node joins; 31 torus charts | 45 owner charts (13 rolling-ball, 1 cylinder, 31 torus) close 7-frame adjacency and exact side relations; 31 torus rectangles pass 513×513 grids (`min` slack `0.100` mm); 577 uncharted packets resolve backward edge/vertex allocations without surface targets. | Corner containment alone is a filter rather than carrier identity (50,739 vs 52,715 grid test); 97 repeated targets and 18 unequal counts confirm fixed-nine owners do not index standard faces. |
| Class-37 & A5 rolling-ball jets | 183 typed A5 jets (CTC02/CTC05); 14 eight-ref class-37 frames; 64 header values | All 64 canonical width-1 headers decode (192 noncanonical rejected); A5 jets match ball radii (`<= 1.40e-12`) and opening angles (`<= 7.72e-12` rad); complete tails (`79`-byte production) and 14 class-37 frames satisfy two-radius and rolling-angle checks (`5,265` quintic samples). | Multi-extent continuations remain native; wire locus labels for hand bridges remain open in SN-18. |
| Consolidated edge headers & frames | 32,712 five-ref frames (`33` parts); 131 four-ref class-`5e` frames (`2` parts) | Width 1/2/3 header integers (`1..62,701`) and all five references match typed native data; 131 four-ref class-`5e` frames retain full payloads in a separate native arena without promoting neutral edges. | Recursive gap-search saved-placement copies respect the live temporary-byte ceiling (`396,932,880` bytes accounted in FTC10). |
| Classes `0x60`, `0x61`, `0x62`/`0x5f`, `5b`/`5c` | 79 parts; 5,214 control frames and 19,277 owner frames | Complete frames, logical source coordinates, reference addressing forms, and wire checks validate without assigning unproved topology ownership or standard face senses. | Three counterexamples refute any universal face-node identity-offset rule; final topology awaits independent member/location evidence. |
| Consolidated planes, revolutions, offsets, & fillets | 79 parts; 677 fillet constructions in 18 parts | Class-`27` planes (`ec/e4/c4/dc/d4`), revolution profiles, and 3 contextual offset charts verify; 783 fillet contact lanes pass support lifts at 2,349 points (`max` center residual `5.97e-12` mm). | 571 generic/unsupported fillet contact lanes abstain geometrically and retain native construction controls. |

Note: The golden suite maintains 26 frozen inputs and 52 golden files (golden-file floor 78); `standard_a5_rolling_ball` remains the tail-less rejection witness and `standard_a5_rolling_ball_complete_tail` exercises the complete 79-byte production.
