# Siemens NX `.prt` Open Items

This document lists the parts of the Siemens NX `.prt` format that we do not know. The specification `siemens_nx.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — the save that settles the question: the model to build, the control to change, and the records to compare.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 1. Parasolid streams

### PS-02. Terminal procedural-intersection branches

**Question.** How does a terminal type-38 procedural intersection select a finite branch when it has no usable support-parameter lane or paired FIN-carried `SP_CURVE` witnesses?

**Known.** `parasolid.md` §6.3 "A type-38 record states a freeform edge curve or a blend rail as a construction relation with branch witnesses." `parasolid.md` §6.3 "The chart/start-term/end-term witness slots" and `parasolid.md` §6.3 "A FIN-carried SP_CURVE is a serialized terminal-branch witness" define procedural-intersection framing, support relations, endpoint witnesses, and accepted exact branches.

**Need.** We must know the selection rule to construct the terminal curve as exact geometry.

### PS-03. Coincident terminal parameters

**Question.** Which branch does a terminal procedural intersection use when distinct endpoints map to one procedural-curve parameter?

**Known.** `parasolid.md` §6.3 "The chart/start-term/end-term witness slots" and `parasolid.md` §6.3 "A FIN-carried SP_CURVE is a serialized terminal-branch witness" define endpoint witnesses and ordered procedural-curve branches. They do not define this folded terminal case.

**Need.** We must know the branch to preserve both endpoints and the curve orientation. The count-1 and count-2 `T?` forms also need ownership and branch-admission rules; a complete finite Hvec lane alone does not establish either relation.

**Conflict.** A terminal singularity and its nearby branch selector have distinct serialized native parameters. Accumulated chart chords can fall on either side of the selector parameter and do not establish the singularity parameter. Complete physical LIMIT field roles are defined in `parasolid.md` §6.3 "**LIMIT (`0x29`, inserted field `term_use`)** records contain a leading count,".

### PS-04. Degenerate procedural-support correction

**Question.** How does correction select terminal folds and multiple corrected branches for a degenerate support-0 array or a sentinel-truncated marker-4 plane-support array?

**Known.** `parasolid.md` §6.3 "When independent support inversion still leaves a procedural support lane incomplete" and `parasolid.md` §6.3 "Each CHART_s point first maps independently through one support carrier's inverse parameterization." define predictor inversion and correction for complete supported procedural curves. The paragraph beginning "When completing a support lane" defines complete serialized-lane precedence and structural refusal of a constant pcurve for spatially distinct chart points.

**Need.** We must know the correction rule to construct these curves without an arbitrary branch choice.

**Conflict.** A loose cache tolerance can accept repeated UV samples at
distinct chart points. That numerical acceptance does not supply a branch
selector or certify the collapsed curve.

**Note.** Retain raw values and established support associations. An unresolved
inverse or indistinguishable corrected branches remain unassigned.

### PS-05. NURBS-offset spine support identity

**Question.** Which saved carrier owns a NURBS-offset spine when its graph-only offset support has no established saved-carrier identity?

**Known.** `parasolid.md` §6.5 "A BLEND_SURF used by a FACE transfers as a procedural surface carrier." `parasolid.md` §6.5 "`values[0:2]` are the signed support offsets `range[2]` in meters." and `parasolid.md` §6.5 "For an offset-intersection spine, each complete spine-side pcurve maps the spine parameter directly" define procedural support graphs, blend spines, and saved-carrier relations.

**Need.** We must know the identity relation to evaluate and transfer the spine as exact geometry.

### PS-06. Other deltas node families

**Question.** What complete record grammar and semantics does each deltas node family that the specification does not define use?

**Known.** `parasolid.md` §4.2 defines sequential schema ownership and exact retained suffixes. The section grammar encloses ordinary nodes, map prefixes, and primary PMARKs. Unsupported productions retain the suffix from their enclosing section's start.

**Need.** We must know each grammar to delimit and transfer the remaining deltas records as typed data.

### PS-10. Compact NURBS descriptor roles and alias ownership

**Question.** Which compact-header fields establish a control array's rational layout, and which declaration owns repeated descriptor identities?

**Known.** Complete status-reference descriptors declare vertex dimension and rational state. Non-rational UV and XYZ use dimensions two and three; rational UVW and XYZW use three and four. Positive weights and the declared count product constrain each control grouping.

**Need.** Establish the compact-field grammar and a shared declaration owner before treating compact and explicit descriptors as equivalent.

**Conflict.** Unknown compact metadata does not equal an explicit rational state. Equal XMT values alone do not resolve repeated declaration ownership.

**Note.** Retain raw descriptors and control arrays; withhold a typed selection when their declared roles cannot be reconciled.

### PS-13. Deltas type 90 `GROUP`

**Question.** What change-state role does the final reference status of a status-framed type-90 GROUP carry, and what semantic role does the integer in a type-91 MEMBER_OF_GROUP carry?

**Known.** `parasolid.md` §4.2 defines the GROUP's five pointer roles, member-family enum 1 through 10, and separate primary and supported Deltas field framing. A primary GROUP ends after `first_member` without a status byte. Its source boundary follows the effective schema cursor.

**Need.** Establish the reference-status semantics for section-owned GROUP instances. Establish the change-state meaning of Deltas MEMBER_OF_GROUP reference statuses independently of its four-byte integer field and the primary grammar. Establish whether that integer is a label, state, or another control; its storage width does not assign its role.

**Conflict.** Primary GROUP and MEMBER_OF_GROUP records have schema-owned boundaries and distinct member and entity chains. Those primary relations do not establish a Deltas update's identity key or revision lifetime. A Deltas GROUP image is the GROUP node of the replayed state that holds it (`parasolid.md` §4.2 "**Main-line replay.**").

**Note.** Valid pointer domains alone do not establish a Deltas record start
or update lifetime. Preserve unsupported layouts and unassigned status roles
until their enclosing sequence is established.

### PS-18. Deltas tagged-reference lanes

**Question.** Which record owns each deltas tagged-reference lane, and what does each field mean?

**Known.** Local tagged-pair shapes have been observed, but §4.2 admits no complement-based lane ownership. These bytes remain in the exact suffix until their enclosing transition is established.

**Need.** We must know ownership and field roles to attach each lane to the correct typed record.

### PS-19. Deltas reference/type maps

**Question.** What field structure and meaning do the four terminal bytes of a deltas reference/type map have?

**Known.** `parasolid.md` §4.2 defines map-section ownership, canonical nonnull XMT/kind pairs, the null XMT, the four terminal bytes, and transactional section closure. `parasolid.md` §4.2 "**Delta assignment.**" binds each map section to the delta of one mark. Terminal bytes `00 03 69 e7` and `00 00 b8 60` frame as one big-endian u32, as two big-endian u16 fields, and as four opaque bytes.

**Need.** Save a part, add one feature that creates, deletes, and modifies a known set of faces, and save again. Repeat with a second feature. For each map, compare the terminal bytes with its entry count, with the node counts of its delta, and with the XMT and PMARK fields of its mark.

### PS-25. Inline type-12 `BODY` instance state

**Question.** What are the dynamic roles and constraints of the BODY fields `attributes_features`, `lattice`, `mesh`, `polyline`, `boundary_lattice`, `boundary_mesh`, `boundary_polyline`, `child`, `lowest_node_id`, and `mesh_offset_data`?

**Known.** `parasolid.md` §4.2 "The BODY effective field order with both lattice fields is:" defines the complete effective-field order and the 27-, 29-, 33-, 34-, 35-, and 36-field lists. The following paragraphs define pointer cardinalities, complete instance length, geometry and topology chain heads, resolution scalars, body and nominal-geometry enums, and indexed-transmit roles. `parasolid.md` §2 defines field extent and the first-instance count and index. Field names, pointer classes, XMT identities, and status bytes define the storage of the remaining fields. In a plain stream of `corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt`, a 35-field BODY stores a non-null `child` that names another BODY. That BODY heads a `next`/`previous` chain of three BODY nodes, and the `owner` of each names the first BODY. The `[lowest_node_id, highest_node_id]` ranges of the three nodes cover `[1, highest_node_id]` of the first BODY without a gap or an overlap. Each of the three is the `owner` of one REGION whose `body` is the first BODY, and its `shell` is the shell of that REGION. The REGION chain of the first BODY visits these regions in the order of the list. The `node_id` of each FACE of such a REGION lies in the range of the BODY that owns the REGION. The decoder reads a 33-, 34-, 35-, or 36-field BODY only when a SHELL that it reads names the BODY, or when the BODY is a member of the `child` list of such a BODY. It reads that list only when all of these are true: the listing BODY, each member, and the REGION of each member are nodes that it reads; no member is the listing BODY or a BODY that a SHELL names; the list runs from `child` through `next` to null with no repeat; each member names the listing BODY as `owner` and the member before it, or null, as `previous`; and the `region` of each member names a REGION whose `owner` is the member, whose `body` is the listing BODY, and whose non-null `shell` is the member's `shell`. It reads each member as the part of the listing BODY in that REGION, and projects no child body; `nx/topology.body-child-parts-assumed` states this reading for each listing BODY that a SHELL it reads names. It projects no field that this item lists. For a BODY that it emits, it states a non-null `lattice`, `mesh`, `polyline`, `boundary_lattice`, `boundary_mesh`, `boundary_polyline`, or `mesh_offset_data`, a non-null `child` whose list it does not read, and a nonzero `lowest_node_id`, with `nx/topology.body-fields-unprojected`.

**Need.** We must know how the remaining links and the lower node-id field constrain the body and its referenced nodes to assign their semantic roles.

### PS-29. PMARK node counts

**Question.** What do the PMARK fields `n_new_nodes`, `n_del_nodes`, and `n_copy_mod_nodes` count?

**Known.** `parasolid.md` §4.2 "**Delta assignment.**" gives each mark's delta its PMARK-section images, map entries, and map-section images. In a backward main-line delta, `n_new_nodes` can be smaller or greater than the number of map entries, and `n_del_nodes` can be smaller or greater than the number of restored images. `n_copy_mod_nodes` can be smaller or greater than the number of older images. The older images of a backward delta can include an image of the kind-101 node. In a forward delta (§4.2 "**Forward deltas.**"), `n_new_nodes`, `n_del_nodes`, and `n_copy_mod_nodes` are equal to or greater than the numbers of PMARK-section images, map entries, and map-section images. The mark of a forward delta is off the main line; its `preceding` names a main-line mark or the mark of another forward delta.

**Need.** Save a part with a feature history. Roll back to an earlier feature, add a feature there, and save again with the rollback active; the Deltas stream may then hold a forward delta. Make the added feature create, delete, and modify a known set of faces, edges, and vertices. For each delta, compare the three counts with its entries and images.

### PS-33. MESH FILE chart layout

**Question.** Which layout, if any, applies to `CHART_s` and `LIMIT` Hvec rows in a `MESH FILE` payload?

**Known.** The counted `TRANSMIT FILE` description distinguishes 24-byte transmitted point rows from 88-byte expanded Hvec rows. A `MESH FILE` description does not select either form.

**Need.** Serialized MESH FILE chart or terminal nodes with independently established physical boundaries and field declarations are required to determine their Hvec representation.

**Conflict.** None.

### PS-37. Basis ranges within counted NURBS storage

**Question.** Which values in a counted multiplicity or knot node belong to a descriptor's active basis when the storage count exceeds its distinct-knot count?

**Known.** `parasolid.md` §6.7 defines four-byte variable-node counts and the 16-bit degree and multiplicity fields. §6.2 gives the degree, pole-count, and expanded-knot cardinality constraints. A complete counted storage lane can extend beyond the number of values selected by a descriptor. Periodic storage can include imaginary knots outside its active interval.

**Need.** Establish the active range and the role of excess stored values before applying basis cardinality or individual multiplicity bounds to an entire storage node. Distinguish active basis values from padding and other retained values through the owning descriptor and schema.

### PS-38. UGII payload version byte

**Question.** Which values does the UGII payload version byte at `0x08` take,
and which NX release does each name?

**Known.** `siemens_nx.md` §2 gives container version tag `0x06`.
`siemens_nx.md` §2.4 places the UGII version byte at `0x08` and gives no
release for its values. `parasolid.md` §1 states the base-schema envelope of
the embedded streams.

**Need.** Save one part in each of several NX releases. Compare the byte at
`0x08` of each `UG_PART/UG_PART` payload with the release that saved it and
with the schema token of its Parasolid streams.

### PS-40. Clear and text-wrapped sections in one payload

**Question.** Can one `UG_PART/UG_PART` payload hold both clear sections and text-wrapped sections, and where does a clear section end when a text-wrapped section follows it?

**Known.** `siemens_nx.md` §2.4 "The sections after the UGII prefix are clear sections or text-wrapped sections." defines both forms. A clear section ends at the next complete transmit header or at the stream boundary. The decoder reads the text-wrapped sections of a payload only when the payload holds no clear section, and reads zlib members only when the payload holds neither clear nor text-wrapped sections.

**Need.** We must know the section boundary to extract every stream of a payload that holds both forms without one section's bytes containing another.

### PS-41. Status-prefixed type-81 references outside a terminated sequence

**Question.** Does a partition or plain stream without a terminated node sequence carry type-81 references as binary-status-prefixed XMT values followed by a binary terminal?

**Known.** `siemens_nx.md` §9.4 "In a terminated node sequence, type-81 references" gives the consecutive form in a terminated node sequence.

**Need.** We must know the form to frame type-81 records in a stream that the shared node reader does not frame to its terminator.

**Conflict.** `parasolid.md` §1 gives a primary stream consecutive pointers only. The decoder's type-81 scan still reads the prefixed form in a partition or plain stream when the lane reads in that form alone, or when a record starts only at the end of that form (`parasolid.md` §7 "A reference lane has a plain or a prefixed form"). A lane that the scan reads in the wrong form gives wrong references, and the decoder reports no loss for it.

### PS-42. Control values outside a terminated sequence

**Question.** In a stream that the shared node reader does not frame to its terminator, where does the type-45 node that a type-126 or type-136 `bspline_vertices` field names begin? What is the width and encoding of `bspline_vertices` in the compact type-136 and short type-126 layouts?

**Known.** `parasolid.md` §6.2 "Types 45, 125, 126, 135, and 136 may place" gives the `bspline_vertices` reference. A terminated node sequence resolves that reference to a framed node. In an unterminated stream a type-45 node can start at a fixed offset after a type-125 or type-135 node; its XMT then equals the descriptor's `bspline_vertices` reference. The status-framed type-136 and type-126 layouts and the long type-126 layout encode `bspline_vertices` as an XMT. In the compact type-136 layout the field starts at `+21`, and the multiplicity reference starts at `+23`. In the short type-126 layout the field starts at `+34`, and the U multiplicity reference starts at `+36`. The bytes from `+21` to `+23` and from `+34` to `+36` hold one field of unknown width and encoding.

**Need.** Save a part whose stream holds a compact type-136 or short type-126 B-spline surface. Move one control point and save again. Compare the two streams to locate the type-45 node that holds the moved value, and compare its XMT with the bytes at `+21` or `+34`.

### PS-4065. Legacy NX 9 zlib-compressed sections inside `UG_PART/UG_PART`

**Question.** Which header bytes or flags distinguish zlib-compressed Parasolid sections inside a legacy CFB `UG_PART/UG_PART` payload from clear and text-wrapped sections, and can one payload mix them?

**Known.** `siemens_nx.md` §2.4 documents clear and text-wrapped sections inside legacy CFB `UG_PART/UG_PART` payloads. The decoder reads zlib-compressed members (`append_all_zlib_streams`) when a legacy payload holds neither clear nor text-wrapped sections.

**Need.** Save a part with multiple Parasolid partitions in NX 9 and compare the `UG_PART/UG_PART` payload prefix and section boundaries with clear and text-wrapped legacy payloads.

### PS-4065A. Uncertified intersection pcurve lanes on blend supports

**Question.** Which serialized witness selects the surface-parameter lane when an interior `CHART_s` sample on a `BLEND_SURF` support has no `(t, s)` pair within the effective fit tolerance?

**Known.** Completion emits `nx/intersection.pcurve-completion-unresolved` (or `xt/geometry.pcurve-completion-unresolved`) when an interior chart sample on a blend support fails to reach tolerance, `nx/intersection.cache-tolerance-raised` when a completed lane misses a curve end by more than the stated fit tolerance, and `nx/intersection.cache-tolerance-unverified` when a completed lane reaches its work bound before checking its ends.

**Need.** Save a model with an edge where an intersection chart crosses a rolling-ball blend face, transmitted as a partition with its Deltas. Compare the `ext11` support-UV lanes and `chordal_error` with the blend canal evaluation at the interior sample.

## 2. Object model and body composition

### OM-01. Per-class OM field serialization

**Question.** What value-record grammar and semantic role does each declared NX OM member use?

**Known.** `siemens_nx.md` §3.3 "Class and member declarations before the boundary array use" defines registry token widths and values. `siemens_nx.md` §3.3 "Registry owner tokens are one-based class ordinals." defines the same-section class join. `siemens_nx.md` §3.3 "A storage code does not identify one member." defines declaration identity independently of storage codes and repeated names. `siemens_nx.md` §7.1 "The bytes at `oid_end` begin" defines the reference, class, and member regions. `siemens_nx.md` §3.3 "A numeric expression table contains a `hostglobalvariables` root entity." defines selected typed value records.

**Need.** We must identify the remaining value-record boundaries, field types,
and semantic roles for feature history, constraints, attributes, and material
bindings. File-declared class and member lists do not supply those value
schemas.

**Conflict.** Registry storage codes, owner ordinals, and declaration names
identify registry metadata. They do not define a field's value-record grammar
or assign its semantic role.

### OM-02. `SKETCH` constraints, dimensions, and rational splines

**Question.** How are the remaining sketch constraints (vertex-level relations and alternate dimension framings), driving-dimension expression links, construction/reference flags, rational B-splines with non-unit weights, and the `feature_history` scalar-pair fallback records serialized and linked to solved sketch entities?

**Known.** `siemens_nx.md` §7.1 defines the cross-section `feature_history` -> `model` join (`UGS::SKETCH_new_sketch` -> `UGS::CS2_permanent_cs`) that projects sketch name, orthonormal plane frame (`SketchOrigin::Stored`), and solved planar `Point`, `Line`, `Circle`, `Arc` (including included curves), `Ellipse`, and open or periodic unit-weight `Nurbs` entities, and distinguishes genuinely empty sketches from unprojected sketches. `siemens_nx.md` §7.1 also defines the `feature_history` scalar-pair fallback lanes retained when no `model` sketch entities are decoded, the 3D world-coordinate vertex header `(03|04) 01 c0 (40|43|45) (00|04) 00, schema:short, 01, x:om_scalar, y:om_scalar, z:om_scalar` projected onto the sketch plane, and the decoded `UGS::CS2_constraint` (`Coincident`, `Concentric`, `Horizontal`, `Vertical`, `Parallel`, `Perpendicular`, `Collinear`, `Tangent`, `Equal`, `EqualDistance` for `(0x15, 0x10)` and `(0x16, 0x08)`, `Symmetric` for `(0x0c, 0x1d)` and zero-pitch entity-list-free `(0x27, 0x2a)` mirror records with member flags in `{0x00, 0x01}`, `Offset` for entity-list-free `(0x23, 0x26)` records with equal non-zero distance scalars, `Pattern` for 1D non-zero-pitch `(0x27, 0x2a)` records plus internal paired `(0x28, 0x01)` auxiliary pitch records, `Fixed` on geometry entities and resolved vertices, plus internal empty `(0x13, 0x01)` records, endpoint, arc-center, and three-vertex single-curve bindings, direct bidirectional `Point` -> `CS2_vertex` bindings via `cc 01 17 21` / `e0 2c 01 17 21`, internal `(0x13, 0x01)` records on single-owner `CS2_vertex` objects linked to a reference entity via `e0 2c 01 17 21`, `Frame::Origin` resolution for reference-entity vertices projected to `(0, 0)` within linear tolerance, and fixed reference axes, including `04 00 80 d8` framings) and `UGS::CS2_dim_constraint` (`Distance` aligned/horizontal/vertical, `Radial` radius/diameter, and `Angle`) records under `00 00 80 d8 01` (accepting signed inline `Distance` scalars verified by magnitude against solved geometry) and under alternate prefixes (`00 00 03 01`, `00 00 65 01`, `04 00 65`) whose active scalar is read from the linked dimension object's unique `01 01 00 00 01 01 01 00 00 00` field. A separate `0x60`-prefixed 9-byte scalar encoding has been observed inside a `UGS::MATRIX` record referenced by solved sketch arcs; its decoding rule is not yet established.

**Need.** We must identify the remaining `UGS::CS2_constraint` codes (such as non-reference `(0x13, 0x02)` records, unbound `(0x13, 0x01)` point records, `(0x1c, 0x01)`, `(0x24, 0x27)`, `(0x2d, 0x2e)`, 2D non-zero-pitch `(0x27, 0x2a)` pattern records, `(0x23, 0x26)` offset records with unequal `s1`/`s2` scalars, and `(0x27, 0x2a)` mirror records with member flags outside `{0x00, 0x01}`), alternate `UGS::CS2_dim_constraint` object-value markers and datum-reference `(0x01, 0x17)` dimensions, driving-dimension expression links, construction/reference flags, non-unit-weight rational spline sketch entities, and the `0x60`-prefixed 9-byte scalar encoding in `UGS::MATRIX`, as well as the coordinate space and owner roles of the `feature_history` scalar-pair lanes.

### OM-03. `DATUM_PLANE` parametric inputs and matrix-free planes

**Question.** How do the constraints of a `DATUM_PLANE` other than one distance construct the plane, what does an `EXTRACT_DATUM_PLANE` copy, and how is an in-plane axis stored on `DatumPlane` records that omit `e0 40 01 00 61`?

**Known.** `siemens_nx.md` §7.1 "**Inputs of a datum plane.**" defines the parameter object of a `DATUM_PLANE` and a plane at a distance from a plane or a face. §7.1 also defines the `feature_history` -> `model` join that states the resolved `PlaneValue` (`origin`, `normal`, and stored `UGS::MATRIX` `x_axis`), and the `DATUM_PLANE` scalar-pair and 40-byte descriptor lanes. Other constraints are objects of other children of `UGS::CONSTR_PARMS` in the same list, and a plane can have more than one. The number of `UGS::DATUM_PARMS` goes with the constraints. It is 19 for one distance. The short of `UGS::DATUM_PARMS` can be 2. In an `EXTRACT_DATUM_PLANE`, the link of `UGS::DATUM_extract_parms` is null and its id names the result.

**Need.** Make a datum plane at an angle about an edge, one in the middle between two faces, and one tangent to a cylinder. Save each, change one option (the angle, the alternate solution, the direction of the normal), save again, and compare the two `UGS::DPLANE_CONSTR_PARMS`. For the copy, extract a datum plane from a second feature and compare which object of the record names the source.

**Conflict.** The control and branch bytes are section-local class selectors; descriptor blocks carry an identity, schema index, and label without establishing parametric input roles.

### OM-04. `DATUM_CSYS` parametric inputs

**Question.** How do the rules of a coordinate system construct it that are neither a plane with a direction and a point nor a point with two directions, in which direction does an edge run, and what does the parameter of a point on an edge measure?

**Known.** `siemens_nx.md` §7.1 "**Inputs of a coordinate system.**" defines the path from a `DATUM_CSYS` to the object whose class is the rule, and two rules. §7.1 also defines the eight-reference `DATUM_CSYS` lane whose slots state the resolved `FrameValue`. Another rule is an object of another child of `UGS::XFORM_parms`. The truth of `UGS::DIRR_line_parms` is 0 or 1 for an edge, and the vector can run with or against the direction from the start to the end of the edge in the stored body for each of the two. The parameter of a point on an edge is a `UGS::SCALAR` with a value such as 0, 1, or 0.5. Newer releases hold a version object in `UGS::SO_parms`, whose class `UGS::System::NativeVersioningService` has a field list that is not known, so the definition does not read there.

**Need.** Make a block and a coordinate system with its X axis along an edge and its origin at the end of this edge. Save it. Then reverse the X axis, save, and take the other end, and save. Compare the `UGS::DIRR_line_parms`, the `UGS::SCALAR`, and the FIN senses of the edge. For the other rules, make a coordinate system that is offset from another one, change one distance and then one angle, and compare the objects that the `UGS::XFORM` names.

**Conflict.** Scalar fields, scalar pairs, fixed pairs, and descriptor lanes have separate frames and no serialized input-role relation.

### OM-06. Field lists and storage semantics of a class

**Question.** How is the first half of the eight-byte class signature constructed, what own fields does a class have whose field list is not known, and what semantic domains do class and field storage values represent?

**Known.** `siemens_nx.md` §3.3 "A complete `UGS::` class declaration has one storage token, one base token," and §3.3 "The class reference token is a one-based ordinal into the maximal contiguous" define the complete token grammar, section-local reference join, and independently framed plain-name fields. §3.4 "**Field lists.**" defines the second half of the signature, and the field lists of some classes. §3.4 "**Version objects.**" gives the length of an object of the class `UGS::Modl::NXParasolidVersioningService`, whose own hash is `2fa066e6`, with the base `UGS::System::NativeVersioningService`, whose own hash is `85c89784`. The list of neither class is known.

**Need.** For a class without a field list, save a part before and after one change to an object of the class, compare the fields of its record, and find the lists that agree with the record and the hash. For the storage values, a controlled class-registration trace or primary schema definition must supply the relations that assign them to type, cardinality, visibility, access, or object-record binding.

**Conflict.** A class name can have different signatures, so the name alone does not determine the bytes. Two classes with equal own fields have equal hashes of them. Equal storage values and names do not identify one declaration. The reference ordinal and field owner ordinal provide structural joins only.

### OM-08. Blend-created faces

**Question.** How does a blend construction identify the faces created by that
blend?

**Known.** A nested operation body-write frame retains the persistent body
identity, partition-local GROUP node, endpoint tag, and write-state body-image
object. Endpoint tags `10`, `12`, and `15` select the body-image field.
The `BLEND` and `FACE_BLEND` labels with body-write frames identify edge-blend
and face-blend operations. Current body-owned blend carriers do not establish
which carriers belong to an individual historical operation. The operation
family is known; its input selections, radius, radius-law form, and created-face
relation remain unresolved. GROUP member XMTs are checked against the exact same-family node in
the delta-merged partition graph before the guarded unique-node fallback; this
resolves current topology identities without assigning creation provenance.
Explicit Boolean operations independently require the body-image object to
equal the target and exclude every tool. A closed GROUP chain resolves current
members by topology family and kernel node identity and transfers current FACE,
EDGE, and VERTEX identities to the feature result state. A labeled or unlabeled
write whose GROUP records resolve to exactly one partition binds its persistent
body identity to that partition. When the partition has one body, every labeled
write with that identity writes that body. Independently, a unique plain-stream
alias equal to the persistent body identity binds that write to the unique body
in the selected stream without requiring body-image block resolution.
Parasolid topology attribute ownership is independently resolved from a valid
attribute-list head and the first leading reference of each type-81 record; the
third leading reference is not required for that ownership relation.

The structural integer-key relation in `siemens_nx.md` §9.4 "The named
`UG2/CMOD_FEAT_ATTRIBUTE` instances with one trailing reference carry" links a
unique GROUP-owned FEAT scalar to the first integer of same-partition,
FACE-owned FACR pairs. It retains every matching instance and the second
integer without assigning creation direction.

**Need.** A controlled before/after construction must distinguish newly
introduced faces from faces that retain or later acquire the same key. We must
also determine the second FACR integer's identity domain and stability across
operation and topology edits.

**Conflict.** GROUP membership and FEAT/FACR equality do not establish creation
direction. Several FACR instances can belong to one FACE, and second integers
repeat across instance scopes. Missing current values or unmatched faces do not
prove absence from an earlier construction state.

### OM-10. Suppression expression and arrangement state

**Question.** Which field names the expression that suppresses a feature, and does an arrangement change the state of a feature?

**Known.** `siemens_nx.md` §7.1 defines the state byte of an operation and its values. `03` states that an expression suppresses the feature, and not which one.

**Need.** We must know the reference from the operation to the expression, and whether the state byte holds for each arrangement or for the active one only.

### OM-11. `DELETE` construction-payload fields

**Question.** Which fields in the concatenated `DELETE` construction payload encode its operands and construction parameters?

**Known.** `siemens_nx.md` §2 "A `DELETE` payload begins with one nullable reference field" defines the counted nullable field, canonical reference encodings, column-fragment resolution, and concatenation in field order. The explicit fragment count is the count byte minus one; five- and six-fragment forms use `06` and `07`. No explicit fragment identifies the separate primary-body target.

**Need.** Identify complete inner payload frames, their field widths, and their operand relations before projecting delete-construction parameters.

**Conflict.** Physical column boundaries split inner frames. Consecutive block ordinals and physical adjacency do not establish field boundaries. A repeated inner header does not identify operands or delimit every following field.

**Note.** A `DELETE` construction payload can repeat `2d fb 7c df d9 d7 bd bb 00 00 00 50 28 00 00 2a` at payload-relative offsets `0`, `177`, and `354`. Directory-bounded offset-table candidates without the admitted product frame require a separate store-grammar proof; monotonic offsets alone do not establish an OM store.

### OM-12. Arrangement-specific component state

**Question.** Which bounded native carriers join an assembly, arrangement, and component occurrence to the suppression-control flag, suppression state, optional controlling expression, and arrangement-specific positioning constraints?

**Known.** `siemens_nx.md` §2 "`/Root/part/arrangements` has an `Arrangements` root." defines arrangement identity, default flag, and child order. The unique part-owned `NX_Arrangement` string attribute forms an active-name identity relation. Arrangement state has component occurrences as subjects; expressions remain in the part's current global parameter graph. Positioning constraints can have arrangement-specific state in assemblies. `siemens_nx.md` §7.1 "**Occurrences.** The segment of type 6 holds" gives the state of each component at the last save.

**Need.** We must know the carrier framing, identity references, suppression-control flag, suppression-state discriminator, expression reference, and positioning-constraint relation to construct arrangement-specific component state.

**Conflict.** Arrangement XML has no component-state or expression-reference fields. The current B-rep and feature history have no arrangement key. Active-name agreement supplies identity without component membership or suppression.

### OM-15. `CPROJ` construction-reference roles

**Question.** Which `CPROJ` construction references select the source curve, target surface, direction, and combination controls?

**Known.** `siemens_nx.md` §7.1 "A `CPROJ` construction-reference lane begins with" defines the complete counted reference lane, block resolution, and logical payload. `siemens_nx.md` §7.1 "The first payload byte of a `CPROJ` or `CPROJ_CMB` operation" defines the same-section parameter-class and hidden-normal pair-element class indices.

**Need.** We must know the roles to construct a neutral projected curve.

**Conflict.** The counted lane references use one canonical encoding and resolve only
to offset-store blocks. The repeated header index and fixed suffix delimit the lane,
but do not identify a source curve, target surface, direction, or combination
control. Reconstructed strings remain payload-owned and have no independent
role relation. A parameter-class name does not identify a physical projection direction or bind a reference to an operand. The eight-byte scalar in the hidden-normal header has no established tolerance role, unit, or field-specific scale.

### OM-16. `CPROJ_CMB` construction-reference roles

**Question.** Which bounded `CPROJ_CMB` fields identify its two curve sections, two projection-direction option objects, curve-fit controls, and curve options?

**Known.** `siemens_nx.md` §7.1 "A `CPROJ_CMB` payload contains at most one construction-reference graph framed as" defines both complete storage graphs, serialized reference occurrences, block resolution, and logical payload. The operation has two curve-section subjects and two projection-direction option objects; it does not establish a target-face relation.

**Need.** We must know the roles to construct the combined projected curves.

**Conflict.** The branch lanes prove repeated-anchor equality and preserve
branch order, while the tail preserves two additional references. Repeated references select the same storage fragment. All reference
occurrences still resolve only to offset-store blocks; no field
marker assigns curve, surface, direction, or combination semantics.

### OM-17. `FSET` selection roles

**Question.** What does the `FSET` selector mean, what selection role does each ordered object-reference group have, and which target namespace and role do the counted compact indices use?

**Known.** `siemens_nx.md` §7.1 "An `FSET` operation payload contains at most one two-group reference graph framed as" defines the selector, two separate reference groups, resolution rule, and logical payloads. `siemens_nx.md` §7.1 "A prefix-anchored `FSET` index lane is" defines the separate counted compact lane and explicit empty spelling.

**Need.** We must know the roles to construct the selected face or feature set.

**Conflict.** The printable selector is retained as an opaque value, and the
two groups are distinguished only by their serialized first/second position.
Every reference uses the same object-index form and resolves only to an
offset-store block. No selector vocabulary, target schema, or relation to a
face or feature set assigns either group a selection role. Compact values that equal operation ordinals do not identify member features. An empty byte lane does not establish an empty neutral selected set.

### OM-18. Pattern seed-selection and reference-pattern roles

**Question.** Which serialized relations bind seed features or bodies, reference-pattern layouts, and `Geometry Instance` storage fields to patterned operations?

**Known.** `siemens_nx.md` §7.1 defines cross-section OM joins that project linear and circular `Pattern Feature` and `Pattern Geometry` layouts (directions or axis, integer instance counts, and pitch expressions) into `PatternLayout::Linear` and `PatternLayout::Circular`, and the seeds and members of a `Pattern Feature`, while leaving the `seeds` of a `Pattern Geometry` as `Unread`. `siemens_nx.md` §7.1 also defines the ten-slot construction-reference graph, the separate counted reference lane, and the `Geometry Instance` offset-store reference.

**Need.** Identify the seed-selection and reference-pattern links before projecting seed picks and non-linear/non-circular pattern layouts.

**Conflict.** Graph slots address storage fragments. Physical block boundaries split inner fields, and a `Geometry Instance` target can begin or end inside a recurring inner frame. Graph slot order, repeated anchors, and terminal slots do not assign seed or transform roles. A counted reference can share an operation-input target without identifying that input as a seed or defining its relation to a transform row.

### OM-19. Pattern-row scalar roles

**Question.** Which owning-pattern relations assign each counted instance-row scalar its physical role, units, and reference frame?

**Known.** `siemens_nx.md` §7.1 "`Pattern Feature` and `Pattern Geometry` payloads contain at most one transform lane." and `siemens_nx.md` §7.1 "`Pattern Feature` also admits the wide-row form" define the pattern atom encodings, the `1/4` value scale, exact values, row order, and boundaries. `siemens_nx.md` §7.1 "The pattern row schema index addresses the owning OM section class declaration" defines the instance-class identity. The place and the key at the end of a row are resolved. A row of an instance that is off both axes of a grid holds a scalar for each direction. The row forms of §7.1 hold one, so the transform lane of such a pattern stays unread; the places and the keys of its rows are read.

**Need.** Identify the owning pattern definition, scalar field roles, unit rules, reference frame, the row form with two scalars, and meaning of the fifth wide-row cell before constructing neutral pattern coordinates or controls.

**Conflict.** The instance class and terminal modes select object identity and byte layout; they do not assign pitch, span, angle, axis, or coordinate roles. Equality with an expression or a final-geometry coordinate does not bind a row to that expression or geometric instance. A rotation-matrix identity in four wide-row cells does not assign the fifth cell. The place of an instance is a count of steps and states no length or angle.

### OM-20. Keys of `Pattern Geometry` rows

**Question.** Which instance does the key of a `Pattern Geometry` row name, and what joins the counted reference lane to the keys?

**Known.** `siemens_nx.md` §7.1 "`Pattern Feature` and `Pattern Geometry` payloads contain at most one transform lane." defines the place and the key at the end of a row. In a `Pattern Feature`, the key is the number less one of an instance, and `siemens_nx.md` §7.1 "**Pattern members.**" defines the operations of this instance. The same-section row class is `UGS::ModlUtils::PatternInstance`. The separate counted reference lane retains its own ordered object indices.

**Need.** Identify the relation from a `Pattern Geometry` row to its instance before assigning seed, transform, or output operands of that operation.

**Conflict.** Keys recur in distinct operation-owned lanes, and the keys of a lane can have gaps. Numeric equality with a data-block, OM object, operation, or fast-load identity does not establish a typed reference. No serialized relation joins the counted reference lane to the keys or binds either lane to construction-graph roles.

### OM-21. `Multi Instance Output` roles

**Question.** Which serialized relations bind source-topology tags, target-label indices, and master-to-instance map handles to concrete output geometry?

**Known.** `siemens_nx.md` §7.1 "`Multi Instance Output` payloads contain at most one counted output lane" defines exact rows and token retention. The following class-index and instance-map rules identify a topology-tracking table, source-topology tags, target-label indices, complete repeated-instance ordinal groups, and ordered instance-map handles. The table's reserved count slot is separate from the master instance.

**Need.** Resolve the source-tag and target-label namespaces, the map-owned handle namespace, and a serialized handle-to-instance ordinal relation before mapping each pattern instance to bodies or geometry.

**Conflict.** A source-topology tag is not a demonstrated Parasolid FACE identity. Target-label indices do not identify final FACE order. A map handle has no serialized ordinal byte and is not resolved by numeric equality with an OM block, fast-load object, feature operation, body identity, body-image index, GROUP node, or partition-local XMT identity. Creator and face-relation attributes establish feature-local topology populations without joining individual table rows to faces.

### OM-22. Pattern/profile named-target roles

**Question.** Which relation assigns a shared pattern/profile construction target its seed or member role and pairs the individual named members that address it?

**Known.** `siemens_nx.md` §7.1 "A canonical named-target envelope begins with" defines exact names bound to canonical object references in reconstructed pattern and witnessed extrusion profile payloads. Its block resolution and ownership rules establish a construction-level association through an exact shared resolved target. Equal names in separate fields do not establish reference identity.

**Need.** Identify the shared target's construction role and an individual member relation, with a controlled change that distinguishes renaming, suppression, instance order, and target ownership.

**Conflict.** Different names on each side can address the same target. A profile name can lack the complete target envelope while an equal pattern name carries it. Shared target identity and preceding feature order do not identify a seed, pair names, or make physical construction-block adjacency an object relation.

### OM-23. `POINT` header mode

**Question.** Which authored property distinguishes the `02` and `03` alternatives of the `POINT` construction header?

**Known.** `siemens_nx.md` §7.1 "The `POINT` operation payload begins with one construction header." and "The header reference selects a six-scalar lane ending in its addressed offset-store block." define the complete grammar, canonical reference, opaque mode, and exact lane ownership. The reference selects the lane's end block, while the lane crosses a physical block boundary.

**Need.** Vary construction method and Smart Object update settings independently, with repeated operations in both orders, to distinguish authored settings from occurrence or allocation order.

**Conflict.** The mode byte carries no property identity. A shared column can end one lane and begin another; a reference from another construction to its predecessor establishes storage overlap without typing the mode or creating an operation input.

### OM-24. `POINT` parametric inputs and scalar triples

**Question.** What parametric construction inputs and coordinate spaces do the two ordered scalar triples in the selected six-scalar `POINT` lane represent?

**Known.** `siemens_nx.md` §7.1 defines the `feature_history` -> `model` join from the `POINT` header reference to `UGS::POINT` that states the resolved `FinitePoint3`, while keeping construction inputs `Unread`. `siemens_nx.md` §7.1 also defines the six-scalar `POINT` lane in offset-store blocks.

**Need.** Vary the authored point method (explicit, on curve, center, intersection) and help points independently to assign parametric input roles to the six-scalar lane.

### OM-25. `DRAFT` construction roles

**Question.** Which counted leading indices, ordered references, terminal indices, and tail fields select the drafted faces, neutral plane, pull direction, and draft angle?

**Known.** `siemens_nx.md` §7.1 "The `DRAFT` operation payload begins" and `siemens_nx.md` §7.1 "The same payload contains exactly one four-reference construction graph." define the leading index lane, four-reference graph, terminal lanes, scalar encodings, store resolution, and exact boundaries.

The eighteen-byte `25 25 41` discriminator frames complete shifted-IEEE
binary64 atoms. Its `30` and `b0` markers carry the sign and exponent;
physical block boundaries do not delimit an atom. This encoding establishes
numeric values without assigning coordinate space, units, or draft roles.

**Need.** We must know the roles to construct a neutral draft operation.

**Conflict.** The leading lane, four-reference graph, identity frames,
scalar lanes, and terminal indices are separately framed and store-resolved,
but no field-role relation assigns faces, plane, pull direction, angle, or
termination semantics. Shared store identity and serialized order establish
construction ownership only.

### OM-26. `SKIN` and `THRU_CURVE` construction roles

**Question.** Which complete `SKIN` and `THRU_CURVE` branch allocations select ordered section strings, and which control bytes encode alignment, continuity, construction, patch, and result settings?

**Known.** `siemens_nx.md` §7.1 "The `THRU_CURVE` operation label identifies a loft-family construction.", §7.1 "The `SKIN` operation label is shared by swept (`UGS::FF_SWEPT_PARMS`), ruled-surface (`UGS::FF_RULED_PARMS`), and bounded-plane (`UGS::FF_BOUNDED_PLANE_PARMS`) constructions.", §7.1 "A `THRU_CURVE` payload begins with the exact construction-reference envelope", §7.1 "The envelope is followed by one counted branch group.", and §7.1 "`SKIN` and `Studio Surface` payloads share one exact common construction-reference envelope." define the operation families, exact envelopes, counted branches, and ordered storage references. Complete `THRU_CURVE` and `SKIN` allocations form consecutive block runs when all envelope, member, and terminal references are taken in serialized order. Their physical boundaries can split structured rows and scalar atoms, including the member/terminal boundary. Branch declared counts include their terminal references; the `THRU_CURVE` group count includes an implicit owner slot. The NXOpen ThroughCurvesBuilder has an ordered SectionsList and separate alignment, continuity, construction, patch, and body-preference controls. Its API has no guide collector. The API does not assign native branch or control-byte roles.

**Need.** We must know the roles to construct the neutral loft surface or body.

**Conflict.** The `SKIN` envelope preserves fourteen references in order, the
`THRU_CURVE` envelope preserves nine references in order, and both operations'
branch groups preserve modes, state lanes, members, and terminal references.
The positional allocation and branch ordinal provide storage order but no
relation assigning section strings, continuity, or terminal controls. The
envelope-reference slots are not all one consecutive reference-only run.
Scalar pairs and strings are payload-owned and do not add those roles. The
operation-owned data blocks may still contain selections of existing curve
objects, so allocation ownership does not establish neutral curve identity.

### OM-27. `Studio Surface` construction roles

**Question.** Which ordered `Studio Surface` references and branch groups select control geometry, continuity, and terminal controls?

**Known.** `siemens_nx.md` §7.1 "`SKIN` and `Studio Surface` payloads share one exact common construction-reference envelope." and `siemens_nx.md` §7.1 "The `Studio Surface` operation label identifies a freeform-surface construction." define the common envelope, counted branches, eight post-branch storage references, complete consecutive allocation, and feature family. Physical block boundaries can split structured rows, tokens, and scalars. Their storage order does not identify input curves.

**Need.** We must know the roles to construct the neutral freeform surface.

**Conflict.** `Studio Surface` shares the fourteen-reference envelope and
counted branch grammar with `SKIN`; the operation label selects the family but
does not label individual references or branch members. No serialized field
assigns control geometry, continuity, or terminal semantics.

### OM-38. `SWP104` logical construction roles

**Question.** Which logical fields assign authored construction roles and policy controls to the four scalars, counted column sequence, and independent state lane?

**Known.** `siemens_nx.md` §7.1 "A bounded `SWP104` payload begins with one construction branch" defines one-based parameter and profile class indices. §7.1 "Member and successor references are non-null canonical payload object indices." defines the consecutive physical column sequence. Its block boundaries do not delimit logical fields. The witness count is independent of the member count. The parameter classes distinguish revolved, swept, and cable constructions; the shared operation label does not select a sweep by itself. Cross-section OM joins in §7.1 project revolved `SWP104` operations (axis, start and end angle expressions, Boolean mode, and owning sketch profile) and `UGS::SWEEP_cable_parms` tube operations (outer and optional inner diameter expressions and Boolean mode) while leaving unprojected paths, profiles, and policies unread; swept `UGS::SWEEP_swept_parms` branches remain unresolved.

**Need.** Decode the logical rows across column boundaries and join their native endpoints to the profile, path, result mode, orientation, transition, transformation, tangent propagation, simplification, twist, and scale fields required for a neutral feature.

**Conflict.** Parameter-class identity, physical adjacency, and equal scalar values do not identify the authored operands or distinguish dormant construction policies.

### OM-39. `SHELL` construction roles

**Question.** Which serialized bodies, opening faces, thickness, side, offset mode, corner join, and intersection policies define a `SHELL` operation?

**Known.** `siemens_nx.md` §7.1 "The `SHELL` operation label identifies a thin-wall shell construction." defines the feature family and retains the neutral shell definition with unresolved construction fields. The leading owning-section class selector names `UGS::HOLLOW_PARMS`; the body-write endpoint selector names `UGS::CM_BREF_DATA` through the same one-based registry. The operation record, body-history relations, and topology graph remain independently available.

**Need.** We must identify the complete construction-role relation to populate the shell input bodies, removed faces, wall thickness, outward side, offset mode, corner join, and intersection policies.

**Conflict.** The operation label identifies the shell family but does not assign roles to its object-index fields, body-write output, or result topology. Output body ownership does not identify the pre-operation bodies or opening faces, and the current scalar and reference lanes do not provide a unique thickness, side, mode, join, or intersection-policy witness. The first shifted-binary64 field is not a wall-thickness witness. Six following variable-width atoms and two binary controls lack assigned semantic roles. The four-byte atom reading must be established for this field family; the assembly-matrix and sketch-field readings do not supply that assignment.

### OM-40. `ENLARGE` construction roles

**Question.** Which serialized input faces, extension law, extent, and copy or associativity controls define an `ENLARGE` operation?

**Known.** `siemens_nx.md` §7.1 "The `ENLARGE` operation label identifies a surface-enlarge construction." defines the feature family and retains the unresolved surface-extension definition. The bounded native construction prefix retains a one-based `UGS::MODIFYSRF_isotrim_parms` class index, six ordered unresolved storage indices, a separate middle index, and four zero or shifted-binary64 scalar atoms. Its following body-write relation identifies the result.

**Need.** We must identify the complete construction-role relation to populate the selected faces, extension law, extent, and copy or associativity controls.

**Conflict.** The operation label and body-write output identify the surface-enlarge family and result body, but the native construction indices and scalar lane do not assign the pre-operation face set or the extension and copy controls. Result topology does not identify those authored roles.

### OM-41. `EXTRACT_FACE` construction roles

**Question.** Which serialized faces and associativity, copy, and sew controls define an `EXTRACT_FACE` operation?

**Known.** `siemens_nx.md` §7.1 "The `EXTRACT_FACE` operation label identifies a face-extraction construction." defines the family and retains its dedicated unresolved neutral definition. Its bounded native prefix retains the one-based `UGS::ModlFeature::ExtractFaceParms` class selector, four tagged words, two ordered counted relation lanes, terminal index, navigator text, and complete span. A resolved body-write relation retains a sheet result body.

**Need.** We must identify the complete source-face and result-control relation to construct an extract-face operation.

**Conflict.** The operation label and resolved sheet result identify the family, but the ordered construction revision lanes and body-write relation do not assign source faces or associativity, copy, or sew controls. Lane endpoints join owner-local operation-state ordinals where the complete state table is present; neither lane is a literal result-face or result-edge list. Result sheet ownership does not identify the authored source selection.

### OM-42. `SYMBOLIC_THREAD` axial extent and unresolved face relations

**Question.** Which serialized relation assigns the axial thread extent, and how are faces identified when the checked placement witness has no unique cylindrical candidate?

**Known.** `siemens_nx.md` §7.1 "The `SYMBOLIC_THREAD` operation label identifies" defines the family, the checked duplicate coordinate witness, nominal diameter designation, and unique physical-cylinder selection. Complete profile, designation, and mode text frames and exact construction reference tokens remain native. The operation has no body output relation.

**Need.** We must identify the operation-to-dimension relation that assigns axial extent, the roles of the construction reference tokens and older inline scalar, and any authored face relation needed when geometry or unique ownership is unavailable.

**Conflict.** A selected face's axial span can differ from the thread extent. The coordinate witness and nominal diameter do not identify an extent dimension. Ambiguous tuple boundaries, absent or incomplete geometry, placed bodies, and multiple physical candidates preserve unresolved selection rather than choosing an arbitrary face.

### OM-43. `DATUM_AXIS` parametric construction inputs

**Question.** Which serialized relations assign the authored source references and orientation controls to each `DATUM_AXIS` or `EXTRACT_DATUM_AXIS` operation?

**Known.** `siemens_nx.md` §7.1 defines the `feature_history` -> `model` join that states the resolved `AxisValue` (`origin` and `direction`) from `DatumAxis` (`cc 04 00 20 01 07`), while keeping parametric construction inputs `Unread`.

**Need.** Identify the authored source references and orientation controls (inferred, two points, curve/face axis, intersection) that construct the datum axis.

### OM-44. `BRIDGE_CURVE` construction roles

**Question.** Which serialized relation assigns ordered source curves, end-condition modes, and continuity controls to each `BRIDGE_CURVE` operation?

**Known.** `siemens_nx.md` §7.1 "The `BRIDGE_CURVE` operation label identifies" defines the family, owning construction-class chain, and storage/reference limits. The history features retain unresolved neutral construction without admitted body outputs or body-write bridges.

**Need.** Identify operation-to-curve ownership, ordered endpoint/source identities, end-condition and continuity modes, direction reversal, tangent magnitude, shape controls, and any independently assigned fit or tolerance quantities.

**Conflict.** The seven varying construction references select physical column fragments whose boundaries can split rows. Terminal references can reuse one column across distinct operations. Both equal `0.04` atoms also occur in generic operation headers, so they do not independently identify two endpoint quantities. Long record bounds can include global lifecycle rows. Shared boundary curves have two perpendicular incident-curve candidates at each endpoint; sheet-local topology attributes differ between copies. Neither list order, geometric coincidence, nor these attributes assign authored source ownership or end modes.

### OM-45. `FILL_HOLE` construction roles

**Question.** Which serialized relation assigns a source-hole boundary, fill geometry, continuity, and healing controls to each `FILL_HOLE` operation?

**Known.** `siemens_nx.md` §7.1 "The `FILL_HOLE` operation label identifies" defines the family, owning constructor class, exact body-write relation, counted storage references, and variable-width scalar continuation. A body result is retained when independently resolved; it can be shared with a `SEW` operation without identifying a fill patch or source loop.

**Need.** Reconstruct the complete logical relation across selected column chunks, join its source and result to independently identified pre/post topology, and assign boundary membership, fill geometry, continuity, and healing controls. Establish any physical role and transform for the scalar triple independently.

**Conflict.** The header and payload selectors address column fragments; boundaries can split a scalar, row, or hexadecimal identifier. Member selectors are duplicated, and later selector groups permute contiguous storage ranges. The post-write tuple also occurs in other operation families, can be copied across many raw locations, and has no direct equality with decoded geometry anchors. The shared body lineage and unjoined GROUP values do not identify an authored hole boundary or patch.

### OM-46. `MOVE_FACE` construction roles

**Question.** Which logical face-recognition and motion relations establish the authored face selection and motion law of a `MOVE_FACE` operation?

**Known.** `siemens_nx.md` §7.1 "The `MOVE_FACE` operation label identifies" defines the three owning component classes, exact core framing, ordered body/GROUP/image result list, and following-lane boundary. Component references select column fragments when their offset store resolves; an unjoined reference is not null. Result GROUP members belong to result topology.

**Need.** Reconstruct the logical component rows across physical chunks, establish the motion representation and its values, and join authored source faces to independently identified pre/post topology. Assign move, heal, paste, and step options through serialized relations.

**Conflict.** Selected chunk boundaries split identifiers, framed rows, and duplicated tokens. Serialized body/image order establishes result lineage, not an authored source selection. Local control 5/6 changes framing without an independent motion-mode assignment. Nearby expressions and matching list lengths do not bind a motion magnitude. A following `CM_object` lane is outside the complete core and is not motion data.

### OM-47. `CYLINDER` construction roles

**Question.** Which logical relations bind a cylinder's dimension expressions and authored placement to its operation?

**Known.** `siemens_nx.md` §7.1 "The `CYLINDER` operation label identifies" defines the complete native core, six signed or quarter-scaled scalar slots, nine payload references, result association, and create/unite/subtract mode. The mode is retained as `cylinder.boolean_mode`. Full-cylinder output carriers establish a result radius and can establish an untrimmed cap span. A result direction does not establish an authored axis.

**Need.** Reconstruct the logical rows selected by the payload references and establish unique operation-to-dimension and operation-to-placement relations.

**Conflict.** Payload references can select physical column fragments. Header indices, fixed-table words, and inline expression declaration values belong to distinct namespaces and do not supply a generic dimension join. A direction-like scalar triple can disagree with the output cylinder axis. Later trimming can remove the cap pair needed to recover an original height from the result.

### OM-48. `MOVE_OBJECT` construction roles

**Question.** Which logical motion relations establish selected objects, authored translation and rotation, move/copy mode, and copy count?

**Known.** `siemens_nx.md` §7.1 "The `MOVE_OBJECT` operation label identifies" defines the complete core, scoped `MotionOptions` reference, result body write, and null-terminal boundary. The reference can select a physical fragment whose boundary splits a scalar or row. Result lineage can establish a same-body dependency between operations. Analytic carrier matching can establish a net rigid transform.

**Need.** Reconstruct logical motion rows across storage fragments, bind the selected objects and authored parameters to each operation, and distinguish move from copy through serialized fields.

**Conflict.** A net half-turn can be decomposed into rotation about an offset axis or rotation about a global axis plus translation. Multiple operations can share one matched source/result transform. A degree expression equal to the net angle has no operation binding by that equality. A null terminal excludes the following `MethodicObject` lane. An API default or invariant control byte does not establish serialized copy mode or count.

### OM-49. `COPY_FACE` construction roles

**Question.** Which serialized relations bind the selected source faces, authored motion, target body, paste mode, and reverse direction?

**Known.** `siemens_nx.md` §7.1 "The `COPY_FACE` operation label identifies" defines the complete core, ordered label map, signed recipe atoms, scoped construction references, and result body write. Header and payload references select storage fragments. Result geometry and topology tags can establish a face-set correspondence and a net rigid transform.

**Need.** Bind authored selection and motion to the operation, distinguish paste and reverse controls, and identify a target body when the operation uses one.

**Conflict.** A result-face tag need not use the source-face namespace. Equal expression or recipe values do not bind an authored parameter. A shared result GROUP and column index can have equal numbers in different namespaces. The face-copy API does not establish serialized associativity or sew controls.

### OM-50. `LINKED_FACE` construction roles

**Question.** Which serialized fields select associativity and creation-timestamp versus final-source-body update?

**Known.** `siemens_nx.md` §7.1 "The `LINKED_FACE` operation label identifies" defines the named source-body, source-face and WAVE-context tables, source-handle relation, destination part, position-dependence, and exact retained payload. The link creates a sheet body in the destination part; a target body to modify is not required. Body writes can remain unresolved or bind to streams without decoded face topology.

**Need.** Assign associativity and timestamp-update controls through changed native values with independent policy evidence. Assign the unparsed payload tail and recover missing result topology.

**Conflict.** An invariant `Rules` string is not an associativity Boolean. A timestamp value is not a timestamp-policy Boolean. A numeric equality with a segment object index is insufficient when the persistent identity belongs to the alias namespace. A source-body hexadecimal handle does not follow the narrow decimal source-face sequence rule.

### OM-51. `THRU_CURVE_MESH` construction roles

**Question.** Which serialized relations assign the authored curve networks, primary/cross directions, four continuity controls, and requested result preference?

**Known.** `siemens_nx.md` §7.1 "The `THRU_CURVE_MESH` operation label identifies" defines the complete core, two ordered profile groups, physical-fragment references, and exact named `body_id` result relation. An exact decoded body establishes result kind and boundary geometry. A joined partition without decoded topology leaves its result kind unresolved.

**Need.** Reconstruct logical construction rows across fragment boundaries and bind source curves, order, directions, continuity objects and constraint faces. Distinguish a requested preference from the resulting body kind.

**Conflict.** Two storage indices are not two curve objects. Geometric boundary directions do not name native groups primary or cross. G0-compatible geometry and public G0 defaults do not assign a serialized control byte. A sheet result does not prove an explicit Sheet preference. A count-only match must not replace an unresolved partition result with an unclaimed plain stream.

### OM-52. `CONE` construction roles

**Question.** Which serialized relations bind the authored dimensions and base-point placement of a `CONE` operation?

**Known.** `siemens_nx.md` §7.1 "The `CONE` create core selects" defines the complete native create frame, six scalar slots, thirteen payload references, one auxiliary reference, result association and repeated ordinal. Source property `cone.boolean_mode` retains create mode. Result carriers and circular boundaries establish cone geometry independently of authored construction bindings.

**Need.** Bind compact references and storage fragments to unique dimension expressions and a base-point object. Distinguish the builder direction from the cone carrier's canonical axis.

**Conflict.** Numeric ordinal selections can cover both cone and unrelated expressions. A carrier half-angle is not a sweep angle, and a result point or axis does not establish its serialized construction relation. An association index equal to one expression index plus one does not define an expression selector.

### OM-53. Body-writing thread construction roles

**Question.** Which serialized fields define the selected faces, thread standard, pitch, handedness, axial extent, and physical or cosmetic result mode of `THREADS` and `DETAILED_THREAD` operations?

**Known.** `siemens_nx.md` §7.1 "The `THREADS` and `DETAILED_THREAD` complete cores select" defines the complete native frame, inline text fields, reference columns, body-write association and inherited state lanes. The construction roles are not assigned by these storage boundaries.

**Need.** We must identify the selected cylindrical faces, thread designation, pitch, handedness, axial extent, and physical or cosmetic result mode to construct a complete neutral thread operation and bind its result body.

**Conflict.** File-level thread-law bundles do not establish operation-to-law ownership. Numeric namespace equality does not establish selected faces. A continuation selected as `UGS::OM::OptTagValues` after a terminal object has no complete admitted grammar.

### OM-54. Body-writing `SPHERE` construction roles

**Question.** Which serialized relations bind a body-writing `SPHERE` operation to its construction type, center object and diameter expression?

**Known.** `siemens_nx.md` §7.1 "The `SPHERE` subtract core selects" defines the complete native frame, six scalar slots, five payload references, packed result-association token, secondary body relation and counted inherited-state branches. Source property `sphere.boolean_mode` retains subtract mode. The analytic result carrier supplies center and radius; face loops define trimming.

**Need.** Join the native references to unique center and diameter inputs and distinguish center-plus-diameter construction from construction through an arc. Assign inherited controls only through a discriminating native relation.

**Conflict.** Several expressions can equal the effective diameter. Six direction scalars do not supply a center, and a hemispherical face does not define an authored half-sweep. Numeric table ordinals and object identities are separate namespaces; no generic binding follows from their equality.

### OM-55. `DELETE FACE` construction roles

**Question.** Which serialized fields define the selected faces and healing policy of a body-writing `DELETE FACE` operation?

**Known.** `siemens_nx.md` §7.1 "The `DELETE FACE` complete core selects" defines the owning parameter and manager classes, scalar and packed lanes, body-write association and both counted inherited-state branches. The base class is `UGS::FEATURE_PARMS`; it is not `UGS::OM::Set`.

**Need.** We must identify the selected faces and healing policy to construct a complete neutral delete-face operation.

**Conflict.** The label and body-write relation identify the family, but the admitted object-index and payload lanes do not assign a unique face selection or healing-policy value. Encoding a default healing value would invent operation state.

### OM-57. `MIRROR_FACE` construction roles

**Question.** Which serialized fields define the source faces, mirror plane, and copy or replace mode of a body-writing `MIRROR_FACE` operation?

**Known.** `siemens_nx.md` §7.1 defines a body-writing `MIRROR_FACE` record as a body-affecting face-mirror construction. The label and body-write frame establish the family, and the result topology retains the body identity, but the bounded object-index slots do not assign source-face, mirror-plane, or result-mode roles.

**Need.** We must identify the source faces, mirror plane, and result mode to construct a complete neutral face-mirror operation and bind its result body.

**Conflict.** The operation label and body-write relation identify the family, but the admitted object-index and payload lanes do not assign unique source-face, mirror-plane, or copy-or-replace roles.

### OM-58. `SUBDIVISION_BODY` construction roles

**Question.** Which serialized fields define the source body and subdivision roles of a body-writing `SUBDIVISION_BODY` operation?

**Known.** `siemens_nx.md` §7.1 defines the operation label, body-write frame and owning parameter-class selector. The bounded header has four null object-index slots. The parameter class and its construction, mesh-constraint, settings and connection siblings declare no members. The admitted object, parameter and named-attribute relations assign no source body or subdivision controls. The body-identity segment use identifies a unique plain stream, but that stream has no decoded neutral body.

**Need.** A serialized source-body relation and subdivision controls, plus complete result-body storage that can be admitted as a neutral body.

**Conflict.** The operation label, owning class and result-stream identity do not assign source-body or subdivision roles. A result-stream binding does not establish a decoded neutral body.

### OM-59. `TOPOLOGY_OPTIMIZATION` construction roles

**Question.** Which serialized fields define the input bodies, optimization objective, and result mode of a body-writing `TOPOLOGY_OPTIMIZATION` operation?

**Known.** `siemens_nx.md` §7.1 defines a body-writing `TOPOLOGY_OPTIMIZATION` record as a body-affecting topology-optimization construction. The record carries two input blocks and a body-write frame, but the admitted block references and payload lanes do not assign their roles.

**Need.** We must identify the input bodies, optimization objective, and result mode to construct a complete neutral topology-optimization operation and bind its result body.

**Conflict.** The operation label, input blocks, and body-write relation identify the family, but the bounded block and payload lanes do not assign unique input, objective, or result-mode roles.

### OM-69. `LINE` construction roles

**Question.** Which serialized fields define the start and end references, their placement modes, and the limits of an associative `LINE` operation?

**Known.** `siemens_nx.md` §7.1 defines the `LINE` label as an associative line. The decoder states the operation as a constructed curve whose construction inputs are unread; the operation carries the construction-incomplete loss.

**Need.** We must identify the start and end references, their modes, and the limits to construct the neutral line and its resolved segment.

### OM-60. `RMFastLoad` physical words and active membership

**Question.** Which complete physical word arrays carry active topology membership when the membership-table admission does not select them?

**Known.** `siemens_nx.md` §7.1 locates the complete physical boundary and word arrays from the header span count and unique monotone boundary structure. §7.2 defines the separately admitted count-and-identity table and its shared FACE, EDGE, and VERTEX identity space. Physical framing alone does not assign active status to a table word.

**Need.** A discriminating membership relation for complete physical arrays without an admitted product-adjacent identity table, including the rule for empty or inactive sets.

**Conflict.** The physical span count locates storage; it does not identify a topology kind or establish active membership. A product boundary and a topology registry declaration constrain the admitted identity table but do not assign semantics to every complete physical array.

### OM-62. Plain declarations after the final complete member head

**Question.** Which independent boundary delimits a plain-name declaration lane after the final complete `m_` head?

**Known.** `siemens_nx.md` §3.3 "The complete member head ends immediately after the owner token." defines the self-delimiting head. A bounded lane between consecutive member heads can contain independently framed plain-name declarations whose owner tokens join same-section classes.

**Need.** Identify an independent bound and an exact lane grammar for plain-name declarations after the final head.

**Conflict.** A complete head proves its own end. It does not prove where a following plain-name declaration lane ends. A complete-looking next declaration alone does not establish that lane.

### OM-63. OM section header undescribed bytes

**Question.** What do OM section header bytes `+4..+8` and `+14..+16` carry?

**Known.** `siemens_nx.md` §3.4 "A size-framed OM section is one contiguous run" gives the frame. The bytes `+4..+8` are 0, and `+14..+16` are `01 01`.

**Need.** We must assign these bytes a field or confirm them as padding before the header grammar is complete.

### OM-64. Golden coverage for `MIRROR_FACE`, `SUBDIVISION_BODY`, and `TOPOLOGY_OPTIMIZATION`

**Question.** Which code-built golden fixtures exercise the `MIRROR_FACE`, `SUBDIVISION_BODY`, and `TOPOLOGY_OPTIMIZATION` constructions end to end?

**Known.** `siemens_nx.md` §7.1 admits each family as a body-writing construction with unresolved roles (OM-57, OM-58, OM-59). `attach/tests` carries unit tests for each family (`mirror_face.rs`, `subdivision_body.rs`, `topology_optimization.rs`). `test_support` and `golden_tests.rs` lack fixture constructors for these families.

**Need.** We must add golden fixtures to lock the admitted framing and to measure coverage-floor progress for these families.

### OM-66. Assumed body-record states, and parts without decisive body records

**Question.** Which serialized relation selects the current bodies of a part whose body records are absent or not decisive, and what do the `blank` and `disposition` fields of a body record state?

**Known.** `siemens_nx.md` §7.2 "The model OM section holds one body record for a body image." defines the record, the segment that it names, and the settled values. When the records are not decisive and membership selects no body, the decoder withholds the plain-stream bodies of a part that also has partition-stream bodies and charges `history.plain-images-withheld`. The terminal-lineage selector then selects among the remaining bodies; `history.sub-body-composition-unresolved` remains when it does not resolve them.

In `nist_ctc_03_asme1_nx1980_rc.prt`, one record names the partition solid with `disposition` `02`. Twelve records name the sheets of the plain streams with `disposition` `81 0f`, and the STEP export of the same revision contains only the solid. Every body image of this part has a record.

The decoder reads four other states by assumption, and charges `history.body-record-state-assumed` when a selection uses one:

- `blank` `04`: the part does not export the body.
- `body_kind` 4: the body has no faces, and the part does not export it.
- `disposition` as a direct token other than `02`: the same as `02`.
- A body image that no record names: a historical or tool body.

A `color` token of a body or face record holds a palette index plus one. The decoder
gives no color for index zero, the background entry. The one-byte color token of an
`RMFastLoad` row (§7.1) is read as the index itself, which differs from the token of
these records by one.

**Need.** Confirm the four assumed readings. Identify the member that `disposition` serializes and the meaning of its one-byte values, of `81 0f`, and of other values. Identify the meaning of `blank` values other than `00` and `04`, and of `body_kind` values other than 2, 3, and 4. Give a body and a face the background color, and a body a color with an index below 127, and compare the stored tokens of the model section and of the `RMFastLoad` rows.

**Conflict.** The terminal-lineage statuses can mark plain-stream bodies as terminal, also in parts whose NX-written STEP exports omit those bodies. §7.2 states that historical and tool bodies can own partition streams, so a partition stream does not by itself mark a body as current.

### OM-6547. Cutting plane and perspective of a view

**Question.** Which fields state the cutting plane of a view, and which field states a perspective projection?

**Known.** `siemens_nx.md` §7.1 "After its head, a view holds a number with the line font and width" gives the fields up to the scale. An optional layer mask and an embedded object of the kind of the view follow: `UGS::VIEW_canned`, `UGS::VIEW_modeling`, or, for subtype 17, `UGS::PMI::LightweightSectionView`. The embedded object starts with a `UGS::VIEW_parametric`, which holds six reals and a `UGS::VIEW_perspective_relative`. That object holds a distance, one byte, and two reals. The distance is zero, or that from the target to the eye of the camera object to which the view refers, and the byte is zero.

The decoder makes two assumptions. Each transferred view has a parallel camera, because its box has the same width at each depth, and the decoder charges `view.projection-assumed`. A view of subtype 7 has no cutting plane, and the decoder charges `view.section-absent-assumed`; such a view can be cut too. A view of subtype 17 is cut, and `view.section-not-transferred` records its plane.

**Need.** Save a part with one section view. Move the plane, turn it, and set the view to perspective, with one change for each save. Compare the view object and the objects to which it refers.

### OM-67. `TEXT` placement and size

**Question.** Which serialized relation states the size of a `TEXT` operation, and whether its text lies on a plane, along a curve, or on faces?

**Known.** `siemens_nx.md` §7.1 "The `TEXT` operation label identifies a text curve." defines the class ancestry, the text and the font family. The decoder states no size and no placement.

**Need.** Identify the placement kind, the plane frame, the curve and face selections, and the text height, length and width scale. The payload grows with the outlines of the characters, so a fixed offset from its end locates none of these fields.

### OM-4065. Native feature labels without construction grammar

**Question.** Which serialized payload frames and owning class selectors encode the operands of `OFFSET_CURVE`, `MIRROR_SET`, and `ABSOLUTE_DATUM_PLANE` operations?

**Known.** The decoder retains these operation labels under `nx/feature.native-kind-retained` without a typed neutral construction definition or operand binding.

**Need.** Save a part with one `OFFSET_CURVE`, one `MIRROR_SET`, and one `ABSOLUTE_DATUM_PLANE`, changing one operand or placement control per save. Compare the operation payloads and owning OM class declarations.

### OM-4065A. `IDENTICAL INSTANCE OUTPUT` instance roles

**Question.** Which serialized relations bind the compact selectors in `IDENTICAL INSTANCE OUTPUT` to the seed geometry, transform rows, and result bodies?

**Known.** `siemens_nx.md` §7.1 defines the counted selector lane of `IDENTICAL INSTANCE OUTPUT` (`row[count-1]`, ordinals `2..count`) and the relation of an `Instance Feature` to its pattern, its place and the features that it owns. When every member of a resolved `Pattern Feature` or `Mirror Feature` has a valid instance index, non-empty `Instance Feature` entries, and exactly one unique `IDENTICAL INSTANCE OUTPUT` per seed (with no other owned feature), the decoder absorbs those `Instance Feature` and `IDENTICAL INSTANCE OUTPUT` records into the owning pattern or mirror while keeping its instances implicit with its exact seeds and layout. Any other `IDENTICAL INSTANCE OUTPUT`, and an `Instance Feature` whose pattern states no members, stays an unresolved pattern definition under `nx/feature.family-construction-unresolved`.

**Need.** Save a linear pattern producing identical instances, then change the count and suppress one instance. Compare the `IDENTICAL INSTANCE OUTPUT` selector lane with the owning `Instance Feature` and the result bodies.

### OM-4065B. Merged entity names across multiple feature result `GROUP`s

**Question.** Which rule assigns the canonical persistent name of a current topology entity that belongs to the result `GROUP`s of two or more feature operations?

**Known.** `siemens_nx.md` §7.1 gives the part of each feature as maker, modifier, or collector where the main line of the partition orders the `GROUP`s. The decoder merges the generated names of the features and charges `nx/history.name-merged-from-groups` in these cases: one change creates the `GROUP`s of two features that are not a `HOLE PACKAGE` and its hole operation, the change that creates the entity creates none of its `GROUP`s, or a membership is newer than both its `GROUP` and its entity. The last case includes a face that a change creates on the surface of an older face of the same `GROUP`s.

A current entity of one result `GROUP` can be older than the `GROUP`, or newer on an older surface. The decoder names it as generated by the feature of the `GROUP`. The first can be a modification of an entity whose maker has no body-write record. The second can be a piece that a later feature splits from a member of the `GROUP`.

**Need.** Save a part where two features both write or modify the same face, then rename each feature independently. Compare the stored `GROUP` memberships and any persistent naming records against the name that the application reports for that face.

### OM-4065C. Stored Parasolid Deltas marks as design evaluations

**Question.** Which metadata joins each Parasolid Deltas `PMARK` node to its corresponding NX feature-history operation and determines whether a mark represents a committed feature step, a rollback point, or an internal edit?

**Known.** `parasolid.md` §4.2 defines `PMARK` replay and the `GROUP`-creation feature join. `siemens_nx.md` §7.2 gives the marks that add no state to the partition. The NX decoder leaves each other stored mark out of `design.evaluations` and charges `nx/history.stored-state-unread`.

**Need.** Save a part after adding one feature, then roll back one feature and save again. Compare the `PMARK` chain, `GROUP` creation maps, and feature-history journal records to confirm the one-to-one mark-to-feature mapping.

### OM-4065F. Operands of an extrude without a known meaning

**Question.** What do these parts of an `EXTRUDE` state: the two numbers and the byte of a `UGS::SNAP_TO` whose limit is a face, the two numbers of a `UGS::EXTRUDE`, the sides of the two offsets of a thin wall, the start and the sense of a taper, the values behind the direction, and, in the `UGS::ModlUtils::BooleanComponent`, the truth `same` and the `UGS::ModlUtils::CurvyToPSMOptionData`? What are the field lists of `UGS::MSWP_extrude_parms` and `UGS::ModlUtils::BooleanComponent`?

**Known.** `siemens_nx.md` §7.1 "**Operands of an extrude.**" defines the parts of the parameter object, the kinds of the limits, and the objects that give the direction. No field list is known that agrees with the hash of `UGS::MSWP_extrude_parms` or of its base `UGS::MSWP_based_parms`, so the order of the parts comes from their values and the hash does not confirm it. The signatures end `104847c2` and `8d7f4006` for the first class, and `8143cf23` for the second one. The form `8d7f4006` has one value behind the direction, and `104847c2` has three. Most extrudes of one part have the same third value of the three, 0, 1, or 2, and it is 0 only where the Boolean holds no `UGS::ModlUtils::CurvyToPSMOptionData`. The signature of `UGS::ModlUtils::BooleanComponent` ends `d7bf6531`, or `ce3a7e89`, `1663eb4e`, and `9821bc97` in the newer forms. Its truth `same` is 1 where it holds a `UGS::ModlUtils::CurvyToPSMOptionData`. The signature of that class ends `24573f9f`. A limit at a face has the numbers 0 and 5 and the byte 0 or 1. The pair 2 and 2 occurs where the limit names a datum plane. The number of a `UGS::TAPER_SIMPLE_FROM_EDGE` is `1fffff`. The decoder reads no other rule for the direction of an extrude, such as `UGS::DIRR_axis_of_conic_parms`, `UGS::DIRR_on_curve_parms`, or the `UGS::DIRR_line_parms` of a coordinate system.

**Need.** Save an extrude up to a face, and again after each change of the limit to another option for a face and of its offset. Save a thin wall with two different offsets, and with the two exchanged. Save an extrude between two distances with a taper from the start, from the profile, and with the sign of the angle reversed. Save an extrude along an edge, and again with the direction reversed.

### OM-4065D. Incomplete operand binding for core solid and dress-up features

**Question.** Which serialized OM fields bind the remaining unread operands of `EXTRUDE`, `HOLE PACKAGE`, `CHAMFER`, `BLEND`, `THICKEN_SHEET`, and `RIB` operations (such as the faces or edges that operations other than `BLEND` and `CHAMFER` select, hole thread standards and start/end chamfers, rib wall thickness, and profiles without an earlier owning sketch)?

**Known.** `siemens_nx.md` §7.1 defines cross-section OM joins that project `EXTRUDE` limits (including `UGS::SNAP_TO_selected` as `Limit::ToGeometry` with the face that it names and no offset), direction and what gives it, Boolean mode, target body, thin wall, taper, and owning sketch profile, `SWP104` revolve and tube operands, `BLEND` constant radius and picked edges, `CHAMFER` size expressions and picked edges, `SHELL` wall thickness, `DRAFT` angle, pull direction, and neutral plane, `Mirror Feature` datum plane or inline Householder reflection matrix, `CYLINDER`, `SPHERE`, and `BLOCK` primitive dimensions and placements, `THICKEN_SHEET` one-side wall thickness, `SIMPLE HOLE` / `HOLE PACKAGE` / `CBORE_HOLE` / `CSUNK_HOLE` diameters, depths, until-selected limits (with an unread target and no offset), counterbore/countersink heads, drill-point or flat bottoms, and placements, and linear/circular `Pattern Feature` and `Pattern Geometry` layouts, while charging `nx/feature.construction-incomplete` for selections and operands not read from the OM payload (such as face or seed picks, edge picks of operations other than `BLEND` and `CHAMFER`, until-selected target references of operations other than `EXTRUDE`, until-selected offset frames, hole thread standards, rib operands, and profile curves without an earlier owning sketch). The last field of a `UGS::SNAP_TO_selected` item, `<compact_u15>` in §7.1, and the field behind `ff` of a `UGS::SNAP_TO_thru_all` or `UGS::SNAP_TO_thru_next` item have the form of a link (§3.4), to a `UGS::FACE_REFERENCE` and to a `UGS::BREF`; the reader of the limits skips them as a token of one or two bytes. For an `EXTRUDE`, §7.1 "**Operands of an extrude.**" defines both, and its reader takes the face as the target and compares the body with the target of the Boolean. For the other operations, no reader takes a target.

**Need.** For each family, save a minimal single-feature part twice, changing one authored control (face selection, thread standard, or rib thickness) per save, and compare the operation payload frames and referenced objects.

### OM-6547A. Header of a section frame

**Question.** What do the other bits of the three flag bytes and the header words 2 and 7
of an OM section state? What does the coding 39 of `/Root/FastLoad/Structure` change
against 37? Why does a segment of type 15 end with `ff ff` and not with the end marker?

**Known.** `siemens_nx.md` §3.4 "A size-framed OM section is one contiguous run"
gives the frame. In the 14 sections of the two files of `corpus/`, the version of the frame
is 10, and words 2 and 7 are 0. The coding is 39 in the two `/Root/FastLoad/Structure` and 37
in the other 12. The first flag byte is `73` in the two `/Root/FastLoad/RMFastLoad`, and
`13`, or `12` in a section without member declarations, in the others. The second flag byte
is 1 in the two sections of segment type 1 only, and the third one is 0.

**Need.** Save a part and an assembly in two releases, and compare these fields.

### OM-6547B. Closing number of a save entry

**Question.** What does the last number of the entry of a save state?

**Known.** `siemens_nx.md` §3.4 "**Saves.** The first record states each save of the section"
gives the entry. In each section of `nist_ctc_03_asme1_nx1980_rc.prt` that states saves, the
number is 15 for the saves 1 to 20 and 18 for the saves 21 to 134. In
`NIST mtc crada assembly.prt` it is 18 for all saves. The reader keeps the number in the
journal rows and the audit rows.

**Need.** Save one part again in each of several releases, and compare the number of each
new entry with the release and with the message of its chain.

### OM-6585. Other words of the header record

**Question.** What do the other words of the record behind the HEADER directory state, and which name does each status have?

**Known.** `siemens_nx.md` §2 "The record has 270 words." gives the marks of a part family, the status, and the description. The marks `2` and `4` are on in each part, and `8`, `0x0010`, `0x0800`, and `0x8000` are on in some parts. The status takes the values 0, 1, and 2. The 134 bytes at `+168` have the size of a second length and text, and are zero. The record does not state the encoding of the description.

**Need.** Save a part with each status that the program offers, and compare the word. Save a part with a description in letters behind ASCII on machines with two code pages, and compare the bytes.

### OM-6585A. Values of a material

**Question.** Which unit has a value of a material, such as the density?

**Known.** `siemens_nx.md` §7.1 "**Materials.** A `UGS::PHYS_material`" gives the name, the library, and the bodies. The table holds named `UGS::Part::PropTableEntity::Property` objects. The property `MassDensityConstant` links to a `UGS::Part::Field::ScalarBridge`. This object links to a `UGS::Part::Field::ScalarValue` with a real and a link to a `UGS::Part::Unit::SystemType`, or it holds a row that leads to an expression. The reals of one property have different units in tables of different libraries.

**Need.** Save a part with a material that was made in the part. Change its density, and then the unit of the density, with one change for each save. Compare the value, its unit objects, and the expression.

### OM-6585B. Place of a picture in the part

**Question.** Which fields of a `UGS::Display::RasterImage` place its picture in the model?

**Known.** `siemens_nx.md` §2.3 "A `/Root/display/images/<name>` file entry, where" gives the picture. The display root links to a `UGS::Display::ImageDataTable`. A `UGS::Display::ImageData` holds the path of the source file as a text, and a `UGS::Display::RasterImage` holds a matrix, reals with the size, and colors.

**Need.** Save a part with one picture. Move it, turn it, and change its size, with one change for each save, and compare the record. Save a part with a JPEG and a TIFF picture, and compare the form of each entry with its source file.

### OM-6585C. Row of a part family

**Question.** Which field of a part that was made from a part family names its row in the family table?

**Known.** `siemens_nx.md` §7.1 "A `UGS::PART_family_instance` states that the part" gives the link to the family. The meaning of its two numbers and of its second row is not known.

**Need.** Save two members of one family with three rows, and change the order of the rows in the family. Compare the two numbers, the second row, and the `UGS::FAM_table` of the family part.

### OM-6585D. Other overrides of an instance

**Question.** What does a `UGS::Assy::Core::BasicInstanceOverride` state besides the suppression of its instance, and does an assembly state the suppression that the file of its subassembly makes?

**Known.** `siemens_nx.md` §7.1 "A `UGS::Assy::Core::BasicInstanceOverride` records that" gives its matrices and its path. A `UGS::CONFG_suppress_state` with a number, 1 for suppressed and 0 for not suppressed, states the suppression for an arrangement. An attribute that the assembly gives to the component makes no override. No known record has a deeper occurrence that is suppressed without an override.

**Need.** Save an assembly with a subassembly that suppresses one of its own components, and read that occurrence. Move a component of the subassembly from the assembly, and then suppress it in one of two arrangements, with one change for each save. Compare the two matrices, the numbers behind the path, and the last bytes of the occurrence.

## 3. Assembly and material data

### AM-01. Fast-load structure stream

**Question.** What is the field grammar and semantics of `/Root/FastLoad/Structure`?

**Known.** `siemens_nx.md` §2.3 "`/Root/FastLoad/Structure` begins with the twelve-byte envelope" and `siemens_nx.md` §7.1 "UG_PART begins with a 12-byte row table" define the big-endian bounded OM envelope and typed class and member declarations. The typed component roster defines three candidate anchors, ordered named prototypes and a one-based prototype index for each distinct occurrence. A second counted table stores UUID identities, and a parallel one-based index associates every occurrence with one UUID. The lane-state flags, the reference lane, and the other payload fields have no assigned role. No minimum for the reference count is known: whether a roster can have a `reference_count` of zero, with only the three references that follow the counted ones, is open. A roster can have a two-byte occurrence count `80..fe, low` in each of its three occurrence lanes, the occurrence marker `01`, and the prototype and UUID index `00` for each occurrence with that marker; the specification gives no grammar for this form.

**Need.** Save an assembly of two components. Save it again after each of these changes: add a component, add a subassembly, move a component, and suppress a component. Compare the `/Root/FastLoad/Structure` payloads to locate the hierarchy, placement, and state fields.

### AM-02. Fast-load JT stream

**Question.** What is the field grammar and semantics of `/Root/FastLoad/JT`?

**Known.** `siemens_nx.md` §2.1 "| `/Root/FastLoad/JT`" and `siemens_nx.md` §2.1 "| `/Root/UG_PART/DisplayJT`" classify the stream separately from `/Root/UG_PART/DisplayJT` and retain its bounded container entry.

**Need.** We must know the grammar to decode its fast-load display relations as typed data.

### AM-03. Last-saved toggle stream

**Question.** Which native objects do the saved toggle identities address, and
does an `On` or `Off` member control feature suppression, visibility, or another
state domain?

**Known.** `siemens_nx.md` §2.2 "`/Root/UG_PART/LastSavedToggleInfoStream` is one atomic payload:" defines the complete counted stream envelope and retains each 32-hex-digit identity and `On`/`Off` state exactly. A toggle identity that occurs once in the stream has an order-independent identity witness; duplicate identities have no such witness. The member count is independent of the feature-operation-label count. The toggle identities have no proven join to feature-operation records.

**Need.** We must identify the addressed object namespace before projecting any
member as a neutral suppression or visibility state.

### AM-04. `DisplayJT` outer-index values

**Question.** What does each nonzero outer-index row value in `/Root/UG_PART/DisplayJT` mean?

**Known.** `siemens_nx.md` §2.3 "`/Root/UG_PART/DisplayJT` begins with `version:u32 LE, count:u32 LE`" and `siemens_nx.md` §2.3 "Each indexed JT document extends from its header offset" define the outer index, referenced JT segments, scene graph, shape data, and tessellation relations.

**Need.** We must know the row roles to relate each indexed value to the correct display object or segment.

### AM-05. Assembly placement parent, unit, and child-order selectors

**Question.** Which serialized relation binds a placement to its parent component, which field selects the length unit of an assembly part, and which rule removes `O` children from the part-reference order?

**Known.** `siemens_nx.md` §2.3 "The matrix maps the child part frame into the frame of the assembly part" defines the pose and the fourth-row weight. "Equal part references select one child part" defines the child selection by part-reference rank, and "A placement UUID that occurs once in the FastLoad UUID table" defines the single-prototype UUID binding.

The specification gives no field of a placement owner that names a parent component. The first trailer compact index decreases from `0x3f` to `0x00` in placement-record order; the placements after it carry the two-byte index `80 01`. Within the one-byte countdown, the first trailer index plus the record ordinal of the placement in its record directory can have one value for all placements.

Part references take numbers in first-reference order of the placement records: a reference-set object that a placement names after its identity frame takes the next number after the part reference. `O` children that have no `R` entry can precede the last placed `O` child; the number of distinct part references is then smaller than the number of `O` children.

Numeric expressions declare their own unit. OM length values of drafting preferences follow the unit of the length expressions and do not select a unit. No byte at a fixed position after a shared class or member name in the SPLMSSTR header, the `hostglobalvariables` name table, `/Root/FastLoad/Structure`, `/Root/FastLoad/RMFastLoad`, `/Root/UG_PART/UG_PART`, `/Root/part/attrs`, or an `ExternalReferences` stream, and no binary64 or placement-atom form of 25.4, 0.0254, 1/0.0254, 0.001, or 1000, has one value in all inch parts and another value in all millimetre parts.

**Need.** Save an assembly that holds a subassembly, and compare the placement records of the subassembly components with those of the top-level components. Save one assembly in inches and again in millimetres with no other change, also with no length expression, and compare the two files to locate the unit selector. Save an assembly that has `O` children without placements, then place one of them and save again; compare the part references and the object table that they index.

**Conflict.** Positional pairing of the OM object-UUID values of a FastLoad object group with the occurrences of that group disagrees with the part-reference child selection of `siemens_nx.md` §2.3 for a UUID group that covers several child parts. The part-reference order can also name another child part than the FastLoad prototype of the same placement; no known field shows which ranks of such an order are right.

### AM-06. Assembly pattern dimensions

**Question.** Which serialized fields bind assembly pattern angles, counts, metric radii, and base frames to an occurrence pattern?

**Known.** `siemens_nx.md` §3.3 "A numeric expression table contains a `hostglobalvariables` root entity." defines `hostglobalvariables` names, units, formulas, and evaluated values. It does not define the occurrence-pattern binding.

**Need.** We must know the bindings to construct patterned assembly occurrences.

### AM-07. Child handle sets to occurrences

**Question.** How does each child-bound persistent-handle set identify one distinct assembly occurrence?

**Known.** `siemens_nx.md` §2.3 "Each `metadata` and `prototype` is" and `siemens_nx.md` §7.1 "**Persistent-handle identity.**" define occurrence ordinals, named prototypes, persistent handles, and their independent occurrence counts.

**Need.** We must know the mapping to preserve multiple occurrences of the same child part.

**Conflict.** A complete external-reference entry provides a child name,
child directory, ordered handle lane, and record identity. The FastLoad roster
provides prototype and UUID indices for its occurrence lane. The part reference
of a placement selects its child part. No serialized field joins an
external-reference handle set to one FastLoad occurrence ordinal or to one
placement. Equal child names, repeated handles, and equal UUID groups do not
establish that instance-level relation.

### AM-08. `EXTREFSTREAM` entry tail tokens

**Question.** What are the roles of the tail tokens of an `EXTREFSTREAM` entry?

**Known.** `siemens_nx.md` §9.1 "An `EXTREFSTREAM` record region begins at byte 24 with" defines the record and entry grammar, the handle-set prefix, the token lengths, and the tagged references. `siemens_nx.md` §9.1 "Slot zero names the child `.prt`, slot one is the reference code," defines the string slots. Tail tokens with lead bytes `80..9f`, `a0..bf`, and `c0..df` other than the retained tagged pairs remain opaque. Entry handles do not occur in `/Root/UG_PART/UG_PART`.

**Need.** We must know the token roles to decode complete occurrence and external-reference state.

### AM-09. SDL/TYSA attribute values

**Question.** How does each Parasolid SDL/TYSA attribute instance assign its referenced value records to the fields declared by its type-79 class definition?

**Known.** `siemens_nx.md` §9.4 "A shell, face, loop, edge, FIN, or vertex topology record with one uniquely resolved" and `siemens_nx.md` §9.4 "When a value resolves without a unique declared-field assignment, its neutral" define attribute-class declarations, type-81 class selection, referenced value records, topology ownership, and neutral source-attribute names. The declaration includes ordered field type codes such as those for `SDL/TYSA_DENSITY` and `SDL/TYSA_BLEND_ID`. Without a resolved type-99 field-name list, the decoder assigns `SDL/TYSA_DENSITY` fields zero and one the names `density` and `units`, and every other class falls back to `field{i}` using its zero-based declared field ordinal.

**Need.** We must know the assignment to transfer class-specific material and topology attributes with semantic field names.

The closure test only exercises already-populated `ParasolidAttributeFieldUse` values; it does not show the raw SDL/TYSA records assigning those values. The ordinal/code fallback in the production mapper remains unsupported by an independent serialized witness, so this item stays open.

### AM-10. Physical material bindings

**Question.** Which serialized relation binds a physical material to a Parasolid face identity?

**Known.** `siemens_nx.md` §2.3 "Each `/Root/materialsTif/<name>` file entry contains one TIFF stream." and `siemens_nx.md` §9.4 "The type-81 definition reference selects an attribute class when it equals" define preview and texture assets, the material-texture catalog, and topology-owned Parasolid attributes. `siemens_nx.md` §7.1 "An explicit display-color assignment remains native source metadata." defines the display-color relation; a palette color is not a physical-material assignment. `siemens_nx.md` §7.1 "**Materials.** A `UGS::PHYS_material`" binds a material to a body.

**Need.** We must know the relation to assign physical-material state to neutral faces without treating a display color, texture asset, or topology attribute as a material identity.
### AM-11. JT 9 high-degree lane count

**Question.** Does a JT 9 topologically compressed representation declare a count or maximum for its high-degree face-attribute-mask lanes, and which field defines it if present?

**Known.** `jt.md` §5 "The JT 9 topologically compressed representation begins with Int32 Compressed Data Packet Mk. 2" defines the fixed prefix packets, the split packets, the vertex-record header agreement test, and the rule that exactly one lane count must satisfy it. It states that one or more high-degree lanes occur. It gives no count field and no maximum.

**Need.** We must know the serialized count rule to frame the packet sequence directly. A unique vertex-header agreement does not establish whether the format has a count field or maximum.

### AM-12. `DisplayJT` version envelope

**Question.** Which JT major versions decode to tessellations, and which reject or yield nothing?

**Known.** `jt.md` §1 parses the `Version ` major and minor components and rejects missing, nondecimal, or oversized components. The table records current support per stage in the NX `DisplayJT` path (`cadmpeg-jt` parses both pre-10 and major-10 headers, tables of contents, and base-node framing):

| Stage | Major below 9 | 9 | 10 and later |
|---|---|---|---|
| Header | Yes (105 bytes) | Yes (105 bytes) | Parsed by `cadmpeg-jt` (109 bytes); skipped in NX `DisplayJT` |
| Table of contents, segments | Yes (28-byte entries) | Yes (28-byte entries) | No (32-byte entries not admitted in NX `DisplayJT`) |
| Common node data | Yes | Yes | No in NX `DisplayJT` (`cadmpeg-jt` has byte-wide version framing) |
| Partition and range-LOD nodes | Yes | Yes | No |
| Group, instance, transform, material, tri-strip nodes | No | Yes | No |
| Meshes | No | Yes | No |

A document with a non-9 major version, non-little-endian byte order, or a segment using an unsupported compression algorithm emits `nx/container.display-jt-unread` once per document naming the reason.

**Need.** We must record the version envelope to distinguish an unsupported JT generation from a malformed document.

### AM-13. Material and appearance loss vocabulary

**Question.** Which loss code records the drop of a JT material attribute channel that has no neutral transfer?

**Known.** `jt.md` §4 retains ambient, diffuse, specular, and emission RGBA vectors with shininess and optional reflectivity, and `siemens_nx.md` §2.3 transfers the effective diffuse RGBA value to the tessellation source-object color. Material version 1 also transfers ambient, specular, emission, and shininess into `Appearance.properties` using ISO 14306 inhibit bits 0, 2, 3, and 4 (independent of diffuse color). Material version 2 keeps only diffuse RGBA and emits `attribute.display-color-unresolved` because the version-2 inhibit bit positions for ambient, specular, emission, shininess, and reflectivity are not yet established in `jt.md` §4. The codes `material.*` record the drops of a physical material of a body.

**Need.** We must add the code before a dropped emission or specular channel becomes a silent loss.

### AM-4065. External component source directory resolution

**Question.** Which field in `EXTREFSTREAM` or `/Root/FastLoad/Structure` stores the source directory or relative search path of an external component `.prt` reference?

**Known.** `siemens_nx.md` §9.1 defines the `EXTREFSTREAM` string slots. When joining an occurrence to an external reference by a unique case-insensitive filename stem, the decoder leaves the source directory unresolved and charges `nx/assembly.external-filename-assumed`.

**Need.** Save an assembly referencing two identically named child parts located in different subdirectories, then move one child to a third directory and save again. Compare the `EXTREFSTREAM` string slots and tail tokens with `/Root/FastLoad/Structure`.

### AM-4065A. Unread JT display-mesh encodings and bounded arithmetic lanes

**Question.** Which JT segment or element encodings cause embedded `/Root/UG_PART/DisplayJT` polygon meshes to fail resolution, and what bounds apply to arithmetic-coded JT lanes?

**Known.** The decoder reports `nx/container.display-jt-arithmetic-lane-bounded` when an arithmetic-coded Display-JT lane hits its decoder work limit, and `nx/carrier.display-jt-tessellations-dropped` when a polygon mesh does not resolve to a tessellation.

**Need.** Save parts producing dropped Display-JT polygon meshes or bounded arithmetic lanes with varying facet resolution and JT compression settings, and compare the compressed packet headers and element counts.
