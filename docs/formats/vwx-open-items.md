<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks open items

### VW-03. Elevated symbol-instance height and per-body visibility flags

**Question.** Do symbol instances (type `15`) placed on an elevated design layer store absolute Z or layer-relative Z when the symbol definition itself was created at `z = 0`, and how should object/class visibility flags propagate onto individual emitted bodies?

**Known.** Names, palette colors, textures, classes, layers, and symbol/plug-in-object occurrence placements are now bound onto emitted bodies, tessellations, and wire shapes via `SolidOwnerHint`. Extrudes (type `24`), primitives (type `95`), CSG solids (type `84`), and 3D plug-in objects (type `86`) store absolute world Z; child extrudes inside 3D plug-in objects stay in local frame at `z = 0`. Symbol instances on elevated design layers are left unshifted and emit `vwx:layout.unsupported`.

**Need.** Save a minimal document with a visible symbol instance whose definition lives at `z = 0` placed on an elevated design layer and compare against an export; finalize per-body visibility propagation alongside class visibility overrides.

### VW-14. Multiple extrude (type 38) cached-body coordinate frame

**Question.** Are cached section `19` bodies under multiple extrudes (type `38`) stored in local or parent coordinates when the record carries a non-identity matrix?

**Known.** The matrix offset at `ab + 0x40` matches extrudes (type `24`) and sweeps (type `34`), and the decoder composes it while reporting `vwx:solid.body-partial` when the matrix is non-identity.

**Need.** Save minimal documents with translated and rotated multiple extrudes carrying cached section `19` bodies and compare decoded bounds against the stored 3D box and plan box.

### VW-15. Remaining procedural solids without section 19 caches

**Question.** How should pitched sweeps (type `34`), non-polygonal or non-planar multiple extrudes (type `38`), self-crossing sweeps, and CSG solids (type `84`) without a cached section `19` Parasolid body be reconstructed?

**Known.** Extrudes (type `24`), zero-pitch sweeps (type `34`) whose profiles stay on one side of the revolution axis, and proven planar polygonal multiple extrudes (type `38` with `GRID42` `rings == 2` frustums and apex-collapsed pyramids) reconstruct exact B-rep solids and sheets from their profiles and parameters. Unhandled records report `vwx:solid.cache-missing`: helical pitched sweeps, sweeps whose profiles cross or lie wholly on the revolution axis, zero-area degenerate extrudes, non-polygonal or non-planar multiple extrudes, and CSG solids without section `19` caches. Filled arc profiles (type `6` with fill enabled) inside sweeps are also still read as open arcs rather than pie wedges.

**Need.** Establish exact reconstruction rules for non-polygonal and non-planar multiple extrudes, helical pitched sweeps, filled-arc sweep profiles, and CSG evaluation when no section `19` cache exists.

### VW-16. Type 25 3D polygon open versus closed flag

**Question.** Which field inside a type `25` 3D polygon record distinguishes an open polyline from a closed polygon whose final vertex is not repeated?

**Known.** Exact length and 3D bounding box checks hold for both format versions `195` through `199` and `203` through `232`. The decoder treats a polyline as closed only when its first and last stored vertices coincide.

**Need.** Save two identical 3D polygons differing only in the closed checkbox and diff the record header and payload bytes.

### VW-17. Additional type 95 primitive kinds and non-round variants

**Question.** What exact parameter layouts describe non-round ellipsoids, elliptical or oblique cones, and other type `95` primitive kinds beyond round spheres (kind `0`), hemispheres (kind `4`), and right circular cones (kind `3`)?

**Known.** Non-round and unrecognized kind values fall back to the child type `85` poly-mesh.

**Need.** Save minimal documents containing ellipsoids, elliptical cones, and oblique cones and compare the parameters at `ab + 0x98` against the type `85` mesh vertices.

### VW-04. Legacy 84-byte (`0x54`) outer header and non-little-endian body framing

**Question.** How are compression, declared length, document header internal offsets, and body record framing encoded in documents declaring an `0x54`-byte outer header at offset `0x08` or non-`0x0100` body flags at offset `0x38`?

**Known.** Modern documents declare `0x94` at offset `0x08`, body endianness/flags `0x0100` at `0x38`, `VectorWorks\0` at `0x3a`, declared file length at `0x54`, optional `BUILD: <number>` at `0x62`, and body compression flag at `0x90`. Older documents declaring `0x54` at offset `0x08` share offsets `0x00..0x46` and end before `0x54`, `0x62`, and `0x90`. The decoder detects both outer headers and reports `vwx:layout.unsupported` for `0x54` headers, non-`0x0100` body flags, and unverified format versions or document header lengths.

**Need.** Compare a minimal document declaring `hdr_len = 0x54` and an uncompressed document declaring non-`0x0100` body flags against a modern uncompressed little-endian document (`hdr_len = 0x94`, `body_flags = 0x0100`, compression flag `0`) to determine document-header offsets, compression rules, and body byte order.

### VW-05. Material resource records (type `19`)

**Question.** What layout encodes material definition resources (record type `19`), including colour, surface texture, and physical properties?

**Known.** Type `19` records appear as resource definitions under the format/resource container list. The structure decoder counts unread type `19` records and emits `vwx:layout.unsupported`.

**Need.** Save minimal documents containing one simple colour material and one textured composite material, then compare the type `19` payload and child records against a document with no material resources.

### VW-06. Trailing bytes in non-tiling type `48` records and wall-side texture part IDs

**Question.** What fields occupy the trailing bytes after tiled record fields in certain plug-in object and project-data type `48` records, what meanings correspond to non-overall `TDMD:rwtt` part IDs (`7`, `8`, `9`–`26`), and where are texture UV mapping overrides applied relative to `TDMD:rwtt` field `6`?

