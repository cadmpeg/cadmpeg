<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# DIN 66301 VDA-FS `.vda` format specification

## 1. Physical framing and lexical grammar

DIN 66301 VDA-FS (*Verband der Automobilindustrie – Flächenschnittstelle*) is a plain-text ASCII exchange format originally standardized for automotive free-form curves and surfaces in two published revisions: **VDA-FS 1.0** (`vda:v1`) and **VDA-FS 2.0** (`vda:v2`).

1. **80-column card records:** Physical lines carry statement data in columns 1–72 (0-based bytes `0..72`) and an optional ASCII numeric sequence number in columns 73–80 (digits and spaces). Unlike IGES Fixed ASCII, column 73 never carries a section letter (`S`, `G`, `D`, `P`, or `T`).
2. **Comments:** Outside `HEADER / n` verbatim text blocks, `$$` begins a line comment running to column 72.
3. **Statements and continuations:** Named statements have the form `<name> = <KEYWORD> / <arg1>, <arg2>, ...` and may span multiple continuation lines until the next statement header (`<name> = ...`, `BEGINSET`, `ENDSET`, or `END`). Real literals may use standard `E`/`e` or Fortran `D`/`d` exponents.
4. **Units:** DIN 66301 specifies coordinates in millimeters (`mm`) by default. When a `HEADER` explicitly declares another length unit (`CM`, `M`, or `INCH`), coordinates and translations are scaled to millimeters.

## 2. `HEADER` and administrative metadata

A file opens with `<name> = HEADER / <n>`, immediately followed by `n` physical 80-column lines whose columns 1–72 store verbatim administrative text (sender, author, CAD system, date, project, part name, VDA-FS version `1.0`/`2.0`, optional unit declaration, and tolerance). Comment delimiters `$$` are not active inside the `n` header lines.

## 3. VDA-FS 1.0 geometry and grouping (`vda:v1`)

- **`POINT`:** `name = POINT / x, y, z` defines a single 3D point.
- **`PSET`:** `name = PSET / n, x1, y1, z1, ..., xn, yn, zn` defines an ordered set of `n` 3D points.
- **`MDI`:** `name = MDI / n, x1, y1, z1, vx1, vy1, vz1, ...` defines an ordered set of `n` 3D points paired with normal/direction vectors.
- **`CURVE`:** `name = CURVE / n, t0..tn, (ord_k, ax[ord_k], ay[ord_k], az[ord_k])_{k=1..n}` defines a piecewise polynomial space curve over strictly increasing breakpoints `t_0 < ... < t_n`. On segment `k`, the local normalized parameter is `w = (t - t_k) / (t_{k+1} - t_k) in [0, 1]` and each coordinate evaluates as `sum_{j=0}^{ord_k - 1} a_j * w^j`. Converting each segment from power basis to Bernstein (Bézier) control points of uniform degree `D = max_k (ord_k - 1)` yields an exact clamped B-spline (`NurbsCurve`).
- **`SURF`:** `name = SURF / nu, nv, u0..unu, v0..vnv, (u_ord, v_ord, ax, ay, az)_{patch}` defines an `nu x nv` tensor-product grid of polynomial patches (patches ordered with `u` varying fastest; within each patch, `u`-power varies fastest: `index = pv * u_ord + pu`). Separable power-to-Bézier conversion along `u` and `v` yields an exact clamped tensor-product B-spline (`NurbsSurface`).
- **`GROUP`:** `name = GROUP / member1, member2, ...` names a logical grouping of entities (including nested groups).
- **`END`:** marks the end of the VDA-FS file.

## 4. VDA-FS 2.0 extensions (`vda:v2`)

VDA-FS 2.0 extends DIN 66301 with:

- **`CIRCLE`:** `name = CIRCLE / cx, cy, cz, r, vx, vy, vz, wx, wy, wz, alpha1, alpha2` defines a 3D circular arc or full circle (`alpha1, alpha2` in degrees; `v` is the 0° unit reference direction and `w` is the 90° unit direction so the circle axis is `v x w`).
- **`CONS`:** `name = CONS / surf_name, [curve_name, s1, s2,] n, t0..tn, (ord_k, au[ord_k], av[ord_k])` defines a 2D piecewise polynomial curve in the global `(u, v)` parameter space of `surf_name`, optionally paired with an explicit 3D partner `CURVE` (`curve_name, s1, s2`). Sub-intervals are trimmed exactly via power-to-Bézier conversion and de Casteljau subdivision into clamped `PcurveGeometry::Nurbs` carriers.
- **`FACE`:** `name = FACE / surf_name, n_loops, (n_edges, (cons_i, t_start_i, t_end_i)...)` defines a trimmed surface backed by `surf_name` and bounded by closed loops of `CONS` curve segments (respecting reversed traversal when `t_start > t_end`). When a referenced `CONS` includes a matching partner 3D `CURVE`, the partner is trimmed exactly; compact `CONS` curves without a partner reconstruct 3D `NurbsCurve` edge carriers via adaptive cubic Hermite composition of `S(u(t), v(t))` with exact analytic partial derivatives. Loops are validated for closure in both `(u, v)` and 3D space, classified into outer and inner hole loops by signed 2D area and containment, and oriented CCW (outer) / CW (holes). Invalid, discontinuous, open, or out-of-domain faces fall back to the untrimmed `SURF` sheet face with explicit loss `vda/face.trimming-not-transferred`. Two loops cross where their curves pass through each other by more than the chords by which they are tested can differ from them. A hole inside another hole is kept and charges `vda/face.hole-inside-hole`.
- **`TOP`:** `name = TOP / face1, cons1, t1a, t1b, face2, cons2, t2a, t2b [, tol]` records topological adjacency between two `FACE` entities sharing boundary `CONS` segments within `max(tol, part_tol)`. Valid matching boundary pairs unify their edges and corner vertices, link radial coedge twins, merge connected faces into a single `Shell` / `Body`, propagate consistent face orientation, and promote closed 2-manifold shells with positive enclosed volume to `BodyKind::Solid`. Unresolvable, self-referencing, non-manifold, or out-of-tolerance `TOP` records emit explicit loss `vda/top.adjacency-not-transferred`.
- **`SET` and `BEGINSET` / `ENDSET`:** define named sets explicitly (`SET / ...`) or lexically (`name = BEGINSET` / `BEGINSET / name` ... `ENDSET`).
- **`TMAT`, `TLIST`, `TRANS`, `COPY`:** define 3x4 (or 4x4 affine) transformation matrices, composed transform lists, and transformed placements of referenced entities.
