<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks open items

### VW-03. Parasolid body carrier framing and placement transforms

**Question.** How are visibility and appearance attributes bound to embedded Parasolid neutral-binary transmit streams and native 3D records?

**Known.** Section 19 of a type `114` solid cache record frames each plain `PS\x00\x00` neutral-binary transmit stream without a section header prefix. One transmit unit equals `10 m` (`10_000 mm`). CSG solids (type `84`), NURBS surfaces (type `113`), walls (type `68`), slabs (type `71`), layers (type `31`), and poly-meshes (type `85`) store geometry in parent coordinates; extrudes (type `24`), sweeps (type `34`), plug-in objects (type `86`), and primitives (type `95`) store section `19` caches in local coordinates under their own 12-double row-vector matrices. Helper groups (`gchw`, `ggcw`, `cotq`, `porc`, `onna`, `mnna`, `hcac`), viewports (type `122`), CSG operand children, and duplicate child faces under plug-in objects with direct section `19` caches are excluded.

**Need.** Bind object and class names, colors, visibility, textures, and symbol instance placements onto the emitted IR items using each owning record's UUID identity.

### VS-1. Multiple extrude (type 38) cached-body coordinate frame (VW-solids-1)

**Question.** Are cached section `19` bodies under multiple extrudes (type `38`) stored in local or parent coordinates when the record carries a non-identity matrix?

**Known.** The matrix offset at `ab + 0x40` matches extrudes (type `24`) and sweeps (type `34`), and the decoder composes it while reporting `vwx:solid.body-partial` when the matrix is non-identity.

**Need.** Save minimal documents with translated and rotated multiple extrudes carrying cached section `19` bodies and compare decoded bounds against the stored 3D box and plan box.

### VS-2. Procedural extrudes, sweeps, and multiple extrudes without section 19 caches (VW-solids-2)

**Question.** How should extrudes (type `24`), sweeps (type `34`), and multiple extrudes (type `38`) without a cached section `19` Parasolid body be reconstructed from their profile and operation records?

**Known.** The solid decoder reports `vwx:solid.cache-missing` with the per-type record count when no section `19` cache is present.

**Need.** Decode each operation's profile geometry, height, sweep angle, pitch, and vector fields and build the corresponding swept or extruded B-rep solids.

### VS-3. Type 25 3D polygon open versus closed flag (VW-solids-3)

**Question.** Which field inside a type `25` 3D polygon record distinguishes an open polyline from a closed polygon whose final vertex is not repeated?

**Known.** Exact length and 3D bounding box checks hold for both format versions `195` through `199` and `203` through `232`. The decoder treats a polyline as closed only when its first and last stored vertices coincide.

**Need.** Save two identical 3D polygons differing only in the closed checkbox and diff the record header and payload bytes.

### VS-4. Additional type 95 primitive kinds and non-round variants (VW-solids-4)

**Question.** What exact parameter layouts describe non-round ellipsoids, elliptical or oblique cones, and other type `95` primitive kinds beyond round spheres (kind `0`), hemispheres (kind `4`), and right circular cones (kind `3`)?

**Known.** Non-round and unrecognized kind values fall back to the child type `85` poly-mesh.

**Need.** Save minimal documents containing ellipsoids, elliptical cones, and oblique cones and compare the parameters at `ab + 0x98` against the type `85` mesh vertices.

### VW-04. Legacy 84-byte (`0x54`) outer header and non-little-endian body framing

**Question.** How are compression, declared length, document header internal offsets, and body record framing encoded in documents declaring an `0x54`-byte outer header at offset `0x08` or non-`0x0100` body flags at offset `0x38`?

**Known.** Modern documents declare `0x94` at offset `0x08`, body endianness/flags `0x0100` at `0x38`, `VectorWorks\0` at `0x3a`, declared file length at `0x54`, optional `BUILD: <number>` at `0x62`, and body compression flag at `0x90`. Older documents declaring `0x54` at offset `0x08` share offsets `0x00..0x46` and end before `0x54`, `0x62`, and `0x90`. The decoder detects both outer headers and reports `vwx:layout.unsupported` for `0x54` headers, non-`0x0100` body flags, and unverified format versions or document header lengths.

**Need.** Compare a minimal document declaring `hdr_len = 0x54` and an uncompressed document declaring non-`0x0100` body flags against a modern uncompressed little-endian document (`hdr_len = 0x94`, `body_flags = 0x0100`, compression flag `0`) to determine document-header offsets, compression rules, and body byte order.