**Known.** Format `47` field definitions tile type `48` payloads cleanly in most records, and overall `TDMD:rwtt` assignments (part ID `3`) resolve to valid type `97` texture definitions. Remaining trailing bytes trigger `vwx:record.fields-incomplete`.

**Need.** Save minimal documents that vary one wall side texture, one UV offset/scale/rotation setting, and one plug-in object parameter at a time, then diff the trailing record bytes and `TDMD:rwtt` field `6` doubles.

### VW-07. CSG solid opcodes `0x09`, `0x10`, and `0x11` and short zero tails

**Question.** What exact modelling operations do CSG solid (type `84`) opcodes `0x09`, `0x10`, and `0x11` encode, and when do `0x10` and `0x13` emit a 12-byte zero tail instead of a slot table?

**Known.** Type `84` records store an opcode byte at `ab_rel + 0xf1`. Opcode `0x09` stores length `ab_rel + 0xf6` with a NURBS surface child and a CSG solid child. Opcodes `0x10` (length `ab_rel + 0x144` or `ab_rel + 0x148`) and `0x11` (length `ab_rel + 0x140`) both carry a slot table beginning at `ab_rel + 0xf6` whose slot `1` (`f64` LE at `ab_rel + 0x126`) equals a real parameter value found in the embedded Parasolid transmit stream scaled by `1e-4`. Opcodes `0x10` and `0x13` also appear with a 12-byte all-zero tail (`ab_rel + 0x102`).

**Need.** Save minimal single-body documents containing one constant-radius fillet, one chamfer, one variable fillet, one surface section, and one shell, then compare their type `84` opcode bytes and slot tables.

### VW-08. Polyline vertex flag `0x40` and secondary polygon flags

**Question.** What editing or continuity state does polyline (type `21`) vertex flag bit `0x40` encode, what does header byte `ab_rel + 1` indicate when the final vertex lacks bit `0x80`, and what do polygon (type `5`) closed bytes above `1` on two-vertex records mean?

**Known.** Polyline vertices store a `u32` LE flags word at `+0x10` where bit `0x80` controls outgoing side visibility and `(flags >> 8) & 0xff` selects vertex kind `0` through `4`. Bit `0x40` appears alongside bit `0x80` (`0xc0`) on some corner vertices. Header byte `ab_rel + 1` takes value `0` or `1`; when bit `0` is set without final vertex flag `0x80`, the polyline stays open and reports `vwx:shape.unverified`. Two-vertex polygon records occasionally carry closed bytes above `1` with nonzero `ab_rel + 0` bytes and report `vwx:shape.unverified`.

**Need.** Save minimal polyline and two-vertex polygon documents toggling closed state, hidden edges, vertex smoothing, and endpoint markers, then diff `ab_rel..ab_rel + 2` and each vertex `flags` word.

### VW-09. Pre-182 shape and modelling step payload offsets

**Question.** What internal payload offsets shift in 2D shape and modelling step records for format versions earlier than `182` (`146`, `153`, `162`, and `176`)?

**Known.** Format versions `182` and `186` use `ab_rel = 0x38` and match the same drawn-object and modelling-step payload offsets as versions `195` through `203`. In versions `146`, `153`, `162`, and `176`, shape payloads are shorter (8 bytes shorter for types `2`, `3`, `6`, and `17` in `146..=162`, and 8 to 16 bytes shorter for extrude type `24` across `146..=176`).

**Need.** Save minimal documents in format versions `146` through `176` containing one line, one rectangle, one arc, one polyline, and one extrude, then compare payload field offsets against format version `182`.

### VW-10. Viewport crop separation and legacy curve layouts

**Question.** How should viewport crop boundaries (`porc`) be separated from cached hidden-line geometry (`hcac`) and section-cut geometry (`hcsc`) in CADIR, and how are 2D shape records inside viewport groups encoded before format version `195`?

**Known.** Child groups carry their tags in grandchild type `76` raw 4-byte reversed records. For format versions `195` through `232`, supported 2D shape records inside `porc`, `hcac`, and `hcsc` decode into `Drawing::curves` via the shared 2D curve reader, while per-group child and curve counts are stored in viewport `source_settings`. Unsupported or unreadable records report `vwx:viewport.curves-pending`.

**Need.** Decide whether CADIR `View` should carry a dedicated crop outline separate from `View::curves`, and inspect minimal pre-`195` documents containing viewport crops and cached line work.

### VW-11. Dimension tolerances, overrides, and associativity

**Question.** Where do type `63` dimensions store tolerance text, leader overrides, and associative geometry references?

**Known.** Kind codes `0`, `1`, `3`, `4`, and `5`, six `f64` measurement coordinates, and child type `10` text labels decode cleanly.

**Need.** Inspect minimal documents with bilateral/limit tolerances, overridden dimension strings, and associative wall/edge dimensions to map the remaining fields.

### VW-12. Multi-run text styles and bottom-baseline vertical anchor

**Question.** How should multi-run text formatting spans and the bottom-baseline vertical alignment code (`v_align == 4`) be represented without loss?

**Known.** Text style runs and span tables parse cleanly, and CADIR `TextStyle` carries one height and font family per presentation.

**Need.** Decide whether to extend CADIR with styled text runs or retain per-run metadata natively.

### VW-13. Legacy text coordinate discrepancy and complex line types

**Question.** Why do occasional unrotated type `10` records store transform origins (`t6`) outside their own plan bounding box, and how are complex line types (type `96`, `pl[7] == 2`) encoded?

**Known.** Text records whose `t6` falls outside their bbox are rare and retain no child user-data transform; complex line types store repeated geometry outside the dashed segment array.

**Need.** Compare minimal documents with moved/flipped text blocks and custom complex line types to confirm the exact origin transform and geometry block layout.
