<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD DWG open items

### DW-5276. Bit-level `AcDb:Header` variable layout across R13 through R2018+

**Question.** Which version-gated header variables shift bit offsets in `AcDb:Header` across `AC1012` through `AC1032`, and how do `INSUNITS`, `MEASUREMENT`, `LUNITS`, `CECOLOR`, and drawing extents map to neutral document metadata?

**Known.** `AcDb:Header` begins with the 16-byte sentinel `CF 7B 1F 23 FD DE 38 A9 5F 7C 68 B8 4E 6D 33 5F` and a 4-byte section length, followed by an additional 4-byte field when `(AC1024+ && maint_version > 3) || AC1032`. In `AC1021` through `AC1032`, strings and handles occupy trailing streams positioned from `header_bits` (`160` or `192`) plus `bitsize`. From `AC1018` onward, `CECOLOR` stores its color method in bits `24..32` of `rgb` (`0xC0` ByLayer, `0xC1` ByBlock, `0xC2` RGB, `0xC3` ACI). `MEASUREMENT` lives in `AcDb:Template` after a length-prefixed description (`u16` ASCII bytes through `AC1018`, UTF-16LE code units from `AC1021`).

**Need.** Confirm corner-case header flags and unconsumed header handle bits on minimal `AC1012` through `AC1032` drawings differing only in `INSUNITS` and `MEASUREMENT`, and verify color-name handling inside `AcDb:Header` when `CECOLOR` carries book names.

### DW-5276A. Object map (`AcDb:Handles`) and `AcDb:AcDbObjects` entity decoding

**Question.** How are modular-char delta entries in `AcDb:Handles` resolved to byte offsets in `AcDb:AcDbObjects`, and which rare flags or trailing bits vary across `AC1012` through `AC1032`?

**Known.** `AcDb:Handles` stores CRC-16-protected (`0xC0C1` seed) pages of `(handle_delta: UMC, offset_delta: MC)` pairs, with second-header fallback locator `2` on `AC1012` through `AC1015`. Each record in `AcDb:AcDbObjects` carries a modular-short size, optional `UMC` handle-stream bit length (`AC1024+`), a version-dependent object type (`BS` through `AC1021`, `BOT` from `AC1024`), a handle, `EED`, common entity/object header, and data/string/handle sub-streams. `BLL` encodes a fixed 3-bit length followed by little-endian bytes. Duplicate handle-map offsets are deduplicated during loading so repeated entries cannot amplify memory. R13–R2000 `entmode == 3` entities without an explicit owner handle resolve via `BLOCK_HEADER` entity chains (`block_entity`, `endblk_entity`, `first_entity..=last_entity`) plus `POLYLINE_*`/`INSERT`/`MINSERT` child handle chains.

**Need.** Verify raw lineweight code `28` (observed alongside DXF `-1`), the single trailing `0` bit on non-`HATCH`/`MPOLYGON` `AC1021` through `AC1032` entity records, and `AC1018` non-ASCII `AcDb:SummaryInfo` codepage decoding against minimal drawings saved across `AC1012` through `AC1032`.

### DW-5276B. Embedded ACIS/ASM B-rep storage in `AcDb:AcDsPrototype_1b` and `3DSOLID`

**Question.** How does `AcDb:AcDsPrototype_1b` (introduced in `AC1027`) frame SAB/SAT/ASM solid payloads and bind them to `3DSOLID`, `REGION`, and `BODY` entities in `AcDb:AcDbObjects`, compared to inline ACIS payloads in `AC1015` through `AC1024`?

**Known.** In `AC1015` through `AC1024`, `3DSOLID` entities carry inline ACIS Version 1 (bit-inverted text) or Version 2 (binary SAB) payloads. In `AC1027` and `AC1032`, solid streams move to the `AcDb:AcDsPrototype_1b` data storage section referenced by handle/schema records.

**Need.** Save a single unit box solid in `AC1015`, `AC1018`, `AC1024`, `AC1027`, and `AC1032`, then compare the `3DSOLID` entity stream and `AcDb:AcDsPrototype_1b` segment headers to confirm payload extraction into `cadmpeg-asm`.

### DW-5276C. Unverified pre-R13 version signatures and rare legacy entity forms

**Question.** Do `MC0.0`, `AC1.2`, `AC1.50`, `AC2.21`, `AC2.22`, `AC1001`, `AC1002`, `AC1005`, `AC1007`, and `AC1008` share the exact header variable counts, table record sizes, and entity flag rules of `AC1.40` through `AC1009`, and do pre-R13 polygon meshes (`POLYLINE` flag `0x10`) and polyface meshes (`0x40`) store additional optional fields?

