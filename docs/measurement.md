# Measurement

`cadmpeg-measure` measures decoded models in model space (or occurrence space). This document specifies the output contract: value objects, units, methods, exactness, categories, pinned reason/caveat/comparison vocabularies, region rules, work allowances, and reader obligations. Algorithm details live in the crate rustdoc.

Measurement acts as an independent oracle on decoded output. Decoders and encoders never branch on measured geometry; outside `[dev-dependencies]`, only `cadmpeg`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (exclusively `body_boxes` in `crates/cadmpeg-codec-f3d/src/writer/`) may depend on `cadmpeg-measure`.

## Selected state

`cadmpeg measure` measures the geometry the file holds. `--evaluation ID` measures a stored evaluation: an exact id or a unique id suffix. `--config CONFIG` measures that configuration: an exact id, a unique name, or a unique id suffix. `--scope SCOPE` names the configuration's product definition when more than one scope matches. `--evaluation` and `--config` conflict. Each of `--evaluation`, `--config`, and `--reject-stale` loads the file at design depth. A measure that passes none of them loads at geometry depth.

`--evaluation` and `--config` add `measure.state`:

| Member | Meaning |
| --- | --- |
| `kind` | `evaluation` or `configuration`. |
| `id` | The resolved evaluation id or configuration id. |
| `scope` | The product definition of the state. |
| `status` | `current`, `stale`, `failed`, or `none`. |

Text output prints `state: {kind} {id} ({status})` before the measurement. TSV output keeps its columns. The default measure omits `measure.state`.

A status other than `current` writes this warning to standard error and exits 0:

```
warning: measured state {id} has status {status}; geometry may not reflect the selected state
```

`--reject-stale` exits 1 with refusal code `stale_state_rejected` when that status is not `current`. With neither `--evaluation` nor `--config`, `--reject-stale` exits 1 when any current state of a scope is not `current`.

## Value object

Each body row's `visible` is its effective display state. The body and each
occurrence on its complete path supply visibility gates. Appearance bindings,
presentation layers, configurations, and nested occurrence overrides apply
through the CADIR effective-visibility rules. An unset gate permits display.
A hidden gate sets `visible` to `false`. Hidden bodies remain in the report
and contribute to its geometric totals.

In model space a body shared by several instances is visible when at least
one instance is visible. With `--occurrence` or `--instances`, visibility
uses the complete path from the root to the placed instance (and through
its descendants for `--occurrence`).
An unplaced body uses its definition-space display state. An explicit hidden
body remains hidden. A visibility resolution error gives `null` for other
bodies unless another instance establishes visibility.

Decode losses identify source display state retained in native records.
Measurement resolves the display gates carried by CADIR.

Every quantity is a tagged JSON object; inapplicable quantities are omitted.

Measured values carry these fields in order:

| Member | Meaning |
| --- | --- |
| `status` | `"measured"`. |
| `value` | Finite number, `{x, y, z}` (point or direction), or `{xx, yy, zz, xy, yz, zx}` (symmetric tensor). Ranges and boxes use `min` and `max`. |
| shape members | `angular_sweep`: `full` and `intervals`. `bbox`: `kind` (`tight` or `conservative`) and `boundary` (lower bound of the tight box; see Boxes). |
| `unit` | `mm`, `mm2`, `mm3`, `mm5`, `kg`, `kg.mm2`, `rad`, or `1` (applies to `value` and both error terms). |
| `method` | Evaluation method (below). |
| `numeric_error` | Non-negative a-posteriori computation error estimate (`0` for `source` and `closed_form`). |
| `model_uncertainty` | Non-negative first-order sensitivity to boundary tolerance/deviation/gap plus placement error (see Volume, centroid and closure for body terms). |
| `provenance` | Source fields `{entity, field, exactness}` contributing to the value (omitted when empty). |
| `reading` | Active reading when multiple readings exist (`declared` or `complement`). |
| `candidates` | Alternate readings: `{reading, value, unit, method, numeric_error, model_uncertainty}`. |

Unavailable values carry `status` (`"unavailable"`), `reason`, `category`, optional `entity`, human-readable `message`, and optional `candidates`.

No value is NaN or infinite; non-finite computations return `evaluation.non-finite`.

## Units

Millimetres (`mm`), square millimetres (`mm2`), cubic millimetres (`mm3`), `mm5` (second moments of volume), kilograms (`kg`), `kg.mm2` (inertia), radians (`rad`), and dimensionless `1` (directions and ratios).

## Methods

