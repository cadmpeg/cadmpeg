# Parasolid open items

## Text transmit token grammar

**Question.** Which text tokens state the transmit flag of a declared variable
field, the declaration of a node type absent from the base schema, a null
interval, Hvec, or box value, and the Deltas and `MESH FILE` node sequences?

**Known.** `parasolid.md` §3.2 gives the token of every other binary value.
The decoder reads the transmit flag as a decimal, the name and description of
a new node type as strings, and a null token in place of an interval, Hvec, or
box as a value of null reals. It reads the header of a text stream whose
description names a Deltas or `MESH FILE` sequence and no node after it.

**Need.** One model transmitted in text form and in binary form: a model with
a node type that an embedded schema declares, a null interval, Hvec, and box
value, a partition with its Deltas, and a mesh body. Compare the text tokens
with the binary values in order.

## Instance and transform values other than a rigid positive placement

**Question.** How does an INSTANCE place its part when its `type` is not `1`,
when its TRANSFORM `scale` is not `1`, or when its TRANSFORM
`perspective_vector` holds values other than the null real?

**Known.** `parasolid.md` §5.4 gives the rigid placement
`p' = scale · R · p + t` for a positive instance. The TRANSFORM `flag` bits
`1` and `2` mark translation and rotation. The decoder places an instance of
another `type` as a positive instance, applies a non-unit scale to the
rotation rows before the translation, and keeps the affine part of a transform
with a perspective vector.

**Need.** An assembly transmitted three times: with a component placed by a
uniform scale and a translation, with a component placed by a perspective
transform, and with each INSTANCE `type` that the application offers. Compare
the INSTANCE `type`, ASSEMBLY `type`, TRANSFORM `flag`, `scale`, and
`perspective_vector` fields with the placed position of one known vertex.

## Root ASSEMBLY with identity BODY instances or one placed INSTANCE

**Question.** Does an unreferenced ASSEMBLY whose INSTANCEs each place one
BODY by the identity, each BODY placed by no other INSTANCE, state a root part
that holds those bodies or an assembly with one component for each body? Does
an unreferenced ASSEMBLY whose one INSTANCE places one part by a TRANSFORM
state the root occurrence of that part at that placement, or an assembly with
one component?

**Known.** `parasolid.md` §5.4 states that an ASSEMBLY that no INSTANCE names
is a root part and that a BODY has no placement field. The decoder reads the
first form as a root part that holds the bodies in INSTANCE chain order, and
reads the second form as the root occurrence of the placed part at that
placement.

**Need.** A part with two bodies, and an assembly with one component at a
placement other than the identity, each transmitted. Compare the ASSEMBLY and
INSTANCE records with the product structure that the application states for
each model.

**Conflict.** The one-component assembly reading is consistent with every
field the records state.

## Leading identity BODY instances of an ASSEMBLY

**Question.** Do the leading INSTANCEs of an ASSEMBLY that each place a BODY
by the null TRANSFORM, each BODY placed by no other INSTANCE, state bodies of
the ASSEMBLY's part or child components of the assembly?

**Known.** `parasolid.md` §5.4 states that an INSTANCE places its part in the
coordinate space of its owning assembly. The `sub_instance` chain of such an
ASSEMBLY holds these INSTANCEs first and INSTANCEs that place other parts
after them. The decoder reads the leading INSTANCEs as bodies of the
ASSEMBLY's part in chain order and the remaining INSTANCEs as child
occurrences.

**Need.** An assembly with two bodies in its own part and one child component,
transmitted, and the same assembly with the two bodies moved into a child
part. Compare the `sub_instance` chains with the product structure that the
application states for each model.

**Conflict.** The component reading is consistent with every field the
records state.

## MESH receive index and mesh node sequence pairing

**Question.** Which rule pairs a MESH record with a null `psm_imesh` to its
PSM_MESH: the receive index into the leading pointer-list block of the
following mesh node sequence, or a key that `rcv_key` or BODY
`mesh_offset_data` states?

