<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Alias `.wire` open items

### WI-5364. Leading 12-byte header prefix (`0x00..0x0C`) and byte-order signaling

**Question.** What fields occupy bytes `0x00..0x0C` before the offset-`0x0C` product banner, and how do legacy big-endian and little-endian `.wire` files signal byte order?

**Known.** The product banner begins at offset `0x0C` in all four published PRONOM signatures (`fmt/1916`, `fmt/1170`, `fmt/1171`, `fmt/1175`). Bytes `0x00..0x0C` precede that banner and are retained verbatim as an opaque prefix.

**Need.** Save minimal empty `.wire` files from at least two Alias versions (including legacy and modern releases) and compare bytes `0x00..0x0C` for magic tags, checksums, timestamps, length fields, and endianness indicators.

### WI-5364A. Post-v9.0 header signatures and product banners

**Question.** Which exact product banner strings and version offsets identify Alias StudioTools 10 through 13 and Autodesk Alias 2010 through current releases?

**Known.** Published PRONOM signatures cover `Alias PowerAnimator` v7 (`fmt/1916`), `Alias Studio` v8.5 (`fmt/1170`), `Alias PowerAnimator` v9.0 (`fmt/1171`), and `Alias Studio` v9.0 (`fmt/1175`). Non-matching `Alias PowerAnimator` and `Alias Studio` banners with ASCII version prefixes classify as residual `wire:unknown`.

**Need.** Save minimal `.wire` files from StudioTools 10+ and current Autodesk Alias releases and compare offsets `0x0C..0x40` to settle exact product strings, padding bytes, and version token boundaries.

### WI-5364B. Body chunk framing, compression, and checksums

**Question.** How are body sections framed, aligned, compressed, and integrity-checked after the header?

**Known.** Header bytes through `0x27` (v7) or `0x28` (v8.5/v9.0) precede the trailing payload bytes. No chunk directory, compression header, or checksum algorithm is settled.

**Need.** Save paired `.wire` files differing by one simple curve or layer name, then diff the trailing body bytes to establish chunk tags, length widths, compression flags, and checksum scope.

### WI-5364C. Metadata, preview thumbnails, DAG hierarchy, and NURBS geometry records

**Question.** Where are document units, creation metadata, embedded preview thumbnails, layers, shaders, DAG transforms, and NURBS curve/surface records stored?

**Known.** No verified offset or record grammar exists for document metadata, embedded thumbnails, DAG nodes, or NURBS geometry payloads.

**Need.** Save minimal `.wire` files differing individually in linear units, thumbnail presence, a single degree-3 NURBS curve, a single NURBS surface patch, and a named group transform, then isolate each record structure and field encoding.
