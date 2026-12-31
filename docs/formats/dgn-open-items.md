<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Bentley MicroStation DGN open items

### DG-5366. Remaining V7 graphic element geometry records and linkages

**Question.** What exact payload layouts encode the remaining undecoded V7 graphic element types (dimensions, tag sets, extended elements, unsupported Type `18`/`19` subtypes, and Type `25` surface trim loops) and attribute linkages?

**Known.** Standard V7 graphic elements use the 36-byte ISFF display header (`w0`, `wtf`, range box, graphic group, attribute index, properties, symbology). Types `2` (cell header), `3` (line), `4` (line string), `5` (color table), `6` (shape), `7` (text node), `11` (parametric curve), `12` (complex chain), `14` (complex shape), `15` (ellipse), `16` (arc), `17` (text), `18`/`19` (3D surface/solid projection, revolution, and ruled/cross-section lofts), `22` (point string), `23` (truncated cone), `24`/`21`/`26`/`28` (B-spline surface header, poles, knots, weights), and `27`/`21`/`26`/`28` (B-spline curve header, poles, knots, weights) are documented in [dgn.md](dgn.md) and lowered into CADIR. Unsupported types (`33–37`, `87`, `88`, `94–97`, `106`, `107`), unsupported Type `18`/`19` subtypes, and unapplied Type `25` B-spline surface trim boundaries emit `dgn/elements.decode-pending`.

**Need.** Author controlled V7 2D and 3D design files containing each remaining element type (dimensions, tag sets, extended elements, Type `25` surface trim boundaries, remaining Type `18`/`19` subtypes, and attribute linkages) and compare payloads against TCB working units and global origin.

### DG-5366A. V8 `Dgn~H` and `Dgn~Mf` decompressed header schemas

**Question.** What exact fields live inside the 20-byte prefix and inflated payload of `Dgn~H` and the inflated payload of `Dgn~Mf` across MicroStation V8 release generations?

**Known.** `Dgn~H` begins with a 20-byte prefix followed by a zlib stream (for example, `01 00 04 00` followed by 16 zero bytes before `78 9C`). The inflated `Dgn~H` buffer carries `u32` fields in its `0x110..0x140` region, and `Dgn~Mf` inflates directly from offset `0` to a buffer opening with a `u32` word such as `0x00000110`.

**Need.** Save minimal V8 files across distinct V8 / V8i / CONNECT generations while changing one file-level setting at a time (seed, units, active model, security flag) and diff the inflated `Dgn~H` and `Dgn~Mf` streams.

### DG-5366B. V8 `Dgn~Mh` record prefix and numeric working-unit fields

**Question.** What exact rule computes the leading `u16` word (`0x1007`, `0x100B`, `0x100F`, `0x1017`) of tagged text records in `Dgn~Mh`, and what are the exact offsets and meanings of the fixed IEEE-754 double values (`1.0`, `1000.0`, `10000.0`, `10000000.0`) preceding them?

**Known.** Inflated `Dgn~Mh` buffers contain a 4-KiB zero-padded prefix followed by a header block starting at `0x1000`, IEEE-754 `f64` values between `0x1058` and `0x1188`, and tagged UTF-16LE records carrying marker `0x56D2`, field ID (`1`, `2`, `19`, `20`), byte length, and a `FF FD` prefix before UTF-16LE text.

**Need.** Save minimal V8 models with controlled changes to model name length, description length, master/sub unit labels, UORs per storage unit, and 2D/3D mode; diff the inflated `Dgn~Mh` bytes.

### DG-5366C. V8 chunked element (`Dgn^G/*`, `Dgn^C/*`) and non-model (`Dgn^Nm/*`) payloads

**Question.** What exact framing encodes the 16-byte prefix preceding each zlib chunk in `Dgn-Md/#<hex>/Dgn^G/*` and `Dgn^Nm/*`, and how are individual V8 graphic elements, level tables, shared cells, and embedded B-rep payloads laid out inside the inflated chunks?

**Known.** Chunked streams begin with four little-endian `u32` words before a `78 9C` zlib member (for example, element count, format tag `2`, chunk index `1`, element count). `Dgn^G` holds graphic elements, `Dgn^C` holds control elements, and `Dgn^Nm` holds non-model tables.

**Need.** Save minimal V8 models with one known graphic element per type (line, arc, ellipse, shape, text, cell, solid) and diff the inflated `Dgn^G`, `Dgn^C`, and `Dgn^Nm` chunk streams.
