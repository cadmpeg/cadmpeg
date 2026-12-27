# Onshape bundle open items

## ONSHAPE-001 — Evaluated quantity slots

Question: Which numeric quantity slots establish a length or angle unit?

Known: Dimensioned expressions carry unit suffixes. Coordinate fields use metres. A quantity with an explicit supported `units` string has a scale.

Need: The numeric-slot unit encoding and its relation to expression text.

Conflict: An omitted quantity unit permits several scales.

Note: A fillet, chamfer, shell or hole with a missing or out-of-range quantity is unresolved with `history.design-operation-unresolved`. A fillet or chamfer size, a hole diameter or a thread depth whose expression has no value keeps its parameter and charges `parameter.expression-text`. Another feature with an unresolved quantity stays Native with `history.not-supported`.

## ONSHAPE-003 — Exact next-face coverage

Question: Which stored data establish the `UP_TO_NEXT` target when a `booleanScope` selection is nonempty, and for non-planar or nearly parallel faces?

Known: Planar faces of live bodies with closed line boundaries establish exact first intersection and complete coverage for a closed convex line profile. Each body stores `type` and `consumedByComposite`. A `booleanScope` list names target bodies by deterministic ID. The `UP_TO_NEXT` end condition stores no face, no distance and no scope-to-face relation. A non-planar live face, a live loop that is not one closed chain of line edges, and a live plane whose normal has a dot product with the travel direction that is nonzero and at most 64 times the double-precision epsilon in absolute value each prevent the target.

Need: A stored statement of whether a nonempty `booleanScope` list limits the faces that can end the travel to the faces of the listed bodies or leaves every live body a candidate. Stored exact intersection data for a non-planar face, for a loop that is not one closed chain of line edges, and for a plane nearly parallel to the travel direction, with the dot-product threshold at which the stored result changes from an intersection to none.

Conflict: A listed scope lets the faces of unlisted bodies either block or not block the travel.

Note: A feature with a nonempty `booleanScope` list, or with a blocking face of an unsupported form, retains its feature as Native with `history.not-supported`.

## ONSHAPE-004 — Thin sides of mixed curve groups

Question: Which source query fields establish the shared material side of a mixed curve group?

Known: Explicit wall flags and a closed carrier sense establish symmetric walls and one-curve sides, as does a stored line direction over an increasing parameter interval. A reversed interval is ONSHAPE-007.

Need: The selection order, orientation and join rules for mixed carrier groups.

Conflict: Different carrier directions can assign opposite material sides within one group.

Note: Unresolved thin forms retain their feature as Native with `extrude.thin-not-supported`.

## ONSHAPE-005 — Omitted hole construction facts

Question: Which source conventions establish an omitted drill-point angle, depth reference, thread hand and thread presentation?

Known: Explicit `tipAngle` and Boolean `depthToTip` establish an angled blind bottom. A standard value can carry `hand`, `modeled` and `cosmetic` facts.

Need: The omission rules and the source encodings for each hole standard family.

Conflict: Opposite hands and alternate depth references change the construction.

Note: A `Tapped` standard value without `hand` reads as right-handed, an omitted `modeled` or `cosmetic` field reads as `false`, and a blind hole with no `tipAngleStyle`, `tipAngle` or `tipAngleV2` row reads as a 118 degree drill point with the depth measured to the shoulder. Another blind drill point without `depthToTip` also reads the depth to the shoulder. A blind tapped hole without `tappedDepth` reads as a thread over the whole hole depth. Each reading charges `history.hole-default-assumed`. A `Clearance` standard needs no hand. Other required construction facts that do not resolve leave the hole unresolved with `history.design-operation-unresolved`.

## ONSHAPE-006 — Negative revolve quantities

Question: How does a negative one-direction revolve quantity combine with the source axis and direction flag?

Known: Angular variables retain signed values in radians. A neutral one-sided revolve uses positive travel about its stated axis.

