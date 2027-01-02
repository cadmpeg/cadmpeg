# Creo Parametric `.prt` (PSB): Open Items

This document lists the parts of the Creo Parametric `.prt` format that we do not know. The specification `creo_prt.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

**Note.** `creo_prt.md` §1.1 gives the ND header token values and directory
forms of each release, not the numeric meanings of every producer declaration or
trailing TOC field. Need independent field semantics before using those
values as format selectors or interpreting them as dates, capabilities, or
checksums.

## 1. Scalar and array encoding

### SE-01. Custom relation units

**Question.** How does each custom unit symbol convert a curve-relation value to canonical units?

**Known.** `creo_prt.md` §8.3 "Square brackets following a numeric literal or parameter expression contain a" defines the built-in unit symbols, their dimensions, and their canonical conversions. Celsius and Fahrenheit use affine conversions.

**Need.** We must know each custom conversion to evaluate a relation that uses the symbol.

### SE-02. Owned custom affine-unit definitions

**Question.** Which complete basic custom-unit record binds its quantity type,
reference unit, scale, and offset to one model-local unit name?

**Known.** `creo_prt.md` §8.3 defines the reference-to-actual conversion and
its inverse. A nonzero offset belongs only to basic temperature. The separate
`xp_custom_sys_unit._conv_factors` array holds system-conversion pairs and
cannot assign an offset to a named custom unit.

**Need.** We must know the complete nonempty definition grammar and reference
ownership before resolving model-local affine units, including missing,
ambiguous, or cyclic references.

### SE-03. Other curve-equation frame transitions

**Question.** Which additional stateful productions are owned by a
curve-equation `local_sys` body beyond the defined explicit slot language?

**Known.** `creo_prt.md` §8.3 defines the curve-owned wrapper and twelve frame
slots. The complete rank-two image `18 e4 0f e4 18 e5 0f 18 e6` consumes nine
bytes and supplies all twelve slots. Its middle triple is zero; splitting its
`e4` bytes into generic unit scalars changes that rank. The next named field
bounds the owned body. Active and backup images of one saved equation are
persistence copies, not distinct transition productions.

**Need.** We must know the complete curve-owned byte extent, slot transition,
and independent placement constraints before admitting another stateful
production. A common `f9 04 03` wrapper does not establish that feature,
surface, or pcurve transition semantics apply.

### SE-04. Other pcurve array transitions

**Question.** What slot transitions and count bindings define the remaining
stateful `crv_pnt_arr f9 02 04` and named `crv_pnt_arr f9 07 04` productions?

**Known.** `creo_prt.md` §4.1 "A direct curve body consisting of exactly eight scalar slots and no references" defines the direct and named prototype eight-slot pcurve bodies, their endpoint order, signed literals, the positive pi, pi/2, and two-pi literals, low-byte constant variants, tiny signed short forms, bounded fixed and positive compact-count repeats of the preceding scalar, standalone zero slots, and the separate direct held-scalar wrapper. Complete counted two-chart bodies and uniquely count-bound replays use the legacy or angular scalar stream in §4.1. Named angular or legacy four-column arrays require their complete field boundary and unique prototype topology. Angular model-space constraints require both admitted chart images and complete pointwise agreement.

**Need.** Determine the remaining scalar widths, sign and exponent mappings,
and chart-coordinate roles in complete counted and replayed pcurve arrays.
Bind each prefix to its pcurve slot before applying another record grammar's
scalar mapping. Establish the named array's count extent and chart-coordinate
group boundaries before using its endpoint pairs.

**Conflict.** A replay reading and a fixed-value reading of `e5` disagree. The
named body `48 20 00 18 e5 48 20 00 46 13 1e b8 51 eb 85 1f 9e 1e b8 51 eb 85
1f 18` belongs to a straight edge of length 4.78 between two planar faces. In
the second face, endpoint B is `[4.78, 0]`. The replay reading gives endpoint
A `[0, 0]` and the chord length 4.78 that the plane chart preserves; a fixed
`e5 = [0, 1]` gives a chord of length 4.884. The positional rows
`2f 20 00 46 13 1e b8 51 eb 85 1f 18 e4 2f 20 00 18 9e 1e b8 51 eb 85 1f 18`
and `48 20 00 46 13 1e b8 51 eb 85 1f 18 e4 2f 20 00 46 13 1e b8 51 eb 85 1f
2f 30 00 18` of straight edges with constant second face coordinate likewise
need `e4` to replay the preceding zero, not to store one.

### SE-07. Additional model scalar-heap forms

**Question.** Which numeric images do the unresolved model-scale and bounding
fields of the `Model_L05P` and `Model_L05_PX` slot grammar use, and which width
and role do the `b7`, `da`, and `e4` bounding-field forms have?

**Known.** `creo_prt.md` §2.3 defines the owning model and unit-system heaps,
logical counts, physical widths, the eight-byte and seven-byte bounding-field
openers, two-value `e5` repetition, zero-slot model control, and following
`string_xar` boundary. The model-scale image is one slot and is independent of
a preceding repeat. A following named-record header is not a null entry. The
unit-system heap has its own ten-scalar lane. A table that contains a `b7` or
`da` field reaches its declared count at `string_xar` with a seven-byte or an
eight-byte width for that opener, so this boundary does not select the width.
A one-byte `e4` field also reaches the boundary, but the bounding lane does not
define it as a literal one or as a one-copy repeat.

**Need.** We must know the numeric reconstruction of each seven-byte and `41`
bounding image and of the model-scale image, the widths of `b7` and `da`, and
the role of `e4` before extending the model grammar. An absent width rule must
leave the table unresolved; generic scalar widths and values do not apply by
prefix alone.

**Note.** The former SE-08 variable-length `e5` question is tracked here.
The defined model-heap repetition rule does not settle additional heap forms
or scalar roles in other fields.

### SE-09. Remaining plane-envelope scalar forms

**Question.** Which complete encodings, numeric values, and state transitions
apply to plane envelopes without a complete admitted row rotation, and to
bounded named outline forms?

**Known.** `creo_prt.md` §3.4 "A complete positional plane row stores two scalar groups." defines the ten envelope slots, canonical terminal reference, twelve rotation and origin slots, positional first-instance wrapper, scalar widths, bounded repeats, rectangle-to-box check, and point-box placement. `creo_prt.md` §3.4 "Plane row bodies contain envelope/domain data" through `creo_prt.md` §3.4 "In the frame-bound held-coordinate outline form" define the standard stateful envelope scalars (with the angular-stream scalar production of §4.1.1 as fallback when that lane does not consume all ten slots, including constant-replacement heads and counted `e7` repeats), the complete literal fallback and four-unit domain compatibility production, the leading-compact and structural-prefix terminal scalar frames, the held-coordinate form, and the planar-envelope plane forms. Section 8.1 defines the bounded datum-outline
`73` and `bb` mappings to IEEE high words `3f e8` and `bf e8`. Those two
mappings do not define every scalar prefix or every envelope field.

**Need.** Establish each remaining field's complete owner, token width,
logical slot count, numeric high word, and transition state. Validate its
value against independently owned geometry or a controlled native output.
Resolve the meaning of `e4` in each bounded envelope lane before applying a
literal or repetition rule from another lane.

**Conflict.** A generic scalar reader accepting a prefix does not establish
that prefix's meaning in every plane-envelope field. Complete field
consumption, retained opaque bytes, and a numerically plausible value do not
by themselves prove the field's numeric interpretation.

**Note.** The settled `73`/`bb` rule remains in the specification. This
question retains the other scalar and envelope roles; it does not define a
replacement prefix map or a global `e4` repetition rule.

### SE-11. Unresolved `00 <tail2>` solver-body tail

**Question.** Which solver identity or state does the tail of the bounded `00 <tail2>` variable body retain?

**Known.** `creo_prt.md` §5 defines its exact width, independent value and guess lanes, and unresolved inline state. A complete enabled section graph can resolve a row value separately; equal short bodies do not establish equal numerical values across sections.

**Need.** Define the owned tail fields and their joins before assigning additional solver semantics or replacing the unresolved lane state.

### SE-12. Unresolved `01 <tail3>` solver-body tail

**Question.** Which solver identity or state does the tail of the bounded `01 <tail3>` variable body retain?

**Known.** `creo_prt.md` §5 defines its exact width, independent value and guess lanes, and unresolved inline state. A complete enabled section graph can resolve a row value separately; equal short bodies do not establish equal numerical values across sections.

**Need.** Define the owned tail fields and their joins before assigning additional solver semantics or replacing the unresolved lane state.

### SE-13. Unresolved `34 <tail2>` solver-body tail

**Question.** Which solver identity or state does the tail of the bounded `34 <tail2>` variable body retain?

**Known.** `creo_prt.md` §5 defines its exact width, independent value and guess lanes, and unresolved inline state. A complete enabled section graph can resolve a row value separately; equal short bodies do not establish equal numerical values across sections.

**Need.** Define the owned tail fields and their joins before assigning additional solver semantics or replacing the unresolved lane state.

### SE-14. Other principal unit selectors

**Question.** Which coordinate unit systems do unassigned compact selectors,
including `49`, `52`, and `53`, identify, and what complete model-local unit
records resolve a custom-system length reference?

**Known.** Selectors `50`, `51`, `54`, and `55` select CGS, mmNs, inLbmS, and
mmKs. CGS lengths scale by `10` and inch lengths by `25.4` to canonical
millimeters. A custom selector can reference a model-local system `_id`;
`a7 10` is the compact integer `10000`. The system's unit names and object
references are distinct from public API unit-enum ordinals. A configuration
option list does not define the integer serialization of its entries.

**Need.** We must resolve each active selector and its length definition before
converting coordinate lengths. Unassigned selectors and incomplete custom-unit
references must not select a scale from configuration-list order, a principal
display name, or an API-enum cast.

### SE-15. Additional small scalar forms in cylinder charts

**Question.** Which sign, exponent, and fill rules define `37` in bounded
cylinder envelopes and `33` in angular bounds and sample fields?

**Known.** `37` occupies one eight-byte slot in a ten-slot cylinder envelope.
`33` occupies one three-byte slot in a complete four-column sample frame.
The complete matrix and positive radius remain separate carrier operands.
The angular `1d` and `1e` productions are defined in §4.1.

**Need.** Obtain independent scalar aliases or corresponding complete chart
samples that distinguish the remaining sign, exponent, and fill readings at
scalar precision. Propagate rounding in the independent frame, radius, angle,
and origin operands through the chart reconstruction. Pin each selected reading
with a decoder-level positive control and a conflicting-reading refusal.

**Note.** The use of `33` for an envelope angular bound remains a hypothesis.
Model-space agreement can admit several tiny scalar images when
coordinate rounding exceeds their separation. An envelope containment check or
a rounded endpoint equality then leaves the scalar reading open. Cylinder
placements and sample frames depend on these operands.

### SE-30. One-byte `dim_array` values

**Question.** What value do the one-byte tokens `0d` and `0e` store in the
`value` and `bck_value` slots of a `dim_array` dimension element?

**Known.** `creo_prt.md` §6 "In a binary part, the `FullMData` or
`BasFullData` section" puts `value` in the frame-slot scalar lane of §9.1. Each of `0d` and
`0e` fills one slot: the `e3` that opens `tol_ptr` follows the second token.
The tokens occur in elements with `dim_type` 3 and 9.

**Need.** We must know the value to give those features their design
dimension.

### SE-31. Terminal `R` of a text real

**Question.** Does a terminal `R` in a type-2 scalar stand for the word that the
repeated nibble gives, or for that word rounded at the last nibble?

**Known.** `creo_prt.md` §1 "A terminal `R` instead repeats the last written
nibble" gives the repeated word. `3FB9R` is then `3FB9999999999999`, one unit in
the last place below the double nearest 0.1, which is `3FB999999999999A`.

**Need.** We must know the rule to read such a real to its last place. A model
that stores the same real in text form and in binary form shows it.

## 2. Curves and surfaces

### GS-01. Cone half-angle overrides

**Question.** What complete grammar, scalar roles, and placement apply to per-instance cone bodies outside the terminal positive-DICT, complete local-system, and complete planar-envelope productions?

**Known.** `creo_prt.md` §3.2 defines the terminal positive-DICT half-angle, the complete local-system operand whose angle need not terminate the row, and the planar-envelope distance/radial-bound construction. A lexical angle followed by `e3` does not select the local-system form without its complete preceding fields.

**Need.** Establish each remaining body's complete boundaries, scalar roles, and unique carrier construction before deriving its angle or placement. Resolve the value of a model-reference origin image before placing an apex with it. Agreement on an angle alone does not establish ownership or a frame.

### GS-02. Torus and sphere radius overrides

**Question.** What complete grammar and placement rule apply to a `geom_type = 26` body outside the tagged radius trailer, complete inline local-system plus radius pair, and terminal prototype-minor-radius replay forms?

**Known.** `creo_prt.md` §3.3 "A `srf_prim_ptr(torus)` prototype stores" through `creo_prt.md` §3.3 "In named `radius`, `radius1`, and `radius2` fields" define the recognized torus and sphere radius forms and their carrier invariants.

**Need.** Define the remaining body grammar and a unique placement witness before constructing a torus or sphere carrier from those forms. An agreeing inline radius pair does not resolve conflicting origin or direction readings.

### GS-06. Prototype-adjacent `tab_cyl` parameters

**Question.** What does each parameter control in a `tab_cyl` instance row whose directrix is not a four-point cubic?

**Known.** `creo_prt.md` §3.2 defines the complete row with a control-point directrix: its chart intervals, box corners, `local_sys`, and type-19, degree-three curve. It also defines the separate interpolation-point parameter production. A row with an interpolated `curve(spline)` directrix (`type = 12`) opens with the same ten envelope scalars. The roles of its later fields are not established. The four-point reader takes only `flip = 1`.

**Need.** Establish the remaining instance parameter roles and their ownership before deriving a surface chart or placement from a row with another directrix. Save a four-point row with a reversed directrix and compare its chart with the incident pcurves.

### GS-07. Ambiguous `tab_cyl` placement

**Question.** How does a replay-bound `tab_cyl` select its placement when its axis span matches neither directrix-coordinate range uniquely?

**Known.** A complete row with a control-point directrix states its `local_sys` and needs no selection rule. This item covers a replay whose row has the `00 0c 9a` frame. `creo_prt.md` §3.2 "A repeated `tab_cyl` cubic-curve replay has this structure:" defines the repeated cubic replay, the unique axis-span placement cases, and the paired short second-coordinate form. A span mismatch caused by the unpaired reading of a paired short token is not a placement ambiguity.

**Need.** Establish whether each remaining span mismatch has a scalar cause before a selection rule is defined, and place the surface in model space only through a unique chart.

### GS-08. Unresolved `fc 02` bodies

**Question.** Which scalar images or additional body productions resolve an `fc 02` body that does not satisfy the complete counted or complete short production?

**Known.** The complete counted production has eight endpoint slots in two face charts. The complete short production supplies one face path. An opaque body can contain an undefined scalar in a known production. Opacity alone does not prove another grammar.

**Need.** Resolve each remaining body through complete scalar ownership and chart roles before it supplies curve or endpoint geometry.

**Note.** UPDATE. The classification of bodies as counted, short, or opaque predates #425, which binds the source circle of a two-cap circular sweep table. Re-verify that classification against the current decoder before using it as coverage evidence.

### GS-09. Other `fc 05` variants

**Question.** What grammar does an `fc 05` body use when it does not satisfy the defined cap-circle production?

**Known.** `creo_prt.md` §4.2 "`fc 05` records store cap-circle control points in the order `A`, `B`, `t`, `C`, where `A` and" through `creo_prt.md` §4.2 "One `fc 05`" define complete point groups, scalar lanes, termination, cylinder binding, placement, and circle construction for cap-circle bodies.

**Need.** We must know the other grammar to construct or reject the curve correctly.

### GS-11. `fc 13` scalar signs and model-space charts

**Question.** How do the remaining undefined scalar images, signed coordinate branches, and native chart transforms define complete placed paths?

**Known.** The complete point-first and parameter-first productions associate one parameter with three coordinate roles. Their shortened terminal group completes the preceding parameter's sample. These roles do not prove a spatial control polyline, NURBS control poles, or a native-to-model transform. A radius identity alone does not select a signed branch. A path can retain unresolved branch signs, and the role proofs do not establish complete native model-space placements. No named nineteen-by-four array declaration establishes a universal interpretation of `13` as a sample count.

**Need.** Resolve the undefined images and derive each complete signed chart from native ownership before constructing placed geometry.

### GS-13. Incomplete counted pcurve bodies

**Question.** Which remaining scalar and enclosing-row forms resolve a counted two-chart body when exact `4N` scalar consumption cannot be established, and which first-coordinate prefixes of a counted body read differently from the two-chart lane?

**Known.** `creo_prt.md` defines `fc <count>` with four finite chart scalars per sample and no trailer, the signed `2d` and `46` readings, the signed first-coordinate lane, the legacy second-coordinate forms `4f`, `50`, and `57`, and the first-chart first-coordinate form `53`. Counted bodies also read constant replacements `00..=02` (including expanded angular selectors), grouped lattice forms 0..4, `a4` as `bf c0`, and exclude the seven-byte enclosing-row trailer `c0 xx yy c0 zz ww c0` from the `4N` scalar count; remaining undefined forms and enclosing-row trailers stay unresolved. Counts `4`, `7`, `8`, `9`, and `10` do not identify separate curve families. A unique complete counted body fixes a competing topology-suffix boundary without requiring the referenced face to be materialized.

**Need.** Define the missing scalar and enclosing-row productions before assigning values or selecting a suffix from incomplete or conflicting body readings.

**Note.** A row that only a complete count frames places its curve through its incident surface charts and carries no second placement witness. The curve lies on those charts and repeats any carrier placement error. `creo/geometry.count-framed-curve-carrier-unverified` reports each such curve. Which stored field of a count-framed row, or of its owner, fixes the curve placement independently of the incident charts?

### GS-34. Short axial selector envelopes

**Question.** Which field grammar reads a cylinder selector envelope that begins `18 4f <tail6>`?

**Known.** The second selector is one ordinary selector byte or a three-byte `00 XX YY` image. The axial values use the legacy two-chart second-coordinate forms `4f`, `50`, and `57`. The six outline coordinates are two XYZ corners, and a bare `18` is zero in each corner coordinate.

**Need.** Establish the Y coordinate lane, including the `41` form, and the join from the complete corners, axial bounds, local system and radius to one signed axis and origin. The decoded carriers must retain every vertex that adjacent carriers already establish.

**Conflict.** A neutral chart derived from a held-coordinate plane outline
does not establish the origin or reference direction of its native UV chart.
A plane chart beside a short axial cylinder can map a shared vertex off the cylinder ruling. The row between them then lacks a line that contains both endpoints, and its curve stays unsolved. Reading the envelope selects the ruling and removes other vertices that adjacent carriers establish.

### GS-15. Other bare curve-matrix declarations

**Question.** Which complete declarations supply matrix shapes to bare curve
parameter classes without a preceding shape in their owner/type scope, and
which numeric chart roles do those declarations assign?

**Known.** A complete named or counted four-column matrix supplies an exact
replay extent only within its physical array, owner, raw type, and parameter
class. Complete scalar-image widths and six-reference suffixes establish
field boundaries without establishing numeric signs or model placement.

**Need.** Resolve the owning declarations and numeric roles before extending
framing to another parameter class or constructing geometry from its fields.

### GS-16. Model-reference entity types and conic framing

**Question.** Which complete entity grammars own the unresolved positional
records after a conic declaration, and how do their types select carriers?

**Known.** Type 30 identifies a model-reference ellipse. A preceding conic-list
declaration does not identify a later row's type or grammar. The solid-entity
and sketch-entity type namespaces are distinct. An integer type alone does not
establish a parabola or hyperbola. Ellipse construction requires the complete
frame, coefficients, and endpoint invariants in `creo_prt.md` §8.5.

**Need.** Define each complete owned record production before assigning its
fields or carrier. Resolve positional schema references before the flip field
and the complete twelve-slot local system. Agreement of the center and radii
alone does not establish the frame or endpoints. Preserve unresolved rows
without inheriting a grammar from a preceding list declaration.

### GS-17. Other positional cylinders

**Question.** What model-space equation does each positional cylinder body outside the defined analytic and generated round-edge forms encode?

**Known.** `creo_prt.md` §3.2 "`srf_prim_ptr` records contain the surface prototype fields" through `creo_prt.md` §3.2 "Positional cylinder rows store cap-plane point data rather than a `local_sys` replay." define the recognized cylinder row families and their placement invariants, including the `11 10 13` placement-witnessed inline cylinder and generated type-24 round-edge endpoint bodies. The first directrix-coordinate positive DICT lattice covers prefixes `4b..a3`.

In the seven-scalar directrix-coordinate lane, the first scalar is positive. It
usually equals the axial corner span: example pairs include `1.7` and `1.7`,
and `0.74` and `0.7399999999999998`. It does not always equal that span: one
example has a first scalar of `1.78` and an axial corner span of `1.68`. Its
role is not known.

A fully framed cap-envelope body owned by a unique cylinder row and resolved
class 932 remains opaque. A bounded station/envelope and a radial suffix can
agree with stored circles without defining the chart direction, phase, or
initial control roles. The generic terminal-support frame does not establish
those roles. Incomplete centers remain unresolved; an absent center cannot be
replaced by an envelope midpoint. Raw body bytes retain the unsupported fields.

A second, independently placed chart can define an infinite line even when
the first chart remains opaque. Line agreement does not establish its finite
endpoints or a trim interval. A two-sample constant-angular path with one
zero axial station on a uniquely placed cylinder establishes its infinite
generator independently of the opaque cap chart.

In a pocket feature with mirrored end cylinders, the cap-adjacent rulings are
two-sample two-chart rows on the end cylinders. Their errors do not depend on
the cap chart. A ruling has the correct line when its end cylinder has the
correct placement. The two mirrored end cylinders also displace rulings that
have no cap face. A ruling endpoint has the correct position when its
end-cylinder coordinate is the literal `18`. The image
`41 c1 47 ae 14 7a e1 48` reads as 0.135 on the end cylinders whose decoded
axis is +z, but the endpoint is 0.135 below the top face. A literal zero axial station identifies the independently placed
end-cylinder base point. The nonzero axial images still require their own
field grammar and direction proof.

The selector-corner interval family reconstructs its unique axis line, radius,
and extent from two directrix parameters, two XYZ corners, and the selector
pair. Its split-selector and one-placeholder variants use the same equation.
The four-bound inline family selects either the positional row outline lane or
the signed first-directrix outline lane from its first outline token. Both
forms reconstruct a complete carrier from the inline local-system suffix.
Class-913 axial-interval corner bodies without a quadrant selector retain four
axis-line candidates. A unique maximum count of adjacent tangent support planes
selects the carrier; a tied or zero maximum does not.
Their common transverse span is a rolling-radius sample. In a
round-edge endpoint body, the unique pair of equal nonzero endpoint-coordinate
deltas supplies the perpendicular-round radius. In a class-913 generated-round
context, axial-interval and endpoint bodies do not fall through to scalar-frame
or terminal-suffix radius grammars. Outside that context, a byte-compatible
body does not establish endpoint ownership.

Class-913 generated round-edge replays carry a radius candidate in a bounded
`cr_flags_xar` positional record. Its `f2 f7 80 a0` opener, following
`01 f6` compact-field terminator, first `0x29` short-form scalar, and next
`f3 f7 80 97 e2` boundary are defined in `creo_prt.md` §3.2. The candidate
is used only with agreeing observed rolling-radius and placed-cylinder
witnesses; it does not by itself define the remaining carrier equation.

**Need.** We must know the equation to construct the cylinder carrier. Separate
independent carrier evidence from endpoint and topology authority before
recovering a curve adjacent to a withheld cap chart. Prove the complete chart
record, its owned coordinate lanes, and each promoted quantity. Do not restore
finite vertices from agreement of infinite carriers. Resolve the `4f <tail6>`
and `41 <tail7>` second-coordinate images in pcurve chart slots, the
end-cylinder axis sign, and the mirrored end-cylinder placement before
nonzero finite endpoints or complete cap charts are promoted.

### GS-37. Packed surface-row identifiers after an unclosed body

**Question.** Where does a positional `srf_array` row with a packed `c0..df XX YY` `geom_id` begin when it follows a row body without a row-close `e3`?

**Known.** `creo_prt.md` §3 defines the packed tier of `geom_id`, `feat_id`, and `next_geom_ptr`. The positional scan finds a row from its type byte and reads the identifier backwards. The decoder reads each payload twice: with the one- and two-byte tiers, and with the packed tier where it applies. In the packed reading, a positional packed `geom_id` lies inside a counted frame, starts at the frame start or after an `e3` byte, and no one- or two-byte identifier that ends at the same type byte starts at such a position. A packed field ends before the next frame label and before its namespace end, and its two value bytes hold no `e3` and start no named-record header. Such a header has a complete name and its null terminator; a packed value can end in `e0`. A positional `feat_id` whose packed reading is not followed by valid discriminators, and a named field or a positional `feat_id` or `next_geom_ptr` with no packed reading, take the one- or two-byte reading, which reads a lone `c0..ff` byte as its own value. The payload keeps the packed reading when, with every boundary type and with boundary types `00` and `06`, it keeps at least as many rows as the one- and two-byte reading in every counted frame and outside the frames. Otherwise the payload keeps the one- and two-byte reading, and a named datum plane reads its identifiers as reference identifiers. `geometry.surface-row-packed-reading` counts, per frame and outside the frames, the kept rows of the one- and two-byte reading that the packed reading replaces, and `geometry.surface-row-compact-reading` counts the kept rows of the packed reading that the one- and two-byte reading replaces.

**Need.** A row-body grammar that bounds every body, so that each row start is known before its identifier is read.

### GS-19. Unresolved cone origin-coordinate images

**Question.** Which owned scalar or model-reference grammar resolves the remaining cone origin-coordinate images and establishes their placement?

**Known.** `creo_prt.md` §3.2 defines the twelve-slot owner and the zero/reference/short origin production. Its last image is `origin[2]`, not a station parameter. The bounded `2f3400` value is source-length 20; the inch selector converts it to 508 mm. Independent apices constrain some `1b`/`34` instances to zero Z but supply no raw-only formula. For a raw origin `18`, `19c60fafbfd97304`, `2f3400`, interpreting the first two as independent generic numeric lanes gives X/Y values that disagree with the independent carrier. Complete seven-byte scalar owners also prohibit splitting their suffix bytes into another coordinate.

**Need.** Resolve the reference-backed origin through its complete native owner before admitting a placed cone. Preserve unresolved bytes and withhold dependent geometry. Do not map a prefix to zero from such instances or use a STEP fit as the runtime decoder.

### GS-21. Non-prismatic round radii

**Question.** Which class-913 instance fields encode round sets, their shape options, ordered governing-point radius entries, and radius-leg values or references?

**Known.** `creo_prt.md` §6 defines the per-set variable-round element contract and the resolved constant-radius forms. The named `data(subft_rndset)` definition retains chain, spine, point-set, and subset fields. Its point-set fields do not establish native instance station ownership. Unequal generated carrier radii define neither set boundaries nor a variable-radius law.

**Need.** A native instance with independently known element-tree values must establish set-array boundaries, the shape-option selector, radius-entry order, governing-point references, and the two leg grammars.

### GS-22. Remaining fillet spline forms and unvalidated instances

**Question.** Which complete grammars define `shrsrf_data` shared-reference fillets, binary `offset_type` values other than `0`, legacy ASCII `offset_type` values outside `{0, 1}`, `tan_cond` values outside `{0, 3, 4}`, and non-orthogonal or unvalidated fillet spline instances?

**Known.** `creo_prt.md` §3.2 defines the rolling-ball three-spline carrier equation (`pnt_spline`, `ctr_spline`, `tan_spline`, `par_v_0`, `par_v_1`) and decodes named `srf_prim_ptr(fillet_srf)` prototypes (`offset_type = 0` in binary layouts, `offset_type` in `{0, 1}` in legacy ASCII layouts) and positional type-41 (`0x29`) rows with `offset_type = 0` and `tan_cond` in `{0, 3, 4}` into NURBS carriers (`crates/cadmpeg-codec-creo/src/surface/fillet.rs`). Scalar tokens use `0x00..=0xdf`, the grouped lattice forms `0x19..=0x4a` of §9.1 (including form 3), `0xe4..=0xe7` repeat runs, `0xea`/`0xec`/`0xed`/`0xee`, `0xa4 -> 0xbfc0`, and optional `0xfc <n>` count overrides (inheriting `n` from the preceding `fillet_srf` instance when omitted). Validation requires strictly increasing matching station parameters, nonzero radial length, and unit tangents perpendicular to the radial vectors. `shrsrf_data` shared-reference targets, binary nonzero `offset_type`, legacy ASCII `offset_type` outside `{0, 1}`, and other `tan_cond` values remain unresolved.

**Need.** Obtain controlled asymmetric examples for `shrsrf_data`, unresolved `offset_type` values, and `tan_cond` outside `{0, 3, 4}` to establish their complete field framing, reference target ownership, and carrier equations.

### GS-23. Round carrier ownership and generated-entry extents

**Question.** Which complete native fields establish carrier/sense inheritance for a row-unresolved generated face, and which body grammar bounds the final plain generated-entity entry?

**Known.** `creo_prt.md` §6 defines complete generated-result identities through unique, same-owner surface rows across all owned tables. Current face-side identity and independent B-rep admission are separate joins. For a bounded round, the rule reproduces the complete nine-member result roster. This does not establish the general rowless-cylinder carrier claim or the final plain-entry grammar.

**Need.** Obtain complete source-owned rowless carrier/sense discriminators and plain-entry field consumption or a positively owned enclosing boundary. Keep the final plain-entry extent unresolved where it overlaps the header of a candidate following table. A raw `f2 f7` search, a fixed byte subtraction, or table adjacency is not a boundary or carrier proof. Historical topology/census counts and inactive-item selection remain separate from this verified result-identity rule.

### GS-24. Additional bend and wall productions

**Question.** Which bounded scalar and placement productions define bend
carriers and wall charts outside the complete rotations and envelopes in
`creo_prt.md` §3.2 and §3.4?

**Known.** Signed-basis bend compounds define complete quarter-turn and
positive-lower-bound envelopes. Bounded cylinder rotations include
transverse-direction roundoff as defined in `creo_prt.md` §3.2. Complete
angular-stream plane rotations supply row-major wall charts and finite signed
origins. The frame, radius,
parameter bounds, and XYZ extrema have separate stored fields. Other
positional cylinder, plane-envelope, and local-system bodies retain their
bounded scalar tokens and opaque spans.

**Need.** Establish complete field boundaries, direction and origin scalar
productions, and independent paired chart witnesses for each additional
carrier. Reconcile every stored parameter interval with its frame and XYZ
extrema.

**Conflict.** More than one sign assignment for an angular rotation can
reproduce the same envelope. Those assignments need an independent chart
witness to select a frame.

### GS-39. Curve-row extended linkage link values

**Question.** What integer values do the extended curve-row `<compact-link>` forms `ea XX YY ZZ` (4 bytes) and `eb XX YY ZZ WW` (5 bytes) encode?

**Known.** `creo_prt.md` §2.1 and §4.1 record the extended link forms and their lengths. The packed `c0..df XX YY` form has value `((head - 0xc0) << 16) | (XX << 8) | YY`. The linkage check validates only the extent of each link and keeps its value as an opaque linkage identifier. The payload byte order of `ea` and `eb` is not established in this lane; the little-endian `ea XX YY ZZ` rule in §5 applies to solver integer fields, not here.

**Need.** An owner-qualified consumer of the curve-row linkage identifiers before their values can join records.

### GS-25. Post-frame linkage identity

**Question.** Which namespace and owner does the canonical reference after a
closed positional compact plane frame identify?

**Known.** `creo_prt.md` §3.4 defines the complete frame followed by
`e1 f7 <nonzero-canonical-reference>`. The frame and reference have separate
byte extents. The native body retains both extents.

**Need.** Establish the referenced namespace and an owner-qualified target
before this linkage supplies a semantic identity join.

### GS-26. Curve carriers between coplanar face charts

**Question.** Which complete curve-body and chart productions place a
boundary shared by coplanar faces when its saved curve remains opaque and no
straight face path joins two solved endpoints?

**Known.** The topology binds the curve to both face identities and to its
endpoint vertices. Each plane carrier supplies a model-space plane.
The native record retains the complete curve body and both chart references.
`creo_prt.md` §3.4 "When both face references resolve to placed planes that
define one plane" places the edge from its two solved endpoints and one straight
face path.

**Need.** Resolve the complete saved curve and its chart coordinates through
independent interior witnesses. Prove the model-space boundary between the
stored endpoints before assigning its curve carrier or pcurves.

### GS-30. Spatial circular-sweep fillet construction

**Question.** Which bounded nested `fillet_srf` spline records define the circular section,
spatial center curve, moving frame, and surface parameters of a swept tube?

**Known.** The named body retains `type`, `flip`, `tan_cond`, `i_pnts`,
`params`, `ctr_spline`, `tan_spline`, and parameter-bound fields. Its paired
positional rows retain angular envelopes and model-space outlines. The plane
charts use oblique local systems. The decoder retains the native bodies and
attributes missing carriers to their source faces. The two
end-cap plane frames stored beside such a tube are complete orthonormal
rotations with every column oblique to every model axis. The stored bytes do
not select which column is the plane normal. The
decoder defines no analytic carrier for the tube and does not infer one from
the end frames.

**Need.** Establish each pointer and positional-body extent, the complete spline and
moving-frame construction, the plane charts, the parameter reparametrization,
and independent paired-boundary constraints. The end-cap frames additionally
use the three-byte tiny scalar `1b X Y` and the eight-byte `41` scalar inside a
named or positional `local_sys`; no decoder lane admits them, and the sign of
the `41` form is fixed only by requiring an orthonormal frame.


### GS-31. Independent angular chart construction

**Question.** Which bounded fields establish an angular path's model-space
chart independently of its companion chart?

**Known.** Complete angular arrays define finite coordinate pairs in two
incident-face charts. Their model-space constraints require complete chart
frames, pointwise agreement, and directed endpoint bindings consistent with
every admitted incident analytic carrier. A geometric support carrier can exist while
its source parameter frame remains unresolved. The decoder attributes each
unadmitted angular pair to its curve and byte position.

**Need.** Establish the chart origin, scale, orientation, and parameter map
from bounded source fields and independent carrier or vertex constraints.

### GS-32. Other extrusion-family side-row carriers

**Question.** Which complete profile, direction, and chart production defines a
`0x2a` side row outside the `tab_cyl` and `ruled_srf` line/arc forms?

**Known.** A linear-extrusion `tab_cyl` row stores a directrix frame with marker
`00 0c 9a`. A `0x2c` row can instead store a `local_sys` and a four-point
cubic directrix, which `creo_prt.md` §3.2 defines. A positional or first labelled `ruled_srf` row stores a twelve-slot
`local_sys`, a finite `height`, and two rail records. A rail is an
`arc_z` (`type = 15`) or a `line`; at least one is an `arc_z`. A line stores
`id`, `gen_info`, signed `flip`, and two endpoints. The ruled chart joins equal
fractions of the rail traversals; constant-`u` paths are straight rulings and
paths at `v = 0` or `v = 1` are rails. Other `0x2a` surface
rows retain their family discriminator, feature owner, successor, and bounded
positional body. Incident curve headers connect the side-face uses to placed
planar caps and adjacent side-face uses. The cap frames and face references
establish the incident face graph.

**Need.** Save ruled faces with two straight rails, an arc and a spline, and two
splines. Change one rail's direction and parameter interval at a time. Compare
the complete labelled row, positional replays, and edge chart paths. For an arc
rail with opposite endpoints, change a nonzero start angle and compare the
stored upper bound with the absolute end angle and the sweep.

**Note.** The nonzero-`t0`, upper-bound-token-`11` reading assumes
`t1 = t0 + pi` when the stored absolute bound contradicts the endpoints. It
charges `creo/geometry.ruled-arc-end-bound-assumed` only on that path.

### GS-27. Additional revolution chart productions

**Question.** Which enclosing record and coordinate-slot roles select angular
lanes outside the complete endpoint, legacy sampled, and angular sampled
productions?

**Known.** `creo_prt.md` §4.1 defines the complete eight-slot floating endpoint
production, the legacy sampled first-coordinate `32` lane, and the complete
angular sampled stream. Each selected production supplies its scalar mapping
and exact field extent.

**Need.** Establish the enclosing record selector, slot roles, and complete
field boundary for additional angular chart productions.

### GS-33. Low-byte endpoint literals in paired planar charts

**Question.** Which complete endpoint production owns the signed floating
literals beside low-byte literal replacements in paired planar charts?

**Known.** The angular stream defines `00 <literal> <low>` replacements.
Complete planar wall frames supply independent chart coordinates. Some
endpoint bodies contain eight scalar candidates and a full-width `41`
literal. The source retains the complete body and both chart references.

**Need.** Establish the signed literal lane through independent paired bytes
and complete chart images. Bind that lane to its bounded endpoint production
before it supplies boundary geometry.

### GS-35. Other cylinder intersection carriers

**Question.** Which source fields select and parameterize cylinder
intersection branches outside the defined tangent, equal-radius, and paired
sample carriers?

**Known.** `creo_prt.md` §3.4 defines the bounded rational quartic selected
by paired chart samples and edge endpoints for perpendicular cylinders whose
axis separation equals the difference of their radii. It also defines the
elliptic arc for equal-radius cylinders with intersecting, nonparallel axes,
selected by paired chart samples or bounded cylinder domains, and the sampled
clamped cubic B-spline carrier for other nonparallel, non-tangent cylinder
pairs selected by paired chart samples with one monotone angle branch about
the smaller-radius cylinder or either equal-radius cylinder and solved edge
endpoints. A first or last sample whose chart images differ uses the solved
edge endpoint matched by one chart image.

**Need.** Establish complete carrier and branch selection for cylinder
intersections without a complete paired chart sample path and solved endpoints,
such as unequal-radius pairs selected only by bounded parameter envelopes, and
for tangent or parallel axis cases outside the defined rules.

### GS-36. Other cone boundary carriers

**Question.** Which bounded native chart paths select cone boundary carriers
outside the paired constant-angle generator case?

**Known.** `creo_prt.md` §3.4 defines the straight generator selected by
unique constant-angle paths on both incident cone charts and agreeing solved
vertices and midpoints. It also defines the sampled clamped cubic B-spline
carrier for a parallel-axis circular cylinder and cone pair selected by a
complete paired chart sample path with monotone cylinder angles and solved
edge endpoints, and for a placed NURBS or analytic face pair (with plane,
cylinder, circular cone, sphere, or torus residual surfaces) with a complete
two-chart sample path, one monotone face parameter, and solved edge endpoints.
The general carrier includes nonparallel cone and cylinder pairs and fillet
boundary curves.

**Need.** Establish carrier and branch selection for cone chart paths and face
pairs without a complete paired sample path, a monotone face parameter, or
solved edge endpoints.

### GS-38. Remaining type-26 positional row forms

**Question.** Which local-system and radius grammar follows the
envelope-closing `e3` of a type-26 positional row that the inline-carrier form,
the local-system-suffix form, and the placement-complete positional
torus/sphere form all reject?

**Known.** `creo_prt.md` §3.3 places a type-26 positional row through the
inline-carrier form, the placement-complete positional torus/sphere form, and
the local-system-suffix fallback (`decode_positional_torus_frame`,
`crates/cadmpeg-codec-creo/src/surface.rs`). A row whose
envelope-closing `e3` is followed by the general orthonormal rotation matrix of
§3.3 and the two radius slots is admitted when the matrix columns form a
right-handed unit frame and the radius slots consume the body. The
placement-complete form matches a unique envelope-closing `e3` followed by a
twelve-slot local system (positive DICT prefixes `4b..59`, `19`/`32`/`41`
sub-unit forms, surface-row tiny literals, first-coordinate lane, then
positional row lane) and two terminal radius slots in the type-26 radius-slot
lane (`0d` for `0.25`, `2d <tail7>` for `40 <tail7>`). It accepts
`major_radius >= 0.0` (sphere when `0`, torus when positive) and
`minor_radius > 0.0`, and takes precedence over the unverified suffix fallback.

The complete row in §3.2 reads its envelope, local system, and both radii
with one scalar lane. It precedes the partial forms above. A complete row
with a shortened extent uses the assumption in GS-4066.

**Need.** Type-26 positional rows that the complete row and all three partial forms reject, with
independently known center, axis, and radii.

### GS-5205. Spline extent inheritance

**Question.** Which stored declaration determines an omitted spline array extent?

**Known.** A complete type-40 row has tangent conditions `00 e4` and six arrays:
`i_points`, `end_u_tangts`, `end_v_tangts`, `end_uv_deriv`, `u_params`, and
`v_params`. Positional arrays can state `fc <count_ci>` for vectors or
`f8 <count_ci>` for parameters. The grid cardinalities are `U * V`, `2 * V`,
`2 * U`, `4`, `U`, and `V`. The reader assumes an omitted extent comes from
the preceding complete spline row in the counted frame and charges
`creo/geometry.spline-row-extents-assumed`. The complete reader handles `e7`
repeat counts in `1..127`; longer repeat-count encodings remain unread by this
grammar.

**Need.** Save two splines, then change each parameter count separately.
Compare the named arrays and following positional arrays before and after
each change, including a repeat run longer than 127 scalars.

### GS-4066. Shortened extent in a complete revolved row

**Question.** Which stored field defines the shortening of one model-space
extent in a complete cone, torus, or sphere row?

**Known.** The complete row stores ten envelope scalars, a right-handed
local system, and the family suffix. Five stored extrema can equal the extrema
of its parameter rectangle while the sixth lies strictly inside. A cone can
have several such extents across its axis. The stored
frame and radii or angle remain complete. The assumption in §3.2 retains this
carrier and charges `geometry.revolved-row-extent-assumed`.

**Need.** Save one revolved face before and after a trim that shortens one
extent. Keep its carrier and parameter rectangle fixed. Compare the envelope,
contour chain, frame, and suffix to identify the owner of the shortening.

### GS-4065. Undefined scalar lead bytes in named surface-prototype fields

**Question.** Which scalar forms and numeric values correspond to the undefined
lead bytes that occur in named `fillet_srf`, `torus`, `plane`, and `splsrf`
prototype fields?

**Known.** Named surface-prototype scalar fields retain their bounded payload
opaque when a slot starts with a byte that the field's scalar lane does not
define (`geometry.surface-prototype-field-retained`). Twelve-slot `local_sys`
bodies and six-slot `end_tangts` bodies that use the §9.1 `frame_scalar`
grouped lattice (`0x19..=0x4a`, `0x4b..=0xdf`, `0xa4`, `0x0f`/`0x10`/`0x18`,
and `0xe4..=0xe6` repeat runs) are now decoded when they consume the declared
slots (and, for `local_sys`, form a strictly right-handed orthonormal upper
3×3 matrix). That covers `0x19`, `0x1b`, `0x32`, `0x3b`, `0x4a`, and `0x4f`,
`0x53`, `0x58` when un-truncated; `splsrf` `i_points`, `end_u_tangts`,
`end_v_tangts`, `end_uv_deriv`, `u_params`, and `v_params` (and positional
`splsrf` prototype replays) now use the §9.1 `frame_scalar` lane with
`0xe4..=0xe6` repeats and `0x00 <constant_tag> <low_byte>` constant overrides
(including `0x0b` = `0.06` and `0x12` = π/2), and `u_params`/`v_params` accept
trailing `f1 f7 <nonzero_ref>` block closes. Named `envlp` fields now accept
`0x0d` (`0.25`) and bound their declared slot count so `0xe3` mantissa bytes
inside a complete scalar token (for example `0xd7`) do not truncate the field.
Remaining open cases include `end_tangts` payloads truncated before the sixth
complete scalar slot. Lead byte `0x52` in
named `local_sys` bodies is the seven-byte positive dictionary form with high
bytes `0x3fc4`, matching `positive_dict_head(0x52)`, and `[0x18, 0xe5, 0x0f]`
at slot five fills the remaining four matrix slots with `[0, 0, 0, 1]`.

**Need.** Controlled saves that produce each lead byte in the named field with
an independently known tangent, frame entry, or knot value, compared byte for
byte against the admitted scalar lanes in `creo_prt.md` §3.

### GS-4065A. Angular wall-frame, endpoint-literal, and rotation-cylinder envelope mismatches

**Question.** Which complete scalar productions and sign rules resolve angular
plane local systems, full-width subunit literals in angular endpoint bodies,
and signed rotation-cylinder frames whose decoded frame conflicts with the
stored envelope?

**Known.** Three angular-frame lanes leave source bytes native:
- Plane local systems selected for the angular rotation-field production fail
  complete field admission (`geometry.plane-angular-frame-unresolved`).
- Angular endpoint bodies contain full-width subunit literals whose signed
  ownership is unresolved (`geometry.angular-endpoint-literal-unresolved`).
- Rotation-cylinder records can have a frame and radius whose patch conflicts
  with the stored bounded envelope (`geometry.cylinder-rotation-envelope-unresolved`).
  The complete-row production resolves rows whose per-layout scalar lanes
  misread the frame. One-point outlines remain the subject of GS-4065E.

**Need.** Controlled saves varying only the plane orientation, endpoint angle,
or cylinder axis sign and comparing the local-system slots, endpoint scalar
bytes, and bounded envelope values.

### GS-4065B. Revolution carrier rotation fields and boundary circle intervals

**Question.** Which stored fields supply an agreeing revolution rotation frame,
positive radius, and bounded envelope for unresolved cylinder rows, and which
fields select a unique circle parameter interval on a revolution face?

**Known.** Unresolved cylinder rows fail the agreeing rotation-field,
positive-radius, and bounded-envelope gate
(`geometry.revolution-carrier-unresolved`), leaving their source records
native. The complete-row production reads the limits, outline, frame, origin,
and radius in one scalar lane. Unread cylinder tokens remain in GS-4065F.
On revolution faces, boundary curves can have no unique circle interval
inside the stored revolution domains
(`geometry.revolution-boundary-interval-unresolved`).

**Need.** Controlled partial-revolution saves varying the start angle, sweep
angle, and axis orientation separately, comparing the cylinder rotation field,
domain bounds, and boundary-curve records.

### GS-4065C. Hole circle-interval and generator carrier records

**Question.** Which stored fields bind a hole boundary curve to an owned
plane/sample pair or ordered circle parameter interval?

**Known.** Class-911 `type = 0` hole curves between a plane and a same-feature
cylinder or circular cone resolve their oriented circle parameter interval from
complete paired two-chart samples (`creo_prt.md` §5). Other hole curve rows
without an owned plane/cylinder or plane/cone sample pair or ordered circle
interval remain native (`geometry.hole-circle-interval-unresolved`), and hole
generators without a complete carrier record remain unresolved
(`geometry.hole-generator-unresolved`).

A complete ordered conic path can state its arc through linear stored-sample
agreement even when its rounded interior point fails an implicit conic
equation tolerance. With one admitted chart, selection from that chart alone
is an assumption (`geometry.conic-interval-single-chart`). An unselected open
conic interval is named once; its incident faces retain their admission.

**Need.** Controlled drilled-hole saves varying the entry plane, hole depth,
and circle start angle separately, comparing the hole curve rows and their
owned plane references. Include an unchanged complete chart while the other
face carrier changes between admitted and unread forms to test the
single-chart arc assumption.

### GS-4065D. Positional `MdlRefInfo` ellipse flip prefix

**Question.** Which grammar reads a positional ellipse `flip` prefix in
`MdlRefInfo` when the bytes do not form a complete compact integer?

**Known.** `crates/cadmpeg-codec-creo/src/container.rs:2760-2767` scans
`MdlRefInfo` for positional conic records. When an ellipse record carries a
`flip` prefix outside the compact-integer encoding, the decoder retains the
entire `MdlRefInfo` section opaque (`reference.conic-prefix-unresolved`) and
transfers no reference ellipses from it.

**Need.** Save a model containing an elliptical reference curve with its flip
state reversed between saves, and compare the bytes immediately preceding the
ellipse frame in `MdlRefInfo`.

### GS-4065E. One-point cylinder outlines

**Question.** What does a cylinder outline whose two XYZ corners are equal store?

**Known.** `creo_prt.md` §3.2 "A cylinder row of the model surface arrays also"
reads the ten envelope slots and the following frame and radius in one scalar
lane. Two identical corners state no patch extent. A half-turn row admits its
stored frame and radius under the
`geometry.cylinder-point-outline-assumed` assumption. The point can lie off
the cylinder axis and off the cylinder. Other one-point rows store angular
spans of pi/4 or pi/8; their frames have no outline confirmation.

**Need.** Save a drilled hole with its hidden construction rows. Change the
hole diameter, entry plane, depth, and angular span separately. Compare each
one-point outline with the visible bore outline and the boundary charts.

### GS-4065F. Unread tokens in complete cylinder rows

**Question.** Which values do the remaining scalar forms store in complete
cylinder rows?

**Known.** `creo_prt.md` §3.2 "A cylinder row of the model surface arrays also"
defines one scalar lane for limits, outline, frame, origin, and radius. Tokens
`07`, `09`, `0a`, `0c`, `17`, `ee`, and the fourth form of each grouped lattice
have no reading in this production. A repeat stays within its enclosing slot
run. Other scalar lanes assign values to some of these prefixes; the cylinder
lane has no independent confirmation of those values.

**Need.** Save one cylinder with a known radius, origin, and tilted axis.
Change one component at a time until each unread form occurs. Compare the
complete scalar images and patch outlines between saves.

## 3. Section solving and feature placement

**Note.** The extended `order_table.rg_ref_id` form is defined only for its
null `f6` slot. Need the referenced namespace, owner, and non-null value
grammar before transferring a non-null operand. Need saves of one model from
several releases and a complete ownership and replay comparison to explain how
its generated-entity and affected-geometry replay counts change between
releases. Equal neutral
feature definitions do not establish completeness of those native tables.

### SP-01. Nonlinear simultaneous equations

**Question.** How must a nonlinear curve-equation `SOLVE` block be solved?

**Known.** `creo_prt.md` §8.3 "`SOLVE` opens a simultaneous-equation block and `FOR` followed by one or more" defines the block framing. The decoder solves complete, dimensionally valid affine systems and smooth numeric nonlinear systems when one finite full-rank root is established, and retains other blocks.

**Need.** Obtain saved programs with regenerated numeric or geometry witnesses for non-smooth, piecewise, and discrete forms that do not reduce affinely. Vary preceding unknown values, equation order, and `FOR` variable order. The witnesses must distinguish the selected root or branch from nearest-seed and fixed-order rules.

**Conflict.** A simultaneous system can have more than one mathematical result set. The returned set does not by itself identify the initialization or branch rule.

**Note.** Preserve an unsolved block and invalidate its preceding unknown values until the complete source semantics supplies a unique transfer.

### SP-03. Typed section-plane identity and pointer ownership

**Question.** What complete typed pointer grammar and representation preserve a
section's direct model-plane identity independently of its owner and placement?

**Known.** A positional `gsec3d_ptr` stores its outer plane after the complete
owner, first-chain, and quilt fields. Inline chain data and a pointer's class
reference do not supply that plane ID. Several independently bounded residual
sections can join one typed nonvisible model-plane row despite zero or four
complete generated-datum tables. Their incomplete plane parameters and absent
saved location leave placement unresolved. A same-integer non-plane row and
multiple typed-plane candidates do not define a unique binding.

**Need.** Establish complete inline and class-qualified pointer ownership before
reading their outer fields. Preserve a unique typed model-item identity in an
explicit representation without choosing a table owner, inferring an origin,
or converting that identity into a placement frame. A partial pointer parse
must not resume at a plausible interior integer.

### SP-04. Other relation equations

**Note.** The relation discriminator is not a universal equation opcode. Type
`9` can join distinct incidence kinds; type `12` can join two endpoint
tangencies. Type `22` can refer to a point whose carrier is supplied only by the
incidence join. Types `25` and `38` do not acquire the type-14 radius equation
from similar operand vectors. A type-26 mixed real operand does not establish
the full bounded-curve equation. Unresolved rows retain their raw body and
source identity.

**Question.** What complete operand roles and private scalar equations apply to
relation types `9`, `10`, `12`, `13`, `21`, `22`, `25`, `26`, `38`, and other
unassigned types when no complete incidence interpretation supplies a neutral
constraint?

**Known.** `creo_prt.md` §5 "Build the B-rep half-edge graph from the `crv_array` suffixes. A single-loop face has an outer" through `creo_prt.md` §5 "A positive-ratio elliptical cone uses local frame coordinates" define the recognized linear, radius, incidence, and entity-geometry relations. Complete `eqtn_arr` function-0, function-2, function-3, and function-35 rows define radial endpoint, scalar equality, unsigned coordinate distance, radius binding, and point-on-line equations when their positional row grammars are complete.
The supported type-six relation form has sign `1`,
`a=[first_point,second_point,0,1]`, `b=[center_point,0,0,0]`, and a complete
four-slot `c` selector; it binds a complete linear dimension to the unique arc
with the matching endpoint pair, center, and radius dimension index. Type four
produces a diameter constraint; the other linear dimension types produce a
radius constraint. An incomplete or ambiguous form remains native.
Function-13 rows with two type-2 point ordinates and a zero type-7 auxiliary
row define a same-coordinate equation.
Function-33 rows with four type-1/type-2 coordinate pairs identifying two
endpoint pairs and a zero type-7 auxiliary row define equality of the two
squared endpoint-pair lengths.
Function-6 rows with two complete type-1/type-2 point pairs and a type-3
scalar define their positive Euclidean distance.
Function-42 rows define the arithmetic-mean relation between two same-axis
point coordinates and a type-6 scalar. Function-31 rows bind one type-1/type-2
point pair to two type-6 coordinate scalars. Function-43 rows define the
eight-slot axis-distance form with two point pairs, two type-4-or-type-5
auxiliary rows, a type-0 distance row, and a type-5 auxiliary row. The
non-negative type-0 value transfers when it agrees with exactly one absolute
coordinate difference; a missing value transfers only when exactly one
coordinate difference is non-zero. Function-16 direct rows with two type-4
angle rows, a type-0 result row, and a zero type-5 selector transfer the
non-negative first-minus-second angle difference when it is at most π; a
missing result transfers from the two finite angles. Other function-16 forms
and other function-43 forms remain native. Function-10 seven-slot rows with
same-type selected coordinates for two distinct points and a target, opposite
type coordinates for the two reference points, and zero type-7 auxiliaries
transfer the target's missing opposite ordinate to the shared reference
ordinate when the selected ordinates differ and all other point identities and
coordinates are complete and unambiguous. Other function-10 forms remain
native.

**Need.** Each equation, to solve the section geometry. For distance
dimensions: save one with no `dim_ref` item, then one with two non-null
reference items. Change only the measured entity and compare `dim_ref`,
saved-section identifiers, `order_table`, and relation operands. The one-item
sense-4 form binds through the saved entity and order table; the no-reference
and two-item forms still need their complete binding rule.

### SP-05. Type-1 direction selectors

**Question.** How does the complete `b`, `c`, and `sign` selector tuple choose the rays and their order for a type-1 angular relation?

**Known.** The relation retains its operand vectors, complete raw body, selector, and selected angular dimension separately. The line operands bind through the section order table. A scalar projection of `c` does not establish its direction semantics.

**Need.** Obtain regenerated section saves with fixed ordered line entities and endpoint order. Change only the dimension label sector, then reverse each line independently. Retain the ordered dimension references, point types, label location, and value from the section API. Compare the complete source tuple for each save.

**Conflict.** The angular magnitude and the stored `sign` do not establish the selected rays or a direction convention. A rule for labelled legacy sections does not establish the binary selector codebook.

**Note.** Retain the complete selector tuple. Transfer a directed target constraint only when its ray and direction semantics are independently resolved.

### SP-06. Other type-35 operands

**Question.** What independent family proof distinguishes a point entity from
a circular carrier when one solver-only identity has both sense-zero and
sense-four point-on-object roles?

**Known.** Section-entity identifiers and relation identifiers occupy separate
namespaces. An identity absent from the complete segment table remains scoped
to its sketch. A unique unary type-one or type-two incidence proves a line
independently of activity. In a type-35 incidence, that line can be the
sense-zero midpoint target while sense four on a centered construction line
selects the point locus. The type-35 role does not prove the missing entity is
a point. Mixed sense-zero and sense-four incidence roles do not by themselves
establish a unique point-versus-circular carrier family.

**Need.** Establish the referent family independently. A centered line's point
locus also needs a compatible center representation. A resolved line does not
accept `Center`; a native line can retain that symbolic locus without numerical
coordinates. Neither case permits an endpoint substitution or an invented point.

### SP-07. Non-coordinate full-width solver roles

**Question.** What numerical or solver role does a complete `ed <tail8>` image have in a variable outside coordinate types `1` and `2`?

**Known.** `creo_prt.md` §5 "Within each" defines the complete nine-byte full-width image. Coordinate types `1` and `2` decode its finite binary64 payload; other variable types retain an opaque scalar role.

**Need.** Define the complete owning field and variable-type contracts before numerically admitting an opaque full-width variable or assigning solver state to it.

### SP-08. Other `local_sys` owners

**Question.** What geometric role does a feature-definition `local_sys` frame
have when it is neither the placement-record frame nor the section-location
frame?

**Known.** `creo_prt.md` §6 "Feature-definition `local_sys f9 04 03` and
`transf f9 04 03` bodies use the" defines the twelve-slot feature frame, the
placement-record frame, and the section-location frame. A frame that follows a
saved section result and precedes `entities_to_hide` does not define the
section plane.

**Note.** A complete section-location field is bounded by `rigid_data` or
by the `entities_to_hide` array followed by `rigid_data`. Named and nameless
compact section frames also admit the four positional successor fields.
Named placement-array transforms and the section-location field have separate
owners. A complete array without a type-20 row does not refuse the section
frame. The one type-20 row of a positional or labelled array moves the section
location, and the placement record of the same feature must confirm the result.

**Need.** Identify the enclosing record of each such frame before a consumer
uses it.

### SP-09. Multiple `transf` frames

**Question.** Which owner-specific role distinguishes complete `transf` frames if one bounded feature definition contains more than one?

**Known.** `creo_prt.md` §6 "Feature-definition `local_sys f9 04 03` and `transf f9 04 03` bodies use the" defines the twelve-slot body. A frame belongs to its bounded source definition and nested owner. A field with the same name outside that definition is not a competing frame.

**Need.** Obtain a definition that contains multiple complete transforms with independently identified owners and geometric results. Distinguish those roles before selecting a section-to-model transform.

**Note.** An absent, incomplete, or ambiguous owner-specific transform does not permit a file-wide lookup or selection by field order.

### SP-10. Selection within one frame owner

**Question.** If one parsed owning object contains multiple complete frames of
one kind, what instance identity, index, or selector distinguishes the field
required by its consumer?

**Known.** Complete `local_sys` and `transf` fields under different owners do
not form one selection array. The placement record, each transformation-array
entry, and the section saved-result retain separate owner/kind identities.
Order, equality, or completeness across owners cannot establish a section
location frame. A uniquely owned section frame is independent of unrelated
feature-placement and generated-carrier evidence.

**Need.** We must establish an actual within-owner multiple-frame grammar
before selecting one such instance. Missing, incomplete, or ambiguous evidence
in the required owner must remain unresolved; a complete sibling object is not
a fallback.

### SP-11. `relat_ptr` operand-vector roles

**Question.** Which remaining type-specific tuple shapes and selectors have transferable reference or scalar roles? Which field names the dimension of a type-five or type-six radius relation?

**Known.** The three tuples use relation-type-specific namespaces. Point keys, order-table internal identifiers, radius keys, selectors, nulls, and scalar coefficients are distinct roles. Complete source tuples remain native data. Only independently joined slots supply object references; joined `skamp_ptr` items supply entity and sense operands separately. The arc's radius key, read as a `dimtab_ptr` ordinal, does not name the dimension of a type-five or type-six relation: in one corpus section the dimension at that ordinal stores 2.116, while the type-14 relation on the same radius key and the solved trim arc both state 6.852. A type-zero relation with sign zero states an equality and names no dimension, with every operand-vector form.

**Need.** Obtain complete tuple productions with independently bounded point, order, radius, and incidence joins for each unresolved shape. Preserve scalar coefficients and selector values without treating them as object indices. For radius relations, save one arc with a driving radius dimension, then change only the radius value and then only the dimension order, and compare `dimtab_ptr`, the relation tuples, and the `var_arr` radius rows.

**Note.** A tuple position or integer value alone does not establish a namespace. Identical tuple shapes under different relation types do not inherit each other's semantics.

### SP-12. Full-width non-coordinate variable roles

**Question.** Which independently owned scalar roles assign numeric semantics to full-width `var_arr` images outside point-coordinate types `1` and `2`?

**Known.** `creo_prt.md` §5 defines complete nine-byte framing and numeric coordinate roles. Other full-width variable fields retain their exact images as opaque values. A finite IEEE reconstruction alone does not establish a numeric role. Opaque values do not select dimensions or receive equation-derived replacements. Point keys, radius keys, variable ordinals, dimension selectors, and external identifiers remain distinct namespaces.

**Need.** Obtain complete source productions and independent saved-value or authored-property joins for each remaining variable role. Preserve physical framing and source values while those semantics remain unresolved.

### SP-14. Unary point incidence

**Question.** What independent geometric meaning applies to a unary type-one
or type-two sense-zero incidence on a type-5 `segtab` point when `verhor` is
absent or conflicts and no complete type-fourteen symmetry-axis role exists?

**Known.** A unary orientation incidence and agreeing point `verhor` can
persist without type-fourteen axis use. Such records retain the point and two
separate native constraints. A degenerate symmetry axis instead requires its
complete agreeing orientation and type-fourteen conjunction. Missing or
conflicting orientation evidence does not establish an implicit line or origin.
Entity-orientation and point-alignment constraint families are distinct.

**Need.** We must know the constraint to transfer it without inventing an axis.

### SP-16. Other `skamp_ptr` geometry families

**Question.** Which complete owner or incidence join establishes the family of an unresolved projected or solver-only section identity?

**Known.** Entity identifiers are sketch-local. A type-58 owner identifies conic family independently of its stored selector and locus sense. The defined point, endpoint-bearing curve, line, arc, and circle roles require their independent owner or incidence evidence.

**Need.** Establish complete copied-result ownership for projected identities and complete, compatible incidence roles for ownerless identities. A saved result with the same integer in another definition does not establish a join.

**Note.** A missing or ambiguous owner and an unproved locus sense retain native geometry. Family does not follow from the numeric entity identifier or a single center-like sense.

**Conflict.** `creo_prt.md` §5 states that sense `4` establishes a native
circular family, and a solver-only identity with only sense-four roles takes
that family. Sense four also selects a locus on entities that are not circular:
a type-0 incidence stores the `segtab` type-5 point row `05 00 00 f6 f6 11` as
item `11 04`, and a centered type-47 construction line has a sense-four center.
A solver-only identity that is the sense-zero point of a type-35 midpoint row
and also takes sense four therefore has both point and circular evidence and
remains unresolved.

### SP-17. Solver-only external references

**Question.** What complete declaration and replay grammar certifies
`ref_planes` rows and their projection, including mixed model-item namespaces,
a collection qualifier, or non-null `ext_ref_id` or `sub_index`?

**Known.** A complete `gsec3d_ptr.ref_planes` row binds its fourth field,
`known_ext_id` or `seg_id`, to the known section-entity identifier. The typed
external target is `(ref_type, plane_id)`. The six-field form adds `sub_index`
and `flip_flag`. Surface and edge references are distinct from table-class,
point-key, relation, and dimension namespaces. Missing local `segtab` geometry
does not prove an external binding. A counted class reference is not a
model-item identifier. The section location frame is a separate projection
input. A row declaration can continue after `flip_flag` with a
saved line, which has two known forms: one with six integers before it and one
with seven. Rows with another saved entity, and rows of labelled placements,
have no known line. A six-integer prefix and a declared row count
do not certify that complete declaration or its replay binding.

**Need.** Establish the selected row-class declaration, field order, complete
row boundaries, declared table cardinality, and all nested fields before
looking up and projecting the typed model item. Missing or multiple candidate
rows, unknown types, unhandled qualifiers, or an unresolved section frame must
retain native geometry instead of selecting a same-valued datum or class ID.

### SP-18. `exists()` serialized owner graph

**Question.** Which serialized owner records bind a relation context to complete model, feature, component, and section item namespaces?

**Known.** Exact complete-program targets establish existence even when their values are unresolved. A numeric model qualifier selects the zero-based `ref_part_table` row ordinal, not its stored `id`. An `FID_` qualifier selects a feature inside the selected model before the base item selects that feature's parameter or measurement. `CID_` selects a component occurrence by its internal component feature ID. Session and component identities are distinct. Qualifiers resolve from right to left. Section `sd#`, `rsd#`, and `kd#` identities belong to the current section. Parent-model dimensions use `d#` or `rd#`.