| Method | Meaning |
| --- | --- |
| `source` | Stored scalar, or stored point/direction under identity placement. |
| `closed_form` | Exact arithmetic on stored values. |
| `boundary_quadrature` | Adaptive Gauss-Kronrod quadrature along boundary pieces. |
| `boundary_extremum` | Extremum search along boundary pieces only. |
| `critical_points` | Boundary extremes combined with interior carrier critical points in the region. |
| `control_hull` | NURBS control-net bound. |
| `surface_subdivision` | Trimmed NURBS bound refined via Bezier subdivision. |
| `divergence_quadrature` | Volume, centroid, closure, and mass properties from face fluxes. |
| `sum` | Sum of member values with summed error bounds. |

## Exactness

`provenance[].exactness` is `byte_exact`, `derived`, `inferred`, or `unknown` from the decode sidecar, or `not_recorded` when no sidecar is present. Omitted sidecar entries default to `byte_exact`.

## Categories

Closed category vocabulary for unavailable values and caveats:

| Category | Meaning |
| --- | --- |
| `input` | Missing, inconsistent, or contradictory topology or geometry in the input document. |
| `undefined` | Quantity does not exist for the entity as stated, or the document carries no data for it. |
| `unsupported` | This build lacks a method for this entity, or cannot confirm the reading. |
| `budget` | A local work, sampling, quadrature, or pass allowance stopped evaluation. |
| `placement` | Composed placement prevents computing the quantity. |

Row `status` is `measured` when every applicable quantity is measured, `partial` when some are unavailable, and `unavailable` when none is measured. `undefined` quantities do not degrade row status.

## Unavailable reasons

Codes follow `family.detail` and are stable (never renamed, removed, or recategorized; new codes may be added). `aggregate.member-unavailable` inherits the cited member's category.

| Code | Category | When |
| --- | --- | --- |
| `carrier.unknown` | input | Carrier stored as unknown shape. |
| `carrier.unresolved` | input | Referenced carrier ID does not resolve. |
| `carrier.procedural-unevaluated` | unsupported | Procedural carrier has no evaluator result and no usable cache. |
| `carrier.polygonal` | unsupported | Polygonal carrier (bounded measures uncomputed). |
| `carrier.composite-curve` | unsupported | Composite curve lacks parameterization. |
| `carrier.elliptic-cone` | unsupported | Area, flux, or radius range on an elliptic cone. |
| `placement.non-similarity` | placement | Composed placement is not a similarity (radii and angles not invariant). |
| `placement.non-finite` | placement | Transform composition left the finite range. |
| `boundary.unbounded-face` | undefined | Face region is unbounded. |
| `boundary.partial-face` | undefined | Face leaves its boundary unstated (CADIR section 5.6). |
| `boundary.ring-chain-failed` | input | Ring coedges fail to form one closed traversal, or an anchored pole use sits away from its coedge end. |
| `boundary.ring-chain-ambiguous` | input | Discontinuous listed ring forms multiple closed traversals. |
| `boundary.coedge-unresolved` | input | Non-degenerate coedge has no pcurve, edge curve, or use-curve. |
| `boundary.edge-range-unresolved` | input | 3D edge interval cannot be established. |
| `boundary.pcurve-interval-ambiguous` | input | Multiple pcurve intervals qualify with distinct images and no 3D witness. |
| `boundary.pcurve-direction-ambiguous` | input | Closed pcurve-only coedge lacks direction where needed. |
| `boundary.pcurve-chain-broken` | input | Consecutive pcurve uses of a coedge fail to join. |
| `boundary.pcurve-curve-mismatch` | input | Pcurve surface image fails to follow its 3D curve monotonically within allowance. |
| `boundary.inversion-failed` | input | Boundary point fails to invert onto the surface within allowance. |
| `boundary.inversion-unsupported` | unsupported | 3D-only coedge on a carrier without an inverse. |
| `boundary.not-closed` | input | Consecutive pieces fail to join within max(allowance, sum of piece tolerances), each piece tolerance the larger of its edge tolerance and its pcurve's fit tolerance. |
| `boundary.period-mismatch` | input | Loop closing shift is not an integer number of periods. |
| `boundary.loop-degenerate` | input | Zero-shift ring loop encloses zero area relative to its size. |
| `boundary.nesting-invalid` | input | Loops fail to form a valid domain region. |
| `boundary.region-ambiguous` | input | Document admits two valid regions. |
| `region.domain-unsupported` | unsupported | Carrier domain lacks a region rule in this build. |
| `region.orientation-conflict` | input | A witness contradicts declared orientation. |
| `evaluation.no-value` | input | Evaluator produces no value at a required parameter. |
| `evaluation.non-finite` | input | Evaluation or result left the finite range. |
| `evaluation.work-exhausted` | budget | Item work slice, sampling cap, or pass allowance ran out. |
| `quadrature.not-converged` | budget | Quadrature error estimate exceeds acceptance bound. |
| `volume.shell-open` | undefined | Shell is open, or a face reaches an uncovered natural domain edge. |
| `volume.orientation-conflict` | input | Face sense disagrees with loop winding/witness, or shell volume sign contradicts role. |
| `volume.orientation-unverified` | unsupported | A declared-orientation face on the body remains unconfirmed. |
| `volume.closure-flux` | input | Unit-field closure flux exceeds closure tolerance. |
| `aggregate.member-unavailable` | from the member | Sum or union has an unavailable member (`entity` names it). |
| `sweep.unsupported-carrier` | unsupported | Sweep on an elliptic cone or non-ring torus. |
| `bbox.interior-unbounded` | unsupported | No interior bound exists for the carrier. |
| `bbox.nonpositive-weights` | unsupported | NURBS control hull requires positive weights. |
| `length.derivative-unavailable` | unsupported | Procedural curve without solved cache lacks a derivative evaluator. |
| `placement.carrier-shared` | placement | Surface used by faces belonging to bodies with differing placements. |
| `mass.principal-axes-degenerate` | undefined | Two or more principal moments coincide within separation tolerance. |
| `placement.occurrence-scale` | placement | Occurrence chain or subtree transform scales an axis. |
| `placement.prototype-unresolved` | placement | Occurrence or subtree prototype is `External` or unresolved. |
| `placement.occurrence-chain-broken` | input | `--occurrence` chain fails to reach root uniquely, skips an owner, or cycles. |
| `placement.occurrence-body-repeated` | placement | Two occurrences in `--occurrence` subtree place the same body. |
| `placement.occurrence-empty` | undefined | `--occurrence` prototype and subtree list no bodies. |
| `boundary.period-unresolved` | input | Loop parameter magnitudes are so large that shifting by one period leaves them unchanged. |
| `region.polygonal-loops` | unsupported | A face on a polygonal carrier has loops; no region rule trims a triangle mesh. |

