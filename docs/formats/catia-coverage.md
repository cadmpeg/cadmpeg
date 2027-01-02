# CATIA V5 `.CATPart` coverage

This document applies the cumulative support ladder to the CATIA V5 reader. It
records implementation coverage and verification gates. Byte semantics belong
in [catia.md](catia.md); unresolved byte meanings belong in
[catia-open-items.md](catia-open-items.md).

## Envelopes

The reader recognizes `V5_CFV2` part documents and classifies their geometry
storage as `standard_nested`, `fbb_only`, `zero_entity`, `e5_stream`,
`float_packed_inner_no_fbb`, `inner_no_directory`, `no_geometry_store`, or
`unknown`.

The codec score is L1. Geometry on the `standard_nested` layout (a nested
`V5_CFV2` stream with an FBB spine and the standard edge-table delimiter)
shows as extras. `unknown` is an inspection and retention envelope and
does not inherit geometry support. An `unknown` file, or an `e5_stream`
file whose stream holds template frames, datum planes, and curves only, that
stores no boundary representation reports `geometry.brep-absent`. A
`no_geometry_store` file reports the same code. A product does not. An early geometry stream
(`catia.md` §9.1) is read as an E5 stream.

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

- A compact `7C06` definition prefix with update-pending flag bit `04` on a
  `PRTSketch` or `Sketch` record sets `Sketch.solve.status` to `Stale`; on a
  body or set (`MechanicalTool`, `HybridBody`, `GSMTool`, or `Open_body`) or a
  non-suppressed body-producing feature other than `Solid`, it sets the
  affected `CurrentState.status` to `Stale` while keeping the transferred
  geometry unchanged. One `design.state-stale` warning lists those items.
  Bookkeeping, property, `MechanicalPart`, `Solid`, and sketch primitive
  records do not trigger staleness. A solid feature whose `Activity` `Boolean`
  record is false and whose `ResultOUT` is `FD <self> ResultIN` sets
  `Feature.suppressed` to true, charges `design.suppression-assumed` (DI-23),
  and is excluded from staleness.
- A standard face-local roster admits a 47-byte freeform core whose mid-bytes
  are `00 00` or `ff ff`, and a `0x60` spline row whose discriminator is
  `00 00` or `ff ff`. The decoder charges
  `geometry.freeform-core-mid-bytes-assumed` and
  `topology.curve-support-spline-form-assumed` for the `ff ff` forms. When the
  unique contiguous chain of the face count is absent, the first sequential
  SURFACE walk from `SurfacicReps` byte 14 supplies the roster and charges
  `topology.surface-roster-sequential-assumed`. That walk covers the header
  that states the face count and the roster that null cores follow. When that sequential walk is
  also absent, the decoder takes the analytic prefixes in raw `00 33`
  signature order and charges `topology.surface-roster-signature-assumed`.
- A standard face with one loop takes that loop as its outer boundary. On a
  plane, cylinder, or cone, several loops take the unique largest chart polygon
  as the outer loop when every other polygon lies strictly inside it and the
  boundaries do not touch or cross. The cylinder and cone chart is unwrapped
  axial angle and height. A full-turn loop, a boundary through the axis, and
  every other multi-loop carrier stay unspecified.
- After the display tessellation is attached, the boundary direction of the
  stored triangles directs every component of standard and point-run loops
  joined by shared edges. The largest triangle of a face gives the face sense.
  A component without display triangles takes its loop direction from the
  stored senses of its planar faces.
- A complete standard face run emits a display tessellation. A unique complete
  indexed visualization-point table supplies trim handle `h` from table entry
  `h`. Triangle groups keep trim-record order.
  Edge-table handle sequences are feature edges. The run keys its faces to one
  transferred body when exactly one standard face-ordinal group has the run's
  face count. A point-run spine whose solid did not transfer stays unbound.
  A point-run solid emits the same tessellation from its
  width-1 trim chain. That run keys trim record `i` to face `i` when every
  nonempty record lies on the carrier of its face. Otherwise it keys a trim
  face to the unique transferred plane that holds every triangle vertex
  within one binary32 ulp. A trim face that lies on no such plane keys to the unique analytic carrier that
  holds every triangle vertex within `2e-3` mm and whose loop AABB holds
  those vertices. The loop AABB is the box of the loop vertices and of each
  circular edge's axis-aligned extrema on the stored parameter range. Entry,
  secondary, and scalar counts use `count()`, and an
  attribute prefix with either coordinate mode is the same header. A face
  with a handle outside the
  admitted rows is omitted and reported as `geometry.display-mesh-face-unmapped`.
  A face run whose edge walk closes, but whose trim chain or vertex table
  does not, is omitted the same way and the count is the run's face count.
  Edge rows whose width is not the width of a trim chain that does close are
  not that loss.
  Several complete tables that store different points pair to a face run
  by vertex-table containment, then by the nearest preceding table.
  Table starts and the vertex-table position are offsets in the
  reconstructed main data stream.
  A face run whose edge tables do not close reads the trim chain that a
  `00 <form> 02 0a` marker declares, when that chain has one packet per face
  row and ends on the first row. Its table is the nearest closed table before
  the marker. Several complete tables that neither the face runs nor a
  declared trim chain read are `geometry.display-mesh-table-unreadable`.
  When the standard and FBB edge walks do not close, one display walk uses
  delimiter `10 14 04 ff ff 00 00 00`: either one width-2 table of kind `0x01`
  or `0x02`, or a width-1 kind `0x01` table and a kind `0x02` table. Exactly
  one of those two forms must close. A mesh from that walk charges
  `geometry.display-mesh-delimiter-assumed`.
- A compact face-mesh node emits a display tessellation when §5.4.2 emitted
  none. The node count is `count()` after `ff ff 02 00`, `u32le` after
  `ff ff 00 ff`, or one byte other than `ff` after `ff ff 00`. Kind `01` stores XYZ rows. Kind `00` reconstructs rows from the 2-bit
  codes of §5.4.2. An upfront `50` or `51` face record supplies triangles,
  strips, and fans. Color `20` and `30` use mark `04 04 ff ff`. Color `b0` uses
  mark `04 04 ff`. A `51` record may omit the color header. A tagged `51`
  record stores `00 03` at flag `+49`. An untagged `51` record stores `00 03`
  at flag `+47`. Each admitted face is one triangle group. The stored sag
  is the chordal deflection. A face record that does not close is omitted and
  reported as `geometry.display-mesh-compact-face-unread`. A node that admits
  no oriented triangle, whose mesh leaves the decoded surfaces beyond the
  sag plus the binary32 spacing of the compared coordinates, whose mesh box
  does not contain the stored vertex box within that allowance, or whose
  vertices lie on no measurable surface, is
  `geometry.display-mesh-compact-unreadable`. A one-byte count, color `b0`, or
  a `51` record without a color header charges
  `geometry.display-mesh-compact-form-assumed`.
- A store of any layout emits its declared trim chains when §5.4.2 and §5.4.3
  emitted no display tessellation. A closed `count()` visualization-point table
  supplies the coordinates. The marker `00 <form> 02 0a` and a `count()` of
  §5.3 trim packets supply the triangles. The table entry count states a
  handle width of one, two, or three bytes. Each nonempty packet is one
  triangle group. The stored sag is the chordal deflection. Each admitted
  table is one tessellation. A mesh that uses an edge more than twice, that
  repeats a directed edge, that holds a zero-area triangle, or that covers
  the loop vertices of a transferred analytic face with no group on its
  surface, is `geometry.display-mesh-surfacic-unreadable`, and the meshes of
  the other tables stay. When a stored `05 08 01` vertex of a counted `01 06`
  table misses every vertex of the complete reading, the decode keeps no
  surfacic tessellation and reports the same
  loss. A table whose marker is present and whose declared trim chain
  admits no oriented triangle is the same loss.