**Need.** Bind the current relation owner and referenced documents without filename guessing. Preserve model parameters, feature parameters and measurements, occurrence parameters, and dimension namespaces separately. Resolve name-based features only when unique. Record namespace completeness independently of values. A proved member returns one; a missing member returns zero only in a complete resolved namespace. Missing documents, ambiguous owners, unsupported qualifiers, and incomplete namespaces remain unresolved. Preserve exact program targets before external owner resolution.

### SP-19. External and designated sweep-axis references

**Question.** Which owned fields distinguish an explicitly designated or external revolution axis from the internal centerline, and retain its exact typed model-geometry reference?

**Known.** Absence of `ActDatums` does not select an operation axis. An independently owned placed section supplies the extrusion sweep line. The bounded internal revolution path requires complete tables and one nondegenerate resolved `u=0` line; the nested `gsec3d_ptr.ref_planes` section-entity identifier is not its axis selector. A resolved saved-section frame without an exact operation owner remains insufficient. PTC separately permits designated, geometry, construction, and external linear references; their selection priority does not establish their native field encoding.

**Need.** A positively owned designated/external-axis witness and independent geometry oracle must establish the selector and typed reference without assigning a nearby saved section or interpreting a reference-table identifier as a centerline.

### SP-20. Complete placement-instruction reconciliation