**Known.** `parasolid.md` §6.6 gives the mesh node sequence layout. A
transmit node sequence with such a MESH record is followed by one mesh node
sequence. The MESH record states a null `rcv_key` and receive index 1, the
pointer-list block holds one entry, and BODY `mesh_offset_data` is null. The
decoder applies the §6.6 reading.

**Need.** A body with two or more mesh faces transmitted with its mesh node
sequence, and a transmit that states a non-null `rcv_key`. Compare each MESH
record with the PSM_MESH that it receives.

**Conflict.** None.

## MESH normal index layout

**Question.** Which normal belongs to a triangle corner when a PSM_MESH states
`normal_type` 2 with `normal_indices` that differ from `position_indices`, or
`normal_type` 3?

**Known.** `parasolid.md` §6.6 gives the PSM_MESH field list and the
per-vertex form in which `normal_indices` equals `position_indices`. The
decoder reads normals in that form and states them as a tessellation of the
mesh faces.

**Need.** A mesh with per-facet normals and a mesh with shared positions and
split normals at a crease, each transmitted. Compare `normal_type`,
`normal_indices`, and `position_indices` with the shading normals that the
application states.

**Conflict.** None.

## Boundary of an open mesh face

**Question.** Which records state the boundary of a face on a MESH whose
triangle set is open or non-manifold, when the triangle set has degenerate
triangles or sides that join more than two triangles?

**Known.** `parasolid.md` §6.6 gives the loopless face of a closed triangle
set and the POLYLINE edges of a MESH face with boundary loops. The decoder
reads a loopless face on an open triangle set and its facets.

**Need.** A sheet body on an open mesh with a degenerate triangle and a side
that joins three triangles, transmitted. Compare the loops, edges, and
POLYLINE records of its face with the open sides of the triangle set.

**Conflict.** None.

## Polyline parameterization

**Question.** Which parameter does a POLYLINE record (200) assign to each
position of its POLYLINE_DATA record (185)?

**Known.** `parasolid.md` §6.6 gives the POLYLINE and POLYLINE_DATA layout.
A POLYLINE_DATA record states `base_parm` 0, and no TRIMMED_CURVE or edge
parameter names a polyline parameter. The decoder assigns position `i` the
parameter `base_parm + i`.

**Need.** A mesh body with a polyline edge that a TRIMMED_CURVE bounds, or
with a polyline that states a nonzero `base_parm`, transmitted. Compare the
trim parameters with the polyline positions.

**Conflict.** None.

## Intersection curve between a terminator branch point and its singularity

**Question.** Which curve joins the last CHART_s point at a terminator branch
point to the terminator singularity?

**Known.** `parasolid.md` §6.3 gives the LIMIT terminator rows and the chart
extension. The chart ends at the branch point, and the singularity lies
outside `chordal_error` of it. The values array holds one sample more than
the chart, and its last sample evaluates at the singularity. The decoder
joins the branch point to the singularity by a chord.

**Need.** An intersection curve that ends at a singular point of one support,
such as a curve through a cone apex, transmitted as a partition and with its
Deltas. Compare the `ext11` rows and the support evaluation between the
branch point and the singularity with the chord.

**Conflict.** None.

## Field lists of a direct schema without established lists

**Question.** Which field lists does a direct schema token
`SCH_<modeller>_<schema>` state when its schema number has no established
field lists, such as pre-11004 schemas (`1012`, `3000`, `4035`, `4039`, `5041`,
`5054`, `5059`, `7007`, `9003`, `9008`, `10004`), `12102`, `16004`, `16100`,
`18007`, `19008`, or `31001`? Which field lists do the node
type 176 of schema 26105 and the mesh and polyline types of schema 30000
state?

