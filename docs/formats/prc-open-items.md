<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PRC and 3D PDF open items

### PRC-01. Schema-entry skipping and compressed IEEE-754 double encoding

**Question.** Do independent ISO 14739-1 exporters emit additional schema delta token payloads (such as string or nested type descriptors) when `number_of_schema_entries > 0`, or alternate compressed IEEE-754 double encodings beyond those decoded here?

**Known.** The bounded MSB-first compressed IEEE-754 double decoder (handling `0.0`, `±1.0`, dictionary repeats, full 64-bit big-endian IEEE-754 values, and byte-difference mantissa/exponent patches while rejecting `NaN`/`±Inf`), bounded schema-entry skipper (`(entity_type, token_count, tokens[])`), and `ModelFileData` (`301`) real attribute pairs (`pair_type == 2`), `unit_from_CAD_file`, `unit` scalar, and root occurrence references are implemented.

**Need.** Construct minimal PRC files from independent ISO 14739-1 exporters that differ only in a single real attribute value and in schema version pairs, then compare the inflated `FileStructureGlobals` and `ModelFileData` bitstreams bit by bit.

### PRC-03. Display tessellation: unused and reserved fields

**Question.** What do the reserved polyface bits (`0x1111`) of `used_entities_flag`, the `normal_recalculation_flags` byte, and the compressed `line_attributes` array select?

**Known.** The layouts in section 7 of the format specification. A compressed mesh stores a face-level "several line attributes" bit and a 16-bit attribute array.

**Need.** A mesh that sets a reserved bit, and a compressed mesh whose line attributes differ between triangles of one face, with the displayed result known.

### PRC-05. Field order of the hyperbola and of the 2D transform rotation

**Question.** Which of the two doubles of `CRV_Hyperbola` is the transverse semi-axis, and does the rotation of a 2D Cartesian transform store one vector or two?

**Known.** The reader takes the imaginary semi-axis first and two vectors. Neither order has confirmation from a stored hyperbola or rotated 2D transform.

**Need.** A file with a hyperbola edge and one with a rotated parameter curve.

### PRC-06. Curve parameters of swept surfaces and of copies, and parameters of some blends

**Question.** Which parameter of its curves does a `SURF_Extrusion`, `SURF_Ruled` or `SURF_FromCurves` run in: the declared one, which the curve coefficients take to the implicit one, or the implicit one? From which curve does `u` of a `SURF_Ruled` run? Which curve of a `SURF_FromCurves` does `u` run along? Does an offset or a transformed copy of a surface or of a curve run in the declared parameters of what it is made from, or in the implicit ones? Along which normal does a `SURF_Offset` run where the parameters of its base are mirrored? Which implicit parameters do `SURF_Blend01` and `04` use along their curves?

**Known.** `SURF_Revolution` runs in the declared parameter of its profile curve. The reader takes the same rule for extrusion, ruled and surface-from-curves constructions, and for copies and offsets. An offset runs along the normal of the declared parameters of its base. It takes `u = 0` of a ruled surface on the first curve, and `u` of a surface from curves along the first curve. The knots of a spline surface under a copy are taken back through the surface coefficients. A ruled surface whose two curves take its parameter to different implicit parameters gets no parameter curves and no boundary; where they also run opposite ways, the side of its normal is not known and the reader takes the stored side. The reader lowers a blend of type `01` or `02` with one radius as a rolling-ball blend, and leaves a blend of type `04`, or of a radius that varies, without a carrier. A blend of type `01` keeps no parameter curve.

**Need.** A face with parameter curves and known vertex positions on each of these: an extrusion and a ruled surface whose profile curves have coefficients other than `(1, 0)`; a ruled surface and a surface from curves whose two curves differ; a transformed copy and an offset of a surface and of a curve that have such coefficients; an offset of a surface whose coefficients mirror its parameters; and a blend of each type.

### PRC-07. Layouts not read

**Question.** What are the layouts of `TOPO_WireBody` (`157`) and `SURF_Blend04` (`94`)?

**Known.** The reader stops the section at either entity and reports the rest as unread.

**Need.** A file that stores one of them.

### PRC-08. Short compressed texture data

**Question.** Why does the texture bit array of some compressed meshes end before every textured corner has a coordinate?

**Known.** The corners read in triangle order up to the end of the bit array are consistent; the array is short by one 32-bit word.

**Need.** The rule that covers the last corners.

### PRC-09. Winding of some compressed triangles

**Question.** How is a compressed triangle oriented when its stored normal is nearly perpendicular to it, and why do some meshes with recalculated normals mix orientations inside one face?

**Known.** The orientation follows the sign of the stored normal against the derived one, or the stored reversed flag. Both give consistently oriented faces for most meshes. A few triangles of closed meshes with near-perpendicular stored normals oppose their neighbours.

**Need.** The rule that orients these triangles.

### PRC-10. Active entity filters

**Question.** Which entities does a non-empty entity filter keep, and how does it combine with the layer filter of the same record?

**Known.** The record holds an inclusive flag and a list of entity references. The layer rule is applied; the entity rule is reported as `prc:tree.filter-not-applied`.

**Need.** A stream with an active entity filter and a rendering of the same model that shows which entities are kept.

### PRC-11. References to topology

**Question.** How does an entity reference that targets a face or an edge (`206`) change the occurrence that holds it?