**Question.** Which complete bounded placement-instruction grammar preserves competing nonzero or unresolved offset states before the zero-offset standard-datum placement test?

**Known.** A type-20127 zero-offset instruction with the reference datum as its first geometry operand can select a sketch plane through the exact standard-datum guards in §6. This rule does not select a sweep axis or its sign. Section-plane orientation and section origin require their own geometric evidence. The interactive default orientation convention applies after selecting a sketch plane; it does not supply a missing native sweep direction.

**Need.** Bound all instantiated instructions to their declared class and owning table. Retain each complete row's offset state and reject this fallback when owned instructions disagree or a candidate's offset remains unresolved. Preserve independently proved section transforms and generated-cap-pair placement as separate mechanisms.

### SP-21. Physical row ownership of repeated section-plane records

**Question.** What complete boundary and root-schema grammar safely discovers every physical `AllFeatur` row before decoded feature-namespace admission, and bounds positional section definitions without extending an earlier owner through an omitted row?

**Known.** The bounded class-916 rows with a shared sketch-plane identifier are separate records. In the pattern-member form, independent audit rows retain a pattern header and a chain of predecessor-linked members; each member has its own physical row header and positional section record. A shared datum identifier is therefore insufficient to group those records as alternative states. The current fixed-prefix probe and known-feature filter do not establish a general row grammar. A canonical row identifier, a model operation, and a stored section/schema identifier remain separate identities.

