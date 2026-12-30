<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Revit `.rvt` and `.rfa` format specification

## 1. Container

An Autodesk Revit project (`.rvt`) or family (`.rfa`) file is a Microsoft Compound File Binary (CFB) container. Version 4 CFB files use 4096-byte sectors (`major = 4`, `minor = 0x003e`) and a zero root storage class identifier (`00000000-0000-0000-0000-000000000000`).

Root directory entries define the top-level document structure:

- `BasicFileInfo` (stream): versioned binary header followed by UTF-16LE key-value lines identifying the Revit release, build, worksharing state, locale, and document GUID.
- `RevitPreview4.0` (stream): Revit serialization header (`0x05221962`) containing an `ARasterImage` record with a length-prefixed embedded PNG preview image.
- `TransmissionData` (stream): 32-bit little-endian character count followed by UTF-16LE XML listing external file references and load states.
- `Contents` (stream): Revit serialization header (`0x05221962`) followed by a gzip-compressed contents table.
- `ProjectInformation` (stream, `.rvt` projects): ZIP archive containing one UTF-8 Atom/PartAtom XML member (`*.project.xml`) describing project identity and metadata.
- `PartAtom` (stream, `.rfa` families): raw UTF-8 Atom/PartAtom XML describing family identity, category, parameters, and type variations.
- `Global` (storage): global document tables stored as child streams (`Latest`, `History`, `ElemTable`, `PartitionTable`, `ContentDocuments`, `DocumentIncrementTable`).
- `Formats` (storage): serialization schema dictionary stored in `Formats/Latest`.
- `Partitions` (storage): numbered element and geometry partition streams (`Partitions/0`, `Partitions/1`, ...).

Document kind classification uses the presence of `ProjectInformation` and `PartAtom`:

- `PartAtom` present without `ProjectInformation` selects `rvt:family`.
- `ProjectInformation` present without `PartAtom` selects `rvt:project`.
- When neither stream disambiguates the document kind, a `BasicFileInfo` last-save path ending in `.rfa` or `.rft` selects `rvt:family`; otherwise `rvt:project` applies.

## 2. `BasicFileInfo` stream

`BasicFileInfo` begins with a little-endian `u32` record version, followed by a versioned binary section, a two-byte ASCII `\r\n` separator (`0x0d 0x0a`), and a UTF-16LE `Key: Value` text section terminated by ASCII `\r\n`.

### 2.1 Binary section

Length-prefixed strings in the binary section use a little-endian `u32` UTF-16 code-unit count followed by `2 * count` little-endian bytes.

Common leading sequence across record versions `10`, `13`, and `14`:

1. `u32` record version (`10`, `13`, or `14`).
2. `u8` worksharing flag (`0` disabled, non-zero enabled) and `u8` central-model flag.
3. `u16str` username.
4. `u16str` central model path.
5. Version string fields:
   - Version `10`: one `u16str` combined Revit build string (for example `Autodesk Revit 2018 (Build: 20180329_1100(x64))`).
   - Versions `13` and `14`: one `u16str` format year (for example `2020`, `2023`) followed by one `u16str` build string (for example `20220503_1030(x64)`).
6. `u16str` last save path.
7. `u32` open workset default.
8. `u8` project spark file flag.
9. `u16str` central model identity GUID.
10. `u16str` locale code when saved (for example `ENU`).
11. `u8` all local changes saved flag.
12. `u32` central model reload-latest version number.
13. `u16str` central model reload-latest episode GUID.
14. `u16str` unique document GUID.
15. `u16str` unique document increment count.
16. `u16str` model identity GUID.

Trailing binary fields by record version:

- Version `13`: `u8` single-user cloud model flag and `u16str` author.
- Version `14`: `u8` single-user cloud model flag, `u16str` author, and `u16str` client application name.

### 2.2 Text section

