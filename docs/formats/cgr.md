<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA Graphical Representation (`.cgr`): Format Specification

A standalone CATIA V5 Graphical Representation (`.cgr`) file stores a lightweight tessellated visualization representation inside the `V5_CFV2` compound container defined in [`catia.md`](catia.md). All multi-byte integers are big-endian inside the container framing unless explicitly marked **LE**.

## 1. Container identification and dialect families

A standalone `.cgr` file begins with the 8-byte ASCII signature `V5_CFV2\0` and a valid outer `CATIA_V5 CB0001\0` stream directory whose descriptors catalogue `SceneGraph` without `Data` and without `MainDataStream` ([`catia.md` §3.1](catia.md#31-outer-v5_cfv2)).

| Dialect | Discriminant |
| --- | --- |
| `cgr:v5-cfv2` | Standalone `V5_CFV2` container cataloguing `SceneGraph` (without `Data` or `MainDataStream`) whose `SceneGraph` payload uses an opaque or other layout. |
| `cgr:v5-cfv2-nested` | Standalone `V5_CFV2` container whose `SceneGraph` logical stream begins with a nested `V5_CFV2\0` container header and valid directory. |
| `cgr:v5-cfv2-bagrep` | Standalone `V5_CFV2` container whose `SceneGraph` logical stream begins with the `A3 FF` `BagRep`/`3DRep` scene-tree prefix. |
| `cgr:unknown` | `V5_CFV2\0` input whose outer directory is truncated, unreadable, or lacks a `SceneGraph` descriptor when opened with forced codec selection. |

### 1.1 Outer `V5_CFV2` header (`0x00..0x40`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 8 | `[u8; 8]` | ASCII magic `V5_CFV2\0` (`56 35 5F 43 46 56 32 00`). |
| `0x08` | 4 | `u32` BE | `directory_offset`: file offset of the outer stream directory. |
| `0x0C` | 4 | `u32` BE | `directory_length`: byte length of the outer stream directory. |
| `0x10` | 8 | `[u8; 8]` | Fill block (`0xFF * 8` in canonical headers). |
| `0x18` | 32 | `[u8; 32]` | Zero fill block (`0x00 * 32` in canonical headers). |
| `0x38` | 8 | `[u8; 8]` | Header flag bytes (not constant). |

The directory range `[directory_offset, directory_offset + directory_length)` lies within the file size. A directory that does not end at the file size begins with `CATIA_V5 CB0001\0`. A canonical directory begins with `CATIA_V5 CB0001\0` and ends with `CB__END`.

### 1.2 Stream directory and extents

The outer stream directory uses the descriptor and extent grammar of [`catia.md` §3.4](catia.md#34-nested-container-stream-directory), with `phys_off` measured from file offset `0`:

- `ds + 0x0C`: `logical_stream_length` (`u32` BE).
- `ds + 0x50`: `extent_count` (`u32` BE).
- `ds + 0x54`: `extent_count` extent records of 20 bytes each (`phys_off`, `phys_len`, `log_len`, `log_off`, `trailing_word`, all `u32` BE).

Every extent satisfies `phys_off + phys_len <= file_size`, `phys_len > 0`, `log_len == phys_len`, and exact gap-free non-overlapping coverage of `[0, logical_stream_length)` in `log_off` order. A standard descriptor name is the UTF-16LE printable-ASCII run terminated by `00 00 00` immediately before `ds`, excluding an optional leading `u16` LE byte-length cell matching the remaining name bytes plus the 2-byte terminator. A legacy descriptor name lies at `ds + 0x10` with a UTF-16LE terminator and zero fill through `ds + 0x50`.

Extent trailing words are `0x00000000` in the zero directory form or `1..=k` in descriptor-local order in the ordinal directory form. Unrecognized trailing words are retained as `extent_words` metadata and reported as non-canonical.

`cgr/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Logical streams and scene graph

### 2.1 Outer stream roles

| Stream name | Role |
| --- | --- |
| `SceneGraph` | Primary visualization scene graph and graphical representations. |
| `Header` | Container header metadata stream. |
| `CATPropertySets` | Document property sets (`CATSummaryInformation`, `CATUserProperties`, `CATPreview`). |
| `CATPreview` | Optional 4-byte zero prefix (`00 00 00 00`) followed by a JPEG (`FF D8`..`FF D9`) thumbnail. |
| `CATDocumentProperty` | Document property container stream. |

### 2.2 Nested `V5_CFV2` store

When the reconstructed `SceneGraph` logical stream begins with `V5_CFV2\0` and a valid `CATIA_V5 CB0001\0` directory (offsets relative to the start of `SceneGraph`), the stream is a nested `V5_CFV2` store ([`catia.md` §3.2](catia.md#32-inner-v5_cfv2)). Its nested descriptor names and logical lengths are inventoried.

### 2.3 `A3 FF` `BagRep` and `3DRep` scene tree

When the reconstructed `SceneGraph` logical stream begins with `A3 FF`, it stores a recursive `BagRep` (`0x62`) and `3DRep` (`0x95`) / `0x73` / `0x64` / `0x78` scene tree starting at byte offset `6` ([`catia.md` §3.6](catia.md#36-maindatastream-bagrep-and-3drep-scene-tree)). Traversal records node count, visible/hidden node counts, `3DRep` span count, auxiliary span count, and bounding-sphere presence flags under fixed depth (`64`) and child (`65536`) bounds.

### 2.4 Embedded `.3dxml` relation

Inside `.3dxml` ZIP packages ([`3dxml.md`](3dxml.md)), binary geometry representations may appear with extension `.cgr` or `format="CGR"`. Their framing outside a standalone `V5_CFV2` container is tracked in [`cgr-open-items.md`](cgr-open-items.md).

## 3. Metadata, previews, and storage properties

- **`CATPropertySets`:** Opens with a 3-byte byte-order marker (`01 01 00` LE or `00 00 01` BE) and `set_count: u32`. Set layouts and typed values (`2`, `3`, `4`, `7`, `12`, `13`, `14`) match [`catia.md` §3.3](catia.md#33-finjpl-segments). `CATSummaryInformation` extracts `LastSaveVersion`, `FirstStreamed`, `MinimalVersionToRead`, `CATBuildLevel`, `Author`, and `OMBDocument_0001`. `CATUserProperties` extracts type-`14` key/value pairs. Identical repeated summaries collapse to one; conflicting summaries are dropped with `cgr/metadata.unreadable`. ASCII control characters are stripped with `cgr/metadata.header-controls-omitted`.
- **`CATPreview`:** Strips a leading `00 00 00 00` prefix when present and validates a complete JPEG stream (`FF D8` through `FF D9`) to extract pixel width, height, and component count from its start-of-frame marker. Bytes behind the prefix that are no complete JPEG stream are reported by `cgr/metadata.preview-unreadable`.
- **`FINJPL  ` segments and `CATStorageProperty`:** Scans the outer body `[body_start, directory_offset)` for `FINJPL  ` markers, big-endian type words (`Storage`, `ProjectFlags`, `Other`), and optional primary names ([`catia.md` §3.3](catia.md#33-finjpl-segments)). Unique save-time document names ending in `.CATPart`, `.CATProduct`, `.CATShape`, or `.cgr` populate `document_name`; non-null external targets are counted as external document references.