**Note.** The bounded attribute-prefix form in §6 supplies datum-table rows
before model-feature admission. The unique stored datum-table reference takes
precedence over an omitted owner. A contradicted `feat_id / ref_model_info`
owner uses the single-section assumption and charges `section.owner-inferred`.
Competing section claims leave both frames unresolved.

**Need.** A complete owned boundary/root grammar and positional section parser must preserve each row range independently of current-feature filtering. Repeated definitions within one genuine owner range, or unresolved `DEPDB_DATA` repeats, require their own selector evidence; first/last order and sketch-plane arithmetic supply none.

### SP-22. Ambiguous sketch-datum parent

**Question.** How does a section select its sketch datum when the generated-datum parent-table remainder is not unique?

**Known.** `creo_prt.md` §6 "`dtm_id_tab [f1|f2] f8 <count> f7 <class> fb e2` is followed by exactly" through `creo_prt.md` §6 "In `gsec3d` placement, the reference-derived section frame follows" define the unique remainder rule and the nested `plane_id` join.

**Need.** We must know the selection rule to place the sketch.

### SP-23. Owned fallback when the orientation reference is parallel

**Question.** Which complete owner-qualified frame or generated carrier places a section when its typed orientation reference is parallel to the sketch normal?

**Known.** A parallel plane normal has no nonzero projection into the sketch plane and supplies no in-plane direction. The existing resolver can use a fully established generated carrier or a unique complete definition local frame, with owner, finite/nonzero axes, and perpendicular-axis guards. A bounded named orientation reference perpendicular to the sketch normal does not establish an authored parallel-case selector. In such a section, the direct placement origin can differ from the saved local-frame origin; those frames are not interchangeable. `SP-08` retains the distinct placement/transform/saved-result owner problem, and `SP-17` retains qualified typed reference-row ownership.

**Note.** A complete stored section frame and a complete frame of its named
datum must agree in origin and axes. Disagreement leaves the sketch unplaced.
An equation of the plane alone leaves the origin and in-plane turn unread.

**Need.** An authored parallel-reference witness with complete frame ownership and independent placed geometry must establish the eligible fallback. Do not select another table member, reinterpret a PSB table class as a model datum, or choose the first/last nearby local frame.

### DE-42. Placement of an owner-less positional section definition

**Question.** Which fields place an owner-less positional section definition whose section-location frame and reference rows are absent or do not select one plane?

**Known.** `creo_prt.md` §8.2 "An owner-less positional section definition can instead begin" states the `07 NONAME 00` placement record and its unlabelled section-location frame; both are read. A definition without such a frame can still have a sketch-plane identifier naming a datum generated by a feature whose parent table is not an unlabelled replay admitted by `creo_prt.md` §6 "An unlabelled two-parent datum replay is admitted only when a named". A datum replay can store `f2 f7 27 e3 <datum> f8 01 <parent> e3 f7 2a e2`; this is a single regeneration parent, not the admitted two-parent form. Other datum replays store `<datum> f7 29 e3 e2 f8 01 f7 2b fb e2`, or `<datum> e3 e2 f8 01 f7 2b fb e2`, without an explicit parent array at that boundary. The inherited parent-array state and its relation to the section plane are unresolved. Some sketch-plane datums have no stored plane equation, no explicit parent array, and no orientation reference. A complete section frame can occur in a bounded `e3 S2D<digits> 00` replay without a literal placement header; §8.2 states that frame rule. A placement instruction of type 20127 with a datum as first operand and a non-null second geometry operand does not match the zero-offset rule of `creo_prt.md` §6 "`place_instruction_ptrs` declares an entity-reference class". A generated datum can store two parent candidates, a nested reference-row `plane_id` that joins no stored datum row, no type-20127 operand and no complete section-location frame. The owner of the orientation reference is then unknown, so the rule that selects the parent other than the orientation reference has no input. Where the rule applies, the stored plane of the generated datum feature equals the selected plane. Where the orientation row is absent, that stored plane differs from the stored plane of the one parent whose row exists, so the equality selects no parent, and the generated datum states no section frame.

**Need.** Save a model whose section sits on a generated datum. Change the datum offset and the orientation reference one at a time. Compare the placement-record fields, explicit and omitted parent arrays of the generated datum, and the type-20127 operands, and note which field changes with each control. Save the same generated datum with one parent and with two distinct parents. Keep the section support fixed while changing only its orientation plane. Compare the generated-entity identifier, the parent-array extent and entries, and the nested reference-row `plane_id`. Repeat the save with and without a named parent-table prototype in the same stream. Save two models with the same two default-plane parents in which only the roles swap: first the plane that carries the sketch and the plane that orients it, then the reverse. Keep both default planes stored in both saves. Compare the parent-table order, the nested reference-row `plane_id`, the stored plane of the generated datum feature, and every `local_sys` of the section definition, and note which field follows the swap. Repeat with the orientation plane's datum row absent (`DE-43`) and read whether the stored plane of the generated datum feature or the parent table moves. This separates parent-array inheritance from a stored section-plane selector.

### DE-43. Reference to an absent datum row

**Question.** How does a section placement state its orientation when its reference-plane row names a datum geometry identifier that no `ActDatums` row defines?

**Known.** `creo_prt.md` §6 "`ActDatums` stores datum-plane geometry as `act_datum_geoms → srf_array` records." defines the datum rows. A section on a generated datum can carry a reference row of surface type whose identifier is the geometry identifier of a default datum plane. When the model stores no row for that plane, the identifier joins no datum, model plane, or outline plane. The generated datum's parent table lists the feature that owns the absent plane and one feature whose plane is stored. The definition has no section-location `local_sys`.

**Need.** Save a model that deletes one default datum plane after a sketch references it. Compare the reference row, the parent table of the generated datum, and the sketch placement with the same model before the deletion. Rotate the section orientation while holding its support datum fixed; compare the fields that retain the missing orientation plane.

### DE-54. Placement of an offset-identified section with no orientation reference

**Question.** Which stored fields place a section definition that has no feature-section identifier, no orientation-reference row, no reference-plane datum geometry identifier, and no section-location frame?

**Known.** Such a definition has no frame candidate: the reference-derived rule of `creo_prt.md` §6 "In `gsec3d` placement, the reference-derived section frame follows" needs one orientation plane, and a plane normal alone fixes the sketch normal but not the in-plane axes or origin. The decoder leaves the sketch unplaced and states the reference as unread. The stored fields that could still fix a frame, and why each fails:

- A `local_sys` or `transf` field in the definition body belongs to the record that encloses it. In the observed forms the enclosing record is a coordinate-system entity (`sys_type`, `ref_csys_type`, `radius`, `local_sys`) or a spline data record (`data(...)`, `trf_arr`, `backup_ents(spline)`), not the section. `SP-08` retains the owner problem. The section-location frame of §8.2 is absent in these definitions.
- A sketch-plane identifier that joins no datum, model plane, outline plane, or plane envelope states no plane equation.
- The generated-entity table of the owner feature can hold cap planes and side planes with equations. The generated-planar fit of `placement::resolve` needs the table shape `204, 203, 200...` with a source entity on every side entry, a complete segment table, and at least two non-parallel side planes. A table of another shape, or one whose only stored plane equation is a single cap, fixes the normal at most.
- A standalone sketch feature has no owner feature, no generated-entity table, and no generated faces; a profile of its section entities has nothing to fit against.
- A section whose entities are not decoded into a segment table (a positional entity list without the segment table) supplies no profile coordinates. A fit of profile coordinates to side faces cannot start.

No reading that the bytes prove selects the in-plane axes. A reading that takes a coordinate axis from the first, last, or nearest candidate plane, or that adopts the enclosing record's frame, is not admitted.

**Need.** Save one model for each case with a single changed control: (1) a blind extrusion on a standard datum, with the orientation reference set to each of the three standard datums in turn, saved with and without the reference (the "default" orientation); compare the section record, the placement record, and the reference rows; (2) the same extrusion on a sketch created by choosing no orientation reference explicitly; (3) a standalone sketch on a standard datum, rotated by 90 degrees about its normal between saves, with no feature consuming it. Compare the section header, every `local_sys` and `transf` field, and the saved entity coordinates between saves. The save pair that changes a stored field with the rotation names the orientation field.

### SP-25. Partial revolution direction and side values

**Question.** Which stored field selects the standard direction of a partial
`angle_choice` revolution, and which dimensions hold the two side values of a
two-sided mode or the references of a reference mode?

**Known.** The angle value of a rotational section sweep is the feature's
`dim_type` `21` model dimension. A `FROM_NONE | TO_ANGLE` mode with one
360-degree angular dimension is a full turn. `eb 20 04 00 00` selects a
symmetric angle mode. A recipe, repeated mode, or matching full-turn carrier
geometry does not supply the trim magnitude. The choice-vector bytes before
the angle dimension are the same for a full turn and for a partial angle; the
angle value differs only in the `dim_type` `21` dimension. A partial angle also
leaves the internal-centerline axis path unresolved when the section holds no
unique `u=0` line, and the full-turn carrier axis rule does not apply to it.

A one-sided partial angle transfers its magnitude with an unread axis. The end
cap of the generated solid fixes the rotation sense geometrically; no rule
reads that sense yet.

**Need.** Identify the direction state and the side-value and reference
owners before constructing a directed partial angular interval. Save one
270-degree revolve, flip its direction, and save it again; compare the two
feature rows. Missing values do not
imply zero, a partial turn, or a full turn. Preserve the complete raw choice
vectors.

### SP-38. Current recipe ownership across creation events

**Question.** Which complete current feature-owned production selects the sweep form when creation-event history disagrees with the current modeling structure?

**Known.** A `created_features` row binds its `feat_id`, `ft_type`, and `icon_name`. A group event can contain distinct child recipes with distinct owners. Class 916 removes material and class 917 adds material; neither class selects extrusion versus revolution. An incompatible creation recipe does not define current form, Boolean effect, or regeneration ancestry. Current parent tables and prototype references remain independent of creation history. Display names, previous-feature identifiers, and pattern membership do not select the current recipe.

Feature form `4` with the recipe name `featvarswp` is a sweep along a path
(`creo_prt.md` §6). No field is known that states the role of the curves in the
reference list of the sweep, a constant or variable section, the body form, or
the orientation of the section along the path. An owned section can contain a complete section-location
frame while another section of the same feature has no such frame. The frame
places that section; it does not select a sweep family or an end condition.
An operation-state record can also retain a material display name without a
current `AllFeatur` row, a schema-class prefix, or a resolved recipe. The
display name alone does not establish suppression or the current operation.

**Need.** Establish complete named and positional creation-array and event ownership, including repeated feature identifiers in separate events. Bind the current form independently of first or last audit occurrence, display text, and other child rows. Keep historical fields distinct from current recipe and dependency authority.