**Known.** `parasolid.md` §2, §2.1, and §2.2 give the base-11004,
base-13006, schema-30100, schema-26105, and schema-30000 field lists. Schema
32001 declares the same edits over base 13006 as schema 30100 for each type
that both declare. A direct stream whose schema number is below 13006 and at
least 11004 frames to its terminator under the base-11004 lists, and one whose
schema number is from 30100 to 32001 frames to its terminator under the
schema-30100 lists. Pre-11004 direct schemas and direct schemas `16004`,
`18007` (including bare-binary streams), and `19008` have no established field
lists; text and bare-binary readers stop before their node sequences and charge
`kernel.schema-base-unestablished`, `source.text-stream-stopped`, or
`source.bare-stream-unframed`. A schema-16100 stream frames to its terminator
under the base-13006 lists with
the schema-30100 LIST list. A direct schema-26105 stream that transmits several
bodies starts with a type-176 node of u32 `n_entries`, u32
`index_map_offset`, pointers `next_block` 176 and `reference` 1001, and a
variable pointer array `entries` 1001. The entries name the BODY nodes of the
stream. The schema-30000 mesh and polyline types 185, 189 to 193, 200, and 201
frame under their schema-30100 lists.

**Need.** One model with an assembly, several bodies, a mesh, and a polyline,
transmitted with each of the schemas 12102, 16100, 26105, 30000, and 31001 in
the embedded form. Compare the declared field lists with the node lengths of
the same model transmitted in the direct form.

**Conflict.** None.

## Native parameter of an `xyz3` chart point

**Question.** Which native parameter does an INTERSECTION state at each point
of an `xyz3` CHART_s record?

**Known.** `parasolid.md` §6.3 gives the CHART_s layout. An `xyz3` row states
no parameter. The decoder gives the chart points the chord-rule parameters
`base_parameter + base_scale · Σ chord`, with chords in metres. A
TRIMMED_CURVE on an INTERSECTION basis states `point_1` and `point_2` at the
edge vertex positions. Its `parm_1` and `parm_2` are the chord-rule
parameters of those positions multiplied by a factor from 0.97 to 1.02. Where
that factor moves an evaluated end off its vertex by more than the edge,
vertex, and cache-fit tolerances, the decoder gives the EDGE the range that
its vertices give on the chart (`parasolid.md` §5.3). The same parameter is
the `t` lane of an SP_CURVE on a BLEND_SURF whose spine is an `xyz3` chart.
Read as the chord-rule parameter of the spine chart, with the section in the
plane normal to the chart chord, the stored end points of such an SP_CURVE
miss the canal by 1e-4 mm to 1.5 mm. Each stored point lies on the canal
within 1e-9 mm at a spine parameter that differs from the stored `t` by up to
1.5 % of the parameter travelled. The two ends of one constant-`t` section
curve lie on canal sections of two different spine parameters. On an exact
spine (a line, circle, ellipse, or B-curve) every stored end point meets the
canal within 1e-5 mm. The decoder does not admit an SP_CURVE on an `xyz3`
spine, and its edge keeps an opaque curve.

**Need.** One intersection curve transmitted as a partition and with its
Deltas, so that one INTERSECTION has an `xyz3` chart and an `ext11` chart, and
a constant-radius blend on that curve. Compare the native `t` lane with the
chord-rule parameters of the chart points, the TRIMMED_CURVE `parm_1` and
`parm_2`, and the SP_CURVE `t` lanes on the blend.

**Conflict.** None.

## Parameter of a closed chart outside its domain

**Question.** Does a TRIMMED_CURVE on a closed INTERSECTION chart state a
parameter outside the chart's domain as a chart parameter plus whole periods
of the domain width?

**Known.** A TRIMMED_CURVE whose interval crosses the seam of a closed
non-periodic degree-1 polynomial chart states one parameter past an end of the
chart domain, and its stored point lies near the chart at that parameter less
the domain width. The decoder reduces such a parameter by whole periods of the
domain width and admits the wrapper when the chart end poles coincide within
`1e-8` m, each stored point lies within the larger of `chordal_error` and
`1e-8` m of the chart there, and the wrapper spans at most one period. Other seam-crossing wrappers miss
the chart at the reduced parameter by up to 3 % of the domain width, which is
the parameter difference of the item "Native parameter of an `xyz3` chart
point". The decoder does not admit those wrappers, and their edges keep an
opaque curve.

**Need.** A closed intersection curve split into two edges, one of which
crosses the chart seam, transmitted as a partition and with its Deltas.
Compare the TRIMMED_CURVE parameters with the `ext11` native `t` lane.

**Conflict.** None.

## Chart Hvec rows after `chart_count`

**Question.** What do the Hvec rows of a CHART_s record after its first
`chart_count` rows state?

