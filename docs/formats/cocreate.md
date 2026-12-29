<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PTC Creo Elements/Direct (CoCreate / OneSpace Designer) `.pkg`, `.bdl`, `.sdpc`, and `.sdac` format specification

## 1. Product lineage and container family

PTC Creo Elements/Direct Modeling (formerly CoCreate Modeling, CoCreate OneSpace Designer, and HP Precision Engineering SolidDesigner / `PESD`) stores 3D parts, assemblies, and multi-file exchange bundles across four container roles:

1. **Package (`cocreate:pkg`, `.pkg`):** single-file SolidDesigner package storing part or assembly metadata, member directory records, and model content streams.
2. **Bundle (`cocreate:bdl`, `.bdl`):** multi-member bundle packaging 3D models (`.pkg`, `.sdpc`, `.sdac`), 2D drawings/annotations (`.mi`), previews, and a `contents` directory manifest.
3. **Part content (`cocreate:sdpc`, `.sdpc`):** SolidDesigner Part Content container storing a single part's header metadata, direct-modeling records, and opaque B-rep payload.
4. **Assembly content (`cocreate:sdac`, `.sdac`):** SolidDesigner Assembly Content container storing assembly hierarchy, instance transforms, and positioning relations.

## 2. Transport envelopes

Containers in this family may be wrapped in any of four outer transports:

- **Plain stream:** uncompressed ASCII/structured header followed by optional framed or trailing binary payloads.
- **GZIP stream (`0x1F 0x8B`):** RFC 1952 GZIP-compressed stream wrapping a CoCreate package, bundle, or content stream.
- **Unix `compress` LZW stream (`0x1F 0x9D`):** POSIX `compress` 9–16-bit LZW stream (block mode or fixed mode) wrapping a legacy CoCreate/SolidDesigner stream.
- **ZIP archive (`PK\x03\x04`):** ZIP package carrying CoCreate members (`.pkg`, `.bdl`, `.sdpc`, `.sdac`, `contents`, `sd_contents`, `pkg_info`, `bundle_info`, `.mi`, thumbnails), where individual content members may themselves be plain, GZIP-compressed, or LZW-compressed.

## 3. Header signatures and disambiguation

Valid streams open (after optional UTF-8 BOM and optional `#`, `%`, or Lisp `(` prefix) with an explicit CoCreate / Creo Elements/Direct banner:

- `SD-Package` / `SD-Package-Bundle` / `SD-Bundle`
- `SD-PartContent` / `SDPC-Content` / `SDPC` (with version or CoCreate corroboration)
- `SD-AssemblyContent` / `SDAC-Content` / `SDAC` (with version or CoCreate corroboration)
- `PESD-Package` / `PESD-Bundle` / `PESD-Part` / `PESD-Assembly` / `PESD` (with version or product keyword)
- `Creo Elements/Direct`
- `SolidDesigner` / `PE/SolidDesigner` (with version or container/product keyword)
- `CoCreate` (followed by a CAD product/container keyword such as `Modeling`, `OneSpace`, `SolidDesigner`, `Package`, `Bundle`, `Part`, `Assembly`, `SDPC`, `SDAC`)
- `OneSpace` (followed by `Designer`, `Modeling`, `Package`, `Bundle`, or `SolidDesigner`)
- Structured `contents` / `BEGIN contents` / `SD_CONTENTS` or `pkg_header` / `pkg` headers corroborated within the 4 KiB header window by an explicit CoCreate / SolidDesigner / Creo Elements/Direct product or member marker.

Generic GZIP streams (such as gzipped STEP `ISO-10303-21;` or tarballs), generic Unix `compress` streams, POSIX `ustar` tar archives, Creo Parametric PSB files (`#UGC:1` / `#UGC:2`), XML/JSON documents, DWF/DWFx, 3DXML, SCDOC, PVZ, FCStd, F3D, Shapr3D, OOXML, and generic ZIPs (including non-CoCreate `.pkg` archives) are explicitly refused (`cocreate:unknown`).

## 4. Structured header, `contents` directory, and hierarchy records

Within the leading ASCII header region (bounded by `END_HEADER`, `BEGIN_BINARY`, `---BINARY---`, or the first binary byte), records may appear in `key: value`, `key = value`, pipe-delimited, or Lisp s-expression `(:key "value")` syntax:

- **Document metadata:** `product`, `version`, `release`, `type`/`container`, `units` (`mm`/`millimeters`, `cm`, `m`, `in`/`inches`, `ft`), `encoding`, `author`, `created`, `modified`, `title`, `model_name`, `part_number`, `revision`, and `system_id`.
- **Member directory (`contents`):** `member`, `entry`, `file`, pipe-delimited rows (`name | type | size`), and inline length-framed `BEGIN_MEMBER <name> ... <size>` ... `END_MEMBER` sections.
- **Hierarchy and placements:** `part`, `assembly`, and `instance`/`occurrence` records carrying `id`, `name`, `parent`, `ref`, and finite 3-element `translate` or 12/16-element `transform` matrices.
- **Opaque CAD payloads:** SolidDesigner B-rep (`BREP`/`SOLID_BREP`/`TOPOLOGY` and binary payloads), assembly positioning relations (`RELATION`/`MATE`/`CONSTRAINT`), direct-modeling/feature records (`FEATURE`/`DIRECT_MODELING`/`WORKPLANE`), 2D drawings (`.mi`/`DRAWING`), and preview thumbnails are inventoried and reported with explicit typed `cocreate/*` loss codes.