Each line uses `Key: Value` separated by UTF-16LE `\r\n` (`0x0d 0x00 0x0a 0x00`). Keys include `Worksharing`, `Username`, `Central Model Path`, `Revit Build` (version `10`) or `Format` and `Build` (versions `13` and `14`), `Last Save Path`, `Open Workset Default`, `Project Spark File`, `Central Model Identity`, `Locale when saved`, `All Local Changes Saved To Central`, `Unique Document GUID`, `Unique Document Increments`, `Model Identity`, `IsSingleUserCloudModel`, `Author`, and `ClientAppName`.

On the `IsSingleUserCloudModel` line, Revit writes the key and separator in UTF-16LE followed by null-terminated ASCII bytes (`False\0` or `True\0`) before the UTF-16LE `\r\n` terminator.

## 3. `PartAtom` and `ProjectInformation`

Both streams carry UTF-8 Atom XML (`<entry xmlns="http://www.w3.org/2005/Atom" xmlns:A="urn:schemas-autodesk-com:partatom">`):

- In `.rfa` families, `PartAtom` stores the XML directly.
- In `.rvt` projects, `ProjectInformation` is a Deflate-compressed ZIP archive holding one XML member whose filename ends in `.project.xml`.

Standard elements under `<entry>`:

- `<title>`: document title.
- `<updated>`: ISO 8601 UTC timestamp.
- `<category>`: contains `<term>` and `<scheme>`. The category whose `<scheme>` equals `adsk:revit:grouping` names the Revit family category; `<scheme>` `std:oc1` carries an OmniClass code.
- `<link>/<A:design-file>`: carries `<A:product>` (`Revit`) and `<A:product-version>` (release year).
- `<A:family>` (families): carries `<A:variationCount>` and `<A:part>` type entries with parameter values and units.
- `<A:features>/<A:feature>/<A:group>` (projects and families): carries grouped identity properties such as `Project_Name`, `Project_Number`, `Building_Name`, and `Organization_Name`.

## 4. `TransmissionData`

`TransmissionData` begins with a little-endian `u32` UTF-16 code-unit count `N`, followed by `2 * N` bytes of UTF-16LE XML.

The root element `<TransmissionData>` carries `version` and `isTransmitted` attributes and zero or more `<ExternalFileReference>` children. Each `<ExternalFileReference>` contains `<ElementId>`, `<ExternalFileReferenceType>`, `<LastSavedPath>`, `<LastSavedAbsolutePath>`, `<LastSavedPathType>`, `<LastSavedLoadState>`, `<DesiredPath>`, `<DesiredPathType>`, and `<DesiredLoadState>`.

## 5. `RevitPreview4.0`

`RevitPreview4.0` begins with the little-endian `u32` magic `0x05221962`, followed by a serialized `FilePreview` descriptor referencing an `ARasterImage` object (`m_compressedImage`, `m_dpiX`, `m_dpiY`, optional `m_widthInFeet` and `m_heightInFeet`, `m_width`, `m_height`).

The `m_compressedImage` field stores a little-endian `u32` byte length immediately followed by a standard PNG byte stream (`89 50 4E 47 0D 0A 1A 0A` through the `IEND` chunk and its 4-byte CRC). Trailing bytes after the PNG `IEND` chunk hold the floating-point DPI/extent fields and `u32` pixel dimensions (`m_width`, `m_height`).

## 6. `Global`, `Formats`, `Contents`, and `Partitions` streams

- `Formats/Latest` begins with a 10-byte gzip header (`1f 8b 08 ...`) followed by a raw Deflate stream and trailing framing bytes; the inflated payload stores Revit class and schema descriptors.
- `Global/*` streams (`Latest`, `History`, `ElemTable`, `PartitionTable`, `ContentDocuments`, `DocumentIncrementTable`) begin with an 8-byte little-endian header followed by a 10-byte gzip header (`1f 8b 08 ...`), raw Deflate payload, and trailing framing bytes.
- `Contents` begins with the `0x05221962` archive header followed by an embedded gzip-framed stream.
- `Partitions/*` streams begin with a 44-byte binary header followed by one or more gzip-framed chunks containing element records and geometry.