**Known.** `parasolid.md` §6.3 gives the CHART_s layout. An `xyz3` chart can
state `count` one greater than `chart_count`. Its first `chart_count` rows run
from the start LIMIT point to the end LIMIT point, and its last row lies far
from the curve. The decoder reads the first `chart_count` rows as the chart.

**Need.** An intersection whose `xyz3` chart states `count` greater than
`chart_count`, transmitted as a partition and with its Deltas. Compare the
rows after `chart_count` with the `ext11` rows and with the records that name
the chart.

**Conflict.** None.

## Byte order of a bare-binary stream

**Question.** Does a bare-binary stream (`parasolid.md` §1.1) always store its
multi-byte values in little-endian order, or in the byte order of the machine
that writes it?

**Known.** `parasolid.md` §1.1 gives the little-endian layout. The decoder
reads a stream that begins with `B` in that layout. It frames no node of a
stream whose little-endian header does not hold its description and schema
token.

**Need.** One model transmitted in bare-binary form on a big-endian machine
and on a little-endian machine. Compare the header and node bytes.

**Conflict.** None.

## SWEPT_SURF scale

**Question.** What does the SWEPT_SURF `scale` field state?

**Known.** `parasolid.md` §6.1 gives the SWEPT_SURF record: `scale:f64` at
`+45` after the unit `sweep` vector. The section moves along the unit `sweep`
direction, and `v` is the distance along `sweep` in metres. A SWEPT_SURF can
store a `scale` far from one, or the null real. The pcurve ends of its FIN
curves then reach the edge vertices when `v` is a distance in metres, and miss
them when `v` is a multiple of `sweep × scale`. The decoder reads a linear
sweep along `sweep` and no other use of `scale`.

**Need.** One extruded face saved with each extrusion length and draft control
changed in turn. Compare `scale` with the extrusion length, the draft, and a
surface point at a known parameter.

**Conflict.** None.

## Blend subtype `E`

**Question.** Which blend law does the BLEND_SURF subtype byte `0x45` (`E`)
select?

**Known.** `parasolid.md` §6.5 gives the subtype `R` canal law and the
subtype `E` record. An `E` record has the same three support references, four
doubles, and tail references as an `R` record. Its two support offsets have
equal magnitudes, and both thumb weights are `1.0`. Support 0 is a subtype `R`
record with zero offsets, the zero-radius canal of an edge, and the `E` spine
lies on the pipe about that edge. A circular rolling ball on the zero-radius
canal touches the edge. The decoder reads an `E` record with the `R` fields
and the `R` canal law.

**Need.** A blend that rolls on an edge, saved once with each cross-section
control that the application offers. Compare the subtype byte with the
cross-section, and compare surface points at known `(t,s)` with the `R` canal
law.

**Conflict.** None.

## SPUN_SURF frame fields

**Question.** How do the SPUN_SURF `x_axis` and `scale` fields map the
surface parameter to the revolution angle?

**Known.** `parasolid.md` §6.1 gives the SPUN_SURF record: `x_axis:v` at
`+133` and `scale:f64` at `+157`. Null `start`, `end`, `start_param`, and
`end_param` values select a full revolution. A record with null angular
limits states a finite `scale` and a unit `x_axis`. The decoder reads a record
with angular limits as the same axis revolution of its profile.

**Need.** A revolved face saved with a full revolution and with a partial
revolution at two start angles. Compare `x_axis`, `scale`, and the angular
limits with a surface point at a known parameter.

**Conflict.** None.

## Trim interval past the knot domain of a linear pcurve

**Question.** Which parameter-space curve does a trim interval state when the
interval leaves the knot domain of a non-periodic, non-rational degree-1
parameter-space B-curve?

**Known.** `parasolid.md` §6.4 gives the SP_CURVE and TRIMMED_CURVE records.
Such a trim interval can leave the knot domain by more than `1e-6` of the
domain width. The decoder continues the end span as its line to the interval
end. It restates the B-curve with one new end knot pair and one new end pole
on that line at each extended end, keeps every serialized knot and pole, and
covers every trim interval that references the B-curve.