- An E5 part emits a display tessellation when §5.4.2 and §5.4.3 emitted
  none and every transferred face is an E5 face. The file image supplies a
  closed `count()` visualization-point table, a finite non-negative sag,
  the marker `00 <form> 02 0a`, and a `count()` of §5.3 trim packets.
  Exactly one chain whose packet count equals the transferred face count
  is admitted. When no such chain exists, one closed table and one
  following one-packet trim chain for each transferred face are admitted
  in file order. The decoder searches and parses each chain up to the next
  closed table. Transferred face `i` is the E5 face in ascending numeric
  record-id order. Trim packet `i` binds to transferred face `i`. The mesh is
  emitted when every triangle vertex lies on that face's decoded surface
  within the stored sag of that chain plus the Euclidean length of the
  binary32 spacings of the three vertex coordinates, and the stored vertex
  box lies inside the mesh box within the largest stored sag plus the
  binary32 spacing of the mesh coordinate and the binary32 spacing of the
  stored coordinate. The decode
  charges
  `geometry.display-mesh-surfacic-form-assumed`. A chain that fails either
  check, or a one-packet table that holds more than one closed one-packet
  chain, is `geometry.display-mesh-surfacic-unreadable`. When two or more
  chains match the transferred face count, each table emits one unresolved
  tessellation. An extrusion, revolution, or rolling-ball face takes the
  surface check on its construction. Each transferred body of the faces has its
  own tessellation.
- An unresolved display tessellation binds to the one transferred body whose
  stored vertices are mesh vertices and whose faces hold every triangle group
  within the stored sag. A triangle group names its face when the groups and
  the shown faces are one to one. Coincident bodies, a body that several
  meshes show, and a mesh with a group of no decoded face stay unresolved.
- An inner-body-without-directory store emits no display tessellation. Its
  `MainDataStream` stores no closed visualization-point table, no walked
  compact face-mesh node, and no triangle index block (SN-4565C). The
  consolidated reference-plane complex of §3.2 is not transferred as the
  part body.

- Consolidated support tags remain separate from carrier offsets, record order,
  and header tokens. The existing circle resolver requires a unique identity
  and a compatible constant-V arc chart; a conflicting identity does not fall
  back to another geometric candidate. Duplicate-identity and conflicting-chart
  regressions exercise that rule. Complete identity-free carriers retain their
  geometry without receiving a persistent support tag.

- Outer-body FINJPL inventory and E5 candidate selection use the header-defined
  `[directory_length,directory_offset)` range. The trailing stream directory
  cannot contribute FINJPL segments, E5 census markers, E5 candidates, or
  external references. Preview images (`CATPreview`) and summary metadata
  (`CATPropertySets` with `CATSummaryInformation`) are read by name from the
  outer stream directory in both part and product documents, including
  multi-extent previews and little-endian or big-endian property sets. Valid
  JPEG previews transfer as embedded `image/jpeg` assets in `model.assets`,
  while native preview entries retain metadata without duplicating the image
  bytes. Summary metadata exposes `LastSaveVersion` (with optional `<HotFix>`
  or untagged text), `FirstStreamed`, `MinimalVersionToRead`, `CATBuildLevel`,
  `OMBDocument_0001` (save time in Unix seconds), and `Author` when present.
  `CATUserProperties` text entries also transfer as source attributes. Text
  source attributes omit control characters and charge
  `metadata.header-controls-omitted`.
- A `CATStorageProperty` block whose tail is `3b 10` and sixteen zero bytes is the
  document's own save-time name. Exactly one nonempty name becomes the root definition's
  `source_name` and the source attribute `document_name`. An external-document
  reference is a different block. The atom `__NULL_POINTER` after the name is neither.
  A project-flags segment that starts before the outer body still stores the block.
- Outer `Data` declarations use tables `0x00030001`, `0x00040001`, and `0x00050001`.
  The `u32le` at `r+36` is `ceil((n1+n2+2)/8)+1`, and the two names occupy
  `8*ceil((n1+n2+2)/8)` bytes. Table `0x00030001` is published from that frame.
  The other two tables are published when the identifier selects one logical stream,
  or when a block of the declaration holds the content of the container.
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
- Each transferred standard face population takes the effective colors of its
  source-ordered FBB face rows when each of its faces has a row. The faces of
  an E5 result take the concatenated FBB rows of the nested stream in record
  order when the two counts are equal. A display color of a
  `7C0B` group binds to the body, the feature, the container, the sketch
  entity, or the sketch constraint of its record (`catia.md` §7.4). A second, different color of a record
  and the color of a record that does not transfer stay unresolved bindings that
  name the entity and the value block. In a product document, the color of an
  instance binds to its occurrence, and the color of a definition to its product
  definition; `assembly.component-color-rank-assumed` counts these colors.
  Appearance assets are deduplicated by
  RGBA value. Coverage counts decoded colors, unresolved colors, assets, and
  bindings. `attributes.visualization-unbound` gives the number of face colors
  without a face, of unresolved colors by the class of their record, of display
  values without a transfer by their property, and of blocks without a reading.
  It does not count the look that a user did not change.
- A material name of the part, of a body, or of a set transfers with the
  density and the rendering that the material container stores (`catia.md`
  §7.4). Other properties of a material, and its texture, stay native. A
  material name without a target, a density or a rendering value without a
  reading, or a texture reports `attributes.material-untransferred`.
- Structurally complete object graphs retain design objects, ordered fields,
  exact field classes, and inter-object reference
  occurrences. Each graph retains its exact outer `Data` declaration and
  selected stream when one declared stream completely contains the graph, and
  its exact containing FINJPL segment when one completely contains the graph;
  cross-container and cross-segment references remain valid. The decoder reads
  every entity identity with the token table of `catia.md` §7.3, assigns owner
  and root roles only to a head that the head grammar covers completely, and
  names each object by the compact class of its paired entity. Payload
  references distinguish resolved fields, null, and other unresolved
  identities.
  Complete reference-signature packets retain the exact signature and its
  validated source-ordered symbol, decimal, call, comma, hexadecimal qualifier,
  and difference instruction program with payload-relative offsets. Coverage
  partitions the two prefix atoms. Fixed type atoms, the signature-length
  extent, and the `E`-symbol count equation gate the packet. The two field
  ordinals of the packet name catalog entries, not entities.
- Equal-cardinality all-reference lists spanning every field of a design object
  retain their source-ordered columns and ordinal-aligned rows as one parallel
  reference table. Each column retains its source field, list-tag payload
  offset, and source field class as one incidence. The row position retains the
  aligned list-item ordinal, and every cell retains its payload-relative byte
  offset. Resolved cells retain the exact target field class; resolved, null,
  and unresolved target identities remain distinct. Coverage partitions
  classified and unclassified columns, resolved, null, and unresolved
  target cells, classified and unclassified target cells, and matched and
  unmatched rows. A row retains its
  matching design object only when every classified column selects a distinct,
  identically classified field in that object. The match does not assert schema
  membership or semantic operand roles.
- Complete non-value entity suffixes retain escaped words and states,
  standalone `81 49` tokens, fixed `FE F6` payloads, and paged-atom state
  values as disjoint typed productions.