## Caveats

Caveats annotate measured values with facts callers should inspect (same stability policy as reason codes):

| Code | Category | Level | When |
| --- | --- | --- | --- |
| `boundary.ring-order` | input | face | Ring coedges are listed out of traversal order (`entity` names the loop). |
| `boundary.pcurve-order` | input | face | Coedge pcurve uses chain end-to-start (`entity` names the coedge). |
| `orientation.unconfirmed` | unsupported | face | Face region and normal rely on declared orientation with no confirming witness. |
| `measure.provenance-not-recorded` | undefined | document | CADIR loaded without a decode sidecar (`exactness` is `not_recorded`). |
| `measure.geometry-not-transferred` | input | document | Decode report indicates no geometry transferred. |

## Comparison causes

Codes explaining why an ID-free geometric comparison is inconclusive or omits a row:

| Code | When |
| --- | --- |
| `compare.occurrence-placement` | Non-trivial occurrences fail enumeration (cycle, non-finite transform, or > 2^20 instances). |
| `compare.unavailable` | Quantity unavailable for `budget`, `unsupported`, or `placement` on at least one side without comparable candidates. |
| `compare.ambiguous-class` | Non-transitive body compatibility class. |
| `compare.unmeasured-body` | Body has no comparable quantity. |
| `compare.nothing-compared` | No numeric or signature row was compared. |
| `compare.no-lower-bound` | Neither box in a `containment` row has a lower bound. |
| `compare.signature-unplaced` | Signature pair has no vertices on either side (position-independent). |
| `compare.signature-pair` | A pair matched by signature has no disagreeing row. |
| `compare.incomplete-decode` | A decode report records omitted geometry, topology, components, or placements. |
| `compare.surface-unverified` | A trimmed surface mesh could not be verified. The report names each refused, exhausted, or unusable face and the reason. |

## Rings and boundaries

A ring lists coedges in traversal order. If listed order is discontinuous by oriented vertex identity, measurement recovers the unique closed traversal (`listed_order`: `traversal`, `reversed`, or `other`, emitting `boundary.ring-order` whenever `listed_order != traversal`).

Each coedge resolves its parameter-plane image from the first applicable source:

1. A pole segment (degenerate coedge whose vertex sits at a carrier singularity).
2. Its pcurve uses (selecting the first candidate interval whose ends match within `max(allowance, pcurve_fit_tol)`: use range, pcurve range, trim range, edge interval/negation, pcurve domain, or Newton recovery; closed coedges align departure tangent with the 3D curve when available; reversed chains emit `boundary.pcurve-order`).
3. Its 3D curve interval inverted onto the carrier.