**Need.** A tolerant edge with a linear pcurve whose trim interval leaves the
knot domain, transmitted with and without the pcurve cache. Compare the
model-space edge ends with the extended end span of the pcurve.

**Conflict.** None.

## Owner of a FACE with no LOOP and of a SHELL whose BODY record is absent

**Question.** Does a FACE that names no LOOP on a surface that no face covers
whole belong to its SHELL, and do the faces of a SHELL that names a BODY whose
record the stream does not store belong to that BODY?

**Known.** `parasolid.md` §5.1 states such a FACE partial and keeps the BODY
reference of a SHELL as an ownership identity when the BODY record is absent.
The decoder reads the streams of a `.sldprt` file with the other reading: it
gives up such a FACE, and the faces of such a SHELL join the derived body of
`parasolid.md` §5.3. The stream prologue and the node records show no
difference between the two writers.

**Need.** One model whose stream holds a FACE with a null `loop` on a PLANE,
and one whose SHELL names a BODY that the stream does not store, each opened
in the application that wrote it. Compare the faces and bodies that the
application shows with the stored records.

**Conflict.** `parasolid.md` §5.1 and §5.3 state an owner for these records
that the `.sldprt` reading does not use.


## Shell roles without reciprocal boundary chains

**Question.** Which stored relation gives exterior and cavity roles when
opposite-side FACE ownership is absent or incomplete?

**Known.** Section 5.3 gives the roles that reciprocal face chains prove.
The REGION type follows its optional frame pointer in the nine-field form.
The seven- and eight-field forms place the type directly after the shell
pointer. Each form gives the same solid and void region graph. A shell whose
opposite-side chain does not resolve retains an unresolved role.

**Need.** Transmit a hollow solid and the same solid with its cavity removed,
under field lists with and without the REGION frame pointer. Compare REGION,
SHELL, and both sides of FACE ownership where a boundary chain is incomplete.

## 80-column line wrapping inside standalone transmit-file preambles

**Question.** Can a standalone transmit-file preamble wrap a `KEY=value;` entry
across an 80-column line break, and which characters mark continuation lines?

**Known.** `parasolid.md` §3.1 states that preamble sections hold `KEY=value;`
lines ending with LF or CR LF. Real standalone preambles wrap lines at 80
characters, splitting keys and values (including `FORMAT=text`) across line
breaks before the terminating `;`. The preamble reader in `xt/file.rs` splits on
line terminators without joining wrapped lines, so wrapped entries trigger
`header.metadata-noncanonical`, `header.format-undeclared`, or an `xt:unknown`
dialect refusal.

**Need.** Transmit one model in text form with long preamble values and compare
line breaks inside `**PART1;` through `**PART3;` against the unwrapped
`KEY=value;` pairs.

## BLEND_SURF rail order when support contacts never both evaluate

**Question.** Which serialized support forms the `s = 0` rail of a `BLEND_SURF`
canal when the two support contacts never both evaluate at the spine stations
nearest the face vertices?

**Known.** `parasolid.md` §6.5 states that a construction without a solved cache
orders its supports by the `s = 0` rail read at the spine parameters nearest the
face vertices, and keeps serialized support order when those sections do not
evaluate or disagree. The decoder charges `carrier.blend-section-order-assumed`
or `geometry.carrier-assumed` when it falls back to serialized support order.

**Need.** Construct a blend whose support contacts fail to evaluate at one end
and transmit it with and without a solved surface cache. Compare the stored
support order and `thumb_weight` values with the `s = 0` rail of the surface.

## Trim parameters outside a non-periodic degree-1 intersection chart

**Question.** Which curve does a `TRIMMED_CURVE` on a non-periodic degree-1
intersection chart define when its stored `parm_1` or `parm_2` lies outside the
chart's knot domain?

**Known.** The decoder bounds such a wrapper by the chart span between the
stored parameters, placing the stored `point_1` and `point_2` as end poles, and
charges `intersection.chart-trim-bound-assumed` or `geometry.carrier-assumed`.
The separate open item "Parameter of a closed chart outside its domain" covers
seam-crossing wrappers on closed charts.

