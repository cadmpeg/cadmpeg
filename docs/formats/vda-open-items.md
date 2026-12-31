<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# VDA-FS open items

### VDA-01. Trimmed `FACE` loop reconstruction from `CONS` parameter-space curves

**Question.** Across independent CAD exporters, do any VDA-FS 2.0 writers emit `CONS` parameter curves in patch-local `[0, 1]` coordinates instead of global `SURF` `(u, v)` breakpoints, or omit tolerance hints on high-curvature trims?

**Known.** `FACE` entities reference a `SURF` and one or more loops of `(cons_name, t_start, t_end)` triples where each `CONS` defines a 2D piecewise polynomial curve in global `(u, v)` space (supporting both Form A with explicit partner 3D `CURVE` and compact Form B without a partner). The decoder now trims `CONS` curves exactly via de Casteljau subdivision, reconstructs 3D edge curves from the partner `CURVE` when consistent or via adaptive cubic Hermite composition of `S(u(t), v(t))`, validates UV and 3D closure, and orients outer loops CCW and inner holes CW. Invalid, open, discontinuous, or out-of-domain faces fall back to the untrimmed `SURF` with explicit loss `vda/face.trimming-not-transferred`.

**Need.** Verify against independent VDA-FS 2.0 exports of planar trimmed rectangles and curved patches with circular holes that all exporters use global `(u, v)` domain coordinates matching `SURF` breakpoints.

### VDA-02. `TOP` face-adjacency stitching and shell closure

**Question.** Do any VDA-FS 2.0 preprocessors emit multi-pair `TOP` syntax beyond the 8/9-parameter pair form or rely on non-manifold multi-face joins?

**Known.** Standard 8- and 9-parameter `TOP / face1, cons1, t1a, t1b, face2, cons2, t2a, t2b [, tol]` records now stitch matching trimmed `FACE` boundary segments within `max(tol, part_tol)`, unifying shared edges and vertices, linking radial coedge twins, grouping connected faces into shells, propagating consistent orientation, and promoting closed 2-manifold shells with positive enclosed volume to `BodyKind::Solid`. Unresolvable, self-referencing, non-manifold, or out-of-tolerance `TOP` records emit explicit loss `vda/top.adjacency-not-transferred`.

**Need.** Check independent closed multi-face VDA-FS 2.0 exports for any alternate `TOP` parameter orderings or non-pair record variants.

### VDA-03. `TMAT` / `TLIST` row-major vs column-major conventions across preprocessors

**Question.** Do all VDA-FS 2.0 preprocessors store `TMAT` 12-real and 16-real matrices in row-major `[R | t]` layout, or do some systems transpose the linear block or place translation in the final row?

**Known.** DIN 66301-2 defines `TMAT` as an affine transformation matrix applied to entities via `TRANS`/`COPY` or `TLIST`. Currently 12-real and 16-real matrices are parsed in row-major `[R | t]` form and applied to referenced bodies.

**Need.** Export a translated and rotated cube using `TMAT` and `TRANS`/`COPY` from an independent VDA-FS 2.0 writer and verify the resulting vertex coordinates against the parsed matrix layout.