Save separate models with one linear sweep, one rotational sweep,
one trajectory sweep, and one blend. Keep the section profile and placement
fixed. Change only the feature family, then only its end condition. Compare
`feat_type_ptr.form`, section ownership, section-location frames, procedural
choices, and parent arrays. The current-body surface-owner proof in §6 establishes activity only for
features with surviving faces. A stored suppression flag for other features
remains unread. Save the same feature active, suppressed, resumed,
and deleted. Compare its operation-state records with current `AllFeatur`
rows and definition ownership to distinguish retained history from an active
feature. Save the path sweep with another path, with a section dimension that a
`trajpar` relation drives, and as a surface with capped ends. Compare the
reference lists, the feature rows, and the section definitions. These saves must establish the current family and operands without
selecting a section or a history state by order.

### SP-39. Complete outer-entry ownership for simple-drilled dimensions

**Question.** Which complete PSB compound-entry grammar binds each class-911 dimension definition to its current outer feature key, including entries whose declared array count differs from the ordinary keyed-entry count?

**Known.** The first-header and complete-footer entry grammar in `creo_prt.md` binds one physical three-row table to its current key within one `AllFeatur` stream and one `FeatDefs` section. Unsupported heads still delimit a preceding entry. Other first-header or footer forms, multiple current streams, and non-unique closure remain outside that grammar. The optional `feat_id / ref_model_info` replay-source reference is a separate identity. A copied replay can retain an older source while belonging to a different current key. A complete three-row table still requires the recipe-selected external-ID/type roles. Equal envelopes, names, ordinals, or dimension tuples elsewhere do not establish that owner. A blind depth proved equal to the owned cylinder's axial span ends at its shoulder; the conical point extends beyond it. This independently earns `depth_to_tip = false` only with the cylinder-span and angle evidence. When a simple-drilled feature has no complete dimension tuple, `creo_prt.md` §6 derives bore diameter, shoulder depth, included point angle, entry, and start face from its two cylinder and two cone carriers.

**Need.** The parser must retain complete current-entry bounds and bind exactly one eligible table before model projection. Unknown compound/replay boundaries must abstain. A missing or invalid owned table must not borrow another feature's equal-radius/depth tuple. Schema-class identity and internal replay-source IDs do not provide a current outer-entry binding. Raw model-unit values and Native unit labels need an explicit conversion contract. Different point-angle controls and envelope-free negatives must preserve both the ownership and Shoulder/Tip boundary.

### SP-41. Native counterbore and countersink additions

**Question.** Which complete feature-owned parameter grammar binds the independent counterbore and countersink additions when entry-profile or transition topology is unavailable?

**Known.** Class-911 `feat_type_ptr.form` distinguishes straight/extruded construction from sketched/revolved construction. It does not declare the detailed entry treatment. `draft_choice` and `misc_choice` are separate fields; a bit position without the complete enclosing production does not identify an entry treatment. Generated conical bottom geometry alone does not identify a countersink. A positively owned entry profile can distinguish a planar shoulder from a conical entry transition. When both cylinders of a counterbore each carry two type-0 circular boundaries on axis-normal planes, `creo_prt.md` §6 selects the unique shared plane as the shoulder plane.

A positional hole section's dimension-slot list can bind its linear
rows to one feature's `dim_array` elements. A complete four-row linear table
and two distance relations with one shared point support the assumed length
reading in §6. No field in that production assigns a hole-length role to row 3.

**Need.** Save one counterbore with its shoulder depth held constant and its
hole termination changed between blind, through all, and up to a face. Compare
the row-3 dimension and its complete choice production to identify the stored
length role. Bind the complete current feature parameter production and its source profile before interpreting packed choices. Preserve counterbore and countersink evidence independently. Bound each outer keyed definition before the next owner; a named sketch prototype boundary does not define the owner interval. Unresolved operands or ambiguous entry transitions must remain unresolved.

### SP-43. Structural `e3` separator

**Question.** Which enclosing table and row grammar distinguishes a structural
`e3` from the tail of a compact identifier or scalar payload?

**Known.** A compact integer head from `80` through `bf` owns the following
byte, including `e3`. A locally complete `ent_tab` replay entry has five
nullable compact fields followed by literal `00`; only `f6` spells an absent
field. A positional saved scalar body can begin immediately after `e2`, or
after `f7`, one complete compact reference, and `e2`. A nearby `e2` after an
unrelated field is not a saved header. Raw saved bytes remain available when
local scalar admission is refused. Saved arc parameters state endpoint angles
in radians; that role does not establish the enclosing row boundary.

**Need.** Prove the enclosing bucket, table, and entry boundaries before
admitting row starts. Establish any counted-reference header from a complete
owned production. Save one section with two trimmed arcs. Change one endpoint,
then one trim. Compare the counted row boundaries independently of the endpoint
angles.

**Conflict.** The current saved-row candidate scanner still searches for `e3`
and a nearby `e2` before testing the exact local header. Its candidate set also
bounds retained row bodies. The trim scanner likewise considers separator-like
bytes without a complete enclosing state machine. Local header validation and
identifier joins do not establish those boundaries or positive ownership.

### SP-44. Cap tables with mixed profile entries

**Question.** Which complete owner-qualified grammar selects the current profile
and linear extent when a class-29 generated table contains source-bearing
class-200 entries and a source-less class-200 cylinder entry outside the defined
four-entry circular forms?

**Known.** `creo_prt.md` §6 defines the general cap-pair rule with unique
source-less class-204 and class-203 entries and populated source identifiers
on every remaining class-200 entry. The separate circular forms define exactly
four entries. Placed cap planes and a materialized cylinder do not select the
current source profile in a table outside those forms. In the two-cap table
with one source-less class-200 cylinder entry, the decoder infers the circle
profile by elimination and reports `creo/feature.sweep-profile-inferred`.

**Need.** Define current profile selection and the source-profile and cap-use
roles of all entries before deriving an operation span from the cap pair.
Reconcile the selected profile, section placement, and generated carriers without
discarding other owned entries or selecting a regeneration state by table order.

### SP-45. Coordinate authority for drilled-hole placements

**Question.** Which complete frame binding maps paired cylinder/cone envelope
coordinates and positional analytic frames into the current model frame?

**Known.** A current keyed dimensional table supplies a radius, angle and axial length. The frame at the head of its keyed definition entry states the hole placement independently of those dimensions. Its columns are the axes; profile length and drill-point presence select the start rule. The shared cone/cylinder end identifies the drill shoulder within one established frame; the opposite cylinder end is the entry. A line alone does not identify that end or its drilling direction. A stored placement replaces a generated one only when both axes are the same line.

**Need.** Save a hole whose generated axis disagrees with its entry frame. Vary
its placement and drilling sense separately. Compare the entry frame, paired
envelopes and positional analytic frames to determine the missing transform
of the conflicting geometry records.

**Conflict.** A positional analytic frame can disagree with the paired corner
records. Coaxial agreement between decoded analytic records does not establish
their relation to the authoring model frame.

### SP-46. Other extended feature-prefix namespaces

**Question.** Which complete production identifies other extended model-feature
headers and separates them from keyed objects in another schema namespace?

**Known.** A complete class-911 current entry, its generated-entity table, and
its owned cone/cylinder rows establish the drilled-hole case. The opening-marker
window does not bound the following compact class field. A numeric key can also
occur under another object class and does not by itself identify a second model
feature state.

**Need.** Establish the full declaration and replay context before extending
other feature families. Bind the current feature namespace independently of
nearby schema markers and reject a class field borrowed from another row.

**Conflict.** Joining a nearby schema-object record through its numeric key can
conflict with an independently established model-feature definition.

### SP-47. Datum, hole-placement, and revolve-axis construction constraints

**Question.** Which Creo feature-input records carry the defining constraints and references of a datum plane, datum coordinate system, placed hole position, and revolve axis?

**Known.** The decoder reads the resolved frame of a datum plane or coordinate system, the resolved point of a directed hole placement, and the resolved axis of a revolve. In v11 design projection, a construction with unread defining inputs carries one unread input (`Picks::Unread`) beside its resolved value so the element is never stated as a fixed element without constraints.

`FeatDefsDtm` stores class-923 plane, class-926 axis, and class-931 point
tables. A row stores twelve local-system scalars and indexed transforms.
Plane and axis transforms repeat the row frame. Principal-plane, signed-offset,
and signed two-plane alignment instructions store their type, scalar, and
nullable parent identifier. Types 702 and 703 relate axes to cylinders and
planes. Point instruction groups contain 801, 48, 48, 803, 803.
Coordinate-system records store twelve frame scalars and their owning feature.
Their axis order is an assumption where transposition changes the matrix.
Types 98 and 535 need separate placement rules. Other datum instruction
combinations have no complete checked construction rule. An instruction
boundary found through an unread pick payload is an assumption with
`feature.datum-record-boundary-assumed`.

**Need.** Feature records whose datum constraints, hole-placement dimensions, and revolve-axis references resolve to prior entities, so the v11 constructions state their real inputs in place of the unread input. Controlled hole saves must vary the placement reference and reverse the drilling sense separately, on a blind hole and on a through hole. The straight class-911 `00 d0 10 00 00` parameter-choice production states through all. Other depth-choice productions require complete ownership and start/termination semantics before projection. The compact simple-hole table names no placement face. The keyed definition frame supplies the stored drilling sense when its axis agrees with the geometry; otherwise the compact-cylinder path still records `feature.hole-direction-assumed`. The resolved frame does not state the position dimensions or their reference bindings. Compare the defining references with the resolved position and direction; these references are required to complete both constructions.

Save datum planes through an edge, normal or parallel to a face, at an angle,
midway between parents, and mirrored. Reverse each reference and angle sense
separately. Compare the parent references and both stored frame copies. Save
point supports with both offset signs and vary each support parameter
separately. Save a coordinate system with independent rotations about all
three axes and translations along all three axes. Compare the matrix with
its transpose and the defining references. Save a datum spline through
separately owned points and vary its end constraints and parameters to
establish component ownership and its complete editable definition. Save a
multi-reference datum with populated pick arrays; vary one pick at a time and
compare its array shape and instruction boundaries.

### DE-40. Chamfer dimension forms other than one distance

**Question.** Which field selects a chamfer's dimension scheme, and which `dim_array` elements state the setbacks of a chamfer with two distances, with a distance and an angle, or with an offset distance (O x O)?

**Known.** `creo_prt.md` §6 defines `dim_type` 9 as a chamfer distance. A chamfer with exactly one such element transfers as an equal setback on both faces. The D x D scheme stores one distance that is the setback on both faces. The 45 x D scheme stores one distance and a 45 degree angle; its setback on the second face equals that distance only when the faces are perpendicular. The O x O scheme also stores one distance, measured as an offset of the adjacent faces; its setback equals that distance only when the faces are perpendicular. The decoder does not read the scheme selector, so a one-distance O x O chamfer transfers as an equal setback and `feature.chamfer-distance-assumed` names that assumption. The decoder reads several bit-identical positive distance elements with the same setback assumption. Two unequal distances, and a distance followed by a `dim_type` 21 angle, transfer as a two-value size. The decoder infers the face of the first value from the placed planes and charges `feature.chamfer-reference-inferred`, or leaves the face unread and charges `feature.chamfer-reference-unread`. Other element sets leave the size unread.

**Need.** Save chamfers of each scheme (D x D, 45 x D, O x O, D1 x D2, Angle x D) on perpendicular and non-perpendicular faces. Compare the feature records to find the scheme selector, the element order, the `dim_type` of the angle, and the face of each distance, so an O x O chamfer can be refused or converted.

### DE-45. Shell wall-side control

**Question.** Which stored control states the shell wall side independently
of the linked result surfaces?

**Known.** Root feature-definition class `928` selects a shell. Its unique
owned `dim_array` row of `dim_type` `209` stores a positive wall thickness in
`dim_dat_ptr.value`. The row's `feat_id` binds the dimension to the feature.
The feature's `geoms_affected` roster names the removed surfaces. A shell
class-210 result surface can link directly to a preceding materialized
surface. When a link joins planar surfaces with opposite face senses,
the oriented carrier frame and stored face sense define the preceding
outward normal. The common signed separation of the planar links establishes
the wall side and its magnitude agrees with the wall dimension. The decoder
records `feature.shell-direction-inferred` for this direction. Links to
curved surfaces and to surfaces without a placed carrier give no separation.
A shell without a planar link, a link without a unique preceding or result
surface, and a conflict between planar links leave direction unread while the
positive wall dimension remains typed.

**Need.** Save the same shell with each wall side while the positive wall
thickness and removed-face references stay equal. Compare the class-928
body, feature-row attributes, placement instructions, dimension row, and
linked source/result surfaces. Repeat with a curved wall to bind the control
independently of planar offset reconstruction and to establish which source
face sense belongs to the state before the shell.

**Known (removed faces).** A class-928 row can store no `geoms_affected`
roster. The shell's feature entity table then holds class-210 links from each
result surface to its preceding surface, and a related-form class-214 entry
with a non-surface entity whose related identifier names one unlinked preceding
surface. The decoder reads one such entry as the removed face and records
`feature.shell-removed-face-assumed`. The form that
states two or more removed faces is not known, and neither is the form of a
shell whose named or linked surfaces have a producer with another unlinked result
surface.

**Need (removed faces).** In a version whose row stores no `geoms_affected`
roster, save one shell of a rectangular block with one removed face, then the
same shell with two removed faces. Compare the class-214 entries of the shell's
table and their related identifiers with the class-210 links.

### DE-46. Material side of a flat sheet wall

**Question.** Which stored field states whether a flat sheet wall's material lies along, opposite, or symmetric about its section normal?

**Known.** A class-`942` row with form `1024` is a flat sheet wall. Its owner-bound type-`9` dimension stores a signed thickness. A change of thickness magnitude alone establishes neither a reversed material side nor a symmetric wall.

**Need.** Save one unchanged asymmetric profile with the material along, opposite, and symmetric about its normal, keeping the thickness fixed. Compare the form fields, the signed thickness dimension, the section transform, and the ownership of the generated caps.

### DE-49. Flange wall operand references

**Question.** Which references bind flange attachment edges and dimension roles?

**Known.** Class `952` form `0` defines a flange wall. Owner-bound dimensions can include unequal type-`1` lengths and unequal type-`9` distances. A type alone does not select height or relief. The affected-edge array states a roster, with no established attachment role. A type-`10` angle supplies the assumed bend sweep in degrees.

Each `dim_array` element stores an attribute word between its owner identifier and its `dim_dat_ptr` compound. A flange owns type-`1` elements with the attribute pair `21 20` or `21 c1` and other type-`1` elements with the pair `01 20`. Only the first group follows the wall height: its stored value equals the distance from the outer face of the base to the wall tip, it changes when only the height changes, and the measured body agrees. The type-`10` angle carries the same first attribute byte. The type-`1` elements with first byte `01` do not follow the height. A flange whose height datum differs from the default stores the height as a type-`2` element with first byte `21`, and the measured wall tip then lies the sheet thickness beyond the stored value. The stored type does not state which datum option was chosen.

A corner relief of a flange with two attachment edges stores its size as one type-`9` element. Its value changes when only the relief size changes. A change of only the corner gap adds one type-`9` element that holds the gap. The decoded body of these saves does not show the relief, so the body cannot confirm either element. The affected-edge roster gains two edges and one geometry identifier when a second attachment edge is added. It does not change when only height, angle, relief size, or gap change.

A part-width flange stores its offsets as type-`9` elements without the first attribute byte `21`: one element for a width set from one corner, two for offsets from both ends. The stored width is absent. The roster changes with the width mode.

No single save changes only the attachment edge, so no stored field is proved to select it. The roster states several edges and no element marks one of them.

**Need.** Save a flat wall with one flange. Change only its attachment edge to a different edge of the same face, then to an edge of another face, and compare the roster and the feature production for the field that follows the edge. Repeat with a sketched flange section. Save the flange with each height datum option in turn, keeping height 20, to map the type and attribute word to the option. Save a flange with the bend radius set by the flange and not by the sheet, and compare its type-`3` element and attribute word. Save a corner relief of each shape with the same size to learn which elements the shape disables. Change only bend direction in a separate save.

### SP-4065. Extrusion travel direction and profile-relative start offset

**Question.** Which stored fields state the travel direction and the
profile-relative start offset of an extrusion feature when no cap-plane fit
supplies them?

**Known.** Positional class-916 and class-917 form-1 rows store
`blend_choice`, `depth_choice`, and `angle_choice` after `83 df f6 e3`.
Depth words `0x00041000`, `0x10001000`, and `0x00101000` select blind,
symmetric-total, and through-all termination from the profile plane.
Word `0x00040800` occurs with a positive owned type-62 dimension and cap
spacing different from that dimension. It does not establish a blind
interval from the profile plane. The start reference and its relation to
the dimension are unresolved. A stored sense word does not establish its
sign against a reconstructed section normal. Missing operands retain their
source records and report `feature.extrude-direction-unresolved`,
`feature.extrude-start-unresolved`, or `feature.extrude-extent-unresolved`.

**Need.** Save one extruded feature on a fixed sketch plane with direction
reversed, then symmetric, then with a non-zero start offset. Save the same
blind depth with each start-reference option. Compare the choice words,
owned dimensions, reference records, and cap stations across saves.

### SP-4065A. Unresolved surface-operation and recognized non-sweep operands

**Question.** Which feature-definition fields carry the required construction
operands of `knit`, `thicken`, `draft`, `fillet`, and `section shape` features?

**Known.** Surface construction records leave `knit` and `thicken` operands
unresolved (`feature.surface-operation-incomplete`), construction records leave
section-shape operands incomplete (`feature.construction-incomplete`), and
recognized non-sweep definitions leave `draft`, `fillet`, and `hole` operands
incomplete (`feature.recognized-incomplete`).

**Need.** Controlled single-feature saves for `knit`, `thicken`, `draft`,
`fillet`, and section-shape features, changing one operand per save (target
quilt, thickness, draft angle, neutral plane, or radius) and comparing the
feature definition fields.

### SP-4076. Stored class for shared identifiers, references, and endpoints

**Question.** Which stored fields state authored construction class for a
shared external identifier, a reference row, or a synthesized endpoint?

**Known.** A `segtab_ptr` row stores construction class in the `c0 80` or
`c1 00` wrapper before `type`; a plain type states real geometry. Complete rows
can share `ext_id`. Type-25 and centered type-47 rows can have plain types.
Reference-line carriers can lack a finite endpoint extent. Section endpoints
are shared through `pointid` records and have no separate type wrapper. The
reader retains the stored class for shared identifiers and reference rows.
It assumes construction for synthesized endpoints incident only to rows stated
as construction. Neutral projection assumes class from outline membership
only where the stored class is unread. Each
applied assumption reports `feature.section-construction-inferred`.

**Need.** Save a section with a centerline, a bounded construction line, a real
line that shares an endpoint with it, and a free point. Toggle construction
class independently for each entity. Copy the section and compare the type
wrappers, external identifiers, endpoint records, and reference-line fields.

### SP-4500. Copied features without a readable mirror source

**Question.** Which fields relate a copied feature to its source when the source
is listed later, when the record names no source, or when the record has labels?
Which field states that a copy no longer follows the shape of its source?

**Known.** A positional record with a type-20 row can name its source and its
mirror plane. The members and the header of a copied group can have a type-20 row
and a null source reference. A record can name a source whose step is later in
the feature order. Labelled definitions state a type-20 row in `trf_arr`, and
their source and plane operands are unread. No read field separates a dependent
copy from an independent one, so the reader assumes that each mirrored copy
follows its source and keeps its shape, with `creo/feature.mirror-copy-assumed`.

**Need.** Save a part with one mirrored extrusion, one with a translated copy, and
one with a rotated copy, each as a dependent and as an independent copy. Change one
dimension of the source, then one of the copy, in separate saves. Mirror a
pattern and a group about one datum plane. Compare the feature records, the
source references, and the feature order.

## 4. Topology and appearance

### TP-01. Current feature-to-body binding

**Question.** Which stored regime discriminator and complete current feature-local body references bind an admitted recipe to its input body?

