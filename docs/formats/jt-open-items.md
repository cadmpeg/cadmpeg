<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Siemens JT Open Items

### JT-5265. JT 8 tri-strip shape-LOD compression format

**Question.** What exact packet framing, predictor table, and strip-index encoding do JT 8 type-7 tri-strip shape-LOD elements use?

**Known.** `jt.md` §3 "An end-of-elements marker has `element_byte_len = 16`" describes JT 8 type-7 element framing without a trailing end-of-elements marker, and `jt.md` §5 "A JT 9 tri-strip shape-LOD element has object-type identifier" specifies the JT 9 Int32CDP2 dual-mesh topological representation. JT 8 type-7 payloads carry object-type identifier `ab10dd10-c82a-d111-9b6b-0080c7bb5997` with pre-versioned vertex and strip headers rather than the JT 9 20-byte versioned LOD header.

**Need.** Save a simple single-body part as JT 8.0 and JT 8.1 with known vertex coordinates and triangles, once with lossless quantization and once with quantized coordinates and normals, and compare the type-7 element bytes.

### JT-5265A. JT 10 compressed mesh header and MTF coding

**Question.** What exact header fields, move-to-front probability tables, and Int32 packet framing do JT 10 tri-strip shape-LOD elements use?

**Known.** `jt.md` §1 "In JT major versions below 10, the header is 105 bytes:" defines the 105-byte and 109-byte headers and 28-byte and 32-byte TOC entries, and `jt.md` §2 "A compressed segment payload begins with" defines LZMA segment envelopes (`compression_flag = 3`, `algorithm = 3`). JT 10 narrows per-class element version fields to `u8`, while JT 10 shape-LOD mesh headers and entropy coding differ from JT 9 Int32CDP2.

**Need.** Save a simple single-body part as JT 10.0 and JT 10.5 with known vertex coordinates and triangles, both with ZLIB and with LZMA segment compression, and compare the LSG and type-7 element bodies.

### JT-5265B. XT B-Rep (type 17) element header and Parasolid stream framing

**Question.** What exact element header fields precede the embedded Parasolid transmit stream inside a type-17 XT B-Rep segment across JT 8, JT 9, and JT 10, and how does a type-17 body bind to its owning LSG part node and tessellation faces?

**Known.** `jt.md` §2 "Defined segment type codes include:" classifies segment type 17 as XT B-Rep with envelope compression. `jt.md` §3 "The property-table key `JT_LLPROP_SHAPEIMPL` binds a shape node" specifies the late-loaded property-table binding pattern for shape LODs, while the property key and element prefix for XT B-Rep segments are not pinned.

**Need.** Save one part with a fillet and a hole once with XT B-Rep enabled and once with tessellation only, in JT 9 and JT 10, and compare the LSG property table and type-17 segment bytes.

### JT-5265C. PMI and metadata segment element layouts

**Question.** What exact element schemas do type-3 PMI Data, type-4 Meta Data, and type-24 extended metadata segments use to store semantic dimensions, geometric tolerances, datums, model views, and part properties?

**Known.** `jt.md` §2 "Defined segment type codes include:" classifies segment types 3, 4, and 24 as compressed metadata and PMI carriers, and `jt.md` §3 "A string property atom has object-type identifier" specifies string property atoms in LSG and type-31 segments.

**Need.** Save one part with a linear dimension, a diameter tolerance, a datum target, and a user-defined part property with units, and compare the type-3, type-4, and type-24 inflated payloads against a STEP AP242 export of the same part.

### JT-5265D. Big-endian element bodies and bit streams

**Question.** In a big-endian JT file (`byte_order = 1`), which fields inside compressed element bodies and Int32CDP2 code-word bit streams reverse byte order, and which stay fixed-endian?

**Known.** `jt.md` §1 "The version field begins with ASCII" specifies byte-order framing for the file header, TOC entries, segment headers, and element headers. `jt.md` §5 "An Int32 Compressed Data Packet Mk. 2 begins with" specifies little-endian code words and big-endian probability-context entry counts for little-endian JT 9 files.

**Need.** Save one simple part in little-endian and big-endian JT 9 with identical geometry, and compare the inflated LSG and type-7 segment payloads byte for byte.

### JT-5265E. JT 9 vertex-array and composite hash algorithm

**Question.** Which hash algorithm and input byte layout produce the trailing `u32 LE` hash fields in JT 9 topologically compressed mesh payloads?

**Known.** `jt.md` §5 defines five trailing `u32 LE` hash fields: `composite_hash` after the outer topology packet vectors, `coordinate_hash` after the coordinate packets, `normal_hash` after the normal packets, `color_hash` after the color packets, and `texture_coordinate_hash` after each texture-coordinate channel's packets. Each field occupies four bytes immediately following its packet group.

**Need.** Save a minimal JT 9 single-body part with lossless coordinates, normals, colors, and texture coordinates, flip one decoded coordinate value and one decoded attribute value in separate saves with identical quantization, and compare each trailing `u32 LE` hash field to identify the algorithm and exact input encoding.