Need: The source rule for signed angular travel and its relation to `oppositeDirection`.

Conflict: An absolute parameter value contradicts its signed expression.

Note: A negative revolve quantity retains its feature as Native with `history.not-supported`.

## ONSHAPE-007 — Thin side of a reversed line interval

Question: Does a one-sided thin line use the directed profile or the stored `dirX` and `dirY` carrier when `endParam < startParam`?

Known: A decoded line runs from its `startParam` point to its `endParam` point. `WallSide::Right` is the right side of the open profile seen looking against its normal. The decoder maps a positive `thickness1`, zero `thickness2` and false `flipWall` to `right` for an open line.

Need: A stored one-sided thin extrude over a line with `endParam < startParam`, its sketch frame, wall flags and final STEP body. A matching increasing-interval case establishes the control.

Conflict: Reversing the parameter interval reverses the profile tangent relative to the stored carrier direction.

Note: The decoder retains its current side mapping until stored wall geometry establishes the source convention. A one-sided thin wall over a line with `endParam < startParam` reports `extrude.thin-not-supported` naming ONSHAPE-007 and the side assumed.

## ONSHAPE-010 — Sweep profile frame

Question: Which frame rule does `profileControl: "NONE"` apply along a curved sweep path, which value applies when the parameter is omitted, and at which end does a path start whose curves do not all run one way?

Known: A sweep stores cross-section queries in `profiles` and path queries in `path`. The `profileControl` enum has values `NONE`, `KEEP_ORIENTATION`, `LOCK_FACES`, and `LOCK_DIRECTION`. The lock controls carry query lists. The plain form stores false `hasTwist` and `hasScale` controls.

Need: Build an asymmetric profile and a path with bends in two planes. Save each profile-control value, then save the plain control with its parameter omitted. Compare the parameter rows and section frames in the final body.

Conflict: Different frame rules can rotate an asymmetric section about the path tangent.

Note: The decoder states each `profileControl` value as the orientation of the sweep, and `keepProfileOrientation: true` charges `history.parameter-not-projected`. For a closed path, or a path with a curve that runs the other way, the decoder takes the way in which more of the curves run forward and charges `sweep.path-direction-assumed`.

## ONSHAPE-008 — Offset plane direction and alignment controls

Question: How do `flipNormal` and `flipAlignment` establish the offset plane frame?

Known: An `OFFSET` `cPlane` stores its support query in `entities` and its length in `offset`. Its controls include Boolean `oppositeDirection`, `flipNormal` and `flipAlignment`. With these controls false, the plane contains `o + d * n` and retains support normal `n`. `flipNormal` reverses the constructed normal. `flipAlignment` changes in-plane alignment, which the IR stores as `u_axis`.

Need: Build an offset plane on a default plane, place an asymmetric sketch on it, and save with each control changed separately. Compare the cPlane parameters, sketch attachment matrix and final geometry.

Conflict: Offset side, normal sense and in-plane alignment affect the placed sketch frame.

Note: A true normal or alignment control retains the feature as Native with `plane.not-supported`.

## ONSHAPE-009 — Offset plane on a planar face

Question: Which stored fields establish the oriented support frame of an `OFFSET` cPlane on a planar face?

Known: The `entities` query carries a deterministic face id. The rollback face stores `orientation` as `true` or `false` and a `PLANE` surface with `origin` in metres and a `normal` vector. A face sketch stores its attachment sense and in-plane axis in its `plane.normal` and `plane.x` fields. Coplanarity relates that attachment to the surface. The cPlane offset is a signed length. A sketch's stored `plane.x` retains its in-plane rotation relative to the datum plane, so it is not the datum plane's own in-plane axis; the decoder assumes that it is.

Need: Build offset planes on planar faces with each orientation value, attach asymmetric sketches, and save with positive and negative offsets. Compare rollback surface normals, orientation values, sketch attachment matrices and final geometry.

