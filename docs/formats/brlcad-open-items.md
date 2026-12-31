<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# BRL-CAD open items

### BRL-01. Analytic CSG primitive lowering

**Question.** How should the remaining BRL-CAD v5 CSG primitives (`ID_HALF`, `ID_SKETCH`, `ID_EXTRUDE`, `ID_VOL`, `ID_EBM`, `ID_DSP`, etc.) be parsed and lowered into CADIR B-rep bodies or feature records?

**Known.** `ID_ARB8` (including collapsed ARB7/ARB6/ARB5/ARB4), `ID_ARBN` (bounded convex half-space intersection), `ID_SPH` / orthogonal `ID_ELL`, `ID_TOR`, and right-circular `ID_TGC` / `ID_REC` (cylinder, frustum, pointed cone) lower into exact closed `BodyKind::Solid` B-reps. General `ID_ELL`, elliptical/oblique `ID_TGC`, `ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`, `ID_ETO`, and solid/hollow swept `ID_PIPE` primitives lower into watertight closed `CornerShadedList` tessellations with outward unit normals. Unsupported, malformed, empty, or unbounded primitives continue to emit `brlcad/csg.primitive-decode-pending`.

**Need.** Author minimal single-primitive v5 `.g` fixtures for the remaining primitive classes (`ID_HALF`, `ID_SKETCH`, `ID_EXTRUDE`, `ID_VOL`, `ID_EBM`, `ID_DSP`) and define CADIR lowering rules.

### BRL-02. Non-union CSG boolean evaluation on `ID_COMBINATION`

**Question.** How should `ID_COMBINATION` trees containing `COMB_TOKEN_INTERSECT` (`+`), `COMB_TOKEN_SUBTRACT` (`-`), `COMB_TOKEN_XOR` (`^`), and `COMB_TOKEN_NOT` (`!`) lower into CADIR design boolean features or evaluated solids?

**Known.** The decoder validates the RPN expression, parses all leaf names and 4x4 matrices, lowers pure-union combinations into CADIR `ProductDefinition` / `Occurrence` hierarchies (including exact B-rep and tessellated CSG primitive children), and keeps non-union combinations guarded with `brlcad/csg.boolean-unlowered` (no child occurrences emitted) so subtracted tool volumes are never misrepresented as positive assembly members.

**Need.** Author minimal boolean subtraction and intersection fixtures combining analytic primitives and `ID_BOT` meshes, then define deterministic CADIR feature/boolean lowering rules once a boolean evaluator is available.

### BRL-03. `ID_BREP` OpenNURBS decoding

**Question.** How does `ID_BREP` (`Minor_Type = 37`) wrap an embedded OpenNURBS `3dm` archive stream inside its v5 body payload?

**Known.** `ID_PNTS` (`Minor_Type = 41`) point clouds are now parsed under bounded work and size caps and lowered to neutral CADIR `PointCloud` entities with positions, optional RGB colors, optional normals, and optional per-point `scale` channels. `ID_BREP` objects continue to emit `brlcad/brep.decode-pending`, and `ID_BINUNIF` / malformed `ID_PNTS` records continue to emit `brlcad/binary-object.decode-pending`.

**Need.** Author minimal `ID_BREP` v5 `.g` fixtures and verify shared OpenNURBS B-rep lowering without duplicating Rhino codec logic.

### BRL-04. BRL-CAD v4 body decoding and v5 compressed sections

**Question.** How should the remaining BRL-CAD v4 granule types (`ID_ARS_*`, `ID_BSOLID`, `ID_BSURF`, `ID_ARBN`, `ID_PIPE`, `ID_HALF`) and v5 bzip2-compressed sections (`ZZZ == 2`) be decoded?

**Known.** v5 gzip-compressed `Attributes` and `Body` sections (`ZZZ == 1`) are validated (RFC 1952 header, CRC32, `ISIZE`) and inflated under `DecodeContext::inflate_probe` and `DecodeContext::begin_expand`; `ZZZ == 2` (bzip2) and unknown codes continue to emit `brlcad/compression.unsupported`. v4 `ID_SOLID` (`TOR`, `GENTGC`/`REC`, `GENELL`/`SPH`, `GENARB8`), `ID_COMB`+`ID_MEMB` (with pure-union lowering, 4x4 transforms, region RGB colors, and non-union `brlcad/csg.boolean-unlowered` guard), and `ID_P_HEAD`+`ID_P_DATA` polysolids are now decoded and lowered into CADIR. Remaining unsupported v4 granules emit `brlcad/v4.body-decode-pending`.

**Need.** Author fixtures for bzip2-compressed v5 sections and the remaining v4 granule types (`ID_ARS_*`, `ID_BSOLID`, `ID_BSURF`, `ID_ARBN`, `ID_PIPE`).
