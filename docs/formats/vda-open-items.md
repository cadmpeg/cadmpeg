<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# VDA-FS open items

### VDA-01. Trimmed `FACE` loop reconstruction from `CONS` parameter-space curves

**Question.** When a VDA-FS 2.0 `FACE` references `CONS` curves that omit an explicit 3D `CURVE` partner (compact `CONS` form), what tolerance and polynomial-composition strategy should produce closed 3D edge curves matching `S(u(t), v(t))` across all CAD exporters?

**Known.** `FACE` entities reference a `SURF` and one or more loops of `(cons_name, t_start, t_end)` triples where each `CONS` defines a 2D piecewise polynomial curve in `(u, v)` space. Currently the underlying `SURF` is lowered as an untrimmed sheet face with explicit loss `vda/face.trimming-not-transferred`.

**Need.** Export a planar trimmed rectangle and a curved trimmed patch with one outer loop and one circular hole as VDA-FS 2.0, then verify both `CONS` parameter-domain conventions (global `u, v` vs patch-local `[0, 1]`) and loop winding orientation against the expected face area.

### VDA-02. `TOP` face-adjacency stitching and shell closure

**Question.** How do VDA-FS 2.0 `TOP` records express edge orientation, gap tolerance, and multi-face non-manifold joins when stitching adjacent `FACE` entities into connected `Shell` and `Solid` bodies?

**Known.** `TOP` records pair two `FACE` entities along corresponding `CONS` parameter intervals. Currently `TOP` records are parsed and inventoried with explicit loss `vda/top.adjacency-not-transferred`.

**Need.** Export a closed two-face or six-face box as VDA-FS 2.0 with `FACE` and `TOP` records and compare the `TOP` parameter intervals and shared-edge tolerances against the stitched boundary edges.

### VDA-03. `TMAT` / `TLIST` row-major vs column-major conventions across preprocessors

**Question.** Do all VDA-FS 2.0 preprocessors store `TMAT` 12-real and 16-real matrices in row-major `[R | t]` layout, or do some systems transpose the linear block or place translation in the final row?

**Known.** DIN 66301-2 defines `TMAT` as an affine transformation matrix applied to entities via `TRANS`/`COPY` or `TLIST`. Currently 12-real and 16-real matrices are parsed in row-major `[R | t]` form and applied to referenced bodies.

**Need.** Export a translated and rotated cube using `TMAT` and `TRANS`/`COPY` from an independent VDA-FS 2.0 writer and verify the resulting vertex coordinates against the parsed matrix layout.