- Relation-expression coverage partitions distinct expressions into those that
  a formula relation references and those that none references.
- The stream header of a legacy run states the version and the byte
  order that its productions have, and a record opening stands before each
  identity. A run whose extents do not abut is read from its logical stream.
  Legacy identity runs admit and retain the `81`, `82`, `83`, `84`, `E5`, and
  `FD` record leads. A run without record leads transfers its design records and
  has no native record. The object records of a run state the type, the prototype,
  the owner, and the references of each entity. A product document transfers its
  definitions, instances, components, and placements from them. An instance
  without a stored position takes the frame of its assembly, and the decode
  reports `assembly.instance-placement-assumed`. In an object graph, the same
  reading has no report. The descriptive texts, the user properties, and the show
  states of the definitions and the instances transfer, and so do the positions,
  the show states, and the activation states of nested instances.
  `assembly.nested-placement-assumed` names the occurrence of each such
  position, and `assembly.nested-state-not-transferred` counts the nested instances with a
  state that no override holds, also a flexible component.
  `assembly.activation-assumed` names the occurrence of each instance that a
  stored state leaves out. The constraints between components transfer as joints, also for a
  picked element without readable geometry and for the copies of a flexible
  sub-assembly. The connections of assembly features do not
  transfer, and `assembly.application-data-not-transferred` counts the
  containers of other applications. Vendor-footer- and outer-directory-bounded compact schema
  programs retain their exact bytes, offsets, boundary kinds, and
  inclusive-length identifier packets. Each legacy identity run retains its
  exact outer container binding. Every schema field retains its role text or
  table entry, selector, lead, flags, kind, stored value, and exact payload.
  Every typed value retains its type, type name, and value. Legacy relations
  retain their expression and signature. `synchrone` fields count the synchronous and
  asynchronous relations. An inline real transfers as a parameter under its role
  from a run the outer-container rule admits. When the modeling container
  is unresolved, a run bound to `CATPrtCont` or `CATProdCont` admits it
  too. The value has no unit. A final
  role segment `Diameter`, `CBDiameter`, or `Radius` is a length in
  millimetres; every other role is a dimensionless real. A named value record
  transfers as a length, angle, real, integer, Boolean, or string parameter. A
  value of another quantity or enumeration transfers as its stored number.
  Legacy parameter transfer is restricted to the unique declared part-history
  container; unbound runs remain eligible only in declaration-free fragments.
  The design run of a part and the runs of its materials have an object graph,
  a value block, and a catalog that restate them, and the readers of a stored
  object graph give their design: the feature tree and its bodies, the operands,
  the sketches and their constraints, the picks of edges and faces, the
  formulas, the parameters, the names, the display colors, the visibility, and
  the materials. The class of a record is the one that its type identity
  states. `history.legacy-runs-unresolved` counts the runs without such a graph.
  An inline value of a feature record is owned by the feature; another inline
  value stays at document scope.
- A typed, named value of a lead-`2` record that a formula relation reads or
  drives transfers as one parameter with its value type, name, and stored value.
  It is document-scoped, unless a feature's direct parameter collection selects
  it: then the feature owns it, and gives its name and position. A value that no
  collection selects goes to the first feature on its owner chain. A value without
  a reading, or a check without an evaluation, gives a parameter without a
  value, and `history.parameter-value-unread` counts these parameters. An active formula
  relation transfers its expression and dependencies on its result when the
  evaluated expression agrees with the stored result, or when the result stores
  no value. `history.formulas-unchecked` counts the relations that transfer
  without this check, because an operand has no read value or a function has no
  neutral form. `history.formulas-untransferred` counts the other active formula
  relations, and their results keep the stored value.
  A formula that reads or drives a parameter of another document does not
  transfer. `history.external-parameter-unlinked` counts these formulas, the
  other relations that name such a parameter, and the values that repeat one.
  `history.formulas-inactive` counts the relations that the document holds
  inactive, which do not drive their results.
  `history.parameter-unit-assumed` counts area, volume, mass, and density
  values, whose unit is an assumption. Each formula relation retains typed
  expression and output incidences with their payload-relative byte offsets,
  stored identities, same-graph entities, and entity classes; the output also
  retains its null state. Coverage distinguishes resolved, null, unresolved,
  classified, and unclassified outputs and classified or unclassified expression
  incidences. Every formula symbol occurrence retains its UTF-8 byte offset,
  exact text, and the identity, entity, and class of the input that its number
  selects in the relation's `paramin` list; coverage partitions classified and
  unclassified inputs. Symbol-shaped string-literal content does not create a
  dependency. Typed signature inputs require canonical `#<digits>_` parameter
  symbols.
- Each member of a `ParameterSet` transfers as a document-scoped parameter with
  the name that the user gave, also where no relation reads it. The option
  `catia:parameter_set` holds the name of its set, and `catia:external` marks a
  copy of a parameter of another document. A value type without a neutral
  quantity gives a native kind with the stored value, which
  `history.parameter-quantity-native` counts. The permitted values of a
  parameter are the options `catia:permitted_values`, `catia:minimum`,
  `catia:maximum`, `catia:minimum_excluded`, `catia:maximum_excluded`, and
  `catia:range` (for a `Range` whose length is not four), and
  `history.parameter-domains-native` counts these parameters. A finite
  `Tolerance` pair `[lower, upper]` with `lower < upper` on a quantity parameter
  transfers as neutral `Tolerance::Deviations` in canonical units. A reversed or
  equal nonzero pair of that kind stays native under `catia:lower_deviation` and
  `catia:upper_deviation`, any other nonempty `Tolerance` stays native under
  `catia:tolerance`, and `history.parameter-tolerance-native` counts all these
  parameters.
- An active rule or law transfers as a parameter program, and each output that
  only it drives is assigned by that program. The program holds neutral
  statements where every construct has a neutral form and every output is a
  parameter; elsewhere it holds the source text with its resolved operands. The
  evaluated statements must give each stored output.
  `history.rules-unchecked` counts the programs without this check,
  `history.rules-untransferred` the rules and laws that state no program, and
  `history.laws-as-programs` the laws, whose formal parameters transfer as
  parameters with their stored values.
- An active check transfers as the Boolean parameter of its result, with the
  name of the check and its predicate as the expression.
  `history.checks-as-parameters` counts the checks, and the options
  `catia:check_severity` and `catia:check_message` hold their other fields. An
  equivalence transfers as one formula for each output.
- A design table that binds parameters and stores its cells transfers one
  configuration for each row, where the row in force holds the stored values.
  That configuration is active and has no overrides.
  `design.table-rows-assumed` counts the rows, and
  `design.table-rows-unstated` the tables that state no configuration. Each
  bound parameter has the options `catia:design_table`,
  `catia:design_table_column`, and `catia:design_table_row`.
- A reaction, a rule base, and an optimization set stay native, and
  `history.knowledge-objects-native` counts them.
- Complete native numeric-pair payloads retain their two prefix atoms and two
  source-ordered nullable binary64 slots with exact bits and payload-relative
  offsets. The fixed type, layout, and value atoms and exact two-slot framing
  gate this view. A field class does not assign coordinate or parameter
  semantics to the pair.
  Each `Formula` record retains its source expression and type signature.
  Coverage partitions typed and untyped signatures, and expressions
  referenced or unreferenced by complete formula relations.
  Parameters remain document-scoped until feature-instance ownership resolves.
  A `String` parameter transfers with the text that its suffix selects. A
  `Boolean` parameter transfers with its truth value.
  The expression reader builds one neutral tree with the types of the declared
  inputs, and the evaluation of that tree is the check against the stored
  result. The neutral forms are number literals with length and angle units,
  arithmetic, powers, comparisons, logical operators, conditionals, extrema,
  interpolation, trigonometric, hyperbolic, logarithmic, and rounding functions
  of `catia.md` §7.3. An expression with `round`, a measure of geometry, a text
  function, or a method transfers as its source text with its resolved inputs.