**Known.** Fixed-stride pre-R13 framing, table locators (`BLOCK`, `LAYER`, `STYLE`, `LTYPE`, `VIEW`, `UCS`, `VPORT`, `APPID`, `DIMSTYLE`, and `VX`), R11/R12 sentinels, CRC-16 checks, `EXTRAS` `JUMP` links, `EED` payloads, and all 24 entity type codes are established for `AC1.40`, `AC2.10`, `AC1003`, `AC1004`, `AC1006`, and `AC1009`. Legacy entities translate into the same typed model records used for R13 onward.

**Need.** Save or locate verified drawings for the remaining pre-R13 signatures and drawings containing polygon mesh and polyface mesh polylines in R10 and R12, then check exact header-variable boundaries, table record widths, and trailing byte counts against DXF exports.

### DW-5276D. Remaining unmutable procedural unit scaling in non-millimetre binary SAB streams

**Question.** Which remaining procedural surface and curve payloads (such as native rolling-ball blend fields, law formulas, offset curves without mutators, and unknown procedural definitions) still carry unscaled length fields when a binary SAB stream declares `header.scale != 10.0`?

**Known.** Points, vertex/edge/face tolerances, body transforms, analytic and cached NURBS surfaces/curves, line edge and line coedge `use_curve` parameter intervals, plane (`[s, s]`), cylinder/cone (`[1, s]`), sphere/torus/NURBS/polygonal (`[1, 1]`) pcurves, pcurve `uv_offset`/`fit_tolerance` metadata (`scale_chart`), inline support pcurves on intersection and surface curves, cache fit tolerances, and extrusion/linear-sweep/revolution/sum/offset/helix constructions rescale by `mm_per_unit / 10.0`. Unmutable native rolling-ball blend fields, offset/deformable/law curves without public mutators, and unknown procedural curves emit `dwg/acis.scale-unapplied`.

**Need.** Expose checked mutators for remaining length-bearing procedural payloads where needed, or confirm their scaling invariants on non-millimetre drawings containing blends, laws, and offset curves.

### DW-5276E. Trailing metadata of non-plane ACIS-backed surfaces

**Question.** Which version-gated fields follow `u_isolines` and `v_isolines` in `EXTRUDEDSURFACE`, `REVOLVEDSURFACE`, `LOFTEDSURFACE`, `SWEPTSURFACE`, and `NURBSURFACE` records across `AC1018` through `AC1032`?

**Known.** The primary ACIS/ASM B-rep stream, wireframe data, optional secondary inline SAB on extruded/lofted surfaces, `u_isolines`, and `v_isolines` are read; `PLANESURFACE` and `SURFACE` consume cleanly to the end of the record. Non-plane surfaces preserve the exact B-rep and report `dwg:assoc-surface.not-transferred` for unmapped trailing options.

**Need.** Compare minimal extruded, revolved, lofted, swept, and NURBS surfaces against DXF exports across `AC1018`, `AC1021`, `AC1024`, `AC1027`, and `AC1032`.

### DW-5276F. Solid history (`ACSH_*`) and associative surface design-history mapping

**Question.** Can `ACAD_EVALUATION_GRAPH`, `ACSH_*` history nodes, and `ACDBASSOC*SURFACEACTIONBODY` records map unambiguously to CADIR parametric design history across multi-author drawings?

**Known.** `ACSH_HISTORY_CLASS`, primitive/boolean/fillet/chamfer/brep nodes, evaluation graphs, and associative surface action bodies are parsed (with `AcDbEvalExpr` `nodeid` after `value_code`) and reported with `dwg:solid-history.not-transferred` or `dwg:assoc-surface.not-transferred`.

**Need.** Confirm profile, path, and evaluation-graph semantics across independent drawings before emitting CADIR feature trees.

### DW-5276G. `MPOLYGON` pattern, gradient, and hole-loop verification

**Question.** Do `MPOLYGON` class records vary in gradient framing, pattern color placement, or degenerate-loop counts across `AC1015` through `AC1032` when patterned, gradient-filled, or carrying holes?

**Known.** Solid rectangular `MPOLYGON` records in `AC1024` and `AC1032` decode cleanly to exact boundary loops with zero remaining bits. The parser also handles hatch-style gradients, pattern definitions, `class_version`, `pattern_color`, `offset_vector`, and `degenerate_loops`.

**Need.** Save minimal `MPOLYGON` drawings with pattern fill, gradient fill, bulge arcs, and hole loops across `AC1018`, `AC1024`, and `AC1032`, then compare the decoded data and handle sub-streams against DXF exports.