Conflict: Reversing the support normal changes the offset side. The surface normal and orientation value leave the in-plane axis unresolved.

Note: A face-supported offset plane resolves its origin and normal when a sketch on the plane stores an attachment whose normal, taken as the support normal, places the plane at the signed offset from the face. The decoder takes the stored x axis of that sketch as the in-plane axis and charges `plane.in-plane-axis-assumed`. Otherwise the feature stays Native with `plane.not-supported`. A `CURVE_POINT` plane at the end of a helix uses the same sketch x-axis assumption and charges `onshape/plane.in-plane-axis-assumed`.

## ONSHAPE-040 — Face sketch attachment sense against face orientation

Question: Does the sign of the `sketchMatrix` normal of a face sketch follow the rollback face `orientation` value?

Known: The `sketchMatrix` normal is collinear with the face surface normal and its sign is stored. The face `orientation` value is stored as `true` or `false`. The decoder takes the stored matrix normal as the attachment sense for either orientation value. Body-face extrusions (`extrude.face-orientation-assumed`) and Part Studio rollback evaluations (`history.evaluation-face-sense-assumed`) assume that `orientation: false` reverses the surface normal and `orientation: true` keeps it.

Need: Place sketches on faces whose `orientation` is `false` and on faces whose surface normal points into the solid. Compare the matrix normal sign with the surface normal and the orientation value.

Conflict: The stored sign can equal the surface normal, or the outward normal of the solid. The two readings differ on faces whose `orientation` is `false`.

## ONSHAPE-011 — Assembly mate frames and parameter quantities

Question: Which coordinate frame owns `matedCS` for a path through a
subassembly, and which feature parameters establish enabled mate limits,
offsets, and their signs relative to the evaluated connector frames?

Known: An assembly definition stores mate types and pairs of evaluated
connectors in `featureData.matedEntities`. `matedOccurrence` is an ordered
instance-ID path and can traverse a subassembly. Each `matedCS` stores
three-component `origin`, `xAxis`, `yAxis`, and `zAxis` arrays. Occurrence
transforms hold 16 row-major coefficients in the root assembly frame.
The feature response stores native mate parameters by `parameterId`.

Need: Save two instances of a subassembly with distinct rotations and a mate
to a child with an offset connector. Change the child's placement and compare
`matedCS` with the child and subassembly occurrence transforms. Save a two-part
revolute assembly with a lower angular limit, then an upper angular limit,
then an angular offset. Repeat with a slider's lower and upper travel limits.
Compare feature parameters and evaluated connector frames after each change.

Note: Limit rows are visible by mate type. The remaining limit question is
which connector end owns the bound sign. Bounds use the first-to-second
reading and charge `assembly.mate-limits-assumed`. No captured file establishes
an enabled bound.

Note: Nested frames use the part-local reading and charge
`assembly.mate-frame-assumed`. Unresolved solved sense charges
`assembly.mate-frame-unresolved`; a planar mate then retains its native
response. Enabled or unclassified parameters beyond the plain mate set charge
`assembly.mate-limits-unresolved` with their IDs. A boolean `enable` switch is
not charged. A switch set to `false` silences the limit or offset parameters
whose names carry its own qualifying words, and a switch with more qualifying
words than a parameter silences that parameter. Source responses remain assets.

## ONSHAPE-012 — Derived insert placement and configuration

Question: How do a stored `placement`, `location`, mate connector value, `configuration`, `partIdentity`, `includeMateConnectors`, `includeProperties` or `preserveActiveSheetMetal` of an `importDerived` feature move, select or add to the inserted bodies?

Known: The feature specification stores `placement` as `AT_ORIGIN` or `AT_MATE_CONNECTOR`, a `location` query list, the mate connector values `mateConnectorIndex`, `mateConnectorId` and `mateConnectorIndexInFeature`, and a `configuration` array and `partIdentity` in the `partStudio` record, and the Boolean controls `includeMateConnectors`, `includeProperties` and `preserveActiveSheetMetal`. Every one of them has a default, and the default places the bodies at their source placement.