**Need.** Save an open intersection curve trimmed past one chart domain end,
transmitted as a partition and with its Deltas. Compare the `TRIMMED_CURVE`
endpoints and parameters with the `ext11` chart points and native `t` lane.

## Missing LIMIT record on an open intersection chart

**Question.** Does an open intersection chart whose referenced `LIMIT` record is
absent from the stream end at the chart endpoint, or at another point derived
from topology or support surfaces?

**Known.** `parasolid.md` §6.3 states that when a `LIMIT` reference does not
resolve and no unique carrying `EDGE` supplies a matching endpoint, the host may
read the chart endpoint as the missing curve end and charge
`intersection.limit-absent-assumed` (or `geometry.carrier-assumed`).

**Need.** Save a model containing an intersection whose `LIMIT` record is
omitted or unresolvable, with its Deltas stream and incident edge vertices.
Compare the chart endpoint with the exact vertex coordinates and `ext11` end.

## FIN pcurve attachment when support evaluation fails at the ends

**Question.** Does a `FIN`-carried `SP_CURVE` whose support surface does not
evaluate at the pcurve ends still bound that coedge?

**Known.** `parasolid.md` §5.3 attaches the pcurve by its `FIN` reference when
its `SP_CURVE.surface` equals the owning `FACE.surface` in the same stream and
support evaluation fails at the ends. The decoder charges
`topology.fin-pcurve-incidence-assumed`.

**Need.** Transmit a face with a tolerant edge whose `SP_CURVE` lies on a
non-evaluable procedural support (such as a blend or nested offset). Verify
whether the pcurve ends match the edge vertices on the kernel's evaluated
surface.

## Unpaired FIN forward link in a closed loop ring

**Question.** When a `LOOP` ring contains a `FIN` whose `forward_fin` names no
reciprocal `FIN` in the same loop, which ring order is authoritative: the
closed `backward_fin` chain or the `forward_fin` links?

**Known.** `parasolid.md` §5.3 follows the closed `backward_fin` ring, omits the
unpaired `forward_fin` link, and charges `topology.fin-link-unpaired-assumed`.

**Need.** Save and reopen a model containing a loop with a non-reciprocal
`forward_fin` link and compare the kernel's traversed coedge order against the
stored `forward_fin` and `backward_fin` pointers.

## OFFSET_SURF primary scale and Deltas state_scalar

**Question.** What do the primary `OFFSET_SURF` `scale:f64` field and the
status-framed Deltas `state_scalar:f64` field encode?

**Known.** `parasolid.md` §6.1 records that primary `OFFSET_SURF` (type 60)
follows `offset_distance` with an internal-use `scale:f64` that may be null, and
that the status-framed Deltas form continues with a finite `state_scalar:f64`
(null sentinel `c2bc928f996e0000`) whose role is unassigned. The decoder ignores
both values.

**Need.** Save an offset face with positive, negative, and zero offset distances
and flipped sense in both partition and Deltas streams. Compare `scale` and
`state_scalar` across each variant.

## HELIX_CU_FORM and HELIX_SU_FORM field semantics and carrier ownership

**Question.** Which values does the `hand` byte take on `HELIX_CU_FORM` (163)
and `HELIX_SU_FORM` (184), what do the two elements of `turns` measure, and how
do these nodes attach to procedural carriers (`PE_CURVE` 130 / `PE_SURF` 120)?

**Known.** `parasolid.md` §4.3 lists the schema-13006 fields: `HELIX_CU_FORM`
stores vectors `axis_pt` and `axis_dir`, byte `hand`, interval `turns`, and
reals `pitch`, `gap`, and `tol`; `HELIX_SU_FORM` stores vectors `axis_pt`,
`axis_dir`, and `point`, byte `hand`, interval `turns`, and reals `pitch` and
`tol`. Primary framing retains them with `topology.primary-family-unread` (or
`geometry.family-not-transferred`) without projecting a neutral helix.

**Need.** Save a right-hand and a left-hand helix curve and helical surface,
changing `pitch` and turn count independently. Compare `hand`, `turns`, `pitch`,
`gap`, `tol`, and owning `PE_CURVE`/`PE_SURF` references.
