# Measurement

`cadmpeg-measure` measures decoded models in model space (or occurrence space). This document specifies the output contract: value objects, body visibility, units, methods, exactness, categories, pinned reason/caveat/comparison vocabularies, region rules, work allowances, and reader obligations. Algorithm details are documented in the crate rustdoc.

Measurement acts as an independent oracle on decoded output. Decoders and encoders never branch on measured geometry; outside `[dev-dependencies]`, only `cadmpeg`, `cadmpeg-mechanism`, `cadmpeg-registry`, and `cadmpeg-codec-f3d` (exclusively `body_boxes` in `crates/cadmpeg-codec-f3d/src/writer/`) may depend on `cadmpeg-measure`.

## Selected state

By default, `cadmpeg measure` loads at geometry depth and measures the geometry stored in the file. Passing `--evaluation`, `--config`, or `--reject-stale` loads the file at design depth instead. A document that records no design depth refuses these flags with `insufficient_depth` (exit `1`), and the refusal names the input.

| Flag | Meaning | Constraints / Notes |
| --- | --- | --- |
| `--evaluation ID` | Measure a stored evaluation by exact ID or unique ID suffix. | Conflicts with `--config`. Adds `measure.state`. |
| `--config CONFIG` | Measure a configuration by exact ID, unique name, or unique ID suffix. | Conflicts with `--evaluation`. Adds `measure.state`. |
| `--scope SCOPE` | Select the configuration's product definition when multiple scopes match. | Used with `--config`. |
| `--reject-stale` | Exit `1` with refusal code `stale_state_rejected` when the state status is not `current`. | With neither `--evaluation` nor `--config`, exits `1` if any scope's current state is not `current`. |

When `--evaluation` or `--config` is passed, the JSON report includes `measure.state`:

| Member | Meaning |
| --- | --- |
| `kind` | `evaluation` or `configuration`. |
| `id` | Resolved evaluation ID or configuration ID. |
| `scope` | Product definition of the state. |
| `position` | Timeline position of an evaluation, as `query history` prints it; `null` for a configuration and for an evaluation of a tool. |
| `status` | `current`, `stale`, `failed`, or `none`. |

Text output prints `state: {kind} {id} at {position} ({status})` before the measurement, without ` at {position}` where there is no position, while TSV output preserves its fixed columns. The default measure omits `measure.state`.

The selected state replaces the geometry of the document. When it holds fewer bodies than the document, this note goes to standard error:

```
note: {kind} {id} holds {n} of the {total} bodies of the document; the measurement covers only that state
```

A status other than `current` prints this warning to standard error and exits `0` (unless `--reject-stale` is set):

```
warning: measured state {id} has status {status}; geometry may not reflect the selected state
```

Without `--evaluation` or `--config`, a scope whose current state is not `current`, such as after `cadmpeg edit`, prints this warning, and the measurement covers the stored geometry:

```
warning: the current state of {scope} has status {status}; the measured geometry may not reflect the design; pass --reject-stale to refuse it
```

### Library entry points

`body_boxes(ir)` gives the box of each body of the current model. `state_body_boxes(ir, records)` gives the box of each body of a resolved state, in the order of `records.bodies`, with the same readings and pass allowance. `state_document(ir, records)` gives the document that pass reads: the state's records under the tolerances of `ir`. `Measurer` measures the other body quantities of the state on it, such as volume.

These boxes have the state's `Body.transform` applied and are in the space of the state's records. Occurrence placements and the state's poses are not applied. The state document holds no occurrences and no display state. `--evaluation` makes the state the current state of its scope, with its poses, and `--occurrence` and `--instances` read the current state.

## Value object

Every quantity is a tagged JSON object; inapplicable quantities are omitted.

Measured values contain these fields in order:

| Member | Meaning |
| --- | --- |
| `status` | `"measured"`. |
| `value` | Finite number, `{x, y, z}` (point or direction), or `{xx, yy, zz, xy, yz, zx}` (symmetric tensor). Ranges and boxes use `min` and `max`. |
| shape members | `angular_sweep`: `full` and `intervals`. `bbox`: `kind` (`tight` or `conservative`) and `boundary` (lower bound of the tight box; see [Extents and boxes](#extents-and-boxes)). |
| `unit` | `mm`, `mm2`, `mm3`, `mm5`, `kg`, `kg.mm2`, `rad`, or `1` (applies to `value` and both error terms). |
| `method` | Evaluation method (see [Methods](#methods)). |
| `numeric_error` | Non-negative a-posteriori computation error estimate (`0` for `source` and `closed_form`). |
| `model_uncertainty` | Non-negative first-order sensitivity to boundary tolerance/deviation/gap plus placement error (see [Shells, volume, centroid, and mass properties](#shells-volume-centroid-and-mass-properties) for body terms). |
| `provenance` | Source fields `{entity, field, exactness}` contributing to the value (omitted when empty). |
| `reading` | Active reading when multiple readings exist (`declared` or `complement`). |
| `candidates` | Alternate readings: `{reading, value, unit, method, numeric_error, model_uncertainty}`. |

Unavailable values contain `status` (`"unavailable"`), `reason`, `category`, optional `entity`, human-readable `message`, and optional `candidates`.

No value is `NaN` or infinite; non-finite computations return `evaluation.non-finite`.

## Body visibility

Each body row's `visible` field reports its effective display state. The body and every occurrence along its complete path supply visibility gates—appearance bindings, presentation layers, configurations, and nested occurrence overrides—evaluated according to the CADIR effective-visibility rules. An unset gate permits display, whereas any hidden gate sets `visible` to `false`. Hidden bodies remain in the report and still contribute to geometric totals.

- **Model space:** A body shared by multiple instances is visible if at least one instance is visible.
- **Occurrence or instance space (`--occurrence` / `--instances`):** Visibility uses the complete path from the root to the placed instance (and through its descendants for `--occurrence`).
- **Unplaced and hidden bodies:** An unplaced body uses its definition-space display state, and an explicitly hidden body remains hidden. A visibility resolution error yields `null` for affected bodies unless another instance establishes visibility. A body that is unplaced because of values that the document leaves open also yields `null`.

Decode losses identify source display state retained in native records, whereas measurement resolves the display gates defined in CADIR.

## Units

Millimeters (`mm`), square millimeters (`mm2`), cubic millimeters (`mm3`), `mm5` (second moments of volume), kilograms (`kg`), `kg.mm2` (inertia), radians (`rad`), and dimensionless `1` (directions and ratios).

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
| `undefined` | Quantity does not exist for the entity as stated, or the document contains no data for it. |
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
| `boundary.partial-face` | undefined | Face has an unstated boundary ([CADIR section 5.6](cadir-v11.md#56-topology-and-record-references)). |
| `boundary.ring-chain-failed` | input | Ring coedges fail to form one closed traversal, or an anchored pole use lies away from its coedge end. |
| `boundary.ring-chain-ambiguous` | input | Discontinuous listed ring forms multiple closed traversals. |
| `boundary.coedge-unresolved` | input | Non-degenerate coedge has no pcurve, edge curve, or use-curve. |
| `boundary.edge-range-unresolved` | input | 3D edge interval cannot be established. |
| `boundary.pcurve-interval-ambiguous` | input | Multiple pcurve intervals qualify with distinct images and no 3D witness. |
| `boundary.pcurve-direction-ambiguous` | input | Closed pcurve-only coedge lacks direction where needed. |
| `boundary.pcurve-chain-broken` | input | Consecutive pcurve uses of a coedge fail to join. |
| `boundary.pcurve-curve-mismatch` | input | Pcurve surface image fails to follow its 3D curve monotonically within allowance. |
| `boundary.inversion-failed` | input | Boundary point fails to invert onto the surface within allowance. |
| `boundary.inversion-unsupported` | unsupported | 3D-only coedge on a carrier without an inverse. |
| `boundary.not-closed` | input | Consecutive pieces fail to join within `max(allowance, sum of piece tolerances)`, where each piece tolerance is the larger of its edge tolerance and its pcurve's fit tolerance. |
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
| `aggregate.member-unavailable` | from the member | Sum or union has an unavailable member (`entity` identifies it). |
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
| `boundary.ring-order` | input | face | Ring coedges are listed out of traversal order (`entity` identifies the loop). |
| `boundary.pcurve-order` | input | face | Coedge pcurve uses chain end-to-start (`entity` identifies the coedge). |
| `orientation.unconfirmed` | unsupported | face | Face region and normal rely on declared orientation with no confirming witness. |
| `measure.provenance-not-recorded` | undefined | document | CADIR loaded without a decode sidecar (`exactness` is `not_recorded`). |
| `measure.geometry-not-transferred` | input | document | Decode report indicates no geometry transferred. |
| `carrier.cache-deviation-unstated` | input | document | An edge is on the solved cache of a curve construction that is not exact and states no fit tolerance, so lengths and volumes that use it have no stated bound (`entity` identifies the edge). |
| `instance.unsettled` | undefined | document | A record that the document does not state in full leaves the values of a measured instance open, or whether the product has it (`entity` identifies the record). |

## Comparison causes

Codes explaining why an ID-free geometric comparison is inconclusive or omits a row:

| Code | When |
| --- | --- |
| `compare.occurrence-placement` | Non-trivial occurrences fail enumeration (cycle, non-finite transform, or `> 2^20` instances). |
| `compare.unavailable` | Quantity unavailable for `budget`, `unsupported`, or `placement` on at least one side without comparable candidates. |
| `compare.ambiguous-class` | Non-transitive body compatibility class. |
| `compare.unmeasured-body` | Body has no comparable quantity. |
| `compare.nothing-compared` | No numeric or signature row was compared. |
| `compare.no-lower-bound` | Neither box in a `containment` row has a lower bound. |
| `compare.signature-unplaced` | Signature pair has no vertices on either side (position-independent). |
| `compare.signature-pair` | A pair matched by signature has no disagreeing row. |
| `compare.incomplete-decode` | A decode report records omitted geometry, topology, components, or placements. |
| `compare.surface-unverified` | A trimmed surface mesh could not be verified. The report lists each refused, exhausted, or unusable face and its reason. |
| `compare.instance-unsettled` | A document leaves the values of an instance open, or states no placement for it. The instances compare as `--instances` places them. |

## Rings and boundaries

A ring lists coedges in traversal order. If the listed order is discontinuous by oriented vertex identity, measurement recovers the unique closed traversal (`listed_order`: `traversal`, `reversed`, or `other`, emitting `boundary.ring-order` whenever `listed_order != traversal`).

Each coedge resolves its parameter-plane image from the first applicable source:

1. A pole segment (degenerate coedge whose vertex lies at a carrier singularity).
2. Its pcurve uses, selecting the first candidate interval whose ends match within `max(allowance, pcurve_fit_tol)` from the use range, pcurve range, trim range, edge interval/negation, pcurve domain, or Newton recovery. Closed coedges align their departure tangent with the 3D curve when available; reversed chains emit `boundary.pcurve-order`.
3. Its 3D curve interval inverted onto the carrier. On an analytic carrier, the parameter velocity is the derivative of the inversion at the curve point, so the image closes where the curve stands off the surface within tolerance.

When both a pcurve and a 3D curve exist, Gauss-Kronrod node images must follow the 3D curve monotonically within `max(allowance, pcurve_fit_tol)`; otherwise evaluation fails with `boundary.pcurve-curve-mismatch`. `coedges[].uv_source` records the chosen source. Curve-less edges derive length and bounding box from their first coedge's pcurve mapped through its surface.

An inverted 3D curve passing within allowance of a cone apex, sphere pole, torus sheet pole, horn torus center, or collapsed NURBS `v` side (control points within model tolerance of the first pole) splits there via golden-section search (up to 4 splits; a 5th yields `evaluation.work-exhausted`). Endpoints inside the singular allowance retain the entry `u` with `u' = 0`. Passing across a cone apex to the opposite nappe yields `boundary.inversion-failed`.

## Regions

| Region | Meaning |
| --- | --- |
| `nesting` | Loop roles determined by geometry and classification, independent of face orientation. |
| `declared_orientation` | Loops bound two regions; declared orientation picks one. |
| `whole_surface` | Face covers the full carrier. |
| `domain_exterior` | Carrier domain forms the outer boundary; all loops are holes. |

Domain rules:

- **Unbounded plane:** One outer loop winds around a point of every other loop (non-nested holes). The point is the midpoint of the longest polyline segment, because loops can touch at their vertices. Polylines refine until chord midpoints deviate by at most `1e-3` of the loop UV diagonal.
- **Cylinder, cone, periodic-directrix extrusion, and `u`-only periodic NURBS:** `m` non-contractible loops around the period select `m = 2` (band between loops, contractible holes), `m = 1` (cone region between loop and apex, including apex; degenerate apex loops are valid only here), or `m = 0` (planar rule over periodic lifts). Other counts yield `boundary.nesting-invalid`.
- **Finite NURBS domain:** No rings yields `whole_surface`; a curve-bounded implicit outer yields `domain_exterior`; `FaceLoops::Classified` yields `nesting`; and `FaceLoops::Unspecified` yields `declared_orientation` (left of oriented loops, reaching natural edges when winding just left of a loop is zero). NURBS parameters count as periodic when flagged periodic or when clamped first and last pole columns match in weights and positions within `1e-6` of the control-net diagonal. Other periodic NURBS domains yield `region.domain-unsupported`.
- **Sphere, ring torus, horn torus, and selected spindle-torus sheet:** No rings (or seam/synthesized only) yields `whole_surface` (`4*pi*R^2`, `4*pi^2*R*|r|`, or `2*pi * integral |r|*|R + r cos v| dv` via `closed_form`); other rings yield `declared_orientation`. Spindle torus (`R < |r|`) sheets use `cos a = -R/|r|`: apple `[-a, a]`, lemon `[a, 2*pi - a]`. A torus whose radii differ by at most the model tolerance (`|R - |r|| <= tol`) and that has no selected sheet is a horn torus: its tube touches the axis at the center, where `u` is not defined. A loop that returns from the center to the side it came from turns there in `u` with the region on its left; a loop that passes through the center keeps its `u`. Unselected spindle tori yield `region.domain-unsupported`. Ring and horn torus net loop shifts must sum to zero.
- **Region indicator and Green's theorem:** On spheres, spindle sheets, and ring and horn tori, point membership evaluates via a crossing path from an offset reference point (up to 8 candidate segments; failure yields `evaluation.work-exhausted`). Area and flux integrate on `u in [0, 2*pi)`, `v in [base, base + span]` (ring and horn tori cut at the widest `v` gap). Segments spanning more than `MAX_SPAN_LIFTS` periods yield `evaluation.work-exhausted`.

### Readings and witnesses

`declared_orientation` faces have `declared` and `complement` readings. If one reading has zero area within error, `empty_reading` confirms the non-empty side (or flags a conflict). Otherwise the face reports `reading: declared` with `complement` in `candidates` and caveat `orientation.unconfirmed`; sums and unions propagate `reading: declared` and `complement` candidates.

Witnesses run across each shell containing an unconfirmed face:

- **`owned_pole`:** A resolved degenerate edge at a sphere pole with non-seam analytic edges clearing the pole confirms or conflicts via pole membership.
- **Tangent edge:** An opposite-sense non-seam edge shared with an established face whose normals agree within `1e-2` rad at vertices and midpoint votes `agree` or `disagree`.
- **Shell sign:** A closed shell with one unconfirmed face confirms the reading producing positive outer volume (or negative void volume) beyond error.
- **`shared_sphere`:** `k` linked unconfirmed faces of total declared area `A` on a sphere of area `S` confirm `declared` if `A <= S` and conflict if `A >= (k - 1)S` beyond area errors.

Confirmed faces drop `reading` and `candidates`. Conflicting faces report `consistent: false` and `region.orientation-conflict` with both readings as candidates.

### Procedural carriers

**Evaluated constructions.** Curve-bounded constructions inherit their support chart. Without a solved cache, the IR model-surface evaluator directly evaluates:

- Extrusions with no separate carrier or directrix interval and no revision form (`u` along the directrix)
- Linear sweeps of a directrix (`u` along the directrix)
- Axis revolutions of a directrix (`u` as the angle with period `2*pi`, `v` along the directrix)
- Offsets whose support chain ends at one of these constructions or at a NURBS carrier

The chart is the evaluated point and first partials under the body placement (`N = S_u x S_v`). Bounded faces use the planar rule, or the periodic rule when only `u` is periodic; a carrier periodic in `v` returns `region.domain-unsupported`. A 3D boundary point inverts by Gauss-Newton steps from the preceding sample, or from the nearest four points on a 17-point directrix grid (by 17 angles for a revolution). Exact constructions measure on their solved cache; other constructions measure on a solved cache with a fit tolerance (added to `model_uncertainty`).

**Constant-radius circular blends.** A constant-radius circular blend with no native construction forms a canal of radius `r = |radius|` between its two support charts (a zero-radius blend support is its spine curve):

- **Frame and chart:** At spine parameter `t`, Newton steps on the foot points solve the ball center `C` at distance `r` from both supports in the section plane through the spine point. With `E0` and `E1` as unit directions from `C` to the contacts, `T` as unit `E0 x E1` along the spine, and `alpha` as the signed angle from `E0` to `E1` about `T`, the chart is `B(t, s) = C(t) + r (cos(s alpha) E0 + sin(s alpha) T x E0)`, placing `s = 0` on support 0 and `s = 1` on support 1.
- **Derivatives and normal:** `B_s` is exact; `B_t` combines second-order differences of `C`, `E0`, `T`, and `alpha` over a step of `1e-4` of the spine domain (one-sided across a spine knot or domain end). The normal is `(B - C) / r`; the section at the middle of a face's boundary spine interval (or of the spine domain) decides whether it is `S_t x S_s` or its opposite.
- **Rules and failures:** Region rules match an evaluated construction with `u = t`, and the canal adds no fit tolerance. A non-converging center, a center on a support, or parallel contact directions return `evaluation.no-value`. A variable radius law, a non-circular section, a missing spine or support, a support that is a nonzero-radius blend or an offset of a blend, and a face on a zero-radius blend return `carrier.procedural-unevaluated`.

**Procedural carrier sampling.** A procedural surface without an admitted measurement chart uses the IR's parameter-preserving surface sampler (shared with the STEP writer):

- A successful fit supplies a NURBS chart. Measurement compares the chart with the surface at points of its own in each knot span, because the writers use the same fitter. The larger of the residual limit that the fitter states and the distance found enters the face's `model_uncertainty`. A surface without a point at a check is not fitted.
- An unsuccessful fit retains the carrier's unavailable reason, and a session resource refusal ends the measurement.
- A curve-bounded construction whose own boundary is the outer boundary is not sampled: its stored pcurves bound only its holes, so they do not define the patch domain, and the carrier retains `carrier.procedural-unevaluated`.
- The fit of a constant-radius circular blend with no native construction uses the normal of its canal chart (pointing away from the ball center). At the middle of the fit's `u` domain, the section is an arc shorter than a half circle, so its midpoint lies away from the center beyond the chord between its `v` ends; where `S_u x S_v` points the other way, the fit records a reversed normal.
- Sampling uses the IR sampler's shared evaluation, sample, and pole limits. Reported measurement work covers chart integration and boundary work, excluding sampler work. Existing charts retain their evaluation path.

A procedural carrier that still has no chart after these steps returns `carrier.procedural-unevaluated`.

### Polygonal carriers

A polygonal carrier is a triangle mesh:

- **Placement and closure:** The composed placement maps each vertex (it need not be a similarity), and equal stored coordinates merge into one vertex. The mesh is closed when every directed side `(p, q)` with `p != q` occurs once and its reverse occurs once.
- **Measures and errors:** A triangle `a b c` has normal `(b - a) x (c - a)` under the face sense. A face without loops has region `whole_surface`:
  - `area`: summed triangle area (`closed_form`), with model uncertainty `s` times half the summed perimeters plus the placement term.
  - `bbox`: `tight` box of the corners (`closed_form`), with uncertainty `s`.
  - fluxes: summed closed-form triangle integrals, with numeric error `16 * eps` times the summed `|N|` times the component's power of the largest corner distance from `P_ref`.
- **Omissions and loops:** A polygonal face has no extent, parameter range, or trimming edge; `loop_normal` is `not_determinable` and `whole_surface` establishes its orientation. A face with loops returns `region.polygonal-loops`.
- **Work budget:** Placement consumes one work unit per vertex; area and box, closure, and fluxes each consume one work unit per triangle.

## Extents and boxes

- **Cylinder / cone:** `axial_range`, `axial_extent`, `angular_sweep` (gaps below `max(tolerances.angular, allowance / r_max)` closed), and cone `radius_range` (`0` when apex is included; elliptic cones return `sweep.unsupported-carrier` / `carrier.elliptic-cone`).
- **Sphere:** `latitude_range` and `angular_sweep` (negative radii map latitude `-v` and longitude `u + pi`).
- **Ring torus:** `angular_sweep` with gap closure `max(tolerances.angular, allowance / (R + |r|))` and uncertainty `tau_b / (R - |r|)`.

Bounding box evaluation uses one method per carrier family:

| Carrier / Entity | Method | Kind and Bounds |
| --- | --- | --- |
| Plane, cylinder, extrusion, linear sweep, and offsets of these | `boundary_extremum` | Exact boundary box. |
| Constant-radius circular blend (canal face) | `boundary_extremum` | `conservative` (boundary box widened by `2r`, with `bbox.boundary`). |
| Cone, sphere (6 axis points), ring or horn torus (4 stationary points per axis) | `critical_points` | Boundary extremes plus interior carrier critical points. |
| Positive-weight NURBS face | `surface_subdivision` | Clipped Bezier patches refined to `tight` within `max(boundary_tol, 1e-8 * hull_diag)` (up to 65,536 patches, 1,048,576 work units, 1/16 remaining face allowance). |
| Positive-weight NURBS face (subdivision fallback) | `control_hull` | `conservative` with `bbox.boundary`. |
| Other procedural faces | — | Unavailable (`bbox.interior-unbounded`). |
| Vertices on a body (`vertex_box`) | `closed_form` | Exact vertex bounding box. |

Body and document bounding-box unions are `tight` only when every member is `tight`. NURBS faces also report `u_range` and `v_range`.

## Orientation and surface rows

Face `orientation` compares `declared_normal` against `loop_normal` (`consistent`: `true`, `false`, or `null`). Body and document `orientation` summarize `inconsistent_faces`, `mixed_faces`, `unconfirmed_faces`, and `conflict_faces`.

`measure --surface ID` reports carrier parameters, `placement`, directly referencing `bodies` and `faces`, and `status` (no bounded measures). Unused surfaces use `{"space": "stored"}`; surfaces shared across bodies with different placements report `placement.carrier-shared`.

## Placement space

Rows include `placement`: `{"space": "model"}`, `{"space": "occurrence", "occurrence": ID}`, `{"space": "instance", "chain": [ID, ...]}`, or `{"space": "stored"}`.

`--occurrence` and `--instances` measure the current state of the product (`cadir-v11.md` §6.7): the active configurations, the arrangements, the overrides of each instance, and the current poses replace the stored placement, prototype, suppression, and visibility of an occurrence.

The document can leave the values of an instance open: they resolve through a marked scope, configuration, or arrangement (`cadir-v11.md` §5.11, Unstated values), or through a configuration that the document does not hold or whose ancestors form a cycle. What is below such an instance is open also. The measurement then takes a value nevertheless and says so. That value leaves out every configuration of a parent chain in which one is marked or not in the document, or which forms a cycle. Where there is such a chain, or where the scope or an arrangement that the scope or the configuration puts in force is marked, it also leaves out every arrangement that these two put in force. An arrangement that an occurrence uses, or that an arrangement above names for it, applies also when it is marked. An instance row has `unsettled_by`, the ID of the record that leaves it open; a scope has the ID of its definition. The member is absent when the document settles the instance. For each such record the report has the caveat `instance.unsettled`, and a warning names it. The caveat also covers an instance that has no row because that value puts it out of the product, and the instances of `--occurrence`. The tab-separated tables have the column `unsettled_by`.

An occurrence can state no placement. The measurement then takes the occurrence at the origin of its owner and names it: an instance row has `unstated_placement`, the ID of the first such occurrence of its chain, and the `occurrence` block has `unstated_placements`. The tab-separated tables have the column `unstated_placement`. The members are absent when each placement is stated.

In occurrence space (`--occurrence [PARENT...] TARGET`), bodies are placed via `T(top) o ... o T(TARGET) o Body.transform` across the target and its subtree. Each instance shows its prototype's bodies, or the bodies that a definition above it lists for it in `instance_bodies`. The query measures the instance it names and its subtree whether or not they are suppressed or inactive. The report includes an `occurrence` block (`occurrence`, `prototype`, `chain`, `transform`, `bodies`, breadth-first `descendants`). Placement failures emit no rows and populate `occurrence.unavailable` (`placement.occurrence-chain-broken`, `placement.occurrence-scale`, `placement.prototype-unresolved`, `placement.non-finite`, `placement.occurrence-body-repeated`, `placement.occurrence-empty`).

With `--instances`, measurement enumerates every active, non-suppressed instance from each root definition (plus unlisted and root-owned bodies), without the occurrences that a feature after the rollback creates (`cadir-v11.md` §6.7; `--evaluation` measures its state with every occurrence), places each body by `T(top) o ... o T(occurrence) o Body.transform` (with the bodies that `instance_bodies` lists for it), emits one row per placed instance with `{"space": "instance", "chain": [ID, ...]}`, and totals `area`, `closed_volume`, and `bbox` across all instances. Enumeration failures emit no rows and report unavailable document totals with `placement.occurrence-chain-broken` (cycle), `placement.non-finite` (non-finite transform composition), or `evaluation.work-exhausted` (`> 2^20` instances). `diff --geometry` always runs in model space.

## Shells, volume, centroid, and mass properties

A shell is closed when every non-degenerate edge has as many forward as reversed coedge uses (seam coedges count as two; an edge along which a solid touches itself has two or more of each). Around an edge with more than two uses, material and empty space alternate at a quarter, a half and three quarters of its range: the faces leave it in different directions, their coedge senses alternate, and their order is the same at all three. Such an edge is open where a face is stated twice, where parts of the shell overlap there, where two faces leave it on the same side of a common tangent plane, and where a direction has no closed form. A direction has one on a line, a circle or an ellipse, which can be the cache of a procedural curve, between planes, cylinders, cones, spheres and tori that are not procedural, also placed ones without distortion, away from an apex or a pole. The rule looks at the edge alone, at these three points. Parts of a shell that overlap elsewhere, or a solid stated twice without a shared edge, leave the shell closed, and their volumes add. In a closed shell no face reaches a natural domain edge (`whole_surface`, `domain_exterior`, or indicator-1 `declared_orientation`). Open shells list up to 16 open edges, total open edge count, and `natural_edge_faces`. Whole NURBS faces are closed when each axis is periodic, joins clamped opposite edges, or collapses to poles. A face on a closed mesh reaches no natural domain edge.

Face fluxes (`N = S_u x S_v`, `d = P - P_ref`, with `P_ref` at the body edge/vertex box center or else at the center of the faces' whole carriers, including polygonal carrier vertices) compute:

- Volume: `V = sum sigma * Phi_V`
- Centroid: `C = P_ref + M / V`
- Closure vector: `Z = sum sigma * Phi_N` (reported under `face_sense` and `loop_winding`)
- Second moments of volume: `second_moments` about `C` in `mm5`
- Area moments: `Phi_A`

Volume and centroid (from `face_sense`) are measured when all five conditions hold in order:

1. Every shell is closed (`volume.shell-open`).
2. Every face has a flux (`aggregate.member-unavailable`).
3. Every face orientation is consistent and confirmed (`volume.orientation-conflict` / `volume.orientation-unverified`).
4. `|Z|` is within closure tolerance (`volume.closure-flux`).
5. Outer shell volume is positive and void shell volumes are negative (`volume.orientation-conflict`).

Failing bodies include applicable `face_sense`, `loop_winding`, and `complement` candidates. Open bodies with faces report `area_centroid`. `document.closed_volume` sums body volumes.

- **Tolerance and uncertainty:** The surface tolerance `s` includes the carrier's fit tolerance and a polygonal carrier's chordal deflection; the trim tolerance `t` includes the fit tolerance of the edge curve's solved cache. Volume and moment `model_uncertainty` accumulate per-face surface tolerance terms (`A s`, `A s d`, `A s d^2`), per-edge-use trim tolerance terms (`(1/3) L t rho`, `(1/4) L t rho^2`, `(1/5) L t rho^3`), and placement uncertainty.
- **Mass properties on closed bodies:**
  - `second_moments`: `S - m m^T / V` (`mm5`).
  - `principal_moments` (sorted ascending via cyclic Jacobi) and unit `principal_axes` (largest-magnitude component positive; gaps within `1e-6 * max_moment + 2 * error_sum` return `mass.principal-axes-degenerate`).
  - With `--density VALUE` (positive `kg/m^3`): `mass = rho * V` (`kg`) and `inertia = rho * (tr(M) I - M)` (`kg.mm2`).
  - `cadmpeg_measure::mass_properties` normalizes units (`kg`/`g`/`lb`, `mm`/`m`/`cm`/`in`, `mm3`/`m3`/`cm3`/`in3`, `kg/mm3`/`kg/m3`/`g/cm3`/`kg/in3`/`lb/in3`, `kg.mm2`/`kg.m2`/`kg.cm2`/`g.cm2`, `K`/`°C`), separates inertia reference points (centroid vs parent origin via explicit parallel-axis shift), rotates symmetric 3x3 tensors (`R T R^T`), attributes supplied assertions to their source, basis, and owner, reports stale/inconsistent values after density edits, and evaluates directional thermal-expansion tensors under temperature applicability intervals without treating missing units, conditions, or components as zero.

## Comparison

ID-free comparison (`diff --geometry`) measures all bodies in model space and matches them geometrically:

- **Placement class:** `trivial` (no occurrences, or local prototypes only and each body placed exactly once at the identity by the enumeration of `--instances`) vs. `occurrences` (enumerates non-suppressed local occurrence paths up to `2^20` instances, comparing `instances` count and 1-to-1 `instance_placement` distances).
- **Numeric tolerance:** `t = e_a + e_b + u_a + u_b + floor * max(|a|, |b|, L^d)` (default `floor = 1e-9`, `L` = larger document diagonal, `d` = quantity dimension).
- **Body rows:** Compares `area`, `volume`, `centroid`, `area_centroid`, `length`, `bbox` (`equal` for two `tight` boxes, else `containment` using lower bounds), `closed`, and non-null `orientation.consistent`. Bodies with no numeric quantities compare signatures (kind, entity counts, `vertex_box`, reason codes).
- **Classes and verdict:** Pairwise-compatible bodies pair in ID order (`compare.ambiguous-class` for non-transitive classes; `compare.unmeasured-body` if no comparable quantity). Verdict is `disagree` on any mismatch or unmatched body, `inconclusive` if any cause applies, else `agree`.
- **Signature pairs:** Bodies left unmatched by compatibility classes pair by signature (`pairing: "signature"`; class pairs use `"compatible"`):
  - **Signature:** A body's signature consists of its kind, face, edge, and vertex counts, and face count per surface kind; a body with no faces remains unmatched.
  - **Pairing:** Equal-signature groups with one body per document pair directly. In larger groups, two bodies pair when each is the other's strictly least distance, repeated until no pair forms.
  - **Distance metric:** Sums `|a - b| / max(|a|, |b|)` over `area` and `volume`, plus the largest corner offset over the larger box diagonal (`bbox`, else `vertex_box`), measured on both sides. No shared quantity means no distance, and a tie pairs neither body.
  - **Cause:** A signature pair with no disagreeing row is inconclusive (`compare.signature-pair`).
- **Surface distance:** Tessellates each paired body's trimmed faces and places the vertices in model space, then compares vertices and triangle centroids in both directions to the nearest triangle:
  - **Tessellation parameters:** Uses model-space chord deviation `0.001` of the larger body-box diagonal (or of `10` when that diagonal is `0`), clamped to `[0.001, 1]`, divided by the body transform's largest stretch when positive, and angle `0.25` radians.
  - **Tolerance:** The sum of each side's model-space chord bound (the local chord times its largest stretch, or `0` for a zero linear map) and scaled mesh deviation, both linear tolerances, and the relative floor times the larger body-box diagonal.
  - **Diagnostics:** A refused face, an exhausted refinement, a mesh that cannot be placed, or a mesh with no triangles gives `compare.surface-unverified`. For each refused, exhausted, or unplaceable face, `geometry.surface_diagnostics` lists `a`, `b`, `side`, `face`, `status`, and `reason`. The face is on body `a` when `side` is `a`, else on body `b`. A mesh that places no triangles gives `compare.surface-unverified` without a face row. This sampled check can miss differences between sample points.
- **Work cap:** Candidate pair evaluations are filtered by signature and box overlap and capped at `max(2^20, k * total_bodies)` (`comparison.work`; refusal at stage `measure`).

## Tessellation diagnostics

`cadmpeg measure --mesh` tessellates each face of each body in scope and writes `measure.mesh`.

| Flag | Default | Scope / Behavior |
| --- | --- | --- |
| `--mesh` | — | Enables face tessellation and populates `measure.mesh` in JSON and text output. |
| `--chord FLOAT` | `0.01` | Chord deviation in model length units. Requires `--mesh`; non-finite or `<= 0` exits `2`. |
| `--angle FLOAT` | `0.25` | Largest angle in radians. Requires `--mesh`; non-finite or `<= 0` exits `2`. |
| `--body` | all bodies | Limits tessellation to matching bodies. |
| `--occurrence` | — | Limits tessellation to bodies in that occurrence. |
| `--instances` | — | Limits tessellation to bodies placed by the instances pass. |
| `--face`, `--edge`, `--surface` | — | Leaves all bodies in scope. |
| `--tsv` | — | Prints the measure table instead of text output. With `--mesh`, prints one row per face: `body`, `face`, `status`, `triangles`, `vertices`, `max_boundary_deviation`, `reason`. |

Each face row in `measure.mesh` includes `body`, `face`, `status`, `triangles`, `vertices`, and (when the tessellator returns a mesh) `max_boundary_deviation`:

- `meshed`: tessellation succeeded (no `reason`).
- `exhausted`: `reason` names the limit that stopped refinement before the chord and angle limits were verified: the vertex limit of one face mesh, or a triangle too small to split or an edge at its sample limit.
- `refused`: `triangles` and `vertices` are `0`, with `reason` set to the tessellator's refusal.

`measure.mesh.summary` reports `total_faces`, `meshed`, `exhausted`, `refused`, `total_triangles`, and `total_vertices`. `measure.mesh.chord` and `measure.mesh.angle` (in radians) record the tolerances used.

Because `measure` is not a verdict, `cadmpeg measure --mesh` exits `0` even when a face is refused. `diff --geometry` uses the same tessellator for surface-distance checks (see [Comparison](#comparison) for its tolerances and `geometry.surface_diagnostics`).

## Numerical caveats and before/after checks

Three steps rely on sampling or geometric assumptions:

1. Winding numbers use loop polylines refined to `1e-3` of the UV box diagonal (narrower features can flip winding).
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

The findings pass resolves face boundaries, regions, and witnesses, integrates areas and volume/closure fluxes on closed shells (using closed-form `h A / 3` and `n A` on planes), and uses the measurement pass allowance (`MAX_FACE_MEASURE_WORK` per face, `MAX_EDGE_MEASURE_WORK` per edge). Session resource refusals fail at stage `check`. A body with a declared measure is measured once under an allowance of its own, for the comparison and for these findings; the findings pass measures the edges and faces that this allowance did not finish, so a declared measure never hides a check.

Unsupported geometry alone does not count toward `measurement_incomplete`. For example, a ring on a doubly periodic NURBS surface or a periodic NURBS surface with an implicit outer boundary has no supported region rule: the pass can check ring and pcurve order, but the loop normal and face flux remain indeterminate. A lower count does not imply that more orientations or volumes were determined.

### Declared geometry quantities and control counts

The STEP reader compares supported assembly, PMI, and saved-view control counts
and records discrete count measures (`DeclaredQuantity::Count`) for assembly
`number of children` and saved-view `number of views`. Unresolved targets and
invalid counts remain opaque. See
[STEP control counts](formats/step.md#product-structure-assemblies-and-validation-properties).

`check` compares `model.declared_measures` (from STEP validation properties) against measured body quantities (visible solid/sheet bodies for part targets; listed bodies for geometry targets), per-occurrence placements (`DeclaredTarget::Occurrence`), and discrete counts (`DeclaredQuantity::Count`). Scalars agree within `numeric_error + model_uncertainty + precision`; centroids use Euclidean distance with `precision * sqrt(3)` and report signed differences (`recovered - declared`) on each axis.

- Assembly `number of children` mismatch (when `basis` is `validation` or absent) -> `declared_measure` **error** (fails `check`), naming the definition with both stated and recovered numbers.
- PMI counts (annotations, dimensional locations, dimensional sizes, geometric tolerances, composite tolerances, datum features excluding datum targets, datum targets), saved-view counts, attribute counts, and ply counts -> `declared_measure` **warning** (does not fail `check`).
- `validation` (or absent `basis`) geometric disagreement -> `declared_measure` **error** (fails `check`).
- `cache` disagreement -> `declared_measure` **warning**.
- Missing targets (`declared.target-unresolved`, `declared.no-members`, `declared.not-reported`) and incomparable scopes (`declared.target-state`, `declared.target-assembly`, `declared.void-shell`, `declared.aggregate-unavailable`, `declared.geometry-class`, `declared.per-path-unavailable`, `declared.subject-unavailable`) -> `declared_measure` **warning**.
- When an assembly with repeated occurrences of a shared component carries only a root-level aggregate centroid and no per-occurrence declared measures, `check` reports `declared.per-path-unavailable` instead of inferring per-path agreement from the aggregate. It also reports the code for a declared value of an occurrence that the document leaves open (Placement space).
- Structured comparison results (`cadmpeg_measure::compare_declared`) preserve source property, scope, units, declared value, computed value, tolerance, signed difference, and outcome class (`Matched`, `Mismatched`, `Missing`, `Incomparable`).

## Pass allowance and reader duties

A measurement pass receives a budget of `max(MEASURE_PASS_WORK_FLOOR, k * (faces + edges))` work units (`k` from `--limits`), with per-face and per-edge slices (`evaluation.work-exhausted` on exhaustion; reported in `document.work`). Faces draw in ascending order of inverted NURBS curve poles (then ID order) so expensive boundaries do not starve cheaper faces.

Readers must ignore unknown fields, dispatch unknown `reason`/`code` values via `category`, and never parse human-readable `message` text.