When both pcurve and 3D curve exist, Gauss-Kronrod node images must follow the 3D curve monotonically within `max(allowance, pcurve_fit_tol)`, else `boundary.pcurve-curve-mismatch`. `coedges[].uv_source` records the chosen source. Curve-less edges take length and box from their first coedge's pcurve mapped through its surface.

An inverted 3D curve passing within allowance of a cone apex, sphere pole, torus sheet pole, or collapsed NURBS `v` side (control points within model tolerance of the first pole) splits there via golden-section search (up to 4 splits; a 5th yields `evaluation.work-exhausted`). Endpoints inside the singular allowance hold entry `u` with `u' = 0`. Passing across a cone apex to the opposite nappe yields `boundary.inversion-failed`.

## Regions

| Region | Meaning |
| --- | --- |
| `nesting` | Loop roles determined by geometry and classification, independent of face orientation. |
| `declared_orientation` | Loops bound two regions; declared orientation picks one. |
| `whole_surface` | Face covers the full carrier. |
| `domain_exterior` | Carrier domain forms the outer boundary; all loops are holes. |

Domain rules:

- **Unbounded plane:** one outer loop winds around a point of every other loop (non-nested holes). Polylines refine until chord midpoints deviate by at most `1e-3` of loop UV diagonal.
- **Cylinder, cone, periodic-directrix extrusion, and `u`-only periodic NURBS:** `m` non-contractible loops around the period select `m = 2` (band between loops, contractible holes), `m = 1` (cone region between loop and apex, including apex; degenerate apex loops valid only here), or `m = 0` (planar rule over periodic lifts). Other counts yield `boundary.nesting-invalid`.
- **Finite NURBS domain:** no rings -> `whole_surface`; curve-bounded implicit outer -> `domain_exterior`; `FaceLoops::Classified` -> `nesting`; `FaceLoops::Unspecified` -> `declared_orientation` (left of oriented loops; reaches natural edges when winding just left of a loop is zero). NURBS parameters count as periodic when flagged periodic or when clamped first/last pole columns match in weights and positions within `1e-6` of control-net diagonal. Other periodic NURBS domains yield `region.domain-unsupported`.
- **Sphere, ring torus, and selected spindle-torus sheet:** no rings (or seam/synthesized only) -> `whole_surface` (`4*pi*R^2`, `4*pi^2*R*|r|`, or `2*pi * integral |r|*|R + r cos v| dv` via `closed_form`); other rings -> `declared_orientation`. Spindle torus (`R < |r|`) sheets use `cos a = -R/|r|`: apple `[-a, a]`, lemon `[a, 2*pi - a]`. Horn tori and unselected spindle tori yield `region.domain-unsupported`. Ring torus net loop shifts must sum to zero.
- **Region indicator and Green's theorem:** on spheres, spindle sheets, and ring tori, point membership evaluates via a crossing path from an offset reference point (up to 8 candidate segments; failure yields `evaluation.work-exhausted`). Area and flux integrate on `u in [0, 2*pi)`, `v in [base, base + span]` (ring tori cut at the widest `v` gap). Segments spanning more than `MAX_SPAN_LIFTS` periods yield `evaluation.work-exhausted`.

### Readings and witnesses

`declared_orientation` faces have `declared` and `complement` readings. If one reading has zero area within error, `empty_reading` confirms the non-empty side (or flags conflict). Otherwise the face reports `reading: declared` with `complement` in `candidates` and caveat `orientation.unconfirmed`; sums and unions propagate `reading: declared` and `complement` candidates.

Witnesses run across each shell containing an unconfirmed face:

- **`owned_pole`:** resolved degenerate edge at a sphere pole with non-seam analytic edges clearing the pole confirms or conflicts via pole membership.
- **Tangent edge:** opposite-sense non-seam edge shared with an established face whose normals agree within `1e-2` rad at vertices and midpoint votes `agree` or `disagree`.
- **Shell sign:** closed shell with one unconfirmed face confirms the reading producing positive outer volume (or negative void volume) beyond error.
- **`shared_sphere`:** `k` linked unconfirmed faces of total declared area `A` on a sphere of area `S` confirm `declared` if `A <= S` and conflict if `A >= (k - 1)S` beyond area errors.

Confirmed faces drop `reading`/`candidates`. Conflicting faces report `consistent: false` and `region.orientation-conflict` with both readings as candidates.

### Procedural carriers