**Known.** The recipe feature and preceding-feature fields in creation-event rows are feature identities, not body selectors. Modern named `body_tree`, `body_array`, and `used_bodies` records contain explicit `body_id` fields; `body_array.first_geom_ptr` supplies a separate material-geometry root. A body count does not identify a feature target. Current generated carriers identify feature outputs rather than input material.

**Need.** Bind complete body identities to the same model owner and current feature scope, then resolve their topology roster independently. Validate the part's material regime before applying a legacy single-material replay rule. Missing, duplicate, unresolved, or conflicting target identities must remain unresolved; neither chronology nor the first or sole decoded body selects a modern target. Creation history alone does not establish the current recipe or its body operands.

### TP-02. Cross-section parameter framing and contour ownership

**Question.** Which complete parameter grammar distinguishes structural row
closes from delimiter-like bytes inside opaque and scalar parameter data?

**Known.** `Sld_Xsections.xsec_geom.crv_array` has six-reference
`[0, P, 0, N, S, 0]` tails. Its plane, successor, and reference-surface
identities belong to the cross-section and generating-feature namespaces.
They do not identify final-solid vertices, faces, or loops.

**Need.** Bound every parameter form and each row close within its owning
array. Require unique same-feature surface and curve targets and a complete
successor permutation before constructing section contours. Preserve all
independently closed cycles; a feature does not imply one contour.

**Note.** A tail split alone does not establish the complete row grammar or
prove that a section contour is current material topology.

### TP-03. Remaining contour roles and incomplete joins

**Question.** Which roles do contour values `00`, `02`, and `03` encode, and
which source-owned reference resolves a contour whose head does not join one
unique closed loop in its topology namespace?

**Known.** Positional `trv = 01` identifies an outer boundary and `trv = f6`
identifies an inner boundary. The preceding complete two-byte curve-header
reference selects the unique same-surface closed successor loop containing
that header. A complete classification requires a contour-to-loop bijection.
The role is independent of chain order and surface-row orientation. The
remaining grammar values do not establish a role. Incomplete or ambiguous
joins do not establish loop ownership. Multiple outer loops require the
face-instance partition described by TP-06.

**Need.** We must know the remaining role values and owner-qualified joins to
classify loops that the complete stored role mapping does not cover.

### TP-04. Additional vertex-coordinate selectors

**Question.** Which source-owned coordinate witness selects one point for a
B-rep vertex orbit when directed pcurve endpoints, intrinsic edge endpoints,
and incident analytic carrier constraints leave several candidates or none?

**Known.** `crv_array` face and successor references define half-edge vertex
orbits. The orbit labels are derived from that graph; the six-reference suffix
does not store vertex identifiers or XYZ tuples. Complete agreeing directed
pcurve paths bind their mapped endpoints to the two oriented start orbits.
Intrinsic edge endpoints and incident carrier intersections supply further
constraints. A point requires one consistent candidate. Sketch
`vert_tab.vertex_id` belongs to a separate trim namespace and does not bind a
B-rep orbit. The defined suffix grammar does not establish a direct stored
vertex-coordinate fallback in another record family. A visible
curve row without a certain and placed vertex at each end gives no edge, and
`topology.edge-ends-unresolved` names it.

**Need.** We must know any additional owner-qualified coordinate selector to
place an orbit whose existing evidence does not select one point. For plane
frames outside the compact signed-basis rotation production in §3.4, establish
the chart-origin join when mapped endpoints do not agree with adjacent
carriers.

### TP-05. General rowless face-use binding

**Question.** Which fields bind a rowless face-use reference to its face, loop, edge, and orientation? Which stored curve incidences belong to the complete current face boundary?

**Known.** `creo_prt.md` §6 "Classes 913" through `creo_prt.md` §6 "For a class-913 cylindrical slot fillet, the first two `geoms_affected`" define independently constrained cylindrical slot fillets. The face-reference roster in §4.1 also includes complete active-datum cylinder identities and their signed carriers. The four-entry round-table shape does not establish rowless carrier inheritance or face sense. Raw side rows and closed successor cycles are distinct retained facts.

**Need.** Establish that general binding with complete owner-qualified
incidence, a unique carrier, directed endpoint geometry, and independent
face-surface sense. Distinguish required current boundary uses from other
stored incidence. Resolve repeated identities and unmatched chains with an
independently mapped stored trim.

**Conflict.** A plane face can close on rows whose other side names cone faces
with complete rings of their own. The successor on the cone side of such a row
names a row on another cone face, so the row joins no cone loop. The cone ring
and the plane ring then share no edge, and the stored incidence selects neither
as the current boundary between them. `creo_prt.md` §4 "The closed successor
loops of a face are its boundary" states the admitted reading.

### TP-06. Shared-surface face partition

**Question.** Which source-owned reference assigns each inner loop of a surface
carrier to one of several outer-loop face instances?

**Known.** `creo_prt.md` §3 "A contour binds to the unique closed successor
loop" defines the outer and inner contour roles and one face instance per
outer contour of a complete classification. A surface carrier identity does not
identify one bounded face instance. A parameter-envelope containment test only
filters candidate owners: a circle inside a concave polygon's bounding box can
remain outside the polygon. Independent complete boundary containment can
corroborate an assignment when both boundaries share a proved chart.

**Need.** Establish a complete owner reference or common-chart geometric
containment for every inner-to-outer assignment. Preserve distinct outer
instances and all unmatched contours. Partial joins, bounding boxes, and
surface identity alone must not admit an assignment.

### TP-07. `lo_restore.direction`

**Question.** Which restoration state and face side determine the traversal
action of the primary `lo_restore.direction` edge reference?

**Known.** The primary integer binds an edge identity in its attached generated
edge object or same-owner affected-edge roster. It is distinct from the loop
identifier and is not a signed direction, angle, or extent. An edge can have
two current face-side successor cycles; the integer alone does not select one.
A historical edge can be absent from the current visible topology.

**Need.** Prove the complete restoration-state-to-current-boundary join and
face-side action with an independent restoration control. Rotating a cycle to
an included edge demonstrates graph algebra, not an authored cyclic-start
rule. Preserve the raw reference without choosing a side or order from roster
overlap.

### TP-08. `lo_restore.direction2`

**Question.** Which restoration state and side determine the action of the
secondary `lo_restore.direction2` edge reference, including explicit zero?

**Known.** The secondary lane binds an edge from its separate typed secondary
or old-secondary object roster. It need not equal the first roster member or
the primary edge. An old reference need not occur in current visible topology.
Explicit zero is distinct from a missing field; its restoration action is
unproved.

**Need.** Establish the same-owner restoration/current-boundary and face-side
join before applying traversal order. Neither a roster match nor an anchored
cycle rotation proves restoration semantics or persistence lifecycle.

### TP-09. Loop-history operand ownership

**Question.** Which source-owned namespace and complete history relation
resolve the `lo_hist` operands of subtypes without a defined operand
production, and the second operand of subtype 759?

**Known.** `creo_prt.md` §6 "Records of subtypes 750 through 757" defines the
operand forms of subtypes 750 through 757 and 759 and the subtype-759 join of
the first operand to an earlier type-700 loop. The subtype-767 first operand is
a class-212 loop-history head that resolves the loop's boundary surface. The joins do not establish a current boundary network
or restoration order.

**Need.** Establish the owning production and target namespace of the
subtype-759 second operand, of other subtypes, of the class-212 tail
identifier, and of the class-2006 body after its class-212 identifier before
applying history. Preserve opaque operands and nullable states.

### TP-10. Required final loop-history type

**Question.** Which subtype-specific semantics and current-state evidence
make the required final `lo_type` actionable?

**Known.** The final type follows all three logical operands in every complete
row, including the final row before a named header or before an
`f2 f7 <reference>` table separator. It is not an optional trailing field.
Row-boundary tokens follow all six logical slots.

**Need.** Bind type and subtype to their complete history production before
traversal or restoration. Retaining the raw enum values does not prove a
current-boundary selector, operand namespace, or face-side action.

### TP-12. Complete body-owned material rosters

**Question.** Which complete source-owned material roster assigns all shell
components to the same body identity and model scope?

**Known.** Connected face components are not material-body identities. A
solid-root `next_geom_ptr` chain can cross disconnected shell components.
Legacy `frst_geom_ptr` is separate from the quilt discriminator; when
`Sld_GeomDepend.frst_geom_ptr` is positive and its complete `next_geom_ptr`
chain closes over unique visible `srf_array` rows, that chain assigns the
solid body and each separate active `Sld_VisGeom.active_geom.qlt_array` chain
outside it is a sheet body. When `Sld_GeomDepend.frst_geom_ptr` is zero
and `Sld_GeomDepend.first_quilt_ptr` is positive, a complete acyclic
`quilt_id -> next_quilt_ptr` walk over unique active `qlt_array` entries with
non-empty pairwise-disjoint `next_geom_ptr` surface chains assigns each quilt
to its body and marks unclaimed visible surface rows unowned. Incomplete or
overlapping legacy quilt chains and modern `body_array` multibody rosters
remain open. Modern
`body_array` rows distinguish `body_id` from their first material-geometry
reference. In ND layouts, the `srf_array` row owner (`list_id`, `list_type`)
assigns each visible face to its body (`creo_prt.md` §3 and §5); grouping
considers admitted faces that are not active-datum rows without a visible row,
keeps quilt-only or null-owned components native, reports quilt-only and
non-visible/active-datum components as non-body rather than unowned, and leaves
mixed body/non-body visible ownership unresolved. A `qlt_array` entry with
`data_type = 39` names a quilt `first_geom_ptr`; following `next_geom_ptr`
over `srf_array` rows resolves that quilt's visible faces and keeps them native
as a non-body component. An unmaterialized next target
prevents a complete roster; equal opaque body-ID images alone do not establish
a general multibody grammar.

The neutral material attribute `PTC_ASSIGNED_MATERIAL` has `ref_type = 98`
and `ref_id` equal to the stored body identifier. Its text names a material
or refers to the part material with `PTC_MASTER_MATERIAL`. This join can
assign a material to an admitted body whose visible faces all have that
identifier. It does not establish a complete body topology roster.

The ND single-root form stores a positive `Geomlists.frst_geom_ptr`, a
nonzero `first_quilt_ptr`, no `n_bodies`, and surface rows without `list_id`.
Its counted quilt records can be complete while a surface chain reaches an
unread target. Boundary-`00` rows outside unused quilt lists are assumed to
belong to the one solid; boundary-`06`, `08`, and `f6` rows are assumed
unowned. A boundary-`01` row can be assumed to belong to the unique
same-feature quilt with an unread chain target. These assumptions have
`topology.row-owners-inferred` notes. They do not establish the missing
chain targets or a complete material roster. A used quilt names the solid
root separately from the unused quilt rosters.

**Need.** Save a single solid with a construction surface, then change that
surface to a quilt, consume the quilt, and save again in both root and
explicit-owner layouts. Compare the surface owner fields, boundary bytes,
solid chain targets, quilt records, and same-feature rows. Save two solids
with disconnected shells and compare their complete body/root records and
material rosters. Bind every unique chain target
and the same-model material regime before assigning shells. Preserve missing
or conflicting membership and distinguish solids from nonsolid quilts.

**Conflict.** Current neutral grouping still uses declared body count,
`first_quilt_ptr`, and adjacency-component cardinality as ownership gates and
can merge nonempty components from a single-count discriminator. Those
heuristics do not supply the missing complete owned roster. A retained Native
graph or partial neutral output does not certify correct closed bodies.

### TP-13. Element-color side and instance ownership

**Question.** Which side does each `color_inds` slot select on a face that
does not belong to a solid, what does a defined second slot that differs from
the first state on a face of a solid, and which owner-qualified reference
resolves item identifiers outside the established topology-reference match?

**Known.** Complete two-empty-property `element_colors` rows store one item
identifier, two ordered color indices, and two empty `surfprop_ptr` bodies.
The row contains no contour, loop, boundary-role, or bounded-face selector.
Exact item identifiers can occur in topology face-reference pairs without a
materialized surface row. Such a reference can support several bounded faces.
On a face of a solid, the first slot is the side outside the material for
either direction of the carrier normal (`creo_prt.md` §8.6). The decoder binds
a defined first slot with an undefined second slot on such a face.
PTC's side-appearance API accepts a model item and side zero along the normal
or side one on the other side; that API alone does not establish serialized
array order on an open surface or quilt. A selected-set graph with the same
counts and degrees as an exported appearance set does not prove unique
individual face identity under symmetry. Nonempty property pointers are
outside the empty-body grammar.

**Need.** We must know the slot order on open surfaces and quilts, the use of
a second slot that differs from the first, additional item namespaces, and
complete carrier-to-instance ownership before transferring the remaining
appearances onto bounded face sides. A controlled save of a quilt with a
different color on each side can show the slot order.

### TP-14. Unresolved `NeuPrtSld` appearance references

**Question.** Which additional owner-qualified `NeuPrtSld` records, if any,
map unresolved appearance item identifiers to their native model-item class,
carrier, and oriented bounded-face uses?

**Known.** Complete two-empty-property `element_colors` rows contain one item
identifier and two ordered color/property slots without a contour or bounded
face selector. Exact topology-reference matches do not require a materialized
surface row. Other fully decoded tables can retain identifiers absent from
all tested visible and nonvisible surface, curve, topology-reference, and
feature-row sets. Those nonmatches establish unresolved references; they do
not prove a different model-item class or exclude an unmaterialized or stale
reference. The public appearance API supports multiple model-item classes,
but does not identify the class of an unmatched serialized value. Slot-to-side
ordering outside solids (TP-13) and nonempty property pointees remain
separate unresolved contracts.

**Need.** We must know those identity and side contracts before promoting
unresolved native appearances onto model faces. A nearest ID, table ordinal,
or unique exported graph shape does not supply that join.

### TP-15. Display side and occurrence ownership

**Question.** Which serialized convention assigns ASCII display color and
placement slots to oriented surface sides, and which reference supplies an
assembly occurrence owner or a nonempty placement-property pointee?

**Known.** A complete uncompressed ASCII `surf_ind_tab` record stores one
`surf_id`, two ordered `surf_color_inds`, and two `placement_ptr` entries.
Declaration numbers and object depth are schema structure, not the carrier
identity. Exact stored IDs can match current topology references without a
materialized surface row. The complete two-empty-placement form has no
additional contour, loop, or bounded-face selector. Equal color pairs do not
identify slot-to-side direction. A topology-reference match does not prove a
complete bounded-face partition, and a coincident integer in another model
does not establish an assembly occurrence. Nonempty placements and compressed
display bodies require their own grammar.

**Need.** We must know those side, occurrence, and property contracts before
transferring display metadata onto final bounded face uses.

### TP-16. Unresolved RGB constants and appearance projection

**Question.** Which RGB-lane evidence fixes `0d`, and which owned row
grammar binds the channels to an appearance and its model-item uses?

**Known.** `creo_prt.md` §1.2 defines RGB `0f = 1`, `18 = 0`, and bounded
predecessor replay within three channels. Complete `NeuPrtSld` bytes
are retained with a typed `color_tab` parser and reference-based appearance
bindings (§1.2, §8.6). RGB `0d` remains unresolved in those rows.
Explicit positive RGB values remain separate from unresolved compact constants.

**Need.** Establish the unresolved constant with independently paired RGB
definitions or controlled RGB changes. Compare all three channels and their
physical tokens without using a shading lane to supply an RGB constant.

**Conflict.** STEP green `.4` covariance does not identify native RGB `0d`.
A component value in another lane does not establish the RGB value. A STEP
color fit cannot replace the native value without an independent row identity.

### TP-17. Other appearance component lanes

**Question.** What scalar value does each undefined token in a non-RGB appearance component lane encode?

**Known.** `creo_prt.md` §1.2 defines field-qualified `diffuse:0f=1`, `transmission:18=0`, and the highlight-vector repeat control. Those meanings do not transfer to other component fields. Complete `NeuPrtSld` bytes preserve the remaining scalar images. The decoder retains established component values on referenced appearance rows (§8.6); unresolved values and directional surface sides remain separate.

**Need.** Establish each unresolved value independently with an exact field/component oracle. API ranges and values in another lane do not identify a token. Keep appearance binding and side selection separate from scalar decoding.

### TP-18. Complete modification-audit event grammar

**Question.** Which complete named and positional grammar recovers each
`mtrack_record_ptr` action payload and its field ownership?

**Known.** `MdlStatus.mod_track_data.rec_arr` is a modification audit trail.
A positional `item_name` starts at the byte after the compact timestamp's
`tm_year`. Repeated same-ID event names do
not select a current native candidate; they project a common operation only when
family, recipe, root schema class, and parent identifier agree.

**Need.** Establish complete bounds and field types for each action-specific
payload and its references. Agreement among same-ID names projects a common
operation, not a current candidate; a current candidate requires separate
current-model ownership evidence.

**Note.** The named prototype and compact six-scalar timestamp form do not
define the complete heterogeneous event union.

### TP-19. Complete loop-array row framing and roster semantics

**Question.** Which enclosing object and auxiliary grammar bounds each
`lo_array` row, and which owned state selects its face-side traversal action?

**Known.** The positional prefix has seven compact integers, including
attributes. The local lane admits three-byte integer images as well as one-
and two-byte forms. Counted object and auxiliary bodies can contain nested
compound closes; the first close is not the enclosing row boundary. A typed
roster and a visible successor orbit remain separate evidence.

**Need.** Consume the complete counted object/auxiliary production and preserve
all complete rows and opaque fields before using a roster as an ownership
oracle. Establish state-to-current-boundary and traversal joins independently;
roster overlap, pointer ancestry, or a possible cyclic rotation is insufficient.

**Conflict.** The prefix reader consumes one- and two-byte attributes with
the same compact-integer grammar as its other fields, but still omits the
three-byte tier and ends a row at the first compound close. A prefix with
attributes `513`, direction `84`, and a next-loop pointer shows that correcting those fields does
not resolve its nested auxiliary body or recover the full declared roster.
Bodies can remain truncated and later rows omitted. Typed row output must
not be treated as a complete framing or current-ownership proof. General row
repair remains blocked on the complete enclosing grammar, rather than a
global retokenization or guessed current-state selector.

### TP-20. Unstatable topological vertex identifiers

**Question.** Which half-edge orbits lie past the one-based topological vertex
identifier width, and what vertex must each such orbit state?

**Known.** `loss.rs` defines `TopologyVertexIdentifierUnstatable`, and
`decode/build/report_losses.rs` leaves such orbits vertexless: their
half-edges carry no incidence. The first dropped orbit is identified by its
seed half-edge curve and side.

**Need.** We must know the identifier width rule and the intended vertex to
restore incidence with stored vertices.

### TP-21. Additional curve-row framing for successor targets

**Question.** Which bounded curve-row productions establish successor targets
that remain absent from the typed `crv_array` graph?

**Known.** `crv_array` stores face and successor references independently for
each side. A complete same-face successor cycle establishes a loop. A null
successor on a non-visible row can close from the unique same-face row whose
stored parameter endpoint matches the exit endpoint. The parameter-body
boundary and six-reference suffix share one framing gate. The complete body
production selects its curve carrier. Incomplete or ambiguous cycles retain
their source references.

**Need.** Establish the complete prefix, parameter-body boundary, and topology
suffix of each missing successor target in its owning namespace. Join those
rows by their stored identities and prove complete same-face cycles before
admitting the face. Complete non-visible parameter endpoints can prove an open
chain's missing link when one same-face row starts at the exit endpoint.

### TP-4065. Visibility flag for non-visible surface carriers

**Question.** Which stored attribute marks a surface carrier in the non-visible
geometry namespace as hidden or construction geometry independently of its
source namespace?

**Known.** Carriers decoded from the non-visible geometry namespace carry no
color binding or visibility flag
(`presentation.non-visible-carrier-visibility-not-stated`); visibility is
distinguishable only from the source object identity.

