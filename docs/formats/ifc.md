<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Industry Foundation Classes (`.ifc`, `.ifczip`) specification

An Industry Foundation Classes (IFC, ISO 16739) exchange file encodes building
and infrastructure model data in one of two primary physical containers
handled at detection:

1. **Clear-text Part 21 (`.ifc`):** An ISO 10303-21 clear-text stream starting
   with `ISO-10303-21;` and declaring an `IFC*` schema identifier in
   `HEADER; ... FILE_SCHEMA((...));`.
2. **ZIP package (`.ifczip`):** A standard ZIP archive wrapping a single `.ifc`
   Part 21 clear-text member (or an `.ifcxml` alternate-encoding member).

XML-encoded documents (`ifcXML` root element or `uos` root carrying an IFC XML
namespace) are recognized as the alternate encoding `ifc:ifcxml` and refused
before decoding.

## 1. Schema identifiers and dialects

| `FILE_SCHEMA` stem (case-insensitive) | Dialect | Release family |
| --- | --- | --- |
| `IFC2X3`, `IFC2X3_TC1` | `ifc:ifc2x3` | IFC 2x3 |
| `IFC4`, `IFC4_ADD1`, `IFC4_ADD2`, `IFC4_ADD2_TC1` | `ifc:ifc4` | IFC 4 |
| `IFC4X1` | `ifc:ifc4x1` | IFC 4.1 |
| `IFC4X2` | `ifc:ifc4x2` | IFC 4.2 |
| `IFC4X3`, `IFC4X3_ADD1`, `IFC4X3_ADD2`, `IFC4X3_TC1` | `ifc:ifc4x3` | IFC 4.3 |
| Other `IFC*` or missing/ambiguous | `ifc:unknown` | Unrecognized |

Optional Part 21 object-identifier suffixes (`{ ... }`) after the schema stem
are stripped for classification while the verbatim declared string is retained
in dialect evidence and `ifc.file_schema`.

### Separation from STEP Part 21

Both STEP AP exchanges and IFC SPF exchanges open with `ISO-10303-21;`.
Detection distinguishes them by scanning past Part 21 trivia (ASCII control
bytes, spaces, `/* ... */` block comments, and `\N\` / `\F\` print controls)
into the `HEADER;` section and inspecting the first string of `FILE_SCHEMA`.
Identifiers matching `IFC` followed by an ASCII digit or `_` belong to `ifc`;
all other identifiers (such as `AP203`, `AUTOMOTIVE_DESIGN`, and `AP242`) belong
to `step`.

## 2. `HEADER;` statements

IFC uses standard ISO 10303-21 header statements:

- `FILE_DESCRIPTION((descriptions...), implementation_level)` — carries
  model view definition hints (for example `ViewDefinition [ReferenceView]`) and
  the Part 21 implementation level (`2;1` selects Latin-1 direct text fallback;
  `3;...` selects UTF-8).
- `FILE_NAME(name, time_stamp, (authors...), (organizations...), preprocessor_version, originating_system, authorization)` —
  strings may contain Part 21 escapes such as `''`, `\S\`, `\P\`, `\X\`,
  `\X2\...\X0\`, and `\X4\...\X0\`.
- `FILE_SCHEMA((identifiers...))` — declares one or more schema identifiers.

Real-world exporters frequently place multi-kilobyte `/* ... */` comment blocks
between `HEADER;` and `FILE_DESCRIPTION` and may emit whitespace between the
keyword and opening parenthesis (for example `FILE_SCHEMA (('IFC4X3_ADD2'));`).

## 3. `DATA;` inventory

Entity instances use `#id = ENTITY_NAME(args...);`. Initial inspection and
decode scan `DATA;` sections in one bounded pass under `WorkBudget` to record:

- **Total and per-type counts:** Total entity count, unique entity type count,
  top entity types by frequency, and duplicate `#id` occurrences.
- **Project and spatial structure:** `IFCPROJECT` (`GlobalId`, `Name`,
  `Description`), `IFCSITE`, `IFCBUILDING`, `IFCBUILDINGSTOREY`, `IFCSPACE`,
  and IFC 4.3 facility entities (`IFCFACILITY`, `IFCFACILITYPART`, `IFCBRIDGE`,
  `IFCROAD`, `IFCRAILWAY`, `IFCMARINEFACILITY`).
- **Units and authoring application:** `IFCSIUNIT` (unit type, optional prefix,
  name), `IFCCONVERSIONBASEDUNIT` (unit name), and `IFCAPPLICATION` (version,
  full name).
- **Pending transfer counts:** Counts of product/element entities, shape and
  geometry representation entities, and property/quantity/material/relationship
  entities that trigger explicit pending-transfer losses.

## 4. `.ifczip` archive handling

- Archive entries are validated against `MemberPath::Unsafe` before opening.
- A package with exactly one `.ifc` Part 21 member opens that member as the
  root exchange (`container_kind = "iso-10303-21-zip"`).
- A package with more than one `.ifc` root is refused as not implemented.
- A package containing `.ifcxml` without any `.ifc` Part 21 member is refused
  as `ifc:ifcxml`.
