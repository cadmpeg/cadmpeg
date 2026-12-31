<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# BRL-CAD open items

### BRL-01. Analytic CSG primitive lowering

**Question.** How should the remaining BRL-CAD v5 CSG primitives (`ID_HALF`, `ID_PIPE`, `ID_SKETCH`, `ID_EXTRUDE`, `ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`, `ID_ETO`, etc.) be parsed and lowered into CADIR B-rep bodies or feature records?

**Known.** `ID_ARB8` (including collapsed ARB7/ARB6/ARB5/ARB4), `ID_ARBN` (bounded convex half-space intersection), `ID_SPH` / orthogonal `ID_ELL`, `ID_TOR`, and right-circular `ID_TGC` / `ID_REC` (cylinder, frustum, pointed cone) are now parsed from big-endian IEEE-754 `f64` bodies and lowered into exact closed `BodyKind::Solid` B-reps. General `ID_ELL` and elliptical/oblique `ID_TGC` lower into watertight closed `CornerShadedList` tessellations. Unsupported, malformed, empty, or unbounded primitives continue to emit `brlcad/csg.primitive-decode-pending`.

**Need.** Author minimal single-primitive v5 `.g` fixtures for the remaining primitive classes (`ID_PIPE`, `ID_SKETCH`, `ID_EXTRUDE`, `ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`, `ID_ETO`, `ID_HALF`) and define CADIR lowering rules.

### BRL-02. Non-union CSG boolean evaluation on `ID_COMBINATION`

**Question.** How should `ID_COMBINATION` trees containing `COMB_TOKEN_INTERSECT` (`+`), `COMB_TOKEN_SUBTRACT` (`-`), `COMB_TOKEN_XOR` (`^`), and `COMB_TOKEN_NOT` (`!`) lower into CADIR design boolean features or evaluated solids?

**Known.** The decoder validates the RPN expression, parses all leaf names and 4x4 matrices, lowers pure-union combinations into CADIR `ProductDefinition` / `Occurrence` hierarchies (including exact B-rep and tessellated CSG primitive children), and keeps non-union combinations guarded with `brlcad/csg.boolean-unlowered` (no child occurrences emitted) so subtracted tool volumes are never misrepresented as positive assembly members.

**Need.** Author minimal boolean subtraction and intersection fixtures combining analytic primitives and `ID_BOT` meshes, then define deterministic CADIR feature/boolean lowering rules once a boolean evaluator is available.

### BRL-03. `ID_BREP` OpenNURBS decoding

**Question.** How does `ID_BREP` (`Minor_Type = 37`) wrap an embedded OpenNURBS `3dm` archive stream inside its v5 body payload?

**Known.** `ID_PNTS` (`Minor_Type = 41`) point clouds are now parsed under bounded work and size caps and lowered to neutral CADIR `PointCloud` entities with positions, optional RGB colors, optional normals, and optional per-point `scale` channels. `ID_BREP` objects continue to emit `brlcad/brep.decode-pending`, and `ID_BINUNIF` / malformed `ID_PNTS` records continue to emit `brlcad/binary-object.decode-pending`.

**Need.** Author minimal `ID_BREP` v5 `.g` fixtures and verify shared OpenNURBS B-rep lowering without duplicating Rhino codec logic.

### BRL-04. BRL-CAD v4 body decoding and v5 compressed sections

**Question.** How should BRL-CAD v4 solid/combination granules (`ID_SOLID`, `ID_COMB`, `ID_MEMB`, `ID_ARS_*`, `ID_P_*`) and v5 gzip/bzip2-compressed `Attributes`/`Body` sections (`AFlags`/`BFlags` `ZZZ` codes `1` and `2`) be decoded?

**Known.** v4 `ID_IDENT` headers and 128-byte granule inventories are parsed with explicit `brlcad/v4.body-decode-pending` losses, and v5 compressed attribute/body sections emit `brlcad/compression.unsupported`.

**Need.** Author v4 solid/combination fixtures and v5 gzip-compressed object fixtures to validate big-endian single-precision v4 decoding and bounded decompression under `DecodeContext::begin_expand`.