**Need.** Save a model with one construction plane or quilt visible and then
hidden, and compare the non-visible surface row flags and any display-control
records.

### TP-4065A. Disagreement between stored face sense and loop winding

**Question.** Which stored bit or convention reconciles a decoded face whose
face sense produces a surface normal opposite to the normal given by its loop
winding?

**Known.** After B-rep transfer, geometric checking reports faces whose stored
sense gives the surface normal while loop winding gives the reversed normal,
and closed bodies whose volume readings disagree under orientation checks.

**Need.** Compare the surface-row orientation field, `crv_array` side and
successor order, and `lo_array` attributes on an oriented closed solid with
known outward normals before and after reversing a surface's sense.

## 5. Packed persistence data

### PP-01. Hybrid visibility geometry and scalar values

**Question.** What grammar defines the leading opaque region and the unresolved packed scalar values of a hybrid visibility section?

**Known.** A hybrid section has a clear prefix and an XOR-96 tail of complete eight-slot pcurve rows. Each recovered face identity occurs in the independently expanded persistence roster. Complete successor joins preserve face ownership; endpoint continuity distinguishes packed `e4 = 0` from the ordinary lane's one. The `0a = 0`, `1`, and `-1` rivals produce identical continuity outcomes and do not select its value. The leading region and the undefined three-, seven-, and eight-byte scalar images do not define geometry. Opposite endpoint slots do not all have equal form populations, so that claim is not a field-role proof.

**Need.** Establish the Source-owned tail start and count, the leading-region record or compression grammar, and independent numeric or chart oracles for each undefined scalar form. Preserve the bytes and abstain from neutral geometry until those inputs are complete.

### PP-02. `SolidPrimdata` positional strip replay

**Question.** Which complete positional class-84 body grammars and primitive scalar forms define each strip set?

**Known.** `creo_prt.md` §8.4 defines record-local cumulative intervals and winding reset. A strip does not continue across records. Compact and array-framed positional replays retain cumulative boundaries, fixed attribute fields, and XYZ position arrays. The position-only profile and the interleaved normal-position profile have different attribute tuples and size accounting. Neither `obj_type=84` nor `num_offsets` supplies the strip count. A bounded nine-slot position body can retain an unresolved three-byte scalar without defining its numeric value.

**Need.** Complete physical framing must establish each positional cumulative-array extent and position count, including multiple-strip forms, before numeric geometry admission. Unresolved primitive scalar values and display placement require independent definitions.

### PP-03. Complete positional primitive-owner framing

**Question.** Which complete nested field trees delimit positional `pgl_segref` rows and their primitive containers, and which independent ownership rule associates a resolved display object with analytical geometry?

**Known.** `creo_prt.md` §8.4 defines the named row's display reference and its table/class/ordinal domain. The primitive decoder has no typed persistent-reference resolver or owner attachment. The bounded raw reference permutation and identifier correspondences do not prove complete nested row boundaries or a general face join.

**Need.** Establish complete positional row and nested-array boundaries before primitives inherit display references. Resolve missing or ambiguous tables, handles and row ownership conservatively. Prove a unique same-model geometry association separately; reference-like bytes inside opaque primitive payloads and equal numeric identifiers do not supply it.

### PP-04. Expanded `SolidPersistTable` row bodies

**Question.** Which complete named-prototype field trees bound each persistent object row and its nested arrays, including polymorphic shader bodies?

**Known.** `creo_prt.md` §8.8 defines the bounded table/class/ordinal reference domain, named row zero, handle-name variants, and separate segment identifiers. Handle class differs from concrete row type. The container expansion retains the payload; the decoder has no typed PGL object graph or persistent-reference resolver. Recognized common headers alone do not prove full row boundaries.

**Need.** Establish complete field-tree grammars for the object classes and host-prefix variants, including nested reference ownership. Preserve ordered rows and duplicate stored IDs. Missing or ambiguous table/class selection, absent GPU membership, and unresolved model/occurrence/display placement must remain explicit. Nonzero and multiple-table cases remain unverified; a bounded selector is not a production parser.

### PP-21. ND header intervening token

**Question.** What does the first intervening decimal token of the `#UGC:2` header line, `800` or `802`, declare?

**Known.** `creo_prt.md` §1.1 "These ND header forms use the same section-directory grammar." lists both values; `12.4.1.0` and `12.4.5.0` headers of one release store different values.

**Need.** We must know the declaration to classify a header that stores another value.

### PP-05. Physical `DEPDB_DATA` semantic ownership

**Question.** Which complete physical persistence bodies, beyond empty roots, establish feature, section, unit or model-metadata ownership?

**Known.** A complete physical `DEPDB_DATA` root can be empty. In a model with an empty root, the surface, curve, section and recipe labels belong to other indexed sections. This establishes the boundary of an empty root, not that every physical root is empty or a replacement owner for every implemented value grammar. The visible-geometry and namespace-census readers do not borrow physical `DEPDB_DATA` when `VisibGeom` is absent or sparse; newly refused geometry-looking sections retain their complete physical bytes with an explicit untyped-owner warning. Failed expansion retains its existing precedence.

**Need.** Establish source-owned complete grammars and audit the remaining physical feature/operation, section, model-name and unit readers before further semantic admission or quarantine. Preserve unknown physical variants and original offsets. Authored composition fixtures and an encoding-family name are not native ownership evidence; fixture relocation requires a proved producer grammar.

### PP-06. Compressed `DispDataTable` substrate

**Question.** Which encoding and initial state expand the `DispDataTable`
bodies whose `1f 9d 10` prefix is followed by invalid ordinary LZW codes?

**Known.** A non-block `1f 9d 10` stream starts with a nine-bit literal code
and dictionary slots `0..255`. A first code of 480 violates that state; a later
code beyond the next free dictionary slot also violates it. These failures can
occur in complete TOC-bounded bodies whose two stored checksum lanes agree.
Successful ordinary streams in the same container do not select a different
dictionary for such a body. The TOC tag `c` is a candidate discriminator;
it does not define a compression algorithm or initial dictionary. Matching
payload checksums do not validate the declared expanded length. The stored
bytes remain opaque.

**Need.** Establish whether the TOC tag selects an encoding, define its
complete decoding state, then verify
the declared output length and a fully consumed record grammar with an
independent decoder. A partial output, valid magic prefix, or printable run
does not establish the substrate.

**Note.** This body variant occurs in saves from every release from Creo 7
through 13. The Creo 7 through 11 streams fail with invalid or incomplete LZW
framing; the Creo 12 and 13 streams reach an undefined code. Other compressed
sections expand with the defined Unix-compress grammar. Need a complete
dictionary and width-state proof with synthetic streams before applying that
grammar to this variant or changing the common decoder.

### PP-07. Compressed `DispDataTable` geometry binding

**Question.** Which fields bind decompressed `DispDataTable` rows to model geometry?

**Known.** The compressed stream contains display data in a namespace separate from material face instances.

**Need.** We must know the binding to apply display data to the correct entities.

### PP-09. Neutral family-table semantics

**Question.** Which family-table item types represent neutral parameters, dimensions, feature states, active instances, and configuration values?

**Known.** `creo_prt.md` §8.3 defines the legacy object graph, ordered `items` and `instances` arrays, ordinal value join, complete row fields, and typed value forms 50, 51, and 52. The decoder retains a complete joined table in the native `configuration_driver_tables` arena.

**Need.** We must map the complete table columns and instance state to neutral configuration, parameter, feature-state, and active-configuration records without assigning a meaning to an item type or visibility flag that the source does not establish.

### PP-13. Legacy persistence bodies

**Question.** What type and value grammar does each legacy ASCII `@<name>`
field declaration select, and how do its object references and arrays compose
the geometry, topology, and design-history graphs? What record grammar applies
to named legacy sections that do not begin with an attribute declaration?

**Known.** `creo_prt.md` §1 defines the complete legacy ASCII layout
discriminator, its outer `P_OBJECT` boundary, its decimal schema token, its
product-release banner forms, and its monolithic and named-section forms. The
named-section directory defines banner-relative offsets and stored extents.
Attribute declarations and value rows use section-local identifiers; an
immediately following `$` row continues a value payload.
The unique type-10 `principal_sys_units` scalar selects either millimeter or
inch coordinate lengths; inch lengths scale by `25.4` to canonical
millimeters.
Type 1 selects signed decimal 32-bit integer scalars and dimensioned run-length
arrays. Type 2 selects finite IEEE-754 binary64 scalars and dimensioned
run-length arrays with the compact hexadecimal grammar in `creo_prt.md` §1.
Type 0 selects null, arrow, inline, and dimensioned-array object nodes; row
depth supplies their scoped ownership tree.
Type 10 selects null and byte-string scalars and direct-row arrays. The first
array extent gives the number of string rows; later extents do not multiply
that count. Valid UTF-8 strings transfer as text, and other encodings retain
their exact bytes.
Type 3 selects nullable byte-string scalars. Type 4 selects byte-string scalars
without a null token. Neither type uses continuation rows.
Type 6 uses the type-2 compact-real scalar and array grammar. Types 5, 7, 9,
and 11 use unsigned decimal 32-bit scalars and dimension-complete run-length
arrays; their one-element arrays can store the element in a direct child row.
In `Sld_VisGeom.active_geom`, a complete direct-child `crv_array` object has
one `crv_id`, `type`, `feat_id`, signed two-element `crv_pnt_dir`, two
`crv_hdr_geom_ptr` face references, and two `next_crv_hdr_ptr` successor
references. A complete `[N,4]` `crv_pnt_arr` type-2 array uses its first and
last rows as the two endpoint pairs in the adjacent face charts. These rows
join the native half-edge and face-loop graph when all carrier and vertex
admission invariants hold.

**Need.** We must know the semantic axis order of multidimensional type-2
arrays outside the settled geometry records, the character set of string
payloads that are neither UTF-8 nor proved EUC-JP, type-10 continuation
semantics, the meaning of a nonzero `Sld_BasicData.fixed_model_eps`, remaining
geometry and design-history graph joins, and non-attribute section grammar to
transfer the rest of legacy persistence.

### PP-22. Binary geometric-tolerance array framing

**Question.** Which serialized length or terminator bounds each binary
`geom_tol_array` element and its nested fields?

**Known.** `creo_prt.md` §8.9 defines the array header, the named prototype,
the leading positional fields, the `value_string` and `tol_text` arrays, the
placement, and the attachment prefix. A typed positional row is located by
its complete leading fields and its unique annotation slot. The bytes after
the attachment's `att_offsets` array contain `view_id`, `point`, `vec`,
`private_attribute`, `datum_refs`, `frame_datum_refs`, and `drfs_data` fields
before the next row. A named row can carry `prim_dtm_string`,
`sec_dtm_string`, `ter_dtm_string`, and `frame_level_datum_refs`.

**Need.** Establish the production that ends a row after its attachment.
Consume the datum fields of each row to transfer its datum and target
references. Establish the rule that omits the `value_string` count: the
observed rows without a count follow a row with the same count. Establish the
named-prototype `tol_text` form with more than one element.

**Note.** Boundary tests gave these results:

1. A dimension-style `symbol` field marks the end: the binary windows contain no such field.
2. `owner_id` ends the text row: six text fields follow it.
3. The `dtl_named_item` or `dtl_item` `e2` ends the element: tolerance fields follow both.
4. The `tol_text` array count bounds the element: parent fields follow the counted text.
5. The placement compound opener ends the element: pointer and datum fields follow it.
6. ASCII `profile_ends` ends the binary element: further binary fields follow it.
7. The `datum_refs` count ends the element: sibling datum arrays follow it.
8. The `f8` count is the number of occupied rows: null slots occur in the array.
9. A `drf_id` frame is required to locate subsequent prefixes: typed prefixes with matching annotation owners and neutral values also occur after null `drfs_data`.
10. The `dtl_item` `name` is always `e1`: empty NUL-terminated names occur in named and positional rows.
11. A positional `value_string` stores one bare string: composite rows store `f8 02` and two strings, and the next row omits the repeated count.
12. A positional `tol_text` array has one element: composite rows store one element per frame line with one owner slot.
### PP-23. Geometric-tolerance datum identities

**Question.** Which native records bind tolerance datum labels and frame
references to datum identities and datum features?

**Known.** A tolerance attachment can carry `datum_refs`,
`frame_datum_refs`, and a null `datum_def_id`. Its `ref_info` identifiers can
also occur in both vertex and feature-entity namespaces. A numeric match to
either namespace leaves the datum reference unresolved. A depth-bounded ASCII
`datum_refs_array` contains counted `gtol_dtm_xar2` groups. The same reference
group can occur on tolerances with different feature owners. A group can
include identifiers both present and absent in the vertex arena. An ASCII
`Sld_FullData` root can also own a `gtol_datum_def` array with `datum_type`,
`datum_id`, `feat_id`, and `dim_id` fields. A reference's `datum_type` and
`ref_info.ref_id` can match a row's `datum_type` and `datum_id`.
`creo_prt.md` §8.9 defines the leading fields of the datum-definition and
datum-tag rows. The decoder assigns later definition rows to counted slots,
including null slots separated by class references, and joins each tag to its
definition through `dtm_def_id`. Row-prefix boundaries remain assumptions. A type-`5`
leader uses the targets of the annotation dimension in that slot. Tolerance
datum labels join datum identities by equal label.

**Need.** Establish the end of a datum-definition row independently of prefix
and slot-count agreement. Establish the namespace of `note_att` type
`64`. Establish the section that owns a type-`5` slot. Connect the
`ref_info` references of a tolerance to the datum tags.

**Conflict.** The definition-row prefix search can encounter bytes in nested
`p_ldr` data; the row count is the only check of the slot assignment.

**Note.** Identity tests gave these results:

1. Each `ref_info.ref_id` selects a vertex: a reference group contains vertex hits and misses.
2. Each `ref_info.ref_id` selects a feature directly: tested identifiers do not join the feature arena.
3. `ref_info.type` selects the namespace: the observed references share one type value.
4. Binary datum-definition keys join reference identifiers: the prototype and positional candidates carry null key fields.
5. Reference identifiers select tag slots: candidate identifiers differ from tag definition slots.
6. `dtm_def_id` selects the tag's own slot: the two ordinals can differ.
7. The first prototype's `dtm_def_id` selects the first populated definition slot: the values agree.
8. A count of `e3 01 f6 f6 f6 e3` candidates proves their slot ordinals: nested leader data can contain the same markers.
9. Only the prototype definition carries a leader: every later definition row replays `p_ldr.note_att`.
10. A later tag row's `attributes` is the one-byte `01`: two-byte values such as `a0 81` occur.
11. Every definition leader selects a surface: leaders of types `5` and `64` occur.
12. A type-`25` definition leader selects the datum feature: every attached surface whose carrier decodes equals the STEP-twin datum face carrier.
13. A type-`5` definition leader selects a `dim_array` slot: the slot's dimension references cylinders coaxial with the STEP-twin datum face.
### PP-24. Geometric-tolerance attachment targets

**Question.** Which pointer and nested attachment types select dimension,
curve, surface, and bounded-face targets for a geometric tolerance?

**Known.** A type-1 `gtol_place_ptr` selects a dimension slot that names
the tolerance in `gtol_ids`. Dimension and geometry identifiers can overlap.
A surface reference can resolve without a bounded face. A type-2 placement and
its type-`25` attachment store the same surface identifier; the decoder uses
the surface's unique bounded face and records the inference. `creo_prt.md`
§8.9 defines the two attachment links of an annotation dimension. The decoder
uses the faces of two surface links, the visible faces on the carrier of an
`ActDatums` cylinder link, or for two distinct edge links each
edge's face that the other edge does not bound, and a type-1 tolerance uses
the targets of its dimension; it records both inferences. A dimension link
whose identifier names a `VisibGeom` surface with faces and also an
`ActDatums` surface selects no target, as in the plane-lookup rule of
`creo_prt.md` §6. A tolerance link or a datum leader with such an identifier
uses the unique `VisibGeom` face. A tolerance link and a datum leader also use
the one visible face on the carrier of an `ActDatums` cylinder. The decoder
records each ambiguous link with
`pmi.target-namespace-ambiguous`. Attachments of type
`16`, tolerance attachments of type `1`, and a dimension whose two links name
one edge remain unresolved. A type-4 placement names the frame above it. A
type-5 placement repeats the selected dimension slot in its type-5 attachment.
Both target joins are assumptions charged to `pmi.tolerance-target-inferred`.

**Need.** Establish the native record that states a dimension's measured
features before transferring an edge reference as a face target, and the
target semantics of the unresolved attachment and placement types. Establish
which section a type-`25` identifier selects when both sections define it.
Establish note leader forms with `note_att` type `42`, multiple `ldr_paths`,
and end-attachment types other than edge `1` and surface `25`. Establish the
symbol-definition and symbol-leader records selected by a type-`4c` annotation.
Establish which ordinary `Notes` rows are live when no annotation element
selects them; stored duplicate note texts can have separate row slots.
Establish the attribute text limit and prefix-agreement rule with controlled
notes that change line wrapping, dimension references, and text length.

**Note.** Attachment tests gave these results:

1. A type-1 pointer selects a zero-based dimension slot: the selected dimensions link back to their tolerances.
2. A type-1 pointer selects a one-based dimension slot: the preceding slots lack those backlinks.
3. A feature identifier uniquely selects the dimension: feature identifiers repeat.
4. A dimension selects at most one tolerance: a dimension can have two reciprocal links.
5. A type-2 pointer selects a dimension slot: tested identifiers exceed the dimension array bounds.
6. A type-4 pointer selects a reciprocal dimension: the tested in-range slots lack backlinks.
7. A class reference states an inline attachment type: the byte after a positional `e3` is the replayed `type` field, and a class reference uses `f7`.
8. A `c0`-prefixed placement identifier is a separate lane: it is a three-byte compact integer.
9. A dimension feature identifier selects the position target faces: a dimension that locates position targets can store a null `feat_id`.
10. The dimension distance selects the position target faces: four native face pairs can match one dimension distance.
11. Only a flatness tolerance's type-`25` attachment selects its target: perpendicularity, profile, runout, and position attachments select the STEP-twin target surface.
12. A dimension's edge links name its target faces directly: each edge bounds the face shared by both links and one STEP-twin target face.
13. A dimension's `p_sld_info` always starts with its owner fields: a class reference can precede them.
14. A type-`25` link always names a `VisibGeom` surface: size dimensions link `ActDatums` cylinders, and the visible faces on those carriers are the STEP-twin dimension targets.
15. One surface identifier space spans `VisibGeom` and `ActDatums`: `creo_prt.md` states that an `ActDatums` cylinder number and a plane number do not join the other namespace by number.

16. A type-4 placement names a dimension: stacked frame slots belong to
`geom_tol_array`; a cyclic or ambiguous join establishes no target.
17. An unselected type-2 note can be omitted as a duplicate tolerance frame:
row type alone does not establish that it duplicates a transferred frame.
### PP-25. PMI attribute units

**Question.** How does a nonempty neutral attribute `unit` field affect its
PMI numeric value?

**Known.** Neutral attribute rows carry a unit field. PMI attributes with an
empty unit field use the principal model length unit for length values. For a
nonempty unit field, the decoder uses the model length unit or stored radians
and records that assumption.

**Need.** Compare nonempty PMI unit fields with independently measured values
to establish their conversion and precedence over the model unit.

### PP-26. Limit attribute form of other releases

**Question.** Which saving releases other than Creo 4 and Creo 10 store
`PTC_DIM_LOWER_LIMIT` and `PTC_DIM_UPPER_LIMIT` as absolute bounds, and which
store them as deviations from the nominal? Which header form states the
release of a Creo 4 save?