- A compact entity definition that selects `PRTSketch` and then `Sketch`
  transfers one sketch, taking its name from a nonblank `MMAlias` text
  property. The sketch's native record is the entity's design
  object, or the paired object record when the graph holds none. The
  `_FtrList` list of the paired object record is the roster. The `DataBloc`
  property of the record that `AbsoluteAxis` selects places the sketch. A
  roster `2DPoint`, `2DCstPoint`, `2DLine`, `2DCircle`, `2DEllipse`, or
  `2DPolyline` whose `DataBloc` holds the scalars of its class transfers one
  sketch entity in sketch coordinates. Curve `StartPoint` and `EndPoint` fields
  (exchanging arc ends when sense is negative one) and circle, arc, and ellipse
  `Center` fields assign start, end, and center defining roles to transferred
  sketch points whose positions agree within the document linear tolerance. A
  `2DSplineCurve` whose bounds span its control points transfers one native form
  with those points as its ordered fit points and no curve, and reports
  `design.sketch-spline-conditions-unread`. Any other `2D` class except an axis,
  or a member without these scalars, stays native, and the sketch reports
  `design.sketch-entities-unread`. An early `Sketch` record that selects its
  support transfers in the same way. An element of a set of projected elements
  transfers as a derived entity with its operation, its source, and its stored
  curve; the operation of an offset stays native. A compact `ConstraintDYS`
  record of the roster transfers one fixed without a value (reporting
  `design.sketch-fixed-assumed`), coincident, collinear, concentric (with equal
  keyed with `/equal` for two circles, and point-at-center giving the center
  role to a point lying there when `Center` gives no other point, or using the
  standing `Center` point, the sketch origin, or a minted `:center` point),
  tangent (including ellipse and line), parallel, perpendicular, symmetric,
  equal-distance, horizontal, vertical, or midpoint constraint, or one aligned
  or directed distance (including line length as the distance between its
  standing or minted end points, aligned or along a sketch axis, and the
  shortest distance of a circle and another operand), angle (with
  its directed sector from `CstAttr_Orientation` and `CstAttr_Side`), circle
  radius, or ellipse major or minor radius, whether `ftype` uses an entity name
  or the stated prefixed name. Each transferred dimensional constraint binds its
  `values` parameter when present in the same scope with the matching quantity
  kind and value, and marks a bound literal parameter driven when `mode_integer`
  is `2`. `catia.md` §7.3 states the types and their operands. The
  operands are transferred points, lines, circles, arcs, and ellipses of the roster and
  of its projected elements, for a fixed or a coincident constraint also a
  projected element without a curve,
  and the axes that the `SketchSupport` lists. Any other compact constraint
  stays native, and the sketch reports `design.sketch-constraints-unstated`.
  The first octet of the `MngFlgs` property states the construction and axis
  marks of a curve, and `CurrentCenterLine` also marks its line as a
  centerline and as construction. A feature that selects a whole profile sketch
  holding a curve with an unsettled `MngFlgs` mark (DI-20) reports
  `design.profile-marks-unread`.
- A body, a set, and a feature transfer with the display name of their record
  (`catia.md` §7.3.2). A body transfers with the visibility that the scene tree
  or its `VPGlobal` value states (`catia.md` §3.6 and §7.4).
- Other lead-2 named parameters are document-scoped with contiguous source-order
  ordinals and unique neutral names. Changed names retain the original spelling
  in `properties["source_name"]`. A feature owns the `LENGTH`, `ANGLE`, `Real`,
  and `Integer` values that its fields and its operand records select
  (`catia.md` §7.3). The first feature on the owner chain of any other such
  value owns it. `LENGTH` is millimetres. `ANGLE` is degrees and transfers in
  radians.
  A repeated role keeps the first spelling
  and suffixes each later member with `#` and a decimal. Structural ancestry
  assigns no feature parameter owner.
- The operands of compact features transfer from their named fields (`catia.md`
  §7.3.3): the profile, limits, direction, and thin wall of a pad or a pocket;
  the profile, turn, axis, and thin wall of a revolve; the profile and path of a sweep; the profile and
  thickness of a stiffener; the position, direction, diameter, depth, bottom
  (flat, drill point, or trimmed), recess, taper, and internal section sketch of
  a hole; the edge sets and sizes of fillets and chamfers; the faces and values
  of shells, drafts, and offsets; the tool and the kept side of a split; the tool of a closed surface, a sewn
  surface, and a thickened surface; and the seeds and layout of rectangular,
  circular, mirror, and user patterns; the faces and radius of a face fillet; and
  the size, pitch, and length of a thread and of the thread of a hole. A variable
  fillet has its radii at their points, without the law between them.
- A face, an edge, or a vertex that a feature, a sketch, a datum, a limit, or a
  pattern selects transfers by its name (`catia.md` §7.7): a face by the feature
  and the sketch element that make it and by the features that change it, an
  edge by its two faces, and a vertex by the faces that meet in it. An edge or a
  vertex of a wire or a border is the sketch element that makes it, or has the
  number that its feature gives. A plane, an axis, or the origin of an axis
  system transfers as that element. The color of a selected face transfers on
  the current face. The faces of the current body transfer with their kernel tag
  and their name. A name with several sources keeps the one that generates the
  element, under an assumed reading. The limits of a selected edge stay native.
  A selection reads the axes and the plane of a sketch, a surface or a wireframe
  feature that no set lists, and an element of another set. An element of
  another document stays native. The pick of an
  assembly connector names an element of a component document. It stays native
  and has the stored point on the element.
- Sheet-metal features transfer from their named fields (`catia.md` §7.3.3): the
  thickness, the bend radius, and the K factor of the part as a rule; walls,
  flanges on edges, extruded sheets, joining bends, flat bends, unfolds, and
  refolds; cut-outs, corners, chamfers, holes, patterns, and mirrors as the solid
  operations; and stamps with an extruded hole, a flanged cut-out, a point, a
  surface, a bead, a louver, a bridge, or a stiffening rib. A wall outside these
  forms, a web, and a stamp of another punch keep their values as native options.
- The operands of surface, wireframe, and transform features transfer from their
  named fields (`catia.md` §7.3.3): extruded, revolved, swept, lofted, filled,
  offset, extrapolated, joined, healed, extracted, split, trimmed, and filleted
  surfaces; translations, rotations, symmetries, scalings, and axis-to-axis
  motions; and circles, corners, splines, helices, parallel, connecting,
  smoothed, combined, projected, fitted, and intersection curves; and the inputs
  and the parameters of a user feature. The kept side of a
  split, the side of an offset, and stored mode numbers transfer under an
  assumed reading. An extract or a boundary states how its selection extends,
  and an extension by contact or tangency has an assumed reading. A class with no CADIR operation keeps its elements as native
  options.
- A `Solid`, `GSMBiDim`, `GSMMonoDim`, or `GSMZeroDim` record transfers as stored
  geometry. It names the transferred body that the naming report gives as its
  result (`catia.md` §7.7). A stored curve or point names no body.