Curve-bounded constructions inherit their support chart. The IR model-surface evaluator evaluates, without a solved cache, NURBS-directrix extrusions with no separate carrier or directrix interval and no revision form, linear sweeps and axis revolutions of a directrix, and offsets whose support chain ends at one of these or at a NURBS carrier. The chart is the evaluated point and first partials under the body placement (`N = S_u x S_v`). Extrusions and sweeps take `u` along the directrix; revolutions take `u` as the angle (period `2 pi`) and `v` along the directrix. Bounded faces use the planar rule, or the periodic rule when only `u` is periodic; a carrier periodic in `v` returns `region.domain-unsupported`. A 3D boundary point inverts by Gauss-Newton steps from the preceding sample, else from the nearest four of a 17-point directrix grid (by 17 angles for a revolution). Exact constructions measure on their solved cache; other constructions measure on a solved cache carrying a fit tolerance (added to `model_uncertainty`). Other procedural surfaces are sampled (Procedural carrier sampling, below); a carrier that has no chart after that returns `carrier.procedural-unevaluated`.

A constant-radius circular blend with no native construction is a canal of radius `r = |radius|` between its two support charts (a zero-radius blend support is its spine curve). At spine parameter `t`, Newton steps on the foot points solve the ball centre `C` at distance `r` from both supports in the section plane through the spine point. With `E0`, `E1` the unit directions from `C` to the contacts, `T` the unit `E0 x E1` along the spine, and `alpha` the signed angle from `E0` to `E1` about `T`, the chart is `B(t, s) = C(t) + r (cos(s alpha) E0 + sin(s alpha) T x E0)`, so `s = 0` lies on support 0 and `s = 1` on support 1. `B_s` is exact; `B_t` combines second-order differences of `C`, `E0`, `T` and `alpha` over a step of `1e-4` of the spine domain, one-sided across a spine knot or domain end. The normal is `(B - C) / r`; the section at the middle of a face's boundary spine interval (else of the spine domain) decides whether it is `S_t x S_s` or its opposite. Region rules are those of an evaluated construction with `u = t`. The canal adds no fit tolerance. A non-converging centre, a centre on a support, or parallel contact directions return `evaluation.no-value`; a variable radius law, a non-circular section, a missing spine or support, a support that is a nonzero-radius blend or an offset of a blend, and a face on a zero-radius blend return `carrier.procedural-unevaluated`.

### Polygonal carriers

A polygonal carrier is a triangle mesh. The composed placement maps each vertex (it need not be a similarity), and equal stored coordinates are one vertex. The mesh is closed when every directed side `(p, q)` with `p != q` occurs once and its reverse once. A triangle `a b c` has the normal `(b - a) x (c - a)`, under the face sense. A face without loops has the region `whole_surface`: `area` is the summed triangle area (`closed_form`, model uncertainty `s` times half the summed perimeters plus the placement term); `bbox` is the `tight` box of the corners (`closed_form`, uncertainty `s`); each flux sums closed-form triangle integrals, with error `16 eps` times the summed `|N|` times the component's power of the largest corner distance from `P_ref`. The face has no extent, parameter range or trimming edge; `loop_normal` is `not_determinable` and `whole_surface` establishes its orientation. A face with loops returns `region.polygonal-loops`. Placement charges one work unit per vertex; area and box, closure, and fluxes each charge one per triangle.

## Extents and boxes

- **Cylinder / cone:** `axial_range`, `axial_extent`, `angular_sweep` (gaps below `max(tolerances.angular, allowance / r_max)` closed), and cone `radius_range` (`0` when apex is included; elliptic cones return `sweep.unsupported-carrier` / `carrier.elliptic-cone`).
- **Sphere:** `latitude_range` and `angular_sweep` (negative radii map latitude `-v` and longitude `u + pi`).
- **Ring torus:** `angular_sweep` with gap closure `max(tolerances.angular, allowance / (R + |r|))` and uncertainty `tau_b / (R - |r|)`.
- **Boxes:** planes, cylinders, extrusions, linear sweeps, and offsets of these use `boundary_extremum`; a canal face widens its boundary box by `2r` (`conservative`, `boundary_extremum`, with `bbox.boundary`); other procedural faces return `bbox.interior-unbounded`; cones, spheres (6 axis points), and ring tori (4 stationary points per axis) use `critical_points`. Positive-weight NURBS faces extract clipped Bezier patches and refine via `surface_subdivision` (up to 65,536 patches, 1,048,576 work units, 1/16 remaining face allowance) to `tight` within `max(boundary_tol, 1e-8 * hull_diag)`, falling back to `conservative` (`control_hull`) with `bbox.boundary`. Body/document unions are `tight` only when every member is `tight`. Bodies with vertices also emit `vertex_box` (`closed_form`). NURBS faces also report `u_range` and `v_range`.