**Known.** `creo_prt.md` states the absolute form for banner release 10 and
the deviation form for banner release 4. For another release, or a file
without a `#Creo  TM` banner release before its first TOC, the decoder reads
the attributes as deviations when both values lie nearer zero than the
nominal and as absolute bounds otherwise. When that form gives no valid
tolerance and the other form does, the decoder uses the other form. It charges
`pmi.dimension-limit-form-assumed` when the tolerance reads the limits.

**Need.** Dimensions with known limits in saves from Creo 1 through 3 and from
Creo 5 and later other than Creo 10, the header of a Creo 4 save, and a Creo 4
one-sided limit tolerance to show the sign of a deviation that is not
symmetric.

### PP-27. ISO general tolerance tables in a binary model

**Question.** What form do the ISO tables of `iso_tol_tbls_ptr` have in a
binary `tol_default_ptr` record?

**Known.** `creo_prt.md` §8.11 states the binary record with a null
`iso_tol_tbls_ptr`, the binary record with no class, and the tables of a legacy
ASCII record. A binary record with a class stores the complete `p_general`, and
its cells are scalars of the attribute real lane.

**Need.** The framing of the rows and the cells of `p_general`. Without it a
binary record with a class states no linear rule.

### PP-4071. Validity of a stored mass result

**Question.** Which stored state shows that the mass, volume, centre of mass, and
inertia of `BasicText` are calculated for the current geometry?

**Known.** `BasicText.p_calc_obj_mp` stores integer `revnum`, scalar objects
`mass`, `volume`, `aver_density`, and `surfarea`, and arrays `cg` and `inertia`.
Each scalar object has integer `attr` and real `value`. `mass_prop_ptr` stores
its scalar measures directly and uses `vrevnum` for the volume revision.
A null revision with zero measures states no calculated result. A revision or
nonzero measure does not establish that the result uses the current geometry.

**Need.** Save one part after a mass calculation, then change its geometry and save
it again without a calculation. Compare `revnum`, `vrevnum`, and each `attr` with
the stored geometry revision, and compare the units of each measure with
`unit_arr`.

### PP-4072. Origin, unit identifier, and name of a `LargeText` symbol

**Question.** Which bits of `attr` state that the program made a symbol? Which
unit does each `unit_id` name? Where is the name of a symbol whose `name` is
empty?

**Known.** `creo_prt.md` §8.12 separates the parameters of the part by table,
`sym_class` 39, and the bits `0x00088000` of `attr`. It reads `unit_id` 0 as inch and
8 as millimetre: these are the readings that agree with the thread text of a hole
table, where the pitch and the diameter occur as numbers and in the thread name. A
symbol with an empty name can hold text, and the decoder leaves it out.

**Need.** Save one part before and after each of these changes, and compare the
symbol rows: add a parameter, designate it, set its unit to each available unit,
and add a parameter through a hole table. A table in the file that names the unit
identifiers or the empty names also answers its part of the question.

### PP-4065. Other `#UGC:2` intervening tokens and model-kind suffixes

**Question.** What do `#UGC:2` intervening decimal tokens outside `800` and
`802` declare, and which record rules differ for slash-qualified model-kind
tokens?

**Known.** Beyond `800` and `802` (`PP-21`), `#UGC:2` headers store `-1`, `0`,
`803`, `804`, `805`, `811`, and `817` at the intervening token position. The
model-kind field also takes slash-qualified forms such as `PART/SCAN_SET`,
`ASSEMBLY/SUBST_INTCHG`, and `ASSEMBLY/ASSEM_MFG`, and `DRAWING`.

**Need.** Controlled saves from successive releases and model subtypes
comparing the `#UGC:2` header line and the section directory layout.

### PP-4065A. Early `#P_OBJECT` binary layout discriminant

**Question.** Which header or TOC discriminant selects the layout of binary PSB
containers that carry `#P_OBJECT` / `#END_OF_P_OBJECT` and section names such
as `#BasicData`, `#BasicText`, `#GeomDepen`, `#DispCntrl`, `#DisplData`,
`#LargeText`, `#FamilyInf`, and `#VisibGeom`?

**Known.** The layout selector recognizes `DEPDB_DATA` with a `p_dep_db` root
record, `ND:` section-name decoration, and legacy ASCII `P_OBJECT` frames.
Containers using bare `#`-prefixed section names without `DEPDB_DATA` or `ND:`
match none of these discriminants and emit `source.dialect-unverified`.

**Need.** Document the complete header, TOC framing, and payload encoding of
these bare `#`-prefixed sections relative to `DEPDB` and `ND:` layouts.

### PP-4065B. General tolerance `standard` codes other than `0` and `1`

**Question.** Which tolerance standard does each `tol_default_ptr.standard`
value other than `0` and `1` select, and what record fields define its linear
tolerance table?

**Known.** `crates/cadmpeg-codec-creo/src/general_tolerance.rs:125-143` and
`266-288` decode `standard = 0` (by decimal places) and `standard = 1` (ISO
2768, with no class or text ISO 2768-1 table 1). Any other `standard` value
leaves the linear general tolerance unstated
(`product.general-tolerance-unresolved`).

**Need.** Save a part with each selectable general-tolerance standard enabled
(for example ANSI, ASME, DIN, or custom tables), and compare
`tol_default_ptr.standard` and the following table fields.

### PP-4065C. Unresolved section dimension `dim_type` quantity codes

**Question.** Which physical quantity (length, angle, radius, diameter, or
other) does each unmapped section dimension `dim_type` value store?

**Known.** Section dimension parameter projection leaves `dim_type` codes
outside the mapped set native (`design.parameter-kind-unresolved`), including
codes `7`, `8`, `13`, `14`, `20`, `22`, `41`, `42`, `44`, `72`, `85`, and
`128`.

**Need.** Save one sketch containing a controlled dimension of each Creo
dimension kind (linear, radial, diametral, angular, arc-length, chamfer,
coordinate, ordinate, and reference) and record its stored `dim_type` and
unit.

## 6. Assembly component table

### AS-01. Other `ee` frame-slot fills

**Question.** Which bytes fill an `ee` frame slot whose third explicit byte is
not `ff`?

**Known.** `creo_prt.md` §9.1 "All frame slots use one scalar lane." defines
`ee b0 b1 ff`.

**Need.** A row with another `ee` form ends the component table, and the rows
after it do not transfer.

### AS-02. Other frame-slot tokens

**Question.** What do the tokens that `creo_prt.md` §9.1 does not list store
in a frame slot? These include the `03` constant form, constant selectors
other than `04`, `0c`, `0f`, and `10`, and the tokens `e9` and `ef`.

**Known.** `creo_prt.md` §9.1 lists the defined frame-slot tokens.

**Need.** A row with one of these tokens ends the component table, and the
rows after it do not transfer.

### AS-03. Family-table instance rows

**Question.** Which model file and instance does a component row reference
when `family_name` differs from `name`?

**Known.** `creo_prt.md` §9 defines the referenced file when `family_name`
equals `name`.

**Need.** Such a row transfers with an unresolved prototype.

### AS-04. Non-null `tha_ref`

**Question.** What grammar does a `tha_ref` value other than the null `e1`
use, and what does it reference?

**Known.** `creo_prt.md` §9 defines the null `tha_ref` value (`e1`) and notes that saved assemblies can omit the named `tha_ref` field or the positional null byte (`crates/cadmpeg-codec-creo/src/assembly.rs:304-306, 337-339`).

**Need.** A row with another value ends the component table.

### AS-05. Other component types

**Question.** Which models do component `type` values other than `01` and
`02` reference?

**Known.** `creo_prt.md` §9 defines type `01` as an assembly and `02` as a
part.

**Need.** A row with another type transfers with an unresolved prototype.

### AS-06. Component `ConfigName` attribute and owner type

**Question.** Does a component-owned `ConfigName` attribute always name a
family-table configuration of the referenced model, and which component owner
types can carry it?

**Known.** `creo_prt.md` ?9 defines the `ConfigName` row syntax and treats a
row with `ref_type = 0x027b` as component-owned: the transfer records its
text as the occurrence's named configuration, leaves the component name as the
occurrence name, and charges `assembly.configuration-name-assumed`. A
controlled save that changes only the selected configuration has not settled
whether the text always selects a family-table configuration or whether other
`ref_type` values can name a component.

**Need.** Save one assembly with a component switched between two known
family-table configurations and one attribute named `ConfigName` owned by a
non-component object; compare the attribute rows, `ref_id`, `ref_type`, and the
resolved component, then switch the component back and save again.

### AS-4065A. Assembly component placement constraint records

**Question.** Which records store component placement constraints (coincident,
distance, angle, parallel, normal, offset, or fixed) in binary `.asm`
containers, and how do their references name parent and child geometry?

**Known.** The `NeuAsmSld.members` table transfers only each component's rigid
frame (`e1`, `e2`, `e3`, `origin`); placement constraints are not decoded
(`assembly.constraints-not-transferred`). A legacy ASCII component feature
stores its constraints in the object array `place_rec_ptr.place_instruction_ptrs`.
Each element holds an integer `type`, a real `offset`, an integer `dim_id`, and
the references `geometry1_id` and `geometry2_id`. `geometry1_id` identifies a
surface of the assembly. A component can hold three elements that reference
three assembly planes: the normal of each plane is parallel to one axis of the
placed component, and the component origin lies on the three planes. The values
of `type` have no defined meaning.

**Need.** Save a two-part assembly with one mate changed at a time (coincident,
distance with a known offset, angle with a known value, and fixed) and compare
the assembly sections outside `NeuAsmSld.members`.

### AS-4895. Legacy components that are not placed

**Question.** What does a legacy ASCII component feature with
`dat_ptr(comp_data).placed_flag = 0` state about its position and its use in the
assembly?

**Known.** `creo_prt.md` §9.2 defines a component with `placed_flag = 1`. A
component with `placed_flag = 0` can store an identity `place_rec_ptr.local_sys`,
one placement instruction of `type` 4050 with `geometry2_id = -1`, a nonnull
`model_ptr.simpl_rep`, and an `alumni_info.moved_comp` object. The `bom_count`
of its model in `P_object.depend` does not include it.

**Need.** Save one assembly with a component that has no placement constraints,
then move that component by a known translation and save again. Repeat with a
component that a manufacturing step adds. Compare `placed_flag`, `local_sys`,
the placement instructions, `moved_comp`, and `bom_count`.

### DE-41. Round edges that a later feature consumes

**Question.** Which edge does an `edgs_affected` identifier select when the transferred body holds no edge with it and no `crv_array` topology row carries it?

**Known.** A round's `edgs_affected` roster can list an identifier that no edge of the transferred body carries and that no `crv_array` topology row carries. The roster stores that identifier in its source order beside identifiers that the body or a topology row carries.

**Need.** A stored state of the selected feature's input, or a stated join from the identifier to a face pair of the input body, that establishes each consumed edge without choosing by adjacency or order.

### DE-50. Placement of a class-923 datum plane without a prototype

**Question.** Which bytes place a class-923 datum plane whose `NovisGeom` plane row states no prototype or a prototype `local_sys` that the plane-frame rule does not admit, or whose feature owns no plane row?

**Known.** `creo_prt.md` §6 places a class-923 datum from an owned plane row, a complete definition `local_sys`, or the prototype `local_sys` of its `NovisGeom` plane row. Section 8.13 also places a datum from agreeing `FeatDefsDtm` frame copies and reads checked principal-plane, signed-offset, and two-plane alignment inputs. Other instruction combinations retain unread inputs. A later `NovisGeom` plane row of a datum feature can hold two scalar runs and a positional frame. The ten expanded envelope slots can all be zero while the frame has a nonzero origin. Such an outline and frame do not state one agreed plane. A complete counted plane row with a valid matrix and an agreeing outline supplies its stored plane directly. Some datum features own no plane row at all. A parent table can identify more than one resolved plane with different normals. Two zero scalar slots do not select a normal or identify a signed distance constraint. A body plane through the origin does not supply that reference selector. A prototype outside a complete counted row bound has no unique row association; a bound prototype still requires an admitted `local_sys` frame.

**Need.** Separate controlled saves for an absent owned plane row, an all-zero `NovisGeom` envelope with a nonzero frame origin, and a prototype frame outside the admitted plane-frame grammar. Build one datum parallel to one resolved parent plane. Save at zero offset and at two distinct signed offsets with the parent fixed. Then translate only the parent and save again. Compare the datum definition, dimension owner, parent-reference table, counted plane-row bounds, prototype frame, and body-face plane equations. Repeat with the datum normal reversed and with a second parent constraint. These changes must distinguish an absolute plane coordinate from a signed parent-relative distance and identify the reference that selects the parent and its orientation.

### DE-52. Depth, direction and end condition of a protrusion that has only an operation state

**Question.** Which bytes state the profile, direction, depth and end condition of a Protrusion whose feature id appears only in the `MdlStatus` operation-state list?

**Known.** Such a Protrusion owns no feature definition, section transform, entity table, feature row, geometry table or surface row. Later features own the surface rows and definitions of the body. When the operation-state record admits the `protextrude` recipe, the decoder states the operation as an extrude with its output and leaves profile, direction, span and origin unstated; an operation name alone, with no admitted recipe, leaves the feature Native (`creo_prt.md` §6). An extrude whose section definition and cap-plane or other resolved extent evidence exist states a depth, direction and end condition that equal the body's face offsets along the sketch normal. Other recipe-only extrudes, such as a `cutextrude` operation state without a resolved definition or cap planes, can also leave direction and extent unresolved.

**Need.** A part with one extruded protrusion, saved first with the depth at a known value and again with a second value, so that the changed bytes show which record holds the depth for such a protrusion. A model in which the first protrusion owns its definition would also show whether the missing records follow from a later regeneration.

### DE-53. Edges that a round or chamfer replaces

**Question.** Which fields distinguish chain seed references from expanded replaced-edge sets, assign edges to dimension sets, and name an input edge without a unique earlier topology row? Does the boundary-comparison assumption hold for closed edges and seams?

**Known.** `SpecTopolRefs.edge_refs` stores the input edge identifiers and establishes the positional array class in its `AllFeatur` stream. `contours` stores each changed face's removed and inserted boundaries, with counts repeated across boundary bodies and feature rows. The decoder assumes that a replaced edge occurs on two distinct removed faces, on no inserted face, and has no newly inserted edge shared by the same pair. The comparison can return a strict superset of the stored input references. Stored references take precedence; a missing stored member charges a conflict. Null inserted boundaries retain removed-face incidence. Closed boundaries and seam uses have synthetic coverage; their selection semantics still need controlled saves. A unique earlier topology row supplies the input join; historical rows can retain native picks. The affected-edge roster remains native data and supplies no round or chamfer selection.

**Need.** Save a round and a chamfer with tangent propagation disabled and enabled. Add a second edge set with another size, then edit only that size. Compare input references, dimensions, and contour changes. Repeat with a closed circular edge, a seam used twice by one face, and a blend that consumes a support face. Add a later feature that consumes one selected edge to identify its persistent reference.

### DE-55. Placement of a positional section without a section placement record

**Question.** Which bytes place the section of a class-911 hole feature whose positional definition stores no section placement record, and which coordinate system its section-location frame belongs to?

**Known.** A class-911 keyed definition entry begins with a model-space frame. The frame moves with the hole and states its placement. Without a profile-length instruction, its origin is the start and its z column is the drilling direction. With a profile-length instruction, its y column points out of the bore and its origin lies at the profile end, on the wall when a drill-point instruction is present. The positive bore diameter then gives the radial correction along the x column. The stored profile length along +y gives the start; −y is the drilling direction. A positional section can also store a section-location rotation with zero origin and no section placement record. That inner frame alone states no sketch plane, flip or reference rows.

**Need.** Save a hole with a positional section on a face, move it by a known offset, then move it to a different face. Compare the section-location rotation, entry frame and section coordinates. Determine the map from that section's coordinates to the entry frame, and the sketch-plane and reference inputs needed to state its editable section transform.

### DE-56. Hole state rows that own no geometry

**Question.** What construction does a `Hole` operation-state row describe when no generated-entity table, surface row, curve row, or dimension table of the model names its feature?

**Known.** The decoder reads a `Hole` feature with its stored name, and its diameter, depth, head, bottom, and axis stay unread. The body holds no surface, edge, or datum cylinder that the feature owns. A hole feature of the same model that owns geometry reads fully.

**Need.** A model with one hole, saved once as made, once with the hole feature suppressed, and once with the hole feature failed by deleting its placement reference, so that the changed bytes show which state the row stores.

### DE-4494. World-coordinate signs in the other positional surface-row productions

**Question.** Do the token walk of positional surface-row bodies and the round-envelope frames give eight-byte `2d` and `46` scalars the signs that `creo_prt.md` §2.3 states for plane and cylinder envelopes?

**Known.** `creo_prt.md` §2.3 reads `2d` as positive and `46` as negative in the chart bounds, outline corners and local-system origin of positional plane and cylinder rows. The decoder's token walk over a positional surface row still reads `2d` as negative and `46` as positive, and some round-envelope frames take their corners from those tokens. Cone, torus, sphere, spline and fillet rows have no envelope that was checked against their surface.

**Need.** One part with a rounded edge, a cone and a torus whose outlines span both sides of the origin in each axis, saved at two positions that differ by a translation along all three axes, so that each stored coordinate changes by a known signed amount.

### GS-5204. Curve-body scalar lanes and competing suffixes

**Question.** Which complete owned productions select one scalar lane for all
curve-body slots and separate counted chart samples from cap-circle points?

**Known.** Complete eight-slot endpoint frames and complete four-column sample
runs can select one competing topology-suffix start without a materialized
face. Token-boundary `0d` is positive one quarter in endpoint and two-chart
bodies, and repeats inherit that value. The remaining curve readers retain
field-specific constant replacements, grouped scalar forms, and cap-circle
point productions. Raw type `05` alone does not select an endpoint grammar.
A complete scalar extent does not establish a carrier placement or an arc's
side. Successor and predecessor links can constrain suffix faces independently
of a scalar extent, but unresolved or competing links do not select a row.

**Need.** Save controlled curves with each remaining constant replacement,
filled scalar, and raw-type-05 body. Change one parameter at a time and retain
complete row bounds. Establish chart agreement and independent edge placement
for each production before unifying scalar lanes or classifying divided bodies.

### DE-4497. Designated-area reference entries outside the sketch-loop grammar

**Question.** Which operands do other reference types in a class-`1242` list state?

**Known.** A positional feature list has a counted name array. Type `180` with attribute `00` names a loop and type `62` with attribute `08` names a curve. Both repeat the source feature and entity identifier. Other entries can occur between the loop and curve entries. Their operand roles remain unread.

**Need.** Save a designated area with one loop, then change only its support face, then only the loop count. Compare the reference entries.

### DE-4498. Operands of class-only surface splits and ribs

**Question.** Which fields state the region boundary, the dividing-tool role, and the rib wall and growth?

**Known.** Class `962` relates a new surface to an earlier surface with a state-`00` class-`214` entry. A type-`3` reference names a sketch but stores no tool-role tag. Class `1266` has the same surface relation. Class `920` owns rib surfaces and a section; no read field states its thickness, side or growth.

**Need.** Save a face division, a separate surface region, and a rib. Change only the tool, then only the kept side for the splits; change only thickness, side, and growth for the rib. Compare rows and reference lists.

### DE-4499. Cosmetic-thread extent and nonmetric symbol units

**Question.** Which fields state a cosmetic thread's length, hand, standard, and symbol units outside a metric millimetre model?

**Known.** Class `1070` owns one boundary-type-`01` cylinder. Its feature symbol set has real `MAJOR_DIAMETER`, `MINOR_DIAMETER` and `PITCH` values and logical `METRIC`. Surface references can include datum planes with nonzero attributes. Their start and limit roles have no read tag.

**Need.** Save a cosmetic thread, then change only its length, hand, standard, start plane and model units in separate saves. Compare symbol sets and references.