- A geometric tolerance and a datum target the current faces, edges, or plane
  that the components of their shape aspects select. The linked feature control
  frame gives the zone, the modifiers, the unit basis, and the texts beside the
  frame, and the typed parameters give the lengths (`catia.md` §7.3.1). A
  constructed component and a tolerance without a readable frame keep their
  losses.
- Native camera programs and their associated catalogs remain retained native
  records. Camera names and view/capture field-class labels do not create design
  configurations, annotation ownership, capture membership, active TPS-view
  state, or geometric targets. These relations require independent native
  incidences.
- Operation-like schema labels retain native design-object identity, fields,
  values, and relations. Structural ownership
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
- A compact definition that names a principal plane, after `GSMPlane` or as its
  class, transfers that principal plane. The history ordinal is the first-field
  offset of the record's design object, or the record's own offset when the
  graph holds no design object for it.
- Exact separator-form owner declarations for `GSMPlaneAngle` and
  `GSMPlaneOffset` transfer unresolved constructed-reference-plane family nodes
  with source order, identity, and structural parent linkage. A
  declaration that a `GSMPlane` owns is the definition record of that plane and
  adds no second node. The transfer does not assign support, angle, signed
  offset, normal, in-plane frame, or construction dependencies; this slice does
  not raise the CATIA score.
- A point, a plane, an axis system, or a line that a definition record defines
  transfers its reference elements, distances, angles, ratios, and coordinates
  (`catia.md` §7.3.3). It transfers its position where the definition, a sketch
  on the plane, the display symbol, or the stored geometry of its result gives
  it. A sketch transfers the plane or
  the face that it lies on.
- Several non-primary envelopes transfer connected topology or exact analytic,
  NURBS, and procedural carrier subsets. These are extras until every
  cumulative gate in one closed envelope passes.
- Every standard topology attempt reports its curve-support population and
  attachment or exactly one failure stage: no curve supports, a missing face
  surface, no closure, an invalid closure, or an inadmissible model. A face run
  whose edge rows bind no indexed visualization-point table has no closure.
- The standard face spine admits both unflagged `30 04 04 ff` and flagged
  `b0 04 04 ff` rows. One edge table of either kind, or a kind-`0x01` table
  and a kind-`0x02` table, selects one handle width of one, two, or three
  bytes by landing on the complete counted vertex table. The color bytes of
  the delimiter select no grammar.
- A standard or FBB-only face run whose indexed visualization-point table
  selects a stored vertex at both ends of every edge row closes its
  boundaries from the stored runs of `catia.md` §5.4. A face that does not
  close transfers without a loop and charges `topology.stored-boundary-open`;
  the other faces keep their loops. A further use of a row covers an edge
  where two parts of a body touch. An edge whose curve misses a stored vertex
  states the miss as its tolerance or keeps the curve without a range, and
  charges `topology.edge-curve-misses-vertex`.
- A single kind-`0x01` table of `03 <n> 01` point runs, closed by the standard
  delimiter and followed by the counted vertex table, is the straight-edge
  table of a planar solid when the surface chain is one plane record per FBB
  face and a width-1 trim chain lands on that run. The planes within one
  binary32 ulp of every point of a row are exactly two. The face plane is the
  trim frame at the plane record's bounding-sphere center when that reading
  closes, and otherwise the plane of the trim record's vertex handles when
  that reading closes. The face loop is the degree-2 cycle of the edges on
  the plane. The count-header kind of a `03 <n> 01` table is `0x01` or `0x02`.
  A two-point row stores the ends of one edge. A longer row stores interior
  samples of one edge. One kind-`0x01` table, one kind-`0x02` table, or those two
  tables in that order emit an analytic solid when the unique analytic
  surface chain, the two-face bind, the line or circle rows, and the face
  cycles close as `catia.md` §5.2 states.
- The display triangles of a point-run store bind every row to its two faces,
  and each face run is one closed body. The `52` rows state lines, circles, and
  splines. A spline edge is the polyline through its samples and reports
  `geometry.point-run-edge-sampled`. A cone record without a half-angle takes
  the cone through the display vertices of its face and reports
  `geometry.point-run-cone-fitted`. A freeform face takes the stored surface
  that its tag names when that surface holds the display triangles of the face;
  otherwise it keeps its loops and reports
  `geometry.face-local-freeform-not-transferred`. A point-run table that no
  reading closes stays unresolved (SN-4565B).
- An E5 result face whose surface is a class-`0xd4` record uses the class-`0xe7` surface named by that record's counted reference and reports `geometry.e5-referenced-nurbs`.
- A standard freeform face whose tag equals a class-`0x00` face id takes the analytic or class-`0xe7` surface that face names when that surface decodes.
- E5 plane carriers store a unit orthogonal frame in the class-`0xc8` record.
  The stored frame is the plane chart, and the plane normal is
  `u_axis × v_axis`. A record without a unit orthogonal frame leaves the plane
  carrier unresolved. A bound that names an occurrence pcurve
  supplies the occurrence parameter at that edge end, including a value
  outside the stored native range. An occurrence whose bound does not name
  its pcurve takes a vertex already fixed by a named bound. A component
  with no fixed vertex stays unresolved.
- Rooted E5 loop traversal uses the complete loop relation and the face-aligned
  root sign at roster position plus one. Every member must yield the same
  nonzero loop-local sign. A class-`0x01` body admits the root endpoints
  `H=+1, S=−1`. When the stream stores no class-`0x01` record, the decoder
  admits a class-`0x08` root with `H=+3, S=−1` whose roster names class-`0x00`
  faces, and it transfers the unique such roster that names every class-`0x00`
  record of the stream. Tied longest rosters transfer when the stored
  coordinate rows name the union of the roster vertices, or when one roster's
  exclusive plane and cylinder surfaces contain every stored row. Other
  carrier classes on a tied roster are not scored. Without a selection, the last
  longest roster transfers and reports `topology.e5-stage-tie`.
  Other endpoint
  signs abstain. Shared-edge parity checks the resulting traversal; a missing
  body root or conflicting relation abstains.
- An E5 face takes the sense of its root sign, reversed when the neutral chart
  mirrors the native one.
- Every E5 reference and count admits every byte-mask token (`catia.md` §9).
- The counted `05 08 01` vertex tables of a file select its E5 result bodies
  among the stored rosters, and compact face meshes select them when the file
  stores no counted table. A file can transfer several result bodies. A stored
  population without a roster reports `topology.e5-result-unread`. A longest
  roster that no table stores, while shorter rosters account for every table,
  transfers with `topology.e5-unstored-body`.
- A class-`0xf1` wrapper of kind `4` puts a result face on its class-`0xd8`
  rolling-ball carrier. The carrier transfers as a procedural surface.
- A class-`0xd2` extrusion transfers as a linear sweep, and a class-`0xd3`
  revolution transfers as an axis revolution. Each owns its profile curve. The
  profile is a class-`0x78` or class-`0x82` model-space curve, or a circle,
  ellipse, jet, or NURBS pcurve on a plane. For an extrusion, a class-`0x6e`
  parallel offset curve transfers as an `Offset` over an owned linear sweep
  (or as that linear sweep when the offset is zero), and a pcurve on a decoded
  non-planar carrier (a class-`0xe7` surface or another extrusion) fits a
  model-space NURBS curve keeping its native parameter. Another profile leaves
  the face without its surface. A stream without a face record transfers
  neither.