Need: `importDerived` features that store a non-default value of one of these fields, with the rollback states before and after each feature and the referenced studio.

## ONSHAPE-013 — Chamfer default setback face

Question: Which face of each selected edge carries `width1` of a `TWO_OFFSETS` chamfer and `width` of an `OFFSET_ANGLE` chamfer when `oppositeDirection` is false?

Known: A `chamfer` feature stores `chamferType`, the setbacks `width`, `width1`, and `width2`, the angle `angle`, the Boolean `oppositeDirection`, and the edge selection `entities`. `oppositeDirection` exchanges the two faces of each edge. The feature record names no reference face.

Need: Build a block and chamfer one edge with `TWO_OFFSETS`, `width1` twice `width2`, with `oppositeDirection` false. Repeat with `OFFSET_ANGLE`. Compare the chamfer face's edges in the final body with the two faces of the selected edge in the rollback state before the chamfer, and with the edge's direction there.

Conflict: The two faces give mirrored chamfer faces.

Note: When `oppositeDirection` is false or absent, the decoder reads the first setback on the face whose loop runs along the edge in the edge's own direction and charges `history.chamfer-side-assumed`; `true` exchanges the faces.


## ONSHAPE-041 — Producer named by an untyped history query

Question: Does a stored query without `historyType` name the feature that created the selected entity, or the latest feature that modified it?

Known: A query can carry a `featureId` or an `operationId` with deterministic IDs. With `historyType: "CREATION"` the named feature is the creator. The rollback states give the feature interval that produced each stored topology ID. A tangent-propagating fillet re-identifies the edges it touches, so a later fillet or chamfer can select an edge whose rollback producer is the earlier fillet while the query names the block.

Need: Select an edge of a block feature, apply a tangent-propagating fillet, then select an edge the fillet created or modified in a second feature from the viewport. Save the second feature's query and the rollback states, once with the selection made before the fillet existed and once after.

Conflict: The named feature is the creator in one reading and the modifier in the other; the rollback producer is the later feature in both.

Note: The decoder keeps both features as dependencies when the named feature is an earlier body feature than the rollback producer, and charges `history.producer-assumed`. A named feature that is not earlier than the producer, or is not a body feature, refuses the operation.


## ONSHAPE-031 — Versioned hole dimensions and table paths

Question: How do unresolved REST lookup paths select table entries for V2 and V3 hole definitions?

Known: The hole feature stores `isV2` and `holeVersion`. The standard library selects versioned rows such as `styleV2`, `endStyleV2`, `holeDiameterV2`, `holeDiameterV3`, `tapDrillDiameterV2` and `tapDrillDiameterV3`. ANSI and ISO tables carry separate lookup paths for clearance, threaded and thread-class controls. A path selects an entry from a standard and style. A V3 marker with V2 rows uses the V2 dimensions; a V3 dimension row keeps the operation unresolved with `hole.version-unsupported`.

Need: The lookup path encoding and table entries for paths that omit resolved dimensions, and the geometry semantics of V3-specific rows.

## ONSHAPE-032 — Face selection witnesses

Question: Which reference direction and trim domain of a rollback face can accompany its deterministic id in a design selection?

Known: A feature input selection can name a rollback face by its deterministic id. In the rollback body details, a face surface has a type, an origin in metres and model coordinates, and, for a plane, a normal. A cylinder surface has a radius. The selection carries the origin and the unit plane normal as its witness point and direction. The face's loops name edges of the same rollback body.

Need: Save a cylindrical face and compare its rollback surface fields to establish the cylinder axis field. Establish the reference direction of a plane or cylinder, the cone, sphere and torus fields, and the face trim domains on the rollback body-details response, with their frames in a Part Studio.

