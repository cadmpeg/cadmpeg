<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# BRL-CAD open items

### BRL-01. Analytic CSG primitive lowering

**Question.** How should BRL-CAD v5 analytic CSG primitives (`ID_ARB8`, `ID_ELL`, `ID_SPH`, `ID_TGC`, `ID_TOR`, `ID_REC`, `ID_ARBN`, `ID_PIPE`, `ID_HALF`, `ID_SKETCH`, `ID_EXTRUDE`) be parsed and lowered into CADIR B-rep bodies or feature records?

**Known.** Each primitive stores big-endian `f64` vectors and scalars in its v5 `Body` payload (in millimeters), and is already classified by `V5BrlcadMinor` with explicit `brlcad/csg.primitive-decode-pending` losses.

**Need.** Author minimal single-primitive v5 `.g` fixtures for each primitive class and verify exact B-rep / parametric lowering and bounding-box agreement against BRL-CAD geometry dumps.

### BRL-02. Non-union CSG boolean evaluation on `ID_COMBINATION`

**Question.** How should `ID_COMBINATION` trees containing `COMB_TOKEN_INTERSECT` (`+`), `COMB_TOKEN_SUBTRACT` (`-`), `COMB_TOKEN_XOR` (`^`), and `COMB_TOKEN_NOT` (`!`) lower into CADIR design boolean features or evaluated solids?

**Known.** The decoder validates the RPN expression, parses all leaf names and 4x4 matrices, lowers pure-union combinations into CADIR `ProductDefinition` / `Occurrence` hierarchies, and emits `brlcad/csg.boolean-unlowered` for non-union combinations so subtracted tool volumes are never misrepresented as positive assembly members.

**Need.** Author minimal boolean subtraction and intersection fixtures combining analytic primitives and `ID_BOT` meshes, then define deterministic CADIR feature/boolean lowering rules.

### BRL-03. `ID_BREP` OpenNURBS and `ID_PNTS` point-cloud decoding

**Question.** How does `ID_BREP` (`Minor_Type = 37`) wrap an embedded OpenNURBS `3dm` archive stream inside its v5 body payload, and how does `ID_PNTS` (`Minor_Type = 41`) encode point coordinates, normals, colors, and sizes?

**Known.** `ID_BREP` bodies embed OpenNURBS binary serialization (`ON_Brep`), and `ID_PNTS` stores point-cloud records with optional per-point attributes. Both are inventoried and reported with explicit pending losses (`brlcad/brep.decode-pending`, `brlcad/binary-object.decode-pending`).

**Need.** Author minimal `ID_BREP` and `ID_PNTS` v5 `.g` fixtures and verify shared OpenNURBS B-rep and `PointCloud` lowering without duplicating Rhino codec logic.

### BRL-04. BRL-CAD v4 body decoding and v5 compressed sections

**Question.** How should BRL-CAD v4 solid/combination granules (`ID_SOLID`, `ID_COMB`, `ID_MEMB`, `ID_ARS_*`, `ID_P_*`) and v5 gzip/bzip2-compressed `Attributes`/`Body` sections (`AFlags`/`BFlags` `ZZZ` codes `1` and `2`) be decoded?

**Known.** v4 `ID_IDENT` headers and 128-byte granule inventories are parsed with explicit `brlcad/v4.body-decode-pending` losses, and v5 compressed attribute/body sections emit `brlcad/compression.unsupported`.

**Need.** Author v4 solid/combination fixtures and v5 gzip-compressed object fixtures to validate big-endian single-precision v4 decoding and bounded decompression under `DecodeContext::begin_expand`.