- A class-`0xd7` offset surface over a decoded class-`0xe7` surface transfers
  as an `Offset` over that surface. A class-`0xd7` over another carrier stays
  unread.
- A class-`0xf3` ruled surface transfers as a NURBS surface of degree five along
  its limit curves and of degree one between them.
- A class-`0xd6` offset result uses its evaluated result carrier (including
  kind `0` naming class `0xd7` and kind `8` naming class `0xd2`). A
  class-`0xf2` wrapper uses its plane. A class-`0xf1` wrapper reads five, six,
  or seven references.
- Class-`0x98` ellipse pcurves transfer as rational quadratics. Class-`0x9b`
  function pcurves transfer as rational quadratics, polar rational quadratics
  on a cylinder or cone, or spherical great circles. Another pair of functions
  leaves the face unread.
- A transferred E5 result that uses an extrusion (including a class-`0x6e`
  offset profile or a fitted non-planar profile), a revolution, a class-`0xd7`
  offset surface, a class-`0xf3` ruled surface, a class-`0xf2` wrapper, a
  class-`0xf1` wrapper with more than five references, a class-`0xd6` result
  that is not a plane, a class-`0xd8` record with maximal limits wider than its
  section limits or with knots wider than its spine range, or a class-`0x98` or
  class-`0x9b` pcurve reports `geometry.e5-form-assumed`. A standard freeform
  face on such a class-`0xd8` record makes the same report.
- A withheld E5 result body reports `geometry.brep-not-transferred` with the
  number of its stored faces and the cause.
- E5 edges require five object references followed by one packed or wide tail
  (`catia.md` §9). An attribute, a nonzero edge word, or a nonzero face byte
  reports `topology.e5-record-tail-unread`. Another tail or an incomplete
  reference rejects the topology graph. Native records keep the tail bytes and
  the sense.
- An E5 `0xa0` jet stores its native range as the two trailing `f64le`
  values. The range is strictly increasing and lies inside the knot domain.
  The first knot can differ from zero.
  A transferred result that reaches a range other than the full knot domain
  reports `geometry.e5-jet-native-range`.
- An E5 edge with no occurrence on the reference facet of its curve support
  takes the curve of its first co-facet occurrence, or of another one with an
  exact lift within the map accuracy of `2e-3` mm, and reports
  `geometry.e5-cofacet-curve-assumed` with the count of those edges.
- An E5 vertex that an edge end misses by more than `2e-3` mm takes its
  tolerance from the map accuracy of the curve supports of its edges that
  repeat it as the fit tolerance, and reports
  `geometry.e5-vertex-tolerance-assumed` with the largest tolerance.
- An E5 result transfers the faces that it reads. A face without a complete
  boundary, or with a shared edge in the sense of its neighbour, leaves the
  result and reports `topology.e5-face-unread`. A face
  without a readable surface keeps its boundary and reports
  `geometry.e5-face-carrier-unread`. A decoded surface that no face and no
  curve of the result uses is not in it and reports
  `geometry.e5-surface-unused`. A result without a readable surface is
  withheld.
- A result root that no body names is a sheet body, also when its faces close.
  The faces of datum planes and axis systems are not result faces.
- An E5 jet or NURBS occurrence whose named bounds descend lifts to an edge
  curve over the ascending interval of the reversed pcurve.
- E5 jet and NURBS bounds resolve their one-based distinct span code and
  local scalar to the native knot parameter before selecting occurrence
  direction. NURBS knot repetitions do not count as extra arcs; a nonzero
  first knot remains part of the conversion even for code one. Arc scans
  charge the work budget.
  Unknown arc numbers, missing representations, repeated entries, and
  out-of-span values leave the binding unresolved. A bound that does not
  name the loop occurrence pcurve leaves that occurrence's parameter
  direction unresolved and does not reject the face. A named bound
  parameter is the occurrence coordinate on that pcurve. One pcurve record
  can bound several loop occurrences, each with its own interval. An entry
  that names a reached pcurve with an unknown arc, a repeated entry, or an
  out-of-span value leaves the face unread. Paired analytic line/plane-jet supports use
  the line's full affine UV map and owning carrier chart for the physical
  circle branch; negative slopes and nonzero offsets remain intact.
- E5 curve-support sides admit direct p-curves and finite acyclic chains of
  curve-support records, including a boundary support. Missing sides and
  wrapper cycles reject the graph. When a wrapper side does not resolve
  directly, the two radial loop occurrences supply the ordered support sides
  only after endpoint and parameter-range agreement.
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
  vertices and wire-body ownership. When the visible-body list resolves, only
  the carriers that a shown wire uses are edges. The axes of an axis system
  and the edges with flag `83` stay curves.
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
- An edge without a curve record takes the section of its two carriers, which
  the display points select (`catia.md` §5.6 "Section edges"). A carrier can be
  an extrusion, revolution, rolling-ball, or offset construction without a
  solved surface. The section is an exact line, circle, ellipse, conic, or
  isoparametric curve, or a cubic spline with a measured tolerance and its
  pcurves. The intersection construction stays. Beside an unresolved carrier the
  edge is the lift of a stored support pcurve on the resolved carrier, or the
  polyline of its display points, which reports
  `geometry.point-run-edge-sampled`. An edge without a resolved form is counted
  in `geometry.edge-curve-not-transferred`.
- A standard circle or ellipse edge takes its interval from the stored display
  samples of its edge-table row when the samples follow exactly one arc. The
  other branch relations apply to the rows that the samples leave unresolved.
- A standard circle edge without a face-side branch witness uses its exact
  two-support object-stream pcurves when both lifted endpoint and midpoint
  samples agree, match the physical endpoints, lie on the circle, and preserve
  one oriented support-carrier axis.
- Exact `a5 03 32` rolling-ball limit curves retain every correlated standard
  spline edge candidate whose two physical endpoints have unique curve
  parameters and whose endpoint and midpoint witnesses agree with every
  resolved adjacent face carrier. The solved topology binds a 3D NURBS carrier
  only when its unordered endpoint pair selects one candidate; edge reversal
  reverses the active parameter interval. A limit curve with another unordered
  endpoint pair does not bind the edge.
- A circular edge on a standard sphere transfers as a line, a great-circle
  locus, or a degree-5 spline with a stated fit tolerance. A standard sphere
  without a stored frame takes the polar axis that leaves the fewest circular
  edges without a straight image. A great-circle arc that passes over a chart
  pole has no pcurve and is reported.
- A standard binary32 cylinder, cone, sphere, or torus face carrier is refined
  to its complete consolidated binary64 frame when quantization selects exactly
  one same-family record. One exact carrier may refine repeated face carriers;
  missing and multiply matching records leave the standard carrier unchanged.
  The comparison takes both signs of zero as one value and rebuilds the third
  axis component as the standard record does.
- An edge whose edge block resolves on one carrier only, and whose faces take no
  pcurve from the block, still takes its curve from its consolidated pcurves.
- An edge that takes its curve from a consolidated pcurve on a plane, cylinder,
  cone, sphere, or torus record keeps that pcurve on each face that has the frame of
  the record. A face with another frame gets no pcurve from the record.
  When the edge names no face for its pcurves, the one face with that frame
  takes the pcurve.