Note: The decoder assumes that `axis` gives the cylinder direction and charges `topology.cylinder-axis-assumed`. A cylinder surface without `axis` charges `topology.cylinder-axis-missing` and omits the witness direction. Other surface types omit the witness with no loss.

## ONSHAPE-033 — Centered pattern counts

Question: Do centered patterns store per-side or total counts and extents?

Known: Linear and circular patterns store `isCentered`, `instanceCount` and a distance or angle. A second linear run stores the corresponding `Two` controls.

Need: Save a five-instance pattern with centering disabled and enabled. Compare the parameter rows and instance placements. Repeat with a circular pattern and a second linear direction.

## ONSHAPE-042 — Split front side

Question: Which side of the tool is the front side that `keepFront` keeps in a one-side `PART` split?

Known: A `split` or `splitPart` feature with `splitType` `PART` stores `keepBothSides` and `keepFront`. The feature record names the tool by a query and states no orientation for it. A record with `keepBothSides` false can omit `keepFront`.

Need: Split a block with a plane tool, `keepBothSides` false and `keepFront` true. Repeat with `keepFront` false, and with the plane normal reversed. Compare the kept body with the plane normal in the rollback state before the split.

Conflict: The two sides give complementary kept bodies.

Note: The decoder reads the front side as the side the tool's oriented normal points to, reads an absent `keepFront` as false, and charges `history.split-side-assumed` for each one-side split.

## ONSHAPE-043 — Sketch text metrics and baseline

Question: What units and glyph metric does `ascent` use, which sense does the baseline vector have, and how does `fontName` identify a font?

Known: `BTMSketchTextEntity-1761` stores string fields `text` and `fontName`, numeric fields `baselineStartX`, `baselineStartY`, `baselineDirectionX`, `baselineDirectionY` and `ascent`, and common entity fields `entityId`, `isConstruction`, `parameters` and `controlBoxIds`. Sketch coordinates use metres. The IR text height is cap height.

Need: Create text with flat capital letters and ascenders. Change its font, height and rotation separately. Compare the baseline fields and `ascent` with the glyph outlines and the selected font.

Conflict: Font ascent and cap height can differ.

Note: The decoder reads ascent in metres as cap height, the baseline vector in the text advance direction, and the font name as the IR font identifier. It charges `sketch.text-assumed`.

## ONSHAPE-4065 — Sweep scale interpolation law

Question: How does a `sweep` feature with `hasScale: true` interpolate the cross-section scale from the start of the path to `scaleFactor`?

Known: `sweep` stores Boolean `hasScale` and numeric `scaleFactor` with no stored interpolation-law enum (`onshape.md` §4).

Need: Build a sweep along a straight line with `hasScale: true` and `scaleFactor` equal to `2`, and compare intermediate cross-section radii in the final STEP body at one-quarter, one-half, and three-quarters along the path.

Note: Typed design sweeps with `hasScale: true` assume a linear ramp from `1.0` to `scaleFactor` and charge `sweep.scale-interpolation-assumed`.

## ONSHAPE-4065A — Variable fillet omitted end radius and cross-section defaults

Question: When a variable fillet `vertexSettings` entry names only one endpoint of a selected edge, does the unnamed endpoint take the feature `radius`, and does an omitted `crossSection` on a constant fillet always select `CIRCULAR`?

Known: `fillet` stores `radius`, optional `crossSection`, and (when `isVariable: true`) `vertexSettings` items pairing a `vertex` query with `vertexRadius` (`onshape.md` §4).

Need: Save a variable fillet where one edge has only one vertex item and a distinct feature `radius`, and a constant fillet with `crossSection` omitted; compare final blend radii and cross-section shapes against explicit controls.

Note: The decoder assumes `radius` for an unnamed edge end (`history.fillet-end-radius-assumed`) and `CIRCULAR` for an omitted `crossSection` (`history.fillet-cross-section-assumed`).

## ONSHAPE-4065B — Helix frame on a cylindrical face

Question: Which stored fields establish the advance direction and zero-angle reference of a `helix` defined on a cylindrical face without `axisType`?