## Orientation and surface rows

Face `orientation` compares `declared_normal` against `loop_normal` (`consistent`: `true`, `false`, or `null`). Body and document `orientation` summarize `inconsistent_faces`, `mixed_faces`, `unconfirmed_faces`, and `conflict_faces`.

`measure --surface ID` reports carrier parameters, `placement`, directly referencing `bodies` and `faces`, and `status` (no bounded measures). Unused surfaces use `{"space": "stored"}`; surfaces shared across bodies with different placements report `placement.carrier-shared`.

## Placement space

Rows carry `placement`: `{"space": "model"}`, `{"space": "occurrence", "occurrence": ID}`, `{"space": "instance", "chain": [ID, ...]}`, or `{"space": "stored"}`.

In occurrence space (`--occurrence [PARENT...] TARGET`), bodies place via `T(top) o ... o T(TARGET) o Body.transform` (respecting nested occurrence transform overrides) across the target prototype and its subtree. The report includes an `occurrence` block (`occurrence`, `prototype`, `chain`, `transform`, `bodies`, breadth-first `descendants`). Placement failures emit no rows and populate `occurrence.unavailable` (`placement.occurrence-chain-broken`, `occurrence-scale`, `prototype-unresolved`, `non-finite`, `occurrence-body-repeated`, `occurrence-empty`).

With `--instances`, measurement enumerates every active, non-suppressed instance from each root definition (plus unlisted and root-owned bodies), places each body by `T(top) o ... o T(occurrence) o Body.transform` (respecting nested overrides and `instance_bodies`), emits one row per placed instance with `{"space": "instance", "chain": [ID, ...]}`, and totals `area`, `closed_volume`, and `bbox` across all instances. Enumeration failures emit no rows and report unavailable document totals with `placement.occurrence-chain-broken` (cycle), `placement.non-finite` (non-finite transform composition), or `evaluation.work-exhausted` (more than 2^20 instances). `diff --geometry` always runs in model space.

## Shells, volume, centroid, and mass properties

A shell is closed when every non-degenerate edge has two opposite coedge uses (seam coedges count as two) and no face reaches a natural domain edge (`whole_surface`, `domain_exterior`, or indicator-1 `declared_orientation`). Open shells list up to 16 open edges, total open edge count, and `natural_edge_faces`. Whole NURBS faces are closed when each axis is periodic, joins clamped opposite edges, or collapses to poles. A face on a closed mesh reaches no natural domain edge.