**Known.** The target is a body of a topological context and a list of indices. A reference that hides or moves it is reported as `prc:tree.override-unsupported`.

**Need.** A stream that hides or colours one face of a part in one of two occurrences, with the expected rendering.

### PRC-12. A part shown differently by two occurrences

**Question.** How does the model state that one occurrence of a shared part hides or moves an item that another shows?

**Known.** The part is one definition with one state per item. The state of the first occurrence is used and the difference is reported as `prc:tree.override-unsupported`.

**Need.** A neutral per-occurrence state for items of a definition.

### PRC-13. Unit of numbers in markup text

**Question.** Which field, if any, states the unit in which a producer writes the lengths of a dimension or tolerance text?

**Known.** `PRC_TYPE_MKP_Markup` has no unit field, and `ModelFileData` states the unit of coordinates only. The unit of a text can differ from the unit of the coordinates.

**Need.** A record that states the unit, in a model whose coordinates and annotation texts use different units.

### PRC-15. Screen blocks and view contents

**Question.** How do the coordinates of a `FaceViewMode`, `FrameDrawMode`, or `FixedSizeMode` block map to model space for a given view, and how do `PRC_TYPE_ASM_Filter` entries of a view select the parts that it shows?

**Known.** Each block states an origin. A view lists annotations, linked items whose graphics behaviour states their visibility, and filters.

**Need.** One model with a known screen block and a view that hides one known part.

### PRC-16. Show bit of a face style

**Question.** Does a clear show bit in the behavior field of a mesh face or an exact face hide the face?

**Known.** Behavior `0` is frequent on plain mesh faces that the author's view of the model shows. The reader therefore hides no face.

**Need.** A file whose author hid single faces of a visible item, together with the view that shows the result.

### PRC-17. Fill patterns, scene lights and background

**Question.** How should dotting, hatching, solid and picture fill patterns, lights and background styles reach the neutral model?

**Known.** The records decode. CADIR has no carrier for them, and the reader reports each as a loss.

**Need.** A neutral carrier for fill patterns and scene lighting.

### PRC-18. Pseudo-uniform knot encoding when an end span exceeds the interior span

**Question.** In compressed NURBS knot vectors marked `is_pseudo_uniform = true`, how should the two stored boundary-span values be interpreted when the first stored value is `1.0` and the underlying first or last control-net span is larger than the interior span width?

**Known.** Negative stored values encode `ratio - 1.0` relative to the uniform interior span width, and a zero second value encodes ratio `1.0`, including plain IEEE-754 doubles when `nb > 30`. When an end span is smaller than or equal to the interior span, the two values reconstruct the span ratios accurately. When an end span equals twice the interior span, the first slot holds `1.0` and the second slot is capped near `2.0 - ulp` for `nb <= 30`.

**Need.** Export a C1 or C2 NURBS surface with unequal end spans greater than twice the interior span from an independent ISO 14739-1 writer, then compare the encoded knot pair against the original parameterization.

### PRC-19. Unconfirmed compressed B-rep variants

**Question.** How do independent ISO 14739-1 exporters encode the following compressed B-rep cases: `CompressedPoint` width `0`, `32`, or `>= 33`; `CompressedWeights` with `number_bit_weight == 0`; `CompositeCurve` sub-curve endpoints inside compressed B-rep faces; `iso_vertex_refs == 0` or `iso_edge_refs == 0` on bodies containing iso faces; `AnaTorus` vertex-loop checks where a single inline line has non-zero length; and curve code `12` (`Ellipse`)?

**Known.** The decoder handles `CompressedPoint` width `0`/`>= 33` as tagged `UniqueVertex` (`144`) and width `31`/`32` as plain doubles, omits weights and reports a loss when `number_bit_weight == 0`, reads `CompositeCurve` sub-curve endpoints as inline `CompressedPoint` values, merges dual tables when `iso_*_refs == 0`, reports a loss when an `AnaTorus` inline single-line loop exceeds point tolerance, and rejects curve code `12` as unsupported.

**Need.** Produce minimal ISO 14739-1 files triggering each variant and verify bitstream alignment and reconstructed geometry against exact source definitions.

### PRC-20. Loop directions of a few compressed shells

**Question.** Which statement of a compressed body gives the direction of a loop where the stored directions of its curves and the loop flags leave a shared edge used twice in the same direction?

**Known.** The rules for loops in section 7.5 give opposite directions on nearly all shared edges. The decoder then turns the fewest loops that make the two uses of each shared edge opposite.

**Need.** A minimal body that shows the exception, with a display mesh of the same body.

### PRC-21. An `IsoCylinder` face bounded by two arcs

**Question.** Why does a face carry the `IsoCylinder` code when its first two sides are the two arcs of a torus?

**Known.** A cylinder has a straight side. The two arcs give a ring torus, and a display mesh of the same body lies on that torus within the body tolerance.

**Need.** Such a face together with an exact reference for the surface.

### PRC-22. The second point of an `AnaCone` face

**Question.** Which point of the axis does the second `CompressedPoint` of an `AnaCone` give where it is not the apex?

**Known.** On nearly all faces it is the apex. On the others the vertices of the face are off the cone with that apex, and one cone about the same axis holds them.

**Need.** A minimal body with a cone whose second point is not the apex.
