<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Revit open items

### RV-01. `Global/*` and `Formats/Latest` deflate trailers and internal tables

**Question.** What exact fields compose the 8-byte stream prefix, the trailing bytes after the Deflate end-of-block marker, and the inflated binary record tables in `Formats/Latest`, `Global/Latest`, `Global/ElemTable`, `Global/PartitionTable`, `Global/History`, `Global/ContentDocuments`, and `Global/DocumentIncrementTable`?

**Known.** `Formats/Latest` starts with a 10-byte gzip header (`1f 8b 08 ...`) whose Deflate stream inflates cleanly and leaves trailing bytes whose CRC disagrees with standard single-member gzip verification. Each `Global/*` stream begins with an 8-byte little-endian integer (`0`, `1`, or `5`) followed by a 10-byte gzip header (`1f 8b 08 ...`), a raw Deflate payload, and trailing bytes. Inflated `Formats/Latest` payloads contain length-prefixed ASCII class names; `Global/PartitionTable` contains UTF-16LE partition names; `Global/DocumentIncrementTable` contains UTF-16LE save-increment metadata.

**Need.** Save minimal Revit project and family files before and after adding a single element, renaming a partition, and saving an increment; diff the inflated payloads and trailing bytes of `Formats/Latest` and every `Global/*` stream.

### RV-02. `Partitions/*` framing and element geometry serialization

**Question.** How does the 44-byte header of each `Partitions/*` stream index compressed chunks, and how do inflated partition records encode element classes, parameters, transforms, and B-rep or mesh geometry?

**Known.** `Partitions/*` streams carry numeric names (`0`, `1`, ...) under the `Partitions` CFB storage, open with a 44-byte header whose leading `u64` takes values such as `7` or `9`, and contain gzip-framed chunks (`1f 8b 08 ...`) starting at offset `44`.

**Need.** Save minimal Revit family files containing one box extrusion, one revolved solid, one swept blend, and one void cut with known millimeter dimensions, then diff the inflated `Partitions/*` streams against `Formats/Latest` class descriptors and `Global/ElemTable`.

### RV-03. `BasicFileInfo` binary layouts outside versions `10`, `13`, and `14`

**Question.** What exact binary field sequences precede the `\r\n` separator in `BasicFileInfo` record versions below `10`, versions `11` and `12`, and versions above `14`?

**Known.** Record versions `10`, `13`, and `14` share a common binary prefix through `Model Identity` (with version `10` combining release and build in one string and versions `13` and `14` splitting `Format` and `Build`), followed by `IsSingleUserCloudModel` and `Author` in versions `13` and `14`, and `ClientAppName` in version `14`. Every version appends a `\r\n` separator and a UTF-16LE `Key: Value` text section.

**Need.** Save minimal Revit files across release generations spanning versions below `10`, `11`–`12`, and `15+`, and compare the binary prefix byte-for-byte against the UTF-16LE text section.

### RV-04. `Contents` stream and `RevitPreview4.0` serialization schema

**Question.** What exact field grammar encodes the `0x05221962` archive header shared by `Contents` and `RevitPreview4.0`, and what records live inside the inflated `Contents` payload?

**Known.** Both `Contents` and `RevitPreview4.0` begin with little-endian `0x05221962`, followed by a versioned type-size table and a second `0x05221962` marker. In `RevitPreview4.0`, that marker precedes length-prefixed ASCII class and field descriptors (`FilePreview`, `ARasterImage`, `m_compressedImage`, `m_dpiX`, `m_dpiY`, optional `m_widthInFeet`/`m_heightInFeet`, `m_width`, `m_height`), a `u32` byte length, the PNG image, and trailing scalar fields. In `Contents`, the second `0x05221962` marker precedes a `u32` and a gzip-framed payload.

**Need.** Save identical project files with different active 3D preview views and DPI settings, and compare the `0x05221962` header tables and inflated `Contents` payloads.
