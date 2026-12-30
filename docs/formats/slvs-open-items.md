<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SolveSpace `.slvs` open items

### SL-5395. Exact `Group`, `Request`, and `Constraint` numeric type catalogs

**Question.** Which numeric codes beyond the observed values occur for `Group.type`, `Group.subtype`, `Group.meshCombine`, `Request.type`, `Constraint.type`, and `Style.widthAs`?

**Known.** Group records carry decimal `Group.type` codes (`5000`, `5001`, `5100`, `5101`, `5200`, `5201`, `5300`), optional `Group.subtype` (`6000`, `6001`, `7000`, `7001`), and optional `Group.meshCombine` (`1`, `2`). Request records carry `Request.type` (`100`, `101`, `200`, `400`, `500`). Constraint records carry `Constraint.type` codes from `20` through `130` with `ptA.v`, `ptB.v`, `entityA.v`, `entityB.v`, `valA`, `other`, `reference`, and `disp.offset.*`.

**Need.** Author minimal single-feature `.slvs` parts covering each sketch entity, constraint, and group operation (including helix, revolve, mirror, and boolean combinations), then record each numeric code and field signature.

### SL-5395A. `Group.remap` row fields and persistent-identity mapping

**Question.** What are the exact semantics of the three columns inside `Group.remap={...}` rows?

**Known.** Each line inside `Group.remap={` contains three whitespace-separated fields: a decimal integer index, an 8-digit hexadecimal handle, and a decimal tag (often `0` or `1002`).

**Need.** Create a minimal part with a sketch and extrude, add and delete one sketch segment, save before and after, and compare `Group.remap` entries against generated entity handles.

### SL-5395B. Cached `Surface` and `Curve` parameterization and trim loop winding

**Question.** How are `TrimBy` orientation flags, `Surface` knot vectors (when degree exceeds 2 or control points are rational), and `Curve` `is_exact=0` polyline links mapped into connected B-rep shells?

**Known.** Exact `Surface` records carry `(deg_m + 1) * (deg_n + 1)` `SCtrl` entries with degrees in `{(1,1), (1,2), (2,1), (2,2)}` and `TrimBy` lines with `<curve_handle> <flag:0|1> <p0.xyz> <p1.xyz>`. Exact `Curve` records carry `degree + 1` `CCtrl` entries with degrees `1` or `2`, plus `CurvePt` sample rows.

**Need.** Save a minimal box and a minimal cylinder in `.slvs`, verify `TrimBy` loop ordering and normal orientation against `Surface` control points, and confirm whether non-exact curves always carry closed `CurvePt` polylines linking `surf_a` and `surf_b`.

### SL-5395C. Trailing sections and newer `.slvs` revision tags

**Question.** Do any `.slvs` versions emit a revision identifier other than `SolveSpaceREVa` or record sections beyond `Group`, `Param`, `Request`, `Entity`, `Constraint`, `Style`, `Surface`, and `Curve`?

**Known.** Observed files open with `B1 B2 B3` followed by `SolveSpaceREVa` and terminate with `AddConstraint` or `AddCurve`.

**Need.** Save a minimal part containing a mesh import, image background, and triangle-mesh export cache across current SolveSpace releases and inspect the header tag and section keywords.