### DW-5276H. Half-open domain representation for `RAY` and polyline stroke widths

**Question.** How should neutral CADIR represent a half-open `RAY` (origin plus positive direction) without losing the start bound, and variable per-vertex stroke widths on `LWPOLYLINE` and `POLYLINE_2D`?

**Known.** `EdgeEnds` requires two bounding vertices, so `RAY` currently transfers as an unbounded `LineCurve` preserving origin and direction with an explicit diagnostic loss. `LWPOLYLINE` and `POLYLINE_2D` preserve exact centerline arcs and lines (and extrude nonzero thickness to sheet bodies) while emitting an explicit loss for nonzero stroke width.

**Need.** Decide whether to extend neutral curve/edge representation for half-open rays and ribbon-width curves, or retain the diagnostic losses permanently.

### DW-5276I. `MLINE` fill and `SPLINE` fit-tolerance smoothing

**Question.** How does AutoCAD represent `MLINE` area fill regions and relax interior control points on fit-point `SPLINE` entities when `fit_tol > 0`?

**Known.** Continuous and broken `MLINE` segments follow `a = vertex_i + miter_i * seg_params[0]` with alternating `(start, end)` drawn spans along `direction_i` in `seg_params[1..]`. Exact fit-point cubic B-spline interpolation (`fit_tol == 0`) matches control points and knots for both natural and clamped end conditions; nonzero `fit_tol` triggers a diagnostic loss because relaxation is not replicated.

**Need.** Save `MLINE` styles with nonzero area-fill parameters and fit-point `SPLINE` curves with nonzero `fit_tol` across `AC1018` through `AC1032` and verify fill placement and control-point smoothing.

### DW-5276J. Full dynamic-block parameter, action, and grip evaluation

**Question.** How do `BLOCK*PARAMETER`, `BLOCK*ACTION`, `BLOCK*GRIP`, and `ACAD_ENHANCEDBLOCKDATA` records encode active parameter values for placed dynamic-block occurrences across `AC1021` through `AC1032`?

**Known.** Placed anonymous representations carry `ACDB_BLOCKREPRESENTATION_DATA` pointing to the authoring dynamic `BLOCK_HEADER`, and authoring blocks carry `ACAD_EVALUATION_GRAPH` and `ACDB_DYNAMICBLOCKPROXYNODE` records plus `AcDbBlockRepETag` extended data.

**Need.** Save one dynamic block containing linear, rotation, flip, and visibility parameters with two placed states differing in each parameter, then compare the `ACAD_ENHANCEDBLOCKDATA`, `ACAD_EVALUATION_GRAPH`, and parameter records.

### DW-5276K. Embedded multi-line `MTEXT` layout inside `ATTDEF` and `ATTRIB` (`AC1032`)

**Question.** What exact fields follow `mtext_type > 1` inside `AC1032` multi-line `ATTDEF` and `ATTRIB` records before `tag` and `flags`?

**Known.** Single-line `ATTDEF` and `ATTRIB` records (`mtext_type == 1`) store `tag`, `field_length`, `flags`, `lock_position`, and `prompt` immediately after the `mtext_type` byte. Records with `mtext_type > 1` embed a common entity header (`entmode`, `num_reactors`, `is_xdic_missing`, `has_ds_data`, raw `BS` color, `ltype_scale`, `ltype_flags`, `material_flags`, `plotstyle_flags`, `shadow_flags`, visual-style flags, `invisible`, `linewt`, and corresponding handle entries), an `MTEXT` body decoded by the shared `MTEXT` parser, and one `BS` separator before `tag` and the trailing attribute fields.

**Need.** Confirm whether the embedded `color.raw` `BS` or trailing `BS` separator carries extra RGB, name, or annotative flags on multi-line `ATTDEF`/`ATTRIB` pairs saved across `AC1032` variants.

### DW-5276L. Per-viewport layer property override `XRECORD` schemas

**Question.** Which group codes and value layouts encode per-viewport layer color, linetype, lineweight, and transparency overrides inside layer extension dictionaries (`ADSK_XREC_LAYER_*_OVR`)?

**Known.** Per-viewport frozen layers are stored directly as handles in `VIEWPORT` records, while property overrides live inside `XRECORD` entries of layer extension dictionaries.

**Need.** Save one layout with a single viewport overriding layer color, linetype, lineweight, and transparency, then decode the layer extension dictionary `XRECORD` payloads alongside the DXF export.

### DW-5276M. `AcDbCenterMarkActionBody` and `AcDbCenterLineActionBody` parameter streams

**Question.** What exact associative-action field layout governs `AcDbCenterMarkActionBody` and `AcDbCenterLineActionBody` records across `AC1027` and `AC1032`?