Known: A `helix` record with no `axisType` and an `entities` query selecting a cylindrical face stores `helixType: "TURNS"`, `revolutions`, an unused `helicalPitch`, `oppositeDirection`, `startAngle`, and `handedness` (`onshape.md` §4). The face stores its cylinder `origin`, `axis`, and `radius`, with no reference direction.

Need: Build helices on vertical and tilted cylindrical faces with `startAngle` equal to `0` and non-zero, and with `oppositeDirection` toggled. Compare the helix start point and tangent in the exported STEP body against the stored face `axis` and world axes.

Note: The decoder advances along the stored face axis across the axial extent of its boundary edges, takes zero angle from the cross product of the least-magnitude world axis with the face axis, and charges `history.helix-face-frame-assumed`.

## ONSHAPE-4065C — Directed sketch region inference and tied-loop selection

Question: Which stored query fields resolve ambiguous circle-angle `ORDER` crossings, partial boundary edge lists, whole-loop edge picks, and tied line nets without relying on geometric inference?

Known: `onshape.md` §4 documents canonical circle-angle `ORDER` crossing selection (`sketch.region-crossing-order-assumed`), three geometric closures for partial boundaries or whole-loop picks (`sketch.region-boundary-inferred`), and the Euler-count whole-sketch rule for tied line nets under `qSketchRegion(sketch, true)` (`sketch.region-tied-loops-assumed`). None of these forms stores an explicit face-to-deterministic-ID mapping in the query text.

Need: Save sketches exercising each form with non-symmetric adjacent regions and changed sketch-entity order. Compare deterministic IDs and selected regions in rollback body details against the query payloads.

## ONSHAPE-4065D — Unsupported solid, surface, and shell control conventions

Question: Which sign, material-side, containment, and frame conventions govern `draft`, `rib`, `enclose`, non-default `shell`, `fill`, `boundarySurface`, and `ruledSurface` features?

Known: `onshape.md` §4 records the parameter lists retained natively for `draft` (`draft.form-unsupported`: angle sign and pull-side convention), `rib` (`rib.form-unsupported`: merge scope and wall-side convention), `enclose` (`enclose.cells-unresolved`: cell containment selection), `shell` (`shell.not-supported`: `isHollow` and `oppositeDirection: true`), `fill` (`surface.fill-boundary-unresolved`: traversal and support-side conditions), `boundarySurface` (`surface.boundary-network-unsupported`: u/v profile network), and `ruledSurface` (`surface.ruled-frame-unsupported`: station frames, corner treatment, and vertex overrides).

Need: Save minimal single-feature parts toggling each sign, side, cell, or continuity control separately, with before/after rollback states and final STEP exports.

## ONSHAPE-4065E — Rollback reference-direction convention

Question: Do rollback `PLANE` and `CYLINDER` surfaces and `CIRCLE` edges carry a reference direction outside `normal`/`axis`, or is the frame defined purely by an undocumented canonical basis?

Known: Rollback body-detail responses store `origin` and `normal` for `PLANE`, and `origin`, `axis`, and `radius` for `CYLINDER` and `CIRCLE`, with no stored in-plane or zero-angle reference vector (`onshape.md` §4, `Part Studio rollback evaluations`).

Need: Save a part with planar faces, cylinders, and circular edges rotated to align with each world axis, and compare rollback surface/curve records and exported STEP axis placements.

Note: Rollback evaluations synthesize the reference direction as the axis crossed with world `+X` (or `+Y` when `|axis.x| >= 0.9`) and charge `history.evaluation-reference-direction-assumed`.

## ONSHAPE-4408 — Hem fold placement for the outer alignment

Question: Where does the fold of a `sheetMetalHem` with `hemAlignment` `OUTER` lie relative to the selected edge?

Known: `sheetMetalHem` selects `edges` and stores `hemAlignment` with the value `OUTER` or `IN_PLACE`. No parameter of the feature states a fold offset from the selected edge.

