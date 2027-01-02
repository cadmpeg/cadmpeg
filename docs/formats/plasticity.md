<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Plasticity `.plasticity` document specification

A Plasticity `.plasticity` file is a chunked little-endian binary container that pairs a UTF-8 JSON scene manifest with a contiguous binary buffer store holding Parasolid neutral-binary transmit streams and tessellated display buffers, plus an optional PNG thumbnail chunk.

All multi-byte integers in the container framing are little-endian.

## 1. File header (`0x00..0x12`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 10 | `[u8; 10]` | ASCII signature `plasticity`. |
| `0x0A` | 4 | `u32` LE | Container format version (`1`). |
| `0x0E` | 4 | `u32` LE | Total declared file length in bytes, including the 18-byte header. |

`plasticity/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Chunk sequence (`0x12..EOF`)

Chunks follow consecutively starting at byte offset `0x12` with zero inter-chunk padding. Each chunk starts with an 8-byte header:

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 4 | `u32` LE | Chunk payload length in bytes. |
| `0x04` | 4 | `[u8; 4]` | Four-byte ASCII chunk tag. |
| `0x08` | `length` | `[u8]` | Chunk payload bytes. |

Observed chunk tags:

- `JSON`: UTF-8 JSON scene manifest. Appears as the first chunk.
- `BIN\0`: Binary buffer store indexed by `bufferViews` entries in the JSON manifest.
- `THMB`: Optional embedded PNG thumbnail (`89 50 4E 47 0D 0A 1A 0A`). When a PNG header does not read, the size is not stated and `metadata.preview-unreadable` reports it.

## 3. JSON manifest dialects

| Container version | `asset.version` | Dialect | Observed additions |
| --- | --- | --- | --- |
| `1` | `2` / `2.0` | `plasticity:v1-manifest-2` | Base manifest with `filename`, `grid`, `units`, `snapping`, `viewports`, `nodes`, `items`, `meshes`, `groups`, `empties`, `images`, `objects`, `materials`, `constructionPlanes`, and `bufferViews`; later saves add `measurements` and `items[].stableId`. |
| `1` | `2.1` | `plasticity:v1-manifest-2.1` | Adds `asset.generator`, `THMB` preview chunk, PBR `materials`, and `nodes[].material`. |
| `1` | `2.5` | `plasticity:v1-manifest-2.5` | Adds `document` UUID and `meta` (`revision`, `parentRevisions`, `createdAt`, `updatedAt`). |
| `1` | `2.8` | `plasticity:v1-manifest-2.8` | Adds `units.mass`, `nodes[].id`, `snapping.snap2d`, and `materials[].density`. |
| Other | Other or absent | `plasticity:unknown` | Residual container or manifest version; emits `plasticity/source.dialect-unverified`. |

## 4. Scene graph, items, and materials

- `nodes[]`: Scene graph entries referencing either `item` (index into `items[]`) or `group` (index into `groups[]`), with optional `name`, `id`, `hidden` (`bool`), and `material` (index into `materials[]`).
- `groups[]`: Group records carrying `children[]` (indices into `nodes[]`).
- `items[]`: Geometry records carrying `bufferView` (index into `bufferViews[]`), `lods[]` (referencing `meshes[]`), and optional `stableId`.
- `bufferViews[]`: Byte slices into the `BIN\0` chunk with `buffer` (`0`), `byteOffset`, `byteLength`, optional `type` (`uint16`, `uint32`, `float32`), and optional `normalized`.
- `materials[]`: Physical PBR material entries carrying `id`, `name`, `type`, `pbrMetallicRoughness` (`baseColorFactor`, `metallicFactor`, `roughnessFactor`), `clearcoatFactor`, `clearcoatRoughnessFactor`, `ior`, and optional `density`.
- `units`: Length (`millimeter`, `meter`, `inch`, `foot`, etc.), angle (`degree`, etc.), and optional mass (`gram`, etc.) unit names.

## 5. Embedded Parasolid transmit streams

Each `items[].bufferView` references a standalone Parasolid neutral-binary transmit stream beginning with `PS\0\0\0` and carrying a `SCH_*_13006` schema token. The decoder passes each stream through `cadmpeg-parasolid` (`xt::driver::decode`) and attaches decoded bodies to scene node names, visibility flags, presentation layers, and material bindings.