**Known.** Associative center marks and center lines reference `AcDbSmartCenterActionBody` payloads nested inside variable-length `AcDbAssocParamBasedActionBody` records.

**Need.** Produce minimal drawings containing one associative center mark and one associative center line, verify exact stream bounds, and map them to neutral center-mark annotations.

### DW-5276N. `ARCALIGNEDTEXT` version verification

**Question.** Does `ARCALIGNEDTEXT` match the documented field ordering across `AC1015` through `AC1032`, including string-stream routing on `AC1021` onward?

**Known.** The parser is registered and tested with synthetic records, but no verification drawings have been checked yet for all releases.

**Need.** Save minimal drawings containing an arc-aligned text entity across `AC1015`, `AC1024`, and `AC1032` and verify bit-stream consumption and DXF values by handle.

### DW-5276O. `RevcloudProps` extended entity data schema across releases

**Question.** Which group codes inside `RevcloudProps` extended entity data encode arc length, style, and callout properties across releases?

**Known.** Revision clouds are stored as `LWPOLYLINE` entities carrying `RevcloudProps` extended data. Raw typed items are retained on the emitted note.

**Need.** Compare rectangular, polygonal, and freehand revision clouds created with different arc lengths and styles to confirm exact field positions.

### DW-5276P. `ACAD_TABLE` pre-`AC1024` block-cell attribute definitions

**Question.** Does `AC1018` use the same block-cell (`cell.type == 2`) attribute-definition layout as `AC1021`?

**Known.** In `AC1021`, block cells read `has_attr_defs: B`, optional `num_attr_defs: BL` followed by `(attdef: H, index: BS, text: T)` entries, and then a separate `additional_data_flag: B` before the optional cell override block.

**Need.** Verify a pre-`AC1021` (`AC1018`) table containing a block cell with attribute definitions, and one with `has_attr_defs == 0`, for exact bit consumption.

### DW-5276Q. Inverted clip vertex array gating on underlay entities

**Question.** Which release versions and `flag` bits guarantee the presence of the optional `num_clip_inverts` / `clip_inverts` array on `PDFUNDERLAY`, `DWFUNDERLAY`, and `DGNUNDERLAY`?

**Known.** `AC1018` files can set bit `16` on `flag` without encoding a trailing inverted clip array, ending the data stream immediately after `clip_verts`. `AC1024` records without bit `16` leave a single trailing bit before the handle stream.

**Need.** Save minimal clipped and invert-clipped PDF, DWF, and DGN underlays across `AC1018`, `AC1021`, `AC1024`, `AC1027`, and `AC1032`, and compare their data bit streams directly.

### DW-5276R. Proxy-graphics opcode `51` and `SHELL` trailing attribute arrays

**Question.** What exact semantics govern proxy-graphics opcode `51` (4-byte zero payload) and the trailing edge/face/vertex attribute arrays on `SHELL` (`9`) chunks across vertical applications?

**Known.** `SHELL` chunks encode positive outer vertex index loops optionally followed by negative hole loops (triangulated via planar hole-bridging ear clipping), and `edge_flags` gates per-edge marker and visibility arrays. Trailing attribute arrays and opcode `51` are currently skipped and reported.

**Need.** Produce minimal custom-object proxy graphics containing `SHELL` per-edge/per-face visibility attributes and opcode `51` markers to confirm their layout and visual effect.

### DW-5276S. Unparsed custom vertical database configuration and entity classes

**Question.** What is the exact bit-level field layout of recurring vertical-product classes (such as third-party architectural configuration and building-element records) across major releases?

**Known.** Unknown class objects (`>= 500`) and proxy objects are preserved in `dwg:proxies` with class/application names from `AcDb:Classes`, decoded `from_dxf` groups when flagged, and vector proxy graphics from entity preview streams. Direct binary field decoding is deferred until layouts are verified across multiple releases.

**Need.** Inspect minimal single-object drawings spanning multiple versions of each target vertical application to confirm field boundaries before registering typed parsers.

### DW-5276T. Empty box between two datums of a `TOLERANCE` frame

**Question.** Does a stored frame with an empty `%%v` box between two datums give the second datum the third precedence, or the second?

**Known.** A row holds the symbol box, then the tolerance boxes, then the datum boxes. The reader takes each box after the symbol that holds a value or no letters, before the first datum, as a tolerance box, at most two. From there each box is a datum box, and an empty box keeps its place. DXF frames are read with the same rule (DX-5389 in dxf-open-items.md).

**Need.** A stored frame string that shows what an empty box between two datums means, with the frame it draws.