Need: Save one hem on the same edge with `hemAlignment` `OUTER` and `IN_PLACE` for each `hemType`. Compare the fold faces and the part extent in the final shape with the selected edge in the rollback state before the hem.

Conflict: A placement at the selected edge can disagree with the final shape that Onshape stores.

Note: The decoder reads the fold as starting at the selected edge and charges `sheet-metal.hem-placement-assumed`.

## ONSHAPE-044 — Legacy symmetric extrusion cap evidence

Known: The decoder reads the `depth` of an `endBound` SYMMETRIC extrude as the
total distance between the caps. For `operationType` NEW, exactly two stored
planes parallel to the sketch plane confirm or refuse this reading.

Need: Save a part with a SYMMETRIC cut and a SYMMETRIC join, with the rollback
state after each feature, and compare the cap distance with `depth`.

Note: Without a confirming state the decoder charges
`history.symmetric-depth-assumed` once for the feature.

## ONSHAPE-4440 — Flange alignment face and height datum

Question: Which face of a `sheetMetalFlange` does `flangeAlignment` `OUTER` or `INNER` keep on the selected edge, and from which point does `distance` run?

Known: `sheetMetalFlange` stores `flangeAlignment` as `INNER`, `OUTER`, `MIDDLE`, or `BEND`, and `distance`, `bendAngle`, and a bend radius (`onshape.md`, `Sheet-metal controls`). No stored field names the face or the height datum.

Need: Save one sheet with a right-angle flange, change only `flangeAlignment` between saves, and compare the positions of the inner and outer flange faces with the selected edge. Repeat with an acute and an obtuse `bendAngle` and compare `distance` with the flange end face.

Conflict: The opposite face reading moves the flange by one sheet thickness.

Note: The decoder reads `OUTER` as the outer face on the edge, `INNER` as the inner face on the edge, and `distance` at a right angle from the intersection of the outer faces. Each reading charges `sheet-metal.flange-placement-assumed`. Another angle states no height datum.

## ONSHAPE-047 — Side of an extrusion draft and of an end offset

Question: Does `draftPullDirection: true` make the section of an `extrude` grow or shrink away from the sketch plane, and to which side of the end face does `offsetDistance` move the end?

Known: `extrude` stores `hasDraft`, `draftAngle` and `draftPullDirection`, the same three fields for the second direction, and `hasOffset`, `offsetDistance` and `offsetOppositeDirection` for an end at a face or a body. No field states a side.

Need: Save an extrusion of a circle with a draft of 5 degrees and each value of `draftPullDirection`, and compare the radius of the end cap with the circle. Save an extrusion up to a face with an offset and each value of `offsetOppositeDirection`, and compare the end cap with the face.

Conflict: The opposite reading changes the end section, or moves the end by twice the offset.

Note: The decoder reads `draftPullDirection: true` as a section that narrows away from the sketch plane, and `offsetOppositeDirection: false` as an end before the face. It charges `history.draft-side-assumed` once for a feature with a draft and `history.limit-offset-side-assumed` for a feature with an end offset.

## ONSHAPE-4441 — Sense of the second revolve angle

Question: In which direction does `angleBack` of a `revolve` run from the profile, and how does `startOppositeDirection` change it?

Known: A two-sided revolve stores `hasStartBound`, `startBound`, `angleBack`, and `startOppositeDirection`. The public `opRevolve` documentation gives `angleBack` as the angle where the revolve starts, between 0 and one turn. No stored field of the feature repeats this.

Need: Save one two-sided revolve with an `angle` of 90 degrees and an `angleBack` of 30 degrees, change only `startOppositeDirection` between saves, and measure the turn of the body on each side of the profile.

Conflict: If `angleBack` runs against the turn, the start lies on the other side of the profile.

Note: The decoder reads the angle in the direction of the turn and charges `history.parameter-not-projected`.
