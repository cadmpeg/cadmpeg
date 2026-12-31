<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Navisworks `.nwd` and `.nwc` format specification

## 1. Scope and clean-room posture

Autodesk Navisworks native `.nwd` (Navisworks Document — federated published review snapshot) and `.nwc` (Navisworks Cache — single-source CAD conversion cache) are proprietary binary containers without an Autodesk-published byte-level specification. This document records only container framing, identification tokens, compression structure, and document publish metadata established from publicly available preservation registries (The National Archives PRONOM `fmt/857`–`fmt/860`) and public Autodesk product documentation. Unverified internal binary schemas are tracked in [`nwd-open-items.md`](nwd-open-items.md).

In accordance with `LEGAL.md`, `cadmpeg-codec-nwd` never attempts to decrypt password-protected payloads or bypass publish expiry controls; it reports declared protection and expiry indicators as read-only metadata and losses.

## 2. Container framing

### 2.1 Native `#LcUStream` binary stream (`ContainerKind::Stream`)

Public PRONOM signatures (`fmt/857` Navisworks Document Generic; `fmt/858`–`fmt/860` Navisworks 2010–2012) identify native Navisworks files by a leading ASCII stream header line at byte offset `0`:

```text
#LcUStream-V<major>.<minor> <mode> <precision> <build> <locale> <chunk-tag> [schema-tag] [compression-tag]
```

Typical canonical form:

```text
#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n
```

Header tokens observed in public identification records:

- **`#LcUStream-V<major>.<minor>`:** Stream serialization header magic and version (for example `V1.1`).
- **`binary` / `ascii`:** Payload encoding mode.
- **`double` / `float`:** Floating-point coordinate precision.
- **`release` / `debug`:** Build flavor.
- **`C`:** Stream formatting locale.
- **`lichunk-<id>`:** Chunk/container layout version tag (for example `lichunk-007`, `lichunk-008`).
- **`navisworks:<schema>` / `nwd:<schema>` / `nwc:<schema>`:** Product schema identifier and optional explicit document (`.nwd`) vs cache (`.nwc`) marker.
- **`lizlib`:** Indicates embedded RFC 1950 zlib-compressed payload streams inside the container body.

The header line ends at the first `\n`, `\r\n`, or `\0` within `1024` bytes, followed immediately by the binary container body.

### 2.2 Explicit `NavisWorks` / `Navisworks` labeled binary framing (`ContainerKind::Stream`)

Legacy or synthetic binary containers opening with literal `NavisWorks` or `Navisworks` followed by a separator (` `, `:`, `-`, `/`, or `\0`), an explicit format tag (`NWD`, `NWC`, `Document`, or `Cache`), an optional version/compression tag, and a newline or NUL terminator are also accepted. Plain-text prose starting with `Navisworks` without a structured tag and terminator is rejected.

### 2.3 Compound File Binary (OLE2) wrapper (`ContainerKind::Cfb`)

Standard `.nwd` and `.nwc` files are `#LcUStream` binary streams rather than OLE2 compound files. Where a Compound File Binary container wraps Navisworks streams under an exclusive root stream name (`LcUStream`, `NavisWorks`, `Navisworks`, `NwdDocument`, or `NwcCache`) and carries no foreign CAD CFB stream markers (`BasicFileInfo`, `SwXmlContents`, `RSeStorage`, `PSMroots`, `Contents/SwHeader`, `Dgn~H`), `cadmpeg-codec-nwd` inspects the CFB directory, opens the bounded primary stream, and reads optional `\x05SummaryInformation` and `PublishInfo` streams. Generic OLE2 files and all other CAD CFB containers are strictly rejected.

## 3. Dialect classification (`nwd:nwd`, `nwd:nwc`, `nwd:unknown`)

- **`nwd:nwc` (Navisworks Cache):** Selected when header tokens (`nwc`, `nwc:*`, `lcnwc`, `cache`), CFB stream name (`NwcCache`), or scanned body/zlib markers (`LcNwc`, `LcOaNwc`, `CacheValidity`, `NavisworksCache`) indicate a single-source cache without published document review blocks (`LcOpPublish`, viewpoints, or clash tests).
- **`nwd:nwd` (Navisworks Document):** Selected when header tokens (`nwd`, `nwd:*`, `lcnwd`), CFB stream name (`NwdDocument`), or publish/review markers indicate a published document, or when a canonical PRONOM `fmt/857`–`fmt/860` `#LcUStream` stream has no cache-only indicators.
- **`nwd:unknown` (Recovered residual):** Detection returns `Confidence::No` for truncated or noncanonical `#LcUStream` / `NavisWorks` prefixes. Forced codec selection recovers such inputs under `nwd:unknown` with explicit `nwd/container.noncanonical` and `nwd/header.unreadable` losses.

## 4. Embedded zlib streams and subsystem inventory

Because the proprietary `lichunk` binary record directory layout is not publicly documented, `cadmpeg-codec-nwd` performs bounded, linear-time scanning of the container body under `WorkBudget` and `DecodeContext` decompression caps:

- Valid RFC 1950 zlib stream headers (`CMF` method 8, window `<= 7`, no preset dictionary, `(CMF * 256 + FLG) % 31 == 0`) are probed via `cadmpeg_container::compression::inflate_zlib_member_probe`, advancing past consumed compressed bytes to avoid quadratic scans.
- Both uncompressed body segments and bounded inflated zlib payloads are scanned for known Navisworks subsystem markers:
  - Scene graph / model hierarchy (`LcOaPartition`, `LcOaNode`, `SceneGraph`, `ModelHierarchy`, `LogicalHierarchy`) -> `nwd/scene-graph.decode-pending`.
  - Tessellated geometry (`LcOaGeometry`, `LcOaFragment`, `FragStream`, `FacetedGeometry`, `MeshData`) -> `nwd/geometry.decode-pending`.
  - Saved viewpoints / animations / redlines (`LcOpViewpoint`, `SavedViewpoints`, `Viewpoints`, `LcOpAnimation`, `Redline`) -> `nwd/viewpoints.decode-pending`.
  - Clash Detective tests and results (`LcClTest`, `ClashDetective`, `ClashTests`, `ClashResults`) -> `nwd/clash-tests.decode-pending`.
  - Object property categories and attribute tables (`LcOaProperty`, `LcOaAttribute`, `PropertyTable`, `PropertyCategories`) -> `nwd/property-tables.decode-pending`.

## 5. Publish metadata and protection flags

Public Autodesk Navisworks Publish Dialog documentation defines document-level metadata and access-control fields stored alongside published `.nwd` packages:

- **Document metadata:** `Title`, `Author`, `Publisher`, `Copyright`, `Subject`, `Published For`, `Comments`, `Keywords`, and (for `.nwc` caches) `SourceFile`.
- **Protection and lifecycle flags (read-only reporting):** `PasswordProtected` / `HasPassword`, `DisplayAtPassword`, `Expires` / `ExpiryDate`, `MayBeResaved`, and `PreventObjectPropertyExport`.

Extracted values are recorded as `nwd.*` attributes on `SourceMeta`. Declared password protection emits `nwd/security.password-protected`, and a declared expiry date emits `nwd/security.expiry-present`.