Face fluxes (`N = S_u x S_v`, `d = P - P_ref`, `P_ref` at body edge/vertex box center, else at the centre of the faces' whole carriers, including polygonal carrier vertices) compute volume (`V = sum sigma * Phi_V`), centroid (`C = P_ref + M / V`), closure vector (`Z = sum sigma * Phi_N`, reported under `face_sense` and `loop_winding`), second moments of volume (`second_moments` about `C` in `mm5`), and area moments (`Phi_A`).

Volume and centroid (from `face_sense`) are measured when all five conditions hold in order:

1. Every shell is closed (`volume.shell-open`).
2. Every face has a flux (`aggregate.member-unavailable`).
3. Every face orientation is consistent and confirmed (`volume.orientation-conflict` / `volume.orientation-unverified`).
4. `|Z|` is within closure tolerance (`volume.closure-flux`).
5. Outer shell volume is positive and void shell volumes are negative (`volume.orientation-conflict`).

Failing bodies carry applicable `face_sense`, `loop_winding`, and `complement` candidates. The surface tolerance `s` includes the carrier's fit tolerance and a polygonal carrier's chordal deflection; the trim tolerance `t` includes the fit tolerance of the edge curve's solved cache. Volume and moment `model_uncertainty` accumulate per-face surface tolerance terms (`A s`, `A s d`, `A s d^2`) and per-edge-use trim tolerance terms (`(1/3) L t rho`, `(1/4) L t rho^2`, `(1/5) L t rho^3`) plus placement uncertainty. Open bodies with faces report `area_centroid`. `document.closed_volume` sums body volumes.

Mass properties on closed bodies:

- `second_moments`: `S - m m^T / V` (`mm5`).
- `principal_moments` (sorted ascending via cyclic Jacobi) and unit `principal_axes` (largest-magnitude component positive; gaps within `1e-6 * max_moment + 2 * error_sum` return `mass.principal-axes-degenerate`).
- With `--density VALUE` (positive `kg/m^3`): `mass = rho * V` (`kg`) and `inertia = rho * (tr(M) I - M)` (`kg.mm2`).

## Comparison

ID-free comparison (`diff --geometry`) measures all bodies in model space and matches them geometrically:

- **Placement class:** `trivial` (no occurrences, or all local identity-transform single-use occurrences) vs. `occurrences` (enumerates non-suppressed local occurrence paths up to 2^20 instances, comparing `instances` count and 1-to-1 `instance_placement` distances).
- **Numeric tolerance:** `t = e_a + e_b + u_a + u_b + floor * max(|a|, |b|, L^d)` (default `floor = 1e-9`, `L` = larger document diagonal, `d` = quantity dimension).
- **Body rows:** compares `area`, `volume`, `centroid`, `area_centroid`, `length`, `bbox` (`equal` for two `tight` boxes, else `containment` using lower bounds), `closed`, and non-null `orientation.consistent`. Bodies with no numeric quantities compare signatures (kind, entity counts, `vertex_box`, reason codes).
- **Classes and verdict:** pairwise-compatible bodies pair in ID order (`compare.ambiguous-class` for non-transitive classes; `compare.unmeasured-body` if no comparable quantity). Verdict is `disagree` on any mismatch or unmatched body, `inconclusive` if any cause applies, else `agree`.
- **Signature pairs:** bodies the classes leave unmatched pair by signature (`pairing` `signature`; class pairs are `compatible`). A body's signature is its kind, face, edge and vertex counts, and face count per surface kind; a body with no face stays unmatched. A group of equal signatures with one body per document pairs them; in a larger group, two bodies pair when each is the other's strictly least distance, repeated until no pair forms. The distance sums `|a - b| / max(|a|, |b|)` over `area` and `volume` and the largest corner offset over the larger box diagonal (`bbox`, else `vertex_box`), measured on both sides; no shared quantity means no distance, and a tie pairs neither. A signature pair with no disagreeing row is inconclusive (`compare.signature-pair`).
- **Surface distance:** Tessellate each paired body's trimmed faces in model space. Compare vertices and triangle centroids in both directions to the nearest triangle. The tolerance is twice the chord, plus both mesh deviations, both linear tolerances, and the relative floor times the larger body-box diagonal. A refused face, an exhausted refinement, a mesh that cannot be placed, or a mesh with no triangle gives `compare.surface-unverified`. `geometry.surface_diagnostics` names each such face (`a`, `b`, `side`, `face`, `status`, `reason`); the body of the face is `a` when `side` is `a`, and `b` otherwise. This sampled check can miss differences between sample points.
- **Work cap:** candidate pair evaluations are filtered by signature/box overlap and capped at `max(2^20, k * total_bodies)` (`comparison.work`; refusal at stage `measure`).

## Tessellation diagnostics

`cadmpeg measure --mesh` tessellates each face of each body in scope and writes `measure.mesh`.

`--chord FLOAT` sets the chord deviation in model length units. The default is `0.01`. `--angle FLOAT` sets the largest angle in radians. The default is `0.25`. Both flags require `--mesh`. A value that is not finite and greater than `0` exits `2`.

`--body` limits the bodies. `--occurrence` limits them to that occurrence. `--instances` limits them to the bodies the pass placed. A face, edge, or surface selector leaves the bodies in scope.

Each face row has `body`, `face`, `status`, `triangles`, `vertices`, and, when the tessellator returns a mesh, `max_boundary_deviation`. `status` is `meshed`, `exhausted`, or `refused`. A refused face has `triangles` 0, `vertices` 0, and `reason` set to the tessellator's refusal. An exhausted face has a `reason` that names the limit that stopped refinement: the vertex limit of one face mesh, or a triangle too small to split or an edge sample limit, before the chord and angle limits were verified. `--tsv` prints one row per face with the columns `body`, `face`, `status`, `triangles`, `vertices`, `max_boundary_deviation` and `reason`. A meshed face has no `reason`.

`measure.mesh.summary` has `total_faces`, `meshed`, `exhausted`, `refused`, `total_triangles`, and `total_vertices`. `measure.mesh.chord` and `measure.mesh.angle` record the tolerances. `angle` is in radians.

The command exits `0` when a face is refused. `measure` is not a verdict. `--tsv` prints the measure table. The mesh section is in the text output and in the JSON report.

`diff --geometry` records each refused or exhausted face of a paired body, and each face whose mesh cannot be placed, in `geometry.surface_diagnostics`. The comparison cause remains `compare.surface-unverified`. A mesh that places no triangle has that cause and no face row. The chord of this comparison is `0.001` of the larger body-box diagonal, or of `10` when that diagonal is `0`, clamped to `[0.001, 1]`. The angle is `0.25` radians.

## Numerical caveats and before/after checks

Three steps rely on sampling or geometric assumptions:

1. Winding numbers use loop polylines refined to `1e-3` of UV box diagonal (narrower features can flip winding).
2. Tangent-edge witnesses treat tangent-continuous edges as smooth continuations (cusps vote incorrectly).
3. Non-analytic curve extrema sample derivatives at Gauss-Kronrod nodes and bisect sign changes (pairs of close roots inside one interval can be missed).

To compare geometry before and after a code change (within the same `IR_VERSION`):

```sh
cadmpeg dump part.step -o before.cadir.json   # old binary
cadmpeg diff before.cadir.json part.step --geometry  # new binary
```

Writer round-trip tests compare measured geometry via `cadmpeg_measure::test_support::round_trip` (behind the `test-support` dev-dependency feature).

## Check findings

`cadmpeg check` adds geometric findings as `warning` (or `info` for `measurement_incomplete`). These findings leave the exit status unchanged and never trigger decoder or export admission routes ([admissibility-routes.md](admissibility-routes.md)), so the check stage of `convert` runs them only under `--geometry-findings`; it always runs the declared-quantity comparisons below:

| Check | Entity | Related | Defect |
| --- | --- | --- | --- |
| `ring_order` | loop | face | Listed coedges fail to chain in traversal order. |
| `pcurve_order` | coedge | face | Coedge pcurve uses chain end-to-start (`boundary.pcurve-order`). |
| `orientation` | face | owned pole edge (if any) | Face sense disagrees with loop winding, loops disagree, or declared sphere region excludes an owned pole. |
| `orientation` | body | conflicting faces/shell | Closed body fails volume with `volume.orientation-conflict` or `volume.closure-flux`. |
| `measurement_incomplete` | none | none | `info`: counts faces and bodies with checks skipped because the pass allowance or an item slice ran out. |

The findings pass resolves face boundaries/regions/witnesses, integrates areas and volume/closure fluxes on closed shells (using closed-form `h A / 3` and `n A` on planes), and uses the measurement pass allowance (`MAX_FACE_MEASURE_WORK` per face, `MAX_EDGE_MEASURE_WORK` per edge). Session resource refusals fail at stage `check`.

Unsupported geometry alone does not count toward `measurement_incomplete`. For example, a ring on a NURBS surface periodic only in `v` has no supported region rule. The pass can check ring and pcurve order, but the loop normal and the face flux remain indeterminate. A lower count does not imply that more orientations or volumes were determined.

### Declared geometry quantities

`check` compares `model.declared_measures` (from STEP validation properties) against measured body quantities (visible solid/sheet bodies for part targets; listed bodies for geometry targets). Scalars agree within `numeric_error + model_uncertainty + precision`; centroids use Euclidean distance with `precision * sqrt(3)`.

- `validation` (or absent `basis`) disagreement -> `declared_measure` error (fails check).
- `cache` disagreement -> `declared_measure` warning.
- Unresolved target, empty class, assembly target, or unavailable measurement (including wetted area on voided bodies) -> `declared_measure` warning.

## Procedural carrier sampling

A procedural surface without an admitted measurement chart uses the IR's
parameter-preserving surface sampler. The STEP writer uses the same sampler.
A successful fit supplies a NURBS chart. Its sampled residual limit enters
the face's model uncertainty. An unsuccessful fit retains the carrier's
unavailable reason. A session resource refusal ends the measurement. A
curve-bounded construction whose own boundary is the outer boundary is not
sampled: its stored pcurves bound only its holes, so they do not give the
patch domain, and the carrier keeps `carrier.procedural-unevaluated`.
The fit of a constant-radius circular blend with no native construction
takes the normal of its canal chart: it points away from the ball centre.
At the middle of the fit's `u` domain the section is an arc shorter than a
half circle, so its middle point lies away from the centre beyond the chord
between its `v` ends; where `S_u x S_v` points the other way, the fit states
a reversed normal.

Sampling has the IR sampler's shared evaluation, sample and pole limits.
The reported measurement work covers chart integration and boundary work;
it excludes sampler work. Existing charts retain their evaluation path.

## Pass allowance and reader duties

A measurement pass holds `max(MEASURE_PASS_WORK_FLOOR, k * (faces + edges))` work units (`k` from `--limits`), with per-face and per-edge slices (`evaluation.work-exhausted` on exhaustion; reported in `document.work`). Faces draw in ascending order of inverted NURBS curve poles (then ID order) so expensive boundaries do not starve cheaper faces.

Readers must ignore unknown fields, dispatch unknown `reason`/`code` values via `category`, and never parse human-readable `message` text.
