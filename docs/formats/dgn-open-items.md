<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Bentley MicroStation DGN open items

### DG-5366. V7 graphic element geometry records

**Question.** What exact payload layouts encode every V7 graphic element type (lines, arcs, ellipses, curves, B-splines, shapes, text, complex chains/shapes, cells, meshes, and solids) and their attribute linkages?

**Known.** V7 graphic elements follow the standard 4-byte `(w0, wtf)` header with element-type codes `2, 3, 4, 6, 7, 11, 12, 14–19, 21–28, 33–37, 87, 88, 94–97, 106, 107`. Coordinate values are stored in integer UORs offset by the TCB global origin and scaled by `sub_per_master * uor_per_sub`.

**Need.** Author controlled V7 2D and 3D design files containing one primitive per element type with known coordinates, line styles, levels, and text strings; compare the element payloads against the TCB working units and global origin.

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