- A cylinder takes its frame from the zero mask of its two radial directions.
  A cylinder whose range origin disagrees with the midpoint of its
  circumferential interval and its radius is rejected.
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
  `21d6`, or `21e8` parameter-space NURBS curve, including the weights of
  `2199` and `21d6`, together with its inline UV endpoint pair. Plane pcurves lift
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
  Object-stream `b5 03 21` and `a8 03 21` pcurves require one complete clamped
  polynomial B-spline of degree 1 through 5 with interior multiplicities from 1
  through the degree, and a complete finite tail. They transfer with their
  stored knots, multiplicities, and poles over the interval that the two arc
  limits select. Class-`06` stations on class-`20` and class-`21` pcurves count
  arcs from the stored first-arc index. The typed pcurve retains the positive
  second local limit. Decode coverage counts structurally typed and
  reference-resolved limits independently, including when no topology graph
  closes.
  Object-stream class-`1a` pcurves are ellipses. They require the exact
  full-turn domain relation and transfer as rational quadratic arcs over their
  stored intervals, with a span end at each vertex station.
  Object-stream class-`1d` pcurves require the complete principal or
  equator-reflected sphere great-circle grammar, exact redundant chart relations, and a support resolving to the
  exact class-`2a` sphere chart. They transfer as analytic spherical
  great-circle pcurves and exact model-space circles. Their edge class-`06`
  stations bind loop endpoints and vertex-incidence coordinates; chart-bound
  stations are the endpoint fallback when no valid edge span exists.
  Class-`24` support curves and class-`14` fixed-direction curve offsets feed
  class-`2c` extrusion carriers and class-`30` surface offsets. A transferred
  class-`2c` carrier retains its directrix construction and may trim it to a
  contained active parameter interval. The two
  arc limits of the class-`2c` record select that interval by the arc rule of
  the supporting class-`20` or class-`21` pcurve. A class-`30` kind-`21`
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
  Exact circular-helix constructions retain cubic caches whose first and last
  knots are bit-identical to the analytic angular interval, so their edge
  ranges remain inside the canonical cache domain.
  A transferred standard-nested, E5, object-stream, or zero-entity loop is a
  ring of oriented edge uses. The edges of the ring give the vertices of its
  corners. A vertex use marks a pole on a loop, and these loops state none.
  Each pcurve use states its parameter interval in the direction of the use.
  An object-stream pcurve whose stored interval is not a span of its curve gives
  no pcurve use and charges `geometry.pcurve-source-use-untransferred`.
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

E5 NURBS current-limit programs admit the identity parameterization with disabled extrapolation. AA pcurves use the two tail-defined arc-local limits, including an inset lower limit. E7 surfaces require a current rectangle inside the knot domain and transfer the complete domain. Arc numbers count from the stored first-arc index of each axis. An E7 surface with a nonidentity parameterization, active extrapolation, an axis word `1`, or no suffix, and a rational AA pcurve, transfer their stored knots, poles, and weights with `geometry.e5-nurbs-form-assumed`. A nonidentity AA program and malformed limits retain native bytes and abstain from this geometry route.

Complete E5 `0x00aa` and `0x00e7` NURBS cores retain their complete current-limit programs in `e5_nurbs_limit_programs`. Each entry keeps its physical offset, frame length, persistent record ID, complete class word and payload-relative trailer offset. Binary64 fields use raw integer bits. Unsupported affine and extrapolation controls remain stored without geometric admission. Equal persistent IDs at distinct physical offsets remain separate records.

E5 curve supports retain complete mode-0, identity mode-1 and mode-2, affine mode-3 and sampled mode-5 programs in `e5_curve_supports`, indexed by physical source offset and persistent record identity. A class-`0xc0` record uses the header range as its useful reference interval. A two-reference class-`0xbf` record uses those class-`0xc0` productions. The header after the counted references is `80+n mode 00` or `n:u32le mode 00`, where `n` counts the programs. A mode-5 sample count is the byte `80+n` when the tail length is `53+16*n`, and `n` as `u32le` when the tail length is `56+16*n`. A transferred result that reaches the `u32le` count reports `geometry.e5-wide-sample-count`. The graph and Native arena share one program parser. A stored end parameter of one facet gives the occurrence parameter of the other facet through the program. The graph also keeps the facet references of a support whose programs match no production, and a transferred result that reaches one reports `geometry.e5-support-program-unread`. The Native arena does not hold that support. Unknown modes and malformed tails remain in the original bounded source payload. Accuracy, fit tolerance, fixed limits, active limits and both sampled lanes remain distinct. The reference facet supplies an exact lifted curve. Without one, a co-facet within the map accuracy `2e-3` mm supplies its exact lifted curve, and otherwise the reference facet supplies its parametric surface-curve construction. A chart line along one axis of a NURBS surface lifts to the exact isoparametric curve. A sole occurrence of another facet does not supply the edge curve. The greatest map accuracy of the supports that name a facet is the fit tolerance of its neutral pcurve. A sampled jet or NURBS inverse keeps a grid parameter that lifts within `2e-3` mm when refinement does not. A two-surface neutral context requires normalized line pcurves with independently affine lifts to the same ordered locus; endpoint agreement and sampled correspondence sites do not establish that map. The source co-facet and complete correspondence remain in Native data.

Indexed visualization coordinates bind width-three trim endpoints to counted coordinate rows by exact binary32 coordinate equality. Header counts and the mode-0 scalar count use `count()`. A mode-0 table may follow an attribute prefix of one or two finite binary32 words per entry; those words are not coordinates. Several tokens may occur. A standard face run selects its table by `catia.md` §5.4. Multiple trim handles can bind one logical vertex. An entry within `1e-3` mm of one stored coordinate selects it, an entry within `1.5e-2` mm selects it and reports `topology.table-vertex-tolerance-relaxed`, and stored vertices with one coordinate take one vertex fan each and report `topology.coincident-vertex-fan-inferred`. Coordinate rank does not bind endpoints.

FBB/E5 route precedence follows complete standard and two-table FBB-only walks before the positive-vertex partial-spine fallback. An FBB run that no edge-table grammar admits, that closes no point-run solid, and that has no coherent E5 stream beside it takes the object-stream route. When the E5 result has no face or is incomplete, a complete nested standard or FBB-only walk or a closed point-run solid can take its place (`catia.md` §1). The decode reports `topology.e5-nested-spine-fallback`, or `topology.e5-nested-spine-withheld` when the nested population holds faces and fails a condition. Subordinate width-one/D(1) table pairs and width-two kind-2-only populations retain their nested source bytes; E5 topology comes from the independently bounded E5 graph. That graph is the closure of the selected result faces; a record outside the closure does not withhold the body. A result graph that parses and does not transfer emits no body for its vertex roster. Geometry, topology and Native support inventories share the E5 frame-span reader. Frames of kinds `0x03`, `0x13`, `0x43`, and `0x53` are part of that inventory and share one payload layout per class. The route witness still counts only kind-`0x03` frames. A template frame of kind `0x83` or `0xc3` at an exact frame end is skipped whole. A stream whose extents are not stored in logical order is read in logical order.

Object-stream B5/A8 loops admit the complete 62-byte numeric terminal with six distinct canonical compact controls, four finite binary64 fields and six finite binary32 fields. Terminal admission exhausts the owning frame and keeps member identities, counts and signed occurrence controls independent. Compact construction-domain owners, A9 loops, E5 loops and FBB trim cycles use their own bounded productions.

Object-loop member triples retain the edge occurrence sign, the composite pcurve-to-edge-curve parameter orientation and the pcurve occurrence sign separately. Class-`06` stations retain both the local parameter and compact arc number. Endpoint station selection accepts equal repetitions and rejects conflicting arc numbers even when the local scalars match. A standard body whose ranged edge curve evaluates off its vertices beyond the coincidence allowance is withheld, and the stored vertices remain as unbound points.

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
The first loop control is retained independently. It gives the traversal of the
loop in the native surface chart.

The signed class-`61` member of a face selects its sense relative to the native
chart, and the first loop control then selects the traversal of each of its loops
in the shell (`catia.md` §6.7). A face without one signed member takes the
traversal that makes the two uses of each shared edge opposite. The neutral sense
also composes the parity of the neutral carrier and the native chart, which can be
odd for a cone and a torus. A cylinder with a nonpositive scale, a cone without a
neutral carrier, and a direct NURBS carrier with a reversed normal have no
established parity, and their faces are withheld. All owned loops must repeat the
face carrier. The carrier geometry is unchanged.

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
kind. Complete closed-loop wire recovery remains a separate transfer. The
faces of datum planes (flag `83`) and of axis systems are outside the
population.

The completeness regression starts with two faces sharing all three edges.
It removes one face's pcurve binding and marks the source graph incomplete.
Transfer declines without mutating the neutral document; dropping that face
would produce a sheet from a topology-closed population.

## Single-carrier object-stream faces

A counted face has one carrier and any number of owned loops. Transfer rejects
an extra surface alias in a loop slot. Carrier construction dependencies remain
separate from face ownership.

## A5 rolling-ball header values

The parser retains every canonical width-1 header value and applies one
degree-5 jet grammar. The regression covers all 64 canonical values with
unchanged site data and rejects all 192 noncanonical bytes.

## A5 rolling-ball tail admission

Admission requires a complete tail after the three geometric jet blocks.
The parser checks exact branch lengths, finite lanes, current and maximal
limit containment, both reference-scalar copies, controls, and map terminals
before it retains site data. Arbitrary frame-bounded continuation bytes no
longer qualify as a complete rolling-ball carrier.

The typed scope resolves absent and explicit scalar jets. The scalar samples
stay inside their endpoint value range and retain the stored decreasing
direction. A map does not state its target source curve. Raw tail controls
retain their source polarity.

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


## Four-reference consolidated edge frames

A class-`5e` frame can store four references. Such a frame has one descriptor
owner and closes inside its reconstructed logical source. Its terminal is
`01`, `02`, `21`, or `25`. All four reference lanes use the one-byte
backward-distance or owned-child forms. The four operand roles remain
unassigned, and the five-reference parser abstains on this production. A
separate native arena retains every four-reference record with its complete
frame, source coordinates, header tokens, flags, reference values and forms,
and terminal bytes. It adds no fifth operand or neutral edge.

## Object-stream and carrier verification

### Object-stream framing and parameter maps

| Family | Admitted coverage and invariants | Refusals and open items |
| --- | --- | --- |
| B5 edge terminals | All eight terminal forms (`01`/`02`/`21`/`22`/`25`/`26`/`29`/`2a`) frame with payload exhaustion, unique descriptor ownership, and closed logical bounds; regressions preserve edge identity, curve reference, ordered vertices, and parameter incidences across terminal changes. | Terminal selection rules remain open. |
| Class-`0x18` parameter controls | Finite compatible lanes with complete control closure across inline (`4n+1`), `u8`, `u16`, `u24`, and synthetic `u32` operands; explicit direction norm error `<= 4.44e-16`; owner charts close with opposing-side `(1,2)/(3,4)` or consecutive-edge order. | Records with other controls are excluded; regressions reject contradictory controls, non-unit explicit directions, and invalid implicit-line scalars. |
| Class-`0x23` affine maps | Increasing intervals, matching positive tolerances, positive scale, and an endpoint residual inside the stored tolerance; an analytic-circle map agrees with the range of its target circle. | A reversed-slot definition is an identity map; the reversed non-identity direction remains open. |
| Class-`0x24` scalar relations | All 13 selector forms consume complete lanes, with explicit and elided closures; `consolidated_domain_relations` preserves frames, signed zeros, sites, and closures. | Unresolved operands emit no neutral geometry; golden covers negative scale, signed zero, and selector `0001`. |
| Class-`0x25` B2/B3/B4 maps | All nine selectors consume complete frames and retain pairing, allocation forms, sample order, signed accuracy, fit tolerance, and target sites in `consolidated_domain_relations`. | Sample arrays remain distinct from interval bounds; operand binding and multi-operand forms remain open. |
| A8 class-`0x25` `82` sampled maps | `sampled_parameter_maps` retains paired arrays, domains, zero and nonzero fit tolerances, and active subranges; wrapper operands dereference in-source; extrusion directrices lift over their active ranges. | `84` records and signatures outside the frame bounds remain excluded; interpolation between samples and charts other than plane, NURBS, and cylinder remain unadmitted. |

### Standard, consolidated, and rolling-ball verification

| Family | Admitted coverage and invariants | Refusals and open items |
| --- | --- | --- |
| Standard populations | A source-closed surface and support population pairs with one FBB layout without a bounds-containment failure. | An unmatched FBB layout routes via E5; standard midpoint arithmetic avoids overflow up to `1e308`. |
| Spline and cylinder frames | Standard spline and cylinder frames close; the endpoints of a cylinder pcurve match its edge. | Equal header numbers occur on unrelated operands, so header tokens do not assign persistent tags; the serialized factory relation remains in SN-12. |
| Analytic bounds and branch witnesses | Big-endian lengths at `+3` (analytic) and `+4` (support row) verify; the first three values of the trimmed-face bounds give the box center used by the admitted cylinder and torus branch rules. | A broader center-azimuth rule conflicts with cone and sphere faces; the remaining branch relations stay in SN-15. |
| Fixed-nine owners and A5 rectangles | Owner charts of rolling-ball, cylinder, and torus faces close the seven-frame adjacency and exact side relations; torus rectangles contain their sampled boundary; uncharted packets resolve backward edge and vertex allocations without surface targets. | Corner containment alone is a filter rather than carrier identity; repeated targets and unequal counts show that fixed-nine owners do not index standard faces. |
| Class-37 and A5 rolling-ball jets | All 64 canonical width-1 headers decode and the 192 noncanonical bytes are rejected; A5 jets satisfy equal ball radii and the opening-angle equation; complete tails and class-37 frames satisfy the two-radius and rolling-angle checks. | Multi-extent continuations remain native; wire locus labels for hand bridges remain open in SN-18. |
| Consolidated edge headers and frames | Header integers of widths 1, 2, and 3 and all five references match typed native data; four-reference class-`5e` frames retain full payloads in a separate native arena without promoting neutral edges. | Recursive gap-search saved-placement copies respect the live temporary-byte ceiling. |
| Classes `0x60`, `0x61`, `0x62`/`0x5f`, `5b`/`5c` | Complete frames, logical source coordinates, reference addressing forms, and wire checks validate without assigning unproved topology ownership or standard face senses. | No universal face-node identity offset holds; final topology awaits an independent member or location relation. |
| Consolidated planes, revolutions, offsets, and fillets | Class-`27` planes (`ec/e4/c4/dc/d4`), revolution profiles, and contextual offset charts verify; fillet contact lanes pass support lifts. | Generic and unsupported fillet contact lanes abstain geometrically and retain native construction controls. |

Note: The golden suite maintains 26 frozen inputs and 52 golden files (golden-file floor 78); `standard_a5_rolling_ball` remains the tail-less rejection witness and `standard_a5_rolling_ball_complete_tail` exercises the complete 79-byte production.
